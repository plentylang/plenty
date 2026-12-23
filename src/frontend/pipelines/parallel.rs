//! Parallel pipelines: `source.par(&pool).map(f).filter(p).terminal()`.
//!
//! The chain is lowered into ordinary code: the source is split into
//! contiguous chunks, one synthesized immutable worker closure runs the serial
//! pipeline over a chunk, `pool.map` or `pool.map_result` runs the workers, and
//! a helper template combines the per-chunk results in chunk order. The worker
//! and its captured callbacks therefore pass the same worker-eligibility checks
//! as a direct `pool.map` call. See the reference's parallel pipelines section.
//!
//! Merge adapters instead give each job an owned batch and return a borrowing
//! generator. Its worker shares the same fused steps; the consuming thread drives
//! a bounded window of futures and serial iteration.
//!
//! A synchronous terminal passes a span of the caller's list rows as integers:
//! the job reads (or, from an owned list of affine items, takes) items in place.
//! This is sound only because a synchronous terminal waits for all of its
//! submitted jobs before returning, so the list, held in a hidden local or
//! under its loan, outlives every read. User-submitted pool jobs have no such
//! guarantee and still own their inputs; scoped pool jobs (a deferred B22
//! extension) would generalize it.
use super::*;

const HELPERS: &str = include_str!("../parallel_pipelines.plenty");
const TERMINALS: &str =
    "collect, try_collect, count, any, all, sum, min, max, reduce, merge, or merge_unordered";

/// Hidden callback locals keep this prefix so `pipeline_callback` can call a
/// worker's captured callback in place instead of moving it out.
pub(super) const CALLBACK: &str = "__plenty_par_cb";

struct Step {
    name: String,
    /// The callback, or `filter_value`'s optional value.
    argument: Option<Expr>,
}

enum Source {
    /// The element type, and whether the list is borrowed.
    List(Ty, bool),
    Range,
}

/// The worker's internal row source: `__plenty_par_rows[L](rows, row_bytes,
/// count)` iterates `count` rows of the caller's list `L`, or of the list a
/// `&L` points to. Only this lowering builds it, with a concrete type.
pub(in crate::frontend) const ROWS: &str = "__plenty_par_rows";

impl Lower<'_> {
    /// True when `e` is an adapter chain that contains `.par(...)` on a
    /// pipeline source.
    pub(in crate::frontend) fn has_par(&self, e: &Expr) -> bool {
        match &ungroup(e).kind {
            Expression::Method(base, name, _, _) if name == "par" => self.is_pipeline(base),
            Expression::Method(_, name, _, _)
                if matches!(name.as_str(), "merge" | "merge_unordered") =>
            {
                false
            }
            Expression::Method(base, _, _, _) => self.has_par(base),
            _ => false,
        }
    }

    fn par_helper(&mut self, name: &str) -> Result<String> {
        let internal = format!("__plenty_par_{name}");
        if !self.generics.templates.contains_key(&internal) {
            let mut function = modules::generated_interface(HELPERS)?
                .functions
                .into_iter()
                .find(|f| f.name == name)
                .expect("parallel pipeline helper");
            function.name = internal.clone();
            self.generics.validate_template(&function, self.aliases)?;
            self.generics.retention.keep(&function.body);
            self.generics
                .templates
                .insert(internal.clone(), Arc::new(function));
        }
        Ok(internal)
    }

    fn local_slot(&self, local: &Expr) -> u8 {
        let Expression::Name(name) = &local.kind else {
            unreachable!("hidden locals are names")
        };
        self.names[name].slot
    }

    fn par_hidden(
        &mut self,
        label: &str,
        ty: Ty,
        at: &Token,
        hidden: &mut Vec<String>,
        ops: &mut Vec<Op>,
    ) -> Result<Expr> {
        let slot = self.slot(ty.clone(), at)?;
        ops.push(Op::StoreLocal(slot));
        let name = format!("__plenty_par_{label}{slot}");
        self.bind(
            name.clone(),
            Local {
                slot,
                ty,
                mutable: false,
            },
        );
        hidden.push(name.clone());
        Ok(name_expr(at, &name))
    }

    /// Lower `base.name(args)` where `base` contains `.par(...)`.
    pub(in crate::frontend) fn parallel_pipeline(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let mut hidden = Vec::new();
        let result = self.parallel_pipeline_inner(base, name, args, &mut hidden, ops);
        for name in hidden {
            self.names.remove(&name);
        }
        result
    }

    fn parallel_pipeline_inner(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        hidden: &mut Vec<String>,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let at = base.at.clone();
        if name == "par" {
            return Err(at.error(format!(
                "a parallel pipeline must end in {TERMINALS}; it cannot be stored, looped over, or parallelized twice"
            )));
        }
        let merging = matches!(name, "merge" | "merge_unordered");
        match name {
            "merge" | "merge_unordered" | "collect" | "try_collect" | "count" | "any" | "all"
            | "sum" | "min" | "max" | "reduce" => {}
            "fold" | "try_fold" => {
                return Err(at.error(format!(
                    "{name} is not available after .par: its callback has no associativity guarantee; use reduce with a named function"
                )));
            }
            "for_each" | "try_for_each" => {
                return Err(at.error(format!(
                    "{name} is not available after .par: callbacks would run concurrently in no fixed order; use .merge() to run a serial callback on each result"
                )));
            }
            "map" | "filter" | "filter_value" => {
                return Err(at.error(format!("a parallel pipeline must end in {TERMINALS}")));
            }
            "enumerate" => {
                return Err(at.error(
                    "enumerate must come before .par: chunk offsets are fixed when the source is split",
                ));
            }
            "take" | "skip" | "take_while" | "zip" | "zip_longest" | "chain" | "flat_map" => {
                return Err(at.error(format!(
                    "{name} cannot follow .par: only map, filter, and filter_value run in parallel"
                )));
            }
            _ => {
                return Err(at.error(format!(
                    "{name} is not available on a parallel pipeline; end it with {TERMINALS}"
                )));
            }
        }
        // Collect the steps between `.par(...)` and the terminal.
        let mut steps = Vec::new();
        let mut current = base;
        let (source, par_args) = loop {
            let Expression::Method(inner, step, step_args, _) = &ungroup(current).kind else {
                unreachable!("has_par found .par")
            };
            if step == "par" {
                break (inner.as_ref(), step_args);
            }
            match step.as_str() {
                "map" | "filter" => {
                    let [callback] = step_args.as_slice() else {
                        return Err(current.at.error(format!("{step} takes one callback")));
                    };
                    steps.push(Step {
                        name: step.clone(),
                        argument: Some(callback.clone()),
                    });
                }
                "filter_value" => {
                    if step_args.len() > 1 {
                        return Err(current.at.error("filter_value takes at most one value"));
                    }
                    steps.push(Step {
                        name: step.clone(),
                        argument: step_args.first().cloned(),
                    });
                }
                "enumerate" => {
                    return Err(current.at.error(
                        "enumerate must come before .par: chunk offsets are fixed when the source is split",
                    ));
                }
                _ => {
                    return Err(current.at.error(format!(
                        "{step} cannot follow .par: only map, filter, and filter_value run in parallel"
                    )));
                }
            }
            current = inner;
        };
        steps.reverse();
        let par_at = current.at.clone();
        let (pool, chunk_count) = self.par_arguments(par_args, &par_at)?;
        // `iter` turns free enumerate sources into iterator values as well.
        let (items, start) = match &ungroup(source).kind {
            Expression::Call(f, a) if builtin_call(f) == Some("iter") && a.len() == 1 => {
                match &ungroup(&a[0]).kind {
                    Expression::Call(f, values)
                        if builtin_call(f) == Some("enumerate")
                            && (1..=2).contains(&values.len()) =>
                    {
                        (&values[0], Some(values.get(1)))
                    }
                    _ => (&a[0], None),
                }
            }
            Expression::Method(inner, m, a, _)
                if m == "enumerate"
                    && a.len() <= 1
                    && matches!(&ungroup(inner).kind, Expression::Call(f, b) if builtin_call(f) == Some("iter") && b.len() == 1) =>
            {
                let Expression::Call(_, b) = &ungroup(inner).kind else {
                    unreachable!()
                };
                (&b[0], Some(a.first()))
            }
            _ => {
                return Err(source.at.error(
                    "a parallel pipeline starts from iter(items), iter(items).enumerate(), or iter(enumerate(items)): only enumerate may come before .par",
                ));
            }
        };
        if self.is_generator_source(items) {
            return Err(items
                .at
                .error("par cannot split a generator: its items exist only one at a time"));
        }
        let (source_ty, source_loan) = self.binding_value(items, None, ops)?;
        let kind = match &source_ty {
            Ty::List(element) => Source::List((**element).clone(), false),
            Ty::Ref(inner, false) if matches!(**inner, Ty::List(_)) => {
                Source::List(inner.element().unwrap(), true)
            }
            Ty::Ref(inner, true) if matches!(**inner, Ty::List(_)) => {
                return Err(items.at.error(
                    "par reads a borrowed list through a shared reference: use iter(&items), not a mutable reference",
                ));
            }
            Ty::Range(element) if **element == Ty::I64 => Source::Range,
            Ty::Range(element) => {
                return Err(items.at.error(format!(
                    "par splits range[i64] sources, found range[{element}]; map the items after .par"
                )));
            }
            other => {
                return Err(items.at.error(format!(
                    "par splits a list, a borrowed list, or range[i64], found {}",
                    type_name(Some(other.clone()))
                )));
            }
        };
        let (element, borrowed) = match &kind {
            Source::List(element, true) => (Ty::Ref(Ty::arc(element.clone()), false), true),
            Source::List(element, false) => (element.clone(), false),
            Source::Range => (Ty::I64, false),
        };
        if let Source::List(element, borrowed) = &kind {
            ops.push(Op::Thread(crate::threading::ThreadOp::Rows(
                element.clone(),
                *borrowed,
            )));
        }
        // Hold the source while the remaining construction arguments run.
        let range_parts = if matches!(kind, Source::Range) && !merging {
            ops.push(Op::RangeParts(Ty::I64));
            let len = self.par_hidden("len", Ty::I64, &at, hidden, ops)?;
            let step = self.par_hidden("step", Ty::I64, &at, hidden, ops)?;
            let first = self.par_hidden("first", Ty::I64, &at, hidden, ops)?;
            Some([first, step, len])
        } else {
            None
        };
        // Keep the source or its loan for the merge generator. Synchronous
        // list terminals retain this local while their jobs read the rows.
        let source_local = if range_parts.is_none() {
            let local = self.par_hidden("source", source_ty.clone(), &at, hidden, ops)?;
            let slot = self.local_slot(&local);
            if let Some(loan) = source_loan {
                self.bind_reference(slot, loan, false, ops);
            }
            Some(local)
        } else {
            None
        };
        let enumerated = start.is_some();
        let offset = match start.flatten() {
            Some(k) => {
                let actual = self.expr_expected(k, Some(Ty::I64), ops)?;
                self.same(actual, Some(Ty::I64), &k.at)?;
                self.par_hidden("start", Ty::I64, &k.at, hidden, ops)?
            }
            None => Expr {
                at: at.clone(),
                kind: Expression::Number("0".into()),
            },
        };
        // `.par`'s arguments, in written order: the pool, then the chunk count.
        let pool = self.par_pool(&pool, hidden, ops)?;
        let parts = match chunk_count {
            Some(count) => {
                self.positive_count(&count, ops)?;
                self.par_hidden("parts", Ty::I64, &count.at, hidden, ops)?
            }
            None => {
                let (_, loans) = self.observe(&pool, ops)?;
                ops.push(Op::Executor(crate::executor::ExecutorOp::Workers));
                Self::end_reads(loans, ops);
                self.par_hidden("parts", Ty::I64, &at, hidden, ops)?
            }
        };
        let mut item = if enumerated {
            crate::sum::tuple(vec![Ty::I64, element])
        } else {
            element
        };
        // Callbacks: named functions stay names; others are built here and
        // moved into the worker.
        let mut captures = Vec::new();
        let mut worker_steps = Vec::new();
        for step in &steps {
            if step.name == "filter_value" {
                // Borrowed items compare with an owned value, as serially.
                let compared = deref(&item);
                if compared.affine() {
                    // Each chunk compares against the one captured value, so
                    // it must be copyable; the serial form moves it instead.
                    return Err(step
                        .argument
                        .as_ref()
                        .map_or(&at, |value| &value.at)
                        .error(format!(
                            "filter_value after .par needs copyable items, found {}; use filter with a predicate",
                            type_name(Some(compared))
                        )));
                }
                let value = match &step.argument {
                    Some(value) => {
                        let actual = self.owned_argument(value, Some(compared.clone()), ops)?;
                        if actual.as_ref() != Some(&compared) {
                            return Err(value.at.error(format!(
                                "filter_value compares {} items with a {} value; it requires {}",
                                type_name(Some(compared.clone())),
                                type_name(actual),
                                type_name(Some(compared.clone())),
                            )));
                        }
                        let local = self.par_hidden("value", compared, &value.at, hidden, ops)?;
                        let Expression::Name(name) = &local.kind else {
                            unreachable!()
                        };
                        captures.push(name.clone());
                        // The worker reads its capture in place.
                        if matches!(item, Ty::Ref(..)) {
                            vec![Expr {
                                at: local.at.clone(),
                                kind: Expression::Unary("&".into(), Box::new(local)),
                            }]
                        } else {
                            vec![local]
                        }
                    }
                    None => vec![],
                };
                worker_steps.push((step.name.clone(), value));
                continue;
            }
            let callback = step
                .argument
                .as_ref()
                .expect("map and filter take a callback");
            let (callback_value, output) =
                self.par_callback(callback, hidden, &mut captures, ops)?;
            if step.name == "map" {
                item = output.ok_or_else(|| {
                    callback
                        .at
                        .error("a parallel map callback must return a value")
                })?;
            }
            worker_steps.push((step.name.clone(), vec![callback_value]));
        }
        let predicate = match (name, args) {
            ("any" | "all", [predicate]) => {
                Some(self.par_callback(predicate, hidden, &mut captures, ops)?.0)
            }
            // The serial rule: the no-argument form tests bool items.
            ("any" | "all", []) if deref(&item) == Ty::Bool => None,
            ("any" | "all", []) => {
                return Err(at.error(format!(
                    "{name}() tests bool items, but this pipeline yields {}; pass a predicate",
                    type_name(Some(item.clone()))
                )));
            }
            ("any" | "all", _) => {
                return Err(at.error(format!("{name} takes one predicate or none")));
            }
            ("reduce", [_]) => None,
            ("reduce", _) => return Err(at.error("reduce takes one named function")),
            (_, []) => None,
            _ => return Err(at.error(format!("{name} takes no arguments"))),
        };
        let reducer = if name == "reduce" {
            match &ungroup(&args[0]).kind {
                Expression::Name(f)
                    if (self.sigs.contains_key(f) || self.generics.templates.contains_key(f))
                        && !self.names.contains_key(f) =>
                {
                    Some(args[0].clone())
                }
                _ => {
                    return Err(args[0].at.error(
                        "a parallel reduce takes a named function (T, T) -> T or Result[T, E], the same as reduce_tree",
                    ));
                }
            }
        } else {
            None
        };
        if (merging || matches!(name, "collect" | "try_collect" | "reduce"))
            && item.contains_reference()
        {
            return Err(at.error(format!(
                "{name} after .par cannot store borrowed items, found {}; map them to owned values first",
                type_name(Some(item.clone()))
            )));
        }
        // Merges suspend with jobs in flight, so their input generator fills
        // owned batches. Synchronous terminals can send borrowed row spans.
        let mut merge_args = Vec::new();
        let chunks = if merging {
            let local = source_local.as_ref().expect("merge source");
            self.length(std::slice::from_ref(local), &at, ops)?;
            let len = self.par_hidden("len", Ty::I64, &at, hidden, ops)?;
            let (_, loans) = self.observe(&pool, ops)?;
            ops.push(Op::Executor(crate::executor::ExecutorOp::Workers));
            Self::end_reads(loans, ops);
            let workers = self.par_hidden("workers", Ty::I64, &at, hidden, ops)?;
            merge_args.extend([
                offset,
                len,
                parts,
                workers,
                Expr {
                    at: at.clone(),
                    kind: Expression::Bool(name == "merge"),
                },
            ]);
            let producer = match &kind {
                Source::List(t, true) if t.affine() => {
                    return Err(at.error(
                        "merge over a borrowed list requires copyable input elements; pass the owned list to move its elements into worker batches",
                    ));
                }
                Source::List(_, true) => "std.sync._merge_borrowed",
                Source::List(_, false) => "std.sync._merge_owned",
                Source::Range => "std.sync._merge_range",
            };
            call(&at, producer, vec![local.clone()])
        } else {
            let (split, split_args) = match (&range_parts, &source_local) {
                (Some([first, step, len]), _) => (
                    "split_range",
                    vec![first.clone(), step.clone(), len.clone(), offset, parts],
                ),
                (None, Some(source)) => {
                    let source = self.local_slot(source);
                    let list = match &source_ty {
                        Ty::Ref(list, _) => (**list).clone(),
                        list => list.clone(),
                    };
                    let mut fields = Vec::new();
                    for (label, operation) in [
                        ("rows", CollectionOp::ListRowsRef(list.clone())),
                        ("row_bytes", CollectionOp::ListRowBytesRef(list.clone())),
                        ("len", CollectionOp::ListLenRef(list.clone())),
                    ] {
                        ops.push(if borrowed {
                            Op::LoadLocal(source)
                        } else {
                            Op::BorrowLocal(source, false)
                        });
                        ops.push(Op::Collection(operation));
                        fields.push(self.par_hidden(label, Ty::I64, &at, hidden, ops)?);
                    }
                    fields.extend([offset, parts]);
                    ("split_rows", fields)
                }
                (None, None) => unreachable!(),
            };
            let split = self.par_helper(split)?;
            let chunks_ty = self
                .generic_call(&split, None, &split_args, &at, ops)
                .map_err(|e| internal_error(e, &at))?
                .expect("split result");
            self.par_hidden("chunks", chunks_ty, &at, hidden, ops)?
        };
        // The worker: the serial pipeline over one chunk.
        let offset_name = "__plenty_par_offset";
        let typed = |ty: Ty| TypeRef {
            concrete: Some(Box::new(ty)),
            metadata: None,
            at: at.clone(),
            name: None,
            args: vec![],
        };
        let (chunk_ty, chunk_names, items) = if merging {
            let rows = "__plenty_par_batch";
            let element = match &kind {
                Source::List(t, _) => t.clone(),
                Source::Range => Ty::I64,
            };
            let mut items = name_expr(&at, rows);
            if borrowed {
                items = Expr {
                    at: at.clone(),
                    kind: Expression::Unary("&".into(), Box::new(items)),
                };
            }
            (
                crate::sum::tuple(vec![Ty::I64, Ty::List(Ty::arc(element))]),
                vec![rows.to_owned()],
                items,
            )
        } else if range_parts.is_some() {
            let items = "__plenty_par_items";
            (
                crate::sum::tuple(vec![Ty::I64, Ty::Range(Ty::arc(Ty::I64))]),
                vec![items.to_string()],
                name_expr(&at, items),
            )
        } else {
            let names = [
                "__plenty_par_first_row",
                "__plenty_par_row_bytes",
                "__plenty_par_count",
            ];
            let rows = Expr {
                at: at.clone(),
                kind: Expression::GenericCall(
                    ROWS.into(),
                    vec![typed(source_ty.clone())],
                    names.iter().map(|n| name_expr(&at, n)).collect(),
                ),
            };
            (
                crate::sum::tuple(vec![Ty::I64; 4]),
                names.map(String::from).to_vec(),
                rows,
            )
        };
        let mut chain = if enumerated {
            method(
                &at,
                call(&at, &format!("{BUILTIN_CALL}iter"), vec![items]),
                "enumerate",
                vec![name_expr(&at, offset_name)],
            )
        } else {
            call(&at, &format!("{BUILTIN_CALL}iter"), vec![items])
        };
        for (step, arguments) in worker_steps {
            chain = method(&at, chain, &step, arguments);
        }
        let mut extra = Vec::new();
        let (output, template) = match name {
            "reduce" => {
                // Each chunk folds its own items left to right; the template
                // combines the chunk results in input order.
                let reducer = reducer.clone().expect("reduce function");
                let mut names = Vec::new();
                let mut arguments = Vec::new();
                for _ in 0..2 {
                    let slot = self.slot(item.clone(), &at)?;
                    let name = format!("__plenty_par_reduce_item_{slot}");
                    self.bind(
                        name.clone(),
                        Local {
                            slot,
                            ty: item.clone(),
                            mutable: false,
                        },
                    );
                    arguments.push(name_expr(&at, &name));
                    names.push(name);
                }
                let Expression::Name(function) = &ungroup(&reducer).kind else {
                    unreachable!()
                };
                let mut probe = Vec::new();
                let result = self.call_named(function, &arguments, &at, &mut probe);
                for name in names {
                    self.names.remove(&name);
                }
                let result = result?;
                let selected = probe
                    .iter()
                    .rev()
                    .find_map(|op| match op {
                        Op::Call(name) => Some(name),
                        _ => None,
                    })
                    .ok_or_else(|| {
                        at.error("parallel reduce requires a statically selected function")
                    })?;
                let reducer = name_expr(&at, selected);
                if result == Some(item.clone()) {
                    chain = method(&at, chain, "reduce", vec![reducer.clone()]);
                    extra.push(reducer);
                    (crate::sum::option(item.clone()), "reduce_chunks")
                } else {
                    let Some(Ty::Enum(result)) = result else {
                        return Err(
                            at.error("parallel reduce worker must return T or Result[T, E]")
                        );
                    };
                    if !result.is_result() || result.get().variants[0].fields[0] != item {
                        return Err(
                            at.error("parallel reduce worker must return T or Result[T, E]")
                        );
                    }
                    let error = result.get().variants[1].fields[0].clone();
                    let output = crate::sum::result(crate::sum::option(item.clone()), error);
                    let helper = self.par_helper("reduce_step")?;
                    let mut inputs = vec![(
                        "__plenty_par_reduce_left".into(),
                        typed(crate::sum::option(item.clone())),
                    )];
                    // Match pipeline_split_pair: only direct two-field tuples
                    // arrive as separate callback arguments. Rebuild the owned
                    // RHS for the public reducer, moving each field once.
                    let right = if let Ty::Enum(tuple) = &item
                        && tuple.tuple()
                        && tuple.get().variants[0].fields.len() == 2
                    {
                        let mut fields = Vec::new();
                        for (index, ty) in tuple.get().variants[0].fields.iter().enumerate() {
                            let name = format!("__plenty_par_reduce_right_{index}");
                            inputs.push((name.clone(), typed(ty.clone())));
                            fields.push(name_expr(&at, &name));
                        }
                        Expr {
                            at: at.clone(),
                            kind: Expression::Tuple(fields),
                        }
                    } else {
                        inputs.push(("__plenty_par_reduce_right".into(), typed(item.clone())));
                        name_expr(&at, "__plenty_par_reduce_right")
                    };
                    let step = Function {
                        once: false,
                        captures: vec![],
                        foreign: None,
                        export: None,
                        export_thread_safe: false,
                        export_exact: false,
                        name: "par_reduce_step".into(),
                        type_params: vec![],
                        at: at.clone(),
                        inputs,
                        defaults: vec![],
                        input_at: Vec::new(),
                        output: typed(output.clone()),
                        doc: String::new(),
                        doc_at: None,
                        asserts: Vec::new(),
                        body: vec![expr_stmt(call(
                            &at,
                            &helper,
                            vec![
                                reducer.clone(),
                                name_expr(&at, "__plenty_par_reduce_left"),
                                right,
                            ],
                        ))],
                    };
                    let empty = self.par_helper("reduce_empty")?;
                    let initial = Expr {
                        at: at.clone(),
                        kind: Expression::GenericCall(empty, vec![typed(item.clone())], vec![]),
                    };
                    chain = method(
                        &at,
                        chain,
                        "try_fold",
                        vec![
                            initial,
                            Expr {
                                at: at.clone(),
                                kind: Expression::Anonymous(Box::new(step)),
                            },
                        ],
                    );
                    extra.push(reducer);
                    (output, "try_reduce_chunks")
                }
            }
            "merge" | "merge_unordered" | "collect" => {
                chain = method(&at, chain, "collect", vec![]);
                (
                    crate::sum::result(Ty::List(Ty::arc(item.clone())), crate::sum::alloc_error()),
                    "collect",
                )
            }
            "try_collect" => {
                let Some(value) = result_payload(&item) else {
                    return Err(at.error("try_collect requires Result items"));
                };
                let Ty::Enum(result) = &item else {
                    unreachable!()
                };
                let error = crate::sum::anonymous(vec![
                    result.get().variants[1].fields[0].clone(),
                    crate::sum::alloc_error(),
                ]);
                chain = method(&at, chain, "try_collect", vec![]);
                (
                    crate::sum::result(Ty::List(Ty::arc(value)), error),
                    "try_collect",
                )
            }
            "count" => {
                chain = method(&at, chain, "count", vec![]);
                (Ty::I64, "count")
            }
            "any" | "all" => {
                chain = method(&at, chain, name, predicate.into_iter().collect());
                (Ty::Bool, name)
            }
            "sum" => {
                // Serial sum, min, and max read through borrowed items.
                let borrowed_number = matches!(item, Ty::Ref(..));
                let item = deref(&item);
                if !item.is_numeric() {
                    return Err(at.error(format!(
                        "sum requires numeric items, found {}; map the items first",
                        type_name(Some(item.clone()))
                    )));
                }
                if item.is_int() {
                    // Keep mapped values, not chunk-local totals: a preceding
                    // negative offset can rescue a chunk-relative overflow.
                    // Copy borrowed numbers only, never replay user callbacks.
                    if borrowed_number {
                        let number = "__plenty_par_number";
                        let copy = Function {
                            once: false,
                            captures: vec![],
                            foreign: None,
                            export: None,
                            export_thread_safe: false,
                            export_exact: false,
                            name: "par_copy_number".into(),
                            type_params: vec![],
                            at: at.clone(),
                            inputs: vec![(
                                number.into(),
                                typed(Ty::Ref(Ty::arc(item.clone()), false)),
                            )],
                            defaults: vec![],
                            input_at: Vec::new(),
                            output: typed(item.clone()),
                            doc: String::new(),
                            doc_at: None,
                            asserts: Vec::new(),
                            body: vec![expr_stmt(Expr {
                                at: at.clone(),
                                kind: Expression::Unary(
                                    "*".into(),
                                    Box::new(name_expr(&at, number)),
                                ),
                            })],
                        };
                        chain = method(
                            &at,
                            chain,
                            "map",
                            vec![Expr {
                                at: at.clone(),
                                kind: Expression::Anonymous(Box::new(copy)),
                            }],
                        );
                    }
                    chain = method(&at, chain, "collect", vec![]);
                    (
                        crate::sum::result(
                            Ty::List(Ty::arc(item.clone())),
                            crate::sum::alloc_error(),
                        ),
                        "integer_sum",
                    )
                } else {
                    chain = method(&at, chain, "sum", vec![]);
                    (item.clone(), "sum")
                }
            }
            "min" | "max" => {
                let item = deref(&item);
                if !(item.is_numeric() || item == Ty::Str) {
                    return Err(at.error(format!(
                        "{name} requires numeric or str items, found {}; map the items first",
                        type_name(Some(item.clone()))
                    )));
                }
                chain = method(&at, chain, name, vec![]);
                extra.push(Expr {
                    at: at.clone(),
                    kind: Expression::Bool(name == "min"),
                });
                (crate::sum::option(item.clone()), "extremum")
            }
            _ => unreachable!(),
        };
        let mut unpack_names = vec![if enumerated { offset_name } else { "_" }.to_string()];
        unpack_names.extend(chunk_names);
        let worker = Function {
            once: false,
            captures: captures
                .iter()
                .map(|name: &String| Capture {
                    name: name.clone(),
                    mutable: false,
                    borrowed: false,
                })
                .collect(),
            foreign: None,
            export: None,
            export_thread_safe: false,
            export_exact: false,
            name: "par_worker".into(),
            type_params: vec![],
            at: par_at.clone(),
            inputs: vec![("__plenty_par_chunk".into(), typed(chunk_ty))],
            defaults: vec![],
            input_at: Vec::new(),
            output: typed(output),
            doc: String::new(),
            doc_at: None,
            asserts: Vec::new(),
            body: vec![Stmt {
                at: at.clone(),
                kind: Statement::Unpack {
                    targets: None,
                    fresh: false,
                    names: unpack_names,
                    mutable: false,
                    value: name_expr(&at, "__plenty_par_chunk"),
                },
            }]
            .into_iter()
            .chain([expr_stmt(chain)])
            .collect(),
        };
        let worker_ty = self.closure_value(&worker, &par_at, ops)?;
        let worker = self.par_hidden("worker", worker_ty, &at, hidden, ops)?;
        if merging {
            let mut inputs = vec![pool, chunks, worker];
            inputs.extend(merge_args);
            return self.generic_call("std.sync._merge_stream", None, &inputs, &at, ops);
        }
        let template = self.par_helper(template)?;
        let mut call_args = vec![pool.clone(), chunks, worker];
        call_args.extend(extra);
        let ty = self
            .generic_call(&template, None, &call_args, &at, ops)
            .map_err(|e| internal_error(e, &at))?;
        // Every template waits for all submitted chunk jobs before it returns,
        // including after a failed submission or a worker error, so no job can
        // still be reading the source's rows here. That guarantee is what
        // makes the jobs' raw row addresses sound. An owned source drops now:
        // rows a worker took are empty, and the rest (an early exit, an error,
        // or a chunk never submitted) drop exactly once here.
        if let (Some(source), false) = (source_local, borrowed) {
            ops.extend([Op::MoveLocal(self.local_slot(&source)), Op::Drop]);
        }
        Ok(ty)
    }

    /// `.par(&pool)` or `.par(&pool, chunks=n)`.
    fn par_arguments(&mut self, args: &[Expr], at: &Token) -> Result<(Expr, Option<Expr>)> {
        let (pool, count) = match args {
            [pool] => (pool, None),
            [pool, count] => match &count.kind {
                Expression::NamedArgument(label, value) if label == "chunks" => {
                    (pool, Some((**value).clone()))
                }
                _ => {
                    return Err(count.at.error(
                        "par takes a borrowed pool and an optional chunks=N: .par(&pool, chunks=4)",
                    ));
                }
            },
            _ => {
                return Err(at.error(
                    "par takes a borrowed pool and an optional chunks=N: .par(&pool, chunks=4)",
                ));
            }
        };
        let pool_ty = match &ungroup(pool).kind {
            Expression::Unary(op, place) if op == "&" => self.place_type(place),
            Expression::Name(n) => self.names.get(n).map(|local| local.ty.clone()),
            _ => None,
        };
        let is_executor = |ty: &Ty| matches!(ty, Ty::Executor);
        let borrowed = match (&ungroup(pool).kind, &pool_ty) {
            (Expression::Unary(..), Some(ty)) => {
                is_executor(&classes::unbox(ty.clone()))
                    || matches!(ty, Ty::Ref(inner, _) if is_executor(inner))
            }
            (Expression::Name(_), Some(Ty::Ref(inner, _))) => is_executor(inner),
            _ => false,
        };
        if !borrowed {
            return Err(pool
                .at
                .error("par takes a borrowed ThreadPoolExecutor: .par(&pool)"));
        }
        Ok((pool.clone(), count))
    }

    /// Borrows the pool into a hidden reference local, so it is evaluated in
    /// written order and its loan lasts until the terminal returns.
    fn par_pool(
        &mut self,
        pool: &Expr,
        hidden: &mut Vec<String>,
        ops: &mut Vec<Op>,
    ) -> Result<Expr> {
        let (ty, loan) = self.binding_value(pool, None, ops)?;
        let slot = self.slot(ty.clone(), &pool.at)?;
        ops.push(Op::StoreLocal(slot));
        if let Some(loan) = loan {
            self.bind_reference(slot, loan, false, ops);
        }
        let name = format!("__plenty_par_pool{slot}");
        self.bind(
            name.clone(),
            Local {
                slot,
                ty,
                mutable: false,
            },
        );
        hidden.push(name.clone());
        Ok(name_expr(&pool.at, &name))
    }

    /// A callback for the worker: a named function stays a name; anything
    /// else must be a reusable immutable closure owning its captures, built
    /// here and captured by the worker.
    fn par_callback(
        &mut self,
        callback: &Expr,
        hidden: &mut Vec<String>,
        captures: &mut Vec<String>,
        ops: &mut Vec<Op>,
    ) -> Result<(Expr, Type)> {
        if let Expression::Name(n) = &ungroup(callback).kind
            && let Some(sig) = self.sigs.get(n)
            && !self.names.contains_key(n)
        {
            let output = sig.outputs.first().cloned();
            return Ok((callback.clone(), output));
        }
        let ty = match &ungroup(callback).kind {
            Expression::Anonymous(function) => self.closure_value(function, &callback.at, ops)?,
            _ => self.value(callback, ops)?,
        };
        // Thin values include stored capture-free closures and constructor
        // adapters. Capture the address just like an owned closure; worker
        // certification checks every address with this signature separately.
        if let Ty::Callable(signature) = &ty {
            let output = signature.output.clone();
            let local = self.par_hidden(
                CALLBACK.trim_start_matches("__plenty_par_"),
                ty,
                &callback.at,
                hidden,
                ops,
            )?;
            let Expression::Name(name) = &local.kind else {
                unreachable!()
            };
            captures.push(name.clone());
            return Ok((local, output));
        }
        let closure = match &ty {
            Ty::Closure(c) => c.clone(),
            Ty::Ref(..) => {
                return Err(callback.at.error(
                    "a parallel callback must be owned by the pipeline; move the closure in, not a reference to it",
                ));
            }
            _ => {
                return Err(callback.at.error(
                    "parallel callbacks must be named functions or reusable immutable closures",
                ));
            }
        };
        if closure.once {
            return Err(callback
                .at
                .error("a one-shot closure cannot be a parallel callback: each chunk calls it"));
        }
        if closure.mutable || closure.writable.iter().any(|w| *w) {
            return Err(callback.at.error(
                "a parallel callback cannot have mutable captures: chunks run concurrently",
            ));
        }
        if closure.borrowed
            || closure
                .captures
                .iter()
                .any(|(_, t)| matches!(t, Ty::Ref(..)))
        {
            return Err(callback.at.error(
                "a parallel callback cannot capture borrows: workers outlive the caller's loans; capture owned values",
            ));
        }
        let output = closure.signature.output.clone();
        let local = self.par_hidden(
            CALLBACK.trim_start_matches("__plenty_par_"),
            ty,
            &callback.at,
            hidden,
            ops,
        )?;
        let Expression::Name(name) = &local.kind else {
            unreachable!()
        };
        captures.push(name.clone());
        Ok((local, output))
    }
}

/// The value a borrowed item refers to; other items unchanged.
fn deref(item: &Ty) -> Ty {
    match item {
        Ty::Ref(inner, _) => (**inner).clone(),
        other => other.clone(),
    }
}

fn expr_stmt(e: Expr) -> Stmt {
    Stmt {
        at: e.at.clone(),
        kind: Statement::Expr(e),
    }
}

fn name_expr(at: &Token, name: &str) -> Expr {
    Expr {
        at: at.clone(),
        kind: Expression::Name(name.into()),
    }
}

fn call(at: &Token, name: &str, args: Vec<Expr>) -> Expr {
    Expr {
        at: at.clone(),
        kind: Expression::Call(name.into(), args),
    }
}

fn method(at: &Token, base: Expr, name: &str, args: Vec<Expr>) -> Expr {
    Expr {
        at: at.clone(),
        kind: Expression::Method(Box::new(base), name.into(), args, Pos::of(at)),
    }
}

fn internal_error(error: Box<dyn Error>, at: &Token) -> Box<dyn Error> {
    let text = error.to_string();
    if text.contains("__plenty_par_") {
        at.error(format!(
            "parallel pipeline: {}",
            text.replace("__plenty_par_", "parallel ")
        ))
    } else {
        error
    }
}
