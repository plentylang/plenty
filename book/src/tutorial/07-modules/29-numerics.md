# Solve equations, integrate, and use statistical distributions

The `std.numeric` family and `std.stat` handle everyday scientific computing in
pure Plenty without external dependencies. All callbacks return `Result`, so
math failures propagate directly instead of turning into silent NaNs.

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

See the [`std.numeric`](../../design/stdlib/numeric.md) and
[`std.stat`](../../design/stdlib/stat.md) reference pages for tolerances,
error variants, and sampling contracts.
