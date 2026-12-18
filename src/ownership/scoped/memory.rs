//! Places come from the resolved borrow, projection, and move operations.
//! Slot numbers are stable, including in unnamed compiler temporaries.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Field(usize),
    Variant(usize),
    Element(Option<i64>),
    Key(tables::Key),
    // A numeric or Boolean value at an unknown dictionary key.
    // It carries no storage, but a write can change future branches.
    ScalarValue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub slot: u8,
    pub path: Vec<Part>,
}

impl Place {
    pub fn local(slot: u8) -> Self {
        Self {
            slot,
            path: Vec::new(),
        }
    }

    pub fn project(mut self, part: Part) -> Self {
        self.path.push(part);
        self
    }

    pub fn name(&self, f: &CompiledFn) -> String {
        let mut name = local_name(f, self.slot);
        let mut ty = slot_type(f, self.slot as usize).clone();
        for part in &self.path {
            if let Ty::Ref(inner, _) = &ty {
                ty = (**inner).clone();
            }
            match (part, &ty) {
                (Part::Field(i), Ty::Class(c)) => {
                    let class = c.get();
                    let field = &class.fields[*i];
                    name.push_str(&format!(".{}", field.0));
                    // Use the declaration order, even after field moves.
                    ty = field.1.clone();
                }
                (Part::Element(index), _) => {
                    if let Some(i) = index {
                        name.push_str(&format!("[{i}]"));
                    } else {
                        name.push_str("[..]");
                    }
                    if let Ty::List(element) = &ty {
                        ty = (**element).clone();
                    }
                }
                (Part::Key(index), _) => {
                    name.push_str(&index.index());
                    if let Ty::Dict(_, value) = &ty {
                        ty = (**value).clone();
                    }
                }
                (Part::ScalarValue, _) => name.push_str("[..]"),
                (Part::Field(i), _) => name.push_str(&format!(".{i}")),
                (Part::Variant(_), _) => {}
            }
        }
        name
    }
}

pub(super) fn local_name(f: &CompiledFn, slot: u8) -> String {
    f.origins
        .names
        .get(slot as usize)
        .and_then(|n| n.as_deref())
        .map_or_else(
            || format!("temporary #{slot}"),
            |name| {
                if name == "__plenty_instance"
                    && let Ty::Class(c) = slot_type(f, slot as usize)
                {
                    format!("partly initialized {}", c.name)
                } else {
                    name.to_owned()
                }
            },
        )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Operand {
    pub value: Fact,
    // Address to which writes must flow. Moves detach it and only keep
    // the source place for the diagnostic.
    pub place: Option<Place>,
    pub moved: Option<Place>,
    // Targets of borrowed closure captures in this frame, in field order.
    pub captures: Vec<Option<Place>>,
    // At a branch join there may be several possible referents. Reading
    // their union is safe. Writing to a made-up local would lose the effect.
    pub uncertain_target: bool,
    // Copies can share a discriminant even though each has its own
    // cleanup. The step that first read the value is unique in this
    // frame. Equal shapes alone say nothing about later tag tests.
    pub shared_tag: Option<usize>,
    // Exists only on the original local receiving a generator's writes.
    // An intervening access or a different history at a join discards it.
    pub writes: Option<Arc<generators::Writes>>,
}

impl Operand {
    pub fn new(value: Fact) -> Self {
        Self {
            value,
            ..Self::default()
        }
    }

    pub fn target(&self) -> Result<&Place> {
        if self.uncertain_target {
            return Err("cannot prove a unique target of a borrowed write".into());
        }
        self.place
            .as_ref()
            .ok_or_else(|| "cannot prove the destination of an indirect write".into())
    }

    pub fn name(&self, f: &CompiledFn) -> String {
        self.moved
            .as_ref()
            .or(self.place.as_ref())
            .map_or_else(|| "temporary".into(), |p| p.name(f))
    }

    pub fn project(&self, part: Part, value: Fact) -> Self {
        let borrowed = match &part {
            Part::Field(i) => self.captures.get(*i).and_then(Option::as_ref),
            _ => None,
        };
        Self {
            value,
            place: borrowed
                .cloned()
                .or_else(|| self.place.clone().map(|p| p.project(part.clone()))),
            moved: self.moved.clone().map(|p| p.project(part)),
            captures: vec![],
            uncertain_target: self.uncertain_target,
            shared_tag: None,
            writes: None,
        }
    }

    fn join(&mut self, other: &Self) -> Result<()> {
        self.uncertain_target |= other.uncertain_target;
        if self.shared_tag != other.shared_tag {
            self.shared_tag = None;
        }
        if self.writes != other.writes {
            self.writes = None;
        }
        if self.captures != other.captures {
            if self.value.shape == Shape::Empty {
                self.captures.clone_from(&other.captures);
            } else if other.value.shape != Shape::Empty {
                return Err("unresolved borrowed closure targets".into());
            }
        }
        if self.place != other.place {
            if self.value.shape == Shape::Empty {
                self.place.clone_from(&other.place);
            } else if other.value.shape != Shape::Empty {
                self.place = None;
                self.uncertain_target = true;
            }
        }
        if self.moved != other.moved {
            self.moved = None;
        }
        self.value.join(&other.value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    pub manager: u8,
    pub binding: Option<u8>,
    pub deps: Deps,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct State {
    pub locals: Vec<Operand>,
    pub stack: Vec<Operand>,
    pub active: Vec<Selection>,
    pub escaping: Fact,
    pub progress: Progress,
    pub stops: Stops,
}

impl State {
    pub fn pop(&mut self) -> Result<Operand> {
        self.stack
            .pop()
            .ok_or_else(|| "missing typed allocator proof operand".into())
    }

    pub fn args(&mut self, n: usize) -> Result<Vec<Operand>> {
        let index = self
            .stack
            .len()
            .checked_sub(n)
            .ok_or("missing typed arguments")?;
        Ok(self.stack.split_off(index))
    }

    pub fn push(&mut self, value: Fact) {
        self.stack.push(Operand::new(value));
    }

    pub fn expose(&mut self, value: Fact) -> Result<()> {
        if let Shape::Referent(place) = value.shape {
            let current = self.at(&place)?.clone();
            self.stack.push(Operand {
                place: Some(place),
                ..Operand::new(current)
            });
        } else {
            self.push(value);
        }
        Ok(())
    }

    pub fn at(&self, place: &Place) -> Result<&Fact> {
        let mut v = &self.locals[place.slot as usize].value;
        for part in &place.path {
            v = match (part, &v.shape) {
                (Part::Field(i), Shape::Fields(fields) | Shape::Environment(fields)) => {
                    fields.get(*i).map(|p| &p.1)
                }
                (Part::Variant(i), Shape::Variants(arms)) => arms.get(i).map(|p| &p.1),
                (Part::Element(i), Shape::List(xs)) => xs.known(*i).map(|i| &xs.tail[i]),
                (Part::Key(k), Shape::Table(table)) if table.exact(k) => {
                    Some(&table.entries[k].value)
                }
                (Part::ScalarValue, Shape::Table(_)) => {
                    static UNKNOWN: std::sync::LazyLock<Fact> =
                        std::sync::LazyLock::new(Fact::unknown);
                    Some(&*UNKNOWN)
                }
                _ => None,
            }
            .ok_or("cannot prove the identity of a projected allocator place")?;
        }
        Ok(v)
    }

    pub fn replace(&mut self, place: &Place, value: Fact) -> Result<Fact> {
        let local = &mut self.locals[place.slot as usize];
        local.writes = None;
        local.shared_tag = None;
        let mut v = &mut local.value;
        for (n, part) in place.path.iter().enumerate() {
            v = match (part, &mut v.shape) {
                (Part::Field(i), Shape::Fields(fields) | Shape::Environment(fields)) => {
                    fields.get_mut(*i).map(|p| &mut p.1)
                }
                (Part::Variant(i), Shape::Variants(arms)) => arms.get_mut(i).map(|p| &mut p.1),
                (Part::Element(i), Shape::List(xs)) => {
                    if n + 1 == place.path.len() {
                        return xs.replace(*i, value);
                    }
                    xs.known(*i).map(|i| &mut xs.tail[i])
                }
                (Part::Key(k), Shape::Table(table)) => {
                    if !table.exact(k) {
                        return Err("cannot prove the destination of a dictionary write".into());
                    }
                    table.entries.get_mut(k).map(|e| &mut e.value)
                }
                (Part::ScalarValue, Shape::Table(table)) if n + 1 == place.path.len() => {
                    if value.controls() || !value.all().is_empty() {
                        return Err("cannot store an owner through an unknown scalar key".into());
                    }
                    for entry in table.entries_mut() {
                        entry.value = Fact::unknown();
                    }
                    return Ok(Fact::unknown());
                }
                _ => None,
            }
            .ok_or("cannot prove the destination of a projected write")?;
        }
        Ok(std::mem::replace(v, value))
    }

    pub fn read(&mut self, slot: u8, step: usize) -> Result<Operand> {
        let place = self.locals[slot as usize]
            .place
            .clone()
            .unwrap_or_else(|| Place::local(slot));
        // A loan can end before the generator is dropped. A subsequent
        // caller operation must never be undone by frame cleanup.
        self.locals[place.slot as usize].writes = None;
        let mut value = self.at(&place)?.clone();
        let shared_tag = if place.path.is_empty()
            && !self.locals[slot as usize].uncertain_target
            && matches!(&value.shape, Shape::Variants(arms) if arms.len() > 1)
        {
            Some(
                *self.locals[place.slot as usize]
                    .shared_tag
                    .get_or_insert(step),
            )
        } else {
            None
        };
        let local = &self.locals[slot as usize];
        if let Shape::Environment(items) = &mut value.shape {
            for ((_, item), target) in items.iter_mut().zip(&local.captures) {
                if let Some(target) = target {
                    let current = self.at(target)?;
                    if current.controls() {
                        *item = current.borrowed();
                    } else {
                        item.clone_from(current);
                    }
                }
            }
        }
        Ok(Operand {
            value,
            place: Some(place),
            moved: None,
            captures: local.captures.clone(),
            uncertain_target: local.uncertain_target,
            shared_tag,
            writes: None,
        })
    }

    // Narrow the tag of each surviving copy, never its payload or its
    // ownership. A new assignment or a write through a loan severs the
    // relationship even if the new value has exactly the same shape.
    pub fn refine_tag(&mut self, item: &Operand, tag: usize) -> Result<()> {
        if let Some(origin) = item.shared_tag {
            for other in self.locals.iter_mut().chain(&mut self.stack) {
                if other.shared_tag == Some(origin)
                    && let Shape::Variants(arms) = &mut other.value.shape
                    && arms.contains_key(&tag)
                {
                    arms.retain(|&key, _| key == tag);
                }
            }
        } else if let Some(place) = &item.place
            && !item.uncertain_target
            && let Ok(current) = self.at(place)
            && current == &item.value
        {
            let mut selected = current.clone();
            if let Shape::Variants(arms) = &mut selected.shape {
                arms.retain(|&key, _| key == tag);
                self.replace(place, selected)?;
            }
        }
        Ok(())
    }

    pub fn join(&mut self, other: &Self) -> Result<()> {
        if self.stack.len() != other.stack.len() || self.active != other.active {
            return Err("cannot prove a consistent stack or selection across paths".into());
        }
        self.progress.join(other.progress);
        self.stops.join(&other.stops);
        for (a, b) in self
            .locals
            .iter_mut()
            .zip(&other.locals)
            .chain(self.stack.iter_mut().zip(&other.stack))
        {
            a.join(b)?;
        }
        self.escaping.join(&other.escaping)
    }
}

impl Frame<'_, '_> {
    pub fn take(&self, s: &mut State, slot: u8) -> Result<Operand> {
        let mut item = std::mem::take(&mut s.locals[slot as usize]);
        item.writes = None;
        item.moved.get_or_insert_with(|| Place::local(slot));
        self.movable(s, &item)?;
        Ok(item)
    }

    pub fn movable(&self, s: &State, item: &Operand) -> Result<()> {
        if item
            .value
            .any_owner(&mut |id| s.active.iter().any(|a| a.deps.contains_key(&id)))
        {
            return Err(self.error(format!(
                "cannot move `{}` during an active selection",
                item.name(self.f)
            )));
        }
        Ok(())
    }

    pub fn store(&mut self, s: &mut State, i: u8, mut item: Operand) -> Result<()> {
        let label = local_name(self.f, i);
        let ty = slot_type(self.f, i as usize);
        if label.starts_with("$scoped.")
            && matches!(ty, Ty::Ref(..))
            && let Some(a) = s.active.last_mut()
        {
            a.binding = Some(i);
            a.deps = item.value.provider(&self.at);
            for t in a.deps.values_mut() {
                t.selection = Some(self.at.clone());
            }
            item.value = Fact::opaque(a.deps.clone());
            item.place = None;
        }
        // Display lowering gives the collection inside a temporary Ok a
        // second handle while it fills the buffer. Mutations of that handle
        // reach the result. Ordinary user assignments transfer the value.
        let display = item.place.as_ref().is_some_and(|p| {
            matches!(p.path.last(), Some(Part::Variant(0)))
                && matches!(ty, Ty::List(_) | Ty::Dict(..) | Ty::Set(_))
                && self
                    .f
                    .origins
                    .names
                    .get(i as usize)
                    .is_none_or(Option::is_none)
                && self
                    .f
                    .origins
                    .names
                    .get(p.slot as usize)
                    .is_none_or(Option::is_none)
        });
        if !matches!(ty, Ty::Ref(..)) && !display {
            item.place = None;
            item.uncertain_target = false;
        }
        if self
            .f
            .origins
            .names
            .get(i as usize)
            .is_some_and(Option::is_some)
        {
            item.moved = None;
        }
        let old = std::mem::replace(&mut s.locals[i as usize], item);
        if ty.managed() && old.place.is_none() {
            self.destroy(s, &old.value, &label, "replacement")?;
        }
        Ok(())
    }

    pub fn drop_local(&mut self, s: &mut State, slot: u8, reason: &str) -> Result<()> {
        let local = std::mem::take(&mut s.locals[slot as usize]);
        if local.place.is_some() || !slot_type(self.f, slot as usize).managed() {
            return Ok(());
        }
        if !local.value.controls() {
            return self.finish_writes(s, &local.value);
        }
        // The last LoadLocal(result) of a display keeps its populated
        // Result alive on the operand stack through temporary cleanup.
        if self
            .f
            .origins
            .names
            .get(slot as usize)
            .is_none_or(Option::is_none)
            && let Some(copy) = s.stack.last_mut()
            && copy.place.as_ref() == Some(&Place::local(slot))
            && copy.value == local.value
        {
            copy.place = None;
            return Ok(());
        }
        let mut why = reason;
        if let Shape::Arena(id) = local.value.shape
            && let Some(active) = s.active.last_mut()
            && slot > active.manager
            && active.deps.contains_key(&id)
        {
            // The shorthand binds the owner inside the context. Its
            // lexical release is the end of selection, before __exit__.
            active.deps.clear();
            if reason == "scope exit" {
                why = "arena scope exit";
            }
        }
        self.destroy(s, &local.value, &local_name(self.f, slot), why)
    }

    pub fn destroy(&mut self, s: &mut State, value: &Fact, label: &str, why: &str) -> Result<()> {
        if !value.controls() {
            return self.finish_writes(s, value);
        }
        match &value.shape {
            Shape::Arena(id) => {
                self.check_release(s, *id, label, why)?;
                if *id < self.input_count {
                    self.effect.released.insert(*id);
                }
            }
            Shape::Environment(fields) => {
                for (i, (name, field)) in fields.iter().enumerate().rev() {
                    if !field.controls() {
                        continue;
                    }
                    s.push(Fact::fields(fields[..i].iter().cloned()));
                    self.destroy(s, field, &format!("{label}.{name}"), why)?;
                    s.pop()?;
                }
            }
            Shape::Fields(fields) => {
                // Class and tuple fields are destroyed in declaration order.
                // Keep later siblings and the enclosing buffer live.
                for (i, (name, field)) in fields.iter().enumerate() {
                    if !field.controls() {
                        continue;
                    }
                    let mut rest = Fact::fields(fields[i + 1..].iter().cloned());
                    rest.own.clone_from(&value.own);
                    s.push(rest);
                    self.destroy(s, field, &format!("{label}.{name}"), why)?;
                    s.pop()?;
                }
            }
            Shape::Variants(arms) => {
                for (name, field) in arms.values() {
                    self.destroy(s, field, &format!("{label}.{name}"), why)?;
                }
            }
            Shape::List(list) => {
                // Element order is not a storage contract. Each owner must
                // be independent of other elements and of the outer buffer.
                for (i, item) in list.tail.iter().enumerate() {
                    if !item.controls() {
                        continue;
                    }
                    let mut rest = list.clone();
                    rest.tail.remove(i);
                    s.push(Fact {
                        own: value.own.clone(),
                        shape: Shape::List(rest),
                    });
                    self.destroy(s, item, &format!("{label}[{i}]"), why)?;
                    s.pop()?;
                }
            }
            Shape::Table(table) => {
                // There is no ordering promise between entries or between
                // a value and its stored key. Keep all other storage live.
                for (key, entry) in &table.entries {
                    if !entry.value.controls() {
                        continue;
                    }
                    let mut rest = table.clone();
                    rest.entries.get_mut(key).unwrap().value = Fact::default();
                    s.push(Fact {
                        own: value.own.clone(),
                        shape: Shape::Table(rest),
                    });
                    self.destroy(s, &entry.value, &format!("{label}{}", key.index()), why)?;
                    s.pop()?;
                }
            }
            Shape::Task(item) => self.destroy(s, item, label, "automatic join")?,
            _ => return Err(self.error("cannot prove the destruction order of this allocator")),
        }
        Ok(())
    }

    pub fn check_release(&self, s: &State, id: Id, owner: &str, why: &str) -> Result<()> {
        let conflict = |name: &str, value: &Fact| -> Result<()> {
            let Some(mut t) = value.all().remove(&id) else {
                return Ok(());
            };
            t.inherit(self.evidence);
            let mut variants = Vec::new();
            let path = value.path(id, &mut variants);
            let depends = if t.uncertain || !variants.is_empty() {
                "may depend"
            } else {
                "depends"
            };
            let mut notes = String::new();
            if !variants.is_empty() {
                notes.push_str(&format!(
                    "\n  variants that can retain this allocator include {}",
                    variants.join(", ")
                ));
            }
            if let Some(at) = t.selection {
                notes.push_str(&format!("\n  {at}: allocator selected here"));
            }
            if let Some(at) = t.creation {
                notes.push_str(&format!("\n  {at}: storage acquired here"));
            }
            if let Some(via) = t.via {
                notes.push_str(&format!("\n  {via}"));
            }
            Err(self.error(format!(
                "cannot destroy allocator `{owner}` during {why}: `{name}{path}` {depends} on it{notes}\n  drop the dependent owner first or construct independent output"
            )))
        };
        conflict("escaping value", &s.escaping)?;
        for item in s.stack.iter().rev() {
            conflict(
                if matches!(why, "arena scope exit" | "return") {
                    "escaping value"
                } else {
                    "pending value"
                },
                &item.value,
            )?;
        }
        for (i, item) in s.locals.iter().enumerate().rev() {
            let ty = slot_type(self.f, i);
            if item.place.is_none()
                && (ty.managed() || i < self.f.sig.inputs.len() || matches!(ty, Ty::Task(..)))
            {
                conflict(&local_name(self.f, i as u8), &item.value)?;
            }
        }
        for a in &s.active {
            conflict("active selection", &Fact::opaque(a.deps.clone()))?;
        }
        Ok(())
    }
}
