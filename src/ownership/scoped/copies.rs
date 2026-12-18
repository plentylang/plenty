//! Owning copies separate newly allocated containers from shared leaves.
//! The runtime uses the same slice arithmetic and recursively copies the
//! selected elements with `try_copy_into`.
use super::*;
use crate::collection_opcodes::{SLICE_START, SLICE_STOP};

#[derive(Clone, Copy, Debug)]
pub(super) struct Bounds {
    pub start: Option<i64>,
    pub stop: Option<i64>,
    pub step: i64,
}

impl Bounds {
    pub fn whole(self) -> bool {
        self.start.unwrap_or(0) == 0 && self.stop.is_none() && self.step == 1
    }

    pub fn positions(self, len: usize) -> (usize, i64, usize) {
        let flags = self.start.map_or(0, |_| SLICE_START) | self.stop.map_or(0, |_| SLICE_STOP);
        crate::slice_positions::slice_positions(
            len,
            self.start.unwrap_or(0),
            self.stop.unwrap_or(0),
            self.step,
            flags,
        )
    }

    // List and view operations encode omission in flags. The consuming
    // slice method takes two explicit indices. A span gives a row count.
    pub fn direct(args: &[Operand]) -> Option<Self> {
        let (start, stop, step, flags) = match args {
            [] => {
                return Some(Self {
                    start: None,
                    stop: None,
                    step: 1,
                });
            }
            [start, stop] => (start, stop, 1, SLICE_START | SLICE_STOP),
            [start, stop, flags] => (start, stop, 1, flags.value.integer()?),
            [start, stop, step, flags] => {
                (start, stop, step.value.integer()?, flags.value.integer()?)
            }
            _ => return None,
        };
        let bound = |arg: &Operand, mask| {
            if flags & mask == 0 {
                Some(None)
            } else {
                arg.value.integer().map(Some)
            }
        };
        (step != 0).then_some(Self {
            start: bound(start, SLICE_START)?,
            stop: bound(stop, SLICE_STOP)?,
            step,
        })
    }

    pub fn span(args: &[Operand]) -> Option<Self> {
        let [start, count] = args else {
            return None;
        };
        let start = start.value.integer()?;
        let count = count.value.integer()?;
        (start >= 0 && count >= 0).then_some(Self {
            start: Some(start),
            stop: Some(start.checked_add(count)?),
            step: 1,
        })
    }

    // Allocator.slice receives two i64 | Unset arguments and a
    // NonZero[i64]. An unknown integer is different from an omitted one.
    pub fn selected(args: &[Operand]) -> Option<Self> {
        let [start, stop, step] = args else {
            return None;
        };
        let bound = |arg: &Operand| {
            let Shape::Variants(arms) = &arg.value.shape else {
                return None;
            };
            let (name, value) = arms.get(&arg.value.tag()?)?;
            match name.as_str() {
                "std.alloc.Unset" => Some(None),
                "i64" => value.integer().map(Some),
                _ => None,
            }
        };
        let step = step.value.field(0).integer()?;
        (step != 0).then_some(Self {
            start: bound(start)?,
            stop: bound(stop)?,
            step,
        })
    }
}

// The runtime rebuilds collections and boxes recursively in the copy
// destination. Text and Shared leaves can keep the source's backing.
// Use the same type graph that decides which copies are admitted.
fn copy_backing(ty: &Ty, mut source: Deps, destination: &Deps) -> Deps {
    let facts = ty.copy_facts();
    if facts.complete
        && facts.copyable
        && !facts.recursive
        && !facts.shared
        && !facts.owned_text
        && !ty.contains_reference()
    {
        source.clear();
    }
    if ty.managed() && ty.affine() && !matches!(ty, Ty::Shared(_)) {
        include(&mut source, destination.clone());
    }
    source
}

impl List {
    fn rebuild(&mut self, element: &Ty, destination: &Deps) {
        if self.len() != Some(self.tail.len()) {
            let source = std::mem::take(&mut self.prefix).into_item();
            self.prefix = lists::Prefix::from_item(&source.duplicate(element, destination));
        }
        for item in &mut self.tail {
            *item = item.duplicate(element, destination);
        }
    }
}

impl Fact {
    // Keep the spelling of bounded text for key equality. The caller
    // supplies the backing, which differs between views and fresh slices.
    pub(super) fn text_slice(&self, bounds: Option<Bounds>, mut result: Self) -> Self {
        let (Some(bounds), Shape::Text(text, len)) = (bounds, &self.shape) else {
            return result;
        };
        let (first, step, count) = bounds.positions(*len);
        let chars: Vec<_> = text.chars().collect();
        let selected: String = (0..count)
            .map(|k| chars[crate::slice_positions::slice_position(first, step, k)])
            .collect();
        result.shape = Shape::Text(selected.into(), count);
        result
    }

    // Recursion follows the bounded facts, never an arbitrarily recursive
    // type. An opaque payload retains every possible shared dependency.
    fn duplicate(&self, ty: &Ty, destination: &Deps) -> Self {
        let shape =
            match (ty, &self.shape) {
                (Ty::List(element), _) => {
                    let mut items = match &self.shape {
                        Shape::List(items) => items.clone(),
                        _ => List::many(self.all()),
                    };
                    items.rebuild(element, destination);
                    Shape::List(items)
                }
                (Ty::Set(key) | Ty::Dict(key, _), _) => {
                    let mut table = match &self.shape {
                        Shape::Table(table) => table.clone(),
                        _ => Table::many(self.all()),
                    };
                    for entry in table.entries_mut() {
                        entry.key = copy_backing(key, std::mem::take(&mut entry.key), destination);
                        entry.value = if let Ty::Dict(_, value) = ty {
                            entry.value.duplicate(value, destination)
                        } else {
                            Self::unknown()
                        };
                    }
                    Shape::Table(table)
                }
                (Ty::Box(element), Shape::Fields(fields)) if fields.len() == 1 => Shape::Fields(
                    vec![("value".into(), fields[0].1.duplicate(element, destination))],
                ),
                (Ty::Class(class), Shape::Fields(fields))
                    if self.own.is_empty() && fields.len() == class.get().fields.len() =>
                {
                    return Self::fields(fields.iter().zip(&class.get().fields).map(
                        |((name, value), (_, ty))| (name.clone(), value.duplicate(ty, destination)),
                    ));
                }
                (Ty::Enum(t), Shape::Variants(arms)) if self.own.is_empty() => {
                    let definition = t.get();
                    let mut arms = arms.clone();
                    for (&tag, (_, value)) in &mut arms {
                        let Some(variant) = definition.variants.get(tag) else {
                            return self.opaque_copy(ty, destination);
                        };
                        match variant.fields.as_slice() {
                            [] => {}
                            [one] => *value = value.duplicate(one, destination),
                            types => {
                                let Shape::Fields(fields) = &mut value.shape else {
                                    return self.opaque_copy(ty, destination);
                                };
                                if !value.own.is_empty() || fields.len() != types.len() {
                                    return self.opaque_copy(ty, destination);
                                }
                                for ((_, field), ty) in fields.iter_mut().zip(types) {
                                    *field = field.duplicate(ty, destination);
                                }
                            }
                        }
                    }
                    return Self::new(Shape::Variants(arms));
                }
                (Ty::Str | Ty::Shared(_), _) | (Ty::Bool, Shape::Bool(_)) => {
                    return self.clone();
                }
                (_, Shape::Int(_)) if ty.is_int() => return self.clone(),
                _ => return self.opaque_copy(ty, destination),
            };
        Self {
            own: destination.clone(),
            shape,
        }
    }

    fn opaque_copy(&self, ty: &Ty, destination: &Deps) -> Self {
        let mut item = Self::opaque(copy_backing(ty, self.all(), destination));
        item.uncertain();
        item
    }

    pub(super) fn copied(&self, ty: &Ty, out: Deps, at: &Position) -> Result<Self> {
        if self.controls() {
            return Err("cannot copy a controlled owner".into());
        }
        let mut result = self.duplicate(ty, &Self::fresh(out, at).own);
        let facts = ty.facts();
        if facts.owned_text || facts.shared {
            result.via(at, "copy may retain shared backing");
        }
        Ok(result.fallible())
    }

    pub(super) fn selected_rows(&self, bounds: Option<Bounds>) -> Result<List> {
        if self.controls() {
            return Err("cannot slice a collection containing a controlled owner".into());
        }
        Ok(match &self.shape {
            Shape::List(rows) => rows.select(bounds),
            _ => List::many(self.all()),
        })
    }

    pub(super) fn sliced(&self, ty: &Ty, own: Deps, bounds: Option<Bounds>) -> Result<Self> {
        let Ty::List(element) = ty else {
            return Err("expected a list slice".into());
        };
        let mut rows = self.selected_rows(bounds)?;
        rows.rebuild(element, &own);
        Ok(Self {
            own,
            shape: Shape::List(rows),
        }
        .fallible())
    }
}
