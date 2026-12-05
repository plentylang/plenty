# Name values

Use `=` to create a binding. Plenty infers the type of a local value, so you
usually do not need an annotation:

```plenty
def main() -> Result[(), IoError]:
    # Comments begin with a hash.
    price = 20
    quantity = 3
    total = price * quantity
    print(total)?
    Ok(())
```

```output
60
```

Bindings are immutable by default. In the example below we assign a value to
`score`, but then if we try to assign a new value it complains:

```plenty-error
def main() -> ():
    score = 10
    score = 11
```

```error
`score` is immutable; declare it with `mut`
```

Use `mut` when a value needs to change. Write it once, at the declaration:

```plenty
def main() -> Result[(), IoError | OverflowError[i64]]:
    mut score: i64 = 10
    score += 5
    print(score)?
    Ok(())
```

```output
15
```

A mutable binding keeps its original type. `score: i64` states the type
explicitly; without the annotation, this integer literal also infers `i64`.
`score += 5` adds to the current score.

`score += 5` can overflow if the result is too large to fit in an `i64`.
Because `score` is mutable, the compiler treats the addition as potentially
fallible even here. `main` declares `OverflowError[i64]` so it can return that
error. If you leave it out, the compiler points to the addition.

```plenty-error
def main() -> Result[(), IoError]:
    mut score: i64 = 10
    score += 5
    print(score)?
    Ok(())
```

```error
arithmetic can fail with OverflowError[i64], which is not included in this function's return type
```

Numeric values also support `-=`, `*=`, `/=`, `//=`, and `%=`. Use `//=` for
integer division and `/=` for float division; `%=` requires integers.
