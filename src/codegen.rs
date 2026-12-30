//! AOT code generation via Cranelift (§11.1, §12.3 — phases c.1–c.4).
//!
//! Lowers a Plenty `Op` stream to a Cranelift module emitted as a native
//! object file. The object exports one symbol, `plenty_main`, which the
//! Rust runtime in `plenty-runtime` calls from its `main`. User
//! function definitions become locally-linked symbols inside the same
//! object, callable from each other and from `plenty_main`.
//!
//! The lowering threads a *compile-time stack* of `(cranelift::Value, Ty)`
//! pairs through the op stream. Each Plenty op becomes a small CLIF
//! sequence that pops its inputs from this stack and pushes its result:
//! operand values become SSA values, with no runtime operand stack.
//! The `Ty` tag travels alongside each SSA value so cast lowering,
//! signed/unsigned arithmetic dispatch, and `Display` formatting can pick
//! the right CLIF instruction without re-doing the type checker's work.
//!
//! Phase c.2 adds user functions: `Op::DefineFn` is hoisted out into one
//! Cranelift function per source-level definition (with `CallConv::Tail`
//! so `return_call` can implement Plenty's mandatory TCO); `Op::Call`
//! emits a regular call; `Op::TailCall` emits `return_call`, which
//! terminates the current block and reuses the caller's frame.
//! `Op::LoadLocal` reads the i-th function input via a CLIF `Variable`
//! defined once at function entry.
//!
//! Phase c.3 adds `Op::Match`: each arm becomes its own Cranelift block,
//! large contiguous integer/tag sets use a bounded jump table, large
//! string sets search one sorted table (`codegen::matching`); other
//! patterns lower to a linear chain of `brif` compares (wildcards become
//! unconditional jumps and short-circuit the chain; a `bool` scrutinee
//! branches on itself and its second value is a jump), and a single join
//! block reunites the non-terminating arms with block params carrying
//! the agreed stack shape. Arms whose tail op is a `TailCall` skip the
//! join jump — `return_call` is already the block terminator.
//!
//! Phase c.4 adds strings. Every string literal referenced by the source
//! (whether by `Op::PushStr` or by a `Pattern::Str` inside a match) is
//! emitted as one static-data symbol per `StrId`, carrying the UTF-8
//! managed header, cached byte/scalar lengths, and exact UTF-8 payload. `Op::PushStr` lowers to `global_value` —
//! the data's address — and onto the compile-time stack tagged as
//! `Ty::Str` (CLIF `i64` for the host pointer width). `Op::Add` and
//! `Op::Eq` now dispatch on operand types: integer pairs take the
//! existing CLIF paths; `Str Str` calls `plenty_concat` / `plenty_str_eq`
//! in the Rust runtime. `match` patterns of type `Str` become `plenty_str_eq` + `brif`, or
//! one `plenty_str_match` search and a `br_table` for 16 or more literals.
//! A byte literal (`Op::PushBytes`) uses the same immortal layout and is
//! tagged `Ty::ByteStr`; it is never released and never reaches a text helper.
//!
//! The precompiled `plenty-runtime` archive is embedded in the compiler. AOT
//! builds write it beside the Cranelift object and invoke `cc` only to link.
//! Runtime compilation happens when building Plenty, never for individual programs.

use crate::hash::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    AbiParam, Block, BlockArg, Function, InstBuilder, Signature, TrapCode, UserFuncName, types,
};
use cranelift_codegen::isa::CallConv;
use cranelift_codegen::settings;
use cranelift_codegen::settings::Configurable;
use cranelift_frontend::{FunctionBuilder, Variable};
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module};
use cranelift_object::ObjectModule;

use crate::cache::{Cache, Lookup, ProgramKey};
use crate::frontend::Sources;
use crate::op::ProviderEffects;
mod actor_budget;
mod application_profile;
pub(crate) use application_profile::compile_for_profile;
mod atomic;
mod bounded_division;
mod box_release;
mod byte_views;
mod casts;
mod channels;
mod checked;

mod clists;
mod closures;
mod collections;
mod control;
mod coverage;
mod dump;
mod empty_slots;
mod enums;
mod executable_exports;
mod executors;
mod exits;
mod export_objects;
mod exports;
mod extending_loads;
mod folding;
mod foreign;
mod formatting;
mod generators;
mod induction;
mod inline;
mod known;
mod known_returns;
mod last_use;
mod matching;
mod metadata;
mod scan_simd;
pub(crate) use metadata::{list_row_bytes, scalar_bytes};
mod mutex;
mod numeric;
mod ordering;
mod output;
mod portable_simd;
mod references;
mod relax;
pub(crate) use output::describe_error;
pub(crate) use relax::relax_local_addresses;
mod allocator_providers;
mod external;
mod fixed_state;
mod inline_calls;
pub use external::{
    Backend as ExternalBackend, c_source, compile_file_to_object_with_gcc,
    compile_file_to_object_with_llvm, compile_file_with_gcc, compile_file_with_llvm, llvm_ir,
};
mod leaf_calls;
mod packed;
mod reachability;
mod scalar_captures;
mod serial_origins;
mod serial_stack;
mod sites;
mod slots;
mod small_calls;
mod sorting;
mod stack_probes;
mod symbols;
#[cfg(test)]
mod tail_tests;
mod threading;
mod threads;
mod traps;
mod views;
use crate::op::{self, ElifArm, FnSig, IntegerOp, MatchArm, Op, Pattern, Ty};
use crate::value::{Heap, StrId, Value};
use generators::GeneratorContext;
use output::{Output, Worker};
pub(crate) use traps::checks as trap_checks;

// ---- Cranelift API reference ----
//
// Cranelift's user-facing API is not indexed by context7; these notes
// record gotchas paid for during phases c.2–c.5.5 so the next agent does
// not pay for them again. Source under `~/.cargo/registry/src/.../cranelift-*-0.137.*/`.
//
// * **Crate split.** The `cranelift` umbrella crate's `module` and `object`
//   sub-crates are opt-in features absent from its default feature set
//   (`default = ["std", "frontend"]`). We depend on the five individual
//   crates (`cranelift-codegen`, `-frontend`, `-module`, `-object`,
//   `-native`) directly to avoid the feature trap.
//
// * **Tail calls.** `return_call` lives in the `cranelift-codegen-meta`
//   crate (instruction definition), called as `builder.ins().return_call(
//   func_ref, &args)`. It requires `CallConv::Tail` on **both** caller and
//   callee, and on x86_64 it also requires `preserve_frame_pointers =
//   "true"` in the ISA flags — otherwise emission panics at codegen time
//   ("frame pointers aren't fundamentally required for tail calls, but
//   the current implementation relies on them being present").
//
// * **Variables.** `Variable` is constructed by `bcx.declare_var(ty) ->
//   Variable`, not `Variable::new(i)`. The entity macro provides
//   `from_u32` / `from_bits` but no public `new`.
//
// * **`BlockArg`, not `Value`.** `jump` and `brif` take
//   `impl IntoIterator<Item = &BlockArg>`, not `&[Value]`. Convert with
//   `vals.iter().map(|v| BlockArg::Value(*v))`. `BlockArg` lives in
//   `cranelift_codegen::ir`.
//
// * **Static data.** Pattern is: `DataDescription::new()`,
//   `dd.define(bytes.into_boxed_slice())`, `module.define_data(id, &dd)`.
//   `ObjectModule::declare_data(name, Linkage, writable, tls) -> DataId`
//   (a single `DataId`, **not** a tuple — the inner `module.rs` returns
//   `(DataId, Linkage)` but the public trait wraps that). To use the data
//   inside a function body, call `module.declare_data_in_func(data_id,
//   func) -> GlobalValue` and then `builder.ins().symbol_value(ty, gv)`.
//
// * **Checked arithmetic results.** The `*_overflow` instructions
//   (`sadd_overflow`, `uadd_overflow`, `ssub_overflow`, `usub_overflow`,
//   `smul_overflow`, `umul_overflow`) return `(Value, Value)` (result,
//   overflow-flag) as a Rust tuple **directly** — they are not normal
//   multi-result instructions and `inst_results` does not apply.
//
// * **Block-filling rule.** A block must be fully terminated (via
//   `brif` / `jump` / `return` / `trap`) before calling
//   `switch_to_block` on a different block. You cannot fill a target
//   block's body while its predecessor is still open ("fill your block
//   before switching"). Consequence: trap blocks shared across an entire
//   function cannot be defined lazily; emit trap sequences inline at
//   each call site (see `trap_if`).

/// Compile a complete modern binary program to a native executable at `output`.
/// A parameterless `main` returning `()`, `i32`, or a Result wrapping either is required. The source is
/// lexed, lowered to typed operations, and checked; the
/// resulting op stream is lowered to a temp object file; the embedded
/// Rust runtime archive is written alongside it; `cc` links the pair into the
/// final executable and the temps are removed.
///
/// Uses the default `cc` driver. See [`compile_source_to_executable_with_options`]
/// to select another driver or pass native link arguments.
pub fn compile_source_to_executable(source: &str, output: &Path) -> Result<()> {
    compile_source_to_executable_with_options(source, output, &crate::CompileOptions::default())
}

#[cfg(feature = "scoped-alloc-spike")]
pub fn scoped_alloc_spike(
    path: &Path,
    graph: Option<&crate::project::SourceGraph>,
    output: Option<&Path>,
    options: &crate::CompileOptions,
    specialize: bool,
    bulk: bool,
) -> Result<()> {
    let sources = Sources::Scoped {
        path,
        graph,
        specialize,
        bulk,
    };
    if let Some(output) = output {
        compile_sources_to_executable(&sources, output, options, false).map(drop)
    } else {
        let mut heap = Heap::default();
        let program = sources.compile(&mut heap)?;
        sources.check_program(&program)
    }
}

/// Compile source with an explicitly configured native linker driver.
pub fn compile_source_to_executable_with_options(
    source: &str,
    output: &Path,
    options: &crate::CompileOptions,
) -> Result<()> {
    crate::validate_target(options.target.as_deref())?;
    compile_sources_to_executable(&Sources::Text(source), output, options, false).map(drop)
}

/// Compile a file and its absolute imports. The source root defaults to the
/// entry file's directory; in-memory source compilation never reads imports.
pub fn compile_file_to_executable(path: &Path, output: &Path, root: Option<&Path>) -> Result<()> {
    compile_file_to_executable_with_options(path, output, root, &crate::CompileOptions::default())
}

/// Compile a file and imports with an explicitly configured linker driver.
pub fn compile_file_to_executable_with_options(
    path: &Path,
    output: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
) -> Result<()> {
    crate::validate_target(options.target.as_deref())?;
    compile_sources_to_executable(&Sources::file(path, root)?, output, options, false).map(drop)
}

/// Compile the entry file of `graph.packages[0]`; each package sees only its
/// own modules, `std`, and its direct dependencies' aliases.
pub fn compile_package_to_executable(
    path: &Path,
    graph: &crate::project::SourceGraph,
    output: &Path,
    options: &crate::CompileOptions,
) -> Result<()> {
    let _total = options.time_phase("build total");
    compile_graph_to_executable(path, graph, output, options).map(drop)
}

pub(crate) fn compile_script_to_executable(
    path: &Path,
    graph: &crate::project::SourceGraph,
    output: &Path,
    options: &crate::CompileOptions,
) -> Result<()> {
    crate::validate_target(options.target.as_deref())?;
    let sources = Sources::Graph {
        entry: path.to_path_buf(),
        graph: std::borrow::Cow::Borrowed(graph),
        appendix: None,
        script: true,
    };
    compile_sources_to_executable(&sources, output, options, false).map(drop)
}

/// [`compile_package_to_executable`], returning what the build read.
pub(crate) fn compile_graph_to_executable(
    path: &Path,
    graph: &crate::project::SourceGraph,
    output: &Path,
    options: &crate::CompileOptions,
) -> Result<crate::frontend::Inputs> {
    compile_graph(path, graph, output, options, false)
}

fn compile_graph(
    path: &Path,
    graph: &crate::project::SourceGraph,
    output: &Path,
    options: &crate::CompileOptions,
    test_hooks: bool,
) -> Result<crate::frontend::Inputs> {
    crate::validate_target(options.target.as_deref())?;
    let sources = Sources::Graph {
        entry: path.to_path_buf(),
        graph: std::borrow::Cow::Borrowed(graph),
        appendix: None,
        script: false,
    };
    compile_application(&sources, output, options, test_hooks, true)
}

/// Compile a test file that defines `main` for `plenty test`, with the
/// failure-injection hooks of a test build.
pub(crate) fn compile_test_program_to_executable(
    path: &Path,
    graph: &crate::project::SourceGraph,
    output: &Path,
    options: &crate::CompileOptions,
) -> Result<crate::frontend::Inputs> {
    compile_graph(path, graph, output, options, true)
}

/// Compile a file of test functions with the runner's generated `main` and
/// the failure-injection hooks of a test build.
pub(crate) fn compile_tests_to_executable(
    path: &Path,
    graph: &crate::project::SourceGraph,
    tests: &[(String, crate::frontend::TestReturn)],
    output: &Path,
    options: &crate::CompileOptions,
) -> Result<crate::frontend::Inputs> {
    crate::validate_target(options.target.as_deref())?;
    let sources = Sources::Graph {
        entry: path.to_path_buf(),
        graph: std::borrow::Cow::Borrowed(graph),
        appendix: Some(crate::frontend::test_appendix(tests)),
        script: false,
    };
    compile_application(&sources, output, options, true, true)
}

/// Link an executable from already lowered operations, bypassing the program
/// cache; tests use it for fixtures they edit after lowering.
#[cfg(test)]
fn compile_ops_to_executable(
    ops: Vec<Op>,
    heap: &Heap,
    output: &Path,
    returns_status: bool,
    options: &crate::CompileOptions,
    test_hooks: bool,
) -> Result<()> {
    op::check(&ops)?;

    let test_hooks = test_hooks || options.test_hooks;
    let workspace = tempfile::tempdir()?;
    let obj_path = workspace.path().join("program.o");
    let build = Build::new(options, test_hooks).for_executable();
    let cache = build.cache.clone();
    compile_to_object(ops, heap, &obj_path, returns_status, build)?;
    report_cache(options, cache.as_deref());
    link_object(&workspace, &obj_path, output, options, test_hooks)
}

/// Link an executable for an application's sources, through the program
/// cache. With `test_hooks`, the executable is an instrumented build: it also
/// links [`TEST_HOOKS`], which wraps the C library's allocation and file
/// calls, and std's `__test_fault` reaches it. Every other executable is
/// linked exactly as without the hooks.
fn compile_sources_to_executable(
    sources: &Sources,
    output: &Path,
    options: &crate::CompileOptions,
    test_hooks: bool,
) -> Result<crate::frontend::Inputs> {
    let _total = options.time_phase("build total");
    compile_application(sources, output, options, test_hooks, false)
}

fn compile_application(
    sources: &Sources,
    output: &Path,
    options: &crate::CompileOptions,
    test_hooks: bool,
    package: bool,
) -> Result<crate::frontend::Inputs> {
    if options.executable_exports.is_some() {
        return executable_exports::compile(sources, output, options, test_hooks, true);
    }
    let test_hooks = test_hooks || options.test_hooks;
    let workspace = tempfile::tempdir()?;
    let obj_path = workspace.path().join("program.o");
    let build = Build::new(options, test_hooks).for_executable();
    let cache = build.cache.clone();
    let inputs = {
        let _timer = options.time_phase("object");
        application_object(sources, &obj_path, build, package.then_some(options))?
    };
    report_cache(options, cache.as_deref());
    if package && let Some(backend) = crate::toolchain::gui::Backend::selected(&inputs)? {
        backend.link(&obj_path, output, options, &inputs)?;
    } else {
        link_object(&workspace, &obj_path, output, options, test_hooks)?;
    }
    Ok(inputs)
}

/// Write the object for `sources` to `object`: the program cache's, when its
/// entry for them is current, or else a new build's, which then becomes the
/// entry (issue #317). Returns the inputs the object was built from.
fn program_object(
    sources: &Sources,
    object: &Path,
    build: Build,
) -> Result<crate::frontend::Inputs> {
    application_object(sources, object, build, None)
}

#[cfg_attr(feature = "profile", hotpath::measure)]
fn application_object(
    sources: &Sources,
    object: &Path,
    build: Build,
    package: Option<&crate::CompileOptions>,
) -> Result<crate::frontend::Inputs> {
    let started = std::time::Instant::now();
    // Builds that check cache hits recompile every function; they are tests
    // of the function cache.
    let cached = build
        .cache
        .clone()
        .filter(|_| !build.check_cache_hits && !build.functions_only)
        .and_then(|cache| {
            let settings = format!(
                "optimize {} cpu {} test hooks {} {} reloads {:?} {} coverage {} executable pruning {} package {}",
                build.optimize,
                build.cpu.name(),
                build.test_hooks,
                output::reject_wide_for_tests(),
                reload_rewrites(),
                std::env::var_os("PLENTY_REGALLOC_CHECKER").is_some(),
                build.coverage,
                build.prune_user,
                package.is_some()
            );
            Some((cache, ProgramKey::new(&sources.identity()?, &settings)))
        });
    let script = matches!(sources, Sources::Graph { script: true, .. });
    let mut seen = script;
    if let Some((cache, key)) = &cached {
        match cache.load_program(key, |inputs| sources.current(inputs), object)? {
            Lookup::Hit(inputs) => return Ok(inputs),
            Lookup::Miss { seen: before } => seen = before || script,
        }
    }
    if let Sources::Graph {
        entry,
        script: true,
        ..
    } = sources
    {
        eprintln!(" Compiling {}", entry.display());
    }
    let mut heap = Heap::default();
    let program = sources.compile(&mut heap)?;
    if let Some(options) = package
        && let Some(backend) = crate::toolchain::gui::Backend::selected(&program.inputs)?
    {
        let interface = executable_exports::checked_interface(
            backend.exports(),
            &program,
            options,
            build.test_hooks,
        )?;
        emit_object(
            program.ops,
            &heap,
            object,
            Some(program.returns_status),
            &program.exports,
            Some(&interface),
            build,
        )?;
    } else {
        sources.check_program(&program)?;
        compile_to_object(program.ops, &heap, object, program.returns_status, build)?;
    }
    if let Some((cache, key)) = &cached {
        cache.store_program(key, &program.inputs, object, started.elapsed(), seen);
    }
    Ok(program.inputs)
}

/// Link the application object at `obj_path` with the runtime, and the fuzz
/// driver or test hooks the options ask for, in `workspace`.
fn link_object(
    workspace: &tempfile::TempDir,
    obj_path: &Path,
    output: &Path,
    options: &crate::CompileOptions,
    test_hooks: bool,
) -> Result<()> {
    if !cfg!(target_os = "linux") && (test_hooks || options.fuzz.is_some()) {
        return Err("test fault injection and fuzzing require a Linux host".into());
    }
    let rt_path = workspace.path().join("libplenty_runtime.a");
    let cache_dir = options.cache.directory();
    let runtime = crate::toolchain::RuntimeInput::bundled(
        &rt_path,
        "libplenty_runtime.a",
        RUNTIME_ARCHIVE,
        RUNTIME_ARCHIVE_SHA256,
        cache_dir.as_deref(),
    );
    // Fuzz and `plenty test` executables are run and debugged where they are
    // built, never shipped, so they keep their symbols.
    let unstripped;
    let options = if (options.fuzz.is_some() || test_hooks) && options.strip {
        unstripped = crate::CompileOptions {
            strip: false,
            ..options.clone()
        };
        &unstripped
    } else {
        options
    };
    if let Some(libfuzzer) = &options.fuzz {
        let driver = workspace.path().join("plenty_fuzz_driver.o");
        std::fs::write(&driver, FUZZ_DRIVER)?;
        let mut inputs = vec![
            driver.into_os_string(),
            "-Wl,--wrap=main".into(),
            libfuzzer.clone().into_os_string(),
        ];
        // libFuzzer's `memcmp` and `strcmp` interceptors report the strings
        // compared to it, so it can try them, when its build has them.
        if let Some(interceptors) = fuzz_interceptors(libfuzzer) {
            inputs.push(interceptors.into_os_string());
        }
        inputs.push("-lstdc++".into());
        return crate::toolchain::link(
            obj_path,
            runtime,
            RUNTIME_LINK_ARGS,
            output,
            options,
            &inputs,
            &[],
        );
    }
    if !test_hooks {
        return crate::toolchain::link(
            obj_path,
            runtime,
            RUNTIME_LINK_ARGS,
            output,
            options,
            &[],
            &[],
        );
    }
    let hooks = workspace.path().join("plenty_test_hooks.o");
    std::fs::write(&hooks, TEST_HOOKS)?;
    crate::toolchain::link(
        obj_path,
        runtime,
        RUNTIME_LINK_ARGS,
        output,
        options,
        &[hooks.into_os_string(), TEST_HOOK_WRAPS.into()],
        &[],
    )
}

/// Code generation choices that do not change the program's meaning.
#[derive(Clone, Default)]
struct Build {
    external: Option<external::Backend>,
    /// Temporary executable objects omit unreachable user functions.
    /// Inspectable objects, libraries and dumps preserve all user definitions.
    prune_user: bool,
    #[cfg(test)]
    target: Option<&'static str>,
    /// Ask Cranelift to optimize for speed.
    optimize: bool,
    /// The CPU level of every function except the entry trampoline.
    cpu: crate::CpuLevel,
    /// Lower std's `__test_fault` to the explicitly enabled hook object.
    test_hooks: bool,
    /// Attribute native allocations and text copies to Plenty source positions.
    application_profile: bool,
    /// Count each block's runs for libFuzzer ([`coverage`]).
    coverage: bool,
    /// Reuse compiled functions from here, and add this build's to it.
    cache: Option<Arc<Cache>>,
    /// Never reuse or record a whole program's object.
    functions_only: bool,
    /// Compile every cached function again and assert the code matches
    /// (Cranelift's `enable_incremental_compilation_cache_checks`). Only
    /// tests set it: the flag is part of the cache key, so these builds use
    /// entries of their own.
    check_cache_hits: bool,
    /// Capture functions' text for `--dump`.
    dump: Option<DumpOptions>,
}

impl Build {
    fn new(options: &crate::CompileOptions, test_hooks: bool) -> Self {
        Self {
            external: None,
            optimize: options.optimize,
            cpu: options.cpu,
            prune_user: false,
            #[cfg(test)]
            target: None,
            test_hooks,
            application_profile: false,
            coverage: options.fuzz.is_some(),
            cache: Cache::open(&options.cache),
            functions_only: !options.program_cache,
            check_cache_hits: false,
            dump: None,
        }
    }

    fn targets(&self, opt_level: &str) -> Result<output::Targets> {
        let check = self.check_cache_hits;
        // The entry trampoline runs before the CPU check, so it is baseline
        // code. Baseline builds have no trampoline.
        let above_baseline = self.cpu != crate::CpuLevel::Baseline;
        #[cfg(test)]
        if let Some(target) = self.target {
            let isa = |cpu, regalloc| level_isa(target, cpu, regalloc, opt_level, check);
            return Ok(output::Targets {
                ordinary: isa(self.cpu, "backtracking")?,
                single_pass: isa(self.cpu, "single_pass")?,
                entry: if above_baseline {
                    Some(isa(crate::CpuLevel::Baseline, "backtracking")?)
                } else {
                    None
                },
            });
        }
        let isa = |cpu, regalloc| optimized_isa(cpu, regalloc, opt_level, check);
        Ok(output::Targets {
            ordinary: isa(self.cpu, "backtracking")?,
            single_pass: isa(self.cpu, "single_pass")?,
            entry: if above_baseline {
                Some(isa(crate::CpuLevel::Baseline, "backtracking")?)
            } else {
                None
            },
        })
    }

    fn for_executable(mut self) -> Self {
        // A linker's garbage collection runs too late for checked serialization:
        // an unreachable factory must not affect the executable's stack proof.
        self.prune_user = true;
        self
    }

    /// The default build with the cache the environment selects.
    fn from_environment() -> Self {
        Self {
            cache: Cache::open(&crate::cache::CacheMode::Environment),
            ..Self::default()
        }
    }
}

/// Print the cache counts when `--cache-stats` asks for them.
fn report_cache(options: &crate::CompileOptions, cache: Option<&Cache>) {
    if options.cache_stats {
        match cache {
            Some(cache) => eprintln!("{}", cache.stats()),
            None => eprintln!("compile cache: off"),
        }
    }
}

/// Failure injection for `plenty test` and `--test-hooks` builds, compiled from
/// `plenty-runtime/native/test_hooks.c`. Linked only into instrumented executables.
// Object packaging follows the same host boundary as target admission.
#[cfg(not(target_os = "linux"))]
const TEST_HOOKS: &[u8] = &[];
#[cfg(not(target_os = "linux"))]
const FUZZ_DRIVER: &[u8] = &[];
#[cfg(target_os = "linux")]
const TEST_HOOKS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/plenty_test_hooks.o"));
/// The libFuzzer entry of `--fuzz` executables, compiled from
/// `plenty-runtime/native/fuzz_driver.c`. Linked into no other executable.
#[cfg(target_os = "linux")]
const FUZZ_DRIVER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/plenty_fuzz_driver.o"));
/// Found beside the `--libfuzzer` archive, as clang installs them.
const FUZZ_INTERCEPTORS: &str = "libclang_rt.fuzzer_interceptors.a";

fn fuzz_interceptors(libfuzzer: &Path) -> Option<PathBuf> {
    let arch = libfuzzer
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("libclang_rt.fuzzer_no_main-"))
        .and_then(|name| name.strip_suffix(".a"));
    // Match the selected primary's naming convention. A generic fallback for
    // a suffixed primary could silently choose another installed target.
    let name = arch.map_or_else(
        || FUZZ_INTERCEPTORS.to_owned(),
        |arch| format!("libclang_rt.fuzzer_interceptors-{arch}.a"),
    );
    let path = libfuzzer.with_file_name(name);
    path.is_file().then_some(path)
}

/// The C library calls the hook object intercepts. Only references from the
/// program and runtime objects are redirected; the C library's own internal
/// calls are not.
const TEST_HOOK_WRAPS: &str = "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc,--wrap=posix_memalign,--wrap=open,--wrap=open64,--wrap=openat,--wrap=read,--wrap=write,--wrap=pread64,--wrap=pwrite64,--wrap=writev,--wrap=fsync,--wrap=ftruncate64";

/// Prebuilt for the compiler's target and embedded so an installed or relocated
/// Plenty binary never needs runtime source files, Cargo, or rustc at run time.
/// `static` (not `const`) guarantees a single `.rodata` copy across codegen units.
pub(crate) static RUNTIME_ARCHIVE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/libplenty_runtime.a"));
pub(crate) const RUNTIME_ARCHIVE_SHA256: &str = env!("PLENTY_RUNTIME_ARCHIVE_SHA256");
pub(crate) const RUNTIME_LINK_ARGS: &str =
    include_str!(concat!(env!("OUT_DIR"), "/runtime-link-args.txt"));

/// Emit an application object without invoking a linker. It exports
/// `plenty_main`; link exactly one application object with the matching runtime.
pub fn compile_source_to_object(source: &str, output: &Path) -> Result<()> {
    crate::validate_target(None)?;
    program_object(&Sources::Text(source), output, Build::from_environment()).map(drop)
}

/// Emit an application object, resolving absolute Plenty imports.
pub fn compile_file_to_object(path: &Path, output: &Path, root: Option<&Path>) -> Result<()> {
    compile_file_to_object_with_options(path, output, root, &crate::CompileOptions::default())
}

/// Emit an application object with the code generation options of
/// `options`; its linker settings are unused.
pub fn compile_file_to_object_with_options(
    path: &Path,
    output: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
) -> Result<()> {
    crate::validate_target(None)?;
    let _total = options.time_phase("build total");
    let sources = Sources::file(path, root)?;
    if options.executable_exports.is_some() {
        return executable_exports::compile(&sources, output, options, false, false).map(drop);
    }
    let build = Build::new(options, false);
    let cache = build.cache.clone();
    {
        let _timer = options.time_phase("object");
        program_object(&sources, output, build)?;
    }
    report_cache(options, cache.as_deref());
    Ok(())
}

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub use dump::{Dump, DumpOptions, DumpStage};

/// Compile the program at `path` and return the text `dump` asks for,
/// without writing an object or linking. Both caches are bypassed, so every
/// function is compiled, and the text does not depend on the cache or the
/// worker count.
pub fn dump_file(
    path: &Path,
    root: Option<&Path>,
    options: &crate::CompileOptions,
    dump: &DumpOptions,
) -> Result<Dump> {
    crate::validate_target(None)?;
    let sources = Sources::file(path, root)?;
    let mut heap = Heap::default();
    let program = sources.compile(&mut heap)?;
    program.check()?;
    dump_program(
        program.ops,
        &heap,
        program.returns_status,
        options.optimize,
        options.cpu,
        crate::parallel::workers(),
        dump,
    )
}

fn dump_program(
    ops: Vec<Op>,
    heap: &Heap,
    returns_status: bool,
    optimize: bool,
    cpu: crate::CpuLevel,
    workers: usize,
    dump: &DumpOptions,
) -> Result<Dump> {
    let build = Build {
        optimize,
        cpu,
        functions_only: true,
        dump: Some(dump.clone()),
        ..Build::default()
    };
    let mut out = object_module(ops, heap, Some(returns_status), &[], None, workers, build)?;
    let entries = std::mem::take(&mut out.dumped);
    Ok(out.dump.as_ref().expect("dump plan").finish(entries))
}

/// Lower `ops` to a native object file at `output`.
///
/// The object exports `plenty_main` (`() -> i32`) and one locally-linked
/// symbol per user-defined Plenty function, plus one read-only data
/// symbol per source-level string literal whose bytes come from `heap`.
/// Link the object with the packaged `plenty-runtime` archive to produce an
/// executable. With `returns_status`, the final `i32` operand is the process
/// status; unit entrypoints return zero on completion.
fn compile_to_object(
    ops: Vec<Op>,
    heap: &Heap,
    output: &Path,
    returns_status: bool,
    build: Build,
) -> Result<()> {
    emit_object(ops, heap, output, Some(returns_status), &[], None, build)
}

pub(crate) fn emit_library_object(
    ops: Vec<Op>,
    exports: &[crate::exports::Export],
    heap: &Heap,
    output: &Path,
    interface: &crate::exports::Interface,
    options: &crate::CompileOptions,
) -> Result<()> {
    crate::library::reject_cpu_level(options.cpu)?;
    let build = Build::new(options, false);
    let cache = build.cache.clone();
    emit_object(ops, heap, output, None, exports, Some(interface), build)?;
    report_cache(options, cache.as_deref());
    Ok(())
}

#[cfg_attr(feature = "profile", hotpath::measure)]
fn emit_object(
    ops: Vec<Op>,
    heap: &Heap,
    output: &Path,
    entry: Option<bool>,
    exports: &[crate::exports::Export],
    interface: Option<&crate::exports::Interface>,
    build: Build,
) -> Result<()> {
    let mut product = object_module(
        ops,
        heap,
        entry,
        exports,
        interface,
        crate::parallel::workers(),
        build,
    )?
    .finish()?;
    if let Some(interface) = interface {
        exports::protect_symbols(&mut product, exports, interface)?;
    }
    // Written section by section: the file's bytes are never all in memory
    // beside the sections (issue #54).
    let file = std::io::BufWriter::new(std::fs::File::create(output)?);
    product.object.write_stream(file)
}

/// The object's bytes are the same for every `workers` count and for every
/// state of the cache.
#[cfg(test)]
fn object_bytes(
    ops: Vec<Op>,
    heap: &Heap,
    entry: Option<bool>,
    exports: &[crate::exports::Export],
    interface: Option<&crate::exports::Interface>,
    workers: usize,
    build: Build,
) -> Result<Vec<u8>> {
    let module = object_module(ops, heap, entry, exports, interface, workers, build)?;
    Ok(module.finish()?.emit()?)
}

/// Every definition of the object, not yet serialized. Takes the program to
/// release each function's operations once its code is built, rather than hold
/// them all until the last function is (issue #54).
#[cfg_attr(feature = "profile", hotpath::measure)]
fn object_module(
    mut ops: Vec<Op>,
    heap: &Heap,
    entry: Option<bool>,
    exports: &[crate::exports::Export],
    interface: Option<&crate::exports::Interface>,
    workers: usize,
    build: Build,
) -> Result<Output> {
    let objects = crate::foreign::exported_objects(&ops);
    reachability::prune_for_emission(&mut ops, exports, build.prune_user);
    small_calls::substitute(&mut ops, build.optimize, workers);
    fixed_state::prepare(&mut ops, build.optimize);
    crate::tail_abi::prepare(&mut ops, workers);
    let opt_level = if build.optimize { "speed" } else { "none" };
    let targets = build.targets(opt_level)?;
    let mut out = Output::new(targets, build.cache.clone())?;
    out.coverage = build.coverage;

    let mut runtime = declare_runtime(&mut out.module, build.test_hooks)?;
    if build.application_profile {
        runtime.profile_swap = Some(application_profile::declare_swap(&mut out.module)?);
    }
    // Executable C callbacks are native-linker roots, not unconditional roots.
    // Reuse library helper checks: a startup check table would retain private
    // callback/destructor bodies even after their unused adapters are collected.
    if entry.is_some() && interface.is_none() && !build.coverage && build.external.is_none() {
        let table = out.declare_traps()?;
        let register = out
            .module
            .declare_function("plenty_traps_register", Linkage::Import, &{
                let mut sig = out.module.make_signature();
                sig.call_conv = crate::target::native_call_conv();
                sig.params.push(AbiParam::new(PTR_TY));
                sig
            })?;
        runtime.signal_traps = Some((register, table));
    }

    // Every symbol a body refers to by name is declared before any body is
    // built, so forward references and mutual recursion resolve, and the
    // threads building bodies only read the declarations.
    let providers = allocator_providers::declare_adapters(&ops, workers, &mut out.module)?;
    let lists = if providers.is_empty() {
        Default::default()
    } else {
        crate::selected_lists::SelectedLists::analyze(
            &ops,
            entry.is_some() && interface.is_none() && exports.is_empty(),
        )
    };
    if !providers.is_empty() {
        runtime.provider_effects = allocator_providers::selected_owners(&ops, &lists);
    }
    last_use::prepare(&mut ops, workers, runtime.provider_effects);
    let mut user_fns: HashMap<String, UserFn> = HashMap::default();
    let mut bodies = Vec::new();
    collect_user_fns(&ops, &mut out.module, &mut user_fns, &mut bodies)?;
    let protected = serial_stack::Budgets::protected_names(&ops);
    out.external = build
        .external
        .map(|backend| external::Module::new(backend, !protected.is_empty()));
    out.serial_stack.requests = Arc::clone(&runtime.serial_stack_budgets);
    for name in &protected {
        out.address_taken(user_fns[name].id);
    }
    crate::threading::walk(&ops, &mut |op| {
        if !protected.is_empty()
            && let Op::DefineFn(name, function) = op
            && let Some(display) = &function.origins.display
            && let Some(user_fn) = user_fns.get(name)
        {
            out.serial_stack
                .display_names
                .insert(user_fn.id, Arc::clone(display));
        }
        if let Op::FunctionAddress(name, _) = op
            && let Some(function) = user_fns.get(name)
        {
            out.address_taken(function.id);
        }
    });
    sites::mark_context_preserving(&bodies, &mut user_fns, runtime.provider_effects);
    if build.optimize {
        leaf_calls::prepare(&bodies, &mut user_fns);
        for name in &protected {
            user_fns.get_mut(name).unwrap().inline = None;
        }
        inline_calls::prepare(&bodies, &mut user_fns);
        for name in &protected {
            user_fns.get_mut(name).unwrap().inline_body = None;
        }
        scan_simd::prepare(&bodies, &mut user_fns);
        portable_simd::prepare(&bodies, &mut user_fns);
    }
    runtime.type_hooks = user_fns
        .iter()
        .filter_map(|(name, f)| Some((name.clone(), f.callback?)))
        .collect();
    for &hook in runtime.type_hooks.values() {
        out.root_traps(hook);
    }
    runtime.standard_calls = user_fns.values().any(|f| f.standard_library);
    let threads = threads::declare_adapters(&ops, workers, &mut out.module, &mut runtime)?;
    let executors =
        executors::declare_adapters(&ops, workers, &mut out.module, &mut runtime.thread_adapters)?;
    let sorts =
        sorting::declare_adapters(&ops, workers, &mut out.module, &mut runtime.sort_adapters)?;
    let formats =
        formatting::declare_adapters(&ops, workers, &mut out.module, &mut runtime.format_hooks)?;
    let box_releasers = box_release::declare_adapters(
        &ops,
        workers,
        &mut out.module,
        &mut runtime.box_releasers,
        runtime.provider_effects,
    )?;
    out.serial_stack.prepare(
        &bodies,
        &user_fns,
        &protected,
        &box_releasers,
        serial_stack::Providers {
            effects: runtime.provider_effects,
            lists: &lists,
            adapters: &providers,
            system_blocks: !protected.is_empty()
                && !providers.is_empty()
                && entry.is_some()
                && interface.is_none()
                && exports.is_empty()
                && serial_origins::system_blocks(&ops),
        },
    );
    let runtime = runtime;
    // `bodies` is in declaration order, as `FuncId`s are. The map's own order
    // changes from run to run, which would make the object differ between
    // identical builds.
    for (name, _) in &bodies {
        let decl = user_fns.get_mut(name).unwrap();
        if decl.generator.is_some() {
            decl.frame_mask = Some(generators::declare_frame_mask(
                name,
                decl,
                &mut out.module,
                &runtime,
            )?);
        }
    }
    exports::declare(exports, &mut out.module)?;
    export_objects::define(&objects, &mut out.module)?;
    // Above the baseline, the exported `plenty_main` is a baseline trampoline
    // that checks the running CPU and then calls the program's entry, so no
    // instruction of the level runs on a CPU without it (issue #962).
    let checked_entry = entry.is_some() && build.cpu != crate::CpuLevel::Baseline;
    let main_id = match entry {
        Some(_) => Some(out.module.declare_function(
            if checked_entry {
                "__plenty_main"
            } else {
                "plenty_main"
            },
            if checked_entry {
                Linkage::Local
            } else {
                Linkage::Export
            },
            &main_signature(),
        )?),
        None => None,
    };

    // One read-only data symbol per source string literal, collected from
    // every `PushStr` or `Pattern::Str`. The compiler's string pool is the
    // source of truth for the literal bytes.
    let str_data = declare_str_data(&ops, heap, &mut out.module)?;
    let mut dump = build.dump.as_ref().map(|options| {
        dump::Plan::new(
            options,
            build.optimize,
            &ops,
            &user_fns,
            &out.module,
            heap,
            &str_data,
        )
    });

    // From here `bodies` alone holds the top-level functions' operations, so
    // each function's are released once its job is built, rather than held
    // until the last function is (issue #54). Top-level `DefineFn`s are
    // no-ops in `plenty_main`.
    ops.retain(|op| !matches!(op, Op::DefineFn(..)));
    if let (Some(plan), Some(id)) = (&mut dump, main_id) {
        plan.set_entry_ops(id, &ops, heap);
    }
    out.dump = dump.map(Arc::new);
    // Optimized builds lower these functions where they are called, so their
    // own bodies are built only if something still refers to them.
    let mut bodies = bodies;
    let deferred = inline_calls::Deferred::take(
        &mut bodies,
        &user_fns,
        exports,
        build.optimize && out.dump.is_none() && build.external.is_none(),
    );
    let mut jobs: Vec<Job> = threads
        .into_iter()
        .chain(
            executors
                .into_iter()
                .map(|(job, id)| Job::Executor(job, id)),
        )
        .chain(
            providers
                .into_iter()
                .map(|(p, allocate, id)| Job::AllocatorProvider(p, allocate, id)),
        )
        .chain(sorts.into_iter().map(|(sort, id)| Job::Sort(sort, id)))
        .chain(formats.into_iter().map(|(hook, id)| Job::Format(hook, id)))
        .chain(
            box_releasers
                .into_iter()
                .map(|(content, id)| Job::BoxRelease(content, id)),
        )
        .chain(
            bodies
                .into_iter()
                .map(|(name, body)| Job::Function(name, body)),
        )
        .collect();
    if let (Some(returns_status), Some(id)) = (entry, main_id) {
        jobs.push(Job::Main(ops, returns_status, id));
    }
    let (fns, str_data) = (&user_fns, &str_data);
    let build_job = |job, worker: &mut Worker| {
        let runtime = &runtime;
        match job {
            Job::AllocatorProvider(p, allocate, id) => {
                allocator_providers::build_adapter(&p, allocate, id, fns, str_data, runtime, worker)
            }
            Job::BlockingEntry(name, id) => threads::build_blocking_entry(&name, id, fns, worker),
            Job::Thread(task, id) => {
                threads::build_adapter(&task, id, fns, str_data, runtime, worker)
            }
            Job::Executor(job, id) => {
                executors::build_adapter(&job, id, fns, str_data, runtime, worker)
            }
            Job::Sort(sort, id) => {
                sorting::build_adapter(&sort, id, fns, str_data, runtime, worker)
            }
            Job::Format(hook, id) => {
                formatting::build_adapter(&hook, id, fns, str_data, runtime, worker)
            }
            Job::BoxRelease(content, id) => {
                box_release::build_adapter(&content, id, fns, str_data, runtime, worker)
            }
            Job::Function(name, body) => {
                build_user_function(&name, &body, fns, str_data, runtime, worker)
            }
            Job::Main(ops, returns_status, id) => {
                build_main(&ops, returns_status, id, fns, str_data, runtime, worker)
            }
        }
    };
    out.build(jobs, workers, &runtime, build_job)?;
    deferred.finish(&mut out, workers, &runtime, fns, &build_job)?;
    exports::emit(exports, interface, &user_fns, &runtime, &mut out)?;
    box_release::define_destroy_entries(&runtime, &mut out)?;
    if let (true, Some(body)) = (checked_entry, main_id) {
        define_cpu_entry(&mut out, body, build.cpu)?;
    }
    Ok(out)
}

/// `plenty_main` for a program above the baseline CPU level: call the
/// runtime's `plenty_rt_require_cpu(level)`, which exits unless the running
/// CPU has the level, then return the program entry `body`'s status. Compiled
/// with the baseline ISA ([`Output::define_entry`]).
fn define_cpu_entry(out: &mut Output, body: FuncId, cpu: crate::CpuLevel) -> Result<()> {
    let module = &mut out.module;
    let mut require = module.make_signature();
    require.call_conv = crate::target::native_call_conv();
    require.params.push(AbiParam::new(types::I64));
    let require = module.declare_function("plenty_rt_require_cpu", Linkage::Import, &require)?;
    let id = module.declare_function("plenty_main", Linkage::Export, &main_signature())?;
    let mut func =
        Function::with_name_signature(UserFuncName::user(0, id.as_u32()), main_signature());
    let mut b = FunctionBuilder::new(&mut func, &mut out.builder);
    let block = b.create_block();
    b.switch_to_block(block);
    b.seal_block(block);
    let require = module.declare_func_in_func(require, b.func);
    let level = b.ins().iconst(types::I64, cpu.code());
    b.ins().call(require, &[level]);
    let body = module.declare_func_in_func(body, b.func);
    let call = b.ins().call(body, &[]);
    let status = b.inst_results(call)[0];
    b.ins().return_(&[status]);
    b.finalize(FRONTEND);
    out.define_entry(id, func)
}

/// Functions built together on one thread, in the order they are placed in
/// the object.
enum Job {
    AllocatorProvider(Arc<crate::threading::AllocatorProvider>, bool, FuncId),
    Thread(Arc<crate::threading::Task>, FuncId),
    BlockingEntry(String, FuncId),
    Executor(Arc<crate::executor::Job>, FuncId),
    Sort(Arc<crate::collection::KeySort>, FuncId),
    Format(crate::collection::FormatHook, FuncId),
    /// A box content type's compiled release; see [`box_release`].
    BoxRelease(Ty, FuncId),
    /// A user function, with its drop callback or, for a generator, its
    /// resume function.
    Function(String, Arc<[Op]>),
    Main(Vec<Op>, bool, FuncId),
}

/// The unoptimized baseline ISA used by backend unit tests.
#[cfg(test)]
fn host_isa() -> Result<std::sync::Arc<dyn cranelift_codegen::isa::TargetIsa>> {
    target_isa("backtracking")
}

#[cfg(test)]
fn target_isa(
    regalloc_algorithm: &str,
) -> Result<std::sync::Arc<dyn cranelift_codegen::isa::TargetIsa>> {
    optimized_isa(crate::CpuLevel::Baseline, regalloc_algorithm, "none", false)
}

/// C ABI for a repr(C) struct containing two machine words. On Windows x64
/// the caller supplies the result address before the ordinary arguments.
fn native_pair_signature(conv: CallConv, params: &[types::Type]) -> Signature {
    let mut sig = Signature::new(conv);
    if conv == CallConv::WindowsFastcall {
        sig.params.push(AbiParam::new(PTR_TY));
    } else {
        sig.returns.extend([AbiParam::new(types::I64); 2]);
    }
    sig.params.extend(params.iter().copied().map(AbiParam::new));
    sig
}

/// Build the target's baseline ISA without inspecting the running CPU.
/// On x86-64 this is the original SSE2 baseline, not host-specific extensions.
/// `opt_level` is `none` for debug builds, which favor compilation speed, and
/// `speed` for release builds. Language checks are part of the IR, so both
/// levels keep identical semantics.
fn optimized_isa(
    cpu: crate::CpuLevel,
    regalloc_algorithm: &str,
    opt_level: &str,
    check_cache_hits: bool,
) -> Result<std::sync::Arc<dyn cranelift_codegen::isa::TargetIsa>> {
    crate::validate_target(None)?;
    let compiler_target = crate::target::compiler_host();
    let isa = level_isa(
        compiler_target,
        cpu,
        regalloc_algorithm,
        opt_level,
        check_cache_hits,
    )?;
    if isa.triple().to_string() != crate::native_target() || isa.pointer_type() != PTR_TY {
        return Err(
            "native ISA does not match the packaged runtime's target and 64-bit pointer ABI".into(),
        );
    }
    Ok(isa)
}

/// The baseline ISA for `triple`, for tests that build objects directly.
#[cfg(test)]
pub(crate) fn baseline_isa(
    triple: &str,
    regalloc_algorithm: &str,
    opt_level: &str,
    check_cache_hits: bool,
) -> Result<std::sync::Arc<dyn cranelift_codegen::isa::TargetIsa>> {
    level_isa(
        triple,
        crate::CpuLevel::Baseline,
        regalloc_algorithm,
        opt_level,
        check_cache_hits,
    )
}

/// The ISA for `triple` at CPU level `cpu`, never inspecting the running CPU.
/// Which of Cranelift's two rewrites of spill reloads run after register
/// allocation: reading a spill slot as a memory operand, and forwarding a
/// value a register still holds (issue #930). Both run unless
/// `PLENTY_RELOAD_FOLD`, an undocumented switch for comparing generated code,
/// is `off`, `operands` or `forwarding`; the last two keep one rewrite.
/// `PLENTY_REGALLOC_CHECKER` likewise turns on regalloc2's checker and the
/// check of these rewrites, which debug builds of the compiler always run.
/// Both variables are part of every cache key: the function cache hashes the
/// flags and the program cache names the rewrites.
pub(crate) fn reload_rewrites() -> (bool, bool) {
    static SET: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    *SET.get_or_init(|| {
        match std::env::var_os("PLENTY_RELOAD_FOLD")
            .as_deref()
            .and_then(|value| value.to_str())
        {
            Some("off") => (false, false),
            Some("operands") => (true, false),
            Some("forwarding") => (false, true),
            _ => (true, true),
        }
    })
}

pub(crate) fn level_isa(
    triple: &str,
    cpu: crate::CpuLevel,
    regalloc_algorithm: &str,
    opt_level: &str,
    check_cache_hits: bool,
) -> Result<std::sync::Arc<dyn cranelift_codegen::isa::TargetIsa>> {
    crate::target::target_description(triple).ok_or("unsupported native target")?;
    cpu.validate_for(triple)?;
    let mut flags = settings::builder();
    flags.set("regalloc_algorithm", regalloc_algorithm)?;
    flags.set("opt_level", opt_level)?;
    if check_cache_hits {
        flags.set("enable_incremental_compilation_cache_checks", "true")?;
    }
    // `is_pic` so the object can be linked into a position-independent
    // executable, which is what every modern Linux/macOS toolchain
    // produces by default. Runtime calls and local data still avoid the GOT
    // (`symbols::runtime_colocated`, `relax`).
    flags.set("is_pic", "true")?;
    flags.set("enable_llvm_abi_extensions", "true")?;
    // Frame pointers must be preserved for `return_call` emission on
    // x86_64: the backend hooks the tail-call stack-arg fixup off the
    // frame-pointer prologue/epilogue. Without this, lowering any
    // Plenty TailCall panics inside Cranelift with "the current
    // implementation relies on [frame pointers] being present".
    flags.set("preserve_frame_pointers", "true")?;
    // A frame larger than a page touches each page it spans, so it cannot
    // step over a thread's one-page guard into the mapping below. The runtime
    // reports the resulting fault as a stack overflow.
    flags.set("enable_probestack", "true")?;
    flags.set("probestack_strategy", "inline")?;
    // Both rewrites default to off in the fork, so each embedder opts in.
    // They need 16-byte-aligned spill slots for the SSE forms, which the
    // `tail` convention of Plenty functions and the host C convention of the
    // runtime boundary both give (issue #930).
    let (fold, forward) = reload_rewrites();
    flags.set("regalloc_fold_reloads", if fold { "true" } else { "false" })?;
    flags.set(
        "regalloc_forward_spills",
        if forward { "true" } else { "false" },
    )?;
    if std::env::var_os("PLENTY_REGALLOC_CHECKER").is_some() {
        flags.set("regalloc_checker", "true")?;
    }
    // The verifier checks the IR this compiler builds, not the user's program,
    // and costs about a fifth of emission (issue #55). Debug builds, which run
    // the tests, keep it.
    flags.set(
        "enable_verifier",
        if cfg!(debug_assertions) {
            "true"
        } else {
            "false"
        },
    )?;
    // An explicit lookup leaves optional CPU features disabled unless the
    // level names them. Cranelift never fuses a multiply and an add: it emits
    // FMA only for an explicit `fma` instruction, which Plenty never builds,
    // so `has_fma` changes no result (tests/test_cpu_levels.rs).
    let mut isa_builder = cranelift_codegen::isa::lookup(
        triple
            .parse()
            .map_err(|error: target_lexicon::ParseError| error.to_string())?,
    )?;
    for flag in cpu.isa_flags() {
        isa_builder.enable(flag)?;
    }
    Ok(isa_builder.finish(settings::Flags::new(flags))?)
}

/// Handles for every runtime helper the lowerer can call. We declare
/// them all up-front so each call site is just `module.declare_func_in_func`
/// plus an `ins().call`.
struct Runtime {
    actor_budgets: bool,
    serial_stack_budgets: std::sync::Arc<std::sync::Mutex<HashMap<(FuncId, FuncId), DataId>>>,
    serial_stack_ready: FuncId,
    standard_calls: bool,
    provider_effects: ProviderEffects,
    monotonic: FuncId,
    bytes_find: FuncId,
    caller_enter: FuncId,
    caller_leave: FuncId,
    thread_start: FuncId,
    thread_join: FuncId,
    /// The contended and waiting paths of a `Mutex`; see
    /// plenty-runtime/src/mutex.rs.
    mutex_lock_slow: FuncId,
    mutex_try_lock: FuncId,
    mutex_release: FuncId,
    mutex_wait: FuncId,
    thread_adapters: HashMap<String, FuncId>,
    /// Type metadata declared so far. Only the thread placing code in the
    /// object declares symbols; the lock lets threads building IR share the
    /// rest of `Runtime`.
    type_data: std::sync::Mutex<HashMap<Ty, DataId>>,
    protocol_tables: std::sync::Mutex<HashMap<Vec<FuncId>, DataId>>,
    /// Functions that placed code or data refers to; see
    /// [`inline_calls::Deferred`].
    referenced: std::sync::Mutex<crate::hash::HashSet<FuncId>>,
    /// `__del__` adapters by method name, linked into class descriptors.
    type_hooks: HashMap<String, FuncId>,
    /// Compiled releases of box content by content type, linked into box
    /// descriptors; see [`box_release`].
    box_releasers: HashMap<Ty, FuncId>,
    /// Box destroy entries declared with their box descriptors and not yet
    /// built; see [`box_release::declare_destroy_entry`].
    box_destroyers: std::sync::Mutex<Vec<(FuncId, DataId)>>,
    ffi_errno: FuncId,
    list_len: FuncId,
    /// `plenty_list_rows(list) -> first row address` and
    /// `plenty_list_row_bytes(list) -> row size`, for borrowed iteration.
    list_rows: FuncId,
    list_row_bytes: FuncId,
    list_scalar_get: FuncId,
    /// `plenty_list_sort_by(list, comparator, environment, descending)`.
    list_sort_by: FuncId,
    /// `plenty_list_sort_stable_by(list, comparator, environment, descending)
    /// -> high word of Result[(), AllocError]`.
    list_sort_stable_by: FuncId,
    /// `plenty_order_compare(a_low, a_high, b_low, b_high, descriptor) -> i64`.
    order_compare: FuncId,
    /// `plenty_key_hash(low, high, descriptor) -> u64`.
    key_hash: FuncId,
    /// `plenty_key_equal(a_low, a_high, b_low, b_high, descriptor) -> bool`.
    key_equal: FuncId,
    /// `plenty_order_partial(a_low, a_high, b_low, b_high, descriptor) -> i64`:
    /// the tuple operator order, with 2 for unordered.
    order_partial: FuncId,
    /// `plenty_view_equal(a_rows, a_len, b_rows, b_len, descriptor) -> bool`.
    view_equal: FuncId,
    /// `plenty_view_swap(first_row, second_row, descriptor)`, for rows of
    /// non-scalar views whose indices were already checked.
    view_swap: FuncId,
    /// `plenty_view_sort(rows, count, descending, descriptor)` (issue #886).
    view_sort: FuncId,
    /// `plenty_view_sort_by(rows, count, comparator, environment,
    /// descending, descriptor)`, a view's `list_sort_by`.
    view_sort_by: FuncId,
    /// `plenty_view_sort_stable_by(...)`, as `view_sort_by`, returning the
    /// high word of `Result[(), AllocError]`.
    view_sort_stable_by: FuncId,
    view_sort_stable_in: FuncId,
    /// `plenty_byte_view_rows(owner) -> first byte address`, for a read-only
    /// cache of a byte buffer.
    byte_view_rows: FuncId,
    /// The writable address for a cache that serves a write.
    byte_view_rows_mut: FuncId,
    /// `plenty_byte_view(owner) -> (first byte address, byte count)`, for
    /// shared slice views of a buffer or `bytes` literal.
    byte_view: FuncId,
    /// The corresponding writable address and count for a buffer.
    byte_view_mut: FuncId,
    /// `plenty_bytes_to_text(address, count) -> the two words of
    /// Result[Option[str], AllocError]`.
    bytes_to_text: FuncId,
    /// `plenty_dict_get_or_insert(dictionary, key, value) -> (low, high)`:
    /// the dispatcher's result words for `dict.get_or_insert`.
    dict_get_or_insert: FuncId,
    /// `plenty_dict_get_or_insert_bytes(dictionary, address, count, value)`:
    /// the result words of `dict[str, V].get_or_insert_bytes` (issue #949).
    dict_get_or_insert_bytes: FuncId,
    /// `plenty_dict_get_or_insert_text(dictionary, key word, value)`: the
    /// same for a `str` key and a value type that is not affine.
    dict_get_or_insert_text: FuncId,
    /// Narrow byte and text queries on a borrowed owner (issue #364); see
    /// `CollectionCodegen::narrow_query`.
    copy_inline_payload: FuncId,
    bytes_len: FuncId,
    bytes_get: FuncId,
    bytes_set: FuncId,
    bytes_item: FuncId,
    bytes_set_item: FuncId,
    /// `plenty_bytes_push(owner, byte) -> high word of Result[(), AllocError]`.
    bytes_push: FuncId,
    /// `plenty_bytes_push_within(owner, byte, limit) -> 1 if pushed, else 0`.
    bytes_push_within: FuncId,
    text_len: FuncId,
    text_byte_len: FuncId,
    text_is_ascii: FuncId,
    text_at: FuncId,
    text_ord: FuncId,
    text_starts_with: FuncId,
    text_ends_with: FuncId,
    text_find: FuncId,
    text_rfind: FuncId,
    text_count: FuncId,
    byte_str_item: FuncId,
    text_at_byte: FuncId,
    text_next_byte: FuncId,
    text_prev_byte: FuncId,
    text_ascii_equal_folded: FuncId,
    text_find_in: FuncId,
    text_view_find_in: FuncId,
    bytes_find_table: FuncId,
    /// Generated key-sort comparators, by adapter name.
    sort_adapters: HashMap<String, FuncId>,
    /// Formatting adapters, by type and whether they call `display` rather
    /// than `debug`; the type metadata links them.
    format_hooks: HashMap<(Ty, crate::collection::HookMode), FuncId>,
    channel: FuncId,
    control: FuncId,
    executor: FuncId,
    retain: FuncId,
    release: FuncId,
    generator_init: FuncId,
    generator_finish: FuncId,
    /// `plenty_concat(*const u8, *const u8) -> *const u8` — c.4.
    concat: FuncId,
    /// `plenty_str_eq(*const u8, *const u8) -> i8` — c.4.
    str_eq: FuncId,
    /// `plenty_str_match(text, table, len) -> u64` (issue #565): binary search
    /// of a sorted literal table, for large string matches.
    str_match: FuncId,
    /// `plenty_trap_overflow(site) -> !` — prints `error: integer overflow`
    /// with the site's position to stderr and `exit(1)`s. The lowerer calls
    /// this from the overflow branch of every checked arithmetic op.
    trap_overflow: FuncId,
    trap_arithmetic_overflow: FuncId,
    /// `plenty_trap_shift(site) -> !` — prints `error: shift count outside
    /// integer width` with the site's position to stderr and `exit(1)`s.
    trap_shift: FuncId,
    /// `plenty_trap_div_zero(site) -> !` — prints `error: division by zero`
    /// with the site's position to stderr and `exit(1)`s. Called from the
    /// zero-check branch of the `Div` lowering.
    trap_div_zero: FuncId,
    /// `plenty_trap_unwrap(site, option) -> !` — prints `error: unwrap on
    /// Nothing` or `error: unwrap on Err` with the site's position to stderr
    /// and `exit(1)`s.
    trap_unwrap: FuncId,
    /// `plenty_trap_cast_range(site) -> !` — prints `error: integer cast out
    /// of range` with the site's position to stderr and `exit(1)`s. Called
    /// from the range-check branch of a bare numeric cast.
    trap_cast_range: FuncId,
    trap_clist_index: FuncId,
    /// `plenty_trap_list_index(&[index, length], site) -> !`: an inline scalar
    /// list row index out of bounds.
    trap_list_index: FuncId,
    /// `plenty_trap_message(text, site) -> !`: std's `__trap(message)`.
    trap_message: FuncId,
    /// In an executable whose failed checks trap ([`traps`]):
    /// `plenty_traps_register(table)` and the object's check table. `None`
    /// keeps the helper calls.
    signal_traps: Option<(FuncId, DataId)>,
    profile_swap: Option<FuncId>,
    /// `plenty_contains(*const u8 haystack, *const u8 needle) -> i8` —
    /// returns 1 if `needle` is a byte-substring of `haystack`, 0
    /// otherwise. Both inputs are borrowed counted strings.
    contains: FuncId,
    /// `plenty_write_caller_location() -> i8`, behind std's
    /// `__caller_location`.
    caller_location: FuncId,
    /// `plenty_test_fault(kind, count, code) -> i8`, defined only by the hook
    /// object that `plenty test` links; absent from every other build, where
    /// std's `__test_fault` is the constant false.
    test_fault: Option<FuncId>,
    /// `plenty_actor_heap(op, argument) -> i64`, behind std's `__actor_heap`.
    actor_heap: FuncId,
}

fn declare_runtime(module: &mut ObjectModule, test_hooks: bool) -> Result<Runtime> {
    fn one_arg(module: &mut ObjectModule, name: &str, arg: types::Type) -> Result<FuncId> {
        let mut sig = module.make_signature();
        sig.call_conv = crate::target::native_call_conv();
        sig.params.push(AbiParam::new(arg));
        Ok(module.declare_function(name, Linkage::Import, &sig)?)
    }
    fn two_args_one_return(
        module: &mut ObjectModule,
        name: &str,
        a: types::Type,
        b: types::Type,
        ret: types::Type,
    ) -> Result<FuncId> {
        let mut sig = module.make_signature();
        sig.call_conv = crate::target::native_call_conv();
        sig.params.push(AbiParam::new(a));
        sig.params.push(AbiParam::new(b));
        sig.returns.push(AbiParam::new(ret));
        Ok(module.declare_function(name, Linkage::Import, &sig)?)
    }
    fn helper(
        module: &mut ObjectModule,
        name: &str,
        params: &[types::Type],
        ret: Option<types::Type>,
    ) -> Result<FuncId> {
        let mut sig = module.make_signature();
        sig.call_conv = crate::target::native_call_conv();
        sig.params
            .extend(params.iter().map(|ty| AbiParam::new(*ty)));
        sig.returns.extend(ret.map(AbiParam::new));
        Ok(module.declare_function(name, Linkage::Import, &sig)?)
    }
    fn pair_helper(
        module: &mut ObjectModule,
        name: &str,
        params: &[types::Type],
    ) -> Result<FuncId> {
        let sig = native_pair_signature(module.isa().default_call_conv(), params);
        Ok(module.declare_function(name, Linkage::Import, &sig)?)
    }
    Ok(Runtime {
        actor_budgets: false,
        serial_stack_budgets: Default::default(),
        serial_stack_ready: helper(
            module,
            "plenty_serial_stack_ready",
            &[types::I64],
            Some(types::I8),
        )?,
        standard_calls: false,
        provider_effects: ProviderEffects::default(),
        monotonic: helper(module, "plenty_monotonic", &[], Some(types::I64))?,
        bytes_find: helper(
            module,
            "plenty_bytes_find",
            &[PTR_TY, types::I64, types::I64],
            Some(types::I64),
        )?,
        caller_enter: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.push(AbiParam::new(PTR_TY));
            sig.returns.push(AbiParam::new(PTR_TY));
            module.declare_function("plenty_caller_enter", Linkage::Import, &sig)?
        },
        caller_leave: one_arg(module, "plenty_caller_leave", PTR_TY)?,
        control: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([
                AbiParam::new(types::I64),
                AbiParam::new(PTR_TY),
                AbiParam::new(PTR_TY),
            ]);
            module.declare_function("plenty_control", Linkage::Import, &sig)?
        },
        executor: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([
                AbiParam::new(types::I64),
                AbiParam::new(PTR_TY),
                AbiParam::new(PTR_TY),
                AbiParam::new(PTR_TY),
            ]);
            module.declare_function("plenty_executor", Linkage::Import, &sig)?
        },
        channel: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([
                AbiParam::new(types::I64),
                AbiParam::new(PTR_TY),
                AbiParam::new(PTR_TY),
                AbiParam::new(PTR_TY),
            ]);
            module.declare_function("plenty_channel", Linkage::Import, &sig)?
        },
        thread_start: two_args_one_return(
            module,
            "plenty_scoped_start",
            PTR_TY,
            PTR_TY,
            types::I32,
        )?,
        thread_join: one_arg(module, "plenty_thread_join", PTR_TY)?,
        mutex_lock_slow: one_arg(module, "plenty_mutex_lock_slow", PTR_TY)?,
        mutex_try_lock: helper(module, "plenty_mutex_try_lock", &[PTR_TY], Some(types::I8))?,
        mutex_release: helper(
            module,
            "plenty_mutex_release",
            &[PTR_TY, PTR_TY, types::I32],
            None,
        )?,
        mutex_wait: helper(
            module,
            "plenty_mutex_wait",
            &[PTR_TY, PTR_TY, types::I64],
            Some(types::I8),
        )?,
        thread_adapters: Default::default(),
        generator_init: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([AbiParam::new(types::I64); 6]);
            module.declare_function("plenty_generator_init", Linkage::Import, &sig)?
        },
        generator_finish: one_arg(module, "plenty_generator_finish", PTR_TY)?,
        type_data: Default::default(),
        protocol_tables: Default::default(),
        referenced: Default::default(),
        type_hooks: HashMap::default(),
        box_releasers: HashMap::default(),
        box_destroyers: Default::default(),
        retain: one_arg(module, "plenty_retain", PTR_TY)?,
        release: one_arg(module, "plenty_release", PTR_TY)?,
        ffi_errno: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.returns.push(AbiParam::new(types::I32));
            module.declare_function("plenty_ffi_errno", Linkage::Import, &sig)?
        },
        list_len: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.push(AbiParam::new(PTR_TY));
            sig.returns.push(AbiParam::new(types::I64));
            module.declare_function("plenty_list_len", Linkage::Import, &sig)?
        },
        list_rows: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.push(AbiParam::new(PTR_TY));
            sig.returns.push(AbiParam::new(PTR_TY));
            module.declare_function("plenty_list_rows", Linkage::Import, &sig)?
        },
        list_row_bytes: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.push(AbiParam::new(PTR_TY));
            sig.returns.push(AbiParam::new(types::I64));
            module.declare_function("plenty_list_row_bytes", Linkage::Import, &sig)?
        },
        list_scalar_get: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            // List, index, trap site.
            sig.params.extend([
                AbiParam::new(PTR_TY),
                AbiParam::new(types::I64),
                AbiParam::new(PTR_TY),
            ]);
            sig.returns.push(AbiParam::new(types::I64));
            module.declare_function("plenty_list_scalar_get", Linkage::Import, &sig)?
        },
        list_sort_by: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([
                AbiParam::new(PTR_TY),
                AbiParam::new(PTR_TY),
                AbiParam::new(PTR_TY),
                AbiParam::new(types::I64),
            ]);
            module.declare_function("plenty_list_sort_by", Linkage::Import, &sig)?
        },
        list_sort_stable_by: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([
                AbiParam::new(PTR_TY),
                AbiParam::new(PTR_TY),
                AbiParam::new(PTR_TY),
                AbiParam::new(types::I64),
            ]);
            sig.returns.push(AbiParam::new(types::I64));
            module.declare_function("plenty_list_sort_stable_by", Linkage::Import, &sig)?
        },
        order_compare: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([AbiParam::new(types::I64); 4]);
            sig.params.push(AbiParam::new(PTR_TY));
            sig.returns.push(AbiParam::new(types::I64));
            module.declare_function("plenty_order_compare", Linkage::Import, &sig)?
        },
        key_hash: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([AbiParam::new(types::I64); 2]);
            sig.params.push(AbiParam::new(PTR_TY));
            sig.returns.push(AbiParam::new(types::I64));
            module.declare_function("plenty_key_hash", Linkage::Import, &sig)?
        },
        key_equal: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([AbiParam::new(types::I64); 4]);
            sig.params.push(AbiParam::new(PTR_TY));
            sig.returns.push(AbiParam::new(types::I8));
            module.declare_function("plenty_key_equal", Linkage::Import, &sig)?
        },
        order_partial: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([AbiParam::new(types::I64); 4]);
            sig.params.push(AbiParam::new(PTR_TY));
            sig.returns.push(AbiParam::new(types::I64));
            module.declare_function("plenty_order_partial", Linkage::Import, &sig)?
        },
        view_equal: helper(
            module,
            "plenty_view_equal",
            &[PTR_TY, types::I64, PTR_TY, types::I64, PTR_TY],
            Some(types::I64),
        )?,
        view_swap: helper(module, "plenty_view_swap", &[PTR_TY, PTR_TY, PTR_TY], None)?,
        view_sort: helper(
            module,
            "plenty_view_sort",
            &[PTR_TY, types::I64, types::I64, PTR_TY],
            None,
        )?,
        view_sort_by: helper(
            module,
            "plenty_view_sort_by",
            &[PTR_TY, types::I64, PTR_TY, PTR_TY, types::I64, PTR_TY],
            None,
        )?,
        view_sort_stable_in: helper(
            module,
            "plenty_view_sort_stable_in",
            &[
                PTR_TY,
                types::I64,
                PTR_TY,
                PTR_TY,
                types::I64,
                PTR_TY,
                PTR_TY,
            ],
            Some(types::I64),
        )?,
        view_sort_stable_by: helper(
            module,
            "plenty_view_sort_stable_by",
            &[PTR_TY, types::I64, PTR_TY, PTR_TY, types::I64, PTR_TY],
            Some(types::I64),
        )?,
        byte_view_rows: helper(module, "plenty_byte_view_rows", &[PTR_TY], Some(PTR_TY))?,
        byte_view_rows_mut: helper(module, "plenty_byte_view_rows_mut", &[PTR_TY], Some(PTR_TY))?,
        byte_view: pair_helper(module, "plenty_byte_view", &[PTR_TY])?,
        byte_view_mut: pair_helper(module, "plenty_byte_view_mut", &[PTR_TY])?,
        bytes_to_text: pair_helper(module, "plenty_bytes_to_text", &[PTR_TY, types::I64])?,
        dict_get_or_insert: pair_helper(
            module,
            "plenty_dict_get_or_insert",
            &[PTR_TY, types::I64, types::I64, types::I64, types::I64],
        )?,
        dict_get_or_insert_bytes: pair_helper(
            module,
            "plenty_dict_get_or_insert_bytes",
            &[PTR_TY, PTR_TY, types::I64, types::I64, types::I64],
        )?,
        dict_get_or_insert_text: pair_helper(
            module,
            "plenty_dict_get_or_insert_text",
            &[PTR_TY, types::I64, types::I64, types::I64],
        )?,
        // Owner or text word, then index and trap site where the query has them.
        copy_inline_payload: helper(
            module,
            "plenty_copy_inline_payload",
            &[types::I64, types::I64, PTR_TY, PTR_TY],
            Some(types::I64),
        )?,
        bytes_len: helper(module, "plenty_bytes_len", &[PTR_TY], Some(types::I64))?,
        bytes_get: helper(
            module,
            "plenty_bytes_get",
            &[PTR_TY, types::I64],
            Some(types::I64),
        )?,
        bytes_set: helper(
            module,
            "plenty_bytes_set",
            &[PTR_TY, types::I64, types::I64],
            None,
        )?,
        bytes_item: helper(
            module,
            "plenty_bytes_item",
            &[PTR_TY, types::I64, PTR_TY],
            Some(types::I64),
        )?,
        bytes_set_item: helper(
            module,
            "plenty_bytes_set_item",
            &[PTR_TY, types::I64, types::I64, PTR_TY],
            None,
        )?,
        bytes_push: helper(
            module,
            "plenty_bytes_push",
            &[PTR_TY, types::I64],
            Some(types::I64),
        )?,
        bytes_push_within: helper(
            module,
            "plenty_bytes_push_within",
            &[PTR_TY, types::I64, types::I64],
            Some(types::I64),
        )?,
        text_len: helper(module, "plenty_text_len", &[PTR_TY], Some(types::I64))?,
        text_byte_len: helper(module, "plenty_text_byte_len", &[PTR_TY], Some(types::I64))?,
        text_is_ascii: helper(module, "plenty_text_is_ascii", &[PTR_TY], Some(types::I64))?,
        text_at: helper(
            module,
            "plenty_text_at",
            &[PTR_TY, types::I64, PTR_TY],
            Some(PTR_TY),
        )?,
        text_ord: helper(module, "plenty_text_ord", &[PTR_TY], Some(types::I64))?,
        text_starts_with: helper(
            module,
            "plenty_text_starts_with",
            &[PTR_TY, PTR_TY],
            Some(types::I64),
        )?,
        text_ends_with: helper(
            module,
            "plenty_text_ends_with",
            &[PTR_TY, PTR_TY],
            Some(types::I64),
        )?,
        text_find: helper(
            module,
            "plenty_text_find",
            &[PTR_TY, PTR_TY],
            Some(types::I64),
        )?,
        text_rfind: helper(
            module,
            "plenty_text_rfind",
            &[PTR_TY, PTR_TY],
            Some(types::I64),
        )?,
        text_count: helper(
            module,
            "plenty_text_count",
            &[PTR_TY, PTR_TY],
            Some(types::I64),
        )?,
        byte_str_item: helper(
            module,
            "plenty_byte_str_item",
            &[PTR_TY, types::I64, PTR_TY],
            Some(types::I64),
        )?,
        text_at_byte: helper(
            module,
            "plenty_text_at_byte",
            &[PTR_TY, types::I64],
            Some(PTR_TY),
        )?,
        text_prev_byte: helper(
            module,
            "plenty_text_prev_byte",
            &[PTR_TY, types::I64],
            Some(types::I64),
        )?,
        text_ascii_equal_folded: helper(
            module,
            "plenty_text_ascii_equal_folded",
            &[PTR_TY, PTR_TY],
            Some(types::I64),
        )?,
        text_find_in: helper(
            module,
            "plenty_text_find_in",
            &[PTR_TY, PTR_TY, types::I64, types::I64],
            Some(types::I64),
        )?,
        bytes_find_table: helper(
            module,
            "plenty_bytes_find_table",
            &[PTR_TY, types::I64, PTR_TY],
            Some(types::I64),
        )?,
        text_view_find_in: helper(
            module,
            "plenty_text_view_find_in",
            &[PTR_TY, types::I64, PTR_TY, types::I64, types::I64],
            Some(types::I64),
        )?,
        text_next_byte: helper(
            module,
            "plenty_text_next_byte",
            &[PTR_TY, types::I64],
            Some(types::I64),
        )?,
        sort_adapters: Default::default(),
        format_hooks: Default::default(),
        concat: two_args_one_return(module, "plenty_concat", PTR_TY, PTR_TY, PTR_TY)?,
        str_eq: two_args_one_return(module, "plenty_str_eq", PTR_TY, PTR_TY, types::I8)?,
        str_match: helper(
            module,
            "plenty_str_match",
            &[PTR_TY, PTR_TY, types::I64],
            Some(types::I64),
        )?,
        trap_overflow: one_arg(module, "plenty_trap_overflow", PTR_TY)?,
        trap_arithmetic_overflow: one_arg(module, "plenty_trap_arithmetic_overflow", PTR_TY)?,
        trap_shift: one_arg(module, "plenty_trap_shift", PTR_TY)?,
        trap_div_zero: one_arg(module, "plenty_trap_div_zero", PTR_TY)?,
        trap_unwrap: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params
                .extend([AbiParam::new(PTR_TY), AbiParam::new(types::I64)]);
            module.declare_function("plenty_trap_unwrap", Linkage::Import, &sig)?
        },
        trap_cast_range: one_arg(module, "plenty_trap_cast_range", PTR_TY)?,
        trap_clist_index: one_arg(module, "plenty_trap_clist_index", PTR_TY)?,
        trap_list_index: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            // The index as written and the length, stored in that order,
            // then the trap site.
            sig.params
                .extend([AbiParam::new(PTR_TY), AbiParam::new(PTR_TY)]);
            module.declare_function("plenty_trap_list_index", Linkage::Import, &sig)?
        },
        trap_message: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params
                .extend([AbiParam::new(PTR_TY), AbiParam::new(PTR_TY)]);
            module.declare_function("plenty_trap_message", Linkage::Import, &sig)?
        },
        signal_traps: None,
        profile_swap: None,
        contains: two_args_one_return(module, "plenty_contains", PTR_TY, PTR_TY, types::I8)?,
        caller_location: {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.returns.push(AbiParam::new(types::I8));
            module.declare_function("plenty_write_caller_location", Linkage::Import, &sig)?
        },
        test_fault: if test_hooks {
            let mut sig = module.make_signature();
            sig.call_conv = crate::target::native_call_conv();
            sig.params.extend([
                AbiParam::new(types::I64),
                AbiParam::new(types::I64),
                AbiParam::new(types::I32),
            ]);
            sig.returns.push(AbiParam::new(types::I8));
            Some(module.declare_function("plenty_test_fault", Linkage::Import, &sig)?)
        } else {
            None
        },
        actor_heap: two_args_one_return(
            module,
            "plenty_actor_heap",
            types::I64,
            types::I64,
            types::I64,
        )?,
    })
}

/// Managed values use one pointer on the current native 64-bit host target.
const PTR_TY: types::Type = types::I64;

/// `FunctionBuilder::finalize` reads only the pointer type, to spill values
/// declared for stack maps; Plenty declares none.
pub(crate) const FRONTEND: cranelift_codegen::isa::TargetFrontendConfig =
    cranelift_codegen::isa::TargetFrontendConfig {
        default_call_conv: CallConv::Tail,
        pointer_width: target_lexicon::PointerWidth::U64,
        page_size_align_log2: 12,
    };

/// Serialize the runtime's 32-byte immortal string prefix and exact UTF-8 bytes.
/// AOT targets the host, so serialization uses native byte order.
fn string_literal_bytes((data, scalars): (&[u8], usize)) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(32 + data.len());
    for word in [u64::MAX, 0, data.len() as u64, scalars as u64] {
        bytes.extend_from_slice(&word.to_ne_bytes());
    }
    bytes.extend_from_slice(data);
    bytes
}

#[cfg_attr(feature = "profile", hotpath::measure)]
fn declare_str_data(ops: &[Op], heap: &Heap, module: &mut ObjectModule) -> Result<StrData> {
    let mut ids: Vec<StrId> = Vec::new();
    let mut seen: HashMap<StrId, ()> = HashMap::default();
    let mut matches = Vec::new();
    collect_str_ids(ops, &mut ids, &mut seen, &mut matches);

    let mut out: HashMap<StrId, DataId> = HashMap::default();
    let mut byte_lens: HashMap<StrId, i64> = HashMap::default();
    for (i, id) in ids.into_iter().enumerate() {
        // The name only has to be unique within the module; the linker
        // never sees it externally (Linkage::Local). A stable index
        // keeps the symbol names predictable when reading disassembly.
        let name = format!("plenty_str_{i}");
        let data_id = module.declare_data(&name, Linkage::Local, false, false)?;
        byte_lens.insert(id, heap.data(id).0.len() as i64);
        let bytes = string_literal_bytes(heap.data(id));
        let mut desc = DataDescription::new();
        desc.define(bytes.into_boxed_slice());
        desc.set_align(8);
        module.define_data(data_id, &desc)?;
        out.insert(id, data_id);
    }
    let tables = matching::declare_str_tables(&matches, heap, module)?;
    Ok(StrData {
        literals: out,
        byte_lens,
        tables,
    })
}

/// Read-only data for string literals: one symbol per literal, and the sorted
/// tables that large string matches search (issue #565).
pub(super) struct StrData {
    literals: HashMap<StrId, DataId>,
    /// Each literal's byte count.
    byte_lens: HashMap<StrId, i64>,
    tables: matching::StrTables,
}

/// Recursive helper for [`declare_str_data`]: emits `StrId`s in
/// first-seen order, skipping duplicates so the same literal appearing
/// in multiple places shares one data symbol. Also collects every match
/// that has string patterns, in the same deterministic order.
fn collect_str_ids<'a>(
    ops: &'a [Op],
    out: &mut Vec<StrId>,
    seen: &mut HashMap<StrId, ()>,
    matches: &mut Vec<&'a [MatchArm]>,
) {
    for op in ops {
        match op {
            Op::Loop { condition, body } => {
                collect_str_ids(condition, out, seen, matches);
                collect_str_ids(body, out, seen, matches);
            }
            Op::CheckedBlock { body, .. }
            | Op::CheckedFunction { body, .. }
            | Op::CheckedArith { cleanup: body, .. } => {
                collect_str_ids(body, out, seen, matches);
            }
            Op::PushStr(id) | Op::PushBytes(id) if seen.insert(*id, ()).is_none() => out.push(*id),
            Op::Match(arms) => {
                if matches!(
                    arms.first(),
                    Some(MatchArm {
                        pattern: Pattern::Str(_),
                        ..
                    })
                ) {
                    matches.push(arms);
                }
                for arm in arms.iter() {
                    if let Pattern::Str(id) = arm.pattern
                        && seen.insert(id, ()).is_none()
                    {
                        out.push(id);
                    }
                    collect_str_ids(&arm.body, out, seen, matches);
                }
            }
            Op::If {
                then,
                elifs,
                otherwise,
            } => {
                collect_str_ids(then, out, seen, matches);
                for arm in elifs.iter() {
                    collect_str_ids(&arm.condition, out, seen, matches);
                    collect_str_ids(&arm.body, out, seen, matches);
                }
                collect_str_ids(otherwise, out, seen, matches);
            }
            Op::DefineFn(_, f) => collect_str_ids(&f.body, out, seen, matches),
            _ => {}
        }
    }
}

/// Declaration for a single user-defined Plenty function. Pass 1
/// allocates one of these per `DefineFn` reachable from the source set;
/// Pass 2 reads it back when emitting bodies and resolving calls.
struct UserFn {
    /// Small scalar leaf body, retained only for optimized call substitution.
    inline: Option<Arc<leaf_calls::Leaf>>,
    /// Small constructor body lowered at each call site in optimized builds;
    /// see [`inline_calls`].
    inline_body: Option<Arc<[Op]>>,
    /// Keep proven context-independent callees native in this inline copy.
    inline_native_calls: bool,
    column_predicate: Option<Arc<scan_simd::Predicate>>,
    /// A mask's `select` over this `std.simd` vector.
    mask_select: Option<portable_simd::Shape>,
    standard_library: bool,
    /// The native entry a type descriptor holds for `__del__` or `__cmp__`.
    callback: Option<FuncId>,
    generator: Option<Ty>,
    resume: Option<FuncId>,
    /// A generator's frame slot types, defined by
    /// [`generators::declare_frame_mask`].
    frame_mask: Option<DataId>,
    id: FuncId,
    sig: Arc<FnSig>,
    locals: Arc<[Ty]>,
    /// File that defines the body, relative to the source root, for trap
    /// positions.
    source: Option<Arc<str>>,
    /// Every return leaves the caller context as the call found it, so a
    /// standard-library caller need not save and restore it; see
    /// [`sites::mark_context_preserving`].
    preserves_caller: bool,
    /// A body whose operations and transitive direct callees read no caller
    /// context, so user calls to it need no caller site; see
    /// [`sites::mark_context_preserving`].
    reads_no_caller: bool,
    /// A std body whose trap records can name an inlining user call site;
    /// see [`sites::mark_context_preserving`].
    names_caller_in_sites: bool,
}

/// Build a Cranelift `Signature` from a Plenty `FnSig`. User functions
/// always use `CallConv::Tail`: that is the only call convention in
/// Cranelift 0.137 that supports `return_call`, which is how we lower
/// Plenty's tail-call op. Tail-convention functions can still be called
/// non-tail (the verifier only requires matching conventions on
/// `return_call`), so `plenty_main` — which has SystemV convention,
/// because it is called from C — invokes user functions with a regular
/// `call` instruction.
fn user_fn_signature(sig: &FnSig) -> Signature {
    let mut cl = Signature::new(CallConv::Tail);
    let layout = crate::tail_abi::layout(sig);
    cl.params
        .extend(layout.inputs.into_iter().map(AbiParam::new));
    cl.returns
        .extend(layout.outputs.into_iter().map(AbiParam::new));
    cl
}

/// Walk `ops` recursively, declaring every `DefineFn` we encounter — at
/// the top level, nested inside another definition's body, or inside a
/// match arm. Each definition becomes a Cranelift symbol with linkage
/// `Local` (visible only within this object). Redefinition is rejected
/// here, before any codegen, per the AOT closed-world rule (§11.1).
fn collect_user_fns(
    ops: &[Op],
    module: &mut ObjectModule,
    out: &mut HashMap<String, UserFn>,
    bodies: &mut Vec<(String, Arc<[Op]>)>,
) -> Result<()> {
    for op in ops {
        match op {
            Op::DefineFn(name, f) => {
                if out.contains_key(name) {
                    return Err(
                        format!("AOT compilation does not allow redefining `{name}`").into(),
                    );
                }
                let cl_sig = user_fn_signature(&f.sig);
                // Source names must never alias runtime helpers or the C entry
                // point (a user may legitimately define `plenty_main`).
                let symbol = format!("__plenty_fn_{name}");
                let id = module.declare_function(&symbol, Linkage::Local, &cl_sig)?;
                out.insert(
                    name.clone(),
                    UserFn {
                        inline: None,
                        inline_body: None,
                        inline_native_calls: false,
                        column_predicate: None,
                        mask_select: None,
                        callback: ordering::declare(name, module)?.or(
                            if name.starts_with("__plenty_class_") && name.ends_with(".__del__") {
                                let mut signature = module.make_signature();
                                signature.params.push(AbiParam::new(PTR_TY));
                                Some(module.declare_function(
                                    &format!("__plenty_drop_{name}"),
                                    Linkage::Local,
                                    &signature,
                                )?)
                            } else {
                                None
                            },
                        ),
                        id,
                        generator: f.generator.clone(),
                        resume: if f.generator.is_some() {
                            Some(module.declare_function(
                                &format!("__plenty_resume_{name}"),
                                Linkage::Local,
                                &generators::resume_signature(),
                            )?)
                        } else {
                            None
                        },
                        frame_mask: None,
                        sig: Arc::clone(&f.sig),
                        locals: Arc::clone(&f.locals),
                        source: f.origins.trap_file.clone(),
                        standard_library: f.origins.standard_library,
                        preserves_caller: false,
                        reads_no_caller: false,
                        names_caller_in_sites: false,
                    },
                );
                bodies.push((name.clone(), Arc::clone(&f.body)));
                collect_user_fns(&f.body, module, out, bodies)?;
            }
            Op::Match(arms) => {
                for arm in arms.iter() {
                    collect_user_fns(&arm.body, module, out, bodies)?;
                }
            }
            Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                collect_user_fns(body, module, out, bodies)?
            }

            Op::If {
                then,
                elifs,
                otherwise,
            } => {
                collect_user_fns(then, module, out, bodies)?;
                for arm in elifs.iter() {
                    collect_user_fns(&arm.condition, module, out, bodies)?;
                    collect_user_fns(&arm.body, module, out, bodies)?;
                }
                collect_user_fns(otherwise, module, out, bodies)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Which locals need stack storage: those with inline storage and those whose
/// address the body takes with `BorrowLocal`. The rest stay in CLIF variables,
/// so taking one local's address does not move unrelated locals into memory
/// (issue #361). Thread operations add none: task storage is a separate stack
/// slot, the task token local is only read and written, and a worker reaches
/// parent locals only through borrowed arguments (issue #373).
fn addressed_locals(ops: &[Op], locals: &[(Variable, Ty)]) -> Vec<bool> {
    let mut addressed: Vec<bool> = locals.iter().map(|(_, t)| t.has_inline_storage()).collect();
    mark_borrowed_locals(ops, &mut addressed);
    addressed
}

/// Mark each local borrowed anywhere in `ops`, including nested bodies.
fn mark_borrowed_locals(ops: &[Op], addressed: &mut [bool]) {
    mark_locals(ops, addressed, &|op| match op {
        Op::BorrowLocal(i, _) => Some(*i),
        _ => None,
    });
}

/// Mark each local that `slot` names for an operation anywhere in `ops`,
/// including nested bodies.
fn mark_locals(ops: &[Op], marked: &mut [bool], slot: &impl Fn(&Op) -> Option<u8>) {
    for op in ops {
        match op {
            Op::Match(arms) => arms
                .iter()
                .for_each(|arm| mark_locals(&arm.body, marked, slot)),
            Op::Loop { condition, body } => {
                mark_locals(condition, marked, slot);
                mark_locals(body, marked, slot);
            }
            Op::If {
                then,
                elifs,
                otherwise,
            } => {
                mark_locals(then, marked, slot);
                for arm in elifs.iter() {
                    mark_locals(&arm.condition, marked, slot);
                    mark_locals(&arm.body, marked, slot);
                }
                mark_locals(otherwise, marked, slot);
            }
            Op::Try { cleanup, .. } | Op::CheckedArith { cleanup, .. } => {
                mark_locals(cleanup, marked, slot)
            }
            Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                mark_locals(body, marked, slot)
            }
            _ => {
                if let Some(i) = slot(op) {
                    marked[i as usize] = true;
                }
            }
        }
    }
}

/// Stack storage for the locals [`addressed_locals`] selects.
struct LocalFrame {
    base: cranelift_codegen::ir::Value,
    /// Byte offset from `base` of each local kept in memory.
    offsets: Vec<Option<i32>>,
}

/// Keep the `addressed` locals in one stack frame, storing their entry
/// values: the first `inputs` locals are parameters.
fn local_frame(
    bcx: &mut FunctionBuilder<'_>,
    locals: &[(Variable, Ty)],
    addressed: &[bool],
    inputs: usize,
) -> Option<LocalFrame> {
    addressed.contains(&true).then(|| {
        let mut size = 0;
        let offsets: Vec<Option<i32>> = locals
            .iter()
            .zip(addressed)
            .map(|((_, ty), &addressed)| {
                addressed.then(|| {
                    let offset = size;
                    size += ty.slot_bytes() as i32;
                    offset
                })
            })
            .collect();
        let slot = bcx.create_sized_stack_slot(cranelift_codegen::ir::StackSlotData::new(
            cranelift_codegen::ir::StackSlotKind::ExplicitSlot,
            size as u32,
            4,
        ));
        let base = bcx.ins().stack_addr(PTR_TY, slot, 0);
        for (i, ((var, ty), offset)) in locals.iter().zip(&offsets).enumerate() {
            let Some(offset) = offset else { continue };
            let packed = if i < inputs || ty.managed() {
                let value = bcx.use_var(*var);
                enums::pack_value(bcx, value, ty)
            } else {
                let zero = bcx.ins().iconst(types::I64, 0);
                bcx.ins().uextend(types::I128, zero)
            };
            bcx.ins().store(
                cranelift_codegen::ir::MemFlagsData::trusted(),
                packed,
                base,
                *offset,
            );
        }
        LocalFrame { base, offsets }
    })
}

/// Emit the body of one user function. Each input becomes a CLIF
/// `Variable` defined once at entry from the matching block parameter;
/// `Op::LoadLocal(i)` later reads that variable. If the body falls
/// through without a tail call, emit a `return` carrying the values
/// remaining on the compile-time stack (the type checker has already
/// ensured those values match the declared outputs).
#[cfg_attr(feature = "profile", hotpath::measure)]
fn build_user_function(
    name: &str,
    body: &[Op],
    fns: &HashMap<String, UserFn>,
    str_data: &StrData,
    runtime: &Runtime,
    out: &mut Worker,
) -> Result<()> {
    let decl = &fns[name];
    if decl.generator.is_some() {
        return generators::build_generator(name, body, fns, str_data, runtime, out);
    }
    let wide = {
        let module = out.symbols();
        module.wide_available() && portable_simd::uses_f64x4(name, body, fns, module.optimizes())
    };
    let width = if wide {
        portable_simd::Width::Wide
    } else {
        portable_simd::Width::Narrow
    };
    build_user_function_at(name, body, fns, str_data, runtime, out, width)
}

/// [`build_user_function`] with `f64x4` lowered at `width`. If the backend
/// rejects the `Wide` form, the function is built again `Narrow`: the
/// results are the same, and only the instructions differ.
fn build_user_function_at(
    name: &str,
    body: &[Op],
    fns: &HashMap<String, UserFn>,
    str_data: &StrData,
    runtime: &Runtime,
    out: &mut Worker,
    width: portable_simd::Width,
) -> Result<()> {
    let decl = &fns[name];
    let mut module = out.symbols();
    module.set_simd_width(width);
    let cl_sig = user_fn_signature(&decl.sig);

    let mut func = out.take_function(decl.id, cl_sig);
    {
        let mut bcx = FunctionBuilder::new(&mut func, &mut out.builder);
        let entry = bcx.create_block();
        bcx.append_block_params_for_function_params(entry);
        bcx.switch_to_block(entry);
        bcx.seal_block(entry);

        // One `Variable` per input. We bind each from its block param
        // right at entry. Using `Variable` rather than the raw SSA
        // block-param value makes c.3 cleaner — match arms become new
        // blocks, and a `Variable` is visible across blocks where a
        // raw block-param value would have to be threaded explicitly.
        let empty_word = bcx.ins().iconst(types::I64, 0);
        let empty_double = bcx.ins().uextend(types::I128, empty_word);
        let mut locals: Vec<(Variable, Ty)> = Vec::with_capacity(decl.sig.inputs.len());
        for (i, (_, ty)) in decl.sig.inputs.iter().enumerate() {
            let var = bcx.declare_var(clif_type(ty.clone()));
            let param = bcx.block_params(entry)[i];
            bcx.def_var(var, param);
            locals.push((var, ty.clone()));
        }
        for ty in decl.locals.iter() {
            let var = bcx.declare_var(clif_type(ty.clone()));
            // Null denotes an uninitialized ownership slot, never a source value.
            if ty.managed() {
                bcx.def_var(var, if ty.wide() { empty_double } else { empty_word });
            }
            locals.push((var, ty.clone()));
        }

        let portable_simd = portable_simd::State::new(
            body,
            &locals,
            decl.sig.inputs.len(),
            &mut bcx,
            module.optimizes(),
            module.simd_width(),
        );
        let pairs = packed::Pairs::new(
            body,
            &locals,
            decl.sig.inputs.len(),
            &mut bcx,
            module.packs_statements(),
        );
        let mut addressed = addressed_locals(body, &locals);
        let mut moves = inline::Moves::find(body, false);
        let entry_plan =
            moves.prepare_entry(body, &locals[..decl.sig.inputs.len()], &mut addressed);
        for (index, addressed) in addressed.iter_mut().enumerate() {
            if portable_simd.promoted(index as u8) {
                *addressed = false;
            }
        }
        let local_frame = local_frame(&mut bcx, &locals, &addressed, decl.sig.inputs.len());
        let return_storage = decl
            .sig
            .outputs
            .iter()
            .any(Ty::has_inline_storage)
            .then(|| bcx.block_params(entry)[decl.sig.inputs.len()]);
        let scalar_captures =
            scalar_captures::Captures::new(body, &locals, decl.sig.inputs.len(), fns, &mut bcx);
        let mut lower = Lowerer {
            bcx: &mut bcx,
            module: &mut module,
            runtime,
            user_fns: fns,
            str_data,
            locals: &locals,
            stack: Vec::new(),
            terminated: false,
            assumed_index: false,
            loop_targets: Vec::new(),
            checked_targets: Vec::new(),
            generator: None,
            local_frame,
            return_storage,
            return_types: &decl.sig.outputs,
            collection_scratch: None,
            fresh_load: None,
            tags: Default::default(),
            scalar_captures,
            portable_simd,
            pairs,
            slot_copies: Vec::new(),
            empty_slot: Some((empty_word, empty_double)),
            exits: Some(exits::Exits::for_body(body)),
            counters: Default::default(),
            position: sites::Position::in_file(decl.source.clone(), decl.standard_library),
            trap_blocks: HashMap::default(),
            moves,
            joins: Default::default(),
        };
        lower.note_stable_inputs(decl.sig.inputs.len());
        let body = lower.lower_entry(body, decl.sig.inputs.len(), entry_plan)?;
        // A view access keeps its scalar body, which reports an invalid index.
        let simd = portable_simd::operation(name, decl, lower.module.optimizes())
            .filter(|simd| !simd.indexed());
        if let Some(simd) = &simd {
            let args = (0..decl.sig.inputs.len())
                .map(|index| lower.read_local(index as u8))
                .collect::<Vec<_>>();
            lower.lower_portable_simd(simd, &args);
        }
        for op in if simd.is_some() { &[] } else { body } {
            if lower.terminated {
                // A `TailCall` already terminated this block; any
                // trailing op is dead. `op::compile` only emits
                // `TailCall` at the very end of a body (or a match-arm
                // tail), so this branch is defensive.
                break;
            }
            lower
                .lower(op)
                .map_err(|e| -> Box<dyn Error> { format!("in `{name}`: {e}").into() })?;
        }
        if !lower.terminated {
            lower
                .leave(lower.stack.clone(), &Arc::from([]))
                .map_err(|e| -> Box<dyn Error> { format!("in `{name}`: {e}").into() })?;
        }
        lower
            .finish_exits()
            .map_err(|e| -> Box<dyn Error> { format!("in `{name}`: {e}").into() })?;
        lower.seal_trap_blocks();
        lower.seal_joins();
        lower.finish_portable_simd();
        bcx.finalize(crate::codegen::FRONTEND);
    }
    if runtime.actor_budgets {
        actor_budget::instrument(&mut func, &mut module, runtime)?;
    }
    if !out.define(decl.id, func, module) {
        return build_user_function_at(
            name,
            body,
            fns,
            str_data,
            runtime,
            out,
            portable_simd::Width::Narrow,
        );
    }
    if crate::ordering::is_hook(name) {
        if let Some(id) = decl.callback {
            ordering::build_adapter(name, id, fns, str_data, runtime, out)?;
        }
    } else if let Some(id) = decl.callback {
        let mut module = out.symbols();
        let mut signature = module.make_signature();
        signature.params.push(AbiParam::new(PTR_TY));
        let mut func = Function::with_name_signature(UserFuncName::user(0, id.as_u32()), signature);
        let mut b = FunctionBuilder::new(&mut func, &mut out.builder);
        let block = b.create_block();
        b.append_block_params_for_function_params(block);
        b.switch_to_block(block);
        b.seal_block(block);
        let receiver = b.block_params(block)[0];
        let receiver = b.ins().uextend(types::I128, receiver);
        let callee = module.declare_func_in_func(decl.id, b.func);
        b.ins().call(callee, &[receiver]);
        b.ins().return_(&[]);
        b.finalize(crate::codegen::FRONTEND);
        out.define(id, func, module);
    }
    Ok(())
}

/// `plenty_main`: exported, no arguments, returns `i32`. The Rust
/// runtime's native `main` forwards into this and returns its result as the
/// process exit code. SystemV convention because the caller (the Rust
/// runtime) speaks the host's C ABI; user functions use `CallConv::Tail` and
/// can still be invoked from here via a regular `call`.
fn main_signature() -> Signature {
    let mut signature = Signature::new(crate::target::native_call_conv());
    signature.returns.push(AbiParam::new(types::I32));
    signature
}

/// Build `plenty_main` — the entry point the Rust runtime forwards to.
/// Top-level `DefineFn` ops are already removed (their bodies are built
/// separately by [`build_user_function`]); everything else lowers
/// against an initially-empty compile-time stack, with no locals
/// in scope.
#[allow(clippy::too_many_arguments)]
fn build_main(
    ops: &[Op],
    returns_status: bool,
    main_id: FuncId,
    fns: &HashMap<String, UserFn>,
    str_data: &StrData,
    runtime: &Runtime,
    out: &mut Worker,
) -> Result<()> {
    let mut module = out.symbols();
    let main_sig = main_signature();

    let mut func = Function::with_name_signature(UserFuncName::user(0, main_id.as_u32()), main_sig);
    {
        let mut bcx = FunctionBuilder::new(&mut func, &mut out.builder);
        let entry = bcx.create_block();
        bcx.append_block_params_for_function_params(entry);
        bcx.switch_to_block(entry);
        bcx.seal_block(entry);

        let mut lower = Lowerer {
            bcx: &mut bcx,
            module: &mut module,
            runtime,
            user_fns: fns,
            str_data,
            locals: &[],
            stack: Vec::new(),
            terminated: false,
            assumed_index: false,
            loop_targets: Vec::new(),
            checked_targets: Vec::new(),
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
        if let Some((register, table)) = runtime.signal_traps {
            let table = lower.module.declare_data_in_func(table, lower.bcx.func);
            let table = lower.bcx.ins().symbol_value(PTR_TY, table);
            let register = lower.module.declare_func_in_func(register, lower.bcx.func);
            lower.bcx.ins().call(register, &[table]);
        }
        for op in ops {
            lower.lower(op)?;
        }
        // `plenty_main` never tail-calls (its convention doesn't
        // support it), so `lower.terminated` is always false here.
        let status = if returns_status {
            lower.pop_typed(Ty::I32)?.0
        } else {
            lower.bcx.ins().iconst(types::I32, 0)
        };
        lower.release_stack();
        lower.bcx.ins().return_(&[status]);
        lower.seal_trap_blocks();
        lower.seal_joins();
        bcx.finalize(crate::codegen::FRONTEND);
    }
    out.define(main_id, func, module);
    Ok(())
}

/// The CLIF type backing each Plenty value. Plenty's signed/unsigned
/// distinction lives in the `Ty` tag we carry alongside the SSA value;
/// Cranelift treats both with the same machine type, the individual
/// instruction (`sdiv` vs `udiv`, `icmp slt` vs `icmp ult`) picks the
/// interpretation. `Str` is a host pointer (`PTR_TY`), the address of
/// a counted immutable object in read-only data or the managed runtime heap.
fn clif_type(ty: Ty) -> types::Type {
    crate::tail_abi::native_type(&ty)
}

/// Reinterpret an integer `Value` as the signed host integer Cranelift's
/// `iconst` accepts. The destination CLIF type preserves the low bits, so this
/// represents unsigned maxima such as `18446744073709551615u64` exactly.
fn int_value_bits(value: Value) -> i64 {
    match value {
        Value::I8(n) => i64::from(n),
        Value::I16(n) => i64::from(n),
        Value::I32(n) => i64::from(n),
        Value::I64(n) => n,
        Value::U8(n) => i64::from(n),
        Value::U16(n) => i64::from(n),
        Value::U32(n) => i64::from(n),
        Value::U64(n) => n as i64,
    }
}

/// Width of an integer type in bits. Used to drive cast lowering.
fn width_bits(ty: Ty) -> u8 {
    match ty {
        Ty::I8 | Ty::U8 => 8,
        Ty::I16 | Ty::U16 => 16,
        Ty::I32 | Ty::U32 => 32,
        Ty::I64 | Ty::U64 => 64,
        _ => panic!("non-integer in width_bits"),
    }
}

/// The largest value of the signed integer type `ty`.
fn signed_max(ty: cranelift_codegen::ir::Type) -> u64 {
    (1u64 << (ty.bits() - 1)) - 1
}

fn is_signed(ty: Ty) -> bool {
    matches!(ty, Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64)
}

/// One CLIF stack slot, paired with the Plenty `Ty` that produced it.
type StackEntry = (cranelift_codegen::ir::Value, Ty);

/// Which checked-overflow CLIF instruction family to emit. The signed
/// variants are picked by the `Ty` tag at the call site, so this enum
/// only distinguishes the three ops, not their signedness.
#[derive(Clone, Copy, PartialEq)]
enum ArithKind {
    Add,
    Sub,
    Mul,
}

/// Which trap block to branch into on a failed check. The kinds map
/// one-to-one to the runtime trap helpers and their diagnostics.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum TrapKind {
    Overflow,
    ArithmeticOverflow,
    DivZero,
    Shift,
    CastRange,
    /// `unwrap()` on `Nothing` when `option`, otherwise on `Err`.
    Unwrap {
        option: bool,
    },
}

/// Whether `op` neither runs code nor writes a slot or referent, so the copies
/// in [`Lowerer::slot_copies`] stay held by their sources across it. A
/// `MoveLocal` empties its slot, but the moved owner stays on the stack until
/// the op consuming it releases it, after that op's call; `Swap` only reorders
/// the stack (issue #744), and `Split` only reads a moved tuple's fields, as
/// for the entry of a dict built by `collect()` (issue #826). A field
/// reference only offsets the address of a record it neither counts nor
/// releases, so a set update through `bag.tags` reads its borrowed argument in
/// place (issue #825). A list element reference computes a row address and
/// can only trap, which exits the process or discards an actor's whole heap,
/// so it releases nothing (issue #831). A dictionary element reference is
/// excluded: the runtime only hashes and compares the key, but the key operand
/// is released after the call, and an owned key may have a `__del__`. It is
/// only ever shared (`&mut d[k]` is rejected), so no set update follows one.
fn keeps_slot_copies(op: &Op) -> bool {
    matches!(
        op,
        Op::Class(crate::record::ClassOp::FieldRef(..))
            | Op::Collection(
                crate::collection::CollectionOp::ElementRef(Ty::List(_), _)
                    | crate::collection::CollectionOp::ElementRefView(Ty::List(_), _)
            )
            | Op::LoadLocal(_)
            | Op::MoveLocal(_)
            | Op::Swap
            | Op::Split(..)
            | Op::ReadRef(_)
            | Op::BorrowLocal(..)
            | Op::Reborrow(_)
            | Op::PushStr(_)
            | Op::PushInt(_)
            | Op::PushBool(_)
            | Op::Site(_)
            | Op::CallerSite(_)
            | Op::Leaving
            | Op::FieldMove(_)
            | Op::Access(..)
            | Op::Loan(_)
            | Op::UseLoan(_)
            | Op::EndLoan(_)
    )
}

/// A counted copy just pushed by `LoadLocal` or `Dup`. The next operation
/// can inspect it without counting because the local or original stack
/// value keeps it alive.
struct FreshLoad {
    value: cranelift_codegen::ir::Value,
    /// The `plenty_retain` call of a one-word copy. A narrow query consuming
    /// the copy removes it and skips its release (issue #379).
    retain: Option<cranelift_codegen::ir::Inst>,
    /// For an enum, every instruction that counted the copy, which a tag
    /// read removes (issue #388).
    counting: Vec<cranelift_codegen::ir::Inst>,
}

struct Lowerer<'a, 'b> {
    bcx: &'a mut FunctionBuilder<'b>,
    module: &'a mut symbols::Symbols,
    runtime: &'a Runtime,
    /// Every user function callable from anywhere in the source.
    /// Populated by Pass 1 before any body is emitted, so forward
    /// references and mutual recursion resolve cleanly.
    user_fns: &'a HashMap<String, UserFn>,
    /// Read-only data symbol per source string literal. `Op::PushStr`
    /// emits a `global_value` against the matching entry; pattern
    /// compares in `Op::Match` use the same map for the `Pattern::Str`
    /// case. Populated once per module by `declare_str_data`.
    str_data: &'a StrData,
    /// The active function's input variables, indexed by the local
    /// slot `Op::LoadLocal` was emitted with. Empty when lowering
    /// `plenty_main` (top-level has no locals).
    locals: &'a [(Variable, Ty)],
    stack: Vec<StackEntry>,
    /// Set after a return, tail call, or branch whose paths all exit.
    /// Once set, the outer loop in
    /// [`build_user_function`] stops feeding ops to this lowerer.
    terminated: bool,
    /// Only while lowering one `Op::Assumed` index the compiler proved in range.
    assumed_index: bool,
    /// The last entry is the innermost loop: (continue target, break target).
    loop_targets: Vec<(Block, Block)>,
    /// The last entry is the innermost `checked:` block: its exit, which
    /// takes the block's `Result`, and the stack depth at its start.
    checked_targets: Vec<checked::Target>,
    generator: Option<GeneratorContext>,
    local_frame: Option<LocalFrame>,
    return_storage: Option<cranelift_codegen::ir::Value>,
    return_types: &'a [Ty],
    /// Reused across non-overlapping runtime calls; callbacks have their own frame.
    collection_scratch: Option<cranelift_codegen::ir::StackSlot>,
    /// Loop counter range facts; see [`induction`].
    counters: induction::Facts,
    position: sites::Position,
    /// The counted copy pushed by the preceding `LoadLocal` or `Dup`.
    fresh_load: Option<FreshLoad>,
    /// What a `Match` on a local's tag tells each arm; see [`enums::TagFacts`].
    tags: enums::TagFacts,
    scalar_captures: scalar_captures::Captures,
    portable_simd: portable_simd::State,
    /// The `f64` locals kept two to a vector variable.
    pairs: packed::Pairs,
    /// Counted one-word copies pushed since the last op that could run code
    /// or release a value (see [`keeps_slot_copies`]), with the
    /// `plenty_retain` call that counted each, and string literals, which are
    /// immortal and need none. Their sources hold them until such an op runs.
    /// An op that only reads an operand during its call, and releases it
    /// right after, reads such a copy in place: it removes the retain and
    /// skips the release (issues #387, #744).
    slot_copies: Vec<(
        cranelift_codegen::ir::Value,
        Option<cranelift_codegen::ir::Inst>,
    )>,
    /// One-word and two-word zeros defined in a user function's entry block.
    /// Every write of an empty slot uses them, so where all paths into a join
    /// leave a slot empty, SSA construction resolves its value to the same
    /// constant and [`Lowerer::release`] emits nothing (issue #391).
    empty_slot: Option<(cranelift_codegen::ir::Value, cranelift_codegen::ir::Value)>,
    /// The trap block already emitted for each kind of check at each source
    /// position, by the position's record offset in the function's site
    /// table (`None` before the first marker). A block reads no SSA variable,
    /// so later checks of the same kind at the same position branch to it
    /// rather than emitting another; see [`Lowerer::trap_if`]. The blocks are
    /// sealed together by [`Lowerer::seal_trap_blocks`].
    trap_blocks: HashMap<(TrapKind, Option<i64>), Block>,
    /// Moves read in place; see [`inline::Moves`].
    moves: inline::Moves,
    /// Return blocks a `?` may bypass; see [`known_returns`].
    joins: known_returns::Joins,
    /// Blocks shared by a user function's exits; `None` lowers each exit
    /// inline. See [`exits`].
    exits: Option<exits::Exits>,
}

impl Lowerer<'_, '_> {
    /// Counts a new copy of `value`. Returns the `plenty_retain` call for a
    /// one-word value, which is the copy's only cost.
    fn retain(
        &mut self,
        value: cranelift_codegen::ir::Value,
        ty: &Ty,
    ) -> Option<cranelift_codegen::ir::Inst> {
        if let Some(field) = ty.newtype_field() {
            let value = self.unpack(value, &field);
            return self.retain(value, &field);
        }
        if ty.wide() || matches!(ty, Ty::Closure(_)) {
            if ty.managed() {
                self.collection_call(26, &[value], Some(ty))
                    .expect("sum metadata");
            }
            return None;
        }
        let value = self.raw_word(value);
        if !ty.managed() {
            return None;
        }
        let f = self
            .module
            .declare_func_in_func(self.runtime.retain, self.bcx.func);
        Some(self.bcx.ins().call(f, &[value]))
    }
    /// The value of an empty ownership slot of type `ty`.
    fn empty_slot(&mut self, ty: &Ty) -> cranelift_codegen::ir::Value {
        let Some((word, double)) = self.empty_slot else {
            let zero = self.bcx.ins().iconst(types::I64, 0);
            return self.unpack(zero, ty);
        };
        if clif_type(ty.clone()) == types::I128 {
            double
        } else {
            self.unpack(word, ty)
        }
    }
    fn release(&mut self, value: cranelift_codegen::ir::Value, ty: &Ty) {
        // A known zero is an empty slot, such as one a last-use move left
        // behind (issue #391); it owns nothing.
        if ty.managed() && known::known_zero(&self.bcx.func.dfg, value) {
            return;
        }
        if let Some(field) = ty.newtype_field() {
            let value = self.unpack(value, &field);
            self.release(value, &field);
            return;
        }
        if ty.managed() && inline::release_fields(ty).is_some() {
            self.release_record(value, ty);
            return;
        }
        if ty.managed() && self.release_heap_payload(value, ty) {
            return;
        }
        if ty.wide() || matches!(ty, Ty::Generator(_) | Ty::Closure(_)) {
            if ty.managed() {
                // A zero value is an empty ownership slot, such as a local
                // moved out of or not yet assigned, and owns nothing. Testing
                // it here keeps the runtime call off those paths (issue #384).
                let word = if self.bcx.func.dfg.value_type(value) == types::I128 {
                    let (low, high) = self.bcx.ins().isplit(value);
                    self.bcx.ins().bor(low, high)
                } else {
                    value
                };
                let release = self.bcx.create_block();
                let done = self.bcx.create_block();
                self.bcx.ins().brif(word, release, &[], done, &[]);
                self.bcx.switch_to_block(release);
                self.bcx.seal_block(release);
                self.collection_call(27, &[value], Some(ty))
                    .expect("sum metadata");
                self.bcx.ins().jump(done, &[]);
                self.bcx.switch_to_block(done);
                self.bcx.seal_block(done);
            }
            return;
        }
        let value = self.raw_word(value);
        if ty.managed() {
            // User code names itself as the caller of std destructors. In
            // std the context is already right, and the runtime restores it
            // after destructors. A release that runs no compiled code cannot
            // trap or read the context, so it needs no site (issue #750).
            let user = !self.in_standard_library() && self.runtime.standard_calls;
            let bookkeeping = user && ty.release_runs_code(self.runtime.provider_effects);
            // An empty slot owns nothing, and the runtime returns at once.
            // In user code, testing here keeps the call, and any caller
            // bookkeeping, off that path; a loop's moved-out locals take it
            // on every iteration. A value read from the stack frame may be
            // known empty once the function is built; `remove_empty_releases`
            // then folds this test, or removes a bare call (issue #549).
            // Actor-instrumented std also cleans up moved-out ownership slots.
            let done = (user || self.runtime.actor_budgets).then(|| {
                let release = self.bcx.create_block();
                let done = self.bcx.create_block();
                self.bcx.ins().brif(value, release, &[], done, &[]);
                self.bcx.switch_to_block(release);
                self.bcx.seal_block(release);
                done
            });
            let saved = if bookkeeping {
                self.enter_call().expect("drop caller site")
            } else {
                None
            };
            let f = self
                .module
                .declare_func_in_func(self.runtime.release, self.bcx.func);
            self.bcx.ins().call(f, &[value]);
            self.leave_call(saved);
            if let Some(done) = done {
                self.bcx.ins().jump(done, &[]);
                self.bcx.switch_to_block(done);
                self.bcx.seal_block(done);
            }
        }
    }
    fn release_locals(&mut self) {
        for i in (0..self.locals.len()).rev() {
            self.drop_local(i as u8);
        }
    }
    /// Where local `i` lives in memory, or `None` if it is a CLIF variable.
    fn local_address(&self, i: u8) -> Option<(cranelift_codegen::ir::Value, i64)> {
        if let Some(g) = &self.generator {
            return Some((g.frame, 64 + self.local_offset(i as usize)));
        }
        let frame = self.local_frame.as_ref()?;
        frame.offsets[i as usize].map(|offset| (frame.base, offset as i64))
    }
    fn read_local(&mut self, i: u8) -> cranelift_codegen::ir::Value {
        if let Some(value) = self.read_simd_local(i) {
            return value;
        }
        if let Some(value) = self.read_row_local(i) {
            return value;
        }
        let (var, ty) = self.locals[i as usize].clone();
        let value = if let Some((frame, offset)) = self.local_address(i) {
            let value = self.bcx.ins().load(
                types::I128,
                cranelift_codegen::ir::MemFlagsData::trusted(),
                frame,
                offset as i32,
            );
            self.unpack(value, &ty)
        } else {
            self.bcx.use_var(var)
        };
        self.read_capture_local(i, value);
        value
    }
    fn write_local(&mut self, i: u8, value: cranelift_codegen::ir::Value) {
        if self.write_simd_local(i, value) || self.write_row_local(i, value) {
            return;
        }
        self.save_capture_local(i, value);
        let (var, ty) = self.locals[i as usize].clone();
        if let Some((frame, offset)) = self.local_address(i) {
            let slot = self.bcx.ins().iadd_imm_s(frame, offset);
            self.store_slot(slot, value, &ty);
        } else {
            self.bcx.def_var(var, value);
        }
    }
    fn drop_local(&mut self, i: u8) {
        let ty = self.locals[i as usize].1.clone();
        if ty.managed() {
            let value = self.read_local(i);
            self.release(value, &ty);
            let zero = self.empty_slot(&ty);
            self.write_local(i, zero);
        }
    }
    fn release_stack(&mut self) {
        while let Some((value, ty)) = self.stack.pop() {
            self.release(value, &ty);
        }
    }
    fn lower(&mut self, op: &Op) -> Result<()> {
        if self.runtime.profile_swap.is_some() {
            self.mark_profile_site()?;
        }
        if self.joins.pending()
            && !matches!(
                op,
                Op::Try { .. }
                    | Op::Return
                    | Op::Loan(_)
                    | Op::UseLoan(_)
                    | Op::EndLoan(_)
                    | Op::Access(..)
                    | Op::Site(_)
                    | Op::CallerSite(_)
            )
            && !matches!(op, Op::DropLocal(i) if !self.locals[*i as usize].1.managed())
        {
            self.seal_joins();
        }
        if !self.moves.pending.is_empty()
            && !inline::Moves::passes(op)
            && !matches!(op, Op::Call(_) | Op::Return)
        {
            self.settle_moves();
        }
        if self.gathering() && self.gather(op)? {
            return Ok(());
        }
        let fresh_load = self.fresh_load.take();
        // A copy is read in place only by an op in the same block as its
        // retain, never by one inside a nested body.
        if !keeps_slot_copies(op)
            && !matches!(
                op,
                Op::Collection(_)
                    | Op::Contains
                    | Op::Eq
                    | Op::Ne
                    | Op::Lt
                    | Op::Gt
                    | Op::Le
                    | Op::Ge
            )
        {
            self.slot_copies.clear();
        }
        match op {
            Op::Thread(operation) => self.lower_thread(operation)?,
            Op::Channel(operation) => self.lower_channel(operation)?,
            Op::Control(operation) => self.lower_control(operation)?,
            Op::Atomic(operation) => self.lower_atomic(operation)?,
            Op::Mutex(operation) => self.lower_mutex(operation)?,
            Op::Executor(operation) => self.lower_executor(operation)?,
            Op::Try {
                source,
                target,
                cleanup,
            } => self.lower_try(source, target, cleanup)?,
            Op::CheckedBlock { body, result } => self.lower_checked_block(body, result, false)?,
            Op::CheckedFunction { body, result } => self.lower_checked_block(body, result, true)?,
            Op::CheckedArith {
                operation,
                ty,
                cleanup,
            } => self.lower_block_arith(*operation, ty, cleanup)?,

            Op::Loan(_) | Op::UseLoan(_) | Op::EndLoan(_) | Op::Access(..) => {}
            Op::Site(site) => {
                if self.module.lines() {
                    self.bcx
                        .set_srcloc(cranelift_codegen::ir::SourceLoc::new(site.line));
                }
                self.position.set(site)
            }
            Op::CallerSite(site) => self.position.set_call(site),
            Op::Returning(..)
            | Op::Building(_)
            | Op::Passes(_)
            | Op::Forwards(_)
            | Op::Tokens(_)
            | Op::FieldMove(_) => {}
            Op::Leaving => self.start_leaving(),
            // Consumed by `tail_abi::prepare`, which decides whether the call
            // after it keeps this frame.
            Op::ForwardsReferences => {}
            Op::CallerReferent(_) => {}
            Op::BorrowLocal(i, mutable) => {
                if let Some(reference) = self.borrow_simd_local(*i) {
                    debug_assert!(!mutable);
                    self.stack.push((
                        reference,
                        Ty::Ref(Ty::arc(self.locals[*i as usize].1.clone()), false),
                    ));
                    return Ok(());
                }
                let (frame, offset) = self.local_address(*i).expect("addressable local");
                let ptr = self.bcx.ins().iadd_imm_s(frame, offset);
                let ptr = self.bcx.ins().uextend(types::I128, ptr);
                self.borrow_capture_local(*i, ptr);
                self.stack.push((
                    ptr,
                    Ty::Ref(
                        crate::op::Ty::arc(self.locals[*i as usize].1.clone()),
                        *mutable,
                    ),
                ));
            }
            Op::ReadRef(ty) => {
                let (reference, _) = self.stack.pop().ok_or("reference stack underflow")?;
                let value = self.read_unpacked_reference(reference, ty);
                let value = if ty.can_copy() {
                    self.snapshot_inline(value, ty)
                } else {
                    value
                };
                if let Some(retain) = self.retain(value, ty) {
                    self.slot_copies.push((value, Some(retain)));
                }
                self.stack.push((value, ty.clone()));
            }
            Op::Reborrow(ty) => {
                self.stack.last_mut().ok_or("reference stack underflow")?.1 = ty.clone();
            }
            Op::WriteRef(ty) | Op::FillRef(ty) => {
                let (reference, _) = self.stack.pop().ok_or("reference stack underflow")?;
                let (value, _) = self.pop_typed(ty.clone())?;
                // An unmanaged old value owns nothing to release, and filled
                // storage holds none.
                if ty.managed() && matches!(op, Op::WriteRef(_)) {
                    let old = self.read_typed_reference(reference, ty);
                    self.release(old, ty);
                }
                self.write_reference(reference, value, ty);
            }
            Op::ReplaceRef(ty) => {
                let (reference, _) = self.stack.pop().ok_or("reference stack underflow")?;
                let (value, _) = self.pop_typed(ty.clone())?;
                let old = self.read_unpacked_reference(reference, ty);
                // Inline field storage is overwritten below; relocate the old
                // owner without retaining it or running its destructor.
                let old = self.snapshot_inline(old, ty);
                self.write_reference(reference, value, ty);
                self.stack.push((old, ty.clone()));
            }
            Op::Collection(operation) => {
                self.fresh_load = fresh_load;
                let lowered = self.lower_collection(operation);
                self.fresh_load = None;
                lowered?
            }
            Op::ClosureNew(t) => self.lower_closure_new(t)?,
            Op::ClosureCall(t) => self.lower_closure_call(t)?,
            Op::BoxedCallableNew(source, adapter, sig, mode) => {
                self.lower_boxed_callable_new(source, adapter, sig, *mode)?
            }
            Op::BoxedCallableCall(sig, mode) => self.lower_boxed_callable_call(sig, *mode)?,
            Op::BoxedCallableTake(source, sig) => self.lower_boxed_callable_take(source, sig)?,
            Op::ProtocolBoxNew(source, adapters, protocol) => {
                self.lower_protocol_box_new(source, adapters, protocol)?
            }
            Op::ProtocolBoxCall(protocol, index) => {
                self.lower_protocol_box_call(protocol, *index)?
            }
            Op::Class(operation) => self.lower_class(operation)?,
            Op::Enum(operation) => {
                self.fresh_load = fresh_load;
                let lowered = self.lower_enum(operation);
                self.fresh_load = None;
                lowered?
            }
            Op::Split(t, tag) => self.lower_split(t, *tag)?,
            Op::SplitClass(t) => self.lower_split_class(t)?,
            Op::Box(operation) => self.lower_box(operation)?,
            Op::Yield(ty) => self.lower_yield(ty)?,
            Op::Next(i) => self.lower_next(*i)?,
            Op::DropLocal(i) => self.drop_local(*i),
            Op::EmptyLocal(i) => {
                if !self.clear_simd_local(*i) {
                    let ty = self.locals[*i as usize].1.clone();
                    let zero = self.empty_slot(&ty);
                    self.write_local(*i, zero);
                }
            }
            Op::MoveLocal(i) => {
                let value = self.read_local(*i);
                let ty = self.locals[*i as usize].1.clone();
                let value = if self.moves.immediate(op) {
                    value
                } else if self.moves.in_place(op, &ty) {
                    self.moves.pending.push(value);
                    value
                } else {
                    self.snapshot_inline(value, &ty)
                };
                if !self.clear_simd_local(*i) {
                    let zero = self.empty_slot(&ty);
                    self.write_local(*i, zero);
                }
                self.stack.push((value, ty));
            }
            Op::Unreachable => {
                self.bcx.ins().trap(TrapCode::unwrap_user(1));
                self.terminated = true;
            }
            Op::Loop { condition, body } => self.lower_loop(condition, body)?,
            Op::PushInt(value) => {
                let ty = Ty::from(*value);
                let v = self
                    .bcx
                    .ins()
                    .iconst(clif_type(ty.clone()), int_value_bits(*value));
                self.stack.push((v, ty));
            }
            Op::PushFloat { bits, ty } => {
                let value =
                    if *ty == Ty::F32 {
                        self.bcx.ins().f32const(
                            cranelift_codegen::ir::immediates::Ieee32::with_bits(*bits as u32),
                        )
                    } else {
                        self.bcx
                            .ins()
                            .f64const(cranelift_codegen::ir::immediates::Ieee64::with_bits(*bits))
                    };
                self.stack.push((value, ty.clone()));
            }
            Op::PushUnit => {
                let value = self.bcx.ins().iconst(types::I64, 0);
                self.stack.push((value, Ty::Unit));
            }
            Op::PipelineToken(item, id) => {
                let value = self.bcx.ins().iconst(types::I64, 0);
                self.stack.push((value, Ty::Iter(item.clone(), *id)));
            }
            Op::FloatNeg => {
                let (value, ty) = self.stack.pop().ok_or("empty float negation")?;
                let value = self.float_neg(value);
                self.stack.push((value, ty));
            }
            Op::PushBool(b) => {
                let v = self.bcx.ins().iconst(types::I8, if *b { 1 } else { 0 });
                self.stack.push((v, Ty::Bool));
            }
            Op::PushStr(id) => self.lower_push_str(*id, Ty::Str)?,
            Op::PushBytes(id) => self.lower_push_str(*id, Ty::ByteStr)?,
            Op::Add => self.lower_add()?,
            Op::Sub => self.lower_checked_arith(ArithKind::Sub)?,
            Op::Mul => self.lower_checked_arith(ArithKind::Mul)?,
            Op::Div => self.lower_div(false, crate::numeric::Divisor::Any)?,
            Op::FloorDiv(proof) => self.lower_div(true, *proof)?,
            Op::Modulo(proof) => self.lower_modulo(*proof)?,
            Op::Assumed(op) => self.lower_assumed(op)?,
            Op::Proved(op, interval) => self.lower_proved(op, *interval)?,
            Op::Integer(kind) => self.lower_integer(*kind)?,
            Op::Numeric(operation) => self.lower_numeric(operation)?,
            Op::Eq => self.lower_eq()?,
            Op::Lt => self.int_cmp(IntCC::SignedLessThan, IntCC::UnsignedLessThan)?,
            Op::Gt => self.int_cmp(IntCC::SignedGreaterThan, IntCC::UnsignedGreaterThan)?,
            Op::Not => {
                let (v, ty) = self.pop_typed(Ty::Bool)?;
                let one = self.bcx.ins().iconst(types::I8, 1);
                let neg = self.bcx.ins().bxor(v, one);
                self.stack.push((neg, ty));
            }
            Op::Ne => self.lower_ne()?,
            Op::Le => self.int_cmp(IntCC::SignedLessThanOrEqual, IntCC::UnsignedLessThanOrEqual)?,
            Op::Ge => self.int_cmp(
                IntCC::SignedGreaterThanOrEqual,
                IntCC::UnsignedGreaterThanOrEqual,
            )?,
            Op::Drop => {
                let (value, ty) = self.stack.pop().ok_or("AOT: stack underflow on `drop`")?;
                self.release(value, &ty);
            }
            Op::Dup => {
                let value = self
                    .stack
                    .last()
                    .ok_or("AOT: stack underflow on `dup`")?
                    .clone();
                self.push_copy(value.0, value.1)?;
            }
            Op::Swap => {
                if self.stack.len() < 2 {
                    return Err(format!(
                        "AOT: stack underflow on `swap` (need 2 values, have {})",
                        self.stack.len()
                    )
                    .into());
                }
                let len = self.stack.len();
                self.stack.swap(len - 1, len - 2);
            }
            Op::Cast(target) => {
                let (v, src) = self.stack.pop().ok_or("AOT: stack underflow on cast")?;
                let cast = self.cast(v, src, target.clone());
                self.stack.push((cast, target.clone()));
            }
            Op::JoinFrame(join) => {
                let (from, to) = &**join;
                let (value, _) = self.pop_typed(from.clone())?;
                // Only the member's bytes are copied; the rest of the joined
                // storage stays unused until a larger member occupies it.
                let destination = self.inline_storage(to.inline_bytes());
                let value = self.copy_inline_to(value, from, destination);
                self.stack.push((value, to.clone()));
            }
            Op::CheckedCast(target) => self.lower_checked_cast(target)?,
            Op::TryCast(target) => self.lower_try_cast(target)?,
            Op::RangeLength(element) => self.lower_range_length(element)?,
            Op::RangeParts(element) => self.lower_range_parts(element)?,
            Op::LoadLocal(i) => {
                self.lower_load_local(*i, op)?;
                self.tags.loaded = self.stack.last().map(|&(value, _)| (value, *i));
                if let Some(FreshLoad {
                    value,
                    retain: Some(retain),
                    ..
                }) = self.fresh_load
                {
                    self.slot_copies.push((value, Some(retain)));
                }
            }
            Op::StoreLocal(i) => {
                let ty = self.locals[*i as usize].1.clone();
                let (value, _) = self.pop_typed(ty.clone())?;
                let countdown = |&(countdown, ..): &(u8, u8, _)| countdown == *i;
                if !self.counters.counted.iter().any(countdown)
                    && !self.counters.unused_range_elements.contains(i)
                {
                    if ty.managed() {
                        let old = self.read_local(*i);
                        self.release(old, &ty);
                    }
                    self.write_local(*i, value);
                }
            }
            Op::Call(name) => {
                self.lower_call(name)?;
                self.note_bounded_get(name);
            }
            Op::FunctionAddress(name, signature) => {
                let id = self
                    .user_fns
                    .get(name)
                    .ok_or("undefined function value")?
                    .id;
                let reference = self.module.declare_func_in_func(id, self.bcx.func);
                let value = self.bcx.ins().func_addr(PTR_TY, reference);
                self.stack.push((value, Ty::Callable(signature.clone())));
            }
            Op::CallIndirect(signature) => self.lower_indirect_call(signature, false)?,
            Op::TailCallIndirect(signature) => self.lower_indirect_call(signature, true)?,
            Op::ForeignCall { declaration, sig } => self.lower_foreign_call(declaration, sig)?,
            Op::ForeignNull(ty) => {
                let value = self.bcx.ins().iconst(PTR_TY, 0);
                self.stack.push((value, ty.clone()));
            }
            Op::TailCall(name) => self.lower_tail_call(name)?,
            Op::Break | Op::Continue => {
                let &(header, exit) = self
                    .loop_targets
                    .last()
                    .ok_or("loop control outside a loop")?;
                self.bcx.ins().jump(
                    if matches!(op, Op::Break) {
                        exit
                    } else {
                        header
                    },
                    &[],
                );
                self.terminated = true;
            }
            Op::Return => {
                // The results are copied out before the locals are released.
                self.moves.pending.clear();
                if self.generator.is_some() {
                    self.complete_generator();
                    return Ok(());
                }
                self.leave(self.stack.clone(), &Arc::from([]))?;
                self.terminated = true;
            }
            // `DefineFn` is hoisted into a top-level Cranelift function by
            // Pass 1 + Pass 2; at the point this lowerer sees one, the
            // body is already being emitted elsewhere and the definition
            // itself has no runtime effect.
            Op::DefineFn(_, _) => {}
            Op::Match(arms) => self.lower_match(arms)?,
            Op::If {
                then,
                elifs,
                otherwise,
            } => self.lower_if(then, elifs, otherwise)?,
            Op::Contains => self.lower_contains()?,
        }
        // A nested body's final copy cannot feed the enclosing operation.
        if !matches!(op, Op::LoadLocal(_) | Op::Dup) {
            self.fresh_load = None;
        }
        if !matches!(op, Op::LoadLocal(_)) {
            self.tags.loaded = None;
        }
        if !matches!(op, Op::Enum(crate::sum::EnumOp::Tag(_))) {
            self.tags.matched = None;
        }
        if let Op::PushStr(_) = op {
            let (literal, _) = *self.stack.last().ok_or("empty stack after a literal")?;
            self.slot_copies.push((literal, None));
        } else if !keeps_slot_copies(op) {
            self.slot_copies.clear();
        }
        Ok(())
    }

    /// Lower `Op::Contains`: pop `haystack needle`, call
    /// the bounded `plenty_contains` helper, and push the
    /// returned `i8` as Plenty `Bool`.
    fn lower_contains(&mut self) -> Result<()> {
        let needle = self
            .stack
            .pop()
            .ok_or("AOT: stack underflow on :contains")?;
        let hay = self
            .stack
            .pop()
            .ok_or("AOT: stack underflow on :contains")?;
        debug_assert_eq!(hay.1, Ty::Str);
        debug_assert_eq!(needle.1, Ty::Str);
        let contains = self
            .module
            .declare_func_in_func(self.runtime.contains, self.bcx.func);
        let needle_held = self.forget_slot_copy(needle.0);
        let hay_held = self.forget_slot_copy(hay.0);
        let inst = self.bcx.ins().call(contains, &[hay.0, needle.0]);
        let v = self.bcx.inst_results(inst)[0];
        if !hay_held {
            self.release(hay.0, &hay.1);
        }
        if !needle_held {
            self.release(needle.0, &needle.1);
        }
        self.stack.push((v, Ty::Bool));
        Ok(())
    }

    /// Lower add/sub/mul: IEEE float operations or checked integer arithmetic.
    /// Emits the matching Cranelift `*_overflow` instruction, branches
    /// on the overflow flag to the shared overflow-trap block, and
    /// switches to a fresh successor block with the result on the
    /// compile-time stack. Overflow exits with status 1 and a diagnostic
    /// through the runtime helper `plenty_trap_overflow`.
    fn lower_checked_arith(&mut self, kind: ArithKind) -> Result<()> {
        let (a, b, ty) = self.pop_pair()?;
        if ty.is_float() {
            let result = match kind {
                ArithKind::Sub => {
                    let a = self.float_left_operand(a, b);
                    self.bcx.ins().fsub(a, b)
                }
                ArithKind::Add | ArithKind::Mul => {
                    // Cranelift rematerializes a float constant in each block
                    // that uses it and, on x86-64, builds a left operand in a
                    // register with `movabs` + `movq` but reads a right one from
                    // the constant pool. Moving a non-NaN constant right is
                    // exact: only the choice between two NaN operands depends
                    // on order. `2.0 * x` becomes `x + x`, which rounds,
                    // overflows, and propagates signed zero, infinities and NaN
                    // identically (issue #370).
                    let dfg = &self.bcx.func.dfg;
                    let constant_left = known::known_float(dfg, a).is_some_and(|c| !c.is_nan())
                        && known::known_float(dfg, b).is_none();
                    let (x, y) = if constant_left { (b, a) } else { (a, b) };
                    match kind {
                        ArithKind::Mul if known::known_float(dfg, y) == Some(2.0) => {
                            self.bcx.ins().fadd(x, x)
                        }
                        ArithKind::Mul => self.bcx.ins().fmul(x, y),
                        _ => self.bcx.ins().fadd(x, y),
                    }
                }
            };
            self.stack.push((result, ty));
            return Ok(());
        }
        let signed = is_signed(ty.clone());
        if signed && let Some(result) = self.lower_bounded_arith(kind, a, b) {
            self.stack.push((result, ty));
            return Ok(());
        }
        let (result, of) = match self.compared_add_sub(kind, signed, a, b) {
            Some(checked) => checked,
            None => match (kind, signed) {
                (ArithKind::Add, true) => self.bcx.ins().sadd_overflow(a, b),
                (ArithKind::Add, false) => self.bcx.ins().uadd_overflow(a, b),
                (ArithKind::Sub, true) => self.bcx.ins().ssub_overflow(a, b),
                (ArithKind::Sub, false) => self.bcx.ins().usub_overflow(a, b),
                (ArithKind::Mul, true) => self.bcx.ins().smul_overflow(a, b),
                (ArithKind::Mul, false) => self.bcx.ins().umul_overflow(a, b),
            },
        };
        self.trap_if(of, TrapKind::Overflow)?;
        // A sum or product of nonnegative operands that did not overflow is
        // nonnegative: `range(i + 1, n)` starts at a nonnegative index.
        if signed
            && matches!(kind, ArithKind::Add | ArithKind::Mul)
            && self.nonnegative_operand(a)
            && self.nonnegative_operand(b)
        {
            self.counters.nonnegative.insert(result);
        }
        self.stack.push((result, ty));
        Ok(())
    }

    /// Checked add or subtract with an overflow flag that is an `icmp`,
    /// where one exists: unsigned subtraction, and signed operations with a
    /// constant right operand (or left, for addition). `None` leaves the
    /// operation to the `*_overflow` instruction.
    ///
    /// The x86-64 backend branches on the flags of every `*_overflow`
    /// instruction (`add; jo`, issue #934), so only the proven counter step
    /// applies there. The AArch64 backend fuses `brif` with the flag of
    /// `uadd_overflow`, `umul_overflow` and `smul_overflow`, but
    /// materializes the others (`cset`, then a test) where an `icmp` becomes
    /// `cmp; b.cc`. In a large program every check's bytes stream through
    /// the instruction cache (issue #425).
    ///
    /// The optimizer rematerializes an add or subtract of a constant in each
    /// block that uses it, so a comparison of such a result would compute it
    /// a second time after the branch. Optimized code keeps the flag there.
    fn compared_add_sub(
        &mut self,
        kind: ArithKind,
        signed: bool,
        a: cranelift_codegen::ir::Value,
        b: cranelift_codegen::ir::Value,
    ) -> Option<(cranelift_codegen::ir::Value, cranelift_codegen::ir::Value)> {
        let dfg = &self.bcx.func.dfg;
        if signed && kind == ArithKind::Add && dfg.value_type(a) == types::I64 {
            let index = if known::known_signed(dfg, b) == Some(1) {
                Some(a)
            } else if known::known_signed(dfg, a) == Some(1) {
                Some(b)
            } else {
                None
            };
            if index.is_some_and(|index| {
                self.counters
                    .checked
                    .index_below_max(self.bcx.current_block(), dfg.resolve_aliases(index))
            }) {
                let sum = self.bcx.ins().iadd(a, b);
                let overflow = self.bcx.ins().iconst(types::I8, 0);
                return Some((sum, overflow));
            }
        }
        if self.module.fuses_overflow_flags() {
            return None;
        }
        let dfg = &self.bcx.func.dfg;
        let constant_operand =
            known::known_int(dfg, a).is_some() || known::known_int(dfg, b).is_some();
        let rematerialized = self.module.optimizes() && constant_operand;
        match (kind, signed) {
            // A borrow happens exactly when the subtrahend is larger. The
            // comparison reads only the operands.
            (ArithKind::Sub, false) => {
                let of = self.bcx.ins().icmp(IntCC::UnsignedLessThan, a, b);
                let difference = self.bcx.ins().isub(a, b);
                Some((difference, of))
            }
            // Adding a positive constant (or subtracting a negative one)
            // overflows exactly when the wrapped result falls below `x`;
            // the opposite sign, exactly when it rises above.
            (ArithKind::Add | ArithKind::Sub, true) if !rematerialized => {
                let (x, c, constant) = match known::known_signed(dfg, b) {
                    Some(constant) => (a, b, constant),
                    None if kind == ArithKind::Add => (b, a, known::known_signed(dfg, a)?),
                    None => return None,
                };
                let result = match kind {
                    ArithKind::Add => self.bcx.ins().iadd(x, c),
                    _ => self.bcx.ins().isub(x, c),
                };
                let of = match (constant.signum(), kind) {
                    (0, _) => self.bcx.ins().iconst(types::I8, 0),
                    (1, ArithKind::Add) | (-1, ArithKind::Sub) => {
                        self.bcx.ins().icmp(IntCC::SignedLessThan, result, x)
                    }
                    _ => self.bcx.ins().icmp(IntCC::SignedGreaterThan, result, x),
                };
                Some((result, of))
            }
            _ => None,
        }
    }

    /// Lower a loop counter step that [`induction`] proved cannot overflow.
    fn lower_proven_step(&mut self, op: &Op) -> Result<()> {
        let (a, b, ty) = self.pop_int_pair()?;
        let result = match op {
            Op::Add
            | Op::CheckedArith {
                operation: crate::numeric::Checked::Add,
                ..
            } => self.bcx.ins().iadd(a, b),
            Op::Sub
            | Op::CheckedArith {
                operation: crate::numeric::Checked::Sub,
                ..
            } => self.bcx.ins().isub(a, b),
            _ => return Err("AOT: proven loop step is not an add or subtract".into()),
        };
        // The proof excludes overflow, so a sum of nonnegative operands is
        // nonnegative: `range(i + 1, n)` starts at a nonnegative index.
        if matches!(op, Op::Add | Op::CheckedArith { .. })
            && is_signed(ty.clone())
            && self.nonnegative_operand(a)
            && self.nonnegative_operand(b)
            && !matches!(
                op,
                Op::CheckedArith {
                    operation: crate::numeric::Checked::Sub,
                    ..
                }
            )
        {
            self.counters.nonnegative.insert(result);
        }
        self.stack.push((result, ty));
        Ok(())
    }

    /// Records the entry values of the first `inputs` locals that are shared
    /// list parameters; see [`induction::Bounds`].
    fn note_stable_inputs(&mut self, inputs: usize) {
        for local in 0..inputs as u8 {
            let ty = &self.locals[local as usize].1;
            let shared_list = matches!(ty, Ty::Ref(inner, false) if matches!(**inner, Ty::List(_)));
            if shared_list && self.local_address(local).is_none() {
                let value = self.read_local(local);
                let value = self.bcx.func.dfg.resolve_aliases(value);
                self.counters.bounds.stable_lists.insert(value);
            }
        }
    }

    /// After a call of the builtin `Bounded[T, lo, hi].get`, records the
    /// type's bounds for the result: the accessor returns the field.
    fn note_bounded_get(&mut self, name: &str) {
        let Some(decl) = self.user_fns.get(name) else {
            return;
        };
        let [(_, Ty::Ref(owner, _))] = decl.sig.inputs.as_slice() else {
            return;
        };
        let Ty::Class(class) = &**owner else {
            return;
        };
        if class.get().bounds.is_none()
            || !decl.standard_library
            || name != crate::record::method(&class.name, "get")
        {
            return;
        }
        let class = class.clone();
        if let Some((value, ty)) = self.stack.pop() {
            let value = self.bounded_value(&class, value);
            self.stack.push((value, ty));
        }
    }

    /// Records the facts of local `i` for `value`, just read from it.
    pub(super) fn note_local(&mut self, i: u8, value: cranelift_codegen::ir::Value) {
        if self.counters.nonnegative_locals.contains(&i) {
            self.counters.nonnegative.insert(value);
        }
        let carried = self.counters.remainder_locals.iter();
        if let Some(&(_, limit)) = carried.rev().find(|(l, _)| *l == i) {
            self.counters.nonnegative.insert(value);
            self.counters.at_most.insert(value, limit);
        }
        self.note_bounds(i, value);
    }

    /// Records what [`induction::Bounds`] knows about `value`, just read
    /// from local `i`.
    fn note_bounds(&mut self, i: u8, value: cranelift_codegen::ir::Value) {
        let bounds = &mut self.counters.bounds;
        if let Some(&(_, words)) = bounds.parameter_locals.iter().rev().find(|(l, _)| *l == i) {
            self.counters.reference_words.insert(value, words);
        }
        let bounds = &mut self.counters.bounds;
        let entry = bounds.invariant_locals.iter().rev().find(|(l, _)| *l == i);
        if let Some(&(_, entry)) = entry {
            bounds.canonical.insert(value, entry);
            // The local holds its entry value throughout the loop, so the
            // entry value's facts hold for this read.
            if self.counters.nonnegative.contains(&entry) {
                self.counters.nonnegative.insert(value);
            }
            if let Some(&limit) = self.counters.at_most.get(&entry) {
                self.counters.at_most.insert(value, limit);
            }
        }
        let bounds = &mut self.counters.bounds;
        if let Some(&(_, stop)) = bounds.below_locals.iter().rev().find(|(l, _)| *l == i) {
            bounds.below.insert(value, stop);
            let stop = bounds.canonical(&self.bcx.func.dfg, stop);
            // A nonnegative value below `stop` is at most one less.
            if self.counters.nonnegative.contains(&value)
                && let Some(limit) = self.upper_bound(stop)
                && limit > 0
            {
                self.counters.at_most.insert(value, limit - 1);
            }
        }
    }

    /// The largest value a signed integer known to be nonnegative can hold:
    /// its recorded bound, its constant, or its type's maximum.
    fn upper_bound(&self, value: cranelift_codegen::ir::Value) -> Option<u64> {
        let dfg = &self.bcx.func.dfg;
        let resolved = dfg.resolve_aliases(value);
        let facts = &self.counters;
        if let Some(&limit) = facts.at_most.get(&value).or(facts.at_most.get(&resolved)) {
            return Some(limit);
        }
        if let Some(constant) = known::known_signed(dfg, value) {
            return u64::try_from(constant).ok();
        }
        if let Some(limit) = known::zero_extended_max(dfg, value) {
            return Some(limit);
        }
        self.nonnegative_operand(value)
            .then(|| signed_max(dfg.value_type(value)))
    }

    /// Signed `a + b` or `a * b` when the operands' bounds prove that it
    /// cannot overflow, and signed `a - b` of nonnegative operands, which
    /// never can: the plain instruction, with the result's bound recorded.
    pub(super) fn lower_bounded_arith(
        &mut self,
        kind: ArithKind,
        a: cranelift_codegen::ir::Value,
        b: cranelift_codegen::ir::Value,
    ) -> Option<cranelift_codegen::ir::Value> {
        // A nonnegative value plus a negative constant stays in range.
        if kind == ArithKind::Add {
            let dfg = &self.bcx.func.dfg;
            let negative = |v| known::known_signed(dfg, v).is_some_and(|c| c < 0);
            if (negative(b) && self.nonnegative_operand(a))
                || (negative(a) && self.nonnegative_operand(b))
            {
                return Some(self.bcx.ins().iadd(a, b));
            }
        }
        let (x, y) = (self.upper_bound(a)?, self.upper_bound(b)?);
        let limit = match kind {
            ArithKind::Add => x.checked_add(y),
            ArithKind::Mul => x.checked_mul(y),
            ArithKind::Sub => None,
        };
        let max = signed_max(self.bcx.func.dfg.value_type(a));
        let result = match kind {
            ArithKind::Sub => return Some(self.bcx.ins().isub(a, b)),
            _ if limit.is_none_or(|limit| limit > max) => return None,
            ArithKind::Add => self.bcx.ins().iadd(a, b),
            ArithKind::Mul => self.bcx.ins().imul(a, b),
        };
        self.counters.nonnegative.insert(result);
        self.counters.at_most.insert(result, limit?);
        Some(result)
    }

    fn nonnegative_operand(&self, value: cranelift_codegen::ir::Value) -> bool {
        let dfg = &self.bcx.func.dfg;
        self.counters.nonnegative.contains(&value)
            || induction::nonnegative_constant(dfg, value)
            || known::zero_extended_max(dfg, value).is_some()
    }

    fn nonnegative_division(
        &self,
        a: cranelift_codegen::ir::Value,
        b: cranelift_codegen::ir::Value,
        proof: crate::numeric::Divisor,
    ) -> bool {
        self.nonnegative_operand(a)
            && (proof == crate::numeric::Divisor::Positive || self.nonnegative_operand(b))
    }

    fn lower_integer(&mut self, kind: IntegerOp) -> Result<()> {
        if kind == IntegerOp::Not {
            let (value, ty) = self.stack.pop().ok_or("empty bitwise complement")?;
            let result = self.bcx.ins().bnot(value);
            self.stack.push((result, ty));
            return Ok(());
        }
        let carry = if kind == IntegerOp::CarryingAdd {
            Some(self.stack.pop().ok_or("missing carry")?.0)
        } else {
            None
        };
        let (a, b, ty) = self.pop_pair()?;
        if kind == IntegerOp::WideningMul {
            let low = self.bcx.ins().imul(a, b);
            let high = self.bcx.ins().umulhi(a, b);
            self.stack.extend([(low, Ty::U64), (high, Ty::U64)]);
            return Ok(());
        }
        if let Some(carry) = carry {
            let sum = self.bcx.ins().iadd(a, b);
            let first = self.bcx.ins().icmp(IntCC::UnsignedLessThan, sum, a);
            let carry = self.bcx.ins().uextend(types::I64, carry);
            let total = self.bcx.ins().iadd(sum, carry);
            let second = self.bcx.ins().icmp(IntCC::UnsignedLessThan, total, sum);
            let overflow = self.bcx.ins().bor(first, second);
            self.stack.extend([(total, Ty::U64), (overflow, Ty::Bool)]);
            return Ok(());
        }
        if matches!(kind, IntegerOp::ShiftLeft | IntegerOp::ShiftRight) {
            // Unsigned comparison rejects negative signed counts as well.
            let width = clif_type(ty.clone()).bits();
            let invalid =
                self.bcx
                    .ins()
                    .icmp_imm_s(IntCC::UnsignedGreaterThanOrEqual, b, i64::from(width));
            self.trap_if(invalid, TrapKind::Shift)?;
        }
        let result = match kind {
            IntegerOp::And => self.bcx.ins().band(a, b),
            IntegerOp::Or => self.bcx.ins().bor(a, b),
            IntegerOp::Xor => self.bcx.ins().bxor(a, b),
            IntegerOp::ShiftLeft => self.bcx.ins().ishl(a, b),
            IntegerOp::ShiftRight if is_signed(ty.clone()) => self.bcx.ins().sshr(a, b),
            IntegerOp::ShiftRight => self.bcx.ins().ushr(a, b),
            IntegerOp::WrappingAdd => self.bcx.ins().iadd(a, b),
            IntegerOp::WrappingSub => self.bcx.ins().isub(a, b),
            IntegerOp::WrappingMul => self.bcx.ins().imul(a, b),
            // Cranelift masks the count to the operand width.
            IntegerOp::RotateLeft => self.bcx.ins().rotl(a, b),
            IntegerOp::RotateRight => self.bcx.ins().rotr(a, b),
            IntegerOp::Not | IntegerOp::WideningMul | IntegerOp::CarryingAdd => unreachable!(),
        };
        self.stack.push((result, ty));
        Ok(())
    }

    /// An [`Op::Proved`] operation: the plain instruction, with the bound
    /// the checker proved recorded for the operations that use the result.
    fn lower_proved(&mut self, op: &Op, interval: crate::interval::Interval) -> Result<()> {
        if !matches!(
            op,
            Op::Add
                | Op::Sub
                | Op::Mul
                | Op::Integer(IntegerOp::ShiftLeft | IntegerOp::ShiftRight)
                | Op::CheckedCast(_)
        ) {
            return Err(format!("AOT: `Proved` cannot hold {op:?}").into());
        }
        let existing = self.bcx.func.dfg.num_values();
        self.lower_assumed(op)?;
        let Some((value, ty)) = self.stack.last() else {
            return Err("AOT: stack underflow on proved arithmetic".into());
        };
        let mut value = *value;
        // The bound facts describe a value's bits read as a signed integer,
        // which an unsigned value within the signed range also satisfies.
        let limit = u64::try_from(interval.hi)
            .ok()
            .filter(|limit| *limit <= signed_max(self.bcx.func.dfg.value_type(value)));
        let (true, true, Some(limit)) = (ty.is_int(), interval.lo >= 0, limit) else {
            return Ok(());
        };
        // A cast can return a value that existed before it: its operand,
        // when the widths match, or the word its operand was truncated
        // from. A fact holds wherever its value is used, and that value is
        // also used where the interval does not hold, such as outside the
        // `if` that narrowed it (issue #976). Facts the value lacks then go
        // on a copy, which the optimizer folds away.
        if value.as_u32() < existing as u32 {
            let known = self.nonnegative_operand(value)
                && self.upper_bound(value).is_some_and(|known| known <= limit);
            if known {
                return Ok(());
            }
            value = self.bcx.ins().iadd_imm_s(value, 0);
            if let Some(top) = self.stack.last_mut() {
                top.0 = value;
            }
        }
        self.counters.nonnegative.insert(value);
        let limit = self
            .counters
            .at_most
            .get(&value)
            .map_or(limit, |&l| l.min(limit));
        self.counters.at_most.insert(value, limit);
        Ok(())
    }

    /// An [`Op::Assumed`] operation: the plain instruction, without
    /// the check that would trap.
    fn lower_assumed(&mut self, op: &Op) -> Result<()> {
        match op {
            Op::Collection(operation) if operation.assumable_index() => {
                self.assumed_index = true;
                let result = self.lower_collection(operation);
                self.assumed_index = false;
                result?;
            }
            Op::Add | Op::Sub | Op::Mul => {
                let (a, b, ty) = self.pop_int_pair()?;
                let result = match op {
                    Op::Add => self.bcx.ins().iadd(a, b),
                    Op::Sub => self.bcx.ins().isub(a, b),
                    _ => self.bcx.ins().imul(a, b),
                };
                self.stack.push((result, ty));
            }
            // Cranelift masks the count to the operand width.
            Op::Integer(kind @ (IntegerOp::ShiftLeft | IntegerOp::ShiftRight)) => {
                let (a, b, ty) = self.pop_int_pair()?;
                let result = match kind {
                    IntegerOp::ShiftLeft => self.bcx.ins().ishl(a, b),
                    _ if is_signed(ty.clone()) => self.bcx.ins().sshr(a, b),
                    _ => self.bcx.ins().ushr(a, b),
                };
                self.stack.push((result, ty));
            }
            Op::CheckedCast(target) => {
                let (value, source) = self.stack.pop().ok_or("AOT: stack underflow on cast")?;
                let converted = self.cast(value, source, target.clone());
                self.stack.push((converted, target.clone()));
            }
            _ => return Err(format!("AOT: `Assumed` cannot hold {op:?}").into()),
        }
        Ok(())
    }

    /// Check divisor zero and signed INT_MIN/-1 before emitting division,
    /// so both failures produce runtime diagnostics instead of hardware
    /// traps.
    fn lower_div(&mut self, floor: bool, proof: crate::numeric::Divisor) -> Result<()> {
        let (a, b, ty) = self.pop_pair()?;
        if ty.is_float() {
            let a = self.float_left_operand(a, b);
            let value = self.bcx.ins().fdiv(a, b);
            self.stack.push((value, ty));
            return Ok(());
        }
        let cty = clif_type(ty.clone());

        if proof.may_be_zero() {
            let zero = self.bcx.ins().iconst(cty, 0);
            let b_is_zero = self.bcx.ins().icmp(IntCC::Equal, b, zero);
            self.trap_if(b_is_zero, TrapKind::DivZero)?;
        }

        let signed = is_signed(ty.clone()) && !self.nonnegative_division(a, b, proof);
        if signed && proof.may_be_minus_one() {
            // Only one signed-division overflow case exists: INT_MIN / -1.
            // (Result `-INT_MIN` is not representable at the same width.)
            let int_min = match ty {
                Ty::I8 => i64::from(i8::MIN),
                Ty::I16 => i64::from(i16::MIN),
                Ty::I32 => i64::from(i32::MIN),
                Ty::I64 => i64::MIN,
                _ => unreachable!("signed integer type"),
            };
            let int_min_v = self.bcx.ins().iconst(cty, int_min);
            let neg_one_v = self.bcx.ins().iconst(cty, -1);
            let a_is_min = self.bcx.ins().icmp(IntCC::Equal, a, int_min_v);
            let b_is_neg_one = self.bcx.ins().icmp(IntCC::Equal, b, neg_one_v);
            let overflow = self.bcx.ins().band(a_is_min, b_is_neg_one);
            self.trap_if(overflow, TrapKind::Overflow)?;
        }

        let v = if !signed {
            let quotient = self.unsigned_quotient(a, b);
            // The quotient is at most the dividend, divided by a constant
            // divisor. An unsigned dividend has a bound only when a
            // remainder or a proved operation recorded one.
            if let Some(limit) = self.upper_bound(a) {
                let divisor = known::known_signed(&self.bcx.func.dfg, b)
                    .and_then(|b| u64::try_from(b).ok())
                    .filter(|&b| b > 0)
                    .unwrap_or(1);
                self.counters.nonnegative.insert(quotient);
                self.counters.at_most.insert(quotient, limit / divisor);
            }
            quotient
        } else if floor {
            self.floored(a, b, proof == crate::numeric::Divisor::Positive)
        } else {
            self.bcx.ins().sdiv(a, b)
        };
        self.stack.push((v, ty));
        Ok(())
    }

    /// Python-style modulo has the divisor's sign, including negative divisors.
    fn lower_modulo(&mut self, proof: crate::numeric::Divisor) -> Result<()> {
        let (a, b, ty) = self.pop_int_pair()?;
        if proof.may_be_zero() {
            let zero = self.bcx.ins().iconst(clif_type(ty.clone()), 0);
            let is_zero = self.bcx.ins().icmp(IntCC::Equal, b, zero);
            self.trap_if(is_zero, TrapKind::DivZero)?;
        }
        let result = if is_signed(ty.clone()) && !self.nonnegative_division(a, b, proof) {
            // INT_MIN % -1 is zero, so avoid a hardware division overflow.
            let divisor = if !proof.may_be_minus_one() {
                b
            } else {
                let minus_one = self.bcx.ins().icmp_imm_s(IntCC::Equal, b, -1);
                let one = self.bcx.ins().iconst(clif_type(ty.clone()), 1);
                self.bcx.ins().select(minus_one, one, b)
            };
            self.floored_remainder(a, divisor, b, proof == crate::numeric::Divisor::Positive)
        } else {
            self.unsigned_remainder(a, b)
        };
        self.note_remainder(result, b, &ty, proof);
        self.stack.push((result, ty));
        Ok(())
    }

    /// Records that a remainder by a positive divisor is nonnegative and
    /// below the divisor.
    ///
    /// An unsigned divisor is positive wherever the remainder exists. The
    /// bound facts describe a value's bits read as a signed integer, so an
    /// unsigned remainder is recorded only when its limit is within the
    /// signed range of its width.
    pub(super) fn note_remainder(
        &mut self,
        remainder: cranelift_codegen::ir::Value,
        b: cranelift_codegen::ir::Value,
        ty: &Ty,
        proof: crate::numeric::Divisor,
    ) {
        let dfg = &self.bcx.func.dfg;
        let signed = is_signed(ty.clone());
        let constant = if signed {
            known::known_signed(dfg, b).and_then(|b| u64::try_from(b).ok())
        } else {
            known::known_int(dfg, b)
        }
        .filter(|b| *b > 0);
        if signed && constant.is_none() && proof != crate::numeric::Divisor::Positive {
            return;
        }
        let limit = constant
            .or_else(|| self.counters.at_most.get(&b).copied())
            .and_then(|divisor| divisor.checked_sub(1))
            .filter(|limit| *limit <= signed_max(dfg.value_type(remainder)));
        if signed || limit.is_some() {
            self.counters.nonnegative.insert(remainder);
        }
        if let Some(limit) = limit {
            self.counters.at_most.insert(remainder, limit);
        }
    }

    /// Branch to a fresh trap block when `flag` is non-zero (Plenty
    /// Bool true); otherwise fall through into a sealed successor
    /// block which becomes the new current block. The trap block
    /// calls the runtime helper for `kind` (which `_Noreturn`s) and
    /// ends with a CLIF `trap` to satisfy the verifier. In an executable,
    /// a block whose site is fixed holds only a `trap` with a code of its
    /// own, which the runtime's handler maps to the same helper ([`traps`]).
    ///
    /// Checks of one kind at one source position share a trap block: it
    /// reads no SSA variable, only the position's record address, so every
    /// such check branches to the same code and the function carries one
    /// block, one helper call and one relocation per distinct trap rather
    /// than per operation. A shared block gains predecessors until the body
    /// ends, so it is sealed by [`Self::seal_trap_blocks`], not here.
    ///
    /// The trap block computes the site's address itself, so the passing
    /// path gains nothing, and is cold, so it is laid out after the body.
    ///
    /// A guard whose condition is computed from constants and is known to be
    /// false emits nothing, not even a trap-site record; see `known.rs`.
    fn trap_if(&mut self, flag: cranelift_codegen::ir::Value, kind: TrapKind) -> Result<()> {
        if known::known_int(&self.bcx.func.dfg, flag) == Some(0) {
            return Ok(());
        }
        // A site read from a shared exit's variable differs by predecessor,
        // so its trap block is not shared.
        let key = self.trap_site_offset().ok().map(|offset| (kind, offset));
        let before = self.bcx.current_block();
        let after = self.bcx.create_block();
        if let Some(&trap_block) = key.as_ref().and_then(|key| self.trap_blocks.get(key)) {
            self.bcx.ins().brif(flag, trap_block, &[], after, &[]);
        } else {
            let trap_block = self.bcx.create_block();
            self.bcx.ins().brif(flag, trap_block, &[], after, &[]);

            // Fill the trap block. The `brif` above terminated the
            // previous block, so this switch is legal.
            self.bcx.switch_to_block(trap_block);
            self.bcx.set_cold_block(trap_block);
            let code = match key {
                Some((_, site)) if self.runtime.signal_traps.is_some() => {
                    self.module.check_code(traps::kind(kind), site)
                }
                _ => None,
            };
            match code {
                Some(code) => {
                    self.bcx.ins().trap(code);
                }
                None => self.call_trap_helper(kind)?,
            }
            match key {
                Some(key) => {
                    self.trap_blocks.insert(key, trap_block);
                }
                None => self.bcx.seal_block(trap_block),
            }
        }

        // Continue lowering into `after`, which only `before` reaches.
        self.bcx.switch_to_block(after);
        self.bcx.seal_block(after);
        self.counters.checked.continue_to(before, after);
        Ok(())
    }

    /// Seals the shared trap blocks once the body has emitted its last
    /// branch into them. Call before the builder is finalized.
    fn seal_trap_blocks(&mut self) {
        for block in std::mem::take(&mut self.trap_blocks).into_values() {
            self.bcx.seal_block(block);
        }
    }

    /// End the current block with a call to the runtime helper for `kind`.
    fn call_trap_helper(&mut self, kind: TrapKind) -> Result<()> {
        let site = self.trap_site()?;
        let (helper, arguments) = match kind {
            TrapKind::Overflow => (self.runtime.trap_overflow, vec![site]),
            TrapKind::ArithmeticOverflow => (self.runtime.trap_arithmetic_overflow, vec![site]),
            TrapKind::DivZero => (self.runtime.trap_div_zero, vec![site]),
            TrapKind::Shift => (self.runtime.trap_shift, vec![site]),
            TrapKind::CastRange => (self.runtime.trap_cast_range, vec![site]),
            TrapKind::Unwrap { option } => {
                let option = self.bcx.ins().iconst(types::I64, i64::from(option));
                (self.runtime.trap_unwrap, vec![site, option])
            }
        };
        let local = self.module.declare_func_in_func(helper, self.bcx.func);
        self.bcx.ins().call(local, &arguments);
        self.bcx.ins().trap(TrapCode::unwrap_user(3));
        Ok(())
    }

    /// Tuples compare lexicographically with their components' operators, so
    /// a NaN component leaves them unordered as a scalar NaN is (issue #616);
    /// sorting keeps its separate total order. Scalar floats use IEEE
    /// comparisons, and scalar integers use their declared signedness.
    fn int_cmp(&mut self, signed: IntCC, unsigned: IntCC) -> Result<()> {
        let (a, b, ty) = self.pop_pair()?;
        if ty == Ty::Str || matches!(&ty, Ty::Enum(t) if t.tuple()) {
            let value = if ty == Ty::Str {
                let operation = crate::collection::CollectionOp::TextCompare;
                let order = self.collection_call(operation.opcode(), &[a, b], None)?;
                let order = self.bcx.ins().ireduce(types::I64, order);
                self.bcx.ins().icmp_imm_s(signed, order, 0)
            } else {
                // -1, 0 and 1 are ordered results and 2 is unordered, which
                // every relation rejects.
                let order = self.order_partial(a, b, &ty);
                let (cc, rhs) = match signed {
                    IntCC::SignedLessThan => (IntCC::Equal, -1),
                    IntCC::SignedLessThanOrEqual => (IntCC::SignedLessThanOrEqual, 0),
                    IntCC::SignedGreaterThan => (IntCC::Equal, 1),
                    IntCC::SignedGreaterThanOrEqual => (IntCC::UnsignedLessThanOrEqual, 1),
                    _ => unreachable!(),
                };
                self.bcx.ins().icmp_imm_s(cc, order, rhs)
            };
            for operand in [a, b] {
                if !(ty == Ty::Str && self.forget_slot_copy(operand)) {
                    self.release(operand, &ty);
                }
            }
            self.stack.push((value, Ty::Bool));
            return Ok(());
        }
        if ty.is_float() {
            let cc = match signed {
                IntCC::SignedLessThan => FloatCC::LessThan,
                IntCC::SignedLessThanOrEqual => FloatCC::LessThanOrEqual,
                IntCC::SignedGreaterThan => FloatCC::GreaterThan,
                IntCC::SignedGreaterThanOrEqual => FloatCC::GreaterThanOrEqual,
                _ => unreachable!(),
            };
            let value = self.float_compare(cc, a, b);
            self.stack.push((value, Ty::Bool));
            return Ok(());
        }
        let cc = if is_signed(ty.clone()) {
            signed
        } else {
            unsigned
        };
        let v = self.bcx.ins().icmp(cc, a, b);
        self.stack.push((v, Ty::Bool));
        Ok(())
    }

    /// Pop the top two values, requiring them to share the same integer
    /// type. The checker has already enforced this; the defensive arm is
    /// a panic so a future Op-stream constructed without the checker
    /// surfaces the bug loudly.
    fn pop_int_pair(
        &mut self,
    ) -> Result<(
        cranelift_codegen::ir::Value,
        cranelift_codegen::ir::Value,
        Ty,
    )> {
        let (b, b_ty) = self.stack.pop().ok_or("AOT: stack underflow")?;
        let (a, a_ty) = self.stack.pop().ok_or("AOT: stack underflow")?;
        if a_ty != b_ty || !a_ty.is_int() {
            panic!("AOT lowering reached an arithmetic op with mismatched or non-int operands");
        }
        Ok((a, b, a_ty))
    }

    /// Pop the top two values; their types must match but may be any.
    fn pop_pair(
        &mut self,
    ) -> Result<(
        cranelift_codegen::ir::Value,
        cranelift_codegen::ir::Value,
        Ty,
    )> {
        let (b, b_ty) = self.stack.pop().ok_or("AOT: stack underflow")?;
        let (a, a_ty) = self.stack.pop().ok_or("AOT: stack underflow")?;
        debug_assert_eq!(a_ty, b_ty);
        Ok((a, b, a_ty))
    }

    /// Pop one value, requiring it to have the given type.
    fn pop_typed(&mut self, expected: Ty) -> Result<(cranelift_codegen::ir::Value, Ty)> {
        let (v, ty) = self.stack.pop().ok_or("AOT: stack underflow")?;
        debug_assert_eq!(ty, expected);
        Ok((v, ty))
    }

    /// Emit the cast: widen with sign- or zero-extend (depending on the
    /// source's signedness), narrow with `ireduce`, leave bit-equal-width
    /// pairs untouched (Cranelift doesn't model signedness in the type).
    fn cast(
        &mut self,
        v: cranelift_codegen::ir::Value,
        from: Ty,
        to: Ty,
    ) -> cranelift_codegen::ir::Value {
        if from == to {
            return v;
        }
        if let Some(constant) = self.constant_cast(v, &from, &to) {
            return constant;
        }
        let target = clif_type(to.clone());
        if from.is_float() && to.is_float() {
            return if to == Ty::F64 {
                self.bcx.ins().fpromote(target, v)
            } else {
                self.bcx.ins().fdemote(target, v)
            };
        }
        if to.is_float() {
            return if is_signed(from) {
                self.bcx.ins().fcvt_from_sint(target, v)
            } else {
                self.bcx.ins().fcvt_from_uint(target, v)
            };
        }
        if from.is_float() {
            let wide = if target.bits() < 32 {
                types::I32
            } else {
                target
            };
            let mut value = if is_signed(to.clone()) {
                self.bcx.ins().fcvt_to_sint_sat(wide, v)
            } else {
                self.bcx.ins().fcvt_to_uint_sat(wide, v)
            };
            if target != wide {
                let (min, end) = to.int_range().unwrap();
                let max = self.bcx.ins().iconst(wide, (end - 1) as i64);
                value = if is_signed(to) {
                    let min = self.bcx.ins().iconst(wide, min as i64);
                    let above = self.bcx.ins().smax(value, min);
                    self.bcx.ins().smin(above, max)
                } else {
                    self.bcx.ins().umin(value, max)
                };
                value = self.bcx.ins().ireduce(target, value);
            }
            return value;
        }
        let from_bits = width_bits(from.clone());
        let to_bits = width_bits(to.clone());
        if from_bits == to_bits {
            return v;
        }
        let to_clif = clif_type(to);
        if to_bits > from_bits {
            if let Some(word) = self.extended_word(v, is_signed(from.clone()), to_clif) {
                return word;
            }
            if is_signed(from) {
                self.bcx.ins().sextend(to_clif, v)
            } else {
                self.bcx.ins().uextend(to_clif, v)
            }
        } else {
            self.bcx.ins().ireduce(to_clif, v)
        }
    }

    /// The `wide` word `narrow` was just truncated from, when that word
    /// extends `narrow`'s own bits as the cast would. A scalar read from
    /// memory is a widened word truncated to its type, so `i64(*byte)` is
    /// that word: extending the truncation again would leave a second
    /// extension Cranelift does not fold (issue #760).
    fn extended_word(
        &self,
        narrow: cranelift_codegen::ir::Value,
        signed: bool,
        wide: types::Type,
    ) -> Option<cranelift_codegen::ir::Value> {
        use cranelift_codegen::ir::{InstructionData, Opcode, ValueDef};
        let dfg = &self.bcx.func.dfg;
        let unary = |value| match dfg.value_def(dfg.resolve_aliases(value)) {
            ValueDef::Result(inst, _) => match dfg.insts[inst] {
                InstructionData::Unary { opcode, arg } => Some((opcode, arg)),
                _ => None,
            },
            _ => None,
        };
        let (Opcode::Ireduce, word) = unary(narrow)? else {
            return None;
        };
        let (extend, source) = unary(word)?;
        let expected = if signed {
            Opcode::Sextend
        } else {
            Opcode::Uextend
        };
        (extend == expected
            && dfg.value_type(source) == dfg.value_type(narrow)
            && dfg.value_type(word) == wide)
            .then_some(word)
    }

    /// Lower `Op::PushStr` or `Op::PushBytes`: emit `global_value` for the
    /// data symbol that holds this literal's bytes, push the address (typed
    /// as `ty`) onto the compile-time stack.
    fn lower_push_str(&mut self, id: StrId, ty: Ty) -> Result<()> {
        let data_id = *self
            .str_data
            .literals
            .get(&id)
            .ok_or_else(|| -> Box<dyn Error> {
                // `declare_str_data` is supposed to register every StrId
                // reachable through ops; missing here means the collection
                // walk missed an op variant.
                format!("AOT: PushStr({id:?}) without a declared data symbol").into()
            })?;
        let gv = self.module.declare_data_in_func(data_id, self.bcx.func);
        let addr = self.bcx.ins().symbol_value(PTR_TY, gv);
        if ty == Ty::ByteStr {
            self.counters
                .byte_literals
                .insert(addr, self.str_data.byte_lens[&id]);
        }
        self.stack.push((addr, ty));
        Ok(())
    }

    /// Add numbers with checked integer or IEEE float arithmetic; concatenate
    /// strings through the counted-string runtime.
    fn lower_add(&mut self) -> Result<()> {
        let len = self.stack.len();
        if len >= 2 && self.stack[len - 1].1 == Ty::Str && self.stack[len - 2].1 == Ty::Str {
            let b = self.stack.pop().expect("len >= 2").0;
            let a = self.stack.pop().expect("len >= 2").0;
            let concat = self
                .module
                .declare_func_in_func(self.runtime.concat, self.bcx.func);
            let inst = self.bcx.ins().call(concat, &[a, b]);
            let v = self.bcx.inst_results(inst)[0];
            self.release(a, &Ty::Str);
            self.release(b, &Ty::Str);
            self.stack.push((v, Ty::Str));
            return Ok(());
        }
        self.lower_checked_arith(ArithKind::Add)
    }

    /// Lower equality and inequality. Strings use the runtime content
    /// comparison; integers and Bools use CLIF's fixed-width `icmp`.
    fn lower_eq(&mut self) -> Result<()> {
        self.lower_equality(IntCC::Equal, false)
    }

    fn lower_ne(&mut self) -> Result<()> {
        self.lower_equality(IntCC::NotEqual, true)
    }

    fn lower_equality(&mut self, cc: IntCC, negate_string_result: bool) -> Result<()> {
        if self
            .stack
            .last()
            .is_some_and(|(_, ty)| ty.uses_value_runtime() || *ty == Ty::ByteStr)
        {
            let (a, b, ty) = self.pop_pair()?;
            let eq = self.collection_call(8, &[a, b], Some(&ty))?;
            self.release(a, &ty);
            self.release(b, &ty);
            let mut value = self.bcx.ins().ireduce(types::I8, eq);
            if negate_string_result {
                value = self.bcx.ins().bxor_imm_s(value, 1);
            }
            self.stack.push((value, Ty::Bool));
            return Ok(());
        }
        let len = self.stack.len();
        if len >= 2 && self.stack[len - 1].1 == Ty::Str && self.stack[len - 2].1 == Ty::Str {
            let b = self.stack.pop().expect("len >= 2").0;
            let a = self.stack.pop().expect("len >= 2").0;
            let str_eq = self
                .module
                .declare_func_in_func(self.runtime.str_eq, self.bcx.func);
            let inst = self.bcx.ins().call(str_eq, &[a, b]);
            let eq = self.bcx.inst_results(inst)[0];
            for operand in [a, b] {
                if !self.forget_slot_copy(operand) {
                    self.release(operand, &Ty::Str);
                }
            }
            let v = if negate_string_result {
                let one = self.bcx.ins().iconst(types::I8, 1);
                self.bcx.ins().bxor(eq, one)
            } else {
                eq
            };
            self.stack.push((v, Ty::Bool));
            return Ok(());
        }
        let (a, b, ty) = self.pop_pair()?;
        let v = if ty.is_float() {
            self.bcx.ins().fcmp(
                if negate_string_result {
                    FloatCC::NotEqual
                } else {
                    FloatCC::Equal
                },
                a,
                b,
            )
        } else {
            self.bcx.ins().icmp(cc, a, b)
        };
        self.stack.push((v, Ty::Bool));
        Ok(())
    }

    /// Lower `LoadLocal(i)`: read the i-th input variable and push the
    /// resulting SSA value onto the compile-time stack. The compiler
    /// only emits `LoadLocal` inside a function body, so `self.locals`
    /// is always populated when we get here.
    fn lower_load_local(&mut self, i: u8, op: &Op) -> Result<()> {
        let (_, ty) = self
            .locals
            .get(i as usize)
            .cloned()
            .ok_or_else(|| -> Box<dyn Error> {
                format!("AOT: LoadLocal({i}) has no matching input").into()
            })?;
        let v = self.read_local(i);
        let v = if ty.can_copy() && !self.moves.immediate(op) {
            self.snapshot_inline(v, &ty)
        } else {
            v
        };
        self.note_local(i, v);
        self.push_copy(v, ty)
    }

    /// A tag test can inspect an enum on the stack just as it can a
    /// local. Keep its temporary retain removable for the next operation.
    fn push_copy(&mut self, v: cranelift_codegen::ir::Value, ty: Ty) -> Result<()> {
        let block = self.bcx.current_block().ok_or("load outside a block")?;
        let before = self.bcx.func.layout.last_inst(block);
        let retain = self.retain(v, &ty);
        let counting = if matches!(ty, Ty::Enum(_)) && ty.managed() {
            let layout = &self.bcx.func.layout;
            let mut next = before.map_or(layout.first_inst(block), |inst| layout.next_inst(inst));
            std::iter::from_fn(|| {
                let inst = next?;
                next = layout.next_inst(inst);
                Some(inst)
            })
            .collect()
        } else {
            Vec::new()
        };
        self.fresh_load = (retain.is_some() || !counting.is_empty()).then_some(FreshLoad {
            value: v,
            retain,
            counting,
        });
        self.stack.push((v, ty));
        Ok(())
    }

    /// Pop the inputs for a call to `name` from the compile-time stack,
    /// returning them in call order (deepest = position 0) along with
    /// the callee's declaration.
    fn pop_call_args(
        &mut self,
        name: &str,
    ) -> Result<(&UserFn, Vec<cranelift_codegen::ir::Value>)> {
        let decl = self.user_fns.get(name).ok_or_else(|| -> Box<dyn Error> {
            // Should have been caught by the operation checker; this
            // is the defensive arm for direct-construction paths.
            format!("AOT: undefined function `{name}`").into()
        })?;
        let n = decl.sig.inputs.len();
        if self.stack.len() < n {
            return Err(format!("AOT: stack underflow calling `{name}`").into());
        }
        // Drain in stack order: the deepest popped value is `inputs[0]`,
        // in function parameter order.
        let split = self.stack.len() - n;
        let args: Vec<_> = self.stack.drain(split..).map(|(v, _)| v).collect();
        Ok((decl, args))
    }

    /// Lower `Op::Call`: emit a regular call and push each return value
    /// onto the compile-time stack with its declared `Ty`.
    fn lower_call(&mut self, name: &str) -> Result<()> {
        self.lower_call_captured(name, &[])
    }

    fn lower_call_captured(
        &mut self,
        name: &str,
        captures: &[cranelift_codegen::ir::Value],
    ) -> Result<()> {
        self.lower_call_placed(name, captures, true)
    }

    /// A call that is never lowered at its site: for a cold path inside a
    /// loop that ends in a trap. One block holding one call can leave the
    /// loop's registers alone; an inlined body spreads the cold path over
    /// blocks with successors, which constrain the loop (issue #939). The
    /// arguments cross the caller-context call in the scratch slot
    /// ([`Self::enter_call_parking`]).
    fn lower_call_out_of_line(&mut self, name: &str) -> Result<()> {
        self.lower_call_placed(name, &[], false)
    }

    /// [`Self::enter_call`] with `args` kept in the scratch slot across it.
    /// Left in registers, loop values passed by a cold call would be live
    /// across the context call, and the allocator then moves them between
    /// registers on every pass of the loop (issue #939).
    fn enter_call_parking(
        &mut self,
        args: &mut [cranelift_codegen::ir::Value],
    ) -> Result<Option<cranelift_codegen::ir::Value>> {
        let mut offsets = Vec::with_capacity(args.len());
        let mut bytes = 0;
        for value in args.iter() {
            let size = self.bcx.func.dfg.value_type(*value).bytes().max(8);
            offsets.push(bytes as i32);
            bytes += size;
        }
        let slot = self.scratch_slot(bytes);
        for (value, offset) in args.iter().zip(&offsets) {
            self.bcx.ins().stack_store(PTR_TY, *value, slot, *offset);
        }
        let saved = self.enter_call()?;
        if saved.is_some() {
            for (value, offset) in args.iter_mut().zip(&offsets) {
                let ty = self.bcx.func.dfg.value_type(*value);
                *value = self.bcx.ins().stack_load(PTR_TY, ty, slot, *offset);
            }
        }
        Ok(saved)
    }

    fn lower_call_placed(
        &mut self,
        name: &str,
        captures: &[cranelift_codegen::ir::Value],
        may_inline: bool,
    ) -> Result<()> {
        let caller_standard = self.in_standard_library();
        let optimize = self.module.optimizes();
        let in_generator = self.generator.is_some();
        let user_fns = self.user_fns;
        let (_, mut args) = self.pop_call_args(name)?;
        let decl: &UserFn = &user_fns[name];
        let simd = portable_simd::operation(name, decl, optimize);
        // A packed operation replaces its call even in a body inlined on the
        // condition that its callees stay calls. It can take more instructions
        // than the call, but avoids passing every lane through memory.
        let retain_native = simd.is_none()
            && decl.reads_no_caller
            && self.exits.as_ref().is_some_and(|exits| exits.native_calls);
        // A native call or an inlined constructor copies what it keeps of its
        // arguments before the caller runs again; a leaf may return one in
        // place. A move this call does not take stays pending: no callee can
        // write the caller's locals. See [`inline::Moves`].
        let keeps_address = decl.inline.is_some()
            || simd.is_some()
            || decl.sig.outputs.iter().any(Ty::contains_generator_frame);
        for moved in std::mem::take(&mut self.moves.pending) {
            match args.iter().rposition(|value| *value == moved) {
                Some(index) if keeps_address => {
                    let ty = decl.sig.inputs[index].1.clone();
                    args[index] = self.snapshot_inline(moved, &ty);
                }
                Some(_) => {}
                None => self.moves.pending.push(moved),
            }
        }
        // User code names itself as the caller of std. Std restores the
        // enclosing user site after a callee that may change it, such as one
        // that tail-calls through user code before it returns.
        let track_caller = if caller_standard {
            !decl.preserves_caller
        } else {
            (decl.standard_library || decl.source.is_none()) && !decl.reads_no_caller
        };
        if retain_native {
            return self.lower_native_call(decl, args, false, false);
        }
        if let Some(simd) = simd {
            if simd.indexed() {
                let mut reported = args.clone();
                if let Some(hit) = self.guard_simd_view(&simd, &mut reported) {
                    // The scalar body repeats the test and traps with the
                    // operation's message at this call's position, so this
                    // block never rejoins the access.
                    let depth = self.stack.len();
                    self.lower_native_call(decl, reported, track_caller, false)?;
                    self.stack.truncate(depth);
                    self.bcx.ins().trap(TrapCode::unwrap_user(3));
                    self.bcx.switch_to_block(hit);
                }
            }
            self.lower_portable_simd(&simd, &args);
            return Ok(());
        }
        if let Some(inline) = decl.inline.clone().filter(|_| may_inline) {
            let caller = self.inline_caller(track_caller && decl.names_caller_in_sites);
            let saved = if track_caller && caller.is_none() {
                self.enter_call()?
            } else {
                None
            };
            self.lower_leaf_call(&inline, &args, captures, caller)?;
            self.leave_call(saved);
            return Ok(());
        }
        if let Some(body) = decl.inline_body.clone()
            && !in_generator
            && may_inline
        {
            return self.lower_inlined_call(name, &body, args, track_caller, captures);
        }
        self.lower_native_call(decl, args, track_caller, may_inline)
    }

    /// Calls `decl`'s compiled body, pushing its results.
    fn lower_native_call(
        &mut self,
        decl: &UserFn,
        mut args: Vec<cranelift_codegen::ir::Value>,
        track_caller: bool,
        may_inline: bool,
    ) -> Result<()> {
        let outputs = decl.sig.outputs.clone();
        let func_id = decl.id;
        args.extend(self.call_result_storage(&outputs));
        let funcref = self.module.declare_func_in_func(func_id, self.bcx.func);
        let saved = if !track_caller {
            None
        } else if may_inline {
            self.enter_call()?
        } else {
            self.enter_call_parking(&mut args)?
        };
        let inst = self.bcx.ins().call(funcref, &args);
        let results: Vec<cranelift_codegen::ir::Value> = self.bcx.inst_results(inst).to_vec();
        self.leave_call(saved);
        debug_assert_eq!(results.len(), outputs.len());
        for (v, ty) in results.into_iter().zip(outputs) {
            self.stack.push((v, ty));
        }
        Ok(())
    }

    fn lower_indirect_call(
        &mut self,
        signature: &crate::op::CallableSig,
        tail: bool,
    ) -> Result<()> {
        let split = self
            .stack
            .len()
            .checked_sub(signature.inputs.len())
            .ok_or("indirect call stack underflow")?;
        let mut args: Vec<_> = self.stack.drain(split..).map(|(v, _)| v).collect();
        let (callee, _) = self.stack.pop().ok_or("missing indirect callee")?;
        let sig = signature.function();
        if tail {
            self.tail_arguments(&sig, &mut args)?;
            let native = user_fn_signature(&sig);
            let reference = self.bcx.import_signature(native);
            // In std the site would be null, which changes nothing.
            let track_caller = !self.in_standard_library();
            self.terminated = true;
            if self.shared_tail_call_indirect(reference, callee, &args, track_caller)? {
                return Ok(());
            }
            self.release_locals();
            if track_caller {
                self.enter_call()?;
            }
            self.bcx
                .ins()
                .return_call_indirect(reference, callee, &args);
            self.terminated = true;
            return Ok(());
        }
        args.extend(self.call_result_storage(&sig.outputs));
        let native = user_fn_signature(&sig);
        let reference = self.bcx.import_signature(native);
        let saved = self.enter_call()?;
        let call = self.bcx.ins().call_indirect(reference, callee, &args);
        let results = self.bcx.inst_results(call).to_vec();
        self.leave_call(saved);
        for (value, ty) in results.into_iter().zip(sig.outputs) {
            self.stack.push((value, ty));
        }
        Ok(())
    }

    /// Lower `Op::TailCall`: emit `return_call`, which transfers control
    /// to the callee without growing the call stack — the iteration
    /// primitive for Plenty's recursive control flow (§11.8). The
    /// instruction is a block terminator, so we set `self.terminated`
    /// and the outer loop stops feeding ops to this lowerer.
    ///
    /// Eligibility was checked before lowering. A rejected plan here is an
    /// internal invariant violation, never an ordinary-call substitution.
    fn lower_tail_call(&mut self, name: &str) -> Result<()> {
        let caller_standard = self.in_standard_library();
        let cleanup_free = !self.locals.iter().any(|(_, ty)| ty.managed());
        let in_generator = self.generator.is_some();
        let inline_cleanup = cleanup_free
            || self
                .exits
                .as_ref()
                .is_some_and(|exits| exits.single_tail_call);
        let user_fns = self.user_fns;
        let (_, mut args) = self.pop_call_args(name)?;
        let decl = &user_fns[name];
        // Only user code sets a site; std would pass null, which changes
        // nothing.
        let track_caller = !caller_standard
            && (decl.standard_library || decl.source.is_none())
            && !decl.reads_no_caller;
        let names_caller = track_caller && decl.names_caller_in_sites;
        // This is a return from the inlined wrapper, not from its containing
        // native function. Its retained callee must return into this frame.
        // Planning admits this only with no owned cleanup and no context read.
        if decl.reads_no_caller && self.exits.as_ref().is_some_and(|exits| exits.native_calls) {
            debug_assert!(cleanup_free && decl.reads_no_caller);
            // As in `lower_call_placed`. An indexed access needs its guard, so
            // it stays a call.
            let simd = portable_simd::operation(name, decl, self.module.optimizes());
            if let Some(simd) = simd.filter(|simd| !simd.indexed()) {
                self.lower_portable_simd(&simd, &args);
            } else {
                self.lower_native_call(decl, args, false, false)?;
            }
            return self.lower(&Op::Return);
        }
        // A real tail call destroys owned locals before entering its callee.
        // Keep that ordering when the leaf may trap: only substitute callers
        // whose final local cleanup has no observable work.
        if let Some(inline) = decl.inline.clone()
            && cleanup_free
        {
            let caller = self.inline_caller(names_caller);
            let saved = if track_caller && caller.is_none() {
                self.enter_call()?
            } else {
                None
            };
            self.lower_leaf_call(&inline, &args, &[], caller)?;
            self.leave_call(saved);
            return self.lower(&Op::Return);
        }
        // Keep repeated cleanup in the shared tail-call exits. A single
        // tail-call site can inline its cleanup without duplicating it;
        // with many sites and owned locals that would grow quadratically.
        if let Some(body) = decl.inline_body.clone()
            && inline_cleanup
            && !in_generator
        {
            self.release_locals();
            self.lower_inlined_call(name, &body, args, track_caller, &[])?;
            return self.lower(&Op::Return);
        }
        let func_id = decl.id;
        let sig = decl.sig.clone();
        self.tail_arguments(&sig, &mut args)?;
        let funcref = self.module.declare_func_in_func(func_id, self.bcx.func);
        self.terminated = true;
        if self.shared_tail_call(func_id, funcref, track_caller, &args)? {
            return Ok(());
        }
        self.release_locals();
        if track_caller {
            self.enter_call()?;
        }
        self.bcx.ins().return_call(funcref, &args);
        self.terminated = true;
        Ok(())
    }

    fn tail_arguments(
        &mut self,
        callee: &FnSig,
        args: &mut Vec<cranelift_codegen::ir::Value>,
    ) -> Result<()> {
        let caller = FnSig {
            inputs: Vec::new(),
            outputs: self.return_types.to_vec(),
        };
        let plan = crate::tail_abi::classify(&caller, callee)
            .map_err(|reason| format!("internal tail-call ABI invariant: {reason}"))?;
        if self.bcx.func.signature.call_conv != CallConv::Tail {
            return Err(
                "internal tail-call ABI invariant: caller does not use Tail convention".into(),
            );
        }
        if self
            .bcx
            .func
            .signature
            .returns
            .iter()
            .map(|param| param.value_type)
            .ne(plan.layout.outputs.iter().copied())
        {
            return Err("internal tail-call ABI invariant: native result layout mismatch".into());
        }
        if plan.layout.result_area.is_some() {
            // This address belongs to an older frame. It cannot alias outgoing
            // borrows: source code has no access to its hidden result area.
            args.push(
                self.return_storage
                    .ok_or("internal tail-call ABI invariant: missing caller result area")?,
            );
        }
        if args.len() != plan.layout.inputs.len()
            || args
                .iter()
                .zip(&plan.layout.inputs)
                .any(|(value, ty)| self.bcx.func.dfg.value_type(*value) != *ty)
        {
            return Err("internal tail-call ABI invariant: native argument layout mismatch".into());
        }
        Ok(())
    }

    /// Lower `Op::If`: a block per body, each later condition evaluated in the
    /// block the previous `brif` falls into, and one join block as for
    /// `Op::Match`. A loop over the arms, so a long `elif` chain costs no
    /// native stack (issue #70).
    fn lower_if(&mut self, then: &[Op], elifs: &[ElifArm], otherwise: &[Op]) -> Result<()> {
        let (mut test, _) = self.stack.pop().ok_or("AOT: stack underflow on if")?;
        // Every body and every later condition starts from this stack.
        let entry_stack = self.stack.clone();
        let join_block = self.bcx.create_block();
        let mut join_param_types: Option<Vec<Ty>> = None;
        let conditions = elifs.iter().map(|arm| Some(&arm.condition)).chain([None]);
        let bodies = std::iter::once(then).chain(elifs.iter().map(|arm| &*arm.body));
        for (body, next_condition) in bodies.zip(conditions) {
            let (taken, fall) = (self.bcx.create_block(), self.bcx.create_block());
            self.bcx.ins().brif(test, taken, &[], fall, &[]);
            self.bcx.switch_to_block(taken);
            self.bcx.seal_block(taken);
            self.lower_branch(body, &entry_stack, join_block, &mut join_param_types)?;
            self.bcx.switch_to_block(fall);
            self.bcx.seal_block(fall);
            self.stack = entry_stack.clone();
            self.terminated = false;
            let Some(condition) = next_condition else {
                break;
            };
            for op in condition.iter() {
                self.lower(op)?;
            }
            test = self.stack.pop().ok_or("AOT: stack underflow on elif")?.0;
        }
        self.lower_branch(otherwise, &entry_stack, join_block, &mut join_param_types)?;

        self.bcx.switch_to_block(join_block);
        self.bcx.seal_block(join_block);
        match join_param_types {
            Some(types) => {
                let params = self.bcx.block_params(join_block).to_vec();
                self.stack = params.into_iter().zip(types).collect();
                self.terminated = false;
            }
            None => {
                // Every branch exited the function; the join is unreachable.
                self.bcx.ins().trap(TrapCode::unwrap_user(2));
                self.terminated = true;
            }
        }
        Ok(())
    }

    /// Lower one body of an `if` in the current block. A body that continues
    /// jumps to `join` carrying its whole stack; the first such body fixes the
    /// join's parameter types, which the checker made every other one match.
    fn lower_branch(
        &mut self,
        body: &[Op],
        entry_stack: &[StackEntry],
        join: Block,
        join_param_types: &mut Option<Vec<Ty>>,
    ) -> Result<()> {
        self.stack = entry_stack.to_vec();
        self.terminated = false;
        for op in body {
            if self.terminated {
                return Ok(());
            }
            self.lower(op)?;
        }
        if self.terminated {
            return Ok(());
        }
        if join_param_types.is_none() {
            let types: Vec<Ty> = self.stack.iter().map(|(_, t)| t.clone()).collect();
            for ty in &types {
                self.bcx.append_block_param(join, clif_type(ty.clone()));
            }
            *join_param_types = Some(types);
        }
        let args: Vec<BlockArg> = self
            .stack
            .iter()
            .map(|(v, _)| BlockArg::Value(*v))
            .collect();
        self.bcx.ins().jump(join, &args);
        Ok(())
    }

    /// Whether `scrut` is a one-bit tag, `band x, 1`, and every integer
    /// pattern is 0 or 1. Such a match dispatches as on a `bool`: one branch
    /// on the bit, with no compare and no impossible-case trap (issue #757).
    fn one_bit_tag(&self, scrut: cranelift_codegen::ir::Value, arms: &[MatchArm]) -> bool {
        let dfg = &self.bcx.func.dfg;
        let cranelift_codegen::ir::ValueDef::Result(inst, _) =
            dfg.value_def(dfg.resolve_aliases(scrut))
        else {
            return false;
        };
        let cranelift_codegen::ir::InstructionData::Binary {
            opcode: cranelift_codegen::ir::Opcode::Band,
            args: [a, b],
        } = dfg.insts[inst]
        else {
            return false;
        };
        let masked = known::known_int(dfg, a) == Some(1) || known::known_int(dfg, b) == Some(1);
        masked
            && arms.iter().all(|arm| match arm.pattern {
                Pattern::Int { value, .. } => matches!(int_value_bits(value), 0 | 1),
                _ => matches!(arm.pattern, Pattern::Wildcard),
            })
    }

    /// Starts a match arm entered only when local `local` holds variant
    /// `tag`. The arm's body knows that tag of the local's value; see
    /// [`enums::TagFacts`]. The first variant of a sum with no fields is the
    /// value zero and owns nothing, so in its arm the local is rewritten as an
    /// empty slot. Each value then reaching the local's release may be the
    /// same empty-slot constant, as on a path that moved the payload out, and
    /// [`Lowerer::release`] emits nothing there (issue #757). A value the
    /// runtime builds may leave payload bits in that variant; zero is the same
    /// variant without them.
    fn enter_matched_arm(&mut self, local: u8, tag: i64) {
        let ty = self.locals[local as usize].1.clone();
        let Ty::Enum(t) = &ty else { return };
        if self.local_address(local).is_some() {
            return;
        }
        let value = self.read_local(local);
        self.tags.known.push((value, tag as u64));
        if tag == 0
            && ty.managed()
            && t.get()
                .variants
                .first()
                .is_some_and(|v| v.fields.is_empty())
        {
            let zero = self.empty_slot(&ty);
            self.write_local(local, zero);
        }
    }

    /// Lower `Op::Match`: one CLIF block per arm, a bounded jump table or
    /// linear `brif` chain for dispatch, and a join block whose params carry the
    /// agreed stack shape every arm leaves (§11.8). The type checker
    /// has already enforced exhaustiveness and pointwise agreement, so
    /// the lowerer only has to mirror that structure — no runtime
    /// shape-checking is needed.
    ///
    /// An arm that returns or tail-calls does *not* jump to the
    /// join block: both instructions are block terminators and the
    /// arm leaves the function entirely. If *every* arm terminates,
    /// the whole match terminates the surrounding context and the join
    /// block is unreachable — we still need a terminator so Cranelift
    /// accepts the function, so we emit a defensive `trap` there.
    fn lower_match(&mut self, arms: &[MatchArm]) -> Result<()> {
        let (scrut, scrut_ty) = self.stack.pop().ok_or("AOT: stack underflow on match")?;
        let matched = self
            .tags
            .matched
            .take()
            .and_then(|(tag, local)| (tag == scrut).then_some(local));
        // The state every arm starts from — the data stack at the
        // point `match` consumes its scrutinee.
        let entry_stack = self.stack.clone();

        // One block per arm body; seal only once every dispatch edge is known.
        let arm_blocks: Vec<Block> = arms.iter().map(|_| self.bcx.create_block()).collect();
        let join_block = self.bcx.create_block();

        // --- Dispatch chain --------------------------------------------------
        // We're currently in whatever block called `lower_match`. Each
        // non-wildcard pattern emits an `icmp eq` + `brif`; the false
        // branch falls into a fresh block we switch to for the next
        // compare. A wildcard short-circuits with an unconditional jump
        // and renders any trailing arms unreachable (the checker would
        // already have noticed if a useful arm came after `_`).
        let dense = self.lower_dense_dispatch(scrut, &scrut_ty, arms, &arm_blocks);
        // A table search releases the scrutinee once, before branching.
        let released = !dense && self.lower_str_table_dispatch(scrut, &scrut_ty, arms, &arm_blocks);
        let mut chain_terminated = dense || released;
        // Indexed by `bool as usize`: the values earlier `Bool` arms tested.
        let mut bool_covered = [false; 2];
        let one_bit = self.one_bit_tag(scrut, arms);
        for (i, arm) in arms.iter().enumerate() {
            if chain_terminated {
                break;
            }
            let pattern = match arm.pattern {
                Pattern::Int { value, .. } if one_bit => Pattern::Bool(int_value_bits(value) == 1),
                pattern => pattern,
            };
            match pattern {
                Pattern::Wildcard => {
                    self.bcx.ins().jump(arm_blocks[i], &[]);
                    chain_terminated = true;
                }
                Pattern::Bool(b) => {
                    // A bool holds 0 or 1, so the scrutinee is its own
                    // branch condition, and once one value has been tested
                    // the other is the only case left: that arm takes the
                    // fall-through edge unconditionally, with no
                    // impossible-case trap after it (issue #362).
                    if bool_covered[usize::from(b)] {
                        continue;
                    }
                    bool_covered[usize::from(b)] = true;
                    if bool_covered[usize::from(!b)] {
                        self.bcx.ins().jump(arm_blocks[i], &[]);
                        chain_terminated = true;
                        continue;
                    }
                    let next = self.bcx.create_block();
                    if b {
                        self.bcx.ins().brif(scrut, arm_blocks[i], &[], next, &[]);
                    } else {
                        self.bcx.ins().brif(scrut, next, &[], arm_blocks[i], &[]);
                    }
                    self.bcx.switch_to_block(next);
                    self.bcx.seal_block(next);
                }
                Pattern::Int { value, .. } => {
                    // The checker has already established that an untyped
                    // pattern fits the scrutinee or that a typed pattern has
                    // the same type. `iconst` therefore receives the exact
                    // bit pattern to compare at the scrutinee's width.
                    let pat = self
                        .bcx
                        .ins()
                        .iconst(clif_type(scrut_ty.clone()), int_value_bits(value));
                    let eq = self.bcx.ins().icmp(IntCC::Equal, scrut, pat);
                    let next = self.bcx.create_block();
                    self.bcx.ins().brif(eq, arm_blocks[i], &[], next, &[]);
                    self.bcx.switch_to_block(next);
                    self.bcx.seal_block(next);
                }
                Pattern::Str(id) => {
                    // String compares are runtime calls — `plenty_str_eq`
                    // does the byte-for-byte comparison and returns a
                    // Plenty Bool (`i8`). The data symbol for `id` was
                    // already declared by `declare_str_data`.
                    let data_id =
                        *self
                            .str_data
                            .literals
                            .get(&id)
                            .ok_or_else(|| -> Box<dyn Error> {
                                format!("AOT: Pattern::Str({id:?}) without declared data").into()
                            })?;
                    let gv = self.module.declare_data_in_func(data_id, self.bcx.func);
                    let pat_addr = self.bcx.ins().symbol_value(PTR_TY, gv);
                    let str_eq = self
                        .module
                        .declare_func_in_func(self.runtime.str_eq, self.bcx.func);
                    let call = self.bcx.ins().call(str_eq, &[scrut, pat_addr]);
                    let eq = self.bcx.inst_results(call)[0];
                    let next = self.bcx.create_block();
                    self.bcx.ins().brif(eq, arm_blocks[i], &[], next, &[]);
                    self.bcx.switch_to_block(next);
                    self.bcx.seal_block(next);
                }
            }
        }
        if !chain_terminated {
            // No wildcard arm matched the chain's fall-through path.
            // The checker enforces exhaustiveness, so this is dead
            // code under any well-formed source — emit a trap so
            // compiler construction bugs surface loudly instead of
            // walking off the end of the function.
            self.bcx.ins().trap(TrapCode::unwrap_user(1));
        }

        // --- Arm bodies ------------------------------------------------------
        // The join block's param types are decided by the first
        // non-terminating arm; the checker has already guaranteed every
        // subsequent non-terminating arm leaves the same shape, so the
        // Cranelift verifier's "block param count must match jump arg
        // count" rule lines up automatically.
        let mut join_param_types: Option<Vec<Ty>> = None;
        let mut any_arm_falls_through = false;
        let mut track_join = false;
        let mut arm_joins = Vec::new();
        for (i, arm) in arms.iter().enumerate() {
            self.bcx.switch_to_block(arm_blocks[i]);
            self.bcx.seal_block(arm_blocks[i]);
            self.stack = entry_stack.clone();
            self.terminated = false;
            if !released {
                self.release(scrut, &scrut_ty);
            }
            let known = (self.tags.known.len(), self.tags.projections.len());
            if let (Some(local), Pattern::Int { value, .. }) = (matched, &arm.pattern) {
                self.enter_matched_arm(local, int_value_bits(*value));
            }
            for op in arm.body.iter() {
                if self.terminated {
                    break;
                }
                self.lower(op)?;
            }
            self.tags.known.truncate(known.0);
            self.tags.projections.truncate(known.1);
            self.joins.suspend(&mut arm_joins);
            if self.terminated {
                continue;
            }
            any_arm_falls_through = true;
            if join_param_types.is_none() {
                let types: Vec<Ty> = self.stack.iter().map(|(_, t)| t.clone()).collect();
                // Managed values can need cleanup at the join. Seal those
                // joins up front so empty ownership slots resolve to zero.
                track_join = matches!(&types[..], [ty @ Ty::Enum(sum)]
                    if sum.propagatable() && !ty.managed());
                for ty in &types {
                    self.bcx
                        .append_block_param(join_block, clif_type(ty.clone()));
                }
                join_param_types = Some(types);
            }
            // `jump` takes `&[BlockArg]`; every Plenty stack value is
            // an SSA `Value`, which converts via `BlockArg::Value(_)`.
            let args: Vec<BlockArg> = self
                .stack
                .iter()
                .map(|(v, _)| BlockArg::Value(*v))
                .collect();
            let jump = self.bcx.ins().jump(join_block, &args);
            if track_join {
                self.note_join(join_block, jump);
            }
        }

        // --- Join block ------------------------------------------------------
        self.joins.resume(arm_joins);
        if !track_join {
            self.seal_joins();
        }
        self.bcx.switch_to_block(join_block);
        self.seal_join_later(join_block, track_join);
        if any_arm_falls_through {
            // Each arm started from a clone of `entry_stack` and the
            // join block's params carry the *whole* stack the arm ended
            // with — so the post-match stack is exactly those params,
            // not entry_stack with the params appended. The type
            // checker reflects the same shape (`*stack = joined` in
            // `check_match`).
            let types = join_param_types.expect("set when an arm falls through");
            let params = self.bcx.block_params(join_block).to_vec();
            self.stack = params.into_iter().zip(types).collect();
            self.terminated = false;
        } else {
            // Every arm exited the function; the join is unreachable. Emit a
            // trap to give the block a terminator and signal upward
            // that the surrounding context is also dead.
            self.bcx.ins().trap(TrapCode::unwrap_user(2));
            self.terminated = true;
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod executable_cache_tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn warm_executable_needs_no_runtime_archive_but_a_miss_still_does() {
        const CHILD: &str = "PLENTY_TEST_LAZY_RUNTIME_CHILD";
        if std::env::var_os(CHILD).is_none() {
            // Cargo's test linker override deliberately disables executable
            // reuse. Isolate the eligible environment without mutating it in
            // this multithreaded test process.
            let cwd = tempfile::tempdir().unwrap();
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "codegen::executable_cache_tests::warm_executable_needs_no_runtime_archive_but_a_miss_still_does",
                    "--nocapture",
                ])
                .current_dir(cwd.path())
                .env(CHILD, "1");
            for name in [
                "COMPILER_PATH",
                "GCC_EXEC_PREFIX",
                "LIBRARY_PATH",
                "LD_PRELOAD",
                "LD_AUDIT",
            ] {
                command.env_remove(name);
            }
            let result = command.output().unwrap();
            assert!(
                result.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert!(
                stderr.contains("executable cache: hit") || stderr.contains("ineligible toolchain"),
                "{stderr}"
            );
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir_in(root.path()).unwrap();
        let object = workspace.path().join("program.o");
        let output = workspace.path().join("program");
        let runtime = workspace.path().join("libplenty_runtime.a");
        let cache = root.path().join("cache");
        let options = crate::CompileOptions {
            cache: crate::cache::CacheMode::Directory(cache.clone()),
            executable_cache: true,
            cache_stats: true,
            ..Default::default()
        };
        program_object(
            &Sources::Text("def main() -> i32:\n    23i32\n"),
            &object,
            Build::new(&options, false).for_executable(),
        )
        .unwrap();
        let cached_runtime = cache
            .join(crate::toolchain::RUNTIME_DIRECTORY)
            .join(RUNTIME_ARCHIVE_SHA256)
            .join("libplenty_runtime.a");
        link_object(&workspace, &object, &output, &options, false).unwrap();
        assert!(
            cached_runtime.is_file(),
            "a cold link with cache enabled must populate the cached runtime"
        );
        assert!(
            !runtime.exists(),
            "cached runtime avoids temporary workspace extraction"
        );
        if !cache.join("executable").is_dir() {
            eprintln!(
                "ineligible toolchain: executable reuse requires native GCC and linker depfiles"
            );
            return;
        }
        std::fs::remove_file(&cached_runtime).unwrap();
        // Directories at both the cached and fallback extraction paths make any
        // attempted archive write fail, proving a cache hit never materializes it.
        std::fs::create_dir(&cached_runtime).unwrap();
        std::fs::create_dir(&runtime).unwrap();
        std::fs::remove_file(&output).unwrap();
        link_object(&workspace, &object, &output, &options, false).unwrap();
        assert!(cached_runtime.is_dir());
        assert!(runtime.is_dir());
        assert_eq!(Command::new(&output).status().unwrap().code(), Some(23));

        program_object(
            &Sources::Text("def main() -> i32:\n    24i32\n"),
            &object,
            Build::new(&options, false).for_executable(),
        )
        .unwrap();
        std::fs::remove_file(&output).unwrap();
        let error = link_object(&workspace, &object, &output, &options, false).unwrap_err();
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::IsADirectory
        );
        assert!(
            !output.exists(),
            "a failed miss must not run an old executable"
        );
    }
}

#[cfg(test)]
mod native_target_tests {
    use super::*;
    use cranelift_codegen::ir::{AtomicRmwOp, MemFlagsData};

    #[test]
    fn native_runtime_tagged_results_and_callbacks_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory
            .path()
            .join(format!("native-abi{}", std::env::consts::EXE_SUFFIX));
        // Result/Option values occupy i128 internally, but the runtime C ABI
        // carries those words through pointers, including callback results.
        let source = r#"
def key(value: &i64) -> i64:
    # Keep the plain native callback ABI. The fixture sorts MAX-1, 42 and -7,
    # never MIN; assert that their negations succeed locally.
    result = checked:
        -*value
    result.unwrap()

def count(stop: i64) -> Generator[i64]:
    for value in range(stop):
        yield value

def main() -> Result[(), AllocError | IoError | ParseError]:
    number = i64.parse("9223372036854775806")?
    mut values = [number, -7, 42]?
    values.sort_by_key(key)
    print(values)?
    print(str.repr(i64.parse("bad"))?)?
    for value in count(3):
        print(value)?
    Ok(())
"#;
        compile_source_to_executable(source, &executable).unwrap();
        let result = std::process::Command::new(executable).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            "[9223372036854775806, 42, -7]\nResult[i64, ParseError].Err(ParseError.Invalid)\n0\n1\n2\n"
        );
    }

    #[test]
    fn native_byte_views_write_and_read_a_literal() {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory
            .path()
            .join(format!("byte-views{}", std::env::consts::EXE_SUFFIX));
        let source = r#"
import std.bytes as buffers
import std.io as io

def main() -> Result[(), io.StreamError | AllocError]:
    mut file = io.open_file("output", "w+")?
    if file.write(b"setup")? != 5:
        return Err(io.StreamError.OutOfRange)
    file.seek(io.SeekFrom.Start(0))?
    mut contents = buffers.with_capacity(5)?
    contents.resize(5, 0u8)?
    if file.read(&mut contents, 0, 5)? != 5 or &contents[:] != &b"setup"[:]:
        return Err(io.StreamError.OutOfRange)
    file.close()
"#;
        let entry = directory.path().join("main.plenty");
        std::fs::write(&entry, source).unwrap();
        compile_file_to_executable(&entry, &executable, None).unwrap();
        let result = std::process::Command::new(executable)
            .current_dir(directory.path())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            std::fs::read(directory.path().join("output")).unwrap(),
            b"setup"
        );
    }

    #[test]
    fn all_baselines_lower_native_i128_and_tail_stack_arguments() {
        for target in crate::target::NATIVE_TARGETS {
            for convention in [target.call_conv, CallConv::Tail] {
                let isa = baseline_isa(target.triple, "backtracking", "none", false).unwrap();
                let mut signature = Signature::new(convention);
                signature.params.push(AbiParam::new(types::I64));
                // A 16-byte argument after an odd register count exercises the
                // AAPCS64 even-register rule; enough arguments also spill.
                signature.params.extend([AbiParam::new(types::I128); 8]);
                signature.returns.push(AbiParam::new(types::I128));
                let mut function =
                    Function::with_name_signature(UserFuncName::user(0, 0), signature.clone());
                let imported_signature = function.import_signature(signature);
                let imported_name = function.declare_imported_user_function(
                    cranelift_codegen::ir::UserExternalName::new(0, 1),
                );
                let callee = function.import_function(cranelift_codegen::ir::ExtFuncData {
                    name: cranelift_codegen::ir::ExternalName::user(imported_name),
                    signature: imported_signature,
                    colocated: false,
                    patchable: false,
                });
                let mut context = cranelift_frontend::FunctionBuilderContext::new();
                let mut builder = FunctionBuilder::new(&mut function, &mut context);
                let block = builder.create_block();
                builder.append_block_params_for_function_params(block);
                builder.switch_to_block(block);
                builder.seal_block(block);
                let args = builder.block_params(block).to_vec();
                // Mutex acquire/release primitives must lower without LSE.
                let zero = builder.ins().iconst(types::I32, 0);
                let one = builder.ins().iconst(types::I32, 1);
                builder
                    .ins()
                    .atomic_cas(MemFlagsData::trusted(), args[0], zero, one);
                builder.ins().atomic_rmw(
                    types::I32,
                    MemFlagsData::trusted(),
                    AtomicRmwOp::Xchg,
                    args[0],
                    zero,
                );
                if convention == CallConv::Tail {
                    builder.ins().return_call(callee, &args);
                } else {
                    let call = builder.ins().call(callee, &args);
                    let result = builder.inst_results(call)[0];
                    builder.ins().return_(&[result]);
                }
                builder.finalize(isa.frontend_config());
                let mut context = cranelift_codegen::Context::for_function(function);
                context
                    .compile(
                        isa.as_ref(),
                        &mut cranelift_codegen::control::ControlPlane::default(),
                    )
                    .unwrap();
                assert!(!context.compiled_code().unwrap().code_buffer().is_empty());
            }
        }
    }
}

#[cfg(test)]
mod fuzz_interceptor_tests {
    use super::*;

    #[test]
    fn fuzz_interceptors_match_primary_names_without_cross_target_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let generic = temp.path().join(FUZZ_INTERCEPTORS);
        std::fs::write(&generic, "generic fixture").unwrap();
        assert_eq!(
            fuzz_interceptors(&temp.path().join("libclang_rt.fuzzer_no_main.a")),
            Some(generic.clone())
        );
        // Explicit custom primary names retain the existing generic convention.
        assert_eq!(
            fuzz_interceptors(&temp.path().join("custom-fuzzer.a")),
            Some(generic)
        );
        for arch in ["aarch64", "x86_64"] {
            let primary = temp
                .path()
                .join(format!("libclang_rt.fuzzer_no_main-{arch}.a"));
            let companion = temp
                .path()
                .join(format!("libclang_rt.fuzzer_interceptors-{arch}.a"));
            std::fs::write(&companion, "target fixture").unwrap();
            assert_eq!(fuzz_interceptors(&primary), Some(companion.clone()));
            std::fs::remove_file(companion).unwrap();
            // A generic companion remains installed but is not a match.
            assert_eq!(fuzz_interceptors(&primary), None);
        }
    }
}
