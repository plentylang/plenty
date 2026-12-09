# Bounded collections and allocation budgets

**Status: Not implemented.** This page is the design record for hard capacity
limits that programs can use for backpressure. It builds on the shipped
[fixed inline arrays](../design/language/03-types/arrays.md),
[value parameters](../design/language/07-generics/values.md) and
[custom allocator providers](../design/stdlib/alloc.md#custom-providers).
[B83](../backlog.md) schedules `BoundedList` after per-instance assertions;
[B13](../backlog.md) owns allocator work, including the budget allocator. The
investigation used local `main` at `ec711910` on 2026-12-09.

## Problem

Plenty makes allocation fallible, but `AllocError` reports that the system or a
selected allocator refused memory. Programs that want a deliberate limit, such
as "at most 64 pending requests" or "at most 1 MiB per connection", have no
type that enforces it. They write the check by hand, and any code that receives
the collection can grow it past the limit.

A hard limit is useful when its failure is expected and handled locally: the
caller rejects, delays or sheds the work. That needs two things the current
types don't provide:

- an error that names the limit, distinct from allocation failure, and returns
  the rejected value so the caller can retry or report it;
- a bound that code receiving the collection cannot exceed.

Element counts and memory bytes are different limits and get different
mechanisms below.

## Decisions

1. **Count limits are a type, `BoundedList[T, N]`.** Its storage is inline and
   it never allocates.
2. **A full collection returns `Full[T]` with the rejected value,** never
   `AllocError`.
3. **Inline storage follows its owner.** There is no stack or heap switch.
4. **Existing code reads bounded lists through views,** `&[T]` and `&mut [T]`.
5. **Byte limits are an allocator,** a shareable budget in `std.alloc`, not a
   per-collection byte cap.
6. **A runtime-capacity heap list is deferred** until an application needs it.

## Count limits: `BoundedList[T, N]`

```text
from std.collections import BoundedList, Full

def admit(queue: &mut BoundedList[Request, 64], request: Request) -> Result[(), Busy]:
    match queue.append(request):
        case Ok(()):
            Ok(())
        case Err(full):
            reject(full.into_value())
            Err(Busy())
```

`N` is an `i64` value parameter, as for `array[T, N]`. A per-instance assertion
rejects a negative `N` at instantiation; zero is valid and always full. Each
`N` is a distinct type.

### Storage

The list stores `N` element slots and an `i64` length inside the value. Slots
at and beyond the length hold no value. Construction allocates nothing and
needs no `?`. Elements may still allocate when they are built.

Inline means inside the owning value. A local `BoundedList` lives in the stack
frame; a field of a class lives wherever that object lives. A `stack=True`
argument would describe the owner, not the list, and a runtime-sized stack
buffer cannot report failure: it overflows the stack. Compile-time `N` keeps
the size visible to the existing 65,536-byte inline-payload limit and the
frame-size diagnostic (issue #441). Large or runtime-sized limits use a heap
list with a manual check, or the deferred fixed heap list.

`array[T, N]` cannot be the backing store as written: an array is always fully
initialized, and storing `array[Option[T], N]` spends a tag on every slot. The
list needs slots that are uninitialized past its length, destroyed only up to
its length, and never readable before a write. The public type should be
written in Plenty over a private compiler-known slot store, following the
[preference for Plenty implementations](standard-library-scope.md).

### Operations

| Operation | Result |
| --- | --- |
| `BoundedList[T, N]()` | An empty list; allocation-free and infallible |
| `len(xs)`, `xs.is_empty()` | Elements held |
| `xs.capacity()` | `N` |
| `xs.remaining()` | `N - len(xs)` |
| `xs.is_full()` | `len(xs) == N` |
| `xs.append(item)` | `Result[(), Full[T]]` |
| `xs.insert(index, item)` | `Result[(), Full[T]]`; an index outside `0..=len` traps, as for lists |
| `xs.pop()` | `Option[T]` |
| `xs.clear()` | Destroys every element; capacity is unchanged |
| `xs[i]`, `xs[i] = v` | Checked indexing within the length, negative indices from the end |
| `for x in &xs`, `for x in &mut xs` | Borrowed iteration over held elements |
| `&xs[a:b]`, `&mut xs[a:b]` | `&[T]` and `&mut [T]` views of held elements |

`Full[T]` follows the [convention for returning moved inputs](../design/stdlib/conventions.md#returning-moved-inputs):
it owns the rejected value, and `into_value()` returns it. Because a bounded
list never allocates, `append` and `insert` cannot fail for any other reason,
and their error type says so.

Copying, equality and printing are structural over held elements, as for
lists. Copying a copyable `BoundedList` copies the whole value, including
unused slots; implementations may copy only the held prefix.

### Using a bounded list where a list is expected

A `BoundedList` is not a `list[T]`, so it cannot be passed to a parameter typed
`list[T]`. Functions that read or rewrite elements take `&[T]` or `&mut [T]`,
and a bounded list provides both. This needs a new row in the
[view origin table](../design/language/04-expressions/slices.md): a
`BoundedList[T, N]` place gives `&[T]` and `&mut [T]` over its held elements.

Functions that append to a caller's collection, such as readers that fill a
destination, cannot accept both types today. A shared protocol for append-only
sinks would let them; its design is an open question below.

## Byte limits: a budget allocator

A byte cap on one collection's backing store does not bound memory: in
`list[str]` or a list of class instances, the elements own separate
allocations. For flat elements, a count is easy to derive from a byte figure by
hand. The useful byte limit is an allocator:

```text
import std.alloc as alloc

def handle(server: &alloc.Allocator, request: Request) -> Result[Response, HandlerError]:
    budget = alloc.budget(server, 1_048_576)?
    mut rows = budget.list_with_capacity[Row](16)?
    ...
```

`budget(parent, max_bytes)` registers a [custom provider](../design/stdlib/alloc.md#custom-providers)
written in Plenty. It forwards each request to `parent`, counts the extent it
grants, refuses a request that would exceed `max_bytes`, and restores the count
when a block is released. Refusal is `AllocError.OutOfMemory` without fallback.
Here `AllocError` is accurate: an allocator refused memory.

Properties:

- **Shared and nested.** `share()` hands the same budget to several collections.
  A budget whose parent is another budget gives hierarchical limits, such as one
  per server and one per request.
- **It counts backing storage, not payload.** A provider receives full backing
  requests, including private metadata and alignment padding, so `max_bytes`
  bounds storage drawn from the parent. It is not an exact count of element
  bytes.
- **Only routed storage counts.** There is no ambient allocator. An element built
  with an ordinary constructor uses system storage even when its list uses the
  budget. B13's remaining routing work widens what can be selected.
- **Registration allocates.** It makes two allocations through the bootstrap
  handle, so constructing a budget is fallible.
- **Callbacks are serialized.** A budget shared by workers is a point of
  contention; per-worker budgets with a shared parent avoid it.

Actor heaps apply the same idea to a whole actor; a budget applies it to the
storage a program selects explicitly.

The [experimental thread-confined arena](../design/stdlib/experimental-alloc.md)
already reports budget exhaustion, but never returns released space and is not
interchangeable with `std.alloc` handles. The budget allocator reclaims released
blocks and works with every selected-storage constructor.

## Deferred: a runtime-capacity heap list

A heap list whose capacity is fixed at construction from a runtime value would
make three guarantees that a manual length check does not:

1. code that receives `&mut` access cannot grow it;
2. the bound appears in signatures;
3. its `append` fails only with `Full[T]`.

Concurrency is not a reason. `append` needs an exclusive borrow, so a length
check stays true until the append under the same borrow. A list shared between
threads sits behind a `Mutex`, and the check and append run under one lock.

Evidence for the type is weak. The standard library's manual caps
(`std.regex` instruction limits, `std.xml` depth limits, `std.log` event
capacity, `std.template` node limits) each report a domain error, not a generic
"full". Defer the type until an application needs guarantee 1 or 2. It would be
a thin Plenty wrapper over `list[T]`, so adding it later is cheap.

## Rejected alternatives

| Alternative | Reason |
| --- | --- |
| `list[T].with_capacity_locked(n)` returning `list[T]` | The lock becomes hidden per-value state: a function receiving `list[T]` cannot know whether growth may fail by policy. |
| Reporting a full list as `AllocError` | Callers cannot tell a policy limit from memory exhaustion, and a failed `append` drops its argument. |
| A new `AllocError` variant for locked capacity | Breaks every exhaustive `match` on `AllocError` and keeps the item loss. |
| `stack=True` / `stack=False` | Inline storage follows its owner; runtime-sized stack storage cannot fail safely. |
| `with_allocation_locked(bytes)` per collection | Does not count elements' own allocations; the budget allocator bounds all selected storage and can be shared. |
| `BoundedList` over `array[Option[T], N]` | Spends a tag on every slot and exposes empty slots as a representation detail. |

## Later work

- `BoundedBytes[N]` for protocol frames and fixed-size records, with `&[u8]`
  views.
- Inline bounded dictionaries and sets using open addressing, with `Full[K]` or
  `Full[(K, V)]` on insertion.
- A runtime-capacity heap list, under the conditions above.

## Implementation sequence

1. **Per-instance assertions** (B83 prerequisite), so `N >= 0` is checked at
   instantiation.
2. **Private slot store.** Inline uninitialized slots with length-bounded drop,
   checked moves in and out, and layout checks against the inline-payload limit.
3. **`BoundedList[T, N]` and `Full[T]`** in `std.collections`, written in
   Plenty. Reference page, a lesson in the collections chapter, and a cheat
   sheet entry.
4. **Views.** `&[T]` and `&mut [T]` from bounded-list places.
5. **Budget allocator** in `std.alloc`, with a lesson next to the
   [custom-provider lesson](../tutorial/04-collections/allocation.md#register-a-custom-provider).

### Acceptance checks

- Constructing, appending to and dropping a `BoundedList` of owned elements
  performs no allocation besides the elements' own, checked by the
  allocation-accounting tests.
- `append` on a full list returns the original value unchanged, including an
  affine value with a destructor; the destructor runs exactly once.
- Drop and `clear` destroy exactly the held elements; unused slots are never
  read or destroyed.
- A `BoundedList` exceeding the inline-payload limit is rejected at compile
  time.
- Generated `append` on a non-full list matches a manual `list.append` within
  capacity in instruction count, per the [emitted-code procedure](../development/emitted-code.md).
- A budget refuses a request that would exceed its limit, restores space on
  release, and never asks its parent after refusal; nested budgets enforce the
  tighter limit.

## Open questions

- **Append-only sinks.** Should a protocol let a function append to either a
  `list[T]` or a `BoundedList[T, N]`? Its error type must cover both
  `AllocError` and `Full[T]`.
- **Bulk insertion.** Should `extend` from a view of copyable elements be
  all-or-nothing, failing before any change when the view does not fit? What
  does it return, given there is no single rejected value?
- **Telling budget refusal from system refusal.** Both are `OutOfMemory`. A
  `remaining_bytes()` query on the budget handle would let a caller check after
  a failure, but a registered provider's state is not reachable through
  `Allocator` today.
- **Module.** `std.collections` currently holds binary heaps; a bounded list may
  instead belong beside builtin collections.
