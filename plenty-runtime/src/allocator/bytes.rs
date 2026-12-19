//! Provider-backed growable bytes shared by packed storage and structural rendering.
use super::{Allocator, Block};
use crate::memory::{self, AllocError};
use std::alloc::Layout;
use std::mem::MaybeUninit;
use std::{ptr, slice};

pub(crate) struct SelectedBytes {
    pub(crate) allocator: Allocator,
    // Only the prefix through len has been initialized. Keep both fields
    // private so views never include spare capacity.
    backing: Option<Block>,
    len: usize,
}

impl SelectedBytes {
    pub(crate) fn new(allocator: &Allocator) -> Self {
        Self {
            allocator: allocator.clone(),
            backing: None,
            len: 0,
        }
    }

    // Derive view addresses from metadata alone. A disjoint part of the
    // payload can already have an exclusive view.
    fn base(&self) -> *mut u8 {
        self.backing
            .as_ref()
            .map_or(ptr::dangling_mut(), |b| b.data.as_ptr())
    }

    pub(crate) fn view_parts(&self) -> (*const u8, usize) {
        (self.base(), self.len)
    }

    pub(crate) fn view_parts_mut(&mut self) -> (*mut u8, usize) {
        (self.base(), self.len)
    }

    pub(crate) fn as_slice(&self) -> &[u8] {
        // SAFETY: all writes finish before increasing len.
        unsafe { slice::from_raw_parts(self.base(), self.len) }
    }

    pub(crate) fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: the exclusive borrow covers the initialized prefix.
        unsafe { slice::from_raw_parts_mut(self.base(), self.len) }
    }

    fn slots(block: &mut Block) -> &mut [MaybeUninit<u8>] {
        // SAFETY: every byte in the grant is writable, including spare slots.
        unsafe { slice::from_raw_parts_mut(block.data.cast().as_ptr(), block.len) }
    }

    fn spare(&mut self) -> &mut [MaybeUninit<u8>] {
        let slots = self.backing.as_mut().map_or(&mut [][..], Self::slots);
        &mut slots[self.len..]
    }

    pub(crate) fn extend_reserved(&mut self, bytes: &[u8]) {
        self.spare()[..bytes.len()].write_copy_of_slice(bytes);
        self.len += bytes.len();
    }

    pub(crate) fn resize_reserved(&mut self, len: usize, value: u8) {
        if let Some(extra) = len.checked_sub(self.len) {
            self.spare()[..extra].fill(MaybeUninit::new(value));
        }
        self.len = len;
    }

    pub(crate) fn gather_reserved(&mut self, values: impl Iterator<Item = u8>) {
        // Publish only the bytes actually yielded, even on a short iterator.
        let spare = self.spare();
        let mut written = 0;
        for value in values {
            spare[written].write(value);
            written += 1;
        }
        self.len += written;
    }

    pub(crate) fn capacity(&self) -> usize {
        self.backing.as_ref().map_or(0, |block| block.len)
    }

    pub(crate) fn reserve(&mut self, additional: usize, amortized: bool) -> Result<(), AllocError> {
        let needed = self
            .len
            .checked_add(additional)
            .ok_or(AllocError::CapacityOverflow)?;
        memory::checked_capacity::<u8>(needed)?;
        let capacity = self.capacity();
        if needed <= capacity {
            return Ok(());
        }
        let target = if amortized {
            needed.max(capacity.saturating_mul(2)).max(8)
        } else {
            needed
        };
        let layout = Layout::array::<u8>(target).map_err(|_| AllocError::CapacityOverflow)?;
        // SAFETY: only the copied prefix is visible before a subsequent write.
        let mut replacement = unsafe { self.allocator.for_overwrite(layout)? };
        Self::slots(&mut replacement)[..self.len].write_copy_of_slice(self.as_slice());
        self.backing = Some(replacement);
        Ok(())
    }
}
