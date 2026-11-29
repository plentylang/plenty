# General Decimal Arithmetic operation map

This map compares version 1.70 of General Decimal Arithmetic (GDA) with
[Plenty’s Decimal](../../design/stdlib/decimal.md). A Plenty value has a
38-digit coefficient, a stored scale of 0–38, and one sign for zero.
Exact arithmetic can overflow. Rounded arithmetic takes fractional places
and a rounding mode explicitly. GDA generally rounds to a context’s number
of **significant digits** and can report signals such as Inexact and Rounded.

## Arithmetic

| GDA operations | Plenty expression or gap |
| --- | --- |
| add, subtract, multiply | `+`, `-`, `*` preserve the preferred scale if the exact result fits. |
| abs, minus, plus | `abs()`, unary `-`, and the value itself give the exact finite results. GDA can round each under a context. |
| compare, compare-signal | `compare` returns an `Order`. The signalling distinction requires NaNs. |
| divide, quantize | `div` and `quantize` take an explicit result scale and mode. Division requires a nonzero divisor. GDA quantize takes its exponent from a second decimal and can round to tens or hundreds. |
| fused-multiply-add | `fma` computes the exact product and sum, then rounds to the requested scale. |
| divide-integer, remainder, remainder-near | `div_rem` with `TowardZero` yields the truncated quotient and remainder. With `HalfEven` it yields the nearest-even quotient and remainder. Both outputs must fit. |
| reduce | `normalize()` strips fractional trailing zeros. A positive exponent such as the reduced exponent of 100 is outside Plenty’s representation. |
| round-to-integral-value, round-to-integral-exact | `quantize(0, mode)` returns the rounded decimal. `quantize_with_status` also reports Inexact. GDA additionally distinguishes Rounded when only zero digits were discarded. |
| min, max, min-magnitude, max-magnitude | Numeric comparison and `abs()` supply the primary ordering. A dedicated operation would also need GDA’s tie rules for numerically equal representations. |
| next-minus, next-plus, next-toward | No API. A neighbor depends on the precision and exponent limits of the result format. |
| square-root, power, exp, ln, log10 | No API. Correct rounding requires a bound on the error of the approximation or an exact decision at a rounding boundary. |

[Arithmetic definitions](https://speleotrove.com/decimal/daops.html)

## Miscellaneous operations

| GDA operations | Plenty expression or gap |
| --- | --- |
| canonical, is-canonical, copy | Decimal is a copy type with one encoding per stored sign, coefficient and scale. Copying preserves the scale, including for zero. |
| copy-abs, copy-negate, copy-sign | `abs()` and unary `-` copy the magnitude and preserve scale. Zero always has positive sign. Copy-sign is expressible using `sign()`, `abs()` and negation. |
| is-zero, is-signed | `is_zero()` and `sign() < 0`. |
| same-quantum | Compare the two `scale()` results for equality. |
| compare-total, compare-total-magnitude | No API. After numerical comparison, break equal-value ties by exponent, reversing the ordering for negative numbers. The magnitude variant ignores the signs. Dictionary keys deliberately use numeric identity across scales. |
| radix, is-finite, is-infinite, is-NaN, is-qNaN, is-sNaN | The radix is always ten and all values are finite. The answers to the infinity and NaN predicates are always false. |
| class, is-normal, is-subnormal | Sign and zero are observable. A GDA normal/subnormal classification needs a minimum normal exponent. |
| logb, scaleb | No API. Logb uses the adjusted exponent, which for nonzero values is coefficient digit count minus one minus scale. Scaleb adjusts the stored exponent, subject to rounding and range. |
| and, or, xor, invert | No API. These need validation of unsigned, scale-zero operands containing only decimal digits 0 and 1, and an explicit digit width. |
| rotate, shift | No API. Both operate on coefficient digits in a precision-sized field while retaining the exponent. |

[Miscellaneous definitions](https://speleotrove.com/decimal/damisc.html)

## Conversions

| GDA operation | Plenty expression or gap |
| --- | --- |
| to-number | `parse` accepts finite decimal text with an optional exponent and checks the coefficient and scale. A positive exponent is absorbed into the coefficient. |
| to-scientific-string, to-engineering-string | Display emits plain decimal text. GDA defines when to emit an exponent and how to choose it for engineering notation. Neither conversion has a dedicated API. |

[Conversion definitions](https://speleotrove.com/decimal/daconvs.html)

## Components and verification

- **Wide exact intermediates.** Addition and FMA can share signed magnitude addition.
  Multiplication, FMA and quantization can share the same final scale rounding and
  overflow packing. Packing a product before adding would lose cancellation.
- **Scale and representation ordering.** A finite total comparator could supply
  the tie-break for extrema. Same-quantum only needs the stored scale. Neither
  operation needs a precision context.
- **Precision and exponent rules.** Neighbor operations need a chosen result
  format; significant-digit rounding also needs carry handling when rounding
  changes the adjusted exponent. These contracts must be explicit before
  claiming GDA behavior for context-sensitive arithmetic.
- **Test boundaries.** The differential verifier runs finite, representable
  cases from external `.decTest` files. For FMA it takes the expected result’s
  exponent as the requested scale and checks the returned digits and scale.
  This verifies single rounding and Inexact at a known scale. Precision selection, other flags,
  signed zero and special values require separate conformance tests if adopted.
