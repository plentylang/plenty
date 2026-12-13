//! A delivery key names one publication of a physical heap. A pin keeps that
//! slot mapped until the producer commits or rolls back. The producer's
//! journal lives outside actor stacks so a contained trap can also roll back.
use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, DefaultHasher};

/// Keep the synchronized allocator and its journal out of the global
/// allocator's link graph. Only delivery-capable slots install this table.
pub(super) struct SharedAllocator {
    pub(super) allocate: unsafe fn(usize, Layout) -> *mut u8,
    pub(super) release: unsafe fn(usize, *mut u8, Layout),
}

static ALLOCATOR: SharedAllocator = SharedAllocator { allocate, release };

unsafe fn allocate(index: usize, layout: Layout) -> *mut u8 {
    let pointer = {
        let _lock = SLOTS[index].allocator_lock.lock().unwrap();
        unsafe { take_block(index, layout) }
    };
    if !pointer.is_null() && !record(index, pointer, layout) {
        let _lock = SLOTS[index].allocator_lock.lock().unwrap();
        unsafe { give_block(index, pointer, layout) };
        return std::ptr::null_mut();
    }
    pointer
}

unsafe fn release(index: usize, pointer: *mut u8, layout: Layout) {
    forget(index, pointer);
    let _lock = SLOTS[index].allocator_lock.lock().unwrap();
    unsafe { give_block(index, pointer, layout) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Handoff {
    Fresh,
    #[cfg(target_env = "gnu")]
    Constructor,
    #[cfg(target_env = "gnu")]
    Home,
}

pub(super) struct Lifetime {
    wake_fd: i32,
    handoff: Handoff,
    generation: i64,
    pub(super) open: bool,
    pub(super) pins: usize,
    reserved: usize,
}

impl Lifetime {
    pub(super) const fn new() -> Self {
        Self {
            // Read only with a pin, after publish installs the descriptor.
            // Keep the process-wide heap slot table in zero-filled BSS.
            wake_fd: 0,
            handoff: Handoff::Fresh,
            generation: 0,
            open: false,
            pins: 0,
            reserved: 0,
        }
    }
}

struct Transfer {
    index: usize,
    previous: usize,
    // Exit notifications use a child slot, so only ordinary mail takes a credit.
    mailbox_credit: bool,
    pending: bool,
    published: bool,
    // Copy/cleanup never invokes user hooks. All dynamic leaves belong to
    // this transaction; record only live blocks, with their original layout.
    // Only internal block addresses become keys. Fixed hashing also avoids
    // seeding a random hasher under the stage directory lock.
    blocks: HashMap<usize, Layout, BuildHasherDefault<DefaultHasher>>,
}

thread_local! {
    static TRANSFER: RefCell<Option<Transfer>> = const { RefCell::new(None) };
    // Allocator fast path must not borrow TRANSFER recursively while its
    // hash table is allocating on System.
    static COPYING: Cell<bool> = const { Cell::new(false) };
    static TARGET: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn active() -> bool {
    TARGET.with(Cell::get) != 0
}

pub(super) fn copying() -> bool {
    COPYING.with(Cell::get)
}

pub(super) fn targets(index: usize) -> bool {
    TARGET.with(Cell::get) == index + 1
}

pub(super) fn publish(heap: i64) -> i64 {
    let Some(index) = live(heap) else { return -1 };
    let slot = &SLOTS[index];
    let mut life = slot.delivery.lock().unwrap();
    if !slot.shared.load(Ordering::Relaxed).is_null()
        || life.generation == i64::MAX / MAX_HEAPS as i64
    {
        // A restart requires a fresh physical incarnation, even if its old
        // directory entry has already been detached.
        return -1;
    }
    let Ok(fd) = worker::wake_fd() else {
        return -1;
    };
    life.wake_fd = fd;
    life.handoff = Handoff::Fresh;
    life.generation += 1;
    life.open = true;
    slot.shared
        .store(std::ptr::from_ref(&ALLOCATOR).cast_mut(), Ordering::Relaxed);
    life.generation * MAX_HEAPS as i64 + heap
}

#[cfg(target_env = "gnu")]
pub(in crate::actor_heap) fn handoff(key: i64, worker: i64, wake: i64, selector: i64) -> i64 {
    if key < MAX_HEAPS as i64
        || worker <= 0
        || !WORKER.with(Cell::get)
        || !allocator_registration_allowed()
        || active()
    {
        return -1;
    }
    let (Ok(fd), Ok(selector)) = (i32::try_from(wake), i32::try_from(selector)) else {
        return -1;
    };
    let index = (key % MAX_HEAPS as i64) as usize;
    if fd < 0 || selector < -1 || !owns(index) {
        return -1;
    }
    let slot = &SLOTS[index];
    let mut life = slot.delivery.lock().unwrap();
    if !life.open || life.handoff == Handoff::Home || life.generation != key / MAX_HEAPS as i64 {
        return -1;
    }
    // A replacement may first travel to the parent for construction. Its
    // activation stays unbound until the ordinary final home handoff.
    let constructor = selector == -1;
    if (constructor && life.handoff != Handoff::Fresh)
        || !activation::bind_home(index as i64, selector)
    {
        return -1;
    }
    life.handoff = if constructor {
        Handoff::Constructor
    } else {
        Handoff::Home
    };
    life.wake_fd = fd;
    slot.owner.store(worker as usize, Ordering::Release);
    0
}

/// A paused controller may observe an open incarnation owned by another
/// thread. Hold the lifetime lock through the load so reuse cannot switch
/// the observation to a successor in the same physical slot.
pub(super) fn used(key: i64) -> i64 {
    if key < MAX_HEAPS as i64 {
        return -1;
    }
    let slot = &SLOTS[(key % MAX_HEAPS as i64) as usize];
    let life = slot.delivery.lock().unwrap();
    if life.open && life.generation == key / MAX_HEAPS as i64 {
        slot.used.load(Ordering::Relaxed) as i64
    } else {
        -1
    }
}

/// The home holds the stage directory lock from this snapshot through
/// scalar publication. Only another holder of that lock can start a copy
/// or append mail. No payload or heap pointer escapes the critical section.
pub(super) fn reserved(key: i64) -> i64 {
    if key < MAX_HEAPS as i64 {
        return -1;
    }
    let slot = &SLOTS[(key % MAX_HEAPS as i64) as usize];
    let life = slot.delivery.lock().unwrap();
    if life.open && life.generation == key / MAX_HEAPS as i64 {
        life.reserved as i64
    } else {
        -1
    }
}

pub(super) fn begin(key: i64) -> i64 {
    pin(key, true)
}

pub(super) fn pin(key: i64, mailbox_credit: bool) -> i64 {
    if key < MAX_HEAPS as i64 || active() || !routed().is_null() || crate::memory::dropping() {
        return -1;
    }
    let index = (key % MAX_HEAPS as i64) as usize;
    let mut life = SLOTS[index].delivery.lock().unwrap();
    if !life.open || key / MAX_HEAPS as i64 != life.generation {
        return -1;
    }
    let earlier = life.reserved;
    life.reserved += usize::from(mailbox_credit);
    life.pins += 1;
    drop(life);
    let previous = CURRENT.with(Cell::get);
    TRANSFER.with(|slot| {
        slot.replace(Some(Transfer {
            index,
            previous,
            mailbox_credit,
            pending: true,
            published: false,
            blocks: HashMap::default(),
        }))
    });
    TARGET.with(|slot| slot.set(index + 1));
    earlier as i64
}

pub(super) fn route() -> i64 {
    let target = TARGET.with(Cell::get);
    if target == 0 {
        return -1;
    }
    CURRENT.with(|slot| slot.set(target));
    COPYING.with(|copy| copy.set(true));
    0
}

pub(super) fn unreserve(publication: i64) -> i64 {
    TRANSFER.with_borrow_mut(|state| {
        let Some(transfer) = state else { return -1 };
        if !transfer.pending {
            return -1;
        }
        let mut life = SLOTS[transfer.index].delivery.lock().unwrap();
        life.reserved -= usize::from(transfer.mailbox_credit);
        transfer.pending = false;
        transfer.published = publication != 0;
        if publication == 2 {
            worker::signal(life.wake_fd);
        }
        0
    })
}

fn record(index: usize, pointer: *mut u8, layout: Layout) -> bool {
    if !copying() || !targets(index) {
        return true;
    }
    outside(|| {
        TRANSFER.with_borrow_mut(|state| {
            let blocks = &mut state.as_mut().unwrap().blocks;
            if blocks.try_reserve(1).is_err() {
                return false;
            }
            blocks.insert(pointer as usize, layout);
            true
        })
    })
}

fn forget(index: usize, pointer: *mut u8) {
    if targets(index) {
        TRANSFER
            .with_borrow_mut(|state| state.as_mut().unwrap().blocks.remove(&(pointer as usize)));
    }
}

// Restore the producer's route before stage metadata operations. It retains
// its pin so it can still destroy an unpublished value in the old heap.
pub(super) fn restore() -> i64 {
    COPYING.with(|copy| copy.set(false));
    TRANSFER.with_borrow(|state| match state {
        Some(transfer) => {
            CURRENT.with(|slot| slot.set(transfer.previous));
            0
        }
        None => -1,
    })
}

pub(super) fn end() -> i64 {
    let Some(transfer) = TRANSFER.take() else {
        return -1;
    };
    COPYING.with(|copy| copy.set(false));
    TARGET.with(|slot| slot.set(0));
    CURRENT.with(|slot| slot.set(transfer.previous));
    if !transfer.published {
        for (pointer, layout) in transfer.blocks {
            // SAFETY: this pin still owns each unpublished live block. No
            // user destructor or external resource is admitted into a copy.
            unsafe { heap_free(transfer.index, pointer as *mut u8, layout) };
        }
    }
    let mut life = SLOTS[transfer.index].delivery.lock().unwrap();
    life.reserved -= usize::from(transfer.pending && transfer.mailbox_credit);
    life.pins -= 1;
    if !life.open && life.pins == 0 {
        worker::signal(life.wake_fd);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    struct Race {
        key: i64,
        step: Barrier,
    }

    unsafe extern "C" fn interrupted_copy(input: *mut u8) -> *mut u8 {
        // SAFETY: the scoped worker borrows Race until its guard returns.
        let race = unsafe { &*input.cast::<Race>() };
        assert_eq!(begin(race.key), 0);
        route();
        let layout = Layout::from_size_align(64, 16).unwrap();
        let block = unsafe { Router.alloc(layout) };
        assert!(!block.is_null());
        unsafe { block.write_bytes(91, 64) };
        let grown = unsafe { Router.realloc(block, layout, 256) };
        assert!(!grown.is_null());
        race.step.wait(); // The owner now retires this heap and opens another.
        race.step.wait();
        assert_eq!(unsafe { grown.read() }, 91);
        let too_large = Layout::from_size_align(8192, 16).unwrap();
        assert!(unsafe { Router.alloc(too_large) }.is_null());
        recover(TrapKind::Memory);
        unreachable!()
    }

    #[cfg(target_env = "gnu")]
    #[test]
    fn last_construction_pin_wakes_the_new_owner_after_the_constructor_exits() {
        if !in_probe_process() {
            return;
        }
        assert_eq!(prepare(), 0);
        let (offer, offered) = std::sync::mpsc::channel();
        let (assign, assigned) = std::sync::mpsc::channel();
        let (endpoint, registered) = std::sync::mpsc::channel();
        let (deliver, delivered) = std::sync::mpsc::channel();
        let (retire, retiring) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let constructor = scope.spawn(move || {
                WORKER.with(|worker| worker.set(true));
                let heap = create(8192);
                assert!(activation::admit(heap, 128, 64, -1, 0, 64));
                let frame = activation::plenty_actor_frame(heap, 128);
                let node = activation::plenty_actor_resident(heap, 64, 1);
                // SAFETY: this constructor owns both parts of the mapping.
                unsafe {
                    assert_eq!(frame.add(128), node);
                    frame.write_bytes(0xff, 128);
                    assert_eq!(node.read(), 0);
                    node.add(63).write(42);
                }
                let key = publish(heap);
                offer.send(key).unwrap();
                let (home, fd, selector) = assigned.recv().unwrap();
                let local = i64::from(worker::wake_fd().unwrap());
                assert_eq!(handoff(key, token() as i64, local, -1), 0);
                assert_eq!(handoff(key, token() as i64, local, -1), -1);
                assert_eq!(handoff(key + MAX_HEAPS as i64, home, fd, selector), -1);
                assert_eq!(handoff(key, home, fd, selector), 0);
                assert_eq!(discard(heap), -1);
            });
            let home = scope.spawn(move || {
                WORKER.with(|worker| worker.set(true));
                let fd = i64::from(worker::wake_fd().unwrap());
                use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
                // SAFETY: epoll_create1 returns a fresh descriptor on success.
                let ready = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
                assert!(ready >= 0);
                let selector = unsafe { OwnedFd::from_raw_fd(ready) };
                endpoint
                    .send((token() as i64, fd, i64::from(selector.as_raw_fd())))
                    .unwrap();
                let key = delivered.recv().unwrap();
                let heap = key % MAX_HEAPS as i64;
                assert_eq!(
                    handoff(key, token() as i64, fd, i64::from(selector.as_raw_fd())),
                    -1
                );
                let node = activation::plenty_actor_resident(heap, 64, 1);
                // SAFETY: the home acquired this live activation by handoff.
                assert_eq!(unsafe { node.add(63).read() }, 42);
                assert_eq!(worker::retire(heap), PINNED);
                retire.send(()).unwrap();
                assert_eq!(worker::wait(None), 0);
                assert_eq!(worker::reap(), 0);
                assert!(live(heap).is_none());
            });
            let key = offered.recv().unwrap();
            assert_eq!(reserved(key), 0);
            assert_eq!(reserved(key + MAX_HEAPS as i64), -1);
            assert_eq!(begin(key), 0);
            assert_eq!(reserved(key), 1);
            assign.send(registered.recv().unwrap()).unwrap();
            constructor.join().unwrap(); // its eventfd is now closed
            deliver.send(key).unwrap();
            retiring.recv().unwrap();
            assert_eq!(reserved(key), -1);
            end();
            home.join().unwrap();
        });
        assert_eq!(operate(LIVE_COUNT, 0), 0);
    }

    #[test]
    fn retired_copy_rolls_back_after_contained_trap() {
        if !in_probe_process() {
            return;
        }
        let old = create(4096);
        let race = Race {
            key: publish(old),
            step: Barrier::new(2),
        };
        assert!(race.key >= 0);
        assert_eq!(publish(old), -1);
        let observing = Barrier::new(2);
        std::thread::scope(|scope| {
            let observer = scope.spawn(|| {
                WORKER.with(|worker| worker.set(true));
                assert_eq!(operate(DELIVERY_USED, race.key), 0);
                observing.wait();
                while operate(DELIVERY_USED, race.key) >= 0 {
                    std::thread::yield_now();
                }
            });
            observing.wait();
            let sender = scope.spawn(|| {
                WORKER.with(|worker| worker.set(true));
                let source = create(4096);
                assert_eq!(operate(DELIVERY_USED, race.key), 0);
                let status = unsafe {
                    plenty_actor_run(
                        source,
                        std::ptr::from_ref(&race).cast_mut().cast(),
                        interrupted_copy,
                    )
                };
                assert_eq!(status, TrapKind::Memory as i64);
                assert!(!active());
                assert_eq!(current(), 0);
                assert_eq!(discard(source), 0);
            });
            race.step.wait();
            assert_eq!(operate(USED, old), 256);
            assert_eq!(operate(DELIVERY_USED, race.key), 256);
            let owner_layout = Layout::from_size_align(128, 16).unwrap();
            let survivor = unsafe { heap_alloc(old as usize, owner_layout) };
            assert!(!survivor.is_null());
            unsafe { survivor.write(37) };
            assert_eq!(worker::retire(old), PINNED);
            observer.join().unwrap();
            assert_eq!(operate(DELIVERY_USED, race.key), -1);
            assert_eq!(worker::reap(), 1);
            assert!(begin(race.key) < 0);
            let fresh = create(4096);
            assert_ne!(fresh, old);
            let replacement = publish(fresh);
            assert_eq!(begin(replacement), 0);
            race.step.wait();
            sender.join().unwrap();
            assert_eq!(operate(USED, old), 128);
            assert_eq!(unsafe { survivor.read() }, 37);
            assert_eq!(worker::wait(None), 0);
            assert_eq!(worker::reap(), 0);
            assert!(live(old).is_none());
            assert_eq!(worker::retire(fresh), PINNED);
            end();
            assert_eq!(discard(fresh), 0);
            let reused = create(4096);
            assert_eq!(reused, old);
            let reuse_key = publish(reused);
            assert_eq!(operate(DELIVERY_USED, race.key), -1);
            assert_eq!(operate(DELIVERY_USED, reuse_key), 0);
            assert_ne!(reuse_key, race.key);
            assert!(begin(race.key) < 0);
            assert_eq!(begin(reuse_key), 0);
            assert_eq!(worker::retire(reused), PINNED);
            end();
            // The direct discard wins over the reaper. Its pending bit must
            // not survive reuse of the lowest free slot on this same worker.
            assert_eq!(discard(reused), 0);
            let successor = create(4096);
            assert_eq!(successor, reused);
            assert_eq!(worker::reap(), 0);
            assert_eq!(discard(successor), 0);
        });
    }
}
