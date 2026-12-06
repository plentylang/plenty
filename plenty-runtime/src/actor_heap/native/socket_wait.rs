//! One private level-triggered registration per suspended call. The nested
//! epoll keeps explicit Context.watch registrations and concurrent borrowers
//! of the same fd independent. Closing it removes it from the stage selector.
use crate::text_io::Error;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

#[cfg(test)]
mod tests;

pub(super) struct SocketWait {
    _events: OwnedFd,
    _timer: Option<OwnedFd>,
}

fn owned(fd: i32) -> Result<OwnedFd, Error> {
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: the creating syscall returned a new descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn watch(selector: i32, fd: i32, flags: u32, key: u64) -> Result<(), Error> {
    let mut event = libc::epoll_event {
        events: flags,
        u64: key,
    };
    // SAFETY: epoll copies the event. The file stays open across registration.
    if unsafe { libc::epoll_ctl(selector, libc::EPOLL_CTL_ADD, fd, &mut event) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

impl SocketWait {
    pub(super) fn arm(
        selector: i32,
        key: u64,
        fd: i32,
        flags: i16,
        cancel: i32,
        nanos: u64,
    ) -> Result<Self, Error> {
        let events = owned(unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) })?;
        let read = libc::EPOLLIN as u32;
        let mut interest = 0;
        if flags & libc::POLLIN != 0 {
            interest |= read;
        }
        if flags & libc::POLLOUT != 0 {
            interest |= libc::EPOLLOUT as u32;
        }
        watch(events.as_raw_fd(), fd, interest, 0)?;
        if cancel >= 0 && cancel != fd {
            watch(events.as_raw_fd(), cancel, read, 0)?;
        }
        let timer = if nanos == u64::MAX {
            None
        } else {
            let timer = owned(unsafe {
                libc::timerfd_create(
                    libc::CLOCK_MONOTONIC,
                    libc::TFD_CLOEXEC | libc::TFD_NONBLOCK,
                )
            })?;
            let spec = libc::itimerspec {
                it_interval: libc::timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                },
                it_value: libc::timespec {
                    tv_sec: (nanos / 1_000_000_000) as _,
                    tv_nsec: (nanos % 1_000_000_000) as _,
                },
            };
            // SAFETY: timer is a fresh timerfd and spec is fully initialized.
            if unsafe { libc::timerfd_settime(timer.as_raw_fd(), 0, &spec, std::ptr::null_mut()) }
                < 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            watch(events.as_raw_fd(), timer.as_raw_fd(), read, 0)?;
            Some(timer)
        };
        watch(selector, events.as_raw_fd(), read, (1 << 63) | key)?;
        Ok(Self {
            _events: events,
            _timer: timer,
        })
    }
}
