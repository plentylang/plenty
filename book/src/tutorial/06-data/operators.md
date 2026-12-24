# Give arithmetic meaning to your types

Use arithmetic operators when their meaning is natural for your type. A method
named `__add__` defines `+`, and `__neg__` defines unary `-`. These are statically
compiled calls, so using the operator does not introduce runtime method lookup.

The distance wrappers here demonstrate hook and forwarding mechanics. For physical
calculations, use [quantities](../09-generics/dimensions.md): they also check the
dimensions of products and quotients, which these wrappers do not.

```plenty
class Distance:
    metres: i64

    def __add__(self, other: &Distance) -> Result[Distance, OverflowError[i64]]:
        Ok(Distance(self.metres + other.metres))

    def __neg__(self) -> Result[Distance, OverflowError[i64]]:
        Ok(Distance(-self.metres))

    def __mul__(self, scale: i64) -> Result[Distance, OverflowError[i64]]:
        Ok(Distance(self.metres * scale))

    def __rmul__(self, scale: i64) -> Result[Distance, OverflowError[i64]]:
        self * scale

    def add(self: &mut Distance, other: &Distance) -> Result[(), OverflowError[i64]]:
        self.metres += other.metres
        Ok(())

def main() -> Result[(), IoError | OverflowError[i64]]:
    mut walk = Distance(10)
    extra = Distance(5)
    print((walk + extra)?, (-extra)?, (3 * extra)?)?
    walk.add(&extra)?
    print(walk, extra)?
    Ok(())
```
```output
Distance(metres=15) Distance(metres=-5) Distance(metres=15)
Distance(metres=15) Distance(metres=5)
```

The ordinary hooks borrow their operands, so `extra` stays usable. The reflected
hook `__rmul__` handles a distance on the right of `3 * extra`. The named `add`
method takes exclusive access and updates `walk` in place. Its integer addition
can fail, so it returns a `Result`; the binding must be mutable.

Integer hooks declare overflow just like ordinary functions. A hook can also
report a domain error; here the extra check prevents negative combined stock:

```plenty
class Stock:
    amount: i64

    def __add__(self, other: &Stock) -> Result[Stock, str | OverflowError[i64]]:
        total = self.amount + other.amount
        if total < 0:
            return Err("negative stock")
        Ok(Stock(total))

def main() -> Result[(), IoError | str | OverflowError[i64]]:
    a = Stock(5)
    b = Stock(3)
    combined = (a + b)?
    print(combined.amount)?
    Ok(())
```
```output
8
```

Parenthesize the operation before `?`. Allocation errors follow the same pattern.
For a fallible update, write `value = (value + other)?` or call a named method;
`+=` requires a unit-returning in-place hook. For large data, a named method that
writes into reusable output storage can avoid intermediate allocations.

A class that only gives a distinct name to one value can forward its field's
operators instead of defining a hook for each. Annotate it `@newtype`:

```plenty
@newtype
class Metres:
    value: i64

@newtype
class Seconds:
    value: i64

def main() -> Result[(), IoError | OverflowError[i64]]:
    run = Metres(400)
    mut total = run + run
    total += Metres(100)
    print(total, total > run)?
    lap = Seconds(70)
    print(lap * Seconds(2))?
    Ok(())
```
```output
Metres(value=900) True
Seconds(value=140)
```

`run + run` adds the two `value` fields and wraps the sum back in `Metres`, and
comparisons such as `>` return `bool`. Typing stays nominal: `run + lap` and
`run + 100` are compile errors, which keeps metres and seconds apart. An
explicit hook takes over for the operand type it accepts. For example, a count
can support adding a plain integer and still forward addition between counts:

```plenty
@newtype
class Count:
    value: i64

    def __add__(self, extra: i64) -> Result[Count, OverflowError[i64]]:
        Ok(Count(self.value + extra))

def main() -> Result[(), IoError | OverflowError[i64]]:
    count = Count(2)
    print((count + 3)?, count + Count(3))?
    Ok(())
```
```output
Count(value=5) Count(value=5)
```

Here the author chose `Count` as the mixed addition's success type. A second
`__add__` taking `&Count` could give same-type addition its own implementation.
Add `@copy` separately if the wrapper should copy on assignment.

## Give a type an order

`==` compares fields automatically, but `<` needs to know which field matters.
Define `__cmp__`, which compares two values once and answers `Order.Less`,
`Order.Equal` or `Order.Greater`:

```plenty
class Version:
    major: i64
    minor: i64

    def __cmp__(self, other: &Version) -> Order:
        self.major.compare(&other.major).then(self.minor.compare(&other.minor))

def main() -> Result[(), AllocError | IoError]:
    print(Version(1, 9) < Version(2, 0))?
    mut versions = [Version(2, 0), Version(1, 10), Version(1, 9)]?
    versions.sort()
    for version in &versions:
        print(version.major, version.minor)?
    Ok(())
```
```output
True
1 9
1 10
2 0
```

Numbers and strings have `compare` built in. `then` uses its argument only to
break a tie, so minor versions matter when the major versions are equal. To
order a field from high to low, call `.reverse()` on its comparison.

This one method supplies `<`, `<=`, `>`, `>=`, `==` and `!=`, so they cannot
disagree. `==` then means "`__cmp__` says equal": include every field that
should distinguish two values. A type with `__cmp__` cannot be a dictionary key
or set element.

Python special methods that Plenty never calls, such as `__eq__`, `__hash__`, `__str__` and `__len__`, are
compile errors rather than silently ignored; see
[equality, ordering and hashing](../../design/language/04-expressions/operators.md#equality-ordering-and-hashing)
and [reserved method names](../../design/language/04-expressions/operators.md#reserved-method-names).
For supported hooks, exact signatures, and resolution rules, see
[user-defined operators](../../design/language/04-expressions/operators.md).

## Pass a wrapper to an existing function

A wrapper can also work with a function that already accepts its field type.
Opt in when that conversion is part of the type's public interface:

```plenty
@newtype
@coerce
class Label:
    text: str

def show(text: &str) -> Result[(), IoError]:
    print(text)

def main() -> Result[(), IoError]:
    label = Label("east")
    show(label)?
    show(label)?
    Ok(())
```
```output
east
east
```

The parameter of `show` borrows the string, so `label` is available for both
calls. Code outside the defining module can use the same conversion when the
field is private. See [newtype argument coercion](../../design/language/03-types/classes.md#newtype-argument-coercion)
for owned arguments and temporary wrappers.
