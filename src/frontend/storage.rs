//! Standard-library `@storage` classes: a class whose field 0 holds its
//! elements, such as `std.bytes.Bytes` (`ByteStorage`) and
//! `std.alloc.FixedList[T]` (`list[T]`). Indexing, slicing, iteration, views
//! and printing of such a value reach its storage, while the class's methods
//! keep their own contracts (a fixed capacity, for example).
//!
//! One marker replaces a set of name checks: before it, each such operation
//! tested for `std.bytes.Bytes` by name. A list-backed class is projected to
//! its field at the expression level (`xs[i]` lowers as `xs._items[i]`), so the
//! list lowering, loans and checks apply unchanged. `Bytes` keeps its own
//! lowering, because its storage is not a list. The annotation is std-only:
//! user code has no index or iteration hooks
//! (book/src/design/language/03-types/classes.md).
use super::*;
use crate::nominal::Nominal;
use crate::record::ClassType;

/// The `@storage` class of a value type.
pub(super) fn storage_class(ty: &Ty) -> Option<Nominal<ClassType>> {
    match ty {
        Ty::Class(class) if class.get().storage => Some(class.clone()),
        _ => None,
    }
}

/// The `@storage` class of `ty` when its storage is a list.
pub(super) fn list_storage(ty: &Ty) -> Option<Nominal<ClassType>> {
    storage_class(ty).filter(|class| matches!(class.get().fields.first(), Some((_, Ty::List(_)))))
}

/// Whether `ty` holds a list-backed `@storage` value, which a structural
/// copy cannot reproduce; used only to explain a rejected copy.
pub(super) fn holds_list_storage(ty: &Ty, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    if list_storage(ty).is_some() {
        return true;
    }
    let inner = |t: &Ty| holds_list_storage(t, depth + 1);
    match ty {
        Ty::List(t) | Ty::Set(t) | Ty::Box(t) | Ty::Array(t, _) => inner(t),
        Ty::Dict(k, v) => inner(k) || inner(v),
        Ty::Class(class) => class
            .try_get()
            .is_some_and(|c| c.fields.iter().any(|(_, t)| inner(t))),
        Ty::Enum(sum) => sum
            .try_get()
            .is_some_and(|s| s.variants.iter().any(|v| v.fields.iter().any(inner))),
        _ => false,
    }
}

/// `base.<storage field>`, readable outside the declaring module.
pub(super) fn field(base: &Expr, class: &ClassType) -> Expr {
    Expr {
        at: base.at.clone(),
        kind: Expression::Member(
            Box::new(base.clone()),
            class.fields[0].0.clone(),
            MemberSite::Storage,
        ),
    }
}

impl Lower<'_> {
    /// The element list of `base` when it is a list-backed `@storage` value,
    /// owned, boxed or referenced.
    pub(super) fn storage_list(&self, base: &Expr) -> Option<Expr> {
        let ty = self
            .place_type(base)
            .or_else(|| self.expression_type_hint(base))
            .map(classes::unbox)?;
        let class = list_storage(&ty.referent_or_self())?;
        Some(field(base, &class.get()))
    }

    /// An operand of `==` or `in` projected to its element list, keeping an
    /// explicit borrow: `&xs` becomes `&xs._items`.
    pub(super) fn storage_operand(&self, e: &Expr) -> Option<Expr> {
        if let Expression::Unary(op, inner) = &ungroup(e).kind
            && (op == "&" || op == "&mut")
        {
            let items = self.storage_list(inner)?;
            return Some(Expr {
                at: e.at.clone(),
                kind: Expression::Unary(op.clone(), Box::new(items)),
            });
        }
        self.storage_list(e)
    }

    /// `e` with a list-backed `@storage` base of an index or slice replaced
    /// by its element list.
    pub(super) fn storage_element(&self, e: &Expr) -> Option<Expr> {
        let kind = match &ungroup(e).kind {
            Expression::Index(base, index) => {
                Expression::Index(Box::new(self.storage_list(base)?), index.clone())
            }
            Expression::Slice(base, bounds) => {
                Expression::Slice(Box::new(self.storage_list(base)?), bounds.clone())
            }
            _ => return None,
        };
        Some(Expr {
            at: e.at.clone(),
            kind,
        })
    }

    /// `copy(value)` of a list-backed `@storage` value. Its class's `_copy`
    /// method keeps the reserved capacity, which a structural copy would not;
    /// for that reason such classes are not structurally copyable, so they
    /// cannot be copied inside another value. `borrowed` means `value`
    /// already evaluates to a reference, as in `copy(&xs)` or `copy(r)`.
    pub(super) fn copy_storage(
        &mut self,
        value: &Expr,
        borrowed: bool,
        class: &Nominal<ClassType>,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if let Some((_, Ty::List(element))) = class.get().fields.first() {
            Self::check_explicit_copy(element, at)?;
        }
        self.sync_data()?;
        let receiver = if borrowed {
            value.clone()
        } else {
            Expr {
                at: value.at.clone(),
                kind: Expression::Unary("&".into(), Box::new(value.clone())),
            }
        };
        self.call_named(
            &crate::record::method(&class.name, "_copy"),
            &[receiver],
            at,
            ops,
        )
    }
}
