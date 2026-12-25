//! Native stack budgets for calls into checked serialization code.
//!
//! Checks run in the caller, before the callee's prologue reserves its frame.
//! The budget includes the longest unguarded call segment, the failure helper,
//! and recovery space. A missing frame or an unguarded cycle fails closed.
use super::*;
use crate::collection::{BufferGrowth, CollectionOp};
use crate::hash::HashSet;
use std::sync::{Arc, Mutex};

pub(super) type Requests = Arc<Mutex<HashMap<(FuncId, FuncId), DataId>>>;

const RECOVERY_BYTES: u64 = 65536;

#[derive(Default)]
pub(super) struct Budgets {
    pub requests: Requests,
    protected: HashSet<FuncId>,
    calls: HashMap<FuncId, Vec<Edge>>,
    unbounded: HashMap<FuncId, Unbounded>,
    pub(super) display_names: HashMap<FuncId, Arc<str>>,
    inlined: HashSet<FuncId>,
    provider_entries: HashSet<FuncId>,
    frames: HashMap<FuncId, Option<u64>>,
    tail_arguments: HashMap<FuncId, u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Unbounded {
    function: FuncId,
    reason: &'static str,
}

impl Unbounded {
    fn unavailable_frame(function: FuncId) -> Self {
        Self {
            function,
            reason: "unavailable frame budget",
        }
    }

    fn reject_message(
        self,
        module: &ObjectModule,
        display_names: &HashMap<FuncId, Arc<str>>,
    ) -> String {
        let symbol = module
            .declarations()
            .get_function_decl(self.function)
            .linkage_name(self.function);
        let name = display_names
            .get(&self.function)
            .map(AsRef::as_ref)
            .unwrap_or_else(|| {
                crate::record::method_display(
                    symbol.strip_prefix("__plenty_fn_").unwrap_or(&symbol),
                )
            });
        format!(
            "cannot safely report serialization stack exhaustion: {} in `{name}`",
            self.reason
        )
    }
}

type SegmentBudget = std::result::Result<u64, Unbounded>;

type Adapters<'a> = &'a [(Arc<crate::threading::AllocatorProvider>, bool, FuncId)];

use crate::selected_lists::SelectedLists;

pub(super) struct Providers<'a> {
    pub lists: &'a SelectedLists,
    pub effects: ProviderEffects,
    pub adapters: Adapters<'a>,
    pub system_blocks: bool,
}

impl Budgets {
    pub(super) fn protected_names(ops: &[Op]) -> HashSet<String> {
        let mut names = HashSet::default();
        crate::threading::walk(ops, &mut |op| {
            if let Op::Collection(CollectionOp::SerialStackReady { callee, .. }) = op {
                names.insert(callee.clone());
            }
        });
        names
    }

    pub(super) fn prepare(
        &mut self,
        bodies: &[(String, Arc<[Op]>)],
        functions: &HashMap<String, UserFn>,
        protected: &HashSet<String>,
        box_releasers: &[(Ty, FuncId)],
        providers: Providers<'_>,
    ) {
        if protected.is_empty() {
            return;
        }
        self.protected = protected.iter().map(|name| functions[name].id).collect();
        // FunctionAddress is the sole producer of thin callable values in the
        // typed IR (the same closed-world rule used by threading::check).
        let mut targets: HashMap<String, Vec<String>> = HashMap::default();
        for (_, body) in bodies {
            crate::threading::walk(body, &mut |op| {
                if let Op::FunctionAddress(name, signature) = op {
                    targets
                        .entry(Ty::Callable(signature.clone()).identity_name())
                        .or_default()
                        .push(name.clone());
                }
            });
        }
        for names in targets.values_mut() {
            names.sort();
            names.dedup();
        }
        for (name, body) in bodies {
            let function = &functions[name];
            let mut graph = Graph::new(
                functions,
                box_releasers,
                &targets,
                providers.effects,
                providers.lists,
            );
            graph.system_provider_only = providers.adapters.is_empty();
            if providers.system_blocks {
                graph.bounded_blocks = Some(providers.adapters);
            }
            graph.body(body);
            // Ownership cleanup can call native destructor adapters without an
            // explicit Call op. Include even conservative possible releases.
            for ty in function.locals.iter().chain(&function.sig.outputs) {
                graph.release(ty);
            }
            for (_, ty) in &function.sig.inputs {
                graph.release(ty);
            }
            if let Some(reason) = graph.unbounded {
                self.unbounded.insert(
                    function.id,
                    Unbounded {
                        function: function.id,
                        reason,
                    },
                );
            }
            let arguments = graph
                .arguments
                .max(crate::tail_abi::layout(&function.sig).inputs.len() as u64);
            self.calls.insert(function.id, graph.edges);
            self.tail_arguments.insert(function.id, arguments * 16);
            if function.inline.is_some() || function.inline_body.is_some() {
                self.inlined.insert(function.id);
            }
            if let Some(adapter) = function.callback {
                self.calls.insert(adapter, vec![Edge::direct(function.id)]);
                // A destructor's entry passes one reference. A comparison's may
                // hold the hook's own body, with that body's calls.
                let bytes = if crate::ordering::is_hook(name) {
                    16 * arguments.max(4)
                } else {
                    16
                };
                self.tail_arguments.insert(adapter, bytes);
            }
        }
        // Register the emitted C entry frames separately from their Plenty
        // wrappers. Knowing a frame does not prove the origin of a provider's
        // bootstrap storage or the blocks its release method drops.
        for (provider, allocate, id) in providers.adapters {
            if providers.system_blocks {
                self.provider_entries.insert(*id);
            }
            let wrapper = &functions[if *allocate {
                &provider.allocate
            } else {
                &provider.release
            }];
            self.provider_adapter(
                *id,
                wrapper.id,
                *allocate,
                crate::tail_abi::layout(&wrapper.sig).inputs.len(),
            );
        }
        // These adapters release heap children through the runtime's iterative
        // destruction queue and never call user code (box_release::children).
        for (_, adapter) in box_releasers {
            self.calls.insert(*adapter, Vec::new());
            self.tail_arguments.insert(*adapter, 16);
        }
    }

    fn provider_adapter(
        &mut self,
        adapter: FuncId,
        wrapper: FuncId,
        allocate: bool,
        outgoing: usize,
    ) {
        self.calls.insert(adapter, vec![Edge::direct(wrapper)]);
        self.tail_arguments.insert(
            adapter,
            16 * outgoing.max(super::allocator_providers::native_arguments(allocate)) as u64,
        );
    }

    pub(super) fn frame(&mut self, function: FuncId, bytes: Option<u64>) {
        if !self.protected.is_empty() {
            self.frames.insert(function, bytes);
        }
    }

    fn segment(
        &self,
        function: FuncId,
        active: &mut HashSet<FuncId>,
        memo: &mut HashMap<FuncId, SegmentBudget>,
        failure: bool,
    ) -> SegmentBudget {
        if let Some(cause) = self.unbounded.get(&function) {
            return Err(*cause);
        }
        if let Some(value) = memo.get(&function) {
            return *value;
        }
        let cause = |reason| Unbounded { function, reason };
        if !active.insert(function) {
            return Err(cause("unguarded recursion"));
        }
        let result = (|| {
            let frame = match self.frames.get(&function) {
                Some(frame) => frame.ok_or(Unbounded::unavailable_frame(function))?,
                // Inlined functions' storage is already in their callers'
                // measured frames, but their non-inlined callees still count.
                None if self.inlined.contains(&function) => 0,
                None => return Err(Unbounded::unavailable_frame(function)),
            };
            let mut children = 0;
            for edge in self
                .calls
                .get(&function)
                .ok_or(cause("unavailable call graph"))?
            {
                // A reject bridge cannot re-enter a checked codec: a failing
                // nested check can re-enter rejection again without progress.
                if failure && (edge.guarded || self.protected.contains(&edge.callee)) {
                    return Err(Unbounded {
                        function: edge.callee,
                        reason: "reject path re-enters a checked codec",
                    });
                }
                // An explicit out-of-line call needs the callee's native frame
                // even when other sites inline it.
                if edge.out_of_line && !matches!(self.frames.get(&edge.callee), Some(Some(_))) {
                    return Err(Unbounded::unavailable_frame(edge.callee));
                }
                if !edge.guarded {
                    children = children.max(self.segment(edge.callee, active, memo, failure)?);
                }
            }
            frame
                .checked_add(
                    *self
                        .tail_arguments
                        .get(&function)
                        .ok_or(cause("unavailable argument budget"))?,
                )
                .and_then(|bytes| bytes.checked_add(children))
                .ok_or(cause("stack budget overflows u64"))
        })();
        active.remove(&function);
        memo.insert(function, result);
        result
    }

    pub(super) fn define(&mut self, module: &mut ObjectModule) -> Result<()> {
        // A guard inside a provider is not a finite callback bound. Certify
        // each entire entry segment before allowing a codec to depend on it.
        let mut strict = HashMap::default();
        let opaque: Vec<_> = self
            .provider_entries
            .iter()
            .copied()
            .filter_map(|entry| {
                self.segment(entry, &mut HashSet::default(), &mut strict, true)
                    .err()
                    .map(|cause| (entry, cause))
            })
            .collect();
        self.unbounded.extend(opaque);
        let mut requests: Vec<_> = self
            .requests
            .lock()
            .unwrap()
            .iter()
            .map(|(key, id)| (*key, *id))
            .collect();
        requests.sort_by_key(|(_, id)| id.as_u32());
        let mut memo = HashMap::default();
        let mut failure_memo = HashMap::default();
        for ((callee, failure), id) in requests {
            let failure_bytes = self
                .segment(failure, &mut HashSet::default(), &mut failure_memo, true)
                .map_err(|cause| cause.reject_message(module, &self.display_names))?;
            let required = self
                .segment(callee, &mut HashSet::default(), &mut memo, false)
                .ok()
                .and_then(|target| target.checked_add(failure_bytes))
                .and_then(|bytes| bytes.checked_add(RECOVERY_BYTES))
                .unwrap_or(u64::MAX);
            let mut data = DataDescription::new();
            data.set_align(8);
            data.define(required.to_le_bytes().to_vec().into_boxed_slice());
            module.define_data(id, &data)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Edge {
    callee: FuncId,
    guarded: bool,
    out_of_line: bool,
}

impl Edge {
    fn direct(callee: FuncId) -> Self {
        Self {
            callee,
            guarded: false,
            out_of_line: false,
        }
    }
}

struct Graph<'a> {
    functions: &'a HashMap<String, UserFn>,
    box_releasers: &'a [(Ty, FuncId)],
    targets: &'a HashMap<String, Vec<String>>,
    edges: Vec<Edge>,
    providers: ProviderEffects,
    lists: &'a SelectedLists,
    system_provider_only: bool,
    bounded_blocks: Option<Adapters<'a>>,
    arguments: u64,
    unbounded: Option<&'static str>,
    released: HashSet<(u8, Arc<str>)>,
}

impl<'a> Graph<'a> {
    fn new(
        functions: &'a HashMap<String, UserFn>,
        box_releasers: &'a [(Ty, FuncId)],
        targets: &'a HashMap<String, Vec<String>>,
        providers: ProviderEffects,
        lists: &'a SelectedLists,
    ) -> Self {
        Self {
            functions,
            box_releasers,
            targets,
            providers,
            lists,
            system_provider_only: false,
            bounded_blocks: None,
            edges: Vec::new(),
            arguments: 0,
            unbounded: None,
            released: HashSet::default(),
        }
    }

    fn cannot_bound(&mut self, reason: &'static str) {
        self.unbounded.get_or_insert(reason);
    }

    fn call(&mut self, name: &str, guarded: bool) {
        self.call_with_frame(name, guarded, false);
    }

    fn call_with_frame(&mut self, name: &str, guarded: bool, out_of_line: bool) {
        let Some(target) = self.functions.get(name) else {
            self.cannot_bound("unresolved call target");
            return;
        };
        self.edges.push(Edge {
            callee: target.id,
            guarded,
            out_of_line,
        });
        self.arguments = self
            .arguments
            .max(crate::tail_abi::layout(&target.sig).inputs.len() as u64);
        // A returned temporary can be released before it ever reaches a local.
        for output in &target.sig.outputs {
            self.release(output);
        }
    }

    /// Recognize the frontend's exact guard/check pair, not a global target
    /// name. Another call to the same function can still be unguarded.
    fn checked_call<'b>(check: &'b Op, branch: &'b Op) -> Option<(&'b str, &'b [Op])> {
        let Op::Collection(CollectionOp::SerialStackReady { callee, failure }) = check else {
            return None;
        };
        let Op::If {
            then,
            elifs,
            otherwise,
        } = branch
        else {
            return None;
        };
        if !elifs.is_empty()
            || !otherwise
                .iter()
                .any(|op| matches!(op, Op::Call(name) if name == failure))
        {
            return None;
        }
        let (last, prefix) = then.split_last()?;
        if !matches!(last, Op::Call(name) | Op::TailCall(name) if name == callee)
            || !prefix
                .iter()
                .all(|op| matches!(op, Op::ForwardsReferences | Op::Passes(_) | Op::Forwards(_)))
        {
            return None;
        }
        Some((callee, otherwise))
    }

    fn body(&mut self, ops: &[Op]) {
        let mut index = 0;
        while index < ops.len() {
            let op = &ops[index];
            if let Some(branch) = ops.get(index + 1)
                && let Some((callee, otherwise)) = Self::checked_call(op, branch)
            {
                self.call(callee, true);
                self.body(otherwise);
                index += 2;
                continue;
            }
            index += 1;
            match op {
                Op::Call(name) | Op::TailCall(name) => self.call(name, false),
                Op::ClosureCall(closure) => self.call(&closure.name, false),
                // Runtime callback adapters and erased targets need their own
                // measured graph before they can be accepted in a checked
                // segment. Conservatively reject rather than omit an edge.
                Op::CallIndirect(signature) | Op::TailCallIndirect(signature) => {
                    match self
                        .targets
                        .get(&Ty::Callable(signature.clone()).identity_name())
                    {
                        Some(names) if !names.is_empty() => {
                            for name in names {
                                self.call(name, false);
                            }
                        }
                        _ => self.cannot_bound("unknown callback target for indirect call"),
                    }
                }
                // Without any emitted registration adapter the only retained
                // allocator is the native system handle. These specific ops
                // have no edge back into Plenty in that closed world.
                Op::Thread(crate::threading::ThreadOp::AllocatorUse) => {} // Static effect marker; emits no code.
                Op::ForeignCall { .. }
                    if self.system_provider_only
                        && matches!(
                            crate::foreign::allocator_opcode(op),
                            Some(
                                crate::collection_opcodes::ALLOCATOR_SQLITE_TEXT
                                    | crate::collection_opcodes::ALLOCATOR_RELEASE
                            )
                        ) => {}
                Op::ForeignCall { declaration, .. } if self.bounded_blocks.is_some() => {
                    use crate::collection_opcodes::*;
                    match crate::foreign::allocator_opcode(op) {
                        Some(
                            ALLOCATOR_BLOCK_LEN
                            | ALLOCATOR_BLOCK_ALIGNMENT
                            | ALLOCATOR_BLOCK_RELEASE,
                        ) => {}
                        Some(ALLOCATOR_RELEASE) => self.provider_cleanup(false, false),
                        Some(ALLOCATOR_SQLITE_TEXT) => self.provider_cleanup(true, true),
                        _ if matches!(&declaration.target, crate::foreign::Target::Intrinsic(i) if matches!(&**i, crate::foreign::Intrinsic::AllocatorBlockTake)) =>
                            {}
                        _ => self.cannot_bound("unknown callback in foreign call"),
                    }
                }
                Op::BoxedCallableCall(..) => {
                    self.cannot_bound("unknown callback in boxed callable call")
                }
                Op::ProtocolBoxCall(..) => {
                    self.cannot_bound("unknown callback in boxed protocol call")
                }
                Op::Next(_) => self.cannot_bound("unknown callback advancing an iterator"),
                Op::ForeignCall { .. } => self.cannot_bound("unknown callback in foreign call"),
                Op::Thread(_) => self.cannot_bound("unknown callback in thread operation"),
                Op::Executor(_) => self.cannot_bound("unknown callback in executor operation"),
                Op::Assumed(inner) | Op::Proved(inner, _) => self.body(std::slice::from_ref(inner)),
                // Each nested definition is analyzed independently in prepare.
                Op::DefineFn(..) => {}
                Op::Match(arms) => {
                    for arm in arms.iter() {
                        self.body(&arm.body);
                    }
                }
                Op::Loop { condition, body } => {
                    self.body(condition);
                    self.body(body);
                }
                Op::If {
                    then,
                    elifs,
                    otherwise,
                } => {
                    self.body(then);
                    for arm in elifs.iter() {
                        self.body(&arm.condition);
                        self.body(&arm.body);
                    }
                    self.body(otherwise);
                }
                Op::Try {
                    source,
                    target,
                    cleanup,
                } => {
                    self.release(&Ty::Enum((**source).clone()));
                    self.release(&Ty::Enum((**target).clone()));
                    self.body(cleanup);
                }
                Op::CheckedArith { cleanup, .. } => self.body(cleanup),
                Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => self.body(body),
                // These operations materialize an owned temporary, or release the
                // old value of a borrowed place without storing it in a local.
                Op::ReadRef(ty) | Op::WriteRef(ty) | Op::ReplaceRef(ty)
                    if may_own_selected_storage(ty, self.providers) =>
                {
                    if self.bounded_blocks.is_some()
                        && super::serial_origins::bounded_owner_tree(ty)
                    {
                        self.release(ty);
                    } else {
                        self.cannot_bound(
                            "unknown callback releasing selected storage through a reference",
                        );
                    }
                }
                Op::Collection(CollectionOp::Selected(selected))
                    if self.bounded_blocks.is_some()
                        && selected.opcode
                            == crate::collection_opcodes::ALLOCATOR_SQLITE_MESSAGE =>
                {
                    self.provider_cleanup(true, true)
                }
                Op::Box(crate::boxed::BoxOp::Selected(_))
                | Op::Collection(CollectionOp::Selected(_))
                    if !self.system_provider_only =>
                {
                    self.cannot_bound("unknown allocator callback constructing selected storage");
                }
                Op::Collection(collection) => {
                    let destination = self.lists.destination(collection);
                    if let Some(dest) = &destination
                        && dest.reserved_row
                    {
                        use crate::list_destination::Action;
                        match dest.action {
                            Action::Grow | Action::Read(_) => {
                                if dest.may_be_selected && !self.system_provider_only {
                                    if self.bounded_blocks.is_some() {
                                        self.provider_cleanup(true, true);
                                    } else {
                                        self.cannot_bound("unknown allocator callback growing selected row storage");
                                    }
                                }
                                continue;
                            }
                            Action::Abort(element) => {
                                self.release(element);
                                continue;
                            }
                            Action::Slot => {} // normal operand/result cleanup below
                        }
                    }
                    if let Some(method) = collection.bytes_view_method() {
                        // byte_views::lower_bytes_view may emit a cold get/set call.
                        self.call_with_frame(&method, false, true);
                    }
                    let (inputs, output) = collection.signature();
                    // Reordering a row is not growth. Account for releasing
                    // operands and their fields below, even for non-growing ops.
                    if self.bounded_blocks.is_some()
                        && destination.is_some_and(|d| {
                            d.action == crate::list_destination::Action::Grow && d.may_be_selected
                        })
                        && matches!(inputs.first(), Some(Ty::List(t)) if super::serial_origins::bounded_list_element(t))
                    {
                        self.provider_cleanup(true, true);
                    }
                    let provider_growth = match collection.buffer_growth() {
                        Some(BufferGrowth::Bytes) => self.providers.bytes,
                        Some(BufferGrowth::Columns) => self.providers.clists,
                        None => false,
                    };
                    if provider_growth
                        || matches!(
                            collection,
                            CollectionOp::ListSortBy(_) | CollectionOp::Formatted(_)
                        )
                    {
                        self.cannot_bound("unknown callback in collection operation");
                    }
                    if let Some(ty) = collection.compared() {
                        self.comparison(ty);
                    }
                    for ty in inputs {
                        self.release(&ty);
                    }
                    self.release(&output);
                }
                Op::Class(operation) => {
                    if let Some((inputs, output)) = operation.signature() {
                        for ty in inputs {
                            self.release(&ty);
                        }
                        self.release(&output);
                    }
                }
                Op::Enum(operation) => {
                    if let Some((inputs, output)) = operation.signature() {
                        for ty in inputs {
                            self.release(&ty);
                        }
                        self.release(&output);
                    }
                }
                Op::Box(operation) => {
                    let (inputs, output) = operation.signature();
                    for ty in inputs {
                        self.release(&ty);
                    }
                    self.release(&output);
                }
                Op::ClosureNew(closure) => self.release(&Ty::Closure(closure.clone())),
                _ => {}
            }
        }
    }

    fn provider_cleanup(&mut self, allocate: bool, release: bool) {
        for (provider, alloc, id) in self.bounded_blocks.unwrap() {
            if (*alloc && allocate) || (!*alloc && release) {
                self.edges.push(Edge::direct(*id));
            }
            // Both a final handle and a last text owner may destroy boxed state.
            if !*alloc {
                self.release(&Ty::Box(Ty::arc(provider.state.clone())));
            }
        }
    }

    /// Include every `__cmp__` that comparing values of `ty` can call. The
    /// runtime's own recursion over nested values is bounded by the type.
    fn comparison(&mut self, ty: &Ty) {
        let mut names = Vec::new();
        crate::ordering::hooks(ty, &mut |name| names.push(name.to_owned()));
        for name in names {
            match self.functions.get(&name).and_then(|f| f.callback) {
                Some(callee) => self.edges.push(Edge::direct(callee)),
                None => self.cannot_bound("unknown comparison callback"),
            }
        }
    }

    /// Include possible user-code releases and their compiler-generated entry
    /// frames. The runtime drains heap children iteratively, so distinct
    /// children share the maximum callback budget rather than nesting it.
    fn release(&mut self, ty: &Ty) {
        match ty {
            Ty::Ref(..) | Ty::View(..) => {}
            Ty::SqliteHandle if self.providers.sqlite && self.bounded_blocks.is_some() => {
                // A statement or transaction can return its grant, then
                // release the connection. Those callbacks run in sequence.
                self.provider_cleanup(false, true)
            }
            Ty::ByteStorage if self.providers.bytes && self.bounded_blocks.is_some() => {
                self.provider_cleanup(false, true)
            }
            Ty::List(t)
                if self.lists.contains(ty)
                    && super::serial_origins::bounded_list_element(t)
                    && self.bounded_blocks.is_some() =>
            {
                self.provider_cleanup(false, true);
                self.release(t);
            }
            Ty::Str if self.providers.text && self.bounded_blocks.is_some() => {
                self.provider_cleanup(false, true)
            }
            Ty::Class(class) => {
                if !self.released.insert((0, class.name.clone())) {
                    return;
                }
                let Some(definition) = class.try_get() else {
                    self.cannot_bound("unavailable class definition for cleanup");
                    return;
                };
                if let Some(name) = &definition.destructor {
                    match self.functions.get(name).and_then(|f| f.callback) {
                        Some(callee) => self.edges.push(Edge::direct(callee)),
                        None => self.cannot_bound("unknown destructor callback"),
                    }
                }
                for (_, field) in &definition.fields {
                    self.release(field);
                }
            }
            Ty::Enum(sum) => {
                if !self.released.insert((1, sum.name.clone())) {
                    return;
                }
                let Some(definition) = sum.try_get() else {
                    self.cannot_bound("unavailable enum definition for cleanup");
                    return;
                };
                for variant in &definition.variants {
                    for field in &variant.fields {
                        self.release(field);
                    }
                }
            }
            Ty::Box(_) | Ty::Shared(_) if self.providers.boxes => {
                self.cannot_bound("unknown allocator callback releasing selected box storage")
            }
            Ty::Box(content) => {
                if let Some((_, callee)) =
                    self.box_releasers.iter().find(|(ty, _)| ty == &**content)
                {
                    self.edges.push(Edge::direct(*callee));
                }
                self.release(content);
            }
            Ty::Clist(_) if self.providers.clists => {
                self.cannot_bound("unknown allocator callback releasing columnar storage")
            }
            Ty::List(content) | Ty::Set(content) | Ty::Shared(content) | Ty::Clist(content) => {
                self.release(content)
            }
            Ty::Dict(key, value) => {
                self.release(key);
                self.release(value);
            }
            Ty::Closure(closure) => {
                for (_, field) in &closure.captures {
                    self.release(field);
                }
            }
            _ if ty.release_runs_code(self.providers) => {
                self.cannot_bound("unknown callback releasing an owned value")
            }
            _ => {}
        }
    }
}

/// Follow ownership, not loans: a reference field cannot destroy its referent.
#[expect(
    clippy::mutable_key_type,
    reason = "type identity excludes definition cells"
)]
fn may_own_selected_storage(ty: &Ty, providers: ProviderEffects) -> bool {
    if !providers.any() || !ty.managed() {
        return false;
    }
    let mut pending = vec![ty.clone()];
    let mut seen = HashSet::default();
    while let Some(ty) = pending.pop() {
        match &ty {
            // An erased owning payload can hide the buffer from a type walk.
            Ty::ByteStorage if providers.bytes => return true,
            Ty::SqliteHandle if providers.sqlite => return true,
            Ty::Str if providers.text => return true,
            Ty::Clist(_) if providers.clists => return true,
            Ty::Box(_) | Ty::Shared(_) if providers.boxes => return true,
            Ty::BoxedCallable(..) | Ty::BoxedProtocol(_) => return true,
            Ty::Class(t) if t.try_get().is_none() => return true,
            Ty::Enum(t) if t.try_get().is_none() => return true,
            _ if ty.managed() && seen.insert(ty.clone()) => {
                crate::threading::contained(&ty, &mut pending);
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod selected_bytes_tests;
#[cfg(test)]
mod selected_clist_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Budgets, FuncId, FuncId) {
        let a = FuncId::from_u32(0);
        let b = FuncId::from_u32(1);
        let mut budgets = Budgets::default();
        budgets.protected.insert(a);
        budgets.frames.extend([(a, Some(100)), (b, Some(200))]);
        budgets.tail_arguments.extend([(a, 16), (b, 32)]);
        budgets.calls.extend([
            (a, vec![Edge::direct(b)]),
            (
                b,
                vec![Edge {
                    callee: a,
                    guarded: true,
                    out_of_line: false,
                }],
            ),
        ]);
        (budgets, a, b)
    }

    #[test]
    fn provider_entries_include_adapter_wrapper_and_argument_space_and_reject_cycles() {
        for (allocate, outgoing, arg_bytes) in [(true, 2, 64), (false, 5, 80)] {
            let (mut budgets, wrapper, child) = sample();
            let adapter = FuncId::from_u32(2);
            budgets.provider_adapter(adapter, wrapper, allocate, outgoing);
            let segment = |b: &Budgets| {
                b.segment(
                    adapter,
                    &mut HashSet::default(),
                    &mut HashMap::default(),
                    false,
                )
            };
            assert_eq!(
                segment(&budgets),
                Err(Unbounded::unavailable_frame(adapter))
            );
            budgets.frame(adapter, Some(80));
            assert_eq!(segment(&budgets), Ok(80 + arg_bytes + 348));
            budgets.calls.insert(child, vec![Edge::direct(adapter)]);
            assert_eq!(
                segment(&budgets),
                Err(Unbounded {
                    function: adapter,
                    reason: "unguarded recursion"
                })
            );
        }
    }

    #[test]
    fn only_verified_callsite_edges_stop_recursion() {
        let (mut budgets, a, b) = sample();
        assert_eq!(
            budgets.segment(a, &mut HashSet::default(), &mut HashMap::default(), false),
            Ok(348)
        );
        // Same protected target, but a call without its own check. A global
        // protected-name cut would incorrectly accept this recursive graph.
        budgets.calls.get_mut(&b).unwrap().push(Edge::direct(a));
        assert_eq!(
            budgets.segment(a, &mut HashSet::default(), &mut HashMap::default(), false),
            Err(Unbounded {
                function: a,
                reason: "unguarded recursion"
            })
        );
    }

    #[test]
    fn rejection_cannot_reenter_checked_code_even_through_a_guard() {
        let (mut budgets, a, b) = sample();
        assert_eq!(
            budgets.segment(b, &mut HashSet::default(), &mut HashMap::default(), true),
            Err(Unbounded {
                function: a,
                reason: "reject path re-enters a checked codec"
            })
        );
        budgets.calls.get_mut(&b).unwrap()[0].guarded = false;
        assert_eq!(
            budgets.segment(b, &mut HashSet::default(), &mut HashMap::default(), true),
            Err(Unbounded {
                function: a,
                reason: "reject path re-enters a checked codec"
            })
        );
    }

    #[test]
    fn missing_frames_unknown_callbacks_and_inlining_are_conservative() {
        let (mut budgets, a, b) = sample();
        budgets.frames.remove(&b);
        assert_eq!(
            budgets.segment(a, &mut HashSet::default(), &mut HashMap::default(), false),
            Err(Unbounded::unavailable_frame(b))
        );
        budgets.inlined.insert(b);
        assert_eq!(
            budgets.segment(a, &mut HashSet::default(), &mut HashMap::default(), false),
            Ok(148)
        );
        let unknown = Unbounded {
            function: b,
            reason: "unknown callback",
        };
        budgets.unbounded.insert(b, unknown);
        assert_eq!(
            budgets.segment(a, &mut HashSet::default(), &mut HashMap::default(), false),
            Err(unknown)
        );
        assert_eq!(
            budgets.segment(a, &mut HashSet::default(), &mut HashMap::default(), true),
            Err(unknown)
        );
    }

    #[test]
    fn guard_recognition_requires_the_matching_adjacent_check_and_exact_call() {
        let check = Op::Collection(CollectionOp::SerialStackReady {
            callee: "codec".into(),
            failure: "reject".into(),
        });
        let branch = |then: Vec<Op>, otherwise: Vec<Op>| Op::If {
            then: then.into(),
            elifs: Arc::from([]),
            otherwise: otherwise.into(),
        };
        let good = branch(
            vec![Op::ForwardsReferences, Op::Call("codec".into())],
            vec![Op::Call("reject".into())],
        );
        assert!(Graph::checked_call(&check, &good).is_some());
        let wrong_target = branch(
            vec![Op::Call("other".into())],
            vec![Op::Call("reject".into())],
        );
        assert!(Graph::checked_call(&check, &wrong_target).is_none());
        let unchecked_work = branch(
            vec![Op::Call("other".into()), Op::Call("codec".into())],
            vec![Op::Call("reject".into())],
        );
        assert!(Graph::checked_call(&check, &unchecked_work).is_none());
        let wrong_rejection = branch(
            vec![Op::Call("codec".into())],
            vec![Op::Call("other".into())],
        );
        assert!(Graph::checked_call(&check, &wrong_rejection).is_none());
    }

    fn test_function(id: FuncId, signature: Arc<FnSig>) -> UserFn {
        UserFn {
            inline: None,
            inline_body: None,
            inline_native_calls: false,
            column_predicate: None,
            mask_select: None,
            standard_library: false,
            callback: None,
            generator: None,
            resume: None,
            frame_mask: None,
            id,
            sig: signature,
            locals: Arc::from([]),
            source: None,
            preserves_caller: false,
            reads_no_caller: false,
            names_caller_in_sites: false,
        }
    }

    #[test]
    fn byte_view_fallback_requires_its_out_of_line_frame() {
        let lists = SelectedLists::default();
        let bytes = Ty::Class(
            Arc::new(crate::nominal::Types::default()).class(crate::frontend::BYTES_CLASS),
        );
        for (op, method) in [
            (CollectionOp::BytesGetView(bytes.clone()), "get"),
            (CollectionOp::BytesSetView(bytes.clone()), "set"),
        ] {
            let caller = FuncId::from_u32(0);
            let callee = FuncId::from_u32(1);
            let (mut inputs, output) = op.signature();
            inputs.truncate(inputs.len() - 2); // cached length and rows aren't method arguments
            let signature = Arc::new(FnSig {
                inputs: inputs
                    .into_iter()
                    .enumerate()
                    .map(|(i, t)| (i.to_string(), t))
                    .collect(),
                outputs: vec![output],
            });
            let functions = HashMap::from_iter([(
                crate::record::method(crate::frontend::BYTES_CLASS, method),
                test_function(callee, signature),
            )]);
            let targets = HashMap::default();
            let mut graph = Graph::new(
                &functions,
                &[],
                &targets,
                ProviderEffects::default(),
                &lists,
            );
            graph.body(&[Op::Collection(op)]);
            assert!(graph.unbounded.is_none());
            let mut budgets = Budgets::default();
            budgets
                .calls
                .extend([(caller, graph.edges), (callee, vec![])]);
            budgets
                .tail_arguments
                .extend([(caller, 16 * graph.arguments), (callee, 0)]);
            budgets.frames.insert(caller, Some(64));
            budgets.inlined.insert(callee);
            let budget = |b: &Budgets| {
                b.segment(
                    caller,
                    &mut HashSet::default(),
                    &mut HashMap::default(),
                    true,
                )
            };
            assert_eq!(budget(&budgets), Err(Unbounded::unavailable_frame(callee)));
            budgets.frames.insert(callee, Some(96));
            assert_eq!(budget(&budgets), Ok(64 + 16 * graph.arguments + 96));
        }
    }

    #[test]
    fn widened_call_budget_includes_the_hidden_inline_result_argument() {
        let lists = SelectedLists::default();
        let signature = Arc::new(FnSig {
            inputs: (0..7).map(|i| (format!("arg{i}"), Ty::I64)).collect(),
            outputs: vec![crate::sum::tuple(vec![Ty::I64, Ty::I64, Ty::I64])],
        });
        let native_arguments = user_fn_signature(&signature).params.len() as u64;
        let callable = Arc::new(crate::op::CallableSig::from_function(&signature));
        assert_eq!(native_arguments, 8);
        let functions = HashMap::from_iter([(
            "callee".into(),
            test_function(FuncId::from_u32(0), signature),
        )]);
        let targets = HashMap::default();
        let mut graph = Graph::new(
            &functions,
            &[],
            &targets,
            ProviderEffects::default(),
            &lists,
        );
        graph.call("callee", false);
        assert_eq!(graph.arguments, native_arguments);
        let identity = Ty::Callable(callable.clone()).identity_name();
        let targets = HashMap::from_iter([(identity.clone(), vec!["callee".into()])]);
        let mut graph = Graph::new(
            &functions,
            &[],
            &targets,
            ProviderEffects::default(),
            &lists,
        );
        graph.body(&[Op::CallIndirect(callable.clone())]);
        assert!(graph.unbounded.is_none());
        assert_eq!(graph.arguments, native_arguments);
        assert_eq!(graph.edges.len(), 1);
        assert_eq!(graph.edges[0].callee, FuncId::from_u32(0));
        // All matching targets must be inspected; a safe first target cannot
        // hide an unavailable or recursive target with the same signature.
        let targets = HashMap::from_iter([(identity, vec!["callee".into(), "missing".into()])]);
        let mut graph = Graph::new(
            &functions,
            &[],
            &targets,
            ProviderEffects::default(),
            &lists,
        );
        graph.body(&[Op::CallIndirect(callable)]);
        assert!(graph.unbounded.is_some());
    }

    #[test]
    fn selected_sqlite_text_and_handle_release_require_system_only_for_a_known_budget() {
        let lists = SelectedLists::default();
        use crate::collection_opcodes::{ALLOCATOR_RELEASE, ALLOCATOR_SQLITE_TEXT};
        use crate::foreign::{Declaration, Intrinsic, Target};

        let functions = HashMap::default();
        let targets = HashMap::default();
        for opcode in [ALLOCATOR_SQLITE_TEXT, ALLOCATOR_RELEASE] {
            // Exercise the intrinsic alone, without a rejection bridge that
            // could independently make the checked segment unbudgetable.
            let op = Op::ForeignCall {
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
            };
            for system_only in [false, true] {
                let mut graph = Graph::new(
                    &functions,
                    &[],
                    &targets,
                    ProviderEffects::default(),
                    &lists,
                );
                graph.system_provider_only = system_only;
                graph.body(std::slice::from_ref(&op));
                assert_eq!(
                    graph.unbounded.is_some(),
                    !system_only,
                    "opcode {opcode}, system_only={system_only}"
                );
            }
        }
    }

    #[test]
    fn runtime_callback_operations_fail_closed() {
        let lists = SelectedLists::default();
        let functions = HashMap::default();
        let targets = HashMap::default();
        let mut graph = Graph::new(
            &functions,
            &[],
            &targets,
            ProviderEffects::default(),
            &lists,
        );
        graph.body(&[Op::Next(0)]);
        assert_eq!(
            graph.unbounded,
            Some("unknown callback advancing an iterator")
        );
        let mut graph = Graph::new(
            &functions,
            &[],
            &targets,
            ProviderEffects::default(),
            &lists,
        );
        graph.body(&[Op::CallIndirect(Arc::new(crate::op::CallableSig::new(
            vec![],
            None,
        )))]);
        assert_eq!(
            graph.unbounded,
            Some("unknown callback target for indirect call")
        );
    }
}
