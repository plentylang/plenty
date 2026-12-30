# Value representations

Classes, tuples, and enum payloads keep fields inline in their owner's storage.
Native slots contain ordinary value bits plus any required inline payload bytes.
Moves and copies relocate private addresses into the destination; addresses never
extend the lifetime of departed frames. Immutable metadata describes field layout,
ownership, relocation, equality, and formatting. Concrete layout facts are cached.

Fixed arrays add homogeneous descriptor traversal: an element descriptor and
constant count/stride describe their headerless payload. Primitive strides use
native widths; a nested array's stride is its exact logical payload width,
separate from the outer ABI's 16-byte storage reservation. Copying and clearing
packed nested arrays use that exact byte count; scalar runtime fields decode
only their declared width. Zero-width arrays retain their declared count during
traversal, even though they reserve no payload bytes.
See [arrays](../../language/03-types/arrays.md).

## Class field layout

Class records preserve declaration order. A class with `__del__` reserves a
16-byte state word first. Each subsequent offset rounds up to the field's
alignment.

| Field representation | Size | Alignment |
| --- | --- | --- |
| Scalar, including a scalar-backed wrapper or atomic | Native width of 1, 2, 4 or 8 bytes | Same as width |
| Flat record, array or static collection store | Inline reservation | 16 bytes |
| Other field | 16-byte slot plus inline payload | 16 bytes |

The record rounds up to a multiple of 16 bytes. For example, without a
destructor, `u8, u64, u8` starts at offsets 0, 8 and 16 and reserves 32 bytes.
Grouping the two bytes first gives offsets 0, 1 and 8 and reserves 16 bytes.
An ordinary list row adds a 16-byte value slot to either record. Tuples and
multi-field enum variants use full slots for scalar fields.

Runtime traversal computes byte offsets as it visits fields, without an
offset table. Hashing, equality, ordering, formatting, copying, relocation
and cleanup use the same walk. On copy failure the runtime revisits completed
fields in reverse order. A queued destruction can resume the walk after a
heap child finishes.

A non-view class with exactly one field and no `__del__` shares that field's
slot and bytes. It has no separate record or internal address. Construction,
reads, moves, copies and releases use the field's own operations.
`Wrap(file)` costs nothing beyond `file`. Its runtime descriptor
carries the field's layout under the class's name, so formatting still prints
`Wrap(x=1)` and columnar lists still see one column. A one-field class with
`__del__` needs the cleanup state word and keeps the record layout, as do
classes with two or more fields. The
[flat class layout proposal](https://github.com/plentylang/completed-proposals/blob/main/flat-class-layout.md) records
why the record holds an address and the layout contract C interop depends on.

Compiler-known numeric wrappers have a narrower native convention:
`Quantity` and [`Bounded`](../../language/03-types/bounded.md) locals and call
arguments use their storage scalar, while ordinary user classes retain their
class ABI. Packing into runtime slots still uses the usual tagged slot layout.
Their compiler-known `.get()` reads the field directly while retaining the
shared receiver loan, so borrowing an owned local for extraction needs no
addressable stack slot.

A field whose type is a class with a record (after looking through one-field
wrappers) is stored *flat* when its owner is a class record, a tuple, or an
enum variant with two or more fields: its record bytes sit at a fixed offset
in the owner's record, with no slot word of its own. Reading, borrowing,
matching or writing `owner.inner.x` adds constant offsets to the owner's record
address; moving the owner copies its bytes with no address fixes for flat
fields, so a tuple or variant of such classes moves as plain bytes. An
all-zero flat record is an empty field, so moving a field out zeroes its bytes
and releasing an empty field does nothing. The rule has these exceptions, which
keep the slot word followed by the record:

- top-level class values (locals, list elements, captures), because
  runtime operations and sum payloads receive one 128-bit value;
- a protocol box (`Box[P](value)`) of a class, whose adapters receive the
  content slot without its type. A plain `Box[T]` of such a class stores the
  record flat right after the box's header (issue #814);
- the payload of a single-field variant, such as `Some(point)` or
  `Ok(point)`, which is that one 128-bit value with the sum's tags stacked in
  its high word: the record follows it, and moving the sum fixes only that
  one address, as moving a bare class value does;
- field-less classes without `__del__`, which have no record bytes to place.

A reference to a class value names the 16 bytes before its record whether or
not a slot word is stored there: readers use `address + 16` without loading
the word, writers copy the record bytes, and writing an empty value zeroes
them. A `__del__` hook receives such a reference and must not read the word.
The runtime release walk clears a finished flat record so a resumed walk skips
it.

A read through any other reference loads only the words its type uses: a
scalar loads its declared width, and a one-word value, such as a text, list or
byte storage owner, loads only the slot's low word, even under a sum tag
projection (issue #844).

Compiled code avoids the runtime walk when the type makes it unnecessary. A
payload with no internal addresses, such as a range, a flat record, or a closure
environment without inline captures, is copied as plain bytes; a sum whose
payloads are all such is copied by testing its tag. An all-zero value is an empty
ownership slot, such as a moved-from local, and its release makes no runtime
call. These paths keep high-frequency helpers, such as error mappers called per
byte, out of runtime operation calls.

Record copies and clears of up to 192 bytes are emitted inline as 16-byte
vector loads and stores rather than `memmove` and `memset` calls. A local moved
straight into a call argument, with only operand pushes between the move and
the call, is passed at its own address instead of a fresh copy: the callee
copies its arguments on entry, so the caller's storage is not read again.
Inlined constructors, generator producers and portable SIMD operations keep
argument addresses, so moves into them still copy.

A class with a record also stores a cleanup and move plan in its runtime
descriptor:

- **Owned string offsets:** Lists the word offsets of owned strings (including inside flat class fields) and flags whether strings are the only managed fields (no `__del__` at any depth). When true, release visits only those offsets instead of walking every field (ordinary leaves free in place; selected-storage leaves finish their provider callback before the next field).
- **Internal-address flag:** Records whether the record's bytes hold any address into themselves. Records without internal addresses move without relocation (only the owner word changes). Flat array and slot-store fields without internal addresses (such as `ByteBlock`'s array) need no address repair; when an array itself is a variant payload, only its logical bytes move, while enclosing records include padding.
- **Destructor-only cleanup:** Moving a record with `__del__` moves its armed state without running the destructor. If every field is unmanaged, release checks the armed flag and runs the destructor (observers still drop their count first). Partially initialized records with managed fields still release those fields even when `__del__` is disarmed.

The descriptor of a class or enum with
[`__cmp__`](../../language/04-expressions/operators.md#equality-ordering-and-hashing)
holds the address of a generated adapter in its `compare` slot. The adapter
passes two borrowed values to the hook and returns the sign of its answer. The
runtime calls it for natural sorts, tuple components and the equality of
containing values; an operator applied to the type itself calls the hook
directly. A type without the hook has a null slot.

References use two native words: an address and packed inline-sum tag-offset
information. They point into typed local, frame, field, or collection storage;
source loans determine when those locations remain usable. Function values are
code addresses without capture environments. Returned-reference analysis caches
precise field-origin summaries when available and otherwise uses conservative
owner projections. For a direct shared view result, the checker records
a second source only if the body can return either shared view. An iterative
worklist checks forward declarations before finalizing their callers.
The result loan keeps both argument loans live through reborrows.

Scalar references read and write only the scalar's declared bytes, whether they
address a packed list element, a local slot, or a projected enum payload. Slot
padding is not part of the scalar value; runtime equality, hashing and formatting
ignore it. Projected writes leave ancestor tags unchanged. A read of an `f32`
or `f64`, or of a quantity over one, loads the float type directly rather than
an integer word and a bitcast (issue #812).

Generator resumption reserves space for the complete inline yield layout after
the runtime result word. The shared runtime-call scratch area grows for larger
records and nested payloads; yielding a record does not impose a fixed-size limit.

## Lists

Dense lists pack primitive numeric and boolean elements into 1-, 2-, 4- or
8-byte rows with natural alignment. Other rows contain a 16-byte value slot
and its inline payload, with no unused dictionary value slot. The runtime
keeps a 16-byte-aligned buffer, rounding allocation sizes up to whole words;
its exposed length counts initialized bytes. Borrowed scalar indexing uses
the concrete element width to calculate row counts and addresses. General
borrowed iteration obtains the runtime row stride. Native `strided` FFI views
use that same stride, and signed reads extend their declared bytes without a
post-call repair pass. [List storage costs](../../facilities/01-builtins/lists.md#storage-costs)
describe the remaining space used by sum and record elements.

## Static slot stores

`__Slots[T, const N: i64]`, the std-only storage of
[`StaticList[T, N]`](../../stdlib/alloc.md#static-lists) and of the
[static sets, dictionaries and byte buffers](../../stdlib/alloc.md#static-sets-dictionaries-and-byte-buffers), is an inline
aggregate described by the array descriptor with a row count. It holds a
16-byte header whose low word counts live rows, then `N` rows laid out as a
list's: primitive numeric and boolean elements at their native width, other
elements as a 16-byte value word followed by the inline payload. Construction
zeroes the whole store. The count alone marks which rows are live, so the
store needs no initialized-ness flags; every runtime walk (drop, copy,
relocation, equality, printing) reads the count and visits only live rows.

Because rows match a list's, `&s[:]` is a slice view of `(store + 16, count)`
and reuses view indexing, iteration and sorting. `SlotsGrow` checks the
count against `N`, writes the value into the next row (the value word and, for
a record or tuple, the inline payload the word addresses) and increments the
count; `SlotsShrink` decrements it, moves the last row's value out and zeroes
its value word, leaving stale payload bytes that no walk reads. Both are
inline code with no runtime call. Moving a store is a copy of all its bytes
plus relocation of the addresses in live rows; there is no per-element
destructor work. A row whose element has an inline payload keeps a value word
addressing that payload, so moving rows within a store (swap, sort, reverse,
shuffle) also repairs that address, and a store of such elements is never
moved as a flat record.

## Strings

A `str` is one 64-bit word. Heap and literal pointers address a 32-byte prefix:
a 16-byte managed header, byte length, and scalar count, followed by UTF-8 bytes
without a terminator. Long selected text has its owning block immediately before
that prefix; its word and header offsets are identical to ordinary text. Literal storage is immortal and eight-byte aligned.

A set low bit marks an inline string. Its low byte stores `length << 1 | 1`;
the remaining seven bytes store UTF-8. These values own no heap allocation and
retain/release ignores them. Byte equality, hashing, and printing handle both
representations identically. Source-visible text behavior belongs in
[text operations](../../facilities/01-builtins/text.md).

A [`&strview`](../../language/04-expressions/slices.md#substring-views) is two
words, like a `&[u8]`: the address of its first UTF-8 byte and its byte count.
It has no prefix, so it is not a `&str`. A view of an inline string addresses
the bytes in the borrowed string's slot, which its loan keeps in place.

## Standard sums

`Option` and `Result` use a 128-bit value: a 64-bit terminal payload and a 64-bit
path of binary tags, outermost first. Nested sums add bits without boxing, bounded
by the 64-level type limit. The payload is scalar bits, an owned heap handle, or
a private address of inline data. No numeric sentinel or null pointer is reserved
as a source value. `LoadError` uses three terminal tag bits for seven variants.

Scalar/pointer sums use 16-byte addressable slots. Inline payload bytes follow the
value word; slots grow only when the payload requires it. Native results use
caller-owned storage, and relocation preserves sum tags. Runtime aggregate helpers
receive aligned slot pointers instead of relying on a C `u128` calling convention.
A one-word operand is stored as its word and a zero word, so no two-word zero
stays live across the call (issue #757).
These layouts are private and are not the public FFI ABI.

## Ranges

Ranges contain 32 bytes of bounds, step, and length. Stored ranges use 48-byte
slots: ordinary value storage plus inline range data. Collection relocation and
frame/result moves repair embedded addresses. Range creation and return need no
separate owner allocation; see [ranges](../../facilities/01-builtins/ranges.md).

## Borrowed class records

[View classes](../../language/05-ownership/view-classes.md) retain the private
inline class ABI. Even a one-field view class keeps a record, so an enclosing
`Option` or `Result` stores its tag outside the complete borrowed descriptor.
Borrowed fields do not retain or release their referents. Ordinary owned fields
keep normal relocation and cleanup; a view class itself has no lifecycle hook.
