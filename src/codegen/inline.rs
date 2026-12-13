//! Inline value storage. Runtime operands carry scalar-sized addresses, while
//! escaping ranges and generator frames live in storage belonging to their owner.
use super::*;
use cranelift_codegen::ir::{MemFlagsData, Value as NativeValue};

impl Lowerer<'_, '_> {
    pub(super) fn lower_entry<'a>(
        &mut self,
        body: &'a [Op],
        inputs: usize,
        entry: Entry,
    ) -> Result<&'a [Op]> {
        for (i, (_, ty)) in self.locals.iter().enumerate().take(inputs) {
            if ty.has_inline_storage() && Some(i) != entry.forwarded {
                let value = self.read_local(i as u8);
                self.write_local(i as u8, value);
            }
        }
        let Some(plan) = entry.packed else {
            return Ok(body);
        };
        for op in &body[..plan.load] {
            self.lower(op)?;
        }
        let value = self.read_local(plan.slot);
        let tags = self.high_word(value);
        let tag = self.bcx.ins().band_imm_s(tags, plan.mask);
        self.stack.push((tag, Ty::I64));
        self.lower_match(&plan.arms)?;
        Ok(&body[plan.load + 4..])
    }

    /// Copy `bytes` from `source` to `destination`, which
    /// may overlap. Cranelift inlines copies of up to 32 bytes and calls
    /// `memmove` above that; a nested record is usually larger, and the call
    /// cost several times the copy (issue #550). Up to [`INLINE_COPY_LIMIT`]
    /// bytes are therefore moved in 16-byte vector registers, all loaded
    /// before any is stored so an overlapping copy stays correct.
    pub(super) fn copy_bytes(&mut self, destination: NativeValue, source: NativeValue, bytes: u64) {
        let config = self.module.target_config();
        if bytes <= 32 || bytes > INLINE_COPY_LIMIT || !bytes.is_multiple_of(8) {
            self.bcx.emit_small_memory_copy(
                config,
                destination,
                source,
                bytes,
                if bytes.is_multiple_of(8) { 8 } else { 1 },
                if bytes.is_multiple_of(8) { 8 } else { 1 },
                false,
                if bytes.is_multiple_of(8) {
                    MemFlagsData::trusted()
                } else {
                    MemFlagsData::new().with_notrap()
                },
            );
            return;
        }
        let flags = MemFlagsData::new().with_notrap();
        let mut loaded = Vec::new();
        let mut offset = 0;
        while offset < bytes {
            let ty = if bytes - offset >= 16 {
                types::I64X2
            } else {
                types::I64
            };
            let value = self.bcx.ins().load(ty, flags, source, offset as i32);
            loaded.push((value, offset));
            offset += ty.bytes() as u64;
        }
        for (value, offset) in loaded {
            self.bcx
                .ins()
                .store(flags, value, destination, offset as i32);
        }
    }

    /// Zero `bytes` at `destination`, in vector stores up to
    /// [`INLINE_COPY_LIMIT`] bytes for the reason given at [`Self::copy_bytes`].
    pub(super) fn zero_bytes(&mut self, destination: NativeValue, bytes: u64) {
        let config = self.module.target_config();
        if bytes <= 32 || bytes > INLINE_COPY_LIMIT || !bytes.is_multiple_of(8) {
            self.bcx.emit_small_memset(
                config,
                destination,
                0,
                bytes,
                if bytes.is_multiple_of(8) { 8 } else { 1 },
                if bytes.is_multiple_of(8) {
                    MemFlagsData::trusted()
                } else {
                    MemFlagsData::new().with_notrap()
                },
            );
            return;
        }
        let flags = MemFlagsData::new().with_notrap();
        let zero = self.bcx.ins().iconst(types::I64, 0);
        let wide = self.bcx.ins().splat(types::I64X2, zero);
        let mut offset = 0;
        while offset < bytes {
            let value = if bytes - offset >= 16 { wide } else { zero };
            self.bcx
                .ins()
                .store(flags, value, destination, offset as i32);
            offset += if bytes - offset >= 16 { 16 } else { 8 };
        }
    }

    pub(super) fn inline_storage(&mut self, bytes: usize) -> NativeValue {
        let slot = self
            .bcx
            .create_sized_stack_slot(cranelift_codegen::ir::StackSlotData::new(
                cranelift_codegen::ir::StackSlotKind::ExplicitSlot,
                bytes as u32,
                4,
            ));
        self.bcx.ins().stack_addr(PTR_TY, slot, 0)
    }

    /// Match the hidden result parameter in `tail_abi::layout`. An inline
    /// type such as `array[T, 0]` needs that parameter even for zero bytes.
    pub(super) fn call_result_storage(&mut self, outputs: &[Ty]) -> Option<NativeValue> {
        outputs
            .iter()
            .any(Ty::has_inline_storage)
            .then(|| self.inline_storage(outputs.iter().map(Ty::inline_bytes).sum()))
    }

    pub(super) fn copy_inline_to(
        &mut self,
        value: NativeValue,
        ty: &Ty,
        destination: NativeValue,
    ) -> NativeValue {
        if !ty.has_inline_storage() {
            return value;
        }
        // A newtype's 128 bits are its field's: copy that.
        if let Some(field) = ty.newtype_field() {
            let value = self.unpack(value, &field);
            let copied = self.copy_inline_to(value, &field, destination);
            return self.pack(copied, &field);
        }
        if ty.flat_record() || matches!(ty, Ty::Class(_)) && record_fixes(ty).is_some() {
            return self.copy_record(value, ty, destination);
        }
        if !ty.wide()
            && let Some(bytes) = plain_bytes(ty)
        {
            let copied = self.copy_words(value, destination, bytes);
            if matches!(ty, Ty::Closure(_)) {
                self.copy_capture_values(value, copied);
            }
            return copied;
        }
        // A null value word owns no inline payload, and the runtime returns
        // such a value unchanged. Testing it here keeps calls out of the
        // common payload-free cases, such as `Ok(())` returned as a
        // `Result[(), E]` whose error holds a record (issue #121).
        let packed = self.pack(value, ty);
        let word = self.raw_word(packed);
        let copy = self.bcx.create_block();
        let done = self.bcx.create_block();
        self.bcx.append_block_param(done, types::I128);
        self.bcx.ins().brif(word, copy, &[], done, &[packed.into()]);
        self.bcx.switch_to_block(copy);
        self.bcx.seal_block(copy);
        let copied = if let Ty::Enum(t) = ty
            && let Some(variants) = plain_variants(t)
        {
            self.copy_plain_variant(packed, destination, t, &variants, false)
        } else if let Ty::Enum(outer) = ty
            && outer.is_option()
            && let [Ty::Enum(inner)] = outer.get().variants[1].fields.as_slice()
            && let Some(variants) = plain_variants(inner)
            && variants.len() <= RECORD_FIX_LIMIT
        {
            // Some packs the inner tag above its own bit. Test both
            // together so a scalar payload is never read as an address.
            self.copy_plain_variant(packed, destination, inner, &variants, true)
        } else {
            let metadata = self.module.metadata(ty);
            let gv = self.module.declare_data_in_func(metadata, self.bcx.func);
            let descriptor = self.bcx.ins().symbol_value(PTR_TY, gv);
            let tags = self.high_word(packed);
            let callee = self
                .module
                .declare_func_in_func(self.runtime.copy_inline_payload, self.bcx.func);
            let call = self
                .bcx
                .ins()
                .call(callee, &[word, tags, descriptor, destination]);
            let low = self.bcx.inst_results(call)[0];
            self.bcx.ins().iconcat(low, tags)
        };
        self.bcx.ins().jump(done, &[copied.into()]);
        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
        let result = self.bcx.block_params(done)[0];
        self.unpack(result, ty)
    }

    /// Copy the payload of a sum value whose payload word is not null, given
    /// the bytes each variant with inline storage keeps (see
    /// [`plain_variants`]). Other variants own nothing inline and keep their
    /// value. The tags stay as they are, as in the runtime's `copy_payload`.
    fn copy_plain_variant(
        &mut self,
        packed: NativeValue,
        destination: NativeValue,
        ty: &crate::nominal::Nominal<crate::sum::EnumType>,
        variants: &[(usize, u64)],
        in_option: bool,
    ) -> NativeValue {
        let option_bit = u32::from(in_option);
        let (word, tags) = self.bcx.ins().isplit(packed);
        let tag = self
            .bcx
            .ins()
            .band_imm_s(tags, (1i64 << (ty.tag_bits() + option_bit)) - 1);
        let done = self.bcx.create_block();
        self.bcx.append_block_param(done, types::I128);
        for &(variant, bytes) in variants {
            let copy = self.bcx.create_block();
            let next = self.bcx.create_block();
            let expected = ((variant as i64) << option_bit) | i64::from(option_bit);
            let matches = self.bcx.ins().icmp_imm_s(IntCC::Equal, tag, expected);
            self.bcx.ins().brif(matches, copy, &[], next, &[]);
            self.bcx.switch_to_block(copy);
            self.bcx.seal_block(copy);
            self.copy_bytes(destination, word, bytes);
            self.fix_variant(&ty.get().variants[variant].fields, destination);
            let moved = self.bcx.ins().iconcat(destination, tags);
            self.bcx.ins().jump(done, &[moved.into()]);
            self.bcx.switch_to_block(next);
            self.bcx.seal_block(next);
        }
        self.bcx.ins().jump(done, &[packed.into()]);
        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
        self.bcx.block_params(done)[0]
    }

    /// Copy a record whose nested payloads sit at offsets known here (see
    /// [`record_fixes`]): its bytes, then the address of each nested payload.
    /// A null value word owns nothing and is not copied.
    fn copy_record(
        &mut self,
        value: NativeValue,
        ty: &Ty,
        destination: NativeValue,
    ) -> NativeValue {
        let source = self.raw_word(value);
        let copy = self.bcx.create_block();
        let done = self.bcx.create_block();
        self.bcx.append_block_param(done, types::I128);
        self.bcx
            .ins()
            .brif(source, copy, &[], done, &[value.into()]);
        self.bcx.switch_to_block(copy);
        self.bcx.seal_block(copy);
        self.copy_bytes(destination, source, ty.payload_bytes() as u64);
        if let Ty::Class(_) = ty {
            self.fix_record(ty, destination);
        }
        let tags = self.high_word(value);
        let moved = self.bcx.ins().iconcat(destination, tags);
        self.bcx.ins().jump(done, &[moved.into()]);
        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
        self.bcx.block_params(done)[0]
    }

    /// Point the nested payload addresses of a class record just copied to
    /// `base` at their new places, as the runtime's `Payload::relocate` does.
    fn fix_record(&mut self, ty: &Ty, base: NativeValue) {
        let Ty::Class(t) = ty else {
            unreachable!("record fixes apply to classes")
        };
        let mut offset = t.get().state_bytes() as i32;
        for (_, field) in &t.get().fields {
            self.fix_field(field, base, offset);
            offset += field.field_bytes() as i32;
        }
    }

    /// `fix_record` for the payload of a sum variant just copied to `base`.
    /// A single field is the payload itself; several form a record laid out
    /// as a class's.
    fn fix_variant(&mut self, fields: &[Ty], base: NativeValue) {
        match payload_fields(fields) {
            [] => {}
            [field] => {
                let field = field.newtype_base();
                if matches!(*field, Ty::Class(_)) {
                    self.fix_record(&field, base);
                }
            }
            fields => {
                let mut offset = 0;
                for field in fields {
                    self.fix_field(field, base, offset);
                    offset += field.field_bytes() as i32;
                }
            }
        }
    }

    /// Fix the field at `base + offset` of a record just copied to `base`.
    fn fix_field(&mut self, field: &Ty, base: NativeValue, offset: i32) {
        if field.flat_field() {
            // A flat field has no address of its own; only its payloads move.
            if !field.flat_record() {
                let record = self.bcx.ins().iadd_imm_s(base, offset as i64);
                self.fix_record(&field.newtype_base(), record);
            }
        } else {
            self.fix_slot(field, base, offset);
        }
    }

    /// Move the payload address of the slot at `base + offset` to the inline
    /// storage that follows it, when the slot holds a payload. `record_fixes`
    /// accepted `field`, so its payload layout is known here.
    fn fix_slot(&mut self, field: &Ty, base: NativeValue, offset: i32) {
        if !field.has_inline_storage() {
            return;
        }
        let field = &*field.newtype_base();
        let flags = MemFlagsData::trusted();
        let word = self.bcx.ins().load(types::I64, flags, base, offset);
        let fix = self.bcx.create_block();
        let done = self.bcx.create_block();
        self.bcx.ins().brif(word, fix, &[], done, &[]);
        self.bcx.switch_to_block(fix);
        self.bcx.seal_block(fix);
        let payload = self.bcx.ins().iadd_imm_s(base, offset as i64 + 16);
        match field {
            Ty::Enum(t) => {
                let tags = self.bcx.ins().load(types::I64, flags, base, offset + 8);
                let tag = self.bcx.ins().band_imm_s(tags, (1i64 << t.tag_bits()) - 1);
                for (variant, v) in t.get().variants.iter().enumerate() {
                    if !variant_storage(&v.fields) {
                        continue;
                    }
                    let moved = self.bcx.create_block();
                    let next = self.bcx.create_block();
                    let matches = self.bcx.ins().icmp_imm_s(IntCC::Equal, tag, variant as i64);
                    self.bcx.ins().brif(matches, moved, &[], next, &[]);
                    self.bcx.switch_to_block(moved);
                    self.bcx.seal_block(moved);
                    self.bcx.ins().store(flags, payload, base, offset);
                    self.fix_variant(&v.fields, payload);
                    self.bcx.ins().jump(done, &[]);
                    self.bcx.switch_to_block(next);
                    self.bcx.seal_block(next);
                }
            }
            _ => {
                self.bcx.ins().store(flags, payload, base, offset);
                if matches!(field, Ty::Class(_)) {
                    self.fix_record(field, payload);
                }
            }
        }
        self.bcx.ins().jump(done, &[]);
        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
    }

    /// Release a class `release_fields` accepts field by field, as the
    /// runtime's record release does, without walking its descriptor: a record
    /// whose owned fields were moved out then costs a few loads (issue #544).
    pub(super) fn release_record(&mut self, value: NativeValue, ty: &Ty) {
        let Ty::Class(t) = ty else {
            unreachable!("inline release applies to classes")
        };
        let base = self.raw_word(value);
        let release = self.bcx.create_block();
        let done = self.bcx.create_block();
        self.bcx.ins().brif(base, release, &[], done, &[]);
        self.bcx.switch_to_block(release);
        self.bcx.seal_block(release);
        let mut offset = t.get().state_bytes() as i32;
        for (_, field) in &t.get().fields {
            if field.managed() {
                let packed = if field.flat_field() {
                    let record = self.bcx.ins().iadd_imm_s(base, offset as i64);
                    self.bcx.ins().uextend(types::I128, record)
                } else {
                    self.bcx
                        .ins()
                        .load(types::I128, MemFlagsData::trusted(), base, offset)
                };
                let field_value = self.unpack(packed, field);
                if field.wide() || matches!(field, Ty::Generator(_) | Ty::Closure(_)) {
                    // These test for an empty slot themselves.
                    self.release(field_value, field);
                } else {
                    // A field moved out of leaves a zero word behind.
                    let word = self.raw_word(field_value);
                    let owned = self.bcx.create_block();
                    let next = self.bcx.create_block();
                    self.bcx.ins().brif(word, owned, &[], next, &[]);
                    self.bcx.switch_to_block(owned);
                    self.bcx.seal_block(owned);
                    self.release(field_value, field);
                    self.bcx.ins().jump(next, &[]);
                    self.bcx.switch_to_block(next);
                    self.bcx.seal_block(next);
                }
            }
            offset += field.field_bytes() as i32;
        }
        self.bcx.ins().jump(done, &[]);
        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
    }

    /// Copy a payload of `bytes` plain bytes with no internal addresses to
    /// relocate, such as a range's words: copying a stored range for a loop or
    /// an argument then needs no runtime call (issue #371). A null value word
    /// owns nothing and is not copied.
    fn copy_words(
        &mut self,
        value: NativeValue,
        destination: NativeValue,
        bytes: u64,
    ) -> NativeValue {
        let copy = self.bcx.create_block();
        let done = self.bcx.create_block();
        self.bcx.append_block_param(done, PTR_TY);
        self.bcx.ins().brif(value, copy, &[], done, &[value.into()]);
        self.bcx.switch_to_block(copy);
        self.bcx.seal_block(copy);
        self.copy_bytes(destination, value, bytes);
        self.bcx.ins().jump(done, &[destination.into()]);
        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
        self.bcx.block_params(done)[0]
    }

    /// Copy the pending in-place moves aside after all: the op being lowered
    /// is not the consumer [`Moves`] expected.
    pub(super) fn settle_moves(&mut self) {
        for moved in std::mem::take(&mut self.moves.pending) {
            if let Some(index) = self.stack.iter().rposition(|(value, _)| *value == moved) {
                let ty = self.stack[index].1.clone();
                self.stack[index].0 = self.snapshot_inline(moved, &ty);
            }
        }
    }

    pub(super) fn snapshot_inline(&mut self, value: NativeValue, ty: &Ty) -> NativeValue {
        if self.portable_simd.fresh(value) {
            return value;
        }
        if !ty.has_inline_storage() {
            return value;
        }
        let destination = self.inline_storage(ty.inline_bytes());
        self.copy_inline_to(value, ty, destination)
    }

    pub(super) fn store_slot(&mut self, slot: NativeValue, value: NativeValue, ty: &Ty) {
        let value = if ty.has_inline_storage() {
            let destination = self.bcx.ins().iadd_imm_s(slot, 16);
            self.copy_inline_to(value, ty, destination)
        } else {
            value
        };
        let packed = self.pack(value, ty);
        self.bcx
            .ins()
            .store(MemFlagsData::trusted(), packed, slot, 0);
    }

    pub(super) fn local_offset(&self, index: usize) -> i64 {
        self.locals[..index]
            .iter()
            .map(|(_, t)| t.slot_bytes() as i64)
            .sum()
    }

    pub(super) fn return_values(&mut self, values: Vec<StackEntry>) {
        let returned = self.stage_results(values);
        self.release_locals();
        self.bcx.ins().return_(&returned);
    }

    pub(super) fn stage_results(&mut self, values: Vec<StackEntry>) -> Vec<NativeValue> {
        let mut offset = 0;
        let mut returned = Vec::new();
        for (value, ty) in values {
            let value = if ty.has_inline_storage() {
                let base = self
                    .return_storage
                    .expect("caller-owned inline return storage");
                let destination = self.bcx.ins().iadd_imm_s(base, offset);
                offset += ty.inline_bytes() as i64;
                // Only an inline call shares the lifetime of the caller's
                // frame. ABI returns must relocate even fresh payloads.
                if self.tags.fresh == Some(value)
                    && self.exits.as_ref().is_some_and(|e| e.returns_to.is_some())
                    && matches!(&ty, Ty::Enum(t) if t.is_option())
                    && !ty.managed()
                {
                    value
                } else {
                    self.copy_inline_to(value, &ty, destination)
                }
            } else {
                value
            };
            returned.push(value);
        }
        returned
    }
}

/// The largest copy or clear [`Lowerer::copy_bytes`] emits inline: twelve
/// vector registers, within x86-64's sixteen so the copy needs no spills.
/// Raising it to 256 bytes sped up no measured workload and grew the `.text`
/// of an actor example by a further 2.5%.
const INLINE_COPY_LIMIT: u64 = 192;

/// The bytes of a payload that moves without relocation. Direct array
/// payloads omit ABI tail padding, unlike arrays embedded in a record.
fn plain_bytes(ty: &Ty) -> Option<u64> {
    match &*ty.newtype_base() {
        Ty::Range(_) => Some(32),
        // An environment holds its descriptor and capture slots.
        Ty::Closure(t) if t.captures.iter().all(|(_, t)| !t.has_inline_storage()) => {
            Some(t.bytes() as u64)
        }
        base @ (Ty::Class(_) | Ty::Array(..) | Ty::Slots(..)) if base.flat_record() => {
            Some(base.payload_bytes() as u64)
        }
        _ => None,
    }
}

/// Copying more nested payloads than this calls the runtime's descriptor walk
/// rather than growing the code at every copy site.
const RECORD_FIX_LIMIT: usize = 8;

/// How many nested payload addresses a copy of the class `ty` must fix, when
/// all of them sit at offsets known at compile time: classes, ranges, closures
/// whose captures keep no inline storage, and sums of those. `None` when the
/// copy needs the runtime, such as for a generator frame. A class around a
/// class around a `File` then moves with a byte copy and one address fix
/// (issue #544).
fn record_fixes(ty: &Ty) -> Option<usize> {
    let Ty::Class(t) = ty else { return None };
    // A newtype has its field's layout, not a record's.
    if t.get().newtype_field().is_some() {
        return None;
    }
    let fixes = t
        .get()
        .fields
        .iter()
        .try_fold(0, |n, (_, field)| Some(n + field_fixes(field)?))?;
    (fixes <= RECORD_FIX_LIMIT).then_some(fixes)
}

/// The address fixes for a field of a class or multi-field variant record.
/// A flat field adds only the fixes inside its record.
fn field_fixes(field: &Ty) -> Option<usize> {
    if !field.flat_field() {
        slot_fixes(field)
    } else if field.flat_record() {
        // Match fix_field: even an array or slot store needs no repair
        // when its contents have no internal addresses (ByteBlock, #1083).
        Some(0)
    } else {
        record_fixes(&field.newtype_base())
    }
}

/// The address fixes for a slot holding `ty`, including those inside its payload.
fn slot_fixes(ty: &Ty) -> Option<usize> {
    if !ty.has_inline_storage() {
        return Some(0);
    }
    match &*ty.newtype_base() {
        Ty::Range(_) => Some(1),
        Ty::Closure(_) | Ty::Array(..) | Ty::Slots(..) => plain_bytes(ty).map(|_| 1),
        base @ Ty::Class(_) => Some(1 + record_fixes(base)?),
        Ty::Enum(t) => t
            .get()
            .variants
            .iter()
            .try_fold(1, |n, v| Some(n + variant_fixes(&v.fields)?)),
        _ => None,
    }
}

/// A tuple as the sole payload shares its owner's storage. Its only variant
/// has no layout choice, so planning and emitting repairs can use its fields
/// directly without inspecting (or changing) the packed tuple tag.
fn payload_fields(fields: &[Ty]) -> &[Ty] {
    if let [Ty::Enum(t)] = fields
        && t.tuple()
    {
        &t.local().variants[0].fields
    } else {
        fields
    }
}

/// The address fixes inside one variant's payload once it has moved.
fn variant_fixes(fields: &[Ty]) -> Option<usize> {
    match payload_fields(fields) {
        [] => Some(0),
        [field] if !field.has_inline_storage() => Some(0),
        [field] => match &*field.newtype_base() {
            // A nested sum's own tags are packed into its owner's, so only a
            // sum whose payloads hold no addresses moves without the runtime.
            Ty::Enum(t) => nested_plain_bytes(t).map(|_| 0),
            base @ Ty::Class(_) => record_fixes(base),
            base => slot_fixes(base).map(|n| n - 1),
        },
        fields => fields.iter().try_fold(0, |n, f| Some(n + field_fixes(f)?)),
    }
}

/// How many owned fields an inline release of the class `ty` visits, when it
/// has no destructor and that count is small; `None` leaves the release to
/// the runtime's descriptor walk. Fields that are such classes count their
/// own fields.
pub(super) fn release_fields(ty: &Ty) -> Option<usize> {
    let Ty::Class(t) = ty else { return None };
    let class = t.try_get()?;
    // A newtype releases as its field; a destructor needs the runtime.
    if class.destructor.is_some() || class.newtype_field().is_some() {
        return None;
    }
    let fields = class
        .fields
        .iter()
        .filter(|(_, f)| f.managed())
        .try_fold(0, |n, (_, f)| Some(n + release_fields(f).unwrap_or(1)))?;
    (fields <= RECORD_FIX_LIMIT).then_some(fields)
}

/// Whether a variant with these fields keeps a payload in inline storage.
fn variant_storage(fields: &[Ty]) -> bool {
    match fields {
        [] => false,
        [field] => field.has_inline_storage(),
        _ => true,
    }
}

/// For a sum, each variant with inline storage and the bytes its payload keeps,
/// when every such payload copies without the runtime: a single field with
/// [`plain_bytes`] or a class [`record_fixes`] accepts, or several fields
/// whose nested payloads [`field_fixes`] accepts. A `Result[Bytes, E]` then
/// copies without a runtime call (issue #384), as does a `Result` of a class
/// holding a class (issue #544).
fn plain_variants(ty: &crate::nominal::Nominal<crate::sum::EnumType>) -> Option<Vec<(usize, u64)>> {
    let mut variants = Vec::new();
    for (tag, variant) in ty.get().variants.iter().enumerate() {
        match payload_fields(&variant.fields) {
            [] => {}
            [field] if !field.has_inline_storage() => {}
            [field] => match &*field.newtype_base() {
                base @ Ty::Class(_) => {
                    record_fixes(base)?;
                    variants.push((tag, base.inline_bytes() as u64));
                }
                Ty::Enum(nested) => variants.push((tag, nested_plain_bytes(nested)?)),
                base => variants.push((tag, plain_bytes(base)?)),
            },
            fields => {
                let fixes = fields
                    .iter()
                    .try_fold(0, |n, f| Some(n + field_fixes(f)?))?;
                if fixes > RECORD_FIX_LIMIT {
                    return None;
                }
                variants.push((tag, Lowerer::record_offset(fields.iter()) as u64));
            }
        }
    }
    Some(variants)
}

/// The bytes of a sum's payload when it moves without the runtime although its
/// tag is packed into an owner's tags, so the copy cannot test it: every
/// variant keeps the same number of bytes of inline storage, and none holds an
/// address to fix. A variant without inline storage keeps its payload in the
/// value word itself, which is then no address to copy from. An
/// `Option[std.simd.f64x2]` copies with two vector moves (issue #944).
fn nested_plain_bytes(ty: &crate::nominal::Nominal<crate::sum::EnumType>) -> Option<u64> {
    let mut size = None;
    for variant in &ty.get().variants {
        let bytes = match variant.fields.as_slice() {
            [] => return None,
            [field] if !field.has_inline_storage() => return None,
            [field] => match &*field.newtype_base() {
                base @ Ty::Class(_) => {
                    (record_fixes(base)? == 0).then_some(())?;
                    base.inline_bytes() as u64
                }
                Ty::Enum(nested) => nested_plain_bytes(nested)?,
                base => plain_bytes(base)?,
            },
            fields => {
                let fixes = fields
                    .iter()
                    .try_fold(0, |n, f| Some(n + field_fixes(f)?))?;
                (fixes == 0).then_some(())?;
                Lowerer::record_offset(fields.iter()) as u64
            }
        };
        if *size.get_or_insert(bytes) != bytes {
            return None;
        }
    }
    size
}

/// Moves out of a local whose bytes the consuming operation reads in place.
///
/// Moving a value with inline storage out of a local copies its bytes aside,
/// since the local could be written again while the value is still in use.
/// When the move is an argument a call copies before returning, or a result
/// the return copies to its caller, and only operations that push values come
/// between, nothing can write the local first, so that copy is redundant
/// (issue #550).
#[derive(Default)]
pub(super) struct Moves {
    /// Such `Op::MoveLocal`s, identified by address: the body outlives its
    /// lowering.
    candidates: crate::hash::HashSet<*const Op>,
    /// Local reads consumed immediately by a tuple constructor or the leading match.
    immediate: crate::hash::HashSet<*const Op>,
    /// The values of such moves, until their consumer is lowered. A call
    /// that might keep an argument's address copies them there instead, and
    /// [`Lowerer::settle_moves`] does for any other operation.
    pub(super) pending: Vec<NativeValue>,
}

impl Moves {
    pub(super) fn find(body: &[Op], inlined: bool) -> Self {
        let mut moves = Self::default();
        let mut sequences = vec![body];
        while let Some(ops) = sequences.pop() {
            for (index, op) in ops.iter().enumerate() {
                match op {
                    Op::MoveLocal(_) => {
                        if let Some(Op::Enum(crate::sum::EnumOp::New(t, 0))) = ops.get(index + 1)
                            && t.tuple()
                            && t.get().variants[0].fields.len() > 1
                        {
                            // The last field goes straight into fresh tuple storage.
                            // A single-field constructor can retain the local's
                            // payload address instead of copying its bytes.
                            moves.immediate.insert(op);
                        } else if !inlined {
                            // Only standalone functions use the call/return
                            // forwarding plan. Inlined returns join in the caller.
                            let consumer = ops[index + 1..].iter().find(|op| !Self::passes(op));
                            if matches!(consumer, Some(Op::Call(_) | Op::Return)) {
                                moves.candidates.insert(op);
                            }
                        }
                    }
                    Op::Match(arms) => sequences.extend(arms.iter().map(|arm| arm.body.as_ref())),
                    Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                        sequences.push(body)
                    }
                    Op::Loop { condition, body } => {
                        sequences.extend([condition.as_ref(), body.as_ref()]);
                    }
                    Op::If {
                        then,
                        elifs,
                        otherwise,
                    } => {
                        sequences.extend([then.as_ref(), otherwise.as_ref()]);
                        for arm in elifs.iter() {
                            sequences.extend([arm.condition.as_ref(), arm.body.as_ref()]);
                        }
                    }
                    _ => {}
                }
            }
        }
        moves
    }

    /// Whether `op` may come between a move and its consumer: it only pushes
    /// a value or marks a position, so it writes no local.
    pub(super) fn passes(op: &Op) -> bool {
        matches!(
            op,
            Op::Site(_)
                | Op::CallerSite(_)
                | Op::Access(..)
                | Op::MoveLocal(_)
                | Op::LoadLocal(_)
                | Op::PushInt(_)
                | Op::PushFloat { .. }
                | Op::PushUnit
                | Op::PushStr(_)
                | Op::PushBool(_)
        )
    }

    pub(super) fn prepare_entry(
        &mut self,
        body: &[Op],
        inputs: &[(Variable, Ty)],
        addressed: &mut [bool],
    ) -> Entry {
        let Some((src, packed)) = self.forward_match(body, inputs) else {
            return Entry::default();
        };
        if let Some(plan) = &packed {
            addressed[src] = false;
            addressed[plan.slot as usize] = false;
        }
        Entry {
            forwarded: Some(src),
            packed,
        }
    }

    /// Forward only a parameter matched on entry. This removes the caller
    /// snapshot and the move snapshot together, without scanning other
    /// statements or changing the code for unrelated transfers (issue #1093).
    fn forward_match(
        &mut self,
        body: &[Op],
        inputs: &[(Variable, Ty)],
    ) -> Option<(usize, Option<PackedMatch>)> {
        use crate::sum::EnumOp;
        // Reference parameters introduce loan metadata before the first
        // statement. It emits no instructions and cannot change the slot.
        let first = body
            .iter()
            .position(|op| !matches!(op, Op::Site(_) | Op::Loan(_)))?;
        let [
            transfer @ Op::MoveLocal(src),
            Op::StoreLocal(dst),
            load @ Op::LoadLocal(read),
            Op::Enum(EnumOp::Tag(_)),
            rest @ ..,
        ] = &body[first..]
        else {
            return None;
        };
        let src = *src as usize;
        let (_, ty) = inputs.get(src)?;
        if (*dst as usize) < inputs.len()
            || dst != read
            || !matches!(rest.first(), Some(Op::Match(_)))
        {
            return None;
        }
        // Some packs the inner tag above its own bit. For flat variants
        // clearing the header leaves all payload bytes intact, and no
        // projected field can keep an address into the source slot.
        let Ty::Enum(outer) = ty else { return None };
        if !outer.is_option() || !ty.has_inline_storage() || ty.managed() {
            return None;
        }
        let definition = outer.get();
        let [Ty::Enum(inner)] = definition.variants[1].fields.as_slice() else {
            return None;
        };
        if inner
            .get()
            .variants
            .iter()
            .flat_map(|v| &v.fields)
            .any(Ty::has_inline_storage)
        {
            return None;
        }
        self.immediate.insert(transfer);
        self.immediate.insert(load);
        // Nested patterns can use one match to select an arm and a second
        // to extract its bindings. Only recognize an adjacent projection.
        for op in rest {
            let Op::Match(arms) = op else { break };
            for arm in arms.iter() {
                if let [
                    take @ Op::MoveLocal(slot),
                    Op::Enum(EnumOp::Take(_, 1, 0)),
                    Op::Split(..) | Op::Enum(EnumOp::Field(..)),
                    ..,
                ] = arm.body.as_ref()
                    && slot == dst
                {
                    self.immediate.insert(take);
                }
            }
        }
        let packed = PackedMatch::new(body, first, src as u8, *dst, inner.tag_bits());
        Some((src, packed))
    }

    pub(super) fn immediate(&self, op: &Op) -> bool {
        self.immediate.contains(&(op as *const Op))
    }

    /// Whether the move `op` of a value of type `ty` skips its copy.
    pub(super) fn in_place(&self, op: &Op, ty: &Ty) -> bool {
        ty.has_inline_storage() && self.candidates.contains(&(op as *const Op))
    }
}

#[derive(Default)]
pub(super) struct Entry {
    forwarded: Option<usize>,
    packed: Option<PackedMatch>,
}

/// A leading nested match can dispatch on the packed bits directly when
/// its selector does nothing but translate tags to arm numbers (issue #1099).
struct PackedMatch {
    load: usize,
    slot: u8,
    mask: i64,
    arms: Vec<MatchArm>,
}

impl PackedMatch {
    fn new(body: &[Op], first: usize, src: u8, dst: u8, bits: u32) -> Option<Self> {
        use crate::sum::EnumOp;
        let [Op::Match(selector), Op::Match(actions), ..] = &body[first + 4..] else {
            return None;
        };
        let [some, none] = selector.as_ref() else {
            return None;
        };
        let [
            Op::BorrowLocal(slot, false),
            Op::Enum(EnumOp::FieldRef(_, 1, 0, false)),
            Op::Enum(EnumOp::TagRef(_, false)),
            Op::Match(cases),
        ] = some.body.as_ref()
        else {
            return None;
        };
        let number = |n| Pattern::Int {
            value: Value::I64(n),
            explicit_ty: true,
        };
        let (fallback, tests) = cases.split_last()?;
        let (default, targets) = actions.split_last()?;
        let otherwise = [Op::PushInt(Value::I64(tests.len() as i64))];
        if *slot != dst
            || some.pattern != number(1)
            || none.pattern != Pattern::Wildcard
            || fallback.pattern != Pattern::Wildcard
            || default.pattern != Pattern::Wildcard
            || none.body.as_ref() != otherwise
            || fallback.body.as_ref() != otherwise
            || tests.len() != targets.len()
        {
            return None;
        }
        let mut arms = Vec::with_capacity(actions.len());
        for (index, (case, target)) in tests.iter().zip(targets).enumerate() {
            let Pattern::Int {
                value: Value::I64(tag),
                ..
            } = case.pattern
            else {
                return None;
            };
            if case.body.as_ref() != [Op::PushInt(Value::I64(index as i64))]
                || target.pattern != number(index as i64)
            {
                return None;
            }
            arms.push(MatchArm {
                pattern: number((tag << 1) | 1),
                body: target.body.clone(),
            });
        }
        arms.push(default.clone());

        // The only allowed use of the caller's bytes is a projection at
        // arm entry, before an arm can mutate anything. Later stores or
        // borrows of either local require ordinary addressable storage.
        for arm in &arms {
            let rest = match arm.body.as_ref() {
                [
                    Op::MoveLocal(i),
                    Op::Enum(EnumOp::Take(_, 1, 0)),
                    Op::Split(..) | Op::Enum(EnumOp::Field(..)),
                    rest @ ..,
                ] if *i == dst => rest,
                ops => ops,
            };
            if uses_slot(rest, src, dst) {
                return None;
            }
        }
        if uses_slot(&body[first + 6..], src, dst) {
            return None;
        }
        Some(Self {
            load: first + 2,
            slot: dst,
            mask: (1 << (bits + 1)) - 1,
            arms,
        })
    }
}

fn uses_slot(body: &[Op], src: u8, dst: u8) -> bool {
    let mut used = false;
    crate::threading::walk(body, &mut |op| {
        if let Op::LoadLocal(i) | Op::MoveLocal(i) | Op::StoreLocal(i) | Op::BorrowLocal(i, _) = op
        {
            used |= *i == src || *i == dst;
        }
    });
    used
}
