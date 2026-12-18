//! Collection owners, payloads, and fallible publication are independent.
use super::*;
use crate::boxed::BoxOp;
use crate::collection::{CollectionOp as C, Query};

impl Fact {
    pub(super) fn collection(ty: &Ty, own: Deps) -> Self {
        let shape = match ty {
            Ty::List(_) => Shape::List(List::default()),
            Ty::Set(_) | Ty::Dict(..) => Shape::Table(Table::default()),
            _ => Shape::Opaque,
        };
        Self { own, shape }
    }

    pub(super) fn copied(&self, out: Deps, at: &Position) -> Result<Self> {
        if self.controls() {
            return Err("cannot copy a controlled owner".into());
        }
        let mut result = Self::fresh(out, at);
        match &self.shape {
            Shape::List(_) | Shape::Table(_) => {
                let mut nested = self.contents();
                include(&mut nested, result.own.clone());
                result.shape = if matches!(self.shape, Shape::List(_)) {
                    Shape::List(List::many(nested))
                } else {
                    Shape::Table(Table::many(nested))
                };
            }
            _ => include(&mut result.own, self.all()),
        }
        result.uncertain();
        result.via(at, "copy may retain shared backing");
        Ok(result.fallible())
    }

    pub(super) fn sliced_items(&self) -> Result<Deps> {
        if self.controls() {
            return Err("cannot slice a collection containing a controlled owner".into());
        }
        // A view or an opaque projection does not distinguish its
        // borrowed buffer from the backing of nested shared values.
        Ok(if matches!(self.shape, Shape::List(_)) {
            self.contents()
        } else {
            self.all()
        })
    }

    fn lookup(&self, index: Option<i64>) -> Self {
        match &self.shape {
            Shape::List(items) => {
                if let Some(i) = items.known(index) {
                    return items.tail[i].clone();
                }
                if items.tail.iter().any(Fact::controls) {
                    return self.borrowed();
                }
                let mut out = Self::opaque(items.contents());
                out.uncertain();
                out
            }
            Shape::Table(items) => Self::opaque(items.contents()),
            _ => Self::opaque(self.all()),
        }
    }
}

impl Frame<'_, '_> {
    pub(super) fn collection(&mut self, mut s: State, op: &C) -> Result<Paths> {
        if self.selected(&s)
            && matches!(
                op,
                C::TryNew(_)
                    | C::TryCopy(_)
                    | C::ListTrySlice(_)
                    | C::ListSlice(_)
                    | C::TextTrySlice
                    | C::TextTryConcat
                    | C::FormatValue(_)
                    | C::FormatScalar(_)
            )
        {
            return Err(self.unknown(&format!(
                "an unrouted factory {} under a selected allocator",
                super::operations::short(op)
            )));
        }
        let (inputs, output) = op.signature();
        let args = s.args(inputs.len())?;
        let first = || &args[0].value;
        let index = || args[1].value.integer();
        if matches!(
            op,
            C::ElementRef(..)
                | C::Get(_)
                | C::IterGet(_)
                | C::ViewItem(..)
                | C::ListGet(_)
                | C::ViewNew(..)
                | C::ViewSpan(_)
        ) && args[0].place.is_none()
            && first().controls()
        {
            return Err(self.unknown("projection from a temporary collection with an allocator"));
        }
        let result = match op {
            C::Range(_) => Fact::unknown(),
            C::Next(_) => return self.advance(s, &args[0]),
            C::ListRowsRef(_) => Fact::new(Shape::Rows(args[0].target()?.clone())),
            C::ListRowBytesRef(_) => Fact::unknown(),
            C::ListRowRef(_, mutable) => {
                let Shape::Rows(source) = &first().shape else {
                    return Err(self.unknown("a list row without its original collection"));
                };
                let at = args[2].value.integer();
                let value = s.at(source)?.lookup(at);
                if *mutable {
                    s.stack.push(Operand {
                        place: Some(source.clone().project(Part::Element(at))),
                        ..Operand::new(value)
                    });
                    return Ok(vec![s]);
                }
                if value.controls() {
                    value.borrowed()
                } else {
                    value
                }
            }
            C::ListRowTake(_) => {
                let Shape::Rows(source) = &first().shape else {
                    return Err(self.unknown("a list row without its original collection"));
                };
                // The consumed source is in a compiler-only slot. Keeping
                // all its backing live until cleanup covers an early exit
                // with untaken rows. We cannot duplicate destruction rights.
                let list = s.at(source)?;
                if list.controls() {
                    return Err(self.unknown("iteration moving a controlled allocator"));
                }
                list.lookup(args[2].value.integer())
            }
            C::TryNew(ty) => Fact::collection(ty, Deps::new()).fallible(),
            C::TryCopy(_) => first().copied(Deps::new(), &self.at)?,
            C::TryReserve(_) => Fact::unknown().fallible(),
            C::TryInsert(_)
            | C::ListTryInsert(_)
            | C::SetTryInsert(_)
            | C::ListPushWithin(_)
            | C::HashInsertWithin(_)
            | C::TryExtend(_)
            | C::DictTryUpdate(_)
            | C::SetTryUpdate(_) => {
                return self.insert(s, op, args);
            }
            C::Clear(ty) => {
                let place = args[0].target()?;
                let mut previous = s.replace(place, Fact::collection(ty, first().own.clone()))?;
                if !matches!(previous.shape, Shape::List(_) | Shape::Table(_)) {
                    return Err(self.unknown("clearing an untracked collection"));
                }
                // The outer storage remains live in the destination.
                previous.own.clear();
                self.destroy(&mut s, &previous, &place.name(self.f), "clear")?;
                Fact::unknown()
            }
            C::ListPop(_) => {
                let place = args[0].target()?;
                let mut target = first().clone();
                let Shape::List(items) = &mut target.shape else {
                    return Err(self.unknown("removal from an untracked list"));
                };
                let removed = items.pop(index())?;
                let old = Operand {
                    moved: Some(place.clone().project(Part::Element(index()))),
                    value: removed,
                    ..Operand::default()
                };
                self.movable(&s, &old)?;
                s.replace(place, target)?;
                old.value
            }
            C::ElementRef(Ty::Dict(..), mutable) => {
                if let Shape::Table(table) = &first().shape
                    && let Some(key) = args[1].value.key()
                    && table.exact(&key)
                {
                    let value = table.entries[&key].value.clone();
                    s.stack.push(args[0].project(Part::Key(key), value));
                    return Ok(vec![s]);
                }
                if *mutable {
                    return Err(self.unknown("a write through an uncertain dictionary key"));
                }
                first().borrowed()
            }
            C::ElementRef(_, _) => {
                let element = first().lookup(index());
                s.stack
                    .push(args[0].project(Part::Element(index()), element));
                return Ok(vec![s]);
            }
            C::Get(Ty::Dict(..)) => match &first().shape {
                Shape::Table(_) if first().controls() => first().borrowed(),
                Shape::Table(table) => table.lookup(args[1].value.key().as_ref()),
                _ => first().lookup(None),
            },
            C::Get(_)
            | C::IterGet(_)
            | C::ViewItem(_, _)
            | C::ListScalarGetRef(_)
            | C::ListScalarGetView(_) => first().lookup(index()),
            C::ListGet(_) => {
                let present = if let Shape::List(xs) = &first().shape {
                    xs.contains_index(index())
                } else {
                    None
                };
                first().lookup(index()).option_if(present)
            }
            C::ListGetRef(..) | C::DictGetRef(..) => {
                let (part, present) = match &first().shape {
                    Shape::List(xs) => (
                        xs.known(index()).map(|_| Part::Element(index())),
                        xs.contains_index(index()),
                    ),
                    Shape::Table(table) => {
                        let key = args[1].value.key();
                        let present = table.contains(key.as_ref());
                        (key.filter(|k| table.exact(k)).map(Part::Key), present)
                    }
                    _ => return Err(self.unknown("a borrow from an untracked collection")),
                };
                if present == Some(false) {
                    Fact::variant(0, "None", Fact::unknown())
                } else {
                    let part = part.ok_or_else(|| self.unknown("an uncertain borrowed element"))?;
                    let target = args[0].target()?.clone().project(part);
                    Fact::variant(1, "Some", Fact::new(Shape::Referent(target)))
                }
            }
            C::SetDiscard(_) | C::SetPop(_) => {
                let mut remaining = first().clone();
                let Shape::Table(table) = &mut remaining.shape else {
                    return Err(self.unknown("removal from an untracked set"));
                };
                let key = args.get(1).and_then(|arg| arg.value.key());
                let result = if matches!(op, C::SetPop(_)) {
                    table.pop_member()?
                } else {
                    let present = table.contains(key.as_ref());
                    table.remove(key.as_ref())?;
                    present.map_or_else(Fact::unknown, |b| Fact::new(Shape::Bool(b)))
                };
                if key.is_none() {
                    remaining.uncertain();
                }
                s.replace(args[0].target()?, remaining)?;
                result
            }
            C::DictGet(_) | C::DictPop(_) => {
                let key = args[1].value.key();
                let (mut item, present) = if let Shape::Table(table) = &first().shape {
                    (table.lookup(key.as_ref()), table.contains(key.as_ref()))
                } else {
                    (first().lookup(None), None)
                };
                if matches!(op, C::DictPop(_)) {
                    let mut remaining = first().clone();
                    if let Shape::Table(table) = &mut remaining.shape {
                        table.remove(key.as_ref())?;
                    }
                    if item.controls() {
                        let place = args[0].target()?;
                        let moved = key.clone().map(|k| place.clone().project(Part::Key(k)));
                        self.movable(
                            &s,
                            &Operand {
                                value: item.clone(),
                                moved,
                                ..Operand::default()
                            },
                        )?;
                    }
                    if key.is_none() {
                        remaining.uncertain();
                    }
                    s.replace(args[0].target()?, remaining)?;
                } else if item.controls() {
                    return Err(self.unknown("copying a controlled dictionary entry"));
                }
                if present.is_none() {
                    item.uncertain();
                    item.via(&self.at, "lookup can return a stored value or fallback");
                } else {
                    item.via(&self.at, "lookup returned the stored value");
                }
                item.option_if(present)
            }
            C::ViewNew(..)
            | C::ViewSpan(_)
            | C::TextView(
                crate::text::TextViewOp::OfStr
                | crate::text::TextViewOp::Subview
                | crate::text::TextViewOp::Bytes,
            ) => first().borrowed(),
            C::ListTrySlice(_) | C::ListSlice(_) => {
                let mut out = Fact::new(Shape::List(List::many(first().sliced_items()?)));
                out.uncertain();
                if matches!(op, C::ListTrySlice(_)) {
                    out.fallible()
                } else {
                    out
                }
            }
            C::TextTrySlice | C::TextTryConcat => Fact::unknown().fallible(),
            C::TryPrint(_)
            | C::TryPrintMany(_)
            | C::FormatScalar(_)
            | C::FormatValue(_)
            | C::FieldRepr(_)
            | C::ListLenRef(_)
            | C::HashLenRef(_)
            | C::Len(_)
            | C::ListCapacity(_)
            | C::ViewLen(_)
            | C::Contains(_)
            | C::QueryRef(_)
            | C::ListFind(_)
            | C::ListCount(_)
            | C::ListRFind(_)
            | C::TextByteLen
            | C::TextIndex
            | C::TextView(crate::text::TextViewOp::Len)
            | C::Bytes(
                crate::bytes::BytesOp::Item
                | crate::bytes::BytesOp::Len
                | crate::bytes::BytesOp::Capacity,
            ) => {
                for arg in args.iter().rev() {
                    if arg.place.is_none() {
                        self.destroy(&mut s, &arg.value, &arg.name(self.f), "temporary cleanup")?;
                    }
                }
                if matches!(op, C::Contains(_))
                    && let Shape::Table(table) = &args[1].value.shape
                    && let Some(present) = table.contains(first().key().as_ref())
                {
                    s.push(Fact::new(Shape::Bool(present)));
                    return Ok(vec![s]);
                }
                let length = match (op, args.first().map(|arg| &arg.value.shape)) {
                    (C::Len(_) | C::ListLenRef(_), Some(Shape::List(items))) => items.len(),
                    (C::Len(_) | C::HashLenRef(_), Some(Shape::Table(items))) => items.len(),
                    (C::Len(_) | C::QueryRef(Query::TextLen), Some(Shape::Text(_, n))) => Some(*n),
                    (
                        C::TextByteLen | C::QueryRef(Query::TextByteLen),
                        Some(Shape::Text(text, _)),
                    ) => Some(text.len()),
                    _ => None,
                };
                if let Some(n) = length.and_then(|n| i64::try_from(n).ok()) {
                    Fact::new(Shape::Int(n))
                } else if matches!(output, Ty::Enum(ref t) if t.is_result()) {
                    Fact::unknown().fallible()
                } else {
                    Fact::unknown()
                }
            }
            _ => {
                return Err(self.unknown(&format!(
                    "collection operation {}",
                    super::operations::short(op)
                )));
            }
        };
        s.push(result);
        Ok(vec![s])
    }

    fn insert(&mut self, mut s: State, op: &C, mut args: Vec<Operand>) -> Result<Paths> {
        let receiver = args.remove(0);
        let target = receiver.target()?;
        let mut changed = receiver.value.clone();
        let mut failure = s.clone();
        let fallible = !matches!(op, C::ListPushWithin(_) | C::HashInsertWithin(_));
        let indexed = matches!(op, C::ListTryInsert(_));
        let mut error = Fact::unknown();
        let mut replaced = None;
        if fallible {
            for (index, arg) in args.iter().enumerate().rev() {
                if !arg.value.controls() {
                    continue;
                }
                // Allocation failure consumes the submitted value. An
                // invalid list index can instead return it in IndexError.
                // Do not assume the key is released before the value.
                let base = failure.stack.len();
                for (i, pending) in args.iter().enumerate() {
                    if i != index {
                        failure.push(pending.value.clone());
                    }
                }
                self.destroy(
                    &mut failure,
                    &arg.value,
                    &arg.name(self.f),
                    "failed insertion",
                )?;
                failure.stack.truncate(base);
            }
        }
        match &mut changed.shape {
            Shape::List(items) if indexed => {
                let value = args.pop().unwrap().value;
                if value.controls() {
                    return Err(self.unknown("a controlled owner in IndexError"));
                }
                error = Fact::opaque(value.all());
                error.uncertain();
                items.insert(args[0].value.integer(), value)?;
            }
            Shape::List(items) if matches!(op, C::TryExtend(_)) => {
                let Shape::List(other) = args.remove(0).value.shape else {
                    return Err(self.unknown("extending by a collection of unknown shape"));
                };
                items.extend(other)?;
            }
            Shape::List(items) => items.append(args.remove(0).value)?,
            Shape::Table(table) => {
                for item in &mut args {
                    item.value.via(&self.at, "inserted into a table");
                }
                if let [key, value] = args.as_slice() {
                    if key.value.controls() {
                        return Err(self.unknown("allocator ownership in a dictionary key"));
                    }
                    if let Some((index, old)) =
                        table.insert(key.value.key(), key.value.all(), value.value.clone())?
                        && old.controls()
                    {
                        replaced = Some((index, old, key.value.clone()));
                    }
                } else if matches!(op, C::DictTryUpdate(_) | C::SetTryUpdate(_)) {
                    let Shape::Table(other) = &args[0].value.shape else {
                        return Err(self.unknown("a table update from an untracked collection"));
                    };
                    table.update(other)?;
                } else {
                    let member = &args[0].value;
                    if member.controls() {
                        return Err(self.unknown("allocator ownership in a set"));
                    }
                    table.insert(member.key(), member.all(), Fact::unknown())?;
                }
            }
            _ => return Err(self.unknown("a mutation of an untracked collection")),
        }
        s.replace(target, changed)?;
        if let Some((key, old, discarded)) = replaced {
            // Both the original stored key and the incoming duplicate
            // must be independent of any owner in the displaced value.
            s.push(discarded);
            let label = target.clone().project(Part::Key(key)).name(self.f);
            self.destroy(&mut s, &old, &label, "dictionary replacement")?;
            s.pop()?;
        }
        if fallible {
            s.push(Fact::unknown().ok());
            failure.push(error.err());
            Ok(vec![s, failure])
        } else {
            s.push(Fact::unknown());
            Ok(vec![s])
        }
    }

    pub(super) fn boxed(&mut self, mut s: State, op: &BoxOp) -> Result<Paths> {
        let arg = s.pop()?;
        match op {
            BoxOp::New(_) | BoxOp::Share(_) => {
                if self.selected(&s) {
                    return Err(self.unknown(match op {
                        BoxOp::Share(_) => "Shared construction under a selected allocator. Use `with system()` for its storage",
                        _ => "an unrouted box allocation under a selected allocator",
                    }));
                }
                if matches!(op, BoxOp::Share(_)) && arg.value.controls() {
                    return Err(self.unknown("shared ownership of a controlled allocator"));
                }
                let mut refused = s.clone();
                self.destroy(
                    &mut refused,
                    &arg.value,
                    &arg.name(self.f),
                    "failed box allocation",
                )?;
                refused.push(Fact::unknown().err());
                s.push(Fact::fields([("value".into(), arg.value)]).ok());
                return Ok(vec![s, refused]);
            }
            BoxOp::Take(_) => s.push(arg.value.field(0)),
            BoxOp::Ref(..) | BoxOp::SharedRef(_) => s
                .stack
                .push(arg.project(Part::Field(0), arg.value.field(0))),
        }
        Ok(vec![s])
    }
}
