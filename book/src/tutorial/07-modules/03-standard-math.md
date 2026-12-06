# Use the standard math library

The compiler includes `std.math`. Import it like any other module; no companion
source file or download is needed. Its trigonometric and logarithmic functions accept `f64`.
For money and other exact decimal amounts, use [`std.decimal`](decimal-amounts.md).

```plenty
import std.math as math
from std.math import pi

const half_turn: f64 = f64.PI

def main() -> Result[(), AllocError | IoError | math.MathError | OverflowError[i64]]:
    print(math.sqrt(81.0)?)?
    print(math.factorial(5)?)?
    print(math.comb(5, 2)?)?
    print(math.isclose(math.radians(180.0), pi, 1e-9, 0.0)?)?
    print(pi == half_turn)?
    print(math.sqrt(-1.0) == Result[f64, math.MathError].Err(math.MathError.Domain))?
    values = [2, 3, 4]?
    print(math.sum(&values)?)?
    print(math.prod(&values, 1)?)?
    match math.min_all(&values):
        case Some(value):
            print(value)?
        case Nothing:
            print("empty input")?
    match math.max_all(&values):
        case Some(value):
            print(value)?
        case Nothing:
            print("empty input")?
    print(math.round(2.5)?)?
    print(math.round(3.5)?)?
    quotient, remainder = math.divmod(-7, 3)?
    print(quotient)?
    print(remainder)?
    interval = range(1, 5)
    print(math.sum(interval, 10)?)?
    weights = [0.25, 0.5]?
    print(math.sum(&weights))?
    Ok(())
```

```output
9.0
120
10
True
True
True
9
24
2
4
2
4
-3
2
20
0.75
```

`?` propagates mathematical errors just like I/O errors. Match on a result when
you want to recover from `math.MathError.Domain` or `math.MathError.Overflow`.
Integer combinatorics return `u64`, reporting overflow instead of wrapping.
Integer `sum` and `prod` can return `OverflowError[T]`, where `T` is the
integer type. The example uses `?` to propagate it. Summing floats gives a
float directly.
`floor`, `ceil`, `trunc`, and `round` return checked `i64` results. `round`
chooses the even integer at halfway values. `divmod` returns an integer floor
quotient and remainder with the divisor's sign; use `divmod_float` for floats.
Division by zero is a recoverable `Domain` error.

`min_all` and `max_all` borrow a list and return `Nothing` for an empty list.
They retain the first value on ties. Floats follow the IEEE 754 standard's
`minimum` and `maximum`: `-0.0` counts as less than `0.0`, and any NaN makes the
result `Some(NaN)`, regardless of its position. The two-value `min` and `max`
follow the same rule. Use `math.sum` on any iterable of supported numbers. Borrowing
`&values` lets the example reuse the list for its product and extrema.
The optional start contributes even for empty input. Here it adds
`10` to the total of the integers from `1` through `4`.

`isclose` takes both tolerances explicitly. Module constants are `math.pi`,
`math.e`, `math.tau`, `math.inf`, and `math.nan`, all `f64`. Import one as a
value, as the example does with `pi`. The type constants `f64.PI`, `f64.E`,
`f64.TAU`, `f64.INF`, and `f64.NAN` also remain available. Low-level methods such as
`x.sqrt()` follow IEEE arithmetic and may return NaN; the imported functions
provide recoverable domain errors.

Declare your own immutable constants with `const name: T = value`, as with
`half_turn`. The compiler evaluates the initializer, which can combine literals,
type constants, and other constants with operators, as in
`const full_turn: f64 = 2.0 * half_turn`. Use `pub const` to export one from a
module. See [constants](../../design/language/02-source/modules.md#constants)
for the accepted expressions, static assertions, and file contents included as
constants.

An integer constant used as a divisor or shift count proves what its value
proves, exactly as the same literal would in
[integer arithmetic](../02-values/numeric-operations.md). A nonzero constant
divisor adds no `ZeroDivisionError`, and a constant count below the width adds
no `ShiftCountError[T]`:

```plenty
const bucket_size: i64 = 16
const bucket_bits: i64 = 4

def bucket(offset: i64) -> (i64, i64):
    (offset // bucket_size, offset % bucket_size)

def bucket_start(index: i64) -> i64:
    index << bucket_bits

def main() -> Result[(), IoError]:
    print(bucket(-1), bucket(37), bucket_start(2))?
    Ok(())
```

```output
(-1, 15) (2, 5) 32
```

A constant of `0` keeps `ZeroDivisionError`, a signed constant of `-1` keeps
the quotient's `OverflowError[T]`, and a constant count outside the width is a
compile-time error. A local variable copied from a constant proves nothing.

See the [math reference](../../design/stdlib/math.md) for available functions
and their fixed-width and numerical limits. The
[standard library reference](../../design/stdlib/index.md) lists every module.
