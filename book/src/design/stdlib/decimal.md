# `std.decimal`

`Decimal` holds a signed coefficient of up to 38 decimal digits and a scale
from 0 to 38. The value is the coefficient divided by ten to the power of the
scale. The scale survives arithmetic and formatting. For example, parsing
`"1.50"` preserves two fractional places. Zero has a nonnegative sign at
every scale.

The [decimal quick start](decimal-quick-start.md) walks through reading a
measurement, rounding a charge and dividing a bill.

## Construction and comparison

Write a known value as a [decimal literal](../language/03-types/numbers.md),
such as `19.990d`. Its stored scale is three. Use `parse` for text received
at runtime and `of` for amounts supplied as integer units.

| Call | Contract |
| --- | --- |
| `decimal.of(units, scale)` | Construct from signed `i64` units. `of(1999, 2)` gives `19.99`. An invalid scale traps. |
| `decimal.from_int(value)` | Construct from any `i64` at scale zero. |
| `decimal.parse(text: &strview)` | Trim Unicode whitespace, then accept an ASCII sign, digits, a decimal point and an optional signed exponent. The exponent adjusts the scale, with a minimum of zero. Invalid syntax returns `ParseError.Invalid`. Values outside the representation return `ParseError.OutOfRange`. |
| `decimal.from_parts(high, low, scale, negative=False)` | Construct from two `u64` coefficient words, each below 10<sup>19</sup>. Invalid words or scale return `RangeError.OutOfRange`. |
| `a.compare(&b)` | Compare numeric values across scales. `1.0` and `1.00` both compare as `Order.Equal`. The other outcomes are `Order.Less` and `Order.Greater`. |
| `a.normalize()` | Remove trailing fractional zeros exactly. Zero normalizes to scale zero. |
| `a.parts()` | Return `(high: u64, low: u64, scale: i64, negative: bool)` with the stored scale. |

`a.scale()` gives the stored scale. `a.sign()` gives `-1`, `0`, or `1`.
`a.is_zero()` and `a.is_integer()` test the numeric value. The compiler
rejects `==` and `!=` on decimals. Use `compare` for explicit value comparisons.

Dictionaries and sets use numeric identity for decimal keys and members.
For example, a lookup for `1.00` finds an entry stored under `1.0`.
This applies to decimal fields within tuple, class, and enum keys as well.
The first key's scale is kept on replacement or duplicate insertion.
Projecting a key for hashing and lookup uses no allocation. The restriction
on `==` and `!=` also applies to dictionaries, sets, and key views with Decimal
keys. Named set relations such as `issubset` use numeric key identity.

## Arithmetic and rounding

| Call | Result |
| --- | --- |
| `a + b`, `a - b` | Exact result at the larger input scale. |
| `a * b` | Exact product at the sum of the input scales. |
| `-a`, `a.abs()` | Exact result at the original scale. |
| `a.quantize(places, mode)` | Round to the requested number of fractional places. |
| `a.mul_quantize(&b, places, mode)` | Round the full exact product once. The intermediate product may exceed 38 digits. |
| `a.fma(&multiplier, &addend, places, mode)` | Compute the exact product plus the addend, then round once. Only the rounded sum must fit. |
| `a.div(&divisor, places, mode)` | Round the quotient to the requested number of fractional places. |
| `a.div_rem(&divisor, mode)` | Return the rounded integer quotient and the exact remainder `a - quotient * divisor`, at the larger input scale. |

For example, multiplying 1.25 by 1.02 gives 1.275. Adding 0.006 gives
1.281, so `fma` returns 1.28 at scale two with half-even rounding. Rounding
the product to 1.28 first would give 1.286 after addition, or 1.29 at scale two.

Both division methods borrow a `NonZero[Decimal]`. Construct one with
`decimal.nonzero(units: NonZero[i64], scale)` or
`decimal.nonzero_int(value: NonZero[i64])`. For an existing decimal,
`NonZero.try_from(value)` returns `RangeError.OutOfRange` for zero at any scale.
The rounding methods that accept `places` trap for places outside 0–38.

Exact operations preserve the stated result scale even when trailing zeros
push the coefficient over 38 digits. A result outside the representation
traps at the call site. Within a
[`checked:` block](../language/03-types/numbers.md#checked-blocks), it returns
`OverflowError[Decimal]`. The [signature index](signatures.md#stddecimal)
lists the value yielded by direct calls and marks operations that can overflow.

The error's `wrapped` value truncates excess fractional places toward zero
to scale 38, then reduces the coefficient magnitude modulo 10<sup>38</sup>.
It keeps the sign for a nonzero result. For rounded operations, the overflow
payload comes from the result after the requested rounding. If both
components of `div_rem` overflow, the payload is for the quotient.

| `Rounding` | Direction | `2.5` at scale zero | `-2.5` at scale zero |
| --- | --- | --- | --- |
| `HalfEven` | Nearest, ties to the even digit | 2 | −2 |
| `HalfAwayFromZero` | Nearest, ties away from zero | 3 | −3 |
| `HalfTowardZero` | Nearest, ties toward zero | 2 | −2 |
| `TowardZero` | Toward zero | 2 | −2 |
| `AwayFromZero` | Away from zero | 3 | −3 |
| `Floor` | Toward negative infinity | 2 | −3 |
| `Ceiling` | Toward positive infinity | 3 | −2 |

### Detecting inexact arithmetic

Use `quantize_with_status`, `mul_quantize_with_status`, `fma_with_status`, or
`div_with_status` with the same arguments as the corresponding rounding method.
Each returns a `RoundedDecimal` with two public fields. Its `value` is the
usual result at the requested scale. Its `inexact` field is true exactly when
that value differs numerically from the exact mathematical result of this call.

At two places with half-even rounding, both `3.210d` and `3.214d` give
`3.21d`. Only the second reports `inexact`. FMA tests the final sum, so
cancellation can make it exact even when rounding the product alone would lose
digits. Each call computes its own flag using fixed storage. Overflow follows
the same caller-site trap or `checked:` error contract as the value-only call.

## Amount splitting

`a.allocate(parts: Positive[i64]) -> Result[list[Decimal], AllocError]` allocates
exactly `parts` shares with the original scale. They sum exactly to `a` and
their magnitudes differ by at most one unit at that scale. Any extra units go
to the earliest shares. For example, `decimal.of(-1000, 2).allocate(3)` gives
`-3.34`, `-3.33`, and `-3.33`. The caller selects the output size through
`parts`. Capacity and allocator failures return `AllocError`.

## Conversion and display

- `decimal.from_f64(value, places, mode)` rounds the exact binary value to
  the requested places. Nonfinite inputs, invalid places, and unrepresentable
  results return `RangeError.OutOfRange`. Use `parse` when the input is
  decimal text.
- `a.to_f64()` rounds to nearest binary64, with ties to even.
- `a.to_i64(mode)` rounds to an integer and returns `RangeError.OutOfRange`
  if the rounded value cannot fit in `i64`.
- `a.to_units(scale)` returns the exact `(high, low, negative)` coefficient
  at the requested scale, or `RangeError.OutOfRange` if it cannot be
  expressed exactly in 38 digits at that scale.

Construction, comparison, arithmetic and conversions use fixed stack storage
and borrow text and operands where indicated. Display writes plain decimal
text at the stored scale through a caller-supplied formatter, whose output
and allocation rules still apply.

Use `f"{total:.2f}"` to render two fractional places. Numeric Decimal fields
use `f`, `F`, or no format type. A precision rounds with `HalfEven` when
reducing the scale and appends zeroes when extending it. Without precision the field
uses the stored scale. Precision ranges from 0 to 4096 and changes only the
text. Sign, width, alignment, zero padding and `,` or `_` grouping work
as for other numeric fields. `#` keeps a decimal point with zero fractional
places. A negative value rounded to zero retains its sign unless the spec
includes `z`. Use the `s` type or the `!s` conversion to apply a text spec to
the plain display form.

`value.to_string() -> Result[str, AllocError]` returns an owned string with
the same plain spelling as display, at most 41 ASCII bytes. It preserves
the stored scale and allocates the resulting text.

Use `quantize` when the rounded amount will be stored or used in arithmetic.

See [Calculate exact decimal amounts](../../tutorial/07-modules/decimal-amounts.md)
for a worked example.

[Dataframe decimal columns](dataframe-types.md#fixed-point-decimal-columns)
provide fixed-precision storage and Parquet interchange.
[JSON](json.md#exact-decimal-numbers) reads and writes exact number tokens.
[CSV records](csv.md#records) and [writers](csv.md#writing) convert decimal
fields through text.

## Acknowledgements

- CPython's decimal module informed the API and serves as the differential oracle. [Python decimal](https://docs.python.org/3/library/decimal.html)
- Mike Cowlishaw's specification defines the finite scale and rounding rules and supplies conformance vectors. [General Decimal Arithmetic](https://speleotrove.com/decimal/)
- libmpdec informed the coefficient representation and exact-remainder rounding. Its source distribution supplies additional test vectors. [libmpdec](https://www.bytereef.org/mpdecimal/doc/libmpdec/index.html)
