//! Insert a borrowed policy argument only on paths to selected factories.
//! Selection uses a real context manager, so all of Plenty's normal exit
//! paths and cleanup ordering apply. The private names cannot be written.
use super::*;
use Expression as E;
use Statement as S;
use plan::{Plan, Routes};

// Only numbered policy bindings participate in selection. An idle
// workspace and its parent also live in the enclosing frame, but neither
// should override the surrounding policy between batches.
const PREFIX: &str = "$scoped.policy.";

// Check even an empty scope. No allocation inside it would otherwise
// require the operand to be an allocator.
pub(in crate::frontend) fn check_binding(name: &str, ty: &Ty, at: &Token) -> Result<()> {
    if name.starts_with(PREFIX) {
        let owner = match ty {
            Ty::Ref(inner, false) => inner.as_ref(),
            _ => ty,
        };
        if !matches!(owner, Ty::Class(class) if class.name.as_ref() == "std.alloc.Allocator") {
            return Err(at.error("use expects a std.alloc.Allocator or a shared reference to one"));
        }
    }
    Ok(())
}
const SPACE: &str = "$scoped.workspace";

fn binding(level: usize) -> String {
    format!("{PREFIX}{level:04}")
}

fn callback_name(at: &Token) -> String {
    format!("$callback.{:?}.{}.{}", at.file, at.line, at.column)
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
        if f.name == "$scoped.promote" {
            // Resolution disambiguates generic calls from type constructors.
            let S::Expr(Expr {
                kind: E::GenericCall(name, ..),
                ..
            }) = &mut f.body[0].kind
            else {
                unreachable!("promotion helper in the allocator prelude")
            };
            *name = "$scoped.rebuild".into();
            continue;
        }
        let standard =
            f.at.source()
                .is_some_and(|s| program.standard_sources.contains(&s));
        if reserved(&f.name, plan.locals.experimental) {
            continue;
        }
        let selected = plan.selected.contains(&f.name);
        let separate = selected && plan.separate_body(&f.name);
        if separate {
            let mut clone = f.clone();
            clone.name.push_str("$selected");
            function(&mut clone, plan, true, 0);
            if let Some(target) = plan::byte_factory(&f.name) {
                byte_factory(&mut clone, target, 1);
            }
            additional.push(clone);
        }
        if plan.addresses.contains(&f.name) {
            callback(f, plan);
        } else if !standard {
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
            if plan.addresses.contains(&symbol) {
                callback(f, plan);
            } else if plan.methods.contains(&symbol) {
                let index = usize::from(!classes::type_function(f));
                let selected = plan.selected.contains(&symbol);
                let separate = selected
                    && (required.contains(f.name.as_str())
                        || owner.starts_with("std.") && f.name != "__init__");
                if separate {
                    let mut clone = f.clone();
                    clone.name.push_str("$selected");
                    function(&mut clone, plan, true, index);
                    if let Some(target) = plan::projection(owner, &f.name) {
                        projection(&mut clone, target);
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
fn byte_factory(f: &mut Function, target: &str, index: usize) {
    let at = &f.at;
    let policy = expr(at, E::Name(binding(1)));
    let value = match f.inputs.get(index) {
        Some((name, _)) => E::Name(name.clone()),
        None => E::Number("0".into()),
    };
    let call = method(policy, target, vec![expr(at, value)]);
    f.body = vec![Stmt {
        at: at.clone(),
        kind: S::Expr(expr(at, call)),
    }];
}

fn projection(f: &mut Function, target: plan::Projection) {
    let at = &f.at;
    let input = |i: usize| expr(at, E::Name(f.inputs[i].0.clone()));
    let call = match target {
        plan::Projection::Statement(adapter) => {
            f.body.clear();
            method(input(0), adapter, vec![input(2), input(1)])
        }
        plan::Projection::Bytes(adapter) => {
            // Keep the range check before taking a view, whose bounds
            // would clamp. Bytes.to_list uses the whole view.
            let range = adapter == "slice_bytes";
            f.body.truncate(usize::from(range));
            let bounds = SliceBounds {
                start: range.then(|| input(2)),
                stop: range.then(|| input(3)),
                step: None,
            };
            let view = lend(expr(at, E::Slice(Box::new(input(0)), Box::new(bounds))));
            method(input(1), adapter, vec![view])
        }
    };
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
    // A generator can outlive the scope that created it.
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

fn callback(f: &mut Function, plan: &Plan) {
    // Only direct calls may omit arguments. Their wrappers run before
    // entry. Selected direct calls already have a separate declaration.
    let mut rewrite = Rewrite {
        locals: &plan.locals,
        plan,
        scan: None,
        level: 0,
        selected: false,
        owned_policy: None,
        workspace: false,
        inside_scratch: false,
        parent: None,
    };
    rewrite.defaults(f);
    rewrite.level = 1;
    rewrite.selected = true;
    rewrite.block(&mut f.body);
    if let Some(target) = plan::byte_factory(&f.name) {
        byte_factory(f, target, 0);
    }
    f.body.insert(
        0,
        Stmt {
            at: f.at.clone(),
            kind: S::Assign {
                name: binding(1),
                mutable: false,
                annotation: None,
                value: expr(&f.at, E::GenericCall("$scoped.read".into(), vec![], vec![])),
            },
        },
    );
}

fn function(f: &mut Function, plan: &Plan, selected: bool, index: usize) {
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
        self.defaults(f);
        self.block(&mut f.body);
    }

    fn defaults(&mut self, f: &mut Function) {
        // The ordinary call wrapper evaluates omitted defaults in the
        // callee's error context. Its supplied arguments include the
        // hidden policy, so a default can inherit just like the body.
        for value in f.defaults.iter_mut().flatten() {
            self.expression(value);
        }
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
            f.push_str("$selected");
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
                        if let E::Call(_, args) = &mut manager.kind {
                            if name.is_some() {
                                routes.error =
                                    Some(at.error("allocator selection has no as binding"));
                            } else if selection && args.len() != 1 {
                                routes.error = Some(at.error("use expects one allocator"));
                            } else if override_root && !args.is_empty() {
                                routes.error = Some(at.error("system expects no arguments"));
                            }
                            for arg in args {
                                self.expression(arg);
                            }
                        } else {
                            self.expression(manager);
                        }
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
                            manager.kind = E::Call("$scoped.selection".into(), vec![]);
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
                    manager.kind = E::Call("$scoped.selection".into(), vec![]);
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
                            name: local.clone(),
                            mutable: false,
                            annotation: None,
                            value: selected,
                        },
                    });
                    self.block(body);
                    if !self.plan.addresses.is_empty() {
                        let manager =
                            expr(at, E::Call(DISPATCH.into(), vec![expr(at, E::Name(local))]));
                        let inner = std::mem::take(body);
                        body.push(Stmt {
                            at: at.clone(),
                            kind: S::With {
                                manager,
                                name: None,
                                body: inner,
                            },
                        });
                    }
                    if is_scratch {
                        self.parent = previous;
                    }
                    body.splice(..0, owners);
                    self.level -= 1;
                    self.selected = outer;
                }
                S::Assign { value, .. } => self.expression(value),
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
        let name = callback_name(&f.at);
        if let Some((enclosing, addresses)) = &mut self.scan {
            let mut body = routes(f, addresses, self.locals);
            enclosing.anonymous.append(&mut body.anonymous);
            if body.error.is_some() {
                enclosing.error = body.error.take();
            }
            enclosing.anonymous.push((name, body));
        } else if self.plan.addresses.contains(&name) {
            callback(f, self.plan);
        } else {
            function(f, self.plan, false, 0);
        }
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
                    for arg in args {
                        self.expression(arg);
                    }
                    return;
                }
                _ => {}
            }
        }
        if let Some((routes, addresses)) = &mut self.scan {
            if let E::Call(f, args) = &e.kind {
                if special(f, "current") && !args.is_empty() {
                    routes.error = Some(at.error("current expects no arguments"));
                } else if special(f, "use") || special(f, "system") {
                    routes.error = Some(at.error(
                        "select an allocator with `with use(&provider):` or `with system():`",
                    ));
                }
            }
            if self.level == 0 {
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
                                    | "__bytes_to_text"
                                    | "__sqlite_message"
                                    | "__sqlite_open"
                                    | "__sqlite_begin"
                                    | "__sqlite_prepare"
                                    | "__regex_text_slice"
                            )
                    }
                    E::Constructor(ty, _) => {
                        matches!(ty.name.as_deref(), Some("list" | "clist" | "dict" | "set"))
                    }
                    E::Method(_, name, ..) => {
                        text_methods::factory_result(name).is_some()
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
                        "spare" => "spike_spare",
                        "bump" => "spike_bump",
                        _ => "spike_trace",
                    }
                    .into();
                } else if special(f, "promote") {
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

    pub(in crate::frontend) fn scoped_view_copy(&self, view: &Expr, at: &Token) -> Option<Expr> {
        Some(expr(
            at,
            method(self.scoped_policy(at)?, "slice", vec![view.clone()]),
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
}
