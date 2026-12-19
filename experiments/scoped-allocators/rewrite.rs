//! Insert a borrowed policy argument only on paths to selected factories.
//! Selection uses a real context manager, so all of Plenty's normal exit
//! paths and cleanup ordering apply. The private names cannot be written.
use super::*;
use Expression as E;
use Statement as S;
use plan::{Plan, Routes};

const PREFIX: &str = "$scoped.";
const SPACE: &str = "$scoped.workspace";

fn binding(level: usize) -> String {
    format!("{PREFIX}{level:04}")
}

fn selected_name(name: &str, plan: &Plan) -> String {
    if plan.dispatch && plan.addresses.contains(name) {
        format!("{name}$dispatch")
    } else {
        format!("{name}$selected")
    }
}

pub(super) fn routes(
    f: &mut Function,
    addresses: &mut HashSet<String>,
    locals: &LocalUses,
) -> Routes {
    let mut routes = Routes::default();
    Rewrite {
        locals,
        plan: &Plan::default(),
        scan: Some((&mut routes, addresses)),
        level: 0,
        selected: false,
        owned_policy: None,
        workspace: false,
        inside_scratch: false,
        parent: None,
    }
    .definition(f);
    routes
}

pub(super) fn program(program: &mut modules::Resolved, plan: &Plan) {
    let mut additional = Vec::new();
    for f in &mut program.functions {
        if f.name == "spike_promote" {
            f.name = "$scoped.promote".into();
            let S::Expr(Expr {
                kind: E::GenericCall(name, ..),
                ..
            }) = &mut f.body[0].kind
            else {
                unreachable!("promotion helper in the experiment prelude")
            };
            *name = "$scoped.rebuild".into();
            continue;
        }
        if f.name == "spike_current" {
            f.name = "$scoped.current".into();
            continue;
        }
        let standard =
            f.at.source()
                .is_some_and(|s| program.standard_sources.contains(&s));
        if support_function(&f.name) {
            continue;
        }
        let selected = plan.selected.contains(&f.name);
        let separate = selected && plan.separate_body(&f.name);
        if separate {
            let mut clone = f.clone();
            clone.name = selected_name(&f.name, plan);
            function(&mut clone, plan, true, 0);
            if let Some(target) = plan::byte_factory(&f.name) {
                byte_factory(&mut clone, target);
            }
            additional.push(clone);
        }
        if !standard {
            function(f, plan, selected && !separate, 0);
        }
    }
    program.functions.extend(additional);
    // Conformance is checked before generic specialization. Keep the
    // required method at its declared arity. Only a selected call to
    // the resolved implementation can use its hidden policy argument.
    let required: HashSet<_> = program
        .protocols
        .iter()
        .flat_map(|p| p.methods.iter().map(|m| m.name.as_str()))
        .collect();
    let classes = program
        .classes
        .iter_mut()
        .map(|c| (&c.name, &mut c.methods));
    let enums = program.enums.iter_mut().map(|e| (&e.name, &mut e.methods));
    for (owner, methods) in classes.chain(enums) {
        let mut additional = Vec::new();
        for f in methods.iter_mut() {
            let symbol = crate::record::method(owner, &f.name);
            if plan.methods.contains(&symbol) {
                let index = usize::from(!classes::type_function(f));
                let selected = plan.selected.contains(&symbol);
                let separate = selected
                    && (required.contains(f.name.as_str())
                        || owner.starts_with("std.") && f.name != "__init__");
                if separate {
                    let mut clone = f.clone();
                    clone.name.push_str("$selected");
                    function(&mut clone, plan, true, index);
                    if let Some(target) = plan::byte_projection(owner, &f.name) {
                        byte_projection(&mut clone, target);
                    }
                    additional.push(clone);
                }
                function(f, plan, selected && !separate, index);
            }
        }
        methods.extend(additional);
    }
}

// Keep the declaration and redirect only its body. In particular a
// caller of from_bytes cannot supply extra slice bounds, and from_list
// still accepts its original named argument. Empty requests capacity 0.
fn byte_factory(f: &mut Function, target: &str) {
    let at = &f.at;
    let policy = expr(at, E::Name(f.inputs[0].0.clone()));
    let value = match f.inputs.get(1) {
        Some((name, _)) => E::Name(name.clone()),
        None => E::Number("0".into()),
    };
    let call = method(policy, target, vec![expr(at, value)]);
    f.body = vec![Stmt {
        at: at.clone(),
        kind: S::Expr(expr(at, call)),
    }];
}

// Bytes.slice checks both endpoints before creating its native owner.
// Retain that check before taking a view, whose bounds would clamp.
// Bytes.to_list uses the whole view and needs no range check.
fn byte_projection(f: &mut Function, target: &str) {
    let at = &f.at;
    let input = |i: usize| expr(at, E::Name(f.inputs[i].0.clone()));
    let range = target == "slice_bytes";
    f.body.truncate(usize::from(range));
    let bounds = SliceBounds {
        start: range.then(|| input(2)),
        stop: range.then(|| input(3)),
        step: None,
    };
    let view = lend(expr(at, E::Slice(Box::new(input(0)), Box::new(bounds))));
    let call = method(input(1), target, vec![view]);
    f.body.push(Stmt {
        at: at.clone(),
        kind: S::Expr(expr(at, call)),
    });
}

fn policy_type(at: &Token, owned: bool) -> TypeRef {
    let ty = TypeRef {
        at: at.clone(),
        name: Some("std.alloc.Allocator".into()),
        args: vec![],
        concrete: None,
        metadata: None,
    };
    // A lazy producer can cross its creation scope. It must own its
    // policy for as long as a suspended frame can resume or be dropped.
    if owned {
        ty
    } else {
        TypeRef {
            name: Some("&".into()),
            args: vec![ty.clone()],
            ..ty
        }
    }
}

fn widen_callable(ty: &mut TypeRef) {
    for arg in &mut ty.args {
        widen_callable(arg);
    }
    if matches!(ty.name.as_deref(), Some("Callable" | "OnceCallable")) {
        ty.metadata.get_or_insert_default().scoped_dispatch = true;
        ty.args.insert(0, policy_type(&ty.at, false));
    }
}

fn function(f: &mut Function, plan: &Plan, selected: bool, index: usize) {
    if plan.dispatch {
        for (_, ty) in &mut f.inputs {
            widen_callable(ty);
        }
        for (_, ty) in &mut f.type_params {
            if let Some(ty) = ty {
                widen_callable(ty);
            }
        }
        widen_callable(&mut f.output);
    }
    let level = usize::from(selected);
    let frame_policy = selected && f.output.name.as_deref() == Some("Generator");
    if selected {
        let at = &f.at;
        let input = policy_type(at, frame_policy);
        f.inputs.insert(index, (binding(level), input));
        if !f.input_at.is_empty() {
            f.input_at.insert(index, at.clone());
        }
        if !f.defaults.is_empty() {
            f.defaults.insert(index, None);
        }
    }
    Rewrite {
        locals: &plan.locals,
        plan,
        scan: None,
        level,
        selected,
        owned_policy: frame_policy.then_some(level),
        workspace: false,
        inside_scratch: false,
        parent: None,
    }
    .definition(f);
}

fn expr(at: &Token, kind: E) -> Expr {
    Expr {
        at: at.clone(),
        kind,
    }
}
fn system(at: &Token) -> Expr {
    expr(at, E::Call("std.alloc.system".into(), vec![]))
}
fn lend(value: Expr) -> Expr {
    expr(&value.at.clone(), E::Unary("&".into(), Box::new(value)))
}
// A method automatically borrows its receiver. Keep a frame-owned policy
// as a place so no owned temporary is synthesized from the borrow.
fn receiver(policy: Expr) -> Expr {
    match policy.kind {
        E::Unary(ref op, inner) if op == "&" => *inner,
        _ => policy,
    }
}

fn method(policy: Expr, name: &str, args: Vec<Expr>) -> E {
    let base = receiver(policy);
    let pos = Pos::of(&base.at);
    E::Method(Box::new(base), name.into(), args, pos)
}

struct Rewrite<'a> {
    locals: &'a LocalUses,
    plan: &'a Plan,
    scan: Option<(&'a mut Routes, &'a mut HashSet<String>)>,
    level: usize,
    selected: bool,
    owned_policy: Option<usize>,
    workspace: bool,
    inside_scratch: bool,
    // Frozen at scratch entry. Nested selections cannot redirect promotion.
    parent: Option<Expr>,
}

impl Rewrite<'_> {
    fn definition(&mut self, f: &mut Function) {
        // The ordinary call wrapper evaluates omitted defaults in the
        // callee's error context. Its supplied arguments include the
        // hidden policy, so a default can inherit just like the body.
        for value in f.defaults.iter_mut().flatten() {
            self.expression(value);
        }
        self.block(&mut f.body);
    }

    fn policy(&self, at: &Token) -> Expr {
        if self.selected {
            let local = expr(at, E::Name(binding(self.level)));
            if self.owned_policy == Some(self.level) {
                lend(local)
            } else {
                local
            }
        } else {
            lend(system(at))
        }
    }

    fn call(&mut self, f: &mut String, at: &Token) -> Option<Expr> {
        if let Some((routes, _)) = &mut self.scan {
            routes
                .calls
                .push((f.clone(), (self.level > 0).then_some(self.selected)));
            return None;
        }
        if !self.plan.selected.contains(f) {
            return None;
        }
        let generator = self.plan.generators.contains(f);
        if self.plan.separate_body(f) {
            if !self.selected {
                return None;
            }
            *f = selected_name(f, self.plan);
        }
        let policy = self.policy(at);
        Some(if generator {
            expr(at, E::Call("$scoped.current".into(), vec![policy]))
        } else {
            policy
        })
    }

    // Only the final scratch expression and a direct return can promote.
    // After that copy the body has no chance to mutate the result.
    fn exit(&self, value: &mut Expr) {
        let Some(parent) = &self.parent else { return };
        let E::Try(call) = &mut value.kind else {
            return;
        };
        if let E::Call(name, args) = &mut call.kind
            && special(name, "promote")
            && args.len() == 1
            && !self.locals.contains(&call.at)
        {
            *name = "$scoped.promote".into();
            args.insert(0, parent.clone());
        }
    }

    fn block(&mut self, body: &mut [Stmt]) {
        for s in body {
            match &mut s.kind {
                S::With {
                    manager,
                    name,
                    body,
                } => {
                    let at = &manager.at;
                    let mut owners = vec![];
                    let override_root =
                        matches!(&manager.kind, E::Call(f, _) if special(f, "system"));
                    let selection = matches!(&manager.kind, E::Call(f, _) if special(f, "use"));
                    let (space, scratch) = match &manager.kind {
                        E::Try(inner) if !self.locals.contains(&inner.at) => match &inner.kind {
                            E::Call(f, args) if special(f, "scratch_space") => (true, Some(args)),
                            E::Call(f, args) if special(f, "scratch") => (false, Some(args)),
                            _ => (false, None),
                        },
                        _ => (false, None),
                    };
                    if self.locals.contains(at)
                        || !(override_root || selection || scratch.is_some())
                    {
                        self.expression(manager);
                        self.block(body);
                        continue;
                    }
                    if let Some((routes, _)) = &mut self.scan {
                        routes.selects |= !override_root;
                        if scratch.is_some() && self.level == 0 {
                            // The region is allocated by the caller's provider.
                            routes.fresh = true;
                        }
                        if let Some(args) = scratch {
                            if space && (self.workspace || self.inside_scratch || args.len() != 1) {
                                routes.error = Some(at.error(
                                    "scratch_space expects one size outside any scratch scope",
                                ));
                            } else if args.is_empty() && (!self.workspace || self.inside_scratch) {
                                routes.error = Some(
                                    at.error("scratch() requires an idle enclosing scratch_space"),
                                );
                            } else if args.len() > 1 {
                                routes.error =
                                    Some(at.error("scratch expects a single size in bytes"));
                            } else if name.is_some() {
                                routes.error =
                                    Some(at.error("a scratch scope has no allocator binding"));
                            }
                        }
                        let entering = scratch.is_some();
                        self.expression(manager);
                        if space {
                            self.workspace = true;
                            self.block(body);
                            self.workspace = false;
                            continue;
                        }
                        let inside = self.inside_scratch;
                        self.inside_scratch |= entering;
                        self.level += 1;
                        let outer = self.selected;
                        self.selected = !override_root;
                        self.block(body);
                        self.inside_scratch = inside;
                        self.selected = outer;
                        self.level -= 1;
                        continue;
                    }
                    let mut previous = None;
                    let is_scratch = scratch.is_some();
                    let selected = if let Some(args) = scratch {
                        // Promotion always targets the selection at batch
                        // entry, even if a different parent supplied storage.
                        let parent = if self.selected {
                            self.policy(at)
                        } else {
                            let root = if space {
                                "$scoped.space_parent".into()
                            } else {
                                format!("$scratch.parent.{}", self.level)
                            };
                            owners.push(Stmt {
                                at: at.clone(),
                                kind: S::Assign {
                                    name: root.clone(),
                                    mutable: false,
                                    annotation: None,
                                    value: system(at),
                                },
                            });
                            lend(expr(at, E::Name(root)))
                        };
                        let owner = if space {
                            SPACE.into()
                        } else {
                            format!("$scratch.owner.{}", self.level)
                        };
                        // Keep the lexical boundary marker for both forms.
                        // A batch only borrows its already reserved workspace.
                        let restart = args.is_empty();
                        let value = if restart {
                            lend(expr(at, E::Name(SPACE.into())))
                        } else {
                            let mut inputs = vec![parent.clone()];
                            for mut arg in args.iter().cloned() {
                                self.expression(&mut arg);
                                inputs.push(arg);
                            }
                            let create =
                                expr(at, E::GenericCall("$scoped.region".into(), vec![], inputs));
                            expr(at, E::Try(Box::new(create)))
                        };
                        owners.push(Stmt {
                            at: at.clone(),
                            kind: S::Assign {
                                name: owner.clone(),
                                mutable: false,
                                annotation: None,
                                value,
                            },
                        });
                        if space {
                            // Holding storage changes neither the selected
                            // provider nor the escape rules between batches.
                            manager.kind = E::Call("SpikeSelection".into(), vec![]);
                            self.block(body);
                            body.splice(..0, owners);
                            continue;
                        }
                        previous = self.parent.replace(parent);
                        if let Some(Stmt {
                            kind: S::Expr(value),
                            ..
                        }) = body.last_mut()
                        {
                            self.exit(value);
                        }
                        let handle = expr(at, E::Name(owner));
                        if restart {
                            owners.push(Stmt {
                                at: at.clone(),
                                kind: S::Expr(expr(
                                    at,
                                    E::GenericCall(
                                        "$scoped.restart".into(),
                                        vec![],
                                        vec![handle.clone()],
                                    ),
                                )),
                            });
                            handle
                        } else {
                            lend(handle)
                        }
                    } else if override_root {
                        let root = format!("$root.{}", self.level);
                        owners.push(Stmt {
                            at: at.clone(),
                            kind: S::Assign {
                                name: root.clone(),
                                mutable: false,
                                annotation: None,
                                value: system(at),
                            },
                        });
                        lend(expr(at, E::Name(root)))
                    } else if let E::Call(f, args) = &manager.kind
                        && special(f, "use")
                        && let [arg] = args.as_slice()
                    {
                        // The factory runs under the surrounding selection.
                        // Install its result only after construction succeeds.
                        let mut value = arg.clone();
                        self.expression(&mut value);
                        value
                    } else {
                        continue;
                    };
                    manager.kind = E::Call("SpikeSelection".into(), vec![]);
                    self.level += 1;
                    let outer = self.selected;
                    self.selected = !override_root;
                    let mut local = binding(self.level);
                    if override_root {
                        local.push_str(".system");
                    }
                    owners.push(Stmt {
                        at: at.clone(),
                        kind: S::Assign {
                            name: local,
                            mutable: false,
                            annotation: None,
                            value: selected,
                        },
                    });
                    self.block(body);
                    if is_scratch {
                        self.parent = previous;
                    }
                    body.splice(..0, owners);
                    self.level -= 1;
                    self.selected = outer;
                }
                S::Assign {
                    annotation, value, ..
                } => {
                    if self.plan.dispatch
                        && let Some(ty) = annotation
                    {
                        widen_callable(ty);
                    }
                    self.expression(value);
                }
                S::Return(Some(e)) => {
                    self.exit(e);
                    self.expression(e);
                }
                S::Expr(e) | S::Yield(e) | S::Unpack { value: e, .. } => self.expression(e),
                S::SetIndex { target, value } | S::Augment { target, value, .. } => {
                    self.expression(target);
                    self.expression(value);
                }
                S::If {
                    condition,
                    yes,
                    elifs,
                    no,
                } => {
                    self.expression(condition);
                    self.block(yes);
                    for arm in elifs {
                        self.expression(&mut arm.condition);
                        self.block(&mut arm.body);
                    }
                    self.block(no);
                }
                S::For { iterable, body, .. }
                | S::While {
                    condition: iterable,
                    body,
                } => {
                    self.expression(iterable);
                    self.block(body);
                }
                S::Match { value, cases } => self.cases(value, cases),
                _ => {}
            }
        }
    }

    fn cases(&mut self, value: &mut Expr, cases: &mut [enums::Case]) {
        self.expression(value);
        for case in cases {
            self.block(&mut case.body);
        }
    }

    fn anonymous(&mut self, f: &mut Function) {
        if self.scan.is_some() || !self.selected {
            self.block(&mut f.body);
            return;
        }
        let demand = routes(f, &mut HashSet::default(), self.locals);
        if !demand.fresh
            && !(self.plan.dispatch && demand.indirect)
            && !demand
                .calls
                .iter()
                .any(|(target, mode)| mode.is_none() && self.plan.selected.contains(target))
        {
            self.block(&mut f.body);
            return;
        }
        // A closure can escape its construction scope. Give it a
        // retained handle in its environment.
        self.level += 1;
        let name = binding(self.level);
        let outer = self.owned_policy;
        self.owned_policy = f.once.then_some(self.level);
        self.block(&mut f.body);
        self.owned_policy = outer;
        self.level -= 1;
        f.captures.push(Capture {
            name,
            borrowed: false,
            mutable: false,
        });
    }

    fn range_inputs(&mut self, base: &mut Expr, bounds: &mut SliceBounds) {
        self.expression(base);
        for bound in bounds.iter_mut() {
            self.expression(bound);
        }
    }

    fn expression(&mut self, e: &mut Expr) {
        let at = &e.at;
        // A local and a declaration in another module can share a
        // spelling. Only the declaration takes a direct policy argument.
        if matches!(e.kind, E::Name(_) | E::Call(..)) && self.locals.contains(at) {
            match &mut e.kind {
                E::Name(_) => return,
                E::Call(_, args) => {
                    if self.level == 0
                        && let Some((routes, _)) = &mut self.scan
                    {
                        routes.indirect = true;
                    }
                    for arg in args {
                        self.expression(arg);
                    }
                    return;
                }
                _ => {}
            }
        }
        if let Some((routes, addresses)) = &mut self.scan {
            if self.level == 0 {
                routes.indirect |= matches!(&e.kind, E::Invoke(..));
                routes.fresh |= match &e.kind {
                    E::Call(f, _) | E::GenericCall(f, _, _) => {
                        special(f, "current")
                            || f.starts_with("__path_")
                                && crate::filesystem::FsOp::named(f)
                                    .and_then(native::path_result)
                                    .is_some()
                            || matches!(
                                f.as_str(),
                                "list"
                                    | "clist"
                                    | "dict"
                                    | "set"
                                    | "copy"
                                    | "encode_utf8"
                                    | "decode_utf8"
                                    | "sorted"
                                    | "Box"
                                    | "Shared"
                                    | "__regex_text_slice"
                            )
                    }
                    E::Constructor(ty, _) => {
                        matches!(ty.name.as_deref(), Some("list" | "clist" | "dict" | "set"))
                    }
                    E::Method(_, name, args, _) => {
                        sqlite_read(name, args.len()).is_some()
                            || text_methods::factory_result(name).is_some()
                            || matches!(
                                name.as_str(),
                                "repr"
                                    | "from"
                                    | "new"
                                    | "with_capacity"
                                    | "collect"
                                    | "try_collect"
                                    | "into_keys"
                                    | "into_values"
                                    | "keys_snapshot"
                                    | "values_snapshot"
                                    | "to_set"
                                    | "union"
                                    | "intersection"
                                    | "difference"
                                    | "symmetric_difference"
                                    | "sort_stable_by_key"
                                    | "sort_by_cached_key"
                            )
                    }
                    E::Format(_) | E::Collection { .. } | E::Slice(..) => true,
                    E::Binary(op, ..) => op == "+",
                    _ => false,
                };
            }
            let mut method = |name: &str| {
                routes.calls.push((
                    plan::method_group(name),
                    (self.level > 0).then_some(self.selected),
                ));
            };
            match &e.kind {
                E::Call(name, _) if name == "copy" => method("_copy"),
                E::Method(_, name, ..) => method(name),
                E::GenericMethod(_, name, ..) => method(name),
                E::Name(name) | E::GenericValue(name, _) => {
                    addresses.insert(name.clone());
                }
                _ => {}
            }
        }
        match &mut e.kind {
            E::Name(name) | E::GenericValue(name, _)
                if self.scan.is_none()
                    && self.plan.dispatch
                    && self.plan.addresses.contains(name) =>
            {
                *name = selected_name(name, self.plan);
            }
            E::Call(f, args) | E::GenericCall(f, _, args) => {
                if f == "spawn"
                    && let Some((worker, inputs)) = args.split_first_mut()
                    && !self.locals.contains(&worker.at)
                    && let E::Name(target) = &mut worker.kind
                {
                    for arg in inputs {
                        self.expression(arg);
                    }
                    if let Some(policy) = self.call(target, at) {
                        args.insert(1, policy);
                    }
                    return;
                }
                for arg in &mut *args {
                    self.expression(arg);
                }
                let policy = self.call(f, at);
                if self.scan.is_some() {
                    return;
                }
                if let Some(policy) = policy {
                    args.insert(0, policy);
                } else if let Some(arity) = arena_arity(f) {
                    if args.len() == arity && !special(f, "spare") {
                        args.insert(0, lend(system(at)));
                    }
                    *f = match f.rsplit('.').next().unwrap() {
                        "budget" => "spike_budget",
                        "spare" => "spike_spare",
                        "pool" => "spike_pool",
                        "bump" => "spike_bump",
                        _ => "spike_trace",
                    }
                    .into();
                } else if f != "$scoped.promote" && special(f, "promote") {
                    *f = "$scoped.bad_promotion".into();
                } else if special(f, "scratch") || special(f, "scratch_space") {
                    *f = "$scoped.bad_scratch".into();
                } else if special(f, "current") {
                    e.kind = if !self.selected {
                        system(at).kind
                    } else {
                        E::Call("$scoped.current".into(), vec![self.policy(at)])
                    };
                }
            }
            E::Method(base, _, args, _)
            | E::GenericMethod(base, _, _, args, _)
            | E::Invoke(base, args) => {
                self.expression(base);
                for arg in &mut *args {
                    self.expression(arg);
                }
            }
            // A borrowed range only projects an existing owner. Its bounds
            // and base can still contain allocating calls.
            E::Unary(op, v) if matches!(op.as_str(), "&" | "&mut") => {
                if let E::Slice(base, bounds) = &mut ungroup_mut(v).kind {
                    self.range_inputs(base, bounds);
                } else {
                    self.expression(v);
                }
            }
            E::NamedArgument(_, v)
            | E::Group(v)
            | E::Try(v)
            | E::Unary(_, v)
            | E::Member(v, ..) => self.expression(v),
            E::Binary(_, a, b) | E::Index(a, b) => {
                self.expression(a);
                self.expression(b);
            }
            E::Conditional { condition, yes, no } => {
                self.expression(condition);
                self.expression(yes);
                self.expression(no);
            }
            E::Collection {
                entries, clauses, ..
            } => {
                for clause in clauses {
                    match clause {
                        Clause::For(_, v) | Clause::If(v) | Clause::Unpack(_, _, v) => {
                            self.expression(v)
                        }
                    }
                }
                for (key, value) in entries {
                    self.expression(key);
                    if let Some(v) = value {
                        self.expression(v);
                    }
                }
            }
            E::Constructor(ty, items) => {
                for item in &mut *items {
                    self.expression(item);
                }
                if let Some(name) = &mut ty.name
                    && (self.scan.is_some() || self.plan.constructors.contains(name))
                    && let Some(policy) = self.call(name, at)
                {
                    items.insert(0, policy);
                }
            }
            E::Tuple(items) => {
                for item in items {
                    self.expression(item);
                }
            }
            E::Slice(base, bounds) => self.range_inputs(base, bounds),
            E::Format(format) => {
                for item in format.operands_mut() {
                    self.expression(item);
                }
            }
            E::Anonymous(f) => {
                // A closure returns to its caller, not from the surrounding
                // scratch scope. Only its own scratch exits may promote.
                let saved = self.parent.take();
                self.anonymous(f);
                self.parent = saved;
            }
            // Until names resolve, either reading of a bracketed call
            // can require the prelude.
            E::Ambiguous { generic, index } if self.scan.is_some() => {
                self.expression(generic);
                if let Ok(index) = index {
                    self.expression(index);
                }
            }
            E::Block(body) | E::Checked(_, body) => self.block(body),
            E::Match(value, cases) => self.cases(value, cases),
            _ => {}
        }
    }
}

impl Lower<'_> {
    pub(in crate::frontend) fn scoped_method_args(
        &self,
        callee: &mut String,
        at: &Token,
        args: &[Expr],
    ) -> Option<Vec<Expr>> {
        if !self.sigs.contains_key("$scoped.current") {
            return None;
        }
        let policy = self.scoped_policy(at);
        if policy.is_some() {
            let selected = format!("{callee}$selected");
            if self.sigs.contains_key(&selected) || self.generics.templates.contains_key(&selected)
            {
                *callee = selected;
            }
        }
        let callee = callee.as_str();
        let owned = if let Some(template) = self.generics.templates.get(callee) {
            let (name, ty) = template.inputs.iter().find(|(n, _)| n != "self")?;
            name.starts_with(PREFIX)
                .then_some(ty.name.as_deref() != Some("&"))?
        } else {
            let (name, ty) = self
                .sigs
                .get(callee)?
                .inputs
                .iter()
                .find(|(n, _)| n != "self")?;
            name.starts_with(PREFIX)
                .then_some(!matches!(ty, Ty::Ref(..)))?
        };
        let policy = policy.unwrap_or_else(|| lend(system(at)));
        let policy = if owned {
            expr(at, E::Call("$scoped.current".into(), vec![policy]))
        } else {
            policy
        };
        Some(
            std::iter::once(policy)
                .chain(args.iter().cloned())
                .collect(),
        )
    }

    // Materialize the hidden capture at closure construction. A synthetic
    // outer block would make unrelated borrowed captures escape that block.
    pub(in crate::frontend) fn scoped_capture(&self, name: &str, at: &Token) -> Option<Expr> {
        if !name.starts_with(PREFIX) {
            return None;
        }
        let policy = self.scoped_policy(at)?;
        Some(expr(at, E::Call("$scoped.current".into(), vec![policy])))
    }

    // The sort adapter takes a one-argument key, even when a thin
    // function has a hidden policy input. Capture the function once and
    // let the normal indirect-call path supply the sort caller's policy.
    pub(in crate::frontend) fn scoped_sort_key(
        &mut self,
        key: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Expr>> {
        if !self.sigs.scoped_dispatch() || matches!(key.kind, E::Anonymous(_)) {
            return Ok(None);
        }
        let Some(mut ty) = self
            .expression_type_hint(key)
            .or_else(|| self.place_type(key))
        else {
            return Ok(None);
        };
        while let Ty::Ref(inner, _) = ty {
            ty = (*inner).clone();
        }
        let Ty::Callable(sig) = &ty else {
            return Ok(None);
        };
        let ([Ty::Ref(policy, false), row], Some(output)) = (&*sig.inputs, &sig.output) else {
            return Ok(None);
        };
        if !matches!(policy.as_ref(), Ty::Class(c) if c.name.as_ref() == "std.alloc.Allocator") {
            return Ok(None);
        }
        let at = &key.at;
        let selected = self.scoped_policy(at).is_some();
        let mut stored = self.value(key, ops)?;
        while let Ty::Ref(inner, _) = stored {
            stored = (*inner).clone();
            ops.push(Op::ReadRef(stored.clone()));
        }
        if stored != ty {
            return Err(at.error("scoped sort key changed type during evaluation"));
        }
        let slot = self.slot(stored.clone(), at)?;
        ops.push(Op::StoreLocal(slot));
        let name = format!("<sort function {slot}>");
        self.bind(
            name.clone(),
            Local {
                slot,
                ty: stored,
                mutable: false,
            },
        );
        let captures = std::iter::once(name.clone())
            .chain(selected.then(|| binding(1)))
            .map(|name| Capture {
                name,
                borrowed: false,
                mutable: false,
            })
            .collect();
        let row_name = "$row".to_owned();
        let invocation = E::Call(name, vec![expr(at, E::Name(row_name.clone()))]);
        let function = Function {
            once: false,
            captures,
            foreign: None,
            export: None,
            export_thread_safe: false,
            export_exact: false,
            name: String::new(),
            type_params: vec![],
            at: at.clone(),
            inputs: vec![(row_name, generics::type_ref(row, at))],
            defaults: vec![],
            input_at: vec![],
            output: generics::type_ref(output, at),
            doc: String::new(),
            doc_at: None,
            body: vec![Stmt {
                at: at.clone(),
                kind: S::Expr(expr(at, invocation)),
            }],
        };
        Ok(Some(expr(at, E::Anonymous(Box::new(function)))))
    }

    // Thin function pointers borrow the caller's policy at invocation.
    // A closure has a distinct representation and captures at construction.
    pub(in crate::frontend) fn scoped_indirect(
        &self,
        at: &Token,
        sig: &crate::op::CallableSig,
        args: &[Expr],
    ) -> Option<Vec<Expr>> {
        if !self.sigs.scoped_dispatch() {
            return None;
        }
        let first = sig.inputs.first()?;
        let ty = if let Ty::Ref(inner, _) = first {
            inner.as_ref()
        } else {
            first
        };
        if !matches!(ty, Ty::Class(c) if c.name.as_ref() == "std.alloc.Allocator") {
            return None;
        }
        let policy = self.scoped_policy(at).unwrap_or_else(|| lend(system(at)));
        let policy = if matches!(first, Ty::Ref(..)) {
            policy
        } else {
            expr(at, E::Call("$scoped.current".into(), vec![policy]))
        };
        Some(
            std::iter::once(policy)
                .chain(args.iter().cloned())
                .collect(),
        )
    }

    // Only the native statement needs an adapter. An ordinary Plenty
    // class can also define text() or blob() with the same arity.
    pub(in crate::frontend) fn scoped_method(
        &self,
        base: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Option<(&'static str, Vec<Expr>)> {
        let target = sqlite_read(name, args.len())?;
        let policy = self.scoped_policy(&base.at)?;
        let ty = self
            .place_type(base)
            .or_else(|| self.expression_type_hint(base))?;
        let mut ty = &ty;
        while let Ty::Ref(inner, _) = ty {
            ty = inner;
        }
        let Ty::Class(class) = ty else { return None };
        let receiver = class.name.split('[').next()?;
        if receiver != "std.db.sqlite.Statement" {
            return None;
        }
        let mut args = args.to_vec();
        args.push(policy);
        Some((target, args))
    }

    pub(in crate::frontend) fn scoped_join(
        &mut self,
        base: &Expr,
        argument: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let (_, loan) = self.view_argument(base, false, true, ops)?;
        let (ty, loans) = self.join_input(argument, true, ops)?;
        let original = CollectionOp::TextTryJoin(ty);
        let (_, result) = original.signature();
        self.emit_factory(original, &result, &base.at, ops)?;
        Self::end_reads(loans, ops);
        Self::end_reads(vec![loan], ops);
        Ok(Some(result))
    }

    // A computed receiver may have no type hint. Observation has already
    // saved the owner until the end of the expression. Borrow that same slot
    // so the receiver runs once and remains live through argument evaluation.
    pub(in crate::frontend) fn scoped_temporary_text(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Option<Result<Type>> {
        let &Op::LoadLocal(slot) = ops.last()? else {
            return None;
        };
        text_methods::factory_result(name)?;
        self.scoped_policy(&base.at)?;
        let binding = format!("$text.{slot}");
        let held = expr(&base.at, E::Name(binding.clone()));
        ops.pop();
        self.names.insert(
            binding.clone(),
            Local {
                slot,
                ty: Ty::Str,
                mutable: false,
            },
        );
        let outcome = self.text_range_method(&held, name, args, ops);
        self.names.remove(&binding);
        if outcome.is_none() {
            ops.push(Op::LoadLocal(slot));
        }
        outcome
    }

    pub(in crate::frontend) fn scoped_view_copy(
        &self,
        view: &Expr,
        element: &Ty,
        at: &Token,
    ) -> Option<Expr> {
        let target = if matches!(element, Ty::Shared(_)) {
            "share_view"
        } else {
            "copy_view"
        };
        Some(expr(
            at,
            method(self.scoped_policy(at)?, target, vec![view.clone()]),
        ))
    }

    pub(in crate::frontend) fn scoped_policy(&self, at: &Token) -> Option<Expr> {
        self.names
            .keys()
            .filter(|n| n.starts_with(PREFIX))
            .max()
            .filter(|n| !n.ends_with(".system"))
            .map(|name| {
                let policy = expr(at, E::Name(name.clone()));
                if matches!(self.names[name].ty, Ty::Ref(..)) {
                    policy
                } else {
                    lend(policy)
                }
            })
    }

    pub(in crate::frontend) fn scoped_concat(
        &mut self,
        left: &Expr,
        right: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let Some(policy) = self.scoped_policy(&left.at) else {
            return Ok(None);
        };
        let text = |e| self.is_text_view(e) || self.slice_view_type(e, false) == Some(text_view());
        if !text(left) && !text(right) {
            return Ok(None);
        }
        let call = method(policy, "concat_text", vec![left.clone(), right.clone()]);
        self.expr(&expr(&left.at, call), ops)
    }

    pub(in crate::frontend) fn scoped_collection(
        &mut self,
        policy: Expr,
        ty: &Ty,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let (factory, types) = match ty {
            Ty::List(t) => ("list_with_capacity", vec![generics::type_ref(t, at)]),
            Ty::Set(t) => ("set_with_capacity", vec![generics::type_ref(t, at)]),
            Ty::Dict(k, v) => (
                "dict_with_capacity",
                vec![generics::type_ref(k, at), generics::type_ref(v, at)],
            ),
            _ => return Err(at.error("unsupported scoped collection")),
        };
        // A computed capacity has already been checked and evaluated.
        // Keep it in a temporary. Displays need only a constant operand.
        let size = if let Some(Op::PushInt(Value::I64(n))) = ops.last()
            && *n >= 0
        {
            let size = E::Number(n.to_string());
            ops.pop();
            size
        } else {
            E::Name(self.hide(Ty::I64, at, ops)?)
        };
        let size = expr(at, size);
        self.generic_method(
            &receiver(policy),
            factory,
            &types,
            std::slice::from_ref(&size),
            ops,
        )?;
        if let E::Name(name) = size.kind {
            self.names.remove(&name);
        }
        Ok(())
    }

    pub(in crate::frontend) fn scoped_slice(
        &mut self,
        policy: Expr,
        base: &Expr,
        bounds: &SliceBounds,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let at = &base.at;
        // A computed owner (including another slice) has to be held
        // through the call anyway. Resolve its type once before choosing
        // among the factories that accept the same byte view.
        let input = if self.is_view(base) || self.is_text_view(base) {
            base.clone()
        } else {
            let argument = lend(base.clone());
            self.held_temporary(&argument, false, None, ops)?
                .unwrap_or(argument)
        };
        if let Some(ref view @ Ty::View(ref element, _)) = self.list_view_type(&input) {
            Self::check_view_slice(at, bounds, view, element)?;
        }
        let base = match &input.kind {
            E::Unary(_, owner) => owner.as_ref(),
            _ => &input,
        };
        let hinted = self
            .place_type(base)
            .or_else(|| self.expression_type_hint(base));
        let mut ty = hinted.as_ref();
        while let Some(Ty::Ref(t, _)) = ty {
            ty = Some(t);
        }
        let factory = if self.is_text_view(&input)
            || self.slice_view_type(base, false) == Some(text_view())
        {
            "slice_text"
        } else if matches!(ungroup(base).kind, E::Bytes(_))
            || matches!(ty, Some(Ty::ByteStr))
            || matches!(ty, Some(Ty::Class(c)) if c.name.as_ref() == BYTES_CLASS)
        {
            "slice_bytes"
        } else if matches!(ty, Some(Ty::Clist(_))) {
            "slice_clist"
        } else {
            "slice"
        };
        let mut args = vec![input];
        for (label, bound) in [
            ("start", &bounds.start),
            ("stop", &bounds.stop),
            ("step", &bounds.step),
        ] {
            if let Some(b) = bound {
                args.push(expr(
                    &b.at,
                    E::NamedArgument(label.into(), Box::new(b.clone())),
                ));
            }
        }
        self.value(&expr(at, method(policy, factory, args)), ops)
    }
}
