use std::sync::Barrier;

// A distinct monomorphization gives each strategy direct access to its TLS key.
trait Storage<const N: usize, const K: usize> {
    fn get() -> *mut Private<N, K>;
}
fn rss_kib() -> usize {
    let smaps = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap();
    smaps
        .lines()
        .find(|line| line.starts_with("Rss:"))
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap()
}

fn run<const N: usize, const K: usize, const BASE: bool, const HOIST: bool, S: Storage<N, K>>(
    threads: usize,
    batch: usize,
    rounds: usize,
    fixed: bool,
) {
    let barrier = Barrier::new(threads + 1);
    let mut totals = Stats::default();
    let (elapsed, rss) = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for id in 0..threads {
            let barrier = &barrier;
            handles.push(scope.spawn(move || {
                let mut blocks = vec![null_mut::<u8>(); batch];
                barrier.wait();
                barrier.wait();
                let local = if HOIST { S::get() } else { null_mut() };
                let cache = || if HOIST { local } else { S::get() };
                for i in 0..rounds {
                    let class = if fixed { 15 } else { i % CLASSES };
                    let stamp = ((id * rounds + i) * batch) as u64;
                    for (j, p) in blocks.iter_mut().enumerate() {
                        *p = if BASE {
                            alloc(class)
                        } else if refused() {
                            null_mut()
                        } else {
                            // SAFETY: thread-private and non-reentrant, just like CACHE.
                            unsafe { (*cache()).0[class].take::<K>(class) }
                        };
                        assert!(!p.is_null());
                        // SAFETY: even the smallest class is 16 bytes.
                        unsafe { p.cast::<u64>().write(stamp + j as u64) };
                    }
                    std::hint::black_box(&blocks);
                    for (j, &p) in blocks.iter().enumerate() {
                        // SAFETY: the worker owns the allocation until give.
                        unsafe { assert_eq!(p.cast::<u64>().read(), stamp + j as u64) };
                        if BASE {
                            free(p, class);
                        } else {
                            // SAFETY: as for take.
                            unsafe { (*cache()).0[class].give::<K>(class, p) };
                        }
                    }
                }
                barrier.wait();
                barrier.wait();
                STATS.get()
            }));
        }
        barrier.wait();
        let initial = rss_kib();
        let start = Instant::now();
        barrier.wait();
        barrier.wait();
        let elapsed = start.elapsed().as_secs_f64();
        let rss = rss_kib().saturating_sub(initial);
        barrier.wait();
        for handle in handles {
            let s = handle.join().unwrap();
            totals.central += s.central;
            totals.exchange += s.exchange;
            totals.hits += s.hits;
            totals.wait += s.wait;
            totals.exchange_wait += s.exchange_wait;
        }
        (elapsed, rss)
    });
    let mut retained = 0;
    for (class, reserve) in RESERVES.iter().enumerate() {
        let mut central = slabs::<K>(class).lock().unwrap();
        let mut reserve = reserve.0.lock().unwrap();
        while reserve.len > 0 {
            reserve.len -= 1;
            let mut bin = reserve.bins[reserve.len];
            retained += bin.count * block_bytes(class);
            bin.give_back(&mut central, bin.count);
        }
        assert!(central.partial[class].is_null());
    }
    let rate = (threads * batch * rounds) as f64 / elapsed / 1e6;
    let pct = 1e-7 / (threads as f64 * elapsed);
    let meta = if BASE {
        size_of::<Cache>()
    } else {
        size_of::<Private<N, K>>()
    };
    println!(
        "{rate:.2},{rss},{meta},{retained},{},{},{},{:.2},{:.2}",
        totals.central,
        totals.exchange,
        totals.hits,
        totals.wait as f64 * pct,
        totals.exchange_wait as f64 * pct
    );
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let threads = args[2].parse().unwrap();
    let batch = args[3].parse().unwrap();
    let rounds = args[4].parse().unwrap();
    let fixed = args[5] == "fixed";
    assert_eq!(class_of(Layout::new::<u64>()), Some(0));
    macro_rules! case {
        ($n:expr, $kind:ident, $base:expr, $hoist:expr) => {{
            thread_local! {
                static TIERS: UnsafeCell<Private<$n, $kind>> = const {
                    UnsafeCell::new(Private([Tier::NEW; CLASSES]))
                };
            }
            struct StorageKey;
            impl Storage<$n, $kind> for StorageKey {
                #[inline(always)]
                fn get() -> *mut Private<$n, $kind> {
                    TIERS.try_with(|cell| cell.get()).unwrap()
                }
            }
            run::<$n, $kind, $base, $hoist, StorageKey>(threads, batch, rounds, fixed)
        }};
    }
    match args[1].as_str() {
        "base" => case!(0, SHARED, true, false),
        "list" => case!(0, SHARED, false, false),
        "compact" => case!(32, SHARED, false, false),
        "grow" => case!(32, GROW, false, false),
        "short" => case!(0, SHORT, false, false),
        "hoist" => case!(32, SHARED, false, true),
        "shard" => case!(0, SHARDED, false, false),
        "swap" => case!(0, EXCHANGE, false, false),
        "both" => case!(32, EXCHANGE, false, false),
        _ => panic!("unknown strategy"),
    }
}
