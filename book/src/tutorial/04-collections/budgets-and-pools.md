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

A server can give each request a budget. Everything built from it counts
against the limit; dropping an owner gives its bytes back:

```plenty
import std.alloc as alloc

def load(out: &alloc.Allocator, count: i64) -> Result[list[i64], AllocError]:
    mut rows = out.empty_list[i64]()?
    for i in range(count):
        rows.append(i)?
    Ok(rows)

def main() -> Result[(), AllocError | IoError]:
    server = alloc.system()
    request = alloc.budget(&server, 8192)?
    first = load(&request, 200)?
    match load(&request, 500):
        case Ok(rows):
            print("loaded", len(rows))?
        case Err(error):
            print("refused:", error)?
    drop(first)
    second = load(&request, 500)?
    print("loaded", len(second))?
    Ok(())
```

```output
refused: AllocError.OutOfMemory
loaded 500
```

The second `load` fails when growing its list would pass 8,192 bytes, and
`?` drops the partial list. A refusal never reaches the parent. A list
whose growth is refused keeps its elements, as with any allocator.

The budget counts what its parent is asked for, including each block's
private metadata, so 8,192 bytes hold fewer than 1,024 `i64` values. It
counts only storage built from it: an element constructed the ordinary way,
such as a string inside the list, uses system storage.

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
[`FixedList`](fixed-lists.md): `slots.fixed_list[i64](64)?` takes its storage
from the pool and never grows. An ordinary list from a pool can still grow,
but each growth takes a new block. A released block is reused whole, for a
request of its size or a smaller one, so many small blocks never combine to
serve a larger request.

See [budgets and pools](../../design/stdlib/alloc.md#budgets-and-pools) for
the exact counting, the pool's size classes and its alignment limit.
