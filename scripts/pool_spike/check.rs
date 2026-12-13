// Run alone because this check owns the process-wide slab lists.
#[test]
fn spike_handoff() {
    use std::collections::HashSet;
    fn check<const N: usize, const K: usize>() {
        FIXED_MS.set(Some(1));
        REFUSE_MAPPING.set(true);
        let mut empty = Tier::<N>::NEW;
        assert!(empty.take::<K>(0).is_null());
        REFUSE_MAPPING.set(false);

        // Allocate more than two full caches of every class. Keep all blocks
        // live past producer teardown, then free on a different thread.
        let mut blocks = std::thread::spawn(|| {
            FIXED_MS.set(Some(1));
            let mut private = Private::<N, K>([Tier::NEW; CLASSES]);
            let mut blocks = Vec::new();
            for (class, &limit) in LIMITS.iter().enumerate() {
                for _ in 0..(2 * limit + 33) {
                    let p = private.0[class].take::<K>(class);
                    assert!(!p.is_null());
                    assert!((p as usize).is_multiple_of(16));
                    // SAFETY: this block has block_bytes(class) writable bytes.
                    unsafe { p.write_bytes(class as u8, block_bytes(class)) };
                    blocks.push((p as usize, class));
                }
            }
            blocks
        })
        .join()
        .unwrap();
        let mut addresses = HashSet::new();
        let mut slabs_seen = HashSet::new();
        let mut private = Private::<N, K>([Tier::NEW; CLASSES]);
        // Alternate ends so batches span slabs.
        let mut i = 0;
        while !blocks.is_empty() {
            let (addr, class) = blocks.swap_remove(i % blocks.len());
            i += 17;
            assert!(addresses.insert(addr));
            let p = addr as *mut u8;
            slabs_seen.insert(Slab::of(p));
            // SAFETY: consumer has exclusive ownership until give.
            let bytes = unsafe { std::slice::from_raw_parts(p, block_bytes(class)) };
            assert!(bytes.iter().all(|&b| b == class as u8));
            private.0[class].give::<K>(class, p);
        }
        drop(private);
        for (class, reserve) in RESERVES.iter().enumerate() {
            let mut central = slabs::<K>(class).lock().unwrap();
            let mut reserve = reserve.0.lock().unwrap();
            while reserve.len > 0 {
                reserve.len -= 1;
                let mut bin = reserve.bins[reserve.len];
                bin.give_back(&mut central, bin.count);
            }
            assert!(central.partial[class].is_null());
        }
        for class in 0..CLASSES {
            let mut central = slabs::<K>(class).lock().unwrap();
            let mut slab = central.newest;
            while !slab.is_null() {
                // SAFETY: the empty list remains mapped under the lock.
                unsafe {
                    assert_eq!((*slab).live, 0);
                    slabs_seen.remove(&slab);
                    slab = (*slab).next;
                }
            }
            central.trim(1 + DECAY_MS);
        }
        assert!(slabs_seen.is_empty());
    }
    check::<0, SHARED>();
    check::<0, SHORT>();
    check::<32, SHARED>();
    check::<32, GROW>();
    check::<0, SHARDED>();
    check::<0, EXCHANGE>();
    check::<32, EXCHANGE>();
}

// These tests use a fresh process with System as the test runner's allocator.
// This isolates the real runtime cache from unrelated test allocations.
#[cfg(any(pool_trial = "transfer", pool_trial = "adaptive", pool_trial = "full"))]
fn leave_one_slab_in_reserve() -> usize {
    std::thread::spawn(|| {
        FIXED_MS.set(Some(100));
        let class = CLASSES - 1;
        let n = (SLAB_BYTES - HEADER_BYTES) / block_bytes(class);
        let first = alloc(class);
        assert!(!first.is_null());
        let slab = Slab::of(first);
        REFUSE_MAPPING.set(true);
        let mut blocks = vec![first];
        for _ in 1..n {
            let block = alloc(class);
            assert!(!block.is_null());
            assert_eq!(Slab::of(block), slab);
            blocks.push(block);
        }
        assert!(alloc(class).is_null());
        #[cfg(pool_trial = "adaptive")]
        for _ in 0..8 {
            lock().pressure[class].observe(100, class);
        }
        for block in blocks {
            free(block, class);
        }
        // On exit the private bins return to central. Only the shared
        // reserve can keep this slab from being reused for another class.
        slab as usize
    })
    .join()
    .unwrap()
}

#[cfg(any(pool_trial = "transfer", pool_trial = "adaptive", pool_trial = "full"))]
#[test]
fn pressure_retry_reuses_a_slab_held_by_another_class() {
    let slab = leave_one_slab_in_reserve();
    FIXED_MS.set(Some(100));
    REFUSE_MAPPING.set(true);
    assert!(lock().take(0).is_null());
    let p = alloc(0);
    assert!(!p.is_null());
    assert_eq!(Slab::of(p) as usize, slab);
    free(p, 0);
}

#[cfg(any(pool_trial = "transfer", pool_trial = "adaptive", pool_trial = "full"))]
#[test]
fn refill_sweeps_an_idle_class() {
    let slab = leave_one_slab_in_reserve();
    FIXED_MS.set(Some(100 + DECAY_MS));
    REFUSE_MAPPING.set(true);
    assert!(lock().take(0).is_null());
    // Request just the transfer step, excluding the pressure retry.
    assert!(!transfer::take(
        0,
        LIMITS[0] / 2,
        &mut Bin {
            head: null_mut(),
            count: 0
        }
    ));
    let mut central = lock();
    let p = central.take(0);
    assert!(!p.is_null());
    assert_eq!(Slab::of(p) as usize, slab);
    central.give(p);
}

#[cfg(pool_trial = "adaptive")]
#[test]
fn only_sustained_contention_enables_one_class_temporarily() {
    let class = 15;
    let count = LIMITS[class];
    let mut bin = VACANT;
    lock().fill(class, &mut bin, count + 1);
    let initial = bin.head;
    for now in [100, 200] {
        FIXED_MS.set(Some(now));
        for _ in 0..7 {
            lock().pressure[class].observe(now, class);
        }
        assert!(!transfer::offer(class, &mut bin));
        assert_eq!(bin.count, count + 1);
    }
    lock().pressure[class].observe(200, class);
    assert!(!transfer::offer(14, &mut bin));
    assert!(transfer::offer(class, &mut bin));
    assert_eq!(bin.count, 1);
    assert_eq!(bin.head, initial);
    let mut taken = VACANT;
    assert!(transfer::take(class, count / 2, &mut taken));
    assert_eq!(taken.count, count);
    taken.push(bin.pop());
    FIXED_MS.set(Some(200 + DECAY_MS));
    assert!(!transfer::offer(class, &mut taken));
    assert_eq!(taken.count, count + 1);
    taken.give_back(&mut lock(), taken.count);
}

#[cfg(any(pool_trial = "adaptive", pool_trial = "full"))]
#[test]
fn burst_then_quiet_then_burst() {
    let class = CLASSES - 1;
    let count = LIMITS[class];
    let mut bin = VACANT;
    FIXED_MS.set(Some(100));
    lock().fill(class, &mut bin, count + 1);
    let signal = |now| {
        FIXED_MS.set(Some(now));
        #[cfg(pool_trial = "adaptive")]
        for _ in 0..8 {
            lock().pressure[class].observe(now, class);
        }
    };
    signal(100);
    // Renew just before the first window expires. Publish late enough
    // that the batch is still fresh when the renewed window closes.
    signal(100 + DECAY_MS - 1);
    FIXED_MS.set(Some(100 + DECAY_MS));
    assert!(transfer::offer(class, &mut bin));
    let mut taken = VACANT;
    FIXED_MS.set(Some(100 + 2 * DECAY_MS - 1));
    let hit = transfer::take(class, count / 2, &mut taken);
    assert_eq!(hit, cfg!(pool_trial = "full"));
    if !hit {
        // A new burst can claim the fresh batch before the next sweep.
        signal(100 + 2 * DECAY_MS - 1);
        assert!(transfer::take(class, count / 2, &mut taken));
    }
    assert_eq!(taken.count, count);
    taken.push(bin.pop());
    taken.give_back(&mut lock(), taken.count);
}

// Sequential workers each need less than one slab. With no overlapping
// lifetimes, a single mapping should suffice unless a reserve pins it.
#[cfg(not(pool_trial = "transfer"))]
#[test]
fn serial_workers_rotate_size_classes() {
    FIXED_MS.set(Some(100));
    for (class, limit) in LIMITS.into_iter().enumerate() {
        std::thread::spawn(move || {
            FIXED_MS.set(Some(100));
            let blocks: Vec<_> = (0..limit + limit / 2).map(|_| alloc(class)).collect();
            let slab = Slab::of(blocks[0]);
            for block in blocks {
                assert!(!block.is_null());
                assert_eq!(Slab::of(block), slab);
                free(block, class);
            }
        })
        .join()
        .unwrap();
        let central = lock();
        let pinned = central.partial.iter().filter(|p| !p.is_null()).count();
        if cfg!(pool_trial = "full") {
            assert_eq!(pinned, class + 1);
            assert!(central.newest.is_null());
        } else {
            assert_eq!(pinned, 0);
            assert!(!central.newest.is_null());
            assert_eq!(central.newest, central.oldest);
        }
    }
    let mut central = lock();
    #[cfg(any(pool_trial = "adaptive", pool_trial = "full"))]
    transfer::reclaim(&mut central, Some(100 + DECAY_MS));
    central.trim(100 + 2 * DECAY_MS);
    assert!(central.partial.iter().all(|p| p.is_null()));
    assert!(central.newest.is_null());
}

#[cfg(all(pool_trial = "adaptive", pool_trial = "prearmed"))]
#[test]
fn first_renewal_replaces_initial_permission() {
    let class = CLASSES - 1;
    FIXED_MS.set(Some(100));
    let mut bin = VACANT;
    let count = LIMITS[class];
    lock().fill(class, &mut bin, count + 1);
    assert!(transfer::offer(class, &mut bin));
    let mut taken = VACANT;
    assert!(transfer::take(class, count / 2, &mut taken));
    taken.push(bin.pop());
    for _ in 0..8 {
        lock().pressure[class].observe(100, class);
    }
    FIXED_MS.set(Some(100 + DECAY_MS));
    assert!(!transfer::offer(class, &mut taken));
    taken.give_back(&mut lock(), taken.count);
}

// Run each case in a fresh process. Fixed time prevents unmapping, so
// addresses recorded from the live blocks remain mapped after worker exit.
#[cfg(target_os = "linux")]
#[test]
fn uncontended_residency() {
    use std::collections::BTreeSet;
    fn report(phase: &str, slabs: &BTreeSet<usize>) {
        // SAFETY: sysconf has no pointer arguments.
        let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap();
        assert!(SLAB_BYTES.is_multiple_of(page));
        let mut flags = vec![0u8; SLAB_BYTES / page];
        let mut resident = 0;
        for &addr in slabs {
            // SAFETY: slab-aligned mapping, one output byte per page.
            let rc = unsafe { libc::mincore(addr as *mut _, SLAB_BYTES, flags.as_mut_ptr()) };
            assert_eq!(rc, 0);
            resident += flags.iter().filter(|&&f| f & 1 != 0).count();
        }
        println!(
            "{phase}: {} KiB mapped, {} KiB resident",
            slabs.len() * SLAB_BYTES / 1024,
            resident * page / 1024
        );
    }

    FIXED_MS.set(Some(100));
    let kib = std::env::var("POOL_KIB").unwrap_or_else(|_| "24".into());
    let kib = kib.parse::<usize>().unwrap();
    let rotate = std::env::var_os("POOL_ROTATE").is_some();
    let mut slabs = BTreeSet::new();
    let step = if rotate { 1 } else { CLASSES };
    for start in (0..CLASSES).step_by(step) {
        slabs = std::thread::spawn(move || {
            FIXED_MS.set(Some(100));
            for class in start..start + step {
                let n = kib * 1024 / block_bytes(class);
                let blocks: Vec<_> = (0..n).map(|_| alloc(class)).collect();
                for block in blocks {
                    assert!(!block.is_null());
                    slabs.insert(Slab::of(block) as usize);
                    free(block, class);
                }
            }
            if !rotate {
                report("before exit", &slabs);
            }
            slabs
        })
        .join()
        .unwrap();
    }
    report("after exit", &slabs);
    let mut central = lock();
    #[cfg(any(pool_trial = "adaptive", pool_trial = "full", pool_trial = "transfer"))]
    transfer::reclaim(&mut central, Some(100 + DECAY_MS));
    central.trim(100 + 2 * DECAY_MS);
    assert!(central.partial.iter().all(|p| p.is_null()));
    assert!(central.newest.is_null());
}
