//! Synchronous execution edges for actor turns and library effect contracts.
use super::{CallableTargets, describe, function_references, walk, walk_sited_prefixes};
use crate::collection::CollectionOp;
use crate::diagnostic::{Diagnostic, Position};
use crate::hash::{HashMap, HashSet};
use crate::op::{CompiledFn, Op, Ty};
use crate::ownership::Site;
use std::cell::OnceCell;
use std::collections::VecDeque;

struct Function<'a> {
    body: &'a CompiledFn,
    summary: OnceCell<Summary>,
}

#[derive(Default)]
struct Summary {
    edges: Vec<Edge>,
    reason: Option<(String, Option<Site>)>,
}

#[derive(Clone)]
struct Edge {
    target: String,
    site: Option<Site>,
    possible: bool,
}

impl Summary {
    fn call(&mut self, target: &str, site: Option<Site>, possible: bool) {
        self.edges.push(Edge {
            target: target.into(),
            site,
            possible,
        });
    }

    fn indirect(&mut self, targets: Option<&[String]>, site: Option<Site>, kind: &str) {
        match targets {
            Some(targets) if !targets.is_empty() => {
                for target in targets {
                    self.call(target, site, true);
                }
            }
            _ => {
                self.reason = Some((
                    format!("unknown target of indirect Plenty call ({kind})"),
                    site,
                ))
            }
        }
    }
}

pub(crate) struct Graph<'a> {
    functions: HashMap<&'a str, Function<'a>>,
    names: HashMap<&'a str, &'a CompiledFn>,
    thin: CallableTargets,
    erased: HashMap<String, Vec<String>>,
    /// The possible concrete payload types whose drop glue an erased owner calls.
    payloads: HashMap<String, Vec<Ty>>,
}

impl<'a> Graph<'a> {
    pub(crate) fn new(ops: &'a [Op]) -> Self {
        let mut names = HashMap::default();
        let mut addresses = Vec::new();
        let mut erased: HashMap<String, Vec<String>> = HashMap::default();
        let mut payloads: HashMap<String, Vec<Ty>> = HashMap::default();
        walk(ops, &mut |op| match op {
            Op::DefineFn(name, f) => {
                names.insert(name.as_str(), f.as_ref());
            }
            Op::FunctionAddress(name, sig) => addresses.push((name.as_str(), sig)),
            Op::BoxedCallableNew(source, adapter, sig, mode) => {
                let key = Ty::BoxedCallable(sig.clone(), *mode).identity_name();
                payloads
                    .entry(key.clone())
                    .or_default()
                    .push((**source).clone());
                erased.entry(key).or_default().push(adapter.clone());
            }
            Op::ProtocolBoxNew(source, adapters, protocol) => {
                payloads
                    .entry(Ty::BoxedProtocol(protocol.clone()).identity_name())
                    .or_default()
                    .push((**source).clone());
                for (i, adapter) in adapters.iter().enumerate() {
                    erased
                        .entry(format!("{}#{i}", protocol.identity_name()))
                        .or_default()
                        .push(adapter.clone());
                }
            }
            _ => {}
        });
        let functions = names
            .iter()
            .map(|(&n, &body)| {
                (
                    n,
                    Function {
                        body,
                        summary: OnceCell::new(),
                    },
                )
            })
            .collect();
        Self {
            functions,
            names,
            thin: CallableTargets::new(addresses),
            erased,
            payloads,
        }
    }

    /// Reuse implicit execution edges (including temporary cleanup) when
    /// checking a specialized actor callback for permission to run on a worker.
    pub(super) fn enqueue_callees(&self, name: &str, queue: &mut Vec<String>) {
        if let Some(function) = self.functions.get(name) {
            let summary = function
                .summary
                .get_or_init(|| self.summarize(function.body));
            queue.extend(summary.edges.iter().map(|edge| edge.target.clone()));
        }
    }

    /// Keep a predecessor for each visited body. Cycles cost one visit and
    /// the first failure has a shortest call chain from this root.
    pub(super) fn failure(&self, root: &str) -> Option<Diagnostic> {
        let mut queue = VecDeque::from([root]);
        let mut callers: HashMap<&str, Option<(&str, &Edge)>> = HashMap::default();
        callers.insert(root, None);
        while let Some(name) = queue.pop_front() {
            let function = self.functions.get(name);
            let summary = function.map(|f| f.summary.get_or_init(|| self.summarize(f.body)));
            let failure = match summary {
                None => Some((format!("unavailable function `{name}`"), None)),
                Some(s) => s.reason.clone(),
            };
            if let Some((why, site)) = failure {
                let mut chain = vec![(name, site, false)];
                let mut at = name;
                while let Some(Some((parent, edge))) = callers.get(at) {
                    chain.last_mut().unwrap().2 = edge.possible;
                    chain.push((parent, edge.site, false));
                    at = parent;
                }
                chain.reverse();
                let mut first = None;
                let path = chain
                    .iter()
                    .map(|&(n, s, possible)| {
                        let mut label = describe(n, &self.names);
                        if possible {
                            label = format!("possible target {label}");
                        }
                        if let Some(f) = self.names.get(n)
                            && let Some(p) = position(f, s)
                        {
                            if !f.origins.standard_library && first.is_none() {
                                first = Some(p.clone());
                            }
                            label.push_str(&format!(" ({p})"));
                        }
                        label
                    })
                    .collect::<Vec<_>>()
                    .join(" -> ");
                return Some(Diagnostic::new(
                    first.or_else(|| function.and_then(|f| position(f.body, site))),
                    format!("actor callback may block its stage: {path}: {why}"),
                ));
            }
            for edge in &summary.unwrap().edges {
                let target = edge.target.as_str();
                if let std::collections::hash_map::Entry::Vacant(slot) = callers.entry(target) {
                    slot.insert(Some((name, edge)));
                    queue.push_back(target);
                }
            }
        }
        None
    }

    fn summarize(&self, f: &CompiledFn) -> Summary {
        let mut result = Summary::default();
        let slots: Vec<_> = f
            .sig
            .inputs
            .iter()
            .map(|(_, ty)| ty)
            .chain(f.locals.iter())
            .collect();
        let bindings = OnceCell::new();
        let mut owned = Vec::new();
        for (i, &ty) in slots.iter().enumerate() {
            if matches!(ty, Ty::Generator(_))
                && let Some(Some(Op::Call(n))) = bindings
                    .get_or_init(|| fixed_initializers(f))
                    .get(&(i as u8))
                && self
                    .names
                    .get(n.as_str())
                    .is_some_and(|callee| callee.generator.is_some())
            {
                // The constructor accounts for captured arguments; a next
                // edge accounts for body locals if the frame is ever resumed.
                continue;
            }
            owned.push(ty.clone());
        }
        walk_sited_prefixes(&f.body, &mut |op, prefix, site| {
            if result.reason.is_some() {
                return;
            }
            // A temporary can be dropped on the operand stack (including on
            // an error return) without ever being assigned to a named local.
            match op {
                Op::Class(c) => owned.extend(c.signature().map(|(_, output)| output)),
                Op::Enum(e) => owned.extend(e.signature().map(|(_, output)| output)),
                Op::Box(b) => owned.push(b.signature().1),
                Op::Collection(c) => owned.push(c.signature().1),
                // Reading through a borrow leaves the referent owned by its caller.
                Op::WriteRef(ty) | Op::ReplaceRef(ty) => owned.push(ty.clone()),
                Op::ClosureCall(t) => owned.extend(t.signature.output.iter().cloned()),
                Op::ProtocolBoxCall(p, i) => {
                    if let Some(method) = p.methods.get(*i) {
                        owned.extend(method.signature.output.iter().cloned());
                    }
                }
                _ => {}
            }
            match op {
                Op::CallIndirect(sig) | Op::TailCallIndirect(sig) => {
                    let known = bindings.get_or_init(|| fixed_initializers(f));
                    if let Some(name) = thin_operand(prefix, sig.inputs.len(), known) {
                        result.call(name, site, false);
                    } else {
                        result.indirect(self.thin.names(sig), site, "function pointer");
                    }
                    owned.extend(sig.output.iter().cloned());
                }
                Op::BoxedCallableCall(sig, mode) => {
                    let key = Ty::BoxedCallable(sig.clone(), *mode).identity_name();
                    result.indirect(
                        self.erased.get(&key).map(Vec::as_slice),
                        site,
                        "boxed callable",
                    );
                    owned.extend(sig.output.iter().cloned());
                }
                Op::ProtocolBoxCall(protocol, i) => {
                    let key = format!("{}#{i}", protocol.identity_name());
                    result.indirect(
                        self.erased.get(&key).map(Vec::as_slice),
                        site,
                        "boxed protocol method",
                    );
                }
                // ParallelOperations holds only the private directory mutex, across
                // bounded reservation/publication. Deep copy and rollback run
                // outside both critical sections. All calls still get checked.
                Op::Mutex(crate::mutex::MutexOp::Lock(guard))
                    if f.origins.standard_library
                        && matches!(f.sig.inputs.first(), Some((_, Ty::Ref(inner, _)))
                            if matches!(inner.as_ref(), Ty::Class(c) if c.name.starts_with("std.actor.ParallelOperations[")))
                        && matches!(slots.get(*guard as usize), Some(Ty::Ref(ty, _))
                            if crate::mutex::class(ty).is_some_and(|mutex|
                                matches!(crate::mutex::element(mutex), Ty::Class(c)
                                    if c.name.starts_with("std.actor.ParallelDirectory[")))) => {}
                Op::Collection(CollectionOp::Next(ty)) => resume(ty, site, &mut result),
                Op::Next(slot) => {
                    if let Some(ty) = slots.get(*slot as usize) {
                        resume(ty, site, &mut result);
                    }
                }
                Op::ClosureCall(t) if t.name.is_empty() => result.indirect(None, site, "closure"),
                // Constructing a callable, arming cleanup and handing a job to
                // another thread do not themselves run those bodies here.
                Op::FunctionAddress(..)
                | Op::ClosureNew(_)
                | Op::BoxedCallableNew(..)
                | Op::ProtocolBoxNew(..)
                | Op::Thread(
                    super::ThreadOp::BlockingDecode(_)
                    | super::ThreadOp::BlockingFormat(_)
                    | super::ThreadOp::BlockingEntry(..)
                    | super::ThreadOp::BlockingCode(..)
                    | super::ThreadOp::Start(..),
                )
                | Op::Class(crate::record::ClassOp::ArmDrop(_)) => {}
                Op::Call(n) | Op::TailCall(n) => {
                    if let Some(callee) = self.names.get(n.as_str()) {
                        if callee.generator.is_some() {
                            // generator_init copies only arguments. Scratch and
                            // body locals do not own anything before first next.
                            owned.extend(callee.sig.inputs.iter().map(|(_, ty)| ty.clone()));
                            return;
                        }
                        owned.extend(callee.sig.outputs.iter().cloned());
                    }
                    result.call(n, site, false);
                }
                _ => {
                    if let Some(why) = crate::effects::actor_blocking(op) {
                        result.reason = Some((why, site));
                    } else if !matches!(op, Op::Executor(_)) {
                        function_references(op, &mut |n| result.call(n, site, false));
                    }
                }
            }
        });
        if result.reason.is_none() {
            self.cleanup(owned, &mut result);
        }
        result
    }

    /// Native handle destroy adapters and local scope cleanup both recursively
    /// release the owned fields. A reference never releases its referent.
    fn cleanup(&self, mut pending: Vec<Ty>, result: &mut Summary) {
        let mut seen = HashSet::default();
        while let Some(ty) = pending.pop() {
            if !ty.managed() || !seen.insert(ty.identity_name()) {
                continue;
            }
            match &ty {
                Ty::Class(c) => {
                    if let Some(n) = &c.get().destructor {
                        result.call(n, None, false);
                    }
                }
                Ty::SqliteHandle => {
                    result.reason = Some((
                        "dropping a SQLite handle may wait in close, finalize or rollback".into(),
                        None,
                    ));
                    return;
                }
                Ty::Executor => {
                    result.reason = Some((
                        "dropping an owned executor waits for its workers".into(),
                        None,
                    ));
                    return;
                }
                Ty::BoxedCallable(..) | Ty::BoxedProtocol(_) => {
                    if let Some(types) = self.payloads.get(&ty.identity_name()) {
                        pending.extend(types.iter().cloned());
                    } else {
                        result.reason =
                            Some((format!("unknown cleanup target for erased {ty}"), None));
                        return;
                    }
                }
                Ty::Ref(..) | Ty::View(..) => continue,
                _ => {}
            }
            super::contained(&ty, &mut pending);
        }
    }

    pub(crate) fn drop_may_block(&self, ty: Ty) -> bool {
        let mut summary = Summary::default();
        self.cleanup(vec![ty], &mut summary);
        summary.reason.is_some()
            || summary
                .edges
                .iter()
                .any(|e| self.failure(&e.target).is_some())
    }
}

fn position(function: &CompiledFn, site: Option<Site>) -> Option<Position> {
    site.map(|s| Position {
        file: function.origins.source.clone(),
        line: s.line,
        column: s.column,
    })
    .or_else(|| function.location.clone())
}

fn resume(ty: &Ty, site: Option<Site>, result: &mut Summary) {
    if let Ty::Generator(g) = ty {
        if g.members.is_empty() {
            if let Some(n) = &g.name {
                result.call(n, site, false);
            } else {
                result.indirect(None, site, "generator resumption");
            }
        } else {
            for member in &g.members {
                resume(member, site, result);
            }
        }
    }
}

fn marker(op: &Op) -> bool {
    matches!(
        op,
        Op::Site(_)
            | Op::CallerSite(_)
            | Op::Access(..)
            | Op::Loan(_)
            | Op::UseLoan(_)
            | Op::EndLoan(_)
            | Op::Passes(_)
            | Op::ForwardsReferences
    )
}

/// Record single local initializers whose value cannot be replaced through a mutable alias.
fn fixed_initializers(f: &CompiledFn) -> HashMap<u8, Option<&Op>> {
    let mut bindings = HashMap::default();
    walk_sited_prefixes(&f.body, &mut |op, prefix, _| match op {
        Op::StoreLocal(slot) if (*slot as usize) >= f.sig.inputs.len() => {
            let target = prefix.iter().rev().find(|op| !marker(op));
            bindings
                .entry(*slot)
                .and_modify(|v| *v = None)
                .or_insert(target);
        }
        Op::BorrowLocal(slot, true) | Op::EmptyLocal(slot) => {
            bindings.insert(*slot, None);
        }
        _ => {}
    });
    bindings
}

/// Recover a directly supplied address or fixed binding when the arguments
/// are plain operands. Unknown expression shapes conservatively fall back.
fn thin_operand<'a>(
    prefix: &'a [Op],
    nargs: usize,
    fixed: &HashMap<u8, Option<&'a Op>>,
) -> Option<&'a str> {
    let mut operands = prefix.iter().rev().filter(|op| !marker(op));
    for _ in 0..nargs {
        match operands.next()? {
            Op::LoadLocal(_)
            | Op::MoveLocal(_)
            | Op::BorrowLocal(..)
            | Op::PushInt(_)
            | Op::PushFloat { .. }
            | Op::PushBool(_)
            | Op::PushStr(_)
            | Op::PushBytes(_)
            | Op::FunctionAddress(..) => {}
            _ => return None,
        }
    }
    match operands.next()? {
        Op::FunctionAddress(n, _) => Some(n),
        Op::LoadLocal(i) | Op::MoveLocal(i) => match fixed.get(i).copied().flatten()? {
            Op::FunctionAddress(n, _) => Some(n),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::{CallableSig, FnSig};
    use std::sync::Arc;

    fn body(name: &str, ops: Vec<Op>, locals: Vec<Ty>) -> Op {
        Op::DefineFn(
            name.into(),
            Box::new(CompiledFn {
                location: None,
                origins: Default::default(),
                generator: None,
                sig: Arc::new(FnSig {
                    inputs: vec![],
                    outputs: vec![],
                }),
                doc: "".into(),
                body: ops.into(),
                locals: locals.into(),
            }),
        )
    }

    #[test]
    fn executor_submission_checks_admission_without_following_the_worker_body() {
        use crate::executor::{ExecutorOp, Job};

        let job = Arc::new(Job {
            adapter: "adapter".into(),
            worker: "sleeper".into(),
            input: Ty::I64,
            output: Ty::Unit,
            closure: None,
            shared: None,
            handle: false,
        });
        let program = [
            body(
                "try_submit",
                vec![Op::Executor(ExecutorOp::Submit(job.clone(), true))],
                vec![],
            ),
            body(
                "wait_for_room",
                vec![Op::Executor(ExecutorOp::Submit(job, false))],
                vec![],
            ),
            body(
                "sleeper",
                vec![Op::Collection(CollectionOp::Time(
                    crate::time::TimeOp::Sleep,
                ))],
                vec![],
            ),
        ];
        let graph = Graph::new(&program);
        assert!(graph.failure("try_submit").is_none());
        let error = graph.failure("wait_for_room").unwrap().to_string();
        assert!(error.contains("executor wait"), "{error}");
    }

    #[test]
    fn missing_indirect_target_retains_the_call_chain() {
        let sig = Arc::new(CallableSig {
            inputs: vec![],
            output: None,
        });
        let program = [
            body("handler", vec![Op::Call("helper".into())], vec![]),
            body("helper", vec![Op::CallIndirect(sig)], vec![]),
        ];
        let error = Graph::new(&program).failure("handler").unwrap().to_string();
        assert!(error.contains("`handler` -> `helper`"), "{error}");
        assert!(
            error.contains("unknown target of indirect Plenty call"),
            "{error}"
        );
    }

    #[test]
    fn fixed_binding_and_conservative_candidates_are_distinguished() {
        let sig = Arc::new(CallableSig {
            inputs: vec![],
            output: None,
        });
        let address = |n: &str| Op::FunctionAddress(n.into(), sig.clone());
        let local = Ty::Callable(sig.clone());
        let program = [
            body(
                "fixed",
                vec![
                    address("safe"),
                    Op::StoreLocal(0),
                    Op::LoadLocal(0),
                    Op::CallIndirect(sig.clone()),
                ],
                vec![local.clone()],
            ),
            body(
                "variable",
                vec![
                    address("safe"),
                    Op::StoreLocal(0),
                    address("sleeper"),
                    Op::StoreLocal(0),
                    Op::LoadLocal(0),
                    Op::CallIndirect(sig),
                ],
                vec![local],
            ),
            body("safe", vec![], vec![]),
            body(
                "sleeper",
                vec![Op::Collection(CollectionOp::Time(
                    crate::time::TimeOp::Sleep,
                ))],
                vec![],
            ),
        ];
        let graph = Graph::new(&program);
        assert!(graph.failure("fixed").is_none());
        let error = graph.failure("variable").unwrap().to_string();
        assert!(error.contains("possible target `sleeper`"), "{error}");
    }
}
