//! A summary is relative to the identities in its arguments (including the
//! implicit policy and closure environment). Arguments with the same shape
//! and alias relationships share it across unrelated provider instances.
use super::*;

impl Effect {
    fn record(&mut self, edge: Exit) -> Result<()> {
        let tag = edge.result.as_ref().and_then(Fact::tag);
        if let Some(old) = self.exits.iter_mut().find(|e| {
            // A failed initializer can leave an empty destination or
            // transfer its arena before a later step fails. Each exit
            // requires the corresponding partial field cleanup.
            e.result.as_ref().and_then(Fact::tag) == tag
                && e.resumes == edge.resumes
                && e.result
                    .as_ref()
                    .zip(edge.result.as_ref())
                    .is_none_or(|(a, b)| a.same_owners(b))
                && e.writes
                    .iter()
                    .zip(&edge.writes)
                    .all(|((_, a), (_, b))| a.same_owners(b))
        }) {
            old.stops.join(&edge.stops);
            if let (Some(a), Some(b)) = (&mut old.result, &edge.result) {
                a.join(b)?;
            }
            for ((_, a), (_, b)) in old.writes.iter_mut().zip(&edge.writes) {
                a.join(b)?;
            }
        } else {
            if self.exits.len() >= MAX_PATHS {
                return Err("too many allocator effect alternatives".into());
            }
            self.exits.push(edge);
        }
        Ok(())
    }

    fn extend(&mut self, next: Self) -> Result<()> {
        for edge in next.exits {
            self.record(edge)?;
        }
        self.released.extend(next.released);
        self.yielded.join(&next.yielded)
    }
}

impl<'p> Checker<'p> {
    pub(super) fn infer(
        &mut self,
        name: &str,
        args: Vec<Fact>,
        input_count: usize,
        evidence: &[Trace],
    ) -> Result<Effect> {
        self.infer_at(name, args, input_count, evidence, None)
    }

    fn infer_at(
        &mut self,
        name: &str,
        args: Vec<Fact>,
        input_count: usize,
        evidence: &[Trace],
        forwarded_at: Option<&Position>,
    ) -> Result<Effect> {
        let (&name, &f) = self
            .functions
            .get_key_value(name)
            .ok_or_else(|| format!("unknown proof target `{name}`"))?;
        if args.len() != f.sig.inputs.len() {
            return Err(format!("invalid allocator arguments to `{name}`").into());
        }
        let matches = |e: &Entry| e.args == args && e.forwarded_at.as_ref() == forwarded_at;
        if let Some(entry) = self
            .cache
            .get(name)
            .and_then(|entries| entries.iter().find(|e| matches(e)))
        {
            return Ok(entry.effect.clone());
        }
        // An edge around a cycle reads the exits known so far. Recheck
        // every member affected by that assumption before caching any of it.
        if let Some((_, entry)) = self
            .active
            .iter_mut()
            .find(|(n, e)| *n == name && matches(e))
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
                forwarded_at: forwarded_at.cloned(),
                effect: Effect::default(),
                recursive: false,
            },
        ));
        for _ in 0..32 {
            let mut at = f.location.clone().unwrap_or(Position {
                file: f.origins.source.clone(),
                line: 1,
                column: 1,
            });
            if let Some(Source::Wrapper { file, .. }) = f.origins.scoped_source.as_deref() {
                at.file.clone_from(file);
            }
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
                constructor: super::contracts::constructor(display(name, f)),
                at,
                forwarded_at,
                input_count,
                evidence,
                next: input_count,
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
    actual: Vec<Id>,
    evidence: Vec<Trace>,
}

impl Identities {
    fn normalize(&mut self, item: &Operand) -> Fact {
        let mut v = item.value.clone();
        v.map(&mut |id, trace| {
            let slot = *self.slots.entry(id).or_insert_with(|| {
                self.actual.push(id);
                self.actual.len() - 1
            });
            if let Some(t) = trace {
                let input = self.evidence.len();
                self.evidence.push(std::mem::take(t));
                t.input = Some(input);
            }
            slot
        });
        v
    }

    fn instantiate(&self, effect: &mut Effect, next: &mut Id) {
        let base = *next;
        let mut bind = |id: Id, trace: Option<&mut Trace>| {
            // A resume can give an incoming item a fresh owner identity.
            // Its allocation site remains relative to the generator
            // argument even after that renaming.
            if let Some(t) = trace {
                t.inherit(&self.evidence);
            }
            if let Some(actual) = self.actual.get(id) {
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
            edge.stops.instantiate(&self.actual);
            if let Some(v) = &mut edge.result {
                v.map(&mut bind);
            }
            for (_, v) in &mut edge.writes {
                v.map(&mut bind);
            }
        }
        effect.yielded.map(&mut bind);
        effect.released = effect.released.iter().map(|&id| self.actual[id]).collect();
    }
}

pub(super) fn display<'a>(name: &'a str, f: &'a CompiledFn) -> &'a str {
    f.origins.display.as_deref().unwrap_or(name)
}

impl<'p> Frame<'_, 'p> {
    pub(super) fn leave(&mut self, mut s: State, reason: &str) -> Result<()> {
        let result = if self.f.generator.is_some() {
            Some(self.effect.yielded.escaping())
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
        let resumes = if self.f.generator.is_some() {
            self.effect.yielded.finish(s.progress)
        } else {
            Progress::default()
        };
        self.record_exit(&s, result, resumes)
    }

    pub(super) fn record_exit(
        &mut self,
        s: &State,
        result: Option<Fact>,
        resumes: Progress,
    ) -> Result<()> {
        // A constructor is allowed to give a fresh registration a
        // destruction right. It cannot confer one on a retained share.
        if let Some(name) = self.constructor
            && let Some(success) = result.as_ref().and_then(|v| v.payload(0))
            && !matches!(success.shape, Shape::Arena(id) if id >= self.input_count)
        {
            return Err(self.error(format!(
                "`{name}` must return a newly registered allocator on success"
            )));
        }
        let writes: Vec<_> = self
            .f
            .sig
            .inputs
            .iter()
            .enumerate()
            .filter(|(_, (_, ty))| matches!(ty, Ty::Ref(_, true)))
            .map(|(i, _)| (i, s.locals[i].value.clone()))
            .collect();
        if result.as_ref().is_some_and(Fact::local_reference)
            || writes.iter().any(|(_, v)| v.local_reference())
        {
            return Err(self.unknown("an escaping optional reference"));
        }
        // A generator publishes items through yield. Only its argument
        // writes can distinguish cancellation and normal frame teardown.
        let result = if self.f.generator.is_some() {
            None
        } else {
            result
        };
        let resumes = if self.f.generator.is_some() && !writes.is_empty() {
            resumes
        } else {
            Progress::default()
        };
        self.effect.record(Exit {
            result,
            writes,
            stops: s.stops.clone(),
            resumes,
        })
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
        if args.iter().any(|arg| arg.value.local_reference()) {
            return Err(self.unknown("passing an optional reference to another frame"));
        }
        if args
            .iter()
            .any(|arg| matches!(arg.value.shape, Shape::Rows(_)))
        {
            return Err(self.unknown("passing a raw list cursor to another frame"));
        }
        if let Some(contract) = self.contract_name(&s, symbol, f)? {
            return self.contract(s, symbol, &contract, args, f);
        }
        if f.sig.outputs.iter().any(Ty::carries_mutable_loan) {
            return Err(self.unknown("a returned mutable reference"));
        }
        let spelling = super::tables::formatted_key(f, &args);
        let mut ids = Identities::default();
        let relative = args.iter().map(|x| ids.normalize(x)).collect();
        // A failure inside the callee needs absolute sites. Its reusable
        // summary keeps only relative indices and binds them one frame at
        // a time, so later calls can reuse it at different source lines.
        let mut evidence = ids.evidence.clone();
        for trace in &mut evidence {
            trace.inherit(self.evidence);
        }
        let forwarded_at = matches!(
            f.origins.scoped_source.as_deref(),
            Some(Source::Wrapper { .. })
        )
        .then_some(&self.at);
        let mut effect =
            self.checker
                .infer_at(name, relative, ids.actual.len(), &evidence, forwarded_at)?;
        let label = match f.origins.scoped_source.as_deref() {
            Some(Source::Wrapper { callee, .. }) => self
                .checker
                .functions
                .get(callee.as_str())
                .map_or(callee.as_str(), |target| display(callee, target)),
            _ => symbol,
        };
        let family = super::contracts::family(label);
        let label = family
            .trim_end_matches("$selected")
            .trim_end_matches("$dispatch");
        let support = match label {
            "$scoped.current" => Some("current"),
            "$scoped.box" => Some("Box"),
            "spike_detach" => Some("detached_copy"),
            _ => super::contracts::constructor(label),
        };
        // Remap acquisitions while inputs are still relative. A library
        // helper can publish its storage by writing into a borrowed list
        // as well as by returning a new owner. Preserve user callbacks.
        if (support.is_some()
            || f.origins.standard_library
            || symbol.starts_with("__plenty_sorted"))
            && let Some(start) = &f.location
        {
            for edge in &mut effect.exits {
                for value in edge
                    .result
                    .iter_mut()
                    .chain(edge.writes.iter_mut().map(|(_, v)| v))
                {
                    value.traces(|_, trace| {
                        for at in [&mut trace.creation, &mut trace.selection]
                            .into_iter()
                            .flatten()
                        {
                            if at.file == start.file && at.line >= start.line {
                                at.clone_from(&self.at);
                            }
                        }
                    });
                }
            }
        }
        ids.instantiate(&mut effect, &mut self.next);
        let label = support.unwrap_or_else(|| {
            if label.starts_with("__plenty_closure_") {
                "closure"
            } else {
                label
            }
        });
        if f.generator.is_some() {
            return self.producer(s, &args, effect, f);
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
            if id < self.input_count {
                self.effect.released.insert(id);
            }
        }
        let mut paths = Vec::new();
        for mut edge in effect.exits {
            let mut path = s.clone();
            for (i, mut written) in edge.writes {
                let target = args[i].target()?;
                if written != args[i].value {
                    // Report the caller's operation, keeping intermediate
                    // library initializers out of the user's trace.
                    if !self.f.origins.standard_library {
                        written.written_via(
                            &args[i].value,
                            &self.at,
                            &format!("`{label}` wrote to `{}`", target.name(self.f)),
                        );
                    }
                    for (n, capture) in args[i].captures.iter().enumerate() {
                        if let Some(place) = capture {
                            path.replace(place, written.field(n))?;
                        }
                    }
                    path.replace(target, written)?;
                }
            }
            self.finish_inputs(&mut path, edge.stops, &args, f)?;
            if let Some(mut out) = edge.result.take() {
                // Only refine the spelling on success. The formatter's
                // actual finish call determines which backing survives.
                if let Some(shape) = &spelling
                    && let Shape::Variants(arms) = &mut out.shape
                    && let Some((_, text)) = arms.get_mut(&0)
                {
                    text.shape = shape.clone();
                }
                if !self.f.origins.standard_library && !label.starts_with("__plenty_") {
                    out.via(&self.at, &format!("`{label}` returned this backing"));
                }
                path.push(out);
            }
            paths.push(path);
        }
        Ok(paths)
    }
}
