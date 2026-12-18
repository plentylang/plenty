//! A dictionary can discharge the value at a known key without losing
//! another entry. Inserting an equal key keeps the original key object.
//! Keep stored keys separate from values even for unknown keys and overflow.
use super::*;
use std::collections::BTreeMap;
use std::fmt::Write;

const LIMIT: usize = 8;
const KEY_BYTES: usize = 64;

// Match std.fmt.Formatter.debug_scalar, followed by ascii_text for !a.
// In particular quotes and controls use Plenty's own escape spelling.
fn quote(text: &mut String, value: &str, ascii: bool) -> Option<()> {
    text.push('"');
    for ch in value.chars() {
        match ch {
            '"' => text.push_str("\\\""),
            '\\' => text.push_str("\\\\"),
            '\n' => text.push_str("\\n"),
            '\r' => text.push_str("\\r"),
            '\t' => text.push_str("\\t"),
            _ if ch.is_control() || (ascii && !ch.is_ascii()) => {
                write!(text, "\\u{{{:x}}}", ch as u32).ok()?;
            }
            _ => text.push(ch),
        }
        if text.len() >= KEY_BYTES {
            return None;
        }
    }
    text.push('"');
    Some(())
}

// Keep the spelling independent of the allocation facts. A key produced
// under A can compare equal to a literal and still retain A's backing.
pub(super) fn formatted_key(f: &CompiledFn, args: &[Operand]) -> Option<Shape> {
    let Source::Format {
        scratch,
        parts: Some(parts),
    } = f.origins.scoped_source.as_deref()?
    else {
        return None;
    };
    let start = match scratch {
        None => 0,
        Some(0) => 1,
        _ => return None,
    };
    let mut fields = args.get(start..)?.iter().zip(f.sig.inputs.get(start..)?);
    let mut text = String::new();
    for part in parts.iter() {
        if let FormatPart::Literal(s) = part {
            if s.len() > KEY_BYTES - text.len() {
                return None;
            }
            text.push_str(s);
            continue;
        }
        let (value, (_, Ty::Ref(inner, false))) = fields.next()? else {
            return None;
        };
        match (part, &value.value.shape, &**inner) {
            (FormatPart::Plain | FormatPart::Repr { .. }, Shape::Int(n), t) if t.is_int() => {
                write!(text, "{n}").ok()?;
            }
            (FormatPart::Plain | FormatPart::Repr { .. }, Shape::Bool(flag), Ty::Bool) => {
                text.push_str(if *flag { "True" } else { "False" });
            }
            (FormatPart::Plain, Shape::Text(s, _), Ty::Str) => text.push_str(s),
            (FormatPart::Repr { ascii }, Shape::Text(s, _), Ty::Str) => {
                quote(&mut text, s, *ascii)?
            }
            // The integer case of std.fmt.Formatter.number, without a
            // prefix or grouping. Zeros follow the sign, spaces precede it.
            (FormatPart::Decimal { width, zero }, Shape::Int(n), t)
                if t.is_int() && *width <= KEY_BYTES - text.len() =>
            {
                if *zero {
                    write!(text, "{n:0width$}").ok()?;
                } else {
                    write!(text, "{n:width$}").ok()?;
                }
            }
            _ => return None,
        }
        if text.len() > KEY_BYTES {
            return None;
        }
    }
    if fields.next().is_some() {
        return None;
    }
    let len = text.chars().count();
    Some(Shape::Text(text.into(), len))
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Key {
    Int(i64),
    Bool(bool),
    Text(Arc<str>),
}

impl Fact {
    pub fn text(bytes: &[u8], len: usize) -> Self {
        if bytes.len() <= KEY_BYTES
            && let Ok(text) = std::str::from_utf8(bytes)
        {
            Self::new(Shape::Text(Arc::from(text), len))
        } else {
            Self::unknown()
        }
    }

    pub fn key(&self) -> Option<Key> {
        match &self.shape {
            Shape::Int(i) => Some(Key::Int(*i)),
            Shape::Bool(b) => Some(Key::Bool(*b)),
            Shape::Text(text, _) => Some(Key::Text(text.clone())),
            _ => None,
        }
    }
}

impl Key {
    pub fn index(&self) -> String {
        match self {
            Self::Int(i) => format!("[{i}]"),
            Self::Bool(true) => "[True]".into(),
            Self::Bool(false) => "[False]".into(),
            Self::Text(text) => format!("[{text:?}]"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Table {
    pub entries: BTreeMap<Key, Entry>,
    // Even an unknown entry with no backing can change a future lookup.
    // A summary can never hold a right to destroy an allocator.
    summary: Option<Box<Entry>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Entry {
    pub key: Deps,
    pub value: Fact,
    // If both branches hold the key, the next equal insertion must keep
    // the stored key. Otherwise it may also keep the incoming key.
    present: bool,
}

impl Table {
    pub fn many(summary: Deps) -> Self {
        Self {
            summary: Some(Box::new(Entry {
                key: summary.clone(),
                value: Fact::opaque(summary),
                present: false,
            })),
            ..Self::default()
        }
    }

    pub fn entries_mut(&mut self) -> impl Iterator<Item = &mut Entry> {
        self.entries.values_mut().chain(self.summary.as_deref_mut())
    }

    pub fn any_owner(&self, test: &mut impl FnMut(Id) -> bool) -> bool {
        self.entries.values().any(|e| e.value.any_owner(test))
    }

    fn controls(&self) -> bool {
        self.any_owner(&mut |_| true)
    }

    pub fn path(&self, id: Id, variants: &mut Vec<String>) -> String {
        for (key, entry) in &self.entries {
            if entry.key.contains_key(&id) {
                return format!("{} (stored key)", key.index());
            }
            if entry.value.all().contains_key(&id) {
                return format!("{}{}", key.index(), entry.value.path(id, variants));
            }
        }
        "[..]".into()
    }

    pub fn keys(&self) -> Deps {
        let mut deps = Deps::new();
        for entry in self.entries.values().chain(self.summary.as_deref()) {
            include(&mut deps, entry.key.clone());
        }
        deps
    }

    pub fn contents(&self) -> Deps {
        let mut deps = Deps::new();
        for entry in self.entries.values().chain(self.summary.as_deref()) {
            include(&mut deps, entry.key.clone());
            include(&mut deps, entry.value.all());
        }
        deps
    }

    pub fn len(&self) -> Option<usize> {
        (self.summary.is_none() && self.entries.values().all(|e| e.present))
            .then_some(self.entries.len())
    }

    pub fn contains(&self, key: Option<&Key>) -> Option<bool> {
        if let Some(key) = key {
            if let Some(entry) = self.entries.get(key) {
                return entry.present.then_some(true);
            }
            return self.summary.is_none().then_some(false);
        }
        (self.len() == Some(0)).then_some(false)
    }

    // A projected write needs an unambiguous entry. More recent inserts
    // of an unknown key could have changed the value at any known key.
    pub fn exact(&self, key: &Key) -> bool {
        self.summary.is_none() && self.contains(Some(key)) == Some(true)
    }

    fn forget(&mut self, entry: Entry) -> Result<()> {
        if entry.value.controls() || self.controls() {
            return Err(
                "cannot track an allocator owner across an unknown dictionary key or overflow"
                    .into(),
            );
        }
        let summary = self.summary.get_or_insert_default();
        include(&mut summary.key, entry.key);
        // A structural copy can rebuild the summarized row's outer
        // collection. Keep newly inserted payloads inside that row so
        // the next copy preserves any text or Shared leaves.
        summary.value.join(&entry.value)
    }

    pub fn insert(
        &mut self,
        key: Option<Key>,
        storage: Deps,
        value: Fact,
    ) -> Result<Option<(Key, Fact)>> {
        if self.summary.is_some() && value.controls() {
            return Err("cannot track an allocator owner in a dictionary with unknown keys".into());
        }
        let incoming = Entry {
            key: storage,
            value,
            present: true,
        };
        let Some(key) = key else {
            self.forget(incoming)?;
            return Ok(None);
        };
        if let Some(old) = self.entries.get_mut(&key) {
            if !old.present {
                include(&mut old.key, incoming.key);
            }
            old.present = true;
            return Ok(Some((
                key,
                std::mem::replace(&mut old.value, incoming.value),
            )));
        }
        if self.entries.len() < LIMIT {
            self.entries.insert(key, incoming);
        } else {
            self.forget(incoming)?;
        }
        Ok(None)
    }

    // A get or pop can transfer only the value. In particular removing a
    // dictionary row releases its key even if the caller keeps the result.
    pub fn lookup(&self, key: Option<&Key>) -> Fact {
        if let Some(key) = key
            && self.exact(key)
        {
            return self.entries[key].value.clone();
        }
        let mut out = self
            .summary
            .as_ref()
            .map_or_else(Deps::new, |e| e.value.all());
        if let Some(key) = key {
            if let Some(entry) = self.entries.get(key) {
                include(&mut out, entry.value.all());
            }
        } else {
            for entry in self.entries.values() {
                include(&mut out, entry.value.all());
            }
        }
        let mut item = Fact::opaque(out);
        item.uncertain();
        item
    }

    pub fn remove(&mut self, key: Option<&Key>) -> Result<()> {
        if let Some(key) = key {
            self.entries.remove(key);
        } else {
            if self.controls() {
                return Err(
                    "cannot transfer allocator ownership through an uncertain dictionary key"
                        .into(),
                );
            }
            for entry in self.entries.values_mut() {
                entry.present = false;
            }
        }
        Ok(())
    }

    // set.pop() chooses an arbitrary member. Only a singleton allows the
    // checker to identify which stored key left the set.
    pub fn pop_member(&mut self) -> Result<Fact> {
        let members = self.contents();
        let present = self.len().map(|n| n > 0);
        if self.summary.is_none() && self.entries.len() <= 1 {
            self.entries.clear();
        } else {
            self.remove(None)?;
        }
        Ok(Fact::opaque(members).option_if(present))
    }

    fn possible(&mut self, key: &Key, entry: &Entry) -> Result<()> {
        if let Some(old) = self.entries.get_mut(key) {
            include(&mut old.key, entry.key.clone());
            old.value.join(&entry.value)?;
        } else if self.entries.len() < LIMIT {
            self.entries.insert(
                key.clone(),
                Entry {
                    present: false,
                    ..entry.clone()
                },
            );
        } else {
            self.forget(entry.clone())?;
        }
        Ok(())
    }

    pub fn join(&mut self, other: &Self) -> Result<()> {
        // Rights must occupy the same definite key on both paths. A
        // possible key or the summary cannot describe who destroys them.
        for (a, b) in [(&*self, other), (other, &*self)] {
            for (key, entry) in &a.entries {
                if entry.value.controls()
                    && (!b.exact(key) || !entry.value.same_owners(&b.entries[key].value))
                {
                    return Err(
                        "cannot prove the same allocator at a dictionary key on all paths".into(),
                    );
                }
            }
        }
        if let Some(entry) = other.summary.as_deref() {
            self.forget(entry.clone())?;
        }
        for (key, entry) in &mut self.entries {
            entry.present &= other.entries.get(key).is_some_and(|e| e.present);
        }
        for (key, entry) in &other.entries {
            self.possible(key, entry)?;
        }
        Ok(())
    }

    pub fn update(&mut self, other: &Self) -> Result<()> {
        if self.controls() || other.controls() {
            return Err(
                "cannot prove the order of bulk dictionary updates with allocator owners".into(),
            );
        }
        if let Some(entry) = other.summary.as_deref() {
            self.forget(entry.clone())?;
        }
        for (key, entry) in &other.entries {
            if entry.present {
                self.insert(Some(key.clone()), entry.key.clone(), entry.value.clone())?;
            } else if let Some(old) = self.entries.get_mut(key)
                && old.present
            {
                // A conditional update cannot displace a definite key.
                old.value.join(&entry.value)?;
            } else {
                self.possible(key, entry)?;
            }
        }
        Ok(())
    }
}
