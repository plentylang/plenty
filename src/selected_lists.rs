//! Possible selected list backing, shared by ownership, worker and codegen checks.
use crate::collection_opcodes::*;
use crate::foreign::{SelectedTextResult, selected_text_result};
use crate::hash::HashSet;
use crate::op::{Op, Ty};

#[derive(Default)]
pub(crate) struct SelectedLists {
    any: bool,
    types: HashSet<Ty>,
}

impl SelectedLists {
    /// Checking supplies live roots; emission has already pruned its input.
    pub fn analyze<'a>(roots: impl IntoIterator<Item = &'a Op>, closed_world: bool) -> Self {
        let mut lists = Self::new(closed_world);
        if closed_world {
            let mut retags = Vec::new();
            for root in roots {
                crate::threading::walk(std::slice::from_ref(root), &mut |op| {
                    if let Op::Collection(crate::collection::CollectionOp::ListRetag(types)) = op {
                        retags.push(&**types);
                    }
                    if let Some(code) = crate::foreign::allocator_opcode(op) {
                        lists.factory(code, op);
                    }
                });
            }
            lists.retags(&retags);
        }
        lists
    }

    fn new(closed_world: bool) -> Self {
        // A module caller may pass in a selected list even if there is no
        // list factory (or row reader) in this compilation.
        Self {
            any: !closed_world,
            ..Self::default()
        }
    }

    pub fn contains(&self, list: &Ty) -> bool {
        debug_assert!(matches!(list, Ty::List(_)));
        self.any || self.types.contains(list)
    }

    fn factory(&mut self, opcode: i64, op: &Op) {
        if self.any {
            return;
        }
        if let Some(result) = selected_text_result(opcode) {
            if result == SelectedTextResult::ListOfText {
                self.types.insert(Ty::List(Ty::Str.into()));
            }
            return;
        }
        let descriptor = crate::foreign::allocator_descriptor(op);
        match (opcode, descriptor) {
            #[cfg(feature = "scoped-alloc-spike")]
            (
                ALLOCATOR_PROMOTE
                | ALLOCATOR_ENCODE_UTF8
                | ALLOCATOR_PATH_JOIN
                | ALLOCATOR_PATH_LEXICAL
                | ALLOCATOR_PATH_COMPONENTS,
                Some(ty),
            ) => self.copied(ty),
            (code, _) if allocator_bytes_slice(code) => {}
            #[cfg(feature = "scoped-alloc-spike")]
            (code, _) if allocator_sqlite_handle(code) => {}
            #[cfg(feature = "scoped-alloc-spike")]
            (ALLOCATOR_READ | ALLOCATOR_ENTER | ALLOCATOR_RESTORE, _) => {}
            #[cfg(feature = "scoped-alloc-spike")]
            (ALLOCATOR_LIST_RANGE, Some(list @ Ty::List(_))) => {
                self.types.insert(list.clone());
            }
            // Construction and dictionary transfers allocate only the outer list.
            (code, Some(list @ Ty::List(_)))
                if code == ALLOCATOR_LIST || allocator_snapshot(code) =>
            {
                self.types.insert(list.clone());
            }
            (
                ALLOCATOR_COPY
                | ALLOCATOR_SET_UNION..=ALLOCATOR_SET_SYMMETRIC_DIFFERENCE
                | ALLOCATOR_KEY_VIEW_TO_SET
                | ALLOCATOR_LIST_SLICE,
                Some(ty),
            ) => self.copied(ty),
            // Column slices contain primitive fields, not lists.
            (code, Some(Ty::Clist(_))) if allocator_clist(code) => {}
            (
                ALLOCATOR_SYSTEM
                | ALLOCATOR_SHARE
                | ALLOCATOR_RELEASE
                | ALLOCATOR_BLOCK..=ALLOCATOR_DICT_SET,
                _,
            ) => {}
            // Unknown factories or missing expected descriptors cannot rule out any list.
            _ => self.any = true,
        }
    }

    /// Recursive selected copies can allocate lists inside records, sums,
    /// boxes and other collections. A shared owner is retained, not copied.
    #[expect(
        clippy::mutable_key_type,
        reason = "nominal type identity excludes definition cells"
    )]
    fn copied(&mut self, root: &Ty) {
        let mut pending = vec![root.clone()];
        let mut seen = HashSet::default();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty.clone()) {
                continue;
            }
            match &ty {
                Ty::List(_) => {
                    self.types.insert(ty.clone());
                }
                Ty::Shared(_) => continue,
                Ty::BoxedCallable(..) | Ty::BoxedProtocol(_) => {
                    self.any = true;
                    return;
                }
                _ => {}
            }
            crate::threading::contained(&ty, &mut pending);
        }
    }

    /// A quantity retag transfers the same list; propagate actual emitted
    /// conversions regardless of the order of the functions containing them.
    fn retags(&mut self, conversions: &[&(Ty, Ty)]) {
        if self.any {
            return;
        }
        loop {
            let before = self.types.len();
            for (from, to) in conversions.iter().copied() {
                if self.types.contains(from) {
                    self.types.insert(to.clone());
                }
            }
            if self.types.len() == before {
                break;
            }
        }
    }
}
