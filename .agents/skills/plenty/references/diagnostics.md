# Common diagnostics

Each entry shows a Python habit, the compiler's message, and the fix. Messages
start with `error: FILE:LINE:COLUMN:`.

| Message (prefix) | Cause | Fix |
|---|---|---|
| `executable statements are not allowed at module scope` | Code outside a function | Move it into `main` |
| `cannot implicitly discard a Result` | `print(x)` or another fallible call used as a statement | `print(x)?`, `match`, or `drop(result)` |
| `print cannot print a Result directly` | Printing an unhandled collection literal, string concatenation, or unpropagated f-string | Add `?`: `xs = [1]?`, `(a + b)?`, or `print(f"...")?` (direct f-strings in `print(...)` share the outer `?`) |
| `` `?` operand error E cannot propagate as F `` | The function's error type lacks the operand's error | Add it to the union: `Result[(), AllocError \| IoError]` |
| `` `?` on an Option cannot propagate from a function returning Result `` | `?` on an `Option` in a `Result` function | `.ok_or(error)?` |
| `` immutable binding: `x` is immutable `` | Reassigning a plain binding | Declare `mut x = ...` |
| `` `lambda` is not supported `` | Python lambdas | `def(x: i64) -> Result[i64, OverflowError[i64]]: Ok(x + 1)` |
| `arithmetic can fail with OverflowError[i64]` | Integer arithmetic lacks a declared error channel | Declare `Result[T, OverflowError[i64]]` and return `Ok(value)`, or handle a local `checked:` result |
| ``expected `->` `` | Missing result type | Every `def` declares `-> T`; `-> ()` for none |
| `expected bool, got list[i64]` | Truthiness | `len(xs) > 0` |
| `expected i64, got &i64` | Using a borrowed loop item as a value | `*item` |
| `` slice returns Result[list[i64], AllocError]; use `?` `` | A slice without `?` | `xs[1:3]?` |
| ``slice step must be `NonZero[i64]` `` | A computed `i64` step | `xs[::NonZero.try_from(step)?]?` |
| `this parameter takes a slice view` | Passing a non-viewable value to `&[T]`, or passing a bare list to `&mut [T]` | Pass `&xs` / `&xs[a:b]` (or `s.as_bytes()` for `str`) to `&[T]`; pass `&mut xs` / `&mut xs[a:b]` to `&mut [T]` |
| ``cannot borrow shared reference as mutable; bare `self` is read-only`` | Mutating through `self` | `def bump(self: &mut C) -> ():` |
| `mutable reference arguments require explicit &mut borrowing` | Passing `xs` to a `&mut` parameter | `add(&mut xs)` |
| `` use of moved binding `xs` `` | Using a value after moving it | Borrow (`&xs`), or `copy(xs)?` |
| `conflicting borrow` | Mutating while a borrow is still used later | End the borrow before mutating |
| `dictionaries have no indexed assignment` | `d[k] = v` or `d[k] += 1` | `d.insert(k, v)?`; change a value in place through `d.get_mut(k)` |
| `dictionary values cannot be borrowed mutably by index` | `d[k].field = x`, `d[k].append(x)?` | `d.get_mut(k)` for one key; `for v in (&mut d).values():` for every value |
| `` dictionaries have no `values_mut` `` | Rust-style `values_mut()`, `items_mut()`, `iter_mut()` | `for v in (&mut d).values():` or `for k, v in (&mut d).items():` |
| ``cannot borrow shared reference as mutable; `values()` and `items()` lend shared values`` | Mutating through `for v in d.values():` | Borrow exclusively: `(&mut d).values()` |
| `` `from` imports declarations, and `pkg.sub` is a module `` | Python's `from pkg import sub` for a module | `import pkg.sub` or `import pkg.sub as sub` |
| `` `pkg.sub` is a module, not a declaration `` | A module used as a value | Name one of its members: `pkg.sub.f()` |
| `expected Result[...], got ()` at the end of `main` | Missing final value | End with `Ok(())` |
| `unreachable statement after a loop with no exit to the following statement` | A fallback result after a diverging `while` loop (`while True:` or irrefutable pattern with no `break`) | Delete it: the loop ends the function |

## Examples

```plenty-error
def increment(value: i64) -> i64:
    value + 1

def main() -> ():
    return
```
```error
arithmetic can fail with OverflowError[i64], which is not included in this function's return type i64
```

```plenty-error
def main() -> Result[(), IoError]:
    xs = [1, 2]?
    print(xs)?
    Ok(())
```
```error
`?` operand error AllocError cannot propagate as IoError; a collection literal fails with AllocError
```

```plenty-error
def first(xs: &list[i64]) -> Result[i64, ParseError]:
    value = xs.get(0)?
    Ok(value)

def main() -> ():
    return
```
```error
`?` on an Option cannot propagate from a function returning Result; convert absence to an error with `.ok_or(error)?`
```

```plenty-error
def total(xs: &list[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for x in xs:
        sum += x
    Ok(sum)

def main() -> ():
    return
```
```error
expected i64, got &i64
```

```plenty-error
class Counter:
    hits: i64

    def bump(self) -> Result[(), OverflowError[i64]]:
        self.hits += 1
        Ok(())

def main() -> ():
    return
```
```error
declare `self: &mut Counter` to mutate the receiver
```

```plenty-error
def add(xs: &mut list[i64]) -> Result[(), AllocError]:
    xs.append(1)?
    Ok(())

def main() -> Result[(), AllocError]:
    mut xs = [1]?
    add(xs)?
    Ok(())
```
```error
mutable reference arguments require explicit &mut borrowing
```

```plenty-error
def main() -> Result[(), AllocError | IoError]:
    numbers = [1, 2]?
    moved = numbers
    print(numbers)?
    Ok(())
```
```error
use of moved binding `numbers`
```

```plenty-error
def main() -> Result[(), AllocError | IoError]:
    mut numbers = [1, 2]?
    view = &numbers
    numbers.append(3)?
    print(view)?
    Ok(())
```
```error
conflicting borrow
```
