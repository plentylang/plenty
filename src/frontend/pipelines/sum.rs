//! The serial terminal and the qualified math function reduce the same plan.
//! Only addition belongs to the reduction's overflow boundary. Source and
//! seed expressions run in the caller's arithmetic mode and written order.
use super::*;

pub(crate) const MATH_SUM: &str = "std.math.sum";

/// The field whose addition defines a sum, before checking operator overrides.
fn storage(item: &Ty, aliases: &TypeAliases) -> Option<Ty> {
    if item.is_numeric() {
        return Some(item.clone());
    }
    let Ty::Class(class) = item else { return None };
    let class = class.try_get()?;
    let [(_, field)] = class.fields.as_slice() else {
        return None;
    };
    (field.is_numeric() && aliases.coerced_field(item, field).is_some()).then(|| field.clone())
}

/// Also used by the seeded, borrowed-list function value specialization.
pub(in crate::frontend) fn sum_output(item: &Ty, aliases: &TypeAliases, at: &Token) -> Result<Ty> {
    let field = storage(item, aliases)
        .ok_or_else(|| at.error(format!("sum requires numeric items, found {item}")))?;
    Ok(if field.is_int() {
        crate::sum::result(
            item.clone(),
            checked::arithmetic_error(aliases, "OverflowError", Some(&field), at)?,
        )
    } else {
        item.clone()
    })
}

impl Lower<'_> {
    pub(in crate::frontend) fn math_sum(
        &mut self,
        types: Option<&[TypeRef]>,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let template = &self.generics.templates[MATH_SUM];
        let bound = calls::bind_arguments(MATH_SUM, &template.inputs, |i| i == 1, args, at, false)?;
        let explicit = match types {
            None => None,
            Some([ty]) => Some(ty.resolve(self.aliases)?.unwrap_or(Ty::Unit)),
            Some(_) => return Err(at.error("std.math.sum takes one explicit item type")),
        };
        let (source, seed, seed_first) = match bound.bindings.as_slice() {
            [(0, source)] => (*source, None, false),
            [(0, source), (1, seed)] => (*source, Some(*seed), false),
            [(1, seed), (0, source)] => (*source, Some(*seed), true),
            _ => unreachable!("items is required and start is optional"),
        };
        if seed_first || explicit.is_some() {
            let memo = self.memo_for_operand(source);
            return self.with_operand_memo(memo, |lower| {
                lower.serial_sum(source, seed, explicit, seed_first, at, ops)
            });
        }
        self.serial_sum(source, seed, explicit, seed_first, at, ops)
    }

    /// The original list signature supplies context to rvalues such as
    /// `empty[T]() -> list[T]` and conditionals containing list displays.
    /// Places and other iterables keep their ordinary iteration and loans.
    fn sum_source(
        &mut self,
        source: &Expr,
        explicit: Option<&Ty>,
        ops: &mut Vec<Op>,
    ) -> Result<Pipeline> {
        let (value, borrow) = match &ungroup(source).kind {
            Expression::Unary(op, inner) if matches!(op.as_str(), "&" | "&mut") => {
                (inner.as_ref(), Some(op))
            }
            _ => (source, None),
        };
        let Some(item) = explicit else {
            return self.pipeline_source(source, ops);
        };
        let list = Ty::List(Arc::new(item.clone()));
        if list_display(value).is_none() {
            if self.place_type(value).is_some()
                || self.is_pipeline(value)
                || self.expression_type_hint(value).is_some()
            {
                return self.pipeline_source(source, ops);
            }
            // Only choose the list context when it actually fits. A generic
            // call can equally well produce a set, generator or user iterator.
            if !self.produces_expected(value, &list) {
                return self.pipeline_source(source, ops);
            }
        }
        let actual = self.expr_expected(value, Some(list.clone()), ops)?;
        self.same(actual, Some(list.clone()), &value.at)?;
        let slot = self.slot(list.clone(), &value.at)?;
        ops.push(Op::StoreLocal(slot));
        let name = format!("<sum list {slot}>");
        self.bind(
            name.clone(),
            Local {
                slot,
                ty: list,
                mutable: true,
            },
        );
        let mut stored = Expr {
            at: value.at.clone(),
            kind: Expression::Name(name),
        };
        if let Some(op) = borrow {
            stored = Expr {
                at: source.at.clone(),
                kind: Expression::Unary(op.clone(), Box::new(stored)),
            };
        }
        self.pipeline_source(&stored, ops)
    }

    pub(super) fn serial_sum(
        &mut self,
        source: &Expr,
        seed: Option<&Expr>,
        explicit: Type,
        seed_first: bool,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let start = self.locals.len();
        let saved = self.names.clone();
        // A named start can occur before items. Probe only its item type so
        // literal context, moves, early returns and loans follow source order.
        let early = if seed_first {
            let ty = if let Some(ty) = &explicit {
                ty.clone()
            } else {
                self.inferred_iteration_item(source, |probe| {
                    Ok(probe
                        .pipeline_source(source, &mut Vec::new())?
                        .item
                        .ty
                        .referent_or_self())
                })?
            };
            let slot = self.slot(ty.clone(), at)?;
            let seed = seed.expect("start supplied first");
            let actual = self.expr_expected(seed, Some(ty.clone()), ops)?;
            self.same(actual, Some(ty), &seed.at)?;
            ops.push(Op::StoreLocal(slot));
            Some(slot)
        } else {
            None
        };
        let plan = self.sum_source(source, explicit.as_ref(), ops)?;
        let ty = plan.item.ty.clone().referent_or_self();
        if plan.pair.is_some() {
            return Err(at.error(format!(
                "sum requires numeric items, found {}; map the items first or use fold",
                plan.item.ty
            )));
        }
        let [item] = self
            .pipeline_arguments(&plan, false, at)
            .try_into()
            .unwrap_or_else(|_| unreachable!("single sum item"));
        let field = storage(&ty, self.aliases).ok_or_else(|| {
            at.error(format!(
                "sum requires numeric items, found {}; map the items first or use fold",
                plan.item.ty
            ))
        })?;
        if let Ty::Class(class) = &ty {
            self.sync_data()?;
            if self
                .matching_hook(&class.name, "__add__", &item, Some(&ty))?
                .is_some()
            {
                return Err(at.error(format!("sum requires forwarded addition for {ty}; use fold or try_fold for custom addition")));
            }
        }
        if let Some(expected) = explicit {
            self.same(Some(ty.clone()), Some(expected), at)?;
        }
        let total = if let Some(slot) = early {
            slot
        } else {
            let slot = self.slot(ty.clone(), at)?;
            if let Some(seed) = seed {
                let actual = self.expr_expected(seed, Some(ty.clone()), ops)?;
                self.same(actual, Some(ty.clone()), &seed.at)?;
            } else {
                if let Ty::Class(class) = &ty {
                    modules::check_member(self.access, &class.name, "__new__", at).map_err(
                        |_| {
                            at.error(format!(
                                "sum cannot construct zero for {ty} here; supply a {ty} start"
                            ))
                        },
                    )?;
                }
                ops.push(zero(&field));
                if let Ty::Class(class) = &ty {
                    self.rewrap(class, at, Some(field.clone()), ops)?;
                }
            }
            ops.push(Op::StoreLocal(slot));
            slot
        };
        let name = format!("<sum accumulator {total}>");
        self.bind(
            name.clone(),
            Local {
                slot: total,
                ty: ty.clone(),
                mutable: true,
            },
        );
        let add = Expr {
            at: at.clone(),
            kind: Expression::Binary(
                "+".into(),
                Box::new(Expr {
                    at: at.clone(),
                    kind: Expression::Name(name),
                }),
                Box::new(if matches!(plan.item.ty, Ty::Ref(..)) && ty.is_numeric() {
                    read_through(item)
                } else {
                    item
                }),
            ),
        };
        if field.is_int() {
            self.checked.push(checked::Scope {
                start: self.locals.len(),
                function: false,
                arithmetic: true,
                failures: Vec::new(),
                casts: false,
            });
        }
        let mut body = plan.iteration.body.clone();
        let actual = self.expr(&add, &mut body)?;
        self.same(actual, Some(ty.clone()), at)?;
        if ty.managed() {
            body.push(Op::DropLocal(total));
        }
        body.push(Op::StoreLocal(total));
        body.extend(plan.iteration.step.clone());
        let loop_start = ops.len();
        pipeline_loop(plan.iteration.condition.clone(), plan.split, body, ops);
        ops.push(if ty.affine() {
            Op::MoveLocal(total)
        } else {
            Op::LoadLocal(total)
        });
        let result = if field.is_int() {
            let scope = self.checked.pop().expect("sum arithmetic boundary");
            let result = crate::sum::result(ty, crate::sum::anonymous(scope.failures));
            let body = ops.drain(loop_start..).collect();
            ops.push(Op::CheckedBlock {
                body,
                result: result.clone(),
            });
            result
        } else {
            ty
        };
        self.finish_pipeline(&plan, ops);
        self.cleanup(start, ops);
        self.names = saved;
        Ok(result)
    }
}
