//! Owner-local iterator plans. Initialization runs at construction; only the
//! condition, item body, and step are spliced into the consuming loop.
use super::collections::Iteration;
use super::*;

mod generator_bridge;
mod lending;
pub(super) mod parallel;
mod splice;
mod sum;
pub(super) use lending::{
    Lent, LentParameter, declared as lent_declared, identity as lent_identity,
};
pub(super) use splice::Callback;
pub(super) use sum::{MATH_SUM, sum_output};

/// `*e`: reads a borrowed item as its value.
fn read_through(e: Expr) -> Expr {
    Expr {
        at: e.at.clone(),
        kind: Expression::Unary("*".into(), Box::new(e)),
    }
}

/// The value type a `reduce` result copies out of a borrowed item
/// `&T` whose `T` copies; `None` for owned items and pairs.
fn copied_item(plan: &Pipeline) -> Option<Ty> {
    match &plan.item.ty {
        Ty::Ref(inner, _) if plan.pair.is_none() && copyable_through_reference(inner) => {
            Some((**inner).clone())
        }
        _ => None,
    }
}

/// Why `ty` cannot be a pipeline callback, naming the form that was passed.
fn pipeline_callback_rejection(ty: &Ty) -> String {
    match ty {
        Ty::Closure(_) => {
            "a one-shot closure cannot be a pipeline callback: the pipeline calls it once per item".into()
        }
        Ty::BoxedCallable(..) => {
            "a BoxedOnceCallable cannot be a pipeline callback: the pipeline calls it once per item".into()
        }
        Ty::Ref(inner, _) if callables::signature(inner).is_some() => {
            "pipeline callbacks are passed by value, not by reference; pass the function or closure itself".into()
        }
        ty => format!(
            "a pipeline callback must be a function or closure, found {ty}"
        ),
    }
}

fn result_payload(ty: &Ty) -> Option<Ty> {
    match ty {
        Ty::Enum(result) if result.is_result() => Some(result.get().variants[0].fields[0].clone()),
        _ => None,
    }
}

/// What pipeline lowering tracks for the function being lowered. Every
/// function starts with it empty, and only pipeline lowering (plus the
/// generator bridge and reference bookkeeping) reads or writes it.
#[derive(Clone, Default)]
pub(super) struct State {
    /// Plans of the pipelines bound in this function, by binding.
    pub(super) plans: Vec<Pipeline>,
    /// Flags that keep a stopped `take_while` or `zip` stopped. Only `next(p)`
    /// can leave one set before a consumer starts, so consumers of pipelines
    /// not in `resumed_ends` fold the flag checks away.
    pub(super) ends: std::collections::BTreeSet<u8>,
    pub(super) resumed_ends: std::collections::BTreeSet<u8>,
    /// Set while a pipeline binding is being built: its plan may be resumed
    /// later, so its end checks must stay.
    pub(super) binding: bool,
    /// `&mut Iter[T]` parameters by slot, with their plans.
    pub(super) lent_parameters: HashMap<u8, LentParameter>,
    /// Where each closure value a pipeline holds as a callback came from, and
    /// the binding it was read from, for lending diagnostics.
    pub(super) callbacks: HashMap<u8, (Token, Option<String>)>,
    /// Loans of the reference items of lent pipelines this borrower received.
    pub(super) lent_item_loans: HashSet<usize>,
    /// Additional item origins of a multi-source loan (`chain` or multi-source
    /// borrowing generator frame, or a returned view) so return, yield,
    /// and retarget checks verify every branch.
    pub(super) extra_item_origins: HashMap<usize, Vec<usize>>,
    /// Strict receiver-bound items from structural user iterators, including
    /// branch-local item joins that retain their selected receiver loan.
    pub(super) streaming_items: HashSet<usize>,
    /// Generator bridges made so far in this function; the count keeps their
    /// helper names distinct.
    pub(super) generators: usize,
    /// How a diagnostic names each bound plan. `Iter[T]` displays without
    /// its plan identity, so two plans with one item type print alike
    /// (issue #903).
    pub(super) origins: HashMap<usize, Origin>,
}

/// The expression that built a bound plan and its line.
#[derive(Clone)]
pub(super) struct Origin {
    spelling: String,
    line: u32,
    /// Bound from a borrower's `&mut Iter[T]` parameter: the caller chose
    /// the source, so choosing it where the pipeline is built does not apply.
    lent: bool,
}

/// How a diagnostic writes pipeline expression `e`: calls and methods with
/// their receivers, other arguments elided, as in `iter(&xs).map(...)`.
pub(super) fn spelling(e: &Expr) -> String {
    fn arguments(args: &[Expr]) -> String {
        match args {
            [] => String::new(),
            [only] if matches!(ungroup(only).kind, Expression::Anonymous(_)) => "...".into(),
            [first, rest @ ..] => {
                let first = spelling(first);
                if rest.is_empty() {
                    first
                } else {
                    format!("{first}, ...")
                }
            }
        }
    }
    match &ungroup(e).kind {
        Expression::Name(name) => name.clone(),
        Expression::Number(n) => n.clone(),
        Expression::Unary(op, inner) if op == "&" || op == "&mut" => {
            let space = if op == "&mut" { " " } else { "" };
            format!("{op}{space}{}", spelling(inner))
        }
        Expression::Call(function, args) => {
            let function = builtin_call(function).unwrap_or(function);
            format!("{function}({})", arguments(args))
        }
        Expression::Method(base, method, args, _) => {
            let args = if args.is_empty() { "" } else { "..." };
            format!("{}.{method}({args})", spelling(base))
        }
        Expression::Member(base, field, _) => format!("{}.{field}", spelling(base)),
        _ => "...".into(),
    }
}

#[derive(Clone)]
pub(super) struct Pipeline {
    iteration: Iteration,
    // The type is always the logical item type. With `pair`, its components
    // live in separate locals: `item.slot` is not a stored tuple until packed.
    pub(super) item: Local,
    pair: Option<[Local; 2]>,
    resources: Vec<u8>,
    initialized: std::collections::BTreeSet<u8>,
    // Slots that construction leaves empty, such as `flat_map` inner state.
    empty: Vec<u8>,
    // A `chain` flag that a terminal may split into one loop per side. Only
    // single-source adapters may follow it: a `zip` or `flat_map` pull runs
    // other side effects before the chain's condition.
    split: Option<u8>,
    owned: bool,
    loans: Vec<usize>,
    depth: usize,
    /// A borrower's copy of a lent plan: consumers write its state back
    /// rather than finish it.
    lent: bool,
    /// State this plan reads but does not own: a borrower's copies, which
    /// its write-back moves out, so finishing never drops them.
    borrowed: Vec<u8>,
    /// References a borrower received as state, read-only.
    shared: Vec<u8>,
    /// Advances a lent plan past an item a consumer took but did not step
    /// over, as when it breaks or returns: the lender resumes after it.
    resume: Vec<Op>,
}

impl Pipeline {
    fn fields(&self) -> &[Local] {
        self.pair
            .as_ref()
            .map_or(std::slice::from_ref(&self.item), |pair| pair.as_slice())
    }
}

impl Lower<'_> {
    /// The origin of the plan `value` binds: a pipeline local's own origin,
    /// so `p = q` names where `q` was built.
    pub(super) fn pipeline_origin(&self, value: &Expr) -> Origin {
        if let Expression::Name(name) = &ungroup(value).kind
            && let Some(local) = self.names.get(name)
        {
            if let Ty::Iter(_, id) = local.ty
                && let Some(origin) = self.pipeline.origins.get(&id)
            {
                return origin.clone();
            }
            if self.pipeline.lent_parameters.contains_key(&local.slot) {
                return Origin {
                    spelling: name.clone(),
                    line: value.at.position().line,
                    lent: true,
                };
            }
        }
        Origin {
            spelling: spelling(value),
            line: value.at.position().line,
            lent: false,
        }
    }

    /// The diagnostic for types that differ only in their pipeline plans, as
    /// when a pipeline local is reassigned (issue #903). `Iter[T]` displays
    /// without its plan, so this names each plan like a generator names its
    /// producer (issue #872).
    pub(super) fn plan_mismatch(&self, expected: &Type, got: &Type) -> Option<String> {
        let (Some(expected @ Ty::Iter(a, want)), Some(got @ Ty::Iter(b, have))) = (expected, got)
        else {
            return None;
        };
        if a != b {
            return None;
        }
        let origins = [*want, *have].map(|id| self.pipeline.origins.get(&id));
        let name = |ty: &Ty, origin: Option<&Origin>| match origin {
            Some(Origin { spelling, line, .. }) => format!("{ty} from `{spelling}` at line {line}"),
            None => ty.to_string(),
        };
        let rewrite = if origins.iter().flatten().any(|origin| origin.lent) {
            ""
        } else {
            ", or choose the source where it is built, as in `iter(&a if c else &b)`"
        };
        Some(format!(
            "expected {}, got {}; a pipeline local holds one pipeline for its whole scope, even over the same source; bind the new pipeline to a new name{rewrite}",
            name(expected, origins[0]),
            name(got, origins[1])
        ))
    }

    pub(super) fn is_generator_source(&self, e: &Expr) -> bool {
        let hint = |e: &Expr| self.place_type(e).or_else(|| self.expression_type_hint(e));
        if matches!(hint(e), Some(Ty::Generator(_))) {
            return true;
        }
        let success_is_generator = |e: &Expr| {
            matches!(hint(e), Some(Ty::Enum(sum))
            if (sum.is_result() || sum.is_option())
                && matches!(sum.get().variants[usize::from(sum.is_option())].fields.first(), Some(Ty::Generator(_))))
        };
        match &ungroup(e).kind {
            Expression::Call(name, _) if !self.names.contains_key(name) => self
                .generics
                .templates
                .get(name)
                .is_some_and(|function| function.output.name.as_deref() == Some("Generator")),
            Expression::Collection { kind, .. } => *kind == "generator",
            Expression::Try(inner) => success_is_generator(inner),
            Expression::Conditional { yes, no, .. } => {
                self.is_generator_source(yes) && self.is_generator_source(no)
            }
            Expression::Method(base, name, args, _) => {
                if matches!(name.as_str(), "merge" | "merge_unordered") && self.has_par(base) {
                    return true;
                }
                if name == "generator" && self.is_pipeline(base) {
                    return true;
                }
                if name == "unwrap" && args.is_empty() && success_is_generator(base) {
                    return true;
                }
                if name == "new"
                    && let Expression::Name(function) = &ungroup(base).kind
                {
                    return !self.names.contains_key(function)
                        && self.sigs.get(function).is_some_and(|sig| {
                            matches!(sig.outputs.first(), Some(Ty::Generator(_)))
                        });
                }
                let owner = match hint(base).map(classes::unbox) {
                    Some(Ty::Class(class)) => class.name.clone(),
                    Some(Ty::Enum(sum)) => sum.name.clone(),
                    _ => return false,
                };
                let method = crate::record::method(&owner, name);
                self.sigs
                    .get(&method)
                    .is_some_and(|sig| matches!(sig.outputs.first(), Some(Ty::Generator(_))))
                    || self
                        .generics
                        .templates
                        .get(&method)
                        .is_some_and(|function| {
                            function.output.name.as_deref() == Some("Generator")
                        })
            }
            _ => false,
        }
    }

    /// Bare projections bind as reusable views; an adapter chain still creates
    /// a single-use pipeline plan.
    pub(super) fn is_dictionary_projection(&self, e: &Expr) -> bool {
        let Some((base, false)) = super::collections::dictionary_items(e) else {
            return false;
        };
        matches!(
            self.place_type(base)
                .or_else(|| self.expression_type_hint(base))
                .map(classes::unbox),
            Some(Ty::Dict(..))
        )
    }

    pub(super) fn is_pipeline(&self, e: &Expr) -> bool {
        if self.is_clist_column(e) {
            return true;
        }
        match &ungroup(e).kind {
            Expression::Name(n) => self.names.get(n).is_some_and(|local| {
                matches!(local.ty, Ty::Iter(..))
                    || self.pipeline.lent_parameters.contains_key(&local.slot)
            }),
            Expression::Call(n, _) => builtin_call(n) == Some("iter"),
            Expression::Method(base, name, _, _) => {
                matches!(
                    name.as_str(),
                    "map"
                        | "filter"
                        | "take"
                        | "skip"
                        | "take_while"
                        | "filter_value"
                        | "enumerate"
                        | "zip"
                        | "zip_longest"
                        | "chain"
                        | "flat_map"
                ) && (self.is_pipeline(base) || self.is_generator_source(base))
            }
            _ => false,
        }
    }

    pub(super) fn pipeline(&mut self, e: &Expr, ops: &mut Vec<Op>) -> Result<Pipeline> {
        let start = self.locals.len();
        let ops_start = ops.len();
        let saved = self.names.clone();
        let mut plan = match &ungroup(e).kind {
            Expression::Name(n)
                if self
                    .pipeline
                    .lent_parameters
                    .contains_key(&self.names[n].slot) =>
            {
                self.lent_plan(e, ops)?
            }
            Expression::Name(n) => {
                let local = self.names[n].clone();
                let Ty::Iter(_, id) = local.ty else {
                    unreachable!()
                };
                self.mark(&e.at, ops);
                ops.extend([Op::MoveLocal(local.slot), Op::Drop]);
                self.pipeline
                    .plans
                    .get(id)
                    .cloned()
                    .ok_or_else(|| e.at.error("iterator pipeline has no local source plan"))?
            }
            Expression::Call(function, args) if builtin_call(function) != Some("iter") => {
                let function = builtin_call(function).unwrap_or(function);
                if function == "enumerate" && !(1..=2).contains(&args.len()) {
                    return Err(e
                        .at
                        .error("enumerate requires an iterable and optional i64 start"));
                }
                if function == "zip" && args.len() != 2 {
                    return Err(e.at.error("zip requires two iterables"));
                }
                let (source, rest) = args
                    .split_first()
                    .ok_or_else(|| e.at.error("adapter requires a source"))?;
                let mut base = self.pipeline_source(source, ops)?;
                if base.depth >= 64 {
                    return Err(e.at.error(
                        "iterator pipeline nesting exceeds the implementation limit of 64",
                    ));
                }
                base.depth += 1;
                self.pipeline_pair_adapter(base, function, rest, &e.at, ops)?
            }
            Expression::Call(_, args) => {
                let [source] = args.as_slice() else {
                    return Err(e.at.error("iter requires one iterable"));
                };
                self.pipeline_source(source, ops)?
            }
            Expression::Method(_, method, _, _) if method == "items" || self.is_clist_column(e) => {
                self.pipeline_raw_source(e, ops)?
            }
            Expression::Method(base, method, args, _) => {
                let mut plan = self.pipeline_source(base, ops)?;
                if plan.depth >= 64 {
                    return Err(e.at.error(
                        "iterator pipeline nesting exceeds the implementation limit of 64",
                    ));
                }
                plan.depth += 1;
                if matches!(method.as_str(), "enumerate" | "zip" | "zip_longest") {
                    plan = self.pipeline_pair_adapter(plan, method, args, &e.at, ops)?;
                } else if method == "chain" {
                    plan = self.pipeline_chain(plan, args, &e.at, ops)?;
                } else if method == "flat_map" {
                    plan = self.pipeline_flat_map(plan, args, &e.at, ops)?;
                } else if method == "filter_value" {
                    self.pipeline_filter_value(&mut plan, args, &e.at, ops)?;
                } else {
                    let [argument] = args.as_slice() else {
                        return Err(e.at.error(format!("{method} requires one argument")));
                    };
                    if matches!(method.as_str(), "map" | "filter" | "take_while") {
                        let callback = self.pipeline_callback(argument, ops)?;
                        plan.owned &= !self.callback_borrows(&callback);
                        if method == "map" {
                            let items = self.pipeline_arguments(&plan, &e.at);
                            let output =
                                self.pipeline_call(&callback, &items, &mut plan.iteration.body)?;
                            let ty = output
                                .ok_or_else(|| e.at.error("map callbacks must return a value"))?;
                            if ty
                                .carried_reference()
                                .is_some_and(|held| held.is_view_class())
                            {
                                return Err(e.at.error(
                                    "pipeline map callbacks cannot return view classes yet",
                                ));
                            }
                            if matches!(ty, Ty::Ref(..)) {
                                return Err(e
                                    .at
                                    .error("pipeline map callbacks cannot return references yet"));
                            }
                            if ty.carries_loan() {
                                return Err(e.at.error("pipeline map callbacks cannot return borrowed values, including views or Option/Result carrying a borrow; map to owned values instead"));
                            }
                            let slot = self.slot(ty.clone(), &e.at)?;
                            plan.iteration.body.push(Op::StoreLocal(slot));
                            if ty.managed() {
                                plan.iteration.step.push(Op::DropLocal(slot));
                            }
                            plan.iteration.target = slot;
                            plan.item = Local {
                                slot,
                                ty,
                                mutable: false,
                            };
                            plan.pair = None;
                            self.pipeline_split_pair(&mut plan, &e.at)?;
                        } else {
                            plan.iteration.exact_len = None;
                            let predicate = self.pipeline_predicate(&plan, &callback, &e.at)?;
                            plan.iteration.body.extend(predicate);
                            // A rejected item is released and the source
                            // advanced, so a resumed pipeline continues after
                            // it. `take_while` then sets its end flag and stops.
                            let mut rejected = plan.iteration.step.clone();
                            if method == "take_while" {
                                let ended = self.pipeline_end(&e.at, ops)?;
                                guard_end(&mut plan, ended);
                                rejected.extend([
                                    Op::PushBool(true),
                                    Op::StoreLocal(ended),
                                    Op::Break,
                                ]);
                            } else {
                                rejected.push(Op::Continue);
                            }
                            plan.iteration.body.push(branch(vec![], rejected));
                        }
                    } else {
                        let actual = self.owned_argument(argument, Some(Ty::I64), ops)?;
                        self.same(actual, Some(Ty::I64), &argument.at)?;
                        let remaining = self.slot(Ty::I64, &e.at)?;
                        ops.push(Op::StoreLocal(remaining));
                        if let Some(length) = plan.iteration.exact_len.take() {
                            let mut less = vec![Op::LoadLocal(remaining)];
                            less.extend(length.clone());
                            less.push(Op::Lt);
                            let mut exact =
                                vec![Op::LoadLocal(remaining), Op::PushInt(Value::I64(0)), Op::Gt];
                            if method == "take" {
                                less.push(branch(vec![Op::LoadLocal(remaining)], length));
                                exact.push(branch(less, vec![Op::PushInt(Value::I64(0))]));
                            } else {
                                let mut rest = length.clone();
                                rest.extend([Op::LoadLocal(remaining), Op::Sub]);
                                less.push(branch(rest, vec![Op::PushInt(Value::I64(0))]));
                                exact.push(branch(less, length));
                            }
                            plan.iteration.exact_len = Some(exact);
                        }
                        let positive =
                            vec![Op::LoadLocal(remaining), Op::PushInt(Value::I64(0)), Op::Gt];
                        let decrement = vec![
                            Op::LoadLocal(remaining),
                            Op::PushInt(Value::I64(1)),
                            Op::Sub,
                            Op::StoreLocal(remaining),
                        ];
                        if method == "take" {
                            let mut condition = positive;
                            let mut absent = plan.iteration.absent.clone();
                            absent.push(Op::PushBool(false));
                            condition.push(branch(plan.iteration.condition, absent));
                            plan.iteration.condition = condition;
                            plan.iteration.body.extend(decrement);
                        } else {
                            let mut skipped = decrement;
                            skipped.extend(plan.iteration.step.clone());
                            skipped.push(Op::Continue);
                            plan.iteration.body.extend(positive);
                            plan.iteration.body.push(branch(skipped, vec![]));
                        }
                    }
                }
                plan
            }
            _ => return Err(e.at.error("expected an iterator pipeline")),
        };
        // Only a fresh source's cursor counts its items from zero. A bound or
        // lent plan may have advanced, and an adapter may skip or add items.
        if !matches!(&ungroup(e).kind, Expression::Call(function, _) if builtin_call(function) == Some("iter"))
        {
            plan.iteration.counter = None;
        }
        plan.resources
            .extend((start..self.locals.len()).map(|i| (self.parameters + i) as u8));
        plan.resources.sort_unstable();
        plan.resources.dedup();
        generator_bridge::initialized_after(&ops[ops_start..], &mut plan.initialized);
        plan.loans
            .extend(ops[ops_start..].iter().filter_map(|op| match op {
                Op::Loan(loan) => Some(loan.id),
                _ => None,
            }));
        plan.loans.sort_unstable();
        plan.loans.dedup();
        if !self.pipeline.binding {
            for &flag in &plan.resources {
                if self.pipeline.ends.contains(&flag) && !self.pipeline.resumed_ends.contains(&flag)
                {
                    plan.iteration.condition = specialize(&plan.iteration.condition, flag, false);
                    plan.iteration.body = specialize(&plan.iteration.body, flag, false);
                }
            }
        }
        self.names = saved;
        Ok(plan)
    }

    fn pipeline_source(&mut self, source: &Expr, ops: &mut Vec<Op>) -> Result<Pipeline> {
        if self.is_pipeline(source)
            || matches!(&ungroup(source).kind, Expression::Call(function, _)
                if matches!(builtin_call(function), Some("enumerate" | "zip")))
        {
            return self.pipeline(source, ops);
        }
        self.pipeline_raw_source(source, ops)
    }

    fn pipeline_raw_source(&mut self, source: &Expr, ops: &mut Vec<Op>) -> Result<Pipeline> {
        if let Expression::Method(base, name, _, _) = &ungroup(source).kind
            && matches!(name.as_str(), "windows" | "chunks")
            && self.window_source(base).is_some()
        {
            return Err(source.at.error(
                "windows/chunks currently require a direct loop or eager comprehension; borrowed window items are not pipeline sources",
            ));
        }
        let start = self.locals.len();
        let ops_start = ops.len();
        let name = format!("<pipeline item {}>", self.locals.len());
        // Dictionary item views cannot form a stored tuple of references.
        let paired = matches!(self.dictionary_projection_type(source), Some((_, false)))
            || super::collections::dictionary_items(source).is_some_and(|(base, _)| {
                !self
                    .place_type(base)
                    .or_else(|| self.expression_type_hint(base))
                    .map(classes::unbox)
                    .as_ref()
                    .is_some_and(classes::inherent_receiver)
            }) && {
                let mut expression = ungroup(source);
                if let Expression::Unary(_, inner) = &expression.kind {
                    expression = ungroup(inner);
                }
                matches!(&expression.kind, Expression::Method(_, n, _, _) if n == "items")
            };
        let names = if paired {
            vec![format!("{name} key"), format!("{name} value")]
        } else {
            vec![name]
        };
        let iteration = if paired {
            let (base, mutable) =
                super::collections::dictionary_items(source).unwrap_or((source, false));
            self.dictionary_iteration(&names, base, mutable, false, ops)?
        } else {
            self.iteration(&names, source, None, ops)?
        };
        let pair = paired.then(|| [self.names[&names[0]].clone(), self.names[&names[1]].clone()]);
        let item = if let Some(pair) = &pair {
            Local {
                slot: pair[0].slot,
                ty: crate::sum::tuple(pair.iter().map(|p| p.ty.clone()).collect()),
                mutable: false,
            }
        } else {
            self.names[&names[0]].clone()
        };
        let owned = !self.is_clist_column(source)
            && !item.ty.contains_reference()
            && pair
                .as_ref()
                .is_none_or(|fields| fields.iter().all(|field| !field.ty.contains_reference()));
        let mut plan = Pipeline {
            iteration,
            item,
            pair,
            resources: vec![],
            initialized: Default::default(),
            empty: vec![],
            split: None,
            owned,
            loans: vec![],
            depth: 0,
            lent: false,
            borrowed: vec![],
            shared: vec![],
            resume: vec![],
        };
        self.pipeline_split_pair(&mut plan, &source.at)?;
        plan.resources
            .extend((start..self.locals.len()).map(|i| (self.parameters + i) as u8));
        generator_bridge::initialized_after(&ops[ops_start..], &mut plan.initialized);
        Ok(plan)
    }

    fn pipeline_split_pair(&mut self, plan: &mut Pipeline, at: &Token) -> Result<()> {
        if plan.pair.is_some() {
            return Ok(());
        }
        let Ty::Enum(tuple) = &plan.item.ty else {
            return Ok(());
        };
        if !tuple.tuple() || tuple.get().variants[0].fields.len() != 2 {
            return Ok(());
        }
        let mut fields = Vec::new();
        for ty in &tuple.get().variants[0].fields {
            let slot = self.slot(ty.clone(), at)?;
            fields.push(Local {
                slot,
                ty: ty.clone(),
                mutable: false,
            });
            if ty.managed() {
                plan.iteration.step.push(Op::DropLocal(slot));
            }
        }
        plan.iteration
            .body
            .extend([Op::MoveLocal(plan.item.slot), Op::Split(tuple.clone(), 0)]);
        plan.iteration
            .body
            .extend(fields.iter().rev().map(|f| Op::StoreLocal(f.slot)));
        plan.pair = Some(fields.try_into().unwrap_or_else(|_| unreachable!()));
        Ok(())
    }

    /// Reconstitute an owned pair only at a consumer that stores the item.
    fn pipeline_pack_pair(&mut self, plan: &mut Pipeline, at: &Token) -> Result<()> {
        let Some(fields) = plan.pair.take() else {
            return Ok(());
        };
        if let Some(barrier) = fields.iter().find_map(|f| f.ty.storage_barrier()) {
            return Err(
                at.error(barrier.message("a pipeline item tuple; map to owned values first"))
            );
        }
        let ty = crate::sum::tuple(fields.iter().map(|f| f.ty.clone()).collect());
        let Ty::Enum(tuple) = &ty else { unreachable!() };
        let slot = self.slot(ty.clone(), at)?;
        for field in fields {
            plan.iteration.body.push(if field.ty.affine() {
                Op::MoveLocal(field.slot)
            } else {
                Op::LoadLocal(field.slot)
            });
        }
        plan.iteration.body.extend([
            Op::Enum(crate::sum::EnumOp::New(tuple.clone(), 0)),
            Op::StoreLocal(slot),
        ]);
        plan.iteration.step.push(Op::DropLocal(slot));
        plan.iteration.target = slot;
        plan.item = Local {
            slot,
            ty,
            mutable: false,
        };
        Ok(())
    }

    fn pipeline_value_argument(&mut self, field: &Local, at: &Token) -> Expr {
        let name = format!("<pipeline value {}>", field.slot);
        self.bind(name.clone(), field.clone());
        Expr {
            at: at.clone(),
            kind: Expression::Name(name),
        }
    }

    fn pipeline_arguments(&mut self, plan: &Pipeline, at: &Token) -> Vec<Expr> {
        plan.fields()
            .iter()
            .map(|field| self.pipeline_value_argument(field, at))
            .collect()
    }

    /// Predicates borrow each item until the call returns. An optional
    /// reference already carries that borrow: a reference to its holder is
    /// not a valid parameter type. Keep the original capability for consumers.
    fn pipeline_predicate(
        &mut self,
        plan: &Pipeline,
        callback: &Callback,
        at: &Token,
    ) -> Result<Vec<Op>> {
        let mut ops = Vec::new();
        let mut args = Vec::new();
        let mut temporaries = Vec::new();
        for field in plan.fields() {
            let value = self.pipeline_value_argument(field, at);
            let held = matches!(field.ty, Ty::Enum(_)) && field.ty.carried_reference().is_some();
            let argument = if held {
                if field.ty.affine() {
                    return Err(at.error(format!("a predicate cannot borrow the move-only holder {}; consume it with map or a loop", field.ty)));
                }
                if field.ty.carries_mutable_loan() {
                    let ty = field.ty.shared_reborrow().ok_or_else(|| at.error(format!(
                        "a predicate cannot share the borrow in {}; consume it with map or a loop", field.ty
                    )))?;
                    let slot = self.slot(ty.clone(), at)?;
                    let parent = self.reference_origin(&value, &ops)?;
                    let loan =
                        self.new_loan(self.loans[parent].root, false, Some(parent), &mut ops);
                    ops.extend([
                        Op::LoadLocal(field.slot),
                        Op::Reborrow(ty.clone()),
                        Op::StoreLocal(slot),
                    ]);
                    self.reference_locals.insert(slot, loan);
                    if ty.managed() {
                        temporaries.push(slot);
                    }
                    self.pipeline_value_argument(
                        &Local {
                            slot,
                            ty,
                            mutable: false,
                        },
                        at,
                    )
                } else {
                    value
                }
            } else if matches!(field.ty, Ty::Ref(_, false)) {
                value
            } else {
                let place = if matches!(field.ty, Ty::Ref(_, true)) {
                    read_through(value)
                } else {
                    value
                };
                Expr {
                    at: at.clone(),
                    kind: Expression::Unary("&".into(), Box::new(place)),
                }
            };
            args.push(argument);
        }
        let output = self.pipeline_call(callback, &args, &mut ops)?;
        self.same(output, Some(Ty::Bool), callback.at())?;
        ops.extend(temporaries.into_iter().map(Op::DropLocal));
        Ok(ops)
    }

    /// A zip arm must produce one *accepted* item before the other arm advances.
    /// Adapter continues belong to this pull loop, not to the outer zip loop.
    /// Pair-valued arms must be packed before calling this helper.
    fn pipeline_pull(&mut self, plan: &mut Pipeline, at: &Token) -> Result<()> {
        let pending = self.pipeline_pull_item(plan, None, at)?;
        let Ty::Enum(sum) = pending.ty else {
            unreachable!()
        };
        plan.iteration.body = vec![
            Op::MoveLocal(pending.slot),
            Op::Enum(crate::sum::EnumOp::Take(sum, 1, 0)),
            Op::StoreLocal(plan.item.slot),
        ];
        self.reissue_generator_item(plan);
        Ok(())
    }

    /// Pull through rejected items until one is accepted. A skipped or exhausted
    /// pull leaves the fill value (or Nothing) in the pending slot.
    fn pipeline_pull_item(
        &mut self,
        plan: &mut Pipeline,
        fill: Option<&Local>,
        at: &Token,
    ) -> Result<Local> {
        plan.split = None;
        let ready = self.slot(Ty::Bool, at)?;
        let mut body = std::mem::take(&mut plan.iteration.body);
        body.extend(self.pipeline_value_ops(plan));
        let (ty, missing) = if let Some(fill) = fill {
            if let Ty::Ref(inner, _) = &plan.item.ty {
                // Reborrow the item for the read. A generator made from this
                // pipeline also needs that origin to keep its source alive.
                let value = self.pipeline_value_argument(&plan.item, at);
                let (_, loan) =
                    self.lend_argument_value(&value, plan.item.ty.clone(), &mut body)?;
                body.extend([Op::ReadRef((**inner).clone()), Op::UseLoan(loan)]);
            }
            (fill.ty.clone(), Op::LoadLocal(fill.slot))
        } else {
            let option = crate::sum::option(plan.item.ty.clone());
            let Ty::Enum(sum) = &option else {
                unreachable!()
            };
            body.push(Op::Enum(crate::sum::EnumOp::New(sum.clone(), 1)));
            let missing = Op::Enum(crate::sum::EnumOp::New(sum.clone(), 0));
            (option, missing)
        };
        let pending = self.slot(ty.clone(), at)?;
        let absent = vec![missing, Op::StoreLocal(pending)];
        body.extend([
            Op::StoreLocal(pending),
            Op::PushBool(true),
            Op::StoreLocal(ready),
            Op::Break,
        ]);
        let mut condition = absent.clone();
        condition.extend([
            Op::PushBool(false),
            Op::StoreLocal(ready),
            Op::Loop {
                condition: std::mem::take(&mut plan.iteration.condition).into(),
                body: body.into(),
            },
            Op::LoadLocal(ready),
        ]);
        plan.iteration.condition = condition;
        plan.iteration.absent.extend(absent);
        Ok(Local {
            slot: pending,
            ty,
            mutable: false,
        })
    }

    /// A single fill may appear in many rows. Store it once and use ordinary
    /// implicit copies, reading borrowed source items while their loan is live.
    fn zip_longest_fill(
        &mut self,
        left: &Pipeline,
        right: &Pipeline,
        arg: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Local> {
        let value = match &arg.kind {
            Expression::NamedArgument(name, value) if name == "fill" => value,
            Expression::NamedArgument(name, _) => {
                return Err(arg
                    .at
                    .error(format!("zip_longest has no parameter named `{name}`")));
            }
            _ => arg,
        };
        let item_type = |plan: &Pipeline| copied_item(plan).unwrap_or_else(|| plan.item.ty.clone());
        let ty = item_type(left);
        let other = item_type(right);
        if ty != other {
            return Err(value.at.error(format!(
                "zip_longest with a fill requires matching item types, got {ty} and {other}"
            )));
        }
        if !copyable_through_reference(&ty) {
            return Err(value.at.error(format!(
                "zip_longest needs an implicitly copyable fill value; {ty} cannot be repeated"
            )));
        }
        let actual = self.owned_argument(value, Some(ty.clone()), ops)?;
        let actual = self.stored(actual, ops);
        self.same(Some(actual), Some(ty.clone()), &value.at)?;
        let slot = self.slot(ty.clone(), &value.at)?;
        ops.push(Op::StoreLocal(slot));
        Ok(Local {
            slot,
            ty,
            mutable: false,
        })
    }

    /// An exhausted zip_longest arm can be skipped for many more rows. Its
    /// cursor only steps on rows for which it actually produced an item.
    fn zip_longest_arm(
        &mut self,
        plan: &mut Pipeline,
        fill: Option<&Local>,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<u8> {
        if fill.is_none()
            && plan.item.ty.contains_reference()
            && !references::carriable(&plan.item.ty)
        {
            return Err(at.error(format!(
                "zip_longest cannot wrap {} in an Option; map to an owned item first",
                plan.item.ty
            )));
        }
        let pending = self.pipeline_pull_item(plan, fill, at)?;
        let ended = self.slot(Ty::Bool, at)?;
        ops.extend([Op::PushBool(false), Op::StoreLocal(ended)]);
        guard_end(plan, ended);
        plan.iteration
            .condition
            .extend([Op::Not, Op::StoreLocal(ended)]);
        plan.iteration.step = vec![
            Op::LoadLocal(ended),
            branch(vec![], std::mem::take(&mut plan.iteration.step)),
        ];
        if pending.ty.managed() {
            plan.iteration.step.push(Op::DropLocal(pending.slot));
        }
        if fill.is_none() {
            self.reissue_generator_item(plan);
            if let Some(&loan) = self.reference_locals.get(&plan.item.slot) {
                self.reference_locals.insert(pending.slot, loan);
            }
        }
        plan.iteration.target = pending.slot;
        plan.item = pending;
        Ok(ended)
    }

    /// In a generator body a generator's reference item takes its loan in
    /// the loop body (see `generator_loop_item`), which a pull moves into
    /// the condition. Uses of the item then follow a path that skips the
    /// loan, so the checker would find it live from the function header.
    /// A copy of the loan where the pulled item reaches the body keeps it
    /// starting at each item.
    fn reissue_generator_item(&mut self, plan: &mut Pipeline) {
        if self.yield_type.is_none() {
            return;
        }
        let Some(&item) = self.reference_locals.get(&plan.item.slot) else {
            return;
        };
        if !self.generator_items.contains(&item) {
            return;
        }
        let (root, mutable, parent) = (
            self.loans[item].root,
            self.loans[item].mutable,
            self.loans[item].parent,
        );
        let loan = self.new_loan(root, mutable, parent, &mut plan.iteration.body);
        self.loans[loan].dependencies = self.loans[item].dependencies.clone();
        if let Some(Op::Loan(fact)) = plan.iteration.body.last_mut() {
            *fact = self.loans[loan].clone();
        }
        self.generator_items.insert(loan);
        self.reference_locals.insert(plan.item.slot, loan);
    }

    /// Fuse two unadapted packed-column cursors. Their item loads are pure,
    /// non-trapping primitive reads, so checking both ends before either load
    /// is equivalent to the left-first pull protocol. Keep adapters and lent
    /// plans on that protocol: their callbacks, drops and externally visible
    /// cursor state cannot be reordered or replaced.
    fn pipeline_column_zip(
        &mut self,
        left: &mut Pipeline,
        right: &mut Pipeline,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<bool> {
        use crate::clist::ClistOp;

        fn column(plan: &Pipeline) -> Option<(u8, u8, u8, usize, Ty)> {
            if plan.lent
                || plan.pair.is_some()
                || !plan.iteration.absent.is_empty()
                || !plan.iteration.cleanup.is_empty()
            {
                return None;
            }
            let [
                Op::UseLoan(loan),
                Op::LoadLocal(index),
                Op::LoadLocal(length),
                Op::Lt,
            ] = plan.iteration.condition.as_slice()
            else {
                return None;
            };
            let [
                Op::UseLoan(body_loan),
                Op::LoadLocal(address),
                Op::LoadLocal(body_index),
                Op::Collection(CollectionOp::Clist(ClistOp::Load(ty))),
                Op::StoreLocal(target),
            ] = plan.iteration.body.as_slice()
            else {
                return None;
            };
            let [
                Op::LoadLocal(step_index),
                Op::PushInt(Value::I64(1)),
                Op::Integer(IntegerOp::WrappingAdd),
                Op::StoreLocal(next_index),
            ] = plan.iteration.step.as_slice()
            else {
                return None;
            };
            (loan == body_loan
                && index == body_index
                && index == step_index
                && index == next_index
                && *target == plan.item.slot)
                .then(|| (*index, *length, *address, *loan, ty.clone()))
        }
        let (Some(l), Some(r)) = (column(left), column(right)) else {
            return Ok(false);
        };
        let index = self.slot(Ty::I64, at)?;
        let length = self.slot(Ty::I64, at)?;
        let mut remaining = Vec::new();
        for (plan, (cursor, end, address, loan, ty)) in [(&mut *left, l), (&mut *right, r)] {
            let pointer = self.slot(Ty::I64, at)?;
            let count = self.slot(Ty::I64, at)?;
            // A source cursor stays in 0..=end. These differences cannot
            // overflow. Pointer arithmetic wraps bits just like ClistOp::Load;
            // no pointer is dereferenced until index < the remaining length.
            ops.extend([
                Op::UseLoan(loan),
                Op::LoadLocal(end),
                Op::LoadLocal(cursor),
                Op::Integer(IntegerOp::WrappingSub),
                Op::StoreLocal(count),
                Op::LoadLocal(address),
                Op::LoadLocal(cursor),
                Op::PushInt(Value::I64(crate::clist::width(&ty) as i64)),
                Op::Integer(IntegerOp::WrappingMul),
                Op::Integer(IntegerOp::WrappingAdd),
                Op::StoreLocal(pointer),
            ]);
            remaining.push(count);
            plan.iteration.body = vec![
                Op::UseLoan(loan),
                Op::LoadLocal(pointer),
                Op::LoadLocal(index),
                Op::Collection(CollectionOp::Clist(ClistOp::Load(ty))),
                Op::StoreLocal(plan.item.slot),
            ];
        }
        ops.extend([
            Op::LoadLocal(remaining[0]),
            Op::LoadLocal(remaining[1]),
            Op::Lt,
            branch(
                vec![Op::LoadLocal(remaining[0])],
                vec![Op::LoadLocal(remaining[1])],
            ),
            Op::StoreLocal(length),
            Op::PushInt(Value::I64(0)),
            Op::StoreLocal(index),
        ]);
        left.iteration.condition = vec![Op::LoadLocal(index), Op::LoadLocal(length), Op::Lt];
        left.iteration.step = vec![
            Op::LoadLocal(index),
            Op::PushInt(Value::I64(1)),
            Op::Integer(IntegerOp::WrappingAdd),
            Op::StoreLocal(index),
        ];
        right.iteration.step.clear();
        Ok(true)
    }

    fn note_position(&mut self, slot: u8) {
        self.slot_intervals.insert(
            slot,
            crate::interval::Interval {
                lo: 0,
                hi: i128::from(i64::MAX) - 1,
            },
        );
    }

    fn pipeline_pair_adapter(
        &mut self,
        mut left: Pipeline,
        method: &str,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Pipeline> {
        if method == "enumerate" && args.len() > 1 {
            return Err(at.error("enumerate takes an optional i64 start"));
        }
        if method == "zip_longest" && !(1..=2).contains(&args.len()) {
            return Err(
                at.error("zip_longest requires another iterable and an optional fill value")
            );
        }
        if method == "zip" && args.len() != 1 {
            return Err(at.error(format!("{method} requires one other iterable")));
        }
        self.pipeline_pack_pair(&mut left, at)?;
        let fields = if method == "enumerate"
            && args.is_empty()
            && let Some(collections::Enumeration::Cursor(counter)) = left.iteration.counter
        {
            // Only a reached item has an index. The cursor's length
            // fits i64, so every such position is strictly below MAX.
            self.note_position(counter);
            [
                Local {
                    slot: counter,
                    ty: Ty::I64,
                    mutable: false,
                },
                left.item.clone(),
            ]
        } else if method == "enumerate" {
            let counter = self.slot(Ty::I64, at)?;
            let first = self.slot(Ty::Bool, at)?;
            let zero_based = if let Some(start) = args.first() {
                let start = match &start.kind {
                    Expression::NamedArgument(name, value) if name == "start" => value,
                    _ => start,
                };
                self.interval = None;
                let actual = self.owned_argument(start, Some(Ty::I64), ops)?;
                self.same(actual, Some(Ty::I64), &start.at)?;
                self.operand_interval(start, &Ty::I64) == Some(crate::interval::Interval::point(0))
            } else {
                ops.push(Op::PushInt(Value::I64(0)));
                true
            };
            if zero_based && left.iteration.counter.is_some() {
                self.note_position(counter);
            }
            ops.extend([
                Op::StoreLocal(counter),
                Op::PushBool(true),
                Op::StoreLocal(first),
            ]);
            let mut advance = Vec::new();
            self.mark(at, &mut advance);
            advance.extend([
                Op::LoadLocal(counter),
                Op::PushInt(Value::I64(1)),
                Op::Add,
                Op::StoreLocal(counter),
            ]);
            left.iteration.body.extend([
                Op::LoadLocal(first),
                branch(vec![Op::PushBool(false), Op::StoreLocal(first)], advance),
            ]);
            [
                Local {
                    slot: counter,
                    ty: Ty::I64,
                    mutable: false,
                },
                left.item.clone(),
            ]
        } else {
            let mut right = self.pipeline_source(&args[0], ops)?;
            self.pipeline_pack_pair(&mut right, at)?;
            if method == "zip_longest" {
                let fill = args
                    .get(1)
                    .map(|arg| self.zip_longest_fill(&left, &right, arg, ops))
                    .transpose()?;
                let left_ended = self.zip_longest_arm(&mut left, fill.as_ref(), at, ops)?;
                let right_ended = self.zip_longest_arm(&mut right, fill.as_ref(), at, ops)?;
                left.iteration.condition.extend(right.iteration.condition);
                left.iteration.condition.extend([
                    Op::LoadLocal(left_ended),
                    branch(
                        vec![Op::LoadLocal(right_ended), Op::Not],
                        vec![Op::PushBool(true)],
                    ),
                ]);
                left.iteration.absent.extend(right.iteration.absent);
            } else if !self.pipeline_column_zip(&mut left, &mut right, at, ops)? {
                self.pipeline_pull(&mut left, at)?;
                self.pipeline_pull(&mut right, at)?;
                // The left item pulled when the right side ends is dropped. The
                // flag stops a resumed zip from pulling and dropping another.
                let mut absent = right.iteration.absent.clone();
                absent.push(Op::PushBool(false));
                let mut right_condition = right.iteration.condition;
                let ended = self.pipeline_end(at, ops)?;
                right_condition.push(branch(
                    vec![Op::PushBool(true)],
                    vec![
                        Op::PushBool(true),
                        Op::StoreLocal(ended),
                        Op::PushBool(false),
                    ],
                ));
                left.iteration
                    .condition
                    .push(branch(right_condition, absent));
                left.iteration.absent.extend(right.iteration.absent);
                guard_end(&mut left, ended);
            }
            left.iteration.body.extend(right.iteration.body);
            left.iteration.cleanup.extend(right.iteration.cleanup);
            left.iteration.step.extend(right.iteration.step);
            left.iteration.exact_len = None;
            left.resources.extend(right.resources);
            left.initialized.extend(right.initialized);
            left.empty.extend(right.empty);
            left.lent |= right.lent;
            left.borrowed.extend(right.borrowed);
            left.shared.extend(right.shared);
            left.resume.extend(right.resume);
            left.owned &= right.owned;
            left.loans.extend(right.loans);
            [left.item.clone(), right.item]
        };
        let types: Vec<_> = fields.iter().map(|f| f.ty.clone()).collect();
        if Ty::identity_names_exceed_limit(&types) || types.iter().any(|ty| ty.layout_depth() >= 64)
        {
            return Err(at.error("type nesting exceeds the implementation limit of 64"));
        }
        left.item.ty = crate::sum::tuple(types);
        left.pair = Some(fields);
        Ok(left)
    }

    /// One loop over both sides: a `second` flag selects which side's
    /// condition, body, and step run. Each side's item moves into shared
    /// slots, so the consumer's body is emitted once.
    fn pipeline_chain(
        &mut self,
        mut left: Pipeline,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Pipeline> {
        let [other] = args else {
            return Err(at.error("chain requires one other iterable"));
        };
        let second = self.slot(Ty::Bool, at)?;
        ops.extend([Op::PushBool(false), Op::StoreLocal(second)]);
        let mut right = self.pipeline_source(other, ops)?;
        if right.item.ty != left.item.ty {
            return Err(other.at.error(format!(
                "chain requires both sides to yield the same item type; the first yields {}, the second yields {}",
                type_name(Some(left.item.ty.clone())),
                type_name(Some(right.item.ty.clone())),
            )));
        }
        self.pipeline_split_pair(&mut left, at)?;
        self.pipeline_split_pair(&mut right, at)?;
        let fields = |plan: &Pipeline| {
            plan.pair
                .as_ref()
                .map_or_else(|| vec![plan.item.clone()], |pair| pair.to_vec())
        };
        let (left_fields, right_fields) = (fields(&left), fields(&right));
        let mut shared = Vec::new();
        let mut left_moves = Vec::new();
        let mut right_moves = Vec::new();
        let mut step = Vec::new();
        let mut chained_loans = Vec::new();
        let mut item_joins = Vec::new();
        for (l, r) in left_fields.iter().zip(&right_fields) {
            let slot = self.slot(l.ty.clone(), at)?;
            let load = |local: &Local| {
                if local.ty.affine() {
                    Op::MoveLocal(local.slot)
                } else {
                    Op::LoadLocal(local.slot)
                }
            };
            left_moves.extend([load(l), Op::StoreLocal(slot)]);
            right_moves.extend([load(r), Op::StoreLocal(slot)]);
            if l.ty.managed() {
                step.push(Op::DropLocal(slot));
            }
            // A borrowed item keeps both sources' loans live wherever it is used.
            let origins: Vec<usize> = [l.slot, r.slot]
                .iter()
                .filter_map(|slot| self.reference_locals.get(slot).copied())
                .collect();
            if origins
                .iter()
                .any(|origin| self.strict_streaming_origin(*origin))
            {
                let join = self.chain_item_join(
                    at,
                    [l, r],
                    [&mut left, &mut right],
                    [&mut left_moves, &mut right_moves],
                    &mut item_joins,
                )?;
                self.reference_locals.insert(slot, join);
            } else if let Some(&first) = origins.first() {
                // A reborrow of the first origin, not a loan of the shared
                // slot, so the slot can be reassigned for the next item.
                let mut marker = Vec::new();
                let (root, mutable) = (self.loans[first].root, self.loans[first].mutable);
                let loan = self.new_loan(root, mutable, Some(first), &mut marker);
                self.loans[loan].precise = false;
                let mut extra_origins = Vec::new();
                for origin in origins.into_iter().skip(1) {
                    extra_origins.push(origin);
                    let inherited = self.loans[origin].dependencies.clone();
                    self.loans[loan].dependencies.push(origin);
                    self.loans[loan].dependencies.extend(inherited);
                }
                if !extra_origins.is_empty() {
                    self.pipeline.extra_item_origins.insert(loan, extra_origins);
                }
                let Some(Op::Loan(fact)) = marker.last_mut() else {
                    unreachable!()
                };
                *fact = self.loans[loan].clone();
                if self.yield_type.is_some() {
                    self.emit_generator_item_loans(loan, ops);
                }
                ops.extend(marker);
                chained_loans.push(loan);
                self.reference_locals.insert(slot, loan);
            }
            shared.push(Local {
                slot,
                ty: l.ty.clone(),
                mutable: false,
            });
        }
        let switch = [Op::PushBool(true), Op::StoreLocal(second)];
        let mut left_ended = left.iteration.step.clone();
        left_ended.extend(switch.clone());
        // The flag is true here; a split first loop reads false and ends.
        left_ended.extend([
            Op::LoadLocal(second),
            branch(vec![Op::Continue], vec![Op::Break]),
        ]);
        let (l, r) = (left.iteration, right.iteration);
        let mut first_ended = r.absent.clone();
        first_ended.push(Op::PushBool(true));
        // Every condition path initializes the second side's pending item, as
        // `take` and `zip` do: a generator's body moves it (issue #920).
        let mut second_absent = r.absent.clone();
        second_absent.push(Op::PushBool(false));
        let mut first_exhausted = switch.to_vec();
        first_exhausted.extend([
            Op::LoadLocal(second),
            branch(r.condition.clone(), second_absent),
        ]);
        let mut first = l.condition;
        first.push(branch(first_ended, first_exhausted));
        let mut later = l.absent.clone();
        later.extend(r.condition);
        let mut left_body = redirect_breaks(l.body, &left_ended);
        left_body.extend(left_moves);
        let mut right_body = r.body;
        right_body.extend(right_moves);
        let mut absent = l.absent;
        absent.extend(r.absent);
        let mut cleanup = l.cleanup;
        cleanup.extend(r.cleanup);
        // Even an exhausted or skipped pull produces a loan-free Nothing.
        // Define its neutral join on those paths too, so a returned option
        // cannot make that join live before its initialized placeholder.
        absent.extend(item_joins.iter().cloned());
        let mut condition = vec![Op::LoadLocal(second), branch(later, first)];
        condition.extend(item_joins.iter().cloned());
        let mut steps = vec![Op::LoadLocal(second), branch(r.step, l.step)];
        steps.extend(step);
        // Saturate: a later `take` may still bound a sum above i64.MAX.
        let exact_len = l.exact_len.zip(r.exact_len).map(|(a, b)| {
            let mut fits = b.clone();
            fits.push(Op::PushInt(Value::I64(i64::MAX)));
            fits.extend(a.clone());
            fits.extend([Op::Sub, Op::Gt]);
            let mut sum = a;
            sum.extend(b);
            sum.push(Op::Add);
            fits.push(branch(vec![Op::PushInt(Value::I64(i64::MAX))], sum));
            fits
        });
        left.iteration = Iteration {
            counter: None,
            exact_len,
            cleanup,
            condition,
            absent,
            body: {
                let mut body = vec![Op::LoadLocal(second), branch(right_body, left_body)];
                body.extend(item_joins);
                body
            },
            step: steps,
            target: shared[0].slot,
        };
        left.item = if shared.len() == 2 {
            Local {
                slot: shared[0].slot,
                ty: left.item.ty.clone(),
                mutable: false,
            }
        } else {
            shared[0].clone()
        };
        left.pair = (shared.len() == 2).then(|| [shared[0].clone(), shared[1].clone()]);
        left.resources.extend(right.resources);
        left.initialized.extend(right.initialized);
        left.empty.extend(right.empty);
        left.lent |= right.lent;
        left.borrowed.extend(right.borrowed);
        left.shared.extend(right.shared);
        left.resume.extend(right.resume);
        left.split = Some(second);
        left.owned &= right.owned;
        left.loans.extend(right.loans);
        left.loans.extend(chained_loans);
        left.depth = left.depth.max(right.depth + 1);
        Ok(left)
    }

    /// Joins reference-carrying items only after the selected source poll.
    /// Each branch has its own child loan, like an if/match value. Ending the
    /// other arm does not erase an older item carried across a later poll:
    /// Joined::Arm keeps that loan while the join or its descendants are live.
    fn chain_item_join(
        &mut self,
        at: &Token,
        items: [&Local; 2],
        plans: [&mut Pipeline; 2],
        mut moves: [&mut Vec<Op>; 2],
        output: &mut Vec<Op>,
    ) -> Result<usize> {
        let referent = self.absent_referent(at)?;
        let join = self.new_loan(referent, items[0].ty.carries_mutable_loan(), None, output);
        let mut arms: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
        for ((index, local), plan) in items.into_iter().enumerate().zip(plans) {
            if let Some(&origin) = self.reference_locals.get(&local.slot) {
                // A nested chain's placeholder is not a real referent. Attach
                // each new arm beside its selected leaf arm instead, avoiding
                // an outer member whose parent is the inner join itself. Mirror
                // direct item loans too: zip moves the body into a pull loop,
                // whose exhausted path can bypass those body-only markers.
                let leaves = self
                    .holders
                    .get(&origin)
                    .map(|holder| holder.assigned.clone());
                let mut aliases = HashMap::default();
                for parent in leaves.clone().unwrap_or_else(|| vec![origin]) {
                    let mut marker = Vec::new();
                    let arm = self.new_loan(
                        self.loans[parent].root,
                        self.loans[parent].mutable,
                        Some(parent),
                        &mut marker,
                    );
                    self.loans[arm].holder = Some(crate::ownership::Assigned {
                        holder: join,
                        kind: crate::ownership::Joined::Arm,
                    });
                    aliases.insert(parent, self.loans[arm].clone());
                    if leaves.is_none() {
                        moves[index].push(Op::Loan(self.loans[arm].clone()));
                    }
                    arms[index].push(arm);
                }
                if !aliases.is_empty() {
                    let iteration = &mut plan.iteration;
                    iteration.condition = chain_leaf_aliases(&iteration.condition, &aliases);
                    iteration.body = chain_leaf_aliases(&iteration.body, &aliases);
                    iteration.step = chain_leaf_aliases(&iteration.step, &aliases);
                    iteration.absent = chain_leaf_aliases(&iteration.absent, &aliases);
                }
            }
        }
        for (index, body) in moves.iter_mut().enumerate() {
            body.extend(arms[1 - index].iter().copied().map(Op::EndLoan));
        }
        self.holders.insert(
            join,
            references::Holder {
                assigned: arms.into_iter().flatten().collect(),
                ..Default::default()
            },
        );
        self.pipeline.streaming_items.insert(join);
        Ok(join)
    }

    /// One loop whose condition pulls outer items until the callback's
    /// source yields one. `active` says whether the inner source's state
    /// holds a value; between outer items those slots are empty.
    fn pipeline_flat_map(
        &mut self,
        mut outer: Pipeline,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Pipeline> {
        let [argument] = args else {
            return Err(at.error("flat_map requires one argument"));
        };
        let callback = self.pipeline_callback(argument, ops)?;
        outer.owned &= !self.callback_borrows(&callback);
        let active = self.slot(Ty::Bool, at)?;
        ops.extend([Op::PushBool(false), Op::StoreLocal(active)]);
        let items = self.pipeline_arguments(&outer, at);
        let not_a_source = || {
            argument.at.error(
                "flat_map callbacks must return an owned list, set, dict, str, bytes, range, or generator",
            )
        };
        let not_iterable = |ty: &Ty| {
            ty.contains_reference()
                || (ty.element().is_none() && super::byte_buffers::byte_buffer(ty).is_none())
        };
        let mut fetch = Vec::new();
        let call = match &callback {
            Callback::Value(callee) => {
                let Expression::Name(function) = &callee.kind else {
                    unreachable!()
                };
                let call = Expr {
                    at: argument.at.clone(),
                    kind: Expression::Call(function.clone(), items),
                };
                if self
                    .expression_type_hint(&call)
                    .is_some_and(|ty| not_iterable(&ty))
                {
                    return Err(not_a_source());
                }
                call
            }
            // The spliced body yields the inner source, which the inner
            // iteration then moves out of its slot like an owned local.
            Callback::Spliced(splice) => {
                let ty = self
                    .splice_call(splice, &items, &mut fetch)?
                    .ok_or_else(not_a_source)?;
                if not_iterable(&ty) {
                    return Err(not_a_source());
                }
                let slot = self.slot(ty.clone(), &argument.at)?;
                fetch.push(Op::StoreLocal(slot));
                let name = format!("<pipeline inner source {slot}>");
                self.bind(
                    name.clone(),
                    Local {
                        slot,
                        ty,
                        mutable: false,
                    },
                );
                Expr {
                    at: argument.at.clone(),
                    kind: Expression::Name(name),
                }
            }
        };
        let inner_start = self.parameters + self.locals.len();
        let inner = self.pipeline_raw_source(&call, &mut fetch)?;
        let inner_fields = inner
            .pair
            .as_ref()
            .map_or_else(|| vec![inner.item.clone()], |pair| pair.to_vec());
        if inner_fields
            .iter()
            .any(|field| field.ty.contains_reference())
            || !inner.owned
        {
            return Err(not_a_source());
        }
        // State the fetch initializes persists across items: it starts empty
        // and is emptied again once the inner source is exhausted.
        let state: Vec<u8> = inner
            .initialized
            .iter()
            .copied()
            .filter(|&slot| slot as usize >= inner_start)
            .collect();
        ops.extend(state.iter().copied().map(Op::EmptyLocal));
        outer.empty.extend(state.iter().copied());
        outer.split = None;
        let mut release = inner.iteration.cleanup.clone();
        for &slot in &state {
            if self.locals[slot as usize - self.parameters].managed() {
                release.push(Op::DropLocal(slot));
            }
            release.push(Op::EmptyLocal(slot));
        }
        release.extend([Op::PushBool(false), Op::StoreLocal(active)]);
        let ready = self.slot(Ty::Bool, at)?;
        let o = outer.iteration;
        let i = inner.iteration;
        let mut produced = i.condition;
        produced.push(branch(
            vec![Op::PushBool(true), Op::StoreLocal(ready), Op::Break],
            release,
        ));
        let mut pull = vec![Op::LoadLocal(active), branch(produced, vec![])];
        pull.extend(o.condition);
        pull.push(branch(vec![], vec![Op::Break]));
        pull.extend(o.body);
        pull.extend(fetch);
        pull.extend(o.step);
        pull.extend([Op::PushBool(true), Op::StoreLocal(active)]);
        // Inner condition state is initialized on every exit from the pull.
        let mut condition = i.absent.clone();
        condition.extend([
            Op::PushBool(false),
            Op::StoreLocal(ready),
            Op::Loop {
                condition: vec![Op::PushBool(true)].into(),
                body: pull.into(),
            },
            Op::LoadLocal(ready),
        ]);
        let mut absent = i.absent;
        absent.extend(o.absent);
        let mut cleanup = o.cleanup;
        if !i.cleanup.is_empty() {
            cleanup.extend([Op::LoadLocal(active), branch(i.cleanup, vec![])]);
        }
        outer.iteration = Iteration {
            counter: None,
            exact_len: None,
            cleanup,
            condition,
            absent,
            body: i.body,
            step: i.step,
            target: i.target,
        };
        outer.item = inner.item;
        outer.pair = inner.pair;
        outer.resources.extend(inner.resources);
        outer.owned &= inner.owned;
        outer.lent |= inner.lent;
        outer.borrowed.extend(inner.borrowed);
        outer.shared.extend(inner.shared);
        outer.resume.extend(inner.resume);
        Ok(outer)
    }

    /// `filter_value(v)` evaluates `v` once at construction and lowers
    /// `item == v` into the loop, so it accepts exactly the operands `==`
    /// accepts and calls nothing. A borrowed item reads through its
    /// reference; for borrowed items `v` may itself be a shared `&T`, whose
    /// loan is held like a borrowed source's until the pipeline ends.
    fn pipeline_filter_value(
        &mut self,
        plan: &mut Pipeline,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        if plan.pair.is_some() {
            return Err(at.error(
                "filter_value does not accept pair items; use filter with a two-parameter predicate",
            ));
        }
        let (borrowed, target) = match &plan.item.ty {
            Ty::Ref(inner, _) => (true, (**inner).clone()),
            ty => (false, ty.clone()),
        };
        let mut loan = None;
        let value_ty = match args {
            [] => {
                if target != Ty::Bool {
                    return Err(at.error(format!(
                        "filter_value() keeps items equal to True, but this pipeline yields {}; pass the value to keep",
                        type_name(Some(plan.item.ty.clone()))
                    )));
                }
                ops.push(Op::PushBool(true));
                Ty::Bool
            }
            [argument] => {
                let value = match &argument.kind {
                    Expression::NamedArgument(name, value) if name == "value" => value,
                    Expression::NamedArgument(name, _) => {
                        return Err(argument
                            .at
                            .error(format!("filter_value has no parameter named `{name}`")));
                    }
                    _ => argument,
                };
                let shared = Ty::Ref(Ty::arc(target.clone()), false);
                let by_reference = borrowed
                    && (matches!(&ungroup(value).kind, Expression::Unary(op, _) if op == "&")
                        || matches!(self.expression_type_hint(value), Some(Ty::Ref(..))));
                let expected = if by_reference {
                    shared.clone()
                } else {
                    target.clone()
                };
                let actual = self.owned_argument(value, Some(expected.clone()), ops)?;
                if actual.as_ref() != Some(&expected) {
                    let accepted = if borrowed {
                        format!("{} or {}", type_name(Some(target.clone())), shared)
                    } else {
                        type_name(Some(target.clone()))
                    };
                    return Err(value.at.error(format!(
                        "filter_value compares {} items with a {} value; it requires {accepted}",
                        type_name(Some(plan.item.ty.clone())),
                        type_name(actual),
                    )));
                }
                if by_reference {
                    plan.owned = false;
                    loan = Some(self.reference_origin(value, ops)?);
                }
                expected
            }
            _ => return Err(at.error("filter_value takes at most one value")),
        };
        let slot = self.slot(value_ty.clone(), at)?;
        ops.push(Op::StoreLocal(slot));
        if let Some(loan) = loan {
            self.bind_reference(slot, loan, false, ops);
        }
        let name = |slot: u8| Expr {
            at: at.clone(),
            kind: Expression::Name(format!("<pipeline value {slot}>")),
        };
        let deref = |e: Expr| Expr {
            at: at.clone(),
            kind: Expression::Unary("*".into(), Box::new(e)),
        };
        let value_is_reference = matches!(value_ty, Ty::Ref(..));
        // Named for diagnostics such as a conflicting read through it.
        let argument = "filter_value argument".to_string();
        self.bind(
            argument.clone(),
            Local {
                slot,
                ty: value_ty,
                mutable: false,
            },
        );
        self.bind(
            format!("<pipeline value {}>", plan.item.slot),
            plan.item.clone(),
        );
        let item = name(plan.item.slot);
        let item = if borrowed { deref(item) } else { item };
        let value = Expr {
            at: at.clone(),
            kind: Expression::Name(argument),
        };
        let value = if value_is_reference {
            deref(value)
        } else {
            value
        };
        let equal = Expr {
            at: at.clone(),
            kind: Expression::Binary("==".into(), Box::new(item), Box::new(value)),
        };
        let output = self.expr(&equal, &mut plan.iteration.body)?;
        self.same(output, Some(Ty::Bool), at)?;
        plan.iteration.exact_len = None;
        let mut rejected = plan.iteration.step.clone();
        rejected.push(Op::Continue);
        plan.iteration.body.push(branch(vec![], rejected));
        Ok(())
    }

    fn pipeline_value_ops(&self, plan: &Pipeline) -> Vec<Op> {
        let load = |local: &Local| {
            if local.ty.affine() {
                Op::MoveLocal(local.slot)
            } else {
                Op::LoadLocal(local.slot)
            }
        };
        if let Some(pair) = &plan.pair {
            let Ty::Enum(tuple) = &plan.item.ty else {
                unreachable!()
            };
            vec![
                load(&pair[0]),
                load(&pair[1]),
                Op::Enum(crate::sum::EnumOp::New(tuple.clone(), 0)),
            ]
        } else {
            vec![load(&plan.item)]
        }
    }

    fn pipeline_callback(&mut self, callback: &Expr, ops: &mut Vec<Op>) -> Result<Callback> {
        // A parallel worker calls its captured callbacks in place: each
        // chunk's pipeline borrows the worker's shared environment.
        if let Expression::Name(n) = &ungroup(callback).kind
            && n.starts_with(parallel::CALLBACK)
            && self.names.contains_key(n)
        {
            return Ok(Callback::Value(callback.clone()));
        }
        if let Expression::Name(n) = &ungroup(callback).kind
            && self.sigs.contains_key(n)
            && !self.names.contains_key(n)
        {
            return Ok(Callback::Value(callback.clone()));
        }
        let ty = if let Expression::Anonymous(function) = &ungroup(callback).kind {
            if let Some(body) = splice::spliceable(function, &self.names) {
                return self.splice_callback(function, body, &callback.at, ops);
            }
            self.closure_value(function, &callback.at, ops)?
        } else {
            self.value(callback, ops)?
        };
        // Every reusable callable form is accepted: a stored capture-free
        // closure is a code address (`Callable`), like a named function.
        match &ty {
            Ty::Closure(c) if !c.once => {}
            Ty::BoxedCallable(_, mode) if *mode != crate::op::BoxedMode::Once => {}
            Ty::Callable(_) => {}
            ty => return Err(callback.at.error(pipeline_callback_rejection(ty))),
        }
        let slot = self.slot(ty.clone(), &callback.at)?;
        ops.push(Op::StoreLocal(slot));
        let source = match &ungroup(callback).kind {
            Expression::Name(n) => Some(n.clone()),
            _ => None,
        };
        self.pipeline
            .callbacks
            .insert(slot, (callback.at.clone(), source));
        let name = format!("<pipeline callback {slot}>");
        self.bind(
            name.clone(),
            Local {
                slot,
                ty,
                mutable: true,
            },
        );
        Ok(Callback::Value(Expr {
            at: callback.at.clone(),
            kind: Expression::Name(name),
        }))
    }

    fn pipeline_call(
        &mut self,
        callback: &Callback,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let callback = match callback {
            Callback::Spliced(splice) => return self.splice_call(splice, args, ops),
            Callback::Value(callback) => callback,
        };
        if let Expression::Name(n) = &callback.kind
            && self.sigs.contains_key(n)
            && !self.names.contains_key(n)
        {
            return self.expr(
                &Expr {
                    at: callback.at.clone(),
                    kind: Expression::Call(n.clone(), args.to_vec()),
                },
                ops,
            );
        }
        self.call_value(callback, args, ops)
    }

    pub(super) fn finish_pipeline(&self, plan: &Pipeline, ops: &mut Vec<Op>) {
        ops.extend(plan.resume.iter().cloned());
        ops.extend(plan.iteration.cleanup.iter().cloned());
        ops.extend(plan.loans.iter().copied().map(Op::UseLoan));
        self.drop_pipeline_resources(plan, ops);
    }

    fn drop_pipeline_resources(&self, plan: &Pipeline, ops: &mut Vec<Op>) {
        for &slot in plan.resources.iter().rev() {
            if self.locals[slot as usize - self.parameters].managed() {
                ops.push(Op::DropLocal(slot));
            }
        }
    }

    /// Loan for a reference item returned in `Option[&T]` or `Option[&mut T]`
    /// by `next` or `find`: borrows the pipeline's source, not the pipeline.
    fn pipeline_item_loan(&self, plan: &Pipeline) -> Option<usize> {
        match &plan.item.ty {
            Ty::Ref(inner, _) if inner.storage_barrier().is_none() => self
                .reference_locals
                .get(&plan.item.slot)
                .copied()
                .or_else(|| plan.loans.last().copied()),
            _ => None,
        }
    }

    /// Derive the returned option's loan from a borrowed item's loan so the
    /// source stays borrowed past pipeline teardown.
    fn emit_pipeline_item_loan(&mut self, item: usize, ops: &mut Vec<Op>) {
        let (root, mutable) = (self.loans[item].root, self.loans[item].mutable);
        let loan = self.new_loan(root, mutable, Some(item), ops);
        self.loans[loan].precise = false;
        if let Some(Op::Loan(fact)) = ops.last_mut() {
            *fact = self.loans[loan].clone();
        }
    }

    /// Emit `Op::Loan` for every `generator_items` loan reachable from
    /// `origin` (walking `parent`, `extra_item_origins`, and `holders`) so
    /// 0-iteration paths through `find` inside a generator body never leave a
    /// generator item's loan uninitialized before an earlier `yield`.
    fn emit_generator_item_loans(&self, origin: usize, ops: &mut Vec<Op>) {
        let mut pending = vec![origin];
        let mut seen = HashSet::default();
        let mut emitted = Vec::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if self.generator_items.contains(&id) {
                emitted.push(id);
            }
            if let Some(parent) = self.loans[id].parent {
                pending.push(parent);
            }
            if let Some(extra) = self.pipeline.extra_item_origins.get(&id) {
                pending.extend(extra.iter().copied());
            }
            if let Some(holder) = self.holders.get(&id) {
                pending.extend(holder.assigned.iter().copied());
            }
        }
        emitted.sort_unstable();
        for id in emitted {
            ops.push(Op::Loan(self.loans[id].clone()));
        }
    }

    /// A flag recording that an adapter has stopped for good. See `guard_end`.
    fn pipeline_end(&mut self, at: &Token, ops: &mut Vec<Op>) -> Result<u8> {
        let ended = self.slot(Ty::Bool, at)?;
        ops.extend([Op::PushBool(false), Op::StoreLocal(ended)]);
        self.pipeline.ends.insert(ended);
        Ok(ended)
    }

    /// `next(p)` on the creator's `mut` binding: one step of the plan, in
    /// place. The plan's slots keep its progress, so a later `next`, loop or
    /// terminal continues after the item taken here.
    pub(super) fn pipeline_next(
        &mut self,
        local: &Local,
        place: &Expr,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let mut loans = Vec::new();
        let plan = if let Ty::Iter(_, id) = local.ty {
            if !local.mutable {
                return Err(
                    at.error("next requires a mutable pipeline binding; declare it with `mut`")
                );
            }
            let plan = self
                .pipeline
                .plans
                .get(id)
                .cloned()
                .ok_or_else(|| at.error("iterator pipeline has no local source plan"))?;
            self.mark(at, ops);
            advance_local(local.slot, ops);
            plan
        } else {
            // A lent parameter: the step runs through a borrow of it, which
            // conflicts with a consumer or binding still holding it.
            let start = ops.len();
            let plan = self.lent_plan(place, ops)?;
            loans.extend(ops[start..].iter().filter_map(|op| match op {
                Op::Loan(loan) => Some(loan.id),
                _ => None,
            }));
            plan
        };
        // A reference item borrows what the pipeline borrows: the returned
        // option derives its loan from the item's, so it keeps the source
        // borrowed, and a lent pipeline's item stays inside the call
        // (issue #872).
        let item_loan = self.pipeline_item_loan(&plan);
        if item_loan.is_none()
            && let Some(barrier) = plan.item.ty.storage_barrier()
        {
            if barrier == crate::op::StorageBarrier::Reference {
                return Err(at.error(format!(
                    "next returns `Option[&T]` only for an item that is itself a reference; this item is {}, which holds a reference inside it; map to an owned value first, or unpack a pair in a `for` loop",
                    type_name(Some(plan.item.ty.clone()))
                )));
            }
            return Err(at.error(barrier.message("a next result; map to an owned value first")));
        }
        self.pipeline.resumed_ends.extend(
            plan.resources
                .iter()
                .filter(|slot| self.pipeline.ends.contains(slot)),
        );
        let ty = crate::sum::option(plan.item.ty.clone());
        let Ty::Enum(option) = &ty else {
            unreachable!()
        };
        let result = self.slot(ty.clone(), at)?;
        ops.extend([
            Op::Enum(crate::sum::EnumOp::New(option.clone(), 0)),
            Op::StoreLocal(result),
        ]);
        let mut body = plan.iteration.body.clone();
        body.extend(self.pipeline_value_ops(&plan));
        body.extend([
            Op::Enum(crate::sum::EnumOp::New(option.clone(), 1)),
            Op::StoreLocal(result),
        ]);
        // The step runs before leaving, so the next pull starts after this item.
        body.extend(plan.iteration.step.iter().cloned());
        body.push(Op::Break);
        let condition = plan.iteration.condition.clone();
        ops.push(Op::Loop {
            condition: condition.into(),
            body: body.into(),
        });
        ops.extend(plan.loans.iter().chain(&loans).copied().map(Op::UseLoan));
        if let Some(item) = item_loan {
            self.emit_pipeline_item_loan(item, ops);
        }
        ops.push(Op::MoveLocal(result));
        Ok(ty)
    }

    pub(super) fn pipeline_iteration(
        &mut self,
        names: &[String],
        e: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let mut plan = self.pipeline(e, ops)?;
        if names.len() == 2
            && let Some(pair) = &plan.pair
        {
            if names[0] == names[1] && names[0] != "_" {
                return Err(e.at.error("duplicate unpacking binding"));
            }
            for (name, local) in names.iter().zip(pair) {
                if name != "_" {
                    self.bind(name.clone(), local.clone());
                }
            }
        } else if names.len() == 1 {
            if plan
                .pair
                .as_ref()
                .is_some_and(|pair| pair.iter().any(|field| matches!(field.ty, Ty::Ref(..))))
            {
                return Err(e
                    .at
                    .error("a borrowed pair pipeline requires two unpacked bindings"));
            }
            self.pipeline_pack_pair(&mut plan, &e.at)?;
            self.bind(names[0].clone(), plan.item.clone());
        } else {
            self.pipeline_pack_pair(&mut plan, &e.at)?;
            let source = format!("<pipeline unpack {} {}>", e.at.line, e.at.column);
            self.bind(source.clone(), plan.item.clone());
            self.unpack_iteration_bindings(
                names,
                None,
                &Expr {
                    at: e.at.clone(),
                    kind: Expression::Name(source.clone()),
                },
                &mut plan.iteration.body,
            )?;
            self.names.remove(&source);
        }
        // Consumers own every source/callback slot, including slots initialized
        // earlier by a local pipeline binding.
        let mut cleanup = Vec::new();
        self.finish_pipeline(&plan, &mut cleanup);
        let mut iteration = plan.iteration;
        iteration.cleanup = cleanup;
        Ok(iteration)
    }

    pub(super) fn pipeline_terminal(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if name == "generator" {
            if !args.is_empty() {
                return Err(base.at.error("generator takes no arguments"));
            }
            return self.pipeline_generator(base, ops).map(Some);
        }
        self.pipeline_consume(base, name, args, ops)
    }

    fn pipeline_consume(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if matches!(name, "collect" | "try_collect") {
            return self.pipeline_collect(base, name, args, None, ops).map(Some);
        }
        if name == "sum" {
            let seed = match args {
                [] => None,
                [arg] => match &arg.kind {
                    Expression::NamedArgument(name, value) if name == "start" => {
                        Some(value.as_ref())
                    }
                    Expression::NamedArgument(name, _) => {
                        return Err(arg
                            .at
                            .error(format!("unknown named argument `{name}` for sum")));
                    }
                    _ => Some(arg),
                },
                _ => return Err(base.at.error("sum takes at most one start")),
            };
            return self
                .serial_sum(base, seed, None, false, &base.at, ops)
                .map(Some);
        }
        if matches!(name, "min" | "max") {
            return self.pipeline_extremum(base, name, args, ops).map(Some);
        }
        let start = self.locals.len();
        let saved = self.names.clone();
        let plan = self.pipeline_source(base, ops)?;
        let items = self.pipeline_arguments(&plan, &base.at);
        let mut body = plan.iteration.body.clone();
        let mut result_loan = None;
        let output = match (name, args) {
            ("fold", [initial, callback]) => {
                let ty = self.value(initial, ops)?;
                let slot = self.slot(ty.clone(), &initial.at)?;
                ops.push(Op::StoreLocal(slot));
                let acc = format!("<pipeline accumulator {slot}>");
                self.bind(
                    acc.clone(),
                    Local {
                        slot,
                        ty: ty.clone(),
                        mutable: true,
                    },
                );
                let callback = self.pipeline_callback(callback, ops)?;
                let actual = self.pipeline_call(
                    &callback,
                    &[Expr {
                        at: initial.at.clone(),
                        kind: Expression::Name(acc),
                    }]
                    .into_iter()
                    .chain(items.clone())
                    .collect::<Vec<_>>(),
                    &mut body,
                )?;
                // A unit callback result pushes the unit word to store.
                let actual = self.stored(actual, &mut body);
                self.same(Some(actual), Some(ty.clone()), callback.at())?;
                body.push(Op::StoreLocal(slot));
                Some((ty, slot))
            }
            ("try_fold", [initial, callback]) => {
                let accumulator_ty = self.value(initial, ops)?;
                let accumulator = self.slot(accumulator_ty.clone(), &initial.at)?;
                ops.push(Op::StoreLocal(accumulator));
                let acc_name = format!("<pipeline accumulator {accumulator}>");
                self.bind(
                    acc_name.clone(),
                    Local {
                        slot: accumulator,
                        ty: accumulator_ty.clone(),
                        mutable: true,
                    },
                );
                let callback = self.pipeline_callback(callback, ops)?;
                let mut call = Vec::new();
                let result = self.pipeline_call(
                    &callback,
                    &[Expr {
                        at: initial.at.clone(),
                        kind: Expression::Name(acc_name),
                    }]
                    .into_iter()
                    .chain(items.clone())
                    .collect::<Vec<_>>(),
                    &mut call,
                )?;
                let Some(ty @ Ty::Enum(_)) = result else {
                    return Err(callback
                        .at()
                        .error("try_fold callbacks must return Result[Accumulator, Error]"));
                };
                let success = result_payload(&ty).ok_or_else(|| {
                    callback
                        .at()
                        .error("try_fold callbacks must return Result[Accumulator, Error]")
                })?;
                self.same(Some(success), Some(accumulator_ty.clone()), callback.at())?;
                let Ty::Enum(result_type) = &ty else {
                    unreachable!()
                };
                let slot = self.slot(ty.clone(), &base.at)?;
                ops.extend([
                    if accumulator_ty.affine() {
                        Op::MoveLocal(accumulator)
                    } else {
                        Op::LoadLocal(accumulator)
                    },
                    Op::Enum(crate::sum::EnumOp::New(result_type.clone(), 0)),
                    Op::StoreLocal(slot),
                ]);
                body.extend([
                    Op::MoveLocal(slot),
                    Op::Enum(crate::sum::EnumOp::Take(result_type.clone(), 0, 0)),
                    Op::StoreLocal(accumulator),
                ]);
                body.extend(call);
                body.extend([
                    Op::StoreLocal(slot),
                    Op::LoadLocal(slot),
                    Op::Enum(crate::sum::EnumOp::Tag(result_type.clone())),
                    Op::PushInt(Value::I64(1)),
                    Op::Eq,
                    branch(vec![Op::Break], vec![]),
                ]);
                Some((ty, slot))
            }
            ("try_for_each", [callback]) => {
                let callback = self.pipeline_callback(callback, ops)?;
                let result = self.pipeline_call(&callback, &items, &mut body)?;
                let Some(ty @ Ty::Enum(_)) = result else {
                    return Err(callback
                        .at()
                        .error("try_for_each callbacks must return Result[(), Error]"));
                };
                let success = result_payload(&ty).ok_or_else(|| {
                    callback
                        .at()
                        .error("try_for_each callbacks must return Result[(), Error]")
                })?;
                self.same(Some(success), Some(Ty::Unit), callback.at())?;
                let Ty::Enum(result_type) = &ty else {
                    unreachable!()
                };
                let slot = self.slot(ty.clone(), &base.at)?;
                ops.extend([
                    Op::PushUnit,
                    Op::Enum(crate::sum::EnumOp::New(result_type.clone(), 0)),
                    Op::StoreLocal(slot),
                ]);
                body.extend([
                    Op::StoreLocal(slot),
                    Op::LoadLocal(slot),
                    Op::Enum(crate::sum::EnumOp::Tag(result_type.clone())),
                    Op::PushInt(Value::I64(1)),
                    Op::Eq,
                    branch(vec![Op::Break], vec![]),
                ]);
                Some((ty, slot))
            }
            ("count", []) => {
                let slot = self.slot(Ty::I64, &base.at)?;
                ops.extend([Op::PushInt(Value::I64(0)), Op::StoreLocal(slot)]);
                body.extend([
                    Op::LoadLocal(slot),
                    Op::PushInt(Value::I64(1)),
                    Op::Add,
                    Op::StoreLocal(slot),
                ]);
                Some((Ty::I64, slot))
            }
            ("any" | "all", []) => {
                // Like `filter_value()`, the no-argument form tests the item itself.
                let borrowed = matches!(&plan.item.ty, Ty::Ref(inner, _) if **inner == Ty::Bool);
                if plan.pair.is_some() || (plan.item.ty != Ty::Bool && !borrowed) {
                    return Err(base.at.error(format!(
                        "{name}() tests bool items, but this pipeline yields {}; pass a predicate",
                        type_name(Some(plan.item.ty.clone()))
                    )));
                }
                body.push(Op::LoadLocal(plan.item.slot));
                if borrowed {
                    body.push(Op::ReadRef(Ty::Bool));
                }
                Some(self.pipeline_short_circuit(name == "all", &mut body, ops, &base.at)?)
            }
            ("any" | "all" | "find", [callback]) => {
                let callback = self.pipeline_callback(callback, ops)?;
                body.extend(self.pipeline_predicate(&plan, &callback, &base.at)?);
                if name == "find" {
                    let item_loan = self.pipeline_item_loan(&plan);
                    if item_loan.is_none()
                        && let Some(barrier) = plan.item.ty.storage_barrier()
                    {
                        if barrier == crate::op::StorageBarrier::Reference {
                            return Err(base.at.error(format!(
                                "find returns `Option[&T]` only for an item that is itself a reference; this item is {}, which holds a reference inside it; map to an owned value first, or unpack a pair in a `for` loop",
                                type_name(Some(plan.item.ty.clone()))
                            )));
                        }
                        return Err(base
                            .at
                            .error(barrier.message("a find result; map to an owned value first")));
                    }
                    if let Some(origin) = item_loan
                        && self.any_item_origin(origin, |id| {
                            !self.absent_referents.contains(&self.loans[id].root)
                                && plan.resources.contains(&self.loans[id].root)
                        })
                    {
                        return Err(base.at.error(
                            "find cannot return a reference to temporary pipeline state; bind the source to a local, iterate owned values with `iter(source)`, or map to an owned value first",
                        ));
                    }
                    result_loan = item_loan;
                    let ty = crate::sum::option(plan.item.ty.clone());
                    let Ty::Enum(option) = &ty else {
                        unreachable!()
                    };
                    let slot = self.slot(ty.clone(), &base.at)?;
                    ops.extend([
                        Op::Enum(crate::sum::EnumOp::New(option.clone(), 0)),
                        Op::StoreLocal(slot),
                    ]);
                    let mut found = self.pipeline_value_ops(&plan);
                    found.extend([
                        Op::Enum(crate::sum::EnumOp::New(option.clone(), 1)),
                        Op::StoreLocal(slot),
                        Op::Break,
                    ]);
                    body.push(branch(found, vec![]));
                    Some((ty, slot))
                } else {
                    Some(self.pipeline_short_circuit(name == "all", &mut body, ops, &base.at)?)
                }
            }
            ("reduce", [callback]) => {
                let copied = copied_item(&plan);
                if copied.is_none()
                    && let Some(barrier) = plan.item.ty.storage_barrier()
                {
                    return Err(base
                        .at
                        .error(barrier.message("a reduce result; map to an owned value first")));
                }
                let callback = self.pipeline_callback(callback, ops)?;
                let item_ty = copied.clone().unwrap_or_else(|| plan.item.ty.clone());
                // A copyable borrowed item is reduced as its value, as `min`
                // and `max` read it.
                let items: Vec<Expr> = if copied.is_some() {
                    items.iter().cloned().map(read_through).collect()
                } else {
                    items.clone()
                };
                let ty = crate::sum::option(item_ty.clone());
                let Ty::Enum(option) = &ty else {
                    unreachable!()
                };
                let slot = self.slot(ty.clone(), &base.at)?;
                let acc = self.slot(item_ty.clone(), &base.at)?;
                let acc_name = format!("<pipeline accumulator {acc}>");
                self.bind(
                    acc_name.clone(),
                    Local {
                        slot: acc,
                        ty: item_ty.clone(),
                        mutable: true,
                    },
                );
                ops.extend([
                    Op::Enum(crate::sum::EnumOp::New(option.clone(), 0)),
                    Op::StoreLocal(slot),
                ]);
                body.extend([
                    Op::LoadLocal(slot),
                    Op::Enum(crate::sum::EnumOp::Tag(option.clone())),
                    Op::PushInt(Value::I64(1)),
                    Op::Eq,
                ]);
                let mut combine = vec![
                    Op::MoveLocal(slot),
                    Op::Enum(crate::sum::EnumOp::Take(option.clone(), 1, 0)),
                    Op::StoreLocal(acc),
                ];
                let actual = self.pipeline_call(
                    &callback,
                    &[Expr {
                        at: base.at.clone(),
                        kind: Expression::Name(acc_name),
                    }]
                    .into_iter()
                    .chain(items.clone())
                    .collect::<Vec<_>>(),
                    &mut combine,
                )?;
                self.same(actual, Some(item_ty.clone()), callback.at())?;
                let first = if copied.is_some() {
                    let mut first = Vec::new();
                    self.expr(&items[0], &mut first)?;
                    first
                } else {
                    self.pipeline_value_ops(&plan)
                };
                body.push(branch(combine, first));
                body.extend([
                    Op::Enum(crate::sum::EnumOp::New(option.clone(), 1)),
                    Op::StoreLocal(slot),
                ]);
                Some((ty, slot))
            }
            ("for_each", [callback]) => {
                let callback = self.pipeline_callback(callback, ops)?;
                let actual = self.pipeline_call(&callback, &items, &mut body)?;
                self.same(actual, None, callback.at())?;
                None
            }
            _ => {
                return Err(base.at.error(format!(
                    "unsupported pipeline terminal or arguments: {name}"
                )));
            }
        };
        body.extend(plan.iteration.step.clone());
        // Inside a generator body, a borrowing generator's item loan is placed
        // in `plan.iteration.body`, which the 0-iteration path skips. Emit every
        // reachable generator item loan right before `find`'s loop (after any
        // earlier `yield`) so the returned option's ancestors are initialized.
        if let Some(item) = result_loan
            && self.yield_type.is_some()
        {
            self.emit_generator_item_loans(item, ops);
        }
        // Keep `chain_item_join` in a single loop so its `Op::Loan` in
        // `condition` runs on every static path before `emit_pipeline_item_loan`.
        let split = if result_loan.is_some_and(|id| self.pipeline.streaming_items.contains(&id)) {
            None
        } else {
            plan.split
        };
        pipeline_loop(plan.iteration.condition.clone(), split, body, ops);
        if let Some((ty, slot)) = &output {
            ops.push(if ty.affine() {
                Op::MoveLocal(*slot)
            } else {
                Op::LoadLocal(*slot)
            });
        }
        // Derive the returned option's loan after using the pipeline's loans
        // (avoiding a parent/child conflict for `&mut` pipelines) and before
        // dropping temporary pipeline resources (so borrowing a temporary is
        // rejected).
        ops.extend(plan.resume.iter().cloned());
        ops.extend(plan.iteration.cleanup.iter().cloned());
        ops.extend(plan.loans.iter().copied().map(Op::UseLoan));
        if let Some(item) = result_loan {
            self.emit_pipeline_item_loan(item, ops);
        }
        self.drop_pipeline_resources(&plan, ops);
        self.cleanup_locals(start, ops, result_loan.is_some());
        self.names = saved;
        Ok(output.map(|(ty, _)| ty))
    }

    /// Consumes the `bool` the body leaves on the stack: `any` stops at the
    /// first `True`, `all` at the first `False`.
    fn pipeline_short_circuit(
        &mut self,
        all: bool,
        body: &mut Vec<Op>,
        ops: &mut Vec<Op>,
        at: &Token,
    ) -> Result<(Ty, u8)> {
        let slot = self.slot(Ty::Bool, at)?;
        ops.extend([Op::PushBool(all), Op::StoreLocal(slot)]);
        if all {
            body.push(Op::Not);
        }
        body.push(branch(
            vec![Op::PushBool(!all), Op::StoreLocal(slot), Op::Break],
            vec![],
        ));
        Ok((Ty::Bool, slot))
    }

    /// `min` and `max`. A borrowed item is read through its reference,
    /// as `*item`, so the result is a value like the `std.math` reductions.
    /// `min`/`max` share `extremum_replaces` with `std.math`, so they agree
    /// with `min_all`/`max_all`.
    fn pipeline_extremum(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        if !args.is_empty() {
            return Err(base.at.error(format!("{name} takes no arguments")));
        }
        let start = self.locals.len();
        let saved = self.names.clone();
        let plan = self.pipeline_source(base, ops)?;
        let ty = match &plan.item.ty {
            Ty::Ref(inner, _) if plan.pair.is_none() => (**inner).clone(),
            ty => ty.clone(),
        };
        if plan.pair.is_some() || !(ty.is_numeric() || ty == Ty::Str) {
            return Err(base.at.error(format!(
                "{name} requires numeric or str items, found {}; map the items first or use fold",
                type_name(Some(plan.item.ty.clone()))
            )));
        }
        let [item] = self
            .pipeline_arguments(&plan, &base.at)
            .try_into()
            .unwrap_or_else(|_| unreachable!());
        let value = if matches!(plan.item.ty, Ty::Ref(..)) {
            Expr {
                at: base.at.clone(),
                kind: Expression::Unary("*".into(), Box::new(item)),
            }
        } else {
            item
        };
        let mut body = plan.iteration.body.clone();
        let named = |this: &mut Self, slot: u8, label: &str| {
            let name = format!("<pipeline {label} {slot}>");
            this.bind(
                name.clone(),
                Local {
                    slot,
                    ty: ty.clone(),
                    mutable: true,
                },
            );
            Expr {
                at: base.at.clone(),
                kind: Expression::Name(name),
            }
        };
        // `best` is meaningful only once `seen` is set.
        let seen = self.slot(Ty::Bool, &base.at)?;
        let best = self.slot(ty.clone(), &base.at)?;
        let current = self.slot(ty.clone(), &base.at)?;
        ops.extend([
            Op::PushBool(false),
            Op::StoreLocal(seen),
            Op::EmptyLocal(best),
            Op::EmptyLocal(current),
        ]);
        let actual = self.expr(&value, &mut body)?;
        self.same(actual, Some(ty.clone()), &base.at)?;
        body.push(Op::StoreLocal(current));
        let candidate = named(self, current, "candidate");
        let held = named(self, best, "best");
        let better = super::numeric::extremum_replaces(name == "min", &ty, candidate, held);
        let mut choose = Vec::new();
        let actual = self.expr(&better, &mut choose)?;
        self.same(actual, Some(Ty::Bool), &base.at)?;
        choose.push(branch(
            vec![Op::LoadLocal(current), Op::StoreLocal(best)],
            vec![],
        ));
        body.extend([
            Op::LoadLocal(seen),
            branch(
                choose,
                vec![
                    Op::PushBool(true),
                    Op::StoreLocal(seen),
                    Op::LoadLocal(current),
                    Op::StoreLocal(best),
                ],
            ),
        ]);
        body.extend(plan.iteration.step.clone());
        pipeline_loop(plan.iteration.condition.clone(), plan.split, body, ops);
        let option = crate::sum::option(ty.clone());
        let Ty::Enum(sum) = &option else {
            unreachable!()
        };
        ops.extend([
            Op::LoadLocal(seen),
            branch(
                vec![
                    Op::LoadLocal(best),
                    Op::Enum(crate::sum::EnumOp::New(sum.clone(), 1)),
                ],
                vec![Op::Enum(crate::sum::EnumOp::New(sum.clone(), 0))],
            ),
        ]);
        self.finish_pipeline(&plan, ops);
        self.cleanup(start, ops);
        self.names = saved;
        Ok(option)
    }

    pub(super) fn pipeline_collect(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        if !args.is_empty() {
            return Err(base.at.error(format!(
                "{name} takes no arguments; annotate the target collection"
            )));
        }
        let target = expected.as_ref().and_then(result_payload);
        let Some(target @ (Ty::List(_) | Ty::Set(_) | Ty::Dict(..))) = target else {
            return Err(base.at.error(format!(
                "{name} requires an expected list[T] or set[T] or dict[K, V] collection type"
            )));
        };
        let owner = self.slot(target.clone(), &base.at)?;
        let start = self.locals.len();
        let mut plan = self.pipeline_source(base, ops)?;
        self.pipeline_pack_pair(&mut plan, &base.at)?;
        let (item, item_error) = if name == "try_collect" {
            let Some(item) = result_payload(&plan.item.ty) else {
                return Err(base.at.error("try_collect requires Result items"));
            };
            let Ty::Enum(result) = &plan.item.ty else {
                unreachable!()
            };
            (item, Some(result.get().variants[1].fields[0].clone()))
        } else {
            (plan.item.ty.clone(), None)
        };
        let expected_item = match &target {
            Ty::Dict(k, v) => Some(crate::sum::tuple(vec![(**k).clone(), (**v).clone()])),
            _ => target.element(),
        };
        self.same(Some(item), expected_item, &base.at)?;
        let collected_loan = target.is_view_list().then(|| {
            self.reference_locals
                .get(&plan.item.slot)
                .copied()
                .or_else(|| plan.loans.last().copied())
        });
        if let Some(Some(origin)) = collected_loan
            && self.any_item_origin(origin, |id| {
                !self.absent_referents.contains(&self.loans[id].root)
                    && plan.resources.contains(&self.loans[id].root)
            })
        {
            return Err(base.at.error(format!(
                "{name} cannot return a list borrowing temporary pipeline state; bind the source to a local first"
            )));
        }
        if let Some(Some(origin)) = collected_loan
            && self.yield_type.is_some()
        {
            self.emit_generator_item_loans(origin, ops);
        }
        let result = self.collect_iteration(
            plan.iteration.clone(),
            target.clone(),
            item_error,
            owner,
            &base.at,
            ops,
        )?;
        // A consumer drops its partial result before releasing the
        // unconsumed source, including when a mapped item is an error.
        ops.push(Op::DropLocal(owner));
        if let Some(item) = collected_loan {
            ops.extend(plan.resume.iter().cloned());
            ops.extend(plan.iteration.cleanup.iter().cloned());
            ops.extend(plan.loans.iter().copied().map(Op::UseLoan));
            if let Some(item) = item {
                self.emit_pipeline_item_loan(item, ops);
            } else {
                let held = self.empty_holder_loan(&target, &base.at, ops)?;
                self.loans[held].precise = false;
                if let Some(Op::Loan(fact)) = ops.last_mut() {
                    *fact = self.loans[held].clone();
                }
            }
            self.drop_pipeline_resources(&plan, ops);
            self.cleanup_locals(start, ops, true);
        } else {
            self.finish_pipeline(&plan, ops);
            self.cleanup(start, ops);
        }
        Ok(result)
    }
}

/// Stop before pulling once `ended` is set, initializing any pending slots.
fn guard_end(plan: &mut Pipeline, ended: u8) {
    let mut absent = plan.iteration.absent.clone();
    absent.push(Op::PushBool(false));
    plan.iteration.condition = vec![
        Op::LoadLocal(ended),
        branch(absent, std::mem::take(&mut plan.iteration.condition)),
    ];
}

/// Mirror a source item or nested join's selected leaf and ending boundaries
/// for its enclosing chain. Runtime operations and polling order are unchanged.
fn chain_leaf_aliases(ops: &[Op], aliases: &HashMap<usize, crate::ownership::Loan>) -> Vec<Op> {
    let nested = |ops: &[Op]| -> Arc<[Op]> { chain_leaf_aliases(ops, aliases).into() };
    let mut result = Vec::new();
    for original in ops {
        let mut op = original.clone();
        match &mut op {
            Op::Loop { condition, body } => {
                *condition = nested(condition);
                *body = nested(body);
            }
            Op::If {
                then,
                elifs,
                otherwise,
            } => {
                *then = nested(then);
                for arm in Arc::make_mut(elifs) {
                    arm.condition = nested(&arm.condition);
                    arm.body = nested(&arm.body);
                }
                *otherwise = nested(otherwise);
            }
            Op::Match(arms) => {
                for arm in Arc::make_mut(arms) {
                    arm.body = nested(&arm.body);
                }
            }
            Op::Try { cleanup, .. } | Op::CheckedArith { cleanup, .. } => {
                *cleanup = nested(cleanup)
            }
            Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                *body = nested(body)
            }
            _ => {}
        }
        result.push(op);
        match original {
            Op::Loan(loan) => {
                if let Some(alias) = aliases.get(&loan.id) {
                    result.push(Op::Loan(alias.clone()));
                }
            }
            Op::EndLoan(id) => {
                if let Some(alias) = aliases.get(id) {
                    result.push(Op::EndLoan(alias.id));
                }
            }
            _ => {}
        }
    }
    result
}

/// Emit the consumer loop. A split `chain` runs one loop per side, so neither
/// tests the flag per item. The first loop ends with the flag set when its side
/// is exhausted; a consumer `break` leaves it clear and skips the second loop.
/// After `next(p)` the flag may already be set, so the first loop is guarded.
fn pipeline_loop(condition: Vec<Op>, split: Option<u8>, body: Vec<Op>, ops: &mut Vec<Op>) {
    let Some(flag) = split else {
        ops.push(Op::Loop {
            condition: condition.into(),
            body: body.into(),
        });
        return;
    };
    let side = |value| Op::Loop {
        condition: specialize(&condition, flag, value).into(),
        body: specialize(&body, flag, value).into(),
    };
    ops.extend([Op::LoadLocal(flag), branch(vec![], vec![side(false)])]);
    ops.extend([Op::LoadLocal(flag), branch(vec![side(true)], vec![])]);
}

/// Resolve each `branch` on `flag` to its `value` arm.
fn specialize(ops: &[Op], flag: u8, value: bool) -> Vec<Op> {
    let nested = |ops: &[Op]| -> Arc<[Op]> { specialize(ops, flag, value).into() };
    let mut out = Vec::with_capacity(ops.len());
    let mut i = 0;
    while i < ops.len() {
        if let (Op::LoadLocal(slot), Some(Op::Match(arms))) = (&ops[i], ops.get(i + 1))
            && *slot == flag
            && let Some(arm) = arms.iter().find(|arm| arm.pattern == Pattern::Bool(value))
        {
            out.extend(specialize(&arm.body, flag, value));
            i += 2;
            continue;
        }
        out.push(match &ops[i] {
            Op::Match(arms) => Op::Match(
                arms.iter()
                    .map(|arm| MatchArm {
                        pattern: arm.pattern,
                        body: nested(&arm.body),
                    })
                    .collect(),
            ),
            Op::If {
                then,
                elifs,
                otherwise,
            } => Op::If {
                then: nested(then),
                elifs: elifs
                    .iter()
                    .map(|arm| crate::op::ElifArm {
                        condition: nested(&arm.condition),
                        body: nested(&arm.body),
                    })
                    .collect(),
                otherwise: nested(otherwise),
            },
            Op::Loop { condition, body } => Op::Loop {
                condition: nested(condition),
                body: nested(body),
            },
            Op::CheckedBlock { body, result } => Op::CheckedBlock {
                body: nested(body),
                result: result.clone(),
            },
            Op::CheckedFunction { body, result } => Op::CheckedFunction {
                body: nested(body),
                result: result.clone(),
            },
            op => op.clone(),
        });
        i += 1;
    }
    out
}

/// Replace each `break` of `ops` that targets the enclosing loop. Breaks in
/// nested loops belong to those loops.
fn redirect_breaks(ops: Vec<Op>, replacement: &[Op]) -> Vec<Op> {
    let nested = |ops: &[Op]| -> Arc<[Op]> { redirect_breaks(ops.to_vec(), replacement).into() };
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            Op::Break => out.extend(replacement.iter().cloned()),
            Op::Match(arms) => out.push(Op::Match(
                arms.iter()
                    .map(|arm| MatchArm {
                        pattern: arm.pattern,
                        body: nested(&arm.body),
                    })
                    .collect(),
            )),
            Op::If {
                then,
                elifs,
                otherwise,
            } => out.push(Op::If {
                then: nested(&then),
                elifs: elifs
                    .iter()
                    .map(|arm| crate::op::ElifArm {
                        condition: nested(&arm.condition),
                        body: nested(&arm.body),
                    })
                    .collect(),
                otherwise: nested(&otherwise),
            }),
            // A `break` in a checked block leaves the loop around the block.
            Op::CheckedBlock { body, result } => out.push(Op::CheckedBlock {
                body: nested(&body),
                result,
            }),
            Op::CheckedFunction { body, result } => out.push(Op::CheckedFunction {
                body: nested(&body),
                result,
            }),
            op => out.push(op),
        }
    }
    out
}

/// The additive identity of a numeric type: `sum` of no items.
fn zero(ty: &Ty) -> Op {
    match ty {
        Ty::F32 | Ty::F64 => Op::PushFloat {
            bits: 0,
            ty: ty.clone(),
        },
        Ty::I8 => Op::PushInt(Value::I8(0)),
        Ty::I16 => Op::PushInt(Value::I16(0)),
        Ty::I32 => Op::PushInt(Value::I32(0)),
        Ty::U8 => Op::PushInt(Value::U8(0)),
        Ty::U16 => Op::PushInt(Value::U16(0)),
        Ty::U32 => Op::PushInt(Value::U32(0)),
        Ty::U64 => Op::PushInt(Value::U64(0)),
        _ => Op::PushInt(Value::I64(0)),
    }
}

/// `next(p)` on a pipeline binding. Reading the token rejects a pipeline that
/// a loop or terminal consumed; the write access makes the step a mutable use
/// of `p`, so it conflicts with an outstanding lend such as `&mut p` in an
/// earlier argument of the same call (issue #884).
#[inline(never)]
fn advance_local(slot: u8, ops: &mut Vec<Op>) {
    ops.extend([Op::LoadLocal(slot), Op::Drop, Op::Access(slot, true, None)]);
}
