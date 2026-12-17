//! A finite abstract domain. Identity belongs to the allocation event, never
//! to the provider type or the spelling of a local.
use super::*;
use std::collections::BTreeMap;

pub(super) type Id = usize;
pub(super) type Dependencies = BTreeMap<Id, Evidence>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Evidence {
    pub selection: String,
    pub creation: String,
    pub via: String,
    pub uncertain: bool,
}

impl Evidence {
    pub fn new(at: &Token) -> Self {
        Self {
            selection: at.location(),
            creation: at.location(),
            via: String::new(),
            uncertain: false,
        }
    }
}

pub(super) fn union(into: &mut Dependencies, from: Dependencies) {
    for (id, trace) in from {
        into.entry(id).or_insert(trace);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Value {
    // Includes future growth and empty-owner bookkeeping. Never discharged
    // by a mutation of the contents.
    pub own: Dependencies,
    pub shape: Shape,
}

/// Preserve the producer of a library object across bindings and direct
/// calls. Spelling and arity do not identify a storage contract. In
/// particular, dict.get(key, default) returns either of two existing values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Library {
    Store,
    Scan,
    Rows,
    Counter,
    Encoder,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Shape {
    #[default]
    Opaque,
    Number,
    // A known affine leaf, e.g. a packed byte buffer.
    Owner,
    Absent,
    List(Vec<Value>),
    // A union of everything that may be inside. Removing one element cannot
    // establish absence from the remaining collection.
    Many(Dependencies),
    // Sets and dictionaries can retain both keys and values. Losing track
    // of their order must not turn them into a positional list.
    Table(Dependencies),
    Library(Library),
    Fields(BTreeMap<String, Value>),
    Result(Box<(Value, Value)>),
    Selector,
}

impl Value {
    pub fn number() -> Self {
        Self {
            shape: Shape::Number,
            ..Self::default()
        }
    }

    pub fn absent() -> Self {
        Self {
            shape: Shape::Absent,
            ..Self::default()
        }
    }

    pub fn opaque(own: Dependencies) -> Self {
        Self {
            own,
            shape: Shape::Opaque,
        }
    }

    pub fn library(kind: Library) -> Self {
        Self {
            shape: Shape::Library(kind),
            ..Self::default()
        }
    }

    pub fn fresh(policy: &Dependencies, at: &Token) -> Self {
        let mut own = policy.clone();
        for trace in own.values_mut() {
            trace.creation = at.location();
        }
        Self::opaque(own)
    }

    pub fn result(ok: Self, error: Self) -> Self {
        Self {
            shape: Shape::Result(Box::new((ok, error))),
            ..Self::default()
        }
    }

    pub fn fallible(self) -> Self {
        Self::result(self, Self::default())
    }

    pub fn parts(self) -> (Self, Self) {
        if let Shape::Result(parts) = self.shape {
            *parts
        } else {
            // Opaque results can carry dependencies on either exit.
            (self.clone(), self)
        }
    }

    pub fn field(&self, name: &str) -> Self {
        if let Shape::Fields(fields) = &self.shape
            && let Some(field) = fields.get(name)
        {
            return field.clone();
        }
        Self::opaque(self.all())
    }

    pub fn contents(&self) -> Dependencies {
        let mut deps = Dependencies::new();
        match &self.shape {
            Shape::List(items) => {
                for item in items {
                    union(&mut deps, item.all());
                }
            }
            Shape::Many(items) | Shape::Table(items) => return items.clone(),
            Shape::Fields(fields) => {
                for item in fields.values() {
                    union(&mut deps, item.all());
                }
            }
            Shape::Result(parts) => {
                union(&mut deps, parts.0.all());
                union(&mut deps, parts.1.all());
            }
            Shape::Absent
            | Shape::Opaque
            | Shape::Number
            | Shape::Owner
            | Shape::Selector
            | Shape::Library(_) => {}
        }
        deps
    }

    pub fn all(&self) -> Dependencies {
        let mut deps = self.own.clone();
        union(&mut deps, self.contents());
        deps
    }

    pub fn path(&self, id: Id) -> String {
        if self.own.contains_key(&id) {
            return String::new();
        }
        match &self.shape {
            Shape::Fields(fields) => {
                for (field, value) in fields {
                    if value.all().contains_key(&id) {
                        return format!(".{field}{}", value.path(id));
                    }
                }
            }
            Shape::List(items) => {
                for (i, value) in items.iter().enumerate() {
                    if value.all().contains_key(&id) {
                        return format!("[{i}]{}", value.path(id));
                    }
                }
            }
            Shape::Result(parts) if parts.1.all().contains_key(&id) => {
                return format!(".Err{}", parts.1.path(id));
            }
            Shape::Result(parts) => return format!(".Ok{}", parts.0.path(id)),
            Shape::Many(_) | Shape::Table(_) => return "[..]".into(),
            _ => {}
        }
        String::new()
    }

    fn traces(&mut self, f: &impl Fn(Id, &mut Evidence)) {
        let visit = |deps: &mut Dependencies| {
            for (&id, trace) in deps {
                f(id, trace);
            }
        };
        visit(&mut self.own);
        match &mut self.shape {
            Shape::List(items) => items.iter_mut().for_each(|v| v.traces(f)),
            Shape::Many(deps) | Shape::Table(deps) => visit(deps),
            Shape::Fields(fields) => fields.values_mut().for_each(|v| v.traces(f)),
            Shape::Result(parts) => {
                parts.0.traces(f);
                parts.1.traces(f);
            }
            _ => {}
        }
    }

    pub fn via(&mut self, label: &str, at: &Token) {
        self.traces(&|_, t| t.via = format!("{}: {label}", at.location()));
    }

    pub fn uncertain(&mut self) {
        self.traces(&|_, t| t.uncertain = true);
    }

    pub fn moves(&self) -> bool {
        match &self.shape {
            Shape::List(_)
            | Shape::Many(_)
            | Shape::Table(_)
            | Shape::Owner
            | Shape::Selector
            | Shape::Library(_) => true,
            Shape::Result(pair) => pair.0.moves() || pair.1.moves(),
            Shape::Fields(fields) => fields.values().any(Self::moves),
            Shape::Opaque | Shape::Number | Shape::Absent => false,
        }
    }

    pub fn list(&self) -> bool {
        matches!(self.shape, Shape::List(_) | Shape::Many(_))
    }

    pub fn append(&mut self, value: Self) {
        match &mut self.shape {
            Shape::List(items) if items.len() < 8 => items.push(value),
            Shape::Table(items) => union(items, value.all()),
            Shape::List(_) | Shape::Many(_) => {
                let mut deps = self.contents();
                union(&mut deps, value.all());
                self.shape = Shape::Many(deps);
            }
            _ => union(&mut self.own, value.all()),
        }
    }

    pub fn pop(&mut self, index: Option<i64>) -> Self {
        match &mut self.shape {
            Shape::List(items) => {
                if let Some(i) = index {
                    if let Some(index) = position(i, items.len()) {
                        return items.remove(index);
                    }
                    return Self::default();
                }
                let mut possible = self.contents();
                for trace in possible.values_mut() {
                    trace.uncertain = true;
                }
                self.shape = Shape::Many(possible.clone());
                Self::opaque(possible)
            }
            Shape::Many(items) | Shape::Table(items) => {
                for trace in items.values_mut() {
                    trace.uncertain = true;
                }
                Self::opaque(items.clone())
            }
            _ => Self::opaque(self.all()),
        }
    }

    pub fn replace_index(&mut self, index: i64, replacement: Self, at: &Token) -> Result<Self> {
        match &mut self.shape {
            Shape::List(items) => {
                let i = position(index, items.len())
                    .ok_or_else(|| at.error("list index is outside the known prefix"))?;
                Ok(std::mem::replace(&mut items[i], replacement))
            }
            Shape::Many(possible) => {
                let previous = Self::opaque(possible.clone());
                union(possible, replacement.all());
                for trace in possible.values_mut() {
                    trace.uncertain = true;
                }
                Ok(previous)
            }
            _ => Err(unsupported(at, "replacement in an unknown container")),
        }
    }

    pub fn clear(&mut self) {
        if self.list() {
            self.shape = Shape::List(Vec::new());
        } else if let Shape::Table(items) = &mut self.shape {
            items.clear();
        }
    }

    pub fn join(&mut self, other: &Self) {
        if self == other || matches!(other.shape, Shape::Absent) {
            return;
        }
        if matches!(self.shape, Shape::Absent) {
            self.clone_from(other);
            return;
        }
        let left = self.all();
        let right = other.all();
        let mut extra = other.own.clone();
        match (&mut self.shape, &other.shape) {
            (Shape::List(a), Shape::List(b)) if a.len() == b.len() => {
                for (x, y) in a.iter_mut().zip(b) {
                    x.join(y);
                }
            }
            (Shape::List(_) | Shape::Many(_), Shape::List(_) | Shape::Many(_)) => {
                let mut deps = self.contents();
                union(&mut deps, other.contents());
                self.shape = Shape::Many(deps);
            }
            (Shape::Fields(a), Shape::Fields(b)) if a.keys().eq(b.keys()) => {
                for (name, value) in a {
                    value.join(&b[name]);
                }
            }
            (Shape::Table(a), Shape::Table(b)) => union(a, b.clone()),
            (Shape::Library(a), Shape::Library(b)) if a == b => {}
            (Shape::Result(a), Shape::Result(b)) => {
                a.0.join(&b.0);
                a.1.join(&b.1);
                // The caller can distinguish Ok from Err. An absent success
                // on an error path does not weaken the successful payload.
                return;
            }
            (Shape::Selector, Shape::Selector) | (Shape::Owner, Shape::Owner) => {}
            _ => {
                self.shape = Shape::Opaque;
                self.own.clone_from(&left);
                extra.clone_from(&right);
            }
        }
        union(&mut self.own, extra);
        self.traces(&|id, t| {
            if !left.contains_key(&id) || !right.contains_key(&id) {
                t.uncertain = true;
            }
        });
    }
}

fn position(mut index: i64, len: usize) -> Option<usize> {
    if index < 0 {
        index += len as i64;
    }
    usize::try_from(index).ok().filter(|&i| i < len)
}
