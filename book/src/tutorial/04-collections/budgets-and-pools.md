# Cap memory with a budget or a pool

A [custom provider](../../design/stdlib/alloc.md#custom-providers) decides where
storage comes from. `std.alloc` supplies two providers written in Plenty:

- `alloc.budget(parent, max_bytes)` caps the bytes a task holds at once.
- `alloc.pool(parent, max_bytes, max_blocks)` reserves one region at startup
  and serves storage from it, so later construction never reaches the system
  allocator.

Both return an ordinary `Allocator`, so the
[selected constructors](allocation.md) work with them unchanged.

## Limit the bytes one task holds

A server can give each request a budget. Put `with use(&request):` around
the calls that should share it. The helper uses ordinary list syntax and
needs no allocator parameter.

```plenty
import std.alloc as alloc

def load(count: i64) -> Result[list[i64], AllocError]:
    mut rows = list[i64].with_capacity(count)?
    for i in range(count):
        rows.append(i)?
    Ok(rows)

def main() -> Result[(), AllocError | IoError]:
    request = alloc.budget(&alloc.system(), 8192)?
    first = with use(&request):
        load(600)?
    with use(&request):
        print(load(600).is_err())?
        drop(first)
        second = load(600)?
        print(len(second))?
    Ok(())
```

```output
True
600
```

The first list outlives its block. Its 600 integers need 4,800 bytes plus
metadata, so two such lists cannot fit at once. Dropping `first` returns
its storage to the budget and the retry succeeds.

Leaving the block restores the previous default, even on an early return.
Growing `first` outside the block would charge the same budget. Moving
an element into a list leaves the element's own storage where it was.
See [scoped selection](../../design/stdlib/alloc.md#scoped-selection) for limits.

Call `request.share()` to give the same budget to several collections. A
budget whose parent is another budget enforces both limits, for example one
for the server and one for each request. Creating a budget makes two small
allocations through its parent, so it is fallible, and a limit of zero
refuses everything.

## Budget a ranking

You can bound the cost of a query on a larger [counter](dictionaries.md#count-frequencies).
Here the budget covers the two returned rows and the temporary work needed
to choose and order them. The counter and its input use ordinary storage.

```plenty
import std.alloc as alloc
from std.collections import Counter

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut votes = Counter[str]()?
    votes.update(&["blue", "red", "green", "red"]?)?
    query = alloc.budget(&alloc.system(), 4096)?
    leaders = votes.most_common_in(&query, limit=2)?
    drop(query)
    print(leaders)?
    Ok(())
```

```output
[("red", 2), ("blue", 1)]
```

Blue wins the tie with green because it appeared first. The list keeps
the budget alive after the local handle is dropped.

## Reserve storage at startup

A pool asks its parent for everything once: a region of `max_bytes`, and
bookkeeping for at most `max_blocks` blocks. After that, building a collection
from it takes a block from the region and dropping the collection returns the
block for reuse:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    root = alloc.system()
    # 64 KiB and at most 16 blocks, reserved once.
    slots = alloc.pool(&root, 65536, 16)?
    mut total = 0
    for batch in range(1000):
        mut pending = slots.list_with_capacity[i64](64)?
        for i in range(64):
            pending.append(i)?
        total += len(pending)
    print(total)?
    mut held: list[list[i64]] = []?
    while True:
        match slots.list_with_capacity[i64](1000):
            case Ok(storage):
                held.append(storage)?
            case Err(error):
                print(len(held), "lists, then", error)?
                break
    Ok(())
```

```output
64000
5 lists, then AllocError.OutOfMemory
```

The 1,000 batches reuse the same few blocks. The held lists stop at five
because of the block count, not the bytes: each list takes three blocks, two
for its bookkeeping and one for its elements, and five lists use 40 KiB of
the 64 KiB. A pool also refuses a request when its free space is split into
pieces too small for it, or when the request needs an alignment above 64
bytes. It never asks the system again.

A pool suits storage whose size is known when it is built, such as a
[`FixedList`](fixed-lists.md): `alloc.FixedList[i64].with_capacity(64)?` inside `with use(&slots):` takes its storage
from the pool and never grows. An ordinary list from a pool can still grow,
but each growth takes a new block. A released block is reused whole, for a
request of its size or a smaller one, so many small blocks never combine to
serve a larger request.

See [budgets and pools](../../design/stdlib/alloc.md#budgets-and-pools) for
the exact counting, the pool's size classes and its alignment limit.

## Reuse temporary storage

Suppose each batch needs a list but the caller only wants a count.
Reserve one workspace and start a fresh batch on each iteration.
A helper can use the same list syntax it uses elsewhere.

```plenty
def batch(n: i64) -> Result[list[i64], AllocError]:
    [i for i in range(n)]

def main() -> Result[(), AllocError | IoError]:
    with scratch_space(4096)?:
        for n in range(2, 5):
            count = with scratch()?:
                rows = batch(n)?
                len(rows)
            print(count)?
    Ok(())
```
```output
2
3
4
```

The count survives the reset because it owns no storage. To keep the
list, use `promote(rows)?` as the block's final expression. This copies
the list into the enclosing allocator and can fail. For a single batch
use [`with scratch(4096)?:`](../../design/stdlib/alloc.md#isolated-scratch-storage)
without a workspace.
