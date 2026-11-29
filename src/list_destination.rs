//! Provider facts about operations using a list as their destination. These
//! describe the operation, not a worker lock verdict or a native frame cost.
use crate::collection::{CollectionOp, ReservedRow};
use crate::op::Ty;
use crate::selected_lists::SelectedLists;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Payload {
    Text,
    Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action<'a> {
    Grow,
    Read(Payload),
    // Destroy initialized fields, even when the outer list uses system storage.
    Abort(&'a Ty),
    Slot,
}

pub(crate) struct Destination<'a> {
    pub action: Action<'a>,
    pub reserved_row: bool,
    pub may_be_selected: bool,
}

impl SelectedLists {
    pub fn destination<'a>(&self, op: &'a CollectionOp) -> Option<Destination<'a>> {
        use CollectionOp as C;
        use ReservedRow as R;
        let (list, action, reserved_row) = match op {
            C::ReservedRow(list, r) => (
                list,
                match r {
                    R::Reserve => Action::Grow,
                    R::Text => Action::Read(Payload::Text),
                    R::Bytes => Action::Read(Payload::Bytes),
                    R::Abort => {
                        let Ty::List(element) = list else {
                            unreachable!("reserved row destination is a list")
                        };
                        Action::Abort(element)
                    }
                    R::Begin | R::Put(_) | R::Publish => Action::Slot,
                },
                true,
            ),
            C::TryReserve(list)
            | C::TryInsert(list)
            | C::TryExtend(list)
            | C::ListTryInsert(list)
                if matches!(list, Ty::List(_)) =>
            {
                (list, Action::Grow, false)
            }
            _ => return None,
        };
        Some(Destination {
            action,
            reserved_row,
            may_be_selected: self.contains(list),
        })
    }
}

impl Destination<'_> {
    /// Growing the outer list never selects the backing of a moved element.
    pub fn selected_payload(&self) -> Option<Payload> {
        match self.action {
            Action::Read(p) if self.may_be_selected => Some(p),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collection::CollectionOp as C;

    #[test]
    fn backing_selects_new_payloads_not_moved_fields_or_rollback() {
        let list = Ty::List(Ty::Str.into());
        let row = |action| C::ReservedRow(list.clone(), action);
        for closed in [true, false] {
            let lists = SelectedLists::analyze([], closed);
            for (op, action, expected) in [
                (C::TryInsert(list.clone()), Action::Grow, None),
                (row(ReservedRow::Reserve), Action::Grow, None),
                (row(ReservedRow::Put(0)), Action::Slot, None),
                (row(ReservedRow::Abort), Action::Abort(&Ty::Str), None),
                (
                    row(ReservedRow::Text),
                    Action::Read(Payload::Text),
                    Some(Payload::Text),
                ),
                (
                    row(ReservedRow::Bytes),
                    Action::Read(Payload::Bytes),
                    Some(Payload::Bytes),
                ),
            ] {
                let dest = lists.destination(&op).unwrap();
                assert_eq!(dest.action, action);
                assert_eq!(dest.may_be_selected, !closed);
                assert_eq!(
                    dest.selected_payload(),
                    if closed { None } else { expected }
                );
            }
        }
    }
}
