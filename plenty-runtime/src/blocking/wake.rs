use super::Error;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

pub(super) fn create() -> Result<OwnedFd, Error> {
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    (fd >= 0)
        .then(|| unsafe { OwnedFd::from_raw_fd(fd) })
        .ok_or(Error::System)
}

pub(super) fn retain(fd: RawFd) -> Result<Option<OwnedFd>, Error> {
    if fd == -1 {
        return Ok(None);
    }
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    (copy >= 0)
        .then(|| Some(unsafe { OwnedFd::from_raw_fd(copy) }))
        .ok_or(Error::System)
}

pub(super) fn signal(fd: RawFd) {
    let value = 1u64;
    loop {
        if unsafe { libc::write(fd, (&raw const value).cast(), 8) } == 8 {
            return;
        }
        match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EAGAIN) => return,
            _ => crate::fail("actor blocking wake write failed"),
        }
    }
}

pub(super) fn clear(fd: RawFd) {
    let mut value = 0u64;
    loop {
        if unsafe { libc::read(fd, (&raw mut value).cast(), 8) } == 8 {
            return;
        }
        match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::EINTR) => continue,
            Some(libc::EAGAIN) => return,
            _ => crate::fail("actor blocking wake read failed"),
        }
    }
}

pub(super) fn watch(selector: RawFd, fd: RawFd, key: u64) -> Result<(), Error> {
    let mut event = libc::epoll_event {
        events: libc::EPOLLIN as u32,
        u64: key,
    };
    if unsafe { libc::epoll_ctl(selector, libc::EPOLL_CTL_ADD, fd, &raw mut event) } != 0 {
        return Err(Error::System);
    }
    Ok(())
}

pub(super) fn unwatch(selector: RawFd, fd: RawFd) {
    // Closing either original owner does not invalidate our retained descriptors.
    // Other selector users may already have removed this registration.
    unsafe {
        libc::epoll_ctl(selector, libc::EPOLL_CTL_DEL, fd, std::ptr::null_mut());
    }
}
