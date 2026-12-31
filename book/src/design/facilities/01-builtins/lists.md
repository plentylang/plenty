# Lists

Lists use the [common collection rules](collections.md). Growth through
`append`, `insert`, `reserve`, and `extend` is recoverable; indexed replacement allocates
nothing and traps on a missing index. Lists have no `*` repetition; a
comprehension such as `[0.0 for _ in range(count)]?` builds repeated elements.

To select storage at construction without changing how you append, see [Choose storage for a task](../../stdlib/alloc.md#choose-storage-for-a-task).

In loops that cannot resize, replace, or move a named list, the compiler hoists
header reads and omits provably redundant bounds checks while preserving trap
behavior; see
[loop header caching and bounds-check elimination](../../toolchain/02-architecture/collections.md#loop-header-caching-and-bounds-check-elimination).

## Storage costs

Scalar lists store elements at their declared widths: one byte for `bool`, `i8`
and `u8`; two for `i16` and `u16`; four for `i32`, `u32` and `f32`; eight for
`i64`, `u64` and `f64`. Thus 128 live `u8` elements occupy 128 bytes of row
storage, and 128 `i64` elements occupy 1,024 bytes. The allocation also includes
a fixed owner, spare capacity from growth, and rounding to 16-byte allocation
units. `reserve` counts elements, not bytes.

`items.len()` is the same as `len(items)`. `items.capacity()` returns how many
elements the list can hold before its next reallocation, counting held
elements: `0` for an empty literal, and at least `len(items) + additional`
after a successful `items.reserve(additional)`. Growth may round it up. Both
are `i64`, allocate nothing, and let lists satisfy
[protocols](../../language/07-generics/protocols.md#builtin-collections).

Other elements use one 16-byte value slot plus any inline payload. Lists
reserve no dictionary value slot. Scalar-only `Option` and `Result` elements
take just the value slot.

Class records store scalar fields in declaration order with their native
widths and alignment. For a class with three `bool` fields and no destructor,
the record rounds up to 16 bytes. The value slot brings the row to 32 bytes.

Tuples and multi-field enum variants use 16-byte slots for scalar fields.
An enum with one empty variant and one variant containing three `bool`
fields takes 64 bytes per row.

These layouts provide no FFI guarantee. Element references follow the
usual borrowing rules, including for packed scalar elements.
See [class field layout](../../toolchain/02-architecture/values.md#class-field-layout).

## Lookup and removal

| Operation | Result | Behavior |
| --- | --- | --- |
| `items.get(index: i64)` | `Option[T]` | Observe an element; `Nothing` outside the list |
| `items.get_ref(index: i64)` | `Option[&T]` | Lend an element; `Nothing` outside the list |
| `items.get_mut(index: i64)` | `Option[&mut T]` | Lend an element exclusively; `Nothing` outside the list |
| `items.pop()` | `Option[T]` | Remove and own the last element |
| `items.pop(index: i64)` | `Option[T]` | Remove and own the selected element |
| `items.count(value)` | `i64` | Number of equal elements |
| `items.find(value)` / `items.rfind(value)` | `Option[i64]` | First/last matching position |

Indices can be references; negatives count from the end. `get`, `get_ref`,
`get_mut`, and `pop` handle extreme `i64` indices safely. None allocates; a
missing `pop` leaves the list unchanged. `pop` requires exclusive access, preserves remaining order and capacity,
and supports all list element types. Last-element removal touches no surviving
rows and is constant-time in the list length, including for inline elements.
Other positions shift and repair only subsequent rows. Extracted inline payloads
are copied into the caller's own storage before another list mutation or
destruction; the freed capacity can be reused by a later `append`.

`get` observes the list and index once in source order. It supports only
non-affine values, including copyable enums; retained results survive replacement
or destruction of the list. Use `pop` or explicit references for affine elements.
There is no default argument.

`get_ref` and `get_mut` lend the element at `index` in place, for every element
type, or return `Nothing` outside the list instead of trapping as `&items[index]`
and `&mut items[index]` do. They normalize negative indices as indexing does, so
`items.get_mut(-1)` lends the last element. The index is observed before the
receiver is borrowed. The result holds a loan of the whole list until its last
use, shared for `get_ref` and exclusive for `get_mut`, so the list cannot grow,
shrink, or be reassigned meanwhile. `get_mut` requires a mutable binding, a
mutable reference, or a class field reached through one.

Search/count accept exactly the element type, including references, and take
every element type that `in` takes: numbers, `bool`, strings, classes, enums,
tuples, nested lists, and unions of them. They use the element type's `==`,
observe both operands once, allocate nothing, and use IEEE float equality (NaN
never matches; signed zeros do). Numbers, `bool`, and strings use a runtime
scan; other element types compile to a loop specialized for the element type,
the one a [slice view](../../language/04-expressions/slices.md#operations-on-views)
uses. Optional bounds and throwing `index` are unsupported; search part of a
list through a view, `(&items[a:b]).find(value)`, which counts positions within
the view.

## Insertion

`items.insert(index: i64, value: T) -> Result[(), AllocError | IndexError[T]]`
places `value` before the element at `index` and shifts later elements up one
place. Positions run from `0` to `len(items)` inclusive. Inserting at
`len(items)` appends. Negative indices count from the end, so `-1` inserts
before the last element and `-len(items)` at the front. An empty list accepts
only `0`.

Insertion requires exclusive access. The result must fit the
[type nesting limit](../../language/03-types/recursive-data.md) of 64.
`IndexError[T]`, the error union and `Result` add three levels to `T`,
even when the caller uses `unwrap()` or `?`.

The index, which may be a reference, is evaluated first, then the value.
Both are evaluated before the list is borrowed, so either may read the list.
Both errors leave the list unchanged.

- Outside the accepted range, insertion returns
  `Err(IndexError.OutOfRange(value))` before reserving storage. The caller
  gets the value back. `IndexError[T]` is the same prelude type used by
  [fixed and static lists](../../stdlib/alloc.md#fixed-capacity-lists).
- At a valid position, growth follows `append`. Storage is reserved before
  any element moves, capacity grows geometrically, and a storage failure
  returns an `AllocError` and drops `value`. Reserve first to keep an owned
  value that must survive a storage failure. With spare capacity, insertion
  allocates nothing.

The later elements shift with one memory move, without copying, retaining, or
dropping them; inserting at `len(items)` moves none. Inline payload addresses of
the shifted rows are repaired afterwards, as for `pop(index)`. Insertion is
O(n - index) in time, so repeated insertion at the front is quadratic; a
[deque](../../stdlib/deque.md) adds at either end in amortized constant time.

```plenty
def main() -> Result[(), AllocError | IndexError[str] | IoError]:
    mut steps = ["mix", "bake"]?
    steps.insert(0, "measure")?
    steps.insert(-1, "pour")?
    steps.insert(len(steps), "cool")?
    print(steps)?
    Ok(())
```

```output
["measure", "mix", "pour", "bake", "cool"]
```

## Reordering and extending

`items.reverse() -> ()` requires exclusive access and reorders all element types
without allocation, copying, retaining, or dropping them. Empty and singleton
lists are unchanged; later destruction follows the new order.

`items.swap(i: i64, j: i64) -> ()` exchanges two elements under the same
contract: exclusive access, every element type, and no allocation, copy, retain,
or drop. Negative indices count from the end, and a missing index traps. Both
indices are evaluated before the list is borrowed, so they may read it. Equal
indices leave the list unchanged. `swap` is the way to exchange owned elements,
which cannot be moved out of indexed storage. On a list of numbers or `bool`,
`swap` compiles to inline bounds checks, loads, and stores with no runtime call;
other element types call the runtime once. An exclusive
[slice view](../../language/04-expressions/slices.md#slice-views), `&mut [T]`,
has the same `swap` and `reverse`, with indices counted within the view.

`items.sort() -> ()` orders the elements ascending, in place, without allocating.
It requires exclusive access and one of these element types:

| Element type | Order |
| --- | --- |
| Integers | Numeric |
| `f32`, `f64` | Numeric, with `-0.0` before `0.0` and every NaN after all numbers |
| `str` | By code point; a prefix comes before the longer string |
| Classes and enums with [`__cmp__`](../../language/04-expressions/operators.md#equality-ordering-and-hashing) | The type's own three-way order |
| Tuples of these types | By the first component, then the next where those are equal |

Every other element type, including `bool`, collections, and classes and enums
without `__cmp__`, is a compile-time error. `items.sort(True)` orders descending; an omitted or
`False` argument orders ascending. Sorting moves rows in place in O(n log n)
comparisons and O(log n) stack space with no heap workspace, without copying,
retaining, or dropping elements. It is unstable: elements that `__cmp__` calls
equal may differ in other fields, and end in no promised order. For a stable
result use `sort_stable_by_key`.

The following key sorts accept any element type and
sort in place using the same total order (including signed zero and NaN
placement; for `Timestamp`, use `(t.seconds, t.nanoseconds)`):

| Method | Result | Stability and workspace |
| --- | --- | --- |
| `items.sort_by_key(key, descending=False)` | `()` (or `Result[(), E]`) | Unstable; no heap workspace; O(n log n) comparisons and O(log n) stack |
| `items.sort_stable_by_key(key, descending=False)` | `Result[(), AllocError]` (or `Result[(), AllocError \| E]`) | Stable; checks for already-ordered input in `n - 1` comparisons (no allocation), otherwise reserves one `floor(n / 2)`-row scratch block from system storage before moving rows |
| `items.sort_by_cached_key(key, descending=False)` | `Result[(), AllocError]` (or `Result[(), AllocError \| E]`) | Stable in either direction. Reserves system storage for n key/index pairs, then calls the key once per element in input order |

- **Callback:** A named function, reusable shared-call closure, or anonymous
  function taking `&T` and returning an integer, float, `str`, type with
  `__cmp__`, or tuple of those. One-shot closures, mutable-call closures, reference-valued keys, and
  captures borrowing the sorted list are rejected. The two uncached methods recompute keys
  during comparisons; an inconsistent key yields an unspecified order while keeping
  every element owned once.
- **Fallible keys:** A key returning `Result[K, E]` propagates `E` (even inside
  `unchecked:`). The first key error stops further calls. For
  `sort_by_cached_key`, either a workspace or key error leaves all rows in
  their original positions. The other methods finish safe row
  moves (leaving the list partly reordered with every element owned once) and
  return that error. For `sort_stable_by_key`, workspace allocation runs only
  after an out-of-order pair is found, so `AllocError` leaves the list
  unchanged and never collides with a key error.
- **Selected workspace:** `workspace.sort_stable_by_key(&mut items, key, descending=False)`
  from [`std.alloc`](../../stdlib/alloc.md#select-stable-sort-workspace) places
  the merge scratch in `workspace`. Use `workspace.sort_by_cached_key(&mut items, key, descending=False)`
  to select storage for the key/index pairs. Neither choice affects storage
  used inside the callback.

An exclusive [slice view](../../language/04-expressions/slices.md#operations-on-views),
`&mut [T]`, has `sort`, `sort_by_key`, `sort_stable_by_key` and `sort_by_cached_key` with these
contracts, reordering only the view's elements. Its owner stays exclusively
borrowed, so a key cannot capture the owner either. `sorted` takes a list, not a view;
copy a view with `list(v)?` and sort the copy.

`sorted(items) -> Result[list[T], AllocError]` observes a list and explicitly
copies it before sorting by natural order. `sorted(items, True)` gives a
descending copy. The source survives either result; the element type must
support copying and natural ordering. For key ordering of a copy, use
`mut result = copy(items)?` followed by `result.sort_by_key(key)` or
`result.sort_stable_by_key(key)?`.
User-defined comparison functions and class ordering protocols are unsupported.

`items.extend(other) -> Result[(), AllocError]` consumes a same-typed owned list
on both outcomes. It reserves the entire additional count before transfer.
Only the destination's allocator pays for growth. The source's allocator releases its old list storage; moving a row does not move its nested allocations to the destination's allocator.
Success moves elements in order without cloning; failure preserves destination
contents and drops the source. Sufficient capacity, including empty sources,
needs no allocation. Source references, arbitrary iterables, and self-extension
by moving the destination are rejected. Use `extend(copy(source)?)` to preserve it.

## Slices

[Slice syntax](../../language/04-expressions/slices.md) `items[start:stop:step]?`
copies the selected elements into a new list with Python's clamping, omitted
bounds, and negative steps. It duplicates elements with `copy()` and `Shared`
handles with `share()`, and leaves the source unchanged; element types that
`copy()` rejects are a compile error. A [slice view](../../language/04-expressions/slices.md#operations-on-views)
copies the same way with `list(v)?` or `v[a:b]?`.

`items.slice(start: i64, stop: i64) -> Result[list[T], AllocError]` is the
transfer form for an owned temporary. It takes both
bounds, observes receiver and bounds once in order, and accepts references.
Start is inclusive; stop is exclusive. Negative bounds count from the end and
clamp to `[0, len(items)]`; reversed or extreme bounds safely yield the corresponding
clamped slice. It has no step.

Non-affine elements are retained into an independent list. Affine elements
require an owned temporary receiver: selected owners transfer, and the remainder
drops in source order. Failure drops the whole temporary; observed sources remain
unchanged. `copy(items)?.slice(start, stop)` explicitly preserves an affine source.
The method uses system storage for its new list, even if the source is selected. To choose the outer storage without copying affine rows, reserve a list with [`out.list_with_capacity`](../../stdlib/alloc.md#allocator-handles-and-lists) and move elements in a `for` loop. This is a transfer, unlike the borrowing `out.slice(&items, …)`.
All output storage is reserved before transfer: two allocations for a nonempty
slice, one for an empty owner.

## Sorting design alternatives

The [Timsort proposal](../../../proposals/timsort.md) records the stable-sort
alternatives; `sort_stable_by_key` implements its explicit stable key sort with
a plain merge sort, without Timsort's run detection or galloping.
