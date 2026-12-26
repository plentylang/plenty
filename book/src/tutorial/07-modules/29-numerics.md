# Solve equations, integrate, and use statistical distributions

The `std.numeric` family and `std.stat` handle everyday scientific computing in
Plenty. Scalar routines, special functions, interpolation, differentiation, and
multivariate minimization run in pure Plenty with no native dependencies;
linalg-backed fitting and root solvers (`polyfit`, degree ≥ 3 `roots`,
`least_squares`, `curve_fit`, and multivariate `root`) use the optional
`std.linalg` engine. All callbacks return `Result`, so math failures propagate
directly instead of turning into silent NaNs.

## Grids, accurate sums, and special functions

`std.numeric` provides grids (`linspace`, `logspace`) and accurate reductions
(`fsum`, `dot`, `norm`). `std.numeric.special` adds `gamma`, `lgamma`,
`digamma`, `beta`, `erf`/`erfc` and regularized incomplete gamma/beta functions
with their inverses:

```plenty
import std.numeric as num
import std.numeric.special as sp
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError]:
    grid = num.linspace(0.0, 1.0, 5)?
    print(grid)?
    # fsum keeps full precision even when large terms cancel.
    print(num.fsum(&[1e16, 1.0, -1e16]?)?)?
    print(sp.gamma(5.0)?, (sp.erf(1.0)? - 0.8427007929497149).fabs() < 1e-12)?
    Ok(())
```
```output
[0.0, 0.25, 0.5, 0.75, 1.0]
1.0
24.0 True
```

## Roots, minima, integrals, and derivatives

Pass a closure returning `Result[f64, E]` to `std.numeric.optimize`,
`std.numeric.integrate` and `std.numeric.differentiate`. Here we find the fixed
point `cos(x) = x`, minimize a smooth function on `[0, 5]`, integrate a
Gaussian over the entire real line, and verify a derivative:

```plenty
import std.math as math
import std.numeric.differentiate as diff
import std.numeric.integrate as integ
import std.numeric.optimize as opt
from std.math import MathError
from std.numeric import NumericError

def main() -> Result[(), IoError | NumericError | MathError]:
    root = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(math.cos(x)? - x)), 0.0, 1.0)?
    minimum = opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok((x - 2.0) * (x - 2.0) + 3.0)), 0.0, 5.0)?
    area = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.exp(-x * x)), -f64.INF, f64.INF)?
    slope = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.exp(x)), 0.0)?
    print((root.x[0] - 0.7390851332151607).fabs() < 1e-11)?
    print((minimum.x[0] - 2.0).fabs() < 1e-7, (minimum.fun - 3.0).fabs() < 1e-12)?
    print((area.value - f64.PI.sqrt()).fabs() < 1e-8)?
    print((slope.value - 1.0).fabs() < 1e-10)?
    Ok(())
```
```output
True
True True
True
True
```

When a solver hits its iteration limit, it returns
`Err(NumericError.Unconverged(report))` so callers cannot accidentally ignore
non-convergence, while still keeping the last iterate in `report.x`.

## Confidence intervals with Student's t

`std.stat` builds Student's t, chi-squared, F, gamma, beta, binomial and
Poisson distributions on top of `std.numeric.special`. Computing a two-sided
95% confidence interval for a small sample uses `student_t(df).inverse_cdf`:

```plenty
import std.stat as stat
from std.stat import StatError

def main() -> Result[(), AllocError | IoError | StatError]:
    sample = [10.2, 9.8, 10.5, 10.1, 9.9, 10.4]?
    mean = stat.mean(&sample)?
    se = stat.stdev(&sample)? / f64(len(sample)).sqrt()
    t = stat.student_t(f64(len(sample) - 1))?
    crit = t.inverse_cdf(0.975)?
    print((crit - 2.570581835636313).fabs() < 1e-11)?
    print(mean - crit * se < 10.0 and mean + crit * se > 10.3)?
    Ok(())
```
```output
True
True
```

## Interpolation and multivariate optimization

`std.numeric.interpolate` builds reusable linear, cubic spline, and
monotone-preserving PCHIP interpolants, while `std.numeric.optimize` handles
multivariate minimization (`minimize_nelder_mead`, `minimize_bfgs`,
`minimize_lbfgsb`) without a native engine:

```plenty
import std.numeric.interpolate as ip
import std.numeric.optimize as opt
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError]:
    spline = ip.cubic_spline(&[0.0, 1.0, 2.0, 3.0]?, &[0.0, 1.0, 8.0, 27.0]?)?
    print((spline.at(1.5)? - 3.375).fabs() < 1e-12)?
    rosen = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
        t1 = 1.0 - x[0]
        t2 = x[1] - x[0] * x[0]
        g[0] = -2.0 * t1 - 400.0 * x[0] * t2
        g[1] = 200.0 * t2
        Ok(t1 * t1 + 100.0 * t2 * t2)
    res = opt.minimize_bfgs(&rosen, &[-1.2, 1.0]?)?
    print((res.x[0] - 1.0).fabs() < 1e-5, (res.x[1] - 1.0).fabs() < 1e-5)?
    Ok(())
```
```output
True
True True
```

## Curve fitting and plotting an end-to-end model

When the optional [`std.linalg`](../../design/stdlib/linalg-engine.md) engine is
available, `curve_fit`, `least_squares`, multivariate `root`, `polyfit`, and
`roots` connect directly to `std.plot` via `list[f64]`:

```plenty linalg
import std.math as math
import std.numeric as num
import std.numeric.optimize as opt
import std.plot as gg
from std.math import MathError
from std.numeric import NumericError
from std.plot import Column, PlotError

def decay(t: f64, p: &list[f64]) -> Result[f64, MathError]:
    Ok(p[0] * math.exp(-p[1] * t)? + p[2])

def main() -> Result[(), AllocError | IoError | NumericError | MathError | PlotError]:
    t = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]?
    y = [2.5, 1.85, 1.41, 1.11, 0.90, 0.76]?
    fit = opt.curve_fit(&decay, &t, &y, &[2.0, 0.4, 0.5]?)?
    grid = num.linspace(0.0, 5.0, 50)?
    mut curve = list[f64].with_capacity(len(grid))?
    for s in &grid:
        curve.append(decay(*s, &fit.x)?)?
    points = gg.table([("t", Column.Num(t)), ("y", Column.Num(y))]?)?
    line = gg.table([("t", Column.Num(grid)), ("y", Column.Num(curve))]?)?
    chart = gg.ggplot(points, gg.aes("t", "y"), [
        gg.geom_point(),
        gg.geom_line(data=line, colour="#B22222"),
    ]?)?
    warnings = chart.save("decay.svg", width=6.0, height=4.0)?
    print(fit.residual_norm < 0.02, fit.covariance.is_some(), len(warnings) == 0)?
    Ok(())
```
```output
True True True
```

## Solving ODEs and computing frequency spectra

`std.numeric.integrate.solve_ivp` integrates initial-value problems `y' = f(t, y)`
in pure Plenty with Dormand–Prince 5(4) and continuous dense output (`t_eval`),
writing derivatives into a solver-owned buffer so step evaluations do not
allocate. `std.numeric.fft` computes arbitrary-length complex and real FFTs
over [`std.complex`](../../design/stdlib/complex.md):

```plenty
import std.math as math
import std.numeric as num
import std.numeric.fft as fft
import std.numeric.integrate as integ
from std.math import MathError
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError | MathError]:
    # Harmonic oscillator: y'' = -y, written as y0' = y1, y1' = -y0
    osc = def(_t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), NumericError]:
        dydt[0] = y[1]
        dydt[1] = -y[0]
        Ok(())
    t_grid = num.linspace(0.0, 2.0 * f64.PI, 33)?
    sol = integ.solve_ivp(&osc, 0.0, 2.0 * f64.PI, &[1.0, 0.0]?, rtol=1e-8, atol=1e-10, t_eval=Some(&t_grid[:]))?
    # Sample 32 points (one full period of cos) and locate the dominant frequency bin.
    mut samples: list[f64] = []?
    for i in range(32):
        samples.append(sol.y[0][i])?
    spec = fft.rfft(&samples)?
    freqs = fft.rfftfreq(32, d=1.0 / 32.0)?
    print((sol.y[0][32] - 1.0).fabs() < 1e-6, spec[1].abs() > 15.9, (freqs[1] - 1.0).fabs() < 1e-12)?
    Ok(())
```
```output
True True True
```

For stiff ODEs (`solve_ivp_radau`, `solve_ivp_radau_jac`) and dense linear
programming (`opt.linprog`), see [`std.numeric.integrate`](../../design/stdlib/numeric-integrate.md)
and [`std.numeric.optimize`](../../design/stdlib/numeric-optimize.md) (both use
the optional `std.linalg` engine).

See the [`std.numeric`](../../design/stdlib/numeric.md),
[`std.linalg`](../../design/stdlib/linalg.md), and
[`std.stat`](../../design/stdlib/stat.md) reference pages for tolerances,
error variants, and sampling contracts.
