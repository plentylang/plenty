//! PBKDF2-HMAC-SHA-256 in short steps, over ring's HMAC. ring's own `pbkdf2`
//! runs to completion in one call, which would hold an actor's stage for as
//! long as the peer's iteration count asks.
use super::byte_storage::{Storage, result, view_bytes, view_overlaps};
use crate::memory::{self, AllocError, Header};
use ring::hmac;
use std::ptr;

const BLOCK: usize = 32;
/// Between 5 and 50 microseconds, with and without SHA instructions.
const STEP: u32 = 64;

// No field owns heap memory or has drop glue, so `scrub` may overwrite a live
// value without dropping it.
struct Work {
    key: hmac::Key,
    /// The block of output in progress, from zero.
    block: usize,
    /// Iterations finished in that block.
    finished: u32,
    /// The last HMAC output, and the exclusive-or of all of them.
    last: [u8; BLOCK],
    sum: [u8; BLOCK],
}

#[repr(C)]
struct Derivation {
    storage: Storage,
    work: Option<Work>,
}

impl Work {
    fn new(password: &[u8]) -> Self {
        Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, password),
            block: 0,
            finished: 0,
            last: [0; BLOCK],
            sum: [0; BLOCK],
        }
    }

    /// Runs at most `STEP` iterations; true once `out` is complete. Every call
    /// must pass the same salt, iteration count and output length.
    fn step(&mut self, salt: &[u8], iterations: u32, out: &mut [u8]) -> bool {
        let start = self.block * BLOCK;
        if start >= out.len() {
            return true;
        }
        let mut left = STEP.min(iterations.saturating_sub(self.finished));
        self.finished += left;
        if self.finished == left {
            let mut first = hmac::Context::with_key(&self.key);
            first.update(salt);
            first.update(&(self.block as u32 + 1).to_be_bytes());
            self.last.copy_from_slice(first.sign().as_ref());
            self.sum = self.last;
            left -= 1;
        }
        for _ in 0..left {
            let next = hmac::sign(&self.key, &self.last);
            self.last.copy_from_slice(next.as_ref());
            for (sum, byte) in self.sum.iter_mut().zip(self.last) {
                *sum ^= byte;
            }
        }
        if self.finished < iterations {
            return false;
        }
        let end = out.len().min(start + BLOCK);
        out[start..end].copy_from_slice(&self.sum[..end - start]);
        self.block += 1;
        self.finished = 0;
        end == out.len()
    }
}

/// Volatile writes, so the compiler cannot drop the stores as dead. Copies that
/// ring made on the stack are not reached.
unsafe fn scrub(slot: *mut Option<Work>) {
    const { assert!(!std::mem::needs_drop::<Work>()) };
    // SAFETY: the caller owns this initialized slot; it is valid again before
    // anything reads it.
    unsafe {
        for offset in 0..size_of::<Option<Work>>() {
            ptr::write_volatile(slot.cast::<u8>().add(offset), 0);
        }
        slot.write(None);
    }
}

unsafe extern "C" fn destroy(pointer: *mut Header) {
    // SAFETY: called exactly once for an object allocated by `create`.
    unsafe {
        let state = pointer.cast::<Derivation>();
        scrub(ptr::addr_of_mut!((*state).work));
        ptr::drop_in_place(ptr::addr_of_mut!((*state).storage));
        memory::free::<Derivation, u8>(state, 0);
    }
}

fn create(password: &[u8]) -> Result<u128, AllocError> {
    let state = memory::try_allocate::<Derivation, u8>(0)?;
    // SAFETY: a fresh allocation with the correct layout.
    unsafe {
        state.write(Derivation {
            storage: Storage::ordinary(destroy, Vec::new()),
            work: Some(Work::new(password)),
        });
    }
    Ok(state as u128)
}

unsafe fn work(value: u128) -> *mut Option<Work> {
    let state = value as *mut Derivation;
    // SAFETY: every byte-storage operand starts with a live Header, and only
    // `create` installs this destructor.
    unsafe {
        let ours: unsafe extern "C" fn(*mut Header) = destroy;
        if (*state.cast::<Header>()).destroy.map(|f| f as usize) != Some(ours as usize) {
            crate::fail("operand is not a PBKDF2 state");
        }
        ptr::addr_of_mut!((*state).work)
    }
}

/// 319 makes a state from a password. 349 takes it, the salt, the iteration
/// count and the output, and returns true once the output is complete. That
/// call also erases the state.
pub(super) unsafe fn call(op: i64, [a, b, c, d]: [u128; 4]) -> u128 {
    // SAFETY: storage operands have live Storage prefixes and views refer to
    // live bytes. The compiler checks that the state and output are exclusive;
    // an output that overlaps the salt is rejected before it is borrowed.
    unsafe {
        if op == 319 {
            return result(create(view_bytes(a)));
        }
        let slot = work(a);
        if a == d || view_overlaps(b, d) {
            crate::fail("crypto output aliases an input");
        }
        let iterations = u32::try_from(c as i64).unwrap_or(0);
        let Some(work) = &mut *slot else {
            crate::fail("PBKDF2 state is already finished");
        };
        if iterations == 0 {
            crate::fail("PBKDF2 iteration count is out of range");
        }
        let out = (*(d as *mut Storage)).as_mut_slice();
        let done = work.step(view_bytes(b), iterations, out);
        if done {
            scrub(slot);
        }
        crate::actor_heap::end_turn();
        u128::from(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SecureRandom;

    fn derive(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) -> usize {
        let mut work = Work::new(password);
        let mut steps = 1;
        while !work.step(salt, iterations, out) {
            steps += 1;
        }
        steps
    }

    #[test]
    fn steps_match_ring() {
        let random = ring::rand::SystemRandom::new();
        let mut input = [0u8; 200];
        for case in 0..200usize {
            random.fill(&mut input).unwrap();
            let password = &input[..case % 100];
            let salt = &input[100..100 + case * 7 % 100];
            // Around the step boundaries, and one or more blocks of output.
            let iterations = 1 + (case as u32 * 13) % (3 * STEP + 2);
            let mut ours = vec![0u8; 1 + case * 11 % 200];
            let mut theirs = ours.clone();
            derive(password, salt, iterations, &mut ours);
            ring::pbkdf2::derive(
                ring::pbkdf2::PBKDF2_HMAC_SHA256,
                iterations.try_into().unwrap(),
                salt,
                password,
                &mut theirs,
            );
            assert_eq!(ours, theirs, "case {case}");
        }
    }

    #[test]
    fn a_step_never_exceeds_its_bound() {
        let mut out = [0u8; 2 * BLOCK];
        assert_eq!(derive(b"p", b"s", STEP, &mut out), 2);
        assert_eq!(derive(b"p", b"s", STEP + 1, &mut out), 4);
        assert_eq!(derive(b"p", b"s", 10 * STEP, &mut out), 20);
        assert_eq!(derive(b"p", b"s", 1, &mut []), 1);
    }

    #[test]
    fn finishing_erases_the_state() {
        unsafe {
            let state = create(b"password").unwrap();
            let slot = work(state);
            let mut out = Storage::ordinary(destroy, vec![0; BLOCK]);
            let target = ptr::addr_of_mut!(out) as u128;
            let salt = super::super::byte_storage::view_operand(b"salt");
            let count = u128::from(STEP + 1);
            assert_eq!(call(349, [state, salt, count, target]), 0);
            assert!((*slot).is_some());
            assert_eq!(call(349, [state, salt, count, target]), 1);
            assert!((*slot).is_none());
            destroy(state as *mut Header);
        }
    }
}
