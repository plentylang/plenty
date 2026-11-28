# Bounded decimal arithmetic prototype

Use this local package to exercise the numerical core for B86. A `Decimal`
holds up to 38 coefficient digits and 0–38 fractional places. Arithmetic and
conversions use fixed-size stack storage. The formatter displays the stored
scale in plain decimal notation. For example, parsing `1.50` preserves two
fractional places, and multiplying `1.5` by `2.00` produces `3.000`.

Add the package with a local path dependency.

```toml
[dependencies]
decimal = { path = "/path/to/plenty/experiments/packages/decimal" }
```

```plenty
import decimal
from std.fmt import FormatError

def main() -> Result[(), ParseError | RangeError | FormatError | IoError]:
    price = decimal.parse("12.345")?
    quantity = decimal.from_int(3)
    total = price.mul_quantize(&quantity, 2, decimal.Rounding.HalfEven)?
    print(total)?
    Ok(())
```

| Operation | Behavior |
| --- | --- |
| `decimal.parse(text)` | Trims Unicode whitespace. Accepts an ASCII sign, decimal digits, a point and an optional exponent. Preserves any fractional places implied by the spelling and reports malformed or out-of-range input as `ParseError`. |
| `decimal.of(units, scale)`, `from_int(value)`, `from_parts(high, low, scale, negative)` | Exact constructors. Use `of(1234, 2)` for `12.34`. Each word in `from_parts` is below `10^19`. `of` and `from_parts` return `RangeError.OutOfRange` for invalid parts. |
| `a + b`, `a - b`, `a * b` | Exact operations returning `Result[Decimal, RangeError]`. Addition and subtraction use the larger scale. Multiplication adds the scales. Unrepresentable results report `OutOfRange`. Unary `-a` and `abs()` are exact and infallible. |
| `compare(&other)`, `normalize()`, `parts()` | Use `compare` for numeric ordering or equality across scales. `normalize` strips exact fractional zeros. `parts` returns the two coefficient words, scale and sign bit. |
| `scale()`, `sign()`, `is_zero()`, `is_integer()` | Inspect the stored scale and the numeric sign, zero status or integrality without allocation. |
| `quantize(places, mode)`, `mul_quantize(&other, places, mode)` | Round once at the named decimal place. `mul_quantize` rounds the full exact product even when that intermediate exceeds 38 digits. |
| `div(&divisor, places, mode)`, `div_rem(&divisor, mode)` | Build a validated divisor with `decimal.nonzero(value)`, which returns `Nothing` on zero. `div` rounds at the requested place. `div_rem` rounds to an integer quotient and returns the exact remainder at the larger input scale. Both report out-of-range results. |
| `decimal.from_f64(value, places, mode)`, `to_f64()` | Round the exact finite binary64 value to the requested places, or convert a Decimal to nearest binary64 with ties to even. NaN, infinity and values outside the requested decimal representation report `OutOfRange` on input. |
| `to_i64(mode)`, `to_units(scale)` | `to_i64` rounds to an integer before checking range. `to_units` requires the value to be exactly representable at the requested scale and returns the two coefficient words and sign. |

The seven modes are `HalfEven`, `HalfAwayFromZero`, `HalfTowardZero`,
`TowardZero`, `AwayFromZero`, `Floor` and `Ceiling`. Decimal zero always
has a nonnegative sign. Decimal places outside 0–38 report `OutOfRange`.
Formatting into caller-selected storage follows the formatter's own output
and allocation rules.

Use `a.compare(&b) == decimal.Order.Equal` to test numeric equality across
scales, including for `1.0` and `1.00`. The compiler rejects `==` and `!=`
on `Decimal`. Run the prototype with a compiler built from this branch.

Compiler integration is tracked under B86. The validated `Divisor` carries the
nonzero invariant while `NonZero[Decimal]` is pending. Use plain formatting
or call `quantize` before formatting at a fixed scale. Class format
specifiers operate on the rendered text.

## Reproduce the checks

From this directory, run `plenty test --locked --offline` and
`plenty test --locked --offline --fast-compile`. These include a test that
refuses allocations while exercising the numerical core.

```sh
python3 -B tools/verify.py --compiler plenty \
  --dectest /path/to/cpython/Lib/test/decimaltestdata \
  --dectest /path/to/mpdecimal-4.0.1/tests/testdata_dist
```

The Python driver builds a temporary Plenty consumer in both profiles and
checks that both equality operators are rejected. Generated cases use CPython's `decimal` as an oracle and record the seed.
Each optional `--dectest` directory contributes vectors whose operands,
results, flags and rounding rules fit the bounded contract. The harness
filters out GDA-specific special values, context-rounded exact operations,
positive output exponents for quantize and divide, and deliberate upstream
test-runner failures. The source corpora stay in their respective checkouts.

## Acknowledgements

- [CPython's decimal module](https://docs.python.org/3/library/decimal.html) informed the API and provides the differential oracle.
- [General Decimal Arithmetic](https://speleotrove.com/decimal/) specifies the finite scale and rounding rules and supplies conformance vectors.
- [libmpdec](https://www.bytereef.org/mpdecimal/doc/libmpdec/index.html) served as a reference for coefficient representation and rounding decisions. Its source distribution supplies additional verification vectors.
