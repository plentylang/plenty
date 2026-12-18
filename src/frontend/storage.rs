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

/// The field of `@storage` class `class` that holds what `value[i]` reads:
/// a static dictionary's values, or a sequence's items. A static set has
/// nothing to index.
pub(super) fn indexed_store(class: &ClassType) -> Option<&Ty> {
    let keyed = matches!(class.fields.first(), Some((_, Ty::Slots(..)))) && class.fields.len() > 1;
    match keyed {
        true if static_dict(class) => Some(&class.fields[1].1),
        true => None,
        false => Some(&class.fields[0].1),
    }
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

/// Extract the backing table of a fixed set or dictionary already on
/// the stack, without evaluating its owner a second time.
pub(super) fn project_keyed_table(ty: Ty, ops: &mut Vec<Op>) -> Ty {
    let Ty::Class(class) = ty else { unreachable!() };
    let table = class.get().fields[0].1.clone();
    ops.push(Op::Class(crate::record::ClassOp::Field(class, 0)));
    table
}

/// FixedDict declares the one-key form returning Option[V]. The eager
/// default overload returns V and uses the builtin lookup.
pub(super) fn fixed_default_get(ty: &Ty, name: &str, arity: usize) -> bool {
    name == "get"
        && arity == 2
        && storage_class(ty)
            .is_some_and(|class| matches!(class.get().fields.first(), Some((_, Ty::Dict(..)))))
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
        // held first (see [`Self::hold`]).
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
            // A temporary has no field to borrow: its storage is read as
            // `temporary == place` reads it.
            if op == "&" && self.place_type(inner).is_none() {
                return Some(items);
            }
            return Some(Expr {
                at: e.at.clone(),
                kind: Expression::Unary(op.clone(), Box::new(items)),
            });
        }
        self.storage_field(e)
    }

    /// The checked type of operand `e`, or of what it borrows, when that is a
    /// static collection. A place has a declared type; any other operand is
    /// checked without being lowered, which only a program declaring such a
    /// class pays for.
    fn static_operand(&self, e: &Expr) -> Option<Ty> {
        let inner = unborrowed(e);
        let ty = self.place_type(inner).or_else(|| {
            (self.aliases.data.static_storage && !literal(e))
                .then(|| self.standalone_operand_type(e))
                .flatten()
        })?;
        let ty = classes::unbox(ty).referent_or_self();
        (slot_storage(&ty) || static_keyed(&ty).is_some()).then_some(ty)
    }

    /// Whether `e` is a name or a field path of one: lowering it has no
    /// effect, so an expression may read it more than once, in any order.
    fn stable_place(&self, e: &Expr) -> bool {
        match &ungroup(e).kind {
            Expression::Name(_) => self.place_type(e).is_some(),
            Expression::Member(base, _, _) => {
                self.place_type(e).is_some() && self.stable_place(base)
            }
            _ => false,
        }
    }

    /// Evaluates operand `e` once, where it stands, into a hidden reference
    /// binding, and returns that binding's name with its loan. A static
    /// collection's operations are expressions over its stores, which may
    /// name the collection more than once; over the held name they are free
    /// of effects, so `e` is evaluated once and in source order whatever its
    /// type. The operand is lent as a call argument is: a place is borrowed
    /// (`&mut place` exclusively), a reference is forwarded, and a temporary
    /// lives to the end of the full expression. The name is never
    /// retargeted, so it is bound as a reference not declared `mut` is: the
    /// loan covers what the operand names and no more, and lasts until the
    /// name's last use. A later operand that conflicts with it is rejected,
    /// as `a == bump(&mut a)` is for `list`.
    fn hold(&mut self, e: &Expr, expected: Type, ops: &mut Vec<Op>) -> Result<(Expr, usize)> {
        let (ty, loan) = match &ungroup(e).kind {
            Expression::Unary(op, place) if op == "&mut" && self.place_type(place).is_some() => {
                self.borrow(place, true, ops)?
            }
            Expression::Unary(op, inner) if op == "&" => self.lend(inner, expected, ops)?,
            _ => self.lend(e, expected, ops)?,
        };
        let slot = self.slot(ty.clone(), &e.at)?;
        ops.push(Op::StoreLocal(slot));
        let name = self.held_name(slot, ty, &e.at);
        self.bind_reference(slot, loan, false, ops);
        Ok((name, loan))
    }

    /// Makes the held reference `name` the root of the borrows taken through
    /// it, as a reference parameter is. Its `loan` may cover a whole owner,
    /// as that of `xs[i]` or of a call's result does; borrows derived from
    /// such a loan cover the owner too, so a shared view of one store and
    /// an exclusive view of another would conflict. Rooted at the held
    /// name, they are told apart by store, and each depends on `loan`, so
    /// the operand stays borrowed as `loan` borrows it while any of them
    /// lives, and a conflict reports `loan`. A reference taken through the
    /// name may be returned where one derived from `loan` may; see
    /// [`Lower::check_returned_loan`].
    fn root_held(&mut self, name: &Expr, loan: usize, ops: &mut Vec<Op>) {
        let Expression::Name(held) = &name.kind else {
            unreachable!("a held operand is a name")
        };
        let slot = self.names[held].slot;
        let mut dependencies = vec![loan];
        dependencies.extend_from_slice(&self.loans[loan].dependencies);
        let root = self.new_loan(slot, self.loans[loan].mutable, None, ops);
        self.loans[root].dependencies = dependencies;
        if let Some(Op::Loan(fact)) = ops.last_mut() {
            *fact = self.loans[root].clone();
        }
        self.reference_locals.insert(slot, root);
        self.held_origins.insert(slot, loan);
        // Across a `yield`, what matters is whose data `loan` borrows: it is
        // live whenever a borrow through the name is, and is checked itself.
        ops.push(Op::CallerReferent(slot));
    }

    /// A shared reference to the value of `e`. A field or element of a
    /// temporary is borrowed in place from the held temporary, since it
    /// cannot move out of it.
    fn lend(&mut self, e: &Expr, expected: Type, ops: &mut Vec<Op>) -> Result<(Ty, usize)> {
        if self.place_type(e).is_some() {
            return self.borrow(e, false, ops);
        }
        let projection = match &ungroup(e).kind {
            Expression::Member(base, name, site) if self.qualified_type(base)?.is_none() => {
                let (base, _) = self.hold(base, None, ops)?;
                Some(Expression::Member(Box::new(base), name.clone(), *site))
            }
            Expression::Index(base, index) if self.element_storage(base) => {
                let (base, _) = self.hold(base, None, ops)?;
                Some(Expression::Index(Box::new(base), index.clone()))
            }
            _ => None,
        };
        match projection {
            Some(kind) => {
                let at = e.at.clone();
                self.borrow(&Expr { at, kind }, false, ops)
            }
            None => self.shared_argument(e, expected, ops),
        }
    }

    /// Whether the temporary `base` stores elements that an index borrows
    /// in place: a list or dictionary, or a static collection.
    fn element_storage(&self, base: &Expr) -> bool {
        if self.static_operand(base).is_some() {
            return true;
        }
        self.standalone_operand_type(base)
            .map(|ty| classes::unbox(ty).referent_or_self())
            .is_some_and(|ty| matches!(ty, Ty::List(_) | Ty::Dict(..)))
    }

    /// The left operand of `in` beside a held collection: evaluated first,
    /// as written, and named. A value that owns nothing is read now, so
    /// `n in f(&mut n)` tests the value `n` had before the call, as for
    /// `list`. Any other value is held by reference, so its owner stays
    /// borrowed through the search. A literal stays as written and takes
    /// the element type. Returns the loans to end after the search.
    fn hold_needle(
        &mut self,
        e: &Expr,
        element: &Ty,
        ops: &mut Vec<Op>,
    ) -> Result<(Expr, Vec<usize>)> {
        if literal(e) {
            return Ok((e.clone(), vec![]));
        }
        let plain = |ty: &Ty| !ty.affine() && !ty.facts().owned_text;
        let ty = self
            .place_type(unborrowed(e))
            .or_else(|| self.standalone_operand_type(e))
            .map(|ty| ty.referent_or_self());
        if ty.is_some_and(|ty| !plain(&ty)) {
            let (name, loan) = self.hold(e, Some(element.clone()), ops)?;
            return Ok((name, vec![loan]));
        }
        let (ty, loans) = self.observe_expected(e, Some(element.clone()), ops)?;
        if !plain(&ty) {
            return Err(e.at.error(format!(
                "`in` cannot hold this {ty} while it searches a temporary collection; bind it to a name first"
            )));
        }
        let slot = self.slot(ty.clone(), &e.at)?;
        ops.push(Op::StoreLocal(slot));
        Ok((self.held_name(slot, ty, &e.at), loans))
    }

    /// `x in s` or `x not in s` where the static collection `s` is not a
    /// name its search can repeat: a temporary, or for a set or dictionary
    /// any operand with effects. Both operands are held in source order and
    /// the search reads their names. `None` leaves other operands to the
    /// ordinary lowering.
    pub(super) fn held_membership(&mut self, e: &Expr, ops: &mut Vec<Op>) -> Result<Option<Type>> {
        let Expression::Binary(op, left, right) = &e.kind else {
            unreachable!("held_membership lowers binary nodes")
        };
        let place = unborrowed(right);
        let stable = self.stable_place(place);
        if stable && (literal(left) || self.stable_place(unborrowed(left))) {
            return Ok(None);
        }
        let Some(collection) = self.static_operand(right) else {
            return Ok(None);
        };
        // A slot-backed place is read once, after the left operand, through
        // its view.
        if static_keyed(&collection).is_none() && self.place_type(place).is_some() {
            return Ok(None);
        }
        let Some((_, Ty::Slots(element, _))) =
            storage_class(&collection).and_then(|class| class.get().fields.first().cloned())
        else {
            unreachable!("a static collection stores its elements in field 0")
        };
        let (left, mut reads) = self.hold_needle(left, &element, ops)?;
        let right = if stable {
            (**right).clone()
        } else {
            let (right, loan) = self.hold(right, None, ops)?;
            reads.push(loan);
            right
        };
        let named = Expr {
            at: e.at.clone(),
            kind: Expression::Binary(op.clone(), Box::new(left), Box::new(right)),
        };
        let result = self.membership_expression(&named, ops)?;
        Self::end_reads(reads, ops);
        Ok(Some(result))
    }

    /// `base[i]` with `base` held, when it is a static collection whose
    /// indexing could evaluate it twice or has no named owner to read: a
    /// temporary, or a static dictionary other than a stable place, whose
    /// `d[k]` names `d` for the row and for the value. Returns the index
    /// expression over the held name, with the loan to end after the read.
    pub(super) fn held_index(
        &mut self,
        e: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Option<(Expr, usize)>> {
        let Expression::Index(base, index) = &ungroup(e).kind else {
            return Ok(None);
        };
        let place = unborrowed(base);
        if self.stable_place(place) {
            return Ok(None);
        }
        let Some(collection) = self.static_operand(base) else {
            return Ok(None);
        };
        if self.place_type(place).is_some()
            && !static_keyed(&collection).is_some_and(|class| static_dict(&class.get()))
        {
            return Ok(None);
        }
        let (held, loan) = self.hold(base, None, ops)?;
        let element = Expr {
            at: e.at.clone(),
            kind: Expression::Index(Box::new(held), index.clone()),
        };
        Ok(Some((element, loan)))
    }

    /// The place `e` with each static collection that [`Self::held_index`]
    /// holds, anywhere along its path, evaluated and replaced by its held
    /// name, so borrowing the result evaluates every index once, in source
    /// order. `None` when the path holds nothing.
    pub(super) fn held_path(&mut self, e: &Expr, ops: &mut Vec<Op>) -> Result<Option<Expr>> {
        let rebuilt = |kind| Expr {
            at: e.at.clone(),
            kind,
        };
        Ok(match &ungroup(e).kind {
            Expression::Index(base, index) => match self.held_index(e, ops)? {
                Some((held, _)) => Some(held),
                None => self
                    .held_path(base, ops)?
                    .map(|base| rebuilt(Expression::Index(Box::new(base), index.clone()))),
            },
            Expression::Member(base, name, at) => self
                .held_path(base, ops)?
                .map(|base| rebuilt(Expression::Member(Box::new(base), name.clone(), *at))),
            Expression::Unary(op, base) if op == "*" => self
                .held_path(base, ops)?
                .map(|base| rebuilt(Expression::Unary(op.clone(), Box::new(base)))),
            _ => None,
        })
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
        // The name is not the program's, so no diagnostic may report it: a
        // conflict names the place the held reference borrows.
        self.slot_names[usize::from(slot)] = None;
        Expr {
            at: at.clone(),
            kind: Expression::Name(name),
        }
    }

    /// The type of a slot-backed operand `e`, `&base` or `&mut base`, with
    /// its place. A temporary is not one: its view needs a named owner, so
    /// it is held first (see [`Self::hold`]).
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

    /// The fixed set or dictionary class of `e`, or of what it borrows, when
    /// the class leaves method `name` to its storage: `name` is forwarded
    /// and the class declares no method of that name and arity itself.
    fn forwards_to_storage(&self, e: &Expr, name: &str, arity: usize) -> bool {
        if name != "get" && !FORWARDED.contains(&name) {
            return false;
        }
        let place = unborrowed(e);
        let Some(ty) = self
            .place_type(place)
            .or_else(|| self.expression_type_hint(place))
            .map(|ty| classes::unbox(ty).referent_or_self())
        else {
            return false;
        };
        if name == "get" {
            return fixed_default_get(&ty, name, arity);
        }
        keyed_storage(&ty)
            && storage_class(&ty).is_some_and(|class| {
                !self
                    .sigs
                    .contains_key(&crate::record::method(&class.name, name))
            })
    }

    /// Whether `e`, or what it borrows, is a builtin set or a dictionary's
    /// key view, which has the set methods that only read. The keys of a
    /// fixed dictionary are its storage's key view.
    fn builtin_set(&self, e: &Expr) -> bool {
        let place = unborrowed(e);
        if let Expression::Method(dictionary, name, args, _) = &ungroup(place).kind
            && name == "keys"
            && args.is_empty()
            && self.forwards_to_storage(dictionary, name, args.len())
        {
            return true;
        }
        self.place_type(place)
            .or_else(|| self.expression_type_hint(place))
            .is_some_and(|ty| {
                matches!(
                    classes::unbox(ty).referent_or_self(),
                    Ty::Set(_) | Ty::KeyView(_)
                )
            })
    }

    /// `base.name(args)` forwarded to a fixed set's or dictionary's storage,
    /// with any fixed-set argument of a set method read as its storage too.
    /// `None` leaves the call as written.
    ///
    /// Only a builtin method is given storage: the receiver is a builtin
    /// set, or a fixed collection whose class leaves `name` to its storage.
    /// Every builtin set method takes its other set by shared reference, so
    /// an argument is projected only when lent that way. A method of any
    /// other class is called as written, whatever its name, and a fixed
    /// collection passed where it expects a builtin one is a type error:
    /// the storage, which could grow past the capacity, never reaches code
    /// outside the collection's own class.
    pub(super) fn forwarded_method(
        &self,
        base: &Expr,
        name: &str,
        args: &[Expr],
    ) -> Option<(Expr, Vec<Expr>)> {
        let receiver = if self.forwards_to_storage(base, name, args.len()) {
            self.storage_operand(base)
        } else {
            None
        };
        let set_method =
            SET_ARGUMENTS.contains(&name) && (receiver.is_some() || self.builtin_set(base));
        let mut projected = false;
        let args = args
            .iter()
            .map(|arg| {
                let exclusive =
                    matches!(&ungroup(arg).kind, Expression::Unary(op, _) if op == "&mut");
                if set_method
                    && !exclusive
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
    /// the builtin collection. Owned sources move as a whole before the
    /// loop extracts their storage in `iteration_source`.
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
    /// lends the values exclusively, as for `dict`. The two views name the
    /// dictionary twice, so a receiver other than a stable place is held
    /// first and evaluated once. Holding also gives the stores of a
    /// receiver that is no place, such as a call's result, somewhere to be
    /// viewed, so its `keys()` and `values()` are loop sources too.
    pub(super) fn static_items(
        &mut self,
        iterable: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Expr>> {
        let Expression::Method(base, name, args, _) = &ungroup(iterable).kind else {
            return Ok(None);
        };
        let items = name == "items";
        if !(items || name == "keys" || name == "values") || !args.is_empty() {
            return Ok(None);
        }
        // [`Self::static_view_method`] views the keys or values of a place.
        if !items && self.static_place(base).is_some() {
            return Ok(None);
        }
        let Some(class) = self
            .static_operand(base)
            .and_then(|ty| static_keyed(&ty))
            .filter(|class| static_dict(&class.get()))
        else {
            return Ok(None);
        };
        let class = class.get();
        let place = unborrowed(base);
        let place = if self.stable_place(place) {
            place.clone()
        } else {
            let (held, loan) = self.hold(base, None, ops)?;
            self.root_held(&held, loan, ops);
            held
        };
        let keys = Self::store_view(&place, &class, 0, "&");
        let values = Self::store_view(&place, &class, 1, receiver_op(base));
        Ok(Some(match name.as_str() {
            "keys" => keys,
            "values" => values,
            _ => Expr {
                at: iterable.at.clone(),
                kind: Expression::Call(format!("{BUILTIN_CALL}zip"), vec![keys, values]),
            },
        }))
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
        let symbol = crate::record::method(&class.name, "_copy");
        #[cfg(feature = "scoped-alloc-spike")]
        {
            let mut target = symbol.clone();
            if let Some(mut args) = self.scoped_method_args(&mut target, at, &[]) {
                args.insert(0, receiver);
                return self.call_named(&target, &args, at, ops);
            }
        }
        self.call_named(&symbol, &[receiver], at, ops)
    }
}
