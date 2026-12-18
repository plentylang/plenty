//! Reserved slots are private to the generated SQLite decoder. A field
//! keeps its backing across calls to fill the slot. Only publication adds
//! a row to the visible list, and abort discards just that slot.
use super::*;
use crate::collection::ReservedRow as Row;

impl Frame<'_, '_> {
    pub(super) fn reserved_row(
        &self,
        state: &mut State,
        ty: &Ty,
        action: Row,
        args: &[Operand],
    ) -> Result<Fact> {
        let out = &args[0];
        let mut destination = out.value.clone();
        let Shape::List(items) = &mut destination.shape else {
            return Err(self.unknown("a reserved row without its destination list"));
        };
        match action {
            Row::Reserve => return Ok(Fact::unknown().fallible()),
            Row::Begin => {
                let Some(Ty::Class(row)) = ty.element() else {
                    return Err(self.unknown("a reserved slot without its field layout"));
                };
                if items.pending.is_some() {
                    return Err(self.unknown("overlapping reservations in a row decoder"));
                }
                let row = row.get();
                let fields = row
                    .fields
                    .iter()
                    .map(|(name, _)| (name.clone(), Fact::default()));
                items.pending = Some(Box::new(Fact::fields(fields)));
            }
            Row::Text | Row::Bytes => {
                if items.pending.is_none() {
                    return Err(self.unknown("a row payload without a reservation"));
                }
                // A column is built in the list's provider. A row already
                // in the list might come from an entirely different one.
                let mut payload = Fact::fresh(destination.own, &self.at);
                if action == Row::Text {
                    payload.uncertain();
                }
                return Ok(payload.fallible());
            }
            Row::Put(i) => {
                let Some(Fact {
                    shape: Shape::Fields(fields),
                    ..
                }) = items.pending.as_deref_mut()
                else {
                    return Err(self.unknown("writing a field without a pending row"));
                };
                let value = &args[1].value;
                if value.controls() || value.local_reference() {
                    return Err(self.unknown("an allocator owner or loan in a reserved row"));
                }
                // The generated decoder tracks duplicate fields with a
                // mask. A loop join can include earlier column orders too.
                fields
                    .get_mut(i)
                    .ok_or("missing reserved row field")?
                    .1
                    .join(value)?;
            }
            Row::Abort | Row::Publish => {
                let row = items
                    .pending
                    .take()
                    .ok_or("no pending SQLite row to finish")?;
                if action == Row::Publish {
                    items.append(*row)?;
                }
            }
        }
        state.replace(out.target()?, destination)?;
        Ok(Fact::unknown())
    }
}
