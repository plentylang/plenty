# Keep a bounded list inline

A [`FixedList`](fixed-lists.md) allocates its storage once, so creating one
can fail. When the limit is small and known while you write the program,
[`StaticList[T, N]`](../../design/stdlib/alloc.md#static-lists) from
`std.alloc` keeps the storage inside the value, like an
[array](arrays.md), but holds anywhere from zero to `N` elements:

```plenty
from std.alloc import StaticList, CapacityError

class Parser:
    pending: StaticList[str, 2]

def main() -> Result[(), AllocError | IoError]:
    mut parser = Parser(StaticList[str, 2]())
    for token in ["(", "x", ")"]?:
        match parser.pending.append(token):
            case Ok(_):
                pass
            case Err(CapacityError.Full(rejected)):
                print(f"too many pending tokens, dropping {rejected}"?)?
    print(parser.pending, len(parser.pending), parser.pending.capacity())?
    match parser.pending.pop():
        case Some(last):
            print("took", last)?
        case Nothing:
            pass
    print(parser.pending.remaining())?
    Ok(())
```

```output
too many pending tokens, dropping )
["(", "x"] 2 2
took x
1
```

`StaticList[str, 2]()` returns the list itself, not a `Result`: nothing is
allocated, so nothing can fail. The capacity `2` is part of the type, as an
array's length is. Every other operation is a `FixedList` operation with the
same result: `append` gives a rejected value back in `CapacityError.Full`,
and indexing, `for`, views and `copy` work the same way.

## Moves copy the storage

Moving, returning or passing a `StaticList` by value copies all `N` slots,
used or not, as for an array. Borrowing it copies nothing, so pass a large one
as `&xs` or `&mut xs`:

```plenty
from std.alloc import StaticList

def total(values: &[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for value in values:
        sum += *value
    Ok(sum)

def fill(readings: &mut StaticList[i64, 64], count: i64) -> ():
    for i in range(count):
        if readings.append(i).is_err():
            return

def main() -> Result[(), IoError | OverflowError[i64]]:
    mut readings = StaticList[i64, 64]()
    fill(&mut readings, 100)
    print(len(readings), total(&readings)?)?
    Ok(())
```

```output
64 2016
```

`fill` borrows the list, so its 64 slots stay where they are. It stops at the
first rejected `append`, so values past the 64th are dropped. `total` takes it
as a view, exactly as it would take a `FixedList` or a `list`. The storage
must fit the 65,536-byte inline limit; a larger capacity is a compile error
that suggests `FixedList`.
