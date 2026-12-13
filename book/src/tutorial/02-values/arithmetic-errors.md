# Recover from arithmetic errors

Integer arithmetic failures are recoverable by default:

| Operation | Possible error types |
| --- | --- |
| `+`, `-`, `*`, unary `-`, integer `pow` | `OverflowError[T]` (field `wrapped` holds the wrapped bits) |
| `//`, `%` | `ZeroDivisionError`, plus `OverflowError[T]` for signed `T.MIN // -1` |
| `<<`, `>>` | `ShiftCountError[T]` (field `count` holds the rejected count) |

Unlike functions that return `Result`, arithmetic operators produce plain
numbers on success and return `Err` automatically from the enclosing function
on failure — no `?` is needed around each operator. Declare the possible
errors in the function's `Result` return type and return `Ok(...)` on success:

```plenty
def average(total: u8, count: u8) -> Result[
    u8, OverflowError[u8] | ZeroDivisionError
]:
    rounded = total + count // 2
    Ok(rounded // count)

def main() -> Result[
    (), OverflowError[u8] | ZeroDivisionError | IoError
]:
    print(average(200, 4)?)?
    print(average(250, 20).is_err())?
    print(average(250, 0).is_err())?
    Ok(())
```

```output
50
True
True
```

Unsigned `//` cannot overflow, so `average` needs only `OverflowError[u8]` (for
`+`) and `ZeroDivisionError` (for `//`). Regular calls such as `u8.try_from`
and `average` return `Result` explicitly and still use `?` or `match`. See the
[arithmetic contract rationale](../../design/language/03-types/numbers.md#function-arithmetic-contracts)
and [Keep several error types](../03-absence/anonymous-sums.md).

## Shift counts

A shift count must be nonnegative and smaller than the operand's bit width. An
invalid literal count (such as `bits << 8` on a `u8`) is a compile error; a
variable count can fail with `ShiftCountError[T]`:

```plenty
def high_bits(value: u8, count: u8) -> Result[u8, ShiftCountError[u8]]:
    Ok(value >> count)

def show(value: u8, count: u8) -> Result[(), IoError]:
    match high_bits(value, count):
        case Ok(bits):
            print(bits)?
        case Err(ShiftCountError(rejected)):
            print("invalid shift count", rejected)?
    Ok(())

def main() -> Result[(), IoError]:
    show(200u8, 4u8)?
    show(200u8, 8u8)?
    Ok(())
```

```output
12
invalid shift count 8
```

Masking a shift count below the bit width (such as `value >> (count & 7u8)`)
proves the count is in range and adds no error; see
[Proved ranges and nonzero divisors](infallible-arithmetic.md).

## Local recovery with `checked:`

To handle arithmetic failures inside a function without adding them to its
return type, wrap the calculation in a `checked:` block. The block produces a
`Result` whose `Ok` value is its final expression (no explicit `Ok(...)` needed):

```plenty
def increment_or_zero(value: i64) -> i64:
    result = checked:
        value + 1
    match result:
        case Ok(incremented):
            incremented
        case Err(_):
            0

def main() -> Result[(), IoError]:
    print(increment_or_zero(4), increment_or_zero(i64.MAX))?
    Ok(())
```

```output
5 0
```

Calls inside `checked:` keep their own declared signatures and still require
explicit `Result` handling. A `checked:` block also keeps its error type even
when range analysis proves the arithmetic cannot fail, so matching on its
result stays valid.

## Deliberate termination with `unchecked:`

Use `unchecked:` only when you can prove the arithmetic cannot fail and a
violation should terminate the process. It yields a plain value rather than a
`Result`, never wraps silently, and never changes the contract of called
functions or closures. Keep `unchecked:` blocks small and do not use them on
untrusted input. See
[unchecked blocks](../../design/language/03-types/numbers.md#unchecked-blocks).
