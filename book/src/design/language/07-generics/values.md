# Value generic parameters

Functions, classes, enums and methods can specialize on compile-time integers
and booleans as well as types. Write `const` before a value parameter:

```plenty
def selected[const Enabled: bool](value: i64) -> i64:
    if Enabled:
        return value
    0

def main() -> Result[(), IoError]:
    print(selected[True](7), selected[False](7))?
    Ok(())
```
```output
7 0
```

A value parameter's declared type is one of `i8`, `i16`, `i32`, `i64`, `u8`,
`u16`, `u32`, `u64` or `bool`. It may instead name a **preceding** type parameter
constrained by `IntType`, as in `[T: IntType, const lo: T, const hi: T]`.
This dependent form keeps a bound's width and signedness identical to `T`.
Aliases in the const parameter's own type annotation are not supported.
Protocols and their requirement parameters do not accept const parameters.

## Arguments and identity

Each value argument is an integer or boolean literal, an optionally negated
integer literal, a module constant (including an imported public constant), or
a bare value parameter being forwarded. Unsuffixed literals take the parameter's
declared type; suffixed literals and constants must match it exactly. There is
no widening. Floating-point values, strings, calls, numeric type constants such
as `i64.MAX`, and expressions such as `N + 1` are not value arguments. A module
constant may name a value computed by a supported constant initializer.

```plenty
const maximum: i64 = 4 * 4
class Tag[const N: i64]:
    def number(self) -> i64:
        N

def number[const N: i64](value: &Tag[N]) -> i64:
    value.number()

def main() -> Result[(), IoError]:
    tag: Tag[16] = Tag[maximum]()
    print(number(&tag))?
    Ok(())
```
```output
16
```

Instance identity compares resolved values, so `Tag[maximum]` and `Tag[16]`
are the same type. Different values remain different nominal types even when
no field uses the parameter. Aliases can name complete instances. Values add
no runtime fields and do not change copying, borrowing or cleanup rules.
A value argument cannot appear where a type argument is required.

## Bodies and inference

Within a specialized body, a const parameter is an immutable value of its
declared type. Reads become typed literals. Ordinary arithmetic on it uses the
usual [arithmetic contracts](../03-types/numbers.md#checked-blocks); const
parameters do not make a function a compile-time evaluator. A local binding
cannot reuse a generic parameter's name.

Structural inference learns values from nominal arguments: `Tag[N]` matched
against `Tag[16]` supplies `N = 16`. Repeated evidence must agree. An ordinary
integer argument's runtime value supplies no evidence, and an output-only
parameter needs an explicit argument unless an
[expected result](inference.md#expected-results) names it. As with type parameters, supply all
arguments explicitly or infer all of them. Methods supply only their own
parameters; the receiver already fixes its class or enum arguments.

Each distinct argument combination uses the existing specialization cache and
[instance limits](../../toolchain/02-architecture/emission.md). Value argument
expressions cannot grow recursively because bracket arithmetic is rejected.

## Per-instance static assertions

Leading `assert CONDITION` or `assert CONDITION, MESSAGE` clauses are accepted
at the start of class, enum, function and method bodies (after an optional
docstring in a function or method). They follow the same constant-expression
rules as [module-scope static assertions](../02-source/modules.md#static-assertions):

```plenty
class Ring[T, const N: i64]:
    assert N > 0, "Ring needs a positive capacity"
    items: array[Option[T], N]

def best_window[const N: i64, const W: i64](xs: &array[i64, N]) -> i64:
    assert 0 < W and W <= N, "window must fit the array"
    W

def main() -> Result[(), IoError]:
    ring = Ring[i64, 4](array[Option[i64], 4].filled(Nothing))
    xs: array[i64, 4] = [1, 2, 3, 4]
    print(len(ring.items), best_window[4, 2](&xs))?
    Ok(())
```
```output
4 2
```

- **Position.** Assertions must come before any field, variant, method or
  ordinary statement. Elsewhere in a function body, `assert` remains an
  ordinary name, as does a call such as `assert(x)` or an assignment
  `assert = 1`.
- **Operands.** Conditions and messages may use only constants and value
  parameters in scope—no locals, function parameters, fields, calls or type
  parameters. Invalid operands are rejected once at declaration.
- **When they run.** Generic assertions run once per instantiation after
  substitution, including for types named only in a field, alias, binding or
  signature with no method called. Assertions on nongeneric declarations run
  once at compile time.
- **Diagnostics.** A failed generic assertion is reported at the use that
  required the instantiation, with a note pointing to the assertion:

```plenty-error
class Ring[T, const N: i64]:
    assert N > 0, "Ring needs a positive capacity"
    items: array[Option[T], N]

def main() -> ():
    x: Option[Ring[i64, 0]] = Nothing
```
```error
cannot instantiate `Ring[i64, 0]`: static assertion failed: Ring needs a positive capacity
```

Built-in consumers are [`Bounded[T, lo, hi]`](../03-types/bounded.md) and
[fixed inline arrays](../03-types/arrays.md) (`array[T, N]`). Derived sizes in
signatures remain deferred; [B83](../../../backlog.md) tracks remaining
value-generic extensions.
