// Standalone experiments appended to the runtime pool by build.sh.
use std::cell::Cell;
use std::sync::MutexGuard;
use std::time::Instant;

#[repr(align(64))]
struct Aligned<T>(T);
static SHARDS: [Aligned<Mutex<Central>>; CLASSES] =
    [const { Aligned(Mutex::new(Central::new())) }; CLASSES];

// Measure lock acquisition time only in a separate diagnostic binary.
#[derive(Clone, Copy, Default)]
struct Stats {
    central: u64,
    exchange: u64,
    hits: u64,
    wait: u64,
    exchange_wait: u64,
}
thread_local! { static STATS: Cell<Stats> = Cell::default(); }

#[inline]
fn acquire<T>(mutex: &Mutex<T>, exchange: bool) -> MutexGuard<'_, T> {
    if !cfg!(profile) {
        return mutex.lock().unwrap();
    }
    let start = Instant::now();
    let guard = mutex.lock().unwrap();
    let ns = start.elapsed().as_nanos() as u64;
    STATS.update(|mut s| {
        if exchange {
            s.exchange += 1;
            s.exchange_wait += ns;
        } else {
            s.central += 1;
            s.wait += ns;
        }
        s
    });
    guard
}

const EMPTY: Bin = Bin {
    head: null_mut(),
    count: 0,
};
const DEPTH: usize = 8;
struct Reserve {
    bins: [Bin; DEPTH],
    len: usize,
}
// SAFETY: the mutex transfers exclusive ownership of whole lists.
unsafe impl Send for Reserve {}
static RESERVES: [Aligned<Mutex<Reserve>>; CLASSES] = [const {
    Aligned(Mutex::new(Reserve {
        bins: [EMPTY; DEPTH],
        len: 0,
    }))
}; CLASSES];

const SHARED: usize = 0;
const SHARDED: usize = 1;
const EXCHANGE: usize = 2;
const SHORT: usize = 3;
const GROW: usize = 4;

fn slabs<const KIND: usize>(class: usize) -> &'static Mutex<Central> {
    if KIND == SHARDED {
        &SHARDS[class].0
    } else {
        &CENTRAL
    }
}

// Cached blocks remain live in their slabs. Only whole half-limit bins
// enter a reserve, so a transfer never needs to walk or split the list.
fn return_bin<const KIND: usize>(class: usize, mut bin: Bin) {
    if KIND == EXCHANGE && bin.count == LIMITS[class] / 2 {
        let mut reserve = acquire(&RESERVES[class].0, true);
        let n = reserve.len;
        if n < DEPTH {
            reserve.bins[n] = bin;
            reserve.len += 1;
            return;
        }
    }
    let mut central = acquire(slabs::<KIND>(class), false);
    central.trim(now_ms());
    bin.give_back(&mut central, bin.count);
}

#[cold]
fn fetch<const KIND: usize>(class: usize, want: usize) -> Bin {
    if KIND == EXCHANGE && want == LIMITS[class] / 2 {
        let mut reserve = acquire(&RESERVES[class].0, true);
        if reserve.len > 0 {
            reserve.len -= 1;
            if cfg!(profile) {
                STATS.update(|mut stats| {
                    stats.hits += 1;
                    stats
                });
            }
            return reserve.bins[reserve.len];
        }
    }
    let mut central = acquire(slabs::<KIND>(class), false);
    let mut bin = EMPTY;
    central.fill(class, &mut bin, want);
    central.trim(now_ms());
    bin
}

#[derive(Clone, Copy)]
struct Tier<const N: usize> {
    front: [*mut u8; N],
    used: usize,
    active: Bin,
    spare: Bin,
    filled: usize,
}

impl<const N: usize> Tier<N> {
    const NEW: Self = Self {
        front: [null_mut(); N],
        used: 0,
        active: EMPTY,
        spare: EMPTY,
        filled: 0,
    };

    #[inline(always)]
    fn take<const KIND: usize>(&mut self, class: usize) -> *mut u8 {
        if N > 0 && self.used != 0 {
            self.used -= 1;
            return self.front[self.used];
        }
        self.take_list::<KIND>(class)
    }

    fn take_list<const KIND: usize>(&mut self, class: usize) -> *mut u8 {
        if self.active.count == 0 {
            if KIND == EXCHANGE && self.spare.count != 0 {
                std::mem::swap(&mut self.active, &mut self.spare);
            } else {
                let half = LIMITS[class] / 2;
                let want = if KIND == GROW && self.filled < half {
                    // Grow up to exactly the original first refill. Crossing
                    // the front capacity never adds an extra 32 to that total.
                    self.filled.max(32).min(half - self.filled)
                } else if (N > 0 || KIND == SHORT) && self.filled == 0 {
                    32.min(half)
                } else {
                    half
                };
                self.filled = (self.filled + want).min(half);
                self.active = fetch::<KIND>(class, want);
                if self.active.count == 0 {
                    return null_mut();
                }
            }
        }
        self.active.pop()
    }

    #[inline(always)]
    fn give<const KIND: usize>(&mut self, class: usize, block: *mut u8) {
        if self.used < N {
            self.front[self.used] = block;
            self.used += 1;
            return;
        }
        self.give_list::<KIND>(class, block)
    }

    fn give_list<const KIND: usize>(&mut self, class: usize, block: *mut u8) {
        let limit = LIMITS[class];
        if KIND == EXCHANGE {
            // Reserve room for the front inside the original class budget.
            if self.active.count == limit / 2 {
                let full = std::mem::replace(&mut self.active, EMPTY);
                if self.spare.count == 0 && N == 0 {
                    self.spare = full;
                } else {
                    return_bin::<KIND>(class, full);
                }
            }
        }
        self.active.push(block);
        if KIND != EXCHANGE && self.active.count + N > limit {
            let mut central = acquire(slabs::<KIND>(class), false);
            central.trim(now_ms());
            self.active.give_back(&mut central, limit.div_ceil(2));
        }
    }
}

struct Private<const N: usize, const KIND: usize>([Tier<N>; CLASSES]);
impl<const N: usize, const KIND: usize> Drop for Private<N, KIND> {
    fn drop(&mut self) {
        for (class, tier) in self.0.iter_mut().enumerate() {
            let mut central = slabs::<KIND>(class).lock().unwrap();
            for &p in &tier.front[..tier.used] {
                central.give(p);
            }
            tier.active.give_back(&mut central, tier.active.count);
            tier.spare.give_back(&mut central, tier.spare.count);
        }
    }
}
