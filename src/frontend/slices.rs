//! Slice syntax, `x[start:stop:step]`. Every slice copies the selected
//! elements into a new value and returns `Result[_, AllocError]`. Bounds
//! follow Python: negative bounds count from the end, out-of-range bounds
//! clamp, and omitted bounds depend on the step's sign. See
//! book/src/design/language/04-expressions/slices.md.
use super::*;
use crate::bytes::BytesOp;
use crate::clist::ClistOp;
use crate::collection_opcodes::{SLICE_START, SLICE_STOP};

/// The positions `[start:stop:step]` selects from `len` elements, as the
/// runtime's `slice_positions` computes them. Tuples use it at compile time.
fn positions(len: usize, start: Option<i64>, stop: Option<i64>, step: i64) -> Vec<usize> {
    let len = len as i128;
    let step = step as i128;
    let forward = step > 0;
    let (low, high) = if forward { (0, len) } else { (-1, len - 1) };
    let adjust = |bound: i64| {
        let bound = bound as i128;
        if bound < 0 {
            (bound + len).max(low)
        } else {
            bound.min(high)
        }
    };
    let first = start.map_or(if forward { 0 } else { len - 1 }, adjust);
    let end = stop.map_or(if forward { len } else { -1 }, adjust);
    let mut selected = Vec::new();
    let mut at = first;
    while (forward && at < end) || (!forward && at > end) {
        selected.push(at as usize);
        at += step;
    }
    selected
}

/// The value of an integer literal bound, possibly negated.
pub(super) fn literal_bound(e: &Expr) -> Option<i64> {
    let (negative, inner) = match &ungroup(e).kind {
        Expression::Unary(sign, inner) if sign == "-" => (true, ungroup(inner)),
        _ => (false, ungroup(e)),
    };
    let Expression::Number(n) = &inner.kind else {
        return None;
    };
    let digits = n.replace('_', "");
    let value = digits.parse::<i128>().ok()?;
    i64::try_from(if negative { -value } else { value }).ok()
}

/// The component a tuple index names: a literal `k` or `-k` with `-0` as `0`,
/// where negative literals count from the end as in Python (issue #583).
/// Tuple indexing is resolved at compile time, so the index must be a literal.
pub(super) fn tuple_position(index: &Expr, len: usize) -> Result<usize> {
    let value = literal_bound(index).ok_or_else(|| {
        index
            .at
            .error("tuple index must be an integer literal, such as `t[0]` or `t[-1]`")
    })?;
    let position = if value < 0 {
        usize::try_from(value.unsigned_abs())
            .ok()
            .and_then(|back| len.checked_sub(back))
    } else {
        usize::try_from(value).ok().filter(|&i| i < len)
    };
    position.ok_or_else(|| {
        let valid = match len {
            0 => "no index is valid".to_owned(),
            _ => format!("valid indices are 0 to {} and -1 to -{len}", len - 1),
        };
        index.at.error(format!(
            "tuple index {value} is out of range for a tuple of length {len}; {valid}"
        ))
    })
}

fn zero_step(bounds: &SliceBounds) -> bool {
    bounds
        .step
        .as_ref()
        .is_some_and(|step| literal_bound(step) == Some(0))
}

impl Lower<'_> {
    pub(super) fn slice(&mut self, e: &Expr, expected: Type, ops: &mut Vec<Op>) -> Result<Ty> {
        let Expression::Slice(base, bounds) = &e.kind else {
            unreachable!()
        };
        if let Some(step) = bounds.step.as_ref().filter(|_| zero_step(bounds)) {
            return Err(step.at.error("slice step cannot be zero"));
        }
        let ty = self.slice_value(e, base, bounds, ops)?;
        // A slice is never its own payload; name the `Result` as collection
        // literals do.
        if let (Some(expected), Ty::Enum(result)) = (&expected, &ty)
            && result.is_result()
            && *expected == result.get().variants[0].fields[0]
        {
            return Err(e.at.error(format!(
                "slice returns {ty}; use `?` to propagate allocation failure"
            )));
        }
        Ok(ty)
    }

    fn slice_value(
        &mut self,
        e: &Expr,
        base: &Expr,
        bounds: &SliceBounds,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let alloc = crate::sum::alloc_error;
        if self.is_text_view(base) {
            let (_, loan) = self.view_argument(base, false, true, ops)?;
            let output = crate::sum::result(Ty::Str, alloc());
            let (operation, reads) =
                if bounds.start.is_none() && bounds.stop.is_none() && bounds.step.is_none() {
                    (
                        CollectionOp::TextView(crate::text::TextViewOp::Copy),
                        vec![],
                    )
                } else {
                    let reads = self.slice_operands(bounds, ops)?;
                    self.mark(&e.at, ops);
                    (
                        crate::text::TextViewOp::apply(CollectionOp::TextSlice),
                        reads,
                    )
                };
            self.emit_factory(operation, &output, &e.at, ops)?;
            Self::end_reads(reads, ops);
            Self::end_reads(vec![loan], ops);
            return Ok(output);
        }
        if let Some(ref view @ Ty::View(ref element, _)) = self.list_view_type(base) {
            return self.view_slice(e, base, bounds, view, element, ops);
        }
        if let Some(ty @ Ty::Clist(_)) = self.place_type(base) {
            // Copying rows exposes every field, as `copy_row` does.
            self.check_clist_access(&ty, &base.at)?;
            let (_, loan) = self.borrow(base, false, ops)?;
            let reads = self.slice_operands(bounds, ops)?;
            self.mark(&e.at, ops);
            let output = crate::sum::result(ty.clone(), alloc());
            self.emit_factory(CollectionOp::Clist(ClistOp::Slice(ty)), &output, &e.at, ops)?;
            Self::end_reads(reads, ops);
            Self::end_reads(vec![loan], ops);
            return Ok(output);
        }
        if self
            .place_type(base)
            .is_some_and(|ty| matches!(&ty, Ty::Enum(t) if t.tuple()))
        {
            return self.tuple_slice(base, bounds, ops);
        }
        let (ty, loans) = self.observe(base, ops)?;
        if let Ty::Enum(t) = &ty
            && t.tuple()
        {
            // Hold the temporary so each selected component reads the same
            // tuple.
            let slot = self.slot(ty.clone(), &base.at)?;
            ops.push(Op::StoreLocal(slot));
            if ty.managed() {
                self.expression_temps.push(slot);
            }
            let held = format!("$sliced{slot}");
            self.bind(
                held.clone(),
                Local {
                    slot,
                    ty: ty.clone(),
                    mutable: false,
                },
            );
            let held = Expr {
                at: base.at.clone(),
                kind: Expression::Name(held),
            };
            let out = self.tuple_slice(&held, bounds, ops)?;
            Self::end_reads(loans, ops);
            return Ok(out);
        }
        let (operation, result) = match &ty {
            Ty::List(element) => {
                self.check_slice_element(&ty, element, &base.at)?;
                (CollectionOp::ListSlice(ty.clone()), ty.clone())
            }
            Ty::Str => (CollectionOp::TextSlice, Ty::Str),
            Ty::ByteStr => (
                CollectionOp::Bytes(BytesOp::SliceLiteral),
                self.bytes_class(&e.at)?,
            ),
            Ty::Clist(_) => {
                return Err(base
                    .at
                    .error("slice a named clist; bind this clist to a name first"));
            }
            _ => match byte_buffers::byte_buffer(&ty) {
                Some(class) => {
                    ops.push(Op::Class(crate::record::ClassOp::Field(class, 0)));
                    (CollectionOp::Bytes(BytesOp::Slice), ty.clone())
                }
                None => return Err(base.at.error(unsliceable(&ty))),
            },
        };
        let reads = self.slice_operands(bounds, ops)?;
        self.mark(&e.at, ops);
        let view_list = ty.is_view_list();
        let output = operation.signature().1;
        self.emit_factory(operation, &output, &e.at, ops)?;
        Self::end_reads(reads, ops);
        Self::end_reads(loans.clone(), ops);
        if view_list {
            self.view_list_origin(base, &loans, &e.at, ops)?;
        }
        if let Some(class) = byte_buffers::byte_buffer(&result) {
            return self.wrap_bytes_slice(&class, output, &e.at, ops);
        }
        Ok(output)
    }

    /// Construct the public Bytes in its declaring module; its storage field is private.
    pub(super) fn wrap_bytes_slice(
        &mut self,
        class: &crate::nominal::Nominal<crate::record::ClassType>,
        output: Ty,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let declared = self
            .aliases
            .class_declaration(&class.name)
            .ok_or_else(|| at.error("`std.bytes.Bytes` is missing"))?;
        Ok(self
            .rewrap(class, &declared, Some(output), ops)?
            .expect("a rewrapped slice result"))
    }

    /// A byte view can borrow either a list or a Bytes buffer. Selecting a
    /// different destination allocator does not resolve that ambiguity.
    pub(super) fn check_view_slice(
        at: &Token,
        bounds: &SliceBounds,
        view: &Ty,
        element: &Ty,
    ) -> Result<()> {
        if let Some(step) = &bounds.step {
            return Err(step.at.error(
                "a slice view selects adjacent elements, so its copying slice takes no step; copy every k-th element from the owner with `xs[a:b:k]?`",
            ));
        }
        if *element == Ty::U8 {
            return Err(at.error(format!(
                "a copying slice of {view} could be a `list[u8]` or a `Bytes` buffer; write `list(&v[a:b])?` for a list, or `extend` an empty `Bytes` with `&v[a:b]`"
            )));
        }
        Ok(())
    }

    /// `v[a:b]?` of a list view copies the elements of `&v[a:b]`, as
    /// `list(&v[a:b])?` would (issue #866).
    fn view_slice(
        &mut self,
        e: &Expr,
        base: &Expr,
        bounds: &SliceBounds,
        view: &Ty,
        element: &Ty,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        Self::check_view_slice(&e.at, bounds, view, element)?;
        let selected = Expr {
            at: e.at.clone(),
            kind: Expression::Unary(
                "&".into(),
                Box::new(Expr {
                    at: e.at.clone(),
                    kind: Expression::Slice(Box::new(base.clone()), Box::new(bounds.clone())),
                }),
            ),
        };
        self.view_copy(&selected, element, &e.at, ops)
    }

    /// `std.bytes.Bytes`, which a `bytes` slice produces. The loader adds
    /// `std.bytes` to a program that might need it; see `Loader::slice_bytes`.
    pub(super) fn bytes_class(&self, at: &Token) -> Result<Ty> {
        TypeRef {
            concrete: None,
            metadata: None,
            at: at.clone(),
            name: Some(byte_buffers::BYTES_CLASS.into()),
            args: Vec::new(),
        }
        .resolve(self.aliases)?
        .filter(|ty| byte_buffers::byte_buffer(ty).is_some())
        .ok_or_else(|| at.error("a `bytes` slice needs `std.bytes`, which is missing"))
    }

    /// Selected list elements are duplicated as `copy()` would, and `Shared`
    /// owners as `share()` would.
    pub(super) fn check_slice_element(&self, list: &Ty, element: &Ty, at: &Token) -> Result<()> {
        let Some(reason) = Self::uncopyable_element(element, at)? else {
            return Ok(());
        };
        Err(at.error(format!(
            "slicing {list} copies each element, and {reason}; transfer elements out of an owned temporary with `.slice(start, stop)`, or build a new list from explicit copies"
        )))
    }

    /// Why a copying slice cannot duplicate `element`, which it copies as
    /// `copy()` does, or a `Shared` owner as `share()` does; `None` when it
    /// can.
    pub(super) fn uncopyable_element(element: &Ty, at: &Token) -> Result<Option<String>> {
        if matches!(element, Ty::Shared(_)) || element.shared_list_element() {
            return Ok(None);
        }
        let facts = element.copy_facts();
        Ok(Some(if facts.recursive {
            format!("{element} is recursive data, which copy() does not copy")
        } else if !facts.copyable {
            format!("{element} cannot be copied")
        } else if element.layout_depth() >= 64 {
            return Err(at.error("type nesting exceeds the implementation limit of 64"));
        } else {
            return Ok(None);
        }))
    }

    /// Push start, stop, step and the flags saying which bounds were written,
    /// in that order. An omitted bound pushes a placeholder the flags mark.
    fn slice_operands(&mut self, bounds: &SliceBounds, ops: &mut Vec<Op>) -> Result<Vec<usize>> {
        let mut reads = Vec::new();
        let mut flags = 0;
        for (bound, flag) in [(&bounds.start, SLICE_START), (&bounds.stop, SLICE_STOP)] {
            let Some(bound) = bound else {
                ops.push(Op::PushInt(Value::I64(0)));
                continue;
            };
            let (got, bound_reads) = self.observe_expected(bound, Some(Ty::I64), ops)?;
            self.same(Some(got), Some(Ty::I64), &bound.at)?;
            reads.extend(bound_reads);
            flags |= flag;
        }
        match &bounds.step {
            Some(step) => self.nonzero_step("slice", step, ops)?,
            None => ops.push(Op::PushInt(Value::I64(1))),
        }
        ops.push(Op::PushInt(Value::I64(flags)));
        Ok(reads)
    }

    /// A tuple slice selects components at compile time, so its bounds are
    /// literals, and allocates nothing, so it returns the selected tuple, or
    /// `()` when it selects nothing, without a `Result`. `base` is a tuple
    /// place.
    fn tuple_slice(&mut self, base: &Expr, bounds: &SliceBounds, ops: &mut Vec<Op>) -> Result<Ty> {
        let Some(Ty::Enum(t)) = self.place_type(base) else {
            unreachable!("a tuple place")
        };
        let literal = |bound: &Option<Expr>| -> Result<Option<i64>> {
            bound
                .as_ref()
                .map(|bound| {
                    literal_bound(bound).ok_or_else(|| {
                        bound.at.error(
                            "tuple slice bounds must be integer literals; the result type depends on them",
                        )
                    })
                })
                .transpose()
        };
        let (start, stop) = (literal(&bounds.start)?, literal(&bounds.stop)?);
        let step = literal(&bounds.step)?.unwrap_or(1);
        let fields = t.get().variants[0].fields.clone();
        let selected = positions(fields.len(), start, stop, step);
        if let Some(&affine) = selected.iter().find(|&&i| fields[i].affine()) {
            return Err(base.at.error(format!(
                "tuple slices of affine components are not supported yet; component {affine} is {}, so unpack the tuple and copy the components",
                fields[affine]
            )));
        }
        let mut types = Vec::new();
        for i in selected {
            let component = Expr {
                at: base.at.clone(),
                kind: Expression::Index(
                    Box::new(base.clone()),
                    Box::new(Expr {
                        at: base.at.clone(),
                        kind: Expression::Number(i.to_string()),
                    }),
                ),
            };
            types.push(self.index(&component, ops)?);
        }
        if types.is_empty() {
            ops.push(Op::PushUnit);
            return Ok(Ty::Unit);
        }
        let tuple = crate::sum::tuple(types);
        let Ty::Enum(nominal) = &tuple else {
            unreachable!()
        };
        ops.push(Op::Enum(crate::sum::EnumOp::New(nominal.clone(), 0)));
        Ok(tuple)
    }
}

fn unsliceable(ty: &Ty) -> String {
    match ty {
        Ty::Dict(..) => "dict does not support slicing".into(),
        Ty::View(..) => "a copying slice of a view needs the view by name; bind it, `v = &xs[a:b]`, then copy with `v[c:d]?`, or take a narrower view, `&v[c:d]`".into(),
        Ty::Shared(_) => {
            format!("{ty} does not support slicing; index the handle, or copy its contents first")
        }
        // A copying slice would need an allocator; `Bytes` slices before here.
        _ if super::storage::storage_class(ty).is_some() => format!(
            "{ty} does not support a copying slice; take a view, `&xs[a:b]`, or copy the whole value with `copy(xs)?`"
        ),
        _ => format!(
            "{ty} does not support slicing; slice a list, str, Bytes, bytes, tuple, or clist"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::positions;

    #[test]
    fn positions_follow_python() {
        let len = 5;
        assert_eq!(positions(len, None, None, 1), [0, 1, 2, 3, 4]);
        assert_eq!(positions(len, Some(1), Some(3), 1), [1, 2]);
        assert_eq!(positions(len, Some(-2), None, 1), [3, 4]);
        assert_eq!(positions(len, None, None, -1), [4, 3, 2, 1, 0]);
        assert_eq!(positions(len, None, None, 2), [0, 2, 4]);
        assert_eq!(positions(len, Some(10), None, -2), [4, 2, 0]);
        assert_eq!(positions(len, Some(-10), Some(10), 1), [0, 1, 2, 3, 4]);
        assert_eq!(positions(len, Some(3), Some(1), 1), [] as [usize; 0]);
        assert_eq!(positions(0, None, None, -1), [] as [usize; 0]);
    }
}
