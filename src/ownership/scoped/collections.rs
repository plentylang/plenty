//! Collection owners, payloads, and fallible publication are independent.
use super::*;
use crate::boxed::BoxOp;
use crate::bytes::BytesOp;
use crate::collection::{CollectionOp as C, Query};
use crate::text::TextViewOp;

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

impl Fact {
    pub(super) fn collection(ty: &Ty, own: Deps) -> Self {
        let shape = match ty {
            Ty::List(_) => Shape::List(List::default()),
            Ty::Set(_) | Ty::Dict(..) => Shape::Table(Table::default()),
            _ => Shape::Opaque,
        };
        Self { own, shape }
    }

    pub(super) fn copied(&self, ty: &Ty, out: Deps, at: &Position) -> Result<Self> {
        if self.controls() {
            return Err("cannot copy a controlled owner".into());
        }
        let mut result = Self::fresh(out, at);
        let copied = |t: &Ty| copy_backing(t, self.payload_backing(), &result.own);
        result.shape = match ty {
            Ty::List(element) => Shape::List(List::many(copied(element))),
            Ty::Set(element) => Shape::Table(Table::many(copied(element))),
            Ty::Dict(key, value) => {
                let mut items = copied(key);
                include(&mut items, copied(value));
                Shape::Table(Table::many(items))
            }
            Ty::Box(element) => {
                Shape::Fields(vec![("value".into(), Self::opaque(copied(element)))])
            }
            _ => {
                result.own = copy_backing(ty, self.all(), &result.own);
                Shape::Opaque
            }
        };
        result.uncertain();
        let facts = ty.facts();
        if facts.owned_text || facts.shared {
            result.via(at, "copy may retain shared backing");
        }
        Ok(result.fallible())
    }

    fn payload_backing(&self) -> Deps {
        // Views and opaque projections may conflate the borrowed buffer
        // with nested backing. Only remove known outer owners.
        match self.shape {
            Shape::List(_) | Shape::Table(_) | Shape::Fields(_) => self.contents(),
            _ => self.all(),
        }
    }

    pub(super) fn sliced_items(&self, list: &Ty, destination: &Deps) -> Result<Deps> {
        if self.controls() {
            return Err("cannot slice a collection containing a controlled owner".into());
        }
        let Ty::List(element) = list else {
            return Err("expected a list slice".into());
        };
        Ok(copy_backing(element, self.payload_backing(), destination))
    }

    // Taking an owner from a summarized prefix gives us its type again.
    // We cannot tell which dependencies belong to the outer buffer, so
    // keep them there even after clear. Managed elements can also carry
    // them out of the collection on a subsequent removal.
    fn extracted(&mut self, ty: &Ty) {
        if !matches!(self.shape, Shape::Opaque) {
            return;
        }
        self.shape = match ty {
            Ty::List(element) => {
                let items = if element.managed() {
                    self.own.clone()
                } else {
                    Deps::new()
                };
                Shape::List(List::many(items))
            }
            Ty::Dict(..) | Ty::Set(_) => Shape::Table(Table::many(self.own.clone())),
            _ => return,
        };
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
        // A text view changes how the operation reads its operands. Its
        // owning slice or concatenation has the same storage contract.
        let operation = match op {
            C::TextView(TextViewOp::Apply(inner)) => inner.as_ref(),
            _ => op,
        };
        let independent = matches!(
            operation,
            C::TextSlice
                | C::TextTrySlice
                | C::TextTryConcat
                | C::TextView(TextViewOp::Copy)
                | C::Bytes(BytesOp::Slice | BytesOp::SliceLiteral)
        );
        if self.selected(&s)
            && (independent
                || matches!(
                    op,
                    C::TryNew(_)
                        | C::TryCopy(_)
                        | C::ListTrySlice(_)
                        | C::ListSlice(_)
                        | C::FormatValue(_)
                        | C::FormatScalar(_)
                ))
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
            C::TryCopy(ty) => first().copied(ty, Deps::new(), &self.at)?,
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
            C::ListPop(Ty::List(element)) => {
                let place = args[0].target()?;
                let mut target = first().clone();
                let Shape::List(items) = &mut target.shape else {
                    return Err(self.unknown("removal from an untracked list"));
                };
                let mut removed = items.pop(index())?;
                if let Shape::Variants(arms) = &mut removed.shape
                    && let Some((_, value)) = arms.get_mut(&1)
                {
                    value.extracted(element);
                }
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
                if let C::DictPop(Ty::Dict(_, value)) = op {
                    item.extracted(value);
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
            C::ViewNew(..) | C::ViewSpan(_)
                if matches!(first().shape, Shape::List(_)) && !first().controls() =>
            {
                // A view borrows the outer buffer too, but copying its
                // rows can retain only the nested backing. The bounds
                // can select any subset, so forget absolute positions.
                let mut view = Fact {
                    own: first().own.clone(),
                    shape: Shape::List(List::many(first().contents())),
                };
                view.uncertain();
                view
            }
            C::ViewNew(..)
            | C::ViewSpan(_)
            | C::TextView(TextViewOp::OfStr | TextViewOp::Subview | TextViewOp::Bytes) => {
                first().borrowed()
            }
            C::ListTrySlice(_) | C::ListSlice(_) => {
                let items = if let C::ListSlice(ty) = op {
                    first().sliced_items(ty, &Deps::new())?
                } else {
                    // The consuming method moves rows. Only bracket
                    // slicing copies them into the new destination.
                    if first().controls() {
                        return Err(self.unknown("transferring a slice of controlled owners"));
                    }
                    first().payload_backing()
                };
                let mut out = Fact::new(Shape::List(List::many(items)));
                out.uncertain();
                out.fallible()
            }
            _ if independent => Fact::unknown().fallible(),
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
            | C::TextView(TextViewOp::Len)
            | C::Bytes(BytesOp::Item | BytesOp::Len | BytesOp::Capacity) => {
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
            BoxOp::Take(ty) => {
                let mut value = arg.value.field(0);
                value.extracted(ty);
                s.push(value);
            }
            BoxOp::Ref(..) | BoxOp::SharedRef(_) => s
                .stack
                .push(arg.project(Part::Field(0), arg.value.field(0))),
        }
        Ok(vec![s])
    }
}
