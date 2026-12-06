# Take one item, then continue

`next` takes one item from a pipeline, as it does from a generator. The
pipeline keeps its place, so a loop or final method afterwards continues with
the remaining items:

```plenty
def main() -> Result[(), AllocError | IoError]:
    lines = ["name,score", "ada,3", "bob,5"]?
    mut rows = iter(&lines)
    match next(rows):
        case Some(header):
            print("columns:", header)?
        case Nothing:
            print("no header")?
    for number, row in rows.enumerate(1):
        print(number, row)?
    Ok(())
```

```output
columns: name,score
1 ada,3
2 bob,5
```

The binding needs `mut` because `next` advances it. `iter(&lines)` borrows the
list, so `next` returns `Option[&str]`: `header` borrows from `lines`, which
cannot change while `header` is in use. Over an owned source, such as
`iter(lines)`, `next` returns owned items. Once `next` returns `Nothing`, the
pipeline stays empty.

## Lend a pipeline to a function

A function can take a pipeline as `&mut Iter[T]` and consume part of it. The
caller lends it with `&mut` and continues after the items the function took:

```plenty
def print_header(rows: &mut Iter[str]) -> Result[(), AllocError | IoError]:
    match next(rows):
        case Some(header):
            print("columns:", header)?
        case Nothing:
            print("no header")?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    lines = ["name,score", "", "ada,3", "bob,5"]?
    mut rows = iter(lines).filter(def(line: &str) -> bool: line != "")
    print_header(&mut rows)?
    print(rows.count(), "rows")?
    Ok(())
```

```output
columns: name,score
2 rows
```

The function can also loop over `rows` and `break` or return early; the rest
stays with the caller. It cannot keep or return the pipeline.

A pipeline over a borrowed list yields references, written `&mut Iter[&str]`
here. The function can use each item while it runs, but cannot return one,
because the caller lent the list only for the call:

```plenty
def greet_first(names: &mut Iter[&str]) -> Result[(), IoError]:
    for name in names:
        print("hello", name)?
        break
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    names = ["ada", "bob", "ada", "cal"]?
    mut adas = iter(&names).filter_value("ada")
    greet_first(&mut adas)?
    print(adas.count(), "more")?
    print(len(names))?
    Ok(())
```

```output
hello ada
1 more
4
```

A lent pipeline whose callbacks borrow local values
needs those closures written inside the adapter calls; see
[Lend a pipeline whose callbacks borrow](../10-functions/pipelines.md#lend-a-pipeline-whose-callbacks-borrow).

## Advance a generator with adapters

Generators have the same methods without `iter`:

```plenty
def countdown(start: i64) -> Generator[i64]:
    mut remaining = start
    while remaining > 0:
        yield remaining
        # The loop proves 1 <= remaining <= i64.MAX.
        unchecked:
            remaining -= 1

def main() -> Result[(), AllocError | IoError]:
    last: list[i64] = countdown(10).skip(7).collect()?
    print(last)?
    Ok(())
```

```output
[3, 2, 1]
```

`skip` still advances the generator past the first seven values; it only
discards them.
