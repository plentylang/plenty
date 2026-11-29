# Qualifying `std.decimal`

This package exercises the embedded [decimal module](../../../book/src/design/stdlib/decimal.md).
Use a Plenty compiler built from the revision under test.

From this directory, run `plenty test --locked --offline` and
`plenty test --locked --offline --fast-compile`. The integration suite runs
these tests too. They refuse allocations while exercising the fixed-storage
core and verify that amount splitting propagates allocation failure.

```sh
python3 -B tools/verify.py --compiler plenty \
  --dectest /path/to/cpython/Lib/test/decimaltestdata \
  --dectest /path/to/mpdecimal-4.0.1/tests/testdata_dist
```

The Python driver builds a temporary consumer in both native compiler
profiles. Generated cases compare arithmetic, rounding, wrapping, conversions
and amount splitting against CPython's `decimal` and exact integer splitting.
For the four rounding methods, each case checks the ordinary return value and
the status variant, including its wrapped value on overflow. Generated cases
use CPython’s Inexact flag; compatible corpus cases use the upstream flags.
The seed is configurable via `--seed`. The driver also checks that decimal
equality operators are rejected with a hint to use `compare()`.

Each optional `--dectest` directory contributes vectors whose operands,
results, flags and rounding rules fit the bounded contract. The harness skips
special values, context-rounded exact operations, positive output exponents
for quantize, divide and fused multiply-add, and deliberate upstream test-runner failures. The
source corpora stay in their respective checkouts. For fused multiply-add the
upstream result exponent supplies the output scale. Generated triples also
test all seven rounding modes against CPython’s high-precision `Decimal.fma`,
including cancellation after a product that exceeds 38 digits.
