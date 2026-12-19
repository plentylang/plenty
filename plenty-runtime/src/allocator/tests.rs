use super::*;
use std::sync::Arc;
use std::thread;

#[derive(Default)]
struct Counts {
    allocations: AtomicUsize,
    releases: AtomicUsize,
    drops: AtomicUsize,
    clean: AtomicUsize,
    final_thread: Mutex<Option<thread::ThreadId>>,
}
struct Policy {
    parent: Allocator,
    counts: Arc<Counts>,
    exhausted: bool,
}
impl Provider for Policy {
    fn allocate(&mut self, layout: Layout) -> Result<Block, AllocError> {
        self.counts.allocations.fetch_add(1, Ordering::Relaxed);
        if self.exhausted {
            return Err(AllocError::OutOfMemory);
        }
        let mut block = self.parent.allocate(layout)?;
        // A provider can supply a cached block containing its own data.
        block.bytes_mut().fill(97);
        Ok(block)
    }
    fn release(&mut self, block: Block) {
        self.counts.releases.fetch_add(1, Ordering::Relaxed);
        assert!(block.bytes().iter().all(|b| *b == 0));
        self.counts.clean.fetch_add(1, Ordering::Relaxed);
        drop(block);
    }
}
impl Drop for Policy {
    fn drop(&mut self) {
        self.counts.drops.fetch_add(1, Ordering::Relaxed);
        *self.counts.final_thread.lock().unwrap() = Some(thread::current().id());
    }
}
fn policy(parent: Allocator, counts: &Arc<Counts>) -> Policy {
    Policy {
        parent,
        counts: counts.clone(),
        exhausted: false,
    }
}
fn create(bootstrap: &Allocator, provider: impl Provider) -> Allocator {
    Allocator::new(bootstrap, provider).unwrap_or_else(|failure| panic!("{:?}", failure.error))
}
fn bytes(size: usize) -> Layout {
    Layout::from_size_align(size, 8).unwrap()
}

#[test]
fn private_grants_preserve_provider_bytes_but_public_grants_and_releases_are_zeroed() {
    let counts = Arc::new(Counts::default());
    let root = Allocator::system();
    let parent = create(&root, policy(root.clone(), &counts));
    let check = |allocator: &Allocator| {
        let public = allocator.allocate(bytes(32)).unwrap();
        assert_eq!(public.bytes(), &[0; 32]);
        // SAFETY: the test provider initializes the entire grant with 97.
        // Check the raw contents before the first private write.
        unsafe {
            let mut typed = allocator.for_overwrite(bytes(32)).unwrap();
            let slot = typed.as_mut_ptr().cast::<[u8; 32]>();
            assert_eq!(slot.read(), [97; 32]);
            slot.write([31; 32]);
        }
    };
    check(&parent);
    assert_eq!(counts.clean.load(Ordering::Relaxed), 2);

    #[cfg(feature = "scoped-alloc-spike")]
    for bulk in [false, true] {
        let before = counts.clean.load(Ordering::Relaxed);
        // SAFETY: both disjoint grants die inside the synchronous check.
        let space = unsafe { Allocator::scratch(&parent, 64, bulk) }.unwrap();
        check(&space);
        drop(space);
        assert_eq!(counts.clean.load(Ordering::Relaxed), before + 1);
    }
}

#[test]
fn selected_bytes_initialize_only_their_visible_prefix() {
    let counts = Arc::new(Counts::default());
    let root = Allocator::system();
    let parent = create(&root, policy(root.clone(), &counts));
    let mut buffer = super::bytes::SelectedBytes::new(&parent);
    buffer.extend_reserved(&[]);
    buffer.resize_reserved(0, 0);
    assert!(buffer.as_slice().is_empty());

    buffer.reserve(32, false).unwrap();
    buffer.extend_reserved(b"maple");
    buffer.gather_reserved(b" ab".iter().copied());
    assert_eq!(buffer.as_slice(), b"maple ab");
    buffer.resize_reserved(3, 0);
    buffer.resize_reserved(6, b'.');
    buffer.as_mut_slice()[0] = b'M';
    assert_eq!(buffer.as_slice(), b"Map...");
    let (ptr, len) = buffer.view_parts();
    assert_eq!(len, 6);
    // SAFETY: this test provider initialized every granted byte with 97.
    // The reserved tail is outside the visible slice.
    assert_eq!(unsafe { *ptr.add(31) }, 97);

    buffer.reserve(50, true).unwrap();
    assert_eq!(counts.clean.load(Ordering::Relaxed), 1);
    assert_eq!(buffer.capacity(), 64);
    assert!(matches!(
        buffer.reserve(usize::MAX, false),
        Err(AllocError::CapacityOverflow)
    ));
    assert_eq!(buffer.as_slice(), b"Map...");
    // SAFETY: the provider also initialized the new grant.
    assert_eq!(unsafe { *buffer.view_parts().0.add(6) }, 97);
    drop(buffer);
    assert_eq!(counts.clean.load(Ordering::Relaxed), 2);
}

#[cfg(feature = "scoped-alloc-spike")]
#[test]
fn scratch_reserves_once_and_retained_ranges_keep_the_grant_alive() {
    let counts = Arc::new(Counts::default());
    let root = Allocator::system();
    let parent = create(&root, policy(root.clone(), &counts));
    // SAFETY: retained ranges have no lifetime restriction.
    let scratch = unsafe { Allocator::scratch(&parent, 128, false) }.unwrap();
    drop(parent);
    let mut first = scratch.allocate(bytes(64)).unwrap();
    first.bytes_mut().fill(42);
    let mut last = scratch
        .allocate(Layout::from_size_align(64, 64).unwrap())
        .unwrap();
    assert!(last.alignment() >= 64);
    assert_eq!(last.bytes(), &[0; 64]);
    last.bytes_mut().fill(19);
    let tail = first.split_off(60);
    drop(first);
    assert!(matches!(
        scratch.allocate(bytes(1)),
        Err(AllocError::OutOfMemory)
    ));
    drop(scratch);
    assert_eq!(last.bytes(), &[19; 64]);
    drop(last);
    assert_eq!(tail.bytes(), &[42; 4]);
    assert_eq!(counts.allocations.load(Ordering::Relaxed), 1);
    assert_eq!(counts.releases.load(Ordering::Relaxed), 0);
    drop(tail);
    assert_eq!(counts.clean.load(Ordering::Relaxed), 1);
    assert_eq!(counts.drops.load(Ordering::Relaxed), 1);
}

#[cfg(feature = "scoped-alloc-spike")]
#[test]
fn scratch_restart_reuses_one_grant_and_zeroes_byte_requests() {
    let counts = Arc::new(Counts::default());
    let root = Allocator::system();
    let parent = create(&root, policy(root.clone(), &counts));
    // SAFETY: only the workspace survives each iteration. All ranges
    // hold plain bytes and expire before the next restart.
    let space = unsafe { Allocator::scratch(&parent, 128, false) }.unwrap();
    let mut previous = None;
    for (bulk, size) in [(true, 128), (false, 13), (true, 128), (false, 128)] {
        unsafe { space.restart(bulk) };
        let batch = &space;
        // A restart borrows the workspace without taking another count.
        assert_eq!(
            unsafe { space.0.unwrap().as_ref() }
                .refs
                .load(Ordering::Relaxed),
            1
        );
        assert_eq!(batch.bulk(), bulk);
        let mut block = batch.allocate(bytes(size)).unwrap();
        assert!(block.bytes().iter().all(|&b| b == 0));
        if size == 128 {
            assert_eq!(*previous.get_or_insert(block.data), block.data);
            assert!(matches!(
                batch.allocate(bytes(1)),
                Err(AllocError::OutOfMemory)
            ));
        }
        block.bytes_mut().fill(42);
    }
    assert_eq!(counts.allocations.load(Ordering::Relaxed), 1);
    assert_eq!(counts.releases.load(Ordering::Relaxed), 0);
    drop(space);
    assert_eq!(counts.releases.load(Ordering::Relaxed), 1);
}

#[cfg(feature = "scoped-alloc-spike")]
#[test]
fn scratch_reservations_preserve_alignment_and_capacity_on_refusal() {
    // SAFETY: all allocations are plain local bytes, with no concurrent use.
    // Each batch ends before the workspace is restarted.
    let space = unsafe { Allocator::scratch(&Allocator::system(), 127, false) }.unwrap();
    for bulk in [true, false, true] {
        unsafe { space.restart(bulk) };
        let mut tail = space
            .allocate(Layout::from_size_align(1, 1).unwrap())
            .unwrap();
        tail.bytes_mut().fill(42);
        for (size, align) in [(1, 128), (127, 1), (129, 64)] {
            assert!(matches!(
                space.allocate(Layout::from_size_align(size, align).unwrap()),
                Err(AllocError::OutOfMemory)
            ));
        }
        let mut middle = space
            .allocate(Layout::from_size_align(31, 64).unwrap())
            .unwrap();
        assert!(middle.alignment() >= 64);
        middle.bytes_mut().fill(19);
        let head = space.allocate(bytes(64)).unwrap();
        assert_eq!(head.bytes(), &[0; 64]);
        assert_eq!(middle.bytes(), &[19; 31]);
        assert_eq!(tail.bytes(), &[42; 1]);
        assert!(matches!(
            space.allocate(bytes(1)),
            Err(AllocError::OutOfMemory)
        ));
    }
}

#[cfg(feature = "scoped-alloc-spike")]
#[test]
fn bulk_objects_and_byte_grants_share_one_cursor() {
    let layout = Layout::new::<[u128; 2]>();
    let root = Allocator::system();
    assert!(root.bulk_object(layout).is_none());
    // SAFETY: single-threaded batches with no outstanding ranges at restart.
    let space = unsafe { Allocator::scratch(&root, 64, false) }.unwrap();
    assert!(space.bulk_object(layout).is_none());
    for _ in 0..3 {
        unsafe { space.restart(true) };
        let last = space
            .bulk_object(layout)
            .unwrap()
            .unwrap()
            .cast::<[u128; 2]>();
        // SAFETY: the aligned region contains two complete words and is
        // exclusively ours until the end of the batch.
        unsafe { last.as_ptr().write([23, 45]) };
        assert_eq!(
            space.bulk_object(bytes(33)),
            Some(Err(AllocError::OutOfMemory))
        );
        let mut first = space.allocate(layout).unwrap();
        assert_eq!(first.bytes(), &[0; 32]);
        first.bytes_mut().fill(42);
        assert_eq!(unsafe { last.as_ptr().read() }, [23, 45]);
        assert_eq!(
            space.bulk_object(layout),
            Some(Err(AllocError::OutOfMemory))
        );
    }
}

#[cfg(feature = "scoped-alloc-spike")]
#[test]
fn scratch_restart_preserves_overwrite_storage_but_clears_adjacent_bytes() {
    // SAFETY: all batch handles and ranges die before each restart.
    let space = unsafe { Allocator::scratch(&Allocator::system(), 64, false) }.unwrap();
    {
        unsafe { space.restart(true) };
        space.allocate(bytes(64)).unwrap().bytes_mut().fill(97);
    }
    for bulk in [false, true] {
        unsafe { space.restart(bulk) };
        let batch = &space;
        assert_eq!(batch.allocate(bytes(16)).unwrap().bytes(), &[0; 16]);
        // SAFETY: the first batch initialized all 64 bytes. Inspect the
        // middle via raw reads to detect clearing at reset or allocation.
        unsafe {
            let mut middle = batch.for_overwrite(bytes(32)).unwrap();
            assert_eq!(middle.as_mut_ptr().cast::<[u8; 32]>().read(), [97; 32]);
        }
        assert_eq!(batch.allocate(bytes(16)).unwrap().bytes(), &[0; 16]);
    }
    unsafe { space.restart(true) };
    assert_eq!(space.allocate(bytes(64)).unwrap().bytes(), &[0; 64]);
}

#[cfg(feature = "scoped-alloc-spike")]
#[test]
fn bulk_scratch_needs_only_the_scope_owner_even_for_split_ranges() {
    let counts = Arc::new(Counts::default());
    let root = Allocator::system();
    let parent = create(&root, policy(root.clone(), &counts));
    // SAFETY: only plain bytes are accessed, entirely within this scope.
    let scratch = unsafe { Allocator::scratch(&parent, 4096, true) }.unwrap();
    for i in 0..256 {
        let mut range = scratch.allocate(bytes(16)).unwrap();
        let mut tail = range.split_off(8);
        assert!(range.backing.owner().is_none() && tail.backing.owner().is_none());
        tail.bytes_mut().fill(i as u8);
        assert_eq!(range.bytes(), &[0; 8]);
        // A bulk owner discards all the ranges without visiting them.
        std::mem::forget((range, tail));
    }
    assert!(matches!(
        scratch.allocate(bytes(1)),
        Err(AllocError::OutOfMemory)
    ));
    assert_eq!(counts.allocations.load(Ordering::Relaxed), 1);
    assert_eq!(counts.releases.load(Ordering::Relaxed), 0);
    drop(scratch);
    assert_eq!(counts.clean.load(Ordering::Relaxed), 1);
}

#[cfg(feature = "scoped-alloc-spike")]
#[test]
fn scratch_checks_setup_and_range_layout_before_advancing() {
    let counts = Arc::new(Counts::default());
    let root = Allocator::system();
    let parent = create(&root, policy(root.clone(), &counts));
    // SAFETY: retained ranges have no lifetime restriction.
    let reserve = |n| unsafe { Allocator::scratch(&parent, n, false) };
    for n in [-1, i64::MAX] {
        assert!(matches!(reserve(n), Err(AllocError::CapacityOverflow)));
    }
    assert_eq!(counts.allocations.load(Ordering::Relaxed), 0);
    let empty = reserve(0).unwrap();
    assert!(empty.allocate(bytes(0)).unwrap().bytes().is_empty());
    assert!(matches!(
        empty.allocate(bytes(1)),
        Err(AllocError::OutOfMemory)
    ));
    let odd = reserve(65).unwrap();
    assert!(matches!(
        odd.allocate(Layout::from_size_align(1, 128).unwrap()),
        Err(AllocError::OutOfMemory)
    ));
    assert!(matches!(
        odd.allocate(bytes(66)),
        Err(AllocError::OutOfMemory)
    ));
    assert_eq!(odd.allocate(bytes(65)).unwrap().bytes(), &[0; 65]);
    drop((odd, empty));
    assert_eq!(counts.allocations.load(Ordering::Relaxed), 2);
    assert_eq!(counts.clean.load(Ordering::Relaxed), 2);
}

#[test]
fn system_blocks_are_initialized_aligned_and_split_disjointly() {
    for alignment in [1, 2, 8, 16, 64, 4096] {
        for size in [0, 1, 7, 8, 31, 513] {
            let mut block = Allocator::system()
                .allocate(Layout::from_size_align(size, alignment).unwrap())
                .unwrap();
            assert_eq!(block.bytes().len(), size);
            assert!(block.alignment() >= alignment);
            assert!(block.bytes().iter().all(|b| *b == 0));
            let mut suffix = block.split_off(size / 2);
            block.bytes_mut().fill(17);
            suffix.bytes_mut().fill(29);
            assert!(block.bytes().iter().all(|b| *b == 17));
            drop(block);
            assert!(suffix.bytes().iter().all(|b| *b == 29));
            let empty = suffix.split_off(suffix.len);
            drop(suffix);
            assert!(empty.bytes().is_empty());
        }
    }
}

#[test]
fn provider_state_respects_overalignment() {
    #[repr(align(4096))]
    struct Aligned;
    impl Provider for Aligned {
        fn allocate(&mut self, layout: Layout) -> Result<Block, AllocError> {
            Allocator::system().allocate(layout)
        }
        fn release(&mut self, block: Block) {
            drop(block);
        }
    }
    let allocator = create(&Allocator::system(), Aligned);
    assert_eq!(allocator.0.unwrap().as_ptr().addr() % 4096, 0);
    drop(allocator.allocate(bytes(1)).unwrap());
}

#[cfg(all(
    feature = "allocation-checks",
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn explicit_system_root_ignores_ambient_arena() {
    let mut arena = crate::actor_heap::Arena::new(4096).unwrap();
    let block = crate::actor_heap::within(&mut arena, || {
        Allocator::system().allocate(bytes(64)).unwrap()
    })
    .unwrap();
    assert_eq!(arena.high_water(), 0);
    drop(arena);
    assert!(block.bytes().iter().all(|b| *b == 0));
}

#[test]
fn blocks_retain_provider_until_last_range_and_release_before_state_drop() {
    let counts = Arc::new(Counts::default());
    let root = Allocator::system();
    let allocator = create(&root, policy(root.clone(), &counts));
    let mut block = allocator.allocate(bytes(32)).unwrap();
    block.bytes_mut().fill(91);
    let suffix = block.split_off(7);
    drop(allocator);
    assert_eq!(counts.drops.load(Ordering::Relaxed), 0);
    drop(block);
    assert_eq!(counts.releases.load(Ordering::Relaxed), 0);
    drop(suffix);
    assert_eq!(counts.releases.load(Ordering::Relaxed), 1);
    assert_eq!(counts.clean.load(Ordering::Relaxed), 1);
    assert_eq!(counts.drops.load(Ordering::Relaxed), 1);
}

#[test]
fn concurrent_range_drops_return_one_clean_grant() {
    let root = Allocator::system();
    for keep_empty in [false, true] {
        let counts = Arc::new(Counts::default());
        let allocator = create(&root, policy(root.clone(), &counts));
        let mut block = allocator.allocate(bytes(64)).unwrap();
        drop(allocator);
        // Either race the final releases, or leave a single empty range
        // that owns the backing after all writers have gone away.
        let last = keep_empty.then(|| block.split_off(64));
        let barrier = std::sync::Barrier::new(4);
        thread::scope(|scope| {
            let barrier = &barrier;
            for mut part in [
                block.split_off(48),
                block.split_off(32),
                block.split_off(16),
                block,
            ] {
                scope.spawn(move || {
                    barrier.wait();
                    part.bytes_mut().fill(42);
                    drop(part);
                });
            }
        });
        if keep_empty {
            assert_eq!(counts.releases.load(Ordering::Relaxed), 0);
            assert_eq!(counts.drops.load(Ordering::Relaxed), 0);
        }
        drop(last);
        assert_eq!(counts.releases.load(Ordering::Relaxed), 1);
        assert_eq!(counts.clean.load(Ordering::Relaxed), 1);
        assert_eq!(counts.drops.load(Ordering::Relaxed), 1);
    }
}

#[test]
fn nested_bootstrap_and_storage_owners_outlive_caller_handles() {
    let first = Arc::new(Counts::default());
    let second = Arc::new(Counts::default());
    let root = Allocator::system();
    let parent = create(&root, policy(root.clone(), &first));
    let child = create(&parent, policy(parent.clone(), &second));
    let block = child.allocate(bytes(13)).unwrap();
    drop(parent);
    drop(child);
    assert_eq!(first.drops.load(Ordering::Relaxed), 0);
    assert_eq!(second.drops.load(Ordering::Relaxed), 0);
    drop(block);
    assert_eq!(first.drops.load(Ordering::Relaxed), 1);
    assert_eq!(second.drops.load(Ordering::Relaxed), 1);
    assert_eq!(first.releases.load(Ordering::Relaxed), 2); // child state + data
    assert_eq!(second.releases.load(Ordering::Relaxed), 1);
}

#[test]
fn failed_bootstrap_returns_provider_and_never_falls_back() {
    let root = Allocator::system();
    let exhausted = Arc::new(Counts::default());
    let bootstrap = create(
        &root,
        Policy {
            parent: root.clone(),
            counts: exhausted.clone(),
            exhausted: true,
        },
    );
    let counts = Arc::new(Counts::default());
    let failure = match Allocator::new(&bootstrap, policy(root, &counts)) {
        Err(failure) => failure,
        Ok(_) => panic!("bootstrap silently fell back"),
    };
    assert_eq!(
        failure.error,
        CreateError::Allocation(AllocError::OutOfMemory)
    );
    assert_eq!(counts.drops.load(Ordering::Relaxed), 0);
    drop(failure.provider);
    assert_eq!(counts.drops.load(Ordering::Relaxed), 1);
    assert_eq!(exhausted.allocations.load(Ordering::Relaxed), 1);
    assert_eq!(exhausted.releases.load(Ordering::Relaxed), 0);
}

#[test]
fn independent_provider_failures_and_capacity_overflow_do_not_fall_back() {
    let root = Allocator::system();
    let exhausted = Arc::new(Counts::default());
    let healthy = Arc::new(Counts::default());
    let a = create(
        &root,
        Policy {
            parent: root.clone(),
            counts: exhausted.clone(),
            exhausted: true,
        },
    );
    let b = create(&root, policy(root.clone(), &healthy));
    assert!(matches!(a.allocate(bytes(9)), Err(AllocError::OutOfMemory)));
    let block = b.allocate(bytes(9)).unwrap();
    let calls = healthy.allocations.load(Ordering::Relaxed);
    let huge = Layout::from_size_align(isize::MAX as usize, 1).unwrap();
    assert!(matches!(
        b.allocate(huge),
        Err(AllocError::CapacityOverflow)
    ));
    assert_eq!(healthy.allocations.load(Ordering::Relaxed), calls);
    drop(block);
}

#[test]
fn concurrent_callbacks_are_serialized_and_final_state_can_drop_on_worker() {
    struct Counter {
        parent: Allocator,
        count: usize, // deliberately non-atomic; only callback serialization protects it
        result: Arc<AtomicUsize>,
    }
    impl Provider for Counter {
        fn allocate(&mut self, layout: Layout) -> Result<Block, AllocError> {
            let n = self.count;
            thread::yield_now();
            self.count = n + 1;
            self.parent.allocate(layout)
        }
        fn release(&mut self, block: Block) {
            drop(block);
        }
    }
    impl Drop for Counter {
        fn drop(&mut self) {
            self.result.store(self.count, Ordering::Relaxed);
        }
    }
    let root = Allocator::system();
    let result = Arc::new(AtomicUsize::new(0));
    let allocator = create(
        &root,
        Counter {
            parent: root.clone(),
            count: 0,
            result: result.clone(),
        },
    );
    thread::scope(|scope| {
        for _ in 0..8 {
            let handle = allocator.clone();
            scope.spawn(move || {
                for _ in 0..100 {
                    let mut block = handle.allocate(bytes(32)).unwrap();
                    block.bytes_mut().fill(71);
                    drop(block);
                }
            });
        }
        drop(allocator);
    });
    assert_eq!(result.load(Ordering::Relaxed), 800);

    let counts = Arc::new(Counts::default());
    let allocator = create(&root, policy(root.clone(), &counts));
    let block = allocator.allocate(bytes(1)).unwrap();
    drop(allocator);
    let final_thread = thread::spawn(move || {
        drop(block);
        thread::current().id()
    })
    .join()
    .unwrap();
    assert_eq!(*counts.final_thread.lock().unwrap(), Some(final_thread));
    assert_eq!(counts.drops.load(Ordering::Relaxed), 1);
}

#[test]
fn disjoint_ranges_can_move_to_independent_workers() {
    let mut left = Allocator::system().allocate(bytes(32)).unwrap();
    let mut right = left.split_off(16);
    thread::scope(|scope| {
        scope.spawn(|| left.bytes_mut().fill(11));
        scope.spawn(|| right.bytes_mut().fill(22));
    });
    assert_eq!(left.bytes(), &[11; 16]);
    assert_eq!(right.bytes(), &[22; 16]);
}

#[test]
fn released_storage_can_be_cached_and_reused() {
    struct Pool {
        parent: Allocator,
        cached: Option<Block>,
        fresh: Arc<AtomicUsize>,
    }
    impl Provider for Pool {
        fn allocate(&mut self, layout: Layout) -> Result<Block, AllocError> {
            if let Some(block) = self.cached.take() {
                assert!(block.len >= layout.size() && block.alignment() >= layout.align());
                return Ok(block);
            }
            self.fresh.fetch_add(1, Ordering::Relaxed);
            self.parent.allocate(layout)
        }
        fn release(&mut self, block: Block) {
            assert!(block.bytes().iter().all(|b| *b == 0));
            self.cached = Some(block);
        }
    }
    let root = Allocator::system();
    let fresh = Arc::new(AtomicUsize::new(0));
    let pool = create(
        &root,
        Pool {
            parent: root.clone(),
            cached: None,
            fresh: fresh.clone(),
        },
    );
    for _ in 0..10 {
        let mut block = pool.allocate(bytes(17)).unwrap();
        assert!(block.bytes().iter().all(|b| *b == 0));
        block.bytes_mut().fill(255);
    }
    assert_eq!(fresh.load(Ordering::Relaxed), 1);
}

#[cfg(feature = "allocation-checks")]
#[test]
fn actual_system_failure_and_allocation_free_handle_operations() {
    let counts = Arc::new(Counts::default());
    crate::accounting::begin_no_allocations();
    let system = Allocator::system();
    let clone = system.clone();
    drop(clone);
    crate::accounting::end_no_allocations();
    crate::accounting::fail_after(Some(0));
    // SAFETY: this test never reads the private grant.
    let grant = unsafe { system.for_overwrite(bytes(7)) };
    crate::accounting::fail_after(None);
    assert!(matches!(grant, Err(AllocError::OutOfMemory)));
    let provider = policy(system.clone(), &counts);
    crate::accounting::fail_after(Some(0));
    let failure = Allocator::new(&system, provider);
    crate::accounting::fail_after(None);
    let Err(failure) = failure else {
        panic!("system failure not propagated")
    };
    assert_eq!(
        failure.error,
        CreateError::Allocation(AllocError::OutOfMemory)
    );
    drop(failure.provider);
    assert_eq!(counts.drops.load(Ordering::Relaxed), 1);
    let allocator = create(&system, policy(system.clone(), &counts));
    crate::accounting::begin_no_allocations();
    let clone = allocator.clone();
    drop(clone);
    crate::accounting::end_no_allocations();
    crate::accounting::fail_after(Some(0));
    let block = allocator.allocate(bytes(7));
    crate::accounting::fail_after(None);
    assert!(matches!(block, Err(AllocError::OutOfMemory)));
    assert_eq!(counts.releases.load(Ordering::Relaxed), 0);
}

#[test]
fn callback_scope_is_nested_thread_local_and_restored_on_unwind() {
    assert!(!callback_active());
    #[cfg(feature = "allocation-checks")]
    crate::accounting::begin_no_allocations();
    let value = callback(|| {
        assert!(callback_active());
        // Recovery refuses to jump; even its diagnostic must allocate nothing.
        crate::actor_heap::recover(crate::actor_heap::TrapKind::Other);
        let result = callback(|| {
            assert!(callback_active());
            17
        });
        assert!(callback_active());
        result
    });
    #[cfg(feature = "allocation-checks")]
    crate::accounting::end_no_allocations();
    assert_eq!(value, 17);
    assert!(!callback_active());
    callback(|| {
        thread::spawn(|| assert!(!callback_active()))
            .join()
            .unwrap();
        let result = std::panic::catch_unwind(|| callback(|| panic!("scope probe")));
        assert!(result.is_err());
        assert!(callback_active());
    });
    assert!(!callback_active());
    assert!(std::panic::catch_unwind(|| callback(|| panic!("outer scope probe"))).is_err());
    assert!(!callback_active());
}

#[test]
fn invalid_callbacks_trap_instead_of_exposing_storage_or_deadlocking() {
    for (case, message) in [
        ("short", "insufficient extent or alignment"),
        ("misaligned", "insufficient extent or alignment"),
        ("reentrant", "reentrant allocator callback"),
    ] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "allocator::tests::trap_probe", "--nocapture"])
            .env("PLENTY_ALLOCATOR_TRAP_PROBE", case)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{case}: allocator callback deadlocked");
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{case}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{output:?}"
        );
    }
}

#[test]
fn trap_probe() {
    let Ok(case) = std::env::var("PLENTY_ALLOCATOR_TRAP_PROBE") else {
        return;
    };
    struct Bad(String, Arc<Mutex<Option<Allocator>>>);
    impl Provider for Bad {
        fn allocate(&mut self, layout: Layout) -> Result<Block, AllocError> {
            match self.0.as_str() {
                "short" => Allocator::system().allocate(bytes(1)),
                "misaligned" => {
                    let mut block = Allocator::system().allocate(
                        Layout::from_size_align(layout.size() + 1, layout.align()).unwrap(),
                    )?;
                    Ok(block.split_off(1))
                }
                "reentrant" => {
                    let allocator = self.1.lock().unwrap().as_ref().unwrap().clone();
                    allocator.allocate(layout)
                }
                _ => panic!("unknown probe"),
            }
        }
        fn release(&mut self, block: Block) {
            drop(block);
        }
    }
    let root = Allocator::system();
    let slot = Arc::new(Mutex::new(None));
    let allocator = create(&root, Bad(case, slot.clone()));
    *slot.lock().unwrap() = Some(allocator.clone());
    drop(allocator.allocate(bytes(1)));
    panic!("invalid callback did not trap");
}
