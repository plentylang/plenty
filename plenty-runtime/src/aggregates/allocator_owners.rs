//! Native builtin owners whose object and row storage use a selected allocator.
//! Selected boxes also hold compiler-certified custom allocator provider state.
use super::*;
use crate::allocator::{Allocator, Block};
use std::alloc::Layout;
use std::mem::ManuallyDrop;

/// Selected objects with individual cleanup place this owner before the header.
#[repr(C, align(16))]
struct Owner {
    block: ManuallyDrop<Block>,
    ty: &'static Type,
}
const _: () = {
    assert!(align_of::<Boxed>() <= align_of::<Owner>());
    assert!(align_of::<Collection>() <= align_of::<Owner>());
};

fn allocate<H, E>(
    allocator: &Allocator,
    ty: &'static Type,
    count: usize,
) -> Result<*mut H, AllocError> {
    let (out, backing) = memory::selected_object::<H, E, Owner>(allocator, count)?;
    if let Some(block) = backing {
        // SAFETY: the prefix owns the entire allocation through queued cleanup.
        unsafe {
            out.cast::<Owner>().sub(1).write(Owner {
                block: ManuallyDrop::new(block),
                ty,
            });
        }
    }
    Ok(out)
}
unsafe fn owner(header: *mut Header) -> *mut Owner {
    // SAFETY: only the selected-owner destroy callbacks call this helper.
    unsafe { header.cast::<u8>().sub(size_of::<Owner>()).cast() }
}
unsafe fn free(header: *mut Header) {
    // SAFETY: content has finished destruction. Move the block out before its
    // release clears/frees the allocation that also holds Owner and the header.
    unsafe { drop(ManuallyDrop::take(&mut (*owner(header)).block)) };
}

/// Same owned-input contract as try_box_new: failure leaves value with caller.
unsafe fn try_box_new_in(
    allocator: &Allocator,
    ty: &'static Type,
    value: u128,
) -> Result<*mut Boxed, AllocError> {
    let content = ty.key();
    let boxed = allocate::<Boxed, u128>(allocator, ty, content.field_words())?;
    let header = Header::selected(allocator, box_destroy);
    // SAFETY: layout and type match. The caller transfers one initialized value.
    unsafe { Boxed::initialize(boxed, header, content, value) };
    Ok(boxed)
}
/// Transactional compiler callers keep the original value live until commit.
#[cfg_attr(feature = "scoped-alloc-spike", inline(always))]
pub(crate) unsafe fn box_new_in(
    allocator: &Allocator,
    ty: &'static Type,
    value: u128,
) -> Result<*mut Header, AllocError> {
    // A word with no payload never needs relocation. A zero-width
    // flat field has no payload either, but it doesn't have a word.
    #[cfg(feature = "scoped-alloc-spike")]
    if allocator.bulk() {
        let content = ty.key();
        if !content.flat_field() && content.payload_bytes() == 0 {
            let layout = memory::object_layout::<Boxed, u128>(1)?;
            let boxed = allocator
                .bulk_object(layout)
                .expect("bulk cursor")?
                .cast::<Boxed>()
                .as_ptr();
            let header = Header::selected(allocator, box_destroy);
            // SAFETY: this range has space for the header and the sole word.
            unsafe { Boxed::begin(boxed, header, content).at.write(value) };
            return Ok(boxed.cast());
        }
    }
    unsafe { try_box_new_in(allocator, ty, value).map(|boxed| boxed.cast()) }
}

/// Rollback must not destroy the relocated provisional copy of the provider.
pub(crate) unsafe fn provider_box_rollback(header: *mut Header, ty: &Type) {
    unsafe { box_take(header.cast(), ty) };
}

unsafe extern "C" fn box_destroy(header: *mut Header) {
    unsafe {
        let ty = (*owner(header)).ty;
        // Provider release is observable even when element types have no custom
        // destructor. Never free this owner ahead of its queued children.
        if release_box_content(header, ty, true) {
            free(header);
        }
    }
}

pub(crate) fn list_new_in(
    allocator: &Allocator,
    ty: &'static Type,
    capacity: usize,
) -> Result<*mut Header, AllocError> {
    try_list_new_in(allocator, ty, capacity).map(|list| list.cast())
}

fn try_list_new_in(
    allocator: &Allocator,
    ty: &'static Type,
    capacity: usize,
) -> Result<*mut Collection, AllocError> {
    assert!(
        ty.kind == b'L' && ty.value.is_none(),
        "selected dense list descriptor"
    );
    // Validate the initial request before allocating bookkeeping or invoking a
    // provider, matching the existing collection capacity/row-layout checks.
    memory::checked_capacity::<Entry>(capacity)?;
    let key = ty.key();
    let stride =
        crate::list_layout::row_bytes(key.kind, key.inline_bytes as usize, key.has_inline_range());
    let bytes = capacity
        .checked_mul(stride)
        .ok_or(AllocError::CapacityOverflow)?;
    Layout::array::<u128>(bytes.div_ceil(16)).map_err(|_| AllocError::CapacityOverflow)?;
    let entries = Entries::new_in(ty.key(), allocator)?;
    try_collection_with_entries_in(allocator, ty, capacity, entries)
}

pub(crate) fn dict_set_new_in(
    allocator: &Allocator,
    ty: &'static Type,
    capacity: usize,
) -> Result<*mut Header, AllocError> {
    try_dict_set_new_in(allocator, ty, capacity).map(|set| set.cast())
}

fn try_dict_set_new_in(
    allocator: &Allocator,
    ty: &'static Type,
    capacity: usize,
) -> Result<*mut Collection, AllocError> {
    if ty.kind == b'S' && crate::entries::enum_bits::eligible(ty.key()) {
        // The mask lives in the selected object itself. There are no row or
        // bucket blocks to reserve, nor a separate allocator handle for growth.
        try_collection_with_entries_in(allocator, ty, capacity, Entries::enum_set(ty.key()))
    } else {
        try_hash_new_in(allocator, ty, capacity)
    }
}

/// Ordinary copies keep their existing heap/actor semantics. A selected copy
/// is local (never an actor transfer), and its allocator is passed down the
/// entire copy walk, not recovered from any source object.
#[derive(Clone, Copy)]
pub(super) enum CopyDestination<'a> {
    Ordinary,
    Selected(&'a Allocator),
    #[cfg(feature = "scoped-alloc-spike")]
    Promote(&'a Allocator),
}
impl CopyDestination<'_> {
    pub(super) fn allocator(&self) -> Option<&Allocator> {
        match self {
            Self::Ordinary => None,
            Self::Selected(a) => Some(a),
            #[cfg(feature = "scoped-alloc-spike")]
            Self::Promote(a) => Some(a),
        }
    }

    // Both aggregate fields and the set member fast path must visit
    // implicitly copyable text when leaving a scratch scope.
    pub(super) fn rebuild(self, ty: &Type) -> bool {
        #[cfg(feature = "scoped-alloc-spike")]
        if matches!(self, Self::Promote(_)) {
            return true;
        }
        ty.affine
    }

    pub(super) fn collection(
        self,
        ty: &'static Type,
        capacity: usize,
    ) -> Result<*mut Collection, AllocError> {
        match self.allocator() {
            None => try_collection_new(ty, capacity),
            Some(a) if ty.kind == b'L' => try_list_new_in(a, ty, capacity),
            Some(a) => try_dict_set_new_in(a, ty, capacity),
        }
    }

    pub(super) unsafe fn boxed(
        self,
        ty: &'static Type,
        value: u128,
    ) -> Result<*mut Boxed, AllocError> {
        unsafe {
            match self.allocator() {
                None => try_box_new(ty, value),
                Some(a) => try_box_new_in(a, ty, value),
            }
        }
    }

    pub(super) unsafe fn copy_shared(self, value: &mut u128, ty: &Type) -> Result<(), AllocError> {
        unsafe {
            match self {
                Self::Ordinary => try_copy_shared(value, ty),
                Self::Selected(_) => {
                    retain(*value, ty);
                    Ok(())
                }
                #[cfg(feature = "scoped-alloc-spike")]
                Self::Promote(a) => {
                    // Even an implicitly copyable record can hold a
                    // string belonging to the arena about to be released.
                    if ty.kind == b's' {
                        // The caller rolls back a partially built box or
                        // dictionary by dropping this slot even on failure.
                        // Until the copy succeeds it owns nothing.
                        let source = std::mem::take(value) as *const Text;
                        *value = strings::try_new_in(strings::utf8(&source), a)? as u128;
                    } else if ty.managed() {
                        crate::fail("unsupported managed field in scratch promotion");
                    }
                    Ok(())
                }
            }
        }
    }
}

/// The dictionary behind a key view may own noncopyable values. Only the
/// compiler-supplied set descriptor describes the result and its cleanup.
pub(super) unsafe fn try_key_view_to_set_in(
    allocator: &Allocator,
    dictionary: &Collection,
    set: &'static Type,
) -> Result<u128, AllocError> {
    assert!(dictionary.ty().kind == b'D' && set.kind == b'S');
    unsafe { try_members_copy(dictionary, set, CopyDestination::Selected(allocator)) }
}

/// As for the selected constructors, the caller must be outside actor/arena
/// contexts. Each borrow is a set or the dictionary behind a key view, with
/// the same legal, copyable key type as `set`. Dictionary values need not
/// match or be copyable; neither operand describes the output.
pub(super) unsafe fn try_set_algebra_in(
    allocator: &Allocator,
    left: &Collection,
    right: &Collection,
    op: i64,
    set: &'static Type,
) -> Result<u128, AllocError> {
    assert!(set.kind == b'S');
    assert!(matches!(left.ty().kind, b'S' | b'D'));
    assert!(matches!(right.ty().kind, b'S' | b'D'));
    assert!(matches!(op, SET_UNION..=SET_SYMMETRIC_DIFFERENCE));
    unsafe { try_set_algebra_with(left, right, op, set, CopyDestination::Selected(allocator)) }
}

pub(super) fn try_hash_new_in(
    allocator: &Allocator,
    ty: &'static Type,
    capacity: usize,
) -> Result<*mut Collection, AllocError> {
    assert!(
        ty.kind == b'D' || (ty.kind == b'S' && !crate::entries::enum_bits::eligible(ty.key())),
        "selected hash descriptor"
    );
    memory::checked_capacity::<Entry>(capacity)?;
    Buckets::check_selected_capacity(capacity)?;
    let entries = Entries::ordered_in(ty.key(), ty.value, capacity, allocator)?;
    try_collection_with_entries_in(allocator, ty, capacity, entries)
}

pub(super) fn try_collection_with_entries_in(
    allocator: &Allocator,
    ty: &'static Type,
    capacity: usize,
    entries: Entries,
) -> Result<*mut Collection, AllocError> {
    let mut collection = Collection {
        header: Header::selected(allocator, collection_destroy_in),
        ty,
        entries,
        table: Buckets::new(),
        drop_entry: None,
    };
    // As on the legacy path, partial construction holds no initialized elements.
    // A failed object allocation drops the reserved buffer through its provider.
    unsafe { collection.try_reserve(capacity)? };
    let pointer = allocate::<Collection, u8>(allocator, ty, 0)?;
    unsafe { pointer.write(collection) };
    Ok(pointer)
}
unsafe extern "C" fn collection_destroy_in(header: *mut Header) {
    unsafe {
        if release_collection_content(header) {
            free(header);
        }
    }
}

#[cfg(test)]
mod tests;
