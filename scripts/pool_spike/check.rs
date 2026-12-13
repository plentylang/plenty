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
