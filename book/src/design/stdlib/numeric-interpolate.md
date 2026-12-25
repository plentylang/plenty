# `std.numeric.interpolate`

`std.numeric.interpolate` constructs reusable 1-D interpolants from strictly
increasing knot coordinates `(x, y)` and supports evaluation (`at`, `at_all`),
exact analytical derivatives (`derivative`), and exact analytical definite
integrals (`integrate`). All operations are written in pure Plenty and require
no native engine.

```plenty
import std.math as math
import std.numeric.interpolate as ip
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError | math.MathError]:
    xs = [0.0, 1.0, 2.0, 3.0, 4.0]?
    ys = [0.0, 1.0, 8.0, 27.0, 64.0]?
    spline = ip.cubic_spline(&xs, &ys, boundary=ip.Boundary.NotAKnot)?
    # Not-a-knot reproduces cubics exactly.
    print((spline.at(2.5)? - 15.625).fabs() < 1e-12)?
    print((spline.derivative(2.5, order=1)? - 18.75).fabs() < 1e-12)?
    print((spline.integrate(0.0, 4.0)? - 64.0).fabs() < 1e-12)?
    mono = ip.pchip(&xs, &ys)?
    print(mono.at(2.5)? > 8.0 and mono.at(2.5)? < 27.0)?
    Ok(())
```
```output
True
True
True
True
```

## Constructors and boundary modes

```plenty fragment
@copy
pub enum Boundary:
    NotAKnot
    Natural
    Clamped(f64, f64)

pub def linear(
    x: &[f64],
    y: &[f64],
    extrapolate: bool = False,
) -> Result[Linear1D, NumericError]

pub def cubic_spline(
    x: &[f64],
    y: &[f64],
    boundary: Boundary = Boundary.NotAKnot,
    extrapolate: bool = False,
) -> Result[CubicSpline, NumericError]

pub def pchip(
    x: &[f64],
    y: &[f64],
    extrapolate: bool = False,
) -> Result[Pchip, NumericError]
```

| Interpolant | Smoothness | Properties |
|---|---|---|
| `Linear1D` (`linear`) | $C^0$ | Piecewise linear; preserves monotonicity and bounds |
| `CubicSpline` (`cubic_spline`) | $C^2$ | Global cubic spline; `NotAKnot` (default, continuous $S'''$ at interior edge knots; reduces to linear for $n=2$ and quadratic for $n=3$), `Natural` ($S''=0$ at both ends), or `Clamped(d0, dn)` (prescribed endpoint slopes) |
| `Pchip` (`pchip`) | $C^1$ | Shape- and monotonicity-preserving piecewise cubic Hermite spline with no overshoot on monotone data |

All constructors require `len(x) >= 2`, `len(x) == len(y)`, finite coordinates
and values, and strictly increasing `x[i] < x[i + 1]`.

## Methods

Every interpolant borrows `self` and allocates nothing during `at`,
`derivative`, or `integrate`:

| Method | Behavior | Allocation |
|---|---|---|
| `at(self, t: f64) -> Result[f64, NumericError]` | Evaluate at `t` using binary search on knots | None |
| `at_all(self, grid: &[f64]) -> Result[list[f64], NumericError]` | Evaluate at every point in `grid` | Output list of `len(grid)` |
| `derivative(self, t: f64) -> Result[f64, NumericError]` | (`Linear1D`) Piecewise constant slope on the segment containing `t` | None |
| `derivative(self, t: f64, order: Positive[i64] = 1) -> Result[f64, NumericError]` | (`CubicSpline`, `Pchip`) Exact 1st, 2nd, or 3rd derivative; fixed ceiling `3` | None |
| `integrate(self, a: f64, b: f64) -> Result[f64, NumericError]` | Exact piecewise definite integral $\int_a^b S(t)\,dt$; supports `a > b` (signed) and `a == b` (`0.0`) | None |

## Errors and limits

- `len(x) < 2`, `len(x) != len(y)`, non-increasing `x`, or evaluating outside
  `[x[0], x[-1]]` when `extrapolate=False` returns `NumericError.Domain`.
- Nonfinite knots, values, clamped slopes, or query points return
  `NumericError.NonFinite`.
- Nonfinite intermediate slopes, coefficients, or extrapolated results return
  `NumericError.Overflow`.
- `order` on `CubicSpline.derivative` and `Pchip.derivative` has a fixed
  ceiling of `3` (compile error for literals/constants above 3; traps at
  runtime for dynamic values above 3).
- Storage allocation failures return `NumericError.Allocation(AllocError)`.

## Acknowledgements

- `CubicSpline` follows C. de Boor, *A Practical Guide to Splines* (1978), and [SciPy `scipy.interpolate.CubicSpline`](https://docs.scipy.org/doc/scipy/reference/generated/scipy.interpolate.CubicSpline.html).
- `Pchip` follows F. N. Fritsch & R. E. Carlson (1980), F. N. Fritsch & J. Butland (1984), and C. Moler's endpoint slope rule as implemented in [SciPy `PchipInterpolator`](https://docs.scipy.org/doc/scipy/reference/generated/scipy.interpolate.PchipInterpolator.html).
