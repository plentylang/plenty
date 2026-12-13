//! A worker waits on one durable signal for incoming work, run pauses and last-pin release.
//! Only the home thread owns the descriptor and processes physical retirements.
use super::*;
use std::cell::OnceCell;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

thread_local! {
    static WAKE: OnceCell<OwnedFd> = const { OnceCell::new() };
    // One bit per physical heap. No allocation on the retirement path.
    static DEFERRED: Cell<[u64; MAX_HEAPS / 64]> = const { Cell::new([0; MAX_HEAPS / 64]) };
}

pub(super) fn wake_fd() -> Result<RawFd, i32> {
    WAKE.with(|cell| {
        if let Some(fd) = cell.get() {
            return Ok(fd.as_raw_fd());
        }
        // SAFETY: eventfd returns a new descriptor on success.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(errno());
        }
        cell.set(unsafe { OwnedFd::from_raw_fd(fd) }).unwrap();
        Ok(fd)
    })
}

fn errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

pub(super) fn signal(fd: RawFd) {
    let one = 1u64;
    loop {
        // SAFETY: either the delivery lifetime lock or the stage directory lock
        // protects this borrowed descriptor until the write completes.
        if unsafe { libc::write(fd, (&raw const one).cast(), 8) } == 8 {
            return;
        }
        match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EAGAIN) => return, // already readable
            _ => std::process::abort(),   // invalid internal descriptor
        }
    }
}

pub(super) fn wait(deadline: Option<u64>) -> i64 {
    poll(deadline, -1)
}

/// Negative selector descriptors are ignored by poll during retirement.
pub(super) fn poll(deadline: Option<u64>, selector: RawFd) -> i64 {
    let fd = match wake_fd() {
        Ok(fd) => fd,
        Err(code) => return -i64::from(code),
    };
    let mut watches = [fd, selector].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    loop {
        // Recompute after EINTR or a capped wait using std.time's origin.
        let timeout = deadline.map_or(-1, |due| {
            let remaining = due.saturating_sub(crate::time::monotonic());
            i32::try_from(remaining.div_ceil(1_000_000)).unwrap_or(i32::MAX)
        });
        // SAFETY: the owner holds both descriptors throughout the poll.
        let ready = unsafe { libc::poll(watches.as_mut_ptr(), watches.len() as _, timeout) };
        if ready == 0 {
            return 0; // Scheduler rechecks expiration, including capped waits.
        }
        if ready > 0 {
            if watches
                .iter()
                .any(|entry| entry.revents & libc::POLLNVAL != 0)
            {
                return -i64::from(libc::EBADF);
            }
            if watches[0].revents == 0 {
                return 0; // The owner collects the selector batch between turns.
            }
            let mut count = 0u64;
            if unsafe { libc::read(fd, (&raw mut count).cast(), 8) } == 8 {
                return 0;
            }
        }
        let code = errno();
        if code != libc::EINTR {
            return -i64::from(code);
        }
    }
}

pub(super) fn retire(heap: i64) -> i64 {
    let result = discard(heap);
    if result == PINNED {
        // Final reaping can run after the worker's selector has closed.
        #[cfg(target_env = "gnu")]
        activation::retire_wait(heap);
        let index = heap as usize;
        DEFERRED.with(|set| {
            let mut bits = set.get();
            bits[index / 64] |= 1 << (index % 64);
            set.set(bits);
        });
    }
    result
}

// A direct owner discard can complete before the scheduler consumes its wake.
// Withdraw the old bit before reuse, including reuse on the same thread.
pub(super) fn forget(index: usize) {
    DEFERRED.with(|set| {
        let mut bits = set.get();
        bits[index / 64] &= !(1 << (index % 64));
        set.set(bits);
    });
}

/// Called on the scheduler stack between turns and while leaving a worker.
pub(super) fn reap() -> i64 {
    let mut remaining = 0;
    for (word, mut pending) in DEFERRED.with(Cell::get).into_iter().enumerate() {
        while pending != 0 {
            let bit = pending.trailing_zeros();
            pending &= pending - 1;
            if discard((word * 64 + bit as usize) as i64) == PINNED {
                remaining += 1;
            }
        }
    }
    remaining
}
