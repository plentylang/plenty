# Numeric types and literals

For a fixed inclusive integer interval, use [`Bounded[T, lo, hi]`](bounded.md).

Unsuffixed integers default to `i64`; decimal or exponent literals default to
`f64`. Width suffixes include `7u8`, `1f32`, `1.5f32`, and `1e-3f64`. Decimal forms
such as `.5` and `1.` are accepted. Literals must fit their selected width.

A lowercase `d` suffix constructs an exact [`std.decimal.Decimal`](../../stdlib/decimal.md).
For example, `19.990d` keeps all three fractional places, `.5d` is one half,
and `1.20e1d` is `12.0`. The compiler checks the coefficient (up to 38
digits) and the scale (0 through 38) at the literal. A literal needs no import.
Import `Decimal` to use its name in a type annotation.

Integer literals may also be hexadecimal (`0x1F1E6`), octal (`0o755`), or
binary (`0b1010`). The prefix letter and hexadecimal digits may be either case.
These forms are always integers: they take the integer suffixes and range
checks of decimal literals, as in `0xFFu8` and `-0x80i8`, and have no fraction,
exponent, or float suffix, so `0x1f32` is the integer 7986. Any literal may
separate digits with single underscores, as in `1_000_000` and `0xffff_ffff`;
an underscore cannot lead, trail, repeat, or follow the prefix.

| Source | Diagnostic |
| --- | --- |
| `0x` | `` `0x` needs at least one hexadecimal digit `` |
| `0b102` | ``invalid digit `2` in a binary literal`` |
| `0b1f32` | ``invalid digit `f` in a binary literal`` |
| `0x1u7` | `invalid integer suffix` |
| `0x_FF` | `invalid integer separator` |
| `0x1FFu8` | `integer literal out of range for u8` |

Annotations, parameters, returns, and typed arithmetic operands guide
unsuffixed literals within an expression. Already typed values and suffixed
literals must match exactly; no numeric widening occurs. Operands of different
numeric types are rejected with the cast that reconciles them, for example
``cannot combine i64 with f64; convert with `f64(n)` ``. The suggested cast
never fails: an unsigned and a signed integer convert to the narrowest signed
type wider than the unsigned one, both operands if neither has that type
(`i8` with `u16` suggests `i32` for each). `u64` with a signed type has no such
type, so the message names no cast. Ordinary generic calls
have [argument inference rules](../07-generics/inference.md) that do not infer
one argument's literal width from another.

Explicit casts use numeric type names, such as `u8(200)`. Casts to floats never
fail (`f32` → `f64` is exact; narrowing or integer-to-float casts may round or
overflow to infinity). Three forms convert to integer types (all take a number,
not a reference; read `&u8` as `i64(*b)`):

| Form | Range check | On out-of-range / NaN / infinity |
| --- | --- | --- |
| `T(value)` | Traps (`integer cast out of range`); compile-time error on out-of-range literals | Terminates process (including inside `checked:`) |
| [`T.try_from(value)`](../../facilities/01-builtins/numbers.md#checked-conversion) | Checked | Returns `Err(RangeError)` |
| [`T.wrapping_from(value)`](../../facilities/01-builtins/numbers.md#wrapping-conversion) | None | Keeps low bits; never fails |

Casts and `try_from` truncate floats toward zero first (`u8(255.9)` is `255`,
`u8(-0.9)` is `0`), and omit runtime checks for widening casts or operands
whose [interval](intervals.md) fits the target (`u8(n % 256)` for nonnegative
`n`). No cast allocates.

Unary minus requires a signed integer or float (`-3u8`, `-0u8`, and
`value: u8 = -0` are compile-time errors; signed minimum literals such as
`-128i8` and `-0.0` are valid).

Integer arithmetic failures return `Err` from the enclosing function by
default; use a [`checked:` block](#checked-blocks) for local recovery or
[`unchecked:`](#unchecked-blocks) to assert preconditions and trap on failure.
Operations proved infallible by [intervals](intervals.md) add no error.
`//` floors signed quotients; `%` is integer-only (`T.MIN % -1` is `0`);
negative integer `pow` exponents trap. `/` accepts matching-width floats with
IEEE 754 behavior (rounding, signed zero, infinity, NaN).

Bitwise `&`, `|`, `^`, unary `~`, and shifts `<<`, `>>` require matching
integer types (a typed left operand guides an unsuffixed shift count). Shift
counts must lie in `0..width`: out-of-range literals or
[module constants](../02-source/modules.md#constants) are compile-time errors,
counts proved in range by intervals (including `n & 63`) add no error, and any
other count can fail with `ShiftCountError[T]`. Left shifts discard high bits;
right shifts are arithmetic for signed integers and logical for unsigned.
Precedence (low to high): comparisons, `|`, `^`, `&`, shifts, `+`/`-`,
`*`/`/`/`//`/`%`, unary operators (prefix `&`/`&mut` create borrows).

`value.wrapping_add(other)`, `wrapping_sub`, and `wrapping_mul` require matching
integer types and compute modulo two to the integer width. They allocate
nothing. Ordinary `+`, `-`, and `*` keep their overflow checks.

For `u64`, `value.widening_mul(other) -> (u64, u64)` returns the low and high
halves of the exact product. `value.carrying_add(other, carry: bool) -> (u64,
bool)` returns the wrapped sum and carry-out. Both are allocation-free and
infallible. They support limb arithmetic such as [`std.bigint`](../../stdlib/bigint.md).

`value.rotate_left(count)` and `value.rotate_right(count)` rotate the bits of
an integer: bits leaving one end enter at the other, so none are lost. The count
has the receiver's type, and a typed receiver guides an unsuffixed count literal.
Because no count loses bits, rotation never traps: the count is reduced modulo
the integer width, so rotating by the width is the identity and a negative
signed count rotates the other way. Signed values rotate their two's-complement
bit pattern. Rotation allocates nothing.
These built-ins are selected for integer receivers; classes may define methods
with the same names and their own signatures.

The [numeric facilities](../../facilities/01-builtins/numbers.md#limits-and-constants)
provide the type constants `T.MIN`, `T.MAX`, `T.PI`, and `T.E`; `pow` on every
numeric type; and the float methods `sqrt`, `exp`, `log`, `sin`, `cos`,
`floor`, `ceil`, and `fmod`. A two-operand method requires one type, as the
operators do, and an integer result outside its type is the same overflow
error.

Comparisons require matching types; ordering accepts integers, floats,
[strings](../../facilities/01-builtins/text.md), and [tuples](tuples.md) of those.
For scalar floats, NaN is
unequal to every value, including itself, and all ordered comparisons with it are
false. These rules also apply to structural equality and membership. Floats cannot
be dictionary keys or set elements.

## Function arithmetic contracts

```plenty
def scale(value: i64, factor: i64) -> Result[i64, OverflowError[i64]]:
    Ok(value * factor)

def main() -> Result[(), IoError]:
    print(scale(3, 4).unwrap(), scale(i64.MAX, 2).is_err())?
    Ok(())
```
```output
12 True
```

Native arithmetic uses the function as its default error boundary so formulas
stay readable: operators produce ordinary numbers while the function's declared
`Result` error type records escaping arithmetic errors. There is no stack
unwinding; callers handle the returned `Result` explicitly.

Rules shared by function defaults, `checked:`, and `unchecked:`:

- **Lexical boundary:** Each named or anonymous function keeps its own declared
  contract regardless of where it is defined or called; there is no implicit
  callback error channel. Callee `Result`s require explicit handling, and `?`,
  `return`, `break`, and `continue` always act on the enclosing function or
  loop.
- **Function contract:** A function's declared error type must include every
  escaping arithmetic error (from the [error table](#checked-blocks), minus
  operations proved infallible by [intervals](intervals.md) or handled locally).
  Plain or `Option` returns cannot implicitly propagate arithmetic errors, and
  generators cannot propagate function-level arithmetic errors. A signature may
  declare errors its body never produces.

## Unchecked blocks

`unchecked:` asserts that integer arithmetic in its lexical suite cannot fail
and traps (terminating the process without reaching an outer `checked:` block)
if a precondition is violated. It yields the final expression's ordinary type
(not `Result`) or runs as a statement suite (including `pass` or exiting
suites). Locals are block-scoped; reference-valued suites are rejected.

```plenty fragment
def scale_in_bounds(value: i64, factor: i64) -> i64:
    unchecked:
        value * factor
```

Preconditions apply to every intermediate result of `+`, `-`, `*`, unary `-`,
`pow`, `//`, `%`, and shifts (`a * b // c` traps if `a * b` overflows even when
the quotient fits). Float arithmetic, indexing, allocation, and explicit
wrapping/saturating/checked methods keep their normal contracts. Validate
public inputs first and keep `unchecked:` suites small.

`unchecked` is contextual (`unchecked:` followed by a newline opens a suite;
`unchecked: i64 = 0` is a typed binding). Value suites work in binding,
assignment, return, function-tail, and match-arm-tail positions. Nested
`checked:` restores local recoverability.

## Checked blocks

A `checked:` block turns the integer failures written inside it into a
`Result[T, E]` value, where `T` is the suite's final expression and `E` is the
[anonymous sum](anonymous-sums.md) of errors its operators can produce:

```plenty fragment
def mean(total: i64, count: i64) -> Result[i64, OverflowError[i64] | ZeroDivisionError]:
    checked:
        total * 2 // count
```

On success the block yields `Ok(T)`; the first failing operation exits with
`Err`, releasing block-owned locals without rolling back prior outer
assignments (the failing assignment itself does not happen).

| Operation inside the block | Error |
| --- | --- |
| `+`, `-`, `*`, unary `-`, and `pow` on `T` | `OverflowError[T]` (field `wrapped: T`, result mod 2<sup>N</sup>) |
| `//` on signed `T` with a `T` or `NonZero[T]` divisor (`T.MIN // -1`), unless divisor is a literal or module constant other than `-1` | `OverflowError[T]` |
| `//` and `%` with a plain integer divisor, unless divisor is a nonzero literal or module constant | `ZeroDivisionError` (no fields) |
| `<<` and `>>` on `T`, unless count is a valid literal, module constant, or `n & L` with such an `L < width` | `ShiftCountError[T]` (field `count: T`) |

[Standard-library arithmetic methods](#standard-library-arithmetic) also
contribute their declared overflow error. Casts and float arithmetic never add
errors to a block (`T.try_from` handles range recovery; `a.div_checked(b)`
handles float zero division).

A [class pattern](../04-expressions/matching.md#class-patterns) extracts
`wrapped` or `count`:

```plenty fragment
def halve_sum(a: i64, b: i64) -> i64:
    result = checked:
        (a + b) // 2
    match result:
        case Ok(half):
            half
        case Err(OverflowError(wrapped)):
            # The exact sum is wrapped ± 2**64, so its half differs from
            # wrapped // 2 by 2**63: flip the sign bit.
            (wrapped // 2) ^ i64.MIN
```

```plenty
def shifted_or_zero(value: u32, count: u32) -> u32:
    result = checked:
        value << count
    match result:
        case Ok(bits):
            bits
        case Err(ShiftCountError(_)):
            # An unsigned count is invalid only at or past the width, which
            # would shift every bit out.
            0u32

def main() -> Result[(), IoError]:
    print(shifted_or_zero(3u32, 4u32), shifted_or_zero(3u32, 32u32))?
    Ok(())
```
```output
48 0
```

Block error-type and placement rules:

- **Syntactic error type:** Only literal or module-constant divisors and shift
  counts narrow `E` (for example `n // 4`, `n // step`, `x << (n & 7)`).
  [Interval proofs](intervals.md#checked-blocks), locals, `-step`, runtime
  guards (`if d != 0:`), and constant expressions (`1 + 1`) do not change `E`,
  keeping a block's type stable across refactors and generic instantiations.
  Use [`NonZero[T]`](#nonzero-integers),
  [`Positive[T]`](#positive-and-non-negative-integers), or
  [`unchecked:`](#unchecked-blocks) when a guard rules out failure.
- **Compounds and newtypes:** Compound assignments (`x += 1`), comprehensions,
  and forwarded [`@newtype`](../04-expressions/operators.md#newtype-forwarding)
  operators contribute their field's arithmetic errors to the nearest mode.
- **Validity and positions:** `checked` is contextual (`checked:` + newline
  opens a block; `checked: i64 = 0` binds a variable). A block fits any
  [`match`-value](../04-expressions/matching.md) position, cannot be discarded,
  cannot produce a reference, and must contain at least one potentially failing
  operation and one non-exiting path. Wider declared `Result` return types are
  accepted.
- **Constant operands:** Module `const` initializers fail at compile time on
  overflow, whereas arithmetic in a `checked:` block runs at runtime even on
  constants (`i8.MAX + 1i8` gives `Err(OverflowError[i8](wrapped=-128))`).
- **Fallible library consumers:** Integer [`std.math` reductions](../../stdlib/math.md)
  and serial pipeline `sum()` return overflow `Result`s;
  [`sort_by_key`](../../facilities/01-builtins/lists.md) accepts fallible key
  callbacks. Other callback APIs accept fallible callbacks only when their
  signature explicitly declares `Result`.

### Standard-library arithmetic

The std-only `@arithmetic` annotation marks a nongeneric shared-`self` method
returning `Result[R, OverflowError[T]]` (where `T` is the receiver class) so
callers see value type `R`, routing overflow to the nearest `checked:` block or
trapping outside one.

## Nonzero integers

`NonZero[T]`, for any integer type `T`, holds a `T` that is not zero. Where
one is expected, so that the program cannot hold a zero, an integer literal
converts at compile time, including a negative one; `0` is a compile-time
error. Any other value is converted with `NonZero.try_from(value)`, which
returns `Result[NonZero[T], RangeError]` and fails with
`RangeError.OutOfRange` for zero. `T` is the value's type;
`NonZero[T].try_from(value)` names it and requires a `T`. `get()` reads the
integer back.

```plenty
def per_group(total: i64, groups: NonZero[i64]) -> Result[i64, OverflowError[i64]]:
    Ok(total // groups)

def main() -> Result[(), IoError | RangeError | OverflowError[i64]]:
    three: NonZero[i64] = 3
    print(per_group(12, three)?)?
    print(per_group(12, -4)?)?
    count = 5
    five = NonZero.try_from(count)?
    print(five * three, five + three, five > three)?
    match NonZero.try_from(count - 5):
        case Ok(n):
            print(n)?
        case Err(RangeError.OutOfRange):
            print("zero")?
    Ok(())
```

```output
4
-3
15 8 True
zero
```

A value has the same representation as its integer and allocates nothing.
The constructor is private: `NonZero(3)` is a compile-time error that names
the two conversions. `NonZero[T]` copies, compares with `==`, `!=`, `<`, `<=`,
`>`, and `>=`, prints and formats as its integer, and is a valid dictionary
key and set element.

Arithmetic keeps a result nonzero only where that follows from nonzero
operands. Unary `-` and `+`, and `*` between two `NonZero[T]` values, return
`NonZero[T]`; `*=` updates one. `+` and `-` between two values return `T`,
since their result can be zero. Overflow returns `Err` at the nearest
recoverable boundary, and violates the precondition of
[unchecked blocks](#unchecked-blocks), so a product cannot wrap to zero. Other
operators between two `NonZero` values, including `//`, `%`, bitwise operators,
and shifts, are compile-time errors that suggest `.get()`. An integer literal beside a `NonZero[T]` operand
is a `NonZero[T]` too: `step * 2` is a `NonZero[i64]`, and `step == 0` is a
compile-time error. Operands must otherwise have the same type; mixing
`NonZero[T]` with `T` is otherwise a type error whose hint shows `try_from`.

A plain `T` dividend accepts a `NonZero[T]` divisor: `total // groups` and
`total % groups` return `T`, and `//=` and `%=` update a `T` destination.
These forms omit the divide-by-zero check. Signed floor division still checks
`T.MIN // -1` for overflow; `T.MIN % -1` returns zero. In a `checked:` block,
signed division by `NonZero[T]` contributes only `OverflowError[T]`; modulo
and unsigned division contribute no failures. A block containing only
operations that cannot fail is rejected, as with other checked arithmetic.

A [range](../../facilities/01-builtins/ranges.md) step is `NonZero[i64]`.
`NonZero` is a builtin name and cannot be redefined.

### Nonzero standard-library values

A nongeneric `@copy` std class can opt into [`ZeroTest`](../07-generics/index.md#zerotest)
with `@zero_test` and a public `is_zero(self) -> bool`, enabling
`NonZero.try_from(value)` (returning `RangeError.OutOfRange` for zero) and
`.get()`. Nonzero-preserving multiplication/negation hooks (using
[`@arithmetic`](#standard-library-arithmetic) if fallible) return `NonZero[T]`;
addition and subtraction return `T`; literal conversion remains integer-only.

## Positive and non-negative integers

`Positive[T]` holds an integer greater than zero; `NonNegative[T]` holds an
integer greater than or equal to zero. `T` must be `i8`, `i16`, `i32` or
`i64`. For unsigned integers use `NonZero[uN]` or plain `uN`, respectively.
Floats and other non-integer types are rejected without a replacement suggestion.
Both are builtin names and cannot be redefined.

An unsuffixed integer literal converts where the domain type is expected,
including parameters, defaults, fields, returns and collection elements.
An out-of-domain literal is a compile-time error. A
[module constant](../02-source/modules.md#constants) may have a domain type;
its value is checked the same way. A computed integer converts
with `Positive.try_from(value)` or `NonNegative.try_from(value)`, returning
`Result[Domain[T], RangeError]`; invalid values give `RangeError.OutOfRange`.
The qualified forms `Positive[T].try_from` and `NonNegative[T].try_from`
require exactly `T`. Constructors and fields are private; `.get()` reads `T`.
There is no implicit conversion between a domain and its integer or another
domain.

```plenty
def configured(value: i64) -> Result[Positive[i64], RangeError]:
    Positive.try_from(value)

def main() -> Result[(), IoError | RangeError | OverflowError[i64]]:
    size: Positive[i64] = 3
    limit: NonNegative[i64] = 0
    print(size + 2, size * 2, size - size, -size, limit)?
    stride = NonZero.from(size)
    print(list(range(0, 8, stride)).unwrap())?
    print(NonNegative.from(configured(4)?))?
    print(configured(0).is_err())?
    Ok(())
```
```output
5 6 0 -3 0
[0, 3, 6]
4
True
```

`+`, `*`, `+=` and `*=` preserve the domain; subtraction and unary `-`
return `T`, and unary `+` preserves it. Overflow returns `Err` by default
and violates the precondition of [unchecked blocks](#unchecked-blocks), so the
domain cannot be violated by wrapping. Comparisons accept the same domain type or a literal in its domain.
Other operators between domain values, including division, modulo, bitwise
operations and shifts, require `.get()`.

A plain `T` dividend accepts a `Positive[T]` divisor directly with `//`, `%`,
`//=` and `%=`. The result is `T`. These forms omit both the zero check and
the signed `MIN // -1` check, since a positive divisor can be neither zero
nor `-1`. They contribute no failures inside a `checked:` block. A
`NonNegative[T]` divisor still needs `.get()` or explicit conversion to a
nonzero domain, since zero is valid for it.

`NonZero.from(positive)` and `NonNegative.from(positive)` explicitly widen a
`Positive[T]`; they cannot fail or allocate. Qualified forms name `T`.
Conversion from a `NonNegative` to a `Positive` or `NonZero` uses
`try_from(value.get())`, since it may be zero.

Both domains have `T`'s representation, copy without allocation, print and
format as the integer, and work as dictionary keys and set elements. `len()`
returns `i64`; convert a computed length explicitly when a domain is needed.

## Domain types and foreign code

`NonZero[T]`, `Positive[T]`, `NonNegative[T]` and
[`Bounded[T, lo, hi]`](bounded.md) have no C ABI. Generated code omits zero,
sign and overflow checks for their values, and the compiler cannot check what
foreign code supplies. An `extern def` or `export def` signature that names
one is a compile-time error. This covers arguments, results, `&` and `&mut`
borrows, `Option` and `Result` payloads, strided lists, byte views, the raw
`load` and `store` intrinsics, calls through a native address, aliases of a
domain type, and a [quantity](quantities.md) stored as one. The rule is the
same in both directions and has no trusted override.

Declare the underlying integer instead. Convert a value received from foreign
code with `try_from`, and pass `.get()` to it:

```text
extern def raw_block_size() -> i64 = "device_block_size"

pub def block_size() -> Result[Positive[i64], RangeError]:
    Positive.try_from(raw_block_size())
```

```plenty-error
export def chunks(total: i64, size: NonZero[i64]) -> i64 = "split_chunks":
    total // size

def main() -> ():
    pass
```
```error
`NonZero[i64]` has no C ABI: foreign code is unchecked and could supply a value outside the domain; declare `i64` and convert a received value with `try_from`, or pass `.get()` to foreign code
```

A nongeneric class with domain-typed fields can still cross as an
[owned export handle](../../facilities/04-interop/owned-exports.md): the
handle is opaque, and only Plenty code constructs the object behind it.
Domain types also have no serialization hooks, so `@serial` decoding cannot
construct one, and `Atomic[T]` and the byte-conversion methods do not accept
them.
