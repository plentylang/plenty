//! Operand transfers for checked IR. Type-only operations still have their
//! full stack effect. An operation with unknown retention fails the proof.
use super::*;
use crate::op::IntegerOp;
use crate::record::ClassOp;
use crate::sum::EnumOp;
use crate::value::Value;

pub(super) fn literal(value: Value) -> Option<i64> {
    Some(match value {
        Value::I8(n) => n.into(),
        Value::I16(n) => n.into(),
        Value::I32(n) => n.into(),
        Value::I64(n) => n,
        Value::U8(n) => n.into(),
        Value::U16(n) => n.into(),
        Value::U32(n) => n.into(),
        Value::U64(n) => n.try_into().ok()?,
    })
}

impl Frame<'_, '_> {
    pub(super) fn operation(&mut self, op: &Op, mut s: State) -> Result<Paths> {
        match op {
            Op::LoadLocal(i) | Op::BorrowLocal(i, _) => {
                let operand = s.read(*i, self.checker.steps)?;
                s.stack.push(operand);
            }
            Op::MoveLocal(i) => {
                let item = self.take(&mut s, *i)?;
                s.stack.push(item);
            }
            Op::EmptyLocal(i) => self.store(&mut s, *i, Operand::default())?,
            Op::StoreLocal(i) => {
                let item = s.pop()?;
                self.store(&mut s, *i, item)?;
            }
            Op::DropLocal(i) => {
                self.drop_local(&mut s, *i, self.exit_reason.unwrap_or("scope exit"))?
            }
            Op::Drop => {
                let item = s.pop()?;
                if item.place.is_none() {
                    self.destroy(&mut s, &item.value, &item.name(self.f), "explicit drop")?;
                }
            }
            Op::Dup => {
                let copy = s.stack.last().ok_or("missing duplicated operand")?.clone();
                if copy.value.controls() && copy.place.is_none() {
                    return Err(self.unknown("an unlocated copy of a controlled owner"));
                }
                s.stack.push(copy);
            }
            Op::Swap => {
                let a = s.pop()?;
                let b = s.pop()?;
                s.stack.extend([a, b]);
            }
            // Issue #1108. An explicit borrowed receiver can be materialized
            // in a temporary whose destructor never runs.
            Op::ReadRef(Ty::Class(_))
                if s.stack
                    .last()
                    .is_some_and(|v| v.value.controls() || !v.value.all().is_empty()) =>
            {
                return Err(self.unknown("a materialized borrow of a dependent class. Call the method on the place directly"));
            }
            // A reference into a byte view can depend on its source.
            // Reading a scalar out of it produces an independent value.
            Op::ReadRef(t) if t.is_numeric() || matches!(t, Ty::Bool) => {
                let mut value = s.pop()?.value;
                value.own.clear();
                s.push(value);
            }
            Op::ReadRef(_) | Op::Reborrow(_) | Op::JoinFrame(_) => {}
            Op::ReplaceRef(_) | Op::WriteRef(_) | Op::FillRef(_) => {
                let reference = s.pop()?;
                let next = s.pop()?.value;
                let place = reference.target()?;
                let previous = s.replace(place, next)?;
                if matches!(op, Op::ReplaceRef(_)) {
                    let old = Operand {
                        value: previous,
                        moved: Some(place.clone()),
                        ..Operand::default()
                    };
                    self.movable(&s, &old)?;
                    s.stack.push(old);
                } else {
                    self.destroy(&mut s, &previous, &place.name(self.f), "replacement")?;
                }
            }
            Op::Class(class) => match class {
                ClassOp::New(t) => s.push(Fact::fields(
                    t.get()
                        .fields
                        .iter()
                        .map(|(name, _)| (name.clone(), Fact::default())),
                )),
                ClassOp::ArmDrop(t) => {
                    if let Some(name) = &t.get().destructor {
                        self.check_destructor(name)?;
                    }
                    s.pop()?;
                    s.push(Fact::unknown());
                }
                ClassOp::FieldRef(_, i, _) | ClassOp::Field(_, i) => {
                    let item = s.pop()?;
                    if item.place.is_none() && item.value.controls() {
                        return Err(self.unknown("projection from a temporary with an allocator"));
                    }
                    s.stack
                        .push(item.project(Part::Field(*i), item.value.field(*i)));
                }
                ClassOp::WrapBounded(_) | ClassOp::WrapQuantity(_) => {}
            },
            Op::SplitClass(t) => {
                let item = s.pop()?;
                for (i, (_, ty)) in t.get().fields.iter().enumerate() {
                    let mut field = item.value.field(i);
                    field.extracted(ty);
                    s.push(field);
                }
            }
            Op::Split(t, tag) => {
                let Some(mut fields) = s.pop()?.value.payload(*tag) else {
                    return Ok(Vec::new());
                };
                let types = &t.get().variants[*tag].fields;
                if let [ty] = types.as_slice() {
                    fields.extracted(ty);
                    s.expose(fields)?;
                } else {
                    for (i, ty) in types.iter().enumerate() {
                        let mut field = fields.field(i);
                        field.extracted(ty);
                        s.push(field);
                    }
                }
            }
            Op::Enum(operation) => return self.enumeration(s, operation),
            Op::Collection(operation) => return self.collection(s, operation),
            Op::Box(operation) => return self.boxed(s, operation),
            Op::PushInt(n) => {
                s.push(literal(*n).map_or_else(Fact::unknown, |i| Fact::new(Shape::Int(i))))
            }
            Op::PushBool(b) => s.push(Fact::new(Shape::Bool(*b))),
            Op::PushStr(id) => {
                let (data, len) = self.checker.heap.data(*id);
                s.push(Fact::text(data, len));
            }
            Op::PushUnit | Op::PushFloat { .. } | Op::PushBytes(_) => s.push(Fact::unknown()),
            Op::Not => {
                let shape = match observed(s.pop()?)?.shape {
                    Shape::Bool(v) => Shape::Bool(!v),
                    Shape::RangeTest { step, guard } => Shape::RangeTest {
                        step,
                        guard: guard.negated(),
                    },
                    _ => Shape::Opaque,
                };
                s.push(Fact::new(shape));
            }
            Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                let b = observed(s.pop()?)?;
                let a = observed(s.pop()?)?;
                s.push(Fact::new(ranges::compare(op, &a, &b)));
            }
            Op::Integer(kind @ (IntegerOp::WrappingAdd | IntegerOp::WrappingSub)) => {
                let rhs = observed(s.pop()?)?.integer();
                let left = s.pop()?;
                // Forward and reverse cursors keep their exact i64 index.
                // Narrower integers wrap at a different width.
                let wide = left.place.as_ref().is_some_and(|p| {
                    p.path.is_empty() && slot_type(self.f, p.slot as usize) == &Ty::I64
                });
                let lhs = observed(left)?;
                let next = match (kind, lhs.shape, rhs) {
                    (IntegerOp::WrappingAdd, Shape::Int(n), Some(by)) if wide => {
                        Shape::Int(n.wrapping_add(by))
                    }
                    (IntegerOp::WrappingSub, Shape::Int(n), Some(by)) if wide => {
                        Shape::Int(n.wrapping_sub(by))
                    }
                    (
                        IntegerOp::WrappingAdd,
                        Shape::Measure {
                            step,
                            metric: ranges::Metric::Index(stride),
                        },
                        Some(by),
                    ) if by == stride => Shape::Advanced(step),
                    (IntegerOp::WrappingSub, Shape::Remaining(n), Some(1)) if n > 0 => {
                        Shape::Remaining(n - 1)
                    }
                    (IntegerOp::WrappingSub, Shape::Counting(count), Some(1)) => {
                        Shape::Counted(count)
                    }
                    _ => Shape::Opaque,
                };
                s.push(Fact::new(next));
            }
            Op::Add
            | Op::Sub
            | Op::Mul
            | Op::Div
            | Op::FloorDiv(_)
            | Op::Modulo(_)
            | Op::Contains => scalar(&mut s, 2, 1)?,
            Op::CheckedCast(_) | Op::Cast(_) | Op::FloatNeg => scalar(&mut s, 1, 1)?,
            Op::TryCast(_) => {
                s.pop()?;
                s.push(Fact::unknown().fallible());
            }
            Op::RangeLength(_) => {
                let step = observed(s.pop()?)?.integer();
                let end = observed(s.pop()?)?.integer();
                let start = observed(s.pop()?)?.integer();
                s.push(range_count(start, end, step));
            }
            Op::RangeParts(_) => scalar(&mut s, 1, 3)?,
            Op::Integer(kind) => match kind {
                IntegerOp::Not => scalar(&mut s, 1, 1)?,
                IntegerOp::CarryingAdd => scalar(&mut s, 3, 2)?,
                IntegerOp::WideningMul => scalar(&mut s, 2, 2)?,
                _ => scalar(&mut s, 2, 1)?,
            },
            Op::Numeric(op) => {
                use crate::numeric::NumericOp;
                let binary = matches!(op, NumericOp::Pow)
                    || matches!(op, NumericOp::Float(f) if f.is_binary());
                scalar(&mut s, if binary { 2 } else { 1 }, 1)?;
            }
            Op::FunctionAddress(name, _) => {
                s.push(Fact::new(Shape::Functions([name.clone()].into())))
            }
            Op::Call(name) | Op::TailCall(name) => {
                let args = s.args(self.resolved(name)?.sig.inputs.len())?;
                return self.invoke(s, name, args);
            }
            Op::CallIndirect(sig) | Op::TailCallIndirect(sig) => {
                let args = s.args(sig.inputs.len())?;
                let Shape::Functions(names) = s.pop()?.value.shape else {
                    return Err(self.unknown("an unresolved indirect call"));
                };
                let mut out = Paths::new();
                for name in names {
                    out.extend(self.invoke(s.clone(), &name, args.clone())?);
                }
                return Ok(out);
            }
            Op::ClosureNew(c) => {
                let args = s.args(c.captures.len())?;
                let captures = self.capture(c, args)?;
                s.stack.push(captures);
            }
            Op::ClosureCall(c) => {
                let args = s.args(c.signature.inputs.len())?;
                let env = s.pop()?;
                return self.closure(s, c, env, args);
            }
            Op::Yield(ty) => self.suspend(&mut s, ty)?,
            Op::Next(slot) => {
                let frame = s.read(*slot, self.checker.steps)?;
                return self.advance(s, &frame);
            }
            Op::Thread(operation) => return self.thread(s, operation),
            Op::Control(operation) => scalar(&mut s, operation.signature().0.len(), 1)?,
            _ => return Err(self.unknown(&format!("operation {}", short(op)))),
        }
        Ok(vec![s])
    }

    fn enumeration(&mut self, mut s: State, op: &EnumOp) -> Result<Paths> {
        match op {
            EnumOp::New(t, tag) => {
                let ty = t.get();
                let variant = &ty.variants[*tag];
                let mut args = s.args(variant.fields.len())?;
                let payload = if args.len() == 1 {
                    let arg = args.remove(0);
                    if matches!(variant.fields[0], Ty::Ref(..)) {
                        Fact::new(Shape::Referent(arg.target()?.clone()))
                    } else {
                        arg.value
                    }
                } else {
                    Fact::fields(
                        args.into_iter()
                            .enumerate()
                            .map(|(i, v)| (i.to_string(), v.value)),
                    )
                };
                s.push(Fact::variant(
                    *tag,
                    if t.tuple() { "" } else { &variant.name },
                    payload,
                ));
            }
            EnumOp::Tag(_) | EnumOp::TagRef(..) => {
                let item = s.pop()?;
                if item.value.controls() && item.place.is_none() {
                    self.destroy(
                        &mut s,
                        &item.value,
                        &item.name(self.f),
                        "consuming tag test",
                    )?;
                }
                if let Shape::Variants(arms) = &item.value.shape {
                    let mut paths = Vec::new();
                    for &tag in arms.keys() {
                        let mut path = s.clone();
                        if arms.len() > 1 {
                            path.refine_tag(&item, tag)?;
                        }
                        path.push(Fact::new(Shape::Int(tag as i64)));
                        paths.push(path);
                    }
                    return Ok(paths);
                }
                s.push(Fact::unknown());
            }
            EnumOp::Unwrap(t) | EnumOp::ArithmeticValue(t) => {
                let result = s.pop()?;
                let Some(payload) = result.value.payload(usize::from(t.is_option())) else {
                    return Ok(Vec::new());
                };
                s.expose(payload)?;
            }
            EnumOp::Field(t, tag, i) | EnumOp::Take(t, tag, i) | EnumOp::FieldRef(t, tag, i, _) => {
                let item = s.pop()?;
                // A shared match on an opaque error can inspect its
                // payload. Keep every possible dependency in the snapshot.
                // An exclusive reference still needs a writable place.
                if matches!(op, EnumOp::FieldRef(_, _, _, false))
                    && matches!(item.value.shape, Shape::Opaque)
                {
                    let mut payload = item.value;
                    payload.uncertain();
                    s.push(payload);
                    return Ok(vec![s]);
                }
                let Some(payload) = item.value.payload(*tag) else {
                    return Ok(Vec::new());
                };
                if matches!(payload.shape, Shape::Referent(_)) {
                    s.expose(payload)?;
                    return Ok(vec![s]);
                }
                let mut value = item.project(Part::Variant(*tag), payload);
                if t.get().variants[*tag].fields.len() > 1 {
                    if value.place.is_none() && value.value.controls() {
                        return Err(self.unknown("partial destruction of a temporary enum owner"));
                    }
                    value = value.project(Part::Field(*i), value.value.field(*i));
                }
                if !matches!(op, EnumOp::FieldRef(..)) {
                    value.value.extracted(&t.get().variants[*tag].fields[*i]);
                }
                s.stack.push(value);
            }
            EnumOp::Widen(source, target) | EnumOp::Narrow(source, target) => {
                let Some(item) = s.pop()?.value.convert(source, target)? else {
                    return Ok(Vec::new());
                };
                s.push(item);
            }
        }
        Ok(vec![s])
    }
}

// Compute distance in i128 so opposite endpoints and i64::MIN steps fit.
// The compiler stores a validated, nonnegative i64 count.
pub(super) fn range_count(start: Option<i64>, end: Option<i64>, step: Option<i64>) -> Fact {
    let (Some(start), Some(end), Some(step)) = (start, end, step) else {
        return Fact::unknown();
    };
    if step == 0 {
        return Fact::unknown();
    }
    let distance = i128::from(end) - i128::from(start);
    let distance = if step > 0 { distance } else { -distance };
    let count = (distance.max(0) as u128).div_ceil(step.unsigned_abs() as u128);
    if let Ok(count) = usize::try_from(count)
        && count <= i64::MAX as usize
    {
        Fact::new(Shape::Remaining(count))
    } else {
        Fact::unknown()
    }
}

fn observed(arg: Operand) -> Result<Fact> {
    if arg.value.controls() && arg.place.is_none() {
        return Err("untracked scalar conversion of a controlled owner".into());
    }
    Ok(arg.value)
}

fn scalar(state: &mut State, inputs: usize, outputs: usize) -> Result<()> {
    for arg in state.args(inputs)? {
        observed(arg)?;
    }
    for _ in 0..outputs {
        state.push(Fact::unknown());
    }
    Ok(())
}

pub(super) fn short(value: &impl std::fmt::Debug) -> String {
    format!("{value:?}").chars().take(100).collect()
}
