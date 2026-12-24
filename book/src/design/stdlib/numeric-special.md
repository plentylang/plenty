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

| Function | Domain | Behavior |
|---|---|---|
| `gamma(x)` | Finite `x`, not `0, -1, -2, ...` | Euler gamma function; exact for integers `1..=23`; overflows above `~171.62` |
| `lgamma(x)` | Finite `x`, not `0, -1, -2, ...` | `ln(\|Gamma(x)\|)`, exact `0.0` at `1` and `2`, Taylor series near `1` and `2` |
| `digamma(x)` | Finite `x`, not `0, -1, -2, ...` | Logarithmic derivative `Gamma'(x) / Gamma(x)` |
| `lbeta(a, b)` | Finite `a > 0`, `b > 0` | `ln(B(a, b))` using Stirling correction differences to avoid large-argument cancellation |
| `beta(a, b)` | Finite `a > 0`, `b > 0` | `Gamma(a) * Gamma(b) / Gamma(a + b)` |

Poles and non-positive beta arguments return `NumericError.Domain`. Nonfinite
inputs return `NumericError.NonFinite`, and finite inputs whose result exceeds
`f64` range return `NumericError.Overflow`.

## Error functions

| Function | Domain | Endpoints |
|---|---|---|
| `erf(x)` | Non-NaN `x` | `erf(-inf) = -1.0`, `erf(inf) = 1.0` |
| `erfc(x)` | Non-NaN `x` | `erfc(-inf) = 2.0`, `erfc(inf) = 0.0` |
| `erfinv(y)` | Finite `-1 <= y <= 1` | `erfinv(-1) = -inf`, `erfinv(1) = inf` |
| `erfcinv(q)` | Finite `0 <= q <= 2` | `erfcinv(0) = inf`, `erfcinv(2) = -inf` |

`erf` and `erfc` use Cody's rational Chebyshev approximations with split
exponential arguments, staying within ~2 ULP across `[-26, 26]`. `erfinv` and
`erfcinv` refine an initial estimate with Halley's method to near machine
precision, including deep tails (`erfcinv(1e-100)`).

## Incomplete gamma and beta functions

| Function | Definition and domain | Endpoints |
|---|---|---|
| `gammainc(a, x)` | Regularized lower `P(a, x)`, `a > 0`, `x >= 0` (allows `x = inf`) | `P(a, 0) = 0`, `P(a, inf) = 1` |
| `gammaincc(a, x)` | Regularized upper `Q(a, x) = 1 - P(a, x)`, `a > 0`, `x >= 0` | `Q(a, 0) = 1`, `Q(a, inf) = 0` |
| `gammaincinv(a, p)` | `x` such that `P(a, x) = p`, `a > 0`, `0 <= p <= 1` | `p = 0 -> 0`, `p = 1 -> inf` |
| `gammainccinv(a, q)` | `x` such that `Q(a, x) = q`, `a > 0`, `0 <= q <= 1` | `q = 1 -> 0`, `q = 0 -> inf` |
| `betainc(a, b, x)` | Regularized incomplete beta `I_x(a, b)`, `a > 0`, `b > 0`, `0 <= x <= 1` | `x = 0 -> 0`, `x = 1 -> 1` |
| `betaincinv(a, b, p)` | `x` such that `I_x(a, b) = p`, `a > 0`, `b > 0`, `0 <= p <= 1` | `p = 0 -> 0`, `p = 1 -> 1` |

`gammainc` and `gammaincc` combine a power series (`x < a + 1`) with Lentz's
modified continued fraction (`x >= a + 1`) and a cancellation-free Stirling
log-prefactor for large `a`. `betainc` uses the symmetry relation
`I_x(a, b) = 1 - I_{1-x}(b, a)` when `x > (a + 1) / (a + b + 2)`, Lentz's
continued fraction, and a mean-shifted Stirling log-prefactor for large `a, b`.
Both inverses use safeguarded Halley/bisection refinement and invert the smaller
tail directly to retain accuracy near 0 and 1.

## Accuracy and allocation

None of these functions allocates heap storage. Regression tests check `gamma`,
`lgamma`, `digamma`, `beta`, `lbeta`, `erf`, `erfc`, `gammainc`, `gammaincc`,
`betainc` and all inverse round-trips against 50-digit reference values to
within `1e-13` relative error (`~2e-15` for `erf`/`erfc`/`lgamma` over standard
ranges).

## Acknowledgements

- `erf` and `erfc` use Cody's rational Chebyshev coefficients ([ACM TOMS Algorithm 715](https://doi.org/10.1145/169702.169698), public domain).
- `gamma` uses Paul Godfrey's `g=7` Lanczos approximation and Stirling Bernoulli expansions.
- `lbeta` and the large-parameter incomplete gamma/beta prefactors follow [DiDonato and Morris (1986, 1992)](https://doi.org/10.1145/22721.23109).
- Continued fraction evaluation uses Lentz's modified algorithm; function names follow [SciPy `scipy.special`](https://docs.scipy.org/doc/scipy/reference/special.html).
