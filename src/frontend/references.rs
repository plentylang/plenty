//! Source places and explicit loans with statically disjoint field projections.
use super::*;

/// Only unbound observation slots with explicit full-expression drops are
/// recyclable. Their physical types never change. Between sibling statements
/// or arms an idle suffix is outside `locals`, so even an intervening checked
/// block's cleanup watermark precedes any slot it reuses.
#[derive(Clone, Default)]
pub(super) struct ObservationSlots {
    held: HashSet<u8>,
    idle: HashSet<u8>,
    suffix: Vec<Ty>, // last slot first
}

impl Lower<'_> {
    fn observation_slot(&mut self, ty: Ty, at: &Token) -> Result<u8> {
        let slot = if let Some(i) = self.observations.suffix.iter().rposition(|t| t == &ty) {
            self.locals
                .extend(self.observations.suffix.drain(i..).rev());
            let slot = (self.parameters + self.locals.len() - 1) as u8;
            self.observations.idle.remove(&slot);
            slot
        } else {
            self.slot(ty, at)?
        };
        self.observations.held.insert(slot);
        Ok(slot)
    }

    pub(super) fn restore_observation_slots(&mut self) {
        if !self.observations.suffix.is_empty() {
            self.locals.extend(self.observations.suffix.drain(..).rev());
        }
    }

    /// Return slots only after the enclosing statement emits their drops.
    /// An inner cleanup sequence (e.g. a deferred iteration step) is not
    /// evidence that its slots are free in the surrounding code.
    pub(super) fn finish_statement_temporaries(&mut self, start: usize, ops: &mut Vec<Op>) {
        for &slot in &self.expression_temps[start..] {
            if self.observations.held.remove(&slot)
                && self
                    .slot_names
                    .get(slot as usize)
                    .is_none_or(Option::is_none)
                && !self.loans.iter().any(|loan| loan.root == slot)
            {
                self.observations.idle.insert(slot);
            }
        }
        self.finish_temporaries(start, ops);
    }

    pub(super) fn recycle_observation_slots(&mut self, scope_start: usize) {
        while self.locals.len() > scope_start {
            let slot = (self.parameters + self.locals.len() - 1) as u8;
            if !self.observations.idle.contains(&slot) {
                break;
            }
            self.observations.suffix.push(self.locals.pop().unwrap());
        }
    }
}

/// Whether `ty` may be the success payload of an `Option` or `Result`: a
/// reference to a value that holds no loan of its own, a builtin view, a
/// view class, or a further `Option`/`Result` carrying an ordinary reference.
/// A reference to a reference-carrying
/// value would be a reference to a reference, which Plenty does not have.
pub(super) fn carriable(ty: &Ty) -> bool {
    match ty {
        Ty::Ref(inner, _) => !inner.contains_reference() && inner.storage_barrier().is_none(),
        Ty::View(..) => true,
        ty if ty.is_view_class() || ty.is_view_list() => true,
        // One sum tag fits in the unused sign bit of a view's count.
        // A second would truncate a valid length in the packed ABI.
        ty => matches!(ty.carried_reference(), Some(Ty::Ref(..))),
    }
}

/// Whether `e` builds a reference-carrying value that holds no reference:
/// `Nothing`, an `Err`, or `Some`/`Ok` around one. Such a value borrows
/// nothing, so any function returning an `Option[&T]` may return it.
pub(super) fn loan_free(e: &Expr) -> bool {
    match &ungroup(e).kind {
        Expression::Name(name) => name == "Nothing",
        Expression::Call(name, args) if name == "Err" => args.len() == 1,
        Expression::Call(name, args) if name == "Some" || name == "Ok" => {
            matches!(args.as_slice(), [arg] if loan_free(arg))
        }
        _ => false,
    }
}

/// Any function returning a borrow with at least two compatible lending
/// parameters may infer extra return origins from its body.
fn may_infer_multiple_origins(sig: &FnSig) -> bool {
    let Some(output) = sig.outputs.first().filter(|ty| ty.carries_loan()) else {
        return false;
    };
    let mutable = output.carries_mutable_loan();
    sig.inputs
        .iter()
        .filter(|(_, ty)| returns_through(ty) && (!mutable || lends_mutably(ty)))
        .nth(1)
        .is_some()
}

/// Whether a parameter of type `ty` lends a borrow the call's result may
/// keep: a reference, a slice view, or an `Option` or `Result` carrying a
/// reference. The first such parameter is the origin of a returned reference.
pub(super) fn lends(ty: &Ty) -> bool {
    matches!(ty, Ty::Ref(..) | Ty::View(..)) || ty.carried_reference().is_some()
}

/// Whether a parameter of type `ty` can be the origin of a returned
/// reference: a lending parameter, or a by-value generator with reference
/// items, which borrow the caller's data its frame keeps rather than the
/// frame (issue #921). The first such parameter is the origin.
pub(super) fn returns_through(ty: &Ty) -> bool {
    lends(ty) || item_lender(ty)
}

/// Whether `ty` is a by-value generator with reference items.
pub(super) fn item_lender(ty: &Ty) -> bool {
    matches!(ty, Ty::Generator(t) if matches!(t.element, Ty::Ref(..)))
}

/// Whether a lending parameter of type `ty` can be the origin of an
/// exclusive returned reference.
pub(super) fn lends_mutably(ty: &Ty) -> bool {
    matches!(ty, Ty::View(_, true)) || ty.carries_mutable_loan()
}

/// Whether an argument of type `ty` holds a borrow other than through a
/// reference, a view, a reference-carrying `Option` or `Result`, or a
/// generator frame the argument's own loan keeps: a closure environment
/// that captures one.
pub(super) fn borrowing_closure(ty: &Ty) -> bool {
    !matches!(ty, Ty::Ref(..) | Ty::View(..) | Ty::KeyView(_))
        && ty.carried_reference().is_none()
        && !ty.lends_frame()
        && ty.contains_reference()
}

/// Summarize only a single direct returned projection. More complicated bodies
/// keep the conservative whole-argument footprint until flow summaries exist.
pub(super) fn returned_fields(body: &[Stmt], sig: &FnSig) -> Option<Vec<usize>> {
    if !matches!(sig.outputs.first(), Some(Ty::Ref(..))) {
        return None;
    }
    let (root, ty) = sig.inputs.iter().find(|(_, t)| lends(t))?;
    if !matches!(ty, Ty::Ref(..)) {
        return None;
    }
    let [stmt] = body else {
        return None;
    };
    let expression = match &stmt.kind {
        Statement::Expr(e) | Statement::Return(Some(e)) => ungroup(e),
        _ => return None,
    };
    let place = match &expression.kind {
        Expression::Unary(op, e) if op == "&" || op == "&mut" => ungroup(e),
        Expression::Name(n) if n == root => return Some(vec![]),
        _ => return None,
    };
    fn path(e: &Expr, root: &str, names: &mut Vec<String>) -> Option<()> {
        match &ungroup(e).kind {
            Expression::Name(n) if n == root => Some(()),
            Expression::Member(base, name, _) => {
                path(base, root, names)?;
                names.push(name.clone());
                Some(())
            }
            _ => None,
        }
    }
    let mut names = Vec::new();
    path(place, root, &mut names)?;
    let Ty::Ref(inner, _) = ty else {
        unreachable!()
    };
    let mut ty = (**inner).clone();
    let mut fields = Vec::new();
    for name in names {
        let Ty::Class(class) = ty else {
            return None;
        };
        let index = class.get().fields.iter().position(|(n, _)| *n == name)?;
        fields.push(index);
        ty = class.get().fields[index].1.clone();
    }
    Some(fields)
}

/// Dictionary indexing never writes: a missing key would trap at run time,
/// which `--check` cannot report (issue #580). These name the forms that
/// add, replace, or update without trapping.
pub(super) const DICT_INDEX_ASSIGNMENT: &str =
    "dictionaries have no indexed assignment; use `d.insert(k, v)?`, which adds or replaces";
pub(super) const SHARED_VIEW_MUTATION: &str =
    "cannot borrow a shared slice view as mutable; take an exclusive view with `&mut xs[a:b]`";
pub(super) const VIEW_PROJECTION: &str =
    "a slice view has no fields and is not dereferenced; index its elements, as `v[i]`";
pub(super) const DICT_INDEX_BORROW: &str = "dictionary values cannot be borrowed mutably by index; use `d.get_mut(k)`, which returns `Option[&mut V]`, or loop over `(&mut d).values()` or `(&mut d).items()` to change every value";
pub(super) fn dict_index_augment(op: &str) -> String {
    format!(
        "dictionaries have no indexed assignment; use `d.insert(k, d.get(k, 0) {op} v)?`, or update the value in place through `d.get_mut(k)`, which returns `Option[&mut V]`"
    )
}

/// The loan path step for a list element at a nonnegative integer literal.
fn literal_index(collection: &Ty, index: &Expr) -> Option<usize> {
    let (Ty::List(_) | Ty::Array(..)) = collection else {
        return None;
    };
    let Expression::Number(n) = &ungroup(index).kind else {
        return None;
    };
    let digits = n.strip_suffix("i64").unwrap_or(n);
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = digits.parse::<usize>().ok()?;
    (value < crate::ownership::ELEMENT_LIMIT).then_some(crate::ownership::ELEMENT | value)
}

/// A value-producing suite being lowered: see [`Lower::branch_value`].
#[derive(Clone)]
pub(super) struct BranchJoin {
    /// The id of the loan the value takes.
    join: usize,
    /// One loan id per arm, taken by the arm's value if it borrows.
    reserved: Vec<usize>,
    /// The next arm whose value is recorded.
    next: usize,
    /// The loans of the arm values that borrow.
    assigned: Vec<usize>,
    /// The construct whose final value keeps these loans live.
    kind: crate::ownership::Joined,
}

/// Rejects assigning `value`, a borrowing generator, to the binding `name`
/// declared with the owned frame type `declared`. Generator equality
/// ignores `lends`, so the binding would hold the frame without its loan
/// (issue #899). Outlined: statements lower recursively.
#[inline(never)]
pub(super) fn check_frame_reassignment(
    name: &str,
    declared: &Ty,
    value: &Ty,
    at: &Token,
) -> Result<()> {
    if value.lends_frame() && !declared.lends_frame() {
        return Err(at.error(format!(
            "`{name}` holds a generator that owns its state; assigning one that borrows needs a new binding"
        )));
    }
    Ok(())
}

/// Whether `ty` is a generator whose frame owns its state, so an arm
/// producing it contributes no loan to a join (issue #899).
pub(super) fn owned_frame(ty: &super::Type) -> bool {
    matches!(ty, Some(Ty::Generator(_))) && !ty.as_ref().is_some_and(Ty::lends_frame)
}

impl BranchJoin {
    /// Whether an arm value of type `ty` joins this branch's loan: a plain
    /// reference or one inside an Option or Result, as `unwrap_or` joins its
    /// operands (issue #897), or a generator whose frame borrows, which
    /// keeps each arm's loans (issue #899).
    pub(super) fn carries(ty: &Ty) -> bool {
        ty.carries_loan() || ty.lends_frame()
    }
}

const RETURNED_FRAME_ORIGIN: &str =
    "a returned generator may borrow only through the function's reference parameters";

/// Delay origin validation until every return path has been checked. A body
/// borrowing both the declared first origin and later lending parameters
/// infers multiple origins; a mismatch without the declared origin reports a
/// parameter-order hint when valid (issue #1139, #1170).
#[derive(Clone, Default)]
pub(super) struct ReturnedSources {
    declared: bool,
    recursive: bool,
    later: Vec<(u8, Token)>,
    checked_selections: HashSet<usize>,
}

/// A holder of the possible source loans for a value.
#[derive(Clone, Default)]
pub(super) struct Holder {
    /// The loans of every borrowing assignment lowered so far.
    pub(super) assigned: Vec<usize>,
    /// Whether some `return` returns the holder.
    pub(super) returned: bool,
    /// A generator return can capture a later assignment on another loop iteration.
    pub(super) returned_in_frame: bool,
}

impl Lower<'_> {
    pub(super) fn project_loan(&mut self, loan: usize, index: usize, ops: &mut [Op]) {
        if self.loans[loan].precise {
            self.loans[loan].fields.push(index);
        }
        // Recursive projections refine the one loan created at the root.
        // Update its emitted fact before any checker sees the final place.
        for op in ops.iter_mut().rev() {
            if let Op::Loan(fact) = op
                && fact.id == loan
            {
                *fact = self.loans[loan].clone();
                break;
            }
        }
    }
    /// Keep a method's already-evaluated place stable while arguments run.
    /// Runtime reference construction stays in source order; only exclusivity
    /// starts later, so argument reads may finish before the call.
    pub(super) fn reserve_receiver(&mut self, loan: usize, ops: &mut [Op]) {
        if let Some(&holder) = self.view_holders.get(&loan) {
            self.reserve_loan(holder, ops);
        }
        self.reserve_loan(loan, ops);
    }

    fn reserve_loan(&mut self, loan: usize, ops: &mut [Op]) {
        self.loans[loan].mutable = false;
        for op in ops.iter_mut().rev() {
            if let Op::Loan(fact) = op
                && fact.id == loan
            {
                fact.mutable = false;
                return;
            }
        }
        unreachable!("receiver loan was just emitted")
    }

    pub(super) fn activate_receiver(&mut self, loan: usize, ops: &mut Vec<Op>) -> usize {
        // The holder of a borrowed field was reserved with it, so an argument
        // that still borrows the holder conflicts here.
        let holder = self
            .view_holders
            .get(&loan)
            .copied()
            .map(|holder| self.new_loan(self.loans[holder].root, true, Some(holder), ops));
        let active = self.new_loan(self.loans[loan].root, true, Some(loan), ops);
        if let Some(holder) = holder {
            self.add_dependency(active, holder, ops);
        }
        active
    }

    /// Makes the loan just emitted keep `dependency` live.
    fn add_dependency(&mut self, loan: usize, dependency: usize, ops: &mut [Op]) {
        self.loans[loan].dependencies.push(dependency);
        if let Some(Op::Loan(fact)) = ops.last_mut() {
            *fact = self.loans[loan].clone();
        }
    }

    /// Signature-directed shared arguments lend places, forward references, or
    /// materialize an owner until the end of the containing full expression.
    pub(super) fn shared_argument(
        &mut self,
        e: &Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, usize)> {
        // Text-view indexing produces an owned one-scalar string, and indexing
        // a view list produces a shared borrow descriptor directly; neither is
        // an addressable element slot to borrow by reference.
        let non_addressable = matches!(
            &ungroup(e).kind,
            Expression::Index(base, _)
                if self.slice_view_type(base, false) == Some(text_view())
                    || self
                        .place_type(base)
                        .map(classes::unbox)
                        .is_some_and(|ty| ty.is_view_list())
        );
        if !non_addressable && (self.place_type(e).is_some() || self.is_function_place(e)) {
            return self.borrow(e, false, ops);
        }
        // A unit argument still needs an addressable temporary to lend.
        let ty = match self.expr_expected(e, expected, ops)? {
            Some(ty) => ty,
            None => {
                ops.push(Op::PushUnit);
                Ty::Unit
            }
        };
        self.lend_argument_value(e, ty, ops)
    }

    pub(super) fn lend_argument_value(
        &mut self,
        e: &Expr,
        ty: Ty,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, usize)> {
        if matches!(ty, Ty::Ref(..) | Ty::View(..)) {
            let parent = self.reference_origin(e, ops)?;
            let loan = self.new_loan(self.loans[parent].root, false, Some(parent), ops);
            let ty = match ty {
                Ty::Ref(inner, _) => Ty::Ref(inner, false),
                Ty::View(element, _) => Ty::View(element, false),
                _ => unreachable!(),
            };
            ops.push(Op::Reborrow(ty.clone()));
            return Ok((ty, loan));
        }
        let carried = if ty.is_view_list() || ty.is_view_class() {
            Some(self.reference_origin(e, ops)?)
        } else if ty.lends_frame() {
            self.frame_argument(e, ops)
        } else {
            None
        };
        let slot = self.slot(ty.clone(), &e.at)?;
        ops.push(Op::StoreLocal(slot));
        self.expression_temps.push(slot);
        if let Some(origin) = carried {
            self.reference_locals.insert(slot, origin);
        }
        let loan = self.new_loan(slot, false, None, ops);
        ops.push(Op::BorrowLocal(slot, false));
        Ok((Ty::Ref(Ty::arc(ty), false), loan))
    }

    pub(super) fn temporary_source(&self, loan: usize) -> bool {
        !self.expression_temps.is_empty()
            && self.any_item_origin(loan, |id| {
                self.expression_temps.contains(&self.loans[id].root)
            })
    }

    pub(super) fn check_stored_reference(&self, loan: usize, at: &Token) -> Result<()> {
        if self.temporary_source(loan) {
            return Err(
                at.error("a reference to a temporary cannot be stored beyond its full expression")
            );
        }
        Ok(())
    }

    // A pipeline plan is large. Keep it off the recursive binding path
    // used by every nested value suite, including ordinary view bindings.
    #[inline(never)]
    fn pipeline_binding(&mut self, value: &Expr, ops: &mut Vec<Op>) -> Result<(Ty, Option<usize>)> {
        let origin = self.pipeline_origin(value);
        let outer = std::mem::replace(&mut self.pipeline.binding, true);
        let plan = self.pipeline(value, ops);
        self.pipeline.binding = outer;
        let plan = plan?;
        let item = Ty::arc(plan.item.ty.clone());
        let id = self.pipeline.plans.len();
        self.pipeline.plans.push(plan);
        self.pipeline.origins.insert(id, origin);
        ops.push(Op::PipelineToken(item.clone(), id));
        Ok((Ty::Iter(item, id), None))
    }

    /// Lowers the value of a binding, returning the loan it holds when it is a
    /// reference. A named reference is reborrowed, as a call argument is, so
    /// each reference binding has a loan of its own.
    pub(super) fn binding_value(
        &mut self,
        value: &Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, Option<usize>)> {
        if let Some(call) = self.capture_read(value) {
            return self.binding_value(&call, expected, ops);
        }
        if self.text_bytes_receiver(value).is_some() {
            let (view, loan) = self.text_bytes_view(value, true, ops)?;
            return Ok((view, Some(loan)));
        }
        if self.is_pipeline(value) && !self.is_dictionary_projection(value) {
            return self.pipeline_binding(value, ops);
        }
        let place = match &ungroup(value).kind {
            Expression::Unary(op, place) if op == "&" || op == "&mut" => {
                Some((&**place, op == "&mut"))
            }
            Expression::Name(name) if !self.captures.contains(name) => match self.names.get(name) {
                Some(Local {
                    ty: Ty::Ref(_, mutable) | Ty::View(_, mutable),
                    ..
                }) => Some((value, *mutable)),
                _ => None,
            },
            _ => None,
        };
        if let Some((place, mutable)) = place {
            let (ty, loan) = self.borrow(place, mutable, ops)?;
            if matches!(ty, Ty::View(..)) {
                self.check_bound_view_origin(loan, &value.at)?;
            }
            let ty = match &expected {
                Some(expected) => self.unbox_to(ty, expected, ops),
                None => ty,
            };
            return Ok((ty, Some(loan)));
        }
        // A unit value is stored as the unit word (issue #870).
        let Some(ty) = self.expr_expected(value, expected, ops)? else {
            ops.push(Op::PushUnit);
            return Ok((Ty::Unit, None));
        };
        if let Ty::KeyView(_) | Ty::DictView(..) = ty {
            let parent = self.reference_origin(value, ops)?;
            let loan = self.new_loan(self.loans[parent].root, false, Some(parent), ops);
            return Ok((ty, Some(loan)));
        }
        if ty.lends_frame() {
            let loan = self.lending_frame_binding(value, ops);
            return Ok((ty, loan));
        }
        if matches!(&ungroup(value).kind, Expression::ClassNew(_)) {
            // The synthesized constructor attaches its checked origin only
            // after initialization succeeds. The zeroed record has none.
            return Ok((ty, None));
        }
        if ty.carried_reference().is_some() {
            if loan_free(value) {
                let loan = self.empty_holder_loan(&ty, &value.at, ops)?;
                return Ok((ty, Some(loan)));
            }
            let parent = self.reference_origin(value, ops)?;
            // A copied binding gets a loan of its own, as a reborrow does.
            let loan = if matches!(&ungroup(value).kind, Expression::Name(_)) {
                let mutable = self.loans[parent].mutable;
                self.new_loan(self.loans[parent].root, mutable, Some(parent), ops)
            } else {
                parent
            };
            return Ok((ty, Some(loan)));
        }
        if !matches!(ty, Ty::Ref(..) | Ty::View(..)) {
            return Ok((ty, None));
        }
        if !matches!(
            &ungroup(value).kind,
            Expression::Call(..)
                | Expression::Collection { kind: "list", .. }
                | Expression::Index(..)
                | Expression::Slice(..)
                | Expression::Block(..)
                | Expression::Match(..)
                | Expression::Conditional { .. }
                | Expression::Invoke(..)
                | Expression::GenericCall(..)
                | Expression::Method(..)
                | Expression::GenericMethod(..)
                | Expression::Try(..)
                | Expression::Member(..)
        ) {
            return Err(value.at.error(
                "reference bindings require a named reference, a direct borrow, a reference-returning call, or an `if`, `match` or conditional value",
            ));
        }
        let loan = self.reference_origin(value, ops)?;
        Ok((ty, Some(loan)))
    }

    /// The loan of a binding whose reference-carrying value holds no
    /// reference: `Nothing`, `Err(e)`, or `Some`/`Ok` around one. Its payload
    /// has no referent, so the loan borrows no place in the program. Its root
    /// is a unit slot of its own that nothing reads, writes or borrows, so the
    /// loan never conflicts, and returning it is not an escape. Rooting it
    /// there instead of on a parameter keeps every holder and payload
    /// reference on the ordinary loan rules without restricting any real
    /// place.
    pub(super) fn empty_holder_loan(
        &mut self,
        ty: &Ty,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<usize> {
        let referent = self.absent_referent(at)?;
        Ok(self.new_loan(referent, ty.carries_mutable_loan(), None, ops))
    }

    /// A unit slot that roots loans no real place backs. Reads through a
    /// payload reference check that their root is initialized, although such
    /// a read can never run, so the slot is initialized once at function
    /// entry: a store at each evaluation, as in a loop, would conflict with a
    /// copy of an earlier evaluation's value that is still live.
    pub(super) fn absent_referent(&mut self, at: &Token) -> Result<u8> {
        let referent = self.slot(Ty::Unit, at)?;
        self.function_initializers
            .extend([Op::PushUnit, Op::StoreLocal(referent)]);
        self.absent_referents.insert(referent);
        Ok(referent)
    }

    /// The loan an argument `arg` of reference-carrying type `ty` lends a
    /// call: a reborrow of the holder's loan, as a reference argument has, so
    /// a later use of the holder ends every borrow the call's result keeps.
    /// `Nothing` or `Err` lends one that borrows nothing.
    pub(super) fn carried_argument(
        &mut self,
        arg: &Expr,
        ty: &Ty,
        ops: &mut Vec<Op>,
    ) -> Result<usize> {
        if loan_free(arg) {
            return self.empty_holder_loan(ty, &arg.at, ops);
        }
        let parent = self.reference_origin(arg, ops)?;
        let root = self.loans[parent].root;
        Ok(self.new_loan(root, ty.carries_mutable_loan(), Some(parent), ops))
    }

    /// Gives a reference item taken from a generator by `next` or a loop a
    /// loan below `frame`, the loan that keeps the frame's sources borrowed,
    /// or rooted at `slot`, a generator parameter whose caller keeps them.
    /// The item points into those sources, never into the frame, so
    /// advancing, moving or dropping the generator leaves it valid (issue
    /// #912). Other items need no loan.
    #[inline(never)]
    pub(super) fn generator_item(
        &mut self,
        element: &Ty,
        frame: Option<usize>,
        slot: Option<u8>,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Option<usize>> {
        if !matches!(element, Ty::Ref(..)) {
            return Ok(None);
        }
        let referent = slot.and_then(|slot| self.item_referents.get(&slot).copied());
        let id = match (referent, frame, slot) {
            (Some(referent), ..) => self.new_loan(referent, false, None, ops),
            (None, Some(parent), _) => {
                self.new_loan(self.loans[parent].root, false, Some(parent), ops)
            }
            (None, None, Some(slot)) => self.new_loan(slot, false, None, ops),
            (None, None, None) => {
                return Err(at.error(
                    "reference items of this generator have no named source; bind the generator to a name first",
                ));
            }
        };
        self.generator_items.insert(id);
        Ok(Some(id))
    }

    /// Checks that the yielded reference `e` borrows only data the frame's
    /// caller keeps borrowed: through a shared reference, view or
    /// carried-reference parameter, or as an item of a generator that borrows only through the function's
    /// parameters (issue #912). A borrow of the frame's own state, including
    /// an owned parameter, would dangle once the frame moves or ends, and one
    /// through a `&mut` parameter could be invalidated by the frame's own
    /// writes while the caller holds the item.
    #[inline(never)]
    pub(super) fn check_yielded_reference(&self, e: &Expr, ops: &[Op]) -> Result<()> {
        const MESSAGE: &str = "a yielded reference must borrow through the generator's shared reference, view, `Option[&T]` or `Result[&T, E]` parameters, not the generator's own state";
        let id = self
            .reference_origin(e, ops)
            .map_err(|_| e.at.error(MESSAGE))?;
        if self.yielded_loan_sound(id, &mut HashSet::default()) {
            Ok(())
        } else {
            Err(e.at.error(MESSAGE))
        }
    }

    fn yielded_loan_sound(&self, id: usize, seen: &mut HashSet<usize>) -> bool {
        let mut ancestor = Some(id);
        let mut last = id;
        while let Some(loan) = ancestor {
            last = loan;
            if self.pipeline.lent_item_loans.contains(&loan) {
                return false;
            }
            if let Some(extra) = self.pipeline.extra_item_origins.get(&loan)
                && seen.insert(loan)
                && !extra
                    .iter()
                    .all(|&origin| self.yielded_loan_sound(origin, seen))
            {
                return false;
            }
            if let Some(holder) = self.holders.get(&loan) {
                return holder
                    .assigned
                    .iter()
                    .all(|&assigned| self.yielded_loan_sound(assigned, seen))
                    && self.loans[loan]
                        .parent
                        .is_none_or(|parent| self.yielded_loan_sound(parent, seen));
            }
            if self.generator_items.contains(&loan) {
                return self.borrows_only_parameters(loan, &mut HashSet::default());
            }
            // Only step through `held_origin` after walking the full `parent`
            // chain, so descendants of a `root_held` borrow still check every
            // intermediate `chain` or `lent` ancestor.
            ancestor = self.loans[loan].parent.or_else(|| self.held_origin(loan));
        }
        let root = self.loans[last].root;
        self.parameter_type(root)
            .is_some_and(|ty| matches!(ty, Ty::Ref(_, false) | Ty::View(_, false)))
            || self.shared_carried(last)
    }

    /// Whether `loan` and its ancestors borrow through the referent of a
    /// shared carried-reference parameter, such as `Option[&T]` (issue #913).
    /// A carried `&mut` stays writable by the frame, as a `&mut` parameter
    /// does.
    fn shared_carried(&self, loan: usize) -> bool {
        let root = self.loans[loan].root;
        let mut ancestor = Some(loan);
        while let Some(id) = ancestor {
            if self.loans[id].mutable {
                return false;
            }
            ancestor = self.loans[id].parent;
        }
        self.parameter_referents.contains(&root)
            && !self.item_referents.values().any(|&r| r == root)
            && self
                .reference_locals
                .values()
                .any(|&l| self.loans[l].root == root && !self.loans[l].mutable)
    }

    /// Whether `loan`, its ancestors and every loan they depend on are rooted
    /// at the function's shared reference, view or carried-reference
    /// parameters, its generator parameters, or their items' referents.
    fn borrows_only_parameters(&self, loan: usize, seen: &mut HashSet<usize>) -> bool {
        let mut ancestor = Some(loan);
        while let Some(id) = ancestor {
            if !seen.insert(id) {
                return true;
            }
            if self.pipeline.lent_item_loans.contains(&id) {
                return false;
            }
            if let Some(extra) = self.pipeline.extra_item_origins.get(&id)
                && !extra
                    .iter()
                    .all(|&origin| self.borrows_only_parameters(origin, seen))
            {
                return false;
            }
            if let Some(holder) = self.holders.get(&id) {
                return holder
                    .assigned
                    .iter()
                    .all(|&assigned| self.borrows_only_parameters(assigned, seen))
                    && self.loans[id]
                        .parent
                        .is_none_or(|parent| self.borrows_only_parameters(parent, seen));
            }
            let fact = &self.loans[id];
            if !fact
                .dependencies
                .iter()
                .all(|&d| self.borrows_only_parameters(d, seen))
            {
                return false;
            }
            if let Some(held) = self.held_origin(id) {
                // Keep walking `parent` first so intermediate multi-origin or
                // lent ancestors are checked before stepping into `held`.
                if fact.parent.is_none() {
                    return self.borrows_only_parameters(held, seen);
                }
                ancestor = fact.parent;
                continue;
            }
            // A `&mut` parameter's data stays writable by this frame while
            // the caller holds the item, so only shared borrows and the
            // caller's generators qualify (writes through a `&mut
            // Generator` are rejected).
            let external = self.item_referents.values().any(|&r| r == fact.root)
                || self.shared_carried(id)
                || self.parameter_type(fact.root).is_some_and(|ty| match ty {
                    Ty::Ref(inner, _) if matches!(**inner, Ty::Generator(_)) => true,
                    Ty::Ref(_, mutable) | Ty::View(_, mutable) => !mutable,
                    ty => ty.lends_frame(),
                });
            if !external {
                return false;
            }
            ancestor = fact.parent;
        }
        true
    }

    fn parameter_type(&self, slot: u8) -> Option<&Ty> {
        self.sigs
            .get(&self.function_name)
            .and_then(|sig| sig.inputs.get(slot as usize))
            .map(|(_, ty)| ty)
    }

    /// The loan of the borrowing generator argument `arg`, which the caller
    /// holds for the call (issue #899). A by-value generator parameter's is
    /// the loan of its hidden referent, standing for its own caller's.
    #[inline(never)]
    pub(super) fn frame_argument(&self, arg: &Expr, ops: &[Op]) -> Option<usize> {
        self.reference_origin(arg, ops).ok()
    }

    /// The loan a by-value generator argument `arg` with reference items
    /// lends a returned reference (issue #921): its frame's loan, or, for a
    /// generator binding without one, an item loan rooted at that binding as
    /// `next` would take.
    #[inline(never)]
    pub(super) fn item_lender_argument(
        &mut self,
        arg: &Expr,
        ty: &Ty,
        ops: &mut Vec<Op>,
    ) -> Result<Option<usize>> {
        if let Some(loan) = self.frame_argument(arg, ops) {
            return Ok(Some(loan));
        }
        let (Ty::Generator(generator), Expression::Name(name)) = (ty, &ungroup(arg).kind) else {
            return Ok(None);
        };
        let Some(slot) = self.names.get(name).map(|local| local.slot) else {
            return Ok(None);
        };
        let element = generator.element.clone();
        self.generator_item(&element, None, Some(slot), &arg.at, ops)
    }

    /// Whether `loan` descends from an [`Self::empty_holder_loan`], so the
    /// reference it covers can never exist at run time.
    pub(super) fn absent_loan(&self, loan: usize) -> bool {
        self.absent_referents.contains(&self.loans[loan].root)
    }

    /// Records the loan a new reference binding holds. A `mut` binding can
    /// later point anywhere inside its first target, so its loan and every
    /// loan derived from it cover that whole target instead of a field path.
    pub(super) fn bind_reference(&mut self, slot: u8, loan: usize, mutable: bool, ops: &mut [Op]) {
        self.loans[loan].binding = Some(slot);
        if mutable {
            // A list element target widens to the whole list, so the binding
            // can later be retargeted to any element of it.
            let fields = &mut self.loans[loan].fields;
            if let Some(element) = fields
                .iter()
                .position(|step| step & crate::ownership::ELEMENT != 0)
            {
                fields.truncate(element);
            }
            self.loans[loan].precise = false;
            self.loans[loan].retargetable = true;
        }
        if let Some(Op::Loan(fact)) = ops
            .iter_mut()
            .rev()
            .find(|op| matches!(op, Op::Loan(l) if l.id == loan))
        {
            *fact = self.loans[loan].clone();
        }
        self.reference_locals.insert(slot, loan);
    }

    /// Records assigning a value holding loan `origin` to the existing `mut`
    /// reference binding or reference-carrying holder `name` in `slot`.
    /// A `Nothing` or `Err` borrows nothing and keeps the held place. A
    /// holder that started empty keeps its declaration loan, so every use
    /// names it wherever it lies relative to an assignment. Each assignment
    /// adds a loan of its own to the holder, which every such use keeps
    /// live; see [`crate::ownership::Loan::holder`], so values may borrow
    /// different places and owners. A value of another started-empty holder
    /// borrows whatever that holder's values borrow, so it is not treated as
    /// `Nothing`.
    pub(super) fn retarget_reference(
        &mut self,
        name: &str,
        slot: u8,
        origin: usize,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        // A borrowing generator parameter of a generator body has no loan:
        // its loans are the caller's. A binding holding it cannot take a
        // frame whose loans this body would have to track.
        let Some(&held) = self.reference_locals.get(&slot) else {
            return Err(self.frame_retarget_error(name, None, at));
        };
        let source = self.holder_of(origin);
        if self.absent_loan(origin) && source.is_none() {
            return Ok(());
        }
        if self.absent_loan(held) && !self.loans[held].precise {
            return self.assign_holder(held, origin, at, ops);
        }
        if self.check_retargeted_reference(name, slot, origin, at, &mut HashSet::default())? {
            ops.push(Op::EndLoan(held));
        }
        Ok(())
    }

    pub(super) fn assign_holder(
        &mut self,
        held: usize,
        origin: usize,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let holder = self.holders.entry(held).or_default();
        let returned_in_frame = holder.returned_in_frame;
        if holder.returned {
            // A `return` of the holder, possibly earlier in a loop, can
            // return this value, so it must have the returned origin.
            self.check_returned_value(origin, at)?;
        }
        if returned_in_frame {
            self.check_frame_sources(origin, at)?;
        }
        // A loan of its own, emitted here, so the checker sees it marked.
        // Flatten any non-holder dependencies into separate holder-tagged
        // loans so `uncreated_dead` scopes every dependency to paths that
        // actually execute this assignment (such as inside `if` or a list
        // display's allocation check).
        let mut raw_deps = Vec::new();
        let mut holder_deps = Vec::new();
        let mut seen = HashSet::default();
        let mut work = self.loans[origin].dependencies.clone();
        while let Some(dep) = work.pop() {
            if !seen.insert(dep) {
                continue;
            }
            if self.loans[dep].holder.is_some() {
                holder_deps.push(dep);
            } else {
                raw_deps.push(dep);
                work.extend(self.loans[dep].dependencies.iter().copied());
            }
        }
        let mutable = self.loans[origin].mutable;
        let loan = self.new_loan(self.loans[origin].root, mutable, Some(origin), ops);
        self.loans[loan].dependencies = holder_deps;
        self.loans[loan].holder = Some(crate::ownership::Assigned {
            holder: held,
            kind: crate::ownership::Joined::Assignment,
        });
        if let Some(Op::Loan(fact)) = ops
            .iter_mut()
            .rev()
            .find(|op| matches!(op, Op::Loan(l) if l.id == loan))
        {
            *fact = self.loans[loan].clone();
        }
        // Earlier values stay live: a copy of the holder shares its
        // declaration loan and can still hold one of them.
        self.holders
            .get_mut(&held)
            .expect("holder")
            .assigned
            .push(loan);
        for dep in raw_deps {
            let dep_mutable = self.loans[dep].mutable;
            let dep_loan = self.new_loan(self.loans[dep].root, dep_mutable, Some(dep), ops);
            self.loans[dep_loan].dependencies.clear();
            self.loans[dep_loan].holder = Some(crate::ownership::Assigned {
                holder: held,
                kind: crate::ownership::Joined::Assignment,
            });
            if let Some(Op::Loan(fact)) = ops
                .iter_mut()
                .rev()
                .find(|op| matches!(op, Op::Loan(l) if l.id == dep_loan))
            {
                *fact = self.loans[dep_loan].clone();
            }
            self.holders
                .get_mut(&held)
                .expect("holder")
                .assigned
                .push(dep_loan);
        }
        Ok(())
    }

    /// A reassigned reference binding keeps the loan it was declared with,
    /// which covers the place the binding first borrowed. The new reference
    /// must lie within that place. One borrowed through the binding extends
    /// its loan. Any other borrow of that place ends the held loan here; the
    /// new loan was already checked against every loan live at its creation.
    /// Returns whether the held loan ends.
    fn check_retargeted_reference(
        &self,
        name: &str,
        slot: u8,
        loan: usize,
        at: &Token,
        seen: &mut HashSet<usize>,
    ) -> Result<bool> {
        let held = self.reference_locals[&slot];
        // Only a loan widened by `bind_reference` protects every later target.
        if self.loans[held].precise {
            return Err(at.error(format!(
                "reference `{name}` was not declared as a `mut` reference binding and cannot be reassigned"
            )));
        }
        let mut ends = true;
        let mut ancestor = Some(loan);
        while let Some(id) = ancestor {
            if let Some(extra) = self.pipeline.extra_item_origins.get(&id)
                && seen.insert(id)
            {
                for &origin in extra {
                    ends &= self.check_retargeted_reference(name, slot, origin, at, seen)?;
                }
            }
            if id == held {
                return Ok(false);
            }
            ancestor = self.loans[id].parent;
        }
        let (old, new) = (&self.loans[held], &self.loans[loan]);
        if new.root != old.root
            && self
                .names
                .get(name)
                .is_some_and(|local| local.ty.lends_frame())
        {
            return Err(self.frame_retarget_error(name, Some(old.root), at));
        }
        if new.root != old.root {
            // Only an `Option` or `Result` holder can start without a borrow.
            let choose = match self.names.get(name).map(|local| &local.ty) {
                Some(ty @ Ty::Enum(t)) if t.is_option() => format!(
                    "; to choose between owners, start it empty, as in `mut {name}: {ty} = Nothing`"
                ),
                Some(ty @ Ty::Enum(t)) if t.is_result() => format!(
                    "; to choose between owners, start it empty, as in `mut {name}: {ty} = Err(error)`"
                ),
                _ => String::new(),
            };
            return Err(at.error(format!(
                "reference binding `{name}` can be reassigned only to a reference into the owner it first borrowed{choose}"
            )));
        }
        if !new.fields.starts_with(&old.fields) {
            return Err(at.error(format!(
                "reference binding `{name}` can be reassigned only to a reference within the place it first borrowed"
            )));
        }
        Ok(ends)
    }

    /// A generator binding keeps the loans of the frame it first held, so it
    /// cannot take one borrowing another owner (issue #899).
    #[inline(never)]
    fn frame_retarget_error(&self, name: &str, root: Option<u8>, at: &Token) -> Box<dyn Error> {
        let owner = match root.and_then(|root| self.slot_names.get(usize::from(root))) {
            Some(Some(owner)) => format!("`{owner}`"),
            _ => "its source".into(),
        };
        at.error(format!(
            "`{name}` holds a generator that borrows {owner}; a generator borrowing another owner needs a new binding"
        ))
    }

    /// Gives a just-lowered success payload `arg` of type `ty` its own loan
    /// when it carries a reference, so the enclosing `Some(...)` or `Ok(...)`
    /// holds the loan as a reference binding would. The new loan is the last
    /// one emitted, which is where [`Self::reference_origin`] finds it.
    pub(super) fn carried_payload(&mut self, arg: &Expr, ty: &Ty, ops: &mut Vec<Op>) -> Result<()> {
        if !ty.carries_loan() || loan_free(arg) {
            return Ok(());
        }
        let parent = self.reference_origin(arg, ops)?;
        self.new_loan(
            self.loans[parent].root,
            ty.carries_mutable_loan(),
            Some(parent),
            ops,
        );
        Ok(())
    }

    pub(super) fn reference_origin(&self, e: &Expr, ops: &[Op]) -> Result<usize> {
        if let Expression::Name(name) = &ungroup(e).kind
            && let Some(local) = self.names.get(name)
            && let Some(id) = self.reference_locals.get(&local.slot)
        {
            return Ok(*id);
        }
        if (self.capture_index(e)
            || matches!(&ungroup(e).kind, Expression::Unary(op, _) if op == "&" || op == "&mut")
            || matches!(
                &ungroup(e).kind,
                Expression::Call(..)
                    | Expression::Collection {
                        kind: "generator" | "list",
                        ..
                    }
                    | Expression::Index(..)
                    | Expression::Slice(..)
                    | Expression::Block(..)
                    | Expression::Match(..)
                    | Expression::Conditional { .. }
                    | Expression::GenericCall(..)
                    | Expression::Method(..)
                    | Expression::GenericMethod(..)
                    | Expression::Invoke(..)
                    | Expression::Try(..)
            )
            || matches!(&ungroup(e).kind, Expression::Member(..))
                && matches!(self.place_type(e), Some(Ty::Ref(..) | Ty::View(..))))
            && let Some(id) = ops.iter().rev().find_map(|op| {
                if let Op::Loan(l) = op {
                    Some(l.id)
                } else {
                    None
                }
            })
        {
            return Ok(id);
        }
        Err(e.at.error("reference result requires a named reference, direct borrow, or reference-returning call"))
    }

    /// Lowers an `if`, `match` or conditional expression with `arms` arms used as a value with
    /// `lower`. A value of a reference-carrying type gets a join loan,
    /// created after the arms and rooted at a hidden referent like an empty
    /// holder's. It is a holder that started empty and was assigned each
    /// borrowing arm value: a use keeps every one of them borrowed, and a
    /// return checks each against the origin parameter. Arms may borrow
    /// different owners.
    ///
    /// The ids of the join and of one loan per arm are reserved first, so
    /// each arm can end the other arms' loans after its value: the value an
    /// evaluation produces holds only the loan of the arm that ran, and an
    /// earlier evaluation's loans are not carried into a later one (see
    /// [`Loan::holder`](crate::ownership::Loan::holder) for when such an end
    /// is ignored).
    pub(super) fn branch_value(
        &mut self,
        at: &Token,
        arms: usize,
        ops: &mut Vec<Op>,
        lower: impl FnOnce(&mut Self, &mut Vec<Op>) -> Result<super::BlockResult>,
    ) -> Result<super::BlockResult> {
        let join = self.new_loan(0, false, None, &mut Vec::new());
        let reserved = (0..arms)
            .map(|_| self.new_loan(0, false, None, &mut Vec::new()))
            .collect();
        self.branch_joins.push(BranchJoin {
            join,
            reserved,
            next: 0,
            assigned: Vec::new(),
            kind: match self.branch_adapter.take() {
                Some(method) => crate::ownership::Joined::Method(method),
                None if at.is("with") => crate::ownership::Joined::With,
                None => crate::ownership::Joined::Arm,
            },
        });
        let result = lower(self, ops);
        let branch = self.branch_joins.pop().expect("pushed above");
        let result = result?;
        if let super::BlockResult::Continues(Some(ty)) = &result
            && BranchJoin::carries(ty)
        {
            let referent = self.absent_referent(at)?;
            // A borrowing frame's arms may borrow mutably.
            let mutable = ty.carries_mutable_loan()
                || (ty.lends_frame() && branch.assigned.iter().any(|&id| self.loans[id].mutable));
            let loan = &mut self.loans[join];
            loan.root = referent;
            loan.mutable = mutable;
            loan.dependencies.clear();
            ops.push(Op::Loan(loan.clone()));
            if !branch.assigned.is_empty() {
                self.holders.insert(
                    join,
                    Holder {
                        assigned: branch.assigned,
                        ..Default::default()
                    },
                );
            }
        }
        Ok(result)
    }

    /// Emits the conditional expression `e`, whose operands `yes` and `no`
    /// were lowered into `a` and `b` and joined as `ty`. A reference joins
    /// both operands' owners as an `if` block's arms do (issue #897).
    pub(super) fn conditional_value(
        &mut self,
        e: &Expr,
        (yes, no): (&Expr, &Expr),
        owned: (bool, bool),
        (mut a, mut b): (Vec<Op>, Vec<Op>),
        ty: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if matches!(ty, Some(Ty::View(..))) {
            return Err(e.at.error("conditional expressions cannot produce slice views; select an owning value or branch around the view's use"));
        }
        // A dictionary view has no join loan to keep its owners borrowed.
        // A borrowing closure needs none: its capture loans follow the move.
        if matches!(ty, Some(Ty::KeyView(_) | Ty::DictView(..))) {
            return Err(e.at.error("a conditional expression cannot produce a dictionary view; produce an owned value, or choose with an `if` statement that assigns or returns each value"));
        }
        if !ty.as_ref().is_some_and(BranchJoin::carries) {
            ops.push(super::branch(a, b));
            return Ok(ty);
        }
        let joined = self.branch_value(&e.at, 2, ops, |lower, ops| {
            // An owned generator arm holds no loan, as in a `match` value.
            if !owned.0 && !lower.owned_frame_value(yes) {
                lower.branch_arm_value(yes, &mut a)?;
            }
            if !owned.1 && !lower.owned_frame_value(no) {
                lower.branch_arm_value(no, &mut b)?;
            }
            ops.push(super::branch(a, b));
            Ok(super::BlockResult::Continues(ty))
        })?;
        let super::BlockResult::Continues(ty) = joined else {
            unreachable!("a conditional expression continues")
        };
        Ok(ty)
    }

    /// Records the final value `e`, of a reference-carrying type, of an
    /// arm of the innermost [`Self::branch_value`], then ends the loans of
    /// its other arms.
    pub(super) fn branch_arm_value(&mut self, e: &Expr, ops: &mut Vec<Op>) -> Result<()> {
        let branch = self.branch_joins.last_mut().expect("inside a branch value");
        let arm = branch.next;
        branch.next += 1;
        let own = branch.reserved.get(arm).copied();
        if !loan_free(e) {
            let origin = self.reference_origin(e, ops)?;
            let branch = self.branch_joins.last().expect("inside a branch value");
            let (join, kind) = (branch.join, branch.kind);
            let mutable = self.loans[origin].mutable;
            let fresh = self.new_loan(self.loans[origin].root, mutable, Some(origin), ops);
            // An arm past the reserved count keeps its fresh id, and the
            // other arms do not end it.
            let id = own.unwrap_or(fresh);
            let mut loan = self.loans[fresh].clone();
            loan.id = id;
            loan.holder = Some(crate::ownership::Assigned { holder: join, kind });
            if let Some(Op::Loan(fact)) = ops.last_mut() {
                *fact = loan.clone();
            }
            self.loans[id] = loan;
            self.branch_joins
                .last_mut()
                .expect("inside a branch value")
                .assigned
                .push(id);
        }
        let branch = self.branch_joins.last().expect("inside a branch value");
        ops.extend(
            branch
                .reserved
                .iter()
                .filter(|&&id| Some(id) != own)
                .map(|&id| Op::EndLoan(id)),
        );
        Ok(())
    }

    /// Gives the value just produced from the borrows `origins`, which may
    /// borrow different owners, a join loan like [`Self::branch_value`]'s:
    /// a use of the value keeps every origin borrowed.
    pub(super) fn fallback_value(
        &mut self,
        at: &Token,
        origins: &[usize],
        mutable: bool,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let join = self.new_loan(0, false, None, &mut Vec::new());
        let mut assigned = Vec::with_capacity(origins.len());
        for &origin in origins {
            let id = self.new_loan(self.loans[origin].root, mutable, Some(origin), ops);
            self.loans[id].holder = Some(crate::ownership::Assigned {
                holder: join,
                kind: crate::ownership::Joined::Fallback,
            });
            if let Some(Op::Loan(fact)) = ops.last_mut() {
                *fact = self.loans[id].clone();
            }
            assigned.push(id);
        }
        let referent = self.absent_referent(at)?;
        let loan = &mut self.loans[join];
        loan.root = referent;
        loan.mutable = mutable;
        loan.dependencies.clear();
        ops.push(Op::Loan(loan.clone()));
        self.holders.insert(
            join,
            Holder {
                assigned,
                ..Default::default()
            },
        );
        Ok(())
    }

    /// The loan of a binding of the borrowing generator `value`, derived from
    /// the loan its frame keeps.
    #[inline(never)]
    fn lending_frame_binding(&mut self, value: &Expr, ops: &mut Vec<Op>) -> Option<usize> {
        let parent = self.reference_origin(value, ops).ok()?;
        let mutable = self.loans[parent].mutable;
        Some(self.new_loan(self.loans[parent].root, mutable, Some(parent), ops))
    }

    /// Keeps the loan of a reference or borrowing generator returned as the
    /// final expression `e` of a block live past cleanup. Outlined: blocks
    /// lower recursively.
    #[inline(never)]
    pub(super) fn use_returned_loan(
        &mut self,
        e: &Expr,
        ty: Option<&Ty>,
        function: bool,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        if self.return_origin.is_some() && ty.is_some_and(Ty::carries_loan) && !loan_free(e) {
            let loan = self.check_return_reference(e, ops)?;
            // As in a `return` statement, a value from a started-empty
            // holder borrows only the origin parameter, which outlives the
            // frame.
            if !self.absent_loan(loan) {
                ops.push(Op::UseLoan(loan));
            }
        }
        if function
            && self.yield_type.is_none()
            && ty.is_some_and(Ty::lends_frame)
            && !self.owned_frame_value(e)
        {
            let loan = self.check_returned_frame(e, ops)?;
            ops.push(Op::UseLoan(loan));
        }
        Ok(())
    }

    /// Whether `e`, returned where the function's generator type borrows,
    /// is an arm producing an owned frame: a call to a function whose
    /// generator owns its state, or a binding of one. It holds no loan to
    /// check (issue #899).
    pub(super) fn owned_frame_value(&self, e: &Expr) -> bool {
        let e = ungroup(e);
        match &e.kind {
            // The joined type may borrow even when this particular
            // expression's synthesized producer owns all its inputs.
            Expression::Collection {
                kind: "generator", ..
            } => self.joins.owned_expressions.contains(&e.at.position()),
            // A function taking a generator specializes per argument, and
            // wrapping a borrowing generator makes its frame borrow too.
            Expression::Call(name, _) => self.sigs.get(name).is_some_and(|sig| {
                owned_frame(&sig.outputs.first().cloned())
                    && !sig.inputs.iter().any(|(_, ty)| ty.unresolved_generator())
            }),
            // A binding declared with an owned frame cannot later be
            // assigned a borrowing one (rejected in `assign`), so its
            // declared type is what it holds.
            Expression::Name(name) => self.names.get(name).is_some_and(|local| {
                matches!(local.ty, Ty::Generator(_))
                    && !local.ty.lends_frame()
                    && !self.reference_locals.contains_key(&local.slot)
            }),
            _ => false,
        }
    }

    /// The loan of a returned generator `e` whose frame borrows, after
    /// checking that it and every loan it keeps borrow only the caller's
    /// data through reference parameters (issue #899).
    #[inline(never)]
    pub(super) fn check_returned_frame(&mut self, e: &Expr, ops: &[Op]) -> Result<usize> {
        let id = self
            .reference_origin(e, ops)
            .map_err(|_| e.at.error(RETURNED_FRAME_ORIGIN))?;
        self.check_frame_sources(id, &e.at)?;
        Ok(id)
    }

    fn check_frame_sources(&mut self, id: usize, at: &Token) -> Result<()> {
        // A frame can come through nested choices or keep several arguments.
        // Follow every holder and dependency to its backing storage.
        let mut pending = vec![id];
        let mut seen = HashSet::default();
        while let Some(loan) = pending.pop() {
            if !seen.insert(loan) {
                continue;
            }
            let fact = &self.loans[loan];
            if !self.absent_loan(loan)
                && !self.parameter_referents.contains(&fact.root)
                && !self.parameter_type(fact.root).is_some_and(lends)
            {
                return Err(at.error(RETURNED_FRAME_ORIGIN));
            }
            pending.extend(fact.parent);
            pending.extend(&fact.dependencies);
            if let Some(holder) = self.holders.get_mut(&loan) {
                holder.returned_in_frame = true;
                pending.extend(&holder.assigned);
            }
        }
        Ok(())
    }

    pub(super) fn check_return_reference(&mut self, e: &Expr, ops: &[Op]) -> Result<usize> {
        let id = self.reference_origin(e, ops)?;
        self.check_returned_value(id, &e.at)?;
        Ok(id)
    }

    /// The declaration loan of the started-empty `mut` holder that `loan`
    /// is a use of, or derives from through calls and copies.
    pub(super) fn holder_of(&self, loan: usize) -> Option<usize> {
        let mut ancestor = Some(loan);
        while let Some(id) = ancestor {
            if self.holders.contains_key(&id) {
                return Some(id);
            }
            ancestor = self.loans[id].parent.or_else(|| self.held_origin(id));
        }
        None
    }

    /// For a loan taken through a held reference that roots its borrows
    /// (see [`Lower::root_held`]), the loan that reference holds. The loan
    /// points into what the held one borrows, so a check of where a
    /// reference comes from continues there.
    fn held_origin(&self, loan: usize) -> Option<usize> {
        self.held_origins.get(&self.loans[loan].root).copied()
    }

    /// Checks that a value with loan `id`, returned at `at`, borrows from
    /// the function's origin parameter. A value from a started-empty holder
    /// can be any value assigned to it, before or after the `return` in a
    /// loop, so each is checked, and later ones as they are assigned.
    fn check_returned_value(&mut self, id: usize, at: &Token) -> Result<()> {
        let mut ancestor = Some(id);
        let mut decl = None;
        while let Some(loan) = ancestor {
            if self.pipeline.lent_item_loans.contains(&loan) {
                return Err(at.error(
                    "an item of a lent pipeline cannot be returned: it borrows the caller's source only for this call; return an owned copy",
                ));
            }
            // Both inputs can reborrow the same selection. Visit each
            // additional branch once, even through nested calls.
            if let Some(extra) = self.pipeline.extra_item_origins.get(&loan)
                && self.returned_sources.checked_selections.insert(loan)
            {
                for origin in extra.clone() {
                    self.check_returned_value(origin, at)?;
                }
            }
            if self.holders.contains_key(&loan) {
                decl = Some(loan);
                break;
            }
            ancestor = self.loans[loan].parent.or_else(|| self.held_origin(loan));
        }
        let Some(decl) = decl else {
            if self.absent_loan(id) {
                // `Nothing` or `Err`: no reference exists.
                return Ok(());
            }
            return self.check_returned_loan(id, at);
        };
        let holder = self.holders.get_mut(&decl).expect("holder");
        if std::mem::replace(&mut holder.returned, true) {
            return Ok(());
        }
        for (index, assigned) in holder.assigned.clone().into_iter().enumerate() {
            use crate::ownership::Joined;
            let kind = self.loans[assigned].holder.map(|joined| joined.kind);
            // An `unwrap_or` join holds the receiver's loan, then the default's.
            let operand = match kind {
                Some(Joined::Fallback) if index == 0 => "value of `unwrap_or`".to_string(),
                Some(Joined::Fallback) => "default of `unwrap_or`".to_string(),
                // Its `match` lists the payload's arm first.
                Some(Joined::Method(method)) if index == 0 => {
                    format!("mapped payload of `{}`", method.name())
                }
                Some(Joined::Method(crate::ownership::Adapter::MapOr)) => {
                    "default of `map_or`".to_string()
                }
                Some(Joined::Method(method)) => format!("fallback of `{}`", method.name()),
                _ => String::new(),
            };
            let checked = self.check_returned_value(assigned, at);
            if !operand.is_empty() && checked.is_err() {
                let origin = self
                    .return_origin
                    .and_then(|slot| self.slot_names.get(slot as usize).cloned().flatten());
                return Err(at.error(match origin {
                    Some(origin) => format!(
                        "returned reference must originate from the first reference parameter, `{origin}`; the {operand} must also borrow from `{origin}`"
                    ),
                    None => format!("returned reference must originate from the first reference parameter; the {operand} must also borrow from it"),
                }));
            }
            checked?;
        }
        // A holder declared with another holder's value also returns it.
        match self.loans[decl].parent {
            Some(parent) => self.check_returned_value(parent, at),
            None => Ok(()),
        }
    }

    /// Checks that loan `id`, of a reference returned at `at`, borrows from
    /// the function's origin parameter.
    fn check_returned_loan(&mut self, id: usize, at: &Token) -> Result<()> {
        let mut ancestor = Some(id);
        while let Some(loan) = ancestor {
            if self.pipeline.lent_item_loans.contains(&loan) {
                return Err(at.error(
                    "an item of a lent pipeline cannot be returned: it borrows the caller's source only for this call; return an owned copy",
                ));
            }
            ancestor = self.loans[loan].parent;
        }
        if let Some(held) = self.held_origin(id) {
            return self.check_returned_loan(held, at);
        }
        let root = self.loans[id].root;
        let Some(origin) = self.return_origin else {
            return Ok(());
        };
        let origin_param = self
            .referent_parameters
            .get(&origin)
            .copied()
            .unwrap_or(origin);
        let param_slot = self.referent_parameters.get(&root).copied().or_else(|| {
            self.sigs
                .get(&self.function_name)
                .and_then(|sig| sig.inputs.get(root as usize))
                .is_some_and(|(_, ty)| matches!(ty, Ty::Ref(..) | Ty::View(..)))
                .then_some(root)
        });
        if root == origin
            || self.item_referents.get(&origin) == Some(&root)
            || param_slot == Some(origin_param)
        {
            self.returned_sources.declared = true;
            return Ok(());
        }
        let Some(param_slot) = param_slot else {
            let mut message = self.return_origin_message();
            if let Some(Some(name)) = self.slot_names.get(root as usize) {
                message.push_str(&format!("; `{name}` is owned by this call"));
            }
            return Err(at.error(format!("{message}; return an owned value instead")));
        };
        if !self
            .returned_sources
            .later
            .iter()
            .any(|(slot, _)| *slot == param_slot)
        {
            self.returned_sources.later.push((param_slot, at.clone()));
        }
        Ok(())
    }

    fn return_origin_message(&self) -> String {
        let mut message =
            String::from("returned reference must originate from the first reference parameter");
        if let Some(origin) = self.return_origin
            && let Some(Some(name)) = self.slot_names.get(origin as usize)
        {
            message.push_str(&format!(", `{name}`"));
        }
        message
    }

    fn return_parameter_error(&self, source: u8, at: &Token, other: Option<u8>) -> Box<dyn Error> {
        let mut message = self.return_origin_message();
        let name = |slot: u8| {
            self.slot_names
                .get(slot as usize)
                .and_then(Option::as_deref)
        };
        if let Some(source) = name(source) {
            message.push_str(&format!("; this one borrows `{source}`"));
            if let Some(other) = other.and_then(name) {
                message.push_str(&format!(
                    ". All returned borrows must come from one parameter, but the result can borrow `{source}` or `{other}`. Choose at the caller or return an owned value"
                ));
            } else if crate::record::is_method(&self.function_name) {
                message.push_str(". Return an owned value or use a free function");
            } else if self.returned_sources.recursive
                || self.generics.defaults.contains_key(&self.function_name)
            {
                // A reordered signature can change a recursive call's origin
                // or put a default before a required argument.
                message.push_str(". Borrow the first parameter or return an owned value");
            } else {
                message.push_str(&format!(": make `{source}` the first reference parameter"));
            }
        }
        at.error(message)
    }

    /// Returns the extra argument loans of a directly called function beyond
    /// its declared first origin. A provisional answer causes the enclosing
    /// body to be lowered again.
    pub(super) fn extra_return_origins(&mut self, name: &str, at: &Token) -> Result<Vec<usize>> {
        let Some(sig) = self.sigs.get(name) else {
            // An indirect call has only its Callable signature.
            return Ok(Vec::new());
        };
        if !may_infer_multiple_origins(sig)
            || sig.inputs.iter().any(|(_, ty)| ty.unresolved_generator())
        {
            return Ok(Vec::new());
        }
        let symbol = self.sigs.symbol(name).expect("a registered function");
        if self.sigs.lowered(symbol) {
            return Ok(self
                .sigs
                .extra_return_origins
                .get(&symbol)
                .cloned()
                .unwrap_or_default());
        }
        if self.operand_memo.is_some() {
            return Ok(Vec::new());
        }
        // A recursive cycle may rely on the usual first-input contract,
        // but cannot infer multiple origins from an unfinished body.
        if self.generics.active.contains(&symbol) {
            self.generics.recursive_origins.insert(symbol);
            if symbol != self.symbol {
                self.generics
                    .recursive_origins
                    .extend(&self.generics.origin_path);
                self.generics.recursive_origins.insert(self.symbol);
            }
        } else if let Some(start) = self.generics.origin_path.iter().position(|&s| s == symbol) {
            self.generics
                .recursive_origins
                .extend(&self.generics.origin_path[start..]);
            self.generics.recursive_origins.insert(self.symbol);
        } else {
            let outer = self.generics.required.get(&self.symbol).cloned();
            self.generics
                .demand_method(name, || Some(at.position()), outer.as_ref());
            self.generics.claim_deferred_std(symbol, self.sigs);
            let Some(body) = self
                .sigs
                .declared_at(symbol)
                .and_then(|d| d.function.clone())
            else {
                // Foreign, synthetic, or adapter functions have no Plenty body
                // to infer extra origins from and keep the single-origin rule.
                return Ok(Vec::new());
            };
            // Resolve one level immediately to avoid repeating the common
            // case of a call to a later helper. Deeper chains use the
            // worklist so stack usage is independent of declaration depth.
            if self.generics.active.len() == 1 && self.generics.origin_path.is_empty() {
                lower_function(
                    symbol,
                    body,
                    self.heap,
                    self.sigs,
                    self.generics,
                    self.aliases,
                    self.access,
                )?;
                return Ok(self
                    .sigs
                    .extra_return_origins
                    .get(&symbol)
                    .cloned()
                    .unwrap_or_default());
            }
            self.generics.pending_origins.push(symbol);
        }
        Ok(Vec::new())
    }

    pub(super) fn finish_returned_sources(&mut self, sig: &FnSig) -> Result<()> {
        if self.returned_sources.later.is_empty() {
            return Ok(());
        }
        let declared = self.returned_sources.declared;
        let mutable = sig.outputs.first().is_some_and(Ty::carries_mutable_loan);
        let valid_extra = |slot: u8| {
            sig.inputs
                .get(slot as usize)
                .is_some_and(|(_, ty)| returns_through(ty) && (!mutable || lends_mutably(ty)))
        };
        if declared
            && may_infer_multiple_origins(sig)
            && self
                .returned_sources
                .later
                .iter()
                .all(|(slot, _)| valid_extra(*slot))
        {
            if self.generics.recursive_origins.contains(&self.symbol) {
                let (_, at) = &self.returned_sources.later[0];
                return Err(at.error(
                    "a recursive call cannot infer multiple origins for a returned borrow",
                ));
            }
            let mut indices: Vec<usize> = self
                .returned_sources
                .later
                .iter()
                .map(|(source, _)| {
                    sig.inputs[..*source as usize]
                        .iter()
                        .filter(|(_, ty)| returns_through(ty))
                        .count()
                })
                .collect();
            indices.sort_unstable();
            indices.dedup();
            self.sigs.extra_return_origins.insert(self.symbol, indices);
            return Ok(());
        }
        let (source, at) = &self.returned_sources.later[0];
        let other = self
            .return_origin
            .filter(|_| declared)
            .or_else(|| self.returned_sources.later.get(1).map(|(slot, _)| *slot));
        Err(self.return_parameter_error(*source, at, other))
    }

    pub(super) fn call_reference_result(
        &mut self,
        name: &str,
        sig: &FnSig,
        loans: &[usize],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        if sig.outputs.first().is_some_and(Ty::lends_frame) {
            self.lending_frame_result(loans, ops);
            return Ok(());
        }
        if let Some(output) = sig.outputs.first().filter(|ty| ty.carries_loan()) {
            if self.generics.wrapped(name).unwrap_or(name) == self.function_name {
                self.returned_sources.recursive = true;
            }
            // The signature check guarantees an origin parameter, and each
            // call path records its argument's loan (issue #921).
            let origin = self
                .generics
                .return_origin_parameter(name, &sig.inputs)
                .map(|index| {
                    sig.inputs[..index]
                        .iter()
                        .filter(|(_, ty)| returns_through(ty))
                        .count()
                })
                .unwrap_or(0);
            let Some(&parent) = loans.get(origin) else {
                return Err(at.error(
                    "internal compiler error: a reference-returning call has no origin argument loan",
                ));
            };
            let mutable = output.carries_mutable_loan();
            let id = self.new_loan(self.loans[parent].root, mutable, Some(parent), ops);
            let extra = self.extra_return_origins(name, at)?;
            let mut extra_loans = Vec::with_capacity(extra.len());
            for index in extra {
                if index == origin {
                    continue;
                }
                let &additional = loans.get(index).ok_or_else(|| {
                    at.error("internal compiler error: missing additional argument loan")
                })?;
                self.loans[id].dependencies.push(additional);
                extra_loans.push(additional);
            }
            if !extra_loans.is_empty() {
                self.pipeline.extra_item_origins.insert(id, extra_loans);
                self.loans[id].precise = false;
            }
            let strict_receiver = sig.inputs.first().is_some_and(|(parameter, ty)| {
                parameter == "self" && matches!(ty, Ty::Ref(inner, _) if inner.is_view_class())
            });
            if let Some(fields) = self
                .sigs
                .returned_fields(name)
                .filter(|_| self.loans[id].precise && !strict_receiver)
            {
                self.loans[id].fields.extend(fields);
            } else {
                self.loans[id].precise = false;
            }
            if let Some(Op::Loan(fact)) = ops.last_mut() {
                *fact = self.loans[id].clone();
            }
        }
        Ok(())
    }

    /// Gives a call's generator result, whose frame keeps every borrowed
    /// argument, a loan derived from the first argument loan that keeps the
    /// others live: the frame may read through any of them until its last
    /// use (issue #899).
    #[inline(never)]
    pub(super) fn lending_frame_result(&mut self, loans: &[usize], ops: &mut Vec<Op>) {
        let Some((&first, rest)) = loans.split_first() else {
            return;
        };
        let (root, mutable) = (self.loans[first].root, self.loans[first].mutable);
        let id = self.new_loan(root, mutable, Some(first), ops);
        self.loans[id].precise = false;
        for &other in rest {
            let inherited = self.loans[other].dependencies.clone();
            self.loans[id].dependencies.push(other);
            self.loans[id].dependencies.extend(inherited);
        }
        if !rest.is_empty() {
            self.pipeline.extra_item_origins.insert(id, rest.to_vec());
        }
        if let Some(Op::Loan(fact)) = ops.last_mut() {
            *fact = self.loans[id].clone();
        }
    }

    /// Derives a loan for a value read or copied out of a borrowing list
    /// (`list[&T]`, `list[&[T]]`, `list[&strview]`). For a local list binding,
    /// derive from its carried holder loan so the list container itself is free
    /// to mutate or drop while the extracted borrow keeps the underlying
    /// sources alive. For a borrowed `&list[...]` parameter or reference,
    /// derive from the borrow loan so the caller's list and its sources stay
    /// alive.
    pub(super) fn view_list_origin(
        &mut self,
        base: &Expr,
        loans: &[usize],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<usize> {
        let place = match &ungroup(base).kind {
            Expression::Unary(op, inner) if op == "&" || op == "&mut" => ungroup(inner),
            _ => ungroup(base),
        };
        let parent = if let Expression::Name(name) = &place.kind
            && let Some(local) = self.names.get(name)
            && local.ty.is_view_list()
            && let Some(&carried) = self.reference_locals.get(&local.slot)
        {
            carried
        } else if let Some(&loan) = loans.first() {
            loan
        } else {
            self.reference_origin(base, ops)?
        };
        let id = self.new_loan(self.loans[parent].root, false, Some(parent), ops);
        self.loans[id].precise = false;
        if let Some(Op::Loan(fact)) = ops.last_mut() {
            *fact = self.loans[id].clone();
        }
        let _ = at;
        Ok(id)
    }

    /// Attaches an inserted element's loan to a local mutable view list's
    /// holder loan. Rejects full-expression temporaries and fails closed if
    /// the target has no mutable holder loan.
    pub(super) fn record_view_list_element(
        &mut self,
        list_loan: usize,
        elem_loan: usize,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        self.check_stored_reference(elem_loan, at)?;
        let root = self.loans[list_loan].root;
        let Some(&held) = self.reference_locals.get(&root) else {
            return Err(at.error(
                "cannot insert borrowed elements into this list: mutable insertion requires a local `mut` list binding",
            ));
        };
        if !self.absent_loan(held) || self.loans[held].precise {
            return Err(at.error(
                "cannot insert borrowed elements into this list: mutable insertion requires a local `mut` list binding",
            ));
        }
        self.assign_holder(held, elem_loan, at, ops)
    }

    /// Lowers an element being placed into a borrowing list (`[a, b]?`,
    /// `append`, `xs[i] = v`), supporting view coercion and capturing the
    /// element's loan.
    pub(super) fn lower_view_list_element(
        &mut self,
        arg: &Expr,
        expected: Option<Ty>,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, usize)> {
        match expected {
            Some(Ty::View(element, false)) => {
                let text = *element == Ty::Text;
                let hint = (!text).then_some(&element);
                self.view_call_argument(arg, false, text, false, hint, ops)
            }
            Some(Ty::Ref(inner, false)) => {
                self.call_borrow(arg, false, Some((*inner).clone()), ops)
            }
            expected => {
                let (ty, loan) = self.binding_value(arg, expected, ops)?;
                let loan = match loan {
                    Some(loan) => loan,
                    None => self.reference_origin(arg, ops)?,
                };
                Ok((ty, loan))
            }
        }
    }

    pub(super) fn new_loan(
        &mut self,
        root: u8,
        mutable: bool,
        parent: Option<usize>,
        ops: &mut Vec<Op>,
    ) -> usize {
        let id = self.loans.len();
        let dependencies = if let Some(parent) = parent {
            self.loans[parent].dependencies.clone()
        } else {
            self.names
                .values()
                .find(|local| local.slot == root)
                .map(|local| &local.ty)
                .or_else(|| {
                    (root as usize)
                        .checked_sub(self.parameters)
                        .and_then(|i| self.locals.get(i))
                })
                .and_then(|ty| match ty {
                    Ty::Closure(t) => self.closure_loans.get(&t.name).cloned(),
                    // Borrowing a generator, view class, or view list keeps its loan.
                    ty if ty.lends_frame() || ty.is_view_class() || ty.is_view_list() => {
                        self.reference_locals.get(&root).map(|&loan| {
                            let mut loans = vec![loan];
                            loans.extend_from_slice(&self.loans[loan].dependencies);
                            loans
                        })
                    }
                    _ => None,
                })
                .unwrap_or_default()
        };
        let loan = crate::ownership::Loan {
            dependencies,
            id,
            root,
            fields: parent
                .map(|id| self.loans[id].fields.clone())
                .unwrap_or_default(),
            precise: parent.is_none_or(|id| self.loans[id].precise),
            mutable,
            parent,
            through: parent.and_then(|id| self.loans[id].binding.or(self.loans[id].through)),
            binding: None,
            retargetable: false,
            holder: None,
        };
        self.loans.push(loan.clone());
        ops.push(Op::Loan(loan));
        id
    }
    pub(super) fn end_reads(loans: Vec<usize>, ops: &mut Vec<Op>) {
        ops.extend(loans.into_iter().map(Op::UseLoan));
    }
    /// Observe through the reference that produced a value when the operation
    /// only needs its metadata. Keep the same loan live through the query.
    pub(super) fn query_read_ref(operand: Ty, borrowed: Op, ops: &mut Vec<Op>) -> bool {
        let read = ops.len()
            - ops
                .iter()
                .rev()
                .take_while(|op| matches!(op, Op::UseLoan(_)))
                .count();
        if read == 0 || !matches!(&ops[read - 1], Op::ReadRef(ty) if ty == &operand) {
            return false;
        }
        let loans = ops.split_off(read);
        ops.pop();
        ops.push(Op::Reborrow(Ty::Ref(Ty::arc(operand), false)));
        ops.push(borrowed);
        ops.extend(loans);
        true
    }

    pub(super) fn push_query(operation: CollectionOp, ops: &mut Vec<Op>) {
        if let Some(query) = crate::collection::Query::of(&operation)
            && Self::query_read_ref(
                query.operand(),
                Op::Collection(CollectionOp::QueryRef(query)),
                ops,
            )
        {
            return;
        }
        ops.push(Op::Collection(operation));
    }
    /// Reading a reference-carrying local reads through the loan it holds,
    /// so it conflicts with a live exclusive reborrow of that loan, such as
    /// a `&mut` payload matched out of it (issue #901).
    pub(super) fn use_carried(&self, local: &Local, ops: &mut Vec<Op>) {
        if local.ty.carried_reference().is_some()
            && let Some(&loan) = self.reference_locals.get(&local.slot)
        {
            ops.push(Op::Access(self.loans[loan].root, false, Some(loan)));
            ops.push(Op::UseLoan(loan));
        }
    }

    /// The loan held by a local whose type borrows. Binding such a local
    /// records its loan, so a missing one is an error in this compiler.
    fn local_origin(&self, local: &Local, at: &Token) -> Result<usize> {
        self.reference_locals
            .get(&local.slot)
            .copied()
            .ok_or_else(|| at.error("reference origin unavailable"))
    }

    fn named_place(&self, e: &Expr) -> Result<Local> {
        match &e.kind {
            Expression::Group(e) => self.named_place(e),
            Expression::Name(name) => {
                let local = self.names.get(name).cloned().ok_or_else(|| e.at.error(self.unknown_binding(name)))?;
                if matches!(local.ty, Ty::Task(_)) {
                    return Err(e.at.error("scoped tasks cannot be borrowed or stored; use task.join()"));
                }
                Ok(local)
            }
            _ => Err(e.at.error("borrowing requires a named binding; element and temporary references are not supported yet")),
        }
    }
    pub(super) fn borrow(
        &mut self,
        e: &Expr,
        mutable: bool,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, usize)> {
        if self.clist_projection(e)?.is_some() {
            return Err(e.at.error("packed clist fields cannot be borrowed; read the scalar value or use column iteration"));
        }
        if self.is_pipeline(e) && !self.is_dictionary_projection(e) {
            return Err(e.at.error(
                "an iterator pipeline can only be lent, as `&mut p` to a `&mut Iter[T]` parameter",
            ));
        }
        self.ide_member(e);
        // A mutable borrow through a static dictionary's `d[k]` is rejected
        // below, so only a shared one needs its indices evaluated once.
        if !mutable && let Some(held) = self.held_path(e, ops)? {
            return self.borrow(&held, false, ops);
        }
        // Named projections evaluate keys in source order before borrowing the
        // owner, just like assignment. This permits an exclusive projection's
        // index to read its owner and keeps element addresses out of user calls.
        let mut slots = Vec::new();
        let mut prepared = if self.place_type(e).is_some() && self.computed_indices(e) {
            self.access_indices(e, &mut slots, ops, false)?;
            Some(slots.iter())
        } else {
            None
        };
        let (ty, mut loan) = self.borrow_with_indices(e, mutable, &mut prepared, ops)?;
        // Index expressions can emit unrelated loans after the projection's
        // loan. Publish a child of the actual projection so reference_origin
        // finds the value's origin, while its parent stays live across indexing
        // (and prevents index-side calls from invalidating the element address).
        if ops.iter().rev().find_map(|op| match op {
            Op::Loan(fact) => Some(fact.id),
            _ => None,
        }) != Some(loan)
        {
            loan = self.new_loan(self.loans[loan].root, mutable, Some(loan), ops);
        }
        Ok((ty, loan))
    }

    /// Literal and scalar-local indices emit no loans or user calls. Keep
    /// their direct projection shape for in-place reads and scalar replacement.
    pub(super) fn computed_indices(&self, e: &Expr) -> bool {
        match &ungroup(e).kind {
            Expression::Member(base, _, _) => self.computed_indices(base),
            Expression::Unary(op, base) if op == "*" => self.computed_indices(base),
            Expression::Index(base, index) => {
                self.computed_indices(base)
                    || !(slices::literal_bound(index).is_some()
                        || matches!(&ungroup(index).kind, Expression::Name(name)
                            if self.names.get(name).is_some_and(|local| local.ty == Ty::I64)))
            }
            _ => false,
        }
    }

    /// Save index values before taking an assignment loan. No element address
    /// survives evaluation of user code that could resize its enclosing owner.
    pub(super) fn assignment_indices(
        &mut self,
        e: &Expr,
        slots: &mut Vec<u8>,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        self.access_indices(e, slots, ops, true)
    }

    /// Save computed keys without borrowing their owners. Ordinary indexed
    /// assignment has additional collection-only restrictions; clist owner
    /// projections can pass through tuples and check mutability when borrowed.
    pub(super) fn access_indices(
        &mut self,
        e: &Expr,
        slots: &mut Vec<u8>,
        ops: &mut Vec<Op>,
        mutating: bool,
    ) -> Result<()> {
        match &ungroup(e).kind {
            Expression::Member(base, _, _) => self.access_indices(base, slots, ops, mutating),
            Expression::Unary(op, base) if op == "*" => {
                self.access_indices(base, slots, ops, mutating)
            }
            Expression::Index(..) if let Some(element) = self.storage_element(e) => {
                self.access_indices(&element, slots, ops, mutating)
            }
            Expression::Index(base, index) => {
                if mutating && matches!(self.place_type(base), Some(Ty::Shared(_))) {
                    return Err(e.at.error(shared::MUTATION));
                }
                self.access_indices(base, slots, ops, mutating)?;
                let container =
                    self.place_type(base)
                        .map(Ty::referent_or_self)
                        .map(|ty| match ty {
                            Ty::Shared(content) => (*content).clone(),
                            other => other,
                        });
                let key = match container {
                    // Tuple indices are compile-time projections, not consumed
                    // runtime keys. borrow_with_indices validates the literal.
                    Some(Ty::Enum(t)) if !mutating && t.tuple() => return Ok(()),
                    Some(Ty::List(_) | Ty::Array(..) | Ty::View(..) | Ty::Slots(..)) => Ty::I64,
                    Some(Ty::Dict(key, _)) => (*key).clone(),
                    Some(Ty::Enum(t)) if t.tuple() => {
                        return Err(e.at.error("tuples have no indexed assignment; assign through a component reference: `item = &mut pair[0]`, then `*item = value`"));
                    }
                    _ => return Err(e.at.error("indexed assignment requires a list")),
                };
                let (actual, reads) = self.observe_expected(index, Some(key.clone()), ops)?;
                self.same(Some(actual), Some(key.clone()), &index.at)?;
                let slot = self.slot(key, &index.at)?;
                ops.push(Op::StoreLocal(slot));
                Self::end_reads(reads, ops);
                slots.push(slot);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Whether `target` is `d[k]` on a dictionary place.
    pub(super) fn dict_index_target(&self, target: &Expr) -> bool {
        let Expression::Index(base, _) = &ungroup(target).kind else {
            return false;
        };
        match self.place_type(base).map(classes::unbox) {
            Some(Ty::Dict(..)) => true,
            Some(ty) => storage::static_keyed(&ty.referent_or_self()).is_some(),
            None => false,
        }
    }

    pub(super) fn borrow_with_indices(
        &mut self,
        e: &Expr,
        mutable: bool,
        indices: &mut Option<std::slice::Iter<'_, u8>>,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, usize)> {
        if let Some(call) = self.capture_read(e) {
            return self.borrow_with_indices(&call, mutable, indices, ops);
        }
        if self.text_bytes_receiver(e).is_some() {
            if mutable {
                return Err(e
                    .at
                    .error("string bytes are immutable; as_bytes() yields a shared byte view"));
            }
            return self.text_bytes_view(e, false, ops);
        }
        if let Expression::Slice(base, bounds) = &ungroup(e).kind {
            return self.slice_view(base, bounds, mutable, ops);
        }
        if let Some(element) = self.storage_element(e) {
            // A static dictionary's `d[k]` lends its value as `dict`'s does.
            if mutable && self.static_dict_index(e) {
                return Err(e.at.error(DICT_INDEX_BORROW));
            }
            return self.borrow_with_indices(&element, mutable, indices, ops);
        }
        if let Expression::Index(base, index) = &ungroup(e).kind {
            if matches!(self.place_type(base), Some(Ty::Shared(_))) {
                let element = Expr {
                    at: e.at.clone(),
                    kind: Expression::Index(Box::new(shared::content(base)), index.clone()),
                };
                return self.borrow_with_indices(&element, mutable, indices, ops);
            }
            let collection = self
                .place_type(base)
                .or_else(|| self.expression_type_hint(base))
                .map(Ty::referent_or_self)
                .ok_or_else(|| {
                    e.at.error("element borrowing requires a named collection or field")
                })?;
            if let Ty::Enum(t) = &collection
                && t.tuple()
            {
                let fields = &t.get().variants[0].fields;
                let index = slices::tuple_position(index, fields.len())?;
                let field = fields[index].clone();
                let (_, loan) = self.borrow_with_indices(base, mutable, indices, ops)?;
                if self.loans[loan].precise {
                    self.loans[loan].fields.push(index);
                    if let Some(Op::Loan(fact)) = ops
                        .iter_mut()
                        .rev()
                        .find(|op| matches!(op, Op::Loan(l) if l.id == loan))
                    {
                        *fact = self.loans[loan].clone();
                    }
                }
                ops.push(Op::Enum(crate::sum::EnumOp::FieldRef(
                    t.clone(),
                    0,
                    index,
                    mutable,
                )));
                return Ok((Ty::Ref(Ty::arc(field), mutable), loan));
            }
            if collection == text_view() {
                return Err(e.at.error(
                    "a `&strview` has no element slots to borrow; `v[i]` reads the scalar as a one-scalar `str`, and `&v[i:i + 1]` views it",
                ));
            }
            if let Ty::View(element, _) | Ty::Slots(element, _) = &collection {
                // A row's loan path extends its view's, so rows at distinct
                // literal indices are disjoint, as are distinct fields
                // borrowed through one row reference.
                let (view, loan) = if matches!(collection, Ty::Slots(..)) {
                    self.slots_view(base, &collection, mutable, indices, ops)?
                } else {
                    self.borrow_with_indices(base, mutable, indices, ops)?
                };
                let step = literal_index(&Ty::List(element.clone()), index)
                    .unwrap_or(crate::ownership::ANY_ELEMENT);
                self.refine_loan(loan, step, ops);
                if let Some(indices) = indices {
                    let slot = *indices.next().expect("prepared assignment index");
                    ops.push(Op::MoveLocal(slot));
                } else {
                    let actual = self.expr_expected(index, Some(Ty::I64), ops)?;
                    self.same(actual, Some(Ty::I64), &index.at)?;
                }
                self.mark(&e.at, ops);
                ops.push(Op::Collection(CollectionOp::ViewRow(view, mutable)));
                return Ok((Ty::Ref(element.clone(), mutable), loan));
            }
            let key = match &collection {
                Ty::List(element) if element.carries_loan() => {
                    return Err(e.at.error(
                        "cannot take a reference to a borrowed element; read `xs[i]` directly, which copies the shared borrow without copying its data",
                    ));
                }
                Ty::List(_) | Ty::Array(..) => Ty::I64,
                Ty::Dict(_, _) if mutable => return Err(e.at.error(DICT_INDEX_BORROW)),
                Ty::Dict(key, _) => (**key).clone(),
                _ => {
                    return Err(e
                        .at
                        .error("element references require a list or dictionary"));
                }
            };
            // Scalar rows are read and written by their own operations; see
            // `scalar_element_ref`. Caching borrows the list, so it comes first.
            let view = match &collection {
                Ty::List(element) if !(element.is_numeric() || **element == Ty::Bool) => {
                    self.indexed_list_view(base, &collection)?
                }
                _ => None,
            };
            let (_, loan) = if matches!(collection, Ty::Array(..))
                && !mutable
                && self.place_type(base).is_none()
            {
                self.shared_argument(base, Some(collection.clone()), ops)?
            } else {
                self.borrow_with_indices(base, mutable, indices, ops)?
            };
            // Only distinct literal list indices are proven disjoint. Other
            // element loans, and descendant projections, keep the whole
            // collection's footprint. Dictionary keys never refine a loan.
            match literal_index(&collection, index) {
                Some(step) if self.loans[loan].precise => self.loans[loan].fields.push(step),
                _ => self.loans[loan].precise = false,
            }
            for op in ops.iter_mut().rev() {
                if let Op::Loan(fact) = op
                    && fact.id == loan
                {
                    *fact = self.loans[loan].clone();
                    break;
                }
            }
            let reads = if let Some(indices) = indices {
                let slot = *indices.next().expect("prepared assignment index");
                ops.push(Op::MoveLocal(slot));
                vec![]
            } else {
                let (actual, reads) = self.observe_expected(index, Some(key.clone()), ops)?;
                self.same(Some(actual), Some(key), &index.at)?;
                reads
            };
            self.mark(&e.at, ops);
            let operation = match view {
                // `uncache` relies on this exact sequence.
                Some([length, rows]) => {
                    ops.extend([Op::LoadLocal(length), Op::LoadLocal(rows)]);
                    CollectionOp::ElementRefView(collection, mutable)
                }
                None => CollectionOp::ElementRef(collection, mutable),
            };
            let output = operation.signature().1;
            ops.push(Op::Collection(operation));
            Self::end_reads(reads, ops);
            return Ok((output, loan));
        }
        if let Expression::Unary(op, base) = &ungroup(e).kind
            && op == "*"
        {
            let held = self.place_type(base);
            let reference_place = self.reference_binding(base) || matches!(held, Some(Ty::Ref(..)));
            if mutable && matches!(held.map(Ty::referent_or_self), Some(Ty::Shared(_))) {
                return Err(e.at.error(shared::MUTATION));
            }
            let (reference, loan) = self.borrow_with_indices(base, mutable, indices, ops)?;
            if matches!(reference, Ty::View(..)) {
                return Err(e.at.error(VIEW_PROJECTION));
            }
            let Ty::Ref(inner, _) = &reference else {
                unreachable!()
            };
            return match &**inner {
                Ty::Box(content) => {
                    ops.push(Op::Box(crate::boxed::BoxOp::Ref(
                        (**content).clone(),
                        mutable,
                    )));
                    Ok((Ty::Ref(content.clone(), mutable), loan))
                }
                Ty::Shared(content) => {
                    ops.push(Op::Box(crate::boxed::BoxOp::SharedRef((**content).clone())));
                    Ok((Ty::Ref(content.clone(), false), loan))
                }
                _ if reference_place => Ok((reference, loan)),
                _ => Err(e
                    .at
                    .error("`*` requires a reference, a Box, or a Shared handle")),
            };
        }
        if let Expression::Member(base, name, site) = &ungroup(e).kind
            && !self.is_function_place(e)
        {
            if matches!(
                self.place_type(base).map(Ty::referent_or_self),
                Some(Ty::Shared(_))
            ) {
                return self.borrow_with_indices(
                    &Expr {
                        at: e.at.clone(),
                        kind: Expression::Member(
                            Box::new(shared::content(base)),
                            name.clone(),
                            MemberSite::Ordinary(Pos::default()),
                        ),
                    },
                    mutable,
                    indices,
                    ops,
                );
            }
            if mutable {
                self.check_field_access(e, base, name)?;
            }
            let (reference, loan) = self.borrow_with_indices(base, mutable, indices, ops)?;
            if matches!(reference, Ty::View(..)) {
                return Err(e.at.error(VIEW_PROJECTION));
            }
            let reference = self.unbox_reference(reference, ops);
            let Ty::Ref(inner, _) = reference else {
                unreachable!()
            };
            let Ty::Class(class) = &*inner else {
                return Err(e.at.error("field borrowing requires a class"));
            };
            let index = classes::field_index(class, name, &e.at)?;
            site.check_field(self.access, &class.name, name, &e.at)?;
            self.project_loan(loan, index, ops);
            let field = class.get().fields[index].1.clone();
            if let Ty::Ref(content, writable) | Ty::View(content, writable) = &field {
                // `check_field_access` cannot type every holder.
                if mutable && !writable {
                    return Err(e.at.error("cannot mutably borrow a shared borrowed field"));
                }
                let result = match &field {
                    Ty::Ref(..) => Ty::Ref(content.clone(), mutable),
                    Ty::View(..) => Ty::View(content.clone(), mutable),
                    _ => unreachable!(),
                };
                // Borrow the receiver for the result's entire lifetime; its
                // loan dependencies retain the stored descriptor's source.
                ops.push(Op::Class(crate::record::ClassOp::FieldRef(
                    class.clone(),
                    index,
                    mutable,
                )));
                ops.push(Op::ReadRef(field));
                ops.push(Op::Reborrow(result.clone()));
                if let Expression::Name(name) = &ungroup(base).kind
                    && let Some(local) = self.names.get(name)
                    && local.ty.is_view_class()
                    && let Some(&origin) = self.reference_locals.get(&local.slot)
                {
                    // A by-value view's data belongs to its carried origin,
                    // whereas an ordinary field belongs to the record itself.
                    let projected =
                        self.new_loan(self.loans[origin].root, mutable, Some(origin), ops);
                    self.add_dependency(projected, loan, ops);
                    self.view_holders.insert(projected, loan);
                    return Ok((result, projected));
                }
                return Ok((result, loan));
            }
            let result = Ty::Ref(Ty::arc(field), mutable);
            ops.push(Op::Class(crate::record::ClassOp::FieldRef(
                class.clone(),
                index,
                mutable,
            )));
            return Ok((result, loan));
        }
        if !matches!(ungroup(e).kind, Expression::Name(_))
            && (matches!(self.expression_type_hint(e), Some(Ty::View(..)))
                || self.expression_type_hint(e).is_none()
                    && matches!(
                        ungroup(e).kind,
                        Expression::Call(..)
                            | Expression::GenericCall(..)
                            | Expression::Method(..)
                            | Expression::GenericMethod(..)
                            | Expression::Invoke(..)
                            | Expression::Try(..)
                            | Expression::Block(..)
                            | Expression::Match(..)
                    ))
        {
            let ty = self.value(e, ops)?;
            let Ty::View(element, writable) = ty else {
                return Err(e.at.error("borrowing requires a named binding; element and temporary references are not supported yet"));
            };
            if mutable && !writable {
                return Err(e.at.error(SHARED_VIEW_MUTATION));
            }
            let parent = self.reference_origin(e, ops)?;
            let loan = self.new_loan(self.loans[parent].root, mutable, Some(parent), ops);
            let ty = Ty::View(element, mutable);
            ops.push(Op::Reborrow(ty.clone()));
            return Ok((ty, loan));
        }
        let local = if self.is_function_place(e) {
            if mutable {
                // A named function has no state, so `&mut f` borrows a fresh
                // copy of its code address; distinct borrows never conflict.
                let ty = self.value(ungroup(e), ops)?;
                let slot = self.slot(ty.clone(), &e.at)?;
                ops.push(Op::StoreLocal(slot));
                Local {
                    slot,
                    ty,
                    mutable: true,
                }
            } else {
                self.function_place(e)?
            }
        } else {
            self.named_place(e)?
        };
        self.mark(&e.at, ops);
        self.use_carried(&local, ops);
        if let Ty::View(element, writable) = &local.ty {
            // Borrowing a view reborrows it rather than referring to it, so
            // `&v[i]` and `&v[a:b]` work through the view's own loan.
            if mutable && !writable {
                return Err(e.at.error(SHARED_VIEW_MUTATION));
            }
            let parent = self.local_origin(&local, &e.at)?;
            let loan = self.new_loan(self.loans[parent].root, mutable, Some(parent), ops);
            let view = Ty::View(element.clone(), mutable);
            ops.extend([Op::LoadLocal(local.slot), Op::Reborrow(view.clone())]);
            return Ok((view, loan));
        }
        if matches!(local.ty, Ty::KeyView(_) | Ty::DictView(..)) {
            if mutable {
                return Err(e.at.error("dictionary views are shared borrows"));
            }
            let parent = self.local_origin(&local, &e.at)?;
            let loan = self.new_loan(self.loans[parent].root, false, Some(parent), ops);
            ops.push(Op::BorrowLocal(local.slot, false));
            return Ok((Ty::Ref(Ty::arc(local.ty), false), loan));
        }
        let (ty, root, parent) = if let Ty::Ref(ty, writable) = &local.ty {
            if mutable && !writable {
                if self.bare_self_receiver
                    && local.slot == 0
                    && matches!(&ungroup(e).kind, Expression::Name(name) if name == "self")
                {
                    let hint = if matches!(&**ty, Ty::Class(class) if class.name.contains('[')) {
                        "declare an explicit mutable receiver (`self: &mut ...`) using the class's type parameters".into()
                    } else {
                        format!("declare `self: &mut {ty}` to mutate the receiver")
                    };
                    return Err(e.at.error(format!(
                        "cannot borrow shared reference as mutable; bare `self` is read-only in ordinary methods; {hint}"
                    )));
                }
                if self.shared_dictionary_values.contains(&local.slot) {
                    return Err(e.at.error(
                        "cannot borrow shared reference as mutable; `values()` and `items()` lend shared values; loop over `(&mut d).values()` or `(&mut d).items()` to change them",
                    ));
                }
                return Err(e.at.error("cannot borrow shared reference as mutable"));
            }
            let parent = self.local_origin(&local, &e.at)?;
            ((**ty).clone(), self.loans[parent].root, Some(parent))
        } else {
            if mutable && !local.mutable {
                return Err(e
                    .at
                    .error("immutable binding: mutable borrowing requires a mut binding"));
            }
            (local.ty.clone(), local.slot, None)
        };
        let id = self.new_loan(root, mutable, parent, ops);
        if parent.is_some() {
            ops.push(Op::LoadLocal(local.slot));
            ops.push(Op::Reborrow(Ty::Ref(Ty::arc(ty.clone()), mutable)));
        } else {
            ops.push(Op::BorrowLocal(local.slot, mutable));
        }
        Ok((Ty::Ref(Ty::arc(ty), mutable), id))
    }

    /// Exclusive access through a borrowed field needs an exclusive field and
    /// an exclusive holder. Checked here, where the field's name is known.
    fn check_field_access(&self, e: &Expr, holder: &Expr, name: &str) -> Result<()> {
        let Some(Ty::Ref(_, writable) | Ty::View(_, writable)) = self.field_type(holder, name)
        else {
            return Ok(());
        };
        if !writable {
            return Err(e.at.error(format!(
                "cannot mutably borrow a shared borrowed field: `{name}` holds a shared reference"
            )));
        }
        if let Expression::Name(binding) = &ungroup(holder).kind
            && let Some(Local {
                ty: Ty::Ref(class, false),
                slot,
                ..
            }) = self.names.get(binding)
        {
            let hint = if self.bare_self_receiver && *slot == 0 {
                "bare `self` is read-only in ordinary methods; declare an exclusive receiver, `self: &mut ...`".to_string()
            } else {
                format!("borrow the holder as `&mut {class}`")
            };
            // A call result is held in a synthetic binding.
            let through = if binding.starts_with("__plenty_") {
                "a shared reference".to_string()
            } else {
                format!("the shared reference `{binding}`")
            };
            return Err(e.at.error(format!(
                "cannot borrow shared reference as mutable: exclusive field `{name}` is reached through {through}; {hint}"
            )));
        }
        Ok(())
    }

    pub(super) fn is_function_place(&self, e: &Expr) -> bool {
        match &ungroup(e).kind {
            Expression::Name(name) => {
                !self.names.contains_key(name)
                    && (self.sigs.contains_key(name)
                        || matches!(lookup_type(name, self.aliases), Some(Some(Ty::Class(_)))))
            }
            Expression::GenericValue(name, _) => {
                !self.names.contains_key(name)
                    && (self.generics.templates.contains_key(name)
                        || self.aliases.data.is_class(name))
            }
            Expression::Member(base, variant, _) => {
                matches!(self.qualified_type(base), Ok(Some(Ty::Enum(t)))
                    if t.get().tag(variant).is_some_and(|tag| !t.get().variants[tag].fields.is_empty()))
            }
            Expression::Type(ty) => matches!(ty.resolve(self.aliases), Ok(Some(Ty::Class(_)))),
            _ => false,
        }
    }

    fn function_place(&mut self, e: &Expr) -> Result<Local> {
        let mut initializer = Vec::new();
        let ty = self.value(ungroup(e), &mut initializer)?;
        let Some(Op::FunctionAddress(symbol, _)) = initializer.last() else {
            unreachable!("named function value lowers to a code address")
        };
        if let Some(local) = self.function_places.get(symbol) {
            return Ok(local.clone());
        }
        let symbol = symbol.clone();
        let slot = self.slot(ty.clone(), &e.at)?;
        initializer.push(Op::StoreLocal(slot));
        self.function_initializers.extend(initializer);
        let local = Local {
            slot,
            ty,
            mutable: false,
        };
        self.function_places.insert(symbol, local.clone());
        Ok(local)
    }
    /// Load for observation, preserving ownership and extending loans through the consumer.
    pub(super) fn observe(&mut self, e: &Expr, ops: &mut Vec<Op>) -> Result<(Ty, Vec<usize>)> {
        self.observe_expected(e, None, ops)
    }
    pub(super) fn observe_expected(
        &mut self,
        e: &Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, Vec<usize>)> {
        let (actual, loans) = self.observe_with_context(e, expected.clone(), false, ops)?;
        let actual = match expected {
            Some(expected) => self.inject_observed_sum(actual, &expected, ops),
            None => actual,
        };
        Ok((actual, loans))
    }

    /// Retag an observed value while its source's loans/temporary remain live.
    /// This creates no owning copy and does not widen reference types.
    pub(super) fn inject_observed_sum(&self, actual: Ty, expected: &Ty, ops: &mut Vec<Op>) -> Ty {
        if actual != *expected
            && matches!(expected, Ty::Enum(sum) if sum.anonymous())
            && crate::sum::accepts(expected, &actual)
        {
            ops.push(Op::Enum(crate::sum::EnumOp::Widen(
                Box::new(actual),
                Box::new(expected.clone()),
            )));
            expected.clone()
        } else {
            actual
        }
    }

    pub(super) fn observe_method_receiver(
        &mut self,
        e: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, Vec<usize>)> {
        self.observe_with_context(e, None, true, ops)
    }

    fn observe_with_context(
        &mut self,
        e: &Expr,
        expected: Type,
        method_receiver: bool,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, Vec<usize>)> {
        if self.is_pipeline(e) && !self.is_dictionary_projection(e) {
            return Err(e.at.error("iterator pipelines cannot be passed as values; consume them with a loop or terminal"));
        }
        let mut result = self.observe_inner(e, expected, method_receiver, ops)?;
        if method_receiver
            && result.1.is_empty()
            && matches!(result.0, Ty::Box(_))
            && !matches!(
                ungroup(e).kind,
                Expression::Index(..) | Expression::Member(..)
            )
        {
            // Take temporary box contents before recording their owner, so the
            // full-expression temporary owns the content rather than a freed box.
            let content = classes::unbox(result.0.clone());
            result.0 = self.unbox_to(result.0, &content, ops);
        }
        // A temporary owner survives all observations in the containing full
        // expression, including projections through a temporary collection.
        // An element view inherits its held collection's loan. A tuple index
        // can instead produce an owned collection, which still needs holding.
        // Method dispatch separately distinguishes consumed temporary receivers
        // (for example affine values_snapshot) from borrowed collections.
        let collection_owner = !method_receiver
            && matches!(&result.0, Ty::List(value) | Ty::Dict(_, value) if value.affine());
        // A computed owner may hold the last share of selected text several
        // fields deep. Places and projections observe existing storage; for
        // a temporary base it is the base's owner that must be saved.
        let facts = result.0.facts();
        let text_owner = facts.owned_text
            && !matches!(
                ungroup(e).kind,
                Expression::Text(_)
                    | Expression::Name(_)
                    | Expression::Member(..)
                    | Expression::Index(..)
            );
        if result.1.is_empty()
            && (text_owner
                || collection_owner
                || facts.destructor && !matches!(ungroup(e).kind, Expression::Index(..)))
        {
            let slot = if text_owner && !collection_owner {
                self.observation_slot(result.0.clone(), &e.at)?
            } else {
                self.slot(result.0.clone(), &e.at)?
            };
            ops.push(Op::StoreLocal(slot));
            self.expression_temps.push(slot);
            if collection_owner {
                // Indexed affine elements are views into collection storage,
                // even when that storage contains no custom destructor. Lend
                // the saved owner so projections keep its provenance, and so
                // last-use lowering cannot move it out before the view is used.
                let loan = self.new_loan(slot, false, None, ops);
                ops.push(Op::BorrowLocal(slot, false));
                ops.push(Op::ReadRef(result.0.clone()));
                result.1.push(loan);
            } else {
                ops.push(Op::LoadLocal(slot));
            }
        }
        Ok(result)
    }
    /// Every operand of a method chain or arithmetic chain recurses through
    /// this frame, so arms with many locals are outlined (issue #849).
    fn observe_inner(
        &mut self,
        e: &Expr,
        expected: Type,
        method_receiver: bool,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, Vec<usize>)> {
        if let Some(call) = self.capture_read(e) {
            return self.observe_inner(&call, expected, method_receiver, ops);
        }
        if self.text_bytes_receiver(e).is_some() {
            let (view, loan) = self.text_bytes_view(e, false, ops)?;
            return Ok((view, vec![loan]));
        }
        match &e.kind {
            Expression::Group(inner) => self.observe_inner(inner, expected, method_receiver, ops),
            Expression::Unary(op, inner)
                if (op == "&" || op == "&mut")
                    && matches!(ungroup(inner).kind, Expression::Slice(..)) =>
            {
                let (view, loan) = self.borrow(inner, op == "&mut", ops)?;
                Ok((view, vec![loan]))
            }
            Expression::Unary(op, inner) if op == "&" => {
                let (ty, loan) = self.shared_argument(inner, expected, ops)?;
                if method_receiver && classes::receiver_reference(&ty) {
                    return Ok((ty, vec![loan]));
                }
                match ty {
                    Ty::Ref(inner, _) => {
                        ops.push(Op::ReadRef((*inner).clone()));
                        Ok(((*inner).clone(), vec![loan]))
                    }
                    view @ Ty::View(..) => Ok((view, vec![loan])),
                    _ => unreachable!("shared argument is a reference or view"),
                }
            }
            Expression::Name(_) => self.observe_name(e, ops),
            Expression::Member(base, _, _) if self.qualified_type(base)?.is_none() => {
                self.field(e, ops)
            }
            Expression::Unary(op, base)
                if op == "*" && matches!(self.place_type(base), Some(Ty::Shared(_))) =>
            {
                let (reference, loan) = self.borrow(e, false, ops)?;
                let Ty::Ref(content, _) = reference else {
                    unreachable!()
                };
                ops.push(Op::ReadRef((*content).clone()));
                Ok(((*content).clone(), vec![loan]))
            }
            Expression::Index(..) => self.observe_index(e, expected, ops),
            _ => {
                let ty = self.expr_expected(e, expected, ops)?;
                let ty = self.stored(ty, ops);
                if matches!(ty, Ty::KeyView(_) | Ty::DictView(..) | Ty::View(..))
                    || ty.is_view_list()
                    || method_receiver && classes::receiver_reference(&ty)
                {
                    let loan = self.reference_origin(e, ops)?;
                    Ok((ty, vec![loan]))
                } else if let Ty::Ref(inner, _) = ty {
                    let id = self.reference_origin(e, ops)?;
                    ops.push(Op::ReadRef((*inner).clone()));
                    Ok(((*inner).clone(), vec![id]))
                } else {
                    Ok((ty, vec![]))
                }
            }
        }
    }
    /// Observes a name. Outlined from `observe_inner`, which every operand
    /// recurses through, so its locals stay off the recursion (issue #849).
    #[inline(never)]
    fn observe_name(&mut self, e: &Expr, ops: &mut Vec<Op>) -> Result<(Ty, Vec<usize>)> {
        let Expression::Name(name) = &e.kind else {
            unreachable!("observe_name observes names")
        };
        if !self.names.contains_key(name)
            && (enums::prelude_variant(name)
                || self.sigs.contains_key(name)
                || self.generics.templates.contains_key(name))
        {
            return self.value(e, ops).map(|ty| (ty, vec![]));
        }
        let local = self.named_place(e)?;
        self.mark(&e.at, ops);
        self.use_carried(&local, ops);
        if matches!(local.ty, Ty::KeyView(_) | Ty::DictView(..) | Ty::View(..)) {
            let loan = self.local_origin(&local, &e.at)?;
            ops.push(Op::LoadLocal(local.slot));
            return Ok((local.ty, vec![loan]));
        }
        if let Ty::Ref(ty, _) = &local.ty {
            let parent = self.local_origin(&local, &e.at)?;
            if !ty.affine() {
                ops.push(Op::Access(self.loans[parent].root, false, Some(parent)));
                ops.push(Op::LoadLocal(local.slot));
                ops.push(Op::ReadRef((**ty).clone()));
                ops.push(Op::UseLoan(parent));
                return Ok((
                    (**ty).clone(),
                    if matches!(**ty, Ty::KeyView(_) | Ty::DictView(..)) {
                        vec![parent]
                    } else {
                        vec![]
                    },
                ));
            }
            let loan = self.new_loan(self.loans[parent].root, false, Some(parent), ops);
            ops.push(Op::LoadLocal(local.slot));
            ops.push(Op::ReadRef((**ty).clone()));
            Ok(((**ty).clone(), vec![loan]))
        } else {
            if !local.ty.affine() {
                ops.push(Op::Access(local.slot, false, None));
                ops.push(Op::LoadLocal(local.slot));
                return Ok((local.ty, vec![]));
            }
            let loan = self.new_loan(local.slot, false, None, ops);
            ops.push(Op::LoadLocal(local.slot));
            Ok((local.ty, vec![loan]))
        }
    }
    /// Observes an index expression. Outlined from `observe_inner` for the
    /// same reason as `observe_name`.
    #[inline(never)]
    fn observe_index(
        &mut self,
        e: &Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, Vec<usize>)> {
        if let Some((held, loan)) = self.held_index(e, ops)? {
            let (value, mut loans) = self.observe_index(&held, expected, ops)?;
            loans.push(loan);
            return Ok((value, loans));
        }
        if let Some(element) = self.storage_element(e) {
            return self.observe_index(&element, expected, ops);
        }
        let Expression::Index(base, index) = &e.kind else {
            unreachable!("observe_index observes index expressions")
        };
        if matches!(self.place_type(base), Some(Ty::Shared(_))) {
            let element = Expr {
                at: e.at.clone(),
                kind: Expression::Index(Box::new(shared::content(base)), index.clone()),
            };
            return self.observe_inner(&element, expected, false, ops);
        }
        if self
            .place_type(base)
            .map(classes::unbox)
            .is_some_and(|ty| ty.is_view_list())
        {
            let ty = self.index(e, ops)?;
            let loan = self.reference_origin(e, ops)?;
            return Ok((ty, vec![loan]));
        }
        // Arrays, slot stores and tuples use element references rather than
        // heap collection reads. Literal list indices also keep disjoint
        // element loans.
        if matches!(
            self.place_type(base)
                .or_else(|| self.expression_type_hint(base))
                .map(Ty::referent_or_self),
            Some(Ty::Array(..) | Ty::Slots(..))
        ) || matches!(self.place_type(base), Some(Ty::Enum(t)) if t.tuple())
            || self
                .place_type(base)
                .and_then(|ty| literal_index(&ty, index))
                .is_some()
        {
            let (reference, loan) = self.borrow(e, false, ops)?;
            let Ty::Ref(value, _) = reference else {
                unreachable!()
            };
            ops.push(Op::ReadRef((*value).clone()));
            return Ok(((*value).clone(), vec![loan]));
        }
        if self.byte_place(base).is_some()
            || matches!(self.place_type(base), Some(Ty::List(element))
            if element.is_numeric() || *element == Ty::Bool)
            || self.place_type(base) == Some(Ty::Str)
        {
            return self.index(e, ops).map(|ty| (ty, vec![]));
        }
        let (ty, loans) = self.observe(base, ops)?;
        if let Ty::Enum(t) = &ty
            && t.tuple()
        {
            let fields = &t.get().variants[0].fields;
            let i = slices::tuple_position(index, fields.len())?;
            let value = fields[i].clone();
            ops.push(Op::Enum(crate::sum::EnumOp::Field(t.clone(), 0, i)));
            return Ok((value, loans));
        }
        if let Some(class) = byte_buffers::byte_buffer(&ty) {
            let reads = self.byte_value_item(&class, index, &e.at, ops)?;
            let mut loans = loans;
            loans.extend(reads);
            return Ok((Ty::U8, loans));
        }
        if let Ty::View(..) = ty {
            let (value, reads) = self.view_get(&ty, index, &e.at, ops)?;
            let mut loans = loans;
            loans.extend(reads);
            return Ok((value, loans));
        }
        let (key, value) = match &ty {
            Ty::Dict(k, v) => ((**k).clone(), (**v).clone()),
            Ty::List(_) | Ty::Str | Ty::ByteStr | Ty::Range(_) => (Ty::I64, ty.element().unwrap()),
            _ => {
                return Err(e
                    .at
                    .error("indexing requires list, dict, str, bytes, range, or Bytes"));
            }
        };
        let (actual, reads) = self.observe_expected(index, Some(key.clone()), ops)?;
        self.same(Some(actual), Some(key), &index.at)?;
        self.mark(&e.at, ops);
        ops.push(Op::Collection(CollectionOp::Get(ty)));
        // An affine element is a view into the collection's storage, not
        // a new owner, as codegen's `Get` returns it: it reads each root
        // through the base's loan, which tells the last-use pass to keep
        // the collection owned while that loan is live. Any other element
        // is copied out.
        if value.affine() {
            for &loan in &loans {
                ops.push(Op::Access(self.loans[loan].root, false, Some(loan)));
            }
        }
        let mut loans = loans;
        loans.extend(reads);
        Ok((value, loans))
    }
    pub(super) fn copy_or_drop(
        &mut self,
        name: &str,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let [arg] = args else {
            return Err(at.error(format!("{name} takes one argument")));
        };
        let arg = ungroup(arg);
        if name == "drop" {
            if let Expression::Name(_) = &arg.kind {
                let local = self.named_place(arg)?;
                if matches!(
                    local.ty,
                    Ty::Ref(..) | Ty::KeyView(_) | Ty::DictView(..) | Ty::View(..)
                ) {
                    return Err(at.error("drop requires an owned value, not a reference"));
                }
                self.mark(&arg.at, ops);
                ops.push(Op::MoveLocal(local.slot));
            } else {
                if matches!(
                    self.value(arg, ops)?,
                    Ty::Ref(..) | Ty::KeyView(_) | Ty::DictView(..) | Ty::View(..)
                ) {
                    return Err(at.error("drop requires an owned value, not a reference"));
                }
            }
            ops.push(Op::Drop);
            return Ok(None);
        }
        // `copy(&xs)` and `copy(r)` copy the referent, as for a list.
        let (place, explicit_borrow) = match &arg.kind {
            Expression::Unary(op, inner) if op == "&" || op == "&mut" => (inner.as_ref(), true),
            _ => (arg, false),
        };
        if let Some(ty) = self
            .place_type(place)
            .or_else(|| self.expression_type_hint(place))
        {
            let borrowed = explicit_borrow || matches!(ty, Ty::Ref(..));
            if let Some(class) = storage::projected_storage(&ty.referent_or_self()) {
                return self.copy_storage(arg, borrowed, &class, at, ops);
            }
        }
        let (ty, loans) = self.observe(arg, ops)?;
        Self::check_explicit_copy(&ty, at)?;
        let result = crate::sum::result(ty.clone(), crate::sum::alloc_error());
        self.emit_factory(CollectionOp::TryCopy(ty.clone()), &result, at, ops)?;
        Self::end_reads(loans.clone(), ops);
        if ty.is_view_list() {
            self.view_list_origin(place, &loans, at, ops)?;
        }
        Ok(Some(result))
    }

    pub(super) fn check_explicit_copy(ty: &Ty, at: &Token) -> Result<()> {
        if ty.is_view_list() {
            return Ok(());
        }
        if matches!(ty, Ty::View(..)) {
            return Err(at.error(
                "copy() does not take a slice view; copy its elements into a list with `list(v)?` or `v[a:b]?`",
            ));
        }
        // A nested handle is shared, as `share()` would; a bare handle is
        // rejected so that taking another owner is written as `share()`.
        if matches!(ty, Ty::Shared(_)) {
            return Err(at.error(
                "copy() does not take a Shared owner; call handle.share() for another owner of the same value",
            ));
        }
        let facts = ty.copy_facts();
        if facts.recursive {
            return Err(at.error(
                "automatic copy is not supported for recursive data; rebuild it explicitly",
            ));
        }
        if !facts.copyable {
            if storage::holds_projected_storage(ty, 0) {
                return Err(at.error(
                    "a fixed-capacity collection is copied only on its own, as `copy(xs)?`, which keeps its capacity; copy the enclosing value's parts explicitly",
                ));
            }
            return Err(at.error("this resource cannot be copied"));
        }
        if ty.layout_depth() >= 64 {
            return Err(at.error("type nesting exceeds the implementation limit of 64"));
        }
        Ok(())
    }

    pub(super) fn read_place(
        &mut self,
        local: &Local,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, usize)> {
        if let Ty::Ref(ty, _) = &local.ty {
            let parent = self.local_origin(local, at)?;
            let loan = self.new_loan(self.loans[parent].root, true, Some(parent), ops);
            ops.push(Op::LoadLocal(local.slot));
            ops.push(Op::ReadRef((**ty).clone()));
            Ok(((**ty).clone(), loan))
        } else {
            let loan = self.new_loan(local.slot, true, None, ops);
            ops.push(Op::LoadLocal(local.slot));
            Ok((local.ty.clone(), loan))
        }
    }
    pub(super) fn write_reference(
        &mut self,
        target: &Expr,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let Expression::Unary(op, base) = &target.kind else {
            unreachable!()
        };
        if op != "*" {
            return Err(target.at.error("invalid assignment target"));
        }
        if self.place_type(target).is_some_and(|ty| ty.is_view_class()) {
            return Err(target.at.error("cannot replace a view-class instance through a reference; reassign a named holder with the same origin"));
        }
        if reference_call(base) {
            return self.write_returned_reference(target, base, value, ops);
        }
        if matches!(ungroup(base).kind, Expression::Member(..))
            && let Some(field @ Ty::Ref(..)) = self.place_type(base)
        {
            reject_frame_write(writable_referent(&field, target)?, target)?;
            return self.set_field(target, value, ops);
        }
        let local = self.named_place(base)?;
        let ty = writable_referent(&local.ty, target)?;
        reject_frame_write(ty, target)?;
        let expected = (*ty != Ty::Unit).then(|| ty.clone());
        let got = self.expr_expected(value, expected.clone(), ops)?;
        self.same(got, expected, &value.at)?;
        if *ty == Ty::Unit {
            ops.push(Op::PushUnit);
        }
        let loan = self.local_origin(&local, &base.at)?;
        ops.push(Op::Access(self.loans[loan].root, true, Some(loan)));
        ops.push(Op::LoadLocal(local.slot));
        ops.push(Op::WriteRef(ty.clone()));
        ops.push(Op::UseLoan(loan));
        Ok(())
    }

    /// `*f(...) = value` writes through the reference a call returns (issue
    /// #598). The call runs first, as `r = f(...); *r = value` would, and its
    /// loan stays live through the value and the write.
    fn write_returned_reference(
        &mut self,
        target: &Expr,
        call: &Expr,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let (ty, loan) = self.returned_reference(target, call, ops)?;
        reject_frame_write(&ty, target)?;
        let expected = (ty != Ty::Unit).then(|| ty.clone());
        let got = self.expr_expected(value, expected.clone(), ops)?;
        self.same(got, expected, &value.at)?;
        if ty == Ty::Unit {
            ops.push(Op::PushUnit);
        }
        ops.push(Op::Access(self.loans[loan].root, true, Some(loan)));
        ops.push(Op::Swap);
        ops.push(Op::WriteRef(ty));
        ops.push(Op::UseLoan(loan));
        Ok(())
    }

    /// Evaluates `call`, which must return `&mut T`, leaving the reference on
    /// the stack. Returns `T` and the loan the result holds; the caller ends
    /// it after the write.
    pub(super) fn returned_reference(
        &mut self,
        target: &Expr,
        call: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, usize)> {
        let result = self
            .expr(call, ops)?
            .ok_or_else(|| call.at.error("expected a value, got ()"))?;
        let ty = writable_referent(&result, target)?.clone();
        let loan = self.reference_origin(call, ops)?;
        Ok((ty, loan))
    }
}

/// Whether `e` is a call, whose result may be a reference to write through.
pub(super) fn reference_call(e: &Expr) -> bool {
    matches!(
        &ungroup(e).kind,
        Expression::Call(..)
            | Expression::Invoke(..)
            | Expression::GenericCall(..)
            | Expression::Method(..)
            | Expression::GenericMethod(..)
            | Expression::Try(..)
    )
}

/// The referent of `reference` that `*reference = value` may replace.
fn writable_referent<'a>(reference: &'a Ty, target: &Expr) -> Result<&'a Ty> {
    let Ty::Ref(ty, true) = reference else {
        return Err(target
            .at
            .error("assignment requires an exclusive reference"));
    };
    // Quantity is a reserved builtin with copyable numeric storage. Replacing
    // it preserves the referent's layout and never owns a destructor.
    if matches!(&**ty, Ty::Class(t) if !t.name.starts_with("Quantity[")) {
        return Err(target
            .at
            .error("cannot replace a whole class through a reference; assign its fields instead"));
    }
    if matches!(&**ty, Ty::Atomic(_)) {
        return Err(target
            .at
            .error("an atomic is written with store(), not through `*`"));
    }
    Ok(ty)
}

/// A borrowing generator written through a reference would replace a frame
/// whose loans its owner holds with one that may borrow another owner, even
/// a local of the writing function; the owner's checks would still follow
/// the old loans (issues #899, #912).
#[inline(never)]
fn reject_frame_write(ty: &Ty, target: &Expr) -> Result<()> {
    if ty.lends_frame() {
        return Err(target.at.error(
            "a generator that borrows cannot be assigned through a reference; advance it with `next`, or assign a new generator to the owning binding",
        ));
    }
    Ok(())
}
