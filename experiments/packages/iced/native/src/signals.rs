//! Only a notification crosses threads. The main thread selects the due event
//! when it receives the notification, so cancellation also covers queued turns.
use crate::Error;
use iced::futures::channel::mpsc;
use std::{
    sync::{Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

const MAX_TIMERS: usize = 256;
struct Timer {
    id: u64,
    due: Instant,
    interval: Option<Duration>,
}

#[derive(Default)]
struct Pending {
    timers: Vec<Timer>,
    wake: Option<Instant>,
    posted: bool,
}

impl Pending {
    fn schedule(
        &mut self,
        now: Instant,
        id: u64,
        delay: Duration,
        repeat: bool,
    ) -> Result<(), Error> {
        if id == 0 || delay.is_zero() {
            return Err(Error::InvalidArgument);
        }
        let due = now.checked_add(delay).ok_or(Error::InvalidArgument)?;
        let timer = Timer {
            id,
            due,
            interval: repeat.then_some(delay),
        };
        if let Some(slot) = self.timers.iter_mut().find(|t| t.id == id) {
            *slot = timer;
        } else {
            if self.timers.len() == MAX_TIMERS {
                return Err(Error::LimitExceeded);
            }
            self.timers.try_reserve(1).map_err(|_| Error::OutOfMemory)?;
            self.timers.push(timer);
        }
        Ok(())
    }

    fn next(&self) -> Option<(Instant, usize)> {
        self.timers
            .iter()
            .enumerate()
            .map(|(i, t)| (t.due, i))
            .chain(self.wake.map(|at| (at, self.timers.len())))
            .min()
    }

    fn take(&mut self, now: Instant) -> Option<u64> {
        let (due, i) = self.next()?;
        if due > now {
            return None;
        }
        if i == self.timers.len() {
            self.wake = None;
            return Some(0);
        }
        let timer = &mut self.timers[i];
        let id = timer.id;
        // Never replay missed intervals after suspension or a long callback.
        if let Some(next) = timer.interval.and_then(|period| now.checked_add(period)) {
            timer.due = next;
        } else {
            self.timers.swap_remove(i);
        }
        Some(id)
    }
}

static ACTIVE: Mutex<Option<Pending>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();
fn lock() -> MutexGuard<'static, Option<Pending>> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
}

#[unsafe(no_mangle)]
extern "C" fn plic_v2_wake() -> bool {
    let mut slot = lock();
    let Some(queue) = slot.as_mut() else {
        return false;
    };
    if queue.wake.is_none() {
        queue.wake = Some(Instant::now());
        CHANGED.notify_one();
    }
    true
}

fn change(f: impl FnOnce(&mut Pending) -> Result<(), Error>) -> u32 {
    let mut slot = lock();
    let Some(queue) = slot.as_mut() else {
        return Error::InvalidContext as u32;
    };
    let result = f(queue);
    CHANGED.notify_one();
    result.err().map_or(0, |e| e as u32)
}

#[unsafe(no_mangle)]
extern "C" fn plic_v2_timer(id: u64, nanos: u64, repeat: bool) -> u32 {
    change(|queue| queue.schedule(Instant::now(), id, Duration::from_nanos(nanos), repeat))
}

#[unsafe(no_mangle)]
extern "C" fn plic_v2_cancel(id: u64) -> u32 {
    change(|queue| {
        if id == 0 {
            return Err(Error::InvalidArgument);
        }
        queue.timers.retain(|t| t.id != id);
        Ok(())
    })
}

pub(super) struct Driver(Option<thread::JoinHandle<()>>);
impl Driver {
    pub fn start() -> Self {
        *lock() = Some(Pending::default());
        Self(None)
    }

    pub fn stream(&mut self) -> Result<mpsc::Receiver<()>, Error> {
        let (mut sender, receiver) = mpsc::channel(1);
        self.0 = Some(
            thread::Builder::new()
                .name("iced deadlines".into())
                .spawn(move || {
                    while ready(None) {
                        if sender.try_send(()).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|_| Error::NativeFailure)?,
        );
        Ok(receiver)
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        *lock() = None;
        CHANGED.notify_one();
        if let Some(thread) = self.0.take() {
            let _ = thread.join();
        }
    }
}

// One outstanding iced message bounds the backlog even for a nanosecond timer.
fn ready(limit: Option<Instant>) -> bool {
    let mut slot = lock();
    while let Some(queue) = slot.as_mut() {
        let now = Instant::now();
        let due = queue.next().map(|(at, _)| at).filter(|_| !queue.posted);
        if due.is_some_and(|at| at <= now) {
            queue.posted = true;
            return true;
        }
        if limit.is_some_and(|at| at <= now) {
            break;
        }
        slot = match due.into_iter().chain(limit).min() {
            Some(at) => {
                CHANGED
                    .wait_timeout(slot, at.saturating_duration_since(now))
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            }
            None => CHANGED.wait(slot).unwrap_or_else(|e| e.into_inner()),
        };
    }
    false
}

pub(super) fn take() -> Option<u64> {
    let mut slot = lock();
    let queue = slot.as_mut()?;
    queue.posted = false;
    CHANGED.notify_one();
    queue.take(Instant::now())
}

#[cfg(not(test))]
pub(super) fn headless_wait() -> bool {
    ready(Some(Instant::now() + Duration::from_secs(5)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn debounce_and_skip_missed_ticks() {
        let mut q = Pending::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for n in 0..5 {
            q.schedule(at(n * 50), 1, Duration::from_millis(300), false)
                .unwrap();
        }
        assert_eq!(q.take(at(499)), None);
        assert_eq!(q.take(at(500)), Some(1));
        q.schedule(at(500), 2, Duration::from_secs(1), true)
            .unwrap();
        assert_eq!(q.take(at(3600000)), Some(2));
        assert_eq!(q.take(at(3600001)), None);
        assert_eq!(q.take(at(3601000)), Some(2));
    }

    #[test]
    fn worker_wakes_coalesce_rearm_and_stop() {
        use iced::futures::{StreamExt, executor::block_on};
        let mut driver = Driver::start();
        let mut rx = driver.stream().unwrap();
        thread::spawn(|| {
            assert!(plic_v2_wake() && plic_v2_wake());
        })
        .join()
        .unwrap();
        assert_eq!(block_on(rx.next()), Some(()));
        assert_eq!(take(), Some(0));
        assert_eq!(take(), None);
        assert!(plic_v2_wake());
        assert_eq!(block_on(rx.next()), Some(()));
        assert_eq!(take(), Some(0));
        assert_eq!(plic_v2_timer(12, 1, true), 0);
        assert_eq!(block_on(rx.next()), Some(()));
        assert_eq!(plic_v2_cancel(12), 0);
        assert_eq!(take(), None);
        drop(driver);
        assert!(!plic_v2_wake());
    }
}
