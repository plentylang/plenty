//! Closed-world, context-sensitive abstract interpretation of resolved Plenty
//! syntax. Only the experiment invokes this pass. An operation with unknown
//! retention or cleanup effects is a diagnostic, never a proof of independence.
use super::*;
use Expression as E;
use Statement as S;
use state::State;
use value::{Dependencies, Evidence, Id, Library, Shape, Value, union};

mod expressions;
mod state;
mod value;

const ACTIVE: &str = "active selection";

/// Only helpers called in both contexts need two entry points. All selected
/// identities share a single body and a single borrowed argument.
#[derive(Default)]
pub(super) struct Plan {
    pub selected: HashSet<String>,
    pub ordinary: HashSet<String>,
    // Rewrite only store reads. A single generic body must have one
    // interpretation of 'get' across all instantiations using that body.
    pub store_reads: HashMap<(Option<FileId>, u32, u32), bool>,
}

#[derive(Default)]
struct Checker<'a> {
    functions: HashMap<String, &'a Function>,
    fields: HashMap<String, Vec<String>>,
    previous: HashMap<String, AnalyzedCall>,
    stack: Vec<String>,
    implicit_from: usize,
    plan: Plan,
    next_id: usize,
    steps: usize,
}

pub(super) fn analyze(program: &modules::Resolved) -> Result<Plan> {
    let mut checker = Checker::default();
    let user = |at: &Token| {
        !at.source()
            .is_some_and(|s| program.standard_sources.contains(&s))
    };
    for f in &program.functions {
        if user(&f.at) && !support_function(&f.name) {
            if arena_arity(&f.name).is_some()
                || ["current", "use", "system", "detached_copy"]
                    .iter()
                    .any(|name| special(&f.name, name))
            {
                return Err(f
                    .at
                    .error("name reserved by the scoped allocator experiment"));
            }
            if f.foreign.is_some() || f.export.is_some() || f.defaults.iter().any(Option::is_some) {
                return Err(unsupported(
                    &f.at,
                    "foreign entry points or default arguments",
                ));
            }
            checker.functions.insert(f.name.clone(), f);
        }
    }
    for c in &program.classes {
        if user(&c.at) && !support_class(&c.name) {
            let generated = usize::from(c.derived_encode) + usize::from(c.derived_decode.is_some());
            if c.methods.len() != generated || c.storage.is_some() || c.newtype.is_some() {
                return Err(unsupported(&c.at, "custom methods, storage or destruction"));
            }
            checker.fields.insert(
                c.name.clone(),
                c.fields.iter().map(|(n, _)| n.clone()).collect(),
            );
        }
    }
    for e in &program.enums {
        if user(&e.at) && !e.methods.is_empty() {
            return Err(unsupported(&e.at, "custom enum methods"));
        }
    }
    let main = checker
        .functions
        .get("main")
        .copied()
        .ok_or("expected main")?;
    checker.run(main, Vec::new(), &Dependencies::new(), &main.at)?;
    Ok(checker.plan)
}

fn unsupported(at: &Token, what: &str) -> Box<dyn Error> {
    at.error(format!(
        "scoped allocator experiment cannot prove independence across {what}"
    ))
}

#[derive(Clone, Default)]
struct Summary {
    output: Value,
    // Per-edge writes retain the difference between refusing an insertion
    // and publishing a prefix before a later failure.
    writes: [Option<Vec<(usize, Value)>>; 2],
}

// Keep at most one context per function. A repeated direct call can otherwise
// double the work at each depth. Include evidence as well as identities so a
// reused summary cannot cite a different selection or mutation site.
struct AnalyzedCall {
    args: Vec<Value>,
    policy: Dependencies,
    summary: Summary,
}

struct Loop {
    start: usize,
    breaks: State,
    continues: State,
}

struct Frame<'a, 'b> {
    checker: &'a mut Checker<'b>,
    function: &'b Function,
    exits: Option<Summary>,
    loops: Vec<Loop>,
}

impl<'b> Checker<'b> {
    fn require_policy(&mut self) {
        let calls = &self.stack[self.implicit_from..];
        self.plan.selected.extend(calls.iter().cloned());
    }

    fn run(
        &mut self,
        f: &'b Function,
        args: Vec<Value>,
        policy: &Dependencies,
        at: &Token,
    ) -> Result<Summary> {
        if self.stack.contains(&f.name) || self.stack.len() >= 48 {
            return Err(unsupported(
                at,
                &format!("recursive or deep call to `{}`", f.name),
            ));
        }
        if f.inputs.len() != args.len() {
            return Err(at.error(format!(
                "expected {} positional arguments to `{}`",
                f.inputs.len(),
                f.name
            )));
        }
        if let Some(prior) = self.previous.get(&f.name)
            && prior.args == args
            && prior.policy == *policy
        {
            let summary = prior.summary.clone();
            if !policy.is_empty() && self.plan.selected.contains(&f.name) {
                // This path may reach a known factory via a new caller.
                self.require_policy();
            }
            return Ok(summary);
        }
        self.stack.push(f.name.clone());
        if policy.is_empty() {
            self.plan.ordinary.insert(f.name.clone());
        }
        let mut state = State::default();
        for ((name, ty), value) in f.inputs.iter().zip(&args) {
            let numeric = matches!(ty.name.as_deref(), Some("i64" | "i32" | "u64" | "u8"));
            state.bind(
                name,
                if numeric {
                    Value::number()
                } else {
                    value.clone()
                },
            );
        }
        let mut frame = Frame {
            checker: self,
            function: f,
            exits: None,
            loops: Vec::new(),
        };
        let output = frame.block(&f.body, &mut state, policy, f.output.name.is_some())?;
        if !state.exited {
            frame.exit(
                &state,
                output,
                "implicit return",
                f.body.last().map_or(&f.at, |s| &s.at),
            )?;
        }
        frame.checker.stack.pop();
        let summary = frame.exits.unwrap_or_default();
        // All callee-created identities have passed their cleanup checks.
        // Only the input identities can survive in the returned effects.
        self.previous.insert(
            f.name.clone(),
            AnalyzedCall {
                args,
                policy: policy.clone(),
                summary: summary.clone(),
            },
        );
        Ok(summary)
    }
}

fn named(e: &Expr) -> Result<&str> {
    if let E::Name(n) = &ungroup(e).kind {
        return Ok(n);
    }
    Err(unsupported(&e.at, "a non-local owner"))
}

fn borrowed<'a>(e: &'a Expr, op: &str) -> Result<&'a str> {
    if let E::Unary(actual, inner) = &ungroup(e).kind
        && actual == op
    {
        return named(inner);
    }
    Err(e.at.error(format!("expected `{op}` of a named owner")))
}

impl Frame<'_, '_> {
    /// Each exit checks the escaping payload *and* the caller's mutated slots
    /// before destroying locals. Merge effects only after checking that edge.
    fn exit(&mut self, state: &State, output: Value, reason: &str, at: &Token) -> Result<()> {
        let inputs = &self.function.inputs;
        let mut leaving = state.clone();
        leaving.cleanup(inputs.len(), &output, reason, at)?;
        let writes = inputs
            .iter()
            .enumerate()
            .filter(|(_, (_, ty))| ty.name.as_deref() == Some("&mut"))
            .map(|(i, (name, _))| (i, leaving.get(name).unwrap().value.clone()))
            .collect::<Vec<_>>();
        let reachable = match &output.shape {
            Shape::Result(parts) => [
                !matches!(parts.0.shape, Shape::Absent),
                !matches!(parts.1.shape, Shape::Absent),
            ],
            // A plain result with no payload facts can mean either variant.
            _ => [true, true],
        };
        let summary = self.exits.get_or_insert_with(|| Summary {
            output: Value::absent(),
            writes: [None, None],
        });
        summary.output.join(&output);
        for (edge, live) in summary.writes.iter_mut().zip(reachable) {
            if live {
                if let Some(previous) = edge {
                    for ((_, slot), (_, value)) in previous.iter_mut().zip(&writes) {
                        slot.join(value);
                    }
                } else {
                    *edge = Some(writes.clone());
                }
            }
        }
        Ok(())
    }

    fn failure(&mut self, state: &State, error: Value, at: &Token) -> Result<()> {
        self.exit(
            state,
            Value::result(Value::absent(), error),
            "error propagation (?)",
            at,
        )
    }

    fn block(
        &mut self,
        body: &[Stmt],
        state: &mut State,
        policy: &Dependencies,
        tail: bool,
    ) -> Result<Value> {
        let mut output = Value::default();
        for (i, stmt) in body.iter().enumerate() {
            if state.exited {
                break;
            }
            self.checker.steps += 1;
            if self.checker.steps > 100_000 {
                return Err(unsupported(&stmt.at, "the analysis work limit"));
            }
            let at = &stmt.at;
            let yields = tail && i + 1 == body.len();
            let value = match &stmt.kind {
                S::Pass => continue,
                S::Expr(e) => {
                    if let E::Call(name, args) = &ungroup(e).kind
                        && name == "drop"
                        && let [arg] = args.as_slice()
                        && let E::Name(n) = &ungroup(arg).kind
                    {
                        if self
                            .function
                            .inputs
                            .iter()
                            .any(|(param, t)| param == n && t.name.as_deref() == Some("&mut"))
                        {
                            return Err(unsupported(at, "dropping a mutable reference"));
                        }
                        state.drop_name(n, at)?;
                        continue;
                    }
                    self.consume(e, state, policy)?
                }
                S::Return(e) => {
                    let result = e
                        .as_ref()
                        .map(|v| self.consume(v, state, policy))
                        .transpose()?
                        .unwrap_or_default();
                    if !state.exited {
                        self.exit(state, result, "return", at)?;
                    }
                    state.exited = true;
                    break;
                }
                S::Assign { name, value, .. } => {
                    self.assign(name, value, state, policy, at)?;
                    continue;
                }
                S::SetIndex { target, value } => {
                    self.replace(target, value, state, policy)?;
                    continue;
                }
                S::With {
                    manager,
                    name,
                    body,
                } => {
                    let start = state.len();
                    let selected = match (&manager.kind, name) {
                        (E::Call(f, args), None) if special(f, "use") && args.len() == 1 => {
                            state.select(borrowed(&args[0], "&")?, &manager.at)?
                        }
                        (E::Call(f, args), None) if special(f, "system") && args.is_empty() => {
                            Dependencies::new()
                        }
                        (E::Try(inner), Some(owner)) if matches!(&inner.kind, E::Call(f, _) if arena_arity(f).is_some()) =>
                        {
                            if state.get(owner).is_some() {
                                return Err(unsupported(at, "shadowing an arena binding"));
                            }
                            self.assign(owner, manager, state, policy, at)?;
                            state.select(owner, &manager.at)?
                        }
                        _ => return Err(unsupported(at, "this context manager or worker scope")),
                    };
                    state.bind(ACTIVE, Value::opaque(selected.clone()));
                    // This manager supplies the argument. Its callers need
                    // no parameter just because the body allocates.
                    let outer = self.checker.implicit_from;
                    self.checker.implicit_from = self.checker.stack.len();
                    let value = self.block(body, state, &selected, yields)?;
                    self.checker.implicit_from = outer;
                    let reason = if name.is_some() {
                        "arena scope exit"
                    } else {
                        "selection exit"
                    };
                    if !state.exited {
                        state.cleanup(start, &value, reason, at)?;
                    }
                    value
                }
                S::If {
                    condition,
                    yes,
                    elifs,
                    no,
                } if elifs.is_empty() => {
                    self.expr(condition, state, policy)?;
                    let mut other = state.clone();
                    let a = self.scoped(yes, state, policy, yields, at)?;
                    let b = self.scoped(no, &mut other, policy, yields, at)?;
                    let mut result = if state.exited { b.clone() } else { a };
                    if !other.exited {
                        result.join(&b);
                    }
                    state.join(&other, at)?;
                    result
                }
                S::Match { value, cases } => self.cases(value, cases, state, policy, yields, at)?,
                S::For {
                    name,
                    iterable,
                    body,
                } if name.len() == 1 => {
                    if !matches!(&iterable.kind, E::Call(f, _) if f == "range") {
                        return Err(unsupported(at, "a suspended or owning iterator"));
                    }
                    self.expr(iterable, state, policy)?;
                    self.repeat(state, policy, Some(&name[0]), None, body, at)?;
                    continue;
                }
                S::While { condition, body } => {
                    self.repeat(state, policy, None, Some(condition), body, at)?;
                    continue;
                }
                S::Continue | S::Break => {
                    let Some(target) = self.loops.last_mut() else {
                        return Err(at.error("expected a loop"));
                    };
                    state.cleanup(target.start, &Value::default(), "loop exit", at)?;
                    let edges = if matches!(stmt.kind, S::Break) {
                        &mut target.breaks
                    } else {
                        &mut target.continues
                    };
                    edges.join(state, at)?;
                    state.exited = true;
                    break;
                }
                S::Yield(_) => return Err(unsupported(at, "a suspended generator")),
                _ => return Err(unsupported(at, "this statement")),
            };
            if yields {
                output = value;
            }
        }
        Ok(output)
    }

    fn scoped(
        &mut self,
        body: &[Stmt],
        state: &mut State,
        policy: &Dependencies,
        tail: bool,
        at: &Token,
    ) -> Result<Value> {
        let start = state.len();
        let value = self.block(body, state, policy, tail)?;
        if !state.exited {
            state.cleanup(start, &value, "implicit cleanup", at)?;
        }
        Ok(value)
    }

    fn assign(
        &mut self,
        name: &str,
        e: &Expr,
        state: &mut State,
        policy: &Dependencies,
        at: &Token,
    ) -> Result<()> {
        if let E::Try(inner) = &e.kind
            && let E::Call(f, args) = &inner.kind
            && let Some(arity) = arena_arity(f)
        {
            let (mut deps, sizes) = if args.len() == arity + 1 && !special(f, "spare") {
                (
                    state.select(borrowed(&args[0], "&")?, &inner.at)?,
                    &args[1..],
                )
            } else if args.len() == arity {
                (Dependencies::new(), args.as_slice())
            } else {
                return Err(at.error("expected an optional parent and arena size arguments"));
            };
            for size in sizes {
                // In particular a tracing provider owns its label.
                union(&mut deps, self.expr(size, state, policy)?.all());
            }
            self.failure(state, Value::default(), &e.at)?;
            let id = self.checker.next_id;
            self.checker.next_id += 1;
            return state.assign(name, Value::opaque(deps), Some(id), at);
        }
        if let E::Name(source) = &ungroup(e).kind
            && state.get(source).is_some_and(|s| s.arena.is_some())
        {
            let (deps, id) = state.take_arena(source, at)?;
            return state.assign(name, deps, Some(id), at);
        }
        if matches!(&e.kind, E::Unary(op, _) if op == "&mut") {
            return Err(unsupported(at, "a stored mutable alias"));
        }
        let value = self.consume(e, state, policy)?;
        if !state.exited {
            state.assign(name, value, None, at)?;
        }
        Ok(())
    }

    fn repeat(
        &mut self,
        state: &mut State,
        policy: &Dependencies,
        index: Option<&str>,
        condition: Option<&Expr>,
        body: &[Stmt],
        at: &Token,
    ) -> Result<()> {
        // Zero trips, loop-carried values and explicit exits are distinct.
        // A loop-local identity must be discharged before a back edge.
        let mut header = state.clone();
        let mut exits = State {
            exited: true,
            ..State::default()
        };
        for _ in 0..64 {
            let mut next = header.clone();
            if let Some(test) = condition {
                self.expr(test, &mut next, policy)?;
            }
            exits.join(&next, at)?;
            self.loops.push(Loop {
                start: next.len(),
                breaks: State {
                    exited: true,
                    ..State::default()
                },
                continues: State {
                    exited: true,
                    ..State::default()
                },
            });
            if let Some(n) = index {
                if next.get(n).is_some() {
                    return Err(unsupported(at, "loop-variable shadowing"));
                }
                next.bind(n, Value::number());
            }
            self.block(body, &mut next, policy, false)?;
            let edges = self.loops.pop().unwrap();
            if !next.exited {
                next.cleanup(edges.start, &Value::default(), "loop back edge", at)?;
            }
            exits.join(&edges.breaks, at)?;
            next.join(&edges.continues, at)?;
            let before = header.clone();
            header.join(&next, at)?;
            if header == before {
                *state = exits;
                return Ok(());
            }
        }
        Err(unsupported(at, "a loop whose dependencies do not converge"))
    }

    fn cases(
        &mut self,
        value: &Expr,
        cases: &[enums::Case],
        state: &mut State,
        policy: &Dependencies,
        tail: bool,
        at: &Token,
    ) -> Result<Value> {
        use patterns::PatKind;
        let value = self.consume(value, state, policy)?;
        let start = state.len();
        let mut joined = State {
            exited: true,
            ..State::default()
        };
        let mut output = Value::default();
        for case in cases {
            let mut branch = state.clone();
            let payload = match &case.pattern.kind {
                PatKind::Variant(None, variant, ..) if variant == "Ok" => value.clone().parts().0,
                PatKind::Variant(None, variant, ..) if variant == "Err" => value.clone().parts().1,
                _ => value.clone(),
            };
            // Whole and partially destructured scrutinees can require cleanup
            // after the arm, even if the remaining fields have no binding.
            branch.bind("match temporary", Value::opaque(payload.all()));
            for n in case.pattern.bindings() {
                if branch.get(n).is_some() {
                    return Err(unsupported(&case.at, "pattern shadowing"));
                }
                branch.bind(n, Value::opaque(payload.all()));
            }
            let result = self.block(&case.body, &mut branch, policy, tail)?;
            if !branch.exited {
                branch.cleanup(start, &result, "match exit", &case.at)?;
                if joined.exited {
                    output = result;
                } else {
                    output.join(&result);
                }
                joined.join(&branch, at)?;
            }
        }
        *state = joined;
        Ok(output)
    }
}
