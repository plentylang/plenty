// One immovable stack per admitted actor. Only the heap-owner thread can
// switch or retire it. No Rust borrow of either execution record spans a
// switch. The compiler adapter's input/output frame also lives until return.
use super::*;
use std::os::fd::OwnedFd;
mod watches;
use std::mem::{MaybeUninit, size_of};
use std::ptr;
pub(crate) use watches::{actor_watch, expand_event};

type Entry = unsafe extern "C" fn(*mut u8) -> *mut u8;
const STACK_BYTES: usize = 1024 * 1024;
pub(super) const YIELDED: i64 = -1;

#[derive(Clone, Copy)]
struct ThreadState {
    heap: usize,
    recovery: *mut Resume,
    caller: *const crate::Site,
    queue: crate::memory::SavedQueue,
    trap: i64,
}

impl ThreadState {
    fn save() -> Self {
        Self {
            heap: CURRENT.with(Cell::get),
            recovery: RECOVERY.with(Cell::get),
            caller: crate::CALLER.with(Cell::get),
            queue: crate::memory::save_queue(),
            trap: LAST_TRAP.with(Cell::get),
        }
    }

    fn restore(self) {
        CURRENT.with(|value| value.set(self.heap));
        RECOVERY.with(|value| value.set(self.recovery));
        crate::CALLER.with(|value| value.set(self.caller));
        crate::memory::restore_queue(self.queue);
        LAST_TRAP.with(|value| value.set(self.trap));
    }
}

struct Activation {
    context: libc::ucontext_t,
    state: MaybeUninit<ThreadState>,
    scheduler: *mut Dispatch,
    selector: i32,
    key: u64,
    watches: Option<OwnedFd>,
    watches_quiet: bool,
    wake_delivered: bool,
    wait: Option<super::socket_wait::SocketWait>,
    budget: i64,
    remaining: i64,
    parked: bool,
    heap: i64,
    status: i64,
    entry: Option<Entry>,
    header_bytes: usize,
    frame_bytes: usize,
    resident_bytes: usize,
    resident_tag: usize,
}

struct Dispatch {
    context: MaybeUninit<libc::ucontext_t>,
    state: ThreadState,
}

thread_local! {
    static ACTIVE: Cell<*mut Activation> = const { Cell::new(ptr::null_mut()) };
}

pub(in crate::actor_heap) fn stack_bounds() -> Option<(usize, usize)> {
    let actor = ACTIVE.with(Cell::get);
    if actor.is_null() {
        return None;
    }
    // SAFETY: ACTIVE is initialized before dispatch and cleared before retirement.
    let low =
        actor as usize + unsafe { (*actor).header_bytes } + PAGE_BYTES.load(Ordering::Relaxed);
    Some((low, low + STACK_BYTES))
}

fn mapping_bytes(header: usize) -> usize {
    header + 2 * PAGE_BYTES.load(Ordering::Relaxed) + STACK_BYTES
}

fn inline_storage(actor: *mut Activation) -> *mut u8 {
    actor
        .cast::<u8>()
        .wrapping_add(size_of::<Activation>().next_multiple_of(16))
}

pub(in crate::actor_heap) fn admit(
    heap: i64,
    frame_bytes: usize,
    budget: i64,
    selector: i32,
    key: u64,
    resident_bytes: usize,
) -> bool {
    if budget <= 0
        || !(1..=SLOT_BYTES).contains(&frame_bytes)
        || resident_bytes > SLOT_BYTES - frame_bytes
        || !frame_bytes.is_multiple_of(16)
    {
        return false;
    }
    let Some(index) = live(heap) else {
        return false;
    };
    let page = PAGE_BYTES.load(Ordering::Relaxed);
    // SAFETY: freshly mapped, zero-filled pages. The two guards retain
    // PROT_NONE for the mapping's lifetime. Publish only after all steps pass.
    unsafe {
        let slot = &mut *SLOTS[index].activation.get();
        if !slot.is_null() {
            return true;
        }
        let header = (size_of::<Activation>().next_multiple_of(16) + frame_bytes + resident_bytes)
            .next_multiple_of(page);
        let bytes = mapping_bytes(header);
        let base = libc::mmap(
            ptr::null_mut(),
            bytes,
            libc::PROT_NONE,
            libc::MAP_ANONYMOUS | libc::MAP_PRIVATE,
            -1,
            0,
        );
        if base == libc::MAP_FAILED {
            return false;
        }
        let stack = base.byte_add(header + page);
        if libc::mprotect(base, header, libc::PROT_READ | libc::PROT_WRITE) != 0
            || libc::mprotect(stack, STACK_BYTES, libc::PROT_READ | libc::PROT_WRITE) != 0
        {
            libc::munmap(base, bytes);
            return false;
        }
        let actor = base.cast::<Activation>();
        (*actor).heap = heap;
        (*actor).header_bytes = header;
        (*actor).frame_bytes = frame_bytes;
        (*actor).resident_bytes = resident_bytes;
        (*actor).budget = budget;
        (*actor).selector = selector;
        (*actor).key = key;
        (&raw mut (*actor).watches).write(None);
        (&raw mut (*actor).wait).write(None);
        *slot = actor.cast();
        SLOTS[index].stack_bytes.store(bytes, Ordering::Relaxed);
    }
    true
}

fn record(heap: i64) -> *mut Activation {
    check_owner();
    let Some(index) = live(heap) else {
        return ptr::null_mut();
    };
    // SAFETY: the owner thread alone admits and discards records.
    unsafe { (*SLOTS[index].activation.get()).cast() }
}

#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_parked(heap: i64) -> i64 {
    i64::from(parked(heap))
}

/// Construction has no selector until the new home takes ownership.
pub(crate) fn current_selector() -> Option<i32> {
    let heap = current().checked_sub(1)?;
    // SAFETY: record returns only an activation owned by this thread.
    let fd = unsafe { record(heap as i64).as_ref() }?.selector;
    (fd >= 0).then_some(fd)
}

pub(super) fn bind_home(heap: i64, selector: i32) -> bool {
    let actor = record(heap);
    // SAFETY: record returns only this worker's activation. A completed
    // first turn retains its entry too. Hook-time selector groups cannot move.
    let Some(actor) = (unsafe { actor.as_mut() }) else {
        return false;
    };
    if actor.selector != -1 || actor.entry.is_some() || actor.watches.is_some() {
        return false;
    }
    actor.selector = selector;
    true
}

pub(super) fn parked(heap: i64) -> bool {
    let actor = record(heap);
    !actor.is_null() && unsafe { (*actor).parked }
}

pub(super) unsafe fn release(base: *mut libc::c_void) {
    if base.is_null() {
        return;
    }
    // SAFETY: caller removed the record from its live heap on the scheduler
    // stack. No released record can be entered again.
    unsafe {
        let actor = base.cast::<Activation>();
        ptr::drop_in_place(&raw mut (*actor).wait);
        ptr::drop_in_place(&raw mut (*actor).watches);
        libc::munmap(base, mapping_bytes((*actor).header_bytes));
    }
}

/// Return the adapter storage reserved for this concrete stage at admission.
#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_frame(heap: i64, size: usize) -> *mut u8 {
    let actor = record(heap);
    // SAFETY: the stage owns the live record throughout the dispatch.
    if actor.is_null() || unsafe { (*actor).frame_bytes } != size {
        crate::fail("actor callback layout differs from its admitted frame");
    }
    inline_storage(actor)
}

/// The node follows the adapter frame in the same immovable mapping.
#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_resident(heap: i64, size: usize, tag: usize) -> *mut u8 {
    let actor = record(heap);
    // SAFETY: record checks ownership. The stage installs one concrete node
    // type per incarnation and never enters a second turn while it is parked.
    unsafe {
        if actor.is_null()
            || size == 0
            || (*actor).resident_bytes != size
            || ((*actor).resident_tag != 0 && (*actor).resident_tag != tag)
        {
            crate::fail("actor node layout differs from its admitted slot");
        }
        (*actor).resident_tag = tag;
        inline_storage(actor).add((*actor).frame_bytes)
    }
}

unsafe fn to_scheduler(actor: *mut Activation) {
    // SAFETY: this dispatch stays on the scheduler stack until swapcontext
    // returns there. A subsequent turn installs its own dispatch record.
    unsafe {
        let scheduler = (*actor).scheduler;
        (*actor).scheduler = ptr::null_mut();
        (*actor).state.write(ThreadState::save());
        (*scheduler).state.restore();
        ACTIVE.with(|active| active.set(ptr::null_mut()));
        if libc::swapcontext(&raw mut (*actor).context, (*scheduler).context.as_ptr()) != 0 {
            libc::abort();
        }
    }
}

extern "C" fn enter() {
    let actor = ACTIVE.with(Cell::get);
    // SAFETY: step initialized and pinned all three adapter arguments. The
    // existing recovery frame is below the handler on this same stack.
    unsafe {
        let entry = (*actor).entry.unwrap();
        (*actor).status = plenty_actor_run((*actor).heap, inline_storage(actor), entry);
        (*actor).parked = false;
        to_scheduler(actor);
        libc::abort();
    }
}

#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn plenty_actor_turn_with_operations(
    heap: i64,
    _storage: *mut u8,
    entry: Entry,
    state: usize,
    tag: usize,
    stage: usize,
    stage_tag: usize,
) -> i64 {
    dispatch(state, tag, stage, stage_tag, || unsafe {
        step(heap, entry)
    })
}

unsafe fn step(heap: i64, entry: Entry) -> i64 {
    let actor = record(heap);
    if actor.is_null() || running() {
        crate::fail("invalid actor dispatch");
    }
    let mut scheduler = Dispatch {
        context: MaybeUninit::uninit(),
        state: ThreadState::save(),
    };
    // SAFETY: only this thread manipulates the context, in its final mmap
    // location. No borrowed caller frame is saved into the activation's input.
    unsafe {
        if !(*actor).parked {
            if libc::getcontext(&raw mut (*actor).context) != 0 {
                LAST_TRAP.with(|trap| trap.set(TrapKind::Other as i64));
                return TrapKind::Other as i64;
            }
            (*actor).entry = Some(entry);
            (*actor).context.uc_stack.ss_sp = actor
                .byte_add((*actor).header_bytes + PAGE_BYTES.load(Ordering::Relaxed))
                .cast();
            (*actor).context.uc_stack.ss_size = STACK_BYTES;
            (*actor).context.uc_stack.ss_flags = 0;
            (*actor).context.uc_link = ptr::null_mut();
            libc::makecontext(&raw mut (*actor).context, enter, 0);
        } else {
            if !(*actor)
                .entry
                .is_some_and(|expected| std::ptr::fn_addr_eq(expected, entry))
            {
                crate::fail("actor resumed with a different adapter");
            }
            (*actor).state.assume_init_read().restore();
        }
        (*actor).remaining = (*actor).budget;
        (*actor).scheduler = &raw mut scheduler;
        ACTIVE.with(|active| active.set(actor));
        if libc::swapcontext(scheduler.context.as_mut_ptr(), &raw const (*actor).context) != 0 {
            libc::abort();
        }
        let status = (*actor).status;
        if status > 0 {
            LAST_TRAP.with(|trap| trap.set(status));
        }
        status
    }
}

/// Charge function entry and lend the counter to loop headers in that frame.
#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_checkpoint_slot() -> *mut i64 {
    plenty_actor_checkpoint();
    let actor = ACTIVE.with(Cell::get);
    if actor.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the activation mapping stays pinned until its stack is retired.
    // Only its running frame accesses the slot, including after a resume.
    unsafe { &raw mut (*actor).remaining }
}

#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_checkpoint() {
    let actor = ACTIVE.with(Cell::get);
    if actor.is_null() {
        return;
    }
    // SAFETY: only the currently running stack charges its quantum.
    unsafe {
        if (*actor).remaining > 1 {
            (*actor).remaining -= 1;
            return;
        }
        if !can_park(actor) {
            return;
        }
        (*actor).parked = true;
        (*actor).status = YIELDED;
        to_scheduler(actor);
    }
}

fn can_park(actor: *mut Activation) -> bool {
    !(STAGE.with(|slot| slot.get().borrowed)
        || delivery::active()
        || NATIVE_DEPTH.with(Cell::get) != 0
        || !ARENA.with(Cell::get).is_null()
        || !ARENA_RESUME.with(Cell::get).is_null()
        || crate::memory::dropping()
        || crate::allocator::callback_active()
        || CURRENT.with(Cell::get) != unsafe { (*actor).heap } as usize + 1)
}

pub(super) fn waiting(heap: i64) -> bool {
    let actor = record(heap);
    !actor.is_null() && unsafe { (*actor).wait.is_some() }
}

pub(in crate::actor_heap) fn park_io(
    fd: i32,
    flags: i16,
    cancel: i32,
    nanos: u64,
) -> Result<(), crate::text_io::Error> {
    let actor = ACTIVE.with(Cell::get);
    if actor.is_null() || !can_park(actor) {
        return Err(crate::text_io::Kind::Unsupported.into());
    }
    // SAFETY: only the owner thread accesses the record, which stays pinned.
    // The activation owns the registration even when shutdown abandons the
    // stack and its locals. No borrow of scheduler state survives the switch.
    unsafe {
        (*actor).wake_delivered = false;
        (*actor).wait = Some(super::socket_wait::SocketWait::arm(
            (*actor).selector,
            watches::routing_key(&*actor),
            fd,
            flags,
            cancel,
            nanos,
        )?);
        (*actor).parked = true;
        (*actor).status = YIELDED;
        to_scheduler(actor);
        (*actor).wait = None;
    }
    Ok(())
}
