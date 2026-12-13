# Calculate with numbers

Arithmetic requires matching types. Combine different integer widths only after
converting explicitly:

```plenty-error
def main() -> Result[(), IoError]:
    small = 7u8
    print(small + 1i64)?
    Ok(())
```

```error
cannot combine u8 with i64; convert with `i64(small)`
```

Choose a matching literal or convert the value:

```plenty
def main() -> Result[(), IoError]:
    small = 7u8
    print(small + 1u8)?
    print(i64(small) + 1)?
    Ok(())
```

```output
8
8
```

Neither sum can overflow, because `small` is bound once to `7`, so `main` needs
no arithmetic error; see [proved ranges](infallible-arithmetic.md).

## Conversions

`i64(small)` always succeeds because every `u8` fits in `i64`. When the target
may not hold the source value, choose between three forms:

| Form | Out-of-range behavior | Use when |
| --- | --- | --- |
| `u8.try_from(wide)` | Returns `Err(RangeError.OutOfRange)` | The value comes from input or calculation |
| `u8(wide)` | Compile error for literals; traps at runtime | You have already proved the value fits |
| `u8.wrapping_from(wide)` | Keeps the low bits (never fails) | Bit-level truncation is intended |

```plenty
def main() -> Result[(), RangeError | IoError | OverflowError[u8]]:
    wide = 200
    small = u8.try_from(wide)?
    print(small + 1u8)?
    Ok(())
```

```output
201
```

`?` unwraps `Ok` or returns `Err` to the caller (see
[Absence and failure](../03-absence/index.md)). Because `small` comes from a
conversion, it can be any `u8`, so `small + 1u8` requires `OverflowError[u8]`.
`RangeError` has only `OutOfRange`; parsing text uses `ParseError` instead.

Out-of-range literal casts are rejected at compile time:

```plenty-error
def main() -> ():
    small = u8(300)
```

```error
300 is out of range for u8; u8.wrapping_from keeps the low bits
```

At runtime, an out-of-range cast such as `u8(wide)`, `u64(-1)`, or `i8(200u8)`
stops the program with `error: integer cast out of range`. Use `wrapping_from`
when discarding high bits is intentional:

```plenty
def main() -> Result[(), IoError]:
    wide = 300
    negative = -1
    print(u8.wrapping_from(wide))?
    print(u64.wrapping_from(negative))?
    print(i8.wrapping_from(200u8))?
    Ok(())
```

```output
44
18446744073709551615
-56
```

## Arithmetic, bitwise, and power operators

`+`, `-`, and `*` follow standard precedence. `//` divides integers and rounds
toward negative infinity; `/` is for floats. Unary minus requires a signed
integer or float — even for `-0` on an unsigned type:

```plenty-error
def main() -> Result[(), IoError]:
    small = 7u8
    print(-small)?
    Ok(())
```

```error
unary minus is not defined for unsigned type u8
```

```plenty
def main() -> Result[(), IoError]:
    print(1 + 2 * 3)?
    print((1 + 2) * 3)?
    print(-7 // 3)?
    Ok(())
```

```output
7
9
-3
```

Integers support bitwise operators (`&`, `|`, `^`, `~`), shifts (`<<`, `>>`),
wrapping arithmetic (`wrapping_add`, `wrapping_sub`, `wrapping_mul`), and
bit rotations (`rotate_left`, `rotate_right`). Signed right shifts preserve
the sign; unsigned right shifts fill with zero; left shifts discard high bits.
Rotations wrap bits around the ends and never fail.

```plenty
def main() -> Result[(), IoError]:
    bits = 5u8
    print(bits & 3, bits | 2, bits ^ 3, ~bits)?
    print(bits << 1, bits >> 1)?
    print(255u8.wrapping_add(1), 0u8.wrapping_sub(1), 128u8.wrapping_mul(2))?
    rot = 129u8
    print(rot.rotate_left(1), rot.rotate_right(1), rot.rotate_left(8))?
    Ok(())
```

```output
1 7 6 250
10 2
0 255 0
3 192 129
```

Use `pow` for exponentiation (there is no `**` operator); parenthesize a
literal receiver such as `(2).pow(10)`. Each integer type defines `MIN` and
`MAX`. A negative integer exponent traps with `negative integer exponent`;
convert to a float for negative powers.

```plenty
def main() -> Result[(), IoError | OverflowError[i64]]:
    change = -7
    small = 200u8
    print(change.pow(2), (2).pow(10))?
    print(u8.MAX - small, i64.MIN)?
    Ok(())
```

```output
49 1024
55 -9223372036854775808
```

Integer arithmetic, division, and shifts fail with typed errors instead of
silently wrapping or trapping. See
[Recover from arithmetic errors](arithmetic-errors.md) to handle or propagate
them, and [Proved ranges and nonzero divisors](infallible-arithmetic.md) for
when the compiler omits those errors automatically.
