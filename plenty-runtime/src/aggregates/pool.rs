//! Native half of `std.net.pool`: connections lent to threads and actors.
//!
//! `registry` holds the pools. Plenty code refers to one through a `Hold`, a
//! native owner in the caller's own heap that stands for the pool itself, a
//! place in the queue or a lent connection. Its destructor gives back whatever
//! it holds. A trap runs no destructor, so `actor_heap::discard` calls
//! `reclaim` for the heap instead.
//!
//! Each I/O operation makes one attempt. Retries, deadlines and cancellation
//! are checked Plenty in `std.net.pool`. Only the borrower uses a lent socket,
//! so transfers take no lock.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[path = "pool/registry.rs"]
mod registry;
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[path = "pool/session.rs"]
mod session;

// Outcomes shared with `std.net.pool`. Counts are never negative.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod outcome {
    pub const READY: i64 = 0;
    pub const EMPTY: i64 = 1;
    pub const WAIT: i64 = 2;
    /// Handshake steps.
    pub const WAIT_READ: i64 = 1;
    pub const WAIT_WRITE: i64 = 2;
    pub const CLOSED: i64 = -1;
    pub const QUEUE_FULL: i64 = -2;
    pub const STATE_TOO_LARGE: i64 = -3;
    pub const UNREAD: i64 = -4;
    /// Added to a `std.tls` code, all of which are between -1 and -99.
    pub const TLS: i64 = -100;
}
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
use outcome::*;

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(crate) use registry::reclaim;

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod native {
    use super::super::byte_storage::{self, Storage};
    use super::outcome::*;
    use super::registry::{self, After, Attempt, Limits, Link, Rest, Secured};
    use super::session::{self, Fault};
    use crate::memory::{self, Header};
    use crate::text_io::{Error, Kind};
    use std::os::fd::AsRawFd;
    use std::ptr::NonNull;
    use std::time::Duration;

    #[derive(Clone, Copy, PartialEq)]
    enum Kept {
        Nothing,
        Waiting,
        Place(usize),
        Pool,
    }

    #[repr(C)]
    struct Hold {
        storage: Storage,
        pool: u64,
        /// 0 until the pool has served or queued this request.
        ticket: u64,
        side: bool,
        kept: Kept,
        /// What to wait for: the connection, or the queue entry's or pool's
        /// event. The pool's record keeps it open. -1 when there is none.
        fd: i32,
        /// The connection's TLS session. The pool's record owns it, for at
        /// least as long as this loan.
        session: Option<NonNull<dyn Secured>>,
    }

    impl Hold {
        fn secured(&mut self) -> Option<(&mut dyn Secured, i32)> {
            // SAFETY: only the borrower uses the session of a lent connection,
            // and this borrow of the hold covers the use.
            self.session
                .map(|session| (unsafe { &mut *session.as_ptr() }, self.fd))
        }

        fn link(&mut self, link: Option<Link>) {
            self.fd = link.map_or(-1, |link| link.fd);
            self.session = link.and_then(|link| link.session);
        }

        fn forget(&mut self) {
            self.kept = Kept::Nothing;
            self.link(None);
        }

        /// Ends the wait, the loan or the pool. A loan's connection is closed.
        fn end(&mut self) {
            let ticket = self.ticket;
            let kept = self.kept;
            self.forget();
            let after = match kept {
                Kept::Nothing => return,
                Kept::Pool => return registry::close(self.pool, true),
                Kept::Waiting => registry::with(self.pool, |state| state.leave(ticket)),
                Kept::Place(index) => {
                    registry::with(self.pool, |state| state.abandon(index, ticket))
                }
            };
            if let Some(after) = after {
                after.settle();
            }
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            self.end();
        }
    }

    unsafe extern "C" fn destroy(pointer: *mut Header) {
        // SAFETY: the last owner has gone; `create` allocated a `Hold`.
        unsafe {
            std::ptr::drop_in_place(pointer.cast::<Hold>());
            memory::free::<Hold, u8>(pointer.cast(), 0);
        }
    }

    fn create(pool: u64, side: bool) -> Result<*mut Hold, Error> {
        let owner = memory::try_allocate::<Hold, u8>(0)?;
        // SAFETY: fresh, exclusively owned memory with the right layout.
        unsafe {
            owner.write(Hold {
                storage: Storage::ordinary(destroy, Vec::new()),
                pool,
                ticket: 0,
                side,
                kept: Kept::Nothing,
                fd: -1,
                session: None,
            });
        }
        Ok(owner)
    }

    /// The object behind a `ByteStorage` operand.
    unsafe fn hold<'a>(value: u128) -> &'a mut Hold {
        let pointer = value as *mut Hold;
        // SAFETY: the operand is a live native owner that this call borrows.
        // The destructor proves its type.
        unsafe {
            if (*pointer.cast::<Header>())
                .destroy
                .map(|f| f as *const () as usize)
                != Some(destroy as *const () as usize)
            {
                crate::fail("std.net.pool operand is not a pool object");
            }
            &mut *pointer
        }
    }

    fn open(host: &[u8], setup: &[u8], shape: u64, sizes: u64, idle: u64) -> Result<u128, Error> {
        let limits = Limits {
            connections: (shape >> 16) as u16 as usize,
            side: (shape >> 32) as u16 as usize,
            waiters: (sizes >> 32) as usize,
            state: sizes as u32 as usize,
            idle: Duration::from_nanos(idle),
        };
        let owner = create(0, false)?;
        // SAFETY: just created; freed here if registration fails.
        let hold = unsafe { &mut *owner };
        match registry::open(host, setup, shape as u16, limits) {
            Ok(Some((id, fd))) => {
                hold.pool = id;
                hold.kept = Kept::Pool;
                hold.fd = fd;
                Ok(owner as u128)
            }
            other => {
                unsafe { destroy(owner.cast()) };
                Err(other
                    .err()
                    .unwrap_or(crate::memory::AllocError::CapacityOverflow.into()))
            }
        }
    }

    /// Whether an idle connection has nothing to read: no late reply, notice,
    /// end of input or error.
    fn quiet(hold: &mut Hold) -> bool {
        if let Some((session, fd)) = hold.secured() {
            return session.quiet(fd);
        }
        let fd = hold.fd;
        let mut byte = 0u8;
        loop {
            // SAFETY: one writable byte and a descriptor this loan keeps open.
            let count = unsafe {
                libc::recv(
                    fd,
                    (&raw mut byte).cast(),
                    1,
                    libc::MSG_PEEK | libc::MSG_DONTWAIT,
                )
            };
            if count >= 0 {
                return false;
            }
            match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::EINTR) => {}
                code => return code == Some(libc::EAGAIN),
            }
        }
    }

    /// One attempt to get a place. After `WAIT`, wait for the hold to become
    /// readable and try again.
    fn acquire(hold: &mut Hold) -> Result<i64, Error> {
        registry::expire(hold.pool);
        let borrower = registry::borrower();
        let mut event = None;
        loop {
            let mut after = After::default();
            let (ticket, side) = (&mut hold.ticket, hold.side);
            let attempt = registry::with(hold.pool, |state| {
                state.acquire(ticket, borrower, side, &mut event, &mut after)
            });
            after.settle();
            match attempt.unwrap_or(Attempt::Closed) {
                Attempt::NeedsEvent => event = Some(registry::event()?),
                Attempt::Wait(fd) => {
                    hold.kept = Kept::Waiting;
                    hold.fd = fd;
                    return Ok(WAIT);
                }
                Attempt::QueueFull => return Ok(QUEUE_FULL),
                Attempt::Closed => {
                    hold.forget();
                    return Ok(CLOSED);
                }
                Attempt::Place(index, link) => return Ok(check(hold, index, link)),
            }
        }
    }

    /// Moves the loan past idle connections that are no longer usable.
    fn check(hold: &mut Hold, mut index: usize, mut link: Option<Link>) -> i64 {
        loop {
            hold.kept = Kept::Place(index);
            hold.link(link);
            if link.is_none() {
                return EMPTY;
            }
            if quiet(hold) {
                return READY;
            }
            hold.link(None);
            let Some((after, other, next)) =
                registry::with(hold.pool, |state| state.replace(index))
            else {
                return CLOSED;
            };
            after.settle();
            (index, link) = (other, next);
        }
    }

    fn closing(hold: &Hold) -> bool {
        registry::with(hold.pool, |state| state.closing()).unwrap_or(true)
    }

    /// Starts connecting the place to an address, replacing an earlier attempt.
    fn connect(hold: &mut Hold, place: u64, high: u64, low: u64) -> Result<i64, Error> {
        let Kept::Place(index) = hold.kept else {
            return Ok(CLOSED);
        };
        // The encoding of `std.net`: family, port, address and IPv6 scope.
        let mut encoded = [0; 23];
        encoded[0] = place as u8;
        encoded[1..3].copy_from_slice(&((place >> 8) as u16).to_be_bytes());
        let address = if encoded[0] == 4 {
            encoded[3..7].copy_from_slice(&(low as u32).to_be_bytes());
            &encoded[..7]
        } else {
            encoded[3..11].copy_from_slice(&high.to_be_bytes());
            encoded[11..19].copy_from_slice(&low.to_be_bytes());
            encoded[19..].copy_from_slice(&((place >> 32) as u32).to_be_bytes());
            &encoded[..]
        };
        let socket = super::super::net::native::connecting(address)?;
        let fd = socket.as_raw_fd();
        let socket = crate::actor_heap::outside(|| std::sync::Arc::new(socket));
        let ticket = hold.ticket;
        match registry::with(hold.pool, |state| state.install(index, ticket, socket)) {
            Some(Ok(_replaced)) => {
                hold.fd = fd;
                Ok(0)
            }
            _ => Ok(CLOSED),
        }
    }

    /// A transfer's result. A shutdown by `Pool.close` looks like the end of
    /// input or a reset, and must not be reported as either.
    fn transferred(hold: &Hold, count: isize) -> Result<i64, Error> {
        if count > 0 {
            return Ok(count as i64);
        }
        let error = std::io::Error::last_os_error();
        if count < 0 && matches!(error.raw_os_error(), Some(libc::EAGAIN | libc::EINTR)) {
            return Err(error.into());
        }
        if closing(hold) {
            return Ok(CLOSED);
        }
        if count < 0 { Err(error.into()) } else { Ok(0) }
    }

    /// The same for a TLS session, whose failures are values.
    fn finished(hold: &Hold, result: Result<i64, Fault>) -> Result<i64, Error> {
        match result {
            Ok(count) if count > 0 => Ok(count),
            Err(Fault::Io(error))
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) =>
            {
                Err(error.into())
            }
            _ if closing(hold) => Ok(CLOSED),
            Ok(count) => Ok(count),
            Err(Fault::Tls(code)) => Ok(TLS + code),
            Err(Fault::Io(error)) => Err(error.into()),
        }
    }

    /// One step of the handshake, which the first call begins.
    fn start_tls(hold: &mut Hold) -> Result<i64, Error> {
        let Kept::Place(index) = hold.kept else {
            return Ok(CLOSED);
        };
        if hold.session.is_none() {
            let security = registry::with(hold.pool, |state| state.security.clone());
            let Some(security) = security.flatten() else {
                return Ok(CLOSED);
            };
            let session = match security.start() {
                Ok(session) => session,
                Err(code) => return Ok(TLS + code),
            };
            let ticket = hold.ticket;
            match registry::with(hold.pool, |state| state.secure(index, ticket, session)) {
                Some(Ok(session)) => hold.session = Some(session),
                _ => return Ok(CLOSED),
            }
        }
        let Some((session, fd)) = hold.secured() else {
            return Ok(CLOSED);
        };
        let result = session.handshake(fd);
        finished(hold, result)
    }

    fn release(hold: &mut Hold, saved: &[u8]) -> Result<i64, Error> {
        let Kept::Place(index) = hold.kept else {
            return Ok(CLOSED);
        };
        let limit = registry::with(hold.pool, |state| state.max_state()).unwrap_or(0);
        if saved.len() > limit {
            return Ok(STATE_TOO_LARGE);
        }
        match hold.secured().map(|(session, _)| session.rest()) {
            Some(Rest::Data) => return Ok(UNREAD),
            // The borrower has all its replies. A plain connection that ended
            // is found by the next borrower's idle check, which spares every
            // release a system call.
            Some(Rest::End) => {
                hold.end();
                registry::expire(hold.pool);
                return Ok(0);
            }
            Some(Rest::Nothing) | None => {}
        }
        let saved = registry::outside_copy(saved)?;
        let ticket = hold.ticket;
        hold.forget();
        let ended = registry::with(hold.pool, |state| state.release(index, ticket, saved));
        if let Some((after, _old)) = ended {
            after.settle();
        }
        registry::expire(hold.pool);
        Ok(0)
    }

    fn copy(target: u128, source: Option<&[u8]>) -> i64 {
        let Some(source) = source else {
            return CLOSED;
        };
        // SAFETY: the operand is an exclusive loan of a live buffer.
        let bytes = unsafe { (*(target as *mut Storage)).as_mut_slice() };
        if bytes.len() != source.len() {
            crate::fail("std.net.pool copy has the wrong length");
        }
        bytes.copy_from_slice(source);
        source.len() as i64
    }

    /// Operands are live values of the signatures in `src/pool.rs`.
    // Inlined so each operation's entry symbol keeps only its own arm.
    #[inline(always)]
    pub(super) unsafe fn call(op: i64, operands: [u128; 5]) -> Result<u128, Error> {
        let [a, b, c, d, e] = operands;
        // SAFETY: see above. No operand aliases another.
        let result = unsafe {
            match op {
                770 => {
                    return open(
                        super::super::text_views::bytes(a),
                        byte_storage::view_bytes(b),
                        c as u64,
                        d as u64,
                        e as u64,
                    );
                }
                771 => return create(a as u64, b as u8 != 0).map(|owner| owner as u128),
                772 => acquire(hold(a))?,
                773 => {
                    let hold = hold(a);
                    if hold.fd < 0 {
                        return Err(Kind::Closed.into());
                    }
                    return super::super::readiness::native::wait_descriptor(
                        hold.fd, b as u8, c as u64, d,
                    );
                }
                774 => connect(hold(a), b as u64, c as u64, d as u64)?,
                775 => {
                    let hold = hold(a);
                    match super::super::net::native::finish_connect(hold.fd) {
                        Ok(_) => {
                            registry::with(hold.pool, |state| state.opened += 1);
                            0
                        }
                        Err(_) if closing(hold) => CLOSED,
                        Err(error) => return Err(error),
                    }
                }
                776 => {
                    let hold = hold(d);
                    let bytes = (*(a as *mut Storage)).as_mut_slice();
                    let range = byte_storage::range(b, c, bytes.len());
                    let target = &mut bytes[range];
                    if let Some((session, fd)) = hold.secured() {
                        let result = session.read(fd, target);
                        return finished(hold, result).map(|count| count as u64 as u128);
                    }
                    let count = libc::recv(
                        hold.fd,
                        target.as_mut_ptr().cast(),
                        target.len(),
                        libc::MSG_DONTWAIT,
                    );
                    transferred(hold, count)?
                }
                777 => {
                    let hold = hold(b);
                    let source = byte_storage::view_bytes(a);
                    if let Some((session, fd)) = hold.secured() {
                        let result = session.write(fd, source);
                        return finished(hold, result).map(|count| count as u64 as u128);
                    }
                    let count = libc::send(
                        hold.fd,
                        source.as_ptr().cast(),
                        source.len(),
                        libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                    );
                    transferred(hold, count)?
                }
                778 => registry::with(a as u64, |state| state.number(b as u8)).unwrap_or(CLOSED),
                779 => registry::with(b as u64, |state| {
                    let source = if c as u8 == 0 {
                        &state.host
                    } else {
                        &state.setup
                    };
                    copy(a, Some(source))
                })
                .unwrap_or(CLOSED),
                780 => {
                    let hold = hold(a);
                    match b as u8 {
                        0 => hold.pool as i64,
                        2 => hold.session.is_some() as i64,
                        3 => registry::with(hold.pool, |state| state.security.is_some())
                            .unwrap_or(false) as i64,
                        _ => saved(hold, |bytes| {
                            bytes.map_or(CLOSED, |bytes| bytes.len() as i64)
                        }),
                    }
                }
                781 => saved(hold(b), |bytes| copy(a, bytes)),
                782 => release(hold(a), byte_storage::view_bytes(b))?,
                783 => {
                    let hold = hold(a);
                    if hold.kept != Kept::Pool {
                        return Ok(READY as u64 as u128);
                    }
                    registry::close(hold.pool, false);
                    if registry::finish(hold.pool) {
                        hold.forget();
                        READY
                    } else {
                        WAIT
                    }
                }
                784 => {
                    let hold = hold(a);
                    match session::security(b, super::super::text_views::bytes(c), d as usize) {
                        Ok(security) => {
                            registry::with(hold.pool, |state| state.security = Some(security));
                            READY
                        }
                        Err(code) => TLS + code,
                    }
                }
                785 => start_tls(hold(a))?,
                _ => crate::fail("invalid pool operation"),
            }
        };
        Ok(result as u64 as u128)
    }

    fn saved(hold: &Hold, read: impl FnOnce(Option<&[u8]>) -> i64) -> i64 {
        let Kept::Place(index) = hold.kept else {
            return CLOSED;
        };
        registry::with(hold.pool, |state| read(state.saved(index, hold.ticket))).unwrap_or(CLOSED)
    }
}

#[inline(always)]
pub(super) unsafe fn call(op: i64, operands: [u128; 5]) -> u128 {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    // SAFETY: forwarded from the dispatcher.
    let result = unsafe { native::call(op, operands) };
    #[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
    let result = {
        let _ = (op, operands);
        Err(crate::text_io::Kind::Unsupported.into())
    };
    crate::text_io::result(result)
}
