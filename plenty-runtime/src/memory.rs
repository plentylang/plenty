//! Intrusive, reentrant destruction without recursion through owned object graphs.
use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::cell::Cell;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering, fence};

/// Tags match the compiler's allocation-free AllocError builtin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AllocError {
    OutOfMemory = 0,
    CapacityOverflow = 1,
}

/// Validate separately so stable Vec APIs need not expose TryReserveErrorKind.
pub(crate) fn checked_capacity<T>(count: usize) -> Result<usize, AllocError> {
    Layout::array::<T>(count).map_err(|_| AllocError::CapacityOverflow)?;
    Ok(count)
}

fn check_growth<T>(buffer: &[T], additional: usize) -> Result<(), AllocError> {
    let count = buffer
        .len()
        .checked_add(additional)
        .ok_or(AllocError::CapacityOverflow)?;
    checked_capacity::<T>(count).map(drop)
}

pub(crate) fn try_reserve<T>(buffer: &mut Vec<T>, additional: usize) -> Result<(), AllocError> {
    check_growth(buffer, additional)?;
    buffer
        .try_reserve_exact(additional)
        .map_err(|_| AllocError::OutOfMemory)
}

/// Amortized growth: `Vec` at least doubles, so repeated appends stay linear.
pub(crate) fn try_reserve_amortized<T>(
    buffer: &mut Vec<T>,
    additional: usize,
) -> Result<(), AllocError> {
    check_growth(buffer, additional)?;
    buffer
        .try_reserve(additional)
        .map_err(|_| AllocError::OutOfMemory)
}

#[repr(C)]
pub(crate) struct Header {
    pub refs: AtomicU64,
    // Literals and objects discarded with a closed scratch scope have no callback.
    pub destroy: Option<unsafe extern "C" fn(*mut Header)>,
}
impl Header {
    /// A closed scratch tree has one lifetime. The no-refcount representation
    /// already used by literals also bypasses the managed destruction queue.
    pub(crate) fn selected(
        _allocator: &crate::allocator::Allocator,
        destroy: unsafe extern "C" fn(*mut Header),
    ) -> Self {
        #[cfg(feature = "scoped-alloc-spike")]
        if _allocator.bulk() {
            return Self {
                refs: AtomicU64::new(u64::MAX),
                destroy: None,
            };
        }
        Self::new(destroy)
    }

    pub fn new(destroy: unsafe extern "C" fn(*mut Header)) -> Self {
        Self {
            refs: AtomicU64::new(1),
            destroy: Some(destroy),
        }
    }

    /// Consume one count and synchronize with every earlier release before the
    /// final owner destroys the payload. This does not synchronize payload use.
    ///
    /// A count of 1 means the caller's reference is the only one, and no other
    /// thread can retain or release concurrently, so the sole owner skips the
    /// locked decrement and leaves the dead count at 1. See "Sole-owner release"
    /// in book/src/design/toolchain/02-architecture/memory.md.
    pub(crate) fn release_last(&self) -> bool {
        let count = self.refs.load(Ordering::Relaxed);
        if count == u64::MAX {
            return false;
        }
        if count == 1 {
            // Synchronizes with the Release decrement that left 1, when
            // another owner wrote it, so its payload use precedes destruction.
            fence(Ordering::Acquire);
            return true;
        }
        let previous = self.refs.fetch_sub(1, Ordering::Release);
        debug_assert!(previous > 0);
        if previous != 1 {
            return false;
        }
        fence(Ordering::Acquire);
        true
    }
}
const _: () = {
    assert!(size_of::<Header>() == 16);
    assert!(align_of::<Header>() == 8);
    assert!(std::mem::offset_of!(Header, destroy) == 8);
};

#[derive(Clone, Copy, Default)]
struct Queue {
    pending: *mut Header,
    dropping: bool,
    provider_state: bool,
    #[cfg(test)]
    depth: usize,
}
thread_local! {
    static QUEUE: Cell<Queue> = const { Cell::new(Queue {
        pending: ptr::null_mut(), dropping: false, provider_state: false,
        #[cfg(test)] depth: 0,
    }) };
}

#[cfg(test)]
pub(crate) fn queue_depth() -> usize {
    QUEUE.with(|q| q.get().depth)
}

/// The drop queue as it was before an actor handler ran.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[derive(Clone, Copy)]
pub(crate) struct SavedQueue(Queue);

/// After a contained trap, `std.actor` restores the queue, abandoning any
/// entries the handler queued: they belong to the heap being discarded.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(crate) fn save_queue() -> SavedQueue {
    SavedQueue(QUEUE.with(Cell::get))
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(crate) fn restore_queue(saved: SavedQueue) {
    QUEUE.with(|q| q.set(saved.0));
}

pub(crate) fn dropping() -> bool {
    QUEUE.with(|q| q.get().dropping)
}

/// A user hook's explicit drops finish synchronously before its next statement.
/// Never hold a RefCell borrow or mutable Rust reference across native callbacks.
pub(crate) fn with_nested_drops<R>(f: impl FnOnce() -> R) -> R {
    with_queue(Queue::default(), f)
}

/// Only automatic provider-state descendants share this protected drain. User
/// hooks and allocator callbacks start ordinary nested queues as usual.
pub(crate) fn with_provider_state_drops(f: impl FnOnce()) {
    if QUEUE.with(|q| q.get().provider_state) {
        f();
    } else {
        with_queue(
            Queue {
                provider_state: true,
                ..Queue::default()
            },
            f,
        );
    }
}

fn with_queue<R>(queue: Queue, f: impl FnOnce() -> R) -> R {
    struct Restore(Queue);
    impl Drop for Restore {
        fn drop(&mut self) {
            QUEUE.with(|q| q.set(self.0));
        }
    }
    #[cfg(test)]
    let queue = Queue {
        depth: queue_depth() + 1,
        ..queue
    };
    let _restore = Restore(QUEUE.with(|q| q.replace(queue)));
    f()
}

/// Resume a dying parent's callback after this child's complete destruction.
/// The parent remains allocated and has already been popped from the queue.
pub(crate) unsafe fn continue_after(parent: *mut Header, child: *mut Header) {
    unsafe {
        QUEUE.with(|q| {
            let mut state = q.get();
            debug_assert!(state.dropping);
            (*parent)
                .refs
                .store(state.pending as u64, Ordering::Relaxed);
            state.pending = parent;
            q.set(state);
        });
        plenty_release(child);
    }
}

/// The null moved-slot sentinel and inline strings (low bit set) own nothing.
pub(crate) fn inert(object: *mut Header) -> bool {
    object.is_null() || object as usize & 1 != 0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_retain(object: *mut Header) {
    // SAFETY: callers supply a live object or the null moved-slot sentinel.
    unsafe {
        if inert(object) || (*object).refs.load(Ordering::Relaxed) == u64::MAX {
            return;
        }
        // Retain has no sole-owner fast path: it also runs through shared
        // borrows, which carry no count, so two threads can both read 1 (a
        // scoped worker and its parent copying one string, or two jobs reading
        // one Shared[list[str]]); a plain store of 2 would lose an increment.
        // An existing live owner permits relaxed retain. Reject overflow
        // before incrementing so concurrent retains cannot reach the sentinel.
        if (*object)
            .refs
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < u64::MAX - 1).then(|| count + 1)
            })
            .is_err()
        {
            crate::fail("reference count overflow");
        }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_release(object: *mut Header) {
    unsafe { release::<false>(object) }
}

/// Generated actor code only needs the native guard when draining destructors.
/// A user destructor can install a fresh drop queue while calling Plenty.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_actor_release(object: *mut Header) {
    unsafe { release::<true>(object) }
}

#[inline(always)]
unsafe fn release<const ACTOR: bool>(object: *mut Header) {
    // SAFETY: each caller consumes exactly one live owned reference. The dead
    // object's count stores the queue link until its destruction callback runs.
    unsafe {
        if inert(object) || !(*object).release_last() {
            return;
        }
        let should_drain = QUEUE.with(|q| {
            let mut state = q.get();
            // No other owner remains after the acquire handoff. Queue links
            // are thread-local and can now reuse the dead count word.
            (*object)
                .refs
                .store(state.pending as u64, Ordering::Relaxed);
            state.pending = object;
            let drain = !state.dropping;
            state.dropping = true;
            q.set(state);
            drain
        });
        if !should_drain {
            return;
        }
        if ACTOR {
            crate::actor_heap::plenty_actor_native_enter();
        }
        loop {
            let next = QUEUE.with(|q| {
                let mut state = q.get();
                let next = state.pending;
                if next.is_null() {
                    state.dropping = false;
                } else {
                    state.pending = (*next).refs.load(Ordering::Relaxed) as *mut Header;
                }
                q.set(state);
                next
            });
            if next.is_null() {
                break;
            }
            ((*next).destroy.expect("owned object destructor"))(next);
        }
        if ACTOR {
            crate::actor_heap::plenty_actor_native_leave();
        }
    }
}

fn try_flex_layout<H, E>(count: usize) -> Result<Layout, AllocError> {
    Layout::array::<E>(count)
        .ok()
        .and_then(|tail| Layout::new::<H>().extend(tail).ok())
        .map(|(layout, _)| layout.pad_to_align())
        .ok_or(AllocError::CapacityOverflow)
}
/// Common object layout, excluding any allocator-provenance prefix. The legacy
/// helpers below use the global allocator. Selected box/list constructors add
/// an owning prefix and use their provider instead; see "Allocator provenance"
/// in book/src/design/toolchain/02-architecture/memory.md.
pub(crate) fn object_layout<H, E>(count: usize) -> Result<Layout, AllocError> {
    let object = try_flex_layout::<H, E>(count)?;
    assert!(
        object.size() != 0,
        "runtime allocations require a nonzero header"
    );
    Ok(object)
}

/// Return an uninitialized object and, for individually released objects,
/// the block the caller must move into the prefix immediately before it.
pub(crate) fn selected_object<H, E, P>(
    allocator: &crate::allocator::Allocator,
    count: usize,
) -> Result<(*mut H, Option<crate::allocator::Block>), AllocError> {
    let object = object_layout::<H, E>(count)?;
    #[cfg(feature = "scoped-alloc-spike")]
    if allocator.bulk() {
        // SAFETY: callers write the complete box, collection or text before
        // publication. The block itself never escapes as a byte view.
        let mut range = unsafe { allocator.for_overwrite(object)? };
        // SAFETY: this range borrows storage from the entire scope. No
        // callback needs a prefix, and dropping the range releases nothing.
        return Ok((unsafe { range.as_mut_ptr().cast() }, None));
    }
    let (whole, offset) = Layout::new::<P>()
        .extend(object)
        .map_err(|_| AllocError::CapacityOverflow)?;
    assert_eq!(offset, size_of::<P>());
    // SAFETY: same initialization contract, with a private owner prefix.
    let mut block = unsafe { allocator.for_overwrite(whole.pad_to_align())? };
    // SAFETY: the layout contains the aligned prefix and the complete object.
    let out = unsafe { block.as_mut_ptr().add(offset).cast() };
    Ok((out, Some(block)))
}

pub(crate) fn try_allocate<H, E>(count: usize) -> Result<*mut H, AllocError> {
    try_allocate_with::<H, E>(count, alloc_zeroed)
}

/// [`try_allocate`] without zeroing, for an object whose header and every
/// element the caller writes before anything reads them, such as a copied
/// string. Freeing and allocation accounting are the same as for zeroed
/// storage.
pub(crate) fn try_allocate_uninit<H, E>(count: usize) -> Result<*mut H, AllocError> {
    try_allocate_with::<H, E>(count, std::alloc::alloc)
}

fn try_allocate_with<H, E>(
    count: usize,
    allocate: unsafe fn(Layout) -> *mut u8,
) -> Result<*mut H, AllocError> {
    let layout = object_layout::<H, E>(count)?;
    // SAFETY: the checked layout has a nonzero size. Null means no allocation
    // was obtained, so returning an error leaves nothing to deallocate.
    let pointer = unsafe { allocate(layout) };
    if pointer.is_null() {
        Err(AllocError::OutOfMemory)
    } else {
        Ok(pointer.cast())
    }
}
pub(crate) unsafe fn free<H, E>(pointer: *mut H, count: usize) {
    // SAFETY: pointer/count match the try_allocate call that created it.
    unsafe {
        let layout = object_layout::<H, E>(count).expect("live allocation layout");
        dealloc(pointer.cast(), layout);
    }
}

#[cfg(test)]
mod allocator_tests {
    use super::*;
    #[repr(C, align(64))]
    struct Aligned([u8; 64]);
    #[test]
    fn allocations_are_aligned_and_zeroed() {
        let object = try_allocate::<Aligned, u128>(3).unwrap();
        assert_eq!(object as usize % 64, 0);
        unsafe {
            assert!((*object).0.iter().all(|b| *b == 0));
            let tail = object.add(1).cast::<u128>();
            assert!((0..3).all(|i| tail.add(i).read() == 0));
            free::<Aligned, u128>(object, 3);
        }
    }
}

#[cfg(test)]
mod reserve_tests {
    use super::*;

    #[test]
    fn exact_and_amortized_reserve_reject_the_same_counts() {
        let mut bytes = vec![0u8];
        for additional in [usize::MAX, isize::MAX as usize] {
            assert_eq!(
                try_reserve(&mut bytes, additional),
                Err(AllocError::CapacityOverflow)
            );
            assert_eq!(
                try_reserve_amortized(&mut bytes, additional),
                Err(AllocError::CapacityOverflow)
            );
        }
        try_reserve_amortized(&mut bytes, 1).unwrap();
        assert!(bytes.capacity() >= 2);
    }
}

#[cfg(test)]
mod sharing_tests {
    use super::*;
    use std::sync::{Arc, Barrier, atomic::AtomicUsize};

    #[repr(C)]
    struct Shared {
        header: Header,
        destroyed: Arc<AtomicUsize>,
        writes: [AtomicUsize; 4],
    }

    unsafe extern "C" fn destroy(header: *mut Header) {
        // SAFETY: the sole final release owns this Box and has acquired every
        // worker's preceding release. The count itself is now a queue link.
        let object = unsafe { Box::from_raw(header.cast::<Shared>()) };
        for slot in &object.writes {
            assert_eq!(slot.load(Ordering::Relaxed), 1);
        }
        assert_eq!(object.destroyed.fetch_add(1, Ordering::Relaxed), 0);
    }

    fn new_shared(destroyed: &Arc<AtomicUsize>) -> *mut Shared {
        Box::into_raw(Box::new(Shared {
            header: Header::new(destroy),
            destroyed: destroyed.clone(),
            writes: std::array::from_fn(|_| AtomicUsize::new(1)),
        }))
    }

    #[test]
    fn sole_owner_release_destroys_without_decrementing() {
        let destroyed = Arc::new(AtomicUsize::new(0));
        let object = new_shared(&destroyed);
        unsafe {
            plenty_retain(object.cast());
            assert_eq!((*object).header.refs.load(Ordering::Relaxed), 2);
            // Two owners take the decrement; the remaining sole owner does not.
            assert!(!(*object).header.release_last());
            assert_eq!((*object).header.refs.load(Ordering::Relaxed), 1);
            assert!((*object).header.release_last());
            assert_eq!((*object).header.refs.load(Ordering::Relaxed), 1);
            destroy(object.cast());
        }
        assert_eq!(destroyed.load(Ordering::Relaxed), 1);
        let destroyed = Arc::new(AtomicUsize::new(0));
        unsafe { plenty_release(new_shared(&destroyed).cast()) };
        assert_eq!(destroyed.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn racing_final_releases_destroy_once() {
        // Two owners on two threads release together: whichever decrements
        // second may see 1 and take the sole-owner path, never both.
        for _ in 0..2000 {
            let destroyed = Arc::new(AtomicUsize::new(0));
            let object = new_shared(&destroyed);
            unsafe { plenty_retain(object.cast()) };
            let address = object.expose_provenance();
            let barrier = Barrier::new(2);
            std::thread::scope(|scope| {
                for worker in 0..2 {
                    let barrier = &barrier;
                    scope.spawn(move || {
                        let object = ptr::with_exposed_provenance_mut::<Shared>(address);
                        barrier.wait();
                        unsafe {
                            (*object).writes[worker].store(1, Ordering::Relaxed);
                            plenty_release(object.cast());
                        }
                    });
                }
            });
            assert_eq!(destroyed.load(Ordering::Relaxed), 1);
        }
    }

    #[test]
    fn owner_handed_to_another_thread_releases_there() {
        // A retain made on a worker and joined before the original owner's
        // release is visible to it, so that release decrements atomically and
        // the worker's copy, sent back, is the sole owner that destroys.
        let destroyed = Arc::new(AtomicUsize::new(0));
        let object = new_shared(&destroyed);
        let address = object.expose_provenance();
        let copy = std::thread::spawn(move || {
            let object = ptr::with_exposed_provenance_mut::<Shared>(address);
            unsafe { plenty_retain(object.cast()) };
            address
        })
        .join()
        .unwrap();
        unsafe {
            assert!(!(*object).header.release_last());
            assert_eq!(destroyed.load(Ordering::Relaxed), 0);
        }
        std::thread::spawn(move || unsafe {
            plenty_release(ptr::with_exposed_provenance_mut::<Shared>(copy).cast());
        })
        .join()
        .unwrap();
        assert_eq!(destroyed.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn concurrent_retain_release_has_one_synchronized_final_destructor() {
        for _ in 0..32 {
            let destroyed = Arc::new(AtomicUsize::new(0));
            let object = Box::into_raw(Box::new(Shared {
                header: Header::new(destroy),
                destroyed: destroyed.clone(),
                writes: std::array::from_fn(|_| AtomicUsize::new(0)),
            }));
            let barrier = Barrier::new(4);
            // Allocate one live ownership count per worker before publishing
            // the exposed address. All shared payload writes are atomic.
            for _ in 1..4 {
                unsafe { plenty_retain(object.cast()) };
            }
            let address = object.expose_provenance();
            std::thread::scope(|scope| {
                for worker in 0..4 {
                    let barrier = &barrier;
                    scope.spawn(move || {
                        let object = ptr::with_exposed_provenance_mut::<Shared>(address);
                        barrier.wait();
                        for _ in 0..1000 {
                            unsafe {
                                plenty_retain(object.cast());
                                plenty_release(object.cast());
                            }
                        }
                        unsafe {
                            (*object).writes[worker].store(1, Ordering::Relaxed);
                            plenty_release(object.cast());
                        }
                    });
                }
            });
            assert_eq!(destroyed.load(Ordering::Relaxed), 1);
        }
    }
}
