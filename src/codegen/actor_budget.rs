//! Charge actor work on the final lowered control-flow graph, including
//! specialized loops, inlined helpers and generator resume functions.
use super::*;
use cranelift_codegen::cursor::{Cursor, FuncCursor};

pub(super) fn instrument(
    func: &mut Function,
    symbols: &mut symbols::Symbols,
    runtime: &Runtime,
) -> Result<()> {
    // Every cycle contains an edge to a block already visited in layout
    // order. Extra checks at backward edges in acyclic code are harmless.
    let mut visited = crate::hash::HashSet::default();
    let mut heads = crate::hash::HashSet::default();
    let mut short_loops = crate::hash::HashSet::default();
    for block in func.layout.blocks() {
        visited.insert(block);
        for head in func
            .block_successors(block)
            .filter(|dest| visited.contains(dest))
        {
            heads.insert(head);
            // Rotated counted loops can have a separate latch before optimization.
            // Inspect only simple branches; jump tables can have many targets.
            let tail = func.layout.last_inst(head).expect("block has a terminator");
            use cranelift_codegen::ir::Opcode;
            if !func.layout.is_cold(head)
                && matches!(func.dfg.insts[tail].opcode(), Opcode::Jump | Opcode::Brif)
                && (head == block || func.block_successors(head).any(|dest| dest == block))
            {
                short_loops.insert(head);
            }
        }
    }
    // Entry charging also covers mutual recursion, return_call and indirect calls.
    heads.extend(func.layout.entry_block());
    let blocks: Vec<_> = func
        .layout
        .blocks()
        .filter(|block| heads.contains(block))
        .collect();
    let mut signature = symbols.make_signature();
    signature.call_conv = crate::target::native_call_conv();
    // Native libraries can call back into arbitrary Plenty code while
    // holding locks or borrowed runtime storage. Suppress suspension across
    // that entire dynamic extent. Generator next only borrows its private
    // frame, output and caller-location scope on the retained stack.
    let mut native = Vec::new();
    let mut releases = Vec::new();
    for block in func.layout.blocks() {
        for inst in func.layout.block_insts(block) {
            use cranelift_codegen::ir::{InstructionData, Opcode};
            if !matches!(
                func.dfg.insts[inst].opcode(),
                Opcode::Call | Opcode::CallIndirect
            ) {
                continue;
            }
            let sig = func.dfg.call_signature(inst).expect("call has a signature");
            if func.dfg.signatures[sig].call_conv == CallConv::Tail {
                continue;
            }
            if let InstructionData::Call { func_ref, .. } = func.dfg.insts[inst] {
                if let cranelift_codegen::ir::ExternalName::User(name) =
                    func.dfg.ext_funcs[func_ref].name
                {
                    let name = &func.params.user_named_funcs()[name];
                    if name.namespace == 0 {
                        let id = FuncId::from_u32(name.index);
                        if id == runtime.release {
                            releases.push((inst, sig));
                            continue;
                        }
                        if [
                            // These helpers cannot invoke Plenty, including via
                            // allocation or destruction. Never infer this from
                            // a foreign symbol's spelling or signature.
                            runtime.caller_enter,
                            runtime.caller_leave,
                            runtime.monotonic,
                            runtime.str_eq,
                            runtime.str_match,
                            runtime.text_byte_len,
                            runtime.text_len,
                            runtime.text_is_ascii,
                            runtime.text_starts_with,
                            runtime.text_ends_with,
                            runtime.text_ascii_equal_folded,
                            runtime.bytes_find,
                            runtime.byte_view_mut,
                            runtime.byte_view_rows,
                            runtime.byte_view_rows_mut,
                            runtime.retain,
                            runtime.copy_inline_payload,
                            runtime.bytes_len,
                            runtime.bytes_item,
                            runtime.byte_view,
                            // Only reads the loan and an immortal byte table.
                            runtime.bytes_find_table,
                        ]
                        .contains(&id)
                        {
                            continue;
                        }
                    }
                }
                if symbols.actor_safe_native_call(func, func_ref) {
                    continue;
                }
            }
            native.push(inst);
        }
    }
    for (inst, sig) in releases {
        let id = symbols.declare_function(
            "plenty_actor_release",
            Linkage::Import,
            &func.dfg.signatures[sig],
        )?;
        let callee = symbols.declare_func_in_func(id, func);
        if let cranelift_codegen::ir::InstructionData::Call { func_ref, .. } =
            &mut func.dfg.insts[inst]
        {
            *func_ref = callee;
        }
    }
    if !native.is_empty() {
        let enter =
            symbols.declare_function("plenty_actor_native_enter", Linkage::Import, &signature)?;
        let leave =
            symbols.declare_function("plenty_actor_native_leave", Linkage::Import, &signature)?;
        let enter = symbols.declare_func_in_func(enter, func);
        let leave = symbols.declare_func_in_func(leave, func);
        for inst in native {
            FuncCursor::new(func).at_inst(inst).ins().call(enter, &[]);
            FuncCursor::new(func)
                .after_inst(inst)
                .ins()
                .call(leave, &[]);
        }
    }
    let check = symbols.declare_function("plenty_actor_checkpoint", Linkage::Import, &signature)?;
    let check = symbols.declare_func_in_func(check, func);
    let entry = func
        .layout
        .entry_block()
        .expect("actor function has an entry");
    let mut loops = Vec::new();
    let mut cursor = FuncCursor::new(func);
    for block in blocks {
        if block == entry {
            continue;
        }
        if short_loops.contains(&block) {
            loops.push(block);
        } else {
            cursor.goto_first_insertion_point(block);
            cursor.ins().call(check, &[]);
        }
    }
    cursor.goto_first_insertion_point(entry);
    if loops.is_empty() {
        cursor.ins().call(check, &[]);
    } else {
        signature.returns.push(AbiParam::new(PTR_TY));
        let start = symbols.declare_function(
            "plenty_actor_checkpoint_slot",
            Linkage::Import,
            &signature,
        )?;
        let start = symbols.declare_func_in_func(start, cursor.func);
        let call = cursor.ins().call(start, &[]);
        let slot = cursor.func.dfg.first_result(call);
        for head in loops {
            inline_charge(func, head, slot, check);
        }
    }
    Ok(())
}

fn inline_charge(
    func: &mut Function,
    head: Block,
    slot: cranelift_codegen::ir::Value,
    check: cranelift_codegen::ir::FuncRef,
) {
    use cranelift_codegen::ir::MemFlagsData;
    let body = func.dfg.make_block();
    let compare = func.dfg.make_block();
    let charge = func.dfg.make_block();
    let exhausted = func.dfg.make_block();
    let first = func.layout.first_inst(head).expect("loop has a terminator");
    func.layout.split_block(body, first);
    func.layout.insert_block(compare, body);
    func.layout.insert_block(charge, body);
    func.layout.append_block(exhausted);
    func.layout.set_cold(exhausted);

    let mut cursor = FuncCursor::new(func);
    cursor.goto_bottom(head);
    cursor.ins().brif(slot, compare, &[], body, &[]);
    cursor.goto_bottom(compare);
    let remaining = cursor
        .ins()
        .load(types::I64, MemFlagsData::trusted(), slot, 0);
    let available = cursor
        .ins()
        .icmp_imm_s(IntCC::SignedGreaterThan, remaining, 1);
    cursor.ins().brif(available, charge, &[], exhausted, &[]);
    cursor.goto_bottom(charge);
    let next = cursor.ins().iadd_imm_s(remaining, -1);
    cursor.ins().store(MemFlagsData::trusted(), next, slot, 0);
    cursor.ins().jump(body, &[]);
    cursor.goto_bottom(exhausted);
    cursor.ins().call(check, &[]);
    cursor.ins().jump(body, &[]);
}
