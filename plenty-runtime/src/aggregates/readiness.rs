//! Readiness waits behind `std.ready` that a cancellation token ends at once,
//! and selectors that wait on many handles in one call.
//!
//! A cancellable wait polls the handle together with the token's wake
//! descriptor (see `control::wake`), so `cancel()` wakes it directly. A
//! selector is an epoll instance owned by a `File`. Registrations are
//! level-triggered and keyed by a caller-chosen `u64`; closing a registered
//! handle removes it. A blocking selector wait polls the epoll descriptor with
//! the token's wake descriptor. An immediate wait collects events directly.
//! Deadlines, retries and event decoding are checked Plenty in std.ready.
use super::Type;
use crate::text_io::{self, Kind};

/// Bytes per event in a selector's event buffer: the key as eight
/// little-endian bytes, the readiness bits, then seven zero bytes.
const EVENT_SIZE: usize = 16;

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(super) mod native {
    use super::super::byte_storage::Storage;
    use super::*;
    use crate::control::{Wake, wake};
    use crate::text_io::Error;
    use std::os::fd::{FromRawFd, OwnedFd};

    /// The longest a wait blocks when the token has no wake descriptor.
    const SLICE: u64 = 10_000_000;
    /// Events collected per selector wait; more stay ready for the next one.
    const BATCH: usize = 64;

    const POLLIN: i16 = 0x1;
    const POLLOUT: i16 = 0x4;
    const EPOLL_CLOEXEC: i32 = 0o2000000;
    const EPOLL_CTL_ADD: i32 = 1;
    const EPOLL_CTL_DEL: i32 = 2;
    const EPOLL_CTL_MOD: i32 = 3;
    const EPOLLIN: u32 = 0x1;
    const EPOLLOUT: u32 = 0x4;
    const EPOLLERR: u32 = 0x8;
    const EPOLLHUP: u32 = 0x10;
    const EEXIST: i32 = 17;
    const ENOENT: i32 = 2;

    use libc::epoll_event as EpollEvent;

    unsafe extern "C" {
        fn epoll_create1(flags: i32) -> i32;
        fn epoll_ctl(epoll: i32, op: i32, fd: i32, event: *mut EpollEvent) -> i32;
        fn epoll_wait(epoll: i32, events: *mut EpollEvent, count: i32, timeout: i32) -> i32;
    }

    fn checked(status: i32) -> Result<i32, Error> {
        if status < 0 {
            Err(std::io::Error::last_os_error().into())
        } else {
            Ok(status)
        }
    }

    fn interest(bits: u8) -> Result<i16, Error> {
        if bits == 0 || bits > 3 {
            return Err(Kind::InvalidInput.into());
        }
        Ok(if bits & 1 != 0 { POLLIN } else { 0 } | if bits & 2 != 0 { POLLOUT } else { 0 })
    }

    /// One `ppoll` on `fd` and, when the token has one, its wake descriptor.
    /// Returns `fd`'s revents; zero means the timeout elapsed or the token
    /// was cancelled. An interrupted poll is the error EINTR.
    unsafe fn poll(fd: i32, events: i16, timeout: u64, token: u128) -> Result<i16, Error> {
        // SAFETY: the caller holds a live token loan.
        let (wake_fd, timeout) = match unsafe { wake(token) } {
            Wake::Cancelled => return Ok(0),
            Wake::Descriptor(wake_fd) => (wake_fd, timeout),
            Wake::Unavailable => (-1, timeout.min(SLICE)),
        };
        crate::files::poll_descriptor(fd, events, wake_fd, timeout)
    }

    unsafe fn wait(file: u128, bits: u8, timeout: u64, token: u128) -> Result<u128, Error> {
        // SAFETY: compiler-checked loans of a file and a token.
        unsafe {
            interest(bits)?;
            wait_descriptor(
                crate::files::descriptor(file as *const _)?,
                bits,
                timeout,
                token,
            )
        }
    }

    /// Waits for an open descriptor; `token` is a live loan. Returns readiness
    /// bits, or 0 after a timeout or cancellation.
    pub(crate) unsafe fn wait_descriptor(
        fd: i32,
        bits: u8,
        timeout: u64,
        token: u128,
    ) -> Result<u128, Error> {
        // SAFETY: forwarded.
        let ready = unsafe { poll(fd, interest(bits)?, timeout, token)? };
        Ok(crate::files::readiness_bits(ready))
    }

    fn open(ty: &'static Type) -> Result<u128, Error> {
        // SAFETY: an integer flag; the fresh descriptor is owned here only.
        let fd = checked(unsafe { epoll_create1(EPOLL_CLOEXEC) })?;
        // SAFETY: nothing else owns the descriptor epoll_create1 returned.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        crate::files::adopt_socket(std::fs::File::from(owned), ty)
    }

    /// Adds or changes `target`'s registration; interest 0 removes it.
    /// Removing a handle that is not registered succeeds.
    fn control(selector: i32, target: i32, key: u64, bits: u8) -> Result<u128, Error> {
        let mut event = EpollEvent {
            events: 0,
            u64: key,
        };
        if bits == 0 {
            // SAFETY: live descriptors; the event is ignored for removal.
            if unsafe { epoll_ctl(selector, EPOLL_CTL_DEL, target, &mut event) } < 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(ENOENT) {
                    return Err(error.into());
                }
            }
            return Ok(0);
        }
        let events = interest(bits)?;
        event.events = if events & POLLIN != 0 { EPOLLIN } else { 0 }
            | if events & POLLOUT != 0 { EPOLLOUT } else { 0 };
        // SAFETY: live descriptors and an initialized event.
        if unsafe { epoll_ctl(selector, EPOLL_CTL_ADD, target, &mut event) } < 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(EEXIST) {
                return Err(error.into());
            }
            // SAFETY: as above, for a registered descriptor.
            checked(unsafe { epoll_ctl(selector, EPOLL_CTL_MOD, target, &mut event) })?;
        }
        Ok(0)
    }

    /// Waits until a registered handle is ready, the timeout elapses or the
    /// token is cancelled, then writes up to `out.len() / 16` events.
    unsafe fn select(
        out: &mut [u8],
        selector: i32,
        timeout: u64,
        token: u128,
    ) -> Result<u128, Error> {
        let slots = out.as_chunks_mut::<EVENT_SIZE>().0;
        let capacity = slots.len().min(BATCH);
        if capacity == 0 {
            return Err(Kind::InvalidInput.into());
        }
        // An immediate epoll_wait samples readiness itself. It cannot sleep,
        // so cancellation needs only its flag, without a wake descriptor.
        if timeout == 0 {
            // SAFETY: the caller holds a live token loan throughout select.
            if unsafe { &*(token as *const crate::control::Token) }.is_cancelled() {
                return Ok(0);
            }
        } else if unsafe { poll(selector, POLLIN, timeout, token)? } & POLLIN == 0 {
            return Ok(0);
        }
        let mut events = [EpollEvent { events: 0, u64: 0 }; BATCH];
        // SAFETY: room for `capacity` events; a zero timeout does not block.
        let count =
            checked(unsafe { epoll_wait(selector, events.as_mut_ptr(), capacity as i32, 0) })?;
        decode(
            &mut slots[..capacity],
            &events[..count as usize],
            |event, scratch| {
                #[cfg(all(
                    target_env = "gnu",
                    any(target_arch = "aarch64", target_arch = "x86_64")
                ))]
                {
                    crate::actor_heap::expand_event(selector, event, scratch)
                }
                #[cfg(not(all(
                    target_env = "gnu",
                    any(target_arch = "aarch64", target_arch = "x86_64")
                )))]
                {
                    let _ = (event, scratch);
                    None
                }
            },
        )
    }

    fn decode(
        slots: &mut [[u8; EVENT_SIZE]],
        events: &[EpollEvent],
        mut expand: impl FnMut(&EpollEvent, &mut [EpollEvent]) -> Option<Result<usize, Error>>,
    ) -> Result<u128, Error> {
        let mut scratch = [EpollEvent { events: 0, u64: 0 }; BATCH];
        let mut written = 0;
        for (index, event) in events.iter().enumerate() {
            // Reserve a slot for each remaining outer event, including private
            // wakes. One busy group cannot exceed the stage's batch limit.
            let room = slots.len() - written - (events.len() - index - 1);
            let batch = match expand(event, &mut scratch[..room]) {
                None => std::slice::from_ref(event),
                Some(Ok(count)) => &scratch[..count],
                // An earlier group may already be muted. Deliver its decoded
                // events now. The failing level registration remains pollable.
                Some(Err(_)) if written != 0 => break,
                Some(Err(error)) => return Err(error),
            };
            for ready in batch {
                encode(ready, &mut slots[written]);
                written += 1;
            }
        }
        Ok(written as u128)
    }

    fn encode(event: &EpollEvent, slot: &mut [u8]) {
        let (flags, key) = (event.events, event.u64);
        let mut bits = 0u8;
        for (flag, bit) in [(EPOLLIN, 1), (EPOLLOUT, 2), (EPOLLHUP, 4), (EPOLLERR, 8)] {
            if flags & flag != 0 {
                bits |= bit;
            }
        }
        slot[..8].copy_from_slice(&key.to_le_bytes());
        slot[8] = bits;
        slot[9..].fill(0);
    }

    // Inlined so each operation's entry symbol keeps only its own arm.
    #[inline(always)]
    pub(super) unsafe fn call(
        op: i64,
        operands: [u128; 5],
        descriptor: &'static Type,
    ) -> Result<u128, Error> {
        let [a, b, c, d, _] = operands;
        let file = |value: u128| unsafe { crate::files::descriptor(value as *const _) };
        // SAFETY: compiler signatures check each operand; files, tokens and
        // byte storage are live loans for the duration of the call.
        unsafe {
            match op {
                419 => wait(a, b as u8, c as u64, d),
                420 => open(descriptor.variants[0].fields[0]),
                421 => {
                    let selector = file(a)?;
                    let target = file(b)?;
                    let change = |fd, bits| control(fd, target, c as u64, bits);
                    #[cfg(all(
                        target_env = "gnu",
                        any(target_arch = "aarch64", target_arch = "x86_64")
                    ))]
                    if let Some(result) = crate::actor_heap::actor_watch(
                        selector,
                        &*(b as *const crate::files::File),
                        None,
                        d as u8,
                        change,
                    ) {
                        return result;
                    }
                    change(selector, d as u8)
                }
                422 => {
                    let selector = file(b)?;
                    let out = (*(a as *mut Storage)).as_mut_slice();
                    select(out, selector, c as u64, d)
                }
                #[cfg(all(
                    target_env = "gnu",
                    any(target_arch = "x86_64", target_arch = "aarch64")
                ))]
                427 => {
                    let selector =
                        crate::actor_heap::current_selector().ok_or(Kind::Unsupported)?;
                    let target = file(a)?;
                    crate::actor_heap::actor_watch(
                        selector,
                        &*(a as *const crate::files::File),
                        Some((target, b as u64)),
                        c as u8,
                        |fd, bits| control(fd, target, b as u64, bits),
                    )
                    .ok_or(Kind::Unsupported)?
                }
                #[cfg(all(
                    target_env = "gnu",
                    any(target_arch = "x86_64", target_arch = "aarch64")
                ))]
                428 => {
                    let status = crate::actor_heap::wait_selector(file(a)?, b as u64);
                    if status < 0 {
                        Err(std::io::Error::from_raw_os_error(-status as i32).into())
                    } else {
                        Ok(0)
                    }
                }
                #[cfg(all(
                    target_env = "gnu",
                    any(target_arch = "x86_64", target_arch = "aarch64")
                ))]
                429 => crate::actor_heap::set_peer(&*(a as *const crate::files::File), file(a)?),
                #[cfg(all(
                    target_env = "gnu",
                    any(target_arch = "x86_64", target_arch = "aarch64")
                ))]
                430 => crate::actor_heap::peer_token(),
                #[cfg(all(
                    target_env = "gnu",
                    any(target_arch = "x86_64", target_arch = "aarch64")
                ))]
                431 => crate::actor_heap::forget_peer(),
                #[cfg(not(all(
                    target_env = "gnu",
                    any(target_arch = "x86_64", target_arch = "aarch64")
                )))]
                427..=431 => Err(Kind::Unsupported.into()),
                423 => Ok(file(a)? as u128),
                _ => crate::fail("invalid readiness operation"),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_later_group_error_preserves_the_decoded_prefix() {
            let outer = [
                EpollEvent {
                    events: EPOLLIN,
                    u64: 3,
                },
                EpollEvent {
                    events: EPOLLIN,
                    u64: 4,
                },
            ];
            let mut slots = [[0; EVENT_SIZE]; 3];
            let expand = |event: &EpollEvent, buf: &mut [EpollEvent]| {
                if event.u64 == 4 {
                    return Some(Err(
                        std::io::Error::from(std::io::ErrorKind::Interrupted).into()
                    ));
                }
                assert_eq!(buf.len(), 2);
                buf[0] = EpollEvent {
                    events: EPOLLOUT,
                    u64: 7,
                };
                Some(Ok(1))
            };
            assert!(matches!(decode(&mut slots, &outer, expand), Ok(1)));
            assert_eq!(u64::from_le_bytes(slots[0][..8].try_into().unwrap()), 7);
            assert_eq!(slots[0][8], 2);
            assert!(decode(&mut slots, &outer[1..], expand).is_err());
        }
    }
}

/// Operands are live values of the statically checked signature.
// Inlined so each operation's entry symbol keeps only its own arm.
#[inline(always)]
pub(super) unsafe fn call(op: i64, operands: [u128; 5], descriptor: *const Type) -> u128 {
    #[cfg(all(any(target_os = "macos", windows), target_pointer_width = "64"))]
    if op == 419 {
        let [file, interest, timeout, token, _] = operands;
        // These platforms use the bounded-poll fallback. The Plenty wait loop
        // checks cancellation and the absolute deadline after every slice.
        return text_io::result(unsafe {
            match crate::control::wake(token) {
                crate::control::Wake::Cancelled => Ok(0),
                _ => crate::files::wait_ready(
                    file as *const _,
                    interest as u8,
                    (timeout as u64).min(10_000_000),
                ),
            }
        });
    }
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    {
        // SAFETY: codegen supplies process-lifetime output metadata.
        text_io::result(unsafe { native::call(op, operands, &*descriptor) })
    }
    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    {
        let _ = (op, operands, descriptor, EVENT_SIZE);
        text_io::result(Err(Kind::Unsupported.into()))
    }
}
