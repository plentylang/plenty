//! Control flow over checked operations. Keep fallible effects separated
//! through tag tests (including the hidden reserve/insert tests in a
//! collection display). Join the backedge of a loop until no facts change.
use super::*;
use crate::op::Pattern;

impl Frame<'_, '_> {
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
                | Op::FieldMove(_) => continue,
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
            let same = |other: &&mut State| {
                path.stack.iter().zip(&other.stack).all(|(a, b)| {
                    a.value.tag() == b.value.tag()
                        && a.value.boolean() == b.value.boolean()
                        && a.value.integer() == b.value.integer()
                }) && path
                    .locals
                    .iter()
                    .zip(&other.locals)
                    .all(|(a, b)| a.value.tag() == b.value.tag())
            };
            if let Some(previous) = out.iter_mut().find(same) {
                previous.join(&path)?;
            } else {
                if out.len() >= 64 {
                    return Err(self.unknown("more than 64 simultaneous exit alternatives"));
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
                s.push(ok);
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
        let mut exits = Paths::new();
        for _ in 0..64 {
            let mut entering = Paths::new();
            for mut path in self.sequence(condition, vec![entry.clone()])? {
                let test = path.pop()?.value.boolean();
                if test != Some(true) {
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
            let counted = !back.is_empty()
                && entry.locals.iter().enumerate().any(|(i, slot)| {
                    matches!(slot.value.shape, Shape::Remaining(n) if n > 0 &&
                    back.iter().all(|p| p.locals[i].value.shape == Shape::Remaining(n - 1)))
                });
            let mut next = if counted {
                back.pop().unwrap()
            } else {
                entry.clone()
            };
            for path in back {
                next.join(&path)?;
            }
            if next == entry {
                return Ok(exits);
            }
            entry = next;
        }
        Err(self.unknown("a loop whose allocator effects did not converge"))
    }
}
