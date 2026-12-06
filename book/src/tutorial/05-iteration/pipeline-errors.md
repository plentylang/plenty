# Handle errors in a pipeline

## Collect the successful values or return the first error

A sensor export contains one reading per line. Blank lines are separators.
Every other line must parse as an integer, including zero.

```plenty
def nonempty(line: &str) -> bool:
    *line != ""

def reading(line: &str) -> Result[i64, ParseError]:
    i64.parse(line)

def readings(lines: &list[str]) -> Result[list[i64], ParseError | AllocError]:
    iter(lines).filter(nonempty).map(reading).try_collect()

def main() -> Result[(), ParseError | AllocError | IoError]:
    lines = ["18", "", "0", "24"]?
    print(readings(&lines)?)?
    Ok(())
```

```output
[18, 0, 24]
```

After `filter(nonempty)`, the items are still borrowed lines. After
`map(reading)`, each item is a `Result[i64, ParseError]`.
`try_collect()` appends the value inside each `Ok`. On the first `Err` it
stops, releases the partial list, and returns the parse error. It can also
return an allocation error. The return type of `readings` chooses the list
type, and the caller's `?` propagates either failure.

Use ordinary `collect()` on those mapped items when you want to examine
*every* parse outcome: the collection then holds a `Result` for each line.

## Make a fallible selection

Suppose you need the original text of each reading over a limit, including
any leading zeros. Testing a line can now fail. A `filter` predicate must
return `bool`. Use a loop to propagate a failed test and keep the original
line only when the test succeeds.

```plenty
def over_limit(line: &str) -> Result[bool, ParseError]:
    Ok(i64.parse(line)? > 20)

def alerts(lines: &list[str]) -> Result[list[str], ParseError | AllocError]:
    mut selected: list[str] = []?
    for line in lines:
        if over_limit(line)?:
            selected.append(*line)?
    Ok(selected)

def main() -> Result[(), ParseError | AllocError | IoError]:
    sample = ["018", "024", "30"]?
    print(alerts(&sample)?)?
    # This export is malformed. Show the caller receiving its error.
    malformed = ["024", "broken", "31"]?
    match alerts(&malformed):
        case Err(ParseError.Invalid):
            print("invalid reading")?
        case Err(error):
            return Err(error)
        case Ok(values):
            print(values)?
    Ok(())
```

```output
["024", "30"]
invalid reading
```

Returning `False` on a parse error would silently discard malformed input.
The same loop pattern works after a fallible map: loop over the mapped
results, bind `value = result?`, then test the unwrapped value.

## Accumulate without building a list

If the caller needs only a total, `try_fold` lets one callback parse and add
each reading. Either operation can fail. The callback returns the new total
on success, and the terminal stops as soon as the callback returns an error.

```plenty
def add_reading(total: i64, line: &str) -> Result[i64, ParseError | OverflowError[i64]]:
    Ok(total + i64.parse(line)?)

def main() -> Result[(), ParseError | OverflowError[i64] | AllocError | IoError]:
    lines = ["18", "0", "24"]?
    print(iter(&lines).try_fold(0, add_reading)?)?
    Ok(())
```

```output
42
```

For a fallible action that returns `Ok(())` per item, use
[`try_for_each`](../../design/language/09-iteration/06-pipelines.md#terminals).
