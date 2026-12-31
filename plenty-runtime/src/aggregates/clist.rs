//! One allocation containing a header and dense native-width scalar columns.
//! Capacity growth allocates/copies before publishing the new owner pointer.
use super::{Type, Variant, wrap};
use crate::allocator::{Allocator, Block};
use crate::memory::{self, AllocError, Header};
use std::alloc::Layout;

#[repr(C)]
struct Columns {
    header: Header,
    len: usize,
    capacity: usize,
    // Ordinary allocations need their byte count for deallocation. A selected
    // block owns its own layout; its sentinel cannot be a valid Layout size.
    ordinary_bytes: usize,
}

const _: () = {
    assert!(std::mem::offset_of!(Columns, len) == crate::clist_layout::LEN as usize);
    assert!(std::mem::offset_of!(Columns, capacity) == crate::clist_layout::CAPACITY as usize);
    assert!(size_of::<Columns>() == crate::clist_layout::DATA as usize);
};

#[unsafe(no_mangle)]
extern "C" fn plenty_trap_clist_index(site: *const crate::Site) -> ! {
    crate::fail_kind_at(
        crate::actor_heap::TrapKind::Index,
        site,
        format_args!("clist index out of bounds"),
    )
}

/// The row class's fields: its variants, or its wrapper when a one-field row
/// class is represented as its field.
fn schema(ty: &Type) -> &'static [Variant] {
    let key = ty.key();
    match key.wrapper {
        Some(wrapper) => std::slice::from_ref(wrapper),
        None => key.variants,
    }
}

fn width(kind: u8) -> usize {
    match kind {
        b'1' | b'5' | b'b' => 1,
        b'2' | b'6' => 2,
        b'3' | b'7' | b'f' => 4,
        b'4' | b'8' | b'd' => 8,
        _ => unreachable!("clist scalar schema checked by compiler"),
    }
}
fn row_bytes(ty: &Type) -> usize {
    schema(ty).iter().map(|f| width(f.fields[0].kind)).sum()
}
const SELECTED: usize = usize::MAX;

/// Private prefix immediately before Columns, in the same selected block.
/// The generated column addresses and row count do not depend on provenance.
#[repr(C)]
struct Selected {
    block: Block,
    allocator: Allocator,
}
const _: () = assert!(align_of::<Selected>() >= align_of::<Columns>());

unsafe fn allocate(
    bytes: usize,
    allocator: Option<&Allocator>,
) -> Result<*mut Columns, AllocError> {
    let Some(allocator) = allocator else {
        // reserve writes the header and every live column before publication.
        return memory::try_allocate_uninit::<Columns, u8>(bytes);
    };
    let columns = memory::object_layout::<Columns, u8>(bytes)?;
    let (whole, offset) = Layout::new::<Selected>()
        .extend(columns)
        .map_err(|_| AllocError::CapacityOverflow)?;
    debug_assert_eq!(offset, size_of::<Selected>());
    // SAFETY: the prefix is written here. As above, reserve initializes
    // every live cell and each append writes all fields before raising len.
    let mut block = unsafe { allocator.for_overwrite(whole.pad_to_align())? };
    // SAFETY: one validated aligned block contains the prefix and columns.
    unsafe {
        let prefix = block.as_mut_ptr().cast::<Selected>();
        prefix.write(Selected {
            block,
            allocator: allocator.clone(),
        });
        Ok(prefix.add(1).cast())
    }
}

unsafe extern "C" fn destroy(header: *mut Header) {
    // SAFETY: final release owns this exact flexible allocation.
    unsafe {
        let owner = header.cast::<Columns>();
        if (*owner).ordinary_bytes == SELECTED {
            // Move both handles out before release clears the block containing them.
            drop(owner.cast::<Selected>().sub(1).read());
        } else {
            memory::free::<Columns, u8>(owner, (*owner).ordinary_bytes);
        }
    }
}
unsafe fn column(owner: *mut Columns, ty: &Type, field: usize) -> *mut u8 {
    // Capacity is rounded to a multiple of eight so every column base is
    // naturally aligned even when earlier columns contain bytes.
    unsafe {
        let prefix: usize = schema(ty)[..field]
            .iter()
            .map(|f| width(f.fields[0].kind))
            .sum();
        owner.add(1).cast::<u8>().add(prefix * (*owner).capacity)
    }
}
unsafe fn reserve(
    slot: *mut u128,
    ty: &Type,
    additional: i64,
    initial: Option<&Allocator>,
) -> Result<(), AllocError> {
    unsafe {
        let old = slot.read() as *mut Columns;
        let (len, cap) = if old.is_null() {
            (0, 0)
        } else {
            ((*old).len, (*old).capacity)
        };
        let extra = usize::try_from(additional).map_err(|_| AllocError::CapacityOverflow)?;
        let needed = len.checked_add(extra).ok_or(AllocError::CapacityOverflow)?;
        if needed <= cap && initial.is_none() {
            return Ok(());
        }
        let capacity = needed
            .max(cap.saturating_mul(2))
            .checked_add(7)
            .ok_or(AllocError::CapacityOverflow)?
            & !7;
        let bytes = capacity
            .checked_mul(row_bytes(ty))
            .ok_or(AllocError::CapacityOverflow)?;
        if bytes > isize::MAX as usize {
            return Err(AllocError::CapacityOverflow);
        }
        let selected = if !old.is_null() && (*old).ordinary_bytes == SELECTED {
            Some(&(*old.cast::<Selected>().sub(1)).allocator)
        } else {
            initial
        };
        let new = allocate(bytes, selected)?;
        new.write(Columns {
            header: Header::new(destroy),
            len,
            capacity,
            ordinary_bytes: if selected.is_some() { SELECTED } else { bytes },
        });
        if !old.is_null() {
            for (field, schema) in schema(ty).iter().enumerate() {
                std::ptr::copy_nonoverlapping(
                    column(old, ty, field),
                    column(new, ty, field),
                    len * width(schema.fields[0].kind),
                );
            }
        }
        // Only the payload word belongs to this clist. A reference projected
        // through an enum may share its tag word with ancestor variants.
        slot.cast::<u64>().write(new as u64);
        memory::plenty_release(old.cast());
        Ok(())
    }
}
unsafe fn position(owner: *mut Columns, index: i64) -> Option<usize> {
    let len = if owner.is_null() {
        0
    } else {
        unsafe { (*owner).len }
    };
    let index = if index < 0 { index + len as i64 } else { index };
    (index >= 0 && (index as usize) < len).then_some(index as usize)
}
unsafe fn read(owner: *mut Columns, ty: &Type, field: usize, index: usize) -> u128 {
    unsafe {
        let kind = schema(ty)[field].fields[0].kind;
        let ptr = column(owner, ty, field).add(index * width(kind));
        match kind {
            b'1' => ptr.cast::<i8>().read() as i64 as u64 as u128,
            b'2' => ptr.cast::<i16>().read() as i64 as u64 as u128,
            b'3' => ptr.cast::<i32>().read() as i64 as u64 as u128,
            b'4' | b'8' | b'd' => ptr.cast::<u64>().read() as u128,
            b'5' | b'b' => ptr.read() as u128,
            b'6' => ptr.cast::<u16>().read() as u128,
            b'7' => ptr.cast::<u32>().read() as u128,
            b'f' => ptr.cast::<u32>().read() as u128,
            _ => unreachable!(),
        }
    }
}
unsafe fn write(owner: *mut Columns, ty: &Type, field: usize, index: usize, value: u128) {
    unsafe {
        let kind = schema(ty)[field].fields[0].kind;
        let ptr = column(owner, ty, field).add(index * width(kind));
        match kind {
            b'1' | b'5' | b'b' => ptr.write(value as u8),
            b'2' | b'6' => ptr.cast::<u16>().write(value as u16),
            b'3' | b'7' => ptr.cast::<u32>().write(value as u32),
            b'4' | b'8' | b'd' => ptr.cast::<u64>().write(value as u64),
            b'f' => ptr.cast::<u32>().write(value as u32),
            _ => unreachable!(),
        }
    }
}

pub(super) unsafe fn with_capacity(
    capacity: i64,
    ty: &Type,
    allocator: Option<&Allocator>,
) -> Result<u128, AllocError> {
    let mut owner = 0;
    // SAFETY: this is a fresh, empty column owner of the supplied type.
    unsafe { reserve(&mut owner, ty, capacity, allocator)? };
    Ok(owner)
}

/// Operands use checked Plenty slot references; metadata is the clist type.
// Inlined so each operation's entry symbol keeps only its own arm.
#[inline(always)]
pub(super) unsafe fn call(op: i64, args: [u128; 4], ty: &Type, site: *const crate::Site) -> u128 {
    unsafe {
        let [a, b, c, d] = args;
        if op == 529 {
            return match with_capacity(a as i64, ty, None) {
                Ok(owner) => wrap(owner, 0),
                Err(error) => wrap((error as u128) << 64, 1),
            };
        }
        let slot = a as *mut u128;
        let owner = slot.read() as *mut Columns;
        match op {
            521 => match reserve(slot, ty, b as i64, None) {
                Ok(()) => wrap(0, 0),
                Err(error) => wrap((error as u128) << 64, 1),
            },
            522 => {
                if let Err(error) = reserve(slot, ty, 1, None) {
                    return wrap(wrap(b, error as u64), 1);
                }
                let owner = slot.read() as *mut Columns;
                // A one-field row is its scalar; wider rows arrive by record
                // address.
                if ty.key().wrapper.is_some() {
                    write(owner, ty, 0, (*owner).len, b);
                } else {
                    let row = ty.key().record(b).expect("clist row");
                    for (field, (place, _)) in row.slots().enumerate() {
                        write(owner, ty, field, (*owner).len, place.read());
                    }
                }
                (*owner).len += 1;
                wrap(0, 0)
            }
            523 => {
                if owner.is_null() {
                    0
                } else {
                    (*owner).len as u128
                }
            }
            524 => {
                if owner.is_null() {
                    0
                } else {
                    (*owner).capacity as u128
                }
            }
            525 | 530 => {
                let Some(index) = position(owner, b as i64) else {
                    return wrap(0, 0);
                };
                let result = if ty.key().wrapper.is_some() {
                    read(owner, ty, 0, index)
                } else {
                    let row = ty.key().record(c).expect("clist row");
                    for (field, (place, element)) in row.slots().enumerate() {
                        place.write(read(owner, ty, field, index), element);
                    }
                    c
                };
                if op == 530 {
                    let following = (*owner).len - index - 1;
                    for (field, schema) in schema(ty).iter().enumerate() {
                        let width = width(schema.fields[0].kind);
                        let destination = column(owner, ty, field).add(index * width);
                        // Source and destination overlap. All live columns
                        // shift identically; stale tail bytes contain only
                        // primitives and are outside the new live length.
                        std::ptr::copy(destination.add(width), destination, following * width);
                    }
                    (*owner).len -= 1;
                }
                wrap(result, 1)
            }
            531 => {
                if !owner.is_null() {
                    // Primitive rows have no resources or destructors. Keep
                    // the allocation and let later appends overwrite slots.
                    (*owner).len = 0;
                }
                0
            }
            526 | 527 => {
                let index =
                    position(owner, b as i64).unwrap_or_else(|| plenty_trap_clist_index(site));
                if op == 526 {
                    read(owner, ty, c as usize, index)
                } else {
                    write(owner, ty, d as usize, index, c);
                    0
                }
            }
            528 => {
                if owner.is_null() {
                    0
                } else {
                    column(owner, ty, b as usize) as u128
                }
            }
            _ => unreachable!("clist opcode"),
        }
    }
}

/// `source[start:stop:step]` for the borrowed clist owner: a new clist holding the
/// selected rows, one column copy each when the step is 1. Rows are
/// primitives, so byte copies are complete copies.
pub(super) unsafe fn slice(
    source: u128,
    bounds: [i64; 4],
    ty: &Type,
    allocator: Option<&Allocator>,
) -> Result<u128, AllocError> {
    unsafe {
        let owner = source as *mut Columns;
        let len = if owner.is_null() { 0 } else { (*owner).len };
        let [start, stop, step, flags] = bounds;
        let (first, step, count) = super::slice_positions(len, start, stop, step, flags);
        let mut result = 0;
        reserve(&mut result, ty, count as i64, allocator)?;
        if count != 0 {
            let copy = result as *mut Columns;
            for (field, schema) in schema(ty).iter().enumerate() {
                let width = width(schema.fields[0].kind);
                let (from, to) = (column(owner, ty, field), column(copy, ty, field));
                if step == 1 {
                    std::ptr::copy_nonoverlapping(from.add(first * width), to, count * width);
                } else {
                    for k in 0..count {
                        let row = super::slice_position(first, step, k);
                        std::ptr::copy_nonoverlapping(
                            from.add(row * width),
                            to.add(k * width),
                            width,
                        );
                    }
                }
            }
            (*copy).len = count;
        }
        Ok(result)
    }
}

pub(super) unsafe fn equal(a: u128, b: u128, ty: &Type) -> bool {
    unsafe {
        let a = a as *mut Columns;
        let b = b as *mut Columns;
        let len = |p: *mut Columns| if p.is_null() { 0 } else { (*p).len };
        len(a) == len(b)
            && (0..len(a)).all(|i| {
                schema(ty).iter().enumerate().all(|(f, schema)| {
                    super::equal(read(a, ty, f, i), read(b, ty, f, i), schema.fields[0])
                })
            })
    }
}

pub(super) unsafe fn len(value: u128) -> usize {
    if value == 0 {
        0
    } else {
        unsafe { (*(value as *const Columns)).len }
    }
}
