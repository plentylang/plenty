//! Per-actor heaps and trap containment behind `std.actor`; see
//! book/src/design/stdlib/actor.md for the contract and its limits.
//!
//! - Allocation routing: while a handler runs, every Rust global allocation
//!   on that thread comes from the current actor heap, a fixed slot of one
//!   reserved virtual range. A pointer's owner is found from its address
//!   alone, so frees and reallocations return to the heap that made them,
//!   whichever heap is current. Exceeding a heap's limit returns null, which
//!   the runtime reports as `AllocError`.
//! - Trap containment: `fail_at`, `fail` and the allocation-failure handler
//!   resume the innermost `plenty_actor_run` instead of exiting. The handler's
//!   frames are abandoned without destructors; `std.actor` then discards its
//!   heap in one call, closing the files it still owned.
//!
//! A process-wide reservation holds 1,024 slots. Each live slot belongs to
//! one execution owner at a time. The serial stage claims one controller thread;
//! private scheduler workers may claim other slots after initialization.
//! An owner can publish a heap for structural message copies. A producer
//! pins that incarnation while it allocates or rolls back unpublished blocks.
//! Guarded activations and descriptor cleanup stay with the owner.
//!
//! Programs that never create a heap pay one load of `BASE` per allocation and
//! one compare per free; `BASE` stays null and every call goes to System.
//!
//! Linux ABI bindings use the [libc crate](https://github.com/rust-lang/libc),
//! licensed MIT OR Apache-2.0.

#[cfg(all(
    test,
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[path = "actor_heap/allocator_tests.rs"]
mod allocator_tests;

#[cfg(all(
    test,
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[path = "actor_heap/registration_tests.rs"]
mod registration_tests;

/// `plenty_actor_heap` operations; `stdlib/std/actor.plenty` mirrors them.
const CREATE: i64 = 0;
const DISCARD: i64 = 1;
const USED: i64 = 2;
const USED_TOTAL: i64 = 3;
const COMMITTED_TOTAL: i64 = 4;
const LIVE_COUNT: i64 = 5;
const SWITCH: i64 = 6;
/// Reserves the heap range and initializes runtime globals; 0 or a `CREATE`
/// failure.
const PREPARE: i64 = 7;
/// The kind of the last trap `plenty_actor_run` contained on this thread.
const TRAP_KIND: i64 = 8;
const COUNTER_SCOPE: i64 = 9;
const PARKED: i64 = 10;
const END_ACCESS: i64 = 11;
const STACK_RESERVED: i64 = 12;
const IO_WAITING: i64 = 13;
// Private cross-worker delivery operations. Only std.actor supplies keys.
const DELIVERY_KEY: i64 = 14;
const DELIVERY_BEGIN: i64 = 15;
const DELIVERY_END: i64 = 16;
const DELIVERY_RESTORE: i64 = 17;
const DELIVERY_ROUTE: i64 = 18;
const DELIVERY_UNRESERVE: i64 = 19;
const WORKER_WAIT: i64 = 20;
const WORKER_RETIRE: i64 = 21;
const WORKER_REAP: i64 = 22;
const WORKER_FD: i64 = 23;
const WORKER_SIGNAL: i64 = 24;
const WORKER_TOKEN: i64 = 25;
const DELIVERY_PIN_EXIT: i64 = 26;
const PREPARE_WORKERS: i64 = 27;
const WORKER_ENTER: i64 = 28;
const WORKER_LEAVE: i64 = 29;
const DELIVERY_USED: i64 = 30;
const DELIVERY_RESERVED: i64 = 31;
/// Ends the running actor as an exhausted heap does.
const MEMORY_TRAP: i64 = 32;
/// Whether `CREATE` can succeed here; reserves and claims nothing.
const SUPPORTED: i64 = 33;
const PINNED: i64 = -5;

/// Why a handler trapped. `plenty_actor_run` returns the number, and
/// `std.actor.TrapKind` lists the variants in this order from 1.
#[derive(Clone, Copy)]
pub(crate) enum TrapKind {
    /// An allocation the runtime could not report as `AllocError`.
    Memory = 1,
    /// A list, text or clist index out of bounds, or a missing dictionary key.
    Index = 2,
    /// Integer overflow, division by zero, a shift or cast out of range.
    Arithmetic = 3,
    /// `unwrap()` on `Nothing` or `Err`.
    Unwrap = 4,
    /// Any other runtime failure.
    Other = 5,
}

const UNSUPPORTED: i64 = -4;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    any(feature = "allocation-checks", plenty_profile)
))]
pub(crate) use native::Router;
#[cfg(feature = "allocation-checks")]
pub(crate) use native::in_heap;
pub(crate) use native::{
    Arena, allocator_registration_allowed, foreign, outside, running, track_file, track_token,
    untrack_file, untrack_token, within,
};
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(crate) use native::{MAX_HEAPS, current_heap, file_cleanup_required};

/// A provider callback may hold a mutex and partially moved owned state.
/// Report its trap normally, but never abandon those frames and resume an actor.
pub(crate) fn recover(kind: TrapKind) {
    if crate::allocator::callback_active() {
        crate::panics::allocator_callback_trap_note();
        return;
    }
    native::recover(kind);
}

/// Writes the report of a trap.
pub(crate) type Report = fn(&dyn std::fmt::Display);

/// How to report a trap when `recover` ends the running actor. Nothing when
/// `recover` returns and the process ends.
pub(crate) fn contained_report() -> Option<Report> {
    if crate::allocator::callback_active() {
        return None;
    }
    native::contained_report()
}

/// Arena exhaustion also abandons frames. During a provider callback it must
/// fall through to the ordinary allocation-failure report and process exit.
pub(crate) fn abandon_arena_call() {
    if !crate::allocator::callback_active() {
        native::abandon_arena_call();
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod native {
    use super::*;
    use std::alloc::{GlobalAlloc, Layout};
    use std::cell::{Cell, UnsafeCell};
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

    /// Native `CREATE` failures.
    pub(super) const BAD_LIMIT: i64 = -1;
    const TABLE_FULL: i64 = -2;
    pub(super) const RESERVE_FAILED: i64 = -3;

    /// Virtual bytes reserved per heap; also the largest limit.
    pub(super) const SLOT_BYTES: usize = 1 << 26;
    pub(crate) const MAX_HEAPS: usize = 1024;
    /// Pages are made writable in steps of this many bytes.
    const COMMIT_STEP: usize = 1 << 16;
    static PAGE_BYTES: AtomicUsize = AtomicUsize::new(4096);
    const MIN_SHIFT: u32 = 4;
    /// Power-of-two size classes 16 B ..= SLOT_BYTES.
    const CLASSES: usize = (SLOT_BYTES.trailing_zeros() - MIN_SHIFT + 1) as usize;
    /// File owners and cancellation wake descriptors inside actor heaps.
    /// At capacity, tokens fall back to bounded waits and files retain the
    /// existing contained-trap cleanup limit.
    const MAX_DESCRIPTORS: usize = 4096;

    const PROT_NONE: i32 = 0;
    const PROT_READ_WRITE: i32 = 3;
    const MAP_PRIVATE_ANONYMOUS_NORESERVE: i32 = 0x02 | 0x20 | 0x4000;
    const MAP_FIXED: i32 = 0x10;
    const MADV_DONTNEED: i32 = 4;

    unsafe extern "C" {
        fn mmap(
            address: *mut u8,
            length: usize,
            protection: i32,
            flags: i32,
            fd: i32,
            offset: i64,
        ) -> *mut u8;
        fn mprotect(address: *mut u8, length: usize, protection: i32) -> i32;
        fn madvise(address: *mut u8, length: usize, advice: i32) -> i32;
    }

    struct Heap {
        limit: usize,
        /// Offset of the first never-used byte; never exceeds `limit`.
        bump: usize,
        /// Writable prefix of the slot.
        committed: usize,
        /// Bytes in live blocks, counted at their class size.
        used: usize,
        /// Freed blocks by class; each free block's first word links the next.
        free: [*mut u8; CLASSES],
    }

    const EMPTY_HEAP: Heap = Heap {
        limit: 0,
        bump: 0,
        committed: 0,
        used: 0,
        free: [std::ptr::null_mut(); CLASSES],
    };

    #[derive(Copy, Clone)]
    enum DescriptorOwner {
        File(*mut crate::files::File),
        Token(*mut crate::control::Token),
    }

    impl DescriptorOwner {
        fn pointer(self) -> *mut u8 {
            match self {
                Self::File(file) => file.cast(),
                Self::Token(token) => token.cast(),
            }
        }
    }

    struct HeapSlot {
        owner: AtomicUsize,
        // The owner enables sharing before handing out a delivery key.
        shared: AtomicPtr<delivery::SharedAllocator>,
        delivery: std::sync::Mutex<delivery::Lifetime>,
        allocator_lock: std::sync::Mutex<()>,
        #[cfg(target_env = "gnu")]
        activation: UnsafeCell<*mut libc::c_void>,
        heap: UnsafeCell<Heap>,
        // Any thread may sum these while the owner allocates, so they never
        // borrow the heap. One counter per heap: a shared total would be one
        // cache line that every worker writes on each allocation.
        used: AtomicUsize,
        committed: AtomicUsize,
        stack_bytes: AtomicUsize,
    }

    // SAFETY: the owner alone accesses activation. Before sharing it also
    // owns heap exclusively. Once shared, allocator access holds allocator_lock;
    // a foreign copier must additionally hold a lifetime pin.
    // Release on final discard pairs with acquisition by the next claimant.
    unsafe impl Sync for HeapSlot {}

    static SLOTS: [HeapSlot; MAX_HEAPS] = [const {
        HeapSlot {
            owner: AtomicUsize::new(0),
            shared: AtomicPtr::new(std::ptr::null_mut()),
            delivery: std::sync::Mutex::new(delivery::Lifetime::new()),
            allocator_lock: std::sync::Mutex::new(()),
            #[cfg(target_env = "gnu")]
            activation: UnsafeCell::new(std::ptr::null_mut()),
            heap: UnsafeCell::new(EMPTY_HEAP),
            used: AtomicUsize::new(0),
            committed: AtomicUsize::new(0),
            stack_bytes: AtomicUsize::new(0),
        }
    }; MAX_HEAPS];

    // SAFETY: the registry mutex serializes changes. Only the heap owner may
    // dereference a registered pointer, before it releases the physical slot.
    unsafe impl Send for DescriptorOwner {}

    static DESCRIPTORS: std::sync::Mutex<[Option<DescriptorOwner>; MAX_DESCRIPTORS]> =
        std::sync::Mutex::new([None; MAX_DESCRIPTORS]);

    /// Start of the reserved range, or null before the first heap exists.
    static BASE: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
    /// The owning thread's `TOKEN`, set with `BASE`.
    static OWNER: AtomicUsize = AtomicUsize::new(0);
    /// The last thread token handed out.
    static TOKENS: AtomicUsize = AtomicUsize::new(0);

    thread_local! {
        /// One plus the index of the heap that receives this thread's
        /// allocations, or zero for System.
        static CURRENT: Cell<usize> = const { Cell::new(0) };
        /// A dedicated native scheduler worker entered after serial initialization.
        static WORKER: Cell<bool> = const { Cell::new(false) };
        /// The register save area of the running `plenty_actor_run`, or null.
        static RECOVERY: Cell<*mut Resume> = const { Cell::new(std::ptr::null_mut()) };
        /// `trap_report::contained` once an actor has run. Naming it only in
        /// `plenty_actor_run` keeps it out of programs without actors.
        static REPORT: Cell<Option<Report>> = const { Cell::new(None) };
        /// This thread's unique nonzero token, or 0 before its first use.
        static TOKEN: Cell<usize> = const { Cell::new(0) };
        /// The `TrapKind` of the last contained trap, or 0 before the first.
        static LAST_TRAP: Cell<i64> = const { Cell::new(0) };
    }

    fn token() -> usize {
        TOKEN.with(|token| {
            if token.get() == 0 {
                let previous = TOKENS
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                    .unwrap_or_else(|_| std::process::abort());
                token.set(previous + 1);
            }
            token.get()
        })
    }

    fn owns(index: usize) -> bool {
        SLOTS[index].owner.load(Ordering::Acquire) == token()
    }

    /// Private scheduler entry. Returns -1 if the thread cannot enter.
    ///
    /// # Safety
    /// The caller starts a dedicated thread after the controller prepares the
    /// reservation. Its callback and input must be safe to run on this thread
    /// concurrently with other actors. It must retire its heaps before return.
    #[cfg(all(plenty_runtime_embedded, target_env = "gnu"))]
    #[unsafe(no_mangle)]
    unsafe extern "C" fn plenty_actor_worker_scope(
        entry: unsafe extern "C" fn(i64) -> i64,
        input: i64,
    ) -> i64 {
        if enter_worker() != 0 {
            return -1;
        }
        // SAFETY: the native scheduler supplies the callback on its own OS thread.
        let result = crate::stack_overflow::guarded(|| unsafe { entry(input) });
        leave_worker();
        result
    }

    // Executor threads already have an alternate signal stack. The private
    // stage occupies each with one service loop until its command channel closes.
    fn enter_worker() -> i64 {
        if BASE.load(Ordering::Acquire).is_null()
            || OWNER.load(Ordering::Acquire) == token()
            || WORKER.with(Cell::get)
            || !allocator_registration_allowed()
        {
            return -i64::from(libc::EPERM);
        }
        WORKER.with(|worker| worker.set(true));
        0
    }

    fn leave_worker() {
        while worker::reap() > 0 {
            if worker::wait(None) != 0 {
                crate::fail("actor worker retirement wait failed");
            }
        }
        if (0..MAX_HEAPS).any(owns) {
            crate::fail("actor worker returned with live heaps");
        }
        WORKER.with(|worker| worker.set(false));
    }

    fn claim_owner(owner: &AtomicUsize, claimant: usize) -> bool {
        let observed = owner.load(Ordering::Acquire);
        if observed != 0 {
            return observed == claimant;
        }
        match owner.compare_exchange(0, claimant, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => true,
            Err(owner) => owner == claimant,
        }
    }

    /// Only the serial controller initializes the reservation. Dedicated workers enter after publication.
    fn check_owner() {
        if !WORKER.with(Cell::get) && !claim_owner(&OWNER, token()) {
            crate::fail("std.actor: actor heaps belong to the thread that created the first one");
        }
    }

    /// The heap whose slot contains `pointer`.
    fn owner(pointer: *const u8) -> Option<usize> {
        let base = BASE.load(Ordering::Acquire);
        if base.is_null() {
            return None;
        }
        let offset = (pointer as usize).wrapping_sub(base as usize);
        (offset < SLOT_BYTES * MAX_HEAPS).then_some(offset / SLOT_BYTES)
    }

    /// Whether `pointer` lies in an actor heap or the routed arena, whose
    /// blocks are released whole rather than freed one by one.
    #[cfg(feature = "allocation-checks")]
    pub(crate) fn in_heap(pointer: *const u8) -> bool {
        owner(pointer).is_some() || in_arena(pointer)
    }

    /// Whether `pointer` lies outside the current allocation target: in
    /// another actor heap, or in any heap while System is current, or in
    /// System while a heap is current. A copy that crosses heaps duplicates
    /// such shared text instead of retaining it.
    pub(crate) fn foreign(pointer: *const u8) -> bool {
        if BASE.load(Ordering::Relaxed).is_null() {
            return false;
        }
        if delivery::copying() {
            // A transfer, including self-send, must own every dynamic leaf
            // independently so an abandoned copy can be reclaimed as blocks.
            return true;
        }
        let current = CURRENT.with(Cell::get);
        match owner(pointer) {
            Some(index) => current != index + 1,
            None => current != 0,
        }
    }

    fn slot(index: usize) -> *mut u8 {
        BASE.load(Ordering::Acquire)
            .wrapping_add(index * SLOT_BYTES)
    }

    mod delivery;
    mod worker;

    fn class_of(layout: Layout) -> Option<(usize, usize)> {
        let size = layout
            .size()
            .max(layout.align())
            .max(1 << MIN_SHIFT)
            .checked_next_power_of_two()?;
        (size <= SLOT_BYTES).then(|| (size, (size.trailing_zeros() - MIN_SHIFT) as usize))
    }

    impl Heap {
        /// A block of `layout` from this heap, or null when it would pass
        /// `limit`. Bytes past `committed` are made writable first.
        ///
        /// # Safety
        /// The caller has exclusive access to this heap, `base` is its start,
        /// and `base..base + limit` is reserved for it.
        unsafe fn take(&mut self, base: *mut u8, layout: Layout) -> *mut u8 {
            let Some((size, class)) = class_of(layout) else {
                return std::ptr::null_mut();
            };
            let head = self.free[class];
            if !head.is_null() && (head as usize).is_multiple_of(layout.align()) {
                // SAFETY: a free block holds its successor in its first word.
                self.free[class] = unsafe { head.cast::<*mut u8>().read() };
                self.used += size;
                return head;
            }
            let align = layout.align().max(1 << MIN_SHIFT);
            let start = self.bump.next_multiple_of(align);
            let Some(end) = start.checked_add(size).filter(|&end| end <= self.limit) else {
                return std::ptr::null_mut();
            };
            if end > self.committed {
                let target = end.next_multiple_of(COMMIT_STEP).min(
                    self.limit
                        .next_multiple_of(PAGE_BYTES.load(Ordering::Relaxed)),
                );
                // SAFETY: the range lies inside this heap's reservation.
                let status = unsafe {
                    mprotect(
                        base.add(self.committed),
                        target - self.committed,
                        PROT_READ_WRITE,
                    )
                };
                if status != 0 {
                    return std::ptr::null_mut();
                }
                self.committed = target;
            }
            self.bump = end;
            self.used += size;
            base.wrapping_add(start)
        }

        /// # Safety
        /// `pointer` came from `take(_, layout)` on this heap and is live.
        unsafe fn give(&mut self, pointer: *mut u8, layout: Layout) {
            let Some((size, class)) = class_of(layout) else {
                return;
            };
            // SAFETY: the block is at least 16 bytes and writable while live.
            unsafe { pointer.cast::<*mut u8>().write(self.free[class]) };
            self.free[class] = pointer;
            self.used -= size;
        }
    }

    /// # Safety
    /// The caller owns or pins the live slot.
    pub(super) unsafe fn heap_alloc(index: usize, layout: Layout) -> *mut u8 {
        // SAFETY: publish installs a static table; pins exclude retirement.
        if let Some(shared) = unsafe { SLOTS[index].shared.load(Ordering::Relaxed).as_ref() } {
            return unsafe { (shared.allocate)(index, layout) };
        }
        unsafe { take_block(index, layout) }
    }

    /// # Safety
    /// The caller exclusively owns the unshared heap or holds allocator_lock.
    unsafe fn take_block(index: usize, layout: Layout) -> *mut u8 {
        let target = &SLOTS[index];
        let heap = unsafe { &mut *target.heap.get() };
        let committed = heap.committed;
        let pointer = unsafe { heap.take(slot(index), layout) };
        if heap.committed != committed {
            target.committed.store(heap.committed, Ordering::Relaxed);
        }
        target.used.store(heap.used, Ordering::Relaxed);
        pointer
    }

    /// # Safety
    /// The caller owns or pins the live slot and holds this block exclusively.
    pub(super) unsafe fn heap_free(index: usize, pointer: *mut u8, layout: Layout) {
        if let Some(shared) = unsafe { SLOTS[index].shared.load(Ordering::Relaxed).as_ref() } {
            unsafe { (shared.release)(index, pointer, layout) };
        } else {
            unsafe { give_block(index, pointer, layout) };
        }
    }

    /// # Safety
    /// As for take_block; the pointer and layout identify one live allocation.
    unsafe fn give_block(index: usize, pointer: *mut u8, layout: Layout) {
        let target = &SLOTS[index];
        let heap = unsafe { &mut *target.heap.get() };
        unsafe { heap.give(pointer, layout) };
        target.used.store(heap.used, Ordering::Relaxed);
    }

    /// System allocations, with small layouts served by the size-class pool
    /// (`crate::small_pool`). Whether a block is pooled depends only on its
    /// layout, so every System-path block of a small layout must come from
    /// here, including copies out of a heap.
    #[cfg(any(plenty_runtime_embedded, test))]
    mod system {
        use crate::small_pool;
        use std::alloc::{GlobalAlloc, Layout, System};

        #[inline(always)]
        pub(super) unsafe fn alloc(layout: Layout) -> *mut u8 {
            match small_pool::class_of(layout) {
                Some(class) => small_pool::alloc(class),
                // SAFETY: as GlobalAlloc requires of the caller.
                None => unsafe { System.alloc(layout) },
            }
        }

        pub(super) unsafe fn alloc_zeroed(layout: Layout) -> *mut u8 {
            match small_pool::class_of(layout) {
                Some(class) => {
                    let block = small_pool::alloc(class);
                    if !block.is_null() {
                        // SAFETY: a reused block may be dirty; it holds at
                        // least `layout.size()` bytes.
                        unsafe { block.write_bytes(0, layout.size()) };
                    }
                    block
                }
                // SAFETY: as GlobalAlloc requires; keeps calloc's fresh pages.
                None => unsafe { System.alloc_zeroed(layout) },
            }
        }

        #[inline(always)]
        pub(super) unsafe fn dealloc(pointer: *mut u8, layout: Layout) {
            match small_pool::class_of(layout) {
                Some(class) => small_pool::free(pointer, class),
                // SAFETY: as GlobalAlloc requires of the caller.
                None => unsafe { System.dealloc(pointer, layout) },
            }
        }

        /// A block keeps its class when it grows or shrinks within it;
        /// moving between classes, or between the pool and System, copies.
        pub(super) unsafe fn realloc(pointer: *mut u8, old: Layout, size: usize) -> *mut u8 {
            let Ok(new) = Layout::from_size_align(size, old.align()) else {
                return std::ptr::null_mut();
            };
            match (small_pool::class_of(old), small_pool::class_of(new)) {
                // SAFETY: as GlobalAlloc requires of the caller.
                (None, None) => unsafe { System.realloc(pointer, old, size) },
                // Wrapped realloc spends an injected-failure unit even in
                // place; so does staying in a class.
                (Some(from), Some(to)) if from == to => {
                    if small_pool::refused() {
                        std::ptr::null_mut()
                    } else {
                        pointer
                    }
                }
                _ => {
                    // SAFETY: `new` has a nonzero size; both blocks hold the
                    // copied prefix, and the old one is freed with its layout.
                    unsafe {
                        let moved = alloc(new);
                        if !moved.is_null() {
                            std::ptr::copy_nonoverlapping(pointer, moved, old.size().min(size));
                            dealloc(pointer, old);
                        }
                        moved
                    }
                }
            }
        }
    }

    // A library must not register pool-cache TLS destructors on foreign
    // threads: glibc keeps the DSO mapped until those threads exit. System
    // allocations also leave no process-lifetime slab mappings to tear down.
    #[cfg(not(any(plenty_runtime_embedded, test)))]
    mod system {
        use std::alloc::{GlobalAlloc, Layout, System};

        pub(super) unsafe fn alloc(layout: Layout) -> *mut u8 {
            // SAFETY: the router preserves GlobalAlloc's layout contract.
            unsafe { System.alloc(layout) }
        }
        pub(super) unsafe fn alloc_zeroed(layout: Layout) -> *mut u8 {
            // SAFETY: the router preserves GlobalAlloc's layout contract.
            unsafe { System.alloc_zeroed(layout) }
        }
        pub(super) unsafe fn dealloc(pointer: *mut u8, layout: Layout) {
            // SAFETY: the router selected this allocation's original owner.
            unsafe { System.dealloc(pointer, layout) }
        }
        pub(super) unsafe fn realloc(pointer: *mut u8, old: Layout, size: usize) -> *mut u8 {
            // SAFETY: the router preserves the allocation and layout contract.
            unsafe { System.realloc(pointer, old, size) }
        }
    }

    /// Routes allocations to the thread's arena or current actor heap, and
    /// frees to their owner.
    pub(crate) struct Router;

    /// One plus the current heap's index, or 0 for System. Reads no
    /// thread-local before the first heap exists, so programs without actors
    /// pay one load and a branch per allocation.
    #[inline]
    fn current() -> usize {
        if BASE.load(Ordering::Relaxed).is_null() {
            return 0;
        }
        CURRENT.with(Cell::get)
    }

    // SAFETY: arena and heap blocks are disjoint, aligned to the layout, and
    // at least the requested size; System handles every other pointer. An
    // arena block is freed or grown only while its arena is routed: see
    // `within`.
    unsafe impl GlobalAlloc for Router {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let arena = routed();
            if !arena.is_null() {
                // SAFETY: a routed arena belongs to this thread's `within`.
                return unsafe { (*arena).take(layout) };
            }
            match current() {
                // SAFETY: as GlobalAlloc requires of the caller.
                0 => crate::blocking::budget::allocate(layout.size(), || unsafe {
                    system::alloc(layout)
                }),
                // SAFETY: CURRENT names a heap this thread owns or pins.
                current => unsafe { heap_alloc(current - 1, layout) },
            }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let arena = routed();
            let pointer = if !arena.is_null() {
                // SAFETY: as in `alloc`.
                unsafe { (*arena).take(layout) }
            } else {
                match current() {
                    // SAFETY: as GlobalAlloc requires; keeps calloc's fresh pages.
                    0 => {
                        return crate::blocking::budget::allocate(layout.size(), || unsafe {
                            system::alloc_zeroed(layout)
                        });
                    }
                    // SAFETY: as in `alloc`.
                    current => unsafe { heap_alloc(current - 1, layout) },
                }
            };
            if !pointer.is_null() {
                // SAFETY: a reused block may be dirty; it holds at least
                // `layout.size()` bytes.
                unsafe { pointer.write_bytes(0, layout.size()) };
            }
            pointer
        }
        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            let arena = routed();
            // SAFETY: as in `alloc`; the arena made this block with `layout`.
            if !arena.is_null() && unsafe { (*arena).contains(pointer) } {
                return unsafe { (*arena).give(pointer, layout) };
            }
            match owner(pointer) {
                // SAFETY: the owner made this block with this layout.
                Some(index) if owns(index) || delivery::targets(index) => unsafe {
                    heap_free(index, pointer, layout)
                },
                // Another thread must not touch the free lists; the block is
                // reclaimed when its heap is discarded.
                Some(_) => {}
                // SAFETY: as GlobalAlloc requires of the caller.
                None => unsafe { system::dealloc(pointer, layout) },
            }
        }
        unsafe fn realloc(&self, pointer: *mut u8, old: Layout, size: usize) -> *mut u8 {
            let arena = routed();
            // SAFETY: as in `dealloc`.
            if !arena.is_null() && unsafe { (*arena).contains(pointer) } {
                let Ok(new) = Layout::from_size_align(size, old.align()) else {
                    return std::ptr::null_mut();
                };
                if class_of(old).map(|c| c.0) == class_of(new).map(|c| c.0) {
                    return pointer;
                }
                // SAFETY: both blocks belong to the routed arena and hold the
                // copied prefix.
                unsafe {
                    let moved = (*arena).take(new);
                    if !moved.is_null() {
                        std::ptr::copy_nonoverlapping(pointer, moved, old.size().min(size));
                        (*arena).give(pointer, old);
                    }
                    return moved;
                }
            }
            let Some(index) = owner(pointer) else {
                // Memory allocated outside every heap stays outside, even when
                // a handler grows it: the actor does not own it.
                // SAFETY: as GlobalAlloc requires of the caller.
                return crate::blocking::budget::allocate(size, || unsafe {
                    system::realloc(pointer, old, size)
                });
            };
            let Ok(new) = Layout::from_size_align(size, old.align()) else {
                return std::ptr::null_mut();
            };
            if !owns(index) && !delivery::targets(index) {
                // As in `dealloc`: copy out to System and leave the block.
                // SAFETY: `new` has a nonzero size and a valid alignment.
                let moved = unsafe { system::alloc(new) };
                if !moved.is_null() {
                    // SAFETY: both blocks hold the copied prefix.
                    unsafe { std::ptr::copy_nonoverlapping(pointer, moved, old.size().min(size)) };
                }
                return moved;
            }
            if class_of(old).map(|c| c.0) == class_of(new).map(|c| c.0) {
                return pointer;
            }
            // Growth stays in the owning heap, whichever heap is current.
            // SAFETY: the owner is live: blocks of discarded heaps are
            // unreachable once their owners are forgotten.
            let moved = unsafe { heap_alloc(index, new) };
            if !moved.is_null() {
                // SAFETY: both blocks are live and hold the copied prefix.
                unsafe {
                    std::ptr::copy_nonoverlapping(pointer, moved, old.size().min(size));
                    heap_free(index, pointer, old);
                }
            }
            moved
        }
    }

    // ------------------------------------------------------------- arenas

    /// Arenas start on this boundary; a larger alignment is refused.
    const ARENA_ALIGN: usize = 64;

    /// Whether any thread has routed an arena. Each thread reads only its own
    /// `ARENA`, which it set itself, so a stale `false` on another thread
    /// still finds that thread's null `ARENA`.
    static ARENAS: AtomicBool = AtomicBool::new(false);

    thread_local! {
        /// The arena receiving this thread's allocations, or null.
        static ARENA: Cell<*mut Arena> = const { Cell::new(std::ptr::null_mut()) };
        /// The register save area of the running `within`, or null.
        static ARENA_RESUME: Cell<*mut Resume> = const { Cell::new(std::ptr::null_mut()) };
    }

    #[inline]
    fn routed() -> *mut Arena {
        if !ARENAS.load(Ordering::Relaxed) {
            return std::ptr::null_mut();
        }
        ARENA.with(Cell::get)
    }

    /// A fixed block that receives one thread's Rust allocations while
    /// `within` runs, for library code that cannot report allocation failure.
    /// The block itself comes from the current allocation target, so an
    /// actor's arena counts against its heap limit. Dropping the arena zeroes
    /// and frees the whole block without visiting its allocations.
    pub(crate) struct Arena {
        block: std::ptr::NonNull<Block>,
    }

    /// The start of an arena's block: its free lists, then the bytes it hands
    /// out. Keeping them in the block keeps `Arena` one pointer wide.
    #[repr(C, align(64))]
    struct Block {
        heap: Heap,
    }
    const _: () = assert!(align_of::<Block>() == ARENA_ALIGN);

    // SAFETY: the block is plain memory that only its owner reaches; routing
    // state is per thread and set only during `within`. Dropping on another
    // thread frees a System block normally. A block in an actor heap cannot
    // move: values in a heap stay on its owning thread.
    unsafe impl Send for Arena {}

    impl Arena {
        /// Reserves `size` bytes for allocations, plus the free lists, or
        /// `None` when the allocation fails.
        pub(crate) fn new(size: usize) -> Option<Self> {
            let total = size.checked_add(size_of::<Block>())?;
            let layout = Layout::from_size_align(total, ARENA_ALIGN).ok()?;
            // SAFETY: the layout has a nonzero size.
            let block = std::ptr::NonNull::new(unsafe { std::alloc::alloc(layout) })?.cast();
            // SAFETY: a fresh block of at least `size_of::<Block>()` bytes,
            // aligned for `Block`.
            unsafe {
                block.write(Block {
                    heap: Heap {
                        limit: size,
                        // The block is writable throughout, so `take` never
                        // calls mprotect.
                        committed: size,
                        ..EMPTY_HEAP
                    },
                });
            }
            Some(Self { block })
        }

        fn heap(&mut self) -> &mut Heap {
            // SAFETY: the block holds an initialized `Block` until drop, and
            // only this arena reaches it.
            unsafe { &mut (*self.block.as_ptr()).heap }
        }

        fn limit(&self) -> usize {
            // SAFETY: as in `heap`.
            unsafe { (*self.block.as_ptr()).heap.limit }
        }

        pub(super) fn data(&self) -> *mut u8 {
            self.block.as_ptr().wrapping_add(1).cast()
        }

        /// Bytes from the start of the data to the end of the last block ever
        /// handed out: the size this arena's work needed.
        #[cfg(test)]
        pub(crate) fn high_water(&mut self) -> usize {
            self.heap().bump
        }

        fn contains(&self, pointer: *const u8) -> bool {
            (pointer as usize).wrapping_sub(self.data() as usize) < self.limit()
        }

        unsafe fn take(&mut self, layout: Layout) -> *mut u8 {
            if layout.align() > ARENA_ALIGN {
                return std::ptr::null_mut();
            }
            let data = self.data();
            // SAFETY: the routing thread has exclusive access, and the data
            // is writable through `limit`.
            unsafe { self.heap().take(data, layout) }
        }

        unsafe fn give(&mut self, pointer: *mut u8, layout: Layout) {
            // SAFETY: as GlobalAlloc's dealloc requires of its caller.
            unsafe { self.heap().give(pointer, layout) }
        }
    }

    impl Drop for Arena {
        fn drop(&mut self) {
            let used = self.heap().bump;
            let limit = self.limit();
            let data = self.data();
            // SAFETY: the data holds `limit` writable bytes, and nothing past
            // `bump` was ever handed out. Volatile writes keep the scrub of
            // key material that ring frees without zeroing. The layout is the
            // one `new` allocated.
            unsafe {
                for offset in 0..used {
                    std::ptr::write_volatile(data.add(offset), 0);
                }
                std::alloc::dealloc(
                    self.block.as_ptr().cast(),
                    Layout::from_size_align_unchecked(limit + size_of::<Block>(), ARENA_ALIGN),
                );
            }
        }
    }

    #[cfg(feature = "allocation-checks")]
    fn in_arena(pointer: *const u8) -> bool {
        let arena = routed();
        // SAFETY: a routed arena is live while `within` runs.
        !arena.is_null() && unsafe { (*arena).contains(pointer) }
    }

    struct Call<F, R> {
        job: Option<F>,
        result: Option<R>,
    }

    unsafe extern "C" fn run_call<F: FnOnce() -> R, R>(storage: *mut u8) -> *mut u8 {
        // SAFETY: `within` passes its live `Call<F, R>`.
        let call = unsafe { &mut *storage.cast::<Call<F, R>>() };
        if let Some(job) = call.job.take() {
            call.result = Some(job());
        }
        std::ptr::null_mut()
    }

    /// Runs `job` with every Rust allocation on this thread taken from
    /// `arena`. Returns `None` when an allocation fails, which abandons
    /// `job`'s frames without running their destructors; their blocks are
    /// all in `arena`, which the caller then drops whole.
    ///
    /// `job` must leave nothing outside the arena that a destructor would
    /// have to repair: no lock, no partly updated outside state, and no
    /// allocation it hands back. Anything it allocates must stay in the arena
    /// and be freed, if ever, inside another `within` on the same arena.
    pub(crate) fn within<F: FnOnce() -> R, R>(arena: &mut Arena, job: F) -> Option<R> {
        if !ARENA.with(Cell::get).is_null() {
            crate::fail("internal: an arena call cannot nest");
        }
        let mut call = Call {
            job: Some(job),
            result: None,
        };
        let mut resume = Resume([0; RESUME_WORDS]);
        ARENAS.store(true, Ordering::Relaxed);
        ARENA.with(|slot| slot.set(arena));
        ARENA_RESUME.with(|slot| slot.set(&mut resume));
        // SAFETY: `run_call` reads the `Call` it is given; `resume` and `call`
        // outlive the call.
        let status = unsafe {
            plenty_actor_enter(
                &mut resume,
                run_call::<F, R>,
                std::ptr::addr_of_mut!(call).cast(),
            )
        };
        ARENA_RESUME.with(|slot| slot.set(std::ptr::null_mut()));
        ARENA.with(|slot| slot.set(std::ptr::null_mut()));
        if status != 0 {
            return None;
        }
        call.result
    }

    /// Called by the allocation-failure handler: inside `within`, the failed
    /// allocation was the arena's, and `within` returns `None`. Returns only
    /// outside `within`.
    pub(crate) fn abandon_arena_call() {
        let resume = ARENA_RESUME.with(Cell::get);
        if !resume.is_null() {
            // SAFETY: `resume` was filled by the enter call of the `within`
            // still on this thread's stack.
            unsafe { plenty_actor_resume(resume, 1) }
        }
    }

    // The accounting allocator wraps the router when allocation checks are on.
    #[cfg(not(any(feature = "allocation-checks", plenty_profile)))]
    #[global_allocator]
    static ALLOCATOR: Router = Router;

    /// The actor heap this thread is running in, counted from 1, or 0.
    pub(crate) fn current_heap() -> usize {
        CURRENT.with(Cell::get)
    }

    /// Runs `f` with System current, for runtime state that outlives every
    /// handler, such as the child-process table.
    pub(crate) fn outside<R>(f: impl FnOnce() -> R) -> R {
        let current = CURRENT.with(|current| current.replace(0));
        let result = f();
        CURRENT.with(|slot| slot.set(current));
        result
    }

    // -------------------------------------------------------------- files

    /// Owners outside the actor heap run their own destructors. Within a heap
    /// the bounded cleanup table closes live descriptors on contained discard.
    fn track_descriptor(resource: DescriptorOwner) -> bool {
        let Some(index) = owner(resource.pointer()) else {
            return true;
        };
        if !owns(index) {
            crate::fail("cannot register a descriptor in another worker's heap");
        }
        let mut descriptors = DESCRIPTORS.lock().unwrap();
        let Some(slot) = descriptors.iter_mut().find(|entry| entry.is_none()) else {
            return false;
        };
        *slot = Some(resource);
        true
    }

    fn untrack_descriptor(pointer: *mut u8) -> Option<usize> {
        let index = owner(pointer)?;
        if !owns(index) {
            crate::fail("cannot unregister a descriptor in another worker's heap");
        }
        let mut descriptors = DESCRIPTORS.lock().unwrap();
        if let Some(slot) = descriptors
            .iter_mut()
            .find(|entry| entry.is_some_and(|resource| resource.pointer() == pointer))
        {
            *slot = None;
        }
        Some(index)
    }

    pub(crate) fn file_cleanup_required() -> bool {
        current() != 0
    }

    pub(crate) fn track_file(file: *mut crate::files::File) -> bool {
        track_descriptor(DescriptorOwner::File(file))
    }
    pub(crate) fn untrack_file(file: *mut crate::files::File) {
        let _heap = untrack_descriptor(file.cast());
        #[cfg(target_env = "gnu")]
        if let Some(heap) = _heap {
            activation::closing_file(heap, file);
        }
    }

    pub(crate) fn track_token(token: *mut crate::control::Token) -> bool {
        track_descriptor(DescriptorOwner::Token(token))
    }
    pub(crate) fn untrack_token(token: *mut crate::control::Token) {
        untrack_descriptor(token.cast());
    }

    // -------------------------------------------------------------- traps

    /// Callee-saved registers, stack pointer and return address of the
    /// `plenty_actor_enter` call that `plenty_actor_run` makes.
    #[repr(C)]
    struct Resume([u64; RESUME_WORDS]);
    #[cfg(target_arch = "x86_64")]
    const RESUME_WORDS: usize = 8;
    // x19-x30, SP, padding, and the preserved low halves of v8-v15.
    #[cfg(target_arch = "aarch64")]
    const RESUME_WORDS: usize = 22;

    unsafe extern "C" {
        /// Saves the caller's state in `resume`, then calls `entry(storage)`.
        /// Returns 0 when `entry` returns, or the status passed to
        /// `plenty_actor_resume`.
        fn plenty_actor_enter(
            resume: *mut Resume,
            entry: unsafe extern "C" fn(*mut u8) -> *mut u8,
            storage: *mut u8,
        ) -> u64;
        /// Returns `status` from the `plenty_actor_enter` call that filled
        /// `resume`, discarding every frame above it.
        fn plenty_actor_resume(resume: *const Resume, status: u64) -> !;
    }

    // SysV x86-64: rbx, rbp and r12-r15 are callee-saved, and the call that
    // enters leaves rsp 8 below a 16-byte boundary. Resuming restores those
    // registers and returns to the caller of `enter` exactly as `ret` would.
    #[cfg(target_arch = "x86_64")]
    std::arch::global_asm!(
        ".text",
        ".p2align 4",
        ".globl plenty_actor_enter",
        ".hidden plenty_actor_enter",
        ".type plenty_actor_enter,@function",
        "plenty_actor_enter:",
        "mov qword ptr [rdi], rbx",
        "mov qword ptr [rdi + 8], rbp",
        "mov qword ptr [rdi + 16], r12",
        "mov qword ptr [rdi + 24], r13",
        "mov qword ptr [rdi + 32], r14",
        "mov qword ptr [rdi + 40], r15",
        "lea rax, [rsp + 8]",
        "mov qword ptr [rdi + 48], rax",
        "mov rax, qword ptr [rsp]",
        "mov qword ptr [rdi + 56], rax",
        "sub rsp, 8",
        "mov rdi, rdx",
        "call rsi",
        "add rsp, 8",
        "xor eax, eax",
        "ret",
        ".size plenty_actor_enter, . - plenty_actor_enter",
        ".p2align 4",
        ".globl plenty_actor_resume",
        ".hidden plenty_actor_resume",
        ".type plenty_actor_resume,@function",
        "plenty_actor_resume:",
        "mov rbx, qword ptr [rdi]",
        "mov rbp, qword ptr [rdi + 8]",
        "mov r12, qword ptr [rdi + 16]",
        "mov r13, qword ptr [rdi + 24]",
        "mov r14, qword ptr [rdi + 32]",
        "mov r15, qword ptr [rdi + 40]",
        "mov rsp, qword ptr [rdi + 48]",
        "mov rax, rsi",
        "jmp qword ptr [rdi + 56]",
        ".size plenty_actor_resume, . - plenty_actor_resume",
    );

    // AAPCS64 preserves x19-x29, SP and the low 64 bits of v8-v15.
    // Save LR too: BLR overwrites it even on the ordinary return path.
    #[cfg(target_arch = "aarch64")]
    std::arch::global_asm!(
        ".text",
        ".p2align 2",
        ".globl plenty_actor_enter",
        ".hidden plenty_actor_enter",
        ".type plenty_actor_enter,%function",
        "plenty_actor_enter:",
        "stp x19, x20, [x0, #0]",
        "stp x21, x22, [x0, #16]",
        "stp x23, x24, [x0, #32]",
        "stp x25, x26, [x0, #48]",
        "stp x27, x28, [x0, #64]",
        "stp x29, x30, [x0, #80]",
        "mov x9, sp",
        "str x9, [x0, #96]",
        "stp d8, d9, [x0, #112]",
        "stp d10, d11, [x0, #128]",
        "stp d12, d13, [x0, #144]",
        "stp d14, d15, [x0, #160]",
        // A real frame keeps the ordinary return independent of actor memory.
        "stp x29, x30, [sp, #-16]!",
        "mov x29, sp",
        "mov x0, x2",
        "blr x1",
        "ldp x29, x30, [sp], #16",
        "mov x0, #0",
        "ret",
        ".size plenty_actor_enter, . - plenty_actor_enter",
        ".p2align 2",
        ".globl plenty_actor_resume",
        ".hidden plenty_actor_resume",
        ".type plenty_actor_resume,%function",
        "plenty_actor_resume:",
        "ldp x19, x20, [x0, #0]",
        "ldp x21, x22, [x0, #16]",
        "ldp x23, x24, [x0, #32]",
        "ldp x25, x26, [x0, #48]",
        "ldp x27, x28, [x0, #64]",
        "ldp x29, x30, [x0, #80]",
        "ldr x9, [x0, #96]",
        "ldp d8, d9, [x0, #112]",
        "ldp d10, d11, [x0, #128]",
        "ldp d12, d13, [x0, #144]",
        "ldp d14, d15, [x0, #160]",
        "mov sp, x9",
        "mov x0, x1",
        "ret",
        ".size plenty_actor_resume, . - plenty_actor_resume",
    );

    /// Called after a trap is reported. Returns only when no handler
    /// is running on this thread, and the process then exits as before.
    pub(crate) fn recover(kind: TrapKind) {
        let resume = RECOVERY.with(Cell::get);
        if resume.is_null() {
            return;
        }
        // SAFETY: `resume` was filled by the enter call that is still on this
        // thread's stack, below every frame being abandoned.
        unsafe { plenty_actor_resume(resume, kind as u64) }
    }

    #[cfg(target_env = "gnu")]
    pub(super) use delivery::handoff;

    #[cfg(target_env = "gnu")]
    pub(crate) fn wait_selector(selector: i32, deadline: u64) -> i64 {
        if !WORKER.with(Cell::get) {
            return -i64::from(libc::ENOTSUP);
        }
        worker::poll((deadline != 0).then_some(deadline), selector)
    }

    fn live(heap: i64) -> Option<usize> {
        let index = usize::try_from(heap).ok().filter(|&i| i < MAX_HEAPS)?;
        owns(index).then_some(index)
    }

    /// Runs a compiled `__actor_run` adapter with `heap` current. Returns 0
    /// when the handler returned (its result is in `storage`), or the
    /// `TrapKind` when it trapped; `TRAP_KIND` reports that kind again.
    ///
    /// # Safety
    /// `entry` is the compiler's adapter for `storage`'s task layout.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn plenty_actor_run(
        heap: i64,
        storage: *mut u8,
        entry: unsafe extern "C" fn(*mut u8) -> *mut u8,
    ) -> i64 {
        check_owner();
        let Some(index) = live(heap) else {
            crate::fail("std.actor: the actor heap is not live");
        };
        if !RECOVERY.with(Cell::get).is_null() {
            crate::fail("std.actor: a handler cannot run another handler");
        }
        let depth = NATIVE_DEPTH.with(Cell::get);
        let caller = crate::CALLER.with(Cell::get);
        let queue = crate::memory::save_queue();
        let mut resume = Resume([0; RESUME_WORDS]);
        CURRENT.with(|current| current.set(index + 1));
        RECOVERY.with(|recovery| recovery.set(&mut resume));
        REPORT.with(|report| report.set(Some(crate::trap_report::contained)));
        // SAFETY: the adapter reads its arguments from `storage` and writes
        // the result there; `resume` outlives the call.
        let status = unsafe { plenty_actor_enter(&mut resume, entry, storage) };
        RECOVERY.with(|recovery| recovery.set(std::ptr::null_mut()));
        if status != 0 && delivery::active() {
            delivery::end();
        }
        CURRENT.with(|current| current.set(0));
        if status != 0 {
            // Any other contained trap inside an arena call abandons `within`
            // too. Its arena was allocated in this heap, which is discarded.
            ARENA.with(|slot| slot.set(std::ptr::null_mut()));
            ARENA_RESUME.with(|slot| slot.set(std::ptr::null_mut()));
            // Thread-local runtime state the abandoned frames may have changed.
            crate::CALLER.with(|current| current.set(caller));
            NATIVE_DEPTH.with(|slot| slot.set(depth));
            crate::memory::restore_queue(queue);
            LAST_TRAP.with(|last| last.set(status as i64));
        }
        status as i64
    }

    pub(crate) fn running() -> bool {
        !RECOVERY.with(Cell::get).is_null()
    }

    pub(crate) fn contained_report() -> Option<Report> {
        if running() {
            REPORT.with(Cell::get)
        } else {
            None
        }
    }

    pub(crate) fn allocator_registration_allowed() -> bool {
        CURRENT.with(Cell::get) == 0 && !running() && ARENA.with(Cell::get).is_null()
    }

    // ---------------------------------------------------------- operations

    /// Reserves the heap range once. Runtime globals that std initializes on
    /// first use are initialized here, outside every heap: one created by a
    /// handler would live in a heap that is later discarded.
    pub(super) fn prepare() -> i64 {
        check_owner();
        if !BASE.load(Ordering::Acquire).is_null() {
            return 0;
        }
        // Linux supports 4, 16 and 64 KiB pages on AArch64. Both slot
        // boundaries and commit increments must be multiples of a page.
        // SAFETY: sysconf has no pointer arguments.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page <= 0 || !COMMIT_STEP.is_multiple_of(page as usize) {
            OWNER.store(0, Ordering::Release);
            return RESERVE_FAILED;
        }
        PAGE_BYTES.store(page as usize, Ordering::Relaxed);
        drop(std::io::stdout().lock());
        drop(std::io::stderr().lock());
        drop(std::io::stdin().lock());
        // SAFETY: a fresh anonymous reservation; nothing is accessible.
        let base = unsafe {
            mmap(
                std::ptr::null_mut(),
                SLOT_BYTES * MAX_HEAPS,
                PROT_NONE,
                MAP_PRIVATE_ANONYMOUS_NORESERVE,
                -1,
                0,
            )
        };
        if base as isize == -1 {
            // No heap/table state was published. A later caller may retry.
            OWNER.store(0, Ordering::Release);
            return RESERVE_FAILED;
        }
        BASE.store(base, Ordering::Release);
        0
    }

    /// Returns a heap's pages to the OS and makes them inaccessible again.
    ///
    /// Fresh pages replace the used ones. Protecting the used ones instead
    /// would merge them with the rest of the reservation, which the kernel
    /// then counts as written: a core dump would hold all 64 GiB, and a crash
    /// would wait while a piped `core_pattern` handler reads it.
    ///
    /// # Safety
    /// The range is committed memory of a slot that only this thread uses,
    /// and no reference into it remains.
    unsafe fn retire(start: *mut u8, bytes: usize) {
        // SAFETY: the caller owns the range, which lies in the reservation.
        unsafe {
            let fresh = mmap(
                start,
                bytes,
                PROT_NONE,
                MAP_PRIVATE_ANONYMOUS_NORESERVE | MAP_FIXED,
                -1,
                0,
            );
            // Out of mappings: a failed call leaves the old pages in place.
            if fresh != start {
                madvise(start, bytes, MADV_DONTNEED);
                mprotect(start, bytes, PROT_NONE);
            }
        }
    }

    pub(super) fn create(limit: i64) -> i64 {
        let Some(limit) = usize::try_from(limit)
            .ok()
            .filter(|&limit| (1..=SLOT_BYTES).contains(&limit))
        else {
            return BAD_LIMIT;
        };
        let prepared = prepare();
        if prepared != 0 {
            return prepared;
        }
        let claimant = token();
        let Some(index) = SLOTS.iter().position(|slot| {
            slot.owner.load(Ordering::Relaxed) == 0
                && slot
                    .owner
                    .compare_exchange(0, claimant, Ordering::Acquire, Ordering::Relaxed)
                    .is_ok()
        }) else {
            return TABLE_FULL;
        };
        // SAFETY: discard resets the heap before releasing its slot.
        unsafe { (*SLOTS[index].heap.get()).limit = limit };
        index as i64
    }

    /// Closes the heap's open file owners and returns its pages to the OS,
    /// without running any destructor. Returns the number of descriptors
    /// closed, PINNED if retirement must be retried, or -1 for an invalid heap.
    pub(super) fn discard(heap: i64) -> i64 {
        let Some(index) = live(heap) else {
            return -1;
        };
        if CURRENT.with(Cell::get) == index + 1 {
            return -1;
        }
        let target = &SLOTS[index];
        if !target.shared.load(Ordering::Relaxed).is_null() {
            let mut life = target.delivery.lock().unwrap();
            life.open = false;
            if life.pins != 0 {
                // Scheduler can start a replacement immediately on another
                // physical heap, then retry retirement on this owner.
                return PINNED;
            }
            worker::forget(index);
        }
        let mut closed = 0;
        let mut positions = 0..MAX_DESCRIPTORS;
        loop {
            let resource = {
                let mut descriptors = DESCRIPTORS.lock().unwrap();
                // Only this thread can register owners from this heap. No
                // entry moves, so slots already scanned stay exhausted for it.
                positions.find_map(|pos| {
                    descriptors[pos].take_if(|entry| owner(entry.pointer()) == Some(index))
                })
            };
            // Release the registry before close. A slow descriptor must not
            // hold up registration or retirement on other workers.
            // SAFETY: the owner keeps the detached resource mapped until all
            // its closes finish, and no handler is using it during discard.
            closed += i64::from(match resource {
                Some(DescriptorOwner::File(file)) => {
                    #[cfg(target_env = "gnu")]
                    activation::closing_file(index, file);
                    unsafe { crate::files::abandon(file) }
                }
                Some(DescriptorOwner::Token(token)) => unsafe {
                    crate::control::abandon_wake(token)
                },
                None => break,
            });
        }
        // SAFETY: only this thread owns the live physical slot.
        unsafe {
            #[cfg(target_env = "gnu")]
            activation::release(target.activation.get().replace(std::ptr::null_mut()));
            // After the release, which ends any wait on a pool's descriptors.
            #[cfg(target_pointer_width = "64")]
            crate::aggregates::pool::reclaim(index + 1);
            let heap = &mut *target.heap.get();
            if heap.committed > 0 {
                retire(slot(index), heap.committed);
            }
            *heap = EMPTY_HEAP;
        }
        SLOTS[index].used.store(0, Ordering::Relaxed);
        SLOTS[index].committed.store(0, Ordering::Relaxed);
        SLOTS[index].stack_bytes.store(0, Ordering::Relaxed);
        target.shared.store(std::ptr::null_mut(), Ordering::Relaxed);
        target.owner.store(0, Ordering::Release);
        closed
    }

    pub(super) fn operate(op: i64, argument: i64) -> i64 {
        // Unit harnesses retain library dispatch semantics; integration tests
        // exercise the Cargo executable feature with the real router.
        // Libraries lack the router and must remain safely unsupported on
        // every caller thread, without acquiring a process-wide actor owner.
        let routed = cfg!(all(plenty_runtime_embedded, not(test)));
        if op == SUPPORTED {
            return i64::from(routed);
        }
        if !routed && matches!(op, CREATE | PREPARE) {
            return UNSUPPORTED;
        }
        if matches!(op, PREPARE_WORKERS | WORKER_ENTER) {
            if !cfg!(all(plenty_runtime_embedded, target_env = "gnu", not(test))) {
                return UNSUPPORTED;
            }
            return if op == PREPARE_WORKERS {
                prepare()
            } else {
                enter_worker()
            };
        }
        if op == TRAP_KIND {
            return LAST_TRAP.with(Cell::get);
        }
        if op == MEMORY_TRAP {
            crate::fail_kind(
                TrapKind::Memory,
                "std.actor: no memory to copy the text of an actor node",
            );
        }
        if BASE.load(Ordering::Acquire).is_null() {
            // Queries before initialization need no owner and must not read
            // slot metadata while initialization is in progress.
            match op {
                USED_TOTAL | COMMITTED_TOTAL | LIVE_COUNT | STACK_RESERVED => return 0,
                USED | DELIVERY_USED | DELIVERY_RESERVED | DISCARD => return -1,
                SWITCH if argument < 0 => return -1,
                _ => {}
            }
        }
        // The totals read only atomics, so any thread may ask.
        let sum = |counter: fn(&HeapSlot) -> &AtomicUsize| -> i64 {
            SLOTS
                .iter()
                .map(|slot| counter(slot).load(Ordering::Relaxed) as i64)
                .sum()
        };
        match op {
            STACK_RESERVED => return sum(|slot| &slot.stack_bytes),
            USED_TOTAL => return sum(|slot| &slot.used),
            COMMITTED_TOTAL => return sum(|slot| &slot.committed),
            LIVE_COUNT => {
                return SLOTS
                    .iter()
                    .filter(|slot| slot.owner.load(Ordering::Acquire) != 0)
                    .count() as i64;
            }
            _ => {}
        }
        check_owner();
        match op {
            DELIVERY_KEY => delivery::publish(argument),
            DELIVERY_USED => delivery::used(argument),
            DELIVERY_RESERVED => delivery::reserved(argument),
            DELIVERY_BEGIN => delivery::begin(argument),
            DELIVERY_PIN_EXIT => delivery::pin(argument, false),
            DELIVERY_ROUTE => delivery::route(),
            DELIVERY_UNRESERVE => delivery::unreserve(argument),
            WORKER_LEAVE if WORKER.with(Cell::get) => {
                leave_worker();
                0
            }
            WORKER_TOKEN if WORKER.with(Cell::get) => i64::try_from(token()).unwrap_or(-1),
            WORKER_TOKEN => -1,
            WORKER_FD => worker::wake_fd().map_or_else(|code| -i64::from(code), i64::from),
            WORKER_SIGNAL => {
                worker::signal(argument as i32);
                0
            }
            WORKER_WAIT => worker::wait((argument != 0).then_some(argument as u64)),
            WORKER_REAP => worker::reap(),
            WORKER_RETIRE => worker::retire(argument),
            DELIVERY_RESTORE => delivery::restore(),
            DELIVERY_END => delivery::end(),
            CREATE => create(argument),
            #[cfg(target_env = "gnu")]
            PARKED => i64::from(activation::parked(argument)),
            #[cfg(target_env = "gnu")]
            IO_WAITING => i64::from(activation::waiting(argument)),
            #[cfg(not(target_env = "gnu"))]
            PARKED | IO_WAITING => 0,
            PREPARE => prepare(),
            DISCARD => discard(argument),
            USED => {
                live(argument).map_or(-1, |index| SLOTS[index].used.load(Ordering::Relaxed) as i64)
            }
            TRAP_KIND => LAST_TRAP.with(Cell::get),
            SWITCH => {
                let next = if argument < 0 {
                    0
                } else {
                    match live(argument) {
                        Some(index) => index + 1,
                        None => crate::fail("std.actor: the actor heap is not live"),
                    }
                };
                CURRENT.with(|current| current.replace(next)) as i64 - 1
            }
            _ => crate::fail("std.actor: unknown heap operation"),
        }
    }
    #[cfg(test)]
    fn in_probe_process() -> bool {
        // The global router fixes the serial controller for the process.
        const CHILD: &str = "PLENTY_ACTOR_HEAP_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            unsafe { libc::alarm(20) };
            return true;
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--nocapture",
                "--exact",
                std::thread::current().name().unwrap(),
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        false
    }

    #[cfg(test)]
    mod initialization_tests {
        use super::*;

        #[test]
        fn unsupported_entries_neither_claim_nor_require_an_owner() {
            std::thread::scope(|scope| {
                for _ in 0..8 {
                    scope.spawn(|| {
                        assert_eq!(operate(CREATE, 4096), UNSUPPORTED);
                        assert_eq!(operate(PREPARE, 0), UNSUPPORTED);
                        assert_eq!(operate(PREPARE_WORKERS, 0), UNSUPPORTED);
                        assert_eq!(operate(WORKER_ENTER, 0), UNSUPPORTED);
                    });
                }
            });
        }

        #[test]
        fn concurrent_first_calls_grant_exactly_one_owner() {
            let owner = AtomicUsize::new(0);
            let start = std::sync::Barrier::new(16);
            std::thread::scope(|scope| {
                let results = (1..=16)
                    .map(|token| {
                        let (owner, start) = (&owner, &start);
                        scope.spawn(move || {
                            start.wait();
                            claim_owner(owner, token)
                        })
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    results
                        .into_iter()
                        .map(|result| result.join().unwrap())
                        .filter(|claimed| *claimed)
                        .count(),
                    1
                );
            });
            let winner = owner.load(Ordering::Acquire);
            assert!(claim_owner(&owner, winner));
            assert!(!claim_owner(&owner, winner + 1));
        }
    }

    #[cfg(target_env = "gnu")]
    pub(super) mod activation;
    #[cfg(target_env = "gnu")]
    mod socket_wait;

    #[cfg(test)]
    mod recovery_tests {
        use super::*;

        unsafe extern "C" fn returns(_: *mut u8) -> *mut u8 {
            std::ptr::null_mut()
        }

        unsafe extern "C" fn resumes(storage: *mut u8) -> *mut u8 {
            // SAFETY: the test passes the live enter call's recovery frame.
            unsafe { plenty_actor_resume(storage.cast(), 37) }
        }

        // The callback deliberately violates the normal return convention,
        // then jumps directly to recovery. The wrapper verifies every AAPCS64
        // preserved GP/FP value while preserving the Rust caller's own state.
        #[cfg(target_arch = "aarch64")]
        std::arch::global_asm!(
            ".text",
            ".p2align 2",
            ".globl plenty_test_actor_registers",
            ".hidden plenty_test_actor_registers",
            ".type plenty_test_actor_registers,%function",
            "plenty_test_actor_registers:",
            "sub sp, sp, #176",
            "stp x19, x20, [sp, #0]",
            "stp x21, x22, [sp, #16]",
            "stp x23, x24, [sp, #32]",
            "stp x25, x26, [sp, #48]",
            "stp x27, x28, [sp, #64]",
            "stp x29, x30, [sp, #80]",
            "stp d8, d9, [sp, #96]",
            "stp d10, d11, [sp, #112]",
            "stp d12, d13, [sp, #128]",
            "stp d14, d15, [sp, #144]",
            "str x3, [sp, #160]",
            "mov x19, #100",
            "mov x20, #101",
            "mov x21, #102",
            "mov x22, #103",
            "mov x23, #104",
            "mov x24, #105",
            "mov x25, #106",
            "mov x26, #107",
            "mov x27, #108",
            "mov x28, #109",
            "mov x29, #110",
            "mov x9, #200",
            "fmov d8, x9",
            "mov x9, #201",
            "fmov d9, x9",
            "mov x9, #202",
            "fmov d10, x9",
            "mov x9, #203",
            "fmov d11, x9",
            "mov x9, #204",
            "fmov d12, x9",
            "mov x9, #205",
            "fmov d13, x9",
            "mov x9, #206",
            "fmov d14, x9",
            "mov x9, #207",
            "fmov d15, x9",
            "bl plenty_actor_enter",
            "ldr x9, [sp, #160]",
            "str x19, [x9, #0]",
            "str x20, [x9, #8]",
            "str x21, [x9, #16]",
            "str x22, [x9, #24]",
            "str x23, [x9, #32]",
            "str x24, [x9, #40]",
            "str x25, [x9, #48]",
            "str x26, [x9, #56]",
            "str x27, [x9, #64]",
            "str x28, [x9, #72]",
            "str x29, [x9, #80]",
            "str d8, [x9, #88]",
            "str d9, [x9, #96]",
            "str d10, [x9, #104]",
            "str d11, [x9, #112]",
            "str d12, [x9, #120]",
            "str d13, [x9, #128]",
            "str d14, [x9, #136]",
            "str d15, [x9, #144]",
            "ldp x19, x20, [sp, #0]",
            "ldp x21, x22, [sp, #16]",
            "ldp x23, x24, [sp, #32]",
            "ldp x25, x26, [sp, #48]",
            "ldp x27, x28, [sp, #64]",
            "ldp x29, x30, [sp, #80]",
            "ldp d8, d9, [sp, #96]",
            "ldp d10, d11, [sp, #112]",
            "ldp d12, d13, [sp, #128]",
            "ldp d14, d15, [sp, #144]",
            "add sp, sp, #176",
            "ret",
            ".size plenty_test_actor_registers, .-plenty_test_actor_registers",
            ".p2align 2",
            ".globl plenty_test_actor_clobber",
            ".hidden plenty_test_actor_clobber",
            ".type plenty_test_actor_clobber,%function",
            "plenty_test_actor_clobber:",
            "mov x19, #0",
            "mov x20, #0",
            "mov x21, #0",
            "mov x22, #0",
            "mov x23, #0",
            "mov x24, #0",
            "mov x25, #0",
            "mov x26, #0",
            "mov x27, #0",
            "mov x28, #0",
            "mov x29, #0",
            "fmov d8, xzr",
            "fmov d9, xzr",
            "fmov d10, xzr",
            "fmov d11, xzr",
            "fmov d12, xzr",
            "fmov d13, xzr",
            "fmov d14, xzr",
            "fmov d15, xzr",
            "mov x1, #37",
            "b plenty_actor_resume",
            ".size plenty_test_actor_clobber, .-plenty_test_actor_clobber",
        );

        #[cfg(target_arch = "aarch64")]
        #[test]
        fn nonlocal_recovery_restores_aapcs64_preserved_registers() {
            unsafe extern "C" {
                fn plenty_test_actor_registers(
                    resume: *mut Resume,
                    entry: unsafe extern "C" fn(*mut u8) -> *mut u8,
                    storage: *mut u8,
                    observed: *mut u64,
                ) -> u64;
                fn plenty_test_actor_clobber(storage: *mut u8) -> *mut u8;
            }
            for _ in 0..128 {
                let mut resume = Resume([0; RESUME_WORDS]);
                let mut observed = [0; 19];
                // SAFETY: the wrapper's callback only resumes this live frame.
                let status = unsafe {
                    plenty_test_actor_registers(
                        &mut resume,
                        plenty_test_actor_clobber,
                        (&raw mut resume).cast(),
                        observed.as_mut_ptr(),
                    )
                };
                assert_eq!(status, 37);
                assert_eq!(&observed[..11], &(100..111).collect::<Vec<_>>());
                assert_eq!(&observed[11..], &(200..208).collect::<Vec<_>>());
            }
        }

        #[test]
        fn normal_return_and_repeated_nonlocal_recovery() {
            for _ in 0..128 {
                let mut frame = Resume([0; RESUME_WORDS]);
                // SAFETY: each adapter either returns or resumes this enter.
                unsafe {
                    assert_eq!(
                        plenty_actor_enter(&mut frame, returns, std::ptr::null_mut()),
                        0
                    );
                    assert_eq!(
                        plenty_actor_enter(&mut frame, resumes, (&raw mut frame).cast()),
                        37
                    );
                }
            }
        }
    }
}

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
mod native {
    use super::*;

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    pub(crate) const MAX_HEAPS: usize = 0;
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    pub(crate) fn current_heap() -> usize {
        0
    }
    pub(crate) fn outside<R>(f: impl FnOnce() -> R) -> R {
        f()
    }
    pub(crate) fn recover(_: TrapKind) {}
    pub(crate) fn allocator_registration_allowed() -> bool {
        true
    }
    #[cfg(feature = "allocation-checks")]
    pub(crate) fn in_heap(_: *const u8) -> bool {
        false
    }

    pub(crate) fn foreign(_: *const u8) -> bool {
        false
    }

    /// No routing on this target: library allocations use System, and an
    /// allocation failure inside `within` aborts as it would elsewhere.
    pub(crate) struct Arena;

    impl Arena {
        pub(crate) fn new(_: usize) -> Option<Self> {
            Some(Self)
        }
    }

    pub(crate) fn within<R>(_: &mut Arena, job: impl FnOnce() -> R) -> Option<R> {
        Some(job())
    }

    pub(crate) fn abandon_arena_call() {}

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    pub(crate) fn file_cleanup_required() -> bool {
        false
    }
    pub(crate) fn track_file(_: *mut crate::files::File) -> bool {
        true
    }
    pub(crate) fn untrack_file(_: *mut crate::files::File) {}
    pub(crate) fn track_token(_: *mut crate::control::Token) -> bool {
        true
    }
    pub(crate) fn untrack_token(_: *mut crate::control::Token) {}
    pub(crate) fn running() -> bool {
        false
    }
    pub(crate) fn contained_report() -> Option<Report> {
        None
    }

    /// Never reached: no heap can be created on this target.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn plenty_actor_run(
        _heap: i64,
        _storage: *mut u8,
        _entry: unsafe extern "C" fn(*mut u8) -> *mut u8,
    ) -> i64 {
        crate::fail("std.actor: actor heaps are not supported on this target")
    }

    pub(super) fn operate(op: i64, _argument: i64) -> i64 {
        match op {
            CREATE | PREPARE | PREPARE_WORKERS => UNSUPPORTED,
            USED_TOTAL | COMMITTED_TOTAL | LIVE_COUNT | TRAP_KIND | STACK_RESERVED => 0,
            PARKED | IO_WAITING | SUPPORTED => 0,
            DISCARD | USED | SWITCH => -1,
            _ => -1,
        }
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
pub(crate) use native::activation::{
    actor_watch, current_selector, expand_event, forget_peer, peer_token, set_peer,
};

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
pub(crate) use native::wait_selector;

/// Called after an actor's immediate readiness probe found nothing. An
/// unretained hook or a target without stacks must never enter a blocking poll.
#[cfg(target_os = "linux")]
pub(crate) fn park_io(
    _fd: i32,
    _flags: i16,
    _cancel: i32,
    _nanos: u64,
) -> Result<(), crate::text_io::Error> {
    #[cfg(all(
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    {
        native::activation::park_io(_fd, _flags, _cancel, _nanos)
    }
    #[cfg(not(all(
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )))]
    {
        Err(crate::text_io::Kind::Unsupported.into())
    }
}

/// Make the running actor yield at its next checkpoint, after native work that
/// took as long as many ordinary checkpoints. Does nothing outside an actor.
pub(crate) fn end_turn() {
    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    native::activation::end_turn();
}

pub(crate) fn stack_bounds() -> Option<(usize, usize)> {
    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        native::activation::stack_bounds()
    }
    #[cfg(not(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    {
        None
    }
}

type ActorEntry = unsafe extern "C" fn(*mut u8) -> *mut u8;

#[derive(Clone, Copy, Default)]
struct StageLoan {
    state: usize,
    tag: usize,
    stage: usize,
    stage_tag: usize,
    borrowed: bool,
}
thread_local! {
    static STAGE: std::cell::Cell<StageLoan> = const { std::cell::Cell::new(StageLoan { state: 0, tag: 0, stage: 0, stage_tag: 0, borrowed: false }) };
    static NATIVE_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn dispatch(
    state: usize,
    tag: usize,
    stage: usize,
    stage_tag: usize,
    body: impl FnOnce() -> i64,
) -> i64 {
    let old = STAGE.with(|slot| {
        slot.replace(StageLoan {
            state,
            tag,
            stage,
            stage_tag,
            borrowed: false,
        })
    });
    let depth = NATIVE_DEPTH.with(|depth| depth.replace(0));
    let status = body();
    NATIVE_DEPTH.with(|slot| slot.set(depth));
    STAGE.with(|slot| slot.set(old));
    status
}

#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_access(tag: usize) -> usize {
    STAGE.with(|slot| {
        let mut loan = slot.get();
        let binding = if tag == loan.tag {
            loan.state
        } else if tag == loan.stage_tag {
            loan.stage
        } else {
            0
        };
        if binding == 0 || loan.borrowed {
            crate::fail("invalid or reentrant actor context operation");
        }
        loan.borrowed = true;
        slot.set(loan);
        binding
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_native_enter() {
    NATIVE_DEPTH.with(|depth| depth.set(depth.get() + 1));
}

#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_native_leave() {
    NATIVE_DEPTH.with(|depth| depth.set(depth.get() - 1));
}

/// Lend the stage only during this synchronous hook.
///
/// # Safety
/// Each nonzero binding points to exclusively borrowed state identified by its
/// matching type tag for the duration of this dispatch. The compiler's adapter
/// and storage share a layout and remain live until the call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plenty_actor_bound_with_operations(
    heap: i64,
    storage: *mut u8,
    entry: ActorEntry,
    state: usize,
    tag: usize,
    stage: usize,
    stage_tag: usize,
) -> i64 {
    dispatch(state, tag, stage, stage_tag, || unsafe {
        native::plenty_actor_run(heap, storage, entry)
    })
}

#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_checkpoint() {}

#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
)))]
#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_checkpoint_slot() -> *mut i64 {
    std::ptr::null_mut()
}

#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
)))]
#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_resident(_: i64, _: usize, _: usize) -> usize {
    crate::fail("pinned actor activations are unavailable on this target")
}

/// Admit all storage before the stage publishes an actor address.
#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_admit_with_selector(
    limit: i64,
    _frame_bytes: usize,
    _budget: i64,
    _selector: i64,
    _key: i64,
    _resident_bytes: usize,
) -> i64 {
    let heap = native::operate(CREATE, limit);
    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    if heap >= 0
        && !native::activation::admit(
            heap,
            _frame_bytes,
            _budget,
            _selector as i32,
            _key as u64,
            _resident_bytes,
        )
    {
        native::operate(DISCARD, heap);
        return native::RESERVE_FAILED;
    }
    heap
}

/// The private scheduler holds the destination registration and directory locks
/// through this call and node publication. The destination alone may then
/// enter or retire the heap, including when a producer still holds a copy pin.
/// A selector of -1 transfers an unstarted replacement to its constructor.
/// The subsequent home transfer binds its selector before the first turn.
#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_handoff(_key: i64, _worker: i64, _wake: i64, _selector: i64) -> i64 {
    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    return native::handoff(_key, _worker, _wake, _selector);
    #[cfg(not(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )))]
    UNSUPPORTED
}

/// Heap operations for `std.actor`; see the constants above.
#[unsafe(no_mangle)]
pub extern "C" fn plenty_actor_heap(op: i64, argument: i64) -> i64 {
    if op == COUNTER_SCOPE {
        // Counters can be copied into messages and retained after stage drop.
        // Never reuse a scope, even when two stages reuse the same heap slots.
        use std::sync::atomic::{AtomicI64, Ordering};
        static NEXT: AtomicI64 = AtomicI64::new(1);
        return NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .unwrap_or(0);
    }
    if op == END_ACCESS {
        STAGE.with(|slot| {
            let mut loan = slot.get();
            if !loan.borrowed {
                crate::fail("actor context loan already ended");
            }
            loan.borrowed = false;
            slot.set(loan);
        });
        return 0;
    }
    native::operate(op, argument)
}

#[cfg(all(
    test,
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod tests {
    #[test]
    fn actor_release_guards_destructors_through_nested_drop_scopes() {
        use crate::memory::{Header, plenty_actor_release, plenty_retain};
        unsafe extern "C" fn destroy(_: *mut Header) {
            crate::memory::with_nested_drops(|| {
                assert!(!crate::memory::dropping());
                assert_eq!(super::NATIVE_DEPTH.with(|depth| depth.get()), 1);
            });
        }
        let mut object = Header::new(destroy);
        unsafe {
            plenty_retain(&mut object);
            plenty_actor_release(&mut object);
            plenty_actor_release(&mut object);
        }
        assert_eq!(super::NATIVE_DEPTH.with(|depth| depth.get()), 0);
    }

    use super::native::*;
    use super::*;
    use std::alloc::Layout;

    #[test]
    fn heap_allocations_are_limited_reused_and_released() {
        let heap = create(4096);
        assert!(heap >= 0);
        let index = heap as usize;
        let layout = Layout::from_size_align(100, 8).unwrap();
        // SAFETY: the heap is live and owned by this test's thread.
        unsafe {
            let a = heap_alloc(index, layout);
            assert!(!a.is_null());
            assert_eq!(operate(USED, heap), 128);
            heap_free(index, a, layout);
            assert_eq!(operate(USED, heap), 0);
            assert_eq!(heap_alloc(index, layout), a);
            let big = Layout::from_size_align(8192, 8).unwrap();
            assert!(heap_alloc(index, big).is_null());
        }
        assert_eq!(discard(heap), 0);
        assert_eq!(operate(USED, heap), -1);
        assert_eq!(discard(heap), -1);
        assert_eq!(create(0), BAD_LIMIT);
        assert_eq!(create(SLOT_BYTES as i64 + 1), BAD_LIMIT);
        // Cargo test builds have no router, so programs' entry refuses.
        assert_eq!(operate(CREATE, 4096), UNSUPPORTED);
    }

    #[test]
    fn arenas_route_reuse_and_release() {
        let mut arena = Arena::new(4096).unwrap();
        let (first, grown) = within(&mut arena, || {
            let small = Box::new([7u8; 100]);
            let first = std::ptr::from_ref(&*small) as usize;
            drop(small);
            // The freed block is reused, and growth stays in the arena.
            let mut values = Vec::<u8>::with_capacity(100);
            values.extend_from_slice(&[1; 300]);
            let grown = values.as_ptr() as usize;
            std::mem::forget(values);
            (first, grown)
        })
        .unwrap();
        let base = arena.data() as usize;
        assert!((base..base + 4096).contains(&first));
        assert!((base..base + 4096).contains(&grown));
        // The vector reused the box's 128-byte block, then grew to 512.
        assert_eq!(arena.high_water(), 128 + 512);
        // Outside `within`, allocations go to System again.
        let outside = Box::new(0u64);
        assert!(!(base..base + 4096).contains(&(std::ptr::from_ref(&*outside) as usize)));
        // An arena may be dropped on another thread.
        std::thread::spawn(move || drop(arena)).join().unwrap();
    }
}
