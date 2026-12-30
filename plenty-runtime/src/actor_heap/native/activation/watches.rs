//! A home-owned file can report readiness directly on its worker selector.
//! Other public watches share an epoll group. Before parking on private I/O,
//! the actor groups its direct watch so both public paths can be muted together.
//! A peer-loss watch (`peer.rs`) takes over the direct key while it exists.
use super::*;
use crate::text_io::Error;
use std::os::fd::{AsRawFd, FromRawFd};

const GROUP: u64 = 1 << 62;
const PRIVATE: u64 = 1 << 63;
pub(super) const DIRECT: u64 = GROUP | PRIVATE;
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

/// A socket owned by this heap can report its own flags on the worker
/// selector. File cleanup removes the registration before descriptor reuse.
pub(super) struct DirectWatch {
    file: *const crate::files::File,
    fd: i32,
    key: u64,
    bits: u8,
}

pub(super) fn direct_control(
    selector: i32,
    fd: i32,
    op: i32,
    key: u64,
    bits: u8,
) -> Result<(), Error> {
    let events = (if bits & 1 != 0 { libc::EPOLLIN } else { 0 })
        | (if bits & 2 != 0 { libc::EPOLLOUT } else { 0 });
    let mut event = libc::epoll_event {
        events: events as u32,
        u64: key,
    };
    if unsafe { libc::epoll_ctl(selector, op, fd, &mut event) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

pub(in crate::actor_heap::native) fn closing_file(heap: usize, file: *const crate::files::File) {
    // Only the owning worker installs direct watches on its own files.
    let Some(actor) = (unsafe { record(heap as i64).as_mut() }) else {
        return;
    };
    peer::closing(actor, file);
    if actor
        .direct_watch
        .as_ref()
        .is_some_and(|watch| watch.file == file)
    {
        let watch = actor.direct_watch.take().unwrap();
        let _ = direct_control(actor.selector, watch.fd, libc::EPOLL_CTL_DEL, 0, 0);
    }
}

pub(super) fn group_direct(actor: &mut Activation) -> Result<(), Error> {
    if let Some(watch) = &actor.direct_watch {
        let (fd, key, bits) = (watch.fd, watch.key, watch.bits);
        register(actor, |group| {
            direct_control(group, fd, libc::EPOLL_CTL_ADD, key, bits).map(|()| 0)
        })?;
        if let Err(error) = direct_control(actor.selector, fd, libc::EPOLL_CTL_DEL, 0, 0) {
            let group = actor.watches.as_ref().unwrap();
            let _ = direct_control(group.as_raw_fd(), fd, libc::EPOLL_CTL_DEL, 0, 0);
            return Err(error);
        }
        actor.direct_watch = None;
    }
    Ok(())
}

/// Only Context.watch/unwatch target the running heap's stage descriptor.
/// Ordinary std.ready selectors keep their own keys and registrations.
pub(crate) fn actor_watch(
    selector: i32,
    file: &crate::files::File,
    direct: Option<(i32, u64)>,
    bits: u8,
    change: impl Fn(i32, u8) -> Result<u128, Error>,
) -> Option<Result<u128, Error>> {
    let heap = current().checked_sub(1)?;
    // SAFETY: only the current heap's owner can access its live activation.
    let actor = unsafe { record(heap as i64).as_mut() }?;
    if actor.selector != selector {
        return None;
    }
    let owner = &file.actor_watch_owner;
    Some((|| {
        if bits != 0
            && bits <= 3
            && let Some((fd, key)) = direct
        {
            if let Some(watch) = &actor.direct_watch
                && std::ptr::eq(watch.file, file)
            {
                direct_control(
                    selector,
                    fd,
                    libc::EPOLL_CTL_MOD,
                    DIRECT | routing_key(actor),
                    bits,
                )?;
                actor.direct_watch = Some(DirectWatch {
                    file,
                    fd,
                    key,
                    bits,
                });
                return Ok(0);
            }
            if owner.get() == 0
                && actor.direct_watch.is_none()
                && actor.watches.is_none()
                && actor.wait.is_none()
                && !actor.peer.is_watched()
                && super::super::owner(std::ptr::from_ref(file).cast()) == Some(heap)
                && direct_control(
                    selector,
                    fd,
                    libc::EPOLL_CTL_ADD,
                    DIRECT | routing_key(actor),
                    bits,
                )
                .is_ok()
            {
                actor.direct_watch = Some(DirectWatch {
                    file,
                    fd,
                    key,
                    bits,
                });
                owner.set(((selector as u64 + 1) << HEAP_BITS) | heap as u64);
                return Ok(0);
            }
        }
        // An ordinary selector call may replace this same private watch.
        if bits != 0
            && actor
                .direct_watch
                .as_ref()
                .is_some_and(|w| std::ptr::eq(w.file, file))
        {
            group_direct(actor)?;
        }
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
                    remove_from(other, selector, file, &change)?;
                }
            }
            owner.set(u64::MAX);
        } else {
            if old != 0 && (bits == 0 || old != stamp) {
                remove_from((old as usize) & (MAX_HEAPS - 1), selector, file, &change)?;
            }
            owner.set(if bits == 0 { 0 } else { stamp });
        }
        Ok(0)
    })())
}

fn remove_from(
    heap: usize,
    selector: i32,
    file: &crate::files::File,
    change: &impl Fn(i32, u8) -> Result<u128, Error>,
) -> Result<(), Error> {
    // SAFETY: only the actor owner thread changes the watch groups.
    if let Some(actor) = unsafe { record(heap as i64).as_mut() }
        && actor.selector == selector
    {
        if let Some(watch) = &actor.direct_watch
            && std::ptr::eq(watch.file, file)
        {
            direct_control(selector, watch.fd, libc::EPOLL_CTL_DEL, 0, 0)?;
            actor.direct_watch = None;
        }
        if let Some(group) = &actor.watches {
            change(group.as_raw_fd(), 0)?;
        }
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
    event: &libc::epoll_event,
    out: &mut [libc::epoll_event],
) -> Option<Result<usize, Error>> {
    let key = event.u64;
    let tag = key & (GROUP | PRIVATE);
    if tag != GROUP && tag != PRIVATE && tag != DIRECT {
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
    if tag == DIRECT {
        if actor.peer.is_watched() {
            // An earlier direct watch used this key for other readiness.
            if event.events & peer::LOSS != 0 {
                peer::lost(actor);
            }
            return Some(Ok(0));
        }
        let watch = actor.direct_watch.as_ref()?;
        out[0] = libc::epoll_event {
            events: event.events,
            u64: watch.key,
        };
        return Some(Ok(1));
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
