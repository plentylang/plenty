# Type aliases

```plenty fragment
type Count = i32

def increment(value: Count) -> Count:
    value + Count(1)
```

`type Name = Type` gives a supported type or another alias a transparent name.
Module aliases are visible throughout the module and may refer forward.
Inside a function, an alias is visible after its declaration until the end of
its block, including nested blocks. Its target may use earlier local aliases,
[imports](../02-source/modules.md) and enclosing type parameters.

```plenty
def identity[T](value: T) -> T:
    type Item = T
    result: Item = value
    result

def main() -> Result[(), IoError]:
    print(identity(42))?
    Ok(())
```
```output
42
```

Aliases take no type parameters of their own. Unknown targets, cycles,
duplicates and conflicts with visible declarations or built-ins are errors.

An alias adds no nominal identity, validation, or runtime wrapper. Two aliases
for `i32` are interchangeable with each other and `i32`. Existing storage and
visibility restrictions apply through aliases.

Aliases work in signatures and local annotations. Numeric aliases support their
target's cast syntax and conversion semantics. Boolean, string, and unit aliases
add no constructors or conversions.

Aliases do not change literal defaults or introduce suffixes: `x: Count = 42`
uses the annotation as context, while `42Count` is invalid. A local expression
name may shadow `Count` without changing its meaning in a type annotation.
