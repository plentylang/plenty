# Pass a lazy expression to a consumer

A generator expression evaluates one element at a time, when its consumer
asks for the next one:

```plenty
def square(n: i64) -> Result[i64, OverflowError[i64]]:
    Ok(n * n)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    squares = (square(n) for n in range(4) if n != 2)
    mut values: list[i64] = []?
    for outcome in squares:
        values.append(outcome?)?
    print(values)?
    words = ["tea", "", "café"]?
    print(", ".join(w for w in &words if w != "")?)?
    print(len(words))?
    Ok(())
```
```output
[0, 1, 9]
tea, café
3
```

The square helper returns a `Result` because arbitrary `i64` squares can
overflow. The generator yields those results without unwrapping them; the loop
uses `?` in `main` before appending each value. A caller's arithmetic mode never
changes a producer's declared contract.

The generator borrows `words` and yields each nonempty word as a shared
`&str`. The call to `join` consumes the generator, so you can reuse the list.
To join every word, use `", ".join(&words)?` directly. That lets `join` measure
the list first and avoid the scratch buffer it needs for a generator.
A consumer that stops early, such as the [pipeline](pipelines.md) method
`any`, leaves the remaining elements unevaluated.

The outer source evaluates when the generator is created. Filters, elements,
and inner `for` sources evaluate on demand. Owned inputs and enclosing values
move or copy into the generator. A shared borrow stays live while the generator or
a reference it yielded can use the data. If you store the generator in a
variable, finish using it and its borrowed items before changing the list.

Parentheses can be omitted for a sole argument. With additional arguments,
write `consume((n for n in source), other)`. Generator expressions follow the
same ownership, cleanup, and yield restrictions as generator functions;
they require no intermediate list or heap-allocated frame. A fallible operation
in their body must be handled explicitly, since `?` cannot propagate out of
a suspended generator.
