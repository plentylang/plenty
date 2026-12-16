# Borrow elements while iterating

To clean up each line for the current iteration, put `mut` before its name.
Each pass starts with a new line. The loop consumes the list.

```plenty
def main() -> Result[(), AllocError | IoError]:
    lines = [" tea ", " coffee "]?
    for mut line in lines:
        line = line.strip()?
        print(line)?
    Ok(())
```
```output
tea
coffee
```

To change the elements in the list itself, declare the list `mut` and loop
over `&mut numbers`. Here `number` stays bound to the same element during
each pass and `*number` writes to it.

```plenty
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut numbers = [10, 20]?
    for number in &mut numbers:
        *number = *number + 2
    print(numbers)?
    mut groups = [[1]?, [2, 3]?]?
    for group in &mut groups:
        group.append(4)?
    print(groups)?
    Ok(())
```
```output
[12, 22]
[[1, 4], [2, 3, 4]]
```

Use `&items` when inspection is enough. It gives shared references
even for integers and strings. See [mutable loop bindings](../../design/language/09-iteration/01-iterables.md#mutable-loop-bindings)
for all six combinations.
During a shared or exclusive borrow, the outer list cannot grow, shrink or
move. After the loop, the owner is available again.
