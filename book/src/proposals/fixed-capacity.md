# Fixed-capacity collections

**Status: Builtin protocol conformance, view parameters,
[`FixedList[T]`](../design/stdlib/alloc.md#fixed-capacity-lists),
[`FixedSet[T]`, `FixedDict[K, V]`](../design/stdlib/alloc.md#fixed-capacity-sets-and-dictionaries)
and [`FixedBytes`](../design/stdlib/alloc.md#fixed-capacity-byte-buffers)
(steps 1 to 3 of the [implementation sequence](#implementation-sequence)), the
[static collections](../design/stdlib/alloc.md#static-lists) (step 4) and the
[growth protocols](../design/stdlib/alloc.md#growth-protocols) `ListLike`,
`SetLike` and `DictLike` (step 5) and the
[byte budget and startup pool](../design/stdlib/alloc.md#budgets-and-pools)
(step 6) are delivered: the proposal is implemented. Remaining work,
including the [open questions](#open-questions), is in [B13](../backlog.md).** This page is the design record for collections
with a hard capacity limit that programs can use for backpressure. It builds on
[slice views](../design/language/04-expressions/slices.md#slice-views),
[value generic parameters](../design/language/07-generics/values.md),
[protocol associated types](../design/language/07-generics/protocols.md#associated-types)
and [custom allocator providers](../design/stdlib/alloc.md#custom-providers).
[B13](../backlog.md) owns the collections and allocators, building on
[B83](../backlog.md) for inline storage; [B29](../backlog.md)
owns protocol conformance for builtin collections. The investigation used local
`main` at `ec711910` on 2026-12-09.

## Problem

Plenty makes allocation fallible, but `AllocError` reports that the system or a
selected allocator refused memory. A program that wants a deliberate limit,
such as "at most 64 pending requests", has no collection that enforces it. It
writes the check by hand, and any code given `&mut` access to the list can grow
it past the limit.

A hard limit is useful when its failure is expected and handled locally: the
caller rejects, delays or sheds work. That needs:

- a collection whose capacity is fixed, so no code can exceed it;
- no allocation while the collection is filled, used or cleared;
- an error that names the limit, distinct from allocation failure, and returns
  the rejected value so the caller can retry or report it;
- the same behavior as today's collections in every other respect, including
  cheap moves;
- a way to pass it to existing code without copying;
- for code that must not allocate at all, not even at construction, the
  same collections with storage inside the value.

## Decisions

1. **Fixed collections: `FixedList[T]`, `FixedDict[K, V]`, `FixedSet[T]` and
   `FixedBytes`.** Each takes one block of storage at construction and never
   allocates afterwards. Moves cost the same as for `list`.
2. **Static collections: `StaticList[T, N]`, `StaticDict[K, V, N]`,
   `StaticSet[T, N]` and `StaticBytes[N]`.** The capacity is part of the type
   and the storage is inside the value, so they never allocate. Moving one
   copies its storage, as moving an `array[T, N]` does.
3. **Both families share operations, errors and protocols.** A full
   collection returns `CapacityError[T]` carrying the rejected
   value, never `AllocError`. Capacity operations on a static collection
   never return `AllocError` at all; `copy()` and operations that build a
   heap collection, such as `StaticDict.into_keys`, still can.
4. **Fixed collection storage comes from any `std.alloc` allocator,** including a pool
   reserved at startup, so a program can avoid the system allocator entirely
   after initialization.
5. **Code that reads or rewrites elements takes views** (`&[T]`, `&mut [T]`),
   which every kind of list provides.
6. **Code that grows a collection is generic over a protocol** with an
   associated error type. Builtin `list`, `dict` and `set` must be able to
   satisfy protocols; that work is a prerequisite.
7. **No automatic conversion between types.** A function accepts a fixed or
   static collection only through views or a protocol bound.

## The fixed collections

```text
def admit(queue: &mut FixedList[Request], request: Request) -> Result[(), Busy]:
    match queue.append(request):
        case Ok(()):
            Ok(())
        case Err(CapacityError.Full(request)):
            reject(request)
            Err(Busy())

def main() -> Result[(), AllocError | IoError]:
    mut queue = FixedList[Request].with_capacity(64)?
    ...
```

### Storage and moves

A fixed collection is represented like its ordinary counterpart: the value
points to storage elsewhere, so moving, returning, storing it in an object or
sending it to a thread costs the same as for a `list`. The difference is that
the storage block is sized once, for exactly the requested capacity, and is
never replaced.

| Constructor | Storage |
| --- | --- |
| `FixedList[T].with_capacity(n)` | System allocator |
| `out.fixed_list[T](n)` | The `std.alloc` allocator `out`, retained for release |

Both return `Result[FixedList[T], AllocError]`. Construction is the only step
that can fail for lack of memory. Zero is a valid capacity and always full; a
negative or unrepresentable capacity returns `CapacityOverflow`. The other
types follow the same pattern (`with_capacity`, `fixed_dict`, `fixed_set`,
`fixed_bytes`).

Elements may still allocate when they are built. A `FixedList[str]` allocates
nothing itself, but building each string may.

### Operations

Every operation of the ordinary type keeps its meaning, with these changes:

| Operation | Ordinary type | Fixed type |
| --- | --- | --- |
| List `append(value)` | `Result[(), AllocError]`; the value is dropped on failure | `Result[(), CapacityError[T]]`; the value is returned |
| List `insert(index, value)` | `Result[(), AllocError \| IndexError[T]]`. An invalid index returns the value before growth. Allocation failure drops it. | `Result[(), CapacityError[T] \| IndexError[T]]`; the index is checked first, and the value is returned in either error |
| Set `add(value)` | `Result[(), AllocError]` | `Result[(), CapacityError[T]]` |
| Set `insert(value)` | `Result[bool, AllocError]` | `Result[bool, CapacityError[T]]` |
| Dictionary `insert(key, value)` | `Result[(), AllocError]` | `Result[(), CapacityError[(K, V)]]`; replacing an existing key never fails |
| `FixedBytes` `push`, `extend`, `resize` | `Result[(), AllocError]` | A capacity error, without allocation |
| `reserve(additional)` | May allocate | Succeeds if the room already exists; otherwise a payload-free capacity error. A negative count is `CapacityOverflow` for a fixed collection, as for `list.reserve`, and `Full(())` for a static one |
| `capacity()` | At least the requested room | Exactly the constructed capacity |
| `remaining()`, `is_full()` | Not present | `capacity() - len()` and `len() == capacity()` |
| `copy(x)` | Allocates a new collection | Allocates a new fixed collection of the same capacity |

`CapacityError[T]` follows the
[convention for returning moved inputs](../design/stdlib/conventions.md#returning-moved-inputs),
as `SendError[T]` does for channels: its `Full(value)` variant owns the
rejected value. A fixed collection never allocates after construction, so no
growth method can fail for any other reason, and its error type says so.

List `extend(other)` keeps its all-or-nothing contract: it checks room for the
whole source before moving anything, and on failure returns the source list in
the error.

`clear`, `pop` and `FixedBytes.truncate` never allocate or release storage.

### Dictionaries and sets

The hash table is sized at construction for `n` entries at the implementation's
load factor. Removing an entry frees its slot for reuse. Any cleanup of removed
entries happens in place, without allocating. A set over a small closed domain
uses the existing bitset representation; its capacity is still the constructed
`n`, not the whole domain. The delivered layout is described under
[open questions](#open-questions).

## The static collections

```text
class Parser:
    pending: StaticList[Token, 16]

def push(parser: &mut Parser, token: Token) -> Result[(), CapacityError[Token]]:
    parser.pending.append(token)

def main() -> ():
    mut seen = StaticSet[u16, 32]()
    ...
```

| Type | Storage |
| --- | --- |
| `StaticList[T, const N: i64]` | `N` element slots and a length |
| `StaticSet[T, const N: i64]` | A hash table sized for `N` entries |
| `StaticDict[K, V, const N: i64]` | A hash table sized for `N` entries |
| `StaticBytes[const N: i64]` | `N` bytes and a length |

Construction is infallible: `StaticList[Token, 16]()` returns an empty list,
not a `Result`. The storage is part of the value, wherever the value lives: in
a local, a field, an element of another collection or a heap object. A static
collection embedded in a fixed or ordinary collection's element type
therefore uses that collection's storage.

### Moves copy the storage

A static collection behaves like `array[T, N]`, not like `list`. Moving,
returning or passing it by value copies the whole storage, including unused
slots; borrowing it copies nothing. This is the expected cost of storage inside
the value, and the reference and lesson state it. A large static collection
should be passed by reference or placed inside a heap object.

The array limits apply: the 65,536-byte inline-payload limit and the
frame-size diagnostic (issue #441) bound how large `N` can
be. Larger collections use the fixed family.

### Operations

Every operation, error and protocol conformance listed for the fixed
collections applies unchanged, except:

- construction cannot fail;
- `capacity()` is `N`, also available as a compile-time value of the type;
- `copy(x)` returns another static collection and never allocates, unless the
  elements' own copies do.

### Implementation

`array[T, N]` is always fully initialized, so it cannot hold the unused tail of
a list or the empty slots of a hash table. The static collections need a
private compiler-provided store of `N` possibly uninitialized slots, with drop
glue that visits only live elements. They are written in Plenty over that
store, sharing the hash-table code with the fixed and ordinary dictionaries
where possible.

## Choosing a collection

| Need | Use |
| --- | --- |
| Growth limited only by memory | `list`, `dict`, `set`, `Bytes` |
| A capacity chosen at run time, cheap moves, no allocation after construction | `FixedList` and the other fixed collections |
| A capacity known at compile time, no allocation at all, small enough to copy | `StaticList` and the other static collections |

## Names

"Fixed" says the capacity cannot change after construction. "Static" says the
storage is reserved by the type itself, as in Boost's `static_vector`.
"Bounded" is not used: it already names the
[`Bounded` integer type](../completed-work/language-and-tooling.md#b83-value-parameters-and-b96-bounded-integers),
and every collection here is bounded.

## Passing fixed and static collections to other code

### Views for reading and rewriting

Most code that receives a collection only reads it or changes elements in
place. Slice views already serve every source that can provide them: a `list`,
a `Bytes` buffer, a `bytes` literal. Fixed and static lists and byte buffers
add rows to the [view origin table](../design/language/04-expressions/slices.md),
giving `&[T]` and `&mut [T]` over its held elements.

Functions should take views rather than `&list[T]` or `&mut list[T]` unless
they change the length. Of the seven public std functions that take
`&mut list[T]`, six never change its length: the `std.simd` `store` methods and
`Rng.shuffle`. They should take `&mut [T]`.

### Protocols for growing

A function that appends to a caller's collection is generic over a protocol.
The protocol names an associated error type, so each collection keeps its own:

```text
protocol ListLike[T]:
    type Error

    def append(self: &mut ListLike[T], value: T) -> Result[(), Error]:
        pass
    def len(self) -> i64:
        pass
    def capacity(self) -> i64:
        pass

def read_into[L: ListLike[Row]](source: &mut Source, out: &mut L) -> Result[(), ReadError[L.Error]]:
    ...
```

`list[T]` satisfies it with `Error = AllocError`; `FixedList[T]` and
`StaticList[T, N]` with `Error = CapacityError[T]`. A caller passing an ordinary list never sees a
capacity error. Bounds resolve at compile time, so there is no runtime
dispatch. `SetLike[T]` and `DictLike[K, V]` follow the same pattern.

The protocols carry only operations that views cannot provide. A protocol
mirroring every list method would duplicate the views.

Constraints from the current protocol rules:

- **Builtin collections satisfy protocols** through their builtin methods
  ([delivered](../design/language/07-generics/protocols.md#builtin-collections)),
  including `len` and `capacity` method forms. This also lets
  user-defined data structures stand in for builtin collections wherever code
  is generic over these protocols.
- **No generic method requirements.** A protocol with an associated type cannot
  declare one, so a protocol `extend` takes a concrete argument, such as an
  owned list of the same element type or a `&[T]` view of copyable elements.
- **No anonymous sums with `L.Error`.** Combining the collection's error with a
  function's own errors uses a generic error enum with a variant holding
  `L.Error`, as the [conventions](../design/stdlib/conventions.md#allocation-failure)
  already prefer over unions.
- **No protocol boxes.** Protocols with associated types cannot be boxed; these
  are static bounds only.

### No automatic conversion

A function written against `list[T]` accepts only `list[T]`, and one written
against `StaticList[T, 16]` accepts no other capacity. Each function
opts in by taking a view or a protocol bound. `@coerce` is not a route:
it is intended to give a better name and a few methods to a value such as an
`i64`, not to be a second polymorphism mechanism. Its rules also exclude
mutable-reference parameters, and passing by value would move the inner
collection out of the type that enforces the limit.

### Destination-filling readers

`Reader.collect_into(&mut out)` in `std.db.sqlite` is the only public std
function that grows a caller's `list`. It exists for selected storage:

- it reuses a list the caller already owns, as recommended by
  [choosing storage for library results](result-storage.md);
- growth uses the destination list's retained allocator;
- for simple `@serial` rows it reserves the next slot and decodes fields
  directly into it, with new text and byte fields using the destination's
  storage policy.

Making it generic over `ListLike` would need more than `append`: reserving a
slot, writing fields in place, publishing the row, and reaching the
destination's allocator. That would widen the protocol for one function.
Alternatives are to keep it list-only, with fixed-list users looping over
`next()` and appending; or to remove it in favor of `next()` loops and
`Allocator.list(generator)`, measuring what in-slot decoding saves first. This
proposal does not decide; see the open questions.

### Byte buffers

`Bytes` interop is a larger question. 88 public std functions take
`&mut Bytes`. Most follow the conventional output-range form,
`buffer: &mut Bytes, start: i64, stop: i64`, and fill part of the buffer
without changing its length. A `&mut [u8]` view carries its own range, so if
the convention moved to views, those functions would accept `FixedBytes`
unchanged. A few grow the buffer (`read_all`, `read_to_end`, WebSocket
`receive`, SQLite `blob_append`) and would need a bytes growth protocol, which
`FixedBytes` and `StaticBytes` would both satisfy.
Changing the output-range convention needs its own review.

## Where fixed storage comes from

Any `std.alloc` allocator can supply a fixed collection's block. Two policies make the limits
stronger.

### A pool reserved at startup

A provider that reserves one region at startup and hands out fixed-size slots
or bump-allocated blocks makes construction independent of the system
allocator. Construction could take a few instructions, but the delivered pool
(step 6) is slower than the system root, because each `ByteBlock` move walks
the block's fields (issue #1083). It can fail only when the region is
exhausted. A program can
construct every fixed collection from such a pool and never reach the system
allocator after initialization.

This also answers whether the storage could live "on a different part of the
stack". Stack memory needs no bookkeeping because it is freed in order when
frames return. A collection that outlives its frame breaks that order, so the
region must track free space to reuse it, which makes it a pool. The
[experimental arena](../design/stdlib/experimental-alloc.md) is the bump form,
without reuse and thread-confined.

### A byte budget

A byte cap on one collection's storage does not bound memory: a list of
strings or class instances owns separate allocations for its elements. The
useful byte limit is an allocator:

```text
import std.alloc as alloc

def handle(server: &alloc.Allocator, request: Request) -> Result[Response, HandlerError]:
    budget = alloc.budget(server, 1_048_576)?
    mut rows = budget.list_with_capacity[Row](16)?
    ...
```

`budget(parent, max_bytes)` registers a custom provider written in Plenty. It
forwards each request to `parent`, counts the extent it grants, refuses a
request that would exceed `max_bytes`, and restores the count when a block is
released. Refusal is `AllocError.OutOfMemory` without fallback; here
`AllocError` is accurate, because an allocator refused memory.

- **Shared and nested.** `share()` hands the same budget to several collections.
  A budget whose parent is another budget gives hierarchical limits, such as
  one per server and one per request.
- **It counts backing storage, not payload.** Providers receive full backing
  requests, including private metadata and alignment padding.
- **Only routed storage counts.** There is no ambient allocator. An element
  built with an ordinary constructor uses system storage even when its list
  uses the budget. B13's remaining routing work widens what can be selected.
- **Registration allocates** twice through the bootstrap handle, so
  constructing a budget is fallible.
- **Callbacks are serialized.** A budget shared by workers is a point of
  contention; per-worker budgets with a shared parent avoid it.

## Rejected alternatives

| Alternative | Reason |
| --- | --- |
| A capacity lock on an ordinary `list[T]`, e.g. `with_capacity_locked(n)` | The lock is hidden per-value state: a function receiving `list[T]` cannot know whether growth may fail by policy, and every `list` growth method would need a capacity error variant that most lists never produce. |
| Reporting a full collection as `AllocError` | Callers cannot tell a policy limit from memory exhaustion, and a failed `append` drops its argument. |
| A new `AllocError` variant | Breaks every exhaustive `match` on `AllocError` and still drops the item. |
| Static collections only | Moving copies all `N` slots, the capacity must be known at compile time, and the inline-payload limit caps the size. |
| Fixed collections only | Code that must not allocate even at construction, or wants the storage inside a larger value, has no option. |
| Storage in the creating stack frame | Moves are cheap, but the collection cannot be returned, stored in a longer-lived object or sent to a thread. |
| A stack region outside the frame | Becomes a pool allocator once collections can be freed in any order; the startup pool covers it. |
| Escape analysis placing non-escaping storage in the frame | Same behavior, but allocation accounting and budgets would depend on what the compiler proved. |
| `stack=True` / `stack=False` | Inline storage follows its owner, which the static types express; runtime-sized stack storage cannot fail safely. |
| Per-collection byte caps (`with_allocation_locked`) | Do not count elements' own allocations; the budget allocator bounds all selected storage and can be shared. |
| `@coerce` wrappers around builtin collections | `@coerce` is deliberately narrow; it excludes `&mut` parameters, and by-value coercion moves the collection out of the type that enforces the limit. |
| One protocol mirroring every list method | Views already cover reading and rewriting elements. |

## Later work

- A query for a budget's remaining bytes, so a caller can tell budget
  exhaustion from parent refusal. A registered provider's state is not
  reachable through `Allocator` today.

## Implementation sequence

1. **Builtin protocol conformance (delivered).** `list`, `dict` and `set`
   satisfy protocols through their builtin methods, including associated types
   determined by those methods; see the
   [reference](../design/language/07-generics/protocols.md#builtin-collections).
2. **Views over `&mut list[T]` (delivered).** `Rng.shuffle` and the
   `std.simd` `store` methods take `&mut [T]`, and the matching `load_*`
   functions take `&[T]`; existing `&mut xs` and `&xs` arguments still
   compile, as do calls returning `&list[T]`. Calls returning `&mut list[T]`,
   previously rejected at any view parameter, now convert too. A whole-list
   argument compiles to the same transfer code as
   before. About 100 other public std functions still take `&list[T]` where a
   `&[T]` view would serve; retyping them is a later sweep, recorded in B13.
3. **`FixedList[T]` and `CapacityError[T]` (delivered)**, then `FixedSet`,
   `FixedDict` and `FixedBytes` (delivered). `FixedList` is a std class in Plenty
   wrapping a `list[T]` and its exact capacity; see the
   [reference](../design/stdlib/alloc.md#fixed-capacity-lists) and the
   [lesson](../tutorial/04-collections/fixed-lists.md). Two std-only
   mechanisms support it and should serve the other fixed types:
   - **`@storage`** marks a class whose first field is its storage. The
     compiler views, indexes, iterates and prints the class as that field,
     and copies it through the class's `_copy` method; `Bytes` uses the same
     marker. It replaces a list of names of std classes with this behavior,
     and it is std-only because it lets field access bypass privacy.
   - **Type functions**: a receiver-less std method called on the class, as
     in `FixedList[T].with_capacity(n)`.
   `FixedList.append` stores through a std-only list primitive that never
   grows. Within capacity it runs 210 instructions per append against 502 for
   `list.append`, counted with `perf stat -e instructions:u` on x86-64 with a
   `--release` compiler. The kernel is a function taking `&mut` of a list
   reserved for 10⁸ elements and running
   `for i in range(n): match xs.append(i): case Ok(_): pass case Err(_): return`;
   the figures include construction and the final `print(len(xs))`, and other
   loops give other absolute counts. The primitive skips the generic insertion path that `list.append` takes even
   when room exists. `insert` and `extend` use the ordinary list operations
   within reserved room. Limits: a `FixedList` nested in another value cannot
   be copied with `copy`, `copy(xs)?` uses the system allocator,
   `pop(index = -1)` does not satisfy a protocol requirement `pop(self)`, and
   `sort_by_key` and `sort_stable_by_key` are reached through a view,
   `(&mut xs[:])`. `reserve` returns `CapacityError[()] | AllocError`: a
   negative count is `CapacityOverflow`, as for `list.reserve`.

   `FixedSet[T]`, `FixedDict[K, V]` and `FixedBytes` are `@storage` classes
   over a `set[T]`, `dict[K, V]` and `Bytes` reserved at construction; see the
   [reference](../design/stdlib/alloc.md#fixed-capacity-sets-and-dictionaries)
   and the [lesson](../tutorial/04-collections/fixed-tables.md). Projection
   covers indexing, `in`, borrowed iteration, views and `==`. Builtin methods
   that cannot grow, including the local-only `keys()`, `values()` and
   `items()` views and set algebra, are forwarded to the field, because a std
   wrapper could not return a local-only view. Builtin methods that grow
   without a capacity check, such as `get_or_insert_with` and
   `symmetric_difference_update`, are not provided; `d[k] = v` is rejected
   for every dictionary, fixed or not. Adding checks `remaining()` only for a
   new entry, then calls a std-only within-capacity insert, `__insert_within`,
   which stores into the reserved table without the builtin growth check; a
   full table there traps as an internal error. `FixedBytes.push` is one
   std-only runtime call, `__bytes_push_within`, that checks the limit and
   appends into reserved storage. It is a call rather than inline code
   because the byte buffer's native layout is not fixed for Cranelift.
   Construction allocates 5 blocks per table and 2 per byte buffer; filling,
   removing and refilling allocate nothing, checked by a budget-allocator test.

   Instructions per operation, counted as for `FixedList`, with a function
   taking `&mut` of a collection reserved for 1024 entries and running
   `for r in range(100000): for i in range(1024): match c.insert(i, i): ...`
   followed by `c.clear()`:

   | Operation within capacity | Fixed | Builtin |
   | --- | ---: | ---: |
   | `FixedDict.insert` / `dict.insert` | 823 | 1049 |
   | `FixedSet.add` / `set.add` | 695 | 932 |
   | `FixedBytes.push` / `Bytes.push` | 77 | 78 |

   The fixed operations meet the "not slower" target: the tables skip the
   growth check that a builtin insert repeats, and the byte push replaces the
   wrapper's length check and the builtin push with one call. Two earlier
   compiler changes also apply: `len` of a dictionary or set reference reads
   the shared runtime collection directly, and a std call whose body only
   inserts into or tests a hash table enters no caller-context frame.
   Limits: owned iteration (`for x in s`) is not available, `FixedDict` has no
   two-argument `get(key, default)`, a nested fixed collection cannot be
   copied, and `copy` uses the system allocator.
4. **The uninitialized-slot store and `StaticList[T, N]` (4a, delivered)**,
   then `StaticSet`, `StaticDict` and `StaticBytes` (4b, delivered), reusing
   the fixed collections' contracts over the inline store. `StaticList` is a
   `@storage` class over `__Slots[T, N]`, a std-only inline store: a 16-byte
   header holding the live count, then `N` rows laid out as a list's, zeroed
   at construction; see the
   [reference](../design/stdlib/alloc.md#static-lists), the
   [lesson](../tutorial/04-collections/static-lists.md) and the
   [layout](../design/toolchain/02-architecture/values.md#static-slot-stores).
   The store, not the class, owns the count, so the runtime's drop, copy,
   relocation, equality and printing walks visit only live rows without a
   separate drop hook. Append, pop and the view are inline code with no runtime
   call. With the `FixedList` kernel over `StaticList[i64, 8190]`, appending
   8190 values and clearing, 12,210 times (10⁸ appends), counts 31
   instructions per append, against 306 for `FixedList` and 598 for
   `list.append` in the same loop; the figures include the per-element
   `clear`. `capacity()` is `N`, which generic code reads as a constant
   through a value parameter. Limits: `reserve` returns
   `CapacityError[()]` only, since nothing can allocate, and a negative count
   is `Full(())` (it was `Ok` when step 4 landed; see step 5); moving a store, or a row within one, repairs the address each
   record row keeps for its inline payload, so a store of records is never
   moved as a flat record; `N` is
   bounded by the 65,536-byte inline limit including the header, so
   `StaticList[i64, N]` holds at most 8,190 elements.

   For 4b, `StaticBytes[N]` is `__Slots[u8, N]` with the `FixedBytes`
   operations. `StaticSet` keeps its members densely in one `__Slots`, and
   `StaticDict` its keys and values in two with matching rows, so iteration,
   views and the runtime walks reuse the store. Each adds `__Buckets[N]`, an
   inline `array[u32, B]` with `B` the least power of two of at least `2N`;
   a bucket holds 16 bits of the key's hash and the row number. Lookup is
   linear probing in Plenty over the std-only `__key_hash` and `__key_equal`,
   which give the builtin collections' hashing and key equality; removal
   backward-shifts the probe run, moves the last row into the hole and
   renames its one bucket. See the
   [reference](../design/stdlib/alloc.md#static-sets-dictionaries-and-byte-buffers)
   and the [lesson](../tutorial/04-collections/static-tables.md). Kernels of
   2·10⁷ operations each (clear, then 1,000 operations, 20,000 times; `perf stat -e instructions:u`, optimized build) count, per
   operation including the clear: `add` of `i64` keys 253 instructions for
   `StaticSet[i64, 1000]`, against 704 for `FixedSet` and 939 for `set`;
   dictionary `insert` 297, against 829 and 1,058; `push` 27 for
   `StaticBytes[1000]`, against 78 for `FixedBytes` and 79 for `Bytes`.
   Limits: the inline limit covers the index, so `StaticSet[i64, N]` holds
   at most 4,094 members and `StaticDict[i64, i64, N]` 2,048 entries;
   iteration order is insertion order only until a removal; there is no set
   algebra, `keys_snapshot`, `values_snapshot` or `StaticDict.update`;
   `items()` is available only as a `for` source; `StaticBytes` lacks
   `write_float`, `write_float_spec`, `read_file` and `read_stdin`, which
   are `Bytes` runtime operations. A builtin `dict` cannot be drained
   without allocating, so `StaticDict.update(dict)` is not provided.
5. **Growth protocols** in std for lists, sets and dictionaries, with lessons
   showing one generic function used with all three kinds. *Delivered* in
   `std.alloc`: `ListLike[T]` (`append`, `len`, `capacity`), `SetLike[T]`
   (`add`, `insert`, `len`) and `DictLike[K, V]` (`insert`, `pop`, `len`),
   each with an associated `Error`: `AllocError` for the builtin collections,
   `CapacityError[T]` or `CapacityError[(K, V)]` for the fixed and static ones.
   See the [reference](../design/stdlib/alloc.md#growth-protocols), the
   [lesson](../tutorial/09-generics/growth-protocols.md) and
   `tests/test_growth_protocols.rs`. No compiler change was needed.
   The `reserve` error split is resolved by leaving `reserve` out: its failure
   is `AllocError`, `CapacityError[()] | AllocError` or `CapacityError[()]`
   by family, and one associated `Error` would have to merge them. A generic
   caller appends and handles the per-element error, which returns the value.
   No signature changed for the protocols. A later review settled negative
   counts: static `reserve` and `StaticBytes.resize` return `Full(())`, and
   `StaticBytes.resize` no longer names `AllocError`, so static collections
   never report it; `FixedList.reserve(-1)` still returns `CapacityOverflow`. `DictLike`
   requires `pop` rather than `get`: a bound check instantiates every required
   method, and `get` is rejected for a value type that moves, so a `get`
   requirement would exclude such dictionaries even from functions that never
   read. `SetLike` has no `capacity`, since the builtin `set` has none, and no
   membership test, since `in` does not dispatch to methods.
   Generic and direct calls compile to the same machine code: for a kernel
   that clears and then adds 1,000 `i64` values, repeated, the user functions'
   disassembly is identical for all nine collections (one function differed
   only in alignment padding). `perf stat -e instructions:u` per operation,
   including the clear, generic/direct: `list` 598/598, `FixedList` 301/301,
   `StaticList` 26/26; `set` 931/930, `FixedSet` 690/690, `StaticSet` 245/245;
   `dict` 1,049/1,049, `FixedDict` 814/814, `StaticDict` 288/288. Set and
   dictionary counts vary by about 0.2% between runs of the same binary
   because of seeded hashing.
   Limits: no `reserve`, so a generic caller cannot preflight room; no
   in-place update, since protocols cannot require reference-returning
   methods such as `get_or_insert`, so an update through `DictLike` is
   `pop` then `insert` and moves the key to the end of the order;
   `collect_into` and byte output ranges are deferred to B13; adding to a set or
   dictionary in a generic function moves owned keys in, because copying a
   borrowed `str` allocates and that `AllocError` does not fit a
   `CapacityError` `Error` without a separate variant.
6. **Startup pool and budget providers** in `std.alloc`, with a lesson next to
   the [custom-provider lesson](../tutorial/04-collections/allocation.md#register-a-custom-provider).
   *Delivered*: `budget(parent, max_bytes)` and
   `pool(parent, max_bytes, max_blocks)`, both private provider classes in
   Plenty registered through `allocator`. See the
   [reference](../design/stdlib/alloc.md#budgets-and-pools), the
   [lesson](../tutorial/04-collections/budgets-and-pools.md) and
   `tests/test_alloc_pool_budget.rs`. No compiler or runtime change was
   needed. The budget counts the extent of each block it grants, which
   `Allocator.block` makes exactly the request, so release restores the same
   amount; growth is a new request plus a release, so a refused growth leaves
   the count unchanged. `max_bytes` is `NonNegative[i64]`, and zero refuses
   everything. `ByteBlock` has no join, so the pool cannot coalesce: it uses
   segregated free lists over size classes (16-byte steps to 256, then four
   per doubling) and reuses blocks whole, falling back to a larger free
   block. Its bookkeeping lists are reserved for `max_blocks` at
   construction, at 88 bytes per block, so it never asks its parent again;
   tests check this with the allocation markers. The region is aligned to 64
   bytes, since a page-aligned region cost the parent 4 KiB of padding;
   stricter requests are always refused, even when a free block happens to
   lie on a suitable address. Registration inside an actor or arena
   context traps instead of returning the provider, because that context is
   unreachable from compiled Plenty programs.
   `perf stat -e instructions:u` per iteration: building a
   `FixedList[i64]` of capacity 64, appending one value and dropping it costs
   1,512 from the system root, 17,911 from a budget and 24,191 from a pool;
   allocating and dropping a 64-byte block costs 2,571, 8,015 and 9,760.
   Callgrind puts about half of the budget and pool cost in `ByteBlock`
   moves: a record with `__del__` keeps the field walk
   (`Payload::relocate`), about 670 instructions per move, and one fixed
   list moves a block 18 times through a pool and 15 through a budget
   (issue #1083). The pool's Plenty code is about half of its cost
   inclusive, mostly those moves; provider dispatch is about 1,000 per
   request. Storing each free block's alignment beside its links, to avoid
   reading the block, measured about 400 instructions slower: reading
   `self._free[at].alignment()` through a borrow costs about 24.
   Limits: no remaining-bytes query (see [later work](#later-work)); no
   coalescing, so a region carved into small blocks cannot serve a large
   request; alignment above 64 is refused; only the head of each free list
   is checked for alignment; `ByteBlock` moves make pool construction about
   12 to 16 times slower than system allocation until issue #1083 is fixed.

### Acceptance checks

- After construction, filling, reading, iterating, clearing and refilling a
  fixed collection performs no allocation besides the elements' own, checked by
  the allocation-accounting tests. *Met*: the `runtime-checks` tests
  `filling_reading_iterating_and_refilling_never_allocate` in
  `tests/test_fixed_list.rs` and `fill_remove_and_refill_never_allocate` in
  `tests/test_fixed_set_dict_bytes.rs` fail any allocation.
- A growth method on a full collection returns the original value unchanged,
  including an affine value with a destructor, whose destructor runs exactly
  once. *Met* for both families: the affine-element tests in
  `tests/test_fixed_list.rs`, `tests/test_fixed_set_dict_bytes.rs`,
  `tests/test_static_list.rs` and `tests/test_static_set_dict_bytes.rs`.
- Moving a fixed collection costs the same as moving its ordinary counterpart.
  *Unverified*: a fixed collection is a class holding the builtin collection
  and its capacity, but no move was measured against a `list`.
- A static collection performs no allocation at all, including construction,
  drops exactly its live elements, and borrowing it copies nothing. *Met* for
  allocation and drops: the `runtime-checks` tests
  `construction_filling_moving_and_dropping_never_allocate` in
  `tests/test_static_list.rs` and `tests/test_static_set_dict_bytes.rs`, and
  the affine-element tests. Borrowing passes the address of the inline store;
  no test measures it.
- A fixed dictionary or set with repeated insert/remove cycles at capacity never
  allocates and keeps its lookup cost bounded. *Met* for allocation:
  `fill_remove_and_refill_never_allocate` runs 200 fill and empty cycles with
  allocation failing. Lookup cost is bounded by the design (backward-shift
  removal, no tombstones; see the open questions) but was not measured across
  cycles.
- One generic function over `ListLike` compiles for `list[T]`,
  `FixedList[T]` and `StaticList[T, N]`, and its error type for an ordinary
  list contains no capacity error. *Met*, and likewise for `SetLike` and
  `DictLike`; see step 5.
- A budget refuses a request that would exceed its limit, restores space on
  release, and never asks its parent after refusal; nested budgets enforce the
  tighter limit. *Met*; see step 6.
- Generated `append` within capacity, for both families, matches
  `list.append` within capacity in instruction count, per the [emitted-code procedure](../development/emitted-code.md).
  *Met* by whole-kernel counts, which are lower than `list.append`'s:
  `FixedList` 210 against 502 instructions per append (step 3) and
  `StaticList` 31 against 598 in a loop that also clears (step 4). The
  difference was not attributed instruction by instruction against C as the
  procedure describes.

## Open questions

- **Protocol names (answered).** `ListLike`, `SetLike` and `DictLike`. Std
  protocols name a role without a `Protocol` suffix (`Reader`, `Writer`,
  `Sink`); `-Like` says the bound accepts anything list-like, follows Python's
  "bytes-like object", extends to a later `BytesLike`, and does not differ from
  the builtin `list`, `set` and `dict` by case alone. They live in `std.alloc`
  beside `CapacityError` and the collections that satisfy them. See the
  [std naming conventions](../design/stdlib/conventions.md#naming).
- **`collect_into` (deferred to B13).** Keep it list-only, make it generic, or
  remove it in favor of `next()` loops and `Allocator.list`?
- **Byte output ranges (deferred to B13).** Should the `&mut Bytes, start, stop`
  convention move to `&mut [u8]` views?
- **Fixed dictionary layout (answered).** The fixed types reuse the builtin
  [table](../design/toolchain/02-architecture/collections.md#hash-storage):
  open addressing over a bucket array sized at construction for a load factor
  of at most one half, with entries in stable row slots. Removal
  backward-shifts the probe cluster and puts the dead row on a free list, so
  there are no tombstones, lookup cost stays bounded through any number of
  insert and remove cycles, and the table never rehashes into new storage.
