# `std.math`

`std.math` provides floating-point functions with recoverable domain and
overflow errors, checked rounding to integers, integer algorithms, generic
numeric helpers, and constants. Its source is `stdlib/std/math.plenty`.
[Importing, the reserved `std` namespace, and compilation](index.md) are common
to every standard module.

```plenty fragment
import std.math as math
from std.math import pi, MathError
```

Domain algorithms report `MathError.Domain` and `MathError.Overflow`.
Integer magnitude and reduction helpers preserve `OverflowError[T]`, including
its wrapped numeric payload. No function in this module allocates.

```plenty
import std.math as math
from std.math import MathError

def main() -> Result[(), AllocError | IoError | MathError]:
    print(math.sqrt(2.0)?, math.log10(1000.0)?, math.round(2.5)?)?
    print(str.repr(math.sqrt(-1.0))?)?
    print(math.isclose(0.1 + 0.2, 0.3, 1e-9, 0.0)?)?
    print(math.gcd(84u64, 36u64), math.comb(10u64, 3u64)?)?
    print(math.max(3, 9), math.abs_float(-4.5), math.pi)?
    Ok(())
```
```output
1.4142135623730951 3.0 2
Result[f64, std.math.MathError].Err(std.math.MathError.Domain)
True
12 120
9 4.5 3.141592653589793
```

## Floating-point functions

Inputs are `f64`, following Python's double-precision math surface. Explicitly
convert integers and `f32` inputs. Angles use radians.

| Functions | Result |
|---|---|
| `sqrt(x)`, `cbrt(x)` | `Result[f64, MathError]` |
| `exp(x)`, `exp2(x)`, `expm1(x)` | `Result[f64, MathError]` |
| `log(x)`, `log2(x)`, `log10(x)`, `log1p(x)`, `log_base(x, base)` | `Result[f64, MathError]` |
| `sin(x)`, `cos(x)`, `tan(x)`, `asin(x)`, `acos(x)`, `atan(x)`, `atan2(y, x)` | `Result[f64, MathError]` |
| `sinh(x)`, `cosh(x)`, `tanh(x)`, `asinh(x)`, `acosh(x)`, `atanh(x)` | `Result[f64, MathError]` |
| `pow(x, y)`, `fmod(x, y)` | `Result[f64, MathError]` |
| `floor(x)`, `ceil(x)`, `trunc(x)`, `round(x)` | `Result[i64, MathError]` |
| `divmod_float(a, b)` | `Result[(f64, f64), MathError]` |
| `fabs(x)`, `copysign(x, y)`, `degrees(x)`, `radians(x)` | `f64` |
| `isnan(x)`, `isinf(x)`, `isfinite(x)` | `bool` |
| `isclose(a, b, rel_tol, abs_tol)` | `Result[bool, MathError]` |

`MathError.Domain` reports invalid real operations, including negative square
roots, nonpositive logarithms, infinite trigonometric inputs, and zero finite
negative powers. `MathError.Overflow` reports finite inputs whose result
exceeds the floating or integer result range. Underflow succeeds. NaNs
propagate through floating results; rounding NaN is a domain error. Rounding
infinity or a value outside `[-2**63, 2**63)` overflows. Floating primitives
preserve signed zero; `fabs` clears its sign and `copysign` observes it.
Predicates and angular conversions have no recoverable failure. Angular
conversions follow IEEE arithmetic, including overflow to infinity. Integer
`.pow` remains a distinct exact operation with the language's recoverable
integer arithmetic contract.

`round` rounds to the nearest integer, choosing the even integer at a halfway
value: `round(2.5)` is `Ok(2)` and `round(3.5)` is `Ok(4)`. It takes no decimal
places argument. The numeric `.round()` method keeps the float type and signed
zero; the library function checks the rounded value before converting to `i64`.

`divmod_float` returns the floor quotient and a remainder with the divisor's
sign, deriving both from the same floating remainder to avoid inconsistent
results near integral quotients. Zero remainders retain the divisor's sign;
zero quotients retain the sign of `a / b`. A zero divisor or any non-finite
input is `Domain`; a quotient beyond the finite float range is `Overflow`.
Floating rounding means `a == q * b + r` need not hold exactly.

`isclose` follows Python's weak symmetric comparison: exact equality succeeds
first, unequal infinities fail, and otherwise either relative tolerance or the
absolute tolerance may accept the difference. Negative tolerances produce
`Domain`; NaNs are never close. Both tolerances are required parameters;
`1e-9, 0.0` matches Python's defaults.

The module exports `pi`, `e`, `tau`, `inf`, and `nan` as immutable `f64`
[module constants](../language/02-source/modules.md#constants). They can also be imported
individually. Numeric types retain `f64.PI`, `f64.E`, `f64.TAU`, `f64.INF`, and
`f64.NAN`, with the same names on `f32`.

## Integer algorithms and generic helpers

| Function | Contract |
|---|---|
| `factorial(n: NonNegative[i64]) -> Result[u64, MathError]` | Inputs above 20 overflow |
| `gcd(a: u64, b: u64) -> u64` | Euclidean algorithm; `gcd(0, 0)` is zero |
| `lcm(a: u64, b: u64) -> Result[u64, MathError]` | Either zero input gives zero; checked multiplication |
| `isqrt(n: u64) -> u64` | Exact floor square root over the entire `u64` range |
| `perm(n: u64, k: u64) -> Result[u64, MathError]` | Ordered selections; `k > n` gives zero |
| `comb(n: u64, k: u64) -> Result[u64, MathError]` | Unordered selections; `k > n` gives zero; cancels factors before multiplication |
| `abs[T: IntType](x: T) -> Result[T, OverflowError[T]]` | Integer magnitude; a signed minimum returns its wrapped overflow payload |
| `abs_float[T: FloatType](x: T) -> T` | Floating magnitude; clears the sign of zero |
| `min[T](a: T, b: T) -> T`, `max[T](a: T, b: T) -> T` | Compare two owned comparable values; equal values retain the first |
| `min_all[T](items: &list[T]) -> Option[T]`, `max_all[T](items: &list[T]) -> Option[T]` | Copy the first extremum; `Nothing` for an empty list; elements must be copyable and comparable |
| [`sum(items)`, `sum(items, start)`](#summing-an-iterable) | Add items in order, preserving their numeric or newtype width and type |
| `prod[T: IntType](items: &list[T], start: T) -> Result[T, OverflowError[T]]` | Sequential integer product, with the first overflow's wrapped payload or `Ok(start)` for an empty list |
| `prod_float[T: FloatType](items: &list[T], start: T) -> T` | Sequential IEEE floating product, returning the explicit start for an empty list |
| `prod_iter[I, T: IntType](items: &I, start: T) -> Result[T, OverflowError[T]]` | Borrowed list, set, range, or dictionary-key integer product |
| `prod_iter_float[I, T: FloatType](items: &I, start: T) -> T` | Borrowed floating product with elements matching the start type |
| `divmod[T: IntType](a: T, b: T) -> Result[(T, T), MathError]` | Same-type integer floor quotient and remainder; zero divisor is `Domain`, signed minimum divided by `-1` is `Overflow` |

Integer combinatorics report `Overflow` when the result cannot fit `u64`.
Use [`std.bigint`](bigint.md) for arbitrary-precision integer arithmetic. `gcd` and `lcm`
take two unsigned inputs; convert signed magnitudes explicitly. Generic helpers
specialize against operations in their bodies, with normal language errors for
unsupported types. They allocate nothing. Integer helpers return ordinary
public `Result` values even when called inside `unchecked:`; caller modes
do not change a callee's contract.

Combinatorics and `divmod` handle local arithmetic results and preserve their
established `MathError` contract. The infallible unsigned `gcd` remainder and
`isqrt` loop use explicit `unchecked:` regions with bounds documented in
source. These are proven-bounded operations, not wrapping arithmetic.

The list extrema borrow their inputs and preserve them. For `f32` and `f64`,
`min`, `max`, `min_all`, and `max_all` follow IEEE 754-2019 `minimum` and
`maximum`: `-0.0` orders below `0.0`, so `min(0.0, -0.0)` is `-0.0` and
`max(-0.0, 0.0)` is `0.0`, and any NaN input makes the result NaN (`Some(NaN)`
for the list helpers), regardless of its position. The NaN returned is the
first NaN input. The pipeline [`min()` and `max()`
terminals](../language/09-iteration/06-pipelines.md#terminals) share this rule.
Other types use ordinary comparisons and retain the first of equal values.
Tuples use the [sort's total order](../language/03-types/tuples.md), not their
operators: `-0.0` precedes `0.0` and NaN components are equal and follow every
number. The result therefore does not depend on argument order and agrees with
`sorted(xs)[0]` or `[-1]`; `min((0.0,), (-0.0,))` is `(-0.0,)`. A NaN component
does not propagate as a scalar NaN does. Dictionary
folds visit keys in insertion order. Sets have unspecified iteration order.
The product helpers require an explicit start.

## Summing an iterable

`math.sum(items)` adds the items in iteration order from zero.
`math.sum(items, start)` starts with the supplied value before adding the
first item. Empty inputs return the start, inside `Ok` for integer addition.
The item type determines the accumulator type, including the expected type
of the start. A direct call can spell out the item type, as in
`math.sum[u8](items)`, for any supported iterable of that type. As a function
value, `total = math.sum[f64]` takes a borrowed `list[f64]` and an explicit
`f64` start, as in `total(&samples, 0.0)`.

| Item | Result |
|---|---|
| Fixed-width integer `T` | `Result[T, OverflowError[T]]`. The first overflowing addition stops iteration and reports its wrapped value, even inside `unchecked:`. |
| `f32` or `f64` | The same float type, using sequential IEEE addition at that precision. NaN propagates and overflow can give infinity. |
| Eligible newtype `W` with integer field `T` | `Result[W, OverflowError[T]]` |
| Eligible newtype `W` with floating field | `W` |

An eligible [newtype](../language/04-expressions/operators.md#newtype-forwarding)
has both `@newtype` and `@coerce`, wraps one of the primitive numbers above
directly, and uses forwarded addition between two values of its own type.
Its start has the same newtype. Omitting the start constructs a wrapped zero
and requires access to the constructor. Callers outside a module with a
private constructor can pass an existing wrapper as the start. Use
`fold` or `try_fold` for user-defined addition. For a refined integer, a
pipeline can map each item to its underlying integer with `.get()` before
summing. See [`std.units`](units.md#functions) for quantity sums.

The reduction uses the [serial iteration rules](../language/09-iteration/01-iterables.md).
Borrow a collection to keep it. Pass a generator or user iterator by value
to consume it or lend it with `&mut` to advance it in place. The reduction
reads through borrowed items, including newtypes without `@copy`, and
allocates no intermediate collection. A serial pipeline's
[`.sum()` and `.sum(start)` terminals](../language/09-iteration/06-pipelines.md#terminals)
use the same arithmetic.

## Runtime boundary and current limits

The compiler implements iterable `sum` with the serial pipeline reduction. Platform
transcendentals, cancellation-sensitive `expm1`/`log1p`, and IEEE sign operations
need accurate scalar operations that ordinary arithmetic cannot substitute for.
The existing numeric-method boundary exposes these to `f32`, `f64`, and generic
`FloatType` functions, so user libraries can use them too. Algorithms, predicates,
conversions, tolerance comparisons, guards, and error construction remain Plenty
source. Generic arithmetic and integer combinatorics need no runtime additions.

This first module is inspired by CPython's `Doc/library/math.rst` and
`Modules/mathmodule.c`, particularly its domain/overflow policy and `isclose`.
It is not the complete Python math API. Missing operations include `hypot`,
`dist`, `fsum`, `sumprod`, `frexp`, `ldexp`, `nextafter`, `ulp`, `remainder`,
`fma`, special functions, and newer pi-scaled trigonometry. Accurate summation
and bit-level float decomposition need separate contracts and tests; simple
arithmetic substitutes must not imply Python's numerical guarantees.
`%` remains integer-only; use `fmod` or
`divmod_float` for floats. Powers use `.pow()` or `math.pow`; `**` is rejected
with a diagnostic naming `.pow()`. Remaining scheduling belongs in the
[backlog](../../backlog.md).

## Acknowledgements

- API modelled on [Python's `math`](https://docs.python.org/3/library/math.html), including CPython's domain and overflow policy.
