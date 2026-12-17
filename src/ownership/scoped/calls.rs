//! A summary is relative to the identities in its arguments (including the
//! implicit policy and closure environment). Arguments with the same shape
//! and alias relationships share it across unrelated provider instances.
use super::*;

impl Effect {
    fn record(&mut self, edge: Exit) -> Result<()> {
        let tag = edge.result.as_ref().and_then(Fact::tag);
        if let Some(old) = self
            .exits
            .iter_mut()
            .find(|e| e.result.as_ref().and_then(Fact::tag) == tag)
        {
            if let (Some(a), Some(b)) = (&mut old.result, &edge.result) {
                a.join(b)?;
            }
            for ((_, a), (_, b)) in old.writes.iter_mut().zip(&edge.writes) {
                a.join(b)?;
            }
        } else {
            self.exits.push(edge);
        }
        Ok(())
    }

    fn extend(&mut self, next: Self) -> Result<()> {
        for edge in next.exits {
            self.record(edge)?;
        }
        self.released.extend(next.released);
        if let Some(item) = next.yielded {
            self.item(item)?;
        }
        Ok(())
    }

    pub(super) fn item(&mut self, item: Fact) -> Result<()> {
        if let Some(previous) = &mut self.yielded {
            previous.join(&item)?;
        } else {
            self.yielded = Some(item);
        }
        Ok(())
    }
}

impl<'p> Checker<'p> {
    pub(super) fn infer(
        &mut self,
        name: &str,
        args: Vec<Fact>,
        inputs: &[(Id, Option<Trace>)],
    ) -> Result<Effect> {
        let (&name, &f) = self
            .functions
            .get_key_value(name)
            .ok_or_else(|| format!("unknown proof target `{name}`"))?;
        if args.len() != f.sig.inputs.len() {
            return Err(format!("invalid allocator arguments to `{name}`").into());
        }
        if let Some(entry) = self
            .cache
            .get(name)
            .and_then(|entries| entries.iter().find(|e| e.args == args))
        {
            return Ok(entry.effect.clone());
        }
        // An edge around a cycle reads the exits known so far. Recheck
        // every member affected by that assumption before caching any of it.
        if let Some((_, entry)) = self
            .active
            .iter_mut()
            .find(|(n, e)| *n == name && e.args == args)
        {
            entry.recursive = true;
            return Ok(entry.effect.clone());
        }
        if self.active.len() >= 48 {
            return Err(format!("allocator effects did not converge at `{name}`").into());
        }
        self.active.push((
            name,
            Entry {
                args,
                effect: Effect::default(),
                recursive: false,
            },
        ));
        for _ in 0..32 {
            let at = f.location.clone().unwrap_or(Position {
                file: f.origins.source.clone(),
                line: 1,
                column: 1,
            });
            let mut initial = State {
                locals: vec![Operand::default(); f.sig.inputs.len() + f.locals.len()],
                ..State::default()
            };
            for (slot, arg) in initial
                .locals
                .iter_mut()
                .zip(&self.active.last().unwrap().1.args)
            {
                slot.value.clone_from(arg);
            }
            let mut frame = Frame {
                checker: self,
                f,
                at,
                inputs,
                next: inputs.len(),
                effect: Effect::default(),
                loops: Vec::new(),
                checked: Vec::new(),
                exit_reason: None,
            };
            for path in frame.sequence(&f.body, vec![initial])? {
                frame.leave(path, "implicit return")?;
            }
            let effect = frame.effect;
            let (_, entry) = self.active.last_mut().unwrap();
            let before = entry.effect.clone();
            entry.effect.extend(effect)?;
            if !entry.recursive || entry.effect == before {
                let (_, done) = self.active.pop().unwrap();
                let result = done.effect.clone();
                if !self.active.iter().any(|(_, e)| e.recursive) {
                    let cache = self.cache.entry(name).or_default();
                    if cache.len() < 64 {
                        cache.push(done);
                    }
                }
                return Ok(result);
            }
        }
        Err(format!("recursive allocator effects did not converge at `{name}`").into())
    }
}

#[derive(Default)]
struct Identities {
    slots: HashMap<Id, Id>,
    actual: Vec<(Id, Option<Trace>)>,
}

impl Identities {
    fn normalize(&mut self, item: &Operand) -> Fact {
        let mut v = item.value.clone();
        v.map(&mut |id, trace| {
            let slot = *self.slots.entry(id).or_insert_with(|| {
                self.actual.push((id, None));
                self.actual.len() - 1
            });
            if let Some(t) = trace {
                self.actual[slot].1.get_or_insert_with(|| t.clone());
                *t = Trace::default();
            }
            slot
        });
        v
    }

    fn instantiate(&self, effect: &mut Effect, next: &mut Id) {
        let base = *next;
        let mut bind = |id: Id, trace: Option<&mut Trace>| {
            if let Some((actual, evidence)) = self.actual.get(id) {
                if let (Some(t), Some(source)) = (trace, evidence) {
                    t.inherit(source);
                }
                *actual
            } else {
                // A returned arena must have a different identity at every
                // call, even when both calls reused the same summary.
                let fresh = base + (id - self.actual.len());
                *next = (*next).max(fresh + 1);
                fresh
            }
        };
        for edge in &mut effect.exits {
            if let Some(v) = &mut edge.result {
                v.map(&mut bind);
            }
            for (_, v) in &mut edge.writes {
                v.map(&mut bind);
            }
        }
        if let Some(v) = &mut effect.yielded {
            v.map(&mut bind);
        }
        effect.released = effect
            .released
            .iter()
            .map(|&id| self.actual[id].0)
            .collect();
    }
}

pub(super) fn display<'a>(name: &'a str, f: &'a CompiledFn) -> &'a str {
    f.origins.display.as_deref().unwrap_or(name)
}

impl<'p> Frame<'_, 'p> {
    pub(super) fn leave(&mut self, mut s: State, reason: &str) -> Result<()> {
        let result = if self.f.generator.is_some() {
            self.effect.yielded.clone()
        } else if self.f.sig.outputs.is_empty() {
            None
        } else if s.escaping.shape != Shape::Empty {
            Some(std::mem::take(&mut s.escaping))
        } else {
            Some(s.pop()?.value)
        };
        if !s.stack.is_empty() {
            return Err(self.error("unexpected pending values on a typed exit"));
        }
        s.escaping = result.clone().unwrap_or_default();
        for i in (0..s.locals.len()).rev() {
            if matches!(slot_type(self.f, i), Ty::Ref(..)) && i < self.f.sig.inputs.len() {
                continue;
            }
            self.drop_local(&mut s, i as u8, reason)?;
        }
        let writes = self
            .f
            .sig
            .inputs
            .iter()
            .enumerate()
            .filter(|(_, (_, ty))| matches!(ty, Ty::Ref(_, true)))
            .map(|(i, _)| (i, s.locals[i].value.clone()))
            .collect();
        self.effect.record(Exit { result, writes })
    }

    pub(super) fn resolved(&self, name: &str) -> Result<&'p CompiledFn> {
        self.checker
            .functions
            .get(name)
            .copied()
            .ok_or_else(|| self.unknown(&format!("call to `{name}`")))
    }

    pub(super) fn invoke(&mut self, s: State, name: &str, args: Vec<Operand>) -> Result<Paths> {
        let f = self.resolved(name)?;
        let symbol = display(name, f);
        if args
            .iter()
            .any(|arg| matches!(arg.value.shape, Shape::Rows(_)))
        {
            return Err(self.unknown("passing a raw list cursor to another frame"));
        }
        if f.origins.standard_library || super::contracts::intrinsic(symbol) {
            return self.contract(s, symbol, args, f);
        }
        if f.sig
            .outputs
            .iter()
            .any(|ty| matches!(ty, Ty::Ref(_, true) | Ty::View(_, true)))
        {
            return Err(self.unknown("a returned mutable reference"));
        }
        let mut ids = Identities::default();
        let relative = args.iter().map(|x| ids.normalize(x)).collect();
        for (id, trace) in &mut ids.actual {
            if let Some((_, Some(source))) = self.inputs.get(*id) {
                trace.get_or_insert_default().inherit(source);
            }
        }
        let mut effect = self.checker.infer(name, relative, &ids.actual)?;
        ids.instantiate(&mut effect, &mut self.next);
        let label = symbol
            .split('[')
            .next()
            .unwrap_or(symbol)
            .trim_end_matches("$selected")
            .trim_end_matches("$dispatch");
        let label = if label.starts_with("__plenty_closure_") {
            "closure"
        } else {
            label
        };
        if f.generator.is_some() {
            return self.producer(s, &args, &effect, f);
        }
        // The callee checked its exclusive arguments at each destruction,
        // including exits on which they were only partly updated. Exclude
        // precisely those places from the caller check. Their pre-call
        // contents can already be gone, but sibling fields remain live.
        let mut external = None;
        if !effect.released.is_empty() {
            for (arg, (_, ty)) in args.iter().zip(&f.sig.inputs) {
                if matches!(ty, Ty::Ref(_, true)) {
                    let place = arg.target()?;
                    if s.at(place).is_ok_and(|value| value == &arg.value) {
                        external
                            .get_or_insert_with(|| s.clone())
                            .replace(place, Fact::default())?;
                    }
                }
            }
        }
        for id in effect.released {
            let owner = args
                .iter()
                .find(|item| matches!(item.value.shape, Shape::Arena(a) if a == id))
                .map_or_else(|| label.to_owned(), |arg| arg.name(self.f));
            self.check_release(
                external.as_ref().unwrap_or(&s),
                id,
                &owner,
                &format!("call to `{label}`"),
            )?;
            if id < self.inputs.len() {
                self.effect.released.insert(id);
            }
        }
        let mut paths = Vec::new();
        for mut edge in effect.exits {
            let mut path = s.clone();
            for (i, mut written) in edge.writes {
                let target = args[i].target()?;
                if written != args[i].value {
                    written.via(
                        &self.at,
                        &format!("`{label}` wrote to `{}`", target.name(self.f)),
                    );
                    for (n, capture) in args[i].captures.iter().enumerate() {
                        if let Some(place) = capture {
                            path.replace(place, written.field(n))?;
                        }
                    }
                    path.replace(target, written)?;
                }
            }
            if let Some(mut out) = edge.result.take() {
                if !label.starts_with("__plenty_") {
                    out.via(&self.at, &format!("`{label}` returned this backing"));
                }
                path.push(out);
            }
            paths.push(path);
        }
        Ok(paths)
    }
}
