# std.stat

`import std.stat` supplies descriptive statistics over `&[f64]` and
continuous and discrete probability distributions, with no global random state.

```plenty
import std.random
import std.stat
from std.stat import StatError

def main() -> Result[(), AllocError | IoError | StatError]:
    values = [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]?
    print(std.stat.mean(&values)?, std.stat.median(&values)?, std.stat.pstdev(&values)?)?
    print(std.stat.quantiles(&values)?)?
    scores = std.stat.normal(100.0, 15.0)?
    print(scores.cdf(100.0)?, scores.inverse_cdf(0.5)?)?
    mut rng = std.random.seeded(42u64)
    draw = scores.sample(&mut rng)?
    print(draw > 0.0 and draw < 200.0)?
    Ok(())
```
```output
5.0 4.5 2.0
[4.0, 4.5, 5.5]
0.5 100.0
True
```

## Observations

All observations must be finite. Empty data returns `StatError.Empty`, and
NaN or infinity returns `NonFinite`. Convert integer observations explicitly
to `f64`; integers beyond 2^53 may lose precision during conversion.

| Function | Meaning | Allocation |
|---|---|---|
| `mean(values)` | Arithmetic mean | None |
| `pvariance(values)`, `pstdev(values)` | Population variance/deviation, denominator `n` | None |
| `variance(values)`, `stdev(values)` | Sample variance/deviation, denominator `n-1`; needs two observations | None |
| `median(values)` | Middle value, or midpoint of the middle pair | Copy and sort |
| `quantile(values, p)` | Inclusive linear interpolation, `0 <= p <= 1` | Copy and sort |
| `quantiles(values, n: Positive[i64] = 4)` | The `n-1` cuts at `i/n` | Copy/sort plus output list |

Quantiles use Hyndman–Fan type 7: interpolate at sorted index `p*(length-1)`.
This corresponds to Python's `statistics.quantiles(method="inclusive")`,
**not its default exclusive method**. A singleton yields its one value at
every probability. `n=1` produces an empty list after validating the data.
The input view is read-only. Sorting takes O(n log n) time and O(n)
additional space; the other functions take O(n) time and constant space.

Mean uses scaled, compensated summation. Deviation uses a corrected two-pass
calculation with scaled differences. These avoid many overflow/cancellation
problems of summing raw values or squares, but are still approximate f64
calculations, not exact arithmetic. Underflow may round to zero. An
unrepresentable result is `Overflow`; deviation can succeed when variance
overflows. A one-element sample returns `InsufficientData`.

## Distributions

Constructors validate parameters and return `Result[Distribution, StatError]`:

| Constructor | Parameters |
|---|---|
| `normal(mean=0.0, sigma=1.0)` | Finite mean and strictly positive finite standard deviation |
| `uniform(low=0.0, high=1.0)` | Finite ordered bounds; width and reciprocal width must be representable |
| `exponential(rate=1.0)` | Strictly positive finite rate |
| `student_t(df)` | Strictly positive finite degrees of freedom (`0.5 * df > 0.0`) |
| `chi_squared(df)` | Strictly positive finite degrees of freedom (`0.5 * df > 0.0`) |
| `fisher_f(d1, d2)` | Strictly positive finite numerator and denominator degrees of freedom (`0.5 * d1 > 0.0`, `0.5 * d2 > 0.0`) |
| `gamma(shape, rate=1.0)` | Strictly positive finite shape and rate (inverse scale) |
| `beta(alpha, beta)` | Strictly positive finite shape parameters |
| `binomial(n: NonNegative[i64], p)` | Non-negative trial count and finite probability `0 <= p <= 1` |
| `poisson(rate)` | Strictly positive finite mean rate |

All continuous distributions provide `pdf(x)`, `cdf(x)`, and `inverse_cdf(p)`,
returning `Result[f64, StatError]`. NaN observations are rejected; infinite
observations have their usual limiting densities and probabilities. Unbounded
boundary densities (such as `chi_squared(1.0).pdf(0.0)` or `beta(0.5, 0.5).pdf(0.0)`)
return `StatError.Overflow`. Probabilities must be finite and in `[0,1]`.
Normal and Student's t inverse endpoints are negative/positive infinity;
exponential, chi-squared, F and gamma upper endpoints are infinity. Uniform
and beta inverse endpoints are their finite bounds, and uniform's density
includes both bounds. Parameters are private and cannot be changed after
construction.

Discrete distributions (`Binomial`, `Poisson`) provide infallible `pmf(k: i64) -> f64`
and `cdf(k: i64) -> f64` (returning `0.0` for negative `k`, and for `Binomial`,
`pmf(k > n) = 0.0` and `cdf(k >= n) = 1.0`), plus
`inverse_cdf(q: f64) -> Result[i64, StatError]` returning the smallest
non-negative integer `k` with `cdf(k) >= q`. `Poisson.inverse_cdf` returns
`StatError.Overflow` at `q == 1.0`, for `rate > 4.5e15`, or when the quantile
exceeds `i64` range.

Student's t, F and beta CDFs and quantiles build on
[`std.numeric.special.betainc`](numeric-special.md) and `betaincinv` (with
Hill's Cornish–Fisher expansion for `StudentT.inverse_cdf` at `df >= 1e7`);
chi-squared and gamma build on `gammainc`, `gammaincc`, `gammaincinv` and
`gammainccinv`. `Binomial.cdf` uses `betainc` and `Binomial.inverse_cdf`
binary-searches `cdf`; `Poisson.cdf` uses `gammaincc` and `Poisson.inverse_cdf`
brackets and binary-searches `cdf` from a normal-quantile estimate (`erfcinv`).

Normal tails use a central power series and Laplace's continued fraction for
the Mills ratio; inversion bisects the smaller tail. Regression checks cover
central values, tails through probability 1e-100 and inverse round trips with
a 2e-13 relative tolerance. This is a tested tolerance, not a correctly-rounded
guarantee for every f64. Upper-tail CDFs eventually round to one; lower tails
underflow near 39 standard deviations. Inversion uses 64 iterations of the
bounded tail evaluation and is intended for ordinary statistical use, not
high-throughput vector analysis. Exponential uses `expm1`/`log1p` to retain
small-probability precision. Finite-result arithmetic overflow is reported.

## Sampling and reproducibility

Pass a mutable [`std.random.Rng`](random.md) to `sample`. `Uniform`, `Beta` and
`Binomial` return plain values (`f64` or `i64`); the remaining distributions
return `Result[T, StatError]` because transformed values can overflow. An error
leaves the generator unchanged. All constructors, queries and sampling
operations allocate nothing.

| Distribution | Draw policy |
|---|---|
| Uniform | One `next_f64()` draw `u`; interpolate between bounds |
| Exponential | One draw `u`; `-log1p(-u)/rate` |
| Normal | Two draws `u,v`; Box–Muller `mean + sigma*sqrt(-2*log1p(-u))*cos(tau*v)`; no cached partner |
| Gamma, ChiSquared | Marsaglia–Tsang (2000) rejection with Ahrens–Dieter boost for `shape < 1` |
| StudentT | Standard normal divided by `sqrt(ChiSquared(df) / df)` |
| FisherF | Ratio of independent normalized chi-squared draws `(U/d1) / (V/d2)` |
| Beta | Log-space sigmoid of independent unit-rate gamma draws (avoiding small-shape underflow and large-shape overflow) |
| Binomial | Inversion scan for `n * min(p, 1-p) < 10`, BTPE (Kachitvichyanukul–Schmeiser 1988) otherwise; for `n > 2^52`, `f64` precision quantizes draws |
| Poisson | Knuth product method for `rate < 30`, PTRD (Hörmann 1993) otherwise |

`Uniform`, `Exponential` and `Normal` have version-stable fixed draw counts
(1, 1, and 2 draws); the rejection samplers draw a data-dependent number of
variates, and adding distributions does not change any `std.random` sequence.
Transcendental functions follow the platform math implementation, so samples
are reproducible within the same math environment, not promised bit-identical
across platforms or libm updates. Rounding can put a uniform sample exactly at
the upper bound. No sampling function reads the clock, OS entropy, or a global
generator.

## Errors and scope

`StatError` has `Empty`, `InsufficientData`, `NonFinite`, `Domain`, `Overflow`
and `Allocation(AllocError)`. Invalid distribution parameters and probabilities
are `Domain`; failures to allocate sorted/output lists
retain the original allocation cause, including `CapacityOverflow` for an
unrepresentable quantile output allocation. Validated view lengths, positive
quantile counts and fixed iteration budgets bound internal integer arithmetic;
no primitive arithmetic errors are added to the public contracts. These
operations have no hidden retry.

This module does not provide hypothesis tests, regression, weighted statistics,
arbitrary precision or dataframe aggregation. Use
[`std.dataframe`](dataframe.md) for bulk analytical queries.

See the [statistics tutorial](../../tutorial/07-modules/22-statistics.md) and
[numerics tutorial](../../tutorial/07-modules/29-numerics.md) for examples.

## Acknowledgements

- API modelled on [Python's `statistics`](https://docs.python.org/3/library/statistics.html); distributions follow [statrs](https://docs.rs/statrs/) and [SciPy `scipy.stats`](https://docs.scipy.org/doc/scipy/reference/stats.html).
- Quantiles use type 7 of [Hyndman and Fan](https://doi.org/10.2307/2684934) (1996).
- Normal tails use Laplace's continued fraction, following [Lee's analysis](https://www.ism.ac.jp/editsec/aism/pdf/044_1_0107.pdf).
- Sampling algorithms follow [Marsaglia and Tsang (2000)](https://doi.org/10.1145/358407.358414) for gamma, [Kachitvichyanukul and Schmeiser (1988)](https://doi.org/10.1145/42372.42381) BTPE for binomial, and [Hörmann (1993)](https://doi.org/10.1016/0167-6687(93)90997-4) PTRD for Poisson; large-`df` Student's t quantiles follow [Hill (1970)](https://doi.org/10.1145/355598.355599) and large-`n` binomial densities follow [Loader (2000)](https://www.r-project.org/doc/reports/CLoader-dbinom-2002.pdf).
