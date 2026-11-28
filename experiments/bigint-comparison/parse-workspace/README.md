# Parser workspace and paired schoolbook multiplication

The baseline is `2d673d5c5`, which includes shared scratch within one
Karatsuba or Toom-3 product. In a profile of million-bit decimal parsing,
248 of 1,427 samples inside the recursive parser included construction of
multiplication scratch for a combine, 165 included zeroing its product
destination outside the multiplier, and 424 landed in schoolbook
multiplication. These identified two changes to test independently.

## Algorithms

Malachite's divide-and-conquer digit converter writes into caller-provided
output and scratch. It scales the high part into the destination and then
parses the low part into scratch. Plenty follows this order and also shares
its multiplication scratch across sibling combines. [Malachite 0.14.0 digit
converter](https://docs.rs/crate/malachite-nz/0.14.0/source/src/natural/conversion/digits/general_digits.rs)

A group of `w` digits fits in one limb. A child with `d` digits needs at
most `ceil(d/w)` significant limbs. During multiplication the independently
rounded high part and radix power can require one extra output limb.
Summing these capacities along the widest child path gives the size of
the parse workspace. Each child returns its significant length, so old
words above that length can be ignored. The product destination is cleared
before accumulating into it. A grouped leaf writes only its live prefix.

Schoolbook multiplication stores the first row directly. Each paired pass
loads the longer operand once and computes contributions from two adjacent
limbs of the shorter operand. Two carries move to the next column. Each
widened sum fits within 128 bits because its maximum is
`(2⁶⁴ − 1)² + 2(2⁶⁴ − 1) = 2¹²⁸ − 1`. An even number of limbs in the shorter
operand leaves one final single row. [Malachite 0.14.0 base case](https://docs.rs/crate/malachite-nz/0.14.0/source/src/natural/arithmetic/mul/mod.rs)

## Isolated changes

The table gives median milliseconds per public operation from seven
interleaved batches on logical CPU 14 of a Ryzen 7 7840HS. These variants
compiled the same benchmark against private copies of the module to isolate
each algorithm. All engines received identical operands.

| Operation | Prior | Paired rows only | Workspace only | Both |
| --- | ---: | ---: | ---: | ---: |
| 32,768-bit dense multiply | 0.225 | 0.188 | 0.219 | 0.188 |
| 65,536-bit decimal parse | 0.880 | 0.779 | 0.622 | 0.530 |
| 1,048,576-bit decimal parse | 25.78 | 23.83 | 18.72 | 16.51 |
| 1,048,576-bit base-36 parse | 24.99 | 22.80 | 17.65 | 15.87 |

Pairing the rows with the original bitwise carry computation produced
little speedup. Computing the carry with conditional integer literals
produced data-dependent branches. The selected version feeds each carry
flag into a high-word `carrying_add`. The generated paired loop still uses
separate low and high multiply instructions and materializes carry flags.
GCC's corresponding C loop using unsigned 128-bit temporaries uses widening
multiply and add-with-carry instructions. Keeping the two multiply-adds in
a separate Plenty helper increased 32,768-bit multiplication from 0.186 to
0.299 ms in a CPU 12 repeat, so the inner loop spells them out.

## Production measurements

The production comparison used eleven measured batches per case after the
test suite finished, on logical CPUs 12 and 14 in turn. The table gives
median milliseconds per operation on CPU 12.

| Operand bits | Operation | Prior Plenty | Both changes | Malachite 0.14.0 |
| ---: | --- | ---: | ---: | ---: |
| 1,984 | Dense multiply | 0.0032 | 0.0028 | 0.0006 |
| 8,192 | Dense multiply | 0.0348 | 0.0323 | 0.0058 |
| 32,768 | Dense multiply | 0.239 | 0.200 | 0.047 |
| 65,536 | Decimal parse | 0.897 | 0.540 | 0.130 |
| 1,048,576 | Decimal parse | 26.25 | 17.07 | 4.51 |
| 1,048,576 | Base-36 parse | 24.37 | 15.64 | 5.99 |
| 1,048,576 | Dense multiply | 3.785 | 3.771 | 1.984 |

On CPU 14, million-bit decimal parsing fell from 25.59 to 16.48 ms and
base-36 parsing from 24.56 to 15.64 ms. The 32,768-bit dense product fell
from 0.218 to 0.189 ms. Million-bit ternary parsing also improved on both
cores, from about 25 ms to 17 ms. Million-bit dense multiplication,
hexadecimal parsing and decimal rendering stayed within 2% of their prior
medians on both cores.

Both release compilers built the same public benchmark with caching disabled.
The harness pins one process at a time, shuffles engines within each batch,
discards the warmup, checks every checksum, and records elapsed nanoseconds.
The timed parse excludes input generation and rendering. To repeat the main
comparison, pass the two compiled benchmarks and the pinned Malachite
benchmark as follows, then repeat with CPU 14.

```sh
python3 experiments/bigint-comparison/block-division/measure.py timings.csv \
  base="$BASE_BENCH" candidate="$CANDIDATE_BENCH" malachite="$MALACHITE_BENCH" \
  --cpu 12 --batches 11 --bits 256 1024 1984 8192 32768 65536 1048576 \
  --cases mul/dense parse/decimal parse/base36
```

## Exact results and memory

The production builds matched all 16,378 Malachite differential output lines
in optimized and fast-compile modes. A separate Python oracle matched 493
results in each mode, including signed, sparse, all-one and alternating-limb
operands, odd and even schoolbook row counts, non-power-of-two parses on both
sides of the grouped leaf cutoff, and inputs through 1,048,576 bits. Seven
additional products matched under QEMU's Nehalem CPU model. Omitting the
product destination clear in a local mutation made four of nine sparse
regression cases fail.

For a process that renders and parses the million-bit decimal input, median
peak RSS across five runs rose from 5,716 to 5,896 KiB. In a separate 500 Hz
CPU profile of 96 such parses, 1,059 of 2,422 baseline samples with the public
parser on the stack included `zeros`, compared with 222 of 1,385 candidate
samples. Raw batches, profiles, and rejected prototypes are in
`target/issue-987-parse-rows/` of the primary checkout.
