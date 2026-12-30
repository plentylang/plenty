//! Cached monomorphization shared by explicit and inferred calls during lowering.

use super::*;
use crate::ownership::Instantiation;
use std::collections::VecDeque;
use std::fmt::Write as _;

/// Repeats allowed along a dependency chain. A chain in which no declaration
/// repeats is no longer than the program's number of generic functions and
/// generator consumers, so the depth limit adds that number: only steps that
/// repeat a declaration can exceed it, and unbounded expansion repeats one
/// without end (issue #435).
const MAX_SPECIALIZATION_REPEATS: usize = 256;
/// Bounds expansion that branches within the depth limit, such as `f[T]`
/// requiring both `f[list[T]]` and `f[Box[T]]`. A program has finitely many
/// templates, so unbounded expansion must grow one of them without bound
/// (issue #428).
const MAX_TEMPLATE_INSTANCES: usize = 16_384;
/// Bounds the work of expansion that drags other templates along, each of
/// which can approach the per-template limit before one reaches it. Breadth
/// stays well below it: the 200x200 generic compile benchmark needs 40,000
/// (issue #428).
const MAX_FUNCTION_INSTANCES: usize = 262_144;

/// The type parser rejects `Callable` and `OnceCallable` without a signature,
/// so a callable bound always carries at least its return type in `args`.
pub(super) fn callable_bound(bound: &TypeRef) -> bool {
    matches!(bound.name.as_deref(), Some("Callable" | "OnceCallable"))
}

/// The test a type must pass to satisfy the built-in constraint `bound`
/// names.
pub(super) fn builtin_bound(bound: &TypeRef) -> Option<fn(&Ty, &TypeAliases) -> bool> {
    match bound.name.as_deref() {
        Some("IntType") => Some(|ty, _| ty.is_int()),
        Some("FloatType") => Some(|ty, _| ty.is_float()),
        Some("CopyType") => Some(|ty, _| copies(ty)),
        Some("KeyType") => Some(|ty, _| ty.hashable()),
        Some("ZeroTest") => Some(|ty, aliases| aliases.supports_zero_test(ty)),
        Some("Dimension") => Some(|ty, _| dimensions::is_dimension(ty)),
        _ => None,
    }
}

/// Whether the built-in `bound` looks inside the definitions its argument
/// reaches, so that it cannot be decided before they exist.
pub(super) fn reads_definition(bound: &TypeRef) -> bool {
    matches!(bound.name.as_deref(), Some("CopyType" | "KeyType"))
}

/// `CopyType` admits every type argument that copies on ordinary use. Type
/// arguments are never references, so this is the value rule alone; see
/// book/src/design/language/05-ownership/01-bindings-moves-and-copies.md.
fn copies(ty: &Ty) -> bool {
    !dimensions::is_dimension(ty) && !ty.affine()
}

/// The diagnostic for a type argument `ty` that fails the built-in `bound`.
pub(super) fn unsatisfied_builtin(bound: &TypeRef, ty: &Ty) -> String {
    let name = bound.name.as_deref().unwrap();
    if name == "CopyType" {
        let help = match ty {
            Ty::Class(t) if t.try_get().is_some_and(|t| !t.copy) => {
                "; a class copies only when it is declared `@copy`"
            }
            Ty::Enum(t) if t.try_get().is_some_and(|t| !t.copy) => {
                "; an enum copies only when it is declared `@copy`"
            }
            _ => "",
        };
        format!("{ty} does not satisfy CopyType: it moves on ordinary use{help}")
    } else if name == "KeyType" {
        ty.key_type_error(&format!("{ty} does not satisfy KeyType"))
    } else {
        format!("{ty} does not satisfy {name}")
    }
}

pub(super) fn callable_pattern(bound: &TypeRef) -> TypeRef {
    let mut pattern = bound.clone();
    pattern.name = Some("Callable".into());
    pattern
}

pub(super) fn check_callable_bound(
    bound: &TypeRef,
    ty: &Ty,
    replacements: &Substitution,
    aliases: &TypeAliases,
    at: &Token,
) -> Result<()> {
    let mut pattern = callable_pattern(bound);
    substitute(&mut pattern, replacements)?;
    let Some(Ty::Callable(expected)) = pattern.resolve(aliases)? else {
        unreachable!("Callable constraint resolves to a callable signature")
    };
    let consumed = matches!(ty, Ty::Closure(t) if t.once)
        || matches!(ty, Ty::BoxedCallable(_, crate::op::BoxedMode::Once));
    if callables::signature(ty) != Some(expected.as_ref())
        || (bound.name.as_deref() == Some("Callable") && consumed)
    {
        let requirement =
            expected
                .to_string()
                .replacen("Callable", bound.name.as_deref().unwrap(), 1);
        let hint = if callables::signature(ty) == Some(expected.as_ref()) && consumed {
            if matches!(ty, Ty::Closure(t) if t.borrowed) {
                "; a one-shot closure with borrowed captures can only be consumed locally".into()
            } else {
                format!(
                    "; a one-shot callback is consumed by its call; use `F: {}` with an owned `F` parameter for a consuming callback API",
                    expected.to_string().replacen("Callable", "OnceCallable", 1)
                )
            }
        } else {
            String::new()
        };
        return Err(at.error(format!("{ty} does not satisfy {requirement}{hint}")));
    }
    Ok(())
}

/// The parameter and return types of a function, resolved.
pub(super) type Signature = (Vec<Ty>, Type);
/// A concrete function declared by `prepare`, with its resolved signature.
pub(super) type Prepared = (functions::Symbol, Arc<Function>, Signature);

/// Declares every function and validates every protocol. Concrete functions
/// from embedded `std` sources are recorded and parked until lowered code
/// references them (issue #1112). Returns the resolved signatures of all
/// concrete functions from `functions`, in declaration order, so registering
/// their signatures does not resolve them again.
#[cfg_attr(feature = "profile", hotpath::measure)]
pub(super) fn prepare(
    mut functions: Vec<Function>,
    aliases: &TypeAliases,
    protocols: Vec<protocols::Protocol>,
    kept: &[&Function],
    standard_sources: HashSet<Arc<str>>,
    table: &mut functions::Functions,
) -> Result<(Engine, Vec<Prepared>)> {
    aliases.validate_data_bounds()?;
    functions.extend(aliases.data.factories(aliases)?);
    let mut retention = retention::Retention::new(&functions, aliases);
    for f in kept {
        retention.keep(&f.body);
    }
    let mut declarations = HashMap::default();
    let conflict = |protocol: &protocols::Protocol| {
        protocol.at.error(format!(
            "protocol `{}` is already defined or conflicts with another declaration",
            protocol.name
        ))
    };
    for protocol in &protocols {
        if aliases.contains_key(&protocol.name)
            || declarations
                .insert(protocol.name.clone(), protocol.clone())
                .is_some()
        {
            return Err(conflict(protocol));
        }
        protocols::validate_associated(protocol)?;
        // Validate requirements even if no function uses this protocol. The
        // receiver placeholder is replaced by the implementing class at use.
        for method in &protocol.methods {
            aliases.probe(
                std::iter::once(&protocol.name)
                    .chain(protocol.type_params.iter().map(|(n, _)| n))
                    .chain(protocol.associated.iter().map(|member| &member.name))
                    .chain(method.type_params.iter().map(|(n, _)| n)),
                |validation| protocols::signature(method, validation).map(drop),
            )?;
        }
    }
    // Requirement parameters are constrained by protocols, which may be
    // declared after the protocol that uses them.
    for protocol in &protocols {
        for method in &protocol.methods {
            for bound in method.type_params.iter().filter_map(|(_, b)| b.as_ref()) {
                let Some(declaration) = bound.name.as_ref().and_then(|name| declarations.get(name))
                else {
                    return Err(bound
                        .at
                        .error("requirement parameters take only protocol constraints"));
                };
                if !declaration.associated.is_empty() {
                    return Err(bound.at.error(
                        "generic method requirements cannot use protocol bounds with associated types",
                    ));
                }
                protocols::validate_application(declaration, bound)?;
            }
        }
    }
    let mut methods = HashMap::default();
    let mut signatures = Vec::with_capacity(functions.len());
    for f in functions.iter().filter(|f| f.type_params.is_empty()) {
        // Every signature is resolved here, so its errors are reported
        // first, but only a method's can satisfy a protocol. A program-wide
        // table would cost a name copy and a cache miss per function
        // (issue #57); the list kept for registration is in declaration order.
        let signature = protocols::signature(f, aliases)?;
        if crate::record::is_method(&f.name) {
            methods.insert(f.name.clone(), signature.clone());
        }
        signatures.push(signature);
    }
    let mut engine = Engine {
        entry_format_at: None,
        protocols: declarations,
        methods,
        templates: HashMap::default(),
        defaults: HashMap::default(),
        ceilings: HashMap::default(),
        constants: HashMap::default(),
        call_wrappers: HashMap::default(),
        wrapper_sources: HashMap::default(),
        serial_stack: HashMap::default(),
        deferred_reporting: HashMap::default(),
        unused_methods: HashMap::default(),
        deferred_std: 0,
        deferred_std_generators: 0,
        cache: HashMap::default(),
        template_ids: HashMap::default(),
        instantiated: Vec::new(),
        instances: 0,
        specializable: 0,
        specialization_depths: HashMap::default(),
        pending: VecDeque::new(),
        compiled: Vec::new(),
        tail_candidates: HashMap::default(),
        active: HashSet::default(),
        pending_origins: Vec::new(),
        origin_path: Vec::new(),
        recursive_origins: HashSet::default(),
        frames: HashMap::default(),
        display_names: HashMap::default(),
        frame_instances: HashMap::default(),
        lent: Vec::new(),
        lent_ids: HashMap::default(),
        join_hints: HashMap::default(),
        joined_returns: HashSet::default(),
        relower: false,
        required: HashMap::default(),
        unsubstituted: HashMap::default(),
        protocol_instances: HashSet::default(),
        sum_bounds: HashMap::default(),
        source_root: None,
        standard_sources,
        source_facts: None,
        retention,
        warnings: Vec::new(),
    };
    let mut prepared = Vec::with_capacity(signatures.len());
    let mut signatures = signatures.into_iter();
    for f in functions {
        if f.name == "main" {
            engine.entry_format_at = Some(f.at.clone());
        }
        if table.declared(&f.name).is_some()
            || engine.templates.contains_key(&f.name)
            || aliases.contains_key(&f.name)
        {
            return Err(f.at.error(format!(
                "function `{}` is already defined or conflicts with a type alias",
                f.name
            )));
        }
        if f.type_params.is_empty() {
            let signature = signatures
                .next()
                .expect("every concrete function resolved a signature");
            let defer = f.name != "main"
                && f.export.is_none()
                && f.at
                    .source()
                    .is_some_and(|source| engine.standard_sources.contains(&source));
            let (symbol, f) = if defer {
                engine.defer_std(f, table)
            } else {
                engine.declare_concrete(f, table)
            };
            prepared.push((symbol, f, signature));
        } else {
            if f.name == "main" {
                return Err(f.at.error("main cannot have type parameters"));
            }
            engine.validate_template(&f, aliases)?;
            engine.record_defaults(&f);
            engine.retention.template(&f);
            // These builtin factories only construct concrete fields; they
            // add no generic dependency depth. Counting Quantity would change
            // the reported limit even in programs that never use dimensions.
            if !matches!(
                f.name.as_str(),
                "OverflowError" | "ShiftCountError" | "Quantity"
            ) {
                engine.specializable += 1;
            }
            engine.templates.insert(f.name.clone(), Arc::new(f));
        }
    }
    // Checked against the function tables, which exist anyway: a table of
    // every function name for a few protocols cost time per function in any
    // program importing a module that declares one (issue #57).
    if let Some(protocol) = protocols
        .iter()
        .find(|p| table.declared(&p.name).is_some() || engine.templates.contains_key(&p.name))
    {
        return Err(conflict(protocol));
    }
    Ok((engine, prepared))
}

#[derive(PartialEq, Eq, Hash)]
pub(super) struct WrapperSource {
    pub(super) callee: String,
    pub(super) positions: Vec<usize>,
}

#[derive(Clone)]
pub(super) struct Engine {
    /// Entry reporting formats with the application's access, like print in main.
    pub(super) entry_format_at: Option<Token>,
    protocols: HashMap<String, protocols::Protocol>,
    pub(super) methods: HashMap<String, Signature>,
    pub(super) templates: HashMap<String, Arc<Function>>,
    /// Retained after lowering without keeping complete function bodies alive.
    pub(super) defaults: HashMap<String, Vec<Option<Expr>>>,
    pub(super) ceilings: HashMap<String, Vec<(String, Option<StaticCheck>)>>,
    pub(super) constants: HashMap<String, Arc<Function>>,
    pub(super) call_wrappers: HashMap<Arc<WrapperSource>, String>,
    /// Only wrappers and their specializations need source argument order.
    /// Scanning the instance cache for each ordinary call makes lowering quadratic.
    pub(super) wrapper_sources: HashMap<String, Arc<WrapperSource>>,
    pub(super) serial_stack: HashMap<String, serial_stack::Guard>,
    /// Conditional Context methods retain their declarations without lowering
    /// an unsupported cause's formatting body merely by constructing Context.
    deferred_reporting: HashMap<String, (functions::Symbol, Arc<Function>)>,
    /// Methods of generic data instances that no lowered code has used yet,
    /// by function name. Their signatures are registered; their bodies are
    /// checked only once a use queues them (`demand_method`).
    unused_methods: HashMap<String, UnusedMethod>,
    /// Concrete functions from embedded `std` sources parked in `Functions`
    /// with `Declared::deferred == true` until lowered code references them.
    deferred_std: usize,
    /// Subset of `deferred_std` whose bodies `yield`, so `demand_references`
    /// skips type-driven `generator_references` walks when none are parked.
    deferred_std_generators: usize,
    /// Function instance symbols by template (its index in `instantiated`)
    /// and type arguments.
    cache: HashMap<(u32, Vec<Argument>), String>,
    /// Indices of templates with instances in `instantiated`. Numbering
    /// them spares the cache a name copy per call (issue #436).
    template_ids: HashMap<Arc<str>, u32>,
    /// Each template with instances, and how many it has, which
    /// `MAX_TEMPLATE_INSTANCES` limits. Counted here rather than by keying
    /// the cache by template: most templates have one instance, and a table
    /// per template costs more than that instance.
    instantiated: Vec<(Arc<str>, usize)>,
    /// Function instances created, which number their symbols.
    instances: usize,
    /// Generic functions and methods declared so far, and generator consumers
    /// specialized so far, which extend the depth limit. Counted apart from
    /// `templates` so that releasing a template cannot lower the limit.
    pub(super) specializable: usize,
    /// First-requiring dependency depth, also inherited by lifted code.
    /// Generator consumer frames have entries too. Keyed by symbol, like
    /// `required`, so an instance costs no name copy or string hash here
    /// (issue #436).
    pub(super) specialization_depths: HashMap<functions::Symbol, usize>,
    /// Functions to lower, with their symbols in the function table.
    pub(super) pending: VecDeque<(functions::Symbol, Arc<Function>)>,
    pub(super) compiled: Vec<Op>,
    pub(super) tail_candidates: HashMap<String, Vec<tail_calls::Candidate>>,
    pub(super) active: HashSet<functions::Symbol>,
    /// Unchecked callees whose bodies determine the current caller's loans.
    pub(super) pending_origins: Vec<functions::Symbol>,
    /// Suspended callers, in order, for detecting recursive origin selection.
    pub(super) origin_path: Vec<functions::Symbol>,
    pub(super) recursive_origins: HashSet<functions::Symbol>,
    pub(super) frames: HashMap<(String, Vec<Ty>), String>,
    /// Source names of generic instances and frame specializations, by
    /// symbol, for diagnostics after lowering (`Origins::display`).
    pub(super) display_names: HashMap<String, Arc<str>>,
    /// Frame specializations of each generator consumer.
    pub(super) frame_instances: HashMap<String, usize>,
    /// Pipelines lent to `&mut Iter[T]` parameters, by identity, and each
    /// identity by lender and plan index. Relowering a lender replaces its
    /// entries.
    pub(super) lent: Vec<Arc<super::pipelines::Lent>>,
    pub(super) lent_ids: HashMap<(functions::Symbol, usize), usize>,
    /// Joined producer types by function and the position of the value that
    /// takes them; see [`super::generators::Rejoin`].
    pub(super) join_hints: HashMap<functions::Symbol, HashMap<crate::diagnostic::Position, Ty>>,
    /// Factories whose inferred output joins producers in `Option`/`Result`
    /// payloads, so a later pass may join further producers.
    pub(super) joined_returns: HashSet<functions::Symbol>,
    /// Set by a lowering pass that recorded a join: `lower_function` lowers
    /// that function again.
    pub(super) relower: bool,
    /// The use that first required each generic instance, by function symbol.
    /// Functions of ordinary code have no entry.
    pub(super) required: HashMap<functions::Symbol, Arc<Instantiation>>,
    /// Queued instances whose bodies are still their templates' bodies,
    /// with the replacements for their type parameters.
    unsubstituted: HashMap<functions::Symbol, (Arc<Function>, Substitution)>,
    /// Specializations checked under protocol contracts, including lifted code.
    /// Method calls in these bodies cannot inherit implementation-only defaults.
    pub(super) protocol_instances: HashSet<String>,
    /// Anonymous sums substituted for a protocol-bounded type parameter, by
    /// instance symbol, including lifted code. Only method calls in these
    /// bodies dispatch through the bound's protocol (issue #875).
    pub(super) sum_bounds: HashMap<String, Vec<(Ty, String)>>,
    pub(super) source_root: Option<std::path::PathBuf>,
    pub(super) standard_sources: HashSet<Arc<str>>,
    /// The last source `source_facts` described, and the result. Functions
    /// arrive module by module, so this spares a path copy and a path hash
    /// per function.
    source_facts: Option<(Arc<str>, Arc<str>, bool)>,
    pub(super) retention: retention::Retention,
    /// Lint reports so far, in lowering order; see `diagnostic::settle`.
    pub(super) warnings: Vec<crate::diagnostic::Warning>,
}

/// What later calls need from a concrete function after it joined the queue.
#[derive(Clone)]
pub(super) struct Declared {
    /// Whether `f.new(...)` builds a generator frame.
    pub(super) yields: bool,
    /// The declaration, shared with `pending`. A generator factory is lowered
    /// ahead of the queue, or copied under a frame symbol, through this handle.
    /// It is `None` once the function is lowered: its syntax tree is released
    /// then, not at the end of the program (issue #54).
    pub(super) function: Option<Arc<Function>>,
    /// Whether the function is lowered. Kept here, not in a table of its own:
    /// each whole-program table costs a cache miss per function (issue #57).
    pub(super) lowered: bool,
    /// Whether this concrete embedded `std` function is waiting on demand
    /// rather than queued in `Engine::pending` (issue #1112).
    pub(super) deferred: bool,
}

/// A method of a generic data instance, declared but not queued.
#[derive(Clone)]
pub(super) struct UnusedMethod {
    symbol: functions::Symbol,
    function: Arc<Function>,
    /// `Type[Arguments].method`, for diagnostics.
    display: Arc<str>,
    generator_input: bool,
}

impl Engine {
    pub(super) fn defer_reporting_method(
        &mut self,
        function: Function,
        table: &mut functions::Functions,
    ) {
        let function = Arc::new(function);
        let symbol = self.record(&function, table);
        self.deferred_reporting
            .insert(function.name.clone(), (symbol, function));
    }

    pub(super) fn require_reporting_method(&mut self, name: &str) -> Option<Arc<Function>> {
        let (symbol, function) = self.deferred_reporting.remove(name)?;
        self.pending.push_back((symbol, Arc::clone(&function)));
        Some(function)
    }

    /// Records a method of a generic data instance without queueing its body.
    /// A body that only some type arguments support is then rejected only
    /// for an instance that uses it (issue #515).
    pub(super) fn defer_method(
        &mut self,
        function: Function,
        signature: &Signature,
        display: Arc<str>,
        table: &mut functions::Functions,
    ) {
        let function = Arc::new(function);
        let symbol = self.record(&function, table);
        self.unused_methods.insert(
            function.name.clone(),
            UnusedMethod {
                symbol,
                function,
                display,
                generator_input: signature.0.iter().any(Ty::unresolved_generator),
            },
        );
    }

    pub(super) fn is_unused_method(&self, name: &str) -> bool {
        self.unused_methods.contains_key(name)
    }

    /// Queues `name` if it is an unused instance method. Errors in its body
    /// are reported at `at`, the use, or at the use that first required
    /// `outer` when the use is itself in generic code. A use without a
    /// source position is reported at the method's definition.
    pub(super) fn demand_method(
        &mut self,
        name: &str,
        at: impl FnOnce() -> Option<Position>,
        outer: Option<&Arc<Instantiation>>,
    ) {
        let Some(UnusedMethod {
            symbol,
            function,
            display,
            generator_input,
        }) = self.unused_methods.remove(name)
        else {
            return;
        };
        // The owner's instance recorded its type arguments under the method.
        let parameters = self
            .required
            .get(&symbol)
            .map(|owner| Arc::clone(&owner.parameters))
            .unwrap_or_default();
        let required = match outer {
            Some(outer) => Instantiation {
                instance: display,
                parameters,
                ..(**outer).clone()
            },
            None => Instantiation {
                at: at().unwrap_or_else(|| function.at.position()),
                requested: Arc::clone(&display),
                instance: display,
                parameters,
                unused_method: None,
            },
        };
        self.required.insert(symbol, Arc::new(required));
        // Each frame specialization copies such a declaration, which is
        // never lowered itself.
        if !generator_input {
            self.pending.push_back((symbol, function));
        }
    }

    /// Queues every unused instance method of a type the program's own
    /// package declares, for `--check-all-methods`, and returns whether there
    /// were any. No use exists, so an error is reported where the method's
    /// type was instantiated (issue #517).
    pub(super) fn demand_unused_methods(&mut self) -> bool {
        // Types from `std` and dependencies are skipped: their authors chose
        // which methods each instance supports, such as a copying `get` on a
        // container whose values cannot be copied.
        let own = |source: &Arc<str>| {
            !self.standard_sources.contains(source)
                && self
                    .source_root
                    .as_deref()
                    .is_none_or(|root| std::path::Path::new(&**source).starts_with(root))
        };
        // Symbols number methods as their types were instantiated, so the
        // first error reported does not depend on hash order.
        let mut unused: Vec<_> = self
            .unused_methods
            .iter()
            // A standalone source has no path.
            .filter(|(_, method)| method.function.at.source().is_none_or(|s| own(&s)))
            .map(|(name, method)| (method.symbol, name.clone()))
            .collect();
        unused.sort_unstable();
        for (symbol, name) in &unused {
            let method = &self.unused_methods[name];
            let display = Arc::clone(&method.display);
            let required = match self.required.get(symbol) {
                Some(owner) => {
                    let mut required = (**owner).clone();
                    if required.requested == required.instance {
                        required.requested = Arc::clone(&display);
                    }
                    required.instance = Arc::clone(&display);
                    required
                }
                None => Instantiation {
                    at: method.function.at.position(),
                    requested: Arc::clone(&display),
                    instance: Arc::clone(&display),
                    parameters: Arc::default(),
                    unused_method: None,
                },
            };
            let required = Arc::new(Instantiation {
                unused_method: Some(display),
                ..required
            });
            self.demand_method(name, || unreachable!(), Some(&required));
        }
        !unused.is_empty()
    }

    /// Clears `Declared::deferred` on `symbol` and updates the parked counts,
    /// returning `(lowered, function)` if it was parked.
    fn take_deferred_std(
        &mut self,
        symbol: functions::Symbol,
        table: &mut functions::Functions,
    ) -> Option<(bool, Option<Arc<Function>>)> {
        if self.deferred_std == 0 {
            return None;
        }
        let declared = table.declared_at(symbol)?;
        if !declared.deferred {
            return None;
        }
        let yields = declared.yields;
        let lowered = declared.lowered;
        let function = declared.function.clone();
        table
            .declared_mut(symbol)
            .expect("a deferred std function is declared")
            .deferred = false;
        self.deferred_std -= 1;
        if yields {
            self.deferred_std_generators -= 1;
        }
        Some((lowered, function))
    }

    /// Unparks `symbol` and pushes it onto `pending` unless already lowered or
    /// specialized per call via generator parameters.
    fn queue_deferred_std(&mut self, symbol: functions::Symbol, table: &mut functions::Functions) {
        let Some((lowered, function)) = self.take_deferred_std(symbol, table) else {
            return;
        };
        let generator_input = table
            .sig(symbol)
            .is_some_and(|sig| sig.inputs.iter().any(|(_, t)| t.unresolved_generator()));
        if !lowered
            && !generator_input
            && let Some(function) = function
        {
            self.pending.push_back((symbol, function));
        }
    }

    /// Queues `name` if it is a parked concrete embedded `std` function.
    pub(super) fn demand_std(&mut self, name: &str, table: &mut functions::Functions) {
        if self.deferred_std == 0 {
            return;
        }
        if let Some(symbol) = table.symbol(name) {
            self.queue_deferred_std(symbol, table);
        }
    }

    /// Marks `symbol` no longer deferred when it is lowered ahead of the queue
    /// (for example by `ensure_concrete_output`).
    pub(super) fn claim_deferred_std(
        &mut self,
        symbol: functions::Symbol,
        table: &mut functions::Functions,
    ) {
        let _ = self.take_deferred_std(symbol, table);
    }

    /// Queues every remaining parked concrete `std` function in declaration
    /// order so tests can check the entire embedded standard library eagerly
    /// and compare lazy vs. eager emission.
    #[cfg(test)]
    pub(super) fn demand_all_std(&mut self, table: &mut functions::Functions) {
        if self.deferred_std == 0 {
            return;
        }
        for symbol in table.deferred_symbols() {
            self.queue_deferred_std(symbol, table);
        }
    }

    /// Queues the unused instance methods and parked concrete embedded `std`
    /// functions named by the bodies just compiled. Within one function, the
    /// earliest use in source order is reported for unused instance methods.
    pub(super) fn demand_references(&mut self, table: &mut functions::Functions) {
        if self.unused_methods.is_empty() && self.deferred_std == 0 {
            return;
        }
        let mut uses = Vec::new();
        let mut std_uses = Vec::new();
        let check_methods = !self.unused_methods.is_empty();
        let check_std = self.deferred_std > 0;
        let check_std_generators = self.deferred_std_generators > 0;
        for op in &self.compiled {
            let Op::DefineFn(_, f) = op else {
                continue;
            };
            if check_methods {
                let first = uses.len();
                crate::threading::walk_sited(&f.body, &mut |op, site| {
                    crate::threading::function_references(op, &mut |name| {
                        if self.unused_methods.contains_key(name) {
                            uses.push((site.map(|s| (s.line, s.column)), name.to_owned(), f));
                        } else if check_std
                            && table
                                .declared(name)
                                .is_some_and(|declared| declared.deferred)
                        {
                            std_uses.push(name.to_owned());
                        }
                    });
                });
                // Positionless uses sort first and report the function itself.
                uses[first..].sort_by_key(|(site, ..)| *site);
            } else {
                crate::threading::walk(&f.body, &mut |op| {
                    crate::threading::function_references(op, &mut |name| {
                        if table
                            .declared(name)
                            .is_some_and(|declared| declared.deferred)
                        {
                            std_uses.push(name.to_owned());
                        }
                    });
                });
            }
            if check_std_generators {
                crate::op::reachability::generator_references(f, &mut |name| {
                    if table
                        .declared(name)
                        .is_some_and(|declared| declared.deferred)
                    {
                        std_uses.push(name.to_owned());
                    }
                });
            }
        }
        let uses: Vec<_> = uses
            .into_iter()
            .map(|(site, name, f)| {
                let at = match site {
                    Some((line, column)) => Some(Position {
                        file: f.origins.source.clone(),
                        line,
                        column,
                    }),
                    None => f.location.clone(),
                };
                (name, at, f.origins.required.clone())
            })
            .collect();
        for (name, at, outer) in uses {
            self.demand_method(&name, || at, outer.as_ref());
        }
        for name in std_uses {
            self.demand_std(&name, table);
        }
    }

    pub(super) fn protocol(&self, name: &str) -> Option<&protocols::Protocol> {
        self.protocols.get(name)
    }

    pub(super) fn reporting_protocol(&self) -> Option<&protocols::Protocol> {
        self.protocols
            .get("std.fmt.Formattable")
            .filter(|protocol| protocols::reporting(protocol, &self.standard_sources))
    }
    pub(super) fn record_defaults(&mut self, f: &Function) {
        if f.name.starts_with("$const.") {
            self.constants.insert(f.name.clone(), Arc::new(f.clone()));
        }
        if f.inputs.iter().any(|(_, ty)| ty.static_check().is_some()) {
            self.ceilings.insert(
                f.name.clone(),
                f.inputs
                    .iter()
                    .map(|(n, t)| (n.clone(), t.static_check()))
                    .collect(),
            );
        }
        if f.defaults.iter().any(Option::is_some) {
            self.retention.keep_defaults(&f.defaults);
            self.defaults.insert(f.name.clone(), f.defaults.clone());
        }
    }
    /// Adds a concrete function to the table without queueing it.
    pub(super) fn record(
        &mut self,
        f: &Arc<Function>,
        table: &mut functions::Functions,
    ) -> functions::Symbol {
        self.record_defaults(f);
        let symbol = table.intern(&f.name);
        self.retention.record(symbol, f);
        table.declare(
            symbol,
            Declared {
                yields: generators::yields(&f.body),
                function: Some(Arc::clone(f)),
                lowered: false,
                deferred: false,
            },
        );
        symbol
    }

    /// Parks a concrete embedded `std` function in the table without queueing
    /// its body. Lowering queues it on demand when reachable code names it.
    fn defer_std(
        &mut self,
        f: Function,
        table: &mut functions::Functions,
    ) -> (functions::Symbol, Arc<Function>) {
        let f = Arc::new(f);
        self.record_defaults(&f);
        let symbol = table.intern(&f.name);
        let yields = generators::yields(&f.body);
        table.declare(
            symbol,
            Declared {
                yields,
                function: Some(Arc::clone(&f)),
                lowered: false,
                deferred: true,
            },
        );
        self.deferred_std += 1;
        if yields {
            self.deferred_std_generators += 1;
        }
        (symbol, f)
    }

    /// Adds a concrete function to the table and to the lowering queue,
    /// returning its symbol and shared handle.
    fn declare_concrete(
        &mut self,
        f: Function,
        table: &mut functions::Functions,
    ) -> (functions::Symbol, Arc<Function>) {
        let f = Arc::new(f);
        let symbol = self.record(&f, table);
        self.pending.push_back((symbol, Arc::clone(&f)));
        (symbol, f)
    }

    /// Adds a concrete function to the table and to the lowering queue.
    pub(super) fn declare(&mut self, f: Function, table: &mut functions::Functions) {
        self.declare_concrete(f, table);
    }

    /// `source` relative to the source root (unchanged without a root), and
    /// whether it is a standard library module.
    pub(super) fn source_facts(&mut self, source: &Arc<str>) -> (Arc<str>, bool) {
        if let Some((last, relative, standard)) = &self.source_facts
            && Arc::ptr_eq(last, source)
        {
            return (Arc::clone(relative), *standard);
        }
        let relative: Arc<str> = self
            .source_root
            .as_deref()
            .and_then(|root| std::path::Path::new(&**source).strip_prefix(root).ok())
            .map_or_else(
                || Arc::clone(source),
                |relative| relative.to_string_lossy().as_ref().into(),
            );
        let standard = self.standard_sources.contains(source);
        self.source_facts = Some((Arc::clone(source), Arc::clone(&relative), standard));
        (relative, standard)
    }
}

/// Type parameters with their replacements. A declaration has few type
/// parameters, so a scan beats allocating a hash table per instance and
/// hashing every name substitution probes (issue #428).
#[derive(Clone, Default)]
pub(super) struct Substitution {
    parameters: Vec<(String, TypeRef)>,
    // Only a resolved projection may use these keys. A qualified module
    // declaration can have the same spelling.
    projections: Vec<(String, TypeRef)>,
}

impl Substitution {
    pub(super) fn get(&self, name: &str) -> Option<&TypeRef> {
        self.parameters
            .iter()
            .find_map(|(parameter, t)| (parameter == name).then_some(t))
    }

    /// Adds a replacement, or replaces the one `name` has.
    pub(super) fn insert(&mut self, name: String, replacement: TypeRef) {
        match self
            .parameters
            .iter_mut()
            .find(|(parameter, _)| *parameter == name)
        {
            Some((_, t)) => *t = replacement,
            None => self.parameters.push((name, replacement)),
        }
    }

    fn lookup_type(&self, ty: &TypeRef) -> Option<&TypeRef> {
        let name = ty.name.as_deref()?;
        if ty.projection() {
            self.projections
                .iter()
                .find_map(|(projection, t)| (projection == name).then_some(t))
        } else {
            self.get(name)
        }
    }
}

impl FromIterator<(String, TypeRef)> for Substitution {
    fn from_iter<I: IntoIterator<Item = (String, TypeRef)>>(pairs: I) -> Self {
        let mut substitution = Self::default();
        for (name, replacement) in pairs {
            substitution.insert(name, replacement);
        }
        substitution
    }
}

/// Reify concrete types without parsing their display names or losing nominal identity.
pub(super) fn type_ref(ty: &Ty, at: &Token) -> TypeRef {
    if let Ty::Array(element, count) | Ty::Slots(element, count) = ty {
        return TypeRef {
            at: at.clone(),
            concrete: Some(Box::new(ty.clone())),
            metadata: None,
            name: Some(
                if matches!(ty, Ty::Slots(..)) {
                    SLOTS_TYPE
                } else {
                    "array"
                }
                .into(),
            ),
            args: vec![
                type_ref(element, at),
                Argument::Value(value_generics::Constant {
                    ty: Ty::I64,
                    value: *count as i128,
                })
                .reference(at),
            ],
        };
    }
    let (name, children): (Option<String>, Vec<&Ty>) = match ty {
        Ty::Unit => (None, vec![]),
        Ty::Dimension(_)
        | Ty::Closure(_)
        | Ty::BoxedCallable(..)
        | Ty::BoxedProtocol(_)
        | Ty::Iter(..) => {
            return TypeRef {
                at: at.clone(),
                concrete: Some(Box::new(ty.clone())),
                metadata: None,
                name: None,
                args: vec![],
            };
        }
        Ty::Callable(sig) => (
            Some("Callable".into()),
            sig.inputs
                .iter()
                .chain(std::iter::once(sig.output.as_ref().unwrap_or(&Ty::Unit)))
                .collect(),
        ),
        Ty::List(t) => (Some("list".into()), vec![t]),
        Ty::Clist(t) => (Some("clist".into()), vec![t]),
        Ty::Future(t) => (Some("Future".into()), vec![t]),
        Ty::Atomic(t) => (Some(crate::atomic::ATOMIC.into()), vec![t]),
        Ty::Channel(t, sender) => (
            Some(if *sender { "Sender" } else { "Receiver" }.into()),
            vec![t],
        ),
        Ty::Set(t) => (Some("set".into()), vec![t]),
        Ty::Box(t) => (Some("Box".into()), vec![t]),
        Ty::Shared(t) => (Some("Shared".into()), vec![t]),
        Ty::Dict(k, v) => (Some("dict".into()), vec![k, v]),
        Ty::Range(t) => (Some("range".into()), vec![t]),
        Ty::Generator(t) => (Some("Generator".into()), vec![&t.element]),
        Ty::Ref(t, mutable) => (Some(if *mutable { "&mut" } else { "&" }.into()), vec![t]),
        Ty::View(t, mutable) => (
            Some(if *mutable { MUT_VIEW_TYPE } else { VIEW_TYPE }.into()),
            vec![t],
        ),
        Ty::Enum(t) if t.is_option() => (
            Some("Option".into()),
            vec![&t.local().variants[1].fields[0]],
        ),
        Ty::Enum(t) if t.propagatable() => (
            Some("Result".into()),
            vec![
                &t.local().variants[0].fields[0],
                &t.local().variants[1].fields[0],
            ],
        ),
        Ty::Enum(t) if t.tuple() => (
            Some("tuple".into()),
            t.local().variants[0].fields.iter().collect(),
        ),
        _ => (Some(ty.to_string()), vec![]),
    };
    TypeRef {
        // Unit has no expression operand: resolving its type reference must
        // produce None, just like a source-level `()` annotation.
        concrete: (*ty != Ty::Unit).then(|| Box::new(ty.clone())),
        metadata: None,
        at: at.clone(),
        name,
        args: children.into_iter().map(|t| type_ref(t, at)).collect(),
    }
}

fn mentions_parameter(pattern: &TypeRef, template: &Function) -> bool {
    if pattern.concrete.is_some() {
        return false;
    }
    pattern.projection()
        || template
            .type_params
            .iter()
            .any(|(name, _)| pattern.name.as_ref() == Some(name))
        || pattern.args.iter().any(|p| mentions_parameter(p, template))
}

fn contains_projection(pattern: &TypeRef) -> bool {
    pattern.projection() || pattern.args.iter().any(contains_projection)
}

/// Infer from concrete argument types without searching for implementations.
fn infer(
    pattern: &TypeRef,
    actual: &Ty,
    template: &Function,
    inferred: &mut HashMap<String, Argument>,
    aliases: &TypeAliases,
    at: &Token,
) -> Result<()> {
    infer_inner(
        pattern,
        actual,
        template,
        inferred,
        aliases,
        at,
        Inference::Coercible,
    )
}

/// The expected result of a generic call (issue #873). `open_error` marks
/// the direct operand of `?`, whose error position is not evidence.
#[derive(Clone, Copy)]
pub(super) struct Expectation<'t> {
    pub(super) ty: &'t Ty,
    pub(super) open_error: bool,
}

/// The type arguments an expected result type `expected` names for a call of
/// `template` (issue #873), learned by matching the declared output against
/// it. Only exact positions are evidence: a value converts into an anonymous
/// sum, so a parameter matched against one, such as the error of a `?`
/// operand inside a function with a wider error type, learns nothing. A
/// parameter matched twice against different types learns nothing either.
///
/// `open_error` marks the context of a `?` operand, whose error `?` converts
/// into the function's error type (erasing it into `Failure`, or widening it
/// into a sum), so only a declared `Result[...]` output's payload is evidence.
fn result_evidence(
    template: &Function,
    expected: &Ty,
    open_error: bool,
    aliases: &TypeAliases,
    at: &Token,
) -> HashMap<String, Argument> {
    let mut evidence = HashMap::default();
    let mut ambiguous = Vec::new();
    if open_error {
        if let Ty::Enum(result) = expected
            && result.is_result()
            && template.output.name.as_deref() == Some("Result")
            && let [payload, _] = template.output.args.as_slice()
        {
            let expected = Argument::Type(result.get().variants[0].fields[0].clone());
            match_result(
                payload,
                &expected,
                template,
                aliases,
                at,
                &mut evidence,
                &mut ambiguous,
            );
        }
    } else {
        match_result(
            &template.output,
            &Argument::Type(expected.clone()),
            template,
            aliases,
            at,
            &mut evidence,
            &mut ambiguous,
        );
    }
    for name in ambiguous {
        evidence.remove(&name);
    }
    evidence
}

fn match_result(
    pattern: &TypeRef,
    expected: &Argument,
    template: &Function,
    aliases: &TypeAliases,
    at: &Token,
    evidence: &mut HashMap<String, Argument>,
    ambiguous: &mut Vec<String>,
) {
    if !mentions_parameter(pattern, template) {
        return;
    }
    if let Some(name) = pattern
        .name
        .as_ref()
        .filter(|name| template.type_params.iter().any(|(n, _)| n == *name))
    {
        let exact = match expected {
            Argument::Type(ty) => {
                pattern.args.is_empty()
                    && *ty != Ty::Unit
                    && !ty.unresolved_generator()
                    && !matches!(ty, Ty::Enum(sum) if sum.anonymous())
            }
            Argument::Value(_) => true,
        };
        if !exact {
            return;
        }
        match evidence.get(name) {
            Some(previous) if previous != expected => ambiguous.push(name.clone()),
            Some(_) => {}
            None => {
                evidence.insert(name.clone(), expected.clone());
            }
        }
        return;
    }
    let Argument::Type(expected) = expected else {
        return;
    };
    if let Some((name, arguments)) = aliases.data.arguments(expected)
        && pattern.name.as_ref() == Some(&name)
        && pattern.args.len() == arguments.len()
    {
        for (pattern, argument) in pattern.args.iter().zip(&arguments) {
            match_result(
                pattern, argument, template, aliases, at, evidence, ambiguous,
            );
        }
        return;
    }
    let reified = type_ref(expected, at);
    if pattern.name.as_deref() == Some("|")
        || reified.name != pattern.name
        || reified.args.len() != pattern.args.len()
    {
        return;
    }
    for (pattern, child) in pattern.args.iter().zip(&reified.args) {
        let child = child.concrete.as_deref().cloned().unwrap_or(Ty::Unit);
        match_result(
            pattern,
            &Argument::Type(child),
            template,
            aliases,
            at,
            evidence,
            ambiguous,
        );
    }
}

/// The concrete type of parameter `pattern` when the expected result's
/// `hint` determines every type parameter it mentions.
fn hinted_parameter(
    pattern: &TypeRef,
    template: &Function,
    hint: &HashMap<String, Argument>,
    aliases: &TypeAliases,
) -> Result<Option<Ty>> {
    if hint.is_empty() {
        return Ok(None);
    }
    let mut replacements = Substitution::default();
    for (name, _) in &template.type_params {
        if let Some(argument) = hint.get(name) {
            replacements.insert(name.clone(), argument.reference(&pattern.at));
        }
    }
    let mut concrete = pattern.clone();
    substitute(&mut concrete, &replacements)?;
    if mentions_parameter(&concrete, template) {
        return Ok(None);
    }
    concrete.resolve(aliases)
}

struct InstanceBounds {
    demanded: Vec<String>,
    sum_bounds: Vec<(Ty, String)>,
}

/// Adds the expected result's evidence to the arguments' (issue #873). Both
/// are exact, so a parameter they determine differently is an error rather
/// than a choice between them.
fn combine_result_evidence(
    name: &str,
    hint: &HashMap<String, Argument>,
    inferred: &mut HashMap<String, Argument>,
    at: &Token,
) -> Result<Vec<String>> {
    let mut filled = Vec::new();
    for (param, expected) in hint {
        match inferred.get(param) {
            None => {
                inferred.insert(param.clone(), expected.clone());
                filled.push(param.clone());
            }
            Some(actual) if actual == expected => {}
            Some(Argument::Type(actual))
                if expected.as_type().is_some_and(|expected| {
                    crate::generator::refine(expected, actual).is_some()
                        || crate::sum::accepts(expected, actual)
                }) => {}
            Some(actual) => return Err(result_disagreement(name, param, actual, expected, at)),
        }
    }
    Ok(filled)
}

fn result_disagreement(
    name: &str,
    param: &str,
    actual: &Argument,
    expected: &Argument,
    at: &Token,
) -> Box<dyn Error> {
    at.error(format!(
        "type parameter `{param}` for `{name}` is {actual} from its arguments but {expected} from the expected result type; make them agree or supply explicit type arguments"
    ))
}

/// Check an argument against a parameter type that mentions no type parameter.
fn check_expected(
    expected: &Ty,
    actual: &Ty,
    coercible: bool,
    at: &Token,
    aliases: &TypeAliases,
) -> Result<()> {
    if crate::generator::refine(expected, actual).is_none()
        && !(coercible && crate::sum::accepts(expected, actual))
    {
        if let Some(message) = callables::missing_borrows(expected, actual, aliases) {
            return Err(at.error(message));
        }
        let hint = callables::mismatch_hint(expected, actual).unwrap_or_default();
        return Err(aliases.dimension_error(
            at,
            format!("expected {expected}, got {actual}{hint}"),
            [expected, actual],
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Inference<'a> {
    Coercible,
    Exact,
    ProtocolReturn {
        protocol: &'a str,
        requirement: &'a Function,
        actual: &'a Ty,
    },
}

impl Inference<'_> {
    fn exact(self) -> Self {
        match self {
            Self::Coercible => Self::Exact,
            other => other,
        }
    }
}

fn infer_inner(
    pattern: &TypeRef,
    actual: &Ty,
    template: &Function,
    inferred: &mut HashMap<String, Argument>,
    aliases: &TypeAliases,
    at: &Token,
    mode: Inference<'_>,
) -> Result<()> {
    let coercible = matches!(mode, Inference::Coercible);
    if let Some(expected) = &pattern.concrete {
        return check_expected(expected, actual, coercible, at, aliases);
    }
    // Projection occurrences carry no inference evidence from call arguments
    // or results. Check them against the completed signature after specialization.
    if pattern.projection() {
        return Ok(());
    }
    if let Some(name) = pattern
        .name
        .as_ref()
        .filter(|name| template.type_params.iter().any(|(n, _)| n == *name))
    {
        if !pattern.args.is_empty() {
            return Err(pattern
                .at
                .error("a type parameter cannot take type arguments"));
        }
        if let Some(previous) = inferred.get(name) {
            if previous != &Argument::Type(actual.clone()) {
                return Err(aliases.dimension_error(at, format!("conflicting types for `{name}` in `{}`: {previous} and {actual}; use matching argument types or explicit type arguments", template.name), previous.as_type().into_iter().chain(std::iter::once(actual))));
            }
        } else {
            inferred.insert(name.clone(), Argument::Type(actual.clone()));
        }
        return Ok(());
    }
    if !mentions_parameter(pattern, template) {
        let expected = pattern.resolve_argument(aliases)?.unwrap_or(Ty::Unit);
        return check_expected(&expected, actual, coercible, at, aliases);
    }
    if pattern.name.as_deref() == Some("|") {
        let mut candidates = vec![inferred.clone()];
        for member in crate::sum::members(actual) {
            let mut next = Vec::new();
            for candidate in &candidates {
                for alternative in &pattern.args {
                    let mut attempt = candidate.clone();
                    if infer_inner(
                        alternative,
                        &member,
                        template,
                        &mut attempt,
                        aliases,
                        at,
                        mode.exact(),
                    )
                    .is_ok()
                        && !next.contains(&attempt)
                    {
                        next.push(attempt);
                    }
                }
            }
            if next.len() > 64 {
                return Err(
                    at.error("ambiguous anonymous sum inference; supply explicit type arguments")
                );
            }
            candidates = next;
        }
        if candidates.len() != 1 {
            return Err(at.error(
                "ambiguous or incompatible anonymous sum inference; supply explicit type arguments",
            ));
        }
        *inferred = candidates.pop().unwrap();
        return Ok(());
    }
    let builtin_arguments = if let Ty::Array(element, count) | Ty::Slots(element, count) = actual {
        Some((
            if matches!(actual, Ty::Slots(..)) {
                SLOTS_TYPE
            } else {
                "array"
            }
            .into(),
            vec![
                Argument::Type((**element).clone()),
                Argument::Value(value_generics::Constant {
                    ty: Ty::I64,
                    value: *count as i128,
                }),
            ],
        ))
    } else {
        None
    };
    if let Some((name, arguments)) = builtin_arguments.or_else(|| aliases.data.arguments(actual))
        && pattern.name.as_ref() == Some(&name)
        && pattern.args.len() == arguments.len()
    {
        for (pattern, argument) in pattern.args.iter().zip(&arguments) {
            if pattern.projection() {
                continue;
            }
            match argument {
                Argument::Type(t) => {
                    infer_inner(pattern, t, template, inferred, aliases, at, mode.exact())?
                }
                Argument::Value(value) => {
                    if let Some(name) = pattern.name.as_ref().filter(|n| {
                        template.type_params.iter().any(|(p, b)| {
                            p == *n && b.as_ref().is_some_and(TypeRef::value_parameter)
                        })
                    }) {
                        if let Some(previous) = inferred.insert(name.clone(), argument.clone())
                            && previous != *argument
                        {
                            return Err(at.error(format!(
                                "conflicting values for `{name}`: {previous} and {argument}"
                            )));
                        }
                    } else {
                        let expected = value_generics::resolve_arguments(
                            &[(
                                "value".into(),
                                Some(value_generics::parameter_type(&value.ty, at)),
                            )],
                            std::slice::from_ref(pattern),
                            aliases,
                            at,
                        )?;
                        if expected[0] != *argument {
                            return Err(
                                at.error(format!("expected value {}, got {argument}", expected[0]))
                            );
                        }
                    }
                }
            }
        }
        return Ok(());
    }
    if pattern.name.as_deref() == Some("Box")
        && let Ty::BoxedProtocol(protocol) = actual
        && let [interface] = pattern.args.as_slice()
        && interface.name.as_ref() == Some(&protocol.name)
        && interface.args.len() == protocol.arguments.len()
    {
        for (pattern, argument) in interface.args.iter().zip(&protocol.arguments) {
            infer_inner(
                pattern,
                argument,
                template,
                inferred,
                aliases,
                at,
                mode.exact(),
            )?;
        }
        return Ok(());
    }
    let children: Option<Vec<&Ty>> = match (pattern.name.as_deref(), actual) {
        (Some("Closure" | "OnceClosure"), Ty::Closure(t))
            if t.once == (pattern.name.as_deref() == Some("OnceClosure")) =>
        {
            Some(
                t.signature
                    .inputs
                    .iter()
                    .chain(std::iter::once(
                        t.signature.output.as_ref().unwrap_or(&Ty::Unit),
                    ))
                    .collect(),
            )
        }
        (Some("Callable"), Ty::Callable(sig)) => Some(
            sig.inputs
                .iter()
                .chain(std::iter::once(sig.output.as_ref().unwrap_or(&Ty::Unit)))
                .collect(),
        ),
        (Some(name), Ty::BoxedCallable(sig, mode)) if name == mode.name() => Some(
            sig.inputs
                .iter()
                .chain(std::iter::once(sig.output.as_ref().unwrap_or(&Ty::Unit)))
                .collect(),
        ),
        (Some("list"), Ty::List(t))
        | (Some("clist"), Ty::Clist(t))
        | (Some("set"), Ty::Set(t))
        | (Some("range"), Ty::Range(t))
        | (Some("Iter"), Ty::Iter(t, _)) => Some(vec![t]),
        (Some("Generator"), Ty::Generator(t)) => Some(vec![&t.element]),
        (Some(crate::atomic::ATOMIC), Ty::Atomic(t))
        | (Some("Future"), Ty::Future(t))
        | (Some("Box"), Ty::Box(t))
        | (Some("Shared"), Ty::Shared(t)) => Some(vec![t]),
        (Some("Sender"), Ty::Channel(t, true)) | (Some("Receiver"), Ty::Channel(t, false)) => {
            Some(vec![t])
        }
        (Some("dict"), Ty::Dict(k, v)) => Some(vec![k, v]),
        (Some("&"), Ty::Ref(t, false)) | (Some("&mut"), Ty::Ref(t, true)) => Some(vec![t]),
        (Some(VIEW_TYPE), Ty::View(t, false)) | (Some(MUT_VIEW_TYPE), Ty::View(t, true)) => {
            Some(vec![t])
        }
        (Some("Option"), Ty::Enum(t)) if t.is_option() => {
            Some(vec![&t.local().variants[1].fields[0]])
        }
        (Some("SpawnError"), Ty::Enum(t)) if t.name.starts_with("SpawnError[") => {
            Some(vec![&t.local().variants[0].fields[0]])
        }
        (Some("SendError"), Ty::Enum(t)) if t.name.starts_with("SendError[") => {
            Some(vec![&t.local().variants[0].fields[0]])
        }
        (Some("DictInitError"), Ty::Enum(t)) if t.name.starts_with("DictInitError[") => {
            Some(vec![&t.local().variants[0].fields[0]])
        }
        (Some("AppendError"), Ty::Enum(t)) if t.name.starts_with("AppendError[") => {
            Some(vec![&t.local().variants[0].fields[0]])
        }
        (Some("IndexError"), Ty::Enum(t)) if t.name.starts_with("IndexError[") => {
            Some(vec![&t.local().variants[0].fields[0]])
        }
        (Some("SendTimeoutError"), Ty::Enum(t)) if t.name.starts_with("SendTimeoutError[") => {
            Some(vec![&t.local().variants[0].fields[0]])
        }
        (Some("Selected"), Ty::Enum(t)) if t.name.starts_with("Selected[") => Some(vec![
            &t.local().variants[0].fields[0],
            &t.local().variants[1].fields[0],
        ]),
        (Some("SubmitError"), Ty::Enum(t)) if t.name.starts_with("SubmitError[") => {
            Some(vec![&t.local().variants[0].fields[0]])
        }
        (Some("ParallelError"), Ty::Enum(t)) if t.name.starts_with("ParallelError[") => {
            Some(vec![&t.local().variants[2].fields[0]])
        }
        (Some("Result"), Ty::Enum(t)) if t.propagatable() && !t.is_option() => Some(vec![
            &t.local().variants[0].fields[0],
            &t.local().variants[1].fields[0],
        ]),
        (Some("tuple"), Ty::Enum(t)) if t.tuple() => {
            Some(t.local().variants[0].fields.iter().collect())
        }
        _ => None,
    };
    let Some(children) = children.filter(|c| c.len() == pattern.args.len()) else {
        if let Inference::ProtocolReturn {
            protocol,
            requirement,
            actual,
        } = mode
        {
            return Err(at.error(format!(
                "`{}` returns `{actual}`, but `{protocol}` requires `{}`",
                requirement.name,
                requirement.output.spelling()
            )));
        }
        return Err(at.error(format!("argument type {actual} does not match parameter type in `{}`; supply matching arguments", template.name)));
    };
    for (index, (child, concrete)) in pattern.args.iter().zip(children).enumerate() {
        let child_mode = if index == 1 && pattern.name.as_deref() == Some("Result") {
            mode
        } else {
            mode.exact()
        };
        infer_inner(child, concrete, template, inferred, aliases, at, child_mode)?;
    }
    Ok(())
}

/// Match the parts of a requirement that can determine associated members.
/// Other positions are checked exactly during ordinary conformance.
pub(super) fn infer_associated(
    protocol: &protocols::Protocol,
    requirement: &Function,
    found: &Signature,
    evidence: &mut HashMap<String, Argument>,
    aliases: &TypeAliases,
    at: &Token,
) -> Result<()> {
    let mut pattern = requirement.clone();
    pattern.name = format!("{}.{}", protocol.name, requirement.name);
    pattern.type_params = protocol
        .associated
        .iter()
        .map(|m| (m.name.clone(), None))
        .collect();
    if pattern.inputs.len() != found.0.len() {
        return Err(at.error(format!(
            "signature of `{}` does not match {}",
            requirement.name, protocol.name
        )));
    }
    fn keep_evidence(ty: &mut TypeRef, params: &[(String, Option<TypeRef>)]) -> bool {
        let mut observable = false;
        if !protocols::nonpositional(ty) {
            observable = params
                .iter()
                .any(|(name, _)| ty.name.as_ref() == Some(name));
            // Visit every child, including siblings that supply no evidence.
            for arg in &mut ty.args {
                observable |= keep_evidence(arg, params);
            }
        }
        if !observable {
            *ty = protocols::unknown_associated(&ty.at);
        }
        observable
    }
    let mut infer_position = |ty: &TypeRef, actual: &Ty, mode| {
        let mut ty = ty.clone();
        if keep_evidence(&mut ty, &pattern.type_params) {
            infer_inner(&ty, actual, &pattern, evidence, aliases, at, mode).map_err(|error| {
                let error = Diagnostic::from_boxed(error);
                at.error(format!(
                    "cannot determine associated types for `{}`: {}",
                    pattern.name, error.message
                ))
            })?;
        }
        Ok(())
    };
    for ((_, ty), actual) in requirement.inputs.iter().zip(&found.0) {
        infer_position(ty, actual, Inference::Exact)?;
    }
    let actual = found.1.as_ref().unwrap_or(&Ty::Unit);
    infer_position(
        &requirement.output,
        actual,
        Inference::ProtocolReturn {
            protocol: &protocol.name,
            requirement,
            actual,
        },
    )
}

/// A callable argument carries concrete signature evidence. Follow that evidence
/// to a fixed point; bounds never invent a type or search for an implementation.
fn infer_callable_bounds(
    template: &Function,
    inferred: &mut HashMap<String, Argument>,
    aliases: &TypeAliases,
    at: &Token,
) -> Result<()> {
    loop {
        let before = inferred.len();
        for (name, bound) in &template.type_params {
            let Some(bound) = bound
                .as_ref()
                .filter(|b| callable_bound(b) && mentions_parameter(b, template))
            else {
                continue;
            };
            let Some(ty) = inferred.get(name).and_then(Argument::as_type) else {
                continue;
            };
            let Some(signature) = callables::signature(ty).cloned() else {
                continue;
            };
            infer(
                &callable_pattern(bound),
                &Ty::Callable(Arc::new(signature)),
                template,
                inferred,
                aliases,
                at,
            )?;
        }
        if before == inferred.len() {
            return Ok(());
        }
    }
}

impl Lower<'_> {
    pub(super) fn function_value_arguments(
        &self,
        template: &Function,
        signature: &crate::op::CallableSig,
        at: &Token,
    ) -> Result<Vec<Argument>> {
        if template.inputs.len() != signature.inputs.len() {
            return Err(at.error("generic function arity does not match the expected Callable"));
        }
        let mut inferred = HashMap::default();
        for ((_, pattern), actual) in template.inputs.iter().zip(&signature.inputs) {
            infer(pattern, actual, template, &mut inferred, self.aliases, at)?;
        }
        if template.name != pipelines::MATH_SUM {
            infer(
                &template.output,
                signature.output.as_ref().unwrap_or(&Ty::Unit),
                template,
                &mut inferred,
                self.aliases,
                at,
            )?;
        }

        self.generics
            .infer_bounds(template, &mut inferred, self.aliases, self.access, at)?;
        template.type_params.iter().map(|(param, _)| {
            inferred.remove(param).ok_or_else(|| at.error(format!("cannot infer type parameter `{param}` for `{}` from the expected Callable; supply explicit type arguments", template.name)))
        }).collect()
    }

    pub(super) fn function_value_matches(
        &self,
        template: &Function,
        signature: &crate::op::CallableSig,
        at: &Token,
    ) -> bool {
        let Ok(actual) = self.function_value_arguments(template, signature, at) else {
            return false;
        };
        self.probe_signature(template, &actual, at).as_ref() == Some(signature)
    }

    /// Resolve a candidate with the same bounds and associated-type substitutions
    /// used by specialization, without creating an instance or evaluating arguments.
    fn probe_signature(
        &self,
        template: &Function,
        actual: &[Argument],
        at: &Token,
    ) -> Option<crate::op::CallableSig> {
        let mut replacements = template
            .type_params
            .iter()
            .map(|(n, _)| n.clone())
            .zip(actual.iter().map(|ty| ty.reference(at)))
            .collect();
        self.generics
            .check_instance_bounds(
                template,
                actual,
                &mut replacements,
                self.aliases,
                self.access,
                at,
            )
            .ok()?;
        let resolve = |pattern: &TypeRef| {
            let mut ty = pattern.clone();
            substitute(&mut ty, &replacements).ok()?;
            ty.resolve(self.aliases).ok()
        };
        let inputs = template
            .inputs
            .iter()
            .map(|(_, ty)| Some(resolve(ty)?.unwrap_or(Ty::Unit)))
            .collect::<Option<_>>()?;
        Some(crate::op::CallableSig::new(
            inputs,
            if template.name == pipelines::MATH_SUM {
                Some(pipelines::sum_output(actual.first()?.as_type()?, self.aliases, at).ok()?)
            } else {
                resolve(&template.output)?
            },
        ))
    }

    pub(super) fn infer_function_value(
        &mut self,
        name: &str,
        signature: &crate::op::CallableSig,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let template = self.generics.templates[name].clone();
        self.sync_data()?;
        let actual = self.function_value_arguments(&template, signature, at)?;
        let symbol = self.specialize(name, actual, at)?;
        if template.inputs.iter().any(|(_, t)| contains_projection(t))
            || contains_projection(&template.output)
        {
            let concrete = &self.sigs[&symbol];
            if !concrete
                .inputs
                .iter()
                .map(|(_, ty)| ty)
                .eq(signature.inputs.iter())
                || concrete.outputs.first() != signature.output.as_ref()
            {
                return Err(at.error(format!(
                    "specialized function `{name}` does not match the expected Callable after resolving associated types"
                )));
            }
        }
        self.function_value(&symbol, at, ops)
    }

    pub(super) fn specialize(
        &mut self,
        name: &str,
        actual: Vec<Argument>,
        at: &Token,
    ) -> Result<String> {
        if self.aliases.data.is_class(name) {
            modules::check_member(self.access, name, "__new__", at)?;
        }
        self.sync_data()?;
        // As in the ordinary stable sort, a fallible key contributes its
        // error to the result. Named/default forwarding wrappers must expose
        // the same specialized result as the std method they forward to.
        const SORT: &str = "__plenty_class_std.alloc.Allocator.sort_stable_by_key";
        const CACHED: &str = "__plenty_class_std.alloc.Allocator.sort_by_cached_key";
        let is_sort = |method: &str| {
            let method = method.trim_end_matches("$selected");
            matches!(method, SORT | CACHED)
        };
        let sort_output = (is_sort(name) || self.generics.wrapped(name).is_some_and(is_sort))
            .then(|| {
                let [_, Argument::Type(key)] = actual.as_slice() else {
                    return None;
                };
                let sig = callables::signature(key)?;
                let Some(Ty::Enum(sum)) = &sig.output else {
                    return None;
                };
                if !sum.is_result() {
                    return None;
                }
                crate::collection::key_sort_output(true, Some(&sum.get().variants[1].fields[0]))
            })
            .flatten();
        let output = if name == pipelines::MATH_SUM {
            Some(pipelines::sum_output(
                actual[0].as_type().expect("item type"),
                self.aliases,
                at,
            )?)
        } else {
            sort_output
        };
        let (symbol, function) =
            self.generics
                .instantiate(name, actual, at, self.aliases, self.access, self.symbol)?;
        if let Some(mut new) = function {
            if let Some(output) = output {
                new.function.output = type_ref(&output, at);
            }
            let symbol_id = self.sigs.intern(&new.function.name);
            self.generics
                .specialization_depths
                .insert(symbol_id, new.depth);
            let instance = Arc::clone(&new.display);
            let parameters = Arc::clone(&new.parameters);
            let required = Arc::new(match self.generics.required.get(&self.symbol) {
                Some(outer) => Instantiation {
                    instance,
                    parameters,
                    ..(**outer).clone()
                },
                None => Instantiation {
                    at: at.position(),
                    requested: instance.clone(),
                    instance,
                    parameters,
                    unused_method: None,
                },
            });
            self.generics.required.insert(symbol_id, required.clone());
            // The signature can name data instances that only this instance uses.
            let outer = self
                .aliases
                .data
                .attribute_within(|| data::Requiring::Instance(required.clone()));
            // Substitution changes only types, so the template body says
            // whether the instance yields and what reference it returns.
            let registered = register_with_body(
                symbol_id,
                &new.function,
                new.template_body(),
                None,
                self.aliases,
                self.sigs,
                self.generics.wrapper_positions(&new.function.name),
            );
            self.aliases.data.attribute(outer);
            registered.map_err(|error| -> Box<dyn Error> {
                let error = Diagnostic::from_boxed(error);
                if error.attributed {
                    error
                } else {
                    Box::new(required.report(error.position.as_ref(), &error.message))
                }
            })?;
            if self.sigs[&symbol]
                .inputs
                .iter()
                .any(|(_, t)| t.unresolved_generator())
            {
                // Each frame specialization copies this declaration, which
                // therefore needs its body now, and it is never queued.
                let f = Arc::new(new.complete()?);
                self.generics.record(&f, self.sigs);
            } else {
                self.generics.defer_instance(new, self.sigs);
            }
        }
        Ok(symbol)
    }

    pub(super) fn generic_call(
        &mut self,
        name: &str,
        types: Option<&[TypeRef]>,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        self.generic_call_inner(name, types, args, at, false, None, ops)
    }

    /// When bound inference fails after the expected result filled `filled`,
    /// the disagreement between the bounds and the expected result, named
    /// as one; `None` when the arguments and bounds conflict on their own.
    #[cold]
    fn result_bound_conflict(
        &self,
        name: &str,
        template: &Function,
        hint: &HashMap<String, Argument>,
        filled: Vec<String>,
        mut from_arguments: HashMap<String, Argument>,
        at: &Token,
    ) -> Option<Box<dyn Error>> {
        if filled.is_empty() {
            return None;
        }
        self.generics
            .infer_bounds(template, &mut from_arguments, self.aliases, self.access, at)
            .ok()?;
        filled.iter().find_map(|param| {
            let actual = from_arguments.get(param)?;
            let expected = &hint[param];
            (actual != expected).then(|| result_disagreement(name, param, actual, expected, at))
        })
    }
    /// A call of generic function `name` whose context expects a result of
    /// type `expected`, which supplies the type arguments that its output
    /// determines (issue #873).
    pub(super) fn generic_call_expected(
        &mut self,
        name: &str,
        args: &[Expr],
        expected: Expectation,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        self.sync_data()?;
        self.generic_call_inner(name, None, args, at, false, Some(expected), ops)
    }

    /// The instance of generic class constructor `name` that `expected` names,
    /// as if the call spelled its type arguments (issue #797). `expected` is
    /// the class instance, or a `Result` of one for a fallible constructor or
    /// a `?` operand. Anything else, including an anonymous sum, names no
    /// instance, and the call infers its type arguments from its arguments.
    pub(super) fn expected_constructor_instance(
        &mut self,
        name: &str,
        expected: &Ty,
        at: &Token,
    ) -> Result<Option<String>> {
        if self.names.contains_key(name) || !self.aliases.data.is_class(name) {
            return Ok(None);
        }
        let Some(template) = self.generics.templates.get(name).cloned() else {
            return Ok(None);
        };
        let instance = match expected {
            Ty::Enum(t) if t.is_result() => &t.get().variants[0].fields[0],
            other => other,
        };
        if self
            .aliases
            .data
            .arguments(instance)
            .is_none_or(|(owner, _)| owner != name)
        {
            return Ok(None);
        }
        let pattern = match (&template.output.name, template.output.args.as_slice()) {
            (Some(result), [success, _]) if result == "Result" => success,
            _ => &template.output,
        };
        let mut inferred = HashMap::default();
        if infer(
            pattern,
            instance,
            &template,
            &mut inferred,
            self.aliases,
            at,
        )
        .is_err()
        {
            return Ok(None);
        }
        let Some(actual) = template
            .type_params
            .iter()
            .map(|(param, _)| inferred.remove(param))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        self.specialize(name, actual, at).map(Some)
    }

    pub(super) fn generic_method_call(
        &mut self,
        name: &str,
        types: Option<&[TypeRef]>,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let expected = self.method_expectation(name);
        let expected = expected.as_ref().map(|(ty, open_error)| Expectation {
            ty,
            open_error: *open_error,
        });
        self.generic_call_inner(name, types, args, at, true, expected, ops)
    }

    #[allow(clippy::too_many_arguments)]
    fn generic_call_inner(
        &mut self,
        name: &str,
        types: Option<&[TypeRef]>,
        args: &[Expr],
        at: &Token,
        method: bool,
        expected: Option<Expectation>,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if self.names.contains_key(name) {
            return Err(at.error(format!("binding `{name}` is not callable")));
        }
        if name == pipelines::MATH_SUM {
            return self.math_sum(types, args, at, ops).map(Some);
        }
        let extremum = intervals::Extremum::resolve(name, self.generics);
        if let Some(types) = types {
            let template = self
                .generics
                .templates
                .get(name)
                .ok_or_else(|| at.error(format!("`{name}` is not a generic function")))?;
            let actual =
                value_generics::resolve_arguments(&template.type_params, types, self.aliases, at)?;
            let symbol = self.specialize(name, actual, at)?;
            return self.call_named_with_receiver(&symbol, args, at, method, extremum, ops);
        }
        if let Some((callee, arguments)) = self.prepare_named_call(name, args, at, method)? {
            return self.generic_call_inner(&callee, None, &arguments, at, method, expected, ops);
        }
        let template = self.generics.templates[name].clone();
        if args.len() != template.inputs.len() {
            return Err(calls::arity_error(name, &template.inputs, args, at, false));
        }
        let race = self.generics.wrapped(name).unwrap_or(name) == "std.sync.race_ok"
            && self
                .generics
                .templates
                .get("std.sync.race_ok")
                .and_then(|template| template.at.source())
                .is_some_and(|source| self.generics.standard_sources.contains(&source));
        let mut inferred = HashMap::default();
        let mut hint = expected
            .as_ref()
            .map(|e| result_evidence(&template, e.ty, e.open_error, self.aliases, at))
            .unwrap_or_default();
        // A lent pipeline's item type is known from its binding without
        // lowering, so it gives context to the other arguments wherever they
        // appear. It wins over the expected result here, so a mismatch is
        // reported as one between the two rather than at a literal. `hint` stays the expected
        // result's own evidence for `combine_result_evidence`'s diagnostics.
        let mut context = hint.clone();
        for (arg, (_, pattern)) in args.iter().zip(&template.inputs) {
            let Some(lent) = lent_pattern(pattern)
                .then(|| self.lendable_type(arg))
                .flatten()
                .and_then(|lent| declared_lent(&lent))
            else {
                continue;
            };
            let mut evidence = HashMap::default();
            if infer(
                pattern,
                &lent,
                &template,
                &mut evidence,
                self.aliases,
                &arg.at,
            )
            .is_ok()
            {
                for (param, value) in evidence {
                    context.insert(param, value);
                }
            }
        }
        let mut loans = Vec::new();
        let mut arguments = Vec::new();
        let mut argument_ends = Vec::new();
        let start = ops.len();
        // Lower once, left to right, using ordinary ownership and borrow rules.
        // A generic position whose type the expected result determines takes
        // that type as its context; other generic positions get none, so their
        // literals use their defaults.
        let mut reservation = None;
        // A lent pipeline's state follows the declared arguments, and the
        // lender's own loans stay live across the call (issue #874).
        let mut hidden = (Vec::new(), Vec::new());
        let mut lent_loans = Vec::new();
        let mut frames = Vec::new();
        let mut lent = false;
        let mut first_bound = None;
        for (index, (arg, (_, pattern))) in args.iter().zip(&template.inputs).enumerate() {
            if extremum.is_some() {
                self.interval = None;
            }
            if let Some(declared) = lent_pattern(pattern)
                .then(|| self.lendable_type(arg))
                .flatten()
                .and_then(|lent| declared_lent(&lent))
            {
                let (ty, loan) =
                    self.lend_argument(arg, &declared, &mut hidden, &mut lent_loans, ops)?;
                lent = true;
                loans.push(loan);
                infer(
                    pattern,
                    &ty,
                    &template,
                    &mut inferred,
                    self.aliases,
                    &arg.at,
                )?;
                arguments.push(ty);
                argument_ends.push(ops.len());
                continue;
            }
            let callback_pattern = if matches!(pattern.name.as_deref(), Some("&" | "&mut")) {
                &pattern.args[0]
            } else {
                pattern
            };
            let callback_bound = template.type_params.iter().find_map(|(name, bound)| {
                (callback_pattern.name.as_ref() == Some(name))
                    .then_some(bound.as_ref())
                    .flatten()
                    .filter(|bound| callable_bound(bound) && !mentions_parameter(bound, &template))
            });
            let callable_expression = match &ungroup(arg).kind {
                Expression::Unary(op, base) if matches!(op.as_str(), "&" | "&mut") => ungroup(base),
                _ => ungroup(arg),
            };
            let needs_context = match &callable_expression.kind {
                Expression::Name(name) => {
                    !self.names.contains_key(name)
                        && (self.generics.templates.contains_key(name)
                            || enums::prelude_variant(name)
                            || self.aliases.data.contains(name))
                }
                Expression::Member(base, _, _) => matches!(&ungroup(base).kind,
                    Expression::Name(owner) if !self.names.contains_key(owner) && self.aliases.data.is_enum(owner)),
                _ => false,
            };
            let ty = if race && matches!(template.inputs[index].0.as_str(), "first" | "second") {
                self.race_job(arg, ops)?
            } else if let Some(bound) = callback_bound.filter(|_| needs_context) {
                let expected = callable_pattern(bound).resolve(self.aliases)?;
                if matches!(pattern.name.as_deref(), Some("&" | "&mut")) {
                    let (ty, loan) = self.call_borrow(
                        arg,
                        pattern.name.as_deref() == Some("&mut"),
                        expected,
                        ops,
                    )?;
                    loans.push(loan);
                    ty
                } else {
                    self.expr_expected(arg, expected, ops)?
                        .ok_or_else(|| arg.at.error("expected a callable value"))?
                }
            } else if !mentions_parameter(pattern, &template)
                && !pattern
                    .resolve(self.aliases)?
                    .as_ref()
                    .is_some_and(Ty::unresolved_generator)
            {
                let expected = pattern.resolve(self.aliases)?.unwrap_or(Ty::Unit);
                loans.extend(self.call_arguments(
                    std::slice::from_ref(arg),
                    &[(String::new(), expected.clone())],
                    ops,
                )?);
                expected
            } else if matches!(pattern.name.as_deref(), Some(VIEW_TYPE | MUT_VIEW_TYPE)) {
                let mutable = pattern.name.as_deref() == Some(MUT_VIEW_TYPE);
                let (ty, loan) = self.view_argument(arg, mutable, false, ops)?;
                if ty == text_view() {
                    return Err(arg.at.error(
                        "a `&[T]` parameter takes a list or buffer view; `&s[a:b]` is a `&strview`, which a `&strview` parameter takes",
                    ));
                }
                loans.push(loan);
                ty
            } else if matches!(pattern.name.as_deref(), Some("&" | "&mut")) {
                if self.is_view(arg) {
                    // A view is not a `&T`, and without this check `&xs[:]`
                    // reads as a borrow of the copying slice `xs[:]`.
                    return Err(arg.at.error(
                        "a slice view is passed to a `&[T]` or `&strview` parameter, not to a `&T` type parameter; pass a reference to the whole value, such as `&buffer`",
                    ));
                }
                let mutable = pattern.name.as_deref() == Some("&mut");
                let base = match &ungroup(arg).kind {
                    Expression::Unary(op, base) if op == if mutable { "&mut" } else { "&" } => {
                        &**base
                    }
                    _ => arg,
                };
                let shaped = if mutable && std::ptr::eq(base, arg) {
                    None
                } else {
                    self.array_argument_literal(base, &pattern.args[0], &template, &context, ops)?
                };
                let (ty, loan) = if let Some(ty) = shaped {
                    let slot = self.slot(ty.clone(), &arg.at)?;
                    ops.push(Op::StoreLocal(slot));
                    self.expression_temps.push(slot);
                    let loan = self.new_loan(slot, mutable, None, ops);
                    ops.push(Op::BorrowLocal(slot, mutable));
                    (Ty::Ref(Ty::arc(ty), mutable), loan)
                } else {
                    self.call_borrow(arg, mutable, None, ops)?
                };
                loans.push(loan);
                ty
            } else {
                let ty = if let Some(context) =
                    hinted_parameter(pattern, &template, &context, self.aliases)?
                {
                    let ty = self.expr_expected(arg, Some(context), ops)?;
                    self.stored(ty, ops)
                } else if let Some(ty) =
                    self.array_argument_literal(arg, pattern, &template, &context, ops)?
                {
                    ty
                } else {
                    self.value(arg, ops)?
                };
                if ty.carried_reference().is_some() {
                    loans.push(self.carried_argument(arg, &ty, ops)?);
                } else if references::item_lender(&ty) {
                    // Possibly the origin of a returned reference (issue #921).
                    loans.extend(self.item_lender_argument(arg, &ty, ops)?);
                } else if ty.lends_frame() {
                    frames.extend(self.frame_argument(arg, ops));
                }
                ty
            };
            if let Some(kind) = extremum
                && let Some(bound) = self.operand_interval(arg, &ty)
            {
                if let Some(first) = first_bound {
                    kind.record(self, at, &ty, first, bound);
                } else {
                    first_bound = Some(bound);
                }
            }
            if matches!(ty, Ty::KeyView(_)) {
                return Err(arg.at.error(format!(
                    "{ty} is local-only; dictionary views cannot be passed to this call"
                )));
            }
            infer(
                pattern,
                &ty,
                &template,
                &mut inferred,
                self.aliases,
                &arg.at,
            )?;
            arguments.push(ty);
            argument_ends.push(ops.len());
            if method && index == 0 && matches!(arguments[0], Ty::Ref(_, true)) {
                reservation = Some(loans[0]);
                self.reserve_receiver(loans[0], ops);
            }
        }
        self.sync_data()?;
        let from_arguments = inferred.clone();
        // A bare result parameter can retain the wrapper determined by the
        // arguments. Its consumer decides whether this result may project.
        if let Some(param) = &template.output.name
            && let Some(Argument::Type(actual)) = inferred.get(param)
            && let Some(Argument::Type(target)) = hint.get(param)
            && self.aliases.coerced_field(actual, target).is_some()
        {
            hint.remove(param);
        }
        let filled = combine_result_evidence(name, &hint, &mut inferred, at)?;
        if let Err(error) =
            self.generics
                .infer_bounds(&template, &mut inferred, self.aliases, self.access, at)
        {
            return Err(self
                .result_bound_conflict(name, &template, &hint, filled, from_arguments, at)
                .unwrap_or(error));
        }
        let actual = template.type_params.iter().map(|(param, _)| {
            inferred.remove(param).ok_or_else(|| at.error(format!("cannot infer type parameter `{param}` for `{name}` from its arguments; supply explicit type arguments")))
        }).collect::<Result<_>>()?;
        let symbol = self.specialize(name, actual, at)?;
        let callee = self.specialize_frames(&symbol, arguments.clone(), at)?;
        let sig = self.sigs[&callee].clone();
        for (index, ((source, (_, target)), end)) in arguments
            .iter()
            .zip(&sig.inputs)
            .zip(argument_ends)
            .enumerate()
            .rev()
        {
            if contains_projection(&template.inputs[index].1) {
                check_expected(target, source, true, &args[index].at, self.aliases)?;
            }
            if source != target && crate::sum::accepts(target, source) {
                ops.insert(
                    end,
                    Op::Enum(crate::sum::EnumOp::Widen(
                        Box::new(source.clone()),
                        Box::new(target.clone()),
                    )),
                );
            }
        }
        if let Some(loan) = reservation {
            self.mark(at, ops);
            loans[0] = self.activate_receiver(loan, ops);
        }
        let (pushes, state) = hidden;
        ops.extend(pushes);
        loans.extend(state);
        if lent {
            // As for a frame call: the call is the lend's next use (issue #916).
            // Every frame call passes a lent pipeline or generator, but most
            // generic calls lend nothing, and an unconditional marker would
            // move their later unmarked operations to the call.
            self.mark(at, ops);
        }
        self.record_direct_call(&callee, at, &loans, ops);
        self.passes(start, &sig.inputs, sig.outputs.first(), ops);
        self.push_call(Op::Call(callee.clone()), &sig.inputs, &loans, at, ops)?;
        // A generic generator can keep the borrowed inputs of a generator
        // parameter, just as a concrete generator consumer can.
        let arguments_end = loans.len();
        loans.extend(frames);
        self.call_reference_result(&callee, &sig, &loans, at, ops)?;
        lent_loans.extend(loans.drain(arguments_end..));
        Self::end_reads(loans, ops);
        ops.extend(lent_loans.into_iter().map(Op::UseLoan));
        Ok(sig.outputs.first().cloned())
    }
}

/// Whether a template parameter is a `&mut Iter[T]` that a pipeline binding
/// is lent to.
fn lent_pattern(pattern: &TypeRef) -> bool {
    pattern.name.as_deref() == Some("&mut")
        && pattern.args.first().and_then(|t| t.name.as_deref()) == Some("Iter")
}

/// The declared `&mut Iter[T]` parameter type that lending `lent` checks
/// against: its item type, without a plan identity.
fn declared_lent(lent: &Ty) -> Option<Ty> {
    let Ty::Ref(inner, true) = lent else {
        return None;
    };
    let Ty::Iter(item, _) = &**inner else {
        return None;
    };
    Some(Ty::Ref(Ty::arc(Ty::Iter(item.clone(), usize::MAX)), true))
}

/// `name[types]`, as diagnostics name an instance.
fn instance_name(name: &str, types: &[impl std::fmt::Display]) -> String {
    let mut out = String::with_capacity(name.len() + 2 + 8 * types.len());
    out.push_str(name);
    out.push('[');
    for (i, ty) in types.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write!(out, "{ty}").unwrap();
    }
    out.push(']');
    out
}

pub(super) fn substitute(t: &mut TypeRef, replacements: &Substitution) -> Result<()> {
    if t.concrete.is_some() {
        return Ok(());
    }
    if let Some(replacement) = replacements.lookup_type(t) {
        if !t.args.is_empty() {
            return Err(t.at.error("a type parameter cannot take type arguments"));
        }
        let value_parameter = t.value_parameter();
        let associated_binding = t.associated_binding().map(str::to_owned);
        let associated_type = t.associated_type();
        *t = replacement.clone();
        let metadata = t.metadata.get_or_insert_with(Default::default);
        metadata.parameter = true;
        metadata.value_parameter = value_parameter;
        metadata.associated_binding = associated_binding;
        metadata.associated_type |= associated_type;
    } else {
        for arg in &mut t.args {
            substitute(arg, replacements)?;
        }
    }
    Ok(())
}

impl Engine {
    /// Code lifted out of `parent`, or copied from it, is checked on behalf of
    /// the same use.
    pub(super) fn inherit_requirement(
        &mut self,
        table: &mut functions::Functions,
        parent: &str,
        child: &str,
    ) {
        if self.protocol_instances.contains(parent) {
            self.protocol_instances.insert(child.into());
        }
        if let Some(bounds) = self.sum_bounds.get(parent).cloned() {
            self.sum_bounds.insert(child.into(), bounds);
        }
        let Some(parent) = table.symbol(parent) else {
            return;
        };
        let depth = self.specialization_depths.get(&parent).copied();
        let required = self.required.get(&parent).cloned();
        if depth.is_none() && required.is_none() {
            return;
        }
        let child = table.intern(child);
        if let Some(depth) = depth {
            self.specialization_depths.insert(child, depth);
        }
        if let Some(required) = required {
            self.required.insert(child, required);
        }
    }

    /// The use that first required `symbol`, if it is generic code.
    pub(super) fn requirement(&self, symbol: functions::Symbol) -> Option<&Arc<Instantiation>> {
        self.required.get(&symbol)
    }

    /// `requirement` by name, for the few callers without a symbol.
    pub(super) fn requirement_of(
        &self,
        table: &functions::Functions,
        name: &str,
    ) -> Option<&Arc<Instantiation>> {
        if self.required.is_empty() {
            return None;
        }
        self.requirement(table.symbol(name)?)
    }

    /// Scans every instance, so it is for diagnostics only: lowering takes a
    /// new instance's name from `instantiate`. A method is `Class.method`,
    /// without its internal symbol prefix.
    pub(super) fn diagnostic_name(&self, symbol: &str) -> String {
        if let Some(callee) = self.wrapped(symbol) {
            return self.diagnostic_name(callee);
        }
        self.cache
            .iter()
            .find_map(|((id, types), instance)| {
                (instance == symbol).then(|| {
                    let template = &self.instantiated[*id as usize].0;
                    instance_name(
                        crate::record::method_display(self.wrapped(template).unwrap_or(template)),
                        types,
                    )
                })
            })
            .or_else(|| self.frame_name(symbol))
            .unwrap_or_else(|| crate::record::method_display(symbol).into())
    }

    /// The callee a named-argument wrapper forwards to. The source never
    /// names a wrapper, so diagnostics name its callee (issue #916).
    pub(super) fn wrapped(&self, symbol: &str) -> Option<&str> {
        if !symbol.starts_with("__plenty_call_wrapper_") {
            return None;
        }
        self.wrapper_sources
            .get(symbol)
            .map(|source| source.callee.as_str())
    }

    pub(super) fn inherit_wrapper(&mut self, name: &str, symbol: &str) {
        if let Some(source) = self.wrapper_sources.get(name) {
            self.wrapper_sources
                .insert(symbol.to_owned(), Arc::clone(source));
        }
    }

    /// Source parameter order for a wrapper, including its concrete generic
    /// and frame specializations. Runtime arguments remain in written order;
    /// appended hidden lent-state parameters follow all source parameters.
    pub(super) fn wrapper_positions(&self, symbol: &str) -> Option<&[usize]> {
        self.wrapper_sources
            .get(symbol)
            .map(|source| source.positions.as_slice())
    }

    /// Returned borrows use the first declared lending parameter, even when
    /// a named call's wrapper accepts arguments in a different written order.
    pub(super) fn return_origin_parameter(
        &self,
        symbol: &str,
        inputs: &[(String, Ty)],
    ) -> Option<usize> {
        let positions = self.wrapper_positions(symbol);
        inputs
            .iter()
            .enumerate()
            .filter(|(_, (_, ty))| references::returns_through(ty))
            .min_by_key(|(index, _)| {
                positions
                    .and_then(|positions| positions.get(*index))
                    .copied()
                    .unwrap_or(*index)
            })
            .map(|(index, _)| index)
    }

    /// Whether `symbol` is a named-argument wrapper or a specialization of
    /// one, whose body is synthesized at its first call site.
    pub(super) fn is_wrapper(&self, symbol: &str) -> bool {
        self.wrapper_sources.contains_key(symbol)
    }

    /// A frame specializes its consumer for the argument types at one call,
    /// which the source never wrote as type arguments, so it is named by its
    /// consumer: the source function or its generic instance (issue #885).
    #[inline(never)]
    fn frame_name(&self, symbol: &str) -> Option<String> {
        self.frames.iter().find_map(|((name, _), instance)| {
            (instance == symbol).then(|| self.diagnostic_name(name))
        })
    }

    fn infer_bounds(
        &self,
        template: &Function,
        inferred: &mut HashMap<String, Argument>,
        aliases: &TypeAliases,
        access: &modules::AccessMap,
        at: &Token,
    ) -> Result<()> {
        loop {
            let before = inferred.len();
            infer_callable_bounds(template, inferred, aliases, at)?;
            for (parameter, bound) in &template.type_params {
                let Some(bound) = bound.as_ref().filter(|b| {
                    protocols::positional_arguments(b).any(|arg| mentions_parameter(arg, template))
                }) else {
                    continue;
                };
                let Some(protocol) = bound.name.as_ref().and_then(|n| self.protocols.get(n)) else {
                    continue;
                };
                let Some(actual) = inferred.get(parameter).and_then(Argument::as_type).cloned()
                else {
                    continue;
                };
                if let Ty::BoxedProtocol(boxed) = &actual {
                    if boxed.name == protocol.name
                        && boxed.arguments.len() == protocol.type_params.len()
                    {
                        for (pattern, value) in
                            protocols::positional_arguments(bound).zip(&boxed.arguments)
                        {
                            infer(pattern, value, template, inferred, aliases, at)?;
                        }
                    }
                    continue;
                }
                let Some(owner) = classes::method_owner(&actual) else {
                    continue;
                };
                let mut substitutions: Substitution = protocol
                    .type_params
                    .iter()
                    .map(|(n, _)| n.clone())
                    .zip(protocols::positional_arguments(bound).cloned())
                    .collect();
                substitutions.insert(protocol.name.clone(), type_ref(&actual, at));
                for member in &protocol.associated {
                    substitutions.insert(
                        member.name.clone(),
                        protocols::unknown_associated(&member.at),
                    );
                }
                for requirement in &protocol.methods {
                    let member = if protocols::overloaded(&self.methods, owner, &requirement.name) {
                        let known: Substitution = inferred
                            .iter()
                            .map(|(n, arg)| (n.clone(), arg.reference(at)))
                            .collect();
                        let mut application = bound.clone();
                        substitute(&mut application, &known)?;
                        let mut scope =
                            protocols::operand_scope(protocol, &actual, &application, aliases);
                        if !protocol.associated.is_empty() {
                            // Projection can itself depend on an ordinary type argument.
                            // Let other requirements supply it and revisit on the next pass.
                            let Ok(members) = protocols::project(
                                protocol,
                                &actual,
                                &self.methods,
                                &self.templates,
                                aliases,
                                access,
                                &application,
                                at,
                            ) else {
                                continue;
                            };
                            for (member, ty) in protocol.associated.iter().zip(members) {
                                scope.insert(member.name.clone(), Some(ty));
                            }
                        }
                        let Some(operand) = requirement
                            .inputs
                            .get(1)
                            .and_then(|(_, ty)| ty.resolve(&scope).ok().flatten())
                        else {
                            continue;
                        };
                        protocols::implementation(
                            &self.methods,
                            owner,
                            &requirement.name,
                            || Some(operand),
                            at,
                        )?
                    } else {
                        requirement.name.as_str().into()
                    };
                    modules::check_member_at(access, owner, &member, &bound.at, at)?;
                    let (inputs, output) = self
                        .methods
                        .get(&crate::record::method(owner, &member))
                        .ok_or_else(|| {
                            at.error(format!(
                                "{actual} does not satisfy {}: missing method `{}`",
                                protocol.name, requirement.name
                            ))
                        })?;
                    if inputs.len() != requirement.inputs.len() {
                        return Err(at.error(format!(
                            "signature of `{}` does not match {}",
                            requirement.name, protocol.name
                        )));
                    }
                    for (pattern, found) in requirement
                        .inputs
                        .iter()
                        .map(|(_, t)| t)
                        .chain(std::iter::once(&requirement.output))
                        .zip(
                            inputs
                                .iter()
                                .chain(std::iter::once(output.as_ref().unwrap_or(&Ty::Unit))),
                        )
                    {
                        let mut pattern = pattern.clone();
                        substitute(&mut pattern, &substitutions)?;
                        let Err(error) = infer(&pattern, found, template, inferred, aliases, at)
                        else {
                            continue;
                        };
                        // A method type that no type arguments can fit, such
                        // as `-> ()` for `-> Result[(), E]`, fails the protocol
                        // as `protocols::check` reports it; the shape error is
                        // worded for call arguments. A type that fits alone
                        // but disagrees with other evidence keeps the error
                        // naming that conflict.
                        if mentions_parameter(&pattern, template)
                            && infer(
                                &pattern,
                                found,
                                template,
                                &mut HashMap::default(),
                                aliases,
                                at,
                            )
                            .is_err()
                        {
                            return Err(at.error(format!("{actual} does not satisfy {}: signature of `{}` does not match (including receiver borrowing, type parameters, and return type)", protocol.name, requirement.name)));
                        }
                        return Err(error);
                    }
                }
            }
            if before == inferred.len() {
                return Ok(());
            }
        }
    }

    pub(super) fn validate_template(&self, f: &Function, aliases: &TypeAliases) -> Result<()> {
        value_generics::validate_parameters(&f.type_params)?;
        if f.type_params.iter().any(|(_, bound)| {
            bound
                .as_ref()
                .and_then(|b| b.name.as_ref())
                .is_some_and(|n| self.protocols.contains_key(n))
        }) {
            // Specialization erases protocol provenance, including aliases of
            // parameters. Until it is tracked, do not let an implementation's
            // parameter names accidentally become a protocol contract.
            positional_protocol_methods(&f.body)?;
        }
        for bound in f
            .type_params
            .iter()
            .filter_map(|(_, b)| b.as_ref())
            .filter(|b| !b.value_parameter())
        {
            if callable_bound(bound) {
                fn add_projections<'a>(ty: &'a TypeRef, names: &mut Vec<&'a String>) {
                    if ty.projection() {
                        names.extend(&ty.name);
                    }
                    for argument in &ty.args {
                        add_projections(argument, names);
                    }
                }
                if contains_projection(bound) {
                    let mut names: Vec<_> = f.type_params.iter().map(|(name, _)| name).collect();
                    add_projections(bound, &mut names);
                    aliases.probe(names, |validation| {
                        callable_pattern(bound).resolve(validation).map(drop)
                    })?;
                } else {
                    aliases.probe(f.type_params.iter().map(|(name, _)| name), |validation| {
                        callable_pattern(bound).resolve(validation).map(drop)
                    })?;
                }
            } else if let Some(protocol) = bound
                .name
                .as_ref()
                .and_then(|name| self.protocols.get(name))
            {
                protocols::validate_application(protocol, bound)?;
            } else if builtin_bound(bound).is_none() || !bound.args.is_empty() {
                return Err(bound.at.error("generic constraints require IntType, FloatType, CopyType, KeyType, ZeroTest, Dimension, Callable, OnceCallable, or a declared protocol"));
            }
        }
        Ok(())
    }

    /// Collect all projections before applying equality constraints, so
    /// bounds can refer to each other's evidence in either direction.
    fn projection_replacements(
        &self,
        template: &Function,
        actual: &[Argument],
        replacements: &mut Substitution,
        aliases: &TypeAliases,
        access: &modules::AccessMap,
        at: &Token,
    ) -> Result<Vec<(usize, Vec<Ty>)>> {
        let mut evidence = Vec::new();
        let mut pending: Vec<_> = template
            .type_params
            .iter()
            .enumerate()
            .filter_map(|(index, (_, bound))| {
                let protocol = self.protocols.get(bound.as_ref()?.name.as_ref()?)?;
                (!protocol.associated.is_empty() && actual[index].as_type().is_some())
                    .then_some((index, protocol))
            })
            .collect();
        loop {
            let count = pending.len();
            let mut deferred = Vec::new();
            let mut last_error = None;
            for (index, protocol) in pending {
                let (parameter, bound) = &template.type_params[index];
                let ty = actual[index].as_type().unwrap();
                let mut application = bound.as_ref().unwrap().clone();
                substitute(&mut application, replacements)?;
                let members = match protocols::project(
                    protocol,
                    ty,
                    &self.methods,
                    &self.templates,
                    aliases,
                    access,
                    &application,
                    at,
                ) {
                    Ok(members) => members,
                    Err(error) if contains_projection(&application) => {
                        deferred.push((index, protocol));
                        last_error = Some(error);
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                for (member, ty) in protocol.associated.iter().zip(&members) {
                    replacements
                        .projections
                        .push((format!("{parameter}.{}", member.name), type_ref(ty, at)));
                }
                evidence.push((index, members));
            }
            if deferred.is_empty() {
                break;
            }
            if deferred.len() == count {
                return Err(last_error.unwrap());
            }
            pending = deferred;
        }
        evidence.sort_unstable_by_key(|(index, _)| *index);
        Ok(evidence)
    }

    pub(super) fn explicit_output(
        &self,
        name: &str,
        types: &[TypeRef],
        aliases: &TypeAliases,
        access: &modules::AccessMap,
        at: &Token,
    ) -> Type {
        let template = self.templates.get(name)?;
        if types.len() != template.type_params.len() {
            return None;
        }
        if name == pipelines::MATH_SUM {
            let item = types[0].resolve(aliases).ok()??;
            return pipelines::sum_output(&item, aliases, at).ok();
        }
        // For a bare return parameter, a concrete argument already carries
        // the substituted type. Keep resolve's dimension and layout checks.
        let output = &template.output;
        if output.concrete.is_none()
            && output.args.is_empty()
            && !output.projection()
            && let Some(name) = &output.name
            && let Some(index) = template.type_params.iter().rposition(|(n, _)| n == name)
            && types[index].concrete.is_some()
        {
            return types[index].resolve(aliases).ok().flatten();
        }
        let mut replacements = template
            .type_params
            .iter()
            .map(|(n, _)| n.clone())
            .zip(types.iter().cloned())
            .collect();
        if contains_projection(&template.output) {
            let actual =
                value_generics::resolve_arguments(&template.type_params, types, aliases, at)
                    .ok()?;
            self.projection_replacements(template, &actual, &mut replacements, aliases, access, at)
                .ok()?;
        }
        let mut output = template.output.clone();
        substitute(&mut output, &replacements).ok()?;
        // The template's output is written at its declaration, but a data
        // instance it names for these arguments is required by this use.
        let outer = aliases
            .data
            .attribute_within(|| data::Requiring::Use(at.clone()));
        let output = output.resolve(aliases).ok().flatten();
        aliases.data.attribute(outer);
        output
    }

    /// The dependency depth of an instance first required by `parent`,
    /// checked against the depth limit.
    pub(super) fn dependency_depth(&self, parent: functions::Symbol, at: &Token) -> Result<usize> {
        let depth = self
            .specialization_depths
            .get(&parent)
            .copied()
            .unwrap_or(0)
            + 1;
        let limit = MAX_SPECIALIZATION_REPEATS + self.specializable;
        if depth > limit {
            return Err(at.error(format!(
                "specialization dependency depth limit of {limit} ({MAX_SPECIALIZATION_REPEATS} plus one per generic function or generator consumer) exceeded; check for expanding recursion"
            )));
        }
        Ok(depth)
    }

    fn check_instance_bounds(
        &self,
        template: &Function,
        actual: &[Argument],
        replacements: &mut Substitution,
        aliases: &TypeAliases,
        access: &modules::AccessMap,
        at: &Token,
    ) -> Result<InstanceBounds> {
        let mut demanded = Vec::new();
        let mut sum_bounds = Vec::new();
        let evidence =
            self.projection_replacements(template, actual, replacements, aliases, access, at)?;
        let mut evidence = evidence.into_iter().peekable();
        for (index, ((parameter, bound), argument)) in
            template.type_params.iter().zip(actual).enumerate()
        {
            let Some(ty) = argument.as_type() else {
                continue;
            };
            if dimensions::is_dimension(ty) && !bound.as_ref().is_some_and(dimensions::bound) {
                return Err(
                    at.error("dimension arguments require a parameter constrained by Dimension")
                );
            }
            if ty.dictionary_view() {
                return Err(at.error("dictionary key views are local-only and cannot be user-function type arguments; materialise keys_snapshot() or to_set()"));
            }
            let borrowed_callable =
                matches!(ty, Ty::Closure(_)) && bound.as_ref().is_some_and(callable_bound);
            if ty.contains_reference()
                && !ty.is_view_class()
                && !ty.is_view_list()
                && !borrowed_callable
            {
                return Err(at.error(
                    "reference type arguments are not supported; borrow T in the signature",
                ));
            }
            if let Some(bound) = bound {
                if let Some(satisfies) = builtin_bound(bound) {
                    if !satisfies(ty, aliases) {
                        return Err(at.error(unsatisfied_builtin(bound, ty)));
                    }
                } else if callable_bound(bound) {
                    check_callable_bound(bound, ty, replacements, aliases, at)?;
                } else {
                    let mut application = bound.clone();
                    substitute(&mut application, replacements)?;
                    let declaration = &self.protocols[bound.name.as_ref().unwrap()];
                    let arguments: Vec<_> = protocols::positional_arguments(&application)
                        .cloned()
                        .collect();
                    let mut protocol =
                        protocols::instantiate(declaration, &arguments, aliases, at)?;
                    if evidence.peek().is_some_and(|(i, _)| *i == index) {
                        let (_, members) = evidence.next().unwrap();
                        for argument in &application.args {
                            let Some(member) = argument.associated_binding() else {
                                continue;
                            };
                            let member_index = protocol
                                .associated
                                .iter()
                                .position(|m| m.name == member)
                                .unwrap();
                            let actual = &members[member_index];
                            let expected = argument.resolve(aliases)?.unwrap_or(Ty::Unit);
                            if actual != &expected {
                                let rhs = bound
                                    .args
                                    .iter()
                                    .find(|arg| arg.associated_binding() == Some(member))
                                    .unwrap();
                                let rhs = if rhs.projection() {
                                    format!("`{}` = {expected}", rhs.name.as_deref().unwrap())
                                } else {
                                    expected.to_string()
                                };
                                return Err(at.error(format!(
                                    "associated type equality for `{parameter}.{member}` requires {rhs}, but `{parameter}.{member}` is {actual}"
                                )));
                            }
                        }
                        protocols::bind_associated(&mut protocol, &members)?;
                    }
                    protocols::check(
                        &protocol,
                        ty,
                        &self.methods,
                        &self.templates,
                        aliases,
                        access,
                        &self.standard_sources,
                        &bound.at,
                        at,
                    )?;
                    if matches!(ty, Ty::Enum(sum) if sum.anonymous())
                        && !protocols::reporting(&protocol, &self.standard_sources)
                    {
                        sum_bounds.push((ty.clone(), protocol.name.clone()));
                    }
                    // Satisfying a bound uses the methods it requires, whether
                    // or not this instance's body calls them.
                    if let Some(owner) = classes::method_owner(ty) {
                        for req in &protocol.methods {
                            let member = protocols::required_member(
                                &self.methods,
                                owner,
                                ty,
                                req,
                                aliases,
                                at,
                                &protocol,
                            )?;
                            demanded.push(crate::record::method(owner, &member));
                        }
                    }
                }
            }
        }
        Ok(InstanceBounds {
            demanded,
            sum_bounds,
        })
    }

    pub(super) fn instantiate(
        &mut self,
        name: &str,
        actual: Vec<Argument>,
        at: &Token,
        aliases: &TypeAliases,
        access: &modules::AccessMap,
        parent: functions::Symbol,
    ) -> Result<(String, Option<Instance>)> {
        if self.retention.released(name) {
            return Err(at.error(format!(
                "internal error: `{name}` was released while a call to it remained"
            )));
        }
        let template = self
            .templates
            .get(name)
            .ok_or_else(|| at.error(format!("`{name}` is not a generic function")))?;
        if actual.len() != template.type_params.len() {
            return Err(at.error(format!(
                "generic function `{name}` requires {} type arguments",
                template.type_params.len()
            )));
        }
        let actual = if template
            .type_params
            .iter()
            .any(|(_, b)| b.as_ref().is_some_and(TypeRef::value_parameter))
        {
            value_generics::resolve_arguments(
                &template.type_params,
                &actual.iter().map(|a| a.reference(at)).collect::<Vec<_>>(),
                aliases,
                at,
            )?
        } else {
            actual
        };
        let id = self.template_ids.get(name).copied();
        let mut key = (id.unwrap_or(u32::MAX), actual);
        if id.is_some()
            && let Some(symbol) = self.cache.get(&key)
        {
            return Ok((symbol.clone(), None));
        }
        // The cache keeps the type arguments, which callers collect with
        // spare capacity.
        key.1.shrink_to_fit();
        let actual = &key.1;
        let count = id.map_or(0, |id| self.instantiated[id as usize].1);
        let mut replacements: Substitution = template
            .type_params
            .iter()
            .map(|(n, _)| n.clone())
            .zip(actual.iter().map(|ty| ty.reference(at)))
            .collect();
        if matches!(name, "std.serial.decode" | "std.serial.encode") {
            let value = actual.first().and_then(Argument::as_type);
            let custom = matches!(value,Some(Ty::Class(t)) if t.get().name != "std.bytes.Bytes")
                || matches!(value,Some(Ty::Enum(t)) if !t.is_option() && !t.is_result() && !t.tuple() && !t.anonymous());
            if custom {
                let ty = value.unwrap();
                let owner = classes::method_owner(ty).unwrap();
                let hook = if name.ends_with("decode") {
                    "__decode__"
                } else {
                    "__encode__"
                };
                if !self
                    .templates
                    .contains_key(&crate::record::method(owner, hook))
                    || (name.ends_with("decode")
                        && !serial_derive::constructor_matches(ty, aliases)?)
                {
                    let context = aliases
                        .data
                        .serial_field(at)
                        .map(|field| format!("field `{field}`: "))
                        .unwrap_or_default();
                    return Err(at.error(format!("{context}{ty} has no {hook} serialization hook; use @serial, or write a private {hook}; automatic decoding requires initializer fields/types to match exactly and return () or Result[(), E] where E is std.serial.Fault, AllocError or AllocError | std.serial.Fault; preserve constructor invariants in custom decoding")));
                }
            }
        }
        let generated = serial::expand(
            name,
            actual,
            template,
            &mut replacements,
            aliases,
            at,
            (&self.methods, access),
        )
        .map_err(|error| match aliases.data.serial_field(at) {
            Some(field) => at.error(format!("field `{field}`: {error}")),
            None => error,
        })?;
        let template = generated.as_ref().unwrap_or(template);
        let InstanceBounds {
            demanded,
            sum_bounds,
        } = self.check_instance_bounds(template, actual, &mut replacements, aliases, access, at)?;
        // Depth bounds chains of new instances and the per-template count
        // bounds branching; neither counts unrelated templates, which only
        // the total resource budget does. Cache hits above consume no limit,
        // including recursive calls.
        let depth = self.dependency_depth(parent, at)?;
        if count >= MAX_TEMPLATE_INSTANCES {
            return Err(at.error(format!(
                "generic specialization limit of {MAX_TEMPLATE_INSTANCES} instances of `{}` exceeded; check for expanding recursion",
                crate::record::method_display(name)
            )));
        }
        if self.instances >= MAX_FUNCTION_INSTANCES {
            return Err(at.error(format!(
                "total generic function specialization budget of {MAX_FUNCTION_INSTANCES} exceeded"
            )));
        }
        let display = instance_name(name, actual);
        let short: Arc<str> = crate::record::method_display(&display).into();
        let parameters: Arc<[(Arc<str>, Ty)]> = template
            .type_params
            .iter()
            .map(|(parameter, _)| Arc::from(parameter.as_str()))
            .zip(key.1.iter())
            .filter_map(|(n, a)| a.as_type().cloned().map(|t| (n, t)))
            .collect();
        // Evaluate per-instance assertions before recording any state under the
        // new symbol so a rejected instance never leaks onto a later symbol.
        if !template.asserts.is_empty() {
            let mut asserts = template.asserts.clone();
            for assertion in &mut asserts {
                substitute_expr(&mut assertion.condition, &replacements)?;
                if let Some(message) = &mut assertion.message {
                    substitute_expr(message, &replacements)?;
                }
            }
            let required = match self.required.get(&parent) {
                Some(outer) => Instantiation {
                    instance: Arc::clone(&short),
                    parameters: Arc::clone(&parameters),
                    ..(**outer).clone()
                },
                None => Instantiation {
                    at: at.position(),
                    requested: Arc::clone(&short),
                    instance: Arc::clone(&short),
                    parameters: Arc::clone(&parameters),
                    unused_method: None,
                },
            };
            consts::eval_assertions(&asserts, aliases, Some(&required))?;
        }
        let mut symbol = String::with_capacity(24);
        write!(symbol, "__plenty_generic_{}", self.instances).unwrap();
        if !sum_bounds.is_empty() {
            self.sum_bounds.insert(symbol.clone(), sum_bounds);
        }
        if self.protocol_instances.contains(name)
            || template.type_params.iter().any(|(_, bound)| {
                bound
                    .as_ref()
                    .and_then(|b| b.name.as_ref())
                    .is_some_and(|n| self.protocols.contains_key(n))
            })
        {
            self.protocol_instances.insert(symbol.clone());
        }
        // Every field but the name and type parameters, which the instance
        // replaces, and the body, which `Instance` fills: cloning those here
        // would allocate only to free.
        let mut f = Function {
            once: template.once,
            captures: template.captures.clone(),
            foreign: template.foreign.clone(),
            export: template.export.clone(),
            export_thread_safe: template.export_thread_safe,
            export_exact: template.export_exact,
            name: symbol.clone(),
            type_params: Vec::new(),
            at: template.at.clone(),
            inputs: template.inputs.clone(),
            defaults: template.defaults.clone(),
            input_at: template.input_at.clone(),
            output: template.output.clone(),
            doc: template.doc.clone(),
            doc_at: template.doc_at.clone(),
            asserts: Vec::new(),
            body: Vec::new(),
        };
        for (_, ty) in &mut f.inputs {
            substitute(ty, &replacements)?;
        }
        substitute(&mut f.output, &replacements)?;
        for default in f.defaults.iter_mut().flatten() {
            substitute_expr(default, &replacements)?;
        }
        if let Some(guard) = serial_stack::identify(template, &f, actual, &replacements, aliases)? {
            self.serial_stack.insert(symbol.clone(), guard);
        }
        self.display_names
            .insert(symbol.clone(), Arc::clone(&short));
        let display = match aliases.data.serial_field(at) {
            Some(field) => format!("field `{field}` in {display}").into(),
            None => short,
        };
        key.0 = match id {
            Some(id) => id,
            None => {
                let id = u32::try_from(self.instantiated.len())
                    .expect("instances are limited to fewer than 2^32");
                let name: Arc<str> = name.into();
                self.template_ids.insert(Arc::clone(&name), id);
                self.instantiated.push((name, 0));
                id
            }
        };
        self.instantiated[key.0 as usize].1 += 1;
        // Cache before queueing the body, so recursive calls share this instance.
        self.cache.insert(key, symbol.clone());
        self.instances += 1;
        let instance = Instance {
            function: f,
            parameters,
            template: Arc::clone(template),
            replacements,
            display,
            depth,
        };
        self.inherit_wrapper(name, &symbol);
        if !demanded.is_empty() {
            // A body error is attributed to the bounded instance, as if the
            // instance had called the method.
            let outer = self.required.get(&parent).cloned().unwrap_or_else(|| {
                let requested = Arc::clone(&instance.display);
                Arc::new(Instantiation {
                    at: at.position(),
                    instance: Arc::clone(&requested),
                    requested,
                    parameters: Arc::clone(&instance.parameters),
                    unused_method: None,
                })
            });
            for callee in demanded {
                self.demand_method(&callee, || unreachable!(), Some(&outer));
            }
        }
        Ok((symbol, Some(instance)))
    }

    /// Records a new instance and queues it for lowering. Its body is
    /// substituted when it is lowered (`complete_instance`), not here: by
    /// then the template has usually been released, so the body is moved
    /// rather than copied (issue #436). The template handle stays with the
    /// instance until then.
    pub(super) fn defer_instance(
        &mut self,
        instance: Instance,
        table: &mut functions::Functions,
    ) -> functions::Symbol {
        let Instance {
            function,
            template,
            replacements,
            ..
        } = instance;
        let f = Arc::new(function);
        self.record_defaults(&f);
        let symbol = table.intern(&f.name);
        // The instance body names what the template body names.
        self.retention.instance(symbol, &template);
        table.declare(
            symbol,
            Declared {
                yields: generators::yields(&template.body),
                function: Some(Arc::clone(&f)),
                lowered: false,
                deferred: false,
            },
        );
        self.unsubstituted.insert(symbol, (template, replacements));
        self.pending.push_back((symbol, f));
        symbol
    }

    /// `f` with its body, if it is an instance queued by `defer_instance`.
    pub(super) fn complete_instance(
        &mut self,
        symbol: functions::Symbol,
        f: Arc<Function>,
        table: &mut functions::Functions,
    ) -> Result<Arc<Function>> {
        if self.unsubstituted.is_empty() {
            return Ok(f);
        }
        let Some((template, replacements)) = self.unsubstituted.remove(&symbol) else {
            return Ok(f);
        };
        let mut body =
            Arc::try_unwrap(template).map_or_else(|shared| shared.body.clone(), |t| t.body);
        substitute_block(&mut body, &replacements)?;
        let declared = table
            .declared_mut(symbol)
            .expect("a queued instance is declared");
        // Dropping the table's handle first leaves `f` unshared, unless the
        // instance is also still queued.
        declared.function = None;
        let mut function = Arc::unwrap_or_clone(f);
        function.body = body;
        let f = Arc::new(function);
        declared.function = Some(Arc::clone(&f));
        Ok(f)
    }
}

/// A new function instance whose body is still the template's.
pub(super) struct Instance {
    /// The instance declaration, without a body.
    pub(super) function: Function,
    template: Arc<Function>,
    replacements: Substitution,
    /// The instance name in diagnostics, such as `f[i64]`.
    pub(super) display: Arc<str>,
    /// The template's type parameters and their arguments, for diagnostics.
    pub(super) parameters: Arc<[(Arc<str>, Ty)]>,
    /// Its dependency depth, which the caller records under its symbol.
    pub(super) depth: usize,
}

impl Instance {
    pub(super) fn template_body(&self) -> &[Stmt] {
        &self.template.body
    }

    /// The declaration with its body, copied from the template now.
    pub(super) fn complete(self) -> Result<Function> {
        let mut f = self.function;
        f.body = self.template.body.clone();
        substitute_block(&mut f.body, &self.replacements)?;
        Ok(f)
    }
}

fn positional_protocol_methods(body: &[Stmt]) -> Result<()> {
    fn expression(e: &Expr) -> Result<()> {
        match &e.kind {
            Expression::Method(base, _, args, _)
            | Expression::GenericMethod(base, _, _, args, _) => {
                if let Some(arg) = args
                    .iter()
                    .find(|arg| matches!(arg.kind, Expression::NamedArgument(..)))
                {
                    return Err(arg.at.error("named method arguments are not supported in protocol-constrained generic functions; use positional arguments"));
                }
                expression(base)?;
                for arg in args {
                    expression(arg)?;
                }
            }
            Expression::Call(_, args)
            | Expression::GenericCall(_, _, args)
            | Expression::Constructor(_, args)
            | Expression::Tuple(args) => {
                for arg in args {
                    expression(arg)?;
                }
            }
            Expression::Format(format) => {
                for arg in format.operands() {
                    expression(arg)?;
                }
            }
            Expression::Invoke(base, args) => {
                expression(base)?;
                for arg in args {
                    expression(arg)?;
                }
            }
            Expression::NamedArgument(_, inner)
            | Expression::Member(inner, _, _)
            | Expression::Group(inner)
            | Expression::Unary(_, inner)
            | Expression::Try(inner)
            | Expression::ClassReady(_, inner) => expression(inner)?,
            Expression::Index(a, b) | Expression::Binary(_, a, b) => {
                expression(a)?;
                expression(b)?;
            }
            Expression::Slice(base, bounds) => {
                expression(base)?;
                for bound in bounds.iter() {
                    expression(bound)?;
                }
            }
            Expression::Conditional { condition, yes, no } => {
                expression(condition)?;
                expression(yes)?;
                expression(no)?;
            }
            Expression::Anonymous(f) => positional_protocol_methods(&f.body)?,
            Expression::Match(value, cases) => {
                expression(value)?;
                for case in cases {
                    positional_protocol_methods(&case.body)?;
                }
            }
            Expression::Checked(_, body) | Expression::Block(body) => {
                positional_protocol_methods(body)?
            }
            Expression::Collection {
                entries, clauses, ..
            } => {
                for (key, value) in entries {
                    expression(key)?;
                    if let Some(value) = value {
                        expression(value)?;
                    }
                }
                for clause in clauses {
                    match clause {
                        Clause::For(_, value) | Clause::Unpack(_, _, value) | Clause::If(value) => {
                            expression(value)?
                        }
                    }
                }
            }
            Expression::Ambiguous { generic, index } => {
                expression(generic)?;
                if let Ok(index) = index {
                    expression(index)?;
                }
            }
            Expression::GenericValue(..)
            | Expression::ClassNew(..)
            | Expression::Type(..)
            | Expression::Decimal(_)
            | Expression::Number(..)
            | Expression::Text(..)
            | Expression::Bytes(..)
            | Expression::Bool(..)
            | Expression::Unit
            | Expression::Name(..) => {}
        }
        Ok(())
    }
    for stmt in body {
        match &stmt.kind {
            Statement::Assign { value, .. }
            | Statement::Expr(value)
            | Statement::Yield(value)
            | Statement::Unpack { value, .. } => expression(value)?,
            Statement::Return(value) => {
                if let Some(value) = value {
                    expression(value)?;
                }
            }
            Statement::SetIndex { target, value } | Statement::Augment { target, value, .. } => {
                expression(target)?;
                expression(value)?;
            }
            Statement::If {
                condition,
                yes,
                elifs,
                no,
            } => {
                expression(condition)?;
                positional_protocol_methods(yes)?;
                for elif in elifs {
                    expression(&elif.condition)?;
                    positional_protocol_methods(&elif.body)?;
                }
                positional_protocol_methods(no)?;
            }
            Statement::While { condition, body } => {
                expression(condition)?;
                positional_protocol_methods(body)?;
            }
            Statement::For { iterable, body, .. } => {
                expression(iterable)?;
                positional_protocol_methods(body)?;
            }
            Statement::With { manager, body, .. } => {
                expression(manager)?;
                positional_protocol_methods(body)?;
            }
            Statement::Match { value, cases } => {
                expression(value)?;
                for case in cases {
                    positional_protocol_methods(&case.body)?;
                }
            }
            Statement::MutableTarget(_)
            | Statement::Import(_)
            | Statement::Alias(..)
            | Statement::Pass
            | Statement::Break
            | Statement::Continue => {}
        }
    }
    Ok(())
}

pub(super) fn substitute_block(body: &mut [Stmt], substitutions: &Substitution) -> Result<()> {
    for stmt in body {
        match &mut stmt.kind {
            Statement::Assign {
                annotation, value, ..
            } => {
                if let Some(t) = annotation {
                    substitute(t, substitutions)?;
                }
                substitute_expr(value, substitutions)?;
            }
            Statement::Expr(e) | Statement::Yield(e) | Statement::Unpack { value: e, .. } => {
                substitute_expr(e, substitutions)?
            }
            Statement::Return(e) => {
                if let Some(e) = e {
                    substitute_expr(e, substitutions)?;
                }
            }
            Statement::SetIndex { target, value } | Statement::Augment { target, value, .. } => {
                substitute_expr(value, substitutions)?;
                substitute_expr(target, substitutions)?;
            }
            Statement::If {
                condition,
                yes,
                elifs,
                no,
            } => {
                substitute_expr(condition, substitutions)?;
                substitute_block(yes, substitutions)?;
                for elif in elifs {
                    substitute_expr(&mut elif.condition, substitutions)?;
                    substitute_block(&mut elif.body, substitutions)?;
                }
                substitute_block(no, substitutions)?;
            }
            Statement::While { condition, body } => {
                substitute_expr(condition, substitutions)?;
                substitute_block(body, substitutions)?;
            }
            Statement::For { iterable, body, .. } => {
                substitute_expr(iterable, substitutions)?;
                substitute_block(body, substitutions)?;
            }
            Statement::With { manager, body, .. } => {
                substitute_expr(manager, substitutions)?;
                substitute_block(body, substitutions)?;
            }
            Statement::Match { value, cases } => substitute_match(value, cases, substitutions)?,
            Statement::Alias(_, target) => substitute(target, substitutions)?,
            Statement::MutableTarget(_)
            | Statement::Import(_)
            | Statement::Pass
            | Statement::Break
            | Statement::Continue => {}
        }
    }
    Ok(())
}
fn substitute_match(
    value: &mut Expr,
    cases: &mut [enums::Case],
    substitutions: &Substitution,
) -> Result<()> {
    substitute_expr(value, substitutions)?;
    for case in cases {
        case.pattern
            .qualifiers_mut(false, &mut |t| substitute(t, substitutions))?;
        substitute_block(&mut case.body, substitutions)?;
    }
    Ok(())
}
pub(super) fn substitute_expr(e: &mut Expr, substitutions: &Substitution) -> Result<()> {
    match &mut e.kind {
        Expression::Match(value, cases) => substitute_match(value, cases, substitutions)?,
        Expression::Checked(_, body) | Expression::Block(body) => {
            substitute_block(body, substitutions)?
        }

        Expression::GenericMethod(base, _, types, args, _) => {
            substitute_expr(base, substitutions)?;
            for ty in types {
                substitute(ty, substitutions)?;
            }
            for arg in args {
                substitute_expr(arg, substitutions)?;
            }
        }
        Expression::Anonymous(function) => {
            for (_, ty) in &mut function.inputs {
                substitute(ty, substitutions)?;
            }
            substitute(&mut function.output, substitutions)?;
            substitute_block(&mut function.body, substitutions)?;
        }
        Expression::GenericValue(_, types) => {
            for ty in types {
                substitute(ty, substitutions)?;
            }
        }
        Expression::GenericCall(_, types, args) => {
            for t in types.iter_mut() {
                substitute(t, substitutions)?;
            }
            for arg in args.iter_mut() {
                substitute_expr(arg, substitutions)?;
            }
        }
        Expression::Call(name, args) => {
            for arg in args.iter_mut() {
                substitute_expr(arg, substitutions)?;
            }
            if let Some(t) = substitutions.get(name) {
                e.kind = Expression::Constructor(Box::new(t.clone()), std::mem::take(args));
            }
        }
        Expression::Type(t) => substitute(t, substitutions)?,
        Expression::Constructor(t, args) => {
            substitute(t, substitutions)?;
            for arg in args {
                substitute_expr(arg, substitutions)?;
            }
        }
        Expression::Tuple(args) => {
            for arg in args {
                substitute_expr(arg, substitutions)?;
            }
        }
        Expression::Format(format) => {
            for arg in format.operands_mut() {
                substitute_expr(arg, substitutions)?;
            }
        }
        Expression::Method(base, _, args, _) | Expression::Invoke(base, args) => {
            substitute_expr(base, substitutions)?;
            for arg in args {
                substitute_expr(arg, substitutions)?;
            }
        }
        Expression::Member(base, _, _)
        | Expression::NamedArgument(_, base)
        | Expression::Unary(_, base)
        | Expression::Group(base)
        | Expression::Try(base)
        | Expression::ClassReady(_, base) => substitute_expr(base, substitutions)?,
        Expression::Index(a, b) | Expression::Binary(_, a, b) => {
            substitute_expr(a, substitutions)?;
            substitute_expr(b, substitutions)?;
        }
        Expression::Slice(base, bounds) => {
            substitute_expr(base, substitutions)?;
            for bound in bounds.iter_mut() {
                substitute_expr(bound, substitutions)?;
            }
        }
        Expression::Conditional { condition, yes, no } => {
            substitute_expr(condition, substitutions)?;
            substitute_expr(yes, substitutions)?;
            substitute_expr(no, substitutions)?;
        }
        Expression::Collection {
            entries, clauses, ..
        } => {
            for clause in clauses {
                match clause {
                    Clause::For(_, e) | Clause::Unpack(_, _, e) | Clause::If(e) => {
                        substitute_expr(e, substitutions)?
                    }
                }
            }
            for (k, v) in entries {
                substitute_expr(k, substitutions)?;
                if let Some(v) = v {
                    substitute_expr(v, substitutions)?;
                }
            }
        }
        Expression::Name(n) => {
            if let Some(t) = substitutions.get(n) {
                e.kind = if let Some(value) = t.value_expression() {
                    value.kind.clone()
                } else {
                    Expression::Type(Box::new(t.clone()))
                };
            }
        }
        Expression::Decimal(_)
        | Expression::Number(_)
        | Expression::Text(_)
        | Expression::Bytes(_)
        | Expression::Bool(_)
        | Expression::Unit
        | Expression::ClassNew(..) => {}
        // Derivation substitutes field AST types before namespace resolution.
        // Preserve both parser readings until the scope can select one.
        Expression::Ambiguous { generic, index } => {
            substitute_expr(generic, substitutions)?;
            if let Ok(index) = index {
                substitute_expr(index, substitutions)?;
            }
        }
    }
    Ok(())
}

impl Lower<'_> {
    fn array_argument_literal(
        &mut self,
        e: &Expr,
        pattern: &TypeRef,
        template: &Function,
        context: &HashMap<String, Argument>,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if let Expression::Tuple(values) = &ungroup(e).kind {
            if pattern.name.as_deref() != Some("tuple") || pattern.args.len() != values.len() {
                return Ok(None);
            }
            let mut types = vec![];
            for (value, field) in values.iter().zip(&pattern.args) {
                let expected = if mentions_parameter(field, template) {
                    hinted_parameter(field, template, context, self.aliases)?
                } else {
                    field.resolve(self.aliases)?
                };
                let ty = if let Some(expected) = expected {
                    self.expr_expected(value, Some(expected), ops)?
                        .unwrap_or(Ty::Unit)
                } else if let Some(ty) =
                    self.array_argument_literal(value, field, template, context, ops)?
                {
                    ty
                } else {
                    self.value(value, ops)?
                };
                if let Some(barrier) = ty.storage_barrier() {
                    return Err(value.at.error(barrier.message("tuples")));
                }
                types.push(ty);
            }
            if Ty::identity_names_exceed_limit(&types)
                || types.iter().any(|t| t.layout_depth() >= 64)
            {
                return Err(e
                    .at
                    .error("tuple exceeds the implementation type nesting limit"));
            }
            let Ty::Enum(tuple) = crate::sum::tuple(types) else {
                unreachable!()
            };
            ops.push(Op::Enum(crate::sum::EnumOp::New(tuple.clone(), 0)));
            return Ok(Some(Ty::Enum(tuple)));
        }
        let Expression::Collection {
            kind,
            entries,
            clauses,
            ..
        } = &ungroup(e).kind
        else {
            return Ok(None);
        };
        if pattern.name.as_deref() != Some("array")
            || pattern.args.len() != 2
            || *kind != "list"
            || entries.is_empty()
            || !clauses.is_empty()
        {
            return Ok(None);
        }
        let expected = if mentions_parameter(&pattern.args[0], template) {
            hinted_parameter(&pattern.args[0], template, context, self.aliases)?
        } else {
            pattern.args[0].resolve(self.aliases)?
        };
        let mut element = expected.clone();
        let mut slots = vec![];
        for (entry, _) in entries {
            let actual = if let Some(ty) = expected.clone() {
                self.expr_expected(entry, Some(ty), ops)?
                    .unwrap_or(Ty::Unit)
            } else if let Some(ty) =
                self.array_argument_literal(entry, &pattern.args[0], template, context, ops)?
            {
                ty
            } else {
                self.value(entry, ops)?
            };
            if let Some(element) = &element {
                self.same(Some(actual.clone()), Some(element.clone()), &entry.at)?;
            } else {
                element = Some(actual.clone());
            }
            let slot = self.slot(actual, &entry.at)?;
            ops.push(Op::StoreLocal(slot));
            self.expression_temps.push(slot);
            slots.push(slot);
        }
        let element = element.unwrap();
        if let Some(barrier) = element.storage_barrier() {
            return Err(e.at.error(barrier.message("arrays")));
        }
        if element.layout_depth() >= 64 {
            return Err(e
                .at
                .error("type nesting exceeds the implementation limit of 64"));
        }
        let ty = Ty::Array(Ty::arc(element.clone()), entries.len());
        crate::generator::layout(&ty, &mut vec![]).map_err(|m| e.at.error(m))?;
        let owner = self.slot(ty.clone(), &e.at)?;
        ops.extend([
            Op::Collection(crate::collection::CollectionOp::ArrayNew(ty.clone())),
            Op::StoreLocal(owner),
        ]);
        self.expression_temps.push(owner);
        for (i, slot) in slots.into_iter().enumerate() {
            ops.extend([
                Op::MoveLocal(slot),
                Op::BorrowLocal(owner, true),
                Op::PushInt(Value::I64(i as i64)),
                Op::Collection(crate::collection::CollectionOp::ElementRef(
                    ty.clone(),
                    true,
                )),
                Op::FillRef(element.clone()),
            ]);
        }
        ops.push(Op::MoveLocal(owner));
        Ok(Some(ty))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_generator_calls_share_consumer_specializations_and_resume_bodies() {
        let mut source = String::from(
            "def values() -> Generator[i64]:\n    yield 1\ndef factory() -> Generator[i64]:\n    values()\ndef consume(source: Generator[i64]) -> ():\n    drop(source)\ndef main() -> ():\n",
        );
        for _ in 0..100 {
            source.push_str("    consume(factory())\n    consume(values())\n");
        }
        source.push_str("    pass\n");
        let program = compile(&source, &mut Heap::default()).unwrap();
        let functions: Vec<_> = program
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::DefineFn(name, f) => Some((name, f)),
                _ => None,
            })
            .collect();
        assert_eq!(
            functions
                .iter()
                .filter(|(name, _)| name.starts_with("__plenty_frame_call_"))
                .count(),
            1
        );
        assert_eq!(
            functions
                .iter()
                .filter(|(_, f)| f.generator.is_some())
                .count(),
            1
        );
        assert_eq!(
            functions
                .iter()
                .filter(|(name, _)| *name == "factory")
                .count(),
            1
        );
    }

    #[test]
    fn explicit_inferred_alias_and_recursive_calls_share_one_specialization() {
        let mut source = String::from(
            "type Count = i64\ndef down[T: IntType](x: T) -> Result[T, OverflowError[T]]:\n    if x == 0:\n        return Ok(x)\n    down(x - 1)\ndef main() -> Result[(), OverflowError[i64]]:\n",
        );
        for _ in 0..100 {
            source.push_str("    down(3)?\n    down[i64](3)?\n    down[Count](3)?\n");
        }
        source.push_str("    Ok(())\n");
        let program = compile(&source, &mut Heap::default()).unwrap();
        let instances = program
            .ops
            .iter()
            .filter(
                |op| matches!(op, Op::DefineFn(name, _) if name.starts_with("__plenty_generic_")),
            )
            .count();
        assert_eq!(instances, 1);
    }

    /// The whole syntax tree is live when lowering starts, statements hold
    /// their expressions inline, and every node holds a token (issues #54,
    /// #422). Box a payload that would raise these bounds.
    #[test]
    fn syntax_nodes_stay_small() {
        assert!(std::mem::size_of::<Token>() <= 40);
        assert!(std::mem::size_of::<Expr>() <= 120);
        assert!(std::mem::size_of::<Stmt>() <= 344);
    }
}
