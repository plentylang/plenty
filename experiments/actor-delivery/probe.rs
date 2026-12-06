//! Two-thread model of a single actor address, a one-entry mailbox and a
//! two-leaf copy. Only harness payloads use the host allocator. The counter
//! models destination charges, not the native actor heap's placement policy.
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

type Message = [Box<[u8]>; 2];
const LEAF_BYTES: usize = 32;

fn message(byte: u8) -> Message {
    [
        vec![byte; LEAF_BYTES].into(),
        vec![byte + 1; LEAF_BYTES].into(),
    ]
}

#[derive(Default)]
struct Heap {
    used: Mutex<usize>,
}

impl Heap {
    fn take_leaf(self: &Arc<Self>, source: &[u8]) -> Option<Leaf> {
        assert_eq!(source.len(), LEAF_BYTES);
        let mut used = self.used.lock().unwrap();
        if *used == 2 * LEAF_BYTES {
            return None;
        }
        *used += LEAF_BYTES;
        drop(used);
        Some(Leaf {
            bytes: Box::from(source),
            heap: Arc::clone(self),
        })
    }

    fn used(&self) -> usize {
        *self.used.lock().unwrap()
    }
}

struct Leaf {
    bytes: Box<[u8]>,
    heap: Arc<Heap>,
}

impl Drop for Leaf {
    fn drop(&mut self) {
        *self.heap.used.lock().unwrap() -= self.bytes.len();
    }
}

struct Slot {
    // The Arc allocation identifies this heap incarnation for the model.
    heap: Arc<Heap>,
    reserved: bool,
    mail: Option<[Leaf; 2]>,
}

impl Slot {
    fn empty() -> Self {
        Self {
            heap: Arc::default(),
            reserved: false,
            mail: None,
        }
    }

    fn reserve(&mut self) -> Option<Arc<Heap>> {
        if self.reserved || self.mail.is_some() {
            return None;
        }
        self.reserved = true;
        Some(Arc::clone(&self.heap))
    }
}

#[derive(Debug)]
enum Failure {
    Full(Message),
    Gone(Message),
}

fn send(
    directory: &Mutex<Slot>,
    original: Message,
    after_first: impl FnOnce(),
    before_unpin: impl FnOnce(),
) -> Result<(), Failure> {
    let Some(pin) = directory.lock().unwrap().reserve() else {
        return Err(Failure::Full(original));
    };

    let first = pin.take_leaf(&original[0]);
    after_first();
    let mut copied =
        first.and_then(|first| pin.take_leaf(&original[1]).map(|second| [first, second]));

    let mut slot = directory.lock().unwrap();
    let result = if !Arc::ptr_eq(&pin, &slot.heap) {
        Err(Failure::Gone(original))
    } else {
        assert!(slot.reserved);
        slot.reserved = false;
        match copied.take() {
            Some(parts) => {
                assert!(slot.mail.is_none());
                slot.mail = Some(parts);
                Ok(())
            }
            None => Err(Failure::Full(original)),
        }
    };
    drop(slot);
    drop(copied);
    before_unpin();
    drop(pin);
    result
}

// The home worker retains this record until all producers have dropped their
// pins and destroyed their unpublished leaves. A probe need only try once.
fn reclaim(retired: Arc<Heap>) -> Result<(), Arc<Heap>> {
    Arc::try_unwrap(retired).map(|heap| assert_eq!(heap.used(), 0))
}

const WAIT: Duration = Duration::from_secs(5);

#[test]
fn replace_while_copying() {
    // Repeat with a successful copy and with refusal of the second leaf.
    for refuse_second in [false, true] {
        let directory = Mutex::new(Slot::empty());
        let original = message(7);
        let identity = original.each_ref().map(|leaf| leaf.as_ptr() as usize);
        let (event_tx, event_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        thread::scope(|scope| {
            let directory_ref = &directory;
            let sender = scope.spawn(move || {
                let checkpoint = |event| {
                    event_tx.send(event).unwrap();
                    resume_rx.recv_timeout(WAIT).unwrap();
                };
                send(
                    directory_ref,
                    original,
                    || checkpoint("one leaf"),
                    || checkpoint("rolled back"),
                )
            });
            assert_eq!(event_rx.recv_timeout(WAIT).unwrap(), "one leaf");
            let mut slot = directory.lock().unwrap();
            assert!(slot.reserve().is_none());
            assert_eq!(slot.heap.used(), LEAF_BYTES);
            let old = std::mem::replace(&mut *slot, Slot::empty());
            drop(slot);

            // The new incarnation simultaneously has its own producer.
            let new_pin = directory.lock().unwrap().reserve().unwrap();
            let retired = old.heap;
            let occupied = refuse_second.then(|| retired.take_leaf(&[4; LEAF_BYTES]).unwrap());
            let retired = reclaim(retired).err().unwrap();
            resume_tx.send(()).unwrap();
            assert_eq!(event_rx.recv_timeout(WAIT).unwrap(), "rolled back");
            drop(occupied);
            assert_eq!(retired.used(), 0);
            let retired = reclaim(retired).err().unwrap(); // producer still pinned
            resume_tx.send(()).unwrap();
            let Err(Failure::Gone(returned)) = sender.join().unwrap() else {
                panic!("old send must return Gone, including when its last leaf failed")
            };
            assert_eq!(
                returned.each_ref().map(|leaf| leaf.as_ptr() as usize),
                identity
            );
            assert_eq!(returned, message(7));
            assert!(reclaim(retired).is_ok());
            let mut slot = directory.lock().unwrap();
            assert!(slot.mail.is_none() && slot.reserved);
            assert!(Arc::ptr_eq(&new_pin, &slot.heap));
            slot.reserved = false;
            drop(slot);
            send(&directory, message(9), || {}, || {}).unwrap();
            assert_eq!(
                directory.lock().unwrap().mail.as_ref().unwrap()[0].bytes[0],
                9
            );
        });
    }
}

#[test]
fn receiver_growth_during_copy() {
    let directory = Mutex::new(Slot::empty());
    let heap = Arc::clone(&directory.lock().unwrap().heap);
    let (one_tx, one_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    thread::scope(|scope| {
        let directory_ref = &directory;
        let sender = scope.spawn(move || {
            send(
                directory_ref,
                message(3),
                || {
                    one_tx.send(()).unwrap();
                    resume_rx.recv_timeout(WAIT).unwrap();
                },
                || {},
            )
        });
        one_rx.recv_timeout(WAIT).unwrap();
        assert!(matches!(
            send(&directory, message(11), || {}, || {}),
            Err(Failure::Full(_))
        ));
        let receiver_block = heap.take_leaf(&[5; LEAF_BYTES]).unwrap();
        resume_tx.send(()).unwrap();
        let Err(Failure::Full(original)) = sender.join().unwrap() else {
            panic!("live destination ran out of budget")
        };
        assert_eq!(original, message(3));
        assert_eq!(heap.used(), LEAF_BYTES);
        drop(receiver_block);
        assert_eq!(heap.used(), 0);
        send(&directory, original, || {}, || {}).unwrap();
    });
    let old = std::mem::replace(&mut *directory.lock().unwrap(), Slot::empty());
    assert_eq!(old.heap.used(), 2 * LEAF_BYTES);
    let committed = old.mail.unwrap();
    assert_eq!(committed[0].bytes[0], 3);
    drop(committed);
    drop(heap);
    assert!(reclaim(old.heap).is_ok());
}
