# `std.numeric.differentiate`

`std.numeric.differentiate` provides scalar numerical derivatives of orders 1
through 4 via central finite differences with Ridders/Richardson extrapolation,
plus multivariate central finite-difference `gradient`, `jacobian`, and
`hessian` into caller-supplied buffers. All functions are pure Plenty and
require no native engine.

```plenty
import std.math as math
import std.numeric.differentiate as diff
from std.math import MathError
from std.numeric import NumericError

def main() -> Result[(), IoError | NumericError | MathError]:
    d1 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 1.0)?
    d2 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 1.0, order=2)?
    print((d1.value - math.cos(1.0)?).fabs() < 1e-10)?
    print((d2.value + math.sin(1.0)?).fabs() < 1e-8)?
    Ok(())
```
```output
True
True
```

## API

```plenty fragment
@copy
pub class Derivative:
    pub value: f64
    pub error: f64
    pub evaluations: i64

pub def derivative[E, F: Callable[[f64], Result[f64, E]]](
    f: &F,
    x: f64,
    order: Positive[i64] = 1,
    step: f64 = 0.0,
    atol: f64 = 1.49e-8,
    rtol: f64 = 1.49e-8,
    max_steps: Positive[i64] = 8,
) -> Result[Derivative, NumericError | E]
```

- **Ceilings:** `order` has a fixed ceiling of `4` and `max_steps` has a fixed
  ceiling of `16`. Literal or constant arguments above those ceilings are
  compile errors; dynamic values above them trap.
- **Initial step:** `step = 0.0` picks a scaled default (`1e-3 * max(1, |x|)`
  for order 1, increasing gently for higher orders). A negative step or a step
  smaller than `0.5 * ulp(x)` (where `x + h == x` or `x - h == x`) returns
  `NumericError.Domain`. If `x ± h` (or `x ± 2h` for orders 3–4) overflows
  `f64`, or the initial finite difference overflows, `derivative` returns
  `NumericError.Overflow`.
- **Extrapolation and error estimate:** Each step shrinks `h` by `1.4` and
  eliminates `O(h^2)` error terms in an inline Neville tableau, stopping early
  when `error <= max(atol, rtol * |value|)` or when roundoff noise grows. When
  `max_steps` is exhausted, `derivative` returns `Ok` with the lowest-error
  tableau estimate. If no extrapolation step could run (`max_steps = 1`, or the
  second step underflowed/overflowed), `error` is `f64.INF`.
- **Allocation:** `derivative` allocates nothing on the heap.
- **Errors:** Negative tolerances or `atol == 0.0 and rtol == 0.0` return
  `NumericError.Domain`. Nonfinite inputs or callback values return
  `NumericError.NonFinite`. Callback errors `E` propagate directly.

## Multivariate derivatives

```plenty fragment
pub def gradient[E, F: Callable[[&list[f64]], Result[f64, E]]](
    f: &F,
    x: &[f64],
    out: &mut list[f64],
    step: f64 = 0.0,
) -> Result[i64, NumericError | E]

pub def jacobian[E, F: Callable[[&list[f64], &mut list[f64]], Result[(), E]]](
    f: &F,
    x: &[f64],
    out: &mut la.Matrix,
    step: f64 = 0.0,
) -> Result[i64, NumericError | E]

pub def hessian[E, F: Callable[[&list[f64]], Result[f64, E]]](
    f: &F,
    x: &[f64],
    out: &mut la.Matrix,
    step: f64 = 0.0,
) -> Result[i64, NumericError | E]
```

Each function writes into caller-owned storage (`out`), allocates workspace
once per call (zero allocation per callback invocation), and returns the number
of callback evaluations performed:

- `gradient` uses central differences with default step `eps^(1/3) * max(1, |x_j|)`
  (`2 * n` evaluations); requires `len(x) >= 1` and `len(out) == len(x)`.
- `jacobian` writes the `m × n` central-difference Jacobian into `out`
  (`2 * n` evaluations); requires `len(x) >= 1` and `out.cols() == len(x)`.
- `hessian` writes the symmetric `n × n` Hessian using 3-point central
  second differences on the diagonal and 4-point central mixed partials off the
  diagonal with default step `eps^(1/4) * max(1, |x_j|)` (`1 + 2 * n * n`
  evaluations); requires `len(x) >= 1` and `out.rows() == out.cols() == len(x)`.

Mismatched shapes, empty `x`, negative `step`, steps below `0.5 * ulp(x_j)`, or
a `jacobian` callback that resizes its output list return `NumericError.Domain`.
Nonfinite inputs or callback results return `NumericError.NonFinite`; nonfinite
perturbed points (`x_j ± step`) or finite differences return
`NumericError.Overflow`. Workspace allocation failure returns
`NumericError.Allocation(AllocError)`, and callback errors `E` propagate
directly without wrapping.

```plenty
import std.linalg as la
import std.numeric.differentiate as diff
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError | la.LinalgError]:
    x = [1.0, 2.0]?
    mut g = [0.0, 0.0]?
    f = def(v: &list[f64]) -> Result[f64, NumericError]:
        Ok(v[0] * v[0] + 3.0 * v[0] * v[1] + v[1] * v[1])
    evals = diff.gradient(&f, &x, &mut g)?
    print(evals, (g[0] - 8.0).fabs() < 1e-8, (g[1] - 7.0).fabs() < 1e-8)?
    mut h = la.zeros(2, 2)?
    drop(diff.hessian(&f, &x, &mut h)?)
    print((h.get(0, 0)? - 2.0).fabs() < 1e-5, (h.get(0, 1)? - 3.0).fabs() < 1e-5)?
    Ok(())
```
```output
4 True True
True True
```

## Acknowledgements

- Extrapolation implements C. J. F. Ridders (1982), "Accurate computation of F'(x) and F'(x) F''(x)", *Advances in Engineering Software* 4(2):75–76.
