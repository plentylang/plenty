//! Mirrors lexical cleanup. A move changes the slot responsible for an
//! arena. A loan ending or a last read does not run anybody's destructor.
use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct State {
    pub slots: Vec<Slot>,
    pub exited: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Slot {
    pub name: String,
    pub value: Value,
    pub arena: Option<Id>,
}

impl State {
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn get(&self, name: &str) -> Option<&Slot> {
        self.slots.iter().rev().find(|s| s.name == name)
    }

    pub fn local(&mut self, name: &str, at: &Token) -> Result<&mut Slot> {
        self.slots
            .iter_mut()
            .rev()
            .find(|s| s.name == name)
            .ok_or_else(|| at.error(format!("expected a local owner, found `{name}`")))
    }

    pub fn bind(&mut self, name: &str, value: Value) {
        self.slots.push(Slot {
            name: name.into(),
            value,
            arena: None,
        });
    }

    pub fn select(&self, name: &str, at: &Token) -> Result<Dependencies> {
        let slot = self
            .get(name)
            .ok_or_else(|| at.error(format!("unknown allocator `{name}`")))?;
        if let Some(id) = slot.arena {
            return Ok([(id, Evidence::new(at))].into());
        }
        if matches!(slot.value.shape, Shape::Selector) {
            let mut selected = slot.value.own.clone();
            // An unrestricted retained handle can also select a non-system
            // provider. Its identity carries no destruction obligation.
            if selected.is_empty() {
                selected.insert(usize::MAX, Evidence::new(at));
            }
            for e in selected.values_mut() {
                e.selection = at.location();
            }
            return Ok(selected);
        }
        Err(at.error(format!("`{name}` must be an arena or a captured default")))
    }

    pub fn assign(
        &mut self,
        name: &str,
        value: Value,
        arena: Option<Id>,
        at: &Token,
    ) -> Result<()> {
        if let Some(old) = self.get(name) {
            self.check(old, &value, "replacement", at)?;
            let slot = self.local(name, at)?;
            slot.value = value;
            slot.arena = arena;
        } else {
            self.slots.push(Slot {
                name: name.into(),
                value,
                arena,
            });
        }
        Ok(())
    }

    pub fn take_arena(&mut self, name: &str, at: &Token) -> Result<(Value, Id)> {
        let slot = self.local(name, at)?;
        let id = slot
            .arena
            .take()
            .ok_or_else(|| at.error("expected a live arena"))?;
        let deps = std::mem::take(&mut slot.value);
        if self
            .slots
            .iter()
            .any(|s| s.name == ACTIVE && s.value.own.contains_key(&id))
        {
            return Err(at.error(format!("cannot move `{name}` during an active selection")));
        }
        Ok((deps, id))
    }

    fn check(&self, owner: &Slot, escaping: &Value, reason: &str, at: &Token) -> Result<()> {
        let Some(id) = owner.arena else {
            return Ok(());
        };
        let conflict = |name: &str, value: &Value| -> Result<()> {
            let Some(trace) = value.all().remove(&id) else {
                return Ok(());
            };
            let path = value.path(id);
            let why = if trace.uncertain {
                "may depend"
            } else {
                "depends"
            };
            let via = if trace.via.is_empty() {
                String::new()
            } else {
                format!("\n  {}", trace.via)
            };
            Err(at.error(format!(
                "cannot destroy allocator `{}` during {reason}: `{name}{path}` {why} on it\n  {}: allocator selected here\n  {}: storage acquired here{via}\n  drop the dependent owner first or construct independent output",
                owner.name, trace.selection, trace.creation
            )))
        };
        conflict("escaping value", escaping)?;
        for slot in self.slots.iter().rev() {
            conflict(&slot.name, &slot.value)?;
        }
        Ok(())
    }

    pub fn drop_name(&mut self, name: &str, at: &Token) -> Result<()> {
        if let Some(old) = self.get(name) {
            self.check(old, &Value::default(), "explicit drop", at)?;
            let local = self.local(name, at)?;
            local.value = Value::default();
            local.arena = None;
        }
        Ok(())
    }

    pub fn cleanup(
        &mut self,
        start: usize,
        escaping: &Value,
        reason: &str,
        at: &Token,
    ) -> Result<()> {
        while self.len() > start {
            let dying = self.slots.pop().unwrap();
            self.check(&dying, escaping, reason, at)?;
        }
        Ok(())
    }

    pub fn join(&mut self, other: &Self, at: &Token) -> Result<()> {
        if other.exited {
            return Ok(());
        }
        if self.exited {
            self.clone_from(other);
            return Ok(());
        }
        if self.len() != other.len() {
            return Err(at.error("cannot prove cleanup across different scopes"));
        }
        for (left, right) in self.slots.iter_mut().zip(&other.slots) {
            if left.name != right.name || left.arena != right.arena {
                return Err(at.error(format!(
                    "cannot prove the same live allocator identity for `{}` on all paths",
                    left.name
                )));
            }
            left.value.join(&right.value);
        }
        Ok(())
    }
}
