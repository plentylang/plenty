//! Native primitives behind `std.db.sqlite`: the vendored SQLite library in
//! the runtime. Typed reads, the error model and transaction ownership live in
//! `std.db.sqlite`; see book/src/design/stdlib/sqlite.md.
use crate::effects::Effect;
use crate::{op::Ty, sum};

/// Field-level facts only. The frontend checks constructor and placement
/// eligibility; native stack analysis checks destruction independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldKind {
    Scalar,
    Text,
    Bytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowField {
    pub kind: FieldKind,
    pub optional: bool,
}

impl RowField {
    pub fn classify(ty: &Ty) -> Option<Self> {
        fn kind(ty: &Ty) -> Option<FieldKind> {
            match ty {
                Ty::Str => Some(FieldKind::Text),
                Ty::Class(c) if c.name.as_ref() == "std.bytes.Bytes" => Some(FieldKind::Bytes),
                t if *t == Ty::Bool || t.is_numeric() => Some(FieldKind::Scalar),
                _ => None,
            }
        }
        if let Ty::Enum(e) = ty {
            if !e.is_option() {
                return None;
            }
            let definition = e.try_get()?;
            let [_, some] = definition.variants.as_slice() else {
                return None;
            };
            let [inner] = some.fields.as_slice() else {
                return None;
            };
            Some(Self {
                kind: kind(inner)?,
                optional: true,
            })
        } else {
            Some(Self {
                kind: kind(ty)?,
                optional: false,
            })
        }
    }
}

#[cfg(test)]
mod row_fields {
    use super::*;

    #[test]
    fn only_one_layer_of_option_is_a_direct_field() {
        for (ty, kind) in [
            (Ty::Bool, FieldKind::Scalar),
            (Ty::F32, FieldKind::Scalar),
            (Ty::Str, FieldKind::Text),
        ] {
            assert_eq!(
                RowField::classify(&ty),
                Some(RowField {
                    kind,
                    optional: false
                })
            );
            let optional = sum::option(ty);
            assert_eq!(
                RowField::classify(&optional),
                Some(RowField {
                    kind,
                    optional: true
                })
            );
            assert_eq!(RowField::classify(&sum::option(optional)), None);
        }
        assert_eq!(RowField::classify(&Ty::ByteStorage), None);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SqliteOp {
    Open,
    Message,
    Execute,
    Prepare,
    Changes,
    LastRowid,
    BusyTimeout,
    Close,
    Begin,
    Commit,
    Rollback,
    Step,
    Reset,
    ClearBindings,
    ParameterCount,
    ParameterIndex,
    BindNull,
    BindInteger,
    BindReal,
    BindText,
    BindBlob,
    ColumnCount,
    ColumnType,
    ColumnInteger,
    ColumnReal,
    // Opcode 465 is retired; later opcodes keep their numbers.
    ColumnText = 26,
    ColumnBlob,
    ColumnName,
    LoadExtension,
    BlobLength = 243, // Runtime opcodes 683 and 684, outside the original SQLite block.
    BlobCopy,
    FieldIndex = 258, // Runtime opcode 698.
}

impl SqliteOp {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "__sqlite_open" => Self::Open,
            "__sqlite_message" => Self::Message,
            "__sqlite_execute" => Self::Execute,
            "__sqlite_prepare" => Self::Prepare,
            "__sqlite_changes" => Self::Changes,
            "__sqlite_last_rowid" => Self::LastRowid,
            "__sqlite_busy_timeout" => Self::BusyTimeout,
            "__sqlite_close" => Self::Close,
            "__sqlite_begin" => Self::Begin,
            "__sqlite_commit" => Self::Commit,
            "__sqlite_rollback" => Self::Rollback,
            "__sqlite_step" => Self::Step,
            "__sqlite_reset" => Self::Reset,
            "__sqlite_clear_bindings" => Self::ClearBindings,
            "__sqlite_parameter_count" => Self::ParameterCount,
            "__sqlite_parameter_index" => Self::ParameterIndex,
            "__sqlite_bind_null" => Self::BindNull,
            "__sqlite_bind_integer" => Self::BindInteger,
            "__sqlite_bind_real" => Self::BindReal,
            "__sqlite_bind_text" => Self::BindText,
            "__sqlite_bind_blob" => Self::BindBlob,
            "__sqlite_blob_length" => Self::BlobLength,
            "__sqlite_blob_copy" => Self::BlobCopy,
            "__sqlite_column_count" => Self::ColumnCount,
            "__sqlite_column_type" => Self::ColumnType,
            "__sqlite_column_integer" => Self::ColumnInteger,
            "__sqlite_column_real" => Self::ColumnReal,
            "__sqlite_column_text" => Self::ColumnText,
            "__sqlite_column_blob" => Self::ColumnBlob,
            "__sqlite_field_index" => Self::FieldIndex,
            "__sqlite_column_name" => Self::ColumnName,
            "__sqlite_load_extension" => Self::LoadExtension,
            _ => return None,
        })
    }

    /// Handles are byte storage owned by `std.db.sqlite`. An `i64` result is
    /// a SQLite result code (0 is success; 100 and 101 are a row and the
    /// end of a statement) or one of the module's negative codes.
    pub fn signature(self) -> (Vec<Ty>, Ty) {
        let handle = || Ty::SqliteHandle;
        let opened = || sum::result(handle(), Ty::I64);
        match self {
            // Path, open flags, value length limit.
            Self::Open => (
                vec![crate::frontend::text_view(), Ty::I64, Ty::I64],
                opened(),
            ),
            Self::Message => (vec![], sum::result(Ty::Str, sum::alloc_error())),
            Self::Execute | Self::ParameterIndex => {
                (vec![handle(), crate::frontend::text_view()], Ty::I64)
            }
            Self::LoadExtension => (
                vec![
                    handle(),
                    crate::frontend::text_view(),
                    crate::frontend::text_view(),
                ],
                Ty::I64,
            ),
            Self::Prepare => (vec![handle(), crate::frontend::text_view()], opened()),
            Self::Begin => (vec![handle(), Ty::I64], opened()),
            Self::Changes
            | Self::LastRowid
            | Self::Close
            | Self::Commit
            | Self::Rollback
            | Self::Step
            | Self::Reset
            | Self::ClearBindings
            | Self::ParameterCount
            | Self::ColumnCount => (vec![handle()], Ty::I64),
            Self::BusyTimeout | Self::BindNull | Self::ColumnType | Self::ColumnInteger => {
                (vec![handle(), Ty::I64], Ty::I64)
            }
            Self::BindInteger => (vec![handle(), Ty::I64, Ty::I64], Ty::I64),
            Self::BindReal => (vec![handle(), Ty::I64, Ty::F64], Ty::I64),
            Self::BindText => (
                vec![handle(), Ty::I64, crate::frontend::text_view()],
                Ty::I64,
            ),
            // The blob is a read-only `&[u8]` view, copied by SQLite (B90).
            Self::BindBlob | Self::FieldIndex => {
                (vec![handle(), Ty::I64, crate::bytes::byte_view()], Ty::I64)
            }
            Self::BlobLength => (vec![handle(), Ty::I64], Ty::I64),
            Self::BlobCopy => (vec![handle(), Ty::I64, Ty::ByteStorage, Ty::I64], Ty::I64),
            Self::ColumnReal => (vec![handle(), Ty::I64], Ty::F64),
            Self::ColumnText | Self::ColumnName => {
                (vec![handle(), Ty::I64], sum::result(Ty::Str, Ty::I64))
            }
            Self::ColumnBlob => (
                vec![handle(), Ty::I64],
                sum::result(Ty::ByteStorage, sum::alloc_error()),
            ),
        }
    }

    /// Opening and extension loading resolve paths; other operations use a handle the
    /// caller owns or borrows. SQLite runs in serialized mode, so a handle
    /// moved to a worker stays safe to use there.
    pub fn effect(self) -> Effect {
        match self {
            Self::Open | Self::LoadExtension => Effect::Path,
            Self::Message => Effect::Compute,
            Self::Execute
            | Self::Prepare
            | Self::Changes
            | Self::LastRowid
            | Self::BusyTimeout
            | Self::Close
            | Self::Begin
            | Self::Commit
            | Self::Rollback
            | Self::Step
            | Self::Reset
            | Self::ClearBindings
            | Self::ParameterCount
            | Self::ParameterIndex
            | Self::BindNull
            | Self::BindInteger
            | Self::BindReal
            | Self::BindText
            | Self::BindBlob
            | Self::FieldIndex
            | Self::BlobLength
            | Self::BlobCopy
            | Self::ColumnCount
            | Self::ColumnType
            | Self::ColumnInteger
            | Self::ColumnReal
            | Self::ColumnText
            | Self::ColumnBlob
            | Self::ColumnName => Effect::Handle,
        }
    }

    pub fn opcode(self) -> i64 {
        440 + self as i64
    }
}
