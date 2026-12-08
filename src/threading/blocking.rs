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
    use crate::bytes::BytesOp;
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
            // A worker-local budget can deliberately refuse an allocation.
            // Admit native paths that can handle that refusal. Ordinary worker
            // thread safety alone does not establish this property.
            Op::Collection(
                CollectionOp::QueryRef(
                    crate::collection::Query::BytesLen
                    | crate::collection::Query::BytesRows
                    | crate::collection::Query::BytesRowsMut,
                )
                | CollectionOp::Trap
                // Both text views borrow the original slot. Bytes reuses the
                // packed pointer and length without a runtime call.
                | CollectionOp::TextView(crate::text::TextViewOp::OfStr | crate::text::TextViewOp::Bytes)
                | CollectionOp::ReadText
                | CollectionOp::Time(_)
                | CollectionOp::ViewNew(..)
                | CollectionOp::ViewSpan(_)
                | CollectionOp::ViewLen(_)
                | CollectionOp::ViewRow(..)
                | CollectionOp::ViewGetRef(..)
                | CollectionOp::ViewItem(..)
                | CollectionOp::Bytes(
                    BytesOp::New
                    | BytesOp::Len
                    | BytesOp::Capacity
                    | BytesOp::Get
                    | BytesOp::Set
                    | BytesOp::Reserve
                    | BytesOp::Resize
                    | BytesOp::Append
                    | BytesOp::Push
                    | BytesOp::Overwrite
                    | BytesOp::Fill
                    | BytesOp::FromText
                    | BytesOp::ToText
                    | BytesOp::Item
                    | BytesOp::SetItem
                    | BytesOp::ValueItem
                    | BytesOp::SliceLiteral,
                ),
            ) => return,
            Op::Collection(op) => {
                format!("native operation `{op:?}` has no blocking-job allocation contract")
            }
            _ => return,
        };
        failure = Some(why);
    });
    failure.map_or(Ok(()), Err)
}
