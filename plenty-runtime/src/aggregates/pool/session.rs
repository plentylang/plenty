//! TLS for `std.net.pool`: a rustls client session per connection.
//!
//! A session outlives the handler that starts it, so its memory belongs to the
//! process, where a failed allocation inside rustls would stop the program.
//! Each session therefore has an arena, and every rustls call on it runs in
//! `actor_heap::within`. When the arena is exhausted the call ends with
//! `ALLOCATION` and the connection is closed.
//!
//! rustls receives whole records only. An idle connection with part of a
//! record is then visible, and rustls never buffers more than one record
//! beyond the plaintext it has decrypted.
//!
//! The registry and the I/O operations use a session through `Secured`, so
//! that only the operation which configures TLS refers to rustls.
//!
//! The sessions of a pool share its `ClientConfig`. Nothing made in an arena
//! may be stored there. In rustls 0.23.48 a session only reads the provider,
//! verifier, certificate resolver, time provider and key log. The one cache it
//! could write, for resumption, is `NoStore`. The references it holds are to
//! the configuration, the store and, during the handshake, a client key. Check
//! this again when upgrading rustls.
use super::super::tls::{self, ALLOCATION, PROTOCOL, Socket, TRUNCATED};
use super::registry::{Rest, Secured, Security};
use crate::actor_heap::{Arena, outside, within};
use rustls::client::{
    ClientSessionStore, Resumption, Tls12ClientSessionValue, Tls12Resumption,
    Tls13ClientSessionValue,
};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, NamedGroup};
use std::io::{self, ErrorKind, Read, Write};
use std::mem::ManuallyDrop;
use std::sync::Arc;

/// At least twice what `the_arena_covers_the_largest_session` measures. Pages
/// that a session never touches stay unmapped.
const ARENA: usize = 768 << 10;
/// Plaintext in one record, and the most that `write` accepts at once.
const FRAGMENT: usize = 16384;
const HEADER: usize = 5;
/// The largest record that TLS 1.2 allows.
const RECORD: usize = HEADER + FRAGMENT + 2048;
/// Ciphertext an idle connection may have received.
const IDLE_INPUT: usize = 65536;
/// Socket reads in one operation, so that a peer which sends only control
/// records cannot keep the caller from checking its deadline.
const ATTEMPTS: usize = 4;

pub(super) enum Fault {
    Io(io::Error),
    Tls(i64),
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        Fault::Io(error)
    }
}

fn blocked(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
}

/// What a pool needs to start sessions. Every session keeps it alive.
struct Client {
    /// The pool's own copy, to which only its sessions refer.
    config: Arc<ClientConfig>,
    /// Also in `config`.
    store: Arc<NoStore>,
    name: ServerName<'static>,
    /// Bytes in each session's arena.
    arena: usize,
}

/// `Resumption::disabled` has the same store, but keeps the only handle to it.
#[derive(Debug)]
struct NoStore;

impl ClientSessionStore for NoStore {
    fn set_kx_hint(&self, _: ServerName<'static>, _: NamedGroup) {}
    fn kx_hint(&self, _: &ServerName<'_>) -> Option<NamedGroup> {
        None
    }
    fn set_tls12_session(&self, _: ServerName<'static>, _: Tls12ClientSessionValue) {}
    fn tls12_session(&self, _: &ServerName<'_>) -> Option<Tls12ClientSessionValue> {
        None
    }
    fn remove_tls12_session(&self, _: &ServerName<'static>) {}
    fn insert_tls13_ticket(&self, _: ServerName<'static>, _: Tls13ClientSessionValue) {}
    fn take_tls13_ticket(&self, _: &ServerName<'static>) -> Option<Tls13ClientSessionValue> {
        None
    }
}

/// Drops references to `shared` until `owners` are left.
///
/// # Safety
/// Nothing can use or drop the others.
unsafe fn reclaim<T>(shared: &Arc<T>, owners: usize) {
    while Arc::strong_count(shared) > owners {
        // SAFETY: from the caller; `shared` keeps the value alive.
        unsafe { Arc::decrement_strong_count(Arc::as_ptr(shared)) };
    }
}

/// The security settings of a pool, or a `std.tls` code. `config` is a
/// `std.tls` client configuration. Tests make `arena` small; 0 is the usual
/// size.
pub(super) unsafe fn security(
    config: u128,
    name: &[u8],
    arena: usize,
) -> Result<Arc<dyn Security>, i64> {
    outside(|| {
        // SAFETY: forwarded from the caller.
        let (config, name) = unsafe { tls::client_settings(config, name) }?;
        let arena = if arena == 0 { ARENA } else { arena };
        Ok(Arc::new(Client::new(&config, name, arena)) as Arc<dyn Security>)
    })
}

impl Client {
    fn new(config: &ClientConfig, name: ServerName<'static>, arena: usize) -> Self {
        let store = Arc::new(NoStore);
        let mut config = config.clone();
        config.resumption =
            Resumption::store(store.clone()).tls12_resumption(Tls12Resumption::Disabled);
        Client {
            config: Arc::new(config),
            store,
            name,
            arena,
        }
    }
}

impl Drop for Client {
    /// Releases the references of rustls calls that ran out of memory. Their
    /// frames were abandoned, so nothing else can. A client key that such a
    /// call had taken stays in memory, once for each `std.tls` configuration.
    fn drop(&mut self) {
        // SAFETY: every session has ended, so the other references were in
        // arenas that no longer exist. `config` owns one reference to `store`.
        unsafe {
            reclaim(&self.config, 1);
            reclaim(&self.store, 2);
        }
    }
}

impl Security for Client {
    fn start(self: Arc<Self>) -> Result<Box<dyn Secured>, i64> {
        outside(|| Ok(Box::new(Session::new(self)?) as Box<dyn Secured>))
    }
}

struct Session {
    /// Lives in `arena`, with everything it allocates.
    connection: ManuallyDrop<ClientConnection>,
    /// False during a rustls call and after one that did not return. The
    /// connection must not be used or dropped then.
    healthy: bool,
    arena: Arena,
    /// Outlives `connection`, whose drop in the arena is then never the one
    /// that frees the configuration.
    _client: Arc<Client>,
    /// Ciphertext in `start..stop`. Starts at a record's header.
    input: Vec<u8>,
    start: usize,
    stop: usize,
    /// rustls has ciphertext to send.
    unsent: bool,
    /// Plaintext of the current `write` that rustls has encrypted.
    accepted: usize,
    /// The code of a record that ended the session, for every later call that
    /// needs more input.
    failed: Option<i64>,
}

impl Session {
    fn new(client: Arc<Client>) -> Result<Self, i64> {
        let mut input = Vec::new();
        input.try_reserve_exact(RECORD).map_err(|_| ALLOCATION)?;
        input.resize(RECORD, 0);
        let mut arena = Arena::new(client.arena).ok_or(ALLOCATION)?;
        let connection = within(&mut arena, || {
            let mut connection = ClientConnection::new(client.config.clone(), client.name.clone())
                .map_err(|error| tls::code(&error))?;
            // `write` leaves at most one record of data unsent.
            connection.set_buffer_limit(Some(2 * FRAGMENT));
            Ok::<_, i64>(connection)
        })
        .ok_or(ALLOCATION)??;
        Ok(Session {
            connection: ManuallyDrop::new(connection),
            healthy: true,
            arena,
            _client: client,
            input,
            start: 0,
            stop: 0,
            unsent: true,
            accepted: 0,
            failed: None,
        })
    }

    /// Calls rustls. `job` must not return anything that rustls allocated.
    fn run<R>(&mut self, job: impl FnOnce(&mut ClientConnection) -> R) -> Result<R, Fault> {
        if !self.healthy {
            return Err(Fault::Tls(ALLOCATION));
        }
        self.healthy = false;
        let connection = &mut *self.connection;
        let result = within(&mut self.arena, || job(connection));
        self.healthy = result.is_some();
        result.ok_or(Fault::Tls(ALLOCATION))
    }

    /// Sends what rustls has queued. False if the socket would block first.
    /// The sends run in the arena too: they neither allocate nor wait.
    fn flush(&mut self, fd: i32) -> Result<bool, Fault> {
        if self.unsent {
            let sent = self.run(|connection| {
                while connection.wants_write() {
                    match connection.write_tls(&mut Socket(fd)) {
                        Ok(_) => {}
                        Err(error) if blocked(&error) => return Ok(false),
                        Err(error) => return Err(error),
                    }
                }
                Ok(true)
            })??;
            self.unsent = !sent;
        }
        Ok(!self.unsent)
    }

    /// Reads ciphertext once; 0 at the end of input. The caller has processed
    /// every complete record, so there is room for the rest of the next one.
    fn fill(&mut self, fd: i32) -> io::Result<usize> {
        self.input.copy_within(self.start..self.stop, 0);
        self.stop -= self.start;
        self.start = 0;
        let free = &mut self.input[self.stop..];
        // SAFETY: a writable range and a descriptor this loan keeps open.
        let count =
            unsafe { libc::recv(fd, free.as_mut_ptr().cast(), free.len(), libc::MSG_DONTWAIT) };
        if count < 0 {
            return Err(io::Error::last_os_error());
        }
        self.stop += count as usize;
        Ok(count as usize)
    }

    /// Processes complete records until one yields plaintext or ends the
    /// peer's output, which it reports.
    fn advance(&mut self) -> Result<Rest, Fault> {
        if let Some(code) = self.failed {
            return Err(Fault::Tls(code));
        }
        let result = self.process();
        if let Err(Fault::Tls(code)) = result {
            self.failed = Some(code);
        }
        result
    }

    fn process(&mut self) -> Result<Rest, Fault> {
        while let Some((size, valid)) = record(&self.input[self.start..self.stop]) {
            let end = self.start + size;
            let input = std::mem::take(&mut self.input);
            let mut data = &input[self.start..end];
            let result = self.run(|connection| {
                while !data.is_empty() {
                    // 0 after close_notify, when rustls ignores all input.
                    if connection.read_tls(&mut data).map_err(|_| PROTOCOL)? == 0 {
                        break;
                    }
                    connection
                        .process_new_packets()
                        .map_err(|error| tls::code(&error))?;
                }
                state(connection)
            });
            self.input = input;
            self.start = end;
            // Even a failed call may have queued an alert.
            self.unsent = true;
            let rest = result?.map_err(Fault::Tls)?;
            if !valid {
                return Err(Fault::Tls(PROTOCOL));
            }
            if rest != Rest::Nothing {
                return Ok(rest);
            }
        }
        Ok(Rest::Nothing)
    }

    /// Reads decrypted data: 0 after close_notify, `None` without either.
    fn decrypted(&mut self, target: &mut [u8]) -> Result<Option<usize>, Fault> {
        self.run(|connection| match connection.reader().read(target) {
            Ok(count) => Ok(Some(count)),
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(_) => Err(Fault::Tls(PROTOCOL)),
        })?
    }

    fn try_quiet(&mut self, fd: i32) -> Result<bool, Fault> {
        if self.run(state)?.map_err(Fault::Tls)? != Rest::Nothing {
            return Ok(false);
        }
        let mut total = 0;
        loop {
            if self.advance()? != Rest::Nothing {
                return Ok(false);
            }
            match self.fill(fd) {
                Ok(0) => return Ok(false),
                Ok(count) => total += count,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => return Err(error.into()),
            }
            if total > IDLE_INPUT {
                return Ok(false);
            }
        }
        Ok(self.start == self.stop && self.accepted == 0 && self.flush(fd)?)
    }
}

/// The error of a socket that is not ready. `ErrorKind::WouldBlock.into()` has
/// no code, and the program would not recognise it as a reason to wait.
fn would_block() -> io::Error {
    io::Error::from_raw_os_error(libc::EAGAIN)
}

/// Whether decrypted data or the end of the peer's output is waiting.
fn state(connection: &mut ClientConnection) -> Result<Rest, i64> {
    let state = connection
        .process_new_packets()
        .map_err(|error| tls::code(&error))?;
    Ok(if state.plaintext_bytes_to_read() > 0 {
        Rest::Data
    } else if state.peer_has_closed() {
        Rest::End
    } else {
        Rest::Nothing
    })
}

/// The size of the first record if all of it is there. An impossible header
/// ends the framing: rustls gets everything, to report the error.
fn record(input: &[u8]) -> Option<(usize, bool)> {
    let &[kind, _, _, high, low, ..] = input else {
        return None;
    };
    let size = HEADER + u16::from_be_bytes([high, low]) as usize;
    if !(20..=23).contains(&kind) || size > RECORD {
        return Some((input.len(), false));
    }
    (input.len() >= size).then_some((size, true))
}

impl Secured for Session {
    fn handshake(&mut self, fd: i32) -> Result<i64, Fault> {
        for _ in 0..ATTEMPTS {
            if !self.flush(fd)? {
                return Ok(super::WAIT_WRITE);
            }
            if !self.run(|connection| connection.is_handshaking())? {
                return Ok(super::READY);
            }
            match self.fill(fd) {
                Ok(0) => return Err(Fault::Tls(TRUNCATED)),
                Ok(_) => {
                    self.advance()?;
                }
                Err(error) if blocked(&error) => return Ok(super::WAIT_READ),
                Err(error) => return Err(error.into()),
            }
        }
        // There may be something to send first, and if not the socket is
        // writable at once.
        Ok(super::WAIT_WRITE)
    }

    fn read(&mut self, fd: i32, target: &mut [u8]) -> Result<i64, Fault> {
        let mut fills = 0;
        loop {
            if let Some(mut count) = self.decrypted(target)? {
                // As from a plain socket, one read gets all that came in
                // together, so the borrower can see what follows its last
                // reply. A failure is left for the next call.
                while count > 0
                    && count < target.len()
                    && matches!(self.advance(), Ok(Rest::Data))
                    && let Ok(Some(more)) = self.decrypted(&mut target[count..])
                {
                    count += more;
                }
                return Ok(count as i64);
            }
            if self.advance()? != Rest::Nothing {
                continue;
            }
            let error = if fills == ATTEMPTS {
                would_block()
            } else {
                match self.fill(fd) {
                    Ok(0) => return Err(Fault::Tls(TRUNCATED)),
                    Ok(_) => {
                        fills += 1;
                        // The caller may now wait for the socket, so nothing
                        // that has arrived may stay unread here.
                        continue;
                    }
                    Err(error) => error,
                }
            };
            // A reply to a control record. What the socket does not take now
            // goes out before the next data.
            self.flush(fd)?;
            return Err(error.into());
        }
    }

    fn write(&mut self, fd: i32, source: &[u8]) -> Result<i64, Fault> {
        // After an attempt that would have blocked, the caller repeats it with
        // the same source, of which `accepted` bytes are already encrypted.
        if self.accepted == 0 && !source.is_empty() {
            let part = &source[..source.len().min(FRAGMENT)];
            let written = self.run(|connection| connection.writer().write(part).ok())?;
            self.accepted = match written {
                Some(count) if count > 0 => count,
                _ => return Err(Fault::Tls(PROTOCOL)),
            };
            self.unsent = true;
        }
        if !self.flush(fd)? {
            return Err(Fault::Io(would_block()));
        }
        Ok(std::mem::take(&mut self.accepted).min(source.len()) as i64)
    }

    fn quiet(&mut self, fd: i32) -> bool {
        self.try_quiet(fd).unwrap_or(false)
    }

    fn rest(&mut self) -> Rest {
        let waiting = self
            .run(state)
            .and_then(|state| state.map_err(Fault::Tls))
            .and_then(|rest| match rest {
                // Records that arrived with the last ones the client read.
                Rest::Nothing => self.advance(),
                rest => Ok(rest),
            });
        waiting.unwrap_or(Rest::End)
    }

    fn finish(&mut self, fd: i32) {
        if self
            .run(|connection| connection.send_close_notify())
            .is_ok()
        {
            self.unsent = true;
            drop(self.flush(fd));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.healthy {
            let connection = &mut self.connection;
            // SAFETY: dropped once, here, and not used afterwards. Its
            // allocations are in the arena. An unhealthy connection is left
            // to the arena, and its references to `Client`'s drop.
            within(&mut self.arena, || unsafe {
                ManuallyDrop::drop(connection)
            });
        }
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
