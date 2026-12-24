# `std.numeric.optimize`

`std.numeric.optimize` provides scalar root finding and bounded scalar
minimization with fallible generic callbacks. Callbacks return `Result[T, E]`,
and solvers return `Result[Root, NumericError | E]` or
`Result[Minimum, NumericError | E]`, propagating callback errors unchanged.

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

Both types allocate one single-element `list[f64]` on return and perform zero
heap allocation during solver iterations.

## Scalar root finding

| Function | Callback signature | Defaults |
|---|---|---|
| `brentq(f, a, b, ...)` | `Callable[[f64], Result[f64, E]]` | `xtol=2e-12`, `rtol=8.88e-16`, `max_iterations=100` |
| `chandrupatla(f, a, b, ...)` | `Callable[[f64], Result[f64, E]]` | `xtol=2e-12`, `rtol=8.88e-16`, `max_iterations=100` |
| `newton(f_and_derivative, x0, ...)` | `Callable[[f64], Result[(f64, f64), E]]` | `xtol=1.48e-8`, `rtol=0.0`, `max_iterations=50` |
| `secant(f, x0, x1, ...)` | `Callable[[f64], Result[f64, E]]` | `xtol=1.48e-8`, `rtol=0.0`, `max_iterations=50` |

- `brentq` and `chandrupatla` require a finite bracket `a < b` where `f(a)` and
  `f(b)` have opposite signs (an endpoint equal to `0.0` returns immediately).
  Same-sign endpoints return `NumericError.NoBracket`; `a >= b` returns
  `NumericError.Domain`.
- `newton` evaluates `(f(x), f'(x))` and stops when `|dx| <= xtol + rtol * |x|`
  or `f(x) == 0.0`. A zero derivative with nonzero residual returns
  `NumericError.Unconverged(Report)`.
- `secant` requires distinct finite `x0 != x1` (`Domain` if equal) and stops
  when `|dx| <= xtol + rtol * |x|` or `f(x) == 0.0`.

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

- Negative tolerances or both `xtol == 0.0` and `rtol == 0.0` return
  `NumericError.Domain`.
- Nonfinite arguments or callback outputs return `NumericError.NonFinite` at
  the evaluation that produced them.
- Reaching `max_iterations` returns `NumericError.Unconverged(report)` with the
  last iterate, function value and iteration/evaluation counts.
- Callback errors `E` propagate directly without wrapping.

## Acknowledgements

- `brentq` and `minimize_scalar` follow Richard P. Brent, *Algorithms for Minimization without Derivatives* (1973), and [SciPy `scipy.optimize`](https://docs.scipy.org/doc/scipy/reference/optimize.html).
- `chandrupatla` follows T. R. Chandrupatla (1997), "A new hybrid quadratic/bisection algorithm for finding the zero of a nonlinear function without using derivatives", *Advances in Engineering Software* 28(3):145–149.
