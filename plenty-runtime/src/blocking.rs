//! Private runtime for explicitly owned actor offload workers.
mod api;
pub(crate) mod budget;
mod pool;
mod registry;
mod wake;

use crate::control::Token;
use crate::memory::{self, AllocError};
use std::ffi::c_void;
use std::ptr::NonNull;

type Entry = unsafe extern "C" fn(*mut c_void, usize);

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub workers: usize,
    pub jobs: usize,
    pub input: usize,
    pub output: usize,
    pub scratch: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Error {
    Closed,
    Capacity,
    InvalidJob,
    TimedOut,
    Cancelled,
    LimitExceeded,
    Allocation(AllocError),
    InvalidLimits,
    Thread(i32),
    System,
}

impl From<AllocError> for Error {
    fn from(error: AllocError) -> Self {
        Self::Allocation(error)
    }
}

struct Cancel(NonNull<Token>);

// SAFETY: all token state uses locks/atomics; ownership lasts through callback return.
unsafe impl Send for Cancel {}
unsafe impl Sync for Cancel {}

impl Cancel {
    fn new() -> Result<Self, Error> {
        Ok(Self(NonNull::new(crate::control::create()?).unwrap()))
    }

    fn share(&self) -> Self {
        unsafe { memory::plenty_retain(self.0.as_ptr().cast()) };
        Self(self.0)
    }

    fn signal(&self) {
        unsafe { self.0.as_ref() }.cancel();
    }
}

impl Drop for Cancel {
    fn drop(&mut self) {
        unsafe { memory::plenty_release(self.0.as_ptr().cast()) };
    }
}

fn copy(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut buffer = Vec::new();
    memory::try_reserve(&mut buffer, bytes.len())?;
    buffer.extend_from_slice(bytes);
    Ok(buffer)
}

pub(crate) enum Payload {
    Success(Vec<u8>),
    WorkerError(Vec<u8>),
}

pub(crate) type Outcome = Result<Payload, Error>;

struct Call {
    entry: Entry,
    worker: usize,
    input: Vec<u8>,
}

struct Frame<'a> {
    call: &'a Call,
    deadline: u64,
    token: &'a Cancel,
    output_limit: usize,
    outcome: Option<Outcome>,
}

impl Call {
    fn run(&self, deadline: u64, token: &Cancel, limits: Limits) -> Outcome {
        let mut frame = Frame {
            call: self,
            deadline,
            token,
            output_limit: limits.output,
            outcome: None,
        };
        crate::plenty_caller_leave(std::ptr::null());
        let mut invoke = || unsafe { (self.entry)((&raw mut frame).cast(), self.worker) };
        let refused = if let Some(scratch) = limits.scratch {
            budget::with(scratch, invoke).1
        } else {
            invoke();
            false
        };
        crate::plenty_caller_leave(std::ptr::null());
        if refused {
            return Err(Error::Allocation(AllocError::OutOfMemory));
        }
        frame
            .outcome
            .unwrap_or_else(|| crate::fail("actor blocking worker returned without an outcome"))
    }
}

// These entry points borrow only from the compiled adapter's current call.
// Input is immutable and independent of the actor. Publish performs a bounded
// copy before the worker releases its local value.
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_input(frame: *mut c_void, length: *mut usize) -> *const u8 {
    let input = &unsafe { &*frame.cast::<Frame>() }.call.input;
    unsafe { length.write(input.len()) };
    input.as_ptr()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_deadline(frame: *mut c_void) -> u64 {
    unsafe { (*frame.cast::<Frame>()).deadline }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_token(frame: *mut c_void) -> *mut c_void {
    unsafe { (*frame.cast::<Frame>()).token.0.as_ptr().cast() }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_blocking_publish(
    frame: *mut c_void,
    kind: u32,
    data: *const u8,
    len: usize,
) {
    let frame = unsafe { &mut *frame.cast::<Frame>() };
    if frame.outcome.is_some() {
        crate::fail("actor blocking worker published twice");
    }
    let outcome = match kind {
        2 => Err(Error::Allocation(AllocError::OutOfMemory)),
        0 | 1 if len > frame.output_limit => Err(Error::LimitExceeded),
        0 | 1 => {
            let bytes = if len == 0 {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(data, len) }
            };
            budget::output(|| copy(bytes)).map(if kind == 0 {
                Payload::Success
            } else {
                Payload::WorkerError
            })
        }
        _ => crate::fail("invalid actor blocking outcome"),
    };
    frame.outcome = Some(outcome);
}
