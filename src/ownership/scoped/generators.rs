//! Track a suspended frame independently of the items it has already
//! published. Its position determines the next result and which writes
//! can remain in the caller when iteration stops.
use super::*;
use std::collections::BTreeMap;

// Bit i represents a path that has yielded i items. The last bit covers
// all later positions, so loops converge even for an infinite producer.
// A completed frame remains at the same final write on every later call.
const PREFIX: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Progress {
    active: u16,
    done: u16,
}

impl Default for Progress {
    fn default() -> Self {
        Self { active: 1, done: 0 }
    }
}

impl Progress {
    pub fn join(&mut self, other: Self) {
        self.active |= other.active;
        self.done |= other.done;
    }

    fn overlaps(self, other: Self) -> bool {
        self.active & other.active != 0 || self.done & other.done != 0
    }

    fn advance(&mut self) -> impl Iterator<Item = usize> + use<> {
        let bits = self.active;
        const REST: u16 = 1 << PREFIX;
        self.active = ((bits & (REST - 1)) << 1) | (bits & REST);
        (0..=PREFIX).filter(move |&i| bits & (1 << i) != 0)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Writes {
    writer: Id,
    target: memory::Place,
    outcomes: Vec<(Progress, Fact)>,
}

// A consuming helper can end an input frame whose destination is in its
// caller. A join may use the positions only if every path ended that frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Stops(BTreeMap<Id, Progress>);

impl Stops {
    pub fn instantiate(&mut self, actual: &[Id]) {
        self.0 = self
            .0
            .iter()
            .map(|(&id, &progress)| (actual[id], progress))
            .collect();
    }

    pub fn join(&mut self, other: &Self) {
        self.0.retain(|id, counts| {
            if let Some(next) = other.0.get(id) {
                counts.join(*next);
                true
            } else {
                false
            }
        });
    }
}

impl Frame<'_, '_> {
    pub(super) fn finish_writes(&self, s: &mut State, value: &Fact) -> Result<()> {
        if let Shape::Generator {
            progress,
            writer: Some(id),
            ..
        } = &value.shape
        {
            self.finish_writer(s, *id, *progress)?;
        }
        Ok(())
    }

    // A borrowed frame publishes its position through writes. Only
    // a by-value parameter can report the end of a frame.
    pub(super) fn finish_inputs(
        &self,
        s: &mut State,
        stops: Stops,
        args: &[Operand],
        f: &CompiledFn,
    ) -> Result<()> {
        for (writer, progress) in stops.0 {
            if args.iter().zip(&f.sig.inputs).any(|(arg, (_, ty))| {
                matches!(ty, Ty::Generator(_)) &&
                    matches!(arg.value.shape, Shape::Generator { writer: Some(id), .. } if id == writer)
            }) {
                self.finish_writer(s, writer, progress)?;
            }
        }
        Ok(())
    }

    fn finish_writer(&self, s: &mut State, id: Id, progress: Progress) -> Result<()> {
        if id < self.input_count {
            s.stops.0.insert(id, progress);
            return Ok(());
        }
        for i in 0..s.locals.len() {
            if let Some(writes) = s.locals[i].writes.take_if(|writes| writes.writer == id) {
                let mut possible = writes
                    .outcomes
                    .iter()
                    .filter(|(counts, _)| counts.overlaps(progress))
                    .map(|(_, value)| value);
                if let Some(first) = possible.next() {
                    let mut value = first.clone();
                    for other in possible {
                        value.join(other)?;
                    }
                    s.replace(&writes.target, value)?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Yields {
    values: Vec<Fact>,
    // Counts at which a resume can finish instead of yielding.
    returns: u16,
}

impl Yields {
    pub fn finish(&mut self, progress: Progress) -> Progress {
        self.returns |= progress.active;
        Progress {
            active: 0,
            done: progress.active,
        }
    }

    // At cancellation every earlier result can survive, including a
    // result no longer reachable through any subsequent next() call.
    pub fn dependencies(&self) -> Deps {
        let mut deps = Deps::new();
        for item in &self.values {
            include(&mut deps, item.all());
        }
        deps
    }

    pub fn escaping(&self) -> Fact {
        Fact::opaque(self.dependencies())
    }

    pub fn map(&mut self, f: &mut impl FnMut(Id, Option<&mut Trace>) -> Id) {
        for item in &mut self.values {
            item.map(f);
        }
    }

    fn merge(previous: &mut Fact, mut item: Fact) -> Result<()> {
        let from = item.owners();
        let to = previous.owners();
        if from.len() != to.len() {
            return Err("cannot prove the same ownership layout at a yield".into());
        }
        item.rename(&from, &to);
        previous.join(&item)
    }

    fn record(&mut self, index: usize, item: &Fact) -> Result<()> {
        if index == self.values.len() {
            self.values.push(item.clone());
            return Ok(());
        }
        let old = self.values.get_mut(index).ok_or("missing prior yield")?;
        Self::merge(old, item.clone())
    }

    pub fn join(&mut self, other: &Self) -> Result<()> {
        self.returns |= other.returns;
        for (index, item) in other.values.iter().enumerate() {
            self.record(index, item)?;
        }
        Ok(())
    }
}

impl Frame<'_, '_> {
    pub(super) fn suspend(&mut self, s: &mut State, ty: &Ty) -> Result<()> {
        let operand = s.pop()?;
        let mut item = operand.value;
        if item.local_reference() {
            return Err(self.unknown("yielding an optional reference"));
        }
        if item.controls() {
            if operand.place.is_some() || matches!(ty, Ty::Ref(..) | Ty::View(..)) {
                return Err(self.unknown("yielding a borrow of a controlled owner"));
            }
            // A consumer can drop the item immediately, before the next
            // resume. No earlier item or part of the suspended frame may
            // depend on its owners. Check this before binding fresh names.
            let mut retained = s.clone();
            retained.escaping = self.effect.yielded.escaping();
            self.destroy(&mut retained, &item, "yielded value", "yield transfer")?;
        }
        item.via(&self.at, "yielded from this frame");
        for index in s.progress.advance() {
            self.effect.yielded.record(index, &item)?;
        }
        // Dropping the suspended frame is possible at every yield. Earlier
        // items may survive it, even if execution never reaches a return.
        let mut cancelled = s.clone();
        cancelled.escaping = self.effect.yielded.escaping();
        for i in (0..cancelled.locals.len()).rev() {
            if i < self.f.sig.inputs.len() && matches!(slot_type(self.f, i), Ty::Ref(..)) {
                continue;
            }
            self.drop_local(&mut cancelled, i as u8, "generator cancellation")?;
        }
        self.record_exit(&cancelled, None, s.progress)
    }

    // Some(item) observes a suspension. Nothing observes a normal
    // return, including any writes after the final yield. Keep
    // both the result tag and the position in the same path through
    // helper calls, matches, and the exhaustion test in a for loop.
    pub(super) fn advance(&mut self, mut s: State, operand: &Operand) -> Result<Paths> {
        let target = operand.target()?;
        let mut frame = s.at(target)?.clone();
        let Shape::Generator {
            items,
            progress,
            writer,
        } = &mut frame.shape
        else {
            return Err(self.unknown("advancement of an unresolved generator"));
        };
        let mut paths = Paths::new();
        let done = progress.done | (progress.active & items.returns);
        progress.done = 0;
        progress.active &= (1 << items.values.len()) - 1;
        let mut possible = None;
        for index in progress.advance() {
            let item = items.values[index].clone();
            if let Some(previous) = &mut possible {
                Yields::merge(previous, item)?;
            } else {
                possible = Some(item);
            }
        }
        if done != 0 {
            let mut end = s.clone();
            let finished = Fact {
                own: frame.own.clone(),
                shape: Shape::Generator {
                    items: items.clone(),
                    writer: *writer,
                    progress: Progress { active: 0, done },
                },
            };
            end.replace(target, finished)?;
            end.push(Fact::variant(0, "None", Fact::unknown()));
            paths.push(end);
        }
        if let Some(mut item) = possible {
            s.replace(target, frame)?;
            let from = item.owners();
            let fresh: Vec<_> = from.iter().map(|_| self.fresh_id()).collect();
            item.rename(&from, &fresh);
            s.push(Fact::variant(1, "Some", item));
            paths.push(s);
        }
        Ok(paths)
    }

    pub(super) fn producer(
        &mut self,
        mut s: State,
        args: &[Operand],
        effect: Effect,
        f: &CompiledFn,
    ) -> Result<Paths> {
        let mut inputs = Vec::new();
        for (arg, (name, ty)) in args.iter().zip(&f.sig.inputs) {
            if matches!(ty, Ty::View(_, true)) {
                return Err(self.unknown("a mutable view in a generator"));
            }
            if matches!(ty, Ty::Ref(_, true)) {
                if arg.value.controls() {
                    return Err(self.unknown("exclusive generator access to a controlled owner"));
                }
                if arg.captures.iter().any(Option::is_some) {
                    return Err(self.unknown("mutable generator access to borrowed captures"));
                }
            }
            let input = if matches!(ty, Ty::Ref(_, false)) && arg.value.controls() {
                arg.value.borrowed()
            } else {
                arg.value.clone()
            };
            inputs.push((name.clone(), input));
        }
        // A generator can be dropped before its first resume. Its input
        // slots then release in reverse order. Require complete transfer of
        // any owner now, since a resume may also finish the frame.
        let unstarted = Fact::new(Shape::Environment(inputs));
        // A right supplied by the caller can be rebound at next() only
        // if ownership passed to the frame in full. An external alias
        // would also break immediate cancellation, checked just below.
        if effect
            .released
            .iter()
            .any(|id| !unstarted.any_owner(&mut |owner| owner == *id))
        {
            return Err(self.unknown("a generator releasing a borrowed allocator"));
        }
        self.destroy(
            &mut s,
            &unstarted,
            "frame",
            "unstarted generator cancellation",
        )?;
        // Publish the union first. If the caller drops this exact frame
        // with the destination untouched, it can select the outcomes at
        // that resume count. Losing track of the position or
        // accessing the destination in the meantime keeps the union.
        let mut writer = None;
        for (i, (arg, (_, ty))) in args.iter().zip(&f.sig.inputs).enumerate() {
            if !matches!(ty, Ty::Ref(_, true)) {
                continue;
            }
            let target = arg.target()?;
            let mut possible = s.at(target)?.clone();
            let mut outcomes = vec![(Progress::default(), possible.clone())];
            for edge in &effect.exits {
                let (_, written) = edge
                    .writes
                    .iter()
                    .find(|(slot, _)| *slot == i)
                    .ok_or("missing generator destination")?;
                if written.controls() {
                    return Err(self.unknown("an allocator transferred through a suspended write"));
                }
                let mut written = written.clone();
                if written != arg.value {
                    written.written_via(
                        &arg.value,
                        &self.at,
                        &format!(
                            "generator can write to `{}` before cancellation or return",
                            target.name(self.f)
                        ),
                    );
                }
                possible.join(&written)?;
                outcomes.push((edge.resumes, written));
            }
            if outcomes.iter().all(|(_, v)| *v == arg.value) {
                continue;
            }
            s.replace(target, possible)?;
            let id = *writer.get_or_insert_with(|| self.fresh_id());
            s.locals[target.slot as usize].writes = Some(Arc::new(Writes {
                writer: id,
                target: target.clone(),
                outcomes,
            }));
        }
        let mut frame = Fact::opaque(unstarted.all());
        frame.via(
            &self.at,
            "captured by this generator until the frame is released",
        );
        frame.shape = Shape::Generator {
            items: Arc::new(effect.yielded),
            progress: Progress::default(),
            writer,
        };
        s.push(frame);
        Ok(vec![s])
    }
}
