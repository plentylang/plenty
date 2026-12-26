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
| `std.numeric` | `NumericError`, `Report`, grids, accurate summation, dot product, norm, differences, polynomial evaluation, fitting (`polyfit`) and roots (`roots`) |
| [`std.numeric.special`](numeric-special.md) | Gamma, log-gamma, digamma, beta, regularized incomplete gamma/beta with inverses, `erf`/`erfc`/`erfinv`/`erfcinv` |
| [`std.numeric.optimize`](numeric-optimize.md) | Scalar and multivariate root finding, scalar and multivariate minimization (Nelder–Mead, BFGS, L-BFGS-B), nonlinear least squares, `curve_fit` and dense linear programming (`linprog`) |
| [`std.numeric.integrate`](numeric-integrate.md) | Adaptive Gauss–Kronrod quadrature (`quad`, finite and infinite limits), `trapezoid`, `simpson`, and ODE initial-value solvers (`solve_ivp` Dormand–Prince 5(4), stiff `solve_ivp_radau`) |
| [`std.numeric.differentiate`](numeric-differentiate.md) | Scalar Ridders/Richardson `derivative` plus finite-difference `gradient`, `jacobian` and `hessian` |
| [`std.numeric.interpolate`](numeric-interpolate.md) | Piecewise linear, cubic spline (natural, clamped, not-a-knot) and monotone PCHIP interpolation |
| [`std.numeric.fft`](numeric-fft.md) | Arbitrary-length complex and real Fast Fourier Transforms (`fft`, `ifft`, `rfft`, `irfft`) and frequency bins (`fftfreq`, `rfftfreq`) |
| [`std.linalg`](linalg.md) | Dense `f64` matrices, products, solves and decompositions |
| [`std.stat`](stat.md) | Descriptive statistics and continuous/discrete probability distributions |

## Shared types

`Report` carries the final state when a solver reaches its iteration or
subinterval budget:

```plenty fragment
pub class Report:
    pub x: list[f64]      # last iterate or ODE state y; one element for scalar solvers, empty for quad
    pub fun: f64          # objective value, residual, last integral estimate, or last ODE time t
    pub iterations: i64   # iterations, ODE steps, or subintervals used
    pub evaluations: i64
```

`NumericError` is the shared error enum for `std.numeric` and its submodules:

| Variant | Meaning |
|---|---|
| `Domain` | Invalid argument (empty/inverted bracket, non-positive tolerance, mismatched lengths, pole, non-positive base, duplicate grid points) |
| `NoBracket` | Bracket endpoints have the same nonzero sign |
| `NonFinite` | An input or callback result was NaN or infinite (where finite values are required) |
| `Overflow` | Finite inputs produced an unrepresentable nonfinite result |
| `Infeasible` | Constraints admit no feasible solution (for example in `linprog`) |
| `Unbounded` | Objective is unbounded over the feasible region (for example in `linprog`) |
| `Unconverged(Report)` | Iteration, evaluation, step or subinterval limit reached; retains the last iterate and counts |
| `Linalg(la.LinalgError)` | Underlying dense linear-algebra failure (non-allocation faults from `std.linalg`) |
| `Allocation(AllocError)` | Storage allocation failed (including allocation failures originating in `std.linalg`) |

## Array helpers

All sequence readers borrow `&[f64]` without copying and reject NaN or infinity
with `NumericError.NonFinite`. Output-list helpers return
`Result[list[f64], NumericError]` (reporting storage failure as
`Allocation(AllocError)`); scalar reductions return `Result[f64, NumericError]`
and allocate nothing on the heap.

| Signature | Behavior and errors | Allocation |
|---|---|---|
| `linspace(start: f64, stop: f64, n: Positive[i64]) -> Result[list[f64], NumericError]` | `n` evenly spaced points on `[start, stop]` with exact endpoints; `n=1` returns `[start]`. Errors: `NonFinite`, `Overflow`, `Allocation`. | Output list of length `n` |
| `logspace(start: f64, stop: f64, n: Positive[i64], base: f64 = 10.0) -> Result[list[f64], NumericError]` | `base.pow(e)` for `e` in `linspace(start, stop, n)`. Errors: `Domain` (`base <= 0`), `NonFinite`, `Overflow`, `Allocation`. | Output list of length `n` |
| `cumsum(values: &[f64]) -> Result[list[f64], NumericError]` | Prefix sums via compressed Shewchuk expansion with two-tier overflow fallback; empty returns `[]`. Errors: `NonFinite`, `Overflow`, `Allocation`. | Output list of length `len(values)` |
| `diff(values: &[f64]) -> Result[list[f64], NumericError]` | Adjacent differences `values[i+1] - values[i]`; length `<= 1` returns `[]`. Errors: `NonFinite`, `Overflow`, `Allocation`. | Output list of length `max(0, len - 1)` |
| `fsum(values: &[f64]) -> Result[f64, NumericError]` | Correctly rounded IEEE `f64` sum via compressed Shewchuk expansion with two-tier overflow fallback; empty returns `0.0`. Errors: `NonFinite`, `Overflow`. | None |
| `dot(a: &[f64], b: &[f64]) -> Result[f64, NumericError]` | Accurate inner product via Veltkamp–Dekker `two_prod` and per-term power-of-two tiered Shewchuk summation. Errors: `Domain` (length mismatch), `NonFinite`, `Overflow`. | None |
| `norm(values: &[f64]) -> Result[f64, NumericError]` | Scaled Euclidean 2-norm without spurious overflow or underflow; empty returns `0.0`. Errors: `NonFinite`, `Overflow`. | None |
| `polyval(coefficients: &[f64], x: f64) -> Result[f64, NumericError]` | Horner evaluation with highest degree first (`c[0]*x^(n-1) + ... + c[n-1]`); empty returns `0.0`. Errors: `NonFinite`, `Overflow`. | None |
| `polyfit(x: &[f64], y: &[f64], degree: NonNegative[i64]) -> Result[list[f64], NumericError]` | Least-squares polynomial fit of degree `degree` (highest degree first) using a column-scaled Vandermonde matrix and `std.linalg.Matrix.lstsq` (requires the linalg engine). Errors: `Domain`, `NonFinite`, `Overflow`, `Linalg`, `Allocation`. | Vandermonde workspace and output list |
| `roots(coefficients: &[f64]) -> Result[(list[f64], list[f64]), NumericError]` | Complex roots `(real, imag)` of a highest-degree-first polynomial. Strips leading/trailing zeros; degrees 0–2 use closed-form formulas; degree ≥ 3 uses a Parlett–Reinsch balanced companion matrix and `std.linalg.Matrix.eig` (requires the linalg engine). Errors: `NonFinite`, `Overflow`, `Linalg`, `Allocation`. | Companion workspace (deg ≥ 3) and output lists |

`fsum` and `cumsum` run Shewchuk's in-place compression pass to keep expansions
within fixed inline workspace, and fall back to a two-tier power-of-two
accumulator on intermediate overflow so canceling sums such as
`[1e308, 1e308, -1e308, -1e308, 1e-200]` return `1e-200` while true overflows
return `NumericError.Overflow`. `dot` scales each pair independently by exact
powers of two so mixed-scale vectors (`[1e200, 1e-200] · [1e-200, 1e200]`)
neither underflow nor overflow.

See the [numerics tutorial](../../tutorial/07-modules/29-numerics.md) for an
end-to-end walkthrough.

## Acknowledgements

- `fsum` follows [Shewchuk (1997)](https://people.eecs.berkeley.edu/~jrs/papers/robustr.pdf) for exact adaptive floating-point expansion and compression, and adapts the half-even rounding pass from [CPython `math.fsum`](https://github.com/python/cpython/blob/b3714a5fb7a/Modules/mathmodule.c) (PSF-2.0).
- `dot` combines Veltkamp–Dekker splitting ([Dekker 1971](https://doi.org/10.1007/BF01397083)) with Shewchuk summation.
- Helper names and `polyval` coefficient order follow [NumPy](https://numpy.org/).
