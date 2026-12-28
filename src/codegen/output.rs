//! The object under construction and the threads building its functions.
//!
//! Each function's IR is built and compiled to machine code on a worker
//! thread. The calling thread places the results in the object strictly in
//! the order the functions were queued, declaring the symbols their bodies
//! requested as it goes ([`symbols`]), so the object is the same for every
//! worker count.
use crate::hash::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::{Function, Signature, UserFuncName};
#[cfg(any(target_arch = "x86_64", test))]
use cranelift_codegen::isa::x64::UNSUPPORTED_256_BIT;
use cranelift_codegen::isa::{OwnedTargetIsa, TargetIsa};
use cranelift_codegen::{CodegenError, Context, MachReloc};
use cranelift_frontend::FunctionBuilderContext;
use cranelift_module::{FuncId, Module, ModuleReloc, ModuleRelocTarget};
use cranelift_object::{ObjectBuilder, ObjectModule};

use super::dump::{Capture, Entry, Plan};
use super::sites;
use super::symbols::{self, Declared, Request, Symbols};
use super::traps;
use super::{Result, Runtime};
use crate::cache::{Cache, MachineCode};

/// Branch arguments in one function above which Cranelift's single-pass
/// register allocator compiles it. The backtracking allocator re-sorts a block
/// parameter's whole live-range list for each branch argument merged into it,
/// and rescans the branch arguments for each value live into a block, so its
/// time grows with the square of this count (issue #56). The single-pass
/// allocator is linear but emits larger, slower code, so the limit is far above
/// what hand-written functions reach. The count is a property of the function
/// alone: the choice cannot depend on the worker count.
const SINGLE_PASS_BRANCH_ARGUMENTS: usize = 2048;

/// One target, once per register allocator.
#[derive(Clone)]
pub(super) struct Targets {
    /// Backtracking allocator, used for the module and ordinary functions.
    pub ordinary: OwnedTargetIsa,
    /// Single-pass allocator, for functions over
    /// [`SINGLE_PASS_BRANCH_ARGUMENTS`].
    pub single_pass: OwnedTargetIsa,
    /// The baseline ISA for the CPU-checking entry trampoline, when the
    /// build's CPU level is above the baseline ([`Output::define_entry`]).
    pub entry: Option<OwnedTargetIsa>,
}

impl Targets {
    fn for_function(&self, func: &Function) -> &dyn TargetIsa {
        if branch_arguments(func) > SINGLE_PASS_BRANCH_ARGUMENTS {
            &*self.single_pass
        } else {
            &*self.ordinary
        }
    }
}

/// Values passed to block parameters, summed over every branch in `func`.
fn branch_arguments(func: &Function) -> usize {
    func.layout
        .blocks()
        .filter_map(|block| func.layout.last_inst(block))
        .flat_map(|branch| {
            func.dfg.insts[branch]
                .branch_destination(&func.dfg.jump_tables, &func.dfg.exception_tables)
        })
        .map(|destination| destination.len(&func.dfg.value_lists))
        .sum()
}

pub(super) struct Output {
    pub(super) serial_stack: super::serial_stack::Budgets,
    pub module: ObjectModule,
    pub(super) external: Option<super::external::Module>,
    /// Scratch storage for building a function on the calling thread;
    /// `finalize` empties it for the next.
    pub builder: FunctionBuilderContext,
    targets: Targets,
    context: Context,
    cache: Option<Arc<Cache>>,
    /// Instrument functions built on workers for coverage ([`coverage`]).
    pub coverage: bool,
    /// The functions `--dump` captures ([`super::dump`]), and their text in
    /// placement order.
    pub dump: Option<Arc<Plan>>,
    pub dumped: Vec<Entry>,
    /// Every placed function's trap-site records, defined by [`Self::finish`].
    sites: sites::Table,
    coverage_tables: super::coverage::Table,
    /// Every placed function's checks that trap through the runtime's
    /// handler, in an executable ([`traps`]).
    traps: Option<traps::Table>,
    folds: super::folding::Folds,
}

struct Code {
    stack_bytes: Option<u64>,
    alignment: u64,
    bytes: CodeBytes,
    relocs: Vec<ModuleReloc>,
    /// `(offset, code)` of each `ud2` whose code may be a check's.
    traps: Vec<(u32, u8)>,
}

enum CodeBytes {
    Owned(Vec<u8>),
    // The cache already retains this immutable code until emission finishes.
    // Transfer its existing owner instead of allocating a worker-side copy
    // that the placing thread would immediately copy and free again.
    Cached(Arc<MachineCode>),
}

impl CodeBytes {
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Owned(bytes) => bytes,
            Self::Cached(code) => &code.bytes,
        }
    }
}

type Compiled = std::result::Result<Code, String>;

/// A function compiled by a worker, waiting to be placed in the object.
enum Body {
    Native(Compiled),
    Ir(Box<Function>),
}

struct Built {
    id: FuncId,
    code: Body,
    requests: Vec<Request>,
    checks: traps::Checks,
    capture: Option<Box<Capture>>,
}

/// A job's functions, or why the job failed. Errors cross threads as text.
type Finished = std::result::Result<Vec<Built>, String>;

// Amortize channel wakeups without retaining a worker's entire output or
// assigning chunks whose expensive functions could leave other workers idle.
const RESULT_BATCH_SIZE: usize = 32;
type Batch = Vec<(usize, Finished)>;

impl Output {
    pub(super) fn new(targets: Targets, cache: Option<Arc<Cache>>) -> Result<Self> {
        let mut builder = ObjectBuilder::new(
            targets.ordinary.clone(),
            "plenty",
            cranelift_module::default_libcall_names(),
        )?;
        // Every std function of an imported module is compiled, and some call
        // the runtime entries of `std.tls` or `std.db.sqlite` operations. One
        // section per symbol lets the linker's `--gc-sections` drop the unused
        // ones, so a program links those runtime stacks only when it reaches
        // them (issues #127, #501).
        builder
            .per_function_section(true)
            .per_data_object_section(true);
        Ok(Self {
            serial_stack: Default::default(),
            module: ObjectModule::new(builder),
            external: None,
            builder: FunctionBuilderContext::new(),
            targets,
            context: Context::new(),
            cache,
            coverage: false,
            dump: None,
            dumped: Vec::new(),
            sites: sites::Table::default(),
            coverage_tables: super::coverage::Table::default(),
            traps: None,
            folds: super::folding::Folds::default(),
        })
    }

    /// Record that data refers to `function`, which keeps its checks listed.
    pub(super) fn root_traps(&mut self, function: FuncId) {
        if let Some(table) = &mut self.traps {
            table.root(function);
        }
    }

    /// Declare the table of checks that trap, so bodies can refer to it.
    pub(super) fn declare_traps(&mut self) -> Result<cranelift_module::DataId> {
        let table = traps::Table::declare(&mut self.module)?;
        Ok(self.traps.insert(table).data())
    }

    /// Compile `func` on this thread as the body of the declared function
    /// `id`. Its IR must name only symbols declared in the module.
    pub(super) fn define(&mut self, id: FuncId, func: Function) -> Result<()> {
        self.define_with(id, func, false)
    }

    /// Define the CPU-checking entry trampoline with the baseline ISA: it runs
    /// before the check, so it must not use the level's instructions.
    pub(super) fn define_entry(&mut self, id: FuncId, func: Function) -> Result<()> {
        if self.targets.entry.is_none() {
            return Err("an entry trampoline needs a baseline ISA".into());
        }
        self.define_with(id, func, true)
    }

    fn define_with(&mut self, id: FuncId, mut func: Function, entry: bool) -> Result<()> {
        super::empty_slots::remove_empty_releases(&mut func, None);
        super::known::fold_constant_branches(&mut func);
        super::threading::thread_branches(&mut func);
        super::extending_loads::fuse_extending_loads(&mut func);
        if let Some(external) = &mut self.external {
            return external.define(&mut self.module, id, &func, &[], &[]);
        }
        symbols::colocate(&self.module, &mut func);
        let mut capture = self
            .dump
            .as_ref()
            .filter(|plan| plan.wants(id, Some(&self.module)))
            .map(|_| Box::new(Capture::new(&func)));
        let isa = match (&self.targets.entry, entry) {
            (Some(baseline), true) => &**baseline,
            _ => self.targets.for_function(&func),
        };
        let code = compile(
            &mut self.context,
            isa,
            id,
            func,
            self.cache.as_deref(),
            capture.as_deref_mut(),
        );
        let checks = traps::Checks::default();
        self.place(id, code, (&[], &checks), capture, |_, _, _, _| {
            Ok(Vec::new())
        })
    }

    #[cfg_attr(feature = "profile", hotpath::measure)]
    pub(super) fn finish(mut self) -> Result<cranelift_object::ObjectProduct> {
        use cranelift_object::object::{BinaryFormat, FileFlags, elf};
        if let Some(cache) = &self.cache {
            cache.finish();
        }
        self.serial_stack.define(&mut self.module)?;
        let sites = self.sites.data();
        let site_aliases = self.sites.define(&mut self.module)?;
        let traps = match self.traps {
            Some(traps) => Some(traps.define(&mut self.module, sites)?),
            None => None,
        };
        let coverage = self.coverage_tables.define(&mut self.module)?;
        let mut product = self.module.finish();
        self.folds.resolve(&mut product)?;
        coverage.resolve(&mut product)?;
        site_aliases.resolve(&mut product)?;
        if let Some(traps) = traps {
            traps.relocate(&mut product)?;
        }
        // GNU ld honours SHF_GNU_RETAIN, which keeps a library's interface
        // section through `--gc-sections`, only in GNU OSABI objects, as GNU
        // as marks them. Cranelift writes the System V OSABI.
        if product.object.format() == BinaryFormat::Elf
            && matches!(product.object.flags, FileFlags::None)
        {
            product.object.flags = FileFlags::Elf {
                os_abi: elf::ELFOSABI_GNU,
                abi_version: 0,
                e_flags: elf::FileFlags(0),
            };
        }
        Ok(product)
    }

    /// Run `build` on each job across `workers` threads, placing the
    /// functions each job defines in job order. The first error in job order
    /// is returned, whichever thread hit an error first.
    #[cfg_attr(feature = "profile", hotpath::measure)]
    pub(super) fn build<J: Send>(
        &mut self,
        jobs: Vec<J>,
        workers: usize,
        runtime: &Runtime,
        build: impl Fn(J, &mut Worker) -> Result<()> + Sync,
    ) -> Result<()> {
        let mut declared = Declared::snapshot(&self.module, self.targets.ordinary.clone());
        declared.lines = self.dump.is_some();
        declared.profile_swap = runtime.profile_swap;
        let declared = Arc::new(declared);
        let total = jobs.len();
        let queue = Mutex::new(jobs.into_iter().enumerate());
        let stop = AtomicBool::new(false);
        let (finished, results) = mpsc::channel::<Batch>();
        let targets = self.targets.clone();
        let cache = self.cache.clone();
        let external = self.external.is_some();
        let coverage = self.coverage;
        let dump = self.dump.clone();
        std::thread::scope(|scope| {
            let shared = (&queue, &stop, &build, &targets, &declared, &cache, &dump);
            let mut helpers = 0;
            for _ in 0..workers.min(total) {
                let finished = finished.clone();
                let spawned = std::thread::Builder::new()
                    .stack_size(crate::parallel::HELPER_STACK_BYTES)
                    .spawn_scoped(scope, move || {
                        let (queue, stop, build, targets, declared, cache, dump) = shared;
                        let mut worker = Worker::new(
                            targets.clone(),
                            Arc::clone(declared),
                            cache.clone(),
                            coverage,
                        );
                        worker.external = external;
                        worker.dump = dump.clone();
                        work(queue, stop, build, &mut worker, &finished);
                    });
                // A helper that cannot be spawned only costs speed.
                if spawned.is_ok() {
                    helpers += 1;
                }
            }
            if helpers == 0 {
                let mut worker = Worker::new(
                    targets.clone(),
                    Arc::clone(&declared),
                    cache.clone(),
                    coverage,
                );
                worker.external = external;
                worker.dump = dump.clone();
                work(&queue, &stop, &build, &mut worker, &finished);
            }
            drop(finished);
            let placed = self.place_in_order(total, &results, runtime);
            if placed.is_err() {
                stop.store(true, Ordering::Relaxed);
            }
            placed
        })
    }

    fn place_in_order(
        &mut self,
        total: usize,
        results: &mpsc::Receiver<Batch>,
        runtime: &Runtime,
    ) -> Result<()> {
        let mut early = HashMap::default();
        for index in 0..total {
            let finished = loop {
                if let Some(finished) = early.remove(&index) {
                    break finished;
                }
                // Every sender is gone only if a worker panicked; the scope
                // raises that panic once this returns.
                let Ok(batch) = results.recv() else {
                    return Err("a code generation thread stopped".into());
                };
                early.extend(batch);
            };
            for built in finished? {
                let code = match built.code {
                    Body::Native(code) => code,
                    Body::Ir(func) => {
                        let (targets, addends) = symbols::resolve(
                            &mut self.module,
                            &mut self.sites,
                            &mut self.coverage_tables,
                            runtime,
                            built.id,
                            &built.requests,
                            &mut [],
                        )?;
                        self.external.as_mut().unwrap().define(
                            &mut self.module,
                            built.id,
                            &func,
                            &targets,
                            &addends,
                        )?;
                        continue;
                    }
                };
                self.place(
                    built.id,
                    code,
                    (&built.requests, &built.checks),
                    built.capture,
                    |module, sites, coverage, relocs| {
                        let (targets, _) = symbols::resolve(
                            module,
                            sites,
                            coverage,
                            runtime,
                            built.id,
                            &built.requests,
                            relocs,
                        )?;
                        runtime.refer(relocs.iter().filter_map(|reloc| match reloc.name {
                            ModuleRelocTarget::User {
                                namespace: 0,
                                index,
                            } => Some(FuncId::from_u32(index)),
                            _ => None,
                        }));
                        Ok(targets)
                    },
                )?;
            }
        }
        Ok(())
    }

    /// Define `id` with `code`, after `relocate` names the symbols the body
    /// requested, returning what each request became. `checks` names the
    /// checks among the code's traps.
    fn place(
        &mut self,
        id: FuncId,
        code: Compiled,
        (requests, checks): (&[Request], &traps::Checks),
        capture: Option<Box<Capture>>,
        relocate: impl FnOnce(
            &mut ObjectModule,
            &mut sites::Table,
            &mut super::coverage::Table,
            &mut [ModuleReloc],
        ) -> Result<Vec<ModuleRelocTarget>>,
    ) -> Result<()> {
        let mut code = code.map_err(|error| {
            let declaration = self.module.declarations().get_function_decl(id);
            let symbol = declaration.linkage_name(id);
            let name = symbol.strip_prefix("__plenty_fn_").unwrap_or(&symbol);
            format!("compiling `{name}`: {error}")
        })?;
        self.serial_stack.frame(id, code.stack_bytes);
        let key = match self.fold(id, &code, requests, checks) {
            Some(Ok(into)) => {
                return self.place_folded((id, into), code.alignment, capture, (requests, checks));
            }
            Some(Err(key)) => Some(key),
            None => None,
        };
        // `relocate` appends the function's site records here.
        let site_base = self.sites.next_offset();
        let targets = relocate(
            &mut self.module,
            &mut self.sites,
            &mut self.coverage_tables,
            &mut code.relocs,
        )?;
        if let Some(table) = &mut self.traps {
            table.refer(id, &code.relocs);
            table.add(id, checks, &code.traps, site_base)?;
            if matches!(
                self.module.isa().triple().architecture,
                target_lexicon::Architecture::Aarch64(_)
            ) {
                // Run after either compilation or cache lookup: probes in cached
                // code need the same registration as a freshly compiled body.
                table.add_stack_probes(
                    id,
                    super::stack_probes::arm64_loop_stores(code.bytes.as_slice()),
                );
            }
        } else if !code.traps.is_empty() {
            return Err("a check traps in an object without a check table".into());
        }
        if let (Some(plan), Some(capture)) = (&self.dump, capture) {
            let entry = plan.entry(
                &self.module,
                id,
                *capture,
                (code.bytes.as_slice(), &code.relocs, &code.traps),
                (requests, &targets, checks),
            );
            self.dumped.push(entry);
        }
        self.module.define_function_bytes(
            id,
            code.alignment,
            code.bytes.as_slice(),
            &code.relocs,
        )?;
        if let Some(key) = key {
            self.folds.placed(id, key);
        }
        Ok(())
    }

    /// The function whose code `id` can share ([`super::folding`]), or the
    /// key to record once `id` is placed; `None` if `id` keeps its own body.
    /// `id` is used as a function value; see [`super::folding`].
    pub(super) fn address_taken(&mut self, id: FuncId) {
        self.folds.address_taken(id);
    }

    fn fold(
        &self,
        id: FuncId,
        code: &Code,
        requests: &[Request],
        checks: &traps::Checks,
    ) -> Option<std::result::Result<FuncId, [u8; 32]>> {
        let local = self.module.declarations().get_function_decl(id).linkage
            == cranelift_module::Linkage::Local;
        if !local || self.coverage {
            return None;
        }
        let body = super::folding::Body {
            alignment: code.alignment,
            bytes: code.bytes.as_slice(),
            relocs: &code.relocs,
            traps: &code.traps,
            requests,
            checks,
        };
        Some(self.folds.find(id, &body))
    }

    /// Define `id` empty, to share `into`'s code once the object is finished.
    /// Its code has no checks or probes of its own to register, and the check
    /// table reaches `into` through it.
    fn place_folded(
        &mut self,
        (id, into): (FuncId, FuncId),
        alignment: u64,
        capture: Option<Box<Capture>>,
        requested: (&[Request], &traps::Checks),
    ) -> Result<()> {
        if let Some(table) = &mut self.traps {
            let call = ModuleReloc {
                offset: 0,
                kind: cranelift_codegen::binemit::Reloc::Abs8,
                name: ModuleRelocTarget::user(0, into.as_u32()),
                addend: 0,
            };
            table.refer(id, &[call]);
        }
        if let (Some(plan), Some(capture)) = (&self.dump, capture) {
            let entry = plan.folded(&self.module, (id, into), *capture, requested);
            self.dumped.push(entry);
        }
        self.folds.fold(id, into);
        self.module.define_function_bytes(id, alignment, &[], &[])?;
        Ok(())
    }
}

/// Take jobs in queue order until none remain or one fails. Jobs are claimed
/// in order, so every job before a failed one still finishes.
fn work<J>(
    queue: &Mutex<std::iter::Enumerate<std::vec::IntoIter<J>>>,
    stop: &AtomicBool,
    build: &impl Fn(J, &mut Worker) -> Result<()>,
    worker: &mut Worker,
    finished: &mpsc::Sender<Batch>,
) {
    let mut batch = Vec::with_capacity(RESULT_BATCH_SIZE);
    while !stop.load(Ordering::Relaxed) {
        // The guard is a temporary of this statement, so the lock is not held
        // while building.
        let next = queue.lock().unwrap().next();
        let Some((index, job)) = next else {
            break;
        };
        let result = build(job, worker).map_err(|error| error.to_string());
        let built = std::mem::take(&mut worker.built);
        if result.is_err() {
            stop.store(true, Ordering::Relaxed);
        }
        batch.push((index, result.map(|()| built)));
        if batch.len() == RESULT_BATCH_SIZE {
            if finished.send(batch).is_err() {
                return;
            }
            batch = Vec::with_capacity(RESULT_BATCH_SIZE);
        }
    }
    // A later job can fail on another worker while this worker owns earlier
    // results. Flush those results even after cancellation so placement can
    // reach the first error in declaration order.
    if !batch.is_empty() {
        let _ = finished.send(batch);
    }
}

/// One thread's state for building and compiling functions.
pub(super) struct Worker {
    pub builder: FunctionBuilderContext,
    context: Context,
    targets: Targets,
    declared: Arc<Declared>,
    cache: Option<Arc<Cache>>,
    coverage: bool,
    dump: Option<Arc<Plan>>,
    external: bool,
    built: Vec<Built>,
    /// The function whose 256-bit form `define` just rejected; its rebuild
    /// is marked in `--dump`.
    rejected_wide: Option<FuncId>,
}

impl Worker {
    fn new(
        targets: Targets,
        declared: Arc<Declared>,
        cache: Option<Arc<Cache>>,
        coverage: bool,
    ) -> Self {
        Self {
            builder: FunctionBuilderContext::new(),
            context: Context::new(),
            targets,
            declared,
            cache,
            coverage,
            dump: None,
            external: false,
            built: Vec::new(),
            rejected_wide: None,
        }
    }

    /// The module view for building one function.
    pub(super) fn symbols(&self) -> Symbols {
        Symbols::new(Arc::clone(&self.declared))
    }

    /// Start a body with the previous compilation's cleared IR buffers.
    /// `define` returns it to the context; `compile` clears all function state
    /// after either a cache hit or compilation, while retaining storage.
    pub(super) fn take_function(&mut self, id: FuncId, signature: Signature) -> Function {
        let mut func = std::mem::replace(&mut self.context.func, Function::new());
        func.name = UserFuncName::user(0, id.as_u32());
        func.signature = signature;
        func
    }

    /// Compile `func`, built against `symbols`, as the body of `id`. Return
    /// false, defining nothing, when the backend rejects a function built
    /// with `Wide` `f64x4` lowering (see `portable_simd::Width`); its builder
    /// then builds it again `Narrow`. Other failures are kept as the code.
    pub(super) fn define(&mut self, id: FuncId, mut func: Function, mut symbols: Symbols) -> bool {
        let wide = symbols.simd_width() == super::portable_simd::Width::Wide;
        let rebuilt_narrow = self.rejected_wide.take() == Some(id);
        if wide && reject_wide_for_tests() {
            insert_unsupported_wide(&mut func);
        }
        let release = symbols.declared_function("plenty_release");
        super::empty_slots::remove_empty_releases(&mut func, release);
        super::known::fold_constant_branches(&mut func);
        super::threading::thread_branches(&mut func);
        super::extending_loads::fuse_extending_loads(&mut func);
        if let Some((swap, table)) = symbols.profile_table() {
            super::application_profile::instrument(&mut func, &mut symbols, swap, table);
        }
        if self.coverage {
            super::coverage::instrument(&mut func, &mut symbols);
        }
        if self.external {
            let (requests, checks) = symbols.finish();
            self.built.push(Built {
                id,
                code: Body::Ir(Box::new(func)),
                requests,
                checks,
                capture: None,
            });
            return true;
        }
        let mut capture = self
            .dump
            .as_ref()
            .filter(|plan| plan.wants(id, None))
            .map(|_| {
                let mut capture = Capture::new(&func);
                capture.rebuilt_narrow = rebuilt_narrow;
                Box::new(capture)
            });
        let isa = self.targets.for_function(&func);
        let code = compile(
            &mut self.context,
            isa,
            id,
            func,
            self.cache.as_deref(),
            capture.as_deref_mut(),
        );
        if wide
            && let Err(message) = &code
            && unsupported_256_bit(message)
        {
            self.rejected_wide = Some(id);
            return false;
        }
        let (requests, checks) = symbols.finish();
        self.built.push(Built {
            id,
            code: Body::Native(code),
            requests,
            checks,
            capture,
        });
        true
    }
}

/// Test hook: with `PLENTY_TEST_REJECT_WIDE_SIMD` set, every function built
/// with `Wide` lowering also stores an `fneg` of an `F64X4` value, which the
/// fork's admission check rejects, so tests exercise the `Narrow` rebuild.
/// The program cache's key includes it.
pub(super) fn reject_wide_for_tests() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SET.get_or_init(|| std::env::var_os("PLENTY_TEST_REJECT_WIDE_SIMD").is_some())
}

fn insert_unsupported_wide(func: &mut Function) {
    use cranelift_codegen::cursor::{Cursor, FuncCursor};
    use cranelift_codegen::ir::{InstBuilder, StackSlotData, StackSlotKind, types};
    let slot = func.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 32, 5));
    let entry = func.layout.entry_block().expect("entry block");
    let mut cursor = FuncCursor::new(func);
    cursor.goto_first_insertion_point(entry);
    let zero = cursor.ins().f64const(0.0);
    let vector = cursor.ins().splat(types::F64X4, zero);
    let negated = cursor.ins().fneg(vector);
    cursor.ins().stack_store(types::I64, negated, slot, 0);
}

// Production builds include only the native backend; unit tests enable both
// x86 and ARM so they can exercise non-native code generation too.
fn unsupported_256_bit(message: &str) -> bool {
    #[cfg(any(target_arch = "x86_64", test))]
    {
        message.starts_with(UNSUPPORTED_256_BIT)
    }
    #[cfg(not(any(target_arch = "x86_64", test)))]
    {
        let _ = message;
        false
    }
}

/// Describe a Cranelift failure to compile one function. Plenty does not use
/// Cranelift's inliner, so `ImplLimitExceeded` comes from frame layout: since
/// 0.137 a frame over 1 GiB is rejected. Large inline temporaries each get
/// their own stack slot, so a long enough function reaches it.
pub(crate) fn describe_error(error: &CodegenError) -> String {
    match error {
        CodegenError::ImplLimitExceeded => "its native stack frame exceeds the 1 GiB limit; \
             store large values in a `Box` or split the function"
            .into(),
        // The fork's rejection of a function's 256-bit form, which it reports
        // instead of miscompiling one. `Worker::define` matches the prefix.
        CodegenError::Unsupported(message) if unsupported_256_bit(message) => message.clone(),
        error => format!("{error:?}"),
    }
}

/// [`compile`] without a capture.
#[cfg(test)]
fn compile_uncaptured(
    context: &mut Context,
    isa: &dyn TargetIsa,
    id: FuncId,
    func: Function,
    cache: Option<&Cache>,
) -> Compiled {
    compile(context, isa, id, func, cache, None)
}

/// Compile `func`, or take its code from `cache`. A hit yields the code the
/// compilation would have: Cranelift keys on the function without its
/// external names and applies this function's names to the cached result,
/// and the IR's requested symbols were rebuilt with it ([`symbols`]). With
/// `capture`, keep what `--dump` shows of the result there.
#[cfg_attr(feature = "profile", hotpath::measure)]
fn compile(
    context: &mut Context,
    isa: &dyn TargetIsa,
    id: FuncId,
    func: Function,
    cache: Option<&Cache>,
    capture: Option<&mut Capture>,
) -> Compiled {
    context.func = func;
    let compiled = crate::profile_block!(
        "output::cranelift_compile",
        match cache {
            Some(cache) => cache.compile(context, isa).map(Some),
            None => context
                .compile(isa, &mut ControlPlane::default())
                .map(|_| None)
                .map_err(|error| describe_error(&error.inner)),
        }
    );
    let code = compiled.map(|compiled| {
        crate::profile_block!("output::collect_code", {
            let to_module = |relocs: &[MachReloc]| {
                relocs
                    .iter()
                    .map(|reloc| ModuleReloc::from_mach_reloc(reloc, &context.func, id))
                    .collect()
            };
            // Cached code was relaxed when the cache made it.
            let (alignment, bytes, relocs, traps, stack_bytes) = match compiled {
                Some(code) => {
                    let relocs = to_module(&code.relocs);
                    let traps = code.traps.clone();
                    let stack_bytes = code.stack_bytes;
                    (
                        code.alignment,
                        CodeBytes::Cached(code),
                        relocs,
                        traps,
                        stack_bytes,
                    )
                }
                None => {
                    let buffer = &context.compiled_code().unwrap().buffer;
                    let mut bytes = buffer.data().to_vec();
                    let mut relocs = buffer.relocs().to_vec();
                    super::relax_local_addresses(&context.func, &mut bytes, &mut relocs);
                    let relocs = to_module(&relocs);
                    (
                        u64::from(buffer.min_alignment),
                        CodeBytes::Owned(bytes),
                        relocs,
                        super::trap_checks(buffer.traps()),
                        buffer
                            .frame_layout()
                            .map(|layout| u64::from(layout.frame_to_fp_offset) + 16),
                    )
                }
            };
            Code {
                stack_bytes,
                alignment,
                bytes,
                relocs,
                traps,
            }
        })
    });
    if let (Ok(_), Some(capture)) = (&code, capture) {
        capture.after = Some(context.func.clone());
        if let Some(compiled) = context.compiled_code() {
            capture.srclocs = compiled
                .buffer
                .get_srclocs_sorted()
                .iter()
                // `compile` applies the function's base location, so each is absolute.
                .map(|range| (range.start, range.end, range.loc.as_abs()))
                .filter(|(_, _, loc)| !loc.is_default())
                .map(|(start, end, loc)| (start, end, loc.bits()))
                .collect();
        }
    }
    crate::profile_block!("output::clear_context", context.clear());
    code
}

#[cfg(test)]
mod tests {
    use super::super::Build;
    use super::*;
    use crate::cache::CacheMode;
    use crate::value::Heap;
    use cranelift_codegen::ir::condcodes::IntCC;
    use cranelift_codegen::ir::{self, AbiParam, InstBuilder, Signature, UserFuncName, types};
    use cranelift_frontend::FunctionBuilder;

    #[test]
    fn native_formats_emit_functions_source_aliases_and_relative_trap_tables() {
        use object::{Object, ObjectSection, ObjectSymbol};
        for target in crate::target::NATIVE_TARGETS {
            let isa =
                super::super::baseline_isa(target.triple, "backtracking", "none", false).unwrap();
            let mut output = Output::new(
                Targets {
                    ordinary: isa.clone(),
                    single_pass: isa,
                    entry: None,
                },
                None,
            )
            .unwrap();
            let trap_table = output.declare_traps().unwrap();
            let signature = output.module.make_signature();
            let id = output
                .module
                .declare_function(
                    "native_fixture",
                    cranelift_module::Linkage::Export,
                    &signature,
                )
                .unwrap();
            let mut function =
                Function::with_name_signature(UserFuncName::user(0, id.as_u32()), signature);
            let mut builder = FunctionBuilder::new(&mut function, &mut output.builder);
            let block = builder.create_block();
            builder.switch_to_block(block);
            builder.seal_block(block);
            builder.ins().return_(&[]);
            builder.finalize(super::super::FRONTEND);
            output.define(id, function).unwrap();
            output
                .coverage_tables
                .append(&mut output.module, id, 2)
                .unwrap();
            let (table, _) = output
                .sites
                .append(
                    &mut output.module,
                    &[((None, 1, 1, false), None), ((None, 2, 1, false), None)],
                )
                .unwrap();
            output.sites.address(&mut output.module, table, 16).unwrap();
            output.traps.as_mut().unwrap().add_stack_probes(id, [0]);
            let product = output.finish().unwrap();
            let anchor_name = product
                .object
                .symbol(product.data_symbol(trap_table))
                .name
                .clone();
            let bytes = product.emit().unwrap();
            let object = object::File::parse(bytes.as_slice()).unwrap();
            assert_eq!(object.format(), target.object_format);
            assert_eq!(object.architecture(), target.object_arch);
            if target.object_format == object::BinaryFormat::MachO {
                let mut subtractors = 0;
                for section in object.sections() {
                    for (_, relocation) in section.relocations() {
                        if let Some(index) = relocation.subtractor() {
                            let symbol = object.symbol_by_index(index).unwrap();
                            assert_eq!(symbol.name_bytes().unwrap(), anchor_name);
                            assert_eq!(symbol.section_index(), Some(section.index()));
                            subtractors += 1;
                        }
                    }
                }
                assert_eq!(subtractors, 2);
            }

            assert!(
                object
                    .sections()
                    .any(|section| section.relocations().next().is_some()),
                "{} trap relocations",
                target.triple
            );
        }
    }

    /// Every object format moves a folded function's symbol onto the code it
    /// shares; Mach-O marks it an alternate entry of that code's atom.
    #[test]
    fn native_formats_fold_identical_functions() {
        use object::{Object, ObjectSymbol, SymbolFlags};
        for target in crate::target::NATIVE_TARGETS {
            let isa =
                super::super::baseline_isa(target.triple, "backtracking", "none", false).unwrap();
            let mut output = Output::new(
                Targets {
                    ordinary: isa.clone(),
                    single_pass: isa,
                    entry: None,
                },
                None,
            )
            .unwrap();
            let signature = output.module.make_signature();
            for name in ["__plenty_fn_fold_first", "__plenty_fn_fold_second"] {
                let id = output
                    .module
                    .declare_function(name, cranelift_module::Linkage::Local, &signature)
                    .unwrap();
                let mut function = Function::with_name_signature(
                    UserFuncName::user(0, id.as_u32()),
                    signature.clone(),
                );
                let mut builder = FunctionBuilder::new(&mut function, &mut output.builder);
                let block = builder.create_block();
                builder.switch_to_block(block);
                builder.seal_block(block);
                builder.ins().return_(&[]);
                builder.finalize(super::super::FRONTEND);
                output.define(id, function).unwrap();
            }
            let bytes = output.finish().unwrap().emit().unwrap();
            let file = object::File::parse(bytes.as_slice()).unwrap();
            let symbol = |name: &str| {
                let name = object_symbol_name(&file, name);
                file.symbols()
                    .find(|symbol| symbol.name() == Ok(name.as_str()))
                    .unwrap_or_else(|| panic!("{}: no symbol {name}", target.triple))
            };
            let (first, second) = (
                symbol("__plenty_fn_fold_first"),
                symbol("__plenty_fn_fold_second"),
            );
            assert_eq!(
                (first.section_index(), first.address()),
                (second.section_index(), second.address()),
                "{}",
                target.triple
            );
            if target.object_format == object::BinaryFormat::MachO {
                let SymbolFlags::MachO { n_desc, .. } = second.flags() else {
                    panic!("Mach-O symbol flags");
                };
                assert_eq!(
                    n_desc & object::macho::N_ALT_ENTRY,
                    object::macho::N_ALT_ENTRY
                );
            }
        }
    }

    fn targets() -> Targets {
        Targets {
            ordinary: super::super::host_isa().unwrap(),
            single_pass: super::super::target_isa("single_pass").unwrap(),
            entry: None,
        }
    }

    #[test]
    fn result_batches_flush_on_completion_failure_and_cancellation() {
        for (count, fail, cancel, expected) in [
            (0, None, None, vec![]),
            (67, None, None, vec![32, 32, 3]),
            (67, Some(35), None, vec![32, 4]),
            (67, None, Some(5), vec![6]),
        ] {
            let targets = targets();
            let output = Output::new(targets.clone(), None).unwrap();
            let declared = Declared::snapshot(&output.module, targets.ordinary.clone());
            let mut worker = Worker::new(targets, Arc::new(declared), None, false);
            let queue = Mutex::new((0..count).collect::<Vec<_>>().into_iter().enumerate());
            let stop = AtomicBool::new(false);
            let (sender, receiver) = mpsc::channel();
            work(
                &queue,
                &stop,
                &|job, _| {
                    if Some(job) == cancel {
                        stop.store(true, Ordering::Relaxed);
                    }
                    if Some(job) == fail {
                        Err("failed".into())
                    } else {
                        Ok(())
                    }
                },
                &mut worker,
                &sender,
            );
            drop(sender);
            let batches: Vec<_> = receiver.into_iter().collect();
            assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), expected);
            for (expected_index, (index, result)) in batches.into_iter().flatten().enumerate() {
                assert_eq!(index, expected_index);
                assert_eq!(result.is_err(), Some(index) == fail);
            }
        }
    }

    #[test]
    fn batched_build_reports_first_error_in_job_order() {
        for workers in [0, 1, 2, 8] {
            let mut output = Output::new(targets(), None).unwrap();
            let runtime = super::super::declare_runtime(&mut output.module, false).unwrap();
            let error = output
                .build((0..100).collect(), workers, &runtime, |job, _| {
                    if job == 35 || job == 36 {
                        Err(format!("job {job}").into())
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err();
            assert_eq!(error.to_string(), "job 35");
        }

        // Keep the first job in flight until a second worker starts a later
        // failure. Both errors are partial batches and job order must win.
        let mut output = Output::new(targets(), None).unwrap();
        let runtime = super::super::declare_runtime(&mut output.module, false).unwrap();
        let (sender, receiver) = mpsc::channel();
        let receiver = Mutex::new(receiver);
        let error = output
            .build(vec![0, 1], 2, &runtime, |job, _| {
                if job == 0 {
                    receiver.lock().unwrap().recv().unwrap();
                } else {
                    sender.send(()).unwrap();
                }
                Err(format!("job {job}").into())
            })
            .unwrap_err();
        assert_eq!(error.to_string(), "job 0");
    }

    #[test]
    fn worker_panic_disconnects_partial_batches_and_propagates() {
        let mut output = Output::new(targets(), None).unwrap();
        let runtime = super::super::declare_runtime(&mut output.module, false).unwrap();
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            output.build((0..100).collect(), 2, &runtime, |job, _| {
                assert_ne!(job, 5, "worker panic with buffered results");
                Ok(())
            })
        }));
        assert!(panic.is_err());
    }

    /// `y = x`, then `count` times `if y > i: y = y + 3`. Each conditional
    /// passes `y` to its merge block from both arms: two branch arguments.
    fn conditional_assignments(targets: &Targets, count: usize) -> Function {
        let mut signature = Signature::new(targets.ordinary.default_call_conv());
        signature.params.push(AbiParam::new(types::I64));
        signature.returns.push(AbiParam::new(types::I64));
        let mut func = Function::with_name_signature(UserFuncName::default(), signature);
        let mut context = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut func, &mut context);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        let mut y = builder.block_params(entry)[0];
        for i in 0..count {
            let (assign, merge) = (builder.create_block(), builder.create_block());
            let merged = builder.append_block_param(merge, types::I64);
            let above = builder
                .ins()
                .icmp_imm_s(IntCC::SignedGreaterThan, y, i as i64);
            builder.ins().brif(above, assign, &[], merge, &[y.into()]);
            builder.switch_to_block(assign);
            let assigned = builder.ins().iadd_imm_s(y, 3);
            builder.ins().jump(merge, &[assigned.into()]);
            builder.switch_to_block(merge);
            y = merged;
        }
        builder.ins().return_(&[y]);
        builder.seal_all_blocks();
        builder.finalize(crate::codegen::FRONTEND);
        func
    }

    fn machine_code(isa: &dyn TargetIsa, func: &Function) -> Vec<u8> {
        compile_uncaptured(
            &mut Context::new(),
            isa,
            FuncId::from_u32(0),
            func.clone(),
            None,
        )
        .unwrap()
        .bytes
        .as_slice()
        .to_vec()
    }

    /// What a worker produces for `func`, through the same path as a program.
    fn worker_machine_code(targets: &Targets, func: &Function) -> Vec<u8> {
        let output = Output::new(targets.clone(), None).unwrap();
        let declared = Declared::snapshot(&output.module, targets.ordinary.clone());
        let mut worker = Worker::new(targets.clone(), Arc::new(declared), None, false);
        let symbols = worker.symbols();
        worker.define(FuncId::from_u32(0), func.clone(), symbols);
        let Body::Native(code) = worker.built.pop().unwrap().code else {
            unreachable!()
        };
        code.unwrap().bytes.as_slice().to_vec()
    }

    /// The backtracking allocator's time is quadratic in a function's branch
    /// arguments (issue #56), so a function over the limit must not reach it,
    /// and a function at the limit must keep the better code.
    #[test]
    fn branch_arguments_choose_the_register_allocator() {
        let targets = targets();
        let at_limit = conditional_assignments(&targets, SINGLE_PASS_BRANCH_ARGUMENTS / 2);
        assert_eq!(branch_arguments(&at_limit), SINGLE_PASS_BRANCH_ARGUMENTS);
        let ordinary = machine_code(&*targets.ordinary, &at_limit);
        assert!(ordinary != machine_code(&*targets.single_pass, &at_limit));
        assert!(worker_machine_code(&targets, &at_limit) == ordinary);

        let over_limit = conditional_assignments(&targets, SINGLE_PASS_BRANCH_ARGUMENTS / 2 + 1);
        let single_pass = machine_code(&*targets.single_pass, &over_limit);
        assert!(single_pass != machine_code(&*targets.ordinary, &over_limit));
        assert!(worker_machine_code(&targets, &over_limit) == single_pass);
    }

    /// Enough functions that workers finish them out of order (issue #413).
    /// Over five 8-worker builds, `Output::place_in_order` received at least
    /// 4 batches ahead of the next job at 12 units, 5 at 25 and 7 at 50; this
    /// is twice 25. To recheck, count those batches, or make `place_in_order`
    /// place batches as they arrive: all three worker-count tests must fail.
    const UNITS: usize = 50;

    fn unit(i: usize) -> String {
        format!(
            "class Point{i}:
    x: i64
    y: i64

    def squared_length(self) -> Result[i64, OverflowError[i64]]:
        Ok(self.x * self.x + self.y * self.y + {i})

def label{i}(point: &Point{i}) -> Result[(), IoError | OverflowError[i64]]:
    if point.squared_length()? > {i}:
        print(\"far {i}\")?
    Ok(())

def squares{i}(limit: i64) -> Result[list[i64], AllocError | OverflowError[i64] | ZeroDivisionError]:
    [n * n + {i} for n in range(limit) if n % 2 == 0]

"
        )
    }

    /// Workers finish in any order, and the frontend's maps iterate in a
    /// different order on every run. Neither may reach the object.
    #[test]
    fn object_does_not_depend_on_worker_count() {
        let mut source: String = (0..UNITS).map(unit).collect();
        // One function over `SINGLE_PASS_BRANCH_ARGUMENTS`, so both register
        // allocators contribute to the object.
        source.push_str("def large(x: i64) -> Result[i64, OverflowError[i64]]:\n    mut y = x\n");
        for i in 0..SINGLE_PASS_BRANCH_ARGUMENTS / 2 + 100 {
            source.push_str(&format!("    if y > {i}:\n        y = y + 3\n"));
        }
        source.push_str("    Ok(y)\n\n");
        assert_same_object_for_any_worker_count(source);
    }

    /// Coverage counters are requested symbols like any other: the
    /// instrumented object is the same for every worker count and cache
    /// state, including a cache holding the plain build's entries.
    #[test]
    fn coverage_object_does_not_depend_on_worker_count() {
        let mut source: String = (0..UNITS).map(unit).collect();
        source.push_str("def main() -> ():\n    pass\n");
        let coverage = Build {
            coverage: true,
            ..Build::default()
        };
        let serial = object(&source, 1, coverage.clone());
        assert!(
            serial == object(&source, 8, coverage),
            "workers changed the object"
        );

        let dir = tempfile::tempdir().unwrap();
        let plain = cached(dir.path(), false);
        assert!(
            serial != object(&source, 1, plain),
            "coverage changed nothing"
        );
        let cached = Build {
            coverage: true,
            ..cached(dir.path(), false)
        };
        // Equal bytes also show no plain entry was taken for an instrumented
        // function.
        assert!(
            serial == object(&source, 2, cached.clone()),
            "cache changed the object"
        );
        assert!(
            serial == object(&source, 8, cached),
            "warm cache changed the object"
        );
    }

    /// `--dump` sets source locations, which are part of the cache key; they
    /// must not change the code. Its text must not depend on the worker count
    /// (issue #360).
    #[test]
    fn dump_changes_no_code_and_ignores_worker_count() {
        let source = "class Point:
    x: i64
    y: i64

def first[T](items: &list[T]) -> i64:
    len(items)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    p = Point(3, 4)
    xs = [p.x, p.y]?
    print(first(&xs))?
    offset = 5
    add = def [offset](v: i64) -> Result[i64, OverflowError[i64]]:
        Ok(v + offset)
    print(add(2)?)?
    Ok(())
";
        let options = super::super::DumpOptions {
            stages: super::super::DumpStage::ALL.to_vec(),
            standard_library: true,
            filter: None,
        };
        let dumped = Build {
            dump: Some(options.clone()),
            ..Build::default()
        };
        assert!(
            object(source, 1, Build::default()) == object(source, 1, dumped),
            "dump changed the object"
        );
        let text = |workers| {
            let mut heap = Heap::default();
            let program = crate::frontend::compile(source, &mut heap).unwrap();
            let dump = super::super::dump_program(
                program.ops,
                &heap,
                program.returns_status,
                false,
                crate::CpuLevel::Baseline,
                workers,
                &options,
            )
            .unwrap();
            dump.files
        };
        let serial = text(1);
        assert_eq!(serial.len(), 5);
        assert!(serial == text(8), "workers changed the dump");
    }

    /// The object for `source` with `build`, as bytes.
    const FOLDING: &str = "from std.units import Length, Time

def total[D: Dimension](xs: &list[Quantity[f64, D]]) -> Quantity[f64, D]:
    mut acc = Quantity[f64, D](0.0)
    for x in xs:
        acc = acc + x
    acc

def kept(x: i64) -> i64:
    x

def also_kept(x: i64) -> i64:
    x

def shared(x: i64) -> i64:
    x

def main() -> Result[(), IoError | AllocError | OverflowError[i64]]:
    lengths = [Quantity[f64, Length](1.0)]?
    times = [Quantity[f64, Time](2.0)]?
    f = kept
    g = also_kept
    print(total(&lengths), total(&times), f == g, f(1) + g(2) + shared(3))?
    Ok(())
";

    fn object_symbol_name(file: &object::File<'_>, name: &str) -> String {
        // Mach-O adds one underscore; the linkage name's own underscores matter.
        if file.format() == object::BinaryFormat::MachO {
            format!("_{name}")
        } else {
            name.to_owned()
        }
    }

    /// Instances that differ only in dimension share one body, and so does a
    /// function equal to another. Functions used as values keep their own
    /// addresses, since function values compare addresses.
    #[test]
    fn identical_bodies_share_code() {
        use object::{Object, ObjectSymbol};
        let bytes = object(FOLDING, 1, Build::default());
        let file = object::File::parse(bytes.as_slice()).unwrap();
        let at = |name: &str| {
            let name = object_symbol_name(&file, name);
            let symbol = file
                .symbols()
                .find(|symbol| symbol.name() == Ok(name.as_str()))
                .unwrap_or_else(|| panic!("no symbol {name}"));
            (symbol.section_index(), symbol.address())
        };
        // Instance numbers depend on instantiation order, so find the two
        // `total` instances by prefix; FOLDING has no other generics.
        let prefix = object_symbol_name(&file, "__plenty_fn___plenty_generic_");
        let instances: Vec<_> = file
            .symbols()
            .filter(|symbol| symbol.name().is_ok_and(|name| name.starts_with(&prefix)))
            .map(|symbol| (symbol.section_index(), symbol.address()))
            .collect();
        assert_eq!(instances.len(), 2, "{instances:?}");
        assert_eq!(instances[0], instances[1]);
        let kept = at("__plenty_fn_kept");
        assert_ne!(kept, at("__plenty_fn_also_kept"));
        assert_eq!(kept, at("__plenty_fn_shared"));
    }

    #[test]
    fn folded_object_does_not_depend_on_worker_count() {
        let serial = object(FOLDING, 1, Build::default());
        assert!(serial == object(FOLDING, 8, Build::default()));
    }

    fn object(source: &str, workers: usize, build: Build) -> Vec<u8> {
        let mut heap = Heap::default();
        let program = crate::frontend::compile(source, &mut heap).unwrap();
        super::super::object_bytes(program.ops, &heap, Some(false), &[], None, workers, build)
            .unwrap()
    }

    /// A build using the cache in `dir`. With `check`, Cranelift compiles
    /// every hit again and asserts the cached code matches.
    fn cached(dir: &std::path::Path, check: bool) -> Build {
        Build {
            cache: Cache::open(&CacheMode::Directory(dir.to_path_buf())),
            check_cache_hits: check,
            ..Build::default()
        }
    }

    /// Workers, and the cache in any state, must not change the object
    /// (issues #58 and #144).
    fn assert_same_object_for_any_worker_count(mut source: String) {
        source.push_str("def main() -> ():\n    pass\n");
        let serial = object(&source, 1, Build::default());
        assert!(
            serial == object(&source, 0, Build::default()),
            "caller-thread fallback changed the object"
        );
        assert!(
            serial == object(&source, 2, Build::default()),
            "two workers changed the object"
        );
        assert!(
            serial == object(&source, 8, Build::default()),
            "eight workers changed the object"
        );

        let dir = tempfile::tempdir().unwrap();
        let checked = cached(dir.path(), true);
        assert!(
            serial == object(&source, 1, checked.clone()),
            "cold cache changed the object"
        );
        let hits = checked.cache.as_ref().unwrap().stats().hits;
        assert!(
            serial == object(&source, 8, checked),
            "warm cache changed the object"
        );
        let warm = cached(dir.path(), true);
        assert!(
            serial == object(&source, 2, warm.clone()),
            "warm cache changed the object"
        );
        let stats = warm.cache.unwrap().stats();
        assert_eq!(stats.misses, 0, "a warm cache missed: {stats:?}");
        assert!(stats.hits > hits, "{stats:?}");

        // The same without Cranelift's hit checks, which are an ISA flag of
        // their own: the entries plain builds use.
        let dir = tempfile::tempdir().unwrap();
        assert!(serial == object(&source, 3, cached(dir.path(), false)));
        assert!(serial == object(&source, 1, cached(dir.path(), false)));
    }

    /// Two programs whose functions build the same stencil but request
    /// different symbols (type metadata, trap tables for other source
    /// positions) must each get their own symbols from a cached entry.
    #[test]
    fn cached_code_resolves_each_programs_own_symbols() {
        let shows = |ty: &str, lead: &str| {
            format!(
                "{lead}def show(items: {ty}) -> Result[(), IoError]:
    print(items)?
    print(items[0])?
    Ok(())

def main() -> ():
    pass
"
            )
        };
        let ints = shows("list[i64]", "");
        let strs = shows("list[str]", "\n\n# shifted\n");
        for check in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let cold = cached(dir.path(), check);
            assert!(object(&ints, 2, Build::default()) == object(&ints, 2, cold.clone()));
            // Reuse the same Cache to exercise parameter changes on memory
            // hits, then a fresh Cache for disk hits.
            assert!(object(&strs, 2, Build::default()) == object(&strs, 2, cold));
            let warm = cached(dir.path(), check);
            assert!(object(&strs, 2, Build::default()) == object(&strs, 2, warm.clone()));
            assert!(warm.cache.unwrap().stats().hits > 0);
        }
    }

    /// The build's ISA with `flags` changed, as the cache key sees it.
    fn isa_with(flags: &[(&str, &str)]) -> OwnedTargetIsa {
        use cranelift_codegen::settings::{self, Configurable};
        let mut builder = settings::builder();
        for (name, value) in [("is_pic", "true"), ("enable_llvm_abi_extensions", "true")]
            .iter()
            .chain(flags)
        {
            builder.set(name, value).unwrap();
        }
        cranelift_native::builder_with_options(false)
            .unwrap()
            .finish(settings::Flags::new(builder))
            .unwrap()
    }

    /// `return value` with the given type, calling the imported function
    /// `callee` first when given: the body, signature, and callee identity
    /// are the stencil inputs the key must and must not react to.
    fn constant(ty: cranelift_codegen::ir::Type, value: i64, callee: Option<u32>) -> Function {
        let mut signature = Signature::new(targets().ordinary.default_call_conv());
        signature.returns.push(AbiParam::new(ty));
        let mut func = Function::with_name_signature(UserFuncName::default(), signature.clone());
        let mut context = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut func, &mut context);
        let entry = builder.create_block();
        builder.switch_to_block(entry);
        if let Some(index) = callee {
            let signature = builder.import_signature(signature);
            let name = builder
                .func
                .declare_imported_user_function(ir::UserExternalName::new(0, index));
            let callee = builder.import_function(ir::ExtFuncData {
                name: ir::ExternalName::user(name),
                signature,
                colocated: true,
                patchable: false,
            });
            builder.ins().call(callee, &[]);
        }
        let result = builder.ins().iconst(ty, value);
        builder.ins().return_(&[result]);
        builder.seal_all_blocks();
        builder.finalize(crate::codegen::FRONTEND);
        func
    }

    /// Every input the key covers, changed one at a time, is a miss, and
    /// per-program function identities are not an input: that is what lets
    /// one program's `std` code serve another.
    #[test]
    fn key_covers_the_stencil_and_isa_flags_but_not_symbol_identities() {
        // `CacheKeyHash` has no `Debug`; its `Display` is the whole hash.
        let compute_cache_key = |isa: &dyn TargetIsa, func: &Function| {
            cranelift_codegen::incremental_cache::compute_cache_key(isa, func).to_string()
        };
        let targets = targets();
        let isa = &*targets.ordinary;
        let key = compute_cache_key(isa, &constant(types::I64, 1, Some(3)));
        assert_eq!(
            key,
            compute_cache_key(isa, &constant(types::I64, 1, Some(3)))
        );
        assert_eq!(
            key,
            compute_cache_key(isa, &constant(types::I64, 1, Some(7))),
            "the callee's identity is applied after compilation"
        );
        assert_ne!(
            key,
            compute_cache_key(isa, &constant(types::I64, 2, Some(3))),
            "body"
        );
        assert_ne!(
            key,
            compute_cache_key(isa, &constant(types::I32, 1, Some(3))),
            "signature"
        );
        assert_ne!(
            key,
            compute_cache_key(isa, &constant(types::I64, 1, None)),
            "callees"
        );
        assert_ne!(
            key,
            compute_cache_key(&*targets.single_pass, &constant(types::I64, 1, Some(3))),
            "register allocator"
        );
        let function = constant(types::I64, 1, Some(3));
        let base = compute_cache_key(&*isa_with(&[]), &function);
        for (name, value) in [
            ("opt_level", "speed"),
            ("enable_verifier", "false"),
            ("enable_probestack", "true"),
            ("preserve_frame_pointers", "true"),
            ("enable_incremental_compilation_cache_checks", "true"),
        ] {
            assert_ne!(
                base,
                compute_cache_key(&*isa_with(&[(name, value)]), &function),
                "{name}"
            );
        }
    }

    #[test]
    fn cached_results_share_bytes_until_object_placement() {
        let isa = targets().ordinary;
        let dir = tempfile::tempdir().unwrap();
        let function = constant(types::I64, 123, Some(7));
        let id = FuncId::from_u32(0);
        let mut context = Context::new();
        let plain = compile_uncaptured(&mut context, &*isa, id, function.clone(), None).unwrap();
        assert!(matches!(plain.bytes, CodeBytes::Owned(_)));

        // Exercise a cold compilation and a fresh cache reading that entry
        // from disk. Both return the cache's allocation, not a result copy.
        for warm in [false, true] {
            let cache = Cache::open(&CacheMode::Directory(dir.path().to_path_buf())).unwrap();
            context.func = function.clone();
            let original = cache.compile(&mut context, &*isa).unwrap();
            context.clear();
            assert_eq!(cache.stats().misses, u64::from(!warm));

            let results = std::thread::scope(|scope| {
                (0..8)
                    .map(|_| {
                        let cache = &cache;
                        let isa = &isa;
                        let function = &function;
                        scope.spawn(move || {
                            compile_uncaptured(
                                &mut Context::new(),
                                &**isa,
                                id,
                                function.clone(),
                                Some(cache),
                            )
                            .unwrap()
                        })
                    })
                    .collect::<Vec<_>>()
                    .into_iter()
                    .map(|handle| handle.join().unwrap())
                    .collect::<Vec<_>>()
            });
            for result in &results {
                let CodeBytes::Cached(code) = &result.bytes else {
                    panic!("cached emission copied the machine code");
                };
                assert!(Arc::ptr_eq(code, &original));
                assert_eq!(result.bytes.as_slice().as_ptr(), original.bytes.as_ptr());
            }
            drop(original);
            drop(cache);
            for result in results {
                assert_eq!(result.bytes.as_slice(), plain.bytes.as_slice());
            }
        }
    }

    /// `Worker::define` recognises the fork's rejection of a 256-bit form by
    /// the exported prefix, compiled directly or through the cache. Building
    /// at x86-64-v3 does not need an AVX2 host.
    #[test]
    fn rejected_256_bit_forms_are_reported_with_the_fork_prefix() {
        let isa = super::super::level_isa(
            "x86_64-unknown-linux-gnu",
            crate::CpuLevel::X86_64V3,
            "backtracking",
            "speed",
            false,
        )
        .unwrap();
        let mut func = constant(types::I64, 1, None);
        insert_unsupported_wide(&mut func);
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(&CacheMode::Directory(dir.path().to_path_buf())).unwrap();
        let mut context = Context::new();
        for cache in [None, Some(&*cache)] {
            let id = FuncId::from_u32(1);
            let Err(message) = compile_uncaptured(&mut context, &*isa, id, func.clone(), cache)
            else {
                panic!("the fork admitted `fneg` of an F64X4");
            };
            assert!(message.starts_with(UNSUPPORTED_256_BIT), "{message}");
        }
    }

    #[test]
    fn memoized_stencils_keep_each_functions_own_relocations() {
        let isa = targets().ordinary;
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(&CacheMode::Directory(dir.path().to_path_buf())).unwrap();
        let mut context = Context::new();
        for callee in [3, 7, 42] {
            let func = constant(types::I64, 1, Some(callee));
            let id = FuncId::from_u32(callee + 100);
            let plain = compile_uncaptured(&mut context, &*isa, id, func.clone(), None).unwrap();
            let cached = compile_uncaptured(&mut context, &*isa, id, func, Some(&cache)).unwrap();
            assert_eq!(plain.bytes.as_slice(), cached.bytes.as_slice());
            assert_eq!(plain.alignment, cached.alignment);
            assert!(!cached.relocs.is_empty());
            assert_eq!(plain.relocs.len(), cached.relocs.len());
            for (plain, cached) in plain.relocs.iter().zip(&cached.relocs) {
                assert_eq!(format!("{:?}", plain.name), format!("{:?}", cached.name));
                assert_eq!(plain.offset, cached.offset);
                assert_eq!(plain.kind, cached.kind);
                assert_eq!(plain.addend, cached.addend);
            }
        }
        assert_eq!(cache.stats().misses, 1);
        assert_eq!(cache.stats().hits, 2);
        assert_eq!(cache.stats().bytes_read, 0, "duplicates reuse decoded code");

        // A fresh compile decodes the disk entry exactly once, even when
        // workers ask for that stencil concurrently.
        let cache = Cache::open(&CacheMode::Directory(dir.path().to_path_buf())).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let cache = &cache;
                let isa = &isa;
                scope.spawn(move || {
                    let mut context = Context::new();
                    context.func = constant(types::I64, 1, Some(3));
                    cache.compile(&mut context, &**isa).unwrap()
                });
            }
        });
        let stats = cache.stats();
        assert_eq!(stats.hits, 8);
        assert_eq!(stats.misses, 0);
        assert_eq!(stats.bytes_read, cache_size(dir.path()));
    }

    fn cache_size(path: &std::path::Path) -> u64 {
        crate::cache::summary(&CacheMode::Directory(path.to_path_buf()))
            .unwrap()
            .bytes
    }

    #[test]
    fn cache_entries_interoperate_with_upstream_compilation() {
        let isa = targets().ordinary;
        for upstream_first in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let cache = Cache::open(&CacheMode::Directory(dir.path().to_path_buf())).unwrap();
            let function = constant(types::I64, 123, Some(7));
            let mut context = Context::new();
            for upstream in [upstream_first, !upstream_first] {
                context.clear();
                context.func = function.clone();
                if upstream {
                    let mut store = cache.store();
                    let (_, hit) = context
                        .compile_with_cache(&*isa, &mut store, &mut ControlPlane::default())
                        .unwrap();
                    store.finish(hit);
                } else {
                    cache.compile(&mut context, &*isa).unwrap();
                }
            }
            assert_eq!(cache.stats().hits, 1);
            assert_eq!(cache.stats().misses, 1);
        }
    }

    /// Symbols a body declares on first use: type metadata, trap-site tables,
    /// thread and executor adapters, generator frames, runtime imports.
    fn declaring_unit(i: usize) -> String {
        format!(
            "def count{i}(start: i64) -> Generator[Result[i64, OverflowError[i64] | ZeroDivisionError]]:
    mut remaining = start
    while remaining > 0:
        value = checked:
            remaining * ({i} + 2) + 1
        yield value
        # remaining > 0 proves decrement stays in [0, MAX-1].
        unchecked:
            remaining = remaining - 1

def table{i}(n: i64) -> Result[dict[str, list[i64]], AllocError | OverflowError[i64]]:
    mut table: dict[str, list[i64]] = {{}}?
    table.insert(\"k{i}\", [n, n + {i}]?)?
    Ok(table)

def worker{i}(n: i64) -> Result[list[i64], AllocError | OverflowError[i64]]:
    [x * {i} for x in range(n)]

def scaled{i}(n: i64) -> Result[i64, OverflowError[i64]]:
    Ok(n * {i} + 1)

# Spawn, pool and map jobs each contribute their own errors.
def run{i}(n: i64) -> Result[(), AllocError | IoError | PoolError | PoolMapError | SpawnError[()] | OverflowError[i64] | ZeroDivisionError]:
    for value in count{i}(n):
        print(value?)?
    print(table{i}(n)?[\"k{i}\"][1] // n)?
    with spawn(worker{i}, n).drop_job()? as task:
        print(task.join()?)?
    with ThreadPoolExecutor(2, 2)? as pool:
        mapped = pool.map(scaled{i}, range(n))?
        print([value? for value in mapped]?)?
    Ok(())

"
        )
    }

    #[test]
    fn declarations_do_not_depend_on_worker_count() {
        assert_same_object_for_any_worker_count((0..UNITS / 4).map(declaring_unit).collect());
    }
}
