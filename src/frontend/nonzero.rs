//! Builtin numeric domains: NonZero, Positive and NonNegative. Private
//! `@newtype @copy` classes share their value's layout. Only checked
//! literals, fallible conversion and explicit proven widening construct them.
//! See book/src/design/language/03-types/numbers.md.
use super::*;
use crate::op::IntegerDomain;

/// Verify the signatures behind the standard library's promise. The library
/// is responsible for a pure zero test and exact, nonzero-preserving arithmetic.
pub(super) fn validate_class(
    class: &classes::ClassDecl,
    owner: &Ty,
    aliases: &TypeAliases,
    at: &Token,
) -> Result<()> {
    let shared = Ty::Ref(Arc::new(owner.clone()), false);
    for (name, inputs) in [
        ("is_zero", std::slice::from_ref(&shared)),
        ("__neg__", std::slice::from_ref(&shared)),
        ("__mul__", &[shared.clone(), shared.clone()][..]),
    ] {
        let Some(method) = class.methods.iter().find(|method| {
            method.name == name
                && class.public_members.contains(name)
                && method.type_params.is_empty()
                && method.inputs.len() == inputs.len()
        }) else {
            return Err(at.error(format!("`@zero_test` requires a public `{name}` method")));
        };
        for ((_, declared), expected) in method.inputs.iter().zip(inputs) {
            if declared.resolve(aliases)?.as_ref() != Some(expected) {
                return Err(method.at.error(format!(
                    "`@zero_test` requires shared operands of type `{owner}` for `{name}`"
                )));
            }
        }
        let output = method.output.resolve(aliases)?;
        if name == "is_zero" {
            if output != Some(Ty::Bool) || generators::yields(&method.body) {
                return Err(method
                    .at
                    .error("`@zero_test` requires `is_zero(self) -> bool`"));
            }
        } else if output.as_ref() != Some(owner)
            && !(method.output.arithmetic()
                && matches!(output, Some(Ty::Enum(result)) if result.is_result()
                    && &result.get().variants[0].fields[0] == owner))
        {
            return Err(method.at.error(format!(
                "`@zero_test` requires `{name}` to yield `{owner}` directly or through `@arithmetic`"
            )));
        }
    }
    Ok(())
}

/// Operators a `NonZero` forwards: those that cannot produce zero from two
/// nonzero operands, plus the comparisons. `+` and `-` forward but give `T`.
pub(super) fn forwards(op: &str) -> bool {
    matches!(op, "*" | "+" | "-" | "<" | "<=" | ">" | ">=")
}

pub(super) fn unsupported(op: &str, ty: &Ty) -> String {
    let (domain, element) = ty.value_domain().expect("domain operator diagnostic");
    if !element.is_int() {
        return format!(
            "operator `{op}` does not accept `{ty}`; read the wrapped value with `.get()`"
        );
    }
    unsupported_integer(op, ty, domain)
}

pub(super) fn unsupported_integer(op: &str, ty: &Ty, domain: IntegerDomain) -> String {
    let hint = if matches!(op, "//" | "%" | "//=" | "%=") && domain != IntegerDomain::NonNegative {
        format!(
            "; a plain integer dividend accepts this divisor as `T {} {ty}`",
            op.trim_end_matches('=')
        )
    } else {
        String::new()
    };
    if domain == IntegerDomain::NonZero {
        format!(
            "operator `{op}` does not accept `{ty}`, since its result could be zero; read the integer with `.get()`{hint}"
        )
    } else {
        format!("operator `{op}` does not preserve `{ty}`; read the integer with `.get()`{hint}")
    }
}

/// An integer literal, suffixed or not, possibly parenthesized and negated
/// once. This is syntax only: `domain_constant` decides the value.
pub(super) fn literal(e: &Expr) -> bool {
    let integer = |e: &Expr| matches!(&ungroup(e).kind, Expression::Number(n) if !n.contains(['.', 'e', 'E']));
    match &ungroup(e).kind {
        Expression::Unary(sign, inner) if sign == "-" => integer(inner),
        _ => integer(e),
    }
}

impl Lower<'_> {
    /// `NonZero[element]`.
    pub(super) fn nonzero_type(&self, element: &Ty, at: &Token) -> Result<Ty> {
        self.domain_type(IntegerDomain::NonZero, element, at)
    }

    pub(super) fn domain_type(
        &self,
        domain: IntegerDomain,
        element: &Ty,
        at: &Token,
    ) -> Result<Ty> {
        TypeRef {
            concrete: None,
            metadata: None,
            at: at.clone(),
            name: Some(domain.name().into()),
            args: vec![TypeRef {
                concrete: Some(Box::new(element.clone())),
                metadata: None,
                at: at.clone(),
                name: None,
                args: Vec::new(),
            }],
        }
        .resolve(self.aliases)?
        .ok_or_else(|| at.error("`NonZero` is missing"))
    }

    /// `NonZero(value)`, written at the class's declaration so that its
    /// private constructor is reachable. Callers have ruled out zero.
    fn nonzero_construct(&self, ty: &Ty, value: Expr) -> Result<Expr> {
        let Ty::Class(class) = ty else {
            unreachable!("NonZero is a class")
        };
        let at = self
            .aliases
            .newtype_annotation(&class.name)
            .ok_or_else(|| value.at.error("`NonZero` is missing"))?;
        Ok(Expr {
            at: at.clone(),
            kind: Expression::Constructor(
                Box::new(TypeRef {
                    concrete: Some(Box::new(ty.clone())),
                    metadata: None,
                    at,
                    name: None,
                    args: vec![],
                }),
                vec![value],
            ),
        })
    }

    /// The literal `e` as a suffixed literal of `ty`'s integer type. The value
    /// is computed at compile time and checked against the domain, so the
    /// result never depends on how `e` would lower: `-(0i64)` lowers as a
    /// subtraction, which no shape test can inspect (issue #955).
    pub(super) fn domain_constant(&self, e: &Expr, ty: &Ty) -> Result<Expr> {
        let (domain, element) = ty.integer_domain().unwrap();
        let constant = consts::generic_value(e, &element, self.aliases)?;
        if !consts::admits(domain, constant.value) {
            let reason = match domain {
                IntegerDomain::NonZero => "a NonZero value cannot be zero",
                IntegerDomain::Positive => "a Positive value must be greater than zero",
                IntegerDomain::NonNegative => "a NonNegative value cannot be negative",
            };
            return Err(e.at.error(if domain == IntegerDomain::NonZero {
                format!("`0` is not a `{ty}`: {reason}")
            } else {
                format!("literal is not a `{ty}`: {reason}")
            }));
        }
        Ok(constant.expression(&e.at))
    }

    /// An integer literal, possibly negated, where `NonZero[T]` is expected:
    /// checked and converted at compile time. The private constructor
    /// receives the checked constant, never `e` itself.
    pub(super) fn nonzero_literal(&mut self, e: &Expr, ty: &Ty, ops: &mut Vec<Op>) -> Result<Type> {
        let constant = self.domain_constant(e, ty)?;
        let mut lowered = Vec::new();
        self.expr(&constant, &mut lowered)?;
        if !matches!(lowered.as_slice(), [Op::PushInt(_)]) {
            return Err(e.at.error(format!(
                "internal error: the checked `{ty}` literal did not lower to one constant"
            )));
        }
        let construct = self.nonzero_construct(ty, constant)?;
        self.expr(&construct, ops)
    }

    /// `NonZero.try_from(value)` or `NonZero[T].try_from(value)`:
    /// `Result[NonZero[T], RangeError]`, `Err(RangeError.OutOfRange)` for zero.
    /// The bare form takes `T` from the value.
    pub(super) fn domain_try_from(
        &mut self,
        domain: IntegerDomain,
        element: Option<Ty>,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let class = domain.name();
        let [value] = args else {
            let item = if domain == IntegerDomain::NonZero {
                "value"
            } else {
                "integer"
            };
            return Err(at.error(format!("{class}.try_from takes one {item}")));
        };
        let actual = self.owned_argument(value, element.clone(), ops)?;
        let accepts = |ty: &Ty| {
            ty.is_int() || (domain == IntegerDomain::NonZero && self.aliases.supports_zero_test(ty))
        };
        let actual = match actual {
            Some(Ty::Ref(inner, _)) if accepts(&inner) => {
                ops.push(Op::ReadRef((*inner).clone()));
                (*inner).clone()
            }
            Some(ty) if accepts(&ty) => ty,
            Some(ty @ Ty::Class(_)) if domain == IntegerDomain::NonZero => {
                return Err(value.at.error(format!("{ty} does not satisfy ZeroTest")));
            }
            other => {
                return Err(value.at.error(format!(
                    "{class}.try_from takes an integer, not {}",
                    type_name(other)
                )));
            }
        };
        if let Some(element) = &element
            && *element != actual
        {
            return Err(value.at.error(format!(
                "`{class}[{element}].try_from` takes `{element}`, not `{actual}`; convert it first with `{element}.try_from(value)?`"
            )));
        }
        let integer = actual.is_int();
        let ty = self.domain_type(domain, &actual, at)?;
        let slot = self.slot(actual.clone(), at)?;
        ops.push(Op::StoreLocal(slot));
        if actual.managed() {
            self.expression_temps.push(slot);
        }
        let held = format!("$nonzero{slot}");
        self.bind(
            held.clone(),
            Local {
                slot,
                ty: actual,
                mutable: false,
            },
        );
        let expression = |kind| Expr {
            at: at.clone(),
            kind,
        };
        let name = || expression(Expression::Name(held.clone()));
        let rejected = expression(Expression::Call(
            "Err".into(),
            vec![expression(Expression::Member(
                Box::new(expression(Expression::Name("RangeError".into()))),
                "OutOfRange".into(),
                MemberSite::Ordinary(Pos::default()),
            ))],
        ));
        let accepted = expression(Expression::Call(
            "Ok".into(),
            vec![self.nonzero_construct(&ty, name())?],
        ));
        let condition = if integer {
            Expression::Binary(
                match domain {
                    IntegerDomain::NonZero => "==",
                    IntegerDomain::Positive => "<=",
                    IntegerDomain::NonNegative => "<",
                }
                .into(),
                Box::new(name()),
                Box::new(expression(Expression::Number("0".into()))),
            )
        } else {
            Expression::Method(
                Box::new(name()),
                "is_zero".into(),
                Vec::new(),
                Pos::default(),
            )
        };
        let conversion = expression(Expression::Conditional {
            condition: Box::new(expression(condition)),
            yes: Box::new(rejected),
            no: Box::new(accepted),
        });
        let result = crate::sum::result(ty, crate::sum::range_error());
        let out = self.expr_expected(&conversion, Some(result.clone()), ops);
        self.names.remove(&held);
        out?;
        Ok(Some(result))
    }

    pub(super) fn domain_from_positive(
        &mut self,
        domain: IntegerDomain,
        element: Option<Ty>,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let [value] = args else {
            return Err(at.error(format!("{}.from takes one Positive value", domain.name())));
        };
        let source = self
            .expr(value, ops)?
            .ok_or_else(|| value.at.error("expected a Positive value"))?;
        let source = if let Ty::Ref(inner, _) = source {
            ops.push(Op::ReadRef((*inner).clone()));
            (*inner).clone()
        } else {
            source
        };
        let Some(actual) = source.positive_element() else {
            return Err(value
                .at
                .error(format!("{}.from takes a Positive value", domain.name())));
        };
        if let Some(expected) = element {
            self.same(Some(actual.clone()), Some(expected), &value.at)?;
        }
        let ty = self.domain_type(domain, &actual, at)?;
        let slot = self.slot(source.clone(), at)?;
        ops.push(Op::StoreLocal(slot));
        let held = format!("$domain{slot}");
        self.bind(
            held.clone(),
            Local {
                slot,
                ty: source,
                mutable: false,
            },
        );
        let get = Expr {
            at: at.clone(),
            kind: Expression::Method(
                Box::new(Expr {
                    at: at.clone(),
                    kind: Expression::Name(held.clone()),
                }),
                "get".into(),
                Vec::new(),
                Pos::default(),
            ),
        };
        let construct = self.nonzero_construct(&ty, get)?;
        let result = self.expr(&construct, ops);
        self.names.remove(&held);
        result
    }

    /// Check the public positive-count type, then pass its integer to primitive IR.
    pub(super) fn positive_count(&mut self, value: &Expr, ops: &mut Vec<Op>) -> Result<()> {
        let ty = self.domain_type(IntegerDomain::Positive, &Ty::I64, &value.at)?;
        let actual = self.owned_argument(value, Some(ty.clone()), ops)?;
        self.same(actual, Some(ty.clone()), &value.at)?;
        let Ty::Class(class) = ty else { unreachable!() };
        ops.push(Op::Class(crate::record::ClassOp::Field(class, 0)));
        Ok(())
    }

    /// `value OP literal` or `literal OP value` for a `NonZero[T]` value: the
    /// literal is a `NonZero[T]` too, so `step * 2` and `step == 1` keep
    /// their nominal operands. A literal has no effects, so it is lowered
    /// first and held.
    pub(super) fn nonzero_literal_operand(
        &mut self,
        op: &str,
        left: &Expr,
        right: &Expr,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Type>> {
        if !(forwards(op) || matches!(op, "==" | "!=")) {
            return Ok(None);
        }
        let nonzero = |hint: Option<Ty>| {
            hint.map(|ty| match ty {
                Ty::Ref(inner, _) => (*inner).clone(),
                other => other,
            })
            .filter(|ty| ty.domain_element().is_some())
        };
        let (ty, constant, left_literal) = if literal(right)
            && let Some(ty) = nonzero(self.operator_hint(left))
        {
            (ty, right, false)
        } else if literal(left)
            && let Some(ty) = nonzero(self.operator_hint(right))
        {
            (ty, left, true)
        } else {
            return Ok(None);
        };
        self.nonzero_literal(constant, &ty, ops)?;
        let slot = self.slot(ty.clone(), &constant.at)?;
        ops.push(Op::StoreLocal(slot));
        let held = format!("$nonzero{slot}");
        self.bind(
            held.clone(),
            Local {
                slot,
                ty,
                mutable: false,
            },
        );
        let name = Expr {
            at: constant.at.clone(),
            kind: Expression::Name(held.clone()),
        };
        let (a, b) = if left_literal {
            (name, right.clone())
        } else {
            (left.clone(), name)
        };
        let expression = Expr {
            at: at.clone(),
            kind: Expression::Binary(op.into(), Box::new(a), Box::new(b)),
        };
        let result = self.expr(&expression, ops);
        self.names.remove(&held);
        result.map(Some)
    }
}
