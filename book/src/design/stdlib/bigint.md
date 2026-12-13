# `std.bigint` — arbitrary-precision integers

`BigInt` is a signed integer with no fixed bit width. Import it from
`std.bigint`; constructors are `from_i64`, `from_u64`, and `parse`.
It is implemented directly in Plenty, with fallible ordinary list allocations.
There is no native dependency or engine.

```plenty
from std.bigint import from_i64, parse, BigIntError
from std.fmt import FormatError

def main() -> Result[(), AllocError | BigIntError | IoError | FormatError]:
    large = parse("18446744073709551616")?
    factor = from_i64(-7)
    print((large * factor)?)?
    print((large // factor)?, (large % factor)?)?
    print(large.to_string(16)?)?
    Ok(())
```
```output
-129127208515966861312
-2635249153387078803 -5
10000000000000000
```

## Construction and conversion

| API | Contract |
|---|---|
| `from_i64(value: i64) -> BigInt` | Inline value; no allocation. |
| `from_u64(value: u64) -> Result[BigInt, AllocError]` | Allocates only above `i64.MAX`. |
| `parse(text: &strview, radix: i64 = 10, max_digits: NonNegative[i64] = 10000) -> Result[BigInt, BigIntError]` | ASCII digits in radix 2–36, optional leading `+` or `-`; upper and lower case accepted. No whitespace, separators, or radix prefixes. The digit cap excludes the sign and includes leading zeros; checked before allocating arithmetic storage. |
| `BigInt.to_i64() -> Result[i64, BigIntError]` | Exact conversion; `OutOfRange` if it does not fit. |
| `BigInt.to_u64() -> Result[u64, BigIntError]` | Exact conversion; negative values and values above `u64.MAX` give `OutOfRange`. |
| `BigInt.to_f64() -> f64` | Nearest representable `f64`, ties to even; overflow gives signed infinity. Does not allocate. |
| `BigInt.bit_length() -> i64` | Number of bits in the absolute value; zero gives zero. Does not allocate. |
| `BigInt.to_string(radix: i64 = 10, max_digits: NonNegative[i64] = 10000) -> Result[str, BigIntError]` | Lower-case digits, no prefix or leading zeros; negative values start with `-`. The cap excludes that sign. |

`BigIntError` is `InvalidDigit`, `InvalidRadix`, `LimitExceeded`, `OutOfRange`,
`ZeroDivision`, or `Allocation(AllocError)`. Invalid text includes an empty
string or a sign without digits. Zero is always positive, including when parsed
from `-0`. Constructors and text conversions retain no input borrow.

## Arithmetic and ownership

Operators borrow both operands and return new owned values:

| Operation | Result |
|---|---|
| `a + b`, `a - b`, `a * b`, `-a` | `Result[BigInt, AllocError]` |
| `a // b`, `a % b` | `Result[BigInt, AllocError]`; zero divisor traps, naming the operation. |
| `n + a` where `n: i64` | `Result[BigInt, AllocError]` through `__radd__`. For `a + n`, write `a + from_i64(n)`. |
| `a << count`, `a >> count` where `count: i64` | `Result[BigInt, AllocError]`; negative counts trap. Right shift rounds toward negative infinity. |
| `a & b`, `a \| b`, `a ^ b` | `Result[BigInt, AllocError]`; infinite signed two's-complement semantics. |
| `a.checked_divmod(b)` | `Result[(BigInt, BigInt), BigIntError]`; zero gives `ZeroDivision`. |
| `a.add_assign(b)` | `Result[(), AllocError]`; `a` stays unchanged on failure. |
| `a.cmp(b)` | `i64`: `-1`, `0`, or `1`; no allocation. |

Division uses floor semantics: `a == q * b + r`, with `r` zero or having the
same sign as `b`, and `abs(r) < abs(b)`. There is no arithmetic overflow.
Allocation failure, including an unrepresentable capacity, reaches the caller.
An operator whose operands and result fit `i64` does not allocate. Results
crossing that boundary can allocate scratch even when the final value is small.
Use `(a + b)?` to propagate failure. In-place operator hooks cannot report
allocation failure, so `+=` is unsupported; use `add_assign` or explicit assignment.

`BigInt` is not a copy type. `copy(value)?` duplicates its limbs. Equality is
structural and exact because storage is canonical: values in the `i64` range
are inline; larger values use unsigned 64-bit magnitude limbs without high
zeros and a separate sign. The representation is private. Ordering operators
and dictionary/set keys are not supported; use `cmp` for ordering.

## Allocation, limits, and algorithms

All intermediate workspaces are fallibly allocated and report `AllocError` on
failure. Operations automatically choose algorithms by operand width and shape:

- **Addition and subtraction:** Linear time and allocation proportional to operand length.
- **Multiplication:** Uses a single-limb loop for inline operands, schoolbook arithmetic for small operands, Karatsuba and Toom-3 with a shared recursive workspace for medium operands, and five-prime number-theoretic transforms (NTTs) with block splitting for large operands (primality witnesses live in `experiments/bigint-comparison/algorithms-next/constants.py`). On Linux x86-64 with AVX2 and FMA, qualifying large products use a cache-blocked vector transform; other targets and shapes use the portable Plenty path.
- **Division:** Uses single-word and two-word reciprocal fast paths, Knuth's Algorithm D for the multiword base case, and subquadratic recursive/Newton-Barrett block division for large operands (keeping scratch proportional to divisor width).
- **Parsing and rendering:** Validates full input before allocating; leading zeros count toward the digit cap. Power-of-two bases (2, 4, 8, 16, 32) pack or extract bit groups directly; other bases use linear word grouping for small inputs and recursive divide-and-conquer with cached radix powers and reciprocals for large inputs. Values fitting `i64` stay inline.

### Limits

- **Text digit caps:** `display[W](out: &mut Formatter[W]) -> Result[(), FormatError]` uses decimal with a default 10,000-digit cap (`FormatError.LimitExceeded` when exceeded; `FormatError.Allocation` on allocation failure). Use `to_string(max_digits=...)` for intentionally larger output; formatter output also enforces its own byte limit.
- **No global precision limit:** Arithmetic is bounded only by operand sizes, shift counts, and available memory. Callers processing untrusted input must enforce their own bit and operation budgets. Shifting zero left returns zero without allocating, even for a huge count.

The compiler provides two allocation-free `u64` limb methods:
`a.widening_mul(b) -> (u64, u64)` returns the low and high halves of the exact
128-bit product; `a.carrying_add(b, carry: bool) -> (u64, bool)` returns the
wrapped sum and carry-out for `a + b + carry`. The required boolean here is a
numeric carry bit, not a mode selection.

## Acknowledgements

- Donald Knuth, *The Art of Computer Programming*, volume 2,
  [Seminumerical Algorithms](https://www-cs-faculty.stanford.edu/~knuth/taocp.html),
  section 4.3.1: schoolbook arithmetic and normalized long division (Algorithm D).
- Donald Knuth, *The Art of Computer Programming*, volume 2,
  [Seminumerical Algorithms](https://www-cs-faculty.stanford.edu/~knuth/taocp.html),
  section 4.3.3: Karatsuba's three-product and Toom-3's five-evaluation
  multiplication algorithms. These are
  direct Plenty implementations of published algorithms; no third-party code
  or data ships.
- [FLINT: Multiplication with several primes and CRT](https://flintlib.org/doc/algorithms/fft/multimodular.html):
  the published multimodular convolution method used for large multiplication,
  also used by Malachite’s FLINT-derived small-prime FFT. Plenty independently
  implements the method with Montgomery limbs and with AVX2/FMA vector lanes.
- Joris van der Hoeven, [Truncated FFTs](https://www.texmacs.org/joris/issac04/issac04.html),
  describes how to recover a linear convolution from a truncated transform.
  Plenty applies the algorithm over its exact prime fields.
- Peter L. Montgomery, [Modular multiplication without trial division](https://doi.org/10.1090/S0025-5718-1985-0777282-X):
  exact modular arithmetic for transform residues, roots and products.
- Niels Möller and Torbjörn Granlund,
  [Improved Division by Invariant Integers](https://gmplib.org/~tege/division-paper.pdf),
  Algorithms 4 and 5 supply the two-by-one and three-by-two reciprocal division steps.
- [Malachite 0.14.0](https://docs.rs/crate/malachite-nz/0.14.0) informed
  bit-length sizing, direct bit packing and extraction, fractional digit
  extraction, scratch reuse in recursive parsing, rendering and multiplication,
  paired schoolbook product rows, radix-power squaring,
  cache-blocked vector multiplication, one- and two-limb division, short-quotient division, and Barrett
  division with Newton reciprocals, cyclic corrections and equal-width blocks.
  This is an independent Plenty implementation.
