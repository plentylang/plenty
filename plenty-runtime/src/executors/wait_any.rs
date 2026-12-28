//! One stack waiter per blocking collector call. The public Future is affine,
//! so each job needs just one link, independent of capacity and pool identity.
use super::{Condvar, Deadline, Job, Mutex, Phase, lock, wait};

struct Waiter {
    notified: Mutex<bool>,
    changed: Condvar,
}

pub(super) struct State {
    pub(super) phase: Phase,
    waiter: *const Waiter,
}

impl State {
    pub(super) fn new(phase: Phase) -> Self {
        Self {
            phase,
            waiter: std::ptr::null(),
        }
    }

    #[cfg(test)]
    pub(super) fn unregistered(&self) -> bool {
        self.waiter.is_null()
    }

    pub(super) fn complete(&mut self, phase: Phase) {
        self.phase = phase;
        // SAFETY: registration and removal take this same job lock. The
        // waiter outlives every registration and we never retain it on exit.
        if let Some(waiter) = unsafe { self.waiter.as_ref() } {
            *lock(&waiter.notified) = true;
            waiter.changed.notify_one();
        }
    }
}

struct Registered<'a, I: Iterator<Item = *mut Job>> {
    waiter: &'a Waiter,
    jobs: I,
    count: usize,
}

impl<I: Iterator<Item = *mut Job>> Drop for Registered<'_, I> {
    fn drop(&mut self) {
        // Only the prefix successfully registered by this call can point
        // into its stack. Never hold the waiter lock while locking a job.
        for job in self.jobs.by_ref().take(self.count) {
            let mut state = lock(unsafe { &(*job).state });
            debug_assert!(std::ptr::eq(state.waiter, self.waiter));
            state.waiter = std::ptr::null();
        }
    }
}

/// The iterator and its clone must yield the same distinct, live jobs.
/// The caller borrows their unique futures throughout this call.
pub(super) unsafe fn run(jobs: impl Iterator<Item = *mut Job> + Clone, milliseconds: u64) {
    let deadline = (milliseconds != u64::MAX).then(|| Deadline::from_millis(milliseconds));
    let waiter = Waiter {
        notified: Mutex::new(false),
        changed: Condvar::new(),
    };
    let mut registered = Registered {
        waiter: &waiter,
        jobs: jobs.clone(),
        count: 0,
    };
    for job in jobs {
        // Check and install under one lock. A completion before registration
        // returns immediately, one after sets the flag even before we sleep.
        let mut state = lock(unsafe { &(*job).state });
        if !matches!(state.phase, Phase::Pending | Phase::Running) {
            return;
        }
        debug_assert!(state.waiter.is_null());
        state.waiter = &waiter;
        registered.count += 1;
    }
    if registered.count == 0 {
        return;
    }
    let mut notified = lock(&waiter.notified);
    while !*notified {
        notified = match &deadline {
            Some(limit) if limit.expired() => return,
            Some(limit) => limit.wait(&waiter.changed, notified),
            None => wait(&waiter.changed, notified),
        };
    }
}
