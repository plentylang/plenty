//! Keep a bounded suffix in order. The prefix shares one dependency set.
//! Count it where possible so deleting its last element clears that set.
//! Never widen a destruction right to a set of possible dependencies.
use super::*;

pub(super) const LIMIT: usize = 8;

// A relative length is opaque to the program. Only the matching loop
// iteration can use it, and only to compare growth on its back edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Length {
    Exact(usize),
    From {
        step: usize,
        slot: usize,
        added: usize,
    },
    Unknown,
}

impl Length {
    fn add(self, n: usize) -> Self {
        match self {
            Self::Exact(len) => len.checked_add(n).map_or(Self::Unknown, Self::Exact),
            Self::From { step, slot, added } => added
                .checked_add(n)
                .map_or(Self::Unknown, |added| Self::From { step, slot, added }),
            Self::Unknown => Self::Unknown,
        }
    }

    fn decrement(&mut self) {
        match self {
            Self::Exact(n) | Self::From { added: n, .. } if *n > 0 => *n -= 1,
            _ => *self = Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct List {
    pub prefix: Deps,
    length: Length,
    pub tail: Vec<Fact>,
}

impl Default for List {
    fn default() -> Self {
        Self {
            length: Length::Exact(0),
            ..Self::many(Deps::new())
        }
    }
}

impl List {
    pub fn many(prefix: Deps) -> Self {
        Self {
            prefix,
            length: Length::Unknown,
            tail: Vec::new(),
        }
    }

    pub fn len(&self) -> Option<usize> {
        match self.length {
            Length::Exact(len) => Some(len),
            _ => None,
        }
    }

    pub fn length_shape(&self) -> Shape {
        match self.length {
            Length::Exact(n) => i64::try_from(n).map_or(Shape::Opaque, Shape::Int),
            Length::From { step, slot, added } => Shape::Measure {
                step,
                metric: ranges::Metric::Length { slot, added },
            },
            Length::Unknown => Shape::Opaque,
        }
    }

    fn prefix_len(&self) -> Option<usize> {
        self.len()?.checked_sub(self.tail.len())
    }

    pub fn measure(&mut self, step: usize, slot: usize) {
        if self.length == Length::Unknown {
            self.length = Length::From {
                step,
                slot,
                added: 0,
            };
        }
    }

    pub fn growth(&self, step: usize, slot: usize) -> Option<usize> {
        match self.length {
            Length::From {
                step: start,
                slot: base,
                added,
            } if start == step && base == slot => Some(added),
            _ => None,
        }
    }

    pub fn complete(&mut self, len: usize) {
        if len >= self.tail.len() {
            self.length = Length::Exact(len);
        }
    }

    pub fn contents(&self) -> Deps {
        let mut deps = self.prefix.clone();
        for item in &self.tail {
            include(&mut deps, item.all());
        }
        deps
    }

    // A long slice can reverse the known suffix into its summarized
    // prefix. Inspect only the bounded tail at each end of the transfer.
    // The caller has ruled out duplicating any destruction rights.
    pub fn select(&self, bounds: Option<copies::Bounds>) -> Self {
        if self.len() == Some(0) || bounds.is_some_and(|b| b.whole()) {
            return self.clone();
        }
        let (Some(bounds), Some(len)) = (bounds, self.len()) else {
            let mut rows = Self::many(self.contents());
            rows.uncertain_prefix();
            return rows;
        };
        let (first, step, count) = bounds.positions(len);
        let position = |k| crate::slice_positions::slice_position(first, step, k);
        let split = len - self.tail.len();
        let summarized = count.saturating_sub(LIMIT);
        let mut prefix = Deps::new();
        if summarized > 0 {
            if first.min(position(summarized - 1)) < split {
                include(&mut prefix, self.prefix.clone());
            }
            for (i, item) in self.tail.iter().enumerate() {
                let delta = (split + i) as i128 - first as i128;
                let step = i128::from(step);
                if delta % step == 0 && (0..summarized as i128).contains(&(delta / step)) {
                    include(&mut prefix, item.all());
                }
            }
        }
        let tail = (summarized..count)
            .map(|k| {
                let index = position(k);
                if index >= split {
                    self.tail[index - split].clone()
                } else {
                    let mut item = Fact::opaque(self.prefix.clone());
                    item.uncertain();
                    item
                }
            })
            .collect();
        Self {
            prefix,
            length: Length::Exact(count),
            tail,
        }
    }

    pub fn path(&self, id: Id) -> String {
        if self.prefix.contains_key(&id) {
            return "[..]".into();
        }
        for (i, item) in self.tail.iter().enumerate() {
            if item.all().contains_key(&id) {
                let index = if let Some(len) = self.prefix_len() {
                    (len + i).to_string()
                } else {
                    format!("-{}", self.tail.len() - i)
                };
                return format!("[{index}]{}", item.path(id));
            }
        }
        "[..]".into()
    }

    fn widen(&mut self, keep: usize) -> Result<()> {
        let count = self.tail.len() - keep;
        for item in self.tail.drain(..count) {
            if item.controls() {
                return Err("cannot lose an allocator owner in an unknown list prefix".into());
            }
            include(&mut self.prefix, item.all());
        }
        Ok(())
    }

    // A sort or an unknown swap preserves length and membership. A
    // later extraction can depend on any of the original elements.
    pub fn forget_order(&mut self) -> Result<()> {
        self.widen(0)?;
        self.uncertain_prefix();
        Ok(())
    }

    pub fn append(&mut self, item: Fact) -> Result<()> {
        if self.tail.len() == LIMIT {
            self.widen(LIMIT - 1)?;
        }
        self.tail.push(item);
        self.length = self.length.add(1);
        Ok(())
    }

    pub fn insert(&mut self, index: Option<i64>, value: Fact) -> Result<()> {
        if let Some(i) = index.and_then(|i| self.offset(i))
            && i <= self.tail.len()
        {
            self.tail.insert(i, value);
            if self.tail.len() > LIMIT {
                self.widen(LIMIT)?;
            }
        } else {
            // Unless we can locate the insertion, it can shift any item.
            self.widen(0)?;
            include(&mut self.prefix, value.all());
        }
        self.length = self.length.add(1);
        Ok(())
    }

    pub fn extend(&mut self, other: Self) -> Result<()> {
        let count = other.prefix_len();
        if count != Some(0) {
            self.widen(0)?;
            include(&mut self.prefix, other.prefix);
            self.length = count.map_or(Length::Unknown, |n| self.length.add(n));
        }
        for item in other.tail {
            self.append(item)?;
        }
        Ok(())
    }

    fn offset(&self, index: i64) -> Option<usize> {
        usize::try_from(index).ok()?.checked_sub(self.prefix_len()?)
    }

    // Negative indices count from the known end even after a loop join.
    // A nonnegative index into an unknown prefix can hit the suffix too.
    pub fn known(&self, index: Option<i64>) -> Option<usize> {
        let index = index?;
        let i = if index < 0 {
            self.tail
                .len()
                .checked_sub(usize::try_from(index.unsigned_abs()).ok()?)?
        } else {
            self.offset(index)?
        };
        (i < self.tail.len()).then_some(i)
    }

    pub fn contains_index(&self, index: Option<i64>) -> Option<bool> {
        if self.known(index).is_some() {
            return Some(true);
        }
        let len = self.len()? as i128;
        if len == 0 {
            return Some(false);
        }
        Some((-len..len).contains(&(index? as i128)))
    }

    fn may_hit_tail(&self, index: Option<i64>) -> bool {
        index.is_none_or(|i| i >= 0 && self.len().is_none())
    }

    pub fn pop(&mut self, index: Option<i64>) -> Result<Fact> {
        if let Some(i) = self.known(index) {
            self.length.decrement();
            return Ok(Fact::variant(1, "Some", self.tail.remove(i)));
        }
        if let (Some(i), Some(len)) = (index, self.len()) {
            if i as i128 >= len as i128 || (i as i128) < -(len as i128) {
                return Ok(Fact::variant(0, "None", Fact::unknown()));
            }
            self.length.decrement();
            let value = if self.prefix_len() == Some(0) {
                std::mem::take(&mut self.prefix)
            } else {
                self.uncertain_prefix();
                self.prefix.clone()
            };
            return Ok(Fact::variant(1, "Some", Fact::opaque(value)));
        }
        if self.may_hit_tail(index) {
            self.widen(0)?;
        }
        // Both the in-bounds and out-of-bounds case may be reachable.
        self.length = Length::Unknown;
        self.uncertain_prefix();
        Ok(Fact::opaque(self.prefix.clone()).option())
    }

    fn uncertain_prefix(&mut self) {
        for trace in self.prefix.values_mut() {
            trace.uncertain = true;
        }
    }

    pub fn replace(&mut self, index: Option<i64>, value: Fact) -> Result<Fact> {
        if let Some(i) = self.known(index) {
            return Ok(std::mem::replace(&mut self.tail[i], value));
        }
        if value.controls() {
            return Err(
                "cannot transfer allocator ownership through an uncertain list index".into(),
            );
        }
        if self.may_hit_tail(index) || self.prefix_len() == Some(0) {
            self.widen(0)?;
        }
        if self.prefix_len() == Some(1) {
            return Ok(Fact::opaque(std::mem::replace(
                &mut self.prefix,
                value.all(),
            )));
        }
        let mut previous = Fact::opaque(self.prefix.clone());
        previous.uncertain();
        include(&mut self.prefix, value.all());
        self.uncertain_prefix();
        Ok(previous)
    }

    pub fn join(&mut self, other: &Self) -> Result<()> {
        let common = self.tail.len().min(other.tail.len());
        self.widen(common)?;
        let mut other = other.clone();
        other.widen(common)?;
        if self.length != other.length {
            self.length = Length::Unknown;
        }
        include(&mut self.prefix, other.prefix);
        for (a, b) in self.tail.iter_mut().zip(&other.tail) {
            a.join(b)?;
        }
        Ok(())
    }
}
