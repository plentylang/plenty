//! Bounded, joinable worker pools with fallible owned job submission.
//!
//! A pool owns pinned worker slots and a pointer ring in one allocation. Each
//! submission allocates one independently owned future/environment/result cell.
//! No user callback or destructor runs under a scheduler or future lock.
use crate::aggregates::{self, Type};
use crate::deadline::Deadline;
use crate::memory::{self, AllocError, Header, plenty_release, plenty_retain};
use crate::{ranges, threads};
use std::ffi::c_void;
use std::sync::{Condvar, Mutex, MutexGuard};

#[cfg(test)]
mod tests;
mod wait_any;
use wait_any::State;

pub(crate) type Entry = unsafe extern "C" fn(*const u128, *mut u128, *const u128);

#[repr(C)]
struct Worker {
    // The first two words belong to `threads::plenty_thread_start`.
    thread: usize,
    entry: usize,
    pool: *mut Pool,
}

struct Queue {
    head: usize,
    len: usize,
    closed: bool,
}

#[repr(C, align(16))]
pub(crate) struct Pool {
    header: Header,
    workers: *mut Worker,
    ring: *mut *mut Job,
    words: usize,
    count: usize,
    capacity: usize,
    queue: Mutex<Queue>,
    readable: Condvar,
    writable: Condvar,
    // Only the owning thread can call shutdown. Compiler worker eligibility
    // excludes pools/futures, including through captures and stored fields.
    joined: bool,
    // Counts `Submitter` references plus one held by the pool itself. The
    // owner's last release shuts down and joins through `header`; the queue
    // memory lives until the last submitter is also gone, so a late
    // `submit_nowait` finds the queue closed instead of freed memory.
    handle: Header,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Pending,
    Running,
    Ready,
    Cancelled,
    Taken,
}

#[repr(C, align(16))]
pub(crate) struct Job {
    header: Header,
    input: &'static Type,
    output: &'static Type,
    entry: Entry,
    // Borrowed only by synchronous map jobs. The caller drains them before
    // releasing its one immutable environment; ordinary submissions use null.
    shared: *const u128,
    data: *mut u128,
    words: usize,
    selection: crate::allocator::Allocator,
    state: Mutex<State>,
    completed: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|_| crate::fail("poisoned executor mutex"))
}
fn wait<'a, T>(condition: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    condition
        .wait(guard)
        .unwrap_or_else(|_| crate::fail("poisoned executor mutex"))
}

/// PoolError has Allocation(AllocError) / Thread(ThreadError), one tag bit.
pub(crate) fn create(count: usize, capacity: usize) -> Result<*mut Pool, u128> {
    debug_assert!(count > 0 && capacity > 0);
    let pointer = allocate_pool(count, capacity)
        .map_err(|e| aggregates::wrap(aggregates::wrap(0, e as u64), 0))?;
    unsafe {
        for index in 0..count {
            let worker = (*pointer).workers.add(index);
            worker.write(Worker {
                thread: 0,
                entry: 0,
                pool: pointer,
            });
            let status = threads::plenty_thread_start(worker.cast(), run_worker);
            if status != 0 {
                stop(pointer, index, false);
                plenty_release(pointer.cast());
                return Err(aggregates::wrap(aggregates::wrap(status as u128, 0), 1));
            }
        }
        Ok(pointer)
    }
}

fn allocate_pool(count: usize, capacity: usize) -> Result<*mut Pool, AllocError> {
    let bytes = count
        .checked_mul(size_of::<Worker>())
        .and_then(|n| {
            capacity
                .checked_mul(size_of::<*mut Job>())
                .and_then(|m| n.checked_add(m))
        })
        .and_then(|n| n.checked_add(15))
        .ok_or(AllocError::CapacityOverflow)?;
    let words = bytes / 16;
    let pointer = memory::try_allocate::<Pool, u128>(words)?;
    // SAFETY: all flexible-tail pointers derive from the allocation, never from
    // a shared Pool reference. Worker records stay pinned through every join.
    unsafe {
        let workers = pointer.add(1).cast::<Worker>();
        pointer.write(Pool {
            header: Header::new(destroy_pool),
            workers,
            ring: workers.add(count).cast(),
            words,
            count,
            capacity,
            queue: Mutex::new(Queue {
                head: 0,
                len: 0,
                closed: false,
            }),
            readable: Condvar::new(),
            writable: Condvar::new(),
            joined: false,
            handle: Header::new(destroy_handle),
        });
        Ok(pointer)
    }
}

/// Encode a three/four-variant inline error (two tag bits).
fn error_payload(tag: u64, value: u128) -> u128 {
    aggregates::wrap(aggregates::wrap(value, tag >> 1), tag & 1)
}

/// Includes canceled-job cleanup: captured destructors can tail-call std even
/// when the job entry never runs. No caller may survive into the next job.
struct JobCaller;

impl JobCaller {
    fn isolated() -> Self {
        crate::plenty_caller_leave(std::ptr::null());
        Self
    }
}

impl Drop for JobCaller {
    fn drop(&mut self) {
        crate::plenty_caller_leave(std::ptr::null());
    }
}

unsafe extern "C" fn run_worker(argument: *mut c_void) -> *mut c_void {
    // SAFETY: the parent retains the pool and its worker records through join.
    // The queue lock hands each job's execution ownership to exactly one worker.
    unsafe {
        let pool = &*(*argument.cast::<Worker>()).pool;
        loop {
            let job = {
                let mut queue = lock(&pool.queue);
                while queue.len == 0 && !queue.closed {
                    queue = wait(&pool.readable, queue);
                }
                if queue.len == 0 {
                    break;
                }
                let job = pool.ring.add(queue.head).read();
                queue.head = (queue.head + 1) % pool.capacity;
                queue.len -= 1;
                job
            };
            let _caller = JobCaller::isolated();
            pool.writable.notify_one();
            let run = {
                let mut state = lock(&(*job).state);
                if state.phase == Phase::Pending {
                    state.phase = Phase::Running;
                    true
                } else {
                    false
                }
            };
            if run {
                let data = (*job).data;
                // Separate output storage keeps input environments alive until
                // the adapter finishes, including reusable-closure cleanup.
                let mut owner =
                    std::mem::replace(&mut (*job).selection, crate::allocator::Allocator::system());
                let execute =
                    || ((*job).entry)(data, data.add((*job).input.slot_words()), (*job).shared);
                {
                    crate::allocator::bindings::under_selection(&mut owner, execute);
                    drop(owner);
                }
                lock(&(*job).state).complete(Phase::Ready);
                (*job).completed.notify_all();
            }
            plenty_release(job.cast());
        }
    }
    std::ptr::null_mut()
}

/// Shut down idempotently, always joining. Cancellation only affects queued jobs.
pub(crate) unsafe fn shutdown(pointer: *mut Pool, cancel_pending: bool) {
    unsafe {
        stop(pointer, (*pointer).count, cancel_pending);
    }
}

/// Cancel every job still queued and free its queue slot; the pool stays open.
/// Each job is released outside the queue lock because dropping its captures
/// can run destructors.
pub(crate) unsafe fn cancel_pending(pointer: *mut Pool) {
    unsafe {
        let pool = &*pointer;
        cancel_queued(pool, &lock(&pool.queue));
        loop {
            let job = {
                let mut queue = lock(&pool.queue);
                if queue.len == 0 {
                    break;
                }
                let job = pool.ring.add(queue.head).read();
                // A job submitted after the cancellation is still pending.
                if lock(&(*job).state).phase != Phase::Cancelled {
                    break;
                }
                queue.head = (queue.head + 1) % pool.capacity;
                queue.len -= 1;
                job
            };
            pool.writable.notify_one();
            plenty_release(job.cast());
        }
    }
}

unsafe fn cancel_queued(pool: &Pool, queue: &Queue) {
    for i in 0..queue.len {
        // SAFETY: the held queue lock keeps these ring slots live and queued.
        unsafe { cancel(pool.ring.add((queue.head + i) % pool.capacity).read()) };
    }
}

unsafe fn stop(pointer: *mut Pool, started: usize, cancel_pending: bool) {
    unsafe {
        if (*pointer).joined {
            return;
        }
        let pool = &*pointer;
        {
            let mut queue = lock(&pool.queue);
            queue.closed = true;
            if cancel_pending {
                cancel_queued(pool, &queue);
            }
        }
        pool.readable.notify_all();
        pool.writable.notify_all();
        for index in 0..started {
            threads::plenty_thread_join(pool.workers.add(index).cast());
        }
        (*pointer).joined = true;
    }
}

unsafe extern "C" fn destroy_pool(header: *mut Header) {
    unsafe {
        let pointer = header.cast::<Pool>();
        shutdown(pointer, false);
        plenty_release(&raw mut (*pointer).handle);
    }
}

/// Runs after the owner's shutdown, once no submitter remains.
unsafe extern "C" fn destroy_handle(handle: *mut Header) {
    unsafe {
        let pointer = pool_of(handle);
        let words = (*pointer).words;
        std::ptr::drop_in_place(pointer);
        memory::free::<Pool, u128>(pointer, words);
    }
}

fn pool_of(handle: *mut Header) -> *mut Pool {
    handle
        .cast::<u8>()
        .wrapping_sub(std::mem::offset_of!(Pool, handle))
        .cast()
}

/// A new `Submitter` reference. Retaining needs no allocation.
pub(crate) unsafe fn submitter(pointer: *mut Pool) -> *mut Header {
    unsafe {
        let handle = &raw mut (*pointer).handle;
        plenty_retain(handle);
        handle
    }
}

/// Failure codes match SubmitError: Full, Shutdown, OutOfMemory, CapacityOverflow.
/// On error the caller still owns value. On success its relocated copy belongs
/// to the worker, and with `future` the returned cell owns the single public
/// future handle; without it the worker is the cell's only owner.
pub(crate) unsafe fn submit(
    pointer: *mut Pool,
    value: u128,
    input: &'static Type,
    output: &'static Type,
    entry: Entry,
    nowait: bool,
) -> Result<*mut Job, u64> {
    unsafe {
        submit_initialized(
            pointer,
            input,
            output,
            entry,
            std::ptr::null(),
            if nowait {
                Submission::Nowait
            } else {
                Submission::Wait
            },
            |slot| {
                ranges::store(slot, value, input);
            },
        )
    }
}

/// A `Submitter` submission: never waits for space and has no future, so the
/// worker owns the job cell alone and releases it after running or cancelling.
pub(crate) unsafe fn submit_detached(
    pointer: *mut Pool,
    value: u128,
    input: &'static Type,
    output: &'static Type,
    entry: Entry,
) -> Result<(), u64> {
    unsafe {
        submit_initialized(
            pointer,
            input,
            output,
            entry,
            std::ptr::null(),
            Submission::Detached,
            |slot| {
                ranges::store(slot, value, input);
            },
        )
        .map(drop)
    }
}

/// A synchronous map borrows one shared environment through every job's wait.
pub(crate) unsafe fn submit_shared(
    pointer: *mut Pool,
    value: u128,
    input: &'static Type,
    output: &'static Type,
    entry: Entry,
    shared: *const u128,
) -> Result<*mut Job, u64> {
    // SAFETY: the map caller keeps shared storage alive until Pending drains.
    unsafe {
        submit_initialized(
            pointer,
            input,
            output,
            entry,
            shared,
            Submission::Wait,
            |slot| {
                ranges::store(slot, value, input);
            },
        )
    }
}

/// Initialize a binary worker's inline consuming environment directly in its
/// job cell. On failure both values remain owned by the caller.
pub(crate) unsafe fn submit_pair(
    pointer: *mut Pool,
    values: [u128; 2],
    input: &'static Type,
    output: &'static Type,
    entry: Entry,
) -> Result<*mut Job, u64> {
    unsafe {
        submit_initialized(
            pointer,
            input,
            output,
            entry,
            std::ptr::null(),
            Submission::Wait,
            |slot| {
                let environment = slot.add(1);
                environment.write(input as *const Type as u128);
                let mut capture = environment.add(1);
                for (value, ty) in values.into_iter().zip(input.variants[0].fields) {
                    ranges::store(capture, value, ty);
                    capture = capture.add(ty.slot_words());
                }
                slot.write(environment as u128);
            },
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Submission {
    /// Wait for queue space; the caller gets a future.
    Wait,
    /// Return Full instead of waiting; the caller gets a future.
    Nowait,
    /// A `Submitter` job: never waits and has no future.
    Detached,
}

/// Initialization is infallible, transfers ownership only after allocation,
/// and must neither call user code nor lock another runtime object.
unsafe fn submit_initialized(
    pointer: *mut Pool,
    input: &'static Type,
    output: &'static Type,
    entry: Entry,
    shared: *const u128,
    mode: Submission,
    initialize: impl FnOnce(*mut u128),
) -> Result<*mut Job, u64> {
    unsafe {
        let pool = &*pointer;
        let mut queue = lock(&pool.queue);
        while queue.len == pool.capacity && !queue.closed {
            if mode != Submission::Wait {
                return Err(0);
            }
            queue = wait(&pool.writable, queue);
        }
        if queue.closed {
            return Err(1);
        }
        let words = input
            .slot_words()
            .checked_add(output.slot_words())
            .ok_or(3u64)?;
        let job = memory::try_allocate::<Job, u128>(words).map_err(|e| 2 + e as u64)?;
        job.write(Job {
            header: Header::new(destroy_job),
            input,
            output,
            entry,
            shared,
            data: job.add(1).cast(),
            words,
            selection: crate::allocator::bindings::selection(),
            state: Mutex::new(State::new(Phase::Pending)),
            completed: Condvar::new(),
        });
        initialize((*job).data);
        if mode != Submission::Detached {
            plenty_retain(job.cast()); // worker/queue + public future
        }
        pool.ring
            .add((queue.head + queue.len) % pool.capacity)
            .write(job);
        queue.len += 1;
        drop(queue);
        pool.readable.notify_one();
        Ok(job)
    }
}

pub(crate) unsafe fn cancel(job: *mut Job) -> bool {
    unsafe {
        let mut state = lock(&(*job).state);
        match state.phase {
            Phase::Pending => {
                state.complete(Phase::Cancelled);
                (*job).completed.notify_all();
                true
            }
            Phase::Cancelled => true,
            _ => false,
        }
    }
}

pub(crate) unsafe fn done(job: *mut Job) -> bool {
    unsafe {
        matches!(
            lock(&(*job).state).phase,
            Phase::Ready | Phase::Cancelled | Phase::Taken
        )
    }
}

pub(crate) unsafe fn wait_timeout(job: *mut Job, milliseconds: u64) -> bool {
    let deadline = Deadline::from_millis(milliseconds);
    // SAFETY: the caller borrows a live future count throughout the wait.
    unsafe {
        let mut state = lock(&(*job).state);
        loop {
            // Completion is checked before expiry, including for zero timeout.
            // Waiting never takes or cancels the eventual result.
            if matches!(state.phase, Phase::Ready | Phase::Cancelled | Phase::Taken) {
                return true;
            }
            if deadline.expired() {
                return false;
            }
            state = deadline.wait(&(*job).completed, state);
        }
    }
}

pub(crate) unsafe fn workers(pool: *mut Pool) -> usize {
    unsafe { (*pool).count }
}

pub(crate) unsafe fn map_window(pool: *mut Pool) -> Result<usize, ()> {
    unsafe {
        if lock(&(*pool).queue).closed {
            Err(())
        } else {
            Ok((*pool).count + (*pool).capacity)
        }
    }
}

/// The returned payload stays pinned until the caller releases its job count.
pub(crate) unsafe fn take_result(job: *mut Job) -> Option<u128> {
    unsafe {
        let mut state = lock(&(*job).state);
        while matches!(state.phase, Phase::Pending | Phase::Running) {
            state = wait(&(*job).completed, state);
        }
        match state.phase {
            Phase::Cancelled => None,
            Phase::Ready => {
                state.phase = Phase::Taken;
                Some((*job).data.add((*job).input.slot_words()).read())
            }
            _ => crate::fail("executor result consumed twice"),
        }
    }
}

/// Transfer the result into caller-owned storage. The affine public handle is
/// consumed by the generated caller after this call. No allocation is required.
pub(crate) unsafe fn result(job: *mut Job, out: *mut u128) {
    unsafe {
        match take_result(job) {
            None => out.write(aggregates::wrap(0, 1)),
            Some(value) => {
                let value = ranges::copy_payload(value, (*job).output, out.add(1).cast());
                out.write(aggregates::wrap(value, 0));
            }
        }
    }
}

unsafe extern "C" fn destroy_job(header: *mut Header) {
    unsafe {
        let job = header.cast::<Job>();
        let phase = lock(&(*job).state).phase;
        let child = match phase {
            Phase::Cancelled => aggregates::release_next((*job).data, (*job).input),
            Phase::Ready => {
                aggregates::release_next((*job).data.add((*job).input.slot_words()), (*job).output)
            }
            Phase::Taken => None,
            _ => crate::fail("unfinished executor job lost its worker owner"),
        };
        if let Some(child) = child {
            memory::continue_after(header, child);
            return;
        }
        let words = (*job).words;
        std::ptr::drop_in_place(job);
        memory::free::<Job, u128>(job, words);
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_executor(
    op: i64,
    args: *const u128,
    descriptor: *const Type,
    out: *mut u128,
) {
    // SAFETY: checked operations supply exact arity and full inline output
    // storage. The callback is compiler emitted, never a user function pointer.
    unsafe {
        match op {
            0 => out.write(match create(*args as usize, *args.add(1) as usize) {
                Ok(pool) => aggregates::wrap(pool as u128, 0),
                Err(error) => aggregates::wrap(error, 1),
            }),
            1 | 2 => {
                let ty = &*descriptor;
                let input = ty.variants[1].fields[0].variants[0].fields[0];
                let output = ty.variants[0].fields[0].key.unwrap();
                let entry: Entry = std::mem::transmute(*args.add(2) as usize);
                let value = match submit(
                    *args as *mut Pool,
                    *args.add(1),
                    input,
                    output,
                    entry,
                    op == 2,
                ) {
                    Ok(job) => aggregates::wrap(job as u128, 0),
                    Err(tag) => aggregates::wrap(error_payload(tag, *args.add(1)), 1),
                };
                out.write(ranges::copy_payload(value, ty, out.add(1).cast()));
            }
            13 => {
                let ty = &*descriptor;
                let input = ty.variants[1].fields[0].variants[0].fields[0];
                let output = ty.variants[0].fields[0];
                let entry: Entry = std::mem::transmute(*args.add(2) as usize);
                let value = match submit_detached(
                    pool_of(*args as *mut Header),
                    *args.add(1),
                    input,
                    output,
                    entry,
                ) {
                    Ok(()) => aggregates::wrap(0, 0),
                    Err(tag) => aggregates::wrap(error_payload(tag, *args.add(1)), 1),
                };
                out.write(ranges::copy_payload(value, ty, out.add(1).cast()));
            }
            14 => out.write(submitter(*args as *mut Pool) as u128),
            3 => result(*args as *mut Job, out),
            4 => out.write(done(*args as *mut Job) as u128),
            5 => out.write(cancel(*args as *mut Job) as u128),
            6 => {
                shutdown(*args as *mut Pool, *args.add(1) != 0);
                out.write(0);
            }
            12 => {
                cancel_pending(*args as *mut Pool);
                out.write(0);
            }
            7 | 8 => {
                let entry: Entry = std::mem::transmute(*args.add(2) as usize);
                let input = &*(*args.add(3) as *const Type);
                let worker_output = &*(*args.add(4) as *const Type);
                aggregates::executor_map::run(
                    *args as *mut Pool,
                    *args.add(1),
                    input,
                    entry,
                    *args.add(6) as *const u128,
                    worker_output,
                    &*descriptor,
                    out,
                );
            }
            9 => {
                let entry: Entry = std::mem::transmute(*args.add(2) as usize);
                let input = &*(*args.add(3) as *const Type);
                let job_input = &*(*args.add(4) as *const Type);
                aggregates::executor_reduce::run(
                    *args as *mut Pool,
                    *args.add(1),
                    input,
                    entry,
                    job_input,
                    &*(*args.add(5) as *const Type),
                    &*(*args.add(6) as *const Type),
                    &*descriptor,
                    out,
                );
            }
            10 => out.write(wait_timeout(*args as *mut Job, *args.add(1) as u64) as u128),
            15 => {
                let jobs = aggregates::future_slots(*args);
                wait_any::run(jobs, *args.add(1) as u64);
                out.write(0);
            }
            11 => out.write((*(*args as *mut Pool)).count as u128),
            _ => crate::fail("invalid executor operation"),
        }
    }
}
