//! Final lengths for counted ranges. The ownership check always explores
//! both arms of an uncertain comparison. Known iteration counts help
//! recover a length on normal exhaustion only after checking every edge.
use super::*;
use crate::op::IntegerOp;
use crate::value::Value;

// Limit the number of paths separated only for counting. Additional
// conditions must agree on growth, just like unknown tests.
const MAX_GUARDS: usize = 4;

// List and view cursors use a limit and an index instead of the range
// countdown. Follow only short traversals where every continue and
// fallthrough edge advances exactly once toward the same limit.
pub(super) fn short_step(condition: &[Op], entry: &State, back: &[State]) -> bool {
    let [Op::LoadLocal(index), limit, comparison, rest @ ..] = condition else {
        return false;
    };
    if !rest.iter().all(control::marker) {
        return false;
    }
    let index = *index as usize;
    let current = &entry.locals[index].value.shape;
    if let Shape::Remaining(n) = current {
        return (1..=lists::LIMIT).contains(n)
            && back
                .iter()
                .all(|path| path.locals[index].value.shape == Shape::Remaining(n - 1));
    }
    let bound = |state: &State| match limit {
        Op::LoadLocal(i) => state.locals[*i as usize].value.integer(),
        Op::PushInt(Value::I64(n)) => Some(*n),
        _ => None,
    };
    let (Shape::Int(start), Some(stop)) = (current, bound(entry)) else {
        return false;
    };
    let next = match comparison {
        Op::Lt if *start < stop => start + 1,
        Op::Gt if *start > stop => start - 1,
        _ => return false,
    };
    start.abs_diff(stop) <= lists::LIMIT as u64
        && back.iter().all(|path| {
            path.locals[index].value.shape == Shape::Int(next) && bound(path) == Some(stop)
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Counter {
    pub step: usize,
    guards: Vec<(Partition, bool)>,
}

// Count a single threshold in either direction. A complementary test,
// such as i >= k, swaps the two groups without moving the boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Partition {
    At(i64),
    Below(i64),
    Through(i64),
}

impl Partition {
    fn contains(self, value: i64) -> bool {
        match self {
            Self::At(key) => value == key,
            Self::Below(key) => value < key,
            Self::Through(key) => value <= key,
        }
    }
}

pub(super) fn compare(op: &Op, a: &Fact, b: &Fact) -> Shape {
    if let (Shape::Remaining(n), Op::Gt, Shape::Int(0)) = (&a.shape, op, &b.shape) {
        return Shape::Bool(*n > 0);
    }
    if matches!(op, Op::Eq | Op::Ne)
        && let (Some(left), Some(right)) = (a.boolean(), b.boolean())
    {
        return Shape::Bool((left == right) == matches!(op, Op::Eq));
    }
    let (index, key, reversed) = match (&a.shape, &b.shape) {
        (index, Shape::Int(key)) => (index, *key, false),
        (Shape::Int(key), index) => (index, *key, true),
        _ => return Shape::Opaque,
    };
    let (test, positive) = match (op, reversed) {
        (Op::Eq, _) => (Partition::At(key), true),
        (Op::Ne, _) => (Partition::At(key), false),
        (Op::Lt, false) | (Op::Gt, true) => (Partition::Below(key), true),
        (Op::Ge, false) | (Op::Le, true) => (Partition::Below(key), false),
        (Op::Le, false) | (Op::Ge, true) => (Partition::Through(key), true),
        (Op::Gt, false) | (Op::Lt, true) => (Partition::Through(key), false),
        _ => return Shape::Opaque,
    };
    match *index {
        Shape::Int(n) => Shape::Bool(test.contains(n) == positive),
        Shape::Index { step, .. } => Shape::IndexTest {
            step,
            test,
            positive,
        },
        _ => Shape::Opaque,
    }
}

impl Fact {
    pub fn guards(&self) -> &[(Partition, bool)] {
        match &self.shape {
            Shape::Counting(c) | Shape::Counted(c) => &c.guards,
            _ => &[],
        }
    }
}

impl State {
    // Record a condition on the loop's own hidden counter. The test can
    // have travelled through another function or outlived its iteration.
    // Only the unique stamp of the current iteration can identify it.
    pub fn assume_index(&mut self, test: &Fact, taken: bool) {
        let Shape::IndexTest {
            step,
            test,
            positive,
        } = test.shape
        else {
            return;
        };
        for local in &mut self.locals {
            if let Shape::Counting(counter) = &mut local.value.shape
                && counter.step == step
            {
                if counter.guards.len() < MAX_GUARDS {
                    counter.guards.push((test, positive == taken));
                }
                break;
            }
        }
    }
}

struct Index {
    slot: usize,
    low: i128,
    stride: i64,
}

impl Index {
    // Recognize the compiler's i64 range advance. Every actual back edge
    // (including continue) must also prove this advance before we use it.
    fn from_loop(f: &CompiledFn, body: &[Op], entry: &State, count: usize) -> Option<Self> {
        let [
            ..,
            Op::LoadLocal(index),
            Op::LoadLocal(stride),
            Op::Integer(IntegerOp::WrappingAdd),
            Op::StoreLocal(target),
        ] = body
        else {
            return None;
        };
        let slot = *index as usize;
        if index != target || slot_type(f, slot) != &Ty::I64 {
            return None;
        }
        let start = entry.locals[slot].value.integer()?;
        let stride = entry.locals[*stride as usize].value.integer()?;
        if stride == 0 {
            return None;
        }
        let last = i128::from(start) + (count as i128 - 1) * i128::from(stride);
        i64::try_from(last).ok()?;
        Some(Self {
            slot,
            low: i128::from(start).min(last),
            stride,
        })
    }

    // In ascending order, each test is true in one half-open interval of
    // positions. Widen before subtracting so i64::MIN - 1 also fits.
    fn positions(&self, test: Partition, count: usize) -> std::ops::Range<usize> {
        let through = |bound: i128| {
            ((bound - self.low).div_euclid(i128::from(self.stride).abs()) + 1)
                .clamp(0, count as i128) as usize
        };
        match test {
            Partition::At(n) => through(i128::from(n) - 1)..through(i128::from(n)),
            Partition::Below(n) => 0..through(i128::from(n) - 1),
            Partition::Through(n) => 0..through(i128::from(n)),
        }
    }
}

pub(super) struct Range {
    index: Option<Index>,
    counter: usize,
    count: usize,
    initial: Vec<(usize, usize)>,
}

impl Range {
    pub fn long(f: &CompiledFn, condition: &[Op], body: &[Op], entry: &mut State) -> Option<Self> {
        let [Op::LoadLocal(counter), Op::PushInt(Value::I64(0)), Op::Gt] = condition else {
            return None;
        };
        let counter = *counter as usize;
        let Shape::Remaining(count) = entry.locals[counter].value.shape else {
            return None;
        };
        if count <= lists::LIMIT {
            return None;
        }
        entry.locals[counter].value = Fact::unknown();
        let initial = entry
            .locals
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                if let Shape::List(xs) = &item.value.shape
                    && item.place.is_none()
                {
                    Some((i, xs.len()?))
                } else {
                    None
                }
            })
            .collect();
        Some(Self {
            index: Index::from_loop(f, body, entry, count),
            counter,
            count,
            initial,
        })
    }

    pub fn start(&self, head: &mut State, step: usize) {
        head.locals[self.counter].value.shape = Shape::Counting(Counter {
            step,
            guards: Vec::new(),
        });
        if let Some(index) = &self.index {
            head.locals[index.slot].value.shape = Shape::Index {
                step,
                stride: index.stride,
            };
        }
        for &(i, _) in &self.initial {
            if let Shape::List(xs) = &mut head.locals[i].value.shape {
                xs.measure(step, i);
            }
        }
    }

    fn growth(&self, step: usize, back: &[State], slot: usize) -> Option<usize> {
        let growth = |path: &State| {
            let Shape::List(xs) = &path.locals[slot].value.shape else {
                return None;
            };
            xs.growth(step, slot)
        };
        let first = growth(back.first()?)?;
        if back.iter().all(|path| growth(path) == Some(first)) {
            return self.count.checked_mul(first);
        }
        // Split only at observed test boundaries. Every path consistent
        // with a segment has to give the same growth, even if a different
        // condition (e.g. the list's length) was also tested.
        let index = self.index.as_ref()?;
        let mut cuts = vec![0, self.count];
        let mut paths = Vec::new();
        for path in back {
            if path.locals[index.slot].value.shape != Shape::Advanced(step) {
                return None;
            }
            let mut guards = Vec::new();
            for &(test, positive) in path.locals[self.counter].value.guards() {
                let positions = index.positions(test, self.count);
                cuts.extend([positions.start, positions.end]);
                guards.push((positions, positive));
            }
            paths.push((guards, growth(path)?));
        }
        cuts.sort_unstable();
        cuts.dedup();
        let mut total = 0usize;
        for pair in cuts.windows(2) {
            let mut delta = None;
            for (guards, added) in &paths {
                if guards
                    .iter()
                    .all(|(positions, positive)| positions.contains(&pair[0]) == *positive)
                    && *delta.get_or_insert(*added) != *added
                {
                    return None;
                }
            }
            total = total.checked_add((pair[1] - pair[0]).checked_mul(delta?)?)?;
        }
        Some(total)
    }

    pub fn finish(&self, head: &mut State, step: usize, back: &[State]) {
        if !back.iter().all(|path| {
            matches!(&path.locals[self.counter].value.shape, Shape::Counted(c) if c.step == step)
        }) {
            return;
        }
        for &(i, initial) in &self.initial {
            if let Some(n) = self
                .growth(step, back, i)
                .and_then(|n| initial.checked_add(n))
                && i64::try_from(n).is_ok()
                && let Shape::List(xs) = &mut head.locals[i].value.shape
            {
                xs.complete(n);
            }
        }
    }
}
