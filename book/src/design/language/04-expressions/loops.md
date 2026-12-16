# Loops and control transfers

`while condition:` repeats its suite while the Boolean condition is true.
`for name in source:` evaluates its source and visits the supported sequence.
A target is immutable by default. Write `for mut name in source:` to allow
same-type reassignment for the rest of that iteration. The next iteration
starts with the next item, even if the body changed a range variable.
In a tuple, mark names individually, as in `for index, (mut x, y) in rows:`.
The modifier applies to a name, never to a whole tuple or a discard.

Source kinds,
iteration loans, generators, and comprehensions are described under
[iteration](../09-iteration/index.md).

`break` exits the nearest loop. `continue` advances to its next iteration.
Both must appear within a loop. Statements following either transfer are
unreachable errors. Loops are unit-valued; loop `else` suites are unsupported.

Declarations inside a loop body do not establish values outside it. Assignments
to existing mutable locals persist. A loop may run zero times and cannot alone
prove that an initializer sets every field.

## Looping while a pattern matches

`while pattern = expression:` evaluates the expression once before each
iteration. If the value matches, the body runs with the pattern's bindings in
scope. A mismatch ends the loop, including on the first test. `continue`
returns to the test and evaluates the expression again. The pattern uses the
same binding and ownership rules as a [match arm](matching.md).
A top-level `=` separates the pattern from the expression. In
`while a == b:`, the `==` compares two values in an ordinary Boolean condition.

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut pending = ["root"]?
    while Some(node) = pending.pop():
        print(node)?
        if node == "root":
            pending.append("leaf")?
    Ok(())
```

```output
root
leaf
```

Here `pop()` transfers ownership of each item, so the body can append to
`pending`. When the final call returns `Nothing`, the body is skipped.

## Loops that never finish

A `while` loop diverges when its header always succeeds and its body has no
`break` that exits the loop. Two forms of header always succeed:

- A Boolean condition written as the literal `True`, optionally parenthesized.
  Conditions such as `not False` and a `const` equal to `True` still have a
  possible exit for control-flow analysis.
- An irrefutable pattern, one that matches every value of the expression's
  type. For example, `while _ as item = read():` binds every value returned by
  `read()`. In `while Some(item) = queue.pop():`, `Nothing` can end the loop.

A `break` inside an `if`, `match`, `with`, `checked:` or `unchecked:` suite
exits the enclosing loop. A `break` inside a nested loop exits only that
nested loop.

A diverging loop can end a function or suite that must produce a value. A
statement after it is unreachable. The enclosing function can still exit by
`return`, `?`, or a trap. In a
generator, `yield` suspends the loop as usual, and a suspended generator can be
dropped without resuming it.
Type checking, ownership analysis, and code generation apply the same rule, so
no path, drop, or result is assumed after the loop.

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

Control transfers destroy values whose ownership ends on that path. An explicit
return exits the enclosing function, while `?` follows the enclosing callable's
[error propagation](../08-errors/index.md) rule.
