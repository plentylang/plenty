# Build and update a list

A list contains values of one type. Use `list[T]` in signatures and annotations.
An empty list needs an annotation or a typed constructor such as `list[i64]()`.

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut original: list[i64] = [10, 20]?
    mut changed = copy(original)?
    changed.append(30)?
    changed[0] = 99
    print(original)?
    print(changed)?
    print(changed[-1])?
    print(len(changed))?
    Ok(())
```

```output
[10, 20]
[99, 20, 30]
30
3
```

`copy(original)?` makes an independent list. Updates happen in place and
require a `mut` owner. `append` grows the list; indexed assignment replaces
an existing element. Negative indices count from the end, and an out-of-range
read or assignment traps.

List construction, copying, and growth return allocation
[results](../03-absence/index.md), handled here with `?`.

`insert(index, value)` places a value at a position and moves later elements
up one place. An index equal to the length appends. Negative indices count
from the end, as for reads. Using `?` here propagates two possible errors.
Growth can fail with `AllocError`, and an invalid position returns the
unused value in `IndexError.OutOfRange`.

```plenty
def main() -> Result[(), AllocError | IndexError[str] | IoError]:
    mut letters = ["b", "d"]?
    letters.insert(0, "a")?
    letters.insert(2, "c")?
    letters.insert(len(letters), "e")?
    print(letters)?
    Ok(())
```

```output
["a", "b", "c", "d", "e"]
```

Use `match` if you have a fallback. Here an invalid position means the
name goes at the end of the queue. A storage failure still propagates.

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut queue = ["Ada"]?
    match queue.insert(3, "Lin"):
        case Ok(_):
            pass
        case Err(IndexError.OutOfRange(name)):
            queue.append(name)?
        case Err(AllocError.OutOfMemory):
            return Err(AllocError.OutOfMemory)
        case Err(AllocError.CapacityOverflow):
            return Err(AllocError.CapacityOverflow)
    print(queue)?
    Ok(())
```

```output
["Ada", "Lin"]
```

See [list insertion](../../design/facilities/01-builtins/lists.md#insertion)
for the full contract.

Collections can nest. Update an inner list directly through its indices:

```plenty
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut rows = [[1, 2]?, [3]?]?
    rows[0][-1] += 7
    print(rows)?
    Ok(())
```

```output
[[1, 9], [3]]
```

Nested assignment does not copy or allocate the containing lists.
Numeric elements support augmented assignment such as `+=` too. Each target
index runs once before the right side, which may read the list but cannot change
or resize it during the update. A failed right-side result leaves the element
unchanged.
Indices can be expressions, including elements of another list:

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut values = [30, 10, 20]?
    order = [1, 2, 0]?
    print(values[order[0]])?
    values[order[2]] = 31
    print(values)?
    Ok(())
```

```output
10
[31, 10, 20]
```
