//! A worker waits on one durable signal for incoming work and last-pin release.
//! Only the home thread owns the descriptor and processes physical retirements.
use super::*;
use std::cell::OnceCell;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

thread_local! {
    static WAKE: OnceCell<OwnedFd> = const { OnceCell::new() };
    // One bit per physical heap. No allocation on the retirement path.
    static DEFERRED: Cell<[u64; MAX_HEAPS / 64]> = const { Cell::new([0; MAX_HEAPS / 64]) };
}

pub(super) fn wake_fd() -> Option<RawFd> {
    WAKE.with(|cell| {
        if let Some(fd) = cell.get() {
            return Some(fd.as_raw_fd());
        }
        // SAFETY: eventfd returns a new descriptor on success.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return None;
        }
        cell.set(unsafe { OwnedFd::from_raw_fd(fd) }).unwrap();
        Some(fd)
    })
}

pub(super) fn signal(fd: RawFd) {
    let one = 1u64;
    loop {
        // SAFETY: the delivery lifetime lock protects the borrowed descriptor
        // until this write completes; the owner retires all heaps before exit.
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

pub(super) fn wait() -> i64 {
    let Some(fd) = wake_fd() else { return -1 };
    let mut watch = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: one live pollfd and one initialized eight-byte buffer.
        let ready = unsafe { libc::poll(&raw mut watch, 1, -1) };
        if ready > 0 {
            let mut count = 0u64;
            if unsafe { libc::read(fd, (&raw mut count).cast(), 8) } == 8 {
                return 0;
            }
        }
        if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return -1;
        }
    }
}

pub(super) fn retire(heap: i64) -> i64 {
    let result = discard(heap);
    if result == PINNED {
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
