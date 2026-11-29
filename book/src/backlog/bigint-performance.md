# B100 — Bigint arithmetic and radix conversion performance

**Deferred.** Issue #987 closed after a series of improvements to
`std.bigint`, ending with division workspace reuse in `70f5824b9`. Decimal
rendering still has the largest absolute gap in the measurements below.
Multiplication just below the cutoff for splitting unequal operands has
the largest relative gap. Either gives a future investigation a specific
workload to reproduce. [Module reference](../design/stdlib/bigint.md) ·
[Completed proposal](https://github.com/plentylang/completed-proposals/blob/main/bigint.md)

## Where the time goes

Median **milliseconds per public operation** on a Ryzen 7 7840HS running
Linux x86-64 with AVX2/FMA. Each pair comes from the same optimized,
pinned, interleaved run with identical operands. The ratio is Plenty time
divided by Malachite time. These are the last recorded measurements for
the selected paths, from three separate changes.

| Operation and operand shape | Plenty | Malachite 0.14.0 | Ratio | Local PR / CPU |
| --- | ---: | ---: | ---: | --- |
| Render a 1,048,576-bit integer in decimal | 63.28 | 13.21 | 4.8× | #1469 / 14 |
| Parse a decimal integer of the same bit width | 17.07 | 4.51 | 3.8× | #1459 / 12 |
| Parse a base-36 integer of the same bit width | 15.64 | 5.99 | 2.6× | #1459 / 12 |
| Dense multiply, 1,048,576 bits per operand | 3.771 | 1.984 | 1.9× | #1459 / 12 |
| Dense multiply, 32,768 bits per operand | 0.200 | 0.047 | 4.3× | #1459 / 12 |
| Unequal multiply, 2,041 × 255 limbs | 0.671 | 0.065 | 10.3× | #1466 / 14 |
| Unequal multiply, 2,049 × 256 limbs | 0.328 | 0.065 | 5.0× | #1466 / 14 |
| Balanced divmod, 1,048,576-bit divisor and quotient | 12.19 | 6.90 | 1.8× | #1469 / 14 |
| Same divisor width, quarter-width quotient | 8.73 | 2.53 | 3.5× | #1469 / 14 |
| 1,048,576-bit dividend, two-limb divisor | 0.239 | 0.062 | 3.9× | #1469 / 14 |
| Same dividend width, three-limb divisor | 0.161 | 0.105 | 1.5× | #1469 / 14 |
| Same dividend width, eight-limb divisor | 0.265 | 0.185 | 1.4× | #1469 / 14 |

A limb is 64 bits. The paired timings and reproduction commands are in
the repository under `experiments/bigint-comparison/`, in
`wide-division/README.md` (division and rendering), `parse-workspace/README.md`
(parsing and dense multiplication), and `skewed-vector/README.md`
(unequal multiplication). Those reports include repeat runs and controls.
Portable builds and other machines can have different crossovers.

## What the experiments established

- **Storage dominated division by a few limbs.** Copying the significant
  limbs in bulk, normalizing in place, and reusing a fully overwritten
  quotient buffer cut three-limb division from 1.037 to 0.161 ms. Holding
  storage fixed exposed the cost of extending Malachite’s two-limb estimate
  to general long division. It took 0.287–0.295 ms against 0.174–0.177 ms
  for the existing estimate in that trial. The specialized *exactly two-limb*
  division still benefits from precomputing the two-word reciprocal.
  [Division workspace](../completed-work/libraries.md#bigint-division-workspace-issue-987) ·
  [Two-limb division](../completed-work/libraries.md#bigint-two-limb-division-issue-987)
- **Reuse paid across recursive calls.** Shared parse and multiplication
  scratch plus paired schoolbook rows cut million-bit decimal parsing from
  26.25 to 17.07 ms. Reusing the shorter operand’s transform across blocks
  cut a 4,097 × 512-limb product from 2.573 to 0.561 ms. Applying the same
  tiling at 32 limbs lost to schoolbook, and a two-block product at 128
  limbs also regressed. Operand ratio matters alongside width.
  [Parser workspace](../completed-work/libraries.md#bigint-parser-workspace-and-paired-product-rows-issue-987) ·
  [Medium skewed products](../completed-work/libraries.md#bigint-medium-skewed-products-issue-987)
- **Reciprocal setup needs enough work to pay for itself.** Large division
  reuses prepared transforms across Barrett quotient blocks and a product
  row across Newton precision steps. Rendering groups decimal digits by 19
  and reuses radix powers and reciprocals across eligible splits. Lowering
  recursive division cutoffs to 192, 384, or 512 limbs made million-bit
  decimal rendering slower in the recorded sweep. An early 64-bit division
  change also reduced instruction count while increasing balanced latency.
  [Barrett transforms](../completed-work/libraries.md#bigint-reusable-barrett-transforms-issue-987) ·
  [Newton workspace](../completed-work/libraries.md#bigint-newton-division-workspace-issue-987) ·
  [Division and rendering latency](../completed-work/libraries.md#bigint-division-and-rendering-latency-issue-987)

## Where to resume

1. **Profile decimal rendering on the merged implementation.** Earlier profiles
   placed about half its cycles in normalized long division. Measure the time
   spent in grouped leaves, reciprocal preparation, and split corrections at
   8,192, 65,536 and 1,048,576 bits. If corrections dominate, compare a vector
   product that computes only the required low limbs with the current path.
   If setup dominates, sweep the reciprocal crossover by divisor width and
   number of reuses. Include ternary and base 36 to distinguish decimal-specific
   gains. [Rendering profile](../completed-work/libraries.md#bigint-borrowed-inputs-and-avx2-multiplication-issue-987)
2. **Investigate unequal multiplication below 256 limbs.** Compare Malachite’s
   unequal-length Toom dispatch with Plenty’s schoolbook and blocked recursive
   products. Sweep short widths near 128, 192, 255 and 256 limbs at ratios
   just above 2:1, 4:1 and 8:1. Measure setup and partial final blocks on
   both vector and portable paths. The 255/256 pair above is the boundary
   to explain.
3. **Consider a dedicated square if a workload calls for it.** Radix-power
   generation already saves one forward transform when squaring. Measure
   repeated public `x * x` against equal-width distinct operands and estimate
   the benefit of a square path outside radix conversion before changing
   dispatch. [Radix-power squaring](../completed-work/libraries.md#bigint-grouped-radix-parsing-issue-987)

Start with the optimized public benchmark and its pinned Malachite comparator
in `experiments/bigint-comparison/`. Use `block-division/measure.py` for
interleaved elapsed timings with warmup, matched checksums and neighboring
sizes on two pinned cores. Record the revision, CPU, operand shapes and
portable/vector dispatch. Keep a change when the public operation gets
reproducibly faster on the target workload and the neighboring cases bound
the tradeoff. Check complete results against the existing 195-case Malachite
corpus in both compiler modes, plus targeted cases for the changed path,
including signed floor division, exact digit caps or allocation-failure
retries as applicable.
