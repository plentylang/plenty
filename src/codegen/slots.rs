//! The `__Slots[T, N]` store behind `std.alloc.StaticList`: a 16-byte header
//! whose low word counts live rows, then `N` rows laid out as a list's
//! (`list_layout::row_bytes`). Growing and shrinking are inline loads and
//! stores, with no runtime call; views read the same rows through
//! `ViewNew`. See book/src/design/toolchain/02-architecture/values.md.
use super::*;
use crate::collection::CollectionOp;
use crate::generator::SLOTS_HEADER;
use cranelift_codegen::ir::{MemFlagsData, Value as NativeValue};

impl Lowerer<'_, '_> {
    pub(super) fn lower_slots(
        &mut self,
        operation: &CollectionOp,
        ty: &Ty,
        element: &Arc<Ty>,
        count: usize,
    ) -> Result<()> {
        let (receiver, _) = self.pop_typed(Ty::Ref(Arc::new(ty.clone()), true))?;
        let value = match operation {
            CollectionOp::SlotsGrow(_) => Some(self.pop_typed((**element).clone())?.0),
            CollectionOp::SlotsTruncate(_) => Some(self.pop_typed(Ty::I64)?.0),
            _ => None,
        };
        let (slot, _) = self.split_reference(receiver);
        let record = self.referenced_record(slot);
        let rows = self.bcx.ins().iadd_imm_s(record, SLOTS_HEADER as i64);
        let flags = MemFlagsData::trusted();
        let live = self.bcx.ins().load(types::I64, flags, record, 0);
        let row_bytes = metadata::list_row_bytes(element) as i64;
        if let (CollectionOp::SlotsTruncate(_), Some(count)) = (operation, value) {
            // `count` is a row index of a store one longer: `0..=live`.
            let bound = self.bcx.ins().iadd_imm_s(live, 1);
            self.checked_row(rows, bound, count, row_bytes)?;
            self.bcx.ins().store(flags, count, record, 0);
            let unit = self.bcx.ins().iconst(types::I64, 0);
            self.stack.push((unit, Ty::Unit));
            return Ok(());
        }
        if let Some(value) = value {
            // The new row's index must be below the capacity.
            let capacity = self.bcx.ins().iconst(types::I64, count as i64);
            let address = self.checked_row(rows, capacity, live, row_bytes)?;
            let grown = self.bcx.ins().iadd_imm_s(live, 1);
            self.bcx.ins().store(flags, grown, record, 0);
            self.fill_row(address, value, element);
            let unit = self.bcx.ins().iconst(types::I64, 0);
            self.stack.push((unit, Ty::Unit));
            return Ok(());
        }
        // An empty store's last index, -1, is out of range and traps.
        let last = self.bcx.ins().iadd_imm_s(live, -1);
        let address = self.checked_row(rows, live, last, row_bytes)?;
        self.bcx.ins().store(flags, last, record, 0);
        let value = self.take_row(address, element);
        self.stack.push((value, (**element).clone()));
        Ok(())
    }

    /// Move `value` into the empty list-layout row at `address`. Unlike a
    /// write through a reference, this stores the row's whole slot word: a
    /// row holding an inline payload addresses it at `address + 16`, as the
    /// runtime's list rows do, and a flat class's reference write would
    /// leave that word unset.
    fn fill_row(&mut self, address: NativeValue, value: NativeValue, element: &Ty) {
        let base = element.newtype_base();
        if base.is_numeric() || *base == Ty::Bool {
            let reference = self.bcx.ins().uextend(types::I128, address);
            self.write_reference(reference, value, element);
            return;
        }
        let value = if element.has_inline_storage() {
            let destination = self.bcx.ins().iadd_imm_s(address, 16);
            self.copy_inline_to(value, element, destination)
        } else {
            value
        };
        let packed = self.pack(value, element);
        self.bcx
            .ins()
            .store(MemFlagsData::trusted(), packed, address, 0);
    }

    /// Move the value out of the list-layout row at `address`, leaving the
    /// row empty.
    pub(super) fn take_row(&mut self, address: NativeValue, element: &Ty) -> NativeValue {
        let flags = MemFlagsData::trusted();
        let base = match element.newtype_base().into_owned() {
            Ty::Atomic(inner) => (*inner).clone(),
            base => base,
        };
        if base.is_numeric() || base == Ty::Bool {
            // Affine one-field classes and atomics can still have packed
            // scalar rows, as `list_row_bytes` lays them out. Taking one
            // must not read or clear its neighbor's storage.
            let value = self.scalar_value(address, &base, element);
            let width = types::Type::int(clif_type(base).bits() as u16).unwrap();
            let zero = self.bcx.ins().iconst(width, 0);
            self.bcx.ins().store(flags, zero, address, 0);
            return value;
        }
        let value = self.bcx.ins().load(types::I128, flags, address, 0);
        let value = self.unpack(value, element);
        // The row is emptied below: relocate an inline payload out of it
        // first, as `ReplaceRef` does, then leave value word zero so a
        // list's drop skips the row, as `IterTake` does.
        let value = self.snapshot_inline(value, element);
        let zero = self.bcx.ins().iconst(types::I64, 0);
        let zero = self.bcx.ins().uextend(types::I128, zero);
        self.bcx.ins().store(flags, zero, address, 0);
        value
    }
}
