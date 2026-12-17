//! Closure captures and lexically joined workers. Scheduling and borrowing
//! eligibility have already been checked by Plenty. Cancellation does not
//! complete a thread or discharge its loans.
use super::*;
use crate::closure::ClosureType;
use crate::threading::ThreadOp;

impl Frame<'_, '_> {
    pub(super) fn capture(&self, c: &ClosureType, args: Vec<Operand>) -> Result<Operand> {
        let mut fields = Vec::new();
        let mut captures = Vec::new();
        for ((name, ty), arg) in c.captures.iter().zip(args) {
            if arg.value.local_reference() {
                return Err(self.unknown("capturing an optional reference"));
            }
            let borrowed = matches!(ty, Ty::Ref(..));
            if arg.value.controls() && matches!(ty, Ty::Ref(_, true)) {
                return Err(self.unknown("exclusive closure access to a controlled owner"));
            }
            if arg.captures.iter().any(Option::is_some) {
                return Err(self.unknown("nested borrowed closure environments"));
            }
            captures.push(if borrowed {
                Some(arg.target()?.clone())
            } else {
                None
            });
            let label = if name.starts_with("$scoped.") {
                "allocator"
            } else {
                name
            };
            let value = if borrowed && arg.value.controls() {
                arg.value.borrowed()
            } else {
                arg.value
            };
            fields.push((label.to_owned(), value));
        }
        Ok(Operand {
            value: Fact::new(Shape::Environment(fields)),
            captures,
            ..Operand::default()
        })
    }

    pub(super) fn closure(
        &mut self,
        s: State,
        c: &ClosureType,
        env: Operand,
        args: Vec<Operand>,
    ) -> Result<Paths> {
        if c.name.is_empty()
            || !matches!(&env.value.shape, Shape::Environment(fields) if fields.len() == c.captures.len())
        {
            return Err(self.unknown("a closure with unresolved captures"));
        }
        let mut inputs: Vec<_> = (0..c.captures.len())
            .map(|i| env.project(Part::Field(i), env.value.field(i)))
            .collect();
        inputs.extend(args);
        self.invoke(s, &c.name, inputs)
    }

    pub(super) fn thread(&mut self, mut s: State, op: &ThreadOp) -> Result<Paths> {
        match op {
            ThreadOp::Start(task, slot, discard) => {
                let mut args = s.args(task.inputs.len())?;
                let mut deps = Deps::new();
                for (arg, ty) in args.iter().zip(&task.inputs) {
                    if arg.value.controls() && matches!(ty, Ty::Ref(_, true)) {
                        return Err(self.unknown("exclusive worker access to a controlled owner"));
                    }
                    if arg.value.controls() && matches!(ty, Ty::Ref(_, false)) {
                        include(&mut deps, arg.value.borrowed().all());
                    } else {
                        include(&mut deps, arg.value.all());
                    }
                }
                let mut refusal = s.clone();
                let job = if !discard && task.owned_job().is_some() {
                    args[0].value.clone()
                } else {
                    // This is the native start-failure order, including a
                    // mixed borrowed/owned start and explicit drop_job().
                    refusal.stack.extend(args.iter().cloned());
                    for ty in task.inputs.iter().rev() {
                        let input = refusal.pop()?;
                        if !matches!(ty, Ty::Ref(..)) {
                            self.destroy(
                                &mut refusal,
                                &input.value,
                                &input.name(self.f),
                                "failed worker start",
                            )?;
                        }
                    }
                    Fact::unknown()
                };
                let error = Fact::fields([("job".into(), job), ("status".into(), Fact::unknown())]);
                refusal.push(Fact::variant(0, "Unavailable", error).err());
                // Apply writes on the successful start edge. The ordinary
                // loan checker prevents observation until Join or Finish.
                // Keep both the inputs and the unpublished output in task.
                let mut paths = if let Some(c) = &task.closure {
                    let env = args.remove(0);
                    let cleanup =
                        (task.owned_job().is_some() && !c.once).then(|| env.value.clone());
                    let mut paths = self.closure(s, c, env, args)?;
                    if let Some(env) = cleanup {
                        for path in &mut paths {
                            self.destroy(path, &env, "worker closure", "worker completion")?;
                        }
                    }
                    paths
                } else {
                    self.invoke(s, &task.worker, args)?
                };
                // A worker with no normal exit can still be started. The
                // parent runs up to the join with the inputs outstanding.
                if paths.is_empty() {
                    let mut running = refusal.clone();
                    running.pop()?;
                    if task.output != Ty::Unit {
                        running.push(Fact::unknown());
                    }
                    paths.push(running);
                }
                let mut started = vec![refusal];
                for mut path in paths {
                    let result = if task.output == Ty::Unit {
                        Fact::unknown()
                    } else {
                        path.pop()?.value
                    };
                    let mut live = Fact::opaque(deps.clone());
                    live.via(&self.at, "worker may retain this storage until join");
                    live.shape = Shape::Task(Box::new(result));
                    path.locals[*slot as usize] = Operand::new(live);
                    path.push(Fact::unknown().ok());
                    started.push(path);
                }
                return Ok(started);
            }
            ThreadOp::Join(task) => {
                let Shape::Task(result) = s.pop()?.value.shape else {
                    return Err(self.unknown("a task whose result could not be resolved"));
                };
                if task.output != Ty::Unit {
                    s.push(*result);
                }
            }
            ThreadOp::Finish(_, slot) => {
                // A successful explicit join previously moved the token.
                let handle = self.take(&mut s, *slot)?;
                self.destroy(
                    &mut s,
                    &handle.value,
                    &handle.name(self.f),
                    "automatic join",
                )?;
            }
            ThreadOp::AllocatorUse => {}
            _ => return Err(self.unknown("an unstructured or actor worker")),
        }
        Ok(vec![s])
    }
}
