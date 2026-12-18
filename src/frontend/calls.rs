//! Static call binding. Wrappers preserve written evaluation order and give
//! omitted defaults the callee's error and ownership boundary.
use super::*;

/// Function/method call syntax enables argument coercion. An operator uses
/// method lookup and specialization, but keeps nominal operand checks.
#[derive(Clone, Copy)]
pub(super) enum CallSite {
    Function,
    Method,
    Operator,
}

impl CallSite {
    pub(super) fn method(self) -> bool {
        !matches!(self, Self::Function)
    }

    pub(super) fn coerces(self) -> bool {
        !matches!(self, Self::Operator)
    }
}

pub(super) struct BoundArguments<'a> {
    pub(super) bindings: Vec<(usize, &'a Expr)>,
    supplied: Vec<bool>,
}

// Report the source signature. A selected call has one extra policy
// argument in both the declaration and the lowered argument list.
pub(super) fn arity_error<T>(
    name: &str,
    inputs: &[(String, T)],
    args: &[Expr],
    at: &Token,
    at_most: bool,
) -> Box<dyn Error> {
    let (expected, supplied) = (inputs.len(), args.len());
    #[cfg(feature = "scoped-alloc-spike")]
    let (name, expected, supplied) = {
        let hidden = usize::from(
            inputs
                .iter()
                .take(2)
                .any(|(n, _)| n.starts_with("$scoped.")),
        );
        (
            scoped_alloc::source_name(name),
            expected - hidden,
            supplied.saturating_sub(hidden),
        )
    };
    let limit = if at_most { "at most " } else { "" };
    at.error(format!(
        "`{name}` expects {limit}{expected} arguments, got {supplied}"
    ))
}

/// Bind supplied expressions in source order without evaluating them or
/// creating a wrapper. Overload probes use the same rules as ordinary calls.
pub(super) fn bind_arguments<'a>(
    name: &str,
    inputs: &[(String, TypeRef)],
    optional: impl Fn(usize) -> bool,
    args: &'a [Expr],
    at: &Token,
    method: bool,
) -> Result<BoundArguments<'a>> {
    #[cfg(feature = "scoped-alloc-spike")]
    let name = scoped_alloc::source_name(name);
    let mut supplied = vec![false; inputs.len()];
    let mut bindings = Vec::with_capacity(args.len());
    let mut saw_named = false;
    for (position, argument) in args.iter().enumerate() {
        let (index, value) = if let Expression::NamedArgument(label, value) = &argument.kind {
            saw_named = true;
            let index = inputs
                .iter()
                .position(|(parameter, _)| parameter == label)
                .filter(|index| !method || *index != 0)
                .ok_or_else(|| {
                    argument
                        .at
                        .error(format!("unknown named argument `{label}` for `{name}`"))
                })?;
            (index, &**value)
        } else {
            if saw_named {
                return Err(argument
                    .at
                    .error("positional arguments must precede named arguments"));
            }
            if position >= inputs.len() {
                return Err(arity_error(name, inputs, args, at, true));
            }
            (position, argument)
        };
        if std::mem::replace(&mut supplied[index], true) {
            return Err(argument.at.error(format!(
                "duplicate argument: parameter `{}` is supplied more than once",
                inputs[index].0
            )));
        }
        bindings.push((index, value));
    }
    for (index, (parameter, _)) in inputs.iter().enumerate() {
        if !supplied[index] && !optional(index) {
            return Err(at.error(format!("missing argument `{parameter}` for `{name}`")));
        }
    }
    Ok(BoundArguments { bindings, supplied })
}

impl Lower<'_> {
    /// A named affine wrapper must stay in its caller's storage: moving the
    /// whole wrapper first would lose both field-move and destructor checks.
    pub(super) fn project_newtype_place(&self, arg: &Expr, expected: &Ty) -> Option<Expr> {
        let (place, target) = match expected {
            Ty::Ref(_, true) => return None,
            Ty::Ref(inner, false) => match &ungroup(arg).kind {
                Expression::Unary(op, base) if op == "&" => (base.as_ref(), inner.as_ref()),
                _ => (arg, inner.as_ref()),
            },
            ty => (arg, ty),
        };
        let owner = self.place_type(place)?;
        let class = self.aliases.coerced_field(&owner, target)?;
        Some(Expr {
            at: arg.at.clone(),
            kind: Expression::Member(
                Box::new(place.clone()),
                class.get().fields[0].0.clone(),
                MemberSite::NewtypeArgument,
            ),
        })
    }

    /// The argument has already been evaluated. The ordinary shared-argument
    /// path holds temporary owners until the full expression ends and reborrows
    /// reference results from their original loan.
    pub(super) fn project_borrowed_argument(
        &mut self,
        ty: Ty,
        target: &Ty,
        loan: usize,
        ops: &mut Vec<Op>,
    ) -> Ty {
        if let Ty::Ref(owner, false) = &ty
            && let Some(class) = self.aliases.coerced_field(owner, target)
        {
            self.project_loan(loan, 0, ops);
            ops.push(Op::Class(crate::record::ClassOp::FieldRef(class, 0, false)));
            return Ty::Ref(Arc::new(target.clone()), false);
        }
        ty
    }

    pub(super) fn project_value_argument(
        &mut self,
        ty: Ty,
        target: &Ty,
        arg: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        if let Ty::Ref(owner, mutable) = &ty
            && let Some(class) = self.aliases.coerced_field(owner, target)
        {
            if target.affine() {
                return Err(arg
                    .at
                    .error("cannot move an affine field from a borrowed newtype"));
            }
            let loan = self.reference_origin(arg, ops)?;
            ops.push(Op::Access(self.loans[loan].root, false, Some(loan)));
            ops.push(Op::Class(crate::record::ClassOp::FieldRef(
                class, 0, *mutable,
            )));
            ops.push(Op::ReadRef(target.clone()));
            ops.push(Op::UseLoan(loan));
            return Ok(target.clone());
        }
        if let Some(class) = self.aliases.coerced_field(&ty, target) {
            if target.affine() {
                return Err(arg.at.error("cannot move an affine field from a temporary newtype; bind the wrapper before passing it"));
            }
            ops.push(Op::Class(crate::record::ClassOp::Field(class, 0)));
            return Ok(target.clone());
        }
        Ok(ty)
    }

    /// Builtins that observe an operand must keep the owner's existing loans
    /// through the operation, including when a temporary supplies an affine field.
    pub(super) fn observed_argument(
        &mut self,
        arg: &Expr,
        expected: Ty,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, Vec<usize>)> {
        if !self.aliases.data.has_coercions {
            return self.observe_expected(arg, Some(expected), ops);
        }
        if let Some(place) = self.project_newtype_place(arg, &expected) {
            return self.observe_expected(&place, Some(expected), ops);
        }
        let (actual, loans) = self.observe_expected(arg, Some(expected.clone()), ops)?;
        if let Some(class) = self.aliases.coerced_field(&actual, &expected) {
            ops.push(Op::Class(crate::record::ClassOp::Field(class, 0)));
            return Ok((expected, loans));
        }
        Ok((actual, loans))
    }

    /// An owning builtin operand uses the field's ordinary move/copy rules.
    pub(super) fn owned_argument(
        &mut self,
        arg: &Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if !self.aliases.data.has_coercions {
            return self.expr_expected(arg, expected, ops);
        }
        let Some(target) = expected else {
            return self.expr_expected(arg, None, ops);
        };
        if let Some(place) = self.project_newtype_place(arg, &target) {
            return self.expr_expected(&place, Some(target), ops);
        }
        self.expr_expected(arg, Some(target.clone()), ops)?
            .map(|actual| self.project_value_argument(actual, &target, arg, ops))
            .transpose()
    }

    pub(super) fn validate_defaults(&mut self, function: &Function) -> Result<()> {
        if !function.defaults.iter().any(Option::is_some) {
            return Ok(());
        }
        let signature = self.sigs[&function.name].clone();
        for (index, default) in function.defaults.iter().enumerate() {
            let Some(default) = default else { continue };
            if let Some(check) = function.inputs[index].1.static_check() {
                self.check_static(default, &function.name, &function.inputs[index].0, check)?;
            }
            let ty = &signature.inputs[index].1;
            let ty = if let Ty::Ref(inner, _) = ty {
                inner
            } else {
                ty
            };
            let at = &default.at;
            let mut body = vec![Stmt {
                at: default.at.clone(),
                kind: Statement::Assign {
                    name: format!("$default{index}"),
                    mutable: false,
                    annotation: Some(generics::type_ref(ty, &default.at)),
                    value: default.clone(),
                },
            }];
            body.push(Stmt {
                at: at.clone(),
                kind: Statement::Return(signature.outputs.first().map(|_| Expr {
                    at: at.clone(),
                    kind: Expression::Name("$result".into()),
                })),
            });
            // A separate unreachable check keeps the callee's result contract
            // without spending one local slot per parameter and per default.
            let validator = Function {
                once: false,
                captures: vec![],
                foreign: None,
                export: None,
                export_thread_safe: false,
                export_exact: false,
                name: format!("__plenty_default_check_{}_{index}", function.name),
                type_params: vec![],
                at: function.at.clone(),
                inputs: signature
                    .outputs
                    .first()
                    .map(|ty| vec![("$result".into(), generics::type_ref(ty, at))])
                    .unwrap_or_default(),
                defaults: vec![],
                input_at: Vec::new(),
                output: generics::type_ref(signature.outputs.first().unwrap_or(&Ty::Unit), at),
                doc: String::new(),
                doc_at: None,
                body,
            };
            // The experiment's omitted-argument wrapper receives the
            // selected policy. Its standalone type check needs that same
            // binding even when every reachable call supplies a value.
            #[cfg(feature = "scoped-alloc-spike")]
            let validator = if let Some(policy) = function
                .inputs
                .iter()
                .find(|(name, _)| name.starts_with("$scoped."))
            {
                let mut validator = validator;
                validator.inputs.push(policy.clone());
                validator
            } else {
                validator
            };
            register_signature(&validator, self.aliases, self.sigs)?;
            self.generics
                .inherit_requirement(self.sigs, &function.name, &validator.name);
            self.generics.declare(validator, self.sigs);
        }
        Ok(())
    }

    pub(super) fn prepare_named_call(
        &mut self,
        name: &str,
        args: &[Expr],
        at: &Token,
        method: bool,
    ) -> Result<Option<(String, Vec<Expr>)>> {
        self.check_call_ceilings(name, args)?;
        // A sum binds its arguments directly against its source's iteration plan.
        if name == pipelines::MATH_SUM {
            return Ok(None);
        }
        if name == "__plenty_class_std.alloc.Allocator.split_text" {
            // An omitted view is not an empty view. Bind the one-source form
            // to its own typed body; normal call lowering checks both loans.
            if method
                && let [_, source] = args
                && !matches!(&source.kind,
                Expression::NamedArgument(label, _) if label != "source")
            {
                return Ok(Some((
                    "__plenty_class_std.alloc.Allocator._split_text_whitespace".into(),
                    args.to_vec(),
                )));
            }
            for (position, arg) in args.iter().enumerate() {
                let separator = match &arg.kind {
                    Expression::NamedArgument(label, value) if label == "separator" => {
                        Some(&**value)
                    }
                    Expression::NamedArgument(..) => None,
                    _ if position == 2 => Some(arg),
                    _ => None,
                };
                if let Some(value) = separator
                    && matches!(&ungroup(value).kind, Expression::Text(t) if t.is_empty())
                {
                    return Err(value.at.error("split requires a nonempty separator"));
                }
            }
        }
        let named = args
            .iter()
            .any(|arg| matches!(arg.kind, Expression::NamedArgument(..)));
        let defaults = self
            .generics
            .defaults
            .get(name)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if !named && defaults.is_empty() {
            return Ok(None);
        }
        let template = self.generics.templates.get(name);
        let (inputs, output, type_params) = if let Some(template) = template {
            (
                template.inputs.clone(),
                template.output.clone(),
                template.type_params.clone(),
            )
        } else if let Some(sig) = self.sigs.get(name) {
            // Frontend signatures carry at most one output; only textual IR
            // signatures can have several, and those never reach `self.sigs`.
            debug_assert!(sig.outputs.len() <= 1);
            (
                sig.inputs
                    .iter()
                    .map(|(n, ty)| (n.clone(), generics::type_ref(ty, at)))
                    .collect(),
                generics::type_ref(sig.outputs.first().unwrap_or(&Ty::Unit), at),
                Vec::new(),
            )
        } else {
            return Ok(None);
        };
        if !named && args.len() == inputs.len() {
            return Ok(None);
        }
        if method
            && args.len() < inputs.len()
            && self
                .generics
                .protocol_instances
                .contains(&self.function_name)
        {
            return Err(at.error("method defaults cannot be omitted in a protocol-constrained function; pass all arguments required by the protocol"));
        }
        let bound = bind_arguments(
            name,
            &inputs,
            |i| defaults.get(i).is_some_and(Option::is_some),
            args,
            at,
            method,
        )?;
        let mut positions = Vec::with_capacity(args.len());
        let mut values = Vec::with_capacity(args.len());
        for (arg, (index, value)) in args.iter().zip(bound.bindings) {
            if let Expression::NamedArgument(label, _) = &arg.kind {
                super::ide::named_argument(&arg.at, label, name, index);
            }
            positions.push(index);
            values.push(value.clone());
        }
        if positions.iter().copied().eq(0..inputs.len()) {
            return Ok(Some((name.to_owned(), values)));
        }
        let key = generics::WrapperSource {
            callee: name.to_owned(),
            positions,
        };
        if let Some(wrapper) = self.generics.call_wrappers.get(&key) {
            return Ok(Some((wrapper.clone(), values)));
        }
        let symbol = format!(
            "__plenty_call_wrapper_{}",
            self.generics.call_wrappers.len()
        );
        let mut body = Vec::new();
        let mut forwarded = Vec::with_capacity(inputs.len());
        for (index, (parameter, pattern)) in inputs.iter().enumerate() {
            let value = Expr {
                at: at.clone(),
                kind: Expression::Name(parameter.clone()),
            };
            if bound.supplied[index] {
                forwarded.push(value);
                continue;
            }
            let default = defaults[index].as_ref().unwrap();
            let resolved = pattern
                .resolve(self.aliases)
                .ok()
                .flatten()
                .map(|ty| generics::type_ref(&ty, &default.at));
            let ty = resolved.as_ref().unwrap_or(pattern);
            let borrowed = matches!(ty.name.as_deref(), Some("&" | "&mut"));
            let mutable = ty.name.as_deref() == Some("&mut");
            if borrowed && matches!(output.name.as_deref(), Some("&" | "&mut")) {
                return Err(
                    at.error("a returned reference cannot borrow an omitted default temporary")
                );
            }
            body.push(Stmt {
                at: default.at.clone(),
                kind: Statement::Assign {
                    name: parameter.clone(),
                    mutable,
                    annotation: Some(if borrowed {
                        ty.args[0].clone()
                    } else {
                        ty.clone()
                    }),
                    value: default.clone(),
                },
            });
            forwarded.push(if borrowed {
                Expr {
                    at: default.at.clone(),
                    kind: Expression::Unary(
                        if mutable { "&mut" } else { "&" }.into(),
                        Box::new(value),
                    ),
                }
            } else {
                value
            });
        }
        let call = if type_params.is_empty() {
            Expression::Call(name.to_owned(), forwarded)
        } else {
            Expression::GenericCall(
                name.to_owned(),
                type_params
                    .iter()
                    .map(|(parameter, _)| TypeRef {
                        at: at.clone(),
                        concrete: None,
                        metadata: None,
                        name: Some(parameter.clone()),
                        args: vec![],
                    })
                    .collect(),
                forwarded,
            )
        };
        let arithmetic = self.arithmetic_method(name);
        let call = Expr {
            at: at.clone(),
            kind: call,
        };
        let value = if arithmetic {
            // Keep the overflow as a Result across the adapter. Its caller
            // decides whether to trap or exit its own checked block.
            Expr {
                at: at.clone(),
                kind: Expression::Checked(
                    Suite::Checked,
                    vec![Stmt {
                        at: at.clone(),
                        kind: Statement::Expr(call),
                    }],
                ),
            }
        } else {
            call
        };
        body.push(Stmt {
            at: at.clone(),
            kind: Statement::Return(Some(value)),
        });
        let wrapper = Function {
            once: false,
            captures: vec![],
            foreign: None,
            export: None,
            export_thread_safe: false,
            export_exact: false,
            name: symbol.clone(),
            type_params,
            at: at.clone(),
            inputs: key
                .positions
                .iter()
                .map(|&index| inputs[index].clone())
                .collect(),
            defaults: vec![],
            input_at: Vec::new(),
            output,
            doc: String::new(),
            doc_at: None,
            body,
        };
        if wrapper.type_params.is_empty() {
            let wrapper_symbol = self.sigs.intern(&symbol);
            if arithmetic {
                self.sigs.arithmetic_wrappers.insert(wrapper_symbol);
            }
            register_with_body(
                wrapper_symbol,
                &wrapper,
                &wrapper.body,
                None,
                self.aliases,
                self.sigs,
                SignatureContext {
                    parameter_order: Some(&key.positions),
                    ..Default::default()
                },
            )?;
            if let Some(fields) = self.sigs.returned_fields(name).cloned() {
                let wrapper = self.sigs.intern(&symbol);
                self.sigs.set_returned_fields(wrapper, fields);
            }
            if self.sigs[&symbol]
                .inputs
                .iter()
                .any(|(_, t)| t.unresolved_generator())
            {
                // A wrapper that forwards a lent pipeline or a generator is
                // specialized per call like its callee, so its declaration
                // is never lowered on its own (issue #916).
                self.generics.record(&Arc::new(wrapper), self.sigs);
            } else {
                self.generics.declare(wrapper, self.sigs);
            }
        } else {
            self.generics.retention.keep(&wrapper.body);
            self.generics
                .templates
                .insert(symbol.clone(), Arc::new(wrapper));
        }
        self.generics
            .inherit_requirement(self.sigs, &self.function_name, &symbol);
        let key = Arc::new(key);
        self.generics
            .wrapper_sources
            .insert(symbol.clone(), Arc::clone(&key));
        self.generics.call_wrappers.insert(key, symbol.clone());
        Ok(Some((symbol, values)))
    }
}
