use super::*;
use crate::sum::EnumOp;
use cranelift_codegen::ir::{InstructionData, Opcode};

/// Runtime slots carry 128 bits: a scalar/pointer payload and binary sum tags.
pub(super) fn pack_value(
    b: &mut FunctionBuilder<'_>,
    value: cranelift_codegen::ir::Value,
    ty: &Ty,
) -> cranelift_codegen::ir::Value {
    if let Some(storage) = ty.native_storage() {
        return pack_value(b, value, &storage);
    }
    if ty.wide() || matches!(ty, Ty::Ref(..) | Ty::View(..)) {
        return value;
    }
    let word = if ty.is_float() {
        let bits = b.ins().bitcast(
            if *ty == Ty::F32 {
                types::I32
            } else {
                types::I64
            },
            cranelift_codegen::ir::MemFlagsData::new(),
            value,
        );
        if *ty == Ty::F32 {
            b.ins().uextend(types::I64, bits)
        } else {
            bits
        }
    } else if clif_type(ty.clone()) == types::I64 {
        value
    } else if is_signed(ty.clone()) {
        b.ins().sextend(types::I64, value)
    } else {
        b.ins().uextend(types::I64, value)
    };
    b.ins().uextend(types::I128, word)
}

/// The tag word of a 128-bit slot. Slot words are split and joined with
/// `isplit`/`iconcat`, which only name the two registers: x64 lowers every
/// 128-bit shift, even by a constant 64, as a dozen-instruction
/// variable-shift sequence that also dominated register allocation (issue #301).
pub(super) fn high_word(
    b: &mut FunctionBuilder<'_>,
    value: cranelift_codegen::ir::Value,
) -> cranelift_codegen::ir::Value {
    split(b, value).1
}

/// The words of a two-word value. A value just built from its words, or
/// widened from one word, gives them back rather than an `isplit`: Cranelift
/// does not see through `isplit`, so constant tag words, such as a payload's
/// zero high word, would otherwise stay unknown to its optimizer (issue #757).
pub(super) fn split(
    b: &mut FunctionBuilder<'_>,
    value: cranelift_codegen::ir::Value,
) -> (cranelift_codegen::ir::Value, cranelift_codegen::ir::Value) {
    let dfg = &b.func.dfg;
    let value = dfg.resolve_aliases(value);
    if let cranelift_codegen::ir::ValueDef::Result(inst, _) = dfg.value_def(value) {
        match dfg.insts[inst] {
            InstructionData::Binary {
                opcode: Opcode::Iconcat,
                args: [low, high],
            } => return (low, high),
            InstructionData::Unary {
                opcode: Opcode::Uextend,
                arg,
            } if dfg.value_type(arg) == types::I64 => {
                let zero = b.ins().iconst(types::I64, 0);
                return (arg, zero);
            }
            _ => {}
        }
    }
    b.ins().isplit(value)
}

/// Facts a `Match` on a local's tag gives its arms, so re-tagging a payload
/// costs nothing (issue #757).
///
/// `match result: case Ok(value): Ok(value)` between two sum types projects
/// the payload out of one sum and wraps it in another: a shift right of the
/// tag word, then a shift left and a tag `or`. When the source is known to
/// hold the variant and both sums give it the same tag in the same number of
/// tag bits, the new value has the source's exact bits, so the construction
/// is the source value itself. The ownership the projection took over passes
/// on unchanged.
///
/// `known` and `projections` hold only facts of the arms enclosing the op
/// being lowered, since each arm truncates them on exit. A single-field
/// `Field` or `Take` scans `known`; a single-field `New` scans the
/// projections, and each matching candidate scans `known`. Both lists grow
/// with the enclosing arms and their field reads, not with function size.
#[derive(Default)]
pub(super) struct TagFacts {
    /// A constructor with scalar fields either has no inline bytes or
    /// allocated its own slot. An enclosing Some can return that slot
    /// directly within the same native frame.
    pub(super) fresh: Option<cranelift_codegen::ir::Value>,
    /// The copy the op just lowered with a `LoadLocal`, and that local.
    pub(super) loaded: Option<(cranelift_codegen::ir::Value, u8)>,
    /// The tag an `Enum(Tag)` just read from a load of a local, and that
    /// local, for a `Match` right after.
    pub(super) matched: Option<(cranelift_codegen::ir::Value, u8)>,
    /// Values with a known tag: each in the body of the match arm that
    /// decided it.
    pub(super) known: Vec<(cranelift_codegen::ir::Value, u64)>,
    /// Single-field projections of values with a known tag.
    pub(super) projections: Vec<Projection>,
}

pub(super) struct Projection {
    payload: cranelift_codegen::ir::Value,
    source: cranelift_codegen::ir::Value,
    tag: usize,
    bits: u32,
}

impl TagFacts {
    fn holds(&self, value: cranelift_codegen::ir::Value, tag: usize) -> bool {
        self.known
            .iter()
            .any(|&(known, t)| known == value && t == tag as u64)
    }
    /// The source whose bits `New` with `tag` in `bits` tag bits would
    /// rebuild around `payload`, while an enclosing arm still knows that the
    /// source holds `tag`. The payload value alone does not suffice: a
    /// projection may return the source's low word, which every arm of the
    /// match shares.
    fn retag(
        &self,
        payload: cranelift_codegen::ir::Value,
        tag: usize,
        bits: u32,
    ) -> Option<cranelift_codegen::ir::Value> {
        self.projections
            .iter()
            .find(|p| {
                p.payload == payload && p.tag == tag && p.bits == bits && self.holds(p.source, tag)
            })
            .map(|p| p.source)
    }
}

/// Whether a payload of type `ty` keeps every bit of its packed word, so
/// unpacking and packing it again rebuilds the same two-word value.
fn full_width(ty: &Ty) -> bool {
    matches!(clif_type(ty.clone()), types::I64 | types::I128) && !ty.is_float()
}

impl Lowerer<'_, '_> {
    pub(super) fn high_word(
        &mut self,
        value: cranelift_codegen::ir::Value,
    ) -> cranelift_codegen::ir::Value {
        high_word(self.bcx, value)
    }

    /// Byte offset of a field inside a multi-field variant's record.
    pub(super) fn record_offset<'t>(fields: impl Iterator<Item = &'t Ty>) -> i64 {
        fields.map(|t| t.field_bytes() as i64).sum()
    }

    /// Fresh stack storage for a record. Zeroed slots own nothing, so a
    /// partially initialized class can be released safely.
    pub(super) fn record_storage(&mut self, bytes: usize) -> cranelift_codegen::ir::Value {
        if bytes == 0 {
            return self.bcx.ins().iconst(PTR_TY, 0);
        }
        let storage = self.inline_storage(bytes);
        self.zero_bytes(storage, bytes as u64);
        storage
    }

    /// Load the field at `offset` of a class or multi-field variant record,
    /// copying its own inline storage out of the record so it survives the
    /// record's release. Also returns the field's place, its slot or, for a
    /// flat field, its record, whose address is the field's value.
    pub(super) fn record_field(
        &mut self,
        record: cranelift_codegen::ir::Value,
        offset: i64,
        ty: &Ty,
    ) -> (cranelift_codegen::ir::Value, cranelift_codegen::ir::Value) {
        let storage = self.raw_word(record);
        let place = self.bcx.ins().iadd_imm_s(storage, offset);
        let value = if ty.flat_field() {
            self.bcx.ins().uextend(types::I128, place)
        } else {
            // On little-endian targets the scalar's native bits start at the
            // slot address. Loading i128 before unpacking keeps both word
            // loads on x86-64 even when the high word is unused.
            let width = if ty.is_numeric() || *ty == Ty::Bool {
                clif_type(ty.clone())
            } else {
                types::I128
            };
            self.bcx.ins().load(
                width,
                cranelift_codegen::ir::MemFlagsData::trusted(),
                place,
                0,
            )
        };
        let value = self.unpack(value, ty);
        (self.snapshot_inline(value, ty), place)
    }

    /// Leave the field `record_field` returned the place of empty: a zero
    /// slot word, or a flat record of zero bytes, which owns nothing.
    fn clear_field(&mut self, place: cranelift_codegen::ir::Value, ty: &Ty) {
        if ty.flat_field() {
            self.zero_bytes(place, ty.payload_bytes() as u64);
            return;
        }
        let zero = self.bcx.ins().iconst(types::I64, 0);
        let zero = self.bcx.ins().uextend(types::I128, zero);
        self.bcx.ins().store(
            cranelift_codegen::ir::MemFlagsData::trusted(),
            zero,
            place,
            0,
        );
    }

    /// The record of the class instance a reference addresses. A record
    /// always follows its slot, and a flat field's reference addresses the
    /// virtual slot before its record, so this needs no load.
    pub(super) fn referenced_record(
        &mut self,
        address: cranelift_codegen::ir::Value,
    ) -> cranelift_codegen::ir::Value {
        self.bcx.ins().iadd_imm_s(address, 16)
    }

    /// Load the field at `offset` of a class value, copying its own inline
    /// storage out of the record so it survives the record's release. A flat
    /// field's value is its record's address.
    pub(super) fn class_field(
        &mut self,
        owner: cranelift_codegen::ir::Value,
        offset: i64,
        ty: &Ty,
    ) -> cranelift_codegen::ir::Value {
        self.record_field(owner, offset, ty).0
    }

    pub(super) fn lower_class(&mut self, op: &crate::record::ClassOp) -> Result<()> {
        use crate::record::ClassOp;
        let (inputs, output) = op.signature().ok_or("invalid class operation")?;
        let newtype = match op {
            ClassOp::WrapQuantity(t)
            | ClassOp::WrapBounded(t)
            | ClassOp::New(t)
            | ClassOp::ArmDrop(t)
            | ClassOp::Field(t, _)
            | ClassOp::FieldRef(t, ..) => t.get().newtype_field().is_some(),
        };
        // A newtype is its field: nothing to allocate, arm, project or
        // release. The `unpack` below converts between the class's 128-bit
        // slot and the field's native type.
        let result = match op {
            ClassOp::WrapQuantity(_) | ClassOp::WrapBounded(_) => {
                self.pop_typed(inputs[0].clone())?.0
            }
            // A newtype around a class record is filled through a reference
            // like that record, so it needs the record's storage: a class
            // slot's word always addresses the record after it.
            ClassOp::New(t) if newtype && Ty::Class(t.clone()).flat_field() => {
                let storage = self.record_storage(Ty::Class(t.clone()).inline_bytes());
                self.bcx.ins().uextend(types::I128, storage)
            }
            ClassOp::New(_) if newtype => {
                let zero = self.bcx.ins().iconst(types::I64, 0);
                self.bcx.ins().uextend(types::I128, zero)
            }
            ClassOp::ArmDrop(_) if newtype => {
                self.pop_typed(inputs[0].clone())?;
                self.bcx.ins().iconst(types::I64, 0)
            }
            ClassOp::Field(..) | ClassOp::FieldRef(..) if newtype => {
                self.pop_typed(inputs[0].clone())?.0
            }
            ClassOp::New(t) => {
                let storage = self.record_storage(Ty::Class(t.clone()).inline_bytes());
                self.bcx.ins().uextend(types::I128, storage)
            }
            ClassOp::ArmDrop(t) => {
                // Mark the state word: initialization completed, so release
                // runs `__del__`. A class without one has nothing to record.
                let (reference, _) = self.pop_typed(inputs[0].clone())?;
                if t.get().state_bytes() != 0 {
                    let address = self.raw_word(reference);
                    let storage = self.referenced_record(address);
                    let one = self.bcx.ins().iconst(types::I64, 1);
                    self.bcx.ins().store(
                        cranelift_codegen::ir::MemFlagsData::trusted(),
                        one,
                        storage,
                        0,
                    );
                }
                self.bcx.ins().iconst(types::I64, 0)
            }
            ClassOp::Field(t, i) => {
                let (owner, _) = self.pop_typed(inputs[0].clone())?;
                let offset = t.get().field_offset(*i) as i64;
                let value = self.class_field(owner, offset, &output);
                self.retain(value, &output);
                self.release(owner, &inputs[0]);
                self.pack(value, &output)
            }
            ClassOp::FieldRef(t, i, _) => {
                let (address, _) = self.pop_typed(inputs[0].clone())?;
                let address = self.raw_word(address);
                let owner = self.referenced_record(address);
                let mut offset = t.get().field_offset(*i) as i64;
                // A flat field has no slot: its reference addresses the
                // virtual slot just before its record.
                if t.get().fields[*i].1.flat_field() {
                    offset -= 16;
                }
                self.bcx.ins().iadd_imm_s(owner, offset)
            }
        };
        let result = self.unpack(result, &output);
        let result = if let ClassOp::Field(class, 0) = op {
            self.bounded_value(class, result)
        } else {
            result
        };
        self.stack.push((result, output));
        Ok(())
    }

    /// `value`, just returned by `get` on a `Bounded[T, lo, hi]` with
    /// `lo >= 0`, with the type's bounds recorded as facts. The frontend constructs a
    /// `Bounded` only from a literal in range, after `try_from`'s test, or
    /// from a value `from` proved in range, and its field cannot be
    /// assigned, so the field is in `lo..=hi`.
    ///
    /// The facts go on a copy, not on `value`: after `try_from(x)` the field
    /// is the SSA value of `x`, which is also used where the range test
    /// failed, and a fact holds wherever its value is used. The optimizer
    /// folds the copy away. An interval with `lo < 0` records nothing: the
    /// facts describe nonnegative values only.
    pub(super) fn bounded_value(
        &mut self,
        t: &crate::nominal::Nominal<crate::record::ClassType>,
        value: cranelift_codegen::ir::Value,
    ) -> cranelift_codegen::ir::Value {
        let Some((lo, hi)) = t.get().bounds else {
            return value;
        };
        let dfg = &self.bcx.func.dfg;
        let ty = dfg.value_type(value);
        if lo < 0
            || !ty.is_int()
            || ty.bits() > 64
            || hi > i128::from(super::signed_max(ty))
            || super::known::known_signed(dfg, value).is_some()
        {
            return value;
        }
        let copy = self.bcx.ins().iadd_imm_s(value, 0);
        self.counters.nonnegative.insert(copy);
        self.counters.at_most.insert(copy, hi as u64);
        copy
    }

    /// Move every field out of a multi-field variant or tuple.
    pub(super) fn lower_split(
        &mut self,
        t: &crate::nominal::Nominal<crate::sum::EnumType>,
        tag: usize,
    ) -> Result<()> {
        let ty = Ty::Enum(t.clone());
        let (value, _) = self.pop_typed(ty)?;
        let fields = t.get().variants[tag].fields.clone();
        if t.get().variants.len() == 1 && self.split_simd(value, &fields) {
            return Ok(());
        }
        let payload = self.tagged_payload(value, t.tag_bits());
        let mut offset = 0;
        for field in fields {
            let (value, _) = self.record_field(payload, offset, &field);
            offset += field.field_bytes() as i64;
            self.stack.push((value, field));
        }
        Ok(())
    }

    /// Move every field out of a class record. The record is inline storage
    /// and the class has no `__del__`, so nothing is released.
    pub(super) fn lower_split_class(
        &mut self,
        t: &crate::nominal::Nominal<crate::record::ClassType>,
    ) -> Result<()> {
        let (record, _) = self.pop_typed(Ty::Class(t.clone()))?;
        let definition = t.get();
        for (index, (_, field)) in definition.fields.iter().enumerate() {
            let offset = definition.field_offset(index) as i64;
            let (value, _) = self.record_field(record, offset, field);
            self.stack.push((value, field.clone()));
        }
        Ok(())
    }

    /// Whether `value` is the copy the previous op loaded from a local slot;
    /// if so, the instructions that counted it are removed, and the caller
    /// reads it in place and does not release it. A `match` reads its owned
    /// scrutinee's tag this way before an arm moves the value (issue #388).
    fn forget_counted_copy(&mut self, value: cranelift_codegen::ir::Value) -> bool {
        match self.fresh_load.take() {
            Some(super::FreshLoad {
                value: fresh,
                counting,
                ..
            }) if fresh == value && !counting.is_empty() => {
                for inst in counting {
                    self.bcx.func.layout.remove_inst(inst);
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn lower_enum(&mut self, op: &EnumOp) -> Result<()> {
        let (inputs, output) = op.signature().ok_or("invalid enum operation")?;
        if matches!(op, EnumOp::New(_, 0)) && self.construct_simd(&output)? {
            return Ok(());
        }
        if let EnumOp::Widen(source, target) | EnumOp::Narrow(source, target) = op {
            let (value, _) = self.pop_typed((**source).clone())?;
            let packed = self.pack(value, source);
            let result = self.widen_sum(packed, source, target);
            let result = self.unpack(result, target);
            self.stack.push((result, (**target).clone()));
            return Ok(());
        }
        if let EnumOp::TagRef(t, _) | EnumOp::FieldRef(t, ..) = op {
            let (reference, _) = self.pop_typed(inputs[0].clone())?;
            let result = match op {
                EnumOp::TagRef(..) => {
                    let packed = self.read_reference(reference);
                    let tags = self.high_word(packed);
                    let mask = (t.get().variants.len().next_power_of_two() - 1).max(1);
                    self.bcx.ins().band_imm_s(tags, mask as i64)
                }
                EnumOp::FieldRef(_, tag, field, _) => {
                    let fields = &t.get().variants[*tag].fields;
                    if fields.len() == 1 {
                        let (address, shift) = self.split_reference(reference);
                        let shift = self.bcx.ins().iadd_imm_s(shift, t.tag_bits() as i64);
                        self.bcx.ins().iconcat(address, shift)
                    } else {
                        // The payload word in the slot addresses the record.
                        let address = self.raw_word(reference);
                        let storage = self.bcx.ins().load(
                            PTR_TY,
                            cranelift_codegen::ir::MemFlagsData::trusted(),
                            address,
                            0,
                        );
                        let mut offset = Self::record_offset(fields[..*field].iter());
                        // A flat field has no slot: its reference addresses
                        // the virtual slot just before its record.
                        if fields[*field].flat_field() {
                            offset -= 16;
                        }
                        let slot = self.bcx.ins().iadd_imm_s(storage, offset);
                        self.bcx.ins().uextend(types::I128, slot)
                    }
                }
                _ => unreachable!(),
            };
            let result = self.unpack(result, &output);
            self.stack.push((result, output));
            return Ok(());
        }
        let t = match op {
            EnumOp::New(t, _)
            | EnumOp::Unwrap(t)
            | EnumOp::ArithmeticValue(t)
            | EnumOp::Tag(t)
            | EnumOp::Ordered(t)
            | EnumOp::Field(t, _, _)
            | EnumOp::Take(t, _, _) => t,
            EnumOp::TagRef(..) | EnumOp::FieldRef(..) | EnumOp::Widen(..) | EnumOp::Narrow(..) => {
                unreachable!()
            }
        };
        // The source and tags of a single-field projection, for a
        // construction that puts the payload back; see [`TagFacts`].
        let mut projected = None;
        let result = match op {
            EnumOp::Unwrap(t) | EnumOp::ArithmeticValue(t) => {
                let (value, _) = self.pop_typed(inputs[0].clone())?;
                let tag = self.sum_tag(value);
                let failed =
                    self.bcx
                        .ins()
                        .icmp_imm_s(IntCC::NotEqual, tag, i64::from(t.is_option()));
                self.trap_if(
                    failed,
                    if matches!(op, EnumOp::ArithmeticValue(_)) {
                        TrapKind::ArithmeticOverflow
                    } else {
                        TrapKind::Unwrap {
                            option: t.is_option(),
                        }
                    },
                )?;
                match self.portable_simd.option_payload(value) {
                    Some(payload) => payload,
                    None => self.sum_payload(value),
                }
            }
            EnumOp::New(_, tag) => {
                let mut fresh = false;
                let payload = match inputs.as_slice() {
                    [] => {
                        let zero = self.bcx.ins().iconst(types::I64, 0);
                        self.bcx.ins().uextend(types::I128, zero)
                    }
                    [ty] => {
                        let (v, _) = self.pop_typed(ty.clone())?;
                        fresh = t.is_option() && self.tags.fresh == Some(v);
                        if let Some(source) = self.tags.retag(v, *tag, t.tag_bits())
                            && full_width(ty)
                            && clif_type(output.clone()) == types::I128
                        {
                            self.stack.push((source, output));
                            return Ok(());
                        }
                        self.pack(v, ty)
                    }
                    fields => {
                        let mut values = Vec::new();
                        for ty in fields.iter().rev() {
                            let (value, _) = self.pop_typed(ty.clone())?;
                            values.push(value);
                        }
                        values.reverse();
                        let bytes = Self::record_offset(fields.iter()) as usize;
                        let storage = self.inline_storage(bytes);
                        let mut offset = 0;
                        for (value, ty) in values.into_iter().zip(fields) {
                            let place = self.bcx.ins().iadd_imm_s(storage, offset);
                            if ty.flat_field() {
                                self.write_record(value, ty, place);
                            } else {
                                self.store_slot(place, value, ty);
                            }
                            offset += ty.field_bytes() as i64;
                        }
                        self.bcx.ins().uextend(types::I128, storage)
                    }
                };
                let result = self.wrap_tagged(payload, *tag, t.tag_bits());
                // Track only flat enum constructors and Some of such a
                // constructor. An unrelated option (including Nothing)
                // keeps its ordinary return path.
                if !t.is_option() && output.has_inline_storage() {
                    fresh = !inputs.iter().any(Ty::has_inline_storage);
                }
                self.tags.fresh = fresh.then_some(result);
                result
            }
            EnumOp::Ordered(_) => {
                // Fieldless variants are their tag alone, and the declaration
                // order makes the tag one more than the sign.
                let (sign, _) = self.pop_typed(Ty::I64)?;
                let tag = self.bcx.ins().iadd_imm_s(sign, 1);
                let word = self.bcx.ins().iconst(types::I64, 0);
                self.bcx.ins().iconcat(word, tag)
            }
            EnumOp::Tag(_) => {
                let (value, _) = self.pop_typed(inputs[0].clone())?;
                let tags = self.high_word(value);
                let mask = (t.get().variants.len().next_power_of_two() - 1).max(1);
                let tag = self.bcx.ins().band_imm_s(tags, mask as i64);
                if let Some((loaded, local)) = self.tags.loaded
                    && loaded == value
                {
                    self.tags.matched = Some((tag, local));
                }
                if !self.forget_counted_copy(value) {
                    self.release(value, &inputs[0]);
                }
                tag
            }
            EnumOp::Field(_, tag, field) | EnumOp::Take(_, tag, field) => {
                let (value, _) = self.pop_typed(inputs[0].clone())?;
                let fields = t.get().variants[*tag].fields.clone();
                if fields.len() == 1 {
                    if self.tags.holds(value, *tag) {
                        projected = Some((value, *tag, t.tag_bits()));
                    }
                    // Single-payload projection transfers this operand's
                    // ownership. Any remaining source binding owns its own retain.
                    match self.portable_simd.option_payload(value) {
                        Some(payload) if *tag == 1 => payload,
                        _ => self.tagged_payload(value, t.tag_bits()),
                    }
                } else {
                    let payload = self.tagged_payload(value, t.tag_bits());
                    let offset = Self::record_offset(fields[..*field].iter());
                    let (field_value, place) = self.record_field(payload, offset, &output);
                    if matches!(op, EnumOp::Take(..)) {
                        self.clear_field(place, &output);
                    } else {
                        self.retain(field_value, &output);
                    }
                    self.release(value, &inputs[0]);
                    self.pack(field_value, &output)
                }
            }
            EnumOp::TagRef(..) | EnumOp::FieldRef(..) | EnumOp::Widen(..) | EnumOp::Narrow(..) => {
                unreachable!()
            }
        };
        let unpacked = self.unpack(result, &output);
        if let EnumOp::Tag(_) = op
            && let Some((tag, _)) = &mut self.tags.matched
            && *tag == result
        {
            *tag = unpacked;
        }
        if let Some((source, tag, bits)) = projected {
            self.tags.projections.push(Projection {
                payload: unpacked,
                source,
                tag,
                bits,
            });
        }
        self.stack.push((unpacked, output));
        Ok(())
    }

    /// Retag packed values without retaining, releasing, or allocating payloads.
    pub(super) fn widen_sum(
        &mut self,
        value: cranelift_codegen::ir::Value,
        source: &Ty,
        target: &Ty,
    ) -> cranelift_codegen::ir::Value {
        if source == target {
            return value;
        }
        let Ty::Enum(to) = target else { unreachable!() };
        if to.anonymous() {
            let targets = crate::sum::members(target);
            if let Ty::Enum(from) = source
                && from.anonymous()
            {
                let tags = self.high_word(value);
                let mask = (from.get().variants.len().next_power_of_two() - 1).max(1);
                let old_tag = self.bcx.ins().band_imm_s(tags, mask as i64);
                let mut tag = self.bcx.ins().iconst(types::I64, 0);
                for (index, member) in crate::sum::members(source).iter().enumerate() {
                    // A narrowing leaves out members that cannot be active.
                    let Some(destination) = targets.iter().position(|t| t == member) else {
                        continue;
                    };
                    let selected = self
                        .bcx
                        .ins()
                        .icmp_imm_s(IntCC::Equal, old_tag, index as i64);
                    let new_tag = self.bcx.ins().iconst(types::I64, destination as i64);
                    tag = self.bcx.ins().select(selected, new_tag, tag);
                }
                let payload = self.tagged_payload(value, from.tag_bits());
                let wrapped = self.wrap_tagged(payload, 0, to.tag_bits());
                let (word, tags) = split(self.bcx, wrapped);
                let tags = self.bcx.ins().bor(tags, tag);
                return self.bcx.ins().iconcat(word, tags);
            }
            return self.wrap_tagged(
                value,
                targets.iter().position(|t| t == source).unwrap(),
                to.tag_bits(),
            );
        }
        let Ty::Enum(from) = source else {
            unreachable!()
        };
        debug_assert!(from.is_result() && to.is_result());
        let success = self.bcx.create_block();
        let failure = self.bcx.create_block();
        let done = self.bcx.create_block();
        self.bcx.append_block_param(done, types::I128);
        let tag = self.sum_tag(value);
        let ok = self.bcx.ins().icmp_imm_s(IntCC::Equal, tag, 0);
        self.bcx.ins().brif(ok, success, &[], failure, &[]);
        self.bcx.switch_to_block(success);
        self.bcx.seal_block(success);
        self.bcx.ins().jump(done, &[value.into()]);
        self.bcx.switch_to_block(failure);
        self.bcx.seal_block(failure);
        let payload = self.sum_payload(value);
        let widened = self.widen_sum(
            payload,
            &from.get().variants[1].fields[0],
            &to.get().variants[1].fields[0],
        );
        let result = self.wrap_sum(widened, 1);
        self.bcx.ins().jump(done, &[result.into()]);
        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
        self.bcx.block_params(done)[0]
    }

    pub(super) fn pack(
        &mut self,
        value: cranelift_codegen::ir::Value,
        ty: &Ty,
    ) -> cranelift_codegen::ir::Value {
        pack_value(self.bcx, value, ty)
    }
    pub(super) fn unpack(
        &mut self,
        value: cranelift_codegen::ir::Value,
        ty: &Ty,
    ) -> cranelift_codegen::ir::Value {
        if let Some(storage) = ty.native_storage() {
            return self.unpack(value, &storage);
        }
        let target = clif_type(ty.clone());
        if self.bcx.func.dfg.value_type(value) == target {
            return value;
        }
        if ty.wide() || matches!(ty, Ty::Ref(..) | Ty::View(..)) {
            return if self.bcx.func.dfg.value_type(value) == types::I128 {
                value
            } else {
                self.bcx.ins().uextend(types::I128, value)
            };
        }
        let value = self.raw_word(value);
        if ty.is_float() {
            let bits = if *ty == Ty::F32 {
                self.bcx.ins().ireduce(types::I32, value)
            } else {
                value
            };
            return self.bcx.ins().bitcast(
                target,
                cranelift_codegen::ir::MemFlagsData::new(),
                bits,
            );
        }
        if target == types::I64 {
            value
        } else {
            self.bcx.ins().ireduce(target, value)
        }
    }

    pub(super) fn raw_word(
        &mut self,
        value: cranelift_codegen::ir::Value,
    ) -> cranelift_codegen::ir::Value {
        let dfg = &self.bcx.func.dfg;
        if dfg.value_type(value) != types::I128 {
            return value;
        }
        // As in [`split`], a value built from its low word gives it back.
        if let cranelift_codegen::ir::ValueDef::Result(inst, _) =
            dfg.value_def(dfg.resolve_aliases(value))
        {
            match dfg.insts[inst] {
                InstructionData::Binary {
                    opcode: Opcode::Iconcat,
                    args: [low, _],
                } => return low,
                InstructionData::Unary {
                    opcode: Opcode::Uextend,
                    arg,
                } if dfg.value_type(arg) == types::I64 => return arg,
                _ => {}
            }
        }
        self.bcx.ins().ireduce(types::I64, value)
    }
    pub(super) fn sum_tag(
        &mut self,
        value: cranelift_codegen::ir::Value,
    ) -> cranelift_codegen::ir::Value {
        let tags = self.high_word(value);
        self.bcx.ins().band_imm_s(tags, 1)
    }
    pub(super) fn sum_payload(
        &mut self,
        value: cranelift_codegen::ir::Value,
    ) -> cranelift_codegen::ir::Value {
        self.tagged_payload(value, 1)
    }
    fn tagged_payload(
        &mut self,
        value: cranelift_codegen::ir::Value,
        bits: u32,
    ) -> cranelift_codegen::ir::Value {
        let (word, tags) = split(self.bcx, value);
        let tags = self.bcx.ins().ushr_imm_s(tags, bits as i64);
        self.bcx.ins().iconcat(word, tags)
    }
    pub(super) fn wrap_sum(
        &mut self,
        value: cranelift_codegen::ir::Value,
        tag: usize,
    ) -> cranelift_codegen::ir::Value {
        self.wrap_tagged(value, tag, 1)
    }
    fn wrap_tagged(
        &mut self,
        value: cranelift_codegen::ir::Value,
        tag: usize,
        bits: u32,
    ) -> cranelift_codegen::ir::Value {
        let (word, tags) = split(self.bcx, value);
        let tags = self.bcx.ins().ishl_imm_s(tags, bits as i64);
        let tags = self.bcx.ins().bor_imm_s(tags, tag as i64);
        self.bcx.ins().iconcat(word, tags)
    }
    pub(super) fn lower_try(
        &mut self,
        source: &crate::nominal::Nominal<crate::sum::EnumType>,
        target: &crate::nominal::Nominal<crate::sum::EnumType>,
        cleanup: &Arc<[Op]>,
    ) -> Result<()> {
        let (value, _) = self.pop_typed(Ty::Enum(source.clone()))?;
        let success_tag = usize::from(source.is_option());
        let failure = self.bcx.create_block();
        let ty = source.get().variants[success_tag].fields[0].clone();
        // Arrivals known to hold the success variant can skip the test.
        let bypass = self.bypass_try(value, success_tag as u64, &ty, failure);
        self.seal_joins();
        let payload = self.sum_payload(value);
        let success = match bypass {
            // Only known failures still arrive here.
            Some((success, true)) => {
                self.bcx.ins().jump(failure, &[]);
                success
            }
            _ => {
                let tag = self.sum_tag(value);
                let ready = self
                    .bcx
                    .ins()
                    .icmp_imm_s(IntCC::Equal, tag, success_tag as i64);
                match bypass {
                    Some((success, _)) => {
                        let word = self.raw_word(payload);
                        let param = self.bcx.block_params(success)[0];
                        let word = if self.bcx.func.dfg.value_type(param) == types::I8 {
                            self.bcx.ins().ireduce(types::I8, word)
                        } else {
                            word
                        };
                        let word = BlockArg::Value(word);
                        self.bcx.ins().brif(ready, success, &[word], failure, &[]);
                        success
                    }
                    None => {
                        let success = self.bcx.create_block();
                        self.bcx.ins().brif(ready, success, &[], failure, &[]);
                        success
                    }
                }
            }
        };
        self.bcx.switch_to_block(failure);
        self.bcx.seal_block(failure);
        let residual = if target.discards_error() {
            // Erasure consumes the original error, including its destructor,
            // before cleaning up earlier operands and the enclosing scope.
            self.release(payload, &source.get().variants[1].fields[0]);
            let zero = self.bcx.ins().iconst(types::I64, 0);
            let marker = self.bcx.ins().uextend(types::I128, zero);
            self.wrap_sum(marker, 1)
        } else {
            let payload = if source.is_result() {
                self.widen_sum(
                    payload,
                    &source.get().variants[1].fields[0],
                    &target.get().variants[1].fields[0],
                )
            } else {
                payload
            };
            self.wrap_sum(payload, 1 - success_tag)
        };
        // The error has either transferred into residual or been discarded.
        // Earlier operands and locals still need normal early-return cleanup.
        let pending = self.stack.clone();
        self.release_stack();
        let values = vec![(residual, Ty::Enum(target.clone()))];
        self.leave(values, cleanup)?;
        self.stack = pending;
        self.bcx.switch_to_block(success);
        self.bcx.seal_block(success);
        let payload = match bypass {
            Some((success, _)) => self.bcx.block_params(success)[0],
            None => payload,
        };
        let payload = self.unpack(payload, &ty);
        self.stack.push((payload, ty));
        Ok(())
    }

    /// Both outcomes are built from registers and one is selected, so a
    /// checked conversion neither branches nor calls the runtime.
    pub(super) fn lower_try_cast(&mut self, target: &Ty) -> Result<()> {
        let (value, source) = self
            .stack
            .pop()
            .ok_or("AOT: stack underflow on checked cast")?;
        let Ty::Enum(error) = crate::sum::range_error() else {
            unreachable!()
        };
        let Ty::Enum(result) = crate::sum::result(target.clone(), Ty::Enum(error.clone())) else {
            unreachable!()
        };
        if source.is_float() {
            // The bare cast's range test: truncation toward zero must land in
            // the target range, and NaN never does.
            let (min, end) = target
                .int_range()
                .ok_or("AOT: checked cast requires an integer target")?;
            let out_of_range = self.float_out_of_range(value, &source, min, end);
            let fits = self.bcx.ins().bxor_imm_u(out_of_range, 1);
            let converted = self.cast(value, source, target.clone());
            return self.choose_try_cast(converted, target, Some(fits), result, error);
        }
        let (Some((source_min, source_end)), Some((target_min, target_end))) =
            (source.int_range(), target.int_range())
        else {
            return Err("AOT: checked cast requires integer types".into());
        };
        // A bound the source type cannot cross needs no comparison. One that
        // it can cross lies inside the source range, so it is representable
        // as a constant of the source type.
        let width = clif_type(source.clone());
        let signed = is_signed(source.clone());
        let mut fits = None;
        if source_min < target_min {
            let min = self.bcx.ins().iconst(width, target_min as i64);
            fits = Some(
                self.bcx
                    .ins()
                    .icmp(IntCC::SignedGreaterThanOrEqual, value, min),
            );
        }
        if source_end > target_end {
            let max = self.bcx.ins().iconst(width, (target_end - 1) as i64);
            let below = self.bcx.ins().icmp(
                if signed {
                    IntCC::SignedLessThanOrEqual
                } else {
                    IntCC::UnsignedLessThanOrEqual
                },
                value,
                max,
            );
            fits = Some(match fits {
                Some(above) => self.bcx.ins().band(above, below),
                None => below,
            });
        }
        let converted = self.cast(value, source, target.clone());
        self.choose_try_cast(converted, target, fits, result, error)
    }

    /// Push `Ok(converted)`, or `Err(RangeError.OutOfRange)` where `fits`
    /// is false.
    fn choose_try_cast(
        &mut self,
        converted: cranelift_codegen::ir::Value,
        target: &Ty,
        fits: Option<cranelift_codegen::ir::Value>,
        result: crate::nominal::Nominal<crate::sum::EnumType>,
        error: crate::nominal::Nominal<crate::sum::EnumType>,
    ) -> Result<()> {
        self.stack.push((converted, target.clone()));
        self.lower_enum(&EnumOp::New(result.clone(), 0))?;
        let Some(fits) = fits else {
            return Ok(());
        };
        let (ok, output) = self.stack.pop().ok_or("AOT: missing checked cast result")?;
        let out_of_range = error
            .get()
            .variants
            .iter()
            .position(|variant| variant.name == "OutOfRange")
            .ok_or("AOT: RangeError has no OutOfRange variant")?;
        self.lower_enum(&EnumOp::New(error, out_of_range))?;
        self.lower_enum(&EnumOp::New(result, 1))?;
        let (failed, _) = self.stack.pop().ok_or("AOT: missing checked cast error")?;
        let chosen = self.bcx.ins().select(fits, ok, failed);
        self.stack.push((chosen, output));
        Ok(())
    }
}

/// Where a plain box's content starts: right after its 16-byte header. The
/// box keeps no descriptor word; its header's destroy entry comes from the
/// box type's descriptor (issue #814).
pub(super) const BOX_CONTENT: i64 = 16;

/// The offset within a plain box of a reference to its `content`. A class
/// with a record is stored flat at [`BOX_CONTENT`], without a value word, so
/// a reference to it names the 16 bytes before the record, as for a flat
/// field: the box header. Other content keeps its slot at [`BOX_CONTENT`].
/// The runtime's `Boxed::content` decides the same way.
pub(super) fn box_content_offset(content: &Ty) -> i64 {
    if content.flat_field() {
        BOX_CONTENT - 16
    } else {
        BOX_CONTENT
    }
}

impl Lowerer<'_, '_> {
    pub(super) fn lower_box(&mut self, op: &crate::boxed::BoxOp) -> Result<()> {
        use crate::boxed::BoxOp;
        let (inputs, output) = op.signature();
        let result = match op {
            BoxOp::Selected(_) => {
                // Box and Shared have the same object layout. The allocator
                // entry relocates the input only on success. A constructor
                // consumes it on both exits, so finish the failed move here.
                let content = &inputs[0];
                let (handle, _) = self.pop_typed(inputs[1].clone())?;
                let (operand, _) = self.pop_typed(content.clone())?;
                let boxed = Ty::Box(Ty::arc(content.clone()));
                let value = self.pack(operand, content);
                let result = self.collection_call(
                    crate::collection_opcodes::ALLOCATOR_BOX,
                    &[handle, value],
                    Some(&boxed),
                )?;
                if content.managed() {
                    let (_, tags) = split(self.bcx, result);
                    let failed = self.bcx.ins().band_imm_s(tags, 1);
                    let cleanup = self.bcx.create_block();
                    let done = self.bcx.create_block();
                    self.bcx.ins().brif(failed, cleanup, &[], done, &[]);
                    self.bcx.switch_to_block(cleanup);
                    self.bcx.seal_block(cleanup);
                    self.release(operand, content);
                    self.bcx.ins().jump(done, &[]);
                    self.bcx.switch_to_block(done);
                    self.bcx.seal_block(done);
                }
                result
            }
            BoxOp::New(t) | BoxOp::Share(t) if t.has_inline_storage() => {
                let (operand, _) = self.pop_typed(t.clone())?;
                self.box_in_place(operand, t)?
            }
            BoxOp::New(t) | BoxOp::Share(t) => {
                // The runtime moves the value into the box, or drops it on failure.
                let (operand, _) = self.pop_typed(t.clone())?;
                let value = self.pack(operand, t);
                let boxed = Ty::Box(Ty::arc(t.clone()));
                self.collection_call(119, &[value], Some(&boxed))?
            }
            BoxOp::Take(t) => {
                let (operand, _) = self.pop_typed(inputs[0].clone())?;
                let slot = self.bcx.ins().iadd_imm_s(operand, BOX_CONTENT);
                let value = if t.flat_field() {
                    // The record is stored where the slot would be; see
                    // `box_content_offset`.
                    self.bcx.ins().uextend(types::I128, slot)
                } else {
                    self.bcx.ins().load(
                        types::I128,
                        cranelift_codegen::ir::MemFlagsData::trusted(),
                        slot,
                        0,
                    )
                };
                let value = self.unpack(value, t);
                let value = self.snapshot_inline(value, t);
                // A plain box has no descriptor word, so the runtime needs
                // the box type's to clear the content's storage.
                let boxed = Ty::Box(Ty::arc(t.clone()));
                self.collection_call(120, &[operand], Some(&boxed))?;
                self.pack(value, t)
            }
            BoxOp::Ref(t, _) | BoxOp::SharedRef(t) => {
                // A reference to the box's slot becomes one to its content.
                let (operand, _) = self.pop_typed(inputs[0].clone())?;
                let address = self.raw_word(operand);
                let boxed = self.bcx.ins().load(
                    PTR_TY,
                    cranelift_codegen::ir::MemFlagsData::trusted(),
                    address,
                    0,
                );
                let slot = self.bcx.ins().iadd_imm_s(boxed, box_content_offset(t));
                self.bcx.ins().uextend(types::I128, slot)
            }
        };
        let result = self.unpack(result, &output);
        self.stack.push((result, output));
        Ok(())
    }
}
