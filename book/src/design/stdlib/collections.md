# std.collections

The module provides frequency counters and priority queues.

## Counter

`Counter[K]()?` creates an empty counter for any dictionary key type. The
counter owns its keys and stores a signed `i64` count for each. A lookup of an absent key returns zero without creating an entry.

| Operation | Behavior |
|---|---|
| `add(key, amount=1)?` | Add a signed amount. A new entry takes ownership of the key. An existing entry keeps its original key. On failure the error returns the incoming key and the count stays unchanged. |
| `update(&keys)?` | Count each element of a borrowed slice once, copying a key on first insertion. If allocation or addition fails, earlier elements stay counted. |
| `count(&key)` | Read the count without allocating or inserting. |
| `len(counter)`, `is_empty()` | Count stored keys or test whether there are any. Zero and negative counts remain stored. |
| `remove(&key)` | Remove the entry and return its count as `Option[i64]`. Reinsertion gives the key a new insertion position. |
| `total()?` | Sum signed counts in insertion order. A running sum outside the `i64` range returns `OverflowError[i64]`. |
| `most_common(limit=i64.MAX)?` | Return an owned list of up to `limit` key/count pairs in descending count order. |
| `least_common(limit=i64.MAX)?` | Return an owned list of up to `limit` key/count pairs in ascending count order. |
| `most_common_in(&out, limit=i64.MAX)?` | Rank in descending order using `out` for the result and scratch. |
| `least_common_in(&out, limit=i64.MAX)?` | Rank in ascending order using `out` for the result and scratch. |

All rankings include zero and negative counts, preserve insertion order among
ties and return an empty list for a nonpositive limit.

`add` returns `Result[(), CounterAddError[K]]`. Match
`CounterAddError.Allocation(key, cause)` to recover the key and its
`AllocError`, or `CounterAddError.Overflow(key, cause)` for the key and
its `OverflowError[i64]`. A successful adjustment of an existing entry
drops the incoming key.

Construction and ranking can return `AllocError`. Bulk updates can return
`AllocError` or `OverflowError[i64]`. A key with custom cleanup, including
a nested field with custom cleanup, supports `add`, lookup, removal and totals.
The compiler rejects `update` and all ranking methods for such keys because
they require explicit copying, even when the input is empty. See [dictionary key rules](../facilities/01-builtins/collections.md).

### Ranking storage

For *n* stored keys and *k* returned pairs, ranking copies only the *k*
winning keys. A positive limit costs O(*n* log(*k* + 1)) comparisons and
O(*k*) storage. A limit of one needs only result storage.
[Count frequencies](../../tutorial/04-collections/dictionaries.md#count-frequencies)
shows how the first key wins a tie.

`most_common` and `least_common` use system storage. Pass a borrowed
[`std.alloc.Allocator`](alloc.md) to either `_in` method to choose storage
for the temporary counts, result list, key copies and stable sort. The
counter keeps its own storage. The returned list retains the allocator for
growth and cleanup. Immutable text in keys can share its original backing.
Even an empty list needs an owner. Refusal returns the provider's `AllocError`,
releases partial storage and leaves the counter usable. See
[budget a ranking](../../tutorial/04-collections/budgets-and-pools.md#budget-a-ranking).

## Heaps

`from std.collections import Heap, HeapBy, drain, drain_by` provides owned
binary heaps (priority queues). They are ordinary embedded Plenty code over a
private `list[T]`; no native code or runtime primitive is involved.

| Type | First element | Element types |
|---|---|---|
| `Heap[T]` | Least by `<` | Integers, floats, `str`, types with [`__cmp__`](../language/04-expressions/operators.md#equality-ordering-and-hashing), and tuples of those |
| `HeapBy[T, F]` | The one the comparator puts before all others | Any storable type |

`Heap[T]` uses the element type's own `<`. Collections, classes and enums without
`__cmp__`, and tuples containing unordered fields are rejected at compile time with
"operator `<` does not accept" the type. A scalar NaN element compares false
against everything and leaves the removal order unspecified. Tuples compare
[lexicographically with their components' operators](../language/03-types/tuples.md),
so `Heap[(i64, str)]` orders by priority then text; a NaN component leaves the
removal order unspecified as a scalar NaN does.

`HeapBy(before)` stores a comparator `F: Callable[[&T, &T], bool]`: a named
function or an owned closure. `before(a, b)` returns whether `a` must leave
ahead of `b`; it must be a consistent strict order and must return `False` for
equal elements. Reverse the test for a greatest-first queue. The comparator is
inferred from its signature, as in `HeapBy(urgent)?`. A closure with borrowed
captures cannot be stored.

```plenty
from std.collections import Heap, drain

def main() -> Result[(), AllocError | IoError]:
    mut tasks = Heap[(i64, str)]()?
    tasks.push((3, "write docs"))?
    tasks.push((1, "fix crash"))?
    tasks.push((2, "review"))?
    print(tasks.peek())?
    for priority, name in drain(tasks):
        print(priority, name)?
    Ok(())
```
```output
Option[tuple[i64, str]].Some((1, "fix crash"))
1 fix crash
2 review
3 write docs
```

### Operations

Both types share one interface. `heap` is `Heap[T]` or `HeapBy[T, F]`.

| Operation | Result | Contract |
|---|---|---|
| `Heap[T]()` | `Result[Heap[T], AllocError]` | Construct an empty heap |
| `HeapBy(before)` | `Result[HeapBy[T, F], AllocError]` | Construct an empty heap owning its comparator |
| `heap.with_items(items)` | Same heap type | Consume the heap and an owned `list[T]`. Replace all contents with the list's elements in heap order, preserving the comparator |
| `heap.len()` | `i64` | Observe the element count |
| `heap.is_empty()` | `bool` | Observe whether the count is zero |
| `heap.reserve(additional)` | `Result[(), AllocError]` | Make room for at least `additional: i64` more elements |
| `heap.push(value)` | `Result[(), AllocError]` | Consume a value and insert it |
| `heap.peek()` | `Option[T]` | Copy the first element; copyable `T` only |
| `heap.peek_ref()` | `Option[&T]` | Borrow the first element |
| `heap.pop()` | `Option[T]` | Remove and transfer the first element |
| `heap.push_pop(value)` | `T` | Return the first of the root and the incoming value. On a tie or an empty heap, return the incoming value |
| `heap.replace_top(value)` | `Result[T, T]` | Replace the root and return it as `Ok(old_root)`. An empty heap returns `Err(value)` |
| `heap.clear()` | `()` | Destroy all elements, retaining capacity |
| `drain(heap)` | `Generator[T]` | Consume a `Heap[T]`, yielding elements in removal order |
| `drain_by(heap)` | `Generator[T]` | The same for a `HeapBy[T, F]` |

In-place mutation requires a mutable owner or exclusive reference. On an empty heap,
`pop`, `peek` and `peek_ref` return `Nothing`. `peek` follows the
[copying lookup rule](../facilities/01-builtins/collections.md#copying-and-borrowed-lookup):
it type-checks only for a copyable `T`, and is checked where it is called, so a
heap of class instances uses `peek_ref`. The reference from `peek_ref` borrows
the heap, so the heap cannot change while it is live. There is no `peek_mut`:
changing the first element in place could break the heap order.

Elements that compare equal leave in an unspecified order. For first-in,
first-out ties, store an increasing sequence number in the element and compare
it after the priority.

Both `push_pop` and `replace_top` keep the length fixed. With a min-heap
whose root is 5, `push_pop(3)` returns 3 and leaves 5 in place.
`replace_top(3)` on the same heap returns `Ok(5)` and keeps 3. Use
`push_pop` when the incoming element has to earn a place in the heap, and
`replace_top` when the root has already been selected for removal.

### Ownership and cleanup

A heap owns its elements and moves like any other owner; duplicate it only
with an explicit `copy`. `push` takes ownership, and `pop` transfers it back.
Reordering exchanges rows in place: no element is copied, retained, or dropped
while it is in the heap. References, generators, and unit cannot be elements.

Dropping or clearing a heap destroys the remaining elements once each, in
storage order, not priority order. A `drain` frame owns the heap: abandoning
the frame early destroys the elements not yet yielded.

`with_items` drops the heap's previous elements in storage order and takes
over the incoming list's buffer and capacity. It restores heap order from the
bottom up without copying elements. An empty list produces an empty heap.

A heap holds no OS resource and no shared state. It has no thread-safety
contract of its own; it is an ordinary owned value of its element type.

### Errors and costs

The empty constructors can return `AllocError`. `push` allocates only when the
backing list must grow and `reserve` only when the requested room is missing.
On allocation failure both preserve the existing contents and order, and
`push` drops the incoming value. All other operations, including `with_items`,
`push_pop` and `replace_top`, require no allocation by the heap itself.

| Operation | Time for `n` elements |
|---|---|
| `len`, `is_empty`, `peek`, `peek_ref` | Constant |
| `with_items` | `O(n)` comparisons for the incoming list, plus cleanup of the previous contents |
| `push` | At most `floor(log2 n)` comparisons; a growing push also moves the backing list |
| `pop` | At most `2 * floor(log2 n)` comparisons |
| `push_pop` | Zero comparisons on an empty heap. One comparison on a nonempty heap, followed by at most one `O(log n)` sift down if the root changes |
| `replace_top` | Constant on an empty heap. At most one `O(log n)` sift down on success |
| `clear`, drop | Linear, plus element cleanup |
| Draining all elements | `O(n log n)` comparisons |

Supported target: `x86_64-unknown-linux-gnu`. See the runnable
[priority queue lesson](../../tutorial/07-modules/05-priority-queues.md).

### Limits

`with_items` replaces the entire backing list. Bulk insertion into the existing
contents, merging, indexed access, borrowed iteration, removal of an arbitrary
element and priority updates are unsupported. A comparator must be
infallible. Inconsistent answers give an unspecified order but cannot break
memory safety.

## Acknowledgements

- Python’s [`collections.Counter`](https://docs.python.org/3/library/collections.html#collections.Counter) provides the model for signed counts, zero on missing keys and first-seen ranking ties.
- Modelled on Python's [`heapq`](https://docs.python.org/3/library/heapq.html), which also puts the least element first, and Rust's [`BinaryHeap`](https://doc.rust-lang.org/std/collections/struct.BinaryHeap.html).
