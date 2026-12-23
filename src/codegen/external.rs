//! Experimental native backend. Share Plenty's lowering to unlegalized CLIF,
//! then emit one translation unit for Clang or GCC.
mod c;
mod instructions;
mod stack;
mod vectors;

use super::{Build, Heap, Result, Sources, link_object, object_module};
use cranelift_codegen::ir::{self, Function, InstructionData as D, Opcode as O, Value};
use cranelift_module::{DataId, FuncId, Linkage, Module as _, ModuleRelocTarget};
use cranelift_object::{
    ObjectModule,
    object::{SymbolScope, write::SymbolSection},
};
use std::{collections::BTreeSet, fmt::Write, path::Path, process::Command};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Llvm,
    Gcc,
}

/// Compile a single file through the experimental LLVM backend, without caches.
pub fn compile_file_with_llvm(
    path: &Path,
    output: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
) -> Result<()> {
    compile(path, output, root, options, Backend::Llvm, true)
}
/// Write a relocatable LLVM-built application object including Plenty data.
pub fn compile_file_to_object_with_llvm(
    path: &Path,
    output: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
) -> Result<()> {
    compile(path, output, root, options, Backend::Llvm, false)
}
/// Compile a single file through the experimental GCC backend, without caches.
pub fn compile_file_with_gcc(
    path: &Path,
    output: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
) -> Result<()> {
    compile(path, output, root, options, Backend::Gcc, true)
}
/// Write a relocatable GCC-built application object including Plenty data.
pub fn compile_file_to_object_with_gcc(
    path: &Path,
    output: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
) -> Result<()> {
    compile(path, output, root, options, Backend::Gcc, false)
}
fn compile(
    path: &Path,
    output: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
    backend: Backend,
    executable: bool,
) -> Result<()> {
    let _timer = options.time_phase("build total");
    let workspace = tempfile::tempdir()?;
    let object = workspace.path().join("program.o");
    let unit = lower(path, root, options, executable, backend)?;
    unit.validate_output(output)?;
    emit_object(unit, &object, options, &workspace, backend)?;
    if !executable {
        std::fs::copy(object, output)?;
        return Ok(());
    }
    // Bare FILE normally enables the executable cache in the CLI. Keep
    // external compiler builds independent of the Cranelift cache policy.
    let options = crate::CompileOptions {
        executable_cache: false,
        cache: crate::cache::CacheMode::Off,
        ..options.clone()
    };
    link_object(&workspace, &object, output, &options, false)
}

/// Return the code module before LLVM optimization. Data symbols refer to
/// the separate Plenty data object. No Clang installation is required.
pub fn llvm_ir(
    path: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
) -> Result<String> {
    Backend::Llvm.source(path, root, options)
}

/// Inspect the GNU C translation unit without invoking GCC.
pub fn c_source(
    path: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
) -> Result<String> {
    Backend::Gcc.source(path, root, options)
}

impl Backend {
    /// Generate the translation unit without running the native driver.
    pub fn source(
        self,
        path: &Path,
        root: Option<&Path>,
        options: &crate::CompileOptions,
    ) -> Result<String> {
        lower(path, root, options, true, self).map(|unit| unit.source)
    }

    /// Write generated source while protecting the entry file and its imports.
    pub fn write_source(
        self,
        path: &Path,
        output: &Path,
        root: Option<&Path>,
        options: &crate::CompileOptions,
    ) -> Result<()> {
        let unit = lower(path, root, options, true, self)?;
        unit.validate_output(output)?;
        std::fs::write(output, unit.source)?;
        Ok(())
    }
}

struct Translation {
    inputs: Vec<std::path::PathBuf>,
    source: String,
    out: super::output::Output,
    functions: Vec<(FuncId, String)>,
    data: BTreeSet<DataId>,
    measure_stack: bool,
}

fn lower(
    path: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
    prune_user: bool,
    backend: Backend,
) -> Result<Translation> {
    let _timer = options.time_phase(match backend {
        Backend::Llvm => "LLVM IR",
        Backend::Gcc => "C source",
    });
    crate::validate_target(options.target.as_deref())?;
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("external backend requires Linux x86-64".into());
    }
    if options.cpu != crate::CpuLevel::Baseline
        || options.test_hooks
        || options.executable_exports.is_some()
        || options.fuzz.is_some()
        || options.distribution
    {
        return Err("external backend requires baseline CPU and excludes test hooks, exports, fuzzing and distribution builds".into());
    }
    let mut heap = Heap::default();
    let program = Sources::file(path, root)?.compile(&mut heap)?;
    program.check()?;
    let build = Build {
        external: Some(backend),
        prune_user,
        optimize: options.optimize,
        ..Build::default()
    };
    let mut out = object_module(
        program.ops,
        &heap,
        Some(program.returns_status),
        &[],
        None,
        crate::parallel::workers(),
        build,
    )?;
    let unit = out.external.take().unwrap();
    let mut source = match backend {
        Backend::Llvm => format!("target triple = \"{}\"\n", crate::native_target()),
        Backend::Gcc => c::HEADER.to_owned(),
    };
    for declaration in unit.declarations {
        writeln!(source, "{declaration}")?;
    }
    for id in &unit.data {
        let name = format!("__plenty_external_data_{}", id.as_u32());
        match backend {
            Backend::Llvm => writeln!(source, "@{name} = external hidden global i8")?,
            Backend::Gcc => writeln!(source, "extern unsigned char {name}[];")?,
        }
    }
    source.push_str(&unit.body);
    Ok(Translation {
        inputs: program.source_paths,
        source,
        out,
        functions: unit.functions,
        data: unit.data,
        measure_stack: unit.measure_stack,
    })
}

impl Translation {
    fn validate_output(&self, output: &Path) -> Result<()> {
        crate::library::publication::validate(&[output], &self.inputs)?;
        // Canonical paths do not identify hard links to the same inode.
        #[cfg(unix)]
        if let Ok(dest) = std::fs::metadata(output) {
            use std::os::unix::fs::MetadataExt;
            if dest.nlink() > 1 {
                for input in &self.inputs {
                    let source = input.metadata()?;
                    if (source.dev(), source.ino()) == (dest.dev(), dest.ino()) {
                        return Err(format!(
                            "artifact destination {} would overwrite an input source",
                            output.display()
                        )
                        .into());
                    }
                }
            }
        }
        Ok(())
    }

    fn emit_data(self) -> Result<Vec<u8>> {
        let mut product = self.out.finish()?;
        // ObjectModule requires definitions for local functions. Replace their
        // empty reservations with references to the external translation unit so
        // data relocations (including function pointers) keep their identity.
        for (id, name) in self.functions {
            let symbol = product.object.symbol_mut(product.function_symbol(id));
            symbol.name = name.into_bytes();
            symbol.section = SymbolSection::Undefined;
            symbol.scope = SymbolScope::Linkage;
        }
        for id in self.data {
            let symbol = product.object.symbol_mut(product.data_symbol(id));
            if symbol.section == SymbolSection::Undefined {
                return Err("external backend does not support imported data".into());
            }
            symbol.name = format!("__plenty_external_data_{}", id.as_u32()).into_bytes();
            symbol.scope = SymbolScope::Linkage;
        }
        Ok(product.emit()?)
    }
}

fn emit_object(
    mut unit: Translation,
    object: &Path,
    options: &crate::CompileOptions,
    workspace: &tempfile::TempDir,
    backend: Backend,
) -> Result<()> {
    let data = workspace.path().join("data.o");
    let (driver, file, label) = match backend {
        Backend::Llvm => ("clang", "program.ll", "LLVM"),
        Backend::Gcc => ("gcc", "program.c", "GCC"),
    };
    let ir = workspace.path().join(file);
    std::fs::write(&ir, &unit.source)?;
    // Keep engine reachability analysis and runtime link ordering identical
    // to other builds by presenting the linker with one relocatable object.
    let mut command = Command::new(driver);
    match backend {
        Backend::Llvm => command.arg("-Wno-override-module"),
        Backend::Gcc => command.args([
            "-std=gnu11",
            "-fstack-clash-protection",
            "-fno-strict-aliasing",
            "-fwrapv",
            "-ffp-contract=off",
            "-fvisibility=hidden",
        ]),
    };
    command.args([
        "-fPIC",
        "-ffunction-sections",
        if options.optimize { "-O2" } else { "-O0" },
    ]);
    let _timer = options.time_phase(driver);
    if unit.measure_stack {
        // Finalize the budget data only after measuring the exact code object
        // we will link. Recompiling after measurement could change its frames.
        let code = workspace.path().join("code.o");
        command
            .args(["-c", "-fstack-usage", "-mno-red-zone"])
            .arg(ir)
            .arg("-o")
            .arg(&code);
        run(&mut command, label, driver, options)?;
        unit.measure_frames(backend, &code.with_extension("su"))?;
        command = Command::new(driver);
        command.arg(code);
    } else {
        command.arg(ir);
    }
    std::fs::write(&data, unit.emit_data()?)?;
    command
        .args(["-nostdlib", "-r"])
        .arg(data)
        .arg("-o")
        .arg(object);
    run(&mut command, label, driver, options)
}

fn run(
    command: &mut Command,
    label: &str,
    driver: &str,
    options: &crate::CompileOptions,
) -> Result<()> {
    if options.verbose {
        eprintln!("{label}: {command:?}");
    }
    let result = command
        .output()
        .map_err(|e| format!("{label} backend requires {driver} on PATH: {e}"))?;
    if !result.status.success() {
        return Err(format!(
            "{label} compilation failed: {}",
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    Ok(())
}

pub(super) struct Module {
    measure_stack: bool,
    backend: Backend,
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
        F64X2 => "<2 x double>",
        I8X16 => "<16 x i8>",
        I16X8 => "<8 x i16>",
        I32X4 => "<4 x i32>",
        F32X4 => "<4 x float>",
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
        format!("__plenty_external_fn_{}", id.as_u32())
    } else {
        decl.linkage_name(id).into_owned()
    }
}

struct Lower<'a> {
    measure_stack: bool,
    f: &'a Function,
    module: &'a ObjectModule,
    targets: &'a [ModuleRelocTarget],
    addends: &'a [i64],
    declarations: &'a mut BTreeSet<String>,
    data: &'a mut BTreeSet<DataId>,
}

impl Module {
    pub(super) fn new(backend: Backend, measure_stack: bool) -> Self {
        Self {
            measure_stack,
            backend,
            body: String::new(),
            declarations: BTreeSet::new(),
            functions: Vec::new(),
            data: BTreeSet::new(),
        }
    }
    pub(super) fn define(
        &mut self,
        module: &mut ObjectModule,
        id: FuncId,
        f: &Function,
        targets: &[ModuleRelocTarget],
        addends: &[i64],
    ) -> Result<()> {
        let name = name(module, id);
        let original = module.declarations().get_function_decl(id).linkage_name(id);
        let mut lower = Lower {
            measure_stack: self.measure_stack,
            f,
            module,
            targets,
            addends,
            declarations: &mut self.declarations,
            data: &mut self.data,
        };
        match self.backend {
            Backend::Llvm => {
                writeln!(self.body, "\n; {}", original.escape_debug())?;
                lower.function(&mut self.body, &name)
            }
            Backend::Gcc => {
                // Keep source names searchable without making them C identifiers.
                let label = original.escape_debug().to_string().replace("*/", "* /");
                writeln!(self.body, "\n/* {label} */")?;
                lower.c_function(&mut self.body, id, &name)
            }
        }
        .map_err(|e| format!("{:?} backend compiling {}: {e}", self.backend, original))?;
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
        // Probe each page of a large frame, including on worker and actor
        // stacks with a single guard page. Clang takes this from the IR.
        writeln!(
            s,
            "define hidden {} @\"{name}\"({params}){} \"probe-stack\"=\"inline-asm\" {{",
            returns(&f.signature)?,
            if self.measure_stack {
                " noinline noredzone"
            } else {
                ""
            }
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
    fn resolve_function(&self, reference: ir::FuncRef) -> Result<(String, bool, ir::SigRef)> {
        let external = &self.f.dfg.ext_funcs[reference];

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
            return Err("unsupported external symbol name".into());
        }
        Ok((name, import, external.signature))
    }
    fn callee(&mut self, reference: ir::FuncRef) -> Result<(String, ir::SigRef)> {
        let (name, import, signature) = self.resolve_function(reference)?;
        let sig = &self.f.dfg.signatures[signature];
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
        Ok((symbol, signature))
    }
}
