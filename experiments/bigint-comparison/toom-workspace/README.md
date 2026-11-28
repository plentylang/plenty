# Reusing workspace in recursive multiplication

The million-bit decimal parser combines adjacent digit groups by multiplying
by a radix power. Many intermediate products are small enough to use Toom-3
or Karatsuba. Malachite's Toom-3 multiplier sizes its scratch from the input
widths and lends the same tail to successive recursive evaluations. Plenty
now does the same with its existing split rules and evaluation points.
[Malachite 0.14.0 Toom source](https://docs.rs/crate/malachite-nz/0.14.0/source/src/natural/arithmetic/mul/toom.rs)

A Toom-3 node of width `n` (the longer input in limbs) uses two evaluation
rows of width `w = ceil(n/3) + 1` and three product rows of width `2w`.
The product at −1 can be overwritten by the product at 2 once interpolation
has formed the odd part. Karatsuba uses two evaluation rows of width
`w = ceil(n/2) + 1` and one product row of width `2w`. Both write the low
and high products directly to the destination. Reused product rows are
cleared before multiplication, including when an evaluation is exactly zero.

Only one child is live at a time. Each child has width at most `w`. At the
existing cutoffs of 128 limbs for Toom-3 and 32 for Karatsuba, the local rows
plus `5w` for descendants fit within `5n` limbs. The root allocates its
local rows and includes the tail only if a child could recurse. Always
allocating `5n` made a 32-limb product slower in the prototype. Raising the
Karatsuba cutoff to 48 or 64 helped some small products but increased latency
at other measured widths, including 250 limbs.

## Elapsed time

Median milliseconds per public operation on CPU 12 of an AMD Ryzen 7 7840HS,
with a release compiler at `276e6faa1`, its workspace variant, and the pinned
Malachite executable. The harness shuffled engine order, discarded one
warmup batch and kept seven batches. Other jobs shared the machine. Operand
generation and conversion to the input radix happen outside the timed loop.

| Operand bits | Operation | Prior Plenty | Shared workspace | Malachite 0.14.0 |
| ---: | --- | ---: | ---: | ---: |
| 2,048 | Dense multiplication | 0.0052 | 0.0050 | 0.0007 |
| 16,384 | Dense multiplication | 0.1559 | 0.0885 | 0.0185 |
| 32,768 | Dense multiplication | 0.4325 | 0.2252 | 0.0473 |
| 65,536 | Dense multiplication | 0.2065 | 0.2059 | 0.0576 |
| 65,536 | Decimal parse | 1.217 | 0.899 | 0.133 |
| 1,048,576 | Dense multiplication | 4.115 | 4.078 | 2.142 |
| 1,048,576 | Decimal parse | 35.593 | 26.187 | 4.823 |
| 1,048,576 | Base-36 parse | 34.098 | 24.916 | 6.145 |

On CPU 14 the 32,768-bit product fell from 0.456 to 0.229 ms. Million-bit
decimal parsing fell from 36.883 to 27.074 ms and base 36 from 35.123 to
25.707 ms. The dense products at 65,536 and 1,048,576 bits qualify for a
direct vector transform. Million-bit decimal rendering varied across the
two runs, from 65.09 to 69.13 ms on CPU 12 and 68.41 to 67.67 ms on CPU 14.
A 15-batch CPU 12 repeat under higher load measured 87.97 and 87.40 ms.

The first 8,192-bit multiplication run on CPU 12 rose from 0.058 to
0.064 ms. A 15-batch repeat measured 0.093 to 0.063 ms there and 0.055
to 0.037 ms on CPU 14. The repeat used the same operand seed for each engine.

On a separate run of 96 million-bit decimal parses, a 500 Hz CPU profile
found `zeros` in 1,138 of 2,101 baseline parser samples (54%) and 502 of
1,427 candidate samples (35%). Of the baseline samples, 615 included both
`zeros` and `multiply_toom3_into`. The candidate had none with both.

Compile `experiments/bigint-comparison/bench.plenty` with each optimized
compiler. From the repository root, pass their output paths and the release
Malachite benchmark to the existing harness. Repeat with CPU 14.

```sh
python3 experiments/bigint-comparison/block-division/measure.py timings.csv \
  main="$BASELINE_BENCH" scratch="$CANDIDATE_BENCH" malachite="$MALACHITE_BENCH" \
  --cpu 12 --bits 2048 8192 16384 32768 65536 1048576 \
  --cases mul/dense parse/decimal parse/base36
```

## Correctness

The existing Malachite oracle matched all 16,378 output lines in both
optimized and fast-compile modes. A separate seeded Python comparison
matched all 265 results per mode, including signed, sparse and all-one
operands around the algorithm cutoffs and parses in bases 3, 10 and 36
through 1,048,576 bits. Seven additional products matched under QEMU's
Nehalem CPU model. The integration regression uses an independent shift/add
identity for a product whose evaluation at −1 is zero. Removing the scratch
row clear in a local mutation made both regression inputs fail.

Raw batches, profiles and the supplementary Python oracle are retained in
`target/issue-987-toom-workspace/` of the primary checkout.
