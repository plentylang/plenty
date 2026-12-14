//! Private scalar compiler ABI. Pool and job IDs are checked under native locks,
//! including calls made by stale destructors. Raw storage and code arguments
//! come exclusively from trusted, compiler-certified lowering.
use super::pool::{self, State, lock};
use super::registry::{Owner, Route, Submission};
use super::*;

use std::os::fd::AsRawFd;

impl Error {
    fn code(self) -> i64 {
        match self {
            Self::Closed => -1,
            Self::Capacity => -2,
            Self::InvalidJob => -3,
            Self::TimedOut => -4,
            Self::Cancelled => -5,
            Self::LimitExceeded => -6,
            Self::Allocation(AllocError::OutOfMemory) => -7,
            Self::Allocation(AllocError::CapacityOverflow) => -8,
            Self::InvalidLimits => -9,
            Self::Thread(_) => -10,
            Self::System => -11,
        }
    }
}

fn status(result: Result<i64, Error>) -> i64 {
    result.unwrap_or_else(Error::code)
}
fn done(result: Result<(), Error>) -> i64 {
    status(result.map(|()| 0))
}

fn attached(state: &State, a: u64) -> Result<(), Error> {
    (state.attachment == Some(a))
        .then_some(())
        .ok_or(Error::InvalidJob)
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_open(
    workers: i64,
    jobs: i64,
    input: i64,
    output: i64,
    scratch: i64,
) -> i64 {
    status((|| {
        if [workers, jobs, input, output].iter().any(|&v| v < 0) || scratch < -1 {
            return Err(Error::InvalidLimits);
        }
        pool::open(Limits {
            workers: workers as usize,
            jobs: jobs as usize,
            input: input as usize,
            output: output as usize,
            scratch: usize::try_from(scratch).ok(),
        })
        .map(|p| p as i64)
    })())
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_attach(p: u64) -> i64 {
    status(pool::attach(p).map(|a| a as i64))
}
#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_detach(p: u64, a: u64) -> i64 {
    done(pool::detach(p, a))
}
#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_close(p: u64, cancel: i64) -> i64 {
    done(pool::get(p).map(|r| r.close(cancel != 0)))
}
#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_drop(p: u64) -> i64 {
    done(pool::drop_owner(p))
}
#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_fd(p: u64) -> i64 {
    status(pool::get(p).map(|r| i64::from(r.wake.as_raw_fd())))
}
#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_clear_fd(p: u64) -> i64 {
    done(pool::get(p).map(|r| wake::clear(r.wake.as_raw_fd())))
}

// The C strided view for &[u8] is (pointer, size_t count, size_t stride).
// An empty loan may carry a null pointer. No native pointer is retained.
unsafe fn bytes<'a>(data: *const u8, len: usize, stride: usize) -> Result<&'a [u8], Error> {
    if stride != 1 || len > isize::MAX as usize {
        return Err(Error::InvalidLimits);
    }
    if len == 0 {
        return Ok(&[]);
    }
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

unsafe fn fill(dest: *mut u8, len: usize, stride: usize, data: &[u8]) -> Result<(), Error> {
    if stride != 1 || len != data.len() {
        return Err(Error::InvalidLimits);
    }
    if len > 0 {
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), dest, len);
        }
    }
    Ok(())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_submit(
    p: u64,
    a: u64,
    actor: u64,
    inc: u64,
    home: i64,
    wake_fd: i64,
    adapter: Entry,
    worker: usize,
    fmt: usize,
    native: i64,
    deadline: u64,
    data: *const u8,
    len: usize,
    stride: usize,
) -> i64 {
    status((|| {
        let pool = pool::get(p)?;
        if (native != 0) != pool.limits.scratch.is_none() {
            return Err(Error::InvalidJob);
        }
        let input = unsafe { bytes(data, len, stride)? };
        if input.len() > pool.limits.input {
            return Err(Error::LimitExceeded);
        }
        let wake_fd = i32::try_from(wake_fd).map_err(|_| Error::InvalidLimits)?;
        let owner = Owner {
            attachment: a,
            actor,
            incarnation: inc,
        };
        let id = admit(&pool, owner, deadline, || {
            crate::actor_heap::outside(|| {
                Ok(Submission {
                    call: Call {
                        entry: adapter,
                        worker,
                        input: copy(input)?,
                    },
                    token: Cancel::new()?,
                    route: Route {
                        owner,
                        home,
                        wake: wake::Home::retain(wake_fd)?,
                    },
                    format: fmt,
                    deadline,
                })
            })
        })?;
        Ok(id.generation as i64)
    })())
}

fn admit(
    pool: &pool::Inner,
    owner: Owner,
    deadline: u64,
    snapshot: impl FnOnce() -> Result<Submission, Error>,
) -> Result<super::registry::JobId, Error> {
    let index = {
        let mut state = lock(&pool.state);
        attached(&state, owner.attachment)?;
        state
            .jobs
            .prepare(owner, deadline, crate::time::monotonic())?
    };
    let prepared = snapshot();
    let mut state = lock(&pool.state);
    let result = state.jobs.commit(index, prepared, crate::time::monotonic());
    if result.is_ok() {
        pool.submitted();
    } else {
        pool.changed();
    }
    result
}

fn with_jobs<T>(
    p: u64,
    a: u64,
    f: impl FnOnce(&mut super::registry::Registry) -> Result<T, Error>,
) -> Result<T, Error> {
    let pool = pool::get(p)?;
    let mut state = lock(&pool.state);
    attached(&state, a)?;
    f(&mut state.jobs)
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_home_epoch(wake_fd: i64) -> u64 {
    wake::epoch(wake_fd as i32)
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_notice(p: u64, a: u64, home: i64) -> i64 {
    status(with_jobs(p, a, |jobs| {
        Ok(jobs.notice(home).map_or(0, |(_, id)| id.generation as i64))
    }))
}
#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_notice_actor(p: u64, a: u64, id: u64) -> u64 {
    with_jobs(p, a, |jobs| Ok(jobs.owner(jobs.locate(id)?).actor)).unwrap_or(u64::MAX)
}
#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_notice_inc(p: u64, a: u64, id: u64) -> u64 {
    with_jobs(p, a, |jobs| Ok(jobs.owner(jobs.locate(id)?).incarnation)).unwrap_or(u64::MAX)
}

fn inspect(p: u64, owner: Owner, id: u64, fmt: usize, length: bool) -> i64 {
    status(with_jobs(p, owner.attachment, |jobs| {
        let result = jobs.inspect(owner, jobs.locate(id)?, fmt)?;
        Ok(match result {
            None => 0,
            Some(Ok(Payload::Success(data))) => {
                if length {
                    data.len() as i64
                } else {
                    1
                }
            }
            Some(Ok(Payload::WorkerError(data))) => {
                if length {
                    data.len() as i64
                } else {
                    2
                }
            }
            Some(Err(error)) => return Err(*error),
        })
    }))
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_peek(
    p: u64,
    a: u64,
    actor: u64,
    inc: u64,
    id: u64,
    fmt: usize,
) -> i64 {
    inspect(
        p,
        Owner {
            attachment: a,
            actor,
            incarnation: inc,
        },
        id,
        fmt,
        false,
    )
}
#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_size(
    p: u64,
    a: u64,
    actor: u64,
    inc: u64,
    id: u64,
    fmt: usize,
) -> i64 {
    inspect(
        p,
        Owner {
            attachment: a,
            actor,
            incarnation: inc,
        },
        id,
        fmt,
        true,
    )
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_take(
    p: u64,
    a: u64,
    actor: u64,
    inc: u64,
    id: u64,
    fmt: usize,
    dest: *mut u8,
    len: usize,
    stride: usize,
) -> i64 {
    status((|| {
        let pool = pool::get(p)?;
        let (id, result) = {
            let mut state = lock(&pool.state);
            attached(&state, a)?;
            let id = state.jobs.locate(id)?;
            let result = state.jobs.begin_take(
                Owner {
                    attachment: a,
                    actor,
                    incarnation: inc,
                },
                id,
                fmt,
            )?;
            (id, result)
        };
        let Some(result) = result else {
            return Ok(0);
        };
        let copied = match result {
            Ok(Payload::Success(data)) => unsafe { fill(dest, len, stride, &data) }.map(|()| 1),
            Ok(Payload::WorkerError(data)) => unsafe { fill(dest, len, stride, &data) }.map(|()| 2),
            Err(error) => Err(error),
        };
        lock(&pool.state).jobs.end_take(id);
        copied
    })())
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_abandon(
    p: u64,
    a: u64,
    actor: u64,
    inc: u64,
    id: u64,
    fmt: usize,
) -> i64 {
    done(with_jobs(p, a, |jobs| {
        jobs.abandon(
            Owner {
                attachment: a,
                actor,
                incarnation: inc,
            },
            jobs.locate(id)?,
            fmt,
        )
    }))
}
#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_retire(p: u64, a: u64, actor: u64, inc: u64) -> i64 {
    done(with_jobs(p, a, |jobs| {
        jobs.retire(|o| o.actor == actor && o.incarnation == inc);
        Ok(())
    }))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_input_len(frame: *mut c_void) -> i64 {
    unsafe { (*frame.cast::<Frame>()).call.input.len() as i64 }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_input_copy(
    frame: *mut c_void,
    dest: *mut u8,
    len: usize,
    stride: usize,
) -> i64 {
    done(unsafe { fill(dest, len, stride, &(*frame.cast::<Frame>()).call.input) })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_publish_storage(
    frame: *mut c_void,
    kind: i64,
    data: *const u8,
    len: usize,
    stride: usize,
) {
    let bytes = unsafe { bytes(data, len, stride) }
        .unwrap_or_else(|_| crate::fail("invalid blocking worker byte loan"));
    unsafe {
        plenty_blocking_publish(frame, kind as u32, bytes.as_ptr(), bytes.len());
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_publish_error(frame: *mut c_void, tag: u64) {
    let bytes = tag.to_le_bytes();
    unsafe {
        plenty_blocking_publish(frame, 1, bytes.as_ptr(), bytes.len());
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_token_owned(frame: *mut c_void) -> *mut c_void {
    let owned = unsafe { &*frame.cast::<Frame>() }.token.share();
    let pointer = owned.0.as_ptr().cast();
    std::mem::forget(owned);
    pointer
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_mail(p: u64, a: u64, actor: u64, inc: u64) -> i64 {
    status(with_jobs(p, a, |jobs| {
        Ok(jobs
            .mail(
                Owner {
                    attachment: a,
                    actor,
                    incarnation: inc,
                },
                true,
            )
            .map_or(0, |id| id.generation as i64))
    }))
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_has_mail(p: u64, a: u64, actor: u64, inc: u64) -> i64 {
    status(with_jobs(p, a, |jobs| {
        Ok(i64::from(
            jobs.mail(
                Owner {
                    attachment: a,
                    actor,
                    incarnation: inc,
                },
                false,
            )
            .is_some(),
        ))
    }))
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_watch(p: u64, a: u64, selector_fd: i64, key: u64) -> i64 {
    done((|| {
        let pool = pool::get(p)?;
        let mut state = lock(&pool.state);
        attached(&state, a)?;
        if state.selector.is_some() {
            return Err(Error::InvalidJob);
        }
        let selector = wake::retain(i32::try_from(selector_fd).map_err(|_| Error::InvalidLimits)?)?
            .ok_or(Error::InvalidLimits)?;
        wake::watch(selector.as_raw_fd(), pool.wake.as_raw_fd(), key)?;
        state.selector = Some(selector);
        Ok(())
    })())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_wait(p: u64, deadline: u64, token: *const Token) -> i64 {
    done((|| {
        let pool = pool::get(p)?;
        let mut state = lock(&pool.state);
        if !state.jobs.closed {
            return Err(Error::InvalidLimits);
        }
        loop {
            if unsafe { &*token }.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if state.jobs.drained() {
                return Ok(());
            }
            let now = crate::time::monotonic();
            if now >= deadline {
                return Err(Error::TimedOut);
            }
            // The token owns its own condvar, so recheck cancellation even when
            // all accepted workers are inside uncooperative foreign calls.
            let wait = std::time::Duration::from_nanos((deadline - now).min(10_000_000));
            state = pool.completed.wait_timeout(state, wait).unwrap().0;
        }
    })())
}

#[unsafe(no_mangle)]
extern "C" fn plenty_blocking_wait_poll(p: u64, deadline: u64, slice: u64) -> i64 {
    status((|| {
        let pool = pool::get(p)?;
        let state = lock(&pool.state);
        if !state.jobs.closed {
            return Err(Error::InvalidLimits);
        }
        if state.jobs.drained() {
            return Ok(0);
        }
        let now = crate::time::monotonic();
        if now >= deadline {
            return Err(Error::TimedOut);
        }
        let wait = std::time::Duration::from_nanos(slice.min(deadline - now));
        let (state, _) = pool.completed.wait_timeout(state, wait).unwrap();
        if state.jobs.drained() {
            Ok(0)
        } else if crate::time::monotonic() >= deadline {
            Err(Error::TimedOut)
        } else {
            Ok(1)
        }
    })())
}

#[cfg(test)]
mod tests;
