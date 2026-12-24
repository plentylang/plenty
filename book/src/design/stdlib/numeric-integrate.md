# `std.numeric.integrate`

`std.numeric.integrate` provides adaptive Gauss–Kronrod quadrature over finite
and infinite intervals plus composite trapezoid and Simpson rules over sampled
data.

```plenty
import std.math as math
import std.numeric.integrate as integ
from std.math import MathError
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError | MathError]:
    gaussian = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.exp(-x * x)), -f64.INF, f64.INF)?
    print((gaussian.value - f64.PI.sqrt()).fabs() < 1e-8)?
    ys = [0.0, 1.0, 4.0, 9.0, 16.0]?
    print(integ.simpson_uniform(&ys, 1.0)?)?
    Ok(())
```
```output
True
21.333333333333332
```

## Adaptive quadrature (`quad`)

```plenty fragment
pub class Integral:
    pub value: f64
    pub error: f64
    pub subintervals: i64
    pub evaluations: i64

pub def quad[E, F: Callable[[f64], Result[f64, E]]](
    f: &F,
    a: f64,
    b: f64,
    atol: f64 = 1.49e-8,
    rtol: f64 = 1.49e-8,
    max_subintervals: Positive[i64] = 50,
) -> Result[Integral, NumericError | E]
```

`quad` integrates `f` from `a` to `b` using a 21-point Gauss–Kronrod rule
(`G10–K21`), global adaptive subdivision of the largest-error interval, and
Wynn's epsilon algorithm to accelerate convergence near algebraic or
logarithmic endpoint singularities.

- **Infinite bounds:** `[a, f64.INF)`, `(-f64.INF, b]` and `(-f64.INF, f64.INF)`
  are mapped to `(0, 1]` using the QUADPACK QAGI transformation
  `x = bound ± (1 - t) / t`.
- **Reversed or equal bounds:** `a > b` negates the integral; finite `a == b`
  returns `Integral(0.0, 0.0, 0, 0)`; equal infinite bounds return
  `NumericError.Domain`.
- **Workspace allocation:** Subinterval storage of capacity `max_subintervals`
  is allocated once before iterating; Wynn's epsilon table lives inline.
- **Errors:** Non-NaN tolerances must satisfy `atol >= 0`, `rtol >= 0` and
  `atol + rtol > 0`. Callback errors `E` propagate unchanged; nonfinite callback
  values return `NumericError.NonFinite`. Exceeding `max_subintervals` without
  meeting `error <= max(atol, rtol * |value|)` returns
  `NumericError.Unconverged(report)` with `report.fun` set to the last estimate
  and `report.x` empty.

## Integration over samples

| Function | Behavior | Allocation |
|---|---|---|
| `trapezoid(y, x)` | Composite trapezoid rule on arbitrary points `x` (equal lengths required) | Temporary term list of `len - 1` |
| `trapezoid_uniform(y, dx=1.0)` | Composite trapezoid rule on uniformly spaced points | None |
| `simpson(y, x)` | Composite Simpson's rule on strictly monotone `x`, using quadratic end-interval rule for even sample counts | None |
| `simpson_uniform(y, dx=1.0)` | Composite Simpson's rule on uniformly spaced points | None |

All four borrow `&[f64]`, return `Ok(0.0)` for `len <= 1`, reject nonfinite
inputs with `NumericError.NonFinite`, and report overflow with
`NumericError.Overflow`. `simpson` rejects non-monotone or duplicate `x` values
with `NumericError.Domain`.

## Acknowledgements

- `quad` uses the 21-point Gauss–Kronrod rule (`dqk21`), adaptive subdivision (`dqags`), infinite-interval substitution (`dqagi`) and Wynn's epsilon algorithm (`dqelg`) from [QUADPACK](https://www.netlib.org/quadpack/) (Piessens, de Doncker-Kapenga, Überhuber and Kahaner, 1983, public domain).
- Non-uniform `simpson` follows Cartwright's quadratic weights and [SciPy `scipy.integrate`](https://docs.scipy.org/doc/scipy/reference/integrate.html).
