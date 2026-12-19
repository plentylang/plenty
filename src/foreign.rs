//! Explicit C argument adaptation, shared by checking and native lowering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Argument {
    Direct,
    /// Borrow UTF-8 bytes as (const uint8_t *, size_t) for this call only.
    Utf8,
    /// Validate NULs and allocate a temporary terminated byte buffer.
    CString,
    /// Pack a call-scoped null-terminated vector of terminated UTF-8 strings.
    CStrings,
    /// Plenty-only mutable i32 output: snapshot errno immediately after C returns.
    Errno,
    /// Lend a numeric list or view as (data, length, byte stride) for the
    /// duration of the call. An exclusive loan permits writes to the scalar
    /// elements within the selected range.
    Strided,
    /// Loan an existing boxed class to a synchronous checked export adapter.
    ScopedBox,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Trusted compiler operations: raw memory and resident C addresses.
    Intrinsic(std::sync::Arc<Intrinsic>),
    Symbol(String),
    /// A trusted opaque function address passed as a Plenty-only parameter.
    Parameter(usize),
}

/// The binding author's promise about values of an opaque type, written as
/// an annotation on its `opaque` declaration. Opaque values copy, so a copy
/// that leaves the thread is a share: only `Shareable` values may cross by
/// copy, borrow or `Shared`. A `Movable` value crosses only as a field of a
/// moved class value that `copy(x)` rejects, whose author promises the field
/// holds the only copy. See
/// book/src/design/facilities/04-interop/trusted-declarations.md#opaque-types-on-worker-threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Threads {
    /// No promise: worker code may not hold the value.
    None,
    /// `@thread_movable`: the pointee may be used and released on any one
    /// thread at a time, like Rust's `Send`.
    Movable,
    /// `@thread_shareable`: the pointee may also be used by several threads
    /// at once, like Rust's `Send + Sync`.
    Shareable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub target: Target,
    pub arguments: Vec<Argument>,
    /// The binding author's `@thread_safe` promise that the C function may
    /// run on any thread, concurrently with any call. Worker certification
    /// trusts it; without it a reachable call rejects the worker. See
    /// book/src/design/facilities/04-interop/trusted-declarations.md#worker-threads.
    pub thread_safe: bool,
    /// Whether calling this entry can synchronously block the stage thread.
    pub may_block: bool,
    /// A trusted indirect call permitted only in the foreign host protocol
    /// context, not on arbitrary Plenty workers.
    pub host_callback: bool,
}

impl Declaration {
    pub fn symbol(&self) -> Option<&str> {
        match &self.target {
            Target::Symbol(name) => Some(name),
            Target::Parameter(_) | Target::Intrinsic(_) => None,
        }
    }

    pub fn fallible(&self) -> bool {
        self.arguments
            .iter()
            .any(|mode| matches!(mode, Argument::CString | Argument::CStrings))
    }

    /// The declared Plenty return wraps the C return when conversion can fail.
    /// Called only after the frontend has validated the adapter contract.
    pub fn output<'a>(&self, sig: &'a crate::op::FnSig) -> Option<&'a crate::op::Ty> {
        use crate::op::Ty;
        if !self.fallible() {
            return sig.outputs.first();
        }
        let Ty::Enum(t) = &sig.outputs[0] else {
            unreachable!("checked C-string result")
        };
        let payload = &t.local().variants[0].fields[0];
        (payload != &Ty::Unit).then_some(payload)
    }
}

/// These declarations are available only in trusted interface modules.
#[derive(Clone, Debug, PartialEq)]
pub enum Intrinsic {
    /// An isolated scope whose direct operations permit bulk cleanup. The
    /// call-graph pass completes the proof once all specializations exist.
    #[cfg(feature = "scoped-alloc-spike")]
    Scratch {
        calls: Vec<String>,
        bulk: std::sync::OnceLock<bool>,
    },
    /// Compiler-generated only: move a complete Plenty slot, including inline
    /// payload relocation. Not admitted by trusted C declaration syntax.
    SlotPut,
    SlotTake,
    /// Transactional registration borrows P until the std wrapper commits it.
    AllocatorRegister(std::sync::Arc<crate::threading::AllocatorProvider>),
    /// Std allocator commit: consume the transferred source without release.
    AllocatorCommit,
    /// Move the private words out of ByteBlock without running its destructor.
    AllocatorBlockTake,
    /// Std-only retained allocator operation; never admitted by C declarations.
    Allocator {
        opcode: i64,
        descriptor: Option<crate::op::Ty>,
    },
    Load,
    Store,
    Offset,
    Address(String),
    Object(ExportObject),
    Static {
        name: String,
        bytes: Vec<u8>,
        writable: bool,
    },
}

/// Possible selected backing of a successful text factory result.
/// A split selects both the outer list and any non-inline text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectedTextResult {
    Text,
    ListOfText,
}

pub(crate) fn selected_text_result(opcode: i64) -> Option<SelectedTextResult> {
    use crate::collection_opcodes::*;
    match opcode {
        #[cfg(feature = "scoped-alloc-spike")]
        ALLOCATOR_DECODE_UTF8
        | ALLOCATOR_PATH_DISPLAY
        | ALLOCATOR_STRING_PAIR
        | ALLOCATOR_BYTE_VIEW_TEXT
        | ALLOCATOR_SQLITE_MESSAGE => Some(SelectedTextResult::Text),
        #[cfg(feature = "scoped-alloc-spike")]
        code if (SCOPED_TEXT_BASE..=SCOPED_TEXT_BASE + 640).contains(&code) => {
            Some(match code - SCOPED_TEXT_BASE {
                36 | 107 | 129 => SelectedTextResult::ListOfText,
                _ => SelectedTextResult::Text,
            })
        }
        code if allocator_text_slice(code) => Some(SelectedTextResult::Text),
        ALLOCATOR_TEXT_CONCAT
        | ALLOCATOR_TEXT_JOIN
        | ALLOCATOR_TEXT_FINISH
        | ALLOCATOR_TEXT_REPEAT
        | ALLOCATOR_TEXT_REPLACE
        | ALLOCATOR_TEXT_STRIP
        | ALLOCATOR_TEXT_CASE
        | ALLOCATOR_TEXT_QUOTE
        | ALLOCATOR_FIELD_REPR
        | ALLOCATOR_SQLITE_TEXT => Some(SelectedTextResult::Text),
        ALLOCATOR_TEXT_SPLIT | ALLOCATOR_TEXT_SPLIT_WHITESPACE | ALLOCATOR_TEXT_SPLITLINES => {
            Some(SelectedTextResult::ListOfText)
        }
        _ => None,
    }
}

/// A deep promotion can allocate text inside an arbitrary aggregate.
/// Keep its other possible owners visible to the descriptor walk.
pub(crate) fn may_select_text(opcode: i64) -> bool {
    #[cfg(feature = "scoped-alloc-spike")]
    if opcode == crate::collection_opcodes::ALLOCATOR_PROMOTE {
        return true;
    }
    selected_text_result(opcode).is_some()
}

/// Result metadata for a generated operation or its explicit library equivalent.
pub(crate) fn allocator_descriptor(op: &crate::op::Op) -> Option<&crate::op::Ty> {
    use crate::op::Op;
    #[cfg(feature = "scoped-alloc-spike")]
    if let Op::Collection(crate::collection::CollectionOp::Selected(selected)) = op {
        return selected.descriptor.as_ref();
    }
    if let Op::ForeignCall { declaration, .. } = op
        && let Target::Intrinsic(i) = &declaration.target
        && let Intrinsic::Allocator { descriptor, .. } = &**i
    {
        return descriptor.as_ref();
    }
    None
}

/// The emitted std allocator primitive, independent of how it was called.
pub(crate) fn allocator_opcode(op: &crate::op::Op) -> Option<i64> {
    use crate::collection::CollectionOp;
    #[cfg(feature = "scoped-alloc-spike")]
    if let crate::op::Op::ForeignCall { declaration, .. } = op
        && let Target::Intrinsic(intrinsic) = &declaration.target
        && matches!(**intrinsic, Intrinsic::Scratch { .. })
    {
        return Some(crate::collection_opcodes::ALLOCATOR_SCRATCH);
    }
    #[cfg(feature = "scoped-alloc-spike")]
    if matches!(op, crate::op::Op::Box(crate::boxed::BoxOp::Selected(_))) {
        return Some(crate::collection_opcodes::ALLOCATOR_BOX);
    }
    if let crate::op::Op::Collection(op) = op {
        let op = match op {
            CollectionOp::Formatted(f) => &f.operation,
            other => other,
        };
        if matches!(op, CollectionOp::FieldRepr(_)) {
            return Some(crate::collection_opcodes::ALLOCATOR_FIELD_REPR);
        }
        #[cfg(feature = "scoped-alloc-spike")]
        if matches!(op, CollectionOp::Selected(_)) {
            return Some(op.opcode());
        }
    }
    if let crate::op::Op::ForeignCall { declaration, .. } = op
        && let Target::Intrinsic(intrinsic) = &declaration.target
        && let Intrinsic::Allocator { opcode, .. } = **intrinsic
    {
        Some(opcode)
    } else {
        None
    }
}

/// Explicit native object layout, admitted only by trusted interface modules.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportObject {
    pub symbol: String,
    pub align: u64,
    pub bytes: Vec<u8>,
    pub relocations: Vec<ObjectRelocation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ObjectRelocation {
    pub offset: u32,
    pub symbol: String,
    pub function: bool,
}

/// Collect before reachability pruning: native hosts discover objects directly,
/// without calling their Plenty accessors.
pub(crate) fn exported_objects(ops: &[crate::op::Op]) -> Vec<ExportObject> {
    let mut objects = std::collections::BTreeMap::new();
    crate::threading::walk(ops, &mut |op| {
        if let crate::op::Op::ForeignCall { declaration, .. } = op
            && let Target::Intrinsic(intrinsic) = &declaration.target
            && let Intrinsic::Object(object) = intrinsic.as_ref()
        {
            objects
                .entry(object.symbol.clone())
                .or_insert_with(|| object.clone());
        }
    });
    objects.into_values().collect()
}
