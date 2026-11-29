# Single-word floor division

The baseline is `ca9e70dee`. When the divisor magnitude fit one word and the
operands fell outside inline signed division, the baseline unpacked both
magnitudes into base-2³² digits, normalized them, ran Algorithm D, and packed
the quotient and remainder back into base-2⁶⁴ limbs.

Malachite 0.14.0's `limbs_div_limb_to_out_mod` normalizes a nonzero divisor,
computes its reciprocal once, then walks the dividend from its most
significant limb. Each step produces a quotient limb and a remainder for
the following step. [Malachite division source](https://docs.rs/crate/malachite-nz/0.14.0/source/src/natural/arithmetic/div_mod.rs)

Plenty uses the Möller–Granlund estimator already used by the radix renderer.
For multiword dividends it copies the magnitude once into the quotient and
overwrites those limbs, preserving both public operands. The partial
remainder stays normalized between steps. An inexact result with opposite
signs increments the quotient magnitude in place and replaces the unsigned
remainder `r` with `|d| - r`. Since an inexact division has `|d| >= 2`, the
incremented quotient fits the original dividend width. Division by one
needs only the copy. A one-limb numerator needs only native word division.

## Measurement

The benchmark times public `checked_divmod` with operand parsing outside the
timed loop. Baseline and candidate use optimized Plenty builds. The Rust
reference uses the pinned Malachite 0.14.0 benchmark. The driver shuffles
engine order in every batch, discards one warmup batch and checks the sum
of quotient bit lengths against Python. The input generator uses a fixed
seed. Pass the absolute paths of the three benchmark executables and repeat
on a second core.

```sh
python3 experiments/bigint-comparison/word-division/measure.py timings.csv \
  prior="$PRIOR" candidate="$CANDIDATE" malachite="$MALACHITE" --cpu 12
python3 experiments/bigint-comparison/block-division/measure.py render.csv \
  prior="$PRIOR" candidate="$CANDIDATE" malachite="$MALACHITE" \
  --cpu 12 --batches 9 --bits 8192 65536 1048576 --cases render/decimal
```

Median milliseconds per operation on a Ryzen 7 7840HS, with 11 measured
division batches per engine on each pinned logical CPU. These were separate
runs on a shared host. Compare engines within the same run.

| Dividend bits and divisor | CPU 12 prior | CPU 12 candidate | CPU 12 Malachite | CPU 14 prior | CPU 14 candidate | CPU 14 Malachite |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 256 / 10 | 0.004819 | 0.002656 | 0.000068 | 0.004994 | 0.002560 | 0.000070 |
| 65,536 / 10 | 0.3794 | 0.0122 | 0.0041 | 0.3424 | 0.0100 | 0.0041 |
| 1,048,576 / 10 | 5.307 | 0.159 | 0.085 | 5.513 | 0.175 | 0.089 |
| 1,048,576 / (2⁶⁴ − 59) | 5.444 | 0.140 | 0.080 | 6.774 | 0.152 | 0.082 |
| Negative 1,048,576 / 10, inexact | 5.473 | 0.138 | 0.084 | 7.724 | 0.163 | 0.093 |
| 1,048,576 / −(2⁶⁴ − 59), exact | 5.612 | 0.144 | 0.078 | 6.269 | 0.142 | 0.080 |

Million-bit positive division by 10 ran 32–33× faster than baseline.
Division by the near-full word ran 39–45× faster. The candidate took
1.7–2.0× Malachite's time on those two cases. Fixed public-call costs
remain prominent at 256 bits.

Two-word division by 2⁶⁴ + 1 took 2.52 vs 2.61 ms on CPU 12 and 2.42 vs
2.49 ms on CPU 14 at one million bits. At 256 bits that control was 9%
slower on CPU 12 and 3% faster on CPU 14. The nine-batch decimal rendering
control was 3.5% faster on CPU 12 and 2% slower on CPU 14 at one million
bits. The two controls show how modest changes varied between runs.

On x86-64 the emitted loop calls `estimate_division_word` once per
stored limb. Its steady-state path still checks the read and write indices
and shift counts, and loads the quotient and remainder returned by the
estimator. The [64-bit division experiment](../wide-division/README.md)
measures the estimator in isolation and compares the multiply-subtract
row with its C equivalent.

## Correctness

Both fast and optimized Plenty matched all 16,378 output lines from the
195-case Malachite corpus. A separate optimized comparison checked 2,336
signed input pairs against Python's full quotient and remainder through
`checked_divmod`, `//`, and `%`. It covered every possible leading-zero
count for a word divisor, exact multiples, remainders one below the divisor,
long quotient carry chains and million-bit dividends.

## Two-limb floor division

Malachite’s two-limb loop precomputes an inverse of the whole normalized
divisor and produces one quotient digit per three-by-two step. Plenty uses
the same algorithm with the existing word inverse as the starting upper
bound. The signed wrapper writes quotient digits over one copy of the
lower dividend limbs, normalizes each input word as it is consumed, and
unshifts the two-word remainder once. [Malachite division source](https://docs.rs/crate/malachite-nz/0.14.0/source/src/natural/arithmetic/div_mod.rs)

The table gives median milliseconds per public `checked_divmod` against
`a4828a38f` with dense 1,048,576-bit dividends on a Ryzen 7 7840HS. The
driver shuffles the engines in seven batches after one warmup. The
one- and three-word divisors bracket the specialized path.

| Divisor | CPU | Prior Plenty | Two-limb path | Malachite 0.14.0 |
| --- | ---: | ---: | ---: | ---: |
| word-control | 12 | 0.081 | 0.081 | 0.049 |
| 65-bit | 12 | 1.040 | 0.223 | 0.076 |
| 96-bit | 12 | 1.038 | 0.239 | 0.069 |
| 128-bit | 12 | 1.440 | 0.273 | 0.079 |
| zero-low | 12 | 0.953 | 0.208 | 0.067 |
| negative-divisor | 12 | 1.511 | 0.261 | 0.068 |
| three-word-control | 12 | 0.989 | 0.994 | 0.097 |
| word-control | 14 | 0.081 | 0.080 | 0.048 |
| 65-bit | 14 | 1.030 | 0.222 | 0.074 |
| 96-bit | 14 | 1.036 | 0.237 | 0.068 |
| 128-bit | 14 | 1.032 | 0.270 | 0.068 |
| zero-low | 14 | 0.944 | 0.207 | 0.066 |
| negative-divisor | 14 | 1.552 | 0.274 | 0.068 |
| three-word-control | 14 | 1.014 | 1.015 | 0.099 |

The driver also measures 256- and 65,536-bit dividends. Its 96-bit
`smaller-dividend` control divides 2⁹⁵ + 9 by 2¹²⁷ + 27. Both operands
occupy two limbs, but the quotient is zero. The same-sign case now copies
the dividend directly into the signed remainder and skips the reciprocal.
File reading, parsing and printing are outside the timed loop.

On CPUs 12 and 14, respectively, this control took 1.048 and 1.060 µs
on `a4828a38f`, 1.176 and 1.185 µs on the initial two-limb implementation
(`4696c3117`), and 0.892 and 0.889 µs with the early return. These are
medians of nine interleaved batches of 16,384 public calls after one
warmup. With a 1,048,576-bit dividend and a dense 96-bit divisor, the
file-backed driver measured 0.228 and 0.234 ms with the early return,
compared with 0.989 and 1.006 ms on the base.

```sh
python3 experiments/bigint-comparison/word-division/measure.py two-limb.csv \
  prior="$PRIOR" new="$CANDIDATE" malachite="$MALACHITE" --cpu 12 --batches 7 --two-words
```

Optimized and fast builds each agreed with Python integers on 3,856 signed
cases through `checked_divmod`, `//` and `%`. The sweep covers all 64
normalization shifts, exact and inexact division, maximum quotient words
and million-bit dividends. The integration regressions pin both directions
of estimate correction and the signed carry that extends a quotient.
Raw per-batch timings are in the primary checkout under
`target/issue-987-medium-assessment/div2/`.
