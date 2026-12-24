//! Calls to `__cmp__`, from compiled comparisons and from the runtime.
//! See book/src/design/toolchain/02-architecture/values.md.
use super::*;
use crate::collection::Relation;

fn signature(mut signature: Signature) -> Signature {
    signature.params.extend([AbiParam::new(types::I64); 4]);
    signature.returns.push(AbiParam::new(types::I64));
    signature
}

/// Declare the native entry of `name` when it is a `__cmp__`.
pub(super) fn declare(name: &str, module: &mut ObjectModule) -> Result<Option<FuncId>> {
    if !crate::ordering::is_hook(name) {
        return Ok(None);
    }
    let signature = signature(module.make_signature());
    Ok(Some(module.declare_function(
        &format!("__plenty_compare_{name}"),
        Linkage::Local,
        &signature,
    )?))
}

/// The entry a type descriptor holds: two borrowed values as 64-bit halves
/// in, and -1, 0 or 1 out.
pub(super) fn build_adapter(
    name: &str,
    id: FuncId,
    functions: &HashMap<String, UserFn>,
    str_data: &StrData,
    runtime: &Runtime,
    out: &mut Worker,
) -> Result<()> {
    let ty = match &functions[name].sig.inputs[0].1 {
        Ty::Ref(ty, _) => (**ty).clone(),
        _ => return Err("`__cmp__` takes references".into()),
    };
    let mut module = out.symbols();
    let signature = signature(module.make_signature());
    let mut func = Function::with_name_signature(UserFuncName::user(0, id.as_u32()), signature);
    let mut bcx = FunctionBuilder::new(&mut func, &mut out.builder);
    let entry = bcx.create_block();
    bcx.append_block_params_for_function_params(entry);
    bcx.switch_to_block(entry);
    bcx.seal_block(entry);
    let params = bcx.block_params(entry).to_vec();
    let mut lower = Lowerer {
        bcx: &mut bcx,
        module: &mut module,
        runtime,
        user_fns: functions,
        str_data,
        locals: &[],
        stack: vec![],
        terminated: false,
        assumed_index: false,
        loop_targets: vec![],
        checked_targets: vec![],
        generator: None,
        local_frame: None,
        return_storage: None,
        return_types: &[],
        collection_scratch: None,
        fresh_load: None,
        tags: Default::default(),
        scalar_captures: Default::default(),
        portable_simd: Default::default(),
        pairs: Default::default(),
        slot_copies: Vec::new(),
        empty_slot: None,
        exits: None,
        counters: Default::default(),
        position: Default::default(),
        trap_blocks: HashMap::default(),
        moves: Default::default(),
        joins: Default::default(),
    };
    let a = lower.bcx.ins().iconcat(params[0], params[1]);
    let a = lower.unpack(a, &ty);
    let b = lower.bcx.ins().iconcat(params[2], params[3]);
    let b = lower.unpack(b, &ty);
    let order = lower.user_order(a, b, &ty)?;
    lower.bcx.ins().return_(&[order]);
    lower.seal_trap_blocks();
    lower.seal_joins();
    bcx.finalize(crate::codegen::FRONTEND);
    out.define(id, func, module);
    Ok(())
}

impl Lowerer<'_, '_> {
    /// The order `ty`'s `__cmp__` gives two borrowed values: -1, 0 or 1.
    pub(super) fn user_order(
        &mut self,
        a: cranelift_codegen::ir::Value,
        b: cranelift_codegen::ir::Value,
        ty: &Ty,
    ) -> Result<cranelift_codegen::ir::Value> {
        for value in [a, b] {
            let reference = self.lend(value, ty);
            self.stack
                .push((reference, Ty::Ref(Ty::arc(ty.clone()), false)));
        }
        self.call_hook(ty)
    }

    /// The order of the two references to `ty` on the stack.
    fn call_hook(&mut self, ty: &Ty) -> Result<cranelift_codegen::ir::Value> {
        let hook = ty.compare_hook().ok_or("type has no `__cmp__`")?;
        self.lower_call(&hook)?;
        let (order, output) = self.stack.pop().ok_or("`__cmp__` returned nothing")?;
        let order = self.pack(order, &output);
        let tags = self.high_word(order);
        let tag = self.bcx.ins().band_imm_s(tags, 3);
        Ok(self.bcx.ins().iadd_imm_s(tag, -1))
    }

    /// The order of two values, or of two references, on the stack.
    pub(super) fn compare_operands(&mut self, ty: &Ty) -> Result<cranelift_codegen::ir::Value> {
        if let Ty::Ref(content, _) = ty {
            return self.call_hook(content);
        }
        let (b, _) = self.pop_typed(ty.clone())?;
        let (a, _) = self.pop_typed(ty.clone())?;
        let order = self.user_order(a, b, ty)?;
        self.release(a, ty);
        self.release(b, ty);
        Ok(order)
    }

    /// A shared reference to a borrowed value, good for one call.
    fn lend(
        &mut self,
        value: cranelift_codegen::ir::Value,
        ty: &Ty,
    ) -> cranelift_codegen::ir::Value {
        let slot = self.inline_storage(ty.slot_bytes());
        self.store_slot(slot, value, ty);
        self.bcx.ins().uextend(types::I128, slot)
    }

    /// A comparison operator between two values whose type reaches a `__cmp__`.
    pub(super) fn relate(&mut self, ty: &Ty, relation: Relation) -> Result<()> {
        let (signed, unsigned) = match relation {
            Relation::Eq => (IntCC::Equal, IntCC::Equal),
            Relation::Ne => (IntCC::NotEqual, IntCC::NotEqual),
            Relation::Lt => (IntCC::SignedLessThan, IntCC::UnsignedLessThan),
            Relation::Le => (IntCC::SignedLessThanOrEqual, IntCC::UnsignedLessThanOrEqual),
            Relation::Gt => (IntCC::SignedGreaterThan, IntCC::UnsignedGreaterThan),
            Relation::Ge => (
                IntCC::SignedGreaterThanOrEqual,
                IntCC::UnsignedGreaterThanOrEqual,
            ),
        };
        if ty.compare_hook().is_none() && !matches!(ty, Ty::Ref(..)) {
            return match relation {
                Relation::Eq | Relation::Ne => {
                    self.lower_equality(signed, relation == Relation::Ne)
                }
                _ => self.int_cmp(signed, unsigned),
            };
        }
        let order = self.compare_operands(ty)?;
        let value = self.bcx.ins().icmp_imm_s(signed, order, 0);
        self.stack.push((value, Ty::Bool));
        Ok(())
    }
}
