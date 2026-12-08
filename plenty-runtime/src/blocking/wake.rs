use super::Error;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicU64, Ordering};

#[repr(align(64))]
struct Publication(AtomicU64);

// Hints only. Two live homes that map to the same counter can trigger an
// extra scan. The pool registry still validates the home and attachment.
static PUBLICATIONS: [Publication; 256] = [const { Publication(AtomicU64::new(0)) }; 256];

fn publication(fd: RawFd) -> &'static AtomicU64 {
    &PUBLICATIONS[fd as usize % PUBLICATIONS.len()].0
}

pub(super) fn epoch(fd: RawFd) -> u64 {
    publication(fd).load(Ordering::Acquire)
}

pub(super) struct Home {
    fd: OwnedFd,
    published: &'static AtomicU64,
}

impl Home {
    pub fn retain(fd: RawFd) -> Result<Option<Self>, Error> {
        Ok(retain(fd)?.map(|copy| Self {
            fd: copy,
            // The scheduler samples the original descriptor. Its number can
            // safely be reused after shutdown because the counter is static.
            published: publication(fd),
        }))
    }

    pub fn publish(&self) {
        self.published.fetch_add(1, Ordering::Release);
        signal(self.fd.as_raw_fd());
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colliding_homes_share_only_a_hint() {
        let home = create().unwrap();
        let source = home.as_raw_fd();
        // Submitters retain distinct eventfds. Only the numeric descriptor
        // selects the hint, so this check needs no large fd limit.
        let collision = source + PUBLICATIONS.len() as i32;
        let observed = epoch(collision);
        Home::retain(source).unwrap().unwrap().publish();
        assert_ne!(epoch(collision), observed);
        let mut count = 0u64;
        assert_eq!(unsafe { libc::read(source, (&raw mut count).cast(), 8) }, 8);
        assert_eq!(count, 1);
    }
}
