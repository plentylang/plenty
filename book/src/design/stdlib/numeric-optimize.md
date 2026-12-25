# `std.numeric.optimize`

`std.numeric.optimize` provides scalar root finding and bounded scalar
minimization with fallible generic callbacks. Callbacks return `Result[T, E]`,
and solvers return `Result[Root, NumericError | E]` or
`Result[Minimum, NumericError | E]`, propagating callback errors directly.

```plenty
import std.math as math
import std.numeric.optimize as opt
from std.math import MathError
from std.numeric import NumericError

def main() -> Result[(), IoError | NumericError | MathError]:
    root = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(math.cos(x)? - x)), 0.0, 1.0)?
    minimum = opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok((x - 2.0) * (x - 2.0) + 1.0)), 0.0, 5.0)?
    print((root.x[0] - 0.7390851332151607).fabs() < 1e-11)?
    print((minimum.x[0] - 2.0).fabs() < 1e-7, (minimum.fun - 1.0).fabs() < 1e-12)?
    Ok(())
```
```output
True
True True
```

## Result types

```plenty fragment
pub class Root:
    pub x: list[f64]      # one element for scalar solvers
    pub fun: f64          # f(x) at the solution
    pub iterations: i64
    pub evaluations: i64

pub class Minimum:
    pub x: list[f64]      # one element for scalar minimization
    pub fun: f64          # f(x) at the minimum
    pub iterations: i64
    pub evaluations: i64
```

Both types allocate one single-element `list[f64]` on return (or on
`Unconverged(Report)`) and perform zero heap allocation during solver
iterations.

## Scalar root finding

```plenty fragment
pub def brentq[E, F: Callable[[f64], Result[f64, E]]](
    f: &F, a: f64, b: f64,
    xtol: f64 = 2e-12, rtol: f64 = 8.881784197001252e-16,
    max_iterations: Positive[i64] = 100,
) -> Result[Root, NumericError | E]

pub def chandrupatla[E, F: Callable[[f64], Result[f64, E]]](
    f: &F, a: f64, b: f64,
    xtol: f64 = 2e-12, rtol: f64 = 8.881784197001252e-16,
    max_iterations: Positive[i64] = 100,
) -> Result[Root, NumericError | E]

pub def newton[E, F: Callable[[f64], Result[(f64, f64), E]]](
    f_and_derivative: &F, x0: f64,
    xtol: f64 = 1.48e-8, rtol: f64 = 0.0,
    max_iterations: Positive[i64] = 50,
) -> Result[Root, NumericError | E]

pub def secant[E, F: Callable[[f64], Result[f64, E]]](
    f: &F, x0: f64, x1: f64,
    xtol: f64 = 1.48e-8, rtol: f64 = 0.0,
    max_iterations: Positive[i64] = 50,
) -> Result[Root, NumericError | E]
```

- `brentq` and `chandrupatla` require a finite bracket `a < b` where `f(a)` and
  `f(b)` have opposite signs (an endpoint equal to `0.0` returns immediately).
  Same-sign endpoints return `NumericError.NoBracket`; `a >= b` returns
  `NumericError.Domain`. Midpoints and spans use overflow-free scaling across
  wide finite brackets such as `[-1e308, 1e308]`.
- `newton` evaluates `(f(x), f'(x))` and stops when `|dx| <= xtol + rtol * |x|`
  or `f(x) == 0.0`. A zero derivative with nonzero residual returns
  `NumericError.Unconverged(Report)`. `report.x[0]` and `report.fun` always
  match the same evaluated point.
- `secant` requires distinct finite `x0 != x1` (`Domain` if equal), returns
  `NumericError.Unconverged(Report)` if `f(x_k) == f(x_{k-1})`, and stops when
  `|dx| <= xtol + rtol * |x|` or `f(x) == 0.0`.

## Bounded scalar minimization

```plenty fragment
pub def minimize_scalar[E, F: Callable[[f64], Result[f64, E]]](
    f: &F,
    a: f64,
    b: f64,
    xtol: f64 = 1.48e-8,
    max_iterations: Positive[i64] = 500,
) -> Result[Minimum, NumericError | E]
```

Uses Brent's parabolic-interpolation and golden-section algorithm on `(a, b)`.
Requires finite `a < b` and `xtol > 0.0`.

## Errors and limits

- Negative tolerances, `xtol == 0.0 and rtol == 0.0`, `a >= b`, or `x0 == x1`
  return `NumericError.Domain`.
- Nonfinite arguments or callback outputs return `NumericError.NonFinite` at
  the evaluation that produced them.
- Finite step arithmetic that overflows `f64` (in `newton` or `secant`) returns
  `NumericError.Overflow`.
- Reaching `max_iterations` returns `NumericError.Unconverged(report)` with the
  last iterate, function value, and iteration/evaluation counts.
- Allocation failure when building `Root`, `Minimum`, or `Report` returns
  `NumericError.Allocation(AllocError)`.
- Callback errors `E` propagate directly without wrapping.

## Acknowledgements

- `brentq` and `minimize_scalar` implement Richard P. Brent, *Algorithms for Minimization without Derivatives* (1973), Chapters 4 and 5; API names follow [SciPy `scipy.optimize`](https://docs.scipy.org/doc/scipy/reference/optimize.html).
- `chandrupatla` implements T. R. Chandrupatla (1997), "A new hybrid quadratic/bisection algorithm for finding the zero of a nonlinear function without using derivatives", *Advances in Engineering Software* 28(3):145–149.
