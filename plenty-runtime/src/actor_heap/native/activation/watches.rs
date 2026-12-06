//! An actor's public watches share one lazily opened epoll descriptor. The
//! stage can mute that descriptor while a private socket wait owns the turn.
//! Closing the group drops every registration, including on contained traps.
use super::*;
use crate::text_io::Error;
use std::os::fd::{AsRawFd, FromRawFd};

const GROUP: u64 = 1 << 62;
const PRIVATE: u64 = 1 << 63;
const HEAP_BITS: u32 = 10;
const _: () = assert!(MAX_HEAPS == 1 << HEAP_BITS);

pub(super) fn routing_key(actor: &Activation) -> u64 {
    // The full stage identity uses 32 generation bits and 20 slot bits.
    (actor.key << HEAP_BITS) | actor.heap as u64
}

fn control(actor: &Activation, fd: i32, op: i32, enabled: bool) -> Result<(), Error> {
    let mut event = libc::epoll_event {
        events: if enabled { libc::EPOLLIN as u32 } else { 0 },
        u64: GROUP | routing_key(actor),
    };
    // SAFETY: the actor owns the group, the stage owns its selector, and
    // epoll_ctl copies the initialized event before returning.
    if unsafe { libc::epoll_ctl(actor.selector, op, fd, &mut event) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

/// Only Context.watch/unwatch target the running heap's stage descriptor.
/// Ordinary std.ready selectors keep their own keys and registrations.
pub(crate) fn actor_watch(
    selector: i32,
    owner: &Cell<u64>,
    bits: u8,
    change: impl Fn(i32, u8) -> Result<u128, Error>,
) -> Option<Result<u128, Error>> {
    let heap = current().checked_sub(1)?;
    // SAFETY: only the current heap's owner can access its live activation.
    let actor = unsafe { record(heap as i64).as_mut() }?;
    if actor.selector != selector {
        return None;
    }
    Some((|| {
        if bits != 0 {
            register(actor, |fd| change(fd, bits))?;
        }
        // A spawn hook can borrow the parent's handle. Within one stage the
        // latest watch replaces the previous actor's registration. A handle
        // used by several stages keeps independent registrations in each.
        let stamp = ((selector as u64 + 1) << HEAP_BITS) | heap as u64;
        let old = owner.get();
        let multiple = old != 0 && (old >> HEAP_BITS) != (stamp >> HEAP_BITS);
        if multiple {
            for other in 0..MAX_HEAPS {
                if bits == 0 || other != heap {
                    remove_from(other, selector, &change)?;
                }
            }
            owner.set(u64::MAX);
        } else {
            if old != 0 && (bits == 0 || old != stamp) {
                remove_from((old as usize) & (MAX_HEAPS - 1), selector, &change)?;
            }
            owner.set(if bits == 0 { 0 } else { stamp });
        }
        Ok(0)
    })())
}

fn remove_from(
    heap: usize,
    selector: i32,
    change: &impl Fn(i32, u8) -> Result<u128, Error>,
) -> Result<(), Error> {
    // SAFETY: only the actor owner thread changes the watch groups.
    if let Some(actor) = unsafe { record(heap as i64).as_ref() }
        && actor.selector == selector
        && let Some(group) = &actor.watches
    {
        change(group.as_raw_fd(), 0)?;
    }
    Ok(())
}

fn register(
    actor: &mut Activation,
    change: impl FnOnce(i32) -> Result<u128, Error>,
) -> Result<(), Error> {
    if let Some(group) = &actor.watches {
        change(group.as_raw_fd())?;
        return Ok(());
    }
    // SAFETY: a successful call returns a fresh descriptor.
    let fd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let group = unsafe { OwnedFd::from_raw_fd(fd) };
    change(fd)?;
    control(actor, fd, libc::EPOLL_CTL_ADD, true)?;
    actor.watches = Some(group);
    Ok(())
}

/// Flatten an outer group notification into the stage's bounded event batch.
pub(crate) fn expand_event(
    selector: i32,
    key: u64,
    out: &mut [libc::epoll_event],
) -> Option<Result<usize, Error>> {
    let tag = key & (GROUP | PRIVATE);
    if tag != GROUP && tag != PRIVATE {
        return None;
    }
    let heap = (key & (MAX_HEAPS as u64 - 1)) as i64;
    if !owns(heap as usize) {
        return None;
    }
    // SAFETY: this scheduler owns the live physical slot.
    let actor = unsafe { record(heap).as_mut() }?;
    if actor.selector != selector || (key ^ tag) != routing_key(actor) {
        return None;
    }
    if tag == PRIVATE {
        actor.wait.as_ref()?;
        // Rearm before handing the wake to Plenty. If epoll_ctl fails, the
        // private registration stays readable and a later Stage.run can retry.
        return Some(resume(actor).map(|()| {
            actor.wake_delivered = true;
            out[0] = libc::epoll_event {
                events: libc::EPOLLIN as u32,
                u64: PRIVATE | actor.key,
            };
            1
        }));
    }
    let group = actor.watches.as_ref()?.as_raw_fd();
    Some((|| {
        // SAFETY: the caller provides at least one slot and at most one batch.
        let count = unsafe { libc::epoll_wait(group, out.as_mut_ptr(), out.len() as i32, 0) };
        if count < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if count > 0 && actor.wait.is_some() && !actor.wake_delivered {
            control(actor, group, libc::EPOLL_CTL_MOD, false)?;
            actor.watches_quiet = true;
        }
        Ok(count as usize)
    })())
}

fn resume(actor: &mut Activation) -> Result<(), Error> {
    if actor.watches_quiet {
        let group = actor.watches.as_ref().unwrap();
        control(actor, group.as_raw_fd(), libc::EPOLL_CTL_MOD, true)?;
        actor.watches_quiet = false;
    }
    Ok(())
}
