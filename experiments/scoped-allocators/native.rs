//! Select the result of a checked native operation. The ordinary checker
//! remains responsible for overloads, borrowing, moves and diagnostics.
use super::*;
use crate::boxed::BoxOp;
use crate::collection::Selected;
use crate::collection_opcodes as code;
use crate::filesystem::FsOp;
use crate::text::TextViewOp;

// Only lexical operations on already materialized byte lists. No file
// handle or OS buffers participate in the experiment.
pub(super) fn path_result(op: FsOp) -> Option<i64> {
    Some(match op {
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            target_pointer_width = "64"
        ))]
        FsOp::Join => code::ALLOCATOR_PATH_JOIN,
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            target_pointer_width = "64"
        ))]
        FsOp::Components => code::ALLOCATOR_PATH_COMPONENTS,
        #[cfg(all(
            any(windows, target_os = "linux", target_os = "macos"),
            target_pointer_width = "64"
        ))]
        FsOp::Lexical => code::ALLOCATOR_PATH_LEXICAL,
        FsOp::Display => code::ALLOCATOR_PATH_DISPLAY,
        _ => return None,
    })
}

impl Selected {
    pub(crate) fn for_result(op: &CollectionOp, output: &Ty) -> Option<(i64, Option<Ty>)> {
        use CollectionOp::*;
        let Ty::Enum(sum) = output else { return None };
        if !sum.is_result() {
            return None;
        }
        let definition = sum.get();
        let result = definition.variants[0].fields.first()?;
        let transfer = |opcode| Some((opcode, Some(result.clone())));
        let text = |base: &CollectionOp| {
            matches!(result, Ty::Str | Ty::List(_))
                .then(|| (code::SCOPED_TEXT_BASE + base.opcode(), None))
        };
        match op {
            TryNew(Ty::List(_)) => transfer(code::ALLOCATOR_LIST),
            TryNew(Ty::Dict(..) | Ty::Set(_)) => transfer(code::ALLOCATOR_DICT_SET),
            ListSlice(_) => transfer(code::ALLOCATOR_LIST_SLICE),
            TextSlice => Some((code::ALLOCATOR_STRING_SLICE, None)),
            TextView(TextViewOp::Apply(inner)) if matches!(**inner, TextSlice) => {
                Some((code::ALLOCATOR_TEXT_SLICE, None))
            }
            Bytes(crate::bytes::BytesOp::Slice | crate::bytes::BytesOp::SliceLiteral) => {
                Some((code::ALLOCATOR_BUFFER_SLICE, None))
            }
            Clist(crate::clist::ClistOp::Slice(_)) => transfer(code::ALLOCATOR_CLIST_SLICE),
            ListTrySlice(_) => transfer(code::ALLOCATOR_LIST_RANGE),
            TextTryConcat => Some((code::ALLOCATOR_STRING_PAIR, None)),
            Bytes(crate::bytes::BytesOp::ToText) => Some((code::ALLOCATOR_BYTE_VIEW_TEXT, None)),
            Sqlite(crate::sqlite::SqliteOp::Message) => {
                Some((code::ALLOCATOR_SQLITE_MESSAGE, None))
            }
            Sqlite(crate::sqlite::SqliteOp::Open) => Some((code::ALLOCATOR_SQLITE_OPEN, None)),
            Sqlite(crate::sqlite::SqliteOp::Begin) => Some((code::ALLOCATOR_SQLITE_BEGIN, None)),
            Sqlite(crate::sqlite::SqliteOp::Prepare) => {
                Some((code::ALLOCATOR_SQLITE_PREPARE, None))
            }
            EncodeUtf8 => transfer(code::ALLOCATOR_ENCODE_UTF8),
            DecodeUtf8 => transfer(code::ALLOCATOR_DECODE_UTF8),
            Filesystem(op) => transfer(path_result(*op)?),
            Clist(crate::clist::ClistOp::WithCapacity(_)) => transfer(code::ALLOCATOR_CLIST_NEW),
            TryCopy(_) => transfer(code::ALLOCATOR_COPY),
            TryKeys(_) => transfer(code::ALLOCATOR_INTO_KEYS),
            TryValues(_) => transfer(code::ALLOCATOR_INTO_VALUES),
            KeyViewToSet(_) => transfer(code::ALLOCATOR_KEY_VIEW_TO_SET),
            SetTryUnion(_)
            | SetTryIntersection(_)
            | SetTryDifference(_)
            | SetTrySymmetricDifference(_)
            | KeySetAlgebra(_) => transfer(match op.opcode() {
                code::SET_UNION | code::KEY_VIEW_UNION => code::ALLOCATOR_SET_UNION,
                code::SET_INTERSECTION | code::KEY_VIEW_INTERSECTION => {
                    code::ALLOCATOR_SET_INTERSECTION
                }
                code::SET_DIFFERENCE | code::KEY_VIEW_DIFFERENCE => code::ALLOCATOR_SET_DIFFERENCE,
                code::SET_SYMMETRIC_DIFFERENCE | code::KEY_VIEW_SYMMETRIC_DIFFERENCE => {
                    code::ALLOCATOR_SET_SYMMETRIC_DIFFERENCE
                }
                _ => unreachable!("checked set algebra"),
            }),
            TextView(TextViewOp::Apply(original)) => text(original),
            // Lists and views have the same dense str rows. Let them share
            // the two-pass join without linking generator and scalar iteration.
            TextTryJoin(Ty::List(element) | Ty::View(element, _)) if **element == Ty::Str => {
                Some((code::ALLOCATOR_TEXT_JOIN, Some(Ty::Str)))
            }
            TextTryJoin(_)
            | TextView(TextViewOp::Copy)
            | Regex(crate::regex::RegexOp::TextSlice) => text(op),
            _ => None,
        }
    }
}

impl Lower<'_> {
    fn selected_handle(&mut self, policy: &Expr, at: &Token, ops: &mut Vec<Op>) -> Result<()> {
        Self::allocator_reference(self.value(policy, ops)?, at, ops)?;
        ops.push(Op::Thread(crate::threading::ThreadOp::AllocatorUse));
        Ok(())
    }

    pub(in crate::frontend) fn scoped_owner(
        &mut self,
        original: BoxOp,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<BoxOp> {
        let Some(policy) = self.scoped_policy(at) else {
            return Ok(original);
        };
        let (BoxOp::New(content) | BoxOp::Share(content)) = &original else {
            unreachable!()
        };
        if !content.heap_storable() || crate::boxed::erasure_barrier(content) {
            return Err(at.error(format!("allocator boxes cannot store `{content}`: borrowed or hidden task/channel ownership is unsupported")));
        }
        self.selected_handle(&policy, at, ops)?;
        Ok(BoxOp::Selected(Arc::new(original)))
    }

    pub(in crate::frontend) fn scoped_operation(
        &mut self,
        original: CollectionOp,
        output: &Ty,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<CollectionOp> {
        // The infallible empty clist is a null word. It has no owner in
        // which to retain a policy until the first append.
        if matches!(original, CollectionOp::Clist(crate::clist::ClistOp::New(_)))
            && self.scoped_policy(at).is_some()
        {
            return Err(at.error(format!("an empty clist cannot retain the selected allocator; use `{output}.with_capacity(0)?` to choose storage for later growth")));
        }
        let Some((opcode, descriptor)) = Selected::for_result(&original, output) else {
            return Ok(original);
        };
        let Some(policy) = self.scoped_policy(at) else {
            return Ok(original);
        };
        if let Some(ty) = &descriptor {
            if opcode == code::ALLOCATOR_COPY {
                if ty.carries_loan() {
                    return Err(
                        at.error(format!("Allocator.copy result cannot carry a loan: `{ty}`"))
                    );
                }
            } else if crate::boxed::erasure_barrier(ty)
                || matches!(ty, Ty::List(t) if !t.heap_storable())
            {
                return Err(at.error(format!("allocator cannot construct `{ty}`: borrowed or hidden task/channel ownership is unsupported")));
            }
        }
        self.selected_handle(&policy, at, ops)?;
        Ok(CollectionOp::Selected(Arc::new(Selected {
            original,
            opcode,
            descriptor,
        })))
    }
}
