//! Call-site attribution for `plenty profile`. Separate runtime and uncached
//! code keep the default executable free of probes.
use super::*;
use cranelift_codegen::cursor::{Cursor, FuncCursor};
use cranelift_codegen::ir::{GlobalValue, Opcode};

pub(super) fn declare_swap(module: &mut ObjectModule) -> Result<FuncId> {
    let mut signature = module.make_signature();
    signature.call_conv = crate::target::native_call_conv();
    signature.params.push(AbiParam::new(PTR_TY));
    signature.returns.push(AbiParam::new(PTR_TY));
    Ok(module.declare_function("plenty_profile_swap", Linkage::Import, &signature)?)
}

pub(super) fn instrument(
    func: &mut Function,
    symbols: &mut symbols::Symbols,
    swap: FuncId,
    table: GlobalValue,
) {
    // Calls inside a Plenty helper set their own sites. Tail transfers need
    // no restore and inherit the enclosing site's dynamic extent.
    let calls: Vec<_> = func
        .layout
        .blocks()
        .flat_map(|block| func.layout.block_insts(block))
        .filter(|&inst| {
            matches!(
                func.dfg.insts[inst].opcode(),
                Opcode::Call | Opcode::CallIndirect
            )
        })
        .filter_map(|inst| {
            let at = func.srcloc(inst);
            (!at.is_default()).then_some((inst, i64::from(at.bits())))
        })
        .collect();
    let swap = symbols.declare_func_in_func(swap, func);
    let mut cursor = FuncCursor::new(func);
    for (call, offset) in calls {
        cursor.goto_inst(call);
        let base = cursor.ins().symbol_value(PTR_TY, table);
        let site = cursor.ins().iadd_imm_s(base, offset);
        let enter = cursor.ins().call(swap, &[site]);
        let old = cursor.func.dfg.first_result(enter);
        cursor.goto_after_inst(call);
        cursor.ins().call(swap, &[old]);
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn compile_for_profile(path: &Path, output: &Path, test_hooks: bool) -> Result<()> {
    crate::validate_target(None)?;
    let options = crate::CompileOptions {
        cache: crate::cache::CacheMode::Off,
        ..Default::default()
    };
    let mut build = Build::new(&options, test_hooks).for_executable();
    build.application_profile = true;
    let workspace = tempfile::tempdir()?;
    let object = workspace.path().join("program.o");
    program_object(&Sources::file(path, None)?, &object, build)?;
    let archive = workspace.path().join("libplenty_runtime.a");
    std::fs::write(
        &archive,
        include_bytes!(concat!(env!("OUT_DIR"), "/profile/libplenty_runtime.a")),
    )?;
    let mut inputs = Vec::new();
    if test_hooks {
        let hooks = workspace.path().join("plenty_test_hooks.o");
        std::fs::write(&hooks, TEST_HOOKS)?;
        inputs.extend([hooks.into_os_string(), TEST_HOOK_WRAPS.into()]);
    }
    crate::toolchain::link(
        &object,
        crate::toolchain::RuntimeInput::Existing(&archive),
        include_str!(concat!(env!("OUT_DIR"), "/profile/runtime-link-args.txt")),
        output,
        &options,
        &inputs,
        &[],
    )
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn compile_for_profile(_: &Path, _: &Path, _: bool) -> Result<()> {
    Err("plenty profile requires a Linux host".into())
}
