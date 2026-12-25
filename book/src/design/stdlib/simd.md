# `std.simd` — portable explicit lanes

Use this module when an algorithm needs explicit lane operations. Start with
ordinary pipelines for integer counts and wrapping folds: their
[automatic SIMD](../language/09-iteration/06-pipelines.md#automatic-simd)
handles vector widths and tails without changing the source algorithm.

## Values and construction

`i32x4`, `u32x4`, `f32x4`, `f64x2` and `f64x4` are nominal, copyable values. Their names
describe scalar types and logical lane counts, not an instruction set. Construct
them with `i32x4.Lanes(a, b, c, d)` or the matching module factory, for example
`splat_i32x4(value)`. Construction, arithmetic, comparison and selection allocate
nothing. Values can be passed, returned, nested in other values and stored in
collections under the ordinary enum rules.

`lane(index)` returns `Option[Scalar]`; indices outside `0..lane_count` return
`Nothing`, including negative indices. `to_tuple()` copies the logical lanes in
order, without allocation. Ordinary `==` compares complete values; use the
`simd_*` methods below when each lane needs its own comparison result.

`f64x4.low()` and `f64x4.high()` return lanes 0-1 and 2-3 as `f64x2` values;
`low.concat(high)` joins two `f64x2` values into an `f64x4`. All three copy
lanes and allocate nothing.

Construct distinct lanes, then add the same value to each with explicit wrapping:

```plenty
import std.simd as simd
def main() -> Result[(), IoError]:
    values = simd.u32x4.Lanes(0u32, 1u32, 2u32, u32.MAX)
    print(values.wrapping_add(simd.splat_u32x4(1u32)).to_tuple())?
    Ok(())
```
```output
(1, 2, 3, 0)
```

## Arithmetic and masks

| Operation | Contract |
| --- | --- |
| `add`, `sub`, `mul` | Integer vectors return `Result[Vector, OverflowError[Lane]]`; float vectors stay infallible |
| Float `sqrt()` | Per-lane scalar square root: negative inputs yield NaN, signed zero and positive infinity are preserved |
| Float `div` | Scalar IEEE division, including infinities and NaNs |
| `f64x2.to_f32x4()` | Lanes 0 and 1 are the two lanes cast with `f32(lane)`; lanes 2 and 3 are `0.0` |
| `f32x4.to_f64x2()` | Lanes 0 and 1 cast with `f64(lane)`, which is exact; lanes 2 and 3 are not read |
| `f64x4.to_f32x4()` | Every lane cast with `f32(lane)` |
| `f32x4.to_f64x4()` | Every lane cast with `f64(lane)`, which is exact |
| Integer `wrapping_add`, `wrapping_sub`, `wrapping_mul` | Modular lane arithmetic |
| Integer `wrapping_sum()` | Modular sum of all lanes |
| Float `sum_ordered(initial)` | Left fold from `initial`, in increasing lane order |
| `simd_eq/ne/lt/le/gt/ge(other)` | Lane comparisons returning a compatible mask |

Integer checked operations execute in lane order and return the first overflowing
lane’s scalar `OverflowError`, including its wrapped value. Callers handle this
ordinary `Result`; an `unchecked:` caller does not change the method’s contract. Floating operations do not implicitly fuse or
reassociate. NaN comparisons, signed zero and subnormals follow the target's
scalar rules; NaN payload identity is not promised.

The integer reduction API is explicitly `wrapping_sum()`: it associates as
`(((lane0 + lane1) + lane2) + lane3)`, wrapping each addition. There is no
ordinary fallible integer reduction method. Float `sum_ordered(initial)` also
folds left in lane order, without reassociation.

Comparisons on 32-bit lanes produce `mask32x4`; `f64x2` produces `mask64x2`
and `f64x4` produces `mask64x4`.
Masks contain logical booleans, constructed directly with `Lanes(...)` or by
comparison. There are no integer-mask conversions or public native bit encoding.

`mask.select(yes, no)` selects each lane from two vectors of the same type and
the matching mask shape. It evaluates both operands before selection: it does
not suppress side effects, allocation failures or traps while computing them.
`any()`, `all()` and `count()` summarize a mask. `invert()`, `and_mask(other)`,
`or_mask(other)` and `xor_mask(other)` combine logical lanes.

Select a floor for the lanes below it; the input stays unchanged:

```plenty
import std.simd as simd
def main() -> Result[(), IoError]:
    values = simd.f32x4.Lanes(18.0f32, 21.0f32, 16.0f32, 24.0f32)
    floor = simd.splat_f32x4(20.0f32)
    below = values.simd_lt(floor)
    print(below.count(), below.select(floor, values).to_tuple())?
    Ok(())
```
```output
2 (20.0, 21.0, 20.0, 24.0)
```

Like other generic Plenty helpers, `select[T]` forwards structurally to
`yes.selected(mask, no)`. The module's vector implementations of that helper
are private. A user-defined type may supply its own public `selected` method;
its effects and allocation behavior then belong to that implementation, and
the compiler does not replace it with a vector intrinsic.

## Safe view access

`load_i32x4(values: &[i32], offset=0)` and the corresponding factories for
other vector types take a shared [slice view](../language/04-expressions/slices.md#slice-views)
and return `Option[Vector]`. They return `Nothing` unless a whole vector fits.
`vector.store(values: &mut [Lane], offset)` returns `True` after replacing all
lanes, or `False` without changing the view if the whole vector does not fit.
Negative offsets are invalid. Bounds are checked before adding lane offsets,
including for `i64.MAX`. `&values` or `&mut values` for a list passes the whole
list; `&values[1:]` passes part of it, and `offset` counts from the view's
start.

These operations neither allocate nor change the length of the viewed list
or buffer, which stays an ordinary sequence of scalars: no alignment is
exposed. Returned vectors own
copies of their scalar lanes, so no borrow persists after loading. Stores take
an exclusive borrow and preserve length and capacity. For a loop over whole lists, prefer
[indexed access through views](#indexed-access-through-views), which tests each
list's length once.

Handle a load that may not fit. A failed store leaves every element unchanged:

```plenty
import std.simd as simd
def main() -> Result[(), AllocError | IoError | OverflowError[i32]]:
    mut values = [1i32, 2i32, 3i32, 4i32]?
    match simd.load_i32x4(values):
        case Some(lanes):
            print(lanes.store(&mut values, 1))?
            print(lanes.add(simd.splat_i32x4(10i32))?.store(&mut values, 0))?
        case Nothing:
            print("A full vector does not fit")?
    print(values)?
    Ok(())
```
```output
False
True
[11, 12, 13, 14]
```

## Indexed access through views

Use these in a loop over lists. A [slice view](../language/04-expressions/slices.md),
`&[Lane]` or `&mut [Lane]`, is the packed view: it borrows the list for as long
as it is used, so the list cannot be resized meanwhile, and it allocates
nothing. `&values`, a `&list[Lane]` reference and a slice such as
`&values[1:]` all convert to one.

| Operation | Contract |
| --- | --- |
| `len_f64x2(values: &[f64]) -> i64` | Whole vectors in the view: `len(values) // 2` |
| `tail_f64x2(values: &[f64]) -> i64` | Index of the first element no vector covers: `len_f64x2(values) * 2` |
| `get_f64x2(values: &[f64], index: i64) -> f64x2` | Vector `index`: elements `index * 2` and `index * 2 + 1` |
| `vector.set(values: &mut [f64], index: i64) -> ()` | Replaces the elements of vector `index` |

`f64x4` has the same four operations over `f64` views, four elements to a
vector; `f32x4`, `i32x4` and `u32x4` have them over `f32`, `i32` and `u32`
views, also four elements to a vector. One naming rule covers the module:
an operation with a vector operand is a method on it (`set`, like `store`); one
without is a module function ending in the vector type (`get_f64x2`, like
`load_f64x2`).

Vector `index` always starts at element `index * lanes` of the view. The
accesses cover whole vectors only: when the length is not a multiple of the
lane count, the last `len(values) % lanes` elements belong to no vector and no
access reads or writes them. Process them as scalars with
`range(simd.tail_f64x2(values), len(values))`.

An index outside `0..len_f64x2(values)`, negative included, is a
[trap](conventions.md#invalid-arguments), as an out-of-range list index is. The
trap report names the operation and the calling line:

```text
error: std/simd.plenty:673:13: std.simd.get_f64x2: index is outside 0..len_f64x2(values)
note: called from main.plenty:5:11
```

The index is a vector position, where `load_*` and `store` take an element
offset and report a span that does not fit as `Nothing` or `False`. Keep those
for a single access at an arbitrary offset.

Scale a list in place, then finish the two elements no vector covers:

```plenty
import std.simd as simd

def scale(values: &mut [f32], factor: f32) -> ():
    by = simd.splat_f32x4(factor)
    for i in range(simd.len_f32x4(values)):
        simd.get_f32x4(values, i).mul(by).set(values, i)
    for i in range(simd.tail_f32x4(values), len(values)):
        values[i] = values[i] * factor

def main() -> Result[(), AllocError | IoError]:
    mut values = [1.0f32, 2.0f32, 3.0f32, 4.0f32, 5.0f32, 6.0f32]?
    scale(&mut values, 0.5f32)
    print(values)?
    print(simd.len_f32x4(&values), simd.tail_f32x4(&values))?
    print(simd.get_f32x4(&values[2:], 0).to_tuple())?
    Ok(())
```
```output
[0.5, 1.0, 1.5, 2.0, 2.5, 3.0]
1 4
(1.5, 2.0, 2.5, 3.0)
```

These helpers use builtin slice views: the view carries the borrow and
`len_<vector>` counts its vectors. The module does not supply a separate
[view class](../language/05-ownership/view-classes.md).

## Rust relationship and initial limits

The model follows Rust's portable `std::simd`: fixed logical lanes, splats,
per-lane arithmetic and `simd_*` comparisons, masks, and selection. This first
Plenty module has concrete types rather than `Simd[T, N]` and uses methods rather
than overloaded arithmetic operators. Enum factories use module functions and
the `Lanes` variant because Plenty has no static enum methods. Unlike Rust's
wrapping integer operators, `add/sub/mul` preserve Plenty's checked arithmetic;
modular operations have explicit `wrapping_*` names.

The implementation uses inline enums whose payload stores each lane in a tagged
scalar slot (64 bytes for four lanes, `f64x4` included, plus the value handle),
not a packed hardware vector ABI. Mask variants expose logical booleans; the
native encoding of a mask in a register is not observable. Neither vector nor mask layout is a C, serialization, Arrow, or
Parquet contract.

### Native lowering and target coverage

Source semantics are identical with and without optimization, with no runtime
ISA dispatch:

- **x86-64 (default optimized profile):** Lowers wrapping arithmetic, float arithmetic (including `sqrt`), comparisons, every mask operation, integer `wrapping_sum`, `len_*`/`tail_*`/`splat_*`, and two-lane float conversions (`cvtpd2ps`/`cvtps2pd`) to 128-bit SIMD. Vector and mask locals without mutable borrows (and unpacked `Lanes`/`to_tuple()` and `Option[Vector]` results) stay in vector registers across loops and materialize to tagged storage at calls, containers, parameters, generators, and mutable borrows.
- **Memory access:** List loads/stores perform one unaligned packed vector access after the same bounds check as the scalar body (returning `Nothing` or `False` when a span does not fit). View `get_*`/`set` test one vector-count bound; `range` loops indexing pre-bound views hoist the count test once before the loop (falling back to the checked loop on failure).
- **256-bit `f64x4` / `mask64x4`:** Below [`--cpu x86-64-v3`](../toolchain/01-building/linking.md#cpu-levels) (and on Windows at every level), these lower to two 128-bit halves. At `x86-64-v3` on Linux and macOS, they use single 256-bit `ymm` registers with VEX encodings (no FMA fusion; results are bit-identical to scalar and 128-bit builds, including NaN payloads, signed zeros, and infinities; see [Zen 4 vs. Intel measurements](../../completed-work/performance.md#f64x4-in-ymm-registers-issue-962-stage-4)).
- **Scalar fallbacks:** Checked integer arithmetic, ordered float reductions, and AArch64 targets use the module's scalar Plenty implementations.

Storage boundaries, copying, and scalar tails for non-multiple lane counts can
outweigh vector gains on short inputs, and this module does not replace `clist`
packed-column lowering. Not included in this surface: `f32x8`, integer vectors
wider than 128 bits, FMA, vector-count-owning views, generic lane counts,
gathers/scatters, casts beyond float lane conversions, shifts, and integer
division. See the [tutorial](../../tutorial/07-modules/19-portable-simd.md) and
[implementation evidence](https://github.com/plentylang/completed-proposals/blob/main/std-simd/implementation.md).

## Acknowledgements

- Design follows Rust's portable [`std::simd`](https://doc.rust-lang.org/std/simd/index.html).
