# `std.numeric.integrate`

`std.numeric.integrate` provides adaptive Gauss–Kronrod quadrature over finite
and infinite intervals, composite trapezoid and Simpson rules over sampled data,
and adaptive initial-value ODE solvers (explicit Dormand–Prince 5(4) and
implicit stiff 3-stage 5th-order Radau IIA).

`quad`, sample integration rules, and `solve_ivp` are pure Plenty and require no
native engine. `solve_ivp_radau` and `solve_ivp_radau_jac` use
[`std.linalg`](linalg.md) LU decompositions and require the optional linalg
engine.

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

## Initial-value problems (ODEs)

```plenty fragment
pub class Solution:
    pub t: list[f64]             # m evaluation times
    pub y: list[list[f64]]       # shape n × m: y[component][time_index]
    pub steps: i64               # accepted integration steps
    pub evaluations: i64         # right-hand-side evaluations
    pub jacobian_evaluations: i64
    pub lu_decompositions: i64

pub def solve_ivp[E, F: Callable[[f64, &list[f64], &mut list[f64]], Result[(), E]]](
    rhs: &F,
    t0: f64,
    t1: f64,
    y0: &[f64],
    rtol: f64 = 1e-3,
    atol: f64 = 1e-6,
    t_eval: Option[&[f64]] = Nothing,
    max_step: f64 = f64.INF,
    first_step: f64 = 0.0,
    max_steps: NonNegative[i64] = 0,
) -> Result[Solution, NumericError | E]

pub def solve_ivp_radau[E, F: Callable[[f64, &list[f64], &mut list[f64]], Result[(), E]]](
    rhs: &F,
    t0: f64,
    t1: f64,
    y0: &[f64],
    rtol: f64 = 1e-3,
    atol: f64 = 1e-6,
    t_eval: Option[&[f64]] = Nothing,
    max_step: f64 = f64.INF,
    first_step: f64 = 0.0,
    max_steps: NonNegative[i64] = 0,
) -> Result[Solution, NumericError | E]

pub def solve_ivp_radau_jac[EF, EJ, F: Callable[[f64, &list[f64], &mut list[f64]], Result[(), EF]], J: Callable[[f64, &list[f64], &mut la.Matrix], Result[(), EJ]]](
    rhs: &F,
    jacobian: &J,
    t0: f64,
    t1: f64,
    y0: &[f64],
    rtol: f64 = 1e-3,
    atol: f64 = 1e-6,
    t_eval: Option[&[f64]] = Nothing,
    max_step: f64 = f64.INF,
    first_step: f64 = 0.0,
    max_steps: NonNegative[i64] = 0,
) -> Result[Solution, NumericError | EF | EJ]
```

All three solvers integrate `y' = f(t, y)` from `t0` to `t1` (forward when
`t1 > t0`, backward when `t1 < t0`, or trivially when `t0 == t1`) starting from
`y(t0) = y0`. Callbacks borrow state `&list[f64]` and write into pre-allocated
`&mut list[f64]` (and `&mut la.Matrix` for `jacobian`), returning `Result[(), E]`
so callback errors propagate directly without per-call workspace allocation.

- **`solve_ivp` (pure Plenty):** Explicit adaptive Dormand–Prince 5(4) with FSAL
  stage reuse, Hairer–Wanner automatic initial step selection, and Shampine's
  4th-order dense output for `t_eval`. Best default for non-stiff systems;
  `jacobian_evaluations` and `lu_decompositions` are always `0`.
- **`solve_ivp_radau` and `solve_ivp_radau_jac` (optional linalg engine):**
  Implicit L-stable 3-stage 5th-order Radau IIA solver with block-diagonalized
  real (`n × n`) and complex-pair (`2n × 2n`) simplified Newton systems,
  Jacobian and LU reuse, Gustafsson predictive step-size control, and cubic
  collocation dense output. Use for stiff systems (chemical kinetics, relaxation
  oscillators, semi-discretized PDEs). `solve_ivp_radau` approximates the
  Jacobian by forward finite differences; `solve_ivp_radau_jac` calls an
  analytical `jacobian(t, y, out)` callback filling the `n × n` matrix `out`.
- **Error control:** Local step error is measured with the weighted RMS norm
  `sqrt((1 / n) * sum((err_i / (atol + rtol * max(|y_i|, |y_new_i|)))²)) <= 1`.
- **Output points (`t_eval`):** When `Nothing`, `Solution.t` and `Solution.y`
  record every accepted solver step from `t0` through `t1`. When `Some(times)`,
  each requested time is interpolated via dense output without constraining
  internal step sizes; `times` must lie in `[min(t0, t1), max(t0, t1)]` and be
  strictly monotonic in the integration direction.
- **Step bounds** apply to accepted steps in either direction. The distance
  between consecutive solver times is at most `max_step`, including after
  rounding. Set `first_step = 0.0` for automatic initial step selection.
  `max_steps = 0` defaults to `100_000` accepted steps.
- **Allocation:** Allocates fixed-size stage workspaces once per call plus the
  `Solution.t` and `Solution.y` output lists (and `n × n` / `2n × 2n`
  `std.linalg` matrices, LU factors, and per-solve RHS/solution vectors in
  `solve_ivp_radau` and `solve_ivp_radau_jac`). Callbacks receive solver-owned
  mutable buffers so evaluations do not allocate.

```plenty
import std.numeric.integrate as integ
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError]:
    # Harmonic oscillator: y0' = y1, y1' = -y0, y(0) = [1, 0] -> y0(t) = cos(t).
    rhs = def(_t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), NumericError]:
        dydt[0] = y[1]
        dydt[1] = -y[0]
        Ok(())
    eval_at = [0.0, f64.PI * 0.5, f64.PI]?
    sol = integ.solve_ivp(&rhs, 0.0, f64.PI, &[1.0, 0.0]?, rtol=1e-7, atol=1e-9, t_eval=Some(&eval_at[:]))?
    print(len(sol.t), sol.y[0][1].fabs() < 1e-6, (sol.y[0][2] + 1.0).fabs() < 1e-6)?
    Ok(())
```
```output
3 True True
```

```plenty linalg
import std.math as math
import std.numeric.integrate as integ
from std.math import MathError
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError | MathError]:
    # Stiff linear equation: y' = -1000 * (y - cos(t)) - sin(t), y(0) = 0.
    rhs = def(t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), MathError]:
        dydt[0] = -1000.0 * (y[0] - math.cos(t)?) - math.sin(t)?
        Ok(())
    sol = integ.solve_ivp_radau(&rhs, 0.0, 1.5, &[0.0]?, rtol=1e-6, atol=1e-8)?
    exact = math.cos(1.5)?
    last = sol.y[0][-1]
    print((last - exact).fabs() < 1e-5, sol.steps < 200)?
    Ok(())
```
```output
True True
```

## Errors and limits

- `NumericError.Domain`: invalid tolerances (`rtol <= 0.0` or `atol <= 0.0` in
  ODE solvers; negative or both-zero tolerances in `quad`), empty `y0`,
  `max_step <= 0.0`, `first_step < 0.0` or `first_step > max_step`, `t_eval`
  points outside `[min(t0, t1), max(t0, t1)]` or not strictly monotonic in the
  direction of integration, length/shape mismatches in sample rules or resized
  callback buffers (`len(dydt) != n`, or `jac.rows() != n` / `jac.cols() != n`).
- `NumericError.NonFinite`: nonfinite inputs (`max_step` permits `+f64.INF`),
  nonfinite `t_eval` entries, or nonfinite callback outputs from `f`, `rhs`, or
  `jacobian`.
- `NumericError.Overflow`: finite inputs or intermediate values that overflow
  `f64` (including dense-output `t_eval` interpolation, finite-difference
  Jacobian quotients in `solve_ivp_radau`, transformed integrands in `quad`,
  and sample rule sums).
- `NumericError.Unconverged(report)`: `quad` exceeded `max_subintervals`, or an
  ODE solver reached `max_steps`, shrank the step size below `10 * machine
  epsilon * |t|`, or could no longer advance `t` in `f64` before reaching `t1`.
  For ODE solvers, `report.x` holds the last accepted state `y`, `report.fun`
  holds the last accepted time `t`, `report.iterations` holds accepted `steps`,
  and `report.evaluations` holds RHS evaluations.
- `NumericError.Linalg(error)`: non-allocation dense linear-algebra faults from
  `std.linalg` in `solve_ivp_radau` or `solve_ivp_radau_jac`.
- `NumericError.Allocation(error)`: storage allocation failure for solver
  workspaces, output arrays, or `std.linalg` buffers.
- Callback errors `E` propagate directly without wrapping.

## Acknowledgements

- `quad` implements the 21-point Gauss–Kronrod rule (`dqk21`), adaptive subdivision (`dqags`), infinite-interval substitution (`dqagi`), and Wynn's epsilon algorithm (`dqelg`) from [Netlib QUADPACK](https://www.netlib.org/quadpack/) (Piessens, de Doncker-Kapenga, Überhuber, and Kahaner, 1983, public domain).
- Non-uniform `simpson` implements Cartwright's quadratic weights ([Cartwright 2017](https://doi.org/10.1080/0020739X.2016.1277564)).
- `solve_ivp` implements Dormand–Prince 5(4) (J. R. Dormand & P. J. Prince, 1980, *J. Comput. Appl. Math.* 6(1):19–26), Shampine's 4th-order dense output (L. F. Shampine, 1986, *SIAM J. Numer. Anal.* 23(6):1227–1236), and Hairer & Wanner's `DOPRI5` step-size selection (E. Hairer, S. P. Nørsett & G. Wanner, *Solving Ordinary Differential Equations I*, 2nd ed., 1993).
- `solve_ivp_radau` and `solve_ivp_radau_jac` implement the 3-stage 5th-order Radau IIA method (`RADAU5`) from E. Hairer & G. Wanner, *Solving Ordinary Differential Equations II: Stiff and Differential-Algebraic Problems* (2nd ed., 1996, Chapter IV.8).
- Function and option names follow [SciPy `scipy.integrate`](https://docs.scipy.org/doc/scipy/reference/integrate.html).
