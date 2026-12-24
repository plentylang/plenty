# std.order

`Order` is the answer of a three-way comparison. It is a
[prelude name](../language/02-source/names.md), so a program uses it without an
import; `std.order` exports the same enum for a module that declares its own
`Order`.

```plenty
class Task:
    priority: i64
    name: str

    def __cmp__(self, other: &Task) -> Order:
        # Highest priority first, then by name.
        self.priority.compare(&other.priority).reverse().then(self.name.compare(&other.name))

def main() -> Result[(), AllocError | IoError]:
    mut tasks = [Task(1, "sweep"), Task(5, "deploy"), Task(5, "build")]?
    tasks.sort()
    for task in &tasks:
        print(task.priority, task.name)?
    Ok(())
```
```output
5 build
5 deploy
1 sweep
```

## Interface

`Order` is a `@copy` enum with the variants `Order.Less`, `Order.Equal` and
`Order.Greater`.

| Operation | Result | Contract |
|---|---|---|
| `a.compare(&b)` | `Order` | Defined for integers, floats, `str`, types with `__cmp__`, tuples of those, and [`Decimal`](decimal.md) |
| `order.reverse()` | `Order` | Swap `Less` and `Greater` |
| `order.then(next: Order)` | `Order` | `next` when `order` is `Equal`, otherwise `order` |

`compare` uses the same total order as `sort`, including for signed zero and NaN.
[Equality, ordering and hashing](../language/04-expressions/operators.md#equality-ordering-and-hashing)
gives the rules for `__cmp__`.

`then` evaluates its argument before the call. When the second comparison is
expensive, return early instead:

```plenty fragment
order = self.name.compare(&other.name)
if order != Order.Equal:
    return order
self.contents.compare(&other.contents)
```

Nothing here allocates or fails.
