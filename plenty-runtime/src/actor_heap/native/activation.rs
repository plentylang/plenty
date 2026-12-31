// One guarded stack reservation per admitted actor. Fresh callbacks can reuse
// a completed stack on the same thread. A parked callback keeps its stack.
// No Rust borrow of either execution record spans a
// switch. The compiler adapter's input/output frame also lives until return.
use super::*;
use std::os::fd::OwnedFd;
mod peer;
mod watches;
pub(crate) use peer::{forget_peer, peer_token, set_peer};
use std::mem::{MaybeUninit, size_of};
use std::ptr;
pub(super) use watches::closing_file;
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
    direct_watch: Option<watches::DirectWatch>,
    watches_quiet: bool,
    /// The connection that this actor serves, and its loss watch.
    peer: peer::Peer,
    wake_delivered: bool,
    wait: Option<super::socket_wait::SocketWait>,
    budget: i64,
    parked: bool,
    heap: i64,
    status: i64,
    entry: Option<Entry>,
    stack_guard: *mut libc::c_void,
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
    static LAST_FINISHED: Cell<i64> = const { Cell::new(-1) };
    // A dispatch always starts with a fresh positive budget, even on resume.
    // Zero disables charging on the scheduler and outside actor execution.
    static REMAINING: Cell<i64> = const { Cell::new(0) };
    static ACTIVE: Cell<*mut Activation> = const { Cell::new(ptr::null_mut()) };
}

pub(in crate::actor_heap) fn stack_bounds() -> Option<(usize, usize)> {
    let actor = ACTIVE.with(Cell::get);
    if actor.is_null() {
        return None;
    }
    // SAFETY: ACTIVE is initialized before dispatch and cleared before retirement.
    let low = unsafe { (*actor).stack_guard as usize } + PAGE_BYTES.load(Ordering::Relaxed);
    Some((low, low + STACK_BYTES))
}

fn stack_mapping_bytes() -> usize {
    2 * PAGE_BYTES.load(Ordering::Relaxed) + STACK_BYTES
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
        let bytes = header + stack_mapping_bytes();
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
        // The header and guarded stack are mapped together. A completed
        // stack can change owners, so retirement unmaps the two separately.
        (*actor).stack_guard = base.byte_add(header);
        (*actor).header_bytes = header;
        (*actor).frame_bytes = frame_bytes;
        (*actor).resident_bytes = resident_bytes;
        (*actor).budget = budget;
        (*actor).selector = selector;
        (*actor).key = key;
        (&raw mut (*actor).watches).write(None);
        (&raw mut (*actor).direct_watch).write(None);
        (&raw mut (*actor).peer).write(peer::Peer::Unset);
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
    if actor.selector != -1
        || actor.entry.is_some()
        || actor.watches.is_some()
        || actor.direct_watch.is_some()
    {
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
        libc::munmap((*actor).stack_guard, stack_mapping_bytes());
        libc::munmap(base, (*actor).header_bytes);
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

// A fresh callback inherits the worker's current signal mask and FP state.
// Save the scheduler once and enter directly, avoiding a swapcontext that
// would install the very same mask. Park and resume still use swapcontext.
//
// SysV x86-64. The scheduler calls this once and gets one return. Keep both
// returns from getcontext inside assembly, away from Rust's optimizer. The
// stack-top argument doubles as a first-entry marker in our own frame, above
// the saved RSP's red zone. Restoring this context finds the cleared marker.
// SAFETY: scheduler must stay live and immovable until return. top must be
// the 16-byte aligned end of the exclusively owned, empty guarded stack.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "C" fn start_fresh(scheduler: *mut libc::ucontext_t, top: *mut libc::c_void) -> i32 {
    std::arch::naked_asm!(
        "push rsi",
        "call {save}",
        "endbr64",
        "test eax, eax",
        "jnz 2f",
        "mov rdx, [rsp]",
        "test rdx, rdx",
        "jz 2f",
        "mov qword ptr [rsp], 0",
        "mov rsp, rdx",
        "xor ebp, ebp",
        "call {entry}",
        "ud2",
        "2:",
        "add rsp, 8",
        "ret",
        save = sym libc::getcontext,
        entry = sym enter,
    )
}

unsafe fn switch(actor: *mut Activation, scheduler: *mut libc::ucontext_t) -> bool {
    // SAFETY: step installed the current dispatch and selected an empty
    // stack for fresh entry. Only parked actors have a context to resume.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        if !(*actor).parked {
            let top = (*actor)
                .stack_guard
                .byte_add(PAGE_BYTES.load(Ordering::Relaxed) + STACK_BYTES);
            return start_fresh(scheduler, top) == 0;
        }
        if libc::swapcontext(scheduler, &raw const (*actor).context) != 0 {
            libc::abort();
        }
        true
    }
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
            #[cfg(not(target_arch = "x86_64"))]
            if libc::getcontext(&raw mut (*actor).context) != 0 {
                LAST_TRAP.with(|trap| trap.set(TrapKind::Other as i64));
                return TrapKind::Other as i64;
            }
            (*actor).entry = Some(entry);
            // The previous physical slot may have retired or changed homes.
            // Look it up under this thread's ownership before touching its
            // activation. A parked callback still has live stack references.
            let previous = LAST_FINISHED.with(|last| last.replace(-1));
            if previous >= 0 && previous != heap {
                let donor = record(previous);
                if !donor.is_null() && !(*donor).parked {
                    ptr::swap(&raw mut (*actor).stack_guard, &raw mut (*donor).stack_guard);
                }
            }
            #[cfg(not(target_arch = "x86_64"))]
            {
                (*actor).context.uc_stack.ss_sp = (*actor)
                    .stack_guard
                    .byte_add(PAGE_BYTES.load(Ordering::Relaxed));
                (*actor).context.uc_stack.ss_size = STACK_BYTES;
                (*actor).context.uc_stack.ss_flags = 0;
                (*actor).context.uc_link = ptr::null_mut();
                libc::makecontext(&raw mut (*actor).context, enter, 0);
            }
        } else {
            if !(*actor)
                .entry
                .is_some_and(|expected| std::ptr::fn_addr_eq(expected, entry))
            {
                crate::fail("actor resumed with a different adapter");
            }
            (*actor).state.assume_init_read().restore();
        }
        REMAINING.set((*actor).budget);
        (*actor).scheduler = &raw mut scheduler;
        ACTIVE.with(|active| active.set(actor));
        let switched = switch(actor, scheduler.context.as_mut_ptr());
        REMAINING.set(0);
        if !switched {
            ACTIVE.with(|active| active.set(ptr::null_mut()));
            (*actor).scheduler = ptr::null_mut();
            LAST_TRAP.with(|trap| trap.set(TrapKind::Other as i64));
            return TrapKind::Other as i64;
        }
        if !(*actor).parked {
            LAST_FINISHED.with(|last| last.set(heap));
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
    // A parked frame resumes on its home thread. Peers may use the same
    // cell while it sleeps, but step refills it before the frame runs again.
    REMAINING.with(|slot| {
        if slot.get() == 0 {
            ptr::null_mut()
        } else {
            slot.as_ptr()
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_checkpoint() {
    let remaining = REMAINING.get();
    if remaining > 1 {
        REMAINING.set(remaining - 1);
    } else if remaining == 1 {
        // Leave the charge pending if a native callback prevents parking.
        // SAFETY: only a running activation has a positive budget.
        unsafe { yield_at_checkpoint(ACTIVE.get()) };
    }
}

pub(in crate::actor_heap) fn end_turn() {
    if REMAINING.get() > 1 {
        REMAINING.set(1);
    }
}

// Most entries only decrement a counter. Keep stack and register saves for
// yielding on the exhausted-budget path.
#[cold]
#[inline(never)]
unsafe fn yield_at_checkpoint(actor: *mut Activation) {
    if can_park(actor) {
        // SAFETY: the current thread owns the live activation.
        unsafe {
            (*actor).parked = true;
            (*actor).status = YIELDED;
            to_scheduler(actor);
        }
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

pub(super) fn retire_wait(heap: i64) {
    // SAFETY: the home has stopped dispatching this heap. Delivery pins
    // retain its storage but never access the activation.
    if let Some(actor) = unsafe { record(heap).as_mut() } {
        actor.wait = None;
        peer::retire(actor);
    }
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
        watches::group_direct(&mut *actor)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn change_blocked(signal: i32, how: i32) -> bool {
        // SAFETY: this test runs in a child process on one thread. Change
        // only the specified signal and report whether it was blocked before.
        unsafe {
            let mut mask = MaybeUninit::uninit();
            let mut old = MaybeUninit::uninit();
            assert_eq!(libc::sigemptyset(mask.as_mut_ptr()), 0);
            assert_eq!(libc::sigaddset(mask.as_mut_ptr(), signal), 0);
            assert_eq!(
                libc::pthread_sigmask(how, mask.as_ptr(), old.as_mut_ptr()),
                0
            );
            libc::sigismember(old.as_ptr(), signal) == 1
        }
    }

    #[test]
    fn deferred_retirement_drops_private_wait_before_selector_close() {
        use std::os::fd::{AsRawFd, FromRawFd};

        if !in_probe_process() {
            return;
        }
        unsafe extern "C" fn park(frame: *mut u8) -> *mut u8 {
            park_io(worker::wake_fd().unwrap(), libc::POLLIN, -1, u64::MAX).unwrap();
            frame
        }

        let fd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        assert!(fd >= 0);
        // SAFETY: epoll_create1 returned a fresh descriptor.
        let selector = unsafe { OwnedFd::from_raw_fd(fd) };
        let heap = create(8192);
        assert!(admit(heap, 16, 64, selector.as_raw_fd(), 0, 0));
        let key = delivery::publish(heap);
        assert_eq!(unsafe { step(heap, park) }, YIELDED);
        assert!(waiting(heap));
        assert_eq!(delivery::begin(key), 0);
        assert_eq!(worker::retire(heap), PINNED);
        assert!(!waiting(heap));
        drop(selector);
        delivery::end();
        assert_eq!(worker::reap(), 0);
    }

    #[test]
    fn loop_slot_follows_dispatch_across_nested_callbacks_and_peer_turns() {
        if !in_probe_process() {
            return;
        }

        unsafe extern "C" fn charge(frame: *mut u8) -> *mut u8 {
            let slot = plenty_actor_checkpoint_slot();
            assert_eq!(slot, REMAINING.with(Cell::as_ptr));
            // SAFETY: this running frame owns the slot until it yields, and
            // regains it on resume. Simulate an inlined loop header.
            unsafe {
                assert_eq!(slot.read(), 3);
                slot.write(2);
                plenty_actor_native_enter();
                plenty_actor_native_enter();
                plenty_actor_checkpoint();
                assert_eq!(slot.read(), 1);
                plenty_actor_native_leave();
                plenty_actor_checkpoint();
                assert_eq!(slot.read(), 1);
                plenty_actor_native_leave();
                plenty_actor_checkpoint();
                assert_eq!(slot.read(), 4);
            }
            frame
        }

        unsafe extern "C" fn trap(_: *mut u8) -> *mut u8 {
            let slot = plenty_actor_checkpoint_slot();
            assert_eq!(slot, REMAINING.with(Cell::as_ptr));
            assert_eq!(REMAINING.get(), 63);
            plenty_actor_native_enter();
            crate::fail("checkpoint cleanup probe");
        }

        let first = create(8192);
        let peer = create(8192);
        assert!(admit(first, 16, 4, -1, 0, 0));
        assert!(admit(peer, 16, 64, -1, 0, 0));
        assert!(plenty_actor_checkpoint_slot().is_null());
        assert_eq!(unsafe { step(first, charge) }, YIELDED);
        assert!(plenty_actor_checkpoint_slot().is_null());
        assert_eq!(unsafe { step(peer, trap) }, TrapKind::Other as i64);
        assert!(plenty_actor_checkpoint_slot().is_null());
        assert_eq!(NATIVE_DEPTH.get(), 0);
        assert_eq!(unsafe { step(first, charge) }, 0);
        assert!(plenty_actor_checkpoint_slot().is_null());
        assert_eq!(discard(first), 0);
        assert_eq!(discard(peer), 0);
    }

    #[test]
    fn fresh_turn_inherits_mask_and_parked_turn_restores_its_own() {
        if !in_probe_process() {
            return;
        }
        unsafe extern "C" fn change_mask(frame: *mut u8) -> *mut u8 {
            assert!(change_blocked(libc::SIGUSR1, libc::SIG_UNBLOCK));
            assert!(!change_blocked(libc::SIGUSR2, libc::SIG_BLOCK));
            plenty_actor_checkpoint();
            assert!(!change_blocked(libc::SIGUSR1, libc::SIG_UNBLOCK));
            assert!(change_blocked(libc::SIGUSR2, libc::SIG_BLOCK));
            frame
        }

        let heap = create(8192);
        assert!(admit(heap, 16, 1, -1, 0, 0));
        for _ in 0..2 {
            change_blocked(libc::SIGUSR1, libc::SIG_BLOCK);
            change_blocked(libc::SIGUSR2, libc::SIG_UNBLOCK);
            assert_eq!(unsafe { step(heap, change_mask) }, YIELDED);
            assert!(change_blocked(libc::SIGUSR1, libc::SIG_UNBLOCK));
            assert!(!change_blocked(libc::SIGUSR2, libc::SIG_UNBLOCK));
            assert_eq!(unsafe { step(heap, change_mask) }, 0);
            assert!(!change_blocked(libc::SIGUSR1, libc::SIG_UNBLOCK));
            assert!(!change_blocked(libc::SIGUSR2, libc::SIG_UNBLOCK));
        }
        assert_eq!(discard(heap), 0);
    }

    // Record the actual stack bounds before and after a checkpoint. With a
    // budget of one, the scheduler runs peers between these two writes.
    unsafe extern "C" fn observe(frame: *mut u8) -> *mut u8 {
        let bounds = stack_bounds().unwrap();
        let marker = 0u8;
        let address = (&raw const marker) as usize;
        assert!((bounds.0..bounds.1).contains(&address));
        unsafe { frame.cast::<usize>().write(bounds.0) };
        plenty_actor_checkpoint();
        assert_eq!(stack_bounds(), Some(bounds));
        frame
    }

    #[test]
    fn completed_stacks_can_change_owners_while_parked_stacks_stay_pinned() {
        if !in_probe_process() {
            return;
        }
        let admit_actor = |budget| {
            let heap = create(8192);
            assert!(admit(heap, 16, budget, -1, 0, 0));
            heap
        };
        let observed = |heap| unsafe { plenty_actor_frame(heap, 16).cast::<usize>().read() };
        let first = admit_actor(64);
        let parked = admit_actor(1);
        let peer = admit_actor(64);
        unsafe {
            assert_eq!(step(first, observe), 0);
            let hot = observed(first);
            assert_eq!(step(parked, observe), YIELDED);
            assert_eq!(observed(parked), hot);
            // The original header can disappear while its old stack is live.
            assert_eq!(discard(first), 0);
            assert_eq!(step(peer, observe), 0);
            assert_ne!(observed(peer), hot);
            assert_eq!(step(parked, observe), 0);
            assert_eq!(observed(parked), hot);
            assert_eq!(step(peer, observe), 0);
            assert_eq!(observed(peer), hot);
            // Retirement invalidates the remembered donor. Re-enter a live
            // peer before that physical slot is admitted again.
            assert_eq!(discard(peer), 0);
            assert_eq!(step(parked, observe), YIELDED);
            assert_eq!(step(parked, observe), 0);
            assert_eq!(discard(parked), 0);
        }
    }
}
