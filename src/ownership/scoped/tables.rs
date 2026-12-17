//! A dictionary can discharge the value at a known key without losing
//! another entry. Inserting an equal key keeps the original key object.
//! Keep key backing, sets, unknown keys and overflow in a separate union.
use super::*;
use std::collections::BTreeMap;
use std::sync::Arc;

const LIMIT: usize = 8;
const KEY_BYTES: usize = 64;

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Table {
    pub summary: Deps,
    pub values: BTreeMap<Key, Deps>,
}

impl Table {
    pub fn path(&self, id: Id) -> String {
        for (key, deps) in &self.values {
            if deps.contains_key(&id) {
                return match key {
                    Key::Int(i) => format!("[{i}]"),
                    Key::Bool(true) => "[True]".into(),
                    Key::Bool(false) => "[False]".into(),
                    Key::Text(text) => format!("[{text:?}]"),
                };
            }
        }
        "[..]".into()
    }

    pub fn contents(&self) -> Deps {
        let mut deps = self.summary.clone();
        for value in self.values.values() {
            include(&mut deps, value.clone());
        }
        deps
    }

    // Only remember keys with a dependency. A replacement discards the old
    // value. An unknown key can coincide with any previously observed key.
    pub fn insert(&mut self, key: Option<Key>, value: Deps) {
        if let Some(key) = key
            && (self.values.len() < LIMIT || self.values.contains_key(&key))
        {
            if value.is_empty() {
                self.values.remove(&key);
            } else {
                self.values.insert(key, value);
            }
        } else {
            include(&mut self.summary, value);
        }
    }

    pub fn lookup(&self, key: Option<&Key>) -> Deps {
        let Some(key) = key else {
            return self.contents();
        };
        let mut out = self.summary.clone();
        if let Some(deps) = self.values.get(key) {
            include(&mut out, deps.clone());
        }
        out
    }

    pub fn join(&mut self, other: &Self) {
        include(&mut self.summary, other.summary.clone());
        for (key, value) in &other.values {
            if let Some(previous) = self.values.get_mut(key) {
                include(previous, value.clone());
            } else {
                self.insert(Some(key.clone()), value.clone());
            }
        }
    }
}
