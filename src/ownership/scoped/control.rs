//! Control flow over checked operations. Keep fallible effects separated
//! through tag tests (including the hidden reserve/insert tests in a
//! collection display). Join the backedge of a loop until no facts change.
use super::*;
use crate::op::Pattern;
use crate::value::Value;

fn marker(op: &Op) -> bool {
    matches!(
        op,
        Op::Loan(_)
            | Op::UseLoan(_)
            | Op::EndLoan(_)
            | Op::Access(..)
            | Op::CallerSite(_)
            | Op::Returning(..)
            | Op::Building(_)
            | Op::Passes(_)
            | Op::Forwards(_)
            | Op::Tokens(_)
            | Op::ForwardsReferences
            | Op::CallerReferent(_)
            | Op::FieldMove(_)
    )
}

// For long ranges, first prove the body for an arbitrary loop head. A
// relative length survives only if every path back to the condition adds
// the same number of elements to the same list. A clear, a replacement
// list or a conditional insertion loses that relation. Breaks are distinct
// exits, so only normal exhaustion can use the original iteration count.
struct Range {
    counter: usize,
    count: usize,
    initial: Vec<(usize, usize)>,
}

impl Range {
    fn long(condition: &[Op], entry: &mut State) -> Option<Self> {
        let [Op::LoadLocal(counter), Op::PushInt(Value::I64(0)), Op::Gt] = condition else {
            return None;
        };
        let counter = *counter as usize;
        let Shape::Remaining(count) = entry.locals[counter].value.shape else {
            return None;
        };
        if count <= lists::LIMIT {
            return None;
        }
        entry.locals[counter].value = Fact::unknown();
        let initial = entry
            .locals
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                if let Shape::List(xs) = &item.value.shape
                    && item.place.is_none()
                {
                    Some((i, xs.len()?))
                } else {
                    None
                }
            })
            .collect();
        Some(Self {
            counter,
            count,
            initial,
        })
    }

    fn start(&self, head: &mut State, step: usize) {
        head.locals[self.counter].value.shape = Shape::Counting(step);
        for &(i, _) in &self.initial {
            if let Shape::List(xs) = &mut head.locals[i].value.shape {
                xs.measure(step, i);
            }
        }
    }

    fn finish(&self, head: &mut State, step: usize, back: &[State]) {
        let Some(first) = back.first() else { return };
        if !back
            .iter()
            .all(|path| path.locals[self.counter].value.shape == Shape::Counted(step))
        {
            return;
        }
        for &(i, initial) in &self.initial {
            let growth = |path: &State| {
                let Shape::List(list) = &path.locals[i].value.shape else {
                    return None;
                };
                list.growth(step, i)
            };
            if let Some(delta) = growth(first)
                && back.iter().all(|path| growth(path) == Some(delta))
                && let Some(n) = self
                    .count
                    .checked_mul(delta)
                    .and_then(|n| initial.checked_add(n))
                && i64::try_from(n).is_ok()
                && let Shape::List(xs) = &mut head.locals[i].value.shape
            {
                xs.complete(n);
            }
        }
    }
}

impl Frame<'_, '_> {
    // Implicit calls can occur long after construction, including from
    // inside a collection whose elements have been summarised. Require a
    // hook that preserves the field layout for every possible receiver.
    // walk_sited visits both sides of branches and wrapped operations.
    pub(super) fn check_destructor(&self, name: &str) -> Result<()> {
        use crate::collection::CollectionOp as C;
        use crate::record::ClassOp;
        use crate::sum::EnumOp;
        let hook = self.resolved(name)?;
        let mut failure = None;
        crate::threading::walk_sited(&hook.body, &mut |op, site| {
            if failure.is_some() || marker(op) {
                return;
            }
            match op {
                Op::ReadRef(ty) if !matches!(ty, Ty::Class(_)) => return,
                Op::Site(_)
                | Op::Leaving
                | Op::Return
                | Op::Unreachable
                | Op::If { .. }
                | Op::Match(_)
                | Op::Assumed(_)
                | Op::Proved(..)
                | Op::LoadLocal(_)
                | Op::BorrowLocal(..)
                | Op::MoveLocal(_)
                | Op::StoreLocal(_)
                | Op::EmptyLocal(_)
                | Op::DropLocal(_)
                | Op::Drop
                | Op::Swap
                | Op::Dup
                | Op::Reborrow(_)
                | Op::PushInt(_)
                | Op::PushStr(_)
                | Op::PushBytes(_)
                | Op::PushBool(_)
                | Op::PushUnit
                | Op::PushFloat { .. }
                | Op::Eq
                | Op::Ne
                | Op::Not
                | Op::Gt
                | Op::Lt
                | Op::Ge
                | Op::Le
                | Op::Class(ClassOp::Field(..) | ClassOp::FieldRef(_, _, false))
                | Op::Enum(EnumOp::Unwrap(_) | EnumOp::Tag(_) | EnumOp::TagRef(_, false))
                | Op::Collection(
                    C::TryPrint(_)
                    | C::TryPrintMany(_)
                    | C::Len(_)
                    | C::ListLenRef(_)
                    | C::HashLenRef(_)
                    | C::TextByteLen
                    | C::QueryRef(_),
                ) => return,
                _ => {}
            }
            let mut at = hook.location.clone().unwrap_or_else(|| self.at.clone());
            if let Some(site) = site {
                at.line = site.line;
                at.column = site.column;
            }
            let reason = match op {
                Op::Class(ClassOp::FieldRef(_, _, true))
                | Op::WriteRef(_)
                | Op::ReplaceRef(_)
                | Op::FillRef(_) => {
                    "mutable field access can change the order of cleanup".to_owned()
                }
                Op::Call(symbol) | Op::TailCall(symbol) => format!(
                    "cannot establish the effects of `{}` during cleanup",
                    crate::record::method_display(symbol)
                ),
                _ => "this operation has no cleanup contract".to_owned(),
            };
            failure = Some(Diagnostic::new(
                Some(at),
                format!(
                    "scoped allocator experiment requires an observation-only destructor `{}`: {reason}",
                    crate::record::method_display(name)
                ),
            ));
        });
        if let Some(error) = failure {
            return Err(Box::new(error));
        }
        Ok(())
    }

    pub(super) fn sequence(&mut self, ops: &[Op], mut paths: Paths) -> Result<Paths> {
        let saved = self.at.clone();
        let entering = self.exit_reason;
        for op in ops {
            if paths.is_empty() {
                break;
            }
            match op {
                Op::Site(site) => {
                    self.site(*site);
                    continue;
                }
                Op::Leaving => {
                    self.exit_reason = Some("return");
                    continue;
                }
                _ if marker(op) => continue,
                _ => {}
            }
            let mut next = Paths::new();
            for state in paths {
                self.checker.steps += 1;
                if self.checker.steps > 500_000 {
                    return Err(self.unknown("the experimental analysis budget"));
                }
                let more = self.step(op, state).map_err(|error| {
                    if error.is::<Diagnostic>() {
                        error
                    } else {
                        self.error(error.to_string())
                    }
                })?;
                next.extend(more);
            }
            paths = if next.len() > 1 {
                self.coalesce(next)?
            } else {
                next
            };
        }
        // A branch's markers never change the location of its enclosing code.
        self.at = saved;
        self.exit_reason = entering;
        Ok(paths)
    }

    fn coalesce(&self, paths: Paths) -> Result<Paths> {
        let mut out = Paths::new();
        for path in paths {
            // Keep writes correlated with both named results and the
            // unnamed status slots that guard display operands. Joining
            // before a match could publish a refused insertion on Err.
            let same =
                |other: &&mut State| {
                    path.stack.iter().zip(&other.stack).all(|(a, b)| {
                        a.value.tag() == b.value.tag()
                            && a.value.boolean() == b.value.boolean()
                            && a.value.integer() == b.value.integer()
                            && a.value.same_owners(&b.value)
                    }) && path.locals.iter().zip(&other.locals).all(|(a, b)| {
                        a.value.tag() == b.value.tag() && a.value.same_owners(&b.value)
                    })
                };
            if let Some(previous) = out.iter_mut().find(same) {
                previous.join(&path)?;
            } else {
                if out.len() >= MAX_PATHS {
                    return Err(self.unknown(&format!(
                        "more than {MAX_PATHS} simultaneous exit alternatives"
                    )));
                }
                out.push(path);
            }
        }
        Ok(out)
    }

    fn step(&mut self, op: &Op, mut s: State) -> Result<Paths> {
        match op {
            Op::Try {
                source,
                target,
                cleanup,
            } => {
                let success = usize::from(source.is_option());
                let result = s.pop()?.value;
                if let Some(mut error) = result.payload(1 - success) {
                    let mut failure = s.clone();
                    if target.discards_error() {
                        self.destroy(&mut failure, &error, "discarded error", "error propagation")?;
                        error = Fact::unknown();
                    } else if source.is_result() {
                        error = error
                            .convert(
                                &source.get().variants[1].fields[0],
                                &target.get().variants[1].fields[0],
                            )?
                            .ok_or("lost an escaping error")?;
                    }
                    failure.escaping = if source.is_option() {
                        Fact::variant(0, "None", error)
                    } else {
                        error.err()
                    };
                    // lower_try consumes/discards the residual first, then
                    // releases the stack top-down, then runs the cleanup.
                    self.unwind(&mut failure, 0)?;
                    let prior = self.exit_reason.replace("error propagation");
                    for state in self.sequence(cleanup, vec![failure])? {
                        self.leave(state, "error propagation")?;
                    }
                    self.exit_reason = prior;
                }
                let Some(ok) = result.payload(success) else {
                    return Ok(Vec::new());
                };
                s.expose(ok)?;
            }
            Op::CheckedBlock { body, result } | Op::CheckedFunction { body, result } => {
                let Ty::Enum(sum) = result else {
                    return Err(self.unknown("an arithmetic boundary without a Result"));
                };
                self.checked.push(Arithmetic {
                    base: s.stack.len(),
                    error: sum.get().variants[1].fields[0].clone(),
                    failures: Paths::new(),
                });
                let mut ok = self.sequence(body, vec![s])?;
                let boundary = self.checked.pop().unwrap();
                if matches!(op, Op::CheckedBlock { .. }) {
                    for path in &mut ok {
                        let value = if path.stack.len() == boundary.base {
                            Fact::unknown()
                        } else {
                            path.pop()?.value
                        };
                        path.push(value.ok());
                    }
                }
                ok.extend(boundary.failures);
                return Ok(ok);
            }
            Op::CheckedArith {
                operation,
                ty,
                cleanup,
            } => {
                let boundary = self.checked.last().ok_or("missing arithmetic boundary")?;
                let (success, residual) = if *operation == crate::numeric::Checked::CallResult {
                    let result = s.pop()?.value;
                    let Ty::Enum(t) = ty else {
                        return Err(self.unknown("checked method result"));
                    };
                    let error = if let Some(error) = result.payload(1) {
                        error.convert(&t.get().variants[1].fields[0], &boundary.error)?
                    } else {
                        None
                    };
                    (result.payload(0), error)
                } else {
                    s.args(2)?;
                    (Some(Fact::unknown()), Some(Fact::unknown()))
                };
                if let Some(error) = residual {
                    let mut failure = s.clone();
                    failure.escaping = error.err();
                    self.unwind(&mut failure, boundary.base)?;
                    let prior = self.exit_reason.replace("arithmetic failure");
                    for mut path in self.sequence(cleanup, vec![failure])? {
                        let error = std::mem::take(&mut path.escaping);
                        path.push(error);
                        self.checked.last_mut().unwrap().failures.push(path);
                    }
                    self.exit_reason = prior;
                }
                let Some(value) = success else {
                    return Ok(Vec::new());
                };
                s.push(value);
            }
            Op::Match(arms) => {
                let test = s.pop()?.value;
                let mut out = Paths::new();
                for arm in arms.iter() {
                    let matches = match arm.pattern {
                        Pattern::Bool(b) => test.boolean().map(|n| n == b),
                        Pattern::Int { value, .. } => test
                            .integer()
                            .zip(super::operations::literal(value))
                            .map(|(x, y)| x == y),
                        Pattern::Wildcard => Some(true),
                        _ => None,
                    };
                    if matches != Some(false) {
                        out.extend(self.sequence(&arm.body, vec![s.clone()])?);
                    }
                    if matches == Some(true) {
                        break;
                    }
                }
                return Ok(out);
            }
            Op::If {
                then,
                elifs,
                otherwise,
            } => {
                let mut out = Paths::new();
                let mut pending = vec![s];
                for (condition, body) in std::iter::once((&[][..], then.as_ref())).chain(
                    elifs
                        .iter()
                        .map(|arm| (arm.condition.as_ref(), arm.body.as_ref())),
                ) {
                    let mut failed = Paths::new();
                    for mut branch in self.sequence(condition, pending)? {
                        let yes = branch.pop()?.value.boolean();
                        if yes != Some(false) {
                            out.extend(self.sequence(body, vec![branch.clone()])?);
                        }
                        if yes != Some(true) {
                            failed.push(branch);
                        }
                    }
                    pending = failed;
                }
                out.extend(self.sequence(otherwise, pending)?);
                return Ok(out);
            }
            Op::Loop { condition, body } => return self.repeat(condition, body, s),
            Op::Break | Op::Continue => {
                let Some(scope) = self.loops.last_mut() else {
                    return Err(self.error("missing loop for typed jump"));
                };
                if matches!(op, Op::Break) {
                    scope.breaks.push(s);
                } else {
                    scope.continues.push(s);
                }
                return Ok(Vec::new());
            }
            Op::Return => {
                self.leave(s, "return")?;
                return Ok(Vec::new());
            }
            Op::Unreachable => return Ok(Vec::new()),
            Op::Assumed(inner) | Op::Proved(inner, _) => return self.step(inner, s),
            Op::TailCall(_) | Op::TailCallIndirect(_) => {
                // Both the native tail ABI and the ordinary-call fallback
                // must be safe. Live arguments sit above the dying frame.
                let mut early = s.clone();
                for i in (0..early.locals.len()).rev() {
                    if i < self.f.sig.inputs.len() && matches!(slot_type(self.f, i), Ty::Ref(..)) {
                        continue;
                    }
                    self.drop_local(&mut early, i as u8, "tail call")?;
                }
                for path in self.operation(op, s)? {
                    self.leave(path, "return")?;
                }
                return Ok(Vec::new());
            }
            _ => return self.operation(op, s),
        }
        Ok(vec![s])
    }

    fn unwind(&mut self, s: &mut State, base: usize) -> Result<()> {
        while s.stack.len() > base {
            let item = s.pop()?;
            if item.place.is_none() {
                self.destroy(s, &item.value, &item.name(self.f), "partial initialization")?;
            }
        }
        Ok(())
    }

    fn repeat(&mut self, condition: &[Op], body: &[Op], mut entry: State) -> Result<Paths> {
        let range = Range::long(condition, &mut entry);
        let mut exits = Paths::new();
        for _ in 0..64 {
            let step = self.checker.steps;
            let mut head = entry.clone();
            if let Some(range) = &range {
                range.start(&mut head, step);
            }
            let mut entering = Paths::new();
            for mut path in self.sequence(condition, vec![head])? {
                let test = path.pop()?.value.boolean();
                if range.is_none() && test != Some(true) {
                    exits.push(path.clone());
                }
                if test != Some(false) {
                    entering.push(path);
                }
            }
            self.loops.push(Loop::default());
            let mut back = self.sequence(body, entering)?;
            let scope = self.loops.pop().unwrap();
            exits.extend(scope.breaks);
            exits = self.coalesce(exits)?;
            back.extend(scope.continues);
            // A decreasing compiler range count distinguishes successive
            // iterations. Join their back edges with one another, without
            // adding a fictitious zero-iteration path. Once any edge loses
            // the count, include the current head in the fixed point.
            let counted = range.is_none() && !back.is_empty()
                && entry.locals.iter().enumerate().any(|(i, slot)| {
                    matches!(slot.value.shape, Shape::Remaining(n) if (1..=lists::LIMIT).contains(&n) &&
                    back.iter().all(|p| p.locals[i].value.shape == Shape::Remaining(n - 1)))
                });
            let mut next = if counted {
                back.pop().unwrap()
            } else {
                entry.clone()
            };
            for path in &back {
                next.join(path)?;
            }
            if next == entry {
                if let Some(range) = &range
                    && !back.is_empty()
                {
                    range.finish(&mut entry, step, &back);
                    exits.push(entry);
                }
                return self.coalesce(exits);
            }
            entry = next;
        }
        Err(self.unknown("a loop whose allocator effects did not converge"))
    }
}
