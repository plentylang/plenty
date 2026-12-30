//! Loss of the connection that an actor serves, reported through a token.
//!
//! The handler's stage sees the hang-up on its own selector and cancels the
//! token there, so a handler that waits elsewhere wakes. No mail is queued and
//! the socket is never read. The watch uses the direct key: the actor's other
//! watches move to its epoll group first, since a selector accepts a
//! descriptor once.
use super::*;
use crate::control::Token;
use crate::files::File;
use crate::text_io::{Error, Kind};

/// The end of the client's sending side counts too.
pub(super) const LOSS: u32 = (libc::EPOLLRDHUP | libc::EPOLLHUP | libc::EPOLLERR) as u32;

pub(super) enum Peer {
    Unset,
    Open {
        file: *const File,
        fd: i32,
        loss: Option<Loss>,
    },
    /// Closed by this side. A token that was given out stays until `forget`.
    Closed {
        token: Option<TokenRef>,
    },
}

pub(super) struct Loss {
    token: TokenRef,
    /// Whether the selector still has the socket.
    watched: bool,
}

/// A counted reference. Nothing releases it when the heap is abandoned: the
/// heap's descriptor registry then closes the token's wake descriptor.
pub(super) struct TokenRef(*mut Token);

impl TokenRef {
    fn create() -> Result<Self, Error> {
        Ok(Self(crate::control::create()?))
    }

    fn share(&self) -> u128 {
        // SAFETY: this counted reference keeps the token alive.
        unsafe { crate::memory::plenty_retain(self.0.cast()) };
        self.0 as u128
    }

    fn cancel(&self) {
        // SAFETY: as above. The token synchronizes itself.
        unsafe { (*self.0).cancel() }
    }

    fn release(self) {
        // SAFETY: the running actor owns the heap and gives up its one count.
        unsafe { crate::memory::plenty_release(self.0.cast()) }
    }
}

impl Peer {
    pub(super) fn is_watched(&self) -> bool {
        matches!(self, Self::Open { loss: Some(loss), .. } if loss.watched)
    }
}

fn unwatch(selector: i32, fd: i32, loss: &mut Loss) {
    if std::mem::take(&mut loss.watched) {
        let _ = watches::direct_control(selector, fd, libc::EPOLL_CTL_DEL, 0, 0);
    }
}

fn running_actor() -> Result<&'static mut Activation, Error> {
    let heap = current().checked_sub(1).ok_or(Kind::Unsupported)?;
    // SAFETY: only the current heap's owner can access its live activation,
    // and each caller uses the reference within one operation.
    unsafe { record(heap as i64).as_mut() }.ok_or_else(|| Kind::Unsupported.into())
}

/// Names the socket whose loss the running actor may ask about.
pub(crate) fn set_peer(file: &File, fd: i32) -> Result<u128, Error> {
    let actor = running_actor()?;
    if !matches!(actor.peer, Peer::Unset)
        || super::super::owner(std::ptr::from_ref(file).cast()) != Some(actor.heap as usize)
    {
        return Err(Kind::Unsupported.into());
    }
    actor.peer = Peer::Open {
        file,
        fd,
        loss: None,
    };
    Ok(0)
}

/// A token that the loss of the peer cancels, the same one until `forget`.
pub(crate) fn peer_token() -> Result<u128, Error> {
    let actor = running_actor()?;
    match &mut actor.peer {
        Peer::Unset => return Err(Kind::Unsupported.into()),
        Peer::Closed { token: Some(token) } => return Ok(token.share()),
        Peer::Closed { token } => {
            let lost = TokenRef::create()?;
            lost.cancel();
            return Ok(token.insert(lost).share());
        }
        Peer::Open {
            loss: Some(loss), ..
        } => return Ok(loss.token.share()),
        Peer::Open { .. } => {}
    }
    let token = TokenRef::create()?;
    if let Err(error) = watch(actor) {
        token.release();
        return Err(error);
    }
    let Peer::Open { loss, .. } = &mut actor.peer else {
        unreachable!()
    };
    let loss = loss.insert(Loss {
        token,
        watched: true,
    });
    Ok(loss.token.share())
}

fn watch(actor: &mut Activation) -> Result<(), Error> {
    watches::group_direct(actor)?;
    let Peer::Open { fd, .. } = actor.peer else {
        unreachable!()
    };
    let mut event = libc::epoll_event {
        events: LOSS,
        u64: watches::DIRECT | watches::routing_key(actor),
    };
    // SAFETY: the actor's file is open, the stage owns its selector, and
    // epoll_ctl copies the initialized event before returning.
    if unsafe { libc::epoll_ctl(actor.selector, libc::EPOLL_CTL_ADD, fd, &mut event) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

/// Ends the watch. The next `peer_token` gives a new token.
pub(crate) fn forget_peer() -> Result<u128, Error> {
    let actor = running_actor()?;
    let selector = actor.selector;
    let token = match &mut actor.peer {
        Peer::Unset => None,
        Peer::Closed { token } => token.take(),
        Peer::Open { fd, loss, .. } => loss.take().map(|mut loss| {
            unwatch(selector, *fd, &mut loss);
            loss.token
        }),
    };
    if let Some(token) = token {
        token.release();
    }
    Ok(0)
}

/// The stage selector reported a hang-up. The condition is permanent, so the
/// watch would otherwise stay ready.
pub(super) fn lost(actor: &mut Activation) {
    if let Peer::Open {
        fd,
        loss: Some(loss),
        ..
    } = &mut actor.peer
    {
        unwatch(actor.selector, *fd, loss);
        loss.token.cancel();
    }
}

/// Runs before `file` closes, so its number cannot be reused while watched.
/// The heap may be being abandoned: the token is not touched.
pub(super) fn closing(actor: &mut Activation, closing: *const File) {
    if !matches!(&actor.peer, Peer::Open { file, .. } if std::ptr::eq(*file, closing)) {
        return;
    }
    retire(actor);
    if let Peer::Open { loss, .. } = std::mem::replace(&mut actor.peer, Peer::Unset) {
        actor.peer = Peer::Closed {
            token: loss.map(|loss| loss.token),
        };
    }
}

pub(super) fn retire(actor: &mut Activation) {
    if let Peer::Open {
        fd,
        loss: Some(loss),
        ..
    } = &mut actor.peer
    {
        unwatch(actor.selector, *fd, loss);
    }
}
