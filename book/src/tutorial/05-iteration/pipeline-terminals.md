# Count, sum, and test pipeline items

Use a terminal when the answer is a single value. To count the sixes in a
series of rolls, borrow the list and compare its items by value.

```plenty
def main() -> Result[(), AllocError | IoError]:
    rolls = [3, 6, 2, 6, 6, 1]?
    print(iter(&rolls).filter_value(6).count())?
    Ok(())
```

```output
3
```

`filter_value(6)` keeps each six and `count()` counts the survivors.
For a computed comparison value, `filter_value(&wanted)` borrows it until
the pipeline ends. For booleans, `filter_value()` keeps the true items.

The value must have the item's type. There is no implicit conversion, and the
no-argument form works only for `bool` items:

```plenty-error
def main() -> Result[(), AllocError | IoError]:
    rolls = [3, 6]?
    print(iter(&rolls).filter_value("6").count())?
    Ok(())
```

```error
filter_value compares &i64 items with a str value; it requires i64 or &i64
```

## Add up and find extremes

`sum()`, `min()`, and `max()` read numeric items directly. Here each terminal borrows the same rolls:

```plenty
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    rolls = [3, 6, 2, 6, 6, 1]?
    print(iter(&rolls).sum()?, iter(&rolls).min(), iter(&rolls).skip(4).max())?
    none: list[i64] = []?
    print(iter(&none).sum()?, iter(&none).max().unwrap_or(0))?
    Ok(())
```

```output
24 Option[i64].Some(1) Option[i64].Some(6)
0 0
```

These terminals read borrowed numbers by value.
`sum()` gives zero for no items. To include an opening balance, pass it as
the start, as in `iter(&rolls).sum(10)?`. Integer overflow returns `OverflowError[i64]`,
handled with `?` here; floating-point sums retain IEEE behavior.
`min()` and `max()` return an `Option`, `Nothing` for no items. They
accept numbers and `str` and keep the first of equal items. The
[terminal reference](../../design/language/09-iteration/06-pipelines.md#terminals)
covers floating-point extremes and the full set of terminals.

## Test boolean items

`any()` reports whether at least one item is `True`, and `all()` whether every
item is. Both stop as soon as they know the answer:

```plenty
def positive(values: &list[i64]) -> Generator[bool]:
    for value in values:
        yield *value > 0

def main() -> Result[(), AllocError | IoError]:
    present = [True, False, True]?
    print(iter(&present).any(), iter(reversed(&present)).all())?
    numbers = [2, -1, 3]?
    print(positive(&numbers).any(), positive(&numbers).all())?
    none: list[bool] = []?
    print(iter(&none).any(), iter(&none).all())?
    Ok(())
```

```output
True False
True False
False True
```

The generator computes each comparison only when advanced, so `all()` stops at
`-1` and never tests `3`; its frame is cleaned up when the method returns.
For no items, `any()` gives `False` and `all()` gives `True`.

Without an argument, these methods need `bool` items: numbers and text have no
implicit truth value. To test other items, pass a predicate function; that
form is taught in
[Reduce a borrowed collection with a pipeline](../10-functions/pipelines.md).
