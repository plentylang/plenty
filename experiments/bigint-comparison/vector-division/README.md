# Borrowed and prepared vector products in bigint division

Malachite 0.14.0's `limbs_div_mod_barrett_preinverted` multiplies the high
remainder limbs by a fixed reciprocal to estimate a quotient block. To
correct that block it needs the low divisor-width-plus-one limbs of the
product of the quotient and divisor. For sufficiently long quotient blocks,
`limbs_div_barrett_large_product` obtains the correction from a product
modulo a power of the limb base minus one. [Malachite 0.14.0 division source](https://docs.rs/crate/malachite-nz/0.14.0/source/src/natural/arithmetic/div_mod.rs)

Plenty keeps the quotient estimator and cyclic reconstruction described
in [reusable Barrett transforms](../barrett-plans/README.md). This
implementation adds two ways to use the existing exact AVX2/FMA backend.

- A full multiplication can lend operand slices and its destination to
  the existing truncated vector product. This covers the products in
  recursive division, Newton reciprocal construction, and radix parsing
  at eligible widths. A trusted `strided` C declaration passes each
  view's data, count, and scalar stride directly.
- A prepared Barrett product retains the fixed operand's forward transform
  with inverse normalization already applied. It keeps the transform roots
  and reuses inverse work rows across blocks. The reciprocal uses the
  packed linear transform, and the divisor uses a cyclic transform with
  one limb per coefficient. The correction's maximum supported width is
  262,144 limbs, so each raw coefficient is less than
  `2^18 * (2^64)^2`. The first three vector primes have a combined
  modulus greater than `2^149`, enough to recover each coefficient
  exactly. Carries from the top limbs wrap to the low end. The existing
  short low product recovers correction limbs beyond the cyclic width.

The Linux x86-64 dispatcher checks AVX2, FMA, rounding to nearest, and
masked floating-point exceptions. It restores MXCSR after each call.
Prepared data and work rows use fallible bulk byte allocation, with room
for the C adapter to align the double rows within the loan. Portable
transforms cover targets and shapes for which vector dispatch declines.

## Prototypes

The first pilot used the existing full vector product just for recursive
and other internal linear products. At 524,288 bits, short-quotient
division improved from 8.17 to 4.47 ms. Decimal rendering at 1,048,576
bits improved from 84.73 to 72.12 ms.

A full linear product followed by a subtraction of its low limbs gave
similar balanced-division timings to the prepared cyclic correction at
1,048,576 bits, at 33.98 and 33.94 ms. At 524,288 bits with a triple-width
quotient, the prepared cyclic product took 33.61 ms versus 35.58 ms for
repeated full corrections. In a subsequent pilot using that same
triple-width shape, preparing the vector reciprocal as well reduced the
median from 27.33 to 25.73 ms compared with the cyclic backend and
one-shot vector estimates. Pilot source and raw batches are retained in
`target/issue-987-vector-division/`.

Profiling the prepared-prototype division showed that constructing numeric
lists for the transform rows accounted for more than half of sampled
cycles. Moving to bulk initialization reduced the median at 524,288
bits from 17.70 to 11.82 ms for a balanced quotient and from 29.17 to
22.13 ms for a triple-width quotient in the same interleaved pilot.

## Reproduction

Build optimized versions of [the benchmark](../bench.plenty) with the
compiler on the baseline and on this branch. The measured baseline was
built from `daf86aa9`, which has the same compiler, bigint and benchmark
sources as the branch point `32f49713`.
The Rust comparison uses [the isolated Cargo workspace](../Cargo.toml),
Malachite 0.14.0, and `RUSTFLAGS="-C target-cpu=x86-64-v3"`.

```sh
taskset -c 4 python3 -B experiments/bigint-comparison/vector-division/measure.py \
  /path/to/baseline-bench /path/to/candidate-bench /path/to/plenty-bigint-comparison \
  --output /tmp/vector-division-cpu4.csv
```

The runner uses deterministic operands and interleaves the three optimized
executables after a warmup batch. The timer includes arithmetic setup,
allocation, transform preparation, and teardown. Input parsing and
output checksum printing are outside the timer. Exact output is checked
separately.

## Elapsed time

Median milliseconds per operation over seven interleaved batches on CPU 12
of an AMD Ryzen 7 7840HS. Division widths refer to the divisor. The short
quotient has about a quarter as many bits as the divisor, and the triple
quotient has three times as many.

| Bits | Operation | Baseline Plenty | This change | Malachite 0.14.0 |
| ---: | --- | ---: | ---: | ---: |
| 262,144 | Balanced division | 12.32 | 7.92 | 1.57 |
| 524,288 | Balanced division | 24.71 | 12.43 | 2.97 |
| 528,384 | Near-boundary triple-width division | 50.70 | 23.61 | 7.39 |
| 786,432 | Triple-width division | 78.65 | 24.37 | 13.15 |
| 1,048,576 | Balanced division | 50.24 | 23.56 | 8.22 |
| 1,048,576 | Short-quotient division | 22.35 | 10.67 | 3.03 |
| 1,048,576 | Near-balanced division | 49.23 | 23.17 | 7.67 |
| 1,048,576 | Decimal rendering | 95.42 | 72.10 | 14.93 |
| 1,048,576 | Decimal parsing | 53.11 | 39.10 | 5.37 |
| 1,048,576 | Balanced multiplication | 4.32 | 4.36 | 2.39 |

Across 48 workloads, division at 262,144 bits and above took 27–69%
less time. Repeating the sweep on CPU 14 gave 49.83 → 23.10 ms for
million-bit balanced division, 80.38 → 24.11 ms for triple-width division
at 786,432 bits, and 94.26 → 72.45 ms for million-bit decimal rendering.
The 8,192-bit balanced multiplication control was 6.2% slower on CPU 12
and 1.6% slower on CPU 14 in the sweep. In a focused repeat with 2,000
operations per batch and 13 measured batches, both medians were within 1%
of baseline on both cores, as was million-bit multiplication in the sweep.
Builds and tests ran concurrently on other cores. Raw interleaved batches
are retained as `bytes-cpu12.csv` and
`bytes-cpu14.csv` in `target/issue-987-vector-division/`.

Median peak process RSS for one 1,048,576-bit balanced division rose from
5,348 to 6,716 KiB across three runs per executable. For decimal rendering
at the same width, `divide_wide_digits` accounted for 66.6% of sampled user
cycles. The main remaining optimization target for rendering is its
normalized schoolbook division row.

## Exact results

The existing Malachite corpus compares 16,378 output lines per build mode.
An independent large-division probe constructs inputs as `q * d + r`
and checks all four sign combinations in both Plenty compile modes. Its
480 results cover balanced, short, and triple-width quotients, exact and
almost-full remainders, and widths around the cyclic correction boundary.
The native kernel probe checks 136 linear and cyclic products under
AddressSanitizer and UndefinedBehaviorSanitizer, through the largest cyclic
width. It deliberately offsets the buffers and exercises MXCSR restoration
and a declined call before checking the output. A large division also runs
under QEMU's Nehalem CPU model to exercise the portable path.

## Newton residuals and schoolbook division

Baseline `0fa208ac2` already reuses prepared vector products for Barrett
blocks. A Newton precision step has two different products. The first
multiplies a rounded divisor prefix by the previous reciprocal. Its residual
fits in `width + 1` limbs, so negating those low product limbs gives the exact
residual. The second product supplies the correction that lifts the reciprocal
to the new precision. Both products can use the same row, sized for the
largest precision step. Each recursive call finishes before its caller uses
the row. A linear AVX2/FMA product can write there directly. When vector
dispatch declines, the existing cyclic computation handles suitable shapes.

### Choosing the product and quotient algorithms

Five interleaved pilot batches on CPU 12 measured 20.41 ms per million-bit
balanced division. Reusing prefix and residual storage alone took 19.89 ms.
Adding a one-shot cyclic vector product took 15.45 ms. Using the existing
linear multiplier took 14.86 ms. The shipped version shares the product
destination across precisions and retains the portable cyclic path.
Malachite's Newton inversion also shares a scratch row and uses cyclic
products at suitable sizes. [Malachite 0.14.0 division source](https://docs.rs/crate/malachite-nz/0.14.0/source/src/natural/arithmetic/div_mod.rs)

The schoolbook prototype used a reciprocal of the leading two divisor limbs
to return one quotient digit and a two-limb partial remainder. Its usual
multiply-subtract row skipped those two limbs. Million-bit decimal rendering
went from 63.42 to 61.70 ms, ternary from 96.26 to 94.16 ms and base 36 from
59.61 to 57.16 ms. At 8,192 bits decimal went from 0.102 to 0.111 ms. A
repeat on CPU 6 put the decimal improvement at 2.2% for the largest input
and 2.6% for the smallest. Given the modest gains and mixed small-input
results, the extra estimator and its correction cases remain experimental.

Moving the incoming borrow into the low product before subtracting it
made million-bit decimal rendering slower, from 63.42 to 118.17 ms.
The extracted row's assembly branches on the first carry. Expressing
both carry adjustments with add-with-carry still took 79.54 ms against
63.67 ms on CPU 6. Lowering the recursive division cutoffs to 192, 384
or 512 limbs also increased million-bit decimal rendering time.

### Production measurements

Run the interleaved benchmark above with optimized compilers built from
the baseline and candidate, on one pinned core at a time. The table shows
median milliseconds per operation from seven measured batches after warmup
on CPU 12 of the Ryzen 7 7840HS. Division widths refer to the divisor.
Other jobs ran on the machine during the sweep.

| Bits | Operation | Baseline | Candidate | Malachite 0.14.0 |
| ---: | --- | ---: | ---: | ---: |
| 528,384 | Triple-width division | 20.09 | 15.77 | 6.40 |
| 786,432 | Balanced division | 19.23 | 14.74 | 4.78 |
| 1,048,576 | Balanced division | 20.36 | 14.89 | 6.68 |
| 1,048,576 | Near-balanced division | 20.30 | 14.76 | 6.79 |
| 1,048,576 | Short-quotient division | 9.54 | 9.55 | 2.47 |
| 1,048,576 | Decimal rendering | 64.62 | 64.81 | 13.19 |

The CPU 14 repeat measured 20.28 to 14.89 ms for million-bit balanced
division, with Malachite at 6.55 ms. CPU 12 initially measured 11.5% and
9.0% slowdowns for triple-width division at 393,216 bits and short division
at 524,288 bits. Repeating those cases on CPU 12 for 13 batches gave 11.99
to 11.44 ms and 4.38 to 4.37 ms respectively.

Peak process RSS for a million-bit balanced division had a median of 6,648
KiB on the baseline and 6,736 KiB on the candidate across five runs each.
The exact-output corpus matched Malachite on all 16,378 lines in each compile
mode. Constructed signed divisions matched Python on all 480 exact results.
Million-bit balanced division and a 524,352-bit boundary case also produced
the exact quotient and remainder under QEMU's Nehalem and Haswell-without-FMA
CPU models. Raw timing batches and the prototype sources are retained in
`target/issue-987-newton-workspace/` in the primary checkout.
