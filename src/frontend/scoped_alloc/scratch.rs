//! A scratch block has an interface like a function. Its captured places
//! are read-only, and only plain data or a completed promotion can leave.
//! No allocator identity flows through locals, calls or collections.
use super::*;
use crate::threading::{self, ThreadOp};
#[path = "bulk.rs"]
mod bulk;

#[derive(Clone, Copy, PartialEq)]
enum Use {
    Capture,
    BulkCapture,
    Exit,
    Promote,
}

// Return the first type the boundary does not admit. Visit nominal types
// once, even for recursive inputs and diamonds of shared field types.
#[expect(
    clippy::mutable_key_type,
    reason = "nominal identity excludes the definition cell"
)]
fn unsupported(ty: &Ty, usage: Use) -> Option<Ty> {
    let mut pending = vec![ty.clone()];
    let mut seen = HashSet::default();
    while let Some(t) = pending.pop() {
        if !seen.insert(t.clone()) {
            continue;
        }
        let capture = matches!(usage, Use::Capture | Use::BulkCapture);
        let storage = matches!(usage, Use::Capture | Use::Promote);
        match &t {
            Ty::Bool | Ty::Unit | Ty::ByteStr => {}
            _ if t.is_numeric() => {}
            Ty::Range(element) => pending.push((**element).clone()),
            Ty::Array(element, _) if usage != Use::Promote || !t.managed() => {
                pending.push((**element).clone())
            }
            Ty::Class(c) if c.get().destructor.is_none() && !c.get().storage => {
                pending.extend(c.get().fields.iter().map(|(_, ty)| ty.clone()));
            }
            Ty::Enum(e) => {
                pending.extend(
                    e.get()
                        .variants
                        .iter()
                        .flat_map(|v| v.fields.iter().cloned()),
                );
            }
            Ty::Ref(element, false) | Ty::View(element, false) if capture => {
                pending.push((**element).clone())
            }
            Ty::Text if usage == Use::Capture => {}
            Ty::Str if storage => {}
            Ty::Box(element) | Ty::List(element) | Ty::Set(element) if storage => {
                pending.push((**element).clone())
            }
            Ty::Dict(key, value) if storage => pending.extend([(**key).clone(), (**value).clone()]),
            _ => return Some(t),
        }
    }
    None
}

pub(in crate::frontend) fn promotable(ty: &Ty, at: &Token) -> Result<()> {
    if let Some(field) = unsupported(ty, Use::Promote) {
        return Err(at.error(format!(
            "cannot promote `{ty}` out of scratch: `{field}` has no independent copy"
        )));
    }
    if ty.copy_facts().recursive {
        return Err(at.error(format!(
            "cannot promote recursive data `{ty}` out of scratch: extract the fields to keep"
        )));
    }
    Ok(())
}

fn promoted(e: &Expr) -> bool {
    matches!(&e.kind, Expression::Try(call) if matches!(&call.kind,
        Expression::Call(f, _) if f == "$scoped.promote"))
}

enum Exit {
    Result,
    Return,
    Propagation,
}

fn independent(ty: &Ty, at: &Token, exit: Exit) -> Result<()> {
    if let Some(field) = unsupported(ty, Use::Exit) {
        let detail = if field == *ty {
            String::new()
        } else {
            format!(" contains `{field}` and")
        };
        let kind = match exit {
            Exit::Result => "result",
            Exit::Return => "return",
            Exit::Propagation => "error propagated by `?`",
        };
        let can_copy = unsupported(ty, Use::Promote).is_none() && !ty.copy_facts().recursive;
        let advice = match (exit, can_copy) {
            (Exit::Propagation, true) => {
                "handle the error inside scratch or use `promote(value)?` on the complete result at the exit"
            }
            (Exit::Propagation, false) => {
                "handle the error inside scratch or translate it to allocation-independent data"
            }
            (_, true) => "use `promote(value)?` at the exit or return allocation-independent data",
            (_, false) => "return allocation-independent data or extract a promotable field",
        };
        return Err(at.error(format!(
            "scratch {kind} of type `{ty}`{detail} can retain storage: {advice}"
        )));
    }
    Ok(())
}

impl Lower<'_> {
    pub(in crate::frontend) fn scratch_depth(&self) -> usize {
        self.names
            .keys()
            .filter(|n| n.starts_with("$scratch.owner."))
            .count()
    }

    pub(in crate::frontend) fn scratch_return(
        &self,
        expr: Option<&Expr>,
        ty: &Type,
        at: &Token,
    ) -> Result<()> {
        let Some(ty) = ty else { return Ok(()) };
        let depth = self.scratch_depth();
        if depth == 0 {
            return Ok(());
        }
        if expr.is_some_and(promoted) {
            if depth > 1 {
                return Err(at.error(
                    "promotion crosses one scratch boundary: finish the inner scope first",
                ));
            }
            return promotable(ty, at);
        }
        independent(ty, at, Exit::Return)
    }

    pub(in crate::frontend) fn check_scratch(
        &mut self,
        at: &Token,
        start: usize,
        body: &[Stmt],
        ops: &mut [Op],
        result: &BlockResult,
    ) -> Result<()> {
        if let BlockResult::Continues(Some(ty)) = result {
            // Only the generated selection guard is transparent here.
            // A user's nested block has its own exit and cannot authorize
            // promotion across the enclosing scratch boundary.
            let tail = match body.last().unwrap() {
                Stmt {
                    kind: Statement::With { manager, body, .. },
                    ..
                } if matches!(&manager.kind, Expression::Call(name, _) if name == DISPATCH) => {
                    body.last().unwrap()
                }
                tail => tail,
            };
            if matches!(&tail.kind, Statement::Expr(e) if promoted(e)) {
                promotable(ty, &tail.at)?;
            } else {
                independent(ty, &tail.at, Exit::Result)?;
            }
        }

        // Slot numbers below this cutoff belong to the enclosing function.
        // Ordinary borrow checking prevents a mutable loan from being
        // manufactured through an admitted shared reference.
        let cutoff = self.parameters + start;
        let mut failure = None;
        let mut plain_inputs = true;
        threading::walk_sited(ops, &mut |op, position| {
            if failure.is_some() || position.is_some_and(|p| p.scope_end) {
                return;
            }
            let mut here = at.clone();
            if let Some(p) = position {
                here.line = p.line;
                here.column = p.column;
            }
            if let Op::Try { source, .. } = op
                && source.is_result()
            {
                let error = &source.get().variants[1].fields[0];
                if let Err(e) = independent(error, &here, Exit::Propagation) {
                    failure = Some(e);
                    return;
                }
            }
            if let Some(reason) = outside_effect(op) {
                failure = Some(here.error(format!("scratch cannot isolate {reason}")));
                return;
            }
            threading::function_references(op, &mut |name| {
                self.scratch_calls
                    .push((name.to_owned(), site(&here, false)));
            });
            let (slot, write) = match op {
                Op::LoadLocal(s) => (*s, false),
                Op::MoveLocal(s) | Op::StoreLocal(s) | Op::Next(s) | Op::EmptyLocal(s) => {
                    (*s, true)
                }
                Op::BorrowLocal(s, write) | Op::Access(s, write, _) => (*s, *write),
                _ => return,
            };
            if usize::from(slot) >= cutoff {
                return;
            }
            let name = self
                .slot_names
                .get(usize::from(slot))
                .and_then(|n| n.as_deref())
                .unwrap_or("temporary");
            if write {
                failure = Some(here.error(format!("scratch cannot modify or move outer binding `{name}`: capture it by shared borrow")));
                return;
            }
            if name.starts_with("$scoped.") {
                return;
            }
            let Some((ty, _)) = self.slot_type(slot) else {
                failure =
                    Some(here.error(format!("scratch cannot determine the type of `{name}`")));
                return;
            };
            if let Some(field) = unsupported(ty, Use::Capture) {
                failure = Some(here.error(format!(
                    "scratch cannot capture `{name}`: `{field}` is not read-only data"
                )));
            }
            // A shared view of plain samples cannot supply an owner to a
            // local collection. A view of strings or handles can.
            plain_inputs &= unsupported(ty, Use::BulkCapture).is_none();
        });
        if let Some(e) = failure {
            return Err(e);
        }
        if plain_inputs {
            bulk::candidate(ops);
        }
        Ok(())
    }
}

// Ordinary direct helpers can only observe arguments, their own locals and
// the effects below. Check each reachable body once, including callbacks
// named by lowering. This analysis carries no facts about argument values.
fn outside_effect(op: &Op) -> Option<&'static str> {
    use crate::foreign::{Intrinsic, Target};

    match op {
        // Issue #1108. Materializing a borrowed class can skip the
        // receiver's cleanup. Direct calls borrow the place in situ.
        Op::ReadRef(ty @ Ty::Class(_)) if ty.managed() => {
            Some("a materialized class borrow (call the method directly on its owner)")
        }
        Op::Thread(ThreadOp::AllocatorUse | ThreadOp::AllocatorProvider(_)) => None,
        Op::Thread(_)
        | Op::Channel(_)
        | Op::Executor(_)
        | Op::Mutex(_)
        | Op::Atomic(_)
        | Op::Control(_) => Some("shared state or escaping work"),
        // Thin calls can only target a function address produced in the
        // checked call tree. Captures admit no functions, and function_references
        // visits every address, even one passed through an ordinary helper.
        Op::BoxedCallableCall(..) | Op::ProtocolBoxCall(..) => Some("an indirect call"),
        Op::Next(_) | Op::Yield(_) | Op::Collection(CollectionOp::Next(_)) => {
            Some("a suspended computation")
        }
        // Only the allocator primitives and compiler-generated slot moves
        // have a local ownership contract. Other intrinsics can reach state
        // outside the block even when they are implemented without a call.
        Op::ForeignCall { declaration, .. } => match &declaration.target {
            Target::Intrinsic(i)
                if matches!(
                    **i,
                    Intrinsic::SlotPut
                        | Intrinsic::Scratch { .. }
                        | Intrinsic::SlotTake
                        | Intrinsic::AllocatorRegister(_)
                        | Intrinsic::AllocatorCommit
                        | Intrinsic::AllocatorBlockTake
                        | Intrinsic::Allocator { .. }
                ) =>
            {
                None
            }
            _ => Some("a foreign call"),
        },
        _ => None,
    }
}

pub(in crate::frontend) fn check_calls(ops: &[Op], bulk: bool) -> Result<()> {
    let mut pending = Vec::new();
    for op in ops {
        if let Op::DefineFn(_, f) = op {
            for (name, site) in &f.origins.scratch_calls {
                pending.push((
                    name.as_str(),
                    Position {
                        file: f.origins.source.clone(),
                        line: site.line,
                        column: site.column,
                    },
                ));
            }
        }
    }
    if pending.is_empty() {
        return Ok(());
    }
    let functions: HashMap<_, _> = ops
        .iter()
        .filter_map(|op| match op {
            Op::DefineFn(name, f) => Some((name.as_str(), &**f)),
            _ => None,
        })
        .collect();
    let mut seen = HashSet::default();
    while let Some((name, at)) = pending.pop() {
        if !seen.insert(name) {
            continue;
        }
        let Some(f) = functions.get(name) else {
            return Err(Box::new(Diagnostic::new(
                Some(at),
                format!("scratch cannot inspect `{name}`"),
            )));
        };
        let mut failure = None;
        threading::walk(&f.body, &mut |op| {
            if failure.is_some() {
                return;
            }
            failure = outside_effect(op);
            threading::function_references(op, &mut |child| {
                if let Some((key, _)) = functions.get_key_value(child) {
                    pending.push((*key, at.clone()));
                } else {
                    failure = Some("a call without a body");
                }
            });
        });
        if let Some(reason) = failure {
            let callee = source_name(f.origins.display.as_deref().unwrap_or(name));
            let label = if callee.starts_with("__plenty_anonymous_") {
                "an anonymous function".to_owned()
            } else {
                format!("`{}`", crate::record::method_display(callee))
            };
            return Err(Box::new(Diagnostic::new(
                Some(at),
                format!("scratch cannot isolate {reason} in {label}"),
            )));
        }
    }
    if bulk {
        bulk::certify(&functions);
    }
    Ok(())
}
