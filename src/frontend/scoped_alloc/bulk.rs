//! A sufficient condition for discarding a whole private ownership tree.
//! Start with plain captures. Every managed owner the body can introduce
//! must come from the same region, and none may have a cleanup obligation.
//! One unknown source anywhere in the call graph keeps ordinary destruction.
use super::*;
use crate::boxed::BoxOp;
use crate::collection_opcodes::*;
use crate::foreign::{Intrinsic, Target};

#[cfg(all(test, feature = "scoped-alloc-spike"))]
#[path = "bulk_tests.rs"]
mod tests;

fn data(ty: &Ty) -> bool {
    // Exclude loans as well as external handles and destructor-bearing fields.
    unsupported(ty, Use::Promote).is_none()
}

// These operations observe, move or grow existing rows. They cannot import
// fresh storage from outside the region, even through a mutable operand.
fn local_collection(op: &CollectionOp) -> bool {
    use crate::text::TextViewOp;
    use CollectionOp::*;
    match op {
        Selected(selected) => {
            let (_, result) = selected.original.signature();
            data(&result)
        }
        TryReserve(_)
        | TryInsert(_)
        | ListTryInsert(_)
        | ListPushWithin(_)
        | HashInsertWithin(_)
        | SetTryInsert(_)
        | TryExtend(_)
        | DictTryUpdate(_)
        | SetTryUpdate(_)
        | ListReverse(_)
        | ListSwap(_)
        | Clear(_)
        | Get(_)
        | ListGet(_)
        | ListGetRef(..)
        | DictGet(_)
        | DictGetRef(..)
        // The eager form moves an already checked key and default into
        // the local table. A factory callback needs a separate proof.
        | DictGetOrInsert(_)
        | ListPop(_)
        | SetPop(_)
        | DictPop(_)
        | SetDiscard(_)
        | Len(_)
        | ListCapacity(_)
        | ListLenRef(_)
        // Borrowed iteration caches the row pointer and stride under
        // the list loan. A read cannot introduce an external owner.
        | ListRowsRef(_)
        | ListRowBytesRef(_)
        | ListRowRef(_, false)
        | ViewLen(_)
        | ViewRow(_, false)
        | ViewItem(_, false)
        | HashLenRef(_)
        | ListScalarGetRef(_)
        | ElementRef(..)
        | IterTake(_)
        | IterGet(_)
        | HashIterFirst(_)
        | HashIterNext(_)
        | HashIterGet(_)
        | DictIterValue(_)
        | HashIterKeyRef(_)
        | Contains(_)
        | Range(_)
        | TextByteLen
        // Reading the monotonic counter imports only a scalar. In particular,
        // timing the end of a scope must not change its cleanup policy.
        | Time(crate::time::TimeOp::Monotonic)
        | TextView(TextViewOp::OfStr | TextViewOp::Subview | TextViewOp::Len) => true,
        _ => false,
    }
}

// Inspect producers, never individual stores or the history of a row.
// Unselected calls returning owners and user-supplied providers are outside
// this proof even if the caller happens to discard all their results.
fn closed(op: &Op) -> bool {
    use crate::record::ClassOp;
    match op {
        Op::Box(BoxOp::Selected(original)) => matches!(&**original, BoxOp::New(t) if data(t)),
        Op::Box(BoxOp::Ref(..) | BoxOp::Take(_)) => true,
        Op::Class(ClassOp::New(c) | ClassOp::ArmDrop(c)) => {
            matches!(c.name.as_ref(), "std.alloc.Allocator" | DISPATCH)
                || data(&Ty::Class(c.clone()))
        }
        Op::Class(
            ClassOp::Field(..)
            | ClassOp::FieldRef(..)
            | ClassOp::WrapBounded(_)
            | ClassOp::WrapQuantity(_),
        ) => true,
        Op::Collection(collection) => local_collection(collection),
        Op::ForeignCall { declaration, .. } => {
            let Target::Intrinsic(i) = &declaration.target else {
                return false;
            };
            let Intrinsic::Allocator { opcode, descriptor } = &**i else {
                return false;
            };
            match *opcode {
                ALLOCATOR_LIST | ALLOCATOR_DICT_SET => descriptor.as_ref().is_some_and(data),
                // Only the private guard can save and restore the active
                // handle. It cannot supply any value to the user's code.
                // A callback that reads it still needs ordinary cleanup.
                ALLOCATOR_ENTER | ALLOCATOR_RESTORE => true,
                // Only the final expression or a direct return can promote.
                // Its independent copy never feeds a store back into the body.
                ALLOCATOR_PROMOTE | ALLOCATOR_RELEASE | ALLOCATOR_TEXT_CONCAT => true,
                _ => false,
            }
        }
        // Walkers inspect nested operations, cleanup edges and direct callees.
        Op::Thread(ThreadOp::AllocatorUse)
        | Op::Call(_)
        | Op::TailCall(_)
        | Op::Loop { .. }
        | Op::If { .. }
        | Op::Match(_)
        | Op::Try { .. }
        | Op::CheckedBlock { .. }
        | Op::CheckedFunction { .. }
        | Op::CheckedArith { .. }
        | Op::Proved(..)
        | Op::Assumed(_)
        | Op::Unreachable
        | Op::Break
        | Op::Continue
        | Op::Return => true,
        // Local ownership, field access and compiler annotations.
        Op::BorrowLocal(..)
        | Op::ReadRef(_)
        | Op::Reborrow(..)
        | Op::WriteRef(_)
        | Op::FillRef(_)
        | Op::ReplaceRef(_)
        | Op::Loan(_)
        | Op::UseLoan(_)
        | Op::EndLoan(_)
        | Op::Access(..)
        | Op::Site(_)
        | Op::CallerSite(_)
        | Op::Returning(..)
        | Op::Leaving
        | Op::Building(_)
        | Op::Passes(_)
        | Op::Forwards(_)
        | Op::Tokens(_)
        | Op::ForwardsReferences
        | Op::CallerReferent(..)
        | Op::MoveLocal(_)
        | Op::DropLocal(_)
        | Op::EmptyLocal(_)
        | Op::FieldMove(_)
        | Op::Enum(_)
        | Op::Split(..)
        | Op::SplitClass(_)
        | Op::LoadLocal(_)
        | Op::StoreLocal(_)
        | Op::Drop
        | Op::Dup
        | Op::Swap => true,
        // Literals, arithmetic and comparisons cannot add a cleanup obligation.
        Op::PushInt(_)
        | Op::PushFloat { .. }
        | Op::PushUnit
        | Op::PushStr(_)
        | Op::PushBytes(_)
        | Op::PushBool(_)
        | Op::Numeric(_)
        | Op::FloatNeg
        // This pass only sees frontend output. String + is fallible and
        // lowers to TextTryConcat (excluded) or ALLOCATOR_TEXT_CONCAT.
        // Only hand-built IR can use the backend's string form of Add.
        | Op::Add
        | Op::Sub
        | Op::Mul
        | Op::Div
        | Op::FloorDiv(_)
        | Op::Modulo(_)
        | Op::Integer(_)
        | Op::Eq
        | Op::Lt
        | Op::Gt
        | Op::Not
        | Op::Ne
        | Op::Le
        | Op::Ge
        | Op::Cast(..)
        | Op::CheckedCast(..)
        | Op::TryCast(..)
        | Op::RangeLength(..)
        | Op::RangeParts(..)
        | Op::Contains => true,
        // Future operations and opaque calls must opt in to elision.
        _ => false,
    }
}

fn dependencies(ops: &[Op]) -> Option<Vec<String>> {
    let mut calls = Vec::new();
    let mut ok = true;
    threading::walk(ops, &mut |op| {
        if ok {
            ok = closed(op);
            threading::function_references(op, &mut |f| calls.push(f.to_owned()));
        }
    });
    ok.then_some(calls)
}

pub(super) fn candidate(ops: &mut [Op]) {
    // The parent expression runs before entering the new region. Start the
    // proof at the generated constructor, after all setup operands.
    let mut setups = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| crate::foreign::allocator_opcode(op) == Some(ALLOCATOR_SCRATCH));
    // A nested block has its own boundary and decision. Never certify its
    // constructor using the surrounding block's inputs.
    let Some((index, _)) = setups.next() else {
        return;
    };
    if setups.next().is_some() {
        return;
    }
    let Some(calls) = dependencies(&ops[index + 1..]) else {
        return;
    };
    let Op::ForeignCall { declaration, .. } = &mut ops[index] else {
        unreachable!()
    };
    declaration.target = Target::Intrinsic(Arc::new(Intrinsic::Scratch {
        calls,
        bulk: Default::default(),
    }));
}

pub(super) fn certify(functions: &HashMap<&str, &crate::op::CompiledFn>) {
    let mut summaries = HashMap::default();
    for f in functions.values() {
        if f.origins.scratch_calls.is_empty() {
            continue;
        }
        threading::walk(&f.body, &mut |op| {
            let Op::ForeignCall { declaration, .. } = op else {
                return;
            };
            let Target::Intrinsic(i) = &declaration.target else {
                return;
            };
            let Intrinsic::Scratch { calls, bulk } = &**i else {
                return;
            };
            bulk.get_or_init(|| {
                let mut pending = calls.clone();
                let mut seen = HashSet::default();
                while let Some(name) = pending.pop() {
                    if !seen.insert(name.clone()) {
                        continue;
                    }
                    let Some(children) = summaries.entry(name.clone()).or_insert_with(|| {
                        functions
                            .get(name.as_str())
                            .and_then(|f| dependencies(&f.body))
                    }) else {
                        return false;
                    };
                    pending.extend(children.iter().cloned());
                }
                true
            });
        });
    }
}
