# Reusing vector transforms for skewed products

For a short operand of `w` limbs, Plenty splits a qualifying skewed
multiplication into blocks of `w` limbs. Each full block contributes twice
that many product limbs, accumulated at the block's starting offset.
The prior implementation already transformed the short operand only once.
This change uses the existing prepared linear AVX2/FMA product for those
blocks on eligible Linux x86-64 systems. The prepared data holds the
short operand's scaled evaluations and the transform roots. One set of
inverse rows and one product buffer serve all the full blocks. A partial
tail goes through the ordinary recursive multiplication dispatcher.
[Portable block algorithm](../truncated-transform/README.md) ·
[Prepared linear and cyclic vector products](../vector-division/README.md)

The one-shot vector kernel accepts width ratios through 4:1. An 8:1
product can therefore qualify as eight balanced vector products with one
preparation. The existing vector adapter checks CPU features, strides,
buffer shapes and MXCSR, and restores the caller's floating-point status.
When preparation declines, every full block shares one portable transform.
If a prepared vector call later declines, that block is recomputed in a
cleared temporary through ordinary balanced multiplication. Both paths
propagate allocation failures. With 8,193 by 1,024 limbs a Callgrind trace
of one public multiply reached vector preparation once and the prepared
product eight times, followed by a one-limb tail.

## Reproduction

Compile [the public benchmark](../bench.plenty) with optimized baseline
and candidate compilers. The baseline commit is `ca9e70dee`. Use the
[isolated Cargo workspace](../Cargo.toml) for Malachite 0.14.0 with
`RUSTFLAGS="-C target-cpu=x86-64-v3"`. The harness builds deterministic
inputs, pins one process at a time, shuffles the three executables in each
batch, and checks their bit-length checksums. Timing includes allocation,
transform preparation, arithmetic and cleanup. File input, hexadecimal
parsing and checksum printing are outside the timer. Run this on CPU 12
and repeat on CPU 14.

```sh
python3 -B experiments/bigint-comparison/block-division/measure.py cpu12.csv \
  base="$BASE_BENCH" vector="$CANDIDATE_BENCH" malachite="$MALACHITE_BENCH" \
  --cpu 12 --batches 9 --bits 262144 262145 524288 1048576 1048640 2097152 \
  --shape-sweep --cases mul/dense mul/ratio-4 mul/ratio-8 mul/ratio-16
```

## Elapsed time

The table gives median milliseconds per public multiplication in nine
interleaved measured batches on logical CPU 12 of a Ryzen 7 7840HS.
The 262,145-bit row has 4,097 by 1,024 limbs. Growing its long operand
by one bit crosses the one-shot ratio limit.

| Longer bits | Shorter bits | Baseline Plenty | Prepared blocks | Malachite 0.14.0 |
| ---: | ---: | ---: | ---: | ---: |
| 262,144 | 65,536 | 1.195 | 1.255 | 0.491 |
| 262,145 | 65,536 | 4.972 | 1.304 | 0.399 |
| 524,288 | 65,536 | 8.208 | 2.340 | 0.686 |
| 1,048,576 | 262,144 | 5.752 | 5.611 | 3.507 |
| 1,048,576 | 131,072 | 15.841 | 4.128 | 2.533 |
| 1,048,576 | 65,536 | 14.574 | 4.113 | 2.385 |
| 2,097,152 | 262,144 | 38.605 | 9.400 | 6.064 |
| 2,097,152 | 131,072 | 30.394 | 7.715 | 4.576 |

The eight workload shapes that reached prepared vector multiplication
took 69–76% less time on CPU 12 and 72–80% less on CPU 14, rounded to
whole percentages. All three engines ran under the same ambient load.
Several unchanged controls varied between sweeps. For example, the
4,097 by 512-limb schoolbook control took 31% longer on CPU 12 and 7%
less time on CPU 14. The 32,768 by 8,192-limb one-shot vector control
took 16% longer on CPU 12 and 9% less time on CPU 14.

A focused repeat used eleven batches of twelve operations each with new
dense operands. The 4,097 by 512-limb case took 4.70 ms before and
4.60 ms after on CPU 12, and 4.76 and 4.43 ms on CPU 14. At the one-shot
limit of 4,096 by 1,024 limbs, the two builds were within 1.1% on
both cores. Crossing to 4,097 by 1,024 limbs took 5.01 to 1.33 ms on
CPU 12 and 4.78 to 1.34 ms on CPU 14. At 1,048,576 bits and 8:1,
the repeat gave 16.94 to 4.08 ms on CPU 12 and 16.87 to 3.94 ms
on CPU 14. Malachite took 2.40 and 2.34 ms respectively.

Median process peak RSS for one 1,048,576-bit, 8:1 multiplication
measured 3,324 KiB before and 3,168 KiB after across seven interleaved
runs on CPU 12. Raw timings, the repeat driver, exact-result probes,
and the call trace are retained in `target/issue-987-skew-vector/` of
the primary checkout.

## Exact results

All 33 bigint integration tests passed with runtime allocation checks.
The regression uses all-one 1,025-limb operands and exercises five full
blocks, four blocks followed by a single limb, and four blocks followed
by 1,024 limbs. Expected products come from shifts and subtraction, and
both operand orders and signs run in both compiler modes.

Both modes matched all 16,378 Malachite comparison lines and 108 further
complete signed Python products apiece. A separate optimized cross-check
matched 294 products with dense, sparse and all-one blocks. Three products
matched Python on emulated Nehalem, and three matched with MXCSR set to
round downward on native x86-64. The latter process retained its rounding
mode on exit. Allocation budgets 0 through 10 each returned
`AllocError.OutOfMemory` for a product with a partial tail while preserving
both inputs. Budget 11 produced the complete expected value.

## Skewed products below the one-shot transform cutoff

Malachite dispatches on both operand lengths. Its unequal-length Toom
paths tile some long operands and share scratch across blocks. Plenty
uses square blocks the width of the shorter operand. The portable path
borrows one recursive Karatsuba/Toom workspace across full blocks and
the tail. Eligible Linux x86-64 machines reuse the packed linear AVX2/FMA
transform across full blocks. Its CRT bound and root selection already
cover these widths. [Malachite multiplication dispatcher](https://docs.rs/crate/malachite-nz/0.14.0/source/src/natural/arithmetic/mul/mod.rs)

The pilot sweep covered shorter operands from 16 to 1,024 limbs at ratios
just above 2, 4, 8 and 16. At 32 limbs, recursive tiling consistently cost
more than schoolbook. At 128 limbs a two-block product also took longer.
The selected range is 256–1,023 limbs with a ratio above 2. The lower
bound applies to both portable and vector tiles.

Median milliseconds per public multiplication on a Ryzen 7 7840HS,
relative to `a4828a38f`, in seven interleaved batches after one warmup.
Each longer operand here is eight full blocks plus one limb.

| Longer × shorter limbs | CPU | Prior Plenty | Tiled product | Malachite 0.14.0 |
| --- | ---: | ---: | ---: | ---: |
| 2,041 × 255 | 12 | 0.665 | 0.667 | 0.066 |
| 2,049 × 256 | 12 | 0.676 | 0.330 | 0.065 |
| 4,097 × 512 | 12 | 2.557 | 0.559 | 0.148 |
| 8,185 × 1,023 | 12 | 9.949 | 1.093 | 0.326 |
| 8,193 × 1,024 | 12 | 1.050 | 1.064 | 0.444 |
| 2,041 × 255 | 14 | 0.673 | 0.671 | 0.065 |
| 2,049 × 256 | 14 | 0.680 | 0.328 | 0.065 |
| 4,097 × 512 | 14 | 2.573 | 0.561 | 0.147 |
| 8,185 × 1,023 | 14 | 10.003 | 1.104 | 0.321 |
| 8,193 × 1,024 | 14 | 1.052 | 1.050 | 0.417 |

A separate CPU 12 comparison with round-down mode forcing the portable
path took 2.562 ms for the prior 4,097 × 512-limb product,
1.282 ms with shared recursive scratch and 0.561 ms
with the prepared vector transform. Native timings are for this host.
To repeat the 8:1 sweep, compile the public benchmark with each compiler
and use the pinned Rust comparator. The short operand has exactly the
requested limb count when the longer bit width is `64 * 8 * width + 1`.

```sh
python3 experiments/bigint-comparison/block-division/measure.py medium.csv \
  prior="$PRIOR" new="$CANDIDATE" malachite="$MALACHITE" --cpu 12 --batches 7 \
  --bits 65537 130561 131073 262145 523777 524289 --shape-sweep --cases mul/ratio-8
```

Both compiler modes matched 624 complete Python products with boundary
widths, dense words, zero blocks, both operand orders, opposite signs and
partial tails. The optimized executable also matched all cases with vector
preparation disabled by round-down mode. The allocation-failure and carry
regressions passed with both dispatch modes. Raw timings are in the primary
checkout under `target/issue-987-medium-assessment/medium-skew/`.
