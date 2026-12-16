# Keep a queue with two ends

Use `std.deque.Deque` for queues and breadth-first traversal. Removing the
first element does not shift the remaining elements.

```plenty
from std.deque import Deque

def main() -> Result[(), AllocError | IoError]:
    mut queue = Deque[(i64, i64)]()?
    queue.append((0, 0))?
    queue.append((0, 1))?
    queue.appendleft((-1, 0))?
    print(len(queue))?
    while Some(value) = queue.popleft():
        print(value)?
    print(queue.pop())?
    Ok(())
```
```output
3
(-1, 0)
(0, 0)
(0, 1)
Option[tuple[i64, i64]].Nothing
```

Each test removes one item from the front. `Some(value)` makes that item
available inside the loop, and `Nothing` ends it. The body can append more
items to visit. See [looping while a pattern matches](../../design/language/04-expressions/loops.md#looping-while-a-pattern-matches).

`len(queue)` borrows the queue and calls its shared `len` method, so the
queue remains available for removal. The same spelling works for built-in
collections and standard containers with a shared `len(self) -> i64` method.

Membership needs a separate operation. For example, a cache with a shared
`contains` method supports `key in cache`. A deque has no such method.
See the [collection rules](../../design/facilities/01-builtins/collections.md).

Construction and appending return Result with `AllocError`. End removals
return Option and transfer ownership. Appending takes ownership even on
failure, while the existing queue remains intact. Growth is occasional;
appending within capacity and removing an end allocate nothing. `clear()`
drops all remaining values and retains the buffer for reuse.

See [the module reference](../../design/stdlib/deque.md) for exact operations
and costs. A deque is owned; it has no borrowed iterator or indexed API yet.
