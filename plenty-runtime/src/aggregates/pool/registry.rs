//! The records behind `std.net.pool`: places, idle connections and waiters.
//!
//! Everything here is allocated outside actor heaps, because a record outlives
//! the handler that causes it. A pool's mutex covers bookkeeping only. No code
//! holds it while allocating, making a system call or running Plenty code, so
//! a trap cannot leave it locked and no stage waits for another's I/O. Methods
//! of `State` therefore return the sockets and buffers they remove, and their
//! callers drop them after the lock is released.
use super::session::Fault;
use crate::memory::AllocError;
use std::collections::VecDeque;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MAX_POOLS: usize = 256;

/// What a session received and its borrower has not read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Rest {
    Nothing,
    /// Decrypted data, whether or not the peer closed the connection after it.
    Data,
    /// No data, and none can follow: the peer closed the connection, or the
    /// session failed.
    End,
}

/// The TLS session of one connection. Only the borrower uses it, or whoever
/// removed it from the pool. Transfers make one attempt, as for a socket.
pub(super) trait Secured: Send {
    /// One step: `READY`, `WAIT_READ` or `WAIT_WRITE`.
    fn handshake(&mut self, fd: RawFd) -> Result<i64, Fault>;
    fn read(&mut self, fd: RawFd, target: &mut [u8]) -> Result<i64, Fault>;
    fn write(&mut self, fd: RawFd, source: &[u8]) -> Result<i64, Fault>;
    /// Whether an idle connection received nothing but control records, which
    /// this processes.
    fn quiet(&mut self, fd: RawFd) -> bool;
    /// What is left of the input that has already been taken from the socket.
    fn rest(&mut self) -> Rest;
    /// Tries once to tell the peer that the connection ends.
    fn finish(&mut self, fd: RawFd);
}

/// Starts the TLS sessions of a pool.
pub(super) trait Security: Send + Sync {
    fn start(self: Arc<Self>) -> Result<Box<dyn Secured>, i64>;
}

/// Owns a session. The borrower keeps a copy of the pointer, which a `Box`
/// would not allow.
struct Owned(NonNull<dyn Secured>);

// SAFETY: a `Secured` is `Send`, and this is its only owner.
unsafe impl Send for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: made from a box by `secure`. The borrower has let go.
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
    }
}

struct Slot {
    /// Counts the pools this slot has held, so an old handle finds nothing.
    generation: u32,
    state: Option<Box<State>>,
}

static POOLS: [Mutex<Slot>; MAX_POOLS] = [const {
    Mutex::new(Slot {
        generation: 1,
        state: None,
    })
}; MAX_POOLS];
/// Slots at or above this index have never been used.
static USED: AtomicUsize = AtomicUsize::new(0);
/// Heaps that have borrowed from or opened a pool since they were created.
static BORROWERS: [AtomicBool; crate::actor_heap::MAX_HEAPS + 1] =
    [const { AtomicBool::new(false) }; crate::actor_heap::MAX_HEAPS + 1];

pub(super) struct Limits {
    pub connections: usize,
    pub side: usize,
    pub waiters: usize,
    pub state: usize,
    pub idle: Duration,
}

/// Room for one connection. It is lent while `ticket` is nonzero.
struct Place {
    ticket: u64,
    /// The borrower's actor heap, or 0 for a thread.
    borrower: usize,
    /// Only the borrower's thread closes a lent socket. `close` may shut it
    /// down through a clone, which keeps the descriptor number from being
    /// reused under the borrower.
    socket: Option<Arc<OwnedFd>>,
    /// Present once the connection uses TLS.
    session: Option<Owned>,
    /// What the client stored when it released the connection.
    saved: Vec<u8>,
    released: Instant,
}

impl Place {
    fn close(&mut self) -> After {
        After {
            socket: self.socket.take(),
            session: self.session.take(),
            saved: std::mem::take(&mut self.saved),
            ..After::default()
        }
    }

    fn link(&self) -> Option<Link> {
        self.socket.as_ref().map(|socket| Link {
            fd: socket.as_raw_fd(),
            session: self.session.as_ref().map(|session| session.0),
        })
    }
}

enum Outcome {
    Waiting,
    Granted(usize),
    Closed { told: bool },
}

/// A waiter stays queued until its borrower removes it, so its descriptor
/// stays open for as long as the borrower may be waiting on it.
struct Waiter {
    ticket: u64,
    borrower: usize,
    event: Arc<OwnedFd>,
    outcome: Outcome,
}

pub(super) struct State {
    pub host: Vec<u8>,
    pub setup: Vec<u8>,
    pub port: u16,
    /// Set by `create` before anyone can borrow.
    pub security: Option<Arc<dyn Security>>,
    limits: Limits,
    /// `limits.connections` ordinary places, then the side ones.
    places: Vec<Place>,
    free: Vec<usize>,
    free_side: Vec<usize>,
    /// Oldest first. Nobody waits while a place is idle or free.
    idle: VecDeque<usize>,
    waiters: VecDeque<Waiter>,
    lent: usize,
    last_ticket: u64,
    pub opened: u64,
    /// The heap of the `Pool` value, or 0 for a thread.
    owner: usize,
    owned: bool,
    closing: bool,
    /// Readable once a closing pool has nothing outstanding.
    drained: Arc<OwnedFd>,
}

/// What a bookkeeping step removed or must announce, for use after unlocking.
#[derive(Default)]
pub(super) struct After {
    socket: Option<Arc<OwnedFd>>,
    session: Option<Owned>,
    saved: Vec<u8>,
    event: Option<Arc<OwnedFd>>,
    /// The event of a waiter that has left.
    unused: Option<Arc<OwnedFd>>,
}

impl After {
    /// Closes and frees what was removed, and wakes a waiter that was served.
    pub(super) fn settle(self) {
        if let Some(event) = &self.event {
            signal(event);
        }
        if let (Some(session), Some(socket)) = (&self.session, &self.socket) {
            // SAFETY: the loan has ended, so this is the only user.
            unsafe { (*session.0.as_ptr()).finish(socket.as_raw_fd()) };
        }
        drop((self.session, self.socket, self.saved, self.unused));
    }
}

/// What the borrower uses of a lent connection. Both parts live as long as the
/// loan.
#[derive(Clone, Copy)]
pub(super) struct Link {
    pub fd: RawFd,
    pub session: Option<NonNull<dyn Secured>>,
}

pub(super) enum Attempt {
    /// A place, with its connection if it has one.
    Place(usize, Option<Link>),
    /// Queued: wait for this descriptor.
    Wait(RawFd),
    NeedsEvent,
    QueueFull,
    Closed,
}

impl State {
    fn outstanding(&self) -> usize {
        self.lent + self.waiters.len()
    }

    fn ticket(&mut self, ticket: &mut u64) -> u64 {
        if *ticket == 0 {
            self.last_ticket += 1;
            *ticket = self.last_ticket;
        }
        *ticket
    }

    fn lend(&mut self, index: usize, ticket: u64, borrower: usize) -> Attempt {
        let place = &mut self.places[index];
        place.ticket = ticket;
        place.borrower = borrower;
        self.lent += 1;
        Attempt::Place(index, place.link())
    }

    /// Whether `ticket` holds this place. False once it was returned.
    fn holds(&self, index: usize, ticket: u64) -> bool {
        ticket != 0 && self.places.get(index).is_some_and(|p| p.ticket == ticket)
    }

    pub(super) fn acquire(
        &mut self,
        ticket: &mut u64,
        borrower: usize,
        side: bool,
        event: &mut Option<Arc<OwnedFd>>,
        after: &mut After,
    ) -> Attempt {
        if let Some(at) = self.position(*ticket) {
            match self.waiters[at].outcome {
                Outcome::Waiting => return Attempt::Wait(self.waiters[at].event.as_raw_fd()),
                Outcome::Granted(index) if !self.closing => {
                    after.unused = self.waiters.remove(at).map(|waiter| waiter.event);
                    return Attempt::Place(index, self.places[index].link());
                }
                _ => {
                    *after = self.leave(*ticket);
                    return Attempt::Closed;
                }
            }
        }
        if self.closing {
            return Attempt::Closed;
        }
        if side {
            let Some(index) = self.free_side.pop() else {
                return Attempt::QueueFull;
            };
            let ticket = self.ticket(ticket);
            return self.lend(index, ticket, borrower);
        }
        // The most recently used connection goes first, so that a pool which
        // is larger than its load lets the others expire.
        if let Some(index) = self.idle.pop_back().or_else(|| self.free.pop()) {
            let ticket = self.ticket(ticket);
            return self.lend(index, ticket, borrower);
        }
        let waiting = |waiter: &&Waiter| matches!(waiter.outcome, Outcome::Waiting);
        if self.waiters.iter().filter(waiting).count() >= self.limits.waiters {
            return Attempt::QueueFull;
        }
        let Some(event) = event.take() else {
            return Attempt::NeedsEvent;
        };
        let fd = event.as_raw_fd();
        let ticket = self.ticket(ticket);
        // Within the reserved capacity: at most `waiters` entries wait and
        // each granted one has a connection place.
        self.waiters.push_back(Waiter {
            ticket,
            borrower,
            event,
            outcome: Outcome::Waiting,
        });
        Attempt::Wait(fd)
    }

    fn position(&self, ticket: u64) -> Option<usize> {
        self.waiters.iter().position(|w| w.ticket == ticket)
    }

    /// Ends a loan. `keep` leaves the connection open for the next borrower.
    fn give_back(&mut self, index: usize, keep: bool) -> After {
        let side = index >= self.limits.connections;
        let place = &mut self.places[index];
        place.ticket = 0;
        self.lent -= 1;
        let mut after = if !keep || side || self.closing {
            place.close()
        } else {
            After::default()
        };
        if side {
            self.free_side.push(index);
            return after;
        }
        // Straight to the longest waiter, so no later caller overtakes it.
        let next = self
            .waiters
            .iter_mut()
            .find(|waiter| matches!(waiter.outcome, Outcome::Waiting));
        if let Some(waiter) = next {
            waiter.outcome = Outcome::Granted(index);
            after.event = Some(waiter.event.clone());
            let (ticket, borrower) = (waiter.ticket, waiter.borrower);
            self.lend(index, ticket, borrower);
        } else if self.places[index].socket.is_some() {
            self.idle.push_back(index);
        } else {
            self.free.push(index);
        }
        after
    }

    /// Ends the loan `ticket` has on `index`, closing its connection.
    pub(super) fn abandon(&mut self, index: usize, ticket: u64) -> After {
        if self.holds(index, ticket) {
            self.give_back(index, false)
        } else {
            After::default()
        }
    }

    /// Removes a waiter. A place it was granted but never used goes on.
    pub(super) fn leave(&mut self, ticket: u64) -> After {
        let Some(waiter) = self.position(ticket).and_then(|at| self.waiters.remove(at)) else {
            return After::default();
        };
        let mut after = match waiter.outcome {
            Outcome::Granted(index) => self.give_back(index, true),
            _ => After::default(),
        };
        after.unused = Some(waiter.event);
        after
    }

    /// Closes a lent connection that failed its idle check and moves the loan
    /// to another idle one if there is any.
    pub(super) fn replace(&mut self, index: usize) -> (After, usize, Option<Link>) {
        let place = &mut self.places[index];
        let after = place.close();
        let Some(other) = self.idle.pop_back() else {
            return (after, index, None);
        };
        let (ticket, borrower) = (place.ticket, place.borrower);
        place.ticket = 0;
        self.lent -= 1;
        self.free.push(index);
        self.lend(other, ticket, borrower);
        (after, other, self.places[other].link())
    }

    /// Stores a new connection in a lent place, or returns it if the pool is
    /// closing.
    pub(super) fn install(
        &mut self,
        index: usize,
        ticket: u64,
        socket: Arc<OwnedFd>,
    ) -> Result<Option<Arc<OwnedFd>>, Arc<OwnedFd>> {
        if self.closing || !self.holds(index, ticket) {
            return Err(socket);
        }
        Ok(self.places[index].socket.replace(socket))
    }

    /// Adds TLS to a lent connection. Returns the session if the loan is over.
    pub(super) fn secure(
        &mut self,
        index: usize,
        ticket: u64,
        session: Box<dyn Secured>,
    ) -> Result<NonNull<dyn Secured>, Box<dyn Secured>> {
        if !self.holds(index, ticket) {
            return Err(session);
        }
        let session = Box::into_non_null(session);
        self.places[index].session = Some(Owned(session));
        Ok(session)
    }

    /// Returns a connection for reuse with the client's `saved` bytes.
    pub(super) fn release(
        &mut self,
        index: usize,
        ticket: u64,
        saved: Vec<u8>,
    ) -> (After, Vec<u8>) {
        if !self.holds(index, ticket) {
            return (After::default(), saved);
        }
        let place = &mut self.places[index];
        let old = std::mem::replace(&mut place.saved, saved);
        place.released = Instant::now();
        (self.give_back(index, true), old)
    }

    pub(super) fn saved(&self, index: usize, ticket: u64) -> Option<&[u8]> {
        self.holds(index, ticket)
            .then(|| self.places[index].saved.as_slice())
    }

    pub(super) fn max_state(&self) -> usize {
        self.limits.state
    }

    pub(super) fn closing(&self) -> bool {
        self.closing
    }

    fn expire(&mut self, now: Instant) -> Option<After> {
        let &index = self.idle.front()?;
        let place = &mut self.places[index];
        if now.saturating_duration_since(place.released) < self.limits.idle {
            return None;
        }
        let after = place.close();
        self.idle.pop_front();
        self.free.push(index);
        Some(after)
    }

    fn drop_idle(&mut self) -> Option<After> {
        let index = self.idle.pop_front()?;
        self.free.push(index);
        Some(self.places[index].close())
    }

    pub(super) fn number(&self, which: u8) -> i64 {
        let side = self.limits.side - self.free_side.len();
        let waiting = |waiter: &&Waiter| matches!(waiter.outcome, Outcome::Waiting);
        match which {
            0 => self.port as i64,
            1 => self.host.len() as i64,
            2 => self.setup.len() as i64,
            3 => (self.lent - side) as i64,
            4 => self.idle.len() as i64,
            5 => self.waiters.iter().filter(waiting).count() as i64,
            6 => side as i64,
            7 => self.opened as i64,
            _ => crate::fail("invalid pool number"),
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        for byte in &mut self.setup {
            // SAFETY: an exclusive reference; volatile, so that the compiler
            // cannot remove the write before the buffer is freed.
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }
}

fn lock(index: usize) -> MutexGuard<'static, Slot> {
    // A panic aborts the process, so the lock is never poisoned.
    POOLS[index]
        .lock()
        .unwrap_or_else(|_| crate::fail("std.net.pool lock poisoned"))
}

/// Runs `step` on a pool under its lock, then frees the pool if it has closed
/// and nobody refers to it. `None` if the id is stale.
pub(super) fn with<R>(id: u64, step: impl FnOnce(&mut State) -> R) -> Option<R> {
    let index = (id as u32) as usize;
    if index >= MAX_POOLS {
        return None;
    }
    let mut slot = lock(index);
    if slot.generation != (id >> 32) as u32 {
        return None;
    }
    let state = slot.state.as_mut()?;
    let result = step(state);
    let done = state.closing && state.outstanding() == 0;
    let owned = state.owned;
    let drained = (done && owned).then(|| state.drained.clone());
    let dead = if done && !owned {
        // 31 bits, so that an id is a nonnegative i64.
        slot.generation = ((slot.generation + 1) & 0x7fff_ffff).max(1);
        slot.state.take()
    } else {
        None
    };
    drop(slot);
    drop(dead);
    if let Some(event) = drained {
        signal(&event);
    }
    Some(result)
}

fn copied(source: &[u8]) -> Result<Vec<u8>, AllocError> {
    let mut out = reserved(source.len())?;
    out.extend_from_slice(source);
    Ok(out)
}

fn reserved<T>(count: usize) -> Result<Vec<T>, AllocError> {
    let mut out = Vec::new();
    out.try_reserve_exact(count)
        .map_err(|_| AllocError::OutOfMemory)?;
    Ok(out)
}

/// `source` in memory that belongs to the process.
pub(super) fn outside_copy(source: &[u8]) -> Result<Vec<u8>, AllocError> {
    crate::actor_heap::outside(|| copied(source))
}

fn error() -> crate::text_io::Error {
    std::io::Error::last_os_error().into()
}

/// A nonblocking eventfd owned by the process.
pub(super) fn event() -> Result<Arc<OwnedFd>, crate::text_io::Error> {
    // SAFETY: integer arguments.
    let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
    if fd < 0 {
        return Err(error());
    }
    // SAFETY: nothing else owns the descriptor eventfd returned.
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    Ok(crate::actor_heap::outside(|| Arc::new(owned)))
}

fn signal(event: &OwnedFd) {
    let one = 1u64.to_ne_bytes();
    // SAFETY: an eight-byte write to a live descriptor. It never blocks: a
    // full counter fails with EAGAIN and is already readable.
    unsafe { libc::write(event.as_raw_fd(), one.as_ptr().cast(), 8) };
}

pub(super) fn borrower() -> usize {
    let heap = crate::actor_heap::current_heap();
    if heap != 0 {
        BORROWERS[heap].store(true, Ordering::Relaxed);
    }
    heap
}

/// Registers a pool: its id and the descriptor `close` waits for.
pub(super) fn open(
    host: &[u8],
    setup: &[u8],
    port: u16,
    limits: Limits,
) -> Result<Option<(u64, RawFd)>, crate::text_io::Error> {
    let drained = event()?;
    let fd = drained.as_raw_fd();
    let owner = borrower();
    let state = crate::actor_heap::outside(|| -> Result<Box<State>, AllocError> {
        let total = limits.connections + limits.side;
        let queue = limits.waiters + limits.connections;
        let mut places = reserved(total)?;
        let released = Instant::now();
        places.extend((0..total).map(|_| Place {
            ticket: 0,
            borrower: 0,
            socket: None,
            session: None,
            saved: Vec::new(),
            released,
        }));
        let mut free = reserved(limits.connections)?;
        free.extend((0..limits.connections).rev());
        let mut free_side = reserved(limits.side)?;
        free_side.extend((limits.connections..total).rev());
        Ok(Box::new(State {
            host: copied(host)?,
            setup: copied(setup)?,
            port,
            security: None,
            places,
            free,
            free_side,
            idle: VecDeque::from(reserved(limits.connections)?),
            waiters: VecDeque::from(reserved(queue)?),
            limits,
            lent: 0,
            last_ticket: 0,
            opened: 0,
            owner,
            owned: true,
            closing: false,
            drained,
        }))
    })?;
    let mut state = Some(state);
    for index in 0..MAX_POOLS {
        let mut slot = lock(index);
        if slot.state.is_none() {
            slot.state = state.take();
            USED.fetch_max(index + 1, Ordering::Release);
            return Ok(Some((u64::from(slot.generation) << 32 | index as u64, fd)));
        }
    }
    Ok(None)
}

/// Closes connections that have been idle too long.
pub(super) fn expire(id: u64) {
    let now = Instant::now();
    while let Some(after) = with(id, |state| state.expire(now)).flatten() {
        after.settle();
    }
}

/// Rejects new work, wakes waiters, closes idle connections and shuts down
/// lent ones. `disown` also gives up the pool itself, which the last borrower
/// then frees.
pub(super) fn close(id: u64, disown: bool) {
    let Some(places) = with(id, |state| {
        state.closing = true;
        for waiter in &mut state.waiters {
            if matches!(waiter.outcome, Outcome::Waiting) {
                waiter.outcome = Outcome::Closed { told: false };
            }
        }
        state.places.len()
    }) else {
        return;
    };
    // The owner's reference keeps the pool registered until the last step.
    while let Some(event) = with(id, |state| {
        state.waiters.iter_mut().find_map(|w| match &mut w.outcome {
            Outcome::Closed { told } if !*told => {
                *told = true;
                Some(w.event.clone())
            }
            _ => None,
        })
    })
    .flatten()
    {
        signal(&event);
    }
    while let Some(after) = with(id, State::drop_idle).flatten() {
        after.settle();
    }
    for index in 0..places {
        let socket = with(id, |state| {
            let place = &state.places[index];
            (place.ticket != 0).then(|| place.socket.clone()).flatten()
        });
        if let Some(Some(socket)) = socket {
            // SAFETY: the clone keeps the descriptor open for this call. An
            // unconnected socket fails harmlessly.
            unsafe { libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR) };
        }
    }
    if disown {
        with(id, |state| state.owned = false);
    }
}

/// Whether a closing pool has nothing outstanding; if so, frees it.
pub(super) fn finish(id: u64) -> bool {
    with(id, |state| {
        let done = state.closing && state.outstanding() == 0;
        if done {
            state.owned = false;
        }
        done
    })
    .unwrap_or(true)
}

/// Takes back everything an ended actor held. Its destructors did not run.
/// Its waits must already be cancelled, since this closes their descriptors.
pub(crate) fn reclaim(heap: usize) {
    if !BORROWERS[heap].swap(false, Ordering::Relaxed) {
        return;
    }
    for index in 0..USED.load(Ordering::Acquire) {
        let Some(id) = ({
            let slot = lock(index);
            slot.state
                .is_some()
                .then(|| u64::from(slot.generation) << 32 | index as u64)
        }) else {
            continue;
        };
        while let Some(after) = with(id, |state| {
            if let Some(waiter) = state.waiters.iter().find(|w| w.borrower == heap) {
                let ticket = waiter.ticket;
                return Some(state.leave(ticket));
            }
            let held = |place: &Place| place.ticket != 0 && place.borrower == heap;
            let index = state.places.iter().position(held)?;
            Some(state.give_back(index, false))
        })
        .flatten()
        {
            after.settle();
        }
        if with(id, |state| state.owned && state.owner == heap) == Some(true) {
            close(id, true);
        }
    }
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
