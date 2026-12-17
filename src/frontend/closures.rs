//! Explicit capture construction and statically dispatched environment borrows.
use super::*;
use crate::closure::ClosureType;
use crate::op::CallableSig;

fn owned_capture(ty: &Ty, once: bool) -> bool {
    !ty.contains_reference() && (once || !ty.contains_generator_frame())
}

pub(super) fn scalar_capture(ty: &Ty) -> bool {
    ty.is_numeric() || *ty == Ty::Bool
}

/// These bodies only read plain scalars, so their immutable captures can
/// become ordinary value parameters. Keep capture references for everything
/// else, including calls that might observe a capture's address.
pub(super) fn scalar_capture_reads(function: &Function, payload: &Ty, output: &Ty) -> bool {
    let [
        Stmt {
            kind: Statement::Expr(body),
            ..
        },
    ] = function.body.as_slice()
    else {
        return false;
    };
    if !scalar_capture(payload) {
        return false;
    }
    let name = |name: &str| {
        function.captures.iter().any(|capture| capture.name == name)
            || function.inputs.iter().any(|(input, _)| input == name)
    };
    let scalar_body = match output {
        Ty::Enum(sum) if sum.is_option() || sum.is_result() => {
            let tag = usize::from(sum.is_option());
            let variant = if sum.is_option() { "Some" } else { "Ok" };
            let Expression::Call(callee, args) = &ungroup(body).kind else {
                return false;
            };
            let [value] = args.as_slice() else {
                return false;
            };
            if callee != variant
                || name(callee)
                || !scalar_capture(&sum.get().variants[tag].fields[0])
            {
                return false;
            }
            value
        }
        ty if scalar_capture(ty) => body,
        _ => return false,
    };
    scalar_reads(scalar_body, &name)
}

fn scalar_reads(expr: &Expr, name: &impl Fn(&str) -> bool) -> bool {
    match &ungroup(expr).kind {
        Expression::Number(_) | Expression::Bool(_) => true,
        Expression::Name(value) => name(value),
        Expression::Unary(operator, value) => {
            matches!(operator.as_str(), "+" | "-" | "~" | "not") && scalar_reads(value, name)
        }
        Expression::Binary(operator, lhs, rhs) => {
            matches!(
                operator.as_str(),
                "+" | "-"
                    | "*"
                    | "/"
                    | "//"
                    | "%"
                    | "&"
                    | "|"
                    | "^"
                    | "<<"
                    | ">>"
                    | "=="
                    | "!="
                    | "<"
                    | ">"
                    | "<="
                    | ">="
            ) && scalar_reads(lhs, name)
                && scalar_reads(rhs, name)
        }
        _ => false,
    }
}

impl Lower<'_> {
    pub(super) fn closure_value(
        &mut self,
        function: &Function,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let (closure, loans) = self.closure_parts(function, at, ops)?;
        self.closure_loans
            .insert(closure.name.clone(), loans.clone());
        ops.push(Op::ClosureNew(closure.clone()));
        Self::end_reads(loans, ops);
        Ok(Ty::Closure(closure))
    }

    /// Evaluate the captures and declare the original closure body. A sum
    /// adapter with an immediately invoked scalar mapper can keep its
    /// captures in separate locals instead of building an owner environment.
    pub(super) fn closure_parts(
        &mut self,
        function: &Function,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<(Arc<ClosureType>, Vec<usize>)> {
        let mut function = function.clone();
        function.name = format!(
            "__plenty_closure_{}_{}_{}",
            self.function_name, at.line, at.column
        );
        let mut captures = Vec::new();
        let mut hidden = Vec::new();
        let mut loans = Vec::new();
        for capture in &function.captures {
            let source = Expr {
                at: at.clone(),
                kind: Expression::Name(capture.name.clone()),
            };
            #[cfg(feature = "scoped-alloc-spike")]
            let source = self.scoped_capture(&capture.name, at).unwrap_or(source);
            if self
                .place_type(&source)
                .as_ref()
                .is_some_and(Ty::dictionary_view)
            {
                return Err(at.error("dictionary key views cannot be captured; materialise keys_snapshot() or to_set()"));
            }
            if self.place_type(&source).is_some_and(|ty| {
                ty.carried_reference().is_some() && !(capture.borrowed && ty.is_view_class())
            }) {
                return Err(at.error(format!(
                    "`{}` holds a borrow and cannot be captured; match it first and pass the reference",
                    capture.name
                )));
            }
            // In a generator body the capture loans are ordinary local loans:
            // the ownership check's yield rule rejects one live across
            // `yield` (issue #927).
            let ty = if capture.borrowed {
                let (ty, loan) = self.borrow(&source, capture.mutable, ops)?;
                loans.push(loan);
                ty
            } else {
                self.value(&source, ops)?
            };
            if !capture.borrowed && !owned_capture(&ty, function.once) {
                return Err(at.error("this type cannot be captured yet"));
            }
            if ty.layout_depth() >= 64 {
                return Err(
                    at.error("closure capture nesting exceeds the implementation limit of 64")
                );
            }
            let parameter = if function.once || capture.borrowed {
                ty.clone()
            } else {
                Ty::Ref(Arc::new(ty.clone()), capture.mutable)
            };
            hidden.push((
                capture.name.clone(),
                TypeRef {
                    at: at.clone(),
                    concrete: Some(Box::new(parameter)),
                    metadata: None,
                    name: None,
                    args: vec![],
                },
            ));
            captures.push((capture.name.clone(), ty));
        }
        let signature = CallableSig {
            inputs: function
                .inputs
                .iter()
                .map(|(_, t)| Ok(t.resolve(self.aliases)?.unwrap_or(Ty::Unit)))
                .collect::<Result<_>>()?,
            output: function.output.resolve(self.aliases)?,
        };
        callables::validate(&signature, at)?;
        if signature.output.as_ref().is_some_and(Ty::carries_loan)
            || generators::yields(&function.body)
        {
            return Err(
                at.error("capturing or one-shot closures cannot return references or yield yet")
            );
        }
        let closure = ClosureType::new(
            function.name.clone(),
            Some(at.location().into()),
            signature,
            captures,
            function.captures.iter().map(|c| c.mutable).collect(),
            function.once,
        )
        .map_err(|message| at.error(message))?;
        hidden.append(&mut function.inputs);
        function.inputs = hidden;
        if !self.sigs.contains_key(&function.name) {
            register_signature(&function, self.aliases, self.sigs)?;
            self.generics
                .inherit_requirement(self.sigs, &self.function_name, &function.name);
            self.generics.declare(function.clone(), self.sigs);
        }
        Ok((Arc::new(closure), loans))
    }

    pub(super) fn call_closure(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        closure: Arc<ClosureType>,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if closure.once {
            if self
                .names
                .get(match &ungroup(callee).kind {
                    Expression::Name(name) => name.as_str(),
                    _ => "",
                })
                .is_some_and(|local| matches!(local.ty, Ty::Ref(..)))
            {
                return Err(callee
                    .at
                    .error("a one-shot closure must be owned to call it"));
            }
            self.value(callee, ops)?;
            return self.consume_closure(args, closure, &callee.at, ops);
        }
        if args.len() != closure.signature.inputs.len() {
            return Err(callee.at.error(format!(
                "closure expects {} arguments, got {}",
                closure.signature.inputs.len(),
                args.len()
            )));
        }
        if closure.mutable
            && let Expression::Name(name) = &ungroup(callee).kind
            && self
                .names
                .get(name)
                .is_some_and(|local| matches!(local.ty, Ty::Ref(_, false)))
        {
            let captures: Vec<_> = closure
                .captures
                .iter()
                .zip(&closure.writable)
                .filter(|(_, writable)| **writable)
                .map(|((name, _), _)| format!("`{name}`"))
                .collect();
            return Err(callee.at.error(format!(
                "cannot call this mutable closure through a shared reference: it writes its capture {}; take the callback as `&mut F` and pass it with `&mut`",
                captures.join(", ")
            )));
        }
        let (_, loan) = self.borrow(callee, closure.mutable, ops)?;
        self.closure_arguments(args, closure, loan, &callee.at, ops)
    }

    pub(super) fn call_temporary_closure(
        &mut self,
        at: &Token,
        args: &[Expr],
        closure: Arc<ClosureType>,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if closure.once {
            return self.consume_closure(args, closure, at, ops);
        }
        if args.len() != closure.signature.inputs.len() {
            return Err(at.error(format!(
                "closure expects {} arguments, got {}",
                closure.signature.inputs.len(),
                args.len()
            )));
        }
        let slot = self.slot(Ty::Closure(closure.clone()), at)?;
        ops.push(Op::StoreLocal(slot));
        self.expression_temps.push(slot);
        let loan = self.new_loan(slot, closure.mutable, None, ops);
        ops.push(Op::BorrowLocal(slot, closure.mutable));
        self.closure_arguments(args, closure, loan, at, ops)
    }

    fn consume_closure(
        &mut self,
        args: &[Expr],
        closure: Arc<ClosureType>,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if args.len() != closure.signature.inputs.len() {
            return Err(at.error("one-shot closure argument count mismatch"));
        }
        let inputs = closure.signature.function().inputs;
        let start = ops.len();
        let loans = self.call_arguments(args, &inputs, ops)?;
        self.mark_call(at, ops);
        self.passes(start, &inputs, closure.signature.output.as_ref(), ops);
        ops.push(Op::ClosureCall(closure.clone()));
        Self::end_reads(loans, ops);
        if let Some(loans) = self.closure_loans.get(&closure.name) {
            ops.extend(loans.iter().copied().map(Op::UseLoan));
        }
        Ok(closure.signature.output.clone())
    }

    fn closure_arguments(
        &mut self,
        args: &[Expr],
        closure: Arc<ClosureType>,
        loan: usize,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let inputs = closure.signature.function().inputs;
        let start = ops.len();
        let loans = self.call_arguments(args, &inputs, ops)?;
        self.mark_call(at, ops);
        self.passes(start, &inputs, closure.signature.output.as_ref(), ops);
        ops.push(Op::ClosureCall(closure.clone()));
        Self::end_reads(loans, ops);
        ops.push(Op::UseLoan(loan));
        if let Some(loans) = self.closure_loans.get(&closure.name) {
            ops.extend(loans.iter().copied().map(Op::UseLoan));
        }
        Ok(closure.signature.output.clone())
    }
}
