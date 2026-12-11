//! Standard-library `@storage` classes: a class whose field 0 holds its
//! elements, such as `std.bytes.Bytes` (`ByteStorage`) and the fixed
//! collections of `std.alloc` (`list[T]`, `set[T]`, `dict[K, V]` or `Bytes`).
//! Indexing, membership, iteration, views and printing of such a value reach
//! its storage, while the class's methods keep their own contracts (a fixed
//! capacity, for example).
//!
//! One marker replaces a set of name checks: before it, each such operation
//! tested for `std.bytes.Bytes` by name. A class backed by a builtin
//! collection or by `Bytes` is projected to its field at the expression level
//! (`xs[i]` lowers as `xs._items[i]`), so that storage's lowering, loans and
//! checks apply unchanged. `Bytes` keeps its own lowering, because its
//! storage is not a collection. The annotation is std-only:
//! user code has no index or iteration hooks
//! (book/src/design/language/03-types/classes.md).
use super::*;
use crate::nominal::Nominal;
use crate::record::ClassType;

/// The `@storage` class of a value type.
pub(super) fn storage_class(ty: &Ty) -> Option<Nominal<ClassType>> {
    match ty {
        Ty::Class(class) if class.get().storage => Some(class.clone()),
        _ => None,
    }
}

/// The `@storage` class of `ty` when its storage is a list, set, dictionary
/// or byte buffer, which operations reach through [`field`].
pub(super) fn projected_storage(ty: &Ty) -> Option<Nominal<ClassType>> {
    storage_class(ty).filter(|class| match class.get().fields.first() {
        Some((_, Ty::List(_) | Ty::Dict(..) | Ty::Set(_) | Ty::Slots(..))) => true,
        Some((_, field)) => super::byte_buffers::byte_buffer(field).is_some(),
        None => false,
    })
}

/// Whether `ty` is a `@storage` value whose storage is a `__Slots` store, as
/// for `StaticList`. The store has no operations of its own beyond a slice
/// view, so comparisons and membership read that view.
pub(super) fn slot_storage(ty: &Ty) -> bool {
    storage_class(ty).is_some_and(|class| {
        matches!(class.get().fields.first(), Some((_, Ty::Slots(..)))) && static_keyed(ty).is_none()
    })
}

/// `e` without a leading `&` or `&mut`.
pub(super) fn unborrowed(e: &Expr) -> &Expr {
    match &ungroup(e).kind {
        Expression::Unary(op, inner) if op == "&" || op == "&mut" => inner,
        _ => e,
    }
}

/// A literal operand keeps its place in the expression, so it still takes
/// the expected type of the other operand.
pub(super) fn literal(e: &Expr) -> bool {
    matches!(
        &ungroup(e).kind,
        Expression::Number(_)
            | Expression::Decimal(_)
            | Expression::Text(_)
            | Expression::Bytes(_)
            | Expression::Bool(_)
    )
}

/// A `StaticSet` or `StaticDict` of `std.alloc`: a `@storage` class whose
/// rows live in `__Slots` stores beside a bucket index. Its row order is not
/// a sequence the language promises, so it has no slice view; membership,
/// `d[k]` and iteration call its private methods or read its stores instead.
pub(super) fn static_keyed(ty: &Ty) -> Option<Nominal<ClassType>> {
    storage_class(ty).filter(|class| {
        let class = class.get();
        matches!(class.fields.first(), Some((_, Ty::Slots(..)))) && class.fields.len() > 1
    })
}

/// Whether `class` is `std.alloc.StaticDict`, matched by name as the
/// runtime descriptor's `keyed_code` does; `std` names only the embedded
/// standard library.
fn static_dict(class: &ClassType) -> bool {
    let name = class.name.as_str();
    name.split_once('[').map_or(name, |(base, _)| base) == "std.alloc.StaticDict"
}

/// The borrow a static dictionary's value view takes for receiver `base`:
/// exclusive only when written `(&mut d)`, as for `dict.values()`.
fn receiver_op(base: &Expr) -> &'static str {
    match &ungroup(base).kind {
        Expression::Unary(op, _) if op == "&mut" => "&mut",
        _ => "&",
    }
}

/// Whether `ty` is a `@storage` value with ordered elements, which a slice
/// view (`&[T]` or `&[u8]`) can borrow: `Bytes`, or a class projected to a
/// list or byte buffer. A set or dictionary has no positions to view.
pub(super) fn sequence_storage(ty: &Ty) -> bool {
    if static_keyed(ty).is_some() {
        return false;
    }
    storage_class(ty).is_some_and(|class| match class.get().fields.first() {
        Some((_, Ty::List(_) | Ty::ByteStorage | Ty::Slots(..))) => true,
        Some((_, field)) => super::byte_buffers::byte_buffer(field).is_some(),
        None => false,
    })
}

/// Whether `ty` is a `@storage` value projected to a set or dictionary.
pub(super) fn keyed_storage(ty: &Ty) -> bool {
    storage_class(ty).is_some_and(|class| {
        matches!(
            class.get().fields.first(),
            Some((_, Ty::Dict(..) | Ty::Set(_)))
        )
    })
}

/// Whether `ty` holds a projected `@storage` value, which a structural copy
/// cannot reproduce; used only to explain a rejected copy.
pub(super) fn holds_projected_storage(ty: &Ty, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    if projected_storage(ty).is_some() {
        return true;
    }
    let inner = |t: &Ty| holds_projected_storage(t, depth + 1);
    match ty {
        Ty::List(t) | Ty::Set(t) | Ty::Box(t) | Ty::Array(t, _) | Ty::Slots(t, _) => inner(t),
        Ty::Dict(k, v) => inner(k) || inner(v),
        Ty::Class(class) => class
            .try_get()
            .is_some_and(|c| c.fields.iter().any(|(_, t)| inner(t))),
        Ty::Enum(sum) => sum
            .try_get()
            .is_some_and(|s| s.variants.iter().any(|v| v.fields.iter().any(inner))),
        _ => false,
    }
}

/// Builtin set and dictionary methods that a fixed set or dictionary forwards
/// to its storage. Each reads it, lends from it or only removes members, so
/// none can exceed the capacity; the class defines the growing methods and
/// those that protocols name.
const FORWARDED: &[&str] = &[
    "union",
    "intersection",
    "difference",
    "symmetric_difference",
    "issubset",
    "issuperset",
    "isdisjoint",
    "intersection_update",
    "difference_update",
    "keys",
    "values",
    "items",
    "keys_snapshot",
    "values_snapshot",
];

/// Set methods whose argument may be another set: a fixed set passed there
/// is read as its storage.
const SET_ARGUMENTS: &[&str] = &[
    "union",
    "intersection",
    "difference",
    "symmetric_difference",
    "issubset",
    "issuperset",
    "isdisjoint",
    "intersection_update",
    "difference_update",
];

/// `base.<storage field>`, readable outside the declaring module.
pub(super) fn field(base: &Expr, class: &ClassType) -> Expr {
    Expr {
        at: base.at.clone(),
        kind: Expression::Member(
            Box::new(base.clone()),
            class.fields[0].0.clone(),
            MemberSite::Storage,
        ),
    }
}

impl Lower<'_> {
    /// The storage field of `base` when it is a projected `@storage` value,
    /// owned, boxed or referenced.
    pub(super) fn storage_field(&self, base: &Expr) -> Option<Expr> {
        let ty = self
            .place_type(base)
            .or_else(|| self.expression_type_hint(base))
            .map(classes::unbox)?;
        let ty = ty.referent_or_self();
        // Slot storage has no view without a named owner; a temporary is
        // named once it has been evaluated (see [`Self::name_observed`]).
        if static_keyed(&ty).is_some() || slot_storage(&ty) && self.place_type(base).is_none() {
            return None;
        }
        let class = projected_storage(&ty)?;
        Some(field(base, &class.get()))
    }

    /// The static set or dictionary that `e`, `&e` or `&mut e` names, with
    /// the place itself.
    fn static_place<'e>(&self, e: &'e Expr) -> Option<(&'e Expr, Nominal<ClassType>)> {
        let place = match &ungroup(e).kind {
            Expression::Unary(op, inner) if op == "&" || op == "&mut" => &**inner,
            _ => e,
        };
        let ty = self.place_type(place).map(classes::unbox)?;
        Some((place, static_keyed(&ty.referent_or_self())?))
    }

    /// `e` as a shared reference: `&e`, unless it already is one.
    fn borrowed_argument(&self, e: &Expr) -> Expr {
        let reference = match &ungroup(e).kind {
            Expression::Unary(op, _) if op == "&" => true,
            _ => {
                self.reference_binding(e)
                    || matches!(
                        self.place_type(e).or_else(|| self.expression_type_hint(e)),
                        Some(Ty::Ref(..))
                    )
            }
        };
        if reference {
            return e.clone();
        }
        Expr {
            at: e.at.clone(),
            kind: Expression::Unary("&".into(), Box::new(e.clone())),
        }
    }

    /// A call of the private method `name` of a static collection.
    fn static_call(class: &ClassType, name: &str, args: Vec<Expr>, at: &Token) -> Expr {
        Expr {
            at: at.clone(),
            kind: Expression::Call(crate::record::method(&class.name, name), args),
        }
    }

    /// Store `index` of static collection `place`, readable outside std.
    fn static_store(place: &Expr, class: &ClassType, index: usize) -> Expr {
        Expr {
            at: place.at.clone(),
            kind: Expression::Member(
                Box::new(place.clone()),
                class.fields[index].0.clone(),
                MemberSite::Storage,
            ),
        }
    }

    /// `&place.<store>[:]`, a shared or exclusive view of a store's rows.
    fn store_view(place: &Expr, class: &ClassType, index: usize, op: &str) -> Expr {
        let whole = Expr {
            at: place.at.clone(),
            kind: Expression::Slice(
                Box::new(Self::static_store(place, class, index)),
                Box::new(SliceBounds {
                    start: None,
                    stop: None,
                    step: None,
                }),
            ),
        };
        Expr {
            at: place.at.clone(),
            kind: Expression::Unary(op.into(), Box::new(whole)),
        }
    }

    /// `x in s` or `k in d` on a static set or dictionary, as a call of its
    /// private `_contains`; `not in` negates it.
    pub(super) fn static_membership(
        &self,
        op: &str,
        left: &Expr,
        right: &Expr,
        at: &Token,
    ) -> Option<Expr> {
        let (place, class) = self.static_place(right)?;
        let receiver = self.borrowed_argument(place);
        let call = Self::static_call(
            &class.get(),
            "_contains",
            vec![receiver, self.borrowed_argument(left)],
            at,
        );
        if op == "in" {
            return Some(call);
        }
        Some(Expr {
            at: at.clone(),
            kind: Expression::Unary("not".into(), Box::new(call)),
        })
    }

    /// Rejects `==` or `!=` between a static set or dictionary and a value of
    /// another type, such as one of another capacity. Equal types compare as
    /// sets and dictionaries do, ignoring row order.
    pub(super) fn check_static_comparison(&self, left: &Expr, right: &Expr) -> Result<()> {
        let ty = |e: &Expr| {
            self.place_type(e)
                .or_else(|| self.expression_type_hint(e))
                .map(|ty| classes::unbox(ty).referent_or_self())
        };
        match (ty(left), ty(right)) {
            (Some(a), Some(b))
                if a != b && (static_keyed(&a).is_some() || static_keyed(&b).is_some()) =>
            {
                Err(right.at.error(format!("expected {a}, got {b}")))
            }
            _ => Ok(()),
        }
    }

    /// `d.keys()` and `d.values()` of a static dictionary as views of its
    /// stores. `d.items()` is a loop source only; see [`Self::static_items`].
    /// As for `dict`, only an explicit `(&mut d)` receiver lends values
    /// exclusively; keys stay shared.
    pub(super) fn static_view_method(
        &self,
        base: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Result<Option<Expr>> {
        let Some((place, class)) = self.static_place(base) else {
            return Ok(None);
        };
        let class = class.get();
        let dict = static_dict(&class);
        let index = match name {
            "keys" if dict && args.is_empty() => 0,
            "values" if dict && args.is_empty() => 1,
            "items" if dict && args.is_empty() => {
                return Err(base.at.error(
                    "a StaticDict's items() is supported as a for-loop source; elsewhere use keys() and values(), whose rows correspond",
                ));
            }
            _ => return Ok(None),
        };
        let op = if index == 1 { receiver_op(base) } else { "&" };
        Ok(Some(Self::store_view(place, &class, index, op)))
    }

    /// An operand of `==`, `in` or a forwarded method projected to its
    /// storage, keeping an explicit borrow: `&xs` becomes `&xs._items`.
    pub(super) fn storage_operand(&self, e: &Expr) -> Option<Expr> {
        if let Some(view) = self.slot_operand(e) {
            return Some(view);
        }
        if let Expression::Unary(op, inner) = &ungroup(e).kind
            && (op == "&" || op == "&mut")
        {
            let items = self.storage_field(inner)?;
            return Some(Expr {
                at: e.at.clone(),
                kind: Expression::Unary(op.clone(), Box::new(items)),
            });
        }
        self.storage_field(e)
    }

    /// Names an operand that `observe` left on the stack, so a static
    /// collection's storage can be read through a view or a private method,
    /// which need a named owner. The operand is evaluated once, and the
    /// caller decides from its checked type `ty` whether to call this.
    /// `end` is the length of `ops` just after the operand was observed; any
    /// later operations have since taken their own values off the stack.
    ///
    /// - A place or literal is used as written: the observed value is
    ///   discarded and its loans are returned, to be ended after the
    ///   operation, so `a == bump(&mut a)` still conflicts as for `list`.
    ///   With `copy`, a copyable place is read now instead, as `n in
    ///   f(&mut n)` reads `n` before the call.
    /// - An owned temporary moves into a full-expression local, dropped at
    ///   the end of the statement.
    /// - A value read through a reference, such as `first(&xs)`, is named as
    ///   that reference, keeping its origin.
    ///
    /// `None` leaves the stack unchanged: the value has loans but was not
    /// read through a reference.
    pub(super) fn name_observed(
        &mut self,
        e: &Expr,
        (ty, loans): (Ty, Vec<usize>),
        end: usize,
        copy: bool,
        ops: &mut Vec<Op>,
    ) -> Result<Option<(Expr, Vec<usize>)>> {
        let inner = unborrowed(e);
        let literal = literal(e);
        if self.place_type(inner).is_some() || literal {
            if copy && !literal && std::ptr::eq(inner, e) && !ty.affine() && loans.is_empty() {
                let slot = self.slot(ty.clone(), &e.at)?;
                ops.push(Op::StoreLocal(slot));
                return Ok(Some((self.held_name(slot, ty, &e.at), vec![])));
            }
            ops.push(Op::Drop);
            return Ok(Some((e.clone(), loans)));
        }
        if loans.is_empty() {
            // `observe` already saved a temporary with a destructor: take
            // back its reload rather than owning the value twice.
            if let [.., Op::StoreLocal(a), Op::LoadLocal(b)] = &ops[..end]
                && a == b
                && self.expression_temps.contains(a)
            {
                let slot = *a;
                ops.remove(end - 1);
                return Ok(Some((self.held_name(slot, ty, &e.at), vec![])));
            }
            let slot = self.slot(ty.clone(), &e.at)?;
            ops.push(Op::StoreLocal(slot));
            self.expression_temps.push(slot);
            return Ok(Some((self.held_name(slot, ty, &e.at), vec![])));
        }
        if let [loan] = loans[..]
            && matches!(ops[..end].last(), Some(Op::ReadRef(_)))
        {
            ops.remove(end - 1);
            let ty = Ty::Ref(Arc::new(ty), false);
            let slot = self.slot(ty.clone(), &e.at)?;
            ops.push(Op::StoreLocal(slot));
            let name = self.held_name(slot, ty, &e.at);
            self.bind_reference(slot, loan, false, ops);
            return Ok(Some((name, vec![])));
        }
        Ok(None)
    }

    /// `xs == f()` with a slot-backed place `xs` and an operand that is not
    /// a place: `xs` is borrowed first, as evaluating it would, and the
    /// loan stays live past the comparison; `f()` is then evaluated once and
    /// named. `None` leaves other operands to the general lowering.
    pub(super) fn slot_place_comparison(
        &mut self,
        e: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Type>> {
        let Expression::Binary(op, left, right) = &e.kind else {
            unreachable!("slot_place_comparison lowers binary nodes")
        };
        let Some((place, _)) = self.slot_place(left) else {
            return Ok(None);
        };
        if self.place_type(unborrowed(right)).is_some() || literal(right) {
            return Ok(None);
        }
        let (_, guard) = self.borrow(place, false, ops)?;
        ops.push(Op::Drop);
        let (b, loans) = self.observe(right, ops)?;
        let Some((right, mut reads)) =
            self.name_observed(right, (b.clone(), loans), ops.len(), false, ops)?
        else {
            return Err(right.at.error(format!(
                "expected {}, got {b}",
                self.place_type(place)
                    .map(classes::unbox)
                    .unwrap()
                    .referent_or_self()
            )));
        };
        let named = Expr {
            at: e.at.clone(),
            kind: Expression::Binary(op.clone(), left.clone(), Box::new(right)),
        };
        let result = self.binary_expression(&named, ops)?;
        reads.push(guard);
        Self::end_reads(reads, ops);
        Ok(Some(result))
    }

    /// `f() == g()` where `f()` evaluated to the slot-backed value of type
    /// `ty` with `loans`, now on the stack: names it, then evaluates and
    /// names `g()` unless it is a place or literal, and compares the views.
    /// `None` leaves the stack unchanged for the general lowering: a place
    /// on the left, or a value that cannot be named.
    pub(super) fn slot_temporary_comparison(
        &mut self,
        e: &Expr,
        ty: &Ty,
        loans: &[usize],
        ops: &mut Vec<Op>,
    ) -> Result<Option<Type>> {
        let Expression::Binary(op, left, right) = &e.kind else {
            unreachable!("slot_temporary_comparison lowers binary nodes")
        };
        if self.place_type(unborrowed(left)).is_some() {
            return Ok(None);
        }
        let Some((left, mut reads)) =
            self.name_observed(left, (ty.clone(), loans.to_vec()), ops.len(), false, ops)?
        else {
            return Ok(None);
        };
        let right = if self.place_type(unborrowed(right)).is_some() || literal(right) {
            (**right).clone()
        } else {
            let (b, loans) = self.observe(right, ops)?;
            let Some((right, more)) =
                self.name_observed(right, (b.clone(), loans), ops.len(), false, ops)?
            else {
                return Err(right.at.error(format!("expected {ty}, got {b}")));
            };
            reads.extend(more);
            right
        };
        let named = Expr {
            at: e.at.clone(),
            kind: Expression::Binary(op.clone(), Box::new(left), Box::new(right)),
        };
        let result = self.binary_expression(&named, ops)?;
        Self::end_reads(reads, ops);
        Ok(Some(result))
    }

    /// `x in f()` where `f()` evaluated to a static collection: both
    /// operands, now on the stack, are named, and the membership test reads
    /// the named collection. `None` leaves the stack unchanged for the
    /// general lowering.
    pub(super) fn static_temporary_membership(
        &mut self,
        e: &Expr,
        (a, left_loans, left_end): (Ty, &[usize], usize),
        (b, right_loans): (Ty, &[usize]),
        ops: &mut Vec<Op>,
    ) -> Result<Option<Type>> {
        let Expression::Binary(op, left, right) = &e.kind else {
            unreachable!("static_temporary_membership lowers binary nodes")
        };
        let collection = classes::unbox(b.clone()).referent_or_self();
        if !(slot_storage(&collection) || static_keyed(&collection).is_some())
            || self.place_type(unborrowed(right)).is_some()
        {
            return Ok(None);
        }
        let Some((right, mut reads)) =
            self.name_observed(right, (b, right_loans.to_vec()), ops.len(), false, ops)?
        else {
            return Ok(None);
        };
        let Some((left, more)) =
            self.name_observed(left, (a, left_loans.to_vec()), left_end, true, ops)?
        else {
            return Err(left
                .at
                .error(format!("`{op}` cannot hold this operand while it searches a temporary {collection}; bind it to a name first")));
        };
        reads.extend(more);
        let named = Expr {
            at: e.at.clone(),
            kind: Expression::Binary(op.clone(), Box::new(left), Box::new(right)),
        };
        let result = self.membership_expression(&named, ops)?;
        Self::end_reads(reads, ops);
        Ok(Some(result))
    }

    /// `base[i]` where `base`, not a place, evaluated to a static
    /// collection of type `ty` with `loans`, now on the stack: names it and
    /// indexes the name. `None` leaves the stack unchanged.
    pub(super) fn static_temporary_base(
        &mut self,
        base: &Expr,
        ty: &Ty,
        loans: &[usize],
        ops: &mut Vec<Op>,
    ) -> Result<Option<(Expr, Vec<usize>)>> {
        let collection = classes::unbox(ty.clone()).referent_or_self();
        if !(slot_storage(&collection) || static_keyed(&collection).is_some())
            || self.place_type(unborrowed(base)).is_some()
        {
            return Ok(None);
        }
        self.name_observed(base, (ty.clone(), loans.to_vec()), ops.len(), false, ops)
    }

    fn held_name(&mut self, slot: u8, ty: Ty, at: &Token) -> Expr {
        let name = format!("$held{slot}");
        self.bind(
            name.clone(),
            Local {
                slot,
                ty,
                mutable: false,
            },
        );
        Expr {
            at: at.clone(),
            kind: Expression::Name(name),
        }
    }

    /// The type of a slot-backed operand `e`, `&base` or `&mut base`, with
    /// its place. A temporary is not one: its view needs a named owner, so
    /// it is evaluated first and then named (see [`Self::name_observed`]).
    fn slot_place<'e>(&self, e: &'e Expr) -> Option<(&'e Expr, Ty)> {
        let place = match &ungroup(e).kind {
            Expression::Unary(op, inner) if op == "&" || op == "&mut" => &**inner,
            _ => e,
        };
        let ty = self
            .place_type(place)
            .map(classes::unbox)?
            .referent_or_self();
        slot_storage(&ty).then_some((place, ty))
    }

    /// Rejects `==` or `!=` between a static collection and a value of
    /// another type. The capacity is part of the type, as an array's length
    /// is, so `StaticList[i64, 3]` and `StaticList[i64, 4]` do not compare.
    pub(super) fn check_slot_comparison(&self, left: &Expr, right: &Expr) -> Result<()> {
        let (l, r) = (self.slot_place(left), self.slot_place(right));
        if l.is_none() && r.is_none() {
            return Ok(());
        }
        let ty = |e: &Expr, slot: Option<(&Expr, Ty)>| {
            slot.map(|(_, ty)| ty).or_else(|| {
                self.place_type(e)
                    .or_else(|| self.expression_type_hint(e))
                    .map(|ty| classes::unbox(ty).referent_or_self())
            })
        };
        match (ty(left, l), ty(right, r)) {
            (Some(a), Some(b)) if a == b => Ok(()),
            (Some(a), Some(b)) => Err(right.at.error(format!("expected {a}, got {b}"))),
            _ => Ok(()),
        }
    }

    /// `&base._items[:]` for a slot-backed operand `e`, `&base` or `&mut base`.
    fn slot_operand(&self, e: &Expr) -> Option<Expr> {
        let (place, _) = self.slot_place(e)?;
        let items = self.storage_field(place)?;
        let whole = Expr {
            at: e.at.clone(),
            kind: Expression::Slice(
                Box::new(items),
                Box::new(SliceBounds {
                    start: None,
                    stop: None,
                    step: None,
                }),
            ),
        };
        Some(Expr {
            at: e.at.clone(),
            kind: Expression::Unary("&".into(), Box::new(whole)),
        })
    }

    /// The type of `e`, or of what it borrows, when that is a set- or
    /// dictionary-backed `@storage` value.
    fn keyed_operand(&self, e: &Expr) -> bool {
        let place = match &ungroup(e).kind {
            Expression::Unary(op, inner) if op == "&" || op == "&mut" => &**inner,
            _ => e,
        };
        self.place_type(place)
            .or_else(|| self.expression_type_hint(place))
            .map(classes::unbox)
            .is_some_and(|ty| keyed_storage(&ty.referent_or_self()))
    }

    /// `base.name(args)` forwarded to a fixed set's or dictionary's storage,
    /// with any fixed-set argument of a set method read as its storage too.
    /// `None` leaves the call as written.
    pub(super) fn forwarded_method(
        &self,
        base: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Option<(Expr, Vec<Expr>)> {
        let receiver = if FORWARDED.contains(&name) && self.keyed_operand(base) {
            self.storage_operand(base)
        } else {
            None
        };
        let mut projected = false;
        let args = args
            .iter()
            .map(|arg| {
                if SET_ARGUMENTS.contains(&name)
                    && self.keyed_operand(arg)
                    && let Some(storage) = self.storage_operand(arg)
                {
                    projected = true;
                    storage
                } else {
                    arg.clone()
                }
            })
            .collect();
        if receiver.is_none() && !projected {
            return None;
        }
        Some((receiver.unwrap_or_else(|| base.clone()), args))
    }

    /// A loop source over a fixed set or dictionary, read as its storage:
    /// `for x in &s`, `for k in &d` and `for k, v in d.items()` loop as over
    /// the builtin collection. An owned source is left as written, since its
    /// storage cannot move out of the class.
    pub(super) fn keyed_iterable(&self, iterable: &Expr) -> Option<Expr> {
        let e = ungroup(iterable);
        let (inner, op) = match &e.kind {
            Expression::Unary(op, inner) if op == "&" || op == "&mut" => (ungroup(inner), Some(op)),
            _ => (e, None),
        };
        if let Some(projected) = self.static_iterable(inner, op) {
            return Some(projected);
        }
        let mut field_of_reference = false;
        let projected = if let Expression::Method(base, name, args, pos) = &inner.kind {
            let (base, args) = self.forwarded_method(base, name, args)?;
            Expr {
                at: inner.at.clone(),
                kind: Expression::Method(Box::new(base), name.clone(), args, *pos),
            }
        } else if self.keyed_operand(inner)
            // `place_type` strips a reference binding's `Ty::Ref`, so check
            // the binding's declared type for `for k in r`.
            && (op.is_some()
                || self.reference_binding(inner)
                || matches!(self.place_type(inner), Some(Ty::Ref(..))))
        {
            field_of_reference = op.is_none();
            self.storage_field(inner)?
        } else {
            return None;
        };
        // A reference iterates by borrow, so its field is reborrowed rather
        // than read, which would move out of the referent.
        let op = match op {
            Some(op) => op.clone(),
            None if field_of_reference => "&".to_string(),
            None => return Some(projected),
        };
        Some(Expr {
            at: e.at.clone(),
            kind: Expression::Unary(op, Box::new(projected)),
        })
    }

    /// A loop source over a static set or dictionary: `&s`, `&d` or a
    /// reference to one iterates its member or key rows. Method sources are
    /// [`Self::static_view_method`]'s and [`Self::static_items`]'s.
    fn static_iterable(&self, inner: &Expr, op: Option<&String>) -> Option<Expr> {
        if matches!(inner.kind, Expression::Method(..)) {
            return None;
        }
        let (place, class) = self.static_place(inner)?;
        let borrowed = op.is_some()
            || self.reference_binding(inner)
            || matches!(self.place_type(inner), Some(Ty::Ref(..)));
        // Members and keys cannot change in place, so `&mut s` and `&mut d`
        // are left as written and rejected as for a builtin set or dict.
        (borrowed && op.is_none_or(|op| op == "&"))
            .then(|| Self::store_view(place, &class.get(), 0, "&"))
    }

    /// `d.items()` of a static dictionary as a loop source: `zip` of views of
    /// its key and value stores, whose rows correspond. `(&mut d).items()`
    /// lends the values exclusively, as for `dict`.
    pub(super) fn static_items(&self, iterable: &Expr) -> Option<Expr> {
        let Expression::Method(base, name, args, _) = &ungroup(iterable).kind else {
            return None;
        };
        let (place, class) = self.static_place(base)?;
        let class = class.get();
        if name != "items" || !args.is_empty() || !static_dict(&class) {
            return None;
        }
        Some(Expr {
            at: iterable.at.clone(),
            kind: Expression::Call(
                format!("{BUILTIN_CALL}zip"),
                vec![
                    Self::store_view(place, &class, 0, "&"),
                    Self::store_view(place, &class, 1, receiver_op(base)),
                ],
            ),
        })
    }

    /// Whether `e` is `d[k]` of a static dictionary.
    pub(super) fn static_dict_index(&self, e: &Expr) -> bool {
        matches!(&ungroup(e).kind, Expression::Index(base, _)
            if self.static_place(base).is_some_and(|(_, class)| static_dict(&class.get())))
    }

    /// `e` with a projected `@storage` base of an index or slice replaced by
    /// its storage. A static dictionary's `d[k]` reads its value store at the
    /// row its private `_row` finds; a missing key traps, as for `dict`.
    pub(super) fn storage_element(&self, e: &Expr) -> Option<Expr> {
        if let Expression::Index(base, key) = &ungroup(e).kind
            && let Some((place, class)) = self.static_place(base)
            && static_dict(&class.get())
        {
            let class = class.get();
            let row = Self::static_call(
                &class,
                "_row",
                vec![self.borrowed_argument(place), self.borrowed_argument(key)],
                &e.at,
            );
            return Some(Expr {
                at: e.at.clone(),
                kind: Expression::Index(
                    Box::new(Self::static_store(place, &class, 1)),
                    Box::new(row),
                ),
            });
        }
        let kind = match &ungroup(e).kind {
            Expression::Index(base, index) => {
                Expression::Index(Box::new(self.storage_field(base)?), index.clone())
            }
            Expression::Slice(base, bounds) => {
                Expression::Slice(Box::new(self.storage_field(base)?), bounds.clone())
            }
            _ => return None,
        };
        Some(Expr {
            at: e.at.clone(),
            kind,
        })
    }

    /// `copy(value)` of a projected `@storage` value. Its class's `_copy`
    /// method keeps the reserved capacity, which a structural copy would not;
    /// for that reason such classes are not structurally copyable, so they
    /// cannot be copied inside another value. `borrowed` means `value`
    /// already evaluates to a reference, as in `copy(&xs)` or `copy(r)`.
    pub(super) fn copy_storage(
        &mut self,
        value: &Expr,
        borrowed: bool,
        class: &Nominal<ClassType>,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        // Every store of a static collection is copied.
        for (_, field) in class.get().fields.iter().skip(1) {
            if let Ty::Slots(element, _) = field {
                Self::check_explicit_copy(element, at)?;
            }
        }
        match class.get().fields.first() {
            Some((_, Ty::List(element) | Ty::Set(element) | Ty::Slots(element, _))) => {
                Self::check_explicit_copy(element, at)?
            }
            Some((_, Ty::Dict(key, value))) => {
                Self::check_explicit_copy(key, at)?;
                Self::check_explicit_copy(value, at)?;
            }
            _ => {}
        }
        self.sync_data()?;
        let receiver = if borrowed {
            value.clone()
        } else {
            Expr {
                at: value.at.clone(),
                kind: Expression::Unary("&".into(), Box::new(value.clone())),
            }
        };
        self.call_named(
            &crate::record::method(&class.name, "_copy"),
            &[receiver],
            at,
            ops,
        )
    }
}
