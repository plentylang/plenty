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
@copy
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
  is allocated once before iterating (reporting failure as
  `NumericError.Allocation(AllocError)`); Wynn's epsilon table lives inline.
- **Errors:** Tolerances `atol` and `rtol` must be finite (`NonFinite` if NaN
  or infinite) and satisfy `atol >= 0`, `rtol >= 0`, and `atol + rtol > 0`
  (`Domain` otherwise). NaN bounds return `NonFinite`. Callback errors `E`
  propagate directly; nonfinite callback values return `NonFinite`; finite
  transformed integrand or integral overflow returns `Overflow`. Exceeding
  `max_subintervals` without meeting `error <= max(atol, rtol * |value|)`
  returns `NumericError.Unconverged(report)` with `report.fun` set to the last
  estimate, `report.x` empty, and `report.iterations` holding the subinterval
  count.

## Integration over samples

All four functions borrow `&[f64]`, return `Result[f64, NumericError]`, return
`Ok(0.0)` for `len <= 1`, reject nonfinite inputs with `NumericError.NonFinite`,
and report unrepresentable sums with `NumericError.Overflow`.

| Signature | Behavior and errors | Allocation |
|---|---|---|
| `trapezoid(y: &[f64], x: &[f64]) -> Result[f64, NumericError]` | Composite trapezoid rule on arbitrary points `x`. Errors: `Domain` (length mismatch), `NonFinite`, `Overflow`, `Allocation`. | Temporary term list of `len - 1` |
| `trapezoid_uniform(y: &[f64], dx: f64 = 1.0) -> Result[f64, NumericError]` | Composite trapezoid rule on uniformly spaced points. Errors: `NonFinite`, `Overflow`. | None |
| `simpson(y: &[f64], x: &[f64]) -> Result[f64, NumericError]` | Composite Simpson's rule on strictly monotone `x` (quadratic end-interval rule for even sample counts). Errors: `Domain` (length mismatch, non-monotone or duplicate `x` including `len == 2`), `NonFinite`, `Overflow`. | None |
| `simpson_uniform(y: &[f64], dx: f64 = 1.0) -> Result[f64, NumericError]` | Composite Simpson's rule on uniformly spaced points. Errors: `NonFinite`, `Overflow`. | None |

## Acknowledgements

- `quad` implements the 21-point Gauss–Kronrod rule (`dqk21`), adaptive subdivision (`dqags`), infinite-interval substitution (`dqagi`), and Wynn's epsilon algorithm (`dqelg`) from [Netlib QUADPACK](https://www.netlib.org/quadpack/) (Piessens, de Doncker-Kapenga, Überhuber, and Kahaner, 1983, public domain).
- Non-uniform `simpson` implements Cartwright's quadratic weights ([Cartwright 2017](https://doi.org/10.1080/0020739X.2016.1277564)); function names follow [SciPy `scipy.integrate`](https://docs.scipy.org/doc/scipy/reference/integrate.html).
