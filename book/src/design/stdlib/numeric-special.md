# `std.numeric.special`

`std.numeric.special` provides `f64` special mathematical functions: the gamma
and beta families, regularized incomplete gamma and beta functions with their
inverses, and error functions with their inverses. Every function allocates
nothing and returns `Result[f64, NumericError]` from
[`std.numeric`](numeric.md).

```plenty
import std.numeric.special as sp
from std.numeric import NumericError

def main() -> Result[(), IoError | NumericError]:
    print(sp.gamma(5.0)?, sp.beta(2.0, 3.0)?)?
    print(sp.erf(0.0)?, sp.erfc(0.0)?)?
    p = sp.gammainc(2.5, 3.0)?
    x = sp.gammaincinv(2.5, p)?
    print((x - 3.0).fabs() < 1e-13)?
    q = sp.betainc(2.0, 5.0, 0.3)?
    u = sp.betaincinv(2.0, 5.0, q)?
    print((u - 0.3).fabs() < 1e-13)?
    Ok(())
```
```output
24.0 0.08333333333333333
0.0 1.0
True
True
```

## Gamma and beta functions

| Function | Domain | Behavior and errors |
|---|---|---|
| `gamma(x: f64)` | Finite `x`, not `0, -1, -2, ...` | Euler gamma function; exact for integers `1..=23`; overflows above `~171.62`. Errors: `Domain`, `NonFinite`, `Overflow`. |
| `lgamma(x: f64)` | Finite `x`, not `0, -1, -2, ...` | `ln(\|Gamma(x)\|)`, exact `0.0` at `1` and `2`, Taylor series near `1` and `2`. Errors: `Domain`, `NonFinite`, `Overflow`. |
| `digamma(x: f64)` | Finite `x`, not `0, -1, -2, ...` | Logarithmic derivative `Gamma'(x) / Gamma(x)`. Errors: `Domain`, `NonFinite`, `Overflow`. |
| `lbeta(a: f64, b: f64)` | Finite `a > 0`, `b > 0` | `ln(B(a, b))` using Stirling correction differences and ratio form so `a + b` does not overflow. Errors: `Domain`, `NonFinite`, `Overflow`. |
| `beta(a: f64, b: f64)` | Finite `a > 0`, `b > 0` | `Gamma(a) * Gamma(b) / Gamma(a + b)`. Errors: `Domain`, `NonFinite`, `Overflow`. |

## Error functions

| Function | Domain | Endpoints and errors |
|---|---|---|
| `erf(x: f64)` | Non-NaN `x` | `erf(-inf) = -1.0`, `erf(inf) = 1.0`. Errors: `NonFinite` (NaN). |
| `erfc(x: f64)` | Non-NaN `x` | `erfc(-inf) = 2.0`, `erfc(inf) = 0.0`. Errors: `NonFinite` (NaN). |
| `erfinv(y: f64)` | Finite `-1 <= y <= 1` | `erfinv(-1) = -inf`, `erfinv(1) = inf`. Errors: `Domain`, `NonFinite`. |
| `erfcinv(q: f64)` | Finite `0 <= q <= 2` | `erfcinv(0) = inf`, `erfcinv(2) = -inf`. Errors: `Domain`, `NonFinite`. |

`erf` and `erfc` use Cody's rational Chebyshev approximations with split
exponential arguments, staying within 4 ULP across `[-26, 26]`. `erfinv` and
`erfcinv` refine an initial estimate with Halley's method (delegating
`0.25 <= q <= 1.75` to `erfinv(1 - q)` to avoid cancellation near `q = 1`),
retaining near-machine precision into deep tails such as `erfcinv(1e-100)`.

## Incomplete gamma and beta functions

| Function | Definition and domain | Endpoints and errors |
|---|---|---|
| `gammainc(a: f64, x: f64)` | Regularized lower `P(a, x)`, finite `a > 0`, non-NaN `x >= 0` (allows `x = inf`) | `P(a, 0) = 0`, `P(a, inf) = 1`. Errors: `Domain`, `NonFinite`. |
| `gammaincc(a: f64, x: f64)` | Regularized upper `Q(a, x) = 1 - P(a, x)`, finite `a > 0`, non-NaN `x >= 0` (allows `x = inf`) | `Q(a, 0) = 1`, `Q(a, inf) = 0`. Errors: `Domain`, `NonFinite`. |
| `gammaincinv(a: f64, p: f64)` | `x` such that `P(a, x) = p`, finite `a > 0`, `0 <= p <= 1` | `p = 0 -> 0`, `p = 1 -> inf`. Errors: `Domain`, `NonFinite`, `Overflow`. |
| `gammainccinv(a: f64, q: f64)` | `x` such that `Q(a, x) = q`, finite `a > 0`, `0 <= q <= 1` | `q = 1 -> 0`, `q = 0 -> inf`. Errors: `Domain`, `NonFinite`, `Overflow`. |
| `betainc(a: f64, b: f64, x: f64)` | Regularized incomplete beta `I_x(a, b)`, finite `a > 0`, `b > 0`, `0 <= x <= 1` | `x = 0 -> 0`, `x = 1 -> 1`. Errors: `Domain`, `NonFinite`, `Overflow`. |
| `betaincinv(a: f64, b: f64, p: f64)` | `x` such that `I_x(a, b) = p`, finite `a > 0`, `b > 0`, `0 <= p <= 1` | `p = 0 -> 0`, `p = 1 -> 1`. Errors: `Domain`, `NonFinite`, `Overflow`. |

`gammainc` and `gammaincc` combine a power series (`x < a + 1`), Lentz's
modified continued fraction (`x >= a + 1`, plus `gammaincc` for `a < 1` and
`x >= 0.5`), and Temme's uniform asymptotic expansion when `a >= 100` and
`|x - a| / a <= 0.5`. For `a < 1` and `x < 0.5`, `gammaincc` evaluates the
upper tail directly so that small probabilities survive when the lower tail
rounds to one.

`betainc` uses the symmetry relation
`I_x(a, b) = 1 - I_{1-x}(b, a)` above `(a + 1) / (a + b + 2)`, ratio-form Lentz
continued fractions, DiDonato–Morris `bgrat` for skewed large parameters, and
Temme's uniform asymptotic expansion for `a, b >= 1e6` near the mean. Both
inverses use safeguarded Halley and geometric bisection, inverting the smaller
coordinate directly.

## Accuracy and allocation

None of these functions allocates heap storage. Over standard finite input
ranges, `erf`, `erfc`, `lgamma`, `digamma`, and `lbeta` stay within a few ULPs
(<= 16 ULP), `gamma` stays within 64 ULP across `[0.5, 171.6]`, and `gammainc`,
`gammaincc`, `betainc`, and their inverses stay within `1e-12` relative error
away from extreme ill-conditioned boundary singularities.

## Acknowledgements

- `erf` and `erfc` use W. J. Cody's rational Chebyshev tables from [Netlib SPECFUN](https://www.netlib.org/specfun/erf) (Argonne National Laboratory, public domain; see Cody 1969, *Math. Comp.* 23:631–637).
- `gamma` uses Paul Godfrey's `g=7` Lanczos approximation and Stirling Bernoulli expansions.
- Large-parameter asymptotics and prefactors follow [Temme (1979, 1992)](https://doi.org/10.1137/0510071) and [DiDonato and Morris (1986, 1992)](https://doi.org/10.1145/22721.23109).
- Continued fraction evaluation uses Lentz's modified algorithm; function names follow [SciPy `scipy.special`](https://docs.scipy.org/doc/scipy/reference/special.html).
