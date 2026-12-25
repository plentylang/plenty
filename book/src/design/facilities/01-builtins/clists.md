# Columnar lists

`clist[T]` stores each field of `T` in a contiguous column of native-width
values. Choose it for repeated scans of a few fields in many rows. Ordinary
`list[T]` remains useful for general objects and whole-record access.

`T` must be a fully defined, nonempty class containing only `bool`, signed or
unsigned 8/16/32/64-bit integers, `f32`, or `f64`. Custom destructors and fallible
initializers are rejected. Strings, nested classes, enums, nullable fields,
collections and references are not supported. Creating a clist or copying or
removing a row requires access to every field; field selection respects module privacy.

## Construction and mutation

| Operation | Result and behavior |
| --- | --- |
| `clist[T]()` or `clist[T].new()` | Empty owner, without allocating |
| `clist[T].with_capacity(n)` | `Result[clist[T], AllocError]` |
| `len(items)` or `items.len()` | Live row count as `i64` |
| `items.capacity()` | Row capacity as `i64` |
| `items.reserve(additional)` | `Result[(), AllocError]`; capacity for `len(items) + additional` rows |
| `items.append(row)` | `Result[(), AppendError[T]]`; moves the row |
| `items.remove(i)` | Allocation-free `Option[T]`; takes the row and preserves remaining order |
| `items.clear()` | `()`; empties the owner without releasing its capacity |
| `items[i].field` | Checked scalar read; negative indices count from the end |
| `items[i].field = value` | Checked scalar replacement |
| `items[i].field += value` | Numeric augmented assignment; evaluates the index once |
| `items.copy_row(i)` | Allocation-free `Option[T]`, independent of subsequent writes |
| `items[a:b:c]` | `Result[clist[T], AllocError]`; a [slice](../../language/04-expressions/slices.md) copying the selected rows; `items[:]?` duplicates the owner |
| [`items[start:stop:step]?` inside `with use(&out):`](../../stdlib/alloc.md#copy-a-columnar-list-slice) | `Result[clist[T], AllocError]`; copies the selected rows into the output allocator, even for an empty result |
| `items.column(T.field)` | Local, one-shot `Iter[FieldType]` borrowing the owner |

Capacity growth allocates replacement storage, copies each column, and publishes
the new storage only after success. Failure preserves length, capacity and all
existing values. Negative or overflowing capacity requests return
`AllocError.CapacityOverflow`. Capacity may exceed the requested size.

`AppendError.OutOfMemory(row)` and `AppendError.CapacityOverflow(row)` preserve
the complete submitted row for retry. Successful append moves its scalar fields
into the columns without rerunning an initializer. An append within reserved
capacity allocates nothing. The empty owner and all live rows are cleaned up on
every ordinary exit; moving a clist transfers its storage.

Field replacement evaluates the RHS before its indices, following ordinary
assignment. Enclosing owner indices precede the row index, and each is evaluated
once. Augmented assignment evaluates these indices, reads its current value,
then evaluates the RHS under a shared owner loan before writing. Out-of-bounds
indices trap at the source position; `copy_row` and `remove` return `Nothing` instead.

`remove` accepts an `i64` index; negative indices count from the end. An invalid
index leaves the owner unchanged. The returned row is an independent ordinary
`T`, assembled without rerunning its initializer. Removal shifts later rows
left in every column. `clear` makes all columns empty. Both require mutable
access, allocate nothing, and retain capacity for later appends. Neither changes
the owner pointer or column starts. Removing a row requires access to every
field, just like `copy_row`; clearing does not expose any field.

A slice reserves exactly the selected row count, then copies each column; a
step-1 slice copies each column as one block. It reads every field, so it needs
the same access as `copy_row`, and the receiver must be a named clist.

## Column iteration and ownership

`T.field` is a compile-time selector accepted only by `column`. It is not a
string lookup or a general reflection value. Each column plan borrows the entire
clist until consumed. While that loan is live, reserve, append, remove, clear, field writes,
movement and destruction of the owner are rejected. Several shared column plans
can be zipped together. Their lengths and row order agree.

Columns yield **scalar values**, not `&Field` references. The source remains
borrowed, but each element is loaded directly from its native-width buffer.
Ordinary Plenty references address tagged value slots; treating packed bytes as
those slots would be invalid. Use scalar callback parameters with existing
`map`, `filter`, `fold`, `zip` and other [local pipeline operations](../../language/09-iteration/06-pipelines.md).
For read-only multi-field queries, [zip the selected columns](../../../tutorial/special-purpose/columnar-lists/index.md#filter-and-aggregate-two-fields).
Use [indexed field writes](../../../tutorial/special-purpose/columnar-lists/index.md#update-positions-from-velocities)
for updates. Recreate a column plan for a second traversal. Plans cannot escape into stored
values or suspended generators.
Column iteration is currently rejected inside generator functions, even if the
scan would finish before a `yield`.

`items[i]`, `&items[i]`, packed field references and direct row-method calls are
unsupported: there is no contiguous `T` at that row position. `copy_row` creates
an ordinary owned `T` on which methods can run; writes to that copy do not write
back. Whole-clist `copy`, mutable column views and general
row iteration are not part of this initial interface. Equality compares row
values; formatting reports `clist(len=N)` without materializing rows.

## Layout and cost

The current implementation uses one allocation for an owner header and all
columns. Every column contains tightly packed elements (`bool` uses one byte).
Capacity rounding aligns column starts; this is an internal layout, not an
Arrow, Parquet, C ABI or serialization contract. Growth copies all columns,
and can temporarily hold both old and new allocations.

Ordered removal moves `(len - normalized_index - 1)` values in each column,
so its cost grows with the number of following rows and the total native row
width. Removing the last row only gathers that row. Repeated removal near the
front can be quadratic; this is not a bulk filtering operation. `clear` takes
constant time because all fields are primitives with no destructors. It does
not erase old bytes, shrink storage, or allocate; subsequent appends overwrite
the newly live rows. Neither operation uses tombstones.

Zipping two unadapted columns uses one shared cursor and the shorter remaining
length, with both column addresses prepared before the loop (issue #888).
This also applies to named column plans and columns already advanced with
`next`. Columns from different owners need not have equal lengths. The source
loans remain live; no row or per-item `Option` is materialized. Adapters before
`zip`, nested pairs, and plans currently lent through `&mut Iter` use the general
left-first pull protocol, preserving callback effects and resumable state.

Column loops load the pointer and length before iteration. Checked arithmetic and floating-point rules are
unchanged. Indexed field reads and writes use checked native-width loads and
stores. `copy_row` checks its index once, then gathers the known fields directly
into fresh ordinary row storage without runtime schema dispatch. Each access
observes the current owner, so growth and mutation between accesses are safe.

A `for` or `while` loop over `rows[i].field` reads the row count
and each accessed field's column address once, before the loop, and one bounds
check covers every field of the same row in an iteration (issue #759). The loop
keeps those values only when nothing in it can resize or replace the clist:
the same rule as [list loops](../../toolchain/02-architecture/collections.md),
so an `append`, `reserve`, `remove`, `clear`, or call that receives the clist
mutably makes each access read the header again. In a loop nest the reads move
before the outermost enclosing loop that meets the same rule and follows the
clist's binding, and sibling inner loops share them (issue #943). A row count
that is the inner loop's `range(len(rows))` stop stays before that loop.
Whole-row workloads can still cost more than ordinary lists: gathering separated
fields and moving the reconstructed object have costs of their own. The
[access measurements](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/indexed-access.md)
compare these paths with the initial implementation.

## Automatic SIMD counts

With the default optimized profile, an integer column of up to 32 bits (`i8`,
`u8`, `i16`, `u16`, `i32` or `u32`) followed by one `filter` and `count()` uses
SIMD when the predicate compares its borrowed argument
against a constant or immutable by-value capture of the same type
(`==`, `!=`, `<`, `<=`, `>`, `>=`). Either operand order is recognized. The
predicate may also join two such comparisons with `and`, for example
`*x >= low and *x < high`. Captured bounds may be runtime values; the closure
retains its own snapshot. This bounded pattern accepts at most two captures,
both of the column's scalar type. Named functions and closures are recognized.
For example:
`items.column(T.score).filter(def(x: &i32) -> bool: *x > 5i32).count()`.
The ordinary scalar program remains valid with `--fast-compile`.

The compiler proves this small pattern from the checked operations; it requires
no user annotation, temporary collection, allocation, aligned column start or
lane-count bookkeeping. A 128-bit vector holds 16 rows of an 8-bit column, 8 of
a 16-bit column or 4 of a 32-bit column, so narrower fields scan proportionally
more rows per instruction. Full groups use unaligned-safe vector loads; the
scalar loop handles the last rows, at most one vector's worth. Unsigned columns
use signed vector comparisons after flipping the sign bit of both operands.
Lane counters are as wide as the column and are added into 64-bit totals before
they can wrap (every 255 vectors for 8-bit lanes, 65,535 for 16-bit lanes), so
counts are exact for any column length.
The generated instructions use the existing x86-64 SSE2 baseline, so this slice
needs neither a newer CPU nor runtime feature dispatch.

Borrowed or mutable captures, `or`, more than two comparisons, checked arithmetic
in predicates, additional adapters, other scalar types and other terminals
retain scalar execution. Only total comparisons qualify: eagerly combining their
SIMD masks cannot introduce effects or traps from a skipped `and` operand.
Side effects, traps and
floating-point order are unchanged. This is a bounded optimization, not general
auto-vectorization; parallel scans remain unimplemented. See the
[list and view pipelines](../../language/09-iteration/06-pipelines.md#automatic-simd)
that also use SIMD, and the
[validation and measurements](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/simd-counts.md).

See the [tutorial](../../../tutorial/special-purpose/columnar-lists/index.md) and the
[design rationale and measurements](../../../proposals/columnar-list.md).
