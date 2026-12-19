//! Private scalar C adapters for certified allocator providers.
use super::*;
use crate::threading::{AllocatorProvider, ThreadOp};

pub(super) fn name(provider: &AllocatorProvider, allocate: bool) -> String {
    format!(
        "__plenty_provider_{}",
        if allocate {
            &provider.allocate
        } else {
            &provider.release
        }
    )
}
pub(super) fn native_arguments(allocate: bool) -> usize {
    if allocate { 4 } else { 2 }
}

fn signature(mut sig: Signature, allocate: bool) -> Signature {
    sig.params.extend(std::iter::repeat_n(
        AbiParam::new(PTR_TY),
        native_arguments(allocate),
    ));
    if allocate {
        sig.returns.push(AbiParam::new(types::I64));
    }
    sig
}
use crate::selected_lists::SelectedLists;

/// Search all emitted functions: selected owners can reach other callees long
/// after their factory returns. Only needed when a compiled provider exists.
pub(super) fn selected_owners(ops: &[Op], lists: &SelectedLists) -> ProviderEffects {
    use crate::collection_opcodes::{allocator_bytes_slice, allocator_clist};
    let mut effects = ProviderEffects::default();
    crate::threading::walk(ops, &mut |op| {
        #[cfg(feature = "scoped-alloc-spike")]
        if matches!(op, Op::Box(crate::boxed::BoxOp::Selected(_))) {
            effects.boxes = true;
        }
        if let Op::Collection(c) = op
            && let Some(payload) = lists.destination(c).and_then(|d| d.selected_payload())
        {
            match payload {
                crate::list_destination::Payload::Text => effects.text = true,
                crate::list_destination::Payload::Bytes => effects.bytes = true,
            }
        }
        if let Some(opcode) = crate::foreign::allocator_opcode(op) {
            #[cfg(feature = "scoped-alloc-spike")]
            if crate::collection_opcodes::allocator_sqlite_handle(opcode) {
                effects.sqlite = true;
            }
            effects.bytes |= allocator_bytes_slice(opcode);
            effects.clists |= allocator_clist(opcode);
            effects.text |= crate::foreign::may_select_text(opcode);
        }
    });
    effects
}

pub(super) fn declare_adapters(
    ops: &[Op],
    workers: usize,
    module: &mut ObjectModule,
) -> Result<Vec<(Arc<AllocatorProvider>, bool, FuncId)>> {
    let providers: std::collections::BTreeMap<_, _> =
        crate::threading::find(ops, workers, |op| match op {
            Op::Thread(ThreadOp::AllocatorProvider(p)) => Some((p.allocate.clone(), p.clone())),
            _ => None,
        })
        .into_iter()
        .collect();
    let mut adapters = Vec::new();
    for provider in providers.into_values() {
        for allocate in [true, false] {
            let id = module.declare_function(
                &name(&provider, allocate),
                Linkage::Local,
                &signature(module.make_signature(), allocate),
            )?;
            adapters.push((provider.clone(), allocate, id));
        }
    }
    Ok(adapters)
}
pub(super) fn build_adapter(
    provider: &AllocatorProvider,
    allocate: bool,
    id: FuncId,
    functions: &HashMap<String, UserFn>,
    str_data: &StrData,
    runtime: &Runtime,
    out: &mut Worker,
) -> Result<()> {
    let mut module = out.symbols();
    let sig = signature(module.make_signature(), allocate);
    let mut func = Function::with_name_signature(UserFuncName::user(0, id.as_u32()), sig);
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

    let slot = lower
        .bcx
        .ins()
        .iadd_imm_s(params[0], enums::box_content_offset(&provider.state));
    let reference = lower.bcx.ins().uextend(types::I128, slot);
    lower
        .stack
        .push((reference, Ty::Ref(Arc::new(provider.state.clone()), true)));
    let storage = Ty::Array(Arc::new(Ty::U64), 3);
    if allocate {
        lower.stack.push((params[1], Ty::I64));
        lower.stack.push((params[2], Ty::I64));
        lower.lower_call(&provider.allocate)?;
        let (result, ty) = lower
            .stack
            .pop()
            .ok_or("missing provider allocation result")?;
        let Ty::Enum(tuple) = ty else {
            unreachable!("private provider tuple")
        };
        lower.stack.push((result, Ty::Enum(tuple.clone())));
        lower.lower_split(&tuple, 0)?;
        let (words, _) = lower.stack.pop().ok_or("missing provider block words")?;
        let (status, _) = lower.stack.pop().ok_or("missing provider status")?;
        let words = lower.raw_word(words);
        lower.copy_bytes(params[3], words, storage.inline_bytes() as u64);
        lower.bcx.ins().return_(&[status]);
    } else {
        // One native Block becomes one owned ByteBlock in the private wrapper.
        let words = lower.bcx.ins().uextend(types::I128, params[1]);
        let words = lower.snapshot_inline(words, &storage);
        lower.stack.push((words, storage));
        lower.lower_call(&provider.release)?;
        lower.bcx.ins().return_(&[]);
    }
    lower.seal_trap_blocks();
    lower.seal_joins();
    bcx.finalize(crate::codegen::FRONTEND);
    out.define(id, func, module);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection_opcodes::*;

    #[test]
    fn absence_of_list_backing_requires_a_closed_program() {
        use crate::collection::{CollectionOp, ReservedRow};
        let list = Ty::List(Arc::new(Ty::I64));
        let reads = [ReservedRow::Text, ReservedRow::Bytes]
            .map(|r| Op::Collection(CollectionOp::ReservedRow(list.clone(), r)));
        for closed in [false, true] {
            let lists = SelectedLists::analyze(&reads, closed);
            let effects = selected_owners(&reads, &lists);
            assert_eq!(
                (lists.contains(&list), effects.text, effects.bytes),
                (!closed, !closed, !closed)
            );
        }
    }

    #[test]
    #[cfg(feature = "scoped-alloc-spike")]
    fn checked_slices_select_only_the_storage_they_build() {
        use crate::bytes::BytesOp;
        use crate::collection::{CollectionOp, Selected};
        let inner = Ty::List(Ty::I64.into());
        let outer = Ty::List(inner.clone().into());
        let check = |original: CollectionOp, opcode| {
            let (actual, descriptor) =
                Selected::for_result(&original, &original.signature().1).unwrap();
            assert_eq!(actual, opcode);
            let ops = [Op::Collection(CollectionOp::Selected(Arc::new(Selected {
                original,
                opcode,
                descriptor,
            })))];
            let lists = SelectedLists::analyze(&ops, true);
            let effects = selected_owners(&ops, &lists);
            (
                lists.contains(&outer),
                lists.contains(&inner),
                effects.text,
                effects.bytes,
            )
        };
        use CollectionOp::*;
        let moved = check(ListTrySlice(outer.clone()), ALLOCATOR_LIST_RANGE);
        let copied = check(ListSlice(outer.clone()), ALLOCATOR_LIST_SLICE);
        assert_eq!(moved, (true, false, false, false));
        assert_eq!(copied, (true, true, false, false));
        let text = (false, false, true, false);
        assert_eq!(check(TextSlice, ALLOCATOR_STRING_SLICE), text);
        assert_eq!(check(TextTryConcat, ALLOCATOR_STRING_PAIR), text);
        assert_eq!(
            check(Bytes(BytesOp::ToText), ALLOCATOR_BYTE_VIEW_TEXT),
            text
        );
        let bytes = check(Bytes(BytesOp::SliceLiteral), ALLOCATOR_BUFFER_SLICE);
        assert_eq!(bytes, (false, false, false, true));
    }

    #[test]
    fn selected_text_factory_results_distinguish_text_from_outer_list_backing() {
        use crate::foreign::{Declaration, Intrinsic, Target};
        let strings = Ty::List(Ty::Str.into());
        let numbers = Ty::List(Ty::I64.into());
        for (opcode, text, text_list, other_list) in [
            (ALLOCATOR_TEXT_JOIN, true, false, false),
            (ALLOCATOR_TEXT_SPLIT, true, true, false),
            (ALLOCATOR_TEXT_SPLIT_WHITESPACE, true, true, false),
            (ALLOCATOR_TEXT_SPLITLINES, true, true, false),
            // An unknown factory or a missing copy/construction descriptor
            // cannot prove that any list type has ordinary backing.
            (i64::MAX, false, true, true),
            (ALLOCATOR_LIST, false, true, true),
            (ALLOCATOR_COPY, false, true, true),
            #[cfg(feature = "scoped-alloc-spike")]
            (ALLOCATOR_PROMOTE, true, true, true),
            (ALLOCATOR_LIST_SLICE, false, true, true),
            (ALLOCATOR_INTO_VALUES, false, true, true),
        ] {
            let ops = [Op::ForeignCall {
                declaration: Declaration {
                    target: Target::Intrinsic(Arc::new(Intrinsic::Allocator {
                        opcode,
                        descriptor: None,
                    })),
                    arguments: vec![],
                    may_block: false,
                    thread_safe: true,
                    host_callback: false,
                },
                sig: Arc::new(FnSig {
                    inputs: vec![],
                    outputs: vec![],
                }),
            }];
            let lists = SelectedLists::analyze(&ops, true);
            let effects = selected_owners(&ops, &lists);
            assert_eq!(
                (
                    effects.text,
                    lists.contains(&strings),
                    lists.contains(&numbers)
                ),
                (text, text_list, other_list),
                "opcode {opcode}"
            );
        }
    }
}
