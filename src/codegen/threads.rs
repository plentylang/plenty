//! C entry adapters and pinned parent-frame storage for scoped tasks.
use super::*;
use crate::threading::{Task, ThreadOp};
use cranelift_codegen::ir::{MemFlagsData, StackSlotData, StackSlotKind};

const RETAINED_STACKS: bool = cfg!(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
));

/// Declare each required thread entry once, including the native ABI bridge
/// for blocking workers. Keep a single traversal of ordinary programs.
pub(super) fn declare_adapters(
    ops: &[Op],
    workers: usize,
    module: &mut ObjectModule,
    runtime: &mut Runtime,
) -> Result<Vec<Job>> {
    enum Entry {
        Scoped(Arc<Task>, bool),
        Blocking(String),
    }
    let entries: std::collections::BTreeMap<_, _> =
        crate::threading::find(ops, workers, |op| match op {
            Op::Thread(ThreadOp::Start(task, _, _) | ThreadOp::Run(task)) => {
                Some((task.adapter.clone(), Entry::Scoped(task.clone(), false)))
            }
            Op::Thread(ThreadOp::Dispatch(task, _, retained)) => {
                Some((task.adapter.clone(), Entry::Scoped(task.clone(), *retained)))
            }
            Op::Thread(ThreadOp::BlockingEntry(name, _)) => {
                Some((blocking_symbol(name), Entry::Blocking(name.clone())))
            }
            _ => None,
        })
        .into_iter()
        .collect();
    let mut declared = Vec::new();
    for (name, entry) in entries {
        let sig = match &entry {
            Entry::Scoped(_, retained) => {
                runtime.actor_budgets |= *retained && RETAINED_STACKS;
                signature(module.make_signature())
            }
            Entry::Blocking(_) => blocking_signature(module.make_signature()),
        };
        let id = module.declare_function(&name, Linkage::Local, &sig)?;
        runtime.thread_adapters.insert(name, id);
        declared.push(match entry {
            Entry::Scoped(task, _) => Job::Thread(task, id),
            Entry::Blocking(name) => Job::BlockingEntry(name, id),
        });
    }
    Ok(declared)
}

fn blocking_symbol(name: &str) -> String {
    format!("__plenty_blocking_entry_{name}")
}

fn blocking_signature(mut sig: Signature) -> Signature {
    sig.params
        .extend([AbiParam::new(PTR_TY), AbiParam::new(PTR_TY)]);
    sig
}

pub(super) fn build_blocking_entry(
    name: &str,
    id: FuncId,
    functions: &HashMap<String, UserFn>,
    out: &mut Worker,
) -> Result<()> {
    let mut module = out.symbols();
    let mut func = Function::with_name_signature(
        UserFuncName::user(0, id.as_u32()),
        blocking_signature(module.make_signature()),
    );
    let mut b = FunctionBuilder::new(&mut func, &mut out.builder);
    let entry = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let args = b.block_params(entry).to_vec();
    let callee = module.declare_func_in_func(
        functions.get(name).ok_or("missing blocking entry body")?.id,
        b.func,
    );
    b.ins().call(callee, &args);
    b.ins().return_(&[]);
    b.finalize(crate::codegen::FRONTEND);
    out.define(id, func, module);
    Ok(())
}

fn signature(mut signature: Signature) -> Signature {
    signature.params.push(AbiParam::new(PTR_TY));
    signature.returns.push(AbiParam::new(PTR_TY));
    signature
}

pub(super) fn build_adapter(
    task: &Task,
    id: FuncId,
    functions: &HashMap<String, UserFn>,
    str_data: &StrData,
    runtime: &Runtime,
    out: &mut Worker,
) -> Result<()> {
    {
        let mut module = out.symbols();
        let signature = signature(module.make_signature());
        let mut func = Function::with_name_signature(UserFuncName::user(0, id.as_u32()), signature);
        let mut bcx = FunctionBuilder::new(&mut func, &mut out.builder);
        let entry = bcx.create_block();
        bcx.append_block_params_for_function_params(entry);
        bcx.switch_to_block(entry);
        bcx.seal_block(entry);
        let storage = bcx.block_params(entry)[0];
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
        for (i, ty) in task.inputs.iter().enumerate() {
            let packed = lower.bcx.ins().load(
                types::I128,
                MemFlagsData::trusted(),
                storage,
                task.argument_offset(i) as i32,
            );
            let value = lower.unpack(packed, ty);
            lower.stack.push((value, ty.clone()));
        }
        if let Some(closure) = &task.closure {
            if task.owned_job().is_some() && !closure.once {
                lower.stack.pop();
                let slot = lower
                    .bcx
                    .ins()
                    .iadd_imm_s(storage, task.argument_offset(0) as i64);
                let reference = lower.bcx.ins().uextend(types::I128, slot);
                lower.stack.push((
                    reference,
                    Ty::Ref(Ty::arc(Ty::Closure(closure.clone())), closure.mutable),
                ));
            }
            lower.lower_closure_call(closure)?;
            if task.owned_job().is_some() && !closure.once {
                let environment = lower.bcx.ins().load(
                    PTR_TY,
                    MemFlagsData::trusted(),
                    storage,
                    task.argument_offset(0) as i32,
                );
                lower.release(environment, &Ty::Closure(closure.clone()));
            }
        } else {
            lower.lower_call(&task.worker)?;
        }
        let value = if task.output == Ty::Unit {
            lower.bcx.ins().iconst(types::I64, 0)
        } else {
            lower.stack.pop().ok_or("missing worker result")?.0
        };
        let result_slot = lower.bcx.ins().iadd_imm_s(storage, 16);
        lower.store_slot(result_slot, value, &task.output);
        let zero = lower.bcx.ins().iconst(PTR_TY, 0);
        lower.bcx.ins().return_(&[zero]);
        lower.seal_trap_blocks();
        lower.seal_joins();
        bcx.finalize(crate::codegen::FRONTEND);
        if runtime.actor_budgets {
            super::actor_budget::instrument(&mut func, &mut module, runtime)?;
        }
        out.define(id, func, module);
    }
    Ok(())
}

impl Lowerer<'_, '_> {
    pub(super) fn lower_thread(&mut self, op: &ThreadOp) -> Result<()> {
        match op {
            ThreadOp::Start(task, slot, discard_job) => {
                let split = self
                    .stack
                    .len()
                    .checked_sub(task.inputs.len())
                    .ok_or("thread argument underflow")?;
                let arguments: Vec<_> = self.stack.drain(split..).collect();
                let memory = self.bcx.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    task.bytes() as u32,
                    4,
                ));
                let storage = self.bcx.ins().stack_addr(PTR_TY, memory, 0);
                for (i, (value, ty)) in arguments.iter().enumerate() {
                    let dest = self
                        .bcx
                        .ins()
                        .iadd_imm_s(storage, task.argument_offset(i) as i64);
                    self.store_slot(dest, *value, ty);
                }
                let id = self.runtime.thread_adapters[&task.adapter];
                let callback = self.module.declare_func_in_func(id, self.bcx.func);
                let callback = self.bcx.ins().func_addr(PTR_TY, callback);
                let start = self
                    .module
                    .declare_func_in_func(self.runtime.thread_start, self.bcx.func);
                let call = self.bcx.ins().call(start, &[storage, callback]);
                let status = self.bcx.inst_results(call)[0];
                let failed = self.bcx.ins().icmp_imm_s(IntCC::NotEqual, status, 0);
                let zero = self.bcx.ins().iconst(PTR_TY, 0);
                let token = self.bcx.ins().select(failed, zero, storage);
                self.write_local(*slot, token);
                let fail = self.bcx.create_block();
                let done = self.bcx.create_block();
                self.bcx.append_block_param(done, types::I128);
                let ok = self.bcx.ins().iconst(types::I64, 0);
                let ok = self.bcx.ins().uextend(types::I128, ok);
                self.bcx.ins().brif(failed, fail, &[], done, &[ok.into()]);
                self.bcx.switch_to_block(fail);
                self.bcx.seal_block(fail);
                let result = task.start_result(*discard_job);
                let Ty::Enum(result_enum) = &result else {
                    unreachable!()
                };
                // Every nonzero status is `Unavailable`: EAGAIN is the usual
                // one, but a seccomp filter can make clone fail with another
                // code such as EPERM. An owned start returns its job unless
                // the caller immediately discards it. Borrowed starts also
                // drop moved arguments, since a loan cannot leave in an error.
                if let Some(job) = task.owned_job().filter(|_| !*discard_job) {
                    // The source environment is inert after the move into task
                    // storage. On failure it becomes the residual owner; on
                    // success only the worker owns its relocated copy.
                    self.stack.push((arguments[0].0, job.clone()));
                } else {
                    for (value, ty) in arguments.iter().rev() {
                        self.release(*value, ty);
                    }
                    let unit = self.bcx.ins().iconst(types::I64, 0);
                    self.stack.push((unit, Ty::Unit));
                }
                self.stack.push((status, Ty::I32));
                let Ty::Enum(error) = result_enum.get().variants[1].fields[0].clone() else {
                    unreachable!()
                };
                self.lower_enum(&crate::sum::EnumOp::New(error, 0))?;
                self.lower_enum(&crate::sum::EnumOp::New(result_enum.clone(), 1))?;
                let error = self.stack.pop().ok_or("missing spawn error")?.0;
                self.bcx.ins().jump(done, &[error.into()]);
                self.bcx.switch_to_block(done);
                self.bcx.seal_block(done);
                let result = self.bcx.block_params(done)[0];
                self.stack.push((result, task.start_result(*discard_job)));
            }
            ThreadOp::Join(task) => {
                let (storage, _) = self.pop_typed(Ty::Task(task.clone()))?;
                let value = self.thread_result(storage, task);
                if task.output != Ty::Unit {
                    let value = self.snapshot_inline(value, &task.output);
                    self.stack.push((value, task.output.clone()));
                }
            }
            ThreadOp::Finish(task, slot) => {
                let storage = self.read_local(*slot);
                let live = self.bcx.ins().icmp_imm_s(IntCC::NotEqual, storage, 0);
                let join = self.bcx.create_block();
                let done = self.bcx.create_block();
                self.bcx.ins().brif(live, join, &[], done, &[]);
                self.bcx.switch_to_block(join);
                self.bcx.seal_block(join);
                let value = self.thread_result(storage, task);
                self.release(value, &task.output);
                self.bcx.ins().jump(done, &[]);
                self.bcx.switch_to_block(done);
                self.bcx.seal_block(done);
                let zero = self.bcx.ins().iconst(PTR_TY, 0);
                self.write_local(*slot, zero);
            }
            ThreadOp::Run(task) => self.lower_run_in(task, None)?,
            ThreadOp::Dispatch(task, bindings, retained) => {
                self.lower_run_in(task, Some((&bindings.worker, &bindings.stage, *retained)))?
            }
            ThreadOp::Handoff => {
                let (selector, _) = self.pop_typed(Ty::I64)?;
                let (wake, _) = self.pop_typed(Ty::I64)?;
                let (worker, _) = self.pop_typed(Ty::I64)?;
                let (key, _) = self.pop_typed(Ty::I64)?;
                let status =
                    self.actor_native("plenty_actor_handoff", &[key, worker, wake, selector])?;
                self.stack.push((status, Ty::I64));
            }
            ThreadOp::Resident(ty, mutable) => {
                let (heap, _) = self.pop_typed(Ty::I64)?;
                let size = self.bcx.ins().iconst(PTR_TY, ty.slot_bytes() as i64);
                let tag = self.stage_tag(ty);
                let pointer = self.actor_native("plenty_actor_resident", &[heap, size, tag])?;
                let reference = self.bcx.ins().uextend(types::I128, pointer);
                self.stack
                    .push((reference, Ty::Ref(Ty::arc(ty.clone()), *mutable)));
            }
            ThreadOp::Admit => {
                let (resident, _) = self.pop_typed(Ty::I64)?;
                let (key, _) = self.pop_typed(Ty::I64)?;
                let (selector, _) = self.pop_typed(Ty::I64)?;
                let (budget, _) = self.pop_typed(Ty::I64)?;
                let (size, _) = self.pop_typed(Ty::I64)?;
                let (limit, _) = self.pop_typed(Ty::I64)?;
                let heap = self.actor_native(
                    "plenty_actor_admit_with_selector",
                    &[limit, size, budget, selector, key, resident],
                )?;
                self.stack.push((heap, Ty::I64));
            }
            ThreadOp::StageAccess(state, _) => {
                let input = crate::threading::stage_witness(state);
                self.pop_typed(input)?;
                let tag = self.stage_tag(state);
                let pointer = self.actor_native("plenty_actor_access", &[tag])?;
                let reference = self.bcx.ins().uextend(types::I128, pointer);
                self.stack
                    .push((reference, Ty::Ref(Ty::arc(state.clone()), true)));
            }
            ThreadOp::EndStageAccess => {
                let op = self.bcx.ins().iconst(PTR_TY, 11); // END_ACCESS
                let zero = self.bcx.ins().iconst(PTR_TY, 0);
                self.actor_native("plenty_actor_heap", &[op, zero])?;
            }
            ThreadOp::Forget(ty) => {
                self.pop_typed(ty.clone())?;
            }
            ThreadOp::OwnText(ty) => {
                let (reference, _) = self.pop_typed(Ty::Ref(Ty::arc(ty.clone()), true))?;
                let pointer = self.bcx.ins().ireduce(PTR_TY, reference);
                let tag = self.stage_tag(ty);
                let owned = self.actor_native("plenty_actor_own_text", &[pointer, tag])?;
                let owned = self.bcx.ins().icmp_imm_s(IntCC::NotEqual, owned, 0);
                self.stack.push((owned, Ty::Bool));
            }
            ThreadOp::BlockingDecode(e) => {
                let (tag, _) = self.pop_typed(Ty::U64)?;
                let invalid = self.bcx.ins().icmp_imm_s(
                    IntCC::UnsignedGreaterThanOrEqual,
                    tag,
                    e.get().variants.len() as i64,
                );
                self.trap_if(invalid, TrapKind::CastRange)?;
                let zero = self.bcx.ins().iconst(types::I64, 0);
                let value = self.bcx.ins().iconcat(zero, tag);
                self.stack.push((value, Ty::Enum(e.clone())));
            }
            ThreadOp::BlockingFormat(ty) => {
                // Nominal type metadata is shared by all uses of the same E.
                let address = self.stage_tag(ty);
                self.stack.push((address, Ty::U64));
            }
            ThreadOp::BlockingToken => {
                let (frame, _) = self.pop_typed(Ty::U64)?;
                let token = self.actor_native("plenty_blocking_token_owned", &[frame])?;
                self.stack.push((token, Ty::CancellationToken));
            }
            ThreadOp::BlockingEntry(name, _) => {
                let id = self.runtime.thread_adapters[&blocking_symbol(name)];
                let reference = self.module.declare_func_in_func(id, self.bcx.func);
                let word = self.bcx.ins().func_addr(PTR_TY, reference);
                self.stack.push((word, Ty::U64));
            }
            ThreadOp::BlockingCode(sig, _) => {
                let (word, _) = self.pop_typed(Ty::Callable(sig.clone()))?;
                self.stack.push((word, Ty::U64));
            }
            ThreadOp::Rows(..)
            | ThreadOp::AllocatorProvider(_)
            | ThreadOp::ParallelActor(_)
            | ThreadOp::AllocatorUse => {}
        }
        Ok(())
    }

    fn stage_tag(&mut self, state: &Ty) -> cranelift_codegen::ir::Value {
        let data = self.module.metadata(state);
        let tag = self.module.declare_data_in_func(data, self.bcx.func);
        self.bcx.ins().symbol_value(PTR_TY, tag)
    }

    fn actor_native(
        &mut self,
        name: &str,
        args: &[cranelift_codegen::ir::Value],
    ) -> Result<cranelift_codegen::ir::Value> {
        let mut sig = self.module.make_signature();
        sig.call_conv = crate::target::native_call_conv();
        sig.params
            .extend(args.iter().map(|_| AbiParam::new(PTR_TY)));
        sig.returns.push(AbiParam::new(PTR_TY));
        let id = self.module.declare_function(name, Linkage::Import, &sig)?;
        let callee = self.module.declare_func_in_func(id, self.bcx.func);
        let call = self.bcx.ins().call(callee, args);
        Ok(self.bcx.inst_results(call)[0])
    }

    /// std's `__actor_run`: calls the worker through its adapter under
    /// `plenty_actor_run`, with the actor heap current. On a trap the runtime
    /// returns nonzero and the result slot was never written, so only the
    /// success path reads it.
    fn lower_run_in(&mut self, task: &Task, scope: Option<(&Ty, &Ty, bool)>) -> Result<()> {
        let split = self
            .stack
            .len()
            .checked_sub(task.inputs.len())
            .ok_or("__actor_run argument underflow")?;
        let arguments: Vec<_> = self.stack.drain(split..).collect();
        let binding = if let Some((local, stage, _)) = scope {
            let mut pop_binding = |ty: &Ty| -> Result<_> {
                let Ty::Ref(inner, true) = ty else {
                    return Err("invalid actor operation binding".into());
                };
                let (reference, _) = self.pop_typed(ty.clone())?;
                Ok((
                    self.bcx.ins().ireduce(PTR_TY, reference),
                    self.stage_tag(inner),
                ))
            };
            let stage = pop_binding(stage)?;
            Some((pop_binding(local)?, stage))
        } else {
            None
        };
        let (heap, _) = self.pop_typed(Ty::I64)?;
        let retained = scope.is_some_and(|(_, _, retained)| retained) && RETAINED_STACKS;
        let storage;
        let ready = self.bcx.create_block();
        if retained {
            let bytes = self.bcx.ins().iconst(PTR_TY, task.bytes() as i64);
            storage = self.actor_native("plenty_actor_frame", &[heap, bytes])?;
            let parked = self.actor_native("plenty_actor_parked", &[heap])?;
            let initialize = self.bcx.create_block();
            let resume = self.bcx.create_block();
            self.bcx.ins().brif(parked, resume, &[], initialize, &[]);
            self.bcx.switch_to_block(resume);
            self.bcx.seal_block(resume);
            for (value, ty) in arguments.iter().rev() {
                self.release(*value, ty);
            }
            self.bcx.ins().jump(ready, &[]);
            self.bcx.switch_to_block(initialize);
            self.bcx.seal_block(initialize);
        } else {
            let memory = self.bcx.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                task.bytes() as u32,
                4,
            ));
            storage = self.bcx.ins().stack_addr(PTR_TY, memory, 0);
        }
        for (i, (value, ty)) in arguments.iter().enumerate() {
            let dest = self
                .bcx
                .ins()
                .iadd_imm_s(storage, task.argument_offset(i) as i64);
            self.store_slot(dest, *value, ty);
        }
        self.bcx.ins().jump(ready, &[]);
        self.bcx.switch_to_block(ready);
        self.bcx.seal_block(ready);
        let id = self.runtime.thread_adapters[&task.adapter];
        let callback = self.module.declare_func_in_func(id, self.bcx.func);
        let callback = self.bcx.ins().func_addr(PTR_TY, callback);
        let status = match binding {
            Some(((address, tag), (other, other_tag))) => {
                let name = if retained {
                    "plenty_actor_turn_with_operations"
                } else {
                    "plenty_actor_bound_with_operations"
                };
                self.actor_native(
                    name,
                    &[heap, storage, callback, address, tag, other, other_tag],
                )?
            }
            None => self.actor_native("plenty_actor_run", &[heap, storage, callback])?,
        };
        let ok = self.bcx.create_block();
        let trapped = self.bcx.create_block();
        let done = self.bcx.create_block();
        self.bcx.append_block_param(done, types::I128);
        self.bcx.ins().brif(status, trapped, &[], ok, &[]);
        let result = task.run_result();
        let Ty::Enum(result_enum) = &result else {
            unreachable!()
        };

        self.bcx.switch_to_block(ok);
        self.bcx.seal_block(ok);
        if task.output == Ty::Unit {
            let unit = self.bcx.ins().iconst(types::I64, 0);
            self.stack.push((unit, Ty::Unit));
        } else {
            let packed = self
                .bcx
                .ins()
                .load(types::I128, MemFlagsData::trusted(), storage, 16);
            let value = self.unpack(packed, &task.output);
            let value = self.snapshot_inline(value, &task.output);
            self.stack.push((value, task.output.clone()));
        }
        self.lower_enum(&crate::sum::EnumOp::New(result_enum.clone(), 0))?;
        let (value, _) = self.stack.pop().ok_or("missing __actor_run result")?;
        self.bcx.ins().jump(done, &[value.into()]);

        self.bcx.switch_to_block(trapped);
        self.bcx.seal_block(trapped);
        let Ty::Enum(error) = result_enum.get().variants[1].fields[0].clone() else {
            unreachable!()
        };
        self.lower_enum(&crate::sum::EnumOp::New(error, 0))?;
        self.lower_enum(&crate::sum::EnumOp::New(result_enum.clone(), 1))?;
        let (value, _) = self.stack.pop().ok_or("missing __actor_run error")?;
        self.bcx.ins().jump(done, &[value.into()]);

        self.bcx.switch_to_block(done);
        self.bcx.seal_block(done);
        let value = self.bcx.block_params(done)[0];
        self.stack.push((value, result));
        Ok(())
    }

    fn thread_result(
        &mut self,
        storage: cranelift_codegen::ir::Value,
        task: &Task,
    ) -> cranelift_codegen::ir::Value {
        let join = self
            .module
            .declare_func_in_func(self.runtime.thread_join, self.bcx.func);
        self.bcx.ins().call(join, &[storage]);
        let packed = self
            .bcx
            .ins()
            .load(types::I128, MemFlagsData::trusted(), storage, 16);
        self.unpack(packed, &task.output)
    }
}
