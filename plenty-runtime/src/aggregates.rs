//! Rust-owned metadata and buffers behind a small, layout-stable native prefix.
use crate::collection_opcodes::*;
use crate::entries::sort::{Row, Rows};
use crate::entries::{Entries, Entry};
use crate::generators::{Generator, plenty_generator_resume};
use crate::memory::{self, AllocError, Header, plenty_release, plenty_retain};
use crate::ranges::{self, Range};
use crate::strings::{self, Text};
use allocator_owners::CopyDestination;
use buckets::{Buckets, KeyHash};
use std::cmp::Ordering;
use std::io::Write;

mod buckets;
mod byte_scan;
mod byte_storage;
mod bytes;
mod clist;
mod compress;
mod crypto;
mod crypto_advanced;
mod crypto_keys;
mod crypto_pbkdf2;
mod entry_error;
#[cfg(test)]
mod enum_set_tests;
pub(crate) mod executor_map;
pub(crate) mod executor_reduce;
mod file_lock;
mod filesystem;
#[cfg(test)]
mod hash_tests;
mod hashing;
pub(crate) mod net;
#[cfg(test)]
mod operand_tests;
mod own_text;
pub(crate) mod pool;
mod process;
mod readiness;
// Native selected-owner constructors; compiler bindings are still absent.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod allocator_owners;
#[cfg(test)]
mod record_tests;
#[cfg(test)]
mod removal_tests;
mod reserved_row;
mod scoped_io;
#[cfg(test)]
mod set_hash_tests;
#[cfg(plenty_runtime_sqlite)]
mod sqlite;
mod text_ranges;
pub(crate) mod text_views;
mod tls;
mod watch;

#[repr(C)]
pub(crate) struct Variant {
    pub(crate) name: &'static str,
    pub(crate) fields: &'static [&'static Type],
}
#[repr(C)]
pub(crate) struct Type {
    pub(crate) kind: u8,
    pub(crate) affine: bool,
    pub(crate) reflexive: bool,
    pub(crate) inline_range: bool,
    /// Extra owner-local payload bytes, excluding the ordinary 16-byte slot.
    pub(crate) inline_bytes: u32,
    pub(crate) key: Option<&'static Type>,
    pub(crate) value: Option<&'static Type>,
    pub(crate) name: &'static str,
    pub(crate) variants: &'static [Variant],
    /// A class's `__del__` adapter, which receives the instance's slot. For a
    /// box, the compiler's release of its content slot, if it emitted one
    /// (`codegen::box_release`).
    pub(crate) drop: Option<unsafe extern "C" fn(*mut u128)>,
    /// Set for a one-field class without `__del__`, whose values are its
    /// field's: the rest of this descriptor is the field's layout, and the
    /// wrapper names the field and links its own descriptor for formatting
    /// and the columnar-list schema. See book/src/proposals/flat-class-layout.md.
    pub(crate) wrapper: Option<&'static Variant>,
    /// Precomputed class release/relocation facts or enum payload move actions.
    pub(crate) plan: Option<&'static Plan>,
    /// A `@redacted` class or enum: rendering writes `name(@redacted)` and reads
    /// nothing from the value. See
    /// book/src/design/language/03-types/classes.md#redacted-types.
    pub(crate) redacted: bool,
    /// A `@storage` class that renders as its first field alone:
    /// `std.bytes.Bytes` prints as a byte literal and `std.alloc.FixedList`
    /// as a list. See book/src/design/stdlib/bytes.md#printing.
    pub(crate) transparent: bool,
    /// A standard Decimal record, whose key identity ignores trailing zeros.
    pub(crate) decimal_key: bool,
    /// For a transparent static collection of `std.alloc` whose rows are not
    /// a list's: [`KEYED_SET`], [`KEYED_DICT`] or [`KEYED_BYTES`]; otherwise
    /// zero. See [`render_keyed`] and [`keyed_equal`].
    pub(crate) keyed: u8,
    /// Whether `compare` also decides equality. `Duration` is a key type, so
    /// its equality stays structural and keyed operations run no Plenty code.
    pub(crate) replaces_equality: bool,
    /// Dropping a value does nothing, whichever variant it holds: the
    /// compiler's `!Ty::managed()`. Unlike [`Type::copies_as_bytes`], this
    /// also covers inline payloads, whose rows hold their own addresses.
    pub(crate) ownerless: bool,
    /// The adapter calling the type's `debug` method, which `print` and
    /// `str.repr` use for this type inside an aggregate. See
    /// book/src/design/facilities/01-builtins/formatting.md.
    pub(crate) debug: Option<Format>,
    /// The adapter calling the type's `display` method, which `print` uses
    /// for a top-level argument of this type.
    pub(crate) display: Option<Format>,
    /// Coherent unit spelling for Quantity, shared by every value of its type.
    /// Some("") denotes a dimensionless quantity; None an ordinary type.
    pub(crate) quantity: Option<&'static str>,
    /// Canonical values and variant offsets for a compiler-proven small domain.
    pub(crate) finite: Option<&'static Finite>,
    /// For a box, the compiler's destroy entry for plain boxes of this type,
    /// which passes this descriptor to [`plenty_box_destroy`]. A plain box
    /// keeps no descriptor word, so the entry its header holds is the only
    /// record of its content type (issue #814).
    pub(crate) destroy: Option<unsafe extern "C" fn(*mut Header)>,
    /// Homogeneous owner-local array layout; never a heap header.
    pub(crate) array: Option<&'static ArrayLayout>,
    /// Receives the value reference, result cell and literal's borrowed allocator.
    pub(crate) selected_debug: Option<unsafe extern "C" fn(*const u128, *mut u128, *const u128)>,
    /// The type's `__cmp__`, taking two borrowed values as 64-bit halves and
    /// returning -1, 0 or 1. It defines the order, and equality too under
    /// `replaces_equality`.
    pub(crate) compare: Option<Compare>,
}
type Compare = unsafe extern "C" fn(u64, u64, u64, u64) -> i64;
#[repr(C)]
pub(crate) struct ArrayLayout {
    pub(crate) len: usize,
    pub(crate) stride: usize,
    /// Nonzero for a `__Slots` store, the storage of a static collection:
    /// a 16-byte header whose low word counts live rows, then `len` rows
    /// laid out as a list's (each a value word and its payload, or a
    /// scalar's native bytes). Walks visit only the live rows: a removed
    /// row keeps a zero value word but stale payload bytes.
    pub(crate) rows: usize,
}
impl ArrayLayout {
    /// The bytes before the first element.
    pub(crate) fn header(&self) -> usize {
        if self.rows != 0 { 16 } else { 0 }
    }
    /// The bytes the array or store occupies, including any header.
    pub(crate) fn bytes(&self) -> usize {
        self.header() + self.len * self.stride
    }
}
/// Immutable finite-domain metadata emitted by `codegen::metadata::finite`.
#[repr(C)]
pub(crate) struct Finite {
    pub(crate) values: &'static [u128],
    pub(crate) offsets: &'static [u8],
}
/// A formatting adapter: it takes a reference to the value, as Plenty code
/// passes one, and stores the method's `Result[str, FormatError]`.
pub(crate) type Format = unsafe extern "C" fn(*const u128, *mut u128);
/// Class release/relocation facts and enum move actions from `codegen::metadata`.
#[repr(C)]
pub(crate) struct Plan {
    /// Word offsets, from the record's first byte, of the strings it owns,
    /// including those of flat class fields.
    pub(crate) strings: &'static [u32],
    /// Releasing the record only frees `strings`: it has no `__del__` at any
    /// depth and owns nothing else. Selected text can run a provider callback.
    pub(crate) only_strings: bool,
    /// The record holds no addresses into its own bytes, so moving them
    /// needs no repair.
    pub(crate) fixed: bool,
    /// Number of low discriminant bits in the high word of an inline enum.
    pub(crate) tag_bits: u8,
    /// The class has a destructor but no fields that need release.
    pub(crate) hook_only: bool,
    /// For an inline enum, index by tag. Nonnegative entries count raw
    /// bytes, -1 selects descriptor relocation, and -2 selects a nested enum.
    pub(crate) variant_copies: Option<&'static [i64]>,
}
const _: () = {
    assert!(size_of::<Type>() == 160);
    assert!(std::mem::offset_of!(Type, compare) == 152);
    assert!(std::mem::offset_of!(Type, selected_debug) == 144);
    assert!(std::mem::offset_of!(Type, finite) == 120);
    assert!(std::mem::offset_of!(Type, destroy) == 128);
    assert!(std::mem::offset_of!(Type, array) == 136);
    assert!(size_of::<ArrayLayout>() == 24);
    assert!(size_of::<Finite>() == 32);
    assert!(std::mem::offset_of!(Type, quantity) == 104);
    assert!(std::mem::offset_of!(Type, debug) == 88);
    assert!(std::mem::offset_of!(Type, display) == 96);
    assert!(std::mem::offset_of!(Type, plan) == 72);
    assert!(std::mem::offset_of!(Type, redacted) == 80);
    assert!(std::mem::offset_of!(Type, transparent) == 81);
    assert!(std::mem::offset_of!(Type, decimal_key) == 82);
    assert!(std::mem::offset_of!(Type, keyed) == 83);
    assert!(std::mem::offset_of!(Type, replaces_equality) == 84);
    assert!(std::mem::offset_of!(Type, ownerless) == 85);
    assert!(size_of::<Plan>() == 40);
    assert!(std::mem::offset_of!(Plan, variant_copies) == 24);
    assert!(std::mem::offset_of!(Plan, only_strings) == 16);
    assert!(std::mem::offset_of!(Plan, fixed) == 17);
    assert!(std::mem::offset_of!(Plan, tag_bits) == 18);
    assert!(std::mem::offset_of!(Plan, hook_only) == 19);
    assert!(std::mem::offset_of!(Type, key) == 8);
    assert!(std::mem::offset_of!(Type, name) == 24);
    assert!(std::mem::offset_of!(Type, variants) == 40);
    assert!(std::mem::offset_of!(Type, drop) == 56);
    assert!(std::mem::offset_of!(Type, wrapper) == 64);
    assert!(size_of::<Variant>() == 32);
};
const _: () = {
    use crate::list_layout::{BYTES, DESCRIPTOR, REMOVED, ROWS};
    assert!(std::mem::offset_of!(Collection, ty) == DESCRIPTOR as usize);
    // `Entries` checks its own field offsets; these add the owner header.
    assert!(std::mem::offset_of!(Collection, entries) == ROWS as usize);
    assert!(ROWS + 8 == BYTES && ROWS + 24 == REMOVED);
};
const _: () = {
    assert!(std::mem::offset_of!(Boxed, slot) == 16);
    assert!(std::mem::offset_of!(AdaptedBox, adapter) == 24);
    assert!(std::mem::offset_of!(AdaptedBox, slot) == 32);
};
impl Type {
    /// A plain string, whose bytes are its `print` spelling. A class over
    /// `str` formats as the class instead.
    fn raw_text(&self) -> bool {
        self.kind == b's' && self.wrapper.is_none() && !self.redacted
    }
    fn managed(&self) -> bool {
        self.kind == b'B'
            || matches!(
                self.kind,
                b's' | b'L'
                    | b'Q'
                    | b'S'
                    | b'D'
                    | b'E'
                    | b'C'
                    | b'a'
                    | b'G'
                    | b'F'
                    | b'A'
                    | b'I'
                    | b'M'
                    | b'U'
                    | b'X'
                    | b'Y'
                    | b'P'
                    | b'p'
                    | b'Z'
                    | b'K'
                    | b'O'
                    | b'W'
                    | b'J'
                    | b'j'
            )
    }
    /// True when `release_next` would only clear the slot: no heap owner,
    /// record, sum payload, closure environment or inline generator.
    fn owns_nothing(&self) -> bool {
        !self.managed() && self.kind != b'H'
    }
    /// Whether dropping a value of this type can be skipped.
    fn nothing_to_release(&self) -> bool {
        self.ownerless || self.owns_nothing()
    }
    /// As `nothing_to_release`, for the entries of this collection type.
    fn entries_own_nothing(&self) -> bool {
        self.key().nothing_to_release() && self.value.is_none_or(Type::nothing_to_release)
    }
    /// Whether duplicating a stored value of this type only duplicates its bytes.
    /// Inline payload rules this out, since the row holds its own address.
    /// Enums count as managed, so their variants are checked here.
    fn copies_as_bytes(&self) -> bool {
        self.payload_bytes() == 0
            && (self.owns_nothing()
                || self.kind == b'B'
                    && self
                        .variants
                        .iter()
                        .flat_map(|variant| variant.fields)
                        .all(|field| field.copies_as_bytes()))
    }
    /// A class record whose bytes can move without repair; see [`Plan::fixed`].
    pub(crate) fn fixed(&self) -> bool {
        self.plan.is_some_and(|plan| plan.fixed)
    }
    /// The strings a record of this class owns, when they are all it owns.
    fn only_strings(&self) -> Option<&'static [u32]> {
        self.plan
            .filter(|plan| plan.only_strings)
            .map(|plan| plan.strings)
    }
    fn key(&self) -> &'static Type {
        self.key.expect("collection key type")
    }
    fn value(&self) -> &Type {
        self.value.expect("dictionary value type")
    }
    pub(crate) fn tag(&self, value: u128) -> usize {
        let mask = (self.variants.len().next_power_of_two() - 1).max(1);
        (value >> 64) as usize & mask
    }
    /// The single field stored directly in an inline sum's payload word.
    pub(crate) fn payload(&self, value: u128) -> Option<&'static Type> {
        match self.variants[self.tag(value)].fields {
            [field] => Some(field),
            _ => None,
        }
    }
    /// The owner-local field storage of a class or a multi-field variant.
    pub(crate) fn record(&self, value: u128) -> Option<Record<'_>> {
        let fields = match self.kind {
            b'C' => Fields::Class(self.variants),
            b'a' => Fields::Array(
                self.key.expect("array element"),
                self.array.expect("array layout"),
            ),
            b'B' => match self.variants[self.tag(value)].fields {
                fields @ [_, _, ..] => Fields::Variant(fields),
                _ => return None,
            },
            _ => return None,
        };
        // Zero-width arrays still have their declared number of elements.
        // Their descriptor walk never dereferences storage, but Rust pointer
        // arithmetic and zero-length slices require a nonnull aligned base.
        let base = if self.kind == b'a' && self.logical_payload_bytes() == 0 {
            std::ptr::NonNull::<u128>::dangling().as_ptr()
        } else {
            value as u64 as *mut u128
        };
        let state = self.kind == b'C' && self.drop.is_some();
        (!base.is_null()).then_some(Record {
            fields,
            base,
            state,
        })
    }
    fn tag_bits(&self) -> u32 {
        self.variants.len().next_power_of_two().ilog2().max(1)
    }
    pub(crate) fn unpack(&self, value: u128) -> u128 {
        (value & u64::MAX as u128) | ((value >> (64 + self.tag_bits())) << 64)
    }
    pub(crate) fn pack(&self, value: u128, tag: usize) -> u128 {
        (value & u64::MAX as u128) | ((((value >> 64) << self.tag_bits()) | tag as u128) << 64)
    }
}
#[cfg(test)]
pub(crate) fn payload(value: u128) -> u128 {
    (value & u64::MAX as u128) | ((value >> 65) << 64)
}
pub(crate) fn wrap(value: u128, tag: u64) -> u128 {
    (value & u64::MAX as u128) | (((value >> 64) * 2 + tag as u128) << 64)
}

/// `Result[T, AllocError]` in its word layout.
fn fallible(value: Result<u128, AllocError>) -> u128 {
    match value {
        Ok(value) => wrap(value, 0),
        Err(error) => wrap(wrap(0, error as u64), 1),
    }
}

/// Where `Collection::locate` found a key, or where a miss would insert it.
/// `vacant` is the probed empty bucket, valid only while the table keeps
/// `table_len` buckets.
struct Slot {
    found: Option<usize>,
    hashed: bool,
    hash: u64,
    vacant: Option<usize>,
    table_len: usize,
}

#[repr(C)]
struct Collection {
    header: Header,
    ty: *const Type,
    entries: Entries,
    table: Buckets,
    /// The live row to resume after a heap child finishes destruction.
    drop_entry: Option<usize>,
}

#[derive(Clone, Copy)]
pub(crate) enum Fields<'a> {
    /// Class descriptors name each field as a one-field variant.
    Class(&'a [Variant]),
    Variant(&'a [&'static Type]),
    Array(&'static Type, &'a ArrayLayout),
}
/// Typed fields inside their owner's storage. Class scalars use their native
/// width and alignment. A field of a class, tuple or multi-field
/// variant whose type is an array or class record is flat instead: its bytes
/// sit at the field's offset, with no value word (see [`Type::flat_field`]). A class with `__del__` keeps one state
/// word before its fields: bit 0 marks a completed initializer, and the
/// remaining bits count observers, which borrow the instance through a
/// retained copy of its value word and must not run its destructor.
#[derive(Clone, Copy)]
pub(crate) struct Record<'a> {
    fields: Fields<'a>,
    /// The start of the storage, including any state word.
    base: *mut u128,
    state: bool,
}
impl Record<'_> {
    pub(crate) fn len(&self) -> usize {
        match self.fields {
            Fields::Class(fields) => fields.len(),
            Fields::Variant(fields) => fields.len(),
            // SAFETY: a store's header holds its live count.
            Fields::Array(_, layout) if layout.rows != 0 => unsafe {
                self.base.cast::<u64>().read() as usize
            },
            Fields::Array(_, layout) => layout.len,
        }
    }
    pub(crate) fn ty(&self, index: usize) -> &'static Type {
        match self.fields {
            Fields::Class(fields) => fields[index].fields[0],
            Fields::Variant(fields) => fields[index],
            Fields::Array(element, _) => element,
        }
    }
    /// Arrays have an exact byte stride. Records occupy whole words.
    pub(crate) fn bytes(&self) -> usize {
        if let Fields::Array(_, layout) = self.fields {
            return layout.bytes();
        }
        let mut layout = crate::record_layout::ClassLayout::new(self.state);
        for index in 0..self.len() {
            self.place(&mut layout, self.ty(index));
        }
        layout.bytes()
    }

    #[cfg(test)]
    pub(crate) fn words(&self) -> usize {
        self.bytes().div_ceil(16)
    }
    /// Class records, tuples and multi-field variants all store class fields
    /// with records flat.
    fn flat(&self, ty: &Type) -> bool {
        // A store's row keeps a value word even for a record, as a list's
        // row does, so a slice view reads it as one.
        !matches!(self.fields, Fields::Array(_, layout) if layout.rows != 0) && ty.flat_field()
    }
    /// Tuple and variant payloads keep their full slots. Only classes
    /// share the native scalar storage used by arrays and dense lists.
    fn place(
        &self,
        layout: &mut crate::record_layout::ClassLayout,
        ty: &'static Type,
    ) -> (usize, Option<&'static Type>) {
        let scalar = match self.fields {
            Fields::Class(_) => crate::entries::scalar_bytes(ty),
            _ => None,
        };
        let offset = layout.place(scalar, ty.field_words() * 16);
        (offset, scalar.map(|_| ty))
    }
    pub(crate) fn moved_to(&self, base: *mut u128) -> Self {
        Self { base, ..*self }
    }
    /// Visit fields in declaration order with one width lookup per field.
    /// Raw pointers avoid borrowing payloads that callers may move or release.
    pub(crate) fn slots(&self) -> impl Iterator<Item = (Field, &'static Type)> + Clone + '_ {
        let layout = crate::record_layout::ClassLayout::new(self.state);
        (0..self.len()).scan(layout, move |layout, index| {
            let ty = self.ty(index);
            let (offset, scalar) = match self.fields {
                Fields::Array(_, array) => (
                    array.header() + index * array.stride,
                    crate::entries::scalar_bytes(ty).map(|_| ty),
                ),
                _ => self.place(layout, ty),
            };
            // SAFETY: the owner reserves the record's full extent. Scalar
            // fields may be less than word-aligned and use typed accesses.
            let at = unsafe { self.base.byte_add(offset) };
            Some((
                Field {
                    at,
                    flat: self.flat(ty),
                    scalar,
                },
                ty,
            ))
        })
    }
    /// The field at `index`: constant time for an array record, a scan of
    /// the earlier fields otherwise.
    pub(crate) fn slot(&self, index: usize) -> Option<(Field, &'static Type)> {
        let Fields::Array(element, layout) = self.fields else {
            return self.slots().nth(index);
        };
        if index >= self.len() {
            return None;
        }
        // SAFETY: the row is within the store's live count.
        let at = unsafe {
            self.base
                .cast::<u8>()
                .add(layout.header() + index * layout.stride)
                .cast()
        };
        let scalar = crate::entries::scalar_bytes(element).map(|_| element);
        Some((
            Field {
                at,
                flat: self.flat(element),
                scalar,
            },
            element,
        ))
    }
    /// Initialize fields in source order. Roll back completed writes in
    /// reverse order if a later field fails, without running the record's
    /// destructor. No allocation is needed on either path.
    ///
    /// # Safety
    /// Each place is a distinct field of this live record. Reiterating the
    /// placement iterator must yield the same places, with no side effects.
    /// On success `init` transfers ownership to the field; on error it
    /// leaves no new owner there.
    unsafe fn try_initialize<E>(
        self,
        places: impl Iterator<Item = (Field, &'static Type)> + Clone,
        mut init: impl FnMut(Field, &'static Type) -> Result<(), E>,
    ) -> Result<(), E> {
        for (ordinal, (field, ty)) in places.clone().enumerate() {
            if let Err(error) = init(field, ty) {
                for index in (0..ordinal).rev() {
                    let (field, ty) = places.clone().nth(index).expect("initialized field");
                    unsafe { release(field.read(), ty) };
                }
                // A shallow-copy initializer can leave borrowed source bytes
                // in untouched fields. Clear them without running cleanup.
                for (field, ty) in self.slots() {
                    unsafe { field.clear(ty) };
                }
                return Err(error);
            }
        }
        Ok(())
    }

    /// The record's storage, as its slot would address it: a flat record has
    /// no slot, so this is the virtual slot just before its bytes, which is
    /// what a reference to the instance addresses.
    fn receiver(&self) -> *mut u128 {
        self.base.wrapping_sub(1)
    }
    fn state(&self) -> Option<*mut u64> {
        self.state.then_some(self.base.cast())
    }
    /// Return whether this owner must release the fields. Observers only consume
    /// their count; a live owner's hook is disarmed before calling user code.
    unsafe fn begin_release(&self, ty: &Type) -> bool {
        unsafe {
            if let Some(state) = self.state() {
                if *state >= 2 {
                    *state -= 2;
                    return false;
                }
                if *state & 1 != 0 {
                    *state = 0;
                    let hook = ty.drop.expect("class destructor");
                    let _caller = crate::CallerScope::save();
                    // `self` addresses the record through its (possibly
                    // virtual) slot; compiled code never reads or writes a
                    // class slot's word through a reference.
                    memory::with_nested_drops(|| hook(self.receiver()));
                }
                // A disarmed or partially initialized owner still needs its
                // managed fields released. Only skip a proven empty walk.
                return !ty.plan.is_some_and(|plan| plan.hook_only);
            }
            true
        }
    }
    /// Release the owned fields in declaration order. Inline fields finish
    /// immediately; heap fields join the destruction queue.
    unsafe fn release(&self) {
        for (field, ty) in self.slots() {
            unsafe { release(field.read(), ty) };
        }
    }
}

/// A field's place in its owner's record: a scalar, a slot or a flat record.
#[derive(Clone, Copy)]
pub(crate) struct Field {
    /// The first byte of the field. Only a slot may be accessed as a u128.
    pub(crate) at: *mut u128,
    pub(crate) flat: bool,
    pub(crate) scalar: Option<&'static Type>,
}
impl Field {
    /// The record of a flat field of class type `ty`, without the checks
    /// [`Type::record`] makes for a value word.
    pub(crate) fn record(self, ty: &'static Type) -> Record<'static> {
        debug_assert!(self.flat && ty.flat_field());
        Record {
            fields: if ty.kind == b'a' {
                Fields::Array(ty.key.expect("array element"), ty.array.unwrap())
            } else {
                Fields::Class(ty.variants)
            },
            base: self.at,
            state: ty.drop.is_some(),
        }
    }
    /// The field's value: a flat record's value is its address.
    pub(crate) unsafe fn read(self) -> u128 {
        if let Some(ty) = self.scalar {
            unsafe { crate::entries::read_scalar(self.at.cast(), ty) }
        } else if self.flat {
            self.at as u64 as u128
        } else {
            unsafe { self.at.read() }
        }
    }
    /// Store `value`, of type `ty`, whose inline payload is already in place.
    /// A flat field keeps no word, so only an empty value changes it: zero
    /// bytes own nothing.
    pub(crate) unsafe fn write(self, value: u128, ty: &Type) {
        unsafe {
            if let Some(ty) = self.scalar {
                crate::entries::write_scalar(self.at.cast(), value, ty);
            } else if !self.flat {
                self.at.write(value);
            } else if value == 0 {
                self.clear(ty);
            } else {
                debug_assert_eq!(value as u64, self.at as u64, "flat field moved");
            }
        }
    }
    /// Whether the field owns nothing: an empty slot, or a flat record whose
    /// bytes are all zero (moved out, or already released).
    pub(crate) unsafe fn is_clear(self, ty: &Type) -> bool {
        unsafe {
            if self.scalar.is_some() {
                self.read() == 0
            } else if self.flat {
                std::slice::from_raw_parts(self.at.cast::<u8>(), ty.logical_payload_bytes())
                    .iter()
                    .all(|word| *word == 0)
            } else {
                self.at.read() == 0
            }
        }
    }
    /// Leave the field empty.
    pub(crate) unsafe fn clear(self, ty: &Type) {
        unsafe {
            if let Some(ty) = self.scalar {
                crate::entries::write_scalar(self.at.cast(), 0, ty);
            } else if self.flat {
                self.at
                    .cast::<u8>()
                    .write_bytes(0, ty.logical_payload_bytes());
            } else {
                self.at.write(0);
            }
        }
    }
}

/// Boxes are the only heap records: recursive types reach themselves through
/// them. A plain box (`Box(value)` or `Shared(value)`) is its header and its
/// content: the header's destroy function is the box type's
/// [`Type::destroy`] entry, which supplies the descriptor (issue #814).
#[repr(C)]
struct Boxed {
    header: Header,
    slot: [u128; 0],
}
impl Boxed {
    /// The caller provides a fresh box with space for all fields of `content`.
    #[inline]
    unsafe fn begin(boxed: *mut Self, header: Header, content: &Type) -> Field {
        unsafe {
            boxed.write(Self { header, slot: [] });
            Self::content(boxed, content)
        }
    }

    /// The caller transfers the value to the fresh box, relocating its payload.
    #[inline(always)]
    unsafe fn initialize(boxed: *mut Self, header: Header, content: &Type, value: u128) {
        unsafe {
            let field = Self::begin(boxed, header, content);
            if !field.flat {
                ranges::store(field.at, value, content);
            } else if value as u64 == 0 {
                field.clear(content);
            } else {
                ranges::copy_payload(value, content, field.at.cast());
            }
        }
    }

    /// Where the content lives. A class with a record is stored flat at
    /// `slot`, without the value word that would only hold its address, so a
    /// reference to it names the header (issue #814); compiled code mirrors
    /// this with `Ty::flat_field`.
    unsafe fn content(boxed: *const Boxed, content: &Type) -> Field {
        unsafe {
            Field {
                at: std::ptr::addr_of!((*boxed).slot).cast::<u128>().cast_mut(),
                flat: content.flat_field(),
                scalar: None,
            }
        }
    }
}
/// A callable or protocol box. Its call sites read the adapter at byte 24
/// and pass the slot at byte 32 as a reference to content of a type they do
/// not know, so the content keeps its value word and the box its descriptor.
#[repr(C)]
struct AdaptedBox {
    header: Header,
    ty: *const Type,
    adapter: u64,
    slot: [u128; 0],
}
impl AdaptedBox {
    unsafe fn content(boxed: *const AdaptedBox) -> Field {
        unsafe {
            Field {
                at: std::ptr::addr_of!((*boxed).slot).cast::<u128>().cast_mut(),
                flat: false,
                scalar: None,
            }
        }
    }
}
impl Type {
    /// The destroy function of a plain box of this box type.
    fn box_destroy(&self) -> unsafe extern "C" fn(*mut Header) {
        self.destroy
            .unwrap_or_else(|| crate::fail("box descriptor without a destroy entry"))
    }
}

/// Move `value` into a new box. On failure the caller still owns `value`.
unsafe fn try_box_new(ty: &Type, value: u128) -> Result<*mut Boxed, AllocError> {
    let content = ty.key();
    // As in try_box_for, readers need only the initialized fields. Even
    // the empty box for a later store goes through Boxed::initialize.
    let boxed = memory::try_allocate_uninit::<Boxed, u128>(content.field_words())?;
    unsafe { Boxed::initialize(boxed, Header::new(ty.box_destroy()), content, value) };
    Ok(boxed)
}
/// Move `value` into a new callable or protocol box with `adapter`. On
/// failure the caller still owns `value`.
unsafe fn try_box_with(
    ty: &Type,
    value: u128,
    adapter: u64,
) -> Result<*mut AdaptedBox, AllocError> {
    let content = ty.key();
    // The store writes the value word and relocates its live payload.
    let boxed = memory::try_allocate_uninit::<AdaptedBox, u128>(content.slot_words())?;
    unsafe {
        boxed.write(AdaptedBox {
            header: Header::new(adapted_box_destroy),
            ty,
            adapter,
            slot: [],
        });
        ranges::store(AdaptedBox::content(boxed).at, value, content);
    }
    Ok(boxed)
}
/// Allocate a box whose content the caller stores; on failure, release
/// `value`, the content the box would have owned. The storage is not zeroed:
/// the caller's store writes a flat record's bytes, or the value word and the
/// payload bytes that word names, and every reader of a box's content
/// (release, copy, equality, printing, moving out) reads only those. A
/// local's stack slot relies on the same store into uninitialized storage.
unsafe fn try_box_for(ty: &Type, value: u128) -> u128 {
    let content = ty.key();
    match memory::try_allocate_uninit::<Boxed, u128>(content.field_words()) {
        Ok(boxed) => unsafe {
            boxed.write(Boxed {
                header: Header::new(ty.box_destroy()),
                slot: [],
            });
            wrap(boxed as u128, 0)
        },
        Err(error) => {
            unsafe { release(value, content) };
            wrap(wrap(0, error as u64), 1)
        }
    }
}
/// Destroy the plain box of box type `ty` at `header`; each box type's
/// compiled [`Type::destroy`] entry calls this with its own descriptor.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_box_destroy(header: *mut Header, ty: &'static Type) {
    unsafe {
        if release_box_content(header, ty, false) {
            memory::free::<Boxed, u128>(header.cast(), ty.key().field_words());
        }
    }
}

/// Return true only after all content is released. Allocator callbacks make
/// child release observable, so selected owners require the ordered walk.
unsafe fn release_box_content(header: *mut Header, ty: &'static Type, ordered: bool) -> bool {
    unsafe {
        let boxed = header.cast::<Boxed>();
        let content = ty.key();
        // The compiler's release of this content queues each owned child
        // through `plenty_release`, so this frame finishes before any child is
        // destroyed and the box can be freed now. It exists only for content
        // whose release runs no code, where the order is unobservable; see
        // "Box destruction" in book/src/design/toolchain/02-architecture/memory.md.
        if !ordered && let Some(release_content) = ty.drop {
            debug_assert_eq!(ty.kind, b'O');
            release_content(std::ptr::addr_of_mut!((*boxed).slot).cast());
        } else if let Some(child) = release_next_field(Boxed::content(boxed, content), content) {
            memory::continue_after(header, child);
            return false;
        }
        true
    }
}
unsafe extern "C" fn adapted_box_destroy(header: *mut Header) {
    unsafe {
        let boxed = header.cast::<AdaptedBox>();
        let content = (*(*boxed).ty).key();
        if let Some(child) = release_next_field(AdaptedBox::content(boxed), content) {
            memory::continue_after(header, child);
            return;
        }
        memory::free::<AdaptedBox, u128>(boxed, content.slot_words());
    }
}
/// Free a callable box whose content the caller has already moved out.
unsafe fn adapted_box_take(boxed: *mut AdaptedBox) {
    unsafe {
        let content = (*(*boxed).ty).key();
        AdaptedBox::content(boxed).clear(content);
        plenty_release(boxed.cast());
    }
}
/// Free a plain box of box type `ty` whose content the caller has already
/// moved out.
#[inline(always)]
unsafe fn box_take(boxed: *mut Boxed, ty: &Type) {
    unsafe {
        // A bulk box has no destroy callback to visit the moved slot.
        if (*boxed).header.destroy.is_none() {
            return;
        }
        let content = ty.key();
        Boxed::content(boxed, content).clear(content);
        plenty_release(boxed.cast());
    }
}

unsafe fn value_type<'a>(value: u128) -> &'a Type {
    // SAFETY: managed aggregates other than plain boxes have an immutable static
    // Type pointer at byte 16; callers pass a descriptor for a box.
    unsafe {
        &**(value as *const u8)
            .add(size_of::<Header>())
            .cast::<*const Type>()
    }
}
pub(crate) unsafe fn retain(value: u128, ty: &Type) {
    unsafe {
        if ty.kind == b'H' {
            crate::closures::retain(value as *mut u128);
        } else if let Some(record) = ty.record(value) {
            if let Some(state) = record.state() {
                *state += 2;
                return;
            }
            for (field, ty) in record.slots() {
                retain(field.read(), ty);
            }
        } else if ty.kind == b'B' {
            if let Some(t) = ty.payload(value) {
                retain(ty.unpack(value), t);
            }
        } else if matches!(ty.kind, b'C' | b'a') {
        } else if ty.managed() {
            plenty_retain(value as *mut Header);
        }
    }
}
pub(crate) unsafe fn release(value: u128, ty: &Type) {
    if ty.ownerless {
        return;
    }
    unsafe {
        if ty.kind == b'H' {
            crate::closures::release(value as *mut u128);
        } else if let Some(strings) = ty.only_strings()
            && value as u64 != 0
        {
            release_strings(value as u64 as *mut u128, strings);
        } else if let Some(record) = ty.record(value) {
            if record.begin_release(ty) {
                record.release();
            }
        } else if ty.kind == b'B' {
            if let Some(t) = ty.payload(value) {
                release(ty.unpack(value), t);
            }
        } else if ty.kind == b'G' && ty.inline_bytes != 0 {
            crate::generators::release_inline(value as *mut Generator);
        } else if ty.managed() {
            plenty_release(value as *mut Header);
        }
    }
}

/// Free the strings of a record at `base`; see [`Plan::only_strings`].
unsafe fn release_strings(base: *mut u128, strings: &[u32]) {
    for &word in strings {
        // SAFETY: the plan's offsets lie inside the record.
        let text = unsafe { base.add(word as usize).read() } as u64;
        // A moved-out field is clear.
        if text != 0 {
            unsafe { strings::release_text(text as *mut Text) };
        }
    }
}

/// As in release_next_fields, clear completed fields before returning a child
/// that may run user code. The parent resumes at the first still-live word.
unsafe fn release_next_string(base: *mut u128, strings: &[u32]) -> Option<*mut Header> {
    unsafe {
        for &word in strings {
            let text = base.add(word as usize).replace(0) as *mut Text;
            if !strings::release_plain(text) {
                return Some(text.cast());
            }
        }
        None
    }
}

/// Consume inline storage up to its next heap owner, leaving the remaining
/// fields live for the enclosing heap object's next destruction callback.
/// Cleared slots and the class initializer bit remember completed work without
/// allocating a traversal stack. Recursion follows only finite inline layouts;
/// every heap edge returns to the intrusive queue before descending further.
/// A slot whose type owns nothing is not cleared: revisiting it is harmless.
pub(crate) unsafe fn release_next(slot: *mut u128, ty: &Type) -> Option<*mut Header> {
    if ty.ownerless {
        return None;
    }
    unsafe {
        let value = slot.read();
        if value == 0 {
            return None;
        }
        if ty.kind == b'H' {
            let environment = value as *mut u128;
            let descriptor = &**environment.cast::<*const Type>();
            let fields = descriptor.variants[0].fields;
            let mut capture =
                environment.add(1 + fields.iter().map(|t| t.slot_words()).sum::<usize>());
            for field in fields.iter().rev() {
                capture = capture.sub(field.slot_words());
                if let Some(child) = release_next(capture, field) {
                    return Some(child);
                }
            }
        } else if let Some(strings) = ty.only_strings()
            && value as u64 != 0
        {
            if let Some(child) = release_next_string(value as u64 as *mut u128, strings) {
                return Some(child);
            }
        } else if let Some(record) = ty.record(value) {
            if !record.begin_release(ty) {
                slot.write(0);
                return None;
            }
            if let Some(child) = release_next_fields(record) {
                return Some(child);
            }
        } else if ty.kind == b'B' {
            if let Some(payload_type) = ty.payload(value) {
                let mut payload = ty.unpack(value);
                let child = release_next(&mut payload, payload_type);
                slot.write(ty.pack(payload, ty.tag(value)));
                if child.is_some() {
                    return child;
                }
            }
        } else if ty.kind == b'G' && ty.inline_bytes != 0 {
            crate::generators::release_inline(value as *mut Generator);
        } else if ty.kind == b's' {
            slot.write(0);
            return (!strings::release_plain(value as *mut Text)).then_some(value as *mut Header);
        } else if ty.managed() {
            slot.write(0);
            return Some(value as *mut Header);
        }
        slot.write(0);
        None
    }
}

/// `release_next` for each field of a record.
unsafe fn release_next_fields(record: Record<'_>) -> Option<*mut Header> {
    unsafe {
        for (field, ty) in record.slots() {
            // A walk resumes from the first field after each heap child, so
            // `release_next_field` skips finished flat records.
            if let Some(child) = release_next_field(field, ty) {
                return Some(child);
            }
        }
        None
    }
}

/// `release_next` for one field. A flat record's progress is recorded in its
/// own fields, which are cleared as they finish: a record of zero bytes owns
/// nothing, so a finished one is skipped without descending into it.
unsafe fn release_next_field(field: Field, ty: &'static Type) -> Option<*mut Header> {
    if ty.ownerless {
        return None;
    }
    unsafe {
        // Dense scalar elements have no owners and reserve only their declared
        // width, so the generic 128-bit slot release must not touch them.
        if field.scalar.is_some() {
            field.clear(ty);
            return None;
        }
        if !field.flat {
            return release_next(field.at, ty);
        }
        if field.is_clear(ty) {
            return None;
        }
        if let Some(strings) = ty.only_strings() {
            if let Some(child) = release_next_string(field.at, strings) {
                return Some(child);
            }
            field.clear(ty);
            return None;
        }
        let nested = field.record(ty);
        if nested.begin_release(ty) {
            let child = release_next_fields(nested);
            if child.is_none() {
                // Inline payload bytes outlive their slots' words.
                field.clear(ty);
            }
            child
        } else {
            // Observer consumed or destructor-only cleanup complete.
            field.clear(ty);
            None
        }
    }
}

fn try_collection_new(ty: &'static Type, capacity: usize) -> Result<*mut Collection, AllocError> {
    let mut collection = Collection {
        header: Header::new(collection_destroy),
        ty,
        entries: if ty.kind == b'L' {
            Entries::new(ty.key(), ty.value)
        } else if ty.kind == b'S' && crate::entries::enum_bits::eligible(ty.key()) {
            Entries::enum_set(ty.key())
        } else {
            Entries::ordered(ty.key(), ty.value)
        },
        table: Buckets::new(),
        drop_entry: None,
    };
    // Validate and reserve before publishing an owner. Until the header is
    // allocated, ordinary Rust drops reclaim these empty buffers on any error.
    // No payloads exist yet and no user destructor can run on a partial object.
    if capacity != 0 {
        unsafe { collection.try_reserve(capacity)? };
    }
    // The following write initializes the complete header before publication.
    let pointer = memory::try_allocate_uninit::<Collection, u8>(0)?;
    unsafe {
        pointer.write(collection);
    }
    Ok(pointer)
}
unsafe extern "C" fn collection_destroy(header: *mut Header) {
    unsafe {
        if release_collection_content(header) {
            memory::free::<Collection, u8>(header.cast(), 0);
        }
    }
}
unsafe fn release_collection_content(header: *mut Header) -> bool {
    unsafe {
        let c = header.cast::<Collection>();
        let ty = &*(*c).ty;
        // Entries that own nothing need no per-row release; skipping the walk
        // avoids touching every row before the buffers are freed.
        let mut entry = if (*c).entries.bits().is_some() || ty.entries_own_nothing() {
            None
        } else {
            (*c).drop_entry.or_else(|| (*c).entries.indices().next())
        };
        while let Some(index) = entry {
            (*c).drop_entry = Some(index);
            if let Some(child) = release_next((*c).entries.slot(index, false), ty.key()) {
                memory::continue_after(header, child);
                return false;
            }
            if let Some(value) = ty.value
                && let Some(child) = release_next((*c).entries.slot(index, true), value)
            {
                memory::continue_after(header, child);
                return false;
            }
            entry = if ty.kind == b'L' {
                (index + 1 < (*c).entries.len()).then_some(index + 1)
            } else {
                (*c).entries.next(index)
            };
        }
        std::ptr::drop_in_place(c);
        true
    }
}
/// Build the endpoint pair directly in the caller's two-slot tuple storage.
pub(crate) unsafe fn channel_new(
    result: &'static Type,
    capacity: usize,
    storage: *mut u128,
) -> u128 {
    debug_assert!(capacity > 0);
    unsafe {
        let pair = result.variants[0].fields[0];
        match crate::channels::create(pair.variants[0].fields[0].key(), capacity) {
            Ok((sender, receiver)) => {
                storage.write(sender);
                storage.add(1).write(receiver);
                wrap(pair.pack(storage as u128, 0), 0)
            }
            Err(error) => wrap(wrap(0, error as u64), 1),
        }
    }
}
pub(crate) fn index(index: i64, len: usize, site: *const crate::Site) -> usize {
    checked_index(index, len).unwrap_or_else(|| out_of_bounds(index, len, site))
}

/// Reports the index as written, before negative-index normalization.
#[cold]
pub(crate) fn out_of_bounds(index: i64, len: usize, site: *const crate::Site) -> ! {
    crate::fail_kind_at(
        crate::actor_heap::TrapKind::Index,
        site,
        format_args!("index out of bounds: index {index}, length {len}"),
    )
}

/// Python-style forward slice bounds, without overflow at extreme signed inputs.
pub(crate) fn slice_bounds(start: i64, stop: i64, len: usize) -> std::ops::Range<usize> {
    let normalize = |index: i64| {
        let index = index as i128;
        let index = if index < 0 {
            len as i128 + index
        } else {
            index
        };
        index.clamp(0, len as i128) as usize
    };
    let start = normalize(start);
    start..normalize(stop).max(start)
}

/// The positions `[start:stop:step]` selects from `len` elements: the first
/// position, then `count` positions `step` apart. This is CPython's
/// `PySlice_AdjustIndices`: a negative bound counts from the end, and an
/// out-of-range bound clamps to just before the first element or just after
/// the last in the step's direction. `flags` says which bounds were written
/// (`SLICE_START`, `SLICE_STOP`). Wide arithmetic keeps extreme bounds exact.
pub(crate) fn slice_positions(
    len: usize,
    start: i64,
    stop: i64,
    step: i64,
    flags: i64,
) -> (usize, i64, usize) {
    assert!(step != 0, "slice step cannot be zero");
    let len = len as i128;
    let forward = step > 0;
    let (low, high) = if forward { (0, len) } else { (-1, len - 1) };
    let adjust = |bound: i64| {
        let bound = bound as i128;
        if bound < 0 {
            (bound + len).max(low)
        } else {
            bound.min(high)
        }
    };
    let first = if flags & SLICE_START != 0 {
        adjust(start)
    } else if forward {
        0
    } else {
        len - 1
    };
    let end = if flags & SLICE_STOP != 0 {
        adjust(stop)
    } else if forward {
        len
    } else {
        -1
    };
    // Both distances fit in `u64`, so the division stays narrow.
    let stride = step.unsigned_abs();
    let count = if forward && first < end {
        (end - first - 1) as u64 / stride + 1
    } else if !forward && end < first {
        (first - end - 1) as u64 / stride + 1
    } else {
        0
    };
    if count == 0 {
        return (0, step, 0);
    }
    (first as usize, step, count as usize)
}

/// As for element access, plus the position just past the last element.
fn insertion_index(index: i64, len: usize) -> Option<usize> {
    if index as i128 == len as i128 {
        Some(len)
    } else {
        checked_index(index, len)
    }
}

/// The `k`th position of a non-empty slice from `slice_positions`.
pub(crate) fn slice_position(first: usize, step: i64, k: usize) -> usize {
    (first as i128 + k as i128 * step as i128) as usize
}

pub(crate) fn checked_index(index: i64, len: usize) -> Option<usize> {
    let i = if index < 0 {
        index as i128 + len as i128
    } else {
        index as i128
    };
    (i >= 0 && i < len as i128).then_some(i as usize)
}
#[cfg(test)]
thread_local! {
    /// Key hashes computed on this thread, so tests can check how often an
    /// operation hashes (issue #748).
    static HASHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Full key lookups, excluding placement after a table rebuild.
    static PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
unsafe fn hash(value: u128, ty: &Type) -> u64 {
    #[cfg(test)]
    HASHES.with(|count| count.set(count.get() + 1));
    // SAFETY: the caller supplies a live key matching its descriptor.
    unsafe { hashing::hash(value, ty) }
}
impl Collection {
    fn ty(&self) -> &Type {
        unsafe { &*self.ty }
    }
    fn len(&self) -> usize {
        self.entries.len()
    }
    unsafe fn bucket(&self, key: u128) -> usize {
        unsafe { self.probe(key, hash(key, self.ty().key())) }
    }
    /// The bucket holding `key`, or the empty bucket that ends its probe.
    /// `hash` must be `hash(key, ...)`; callers that insert after a miss pass
    /// the same hash to `vacant_bucket` instead of hashing the key again.
    /// Keys are compared only where the bucket's stored hash bits match.
    #[inline]
    unsafe fn probe(&self, key: u128, hash: u64) -> usize {
        #[cfg(test)]
        PROBES.with(|count| count.set(count.get() + 1));
        // A text key is one word in an ordinary row. Deciding that once
        // keeps `key`'s storage dispatch and the general `equal` out of the
        // candidate loop (issue #931).
        if matches!(self.ty().key().kind, b's' | b'y') {
            unsafe { self.probe_text(key as u64, hash) }
        } else {
            unsafe { self.probe_general(key, hash) }
        }
    }
    #[inline(never)]
    unsafe fn probe_general(&self, key: u128, hash: u64) -> usize {
        let key_ty = self.ty().key();
        self.table.probe(hash, |entry| unsafe {
            equal(self.entries.key(entry), key, key_ty)
        })
    }
    /// `probe` for a text key. The first candidate with the key's hash bits
    /// is nearly always the key, and an equal word is the same inline text
    /// or the same object. Any other candidate continues in
    /// `probe_text_bytes`, so this loop calls nothing and keeps no frame.
    #[inline(never)]
    unsafe fn probe_text(&self, key: u64, hash: u64) -> usize {
        let mut candidate = key;
        let bucket = self.table.probe(hash, |entry| {
            candidate = self.entries.key_word(entry);
            true
        });
        if candidate == key {
            bucket
        } else {
            unsafe { self.probe_text_bytes(key, hash, bucket, candidate) }
        }
    }
    /// Where a text key's probe first stops, and the key word and value
    /// slot of the row there unless the bucket is empty.
    #[inline(always)]
    fn first_candidate(&self, hash: u64) -> (usize, Option<(u64, *mut u128)>) {
        let mut candidate = None;
        let bucket = self.table.probe(hash, |entry| {
            candidate = Some(self.entries.text_row(entry));
            true
        });
        (bucket, candidate)
    }
    /// `probe_text` once `bucket`'s `candidate` is another word than `key`:
    /// a heap text, or a literal against an inline text, may still hold the
    /// same bytes.
    #[inline(never)]
    unsafe fn probe_text_bytes(&self, key: u64, hash: u64, bucket: usize, candidate: u64) -> usize {
        let text = |word: u64| word as usize as *const Text;
        if unsafe { strings::equal(text(candidate), text(key)) } {
            bucket
        } else {
            unsafe { self.probe_text_rest(key, hash, bucket) }
        }
    }
    /// The rare remainder of a text probe: `bucket` holds the key's hash bits
    /// for a different key.
    #[inline(never)]
    unsafe fn probe_text_rest(&self, key: u64, hash: u64, bucket: usize) -> usize {
        let text = |word: u64| word as usize as *const Text;
        self.table
            .probe_from(self.table.after(bucket), hash, |entry| unsafe {
                strings::equal(text(self.entries.key_word(entry)), text(key))
            })
    }
    /// Both str and bytes store Text words and use the same byte hash.
    /// The key word must stay local while reading inline bytes from it.
    unsafe fn probe_bytes(&self, bytes: &[u8], hash: u64) -> Option<usize> {
        (!self.table.is_empty()).then(|| {
            self.table.probe(hash, |entry| {
                let key = self.entries.key_word(entry) as usize as *const Text;
                unsafe { strings::bytes(&key) == bytes }
            })
        })
    }

    unsafe fn find_view(&self, view: u128) -> Option<usize> {
        let bytes = unsafe { byte_storage::view_bytes(view) };
        let bucket = unsafe { self.probe_bytes(bytes, hashing::hash_text_bytes(bytes)) }?;
        self.table.entry(bucket)
    }

    unsafe fn find(&self, key: u128) -> Option<usize> {
        if let Some(found) = unsafe { self.entries.find_bitset(key) } {
            return found;
        }
        if self.table.is_empty() {
            None
        } else {
            self.table.entry(unsafe { self.bucket(key) })
        }
    }
    /// `find` given the known bits of `key`'s hash. Hashes only when they do
    /// not suffice for this table, leaving the whole hash in `known` for the
    /// caller's next table (issue #817).
    unsafe fn find_known(&self, key: u128, known: &mut KeyHash) -> Option<usize> {
        if let Some(found) = unsafe { self.entries.find_bitset(key) } {
            return found;
        }
        if self.table.is_empty() {
            None
        } else {
            let hash = unsafe { self.hash_for(key, known) };
            self.table.entry(unsafe { self.probe(key, hash) })
        }
    }
    /// A hash of `key` this table can probe with: `known`, or the whole hash
    /// when `known` lacks bits this table needs.
    unsafe fn hash_for(&self, key: u128, known: &mut KeyHash) -> u64 {
        if !self.table.accepts(*known) {
            *known = KeyHash::full(unsafe { hash(key, self.ty().key()) });
        }
        known.bits
    }
    /// Copy members of `source` selected by `keep(key, known hash)` into this
    /// new set, whose capacity covers them, in `source` order. With `record`,
    /// each hashed row's unused value slot keeps the known hash for
    /// `index_members`; the table serves meanwhile as scratch holding
    /// `source`'s stored bits by entry slot, when it is long enough.
    unsafe fn try_push_members(
        &mut self,
        source: &Collection,
        destination: CopyDestination<'_>,
        record: bool,
        mut keep: impl FnMut(u128, &mut KeyHash) -> bool,
    ) -> Result<(), AllocError> {
        unsafe {
            let key_ty = (*self.ty).key();
            let record = record && self.entries.bits().is_none();
            let scratch = record
                && source.entries.bits().is_none()
                && self.table.index_by_slot(&source.table);
            let shift = source.table.shift_bits();
            for slot in source.entries.indices() {
                let key = source.entries.key(slot);
                let mut known = if scratch {
                    self.table.slot_hash(slot, shift)
                } else {
                    KeyHash::UNKNOWN
                };
                if !keep(key, &mut known) {
                    continue;
                }
                if self.entries.bits().is_some() {
                    // A bitset member is a bit; it hashes nothing.
                    self.try_insert(key, 0)?;
                    continue;
                }
                let row = self.entries.vacant();
                if destination.rebuild(key_ty) {
                    // Copy into the destination row before duplicating its
                    // fields: affine records must never share inline storage.
                    self.entries.push(Entry { key, value: 0 });
                    let slot = self.entries.slot(row, false);
                    let mut copy = slot.read();
                    let copied = try_copy_into(&mut copy, key_ty, destination);
                    slot.write(copy);
                    if let Err(error) = copied {
                        // The scratch table holds `source`'s references;
                        // empty it before the caller destroys this set.
                        if scratch {
                            self.table.clear();
                        }
                        return Err(error);
                    }
                } else {
                    retain(key, key_ty);
                    self.entries.push(Entry { key, value: 0 });
                }
                if record {
                    self.entries.slot(row, true).write(known.to_word());
                }
            }
            if scratch {
                self.table.clear();
            }
            Ok(())
        }
    }
    /// Copy the rows, insertion order and index of `source` into this new
    /// collection, whose capacity covers them, as blocks. Returns false,
    /// writing nothing, when each entry needs its own copy: keys or values
    /// that own something or hold inline payload, removed entries in
    /// `source`, enum bitsets, or a set built from a dictionary's keys.
    unsafe fn copy_blocks(&mut self, source: &Collection) -> bool {
        let ty = self.ty();
        if ty.kind != source.ty().kind
            || !source.entries.full_hash_rows()
            || !ty.key().copies_as_bytes()
            || !ty.value.is_none_or(Type::copies_as_bytes)
        {
            return false;
        }
        self.entries.copy_hash_rows(&source.entries);
        if self.table.len() == source.table.len() {
            self.table.copy_from(&source.table);
        } else {
            // `source` has spare buckets, and a shorter table needs more bits
            // of each hash than they store.
            for slot in 0..source.len() {
                let key = source.entries.key(slot);
                // SAFETY: a live key of the collection's key type.
                let hash = unsafe { hash(key, source.ty().key()) };
                self.table.insert_unique(hash, slot);
            }
        }
        true
    }
    /// Index the rows `try_push_members` recorded into the empty table, and
    /// clear their value slots.
    unsafe fn index_members(&mut self) {
        if self.entries.bits().is_some() || self.table.is_empty() {
            return;
        }
        let mut current = self.entries.first();
        while let Some(row) = current {
            current = self.entries.next(row);
            let slot = self.entries.slot(row, true);
            // SAFETY: `try_push_members` wrote this row's value slot.
            let mut known = KeyHash::from_word(unsafe { slot.read() });
            unsafe { slot.write(0) };
            let hash = unsafe { self.hash_for(self.entries.get(row).key, &mut known) };
            self.table.insert_unique(hash, row);
        }
    }
    /// `intersection_update` (`common`) or `difference_update` of this hashed
    /// set with a borrowed set-like `other`, allocating nothing.
    unsafe fn retain_members(&mut self, other: &Collection, common: bool) {
        unsafe {
            let ty = &*self.ty;
            if self.entries.bits().is_some() {
                // A bitset target against a hashed key view.
                self.entries.retain(|entry| {
                    if other.find(entry.key).is_some() == common {
                        true
                    } else {
                        release(entry.key, ty.key());
                        false
                    }
                });
                return;
            }
            // Decide in bucket order, so each member's stored hash bits
            // probe `other`, and repair the index in place (issue #817).
            // The unused value slot of a set row marks a removal, so
            // removed members still drop in insertion order.
            let Collection { entries, table, .. } = self;
            let indexed = table.retain(|slot, mut known| {
                let keep = other
                    .find_known(entries.get(slot).key, &mut known)
                    .is_some()
                    == common;
                entries.slot(slot, true).write(u128::from(!keep));
                keep
            });
            let mut current = entries.first();
            while let Some(slot) = current {
                current = entries.next(slot);
                let mark = entries.slot(slot, true);
                if mark.read() != 0 {
                    mark.write(0);
                    release(entries.get(slot).key, ty.key());
                    entries.remove(slot);
                }
            }
            if !indexed {
                // Without stored home bits, reinsert the unique survivors
                // by hash; reinsertion compares no keys.
                table.clear();
                for index in entries.indices() {
                    table.insert_unique(hash(entries.get(index).key, ty.key()), index);
                }
            }
        }
    }
    /// Reserve all buffers before publishing a new hash index. On error,
    /// logical contents and the old index remain intact; capacity may change.
    unsafe fn try_reserve(&mut self, additional: usize) -> Result<(), AllocError> {
        let needed = self
            .entries
            .len()
            .checked_add(additional)
            .filter(|n| *n <= i64::MAX as usize)
            .ok_or(AllocError::CapacityOverflow)?;
        memory::checked_capacity::<Entry>(needed)?;
        if self.entries.bits().is_some() {
            return Ok(());
        }
        let table_size = if self.ty().kind != b'L' && needed > self.table.len() / 2 {
            Buckets::size_for(needed)?
        } else {
            0
        };
        let mut table = Buckets::new();
        if table_size != 0 {
            table = Buckets::try_with_len(table_size, self.entries.allocator())?;
        }
        self.entries.try_reserve(additional)?;
        if table_size != 0 {
            // Stored hash bits usually suffice (see `Buckets`). Otherwise
            // hashing legal keys (integers, bool, str) never allocates or
            // calls user code. All existing keys are unique.
            if !self.table.rehash_into(&mut table) {
                for i in self.entries.indices() {
                    let entry = self.entries.get(i);
                    table.insert_unique(unsafe { hash(entry.key, self.ty().key()) }, i);
                }
            }
            self.table = table;
        }
        Ok(())
    }

    #[cfg(test)]
    unsafe fn insert(&mut self, key: u128, value: u128) {
        unsafe { self.try_adopt(key, value) }.expect("collection allocation failed");
    }

    /// Source ownership transfers only after reservation. On error the caller
    /// still owns both unchanged collections and handles source cleanup.
    unsafe fn try_extend(&mut self, source: &mut Collection) -> Result<(), AllocError> {
        unsafe {
            self.try_reserve(source.entries.len())?;
        }
        unsafe {
            self.entries.append(&mut source.entries);
        }
        Ok(())
    }

    /// Count missing keys before reserving. No logical update or payload cleanup
    /// occurs until entry, order, and bucket capacity are available. The
    /// consumed source's index becomes scratch: each reference moves to the
    /// index of its entry slot, so its stored hash bits are available in source
    /// order, and each key is hashed at most once (issue #817). On error the
    /// source keeps its entries but no index; the caller drops it.
    unsafe fn try_update(&mut self, source: &mut Collection) -> Result<(), AllocError> {
        if let (Some(left), Some(right)) = (self.entries.bits(), source.entries.bits()) {
            self.entries.set_bits(left | right);
            source.entries.clear();
            return Ok(());
        }
        unsafe {
            let ty = &*self.ty;
            let scratch = !source.table.is_empty();
            let shift = source.table.shift_bits();
            if scratch {
                source.table.sort_by_slot();
            }
            // Counting probes this table before it grows. When its tags need
            // more bits than the source stored, keep the whole hash counting
            // computes in place of the stored bits.
            let whole = scratch
                && !self.table.is_empty()
                && !self.table.accepts(KeyHash { bits: 0, shift });
            let stored = |table: &Buckets, slot| {
                if scratch && !whole {
                    table.slot_hash(slot, shift)
                } else {
                    KeyHash::UNKNOWN
                }
            };
            let mut additional = 0;
            for slot in source.entries.indices() {
                let mut hash = stored(&source.table, slot);
                if self
                    .find_known(source.entries.get(slot).key, &mut hash)
                    .is_none()
                {
                    additional += 1;
                }
                if whole {
                    source.table.set_slot_hash(slot, hash.bits);
                }
            }
            if let Err(error) = self.try_reserve(additional) {
                source.table.clear();
                return Err(error);
            }
            for slot in source.entries.indices() {
                let entry = source.entries.get(slot);
                let mut hash = if scratch && whole {
                    KeyHash::full(source.table.slot_word(slot))
                } else {
                    stored(&source.table, slot)
                };
                // `additional` reserved a table unless every key is present.
                let key_hash = self.hash_for(entry.key, &mut hash);
                let bucket = self.probe(entry.key, key_hash);
                if let Some(index) = self.table.entry(bucket) {
                    // An inline value lives in the row, so release it before
                    // its storage is overwritten.
                    if let Some(value_type) = ty.value {
                        release(self.entries.get(index).value, value_type);
                    }
                    self.entries.set(index, true, entry.value);
                    release(entry.key, ty.key());
                } else {
                    self.table.set(bucket, key_hash, self.entries.vacant());
                    self.entries.push(entry);
                }
            }
            source.table.clear();
            source.entries.clear();
            Ok(())
        }
    }

    /// Store borrowed copyable operands and adopt affine ones, which move
    /// in. A failed insertion drops what it adopted; borrowed operands stay
    /// with the caller.
    unsafe fn try_insert(&mut self, key: u128, value: u128) -> Result<(), AllocError> {
        unsafe {
            // The descriptor is static; reading it does not borrow `self`.
            let ty = &*self.ty;
            let key_ty = ty.key();
            let value_ty = ty.value;
            if !key_ty.affine {
                retain(key, key_ty);
            }
            if let Some(ty) = value_ty.filter(|ty| !ty.affine) {
                retain(value, ty);
            }
            let stored = self.try_store(key, value);
            if stored.is_err() {
                release(key, key_ty);
                if let Some(ty) = value_ty {
                    release(value, ty);
                }
            }
            stored.map(|_| ())
        }
    }
    /// Store owned operands, as generated code passes them: a copyable
    /// operand's count, whether its read moved or copied it, becomes the
    /// table's (issue #762). A failed insertion drops both operands once.
    unsafe fn try_adopt(&mut self, key: u128, value: u128) -> Result<bool, AllocError> {
        unsafe {
            let stored = self.try_store(key, value);
            if stored.is_err() {
                let ty = &*self.ty;
                release(key, ty.key());
                if let Some(ty) = ty.value {
                    release(value, ty);
                }
            }
            stored
        }
    }
    /// `list.insert`: store the owned element at `index`, an insertion
    /// position already checked against the length, shifting later rows with
    /// one move. Growth is geometric, as for `append`; a failed reservation
    /// drops the element once and leaves the list unchanged (issue #798).
    unsafe fn try_insert_at(&mut self, index: usize, key: u128) -> Result<(), AllocError> {
        unsafe {
            if let Err(error) = self.try_reserve_one() {
                release(key, self.ty().key());
                return Err(error);
            }
            self.entries.insert(index, Entry { key, value: 0 });
            Ok(())
        }
    }
    /// Insert owned operands without adjusting their ownership.
    unsafe fn try_store(&mut self, key: u128, value: u128) -> Result<bool, AllocError> {
        unsafe {
            if self.ty().kind == b'L' {
                self.try_reserve_one()?;
                self.entries.push(Entry { key, value });
                return Ok(true);
            }
            if let Some(new) = self.entries.insert_bit(key) {
                return Ok(new);
            }
            let slot = self.locate(key);
            if let Some(i) = slot.found {
                if let Some(ty) = &self.ty().value {
                    release(self.entries.get(i).value, ty);
                }
                release(key, self.ty().key());
                self.entries.set(i, true, value);
                return Ok(false);
            }
            self.try_add(key, value, slot).map(|_| true)
        }
    }
    /// `try_store` without `try_reserve`, for `FixedSet` and `FixedDict`,
    /// whose constructors reserved every row and bucket they may fill:
    /// whether `key` was new. Running out of reserved room traps, since
    /// growing would break their promise of no allocation after construction.
    unsafe fn store_within(&mut self, key: u128, value: u128) -> bool {
        unsafe {
            if let Some(new) = self.entries.insert_bit(key) {
                return new;
            }
            let slot = self.locate(key);
            if let Some(i) = slot.found {
                if let Some(ty) = &self.ty().value {
                    release(self.entries.get(i).value, ty);
                }
                release(key, self.ty().key());
                self.entries.set(i, true, value);
                return false;
            }
            // The load limit `try_reserve` keeps: at most half the buckets.
            let len = self.entries.len();
            if len >= self.entries.capacity() || (slot.hashed && len + 1 > self.table.len() / 2) {
                crate::fail("fixed collection: insert beyond its reserved storage");
            }
            if slot.hashed {
                // A nonempty table, so `locate` probed to the empty bucket.
                let bucket = slot.vacant.unwrap_or_else(|| self.table.vacant(slot.hash));
                self.table.set(bucket, slot.hash, self.entries.vacant());
            }
            self.entries.push(Entry { key, value });
            true
        }
    }
    /// `dict.get_or_insert`: the row of `key` and whether it was present. A
    /// miss inserts the owned `key` and `value` as `try_adopt` does, adjusting
    /// no reference counts (issues #748, #762). A hit keeps the stored entry
    /// and drops the affine operands; generated code releases the copyable
    /// ones, which it does inline for less than this generic release costs.
    unsafe fn try_get_or_insert(
        &mut self,
        key: u128,
        value: u128,
    ) -> Result<(usize, bool), AllocError> {
        unsafe {
            let ty = &*self.ty;
            let key_ty = ty.key();
            // `locate`, with the hit kept in registers: a returned `Slot`
            // is seven words of stores that only a miss reads (issue #931).
            let hashed = ty.kind != b'L';
            let hash = if hashed { hash(key, key_ty) } else { 0 };
            if hashed && !self.table.is_empty() {
                let bucket = self.probe(key, hash);
                self.try_settle(key, value, hash, bucket)
            } else {
                self.try_add_missing(key, value, hashed, hash, None)
                    .map(|i| (i, false))
            }
        }
    }
    /// `try_get_or_insert` once `key`, with `hash`, has probed to `bucket`.
    unsafe fn try_settle(
        &mut self,
        key: u128,
        value: u128,
        hash: u64,
        bucket: usize,
    ) -> Result<(usize, bool), AllocError> {
        unsafe {
            let ty = &*self.ty;
            let (key_ty, value_ty) = (ty.key(), ty.value.expect("dictionary value"));
            if let Some(i) = self.table.entry(bucket) {
                if key_ty.affine {
                    release(key, key_ty);
                }
                if value_ty.affine {
                    release(value, value_ty);
                }
                return Ok((i, true));
            }
            self.try_add_missing(key, value, true, hash, Some(bucket))
                .map(|i| (i, false))
        }
    }
    /// The Result words of `get_or_insert`: the value slot's address, with
    /// the high word `GET_OR_INSERT_HIT` on a hit.
    fn get_or_insert_result(&mut self, settled: Result<(usize, bool), AllocError>) -> u128 {
        match settled {
            Ok((position, hit)) => {
                let flag = if hit {
                    (GET_OR_INSERT_HIT as u128) << 64
                } else {
                    0
                };
                wrap(self.entries.slot(position, true) as u128, 0) | flag
            }
            Err(error) => wrap(wrap(0, error as u64), 1),
        }
    }
    /// The miss of `try_get_or_insert`, out of line so the hit does not
    /// carry its frame.
    #[inline(never)]
    unsafe fn try_add_missing(
        &mut self,
        key: u128,
        value: u128,
        hashed: bool,
        hash: u64,
        vacant: Option<usize>,
    ) -> Result<usize, AllocError> {
        unsafe {
            let slot = Slot {
                found: None,
                hashed,
                hash,
                vacant,
                table_len: self.table.len(),
            };
            let added = self.try_add(key, value, slot);
            if added.is_err() {
                let ty = &*self.ty;
                release(key, ty.key());
                release(value, ty.value.expect("dictionary value"));
            }
            added
        }
    }
    /// Hash `key` once and find its row, or the empty bucket a miss would
    /// fill. Not for bit-row sets.
    unsafe fn locate(&self, key: u128) -> Slot {
        unsafe {
            let hashed = self.ty().kind != b'L';
            let hash = if hashed {
                hash(key, self.ty().key())
            } else {
                0
            };
            let mut slot = Slot {
                found: None,
                hashed,
                hash,
                vacant: None,
                table_len: self.table.len(),
            };
            if hashed && !self.table.is_empty() {
                let bucket = self.probe(key, hash);
                slot.found = self.table.entry(bucket);
                slot.vacant = Some(bucket);
            }
            slot
        }
    }
    /// Geometric growth only on insertion. Explicit reserve stays exact.
    /// For hash rows, capacity includes the order links, but buckets can
    /// reach their load limit sooner (e.g. after a partial reservation).
    unsafe fn try_reserve_one(&mut self) -> Result<(), AllocError> {
        let list = self.ty().kind == b'L';
        if list && self.entries.spare_dense_row() {
            return Ok(());
        }
        let len = self.entries.len();
        let additional = if len == self.entries.capacity() {
            len.max(4)
                .min((isize::MAX as usize / self.entries.row_bytes()).saturating_sub(len))
                .max(1)
        } else if !list && len < self.table.len() / 2 {
            // Each hash row occupies at least one full Entry.
            return Ok(());
        } else {
            1
        };
        unsafe { self.try_reserve(additional) }
    }
    /// Append owned operands for a key `locate` missed, and return the row.
    unsafe fn try_add(&mut self, key: u128, value: u128, slot: Slot) -> Result<usize, AllocError> {
        unsafe {
            self.try_reserve_one()?;
            if slot.hashed {
                // Reservation either leaves the table untouched, keeping the
                // probed bucket empty, or rebuilds it strictly larger.
                let bucket = match slot.vacant {
                    Some(bucket) if self.table.len() == slot.table_len => bucket,
                    _ => self.table.vacant(slot.hash),
                };
                self.table.set(bucket, slot.hash, self.entries.vacant());
            }
            let index = self.entries.vacant();
            self.entries.push(Entry { key, value });
            Ok(index)
        }
    }
    /// Unlink the stable entry slot and repair only its linear-probe cluster.
    /// Dictionary payload owners are transferred, never retained or released.
    /// Sets have a zero payload; Some(0) still distinguishes removal from a miss.
    unsafe fn remove(&mut self, key: u128) -> Option<u128> {
        unsafe {
            if self.entries.bits().is_some() {
                let index = self.find(key)?;
                self.entries.remove(index);
                return Some(0);
            }
            if self.table.is_empty() {
                return None;
            }
            let hole = self.bucket(key);
            let index = self.table.entry(hole)?;
            let entry = self.entries.remove(index);
            // The descriptor is static; reading it does not borrow `self`.
            let key_ty = (*self.ty).key();
            let entries = &self.entries;
            self.table
                .remove(hole, |slot| hash(entries.get(slot).key, key_ty));
            release(entry.key, key_ty);
            Some(entry.value)
        }
    }

    /// `set.pop()`: unlink the most recently inserted member and transfer its
    /// owner to the caller, like `remove` without the release. The newest row
    /// is found in O(1), and re-adding the member restores its slot and order.
    unsafe fn pop_member(&mut self) -> Option<u128> {
        unsafe {
            let index = self.entries.indices().next_back()?;
            if self.entries.bits().is_some() {
                return Some(self.entries.remove(index).key);
            }
            let key_ty = (*self.ty).key();
            // Probe by row identity: the row is known, so no key comparison.
            let hole = self
                .table
                .probe(hash(self.entries.get(index).key, key_ty), |slot| {
                    slot == index
                });
            debug_assert_eq!(self.table.entry(hole), Some(index));
            let entry = self.entries.remove(index);
            let entries = &self.entries;
            self.table
                .remove(hole, |slot| hash(entries.get(slot).key, key_ty));
            Some(entry.key)
        }
    }

    unsafe fn at(&self, index: usize) -> u128 {
        unsafe {
            let slot = if self.ty().kind == b'L' {
                index
            } else {
                self.entries.indices().nth(index).expect("entry index")
            };
            let value = self.entries.get(slot).key;
            retain(value, self.ty().key());
            value
        }
    }
}

/// `dict.get_or_insert`: Ok(the value slot's address) or Err(AllocError). A
/// hit sets the high word to `GET_OR_INSERT_HIT`.
unsafe fn get_or_insert(reference: *const u128, key: u128, value: u128) -> u128 {
    unsafe {
        let c = &mut *(*reference as *mut Collection);
        let settled = c.try_get_or_insert(key, value);
        c.get_or_insert_result(settled)
    }
}

/// `get_or_insert` with its operands and result words in registers, for
/// generated code (issue #931).
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_dict_get_or_insert(
    reference: *const u128,
    key_low: u64,
    key_high: u64,
    value_low: u64,
    value_high: u64,
) -> byte_storage::Words {
    let word = |low: u64, high: u64| u128::from(high) << 64 | u128::from(low);
    // SAFETY: generated code passes a live exclusive dictionary reference
    // and owned operands of its key and value types.
    let result = unsafe {
        get_or_insert(
            reference,
            word(key_low, key_high),
            word(value_low, value_high),
        )
    };
    byte_storage::Words::new(result)
}

/// `plenty_dict_get_or_insert` for a `str` key and a value type that is not
/// affine: the key's kind is known, and its form selects the path with a
/// tail call, so neither path carries the other's frame (issue #931).
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_dict_get_or_insert_text(
    reference: *const u128,
    key: u64,
    value_low: u64,
    value_high: u64,
) -> byte_storage::Words {
    // SAFETY: generated code passes a live exclusive dictionary reference
    // and owned operands of its key and value types.
    unsafe {
        if strings::is_inline(key as usize as *const Text) {
            get_or_insert_inline_text(reference, key, value_low, value_high)
        } else {
            get_or_insert_heap_text(reference, key, value_low, value_high)
        }
    }
}

/// `plenty_dict_get_or_insert_text` for an inline key. A first candidate
/// holding the same word is a hit answered here with no call: the hash of
/// at most seven bytes and the probe are inline.
#[inline(never)]
unsafe extern "C" fn get_or_insert_inline_text(
    reference: *const u128,
    key: u64,
    value_low: u64,
    value_high: u64,
) -> byte_storage::Words {
    // SAFETY: forwarded from `plenty_dict_get_or_insert_text`.
    unsafe {
        let c = &*(*reference as *const Collection);
        if !c.table.is_empty()
            && let Some(hash) = hashing::inline_text(key)
        {
            #[cfg(test)]
            HASHES.with(|count| count.set(count.get() + 1));
            let (bucket, candidate) = c.first_candidate(hash);
            if let Some((candidate, slot)) = candidate
                && candidate == key
            {
                return byte_storage::Words(slot as u64, GET_OR_INSERT_HIT as u64);
            }
            return get_or_insert_text_probed(reference, key, value_low, value_high, hash, bucket);
        }
        get_or_insert_text(reference, key, value_low, value_high)
    }
}

/// `get_or_insert_inline_text` after its probe stopped at `bucket`: empty,
/// or holding another word with the key's hash bits.
#[inline(never)]
unsafe extern "C" fn get_or_insert_text_probed(
    reference: *const u128,
    key: u64,
    value_low: u64,
    value_high: u64,
    hash: u64,
    bucket: usize,
) -> byte_storage::Words {
    // SAFETY: forwarded from `plenty_dict_get_or_insert_text`.
    let result = unsafe {
        let c = &mut *(*reference as *mut Collection);
        let bucket = match c.table.entry(bucket) {
            Some(entry) => c.probe_text_bytes(key, hash, bucket, c.entries.key_word(entry)),
            None => bucket,
        };
        let value = u128::from(value_high) << 64 | u128::from(value_low);
        let settled = c.try_settle(u128::from(key), value, hash, bucket);
        c.get_or_insert_result(settled)
    };
    byte_storage::Words::new(result)
}

/// `plenty_dict_get_or_insert_text` for a heap or literal key. A first
/// candidate that is the same object, or another heap text with the same
/// bytes, is a hit answered here with no call: the hash, the probe and the
/// comparison are inline (issue #931).
#[inline(never)]
unsafe extern "C" fn get_or_insert_heap_text(
    reference: *const u128,
    key: u64,
    value_low: u64,
    value_high: u64,
) -> byte_storage::Words {
    // SAFETY: forwarded from `plenty_dict_get_or_insert_text`.
    unsafe {
        let c = &*(*reference as *const Collection);
        let text = key as usize as *const Text;
        if !c.table.is_empty()
            && let Some(hash) = hashing::heap_text(text)
        {
            #[cfg(test)]
            HASHES.with(|count| count.set(count.get() + 1));
            let (bucket, candidate) = c.first_candidate(hash);
            if let Some((candidate, slot)) = candidate
                && (candidate == key || {
                    let candidate = candidate as usize as *const Text;
                    // A literal key may equal an inline candidate; that
                    // comparison is left to the probed path.
                    !strings::is_inline(candidate) && strings::heap_bytes_equal(candidate, text)
                })
            {
                return byte_storage::Words(slot as u64, GET_OR_INSERT_HIT as u64);
            }
            return get_or_insert_text_probed(reference, key, value_low, value_high, hash, bucket);
        }
        get_or_insert_text(reference, key, value_low, value_high)
    }
}

/// `plenty_dict_get_or_insert_text` for an empty table or the first hash of
/// the process: `try_get_or_insert` without the dispatch on the key's kind.
#[inline(never)]
unsafe extern "C" fn get_or_insert_text(
    reference: *const u128,
    key: u64,
    value_low: u64,
    value_high: u64,
) -> byte_storage::Words {
    let value = u128::from(value_high) << 64 | u128::from(value_low);
    // SAFETY: forwarded from `plenty_dict_get_or_insert_text`.
    let result = unsafe {
        let c = &mut *(*reference as *mut Collection);
        #[cfg(test)]
        HASHES.with(|count| count.set(count.get() + 1));
        let hash = hashing::hash_text(key as usize as *const Text);
        let settled = if c.table.is_empty() {
            c.try_add_missing(u128::from(key), value, true, hash, None)
                .map(|i| (i, false))
        } else {
            let bucket = c.probe_text(key, hash);
            c.try_settle(u128::from(key), value, hash, bucket)
        };
        c.get_or_insert_result(settled)
    };
    byte_storage::Words::new(result)
}

/// `dict[str, V].get_or_insert_bytes(source, default)` (issue #949): the
/// words of `Result[&mut V, DataError]`, with the high word
/// `GET_OR_INSERT_HIT` on a hit. The key's bytes are hashed and compared in
/// place; a `str` is built from them only on a miss.
///
/// A first candidate holding the same bytes is a hit answered here with no
/// call. Stored keys are valid UTF-8, so bytes equal to one need no
/// validation. The caller keeps the default on a hit and releases it.
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_dict_get_or_insert_bytes(
    reference: *const u128,
    address: *const u8,
    count: u64,
    value_low: u64,
    value_high: u64,
) -> byte_storage::Words {
    // SAFETY: generated code passes a live exclusive dictionary reference
    // with `str` keys, a view its loan keeps in place, and an owned default.
    unsafe {
        let c = &*(*reference as *const Collection);
        let bytes = byte_storage::view_bytes(address as usize as u128 | u128::from(count) << 64);
        if !c.table.is_empty()
            && let Some(hash) = hashing::text_bytes(bytes)
        {
            #[cfg(test)]
            HASHES.with(|count| count.set(count.get() + 1));
            let (_, candidate) = c.first_candidate(hash);
            if let Some((candidate, slot)) = candidate {
                let text = candidate as usize as *const Text;
                // A stored literal of at most seven bytes is not inline and
                // an inline key never equals longer bytes; both are left to
                // the probed path.
                let same = if bytes.len() <= strings::INLINE_MAX {
                    candidate == strings::pack(bytes) as usize as u64
                } else {
                    !strings::is_inline(text)
                        && strings::bytes_equal(strings::heap_bytes(text), bytes)
                };
                if same {
                    return byte_storage::Words(slot as u64, GET_OR_INSERT_HIT as u64);
                }
            }
            return get_or_insert_bytes_probed(
                reference, address, count, value_low, value_high, hash,
            );
        }
        get_or_insert_bytes_unhashed(reference, address, count, value_low, value_high)
    }
}

/// `plenty_dict_get_or_insert_bytes` for an empty table or the first hash of
/// the process.
#[inline(never)]
unsafe extern "C" fn get_or_insert_bytes_unhashed(
    reference: *const u128,
    address: *const u8,
    count: u64,
    value_low: u64,
    value_high: u64,
) -> byte_storage::Words {
    // SAFETY: forwarded from `plenty_dict_get_or_insert_bytes`.
    unsafe {
        #[cfg(test)]
        HASHES.with(|count| count.set(count.get() + 1));
        let bytes = byte_storage::view_bytes(address as usize as u128 | u128::from(count) << 64);
        let hash = hashing::hash_text_bytes(bytes);
        get_or_insert_bytes_probed(reference, address, count, value_low, value_high, hash)
    }
}

/// `plenty_dict_get_or_insert_bytes` when the first candidate did not answer:
/// the whole probe by byte comparison, then the miss. A miss validates the
/// bytes before anything is stored: invalid UTF-8 returns
/// `DataError.InvalidUtf8` and a failed key or row allocation returns
/// `DataError.Allocation`, both with the default dropped and the dictionary
/// unchanged.
#[inline(never)]
unsafe extern "C" fn get_or_insert_bytes_probed(
    reference: *const u128,
    address: *const u8,
    count: u64,
    value_low: u64,
    value_high: u64,
    hash: u64,
) -> byte_storage::Words {
    // SAFETY: forwarded from `plenty_dict_get_or_insert_bytes`.
    let result = unsafe {
        let c = &mut *(*reference as *mut Collection);
        let bytes = byte_storage::view_bytes(address as usize as u128 | u128::from(count) << 64);
        let value = u128::from(value_high) << 64 | u128::from(value_low);
        let bucket = c.probe_bytes(bytes, hash);
        if let Some(position) = bucket.and_then(|bucket| c.table.entry(bucket)) {
            wrap(c.entries.slot(position, true) as u128, 0) | (GET_OR_INSERT_HIT as u128) << 64
        } else {
            let allocation = |error: AllocError| wrap(wrap(wrap(0, error as u64), 1), 1);
            match strings::try_from_utf8(bytes) {
                Some(Ok(key)) => {
                    // A failed insert releases the new key and the default.
                    match c.try_add_missing(key as usize as u128, value, true, hash, bucket) {
                        Ok(position) => wrap(c.entries.slot(position, true) as u128, 0),
                        Err(error) => allocation(error),
                    }
                }
                invalid_or_failed => {
                    release(value, c.ty().value.expect("dictionary value"));
                    match invalid_or_failed {
                        Some(Err(error)) => allocation(error),
                        // DataError.InvalidUtf8 is variant 0 with no payload.
                        _ => wrap(wrap(0, 0), 1),
                    }
                }
            }
        }
    };
    byte_storage::Words::new(result)
}

/// The `@storage` class whose layout `ty` has: the class itself, or the
/// innermost class of a chain of one-field wrappers whose descriptors carry
/// their field's layout.
fn storage_layout(ty: &Type) -> Option<&Type> {
    let mut ty = ty;
    // Wrapper chains are as deep as the frontend's nesting limit of 64.
    for _ in 0..64 {
        if ty.transparent {
            return Some(ty);
        }
        ty = ty.wrapper?.fields[0];
    }
    None
}

/// Decode a referenced value (`b'r'`) into the `u128` representation `equal`,
/// `order`, and `render` expect for `target`.
///
/// # Safety
/// `value` is a live shared reference descriptor for `target`.
unsafe fn deref_value(value: u128, target: &Type) -> u128 {
    unsafe {
        if crate::entries::scalar_bytes(target).is_some() {
            return crate::entries::read_scalar(value as u64 as *const u8, target);
        }
        if target.flat_field() {
            return value as u64 as u128 + 16;
        }
        let slot = (value as u64 as *const u128).read();
        let shift = (value >> 64) as u32;
        let tags = (slot >> 64).checked_shr(shift).unwrap_or(0);
        (slot & u64::MAX as u128) | (tags << 64)
    }
}

/// Structural equality. Every value has one owner, so traversal is bounded by
/// the value's own size; nothing is shared except immutable strings.
unsafe fn equal(a: u128, b: u128, ty: &Type) -> bool {
    if ty.replaces_equality
        && let Some(compare) = ty.compare
    {
        // SAFETY: both are live values of `ty`, whose hook this is.
        return unsafe { user_order(compare, a, b) }.is_eq();
    }
    unsafe {
        if a == b && ty.reflexive {
            return true;
        }
        match ty.kind {
            b'1' | b'5' | b'b' => a as u8 == b as u8,
            b'2' | b'6' => a as u16 == b as u16,
            b'3' | b'7' => a as u32 == b as u32,
            b'4' | b'8' => a as u64 == b as u64,
            b'C' if ty.decimal_key => hashing::decimal_key(a, ty) == hashing::decimal_key(b, ty),
            b'B' | b'C' | b'a' => {
                if ty.kind == b'B' && ty.tag(a) != ty.tag(b) {
                    return false;
                }
                match (ty.record(a), ty.record(b)) {
                    (Some(left), Some(right)) if ty.keyed != 0 => {
                        keyed_equal(left, right, ty.keyed)
                    }
                    // A `@storage` value is its elements: a FixedList's
                    // capacity is not part of its equality, as with `==`.
                    // A wrapper has the inner class's layout, so a static
                    // set or dictionary inside one still compares as keyed.
                    // A class that wraps one store alone, such as
                    // `StaticList`, is described as that store: its record
                    // is the rows, which the arm below compares.
                    (Some(left), Some(right))
                        if ty.kind != b'a' && storage_layout(ty).is_some() =>
                    {
                        let keyed = storage_layout(ty).map_or(0, |inner| inner.keyed);
                        if keyed != 0 {
                            keyed_equal(left, right, keyed)
                        } else {
                            left.slots()
                                .zip(right.slots())
                                .take(1)
                                .all(|((a, ty), (b, _))| equal(a.read(), b.read(), ty))
                        }
                    }
                    // Stores of one type can hold different live counts.
                    (Some(left), Some(right)) => {
                        left.len() == right.len()
                            && left
                                .slots()
                                .zip(right.slots())
                                .all(|((a, ty), (b, _))| equal(a.read(), b.read(), ty))
                    }
                    (None, None) if ty.kind != b'B' => true,
                    (None, None) => ty
                        .payload(a)
                        .is_none_or(|t| equal(ty.unpack(a), ty.unpack(b), t)),
                    _ => false,
                }
            }
            b'f' => f32::from_bits(a as u32) == f32::from_bits(b as u32),
            b'd' => f64::from_bits(a as u64) == f64::from_bits(b as u64),
            b's' | b'y' => strings::equal(a as *const Text, b as *const Text),
            b'U' => byte_storage::equal(a, b),
            b'Q' => clist::equal(a, b, ty),
            b'O' | b'W' => {
                let content = ty.key();
                let read = |boxed: u128| Boxed::content(boxed as *const Boxed, content).read();
                equal(read(a), read(b), content)
            }
            b'R' => {
                let (a, b) = (&*(a as *const Range), &*(b as *const Range));
                a.len == b.len
                    && (a.len == 0 || (a.start == b.start && (a.len == 1 || a.step == b.step)))
            }
            b'L' | b'S' | b'D' => {
                let (a, b) = (&*(a as *const Collection), &*(b as *const Collection));
                if let (Some(left), Some(right)) = (a.entries.bits(), b.entries.bits()) {
                    return left == right;
                }
                if a.len() != b.len() {
                    return false;
                }
                for (i, entry) in a.entries.iter().enumerate() {
                    if ty.kind == b'L' {
                        if !equal(entry.key, b.entries.get(i).key, ty.key()) {
                            return false;
                        }
                    } else {
                        let Some(j) = b.find(entry.key) else {
                            return false;
                        };
                        if ty.kind == b'D'
                            && !equal(entry.value, b.entries.get(j).value, ty.value())
                        {
                            return false;
                        }
                    }
                }
                true
            }
            b't' => text_views::text(a) == text_views::text(b),
            b'T' => {
                let bytes = |v: u128| match (v >> 64) as usize {
                    0 => &[][..],
                    count => std::slice::from_raw_parts(v as u64 as *const u8, count),
                };
                bytes(a) == bytes(b)
            }
            b'V' => {
                let count = (a >> 64) as usize;
                if count != (b >> 64) as usize {
                    return false;
                }
                let element = ty.key();
                let stride = crate::list_layout::row_bytes(
                    element.kind,
                    element.inline_bytes as usize,
                    element.has_inline_range(),
                );
                let (left, right) = (a as u64 as *const u8, b as u64 as *const u8);
                for i in 0..count {
                    let va = crate::entries::dense_element(left.add(i * stride), element);
                    let vb = crate::entries::dense_element(right.add(i * stride), element);
                    if !equal(va, vb, element) {
                        return false;
                    }
                }
                true
            }
            b'r' => equal(deref_value(a, ty.key()), deref_value(b, ty.key()), ty.key()),
            _ => a == b,
        }
    }
}
/// The order a type's `__cmp__` gives two borrowed values.
///
/// # Safety
/// `a` and `b` are live values of the type whose descriptor holds `compare`.
unsafe fn user_order(compare: Compare, a: u128, b: u128) -> Ordering {
    // The hook is user code, which may leave its own site in the context.
    let _caller = crate::CallerScope::save();
    // SAFETY: forwarded from the caller.
    unsafe { compare(a as u64, (a >> 64) as u64, b as u64, (b >> 64) as u64) }.cmp(&0)
}

/// Whether ordering values of `ty` can call a `__cmp__`, whose answers may be
/// inconsistent.
fn user_ordered(ty: &Type) -> bool {
    ty.compare.is_some()
        || (ty.kind == b'B'
            && ty
                .variants
                .iter()
                .any(|variant| variant.fields.iter().any(|field| user_ordered(field))))
}

/// The total order `sort` uses, defined for integers, floats, strings, types
/// with a `__cmp__`, and tuples of those. Built-in values that compare equal are indistinguishable apart from
/// NaN payloads, so an unstable sort has one observable result.
unsafe fn compare(a: u128, b: u128, ty: &Type) -> Ordering {
    // SAFETY: forwarded from the caller.
    unsafe { order::<true>(a, b, ty) }.unwrap_or(Ordering::Equal)
}

/// The order tuple operators use: lexicographic over the components' ordinary
/// comparisons, as Rust's tuple `PartialOrd` is (issue #616). Signed zeros are
/// equal, and the first unordered component, a NaN, makes the tuples unordered.
unsafe fn partial_compare(a: u128, b: u128, ty: &Type) -> Option<Ordering> {
    // SAFETY: forwarded from the caller.
    unsafe { order::<false>(a, b, ty) }
}

/// Lexicographic order of two values of `ty`; `TOTAL` selects sorting's float
/// order, under which the result is never `None`.
unsafe fn order<const TOTAL: bool>(a: u128, b: u128, ty: &Type) -> Option<Ordering> {
    if let Some(compare) = ty.compare {
        // SAFETY: both are live values of `ty`, whose hook this is.
        return Some(unsafe { user_order(compare, a, b) });
    }
    // `<` leaves NaN unordered and equates the zeros. Sorting needs every value
    // placed: zeros order by sign and every NaN follows the numbers.
    fn float<const TOTAL: bool>(a: f64, b: f64) -> Option<Ordering> {
        if !TOTAL {
            return a.partial_cmp(&b);
        }
        Some(match (a.is_nan(), b.is_nan()) {
            (false, false) => a.total_cmp(&b),
            (a, b) => a.cmp(&b),
        })
    }
    unsafe {
        Some(match ty.kind {
            b'1' => (a as i8).cmp(&(b as i8)),
            b'2' => (a as i16).cmp(&(b as i16)),
            b'3' => (a as i32).cmp(&(b as i32)),
            b'4' => (a as i64).cmp(&(b as i64)),
            b'5' => (a as u8).cmp(&(b as u8)),
            b'6' => (a as u16).cmp(&(b as u16)),
            b'7' => (a as u32).cmp(&(b as u32)),
            b'8' => (a as u64).cmp(&(b as u64)),
            b'f' => {
                return float::<TOTAL>(
                    f32::from_bits(a as u32).into(),
                    f32::from_bits(b as u32).into(),
                );
            }
            b'd' => return float::<TOTAL>(f64::from_bits(a as u64), f64::from_bits(b as u64)),
            // UTF-8 byte order is code point order.
            b's' => strings::bytes(&(a as *const Text)).cmp(strings::bytes(&(b as *const Text))),
            b't' => text_views::text(a).cmp(text_views::text(b)),
            b'r' => {
                return order::<TOTAL>(
                    deref_value(a, ty.key()),
                    deref_value(b, ty.key()),
                    ty.key(),
                );
            }
            b'B' => {
                return match (ty.record(a), ty.record(b)) {
                    (Some(left), Some(right)) => left
                        .slots()
                        .zip(right.slots())
                        .map(|((a, ty), (b, _))| order::<TOTAL>(a.read(), b.read(), ty))
                        .find(|order| *order != Some(Ordering::Equal))
                        .unwrap_or(Some(Ordering::Equal)),
                    _ => ty.payload(a).map_or(Some(Ordering::Equal), |field| {
                        order::<TOTAL>(ty.unpack(a), ty.unpack(b), field)
                    }),
                };
            }
            _ => crate::fail("sort does not support this element type"),
        })
    }
}
/// A tuple of scalars and strings, with each field's word offset resolved once
/// per sort rather than walking the descriptor on every comparison.
struct FlatTuple {
    fields: [(usize, &'static Type); FlatTuple::MAX],
    len: usize,
}
impl FlatTuple {
    const MAX: usize = 8;

    fn new(ty: &Type) -> Option<Self> {
        if ty.kind != b'B' || ty.variants.len() != 1 {
            return None;
        }
        let variant = ty.variants[0].fields;
        if !(2..=Self::MAX).contains(&variant.len()) {
            return None;
        }
        let mut fields = [(0, variant[0]); Self::MAX];
        let mut offset = 0;
        for (field, slot) in variant.iter().zip(&mut fields) {
            if field.compare.is_some() || !matches!(field.kind, b'1'..=b'8' | b'f' | b'd' | b's') {
                return None;
            }
            *slot = (offset, *field);
            offset += field.slot_words();
        }
        Some(Self {
            fields,
            len: variant.len(),
        })
    }

    /// The same order as `compare`.
    unsafe fn compare(&self, a: u128, b: u128, ty: &Type) -> Ordering {
        let (left, right) = (a as u64 as *const u128, b as u64 as *const u128);
        unsafe {
            if left.is_null() || right.is_null() {
                return compare(a, b, ty);
            }
            for &(offset, field) in &self.fields[..self.len] {
                let order = compare(left.add(offset).read(), right.add(offset).read(), field);
                if order.is_ne() {
                    return order;
                }
            }
        }
        Ordering::Equal
    }
}

/// Copy `value` into an independent owner. A value with inline storage first
/// moves its bytes to `storage`, which reserves `ty.payload_bytes()`.
unsafe fn try_copy(
    value: u128,
    ty: &'static Type,
    storage: *mut u128,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe {
        let mut value = if ty.payload_bytes() != 0 {
            ranges::copy_payload(value, ty, storage.cast())
        } else {
            value
        };
        try_copy_into(&mut value, ty, destination)?;
        Ok(value)
    }
}

/// A fully initialized temporary owner, including a partially filled collection.
/// It never describes a record whose fields are still being initialized.
struct OwnedValue<'a> {
    value: u128,
    ty: &'a Type,
}
impl OwnedValue<'_> {
    fn into_value(self) -> u128 {
        let value = self.value;
        std::mem::forget(self);
        value
    }
}
impl Drop for OwnedValue<'_> {
    fn drop(&mut self) {
        // SAFETY: this guard owns one live value with its matching type.
        unsafe {
            release(self.value, self.ty);
        }
    }
}

/// Copy borrowed UTF-8 into an owned list, guarding every initialized prefix.
pub(crate) unsafe fn try_text_list<'a>(
    texts: impl ExactSizeIterator<Item = Result<&'a str, crate::text_io::Error>>,
    ty: &'static Type,
) -> Result<u128, crate::text_io::Error> {
    unsafe {
        let output = try_collection_new(ty, texts.len())?;
        let owner = OwnedValue {
            value: output as u128,
            ty,
        };
        for text in texts {
            let text = OwnedValue {
                value: strings::try_new(text?)? as u128,
                ty: ty.key(),
            };
            (*output).try_adopt(text.into_value(), 0)?;
        }
        Ok(owner.into_value())
    }
}

pub(crate) unsafe fn try_reader_lines(
    reader: &mut impl std::io::Read,
    skip_lf: &mut bool,
    ty: &'static Type,
) -> Result<u128, crate::text_io::Error> {
    // SAFETY: the caller provides valid list[str] metadata.
    // Each temporary text and the initialized list prefix have an owning guard.
    unsafe {
        let output = try_collection_new(ty, 0)?;
        let owner = OwnedValue {
            value: output as u128,
            ty,
        };
        loop {
            let line = OwnedValue {
                value: crate::text_io::read_file_line(reader, skip_lf)? as u128,
                ty: ty.key(),
            };
            if strings::utf8(&(line.value as *const Text)).is_empty() {
                break;
            }
            (*output).try_adopt(line.into_value(), 0)?;
        }
        Ok(owner.into_value())
    }
}

unsafe fn write_file_lines(
    file: *mut crate::files::File,
    lines: *const Collection,
) -> Result<u128, crate::text_io::Error> {
    // SAFETY: the compiler retains a shared list[str] loan and exclusive File
    // access. No callbacks or mutations of the list occur during these writes.
    unsafe {
        // Validate state even for an empty list; an empty write preserves CRLF state.
        crate::files::write(file, "")?;
        for entry in (*lines).entries.iter() {
            crate::files::write(file, strings::utf8(&(entry.key as *const Text)))?;
        }
    }
    Ok(0)
}

/// Members of both hashed collections, counted by probing the longer table
/// with the other's stored hash bits, so that usually no key is hashed.
unsafe fn common_members(a: &Collection, b: &Collection) -> usize {
    unsafe {
        if a.entries.bits().is_some() || b.entries.bits().is_some() {
            // A bitset finds members without hashing; walk the other operand.
            let (walk, probe) = if a.entries.bits().is_some() {
                (b, a)
            } else {
                (a, b)
            };
            return walk
                .entries
                .indices()
                .filter(|&slot| probe.find(walk.entries.key(slot)).is_some())
                .count();
        }
        if a.len() == 0 || b.len() == 0 {
            return 0;
        }
        let (walk, probe) = if a.table.len() <= b.table.len() {
            (a, b)
        } else {
            (b, a)
        };
        walk.table
            .references()
            .filter(|&(slot, mut known)| {
                probe
                    .find_known(walk.entries.key(slot), &mut known)
                    .is_some()
            })
            .count()
    }
}

unsafe fn try_set_algebra(
    left: &Collection,
    right: &Collection,
    op: i64,
    ty: &'static Type,
) -> Result<u128, AllocError> {
    unsafe { try_set_algebra_with(left, right, op, ty, CopyDestination::Ordinary) }
}

/// Union, intersection, difference or symmetric difference of two borrowed
/// set-like operands as a new set of `ty`, in domain order for masks and
/// `left` then `right` insertion order for hash sets.
/// The result is counted and reserved before any member is copied; on
/// failure the guard releases the copied prefix and both inputs are
/// unchanged. Stored hash bits feed membership probes and the result's index
/// where the tables' lengths allow, so each key is hashed at most once
/// (issue #817).
unsafe fn try_set_algebra_with(
    left: &Collection,
    right: &Collection,
    op: i64,
    ty: &'static Type,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe {
        if let (Some(l), Some(r)) = (left.entries.bits(), right.entries.bits()) {
            let output = destination.collection(ty, 0)?;
            (*output).entries.set_bits(match op {
                SET_UNION => l | r,
                SET_INTERSECTION => l & r,
                SET_DIFFERENCE => l & !r,
                _ => l ^ r,
            });
            return Ok(output as u128);
        }
        let common = common_members(left, right);
        let (l, r) = (left.len(), right.len());
        let count = match op {
            SET_UNION => l + r - common,
            SET_INTERSECTION => common,
            SET_DIFFERENCE => l - common,
            _ => l + r - 2 * common,
        };
        let output = destination.collection(ty, count)?;
        let guard = OwnedValue {
            value: output as u128,
            ty,
        };
        (*output).try_push_members(left, destination, true, |key, known| match op {
            SET_UNION => true,
            SET_INTERSECTION => right.find_known(key, known).is_some(),
            _ => right.find_known(key, known).is_none(),
        })?;
        if matches!(op, SET_UNION | SET_SYMMETRIC_DIFFERENCE) {
            (*output).try_push_members(right, destination, true, |key, known| {
                left.find_known(key, known).is_none()
            })?;
        }
        (*output).index_members();
        Ok(guard.into_value())
    }
}

/// Whether `source`'s live entry slots are `0..len` in insertion order: the
/// layout a new collection gets by pushing its entries in that order.
fn sequential(source: &Collection) -> bool {
    source
        .entries
        .indices()
        .enumerate()
        .all(|(i, slot)| i == slot)
}

/// A new set of `ty` holding copies of every key of the borrowed hashed
/// `source`, a set or dictionary. When the copy's slots and table length
/// match the source's, it copies the bucket array; otherwise stored hash bits
/// index it where they suffice (issue #817).
unsafe fn try_members_copy(
    source: &Collection,
    ty: &'static Type,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe {
        let output = destination.collection(ty, source.len())?;
        let guard = OwnedValue {
            value: output as u128,
            ty,
        };
        let o = &mut *output;
        if o.copy_blocks(source) {
            return Ok(guard.into_value());
        }
        let verbatim = o.entries.bits().is_none()
            && source.entries.bits().is_none()
            && o.table.len() == source.table.len()
            && sequential(source);
        o.try_push_members(source, destination, !verbatim, |_, _| true)?;
        if verbatim {
            o.table.copy_from(&source.table);
        } else {
            o.index_members();
        }
        Ok(guard.into_value())
    }
}

/// Inputs stay borrowed throughout both passes. The output guard releases the
/// initialized prefix on failure, without allocating or invoking user code.
unsafe fn try_split(
    text: *const Text,
    separator: *const Text,
    ty: &'static Type,
    site: *const crate::Site,
) -> Result<u128, AllocError> {
    unsafe {
        let separator = strings::utf8(&separator);
        if separator.is_empty() {
            crate::fail_at(
                site,
                format_args!("string split requires a nonempty separator"),
            );
        }
        let pieces = strings::utf8(&text).split(separator);
        try_text_pieces(pieces, ty)
    }
}

/// Borrow pieces during two passes, owning every output and its partial prefix.
unsafe fn try_text_pieces<'a>(
    pieces: impl Iterator<Item = &'a str> + Clone,
    ty: &'static Type,
) -> Result<u128, AllocError> {
    unsafe { try_text_pieces_in(pieces, ty, CopyDestination::Ordinary) }
}

unsafe fn try_text_pieces_in<'a>(
    pieces: impl Iterator<Item = &'a str> + Clone,
    ty: &'static Type,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe {
        let result = destination.collection(ty, pieces.clone().count())?;
        let owner = OwnedValue {
            value: result as u128,
            ty,
        };
        for piece in pieces {
            let piece = OwnedValue {
                value: match destination.allocator() {
                    None => strings::try_new(piece),
                    Some(a) => strings::try_new_in(piece, a),
                }? as u128,
                ty: ty.key(),
            };
            (*result).try_adopt(piece.into_value(), 0)?;
        }
        Ok(owner.into_value())
    }
}

/// Reserve the complete snapshot before retaining or transferring any elements.
/// Affine values require a unique temporary source; the frontend enforces this.
unsafe fn try_dictionary_snapshot(
    source: &mut Collection,
    ty: &'static Type,
    values: bool,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe {
        let result = destination.collection(ty, source.entries.len())?;
        let element = ty.key();
        let mut cursor = source.entries.first();
        while let Some(index) = cursor {
            cursor = source.entries.next(index);
            let entry = source.entries.get(index);
            let value = if values { entry.value } else { entry.key };
            if !element.affine {
                retain(value, element);
            }
            // Reservation above guarantees push cannot allocate. No operation
            // after the first ownership transfer can fail or call user code.
            (*result).entries.push(Entry {
                key: value,
                value: 0,
            });
            if element.affine {
                // Inline record bytes must reach the result before clearing.
                source.entries.set(index, values, 0);
            }
        }
        Ok(result as u128)
    }
}

unsafe fn try_list_slice(
    source: &mut Collection,
    start: i64,
    stop: i64,
    ty: &'static Type,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe {
        let bounds = slice_bounds(start, stop, source.entries.len());
        let result = destination.collection(ty, bounds.len())?;
        let element = ty.key();
        // Reserve before moving anything. The source is a unique temporary for
        // affine elements; its eventual cleanup releases all unselected entries.
        for index in bounds {
            let entry = source.entries.get(index);
            let value = if element.affine {
                source.entries.set(index, false, 0);
                entry.key
            } else {
                retain(entry.key, element);
                entry.key
            };
            (*result).entries.push(Entry {
                key: value,
                value: 0,
            });
        }
        Ok(result as u128)
    }
}

/// `source[start:stop:step]` reserves for the selected row count. Each element
/// is duplicated as `copy()` would; a `Shared` owner gains another reference.
/// The source is only read, whether it is borrowed or a temporary.
unsafe fn try_list_slice_stepped(
    source: &Collection,
    bounds: [i64; 4],
    ty: &'static Type,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe { try_view_slice_stepped(source.entries.dense_view(), bounds, ty, destination) }
}

unsafe fn try_view_slice_stepped(
    source: u128,
    [start, stop, step, flags]: [i64; 4],
    ty: &'static Type,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe {
        let (first, step, count) =
            slice_positions((source >> 64) as usize, start, stop, step, flags);
        let result = destination.collection(ty, count)?;
        let owner = OwnedValue {
            value: result as u128,
            ty,
        };
        let element = ty.key();
        let entries = &mut (*result).entries;
        // The borrowed rows and destination share the element layout.
        let rows = source as u64 as *const u8;
        let stride = entries.row_bytes();
        let row = |k| Entry {
            key: crate::entries::dense_element(
                rows.add(slice_position(first, step, k) * stride),
                element,
            ),
            value: 0,
        };
        if step == 1 && element.copies_as_bytes() {
            if count > 0 {
                entries.extend_rows(std::slice::from_raw_parts(
                    rows.add(first * stride),
                    count * stride,
                ));
            }
            return Ok(owner.into_value());
        }
        if element.owns_nothing() {
            // Even an ownerless range points into its row. Typed insertion
            // copies inline payloads and repairs their addresses in the result.
            for k in 0..count {
                entries.push(row(k));
            }
            return Ok(owner.into_value());
        }
        for k in 0..count {
            // Push re-homes inline payloads in the final row. Its managed
            // children still name the source's owners until copied below.
            entries.push(row(k));
            let key = entries.slot(entries.len() - 1, false);
            let mut copy = key.read();
            if let Err(error) = try_copy_into(&mut copy, element, destination) {
                key.write(0);
                return Err(error);
            }
            key.write(copy);
        }
        Ok(owner.into_value())
    }
}

/// Replace the owned children of a byte-copied value with independent copies.
/// Its inline storage must already be private. On failure it owns nothing.
unsafe fn try_copy_into(
    value: &mut u128,
    ty: &'static Type,
    destination: CopyDestination<'_>,
) -> Result<(), AllocError> {
    unsafe {
        if !destination.rebuild(ty) {
            return destination.copy_shared(value, ty);
        }
        if let Some(record) = ty.record(*value) {
            if record.state().is_some() {
                crate::fail("cannot copy a class with custom cleanup");
            }
            let copied = record.try_initialize(record.slots(), |slot, ty| {
                let mut field = slot.read();
                try_copy_into(&mut field, ty, destination)?;
                slot.write(field, ty);
                Ok(())
            });
            if copied.is_err() {
                *value = 0;
            }
            return copied;
        }
        let copied = match ty.kind {
            b'B' => match ty.payload(*value) {
                Some(t) => {
                    let mut inner = ty.unpack(*value);
                    try_copy_into(&mut inner, t, destination)
                        .map(|()| ty.pack(inner, ty.tag(*value)))
                }
                None => return Ok(()),
            },
            b'L' | b'S' | b'D' => try_copy_collection(*value, ty, destination),
            b'O' => try_copy_box(*value as *const Boxed, ty, destination),
            // A `Shared` owner (`W`) gains another owner, as `share()` would.
            _ => return destination.copy_shared(value, ty),
        };
        match copied {
            Ok(copy) => {
                *value = copy;
                Ok(())
            }
            Err(error) => {
                *value = 0;
                Err(error)
            }
        }
    }
}

/// Copy a value whose storage may be shared, such as text. Sharing is
/// replaced by duplication when the storage belongs to another std.actor heap
/// than the current one, so a message copied into an actor never points into
/// a heap that is discarded separately.
unsafe fn try_copy_shared(value: &mut u128, ty: &Type) -> Result<(), AllocError> {
    unsafe {
        if let Some(record) = ty.record(*value)
            && record.state().is_none()
        {
            let copied = record.try_initialize(record.slots(), |slot, ty| {
                let mut field = slot.read();
                try_copy_shared(&mut field, ty)?;
                slot.write(field, ty);
                Ok(())
            });
            if copied.is_err() {
                *value = 0;
            }
            return copied;
        }
        if ty.kind == b'B' {
            if let Some(t) = ty.payload(*value) {
                let mut inner = ty.unpack(*value);
                try_copy_shared(&mut inner, t)?;
                *value = ty.pack(inner, ty.tag(*value));
            }
            return Ok(());
        }
        let object = *value as usize as *mut Header;
        let owned = ty.managed()
            && !matches!(ty.kind, b'C' | b'a')
            && !object.is_null()
            && object as usize & 1 == 0
            && crate::actor_heap::foreign(object.cast())
            && (*object).refs.load(std::sync::atomic::Ordering::Relaxed) != u64::MAX;
        if !owned {
            retain(*value, ty);
            return Ok(());
        }
        if ty.kind != b's' {
            crate::fail("std.actor: this value cannot be copied into another actor heap");
        }
        *value = strings::try_duplicate(object as *const Text)? as u128;
        Ok(())
    }
}

unsafe fn try_copy_box(
    source: *const Boxed,
    ty: &'static Type,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe {
        let content = ty.key();
        let source = Boxed::content(source, content).read();
        let boxed = destination.boxed(ty, source)?;
        let field = Boxed::content(boxed, content);
        let mut inner = field.read();
        let copied = try_copy_into(&mut inner, content, destination);
        field.write(inner, content);
        match copied {
            Ok(()) => Ok(boxed as u128),
            Err(error) => {
                plenty_release(boxed.cast());
                Err(error)
            }
        }
    }
}

unsafe fn try_copy_collection(
    value: u128,
    ty: &'static Type,
    destination: CopyDestination<'_>,
) -> Result<u128, AllocError> {
    unsafe {
        let source = &*(value as *const Collection);
        if let Some(entries) = source.entries.copy_bitset() {
            if let Some(allocator) = destination.allocator() {
                return allocator_owners::try_collection_with_entries_in(
                    allocator,
                    &*source.ty,
                    0,
                    entries,
                )
                .map(|set| set as u128);
            }
            let result = memory::try_allocate::<Collection, u8>(0)?;
            result.write(Collection {
                header: Header::new(collection_destroy),
                ty: source.ty,
                entries,
                table: Buckets::new(),
                drop_entry: None,
            });
            return Ok(result as u128);
        }
        if ty.kind == b'S' {
            return try_members_copy(source, &*source.ty, destination);
        }
        let result = destination.collection(&*source.ty, source.entries.len())?;
        let owner = OwnedValue {
            value: result as u128,
            ty,
        };
        if ty.kind == b'L' && ty.key().copies_as_bytes() {
            (*result).entries.extend_rows(source.entries.dense_bytes());
            return Ok(owner.into_value());
        }
        if ty.kind == b'D' && (*result).copy_blocks(source) {
            return Ok(owner.into_value());
        }
        // A dictionary whose layout the copy reproduces takes a copy of its
        // bucket array instead of hashing each key (issue #817).
        let verbatim =
            ty.kind == b'D' && (*result).table.len() == source.table.len() && sequential(source);
        for entry in source.entries.iter() {
            // Insert byte copies that still name the source, then replace them
            // in place, so inline payloads are copied into the final buffer.
            if verbatim {
                (*result).entries.push(entry);
            } else {
                (*result).try_store(entry.key, entry.value)?;
            }
            // Insertion already relocated the record into its own row.
            // A class with no owned children needs no second field walk.
            if ty.kind == b'L'
                && (ty.key().owns_nothing() || ty.key().kind == b'C' && ty.key().ownerless)
            {
                continue;
            }
            let row = (*result).entries.len() - 1;
            let key = (*result).entries.slot(row, false);
            let mut copy = key.read();
            if let Err(error) = try_copy_into(&mut copy, ty.key(), destination) {
                key.write(0);
                if ty.value.is_some() {
                    (*result).entries.slot(row, true).write(0);
                }
                return Err(error);
            }
            key.write(copy);
            if let Some(t) = ty.value {
                let value = (*result).entries.slot(row, true);
                let mut copy = value.read();
                let copied = try_copy_into(&mut copy, t, destination);
                value.write(copy);
                copied?;
            }
        }
        if verbatim {
            (*result).table.copy_from(&source.table);
        }
        Ok(owner.into_value())
    }
}

/// Render `(a, b)`, or `(x=a, y=b)` with class field names.
unsafe fn render_fields(
    record: Record<'_>,
    names: Option<&[Variant]>,
    out: &mut crate::render_buffer::Buffer,
) {
    out.push(b'(');
    for (i, (slot, ty)) in record.slots().enumerate() {
        if out.failed() {
            break;
        }
        if i != 0 {
            out.extend_from_slice(b", ");
        }
        if let Some(names) = names {
            out.extend_from_slice(names[i].name.as_bytes());
            out.push(b'=');
        }
        unsafe { render(slot.read(), ty, out) };
    }
    out.push(b')');
}

/// Append the text a formatting adapter makes for `value`, or record its
/// error. The adapter takes a reference, as Plenty code passes one: the
/// address of a slot holding the value, followed by the value's inline
/// storage if it has any. A flat class's record is its value, so the 16
/// bytes before it serve as the slot; any other value is copied into such a
/// slot here, which is enough for a method that only reads it.
unsafe fn format(
    adapter: impl FnOnce(*const u128, *mut u128),
    value: u128,
    ty: &Type,
    out: &mut crate::render_buffer::Buffer,
) {
    const STACK_WORDS: usize = 32;
    let mut stack = [0u128; STACK_WORDS];
    let mut heap = Vec::new();
    let mut block;
    let reference = if ty.flat_field() {
        (value as u64 as *const u128).wrapping_sub(1)
    } else {
        let words = ty.slot_words();
        let slot = if words <= STACK_WORDS {
            stack.as_mut_ptr()
        } else if let Some(allocator) = out.allocator() {
            let allocation = std::alloc::Layout::array::<u128>(words)
                .map_err(|_| crate::memory::AllocError::CapacityOverflow)
                .and_then(|layout| allocator.allocate(layout));
            block = match allocation {
                Ok(block) => block,
                Err(error) => {
                    out.fail_alloc(error);
                    return;
                }
            };
            // The validated block satisfies the same u128 layout as the stack slot.
            block.bytes_mut().as_mut_ptr().cast()
        } else {
            if heap.try_reserve_exact(words).is_err() {
                out.fail_alloc(crate::memory::AllocError::OutOfMemory);
                return;
            }
            heap.resize(words, 0u128);
            heap.as_mut_ptr()
        };
        // A sum's scalar variant has no active storage, even if another
        // variant does. Typed relocation also repairs nested record pointers.
        unsafe { ranges::store(slot, value, ty) };
        slot.cast_const()
    };
    let mut result = 0u128;
    // SAFETY: the compiler emits the adapter for this type's values; the
    // value stays borrowed for the call.
    adapter(reference, &raw mut result);
    // `Result[str, FormatError]`: the tag is the high word's low bit.
    if (result >> 64) & 1 == 0 {
        let text = result as u64 as *mut Text;
        unsafe {
            out.extend_from_slice(strings::bytes(&(text as *const Text)));
            strings::release_text(text);
        }
    } else {
        out.fail_hook(result);
    }
}

unsafe fn render(value: u128, ty: &Type, out: &mut crate::render_buffer::Buffer) {
    if out.failed() {
        return;
    }
    if out.hooks() {
        if let Some(allocator) = out.field_allocator {
            if let Some(debug) = ty.selected_debug {
                unsafe { format(|v, result| debug(v, result, allocator), value, ty, out) };
                return;
            }
        } else if let Some(debug) = ty.debug {
            unsafe { format(|v, result| debug(v, result), value, ty, out) };
            return;
        }
    }
    if ty.redacted {
        out.extend_from_slice(ty.name.as_bytes());
        out.extend_from_slice(b"(@redacted)");
        return;
    }
    if let Some(wrapper) = ty.wrapper {
        // A `StaticBytes` wraps its byte store alone.
        if ty.keyed == KEYED_BYTES
            && let Some(rows) = wrapper.fields[0].record(value)
        {
            render_byte_rows(rows, out);
            return;
        }
        if ty.transparent {
            unsafe { render(value, wrapper.fields[0], out) };
            return;
        }
        out.extend_from_slice(ty.name.as_bytes());
        out.push(b'(');
        if ty.quantity.is_none() {
            out.extend_from_slice(wrapper.name.as_bytes());
            out.push(b'=');
        }
        unsafe { render(value, wrapper.fields[0], out) };
        out.push(b')');
        return;
    }
    unsafe {
        match ty.kind {
            b'B' => {
                let tuple = ty.variants.len() == 1 && ty.name.starts_with("tuple[");
                let variant = &ty.variants[ty.tag(value)];
                // Apart from tuples, unnamed alternatives describe anonymous
                // sums, whose source-level value is just the active member.
                if !tuple && variant.name.is_empty() {
                    render(ty.unpack(value), variant.fields[0], out);
                    return;
                }
                if !tuple {
                    out.extend_from_slice(ty.name.as_bytes());
                    out.push(b'.');
                    out.extend_from_slice(variant.name.as_bytes());
                }
                if let Some(record) = ty.record(value) {
                    render_fields(record, None, out);
                } else if let Some(t) = ty.payload(value) {
                    out.push(b'(');
                    render(ty.unpack(value), t, out);
                    out.extend_from_slice(if tuple { b",)" } else { b")" });
                } else if tuple {
                    out.extend_from_slice(b"()");
                }
            }
            b'a' => {
                // A static collection's store prints as a list does.
                let rows = ty.array.is_some_and(|layout| layout.rows != 0);
                out.extend_from_slice(if rows { b"[" } else { b"array[" });
                if let Some(record) = ty.record(value) {
                    for (i, (field, element)) in record.slots().enumerate() {
                        if i != 0 {
                            out.extend_from_slice(b", ");
                        }
                        render(field.read(), element, out);
                    }
                }
                out.push(b']');
            }
            b'C' => {
                if ty.keyed != 0
                    && let Some(record) = ty.record(value)
                {
                    render_keyed(record, ty.keyed, out);
                    return;
                }
                // A transparent record prints as its first field, the
                // storage of a `@storage` class such as `FixedList`.
                if ty.transparent
                    && let Some(record) = ty.record(value)
                    && let Some((slot, field)) = record.slots().next()
                {
                    render(slot.read(), field, out);
                    return;
                }
                out.extend_from_slice(ty.name.as_bytes());
                match ty.record(value) {
                    Some(record) => render_fields(record, Some(ty.variants), out),
                    None => out.extend_from_slice(b"()"),
                }
            }
            b'O' | b'W' => {
                let boxed = value as *const Boxed;
                out.extend_from_slice(if ty.kind == b'O' { b"Box(" } else { b"Shared(" });
                render(Boxed::content(boxed, ty.key()).read(), ty.key(), out);
                out.push(b')');
            }
            b'r' => {
                // A reference carried by an Option or Result: the low word
                // addresses the referenced slot and the high word is the tag
                // shift of the projected payload inside it.
                if crate::entries::scalar_bytes(ty.key()).is_some() {
                    let scalar = crate::entries::read_scalar(value as u64 as *const u8, ty.key());
                    render(scalar, ty.key(), out);
                    return;
                }
                // A class with a record may be a flat field, which has no
                // word: its value is the address after the slot.
                if ty.key().flat_field() {
                    render(value as u64 as u128 + 16, ty.key(), out);
                    return;
                }
                let slot = (value as u64 as *const u128).read();
                let shift = (value >> 64) as u32;
                let tags = (slot >> 64).checked_shr(shift).unwrap_or(0);
                render((slot & u64::MAX as u128) | (tags << 64), ty.key(), out);
            }
            b'1' => write!(out, "{}", value as i8).unwrap(),
            b'2' => write!(out, "{}", value as i16).unwrap(),
            b'3' => write!(out, "{}", value as i32).unwrap(),
            b'4' => write!(out, "{}", value as i64).unwrap(),
            b'5' => write!(out, "{}", value as u8).unwrap(),
            b'6' => write!(out, "{}", value as u16).unwrap(),
            b'7' => write!(out, "{}", value as u32).unwrap(),
            b'8' => write!(out, "{}", value as u64).unwrap(),
            b'f' => write!(out, "{:?}", f32::from_bits(value as u32)).unwrap(),
            b'd' => write!(out, "{:?}", f64::from_bits(value as u64)).unwrap(),
            b'u' | b'v' => out.extend_from_slice(b"()"),
            b'c' => out.extend_from_slice(b"<function>"),
            b'H' => out.extend_from_slice(b"<closure>"),
            b'J' => out.extend_from_slice(b"<boxed callable>"),
            b'j' => out.extend_from_slice(b"<boxed protocol>"),
            b'X' => out.extend_from_slice(b"<sender>"),
            b'Y' => out.extend_from_slice(b"<receiver>"),
            b'P' => out.extend_from_slice(b"<executor>"),
            b'p' => out.extend_from_slice(b"<submitter>"),
            b'Z' => out.extend_from_slice(b"<future>"),
            b'K' => out.extend_from_slice(b"<cancellation token>"),
            b'b' => out.extend_from_slice(if value as u8 == 0 { b"False" } else { b"True" }),
            b'A' => out.extend_from_slice(b"ReadDir"),
            b'I' => out.extend_from_slice(b"DirEntry"),
            b'M' => out.extend_from_slice(b"Metadata"),
            b'U' => byte_storage::render(value, out),
            b'Q' => write!(out, "clist(len={})", clist::len(value)).unwrap(),
            b'y' => byte_storage::render_slice(strings::bytes(&(value as *const Text)), out),
            // A `&[u8]` view: the low word addresses its first byte and the
            // high word counts them. An empty view's address may be dangling.
            b'T' => byte_storage::render_slice(
                match (value >> 64) as usize {
                    0 => &[],
                    count => std::slice::from_raw_parts(value as u64 as *const u8, count),
                },
                out,
            ),
            b'V' => render_view(value, ty.key(), out),
            b't' => crate::io::repr_text(text_views::text(value), out),
            b's' => crate::io::repr(value as *const Text, out),
            b'F' => out.extend_from_slice(
                if crate::files::closed(value as *const crate::files::File) {
                    b"File(closed)"
                } else {
                    b"File(open)"
                },
            ),
            b'R' => {
                let r = &*(value as *const Range);
                let signed = ty.key().kind <= b'4';
                let stop = if signed {
                    r.stop as i64 as i128
                } else {
                    r.stop as i128
                };
                write!(out, "range({}, {}, {})", r.start(signed), stop, r.step).unwrap();
            }
            _ => {
                let c = &*(value as *const Collection);
                if ty.kind == b'S' && c.entries.is_empty() {
                    out.extend_from_slice(b"set()");
                    return;
                }
                out.push(if ty.kind == b'L' { b'[' } else { b'{' });
                for (i, entry) in c.entries.iter().enumerate() {
                    if out.failed() {
                        break;
                    }
                    if i != 0 {
                        out.extend_from_slice(b", ");
                    }
                    render(entry.key, ty.key(), out);
                    if ty.kind == b'D' {
                        out.extend_from_slice(b": ");
                        render(entry.value, ty.value(), out);
                    }
                }
                out.push(if ty.kind == b'L' { b']' } else { b'}' });
            }
        }
    }
}

/// A slice view other than `&[u8]` prints as a list of its rows. The low word
/// addresses the first row and the high word counts the rows.
unsafe fn render_view(value: u128, element: &Type, out: &mut crate::render_buffer::Buffer) {
    let rows = value as u64 as *const u8;
    let count = (value >> 64) as usize;
    // SAFETY: the compiler holds the view's loan through the call, so every
    // named row is live; dense rows of `element` are `stride` bytes apart.
    unsafe {
        let stride = crate::list_layout::row_bytes(
            element.kind,
            element.inline_bytes as usize,
            element.has_inline_range(),
        );
        out.push(b'[');
        for i in 0..count {
            if out.failed() {
                break;
            }
            if i != 0 {
                out.extend_from_slice(b", ");
            }
            render(
                crate::entries::dense_element(rows.add(i * stride), element),
                element,
                out,
            );
        }
        out.push(b']');
    }
}

/// Borrow the occupied slots of a checked list[Option[Future[T]]]. The
/// compiler keeps the list and each future live and immutable during the wait.
pub(crate) unsafe fn future_slots<'a>(
    owner: u128,
) -> impl Iterator<Item = *mut crate::executors::Job> + Clone + 'a {
    let list = unsafe { &*(owner as *const Collection) };
    let option = list.ty().key();
    (0..list.len()).filter_map(move |index| {
        let slot = list.entries.get(index).key;
        (option.tag(slot) == 1).then(|| option.unpack(slot) as *mut crate::executors::Job)
    })
}

/// Narrow ABI: a live borrowed list, dictionary or set owner, with no
/// ownership transfer; all three are a [`Collection`]. Besides
/// these helpers, generated code reads only the dense row fields named in
/// `list_layout`, to index scalar lists inline.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_list_len(owner: *const u8) -> u64 {
    // SAFETY: the compiler keeps the list's owner alive through the call.
    unsafe { (*(owner.cast::<Collection>())).entries.len() as u64 }
}

/// Narrow ABI: the address of a live borrowed list's first row. Borrowed
/// iteration addresses row `i` at `rows + i * row_bytes`, exactly the element
/// slot a generic element reference names. The compiler holds the list's loan
/// for the whole loop, so no mutation can move the rows while it uses them.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_list_rows(owner: *mut u8) -> *mut u128 {
    // SAFETY: the compiler keeps the list's owner alive through the call.
    unsafe { (*(owner.cast::<Collection>())).entries.rows() }
}

/// Narrow ABI: the distance in bytes between a live list's rows.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_list_row_bytes(owner: *const u8) -> u64 {
    // SAFETY: the compiler keeps the list's owner alive through the call.
    unsafe { (*(owner.cast::<Collection>())).entries.row_bytes() as u64 }
}

/// Narrow ABI: whether two slice views of dense rows of `descriptor`'s type
/// hold equal elements, compared as list equality compares rows. A view is the
/// address of its first row and a row count; neither changes ownership.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_view_equal(
    a: *const u8,
    a_len: u64,
    b: *const u8,
    b_len: u64,
    descriptor: *const Type,
) -> u64 {
    // SAFETY: the compiler holds both views' loans through the call, so every
    // named row is live, and passes the element's static descriptor.
    unsafe {
        let ty = &*descriptor;
        let stride =
            crate::list_layout::row_bytes(ty.kind, ty.inline_bytes as usize, ty.has_inline_range());
        let same = a_len == b_len
            && (0..a_len as usize).all(|i| {
                equal(
                    crate::entries::dense_element(a.add(i * stride), ty),
                    crate::entries::dense_element(b.add(i * stride), ty),
                    ty,
                )
            });
        u64::from(same)
    }
}

/// Narrow ABI: exchange two rows of an exclusive slice view of `descriptor`'s
/// type, as `list.swap` exchanges list rows (issue #729). The compiler checked
/// both indices; the same row twice leaves it unchanged.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_view_swap(a: *mut u8, b: *mut u8, descriptor: *const Type) {
    // SAFETY: the compiler holds the view's exclusive loan through the call,
    // so both rows are live and unaliased, and passes the element's static
    // descriptor.
    unsafe {
        let ty = &*descriptor;
        let stride =
            crate::list_layout::row_bytes(ty.kind, ty.inline_bytes as usize, ty.has_inline_range());
        crate::entries::exchange_rows(a, b, stride, ty);
    }
}

/// Narrow ABI: the total sort order of two values of `descriptor`'s type as
/// -1, 0, or 1. Operands arrive as 64-bit halves; neither changes ownership.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_order_compare(
    a_low: u64,
    a_high: u64,
    b_low: u64,
    b_high: u64,
    descriptor: *const Type,
) -> i64 {
    let a = u128::from(a_high) << 64 | u128::from(a_low);
    let b = u128::from(b_high) << 64 | u128::from(b_low);
    // SAFETY: the compiler passes two live values of the orderable descriptor.
    unsafe { compare(a, b, &*descriptor) as i64 }
}

/// [`Type::keyed`] for a `StaticSet`: field 0's rows are its members.
pub(crate) const KEYED_SET: u8 = b's';
/// [`Type::keyed`] for a `StaticDict`: fields 0 and 1 hold its keys and
/// values in matching rows.
pub(crate) const KEYED_DICT: u8 = b'd';
/// [`Type::keyed`] for a `StaticBytes`: field 0's rows are its bytes.
pub(crate) const KEYED_BYTES: u8 = b'b';

/// The live rows of the store in field `index` of a static collection.
fn store_rows(record: Record<'_>, index: usize) -> Option<Record<'static>> {
    let (field, ty) = record.slots().nth(index)?;
    // SAFETY: a static collection's store field is a flat array record.
    unsafe { ty.record(field.read()) }
}

/// Print the live rows of a byte store as a byte literal, straight from
/// the store: no copy of the bytes is made, so printing allocates only the
/// checked output buffer.
fn render_byte_rows(rows: Record<'_>, out: &mut crate::render_buffer::Buffer) {
    // SAFETY: the store's live rows are bytes.
    let bytes = rows.slots().map(|(field, _)| unsafe { field.read() } as u8);
    byte_storage::render_bytes(bytes, out);
}

/// Print a static set as `{a, b}`, a static dictionary as `{k: v}` and
/// static bytes as a byte literal, as their builtin counterparts print.
unsafe fn render_keyed(record: Record<'_>, keyed: u8, out: &mut crate::render_buffer::Buffer) {
    let Some(first) = store_rows(record, 0) else {
        return;
    };
    if keyed == KEYED_BYTES {
        render_byte_rows(first, out);
        return;
    }
    // An empty set prints as the builtin one does: `{}` is a dictionary.
    if keyed == KEYED_SET && first.len() == 0 {
        out.extend_from_slice(b"set()");
        return;
    }
    let values = if keyed == KEYED_DICT {
        store_rows(record, 1)
    } else {
        None
    };
    out.push(b'{');
    // Keys and values share row numbers, so the two stores advance together.
    let mut values = values.as_ref().map(Record::slots);
    for (i, (key, key_ty)) in first.slots().enumerate() {
        if i != 0 {
            out.extend_from_slice(b", ");
        }
        unsafe { render(key.read(), key_ty, out) };
        if let Some((value, value_ty)) = values.as_mut().and_then(Iterator::next) {
            out.extend_from_slice(b": ");
            unsafe { render(value.read(), value_ty, out) };
        }
    }
    out.push(b'}');
}

/// Equality of two static collections of one type. Bytes compare in order.
/// Set members and dictionary keys are unique, so with equal counts the
/// collections are equal when each left entry has an equal right entry. Rows
/// usually share their order, which is checked first; otherwise each left
/// key is found through the right collection's bucket index, the last field.
unsafe fn keyed_equal(left: Record<'_>, right: Record<'_>, keyed: u8) -> bool {
    if keyed == KEYED_BYTES {
        // A `StaticBytes` wraps its byte store alone, so its record, and
        // that of any one-field wrapper around it, is the store's live rows.
        // SAFETY: both records are live stores of the same descriptor.
        return left.len() == right.len()
            && unsafe {
                left.slots()
                    .zip(right.slots())
                    .all(|((x, ty), (y, _))| equal(x.read(), y.read(), ty))
            };
    }
    let (Some(a), Some(b)) = (store_rows(left, 0), store_rows(right, 0)) else {
        return false;
    };
    if a.len() != b.len() {
        return false;
    }
    let values = if keyed == KEYED_DICT {
        match (store_rows(left, 1), store_rows(right, 1)) {
            (Some(x), Some(y)) => Some((x, y)),
            _ => return false,
        }
    } else {
        None
    };
    // SAFETY: both records are live stores of the same descriptor.
    let same_order = unsafe {
        a.slots()
            .zip(b.slots())
            .all(|((x, ty), (y, _))| equal(x.read(), y.read(), ty))
            && values.as_ref().is_none_or(|(va, vb)| {
                va.slots()
                    .zip(vb.slots())
                    .all(|((x, ty), (y, _))| equal(x.read(), y.read(), ty))
            })
    };
    if same_order {
        return true;
    }
    let Some(index) = store_rows(right, if keyed == KEYED_DICT { 2 } else { 1 }) else {
        return false;
    };
    let buckets = index.len();
    let read = |record: &Record<'_>, row: usize| -> Option<(u128, &'static Type)> {
        let (field, ty) = record.slot(row)?;
        // SAFETY: `slot` returns only live rows.
        Some((unsafe { field.read() }, ty))
    };
    a.slots().enumerate().all(|(i, (key, ty))| {
        // SAFETY: as above; the hash and buckets are `std.alloc`'s layout:
        // the top 16 hash bits over the row plus one, homed by those bits.
        unsafe {
            let key = key.read();
            let tag = hashing::hash(key, ty) >> 48;
            let mut at = ((tag * buckets as u64) >> 16) as usize;
            loop {
                let Some((entry, _)) = read(&index, at) else {
                    return false;
                };
                let entry = entry as u32;
                if entry == 0 {
                    return false;
                }
                if u64::from(entry >> 16) == tag {
                    let row = (entry & 0xffff) as usize - 1;
                    if read(&b, row).is_some_and(|(other, _)| equal(key, other, ty)) {
                        // Keys are unique: this row alone decides the entry.
                        return values.as_ref().is_none_or(|(va, vb)| {
                            matches!((read(va, i), read(vb, row)),
                                (Some((x, ty)), Some((y, _))) if equal(x, y, ty))
                        });
                    }
                }
                at = (at + 1) & (buckets - 1);
            }
        }
    })
}

/// Narrow ABI: the builtin dictionary and set hash of a key of
/// `descriptor`'s type, for the static sets and dictionaries of `std.alloc`.
/// The key arrives as 64-bit halves and keeps its owner.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_key_hash(
    low: u64,
    high: u64,
    descriptor: *const Type,
) -> u64 {
    let key = u128::from(high) << 64 | u128::from(low);
    // SAFETY: the compiler passes a live key of the hashable descriptor.
    unsafe { hashing::hash(key, &*descriptor) }
}

/// Narrow ABI: whether two keys of `descriptor`'s type are one key to a
/// builtin dictionary or set. Neither changes ownership.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_key_equal(
    a_low: u64,
    a_high: u64,
    b_low: u64,
    b_high: u64,
    descriptor: *const Type,
) -> bool {
    let a = u128::from(a_high) << 64 | u128::from(a_low);
    let b = u128::from(b_high) << 64 | u128::from(b_low);
    // SAFETY: the compiler passes two live keys of the descriptor.
    unsafe { equal(a, b, &*descriptor) }
}

/// Narrow ABI: the operator order of two values of `descriptor`'s type as -1,
/// 0, or 1, or 2 when they are unordered. Operands arrive as 64-bit halves;
/// neither changes ownership.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_order_partial(
    a_low: u64,
    a_high: u64,
    b_low: u64,
    b_high: u64,
    descriptor: *const Type,
) -> i64 {
    let a = u128::from(a_high) << 64 | u128::from(a_low);
    let b = u128::from(b_high) << 64 | u128::from(b_low);
    // SAFETY: the compiler passes two live values of the orderable descriptor.
    unsafe { partial_compare(a, b, &*descriptor) }.map_or(2, |order| order as i64)
}

/// A comparator generated for one key sort: callback reference and two row
/// value slots, returning -1, 0, or 1.
type KeyOrder = unsafe extern "C" fn(*const u128, *const u128, *const u128) -> i64;

/// The order a key sort's generated comparator gives two row values. Reversing
/// the comparison, not the output, keeps equal rows in input order when
/// descending. The comparator calls user code, so the caller's frame state is
/// saved around it.
fn key_order(
    compare: KeyOrder,
    environment: *const u128,
    descending: i64,
) -> impl FnMut(&Row, &Row) -> Ordering {
    move |a, b| {
        let order = {
            let _caller = crate::CallerScope::save();
            // SAFETY: the compiler passes the adapter matching the callback
            // reference in `environment`; both slots are live rows, so a
            // value's inline storage follows its slot as a reference needs.
            unsafe { compare(environment, a.reference(), b.reference()) }.cmp(&0)
        };
        if descending != 0 {
            order.reverse()
        } else {
            order
        }
    }
}

/// Sort orderable elements in place, as `list.sort(descending)` does: total
/// order, unstable, nothing allocated.
///
/// # Safety
/// `rows` hold live values of the orderable type `element`.
unsafe fn sort_elements(mut rows: Rows<'_>, element: &Type, descending: bool) {
    let direct = |order: Ordering| if descending { order.reverse() } else { order };
    if user_ordered(element) {
        // Rust's slice sort may panic on an inconsistent order; this one leaves
        // every row in place exactly once.
        // SAFETY: every compared value is a live row of `element`.
        rows.sort_unstable_rows_by(|x, y| direct(unsafe { compare(x.value, y.value, element) }));
        return;
    }
    // SAFETY: every compared word is a live row value of `element`.
    unsafe {
        match FlatTuple::new(element) {
            Some(tuple) => rows.sort_unstable_by(|x, y| direct(tuple.compare(x, y, element))),
            None => rows.sort_unstable_by(|x, y| direct(compare(x, y, element))),
        }
    }
}

/// `Result[(), AllocError]`'s high word for a stable sort's reservation.
fn stable_result(sorted: Result<(), AllocError>) -> u64 {
    (byte_storage::result(sorted.map(|()| 0)) >> 64) as u64
}

/// Narrow ABI: sort a live, exclusively borrowed list by a generated key
/// comparator. Rows move inside the runtime; the comparator only observes
/// them, so no element is retained, released, or copied, and nothing is
/// allocated. The comparator calls user code, which cannot reach the list
/// while the caller holds its exclusive loan.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_list_sort_by(
    owner: *mut u8,
    compare: KeyOrder,
    environment: *const u128,
    descending: i64,
) {
    // SAFETY: the compiler passes a live dense list it exclusively borrows, its
    // matching adapter, and the adapter's callback reference.
    let entries = unsafe { &mut (*owner.cast::<Collection>()).entries };
    entries.sort_unstable_rows_by(key_order(compare, environment, descending));
}

/// Narrow ABI: stably sort a live, exclusively borrowed list by a generated
/// key comparator, as [`plenty_list_sort_by`] does, and return the high word
/// of `Result[(), AllocError]`. Merge workspace is reserved before any row
/// moves, so an allocation failure leaves the list unchanged.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_list_sort_stable_by(
    owner: *mut u8,
    compare: KeyOrder,
    environment: *const u128,
    descending: i64,
) -> u64 {
    // SAFETY: as for `plenty_list_sort_by`.
    let entries = unsafe { &mut (*owner.cast::<Collection>()).entries };
    stable_result(entries.sort_stable_rows_by(key_order(compare, environment, descending)))
}

/// Narrow ABI: sort the `len` rows of an exclusive slice view of
/// `descriptor`'s orderable type in place, as `list.sort` sorts a list's rows
/// (issue #886). Nothing is allocated.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_view_sort(
    rows: *mut u8,
    len: u64,
    descending: i64,
    descriptor: *const Type,
) {
    // SAFETY: the compiler holds the view's exclusive loan through the call,
    // so its rows are live and unaliased, and passes the element's static
    // descriptor.
    unsafe {
        let ty = &*descriptor;
        sort_elements(Rows::view(rows, len as usize, ty), ty, descending != 0);
    }
}

/// Narrow ABI: sort an exclusive slice view's rows by a generated key
/// comparator, as [`plenty_list_sort_by`] sorts a list's. The key cannot reach
/// the view's owner while the caller holds the view's loan.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_view_sort_by(
    rows: *mut u8,
    len: u64,
    compare: KeyOrder,
    environment: *const u128,
    descending: i64,
    descriptor: *const Type,
) {
    // SAFETY: as for `plenty_view_sort` and `plenty_list_sort_by`.
    let mut rows = unsafe { Rows::view(rows, len as usize, &*descriptor) };
    rows.sort_unstable_rows_by(key_order(compare, environment, descending));
}

/// Narrow ABI: stably sort an exclusive slice view's rows, as
/// [`plenty_list_sort_stable_by`] sorts a list's, and return the high word of
/// `Result[(), AllocError]`. Workspace is reserved before any row moves, so an
/// allocation failure leaves the view's rows unchanged.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_view_sort_stable_by(
    rows: *mut u8,
    len: u64,
    compare: KeyOrder,
    environment: *const u128,
    descending: i64,
    descriptor: *const Type,
) -> u64 {
    // SAFETY: as for `plenty_view_sort_by`.
    let mut rows = unsafe { Rows::view(rows, len as usize, &*descriptor) };
    stable_result(rows.sort_stable_rows_by(key_order(compare, environment, descending)))
}

/// The selected variant checks context before inspecting the view or invoking a key.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_view_sort_stable_in(
    rows: *mut u8,
    len: u64,
    compare: KeyOrder,
    environment: *const u128,
    descending: i64,
    descriptor: *const Type,
    handle: usize,
) -> u64 {
    // SAFETY: the compiler lends the allocator and exclusive rows for this call.
    let allocator = unsafe { crate::allocator::bindings::borrow_handle(handle as u128) };
    let mut rows = unsafe { Rows::view(rows, len as usize, &*descriptor) };
    stable_result(rows.sort_stable_rows_in(
        Some(&allocator),
        key_order(compare, environment, descending),
    ))
}

/// Returns the low 64 payload bits of an integer, float, or boolean list row.
/// No pointer into the buffer escapes, including across later growing mutations.
/// Generated code reads a borrowed list's rows inline (issue #509); this
/// serves owned temporaries and iteration.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_list_scalar_get(
    owner: *const u8,
    i: i64,
    site: *const crate::Site,
) -> u64 {
    // SAFETY: generated callers supply a live list of scalars. Bounds and
    // negative indices use the same normalization as the generic dispatcher.
    unsafe {
        let collection = &*owner.cast::<Collection>();
        let i = index(i, collection.entries.len(), site);
        collection.entries.get(i).key as u64
    }
}

/// Reports list index `record[0]`, as written, out of bounds for
/// `record[1]` rows. Generated code calls it from inline scalar row reads and
/// writes, which normalize and check the index as `index` does (issue #509).
/// The pair is passed in memory to keep the call's argument registers off
/// the hot path.
///
/// # Safety
///
/// `record` points to two readable `i64` words.
#[unsafe(no_mangle)]
unsafe extern "C" fn plenty_trap_list_index(
    record: *const [i64; 2],
    site: *const crate::Site,
) -> ! {
    // SAFETY: the caller stores both words just before the call.
    let [index, len] = unsafe { record.read() };
    out_of_bounds(index, len as usize, site)
}

/// Exports `plenty_op_<N>` for each runtime operation `N` with
/// [`operation`]'s argument layout. Generated code calls the operation's own
/// symbol, and `operation` and the module handlers it reaches are inlined
/// with a constant `N`, so each entry holds only its operation's code and
/// `--gc-sections` drops every operation a program never calls, with any std
/// module that only those operations reach (issue #501).
macro_rules! operation_entries {
    ($($op:literal)*) => {$(
        const _: () = {
            #[unsafe(export_name = concat!("plenty_op_", $op))]
            unsafe extern "C" fn entry(
                args: *const u128,
                descriptor: *const Type,
                site: *const crate::Site,
            ) {
                // SAFETY: as for `operation`.
                unsafe { operation($op, args, descriptor, site) }
            }
        };
    )*};
}

// Lists, dictionaries, sets, ranges, text, boxes, generators and printing.
operation_entries! {
    4 5 6 7 8 10 12 13 15 24 26 27 28 29 32 33 34 35 36 37 38 39 40 41 42 43 44 45
    46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72
    73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95 96 97 98 99
    100 101 102 103 104 105 106 107 110 111 112 113 114 117 118 119 120 121 122 123 124
    125 126 127 128 129 130 131 132 133 134 135 136 137 138 139 140 166 167 366 510 511 580 581 582
    583 584 585 590 591 592 593 594 595 596 597 598 599 600 601 602 603 606 608 609 612
    613 614 615 616 617
    689 690 691 692 693 694 695 696 697
    650 651 652 653 654 655 656 657 658 659 660 661 662 663 664 665 666 667 668 669 670 671 672 673 674 675 676 677 678 679 680 681 682
}
operation_entries! {
    2700 2701 2702 2703 2704 2705 2706 2707 2709 2710 2711 2712 2713 2714 2715 2716 2717 2718 2719 2720
    // Fallible text range methods, UTF-8 byte range and view copy.
    2034 2035 2036 2046 2047 2053 2054 2055 2056 2071 2072 2107 2129 2135 2136 2363 2599
}
operation_entries! { 699 2708 }
// Checked UTF-8 range forms of existing text builtins (original opcode +1000).
operation_entries! {
    604 605
    1034 1035 1036 1037 1046 1047 1048 1049 1050 1051 1052 1053 1054 1055 1056
    1071 1072 1076 1077 1078 1107 1129 1130 1133 1134 1135 1136 1138 1591
}
// `std.bytes` storage and single-call byte transport.
operation_entries! {
    142 143 144 145 146 147 148 149 170 171 172 173 174 175 176 177 178 179 180 181
    182 183 188 189 190 191 425 426 230 231 232 233 234 235 236 237 238 239 248 249 280 281 282
    283 284 285 286 287 288
}
// `std.fs` paths and descriptors, file seeking and file readiness.
operation_entries! {
    150 151 152 153 154 155 156 157 158 159 160 161 162 163 164 192 260 261 262 263
    264 265 266 267 268 269 270 271 272 273 390 391 512 513 514 515 516 517 518 610 611 620 621 630 631 632 633 634
}
// `std.system`.
operation_entries! {
    640
}
// `std.time`.
operation_entries! {
    184 185 186 187
}
// `std.process` and `std.signal`.
operation_entries! {
    193 194 195 196 197 198 199 228 229 500 501 502 503
}
// `std.unicode`.
operation_entries! {
    224 225 226 227
}
// `std.crypto`.
operation_entries! {
    300 301 302 303 304 305 306 307
}
// Advanced `std.crypto` primitives.
operation_entries! {
    308 309 310 311 312 313 314 315 316 317 318 319
}
// `std.crypto` RSA and P-256 keys, and the PBKDF2 step.
operation_entries! {
    340 341 342 343 344 345 346 347 348 349
}
// `std.compress`.
operation_entries! {
    320 321 322 323 324 325
}
// `std.regex`.
operation_entries! {
    360 361 362 363 364 365 367
}
// `std.net`.
operation_entries! {
    410 411 412 413 414 415 416 417 418 424
}
// `std.net.pool`.
operation_entries! {
    770 771 772 773 774 775 776 777 778 779 780 781 782 783 784 785
}
// `std.ready`.
operation_entries! {
    419 420 421 422 423 427 428 429 430 431
}
// `std.tls`.
operation_entries! {
    470 471 472 473 474 475 476 477 478 479 480 481 482 483 484 485 486 487 488 489
    490 491 492 493 494 495 496
}
// Primitive column storage.
operation_entries! {
    521 522 523 524 525 526 527 528 529 530 531 532
}
// `std.db.sqlite`, present only in the application runtime.
#[cfg(plenty_runtime_sqlite)]
operation_entries! {
    440 441 442 443 444 445 446 447 448 449 450 451 452 453 454 455 456 457 458 459
    460 461 462 463 464 465 466 467 468 469 683 684 685 686 687 688 698
}

fn allocator_sqlite(code: i64) -> bool {
    if allocator_sqlite_handle(code) || code == ALLOCATOR_SQLITE_MESSAGE {
        return true;
    }
    code == ALLOCATOR_SQLITE_TEXT
}

/// Read only the words the compiler initializes for this opcode. Unused
/// slots before or after the result may contain uninitialized bytes.
#[inline(always)]
unsafe fn read_operands<const N: usize>(op: i64, args: *const u128) -> [u128; N] {
    let extra = scratch_operand_count(op);
    assert!(
        N >= 3 + extra && N <= 5,
        "runtime operand array is too small"
    );
    let mut operands = [0; N];
    // SAFETY: the caller supplies the declared prefix and scratch inputs.
    // Never form a reference to any uninitialized spare word.
    unsafe {
        for (index, operand) in operands[..fixed_operand_count(op)].iter_mut().enumerate() {
            *operand = *args.add(index);
        }
        for index in 0..extra {
            operands[3 + index] = *args.add(4 + index);
        }
    }
    operands
}

/// Runs operation `op`. Only the `plenty_op_<N>` entries call it, each with
/// its own constant `op`.
#[inline(always)]
pub(crate) unsafe fn operation(
    op: i64,
    args: *const u128,
    descriptor: *const Type,
    site: *const crate::Site,
) {
    // SAFETY: generated code supplies the declared inputs and an output slot
    // followed by 32 bytes of scratch range storage. `site` is null for
    // operations that cannot trap.
    unsafe {
        if allocator_copy(op)
            || allocator_snapshot(op)
            || allocator_clist(op)
            || allocator_sqlite(op)
            || allocator_slice(op)
            || matches!(
                op,
                ALLOCATOR_KEY_VIEW_TO_SET
                    | ALLOCATOR_TEXT_CONCAT
                    | ALLOCATOR_TEXT_JOIN
                    | ALLOCATOR_TEXT_FINISH
                    | ALLOCATOR_TEXT_REPEAT
                    | ALLOCATOR_TEXT_REPLACE
                    | ALLOCATOR_TEXT_STRIP
                    | ALLOCATOR_TEXT_CASE
                    | ALLOCATOR_TEXT_QUOTE
                    | ALLOCATOR_FIELD_REPR
                    | ALLOCATOR_TEXT_SPLIT
                    | ALLOCATOR_TEXT_SPLIT_WHITESPACE
                    | ALLOCATOR_TEXT_SPLITLINES
            )
        {
            // Reject an ambient context before reading even the operand buffer.
            crate::allocator::bindings::require_supported_context();
        }
        let out = args.add(3).cast_mut();
        if op == ALLOCATOR_LIST_RANGE {
            crate::allocator::bindings::require_supported_context();
            let [handle, source, start, stop] = read_operands::<4>(op, args);
            let allocator = crate::allocator::bindings::borrow_handle(handle);
            out.write(fallible(try_list_slice(
                &mut *(source as *mut Collection),
                start as i64,
                stop as i64,
                &*descriptor,
                CopyDestination::Selected(&allocator),
            )));
            return;
        }
        if op == ALLOCATOR_BYTE_VIEW_TEXT {
            crate::allocator::bindings::require_supported_context();
            let [handle, source, _] = read_operands::<3>(op, args);
            let allocator = crate::allocator::bindings::borrow_handle(handle);
            let bytes = byte_storage::view_bytes(source);
            let result = match std::str::from_utf8(bytes) {
                Ok(text) => strings::try_new_in(text, &allocator).map(|t| wrap(t as u128, 1)),
                Err(_) => Ok(wrap(0, 0)),
            };
            out.write(fallible(result));
            return;
        }
        if op == ALLOCATOR_STRING_PAIR {
            crate::allocator::bindings::require_supported_context();
            let [handle, a, b] = read_operands::<3>(op, args);
            let allocator = crate::allocator::bindings::borrow_handle(handle);
            let parts = [a as *const Text, b as *const Text];
            let result = strings::try_join_range("", parts.into_iter(), Some(&allocator));
            out.write(fallible(result.map(|text| text as u128)));
            return;
        }
        if op == ALLOCATOR_CLIST_NEW {
            let [handle, capacity, _] = read_operands::<3>(op, args);
            let allocator = crate::allocator::bindings::borrow_handle(handle);
            out.write(fallible(clist::with_capacity(
                capacity as i64,
                &*descriptor,
                Some(&allocator),
            )));
            return;
        }
        if (ALLOCATOR_ENCODE_UTF8..=ALLOCATOR_PATH_DISPLAY).contains(&op) {
            crate::allocator::bindings::require_supported_context();
            let [handle, source, arg] = read_operands::<3>(op, args);
            let allocator = crate::allocator::bindings::borrow_handle(handle);
            let result = scoped_io::call(op, source, arg, &*descriptor, &allocator);
            out.write(crate::text_io::result(result));
            return;
        }
        if (SCOPED_TEXT_BASE..=SCOPED_TEXT_BASE + 640).contains(&op) {
            crate::allocator::bindings::require_supported_context();
            let [handle, source, b, c] = read_operands::<4>(op, args);
            let allocator = crate::allocator::bindings::borrow_handle(handle);
            out.write(text_ranges::call(
                op - SCOPED_TEXT_BASE,
                [source, b, c, 0, 0],
                descriptor,
                site,
                CopyDestination::Selected(&allocator),
            ));
            return;
        }
        if op == RESERVED_ROW {
            let [list, mode, value] = read_operands::<3>(op, args);
            let list = &mut *(list as *mut Collection);
            if mode as i64 == ROW_RESERVE {
                out.write(match list.try_reserve_one() {
                    Ok(()) => wrap(0, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                });
            } else {
                reserved_row::stage(list, mode as i64, value);
                out.write(0);
            }
            return;
        }
        if matches!(op, 300..350 | 440..500 | 683..=684 | 698 | SQLITE_ROW_TEXT | SQLITE_ROW_BYTES)
            || allocator_sqlite(op)
        {
            let operands = read_operands::<4>(op, args);
            out.write(match op {
                300..308 => crypto::call(op, operands),
                319 | 349 => crypto_pbkdf2::call(op, operands),
                308..320 => crypto_advanced::call(op, operands),
                320..340 => compress::call(op, operands),
                340..350 => crypto_keys::call(op, operands),
                #[cfg(plenty_runtime_sqlite)]
                _ if allocator_sqlite(op) => sqlite::call(op, operands),
                #[cfg(plenty_runtime_sqlite)]
                440..470 | 683..=684 | 698 | SQLITE_ROW_TEXT | SQLITE_ROW_BYTES => {
                    sqlite::call(op, operands)
                }
                470..500 => tls::call(op, operands),
                _ => crate::fail("invalid runtime operation"),
            });
            return;
        }
        if op == ALLOCATOR_FIELD_REPR {
            let [handle, field, reference, cell] = read_operands::<4>(op, args);
            let allocator = crate::allocator::bindings::borrow_handle(handle);
            let mut scratch = crate::render_buffer::Buffer::selected(
                &allocator,
                reference as *const u128,
                cell as *mut u128,
            );
            render(field, &*descriptor, &mut scratch);
            out.write(if scratch.hook_failed() {
                0
            } else {
                fallible(scratch.finish().and_then(|bytes| {
                    let text = std::str::from_utf8(bytes).expect("renderer emits UTF-8");
                    strings::try_new_in(text, &allocator).map(|t| t as u128)
                }))
            });
            return;
        }
        if op == ALLOCATOR_TEXT_REPLACE {
            let [handle, source, old, new] = read_operands::<4>(op, args);
            let allocator = crate::allocator::bindings::borrow_handle(handle);
            out.write(fallible(
                strings::try_replace_range(
                    text_views::text(source),
                    text_views::text(old),
                    text_views::text(new),
                    Some(&allocator),
                )
                .map(|t| t as u128),
            ));
            return;
        }
        if op == ALLOCATOR_REGISTER {
            out.write(crate::allocator::compiled::register(
                read_operands::<4>(op, args),
                descriptor,
            ));
            return;
        }
        if (ALLOCATOR_BLOCK..=ALLOCATOR_BLOCK_SPLIT).contains(&op) {
            out.write(crate::allocator::bindings::block_operation(
                op,
                read_operands::<4>(op, args),
            ));
            return;
        }
        if op == 10 {
            let range = out.add(1).cast::<Range>();
            range.write(Range::new_at(
                *args as u64,
                *args.add(1) as u64,
                *args.add(2) as i64,
                (*descriptor).key().kind <= b'4',
                site,
            ));
            out.write(range as u128);
            return;
        }
        if op == CLIST_SLICE {
            let [slot, start, stop, step, flags] = read_operands::<5>(op, args);
            out.write(fallible(clist::slice(
                *(slot as *const u128),
                [start, stop, step, flags].map(|word| word as i64),
                &*descriptor,
                None,
            )));
            return;
        }
        if (521..=531).contains(&op) {
            let operands = read_operands::<4>(op, args);
            out.write(clist::call(op, operands, &*descriptor, site));
            return;
        }
        if matches!(op, 170..=183 | 188..=191 | 425..=426 | 230..=239 | 248..=249 | 280..=288) {
            let operands = read_operands::<5>(op, args);
            out.write(byte_storage::call(op, operands, descriptor, site));
            return;
        }
        if (TEXT_VIEW_SUBVIEW..=TEXT_VIEW_SEARCH).contains(&op)
            || matches!(op, TEXT_VIEW_FIND_IN | TEXT_VIEW_ASCII_EQUAL_FOLDED)
        {
            let operands = read_operands::<5>(op, args);
            out.write(text_views::call(op, operands, site));
            return;
        }
        if (TEXT_RANGE_BASE..=TEXT_RANGE_BASE + 640).contains(&op) {
            let operands = read_operands::<5>(op, args);
            out.write(text_ranges::call(
                op - TEXT_RANGE_BASE,
                operands,
                descriptor,
                site,
                CopyDestination::Ordinary,
            ));
            return;
        }
        if allocator_slice(op) {
            let [handle, source, start, stop, step] = read_operands::<5>(op, args);
            // An Option[i64] keeps its Some tag in bit 64 and its index in the low word.
            let present = |bound: u128, flag| if (bound >> 64) & 1 != 0 { flag } else { 0 };
            let flags = present(start, SLICE_START) | present(stop, SLICE_STOP);
            let allocator = crate::allocator::bindings::borrow_handle(handle);
            let (start, stop, step) = (start as i64, stop as i64, step as i64);
            out.write(fallible(if allocator_bytes_slice(op) {
                let bytes = if op == ALLOCATOR_BYTES_SLICE {
                    byte_storage::view_bytes(source)
                } else {
                    byte_storage::source(source)
                };
                byte_storage::slice(bytes, start, stop, step, flags, Some(&allocator))
            } else if allocator_text_slice(op) {
                let owner = source as *const Text;
                let source = if op == ALLOCATOR_TEXT_SLICE {
                    text_views::text(source)
                } else {
                    strings::utf8(&owner)
                };
                let positions = slice_positions(source.chars().count(), start, stop, step, flags);
                strings::try_stepped_slice_range_in(source, positions, Some(&allocator))
                    .map(|text| text as u128)
            } else if op == ALLOCATOR_CLIST_SLICE {
                clist::slice(
                    source,
                    [start, stop, step, flags],
                    &*descriptor,
                    Some(&allocator),
                )
            } else {
                try_view_slice_stepped(
                    source,
                    [start, stop, step, flags],
                    &*descriptor,
                    CopyDestination::Selected(&allocator),
                )
            }));
            return;
        }
        if matches!(op, LIST_SLICE | TEXT_SLICE) {
            let [source, start, stop, step, flags] = read_operands::<5>(op, args);
            let (start, stop, step, flags) = (start as i64, stop as i64, step as i64, flags as i64);
            out.write(if op == LIST_SLICE {
                let source = &*(source as *const Collection);
                fallible(try_list_slice_stepped(
                    source,
                    [start, stop, step, flags],
                    &*descriptor,
                    CopyDestination::Ordinary,
                ))
            } else {
                let text = source as *const Text;
                let positions =
                    slice_positions(strings::scalar_len(text) as usize, start, stop, step, flags);
                fallible(strings::try_stepped_slice(text, positions).map(|t| t as u128))
            });
            return;
        }
        if op == DICT_LAZY_FINISH {
            let [owner, key, value, state] = read_operands::<4>(op, args);
            out.write(lazy_finish(owner, key, value, state));
            return;
        }
        if op == 197 || op == 503 {
            let operands = read_operands::<5>(op, args);
            out.write(process::spawn_call(operands, descriptor, op == 503));
            return;
        }
        if matches!(op, 419..=423 | 427..=431) {
            let operands = read_operands::<5>(op, args);
            out.write(readiness::call(op, operands, descriptor));
            return;
        }
        if (410..440).contains(&op) {
            let operands = read_operands::<5>(op, args);
            out.write(net::call(op, operands, descriptor));
            return;
        }
        if (770..786).contains(&op) {
            let operands = read_operands::<5>(op, args);
            out.write(pool::call(op, operands));
            return;
        }
        if op == 24 {
            out.write(0);
            let ready = plenty_generator_resume(*args as *mut Generator, out);
            out.write(wrap(out.read(), ready as u64));
            return;
        }
        let [a, b, value] = read_operands::<3>(op, args);
        out.write(collection_at(op, a, b, value, descriptor, site));
    }
}

#[cfg(test)]
pub(crate) unsafe fn collection(
    op: i64,
    a: u128,
    b: u128,
    value: u128,
    descriptor: *const Type,
) -> u128 {
    unsafe { collection_at(op, a, b, value, descriptor, std::ptr::null()) }
}

/// Finish a private lazy probe after the generated factory has returned.
unsafe fn lazy_finish(a: u128, b: u128, value: u128, state: u128) -> u128 {
    unsafe {
        // No Rust reference survives across the user factory call.
        // Its source-level exclusive loan keeps this table unchanged.
        let c = &mut *(*(a as *const u128) as *mut Collection);
        let state = state as *const u128;
        let vacant = *state.add(2) as u64;
        let slot = Slot {
            found: None,
            hashed: true,
            hash: *state.add(1) as u64,
            vacant: (vacant != u64::MAX).then_some(vacant as usize),
            table_len: *state.add(3) as usize,
        };
        let added = c.try_add(b, value, slot);
        if added.is_err() {
            release(b, c.ty().key());
            release(value, c.ty().value.expect("dictionary value"));
        }
        c.get_or_insert_result(added.map(|index| (index, false)))
    }
}

/// `site` locates the operation in a trap; null prints the message alone.
// Inlined so each operation's entry symbol keeps only its own arm.
#[inline(always)]
pub(crate) unsafe fn collection_at(
    op: i64,
    a: u128,
    b: u128,
    value: u128,
    descriptor: *const Type,
    site: *const crate::Site,
) -> u128 {
    // SAFETY: the independent compiler checker supplies each opcode's declared
    // types and arity. No general Rust reference is returned to generated code.
    unsafe {
        // Reject unsupported allocator contexts before even inspecting the type
        // descriptor: it may belong to storage the context cannot safely use.
        if matches!(
            op,
            ALLOCATOR_BYTES_SLICE | ALLOCATOR_TEXT_SLICE | ALLOCATOR_CLIST_SLICE
        ) {
            // This five-input operation must enter through `operation`. Never
            // inspect a descriptor/operand if a host uses the wrong entry.
            crate::allocator::bindings::require_supported_context();
            crate::fail("selected slice requires five operands");
        }
        if allocator_sqlite(op) {
            crate::allocator::bindings::require_supported_context();
            crate::fail("selected SQLite operation requires the SQLite runtime entry");
        }
        if matches!(op, ALLOCATOR_TEXT_REPLACE | ALLOCATOR_FIELD_REPR) {
            crate::allocator::bindings::require_supported_context();
            crate::fail("selected text operation requires four operands");
        }
        if op == ALLOCATOR_TEXT_SPLIT_WHITESPACE {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(try_text_pieces_in(
                text_views::text(b).split_whitespace(),
                &*descriptor,
                CopyDestination::Selected(&allocator),
            ));
        }
        if op == ALLOCATOR_TEXT_SPLITLINES {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(try_text_pieces_in(
                crate::text_lines::Lines::new(text_views::text(b), value != 0),
                &*descriptor,
                CopyDestination::Selected(&allocator),
            ));
        }
        if op == ALLOCATOR_TEXT_SPLIT {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            let separator = text_views::text(value);
            if separator.is_empty() {
                crate::fail("string split requires a nonempty separator");
            }
            return fallible(try_text_pieces_in(
                text_views::text(b).split(separator),
                &*descriptor,
                CopyDestination::Selected(&allocator),
            ));
        }
        if allocator_snapshot(op) {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(try_dictionary_snapshot(
                &mut *(b as *mut Collection),
                &*descriptor,
                op == ALLOCATOR_INTO_VALUES,
                CopyDestination::Selected(&allocator),
            ));
        }
        if op == ALLOCATOR_TEXT_QUOTE {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(
                strings::try_quote_in(text_views::text(b), &allocator).map(|t| t as u128),
            );
        }
        if op == ALLOCATOR_TEXT_CASE {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(
                strings::try_case_range(text_views::text(b), value != 0, Some(&allocator))
                    .map(|t| t as u128),
            );
        }
        if op == ALLOCATOR_TEXT_STRIP {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(
                strings::try_strip_range(
                    text_views::text(b),
                    value & 1 != 0,
                    value & 2 != 0,
                    Some(&allocator),
                )
                .map(|t| t as u128),
            );
        }
        if op == ALLOCATOR_TEXT_REPEAT {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(
                strings::try_repeat_range(text_views::text(b), value as i64, Some(&allocator))
                    .map(|t| t as u128),
            );
        }
        if op == ALLOCATOR_TEXT_FINISH {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            let bytes = byte_storage::view_bytes(b);
            let result = if value != 0 {
                strings::try_decode_lossy_in(bytes, &allocator)
            } else {
                let text = std::str::from_utf8(bytes)
                    .unwrap_or_else(|_| crate::fail("invalid UTF-8 in text join scratch"));
                strings::try_new_in(text, &allocator)
            };
            return fallible(result.map(|t| t as u128));
        }
        if op == ALLOCATOR_TEXT_JOIN {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(
                text_ranges::join_view(text_views::text(b), value, &*descriptor, Some(&allocator))
                    .map(|t| t as u128),
            );
        }
        if op == ALLOCATOR_TEXT_CONCAT {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(
                strings::try_concat_range_in(
                    text_views::text(b),
                    text_views::text(value),
                    Some(&allocator),
                )
                .map(|text| text as u128),
            );
        }
        if allocator_copy(op) {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            let destination = CopyDestination::Selected(&allocator);
            let destination = if op == ALLOCATOR_PROMOTE {
                CopyDestination::Promote(&allocator)
            } else {
                destination
            };
            return fallible(try_copy(b, &*descriptor, value as *mut u128, destination));
        }
        if op == ALLOCATOR_KEY_VIEW_TO_SET {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(allocator_owners::try_key_view_to_set_in(
                &allocator,
                &*(b as *const Collection),
                &*descriptor,
            ));
        }
        let algebra = match op {
            ALLOCATOR_SET_UNION => Some(SET_UNION),
            ALLOCATOR_SET_INTERSECTION => Some(SET_INTERSECTION),
            ALLOCATOR_SET_DIFFERENCE => Some(SET_DIFFERENCE),
            ALLOCATOR_SET_SYMMETRIC_DIFFERENCE => Some(SET_SYMMETRIC_DIFFERENCE),
            _ => None,
        };
        if let Some(algebra) = algebra {
            let allocator = crate::allocator::bindings::borrow_handle(a);
            return fallible(allocator_owners::try_set_algebra_in(
                &allocator,
                &*(b as *const Collection),
                &*(value as *const Collection),
                algebra,
                &*descriptor,
            ));
        }
        if matches!(op, ALLOCATOR_READ | ALLOCATOR_ENTER | ALLOCATOR_RESTORE) {
            return crate::allocator::bindings::operation(op, a, b, descriptor);
        }
        if op == ALLOCATOR_SCRATCH {
            return crate::allocator::bindings::scratch(a, b as i64, value);
        }
        if matches!(
            op,
            ALLOCATOR_SYSTEM..=ALLOCATOR_LIST | ALLOCATOR_BOX | ALLOCATOR_DICT_SET
        ) {
            return crate::allocator::bindings::operation(op, a, b, descriptor);
        }
        // A box descriptor is never a range or a string. A bulk box
        // needs no inspection of the descriptor at all.
        if op == 120 {
            box_take(a as *mut Boxed, &*descriptor);
            return 0;
        }
        if !descriptor.is_null() && (*descriptor).kind == b'R' {
            let signed = (*descriptor).key().kind <= b'4';
            match op {
                4 | 6 => {
                    let range = &*(a as *const Range);
                    return range.at(index(b as i64, range.len as usize, site), signed);
                }
                5 => return (*(a as *const Range)).len as u128,
                7 => return (*(b as *const Range)).contains(a, signed) as u128,
                _ => {}
            }
        }
        if op == 33 {
            return fallible(try_copy(
                a,
                &*descriptor,
                b as *mut u128,
                CopyDestination::Ordinary,
            ));
        }
        // A `bytes` literal: immortal read-only data in the text layout,
        // indexed by byte with the list index rules.
        if !descriptor.is_null() && (*descriptor).kind == b'y' && matches!(op, 4..=7) {
            return match op {
                5 => strings::byte_len(a as *const Text) as u128,
                7 => strings::bytes(&(b as *const Text)).contains(&(a as u8)) as u128,
                _ => {
                    let text = a as *const Text;
                    let data = strings::bytes(&text);
                    data[index(b as i64, data.len(), site)] as u128
                }
            };
        }
        // A newtype over str takes the generic paths: a class export adapter
        // relocates it with op 117, which is not a string operation.
        if !descriptor.is_null()
            && (*descriptor).kind == b's'
            && (*descriptor).wrapper.is_none()
            && !matches!(op, 35 | 110 | 111 | 122)
        {
            let text = a as *const Text;
            return match op {
                5 => strings::scalar_len(text) as u128,
                12 => strings::byte_len(text) as u128,
                13 => strings::at_byte(text, b as usize) as u128,
                4 | 6 => strings::at(text, b as i64, site) as u128,
                7 => strings::plenty_contains(b as *const Text, text) as u128,
                _ => crate::fail("invalid string operation"),
            };
        }
        match op {
            150..=164 | 630..=634 => filesystem::call(op, a, b, descriptor),
            620..=621 => file_lock::call(op, a, b, descriptor),
            260..=273 | 516..=518 | 610..=611 => {
                filesystem::rooted_call(op, a, b, value, descriptor)
            }
            512..=514 => watch::call(op, a, b, descriptor),
            184..=187 => crate::time::call(op, a),
            640 => crate::system::call() as u64 as u128,
            193..=199 | 228..=229 | 500..=502 => process::call(op, a, b, value, descriptor),
            224..=227 => crate::unicode::call(op, a, b, value),
            390 => crate::text_io::result(crate::files::wait_ready(
                a as *const crate::files::File,
                b as u8,
                value as u64,
            )),
            391 => crate::text_io::result(crate::files::wait_ready(
                a as *const crate::files::File,
                b as u8,
                0,
            )),
            360..=365 | 367 => crate::regex::call(op, a, b, value),
            366 => strings::ascii_equal_folded(a as *const Text, b as *const Text) as u128,
            192 => crate::text_io::result(crate::files::seek_bytes(
                a as *mut crate::files::File,
                b as u8,
                value as i64,
            )),
            // Lookups that lend an element read through `&Collection`; see
            // `Entries::slot_address`.
            112 => {
                let owner = *(a as *const u128);
                let c = &*(owner as *const Collection);
                let position = if c.ty().kind == b'L' {
                    index(b as i64, c.entries.len(), site)
                } else {
                    c.find(b).unwrap_or_else(|| {
                        crate::fail_kind_at(
                            crate::actor_heap::TrapKind::Index,
                            site,
                            format_args!("dictionary key not found"),
                        )
                    })
                };
                c.entries.slot_address(position, c.ty().kind != b'L') as u128
            }
            // Only a valid position transfers ownership to try_insert_at.
            LIST_INSERT => {
                let c = &mut *(a as *mut Collection);
                match insertion_index(b as i64, c.entries.len()) {
                    None => (LIST_INSERT_OUT_OF_RANGE as u128) << 64,
                    Some(position) => match c.try_insert_at(position, value) {
                        Ok(()) => wrap(0, 0),
                        // Err(AllocError | IndexError[T]), allocation is member 0.
                        Err(error) => wrap(wrap(wrap(0, error as u64), 0), 1),
                    },
                }
            }
            // `dict.get_or_insert`: Ok(the value slot's address) or Err(AllocError).
            // A hit sets the high word to `GET_OR_INSERT_HIT`, which generated
            // code tests to release its copyable operands and then clears.
            DICT_GET_OR_INSERT => get_or_insert(a as *const u128, b, value),
            DICT_LAZY_PROBE => {
                let c = &*(*(a as *const u128) as *const Collection);
                let slot = c.locate(b);
                let state = value as *mut u128;
                let hit = slot
                    .found
                    .map_or(0, |index| c.entries.slot_address(index, true) as u64);
                state.write(hit as u128);
                state.add(1).write(slot.hash as u128);
                state
                    .add(2)
                    .write(slot.vacant.map_or(u64::MAX, |bucket| bucket as u64) as u128);
                state.add(3).write(slot.table_len as u128);
                value
            }
            DICT_LAZY_HIT => *(a as *const u128),

            DICT_GET_OR_INSERT_BYTES => {
                let words = plenty_dict_get_or_insert_bytes(
                    a as *const u128,
                    b as u64 as usize as *const u8,
                    (b >> 64) as u64,
                    value as u64,
                    (value >> 64) as u64,
                );
                u128::from(words.1) << 64 | u128::from(words.0)
            }
            // `list.get_ref` and `list.get_mut`: the row's address, or Nothing
            // outside the list; never traps.
            LIST_GET_REF => {
                let owner = *(a as *const u128);
                let c = &*(owner as *const Collection);
                match checked_index(b as i64, c.entries.len()) {
                    Some(index) => wrap(c.entries.slot_address(index, false) as u128, 1),
                    None => wrap(0, 0),
                }
            }
            // `dict.get_ref` and `dict.get_mut`: the value slot's address, or
            // Nothing; never traps.
            113 | DICT_VIEW_BORROW => {
                let owner = *(a as *const u128);
                let c = &*(owner as *const Collection);
                match if op == DICT_VIEW_BORROW {
                    c.find_view(b)
                } else {
                    c.find(b)
                } {
                    Some(position) => wrap(c.entries.slot_address(position, true) as u128, 1),
                    None => wrap(0, 0),
                }
            }
            114 => strings::at(a as *const Text, b as i64, site) as u128,
            167 => {
                let collection = &*(a as *const Collection);
                if collection.len() != b as usize {
                    crate::fail_at(
                        site,
                        format_args!(
                            "unpacking requires exactly {} list elements; got {}",
                            b,
                            collection.len()
                        ),
                    );
                }
                0
            }
            110 | 111 | 166 => {
                #[cfg(feature = "allocation-checks")]
                if op == 111
                    && (*descriptor).kind == b's'
                    && strings::bytes(&(a as *const Text)).starts_with(b"__test_")
                {
                    crate::io::print_test_marker(a as *const Text);
                    return wrap(0, 0);
                }
                if op == 111 && (*descriptor).kind == b't' {
                    // A `&substr` prints its text, as a string does.
                    let mut stdout = std::io::stdout().lock();
                    return crate::text_io::result(
                        stdout
                            .write_all(text_views::bytes(a))
                            .and_then(|()| stdout.write_all(b"\n"))
                            .map(|()| 0)
                            .map_err(crate::text_io::Error::from),
                    );
                }
                if op == 111 && (*descriptor).raw_text() {
                    // A string already has its final byte representation. Printing
                    // it needs no formatting buffer, including inside destructors. A
                    // newtype over str formats as the class instead.
                    let mut stdout = std::io::stdout().lock();
                    return crate::text_io::result(
                        stdout
                            .write_all(strings::bytes(&(a as *const Text)))
                            .and_then(|()| stdout.write_all(b"\n"))
                            .map(|()| 0)
                            .map_err(crate::text_io::Error::from),
                    );
                }
                // With formatting adapters, `b` is the cell for a method's
                // error, and the compiler reads the result from it on failure.
                let mut out = crate::render_buffer::Buffer::hooked(b as *mut u128);
                // A top-level `print` argument uses its type's `display`.
                let top = |value: u128, ty: &Type, out: &mut crate::render_buffer::Buffer| match ty
                    .display
                {
                    Some(display) if op != 110 && out.hooks() => {
                        format(|v, result| display(v, result), value, ty, out)
                    }
                    _ if op != 110 && ty.quantity.is_some() => {
                        render(value, ty.wrapper.unwrap().fields[0], out);
                        let symbol = ty.quantity.unwrap();
                        if !symbol.is_empty() {
                            out.push(b' ');
                            out.extend_from_slice(symbol.as_bytes());
                        }
                    }
                    _ => render(value, ty, out),
                };
                if op == 166 {
                    let ty = &*descriptor;
                    let mut item = |i: usize, value: u128, field: &Type| {
                        if i != 0 {
                            out.push(b' ');
                        }
                        if field.raw_text() {
                            out.extend_from_slice(strings::bytes(&(value as *const Text)));
                        } else if field.kind == b't' {
                            out.extend_from_slice(text_views::bytes(value));
                        } else {
                            top(value, field, &mut out);
                        }
                    };
                    for (i, field) in ty.variants[0].fields.iter().enumerate() {
                        item(i, (a as *const u128).add(i).read(), field);
                    }
                } else {
                    top(a, &*descriptor, &mut out);
                }
                if out.hook_failed() {
                    return 0;
                }
                if op == 111 || op == 166 {
                    out.push(b'\n');
                    let result =
                        out.finish()
                            .map_err(crate::text_io::Error::from)
                            .and_then(|bytes| {
                                std::io::stdout()
                                    .lock()
                                    .write_all(bytes)
                                    .map(|()| 0)
                                    .map_err(crate::text_io::Error::from)
                            });
                    crate::text_io::result(result)
                } else {
                    match out.finish().and_then(|bytes| {
                        strings::try_new(std::str::from_utf8(bytes).expect("renderer emits UTF-8"))
                    }) {
                        Ok(text) => wrap(text as u128, 0),
                        Err(error) => wrap(wrap(0, error as u64), 1),
                    }
                }
            }
            515 => crate::text_io::result(filesystem::contiguous(a).and_then(|path| {
                crate::files::open_bytes(
                    &path,
                    text_views::text(b),
                    (*descriptor).variants[0].fields[0],
                )
            })),
            89 => crate::text_io::result(crate::files::open(
                text_views::text(a),
                text_views::text(b),
                (*descriptor).variants[0].fields[0],
            )),
            90 => crate::text_io::result(crate::files::close(a as *mut crate::files::File)),
            91 => crate::files::closed(a as *const crate::files::File) as u128,
            99 | 100 => crate::text_io::result(crate::files::capability(
                a as *const crate::files::File,
                op == 100,
            )),
            92 => crate::text_io::result(crate::files::read(a as *mut crate::files::File)),
            101 => crate::text_io::result(crate::files::tell(a as *mut crate::files::File)),
            106 => crate::text_io::result(write_file_lines(
                a as *mut crate::files::File,
                b as *const Collection,
            )),
            105 => crate::text_io::result(crate::files::readlines(
                a as *mut crate::files::File,
                (*descriptor).variants[0].fields[0],
            )),
            103 | 104 => crate::text_io::result(crate::files::truncate(
                a as *mut crate::files::File,
                (op == 104).then_some(b as i64),
            )),
            102 => {
                crate::text_io::result(crate::files::seek(a as *mut crate::files::File, b as u64))
            }
            96 => crate::text_io::result(crate::files::readline(a as *mut crate::files::File)),
            97 | 98 => crate::text_io::result(crate::files::read_sized(
                a as *mut crate::files::File,
                b as i64,
                op == 98,
            )),
            93 => crate::text_io::result(crate::files::write(
                a as *mut crate::files::File,
                strings::utf8(&(b as *const Text)),
            )),
            94 | 95 => {
                crate::text_io::result(crate::files::flush(a as *mut crate::files::File, op == 95))
            }
            87 | 88 => crate::text_io::result(crate::text_io::write_text(
                strings::utf8(&(a as *const Text)),
                strings::utf8(&(b as *const Text)),
                op == 88,
            )),
            86 => crate::text_io::result(crate::text_io::read_text(strings::utf8(
                &(a as *const Text),
            ))),
            85 => crate::text_io::result(crate::text_io::arguments(
                (*descriptor).variants[0].fields[0],
            )),
            84 => crate::text_io::input(),
            142..=149 => crate::text_io::result(bytes::call(op, a, b, descriptor)),
            80 | 82 => crate::io::write_stream(text_views::text(a), op == 82),
            510 => crate::io::report_write(a, b as i64),
            511 => crate::io::is_terminal(a as u8) as u128,
            617 => crate::io::enable_ansi_stdout() as u128,
            81 | 83 => crate::io::flush_stream(op == 83),
            79 => match crate::numbers::format(a, (*descriptor).kind) {
                Ok(text) => wrap(text as u128, 0),
                Err(error) => wrap(wrap(0, error as u64), 1),
            },
            78 => crate::numbers::parse(strings::utf8(&(a as *const Text)), (*descriptor).kind),
            76 | 77 => {
                let a_text = a as *const Text;
                let source = strings::utf8(&a_text);
                if op == 76 {
                    source.is_ascii() as u128
                } else {
                    (!source.is_empty() && source.chars().all(char::is_whitespace)) as u128
                }
            }
            73..=75 => {
                let list = &*(a as *const Collection);
                let matches = |entry: &Entry| equal(entry.key, b, list.ty().key());
                if op == 73 {
                    list.entries.iter().filter(|entry| matches(entry)).count() as u128
                } else {
                    let index = if op == 74 {
                        list.entries.iter().position(|entry| matches(&entry))
                    } else {
                        list.entries.iter().rposition(|entry| matches(&entry))
                    };
                    match index {
                        Some(index) => wrap(index as u128, 1),
                        None => wrap(0, 0),
                    }
                }
            }
            71 | 72 => {
                let a_text = a as *const Text;
                let source = strings::utf8(&a_text);
                let b_text = b as *const Text;
                let affix = strings::utf8(&b_text);
                let trimmed = if op == 71 {
                    source.strip_prefix(affix)
                } else {
                    source.strip_suffix(affix)
                }
                .unwrap_or(source);
                match strings::try_new(trimmed) {
                    Ok(text) => wrap(text as u128, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            69 | 70 => {
                let target = &mut *(a as *mut Collection);
                let other = &*(b as *const Collection);
                if let (Some(left), Some(right)) = (target.entries.bits(), other.entries.bits()) {
                    target.entries.set_bits(if op == 69 {
                        left & right
                    } else {
                        left & !right
                    });
                    return 0;
                }
                target.retain_members(other, op == 69);
                0
            }
            SET_UNION..=SET_SYMMETRIC_DIFFERENCE
            | KEY_VIEW_UNION..=KEY_VIEW_SYMMETRIC_DIFFERENCE => {
                let (left, right) = (&*(a as *const Collection), &*(b as *const Collection));
                let (op, result_type) = match op {
                    KEY_VIEW_UNION => (SET_UNION, &*descriptor),
                    KEY_VIEW_INTERSECTION => (SET_INTERSECTION, &*descriptor),
                    KEY_VIEW_DIFFERENCE => (SET_DIFFERENCE, &*descriptor),
                    KEY_VIEW_SYMMETRIC_DIFFERENCE => (SET_SYMMETRIC_DIFFERENCE, &*descriptor),
                    _ => (op, &*left.ty),
                };
                match try_set_algebra(left, right, op, result_type) {
                    Ok(set) => wrap(set, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            KEY_VIEW_TO_SET => {
                let source = &*(a as *const Collection);
                match try_members_copy(source, &*descriptor, CopyDestination::Ordinary) {
                    Ok(set) => wrap(set, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            SET_IS_SUBSET..=SET_IS_DISJOINT | KEY_VIEW_EQUAL => {
                let (left, right) = (&*(a as *const Collection), &*(b as *const Collection));
                if let (Some(left), Some(right)) = (left.entries.bits(), right.entries.bits()) {
                    return match op {
                        KEY_VIEW_EQUAL => left == right,
                        SET_IS_SUBSET => (left & !right).is_empty(),
                        SET_IS_SUPERSET => (right & !left).is_empty(),
                        _ => (left & right).is_empty(),
                    } as u128;
                }
                let result = match op {
                    KEY_VIEW_EQUAL => {
                        left.entries.len() == right.entries.len()
                            && left
                                .entries
                                .iter()
                                .all(|entry| right.find(entry.key).is_some())
                    }
                    SET_IS_SUBSET => {
                        left.entries.len() <= right.entries.len()
                            && left
                                .entries
                                .iter()
                                .all(|entry| right.find(entry.key).is_some())
                    }
                    SET_IS_SUPERSET => {
                        right.entries.len() <= left.entries.len()
                            && right
                                .entries
                                .iter()
                                .all(|entry| left.find(entry.key).is_some())
                    }
                    _ => {
                        let (small, large) = if left.entries.len() <= right.entries.len() {
                            (left, right)
                        } else {
                            (right, left)
                        };
                        small
                            .entries
                            .iter()
                            .all(|entry| large.find(entry.key).is_none())
                    }
                };
                result as u128
            }
            // The compiler passes `b` consumed and drops it after this call
            // whatever the outcome: on failure `try_update` leaves its entries
            // but clears its index, so it must not be used again.
            60 | 61 => match (*(a as *mut Collection)).try_update(&mut *(b as *mut Collection)) {
                Ok(()) => wrap(0, 0),
                Err(error) => wrap(wrap(0, error as u64), 1),
            },
            59 => match (*(a as *mut Collection)).try_extend(&mut *(b as *mut Collection)) {
                Ok(()) => wrap(0, 0),
                Err(error) => wrap(wrap(0, error as u64), 1),
            },
            58 => {
                let c = &mut *(a as *mut Collection);
                let ty = &*c.ty;
                c.table.clear();
                if ty.entries_own_nothing() {
                    c.entries.clear();
                    return 0;
                }
                // Drain preserves allocated capacity. Clear the visible length
                // before invoking cleanup, then destroy entries in source order.
                for entry in c.entries.drain() {
                    release(entry.key, ty.key());
                    if let Some(value) = ty.value {
                        release(entry.value, value);
                    }
                }
                0
            }
            126 => {
                let c = &mut *(a as *mut Collection);
                let len = c.entries.len();
                c.entries
                    .swap(index(b as i64, len, site), index(value as i64, len, site));
                0
            }
            127 => {
                let c = &mut *(a as *mut Collection);
                sort_elements(c.entries.dense_rows(), (*c.ty).key(), b != 0);
                0
            }
            57 => {
                (*(a as *mut Collection)).entries.reverse();
                0
            }
            56 => match strings::try_repeat(a as *const Text, b as i64) {
                Ok(text) => wrap(text as u128, 0),
                Err(error) => wrap(wrap(0, error as u64), 1),
            },
            53..=55 => match strings::try_strip(a as *const Text, op != 55, op != 54) {
                Ok(text) => wrap(text as u128, 0),
                Err(error) => wrap(wrap(0, error as u64), 1),
            },
            52 => strings::plenty_text_count(a as *const Text, b as *const Text) as u128,
            50 | 51 => {
                let (a, b) = (a as *const Text, b as *const Text);
                let found = if op == 50 {
                    strings::plenty_text_find(a, b)
                } else {
                    strings::plenty_text_rfind(a, b)
                };
                match found {
                    u64::MAX => wrap(0, 0),
                    index => wrap(index as u128, 1),
                }
            }
            48 => strings::plenty_text_starts_with(a as *const Text, b as *const Text) as u128,
            49 => strings::plenty_text_ends_with(a as *const Text, b as *const Text) as u128,
            47 => {
                match strings::try_replace(a as *const Text, b as *const Text, value as *const Text)
                {
                    Ok(text) => wrap(text as u128, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            46 => match strings::try_slice(a as *const Text, b as i64, value as i64) {
                Ok(text) => wrap(text as u128, 0),
                Err(error) => wrap(wrap(0, error as u64), 1),
            },
            45 => match try_list_slice(
                &mut *(a as *mut Collection),
                b as i64,
                value as i64,
                &*descriptor,
                CopyDestination::Ordinary,
            ) {
                Ok(list) => wrap(list, 0),
                Err(error) => wrap(wrap(0, error as u64), 1),
            },
            43 | 44 => {
                // Result[list[element], AllocError] carries the snapshot layout.
                let ty = (*descriptor).variants[0].fields[0];
                match try_dictionary_snapshot(
                    &mut *(a as *mut Collection),
                    ty,
                    op == 44,
                    CopyDestination::Ordinary,
                ) {
                    Ok(list) => wrap(list, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            37 => match strings::scalar(a as *const Text, b as i64) {
                Some(text) => wrap(text as u128, 1),
                None => wrap(0, 0),
            },
            107 => {
                let ty = (*descriptor).variants[0].fields[0];
                let a_text = a as *const Text;
                let pieces = crate::text_lines::Lines::new(strings::utf8(&a_text), b != 0);
                match try_text_pieces(pieces, ty) {
                    Ok(list) => wrap(list, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            129 => {
                let ty = (*descriptor).variants[0].fields[0];
                let text = a as *const Text;
                match try_text_pieces(strings::utf8(&text).split_whitespace(), ty) {
                    Ok(list) => wrap(list, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            130 => {
                let text = a as *const Text;
                let mut characters = strings::utf8(&text).chars();
                match (characters.next(), characters.next()) {
                    (Some(character), None) => wrap(character as u128, 0),
                    _ => wrap(wrap(0, 0), 1),
                }
            }
            131 => match strings::from_codepoint(a as u32) {
                Some(text) => wrap(text as u128, 0),
                None => wrap(wrap(0, 1), 1),
            },
            132 => {
                let a = a as *const Text;
                let b = b as *const Text;
                match strings::utf8(&a).cmp(strings::utf8(&b)) {
                    std::cmp::Ordering::Less => (-1i64) as u128,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                }
            }
            133 | 134 | 138 => {
                let text = a as *const Text;
                let source = strings::utf8(&text);
                // Byte tests suffice: no byte of a multi-byte scalar is ASCII.
                (!source.is_empty()
                    && source.bytes().all(|byte| match op {
                        133 => byte.is_ascii_digit(),
                        134 => byte.is_ascii_alphabetic(),
                        138 => byte.is_ascii_alphanumeric(),
                        _ => unreachable!("text classification operation"),
                    })) as u128
            }
            135 | 136 => match strings::try_case(a as *const Text, op == 136) {
                Ok(text) => wrap(text as u128, 0),
                Err(error) => wrap(wrap(0, error as u64), 1),
            },
            36 => {
                // The compiler supplies Result[list[str], AllocError] metadata.
                let ty = (*descriptor).variants[0].fields[0];
                match try_split(a as *const Text, b as *const Text, ty, site) {
                    Ok(list) => wrap(list, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            34 | 35 => {
                let result = if op == 34 {
                    strings::try_concat(a as *const Text, b as *const Text)
                } else {
                    // The compiler supplies the iterable's metadata.
                    let separator = a as *const Text;
                    match (*descriptor).kind {
                        b's' => strings::try_join_scalars(separator, b as *const Text),
                        b'G' => strings::try_join_generator(
                            separator,
                            b as *mut Generator,
                            (*descriptor).key.is_some_and(|item| item.kind == b'r'),
                        ),
                        _ => {
                            let source = &*(b as *const Collection);
                            if (*descriptor).key.is_some_and(|item| item.kind == b't') {
                                strings::try_join_str_slices(
                                    strings::utf8(&separator),
                                    source
                                        .entries
                                        .iter()
                                        .map(|entry| text_views::text(entry.key)),
                                    None,
                                )
                            } else {
                                strings::try_join(
                                    Some(separator),
                                    source.entries.iter().map(|entry| entry.key as *const Text),
                                )
                            }
                        }
                    }
                };
                match result {
                    Ok(text) => wrap(text as u128, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            32 => {
                let result = if (a as i64) < 0 {
                    Err(AllocError::CapacityOverflow)
                } else {
                    try_collection_new(&*descriptor, a as usize)
                };
                match result {
                    Ok(collection) => wrap(collection as u128, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            26 => {
                retain(a, &*descriptor);
                0
            }
            27 => {
                release(a, &*descriptor);
                0
            }
            SET_INSERT => {
                let c = &mut *(a as *mut Collection);
                fallible(c.try_adopt(b, 0).map(u128::from))
            }
            HASH_INSERT_WITHIN => {
                // A set passes no value operand; its payload word is zero.
                let c = &mut *(a as *mut Collection);
                let value = if (*c.ty).value.is_some() { value } else { 0 };
                u128::from(c.store_within(b, value))
            }
            LIST_PUSH_WITHIN => {
                // `FixedList` checks its capacity first; growing here would
                // break its promise of no allocation after construction.
                let c = &mut *(a as *mut Collection);
                if c.entries.len() >= c.entries.capacity() {
                    crate::fail("FixedList: append beyond its reserved storage");
                }
                // A list has no hash table or bit rows, and the row is
                // reserved, so this skips `try_adopt`'s reservation path.
                c.entries.push(Entry { key: b, value: 0 });
                0
            }
            28 | 29 => {
                let c = &mut *(a as *mut Collection);
                let result = if op == 28 {
                    if (b as i64) < 0 {
                        Err(AllocError::CapacityOverflow)
                    } else {
                        c.try_reserve(b as usize)
                    }
                } else {
                    c.try_adopt(b, value).map(|_| ())
                };
                match result {
                    Ok(()) => wrap(0, 0),
                    Err(error) => wrap(wrap(0, error as u64), 1),
                }
            }
            42 => {
                let c = &*(a as *const Collection);
                match checked_index(b as i64, c.entries.len()) {
                    Some(index) => {
                        let value = c.entries.get(index).key;
                        retain(value, c.ty().key());
                        wrap(value, 1)
                    }
                    None => wrap(0, 0),
                }
            }
            40 => {
                let c = &mut *(a as *mut Collection);
                match checked_index(b as i64, c.entries.len()) {
                    Some(index) => wrap(c.entries.remove(index).key, 1),
                    None => wrap(0, 0),
                }
            }
            41 => (*(a as *mut Collection)).remove(b).is_some() as u128,
            SET_POP => match (*(a as *mut Collection)).pop_member() {
                Some(key) => wrap(key, 1),
                None => wrap(0, 0),
            },
            39 => match (*(a as *mut Collection)).remove(b) {
                Some(value) => wrap(value, 1),
                None => wrap(0, 0),
            },
            DICT_VIEW_CONTAINS => (&*(b as *const Collection)).find_view(a).is_some() as u128,
            38 | DICT_VIEW_GET => {
                let c = &*(a as *const Collection);
                match if op == DICT_VIEW_GET {
                    c.find_view(b)
                } else {
                    c.find(b)
                } {
                    Some(i) => {
                        let value = c.entries.get(i).value;
                        retain(value, c.ty().value());
                        wrap(value, 1)
                    }
                    None => wrap(0, 0),
                }
            }
            123 => (*(a as *const Collection))
                .entries
                .first()
                .map_or(0, |i| i as u128 + 1),
            124 => (*(a as *const Collection))
                .entries
                .next(b as usize - 1)
                .map_or(0, |i| i as u128 + 1),
            125 | DICT_ITER_VALUE => {
                // Owned hash iteration transfers affine fields. Retaining an
                // observation and then relocating it would duplicate cleanup
                // state instead of transferring the destructor obligation.
                let c = &mut *(a as *mut Collection);
                let index = b as usize - 1;
                let value_field = op == DICT_ITER_VALUE;
                let entry = c.entries.get(index);
                let (field, ty) = if value_field {
                    (entry.value, c.ty().value())
                } else {
                    (entry.key, c.ty().key())
                };
                if ty.affine {
                    c.entries.set(index, value_field, 0);
                } else {
                    retain(field, ty);
                }
                field
            }
            140 => {
                let owner = *(a as *const u128);
                let c = &mut *(owner as *mut Collection);
                c.entries.key_ref(b as usize - 1) as u128
            }
            4 | 6 => {
                let c = &*(a as *const Collection);
                if op == 4 && c.ty().kind == b'D' {
                    let i = c.find(b).unwrap_or_else(|| {
                        crate::fail_kind_at(
                            crate::actor_heap::TrapKind::Index,
                            site,
                            format_args!("dictionary key not found"),
                        )
                    });
                    retain(c.entries.get(i).value, c.ty().value());
                    c.entries.get(i).value
                } else {
                    c.at(index(b as i64, c.len(), site))
                }
            }
            5 => (*(a as *const Collection)).len() as u128,
            LIST_CAPACITY => (*(a as *const Collection)).entries.capacity() as u128,
            15 => {
                let c = &mut *(a as *mut Collection);
                if c.ty().kind != b'L' {
                    crate::fail("owned iteration requires a list");
                }
                let i = index(b as i64, c.len(), site);
                {
                    let value = c.entries.get(i).key;
                    c.entries.set(i, false, 0);
                    value
                }
            }
            7 => {
                let c = &*(b as *const Collection);
                if c.ty().kind != b'L' {
                    c.find(a).is_some() as u128
                } else {
                    c.entries
                        .iter()
                        .any(|entry| equal(a, entry.key, c.ty().key())) as u128
                }
            }
            8 => equal(
                a,
                b,
                if descriptor.is_null() {
                    value_type(a)
                } else {
                    &*descriptor
                },
            ) as u128,
            117 => ranges::copy_payload(a, &*descriptor, b as *mut Range),
            crate::collection_opcodes::C_STRINGS => {
                let list = &*(a as *const Collection);
                match strings::try_c_strings(list.entries.len(), |index| {
                    list.entries.get(index).key as *const Text
                }) {
                    Ok(text) => wrap(text as u128, 0),
                    Err(strings::CStrError::EmbeddedNul) => wrap(wrap(0, 0), 1),
                    Err(strings::CStrError::Allocation(error)) => {
                        wrap(wrap(wrap(0, error as u64), 1), 1)
                    }
                }
            }
            118 => match strings::try_c_string(a as *const Text) {
                Ok(text) => wrap(text as u128, 0),
                Err(strings::CStrError::EmbeddedNul) => wrap(wrap(0, 0), 1),
                Err(strings::CStrError::Allocation(error)) => {
                    wrap(wrap(wrap(0, error as u64), 1), 1)
                }
            },
            119 => match try_box_new(&*descriptor, a) {
                Ok(boxed) => wrap(boxed as u128, 0),
                Err(error) => {
                    // A failed box drops the value it would have owned.
                    release(a, (*descriptor).key());
                    wrap(wrap(0, error as u64), 1)
                }
            },
            // A callable box retains its concrete content descriptor for drops.
            // The generated shared-call adapter occupies the box's padding word.
            128 => match try_box_with(&*descriptor, a, b as u64) {
                Ok(boxed) => wrap(boxed as u128, 0),
                Err(error) => {
                    release(a, (*descriptor).key());
                    wrap(wrap(0, error as u64), 1)
                }
            },
            crate::collection_opcodes::ADAPTED_BOX_TAKE => {
                adapted_box_take(a as *mut AdaptedBox);
                0
            }
            // A box for the operand, which the caller stores in it on success.
            137 => try_box_for(&*descriptor, a),
            // An empty box for content the caller stores afterwards.
            121 => match try_box_new(&*descriptor, 0) {
                Ok(boxed) => wrap(boxed as u128, 0),
                Err(error) => wrap(wrap(0, error as u64), 1),
            },
            // The value is the process status of a `main` that returned `Err`.
            122 => {
                entry_error::report(a, descriptor);
                1
            }
            24 => {
                let mut item = 0;
                let ready = plenty_generator_resume(a as *mut Generator, &mut item);
                wrap(item, ready as u64)
            }
            _ => crate::fail("invalid collection operation"),
        }
    }
}
