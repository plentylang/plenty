use super::*;
use crate::clist::ClistOp;
use crate::collection::Query;
use crate::collection_opcodes as opcode;
use crate::interval::Interval;

/// std's list append into a reserved row, for `FixedList`; see
/// [`CollectionOp::ListPushWithin`].
pub(super) const PUSH_WITHIN: &str = "__push_within";
/// std's set or dictionary insert into reserved rows, for `FixedSet` and
/// `FixedDict`; see [`CollectionOp::HashInsertWithin`].
pub(super) const INSERT_WITHIN: &str = "__insert_within";

const KEY_VIEW_COLLECTION: &str = "collection constructors do not accept borrowed KeyView values; use view.to_set() for duplicable keys, dictionary.keys_snapshot(), or consume the dictionary with into_keys()";

/// Per-loop row metadata (length, row-0 address) for scalar lists already in
/// scope, read once before the loop instead of at every `xs[i]` (issues #429,
/// #715, #717), and likewise the row count and column addresses of clists
/// for `rows[i].field` (issue #759) and the length and first-byte address of
/// `Bytes` buffers for `data.get(i)` and `data.set(i, v)` (issue #843). A
/// list is a local or a field path on one
/// (`self.items`). An immutable shared reference is stable for the whole
/// loop. Owned lists, exclusive references and retargetable bindings are
/// cached provisionally:
/// when the finished loop contains an operation that could replace, resize or
/// move a list (a list mutation other than a row write, a write to the
/// binding, a call that could reach it), `uncache` restores ordinary indexed
/// access for that list.
///
/// A cache that survives its loop is read before that loop and offered to
/// the enclosing one, if the binding precedes it too. When the enclosing
/// loop passes the same test, it takes the read over: the read moves before
/// it, and inner loops that cached the same place share it (issue #943).
/// Otherwise the read stays where it is.
#[derive(Clone)]
pub(super) struct IndexedLists {
    before: usize,
    /// Loans introduced before the loop, excluding its direct length read.
    before_loans: usize,
    views: HashMap<(u8, Vec<usize>), [u8; 2]>,
    /// A cached clist's row count slot, by place.
    clist_lengths: HashMap<(u8, Vec<usize>), u8>,
    /// A cached clist column's address slot, by place and field.
    columns: HashMap<(u8, Vec<usize>, usize), u8>,
    /// A `for i in range(len(xs))` loop's list place and the slot holding
    /// the stop it read. The cache takes its length from that slot, so the
    /// counter's bound and each access's length are one value (issue #728).
    /// This is the length the setup would read: only the range's own count
    /// computation runs between the two.
    stop: Option<RangeStop>,
    setup: Vec<Op>,
    provisional: Vec<Provisional>,
    /// Caches that finished inner loops kept and this loop may take over.
    offered: Vec<Offer>,
    /// The slots `setup` reads each takeable part into.
    read: HashMap<Part, Vec<u8>>,
    /// Callees of the direct calls lowered in this loop, in any order. The
    /// finished loop must call exactly these, so every call was classified.
    calls: Vec<String>,
    /// What those calls could resize, from their arguments; see [`Reach`].
    reaches: Vec<Reach>,
}

#[derive(Clone)]
pub(super) struct RangeStop {
    place: (u8, Vec<usize>),
    slot: u8,
    /// The final argument is a direct length read. Its temporary loans have
    /// ended by the time the loop's setup runs.
    before_len: usize,
}

/// What a cache's setup reads. Caches of one part hold equal values while
/// nothing replaces, resizes or moves the place.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Part {
    /// A list's length and row address.
    Rows((u8, Vec<usize>)),
    /// A byte buffer's length and row address, with its write permission.
    ByteRows((u8, Vec<usize>), bool),
    /// A clist's row count.
    Count((u8, Vec<usize>)),
    /// The address of a clist's column for one field.
    Column((u8, Vec<usize>), usize),
}

/// A cached list, or clist row count or column, rooted at binding `source`,
/// that the finished loop decides on.
#[derive(Clone)]
struct Provisional {
    source: u8,
    part: Part,
    /// The length slot of the cached accesses `uncache` restores.
    length: u8,
    /// The slots `setup` stores, in a fixed order for the part.
    slots: Vec<u8>,
    setup: Vec<Op>,
    /// The owner a reference `source` borrows from, if it has a loan.
    owner: Option<u8>,
    /// Whether the place cannot change while its binding lives, so every
    /// loop keeps the cache.
    stable: bool,
    /// Whether a loop that encloses this one may take the setup over. A
    /// length taken from the loop's range stop belongs to that loop, and a
    /// `Bytes` read is not an operation `Scan` accepts.
    takeable: bool,
}

/// A cache an inner loop kept, with the operations `inner` that loop's
/// setup holds for it: the read itself, or copies of another cache's slots.
#[derive(Clone)]
struct Offer {
    entry: Provisional,
    inner: Vec<Op>,
}

/// A list or clist place a loop may cache; see [`Lower::cached_place`].
struct CachedPlace {
    source: u8,
    key: (u8, Vec<usize>),
    /// Whether the place cannot change for the whole loop.
    stable: bool,
    /// The owner a reference `source` borrows from, if it has a loan.
    owner: Option<u8>,
}

/// The storage a call argument could resize: an exclusive non-view reference
/// that could hold a list. A view argument cannot resize its list, and a
/// shared one cannot change it.
#[derive(Clone, Copy)]
pub(super) enum Reach {
    /// Only lists reachable from the owned binding in this slot.
    Owned(u8),
    /// Possibly any list behind a reference: a reference parameter or binding,
    /// or an argument the call could not be classified for.
    Any,
}

impl IndexedLists {
    pub(super) fn new(before: usize, before_loans: usize) -> Self {
        Self {
            before,
            before_loans,
            views: HashMap::default(),
            clist_lengths: HashMap::default(),
            columns: HashMap::default(),
            stop: None,
            setup: Vec::new(),
            provisional: Vec::new(),
            offered: Vec::new(),
            read: HashMap::default(),
            calls: Vec::new(),
            reaches: Vec::new(),
        }
    }

    pub(super) fn call(&mut self, callee: &str, reaches: &[Reach]) {
        self.calls.push(callee.to_owned());
        self.reaches.extend_from_slice(reaches);
    }

    /// Whether a classified call could resize the list cached for `entry`.
    fn resized(&self, entry: &Provisional) -> bool {
        self.reaches.iter().any(|reach| match *reach {
            Reach::Any => true,
            Reach::Owned(slot) => slot == entry.source || Some(slot) == entry.owner,
        })
    }

    /// Ends the loop whose `parts` (condition, body, step) were lowered under
    /// this context; returns the setup to run before it. Rewrites the parts
    /// to ordinary indexed access for lists whose rows the loop may change,
    /// and removes from them the setups this loop takes over from inner
    /// loops. Offers the caches it keeps to `parent`, the enclosing loop.
    ///
    /// Also returns the `Bytes` methods it restored as calls, which enclosing
    /// loops must classify like any other call.
    pub(super) fn finish(
        mut self,
        parts: &mut [&mut Vec<Op>],
        mut parent: Option<&mut IndexedLists>,
    ) -> (Vec<Op>, Vec<String>) {
        let mut restored = Vec::new();
        if self.provisional.is_empty() && self.offered.is_empty() {
            return (self.setup, restored);
        }
        let provisional = std::mem::take(&mut self.provisional);
        let offered = std::mem::take(&mut self.offered);
        let stable = provisional.iter().all(|entry| entry.stable)
            && offered.iter().all(|offer| offer.entry.stable);
        // Without a provisional place, every cache is kept unseen.
        let (unchanged, stored) = if stable {
            (true, Vec::new())
        } else {
            let mut scan = Scan {
                stable: true,
                stored: Vec::new(),
                calls: Vec::new(),
            };
            for ops in parts.iter() {
                scan.ops(ops);
            }
            let mut called = std::mem::take(&mut scan.calls);
            called.sort_unstable();
            self.calls.sort_unstable();
            (scan.stable && called == self.calls, scan.stored)
        };
        let keeps = |context: &Self, entry: &Provisional| {
            entry.stable || unchanged && !context.resized(entry) && !stored.contains(&entry.source)
        };
        let mut kept = Vec::new();
        let mut lengths = Vec::new();
        for entry in provisional {
            if keeps(&self, &entry) {
                kept.push(entry);
            } else {
                lengths.push(entry.length);
            }
        }
        // An offer this loop cannot keep stays in the inner loop's setup.
        let mut taken = Vec::new();
        for offer in offered {
            if keeps(&self, &offer.entry) {
                taken.push(offer.inner);
                kept.push(offer.entry);
            }
        }
        if !taken.is_empty() {
            for ops in parts.iter_mut() {
                if let Some(remaining) = without_setups(ops, &taken) {
                    **ops = remaining;
                }
            }
        }
        for entry in kept {
            let before = self.setup.len();
            match self.read.get(&entry.part).filter(|_| entry.takeable) {
                // Another cache already read this part before this loop.
                Some(slots) => {
                    for (&from, &to) in slots.iter().zip(&entry.slots) {
                        self.setup.extend([Op::LoadLocal(from), Op::StoreLocal(to)]);
                    }
                }
                None => {
                    self.setup.extend(entry.setup.iter().cloned());
                    if entry.takeable {
                        self.read.insert(entry.part.clone(), entry.slots.clone());
                    }
                }
            }
            if entry.takeable
                && let Some(parent) = parent.as_deref_mut()
                && usize::from(entry.source) < parent.before
            {
                parent.offered.push(Offer {
                    inner: self.setup[before..].to_vec(),
                    entry,
                });
            }
        }
        if !lengths.is_empty() {
            for ops in parts {
                uncache(ops, &lengths, &mut restored);
            }
        }
        (self.setup, restored)
    }
}

/// `ops` without the sequences `setups`, at any depth of nested loops and
/// branches; `None` when it holds none of them. Each sequence stores a slot
/// nothing else stores, so only an inner loop's setup matches.
fn without_setups(ops: &[Op], setups: &[Vec<Op>]) -> Option<Vec<Op>> {
    let nested = |ops: &Arc<[Op]>| without_setups(ops, setups).map(Arc::<[Op]>::from);
    let or = |changed: Option<Arc<[Op]>>, ops: &Arc<[Op]>| changed.unwrap_or_else(|| ops.clone());
    let mut remaining: Option<Vec<Op>> = None;
    let mut i = 0;
    while i < ops.len() {
        if let Some(setup) = setups.iter().find(|setup| ops[i..].starts_with(setup)) {
            remaining.get_or_insert_with(|| ops[..i].to_vec());
            i += setup.len();
            continue;
        }
        let changed = match &ops[i] {
            Op::Loop { condition, body } => {
                let (new_condition, new_body) = (nested(condition), nested(body));
                (new_condition.is_some() || new_body.is_some()).then(|| Op::Loop {
                    condition: or(new_condition, condition),
                    body: or(new_body, body),
                })
            }
            Op::If {
                then,
                elifs,
                otherwise,
            } => {
                let (new_then, new_otherwise) = (nested(then), nested(otherwise));
                let arms: Vec<_> = elifs
                    .iter()
                    .map(|arm| (nested(&arm.condition), nested(&arm.body)))
                    .collect();
                let any = new_then.is_some()
                    || new_otherwise.is_some()
                    || arms.iter().any(|(c, b)| c.is_some() || b.is_some());
                any.then(|| Op::If {
                    then: or(new_then, then),
                    elifs: elifs
                        .iter()
                        .zip(arms)
                        .map(|(arm, (condition, body))| crate::op::ElifArm {
                            condition: or(condition, &arm.condition),
                            body: or(body, &arm.body),
                        })
                        .collect(),
                    otherwise: or(new_otherwise, otherwise),
                })
            }
            Op::Match(arms) => {
                let bodies: Vec<_> = arms.iter().map(|arm| nested(&arm.body)).collect();
                bodies.iter().any(Option::is_some).then(|| {
                    Op::Match(
                        arms.iter()
                            .zip(bodies)
                            .map(|(arm, body)| crate::op::MatchArm {
                                pattern: arm.pattern,
                                body: or(body, &arm.body),
                            })
                            .collect(),
                    )
                })
            }
            _ => None,
        };
        match (changed, &mut remaining) {
            (Some(op), _) => remaining.get_or_insert_with(|| ops[..i].to_vec()).push(op),
            (None, Some(remaining)) => remaining.push(ops[i].clone()),
            (None, None) => {}
        }
        i += 1;
    }
    remaining
}

/// The finished loop's operations, as they affect cached lists.
struct Scan {
    /// Only scalar row reads and writes, field projections, arithmetic,
    /// control flow, direct calls and loan bookkeeping: nothing else that
    /// could replace, resize or move a list.
    stable: bool,
    /// Slots the loop stores to, moves or empties.
    stored: Vec<u8>,
    /// Callees of the direct calls; [`IndexedLists::calls`] classifies them.
    calls: Vec<String>,
}

impl Scan {
    fn ops(&mut self, ops: &[Op]) {
        use crate::collection::CollectionOp as C;
        let scalar = |ty: &Ty| ty.is_numeric() || *ty == Ty::Bool || *ty == Ty::Unit;
        crate::threading::walk(ops, &mut |op| {
            self.stable &= match op {
                // Dropping a list ends its binding: no later access in the loop
                // can reach it unless a store rebinds it.
                Op::DropLocal(_) => true,
                Op::StoreLocal(slot) | Op::MoveLocal(slot) | Op::EmptyLocal(slot) => {
                    self.stored.push(*slot);
                    true
                }
                Op::Call(callee) => {
                    self.calls.push(callee.clone());
                    true
                }
                // An error leaves the loop; `walk` checks its cleanup.
                Op::Try { .. } => true,
                Op::ReadRef(_)
                | Op::Reborrow(_)
                | Op::Class(crate::record::ClassOp::FieldRef(..))
                // A row reference moves nothing; writes through it are
                // classified by `WriteRef`.
                | Op::Collection(C::ElementRef(Ty::List(_), _) | C::ElementRefView(..)) => true,
                // A copy class's field read releases nothing.
                Op::Class(crate::record::ClassOp::Field(class, _)) => {
                    Ty::Class(class.clone()).can_copy()
                }
                Op::WriteRef(ty) | Op::FillRef(ty) | Op::ReplaceRef(ty) => scalar(ty),
                Op::Collection(
                    C::ListScalarGetRef(_)
                    | C::ListScalarGetView(_)
                    | C::ListScalarSetRef(_)
                    | C::ListScalarSetView(_)
                    | C::ListScalarSwapRef(_)
                    | C::ListLenRef(_)
                    | C::HashLenRef(_)
                    | C::ListRowsRef(_)
                    | C::ListRowBytesRef(_)
                    | C::Len(_)
                    | C::ListCapacity(_)
                    // A `bytes` literal is immortal data, not a list.
                    | C::Get(Ty::ByteStr)
                    | C::IterGet(Ty::ByteStr)
                    | C::ViewLen(_)
                    | C::ViewNew(..)
                    | C::ViewSpan(_)
                    | C::ViewRow(..)
                    | C::ViewItem(..)
                    | C::ViewSwap(_)
                    // Its fallback call only traps.
                    | C::BytesGetView(_)
                    | C::BytesSetView(_),
                ) => true,
                // Field reads and writes, counts and copies of one row move
                // no column; only appends, reserves, removals and clears do.
                Op::Collection(C::Clist(
                    ClistOp::Get(..)
                    | ClistOp::Set(..)
                    | ClistOp::GetView(..)
                    | ClistOp::SetView(..)
                    | ClistOp::Len(_)
                    | ClistOp::Capacity(_)
                    | ClistOp::Column(..)
                    | ClistOp::Load(_)
                    | ClistOp::CopyRow(_),
                )) => true,
                Op::Integer(_)
                | Op::Numeric(_)
                | Op::CheckedArith { .. }
                // `walk` inspects the wrapped arithmetic or indexing operation too.
                | Op::Assumed(_)
                | Op::Proved(..)
                | Op::Cast(_)
                | Op::CheckedCast(_)
                | Op::PushInt(_)
                | Op::PushFloat { .. }
                | Op::PushBool(_)
                | Op::PushBytes(_)
                | Op::PushUnit
                | Op::FloatNeg
                | Op::Add
                | Op::Sub
                | Op::Mul
                | Op::Div
                | Op::FloorDiv(_)
                | Op::Modulo(_)
                | Op::Eq
                | Op::Ne
                | Op::Lt
                | Op::Le
                | Op::Gt
                | Op::Ge
                | Op::Not
                | Op::Drop
                | Op::Dup
                | Op::Swap
                // An inner `range` loop's count: integer arithmetic.
                | Op::RangeLength(_)
                | Op::LoadLocal(_)
                | Op::BorrowLocal(..)
                | Op::Loop { .. }
                | Op::If { .. }
                | Op::Match(_)
                | Op::Break
                | Op::Continue
                | Op::Loan(_)
                | Op::UseLoan(_)
                | Op::EndLoan(_)
                | Op::Access(..)
                | Op::Site(_)
                | Op::CallerSite(_)
                | Op::Leaving
                | Op::Returning(..)
                | Op::Return
                | Op::Building(_)
                | Op::Passes(_)
                | Op::ForwardsReferences
                | Op::Tokens(_)
                | Op::Unreachable => true,
                _ => false,
            };
        });
    }
}

/// Rewrites the cached row accesses of the lists whose length slots are in
/// `lengths` back to the ordinary helpers, which read the list header at
/// each access. A cached `Bytes` access becomes its method call again, and
/// the callee is added to `restored`.
fn uncache(ops: &mut Vec<Op>, lengths: &[u8], restored: &mut Vec<String>) {
    use crate::collection::CollectionOp as C;
    fn nested(ops: &Arc<[Op]>, lengths: &[u8], restored: &mut Vec<String>) -> Arc<[Op]> {
        let mut ops = ops.to_vec();
        uncache(&mut ops, lengths, restored);
        ops.into()
    }
    let mut i = 0;
    while i < ops.len() {
        let op = match &ops[i..] {
            [Op::LoadLocal(length), Op::LoadLocal(_), op, ..] if lengths.contains(length) => {
                let (inner, assumed) = match op {
                    Op::Assumed(inner) => (&**inner, true),
                    op => (op, false),
                };
                let operation = match inner {
                    Op::Collection(C::ListScalarGetView(ty)) => {
                        Some(C::ListScalarGetRef(ty.clone()))
                    }
                    Op::Collection(C::ListScalarSetView(ty)) => {
                        Some(C::ListScalarSetRef(ty.clone()))
                    }
                    Op::Collection(C::ElementRefView(ty, mutable)) => {
                        Some(C::ElementRef(ty.clone(), *mutable))
                    }
                    Op::Collection(C::Clist(ClistOp::GetView(ty, field))) => {
                        Some(C::Clist(ClistOp::Get(ty.clone(), *field)))
                    }
                    Op::Collection(C::Clist(ClistOp::SetView(ty, field))) => {
                        Some(C::Clist(ClistOp::Set(ty.clone(), *field)))
                    }
                    Op::Collection(view @ (C::BytesGetView(_) | C::BytesSetView(_))) => {
                        let method = view.bytes_view_method().unwrap();
                        restored.push(method.clone());
                        // The call leaves no unit result to drop.
                        let end = i + 3 + usize::from(matches!(view, C::BytesSetView(_)));
                        ops.splice(i..end, [Op::Call(method)]);
                        i += 1;
                        continue;
                    }
                    _ => None,
                };
                operation.map(|operation| {
                    let op = Op::Collection(operation);
                    if assumed {
                        Op::Assumed(Box::new(op))
                    } else {
                        op
                    }
                })
            }
            _ => None,
        };
        if let Some(op) = op {
            ops.splice(i..i + 3, [op]);
        } else {
            let mut nested = |ops: &Arc<[Op]>| nested(ops, lengths, restored);
            match &mut ops[i] {
                Op::Loop { condition, body } => {
                    *condition = nested(condition);
                    *body = nested(body);
                }
                Op::If {
                    then,
                    elifs,
                    otherwise,
                } => {
                    *then = nested(then);
                    *otherwise = nested(otherwise);
                    *elifs = elifs
                        .iter()
                        .map(|arm| crate::op::ElifArm {
                            condition: nested(&arm.condition),
                            body: nested(&arm.body),
                        })
                        .collect();
                }
                Op::Match(arms) => {
                    *arms = arms
                        .iter()
                        .map(|arm| crate::op::MatchArm {
                            pattern: arm.pattern,
                            body: nested(&arm.body),
                        })
                        .collect();
                }
                _ => {}
            }
        }
        i += 1;
    }
}

/// Only literal i64 progressions: evaluating or skipping these elements has no
/// effects, traps, borrows, or destructors. Reuse counted loops without building
/// a collection or a stack array. Other displays retain eager materialization.
fn literal_progression(iterable: &Expr) -> Option<(i64, i64, i64)> {
    let literal = match &ungroup(iterable).kind {
        Expression::Try(inner) => ungroup(inner),
        Expression::Method(inner, name, args, _) if name == "unwrap" && args.is_empty() => {
            ungroup(inner)
        }
        _ => return None,
    };
    let Expression::Collection {
        kind,
        entries,
        clauses,
        ..
    } = &literal.kind
    else {
        return None;
    };
    if *kind != "list" || !clauses.is_empty() || entries.is_empty() {
        return None;
    }
    let mut first = 0;
    let mut previous = 0;
    let mut stride = 0;
    for (index, (entry, value)) in entries.iter().enumerate() {
        if value.is_some() {
            return None;
        }
        let (entry, negative) = match &ungroup(entry).kind {
            Expression::Unary(op, inner) if op == "-" => (ungroup(inner), true),
            _ => (ungroup(entry), false),
        };
        let Expression::Number(text) = &entry.kind else {
            return None;
        };
        let Value::I64(number) = integer(text, negative, &entry.at).ok()? else {
            return None;
        };
        if index == 0 {
            first = number;
        } else {
            let difference = number.checked_sub(previous)?;
            if index == 1 {
                stride = difference;
            } else if difference != stride {
                return None;
            }
        }
        previous = number;
    }
    Some((first, stride, i64::try_from(entries.len()).ok()?))
}

/// A fresh forward list, array or view has at most i64.MAX items.
/// Some cursors already track the position, so enumerate can reuse it.
#[derive(Clone, Copy)]
pub(super) enum Enumeration {
    Cursor(u8),
    CountedList,
}

#[derive(Clone)]
pub(super) struct Iteration {
    pub(super) exact_len: Option<Vec<Op>>,
    pub(super) cleanup: Vec<Op>,
    pub(super) condition: Vec<Op>,
    // Initialize pending generator results when a paired condition is skipped.
    // This keeps conditional advancement compatible with definite ownership.
    pub(super) absent: Vec<Op>,
    pub(super) body: Vec<Op>,
    pub(super) step: Vec<Op>,
    pub(super) target: u8,
    /// Only the step writes a reusable cursor, which holds the current
    /// zero-based position throughout the body (issue #727).
    pub(super) counter: Option<Enumeration>,
}

impl Parser {
    pub(super) fn arguments(&mut self) -> Result<Vec<Expr>> {
        self.exact_list(|parser| &mut parser.scratch_exprs, Self::arguments_into)
    }

    /// Pushes the arguments up to the closing `)` onto `scratch_exprs`.
    fn arguments_into(&mut self) -> Result<()> {
        let base = self.scratch_exprs.len();
        let mut named = false;
        while !self.eat(")") {
            // `=` is not an expression operator, so `name =` here can only be
            // a keyword argument.
            let label = match (&self.peek().kind, self.token(self.pos + 1)) {
                (Kind::Word(name), Some(next)) if next.is("=") => Some(name.to_string()),
                _ => None,
            };
            let at = self.peek().clone();
            if label.is_some() {
                named = true;
                self.take();
                self.take();
            } else if named {
                return Err(at.error("positional arguments must precede named arguments"));
            }
            let mut argument = if label.is_some() {
                self.nested(|parser| parser.expr(0))?
            } else {
                self.expr(0)?
            };
            if self.peek().is("for") {
                if self.scratch_exprs.len() > base || label.is_some() {
                    return Err(argument.at.error("a generator expression must be parenthesized when there are other arguments"));
                }
                argument.kind = self.generator_display(argument.clone())?;
                self.expect(")")?;
                self.scratch_exprs.push(argument);
                break;
            }
            if let Some(label) = label {
                argument = Expr {
                    at,
                    kind: Expression::NamedArgument(label, Box::new(argument)),
                };
            }
            self.scratch_exprs.push(argument);
            if self.eat(")") {
                break;
            }
            self.expect(",")?;
        }
        Ok(())
    }

    pub(super) fn generator_display(&mut self, element: Expr) -> Result<Expression> {
        Ok(Expression::Collection {
            close: Pos::default(),
            kind: "generator",
            entries: vec![(element, None)],
            clauses: self.comprehension_clauses()?,
        })
    }

    fn comprehension_clauses(&mut self) -> Result<Vec<Clause>> {
        let mut clauses = Vec::new();
        let mut element = self.deepest;
        loop {
            let keyword = self.pos;
            if self.eat("for") {
                let at = self.tokens[keyword].clone();
                let (names, unpacking) = self.loop_bindings(&at, false)?;
                self.expect("in")?;
                let iterable = self.clause(keyword, clauses.len(), &mut element)?;
                clauses.push(Clause::For(names, iterable));
                for statement in unpacking {
                    let Statement::Unpack {
                        names,
                        targets: Some(targets),
                        value,
                        ..
                    } = statement.kind
                    else {
                        unreachable!()
                    };
                    clauses.push(Clause::Unpack(names, targets, value));
                }
            } else if self.eat("if") {
                let condition = self.clause(keyword, clauses.len(), &mut element)?;
                clauses.push(Clause::If(condition));
            } else {
                break;
            }
        }
        self.deepest = self.deepest.max(element);
        Ok(clauses)
    }

    pub(super) fn collection_display(&mut self, open: &str) -> Result<Expression> {
        let close = if open == "[" { "]" } else { "}" };
        let mut kind = if open == "[" { "list" } else { "dict" };
        let mut entries = Vec::new();
        let mut clauses = Vec::new();
        if !self.eat(close) {
            let first = self.expr(0)?;
            let value = if open == "{" && self.eat(":") {
                Some(self.expr(0)?)
            } else {
                None
            };
            if open == "{" && value.is_none() {
                kind = "set";
            }
            entries.push((first, value));
            if self.peek().is("for") {
                clauses = self.comprehension_clauses()?;
                self.expect(close)?;
            } else {
                while !self.eat(close) {
                    self.expect(",")?;
                    if self.eat(close) {
                        break;
                    }
                    let key = self.expr(0)?;
                    let value = if kind == "dict" {
                        self.expect(":")?;
                        Some(self.expr(0)?)
                    } else {
                        None
                    };
                    entries.push((key, value));
                }
            }
        }
        Ok(Expression::Collection {
            close: Pos::of(&self.tokens[self.pos - 1]),
            kind,
            entries,
            clauses,
        })
    }
}

/// The token to mark when a collection display's allocation result is
/// used as the collection itself. Generators have no such delimiter here.
pub(super) fn display_end(value: &Expr) -> Option<Position> {
    let value = ungroup(value);
    let Expression::Collection { close, .. } = &value.kind else {
        return None;
    };
    (close.line != 0).then(|| Position {
        file: value.at.source(),
        line: close.line,
        column: close.column,
    })
}

/// What computed a `len(x)` call.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Length {
    /// A built-in collection, text or view: a stored count, never negative.
    Collection,
    /// A class or enum `len` method, which returns any i64.
    Method,
}

impl Lower<'_> {
    pub(super) fn augment(
        &mut self,
        target: &Expr,
        op: &str,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        if let Expression::Unary(star, call) = &ungroup(target).kind
            && star == "*"
            && references::reference_call(call)
        {
            return self.augment_returned_reference(target, call, op, value, ops);
        }
        if self.overloaded_augment(target, op, value, ops)? {
            return Ok(());
        }
        if self.dict_index_target(target) {
            return Err(target.at.error(references::dict_index_augment(op)));
        }
        if self.clist_projection(target)?.is_some() {
            return self.augment_clist_field(target, op, value, ops);
        }
        if let Expression::Index(base, index) = &ungroup(target).kind
            && let Some(class) = self.byte_place(base)
        {
            return self.augment_byte(&class, (base, index), op, value, &target.at, ops);
        }
        let ty = self.place_type(target).ok_or_else(|| {
            target.at.error("augmented assignment requires an existing writable binding, field, or collection element")
        })?;
        if !ty.is_numeric() {
            return Err(target
                .at
                .error("augmented assignment currently requires a numeric destination"));
        }
        if let Some(slot) = self.owned_local(target)? {
            return self.augment_local(target, slot, ty, op, value, ops);
        }
        let mut indices = Vec::new();
        self.assignment_indices(target, &mut indices, ops)?;
        // ElementRef consumes its observed key. Retained observation slots let
        // the read and write reuse it without reevaluating an index.
        let mut read_indices = Vec::new();
        for index in &indices {
            let key = self.locals[*index as usize - self.parameters].clone();
            let slot = self.slot(key, &target.at)?;
            ops.push(Op::LoadLocal(*index));
            ops.push(Op::StoreLocal(slot));
            read_indices.push(slot);
        }
        let view = self.indexed_element_view(target)?;
        let (_, read) =
            self.borrow_with_indices(target, false, &mut Some(read_indices.iter()), ops)?;
        match scalar_element_ref(ops) {
            Some(list) => self.scalar_row_read(list, view, ops),
            _ => {
                ops.push(Op::ReadRef(ty.clone()));
            }
        }
        // Keep the shared loan through RHS evaluation: it permits observation
        // but prevents replacing or resizing the owner behind the saved path.
        self.numeric_rhs(op, &ty, value, &target.at, ops)?;
        let result = self.slot(ty.clone(), &target.at)?;
        ops.push(Op::StoreLocal(result));
        ops.push(Op::UseLoan(read));
        let (_, write) = self.borrow_with_indices(target, true, &mut Some(indices.iter()), ops)?;
        match scalar_element_ref(ops) {
            Some(list) => {
                ops.push(Op::MoveLocal(result));
                self.scalar_row_write(list, view, ops);
            }
            _ => {
                ops.push(Op::MoveLocal(result));
                ops.push(Op::Swap);
                ops.push(Op::WriteRef(ty));
            }
        }
        ops.push(Op::UseLoan(write));
        Ok(())
    }

    /// `*f(...) op= value` calls `f` once and updates its returned referent
    /// (issue #598). The call's loan stays live through the value, as for
    /// `r = f(...); *r op= value`.
    fn augment_returned_reference(
        &mut self,
        target: &Expr,
        call: &Expr,
        op: &str,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let (ty, loan) = self.returned_reference(target, call, ops)?;
        if self.aliases.quantity(&ty).is_some() {
            let reference = Ty::Ref(Ty::arc(ty), true);
            let slot = self.slot(reference.clone(), &target.at)?;
            ops.push(Op::StoreLocal(slot));
            self.bind_reference(slot, loan, false, ops);
            let name = format!("$quantity_destination{slot}");
            self.bind(
                name.clone(),
                Local {
                    slot,
                    ty: reference,
                    mutable: false,
                },
            );
            let held = Expr {
                at: target.at.clone(),
                kind: Expression::Name(name),
            };
            let destination = Expr {
                at: target.at.clone(),
                kind: Expression::Unary("*".into(), Box::new(held.clone())),
            };
            self.quantity_augment(&destination, op, value, ops)?;
            self.release_operator_operand(&held, Some(loan), ops);
            return Ok(());
        }
        if !ty.is_numeric() {
            return Err(target
                .at
                .error("augmented assignment currently requires a numeric destination"));
        }
        ops.push(Op::Dup);
        ops.push(Op::ReadRef(ty.clone()));
        self.numeric_rhs(op, &ty, value, &target.at, ops)?;
        ops.push(Op::Access(self.loans[loan].root, true, Some(loan)));
        ops.push(Op::Swap);
        ops.push(Op::WriteRef(ty));
        ops.push(Op::UseLoan(loan));
        Ok(())
    }

    /// The slot of a target naming a local that holds its value directly, as
    /// opposed to a reference binding or closure capture, which update the
    /// referent through a borrow.
    fn owned_local(&self, target: &Expr) -> Result<Option<u8>> {
        let Expression::Name(name) = &ungroup(target).kind else {
            return Ok(None);
        };
        if self.captures.contains(name) {
            return Ok(None);
        }
        let Some(local) = self.names.get(name) else {
            return Ok(None);
        };
        if matches!(local.ty, Ty::Ref(..)) {
            return Ok(None);
        }
        if !local.mutable {
            return Err(target.at.error(format!(
                "immutable binding: `{name}` is immutable; declare it with `mut`"
            )));
        }
        Ok(Some(local.slot))
    }

    /// `name op= value` on a numeric local reads and writes the local directly.
    /// Taking its address instead would keep the local in stack memory (issue
    /// #361). A shared loan without an address still covers the RHS, so the
    /// RHS cannot modify or exclusively borrow the destination.
    fn augment_local(
        &mut self,
        target: &Expr,
        slot: u8,
        ty: Ty,
        op: &str,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        self.mark(&target.at, ops);
        let read = self.new_loan(slot, false, None, ops);
        let current = self.expr(target, ops)?;
        self.same(current, Some(ty.clone()), &target.at)?;
        self.numeric_rhs(op, &ty, value, &target.at, ops)?;
        ops.push(Op::UseLoan(read));
        self.mark(&target.at, ops);
        ops.push(Op::StoreLocal(slot));
        Ok(())
    }

    pub(super) fn unpack_tuple(
        &mut self,
        names: &[String],
        mutable: bool,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        if let Some((base, exclusive)) = self.borrowed_tuple(value) {
            return self.unpack_borrowed_tuple(names, mutable, base, exclusive, &value.at, ops);
        }
        Self::check_unpacked_arity(names.len(), value)?;
        // Reassigned bindings already have types that literals should take.
        let expected = names
            .iter()
            .map(|name| self.names.get(name).map(|local| local.ty.clone()))
            .collect::<Option<Vec<_>>>()
            .map(crate::sum::tuple);
        let expected = self.unpack_hint(expected, value);
        let ty = self
            .expr_expected(value, expected, ops)?
            .ok_or_else(|| value.at.error("expected a value, got ()"))?;
        let ty = self.unpack_list(ty, names.len(), &value.at, ops)?;
        let Ty::Enum(t) = &ty else {
            return Err(value.at.error("unpacking requires a tuple"));
        };
        if !t.tuple() {
            return Err(value.at.error("unpacking requires a tuple"));
        }
        let fields = &t.get().variants[0].fields;
        if fields.len() != names.len() {
            return Err(value.at.error("unpacking arity does not match tuple"));
        }
        let source = self.slot(ty.clone(), &value.at)?;
        ops.push(Op::StoreLocal(source));
        let mut seen = HashSet::default();
        let mut targets = Vec::new();
        for (name, ty) in names.iter().zip(fields) {
            if name != "_" && !seen.insert(name) {
                return Err(value.at.error("duplicate unpacking binding"));
            }
            if name == "_" {
                targets.push(None);
                continue;
            }
            let slot = if let Some(local) = self.names.get(name) {
                if mutable || !local.mutable {
                    return Err(value
                        .at
                        .error(format!("`{name}` is already bound or immutable")));
                }
                self.same(Some(ty.clone()), Some(local.ty.clone()), &value.at)?;
                local.slot
            } else {
                let slot = self.slot(ty.clone(), &value.at)?;
                self.bind(
                    name.clone(),
                    Local {
                        slot,
                        ty: ty.clone(),
                        mutable,
                    },
                );
                slot
            };
            targets.push(Some(slot));
        }
        // Move every element out at once; `_` positions are dropped here.
        ops.push(Op::MoveLocal(source));
        if let [ty] = fields.as_slice() {
            ops.push(Op::Enum(if ty.affine() {
                crate::sum::EnumOp::Take(t.clone(), 0, 0)
            } else {
                crate::sum::EnumOp::Field(t.clone(), 0, 0)
            }));
        } else {
            ops.push(Op::Split(t.clone(), 0));
        }
        ops.extend(
            targets
                .iter()
                .rev()
                .map(|slot| slot.map_or(Op::Drop, Op::StoreLocal)),
        );
        ops.push(Op::DropLocal(source));
        Ok(())
    }
    /// The tuple that unpacking a reference borrows: the place in `&t` or
    /// `&mut t`, or a `&T` or `&mut T` binding of a tuple, and whether the
    /// borrow is exclusive.
    fn borrowed_tuple<'e>(&self, value: &'e Expr) -> Option<(&'e Expr, bool)> {
        let (base, exclusive) = match &ungroup(value).kind {
            Expression::Unary(op, inner) if op == "&" || op == "&mut" => (&**inner, op == "&mut"),
            Expression::Name(n) => match self.names.get(n)?.ty {
                Ty::Ref(_, exclusive) => (value, exclusive),
                _ => return None,
            },
            _ => return None,
        };
        matches!(self.place_type(base)?, Ty::Enum(t) if t.tuple()).then_some((base, exclusive))
    }

    /// `a, b = r` for a reference `r` to a tuple binds `a = &r[0]` and
    /// `b = &r[1]`, or `&mut` ones for an exclusive `r`: each name borrows
    /// its element in place, as `for a, b in &pairs` needs.
    ///
    /// A precise loan of `r`, including a list or view loop element's, gives
    /// each name a loan of its own field. An imprecise one, such as a
    /// dictionary or set loop element's, covers the whole owner, so
    /// sibling field loans derived from it would conflict. The names then
    /// share one reborrow of `r`: their fields are disjoint, none of them can
    /// be retargeted, and the reborrow still conflicts with uses of `r`.
    fn unpack_borrowed_tuple(
        &mut self,
        names: &[String],
        mutable: bool,
        base: &Expr,
        exclusive: bool,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let Some(Ty::Enum(tuple)) = self.place_type(base) else {
            unreachable!("checked by borrowed_tuple")
        };
        if mutable {
            return Err(at.error(
                "unpacking a tuple reference binds references that cannot be reassigned; remove `mut`",
            ));
        }
        let fields = tuple.get().variants[0].fields.clone();
        if fields.len() != names.len() {
            return Err(at.error("unpacking arity does not match tuple"));
        }
        let imprecise = match &ungroup(base).kind {
            Expression::Name(name) => self
                .reference_locals
                .get(&self.names[name].slot)
                .is_some_and(|&parent| !self.loans[parent].precise),
            _ => false,
        };
        let shared = if imprecise {
            let (reference, loan) = self.borrow(base, exclusive, ops)?;
            let source = self.slot(reference, at)?;
            ops.push(Op::StoreLocal(source));
            self.reference_locals.insert(source, loan);
            Some((source, loan))
        } else {
            None
        };
        let borrow = if exclusive { "&mut" } else { "&" };
        let node = |kind| Expr {
            at: at.clone(),
            kind,
        };
        let mut seen = HashSet::default();
        for (position, (name, field)) in names.iter().zip(&fields).enumerate() {
            if name == "_" {
                continue;
            }
            if !seen.insert(name) {
                return Err(at.error("duplicate unpacking binding"));
            }
            if self.names.contains_key(name) {
                return Err(at.error(format!(
                    "`{name}` is already bound; unpacking a tuple reference binds new names"
                )));
            }
            let ty = Ty::Ref(Ty::arc(field.clone()), exclusive);
            let loan = if let Some((source, loan)) = shared {
                ops.extend([
                    Op::LoadLocal(source),
                    Op::Enum(crate::sum::EnumOp::FieldRef(
                        tuple.clone(),
                        0,
                        position,
                        exclusive,
                    )),
                ]);
                loan
            } else {
                let element = node(Expression::Unary(
                    borrow.into(),
                    Box::new(node(Expression::Index(
                        Box::new(base.clone()),
                        Box::new(node(Expression::Number(position.to_string()))),
                    ))),
                ));
                let (_, origin) = self.binding_value(&element, None, ops)?;
                let origin = origin.expect("a borrow has a loan");
                self.check_stored_reference(origin, at)?;
                origin
            };
            let slot = self.slot(ty.clone(), at)?;
            self.bind(
                name.clone(),
                Local {
                    slot,
                    ty,
                    mutable: false,
                },
            );
            if shared.is_some() {
                self.reference_locals.insert(slot, loan);
            } else {
                self.bind_reference(slot, loan, false, ops);
            }
            ops.push(Op::StoreLocal(slot));
        }
        Ok(())
    }

    /// Report a literal of the wrong length as an unpacking error before a
    /// type hint built from the targets can describe it as an annotation.
    fn check_unpacked_arity(targets: usize, value: &Expr) -> Result<()> {
        match &value.kind {
            Expression::Tuple(values) if values.len() != targets => {
                Err(value.at.error("unpacking arity does not match tuple"))
            }
            _ => Ok(()),
        }
    }

    fn unpack_list(&mut self, ty: Ty, count: usize, at: &Token, ops: &mut Vec<Op>) -> Result<Ty> {
        let Ty::List(element) = &ty else {
            return Ok(ty);
        };
        let element = (**element).clone();
        let source = self.slot(ty.clone(), at)?;
        ops.push(Op::StoreLocal(source));
        // The length check only reads the list, so the slot's copy is passed
        // without a retain and release (issue #813).
        ops.push(Op::LoadLocal(source));
        self.mark(at, ops);
        ops.push(Op::PushInt(Value::I64(count as i64)));
        ops.push(Op::Collection(CollectionOp::ListUnpack(ty.clone())));
        ops.push(Op::Drop);
        for index in 0..count {
            ops.push(Op::LoadLocal(source));
            ops.push(Op::PushInt(Value::I64(index as i64)));
            ops.push(Op::Collection(if element.affine() {
                CollectionOp::IterTake(ty.clone())
            } else {
                CollectionOp::IterGet(ty.clone())
            }));
        }
        let Ty::Enum(tuple) = crate::sum::tuple(vec![element; count]) else {
            unreachable!()
        };
        ops.push(Op::Enum(crate::sum::EnumOp::New(tuple.clone(), 0)));
        ops.push(Op::DropLocal(source));
        Ok(Ty::Enum(tuple))
    }

    fn unpack_hint(&self, expected: Type, value: &Expr) -> Type {
        if list_display(value).is_some() || matches!(self.place_type(value), Some(Ty::List(_))) {
            let Some(Ty::Enum(tuple)) = expected else {
                return None;
            };
            let fields = &tuple.get().variants[0].fields;
            let first = fields.first()?;
            fields
                .iter()
                .all(|field| field == first)
                .then(|| Ty::List(Ty::arc(first.clone())))
        } else {
            expected
        }
    }
    /// The iteration item has already been evaluated into an internal binding.
    /// Removing target names now leaves source expressions in the outer scope,
    /// then binds new locals rather than overwriting or destroying their owners.
    /// The enclosing loop/comprehension restores its saved names on exit.
    pub(super) fn unpack_iteration_bindings(
        &mut self,
        names: &[String],
        targets: Option<&[Expr]>,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        for name in names {
            self.names.remove(name);
        }
        if let Some(targets) = targets {
            self.unpack_nested(targets, false, value, ops)
        } else {
            self.unpack_tuple(names, false, value, ops)
        }
    }

    pub(super) fn unpack_nested(
        &mut self,
        targets: &[Expr],
        mutable: bool,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        if self.borrowed_tuple(value).is_some() {
            Parser::unpacking_names(targets)?;
            let names = targets
                .iter()
                .enumerate()
                .map(|(position, target)| match &ungroup(target).kind {
                    Expression::Name(name) => name.clone(),
                    _ => format!(
                        "<borrowed unpack {} {} {position}>",
                        value.at.line, value.at.column
                    ),
                })
                .collect::<Vec<_>>();
            self.unpack_tuple(&names, mutable, value, ops)?;
            for (target, name) in targets.iter().zip(names) {
                if let Expression::Tuple(children) = &ungroup(target).kind {
                    self.unpack_nested(
                        children,
                        mutable,
                        &Expr {
                            at: target.at.clone(),
                            kind: Expression::Name(name.clone()),
                        },
                        ops,
                    )?;
                    self.names.remove(&name);
                }
            }
            return Ok(());
        }
        self.assign_targets_inner(targets, mutable, value, ops)
    }

    /// Assign each component of `value` to its target, left to right, exactly
    /// as a single assignment to that target would. The right side is complete
    /// before the first write, so targets may exchange their values.
    pub(super) fn assign_targets(
        &mut self,
        targets: &[Expr],
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        fn names<'a>(targets: &'a [Expr], seen: &mut HashSet<&'a String>) -> Result<()> {
            for target in targets {
                match &ungroup(target).kind {
                    Expression::Tuple(children) => names(children, seen)?,
                    Expression::Name(name) if name != "_" && !seen.insert(name) => {
                        return Err(target.at.error("duplicate unpacking binding"));
                    }
                    _ => {}
                }
            }
            Ok(())
        }
        names(targets, &mut HashSet::default())?;
        self.unpack_nested(targets, false, value, ops)
    }

    fn assign_targets_inner(
        &mut self,
        targets: &[Expr],
        mutable: bool,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let mut seen = HashSet::default();
        for target in targets {
            match &ungroup(target).kind {
                Expression::Tuple(_) => {}
                Expression::Name(name) if name != "_" && !seen.insert(name) => {
                    return Err(target.at.error("duplicate unpacking binding"));
                }
                _ if self.dict_index_target(target) => {
                    return Err(target.at.error(references::DICT_INDEX_ASSIGNMENT));
                }
                _ => {}
            }
        }
        Self::check_unpack_target_shapes(targets, value)?;
        // Known target types let literals on the right take those types.
        let expected = targets
            .iter()
            .map(|target| self.unpack_target_hint(target))
            .collect::<Option<Vec<_>>>()
            .map(crate::sum::tuple);
        let expected = self.unpack_hint(expected, value);
        let ty = self
            .expr_expected(value, expected, ops)?
            .ok_or_else(|| value.at.error("expected a value, got ()"))?;
        let ty = self.unpack_list(ty, targets.len(), &value.at, ops)?;
        let Ty::Enum(t) = &ty else {
            return Err(value.at.error("unpacking requires a tuple"));
        };
        if !t.tuple() {
            return Err(value.at.error("unpacking requires a tuple"));
        }
        let fields = t.get().variants[0].fields.clone();
        if fields.len() != targets.len() {
            return Err(value.at.error("unpacking arity does not match tuple"));
        }
        let mut slots = Vec::new();
        for (target, ty) in targets.iter().zip(&fields) {
            slots.push(
                if matches!(&ungroup(target).kind, Expression::Name(name) if name == "_") {
                    None
                } else {
                    Some(self.slot(ty.clone(), &value.at)?)
                },
            );
        }
        if let [field] = fields.as_slice() {
            ops.push(Op::Enum(if field.affine() {
                crate::sum::EnumOp::Take(t.clone(), 0, 0)
            } else {
                crate::sum::EnumOp::Field(t.clone(), 0, 0)
            }));
        } else {
            // Primitive tuple producers already leave scalar fields on the
            // stack. Destructure without round-tripping through inline slots.
            // Only read-loan markers may intervene: no value has been stored,
            // borrowed or passed to another operation.
            let constructor = ops.iter().rposition(|op| !matches!(op, Op::UseLoan(_)));
            let fresh = fields.iter().all(|ty| ty.is_int() || *ty == Ty::Bool)
                && constructor.is_some_and(|index| {
                    matches!(&ops[index], Op::Enum(crate::sum::EnumOp::New(source, 0)) if source == t)
                });
            if fresh {
                ops.remove(constructor.unwrap());
            } else {
                ops.push(Op::Split(t.clone(), 0));
            }
        }
        ops.extend(
            slots
                .iter()
                .rev()
                .map(|slot| slot.map_or(Op::Drop, Op::StoreLocal)),
        );
        let values = match &value.kind {
            Expression::Tuple(values) => Some(values),
            _ => None,
        };
        for (i, (target, ty)) in targets.iter().zip(fields).enumerate() {
            let Some(slot) = slots[i] else {
                continue;
            };
            // No identifier contains `<`, so this cannot shadow a source name.
            let component = format!("<component {slot}>");
            self.names.insert(
                component.clone(),
                Local {
                    slot,
                    ty,
                    mutable: false,
                },
            );
            let source = Expr {
                at: values.map_or(&value.at, |values| &values[i].at).clone(),
                kind: Expression::Name(component.clone()),
            };
            if let Expression::Tuple(children) = &ungroup(target).kind {
                self.unpack_nested(children, mutable, &source, ops)?;
                self.names.remove(&component);
                ops.push(Op::DropLocal(slot));
                continue;
            }
            let kind = match &ungroup(target).kind {
                Expression::Name(name) => Statement::Assign {
                    name: name.clone(),
                    mutable,
                    annotation: None,
                    value: source,
                },
                _ => Statement::SetIndex {
                    target: target.clone(),
                    value: source,
                },
            };
            let assignment = Stmt {
                at: target.at.clone(),
                kind,
            };
            self.block_inner(std::slice::from_ref(&assignment), ops, &Tail::Discard)?;
            self.names.remove(&component);
            // A copied component must not stay alive until the block ends.
            ops.push(Op::DropLocal(slot));
        }
        Ok(())
    }
    fn check_unpack_target_shapes(targets: &[Expr], value: &Expr) -> Result<()> {
        Self::check_unpacked_arity(targets.len(), ungroup(value))?;
        if let Expression::Tuple(values) = &ungroup(value).kind {
            for (target, value) in targets.iter().zip(values) {
                if let Expression::Tuple(children) = &ungroup(target).kind {
                    Self::check_unpack_target_shapes(children, value)?;
                }
            }
        }
        Ok(())
    }

    fn unpack_target_hint(&self, target: &Expr) -> Type {
        match &ungroup(target).kind {
            Expression::Tuple(targets) => targets
                .iter()
                .map(|target| self.unpack_target_hint(target))
                .collect::<Option<Vec<_>>>()
                .map(crate::sum::tuple),
            _ => self.place_type(target),
        }
    }
    pub(super) fn tuple(
        &mut self,
        values: &[Expr],
        expected: Type,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let fields = match &expected {
            Some(Ty::Enum(t)) if t.tuple() => Some(&t.get().variants[0].fields),
            _ => None,
        };
        if fields.is_some_and(|f| f.len() != values.len()) {
            return Err(at.error("tuple arity does not match its annotation"));
        }
        let mut types = Vec::new();
        for (i, value) in values.iter().enumerate() {
            let expected = fields.map(|f| f[i].clone());
            // `expr_expected` pushes the unit itself when it has an expectation.
            let actual = match self.expr_expected(value, expected.clone(), ops)? {
                Some(actual) => actual,
                None => {
                    ops.push(Op::PushUnit);
                    Ty::Unit
                }
            };
            if let Some(expected) = expected {
                self.same(Some(actual.clone()), Some(expected), &value.at)?;
            }
            if let Some(barrier) = actual.storage_barrier() {
                return Err(value.at.error(barrier.message("tuples")));
            }
            types.push(actual);
        }
        if Ty::identity_names_exceed_limit(&types) || types.iter().any(|t| t.layout_depth() >= 64) {
            return Err(at.error("tuple exceeds the implementation type nesting limit"));
        }
        let Ty::Enum(t) = crate::sum::tuple(types) else {
            unreachable!()
        };
        let op = crate::sum::EnumOp::New(t, 0);
        let output = op.signature().unwrap().1;
        ops.push(Op::Enum(op));
        Ok(output)
    }
    pub(super) fn system_call(
        &mut self,
        operation: CollectionOp,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let (inputs, output) = operation.signature();
        if args.len() != inputs.len() {
            return Err(at.error(format!(
                "expected {} arguments, got {}",
                inputs.len(),
                args.len()
            )));
        }
        let range_method = matches!(
            operation,
            CollectionOp::TextView(crate::text::TextViewOp::Apply(_))
        );
        let mut loans = Vec::new();
        for (index, (arg, expected)) in args.iter().zip(inputs).enumerate() {
            if let Ty::View(element, mutable) = &expected {
                // A text method accepting str also accepts a substring view.
                // Its range backend represents both as views; keep the source
                // parameter type when checking an argument to the str overload.
                let text_arg = self.aliases.data.has_coercions
                    && index != 0
                    && **element == Ty::Text
                    && range_method;
                let (ty, loan) = self.view_call_argument(
                    arg,
                    *mutable,
                    **element == Ty::Text,
                    text_arg,
                    None,
                    ops,
                )?;
                self.same(Some(ty), Some(expected.clone()), &arg.at)?;
                loans.push(loan);
                continue;
            }
            if let Some(loan) = self.buffer_storage(arg, &expected, false, ops)? {
                loans.push(loan);
                continue;
            }
            let (actual, reads) = self.observed_argument(arg, expected.clone(), ops)?;
            self.same(Some(actual), Some(expected), &arg.at)?;
            loans.extend(reads);
        }
        self.emit_factory(operation, &output, at, ops)?;
        Self::end_reads(loans, ops);
        Ok(Some(output))
    }

    pub(super) fn emit_factory(
        &mut self,
        operation: CollectionOp,
        _output: &Ty,
        _at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let operation = self.scoped_operation(operation, _output, _at, ops)?;
        ops.push(Op::Collection(operation));
        Ok(())
    }

    /// A temporary operand slot. The caller returns it to `spare_operands`
    /// after the operand is consumed or its reference is no longer needed.
    pub(super) fn operand_slot(&mut self, ty: Ty, at: &Token) -> Result<u8> {
        let parameters = self.parameters;
        let locals = &self.locals;
        match (self.spare_operands.iter())
            .position(|&slot| locals[slot as usize - parameters] == ty)
        {
            Some(index) => Ok(self.spare_operands.swap_remove(index)),
            None => self.slot(ty, at),
        }
    }

    pub(super) fn slot(&mut self, ty: Ty, at: &Token) -> Result<u8> {
        self.restore_observation_slots();
        let slot = u8::try_from(self.parameters + self.locals.len())
            .map_err(|_| at.error("at most 256 parameter/local slots are supported"))?;
        self.locals.push(ty);
        Ok(slot)
    }

    pub(super) fn expr_expected(
        &mut self,
        e: &Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        self.note_postfix_operand(e);
        let hint = match &expected {
            Some(Ty::Enum(sum)) if sum.anonymous() => self.anonymous_member_hint(e, sum)?,
            _ => expected.clone(),
        };
        let ty = self.expr_hinted(e, hint, ops)?;
        self.widen_to_expected(ty, expected, ops)
    }

    /// `e` as a value stored into a slot of type `expected`: a unit
    /// expression, which has no operand, pushes the unit word (issue #870).
    pub(super) fn stored_value(
        &mut self,
        e: &Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let ty = self.expr_expected(e, expected, ops)?;
        Ok(self.stored(ty, ops))
    }

    /// The member of an anonymous sum that a constructor-like `e` builds, or
    /// the sum itself. Outlined from `expr_expected`, which every operand of a
    /// nested call recurses through (issue #849).
    #[inline(never)]
    pub(super) fn anonymous_member_hint(
        &self,
        e: &Expr,
        sum: &crate::nominal::Nominal<crate::sum::EnumType>,
    ) -> Result<Type> {
        let mut hint = Some(Ty::Enum(sum.clone()));
        let candidates: Option<Vec<Ty>> = match &ungroup(e).kind {
                Expression::Call(name, _) | Expression::Name(name)
                    if enums::prelude_variant(name) && !self.names.contains_key(name) =>
                {
                    Some(sum.get().variants.iter().map(|v| &v.fields[0])
                        .filter(|ty| enums::prelude_owner(name, ty)).cloned().collect())
                }
                Expression::Tuple(values) => Some(sum.get().variants.iter().map(|v| &v.fields[0])
                    .filter(|ty| matches!(ty, Ty::Enum(t) if t.tuple() && t.get().variants[0].fields.len() == values.len()))
                    .cloned().collect()),
                Expression::Collection { kind, .. } if *kind != "generator" => Some(sum.get().variants.iter().map(|v| &v.fields[0])
                    .filter(|ty| matches!(ty, Ty::Enum(t) if t.is_result() && kind_matches(kind, &t.get().variants[0].fields[0])))
                    .cloned().collect()),
                // `[..]?` and `list()?` produce the collection itself, so
                // select the collection member before checking elements.
                Expression::Try(inner) => match &ungroup(inner).kind {
                    Expression::Collection { kind, .. } if *kind != "generator" => Some(sum.get().variants.iter().map(|v| &v.fields[0])
                        .filter(|ty| kind_matches(kind, ty)).cloned().collect()),
                    Expression::Call(name, args)
                        if matches!(name.as_str(), "list" | "dict" | "set")
                            && args.is_empty()
                            && !self.names.contains_key(name) =>
                    {
                        Some(sum.get().variants.iter().map(|v| &v.fields[0])
                            .filter(|ty| kind_matches(name, ty)).cloned().collect())
                    }
                    _ => None,
                }
                .filter(|candidates: &Vec<Ty>| !candidates.is_empty()),
                _ => None,
            };
        if let Some(mut candidates) = candidates {
            if candidates.len() > 1 {
                return Err(e.at.error("ambiguous anonymous sum constructor context; construct a member with an explicit type first"));
            }
            hint = candidates.pop();
        }
        Ok(hint)
    }

    /// Widens a lowered value to the anonymous sum its context expects.
    #[inline(never)]
    fn widen_to_expected(&mut self, ty: Type, expected: Type, ops: &mut Vec<Op>) -> Result<Type> {
        Ok(match (ty, expected) {
            // A stored unit read where unit is expected (a `-> ()` tail, for
            // example) is the unit expression, which has no operand.
            (Some(Ty::Unit), None) => {
                ops.push(Op::Drop);
                None
            }
            (None, Some(expected)) if crate::sum::accepts(&expected, &Ty::Unit) => {
                ops.push(Op::PushUnit);
                if expected != Ty::Unit {
                    ops.push(Op::Enum(crate::sum::EnumOp::Widen(
                        Box::new(Ty::Unit),
                        Box::new(expected.clone()),
                    )));
                }
                Some(expected)
            }
            (Some(ty), Some(expected)) if crate::generator::joins_into(&ty, &expected) => {
                // A member producer moves into storage for the joined frame
                // the context expects (issue #872).
                ops.push(Op::JoinFrame(Box::new((ty, expected.clone()))));
                Some(expected)
            }
            (Some(ty), Some(expected)) => {
                let ty = self.unbox_to(ty, &expected, ops);
                // A closure signature among the members takes this producer,
                // as a returned closure resolves a declared one (issue #336).
                let expected = match crate::sum::infer_producers(&expected, &ty) {
                    Some(refined) if ty != expected && !crate::sum::accepts(&expected, &ty) => {
                        refined
                    }
                    _ => expected,
                };
                if ty != expected && crate::sum::accepts(&expected, &ty) {
                    ops.push(Op::Enum(crate::sum::EnumOp::Widen(
                        Box::new(ty),
                        Box::new(expected.clone()),
                    )));
                    Some(expected)
                } else {
                    Some(ty)
                }
            }
            (ty, _) => ty,
        })
    }

    /// Lowers `e` given the type its context expects. Operands of nested calls
    /// and operator chains recurse through this frame, so the arms are decided
    /// by `hinted_form`, whose frame is gone before an operand is lowered
    /// (issue #849).
    pub(super) fn expr_hinted(
        &mut self,
        e: &Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if self.propagated.is_some()
            && matches!(e.kind, Expression::Call(..) | Expression::Method(..))
            && self.propagated == expected
        {
            return self.propagated_call(e, expected, ops);
        }
        let method = match (&e.kind, &expected) {
            (Expression::Method(..), Some(ty)) => Some(ty.clone()),
            _ => None,
        };
        match self.hinted_form(e, expected, ops)? {
            Hinted::Done(ty) => Ok(ty),
            Hinted::Block(body, expected) => self.suite_value(&e.at, body, expected, ops),
            Hinted::Expr => match method {
                Some(expected) => self.method_expected(e, expected, ops),
                None => self.expr(e, ops),
            },
            Hinted::Expected(inner, expected) => self.expr_expected(inner, expected, ops),
            Hinted::Arithmetic(ty) => self.hinted_arithmetic(e, ty, ops),
        }
    }

    /// A call that is the direct operand of `?` (possibly through branch
    /// arms). Its arguments are lowered without the `?` context, so a nested
    /// call that expects the same type still takes its error as evidence.
    #[inline(never)]
    fn propagated_call(&mut self, e: &Expr, expected: Type, ops: &mut Vec<Op>) -> Result<Type> {
        let context = self.propagated.take();
        let outer = std::mem::replace(&mut self.open_operand, std::ptr::addr_of!(*e) as usize);
        let ty = self.expr_hinted(e, expected, ops);
        self.open_operand = outer;
        self.propagated = context;
        ty
    }

    /// `left op right` for an arithmetic operator in a numeric context.
    fn hinted_arithmetic(&mut self, e: &Expr, ty: Ty, ops: &mut Vec<Op>) -> Result<Type> {
        let Expression::Binary(op, left, right) = &e.kind else {
            unreachable!("hinted_arithmetic lowers binary nodes")
        };
        if let Some(result) = self.overloaded_binary(e, ops)? {
            return Ok(result);
        }
        self.numeric_binary(op, left, right, ty, &e.at, ops)
            .map(Some)
    }

    /// Lowers the forms of `e` that use `expected` and do not recurse per
    /// level of a chain, or says which lowering `expr_hinted` should run.
    #[inline(never)]
    fn hinted_form<'e>(
        &mut self,
        e: &'e Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Hinted<'e>> {
        if let Some(expected) = &expected
            && let Some(ty) = self.constructor_expected(e, expected, ops)?
        {
            return Ok(Hinted::Done(Some(ty)));
        }
        let ty = match &e.kind {
            Expression::Method(base, name, args, _)
                if matches!(name.as_str(), "collect" | "try_collect")
                    && (self.is_pipeline(base) || self.is_generator_source(base)) =>
            {
                self.pipeline_collect(base, name, args, expected, ops)
                    .map(Some)
            }
            Expression::Name(name)
                if !self.names.contains_key(name)
                    && self.generics.templates.contains_key(name)
                    && matches!(expected, Some(Ty::Callable(_))) =>
            {
                let Some(Ty::Callable(signature)) = expected else {
                    unreachable!()
                };
                self.infer_function_value(name, &signature, &e.at, ops)
                    .map(Some)
            }
            Expression::Try(value) => self.propagate(e, value, expected, ops),
            Expression::Slice(..) => self.slice(e, expected, ops).map(Some),
            Expression::Match(value, cases) => self.match_value(&e.at, value, cases, expected, ops),
            Expression::Checked(suite, body) => {
                self.checked_value(&e.at, *suite, body, expected, ops)
            }
            Expression::Block(body) => return Ok(Hinted::Block(body, expected)),

            Expression::Method(base, name, args, _)
                if sum_methods::method(name)
                    && !self
                        .place_type(base)
                        .map(classes::unbox)
                        .as_ref()
                        .is_some_and(classes::inherent_receiver) =>
            {
                self.sum_method(base, name, args, expected, ops)
            }
            Expression::Method(base, name, args, _)
                if matches!(name.as_str(), "unwrap_or" | "ok_or")
                    && !self
                        .place_type(base)
                        .map(classes::unbox)
                        .as_ref()
                        .is_some_and(classes::inherent_receiver) =>
            {
                self.sum_default(base, name, args, expected, ops)
            }
            Expression::Method(base, name, args, _)
                if name == "unwrap"
                    && !self
                        .place_type(base)
                        .map(classes::unbox)
                        .as_ref()
                        .is_some_and(classes::inherent_receiver) =>
            {
                self.unwrap_result(base, args, expected, ops)
            }
            Expression::Call(name, args)
                if name == crate::atomic::ATOMIC && matches!(&expected, Some(Ty::Atomic(_))) =>
            {
                self.atomic_new(None, args, expected, &e.at, ops)
            }
            Expression::Call(name, args)
                if name == "range"
                    && matches!(&expected, Some(Ty::Range(_)))
                    && !self.names.contains_key(name) =>
            {
                let Some(Ty::Range(t)) = expected else {
                    unreachable!()
                };
                self.range(args, (*t).clone(), &e.at, ops).map(Some)
            }
            _ if expected
                .as_ref()
                .is_some_and(|t| self.aliases.bounded(t).is_some())
                && nonzero::literal(e) =>
            {
                self.bounded_literal(e, expected.as_ref().unwrap(), ops)
            }
            Expression::Number(n)
                if expected
                    .as_ref()
                    .is_some_and(|ty| ty.domain_element().is_some())
                    && !numeric_suffix(n)
                    && !n.contains(['.', 'e', 'E']) =>
            {
                self.nonzero_literal(e, expected.as_ref().unwrap(), ops)
            }
            Expression::Unary(op, inner)
                if op == "-"
                    && expected
                        .as_ref()
                        .is_some_and(|ty| ty.domain_element().is_some())
                    && matches!(&ungroup(inner).kind, Expression::Number(n)
                        if !numeric_suffix(n) && !n.contains(['.', 'e', 'E'])) =>
            {
                self.nonzero_literal(e, expected.as_ref().unwrap(), ops)
            }
            Expression::Number(n)
                if expected.as_ref().is_some_and(|ty| {
                    ty.is_numeric() && (ty.is_float() || !n.contains(['.', 'e', 'E']))
                }) && !numeric_suffix(n) =>
            {
                self.number(&format!("{n}{}", expected.unwrap()), false, &e.at, ops)
                    .map(Some)
            }
            Expression::Unary(op, inner)
                if op == "-"
                    && expected.as_ref().is_some_and(Ty::is_numeric)
                    && matches!(&ungroup(inner).kind, Expression::Number(n)
                        if !numeric_suffix(n) && (expected.as_ref().is_some_and(Ty::is_float)
                            || !n.contains(['.', 'e', 'E']))) =>
            {
                let Expression::Number(n) = &ungroup(inner).kind else {
                    unreachable!()
                };
                self.number(&format!("{n}{}", expected.unwrap()), true, &e.at, ops)
                    .map(Some)
            }
            Expression::Binary(op, ..)
                if matches!(op.as_str(), "+" | "-" | "*" | "/" | "//" | "%")
                    && expected.as_ref().is_some_and(Ty::is_numeric) =>
            {
                return Ok(Hinted::Arithmetic(expected.unwrap()));
            }
            Expression::Tuple(values) => self.tuple(values, expected, &e.at, ops).map(Some),
            Expression::Call(name, args)
                if enums::prelude_variant(name) && !self.names.contains_key(name) =>
            {
                self.prelude_constructor(name, Some(args), expected, &e.at, ops)
            }
            Expression::Name(name)
                if enums::prelude_variant(name) && !self.names.contains_key(name) =>
            {
                self.prelude_constructor(name, None, expected, &e.at, ops)
            }
            Expression::Call(name, args)
                if matches!(name.as_str(), "Shared" | "Box")
                    && let Some(content) =
                        expected.as_ref().and_then(|ty| owned_content(name, ty)) =>
            {
                if name == "Shared" {
                    self.shared_new(None, Some(content), args, &e.at, ops)
                } else {
                    self.box_new(args, Some(content), &e.at, ops).map(Some)
                }
            }
            Expression::Call(name, args)
                if let Some(expected) = &expected
                    && let Some(symbol) =
                        self.expected_constructor_instance(name, expected, &e.at)? =>
            {
                self.call_named(&symbol, args, &e.at, ops)
            }
            Expression::Call(name, _)
                if expected.is_some()
                    && !self.names.contains_key(name)
                    && self.generics.templates.contains_key(name) =>
            {
                self.generic_call_in_context(e, expected.unwrap(), ops)
            }
            Expression::Collection { .. } => self.fallible_display(e, expected, ops).map(Some),
            Expression::Call(name, args)
                if matches!(name.as_str(), "list" | "dict" | "set")
                    && args.is_empty()
                    && !self.names.contains_key(name) =>
            {
                let expected = match expected {
                    Some(Ty::Enum(t)) if t.propagatable() && !t.is_option() => {
                        Some(t.get().variants[0].fields[0].clone())
                    }
                    other => other,
                };
                let ty = expected.ok_or_else(|| {
                    e.at.error("empty collection needs a type annotation or typed constructor")
                })?;
                if !kind_matches(name, &ty) {
                    return Err(e.at.error("collection type does not match its annotation"));
                }
                self.construct(ty, args, &e.at, ops).map(Some)
            }
            Expression::Group(inner) => return Ok(Hinted::Expected(inner, expected)),
            Expression::Conditional { condition, yes, no } => {
                let cond = self.expr(condition, ops)?;
                self.same(cond, Some(Ty::Bool), &condition.at)?;
                let (mut a, mut b) = (Vec::new(), Vec::new());
                // A join an earlier pass found here is more specific than a
                // context that names only the item type.
                let expected = self.hinted_expected(&e.at, expected);
                let ty = self.expr_expected(yes, expected.clone(), &mut a)?;
                self.clear_mismatch();
                let other = self.expr_expected(no, expected.or_else(|| ty.clone()), &mut b);
                let other = self.joined_branch(&e.at, &ty, other)?;
                let owned = (
                    references::owned_frame(&ty),
                    references::owned_frame(&other),
                );
                let ty = match self.join_conditional(&ty, &other, &mut a, &mut b) {
                    Some(joined) => Some(joined),
                    None => {
                        if !self.join_mismatched(&e.at, &ty, &other) {
                            self.same(other, ty.clone(), &e.at)?;
                        }
                        ty
                    }
                };
                self.conditional_value(e, (yes, no), owned, (a, b), ty, ops)
            }
            _ => return Ok(Hinted::Expr),
        };
        ty.map(Hinted::Done)
    }

    /// A call `e` of a generic function's name whose context expects
    /// `expected`. A builtin of that name keeps its meaning.
    #[inline(never)]
    fn generic_call_in_context(
        &mut self,
        e: &Expr,
        expected: Ty,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if let Some(result) = self.call_builtin(e, ops)? {
            return Ok(result);
        }
        let Expression::Call(name, args) = &e.kind else {
            unreachable!("generic_call_in_context lowers calls")
        };
        let expected = generics::Expectation {
            ty: &expected,
            open_error: std::ptr::addr_of!(*e) as usize == self.open_operand,
        };
        self.generic_call_expected(name, args, expected, &e.at, ops)
    }

    pub(super) fn fallible_display(
        &mut self,
        e: &Expr,
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        if let Some(memo) = self
            .operand_memo
            .as_ref()
            .and_then(|memo| memo.comprehension(e, &expected))
        {
            return self.with_operand_memo(memo, |lower| lower.lower_display(e, expected, ops));
        }
        self.lower_display(e, expected, ops)
    }

    /// Reserve the owner before the iterator so an early return drops the
    /// frame, then the partial collection, then any enclosing context.
    /// A filter or element can emit that cleanup before we know the type.
    /// Use a managed placeholder until we infer the collection below.
    fn display_owner(&mut self, at: &Token) -> Result<u8> {
        self.slot(Ty::Str, at)
    }

    fn lower_display(&mut self, e: &Expr, expected: Type, ops: &mut Vec<Op>) -> Result<Ty> {
        let Expression::Collection {
            kind,
            entries,
            clauses,
            ..
        } = &e.kind
        else {
            unreachable!()
        };
        let kind = *kind;
        if let Some(ty @ Ty::Array(..)) = expected.as_ref() {
            if kind != "list" || !clauses.is_empty() || entries.is_empty() {
                return Err(e.at.error("array context requires a nonempty list literal; use array[T, 0].filled(value) for an empty array"));
            }
            return self.array_literal(ty.clone(), entries, &e.at, ops);
        }
        if kind == "generator" {
            return self.generator_expression(&entries[0].0, clauses, &e.at, ops);
        }
        let expected = match expected {
            Some(Ty::Enum(t))
                if t.propagatable()
                    && !t.is_option()
                    && (crate::sum::accepts(&t.get().variants[1].fields[0], &crate::sum::alloc_error())
                        || t.discards_error()) =>
            {
                Some(t.get().variants[0].fields[0].clone())
            }
            None => None,
            _ => {
                return Err(e
                    .at
                    .error("collection literal returns Result[collection, AllocError]; use `?` to propagate allocation failure"))
            }
        };
        if expected.as_ref().is_some_and(|ty| !kind_matches(kind, ty)) {
            return Err(e.at.error("collection type does not match its annotation"));
        }
        // An empty display has no inserts or partial result to clean up.
        // Return the constructor's Result directly, including any refusal.
        if entries.is_empty()
            && let Some(ty) = expected
        {
            return self
                .fallible_constructor(ty, "new", &[], &e.at, ops)
                .map(Option::unwrap);
        }
        if let Some(output) =
            self.comprehension_pipeline(kind, entries, clauses, expected.clone(), &e.at, ops)?
        {
            return Ok(output);
        }
        let start = self.locals.len();
        let owner = self.display_owner(&e.at)?;
        let pending = self.slot(crate::sum::allocation_result(), &e.at)?;
        let mut ty = expected;
        let mut holder = None;
        let mut body = Vec::new();
        let saved = self.names.clone();
        let count = self.comprehension(
            clauses,
            entries,
            kind,
            owner,
            &mut ty,
            &mut holder,
            pending,
            &mut body,
        )?;
        self.names = saved;
        let ty = ty.ok_or_else(|| {
            let (annotation, display) = if kind == "list" {
                ("list[i64]", "[]")
            } else {
                ("dict[str, i64]", "{}")
            };
            e.at.error(format!(
                "empty collection needs a type; annotate the binding, as in `name: {annotation} = {display}?`, or use a typed constructor, as in `{annotation}()?`"
            ))
        })?;
        if ty.layout_depth() >= 64 {
            return Err(e
                .at
                .error("type nesting exceeds the implementation limit of 64"));
        }
        self.locals[owner as usize - self.parameters] = ty.clone();
        let output = crate::sum::result(ty.clone(), crate::sum::alloc_error());
        // Only a list retains one slot per insert. A set or dict can have
        // repeated keys even when we know how many entries will be produced.
        let capacity = if kind == "list" {
            count.unwrap_or(0)
        } else {
            0
        };
        if let Some(held) = holder {
            ops.push(Op::Loan(self.loans[held].clone()));
        }
        ops.push(Op::PushInt(Value::I64(capacity)));
        self.emit_factory(CollectionOp::TryNew(ty.clone()), &output, &e.at, ops)?;
        finish_collection(
            &output,
            &crate::sum::allocation_result(),
            owner,
            pending,
            body,
            ops,
        );
        self.cleanup(start, ops);
        if let Some(held) = holder {
            let result_loan = self.new_loan(self.loans[held].root, false, Some(held), ops);
            self.loans[result_loan].precise = false;
            if let Some(Op::Loan(fact)) = ops.last_mut() {
                *fact = self.loans[result_loan].clone();
            }
        } else if ty.is_view_list() {
            let held = self.empty_holder_loan(&ty, &e.at, ops)?;
            self.loans[held].precise = false;
            if let Some(Op::Loan(fact)) = ops.last_mut() {
                *fact = self.loans[held].clone();
            }
        }
        Ok(output)
    }

    /// Return a count only if every loop has a constant trip count and
    /// every iteration inserts all entries. Never hoist an inner expression.
    #[allow(clippy::too_many_arguments)]
    fn comprehension(
        &mut self,
        clauses: &[Clause],
        entries: &[(Expr, Option<Expr>)],
        kind: &str,
        result: u8,
        ty: &mut Type,
        holder: &mut Option<usize>,
        pending: u8,
        ops: &mut Vec<Op>,
    ) -> Result<Option<i64>> {
        match clauses.split_first() {
            Some((Clause::For(name, iterable), rest)) => {
                let count = self.constant_range_len(iterable);
                let saved = self.names.clone();
                let start = self.locals.len();
                let Iteration {
                    condition,
                    mut body,
                    step,
                    cleanup,
                    ..
                } = self.iteration(
                    name,
                    iterable,
                    comprehension_hint(name, entries, ty.as_ref()),
                    ops,
                )?;
                let temporary_start = self.expression_temps.len();
                let inner = self
                    .comprehension(rest, entries, kind, result, ty, holder, pending, &mut body)?;
                self.finish_temporaries(temporary_start, &mut body);
                body.extend(allocation_succeeded(pending));
                body.push(branch(vec![], vec![Op::Break]));
                body.extend(step);
                ops.push(Op::Loop {
                    condition: condition.into(),
                    body: body.into(),
                });
                ops.extend(cleanup);
                self.cleanup(start, ops);
                self.names = saved;
                Ok(count.zip(inner).and_then(|(a, b)| a.checked_mul(b)))
            }
            Some((Clause::Unpack(names, targets, value), rest)) => {
                self.unpack_iteration_bindings(names, Some(targets), value, ops)?;
                self.comprehension(rest, entries, kind, result, ty, holder, pending, ops)
            }
            Some((Clause::If(condition), rest)) => {
                let temporary_start = self.expression_temps.len();
                let cond = self.expr(condition, ops)?;
                self.same(cond, Some(Ty::Bool), &condition.at)?;
                self.finish_temporaries(temporary_start, ops);
                let mut body = Vec::new();
                self.comprehension(rest, entries, kind, result, ty, holder, pending, &mut body)?;
                ops.push(branch(body, Vec::new()));
                Ok(None)
            }
            None => {
                // Each operand moves from a hidden local into the insert, which
                // adopts its count, and the result is loaded right before it, so
                // codegen reads it in place (issue #826). The locals are empty
                // outside that window, so entries and later displays reuse them.
                let mut operands: Option<(Ty, Vec<u8>)> = None;
                for (key, value) in entries {
                    let entry_start = ops.len();
                    let inferred =
                        self.comprehension_entry(key, value.as_ref(), kind, ty, holder, ops)?;
                    if operands
                        .as_ref()
                        .is_none_or(|(known, _)| *known != inferred)
                    {
                        if let Some((_, slots)) = operands.take() {
                            self.spare_operands.extend(slots);
                        }
                        let mut types = vec![inferred.element().expect("collection element")];
                        if let Ty::Dict(_, v) = &inferred {
                            types.push((**v).clone());
                        }
                        let slots = types
                            .into_iter()
                            .map(|t| self.operand_slot(t, &key.at))
                            .collect::<Result<_>>()?;
                        operands = Some((inferred.clone(), slots));
                    }
                    let (_, slots) = operands.as_ref().unwrap();
                    ops.extend(slots.iter().rev().map(|&slot| Op::StoreLocal(slot)));
                    ops.push(Op::LoadLocal(result));
                    ops.extend(slots.iter().map(|&slot| Op::MoveLocal(slot)));
                    ops.push(Op::Collection(CollectionOp::TryInsert(inferred)));
                    ops.push(Op::StoreLocal(pending));
                    let entry = ops.split_off(entry_start);
                    ops.extend(allocation_succeeded(pending));
                    ops.push(branch(entry, vec![]));
                }
                if let Some((_, slots)) = operands {
                    self.spare_operands.extend(slots);
                }
                Ok(i64::try_from(entries.len()).ok())
            }
        }
    }

    /// Push one entry's key, then its value for a dict, and refine the
    /// collection type `ty` from them. Returns the refined collection type.
    fn comprehension_entry(
        &mut self,
        key: &Expr,
        value: Option<&Expr>,
        kind: &str,
        ty: &mut Type,
        holder: &mut Option<usize>,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let element = ty.as_ref().and_then(Ty::element);
        let borrowed_list_entry = kind == "list"
            && value.is_none()
            && (element.as_ref().is_some_and(Ty::shared_list_element)
                || (element.is_none()
                    && (self.is_view(key)
                        || matches!(&ungroup(key).kind, Expression::Unary(op, _) if op == "&")
                        || self
                            .expression_type_hint(key)
                            .is_some_and(|t| t.shared_list_element()))));
        let (k, elem_loan) = if borrowed_list_entry {
            let (k, loan) = self.lower_view_list_element(key, element, ops)?;
            (k, Some(loan))
        } else {
            (self.stored_value(key, element, ops)?, None)
        };
        let inferred = if let Some(value) = value {
            let expected = match ty {
                Some(Ty::Dict(_, v)) => Some((**v).clone()),
                _ => None,
            };
            let v = self.stored_value(value, expected, ops)?;
            if !k.hashable() {
                return Err(key
                    .at
                    .error(k.key_type_error("dictionary keys must satisfy KeyType")));
            }
            Ty::Dict(Ty::arc(k), Ty::arc(v))
        } else if kind == "set" {
            if !k.hashable() {
                return Err(key
                    .at
                    .error(k.key_type_error("set elements must satisfy KeyType")));
            }
            Ty::Set(Ty::arc(k))
        } else {
            Ty::List(Ty::arc(k))
        };
        if let Some(expected) = ty {
            self.same(Some(inferred.clone()), Some(expected.clone()), &key.at)?;
        }
        // Key admission already excludes every key storage barrier.
        let barrier = match &inferred {
            Ty::List(t) if t.shared_list_element() => None,
            Ty::Dict(_, t) | Ty::List(t) | Ty::Set(t) => t.storage_barrier(),
            _ => None,
        };
        if let Some(barrier) = barrier {
            if matches!(&inferred, Ty::List(t) if matches!(**t, Ty::Ref(_, true) | Ty::View(_, true)))
            {
                return Err(key.at.error(
                    "lists cannot store mutable references or exclusive views; store shared `&T`, `&[T]`, or `&strview` instead",
                ));
            }
            let hint = match (&inferred, value) {
                (Ty::Dict(_, t), Some(value)) => copy_hint(value, t),
                (Ty::List(t) | Ty::Set(t), _) => copy_hint(key, t),
                _ => None,
            }
            .unwrap_or_default();
            return Err(key
                .at
                .error(format!("{}{hint}", barrier.message("collections"))));
        }
        if inferred.is_view_list() {
            let elem_loan = match elem_loan {
                Some(loan) => loan,
                None => self.reference_origin(key, ops)?,
            };
            self.check_stored_reference(elem_loan, &key.at)?;
            let held = match *holder {
                Some(held) => held,
                None => {
                    let mut scratch = Vec::new();
                    let held = self.empty_holder_loan(&inferred, &key.at, &mut scratch)?;
                    self.loans[held].precise = false;
                    self.holders.entry(held).or_default();
                    *holder = Some(held);
                    held
                }
            };
            self.assign_holder(held, elem_loan, &key.at, ops)?;
        }
        *ty = Some(inferred.clone());
        Ok(inferred)
    }

    /// Lower a comprehension with one `for` and any `if` clauses as the
    /// pipeline `iter(s).filter(..).map(..).collect()`: the same iteration,
    /// filter steps and known-length reserve. Other shapes return `None`.
    fn comprehension_pipeline(
        &mut self,
        kind: &str,
        entries: &[(Expr, Option<Expr>)],
        clauses: &[Clause],
        expected: Type,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Ty>> {
        let ([Clause::For(names, iterable), filters @ ..], [(key, value)]) = (clauses, entries)
        else {
            return Ok(None);
        };
        if kind == "list"
            && (expected.as_ref().is_some_and(Ty::is_view_list)
                || self.is_view(key)
                || matches!(&ungroup(key).kind, Expression::Unary(op, _) if op == "&" || op == "&mut")
                || self
                    .expression_type_hint(key)
                    .is_some_and(|t| t.carries_loan())
                || self
                    .place_type(iterable)
                    .or_else(|| self.expression_type_hint(iterable))
                    .map(Ty::referent_or_self)
                    .is_some_and(|t| t.is_view_list()))
        {
            return Ok(None);
        }
        if filters
            .iter()
            .any(|clause| matches!(clause, Clause::For(..)))
        {
            return Ok(None);
        }
        let start = self.locals.len();
        let saved = self.names.clone();
        let owner = self.display_owner(at)?;
        let hint = comprehension_hint(names, entries, expected.as_ref());
        let mut iteration = self.iteration(names, iterable, hint, ops)?;
        for filter in filters {
            if let Clause::Unpack(names, targets, value) = filter {
                self.unpack_iteration_bindings(names, Some(targets), value, &mut iteration.body)?;
                continue;
            }
            let Clause::If(condition) = filter else {
                unreachable!()
            };
            let temporaries = self.expression_temps.len();
            let accepted = self.expr(condition, &mut iteration.body)?;
            self.same(accepted, Some(Ty::Bool), &condition.at)?;
            self.finish_temporaries(temporaries, &mut iteration.body);
            iteration.exact_len = None;
            let mut rejected = iteration.step.clone();
            rejected.push(Op::Continue);
            iteration.body.push(branch(vec![], rejected));
        }
        let temporaries = self.expression_temps.len();
        let mut ty = expected;
        let mut holder = None;
        let target = self.comprehension_entry(
            key,
            value.as_ref(),
            kind,
            &mut ty,
            &mut holder,
            &mut iteration.body,
        )?;
        let item = match &target {
            Ty::Dict(k, v) => {
                let item = crate::sum::tuple(vec![(**k).clone(), (**v).clone()]);
                let Ty::Enum(tuple) = &item else {
                    unreachable!()
                };
                iteration
                    .body
                    .push(Op::Enum(crate::sum::EnumOp::New(tuple.clone(), 0)));
                item
            }
            _ => target.element().unwrap(),
        };
        self.names = saved;
        if target.layout_depth() >= 64 {
            return Err(at.error("type nesting exceeds the implementation limit of 64"));
        }
        let slot = self.slot(item.clone(), at)?;
        iteration.body.push(Op::StoreLocal(slot));
        self.finish_temporaries(temporaries, &mut iteration.body);
        if item.managed() {
            iteration.step.push(Op::DropLocal(slot));
        }
        iteration.target = slot;
        self.locals[owner as usize - self.parameters] = target.clone();
        if let Some(held) = holder {
            ops.push(Op::Loan(self.loans[held].clone()));
        }
        let view_list = target.is_view_list();
        let output = self.collect_iteration(iteration, target.clone(), None, owner, at, ops)?;
        self.cleanup(start, ops);
        if let Some(held) = holder {
            let result_loan = self.new_loan(self.loans[held].root, false, Some(held), ops);
            self.loans[result_loan].precise = false;
            if let Some(Op::Loan(fact)) = ops.last_mut() {
                *fact = self.loans[result_loan].clone();
            }
        } else if view_list {
            let held = self.empty_holder_loan(&target, at, ops)?;
            self.loans[held].precise = false;
            if let Some(Op::Loan(fact)) = ops.last_mut() {
                *fact = self.loans[held].clone();
            }
        }
        Ok(Some(output))
    }

    pub(super) fn dictionary_projection_type(
        &self,
        expression: &Expr,
    ) -> Option<(crate::op::TyArc, bool)> {
        let expression = match &ungroup(expression).kind {
            Expression::Unary(op, base) if op == "&" => base,
            _ => expression,
        };
        let mut ty = self.place_type(expression)?;
        while let Ty::Ref(inner, _) = ty {
            ty = (*inner).clone();
        }
        if let Ty::DictView(owner, values) = ty {
            Some((owner, values))
        } else {
            None
        }
    }

    pub(super) fn dictionary_iteration(
        &mut self,
        names: &[String],
        base: &Expr,
        mutable: bool,
        values_only: bool,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let value_names;
        let names = if values_only {
            if names.len() != 1 {
                return Err(base.at.error("dictionary values loops require one binding"));
            }
            value_names = vec!["_".to_owned(), names[0].clone()];
            &value_names
        } else {
            names
        };
        if names.len() != 2 || names[0] != "_" && names[0] == names[1] {
            return Err(base
                .at
                .error("dictionary items loops require two distinct bindings"));
        }
        let temporary_start = self.expression_temps.len();
        let (reference, loan) = if let Some((owner, _)) = self.dictionary_projection_type(base) {
            if mutable {
                return Err(base.at.error("dictionary views are shared borrows"));
            }
            let (view, loans) = self.observe(base, ops)?;
            let Ty::DictView(..) = view else {
                unreachable!()
            };
            let reference = Ty::Ref(owner, false);
            ops.push(Op::Reborrow(reference.clone()));
            (reference, loans[0])
        } else if mutable {
            self.borrow(base, true, ops)?
        } else {
            self.shared_argument(base, None, ops)?
        };
        let reference = self.unbox_reference(reference, ops);
        let Ty::Ref(owner, _) = reference else {
            return Err(base.at.error("items requires a dictionary"));
        };
        let ty = (*owner).clone();
        let Ty::Dict(key, value) = &ty else {
            return Err(base.at.error("items requires a dictionary"));
        };
        let value_ty = Ty::Ref(value.clone(), mutable);
        let key_ty = Ty::Ref(key.clone(), false);
        self.expression_temps.truncate(temporary_start);
        self.loans[loan].precise = false;
        for op in ops.iter_mut() {
            if let Op::Loan(fact) = op
                && fact.id == loan
            {
                fact.precise = false;
            }
        }
        ops.push(Op::ReadRef(ty.clone()));
        let source = self.slot(ty.clone(), &base.at)?;
        let index = self.slot(Ty::I64, &base.at)?;
        let key_slot = self.slot(key_ty.clone(), &base.at)?;
        let value_slot = self.slot(value_ty.clone(), &base.at)?;
        ops.extend([
            Op::StoreLocal(source),
            Op::LoadLocal(source),
            Op::Collection(CollectionOp::HashIterFirst(ty.clone())),
            Op::StoreLocal(index),
        ]);
        let mut body = vec![
            Op::BorrowLocal(source, false),
            Op::LoadLocal(index),
            Op::Collection(CollectionOp::HashIterKeyRef(ty.clone())),
            Op::StoreLocal(key_slot),
        ];
        body.push(Op::BorrowLocal(source, mutable));
        body.extend([
            Op::LoadLocal(key_slot),
            Op::ReadRef((**key).clone()),
            Op::Collection(CollectionOp::ElementRef(ty.clone(), mutable)),
            Op::StoreLocal(value_slot),
            Op::UseLoan(loan),
        ]);
        self.reference_locals.insert(key_slot, loan);
        self.reference_locals.insert(value_slot, loan);
        if !mutable {
            self.shared_dictionary_values.insert(value_slot);
        }
        for (name, slot, ty) in [
            (&names[0], key_slot, key_ty),
            (&names[1], value_slot, value_ty.clone()),
        ] {
            if name != "_" {
                self.bind(
                    name.clone(),
                    Local {
                        slot,
                        ty,
                        mutable: false,
                    },
                );
            }
        }
        let mut step = vec![
            Op::LoadLocal(source),
            Op::LoadLocal(index),
            Op::Collection(CollectionOp::HashIterNext(ty)),
            Op::StoreLocal(index),
        ];
        step.push(Op::DropLocal(key_slot));
        step.push(Op::DropLocal(value_slot));
        Ok(Iteration {
            counter: None,
            exact_len: None,
            cleanup: vec![],
            condition: vec![
                Op::LoadLocal(index),
                Op::PushInt(Value::I64(0)),
                Op::Ne,
                Op::UseLoan(loan),
            ],
            absent: vec![],
            body,
            step,
            target: value_slot,
        })
    }

    /// A consumed table's bucket index becomes invalid as keys move out.
    /// Walk its insertion-order links and transfer both fields by row index.
    /// The hidden source owns all unvisited entries even on early exit.
    fn owned_dictionary_items(
        &mut self,
        names: &[String],
        base: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let ty = self.value(base, ops)?;
        let Ty::Dict(k, v) = &ty else {
            return Err(base.at.error("expected a dictionary"));
        };
        let [key, value] = names else {
            return Err(base.at.error("expected two bindings"));
        };
        let source = self.slot(ty.clone(), &base.at)?;
        let index = self.slot(Ty::I64, &base.at)?;
        ops.extend([
            Op::StoreLocal(source),
            Op::LoadLocal(source),
            Op::Collection(CollectionOp::HashIterFirst(ty.clone())),
            Op::StoreLocal(index),
        ]);
        let mut body = vec![];
        let mut step = vec![
            Op::LoadLocal(source),
            Op::LoadLocal(index),
            Op::Collection(CollectionOp::HashIterNext(ty.clone())),
            Op::StoreLocal(index),
        ];
        let mut target = source;
        for (name, field, operation) in [
            (key, k, CollectionOp::HashIterGet(ty.clone())),
            (value, v, CollectionOp::DictIterValue(ty.clone())),
        ] {
            let field = (**field).clone();
            target = self.slot(field.clone(), &base.at)?;
            body.extend([
                Op::LoadLocal(source),
                Op::LoadLocal(index),
                Op::Collection(operation),
                Op::StoreLocal(target),
            ]);
            self.bind(
                name.clone(),
                Local {
                    slot: target,
                    ty: field,
                    mutable: false,
                },
            );
            step.push(Op::DropLocal(target));
        }
        Ok(Iteration {
            counter: None,
            exact_len: None,
            cleanup: vec![],
            condition: vec![Op::LoadLocal(index), Op::PushInt(Value::I64(0)), Op::Ne],
            absent: vec![],
            body,
            step,
            target,
        })
    }

    pub(super) fn iteration(
        &mut self,
        names: &[String],
        iterable: &Expr,
        hint: Option<Ty>,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        // StaticDict.update preflights capacity before moving either field.
        // Only std can request this consuming form of dictionary iteration.
        if let Expression::Method(base, method, args, _) = &ungroup(iterable).kind
            && method == "__owned_items"
            && args.is_empty()
            && iterable
                .at
                .source()
                .as_ref()
                .is_some_and(|source| self.generics.source_facts(source).1)
        {
            return self.owned_dictionary_items(names, base, ops);
        }
        if let Some(plan) = self.window_iteration(names, iterable, ops)? {
            return Ok(plan);
        }
        if let Some(source) = self.static_items(iterable, ops)? {
            return self.iteration(names, &source, hint, ops);
        }
        if self.is_clist_column(iterable) {
            return self.clist_iteration(names, iterable, ops);
        }
        if let Expression::Call(function, args) = &ungroup(iterable).kind
            && let Some(function @ ("enumerate" | "zip" | "reversed")) = builtin_call(function)
        {
            if function == "reversed" {
                let [source] = args.as_slice() else {
                    return Err(iterable.at.error("reversed requires one iterable"));
                };
                return self.iteration_source(names, source, hint, true, ops);
            }
            // Pull plans let a filtered arm skip items without advancing the
            // other zip arm or the enumerate counter.
            return self.pipeline_iteration(names, iterable, ops);
        }
        if dictionary_items(iterable).is_none() && self.is_pipeline(iterable) {
            return self.pipeline_iteration(names, iterable, ops);
        }
        self.iteration_source(names, iterable, hint, false, ops)
    }

    fn iteration_source(
        &mut self,
        names: &[String],
        iterable: &Expr,
        hint: Option<Ty>,
        reverse: bool,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        if let Some(projected) = self.keyed_iterable(iterable) {
            return self.iteration_source(names, &projected, hint, reverse, ops);
        }
        if let Expression::GenericCall(function, types, args) = &ungroup(iterable).kind
            && function == super::pipelines::parallel::ROWS
            && let [
                TypeRef {
                    concrete: Some(source),
                    ..
                },
            ] = types.as_slice()
        {
            return self.par_rows_iteration(names, (**source).clone(), args, &iterable.at, ops);
        }
        if names.len() == 1
            && let Some((first, stride, count)) = literal_progression(iterable)
        {
            // Eliding storage must not make an otherwise invalid `?` legal.
            if matches!(&ungroup(iterable).kind, Expression::Try(_)) {
                let target = self.propagation_target(iterable)?;
                let Ty::Enum(source) =
                    crate::sum::result(Ty::List(Ty::arc(Ty::I64)), crate::sum::alloc_error())
                else {
                    unreachable!()
                };
                self.check_propagation(
                    iterable,
                    &source,
                    target,
                    Some(super::FixedError::Collection),
                )?;
            }
            let target = self.slot(Ty::I64, &iterable.at)?;
            let step = self.slot(Ty::I64, &iterable.at)?;
            let remaining = self.slot(Ty::I64, &iterable.at)?;
            ops.extend([
                Op::PushInt(Value::I64(first)),
                Op::StoreLocal(target),
                Op::PushInt(Value::I64(stride)),
                Op::StoreLocal(step),
                Op::PushInt(Value::I64(count)),
                Op::StoreLocal(remaining),
            ]);
            let mut plan = self.counted_iteration(
                (target, step, remaining),
                Ty::I64,
                reverse,
                &iterable.at,
                ops,
            )?;
            // Eliding the display preserves its bound, but the progression
            // value is not a row index. Enumerate needs its own counter.
            if !reverse {
                plan.counter = Some(Enumeration::CountedList);
            }
            self.bind(
                names[0].clone(),
                Local {
                    slot: target,
                    ty: Ty::I64,
                    mutable: false,
                },
            );
            return Ok(plan);
        }
        if let Some((_, values)) = self.dictionary_projection_type(iterable) {
            if reverse {
                return Err(iterable
                    .at
                    .error("reversed requires a list, str, range, or Bytes"));
            }
            return self.dictionary_iteration(names, iterable, false, values, ops);
        }
        if let Some((base, mutable)) = dictionary_items(iterable)
            && !self
                .place_type(base)
                .or_else(|| self.expression_type_hint(base))
                .map(classes::unbox)
                .as_ref()
                .is_some_and(classes::inherent_receiver)
        {
            if reverse {
                return Err(iterable
                    .at
                    .error("reversed requires a list, str, range, or Bytes"));
            }
            let mut source = ungroup(iterable);
            if let Expression::Unary(_, inner) = &source.kind {
                source = ungroup(inner);
            }
            let values_only =
                matches!(&source.kind, Expression::Method(_, name, _, _) if name == "values");
            return self.dictionary_iteration(names, base, mutable, values_only, ops);
        }
        let name = if names.len() == 1 {
            names[0].clone()
        } else {
            format!(
                "__plenty_unpack_{}_{}",
                iterable.at.line, iterable.at.column
            )
        };
        let temporary_start = self.expression_temps.len();
        let iterable = ungroup(iterable);
        let mut borrowed = matches!(&iterable.kind, Expression::Unary(op, _) if op == "&" || op == "&mut")
            || matches!(&iterable.kind, Expression::Name(n) if self.names.get(n).is_some_and(|l| matches!(l.ty, Ty::Ref(..))));
        let mut mutable = matches!(&iterable.kind, Expression::Unary(op, _) if op == "&mut")
            || matches!(&iterable.kind, Expression::Name(n) if self.names.get(n).is_some_and(|l| matches!(l.ty, Ty::Ref(_, true))));
        let range_expr = match &iterable.kind {
            Expression::Try(inner) => ungroup(inner),
            Expression::Method(inner, name, args, _) if name == "unwrap" && args.is_empty() => {
                ungroup(inner)
            }
            _ => iterable,
        };
        let range_args = self.range_args(range_expr);
        let range_element =
            range_args.map(|args| hint.unwrap_or_else(|| self.range_element_type(args)));
        // A direct `range(...)` call needs no range value.
        let counted = range_args
            .zip(range_element.clone())
            .filter(|(_, element)| std::ptr::eq(range_expr, iterable) && element.is_int());
        let (ty, mut loans) = if let Some((buffer, exclusive)) = self.borrowed_storage(iterable) {
            // Issue #594: a borrowed `@storage` value loops over a view of all
            // of it, as `for b in &buffer[:]` does, so each `&u8` or `&mut u8`
            // points into the buffer rather than at an iteration-local copy.
            let whole = SliceBounds {
                start: None,
                stop: None,
                step: None,
            };
            let (view, loan) = self.slice_view(buffer, &whole, exclusive, ops)?;
            borrowed = true;
            mutable = exclusive;
            (view, vec![loan])
        } else if self.is_view(iterable) {
            let (view, loan) = self.view_source(iterable, ops)?;
            // A `&strview` yields one-scalar `str` values, as a `str` does.
            borrowed = view != text_view();
            mutable = matches!(view, Ty::View(_, true));
            (view, vec![loan])
        } else if let Some((_, element)) = &counted {
            (Ty::Range(Ty::arc(element.clone())), vec![])
        } else if let Some(element) = range_element {
            (
                self.expr_expected(iterable, Some(Ty::Range(Ty::arc(element))), ops)?
                    .ok_or_else(|| iterable.at.error("expected a range value"))?,
                vec![],
            )
        } else if mutable {
            let base = match &iterable.kind {
                Expression::Unary(_, base) => &**base,
                _ => iterable,
            };
            let (reference, loan) = self.borrow(base, true, ops)?;
            match reference {
                Ty::Ref(ty, _) => {
                    // Lists, arrays, and lent generators iterate through their reference.
                    if !matches!(
                        *ty,
                        Ty::List(_) | Ty::Array(..) | Ty::Generator(_) | Ty::Class(_)
                    ) {
                        ops.push(Op::ReadRef((*ty).clone()));
                    }
                    ((*ty).clone(), vec![loan])
                }
                view @ Ty::View(..) => (view, vec![loan]),
                _ => unreachable!("mutable iteration source is a reference or view"),
            }
        } else if borrowed {
            let base = match &iterable.kind {
                Expression::Unary(_, base) => &**base,
                _ => iterable,
            };
            let (reference, loan) = self.shared_argument(base, None, ops)?;
            match reference {
                Ty::Ref(ty, writable) => {
                    if matches!(*ty, Ty::List(_) | Ty::Array(..) | Ty::Class(_)) {
                        if writable {
                            ops.push(Op::Reborrow(Ty::Ref(ty.clone(), false)));
                        }
                    } else {
                        ops.push(Op::ReadRef((*ty).clone()));
                    }
                    ((*ty).clone(), vec![loan])
                }
                view @ Ty::View(..) => (view, vec![loan]),
                _ => unreachable!("shared iteration source is a reference or view"),
            }
        } else {
            let (ty, loan) = self.binding_value(iterable, None, ops)?;
            if let Ty::Ref(inner, writable) = ty {
                borrowed = true;
                mutable = writable;
                if !matches!(*inner, Ty::List(_) | Ty::Array(..) | Ty::Class(_))
                    && !(writable && matches!(*inner, Ty::Generator(_)))
                {
                    ops.push(Op::ReadRef((*inner).clone()));
                }
                (
                    (*inner).clone(),
                    vec![loan.expect("reference value has an origin")],
                )
            } else {
                (ty, loan.into_iter().collect())
            }
        };
        // Consume the wrapper, including a temporary, before projecting its
        // table. This leaves no partially moved owner that could be reused.
        let ty = if !borrowed && storage::keyed_storage(&ty) {
            storage::project_keyed_table(ty, ops)
        } else {
            ty
        };
        if let Some(plan) = self.user_iteration(
            names, iterable, &ty, borrowed, mutable, &loans, reverse, ops,
        )? {
            // The loop scope owns temporary source owners until its cleanup.
            self.expression_temps.truncate(temporary_start);
            return Ok(plan);
        }
        if let Ty::Enum(sum) = &ty
            && sum.is_result()
        {
            return Err(self.result_iteration_error(iterable, &ty, sum));
        }
        if borrowed && matches!(ty, Ty::Class(_)) {
            ops.push(Op::ReadRef(ty.clone()));
        }
        if let Ty::View(_, writable) = &ty {
            // Generic calls and unwrapped results may have no view type hint.
            // The lowered descriptor determines the same mode as view_source.
            borrowed = ty != text_view();
            mutable = *writable;
            if loans.is_empty() {
                loans.push(self.reference_origin(iterable, ops)?);
            }
        }
        // Checked before the ownership-mode errors, which would otherwise
        // suggest a list or a borrow (issue #574).
        if ty == Ty::File {
            return Err(iterable.at.error(
                "a file is not iterable; read lines with `line = file.readline()?` in a `while` loop until it returns `\"\"`, or collect them with `file.readlines()?`",
            ));
        }
        if matches!(ty, Ty::KeyView(_)) {
            borrowed = true;
            if loans.is_empty() {
                loans.push(self.reference_origin(iterable, ops)?);
            }
        }
        let bytes = byte_buffers::byte_buffer(&ty).is_some();
        if reverse
            && !matches!(
                ty,
                Ty::List(_) | Ty::Array(..) | Ty::Str | Ty::ByteStr | Ty::Range(_) | Ty::View(..)
            )
            && !bytes
        {
            return Err(iterable
                .at
                .error("reversed requires a list, str, bytes, range, or Bytes"));
        }
        // A named buffer was viewed above; a temporary one has no place for
        // the `&mut u8` rows to point into.
        if mutable && bytes {
            return Err(iterable.at.error(
                "mutable iteration over Bytes borrows a named buffer; bind the value to a name first",
            ));
        }
        let element = match &ty {
            _ if bytes => Some(Ty::U8),
            Ty::View(element, _) if **element == Ty::Text => Some(Ty::Str),
            Ty::View(element, _) => Some((**element).clone()),
            _ => ty.element(),
        };
        // A loop over `&mut g` advances the lender's frame in place, like
        // `next(&mut g)`, so items stay owned and `break` keeps the remaining
        // progress. A shared reference cannot advance.
        let lent_generator = borrowed && matches!(ty, Ty::Generator(_));
        if lent_generator && !mutable {
            return Err(iterable.at.error(
                "a shared generator reference cannot be advanced; lend it as `&mut` to loop over it",
            ));
        }
        if lent_generator && reverse {
            return Err(iterable
                .at
                .error("reversed requires a list, str, bytes, range, or Bytes"));
        }
        if lent_generator {
            borrowed = false;
            mutable = false;
        }
        let references = borrowed
            && matches!(
                ty,
                Ty::List(_)
                    | Ty::Array(..)
                    | Ty::Dict(..)
                    | Ty::Set(_)
                    | Ty::KeyView(_)
                    | Ty::View(..)
            )
            && ty != text_view();
        if mutable && ty.is_view_list() {
            return Err(iterable.at.error(
                "mutable iteration over a list of shared borrows is not supported; iterate with `for v in &xs:` to read each borrow",
            ));
        }
        if mutable && !matches!(ty, Ty::List(_) | Ty::Array(..) | Ty::View(..)) {
            return Err(iterable.at.error(
                "mutable iteration requires a list; use items for mutable dictionary values",
            ));
        }
        if borrowed && !references && element.as_ref().is_some_and(Ty::affine) {
            return Err(iterable.at.error("borrowed iteration of owned elements is not supported; iterate an owned collection or copy it"));
        }
        if matches!(ty, Ty::Array(..)) && !borrowed {
            return Err(iterable
                .at
                .error("array iteration borrows its source; use &array or &mut array"));
        }
        let mut plan = if references && matches!(ty, Ty::Array(..)) {
            self.borrowed_array_iteration(ty.clone(), mutable, reverse, &iterable.at, ops)?
        } else if let Some((args, element)) = counted {
            self.counted_range_iteration(args, element, reverse, &iterable.at, ops)?
        } else if let Ty::View(..) = ty {
            self.view_iteration(ty.clone(), reverse, &iterable.at, ops)?
        } else if references && matches!(ty, Ty::List(_)) {
            self.borrowed_list_iteration(ty.clone(), mutable, reverse, &iterable.at, ops)?
        } else if references {
            self.borrowed_collection_iteration(ty.clone(), &iterable.at, ops)?
        } else if lent_generator {
            self.lent_generator_iteration(ty.clone(), &iterable.at, ops)?
        } else {
            self.iteration_on_stack_direction(ty.clone(), reverse, &iterable.at, ops)?
        };
        if let (Ty::Generator(_), Some(element)) = (&ty, &element) {
            self.generator_loop_item(iterable, element, &loans, &mut plan, ops)?;
        }
        if references && ty.is_view_list() {
            let item_loan = self.view_list_origin(iterable, &loans, &iterable.at, ops)?;
            self.reference_locals.insert(plan.target, item_loan);
        } else if references {
            let loan = loans[0];
            // Each element of a list or view borrows below the source loan at
            // an unknown index, so distinct fields borrowed through one
            // element are disjoint (issue #593). Other sources' elements
            // cover the whole source.
            let element = (self.loans[loan].precise
                && matches!(ty, Ty::List(_) | Ty::Array(..) | Ty::View(..)))
            .then(|| {
                let (root, exclusive) = (self.loans[loan].root, self.loans[loan].mutable);
                let element = self.new_loan(root, exclusive, Some(loan), ops);
                self.refine_loan(element, crate::ownership::ANY_ELEMENT, ops);
                element
            });
            self.loans[loan].precise = false;
            for op in ops.iter_mut() {
                if let Op::Loan(fact) = op
                    && fact.id == loan
                {
                    fact.precise = false;
                }
            }
            self.reference_locals
                .insert(plan.target, element.unwrap_or(loan));
        } else if !borrowed && ty.is_view_list() {
            let item_loan = self.view_list_origin(iterable, &loans, &iterable.at, ops)?;
            self.reference_locals.insert(plan.target, item_loan);
        } else if borrowed {
            // Text scalars and range elements are computed values. Their shared
            // reference points to an iteration-local slot, not into the source.
            let value_slot = plan.target;
            let reference_slot = self.slot(
                Ty::Ref(Ty::arc(element.clone().unwrap()), false),
                &iterable.at,
            )?;
            let loan = self.new_loan(value_slot, false, None, &mut plan.body);
            plan.body.extend([
                Op::BorrowLocal(value_slot, false),
                Op::StoreLocal(reference_slot),
            ]);
            self.reference_locals.insert(reference_slot, loan);
            plan.target = reference_slot;
            // A range's counted loop advances its element slot in place.
            if !matches!(ty, Ty::Range(_)) {
                plan.step.push(Op::DropLocal(value_slot));
            }
        }
        if borrowed {
            // The caller's loop scope owns these locals. A borrowed temporary
            // must survive the source loan's uses through the backedge.
            self.expression_temps.truncate(temporary_start);
        } else {
            self.finish_temporaries(temporary_start, ops);
        }
        plan.condition
            .extend(loans.iter().copied().map(Op::UseLoan));
        plan.body.extend(loans.into_iter().map(Op::UseLoan));
        self.bind(
            name.clone(),
            Local {
                slot: plan.target,
                ty: if borrowed && !ty.is_view_list() {
                    Ty::Ref(Ty::arc(element.unwrap()), mutable)
                } else {
                    element.unwrap()
                },
                mutable: false,
            },
        );
        if names.len() > 1 {
            for name in names {
                self.names.remove(name);
            }
            self.unpack_tuple(
                names,
                false,
                &Expr {
                    at: iterable.at.clone(),
                    kind: Expression::Name(name),
                },
                &mut plan.body,
            )?;
        }
        Ok(plan)
    }

    /// `separator.join(iterable)` accepts every iterable whose `for` element is
    /// `str`. Collections and strings are observed and measured before the one
    /// output allocation; a generator is one-shot, so it is consumed like a
    /// loop source and its pieces are buffered (`text-building.md`).
    pub(super) fn join_text(
        &mut self,
        argument: &Expr,
        range: bool,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let (ty, loans) = self.join_input(argument, range, ops)?;
        let input = if ty == text_view() { Ty::Str } else { ty };
        let operation = CollectionOp::TextTryJoin(input);
        let operation = if range {
            crate::text::TextViewOp::apply(operation)
        } else {
            operation
        };
        let (_, result) = operation.signature();
        ops.push(Op::Collection(operation));
        Self::end_reads(loans, ops);
        Ok(result)
    }

    pub(super) fn join_input(
        &mut self,
        argument: &Expr,
        range: bool,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, Vec<usize>)> {
        let owned = match &ungroup(argument).kind {
            Expression::Name(name) => self.names.get(name).map(|local| &local.ty),
            _ => None,
        };
        let owned = matches!(owned, Some(Ty::Generator(_)));
        let place = self.place_type(argument).filter(|_| !owned);
        let (ty, loans) = if range && self.slice_view_type(argument, false) == Some(text_view()) {
            let (ty, loan) = self.view_argument(argument, false, true, ops)?;
            (ty, vec![loan])
        } else if owned {
            let ty = self.value(argument, ops)?;
            let slot = self.slot(ty.clone(), &argument.at)?;
            ops.extend([Op::StoreLocal(slot), Op::LoadLocal(slot)]);
            self.expression_temps.push(slot);
            (ty, vec![])
        } else {
            // An empty display such as `[]?` or `[].unwrap()` has no element
            // to infer from; `join` supplies `str`.
            let literal = match &ungroup(argument).kind {
                Expression::Try(inner) => &ungroup(inner).kind,
                Expression::Method(inner, method, unwrap_args, _)
                    if method == "unwrap" && unwrap_args.is_empty() =>
                {
                    &ungroup(inner).kind
                }
                kind => kind,
            };
            let hint = match literal {
                Expression::Collection { kind: "list", .. } => Some(Ty::List(Ty::arc(Ty::Str))),
                Expression::Collection { kind: "set", .. } => Some(Ty::Set(Ty::arc(Ty::Str))),
                _ => None,
            };
            self.observe_expected(argument, hint, ops)?
        };
        let borrowed_text = matches!(&ty, Ty::Generator(g) if matches!(&g.element, Ty::Ref(t, false) if **t == Ty::Str));
        let text_view_list = matches!(&ty, Ty::List(e) if **e == text_view());
        if matches!(ty, Ty::Array(..))
            || ty.element() != Some(Ty::Str)
                && !borrowed_text
                && !text_view_list
                && !(range
                    && (ty == text_view()
                        || matches!(&ty, Ty::View(element, _) if **element == Ty::Str)))
        {
            return Err(argument.at.error(format!(
                "join requires an iterable of str (a list, set, dictionary keys, str, or generator), got {ty}"
            )));
        }
        // Advancing through a reference would leave the caller's generator
        // exhausted; `for` and `join` consume generators alike.
        if matches!(ty, Ty::Generator(_)) && (place.is_some() || !loans.is_empty()) {
            return Err(argument
                .at
                .error("join consumes a generator; pass it by value, not by reference"));
        }
        Ok((ty, loans))
    }

    /// Iterates a borrowed list through a row cursor. The loop holds the
    /// list's loan from the first condition to the last body use, so no
    /// mutation can grow, shrink, or reallocate the rows meanwhile: the length,
    /// first-row address, and row size are read once, and each element
    /// reference is the address of its row, as `ElementRef` would return.
    /// The list reference is on the stack.
    fn borrowed_list_iteration(
        &mut self,
        ty: Ty,
        mutable: bool,
        reverse: bool,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let source = self.slot(Ty::Ref(Ty::arc(ty.clone()), mutable), at)?;
        let length = self.slot(Ty::I64, at)?;
        let rows = self.slot(Ty::I64, at)?;
        let row_bytes = self.slot(Ty::I64, at)?;
        let index = self.slot(Ty::I64, at)?;
        let element = ty.element().unwrap();
        let target = if ty.is_view_list() {
            self.slot(element.clone(), at)?
        } else {
            self.slot(Ty::Ref(Ty::arc(element.clone()), mutable), at)?
        };
        ops.push(Op::StoreLocal(source));
        let shared = Ty::Ref(Ty::arc(ty.clone()), false);
        for (operation, slot) in [
            (CollectionOp::ListLenRef(ty.clone()), length),
            (CollectionOp::ListRowsRef(ty.clone()), rows),
            (CollectionOp::ListRowBytesRef(ty.clone()), row_bytes),
        ] {
            ops.push(Op::LoadLocal(source));
            if mutable {
                ops.push(Op::Reborrow(shared.clone()));
            }
            ops.extend([Op::Collection(operation), Op::StoreLocal(slot)]);
        }
        let mut body = Vec::new();
        let mut step = Vec::new();
        let condition = if reverse {
            ops.extend([Op::LoadLocal(length), Op::StoreLocal(index)]);
            body.extend([
                Op::LoadLocal(index),
                Op::PushInt(Value::I64(1)),
                Op::Integer(IntegerOp::WrappingSub),
                Op::StoreLocal(index),
            ]);
            vec![Op::LoadLocal(index), Op::PushInt(Value::I64(0)), Op::Gt]
        } else {
            ops.extend([Op::PushInt(Value::I64(0)), Op::StoreLocal(index)]);
            // `index < length` bounds the index, so it cannot overflow.
            step.extend([
                Op::LoadLocal(index),
                Op::PushInt(Value::I64(1)),
                Op::Integer(IntegerOp::WrappingAdd),
                Op::StoreLocal(index),
            ]);
            vec![Op::LoadLocal(index), Op::LoadLocal(length), Op::Lt]
        };
        let view_list = ty.is_view_list();
        body.extend([
            Op::LoadLocal(rows),
            Op::LoadLocal(row_bytes),
            Op::LoadLocal(index),
            Op::Collection(CollectionOp::ListRowRef(ty, mutable)),
        ]);
        if view_list {
            body.push(Op::ReadRef(element));
        }
        body.push(Op::StoreLocal(target));
        Ok(Iteration {
            counter: (!reverse).then_some(Enumeration::Cursor(index)),
            exact_len: Some(vec![Op::LoadLocal(length)]),
            cleanup: vec![],
            condition,
            absent: vec![],
            body,
            step,
            target,
        })
    }

    /// A `.par` chunk's rows of the caller's list: `&T` items from a borrowed
    /// list; otherwise each item is copied, or taken when affine, leaving an
    /// empty row for the list's later drop. The caller keeps the list alive
    /// and unmodified until this chunk's job has finished
    /// (`pipelines::parallel`), so no loan here reaches the list itself.
    fn par_rows_iteration(
        &mut self,
        names: &[String],
        source: Ty,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let [name] = names else {
            unreachable!("par rows bind one item")
        };
        let (list, borrowed) = match source {
            Ty::Ref(list, _) => ((*list).clone(), true),
            list => (list, false),
        };
        let element = list.element().expect("par rows of a list");
        let mut slots = Vec::new();
        for arg in args {
            self.value(arg, ops)?;
            let slot = self.slot(Ty::I64, at)?;
            ops.push(Op::StoreLocal(slot));
            slots.push(slot);
        }
        let [rows, row_bytes, length] = slots[..] else {
            unreachable!("par rows take three integers")
        };
        let index = self.slot(Ty::I64, at)?;
        ops.extend([Op::PushInt(Value::I64(0)), Op::StoreLocal(index)]);
        let item = if borrowed {
            Ty::Ref(Ty::arc(element.clone()), false)
        } else {
            element.clone()
        };
        let target = self.slot(item.clone(), at)?;
        let mut body = vec![
            Op::LoadLocal(rows),
            Op::LoadLocal(row_bytes),
            Op::LoadLocal(index),
        ];
        if !borrowed && element.affine() {
            body.push(Op::Collection(CollectionOp::ListRowTake(list)));
        } else {
            body.push(Op::Collection(CollectionOp::ListRowRef(list, false)));
            if !borrowed {
                body.push(Op::ReadRef(element.clone()));
            }
        }
        body.push(Op::StoreLocal(target));
        let mut step = Vec::new();
        increment(index, &mut step);
        let mut condition = vec![Op::LoadLocal(index), Op::LoadLocal(length), Op::Lt];
        if borrowed {
            // Item references are rooted in this chunk's row cursor, which
            // stays unchanged for the loop.
            let loan = self.new_loan(rows, false, None, ops);
            self.loans[loan].precise = false;
            for op in ops.iter_mut() {
                if let Op::Loan(fact) = op
                    && fact.id == loan
                {
                    fact.precise = false;
                }
            }
            self.reference_locals.insert(target, loan);
            condition.push(Op::UseLoan(loan));
            body.push(Op::UseLoan(loan));
        } else if element.managed() {
            step.push(Op::DropLocal(target));
        }
        self.bind(
            name.clone(),
            Local {
                slot: target,
                ty: item,
                mutable: false,
            },
        );
        Ok(Iteration {
            counter: None,
            exact_len: Some(vec![Op::LoadLocal(length)]),
            cleanup: vec![],
            condition,
            absent: vec![],
            body,
            step,
            target,
        })
    }

    /// Iterates a borrowed dictionary's keys or a borrowed set's members by
    /// hash cursor. The collection is on the stack.
    fn borrowed_collection_iteration(
        &mut self,
        ty: Ty,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let source = self.slot(ty.clone(), at)?;
        let target = self.slot(Ty::Ref(Ty::arc(ty.element().unwrap()), false), at)?;
        let index = self.slot(Ty::I64, at)?;
        ops.extend([
            Op::StoreLocal(source),
            Op::LoadLocal(source),
            Op::Collection(CollectionOp::HashIterFirst(ty.clone())),
            Op::StoreLocal(index),
        ]);
        Ok(Iteration {
            counter: None,
            exact_len: None,
            cleanup: vec![],
            condition: vec![Op::LoadLocal(index), Op::PushInt(Value::I64(0)), Op::Ne],
            absent: vec![],
            body: vec![
                Op::BorrowLocal(source, false),
                Op::LoadLocal(index),
                Op::Collection(CollectionOp::HashIterKeyRef(ty.clone())),
                Op::StoreLocal(target),
            ],
            step: vec![
                Op::LoadLocal(source),
                Op::LoadLocal(index),
                Op::Collection(CollectionOp::HashIterNext(ty)),
                Op::StoreLocal(index),
            ],
            target,
        })
    }

    /// Report a missing unwrap only when the success value is an iteration source.
    /// The caller has already tried user-defined iteration.
    fn result_iteration_error(
        &self,
        iterable: &Expr,
        ty: &Ty,
        sum: &crate::nominal::Nominal<crate::sum::EnumType>,
    ) -> Box<dyn Error> {
        let source = ungroup(iterable);
        let source = match &source.kind {
            Expression::Unary(op, inner) if op == "&" || op == "&mut" => ungroup(inner),
            _ => source,
        };
        let success = &sum.get().variants[0].fields[0];
        let error = &sum.get().variants[1].fields[0];
        let (subject, end) = match &source.kind {
            Expression::Name(name) => (
                format!("`{name}`"),
                self.names
                    .get(name)
                    .and_then(|local| self.collection_ends.get(&local.slot))
                    .cloned(),
            ),
            _ => ("the source expression".to_owned(), display_end(source)),
        };
        let mut message = format!("cannot iterate over {subject} of type `{ty}`");
        if let Some(end) = end {
            let close = if matches!(success, Ty::List(_)) {
                "]"
            } else {
                "}"
            };
            message.push_str(". The collection literal can fail to allocate. ");
            if self.result_success(ty).is_some() {
                message.push_str(&format!(
                    "Add `?` after the closing `{close}` to propagate `{error}`, or use `match` to handle the result"
                ));
            } else {
                message.push_str("Use `match` to handle the result before iterating");
            }
            return Box::new(Diagnostic::new(Some(end), message));
        }
        if success.element().is_some()
            || matches!(success, Ty::View(..))
            || byte_buffers::byte_buffer(success).is_some()
        {
            message.push_str(&format!(". Use `match` to get the `{success}` from `Ok`"));
            if self.result_success(ty).is_some() {
                message.push_str(&format!(
                    ", or propagate `{error}` with `?` before iterating"
                ));
            }
        }
        source.at.error(message)
    }

    fn iteration_on_stack(&mut self, ty: Ty, at: &Token, ops: &mut Vec<Op>) -> Result<Iteration> {
        self.iteration_on_stack_direction(ty, false, at, ops)
    }

    /// The reference to a lent generator is on the stack. Each condition
    /// advances the frame through it; the loop never drops the frame, so the
    /// lender keeps whatever progress `break`, `return` or `?` leaves.
    fn lent_generator_iteration(
        &mut self,
        generator: Ty,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let element = generator
            .element()
            .expect("a generator has an element type");
        let reference = self.slot(Ty::Ref(Ty::arc(generator.clone()), true), at)?;
        let target = self.slot(element.clone(), at)?;
        ops.push(Op::StoreLocal(reference));
        let option = crate::sum::option(element.clone());
        let Ty::Enum(enum_type) = &option else {
            unreachable!()
        };
        let item = self.slot(option.clone(), at)?;
        Ok(Iteration {
            counter: None,
            exact_len: None,
            cleanup: vec![],
            absent: vec![
                Op::Enum(crate::sum::EnumOp::New(enum_type.clone(), 0)),
                Op::StoreLocal(item),
            ],
            condition: vec![
                Op::LoadLocal(reference),
                Op::ReadRef(generator.clone()),
                Op::Collection(CollectionOp::Next(generator)),
                Op::StoreLocal(item),
                Op::LoadLocal(item),
                Op::Enum(crate::sum::EnumOp::Tag(enum_type.clone())),
                Op::PushInt(Value::I64(1)),
                Op::Eq,
            ],
            body: vec![
                Op::MoveLocal(item),
                Op::Enum(if element.affine() {
                    crate::sum::EnumOp::Take(enum_type.clone(), 1, 0)
                } else {
                    crate::sum::EnumOp::Field(enum_type.clone(), 1, 0)
                }),
                Op::StoreLocal(target),
                Op::DropLocal(item),
            ],
            step: vec![Op::DropLocal(target)],
            target,
        })
    }

    /// Gives a loop's reference item from a generator its loan, below the
    /// loan that keeps the frame's sources borrowed (issue #912). Outlined:
    /// loops lower recursively.
    #[inline(never)]
    fn generator_loop_item(
        &mut self,
        iterable: &Expr,
        element: &Ty,
        loans: &[usize],
        plan: &mut Iteration,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let source = match &ungroup(iterable).kind {
            Expression::Unary(_, base) => ungroup(base),
            _ => ungroup(iterable),
        };
        let slot = match &source.kind {
            Expression::Name(name) => self.names.get(name).map(|local| local.slot),
            _ => None,
        };
        let frame = slot
            .and_then(|slot| self.reference_locals.get(&slot).copied())
            .or(loans.first().copied());
        // Outside a generator body one loan covers every item, as one element
        // loan covers a list's borrowed elements: it starts before the loop,
        // where pipeline adapters expect their items' origins, so a write to
        // a source while any item is live conflicts with it. In a generator
        // body each item takes its own loan, which ends when `yield` moves
        // the item out: a loan of a generator parameter's items borrows the
        // caller's data but is rooted in this frame, so it cannot stay live
        // across `yield`.
        let id = if self.yield_type.is_some() {
            let mut loan = Vec::new();
            let id = self.generator_item(element, frame, slot, &iterable.at, &mut loan)?;
            plan.body.splice(0..0, loan);
            id
        } else {
            self.generator_item(element, frame, slot, &iterable.at, ops)?
        };
        if let Some(id) = id {
            self.reference_locals.insert(plan.target, id);
        }
        Ok(())
    }

    fn iteration_on_stack_direction(
        &mut self,
        ty: Ty,
        reverse: bool,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        if matches!(ty, Ty::Array(..)) {
            return Err(at.error("array iteration requires a borrow; use &array or &mut array"));
        }
        if let Some(class) = byte_buffers::byte_buffer(&ty) {
            return self.byte_iteration(class, ty, reverse, at, ops);
        }
        if let Ty::Range(element) = &ty
            && element.is_int()
        {
            return self.range_value_iteration((**element).clone(), reverse, at, ops);
        }
        let element = ty
            .element()
            .ok_or_else(|| at.error(format!("for requires an iterable, got `{ty}`")))?;
        let source = self.slot(ty.clone(), at)?;
        let target = self.slot(element.clone(), at)?;
        ops.push(Op::StoreLocal(source));
        if ty.restricted_storage() && !ty.is_view_list() {
            let option = crate::sum::option(element.clone());
            let Ty::Enum(enum_type) = &option else {
                unreachable!()
            };
            let item = self.slot(option.clone(), at)?;
            return Ok(Iteration {
                counter: None,
                exact_len: None,
                cleanup: vec![],
                absent: vec![
                    Op::Enum(crate::sum::EnumOp::New(enum_type.clone(), 0)),
                    Op::StoreLocal(item),
                ],
                condition: vec![
                    Op::Next(source),
                    Op::StoreLocal(item),
                    Op::LoadLocal(item),
                    Op::Enum(crate::sum::EnumOp::Tag(enum_type.clone())),
                    Op::PushInt(Value::I64(1)),
                    Op::Eq,
                ],
                body: vec![
                    Op::MoveLocal(item),
                    Op::Enum(if element.affine() {
                        crate::sum::EnumOp::Take(enum_type.clone(), 1, 0)
                    } else {
                        crate::sum::EnumOp::Field(enum_type.clone(), 1, 0)
                    }),
                    Op::StoreLocal(target),
                    Op::DropLocal(item),
                ],
                step: vec![Op::DropLocal(target)],
                target,
            });
        }
        if matches!(ty, Ty::List(_)) && !reverse {
            return self.owned_list_iteration(ty, source, target, at, ops);
        }
        let index = self.slot(Ty::I64, at)?;
        let hashed = matches!(ty, Ty::Set(_) | Ty::Dict(..));
        let text = ty == Ty::Str;
        let list = matches!(ty, Ty::List(_));
        if hashed {
            ops.extend([
                Op::LoadLocal(source),
                Op::Collection(CollectionOp::HashIterFirst(ty.clone())),
                Op::StoreLocal(index),
            ]);
        } else if reverse {
            ops.extend([
                if list || text {
                    Op::BorrowLocal(source, false)
                } else {
                    Op::LoadLocal(source)
                },
                Op::Collection(if text {
                    CollectionOp::QueryRef(Query::TextByteLen)
                } else if list {
                    CollectionOp::ListLenRef(ty.clone())
                } else {
                    CollectionOp::Len(ty.clone())
                }),
                Op::StoreLocal(index),
            ]);
        } else {
            ops.extend([Op::PushInt(Value::I64(0)), Op::StoreLocal(index)]);
        }
        // `bytes` is immutable, so its length is read once: the loop then
        // compares its index with a local, as a range loop does, and a
        // literal's length is a constant.
        let byte_stop = if ty == Ty::ByteStr && !reverse {
            let stop = self.slot(Ty::I64, at)?;
            ops.extend([
                Op::LoadLocal(source),
                Op::Collection(CollectionOp::Len(ty.clone())),
                Op::StoreLocal(stop),
            ]);
            Some(stop)
        } else {
            None
        };
        let scalar_list = list && (element.is_numeric() || element == Ty::Bool);
        let exact_len = list.then(|| {
            vec![
                Op::BorrowLocal(source, false),
                Op::Collection(CollectionOp::ListLenRef(ty.clone())),
            ]
        });
        let condition = if hashed {
            vec![Op::LoadLocal(index), Op::PushInt(Value::I64(0)), Op::Ne]
        } else if reverse {
            vec![Op::LoadLocal(index), Op::PushInt(Value::I64(0)), Op::Gt]
        } else if let Some(stop) = byte_stop {
            vec![Op::LoadLocal(index), Op::LoadLocal(stop), Op::Lt]
        } else {
            vec![
                Op::LoadLocal(index),
                if list || text {
                    Op::BorrowLocal(source, false)
                } else {
                    Op::LoadLocal(source)
                },
                Op::Collection(if text {
                    CollectionOp::QueryRef(Query::TextByteLen)
                } else if list {
                    CollectionOp::ListLenRef(ty.clone())
                } else {
                    CollectionOp::Len(ty.clone())
                }),
                Op::Lt,
            ]
        };
        let mut body = Vec::new();
        if reverse {
            if text {
                body.extend([
                    Op::BorrowLocal(source, false),
                    Op::LoadLocal(index),
                    Op::Collection(CollectionOp::QueryRef(Query::TextPrevByte)),
                    Op::StoreLocal(index),
                ]);
            } else {
                decrement(index, &mut body);
            }
        }
        body.extend([
            if scalar_list || text {
                Op::BorrowLocal(source, false)
            } else {
                Op::LoadLocal(source)
            },
            Op::LoadLocal(index),
            Op::Collection(if text {
                CollectionOp::QueryRef(Query::TextAtByte)
            } else if scalar_list {
                CollectionOp::ListScalarGetRef(ty.clone())
            } else if hashed {
                CollectionOp::HashIterGet(ty.clone())
            } else {
                if element.affine() && !ty.is_view_list() {
                    CollectionOp::IterTake(ty.clone())
                } else {
                    CollectionOp::IterGet(ty.clone())
                }
            }),
            Op::StoreLocal(target),
        ]);
        let mut step = Vec::new();
        if hashed {
            step.extend([
                Op::LoadLocal(source),
                Op::LoadLocal(index),
                Op::Collection(CollectionOp::HashIterNext(ty)),
                Op::StoreLocal(index),
            ]);
        } else if !reverse && text {
            step.extend([
                Op::BorrowLocal(source, false),
                Op::LoadLocal(index),
                Op::Collection(CollectionOp::QueryRef(Query::TextNextByte)),
                Op::StoreLocal(index),
            ]);
        } else if !reverse {
            increment(index, &mut step);
        }
        if element.managed() {
            step.push(Op::DropLocal(target));
        }
        Ok(Iteration {
            counter: (list && !reverse).then_some(Enumeration::Cursor(index)),
            exact_len,
            cleanup: vec![],
            condition,
            absent: vec![],
            body,
            step,
            target,
        })
    }

    /// Iterates an owned list forward through a row cursor. The list sits in
    /// the loop's hidden `source` slot, which no other code can name, so
    /// nothing can resize or reallocate it during the loop: the length,
    /// first-row address and row size are read once, as for a borrowed list,
    /// and `index < length` makes each row access and the step exact.
    fn owned_list_iteration(
        &mut self,
        ty: Ty,
        source: u8,
        target: u8,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let element = ty.element().unwrap();
        let [length, rows, row_bytes, index] = [
            self.slot(Ty::I64, at)?,
            self.slot(Ty::I64, at)?,
            self.slot(Ty::I64, at)?,
            self.slot(Ty::I64, at)?,
        ];
        for (operation, slot) in [
            (CollectionOp::ListLenRef(ty.clone()), length),
            (CollectionOp::ListRowsRef(ty.clone()), rows),
            (CollectionOp::ListRowBytesRef(ty.clone()), row_bytes),
        ] {
            ops.extend([
                Op::BorrowLocal(source, false),
                Op::Collection(operation),
                Op::StoreLocal(slot),
            ]);
        }
        ops.extend([Op::PushInt(Value::I64(0)), Op::StoreLocal(index)]);
        let mut body = vec![
            Op::LoadLocal(rows),
            Op::LoadLocal(row_bytes),
            Op::LoadLocal(index),
        ];
        if element.affine() && !ty.is_view_list() {
            // The taken row is left empty, so the list's drop skips it.
            body.push(Op::Collection(CollectionOp::ListRowTake(ty)));
        } else {
            body.extend([
                Op::Collection(CollectionOp::ListRowRef(ty, false)),
                Op::ReadRef(element.clone()),
            ]);
        }
        body.push(Op::StoreLocal(target));
        let mut step = vec![
            Op::LoadLocal(index),
            Op::PushInt(Value::I64(1)),
            Op::Integer(IntegerOp::WrappingAdd),
            Op::StoreLocal(index),
        ];
        if element.managed() {
            step.push(Op::DropLocal(target));
        }
        Ok(Iteration {
            counter: Some(Enumeration::Cursor(index)),
            exact_len: Some(vec![Op::LoadLocal(length)]),
            cleanup: vec![],
            condition: vec![Op::LoadLocal(index), Op::LoadLocal(length), Op::Lt],
            absent: vec![],
            body,
            step,
            target,
        })
    }

    /// The iterator may use the target itself as a counter, and a borrowed
    /// target can share the iterator's loan. As with `mut local = item`,
    /// move/copy the value or reborrow it before allowing reassignment.
    pub(super) fn mutable_target(
        &mut self,
        name: &str,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let item = Expr {
            at: at.clone(),
            kind: Expression::Name(name.to_owned()),
        };
        let (ty, origin) = self.binding_value(&item, None, ops)?;
        let slot = self.slot(ty.clone(), at)?;
        let original = self.bind(
            name.to_owned(),
            Local {
                slot,
                ty,
                mutable: true,
            },
        );
        if original.is_some_and(|item| self.shared_dictionary_values.contains(&item.slot)) {
            self.shared_dictionary_values.insert(slot);
        }
        if let Some(loan) = origin {
            self.check_stored_reference(loan, at)?;
            self.bind_reference(slot, loan, true, ops);
        }
        ops.push(Op::StoreLocal(slot));
        Ok(())
    }

    pub(super) fn for_statement(
        &mut self,
        name: &[String],
        iterable: &Expr,
        statements: &[Stmt],
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let saved = self.names.clone();
        let start = self.locals.len();
        let iterable_start = ops.len();
        let Iteration {
            condition,
            mut body,
            step,
            cleanup,
            ..
        } = {
            self.range_stop = None;
            self.iteration(name, iterable, None, ops)?
        };
        let stop = self.range_stop.take();
        self.building(&iterable.at, iterable_start, ops, false);
        let before_loans = stop
            .as_ref()
            .map_or(self.loans.len(), |stop| stop.before_len);
        let mut indexed = IndexedLists::new(self.parameters + start, before_loans);
        indexed.stop = stop;
        self.indexed_lists.push(indexed);
        self.loop_steps.push(step.clone());
        self.loop_scopes.push(self.locals.len());
        let result = self.block(statements, &mut body, &Tail::Discard);
        let mut condition = condition;
        let mut step = step;
        let setup = self.finish_loop(&mut [&mut condition, &mut body, &mut step]);
        ops.extend(setup);
        self.loop_steps.pop();
        self.loop_scopes.pop();
        self.names = saved;
        if matches!(result?, BlockResult::Continues(_)) {
            body.extend(step);
        }
        ops.push(Op::Loop {
            condition: condition.into(),
            body: body.into(),
        });
        ops.extend(cleanup);
        self.cleanup(start, ops);
        Ok(())
    }

    /// Ends the innermost loop's list cache; see [`IndexedLists::finish`].
    pub(super) fn finish_loop(&mut self, parts: &mut [&mut Vec<Op>]) -> Vec<Op> {
        let finished = self.indexed_lists.pop().unwrap();
        let (setup, restored) = finished.finish(parts, self.indexed_lists.last_mut());
        // A byte access is not resizing, so the call reaches nothing.
        for callee in &restored {
            for context in &mut self.indexed_lists {
                context.call(callee, &[]);
            }
        }
        setup
    }

    /// The cached (length, rows) slots for indexing the list `base` inside
    /// the innermost loop, if it qualifies; see [`IndexedLists`].
    pub(super) fn indexed_list_view(&mut self, base: &Expr, ty: &Ty) -> Result<Option<[u8; 2]>> {
        if !matches!(ty, Ty::List(_)) {
            return Ok(None);
        }
        let Some(place) = self.cached_place(base, ty) else {
            return Ok(None);
        };
        let context = self.indexed_lists.last().unwrap();
        if let Some(view) = context.views.get(&place.key) {
            return Ok(Some(*view));
        }
        let stop = self.cached_stop(&place.key);
        // A stable place cannot change while its binding lives, so its
        // header is read once, before the outermost enclosing loop the
        // binding precedes: `while limits[k] < r` inside a `for` reads the
        // header once, not on every outer pass (issue #932). A length taken
        // from this loop's range stop belongs to this loop alone.
        let innermost = self.indexed_lists.len() - 1;
        let home = if place.stable && stop.is_none() {
            let enclosing = self.indexed_lists.iter().rev();
            innermost
                - enclosing
                    .skip(1)
                    .take_while(|context| usize::from(place.source) < context.before)
                    .count()
        } else {
            innermost
        };
        if let Some(view) = self.indexed_lists[home].views.get(&place.key).copied() {
            for context in &mut self.indexed_lists[home..] {
                context.views.insert(place.key.clone(), view);
            }
            return Ok(Some(view));
        }
        let view = [self.slot(Ty::I64, &base.at)?, self.slot(Ty::I64, &base.at)?];
        let mut setup = Vec::new();
        self.mark(&base.at, &mut setup);
        let mut reads = vec![
            (CollectionOp::ListLenRef(ty.clone()), view[0]),
            (CollectionOp::ListRowsRef(ty.clone()), view[1]),
        ];
        if let Some(stop) = stop {
            setup.extend([Op::LoadLocal(stop), Op::StoreLocal(view[0])]);
            reads.remove(0);
        }
        for (operation, slot) in reads {
            let (_, loan) = self.borrow(base, false, &mut setup)?;
            setup.extend([
                Op::Collection(operation),
                Op::StoreLocal(slot),
                Op::UseLoan(loan),
            ]);
        }
        for context in &mut self.indexed_lists[home..] {
            context.views.insert(place.key.clone(), view);
        }
        let part = Part::Rows(place.key.clone());
        let context = &mut self.indexed_lists[home];
        Self::cache_setup(context, &place, part, view, stop.is_none(), setup);
        Ok(Some(view))
    }

    /// The cached (row count, column address) slots for `base[i].field` on
    /// the clist `base` of type `ty` inside the innermost loop, if it
    /// qualifies; see [`IndexedLists`]. A shared reference's caches are kept
    /// by every loop, so they reach the outermost loop the binding precedes.
    /// Called before `base` is borrowed for the access, since caching
    /// borrows it.
    pub(super) fn indexed_clist_view(
        &mut self,
        base: &Expr,
        ty: &Ty,
        field: usize,
    ) -> Result<Option<[u8; 2]>> {
        let Some(place) = self.cached_place(base, ty) else {
            return Ok(None);
        };
        let context = self.indexed_lists.last().unwrap();
        let length = context.clist_lengths.get(&place.key).copied();
        let column_key = (place.source, place.key.1.clone(), field);
        if let (Some(length), Some(&column)) = (length, context.columns.get(&column_key)) {
            return Ok(Some([length, column]));
        }
        // The row count and each column are separate caches, so an
        // enclosing loop shares each between its inner loops.
        let mut caches = Vec::new();
        let length = match length {
            Some(length) => length,
            None => {
                let slot = self.slot(Ty::I64, &base.at)?;
                let stop = self.cached_stop(&place.key);
                let part = Part::Count(place.key.clone());
                caches.push((part, slot, ClistOp::Len(ty.clone()), stop));
                slot
            }
        };
        let column = self.slot(Ty::I64, &base.at)?;
        let part = Part::Column(place.key.clone(), field);
        caches.push((part, column, ClistOp::Column(ty.clone(), field), None));
        for (part, slot, operation, stop) in caches {
            let mut setup = Vec::new();
            self.mark(&base.at, &mut setup);
            match stop {
                Some(stop) => setup.extend([Op::LoadLocal(stop), Op::StoreLocal(slot)]),
                None => {
                    let (_, loan) = self.borrow(base, false, &mut setup)?;
                    setup.extend([
                        Op::Collection(CollectionOp::Clist(operation)),
                        Op::StoreLocal(slot),
                        Op::UseLoan(loan),
                    ]);
                }
            }
            let context = self.indexed_lists.last_mut().unwrap();
            let entry = Provisional {
                source: place.source,
                part,
                length,
                slots: vec![slot],
                setup,
                owner: place.owner,
                stable: place.stable,
                takeable: stop.is_none(),
            };
            context.provisional.push(entry);
        }
        let context = self.indexed_lists.last_mut().unwrap();
        context.clist_lengths.insert(place.key.clone(), length);
        context.columns.insert(column_key, column);
        Ok(Some([length, column]))
    }

    /// The cached (length, first-byte address) slots for `base.get(i)` and
    /// `base.set(i, value)` on a `Bytes` place `base` of type `ty` inside the
    /// innermost loop, if it qualifies; see [`IndexedLists`]. Called before
    /// `base` is borrowed for the call, since caching borrows it.
    pub(super) fn indexed_bytes_view(
        &mut self,
        base: &Expr,
        ty: &Ty,
        mutable: bool,
    ) -> Result<Option<[u8; 2]>> {
        let Some(class) = byte_buffers::byte_buffer(ty) else {
            return Ok(None);
        };
        let Some(place) = self.cached_place(base, ty) else {
            return Ok(None);
        };
        let context = self.indexed_lists.last().unwrap();
        let existing = context.views.get(&place.key).copied();
        let pending = existing.filter(|_| mutable).and_then(|[length, _]| {
            context
                .provisional
                .iter()
                .position(|entry| entry.length == length)
        });
        if let Some(view) = existing
            && (!mutable
                || pending.is_some_and(|i| {
                    matches!(context.provisional[i].part, Part::ByteRows(_, true))
                }))
        {
            return Ok(Some(view));
        }
        if mutable && (place.stable || self.prior_byte_loan(&place, context.before_loans)) {
            // A write can be valid on its branch while an earlier loan is
            // live on another. Keep the setter's loan at its actual call.
            return Ok(None);
        }
        let view = match existing {
            Some(view) => view,
            None => [self.slot(Ty::I64, &base.at)?, self.slot(Ty::I64, &base.at)?],
        };
        let mut setup = Vec::new();
        self.mark(&base.at, &mut setup);
        let rows = if mutable {
            Query::BytesRowsMut
        } else {
            Query::BytesRows
        };
        let mut reads = vec![(Query::BytesLen, view[0]), (rows, view[1])];
        if let Some(stop) = self.cached_stop(&place.key) {
            setup.extend([Op::LoadLocal(stop), Op::StoreLocal(view[0])]);
            reads.remove(0);
        }
        for (query, slot) in reads {
            let loan =
                self.byte_storage_place(&class, base, query == Query::BytesRowsMut, &mut setup)?;
            setup.extend([
                Op::Collection(CollectionOp::QueryRef(query)),
                Op::StoreLocal(slot),
                Op::UseLoan(loan),
            ]);
        }
        let context = self.indexed_lists.last_mut().unwrap();
        let part = Part::ByteRows(place.key.clone(), mutable);
        if let Some(i) = pending {
            // If a get was seen first, keep its slots and upgrade their
            // setup so every access uses the same writable pointer.
            context.provisional[i].part = part;
            context.provisional[i].setup = setup;
        } else {
            context.views.insert(place.key.clone(), view);
            Self::cache_setup(context, &place, part, view, false, setup);
        }
        Ok(Some(view))
    }

    /// An earlier loan of the same root could still be live at loop entry.
    /// The reference the cache would reborrow and its ancestors are allowed.
    fn prior_byte_loan(&self, place: &CachedPlace, before: usize) -> bool {
        self.loans[..before].iter().any(|loan| {
            if loan.root != place.owner.unwrap_or(place.source) {
                return false;
            }
            let mut parent = self.reference_locals.get(&place.source).copied();
            while let Some(id) = parent {
                if id == loan.id {
                    return false;
                }
                parent = self.loans[id].parent;
            }
            true
        })
    }

    /// The innermost loop's cacheable place for the list, clist or `Bytes`
    /// `base` of type `ty`: a binding declared before the loop, or a field path on one,
    /// that no closure captures, outside generators.
    fn cached_place(&self, base: &Expr, ty: &Ty) -> Option<CachedPlace> {
        let (name, path) = self.list_path(base)?;
        let local = self.names.get(&name)?;
        let source = local.slot;
        let context = self.indexed_lists.last()?;
        let bytes = byte_buffers::byte_buffer(ty).is_some();
        let kind = |other: &Ty| {
            if bytes {
                other == ty
            } else {
                std::mem::discriminant(other) == std::mem::discriminant(ty)
            }
        };
        if !matches!(ty, Ty::List(_) | Ty::Clist(_)) && !bytes {
            return None;
        }
        let stable = match (&local.ty, path.is_empty()) {
            (Ty::Ref(inner, exclusive), true) if kind(inner) => !exclusive && !local.mutable,
            (Ty::Ref(inner, exclusive), false) if matches!(**inner, Ty::Class(_)) => {
                !exclusive && !local.mutable
            }
            (owned, true) if kind(owned) => false,
            (Ty::Class(_), false) => false,
            _ => return None,
        };
        if usize::from(source) >= context.before
            || self.captures.contains(&name)
            || self.yield_type.is_some()
        {
            return None;
        }
        let owner = self
            .reference_locals
            .get(&source)
            .map(|&loan| self.loans[loan].root);
        Some(CachedPlace {
            source,
            key: (source, path),
            stable,
            owner,
        })
    }

    /// The slot holding the stop of the innermost loop's `range(len(place))`,
    /// which is the place's length when the loop starts; see
    /// [`IndexedLists::stop`].
    fn cached_stop(&self, key: &(u8, Vec<usize>)) -> Option<u8> {
        let context = self.indexed_lists.last()?;
        context
            .stop
            .as_ref()
            .filter(|stop| &stop.place == key)
            .map(|stop| stop.slot)
    }

    /// Adds the `setup` of a cached list or `Bytes` place to the loop: at
    /// once when the place is stable, otherwise provisionally; see
    /// [`IndexedLists`].
    fn cache_setup(
        context: &mut IndexedLists,
        place: &CachedPlace,
        part: Part,
        view: [u8; 2],
        takeable: bool,
        setup: Vec<Op>,
    ) {
        if place.stable {
            context.setup.extend(setup);
        } else {
            context.provisional.push(Provisional {
                source: place.source,
                part,
                length: view[0],
                slots: view.to_vec(),
                setup,
                owner: place.owner,
                stable: false,
                takeable,
            });
        }
    }

    /// The binding and field indices of a list place `xs` or `a.b.items`,
    /// whose fields are reached directly, not through a Box or Shared owner.
    fn list_path(&self, base: &Expr) -> Option<(String, Vec<usize>)> {
        match &ungroup(base).kind {
            Expression::Name(name) => Some((name.clone(), Vec::new())),
            Expression::Member(owner, field, _) => {
                let Some(Ty::Class(class)) = self.place_type(owner) else {
                    return None;
                };
                let index = class.get().fields.iter().position(|(f, _)| f == field)?;
                let (name, mut path) = self.list_path(owner)?;
                path.push(index);
                Some((name, path))
            }
            _ => None,
        }
    }

    /// [`Self::indexed_list_view`] for an assignment target `xs[i]`; called
    /// before the target is borrowed, since caching borrows the list.
    pub(super) fn indexed_element_view(&mut self, target: &Expr) -> Result<Option<[u8; 2]>> {
        let Expression::Index(base, _) = &ungroup(target).kind else {
            return Ok(None);
        };
        match self.place_type(base) {
            Some(ty @ Ty::List(_)) => self.indexed_list_view(base, &ty),
            _ => Ok(None),
        }
    }

    pub(super) fn index(&mut self, e: &Expr, ops: &mut Vec<Op>) -> Result<Ty> {
        if let Expression::Index(base, _) = &e.kind
            && let Expression::Name(name) = &base.kind
            && !self.names.contains_key(name)
            && (self.generics.templates.contains_key(name) || self.aliases.data.contains(name))
        {
            return Err(e.at.error("generic value arguments must be literals, module constants, or value parameters; expressions in brackets are not supported"));
        }

        if let Expression::Index(base, _) = &ungroup(e).kind
            && matches!(self.place_type(base), Some(Ty::Clist(_)))
        {
            return Err(e.at.error(
                "clist rows are not contiguous objects; use items[i].field or items.copy_row(i)",
            ));
        }
        if let Some((held, loan)) = self.held_index(e, ops)? {
            let value = self.index(&held, ops)?;
            Self::end_reads(vec![loan], ops);
            return Ok(value);
        }
        if let Some(element) = self.storage_element(e) {
            return self.index(&element, ops);
        }
        let Expression::Index(base, index) = &e.kind else {
            unreachable!()
        };
        if matches!(self.place_type(base), Some(Ty::Shared(_))) {
            let element = Expr {
                at: e.at.clone(),
                kind: Expression::Index(Box::new(super::shared::content(base)), index.clone()),
            };
            if self.place_type(&element).is_some_and(|ty| ty.affine()) {
                return Err(e.at.error(
                    "cannot move an element out of a Shared owner; borrow it with `&handle[i]`, or copy it with copy(handle[i])",
                ));
            }
            return self.index(&element, ops);
        }
        if let Some(store) = self.place_type(base).map(Ty::referent_or_self)
            && let Ty::Slots(element, _) = &store
        {
            if element.affine() {
                return Err(e.at.error(
                    "cannot move an element out of a static collection; borrow it with `&xs[i]`, or copy it with `copy(xs[i])?`",
                ));
            }
            let (view, loan) = self.slots_view(base, &store, false, &mut None, ops)?;
            let (value, reads) = self.view_get(&view, index, &e.at, ops)?;
            Self::end_reads(reads, ops);
            Self::end_reads(vec![loan], ops);
            return Ok(value);
        }
        if matches!(
            self.place_type(base)
                .or_else(|| self.expression_type_hint(base))
                .map(Ty::referent_or_self),
            Some(Ty::Array(..))
        ) || matches!(self.place_type(base), Some(Ty::Enum(t)) if t.tuple())
        {
            let (reference, loan) = self.borrow(e, false, ops)?;
            let Ty::Ref(value, _) = reference else {
                unreachable!()
            };
            if value.affine() {
                return Err(index.at.error(if matches!(self.place_type(base).or_else(|| self.expression_type_hint(base)).map(Ty::referent_or_self),Some(Ty::Array(..))) {
                    "cannot move out of an array index; borrow the element or copy it explicitly"
                } else { "cannot move out of a tuple index; unpack the tuple instead" }));
            }
            ops.push(Op::ReadRef((*value).clone()));
            Self::end_reads(vec![loan], ops);
            return Ok((*value).clone());
        }
        if let Some(class) = self.byte_place(base) {
            let reads = self.byte_item(&class, base, index, &e.at, ops)?;
            Self::end_reads(reads, ops);
            return Ok(Ty::U8);
        }
        if let Some(ty @ Ty::List(_)) = self.place_type(base) {
            let value = ty.element().unwrap();
            if value.is_numeric() || value == Ty::Bool {
                let view = self.indexed_list_view(base, &ty)?;
                let (_, loan) = self.borrow(base, false, ops)?;
                let (got, mut reads) = self.observe_expected(index, Some(Ty::I64), ops)?;
                self.same(Some(got), Some(Ty::I64), &index.at)?;
                self.mark(&e.at, ops);
                self.scalar_row_read(ty, view, ops);
                reads.push(loan);
                Self::end_reads(reads, ops);
                return Ok(value);
            }
        }
        if self.place_type(base) == Some(Ty::Str) {
            // Index a text place in place (issue #364); the scalar result is
            // inline, so it owns nothing borrowed from the text.
            let (_, loan) = self.borrow(base, false, ops)?;
            let (got, mut reads) = self.observe_expected(index, Some(Ty::I64), ops)?;
            self.same(Some(got), Some(Ty::I64), &index.at)?;
            self.mark(&e.at, ops);
            ops.push(Op::Collection(CollectionOp::QueryRef(Query::TextAt)));
            reads.push(loan);
            Self::end_reads(reads, ops);
            return Ok(Ty::Str);
        }
        let (ty, loans) = self.observe(base, ops)?;
        if let Ty::Enum(t) = &ty
            && t.tuple()
        {
            let fields = &t.get().variants[0].fields;
            let i = slices::tuple_position(index, fields.len())?;
            let value = fields[i].clone();
            if value.affine() {
                return Err(index
                    .at
                    .error("cannot move out of a tuple index; unpack the tuple instead"));
            }
            ops.push(Op::Enum(crate::sum::EnumOp::Field(t.clone(), 0, i)));
            Self::end_reads(loans, ops);
            return Ok(value);
        }
        if let Some(class) = byte_buffers::byte_buffer(&ty) {
            let reads = self.byte_value_item(&class, index, &e.at, ops)?;
            Self::end_reads(reads, ops);
            Self::end_reads(loans, ops);
            return Ok(Ty::U8);
        }
        if let Ty::View(element, _) = &ty {
            if element.affine() {
                return Err(e.at.error(
                    "cannot move an element out of a slice view; borrow it with `&v[i]`, or copy it with `copy(v[i])?`",
                ));
            }
            let (value, reads) = self.view_get(&ty, index, &e.at, ops)?;
            Self::end_reads(reads, ops);
            Self::end_reads(loans, ops);
            return Ok(value);
        }
        let (key, value) = match &ty {
            Ty::List(v) => (Ty::I64, (**v).clone()),
            Ty::Dict(k, v) => ((**k).clone(), (**v).clone()),
            Ty::Str => (Ty::I64, Ty::Str),
            Ty::ByteStr => (Ty::I64, Ty::U8),
            Ty::Range(t) => (Ty::I64, (**t).clone()),
            _ => {
                return Err(base
                    .at
                    .error("indexing requires list, dict, str, bytes, range, or Bytes"));
            }
        };
        if value.affine() {
            return Err(self.value_demand_error(
                &base.at,
                e,
                "cannot move out of indexed storage; borrow it with &collection[index], take it with replace(collection[index], value) or collection.pop(index), or copy it with copy(collection[index])?",
                crate::ownership::Demand::Copy(value, "cannot move out of indexed storage"),
                false,
            ));
        }
        let (got, reads) = self.observe_expected(index, Some(key.clone()), ops)?;
        self.same(Some(got), Some(key), &index.at)?;
        Self::end_reads(reads, ops);
        self.mark(&e.at, ops);
        if ty == Ty::Str {
            ops.push(Op::Collection(CollectionOp::TextIndex));
            Self::end_reads(loans, ops);
            return Ok(CollectionOp::TextIndex.signature().1);
        }
        let view_list = ty.is_view_list();
        ops.push(Op::Collection(CollectionOp::Get(ty)));
        Self::end_reads(loans.clone(), ops);
        if view_list {
            self.view_list_origin(base, &loans, &e.at, ops)?;
        }
        Ok(value)
    }

    pub(super) fn mutation_place(&mut self, base: &Expr, ops: &mut Vec<Op>) -> Result<usize> {
        let (reference, loan) = self.borrow(base, true, ops)?;
        let reference = self.unbox_reference(reference, ops);
        let Ty::Ref(ty, _) = reference else {
            unreachable!()
        };
        ops.push(Op::ReadRef((*ty).clone()));
        Ok(loan)
    }

    pub(super) fn set_index(
        &mut self,
        target: &Expr,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        if self.dict_index_target(target) {
            return Err(target.at.error(references::DICT_INDEX_ASSIGNMENT));
        }
        if let Some(element) = self.storage_element(target) {
            return self.set_index(&element, value, ops);
        }
        if let Expression::Index(base, index) = &ungroup(target).kind
            && let Some(class) = self.byte_place(base)
        {
            return self.set_byte(&class, base, index, value, &target.at, ops);
        }
        if let Expression::Index(base, index) = &ungroup(target).kind
            && let Some(ty) = self.place_type(base).map(classes::unbox)
            && ty.is_view_list()
        {
            let element = ty.element().expect("view list element");
            let (actual, elem_loan) =
                self.lower_view_list_element(value, Some(element.clone()), ops)?;
            self.same(Some(actual), Some(element.clone()), &value.at)?;
            let temp = self.slot(element.clone(), &value.at)?;
            ops.push(Op::StoreLocal(temp));
            let (idx_ty, idx_reads) = self.observe_expected(index, Some(Ty::I64), ops)?;
            self.same(Some(idx_ty), Some(Ty::I64), &index.at)?;
            let idx_slot = self.slot(Ty::I64, &index.at)?;
            ops.push(Op::StoreLocal(idx_slot));
            Self::end_reads(idx_reads, ops);
            let (reference, list_loan) = self.borrow(base, true, ops)?;
            self.unbox_reference(reference, ops);
            self.record_view_list_element(list_loan, elem_loan, &value.at, ops)?;
            ops.push(Op::MoveLocal(idx_slot));
            self.mark(&target.at, ops);
            ops.push(Op::Collection(CollectionOp::ElementRef(ty, true)));
            ops.push(Op::MoveLocal(temp));
            ops.push(Op::Swap);
            ops.push(Op::WriteRef(element));
            ops.push(Op::UseLoan(list_loan));
            return Ok(());
        }
        self.set_field(target, value, ops)
    }

    /// The `Bytes` class when `base` names a byte buffer place.
    pub(super) fn byte_place(
        &self,
        base: &Expr,
    ) -> Option<crate::nominal::Nominal<crate::record::ClassType>> {
        byte_buffers::byte_buffer(&classes::unbox(self.place_type(base)?))
    }

    fn unwrap_result(
        &mut self,
        base: &Expr,
        args: &[Expr],
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let context = expected.map(|t| crate::sum::result(t, crate::sum::alloc_error()));
        let actual = self.builtin_receiver(base, ops, |this, ops| {
            this.expr_expected(base, context, ops)
        })?;
        if actual.as_ref().is_some_and(Ty::dictionary_view) {
            return Err(base.at.error("keys() returns a borrowed KeyView, not a Result; use keys_snapshot(), into_keys(), or to_set() for owned results"));
        }
        if let Some(actual) = &actual
            && let Some(result) = self.computed_inherent_method(base, "unwrap", args, actual, ops)
        {
            return result;
        }
        if !args.is_empty() {
            return Err(base.at.error("unwrap takes no arguments"));
        }
        let Some(Ty::Enum(t)) = actual else {
            return Err(base.at.error("unwrap requires a Result or Option"));
        };
        if !t.propagatable() {
            return Err(base.at.error("unwrap requires a Result or Option"));
        }
        let operation = crate::sum::EnumOp::Unwrap(t);
        let result = operation.signature().unwrap().1;
        let carried = if result.carries_loan() {
            Some(self.reference_origin(base, ops)?)
        } else {
            None
        };
        self.mark(&base.at, ops);
        ops.push(Op::Enum(operation));
        if let Some(parent) = carried {
            // The payload reference takes over the operand's loan.
            let root = self.loans[parent].root;
            self.new_loan(root, result.carries_mutable_loan(), Some(parent), ops);
        }
        if result == Ty::Unit {
            ops.push(Op::Drop);
            Ok(None)
        } else {
            Ok(Some(result))
        }
    }

    fn sum_default(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let payload_hint = if name == "unwrap_or" {
            expected
                .clone()
                .or_else(|| {
                    match self
                        .place_type(base)
                        .or_else(|| self.expression_type_hint(base))
                    {
                        Some(Ty::Enum(t)) if t.is_option() => {
                            Some(t.get().variants[1].fields[0].clone())
                        }
                        _ => None,
                    }
                })
                .or_else(|| {
                    args.first().and_then(|argument| {
                        self.place_type(argument)
                            .or_else(|| self.numeric_hint(argument))
                    })
                })
        } else {
            match &expected {
                Some(Ty::Enum(t)) if t.is_result() => Some(t.get().variants[0].fields[0].clone()),
                _ => None,
            }
        };
        let start = self.locals.len();
        let ty = self.builtin_receiver(base, ops, |this, ops| {
            this.expr_hinted(base, payload_hint.map(crate::sum::option), ops)
        })?;
        if let Some(actual) = &ty
            && let Some(result) = self.computed_inherent_method(base, name, args, actual, ops)
        {
            return result;
        }
        let [argument] = args else {
            return Err(base.at.error(format!("{name} requires one argument")));
        };
        let Some(Ty::Enum(option)) = ty else {
            return Err(base.at.error(format!(
                "{name} requires an Option{}",
                if name == "unwrap_or" {
                    " or Result"
                } else {
                    ""
                }
            )));
        };
        if !option.is_option() && !(name == "unwrap_or" && option.is_result()) {
            return Err(base.at.error(format!(
                "{name} requires {}",
                if name == "unwrap_or" {
                    "an Option or Result"
                } else {
                    "an Option"
                }
            )));
        }
        let payload = option.get().variants[usize::from(option.is_option())].fields[0].clone();
        let carried = if payload.carries_loan() {
            Some(self.reference_origin(base, ops)?)
        } else {
            None
        };
        let source = self.slot(Ty::Enum(option.clone()), &base.at)?;
        ops.push(Op::StoreLocal(source));
        let argument_hint = if name == "unwrap_or" {
            Some(payload.clone())
        } else {
            match &expected {
                Some(Ty::Enum(t)) if t.is_result() => Some(t.get().variants[1].fields[0].clone()),
                _ => None,
            }
        };
        let actual = self
            .owned_argument(argument, argument_hint.clone(), ops)?
            .unwrap_or_else(|| {
                ops.push(Op::PushUnit);
                Ty::Unit
            });
        if let Some(hint) = argument_hint {
            self.same(Some(actual.clone()), Some(hint), &argument.at)?;
        }
        // A default of the receiver's borrowed payload type is held like the
        // payload, with the loan given below.
        let borrowed_default = name == "unwrap_or" && payload.carries_loan();
        if let Some(barrier) = actual.storage_barrier().filter(|_| !borrowed_default) {
            return Err(argument
                .at
                .error(barrier.message("Option convenience arguments")));
        }
        // The default of a borrowed payload is another borrow, possibly of
        // another owner: the result keeps both borrowed.
        let defaulted = if borrowed_default && !references::loan_free(argument) {
            Some(self.reference_origin(argument, ops)?)
        } else {
            None
        };
        let fallback = self.slot(actual.clone(), &argument.at)?;
        ops.push(Op::StoreLocal(fallback));
        let result = if name == "unwrap_or" {
            payload.clone()
        } else {
            crate::sum::result(payload.clone(), actual)
        };
        self.select_sum_default(
            option,
            source,
            fallback,
            result.clone(),
            name == "ok_or",
            ops,
        );
        if let (Some(parent), Some(default)) = (carried, defaulted) {
            self.fallback_value(
                &argument.at,
                &[parent, default],
                payload.carries_mutable_loan(),
                ops,
            )?;
        } else if let Some(parent) = carried {
            // The result carries the receiver's loan.
            let root = self.loans[parent].root;
            self.new_loan(root, payload.carries_mutable_loan(), Some(parent), ops);
        }
        self.cleanup(start, ops);
        if result == Ty::Unit {
            ops.push(Op::Drop);
            Ok(None)
        } else {
            Ok(Some(result))
        }
    }

    /// Select from already evaluated operands. Lookup defaults and sum
    /// methods share the ownership transfer and unused-argument cleanup.
    fn select_sum_default(
        &self,
        option: crate::nominal::Nominal<crate::sum::EnumType>,
        source: u8,
        fallback: u8,
        result: Ty,
        convert: bool,
        ops: &mut Vec<Op>,
    ) {
        let success_tag = usize::from(option.is_option());
        let payload = &option.get().variants[success_tag].fields[0];
        let mut yes = vec![
            Op::MoveLocal(source),
            Op::Enum(if payload.affine() {
                crate::sum::EnumOp::Take(option.clone(), success_tag, 0)
            } else {
                crate::sum::EnumOp::Field(option.clone(), success_tag, 0)
            }),
        ];
        let mut no = vec![Op::MoveLocal(fallback)];
        if let Ty::Enum(t) = &result
            && convert
        {
            yes.push(Op::Enum(crate::sum::EnumOp::New(t.clone(), 0)));
            no.push(Op::Enum(crate::sum::EnumOp::New(t.clone(), 1)));
        }
        ops.extend([
            Op::LoadLocal(source),
            Op::Enum(crate::sum::EnumOp::Tag(option)),
            Op::PushInt(Value::I64(success_tag as i64)),
            Op::Eq,
            branch(yes, no),
            Op::DropLocal(source),
            Op::DropLocal(fallback),
        ]);
    }

    pub(super) fn method(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if let Some(referent) = self.field_referent(base) {
            return self.method(&referent, name, args, ops);
        }
        if let Some((base, args)) = self.forwarded_method(base, name, args) {
            return self.method(&base, name, &args, ops);
        }
        if let Some(view) = self.static_view_method(base, name, args)? {
            return self.expr(&view, ops);
        }
        if let Some(result) = self.method_before_receiver(base, name, args, ops)? {
            return Ok(result);
        }
        if let Some((receiver, root)) = self.hold_receiver_root(base, ops)? {
            let result = self.method(&receiver, name, args, ops);
            self.names.remove(&root);
            return result;
        }
        let (ty, loans) = if matches!(self.place_type(base), Some(Ty::Box(_))) {
            let (reference, loan) = self.borrow(base, false, ops)?;
            let Ty::Ref(content, _) = self.unbox_reference(reference, ops) else {
                unreachable!()
            };
            ops.push(Op::ReadRef((*content).clone()));
            ((*content).clone(), vec![loan])
        } else {
            self.observe_method_receiver(base, ops)?
        };
        if matches!(ty, Ty::Ref(..)) {
            return self.returned_receiver_method(base, name, None, args, ty, ops);
        }
        self.observed_method(base, name, args, ty, loans, ops)
    }

    /// The forms of `base.name(args)` decided before the receiver is lowered.
    /// `None` lowers the receiver. Outlined, with `observed_method`, so that a
    /// method chain recurses through a small `method` frame: this body used
    /// about 50 KiB of unoptimized stack per call (issue #849).
    #[inline(never)]
    fn method_before_receiver(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Option<Type>> {
        let array_type = match &ungroup(base).kind {
            Expression::Type(reference) => reference.resolve(self.aliases)?,
            Expression::Name(name) if !self.names.contains_key(name) => {
                self.aliases.get(name).cloned().flatten()
            }
            _ => None,
        };
        if let Some(ty @ Ty::Array(..)) = array_type {
            return self.array_factory(ty, name, args, &base.at, ops).map(Some);
        }
        if self.has_par(base) || (name == "par" && self.is_pipeline(base)) {
            return self.parallel_pipeline(base, name, args, ops).map(Some);
        }
        if self.is_pipeline(base)
            || (self.is_generator_source(base)
                && matches!(
                    name,
                    "collect"
                        | "try_collect"
                        | "fold"
                        | "try_fold"
                        | "for_each"
                        | "try_for_each"
                        | "count"
                        | "any"
                        | "all"
                        | "find"
                        | "reduce"
                        | "sum"
                        | "min"
                        | "max"
                ))
        {
            return self.pipeline_terminal(base, name, args, ops).map(Some);
        }
        if let Some(source) = self.adapter_on_source(base, name, args) {
            return Err(base.at.error(format!(
                "`{name}` is an iterator method, and {source} is not an iterator; start a pipeline with `iter`: `iter({}).{name}({})`",
                source_spelling(base),
                if args.is_empty() { "" } else { "..." }
            )));
        }
        if let Some(result) = self.byte_string_method(base, name, args, ops)? {
            return Ok(Some(result));
        }
        if self.is_text_view(base) {
            return self.text_view_method(base, name, args, ops).map(Some);
        }
        if self.is_view(base) {
            if name == "swap" {
                return self.view_swap(base, args, ops).map(Some);
            }
            return self.view_method(base, name, args, ops).map(Some);
        }
        if matches!(name, "count" | "find" | "rfind")
            && !self
                .place_type(base)
                .map(classes::unbox)
                .is_some_and(|ty| ty.is_view_list())
            && let Some(whole) = self.whole_list_view(base)
        {
            return self.view_method(&whole, name, args, ops).map(Some);
        }
        if matches!(self.place_type(base), Some(Ty::Clist(_))) {
            return self.clist_method(base, name, args, ops).map(Some);
        }
        if matches!(self.place_type(base), Some(Ty::Shared(_))) {
            return self.shared_method(base, name, args, ops).map(Some);
        }
        if matches!(self.place_type(base), Some(Ty::Task(_))) {
            return self.join_thread(base, name, args, ops).map(Some);
        }
        if let Some(Ty::BoxedProtocol(protocol)) = self.place_type(base) {
            return self
                .protocol_method(base, protocol, name, args, ops)
                .map(Some);
        }
        if matches!(self.place_type(base), Some(Ty::Channel(..))) {
            return self.channel_method(base, name, args, ops).map(Some);
        }
        if matches!(self.place_type(base), Some(Ty::CancellationToken)) {
            return self.control_method(base, name, args, ops).map(Some);
        }
        if matches!(self.place_type(base), Some(Ty::Atomic(_))) {
            return self.atomic_method(base, name, args, ops).map(Some);
        }
        if self
            .place_type(base)
            .as_ref()
            .and_then(crate::mutex::class)
            .is_some()
        {
            return self.mutex_method(base, name, args, ops).map(Some);
        }
        if matches!(
            self.place_type(base),
            Some(Ty::Executor | Ty::Submitter | Ty::Future(_))
        ) {
            return self.executor_method(base, name, args, ops).map(Some);
        }
        if matches!(
            self.field_type(base, name),
            Some(Ty::Callable(_) | Ty::BoxedCallable(..) | Ty::Closure(_))
        ) {
            let field = Expr {
                at: base.at.clone(),
                kind: Expression::Member(
                    Box::new(base.clone()),
                    name.into(),
                    MemberSite::Ordinary(Pos::default()),
                ),
            };
            return self.call_value(&field, args, ops).map(Some);
        }
        if name == "null"
            && let Some(ty @ Ty::ForeignPtr(..)) = self.qualified_type(base)?
        {
            if !args.is_empty() {
                return Err(base.at.error("null takes no arguments"));
            }
            ops.push(Op::ForeignNull(ty.clone()));
            return Ok(Some(Some(ty)));
        }
        if name == "unwrap"
            && !self
                .place_type(base)
                .map(classes::unbox)
                .as_ref()
                .is_some_and(classes::inherent_receiver)
        {
            return self.unwrap_result(base, args, None, ops).map(Some);
        }
        if sum_methods::method(name)
            && !self
                .place_type(base)
                .map(classes::unbox)
                .as_ref()
                .is_some_and(classes::inherent_receiver)
        {
            return self.sum_method(base, name, args, None, ops).map(Some);
        }
        if matches!(name, "unwrap_or" | "ok_or")
            && !self
                .place_type(base)
                .map(classes::unbox)
                .as_ref()
                .is_some_and(classes::inherent_receiver)
        {
            return self.sum_default(base, name, args, None, ops).map(Some);
        }
        if name == "map_error"
            && !self
                .place_type(base)
                .map(classes::unbox)
                .as_ref()
                .is_some_and(classes::inherent_receiver)
        {
            return self.result_map_error(base, args, &base.at, ops).map(Some);
        }
        if name == "drop_job"
            && self.place_type(base).map(classes::unbox).is_none_or(|ty| {
                crate::sum::job_free(&ty).is_some() || !classes::inherent_receiver(&ty)
            })
        {
            return self.drop_job_method(base, args, ops).map(Some);
        }
        if name == "new" {
            if let Expression::Name(function) = &ungroup(base).kind
                && !self.names.contains_key(function)
                && self.sigs.declared(function).is_some_and(|f| f.yields)
            {
                return self.call_named(function, args, &base.at, ops).map(Some);
            }
            if let Expression::Member(owner, variant, _) = &ungroup(base).kind
                && let Some(Ty::Enum(t)) = self.qualified_type(owner)?
            {
                if Ty::Enum(t.clone()).layout_depth() >= 64 {
                    return Err(base
                        .at
                        .error("type nesting exceeds the implementation limit of 64"));
                }
                let definition = t.get();
                let nullary = definition
                    .tag(variant)
                    .is_some_and(|tag| definition.variants[tag].fields.is_empty());
                let result = self.variant(
                    Ty::Enum(t.clone()),
                    variant,
                    if nullary && args.is_empty() {
                        None
                    } else {
                        Some(args)
                    },
                    &base.at,
                    ops,
                )?;
                return Ok(Some(result));
            }
        }
        if let Expression::Name(n) = &base.kind
            && !self.names.contains_key(n)
            && let Some(domain) = crate::op::IntegerDomain::named(n)
        {
            if name == "try_from" {
                return self
                    .domain_try_from(domain, None, args, &base.at, ops)
                    .map(Some);
            }
            if name == "from" && domain != crate::op::IntegerDomain::Positive {
                return self
                    .domain_from_positive(domain, None, args, &base.at, ops)
                    .map(Some);
            }
        }
        if let Some(ty) = self.qualified_type(base)? {
            if name == "try_from" && self.aliases.bounded(&ty).is_some() {
                return self.bounded_try_from(&ty, args, &base.at, ops).map(Some);
            }
            if name == "from" && self.aliases.bounded(&ty).is_some() {
                return self.bounded_from(&ty, args, &base.at, ops).map(Some);
            }
            if let Some(result) = self.quantity_static(&ty, name, args, &base.at, ops)? {
                return Ok(Some(result));
            }
            if let Some((domain, element)) = ty.value_domain() {
                if name == "try_from" {
                    return self
                        .domain_try_from(domain, Some(element), args, &base.at, ops)
                        .map(Some);
                }
                if name == "from"
                    && element.is_int()
                    && domain != crate::op::IntegerDomain::Positive
                {
                    return self
                        .domain_from_positive(domain, Some(element), args, &base.at, ops)
                        .map(Some);
                }
            }
            if matches!(ty, Ty::Clist(_)) {
                self.check_clist_access(&ty, &base.at)?;
                let operation = match (name, args) {
                    ("new", []) => crate::clist::ClistOp::New(ty),
                    ("with_capacity", [capacity]) => {
                        let actual = self.owned_argument(capacity, Some(Ty::I64), ops)?;
                        self.same(actual, Some(Ty::I64), &capacity.at)?;
                        crate::clist::ClistOp::WithCapacity(ty)
                    }
                    _ => {
                        return Err(base
                            .at
                            .error("clist type methods are new() and with_capacity(i64)"));
                    }
                };
                let output = operation.signature().1;
                self.emit_factory(CollectionOp::Clist(operation), &output, &base.at, ops)?;
                return Ok(Some(Some(output)));
            }
            if let Ty::Class(class) = &ty {
                let symbol = crate::record::method(&class.name, name);
                if name != "new" {
                    self.sync_data()?;
                }
                if name != "new"
                    && !name.starts_with("__")
                    && self
                        .sigs
                        .get(&symbol)
                        .is_some_and(|s| s.inputs.first().is_none_or(|(n, _)| n != "self"))
                {
                    modules::check_member(self.access, &class.name, name, &base.at)?;
                    {
                        let mut target = symbol.clone();
                        if let Some(selected) = self.scoped_method_args(&mut target, &base.at, args)
                        {
                            return self.call_named(&target, &selected, &base.at, ops).map(Some);
                        }
                    }
                    return self.call_named(&symbol, args, &base.at, ops).map(Some);
                }
                if name != "new" {
                    return Err(base
                        .at
                        .error("class construction uses Class(...) or Class.new(...)"));
                }
                if Ty::Class(class.clone()).layout_depth() >= 64 {
                    return Err(base
                        .at
                        .error("type nesting exceeds the implementation limit of 64"));
                }
                modules::check_member(self.access, &class.name, "__new__", &base.at)?;
                return self
                    .call_named(
                        &crate::record::method(&class.name, "new"),
                        args,
                        &base.at,
                        ops,
                    )
                    .map(Some);
            }
            if ty == Ty::Str && name == "repr" {
                if args.len() != 1 {
                    return Err(base.at.error("str.repr takes one value"));
                }
                if self.scoped_policy(&base.at).is_some() {
                    return self.scoped_string(&args[0], true, &base.at, ops).map(Some);
                }
                let (source, loans) = self.observe(&args[0], ops)?;
                if let Some(message) = repr_rejection(&source) {
                    let at = if source.dictionary_view() {
                        &args[0].at
                    } else {
                        &base.at
                    };
                    return Err(at.error(message));
                }
                let operation = CollectionOp::FormatValue(source.clone());
                let operation = self.formatted(operation, &[source], false, &base.at)?;
                let output = operation.signature().1;
                ops.push(Op::Collection(operation));
                Self::end_reads(loans, ops);
                return Ok(Some(Some(output)));
            }
            if ty == Ty::Str && name == "from" {
                if args.len() != 1 {
                    return Err(base.at.error("str.from takes one numeric or bool argument"));
                }
                let (mut source, loans) = self.observe(&args[0], ops)?;
                if let Ty::Ref(inner, _) = &source
                    && inner.domain_element().is_some()
                {
                    let inner = (**inner).clone();
                    ops.push(Op::ReadRef(inner.clone()));
                    source = inner;
                }
                if let (Some(element), Ty::Class(class)) = (source.domain_element(), &source) {
                    ops.push(Op::Class(crate::record::ClassOp::Field(class.clone(), 0)));
                    source = element;
                }
                if !source.is_numeric() && source != Ty::Bool {
                    return Err(args[0]
                        .at
                        .error("str.from requires a numeric or bool value"));
                }
                if self.scoped_policy(&base.at).is_some() {
                    let name = self.hide(source, &base.at, ops)?;
                    let value = Expr {
                        at: base.at.clone(),
                        kind: Expression::Name(name.clone()),
                    };
                    let output = self.scoped_string(&value, false, &base.at, ops)?;
                    self.names.remove(&name);
                    Self::end_reads(loans, ops);
                    return Ok(Some(output));
                }
                let operation = CollectionOp::FormatScalar(source);
                let (_, result) = operation.signature();
                ops.push(Op::Collection(operation));
                Self::end_reads(loans, ops);
                return Ok(Some(Some(result)));
            }
            if ty.is_numeric() && name == "parse" {
                if args.len() != 1 {
                    return Err(base.at.error("parse takes one string argument"));
                }
                if self.is_text_view(&args[0]) {
                    return self
                        .system_call(
                            crate::text::TextViewOp::apply(CollectionOp::ParseNumber(ty)),
                            args,
                            &base.at,
                            ops,
                        )
                        .map(Some);
                }
                let (actual, loans) = self.observed_argument(&args[0], Ty::Str, ops)?;
                self.same(Some(actual), Some(Ty::Str), &args[0].at)?;
                let operation = CollectionOp::ParseNumber(ty);
                let (_, result) = operation.signature();
                ops.push(Op::Collection(operation));
                Self::end_reads(loans, ops);
                return Ok(Some(Some(result)));
            }
            if ty.is_numeric() && name == "try_from" {
                if !ty.is_int() {
                    return Err(base
                        .at
                        .error("try_from is defined for integer types; use a cast for floats"));
                }
                if args.len() != 1 {
                    return Err(base.at.error("try_from takes one number argument"));
                }
                let source = self.value(&args[0], ops)?;
                if !source.is_numeric() {
                    return Err(casts::operand_error(
                        "try_from requires a number",
                        &source,
                        Ty::is_numeric,
                        &args[0],
                        &args[0].at,
                    ));
                }
                ops.push(Op::TryCast(ty.clone()));
                return Ok(Some(Some(crate::sum::result(
                    ty,
                    crate::sum::range_error(),
                ))));
            }
            if name == "wrapping_from" && !matches!(ty, Ty::Enum(_)) {
                return self
                    .wrapping_from(ty, args, &base.at, ops)
                    .map(|ty| Some(Some(ty)));
            }
            if matches!(ty, Ty::List(_) | Ty::Set(_) | Ty::Dict(_, _)) {
                return self
                    .fallible_constructor(ty, name, args, &base.at, ops)
                    .map(Some);
            }
            if let Ty::Enum(t) = &ty {
                super::ide::variant_call(&base.at, name, &t.name);
            }
            return self.variant(ty, name, Some(args), &base.at, ops).map(Some);
        }
        if let Some(ty) = self.place_type(base).map(classes::unbox)
            && classes::inherent_receiver(&ty)
        {
            return self
                .class_method(
                    base,
                    classes::method_owner(&ty).unwrap(),
                    name,
                    None,
                    args,
                    ops,
                )
                .map(Some);
        }
        if self.place_type(base) == Some(Ty::File) {
            return self.file_method(base, name, args, ops).map(Some);
        }
        if let Some(Ty::Slots(element, _)) = self.place_type(base).map(classes::unbox) {
            return self.slots_method(base, &element, name, args, ops).map(Some);
        }
        if matches!(name, "__init__" | "__del__" | "__new__") {
            return Err(base.at.error("lifecycle methods cannot be called directly"));
        }
        if matches!(
            name,
            "reserve" | "append" | "add" | "insert" | PUSH_WITHIN | INSERT_WITHIN
        ) {
            if self.place_type(base).is_none() {
                let observed = self.observe_method_receiver(base, ops)?;
                if matches!(observed.0, Ty::Ref(..)) {
                    return self
                        .returned_receiver_method(base, name, None, args, observed.0, ops)
                        .map(Some);
                }
                if classes::inherent_receiver(&observed.0) {
                    return self
                        .temporary_class_method(base, name, None, args, observed, ops)
                        .map(Some);
                }
                return Err(base
                    .at
                    .error("mutation requires a named binding or class field"));
            }
            if name == "insert"
                && matches!(self.place_type(base).map(classes::unbox), Some(Ty::List(_)))
            {
                return self.list_insert(base, args, ops).map(Some);
            }
            return self.fallible_mutation(base, name, args, ops).map(Some);
        }
        if matches!(name, "into_values" | "into_keys") {
            let ty = self.builtin_receiver(base, ops, |this, ops| this.value(base, ops))?;
            if let Some(result) = self.computed_inherent_method(base, name, args, &ty, ops) {
                return result.map(Some);
            }
            if !args.is_empty() {
                return Err(base.at.error(format!("{name} takes no arguments")));
            }
            if !matches!(ty, Ty::Dict(..)) {
                return Err(base
                    .at
                    .error(format!("{name} requires an owned dictionary")));
            }
            let operation = if name == "into_keys" {
                CollectionOp::TryKeys(ty)
            } else {
                CollectionOp::TryValues(ty)
            };
            let output = operation.signature().1;
            self.emit_factory(operation, &output, &base.at, ops)?;
            return Ok(Some(Some(output)));
        }
        let collection = self.place_type(base).map(classes::unbox);
        if name == "pop" && matches!(collection, Some(Ty::Dict(..) | Ty::List(_))) {
            return self.collection_removal(base, args, ops).map(Some);
        }
        if name == "pop" && matches!(collection, Some(Ty::Set(_))) {
            return self.set_pop(base, args, ops).map(Some);
        }
        if matches!(name, "get_ref" | "get_mut")
            && matches!(collection, Some(Ty::Dict(..) | Ty::List(_)))
        {
            return self
                .borrowed_lookup(base, name == "get_mut", args, ops)
                .map(Some);
        }
        if name == "get_or_insert_with" && matches!(collection, Some(Ty::Dict(..))) {
            return self.dict_get_or_insert_with(base, args, ops).map(Some);
        }
        if name == "get_or_insert" && matches!(collection, Some(Ty::Dict(..))) {
            return self.dict_get_or_insert(base, args, ops).map(Some);
        }
        if name == "get_or_insert_bytes" && matches!(collection, Some(Ty::Dict(..))) {
            return self.dict_get_or_insert_bytes(base, args, ops).map(Some);
        }
        if name == "reverse" && matches!(collection, Some(Ty::List(_))) {
            return self
                .collection_unit_mutation(base, name, args, ops)
                .map(Some);
        }
        if name == "sort" && matches!(collection, Some(Ty::List(_))) {
            return self.list_sort(base, args, ops).map(Some);
        }
        if matches!(
            name,
            "sort_by_key" | "sort_stable_by_key" | "sort_by_cached_key"
        ) && matches!(collection, Some(Ty::List(_)))
        {
            return self
                .key_sort_call(base, args, &base.at, name, None, ops)
                .map(Some);
        }
        if name == "swap" && matches!(collection, Some(Ty::List(_))) {
            return self.list_swap(base, args, ops).map(Some);
        }
        if name == "extend" && matches!(collection, Some(Ty::List(_))) {
            return self.fallible_mutation(base, name, args, ops).map(Some);
        }
        if name == "update" && matches!(collection, Some(Ty::Dict(..) | Ty::Set(_))) {
            return self.fallible_mutation(base, name, args, ops).map(Some);
        }
        if name == "clear" && matches!(collection, Some(Ty::List(_) | Ty::Set(_) | Ty::Dict(..))) {
            return self
                .collection_unit_mutation(base, name, args, ops)
                .map(Some);
        }
        if name == "discard" && matches!(collection, Some(Ty::Set(_))) {
            return self.collection_removal(base, args, ops).map(Some);
        }
        if matches!(name, "intersection_update" | "difference_update")
            && matches!(collection, Some(Ty::Set(_)))
        {
            return self.set_filter_mutation(base, name, args, ops).map(Some);
        }
        if name == "keys"
            || matches!(name, "values" | "items")
                && !self
                    .expression_type_hint(base)
                    .map(classes::unbox)
                    .as_ref()
                    .is_some_and(classes::inherent_receiver)
        {
            let (reference, loan) = if self.place_type(base).is_none()
                && !self.is_function_place(base)
            {
                let actual = self.builtin_receiver(base, ops, |this, ops| this.value(base, ops))?;
                // Dispatch before lending a dictionary temporary. An inherent
                // method must keep the original owner for destruction.
                if let Some(result) = self.computed_inherent_method(base, name, args, &actual, ops)
                {
                    return result.map(Some);
                }
                self.lend_argument_value(base, actual, ops)?
            } else {
                self.shared_argument(base, None, ops)?
            };
            let reference = self.unbox_reference(reference, ops);
            let Ty::Ref(owner, _) = reference else {
                return Err(base.at.error(format!("{name} requires a dictionary")));
            };
            if !args.is_empty() {
                return Err(base.at.error(format!("{name} takes no arguments")));
            }
            let Ty::Dict(key, _) = &*owner else {
                return Err(base.at.error(format!("{name} requires a dictionary")));
            };
            if matches!(name, "values" | "items")
                && matches!(&ungroup(base).kind, Expression::Unary(op, _) if op == "&mut")
            {
                return Err(base.at.error("mutable dictionary projections are immediate iteration sources; use a shared receiver for a reusable view"));
            }
            let key = key.clone();
            self.loans[loan].precise = false;
            for op in ops.iter_mut() {
                if let Op::Loan(fact) = op
                    && fact.id == loan
                {
                    fact.precise = false;
                }
            }
            let (operation, result) = if name == "keys" {
                (CollectionOp::KeyView((*owner).clone()), Ty::KeyView(key))
            } else {
                (
                    CollectionOp::DictView((*owner).clone(), name == "values"),
                    Ty::DictView(owner, name == "values"),
                )
            };
            ops.push(Op::Collection(operation));
            ops.push(Op::UseLoan(loan));
            return Ok(Some(Some(result)));
        }
        Ok(None)
    }

    /// `name(args)` on an already lowered receiver of type `ty`.
    #[inline(never)]
    fn observed_method(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ty: Ty,
        loans: Vec<usize>,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if ty == Ty::Str
            && let Some(result) = self.scoped_temporary_text(base, name, args, ops)
        {
            Self::end_reads(loans, ops);
            return result;
        }
        // A temporary (e.g. with_capacity(...).unwrap()) may have no type
        // hint. Project its table only after evaluating the receiver once.
        let ty = if storage::fixed_default_get(&ty, name, args.len()) {
            storage::project_keyed_table(ty, ops)
        } else {
            ty
        };
        if matches!(ty, Ty::DictView(..)) {
            return Err(base.at.error(format!(
                "dictionary views do not support `{name}`; use iter(view) for pipeline methods"
            )));
        }
        if matches!(ty, Ty::KeyView(_))
            && !matches!(
                name,
                "to_set"
                    | "issubset"
                    | "issuperset"
                    | "isdisjoint"
                    | "union"
                    | "intersection"
                    | "difference"
                    | "symmetric_difference"
            )
        {
            return Err(base.at.error(format!("KeyView does not support `{name}`; use keys_snapshot() for owned list methods, or to_set() for an owned set")));
        }
        if ty == Ty::U64 && matches!(name, "widening_mul" | "carrying_add") {
            let count = if name == "carrying_add" { 2 } else { 1 };
            if args.len() != count {
                return Err(base.at.error(format!("{name} takes {count} arguments")));
            }
            let argument = self.owned_argument(&args[0], Some(Ty::U64), ops)?;
            self.same(argument, Some(Ty::U64), &args[0].at)?;
            let last = if name == "carrying_add" {
                let carry = self.owned_argument(&args[1], Some(Ty::Bool), ops)?;
                self.same(carry, Some(Ty::Bool), &args[1].at)?;
                ops.push(Op::Integer(IntegerOp::CarryingAdd));
                Ty::Bool
            } else {
                ops.push(Op::Integer(IntegerOp::WideningMul));
                Ty::U64
            };
            let Ty::Enum(tuple) = crate::sum::tuple(vec![Ty::U64, last]) else {
                unreachable!()
            };
            ops.push(Op::Enum(crate::sum::EnumOp::New(tuple.clone(), 0)));
            Self::end_reads(loans, ops);
            return Ok(Some(Ty::Enum(tuple)));
        }
        if ty.is_int() && matches!(name, "wrapping_add" | "wrapping_sub" | "wrapping_mul") {
            if args.len() != 1 {
                return Err(base.at.error("wrapping arithmetic takes one argument"));
            }
            let argument = self.owned_argument(&args[0], Some(ty.clone()), ops)?;
            self.same(argument, Some(ty.clone()), &args[0].at)?;
            ops.push(Op::Integer(match name {
                "wrapping_add" => IntegerOp::WrappingAdd,
                "wrapping_sub" => IntegerOp::WrappingSub,
                _ => IntegerOp::WrappingMul,
            }));
            Self::end_reads(loans, ops);
            return Ok(Some(ty));
        }
        if ty.is_int() && matches!(name, "rotate_left" | "rotate_right") {
            let [count] = args else {
                return Err(base
                    .at
                    .error(format!("{name} takes one count of the receiver's type")));
            };
            let argument = self.owned_argument(count, Some(ty.clone()), ops)?;
            self.same(argument, Some(ty.clone()), &count.at)?;
            ops.push(Op::Integer(if name == "rotate_left" {
                IntegerOp::RotateLeft
            } else {
                IntegerOp::RotateRight
            }));
            Self::end_reads(loans, ops);
            return Ok(Some(ty));
        }
        if let Some(tag) = presence_tag(&ty, name) {
            let Ty::Enum(t) = ty else { unreachable!() };
            if !args.is_empty() {
                return Err(base.at.error(format!("{name} takes no arguments")));
            }
            let borrowed = Op::Enum(crate::sum::EnumOp::TagRef(t.clone(), false));
            if !Self::query_read_ref(Ty::Enum(t.clone()), borrowed, ops) {
                ops.push(Op::Enum(crate::sum::EnumOp::Tag(t)));
            }
            ops.extend([Op::PushInt(Value::I64(tag)), Op::Eq]);
            Self::end_reads(loans, ops);
            return Ok(Some(Ty::Bool));
        }
        if let (Ty::Enum(t), "is_ok" | "is_err" | "is_some" | "is_none") = (&ty, name) {
            if t.is_result() {
                return Err(base.at.error(format!(
                    "{name} requires an Option, got {ty}; a Result provides `is_ok` and `is_err`"
                )));
            }
            if t.is_option() {
                return Err(base.at.error(format!(
                    "{name} requires a Result, got {ty}; an Option provides `is_some` and `is_none`"
                )));
            }
        }
        if ty == Ty::Str && name == "len" {
            return Err(base.at.error(
                "str has no `len` method; `len(text)` counts scalars and `text.byte_len()` counts UTF-8 bytes",
            ));
        }
        // `len` is the one method, so `bytes` satisfies a protocol requiring
        // `len`; see protocols::builtin_methods.
        if ty == Ty::ByteStr && name == "len" {
            if !args.is_empty() {
                return Err(base.at.error("len takes no arguments"));
            }
            ops.push(Op::Collection(CollectionOp::Len(Ty::ByteStr)));
            Self::end_reads(loans, ops);
            return Ok(Some(Ty::I64));
        }
        // The method forms of `len(items)` and the list's capacity, so builtin
        // collections satisfy protocols requiring them; see
        // protocols::builtin_methods.
        if matches!(name, "len" | "capacity")
            && (matches!(ty, Ty::List(_))
                || name == "len" && matches!(ty, Ty::Dict(..) | Ty::Set(_)))
        {
            if !args.is_empty() {
                return Err(base.at.error(format!("{name} takes no arguments")));
            }
            ops.push(Op::Collection(if name == "len" {
                CollectionOp::Len(ty)
            } else {
                CollectionOp::ListCapacity(ty)
            }));
            Self::end_reads(loans, ops);
            return Ok(Some(Ty::I64));
        }
        if ty == Ty::ByteStr {
            return Err(base.at.error(format!(
                "bytes has no `{name}` method; `value.len()` counts its bytes, operations taking a `&[u8]` view read it in place, and `std.bytes.from_bytes(value)?` copies it into a `Bytes` buffer"
            )));
        }
        if ty == Ty::Str && name == "byte_len" {
            if !args.is_empty() {
                return Err(base.at.error("byte_len takes no arguments"));
            }
            Self::push_query(CollectionOp::TextByteLen, ops);
            Self::end_reads(loans, ops);
            return Ok(Some(Ty::I64));
        }
        if ty.is_numeric() && numeric::method(name) {
            return self
                .numeric_method(base, name, args, (ty, loans), ops)
                .map(Some);
        }
        if name == "is_null" && matches!(ty, Ty::ForeignPtr(..)) {
            if !args.is_empty() {
                return Err(base.at.error("is_null takes no arguments"));
            }
            ops.push(Op::ForeignNull(ty));
            ops.push(Op::Eq);
            Self::end_reads(loans, ops);
            return Ok(Some(Ty::Bool));
        }
        if let Some(class) = crate::mutex::class(&ty).cloned() {
            return self.temporary_mutex_method(base, &class, name, args, &loans, ops);
        }
        if classes::inherent_receiver(&ty) {
            return self.temporary_class_method(base, name, None, args, (ty, loans), ops);
        }
        if matches!(ty, Ty::Executor | Ty::Submitter | Ty::Future(_)) {
            return self.temporary_executor_method(base, name, args, (ty, loans), ops);
        }
        if let Ty::BoxedProtocol(protocol) = &ty {
            return self.temporary_protocol_method(base, protocol.clone(), name, args, loans, ops);
        }
        if ty == Ty::CancellationToken {
            return self.observed_control_method(base, name, args, (ty, loans), ops);
        }
        if let Ty::Shared(_) = &ty {
            return Err(base.at.error(
                "a temporary Shared owner has no place to borrow from; bind it to a name first",
            ));
        }
        if let Ty::Atomic(element) = &ty {
            // An owned temporary can only be unwrapped: an update would be lost.
            if name == "into_inner" && args.is_empty() && loans.is_empty() {
                let element = (**element).clone();
                ops.push(Op::Atomic(crate::atomic::AtomicOp::IntoInner(
                    element.clone(),
                )));
                return Ok(Some(element));
            }
            return Err(base.at.error(
                "atomic operations need a place to update; bind the atomic to a name first",
            ));
        }
        if let Some(need) = receiver_requirement(name, &ty) {
            return Err(base.at.error(format!("{name} requires {need}")));
        }
        if name == "split" && args.is_empty() {
            self.same(Some(ty), Some(Ty::Str), &base.at)?;
            let operation = CollectionOp::TextTrySplitWhitespace;
            let result = operation.signature().1;
            ops.push(Op::Collection(operation));
            Self::end_reads(loans, ops);
            return Ok(Some(result));
        }
        if matches!(name, "lower" | "upper") {
            self.same(Some(ty), Some(Ty::Str), &base.at)?;
            if !args.is_empty() {
                return Err(base.at.error(format!("{name} takes no arguments")));
            }
            let operation = if name == "lower" {
                CollectionOp::TextTryLower
            } else {
                CollectionOp::TextTryUpper
            };
            let result = operation.signature().1;
            ops.push(Op::Collection(operation));
            Self::end_reads(loans, ops);
            return Ok(Some(result));
        }
        if name == "splitlines" {
            self.same(Some(ty), Some(Ty::Str), &base.at)?;
            if args.len() > 1 {
                return Err(base.at.error("splitlines takes an optional bool argument"));
            }
            let mut reads = vec![];
            if let Some(arg) = args.first() {
                let (actual, borrowed) = self.observed_argument(arg, Ty::Bool, ops)?;
                self.same(Some(actual), Some(Ty::Bool), &arg.at)?;
                reads = borrowed;
            } else {
                ops.push(Op::PushBool(false));
            }
            let operation = CollectionOp::TextTrySplitLines;
            let result = operation.signature().1;
            ops.push(Op::Collection(operation));
            Self::end_reads(reads, ops);
            Self::end_reads(loans, ops);
            return Ok(Some(result));
        }
        if matches!(
            name,
            "isascii" | "isspace" | "isdigit" | "isalpha" | "isalnum"
        ) {
            self.same(Some(ty), Some(Ty::Str), &base.at)?;
            if !args.is_empty() {
                return Err(base.at.error(format!("{name} takes no arguments")));
            }
            let operation = match name {
                "isascii" => CollectionOp::TextIsAscii,
                "isspace" => CollectionOp::TextIsSpace,
                "isdigit" => CollectionOp::TextIsDigit,
                "isalpha" => CollectionOp::TextIsAlpha,
                "isalnum" => CollectionOp::TextIsAlnum,
                _ => unreachable!("text classification method"),
            };
            Self::push_query(operation, ops);
            Self::end_reads(loans, ops);
            return Ok(Some(Ty::Bool));
        }
        if matches!(name, "strip" | "lstrip" | "rstrip") {
            self.same(Some(ty), Some(Ty::Str), &base.at)?;
            if !args.is_empty() {
                return Err(base.at.error(format!("{name} takes no arguments")));
            }
            let operation = match name {
                "strip" => CollectionOp::TextTryStrip,
                "lstrip" => CollectionOp::TextTryLStrip,
                _ => CollectionOp::TextTryRStrip,
            };
            let (_, result) = operation.signature();
            ops.push(Op::Collection(operation));
            Self::end_reads(loans, ops);
            return Ok(Some(result));
        }
        if name == "slice" {
            if args.len() != 2 {
                return Err(base.at.error("slice requires start and stop arguments"));
            }
            let operation = match &ty {
                Ty::Str => CollectionOp::TextTrySlice,
                Ty::List(element) => {
                    if element.affine() && !loans.is_empty() {
                        return Err(base.at.error(
                            "slice with owned elements requires an owned temporary; use copy(items)?.slice(start, stop) for fallible duplication",
                        ));
                    }
                    CollectionOp::ListTrySlice(ty.clone())
                }
                _ => return Err(base.at.error("slice requires a list or string receiver")),
            };
            let mut argument_loans = vec![];
            for argument in args {
                let (actual, reads) = self.observed_argument(argument, Ty::I64, ops)?;
                self.same(Some(actual), Some(Ty::I64), &argument.at)?;
                argument_loans.extend(reads);
            }
            let (_, result) = operation.signature();
            let view_list = ty.is_view_list();
            self.emit_factory(operation, &result, &base.at, ops)?;
            Self::end_reads(argument_loans, ops);
            Self::end_reads(loans.clone(), ops);
            if view_list {
                self.view_list_origin(base, &loans, &base.at, ops)?;
            }
            return Ok(Some(result));
        }
        if let Ty::List(element) = &ty
            && matches!(name, "count" | "find" | "rfind")
        {
            Self::check_equality_opt_out(element, element.equality_facts(), &base.at)?;
            if args.len() != 1 {
                return Err(base
                    .at
                    .error(format!("{name} requires one element argument")));
            }
            let (actual, reads) = self.observed_argument(&args[0], (**element).clone(), ops)?;
            self.same(Some(actual), Some((**element).clone()), &args[0].at)?;
            let operation = match name {
                "count" => CollectionOp::ListCount(ty),
                "find" => CollectionOp::ListFind(ty),
                _ => CollectionOp::ListRFind(ty),
            };
            let (_, result) = operation.signature();
            ops.push(Op::Collection(operation));
            Self::end_reads(reads, ops);
            Self::end_reads(loans, ops);
            return Ok(Some(result));
        }
        if (name != "get" || ty == Ty::Str)
            && matches!(
                name,
                "concat"
                    | "join"
                    | "split"
                    | "get"
                    | "replace"
                    | "startswith"
                    | "endswith"
                    | "find"
                    | "rfind"
                    | "count"
                    | "repeat"
                    | "removeprefix"
                    | "removesuffix"
            )
        {
            self.same(Some(ty), Some(Ty::Str), &base.at)?;
            let arity = if name == "replace" { 2 } else { 1 };
            if args.len() != arity {
                return Err(base.at.error(if name == "replace" {
                    "replace requires old and new string arguments".to_owned()
                } else {
                    format!("{name} requires one argument")
                }));
            }
            if name == "split"
                && matches!(&ungroup(&args[0]).kind, Expression::Text(t) if t.is_empty())
            {
                return Err(args[0].at.error(
                    "split requires a nonempty separator; split on whitespace with `split()`",
                ));
            }
            if name == "join" {
                let result = self.join_text(&args[0], false, ops)?;
                Self::end_reads(loans, ops);
                return Ok(Some(result));
            }
            let (expected, operation) = match name {
                "concat" => (Ty::Str, CollectionOp::TextTryConcat),
                "split" => (Ty::Str, CollectionOp::TextTrySplit),
                "get" => (Ty::I64, CollectionOp::TextGet),
                "replace" => (Ty::Str, CollectionOp::TextTryReplace),
                "startswith" => (Ty::Str, CollectionOp::TextStartsWith),
                "endswith" => (Ty::Str, CollectionOp::TextEndsWith),
                "find" => (Ty::Str, CollectionOp::TextFind),
                "rfind" => (Ty::Str, CollectionOp::TextRFind),
                "count" => (Ty::Str, CollectionOp::TextCount),
                "repeat" => (Ty::I64, CollectionOp::TextTryRepeat),
                "removeprefix" => (Ty::Str, CollectionOp::TextTryRemovePrefix),
                "removesuffix" => (Ty::Str, CollectionOp::TextTryRemoveSuffix),
                _ => unreachable!("join is lowered above"),
            };
            let mut argument_loans = vec![];
            for argument in args {
                let (actual, loans) = self.observed_argument(argument, expected.clone(), ops)?;
                self.same(Some(actual), Some(expected.clone()), &argument.at)?;
                argument_loans.extend(loans);
            }
            let (_, result) = operation.signature();
            if operation.traps() {
                self.mark(&base.at, ops);
            }
            ops.push(Op::Collection(operation));
            Self::end_reads(argument_loans, ops);
            Self::end_reads(loans, ops);
            return Ok(Some(result));
        }
        if matches!(ty, Ty::KeyView(_)) && name == "to_set" {
            if !args.is_empty() {
                return Err(base.at.error("to_set takes no arguments"));
            }
            let key = ty.element().unwrap();
            if !key.copy_facts().copyable {
                return Err(base.at.error(format!(
                    "to_set requires copying keys, but {key} contains custom cleanup (__del__); borrow keys() or consume the dictionary with into_keys()"
                )));
            }
            let operation = CollectionOp::KeyViewToSet(ty);
            let result = operation.signature().1;
            self.emit_factory(operation, &result, &base.at, ops)?;
            Self::end_reads(loans, ops);
            return Ok(Some(result));
        }
        if matches!(
            name,
            "issubset"
                | "issuperset"
                | "isdisjoint"
                | "union"
                | "intersection"
                | "difference"
                | "symmetric_difference"
        ) {
            if !matches!(ty, Ty::Set(_) | Ty::KeyView(_)) {
                return Err(base.at.error(format!("{name} requires a set receiver")));
            }
            if args.len() != 1 {
                return Err(base.at.error(format!("{name} requires one set argument")));
            }
            // Algebra preserves both sources, so every selected member needs
            // another owner. KeyType alone no longer promises that duplication.
            let key = ty.element().unwrap();
            if matches!(
                name,
                "union" | "intersection" | "difference" | "symmetric_difference"
            ) && !key.copy_facts().copyable
            {
                return Err(base.at.error(format!(
                    "{name} requires copying keys, but {key} contains custom cleanup (__del__); use ownership-transferring update or in-place intersection_update/difference_update"
                )));
            }
            let argument = &args[0];
            let expected = if matches!(ty, Ty::KeyView(_)) {
                Ty::Set(Ty::arc(ty.element().unwrap()))
            } else {
                ty.clone()
            };
            let (actual, reads) = self.observed_argument(argument, expected, ops)?;
            if matches!(ty, Ty::KeyView(_)) || matches!(actual, Ty::KeyView(_)) {
                if !matches!(actual, Ty::Set(_) | Ty::KeyView(_))
                    || actual.element() != ty.element()
                {
                    return Err(argument
                        .at
                        .error("key view operations require &set[K] or &KeyView[K]"));
                }
                let operation = match name {
                    "issubset" => CollectionOp::key_set_relation(ty, actual, opcode::SET_IS_SUBSET),
                    "issuperset" => {
                        CollectionOp::key_set_relation(ty, actual, opcode::SET_IS_SUPERSET)
                    }
                    "isdisjoint" => {
                        CollectionOp::key_set_relation(ty, actual, opcode::SET_IS_DISJOINT)
                    }
                    "union" => CollectionOp::key_set_algebra(ty, actual, opcode::KEY_VIEW_UNION),
                    "intersection" => {
                        CollectionOp::key_set_algebra(ty, actual, opcode::KEY_VIEW_INTERSECTION)
                    }
                    "difference" => {
                        CollectionOp::key_set_algebra(ty, actual, opcode::KEY_VIEW_DIFFERENCE)
                    }
                    _ => CollectionOp::key_set_algebra(
                        ty,
                        actual,
                        opcode::KEY_VIEW_SYMMETRIC_DIFFERENCE,
                    ),
                };
                let result = operation.signature().1;
                self.emit_factory(operation, &result, &base.at, ops)?;
                Self::end_reads(reads, ops);
                Self::end_reads(loans, ops);
                return Ok(Some(result));
            }
            self.same(Some(actual), Some(ty.clone()), &argument.at)?;
            let operation = match name {
                "issubset" => CollectionOp::SetIsSubset(ty),
                "issuperset" => CollectionOp::SetIsSuperset(ty),
                "union" => CollectionOp::SetTryUnion(ty),
                "intersection" => CollectionOp::SetTryIntersection(ty),
                "difference" => CollectionOp::SetTryDifference(ty),
                "symmetric_difference" => CollectionOp::SetTrySymmetricDifference(ty),
                _ => CollectionOp::SetIsDisjoint(ty),
            };
            let (_, result) = operation.signature();
            self.emit_factory(operation, &result, &base.at, ops)?;
            Self::end_reads(reads, ops);
            Self::end_reads(loans, ops);
            return Ok(Some(result));
        }
        if name == "get" {
            let (expected, element, operation, collection) = match &ty {
                Ty::List(v) => (
                    Ty::I64,
                    (**v).clone(),
                    CollectionOp::ListGet(ty.clone()),
                    "list",
                ),
                Ty::Dict(k, v) => (
                    (**k).clone(),
                    (**v).clone(),
                    CollectionOp::DictGet(ty.clone()),
                    "dictionary",
                ),
                _ => return Err(base.at.error("unsupported method `get`")),
            };
            if args.len() != 1 && !(collection == "dictionary" && args.len() == 2) {
                return Err(base.at.error(if collection == "list" {
                    "get requires one index argument"
                } else {
                    "get requires one key argument and an optional default"
                }));
            }
            if element.affine() {
                let place = if collection == "list" { "index" } else { "key" };
                // `copy()` rejects a `Shared` handle; a second handle comes from `share()`.
                let duplicate = if matches!(element, Ty::Shared(_)) {
                    format!("share the handle with `items[{place}].share()`")
                } else {
                    format!("copy with `copy(&items[{place}])?`")
                };
                return Err(base.at.error(format!(
                    "get cannot return owned {collection} values; borrow with `get_ref({place})` or `get_mut({place})`, which return `Nothing` when absent, or `&items[{place}]`, which traps; {duplicate}, or remove and take ownership with `pop`"
                )));
            }
            let (key, key_loans) = self.observed_argument(&args[0], expected.clone(), ops)?;
            let operation = self.lookup_operation(operation, key, expected, &args[0].at)?;
            let default = if let Some(argument) = args.get(1) {
                let actual = self.owned_argument(argument, Some(element.clone()), ops)?;
                self.same(actual, Some(element.clone()), &argument.at)?;
                let slot = self.slot(element.clone(), &argument.at)?;
                ops.push(Op::StoreLocal(slot));
                Some(slot)
            } else {
                None
            };
            let result = crate::sum::option(element.clone());
            let view_list = ty.is_view_list();
            ops.push(Op::Collection(operation));
            Self::end_reads(key_loans, ops);
            Self::end_reads(loans.clone(), ops);
            if view_list {
                self.view_list_origin(base, &loans, &base.at, ops)?;
            }
            if let Some(default) = default {
                let slot = self.slot(result.clone(), &base.at)?;
                ops.push(Op::StoreLocal(slot));
                let Ty::Enum(option) = result else {
                    unreachable!()
                };
                self.select_sum_default(option, slot, default, element.clone(), false, ops);
                return Ok(Some(element));
            }
            return Ok(Some(result));
        }
        let Ty::Dict(k, v) = &ty else {
            return Err(self.value_demand_error(
                &base.at,
                base,
                format!("unsupported method `{name}`"),
                crate::ownership::Demand::Method(name.to_owned(), ty.clone()),
                true,
            ));
        };
        if matches!(name, "keys_snapshot" | "values_snapshot") {
            if !args.is_empty() {
                return Err(base.at.error(format!("{name} takes no arguments")));
            }
            let element = if name == "keys_snapshot" { k } else { v };
            if element.affine() && !loans.is_empty() {
                if !element.copy_facts().copyable {
                    let transfer = if name == "keys_snapshot" {
                        "into_keys"
                    } else {
                        "into_values"
                    };
                    return Err(base.at.error(format!(
                        "{name} with owned payloads requires an owned temporary; {element} cannot be copied; use {transfer}() to consume the dictionary and transfer its owners"
                    )));
                }
                return Err(base.at.error(format!(
                    "{name} with owned payloads requires an owned temporary; use copy(dictionary)?.{name}() for fallible duplication",
                )));
            }
            let operation = if name == "keys_snapshot" {
                CollectionOp::TryKeys(ty)
            } else {
                CollectionOp::TryValues(ty)
            };
            let (_, result) = operation.signature();
            self.emit_factory(operation, &result, &base.at, ops)?;
            Self::end_reads(loans, ops);
            return Ok(Some(result));
        }
        if matches!(name, "values_mut" | "items_mut" | "iter_mut") {
            let projection = if name == "items_mut" {
                "items"
            } else {
                "values"
            };
            return Err(base.at.error(format!(
                "dictionaries have no `{name}`; borrow the dictionary exclusively instead: `for ... in (&mut d).{projection}():` yields `&mut V`"
            )));
        }
        Err(base
            .at
            .error(format!("unsupported dictionary method `{name}`")))
    }

    fn collection_removal(
        &mut self,
        base: &Expr,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let ty = classes::unbox(self.place_type(base).expect("collection place"));
        let operation = match &ty {
            Ty::Dict(..) => {
                if args.len() != 1 {
                    return Err(base.at.error("pop requires one key argument"));
                }
                CollectionOp::DictPop(ty)
            }
            Ty::List(_) => {
                if args.len() > 1 {
                    return Err(base.at.error("list pop takes at most one i64 index"));
                }
                CollectionOp::ListPop(ty)
            }
            Ty::Set(_) => {
                if args.len() != 1 {
                    return Err(base.at.error("discard requires one value argument"));
                }
                CollectionOp::SetDiscard(ty)
            }
            _ => unreachable!(),
        };
        let (inputs, result) = operation.signature();
        let key = inputs[1].clone();
        // Observe the key/index before borrowing the receiver exclusively. Its
        // observation stays borrowed until the operation finishes.
        let loans = if let Some(argument) = args.first() {
            let (actual, loans) = self.observed_argument(argument, key.clone(), ops)?;
            self.same(Some(actual), Some(key.clone()), &argument.at)?;
            loans
        } else {
            ops.push(Op::PushInt(Value::I64(-1)));
            vec![]
        };
        // Copyable observations can outlive the source loan. Cleanup-bearing
        // observations must keep the original instance alive through mutation.
        let loans = if key.has_destructor() {
            loans
        } else {
            Self::end_reads(loans, ops);
            vec![]
        };
        // Keep the observed key in place: storing an inline observation in
        // an owned local would copy its destructor's observer state.
        let view_list = matches!(&operation, CollectionOp::ListPop(t) if t.is_view_list());
        let loan = self.mutation_place(base, ops)?;
        ops.push(Op::Swap);
        ops.push(Op::Collection(operation));
        ops.push(Op::UseLoan(loan));
        Self::end_reads(loans, ops);
        if view_list {
            self.view_list_origin(base, &[loan], &base.at, ops)?;
        }
        Ok(Some(result))
    }

    /// `set.pop()`: removes an unspecified member and transfers it to the
    /// caller, or returns `Nothing` for an empty set.
    fn set_pop(&mut self, base: &Expr, args: &[Expr], ops: &mut Vec<Op>) -> Result<Type> {
        if !args.is_empty() {
            return Err(base.at.error("set pop takes no arguments"));
        }
        let ty = classes::unbox(self.place_type(base).expect("collection place"));
        let operation = CollectionOp::SetPop(ty);
        let result = operation.signature().1;
        let loan = self.mutation_place(base, ops)?;
        ops.push(Op::Collection(operation));
        ops.push(Op::UseLoan(loan));
        Ok(Some(result))
    }

    /// Views can probe a dictionary without constructing an owned key.
    /// They cannot be stored, so insertion follows the ordinary key rules.
    pub(super) fn lookup_operation(
        &self,
        op: CollectionOp,
        actual: Ty,
        expected: Ty,
        at: &Token,
    ) -> Result<CollectionOp> {
        use crate::collection::DictProbe;
        if let Ty::View(element, false) = &actual {
            let text = **element == Ty::Text;
            if (text && expected == Ty::Str)
                || (**element == Ty::U8 && matches!(expected, Ty::Str | Ty::ByteStr))
            {
                let (dict, probe) = match op {
                    CollectionOp::DictGet(t) => (t, DictProbe::Get),
                    CollectionOp::DictGetRef(t, mutable) => (t, DictProbe::Borrow(mutable)),
                    CollectionOp::Contains(t @ Ty::Dict(..)) => (t, DictProbe::Contains),
                    _ => {
                        self.same(Some(actual), Some(expected), at)?;
                        return Ok(op);
                    }
                };
                return Ok(CollectionOp::DictViewProbe(dict, probe, text));
            }
        }
        self.same(Some(actual), Some(expected), at)?;
        Ok(op)
    }

    /// `get_ref` and `get_mut` on a dictionary or list: one lookup that lends
    /// the stored value, or `Nothing` for a missing key or an index outside
    /// the list (issue #869). The key or index is observed before the
    /// receiver is borrowed, and the result holds a loan of the whole
    /// collection until its last use.
    fn borrowed_lookup(
        &mut self,
        base: &Expr,
        mutable: bool,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let name = if mutable { "get_mut" } else { "get_ref" };
        let ty = classes::unbox(self.place_type(base).expect("collection place"));
        if ty.is_view_list() {
            return Err(base.at.error(
                "elements of a borrowed list are already shared borrows; use `get(i)` instead",
            ));
        }
        let [argument] = args else {
            return Err(base.at.error(if matches!(ty, Ty::List(_)) {
                format!("{name} requires one i64 index argument")
            } else {
                format!("{name} requires one key argument")
            }));
        };
        let operation = if matches!(ty, Ty::List(_)) {
            CollectionOp::ListGetRef(ty, mutable)
        } else {
            CollectionOp::DictGetRef(ty, mutable)
        };
        let (inputs, result) = operation.signature();
        let key = inputs[1].clone();
        // Observe the key before borrowing the receiver exclusively, as `pop`
        // does, and keep its loan through the lookup.
        let (actual, reads) = self.observed_argument(argument, key.clone(), ops)?;
        let view = matches!(actual, Ty::View(..));
        let operation = self.lookup_operation(operation, actual, key.clone(), &argument.at)?;
        let reads = if view || key.has_destructor() {
            reads
        } else {
            Self::end_reads(reads, ops);
            vec![]
        };
        // An observed inline key must keep its original storage until the
        // runtime finishes the lookup and releases the observation.
        let (reference, loan) = self.borrow(base, mutable, ops)?;
        self.unbox_reference(reference, ops);
        ops.push(Op::Swap);
        ops.push(Op::Collection(operation));
        Self::end_reads(reads, ops);
        let id = self.new_loan(self.loans[loan].root, mutable, Some(loan), ops);
        self.loans[id].precise = false;
        if let Some(Op::Loan(fact)) = ops.last_mut() {
            *fact = self.loans[id].clone();
        }
        ops.push(Op::UseLoan(loan));
        Ok(Some(result))
    }

    /// `dictionary.get_or_insert(key, default)`: one lookup that lends the
    /// stored value, inserting the owned key and default on a miss. The
    /// result's loan is `get_mut`'s; the arguments move as `insert`'s do.
    fn dict_get_or_insert(
        &mut self,
        base: &Expr,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let [key_arg, default_arg] = args else {
            return Err(base
                .at
                .error("get_or_insert requires a key and a default value"));
        };
        let ty = classes::unbox(self.place_type(base).expect("dictionary place"));
        let operation = CollectionOp::DictGetOrInsert(ty);
        let (inputs, result) = operation.signature();
        // Evaluate both arguments before borrowing the receiver, as `insert`
        // does; hidden locals own the key if the default exits early.
        let mut slots = Vec::new();
        for (arg, expected) in [key_arg, default_arg].into_iter().zip(&inputs[1..]) {
            let actual = self.owned_argument(arg, Some(expected.clone()), ops)?;
            self.same(actual, Some(expected.clone()), &arg.at)?;
            let slot = self.slot(expected.clone(), &arg.at)?;
            ops.push(Op::StoreLocal(slot));
            slots.push(slot);
        }
        let (reference, loan) = self.borrow(base, true, ops)?;
        self.unbox_reference(reference, ops);
        for slot in slots {
            ops.push(Op::MoveLocal(slot));
        }
        ops.push(Op::Collection(operation));
        let id = self.new_loan(self.loans[loan].root, true, Some(loan), ops);
        self.loans[id].precise = false;
        if let Some(Op::Loan(fact)) = ops.last_mut() {
            *fact = self.loans[id].clone();
        }
        ops.push(Op::UseLoan(loan));
        Ok(Some(result))
    }

    /// `dictionary.get_or_insert_bytes(source, default)` for `dict[str, V]`
    /// (issue #949): `get_or_insert` keyed by a `&[u8]` view of the key's
    /// UTF-8 bytes. The view is read during the call only; the dictionary
    /// builds its own `str` key on a miss.
    fn dict_get_or_insert_bytes(
        &mut self,
        base: &Expr,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let [source_arg, default_arg] = args else {
            return Err(base
                .at
                .error("get_or_insert_bytes requires a byte view and a default value"));
        };
        let ty = classes::unbox(self.place_type(base).expect("dictionary place"));
        if !matches!(&ty, Ty::Dict(key, _) if **key == Ty::Str) {
            return Err(base.at.error(format!(
                "get_or_insert_bytes requires a dictionary with str keys, got {ty}; use get_or_insert with an owned key"
            )));
        }
        let operation = CollectionOp::DictGetOrInsertBytes(ty);
        let (inputs, result) = operation.signature();
        // The view and the default are evaluated before the receiver is
        // borrowed, in that order.
        let (actual, source_loan) = self.view_argument(source_arg, false, false, ops)?;
        self.same(Some(actual), Some(inputs[1].clone()), &source_arg.at)?;
        let view = self.slot(inputs[1].clone(), &source_arg.at)?;
        ops.push(Op::StoreLocal(view));
        let actual = self.owned_argument(default_arg, Some(inputs[2].clone()), ops)?;
        self.same(actual, Some(inputs[2].clone()), &default_arg.at)?;
        let default = self.slot(inputs[2].clone(), &default_arg.at)?;
        ops.push(Op::StoreLocal(default));
        let (reference, loan) = self.borrow(base, true, ops)?;
        self.unbox_reference(reference, ops);
        ops.push(Op::LoadLocal(view));
        ops.push(Op::MoveLocal(default));
        ops.push(Op::Collection(operation));
        let id = self.new_loan(self.loans[loan].root, true, Some(loan), ops);
        self.loans[id].precise = false;
        if let Some(Op::Loan(fact)) = ops.last_mut() {
            *fact = self.loans[id].clone();
        }
        // The view's owner stays lent until the runtime has read the bytes.
        ops.extend([Op::UseLoan(loan), Op::UseLoan(source_loan)]);
        Ok(Some(result))
    }

    fn set_filter_mutation(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if args.len() != 1 {
            return Err(base.at.error(format!("{name} requires one set argument")));
        }
        let ty = classes::unbox(self.place_type(base).expect("set place"));
        let argument = &args[0];
        let (actual, reads) = self.observed_argument(argument, ty.clone(), ops)?;
        let key_view = matches!(actual, Ty::KeyView(_)) && actual.element() == ty.element();
        if !key_view {
            self.same(Some(actual.clone()), Some(ty.clone()), &argument.at)?;
        }
        // Swap rather than park the argument in a local: a store can run
        // code, which would make codegen count a borrowed set argument that
        // it can otherwise read in place (issue #825).
        let loan = self.mutation_place(base, ops)?;
        ops.push(Op::Swap);
        ops.push(Op::Collection(if key_view {
            CollectionOp::KeySetFilter(Arc::new(crate::collection::KeySetOperation {
                left: ty,
                right: actual,
                opcode: if name == "intersection_update" {
                    69
                } else {
                    70
                },
            }))
        } else if name == "intersection_update" {
            CollectionOp::SetIntersectionUpdate(ty)
        } else {
            CollectionOp::SetDifferenceUpdate(ty)
        }));
        ops.push(Op::Drop);
        ops.push(Op::UseLoan(loan));
        // Keep the source shared loan live across the exclusive operation.
        // This rejects self-aliases rather than exposing aliased Rust references.
        Self::end_reads(reads, ops);
        Ok(None)
    }

    fn collection_unit_mutation(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if !args.is_empty() {
            return Err(base.at.error(format!("{name} takes no arguments")));
        }
        let ty = classes::unbox(self.place_type(base).expect("collection place"));
        let operation = match (name, &ty) {
            ("reverse", _) => CollectionOp::ListReverse(ty),
            _ => CollectionOp::Clear(ty),
        };
        let loan = self.mutation_place(base, ops)?;
        ops.push(Op::Collection(operation));
        ops.push(Op::Drop);
        ops.push(Op::UseLoan(loan));
        Ok(None)
    }

    /// `items.insert(index, value) -> Result[(), AllocError | IndexError[T]]`.
    /// The index is observed, then the element evaluated, before the receiver
    /// is borrowed exclusively, as for `swap` and `append`.
    fn list_insert(&mut self, base: &Expr, args: &[Expr], ops: &mut Vec<Op>) -> Result<Type> {
        let [index, value] = args else {
            return Err(base.at.error("insert requires an i64 index and an element"));
        };
        let ty = classes::unbox(self.place_type(base).expect("collection place"));
        if ty.is_view_list() {
            return Err(base.at.error(
                "`insert` is not supported on a list of borrowed views because `IndexError` cannot carry a reference; use `append` or `swap`",
            ));
        }
        let element = ty.element().expect("list element");
        let (actual, loans) = self.observed_argument(index, Ty::I64, ops)?;
        self.same(Some(actual), Some(Ty::I64), &index.at)?;
        let index_slot = self.slot(Ty::I64, &index.at)?;
        ops.push(Op::StoreLocal(index_slot));
        Self::end_reads(loans, ops);
        // A hidden local owns the element if the receiver's loan cannot be
        // taken, as `fallible_mutation` does for `append`.
        let actual = self.owned_argument(value, Some(element.clone()), ops)?;
        self.same(actual, Some(element.clone()), &value.at)?;
        let value_slot = self.slot(element, &value.at)?;
        ops.push(Op::StoreLocal(value_slot));
        let loan = self.mutation_place(base, ops)?;
        ops.push(Op::MoveLocal(index_slot));
        ops.push(Op::MoveLocal(value_slot));
        let insert = CollectionOp::ListTryInsert(ty);
        let (_, result) = insert.signature();
        // The inferred result stacks IndexError, the union and Result on
        // the element. A valid list alone does not guarantee these tags fit.
        if result.layout_depth() > 64 {
            return Err(base
                .at
                .error("type nesting exceeds the implementation limit of 64"));
        }
        ops.push(Op::Collection(insert));
        ops.push(Op::UseLoan(loan));
        Ok(Some(result))
    }

    fn list_swap(&mut self, base: &Expr, args: &[Expr], ops: &mut Vec<Op>) -> Result<Type> {
        if args.len() != 2 {
            return Err(base.at.error("swap requires two i64 indices"));
        }
        let ty = classes::unbox(self.place_type(base).expect("collection place"));
        // Observe both indices before borrowing the receiver exclusively, so
        // an index may be computed from the same list.
        let mut slots = Vec::new();
        for argument in args {
            let (actual, loans) = self.observed_argument(argument, Ty::I64, ops)?;
            self.same(Some(actual), Some(Ty::I64), &argument.at)?;
            let slot = self.slot(Ty::I64, &argument.at)?;
            ops.push(Op::StoreLocal(slot));
            Self::end_reads(loans, ops);
            slots.push(slot);
        }
        // Scalar rows have no drop or inline payload, so they are exchanged
        // inline through the exclusive reference, with no retain or runtime
        // call (issue #714). Other rows go through the runtime, which
        // relocates inline payloads.
        let scalar = ty
            .element()
            .is_some_and(|element| element.is_numeric() || element == Ty::Bool);
        let (operation, loan) = if scalar {
            let (reference, loan) = self.borrow(base, true, ops)?;
            self.unbox_reference(reference, ops);
            (CollectionOp::ListScalarSwapRef(ty), loan)
        } else {
            let loan = self.mutation_place(base, ops)?;
            (CollectionOp::ListSwap(ty), loan)
        };
        ops.extend(slots.into_iter().map(Op::MoveLocal));
        self.mark(&base.at, ops);
        ops.push(Op::Collection(operation));
        ops.push(Op::Drop);
        ops.push(Op::UseLoan(loan));
        Ok(None)
    }

    fn fallible_constructor(
        &mut self,
        ty: Ty,
        name: &str,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if name == "from" && matches!(ty, Ty::List(_) | Ty::Set(_)) {
            if args.len() != 1 {
                return Err(at.error("from requires one owned iterable"));
            }
            if ty.layout_depth() >= 64 {
                return Err(at.error("type nesting exceeds the implementation limit of 64"));
            }
            let source = self.value(&args[0], ops)?;
            if ty.is_view_list() {
                return Err(at.error(
                    "`list.from` is not supported for a list of borrowed views; use a list comprehension or `copy(&xs)?`",
                ));
            }
            if !matches!(
                source,
                Ty::List(_) | Ty::Set(_) | Ty::Dict(..) | Ty::Range(_) | Ty::Generator(_)
            ) {
                return Err(at.error("from requires an owned collection, range, or generator"));
            }
            self.same(source.element(), ty.element(), at)?;
            return self.try_collect_on_stack(source, ty, at, ops).map(Some);
        }
        let arity = match name {
            "new" => 0,
            "with_capacity" => 1,
            _ => return Err(at.error(format!("unsupported collection type method `{name}`"))),
        };
        if args.len() != arity {
            return Err(at.error(format!("{name} requires {arity} argument(s)")));
        }
        if ty.layout_depth() >= 64 {
            return Err(at.error("type nesting exceeds the implementation limit of 64"));
        }
        if let Some(capacity) = args.first() {
            let actual = self.owned_argument(capacity, Some(Ty::I64), ops)?;
            self.same(actual, Some(Ty::I64), &capacity.at)?;
        } else {
            ops.push(Op::PushInt(Value::I64(0)));
        }
        let result = crate::sum::result(ty.clone(), crate::sum::alloc_error());
        let view_list = ty.is_view_list();
        self.emit_factory(CollectionOp::TryNew(ty.clone()), &result, at, ops)?;
        if view_list {
            let held = self.empty_holder_loan(&ty, at, ops)?;
            self.loans[held].precise = false;
            if let Some(Op::Loan(fact)) = ops.last_mut() {
                *fact = self.loans[held].clone();
            }
        }
        Ok(Some(result))
    }

    /// A primitive of a `__Slots` store, which only the standard library
    /// names: `__push(value)` fills the next row and `__pop()` moves the last
    /// one out. Both trap rather than overrun; `StaticList` checks first.
    /// Everything else reads the store through a slice view.
    fn slots_method(
        &mut self,
        base: &Expr,
        element: &Ty,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let standard = base
            .at
            .source()
            .as_ref()
            .is_some_and(|source| self.generics.source_facts(source).1);
        let ty = self.place_type(base).map(classes::unbox).unwrap();
        match (name, args) {
            ("__push", [value]) if standard => {
                // The value is evaluated before the store's exclusive loan,
                // as an append's is.
                let actual = self.owned_argument(value, Some(element.clone()), ops)?;
                self.same(actual, Some(element.clone()), &value.at)?;
                let (reference, loan) = self.borrow(base, true, ops)?;
                self.unbox_reference(reference, ops);
                ops.push(Op::Collection(CollectionOp::SlotsGrow(ty)));
                ops.push(Op::UseLoan(loan));
                Ok(Some(Ty::Unit))
            }
            // Rows that own nothing need no per-row work, so the live count
            // alone shrinks; `StaticBytes` truncates this way.
            ("__truncate", [count])
                if standard && (element.is_numeric() || *element == Ty::Bool) =>
            {
                let actual = self.owned_argument(count, Some(Ty::I64), ops)?;
                self.same(actual, Some(Ty::I64), &count.at)?;
                let (reference, loan) = self.borrow(base, true, ops)?;
                self.unbox_reference(reference, ops);
                ops.push(Op::Collection(CollectionOp::SlotsTruncate(ty)));
                ops.push(Op::UseLoan(loan));
                Ok(Some(Ty::Unit))
            }
            ("__pop", []) if standard => {
                let (reference, loan) = self.borrow(base, true, ops)?;
                self.unbox_reference(reference, ops);
                ops.push(Op::Collection(CollectionOp::SlotsShrink(ty)));
                ops.push(Op::UseLoan(loan));
                Ok(Some(element.clone()))
            }
            _ => Err(base.at.error(format!(
                "{ty} has no method `{name}`; it is the standard library's private storage for static collections"
            ))),
        }
    }

    fn fallible_mutation(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let ty = self.place_type(base).map(classes::unbox).ok_or_else(|| {
            base.at
                .error("mutation requires a named binding or class field")
        })?;
        if matches!(name, PUSH_WITHIN | INSERT_WITHIN)
            && !base
                .at
                .source()
                .as_ref()
                .is_some_and(|source| self.generics.source_facts(source).1)
        {
            return Err(base
                .at
                .error(format!("`{name}` is reserved for the standard library")));
        }
        let inputs = match (&ty, name) {
            (Ty::List(_) | Ty::Set(_) | Ty::Dict(_, _), "reserve") => vec![Ty::I64],
            (Ty::List(t), "append" | PUSH_WITHIN)
            | (Ty::Set(t), "add" | "insert" | INSERT_WITHIN) => {
                vec![(**t).clone()]
            }
            (Ty::List(_), "extend") => vec![ty.clone()],
            (Ty::Dict(..) | Ty::Set(_), "update") => vec![ty.clone()],
            (Ty::Dict(k, v), "insert" | INSERT_WITHIN) => vec![(**k).clone(), (**v).clone()],
            _ => {
                return Err(self.value_demand_error(
                    &base.at,
                    base,
                    format!("unsupported method `{name}` for {ty}"),
                    crate::ownership::Demand::Method(name.to_owned(), ty.clone()),
                    true,
                ));
            }
        };
        if args.len() != inputs.len() {
            return Err(base
                .at
                .error(format!("{name} requires {} argument(s)", inputs.len())));
        }
        // Evaluate arguments before taking the exclusive receiver loan, as for
        // append. Hidden locals also own earlier inputs if a later argument exits.
        let mut slots = Vec::new();
        let mut borrowed_args = Vec::new();
        let tracks_element_loan =
            ty.is_view_list() && matches!(name, "append" | PUSH_WITHIN | "extend");
        for (arg, expected) in args.iter().zip(inputs) {
            let actual = if tracks_element_loan {
                if name == "extend" {
                    let (actual, loan) = self.binding_value(arg, Some(expected.clone()), ops)?;
                    let loan = match loan {
                        Some(loan) => loan,
                        None => self.reference_origin(arg, ops)?,
                    };
                    borrowed_args.push((loan, arg.at.clone()));
                    Some(actual)
                } else {
                    let (actual, loan) =
                        self.lower_view_list_element(arg, Some(expected.clone()), ops)?;
                    borrowed_args.push((loan, arg.at.clone()));
                    Some(actual)
                }
            } else {
                self.owned_argument(arg, Some(expected.clone()), ops)?
            };
            self.same(actual, Some(expected.clone()), &arg.at)?;
            let slot = self.slot(expected, &arg.at)?;
            ops.push(Op::StoreLocal(slot));
            slots.push(slot);
        }
        let loan = self.mutation_place(base, ops)?;
        for (elem_loan, arg_at) in borrowed_args {
            self.record_view_list_element(loan, elem_loan, &arg_at, ops)?;
        }
        for slot in slots {
            ops.push(Op::MoveLocal(slot));
        }
        let operation = if name == "reserve" {
            CollectionOp::TryReserve(ty)
        } else if name == "extend" {
            CollectionOp::TryExtend(ty)
        } else if name == "update" {
            if matches!(ty, Ty::Set(_)) {
                CollectionOp::SetTryUpdate(ty)
            } else {
                CollectionOp::DictTryUpdate(ty)
            }
        } else if name == "insert" && matches!(ty, Ty::Set(_)) {
            CollectionOp::SetTryInsert(ty)
        } else if name == PUSH_WITHIN {
            CollectionOp::ListPushWithin(ty)
        } else if name == INSERT_WITHIN {
            CollectionOp::HashInsertWithin(ty)
        } else {
            CollectionOp::TryInsert(ty)
        };
        let result = operation.signature().1;
        ops.push(Op::Collection(operation));
        ops.push(Op::UseLoan(loan));
        Ok(Some(result))
    }

    fn range_args<'a>(&self, e: &'a Expr) -> Option<&'a [Expr]> {
        match &e.kind {
            Expression::Call(function, args)
                if function == "range" && !self.names.contains_key(function) =>
            {
                Some(args)
            }
            _ => None,
        }
    }

    fn constant_range_len(&self, iterable: &Expr) -> Option<i64> {
        let n = |e| i64::try_from(self.known_integer(e)?).ok();
        let (start, stop, step) = match self.range_args(ungroup(iterable))? {
            [stop] => (0, n(stop)?, 1),
            [start, stop] => (n(start)?, n(stop)?, 1),
            [start, stop, step] => (n(start)?, n(stop)?, n(step)?),
            _ => return None,
        };
        crate::numeric::range_length(start, stop, step)
    }

    pub(super) fn range_element_type(&self, args: &[Expr]) -> Ty {
        args.iter()
            .take(2)
            .find_map(|e| self.numeric_hint(e))
            .filter(Ty::is_int)
            .unwrap_or(Ty::I64)
    }

    pub(super) fn range(
        &mut self,
        args: &[Expr],
        element: Ty,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        self.range_operands(args, &element, at, ops)?;
        ops.push(Op::Collection(CollectionOp::Range(element.clone())));
        Ok(Ty::Range(Ty::arc(element)))
    }

    /// Push `start stop step` for `range(args)`, filling the defaults, and
    /// mark the call for parameter failures. Returns the intervals of the
    /// start and the stop, and the loan count before evaluating the stop.
    fn range_operands(
        &mut self,
        args: &[Expr],
        element: &Ty,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<([Option<Interval>; 2], usize)> {
        if args.is_empty() || args.len() > 3 {
            return Err(at.error("range takes one to three arguments"));
        }
        let mut bounds = [Some(Interval::point(0)), None];
        let mut before_stop = self.loans.len();
        if args.len() == 1 {
            ops.push(Op::PushInt(integer(&format!("0{element}"), false, at)?));
        }
        let first = 2 - args.len().min(2);
        for (i, arg) in args.iter().enumerate() {
            if i == 2 {
                self.nonzero_step("range", arg, ops)?;
                continue;
            }
            before_stop = self.loans.len();
            self.interval = None;
            let actual = self.owned_argument(arg, Some(element.clone()), ops)?;
            self.same(actual, Some(element.clone()), &arg.at)?;
            bounds[first + i] = self.operand_interval(arg, element);
        }
        if args.len() < 3 {
            ops.push(Op::PushInt(Value::I64(1)));
        }
        self.mark(at, ops);
        Ok((bounds, before_stop))
    }

    /// The interval of the element of a `range` with these start and stop
    /// intervals and `step` argument: `start.lo..stop.hi - 1` for a positive
    /// step, `stop.lo + 1..start.hi` for a negative literal or constant one.
    /// Any other step, or a range that is empty, gives nothing.
    fn range_element_interval(
        &self,
        [start, stop]: [Option<Interval>; 2],
        step: Option<&Expr>,
        element: &Ty,
    ) -> Option<Interval> {
        let full = Interval::of(element)?;
        let (start, stop) = (start.unwrap_or(full), stop.unwrap_or(full));
        let step = match step {
            None => 1,
            Some(step) => self.known_integer(step)?,
        };
        let interval = if step > 0 {
            Interval::new(start.lo, stop.hi - 1)
        } else {
            Interval::new(stop.lo + 1, start.hi)
        };
        interval?.meet(full)
    }

    /// The list place `xs` of a builtin `len(xs)` call, keyed as
    /// [`IndexedLists`] keys its cached lists.
    fn length_place(&self, e: &Expr) -> Option<(u8, Vec<usize>)> {
        if let Expression::Method(receiver, name, args, _) = &ungroup(e).kind {
            // `data.len()` of a `Bytes` place is the length its cache reads.
            if name != "len"
                || !args.is_empty()
                || !self
                    .place_type(receiver)
                    .is_some_and(|ty| byte_buffers::byte_buffer(&classes::unbox(ty)).is_some())
            {
                return None;
            }
            let (name, path) = self.list_path(receiver)?;
            return Some((self.names.get(&name)?.slot, path));
        }
        let Expression::Call(name, args) = &ungroup(e).kind else {
            return None;
        };
        if name != "len"
            || self.names.contains_key(name)
            || self.sigs.contains_key(name)
            || self.generics.templates.contains_key(name)
            || self.aliases.contains_key(name)
        {
            return None;
        }
        let [arg] = &args[..] else {
            return None;
        };
        let arg = match &ungroup(arg).kind {
            Expression::Unary(op, inner) if op == "&" => inner,
            _ => arg,
        };
        let (name, path) = self.list_path(arg)?;
        Some((self.names.get(&name)?.slot, path))
    }

    /// A range step is a `NonZero[i64]`, so a zero step cannot reach the
    /// range; the operand stack receives its `i64`.
    /// A `range` or slice step, which is a `NonZero[i64]`, as its integer.
    pub(super) fn nonzero_step(
        &mut self,
        what: &str,
        step: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let ty = self.nonzero_type(&Ty::I64, &step.at)?;
        let actual = self.expr_expected(step, Some(ty.clone()), ops)?;
        let actual = match actual {
            Some(Ty::Ref(inner, _)) if *inner == ty => {
                ops.push(Op::ReadRef(ty.clone()));
                Some(ty.clone())
            }
            other => other,
        };
        if actual.as_ref().is_some_and(Ty::is_int) {
            return Err(step.at.error(format!(
                "{what} step must be `NonZero[i64]`, not `{}`; write a nonzero literal, or convert a value with `NonZero.try_from(step)?`",
                actual.unwrap()
            )));
        }
        self.same(actual, Some(ty.clone()), &step.at)?;
        let Ty::Class(class) = ty else {
            unreachable!("NonZero is a class")
        };
        ops.push(Op::Class(crate::record::ClassOp::Field(class, 0)));
        Ok(())
    }

    /// Iterate `range(args)` as a counted loop, without a range value or a
    /// runtime call per element (issue #121). The arguments are evaluated
    /// once, before the loop, as for a range value.
    fn counted_range_iteration(
        &mut self,
        args: &[Expr],
        element: Ty,
        reverse: bool,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let target = self.slot(element.clone(), at)?;
        let step = self.slot(Ty::I64, at)?;
        let remaining = self.slot(Ty::I64, at)?;
        // The stop is the last operand evaluated when the step is implicit.
        let length_of = match args {
            [.., stop] if args.len() <= 2 && !reverse && element == Ty::I64 => {
                self.length_place(stop)
            }
            _ => None,
        };
        let (bounds, before_stop) = self.range_operands(args, &element, at, ops)?;
        // The loop variable is immutable, and each element the loop gives it
        // lies between the start and the stop (rule in `intervals.md`).
        if let Some(interval) = self.range_element_interval(bounds, args.get(2), &element) {
            self.slot_intervals.insert(target, interval);
        }
        ops.push(Op::StoreLocal(step));
        self.range_stop = match length_of {
            Some(place) => {
                let saved = self.slot(Ty::I64, at)?;
                ops.extend([Op::Dup, Op::StoreLocal(saved)]);
                Some(RangeStop {
                    place,
                    slot: saved,
                    before_len: before_stop,
                })
            }
            None => None,
        };
        // Keep `start` as the first element while computing the count.
        ops.extend([
            Op::Swap,
            Op::Dup,
            Op::StoreLocal(target),
            Op::Swap,
            Op::LoadLocal(step),
            Op::RangeLength(element.clone()),
            Op::StoreLocal(remaining),
        ]);
        self.counted_iteration((target, step, remaining), element, reverse, at, ops)
    }

    /// Iterate a range value as the same counted loop as a direct `range`
    /// call (issue #371). Ranges are copyable inline values, so their first
    /// element, step, and validated count are read once before the loop.
    /// This covers ranges in locals, fields, and generator frames, which
    /// include a generator expression's outer source.
    fn range_value_iteration(
        &mut self,
        element: Ty,
        reverse: bool,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let target = self.slot(element.clone(), at)?;
        let step = self.slot(Ty::I64, at)?;
        let remaining = self.slot(Ty::I64, at)?;
        ops.extend([
            Op::RangeParts(element.clone()),
            Op::StoreLocal(remaining),
            Op::StoreLocal(step),
            Op::StoreLocal(target),
        ]);
        self.counted_iteration((target, step, remaining), element, reverse, at, ops)
    }

    /// The loop over `remaining` elements from `target`, advancing by `step`.
    /// The loop variable is immutable, so its slot also holds the next
    /// element: each step adds the step with wrapping arithmetic, which the
    /// count keeps exact.
    fn counted_iteration(
        &mut self,
        (target, step, remaining): (u8, u8, u8),
        element: Ty,
        reverse: bool,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        // The step at the element's width: modular addition of the
        // truncated step equals adding the full step and truncating.
        let advance = if element == Ty::I64 {
            step
        } else {
            let advance = self.slot(element.clone(), at)?;
            ops.extend([
                Op::LoadLocal(step),
                Op::Cast(element.clone()),
                Op::StoreLocal(advance),
            ]);
            advance
        };
        if reverse {
            // Start from `start + (count - 1) * step` and walk backwards.
            ops.extend([
                Op::LoadLocal(target),
                Op::LoadLocal(remaining),
                Op::PushInt(Value::I64(1)),
                Op::Integer(IntegerOp::WrappingSub),
                Op::Cast(element.clone()),
                Op::LoadLocal(advance),
                Op::Integer(IntegerOp::WrappingMul),
                Op::Integer(IntegerOp::WrappingAdd),
                Op::StoreLocal(target),
                Op::PushInt(integer(&format!("0{element}"), false, at)?),
                Op::LoadLocal(advance),
                Op::Integer(IntegerOp::WrappingSub),
                Op::StoreLocal(advance),
            ]);
        }
        Ok(Iteration {
            counter: None,
            exact_len: Some(vec![Op::LoadLocal(remaining)]),
            cleanup: vec![],
            condition: vec![Op::LoadLocal(remaining), Op::PushInt(Value::I64(0)), Op::Gt],
            absent: vec![],
            body: vec![],
            step: vec![
                Op::LoadLocal(remaining),
                Op::PushInt(Value::I64(1)),
                Op::Integer(IntegerOp::WrappingSub),
                Op::StoreLocal(remaining),
                Op::LoadLocal(target),
                Op::LoadLocal(advance),
                Op::Integer(IntegerOp::WrappingAdd),
                Op::StoreLocal(target),
            ],
            target,
        })
    }

    fn validate_length_method(&mut self, ty: &Ty, at: &Token) -> Result<()> {
        self.sync_data()?;
        let owner = classes::method_owner(ty).expect("class or enum length method");
        let symbol = crate::record::method(owner, "len");
        // A length query observes its receiver, even if another method named
        // `len` would require mutation, ownership, or explicit arguments.
        let valid = self.sigs.get(&symbol).is_some_and(|sig| {
            matches!(sig.inputs.as_slice(), [(_, Ty::Ref(_, false))]) && sig.outputs == [Ty::I64]
        });
        if !valid {
            return Err(at.error(format!(
                "len() on `{ty}` requires an accessible `def len(self) -> i64` method; call methods with other signatures directly"
            )));
        }
        Ok(())
    }

    /// The byte count of a `bytes` literal or of a read of a `bytes` module
    /// constant, whose initializer `consts::fold` replaced with its literal.
    fn literal_byte_count(&self, e: &Expr) -> Option<i64> {
        let value = match &ungroup(e).kind {
            Expression::Call(name, args) if args.is_empty() => {
                match self.generics.constants.get(name)?.body.as_slice() {
                    [
                        Stmt {
                            kind: Statement::Expr(value),
                            ..
                        },
                    ] => value,
                    _ => return None,
                }
            }
            _ => e,
        };
        match &ungroup(value).kind {
            Expression::Bytes(literal) => Some(literal.len() as i64),
            _ => None,
        }
    }

    /// Lower `len(args)` and say what computed it. Each return names its
    /// source from the argument's resolved type, so lowering a nested
    /// `len` inside the argument cannot change the answer.
    pub(super) fn length(
        &mut self,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Length> {
        let name = "len";
        if args.len() != 1 {
            return Err(at.error(format!("{name} requires one iterable; empty collections need a type annotation or typed constructor")));
        }
        // Normalize explicit shared call borrowing before receiver dispatch.
        // `&source[a:b]` constructs a view instead, so keep its `&` intact.
        let arg = match &ungroup(&args[0]).kind {
            Expression::Unary(op, inner)
                if op == "&" && !matches!(ungroup(inner).kind, Expression::Slice(..)) =>
            {
                inner
            }
            _ => &args[0],
        };
        if let Some(Ty::Array(_, count)) = self.place_type(arg) {
            let (_, loan) = self.borrow(arg, false, ops)?;
            ops.push(Op::Drop);
            ops.push(Op::PushInt(Value::I64(count as i64)));
            Self::end_reads(vec![loan], ops);
            return Ok(Length::Collection);
        }
        if let Some(length) = self.literal_byte_count(arg) {
            ops.push(Op::PushInt(Value::I64(length)));
            return Ok(Length::Collection);
        }
        // A projection borrows its enclosing owner, including when that
        // owner is a temporary or returned reference. Reuse method receiver
        // lowering rather than asking a projected field/element to move.
        if let Some((receiver, root)) = self.hold_receiver_root(arg, ops)? {
            let result = self.length(&[receiver], at, ops);
            self.names.remove(&root);
            return result;
        }
        if let Some(ty @ Ty::Clist(_)) = self.place_type(arg) {
            let (_, loan) = self.borrow(arg, false, ops)?;
            ops.push(Op::Collection(CollectionOp::Clist(
                crate::clist::ClistOp::Len(ty),
            )));
            Self::end_reads(vec![loan], ops);
            return Ok(Length::Collection);
        }
        if let Some(ty @ Ty::List(_)) = self.place_type(arg) {
            let (_, loan) = self.borrow(arg, false, ops)?;
            ops.push(Op::Collection(CollectionOp::ListLenRef(ty)));
            Self::end_reads(vec![loan], ops);
            return Ok(Length::Collection);
        }
        if let Some(ty @ (Ty::Dict(..) | Ty::Set(_))) = self.place_type(arg) {
            let (_, loan) = self.borrow(arg, false, ops)?;
            ops.push(Op::Collection(CollectionOp::HashLenRef(ty)));
            Self::end_reads(vec![loan], ops);
            return Ok(Length::Collection);
        }
        if self.dictionary_projection_type(arg).is_some() || self.is_dictionary_projection(arg) {
            let (ty, loans) = self.observe(arg, ops)?;
            let Ty::DictView(owner, _) = ty else {
                unreachable!("dictionary projection length")
            };
            ops.push(Op::Reborrow(Ty::Ref(owner.clone(), false)));
            ops.push(Op::ReadRef((*owner).clone()));
            Self::push_query(CollectionOp::Len((*owner).clone()), ops);
            Self::end_reads(loans, ops);
            return Ok(Length::Collection);
        }
        if let Some(ty) = self.place_type(arg)
            && classes::method_owner(&ty).is_some()
        {
            self.validate_length_method(&ty, at)?;
            self.method(arg, "len", &[], ops)?;
            return Ok(Length::Method);
        }
        let (reference, loan) = self.shared_argument(arg, None, ops)?;
        let ty = match &reference {
            Ty::Ref(inner, _) => (**inner).clone(),
            Ty::View(..) => reference.clone(),
            _ => unreachable!("shared length argument"),
        };
        if classes::method_owner(&ty).is_some() {
            self.validate_length_method(&ty, at)?;
            // Keep a reference-shaped temporary: storing an observed owner
            // would transfer its cleanup responsibility away from its source.
            let slot = self.slot(reference.clone(), at)?;
            ops.push(Op::StoreLocal(slot));
            self.bind_reference(slot, loan, false, ops);
            let name = format!("__plenty_length_receiver_{slot}");
            self.bind(
                name.clone(),
                Local {
                    slot,
                    ty: reference,
                    mutable: false,
                },
            );
            let receiver = Expr {
                at: arg.at.clone(),
                kind: Expression::Name(name.clone()),
            };
            self.method(&receiver, "len", &[], ops)?;
            self.names.remove(&name);
            Self::end_reads(vec![loan], ops);
            return Ok(Length::Method);
        }
        if let Ty::Array(_, count) = &ty {
            ops.extend([Op::Drop, Op::PushInt(Value::I64(*count as i64))]);
            Self::end_reads(vec![loan], ops);
            return Ok(Length::Collection);
        }
        if matches!(reference, Ty::Ref(..)) {
            ops.push(Op::ReadRef(ty.clone()));
        }
        if let Ty::View(..) = ty {
            ops.push(Op::Collection(if ty == text_view() {
                // Scalars, as for `str`; `v.byte_len()` is the stored count.
                CollectionOp::TextView(crate::text::TextViewOp::Len)
            } else {
                CollectionOp::ViewLen(ty)
            }));
            Self::end_reads(vec![loan], ops);
            return Ok(Length::Collection);
        }
        if ty.element().is_none()
            || ty.restricted_storage() && !matches!(ty, Ty::KeyView(_)) && !ty.is_view_list()
        {
            return Err(at.error(format!("len() is not defined for `{ty}`; use a collection or slice view with a known length")));
        }
        Self::push_query(CollectionOp::Len(ty), ops);
        Self::end_reads(vec![loan], ops);
        Ok(Length::Collection)
    }

    pub(super) fn builtin_collection(
        &mut self,
        name: &str,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        if name == "range" {
            return self.range(args, self.range_element_type(args), at, ops);
        }
        if args.len() != 1 {
            return Err(at.error(format!("{name} requires one iterable; empty collections need a type annotation or typed constructor")));
        }
        if name == "len" {
            return self.length(args, at, ops).map(|_| Ty::I64);
        }
        if self.is_view(&args[0]) {
            if name == "list"
                && let Some(Ty::View(element, _)) = self.list_view_type(&args[0])
            {
                return self.view_copy(&args[0], &element, at, ops);
            }
            let copy = if self.is_text_view(&args[0]) {
                "v[:]?"
            } else {
                "list(v)?"
            };
            return Err(args[0].at.error(format!(
                "{name}() does not take a slice view; copy the elements first, `{name}({copy})`"
            )));
        }
        let ty = self.value(&args[0], ops)?;
        if ty.dictionary_view() {
            return Err(at.error(KEY_VIEW_COLLECTION));
        }
        let element = ty
            .element()
            .ok_or_else(|| at.error("collection constructor requires an iterable"))?;
        // A generator's reference items (issue #912) are the first iterable
        // whose elements a collection could not store.
        if let Some(barrier) = element.storage_barrier() {
            return Err(at.error(barrier.message("collections")));
        }
        let out = match name {
            "list" => Ty::List(Ty::arc(element)),
            "set" if element.hashable() => Ty::Set(Ty::arc(element)),
            "dict" if matches!(ty, Ty::Dict(_, _)) => {
                let Ty::Enum(result) = crate::sum::result(ty, crate::sum::alloc_error()) else {
                    unreachable!()
                };
                ops.push(Op::Enum(crate::sum::EnumOp::New(result.clone(), 0)));
                return Ok(Ty::Enum(result));
            }
            "dict" => return Err(at.error("dict conversion requires a dictionary")),
            _ => return Err(at.error(element.key_type_error("set elements must be hashable"))),
        };
        self.try_collect_on_stack(ty, out, at, ops)
    }

    pub(super) fn construct(
        &mut self,
        ty: Ty,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        if matches!(ty, Ty::Clist(_)) {
            if !args.is_empty() {
                return Err(
                    at.error("clist construction takes no arguments; use reserve for capacity")
                );
            }
            self.check_clist_access(&ty, at)?;
            let operation = CollectionOp::Clist(crate::clist::ClistOp::New(ty.clone()));
            self.emit_factory(operation, &ty, at, ops)?;
            return Ok(ty);
        }
        if matches!(ty, Ty::Slots(..)) {
            if !args.is_empty() {
                return Err(at.error("a slot store's construction takes no arguments"));
            }
            // Zeroed storage is an empty store: a zero live count, and all-zero
            // rows that walks never visit.
            ops.push(Op::Collection(CollectionOp::ArrayNew(ty.clone())));
            return Ok(ty);
        }
        if matches!(ty, Ty::Array(..)) {
            return Err(at.error("construct arrays with filled(value), from_fn(factory), try_from_fn(factory), or a contextual literal"));
        }
        if let Ty::Class(class) = &ty {
            if Ty::Class(class.clone()).layout_depth() >= 64 {
                return Err(at.error("type nesting exceeds the implementation limit of 64"));
            }
            modules::check_member(self.access, &class.name, "__new__", at)?;
            if let Some(storage) = ty.quantity_storage() {
                let [value] = args else {
                    return Err(at.error("Quantity construction takes one coherent value"));
                };
                let value = match &value.kind {
                    Expression::NamedArgument(name, value) if name == "value" => value,
                    Expression::NamedArgument(name, _) => {
                        return Err(value.at.error(format!(
                            "unknown Quantity argument `{name}`; expected `value`"
                        )));
                    }
                    _ => value,
                };
                let actual = self.owned_argument(value, Some(storage.clone()), ops)?;
                self.same(actual, Some(storage), &value.at)?;
                ops.push(Op::Class(crate::record::ClassOp::WrapQuantity(
                    class.clone(),
                )));
                return Ok(ty);
            }
            if let Some((element, ..)) = self.aliases.bounded(&ty) {
                // Reached only by the compiler's own construction: the
                // private constructor rejected everything else above.
                let [value] = args else {
                    return Err(at.error("Bounded construction takes one value"));
                };
                let actual = self.expr_expected(value, Some(element.clone()), ops)?;
                self.same(actual, Some(element), &value.at)?;
                ops.push(Op::Class(crate::record::ClassOp::WrapBounded(
                    class.clone(),
                )));
                return Ok(ty);
            }
            return self
                .call_named(&crate::record::method(&class.name, "new"), args, at, ops)?
                .ok_or_else(|| at.error("class constructor must return Result"));
        }
        if ty.is_numeric() {
            if args.len() != 1 {
                return Err(at.error("numeric casts take one argument"));
            }
            self.interval = None;
            let source = self.value(&args[0], ops)?;
            if !source.is_numeric() {
                return Err(casts::operand_error(
                    "numeric casts require a number",
                    &source,
                    Ty::is_numeric,
                    &args[0],
                    at,
                ));
            }
            self.checked_cast(&source, &ty, &args[0], at, ops)?;
            return Ok(ty);
        }
        if let Ty::Range(element) = &ty {
            return self.range(args, (**element).clone(), at, ops);
        }
        if !matches!(ty, Ty::List(_) | Ty::Set(_) | Ty::Dict(_, _)) {
            return Err(at.error("expected a collection type"));
        }
        if args.is_empty() {
            return self
                .fallible_constructor(ty, "new", args, at, ops)
                .map(Option::unwrap);
        }
        if args.len() != 1 {
            return Err(at.error("collection constructor takes at most one iterable"));
        }
        let source = self.value(&args[0], ops)?;
        if source.dictionary_view() {
            return Err(at.error(KEY_VIEW_COLLECTION));
        }
        if matches!(ty, Ty::Dict(..)) {
            self.same(Some(source), Some(ty.clone()), at)?;
            let Ty::Enum(result) = crate::sum::result(ty, crate::sum::alloc_error()) else {
                unreachable!()
            };
            ops.push(Op::Enum(crate::sum::EnumOp::New(result.clone(), 0)));
            Ok(Ty::Enum(result))
        } else {
            self.same(source.element(), ty.element(), at)?;
            self.try_collect_on_stack(source, ty, at, ops)
        }
    }

    /// Collect consumes the source. Its cleanup runs even if constructing
    /// the destination fails before the first iteration.
    fn try_collect_on_stack(
        &mut self,
        source: Ty,
        target_ty: Ty,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let start = self.locals.len();
        let mut iteration = self.iteration_on_stack(source, at, ops)?;
        // Preserve the existing collection-constructor allocation schedule.
        // Pipelines opt into their known-length reservation at their consumer.
        iteration.exact_len = None;
        let owner = self.slot(target_ty.clone(), at)?;
        let result = self.collect_iteration(iteration, target_ty, None, owner, at, ops)?;
        self.cleanup(start, ops);
        Ok(result)
    }

    pub(super) fn collect_iteration(
        &mut self,
        iteration: Iteration,
        target_ty: Ty,
        item_error: Type,
        owner: u8,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        use crate::sum::EnumOp;
        let start = self.locals.len();
        let Iteration {
            condition,
            mut body,
            step,
            target,
            cleanup,
            exact_len,
            ..
        } = iteration;
        let alloc_error = crate::sum::alloc_error();
        let error = item_error.as_ref().map_or_else(
            || alloc_error.clone(),
            |item| crate::sum::anonymous(vec![item.clone(), alloc_error.clone()]),
        );
        let allocation_output = crate::sum::result(target_ty.clone(), alloc_error.clone());
        let output = crate::sum::result(target_ty.clone(), error.clone());
        let mutation = crate::sum::result(Ty::Unit, error.clone());
        let Ty::Enum(mutation_type) = &mutation else {
            unreachable!()
        };
        let Ty::Enum(insert_type) = crate::sum::allocation_result() else {
            unreachable!()
        };
        let pending = self.slot(mutation.clone(), at)?;
        ops.extend(exact_len.unwrap_or_else(|| vec![Op::PushInt(Value::I64(0))]));
        self.emit_factory(
            CollectionOp::TryNew(target_ty.clone()),
            &allocation_output,
            at,
            ops,
        )?;
        if allocation_output != output {
            ops.push(Op::Enum(EnumOp::Widen(
                Box::new(allocation_output),
                Box::new(output.clone()),
            )));
        }
        let fallible = item_error.is_some();
        let target = if let Some(item_error) = item_error {
            let item_ty = self.locals[target as usize - self.parameters].clone();
            let Ty::Enum(item_result) = item_ty else {
                unreachable!()
            };
            let item_type = match &target_ty {
                Ty::Dict(k, v) => crate::sum::tuple(vec![(**k).clone(), (**v).clone()]),
                _ => target_ty.element().unwrap(),
            };
            let element = self.slot(item_type, at)?;
            let mut failed = vec![
                Op::MoveLocal(target),
                Op::Enum(EnumOp::Take(item_result.clone(), 1, 0)),
            ];
            if item_error != error {
                failed.push(Op::Enum(EnumOp::Widen(
                    Box::new(item_error),
                    Box::new(error.clone()),
                )));
            }
            failed.extend([
                Op::Enum(EnumOp::New(mutation_type.clone(), 1)),
                Op::StoreLocal(pending),
                Op::Break,
            ]);
            body.extend([
                Op::LoadLocal(target),
                Op::Enum(EnumOp::Tag(item_result.clone())),
                Op::PushInt(Value::I64(1)),
                Op::Eq,
                branch(failed, vec![]),
                Op::MoveLocal(target),
                Op::Enum(EnumOp::Take(item_result, 0, 0)),
                Op::StoreLocal(element),
            ]);
            element
        } else {
            target
        };
        let mut failed = vec![Op::Enum(EnumOp::Take(insert_type.clone(), 1, 0))];
        if alloc_error != error {
            failed.push(Op::Enum(EnumOp::Widen(
                Box::new(alloc_error),
                Box::new(error),
            )));
        }
        failed.extend([
            Op::Enum(EnumOp::New(mutation_type.clone(), 1)),
            Op::StoreLocal(pending),
            Op::Break,
        ]);
        // The receiver is loaded from its own local right before the moved
        // element, so codegen reads it in place, and the insert adopts the
        // element's count: neither is retained or released (issue #826). A
        // managed element must move explicitly: last-use analysis does not
        // turn a one-word load followed by a collection op into a move,
        // because it treats that op as a borrowing query (issue #379), so a
        // `LoadLocal` would still be retained.
        let item = &self.locals[target as usize - self.parameters];
        body.extend([
            Op::LoadLocal(owner),
            if item.affine() || item.managed() {
                Op::MoveLocal(target)
            } else {
                Op::LoadLocal(target)
            },
        ]);
        if matches!(target_ty, Ty::Dict(..)) {
            let Ty::Enum(tuple) = &self.locals[target as usize - self.parameters] else {
                unreachable!()
            };
            body.push(Op::Split(tuple.clone(), 0));
        }
        // TryInsert returns the copyable Result[(), AllocError]. Inspect
        // the tag in place and widen only the error, off the success path.
        body.extend([
            Op::Collection(CollectionOp::TryInsert(target_ty)),
            Op::Dup,
            Op::Enum(EnumOp::Tag(insert_type)),
            Op::PushInt(Value::I64(1)),
            Op::Eq,
            branch(failed, vec![Op::Drop]),
        ]);
        if fallible {
            body.push(Op::DropLocal(target));
        }
        body.extend(step);
        finish_collection(
            &output,
            &mutation,
            owner,
            pending,
            vec![Op::Loop {
                condition: condition.into(),
                body: body.into(),
            }],
            ops,
        );
        ops.extend(cleanup);
        self.cleanup(start, ops);
        Ok(output)
    }
}

/// Keep one owner while building a collection. A constructor error bypasses
/// the body. Otherwise `pending` records the insert status or an iterator
/// error. Only success moves the owner out, so the enclosing scope controls
/// when a partial collection drops relative to its source.
fn finish_collection(
    output: &Ty,
    update: &Ty,
    owner: u8,
    pending: u8,
    body: Vec<Op>,
    ops: &mut Vec<Op>,
) {
    use crate::sum::EnumOp;
    let (Ty::Enum(result_type), Ty::Enum(mutation)) = (output, update) else {
        unreachable!()
    };
    ops.extend([
        Op::Dup,
        Op::Enum(EnumOp::Tag(result_type.clone())),
        Op::PushInt(Value::I64(0)),
        Op::Eq,
    ]);
    let mut success = vec![
        Op::Enum(EnumOp::Take(result_type.clone(), 0, 0)),
        Op::StoreLocal(owner),
        Op::PushUnit,
        Op::Enum(EnumOp::New(mutation.clone(), 0)),
        Op::StoreLocal(pending),
    ];
    success.extend(body);
    success.extend([
        Op::LoadLocal(pending),
        Op::Enum(EnumOp::Tag(mutation.clone())),
        Op::PushInt(Value::I64(0)),
        Op::Eq,
    ]);
    success.push(branch(
        vec![
            Op::MoveLocal(owner),
            Op::Enum(EnumOp::New(result_type.clone(), 0)),
        ],
        vec![
            Op::MoveLocal(pending),
            Op::Enum(EnumOp::Take(mutation.clone(), 1, 0)),
            Op::Enum(EnumOp::New(result_type.clone(), 1)),
        ],
    ));
    ops.push(branch(success, vec![]));
}

pub(super) fn comprehension_hint(
    names: &[String],
    entries: &[(Expr, Option<Expr>)],
    ty: Option<&Ty>,
) -> Type {
    fn uses(e: &Expr, name: &str) -> bool {
        match &ungroup(e).kind {
            Expression::Name(n) => n == name,
            Expression::Unary(op, e) if op == "+" || op == "-" => uses(e, name),
            Expression::Binary(op, a, b)
                if matches!(op.as_str(), "+" | "-" | "*" | "/" | "//" | "%") =>
            {
                uses(a, name) || uses(b, name)
            }
            _ => false,
        }
    }
    if names.len() != 1 {
        return None;
    }
    let (key, value) = entries.first()?;
    match ty? {
        Ty::List(t) | Ty::Set(t) if t.is_int() && uses(key, &names[0]) => Some((**t).clone()),
        Ty::Dict(k, _) if k.is_int() && uses(key, &names[0]) => Some((**k).clone()),
        Ty::Dict(_, v) if v.is_int() && value.as_ref().is_some_and(|e| uses(e, &names[0])) => {
            Some((**v).clone())
        }
        _ => None,
    }
}

/// Adapter and terminal methods of iterators (pipelines and generators).
const ITERATOR_METHODS: &[&str] = &[
    "par",
    "map",
    "filter",
    "filter_value",
    "take",
    "skip",
    "take_while",
    "enumerate",
    "zip",
    "zip_longest",
    "chain",
    "flat_map",
    "collect",
    "try_collect",
    "fold",
    "try_fold",
    "for_each",
    "try_for_each",
    "count",
    "any",
    "all",
    "find",
    "reduce",
    "sum",
    "min",
    "max",
    "generator",
];

/// How a diagnostic writes `base` inside `iter(...)`: a borrowed binding
/// for a named collection, the call itself for a range or view.
fn source_spelling(base: &Expr) -> String {
    match &ungroup(base).kind {
        Expression::Name(name) => format!("&{name}"),
        Expression::Call(function, _) => {
            format!("{}(...)", builtin_call(function).unwrap_or(function))
        }
        Expression::Method(owner, method, _, _) => match &ungroup(owner).kind {
            Expression::Name(owner) => format!("{owner}.{method}()"),
            _ => format!("....{method}()"),
        },
        _ => "source".into(),
    }
}

impl Lower<'_> {
    /// The kind of `for` source `base` is when `name` is an iterator method
    /// the source does not define itself (issue #622). Lists and strings keep
    /// their own one-argument `count` and `find`.
    fn adapter_on_source(&self, base: &Expr, name: &str, args: &[Expr]) -> Option<&'static str> {
        if !ITERATOR_METHODS.contains(&name) {
            return None;
        }
        match &ungroup(base).kind {
            Expression::Call(function, _) => match builtin_call(function) {
                Some("reversed") => return Some("`reversed(...)`"),
                Some("enumerate") => return Some("`enumerate(...)`"),
                Some("zip") => return Some("`zip(...)`"),
                _ => {}
            },
            Expression::Method(owner, method, method_args, _)
                if matches!(method.as_str(), "keys" | "values" | "items")
                    && method_args.is_empty()
                    && self
                        .place_type(owner)
                        .map(classes::unbox)
                        .is_some_and(|t| matches!(t, Ty::Dict(..))) =>
            {
                return Some(if method == "keys" {
                    "a dictionary's `keys()`"
                } else if method == "values" {
                    "a dictionary's `values()`"
                } else {
                    "a dictionary's `items()`"
                });
            }
            _ => {}
        }
        let ty = self
            .place_type(base)
            .or_else(|| self.expression_type_hint(base))
            .map(classes::unbox)?;
        let own_search = matches!(name, "count" | "find") && args.len() == 1;
        match ty {
            Ty::Range(_) => Some("a range"),
            Ty::List(_) if !own_search => Some("a list"),
            Ty::Str if !own_search => Some("a str"),
            Ty::Set(_) => Some("a set"),
            Ty::Dict(..) => Some("a dictionary"),
            // `keys.count(1)` keeps its `keys_snapshot()` guidance.
            Ty::KeyView(_) if !own_search => Some("a dictionary's `keys()`"),
            Ty::DictView(_, values) => Some(if !values {
                "a dictionary's `items()`"
            } else {
                "a dictionary's `values()`"
            }),
            _ => None,
        }
    }
}

pub(super) fn dictionary_items(iterable: &Expr) -> Option<(&Expr, bool)> {
    let mut e = ungroup(iterable);
    let mut mutable = false;
    if let Expression::Unary(op, base) = &e.kind {
        if op != "&" && op != "&mut" {
            return None;
        }
        mutable = op == "&mut";
        e = ungroup(base);
    }
    let Expression::Method(base, method, args, _) = &e.kind else {
        return None;
    };
    if !matches!(method.as_str(), "items" | "values") || !args.is_empty() {
        return None;
    }
    let mut base = ungroup(base);
    if let Expression::Unary(op, inner) = &base.kind {
        if op != "&" && op != "&mut" {
            return None;
        }
        mutable |= op == "&mut";
        base = ungroup(inner);
    }
    Some((base, mutable))
}

/// The content type an expected `Shared[T]` or `Box[T]` names for the
/// `Shared(value)` or `Box(value)` constructor called `name`. Both return
/// `Result[owner, AllocError]`, so a `?` operand expects that `Result`.
fn owned_content(name: &str, expected: &Ty) -> Option<Ty> {
    let owner = match expected {
        Ty::Enum(t) if t.is_result() => &t.get().variants[0].fields[0],
        other => other,
    };
    match (name, owner) {
        ("Shared", Ty::Shared(content)) | ("Box", Ty::Box(content)) => Some((**content).clone()),
        _ => None,
    }
}

fn kind_matches(name: &str, ty: &Ty) -> bool {
    matches!(
        (name, ty),
        ("list", Ty::List(_)) | ("set", Ty::Set(_)) | ("dict", Ty::Dict(_, _))
    )
}

fn allocation_succeeded(slot: u8) -> Vec<Op> {
    let Ty::Enum(ty) = crate::sum::allocation_result() else {
        unreachable!()
    };
    vec![
        Op::LoadLocal(slot),
        Op::Enum(crate::sum::EnumOp::Tag(ty)),
        Op::PushInt(Value::I64(0)),
        Op::Eq,
    ]
}

pub(super) fn decrement(index: u8, ops: &mut Vec<Op>) {
    ops.extend([
        Op::LoadLocal(index),
        Op::PushInt(Value::I64(1)),
        Op::Sub,
        Op::StoreLocal(index),
    ]);
}

/// Removes a just-emitted `ElementRef` into a list of scalars and returns the
/// list type. Its operands (list reference, index) stay on the stack for the
/// narrow `ListScalarGetRef`/`ListScalarSetRef` helpers, which trap at the
/// same mark with the same diagnostic (issue #122).
pub(super) fn scalar_element_ref(ops: &mut Vec<Op>) -> Option<Ty> {
    let last = match ops.last()? {
        Op::Assumed(inner) => &**inner,
        op => op,
    };
    let Op::Collection(CollectionOp::ElementRef(list @ Ty::List(element), _)) = last else {
        return None;
    };
    if !(element.is_numeric() || **element == Ty::Bool) {
        return None;
    }
    let list = list.clone();
    ops.pop();
    Some(list)
}

/// Reads a scalar row with the list reference and index on the stack, from
/// the loop's cached `view` when there is one.
impl Lower<'_> {
    pub(super) fn scalar_row_read(&self, list: Ty, view: Option<[u8; 2]>, ops: &mut Vec<Op>) {
        let operation = match view {
            // `uncache` relies on this exact sequence.
            Some([length, rows]) => {
                ops.extend([Op::LoadLocal(length), Op::LoadLocal(rows)]);
                CollectionOp::ListScalarGetView(list)
            }
            None => CollectionOp::ListScalarGetRef(list),
        };
        ops.push(Op::Collection(operation));
    }

    /// Writes a scalar row with the exclusive list reference, index and value on
    /// the stack, through the loop's cached `view` when there is one.
    pub(super) fn scalar_row_write(&self, list: Ty, view: Option<[u8; 2]>, ops: &mut Vec<Op>) {
        let operation = match view {
            Some([length, rows]) => {
                ops.extend([Op::LoadLocal(length), Op::LoadLocal(rows)]);
                CollectionOp::ListScalarSetView(list)
            }
            None => CollectionOp::ListScalarSetRef(list),
        };
        ops.push(Op::Collection(operation));
        ops.push(Op::Drop);
    }
}

pub(super) fn increment(index: u8, ops: &mut Vec<Op>) {
    ops.extend([
        Op::LoadLocal(index),
        Op::PushInt(Value::I64(1)),
        Op::Add,
        Op::StoreLocal(index),
    ]);
}

/// The variant tag a `Result`/`Option` predicate named `name` tests for.
/// `Result` stores `Ok` first; `Option` stores `Nothing` first.
fn presence_tag(ty: &Ty, name: &str) -> Option<i64> {
    let Ty::Enum(t) = ty else { return None };
    match name {
        "is_ok" if t.is_result() => Some(0),
        "is_err" if t.is_result() => Some(1),
        "is_none" if t.is_option() => Some(0),
        "is_some" if t.is_option() => Some(1),
        _ => None,
    }
}

/// The receiver a mutating collection method needs, for the error reported
/// when it is called on a temporary or immutable value.
fn receiver_requirement(name: &str, ty: &Ty) -> Option<&'static str> {
    Some(match name {
        "pop" => "a mutable list, dictionary, or set binding or class field",
        "discard" | "intersection_update" | "difference_update" => {
            "a mutable set binding or class field"
        }
        "reverse" | "extend" => "a mutable list binding or class field",
        // Of the collections, only lists have these methods.
        "sort" | "sort_by_key" | "sort_stable_by_key" | "sort_by_cached_key" | "swap"
            if matches!(ty, Ty::List(_)) =>
        {
            "a mutable list binding or class field"
        }
        "update" => "a mutable dictionary or set binding or class field",
        "get_or_insert" | "get_or_insert_bytes" | "get_or_insert_with"
            if matches!(ty, Ty::Dict(..)) =>
        {
            "a mutable dictionary binding or class field"
        }
        "get_mut" if matches!(ty, Ty::Dict(..) | Ty::List(_)) => {
            "a mutable list or dictionary binding or class field"
        }
        // The result lends the receiver's storage, so a temporary would be
        // released while the reference is live.
        "get_ref" if matches!(ty, Ty::Dict(..) | Ty::List(_)) => {
            "a list or dictionary binding or class field"
        }
        "clear" => "a mutable list, dictionary, or set binding or class field",
        _ => return None,
    })
}

/// Why `str.repr` rejects a value of type `source`, as the diagnostic it
/// reports, judged from the type alone. Formatting methods with the wrong
/// signature are reported later, while the formatting is lowered.
pub(super) fn repr_rejection(source: &Ty) -> Option<String> {
    if source.dictionary_view() {
        return Some("dictionary key views cannot be formatted; materialise keys_snapshot(), into_keys(), or to_set()".into());
    }
    // A view formats as its rows do, like the reference it is.
    if source.restricted_storage()
        && !matches!(source, Ty::View(..))
        && (source.carried_reference().is_none() || source.format_blocker().is_some())
    {
        return Some(
            source
                .format_blocker()
                .map_or("generators cannot be formatted".into(), |b| {
                    b.message(source)
                }),
        );
    }
    if source.facts().shared {
        return Some(super::shared::FORMAT.into());
    }
    if source.facts().atomic && super::mutex::holds_mutex(source) {
        return Some(super::mutex::FORMAT.into());
    }
    if source.facts().atomic {
        return Some("atomics cannot be formatted; format a value read with load()".into());
    }
    if source.recursive_data() {
        return Some(
            "automatic formatting is not supported for recursive data; format selected fields"
                .into(),
        );
    }
    None
}

/// What `expr_hinted` lowers once `hinted_form` has returned.
enum Hinted<'e> {
    Done(Type),
    /// A suite recurses after the dispatch frame has returned.
    Block(&'e [Stmt], Type),
    /// Lowered without the expected type.
    Expr,
    /// A group, lowered as its content.
    Expected(&'e Expr, Type),
    /// An arithmetic operator lowered at this numeric type.
    Arithmetic(Ty),
}

impl Lower<'_> {
    fn array_literal(
        &mut self,
        ty: Ty,
        entries: &[(Expr, Option<Expr>)],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let Ty::Array(element, count) = &ty else {
            unreachable!()
        };
        if entries.len() != *count {
            return Err(at.error(format!(
                "array requires {count} elements, got {}",
                entries.len()
            )));
        }
        let owner = self.slot(ty.clone(), at)?;
        ops.extend([
            Op::Collection(CollectionOp::ArrayNew(ty.clone())),
            Op::StoreLocal(owner),
        ]);
        self.expression_temps.push(owner);
        for (i, (entry, _)) in entries.iter().enumerate() {
            let actual = self.expr_expected(entry, Some((**element).clone()), ops)?;
            self.same(actual, Some((**element).clone()), &entry.at)?;
            ops.extend([
                Op::BorrowLocal(owner, true),
                Op::PushInt(crate::value::Value::I64(i as i64)),
                Op::Collection(CollectionOp::ElementRef(ty.clone(), true)),
                Op::FillRef((**element).clone()),
            ]);
        }
        ops.push(Op::MoveLocal(owner));
        Ok(ty)
    }
}

impl Lower<'_> {
    fn array_factory(
        &mut self,
        ty: Ty,
        name: &str,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let Ty::Array(element, count) = &ty else {
            unreachable!()
        };
        if !matches!(name, "filled" | "from_fn" | "try_from_fn") {
            return Err(at.error(
                "array constructors are filled(value), from_fn(factory), and try_from_fn(factory)",
            ));
        }
        let [arg] = args else {
            return Err(at.error(format!("array.{name} requires one argument")));
        };
        let (argument, argument_ty) = if name == "filled" {
            if element.affine() {
                return Err(arg.at.error(
                    "array.filled requires a copyable element type; use from_fn for owned elements",
                ));
            }
            let actual = self.owned_argument(arg, Some((**element).clone()), ops)?;
            self.same(actual, Some((**element).clone()), &arg.at)?;
            (None, (**element).clone())
        } else {
            let argument_ty = self.value(arg, ops)?;
            let mut callback = &argument_ty;
            while let Ty::Ref(inner, _) = callback {
                callback = inner;
            }
            if matches!(callback,Ty::Closure(c) if c.once)
                || matches!(callback, Ty::BoxedCallable(_, crate::op::BoxedMode::Once))
            {
                return Err(arg.at.error("array factories require a reusable callback"));
            }
            (Some(arg.clone()), argument_ty)
        };
        let argument_slot = self.slot(argument_ty.clone(), at)?;
        ops.push(Op::StoreLocal(argument_slot));
        self.expression_temps.push(argument_slot);
        let argument_name = format!("<array factory {argument_slot}>");
        self.bind(
            argument_name.clone(),
            Local {
                slot: argument_slot,
                ty: argument_ty,
                mutable: true,
            },
        );
        let index = self.slot(Ty::I64, at)?;
        let index_name = format!("<array index {index}>");
        self.bind(
            index_name.clone(),
            Local {
                slot: index,
                ty: Ty::I64,
                mutable: true,
            },
        );
        ops.extend([Op::PushInt(Value::I64(0)), Op::StoreLocal(index)]);
        let owner = self.slot(ty.clone(), at)?;
        ops.extend([
            Op::Collection(CollectionOp::ArrayNew(ty.clone())),
            Op::StoreLocal(owner),
        ]);
        self.expression_temps.push(owner);
        let mut body = vec![];
        let mut failed = None;
        let mut output_ty = ty.clone();
        if argument.is_some() {
            let actual = self.call_value(
                &Expr {
                    at: at.clone(),
                    kind: Expression::Name(argument_name.clone()),
                },
                &[Expr {
                    at: at.clone(),
                    kind: Expression::Name(index_name.clone()),
                }],
                &mut body,
            )?;
            if name == "try_from_fn" {
                let Some(Ty::Enum(result)) = actual else {
                    return Err(arg
                        .at
                        .error("array.try_from_fn requires a callback returning Result[T, E]"));
                };
                if !result.is_result() {
                    return Err(arg
                        .at
                        .error("array.try_from_fn requires a callback returning Result[T, E]"));
                }
                let fields = &result.get().variants;
                self.same(
                    Some(fields[0].fields[0].clone()),
                    Some((**element).clone()),
                    at,
                )?;
                let error = fields[1].fields[0].clone();
                output_ty = crate::sum::result(ty.clone(), error.clone());
                let Ty::Enum(option) = crate::sum::option(error.clone()) else {
                    unreachable!()
                };
                let failure = self.slot(Ty::Enum(option.clone()), at)?;
                let pending = self.slot(Ty::Enum(result.clone()), at)?;
                self.expression_temps.extend([failure, pending]);
                ops.extend([
                    Op::Enum(crate::sum::EnumOp::New(option.clone(), 0)),
                    Op::StoreLocal(failure),
                ]);
                body.extend([
                    Op::StoreLocal(pending),
                    Op::LoadLocal(pending),
                    Op::Enum(crate::sum::EnumOp::Tag(result.clone())),
                    Op::PushInt(Value::I64(1)),
                    Op::Eq,
                    branch(
                        vec![
                            Op::MoveLocal(pending),
                            Op::Enum(crate::sum::EnumOp::Take(result.clone(), 1, 0)),
                            Op::Enum(crate::sum::EnumOp::New(option.clone(), 1)),
                            Op::StoreLocal(failure),
                            Op::Break,
                        ],
                        vec![],
                    ),
                    Op::MoveLocal(pending),
                    Op::Enum(crate::sum::EnumOp::Take(result.clone(), 0, 0)),
                ]);
                failed = Some((failure, option));
            } else {
                let actual = self.stored(actual, &mut body);
                self.same(Some(actual), Some((**element).clone()), at)?;
            }
        } else {
            body.push(Op::LoadLocal(argument_slot));
        }
        body.extend([
            Op::BorrowLocal(owner, true),
            Op::LoadLocal(index),
            Op::Collection(CollectionOp::ElementRef(ty.clone(), true)),
            Op::FillRef((**element).clone()),
            Op::LoadLocal(index),
            Op::PushInt(Value::I64(1)),
            Op::Add,
            Op::StoreLocal(index),
        ]);
        ops.push(Op::Loop {
            condition: vec![
                Op::LoadLocal(index),
                Op::PushInt(Value::I64(*count as i64)),
                Op::Lt,
            ]
            .into(),
            body: body.into(),
        });
        if let Some((failure, option)) = failed {
            let Ty::Enum(output) = &output_ty else {
                unreachable!()
            };
            ops.extend([
                Op::LoadLocal(failure),
                Op::Enum(crate::sum::EnumOp::Tag(option.clone())),
                Op::PushInt(Value::I64(1)),
                Op::Eq,
                branch(
                    vec![
                        Op::DropLocal(owner),
                        Op::MoveLocal(failure),
                        Op::Enum(crate::sum::EnumOp::Take(option, 1, 0)),
                        Op::Enum(crate::sum::EnumOp::New(output.clone(), 1)),
                    ],
                    vec![
                        Op::DropLocal(failure),
                        Op::MoveLocal(owner),
                        Op::Enum(crate::sum::EnumOp::New(output.clone(), 0)),
                    ],
                ),
            ]);
        } else {
            ops.push(Op::MoveLocal(owner));
        }
        self.names.remove(&argument_name);
        self.names.remove(&index_name);
        Ok(Some(output_ty))
    }
}

impl Lower<'_> {
    fn borrowed_array_iteration(
        &mut self,
        ty: Ty,
        mutable: bool,
        reverse: bool,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Iteration> {
        let Ty::Array(element, count) = &ty else {
            unreachable!()
        };
        let source = self.slot(Ty::Ref(Ty::arc(ty.clone()), mutable), at)?;
        let index = self.slot(Ty::I64, at)?;
        let target = self.slot(Ty::Ref(element.clone(), mutable), at)?;
        ops.extend([
            Op::StoreLocal(source),
            Op::PushInt(Value::I64(if reverse { *count as i64 } else { 0 })),
            Op::StoreLocal(index),
        ]);
        let mut body = vec![];
        let increment = vec![
            Op::LoadLocal(index),
            Op::PushInt(Value::I64(1)),
            Op::Integer(if reverse {
                IntegerOp::WrappingSub
            } else {
                IntegerOp::WrappingAdd
            }),
            Op::StoreLocal(index),
        ];
        if reverse {
            body.extend(increment.iter().cloned());
        }
        body.extend([
            Op::LoadLocal(source),
            Op::LoadLocal(index),
            Op::Collection(CollectionOp::ElementRef(ty.clone(), mutable)),
            Op::StoreLocal(target),
        ]);
        Ok(Iteration {
            counter: (!reverse).then_some(Enumeration::Cursor(index)),
            exact_len: Some(vec![Op::PushInt(Value::I64(*count as i64))]),
            cleanup: vec![],
            absent: vec![],
            condition: vec![
                Op::LoadLocal(index),
                Op::PushInt(Value::I64(if reverse { 0 } else { *count as i64 })),
                if reverse { Op::Gt } else { Op::Lt },
            ],
            body,
            step: if reverse { vec![] } else { increment },
            target,
        })
    }
}
