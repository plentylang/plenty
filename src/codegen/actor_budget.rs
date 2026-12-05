//! Charge actor work on the final lowered control-flow graph, including
//! specialized loops, inlined helpers and generator resume functions.
use super::*;
use cranelift_codegen::cursor::{Cursor, FuncCursor};

pub(super) fn instrument(func: &mut Function, symbols: &mut symbols::Symbols) -> Result<()> {
    // Every cycle contains an edge to a block already visited in layout
    // order. Extra checks at backward edges in acyclic code are harmless.
    let mut visited = crate::hash::HashSet::default();
    let mut heads = crate::hash::HashSet::default();
    for block in func.layout.blocks() {
        visited.insert(block);
        heads.extend(
            func.block_successors(block)
                .filter(|dest| visited.contains(dest)),
        );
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
            if let InstructionData::Call { func_ref, .. } = func.dfg.insts[inst]
                && symbols.actor_safe_native_call(func, func_ref)
            {
                continue;
            }
            native.push(inst);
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
    let mut cursor = FuncCursor::new(func);
    for block in blocks {
        cursor.goto_first_insertion_point(block);
        cursor.ins().call(check, &[]);
    }
    Ok(())
}
