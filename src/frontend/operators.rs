//! Operator syntax resolves to ordinary direct calls, before built-in arithmetic.
//! A `@newtype` class without a selected hook forwards to its field's operator.
use super::*;
use crate::record::{ClassType, method};

fn binary(op: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match op {
        "+" => ("__add__", "__radd__", "__iadd__"),
        "-" => ("__sub__", "__rsub__", "__isub__"),
        "*" => ("__mul__", "__rmul__", "__imul__"),
        "/" => ("__truediv__", "__rtruediv__", "__itruediv__"),
        "//" => ("__floordiv__", "__rfloordiv__", "__ifloordiv__"),
        "%" => ("__mod__", "__rmod__", "__imod__"),
        "&" => ("__and__", "__rand__", "__iand__"),
        "|" => ("__or__", "__ror__", "__ior__"),
        "^" => ("__xor__", "__rxor__", "__ixor__"),
        "<<" => ("__lshift__", "__rlshift__", "__ilshift__"),
        ">>" => ("__rshift__", "__rrshift__", "__irshift__"),
        _ => return None,
    })
}

fn numeric_operand_type(op: &str, ty: &Ty) -> bool {
    match op {
        "+" | "-" | "*" => ty.is_numeric(),
        "/" => ty.is_float(),
        "//" | "%" => ty.is_int(),
        _ => IntegerOp::binary(op).is_some() && ty.is_int(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OperandMatch {
    None,
    WidenedContext,
    Context,
    Widen,
    Exact,
}

impl OperandMatch {
    /// Widening a constructor also widens its contextual element match.
    fn widened(self) -> Self {
        match self {
            Self::None => self,
            Self::Context | Self::WidenedContext => Self::WidenedContext,
            Self::Exact | Self::Widen => Self::Widen,
        }
    }
}

/// Ordering operators need a declared order: `__cmp__` or `@newtype`
/// forwarding.
fn ordering(op: &str) -> bool {
    matches!(op, "<" | "<=" | ">" | ">=")
}

fn unreferenced(ty: &Ty) -> &Ty {
    match ty {
        Ty::Ref(inner, _) => inner,
        other => other,
    }
}

/// What a declared type can add to accept `op`.
pub(super) fn operand_hint(op: &str, ty: &Ty) -> &'static str {
    let forwardable = matches!(ty, Ty::Class(class) if class
        .try_get()
        .is_some_and(|c| c.fields.len() == 1 && !c.forwards_operators));
    match ty {
        _ if ordering(op) && forwardable => {
            "; define `__cmp__` to order it, or annotate the one-field class `@newtype` to forward its field's operators"
        }
        Ty::Class(_) if ordering(op) => "; define `__cmp__` to order it",
        Ty::Enum(t) if ordering(op) && !t.tuple() && !t.is_option() && !t.is_result() => {
            "; define `__cmp__` to order it"
        }
        _ if forwardable => {
            "; declare an operator hook, or annotate the one-field class `@newtype` to forward its field's operators"
        }
        _ => "",
    }
}

fn unary(op: &str) -> Option<&'static str> {
    match op {
        "+" => Some("__pos__"),
        "-" => Some("__neg__"),
        "~" => Some("__invert__"),
        _ => None,
    }
}

/// Hooks the compiler calls: lifecycle, context management and the operator
/// tables above.
fn known_hook(name: &str) -> bool {
    matches!(
        name,
        "__init__"
            | "__del__"
            | "__new__"
            | "__enter__"
            | "__exit__"
            | "__encode__"
            | "__decode__"
            | "__cmp__"
    ) || ["+", "-", "~"]
        .into_iter()
        .any(|op| unary(op) == Some(name))
        || overloadable(name)
}

/// Binary hooks are distinguished by the type of the other operand. Keep the
/// first spelling for existing symbols and give subsequent bodies distinct
/// internal names before module visibility and generic specialization run.
pub(super) fn overloadable(name: &str) -> bool {
    name.starts_with("__")
        && ["+", "-", "*", "/", "//", "%", "&", "|", "^", "<<", ">>"]
            .into_iter()
            .filter_map(binary)
            .any(|(a, b, c)| [a, b, c].contains(&name))
}

pub(super) fn source_hook(name: &str) -> &str {
    name.split_once('$')
        .filter(|(hook, _)| overloadable(hook))
        .map_or(name, |(hook, _)| hook)
}

pub(super) fn members(hook: &str) -> impl Iterator<Item = String> + '_ {
    std::iter::once(hook.to_owned()).chain((1..).map(move |index| format!("{hook}${index}")))
}

pub(super) fn name_overload(f: &mut Function, earlier: &[Function]) {
    if overloadable(&f.name) {
        let count = earlier
            .iter()
            .filter(|m| source_hook(&m.name) == f.name)
            .count();
        if count > 0 {
            f.name = format!("{}${count}", f.name);
        }
    }
}

pub(super) fn validate_overloads(methods: &[Function], aliases: &TypeAliases) -> Result<()> {
    for (i, f) in methods
        .iter()
        .enumerate()
        .filter(|(_, f)| f.name.contains('$'))
    {
        let hook = source_hook(&f.name);
        let Some((_, operand)) = f.inputs.get(1) else {
            continue;
        };
        let ty = operand.resolve(aliases)?;
        for other in methods[..i].iter().filter(|m| source_hook(&m.name) == hook) {
            if let Some((_, prev)) = other.inputs.get(1)
                && prev.resolve(aliases)? == ty
            {
                return Err(f.at.error(format!(
                    "duplicate operand type for `{hook}`; overloads must differ in operand type"
                )));
            }
        }
    }
    Ok(())
}

/// Every other `__name__` method is rejected: Plenty would never call it, and
/// reserving the pattern keeps the names free for later hooks. Python's
/// comparison and hashing hooks get their own message; B37 (`__cmp__`), B74
/// (user-defined keys) replace this for the hooks they admit.
/// See book/src/design/language/04-expressions/operators.md#reserved-method-names.
pub(super) fn reject_unsupported_hook(f: &Function) -> Result<()> {
    let name = source_hook(&f.name);
    if name.len() <= 4 || !name.starts_with("__") || !name.ends_with("__") || known_hook(name) {
        return Ok(());
    }
    let comparison = match name {
        "__eq__" | "__ne__" | "__lt__" | "__le__" | "__gt__" | "__ge__" => {
            return Err(f.at.error(format!(
                "`{name}` is not supported: one hook, `def __cmp__(self, other: &T) -> Order`, defines all six comparison operators and sorting. See \"Equality, ordering and hashing\" in the operators reference"
            )));
        }
        "__hash__" | "__key__" => Some("dictionary keys and set elements hash structurally"),
        _ => None,
    };
    if let Some(rule) = comparison {
        return Err(f.at.error(format!(
            "`{name}` is not supported: {rule} and never call methods; rename the method if it is not meant as a hook. See \"Equality, ordering and hashing\" in the operators reference"
        )));
    }
    let advice = match name {
        "__str__" | "__repr__" | "__format__" => {
            "`print`, `str.repr` and f-strings call `display` and `debug` methods; define those instead (see std.fmt)"
        }
        "__pow__" | "__rpow__" | "__ipow__" => {
            "there is no `**` operator; define a `pow` method and call `base.pow(exponent)`"
        }
        "__iter__" | "__next__" => {
            "`for` never calls user methods; write a generator method that yields the elements and iterate over its result"
        }
        "__len__" => {
            "`len()` calls an ordinary shared `len` method returning i64; define `len` instead of `__len__`"
        }
        "__contains__" => {
            "`in` calls a shared `contains` method returning bool; define `contains` instead of `__contains__`"
        }
        "__bool__" => {
            "conditions require a `bool`; define a predicate method such as `is_empty` and call it"
        }
        "__getitem__" | "__setitem__" | "__delitem__" => {
            "indexing never calls user methods; define named methods such as `get` and `set`"
        }
        _ => "Plenty never calls it",
    };
    Err(f.at.error(format!(
        "`{name}` is not supported: {advice}. Method names of the form `__name__` are reserved for the hooks Plenty calls; rename the method. See \"Reserved method names\" in the operators reference"
    )))
}

/// `__cmp__` has one exact signature, so every caller, including the native
/// sort, can call it without inspecting it.
fn validate_comparison(f: &Function, aliases: &TypeAliases) -> Result<()> {
    let shared = |index: usize| -> Result<Option<Ty>> {
        Ok(match f.inputs.get(index) {
            Some((_, input)) => match input.resolve(aliases)? {
                Some(Ty::Ref(ty, false)) => Some((*ty).clone()),
                _ => None,
            },
            None => None,
        })
    };
    let valid = f.type_params.is_empty()
        && f.defaults.iter().all(Option::is_none)
        && f.inputs.len() == 2
        && !generators::yields(&f.body)
        && shared(0)?.is_some()
        && shared(0)? == shared(1)?
        && matches!(f.output.resolve(aliases)?, Some(Ty::Enum(t)) if *t.name == *crate::ordering::ORDER);
    if !valid {
        return Err(f.at.error(
            "`__cmp__` must be `def __cmp__(self, other: &T) -> Order`, where `T` is the type that declares it",
        ));
    }
    Ok(())
}

pub(super) fn validate(f: &Function, aliases: &TypeAliases) -> Result<()> {
    reject_unsupported_hook(f)?;
    let name = source_hook(&f.name);
    if name == crate::ordering::HOOK {
        return validate_comparison(f, aliases);
    }
    let unary = ["+", "-", "~"]
        .into_iter()
        .any(|op| unary(op) == Some(name));
    let binary = ["+", "-", "*", "/", "//", "%", "&", "|", "^", "<<", ">>"]
        .into_iter()
        .filter_map(binary)
        .find(|(a, b, c)| [*a, *b, *c].contains(&name));
    if !unary && binary.is_none() {
        return Ok(());
    }
    let inplace = binary.is_some_and(|(_, _, inplace)| inplace == name);
    if !f.type_params.is_empty()
        || f.defaults.iter().any(Option::is_some)
        || generators::yields(&f.body)
    {
        return Err(f
            .at
            .error("operator hooks cannot have method type parameters, defaults, or yield"));
    }
    if f.inputs.len() != if unary { 1 } else { 2 } {
        return Err(f
            .at
            .error("operator hook requires self and exactly its operator's operands"));
    }
    let receiver = f.inputs[0].1.resolve(aliases)?;
    if !matches!(receiver, Some(Ty::Ref(_, mutable)) if mutable == inplace) {
        return Err(f.at.error(if inplace {
            "in-place operator hook requires self: &mut Class (or Enum)"
        } else {
            "value-producing operator hook requires shared self"
        }));
    }
    if !unary {
        let other = f.inputs[1].1.resolve(aliases)?;
        if !matches!(&other, Some(Ty::Ref(_, false)))
            && other
                .as_ref()
                .is_none_or(|ty| ty.affine() || matches!(ty, Ty::Ref(..)))
        {
            return Err(f
                .at
                .error("operator operand must be a shared reference or a copyable value"));
        }
    }
    let output = f.output.resolve(aliases)?;
    if inplace {
        if output.is_some() {
            return Err(f.at.error("in-place operator hook must return (); use an explicit method call for fallible updates"));
        }
    } else if output.is_none() || matches!(output, Some(Ty::Ref(..))) {
        return Err(f.at.error("value-producing operator hook must return an owned value (possibly Result), not () or a reference"));
    }
    Ok(())
}

/// `__cmp__` borrows its operands. Where both were just read through
/// references, drop the reads and compare the references: a list element then
/// stays in its row. Returns the operand type the comparison takes.
fn lend_operands(ty: &Ty, left: &mut Vec<Op>, right: &mut Vec<Op>) -> Ty {
    let read = |ops: &[Op]| matches!(ops.last(), Some(Op::ReadRef(read)) if read == ty);
    if ty.compare_hook().is_none() || !read(left) || !read(right) {
        return ty.clone();
    }
    let shared = Ty::Ref(Ty::arc(ty.clone()), false);
    for ops in [left, right] {
        ops.pop();
        // The reference that was read may be `&mut T`.
        ops.push(Op::Reborrow(shared.clone()));
    }
    shared
}

impl Lower<'_> {
    /// Lowers a left-associated `and`/`or` chain such as `a or b or c` by
    /// walking its left spine in a loop. Recursing per operand through
    /// `expr`, `observe` and their callers used about 77 KiB of debug-build
    /// stack per operand, so 45 operands overflowed a 2 MiB thread (issue
    /// #841). Each node still runs the checks and emits the ops that lowering
    /// it on its own would: an inner chain is a `bool` value with no loans.
    pub(super) fn logical(&mut self, e: &Expr, ops: &mut Vec<Op>) -> Result<Type> {
        self.forget_condition(e);
        let mut spine = Vec::new();
        let mut node = e;
        let (mut a, mut loans) = loop {
            let Expression::Binary(_, left, _) = &node.kind else {
                unreachable!("logical chains are binary nodes")
            };
            if let Some(result) = self.overloaded_binary(node, ops)? {
                if spine.is_empty() {
                    return Ok(result);
                }
                let ty = result.ok_or_else(|| node.at.error("expected a value, got ()"))?;
                break (ty, Vec::new());
            }
            spine.push(node);
            match &left.kind {
                Expression::Binary(inner, ..) if inner == "and" || inner == "or" => node = left,
                _ => break self.observe(left, ops)?,
            }
        };
        let mut result = None;
        for node in spine.into_iter().rev() {
            let Expression::Binary(op, left, right) = &node.kind else {
                unreachable!("logical chains are binary nodes")
            };
            let mut rhs = Vec::new();
            // The right operand runs only when `and`'s left one is true and
            // `or`'s is false, so it sees what that outcome proves.
            let saved = self.narrowed.clone();
            let facts = self.condition_facts(left, op == "and");
            self.narrow(&facts);
            let observed = self.observe_right(op, &a, right, &mut rhs);
            self.narrowed = saved;
            let (b, right_loans) = observed?;
            Self::end_reads(right_loans, &mut rhs);
            result = self.binary_values(
                node,
                (a, b),
                intervals::Operands::default(),
                rhs,
                std::mem::take(&mut loans),
                ops,
            )?;
            self.connectives.insert(intervals::node(&node.at));
            a = result
                .clone()
                .ok_or_else(|| node.at.error("expected a value, got ()"))?;
        }
        Ok(result)
    }

    /// Observes a binary operator's right operand, given the left's type.
    pub(super) fn observe_right(
        &mut self,
        op: &str,
        a: &Ty,
        right: &Expr,
        rhs: &mut Vec<Op>,
    ) -> Result<(Ty, Vec<usize>)> {
        if a.is_numeric() {
            self.observe_expected(right, Some(a.clone()), rhs)
        } else if matches!(a, Ty::KeyView(_))
            && matches!(op, "==" | "!=")
            && list_display(right).is_none()
        {
            self.observe_expected(right, Some(Ty::Set(Ty::arc(a.element().unwrap()))), rhs)
        } else {
            self.observe(right, rhs)
        }
    }

    /// Checks and emits a non-overloaded binary operator over observed
    /// operands. It is separate from `expr` so the many locals here do not
    /// enlarge the frame of every recursive `expr` call.
    #[inline(never)]
    pub(super) fn binary_values(
        &mut self,
        e: &Expr,
        (a, b): (Ty, Ty),
        operands: intervals::Operands,
        rhs: Vec<Op>,
        loans: Vec<usize>,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let Expression::Binary(op, left, right) = &e.kind else {
            unreachable!("binary_values lowers binary nodes")
        };
        if matches!(op.as_str(), "==" | "!=")
            && (matches!(a, Ty::KeyView(_)) || matches!(b, Ty::KeyView(_)))
        {
            let key = match (&a, &b) {
                (Ty::Set(key) | Ty::KeyView(key), Ty::Set(other) | Ty::KeyView(other))
                    if key == other =>
                {
                    key
                }
                _ => {
                    return Err(e.at.error(
                        "KeyView equality requires a set or KeyView with the same key type",
                    ));
                }
            };
            Self::check_equality_opt_out(key, key.facts(), &e.at)?;
            ops.extend(rhs);
            ops.push(Op::Collection(CollectionOp::key_set_relation(
                a,
                b,
                crate::collection_opcodes::KEY_VIEW_EQUAL,
            )));
            Self::end_reads(loans, ops);
            if op == "!=" {
                ops.push(Op::Not);
            }
            return Ok(Some(Ty::Bool));
        }
        if matches!(a, Ty::KeyView(_)) || matches!(b, Ty::KeyView(_)) {
            return Err(e.at.error(format!("KeyView does not support binary operator `{op}`; use ==/!= for set equality or the set relationship/algebra methods")));
        }
        if matches!(a, Ty::View(..)) || matches!(b, Ty::View(..)) {
            return self.view_equality(op, (a, b), rhs, loans, &e.at, ops);
        }
        if a.restricted_storage() && a.compare_hook().is_none() && !a.is_view_list() {
            if matches!(a, Ty::Closure(_)) {
                return Err(e.at.error("closures do not support binary operators"));
            }
            return Err(e.at.error("generators do not support binary operators"));
        }
        if a.is_numeric() && b.is_numeric() && a != b {
            return Err(mixed_numeric(left, &a, right, &b));
        }
        if op == "*" {
            match (&a, &b) {
                (Ty::List(_), other) if other.is_int() => {
                    return Err(left.at.error(LIST_REPETITION));
                }
                (other, Ty::List(_)) if other.is_int() => {
                    return Err(right.at.error(LIST_REPETITION));
                }
                (Ty::Str, other) if other.is_int() => {
                    return Err(left.at.error(STR_REPETITION));
                }
                (other, Ty::Str) if other.is_int() => {
                    return Err(right.at.error(STR_REPETITION));
                }
                _ => {}
            }
        }
        self.same(Some(b.clone()), Some(a.clone()), &e.at)?;
        if matches!(op.as_str(), "==" | "!=") {
            let facts = a.equality_facts();
            Self::check_equality_opt_out(&a, facts, &e.at)?;
            if facts.closure {
                return Err(e
                    .at
                    .error("values containing closures do not support equality"));
            }
            if facts.concurrent_handle {
                return Err(e
                    .at
                    .error("values containing channel endpoints, executors, or futures do not support equality"));
            }
            if facts.shared {
                return Err(e.at.error(shared::EQUALITY));
            }
            if facts.atomic {
                if mutex::holds_mutex(&a) {
                    return Err(e.at.error(
                        "values containing mutexes do not support equality; compare values read inside `with mutex.lock() as value:`",
                    ));
                }
                return Err(e.at.error(
                    "values containing atomics do not support equality; compare values read with load()",
                ));
            }
            if facts.recursive {
                return Err(e.at.error(
                    "automatic equality is not supported for recursive data; compare fields explicitly",
                ));
            }
        }
        Ok(if op == "and" || op == "or" {
            self.same(Some(a.clone()), Some(Ty::Bool), &e.at)?;
            let constant = vec![Op::PushBool(op == "or")];
            let (yes, no) = if op == "and" {
                (rhs, constant)
            } else {
                (constant, rhs)
            };
            ops.push(branch(yes, no));
            Self::end_reads(loans, ops);
            Some(Ty::Bool)
        } else {
            if !a.is_numeric()
                && !(matches!(op.as_str(), "==" | "!=")
                    || (a == Ty::Str && op == "+")
                    || (a.is_orderable() && is_comparison(op)))
            {
                return Err(self.value_demand_error(
                    &e.at,
                    e,
                    format!(
                        "operator `{op}` does not accept {}{}",
                        type_name(Some(a.clone())),
                        operators::operand_hint(op, &a)
                    ),
                    crate::ownership::Demand::Operator(op.clone(), a.clone()),
                    false,
                ));
            }
            if op == "/" && !a.is_float() {
                return Err(e
                    .at
                    .error("use `//` for integer division; `/` requires floats"));
            }
            if matches!(op.as_str(), "//" | "%") && a.is_float() {
                return Err(e
                    .at
                    .error("floor division and modulo currently require integers"));
            }
            let mut rhs = rhs;
            let compared = lend_operands(&a, ops, &mut rhs);
            ops.extend(rhs);
            if let Some(kind) = IntegerOp::binary(op) {
                if !a.is_int() {
                    return Err(e.at.error("bitwise operations require integers"));
                }
                let outcome = self.outcome(op, &a, operands);
                self.block_errors(op, &a, Some(right), &e.at)?;
                if matches!(kind, IntegerOp::ShiftLeft | IntegerOp::ShiftRight) {
                    self.shift_operation(kind, &a, right, outcome, &e.at, ops)?;
                } else {
                    ops.push(Op::Integer(kind));
                }
                self.note_outcome(operands.node, &a, outcome);
                Self::end_reads(loans, ops);
                return Ok(Some(a));
            }
            if op == "+" && a == Ty::Str {
                let result = crate::sum::result(Ty::Str, crate::sum::alloc_error());
                self.emit_factory(CollectionOp::TextTryConcat, &result, &e.at, ops)?;
                Self::end_reads(loans, ops);
                return Ok(Some(result));
            }
            self.mark_arithmetic(op, &a, &e.at, ops);
            let outcome = self.outcome(op, &a, operands);
            self.block_errors(op, &a, Some(right), &e.at)?;
            if self.proved_arithmetic(op, &a, outcome, ops) {
                self.note_outcome(operands.node, &a, outcome);
                Self::end_reads(loans, ops);
                return Ok(Some(a));
            }
            let proof = self.divisor_proof(op, &a, operands);
            if a.is_int()
                && let Some(operation) = crate::numeric::Checked::named(op, proof)
                && self.checked_arith(operation, &a, &e.at, ops)?
            {
                Self::end_reads(loans, ops);
                return Ok(Some(a));
            }
            if !is_comparison(op) {
                self.note_outcome(operands.node, &a, outcome);
            }
            let operation = match op.as_str() {
                "+" => Op::Add,
                "-" => Op::Sub,
                "*" => Op::Mul,
                "/" => Op::Div,
                "//" => Op::FloorDiv(proof),
                "%" => Op::Modulo(proof),
                "==" => Op::Eq,
                "!=" => Op::Ne,
                "<" => Op::Lt,
                ">" => Op::Gt,
                "<=" => Op::Le,
                ">=" => Op::Ge,
                _ => unreachable!(),
            };
            ops.push(match crate::collection::Relation::named(op) {
                Some(relation) if a.facts().user_order => {
                    Op::Collection(CollectionOp::Relate(compared, relation))
                }
                _ => operation,
            });
            Self::end_reads(loans, ops);
            if is_comparison(op) {
                Some(Ty::Bool)
            } else {
                Some(a.clone())
            }
        })
    }

    /// Borrows both operands of a comparison that has a list element on
    /// either side and calls a `__cmp__`, so that the element is compared in
    /// its row. `None` leaves the operands to be observed as values, which
    /// includes every index that could run user code between the two borrows.
    #[inline(never)]
    pub(super) fn lend_elements(
        &mut self,
        left: &Expr,
        right: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Option<(Ty, Vec<usize>)>> {
        let element = |e: &Expr| {
            matches!(&ungroup(e).kind, Expression::Index(base, _)
                if matches!(self.place_type(base).map(Ty::referent_or_self),
                    Some(Ty::List(_) | Ty::View(..))))
        };
        let lendable = |e: &Expr| {
            element(e)
                || matches!(
                    ungroup(e).kind,
                    Expression::Name(_) | Expression::Member(..)
                )
        };
        if !(element(left) || element(right)) || !lendable(left) || !lendable(right) {
            return Ok(None);
        }
        let Some(ty) = self.place_type(left) else {
            return Ok(None);
        };
        if ty.compare_hook().is_none()
            || self.place_type(right).as_ref() != Some(&ty)
            || self.computed_indices(left)
            || self.computed_indices(right)
        {
            return Ok(None);
        }
        let (a, first) = self.borrow(left, false, ops)?;
        let (_, second) = self.borrow(right, false, ops)?;
        Ok(Some((a, vec![first, second])))
    }

    /// `a.compare(&b)`: the total sorting order of two values of one type, as
    /// `Order`. `None` leaves the call to a method the type itself declares.
    #[inline(never)]
    pub(super) fn compare_method(
        &mut self,
        base: &Expr,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Option<Type>> {
        let Some(hint) = self
            .operator_hint(base)
            .or_else(|| self.standalone_operand_type(base))
        else {
            return Ok(None);
        };
        let ty = super::classes::unbox(unreferenced(&hint).clone());
        if self.is_view(base) || self.is_text_view(base) || !ty.is_orderable() {
            return Ok(None);
        }
        let [other] = args else {
            return Err(base
                .at
                .error("`compare` takes one value, as `a.compare(&b)`"));
        };
        let other = match &ungroup(other).kind {
            Expression::Unary(op, inner) if op == "&" => &**inner,
            _ => other,
        };
        let (compared, loans) = if let Some(lent) = self.lend_elements(base, other, ops)? {
            lent
        } else {
            let (actual, mut loans) = self.observe(base, ops)?;
            self.unbox_to(actual, &ty, ops);
            let mut rhs = Vec::new();
            let (actual, other_loans) = self.observe_right("compare", &ty, other, &mut rhs)?;
            loans.extend(other_loans);
            let content = super::classes::unbox(actual.clone().referent_or_self());
            self.unbox_to(actual, &content, &mut rhs);
            self.same(Some(content), Some(ty.clone()), &other.at)?;
            let compared = lend_operands(&ty, ops, &mut rhs);
            ops.extend(rhs);
            (compared, loans)
        };
        ops.push(Op::Collection(CollectionOp::OrderCompare(compared)));
        Self::end_reads(loans, ops);
        let Some(Ty::Enum(order)) = self.aliases.data.lookup(crate::ordering::ORDER) else {
            return Err(base.at.error("`compare` requires std.order"));
        };
        ops.push(Op::Enum(crate::sum::EnumOp::Ordered(order.clone())));
        Ok(Some(Some(Ty::Enum(order))))
    }

    // Hints avoid materializing operands solely for dispatch. An unknown result
    // is evaluated once and lent below; hints never decide whether code is legal.
    pub(super) fn operator_hint(&self, e: &Expr) -> Type {
        if let Some(ty) = self.place_type(e) {
            return Some(ty);
        }
        match &ungroup(e).kind {
            Expression::Call(name, _)
                if name == "len"
                    && !self.names.contains_key(name)
                    && !self.sigs.contains_key(name)
                    && !self.generics.templates.contains_key(name)
                    && !self.aliases.contains_key(name) =>
            {
                Some(Ty::I64)
            }
            Expression::Method(base, name, args, _)
                if self.collection_len_method(base, name, args) =>
            {
                Some(Ty::I64)
            }
            Expression::Call(name, args)
                if name == "range"
                    && !self.names.contains_key(name)
                    && !self.sigs.contains_key(name)
                    && !self.generics.templates.contains_key(name) =>
            {
                Some(Ty::Range(Ty::arc(self.range_element_type(args))))
            }
            Expression::Text(_) => Some(Ty::Str),
            Expression::Bytes(_) => Some(Ty::ByteStr),
            Expression::Bool(_) => Some(Ty::Bool),
            Expression::Decimal(_) => self.aliases.data.lookup(crate::record::DECIMAL_CLASS),
            Expression::Number(n) => self.number(n, false, &e.at, &mut Vec::new()).ok(),
            Expression::Unary(op, inner) if op == "&" || op == "&mut" => self.operator_hint(inner),
            Expression::Unary(op, inner)
                if op == "-" && matches!(ungroup(inner).kind, Expression::Number(_)) =>
            {
                let Expression::Number(n) = &ungroup(inner).kind else {
                    unreachable!()
                };
                self.number(n, true, &e.at, &mut Vec::new()).ok()
            }
            // Use the constructor's return type, including initializer errors.
            Expression::Constructor(t, _) => t
                .resolve(self.aliases)
                .ok()
                .flatten()
                .and_then(|ty| self.constructor_output_hint(ty)),
            Expression::Try(inner) => match self.operator_hint(inner)? {
                Ty::Enum(t) if t.is_result() || t.is_option() => t.get().variants
                    [usize::from(t.is_option())]
                .fields
                .first()
                .cloned(),
                _ => None,
            },
            Expression::Method(base, name, args, _) => {
                let ty = self.operator_hint(base)?;
                if overloadable(name)
                    && let Some(owner) = classes::method_owner(&ty)
                    && let [arg] = args.as_slice()
                {
                    let operand = match &arg.kind {
                        Expression::NamedArgument(_, value) => value,
                        _ => arg,
                    };
                    let member = self
                        .matching_hook(owner, name, operand, self.operator_hint(operand).as_ref())
                        .ok()??;
                    return self.direct_output_hint(&method(owner, &member));
                }
                if let Some(owner) = classes::method_owner(&ty)
                    && let Some(output) = self.direct_output_hint(&method(owner, name))
                {
                    return Some(output);
                }
                self.expression_type_hint(e)
                    .or_else(|| self.numeric_builtin_hint(e))
            }
            Expression::Unary(op, inner) if unary(op).is_some() => {
                let ty = self.operator_hint(inner)?;
                if let Some(owner) = classes::method_owner(&ty) {
                    self.direct_output_hint(&method(owner, unary(op)?))
                } else {
                    Some(ty)
                }
            }
            // Always `bool` when legal; not recursing keeps hints for long
            // chains constant-time and shallow (issue #841).
            Expression::Binary(op, ..) if op == "and" || op == "or" => Some(Ty::Bool),
            Expression::Binary(op, left, right) => self.binary_evidence(op, left, right).0,
            _ => self
                .expression_type_hint(e)
                .or_else(|| self.numeric_builtin_hint(e))
                .map(|ty| match ty {
                    Ty::Ref(inner, _) => (*inner).clone(),
                    other => other,
                }),
        }
    }

    /// Compute the standalone result and the fixed numeric evidence together.
    /// Unsuffixed literals have a standalone type but can take context from
    /// either operand. Visit a nested arithmetic expression only once.
    pub(super) fn binary_evidence(&self, op: &str, left: &Expr, right: &Expr) -> (Type, Type) {
        let evidence = |expr: &Expr| {
            if let Expression::Binary(op, a, b) = &ungroup(expr).kind
                && binary(op).is_some()
            {
                return self.binary_evidence(op, a, b);
            }
            let natural = self.operator_hint(expr);
            let fixed = natural
                .as_ref()
                .filter(|ty| ty.is_numeric())
                .and_then(|_| self.numeric_hint(expr));
            (natural, fixed)
        };
        let (a, fixed_a) = evidence(left);
        let (b, fixed_b) = evidence(right);
        let incompatible = fixed_a
            .as_ref()
            .zip(fixed_b.as_ref())
            .is_some_and(|(a, b)| a != b);
        let fixed = fixed_a.or(fixed_b);
        let (Some(a), Some(b)) = (a, b) else {
            return (None, fixed);
        };
        if let Some(output) = self.operator_output_hint_for_types(op, left, right, &a, &b) {
            let fixed = output.clone().filter(Ty::is_numeric);
            return (output, fixed);
        }
        let natural = if is_comparison(op) || matches!(op, "in" | "not in") {
            Some(Ty::Bool)
        } else if a == Ty::Str && b == Ty::Str && op == "+" {
            Some(crate::sum::result(Ty::Str, crate::sum::alloc_error()))
        } else if a.is_numeric() && b.is_numeric() {
            let ty = fixed.as_ref().unwrap_or(&a);
            let fits = |expr: &Expr, natural: &Ty| {
                natural == ty
                    || !nonzero::literal(expr)
                    || self.operand_match(expr, Some(natural), ty) != OperandMatch::None
            };
            (!incompatible
                && numeric_operand_type(op, ty)
                && (ty.is_float() || (!a.is_float() && !b.is_float()))
                && fits(left, &a)
                && fits(right, &b))
            .then(|| ty.clone())
        } else {
            None
        };
        (natural, fixed)
    }

    fn operator_symbol(&mut self, ty: &Ty, hook: &str, at: &Token) -> Result<Option<String>> {
        let Some(owner) = classes::method_owner(ty) else {
            return Ok(None);
        };
        self.sync_data()?;
        let callee = method(owner, hook);
        if !self.sigs.contains_key(&callee) {
            return Ok(None);
        }
        modules::check_member(self.access, owner, hook, at)?;
        Ok(Some(callee))
    }

    /// Evaluate a method receiver before an operand whose type is only known
    /// after lowering (for example an inferred generic call). Keep its place
    /// and reserve exclusive access just as an ordinary mutable method does.
    pub(super) fn hold_hook_receiver(
        &mut self,
        base: &Expr,
        mutable: bool,
        ops: &mut Vec<Op>,
    ) -> Result<(Expr, usize)> {
        let (reference, loan) = self.borrow(base, mutable, ops)?;
        let ty = self.unbox_reference(reference, ops);
        if mutable {
            self.reserve_receiver(loan, ops);
        }
        let slot = self.slot(ty.clone(), &base.at)?;
        ops.push(Op::StoreLocal(slot));
        self.bind_reference(slot, loan, false, ops);
        let name = format!("$receiver{slot}");
        self.bind(
            name.clone(),
            Local {
                slot,
                ty,
                mutable: false,
            },
        );
        Ok((
            Expr {
                at: base.at.clone(),
                kind: Expression::Name(name),
            },
            loan,
        ))
    }

    pub(super) fn named_operator_hook(
        &mut self,
        base: &Expr,
        owner: &str,
        name: &str,
        types: Option<&[TypeRef]>,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        self.sync_data()?;
        let [arg] = args else {
            return Err(base
                .at
                .error(format!("method `{name}` expects one operand")));
        };
        let (label, operand) = match &arg.kind {
            Expression::NamedArgument(label, value) => (Some(label), value.as_ref()),
            _ => (None, arg),
        };
        let actual = self.operator_hint(operand);
        let overloaded = self.sigs.contains_key(&method(owner, &format!("{name}$1")));
        let selected = self.matching_hook(owner, name, operand, actual.as_ref())?;
        if actual.is_none() && overloaded && selected.is_none() {
            let mutable = matches!(
                self.sigs[&method(owner, name)].inputs[0].1,
                Ty::Ref(_, true)
            );
            let (base, loan) = self.hold_hook_receiver(base, mutable, ops)?;
            let (held, read) = self.hold_operator_operand(operand, ops)?;
            let arg = if let Some(label) = label {
                Expr {
                    at: arg.at.clone(),
                    kind: Expression::NamedArgument(label.clone(), Box::new(held.clone())),
                }
            } else {
                held.clone()
            };
            let result = self.named_operator_hook(&base, owner, name, types, &[arg], ops);
            self.release_operator_operand(&held, read, ops);
            self.release_operator_operand(&base, Some(loan), ops);
            return result;
        }
        let member = match selected {
            Some(member) => member,
            None if !overloaded => name.to_owned(),
            None => {
                return Err(operand
                    .at
                    .error(format!("no matching overload for `{owner}.{name}`")));
            }
        };
        if let Some(label) = label
            && let Some(sig) = self.sigs.get(&method(owner, &member))
        {
            if sig.inputs[1].0 != *label {
                return Err(arg
                    .at
                    .error(format!("unknown named argument `{label}` for `{name}`")));
            }
            super::ide::named_argument(&arg.at, label, &method(owner, &member), 1);
        }
        self.dispatch_class_method(
            base,
            owner,
            (&member, types),
            std::slice::from_ref(operand),
            calls::CallSite::Operator,
            ops,
        )
    }

    /// Match collection displays against the same collection type that argument
    /// lowering supplies. A bare display returns Result, while `?` takes the
    /// successful collection. Empty displays need that type even for one hook.
    fn collection_operand_match(&self, expr: &Expr, expected: &Ty) -> Option<OperandMatch> {
        let inner = match &ungroup(expr).kind {
            Expression::Try(inner) => Some(ungroup(inner)),
            Expression::Method(inner, name, args, _) if name == "unwrap" && args.is_empty() => {
                Some(ungroup(inner))
            }
            _ => None,
        };
        let expr = inner.unwrap_or_else(|| ungroup(expr));
        let (kind, entries, clauses) = match &expr.kind {
            Expression::Collection {
                kind,
                entries,
                clauses,
                ..
            } => (*kind, entries.as_slice(), clauses.as_slice()),
            Expression::Call(name, args)
                if args.is_empty()
                    && !self.names.contains_key(name)
                    && matches!(name.as_str(), "list" | "dict" | "set") =>
            {
                (name.as_str(), &[][..], &[][..])
            }
            _ => return None,
        };
        let result_type;
        let mut widen_error = false;
        let array_literal = inner.is_none()
            && matches!(expected, Ty::Array(_, count)
            if kind == "list" && !entries.is_empty() && clauses.is_empty() && entries.len() == *count);
        let collection = if inner.is_some() || array_literal {
            expected
        } else {
            let Ty::Enum(result) = expected else {
                return None;
            };
            if !result.is_result() {
                return None;
            }
            result_type = result.get();
            let error = &result_type.variants[1].fields[0];
            let alloc_error = crate::sum::alloc_error();
            widen_error = error != &alloc_error;
            if widen_error && !result.discards_error() && !crate::sum::accepts(error, &alloc_error)
            {
                return None;
            }
            result_type.variants[0].fields.first()?
        };
        let (key, value) = match (kind, collection) {
            ("list", Ty::Array(t, _)) if array_literal => (t, None),
            ("list", Ty::List(t)) | ("set", Ty::Set(t)) => (t, None),
            ("dict", Ty::Dict(k, v)) => (k, Some(v)),
            _ => return None,
        };
        // A comprehension can constrain its element type anywhere in its
        // iterables, bindings, filters or entry. Check it as one argument.
        if !clauses.is_empty() {
            return Some(if widen_error {
                OperandMatch::WidenedContext
            } else {
                OperandMatch::Context
            });
        }
        let entry_rank =
            |expr: &Expr, ty: &Ty| self.operand_match(expr, self.operator_hint(expr).as_ref(), ty);
        let mut rank = if entries.is_empty() {
            OperandMatch::Context
        } else {
            OperandMatch::Exact
        };
        for (entry, field) in entries {
            rank = rank.min(entry_rank(entry, key));
            if let (Some(field), Some(value)) = (field, value) {
                rank = rank.min(entry_rank(field, value));
            }
        }
        Some(if widen_error {
            rank.widened()
        } else if array_literal {
            // A bare display has an inferred Result type; an array needs context.
            rank.min(OperandMatch::Context)
        } else {
            rank
        })
    }

    fn operand_match(&self, operand: &Expr, actual: Option<&Ty>, expected: &Ty) -> OperandMatch {
        if actual.map(unreferenced) == Some(expected) {
            return OperandMatch::Exact;
        }
        if let Ty::Enum(sum) = expected {
            if sum.anonymous()
                && let Ok(Some(member)) = self.anonymous_member_hint(operand, sum)
                && &member != expected
            {
                return self.operand_match(operand, actual, &member).widened();
            }
            if sum.tuple()
                && let Expression::Tuple(values) = &ungroup(operand).kind
            {
                let tuple = sum.get();
                let fields = &tuple.variants[0].fields;
                if fields.len() != values.len() {
                    return OperandMatch::None;
                }
                return values
                    .iter()
                    .zip(fields)
                    .fold(OperandMatch::Exact, |rank, (value, ty)| {
                        rank.min(self.operand_match(value, self.operator_hint(value).as_ref(), ty))
                    });
            }
        }
        if let Some(rank) = self.collection_operand_match(operand, expected) {
            return rank;
        }
        match &ungroup(operand).kind {
            Expression::Binary(op, left, right)
                if IntegerOp::binary(op).is_none()
                    && numeric_operand_type(op, expected)
                    && self.operator_output_hint(op, left, right).is_none() =>
            {
                let left = self.operand_match(left, self.operator_hint(left).as_ref(), expected);
                let right = self.operand_match(right, self.operator_hint(right).as_ref(), expected);
                return left.min(right);
            }
            Expression::Call(name, args)
                if name == "range"
                    && !self.names.contains_key(name)
                    && let Ty::Range(element) = expected
                    && (1..=3).contains(&args.len()) =>
            {
                return self.range_operand_match(args, element);
            }
            Expression::Name(name)
                if !self.names.contains_key(name)
                    && let Ty::Callable(signature) = expected
                    && let Some(template) = self.generics.templates.get(name)
                    && self.function_value_matches(template, signature, &operand.at) =>
            {
                return OperandMatch::Context;
            }
            Expression::Conditional { yes, no, .. } => {
                return self
                    .operand_match(yes, self.operator_hint(yes).as_ref(), expected)
                    .min(self.operand_match(no, self.operator_hint(no).as_ref(), expected));
            }
            Expression::Name(name)
                if actual.is_none()
                    && name == "Nothing"
                    && enums::prelude_owner(name, expected) =>
            {
                return OperandMatch::Context;
            }
            Expression::Call(name, args)
                if actual.is_none()
                    && enums::prelude_variant(name)
                    && enums::prelude_owner(name, expected) =>
            {
                if let Ty::Enum(sum) = expected
                    && let [arg] = args.as_slice()
                    && let Some(field) = sum
                        .get()
                        .variants
                        .iter()
                        .find(|v| v.name == *name)
                        .and_then(|v| v.fields.first())
                {
                    return self.operand_match(arg, self.operator_hint(arg).as_ref(), field);
                }
            }
            _ => {}
        }
        let literal = match &ungroup(operand).kind {
            Expression::Number(n) => Some((n, false)),
            Expression::Unary(op, inner) if op == "-" => match &ungroup(inner).kind {
                Expression::Number(n) => Some((n, true)),
                _ => None,
            },
            _ => None,
        };
        if nonzero::literal(operand)
            && self.aliases.bounded(expected).is_some()
            && self.bounded_constant(operand, expected).is_ok()
        {
            return OperandMatch::Context;
        }
        if literal.is_some_and(|(n, _)| !numeric_suffix(n))
            && expected.integer_domain().is_some()
            && self.domain_constant(operand, expected).is_ok()
        {
            return OperandMatch::Context;
        }
        match actual.map(unreferenced) {
            Some(ty)
                if expected.unresolved_generator()
                    && crate::generator::refine(expected, ty).is_some() =>
            {
                OperandMatch::Exact
            }
            Some(ty) if crate::sum::accepts(expected, ty) => OperandMatch::Widen,
            _ if literal.is_some_and(|(n, neg)| {
                !numeric_suffix(n)
                    && expected.is_numeric()
                    && (expected.is_float() || !n.contains(['.', 'e', 'E']))
                    && self
                        .number(&format!("{n}{expected}"), neg, &operand.at, &mut Vec::new())
                        .is_ok()
            }) =>
            {
                OperandMatch::Context
            }
            _ => OperandMatch::None,
        }
    }

    fn range_operand_match(&self, args: &[Expr], element: &Ty) -> OperandMatch {
        let natural = self.range_element_type(args);
        let rank = if natural == *element {
            OperandMatch::Exact
        } else {
            OperandMatch::Context
        };
        args.iter().take(2).fold(rank, |rank, arg| {
            rank.min(self.operand_match(arg, self.operator_hint(arg).as_ref(), element))
        })
    }

    /// Rank nominal matches before contextual numeric literals and sum widening.
    /// No candidate projects a newtype field. Equal ranks are ambiguous even
    /// if the result context would distinguish the two declarations.
    pub(super) fn matching_hook(
        &self,
        owner: &str,
        hook: &str,
        operand: &Expr,
        actual: Option<&Ty>,
    ) -> Result<Option<String>> {
        // A hint can visit a generic owner before its methods are registered.
        // Only a lookup against a registered hook is an overload decision.
        if !self.sigs.contains_key(&method(owner, hook)) {
            return Ok(None);
        }
        let resolve = || self.resolve_hook(owner, hook, operand, actual);
        if let Some(memo) = &self.operand_memo
            && memo.contains(operand)
        {
            return memo.selection(self.operand_site(operand), owner, hook, actual, resolve);
        }
        resolve()
    }

    fn resolve_hook(
        &self,
        owner: &str,
        hook: &str,
        operand: &Expr,
        actual: Option<&Ty>,
    ) -> Result<Option<String>> {
        let mut selected = None;
        let mut best = OperandMatch::None;
        let mut ambiguous = false;
        let memo = self.memo_for_operand(operand);
        let inferred = actual
            .is_none()
            .then(|| self.standalone_operand_type(operand))
            .flatten();
        let natural = actual.or(inferred.as_ref());
        for member in members(hook) {
            let symbol = method(owner, &member);
            let Some(sig) = self.sigs.get(&symbol) else {
                break;
            };
            let expected = unreferenced(&sig.inputs[1].1);
            let score = match self.operand_match(operand, natural, expected) {
                // A candidate with no hint can still match through contextual lowering.
                OperandMatch::None => OperandMatch::Context,
                rank => rank,
            };
            if score < best {
                continue;
            }
            // A hint ranks candidates. Even a known standalone type can take
            // parameter context or lend boxed content. Check contenders
            // through the same lowering used to emit its argument.
            if expected.unresolved_generator() {
                // Generator frames are specialized by dispatch_class_method.
                if score != OperandMatch::Exact {
                    continue;
                }
            } else if !self.with_operand_probe(&memo, |probe| {
                probe
                    .lower_call_arguments(
                        std::slice::from_ref(operand),
                        &sig.inputs[1..],
                        false,
                        &mut Vec::new(),
                    )
                    .is_ok()
            }) {
                continue;
            }
            if score > best {
                selected = Some(member);
                best = score;
                ambiguous = false;
            } else if score == best {
                ambiguous = true;
            }
        }
        if ambiguous {
            return Err(operand.at.error(format!(
                "ambiguous overload for `{owner}.{hook}`; give the operand a distinct type"
            )));
        }
        Ok(selected)
    }

    pub(super) fn operator_output_hint(&self, op: &str, left: &Expr, right: &Expr) -> Option<Type> {
        let a = self.operator_hint(left)?;
        let b = self.operator_hint(right)?;
        self.operator_output_hint_for_types(op, left, right, &a, &b)
    }

    fn operator_output_hint_for_types(
        &self,
        op: &str,
        left: &Expr,
        right: &Expr,
        a: &Ty,
        b: &Ty,
    ) -> Option<Type> {
        let (normal, reflected, _) = binary(op)?;
        for (ty, hook, other, actual) in [(a, normal, right, b), (b, reflected, left, a)] {
            if hook == reflected && a == b && self.forwarding(a).is_some() {
                continue;
            }
            if let Some(owner) = classes::method_owner(ty)
                && let Some(member) = self.matching_hook(owner, hook, other, Some(actual)).ok()?
            {
                return Some(self.direct_output_hint(&method(owner, &member)));
            }
        }
        None
    }

    pub(super) fn hold_operator_operand(
        &mut self,
        e: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<(Expr, Option<usize>)> {
        self.interval = None;
        let (mut ty, mut loan) = if self.place_type(e).is_some_and(|ty| ty.affine()) {
            let (ty, loan) = self.shared_argument(e, None, ops)?;
            (ty, Some(loan))
        } else {
            let ty = self.value(e, ops)?;
            let loan = if ty.carries_loan() {
                Some(self.reference_origin(e, ops)?)
            } else {
                None
            };
            (ty, loan)
        };
        if let Ty::Ref(inner, _) = &ty
            && !inner.affine()
        {
            let inner = (**inner).clone();
            ops.push(Op::ReadRef(inner.clone()));
            if let Some(loan) = loan.take() {
                ops.push(Op::UseLoan(loan));
            }
            ty = inner;
        }
        // Computed scalar values need no borrow or addressable temporary.
        // A computed owner is lent until the containing expression completes.
        if !matches!(ty, Ty::Ref(..)) && ty.affine() {
            let owner = self.slot(ty.clone(), &e.at)?;
            ops.push(Op::StoreLocal(owner));
            self.expression_temps.push(owner);
            loan = Some(self.new_loan(owner, false, None, ops));
            ops.push(Op::BorrowLocal(owner, false));
            ty = Ty::Ref(Ty::arc(ty), false);
        }
        let slot = self.slot(ty.clone(), &e.at)?;
        // An inferred generic result can be an integer. Retrying dispatch
        // through a hidden immutable local must preserve its proved range.
        if let Some(bound) = self.operand_interval(e, &ty)
            && Some(bound) != crate::interval::Interval::of(&ty)
        {
            self.slot_intervals.insert(slot, bound);
        }
        ops.push(Op::StoreLocal(slot));
        if let Some(loan) = loan {
            self.bind_reference(slot, loan, false, ops);
        } else if ty.managed() {
            self.expression_temps.push(slot);
        }
        let name = format!("$operator{slot}");
        self.bind(
            name.clone(),
            Local {
                slot,
                ty,
                mutable: false,
            },
        );
        Ok((
            Expr {
                at: e.at.clone(),
                kind: Expression::Name(name),
            },
            loan,
        ))
    }

    pub(super) fn release_operator_operand(
        &mut self,
        e: &Expr,
        loan: Option<usize>,
        ops: &mut Vec<Op>,
    ) {
        if let Expression::Name(name) = &e.kind {
            self.names.remove(name);
        }
        if let Some(loan) = loan {
            ops.push(Op::UseLoan(loan));
        }
    }

    fn select_binary_hook(
        &mut self,
        owner: &str,
        hook: &str,
        operand: &Expr,
        other: Option<&Ty>,
        at: &Token,
    ) -> Result<Option<(String, Arc<FnSig>)>> {
        self.sync_data()?;
        if !self.sigs.contains_key(&method(owner, hook)) {
            return Ok(None);
        }
        let member = if !self.sigs.contains_key(&method(owner, &format!("{hook}$1")))
            && !self.may_be_operator_data(operand)
        {
            hook.to_owned()
        } else if let Some(member) = self.matching_hook(owner, hook, operand, other)? {
            member
        } else {
            return Ok(None);
        };
        modules::check_member(self.access, owner, &member, at)?;
        let name = method(owner, &member);
        let sig = self.sigs[&name].clone();
        Ok(Some((name, sig)))
    }

    pub(super) fn overloaded_binary(
        &mut self,
        expr: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Type>> {
        let Expression::Binary(op, left, right) = &expr.kind else {
            unreachable!("operator dispatch requires a binary expression");
        };
        // Nested candidate checks and final lowering see the same source nodes.
        // A scope boundary or synthesized expression starts its own cache.
        let needs_memo = binary(op).is_some_and(|(normal, reflected, _)| {
            let hooks = &self.aliases.data.operator_hooks;
            hooks.contains(normal) || hooks.contains(reflected)
        }) && self
            .operand_memo
            .as_ref()
            .is_none_or(|memo| !memo.contains(expr));
        if needs_memo {
            self.with_operand_memo(operand_probe::Memo::for_operand(expr), |lower| {
                lower.dispatch_binary(op, left, right, &expr.at, ops)
            })
        } else {
            self.dispatch_binary(op, left, right, &expr.at, ops)
        }
    }

    fn dispatch_binary(
        &mut self,
        op: &str,
        left: &Expr,
        right: &Expr,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Type>> {
        // Slice views need their dedicated observation path to retain the
        // source loan, including when reporting unsupported ordering.
        if ordering(op) && (self.is_view(left) || self.is_view(right)) {
            return Ok(None);
        }
        if let Some(result) = self.quantity_binary(op, left, right, at, ops)? {
            return Ok(Some(result));
        }
        if let Some(result) = self.domain_division(op, left, right, at, ops)? {
            return Ok(Some(result));
        }
        let hooks = binary(op);
        let ordering = ordering(op);
        if let Some(result) = self.nonzero_literal_operand(op, left, right, at, ops)? {
            return Ok(Some(result));
        }
        if hooks.is_none() && !ordering {
            return Ok(None);
        }
        let a = self.operator_hint(left);
        let b = self.operator_hint(right);
        if let Some((normal, reflected, _)) = hooks {
            for (receiver, hint, operand, other, hook, reverse) in [
                (left, &a, right, b.as_ref(), normal, false),
                (right, &b, left, a.as_ref(), reflected, true),
            ] {
                if !self.aliases.data.operator_hooks.contains(hook) {
                    continue;
                }
                let receiver_type = hint.clone().or_else(|| {
                    if self.may_be_operator_data(receiver) {
                        self.standalone_operand_type(receiver)
                    } else {
                        None
                    }
                });
                let Some(ty) = receiver_type.as_ref().map(unreferenced) else {
                    continue;
                };
                if !classes::inherent_receiver(ty) {
                    continue;
                }
                let Some(owner) = classes::method_owner(ty) else {
                    continue;
                };
                if reverse && self.forwarding(ty).is_some() {
                    let actual = other
                        .cloned()
                        .or_else(|| self.standalone_operand_type(operand));
                    if actual.as_ref().map(unreferenced) == Some(ty) {
                        continue;
                    }
                }
                // A newly inferred generic receiver can introduce its concrete
                // methods inside the probe. Real argument lowering installs the
                // specialization when it evaluates that receiver in source order.
                let selected = if hint.is_none() && self.aliases.data.lookup(owner).is_none() {
                    let memo = self.memo_for_operand(receiver);
                    self.with_operand_probe(&memo, |probe| {
                        probe.value(receiver, &mut Vec::new())?;
                        probe.select_binary_hook(owner, hook, operand, other, at)
                    })?
                } else {
                    self.select_binary_hook(owner, hook, operand, other, at)?
                };
                if let Some((name, sig)) = selected {
                    return self
                        .emit_operator_binary((name, sig), reverse, left, right, at, ops)
                        .map(Some);
                }
            }
        }
        // A declared order replaces the forwarded comparisons.
        if (ordering || matches!(op, "==" | "!="))
            && [&a, &b]
                .into_iter()
                .flatten()
                .any(|ty| unreferenced(ty).compare_hook().is_some())
        {
            return Ok(None);
        }
        // Forwarding is the fallback after hook selection, and only between
        // two operands of the same `@newtype` class: identity stays nominal.
        if let (Some(a), Some(b)) = (&a, &b)
            && unreferenced(a) == unreferenced(b)
            && let Some((class, declared)) = self.forwarding(a)
        {
            return self
                .forward_binary(op, &class, &declared, left, right, at, ops)
                .map(Some);
        }
        if let (Some(a), Some(b)) = (&a, &b)
            && let Some(class) = [a, b].into_iter().find(|ty| self.forwarding(ty).is_some())
        {
            let (a, b) = (unreferenced(a), unreferenced(b));
            return Err(at.error(format!(
                "`@newtype` class `{}` forwards `{op}` only between two `{}` values, not `{a}` and `{b}`; read the field, or declare an operator hook for these operands",
                unreferenced(class),
                unreferenced(class)
            )));
        }
        if let (Some((normal, reflected, _)), Some(a), Some(b)) = (hooks, &a, &b) {
            for (receiver, hook, other) in [(a, normal, b), (b, reflected, a)] {
                let Some(owner) = classes::method_owner(receiver) else {
                    continue;
                };
                if let Some(sig) = self.sigs.get(&method(owner, hook)) {
                    if self.sigs.contains_key(&method(owner, &format!("{hook}$1"))) {
                        return Err(at.error(format!(
                            "no matching overload for `{owner}.{hook}` with operand {other}"
                        )));
                    }
                    let expected = &sig.inputs[1].1;
                    let borrow = if matches!(expected, Ty::Ref(..)) {
                        "&"
                    } else {
                        ""
                    };
                    return Err(at.error(format!(
                        "operator `{op}` expected {expected}, got {borrow}{}",
                        unreferenced(other)
                    )));
                }
            }
        }
        if ordering {
            // Compound quantities and inferred generic calls may hide both
            // types. Resolve the left once, then dispatch again. Holding both
            // here would discard the numeric context the actual left type
            // supplies to a conditional or unsuffixed literal on the right.
            if a.is_none() && b.is_none() {
                let (held, loan) = self.hold_operator_operand(left, ops)?;
                let expression = Expr {
                    at: at.clone(),
                    kind: Expression::Binary(
                        op.into(),
                        Box::new(held.clone()),
                        Box::new(right.clone()),
                    ),
                };
                let result = self.retried_operator(&expression, at, ops)?;
                self.release_operator_operand(&held, loan, ops);
                return Ok(Some(result));
            }
            // Built-in comparisons keep their lowering. An operand of unknown
            // type beside a forwarding one is evaluated once and retried.
            let forwards = |ty: &Type| ty.as_ref().is_some_and(|ty| self.forwarding(ty).is_some());
            if !((a.is_none() && forwards(&b)) || (b.is_none() && forwards(&a))) {
                return Ok(None);
            }
            return self.retry_binary(op, left, right, at, ops).map(Some);
        }
        // Unknown expressions include inferred generic calls and compound
        // results. Save both operands in source order before retrying dispatch.
        // Known built-ins keep their existing numeric inference and fast path.
        if a.is_none() || b.is_none() {
            // Text/collection displays and built-in arithmetic should keep their
            // context-directed lowering unless an operand can be user data.
            if !(a.as_ref().and_then(classes::method_owner).is_some()
                || b.as_ref().and_then(classes::method_owner).is_some())
                && (a.is_some() || !self.may_be_operator_data(left))
                && (b.is_some() || !self.may_be_operator_data(right))
            {
                return Ok(None);
            }
            // Literals have no evaluation effects and still need the selected
            // hook's parameter context (for example `1 + make_i32_vector()`).
            let literal = |e: &Expr| {
                matches!(
                    ungroup(e).kind,
                    Expression::Number(_) | Expression::Text(_) | Expression::Bool(_)
                ) || matches!(&ungroup(e).kind, Expression::Unary(op, inner)
                    if matches!(op.as_str(), "+" | "-") && matches!(ungroup(inner).kind, Expression::Number(_)))
            };
            let left_literal = literal(left);
            if left_literal || a.is_none() {
                let (held, loan) =
                    self.hold_operator_operand(if left_literal { right } else { left }, ops)?;
                let (a, b) = if left_literal {
                    (left.clone(), held.clone())
                } else {
                    (held.clone(), right.clone())
                };
                let expression = Expr {
                    at: at.clone(),
                    kind: Expression::Binary(op.into(), Box::new(a), Box::new(b)),
                };
                let result = self.retried_operator(&expression, at, ops)?;
                self.release_operator_operand(&held, loan, ops);
                return Ok(Some(result));
            }
            return self.retry_binary(op, left, right, at, ops).map(Some);
        }
        Ok(None)
    }

    /// Evaluates both operands once, in source order, and lowers the operation
    /// again with their types known.
    pub(super) fn retry_binary(
        &mut self,
        op: &str,
        left: &Expr,
        right: &Expr,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let (left, l) = self.hold_operator_operand(left, ops)?;
        let (right, r) = self.hold_operator_operand(right, ops)?;
        let expression = Expr {
            at: at.clone(),
            kind: Expression::Binary(op.into(), Box::new(left.clone()), Box::new(right.clone())),
        };
        let result = self.retried_operator(&expression, at, ops)?;
        self.release_operator_operand(&right, r, ops);
        self.release_operator_operand(&left, l, ops);
        Ok(result)
    }

    /// The retry evaluates the same operator with one or both values
    /// already held. Publish its proof under the original expression token.
    fn retried_operator(
        &mut self,
        expression: &Expr,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        self.interval = None;
        let result = self.expr(expression, ops)?;
        self.interval = self
            .interval
            .take()
            .filter(|(node, _, _)| *node == intervals::node(&expression.at))
            .map(|(_, ty, bound)| (intervals::node(at), ty, bound));
        Ok(result)
    }

    /// The class and its `@newtype` annotation when `ty` forwards operators.
    fn forwarding(&self, ty: &Ty) -> Option<(crate::nominal::Nominal<ClassType>, Token)> {
        let Ty::Class(class) = unreferenced(ty) else {
            return None;
        };
        if !class.try_get()?.forwards_operators {
            return None;
        }
        Some((class.clone(), self.aliases.newtype_annotation(&class.name)?))
    }

    /// `operand.field`, written in the class's module so that a private field
    /// stays reachable for the forwarding the class declared.
    fn forwarded_field(
        class: &crate::nominal::Nominal<ClassType>,
        declared: &Token,
        operand: &Expr,
    ) -> Expr {
        Expr {
            at: declared.clone(),
            kind: Expression::Member(
                Box::new(operand.clone()),
                class.get().fields[0].0.clone(),
                MemberSite::Ordinary(Pos::default()),
            ),
        }
    }

    /// Lowers `left OP right` for two values of one `@newtype` class as the
    /// field type's own operation, through ordinary operator resolution, then
    /// rewraps a result of the field's type. Ordering comparisons keep their
    /// `bool`. See book/src/design/language/04-expressions/operators.md#newtype-forwarding.
    #[allow(clippy::too_many_arguments)]
    fn forward_binary(
        &mut self,
        op: &str,
        class: &crate::nominal::Nominal<ClassType>,
        declared: &Token,
        left: &Expr,
        right: &Expr,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let domain = Ty::Class(class.clone())
            .value_domain()
            .map(|(domain, _)| domain);
        let nonzero = domain.is_some();
        if nonzero && !nonzero::forwards(op) {
            return Err(at.error(nonzero::unsupported(op, &Ty::Class(class.clone()))));
        }
        let (held_left, l) = self.hold_operator_operand(left, ops)?;
        let (held_right, r) = self.hold_operator_operand(right, ops)?;
        let inner = Expr {
            at: at.clone(),
            kind: Expression::Binary(
                op.into(),
                Box::new(Self::forwarded_field(class, declared, &held_left)),
                Box::new(Self::forwarded_field(class, declared, &held_right)),
            ),
        };
        let result = self.expr(&inner, ops)?;
        self.release_operator_operand(&held_right, r, ops);
        self.release_operator_operand(&held_left, l, ops);
        // A sum or difference of nonzero values can be zero.
        if ordering(op)
            || (nonzero
                && op != "*"
                && (op != "+" || domain == Some(crate::op::IntegerDomain::NonZero)))
        {
            return Ok(result);
        }
        self.rewrap(class, declared, result, ops)
    }

    /// A forwarded result of the field's type becomes the class; so does the
    /// payload of `Result[field, E]`, giving `Result[Class, E]`. Any other
    /// result is the wrapped operation's own and is returned unchanged.
    pub(super) fn rewrap(
        &mut self,
        class: &crate::nominal::Nominal<ClassType>,
        declared: &Token,
        result: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let Some(ty) = result else {
            return Ok(None);
        };
        let field = class.get().fields[0].1.clone();
        let wrapped = Ty::Class(class.clone());
        let at = declared;
        if class.get().quantity.is_some() && ty == field {
            ops.push(Op::Class(crate::record::ClassOp::WrapQuantity(
                class.clone(),
            )));
            return Ok(Some(wrapped));
        }
        let error = match &ty {
            _ if ty == field => None,
            Ty::Enum(sum) if sum.is_result() && sum.get().variants[0].fields[0] == field => {
                Some(sum.get().variants[1].fields[0].clone())
            }
            _ => return Ok(Some(ty)),
        };
        let slot = self.slot(ty.clone(), at)?;
        ops.push(Op::StoreLocal(slot));
        if ty.managed() {
            self.expression_temps.push(slot);
        }
        let held = format!("$forwarded{slot}");
        self.bind(
            held.clone(),
            Local {
                slot,
                ty: ty.clone(),
                mutable: false,
            },
        );
        let expression = |kind| Expr {
            at: at.clone(),
            kind,
        };
        let value = expression(Expression::Name(held.clone()));
        let construct = |value: Expr| {
            expression(Expression::Constructor(
                Box::new(TypeRef {
                    concrete: Some(Box::new(wrapped.clone())),
                    metadata: None,
                    at: at.clone(),
                    name: None,
                    args: vec![],
                }),
                vec![value],
            ))
        };
        let out = match error {
            None => self.expr(&construct(value), ops),
            Some(error) => {
                let (payload, failure) = ("$forwarded_ok", "$forwarded_err");
                let case = |variant: &str, binding: &str, body: Expr| enums::Case {
                    implicit_loop_exit: false,
                    at: at.clone(),
                    pattern: patterns::Pat {
                        at: at.clone(),
                        kind: patterns::PatKind::Variant(
                            None,
                            variant.into(),
                            Some(vec![patterns::Pat {
                                at: at.clone(),
                                kind: patterns::PatKind::Binding(binding.into()),
                            }]),
                            Pos::default(),
                        ),
                    },
                    body: vec![Stmt {
                        at: at.clone(),
                        kind: Statement::Expr(body),
                    }],
                };
                let cases = [
                    case(
                        "Ok",
                        payload,
                        expression(Expression::Call(
                            "Ok".into(),
                            vec![construct(expression(Expression::Name(payload.into())))],
                        )),
                    ),
                    case(
                        "Err",
                        failure,
                        expression(Expression::Call(
                            "Err".into(),
                            vec![expression(Expression::Name(failure.into()))],
                        )),
                    ),
                ];
                self.match_value(
                    at,
                    &value,
                    &cases,
                    Some(crate::sum::result(wrapped.clone(), error)),
                    ops,
                )
            }
        };
        self.names.remove(&held);
        out
    }

    fn emit_operator_binary(
        &mut self,
        (name, sig): (String, Arc<FnSig>),
        reverse: bool,
        left: &Expr,
        right: &Expr,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if sig.inputs.iter().any(|(_, ty)| ty.unresolved_generator()) {
            let (left, l) = self.hold_operator_operand(left, ops)?;
            let (right, r) = self.hold_operator_operand(right, ops)?;
            let (receiver, operand) = if reverse {
                (&right, &left)
            } else {
                (&left, &right)
            };
            let (owner, member) = crate::record::method_display(&name)
                .rsplit_once('.')
                .unwrap();
            let result = self.dispatch_class_method(
                receiver,
                owner,
                (member, None),
                std::slice::from_ref(operand),
                calls::CallSite::Operator,
                ops,
            );
            self.release_operator_operand(&right, r, ops);
            self.release_operator_operand(&left, l, ops);
            return result;
        }
        let start = ops.len();
        let inputs = if reverse {
            vec![sig.inputs[1].clone(), sig.inputs[0].clone()]
        } else {
            sig.inputs.clone()
        };
        let loans = self.lower_call_arguments([left, right], &inputs, false, ops)?;
        // Lowering an inferred receiver can queue a new data specialization.
        // Register it before recording the call, then obtain the same concrete
        // generator result that a named method call would return.
        if !self.sigs.contains_key(&name) {
            self.sync_data()?;
        }
        self.ensure_concrete_output(&name, at)?;
        let sig = self
            .sigs
            .get(&name)
            .ok_or_else(|| at.error(unknown_function(&name)))?
            .clone();
        if reverse {
            ops.push(Op::Swap);
        }
        self.record_direct_call(&name, at, &loans, ops);
        self.passes(start, &sig.inputs, sig.outputs.first(), ops);
        self.push_call(Op::Call(name.clone()), &sig.inputs, &loans, at, ops)?;
        Self::end_reads(loans, ops);
        self.arithmetic_call_result(&name, sig.outputs.first().cloned(), at, ops)
    }

    fn may_be_operator_data(&self, e: &Expr) -> bool {
        if list_display(e).is_some() {
            return false;
        }
        if matches!(
            ungroup(e).kind,
            Expression::Number(_) | Expression::Text(_) | Expression::Bool(_)
        ) || matches!(&ungroup(e).kind, Expression::Unary(op, inner)
                if matches!(op.as_str(), "+" | "-") && matches!(ungroup(inner).kind, Expression::Number(_)))
        {
            return false;
        }
        if let Some(ty) = self.operator_hint(e) {
            return classes::inherent_receiver(unreferenced(&ty));
        }
        // Option and Result have no user-defined operator hooks, even when
        // their generic payload needs the other operand's parameter context.
        // The list function value for math.sum declares Result, but the
        // direct call computes its output and can return a floating newtype.
        if let Expression::Call(name, _) = &ungroup(e).kind
            && name != pipelines::MATH_SUM
            && !self.names.contains_key(name)
            && let Some(template) = self.generics.templates.get(name)
            && matches!(template.output.name.as_deref(), Some("Option" | "Result"))
        {
            return false;
        }
        !matches!(
            &ungroup(e).kind,
            Expression::Collection { .. } | Expression::Tuple(_) | Expression::Format(_)
        )
    }

    pub(super) fn overloaded_unary(
        &mut self,
        op: &str,
        value: &Expr,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Type>> {
        let Some(hook) = unary(op) else {
            return Ok(None);
        };
        // Signed literals have a dedicated path, including i64.MIN.
        if matches!(ungroup(value).kind, Expression::Number(_)) {
            return Ok(None);
        }
        let Some(ty) = self.operator_hint(value) else {
            if !self.may_be_operator_data(value) {
                return Ok(None);
            }
            let (held, loan) = self.hold_operator_operand(value, ops)?;
            let expr = Expr {
                at: value.at.clone(),
                kind: Expression::Unary(op.into(), Box::new(held.clone())),
            };
            let result = self.retried_operator(&expr, at, ops)?;
            self.release_operator_operand(&held, loan, ops);
            return Ok(Some(result));
        };
        if let Some(result) = self.quantity_unary(op, value, &ty, at, ops)? {
            return Ok(Some(result));
        }
        let Some(name) = self.operator_symbol(&ty, hook, &value.at)? else {
            let Some((class, declared)) = self.forwarding(&ty) else {
                return Ok(None);
            };
            if op == "~" && unreferenced(&ty).value_domain().is_some() {
                return Err(value.at.error(nonzero::unsupported(op, unreferenced(&ty))));
            }
            let (held, loan) = self.hold_operator_operand(value, ops)?;
            // A field read carries its declaration's token; report failures
            // at the user's operator instead.
            let inner = Expr {
                at: at.clone(),
                kind: Expression::Unary(
                    op.into(),
                    Box::new(Self::forwarded_field(&class, &declared, &held)),
                ),
            };
            let nonnegative = op == "-"
                && unreferenced(&ty)
                    .integer_domain()
                    .is_some_and(|(domain, _)| domain != crate::op::IntegerDomain::NonZero);
            // Negating a Positive or NonNegative value cannot overflow, so it
            // adds no OverflowError to the enclosing contract.
            let result = if nonnegative {
                self.checked.push(checked::Scope {
                    start: self.locals.len(),
                    function: false,
                    arithmetic: false,
                    failures: Vec::new(),
                    casts: false,
                });
                let result = self.expr(&inner, ops);
                self.checked.pop().expect("pushed above");
                result?
            } else {
                self.expr(&inner, ops)?
            };
            self.release_operator_operand(&held, loan, ops);
            if nonnegative {
                return Ok(Some(result));
            }
            return self.rewrap(&class, &declared, result, ops).map(Some);
        };
        self.call_named(&name, std::slice::from_ref(value), at, ops)
            .map(Some)
    }

    pub(super) fn overloaded_augment(
        &mut self,
        target: &Expr,
        op: &str,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<bool> {
        if self.quantity_augment(target, op, value, ops)? {
            return Ok(true);
        }
        let Some((_, _, hook)) = binary(op) else {
            return Ok(false);
        };
        let Some(ty) = self.place_type(target) else {
            return Ok(false);
        };
        let Some(owner) = classes::method_owner(&ty) else {
            return Ok(false);
        };
        self.sync_data()?;
        let actual = self.operator_hint(value);
        let selected = self.matching_hook(owner, hook, value, actual.as_ref())?;
        if actual.is_none()
            && selected.is_none()
            && (self.forwarding(&ty).is_some()
                || self.sigs.contains_key(&method(owner, &format!("{hook}$1"))))
        {
            let (base, loan) = self.hold_hook_receiver(target, true, ops)?;
            let (operand, read) = self.hold_operator_operand(value, ops)?;
            let result = self.overloaded_augment(&base, op, &operand, ops);
            self.release_operator_operand(&operand, read, ops);
            self.release_operator_operand(&base, Some(loan), ops);
            return result;
        }
        let Some(member) = selected else {
            if unreferenced(&ty)
                .nonzero_element()
                .is_some_and(|element| !element.is_int())
            {
                return Err(target.at.error(format!(
                    "operator `{op}=` does not accept `{}`; use explicit assignment with a nonzero result",
                    unreferenced(&ty)
                )));
            }
            if let Some((domain, _)) = unreferenced(&ty).integer_domain() {
                if op != "*" && !(op == "+" && domain != crate::op::IntegerDomain::NonZero) {
                    return Err(target
                        .at
                        .error(nonzero::unsupported(&format!("{op}="), unreferenced(&ty))));
                }
                // `*=` by a literal: the literal is checked as a `NonZero`,
                // then its checked constant multiplies the field as a plain
                // integer.
                if nonzero::literal(value)
                    && let Some((class, declared)) = self.forwarding(&ty)
                {
                    let value = self.domain_constant(value, unreferenced(&ty))?;
                    let target = Self::forwarded_field(&class, &declared, target);
                    self.augment(&target, op, &value, ops)?;
                    return Ok(true);
                }
            }
            // A `@newtype` updates its field with the field type's own
            // in-place operation, so the destination keeps its storage.
            if let Some((class, declared)) = self.forwarding(&ty)
                && self
                    .operator_hint(value)
                    .is_some_and(|other| unreferenced(&other) == unreferenced(&ty))
            {
                let target = Self::forwarded_field(&class, &declared, target);
                let value = Self::forwarded_field(&class, &declared, value);
                self.augment(&target, op, &value, ops)?;
                return Ok(true);
            }
            if self.forwarding(&ty).is_some() {
                return Err(target.at.error(format!(
                    "`@newtype` class `{}` forwards `{op}=` only with another `{}` value; read the field, or declare `{hook}`",
                    unreferenced(&ty),
                    unreferenced(&ty)
                )));
            }
            // For a sole explicit hook, retain its detailed operand diagnostic
            // and its argument context (including generator specialization).
            if self.sigs.contains_key(&method(owner, hook)) {
                if self.sigs.contains_key(&method(owner, &format!("{hook}$1"))) {
                    return Err(value
                        .at
                        .error(format!("no matching overload for `{owner}.{hook}`")));
                }
                self.dispatch_class_method(
                    target,
                    owner,
                    (hook, None),
                    std::slice::from_ref(value),
                    calls::CallSite::Operator,
                    ops,
                )?;
                return Ok(true);
            }
            return Err(target.at.error(format!("operator `{op}=` requires `{hook}`; use explicit assignment for a value-producing or fallible operation")));
        };
        self.dispatch_class_method(
            target,
            owner,
            (&member, None),
            std::slice::from_ref(value),
            calls::CallSite::Operator,
            ops,
        )?;
        Ok(true)
    }
}
