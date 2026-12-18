//! Final lengths for counted ranges. The ownership check always explores
//! both arms of an uncertain comparison. Known iteration counts help
//! recover a common exit length only after checking every edge.
use super::*;
use crate::op::IntegerOp;
use crate::value::Value;
use std::collections::BTreeMap;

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
    guards: Vec<Guard>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Metric {
    Index(i64),
    // Length at the point of observation, relative to the original
    // slot at the start of this step. A later write cannot change it.
    Length { slot: usize, added: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Guard {
    metric: Metric,
    test: Partition,
    positive: bool,
}

impl Guard {
    pub fn negated(mut self) -> Self {
        self.positive = !self.positive;
        self
    }
}

// Count a single threshold in either direction. A complementary test,
// such as i >= k, swaps the two groups without moving the boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Partition {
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
    let (value, key, reversed) = match (&a.shape, &b.shape) {
        (value, Shape::Int(key)) => (value, *key, false),
        (Shape::Int(key), value) => (value, *key, true),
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
    match *value {
        Shape::Int(n) => Shape::Bool(test.contains(n) == positive),
        Shape::Measure { step, metric } => Shape::RangeTest {
            step,
            guard: Guard {
                metric,
                test,
                positive,
            },
        },
        _ => Shape::Opaque,
    }
}

impl Fact {
    pub fn guards(&self) -> &[Guard] {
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
    pub fn assume_range(&mut self, test: &Fact, taken: bool) {
        let Shape::RangeTest { step, guard } = test.shape else {
            return;
        };
        for local in &mut self.locals {
            if let Shape::Counting(counter) = &mut local.value.shape
                && counter.step == step
            {
                if counter.guards.len() < MAX_GUARDS {
                    counter
                        .guards
                        .push(if taken { guard } else { guard.negated() });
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
}

// Between adjacent thresholds each possible path adds a constant number
// of items. A length that cannot be determined drops out of this map.
// Its tests then admit either path for the rest of the loop.
struct Growth {
    len: usize,
    added: usize,
    next: usize,
}

impl Growth {
    fn new(len: usize) -> Self {
        Self {
            len,
            added: 0,
            next: usize::MAX,
        }
    }

    fn agree(&mut self, step: usize, slot: usize, paths: &[&State]) -> Option<usize> {
        let mut growth = paths.iter().map(|path| {
            let Shape::List(xs) = &path.locals[slot].value.shape else {
                return None;
            };
            xs.growth(step, slot)
        });
        let added = growth.next()??;
        if !growth.all(|n| n == Some(added)) {
            return None;
        }
        let span = if added > 0 && self.next < usize::MAX {
            (self.next - self.len).div_ceil(added)
        } else {
            usize::MAX
        };
        self.added = added;
        self.next = usize::MAX;
        Some(span)
    }

    fn advance(&mut self, span: usize) -> Option<()> {
        self.len = self.len.checked_add(self.added.checked_mul(span)?)?;
        i64::try_from(self.len).ok()?;
        Some(())
    }
}

impl Partition {
    // In ascending order, each test is true in one half-open interval.
    // Widen before subtracting so i64::MIN - 1 also fits. Convert back
    // to execution order before combining index tests with length tests.
    fn positions(self, low: i128, stride: i64, count: usize) -> std::ops::Range<usize> {
        let through = |bound: i128| {
            ((bound - low).div_euclid(i128::from(stride).abs()) + 1).clamp(0, count as i128)
                as usize
        };
        let interval = match self {
            Self::At(n) => through(i128::from(n) - 1)..through(i128::from(n)),
            Self::Below(n) => 0..through(i128::from(n) - 1),
            Self::Through(n) => 0..through(i128::from(n)),
        };
        if stride < 0 {
            count - interval.end..count - interval.start
        } else {
            interval
        }
    }
}

impl Guard {
    // Record the next point where this test can change. List thresholds
    // become iteration counts once the matching paths agree on growth.
    fn allows(
        self,
        index: Option<&Index>,
        count: usize,
        at: usize,
        stop: &mut usize,
        lengths: &mut BTreeMap<usize, Growth>,
    ) -> bool {
        let (positions, value, next) = match self.metric {
            Metric::Index(_) => {
                let Some(index) = index else { return true };
                (
                    self.test.positions(index.low, index.stride, count),
                    at,
                    stop,
                )
            }
            Metric::Length { slot, added } => {
                let Some(list) = lengths.get_mut(&slot) else {
                    return true;
                };
                (
                    self.test.positions(added as i128, 1, usize::MAX),
                    list.len,
                    &mut list.next,
                )
            }
        };
        for cut in [positions.start, positions.end] {
            if cut > value {
                *next = (*next).min(cut);
            }
        }
        positions.contains(&value) == self.positive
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
            head.locals[index.slot].value.shape = Shape::Measure {
                step,
                metric: Metric::Index(index.stride),
            };
        }
        for &(i, _) in &self.initial {
            if let Shape::List(xs) = &mut head.locals[i].value.shape {
                xs.measure(step, i);
            }
        }
    }

    // Only the stable head covers all iterations. Its back edges and
    // breaks must agree on when execution leaves the loop. Never discard
    // a path or a dependency, including earlier partial approximations.
    pub fn finish(&self, step: usize, back: &[State], breaks: &mut [State], exits: &mut [State]) {
        if !back.iter().all(|path| {
            matches!(&path.locals[self.counter].value.shape, Shape::Counted(c) if c.step == step)
        }) || !breaks.iter().all(|path| {
            matches!(&path.locals[self.counter].value.shape, Shape::Counting(c) if c.step == step)
        }) {
            return;
        }
        let index = self.index.as_ref().filter(|index| {
            back.iter()
                .all(|path| path.locals[index.slot].value.shape == Shape::Advanced(step))
        });
        let mut lengths: BTreeMap<_, _> = self
            .initial
            .iter()
            .map(|&(slot, len)| (slot, Growth::new(len)))
            .collect();

        // Each pass finishes, crosses a threshold or loses a length.
        // Zero growth can last until the next index cut.
        let mut at = 0;
        while at < self.count && !lengths.is_empty() {
            let mut stop = self.count;
            let mut possible = |path: &&State| {
                path.locals[self.counter]
                    .value
                    .guards()
                    .iter()
                    .all(|guard| guard.allows(index, self.count, at, &mut stop, &mut lengths))
            };
            let mut paths: Vec<_> = back.iter().filter(&mut possible).collect();
            let continuing = paths.len();
            paths.extend(breaks.iter().filter(possible));
            if paths.is_empty() || (continuing != 0 && paths.len() > continuing) {
                // In particular, an unknown condition might end the loop
                // now or let a later iteration change the length.
                return;
            }
            let mut span = stop - at;
            let known = lengths.len();
            lengths.retain(|&slot, list| {
                let Some(until) = list.agree(step, slot, &paths) else {
                    return false;
                };
                span = span.min(until);
                true
            });
            // A guard may have excluded a path using a length we just
            // lost. It can only justify the current iteration. A break
            // contributes its own final writes exactly once.
            if lengths.len() < known || continuing == 0 {
                span = 1;
            }
            if !lengths
                .values_mut()
                .all(|list| list.advance(span).is_some())
            {
                return;
            }
            if continuing == 0 {
                break;
            }
            at += span;
        }
        for state in exits.iter_mut().chain(breaks) {
            for (&slot, list) in &lengths {
                if let Shape::List(xs) = &mut state.locals[slot].value.shape {
                    xs.complete(list.len);
                }
            }
        }
    }
}
