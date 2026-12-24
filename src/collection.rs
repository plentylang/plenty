//! Statically typed collection operations shared by checking and native lowering.
use crate::collection_opcodes as opcode;
use crate::op::Ty;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DictProbe {
    Get,
    Borrow(bool),
    Contains,
}

/// Keep two independently typed set-like owners out of the operation enum's
/// inline payload so adding views does not enlarge every compiler operation.
#[derive(Clone, Debug, PartialEq)]
pub struct KeySetOperation {
    pub left: Ty,
    pub right: Ty,
    pub opcode: i64,
}

/// Preserve source operands and cleanup while selecting the native entry
/// and descriptor. Codegen adapts the operands to that entry's ABI.
#[derive(Clone, Debug, PartialEq)]
pub struct Selected {
    pub original: CollectionOp,
    pub opcode: i64,
    pub descriptor: Option<Ty>,
}

/// A print, representation or selected field whose formatting runs user methods: a
/// top-level `print` argument's `display`, or the `debug` of a type inside
/// the value. The runtime calls one generated adapter per hook through the
/// type's metadata and stops at the first error, which the operation
/// returns. See book/src/design/facilities/01-builtins/formatting.md.
#[derive(Clone, Debug, PartialEq)]
pub struct Formatted {
    /// `FormatValue`, `FieldRepr`, `TryPrint`, or `TryPrintMany`.
    pub operation: CollectionOp,
    pub hooks: Vec<FormatHook>,
    /// `std.fmt.FormatError`, which widens the operation's error.
    pub error: Ty,
}

/// A generated spelling function returning `Result[str, FormatError]`.
/// Selected adapters also pass the literal's borrowed allocator.
#[derive(Clone, Debug, PartialEq)]
pub struct FormatHook {
    pub ty: Ty,
    pub mode: HookMode,
    pub function: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HookMode {
    Display,
    Debug,
    SelectedDebug,
}

impl Formatted {
    /// `Result[T, E | FormatError]` for the operation's `Result[T, E]`.
    pub fn widen(&self, output: &Ty) -> Ty {
        let Ty::Enum(result) = output else {
            unreachable!("formatting returns a Result")
        };
        let result = result.get();
        crate::sum::result(
            result.variants[0].fields[0].clone(),
            crate::sum::anonymous(vec![
                result.variants[1].fields[0].clone(),
                self.error.clone(),
            ]),
        )
    }
}

impl FormatHook {
    /// The native adapter the runtime calls; see `codegen::formatting`.
    pub fn adapter(&self) -> String {
        format!("{}_adapter", self.function)
    }
}

/// A key sort the runtime drives. It calls `adapter`, a generated native
/// comparator, with the callback reference and two borrowed rows; the adapter
/// calls `key_of` once per row and compares the keys in the total sort order.
/// Rows move inside the runtime, so no element is retained, released, or
/// copied, and the sort allocates nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct KeySort {
    pub adapter: String,
    /// `key_of(callback: &F, item: &T) -> K` or `Result[K, E]` for this sort.
    pub key_of: String,
    /// `list[T]`, or the exclusive view `&mut [T]` (issue #886).
    pub list: Ty,
    /// `&F`, the callback reference the adapter receives as its environment.
    pub callback: Ty,
    pub key: Ty,
    /// Public key callback error, if it returns Result[K, E].
    pub error: Option<Ty>,
    /// A stable merge sort, which reserves workspace and so adds `AllocError`.
    pub stable: bool,
    /// Temporary storage only; neither rows nor callback results acquire this policy.
    pub selected_workspace: bool,
}

/// Two loans held for one render walk. The raw allocator handle is a separate
/// operand so the runtime need not know the layout of `std.alloc.Allocator`.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldSpelling {
    pub allocator: Ty,
    pub source: Ty,
}

pub(crate) fn allocator_handle() -> Ty {
    Ty::ForeignPtr(
        "std.alloc.Handle".into(),
        crate::foreign::Threads::Shareable,
    )
}

impl KeySort {
    /// The sorted rows' element type.
    pub fn element(&self) -> Option<&crate::op::TyArc> {
        match &self.list {
            Ty::List(element) | Ty::View(element, true) => Some(element),
            _ => None,
        }
    }

    /// The receiver operand: `&mut list[T]`, or the exclusive view itself.
    pub fn receiver(&self) -> Ty {
        match &self.list {
            Ty::View(..) => self.list.clone(),
            list => Ty::Ref(Ty::arc(list.clone()), true),
        }
    }
}

/// An unstable key sort returns `()` or the key's `Result[(), E]`; a stable
/// sort adds `AllocError` for its merge workspace.
pub fn key_sort_output(stable: bool, error: Option<&Ty>) -> Option<Ty> {
    let error = match (stable, error) {
        (false, None) => return None,
        (false, Some(error)) => error.clone(),
        (true, None) => crate::sum::alloc_error(),
        (true, Some(error)) => {
            crate::sum::anonymous(vec![crate::sum::alloc_error(), error.clone()])
        }
    };
    Some(crate::sum::result(Ty::Unit, error))
}

/// A read-only scalar query that a narrow runtime helper answers without
/// changing ownership (issue #364).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Query {
    BytesLen,
    TextLen,
    TextByteLen,
    TextIsAscii,
    /// `text[i]`, which also takes the index and traps when it is out of range.
    TextAt,
    /// `TextOp::AsciiEqualFolded` over two borrowed texts.
    TextAsciiEqualFolded,
    /// Iteration cursors: the scalar at, or the cursor after or before, a
    /// valid UTF-8 boundary.
    TextAtByte,
    TextNextByte,
    TextPrevByte,
    /// `ord(text)`: the code point of a one-scalar text, or a `ParseError`.
    TextOrd,
    /// A byte buffer's shared first-byte address, valid until the buffer is
    /// resized or replaced (issue #843).
    BytesRows,
    /// The corresponding writable address, acquired under an exclusive loan.
    BytesRowsMut,
}

impl Query {
    /// The query an owned-operand operation asks, if it has a borrowed form.
    pub fn of(operation: &CollectionOp) -> Option<Self> {
        Some(match operation {
            CollectionOp::Bytes(crate::bytes::BytesOp::Len) => Self::BytesLen,
            CollectionOp::Len(Ty::Str) => Self::TextLen,
            CollectionOp::TextByteLen => Self::TextByteLen,
            CollectionOp::TextIsAscii => Self::TextIsAscii,
            CollectionOp::TextOrd => Self::TextOrd,
            _ => return None,
        })
    }

    /// The referent type of the first operand.
    pub fn operand(self) -> Ty {
        match self {
            Self::BytesLen | Self::BytesRows | Self::BytesRowsMut => Ty::ByteStorage,
            _ => Ty::Str,
        }
    }

    pub fn inputs(self) -> Vec<Ty> {
        let operand = Ty::Ref(Ty::arc(self.operand()), matches!(self, Self::BytesRowsMut));
        match self {
            Self::TextAt | Self::TextAtByte | Self::TextNextByte | Self::TextPrevByte => {
                vec![operand, Ty::I64]
            }
            Self::TextAsciiEqualFolded => vec![operand.clone(), operand],
            _ => vec![operand],
        }
    }

    pub fn output(self) -> Ty {
        match self {
            Self::TextIsAscii | Self::TextAsciiEqualFolded => Ty::Bool,
            Self::TextAt | Self::TextAtByte => Ty::Str,
            Self::TextOrd => crate::sum::result(Ty::U32, crate::sum::parse_error()),
            Self::BytesLen
            | Self::BytesRows
            | Self::BytesRowsMut
            | Self::TextLen
            | Self::TextByteLen
            | Self::TextNextByte
            | Self::TextPrevByte => Ty::I64,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CollectionOp {
    Selected(Arc<Selected>),
    /// Zeroed owner-local array storage; frontend construction fills every element.
    ArrayNew(Ty),
    Clist(crate::clist::ClistOp),
    Filesystem(crate::filesystem::FsOp),
    Bytes(crate::bytes::BytesOp),
    Stream(crate::stream::StreamOp),
    Crypto(crate::crypto::CryptoOp),
    Compress(crate::compress::CompressOp),
    Process(crate::process::ProcessOp),
    Time(crate::time::TimeOp),
    System(crate::system::SystemOp),
    Unicode(crate::unicode::UnicodeOp),
    Regex(crate::regex::RegexOp),
    Text(crate::text::TextOp),
    TextView(crate::text::TextViewOp),
    Sqlite(crate::sqlite::SqliteOp),
    Tls(crate::tls::TlsOp),
    Net(crate::net::NetOp),
    OpenFile,
    FileClose,
    FileClosed,
    FileRead,
    FileWrite,
    FileFlush,
    FileSync,
    FileReadLine,
    FileReadSized,
    FileReadLineSized,
    FileReadable,
    FileWritable,
    FileTell,
    FileSeek,
    FileTruncate,
    FileTruncateSized,
    FileReadLines,
    FileWriteLines,
    WriteStdout,
    WriteStderr,
    /// Std only: one SIGPIPE-safe stderr write, resuming at a UTF-8 byte offset.
    ReportWrite,
    /// Std only: whether a process stream is attached to a terminal.
    IsTerminal,
    /// Std only: detect stdout terminal support and prepare its ANSI output mode.
    EnableAnsiStdout,
    /// Std only: writes the nearest non-std caller's `file:line:column: `
    /// to standard error; false when there is none.
    CallerLocation,
    /// Std only: `__trap(message)` reports `message` at the call's site, like
    /// any run-time trap, and exits. Never returns.
    Trap,
    /// Std only: `(kind, count, code)` arms or, with a negative count,
    /// disarms failure injection. False outside `plenty test` builds.
    TestFault,
    /// Compiler-only caller check before entering a checked codec frame.
    SerialStackReady {
        callee: String,
        failure: String,
    },
    /// std.actor heap operations: `plenty_actor_heap(op, argument) -> i64`.
    ActorHeap,
    FlushStdout,
    FlushStderr,
    Input,
    Args,
    ArgsBytes,
    InputBytes,
    EncodeUtf8,
    DecodeUtf8,
    WriteStdoutBytes,
    WriteStderrBytes,
    ReadBytes,
    WriteBytes,
    ReadText,
    WriteText,
    AppendText,
    ParseNumber(Ty),
    FormatScalar(Ty),
    FormatValue(Ty),
    FieldRepr(Arc<FieldSpelling>),
    TryPrint(Ty),
    TryPrintMany(Vec<Ty>),
    Formatted(Arc<Formatted>),
    ListUnpack(Ty),
    /// Reports the error `main` returned on stderr, consumes it, and yields
    /// the process status.
    ReportEntryError(Ty),
    ElementRef(Ty, bool),
    /// `ElementRef` into a list with the loop's cached length and rows: list
    /// reference, index, length, rows -> reference to that row (issue #739).
    ElementRefView(Ty, bool),
    TryCopy(Ty),
    Next(Ty),
    TryNew(Ty),     // initial capacity -> Result[collection, AllocError]
    TryReserve(Ty), // exclusive capacity reservation -> Result[(), AllocError]
    TryInsert(Ty),  // exclusive fallible append/add/insert
    /// An invalid index returns the owned element in IndexError before growth.
    ListTryInsert(Ty),
    /// std-only: exclusive list, owned element -> (). Stores into a reserved
    /// row without growth, so it never allocates or runs allocator code; a
    /// full list traps. `FixedList.append` uses it.
    ListPushWithin(Ty),
    /// std-only: exclusive set and owned member, or exclusive dictionary and
    /// owned key and value -> whether the key was new. Stores into reserved
    /// rows and buckets as `ListPushWithin` does; `FixedSet` and `FixedDict`
    /// use it.
    HashInsertWithin(Ty),
    SetTryInsert(Ty),
    TryExtend(Ty),     // exclusive list + consumed list -> Result[(), AllocError]
    DictTryUpdate(Ty), // exclusive dictionary + consumed dictionary
    SetTryUpdate(Ty),  // exclusive set + consumed set
    SetIsSubset(Ty),
    /// Borrowed set-like operands. Each retains its own owner descriptor,
    /// allowing dictionary keys and sets to share the runtime hash algorithms.
    KeySetRelation(Arc<KeySetOperation>),
    KeySetAlgebra(Arc<KeySetOperation>),
    KeyView(Ty),
    DictView(Ty, bool),
    /// Consumed list -> the same list as another list type whose elements
    /// share its row layout (a std.units quantity and its storage). Lowers to
    /// one store of the new type descriptor in the list header.
    ListRetag(Box<(Ty, Ty)>),
    /// Compiler-private writes to a reserved, unpublished derived class row.
    ReservedRow(Ty, ReservedRow),
    KeyViewToSet(Ty),
    SetIsSuperset(Ty),
    SetIsDisjoint(Ty),
    SetTryUnion(Ty),
    SetTryIntersection(Ty),
    SetTryDifference(Ty),
    SetTrySymmetricDifference(Ty),
    SetIntersectionUpdate(Ty),
    KeySetFilter(Arc<KeySetOperation>),
    SetDifferenceUpdate(Ty),
    Get(Ty),
    ListGet(Ty), // observed list/index -> Option[non-affine element]
    ListCount(Ty),
    ListFind(Ty),
    ListRFind(Ty),
    DictGet(Ty), // observed dictionary/key -> Option[non-affine value]
    /// The view is text when true, bytes otherwise. Both carry an address and length.
    DictViewProbe(Ty, DictProbe, bool),
    DictPop(Ty), // exclusive dictionary/key -> Option[owned value]
    /// Dictionary reference and key -> `Option[&value]`, or `Option[&mut
    /// value]` through an exclusive reference: `get_ref` and `get_mut`.
    DictGetRef(Ty, bool),
    /// List reference and index -> `Option[&element]`, or `Option[&mut
    /// element]`; negative indices count from the end (issue #869).
    ListGetRef(Ty, bool),
    /// Exclusive dictionary reference, owned key and default ->
    /// Result[&mut value, AllocError] (issue #748).
    DictGetOrInsert(Ty),
    /// Private split lazy insertion: stack probe state, existing value, commit.
    DictLazyProbe(Ty),
    DictLazyHit(Ty),
    DictLazyFinish(Ty),
    /// Exclusive `dict[str, V]` reference, `&[u8]` view of the key's bytes
    /// and owned default -> Result[&mut value, DataError] (issue #949).
    DictGetOrInsertBytes(Ty),
    ListPop(Ty),      // exclusive list/index -> Option[owned element]
    SetDiscard(Ty),   // exclusive set/value -> bool
    SetPop(Ty),       // exclusive set -> Option[owned member]
    ListReverse(Ty),  // exclusive list -> ()
    ListSwap(Ty),     // exclusive list, two indices -> ()
    ListSort(Ty),     // exclusive list, descending bool -> ()
    OrderCompare(Ty), // two ordered keys -> i64
    /// Two values -> bool: a comparison operator on a type that reaches a
    /// `__cmp__`. Other types use the scalar comparison operations, so user
    /// code runs only where this names the type.
    Relate(Ty, Relation),
    /// A key -> u64: the builtin dictionary and set hash, for the static
    /// sets and dictionaries of `std.alloc`.
    KeyHash(Ty),
    /// Two keys -> bool: whether a builtin dictionary or set treats them as
    /// one key, as Decimal values of different scales are.
    KeyEqual(Ty),
    /// Exclusive list, callback reference, descending -> () or public Result[(), E].
    ListSortBy(Arc<KeySort>),
    Clear(Ty), // exclusive list/dict/set -> ()
    Len(Ty),
    /// List -> rows storable without reallocating.
    ListCapacity(Ty),
    /// Non-owning list observations; the frontend keeps the receiver's loan live.
    ListLenRef(Ty),
    /// Dictionary or set reference -> entry count, through the narrow
    /// runtime helper without the receiver's retain and release.
    HashLenRef(Ty),
    ListScalarGetRef(Ty),
    /// List reference, index, length, rows -> scalar. The length and row-0
    /// address were read before a loop that cannot change them; bounds and
    /// negative indices remain checked (issues #429, #715).
    ListScalarGetView(Ty),
    /// Exclusive scalar row write: list reference, index, value -> ().
    ListScalarSetRef(Ty),
    /// `ListScalarSetRef` with the loop's cached length and rows:
    /// exclusive list reference, index, value, length, rows -> ().
    ListScalarSetView(Ty),
    /// Exclusive scalar row exchange: list reference, two indices -> ().
    ListScalarSwapRef(Ty),
    /// `Bytes.get` in a loop that cannot resize or replace the buffer:
    /// `&Bytes` of class `Ty`, index, then the length and first-byte address
    /// the loop read before it started -> u8. An index the compiler cannot
    /// prove in range is compared with the cached length; one outside it
    /// calls `Bytes.get`, which traps with its own message and site
    /// (issue #843).
    BytesGetView(Ty),
    /// `Bytes.set` with the loop's cached length and first-byte address:
    /// `&mut Bytes`, index, value, length, address -> ().
    BytesSetView(Ty),
    /// A [`Query`] of the value behind a reference, which the
    /// frontend keeps alive under its loan; nothing is retained or released.
    QueryRef(Query),
    /// Borrowed iteration's row cursor: the first row's address and the row
    /// size in bytes, valid while the frontend keeps the list's loan live and
    /// nothing mutates it.
    ListRowsRef(Ty),
    ListRowBytesRef(Ty),
    /// First-row address, row size, in-bounds index -> reference to that row's
    /// element, the address `ElementRef` returns. The index is not checked.
    ListRowRef(Ty, bool),
    /// `&xs[a:b]` and `&mut xs[a:b]` (issue #581): owner, start, stop, and
    /// the written-bound flags of `slice_operands` -> `View(element, mutable)`.
    /// Bounds clamp as a copying slice's do, with step 1. The owner is a
    /// reference to a list, `ByteStorage`, or `bytes` literal, or a view. The
    /// view is the first selected row's address and the row count; the
    /// frontend keeps the owner's loan live while the view is used.
    ViewNew(Ty, bool),
    /// View, proven in-bounds start/count -> shared subview. Internal loop
    /// construction only; text offsets/counts are UTF-8 bytes on boundaries.
    ViewSpan(Ty),
    /// View -> its row count.
    ViewLen(Ty),
    /// View, index -> reference to that row. Negative indices count from the
    /// end, and an out-of-range index traps, as list indexing does.
    ViewRow(Ty, bool),
    /// View, index -> `Option[&element]`, or `Option[&mut element]` from an
    /// exclusive view: `get_ref` and `get_mut` (issue #890). Negative indices
    /// count from the end; outside the view the result is `Nothing`.
    ViewGetRef(Ty, bool),
    /// View, in-bounds index -> reference to that row, for iteration. The
    /// index is not checked.
    ViewItem(Ty, bool),
    /// Two shared views of one type -> whether their elements are equal.
    ViewEqual(Ty),
    /// Exclusive view, two indices -> (): exchanges two rows in place, as
    /// `list.swap` does (issue #729). Both indices are checked before either
    /// row moves; scalar rows move inline, others through the runtime.
    ViewSwap(Ty),
    /// Exclusive view, descending bool -> (): sorts the view's rows in place,
    /// as `ListSort` sorts a list's (issue #886).
    ViewSort(Ty),
    /// Internal to `.par`: first-row address, row size, in-bounds index ->
    /// the owned element, leaving an empty row so the list's drop skips it.
    /// The index is not checked.
    ListRowTake(Ty),
    /// Owned `T`, then `&mut __Slots[T, N]` -> `()`: moves the value into the
    /// first empty row and counts it live. Traps when the store is full;
    /// `StaticList` checks first. Lowered inline.
    SlotsGrow(Ty),
    /// `&mut __Slots[T, N]` -> `T`: moves the last live row out and counts
    /// one fewer, leaving the row empty. Traps when the store is empty.
    SlotsShrink(Ty),
    /// Count, then `&mut __Slots[T, N]` -> `()`: keeps the first `count`
    /// live rows by lowering the live count, with no per-row work, so only
    /// rows that own nothing qualify. Traps unless `0 <= count <= len`.
    SlotsTruncate(Ty),
    IterGet(Ty),
    // Hash cursors are stable slot IDs plus one; zero terminates traversal.
    HashIterFirst(Ty),
    HashIterNext(Ty),
    HashIterGet(Ty),
    DictIterValue(Ty),
    HashIterKeyRef(Ty),
    IterTake(Ty),
    Contains(Ty),
    Range(Ty),
    TryKeys(Ty),
    TryValues(Ty),
    ListTrySlice(Ty),
    /// `xs[start:stop:step]` on a list: the list, the three bounds (an
    /// omitted step is 1) and the `SLICE_START`/`SLICE_STOP` flags.
    ListSlice(Ty),
    /// `text[start:stop:step]`, with the operands of `ListSlice`.
    TextSlice,
    TextByteLen,
    TextIndex,
    TextTryConcat,
    /// Separator and any iterable whose elements are `str`: a list, set,
    /// dictionary (keys), string (scalars), or owned generator.
    TextTryJoin(Ty),
    TextTrySplit,
    TextTrySplitLines,
    TextGet,
    TextTrySlice,
    TextTryReplace,
    TextStartsWith,
    TextEndsWith,
    TextFind,
    TextRFind,
    TextCount,
    TextTryStrip,
    TextTryLStrip,
    TextTryRStrip,
    TextTryRepeat,
    TextTryRemovePrefix,
    TextTryRemoveSuffix,
    TextIsAscii,
    TextIsSpace,
    TextIsDigit,
    TextIsAlpha,
    TextIsAlnum,
    TextTryLower,
    TextTryUpper,
    TextTrySplitWhitespace,
    TextOrd,
    TextChr,
    TextCompare,
}

/// A comparison operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Relation {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Relation {
    pub fn named(op: &str) -> Option<Self> {
        Some(match op {
            "==" => Self::Eq,
            "!=" => Self::Ne,
            "<" => Self::Lt,
            "<=" => Self::Le,
            ">" => Self::Gt,
            ">=" => Self::Ge,
            _ => return None,
        })
    }
}

impl CollectionOp {
    /// The type whose values this operation compares with each other.
    pub fn compared(&self) -> Option<&Ty> {
        match self {
            Self::OrderCompare(t)
            | Self::Relate(t, _)
            | Self::ListSort(t)
            | Self::ViewSort(t)
            | Self::ViewEqual(t)
            | Self::ListCount(t)
            | Self::ListFind(t)
            | Self::ListRFind(t)
            | Self::Contains(t) => Some(t),
            Self::ListSortBy(sort) => Some(&sort.key),
            _ => None,
        }
    }
}

/// Hashing reads fields, which a `__cmp__` may ignore, so equal values could
/// hash differently.
const USER_ORDER_KEY: &str = "a type with `__cmp__` defines its own equality, which hashing cannot follow; use a key made of its identifying fields";

impl Ty {
    pub fn uses_value_runtime(&self) -> bool {
        self.is_collection()
            || matches!(
                self,
                Self::Enum(_)
                    | Self::Array(..)
                    | Self::Slots(..)
                    | Self::Clist(_)
                    | Self::Class(_)
                    | Self::Box(_)
                    | Self::Shared(_)
                    | Self::Generator(_)
                    | Self::File
                    | Self::Channel(..)
                    | Self::CancellationToken
                    | Self::Executor
                    | Self::Submitter
                    | Self::Future(_)
            )
    }
    pub fn is_collection(&self) -> bool {
        matches!(
            self,
            Self::List(_) | Self::Set(_) | Self::Dict(_, _) | Self::Range(_)
        )
    }
    pub fn element(&self) -> Option<Ty> {
        match self {
            Self::List(t)
            | Self::Array(t, _)
            | Self::Set(t)
            | Self::KeyView(t)
            | Self::Dict(t, _) => Some((**t).clone()),
            Self::Range(t) => Some((**t).clone()),
            Self::Str => Some(Self::Str),
            Self::ByteStr => Some(Self::U8),
            Self::Generator(t) => Some(t.element.clone()),
            _ => None,
        }
    }
    /// Explain rejected keys only; admission remains defined by `hashable`.
    /// Walk in declaration order so nested fields have a stable, useful path.
    pub fn key_type_error(&self, prefix: &str) -> String {
        fn reason(ty: &Ty, path: String, ancestors: &mut Vec<Ty>) -> String {
            if ancestors.contains(ty) {
                return format!("{path}: recursive types are not supported as keys");
            }
            ancestors.push(ty.clone());
            let detail = match ty {
                Ty::Enum(t) => match t.try_get() {
                    None => format!("{path}: type declaration is not complete"),
                    Some(data) if data.compare.is_some() => {
                        format!("{path}: {USER_ORDER_KEY}")
                    }
                    Some(data) => data
                        .variants
                        .iter()
                        .find_map(|variant| {
                            variant
                                .fields
                                .iter()
                                .enumerate()
                                .find_map(|(index, field)| {
                                    (!field.hashable()).then(|| {
                                        let field_path = if t.anonymous() {
                                            format!("{path} -> sum member {field}")
                                        } else if t.tuple() {
                                            format!("{path} -> tuple element {}", index + 1)
                                        } else {
                                            format!(
                                                "{path} -> variant {} payload {}",
                                                variant.name,
                                                index + 1
                                            )
                                        };
                                        reason(field, field_path, ancestors)
                                    })
                                })
                        })
                        .unwrap_or_else(|| {
                            format!("{path}: recursive types are not supported as keys")
                        }),
                },
                Ty::Class(t) => match t.try_get() {
                    None => format!("{path}: type declaration is not complete"),
                    Some(data) if data.compare.is_some() => {
                        format!("{path}: {USER_ORDER_KEY}")
                    }
                    Some(data) if data.no_equality => {
                        format!("{path}: this `@no_equality` class has no key projection")
                    }
                    Some(data) => data
                        .fields
                        .iter()
                        .find_map(|(name, field)| {
                            (!field.hashable()).then(|| {
                                reason(field, format!("{path} -> field {name}"), ancestors)
                            })
                        })
                        .unwrap_or_else(|| {
                            format!("{path}: recursive types are not supported as keys")
                        }),
                },
                _ => format!("{path}: {ty} is not a supported key type"),
            };
            ancestors.pop();
            detail
        }
        format!(
            "{prefix}; {}",
            reason(self, self.to_string(), &mut Vec::new())
        )
    }

    /// Whether this type's own `__cmp__` can disagree with comparing its
    /// fields, which is what hashing and columnar equality do.
    pub(crate) fn replaces_equality(&self) -> bool {
        self.compare_hook().is_some()
            && !matches!(self, Self::Class(t) if t.name.as_ref() == crate::record::DURATION_CLASS)
    }

    pub fn hashable(&self) -> bool {
        if let Self::Enum(t) = self {
            // A recursive or unfinished declaration cannot establish a finite key.
            let facts = self.facts();
            return facts.complete
                && !facts.recursive
                && !self.replaces_equality()
                && t.get()
                    .variants
                    .iter()
                    .all(|variant| variant.fields.iter().all(Self::hashable));
        }
        if let Self::Class(t) = self {
            let facts = self.facts();
            if !facts.complete || facts.recursive {
                return false;
            }
            let class = t.get();
            return !self.replaces_equality()
                && (t.name.as_ref() == crate::record::DECIMAL_CLASS
                    || (!class.no_equality && class.fields.iter().all(|(_, ty)| ty.hashable())));
        }
        self.is_int()
            || matches!(self, Self::Bool | Self::Str | Self::ByteStr)
            || self.domain_element().is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservedRow {
    Text,
    Bytes,
    Reserve,
    Begin,
    Put(usize),
    Abort,
    Publish,
}

/// Buffer whose provider this operation may call (not element cleanup or scratch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BufferGrowth {
    Bytes,
    Columns,
}

impl CollectionOp {
    /// List destinations are classified separately by `SelectedLists::destination`.
    pub(crate) fn buffer_growth(&self) -> Option<BufferGrowth> {
        match self {
            Self::Bytes(op) if op.may_call_provider() => Some(BufferGrowth::Bytes),
            // recvfrom reserves its sender-address buffer.
            Self::Net(crate::net::NetOp::ReceiveFrom) => Some(BufferGrowth::Bytes),
            Self::Clist(crate::clist::ClistOp::Append(_) | crate::clist::ClistOp::Reserve(_)) => {
                Some(BufferGrowth::Columns)
            }
            _ => None,
        }
    }

    /// The `Bytes` method a cached byte access stands for: what it calls for
    /// an index outside the cached length, and what it becomes again when
    /// the loop turns out to change the buffer.
    pub(crate) fn bytes_view_method(&self) -> Option<String> {
        let (Self::BytesGetView(Ty::Class(class)) | Self::BytesSetView(Ty::Class(class))) = self
        else {
            return None;
        };
        let name = if matches!(self, Self::BytesGetView(_)) {
            "get"
        } else {
            "set"
        };
        Some(crate::record::method(&class.name, name))
    }

    /// Indexing that [`crate::op::Op::Assumed`] may hold once the compiler
    /// proves the index nonnegative and in range. Only the fixed-state pass
    /// produces one, for list element references and clist field accesses
    /// behind its length guard.
    pub(crate) fn assumable_index(&self) -> bool {
        use crate::clist::ClistOp;
        matches!(
            self,
            Self::ElementRef(Ty::List(_), _) | Self::Clist(ClistOp::Get(..) | ClistOp::Set(..))
        )
    }

    pub fn key_set_relation(left: Ty, right: Ty, opcode: i64) -> Self {
        Self::KeySetRelation(Arc::new(KeySetOperation {
            left,
            right,
            opcode,
        }))
    }
    pub fn key_set_algebra(left: Ty, right: Ty, opcode: i64) -> Self {
        Self::KeySetAlgebra(Arc::new(KeySetOperation {
            left,
            right,
            opcode,
        }))
    }
    pub fn signature(&self) -> (Vec<Ty>, Ty) {
        use CollectionOp::*;
        match self {
            Selected(selected) => {
                let (mut inputs, output) = selected.original.signature();
                if matches!(selected.original, TextTryJoin(_)) {
                    // Only the separator is a text view. The iterable has
                    // already been checked and may itself be a whole string.
                    inputs[0] = crate::frontend::text_view();
                }
                inputs.push(allocator_handle());
                (inputs, output)
            }
            ArrayNew(t) => (vec![], t.clone()),
            Clist(op) => op.signature(),
            Formatted(formatted) => {
                let (inputs, output) = formatted.operation.signature();
                (inputs, formatted.widen(&output))
            }
            DictView(t, values) => (
                vec![Ty::Ref(Ty::arc(t.clone()), false)],
                Ty::DictView(Ty::arc(t.clone()), *values),
            ),
            ReservedRow(list, action) => {
                use crate::collection::ReservedRow as R;
                let mut inputs = vec![Ty::Ref(Ty::arc(list.clone()), true)];
                match action {
                    R::Text | R::Bytes => {
                        inputs.extend([Ty::Ref(Ty::arc(Ty::SqliteHandle), false), Ty::I64]);
                        let ty = if matches!(action, R::Text) {
                            Ty::Str
                        } else {
                            Ty::ByteStorage
                        };
                        return (inputs, crate::sum::result(ty, Ty::I64));
                    }
                    R::Reserve => return (inputs, crate::sum::allocation_result()),
                    R::Put(i) => {
                        let Ty::Class(c) = list.element().unwrap() else {
                            unreachable!()
                        };
                        inputs.push(c.get().fields[*i].1.clone());
                    }
                    R::Abort | R::Publish => inputs.push(Ty::U64),
                    _ => {}
                }
                (inputs, Ty::Unit)
            }
            ListRetag(types) => (vec![types.0.clone()], types.1.clone()),
            KeyView(t) => {
                let Ty::Dict(key, _) = t else { unreachable!() };
                (
                    vec![Ty::Ref(Ty::arc(t.clone()), false)],
                    Ty::KeyView(key.clone()),
                )
            }
            KeySetRelation(op) => (vec![op.left.clone(), op.right.clone()], Ty::Bool),
            KeyViewToSet(t) => (
                vec![t.clone()],
                crate::sum::result(
                    Ty::Set(Ty::arc(t.element().unwrap())),
                    crate::sum::alloc_error(),
                ),
            ),
            KeySetAlgebra(op) => (
                vec![op.left.clone(), op.right.clone()],
                crate::sum::result(
                    Ty::Set(Ty::arc(op.left.element().unwrap())),
                    crate::sum::alloc_error(),
                ),
            ),
            Filesystem(op) => op.signature(),
            Bytes(op) => op.signature(),
            Stream(op) => op.signature(),
            Crypto(op) => op.signature(),
            Compress(op) => op.signature(),
            Process(op) => op.signature(),
            Time(op) => op.signature(),
            System(op) => op.signature(),
            Unicode(op) => op.signature(),
            Regex(op) => op.signature(),
            Text(op) => op.signature(),
            TextView(op) => op.signature(),
            Sqlite(op) => op.signature(),
            Tls(op) => op.signature(),
            Net(op) => op.signature(),
            OpenFile => (
                vec![crate::frontend::text_view(), crate::frontend::text_view()],
                crate::sum::result(Ty::File, crate::sum::io_error()),
            ),
            FileClose => (
                vec![Ty::File],
                crate::sum::result(Ty::Unit, crate::sum::io_error()),
            ),
            FileClosed => (vec![Ty::File], Ty::Bool),
            FileReadable | FileWritable => (
                vec![Ty::File],
                crate::sum::result(Ty::Bool, crate::sum::io_error()),
            ),
            FileTell => (
                vec![Ty::File],
                crate::sum::result(Ty::U64, crate::sum::io_error()),
            ),
            FileSeek => (
                vec![Ty::File, Ty::U64],
                crate::sum::result(Ty::Unit, crate::sum::io_error()),
            ),
            FileTruncate => (
                vec![Ty::File],
                crate::sum::result(Ty::I64, crate::sum::io_error()),
            ),
            FileReadLines => (
                vec![Ty::File],
                crate::sum::result(Ty::List(Ty::arc(Ty::Str)), crate::sum::io_error()),
            ),
            FileWriteLines => (
                vec![Ty::File, Ty::List(Ty::arc(Ty::Str))],
                crate::sum::result(Ty::Unit, crate::sum::io_error()),
            ),
            FileTruncateSized => (
                vec![Ty::File, Ty::I64],
                crate::sum::result(Ty::I64, crate::sum::io_error()),
            ),
            FileRead | FileReadLine => (
                vec![Ty::File],
                crate::sum::result(Ty::Str, crate::sum::io_error()),
            ),
            FileReadSized | FileReadLineSized => (
                vec![Ty::File, Ty::I64],
                crate::sum::result(Ty::Str, crate::sum::io_error()),
            ),
            FileWrite => (
                vec![Ty::File, Ty::Str],
                crate::sum::result(Ty::I64, crate::sum::io_error()),
            ),
            FileFlush | FileSync => (
                vec![Ty::File],
                crate::sum::result(Ty::Unit, crate::sum::io_error()),
            ),
            WriteText | AppendText => (
                vec![Ty::Str, Ty::Str],
                crate::sum::result(Ty::I64, crate::sum::io_error()),
            ),
            ReadText => (
                vec![Ty::Str],
                crate::sum::result(Ty::Str, crate::sum::io_error()),
            ),
            Args => (
                vec![],
                crate::sum::result(Ty::List(Ty::arc(Ty::Str)), crate::sum::io_error()),
            ),
            ArgsBytes => (
                vec![],
                crate::sum::result(
                    Ty::List(Ty::arc(Ty::List(Ty::arc(Ty::U8)))),
                    crate::sum::io_error(),
                ),
            ),
            InputBytes => (
                vec![Ty::U8],
                crate::sum::result(
                    crate::sum::option(Ty::List(Ty::arc(Ty::U8))),
                    crate::sum::io_error(),
                ),
            ),
            EncodeUtf8 => (
                vec![crate::frontend::text_view()],
                crate::sum::result(Ty::List(Ty::arc(Ty::U8)), crate::sum::io_error()),
            ),
            DecodeUtf8 => (
                vec![Ty::List(Ty::arc(Ty::U8))],
                crate::sum::result(Ty::Str, crate::sum::io_error()),
            ),
            // Read-only output sources are `&[u8]` views (B90), so `Bytes`,
            // `list[u8]`, literals and subviews share one entry point.
            WriteStdoutBytes | WriteStderrBytes => (
                vec![crate::bytes::byte_view()],
                crate::sum::result(Ty::I64, crate::sum::io_error()),
            ),
            ReadBytes => (
                vec![Ty::List(Ty::arc(Ty::U8))],
                crate::sum::result(Ty::List(Ty::arc(Ty::U8)), crate::sum::io_error()),
            ),
            WriteBytes => (
                vec![Ty::List(Ty::arc(Ty::U8)), crate::bytes::byte_view()],
                crate::sum::result(Ty::I64, crate::sum::io_error()),
            ),
            Input => (
                vec![],
                crate::sum::result(crate::sum::option(Ty::Str), crate::sum::io_error()),
            ),
            FlushStdout | FlushStderr => {
                (vec![], crate::sum::result(Ty::Unit, crate::sum::io_error()))
            }
            CallerLocation => (vec![], Ty::Bool),
            Trap => (vec![Ty::Str], Ty::Unit),
            IsTerminal => (vec![Ty::U8], Ty::Bool),
            EnableAnsiStdout => (vec![], Ty::Bool),
            TestFault => (vec![Ty::I64, Ty::I64, Ty::I32], Ty::Bool),
            SerialStackReady { .. } => (vec![], Ty::Bool),
            ActorHeap => (vec![Ty::I64, Ty::I64], Ty::I64),
            WriteStdout | WriteStderr => (
                vec![crate::frontend::text_view()],
                crate::sum::result(Ty::I64, crate::sum::io_error()),
            ),
            ReportWrite => (
                vec![crate::frontend::text_view(), Ty::I64],
                crate::sum::result(Ty::I64, crate::sum::io_error()),
            ),
            ElementRefView(t, mutable) => (
                vec![
                    Ty::Ref(Ty::arc(t.clone()), *mutable),
                    Ty::I64,
                    Ty::I64,
                    Ty::I64,
                ],
                Ty::Ref(Ty::arc(t.element().unwrap()), *mutable),
            ),
            ElementRef(t, mutable) => {
                let (key, value) = match t {
                    Ty::List(element) | Ty::Array(element, _) => (Ty::I64, (**element).clone()),
                    Ty::Dict(key, value) => ((**key).clone(), (**value).clone()),
                    _ => unreachable!("element reference collection"),
                };
                (
                    vec![Ty::Ref(Ty::arc(t.clone()), *mutable), key],
                    Ty::Ref(Ty::arc(value), *mutable),
                )
            }
            TryPrint(t) => (
                vec![t.clone()],
                crate::sum::result(Ty::Unit, crate::sum::io_error()),
            ),
            ReportEntryError(t) => (vec![t.clone()], Ty::I32),
            TryPrintMany(types) => (
                types.clone(),
                crate::sum::result(Ty::Unit, crate::sum::io_error()),
            ),
            ListUnpack(t) => (vec![t.clone(), Ty::I64], Ty::Unit),
            FieldRepr(field) => (
                vec![
                    allocator_handle(),
                    field.source.clone(),
                    field.allocator.clone(),
                ],
                crate::sum::result(Ty::Str, crate::sum::alloc_error()),
            ),
            FormatScalar(t) | FormatValue(t) => (
                vec![t.clone()],
                crate::sum::result(Ty::Str, crate::sum::alloc_error()),
            ),
            ParseNumber(t) => (
                vec![Ty::Str],
                crate::sum::result(t.clone(), crate::sum::parse_error()),
            ),
            TryCopy(t) => (
                vec![t.clone()],
                crate::sum::result(t.clone(), crate::sum::alloc_error()),
            ),
            Next(t) => (
                vec![t.clone()],
                crate::sum::option(t.element().expect("generator element")),
            ),
            TextByteLen => (vec![Ty::Str], Ty::I64),
            TextIsAscii | TextIsSpace | TextIsDigit | TextIsAlpha | TextIsAlnum => {
                (vec![Ty::Str], Ty::Bool)
            }
            TextCompare => (vec![Ty::Str, Ty::Str], Ty::I64),
            OrderCompare(t) => (vec![t.clone(), t.clone()], Ty::I64),
            Relate(t, _) => (vec![t.clone(), t.clone()], Ty::Bool),
            KeyHash(t) => (vec![t.clone()], Ty::U64),
            KeyEqual(t) => (vec![t.clone(), t.clone()], Ty::Bool),
            TextOrd => (
                vec![Ty::Str],
                crate::sum::result(Ty::U32, crate::sum::parse_error()),
            ),
            TextChr => (
                vec![Ty::U32],
                crate::sum::result(Ty::Str, crate::sum::parse_error()),
            ),
            TextStartsWith | TextEndsWith => (vec![Ty::Str, Ty::Str], Ty::Bool),
            TextFind | TextRFind => (vec![Ty::Str, Ty::Str], crate::sum::option(Ty::I64)),
            TextCount => (vec![Ty::Str, Ty::Str], Ty::I64),
            TextTryStrip | TextTryLStrip | TextTryRStrip | TextTryLower | TextTryUpper => (
                vec![Ty::Str],
                crate::sum::result(Ty::Str, crate::sum::alloc_error()),
            ),
            TextIndex => (vec![Ty::Str, Ty::I64], Ty::Str),
            TextTryConcat | TextTryRemovePrefix | TextTryRemoveSuffix => (
                vec![Ty::Str, Ty::Str],
                crate::sum::result(Ty::Str, crate::sum::alloc_error()),
            ),
            TextTryJoin(t) => (
                vec![Ty::Str, t.clone()],
                crate::sum::result(Ty::Str, crate::sum::alloc_error()),
            ),
            TextTrySplit => (
                vec![Ty::Str, Ty::Str],
                crate::sum::result(Ty::List(Ty::arc(Ty::Str)), crate::sum::alloc_error()),
            ),
            TextTrySplitWhitespace => (
                vec![Ty::Str],
                crate::sum::result(Ty::List(Ty::arc(Ty::Str)), crate::sum::alloc_error()),
            ),
            TextTrySplitLines => (
                vec![Ty::Str, Ty::Bool],
                crate::sum::result(Ty::List(Ty::arc(Ty::Str)), crate::sum::alloc_error()),
            ),
            TextGet => (vec![Ty::Str, Ty::I64], crate::sum::option(Ty::Str)),
            TextTrySlice => (
                vec![Ty::Str, Ty::I64, Ty::I64],
                crate::sum::result(Ty::Str, crate::sum::alloc_error()),
            ),
            TextTryRepeat => (
                vec![Ty::Str, Ty::I64],
                crate::sum::result(Ty::Str, crate::sum::alloc_error()),
            ),
            TextTryReplace => (
                vec![Ty::Str, Ty::Str, Ty::Str],
                crate::sum::result(Ty::Str, crate::sum::alloc_error()),
            ),
            TryNew(t) => (
                vec![Ty::I64],
                crate::sum::result(t.clone(), crate::sum::alloc_error()),
            ),
            TryReserve(t) => (vec![t.clone(), Ty::I64], crate::sum::allocation_result()),
            SetTryUnion(t)
            | SetTryIntersection(t)
            | SetTryDifference(t)
            | SetTrySymmetricDifference(t) => (
                vec![t.clone(), t.clone()],
                crate::sum::result(t.clone(), crate::sum::alloc_error()),
            ),
            SetIsSubset(t) | SetIsSuperset(t) | SetIsDisjoint(t) => {
                (vec![t.clone(), t.clone()], Ty::Bool)
            }
            TryExtend(t) | DictTryUpdate(t) | SetTryUpdate(t) => {
                (vec![t.clone(), t.clone()], crate::sum::allocation_result())
            }
            TryInsert(t) => {
                let mut args = vec![t.clone(), t.element().expect("collection element")];
                if let Ty::Dict(_, v) = t {
                    args.push((**v).clone());
                }
                (args, crate::sum::allocation_result())
            }
            ListPushWithin(t) => (
                vec![t.clone(), t.element().expect("list element")],
                Ty::Unit,
            ),
            HashInsertWithin(t) => {
                let mut args = vec![t.clone(), t.element().expect("collection element")];
                if let Ty::Dict(_, v) = t {
                    args.push((**v).clone());
                }
                (args, Ty::Bool)
            }
            SetTryInsert(t) => (
                vec![t.clone(), t.element().expect("set member")],
                crate::sum::result(Ty::Bool, crate::sum::alloc_error()),
            ),
            ListTryInsert(t) => (
                vec![t.clone(), Ty::I64, t.element().expect("list element")],
                crate::sum::list_insert_result(t.element().expect("list element")),
            ),
            Get(t) => match t {
                Ty::Dict(k, v) => (vec![t.clone(), (**k).clone()], (**v).clone()),
                _ => (vec![t.clone(), Ty::I64], t.element().unwrap()),
            },
            DictViewProbe(t, probe, text) => {
                let Ty::Dict(_, v) = t else { unreachable!() };
                let view = if *text {
                    crate::frontend::text_view()
                } else {
                    crate::bytes::byte_view()
                };
                match probe {
                    DictProbe::Contains => (vec![view, t.clone()], Ty::Bool),
                    DictProbe::Get => (vec![t.clone(), view], crate::sum::option((**v).clone())),
                    DictProbe::Borrow(mutable) => (
                        vec![Ty::Ref(Ty::arc(t.clone()), *mutable), view],
                        crate::sum::option(Ty::Ref(v.clone(), *mutable)),
                    ),
                }
            }
            DictGet(t) | DictPop(t) => {
                let Ty::Dict(k, v) = t else { unreachable!() };
                (
                    vec![t.clone(), (**k).clone()],
                    crate::sum::option((**v).clone()),
                )
            }
            DictGetRef(t, mutable) => {
                let Ty::Dict(k, v) = t else { unreachable!() };
                (
                    vec![Ty::Ref(Ty::arc(t.clone()), *mutable), (**k).clone()],
                    crate::sum::option(Ty::Ref(v.clone(), *mutable)),
                )
            }
            ListGetRef(t, mutable) => {
                let Ty::List(element) = t else { unreachable!() };
                (
                    vec![Ty::Ref(Ty::arc(t.clone()), *mutable), Ty::I64],
                    crate::sum::option(Ty::Ref(element.clone(), *mutable)),
                )
            }
            DictLazyProbe(t) => {
                let Ty::Dict(k, _) = t else { unreachable!() };
                (
                    vec![Ty::Ref(Ty::arc(t.clone()), true), (**k).clone()],
                    crate::sum::tuple(vec![Ty::U64; 4]),
                )
            }
            DictLazyHit(t) => {
                let Ty::Dict(_, v) = t else { unreachable!() };
                (
                    vec![crate::sum::tuple(vec![Ty::U64; 4])],
                    Ty::Ref(v.clone(), true),
                )
            }
            DictLazyFinish(t) => {
                let Ty::Dict(k, v) = t else { unreachable!() };
                (
                    vec![
                        Ty::Ref(Ty::arc(t.clone()), true),
                        (**k).clone(),
                        (**v).clone(),
                        crate::sum::tuple(vec![Ty::U64; 4]),
                    ],
                    crate::sum::result(Ty::Ref(v.clone(), true), crate::sum::alloc_error()),
                )
            }
            DictGetOrInsert(t) => {
                let Ty::Dict(k, v) = t else { unreachable!() };
                (
                    vec![
                        Ty::Ref(Ty::arc(t.clone()), true),
                        (**k).clone(),
                        (**v).clone(),
                    ],
                    crate::sum::result(Ty::Ref(v.clone(), true), crate::sum::alloc_error()),
                )
            }
            DictGetOrInsertBytes(t) => {
                let Ty::Dict(_, v) = t else { unreachable!() };
                (
                    vec![
                        Ty::Ref(Ty::arc(t.clone()), true),
                        crate::bytes::byte_view(),
                        (**v).clone(),
                    ],
                    crate::sum::result(Ty::Ref(v.clone(), true), crate::sum::data_error()),
                )
            }
            ListGet(t) | ListPop(t) => {
                let Ty::List(element) = t else { unreachable!() };
                (
                    vec![t.clone(), Ty::I64],
                    crate::sum::option((**element).clone()),
                )
            }
            SetDiscard(t) => (vec![t.clone(), t.element().unwrap()], Ty::Bool),
            SetPop(t) => (vec![t.clone()], crate::sum::option(t.element().unwrap())),
            ListCount(t) => (vec![t.clone(), t.element().unwrap()], Ty::I64),
            ListFind(t) | ListRFind(t) => (
                vec![t.clone(), t.element().unwrap()],
                crate::sum::option(Ty::I64),
            ),
            KeySetFilter(op) => (vec![op.left.clone(), op.right.clone()], Ty::Unit),
            SetIntersectionUpdate(t) | SetDifferenceUpdate(t) => {
                (vec![t.clone(), t.clone()], Ty::Unit)
            }
            ListReverse(t) | Clear(t) => (vec![t.clone()], Ty::Unit),
            ListSort(t) => (vec![t.clone(), Ty::Bool], Ty::Unit),
            ListSwap(t) => (vec![t.clone(), Ty::I64, Ty::I64], Ty::Unit),
            Len(t) | ListCapacity(t) | HashIterFirst(t) => (vec![t.clone()], Ty::I64),
            ListLenRef(t) | HashLenRef(t) | ListRowsRef(t) | ListRowBytesRef(t) => {
                (vec![Ty::Ref(Ty::arc(t.clone()), false)], Ty::I64)
            }
            ListRowRef(t, mutable) => (
                vec![Ty::I64, Ty::I64, Ty::I64],
                Ty::Ref(Ty::arc(t.element().unwrap()), *mutable),
            ),
            ListRowTake(t) => (vec![Ty::I64, Ty::I64, Ty::I64], t.element().unwrap()),
            SlotsGrow(t) | SlotsShrink(t) | SlotsTruncate(t) => {
                let Ty::Slots(element, _) = t else {
                    unreachable!("a store operation on {t}")
                };
                let store = Ty::Ref(Ty::arc(t.clone()), true);
                match self {
                    SlotsGrow(_) => (vec![(**element).clone(), store], Ty::Unit),
                    SlotsTruncate(_) => (vec![Ty::I64, store], Ty::Unit),
                    _ => (vec![store], (**element).clone()),
                }
            }
            ViewNew(source, mutable) => {
                let (owner, element) = match source {
                    Ty::View(element, _) => (Ty::View(element.clone(), *mutable), element.clone()),
                    Ty::List(element) | Ty::Slots(element, _) => {
                        (Ty::Ref(Ty::arc(source.clone()), *mutable), element.clone())
                    }
                    _ => (Ty::Ref(Ty::arc(source.clone()), *mutable), Ty::arc(Ty::U8)),
                };
                (
                    vec![owner, Ty::I64, Ty::I64, Ty::I64],
                    Ty::View(element, *mutable),
                )
            }
            ViewSpan(view) => (vec![view.clone(), Ty::I64, Ty::I64], view.clone()),
            ViewLen(view) => (vec![view.clone()], Ty::I64),
            ViewRow(view, mutable) | ViewItem(view, mutable) => {
                let Ty::View(element, _) = view else {
                    unreachable!("a view operation on {view}")
                };
                (
                    vec![view.clone(), Ty::I64],
                    Ty::Ref(element.clone(), *mutable),
                )
            }
            ViewGetRef(view, mutable) => {
                let Ty::View(element, _) = view else {
                    unreachable!("a view operation on {view}")
                };
                (
                    vec![view.clone(), Ty::I64],
                    crate::sum::option(Ty::Ref(element.clone(), *mutable)),
                )
            }
            ViewEqual(view) => (vec![view.clone(), view.clone()], Ty::Bool),
            ViewSwap(view) => (vec![view.clone(), Ty::I64, Ty::I64], Ty::Unit),
            ViewSort(view) => (vec![view.clone(), Ty::Bool], Ty::Unit),
            QueryRef(query) => (query.inputs(), query.output()),
            ListScalarGetRef(t) => (
                vec![Ty::Ref(Ty::arc(t.clone()), false), Ty::I64],
                t.element().unwrap(),
            ),
            ListScalarGetView(t) => (
                vec![
                    Ty::Ref(Ty::arc(t.clone()), false),
                    Ty::I64,
                    Ty::I64,
                    Ty::I64,
                ],
                t.element().unwrap(),
            ),
            ListScalarSetView(t) => (
                vec![
                    Ty::Ref(Ty::arc(t.clone()), true),
                    Ty::I64,
                    t.element().unwrap(),
                    Ty::I64,
                    Ty::I64,
                ],
                Ty::Unit,
            ),
            BytesGetView(t) => (
                vec![
                    Ty::Ref(Ty::arc(t.clone()), false),
                    Ty::I64,
                    Ty::I64,
                    Ty::I64,
                ],
                Ty::U8,
            ),
            BytesSetView(t) => (
                vec![
                    Ty::Ref(Ty::arc(t.clone()), true),
                    Ty::I64,
                    Ty::U8,
                    Ty::I64,
                    Ty::I64,
                ],
                Ty::Unit,
            ),
            ListSortBy(sort) => (
                [sort.receiver(), sort.callback.clone(), Ty::Bool]
                    .into_iter()
                    .chain(sort.selected_workspace.then(allocator_handle))
                    .collect(),
                key_sort_output(sort.stable, sort.error.as_ref()).unwrap_or(Ty::Unit),
            ),
            ListScalarSetRef(t) => (
                vec![
                    Ty::Ref(Ty::arc(t.clone()), true),
                    Ty::I64,
                    t.element().unwrap(),
                ],
                Ty::Unit,
            ),
            ListScalarSwapRef(t) => (
                vec![Ty::Ref(Ty::arc(t.clone()), true), Ty::I64, Ty::I64],
                Ty::Unit,
            ),
            DictIterValue(t) => {
                let Ty::Dict(_, value) = t else {
                    unreachable!()
                };
                (vec![t.clone(), Ty::I64], (**value).clone())
            }
            HashIterNext(t) => (vec![t.clone(), Ty::I64], Ty::I64),
            HashIterKeyRef(t) => (
                vec![Ty::Ref(Ty::arc(t.clone()), false), Ty::I64],
                Ty::Ref(Ty::arc(t.element().unwrap()), false),
            ),
            IterGet(t) | IterTake(t) | HashIterGet(t) => {
                (vec![t.clone(), Ty::I64], t.element().unwrap())
            }
            Contains(t) => (
                vec![
                    if *t == Ty::Str {
                        Ty::Str
                    } else {
                        t.element().unwrap()
                    },
                    t.clone(),
                ],
                Ty::Bool,
            ),
            Range(t) => (
                vec![t.clone(), t.clone(), Ty::I64],
                Ty::Range(Ty::arc(t.clone())),
            ),
            TryKeys(t) | TryValues(t) => {
                let Ty::Dict(k, v) = t else { unreachable!() };
                let element = if matches!(self, TryKeys(_)) { k } else { v };
                (
                    vec![t.clone()],
                    crate::sum::result(Ty::List(element.clone()), crate::sum::alloc_error()),
                )
            }
            ListTrySlice(t) => (
                vec![t.clone(), Ty::I64, Ty::I64],
                crate::sum::result(t.clone(), crate::sum::alloc_error()),
            ),
            ListSlice(t) => (
                vec![t.clone(), Ty::I64, Ty::I64, Ty::I64, Ty::I64],
                crate::sum::result(t.clone(), crate::sum::alloc_error()),
            ),
            TextSlice => (
                vec![Ty::Str, Ty::I64, Ty::I64, Ty::I64, Ty::I64],
                crate::sum::result(Ty::Str, crate::sum::alloc_error()),
            ),
        }
    }

    /// Whether this operation changes its receiver, operand 0, in place
    /// without releasing or replacing it. The frontend passes the receiver
    /// through an exclusive loan that it keeps live across the operation, so
    /// code the operation runs, such as an element's destructor, cannot reach
    /// the receiver's owner. A counted copy of the receiver that its source
    /// still holds is then passed without its retain and release (issue #762).
    pub fn mutates_receiver_in_place(&self) -> bool {
        matches!(
            self,
            Self::TryReserve(_)
                | Self::SetTryInsert(_)
                | Self::TryInsert(_)
                | Self::ListTryInsert(_)
                | Self::ListPushWithin(_)
                | Self::HashInsertWithin(_)
                | Self::TryExtend(_)
                | Self::DictTryUpdate(_)
                | Self::SetTryUpdate(_)
                | Self::SetIntersectionUpdate(_)
                | Self::SetDifferenceUpdate(_)
                | Self::KeySetFilter(_)
                | Self::DictLazyFinish(_)
                | Self::DictPop(_)
                | Self::ListPop(_)
                | Self::SetDiscard(_)
                | Self::SetPop(_)
                | Self::ListReverse(_)
                | Self::ListSwap(_)
                | Self::ListSort(_)
                | Self::Clear(_)
        )
    }

    /// Whether this operation only reads its argument, operand 1, while it
    /// changes its receiver in place. `intersection_update` and
    /// `difference_update` read the `&set` argument to decide which members
    /// to drop. The frontend keeps the argument's shared loan live across the
    /// call, and a dropped member's `__del__` reaches only that member: keys
    /// cannot hold collections, so no member reaches the argument's owner. A
    /// counted copy of the argument that its source still holds is then
    /// passed without its retain and release (issue #825).
    pub fn reads_argument_in_place(&self) -> bool {
        matches!(
            self,
            Self::SetIntersectionUpdate(_) | Self::SetDifferenceUpdate(_)
        )
    }

    /// Whether the runtime only reads this operation's managed operands
    /// during the call: it runs no Plenty code, and it neither releases nor
    /// replaces a value that an operand owns or reaches. Keys hash and
    /// compare structurally, and byte writes change only bytes. A counted
    /// copy of an operand that its source still holds is then passed without
    /// its retain and release (issue #744).
    pub fn only_reads_operands(&self) -> bool {
        use crate::bytes::BytesOp;
        match self {
            Self::DictLazyProbe(_)
            | Self::DictLazyHit(_)
            | Self::Get(_)
            | Self::ListGet(_)
            | Self::ListCount(_)
            | Self::ListFind(_)
            | Self::ListRFind(_)
            | Self::DictViewProbe(..)
            | Self::DictGet(_)
            | Self::DictGetRef(..)
            | Self::ListGetRef(..)
            | Self::SetIsSubset(_)
            | Self::SetIsSuperset(_)
            | Self::SetIsDisjoint(_)
            | Self::KeySetRelation(_)
            | Self::ListUnpack(_) => true,
            Self::Contains(t) => matches!(
                t,
                Ty::List(_) | Ty::Dict(..) | Ty::Set(_) | Ty::Range(_) | Ty::Str | Ty::ByteStr
            ),
            Self::Bytes(op) => matches!(
                op,
                BytesOp::Len
                    | BytesOp::Capacity
                    | BytesOp::Get
                    | BytesOp::Set
                    | BytesOp::Find
                    | BytesOp::FindIn
                    | BytesOp::FindTable
                    | BytesOp::FindBytes
                    | BytesOp::RFindBytes
                    | BytesOp::Count
                    | BytesOp::Matches
                    | BytesOp::MatchesText
                    | BytesOp::Run
                    | BytesOp::Fill
                    | BytesOp::CopyWithin
                    | BytesOp::Overwrite
            ),
            _ => false,
        }
    }

    /// Whether the runtime can trap in this operation, which then takes the
    /// source position to report. Iteration reads stay in bounds by
    /// construction.
    pub fn traps(&self) -> bool {
        if let Self::Selected(selected) = self {
            return selected.original.traps();
        }
        matches!(
            self,
            Self::Get(_)
                | Self::ElementRef(..)
                | Self::ListSwap(_)
                | Self::ListPushWithin(_)
                | Self::HashInsertWithin(_)
                | Self::SlotsGrow(_)
                | Self::SlotsShrink(_)
                | Self::SlotsTruncate(_)
                | Self::ListUnpack(_)
                | Self::Range(_)
                | Self::TextIndex
                | Self::TextTrySplit
                | Self::QueryRef(Query::TextAt)
        ) || matches!(self, Self::Bytes(op) if op.traps())
            || matches!(self, Self::TextView(op) if op.traps())
            || matches!(self, Self::Clist(op) if op.traps())
    }

    pub fn opcode(&self) -> i64 {
        match self {
            Self::Selected(selected) => selected.opcode,
            Self::ArrayNew(_) => unreachable!("array construction is lowered inline"),
            Self::Clist(op) => op.opcode(),
            Self::Formatted(formatted) => formatted.operation.opcode(),
            Self::Filesystem(op) => op.opcode(),
            Self::Bytes(op) => op.opcode(),
            Self::Stream(op) => op.opcode(),
            Self::Crypto(op) => op.opcode(),
            Self::Compress(op) => op.opcode(),
            Self::Process(op) => op.opcode(),
            Self::Time(op) => op.opcode(),
            Self::System(op) => op.opcode(),
            Self::Unicode(op) => op.opcode(),
            Self::Regex(op) => op.opcode(),
            Self::Text(op) => op.opcode(),
            Self::TextView(op) => op.opcode(),
            Self::Sqlite(op) => op.opcode(),
            Self::Tls(op) => op.opcode(),
            Self::Net(op) => op.opcode(),
            Self::WriteStdout => 80,
            Self::FlushStdout => 81,
            Self::CallerLocation
            | Self::Trap
            | Self::TestFault
            | Self::ActorHeap
            | Self::SerialStackReady { .. } => {
                unreachable!("lowered to direct calls, not the collection dispatcher")
            }
            Self::WriteStderr => 82,
            // Report transport primitives have their own range after process I/O.
            Self::ReportWrite => 510,
            Self::IsTerminal => 511,
            Self::EnableAnsiStdout => 617,
            Self::FlushStderr => 83,
            Self::Input => 84,
            Self::Args => 85,
            Self::ArgsBytes => 142,
            Self::InputBytes => 143,
            Self::EncodeUtf8 => 144,
            Self::DecodeUtf8 => 145,
            Self::WriteStdoutBytes => 146,
            Self::WriteStderrBytes => 147,
            Self::ReadBytes => 148,
            Self::WriteBytes => 149,
            Self::ReadText => 86,
            Self::WriteText => 87,
            Self::AppendText => 88,
            Self::OpenFile => 89,
            Self::FileClose => 90,
            Self::FileClosed => 91,
            Self::FileRead => 92,
            Self::FileWrite => 93,
            Self::FileFlush => 94,
            Self::FileSync => 95,
            Self::FileReadLine => 96,
            Self::FileReadSized => 97,
            Self::FileReadLineSized => 98,
            Self::FileReadable => 99,
            Self::FileWritable => 100,
            Self::FileTell => 101,
            Self::FileSeek => 102,
            Self::FileTruncate => 103,
            Self::FileTruncateSized => 104,
            Self::FileReadLines => 105,
            Self::FileWriteLines => 106,
            Self::FormatScalar(_) => 79,
            Self::FormatValue(_) => 110,
            Self::FieldRepr(_) => opcode::ALLOCATOR_FIELD_REPR,
            Self::TryPrint(_) => 111,
            Self::TryPrintMany(_) => 166,
            Self::ListUnpack(_) => 167,
            Self::ReportEntryError(_) => 122,
            Self::ElementRef(..) => 112,
            Self::ParseNumber(_) => 78,
            Self::TryCopy(_) => 33,
            Self::Next(_) => 24,
            Self::TryNew(_) => 32,
            Self::TryReserve(_) => 28,
            Self::TryInsert(_) => 29,
            Self::SetTryInsert(_) => opcode::SET_INSERT,
            Self::ListTryInsert(_) => opcode::LIST_INSERT,
            Self::TryExtend(_) => 59,
            Self::DictTryUpdate(_) => 60,
            Self::SetTryUpdate(_) => 61,
            Self::SetIsSubset(_) => opcode::SET_IS_SUBSET,
            Self::KeySetRelation(op) | Self::KeySetAlgebra(op) => op.opcode,
            Self::KeyView(_) | Self::DictView(..) => unreachable!("dictionary views lower inline"),
            Self::ReservedRow(_, ReservedRow::Text) => crate::collection_opcodes::SQLITE_ROW_TEXT,
            Self::ReservedRow(_, ReservedRow::Bytes) => crate::collection_opcodes::SQLITE_ROW_BYTES,
            Self::ReservedRow(..) => crate::collection_opcodes::RESERVED_ROW,
            Self::ListRetag(..) => unreachable!("list retags lower inline"),
            Self::KeyViewToSet(_) => opcode::KEY_VIEW_TO_SET,
            Self::SetIsSuperset(_) => opcode::SET_IS_SUPERSET,
            Self::SetIsDisjoint(_) => opcode::SET_IS_DISJOINT,
            Self::SetTryUnion(_) => opcode::SET_UNION,
            Self::SetTryIntersection(_) => opcode::SET_INTERSECTION,
            Self::SetTryDifference(_) => opcode::SET_DIFFERENCE,
            Self::SetTrySymmetricDifference(_) => opcode::SET_SYMMETRIC_DIFFERENCE,
            Self::KeySetFilter(op) => op.opcode,
            Self::SetIntersectionUpdate(_) => 69,
            Self::SetDifferenceUpdate(_) => 70,
            Self::Get(_) => 4,
            Self::DictViewProbe(_, probe, _) => match probe {
                DictProbe::Get => opcode::DICT_VIEW_GET,
                DictProbe::Borrow(_) => opcode::DICT_VIEW_BORROW,
                DictProbe::Contains => opcode::DICT_VIEW_CONTAINS,
            },
            Self::DictGet(_) => 38,
            Self::ListGet(_) => 42,
            Self::ListCount(_) => 73,
            Self::ListFind(_) => 74,
            Self::ListRFind(_) => 75,
            Self::DictPop(_) => 39,
            Self::DictGetRef(..) => 113,
            Self::ListGetRef(..) => opcode::LIST_GET_REF,
            Self::DictLazyProbe(_) => opcode::DICT_LAZY_PROBE,
            Self::DictLazyHit(_) => opcode::DICT_LAZY_HIT,
            Self::DictLazyFinish(_) => opcode::DICT_LAZY_FINISH,
            Self::DictGetOrInsert(_) => opcode::DICT_GET_OR_INSERT,
            Self::DictGetOrInsertBytes(_) => opcode::DICT_GET_OR_INSERT_BYTES,
            Self::ListPop(_) => 40,
            Self::SetDiscard(_) => 41,
            Self::SetPop(_) => opcode::SET_POP,
            Self::ListReverse(_) => 57,
            Self::ListSwap(_) => 126,
            Self::ListSort(_) => 127,
            Self::Clear(_) => 58,
            Self::Len(_) => 5,
            Self::ListCapacity(_) => opcode::LIST_CAPACITY,
            Self::ListPushWithin(_) => opcode::LIST_PUSH_WITHIN,
            Self::HashInsertWithin(_) => opcode::HASH_INSERT_WITHIN,
            Self::ListLenRef(_)
            | Self::HashLenRef(_)
            | Self::ListScalarGetRef(_)
            | Self::ListScalarGetView(_)
            | Self::ListScalarSetRef(_)
            | Self::ListScalarSetView(_)
            | Self::BytesGetView(_)
            | Self::BytesSetView(_)
            | Self::ElementRefView(..)
            | Self::ListScalarSwapRef(_)
            | Self::ListRowsRef(_)
            | Self::ListRowBytesRef(_)
            | Self::ListRowRef(..)
            | Self::ListRowTake(_)
            | Self::SlotsGrow(_)
            | Self::SlotsShrink(_)
            | Self::SlotsTruncate(_)
            | Self::ViewNew(..)
            | Self::ViewSpan(_)
            | Self::ViewLen(_)
            | Self::ViewRow(..)
            | Self::ViewItem(..)
            | Self::ViewGetRef(..)
            | Self::ViewEqual(_)
            | Self::ViewSwap(_)
            | Self::ViewSort(_)
            | Self::ListSortBy(_)
            | Self::OrderCompare(_)
            | Self::Relate(..)
            | Self::KeyHash(_)
            | Self::KeyEqual(_)
            | Self::QueryRef(_) => {
                unreachable!(
                    "borrowed list access, slice views, queries, key sorts, and ordering use narrow runtime helpers"
                )
            }
            Self::IterGet(_) => 6,
            Self::HashIterFirst(_) => 123,
            Self::HashIterNext(_) => 124,
            Self::HashIterGet(_) => 125,
            Self::DictIterValue(_) => opcode::DICT_ITER_VALUE,
            Self::HashIterKeyRef(_) => 140,
            Self::IterTake(_) => 15,
            Self::Contains(_) => 7,
            Self::Range(_) => 10,
            Self::TryKeys(_) => 43,
            Self::TryValues(_) => 44,
            Self::ListTrySlice(_) => 45,
            Self::ListSlice(_) => opcode::LIST_SLICE,
            Self::TextSlice => opcode::TEXT_SLICE,
            Self::TextByteLen => 12,
            Self::TextIndex => 114,
            Self::TextTryRemovePrefix => 71,
            Self::TextTryRemoveSuffix => 72,
            Self::TextIsAscii => 76,
            Self::TextIsSpace => 77,
            Self::TextTryConcat => 34,
            Self::TextTryJoin(_) => 35,
            Self::TextTrySplit => 36,
            Self::TextTrySplitWhitespace => 129,
            Self::TextOrd => 130,
            Self::TextChr => 131,
            Self::TextCompare => 132,
            Self::TextIsDigit => 133,
            Self::TextIsAlpha => 134,
            Self::TextIsAlnum => 138,
            Self::TextTryLower => 135,
            Self::TextTryUpper => 136,
            Self::TextTrySplitLines => 107,
            Self::TextGet => 37,
            Self::TextTrySlice => 46,
            Self::TextTryReplace => 47,
            Self::TextStartsWith => 48,
            Self::TextEndsWith => 49,
            Self::TextFind => 50,
            Self::TextRFind => 51,
            Self::TextCount => 52,
            Self::TextTryStrip => 53,
            Self::TextTryLStrip => 54,
            Self::TextTryRStrip => 55,
            Self::TextTryRepeat => 56,
        }
    }
}
