# `std.numeric`

`std.numeric` provides shared error and report types plus accurate `f64` array
helpers, and serves as the parent namespace for Plenty's numerical core. All
functions are written in pure Plenty and operate on `list[f64]` and `&[f64]`
views so data moves directly between [`std.dataframe`](dataframe.md),
[`std.stat`](stat.md), [`std.linalg`](linalg.md) and [`std.plot`](plot.md).

```plenty
import std.numeric as num
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError]:
    grid = num.linspace(0.0, 1.0, 5)?
    print(grid)?
    cancel = [1e16, 1.0, -1e16]?
    print(num.fsum(&cancel)?, num.norm(&[3.0, 4.0]?)?)?
    print(num.dot(&[1.0, 2.0, 3.0]?, &[4.0, 5.0, 6.0]?)?)?
    print(num.polyval(&[2.0, -3.0, 1.0]?, 3.0)?)?
    Ok(())
```
```output
[0.0, 0.25, 0.5, 0.75, 1.0]
1.0 5.0
32.0
10.0
```

## Numerics core modules

| Module | Contents |
|---|---|
| `std.numeric` | `NumericError`, `Report`, grids, accurate summation, dot product, norm, differences, polynomial evaluation |
| [`std.numeric.special`](numeric-special.md) | Gamma, log-gamma, digamma, beta, regularized incomplete gamma/beta with inverses, `erf`/`erfc`/`erfinv`/`erfcinv` |
| [`std.numeric.optimize`](numeric-optimize.md) | Scalar root finding (`brentq`, `chandrupatla`, `newton`, `secant`) and bounded scalar minimization (`minimize_scalar`) |
| [`std.numeric.integrate`](numeric-integrate.md) | Adaptive Gauss–Kronrod `quad` (finite and infinite limits), `trapezoid` and `simpson` over samples |
| [`std.numeric.differentiate`](numeric-differentiate.md) | Central finite differences with Ridders/Richardson extrapolation (`derivative`) |
| [`std.linalg`](linalg.md) | Dense `f64` matrices, products, solves and decompositions |
| [`std.stat`](stat.md) | Descriptive statistics and continuous/discrete probability distributions |

## Shared types

`Report` carries the final state when a solver reaches its iteration or
subinterval budget:

```plenty fragment
pub class Report:
    pub x: list[f64]      # last iterate; one element for scalar solvers, empty for quad
    pub fun: f64          # objective value, residual, or last integral estimate
    pub iterations: i64
    pub evaluations: i64
```

`NumericError` is the shared error enum for `std.numeric` and its submodules:

| Variant | Meaning |
|---|---|
| `Domain` | Invalid argument (empty/inverted bracket, non-positive tolerance, mismatched lengths, pole, unsupported order) |
| `NoBracket` | Bracket endpoints have the same nonzero sign |
| `NonFinite` | An input or callback result was NaN or infinite (where finite values are required) |
| `Overflow` | Finite inputs produced an unrepresentable nonfinite result |
| `Unconverged(Report)` | Iteration, evaluation or subinterval limit reached; retains the last iterate and counts |
| `Allocation(AllocError)` | Storage allocation failed |

## Array helpers

All sequence readers borrow `&[f64]` without copying and reject NaN or infinity
with `NumericError.NonFinite`.

| Function | Behavior | Allocation |
|---|---|---|
| `linspace(start, stop, n: Positive[i64])` | `n` evenly spaced points on `[start, stop]` with exact endpoints; `n=1` returns `[start]` | Output list of length `n` |
| `logspace(start, stop, n: Positive[i64], base=10.0)` | `base.pow(e)` for `e` in `linspace(start, stop, n)`; requires `base > 0.0` | Output list of length `n` |
| `cumsum(values)` | Prefix sums using exact Shewchuk expansion; empty input returns `[]` | Output list of length `len(values)` |
| `diff(values)` | Adjacent differences `values[i+1] - values[i]`; length `<= 1` returns `[]` | Output list of length `max(0, len - 1)` |
| `fsum(values)` | Correctly rounded IEEE `f64` sum via Shewchuk expansion with power-of-two overflow scaling; empty returns `0.0` | None |
| `dot(a, b)` | Accurate inner product via Veltkamp–Dekker `two_prod` and Shewchuk summation with power-of-two scaling; mismatched lengths return `Domain` | None |
| `norm(values)` | Scaled Euclidean 2-norm without spurious overflow or underflow; empty returns `0.0` | None |
| `polyval(coefficients, x)` | Horner evaluation with highest degree first (`c[0]*x^(n-1) + ... + c[n-1]`); empty returns `0.0` | None |

`fsum`, `dot`, `norm` and `polyval` use fixed inline workspace and allocate
nothing on the heap. `linspace` interpolates signed endpoints without
intermediate overflow even across `[-1e308, 1e308]`. `fsum` rescales by an
exact power of two when an intermediate partial overflows so canceling sums
such as `[1e308, 1e308, -1e308, -1e308]` return `0.0`, while sums whose true
result exceeds `f64` range return `NumericError.Overflow`.

See the [numerics tutorial](../../tutorial/07-modules/29-numerics.md) for an
end-to-end walkthrough.

## Acknowledgements

- `fsum` follows Shewchuk's exact adaptive floating-point expansion and CPython's half-even rounding pass ([Shewchuk 1997](https://people.eecs.berkeley.edu/~jrs/papers/robustr.pdf)).
- `dot` combines Veltkamp–Dekker splitting with Shewchuk summation ([Dekker 1971](https://doi.org/10.1007/BF01397083)).
- Helper names and `polyval` coefficient order follow [NumPy](https://numpy.org/).
