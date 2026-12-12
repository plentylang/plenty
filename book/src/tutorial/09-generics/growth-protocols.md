# Grow any kind of list, set or dictionary

A function that only reads a list takes a [slice view](../04-collections/slices.md),
which every kind of list provides. A function that adds to a caller's
collection needs more: it must call `append`, and the result of `append`
differs. An ordinary `list` can run out of memory, a
[`FixedList`](../04-collections/fixed-lists.md) or
[`StaticList`](../04-collections/static-lists.md) can run out of room.

`std.alloc` provides three protocols for this: `ListLike[T]`, `SetLike[T]` and
`DictLike[K, V]`. Each has an [associated type](associated-types.md) `Error`,
determined by the collection's own methods.

## Append to any kind of list

A sensor reader appends each reading to the caller's list. The readings come
from a borrowed view here in place of live hardware:

```plenty
from std.alloc import CapacityError, FixedList, ListLike, StaticList

def record[L: ListLike[i64]](out: &mut L, readings: &[i64]) -> Result[i64, L.Error]:
    for reading in readings:
        out.append(*reading)?
    Ok(out.len())

def main() -> Result[(), AllocError | IoError]:
    readings = [21, 22, 23]?

    mut all: list[i64] = []?
    print(record(&mut all, &readings)?)?

    mut recent = FixedList[i64].with_capacity(2)?
    match record(&mut recent, &readings):
        case Ok(count):
            print(count)?
        case Err(CapacityError.Full(reading)):
            print("no room for", reading)?

    mut inline = StaticList[i64, 4]()
    print(record(&mut inline, &readings).is_ok())?
    print(all, recent, inline)?
    Ok(())
```
```output
3
no room for 23
True
[21, 22, 23] [21, 22] [21, 22, 23]
```

For `list[i64]`, `L.Error` is `AllocError`, so `?` in `main` propagates it
like any other allocation failure: the caller never sees a capacity error.
For `FixedList[i64]` and `StaticList[i64, 4]` it is `CapacityError[i64]`,
which gives back the reading that did not fit. Readings appended before the
failure stay in the list.

The compiler makes a separate copy of `record` for each collection type, so
the call costs the same as calling `append` directly.

## Add the function's own errors

A function often has failures of its own besides the collection's. Combine
them in a generic error enum with a variant holding `L.Error`. A union such as
`L.Error | BadReading` is not accepted:

```plenty
from std.alloc import CapacityError, ListLike, StaticList

enum RecordError[E]:
    Negative(i64)
    Store(E)

def record[L: ListLike[i64]](out: &mut L, readings: &[i64]) -> Result[(), RecordError[L.Error]]:
    for reading in readings:
        if *reading < 0:
            return Err(RecordError[L.Error].Negative(*reading))
        match out.append(*reading):
            case Ok(_):
                pass
            case Err(e):
                return Err(RecordError[L.Error].Store(e))
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut all: list[i64] = []?
    match record(&mut all, &[4, -1]?):
        case Ok(_):
            pass
        case Err(RecordError.Negative(value)):
            print("negative reading", value)?
        case Err(RecordError.Store(error)):
            return Err(error)

    mut inline = StaticList[i64, 1]()
    match record(&mut inline, &[4, 5]?):
        case Ok(_):
            pass
        case Err(RecordError.Negative(value)):
            print("negative reading", value)?
        case Err(RecordError.Store(CapacityError.Full(value))):
            print("no room for", value)?
    print(all, inline)?
    Ok(())
```
```output
negative reading -1
no room for 5
[4] [4]
```

For the ordinary list, `RecordError.Store` holds an `AllocError`, which
`main` returns with `Err(error)`. Nothing has to translate it.

## Sets and dictionaries

`SetLike[T]` requires `add`, `insert` and `len`; `insert` reports whether the
value was new. `DictLike[K, V]` requires `insert`, `pop` and `len`.

A protocol cannot require a method that returns a reference, so `DictLike`
has no `get_or_insert` and a generic function cannot update a value in place
as the [dictionaries lesson](../04-collections/dictionaries.md) does with
`*counts.get_or_insert(word, 0)? += 1`. Take the old value out with `pop` and
insert the new one instead. This works for any value type, but the key moves
to the end of the iteration order:

```plenty
from std.alloc import CapacityError, DictLike, FixedDict, SetLike, StaticSet

def count_new[S: SetLike[str]](seen: &mut S, words: list[str]) -> Result[i64, S.Error]:
    mut fresh = 0
    for word in words:
        if seen.insert(word)?:
            # At most one per word, so it cannot overflow.
            fresh = unchecked:
                fresh + 1
    Ok(fresh)

def tally[D: DictLike[str, i64]](counts: &mut D, words: list[str]) -> Result[(), D.Error]:
    for word in words:
        n = match counts.pop(&word):
            case Some(n):
                n
            case Nothing:
                0
        # A count never exceeds the number of words, so it cannot overflow.
        next = unchecked:
            n + 1
        counts.insert(word, next)?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut seen: set[str] = set[str].new()?
    print(count_new(&mut seen, ["to", "be", "or", "to"]?)?)?
    mut small = StaticSet[str, 2]()
    match count_new(&mut small, ["to", "be", "or", "to"]?):
        case Ok(fresh):
            print(fresh)?
        case Err(CapacityError.Full(word)):
            print("no room for", word)?

    mut counts: dict[str, i64] = {}?
    tally(&mut counts, ["to", "be", "or", "to"]?)?
    mut bounded = FixedDict[str, i64].with_capacity(8)?
    match tally(&mut bounded, ["to", "be", "or", "to"]?):
        case Ok(_):
            pass
        case Err(CapacityError.Full((word, _))):
            print("no room for", word)?
    print(counts, bounded)?
    Ok(())
```
```output
3
no room for or
{"be": 1, "or": 1, "to": 2} {"be": 1, "or": 1, "to": 2}
```

The functions take the words by value and move each one into the collection.
Copying a borrowed `str` instead would allocate, and that `AllocError` cannot
travel in `S.Error` when `S.Error` is a `CapacityError`: give such a function
an error enum with a separate variant, as in
[Add the function's own errors](#add-the-functions-own-errors).

A class of your own satisfies these protocols when it has the same methods, so
it can stand in for a builtin collection. The
[growth protocols reference](../../design/stdlib/alloc.md#growth-protocols)
lists the requirements, and
[choosing a collection](../../design/stdlib/alloc.md#choose-storage-for-a-task)
compares the three kinds.
