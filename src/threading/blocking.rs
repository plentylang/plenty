//! Certification of code running under a blocking pool's native job budget.
use super::{ThreadOp, walk};
use crate::op::{CompiledFn, Op, Ty};

pub(crate) fn blocking_error(
    ty: &Ty,
) -> Result<&crate::nominal::Nominal<crate::sum::EnumType>, String> {
    if let Ty::Enum(e) = ty
        && !e.get().variants.is_empty()
        && e.get().variants.iter().all(|v| v.fields.is_empty())
    {
        Ok(e)
    } else {
        Err(format!(
            "blocking worker error `{ty}` must be a fieldless enum; map the failure to an owned error variant before returning"
        ))
    }
}

/// Blocking libraries may run here, but the job cannot start another worker,
/// select a separate allocator or enter an actor stage.
pub(super) fn check_operations(function: &CompiledFn) -> Result<(), String> {
    use crate::collection::CollectionOp;

    let mut failure = None;
    walk(&function.body, &mut |op| {
        if failure.is_some() {
            return;
        }
        let why = match op {
            Op::Thread(
                ThreadOp::BlockingToken | ThreadOp::BlockingDecode(_) | ThreadOp::BlockingFormat(_),
            ) => return,
            Op::Thread(_) | Op::Collection(CollectionOp::ActorHeap) => {
                "actor and thread operations are unavailable in a blocking job".into()
            }
            Op::Executor(_) | Op::Channel(_) | Op::Mutex(_) => {
                "executor, channel and mutex operations are unavailable in a blocking job".into()
            }
            Op::ForeignCall { declaration, .. } => {
                let name = declaration.symbol().unwrap_or("indirect foreign call");
                if function.origins.standard_library
                    && matches!(
                        name,
                        "plenty_blocking_input_len"
                            | "plenty_blocking_input_copy"
                            | "plenty_blocking_deadline"
                            | "plenty_blocking_publish_error"
                            | "plenty_blocking_publish_storage"
                    )
                {
                    return;
                }
                format!("foreign call `{name}` has no blocking-job allocation contract")
            }
            Op::Collection(op) if budget_safe_collection(op) => return,
            Op::Collection(op) => {
                format!("native operation `{op:?}` has no blocking-job allocation contract")
            }
            _ => return,
        };
        failure = Some(why);
    });
    failure.map_or(Ok(()), Err)
}

/// These native paths either avoid allocation or propagate a job-local refusal.
fn budget_safe_collection(op: &crate::collection::CollectionOp) -> bool {
    use crate::bytes::BytesOp;
    use crate::collection::CollectionOp as C;
    use crate::net::NetOp;
    use crate::text::TextViewOp;

    match op {
        C::TextView(op) => match op {
            TextViewOp::Apply(inner) => matches!(
                inner.as_ref(),
                C::TextOrd | C::TextTryConcat | C::TextTrySplit
            ),
            // Scalars are inline. Copy allocates its result fallibly.
            _ => matches!(
                op,
                TextViewOp::OfStr
                    | TextViewOp::Bytes
                    | TextViewOp::AsciiEqualFolded
                    | TextViewOp::Compare(..)
                    | TextViewOp::Copy
                    | TextViewOp::Index
                    | TextViewOp::Scalar
            ),
        },
        // Join reads a string list twice and allocates its result fallibly.
        // Pop transfers the existing string word out of its row.
        C::TextTryJoin(Ty::List(element)) | C::ListPop(Ty::List(element)) => **element == Ty::Str,
        // Reading the length or a byte of a static literal cannot allocate.
        C::Len(Ty::ByteStr) | C::Get(Ty::ByteStr) => true,
        C::QueryRef(query) => {
            use crate::collection::Query;
            matches!(
                query,
                Query::BytesLen | Query::TextByteLen | Query::BytesRows | Query::BytesRowsMut
            )
        }
        // Numeric socket I/O uses borrowed buffers and stack poll state.
        // Open copies the address and adopts the fd fallibly. Resolve
        // starts a helper thread outside the job budget.
        C::Net(op) => matches!(
            op,
            NetOp::Open
                | NetOp::FinishConnect
                | NetOp::ReadyWait
                | NetOp::ErrorClass
                | NetOp::ReadNow
                | NetOp::WriteNow
        ),
        C::Bytes(op) => matches!(
            op,
            BytesOp::New
                | BytesOp::EmptyLike
                | BytesOp::Len
                | BytesOp::Capacity
                | BytesOp::Get
                | BytesOp::Set
                | BytesOp::Reserve
                | BytesOp::Resize
                | BytesOp::Append
                | BytesOp::Push
                | BytesOp::PushWithin
                | BytesOp::Overwrite
                | BytesOp::Fill
                | BytesOp::FromText
                | BytesOp::ToText
                | BytesOp::Item
                | BytesOp::SetItem
                | BytesOp::ValueItem
                | BytesOp::SliceLiteral
                | BytesOp::Find
                | BytesOp::FindIn
                | BytesOp::FindTable
                // Both prefix checks compare borrowed slices without allocation.
                | BytesOp::Matches
                | BytesOp::MatchesText
        ),
        _ => matches!(
            op,
            C::Trap
                | C::TextByteLen
                | C::TextFind
                | C::TextRFind
                | C::TextStartsWith
                | C::TextTryConcat
                | C::TextTryLower
                | C::TextTrySlice
                | C::FormatScalar(Ty::I64)
                | C::TryNew(Ty::List(_))
                | C::TryInsert(Ty::List(_))
                | C::ListLenRef(_)
                | C::HashLenRef(_)
                | C::ListRowsRef(_)
                | C::ListScalarGetView(_)
                | C::ElementRef(Ty::List(_), _)
                | C::ElementRefView(Ty::List(_), _)
                | C::ReadText
                | C::Time(_)
                | C::ViewNew(..)
                | C::ViewSpan(_)
                | C::ViewLen(_)
                | C::ViewRow(..)
                | C::ViewGetRef(..)
                | C::ViewItem(..)
        ),
    }
}
