use super::{SocketWait, owned};
use crate::control::{Wake, plenty_control, wake};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;

#[test]
fn cancelling_after_registration_wakes_the_private_read_wait() {
    let (reader, mut peer) = UnixStream::pair().unwrap();
    // SAFETY: epoll_create1 takes only the close-on-exec flag.
    let selector = owned(unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) }).unwrap();
    let mut event = libc::epoll_event { events: 0, u64: 0 };
    // SAFETY: the token constructor needs no arguments and returns a live owned
    // reference, retained until the private selector registration is removed.
    unsafe {
        let mut token = 0;
        plenty_control(0, std::ptr::null(), &mut token);
        assert_eq!(token >> 64, 0);
        let Wake::Descriptor(cancel) = wake(token) else {
            panic!("expected a cancellation wake descriptor");
        };
        let arm = |cancel| {
            SocketWait::arm(
                selector.as_raw_fd(),
                7,
                reader.as_raw_fd(),
                libc::POLLIN,
                cancel,
                u64::MAX,
            )
            .unwrap()
        };
        let registration = arm(cancel);
        assert_eq!(libc::epoll_wait(selector.as_raw_fd(), &mut event, 1, 0), 0);
        plenty_control(1, &token, &mut 0);
        assert_eq!(
            libc::epoll_wait(selector.as_raw_fd(), &mut event, 1, 1000),
            1
        );
        // Copy the key out of epoll_event to avoid borrowing a packed field.
        let key = event.u64;
        assert_eq!(key, (1 << 63) | 7);
        // A concurrent spawn can retain the private epoll until exec.
        let inherited = registration.events.try_clone().unwrap();
        drop(registration);
        assert_eq!(libc::epoll_wait(selector.as_raw_fd(), &mut event, 1, 0), 0);

        // The next wait on the same actor uses the same routing key.
        let next = arm(-1);
        assert_eq!(libc::epoll_wait(selector.as_raw_fd(), &mut event, 1, 0), 0);
        peer.write_all(b"x").unwrap();
        assert_eq!(
            libc::epoll_wait(selector.as_raw_fd(), &mut event, 1, 1000),
            1
        );
        let key = event.u64;
        assert_eq!(key, (1 << 63) | 7);
        drop(next);
        drop(inherited);
        crate::memory::plenty_release(token as *mut _);
    }
}
