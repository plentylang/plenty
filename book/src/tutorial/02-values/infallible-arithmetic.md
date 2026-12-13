# Proved ranges and nonzero divisors

When the compiler can prove from fixed rules that an integer operation cannot
fail, that operation adds no error to the enclosing function.

## Arithmetic that cannot fail

The compiler tracks a range of possible values for each integer expression:

- A literal, a [module constant](../07-modules/03-standard-math.md), and
  `T.MIN` or `T.MAX` have a single-value range.
- An immutable local inherits the range of its initializer; a `mut` variable,
  parameter, or call result starts with the full range of its type.
- `for i in range(start, stop)` gives `i` the range `start..stop - 1`.
- Dominating comparisons (`<`, `<=`, `>`, `>=`, `==`) narrow a parameter or
  immutable local inside `if`/`elif`/`else`, `while`, `and`/`or`, and after an
  early-return `if`. `mut` variables, `!=`, and `if` expressions never narrow.
- `x % 10` is in `0..9`, `x & 15` in `0..15`, `i64(byte)` of a `u8` in
  `0..255`, and `len(items)` is nonnegative.
- `+`, `-`, `*`, `//`, `%`, `&`, and shifts combine operand ranges.

```plenty
def mean(a: u8, b: u8) -> i64:
    (i64(a) + i64(b)) // 2

def check_digit(number: i64) -> i64:
    last = number % 10
    (last * 3 + 7) % 10

def main() -> Result[(), IoError]:
    print(mean(255, 255), check_digit(-13))?
    Ok(())
```

```output
255 8
```

`i64(a) + i64(b)` is at most 510, and dividing by `2` cannot divide by zero or
overflow, so `mean` returns a plain `i64`. In `check_digit`, `last` is in
`0..9`, so `last * 3 + 7` is in `7..34`. Writing `a + b` directly on `u8` can
exceed 255 and requires `OverflowError[u8]`.

Checking bounds at the top of a function narrows parameters for the rest of the
body:

```plenty
const MAX_SIDE: i64 = 1000000

def area(width: i64, height: i64) -> i64:
    if width < 0 or width > MAX_SIDE or height < 0 or height > MAX_SIDE:
        return 0
    width * height

def main() -> Result[(), IoError]:
    print(area(3, 4), area(-1, 4))?
    Ok(())
```

```output
12 0
```

After the early `return`, both sides are in `0..1000000`, so `width * height`
fits `i64`. Returning `0` for invalid dimensions is a teaching simplification;
an application would normally return `RangeError`. To carry a range across
function calls or in class fields, use a
[bounded type](../09-generics/value-parameters.md). See the
[interval reference](../../design/language/03-types/intervals.md) for every
rule.

## Validate a divisor once

When a divisor comes from input, validate it once with `NonZero.try_from` and
pass the `NonZero[T]` directly to `//` or `%` — the compiler omits the zero
check:

```plenty
def per_group(total: i64, groups: NonZero[i64]) -> Result[
    i64, OverflowError[i64]
]:
    Ok(total // groups)

def main() -> Result[(), IoError | RangeError | OverflowError[i64]]:
    count = 3
    groups = NonZero.try_from(count)?
    print(per_group(14, groups)?, 14 % groups)?
    Ok(())
```

```output
4 2
```

Signed `i64.MIN // -1` can still overflow, so `per_group` lists
`OverflowError[i64]` (a `Positive[i64]` divisor rules out both errors, or a
[`checked:` block](arithmetic-errors.md#local-recovery-with-checked) can handle
overflow locally). See
[nonzero integers](../../design/language/03-types/numbers.md#nonzero-integers).
