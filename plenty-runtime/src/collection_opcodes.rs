//! Shared dispatcher numbers and the scratch-operand contract.
//! The compiler includes this file directly; the runtime is linked separately.

pub const ALLOCATOR_SYSTEM: i64 = 613;
pub const ALLOCATOR_SHARE: i64 = 614;
pub const ALLOCATOR_RELEASE: i64 = 615;
pub const ALLOCATOR_LIST: i64 = 616;

pub const ALLOCATOR_BLOCK: i64 = 650;
pub const ALLOCATOR_BLOCK_RELEASE: i64 = 651;
pub const ALLOCATOR_BLOCK_LEN: i64 = 652;
pub const ALLOCATOR_BLOCK_ALIGNMENT: i64 = 653;
pub const ALLOCATOR_BLOCK_GET: i64 = 654;
pub const ALLOCATOR_BLOCK_SET: i64 = 655;
pub const ALLOCATOR_BLOCK_SPLIT: i64 = 656;
pub const ALLOCATOR_REGISTER: i64 = 657;
pub const ALLOCATOR_BOX: i64 = 658;
pub const ALLOCATOR_DICT_SET: i64 = 659;
pub const ALLOCATOR_SET_UNION: i64 = 660;
pub const ALLOCATOR_SET_INTERSECTION: i64 = 661;
pub const ALLOCATOR_SET_DIFFERENCE: i64 = 662;
pub const ALLOCATOR_SET_SYMMETRIC_DIFFERENCE: i64 = 663;
pub const ALLOCATOR_COPY: i64 = 664;
/// Same arguments and result as ALLOCATOR_COPY. Rebuild shared text too.
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_PROMOTE: i64 = 699;

pub const fn allocator_copy(op: i64) -> bool {
    #[cfg(feature = "scoped-alloc-spike")]
    if op == ALLOCATOR_PROMOTE {
        return true;
    }
    op == ALLOCATOR_COPY
}
/// Inputs: output allocator handle, borrowed dictionary handle. Descriptor: set[K].
pub const ALLOCATOR_KEY_VIEW_TO_SET: i64 = 665;
/// Inputs: allocator, packed list view, two packed Option[i64] bounds, nonzero step.
/// Descriptor: list[T].
pub const ALLOCATOR_LIST_SLICE: i64 = 666;
/// Same bounds as ALLOCATOR_LIST_SLICE, but source is a packed byte view
/// (first byte address, byte count), not a collection handle. No descriptor.
pub const ALLOCATOR_BYTES_SLICE: i64 = 667;
/// As above, with a scalar-aligned UTF-8 view and an owning text result.
pub const ALLOCATOR_TEXT_SLICE: i64 = 668;

/// Same bounds as ALLOCATOR_LIST_SLICE; borrowed clist owner word and clist[T] descriptor.
pub const ALLOCATOR_CLIST_SLICE: i64 = 669;
/// Concatenate two borrowed text ranges into selected storage.
pub const ALLOCATOR_TEXT_CONCAT: i64 = 670;
/// Join a dense borrowed view of string words into selected storage.
pub const ALLOCATOR_TEXT_JOIN: i64 = 671;
/// Finish the UTF-8 scratch buffer of a streaming join.
pub const ALLOCATOR_TEXT_FINISH: i64 = 672;
/// Repeat borrowed UTF-8 directly into the selected result.
pub const ALLOCATOR_TEXT_REPEAT: i64 = 673;
/// Literal replacement across three borrowed text ranges.
pub const ALLOCATOR_TEXT_REPLACE: i64 = 674;
/// Copy trimmed UTF-8 into selected storage (left/right end bits).
pub const ALLOCATOR_TEXT_STRIP: i64 = 675;
/// Map Unicode scalars to lower or upper case into selected text storage.
pub const ALLOCATOR_TEXT_CASE: i64 = 676;
/// Split borrowed text into a selected list of independently owned fields.
pub const ALLOCATOR_TEXT_SPLIT: i64 = 677;
/// Split on Unicode White_Space, omitting empty fields.
pub const ALLOCATOR_TEXT_SPLIT_WHITESPACE: i64 = 678;
/// Split borrowed text at line boundaries into selected list and text storage.
pub const ALLOCATOR_TEXT_SPLITLINES: i64 = 679;
/// Quote plain borrowed text directly into selected storage.
pub const ALLOCATOR_TEXT_QUOTE: i64 = 680;
/// Consume dictionary values into a selected list; descriptor is list[V].
pub const ALLOCATOR_INTO_VALUES: i64 = 681;
/// Same reservation and transfer as ALLOCATOR_INTO_VALUES for the key column.
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_INTO_KEYS: i64 = 2700;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_ENCODE_UTF8: i64 = 2701;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_DECODE_UTF8: i64 = 2702;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_PATH_JOIN: i64 = 2703;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_PATH_LEXICAL: i64 = 2704;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_PATH_COMPONENTS: i64 = 2705;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_PATH_DISPLAY: i64 = 2706;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_CLIST_NEW: i64 = 2707;
/// Private scratch owner. Only the isolated block lowering emits this.
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_SCRATCH: i64 = 2708;
/// Two string words, as distinct from the ranges in ALLOCATOR_TEXT_CONCAT.
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_STRING_PAIR: i64 = 2709;
/// Allocator, source list, start and stop. An owned temporary transfers affine elements.
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_LIST_RANGE: i64 = 2710;
/// Selected bracket bounds with a string or byte-storage word instead of a view.
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_STRING_SLICE: i64 = 2711;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_BUFFER_SLICE: i64 = 2712;
/// Result[Option[str], AllocError] from a borrowed packed byte view.
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_BYTE_VIEW_TEXT: i64 = 2713;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_SQLITE_PREPARE: i64 = 2714;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_SQLITE_OPEN: i64 = 2715;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_SQLITE_BEGIN: i64 = 2716;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_SQLITE_MESSAGE: i64 = 2717;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_READ: i64 = 2718;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_ENTER: i64 = 2719;
#[cfg(feature = "scoped-alloc-spike")]
pub const ALLOCATOR_RESTORE: i64 = 2720;

#[cfg(feature = "scoped-alloc-spike")]
pub const fn allocator_sqlite_handle(code: i64) -> bool {
    matches!(
        code,
        ALLOCATOR_SQLITE_PREPARE | ALLOCATOR_SQLITE_OPEN | ALLOCATOR_SQLITE_BEGIN
    )
}

pub const fn allocator_bytes_slice(op: i64) -> bool {
    #[cfg(feature = "scoped-alloc-spike")]
    if op == ALLOCATOR_BUFFER_SLICE {
        return true;
    }
    op == ALLOCATOR_BYTES_SLICE
}

pub const fn allocator_text_slice(op: i64) -> bool {
    #[cfg(feature = "scoped-alloc-spike")]
    if op == ALLOCATOR_STRING_SLICE {
        return true;
    }
    op == ALLOCATOR_TEXT_SLICE
}

/// Selected bracket slices share the five-argument bounds representation.
pub const fn allocator_slice(op: i64) -> bool {
    matches!(op, ALLOCATOR_LIST_SLICE | ALLOCATOR_CLIST_SLICE)
        || allocator_text_slice(op)
        || allocator_bytes_slice(op)
}

pub const fn allocator_clist(op: i64) -> bool {
    #[cfg(feature = "scoped-alloc-spike")]
    if op == ALLOCATOR_CLIST_NEW {
        return true;
    }
    op == ALLOCATOR_CLIST_SLICE
}

pub const fn allocator_snapshot(op: i64) -> bool {
    #[cfg(feature = "scoped-alloc-spike")]
    if op == ALLOCATOR_INTO_KEYS {
        return true;
    }
    op == ALLOCATOR_INTO_VALUES
}
/// Handle, borrowed field (reference or view), allocator reference, optional hook error cell.
/// Both the render buffer and any non-inline temporary text use this handle.
pub const ALLOCATOR_FIELD_REPR: i64 = 682;
pub const ALLOCATOR_SQLITE_TEXT: i64 = 685;
pub const RESERVED_ROW: i64 = 686;
// Nonnegative modes transfer a field at that declaration index.
pub const SQLITE_ROW_TEXT: i64 = 687;
pub const SQLITE_ROW_BYTES: i64 = 688;
pub const ROW_RESERVE: i64 = -4;
pub const ROW_BEGIN: i64 = -1;
pub const ROW_PUBLISH: i64 = -2;
pub const ROW_ABORT: i64 = -3;

pub const SET_INSERT: i64 = 689;
/// `set.pop()`: exclusive set -> Option[owned member].
pub const SET_POP: i64 = 690;
/// `list.capacity()`: list -> rows storable without reallocating.
pub const LIST_CAPACITY: i64 = 691;
/// std's `list.__push_within(value)`: append to a list with a free reserved
/// row; a full list traps rather than growing.
pub const LIST_PUSH_WITHIN: i64 = 692;
/// std's `set.__insert_within(member)` / `dict.__insert_within(key, value)`:
/// insert into reserved rows and buckets without reservation -> whether the
/// key was new; a full table traps rather than growing.
pub const HASH_INSERT_WITHIN: i64 = 693;
pub const DICT_VIEW_GET: i64 = 694;
pub const DICT_VIEW_BORROW: i64 = 695;
pub const DICT_VIEW_CONTAINS: i64 = 696;
/// Move a value from the current row of a consumed dictionary.
pub const DICT_ITER_VALUE: i64 = 697;
pub const SET_IS_SUBSET: i64 = 62;
pub const SET_IS_SUPERSET: i64 = 63;
pub const SET_IS_DISJOINT: i64 = 64;
pub const SET_UNION: i64 = 65;
pub const SET_INTERSECTION: i64 = 66;
pub const SET_DIFFERENCE: i64 = 67;
pub const SET_SYMMETRIC_DIFFERENCE: i64 = 68;
pub const KEY_VIEW_UNION: i64 = 580;
pub const KEY_VIEW_INTERSECTION: i64 = 581;
pub const KEY_VIEW_DIFFERENCE: i64 = 582;
pub const KEY_VIEW_SYMMETRIC_DIFFERENCE: i64 = 583;
pub const KEY_VIEW_EQUAL: i64 = 584;
pub const KEY_VIEW_TO_SET: i64 = 585;
/// Slice syntax, `xs[start:stop:step]`: list, text, byte and column slices.
pub const LIST_SLICE: i64 = 590;
pub const TEXT_SLICE: i64 = 591;
pub const BYTES_SLICE: i64 = 283;
/// Linear reverse search over two arbitrary byte views.
pub const BYTES_RFIND: i64 = 284;
/// std's `FixedBytes.push`: exclusive storage, byte, limit -> whether the
/// byte fit below the limit. Generated code calls `plenty_bytes_push_within`.
pub const BYTES_PUSH_WITHIN: i64 = 285;
/// The first byte satisfying a compiler-generated literal predicate.
pub const BYTES_FIND_TABLE: i64 = 286;
/// Create an independent empty buffer with the source buffer’s storage policy.
pub const BYTES_EMPTY_LIKE: i64 = 287;
pub const CLIST_SLICE: i64 = 532;
/// Bits of a slice's flags operand: which bounds the source wrote. An omitted
/// bound's default depends on the step's sign, so no bound value can stand
/// for it.
pub const SLICE_START: i64 = 1;
pub const SLICE_STOP: i64 = 2;
/// Both bounds present, in bytes of a UTF-8 text view.
pub const SLICE_UTF8_BYTES: i64 = 4;
/// `&substr` views of text (issue #595). A view is the address of its first
/// byte and its byte count.
pub const TEXT_VIEW_SUBVIEW: i64 = 592;
pub const TEXT_VIEW_OF_STR: i64 = 593;
pub const TEXT_VIEW_LEN: i64 = 594;
/// Operands: two texts or views, then bit 0 (first) and bit 1 (second) set
/// for each `str` operand. The result is -1, 0, or 1.
pub const TEXT_VIEW_COMPARE: i64 = 595;
pub const TEXT_VIEW_SCALAR: i64 = 596;
pub const TEXT_VIEW_SCALAR_BEFORE: i64 = 597;
pub const TEXT_VIEW_INDEX: i64 = 598;
pub const TEXT_VIEW_COPY: i64 = 599;
/// Operands: the view, the needle, and the mode shifted left once, with bit 0
/// set for a `str` needle. Modes are `TEXT_SEARCH_*`.
pub const TEXT_VIEW_SEARCH: i64 = 600;
pub const TEXT_SEARCH_STARTS: i64 = 0;
pub const TEXT_SEARCH_ENDS: i64 = 1;
pub const TEXT_SEARCH_FIND: i64 = 2;
pub const TEXT_SEARCH_CONTAINS: i64 = 3;
/// `dict.get_or_insert`: the dictionary reference, the owned key and the
/// owned default (issue #748).
pub const DICT_GET_OR_INSERT: i64 = 601;
/// The high word of a `DICT_GET_OR_INSERT` result whose key was present. An
/// `Ok` word's high word is otherwise 0 and an `Err` word's is odd. On a hit
/// the caller still owns the copyable operands; on a miss the table owns them
/// (issue #762).
pub const GET_OR_INSERT_HIT: i64 = 2;
/// `dict[str, V].get_or_insert_bytes`: the dictionary reference, a `&[u8]`
/// view of the key's bytes and the owned default (issue #949). An `Ok` word
/// is `DICT_GET_OR_INSERT`'s, with the same hit flag; on a hit the caller
/// still owns the default, affine or not.
pub const DICT_GET_OR_INSERT_BYTES: i64 = 607;
/// Private lazy insertion: probe into a four-word stack state, read a hit,
/// then finish a miss using its retained hash and vacant bucket.
pub const DICT_LAZY_PROBE: i64 = 608;
pub const DICT_LAZY_HIT: i64 = 609;
pub const DICT_LAZY_FINISH: i64 = 612;
/// `list.insert(index, element)`: the list, the index and the owned element
/// (issue #798).
pub const LIST_INSERT: i64 = 602;
/// High word distinct from Ok (zero) and Err (odd). The caller still owns
/// the operand and builds IndexError.OutOfRange from it.
pub const LIST_INSERT_OUT_OF_RANGE: i64 = 2;
/// Borrowed list[str] to a private packed C pointer table and string owner.
pub const C_STRINGS: i64 = 603;
/// Checked text view, ASCII byte set, membership flag -> scalar position or -1.
pub const TEXT_VIEW_FIND_IN: i64 = 604;
pub const TEXT_VIEW_ASCII_EQUAL_FOLDED: i64 = 605;
/// Free a `BoxedOnceCallable` whose adapter has moved its content out.
pub const ADAPTED_BOX_TAKE: i64 = 139;
/// `list.get_ref` and `list.get_mut`: the list reference and the index ->
/// the element row's address, or Nothing (issue #869).
pub const LIST_GET_REF: i64 = 606;
/// An existing text builtin executed on checked UTF-8 range operands. The
/// original opcode still defines its result metadata, errors and native arity.
pub const TEXT_RANGE_BASE: i64 = 1000;
/// A checked text range operation with a leading allocator handle.
#[cfg(feature = "scoped-alloc-spike")]
pub const SCOPED_TEXT_BASE: i64 = 2000;

/// Initialized prefix of the three input slots preceding the result.
/// Box and allocator calls can omit trailing stores to unused slots.
/// Other entries keep all three words, padding absent arguments with zero.
#[inline(always)]
pub const fn fixed_operand_count(op: i64) -> usize {
    match op {
        121 | ALLOCATOR_SYSTEM => 0,
        119 | 120 | 137 | ADAPTED_BOX_TAKE | ALLOCATOR_SHARE | ALLOCATOR_RELEASE => 1,
        128 | ALLOCATOR_LIST | ALLOCATOR_BOX | ALLOCATOR_DICT_SET => 2,
        #[cfg(feature = "scoped-alloc-spike")]
        ALLOCATOR_READ => 0,
        #[cfg(feature = "scoped-alloc-spike")]
        ALLOCATOR_SQLITE_MESSAGE | ALLOCATOR_ENTER | ALLOCATOR_RESTORE => 1,
        #[cfg(feature = "scoped-alloc-spike")]
        ALLOCATOR_BYTE_VIEW_TEXT => 2,
        _ => 3,
    }
}

/// Operands after the three fixed input words of `plenty_op_<N>` calls.
/// The result occupies word 3; only actual fourth/fifth inputs initialize
/// words 4/5. Keep this contract shared: codegen checks its emitted arity,
/// and the runtime uses it before reading either scratch word.
///
/// Operations absent from this list take at most three inputs. This is
/// native ABI arity, including hidden operands such as a column field index.
#[inline(always)]
pub const fn scratch_operand_count(op: i64) -> usize {
    if op >= TEXT_RANGE_BASE && op <= TEXT_RANGE_BASE + 640 {
        return scratch_operand_count(op - TEXT_RANGE_BASE);
    }
    match op {
        #[cfg(feature = "scoped-alloc-spike")]
        // slice, replace and UTF-8 byte ranges take three ordinary inputs.
        n if n >= SCOPED_TEXT_BASE && matches!(n - SCOPED_TEXT_BASE, 46 | 47 | 363) => 1,
        #[cfg(feature = "scoped-alloc-spike")]
        ALLOCATOR_LIST_RANGE | ALLOCATOR_SQLITE_OPEN => 1,
        // Float formatting; datagram receive.
        281 | 417 => 2,
        DICT_LAZY_FINISH | ALLOCATOR_BLOCK | ALLOCATOR_REGISTER | ALLOCATOR_TEXT_REPLACE | ALLOCATOR_FIELD_REPR => 1,
        // Slices: receiver, start, stop, step and the bound flags.
        LIST_SLICE | TEXT_SLICE | BYTES_SLICE | CLIST_SLICE => 2,
        n if allocator_slice(n) => 2,
        // A text view's source, start, stop and the bound flags.
        TEXT_VIEW_SUBVIEW | TEXT_VIEW_OF_STR => 1,
        // Child spawn: separate redirected files and explicit inherited files.
        197 | 503 => 2,
        // File input, fill and copy_within.
        188 | 237 | 282 | 425
        // AEAD and HKDF.
        | 308..=311 | 315
        // Key signing and RSA verification.
        | 345 | 346
        // Readiness and selectors.
        | 419 | 421 | 422
        // TLS buffer transfers and details; primitive column assignment.
        | 477 | 478 | 490..=492 | 527 | 684 => 1,
        _ => 0,
    }
}
