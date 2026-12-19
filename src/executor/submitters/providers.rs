//! Native calls and generated cleanup can enter Plenty provider code without a Call op.
use crate::collection::{BufferGrowth, CollectionOp as C};
use crate::collection_opcodes::*;
use crate::hash::HashSet;
use crate::op::{CompiledFn, Op, Ty};
use crate::threading::{self, AllocatorProvider, ThreadOp};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Callbacks {
    providers: Vec<Arc<AllocatorProvider>>,
    producers: HashSet<i64>,
    row_text: bool,
    row_bytes: bool,
    lists: Arc<crate::selected_lists::SelectedLists>,
    targets: threading::CallableTargets,
}

impl Callbacks {
    pub fn new(input: &crate::worker_check::WorkerCheckInput<'_>) -> Self {
        let mut addresses = Vec::new();
        let mut result = Self {
            lists: input.selected_lists(),
            ..Default::default()
        };
        for op in input.live_roots() {
            threading::walk(std::slice::from_ref(op), &mut |op| {
                if let Op::Thread(ThreadOp::AllocatorProvider(p)) = op {
                    result.providers.push(p.clone());
                }
                if let Op::FunctionAddress(name, sig) = op {
                    addresses.push((name.as_str(), sig));
                }
                if let Op::Collection(c) = op
                    && let Some(payload) = result
                        .lists
                        .destination(c)
                        .and_then(|d| d.selected_payload())
                {
                    match payload {
                        crate::list_destination::Payload::Text => result.row_text = true,
                        crate::list_destination::Payload::Bytes => result.row_bytes = true,
                    }
                }
                if let Some(code) = crate::foreign::allocator_opcode(op) {
                    result.producers.insert(code);
                    #[cfg(feature = "scoped-alloc-spike")]
                    if code == ALLOCATOR_PROMOTE {
                        // Promotion can produce selected text as well as every
                        // nested owner produced by an ordinary structural copy.
                        result.producers.insert(ALLOCATOR_COPY);
                    }
                }
            });
        }
        result.targets = threading::CallableTargets::new(addresses);
        result
    }

    /// Stored allocator identity is erased. A descendant holding a selected
    /// owner can reach coordination state through its provider.
    #[expect(
        clippy::mutable_key_type,
        reason = "nominal identities exclude definition cells"
    )]
    pub fn extend_child_inputs(&self, inputs: &mut Vec<Ty>) {
        if self.providers.is_empty() {
            return;
        }
        let mut pending = inputs.clone();
        let mut seen = HashSet::default();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty.clone()) {
                continue;
            }
            if self.selected(&ty)
                || matches!(&ty, Ty::Class(c) if c.name.as_ref()=="std.alloc.Allocator")
            {
                inputs.extend(self.providers.iter().map(|p| p.state.clone()));
                break;
            }
            threading::contained(&ty, &mut pending);
        }
    }

    fn selected(&self, ty: &Ty) -> bool {
        let has = |op| self.producers.contains(&op);
        match ty {
            Ty::Clist(_) => self.producers.iter().copied().any(allocator_clist),
            Ty::Str => {
                self.row_text
                    || self
                        .producers
                        .iter()
                        .any(|&code| crate::foreign::may_select_text(code))
            }
            Ty::ByteStorage => has(ALLOCATOR_BYTES_SLICE) || self.row_bytes,
            #[cfg(feature = "scoped-alloc-spike")]
            Ty::SqliteHandle => self.producers.iter().copied().any(allocator_sqlite_handle),
            Ty::Box(_) => has(ALLOCATOR_BOX) || has(ALLOCATOR_COPY) || has(ALLOCATOR_LIST_SLICE),
            #[cfg(feature = "scoped-alloc-spike")]
            Ty::Shared(_) => has(ALLOCATOR_BOX),
            Ty::List(_) => self.lists.contains(ty),
            Ty::Dict(..) | Ty::Set(_) => self.producers.iter().any(|&c| {
                matches!(
                    c,
                    ALLOCATOR_LIST | ALLOCATOR_DICT_SET..=ALLOCATOR_LIST_SLICE
                )
            }),
            Ty::Class(c) => c.name.as_ref() == "std.alloc.ByteBlock",
            _ => false,
        }
    }

    /// Visit types that can actually be destroyed, not the referent of a loan.
    /// A final handle destroys its registered state, possibly another owner.
    #[expect(
        clippy::mutable_key_type,
        reason = "nominal identities exclude definition cells"
    )]
    pub fn edges(&self, function: &CompiledFn, pending: &mut Vec<String>) {
        if self.providers.is_empty() {
            return;
        }
        let mut types = Vec::new();
        let _ = threading::inspect(function, &mut types, &mut Vec::new());
        let mut alloc = false;
        let mut release = false;
        let mut final_handle = false;
        threading::walk(&function.body, &mut |op| {
            if let Op::CallIndirect(sig) | Op::TailCallIndirect(sig) = op
                && let Some(names) = self.targets.names(sig)
            {
                pending.extend(names.iter().cloned());
            }
            if let Some(code) = crate::foreign::allocator_opcode(op) {
                #[cfg(feature = "scoped-alloc-spike")]
                if matches!(op, Op::Collection(C::Selected(_))) {
                    alloc = true;
                    release = true;
                }
                match code {
                    ALLOCATOR_RELEASE => final_handle = true,
                    ALLOCATOR_BLOCK_RELEASE => release = true,
                    op if allocator_copy(op)
                        || matches!(
                            op,
                            ALLOCATOR_LIST
                                | ALLOCATOR_BLOCK
                                | ALLOCATOR_SQLITE_TEXT
                                | ALLOCATOR_REGISTER
                                ..=ALLOCATOR_FIELD_REPR
                        ) =>
                    {
                        alloc = true;
                        release = true;
                    }
                    _ => {}
                }
            }
            if let Op::ReadRef(t) | Op::ReplaceRef(t) | Op::WriteRef(t) = op {
                types.push(t.clone());
            }
            if let Op::Collection(op) = op {
                let growth = if let Some(dest) = self.lists.destination(op) {
                    // Keep the conservative worker edge for every selected slot operation.
                    dest.may_be_selected
                } else {
                    match op {
                        C::ListSortBy(sort) => sort.selected_workspace,
                        C::TryReserve(t)
                        | C::TryInsert(t)
                        | C::SetTryInsert(t)
                        | C::SetTryUpdate(t)
                        | C::DictTryUpdate(t)
                        | C::DictGetOrInsert(t)
                        | C::DictLazyFinish(t) => self.selected(t),
                        _ => match op.buffer_growth() {
                            Some(BufferGrowth::Bytes) => self.selected(&Ty::ByteStorage),
                            Some(BufferGrowth::Columns) => {
                                self.producers.iter().copied().any(allocator_clist)
                            }
                            None => false,
                        },
                    }
                };
                alloc |= growth;
                release |= growth;
            }
        });
        let mut seen = HashSet::default();
        let mut state_queued = false;
        loop {
            if !state_queued && (release || final_handle) {
                types.extend(self.providers.iter().map(|p| p.state.clone()));
                state_queued = true;
            }
            let Some(ty) = types.pop() else { break };
            if !seen.insert(ty.clone()) || !ty.managed() {
                continue;
            }
            if let Ty::Class(c) = &ty {
                pending.extend(c.get().destructor.iter().cloned());
                final_handle |= c.name.as_ref() == "std.alloc.Allocator";
            }
            if self.selected(&ty) && !release {
                release = true;
            }
            if !matches!(ty, Ty::Channel(_, true)) {
                threading::contained(&ty, &mut types);
            }
        }
        for p in &self.providers {
            if alloc {
                pending.push(p.allocate.clone());
            }
            if release {
                pending.push(p.release.clone());
            }
        }
    }
}
