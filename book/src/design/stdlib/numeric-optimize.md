# `std.numeric.optimize`

`std.numeric.optimize` provides scalar and multivariate root finding, scalar
and multivariate minimization (unconstrained and box-constrained), nonlinear
least squares, curve fitting, and dense linear programming. Nonlinear solvers
accept fallible generic callbacks returning `Result[T, E]` and return
`Result[Root, NumericError | E]`, `Result[Minimum, NumericError | E]`, or
`Result[Fit, NumericError | E]`, propagating callback errors directly.

Scalar solvers, `minimize_nelder_mead`, `minimize_bfgs`, and `minimize_lbfgsb`
are pure Plenty and require no native engine. `least_squares`, `curve_fit`,
multivariate `root`, and `linprog` use [`std.linalg`](linalg.md) decompositions
and require the optional linalg engine.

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
    pub x: list[f64]      # one element for scalar solvers; length n for multivariate root
    pub fun: f64          # f(x) for scalar solvers; ||f(x)||_2 for multivariate root
    pub iterations: i64
    pub evaluations: i64

pub class Minimum:
    pub x: list[f64]      # one element for scalar minimization; length n for multivariate
    pub fun: f64          # f(x) at the minimum
    pub iterations: i64
    pub evaluations: i64

pub class Fit:
    pub x: list[f64]                  # fitted parameter vector
    pub fun: f64                      # 0.5 * ||r(x)||_2^2
    pub residual_norm: f64            # ||r(x)||_2
    pub residuals: list[f64]          # final residual vector r(x)
    pub covariance: Option[la.Matrix] # estimated parameter covariance, or Nothing if unidentifiable
    pub iterations: i64
    pub evaluations: i64

pub class LinearProgram:
    pub x: list[f64]          # optimal primal solution vector
    pub fun: f64              # optimal objective value cᵀx
    pub slack: list[f64]      # inequality slacks b_ub - A_ub x
    pub residual: list[f64]   # equality residuals b_eq - A_eq x
    pub iterations: i64       # total simplex pivots across Phase I and Phase II
```

Scalar solvers allocate only on return (or `Unconverged(Report)`). Multivariate
solvers allocate workspace once up front and pass `&list[f64]` / `&mut list[f64]`
buffers to callbacks so evaluations perform no per-call allocation.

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

## Multivariate minimization

```plenty fragment
pub def minimize_nelder_mead[E, F: Callable[[&list[f64]], Result[f64, E]]](
    f: &F, x0: &[f64],
    xtol: f64 = 1e-4, ftol: f64 = 1e-4,
    max_iterations: NonNegative[i64] = 0,
    max_evaluations: NonNegative[i64] = 0,
    adaptive: bool = True,
) -> Result[Minimum, NumericError | E]

pub def minimize_bfgs[E, F: Callable[[&list[f64], &mut list[f64]], Result[f64, E]]](
    f_and_gradient: &F, x0: &[f64],
    gtol: f64 = 1e-5,
    max_iterations: NonNegative[i64] = 0,
) -> Result[Minimum, NumericError | E]

pub def minimize_lbfgsb[E, F: Callable[[&list[f64], &mut list[f64]], Result[f64, E]]](
    f_and_gradient: &F, x0: &[f64],
    lower: &[f64], upper: &[f64],
    gtol: f64 = 1e-5, ftol: f64 = 2.220446049250313e-9,
    max_iterations: NonNegative[i64] = 0,
    memory: Positive[i64] = 10,
) -> Result[Minimum, NumericError | E]
```

- `minimize_nelder_mead` is derivative-free simplex minimization using Gao &
  Han's dimension-adaptive parameters by default (`adaptive=False` selects
  standard simplex parameters). Stops when all simplex vertices agree within
  `xtol` in every coordinate and `ftol` in function value. Passing `0` for
  `max_iterations` or `max_evaluations` selects `200 * n`.
- `minimize_bfgs` maintains an `n × n` inverse Hessian approximation with
  safeguarded strong Wolfe line search and stops when `||g||_inf <= gtol`.
  Passing `0` for `max_iterations` selects `200 * n`.
- `minimize_lbfgsb` minimizes smooth objectives subject to box bounds
  `lower[i] <= x[i] <= upper[i]` (`-f64.INF` and `+f64.INF` mark unbounded
  sides) using compact limited-memory BFGS updates, the Generalized Cauchy
  Point, direct primal subspace minimization, and projected Wolfe line search.
  Stops when the projected gradient infinity-norm is `<= gtol`, or when
  `ftol > 0.0` and a step satisfies `(f_old - fx) <= ftol * max(1.0, |f_old|, |fx|)`.
  Passing `0` for `max_iterations` selects `200 * n`. `memory` has a fixed
  ceiling of `64` (default `10`; literal or constant values above `64` are
  compile errors, and dynamic values above `64` trap).

When an analytical gradient is unavailable, wrap
[`std.numeric.differentiate.gradient`](numeric-differentiate.md#multivariate-derivatives)
inside the `f_and_gradient` callback.

```plenty
import std.numeric.optimize as opt
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError]:
    rosen = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
        t1 = 1.0 - x[0]
        t2 = x[1] - x[0] * x[0]
        g[0] = -2.0 * t1 - 400.0 * x[0] * t2
        g[1] = 200.0 * t2
        Ok(t1 * t1 + 100.0 * t2 * t2)
    res = opt.minimize_bfgs(&rosen, &[-1.2, 1.0]?)?
    print((res.x[0] - 1.0).fabs() < 1e-5, (res.x[1] - 1.0).fabs() < 1e-5)?
    boxed = opt.minimize_lbfgsb(&rosen, &[-1.2, 1.0]?, &[-2.0, -2.0]?, &[0.5, 2.0]?)?
    print((boxed.x[0] - 0.5).fabs() < 1e-5, (boxed.x[1] - 0.25).fabs() < 1e-5)?
    Ok(())
```
```output
True True
True True
```

## Nonlinear least squares, curve fitting, and systems of equations

These solvers call `std.linalg` decompositions and require the optional linalg
engine.

```plenty fragment
pub def least_squares[E, F: Callable[[&list[f64], &mut list[f64]], Result[(), E]]](
    residuals: &F, x0: &[f64], m: Positive[i64],
    lower: Option[&[f64]] = Nothing,
    upper: Option[&[f64]] = Nothing,
    ftol: f64 = 1e-8, xtol: f64 = 1e-8, gtol: f64 = 1e-8,
    max_iterations: NonNegative[i64] = 0,
    max_evaluations: NonNegative[i64] = 0,
) -> Result[Fit, NumericError | E]

pub def curve_fit[E, F: Callable[[f64, &list[f64]], Result[f64, E]]](
    model: &F, x: &[f64], y: &[f64], p0: &[f64],
    sigma: Option[&[f64]] = Nothing,
    absolute_sigma: bool = False,
    lower: Option[&[f64]] = Nothing,
    upper: Option[&[f64]] = Nothing,
    ftol: f64 = 1e-8, xtol: f64 = 1e-8, gtol: f64 = 1e-8,
    max_iterations: NonNegative[i64] = 0,
    max_evaluations: NonNegative[i64] = 0,
) -> Result[Fit, NumericError | E]

pub def root[E, F: Callable[[&list[f64], &mut list[f64]], Result[(), E]]](
    f: &F, x0: &[f64],
    xtol: f64 = 1.49012e-8, ftol: f64 = 1.49012e-8,
    max_iterations: NonNegative[i64] = 0,
    max_evaluations: NonNegative[i64] = 0,
) -> Result[Root, NumericError | E]
```

For these three solvers, `max_evaluations` counts residual vectors, including
finite differences for each free parameter and the final Jacobian used for
covariance. One `curve_fit` evaluation calls the model once per observation.
If the budget runs out before the Jacobian is complete, the solver returns
`Unconverged` with the last iterate and the number of evaluations used.

- `least_squares` minimizes `0.5 * ||r(x)||_2^2` over `m` residuals using
  SVD-based Levenberg–Marquardt when unbounded and Coleman–Li Trust-Region
  Reflective (TRF) when finite bounds are supplied. Passing `0` selects
  `max_iterations = 100 * n` and `max_evaluations = 100 * (n + 1)`.
  `Fit.covariance` holds `Some((JᵀJ)⁻¹)` when the final Jacobian has full
  column rank `n` and finite entries, or `Nothing` otherwise.
  The Jacobian uses finite differences, so tolerances near `1e-14` can be out
  of reach and give `Unconverged` at the minimum.
- `curve_fit` fits `y ≈ model(x, p)` with optional positive observation
  standard deviations `sigma` (minimizing `r_i = (model(x_i, p) - y_i) / sigma_i`,
  so larger `sigma_i` gives less weight) and box bounds; default iteration and
  evaluation budgets match `least_squares`. When `absolute_sigma=False`
  (default), `Fit.covariance` scales `(JᵀJ)⁻¹` by `||r||_2^2 / (m - n)` when
  `m > n` and full rank (else `Nothing`). When `absolute_sigma=True`,
  `Fit.covariance` is the unscaled `(JᵀJ)⁻¹` when `m >= n` and full rank.
- `root` solves square nonlinear systems `f(x) = 0` (`len(f) == len(x0)`) using
  Powell's hybrid dogleg method with rank-1 Broyden Jacobian updates and
  automatic finite-difference refresh. Passing `0` selects
  `max_iterations = 200 * (n + 1)` and `max_evaluations = 200 * (n + 1)`.
  `Root.fun` is `||f(x)||_2`.

```plenty linalg
import std.math as math
import std.numeric.optimize as opt
from std.math import MathError
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError | MathError]:
    xs = [0.0, 1.0, 2.0, 3.0, 4.0]?
    ys = [2.5, 1.85, 1.41, 1.11, 0.90]?
    model = def(t: f64, p: &list[f64]) -> Result[f64, MathError]:
        Ok(p[0] * math.exp(-p[1] * t)? + p[2])
    fit = opt.curve_fit(&model, &xs, &ys, &[2.0, 0.5, 0.5]?)?
    print(fit.residual_norm < 0.02, fit.covariance.is_some())?
    Ok(())
```
```output
True True
```

## Linear programming

```plenty fragment
pub def linprog(
    c: &[f64],
    a_ub: Option[&la.Matrix] = Nothing,
    b_ub: Option[&[f64]] = Nothing,
    a_eq: Option[&la.Matrix] = Nothing,
    b_eq: Option[&[f64]] = Nothing,
    lower: Option[&[f64]] = Nothing,
    upper: Option[&[f64]] = Nothing,
    tol: f64 = 1e-9,
    max_iterations: NonNegative[i64] = 0,
) -> Result[LinearProgram, NumericError]
```

Minimizes `cᵀx` subject to `A_ub x ≤ b_ub`, `A_eq x = b_eq`, and
`lower ≤ x ≤ upper` using a two-phase bounded revised simplex solver with LU
basis factorizations (`std.linalg.Matrix.lu`), product-form eta updates, Harris
two-pass ratio tests, and automatic Bland anti-cycling.

- **Engine requirement:** Requires the optional linalg engine to link (when
  both `a_ub` and `a_eq` are `Nothing`, the box LP solves in closed form
  without invoking LU at runtime).
- **Bounds:** `lower` defaults to `0.0` (`x ≥ 0`) and `upper` defaults to
  `+f64.INF` when omitted. Pass `-f64.INF` in `lower` for free or upper-bounded
  variables, and equal bounds `lower[j] == upper[j]` for fixed variables.
- **Constraint pairs:** `a_ub` and `b_ub` must either both be `Some` or both be
  `Nothing`, and likewise for `a_eq` and `b_eq`.
- **Iteration limit:** Passing `max_iterations = 0` selects
  `max(1000, 10 * (m + n_canon))` where `m` is the total constraint count and
  `n_canon` is the canonical variable count.
- **Feasibility and boundedness:** Infeasible problems return
  `NumericError.Infeasible`; problems with objectives unbounded below return
  `NumericError.Unbounded`.
- **Allocation:** Allocates canonical constraint storage, `std.linalg` basis LU
  factors, product-form eta buffers, and the `LinearProgram` output vectors
  (`x`, `slack`, `residual`). Box-only problems (`a_ub` and `a_eq` both
  `Nothing`) skip canonical constraint storage, LU factors, and eta buffers,
  allocating only bound validation and output vectors.

```plenty linalg
import std.linalg as la
import std.numeric.optimize as opt
from std.linalg import LinalgError
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError | LinalgError]:
    c = [-3.0, -2.0]?
    a_ub = la.matrix(2, 2, &[1.0, 1.0, 2.0, 1.0]?)?
    b_ub = [4.0, 5.0]?
    sol = opt.linprog(&c, a_ub=Some(&a_ub), b_ub=Some(&b_ub[:]))?
    print((sol.x[0] - 1.0).fabs() < 1e-9, (sol.x[1] - 3.0).fabs() < 1e-9, (sol.fun + 9.0).fabs() < 1e-9)?
    Ok(())
```
```output
True True True
```

## Errors and limits

- `NumericError.Domain`: negative tolerances, all-zero tolerance combinations,
  `gtol <= 0.0` (in `minimize_bfgs` and `minimize_lbfgsb`), `tol <= 0.0` (in
  `linprog`), `a >= b`, `x0 == x1`, empty `x0`/`x`/`p0`/`c`, length or shape
  mismatches across `x`/`y`/`sigma`/`lower`/`upper`/`a_ub`/`b_ub`/`a_eq`/`b_eq`,
  mismatched `Some`/`Nothing` constraint pairs in `linprog`, `+f64.INF` in
  `linprog` `lower` or `-f64.INF` in `linprog` `upper`, `sigma[i] <= 0.0`,
  `lower[i] > upper[i]`, or callbacks that resize their borrowed output buffer.
- `NumericError.NoBracket`: same-sign endpoints in `brentq` or `chandrupatla`.
- `NumericError.NonFinite`: nonfinite arguments or callback outputs (in
  `minimize_lbfgsb`, `least_squares`, `curve_fit`, and `linprog`, `lower`
  permits `-f64.INF` and `upper` permits `+f64.INF`; in `least_squares`,
  `curve_fit`, and `root`, nonfinite trial-step residuals shrink the
  trust-region radius, while nonfinite initial or finite-difference Jacobian
  evaluations return `NonFinite`).
- `NumericError.Overflow`: finite inputs or steps that overflow `f64` (in
  `newton`, `secant`, `minimize_nelder_mead`, `least_squares`, `curve_fit`,
  `root`, or `linprog` including shifted right-hand sides, basis solves, and
  final objective/slack/residual evaluation).
- `NumericError.Infeasible`: no primal point satisfies the linear constraints
  and variable bounds in `linprog`.
- `NumericError.Unbounded`: the linear objective `cᵀx` is unbounded below over
  the feasible region in `linprog`.
- `NumericError.Unconverged(report)`: iteration or evaluation limit reached, or
  line-search / trust-region / derivative stagnation before tolerances are met;
  retains the last iterate, objective/residual value, and counts.
- `NumericError.Linalg(error)`: non-allocation dense linear-algebra faults from
  `std.linalg` in `least_squares`, `curve_fit`, `root`, and `linprog`.
- `NumericError.Allocation(error)`: storage allocation failure for result
  records (`Root`, `Minimum`, `Fit`, `LinearProgram`, `Report`) or solver
  workspaces (including allocations inside `std.linalg`).
- `memory` in `minimize_lbfgsb` has a fixed ceiling of `64` (compile error for
  literals/constants above `64`; runtime trap for dynamic values above `64`).
- Callback errors `E` propagate directly without wrapping.

## Acknowledgements

- `brentq` and `minimize_scalar` implement Richard P. Brent, *Algorithms for Minimization without Derivatives* (1973), Chapters 4 and 5; API names follow [SciPy `scipy.optimize`](https://docs.scipy.org/doc/scipy/reference/optimize.html).
- `chandrupatla` implements T. R. Chandrupatla (1997), "A new hybrid quadratic/bisection algorithm for finding the zero of a nonlinear function without using derivatives", *Advances in Engineering Software* 28(3):145–149.
- `minimize_nelder_mead` uses adaptive simplex parameters from F. Gao & L. Han (2012), "Implementing the Nelder-Mead simplex algorithm with adaptive parameters", *Computational Optimization and Applications* 51(1):259–277.
- `minimize_bfgs` and strong Wolfe line search follow J. Nocedal & S. J. Wright, *Numerical Optimization* (2nd ed., 2006), Chapters 3 and 6.
- `minimize_lbfgsb` follows R. H. Byrd, P. Lu, J. Nocedal & C. Zhu (1995), "A Limited Memory Algorithm for Bound Constrained Optimization", *SIAM J. Sci. Comput.* 16(5):1190–1208, and J. L. Morales & J. Nocedal (2011), *ACM TOMS* 38(1).
- `least_squares` and `root` follow J. J. Moré (1978) (MINPACK `lmdif`), M. A. Branch, T. F. Coleman & Y. Li (1999) (Trust-Region Reflective), and M. J. D. Powell (1970) (MINPACK `hybrd`).
- `linprog` implements the two-phase bounded revised simplex method following V. Chvátal, *Linear Programming* (1983), I. Maros, *Computational Techniques of the Simplex Method* (2003), P. M. J. Harris (1973) (two-pass ratio test), and R. G. Bland (1977) (anti-cycling rule); API design follows [SciPy `scipy.optimize.linprog`](https://docs.scipy.org/doc/scipy/reference/generated/scipy.optimize.linprog.html).
