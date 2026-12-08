//! Registry IDs remain safe to consult after stage detachment or owner drop.
//! An operation borrows an intrusive strong reference under the directory lock.
//! The last owner joins its native workers before their pinned records can move.
use super::registry::Registry;
use super::{Error, Limits, wake};
use crate::memory::{self, Header};
use std::ffi::c_void;
use std::os::fd::{AsRawFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

#[repr(C)]
struct Worker {
    thread: usize,
    entry: usize,
    pool: *const Inner,
    monitor: bool,
}

pub(super) struct State {
    pub jobs: Registry,
    pub attachment: Option<u64>,
    pub preparing: usize,
    pub selector: Option<OwnedFd>,
}

#[repr(C)]
pub(super) struct Inner {
    header: Header,
    pub limits: Limits,
    pub state: Mutex<State>,
    jobs_changed: Condvar,
    deadlines_changed: Condvar,
    pub completed: Condvar,
    pub wake: OwnedFd,
    workers: Mutex<Vec<Worker>>,
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|_| crate::fail("actor blocking mutex poisoned"))
}

pub(super) struct Ref(NonNull<Inner>);
// SAFETY: data accessed by shared handles is locked. The native task records
// remain pinned until join and are read only by their creator and own worker.
unsafe impl Send for Ref {}
unsafe impl Sync for Ref {}
impl std::ops::Deref for Ref {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        unsafe { self.0.as_ref() }
    }
}
impl Clone for Ref {
    fn clone(&self) -> Self {
        unsafe { memory::plenty_retain(self.0.as_ptr().cast()) };
        Self(self.0)
    }
}
impl Drop for Ref {
    fn drop(&mut self) {
        unsafe { memory::plenty_release(self.0.as_ptr().cast()) };
    }
}
unsafe extern "C" fn destroy(pointer: *mut Header) {
    let inner = pointer.cast::<Inner>();
    unsafe {
        std::ptr::drop_in_place(inner);
        memory::free::<Inner, u8>(inner, 0);
    }
}

struct Record {
    id: u64,
    owner: bool,
    pool: Ref,
}
static POOLS: Mutex<Vec<Record>> = Mutex::new(Vec::new());
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn unique() -> Result<u64, Error> {
    use std::sync::atomic::Ordering::Relaxed;
    NEXT.try_update(Relaxed, Relaxed, |n| (n < i64::MAX as u64).then_some(n + 1))
        .map_err(|_| Error::Capacity)
}

fn remove_record(entries: &mut Vec<Record>, index: usize) {
    entries.swap_remove(index);
    if entries.is_empty() {
        *entries = Vec::new();
    }
}

pub(super) fn get(id: u64) -> Result<Ref, Error> {
    lock(&POOLS)
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.pool.clone())
        .ok_or(Error::InvalidJob)
}

pub(super) fn attach(id: u64) -> Result<u64, Error> {
    let entries = lock(&POOLS);
    let pool = &entries
        .iter()
        .find(|r| r.id == id && r.owner)
        .ok_or(Error::Closed)?
        .pool;
    let mut state = lock(&pool.state);
    if state.jobs.closed {
        return Err(Error::Closed);
    }
    if state.attachment.is_some() {
        return Err(Error::InvalidJob);
    }
    let attachment = unique()?;
    state.attachment = Some(attachment);
    Ok(attachment)
}

pub(super) fn detach(id: u64, attachment: u64) -> Result<(), Error> {
    let mut entries = lock(&POOLS);
    let index = entries
        .iter()
        .position(|r| r.id == id)
        .ok_or(Error::InvalidJob)?;
    let entry = &entries[index];
    let mut state = lock(&entry.pool.state);
    if state.attachment != Some(attachment) {
        return Err(Error::InvalidJob);
    }
    if let Some(selector) = state.selector.take() {
        wake::unwatch(selector.as_raw_fd(), entry.pool.wake.as_raw_fd());
    }
    state.attachment = None;
    state.jobs.retire(|_| true);
    entry.pool.changed();
    drop(state);
    if !entry.owner {
        remove_record(&mut entries, index);
    }
    Ok(())
}

pub(super) fn drop_owner(id: u64) -> Result<(), Error> {
    let pool = {
        let mut entries = lock(&POOLS);
        let index = entries
            .iter()
            .position(|r| r.id == id && r.owner)
            .ok_or(Error::InvalidJob)?;
        let record = &mut entries[index];
        record.owner = false;
        let pool = record.pool.clone();
        if lock(&pool.state).attachment.is_none() {
            remove_record(&mut entries, index);
        }
        pool
    };
    pool.stop();
    Ok(())
}

pub(super) fn open(limits: Limits) -> Result<u64, Error> {
    if limits.workers == 0 || limits.jobs == 0 || limits.scratch == 0 {
        return Err(Error::InvalidLimits);
    }
    let count = limits
        .workers
        .checked_add(1)
        .ok_or(crate::memory::AllocError::CapacityOverflow)?;
    let id = unique()?;
    let jobs = Registry::new(limits)?;
    let wake = wake::create()?;
    let mut workers = Vec::new();
    memory::try_reserve(&mut workers, count)?;
    let pointer = memory::try_allocate::<Inner, u8>(0)?;
    unsafe {
        pointer.write(Inner {
            header: Header::new(destroy),
            limits,
            state: Mutex::new(State {
                jobs,
                attachment: None,
                preparing: 0,
                selector: None,
            }),
            jobs_changed: Condvar::new(),
            deadlines_changed: Condvar::new(),
            completed: Condvar::new(),
            wake,
            workers: Mutex::new(workers),
        });
    }
    let pool = Ref(NonNull::new(pointer).unwrap());
    {
        let mut workers = lock(&pool.workers);
        for index in 0..count {
            workers.push(Worker {
                thread: 0,
                entry: 0,
                pool: pointer,
                monitor: index == 0,
            });
        }
        let base = workers.as_mut_ptr();
        for index in 0..count {
            let worker = unsafe { base.add(index) };
            let status = unsafe { crate::threads::plenty_thread_start(worker.cast(), work) };
            if status != 0 {
                workers.truncate(index);
                drop(workers);
                pool.stop();
                return Err(Error::Thread(status));
            }
        }
    }
    let mut entries = lock(&POOLS);
    if let Err(error) = memory::try_reserve_amortized(&mut entries, 1) {
        drop(entries);
        pool.stop();
        return Err(error.into());
    }
    entries.push(Record {
        id,
        owner: true,
        pool,
    });
    Ok(id)
}

impl Inner {
    pub fn changed(&self) {
        self.jobs_changed.notify_all();
        self.deadlines_changed.notify_one();
        self.completed.notify_all();
    }

    pub fn submitted(&self) {
        self.jobs_changed.notify_one();
        self.deadlines_changed.notify_one();
    }

    pub fn close(&self, cancel: bool) {
        lock(&self.state).jobs.close(cancel);
        self.changed();
        wake::signal(self.wake.as_raw_fd());
    }

    fn stop(&self) {
        self.close(true);
        let mut workers = lock(&self.workers);
        for worker in workers.iter() {
            unsafe { crate::threads::plenty_thread_join((worker as *const Worker).cast()) };
        }
        workers.clear();
    }

    fn worker(&self) {
        loop {
            let run = {
                let mut state = lock(&self.state);
                loop {
                    if let Some(run) = state.jobs.start(crate::time::monotonic()) {
                        break run;
                    }
                    if state.jobs.closed {
                        return;
                    }
                    state = self.jobs_changed.wait(state).unwrap();
                }
            };
            let outcome = run.call.run(run.deadline, &run.token, self.limits);
            let id = run.id;
            // Release job input and worker-side token before returning admission capacity.
            drop(run);
            lock(&self.state)
                .jobs
                .finish(id, outcome, crate::time::monotonic());
            wake::signal(self.wake.as_raw_fd());
            self.deadlines_changed.notify_one();
            self.completed.notify_all();
        }
    }

    fn monitor(&self) {
        let mut state = lock(&self.state);
        loop {
            let now = crate::time::monotonic();
            let (deadline, expired) = state.jobs.expire(now);
            if expired {
                wake::signal(self.wake.as_raw_fd());
                self.completed.notify_all();
            }
            if state.jobs.closed && state.jobs.drained() {
                return;
            }
            state = match deadline {
                Some(at) => {
                    self.deadlines_changed
                        .wait_timeout(state, Duration::from_nanos(at.saturating_sub(now)))
                        .unwrap()
                        .0
                }
                None => self.deadlines_changed.wait(state).unwrap(),
            };
        }
    }
}

unsafe extern "C" fn work(arg: *mut c_void) -> *mut c_void {
    // Read only immutable fields; the native start function owns the first two
    // words while it publishes the raw thread ID.
    let task = arg.cast::<Worker>();
    let pool = unsafe { &*(*task).pool };
    if unsafe { (*task).monitor } {
        pool.monitor();
    } else {
        pool.worker();
    }
    std::ptr::null_mut()
}
