//! Experimental native backend. Share Plenty's lowering to unlegalized CLIF,
//! then give LLVM the whole program for optimization and instruction selection.
use super::{Build, Heap, Result, Sources, link_object, object_module};
use cranelift_codegen::ir::{self, Function, InstructionData as D, Opcode as O, Value};
use cranelift_module::{DataId, FuncId, Linkage, Module as _, ModuleRelocTarget};
use cranelift_object::{
    ObjectModule,
    object::{SymbolScope, write::SymbolSection},
};
use std::{collections::BTreeSet, fmt::Write, path::Path, process::Command};

/// Compile a single file through the experimental LLVM backend, without caches.
pub fn compile_file_with_llvm(
    path: &Path,
    output: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
) -> Result<()> {
    crate::validate_target(options.target.as_deref())?;
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("--llvm requires Linux x86-64".into());
    }
    if options.cpu != crate::CpuLevel::Baseline
        || options.test_hooks
        || options.executable_exports.is_some()
        || options.fuzz.is_some()
        || options.distribution
    {
        return Err("--llvm requires baseline CPU and excludes test hooks, exports, fuzzing and distribution builds".into());
    }
    let _timer = options.time_phase("build total");
    let mut heap = Heap::default();
    let program = Sources::file(path, root)?.compile(&mut heap)?;
    program.check()?;
    let build = Build {
        llvm: true,
        optimize: options.optimize,
        ..Build::default()
    }
    .for_executable();
    let mut out = object_module(
        program.ops,
        &heap,
        Some(program.returns_status),
        &[],
        None,
        crate::parallel::workers(),
        build,
    )?;
    let llvm = out.llvm.take().unwrap();
    let mut product = out.finish()?;
    // ObjectModule requires definitions for local functions. Replace their
    // empty reservations with references to the LLVM translation unit so
    // data relocations (including function pointers) keep their identity.
    for (id, name) in llvm.functions {
        let symbol = product.object.symbol_mut(product.function_symbol(id));
        symbol.name = name.into_bytes();
        symbol.section = SymbolSection::Undefined;
        symbol.scope = SymbolScope::Linkage;
    }
    let mut source = llvm.body;
    for declaration in llvm.declarations {
        writeln!(source, "{declaration}")?;
    }
    for id in llvm.data {
        let symbol = product.object.symbol_mut(product.data_symbol(id));
        if symbol.section == SymbolSection::Undefined {
            return Err("LLVM backend does not support imported data".into());
        }
        let name = format!("__plenty_llvm_data_{}", id.as_u32());
        writeln!(source, "@{name} = external hidden global i8")?;
        symbol.name = name.into_bytes();
        symbol.scope = SymbolScope::Linkage;
    }
    let workspace = tempfile::tempdir()?;
    let data = workspace.path().join("data.o");
    let ir = workspace.path().join("program.ll");
    let object = workspace.path().join("program.o");
    std::fs::write(&ir, source)?;
    std::fs::write(&data, product.emit()?)?;
    // Keep engine reachability analysis and runtime link ordering identical
    // to other builds by presenting the linker with one relocatable object.
    let result = Command::new("clang")
        .args([
            "-nostdlib",
            "-r",
            "-fPIC",
            "-ffunction-sections",
            "-Wno-override-module",
            if options.optimize { "-O2" } else { "-O0" },
        ])
        .arg(ir)
        .arg(data)
        .arg("-o")
        .arg(&object)
        .output()
        .map_err(|e| format!("LLVM backend requires clang on PATH: {e}"))?;
    if !result.status.success() {
        return Err(format!(
            "LLVM compilation failed: {}",
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    link_object(&workspace, &object, output, options, false)
}

#[derive(Default)]
pub(super) struct Module {
    body: String,
    declarations: BTreeSet<String>,
    functions: Vec<(FuncId, String)>,
    data: BTreeSet<DataId>,
}

fn ty(t: ir::Type) -> Result<&'static str> {
    use ir::types::*;
    Ok(match t {
        I8 => "i8",
        I16 => "i16",
        I32 => "i32",
        I64 => "i64",
        I128 => "i128",
        I64X2 => "<2 x i64>",
        F32 => "float",
        F64 => "double",
        _ => return Err(format!("unsupported type {t}").into()),
    })
}
fn returns(sig: &ir::Signature) -> Result<&'static str> {
    match sig.returns.as_slice() {
        [] => Ok("void"),
        [r] => ty(r.value_type),
        // The SysV runtime returns a two-word pair in RAX and RDX.
        [a, b] if a.value_type == ir::types::I64 && b.value_type == ir::types::I64 => {
            Ok("{ i64, i64 }")
        }
        _ => Err("unsupported multiple return values".into()),
    }
}
fn name(module: &ObjectModule, id: FuncId) -> String {
    let decl = module.declarations().get_function_decl(id);
    if decl.linkage == Linkage::Local {
        format!("__plenty_llvm_fn_{}", id.as_u32())
    } else {
        decl.linkage_name(id).into_owned()
    }
}

struct Lower<'a> {
    f: &'a Function,
    module: &'a ObjectModule,
    targets: &'a [ModuleRelocTarget],
    addends: &'a [i64],
    declarations: &'a mut BTreeSet<String>,
    data: &'a mut BTreeSet<DataId>,
}

impl Module {
    pub(super) fn define(
        &mut self,
        module: &mut ObjectModule,
        id: FuncId,
        f: &Function,
        targets: &[ModuleRelocTarget],
        addends: &[i64],
    ) -> Result<()> {
        let name = name(module, id);
        Lower {
            f,
            module,
            targets,
            addends,
            declarations: &mut self.declarations,
            data: &mut self.data,
        }
        .function(&mut self.body, &name)
        .map_err(|e| {
            format!(
                "LLVM backend compiling {}: {e}",
                module.declarations().get_function_decl(id).linkage_name(id)
            )
        })?;
        module.define_function_bytes(id, 1, &[], &[])?;
        self.functions.push((id, name));
        Ok(())
    }
}

impl Lower<'_> {
    fn symbol(&self, external: &ir::ExternalName) -> Result<(u32, u32, i64)> {
        let ir::ExternalName::User(key) = external else {
            return Err(format!("unsupported symbol {external:?}").into());
        };
        let n = &self.f.params.user_named_funcs()[*key];
        if n.namespace < 2 {
            return Ok((n.namespace, n.index, 0));
        }
        let i = n.index as usize;
        let Some(ModuleRelocTarget::User { namespace, index }) = self.targets.get(i) else {
            return Err("unsupported symbol request".into());
        };
        Ok((*namespace, *index, self.addends[i]))
    }
    fn typed(&self, v: Value) -> Result<String> {
        Ok(format!(
            "{} %{}",
            ty(self.f.dfg.value_type(v))?,
            self.f.dfg.resolve_aliases(v)
        ))
    }
    fn function(&mut self, s: &mut String, name: &str) -> Result<()> {
        let f = self.f;
        let entry = f.layout.entry_block().ok_or("missing entry")?;
        let params = f
            .dfg
            .block_params(entry)
            .iter()
            .map(|&v| self.typed(v))
            .collect::<Result<Vec<_>>>()?
            .join(", ");
        writeln!(
            s,
            "define hidden {} @\"{name}\"({params}) {{",
            returns(&f.signature)?
        )?;
        // A separate label per edge also handles a brif passing different
        // arguments to the same successor on its two arms.
        // Frontend simplification may leave unreachable blocks with no
        // incoming values. LLVM requires at least one operand per phi.
        let cfg = cranelift_codegen::flowgraph::ControlFlowGraph::with_function(f);
        let dom = cranelift_codegen::dominator_tree::DominatorTree::with_function(f, &cfg);
        let mut incoming = crate::hash::HashMap::<Value, Vec<String>>::default();
        for b in f.layout.blocks().filter(|&b| dom.is_reachable(b)) {
            let inst = f.layout.last_inst(b).ok_or("empty block")?;
            for (i, edge) in f.dfg.insts[inst]
                .branch_destination(&f.dfg.jump_tables, &f.dfg.exception_tables)
                .iter()
                .enumerate()
            {
                let dest = edge.block(&f.dfg.value_lists);
                for (&param, arg) in f
                    .dfg
                    .block_params(dest)
                    .iter()
                    .zip(edge.args(&f.dfg.value_lists))
                {
                    let v = f
                        .dfg
                        .resolve_aliases(arg.as_value().ok_or("exception edge")?);
                    incoming
                        .entry(param)
                        .or_default()
                        .push(format!("[ %{v}, %edge{inst}_{i} ]"));
                }
            }
        }
        for b in f.layout.blocks().filter(|&b| dom.is_reachable(b)) {
            writeln!(s, "{b}:")?;
            if b == entry {
                for (slot, d) in f.sized_stack_slots.iter() {
                    writeln!(
                        s,
                        "%{slot} = alloca i8, i64 {}, align {}",
                        d.size,
                        1u64 << d.align_shift
                    )?;
                }
            } else {
                for &v in f.dfg.block_params(b) {
                    writeln!(
                        s,
                        "%{v} = phi {} {}",
                        ty(f.dfg.value_type(v))?,
                        incoming
                            .get(&v)
                            .ok_or("block parameter without predecessors")?
                            .join(", ")
                    )?;
                }
            }
            for inst in f.layout.block_insts(b) {
                self.instruction(s, inst)?;
            }
        }
        writeln!(s, "}}")?;
        Ok(())
    }
    fn callee(&mut self, reference: ir::FuncRef) -> Result<(String, ir::SigRef)> {
        let external = &self.f.dfg.ext_funcs[reference];
        let sig = &self.f.dfg.signatures[external.signature];
        let (name, import) = match external.name {
            ir::ExternalName::LibCall(ir::LibCall::Memmove) => ("memmove".to_string(), true),
            ir::ExternalName::LibCall(ir::LibCall::Memcpy) => ("memcpy".to_string(), true),
            ir::ExternalName::LibCall(ir::LibCall::Memset) => ("memset".to_string(), true),
            _ => {
                let (0, index, 0) = self.symbol(&external.name)? else {
                    return Err("expected function symbol".into());
                };
                let id = FuncId::from_u32(index);
                (
                    name(self.module, id),
                    self.module.declarations().get_function_decl(id).linkage == Linkage::Import,
                )
            }
        };
        if name.contains(['"', '\\', '\n', '\r']) {
            return Err("unsupported LLVM symbol name".into());
        }
        let symbol = format!("@\"{name}\"");
        if import {
            let types = sig
                .params
                .iter()
                .map(|p| ty(p.value_type))
                .collect::<Result<Vec<_>>>()?
                .join(", ");
            self.declarations
                .insert(format!("declare {} {symbol}({types})", returns(sig)?));
        }
        Ok((symbol, external.signature))
    }

    fn instruction(&mut self, s: &mut String, inst: ir::Inst) -> Result<()> {
        use O::*;
        let f = self.f;
        let d = &f.dfg.insts[inst];
        let op = d.opcode();
        let args = f
            .dfg
            .inst_args(inst)
            .iter()
            .map(|&v| f.dfg.resolve_aliases(v))
            .collect::<Vec<_>>();
        let results = f.dfg.inst_results(inst);
        let r = results.first().map(|v| format!("%{v}")).unwrap_or_default();
        let rt = results
            .first()
            .map(|&v| ty(f.dfg.value_type(v)))
            .transpose()?
            .unwrap_or("void");
        let a = |i: usize| self.typed(args[i]);
        let unsupported = || format!("unsupported instruction {}", f.dfg.display_inst(inst));
        match op {
            Splat if rt == "<2 x i64>" => {
                writeln!(
                    s,
                    "%lane{inst} = insertelement {rt} poison, {}, i32 0\n{r} = shufflevector {rt} %lane{inst}, {rt} poison, <2 x i32> zeroinitializer",
                    a(0)?
                )?;
            }
            F32const | F64const => {
                let bits =
                    super::known::known_float_bits(&f.dfg, results[0]).ok_or_else(unsupported)?;
                writeln!(
                    s,
                    "{r} = bitcast i{} {bits} to {rt}",
                    f.dfg.value_type(results[0]).bits()
                )?;
            }
            Fneg => writeln!(s, "{r} = fneg {}", a(0)?)?,
            Fcmp => {
                use ir::condcodes::FloatCC::*;
                let D::FloatCompare { cond, .. } = d else {
                    return Err(unsupported().into());
                };
                let pred = match cond {
                    Ordered => "ord",
                    Unordered => "uno",
                    Equal => "oeq",
                    NotEqual => "une",
                    OrderedNotEqual => "one",
                    UnorderedOrEqual => "ueq",
                    LessThan => "olt",
                    LessThanOrEqual => "ole",
                    GreaterThan => "ogt",
                    GreaterThanOrEqual => "oge",
                    UnorderedOrLessThan => "ult",
                    UnorderedOrLessThanOrEqual => "ule",
                    UnorderedOrGreaterThan => "ugt",
                    UnorderedOrGreaterThanOrEqual => "uge",
                };
                writeln!(
                    s,
                    "%cmp{inst} = fcmp {pred} {}, %{}\n{r} = zext i1 %cmp{inst} to i8",
                    a(0)?,
                    args[1]
                )?;
            }
            Udiv | Sdiv | Urem | Srem => {
                // LLVM division by zero and signed MIN / -1 are undefined.
                // CLIF traps on these, except MIN % -1 which produces zero.
                let bits = f.dfg.value_type(args[0]).bits();
                let rhs = args[1];
                writeln!(s, "%zero{inst} = icmp eq {rt} %{rhs}, 0")?;
                let mut bad = format!("%zero{inst}");
                let mut divisor = format!("%{rhs}");
                if matches!(op, Sdiv | Srem) {
                    let min = 1u128 << (bits - 1);
                    writeln!(
                        s,
                        "%min{inst} = icmp eq {}, {min}\n%neg{inst} = icmp eq {rt} %{rhs}, -1\n%ov{inst} = and i1 %min{inst}, %neg{inst}",
                        a(0)?
                    )?;
                    if op == Sdiv {
                        writeln!(s, "%bad{inst} = or i1 %zero{inst}, %ov{inst}")?;
                        bad = format!("%bad{inst}");
                    } else {
                        writeln!(s, "%safe{inst} = select i1 %ov{inst}, {rt} 1, {rt} %{rhs}")?;
                        divisor = format!("%safe{inst}");
                    }
                }
                self.declarations.insert("declare void @llvm.trap()".into());
                writeln!(
                    s,
                    "br i1 {bad}, label %fail{inst}, label %ok{inst}\nfail{inst}:\ncall void @llvm.trap()\nunreachable\nok{inst}:\n{r} = {op} {}, {divisor}",
                    self.typed(args[0])?
                )?;
            }
            Iconst => {
                if let D::UnaryImm { imm, .. } = d {
                    writeln!(s, "{r} = add {rt} 0, {}", imm.bits())?
                }
            }
            Uextend | Sextend | Ireduce | Bitcast => {
                let cast = match op {
                    Uextend => "zext",
                    Sextend => "sext",
                    Ireduce => "trunc",
                    _ => "bitcast",
                };
                writeln!(s, "{r} = {cast} {} to {rt}", a(0)?)?;
            }
            Isplit => {
                let bits = f.dfg.value_type(results[0]).bits();
                writeln!(
                    s,
                    "{r} = trunc {} to {rt}\n%hi{inst} = lshr {}, {bits}\n%{} = trunc i{} %hi{inst} to {rt}",
                    a(0)?,
                    a(0)?,
                    results[1],
                    bits * 2
                )?;
            }
            Iconcat => {
                let bits = f.dfg.value_type(args[0]).bits();
                writeln!(
                    s,
                    "%lo{inst} = zext {} to {rt}\n%hi{inst} = zext {} to {rt}\n%sh{inst} = shl {rt} %hi{inst}, {bits}\n{r} = or {rt} %lo{inst}, %sh{inst}",
                    a(0)?,
                    a(1)?
                )?;
            }
            Iadd | Isub | Imul | Band | Bor | Bxor | Fadd | Fsub | Fmul | Fdiv => {
                let bin = match op {
                    Iadd => "add",
                    Isub => "sub",
                    Imul => "mul",
                    Band => "and",
                    Bor => "or",
                    Bxor => "xor",
                    Fadd => "fadd",
                    Fsub => "fsub",
                    Fmul => "fmul",
                    _ => "fdiv",
                };
                writeln!(s, "{r} = {bin} {}, %{}", a(0)?, args[1])?;
            }
            Smax | Smin | Umax | Umin => {
                let pred = match op {
                    Smax => "sgt",
                    Smin => "slt",
                    Umax => "ugt",
                    _ => "ult",
                };
                writeln!(
                    s,
                    "%cmp{inst} = icmp {pred} {}, %{}\n{r} = select i1 %cmp{inst}, {}, {}",
                    a(0)?,
                    args[1],
                    a(0)?,
                    a(1)?
                )?;
            }
            Umulhi if rt == "i64" => {
                writeln!(
                    s,
                    "%lhs{inst} = zext {} to i128\n%rhs{inst} = zext {} to i128\n%prod{inst} = mul i128 %lhs{inst}, %rhs{inst}\n%high{inst} = lshr i128 %prod{inst}, 64\n{r} = trunc i128 %high{inst} to i64",
                    a(0)?,
                    a(1)?
                )?;
            }
            Ineg => writeln!(s, "{r} = sub {rt} 0, %{}", args[0])?,
            Bnot => writeln!(s, "{r} = xor {}, -1", a(0)?)?,
            Ishl | Ushr | Sshr => {
                let bits = f.dfg.value_type(args[0]).bits();
                let shift = match op {
                    Ishl => "shl",
                    Ushr => "lshr",
                    _ => "ashr",
                };
                let rhs = f.dfg.value_type(args[1]).bits();
                let count = if rhs == bits {
                    format!("%{}", args[1])
                } else {
                    let cast = if rhs < bits { "zext" } else { "trunc" };
                    writeln!(s, "%count{inst} = {cast} {} to {rt}", a(1)?)?;
                    format!("%count{inst}")
                };
                // CLIF masks the count. Overshifts produce poison in LLVM.
                writeln!(
                    s,
                    "%mask{inst} = and {rt} {count}, {}\n{r} = {shift} {}, %mask{inst}",
                    bits - 1,
                    a(0)?
                )?;
            }
            SaddOverflow | UaddOverflow | SsubOverflow | UsubOverflow | SmulOverflow
            | UmulOverflow => {
                let kind = match op {
                    SaddOverflow => "sadd",
                    UaddOverflow => "uadd",
                    SsubOverflow => "ssub",
                    UsubOverflow => "usub",
                    SmulOverflow => "smul",
                    _ => "umul",
                };
                let intrinsic = format!("@llvm.{kind}.with.overflow.{rt}");
                let pair = format!("{{ {rt}, i1 }}");
                self.declarations
                    .insert(format!("declare {pair} {intrinsic}({rt}, {rt})"));
                writeln!(
                    s,
                    "%pair{inst} = call {pair} {intrinsic}({}, {})\n{r} = extractvalue {pair} %pair{inst}, 0\n%ov{inst} = extractvalue {pair} %pair{inst}, 1\n%{} = zext i1 %ov{inst} to i8",
                    self.typed(args[0])?,
                    self.typed(args[1])?,
                    results[1]
                )?;
            }
            Icmp => {
                if let D::IntCompare { cond, .. } = d {
                    writeln!(
                        s,
                        "%cmp{inst} = icmp {cond} {}, %{}\n{r} = zext i1 %cmp{inst} to i8",
                        a(0)?,
                        args[1]
                    )?;
                }
            }
            Select => writeln!(
                s,
                "%test{inst} = icmp ne {}, 0\n{r} = select i1 %test{inst}, {}, {}",
                a(0)?,
                a(1)?,
                a(2)?
            )?,
            Jump | Brif => {
                if op == Jump {
                    writeln!(s, "br label %edge{inst}_0")?
                } else {
                    writeln!(
                        s,
                        "%test{inst} = icmp ne {}, 0\nbr i1 %test{inst}, label %edge{inst}_0, label %edge{inst}_1",
                        a(0)?
                    )?
                }
                for (i, edge) in d
                    .branch_destination(&f.dfg.jump_tables, &f.dfg.exception_tables)
                    .iter()
                    .enumerate()
                {
                    writeln!(
                        s,
                        "edge{inst}_{i}:\nbr label %{}",
                        edge.block(&f.dfg.value_lists)
                    )?;
                }
            }
            Return => match args.as_slice() {
                [] => writeln!(s, "ret void")?,
                [_] => writeln!(s, "ret {}", a(0)?)?,
                [_, _] => {
                    let pair = returns(&f.signature)?;
                    writeln!(
                        s,
                        "%first{inst} = insertvalue {pair} poison, {}, 0\n%both{inst} = insertvalue {pair} %first{inst}, {}, 1\nret {pair} %both{inst}",
                        a(0)?,
                        a(1)?
                    )?;
                }
                _ => return Err(unsupported().into()),
            },
            FuncAddr => {
                let D::FuncAddr { func_ref, .. } = d else {
                    return Err(unsupported().into());
                };
                let (symbol, _) = self.callee(*func_ref)?;
                writeln!(s, "{r} = ptrtoint ptr {symbol} to i64")?;
            }
            Call | ReturnCall | CallIndirect | ReturnCallIndirect => {
                let (symbol, sig_ref, values) = match d {
                    D::Call { func_ref, .. } => {
                        let (symbol, sig) = self.callee(*func_ref)?;
                        (symbol, sig, args.as_slice())
                    }
                    D::CallIndirect { sig_ref, .. } => {
                        writeln!(s, "%callee{inst} = inttoptr {} to ptr", a(0)?)?;
                        (format!("%callee{inst}"), *sig_ref, &args[1..])
                    }
                    _ => return Err(unsupported().into()),
                };
                let ret = returns(&f.dfg.signatures[sig_ref])?;
                let params = values
                    .iter()
                    .map(|&v| self.typed(v))
                    .collect::<Result<Vec<_>>>()?
                    .join(", ");
                let tail = matches!(op, ReturnCall | ReturnCallIndirect);
                let dest = if tail || results.len() > 1 {
                    format!("%call{inst}")
                } else {
                    r
                };
                if ret != "void" {
                    write!(s, "{dest} = ")?
                }
                if tail {
                    write!(s, "tail ")?
                }
                writeln!(s, "call {ret} {symbol}({params})")?;
                if tail {
                    if ret == "void" {
                        writeln!(s, "ret void")?
                    } else {
                        writeln!(s, "ret {ret} {dest}")?
                    }
                } else if results.len() > 1 {
                    for (i, v) in results.iter().enumerate() {
                        writeln!(s, "%{v} = extractvalue {ret} {dest}, {i}")?;
                    }
                }
            }
            StackAddr => {
                if let D::StackAddr {
                    stack_slot, offset, ..
                } = d
                {
                    writeln!(
                        s,
                        "%base{inst} = ptrtoint ptr %{stack_slot} to i64\n{r} = add i64 %base{inst}, {}",
                        i32::from(*offset)
                    )?;
                }
            }
            SymbolValue => {
                if let D::UnaryGlobalValue { global_value, .. } = d {
                    let ir::GlobalValueData::Symbol {
                        name,
                        offset,
                        tls: false,
                        ..
                    } = &f.global_values[*global_value]
                    else {
                        return Err(unsupported().into());
                    };
                    let (1, index, addend) = self.symbol(name)? else {
                        return Err(unsupported().into());
                    };
                    self.data.insert(DataId::from_u32(index));
                    writeln!(
                        s,
                        "%base{inst} = ptrtoint ptr @__plenty_llvm_data_{index} to i64\n{r} = add i64 %base{inst}, {}",
                        offset.bits() + addend
                    )?;
                }
            }
            Load | Store | Uload8 | Uload16 | Uload32 | Sload8 | Sload16 | Sload32 | Istore8
            | Istore16 | Istore32 => {
                let (addr, offset) = match d {
                    D::Load { arg, offset, .. } => (*arg, *offset),
                    D::Store { args, offset, .. } => (args[1], *offset),
                    _ => return Err(unsupported().into()),
                };
                writeln!(
                    s,
                    "%addr{inst} = add i64 %{}, {}\n%p{inst} = inttoptr i64 %addr{inst} to ptr",
                    f.dfg.resolve_aliases(addr),
                    i32::from(offset)
                )?;
                let narrow = match op {
                    Uload8 | Sload8 | Istore8 => "i8",
                    Uload16 | Sload16 | Istore16 => "i16",
                    _ => "i32",
                };
                match op {
                    Load => writeln!(s, "{r} = load {rt}, ptr %p{inst}, align 1")?,
                    Store => writeln!(s, "store {}, ptr %p{inst}, align 1", a(0)?)?,
                    Istore8 | Istore16 | Istore32 => writeln!(
                        s,
                        "%tr{inst} = trunc {} to {narrow}\nstore {narrow} %tr{inst}, ptr %p{inst}, align 1",
                        a(0)?
                    )?,
                    _ => {
                        let ext = if matches!(op, Uload8 | Uload16 | Uload32) {
                            "zext"
                        } else {
                            "sext"
                        };
                        writeln!(
                            s,
                            "%ld{inst} = load {narrow}, ptr %p{inst}, align 1\n{r} = {ext} {narrow} %ld{inst} to {rt}"
                        )?
                    }
                }
            }
            Trap => {
                self.declarations.insert("declare void @llvm.trap()".into());
                writeln!(s, "call void @llvm.trap()\nunreachable")?;
            }
            _ => return Err(unsupported().into()),
        }
        Ok(())
    }
}
