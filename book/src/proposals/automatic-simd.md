# Automatic SIMD for recognizable pipelines

**Status: partly implemented.** Optimized builds use SIMD for
[filter counts and wrapping folds over lists and views](../design/language/09-iteration/06-pipelines.md#automatic-simd)
and for [integer-column filter counts](../design/facilities/01-builtins/clists.md#automatic-simd-counts).
This page (B23) covers the remaining patterns. Explicit lanes are the separate [`std.simd`](../design/stdlib/simd.md)
module; its [design and evidence](https://github.com/plentylang/completed-proposals/blob/main/std-simd.md)
are archived.

## Goal

An ordinary [pipeline](../design/language/09-iteration/06-pipelines.md) should
use SIMD without a marker, a purity assertion or a second spelling:

```text
total = iter(&xs).map(
    def(x: &u32) -> u32: x.wrapping_mul(3u32).wrapping_add(7u32)
).fold(0u32, def(acc: u32, x: u32) -> u32: acc.wrapping_add(x))

even = iter(&xs).filter(def(x: &u32) -> bool: x & 1u32 == 0u32).count()
```

The compiler proves that the vector loop gives the scalar result. If it cannot,
it emits the scalar loop. SIMD runs on the current thread and starts no workers.

## Order of work

| Step | Pattern | Rule |
| --- | --- | --- |
| 1 | Bitwise filters such as `x & 1u32 == 0u32`, and 64-bit filters → `count()` | Count mask lanes; the source length bounds the `i64` result |
| 2 | Integer-column folds | The list and view fold over a column's packed elements |
| 3 | The same terminals over a range | Build lane indexes without overflowing at the last block |
| Later | Map into a distinct preallocated destination; equal-length `zip` | Needs exclusive-destination and length proofs |

Choose a program that benefits before starting each step, and keep its
measurements with the change.

These stay scalar:

- **Checked integer folds:** a prefix can overflow even when the total fits.
- **Floating folds:** regrouping changes results. `[1e20, 1.0, -1e20, 1.0]`
  sums to `1.0` in order and `2.0` regrouped.
- **Compaction and early exit:** `filter(...).map(...)`, `filter(...).collect()`,
  `take_while`, `any` and `find`.
- **Effects:** calls that are not visible, I/O, allocation, cleanup, atomics and
  mutable captures.

## What must be proved

1. **Source:** element type, length and stride are known. Vector loads stay
   inside the source; the scalar loop handles the remainder.
2. **Body:** a small expression of total scalar operations over the item and
   immutable scalar captures. An operation that can trap is not total.
3. **Terminal:** a specific typed reduction. A callback named `add` is not
   evidence of associativity.
4. **Cost:** the target has instructions for every lane operation, and the loop
   is worth its extra code on short inputs.

Keep the analysis bounded by body size. It needs no whole-program alias
analysis. The delivered recognizers are the starting point in the compiler.

## Acceptance

- Results match the unoptimized build for empty and short inputs, every
  remainder, integer endpoints and unaligned views.
- Overflow, traps and callback effects keep their order.
- Generated code contains the vector loop, and rejected patterns do not.
- Timings cover several lengths, including ones too short to benefit.

An opt-in report could name the reason a pipeline stayed scalar, such as "this
callback can trap on integer overflow". It is a debugging aid, not a language
rule.
