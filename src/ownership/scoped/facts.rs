//! Allocator identity is a compiler fact. An arena transfers the right to
//! destroy an identity. Its storage and retained handles use that identity.
//! Mixing these two roles would make a move indistinguishable from a share.
use super::*;
use std::collections::BTreeMap;

pub(super) type Id = usize;
pub(super) type Deps = BTreeMap<Id, Trace>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Trace {
    // Relative position among the incoming storage facts. Two arguments
    // can use the same arena but have different allocation sites.
    pub input: Option<usize>,
    pub selection: Option<Position>,
    pub creation: Option<Position>,
    pub via: Option<String>,
    pub uncertain: bool,
}

impl Trace {
    pub fn inherit(&mut self, evidence: &[Self]) {
        let Some(index) = self.input else { return };
        let source = &evidence[index];
        self.input = source.input;
        if source.selection.is_some() {
            self.selection.clone_from(&source.selection);
        }
        if self.creation.is_none() {
            self.creation.clone_from(&source.creation);
        }
        if self.via.is_none() {
            self.via.clone_from(&source.via);
        }
        self.uncertain |= source.uncertain;
    }
}

pub(super) fn include(into: &mut Deps, from: Deps) {
    for (id, trace) in from {
        into.entry(id).or_insert(trace);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Fact {
    // Includes the storage policy of empty owners. Clearing the contents
    // cannot discharge an obligation to release or regrow the buffer.
    pub own: Deps,
    pub shape: Shape,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Shape {
    #[default]
    Empty,
    Opaque,
    Int(i64),
    // The compiler's hidden i64 count is distinct from the user index,
    // which can have a narrower type or an arbitrary step.
    Remaining(usize),
    // Unknown positive countdown at the head of a long range. Only a
    // single decrement of this particular count proves a completed step.
    Counting(ranges::Counter),
    Counted(ranges::Counter),
    // A range index or a length measured during one step. A symbolic
    // comparison can help count growth, but never selects a control path.
    Measure {
        step: usize,
        metric: ranges::Metric,
    },
    Advanced(usize),
    RangeTest {
        step: usize,
        guard: ranges::Guard,
    },
    Bool(bool),
    Text(std::sync::Arc<str>, usize),
    Arena(Id),
    Fields(Vec<(String, Fact)>),
    // Closure environments release captures in reverse order.
    Environment(Vec<(String, Fact)>),
    Variants(BTreeMap<usize, (String, Fact)>),
    List(List),
    // The local row cursor is represented by an integer in the typed IR.
    // Read the source at the row operation, after any intervening changes.
    Rows(memory::Place),
    // Inside a local Option or Result, retain the place of a borrowed
    // element until the success arm actually extracts the reference.
    Referent(memory::Place),
    Table(Table),
    Functions(BTreeSet<String>),
    // A suspended frame holds its captured inputs. An owner in a yielded
    // template is bound afresh at next(), never owned by the frame.
    Generator {
        items: Arc<Yields>,
        progress: Progress,
        // A caller can refine the state of an outstanding exclusive
        // destination only at the drop of this particular frame.
        writer: Option<Id>,
    },
    Task(Box<Fact>),
}

impl Fact {
    pub fn new(shape: Shape) -> Self {
        Self {
            shape,
            ..Self::default()
        }
    }

    pub fn unknown() -> Self {
        Self::new(Shape::Opaque)
    }

    pub fn opaque(own: Deps) -> Self {
        Self {
            own,
            shape: Shape::Opaque,
        }
    }

    pub fn fields(fields: impl IntoIterator<Item = (String, Fact)>) -> Self {
        Self::new(Shape::Fields(fields.into_iter().collect()))
    }

    pub fn variant(tag: usize, name: &str, payload: Fact) -> Self {
        Self::new(Shape::Variants([(tag, (name.into(), payload))].into()))
    }

    pub fn ok(self) -> Self {
        Self::variant(0, "Ok", self)
    }
    pub fn err(self) -> Self {
        Self::variant(1, "Err", self)
    }
    pub fn fallible(self) -> Self {
        Self::new(Shape::Variants(
            [
                (0, ("Ok".into(), self)),
                (1, ("Err".into(), Self::unknown())),
            ]
            .into(),
        ))
    }

    pub fn option(self) -> Self {
        Self::new(Shape::Variants(
            [
                (0, ("None".into(), Self::unknown())),
                (1, ("Some".into(), self)),
            ]
            .into(),
        ))
    }

    pub fn option_if(self, present: Option<bool>) -> Self {
        match present {
            Some(true) => Self::variant(1, "Some", self),
            Some(false) => Self::variant(0, "None", Self::unknown()),
            None => self.option(),
        }
    }

    pub fn tag(&self) -> Option<usize> {
        if let Shape::Variants(arms) = &self.shape
            && arms.len() == 1
        {
            arms.keys().next().copied()
        } else {
            None
        }
    }

    pub fn payload(&self, tag: usize) -> Option<Self> {
        if let Shape::Variants(arms) = &self.shape {
            arms.get(&tag).map(|(_, v)| v.clone())
        } else {
            // Opaque results may retain their backing on either exit.
            Some(self.clone())
        }
    }

    // Sum tags are local to the type. Widening a residual can renumber
    // every member, including those nested inside a Result. Keep the
    // original variant's payload paired with its actual type at the join.
    pub fn convert(self, from: &Ty, to: &Ty) -> Result<Option<Self>> {
        if from == to {
            return Ok(Some(self));
        }
        let Ty::Enum(target) = to else {
            return Err("untracked sum conversion".into());
        };
        if target.anonymous() {
            let members = crate::sum::members(from);
            let source_sum = matches!(from, Ty::Enum(s) if s.anonymous());
            let mut out = BTreeMap::new();
            for (i, ty) in members.into_iter().enumerate() {
                let Some(tag) = target.get().variants.iter().position(|v| v.fields[0] == ty) else {
                    // A checked narrowing discards impossible variants.
                    continue;
                };
                let payload = if source_sum {
                    self.payload(i)
                } else {
                    Some(self.clone())
                };
                if let Some(item) = payload {
                    out.insert(tag, (ty.to_string(), item));
                }
            }
            return Ok((!out.is_empty()).then(|| Self::new(Shape::Variants(out))));
        }
        if let Ty::Enum(source) = from
            && source.is_result()
            && target.is_result()
        {
            let mut value = self;
            if let Shape::Variants(arms) = &mut value.shape
                && let Some((_, error)) = arms.get_mut(&1)
            {
                let source = &source.get().variants[1].fields[0];
                let target = &target.get().variants[1].fields[0];
                *error = std::mem::take(error)
                    .convert(source, target)?
                    .ok_or("lost a widened residual")?;
            }
            return Ok(Some(value));
        }
        Err("untracked sum conversion".into())
    }

    pub fn integer(&self) -> Option<i64> {
        match self.shape {
            Shape::Int(i) => Some(i),
            _ => None,
        }
    }

    pub fn boolean(&self) -> Option<bool> {
        match self.shape {
            Shape::Bool(b) => Some(b),
            _ => None,
        }
    }

    pub fn field(&self, index: usize) -> Self {
        if let Shape::Fields(fields) | Shape::Environment(fields) = &self.shape
            && let Some((_, item)) = fields.get(index)
        {
            item.clone()
        } else {
            Self::opaque(self.all())
        }
    }

    pub fn provider(&self, at: &Position) -> Deps {
        let mut deps = if let Shape::Arena(id) = self.shape {
            [(id, Trace::default())].into()
        } else {
            self.all()
        };
        for trace in deps.values_mut() {
            if trace.selection.is_none() {
                trace.selection = Some(at.clone());
            }
        }
        deps
    }

    pub fn fresh(mut deps: Deps, at: &Position) -> Self {
        for trace in deps.values_mut() {
            trace.creation = Some(at.clone());
        }
        Self::opaque(deps)
    }

    pub fn contents(&self) -> Deps {
        let mut deps = Deps::new();
        match &self.shape {
            Shape::Fields(fields) | Shape::Environment(fields) => {
                for (_, item) in fields {
                    include(&mut deps, item.all());
                }
            }
            Shape::Variants(arms) => {
                for (_, item) in arms.values() {
                    include(&mut deps, item.all());
                }
            }
            Shape::List(items) => return items.contents(),
            Shape::Table(items) => return items.contents(),
            Shape::Generator { items, .. } => return items.dependencies(),
            Shape::Task(item) => return item.all(),
            _ => {}
        }
        deps
    }

    pub fn all(&self) -> Deps {
        let mut deps = self.own.clone();
        include(&mut deps, self.contents());
        deps
    }

    // A computed projection can reach an allocator as well as storage
    // allocated by it. Borrowing such a place confers no destruction right.
    pub fn borrowed(&self) -> Self {
        let mut deps = self.all();
        for id in self.owners() {
            deps.entry(id).or_default();
        }
        let mut value = Self::opaque(deps);
        value.uncertain();
        value
    }

    pub fn path(&self, id: Id, variants: &mut Vec<String>) -> String {
        if self.own.contains_key(&id) {
            return String::new();
        }
        match &self.shape {
            Shape::Fields(fields) | Shape::Environment(fields) => {
                for (field, item) in fields {
                    if item.all().contains_key(&id) {
                        return format!(".{field}{}", item.path(id, variants));
                    }
                }
            }
            Shape::Variants(arms) => {
                // A joined event can retain text in several mutually
                // exclusive variants. Picking the first would report a
                // specific tag the caller may never receive.
                let retaining: Vec<_> = arms
                    .values()
                    .filter(|(_, item)| item.all().contains_key(&id))
                    .collect();
                if let [(name, item)] = retaining.as_slice() {
                    if name.is_empty() {
                        return item.path(id, variants);
                    }
                    return format!(".{name}{}", item.path(id, variants));
                }
                variants.extend(retaining.into_iter().map(|(name, _)| format!("`{name}`")));
            }
            Shape::List(items) => return items.path(id, variants),
            Shape::Table(table) => return table.path(id, variants),
            Shape::Task(_) => return ".result".into(),
            Shape::Generator { .. } => return ".yield".into(),
            _ => {}
        }
        String::new()
    }

    pub fn controls(&self) -> bool {
        self.any_owner(&mut |_| true)
    }

    // Carried references can occur in successful Option/Result payloads.
    // Their places are relative to one frame and cannot enter a summary.
    pub fn local_reference(&self) -> bool {
        match &self.shape {
            Shape::Referent(_) => true,
            Shape::Variants(arms) => arms.values().any(|(_, v)| v.local_reference()),
            _ => false,
        }
    }

    // Alternative owners cannot be widened into a union of obligations.
    // Keep distinct paths until the owners are consumed. join() also
    // checks the precise position of each right within an aggregate.
    pub fn same_owners(&self, other: &Self) -> bool {
        match (&self.shape, &other.shape) {
            (Shape::Arena(a), Shape::Arena(b)) => a == b,
            _ => self.owners() == other.owners(),
        }
    }

    pub fn any_owner(&self, test: &mut impl FnMut(Id) -> bool) -> bool {
        match &self.shape {
            Shape::Arena(id) => test(*id),
            Shape::Fields(fields) | Shape::Environment(fields) => {
                fields.iter().any(|(_, v)| v.any_owner(test))
            }
            Shape::Variants(arms) => arms.values().any(|(_, v)| v.any_owner(test)),
            Shape::List(list) => list.tail.iter().any(|item| item.any_owner(test)),
            Shape::Table(table) => table.any_owner(test),
            Shape::Task(v) => v.any_owner(test),
            _ => false,
        }
    }

    // List destruction rights in structural order. The order lets yields
    // at different sites share a template without sharing an actual arena.
    pub fn owners(&self) -> Vec<Id> {
        let mut ids = Vec::new();
        self.any_owner(&mut |id| {
            if !ids.contains(&id) {
                ids.push(id);
            }
            false
        });
        ids
    }

    pub fn rename(&mut self, from: &[Id], to: &[Id]) {
        if !from.is_empty() {
            self.map(&mut |id, _| from.iter().position(|&old| old == id).map_or(id, |i| to[i]));
        }
    }

    // Visit every identity, including ones hidden in table contents and
    // widened prefixes. This same traversal normalizes and instantiates
    // symbolic summaries and composes their diagnostic witnesses.
    pub fn map(&mut self, f: &mut impl FnMut(Id, Option<&mut Trace>) -> Id) {
        let map = |deps: &mut Deps, f: &mut dyn FnMut(Id, Option<&mut Trace>) -> Id| {
            *deps = std::mem::take(deps)
                .into_iter()
                .map(|(id, mut trace)| (f(id, Some(&mut trace)), trace))
                .collect();
        };
        map(&mut self.own, f);
        match &mut self.shape {
            Shape::Arena(id) => *id = f(*id, None),
            Shape::Fields(fields) | Shape::Environment(fields) => {
                fields.iter_mut().for_each(|(_, item)| item.map(f))
            }
            Shape::Variants(arms) => arms.values_mut().for_each(|(_, item)| item.map(f)),
            Shape::List(items) => {
                items.prefix.map(|deps| map(deps, f));
                if let Some(row) = &mut items.pending {
                    row.map(f);
                }
                items.tail.iter_mut().for_each(|item| item.map(f));
            }
            Shape::Table(items) => {
                for entry in items.entries_mut() {
                    map(&mut entry.key, f);
                    entry.value.map(f);
                }
            }
            Shape::Generator { items, writer, .. } => {
                if let Some(id) = writer {
                    *id = f(*id, None);
                }
                Arc::make_mut(items).map(f);
            }
            Shape::Task(v) => v.map(f),
            _ => {}
        }
    }

    pub fn traces(&mut self, mut f: impl FnMut(Id, &mut Trace)) {
        self.map(&mut |id, trace| {
            if let Some(trace) = trace {
                f(id, trace);
            }
            id
        });
    }

    pub fn via(&mut self, at: &Position, label: &str) {
        self.traces(|_, t| t.via = Some(format!("{at}: {label}")));
    }

    pub fn written_via(&mut self, before: &Fact, at: &Position, label: &str) {
        // A callback may save a share from another field of the same
        // receiver. Compare matching fields before collapsing their
        // dependencies to one trace per provider.
        if self.own == before.own
            && let (Shape::Fields(new), Shape::Fields(old)) = (&mut self.shape, &before.shape)
            && new.len() == old.len()
        {
            for ((_, value), (_, prior)) in new.iter_mut().zip(old) {
                if value != prior {
                    value.written_via(prior, at, label);
                }
            }
            return;
        }
        // Updating one dictionary entry or field leaves its siblings'
        // origins alone. A later clear must not take credit for storage
        // introduced by an earlier call.
        let prior = before.all();
        self.traces(|id, t| {
            if !prior.get(&id).is_some_and(|old| {
                old.creation == t.creation && old.selection == t.selection && old.via == t.via
            }) {
                t.via = Some(format!("{at}: {label}"));
            }
        });
    }

    pub fn uncertain(&mut self) {
        self.traces(|_, t| t.uncertain = true);
    }

    pub fn join(&mut self, other: &Self) -> Result<()> {
        if self == other {
            return Ok(());
        }
        let left = self.all();
        let right = other.all();
        let controlled = self.controls() || other.controls();
        match (&mut self.shape, &other.shape) {
            (Shape::Arena(a), Shape::Arena(b)) if a == b => {}
            (Shape::Functions(a), Shape::Functions(b)) => a.extend(b.iter().cloned()),
            (Shape::List(a), Shape::List(b)) => a.join(b)?,
            (Shape::Fields(a), Shape::Fields(b))
            | (Shape::Environment(a), Shape::Environment(b))
                if a.len() == b.len() =>
            {
                for ((_, x), (_, y)) in a.iter_mut().zip(b) {
                    x.join(y)?;
                }
            }
            (Shape::Variants(a), Shape::Variants(b)) => {
                for (&tag, (name, value)) in b {
                    if let Some((_, previous)) = a.get_mut(&tag) {
                        previous.join(value)?;
                    } else {
                        a.insert(tag, (name.clone(), value.clone()));
                    }
                }
                include(&mut self.own, other.own.clone());
                return Ok(());
            }
            (Shape::Table(a), Shape::Table(b)) => a.join(b)?,
            (Shape::Task(a), Shape::Task(b)) => a.join(b)?,
            (
                Shape::Generator {
                    items: a,
                    progress,
                    writer,
                },
                Shape::Generator {
                    items: b,
                    progress: next,
                    writer: other,
                },
            ) => {
                if a != b {
                    Arc::make_mut(a).join(b)?;
                }
                progress.join(*next);
                if writer != other {
                    *writer = None;
                }
            }
            (Shape::Empty, _) if !controlled => self.clone_from(other),
            (_, Shape::Empty) if !controlled => {}
            (Shape::Referent(_), _) | (_, Shape::Referent(_)) => {
                return Err("cannot prove the same borrowed element on all paths".into());
            }
            _ if controlled => {
                return Err("cannot prove the same live allocator identity on all paths".into());
            }
            _ => {
                self.shape = Shape::Opaque;
                self.own.clone_from(&left);
                include(&mut self.own, right.clone());
            }
        }
        include(&mut self.own, other.own.clone());
        self.traces(|id, t| {
            if !left.contains_key(&id) || !right.contains_key(&id) {
                t.uncertain = true;
            }
        });
        Ok(())
    }
}
