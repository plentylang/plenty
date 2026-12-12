# Limit how many values a list holds

An ordinary list grows when it runs out of room, until the allocator refuses.
Sometimes the limit is the point: a queue should hold at most 64 pending
requests, and a full queue should turn work away rather than use more memory.
[`FixedList`](../../design/stdlib/alloc.md#fixed-capacity-lists) from
`std.alloc` is a list whose capacity is chosen once:

```plenty
from std.alloc import FixedList, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut queue = FixedList[str].with_capacity(2)?
    for name in ["ada", "bo", "cy"]?:
        match queue.append(name):
            case Ok(_):
                pass
            case Err(CapacityError.Full(rejected)):
                print(f"queue full, turning away {rejected}"?)?
    print(queue, len(queue), queue.remaining())?
    Ok(())
```

```output
queue full, turning away cy
["ada", "bo"] 2 0
```

`FixedList[str].with_capacity(2)?` is the only step that allocates, so only it
returns an `AllocError`. After that, `append` returns
`Result[(), CapacityError[str]]`. When the list is full, the `Full` variant
gives the rejected value back, so the caller decides what happens to it: here
it reports the name and continues, which is how a server sheds load. An
ordinary list's failed `append` drops the value instead.

`insert(index, value)` also gives the value back: in `Full` when the list is
full, or in `IndexError.OutOfRange` when `index` is outside `-len()..=len()`.
The index is checked first. An ordinary list's `insert` traps on such an
index instead.

`with_capacity` is called on the class, `FixedList[str]`, not on a value.
A capacity of zero is valid and the list is always full; a negative one
returns `AllocError.CapacityOverflow`.

## Read and change it like a list

`capacity()` is exactly the requested capacity. `remaining()` and `is_full()`
report the room left. `pop`, `get`, `get_ref`, `get_mut`, `count`, `find`,
`rfind`, `sort`, `clear`, `swap`, `reverse`, `in` and `==` work as for a list,
and none of them allocate, so a cleared list can be refilled without
new storage. Borrowing a `FixedList` gives a
[slice view](../../design/language/04-expressions/slices.md#slice-views), so
indexing, loops and functions that take `&[T]` accept it:

```plenty
from std.alloc import FixedList

def total(values: &[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for value in values:
        sum += *value
    Ok(sum)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut readings = FixedList[i64].with_capacity(3)?
    for value in [4, 8, 15]?:
        readings.append(value).unwrap()
    readings[0] = 5
    print(readings[-1], total(&readings)?, total(&readings[1:])?)?
    readings.clear()
    print(readings.is_empty(), readings.capacity())?
    Ok(())
```

```output
15 28 23
True 3
```

`total` is the checked sum from
[borrowing part of a list](element-borrows.md#borrow-part-of-a-list); it takes the `FixedList` as a view
unchanged. `readings.append(value).unwrap()` is safe here because three values fit in a
capacity of three; a fourth would trap. Handle the `Err` whenever the list
might be full.

`extend(other)` either moves every element of `other` in or, if they do not
all fit, returns `other` unchanged. `reserve(n)` checks for room and never
allocates. `copy(queue)?` makes a new `FixedList` with the same capacity.

The [`std.alloc` reference](../../design/stdlib/alloc.md#fixed-capacity-lists)
lists every operation and gives the current
[limits](../../design/stdlib/alloc.md#current-boundaries). Its
[growth protocols](../../design/stdlib/alloc.md#growth-protocols) section
shows one generic function that grows both a `list` and a `FixedList`, which
the [growth protocols lesson](../09-generics/growth-protocols.md) teaches.
