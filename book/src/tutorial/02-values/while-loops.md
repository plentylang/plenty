# Repeat until a condition changes

In `while condition:`, the condition must
be `bool`, and it is checked before every iteration, including the first:

```plenty
def main() -> Result[(), IoError | OverflowError[i64]]:
    mut remaining = 3
    while remaining > 0:
        print(remaining)?
        remaining = remaining - 1
    print("go")?
    Ok(())
```

```output
3
2
1
go
```

A `while` loop can also test a pattern. For example,
`while Some(item) = queue.popleft():` repeats as long as an item is available.
See [processing a queue](../04-collections/deque.md).

`continue` skips the rest of the current iteration. `break` exits the loop:

```plenty
def main() -> Result[(), IoError | OverflowError[i64]]:
    mut n = 0
    while True:
        n = n + 1
        if n % 2 == 0:
            continue
        if n > 5:
            break
        print(n)?
    Ok(())
```

```output
1
3
5
```

Update the condition's inputs before a `continue` when needed; otherwise a
`while` loop can repeat forever. In a `for` loop, `continue` automatically
advances to the next element:

```plenty
def main() -> Result[(), IoError]:
    for n in range(6):
        if n == 1:
            continue
        if n == 4:
            break
        print(n)?
    Ok(())
```

```output
0
2
3
```

`break` and `continue` affect only the innermost loop. Use `return` to leave
the function. `break` cannot carry a value, and loop `else` clauses are not
supported.

A `while True:` loop with no `break` of its own never finishes, so it can end
a function without a result after it; each pass returns or repeats:

```plenty
def first_square_over(limit: i64) -> Result[i64, OverflowError[i64]]:
    mut n = 1
    while True:
        if n * n > limit:
            return Ok(n)
        n = n + 1

def main() -> Result[(), IoError | OverflowError[i64]]:
    print(first_square_over(50)?)?
    Ok(())
```

```output
8
```

If the body can `break` out of this loop, the function still needs a result
after it. A `break` in a nested loop leaves only that loop. Statements directly
after an unconditional exit, including such a loop, are rejected:

```plenty-error
def main() -> Result[(), IoError]:
    while True:
        break
        print("unreachable")?
    Ok(())
```

```error
unreachable statement after a control-flow exit
```
