# `std.numeric.differentiate`

`std.numeric.differentiate` estimates scalar derivatives of orders 1 through 4
using symmetric central finite differences with Ridders/Richardson
extrapolation. It allocates nothing on the heap.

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
- **Errors:** Negative tolerances or `atol == 0.0 and rtol == 0.0` return
  `NumericError.Domain`. Nonfinite inputs or callback values return
  `NumericError.NonFinite`. Callback errors `E` propagate directly.

## Acknowledgements

- Extrapolation implements C. J. F. Ridders (1982), "Accurate computation of F'(x) and F'(x) F''(x)", *Advances in Engineering Software* 4(2):75–76.
