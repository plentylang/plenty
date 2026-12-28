//! Type-sized collection rows. Dense scalar lists use their native widths;
//! other rows keep aligned slots and owner-local inline payloads.
use crate::aggregates::Type;
use crate::entry_order::Order;
use crate::{allocator, memory, ranges};
use std::alloc::Layout;
use std::cmp::Ordering;
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;

pub(crate) mod enum_bits;
pub(crate) mod hash_buffer;
pub(crate) mod sort;

#[cfg(test)]
mod tests;

pub(crate) fn scalar_bytes(ty: &Type) -> Option<usize> {
    crate::list_layout::scalar_bytes(ty.kind)
}

fn canonical_scalar(value: u128, ty: &Type) -> u128 {
    match ty.kind {
        b'1' => value as i8 as i64 as u64 as u128,
        b'2' => value as i16 as i64 as u64 as u128,
        b'3' => value as i32 as i64 as u64 as u128,
        _ => value,
    }
}

/// Decode only a scalar's declared bytes, restoring the canonical signed low
/// word used by runtime arithmetic, formatting, hashing and comparisons.
pub(crate) unsafe fn read_scalar(base: *const u8, ty: &Type) -> u128 {
    unsafe {
        let bits = match ty.kind {
            b'1' => base.cast::<i8>().read() as i64 as u64,
            b'2' => base.cast::<i16>().read() as i64 as u64,
            b'3' => base.cast::<i32>().read() as i64 as u64,
            b'5' | b'b' => base.read() as u64,
            b'6' => base.cast::<u16>().read() as u64,
            b'7' | b'f' => base.cast::<u32>().read() as u64,
            b'4' | b'8' | b'd' => base.cast::<u64>().read(),
            _ => unreachable!("scalar list element"),
        };
        bits as u128
    }
}

pub(crate) unsafe fn write_scalar(base: *mut u8, value: u128, ty: &Type) {
    unsafe {
        match scalar_bytes(ty).expect("scalar list element") {
            1 => base.write(value as u8),
            2 => base.cast::<u16>().write(value as u16),
            4 => base.cast::<u32>().write(value as u32),
            8 => base.cast::<u64>().write(value as u64),
            _ => unreachable!(),
        }
    }
}

// Key-only operations must not even load the value word of a dictionary row.
#[cfg(test)]
thread_local! { pub(crate) static DICT_VALUE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

unsafe fn read_row(base: *const u8, key: &Type, value: Option<&Type>, packed: bool) -> Entry {
    #[cfg(test)]
    if value.is_some() {
        DICT_VALUE_READS.with(|reads| reads.set(reads.get() + 1));
    }
    unsafe {
        Entry {
            key: if packed {
                read_scalar(base, key)
            } else {
                base.cast::<u128>().read()
            },
            value: value.map_or(0, |_| base.add(key.slot_words() * 16).cast::<u128>().read()),
        }
    }
}

/// The element word of the dense list row at `base`, as `Entries::get`
/// returns it. Slice views address rows without their list.
pub(crate) unsafe fn dense_element(base: *const u8, element: &Type) -> u128 {
    unsafe { read_row(base, element, None, scalar_bytes(element).is_some()).key }
}

#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub key: u128,
    pub value: u128,
}

/// Raw row-buffer descriptor. Entries owns its storage, through either the
/// legacy Vec path or a selected allocator. Length and capacity count bytes;
/// allocation rounds up to whole words. Generated code reads this ABI prefix.
#[repr(C)]
pub(crate) struct Words {
    ptr: NonNull<u128>,
    len: usize,
    capacity: usize,
}

impl Words {
    /// The buffer's first byte, derived from the owning pointer rather than
    /// from a slice reference, so callers holding only `&Words` may return it
    /// for a write that the compiler's exclusive loan authorizes.
    fn base(&self) -> *mut u8 {
        self.ptr.as_ptr().cast()
    }
    const fn new() -> Self {
        Self {
            ptr: NonNull::dangling(),
            len: 0,
            capacity: 0,
        }
    }
    fn try_reserve(&mut self, additional: usize) -> Result<(), memory::AllocError> {
        let needed = self
            .len
            .checked_add(additional)
            .ok_or(memory::AllocError::CapacityOverflow)?;
        let words = needed.div_ceil(16);
        // SAFETY: the allocation belongs to Vec<u128>. A zero length avoids
        // reading padding beyond the initialized byte prefix. ManuallyDrop
        // keeps ownership here if reservation fails or unwinds.
        let mut vec = ManuallyDrop::new(unsafe {
            Vec::from_raw_parts(self.ptr.as_ptr(), 0, self.capacity / 16)
        });
        let result = memory::try_reserve(&mut vec, words);
        // SAFETY: a Vec's pointer is never null.
        self.ptr = unsafe { NonNull::new_unchecked(vec.as_mut_ptr()) };
        self.capacity = vec.capacity() * 16;
        result
    }
    fn capacity(&self) -> usize {
        self.capacity
    }
    fn clear(&mut self) {
        self.truncate(0);
    }
    fn truncate(&mut self, len: usize) {
        // Words are plain integers; payload owners are released by callers.
        self.len = self.len.min(len);
    }
    fn extend_from_slice(&mut self, bytes: &[u8]) {
        assert!(bytes.len() <= self.capacity - self.len);
        // SAFETY: the reserved suffix is exclusively owned and writable, and
        // `bytes` cannot alias it.
        unsafe {
            self.ptr
                .as_ptr()
                .cast::<u8>()
                .add(self.len)
                .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len())
        };
        self.len += bytes.len();
    }
    /// Move bytes `at..` up by `width` with one `memmove` and zero the
    /// opened gap. Unlike `resize` followed by `copy_within`, the new tail is
    /// written once, by the move.
    fn open_gap(&mut self, at: usize, width: usize) {
        assert!(at <= self.len && width <= self.capacity - self.len);
        // SAFETY: both ranges lie in the owned allocation, `copy_to` permits
        // overlap, and zeroing the gap initializes every byte below the new
        // length.
        unsafe {
            let gap = self.ptr.as_ptr().cast::<u8>().add(at);
            gap.copy_to(gap.add(width), self.len - at);
            gap.write_bytes(0, width);
        }
        self.len += width;
    }
    fn resize(&mut self, len: usize, value: u8) {
        assert!(len <= self.capacity);
        if len > self.len {
            // SAFETY: the reserved suffix is exclusively owned and writable.
            unsafe {
                self.ptr
                    .as_ptr()
                    .cast::<u8>()
                    .add(self.len)
                    .write_bytes(value, len - self.len)
            };
        }
        self.len = len;
    }
}

// SAFETY: Entries owns the buffer, whose contents move with this descriptor.
unsafe impl Send for Words {}
// SAFETY: as for `Send`.
unsafe impl Sync for Words {}

impl Deref for Words {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        // SAFETY: `len` bytes from `ptr` are initialized.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr().cast(), self.len) }
    }
}

impl DerefMut for Words {
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: as for `deref`, and `&mut self` is exclusive.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr().cast(), self.len) }
    }
}

#[repr(C)]
pub(crate) struct Entries {
    data: Words,
    /// A removed dense row stays initialized at the end until the next mutation.
    /// Its owners have transferred to the caller; it is not a live member.
    removed: bool,
    key: &'static Type,
    value: Option<&'static Type>,
    stride: usize,
    order: RowOrder,
    // After the compiler-visible prefix, preserving dense-list ABI offsets.
    selected: Option<Selected>,
}

struct SelectedStorage {
    block: Option<allocator::Block>,
    allocator: allocator::Allocator,
}
struct SelectedState {
    value: SelectedStorage,
    backing: ManuallyDrop<allocator::Block>,
}
/// Out-of-line bookkeeping is allocated through the selected provider, not a
/// global Box. Legacy collections carry only an optional pointer to this state.
struct Selected(NonNull<SelectedState>);
impl Selected {
    fn new(allocator: &allocator::Allocator) -> Result<Self, memory::AllocError> {
        // SAFETY: the state is written in full below before publication.
        let mut backing = unsafe { allocator.for_overwrite(Layout::new::<SelectedState>())? };
        // SAFETY: the block provides the complete aligned layout. State owns
        // its backing until Drop moves that block out before freeing the state.
        unsafe {
            let state = backing.as_mut_ptr().cast::<SelectedState>();
            state.write(SelectedState {
                value: SelectedStorage {
                    block: None,
                    // The private scratch region outlives its own row state.
                    // Ordinary collections retain their growth allocator.
                    allocator: allocator.for_rows(),
                },
                backing: ManuallyDrop::new(backing),
            });
            Ok(Self(NonNull::new_unchecked(state)))
        }
    }
}
impl Deref for Selected {
    type Target = SelectedStorage;
    fn deref(&self) -> &Self::Target {
        // SAFETY: this affine owner retains the state for the borrow.
        unsafe { &self.0.as_ref().value }
    }
}
impl DerefMut for Selected {
    fn deref_mut(&mut self) -> &mut Self::Target {
        // SAFETY: the mutable borrow is exclusive; Selected cannot be cloned.
        unsafe { &mut self.0.as_mut().value }
    }
}
impl Drop for Selected {
    fn drop(&mut self) {
        if self.allocator.bulk() {
            // Neither the ranges nor the borrowed growth handle owns a share.
            return;
        }
        // SAFETY: move backing out first so it outlives field cleanup, including
        // if a Rust provider panics. Release data and handle before state storage.
        unsafe {
            let state = self.0.as_ptr();
            let backing = ManuallyDrop::take(&mut (*state).backing);
            std::ptr::drop_in_place(std::ptr::addr_of_mut!((*state).value));
            drop(backing);
        }
    }
}
// SAFETY: owned state consists only of Send/Sync Block and Allocator values;
// shared access is read-only, mutation requires an exclusive borrow.
unsafe impl Send for Selected {}
unsafe impl Sync for Selected {}

impl Drop for Entries {
    fn drop(&mut self) {
        if self.selected.is_none() {
            // SAFETY: only the legacy path creates Vec storage. Selected blocks
            // are released by their owner field, never reconstructed as a Vec.
            drop(unsafe {
                Vec::from_raw_parts(self.data.ptr.as_ptr(), 0, self.data.capacity / 16)
            });
        }
    }
}

// A bitset occupies the same storage alternative as insertion-order links;
// neither the ABI prefix nor dense list storage changes.
enum RowOrder {
    Dense,
    Linked(Order),
    Bits64(u64),
    Bits128([u64; 2]),
    Bits256([u64; 4]),
}
impl RowOrder {
    fn from_bits(bits: enum_bits::Bits) -> Self {
        match bits {
            enum_bits::Bits::Small(word) => Self::Bits64(word),
            enum_bits::Bits::Medium(words) => Self::Bits128(words),
            enum_bits::Bits::Large(words) => Self::Bits256(words),
        }
    }
    fn linked(&self) -> Option<&Order> {
        match self {
            Self::Linked(order) => Some(order),
            _ => None,
        }
    }
    fn linked_mut(&mut self) -> Option<&mut Order> {
        match self {
            Self::Linked(order) => Some(order),
            _ => None,
        }
    }
    fn is_none(&self) -> bool {
        matches!(self, Self::Dense)
    }
    fn is_some(&self) -> bool {
        !self.is_none()
    }
}

const _: () = {
    assert!(size_of::<RowOrder>() == size_of::<Order>());
    assert!(std::mem::size_of::<enum_bits::Bits>() <= std::mem::size_of::<Order>());
    assert!(std::mem::offset_of!(Entries, data) == 0);
    assert!(std::mem::offset_of!(Words, ptr) == 0);
    assert!(std::mem::offset_of!(Words, len) == 8);
    assert!(std::mem::offset_of!(Entries, removed) == 24);
};

impl Entries {
    pub fn new(key: &'static Type, value: Option<&'static Type>) -> Self {
        Self {
            data: Words::new(),
            key,
            value,
            stride: if value.is_none() {
                crate::list_layout::row_bytes(
                    key.kind,
                    key.inline_bytes as usize,
                    key.has_inline_range(),
                )
            } else {
                (key.slot_words() + value.map_or(0, Type::slot_words)) * 16
            },
            removed: false,
            order: RowOrder::Dense,
            selected: None,
        }
    }
    pub(crate) fn new_in(
        key: &'static Type,
        allocator: &allocator::Allocator,
    ) -> Result<Self, memory::AllocError> {
        let mut entries = Self::new(key, None);
        entries.selected = Some(Selected::new(allocator)?);
        Ok(entries)
    }
    pub fn ordered(key: &'static Type, value: Option<&'static Type>) -> Self {
        let mut entries = Self::new(key, value);
        entries.order = RowOrder::Linked(Order::new(false));
        // Hash rows retain canonical slots, including an unused value slot
        // for sets; their references and ownership traversal share this ABI.
        entries.stride = (key.slot_words() + value.map_or(1, Type::slot_words)) * 16;
        entries
    }
    pub fn ordered_in(
        key: &'static Type,
        value: Option<&'static Type>,
        capacity: usize,
        allocator: &allocator::Allocator,
    ) -> Result<Self, memory::AllocError> {
        let mut entries = Self::ordered(key, value);
        Order::check_selected_capacity(capacity)?;
        let words = capacity
            .checked_mul(entries.stride / 16)
            .ok_or(memory::AllocError::CapacityOverflow)?;
        allocator::Allocator::backing_layout(
            Layout::array::<u128>(words).map_err(|_| memory::AllocError::CapacityOverflow)?,
        )?;
        entries.selected = Some(Selected::new(allocator)?);
        entries.order = RowOrder::Linked(Order::new(true));
        Ok(entries)
    }
    pub fn allocator(&self) -> Option<&allocator::Allocator> {
        self.selected.as_ref().map(|s| &s.allocator)
    }
    pub fn enum_set(key: &'static Type) -> Self {
        debug_assert!(enum_bits::eligible(key));
        let mut entries = Self::new(key, None);
        entries.order = RowOrder::from_bits(enum_bits::Bits::new(enum_bits::cardinality(key)));
        entries
    }
    // Expose the storage alternatives to callers so they can dispatch once.
    #[inline(always)]
    pub fn bits(&self) -> Option<enum_bits::Bits> {
        match self.order {
            RowOrder::Bits64(word) => Some(enum_bits::Bits::Small(word)),
            RowOrder::Bits128(words) => Some(enum_bits::Bits::Medium(words)),
            RowOrder::Bits256(words) => Some(enum_bits::Bits::Large(words)),
            _ => None,
        }
    }
    /// None means ordinary row storage; Some reports membership in a bitset.
    /// The caller supplies a valid value of this collection's key type.
    #[inline(always)]
    pub unsafe fn find_bitset(&self, key: u128) -> Option<Option<usize>> {
        match &self.order {
            RowOrder::Bits64(word) => {
                let index = unsafe { enum_bits::index(self.key, key) };
                Some((word & (1 << index) != 0).then_some(index))
            }
            RowOrder::Bits128(words) => {
                let index = unsafe { enum_bits::index(self.key, key) };
                Some((words[index / 64] & (1 << (index % 64)) != 0).then_some(index))
            }
            RowOrder::Bits256(words) => {
                let index = unsafe { enum_bits::index(self.key, key) };
                Some((words[index / 64] & (1 << (index % 64)) != 0).then_some(index))
            }
            _ => None,
        }
    }
    /// Copy only mask storage. Its validated width and row metadata need no
    /// reclassification, reservation, or canonical-value traversal.
    pub fn copy_bitset(&self) -> Option<Self> {
        Some(Self {
            data: Words::new(),
            removed: false,
            key: self.key,
            value: self.value,
            stride: self.stride,
            order: RowOrder::from_bits(self.bits()?),
            selected: None,
        })
    }
    pub fn set_bits(&mut self, bits: enum_bits::Bits) {
        assert!(self.bits().is_some(), "enum set");
        self.order = RowOrder::from_bits(bits);
    }
    pub fn key_ref(&mut self, index: usize) -> *const u128 {
        if let Some(bits) = self.bits() {
            assert!(bits.contains(index));
            enum_bits::reference(self.key, index)
        } else {
            self.slot(index, false)
        }
    }
    pub fn len(&self) -> usize {
        match &self.order {
            RowOrder::Bits64(word) => return word.count_ones() as usize,
            RowOrder::Bits128(words) => {
                return words.iter().map(|word| word.count_ones() as usize).sum();
            }
            RowOrder::Bits256(words) => {
                return words.iter().map(|word| word.count_ones() as usize).sum();
            }
            _ => {}
        }
        self.order.linked().map_or_else(
            || self.data.len() / self.stride - usize::from(self.removed),
            Order::len,
        )
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// A mutation can reuse the extraction row of a dense list. Check bytes
    /// directly to avoid dividing by the row size on every append. Every row
    /// occupies at least one byte, so this also proves the logical Entry limit
    /// checked by Collection::try_reserve. Large buffers take the exact check.
    pub(crate) fn spare_dense_row(&self) -> bool {
        debug_assert!(self.order.is_none() && self.value.is_none());
        self.data.len < isize::MAX as usize / size_of::<Entry>()
            && (self.removed || self.stride <= self.data.capacity - self.data.len)
    }
    pub fn capacity(&self) -> usize {
        if self.bits().is_some() {
            return enum_bits::cardinality(self.key);
        }
        let rows = self.data.capacity() / self.stride;
        self.order
            .linked()
            .map_or(rows, |order| rows.min(order.capacity()))
    }
    #[cfg(test)]
    pub fn storage_bytes(&self) -> usize {
        self.data.capacity()
            + self.order.linked().map_or(0, |order| {
                order.capacity() * 2 * std::mem::size_of::<usize>()
            })
    }
    pub fn row_bytes(&self) -> usize {
        self.stride
    }
    /// A shared borrow of the initialized dense rows of a list[u8].
    pub(crate) fn byte_rows(&self) -> &[u8] {
        debug_assert!(self.order.is_none() && self.row_bytes() == 1);
        // A popped row can remain just past the live prefix.
        &self.data[..self.len()]
    }
    pub fn get(&self, index: usize) -> Entry {
        if let Some(bits) = self.bits() {
            assert!(bits.contains(index));
            return Entry {
                key: enum_bits::value(self.key, index),
                value: 0,
            };
        }
        assert!(index < self.data.len() / self.stride);
        debug_assert!(
            self.order
                .linked()
                .map_or(index < self.len(), |order| order.contains(index))
        );
        self.read_row(index)
    }
    /// Read only the key used by a hash-table equality probe. Unlike `get`,
    /// this does not decode an unused dictionary value or return a full row.
    #[inline]
    pub fn key(&self, index: usize) -> u128 {
        if let Some(bits) = self.bits() {
            assert!(bits.contains(index));
            return enum_bits::value(self.key, index);
        }
        assert!(index < self.data.len() / self.stride);
        debug_assert!(
            self.order
                .linked()
                .map_or(index < self.len(), |order| order.contains(index))
        );
        // SAFETY: the bounds and live-row checks are the same as `get`.
        unsafe {
            let base = self.data.as_ptr().add(index * self.stride);
            if self.packed() {
                read_scalar(base, self.key)
            } else {
                base.cast::<u128>().read()
            }
        }
    }

    /// The first word of row `index`'s key, for a key type whose rows hold
    /// whole key words: text keys are never bitset members or packed
    /// scalars. A probe reads candidates through this instead of repeating
    /// `key`'s storage dispatch for each one (issue #931).
    #[inline]
    pub fn key_word(&self, index: usize) -> u64 {
        debug_assert!(self.bits().is_none() && !self.packed());
        let start = self.row_start(index);
        // SAFETY: the row lies inside the initialized rows.
        unsafe { self.data.as_ptr().add(start).cast::<u64>().read() }
    }
    /// The byte offset of row `index`, which must exist. Rows are whole, so
    /// a row that starts inside the data ends inside it; this check needs no
    /// division, unlike `index < len / stride`.
    #[inline]
    fn row_start(&self, index: usize) -> usize {
        debug_assert!(self.data.len().is_multiple_of(self.stride));
        match index.checked_mul(self.stride) {
            Some(start) if start < self.data.len() => start,
            _ => panic!("row {index} is outside the collection's rows"),
        }
    }

    /// `key_word(index)` and `slot_address(index, true)` for a text key,
    /// with one row check. A text key is one slot word, so the value slot
    /// needs no descriptor read (issue #931).
    #[inline]
    pub fn text_row(&self, index: usize) -> (u64, *mut u128) {
        debug_assert!(self.bits().is_none() && !self.packed());
        debug_assert_eq!(self.key.slot_words(), 1);
        let start = self.row_start(index);
        // SAFETY: the row lies inside the initialized rows.
        unsafe {
            let row = self.data.base().add(start);
            (row.cast::<u64>().read(), row.add(16).cast())
        }
    }

    fn packed(&self) -> bool {
        self.order.is_none() && self.value.is_none() && scalar_bytes(self.key).is_some()
    }
    fn read_row(&self, index: usize) -> Entry {
        // SAFETY: callers only name initialized live or extraction rows.
        unsafe {
            read_row(
                self.data.as_ptr().add(index * self.stride),
                self.key,
                self.value,
                self.packed(),
            )
        }
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = Entry> + ExactSizeIterator + Clone + '_ {
        self.indices().map(|i| self.get(i))
    }
    pub fn indices(
        &self,
    ) -> impl DoubleEndedIterator<Item = usize> + ExactSizeIterator + Clone + '_ {
        // Exactly one side is populated; chaining keeps both representations
        // allocation-free and preserves double-ended traversal.
        let dense = 0..if self.order.is_none() { self.len() } else { 0 };
        let sparse = self.order.linked().into_iter().flat_map(Order::indices);
        EntryIndices {
            inner: dense
                .chain(sparse)
                .chain(enum_bits::Indices(self.bits().unwrap_or_default())),
            remaining: self.len(),
        }
    }
    pub fn vacant(&self) -> usize {
        self.order
            .linked()
            .map_or_else(|| self.len(), Order::vacant)
    }
    pub fn first(&self) -> Option<usize> {
        if let Some(bits) = self.bits() {
            return enum_bits::Indices(bits).next();
        }
        self.order.linked().expect("hash entries").first()
    }
    pub fn next(&self, index: usize) -> Option<usize> {
        if let Some(bits) = self.bits() {
            return enum_bits::Indices(bits.after(index)).next();
        }
        self.order.linked().expect("hash entries").next(index)
    }
    /// Dense row `i` is at byte offset `i * row_bytes()` from this address,
    /// as `slot(i, false)` returns, until the next mutation.
    pub fn rows(&mut self) -> *mut u128 {
        debug_assert!(self.order.is_none());
        self.data.as_mut_ptr().cast()
    }
    /// The address of a typed element, not necessarily a complete u128 slot:
    /// packed scalar rows have only their declared width/alignment. Callers
    /// dereferencing this pointer must use the element's storage representation.
    pub fn slot(&mut self, index: usize, value: bool) -> *mut u128 {
        self.slot_address(index, value)
    }
    /// [`Self::slot`] through a shared reference: lookups that lend an element
    /// (`get_ref`, `get_mut`) must not create a `&mut Entries`, since a shared
    /// loan of the collection may be live on other threads (issue #869).
    #[inline]
    pub fn slot_address(&self, index: usize, value: bool) -> *mut u128 {
        assert!(
            self.bits().is_none(),
            "bitset members have no writable slots"
        );
        let start = self.row_start(index);
        debug_assert!(
            self.order
                .linked()
                .map_or(index < self.len(), |order| order.contains(index))
        );
        unsafe {
            self.data
                .base()
                .add(start + if value { self.key.slot_words() * 16 } else { 0 })
                .cast()
        }
    }
    pub unsafe fn set(&mut self, index: usize, value_field: bool, value: u128) {
        if value_field && self.value.is_none() {
            return;
        }
        let ty = if value_field {
            self.value
        } else {
            Some(self.key)
        };
        let slot = self.slot(index, value_field);
        unsafe {
            if self.packed() {
                write_scalar(slot.cast(), value, self.key);
            } else if let Some(ty) = ty {
                ranges::store(slot, value, ty);
            } else {
                slot.write(value);
            }
        }
    }
    /// Forget transferred ownership without following an inline pointer that
    /// already belongs to another owner. Scalar rows clear only their own bytes.
    pub unsafe fn forget_key(&mut self, index: usize) {
        let slot = self.slot(index, false);
        unsafe {
            if self.packed() {
                write_scalar(slot.cast(), 0, self.key);
            } else {
                slot.write(0);
            }
        }
    }
    fn relocate(&mut self, dense_start: usize) {
        if self.key.payload_bytes() == 0 && self.value.is_none_or(|ty| ty.payload_bytes() == 0) {
            return;
        }
        // Include an extracted row: its inline address must survive shifting
        // without allocating scratch storage or retaining its transferred owners.
        // Dead hash rows may contain already-freed owners. Never relocate them.
        let base = self.data.as_mut_ptr();
        let dense_end = if self.order.is_none() {
            self.data.len() / self.stride
        } else {
            dense_start
        };
        let sparse = self.order.linked().into_iter().flat_map(Order::indices);
        for i in (dense_start..dense_end).chain(sparse) {
            unsafe {
                let slot = base.add(i * self.stride).cast::<u128>();
                ranges::relocate(slot, self.key);
                if let Some(ty) = self.value {
                    ranges::relocate(slot.add(self.key.slot_words()), ty);
                }
            }
        }
    }
    pub fn try_reserve(&mut self, additional: usize) -> Result<(), memory::AllocError> {
        if self.bits().is_some() {
            return Ok(());
        }
        let additional_rows = if let Some(order) = self.order.linked_mut() {
            let needed = order
                .len()
                .checked_add(additional)
                .ok_or(memory::AllocError::CapacityOverflow)?;
            order.try_reserve_for(needed, self.selected.as_ref().map(|s| &s.allocator))?;
            needed.saturating_sub(self.data.len() / self.stride)
        } else {
            // Extraction scratch is dead at the next mutation; reuse its row.
            self.data.truncate(self.len() * self.stride);
            self.removed = false;
            additional
        };
        let bytes = additional_rows
            .checked_mul(self.stride)
            .ok_or(memory::AllocError::CapacityOverflow)?;
        let previous = self.data.as_ptr();
        let old = if let Some(selected) = &mut self.selected {
            let needed = self
                .data
                .len
                .checked_add(bytes)
                .ok_or(memory::AllocError::CapacityOverflow)?;
            let layout = Layout::array::<u128>(needed.div_ceil(16))
                .map_err(|_| memory::AllocError::CapacityOverflow)?;
            if layout.size() <= self.data.capacity {
                return Ok(());
            }
            // SAFETY: only the copied live prefix is readable. Appends
            // initialize each additional row before advancing the length.
            let mut block = unsafe { selected.allocator.for_overwrite(layout)? };
            // SAFETY: the new block is aligned, sufficiently large and disjoint.
            // This moves bytes, including padding, without interpreting them.
            let data = unsafe { block.as_mut_ptr() };
            unsafe { data.copy_from_nonoverlapping(self.data.base(), self.data.len) };
            self.data.ptr = unsafe { NonNull::new_unchecked(data.cast()) };
            self.data.capacity = layout.size();
            selected.block.replace(block)
        } else {
            self.data.try_reserve(bytes)?;
            None
        };
        if previous != self.data.as_ptr() {
            self.relocate(0);
        }
        // Preserve old payload storage until all nested addresses are repaired.
        // Its bytes are moved owners, not values to destroy again.
        drop(old);
        Ok(())
    }
    /// Initialize the final address of one reserved dense list row without
    /// publishing its length. Reservation is separate so refusal can precede
    /// decoding. A failed initializer leaves the same space available to retry.
    ///
    /// # Safety
    /// On success, `init` must have written a complete element in the list's
    /// representation, using only this row's bytes. On error or unwind it
    /// must have released any owners it initialized. It must not retain the
    /// pointer or mutate the list by another path. The destination may be
    /// uninitialized, so write each field before reading it.
    pub(crate) unsafe fn init_reserved_row<E>(
        &mut self,
        init: impl FnOnce(*mut u8, Option<&allocator::Allocator>) -> Result<(), E>,
    ) -> Result<(), E> {
        // A packed scalar or a single value word fills its exact stride.
        // Larger rows may have padding around the inline payload.
        let row = if self.stride <= size_of::<u128>() {
            self.prepare_reserved()
        } else {
            self.begin_reserved()
        };
        init(row.cast(), self.allocator())?;
        // SAFETY: the initializer transferred one complete value.
        unsafe { self.publish_reserved() };
        Ok(())
    }

    /// Discard extracted scratch, then initialize the unpublished row,
    /// including padding: the published byte prefix must be initialized.
    pub(super) fn begin_reserved(&mut self) -> *mut u128 {
        let row = self.prepare_reserved();
        unsafe { row.cast::<u8>().write_bytes(0, self.stride) };
        row
    }

    fn prepare_reserved(&mut self) -> *mut u128 {
        if self.removed {
            self.data.len -= self.stride;
            self.removed = false;
        }
        self.reserved_address()
    }

    /// Address only while the compiler holds the exclusive list loan and
    /// performs no operation on it other than staged writes and publication.
    pub(super) fn reserved_address(&self) -> *mut u128 {
        assert!(self.order.is_none() && self.value.is_none() && !self.removed);
        assert!(self.stride <= self.data.capacity - self.data.len);
        unsafe { self.data.base().add(self.data.len).cast() }
    }
    /// # Safety
    /// The reserved bytes must contain a complete owned element.
    pub(super) unsafe fn publish_reserved(&mut self) {
        self.reserved_address();
        self.data.len += self.stride;
    }

    /// Insert into finite-domain storage, returning whether the occupied bit changed.
    pub unsafe fn insert_bit(&mut self, key: u128) -> Option<bool> {
        let words: &mut [u64] = match &mut self.order {
            RowOrder::Bits64(word) => std::slice::from_mut(word),
            RowOrder::Bits128(words) => words,
            RowOrder::Bits256(words) => words,
            _ => return None,
        };
        let index = unsafe { enum_bits::index(self.key, key) };
        let word = &mut words[index / 64];
        let mask = 1 << (index % 64);
        let new = *word & mask == 0;
        *word |= mask;
        Some(new)
    }

    /// Reservation belongs to the surrounding transactional operation.
    pub unsafe fn push(&mut self, entry: Entry) {
        if unsafe { self.insert_bit(entry.key) }.is_some() {
            return;
        }
        if self.order.is_none() && self.value.is_none() {
            let key = self.key;
            let packed = self.packed();
            // SAFETY: push receives a complete owned element after reservation.
            let Ok(()) = unsafe {
                self.init_reserved_row(|row, _| {
                    if packed {
                        write_scalar(row, entry.key, key);
                    } else {
                        ranges::store(row.cast(), entry.key, key);
                    }
                    Ok::<(), std::convert::Infallible>(())
                })
            };
            return;
        }
        assert!(self.len() < self.capacity());
        let index = self.vacant();
        if let Some(order) = self.order.linked_mut() {
            order.push();
        } else {
            self.data.truncate(index * self.stride);
            self.removed = false;
        }
        // Every hash row has at least two words, including the unused
        // value slot of a set. At exactly two there is no inline payload
        // to relocate or padding to clear. Initialize both before exposing
        // the new byte prefix, including when reusing a vacant row.
        if self.stride == size_of::<[u128; 2]>() {
            let start = index * self.stride;
            let end = start + self.stride;
            assert!(start <= self.data.len && end <= self.data.capacity);
            let value = if self.value.is_some() { entry.value } else { 0 };
            // SAFETY: hash rows are word-aligned, reserved and vacant.
            unsafe {
                self.data
                    .base()
                    .add(start)
                    .cast::<[u128; 2]>()
                    .write([entry.key, value]);
            }
            self.data.len = self.data.len.max(end);
            return;
        }
        if index == self.data.len() / self.stride {
            self.data.resize(self.data.len() + self.stride, 0);
        }
        unsafe {
            self.set(index, false, entry.key);
            self.set(index, true, entry.value);
        }
    }
    /// Insert a dense row at `index`, at most `len()`, moving the later rows
    /// up one row with a single `memmove`. Reservation belongs to the
    /// surrounding transactional operation.
    pub unsafe fn insert(&mut self, index: usize, entry: Entry) {
        assert!(self.order.is_none(), "only dense lists insert");
        let len = self.len();
        assert!(index <= len && len < self.capacity());
        // Extraction scratch is dead at this mutation, as for `push`.
        self.data.truncate(len * self.stride);
        self.removed = false;
        self.data.open_gap(index * self.stride, self.stride);
        self.relocate(index + 1);
        unsafe {
            self.set(index, false, entry.key);
        }
    }
    pub fn dense_view(&self) -> u128 {
        debug_assert!(self.order.is_none());
        self.data.base() as u128 | ((self.len() as u128) << 64)
    }
    /// The bytes of the live dense rows. A popped row can remain after them.
    pub fn dense_bytes(&self) -> &[u8] {
        debug_assert!(self.order.is_none());
        &self.data[..self.len() * self.stride]
    }
    /// Append dense rows of the same element type with no owned children
    /// or row-local payload to relocate. The caller reserved the capacity.
    pub fn extend_rows(&mut self, source: &[u8]) {
        assert!(self.order.is_none() && self.key.payload_bytes() == 0);
        assert!(source.len().is_multiple_of(self.stride));
        assert!(self.len() + source.len() / self.stride <= self.capacity());
        self.data.truncate(self.len() * self.stride);
        self.removed = false;
        self.data.extend_from_slice(source);
    }
    /// Whether these are hash rows without a removed entry among them.
    pub fn full_hash_rows(&self) -> bool {
        self.order.linked().is_some_and(Order::is_full)
    }
    /// Give these empty hash rows the rows, slots and insertion order of
    /// `source`, whose `full_hash_rows` holds and whose key and value types
    /// are the same, with no owned children or row-local payload to relocate.
    /// The caller reserved the capacity.
    pub fn copy_hash_rows(&mut self, source: &Self) {
        let payload = self.key.payload_bytes() + self.value.map_or(0, Type::payload_bytes);
        assert!(self.data.is_empty() && self.stride == source.stride && payload == 0);
        let (Some(order), Some(links)) = (self.order.linked_mut(), source.order.linked()) else {
            unreachable!("hash rows");
        };
        order.copy_from(links);
        self.data.extend_from_slice(&source.data);
    }
    pub fn clear(&mut self) {
        match &mut self.order {
            RowOrder::Bits64(word) => *word = 0,
            RowOrder::Bits128(words) => *words = [0; 2],
            RowOrder::Bits256(words) => *words = [0; 4],
            _ => {}
        }
        self.data.clear();
        self.removed = false;
        if let Some(order) = self.order.linked_mut() {
            order.clear();
        }
    }
    pub fn drain(&mut self) -> impl Iterator<Item = Entry> + '_ {
        let bits = self.bits().unwrap_or_default();
        if self.bits().is_some() {
            self.set_bits(bits.empty());
        }
        let count = self.len();
        let base = self.data.as_ptr();
        let stride = self.stride;
        let key = self.key;
        let value = self.value;
        let packed = self.packed();
        self.data.clear();
        self.removed = false;
        let dense = 0..if self.order.is_none() { count } else { 0 };
        let sparse = self
            .order
            .linked_mut()
            .map(Order::drain)
            .into_iter()
            .flatten();
        // The reserved buffer stays live and its trivially copied words remain
        // initialized. The returned iterator borrows self, preventing reallocation.
        dense
            .chain(sparse)
            .map(move |i| unsafe { read_row(base.add(i * stride), key, value, packed) })
            .chain(enum_bits::Indices(bits).map(move |i| Entry {
                key: enum_bits::value(key, i),
                value: 0,
            }))
    }
    pub unsafe fn append(&mut self, source: &mut Self) {
        for entry in source.iter() {
            unsafe {
                self.push(entry);
            }
        }
        source.clear();
    }
    /// The removed inline payload remains valid until the next mutation or drop.
    /// Native callers snapshot it before releasing or mutating this collection.
    pub unsafe fn remove(&mut self, index: usize) -> Entry {
        let entry = self.get(index);
        match &mut self.order {
            RowOrder::Bits64(word) => {
                *word &= !(1 << index);
                return entry;
            }
            RowOrder::Bits128(words) => {
                words[index / 64] &= !(1 << (index % 64));
                return entry;
            }
            RowOrder::Bits256(words) => {
                words[index / 64] &= !(1 << (index % 64));
                return entry;
            }
            _ => {}
        }
        if let Some(order) = self.order.linked_mut() {
            order.remove(index);
            return entry;
        }
        assert!(index < self.len());
        self.data.truncate(self.len() * self.stride);
        self.removed = true;
        // The tail's payload already occupies extraction scratch. No row moves,
        // so neither rotation nor address repair is needed.
        if index == self.len() {
            return entry;
        }
        let start = index * self.stride;
        // Rotation leaves every surviving row in order, and moves the extracted
        // row into existing storage at the end. This works for arbitrary layouts.
        self.data[start..].rotate_left(self.stride);
        self.relocate(index);
        let extracted = self.len() * self.stride;
        self.read_row(extracted / self.stride)
    }
    pub fn reverse(&mut self) {
        assert!(self.order.is_none(), "only dense lists reverse");
        for i in 0..self.len() / 2 {
            let j = self.len() - 1 - i;
            self.exchange_bytes(i, j);
        }
        self.relocate(0);
    }
    /// Exchange two dense rows of any layout without allocating.
    pub fn swap(&mut self, i: usize, j: usize) {
        assert!(self.order.is_none(), "only dense lists swap");
        assert!(i < self.len() && j < self.len());
        self.exchange(i, j, Relocation::of(self.key));
    }
    fn exchange(&mut self, i: usize, j: usize, relocation: Relocation) {
        if i == j {
            return;
        }
        self.exchange_bytes(i, j);
        // Each row is read again before the next exchange, so its inline
        // address must be valid immediately rather than after a final pass.
        let base = self.data.as_mut_ptr();
        for row in [i, j] {
            // SAFETY: both rows are in bounds and hold live values of `key`.
            unsafe { relocation.repair(base.add(row * self.stride).cast(), self.key) }
        }
    }
    fn exchange_bytes(&mut self, i: usize, j: usize) {
        let (i, j) = if i < j { (i, j) } else { (j, i) };
        let (left, right) = self.data.split_at_mut(j * self.stride);
        left[i * self.stride..(i + 1) * self.stride].swap_with_slice(&mut right[..self.stride]);
    }
    /// This dense list's live rows, for the sorts in [`sort`].
    pub(crate) fn dense_rows(&mut self) -> sort::Rows<'_> {
        assert!(self.order.is_none(), "only dense lists sort");
        let len = self.len();
        let packed = self.packed();
        sort::Rows::new(
            &mut self.data[..len * self.stride],
            self.stride,
            self.key,
            packed,
        )
    }
    /// Sort dense rows in place without allocating, as [`sort::Rows::sort_unstable_by`].
    #[cfg(test)]
    pub fn sort_unstable_by(&mut self, compare: impl FnMut(u128, u128) -> Ordering) {
        self.dense_rows().sort_unstable_by(compare);
    }
    /// Sort dense rows of any layout, as [`sort::Rows::sort_unstable_rows_by`].
    pub fn sort_unstable_rows_by(
        &mut self,
        compare: impl FnMut(&sort::Row, &sort::Row) -> Ordering,
    ) {
        self.dense_rows().sort_unstable_rows_by(compare);
    }
    /// Sort dense rows stably, as [`sort::Rows::sort_stable_rows_by`].
    pub fn sort_stable_rows_by(
        &mut self,
        compare: impl FnMut(&sort::Row, &sort::Row) -> Ordering,
    ) -> Result<(), memory::AllocError> {
        self.dense_rows().sort_stable_rows_by(compare)
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&Entry) -> bool) {
        if self.order.is_some() {
            let mut current = self.first();
            while let Some(index) = current {
                current = self.next(index);
                if !keep(&self.get(index)) {
                    // SAFETY: this is a live stable slot; the predicate has
                    // handled its ownership, and unlinking only changes links.
                    unsafe {
                        self.remove(index);
                    }
                }
            }
            return;
        }
        let mut target = 0;
        for source in 0..self.len() {
            if keep(&self.get(source)) {
                if source != target {
                    let start = source * self.stride;
                    self.data
                        .copy_within(start..start + self.stride, target * self.stride);
                }
                target += 1;
            }
        }
        self.data.truncate(target * self.stride);
        self.removed = false;
        self.relocate(0);
    }
}

#[derive(Clone)]
struct EntryIndices<I> {
    inner: I,
    remaining: usize,
}
impl<I: Iterator<Item = usize>> Iterator for EntryIndices<I> {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        let item = self.inner.next()?;
        self.remaining -= 1;
        Some(item)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}
impl<I: DoubleEndedIterator<Item = usize>> DoubleEndedIterator for EntryIndices<I> {
    fn next_back(&mut self) -> Option<usize> {
        let item = self.inner.next_back()?;
        self.remaining -= 1;
        Some(item)
    }
}
impl<I: Iterator<Item = usize>> ExactSizeIterator for EntryIndices<I> {}

/// How a moved row repairs the inline address in its value word, decided once
/// per sort instead of walking the descriptor on every exchange.
#[derive(Clone, Copy)]
enum Relocation {
    None,
    /// A record whose fields have no inline storage of their own.
    Flat,
    General,
}
/// Exchange two distinct or identical dense rows of `key` in place, as
/// [`Entries::swap`] does, for a slice view's rows (issue #729).
///
/// # Safety
/// `a` and `b` address live rows of `key`'s dense layout, `stride` bytes
/// each, in one list's storage, which the caller holds exclusively.
pub(crate) unsafe fn exchange_rows(a: *mut u8, b: *mut u8, stride: usize, key: &Type) {
    if a == b {
        return;
    }
    let relocation = Relocation::of(key);
    // SAFETY: distinct rows of one dense layout do not overlap.
    unsafe {
        std::ptr::swap_nonoverlapping(a, b, stride);
        for row in [a, b] {
            relocation.repair(row.cast(), key);
        }
    }
}

impl Relocation {
    /// Repair the inline address of the row moved into `slot`.
    unsafe fn repair(&self, slot: *mut u128, key: &Type) {
        // SAFETY: the caller passes a live row of `key`.
        unsafe {
            match self {
                Relocation::None => {}
                Relocation::Flat => ranges::relocate_flat(slot),
                Relocation::General => ranges::relocate(slot, key),
            }
        }
    }
    fn of(ty: &Type) -> Self {
        if ty.payload_bytes() == 0 {
            Self::None
        } else if ranges::flat_record(ty) {
            Self::Flat
        } else {
            Self::General
        }
    }
}
