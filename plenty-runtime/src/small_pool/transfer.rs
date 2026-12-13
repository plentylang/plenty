//! Experimental batch transfer. The slab counts include every block in
//! flight. Publishing or claiming a list only changes who owns those blocks.
use super::*;
use std::sync::atomic::AtomicU64;

#[cfg(pool_trial = "transfer")]
const DEPTH: usize = 8;
// Full-bin transfer retains the overflow block locally.
// Four bins keep the same upper bound as eight half-bins.
#[cfg(any(pool_trial = "adaptive", pool_trial = "full"))]
const DEPTH: usize = 4;
#[cfg(pool_trial = "adaptive")]
// The prearmed control skips only the wait for initial contention.
// The first renewal replaces the sentinel with a normal deadline.
static UNTIL: [AtomicU64; CLASSES] = [const {
    AtomicU64::new(if cfg!(pool_trial = "prearmed") {
        u64::MAX
    } else if cfg!(pool_trial = "expired") {
        // Match prearmed's data placement with a deadline already past
        // on the benchmark host (milliseconds since boot).
        1
    } else {
        0
    })
}; CLASSES];

#[cfg(pool_trial = "adaptive")]
#[derive(Clone, Copy)]
pub(super) struct Pressure {
    start: u64,
    misses: u8,
}

#[cfg(pool_trial = "adaptive")]
impl Pressure {
    pub(super) const fn default_window() -> Self {
        Self {
            start: 0,
            misses: 0,
        }
    }

    pub(super) fn observe(&mut self, now: u64, class: usize) {
        if self.misses == 0 || now.saturating_sub(self.start) >= 100 {
            self.start = now;
            self.misses = 0;
        }
        self.misses += 1;
        if self.misses == 8 {
            UNTIL[class].store(now + DECAY_MS, Ordering::Relaxed);
            self.misses = 0;
        }
    }
}

#[cfg(pool_trial = "adaptive")]
pub(super) fn observe_lock(class: usize) -> std::sync::MutexGuard<'static, Central> {
    if let Ok(central) = CENTRAL.try_lock() {
        return central;
    }
    let mut central = lock();
    central.pressure[class].observe(now_ms(), class);
    central
}

#[cfg(any(pool_trial = "adaptive", pool_trial = "full"))]
pub(super) fn offer(class: usize, bin: &mut Bin) -> bool {
    let now = sweep();
    #[cfg(pool_trial = "adaptive")]
    if now >= UNTIL[class].load(Ordering::Relaxed) {
        return false;
    }
    // A flush follows one push past capacity. Detach the overflow block
    // before publishing the rest. No spare TLS array or list walk needed.
    let overflow = bin.pop();
    let accepted = CLASSES_SHARED[class].put(*bin, now);
    if accepted {
        *bin = VACANT;
    }
    bin.push(overflow);
    accepted
}

#[derive(Clone, Copy)]
struct Batch {
    bin: Bin,
    since: u64,
}

struct Reserve {
    batches: [Batch; DEPTH],
    len: usize,
}

// SAFETY: the class mutex transfers exclusive ownership of whole lists.
unsafe impl Send for Reserve {}

#[repr(align(64))]
struct Class(Mutex<Reserve>);

impl Class {
    const fn new() -> Self {
        Self(Mutex::new(Reserve {
            batches: [Batch {
                bin: VACANT,
                since: 0,
            }; DEPTH],
            len: 0,
        }))
    }

    fn put(&self, bin: Bin, now: u64) -> bool {
        let mut reserve = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let index = reserve.len;
        if index == DEPTH {
            return false;
        }
        reserve.batches[index] = Batch { bin, since: now };
        reserve.len += 1;
        true
    }

    fn pop(&self) -> Option<Bin> {
        let mut reserve = self.0.lock().unwrap_or_else(|e| e.into_inner());
        reserve.len = reserve.len.checked_sub(1)?;
        Some(reserve.batches[reserve.len].bin)
    }

    fn drain(&self, central: &mut Central, now: Option<u64>) {
        // Acquire central before a class, never the reverse. Detach first
        // so other threads can exchange while we walk the individual blocks.
        let mut detached = [VACANT; DEPTH];
        let mut count = 0;
        {
            let mut reserve = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let mut kept = 0;
            for i in 0..reserve.len {
                let batch = reserve.batches[i];
                if now.is_some_and(|t| t.saturating_sub(batch.since) < DECAY_MS) {
                    reserve.batches[kept] = batch;
                    kept += 1;
                } else {
                    detached[count] = batch.bin;
                    count += 1;
                }
            }
            reserve.len = kept;
        }
        for bin in &mut detached[..count] {
            bin.give_back(central, bin.count);
        }
    }
}

static CLASSES_SHARED: [Class; CLASSES] = [const { Class::new() }; CLASSES];
static LAST_SWEEP: AtomicU64 = AtomicU64::new(0);

pub(super) fn reclaim(central: &mut Central, now: Option<u64>) {
    for class in &CLASSES_SHARED {
        class.drain(central, now);
    }
}

fn sweep() -> u64 {
    let now = now_ms();
    let last = LAST_SWEEP.load(Ordering::Relaxed);
    // Only the sweep cadence is approximate. The mutexes protect ownership.
    if now.saturating_sub(last) >= DECAY_MS
        && LAST_SWEEP
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        reclaim(&mut lock(), Some(now));
    }
    now
}

pub(super) fn take(class: usize, want: usize, bin: &mut Bin) -> bool {
    let _now = sweep();
    #[cfg(pool_trial = "adaptive")]
    if _now >= UNTIL[class].load(Ordering::Relaxed) {
        return false;
    }
    if want == LIMITS[class] / 2
        && let Some(batch) = CLASSES_SHARED[class].pop()
    {
        *bin = batch;
        return true;
    }
    false
}

#[cfg(pool_trial = "transfer")]
#[cold]
pub(super) fn give(class: usize, mut bin: Bin) {
    let now = sweep();
    if !CLASSES_SHARED[class].put(bin, now) {
        let mut central = lock();
        central.trim(now);
        bin.give_back(&mut central, bin.count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_batches_expire_and_pressure_releases_fresh_blocks() {
        FIXED_MS.set(Some(100));
        let class = Class::new();
        let mut central = Central::new();
        // Populate one slab plus one block with either transfer size.
        let batch_size = LIMITS[15] * 4 / DEPTH;
        for t in 0..DEPTH {
            let mut bin = VACANT;
            central.fill(15, &mut bin, batch_size);
            assert_eq!(bin.count, batch_size);
            assert!(class.put(bin, 100 + t as u64));
        }
        assert!(!class.put(VACANT, 110));
        class.drain(&mut central, Some(100 + DECAY_MS));
        assert_eq!(class.0.lock().unwrap().len, DEPTH - 1);
        let batch = class.pop().unwrap();
        assert_eq!(batch.count, batch_size);
        assert!(class.put(batch, 120));
        REFUSE_MAPPING.set(true);
        assert!(central.take(0).is_null());
        class.drain(&mut central, None);
        let p = central.take(0);
        REFUSE_MAPPING.set(false);
        assert!(!p.is_null());
        central.give(p);
        assert!(class.pop().is_none());
        central.trim(100 + DECAY_MS);
        assert!(central.newest.is_null());
        FIXED_MS.set(None);
    }
}
