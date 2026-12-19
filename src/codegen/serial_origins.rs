//! Narrow closed-world proof for the backing of affine provider blocks.
//! Only recognize direct calls with a freshly constructed system temporary;
//! do not infer provenance from a handle type, loan annotations, or capacity.
use super::*;
use crate::foreign::{Intrinsic, Target};
use crate::hash::HashSet;

pub(super) fn system_blocks(ops: &[Op]) -> bool {
    let mut factories = HashSet::default();
    let mut seen_system = false;
    for op in ops {
        let (name, body, trusted, register_wrapper) = match op {
            Op::DefineFn(name, f) => (
                name.as_str(),
                f.body.as_ref(),
                f.origins.standard_library,
                f.origins
                    .display
                    .as_deref()
                    .is_some_and(|s| s.starts_with("std.alloc.allocator[")),
            ),
            _ => ("", std::slice::from_ref(op), false, false),
        };
        seen_system |= trusted && name == "std.alloc.system";
        let mut valid = true;
        crate::threading::walk(body, &mut |op| {
            use crate::collection_opcodes::*;
            let factory = match crate::foreign::allocator_opcode(op) {
                // These lists cannot back a provider's list[ByteBlock] spare
                // stack, even via a quantity retag (a scalar-only conversion).
                Some(ALLOCATOR_LIST)
                    if matches!(crate::foreign::allocator_descriptor(op),
                        Some(Ty::List(t)) if bounded_list_element(t)) =>
                {
                    return;
                }
                Some(ALLOCATOR_BLOCK) => name == "__plenty_class_std.alloc.Allocator.block",
                // Reading an extent or alignment cannot create a block or
                // change which provider will be called on its release.
                Some(ALLOCATOR_BLOCK_LEN | ALLOCATOR_BLOCK_ALIGNMENT) => return,
                Some(
                    ALLOCATOR_SYSTEM
                    | ALLOCATOR_RELEASE
                    | ALLOCATOR_BLOCK_RELEASE
                    | ALLOCATOR_SQLITE_TEXT,
                ) => return,
                // Changing the active handle cannot supply spare blocks.
                // Calls that construct storage are checked separately.
                #[cfg(feature = "scoped-alloc-spike")]
                Some(ALLOCATOR_READ | ALLOCATOR_ENTER | ALLOCATOR_RESTORE) => return,
                // Neither a native database handle nor a copied error
                // message can be the provider's spare block or spare list.
                #[cfg(feature = "scoped-alloc-spike")]
                Some(code) if allocator_sqlite_handle(code) || code == ALLOCATOR_SQLITE_MESSAGE => {
                    return;
                }
                // Even a list of system blocks can itself have selected backing.
                Some(_) => {
                    valid = false;
                    return;
                }
                None => {
                    let Op::ForeignCall { declaration, .. } = op else {
                        return;
                    };
                    let Target::Intrinsic(i) = &declaration.target else {
                        return;
                    };
                    let Intrinsic::AllocatorRegister(p) = &**i else {
                        return;
                    };
                    register_wrapper
                        && matches!(&p.state, Ty::Class(c) if c.try_get().is_some_and(|def|
                        def.destructor.is_none() && def.fields.iter().all(|(_, t)| spare_field(t))))
                }
            };
            // The two trusted std factories pass their first allocator's handle
            // to the intrinsic. Never extend that contract to a substituted body.
            valid &= factory && trusted;
            factories.insert(name);
        });
        if !valid {
            return false;
        }
    }
    if !seen_system || factories.is_empty() {
        return false;
    }

    // Account for every reference, including erased function addresses, worker
    // entries and nested calls. Only proven direct calls discharge references.
    let mut required = 0usize;
    crate::threading::walk(ops, &mut |op| {
        crate::threading::function_references(op, &mut |name| {
            required += usize::from(factories.contains(name));
        })
    });
    let mut proven = 0;
    for op in ops {
        let Op::DefineFn(_, f) = op else { continue };
        for (idx, op) in f.body.iter().enumerate() {
            if matches!(op, Op::Call(n) | Op::TailCall(n) if factories.contains(n.as_str()))
                && fresh_system_receiver(&f.body[..idx])
            {
                proven += 1;
            }
        }
    }
    required != 0 && required == proven
}

/// Bounded owners in simple reads/replacements. The stack walk includes
/// releases of selected list backing as well as the contained values.
pub(super) fn bounded_owner_tree(ty: &Ty) -> bool {
    let mut todo = vec![ty.clone()];
    let mut sums = HashSet::default();
    while let Some(t) = todo.pop() {
        match t {
            Ty::Str | Ty::ByteStorage | Ty::SqliteHandle | Ty::I64 | Ty::Bool => {}
            Ty::List(child) => todo.push((*child).clone()),
            Ty::Enum(e) if sums.insert(e.name.clone()) => {
                let Some(def) = e.try_get() else { return false };
                todo.extend(def.variants.iter().flat_map(|v| v.fields.iter().cloned()));
            }
            Ty::Enum(_) => {}
            _ => return false,
        }
    }
    true
}

/// Both row and scalar lists can grow or release selected backing. Use
/// the same rule for factory admission and for both callback edges. A
/// quantity retag preserves the scalar layout and the original provider.
pub(super) fn bounded_list_element(ty: &Ty) -> bool {
    if leaf_calls::scalar(ty) {
        return true;
    }
    let Ty::Class(c) = ty else { return false };
    let Some(d) = c.try_get() else { return false };
    d.quantity.is_none()
        && d.destructor.is_none()
        && !d.fields.is_empty()
        && d.fields
            .iter()
            .all(|(_, t)| crate::sqlite::RowField::classify(t).is_some())
}

fn spare_field(ty: &Ty) -> bool {
    match ty {
        Ty::Class(c) => c.name.as_ref() == "std.alloc.ByteBlock",
        Ty::List(t) => matches!(&**t, Ty::Class(c) if c.name.as_ref() == "std.alloc.ByteBlock"),
        Ty::I64 | Ty::Bool => true,
        _ => false,
    }
}

fn fresh_system_receiver(ops: &[Op]) -> bool {
    // Neither loading the layout parameter nor moving the provider state can
    // mutate the freshly stored allocator. Any intervening work fails closed.
    let mut prev = ops.iter().rev().filter(|op| {
        !matches!(
            op,
            Op::Site(_) | Op::CallerSite(_) | Op::Loan(_) | Op::UseLoan(_) | Op::ForwardsReferences
        )
    });
    match prev.next() {
        Some(Op::MoveLocal(_)) => {}
        Some(Op::Reborrow(_)) if matches!(prev.next(), Some(Op::LoadLocal(_))) => {}
        _ => return false,
    }
    matches!((prev.next(), prev.next(), prev.next()),
        (Some(Op::BorrowLocal(a, false)), Some(Op::StoreLocal(b)), Some(Op::Call(n)))
            if a == b && n == "std.alloc.system")
}
