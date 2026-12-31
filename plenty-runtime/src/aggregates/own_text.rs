//! Move the text of an actor's node into the actor's own heap.
//!
//! A `spawn` hook builds the child's node while the child's heap is current,
//! but reads the parent's node, and copying a `str` shares its storage. The
//! node it returns can therefore name text in the parent's heap, which is
//! discarded separately. The same holds for a root node, built outside every
//! heap. `std.actor` calls this before the node outlives its builder.
//!
//! Only text is shared by such a copy. Everything else a node may hold is
//! owned outright (`Ty::actor_barrier`), so the walk may write through it.
use super::{Boxed, Collection, Field, Type, strings};
use crate::memory::{self, AllocError};
use crate::strings::Text;
use std::sync::atomic::Ordering;

const LOW: u128 = u64::MAX as u128;

/// Whether the current heap must not keep this text word: it names counted
/// storage elsewhere. Inline text and literals have no storage to outlive.
unsafe fn borrowed(text: *mut Text) -> bool {
    unsafe {
        let header = text.cast::<memory::Header>();
        !memory::inert(header)
            && (*header).refs.load(Ordering::Relaxed) != u64::MAX
            && crate::actor_heap::foreign(header.cast())
    }
}

/// Visits every text word a value owns. Boxes and collections wait in `work`,
/// so a long recursive structure uses no native stack.
struct Walk {
    work: Vec<(u128, &'static Type)>,
}

impl Walk {
    unsafe fn run(
        &mut self,
        root: Field,
        ty: &'static Type,
        text: &mut impl FnMut(*mut Text) -> Result<*mut Text, AllocError>,
    ) -> Result<(), AllocError> {
        unsafe {
            self.work.clear();
            self.field(root, ty, text)?;
            while let Some((owner, ty)) = self.work.pop() {
                if ty.kind == b'O' {
                    let content = ty.key();
                    self.field(
                        Boxed::content(owner as *const Boxed, content),
                        content,
                        text,
                    )?;
                    continue;
                }
                let entries = &(*(owner as *const Collection)).entries;
                if entries.bits().is_some() {
                    continue;
                }
                for index in entries.indices() {
                    self.row(entries.slot_address(index, false), ty.key(), text)?;
                    if let Some(value) = ty.value {
                        self.row(entries.slot_address(index, true), value, text)?;
                    }
                }
            }
            Ok(())
        }
    }

    unsafe fn row(
        &mut self,
        at: *mut u128,
        ty: &'static Type,
        text: &mut impl FnMut(*mut Text) -> Result<*mut Text, AllocError>,
    ) -> Result<(), AllocError> {
        let slot = Field {
            at,
            flat: false,
            scalar: None,
        };
        unsafe { self.field(slot, ty, text) }
    }

    unsafe fn field(
        &mut self,
        field: Field,
        ty: &'static Type,
        text: &mut impl FnMut(*mut Text) -> Result<*mut Text, AllocError>,
    ) -> Result<(), AllocError> {
        // Scalars, including packed list rows, stop here unread.
        if ty.nothing_to_release() {
            return Ok(());
        }
        unsafe {
            let mut value = field.read();
            if self.value(&mut value, ty, text)? {
                field.write(value, ty);
            }
            Ok(())
        }
    }

    /// Whether `value`'s own word changed. Records are updated in place.
    unsafe fn value(
        &mut self,
        value: &mut u128,
        ty: &'static Type,
        text: &mut impl FnMut(*mut Text) -> Result<*mut Text, AllocError>,
    ) -> Result<bool, AllocError> {
        unsafe {
            if let Some(record) = ty.record(*value) {
                for (field, ty) in record.slots() {
                    self.field(field, ty, text)?;
                }
                return Ok(false);
            }
            match ty.kind {
                b's' => {
                    let old = *value as u64 as *mut Text;
                    if !borrowed(old) {
                        return Ok(false);
                    }
                    let new = text(old)?;
                    *value = (*value & !LOW) | new as u64 as u128;
                    Ok(new != old)
                }
                b'B' => {
                    let Some(field) = ty.payload(*value) else {
                        return Ok(false);
                    };
                    if field.nothing_to_release() {
                        return Ok(false);
                    }
                    let mut inner = ty.unpack(*value);
                    let changed = self.value(&mut inner, field, text)?;
                    if changed {
                        *value = ty.pack(inner, ty.tag(*value));
                    }
                    Ok(changed)
                }
                b'O' | b'L' | b'S' | b'D' => {
                    if *value as u64 != 0 {
                        self.work
                            .try_reserve(1)
                            .map_err(|_| AllocError::OutOfMemory)?;
                        self.work.push((*value & LOW, ty));
                    }
                    Ok(false)
                }
                _ => Ok(false),
            }
        }
    }
}

/// Replace each `str` in the value at `reference` that another heap keeps with
/// a copy in the current heap. Returns 0, with the value unchanged, when
/// memory runs out.
///
/// All copies are made before the first replacement. Both passes visit the
/// same words in the same order, since only text words differ between them.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_actor_own_text(
    reference: *mut u128,
    ty: &'static Type,
) -> i64 {
    unsafe {
        // A reference to a flat record names the word before its storage.
        let flat = ty.flat_field();
        let root = Field {
            at: if flat { reference.add(1) } else { reference },
            flat,
            scalar: None,
        };
        let mut walk = Walk { work: Vec::new() };
        let mut copies: Vec<*mut Text> = Vec::new();
        let copied = walk.run(root, ty, &mut |text| {
            copies.try_reserve(1).map_err(|_| AllocError::OutOfMemory)?;
            copies.push(strings::try_duplicate(text)?);
            Ok(text)
        });
        if copied.is_err() {
            for copy in copies {
                strings::release_text(copy);
            }
            return 0;
        }
        if copies.is_empty() {
            return 1;
        }
        let mut copies = copies.into_iter();
        let replaced = walk.run(root, ty, &mut |text| {
            let copy = copies.next().expect("a copy for each text");
            strings::release_text(text);
            Ok(copy)
        });
        // The first pass grew `work` as far as this one needs.
        debug_assert!(replaced.is_ok() && copies.next().is_none());
        1
    }
}
