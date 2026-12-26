//! Narrow native primitives over contiguous byte storage. Range validation,
//! error policy, and the public API live in `std.bytes`; the runtime repeats
//! each bound check and stops the process if a caller skipped one.
use crate::{op::Ty, sum};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BytesOp {
    New,
    Len,
    Capacity,
    Get,
    Set,
    Reserve,
    Resize,
    Push,
    Append,
    Overwrite,
    FromList,
    ToList,
    FromText,
    ToText,
    WriteFloat,
    WriteFloatSpec,
    // Bulk scans: read-only, infallible, one runtime call per range.
    Find,
    FindIn,
    FindBytes,
    Count,
    Matches,
    MatchesText,
    Run,
    // 237-239: bulk fill, then indexed access with list index rules.
    Fill,
    Item,
    SetItem,
    // `Item` on a temporary buffer value rather than a named place.
    ValueItem,
    // A memmove inside one buffer: `copy_within(start, stop, to)`.
    CopyWithin,
    // `source[start:stop:step]`: the bounds and the slice flags.
    Slice,
    // `Slice` of a `bytes` literal. The runtime tells a literal from a
    // buffer by its header.
    SliceLiteral,
    RFindBytes,
    /// std-only, for `FixedBytes`: append within a byte limit no larger than
    /// the reserved capacity -> whether there was room. Never reallocates.
    PushWithin,
    /// Compiler-only scan against an immortal, precomputed 256-byte predicate.
    FindTable,
    EmptyLike,
    /// std-only: copy a view into a `bytes` value that is never freed, so
    /// actors can share it. Not for values made per request or connection.
    ToStatic,
}

impl BytesOp {
    pub(crate) fn may_call_provider(self) -> bool {
        matches!(
            self,
            Self::Reserve | Self::Resize | Self::Push | Self::Append | Self::EmptyLike
        )
    }

    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "__bytes_empty_like" => Self::EmptyLike,
            "__bytes_to_static" => Self::ToStatic,
            "__bytes_new" => Self::New,
            "__bytes_len" => Self::Len,
            "__bytes_capacity" => Self::Capacity,
            "__bytes_get" => Self::Get,
            "__bytes_set" => Self::Set,
            "__bytes_reserve" => Self::Reserve,
            "__bytes_resize" => Self::Resize,
            "__bytes_push" => Self::Push,
            "__bytes_push_within" => Self::PushWithin,
            "__bytes_append" => Self::Append,
            "__bytes_overwrite" => Self::Overwrite,
            "__bytes_from_list" => Self::FromList,
            "__bytes_to_list" => Self::ToList,
            "__bytes_from_text" => Self::FromText,
            "__bytes_to_text" => Self::ToText,
            "__bytes_write_float" => Self::WriteFloat,
            "__bytes_write_float_spec" => Self::WriteFloatSpec,
            "__bytes_find" => Self::Find,
            "__bytes_find_in" => Self::FindIn,
            "__bytes_find_bytes" => Self::FindBytes,
            "__bytes_rfind_bytes" => Self::RFindBytes,
            "__bytes_count" => Self::Count,
            "__bytes_matches" => Self::Matches,
            "__bytes_matches_text" => Self::MatchesText,
            "__bytes_run" => Self::Run,
            "__bytes_fill" => Self::Fill,
            "__bytes_item" => Self::Item,
            "__bytes_set_item" => Self::SetItem,
            "__bytes_copy_within" => Self::CopyWithin,
            _ => return None,
        })
    }

    pub fn signature(self) -> (Vec<Ty>, Ty) {
        if self == Self::SliceLiteral {
            let (mut inputs, output) = Self::Slice.signature();
            inputs[0] = Ty::ByteStr;
            return (inputs, output);
        }
        let storage = || Ty::ByteStorage;
        // Read-only byte operands are `&[u8]` views: one address and length
        // for a buffer, a literal or part of either (B90).
        let view = byte_view;
        let storage_ref = |mutable| Ty::Ref(Ty::arc(Ty::ByteStorage), mutable);
        let list = || Ty::List(Ty::arc(Ty::U8));
        let (inputs, output) = match self {
            Self::Len | Self::Capacity => return (vec![storage()], Ty::I64),
            Self::Get => return (vec![storage(), Ty::I64], Ty::U8),
            Self::Set => return (vec![storage(), Ty::I64, Ty::U8], Ty::Unit),
            // Index syntax reads the owner through a borrowed field reference.
            Self::Item => return (vec![storage_ref(false), Ty::I64], Ty::U8),
            Self::ValueItem => return (vec![storage(), Ty::I64], Ty::U8),
            Self::SetItem => return (vec![storage_ref(true), Ty::I64, Ty::U8], Ty::Unit),
            Self::Fill => return (vec![storage(), Ty::I64, Ty::I64, Ty::U8], Ty::Unit),
            Self::CopyWithin => return (vec![storage(), Ty::I64, Ty::I64, Ty::I64], Ty::Unit),
            Self::Slice => (
                vec![storage(), Ty::I64, Ty::I64, Ty::I64, Ty::I64],
                storage(),
            ),
            Self::WriteFloat => return (vec![storage(), Ty::F64], Ty::I64),
            Self::WriteFloatSpec => {
                return (vec![storage(), Ty::F64, Ty::I64, Ty::I64, Ty::I64], Ty::I64);
            }
            Self::Overwrite => return (vec![storage(), Ty::I64, view()], Ty::Unit),
            // Scans read a view. Find returns an index into the view, or -1
            // for none; Count returns the number of matching bytes.
            Self::Find | Self::Count => return (vec![view(), Ty::U8], Ty::I64),
            Self::FindTable => return (vec![view(), Ty::ByteStr], Ty::I64),
            // The last operand selects members (1) or non-members (0).
            Self::FindIn => return (vec![view(), view(), Ty::U8], Ty::I64),
            Self::FindBytes | Self::RFindBytes => return (vec![view(), view()], Ty::I64),
            Self::Matches => return (vec![view(), Ty::I64, view()], Ty::Bool),
            Self::MatchesText => {
                return (
                    vec![view(), Ty::I64, crate::frontend::text_view()],
                    Ty::Bool,
                );
            }
            // The run's length. The operand selects ASCII (0) or valid UTF-8 (1).
            Self::Run => return (vec![view(), Ty::U8], Ty::I64),
            Self::EmptyLike => (vec![storage()], storage()),
            Self::ToStatic => (vec![view()], Ty::ByteStr),
            Self::New => (vec![Ty::I64], storage()),
            // Buffer growth uses the exclusive borrow already held by the caller.
            Self::Reserve => (vec![storage_ref(true), Ty::I64], Ty::Unit),
            Self::Resize => (vec![storage_ref(true), Ty::I64, Ty::U8], Ty::Unit),
            Self::Push => (vec![storage_ref(true), Ty::U8], Ty::Unit),
            Self::PushWithin => {
                return (vec![storage_ref(true), Ty::U8, Ty::I64], Ty::Bool);
            }
            Self::Append => (vec![storage_ref(true), view()], Ty::Unit),
            Self::FromList => (vec![view()], storage()),
            Self::ToList => (vec![storage()], list()),
            Self::FromText => (vec![Ty::Str], storage()),
            Self::ToText => (vec![view()], sum::option(Ty::Str)),
            Self::SliceLiteral => unreachable!("a literal slice defers to `Slice`"),
        };
        (inputs, sum::result(output, sum::alloc_error()))
    }

    /// The first operand is written, so it needs an exclusive loan.
    pub fn mutable(self) -> bool {
        matches!(
            self,
            Self::Set
                | Self::SetItem
                | Self::Fill
                | Self::CopyWithin
                | Self::Reserve
                | Self::Resize
                | Self::Push
                | Self::PushWithin
                | Self::Append
                | Self::Overwrite
                | Self::WriteFloat
                | Self::WriteFloatSpec
        )
    }

    /// Indexed access traps at the source position on a missing index.
    pub fn traps(self) -> bool {
        matches!(self, Self::Item | Self::SetItem | Self::ValueItem)
    }

    pub fn opcode(self) -> i64 {
        // The scans, fill, and indexed access sit in their own range (230-239);
        // 184 onward belongs to others.
        match self {
            Self::EmptyLike => crate::collection_opcodes::BYTES_EMPTY_LIKE,
            Self::FindTable => crate::collection_opcodes::BYTES_FIND_TABLE,
            Self::ToStatic => crate::collection_opcodes::BYTES_TO_STATIC,
            Self::WriteFloat => 280,
            Self::WriteFloatSpec => 281,
            Self::CopyWithin => 282,
            Self::RFindBytes => crate::collection_opcodes::BYTES_RFIND,
            Self::PushWithin => crate::collection_opcodes::BYTES_PUSH_WITHIN,
            Self::Slice | Self::SliceLiteral => crate::collection_opcodes::BYTES_SLICE,
            Self::Fill => 237,
            Self::Item | Self::ValueItem => 238,
            Self::SetItem => 239,
            _ => match (self as i64).checked_sub(Self::Find as i64) {
                Some(scan) if scan >= 0 => 230 + scan,
                _ => 170 + self as i64,
            },
        }
    }
}

/// The type of a read-only byte operand: a shared `&[u8]` view, passed to the
/// runtime as its address and length.
pub fn byte_view() -> Ty {
    Ty::View(Ty::arc(Ty::U8), false)
}
