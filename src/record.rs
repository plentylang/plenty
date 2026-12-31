//! Nominal fixed-layout classes and their native operations.
use crate::op::Ty;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub(crate) const DECIMAL_CLASS: &str = "std.decimal.Decimal";
/// Its `__cmp__` orders its only field, so hashing that field agrees with `==`.
pub(crate) const DURATION_CLASS: &str = "std.time.Duration";

#[derive(Clone, Debug)]
pub struct ClassType {
    pub name: String,
    pub fields: Vec<(String, Ty)>,
    pub destructor: Option<String>,
    pub fallible_init: bool,
    /// Declared `@copy`: instances copy on ordinary use instead of moving.
    /// The declaration check guarantees every field copies and there is no
    /// `__del__`; see book/src/design/language/03-types/classes.md.
    pub copy: bool,
    /// Declared `@newtype`: operators the single field supports are forwarded
    /// to it when no hook is declared. Independent of `copy` and of the
    /// one-field layout in `newtype_field`; see
    /// book/src/design/language/04-expressions/operators.md#newtype-forwarding.
    pub forwards_operators: bool,
    /// Standard-library `@storage`: field 0 is the element storage that
    /// indexing, iteration, views and printing reach (`Bytes`, `FixedList`).
    pub storage: bool,
    /// Declared `@redacted`: automatic formatting (`print`, `str.repr`,
    /// f-string fields) writes `Name(@redacted)` instead of the fields, at any
    /// depth. See book/src/design/language/03-types/classes.md#redacted-types.
    pub redacted: bool,
    /// A declared `@no_equality` disables automatic equality and hashing.
    pub no_equality: bool,
    /// The symbol of a declared `__cmp__`, which defines this type's equality
    /// and order everywhere. See
    /// book/src/design/language/04-expressions/ordering.md.
    pub compare: Option<String>,
    /// Builtin Quantity's compile-time dimension. Its presence selects the
    /// storage type's native ABI; the dimension itself is used only for formatting.
    pub quantity: Option<Arc<crate::dimension::Dimension>>,
    /// Builtin Bounded's inclusive bounds. Only literal admission,
    /// `try_from` and `from` construct one, so its field always lies within
    /// them and codegen may assume so.
    pub bounds: Option<(i128, i128)>,
    /// Inline field storage size; excluded from nominal equality.
    pub bytes: std::sync::OnceLock<usize>,
    /// Whether an instance needs cleanup; excluded from nominal equality.
    pub managed: std::sync::OnceLock<bool>,
}
impl ClassType {
    /// A class with `__del__` keeps a state word before its fields: whether
    /// initialization completed, and how many observers borrow it.
    pub fn state_bytes(&self) -> usize {
        if self.destructor.is_some() { 16 } else { 0 }
    }
    pub fn layout_start(&self) -> crate::record_layout::ClassLayout {
        crate::record_layout::ClassLayout::new(self.destructor.is_some())
    }

    /// Visit fields once in declaration order, including alignment gaps.
    pub fn field_layout(&self) -> impl Iterator<Item = (usize, &Ty)> {
        let mut layout = self.layout_start();
        self.fields.iter().map(move |(_, ty)| {
            let at = layout.place(crate::codegen::scalar_bytes(ty), ty.field_bytes());
            (at, ty)
        })
    }

    pub fn field_offset(&self, index: usize) -> usize {
        self.field_layout().nth(index).expect("class field").0
    }

    /// Direct borrowed fields identify a scoped, single-origin view class.
    pub fn borrows(&self) -> bool {
        self.fields
            .iter()
            .any(|(_, ty)| matches!(ty, Ty::Ref(..) | Ty::View(..)))
    }
    pub fn borrows_mutably(&self) -> bool {
        self.fields
            .iter()
            .any(|(_, ty)| matches!(ty, Ty::Ref(_, true) | Ty::View(_, true)))
    }
    /// The field a one-field class without `__del__` is represented as: the
    /// instance is that field's slot, bytes and runtime layout, so construction,
    /// field access and moving the field out emit no code. A destructor needs
    /// the state word, so such a class keeps a record. See
    /// book/src/proposals/flat-class-layout.md.
    pub fn newtype_field(&self) -> Option<&Ty> {
        // A complete borrowed descriptor needs its own inline payload when a
        // standard sum adds a tag; never steal a borrowed view's length bits.
        if self.borrows() {
            return None;
        }
        match self.fields.as_slice() {
            [(_, field)] if self.destructor.is_none() => Some(field),
            _ => None,
        }
    }
}
impl PartialEq for ClassType {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}
impl Eq for ClassType {}
impl Hash for ClassType {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.name.hash(h);
    }
}
pub fn method(class: &str, method: &str) -> String {
    format!("__plenty_class_{}.{}", class, method)
}
/// Whether `symbol` came from `method`. Source names cannot start this way.
pub fn is_method(symbol: &str) -> bool {
    symbol.starts_with("__plenty_class_")
}
/// A method symbol as `Class.method`, for diagnostics.
pub fn method_display(symbol: &str) -> &str {
    symbol.strip_prefix("__plenty_class_").unwrap_or(symbol)
}
#[derive(Clone, Debug, PartialEq)]
pub enum ClassOp {
    /// Give a checked coherent storage value its Quantity type. No call,
    /// allocation, constructor state, or numeric conversion is involved.
    WrapQuantity(crate::nominal::Nominal<ClassType>),
    /// Give a value the frontend checked or proved in range its Bounded
    /// type: the class is its field, so this is not a constructor call.
    WrapBounded(crate::nominal::Nominal<ClassType>),
    /// Zeroed inline storage, before `__init__` initializes the fields.
    New(crate::nominal::Nominal<ClassType>),
    ArmDrop(crate::nominal::Nominal<ClassType>),
    Field(crate::nominal::Nominal<ClassType>, usize),
    FieldRef(crate::nominal::Nominal<ClassType>, usize, bool),
}
impl ClassOp {
    pub fn signature(&self) -> Option<(Vec<Ty>, Ty)> {
        Some(match self {
            Self::WrapQuantity(t) => {
                let storage = Ty::Class(t.clone()).quantity_storage()?;
                (vec![storage], Ty::Class(t.clone()))
            }
            Self::WrapBounded(t) => {
                let definition = t.get();
                definition.bounds?;
                (vec![definition.fields[0].1.clone()], Ty::Class(t.clone()))
            }
            Self::ArmDrop(t) => (vec![Ty::Ref(Ty::arc(Ty::Class(t.clone())), true)], Ty::Unit),
            Self::New(t) => (vec![], Ty::Class(t.clone())),
            Self::Field(t, i) => (
                vec![Ty::Class(t.clone())],
                t.get().fields.get(*i)?.1.clone(),
            ),
            Self::FieldRef(t, i, mutable) => (
                vec![Ty::Ref(Ty::arc(Ty::Class(t.clone())), *mutable)],
                Ty::Ref(Ty::arc(t.get().fields.get(*i)?.1.clone()), *mutable),
            ),
        })
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    fn record(fields: Vec<Ty>, drop: bool) -> crate::nominal::Nominal<ClassType> {
        crate::nominal::Nominal::new(ClassType {
            name: "Record".into(),
            fields: fields
                .into_iter()
                .enumerate()
                .map(|(i, ty)| (i.to_string(), ty))
                .collect(),
            destructor: drop.then(|| "drop".into()),
            fallible_init: false,
            copy: false,
            forwards_operators: false,
            storage: false,
            redacted: false,
            no_equality: false,
            compare: None,
            quantity: None,
            bounds: None,
            bytes: Default::default(),
            managed: Default::default(),
        })
    }

    #[test]
    fn scalar_offsets_preserve_order_and_align_the_next_slot() {
        for (fields, offsets, bytes) in [
            (vec![Ty::U8, Ty::U64, Ty::U8], vec![0, 8, 16], 32),
            (vec![Ty::U8, Ty::U8, Ty::U64], vec![0, 1, 8], 16),
            (
                vec![Ty::Bool, Ty::I8, Ty::U16, Ty::F32, Ty::F64],
                vec![0, 1, 2, 4, 8],
                16,
            ),
            (
                vec![Ty::I16, Ty::Bool, Ty::Str, Ty::U32],
                vec![0, 2, 16, 32],
                48,
            ),
        ] {
            for drop in [false, true] {
                let state = if drop { 16 } else { 0 };
                let class = record(fields.clone(), drop);
                for (i, offset) in offsets.iter().enumerate() {
                    assert_eq!(class.get().field_offset(i), state + offset);
                }
                let ty = Ty::Class(class);
                assert_eq!(ty.inline_bytes(), state + bytes);
                assert_eq!(ty.row_bytes(), 16 + state + bytes);
                let fresh = Ty::Class(record(fields.clone(), drop));
                assert_eq!(
                    crate::generator::layout(&fresh, &mut vec![]).unwrap(),
                    state + bytes
                );
            }
        }
    }

    #[test]
    fn borrowed_newtypes_keep_complete_descriptors_outside_sum_tags() {
        let view = Ty::View(Ty::arc(Ty::I64), false);
        let class = record(vec![view], false);
        assert!(class.get().newtype_field().is_none());
        let ty = Ty::Class(class);
        assert_eq!(ty.inline_bytes(), 16);
        let wrapped = crate::sum::option(ty);
        assert_eq!(wrapped.inline_bytes(), 16);
        assert_eq!(wrapped.field_bytes(), 32);
        assert!(!wrapped.managed());
    }
}
