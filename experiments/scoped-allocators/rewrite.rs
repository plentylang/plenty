//! Insert a borrowed policy argument only on paths to selected factories.
//! Selection uses a real context manager, so all of Plenty's normal exit
//! paths and cleanup ordering apply. The private names cannot be written.
use super::*;
use Expression as E;
use Statement as S;

const PREFIX: &str = "$scoped.";

fn binding(level: usize) -> String {
    format!("{PREFIX}{level:04}")
}

fn selected_name(name: &str) -> String {
    format!("{name}$selected")
}

pub(super) fn program(program: &mut modules::Resolved, plan: &checker::Plan) {
    let mut additional = Vec::new();
    for f in &mut program.functions {
        if f.at
            .source()
            .is_some_and(|s| program.standard_sources.contains(&s))
            || support_function(&f.name)
        {
            continue;
        }
        let selected = plan.selected.contains(&f.name);
        if selected && plan.ordinary.contains(&f.name) {
            let mut clone = f.clone();
            clone.name = selected_name(&f.name);
            function(&mut clone, plan, true);
            additional.push(clone);
            function(f, plan, false);
        } else {
            function(f, plan, selected);
        }
    }
    program.functions.extend(additional);
}

fn function(f: &mut Function, plan: &checker::Plan, selected: bool) {
    let level = usize::from(selected);
    if selected {
        let at = &f.at;
        let ty = TypeRef {
            at: at.clone(),
            name: Some("std.alloc.Allocator".into()),
            args: vec![],
            concrete: None,
            metadata: None,
        };
        let reference = TypeRef {
            name: Some("&".into()),
            args: vec![ty.clone()],
            ..ty
        };
        f.inputs.insert(0, (binding(level), reference));
        f.input_at.insert(0, at.clone());
        f.defaults.insert(0, None);
    }
    Rewrite {
        plan,
        level,
        selected,
    }
    .block(&mut f.body);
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
fn method(base: Expr, name: &str, args: Vec<Expr>) -> E {
    let pos = Pos::of(&base.at);
    E::Method(Box::new(base), name.into(), args, pos)
}

struct Rewrite<'a> {
    plan: &'a checker::Plan,
    level: usize,
    selected: bool,
}

impl Rewrite<'_> {
    fn policy(&self, at: &Token) -> Expr {
        if self.selected {
            expr(at, E::Name(binding(self.level)))
        } else {
            lend(system(at))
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
                    let scoped_owner = matches!(&manager.kind, E::Try(inner) if matches!(&inner.kind, E::Call(f, _) if arena_arity(f).is_some()));
                    let selected = if scoped_owner && let Some(owner) = name.take() {
                        // The initializer sees the enclosing policy. Its
                        // binding precedes both selection and all dependants.
                        let mut value = manager.clone();
                        self.expression(&mut value);
                        owners.push(Stmt {
                            at: at.clone(),
                            kind: S::Assign {
                                name: owner.clone(),
                                mutable: false,
                                annotation: None,
                                value,
                            },
                        });
                        lend(expr(at, E::Name(owner)))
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
                        arg.clone()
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
                    body.splice(..0, owners);
                    self.level -= 1;
                    self.selected = outer;
                }
                S::Expr(e) | S::Return(Some(e)) | S::Assign { value: e, .. } => self.expression(e),
                S::SetIndex { target, value } => {
                    self.expression(target);
                    self.expression(value);
                }
                S::If {
                    condition, yes, no, ..
                } => {
                    self.expression(condition);
                    self.block(yes);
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

    fn expression(&mut self, e: &mut Expr) {
        let at = &e.at;
        match &mut e.kind {
            E::Call(f, args) | E::GenericCall(f, _, args) => {
                for arg in &mut *args {
                    self.expression(arg);
                }
                if let Some(arity) = arena_arity(f) {
                    if args.len() == arity && !special(f, "spare") {
                        args.insert(0, lend(system(at)));
                    }
                    *f = match f.rsplit('.').next().unwrap() {
                        "budget" => "std.alloc.budget",
                        "spare" => "spike_spare",
                        "pool" => "std.alloc.pool",
                        "bump" => "spike_bump",
                        _ => "spike_trace",
                    }
                    .into();
                } else if special(f, "current") {
                    e.kind = if !self.selected {
                        system(at).kind
                    } else {
                        method(self.policy(at), "share", vec![])
                    };
                } else if special(f, "detached_copy") {
                    *f = "spike_detach".into();
                    args.insert(0, self.policy(at));
                } else if self.plan.selected.contains(f) {
                    if self.plan.ordinary.contains(f) {
                        if self.selected {
                            *f = selected_name(f);
                            args.insert(0, self.policy(at));
                        }
                    } else {
                        args.insert(0, self.policy(at));
                    }
                } else if self.selected {
                    if let Some(target) = selected_function(f) {
                        *f = target.into();
                        args.insert(0, self.policy(at));
                    } else if f == "std.bytes.with_capacity" {
                        e.kind =
                            method(self.policy(at), "bytes_with_capacity", std::mem::take(args));
                    } else if f == "copy" && args.len() == 1 {
                        e.kind = method(self.policy(at), "copy", vec![lend(args.remove(0))]);
                    } else if f == "Box" {
                        e.kind = method(self.policy(at), "box", std::mem::take(args));
                    }
                }
            }
            E::Method(base, name, args, site) => {
                self.expression(base);
                for arg in &mut *args {
                    self.expression(arg);
                }
                if self.selected
                    && let Some(target) = selected_method(name, args.len())
                    && (name != "get"
                        || self
                            .plan
                            .store_reads
                            .get(&(at.file, site.line, site.column))
                            == Some(&true))
                {
                    let pos = if name == "get" { args.len() } else { 0 };
                    args.insert(pos, self.policy(at));
                    *name = target.into();
                }
            }
            E::GenericMethod(base, _, _, args, _) => {
                self.expression(base);
                for arg in args {
                    self.expression(arg);
                }
            }
            E::Group(v) | E::Try(v) | E::Unary(_, v) | E::Member(v, ..) => self.expression(v),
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
            E::Tuple(items) => {
                for item in items {
                    self.expression(item);
                }
            }
            E::Slice(base, bounds) => {
                self.expression(base);
                for bound in bounds.iter_mut() {
                    self.expression(bound);
                }
            }
            E::Format(format) => {
                for item in format.operands_mut() {
                    self.expression(item);
                }
            }
            E::Block(body) => self.block(body),
            E::Match(value, cases) => self.cases(value, cases),
            _ => {}
        }
    }
}

impl Lower<'_> {
    pub(in crate::frontend) fn scoped_policy(&self, at: &Token) -> Option<Expr> {
        self.names
            .keys()
            .filter(|n| n.starts_with(PREFIX))
            .max()
            .filter(|n| !n.ends_with(".system"))
            .map(|name| expr(at, E::Name(name.clone())))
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

    pub(in crate::frontend) fn scoped_display(
        &mut self,
        ty: &Ty,
        capacity: i64,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<bool> {
        let Some(policy) = self.scoped_policy(at) else {
            return Ok(false);
        };
        let (factory, types) = match ty {
            Ty::List(t) => ("list_with_capacity", vec![generics::type_ref(t, at)]),
            Ty::Set(t) => ("set_with_capacity", vec![generics::type_ref(t, at)]),
            Ty::Dict(k, v) => (
                "dict_with_capacity",
                vec![generics::type_ref(k, at), generics::type_ref(v, at)],
            ),
            _ => return Err(at.error("unsupported scoped collection")),
        };
        let size = expr(at, E::Number(capacity.to_string()));
        self.generic_method(&policy, factory, &types, &[size], ops)?;
        Ok(true)
    }

    pub(in crate::frontend) fn scoped_slice(
        &mut self,
        policy: Expr,
        base: &Expr,
        bounds: &SliceBounds,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let at = &base.at;
        let hinted = self.expression_type_hint(base);
        let mut ty = hinted.as_ref();
        while let Some(Ty::Ref(t, _)) = ty {
            ty = Some(t);
        }
        let factory = if self.slice_view_type(base, false) == Some(text_view()) {
            "slice_text"
        } else if matches!(ty, Some(Ty::Class(c)) if c.name.as_ref() == BYTES_CLASS) {
            "slice_bytes"
        } else {
            "slice"
        };
        let input = if self.is_view(base) || self.is_text_view(base) {
            base.clone()
        } else {
            lend(base.clone())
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
