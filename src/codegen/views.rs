//! Slice views `&xs[a:b]` and `&mut xs[a:b]`: the address of the first
//! selected row and a row count, packed as the view's two words. Rows are
//! addressed with the element's static row size, which the runtime derives
//! from the same descriptor (`list_layout::row_bytes`). The frontend holds the
//! owner's loan for the view's whole life, so its rows never move.
//! See book/src/design/language/04-expressions/slices.md.
use super::*;
use crate::collection::CollectionOp;
use crate::collection_opcodes::{SLICE_START, SLICE_STOP};
use cranelift_codegen::ir::Value as NativeValue;

impl Lowerer<'_, '_> {
    /// Lowers a slice-view operation; false for any other operation.
    pub(super) fn lower_view(&mut self, operation: &CollectionOp) -> Result<bool> {
        match operation {
            CollectionOp::ViewNew(source, mutable) => self.view_new(source, *mutable)?,
            CollectionOp::ViewSpan(view) => {
                let (count, _) = self.pop_typed(Ty::I64)?;
                let (start, _) = self.pop_typed(Ty::I64)?;
                let (value, _) = self.pop_typed(view.clone())?;
                let (rows, _) = self.split_view(value);
                // The frontend's cursor proves the complete span is in bounds.
                // Text cursors advance only at UTF-8 scalar boundaries.
                let element = view_element(view);
                let address = if element == Ty::Text {
                    self.bcx.ins().iadd(rows, start)
                } else {
                    self.view_row(rows, start, &element)
                };
                let span = self.bcx.ins().iconcat(address, count);
                self.stack.push((span, view.clone()));
            }
            CollectionOp::ViewLen(view) => {
                let element = view_element(view);
                // Wider rows only lower the bound; other elements keep the
                // type's maximum.
                let row_bytes = if element.is_numeric() {
                    metadata::list_row_bytes(&element).max(1) as u64
                } else {
                    1
                };
                let (view, _) = self.pop_typed(view.clone())?;
                let (_, count) = self.bcx.ins().isplit(view);
                self.note_view_length(view, count);
                // The rows lie in one allocation of at most `isize::MAX`
                // bytes, which bounds the count.
                self.counters.nonnegative.insert(count);
                self.counters
                    .at_most
                    .insert(count, i64::MAX as u64 / row_bytes);
                self.stack.push((count, Ty::I64));
            }
            CollectionOp::ViewRow(view, mutable) | CollectionOp::ViewItem(view, mutable) => {
                let element = view_element(view);
                let (index, _) = self.pop_typed(Ty::I64)?;
                let (value, _) = self.pop_typed(view.clone())?;
                let (rows, count) = self.split_view(value);
                self.note_view_length(value, count);
                // Iteration stays below the count it read, so only indexing
                // checks.
                let address = match operation {
                    CollectionOp::ViewRow(..) => {
                        let row_bytes = metadata::list_row_bytes(&element) as i64;
                        self.checked_row(rows, count, index, row_bytes)?
                    }
                    _ => self.view_row(rows, index, &element),
                };
                // A row is a top-level slot: no inline-sum tag is projected.
                let reference = self.bcx.ins().uextend(types::I128, address);
                self.stack
                    .push((reference, Ty::Ref(Arc::new(element), *mutable)));
            }
            CollectionOp::ViewGetRef(view, mutable) => {
                let element = view_element(view);
                let output = crate::sum::option(Ty::Ref(Arc::new(element.clone()), *mutable));
                let (index, _) = self.pop_typed(Ty::I64)?;
                let (value, _) = self.pop_typed(view.clone())?;
                let (rows, count) = self.split_view(value);
                self.note_view_length(value, count);
                // Branch-free: a negative index counts from the end, and one
                // unsigned comparison rejects both sides of the view, as the
                // list lookup's `checked_index` does.
                let negative = self.bcx.ins().icmp_imm_s(IntCC::SignedLessThan, index, 0);
                let from_end = self.bcx.ins().iadd(index, count);
                let normalized = self.bcx.ins().select(negative, from_end, index);
                let inside = self
                    .bcx
                    .ins()
                    .icmp(IntCC::UnsignedLessThan, normalized, count);
                let address = self.view_row(rows, normalized, &element);
                let zero = self.bcx.ins().iconst(types::I64, 0);
                let address = self.bcx.ins().select(inside, address, zero);
                // `Some(reference)` is the address with tag 1 in the high
                // word, the runtime's `wrap(address, 1)`; `Nothing` is zero.
                let tag = self.bcx.ins().uextend(types::I64, inside);
                let packed = self.bcx.ins().iconcat(address, tag);
                let result = self.unpack(packed, &output);
                self.stack.push((result, output));
            }
            CollectionOp::ViewSwap(view) => {
                let element = view_element(view);
                let (second, _) = self.pop_typed(Ty::I64)?;
                let (first, _) = self.pop_typed(Ty::I64)?;
                let (value, _) = self.pop_typed(view.clone())?;
                let (rows, count) = self.split_view(value);
                self.note_view_length(value, count);
                let row_bytes = metadata::list_row_bytes(&element) as i64;
                if element.is_numeric() || element == Ty::Bool {
                    self.swap_scalar_rows(rows, count, [first, second], row_bytes, &element)?;
                } else {
                    // Checked inline, as for scalars; the runtime exchanges
                    // the rows and repairs inline payload addresses, as
                    // `list.swap` does.
                    let first = self.checked_row(rows, count, first, row_bytes)?;
                    let second = self.checked_row(rows, count, second, row_bytes)?;
                    let id = self.module.metadata(&element);
                    let gv = self.module.declare_data_in_func(id, self.bcx.func);
                    let descriptor = self.bcx.ins().symbol_value(PTR_TY, gv);
                    let helper = self
                        .module
                        .declare_func_in_func(self.runtime.view_swap, self.bcx.func);
                    self.bcx.ins().call(helper, &[first, second, descriptor]);
                }
                let unit = self.bcx.ins().iconst(types::I64, 0);
                let unit = self.unpack(unit, &Ty::Unit);
                self.stack.push((unit, Ty::Unit));
            }
            CollectionOp::ViewSort(view) => {
                let element = view_element(view);
                let (descending, _) = self.pop_typed(Ty::Bool)?;
                let (value, _) = self.pop_typed(view.clone())?;
                let (rows, count) = self.split_view(value);
                let descending = self.bcx.ins().uextend(types::I64, descending);
                let id = self.module.metadata(&element);
                let gv = self.module.declare_data_in_func(id, self.bcx.func);
                let descriptor = self.bcx.ins().symbol_value(PTR_TY, gv);
                let helper = self
                    .module
                    .declare_func_in_func(self.runtime.view_sort, self.bcx.func);
                self.bcx
                    .ins()
                    .call(helper, &[rows, count, descending, descriptor]);
                let unit = self.bcx.ins().iconst(types::I64, 0);
                let unit = self.unpack(unit, &Ty::Unit);
                self.stack.push((unit, Ty::Unit));
            }
            CollectionOp::ViewEqual(view) => {
                let element = view_element(view);
                let (b, _) = self.pop_typed(view.clone())?;
                let (a, _) = self.pop_typed(view.clone())?;
                let (a_rows, a_count) = self.bcx.ins().isplit(a);
                let (b_rows, b_count) = self.bcx.ins().isplit(b);
                let id = self.module.metadata(&element);
                let gv = self.module.declare_data_in_func(id, self.bcx.func);
                let descriptor = self.bcx.ins().symbol_value(PTR_TY, gv);
                let helper = self
                    .module
                    .declare_func_in_func(self.runtime.view_equal, self.bcx.func);
                let call = self
                    .bcx
                    .ins()
                    .call(helper, &[a_rows, a_count, b_rows, b_count, descriptor]);
                let same = self.bcx.inst_results(call)[0];
                let same = self.bcx.ins().icmp_imm_u(IntCC::NotEqual, same, 0);
                self.stack.push((same, Ty::Bool));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Pops the owner and the `start`, `stop` and flags operands and pushes the
    /// view of the clamped, contiguous selection. Clamping follows Python's
    /// slices with step 1, so the view is empty, never out of bounds.
    fn view_new(&mut self, source: &Ty, mutable: bool) -> Result<()> {
        let (flags, _) = self.pop_typed(Ty::I64)?;
        let (stop, _) = self.pop_typed(Ty::I64)?;
        let (start, _) = self.pop_typed(Ty::I64)?;
        let (inputs, output) = CollectionOp::ViewNew(source.clone(), mutable).signature();
        let element = view_element(&output);
        let (owner, _) = self.pop_typed(inputs[0].clone())?;
        let (rows, length) = match source {
            Ty::View(..) => self.bcx.ins().isplit(owner),
            Ty::List(_) => {
                let list = self.reference_word(owner);
                let flags = cranelift_codegen::ir::MemFlagsData::trusted();
                let rows = self
                    .bcx
                    .ins()
                    .load(PTR_TY, flags, list, crate::list_layout::ROWS);
                let length = self.dense_list_len(list, metadata::list_row_bytes(&element) as i64);
                (rows, length)
            }
            // A store is inline: its live count, then its rows.
            Ty::Slots(..) => {
                let (slot, _) = self.split_reference(owner);
                let record = self.referenced_record(slot);
                let flags = cranelift_codegen::ir::MemFlagsData::trusted();
                let length = self.bcx.ins().load(types::I64, flags, record, 0);
                let rows = self
                    .bcx
                    .ins()
                    .iadd_imm_s(record, crate::generator::SLOTS_HEADER as i64);
                (rows, length)
            }
            _ => {
                let bytes = self.reference_word(owner);
                let entry = if mutable {
                    self.runtime.byte_view_mut
                } else {
                    self.runtime.byte_view
                };
                self.call_native_pair(entry, &[bytes])
            }
        };
        // A whole-owner view, such as `&mut xs` passed to an `&mut [T]`
        // parameter, writes no bound: every owner's length is nonnegative,
        // so it needs no clamp.
        let whole = known::known_signed(&self.bcx.func.dfg, flags) == Some(0);
        let (first, count) = if whole {
            (self.bcx.ins().iconst(types::I64, 0), length)
        } else {
            match self.view_in_range(start, stop, flags, length) {
                Some(selection) => selection,
                None => self.view_clamped(start, stop, flags, length),
            }
        };
        let address = self.view_row(rows, first, &element);
        let view = self.bcx.ins().iconcat(address, count);
        self.stack.push((view, output));
        Ok(())
    }

    /// The first row and row count of the clamped selection.
    fn view_clamped(
        &mut self,
        start: NativeValue,
        stop: NativeValue,
        flags: NativeValue,
        length: NativeValue,
    ) -> (NativeValue, NativeValue) {
        let zero = self.bcx.ins().iconst(types::I64, 0);
        let first = self.view_bound(start, flags, SLICE_START, length, zero);
        let end = self.view_bound(stop, flags, SLICE_STOP, length, length);
        let count = self.bcx.ins().isub(end, first);
        (first, self.bcx.ins().smax(count, zero))
    }

    /// The selection when its written bounds already satisfy
    /// `0 <= start <= stop <= length`, tested with one unsigned compare and
    /// branch each; any other bounds take [`Self::view_clamped`] in a cold
    /// block (issue #931). An in-range selection is the usual case, and
    /// clamping costs it about four times as many instructions. None when
    /// the flags are unknown, no bound is written, or a written bound is a
    /// negative constant, which always needs the clamp.
    fn view_in_range(
        &mut self,
        start: NativeValue,
        stop: NativeValue,
        flags: NativeValue,
        length: NativeValue,
    ) -> Option<(NativeValue, NativeValue)> {
        let dfg = &self.bcx.func.dfg;
        let written = known::known_signed(dfg, flags)?;
        let negative = |bound| known::known_signed(dfg, bound).is_some_and(|bound| bound < 0);
        let tested = [(SLICE_START, start), (SLICE_STOP, stop)]
            .map(|(flag, bound)| (written & flag != 0).then_some(bound));
        if tested == [None, None] || tested.iter().flatten().any(|bound| negative(*bound)) {
            return None;
        }
        let before = self.bcx.current_block();
        let [clamp, join] = [(); 2].map(|()| self.bcx.create_block());
        for _ in 0..2 {
            self.bcx.append_block_param(join, types::I64);
        }
        // `length` is nonnegative, so an unsigned `stop <= length` excludes a
        // negative stop, and an unsigned `start <= stop` a negative start.
        let first = tested[0].unwrap_or_else(|| self.bcx.ins().iconst(types::I64, 0));
        let end = tested[1].unwrap_or(length);
        let pairs = [
            tested[1].map(|_| (end, length)),
            tested[0].map(|_| (first, end)),
        ];
        for (low, high) in pairs.into_iter().flatten() {
            let ordered = self
                .bcx
                .ins()
                .icmp(IntCC::UnsignedLessThanOrEqual, low, high);
            let next = self.bcx.create_block();
            self.bcx.ins().brif(ordered, next, &[], clamp, &[]);
            self.bcx.switch_to_block(next);
            self.bcx.seal_block(next);
        }
        let count = self.bcx.ins().isub(end, first);
        let selection = [BlockArg::Value(first), BlockArg::Value(count)];
        self.bcx.ins().jump(join, &selection);
        self.bcx.set_cold_block(clamp);
        self.bcx.switch_to_block(clamp);
        self.bcx.seal_block(clamp);
        let (first, count) = self.view_clamped(start, stop, flags, length);
        let selection = [BlockArg::Value(first), BlockArg::Value(count)];
        self.bcx.ins().jump(join, &selection);
        self.bcx.switch_to_block(join);
        self.bcx.seal_block(join);
        // `before` dominates `join`, so its row checks still hold there.
        self.counters.checked.continue_to(before, join);
        let &[first, count] = self.bcx.block_params(join) else {
            unreachable!("the join takes the first row and the count")
        };
        Some((first, count))
    }

    /// A bound clamped into `0..=length`, counting a negative bound from the
    /// end, or `omitted` when `flag` is clear. `bound + length` cannot
    /// overflow: the bound is negative and the length at most `isize::MAX`.
    fn view_bound(
        &mut self,
        bound: NativeValue,
        flags: NativeValue,
        flag: i64,
        length: NativeValue,
        omitted: NativeValue,
    ) -> NativeValue {
        let zero = self.bcx.ins().iconst(types::I64, 0);
        let from_end = self.bcx.ins().iadd(bound, length);
        let from_end = self.bcx.ins().smax(from_end, zero);
        let from_start = self.bcx.ins().smin(bound, length);
        let negative = self.bcx.ins().icmp_imm_s(IntCC::SignedLessThan, bound, 0);
        let clamped = self.bcx.ins().select(negative, from_end, from_start);
        let written = self.bcx.ins().band_imm_s(flags, flag);
        self.bcx.ins().select(written, clamped, omitted)
    }

    /// The rows and count of `view`, reusing a split already done on this
    /// path.
    pub(super) fn split_view(&mut self, view: NativeValue) -> (NativeValue, NativeValue) {
        let view = self.bcx.func.dfg.resolve_aliases(view);
        let block = self.bcx.current_block();
        if let Some(split) = self.counters.checked.split(block, view) {
            return split;
        }
        let split = self.bcx.ins().isplit(view);
        self.counters.checked.record_split(view, split);
        split
    }

    /// A view's count is part of its value, so every count read from one
    /// view value is the same number; see [`super::induction::Bounds`].
    pub(super) fn note_view_length(&mut self, view: NativeValue, count: NativeValue) {
        let bounds = &mut self.counters.bounds;
        let view = bounds.canonical(&self.bcx.func.dfg, view);
        bounds.lengths.insert(count, view);
    }

    fn view_row(&mut self, rows: NativeValue, index: NativeValue, element: &Ty) -> NativeValue {
        let row_bytes = metadata::list_row_bytes(element) as i64;
        self.row_address(rows, index, row_bytes)
    }
}

pub(super) fn view_element(view: &Ty) -> Ty {
    let Ty::View(element, _) = view else {
        unreachable!("a slice view operand")
    };
    (**element).clone()
}
