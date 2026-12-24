# Take the most urgent item first

Import `Heap` from `std.collections` for a priority queue. `pop` always removes
the least element, however the elements were pushed.

```plenty
from std.collections import Heap

def main() -> Result[(), AllocError | IoError]:
    mut times = Heap[i64]()?
    for time in [40, 10, 30, 20]?:
        times.push(time)?
    print(times.peek(), times.len())?
    while not times.is_empty():
        match times.pop():
            case Some(value):
                print(value)?
            case Nothing:
                break
    print(times.pop())?
    Ok(())
```

```output
Option[i64].Some(10) 4
10
20
30
40
Option[i64].Nothing
```

Construction and `push` return `Result` with `AllocError`. `pop` returns
`Option` and transfers the element. `peek` returns a copy of the first element
without removing it, or `Nothing` when the heap is empty.

`Heap` orders integers, floats, strings, and any class that
[defines its order](../06-data/operators.md#give-a-type-an-order) with
`__cmp__`. The least element leaves first, so `reverse` the comparison to take
the highest priority first:

```plenty
from std.collections import Heap

class Job:
    priority: i64
    name: str

    def __cmp__(self, other: &Job) -> Order:
        self.priority.compare(&other.priority).reverse()

def main() -> Result[(), AllocError | IoError]:
    mut jobs = Heap[Job]()?
    jobs.push(Job(1, "sweep"))?
    jobs.push(Job(9, "deploy"))?
    jobs.push(Job(5, "review"))?
    match jobs.peek_ref():
        case Some(job):
            print("next:", job.name)?
        case Nothing:
            pass
    while not jobs.is_empty():
        match jobs.pop():
            case Some(job):
                print(job.priority, job.name)?
            case Nothing:
                break
    Ok(())
```

```output
next: deploy
9 deploy
5 review
1 sweep
```

The heap owns its jobs; `pop` moves one out without copying it. A `Job` cannot
be copied, so `peek` is rejected for this heap; `peek_ref` borrows the first job
instead, as in [returning a borrow that may be absent](../06-data/borrowing-methods.md#return-a-borrow-that-may-be-absent).
The heap cannot change while that borrow is in use. Elements that
compare equal leave in no promised order.

## Order one queue differently

Use `HeapBy` when a queue needs an order other than the type's own, or when the
type has none. It takes a function that says which of two elements leaves first:

```plenty
from std.collections import HeapBy

class Job:
    minutes: i64
    name: str

def shorter(a: &Job, b: &Job) -> bool:
    a.minutes < b.minutes

def main() -> Result[(), AllocError | IoError]:
    mut jobs = HeapBy(shorter)?
    jobs.push(Job(30, "deploy"))?
    jobs.push(Job(5, "sweep"))?
    match jobs.pop():
        case Some(job):
            print(job.name)?
        case Nothing:
            pass
    Ok(())
```

```output
sweep
```

See [the module reference](../../design/stdlib/collections.md) for costs and limits.

## Keep the three highest scores

When scores arrive one at a time, the smallest of the three leaders is the
one a new score has to beat. An ordinary min-heap keeps that score at the
root. Build it from the first three scores, then call `push_pop` for each
new arrival.

```plenty
from std.collections import Heap, drain

def main() -> Result[(), AllocError | IoError]:
    first_scores = [72, 81, 65]?
    mut leaders = Heap[i64]()?.with_items(first_scores)
    for score in [70, 95, 60, 88]?:
        drop(leaders.push_pop(score))
    for score in drain(leaders):
        print(score)?
    Ok(())
```

```output
81
88
95
```

`with_items` reuses the list's storage. Each `push_pop` returns the score to
discard, so the heap holds exactly three scores throughout the input loop.
`drain` then yields the leaders from lowest to highest. To keep the three
lowest scores, use `HeapBy` with a greatest-first comparator and `drain_by`.
