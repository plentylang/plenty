# Tuples

`(a, b)` creates a tuple; `(value,)` creates a one-component tuple. Parentheses
without a comma group an expression, and empty `()` is unit. Annotations accept
`tuple[A, B]` or `(A, B)`. A one-component type requires `(A,)` or `tuple[A]`;
`(A)` groups the type `A`, just as parentheses group an expression.

Tuples are structural products with fixed component types. Construction allocates nothing;
component expressions retain their own allocation and error contracts. Tuples
containing owned components move, while copyable tuples copy their components.
Resolved owned closures can be stored; references and generators cannot.

A `mut` tuple binding permits mutable component borrows regardless of whether
its components are copyable. A copied tuple has independent inline storage;
changing the original does not change the copy. Components can be changed
through `&mut pair[0]` or a mutable payload match. Direct indexed assignment
(`pair[0] = value`) remains unsupported; assign through the reference instead.

`pair[0]` selects a component. Indices must be integer literals. A negative
literal counts from the end, as in Python: for a tuple of length `n`, `pair[-k]`
is `pair[n - k]`, and `pair[-0]` is `pair[0]`. The same resolved component is
borrowed by `&pair[-1]` and `&mut pair[-1]`. An index outside `-n` to `n - 1`
is a compile error that states the tuple's length. Owned components may be observed or explicitly copied; moving
them out requires whole-tuple unpacking:

```plenty fragment
number, text = (42, "cm")
number, text = 42, "cm"
```

Recursive unpacking transfers each selected component; `_` destroys a discarded component.
The parentheses are optional on the right of an unpacking statement, and targets
may also be fields and collection elements: see
[assignment to several targets](../04-expressions/assignment.md#several-targets).

Unpacking a tuple reference borrows the components in place instead. With
`p: &(i64, str)`, `n, s = p` binds `n = &p[0]` and `s = &p[1]`; with a
`&mut` reference, or `n, s = &mut pair`, each name is a `&mut` reference to its
component, and `_` skips one. The names are new immutable bindings: they cannot
reuse existing names or be declared `mut`. `for n, s in &pairs` unpacks each
element the same way, as described under
[iterable values](../09-iteration/01-iterables.md).

```plenty
def bump(p: &mut (i64, str)) -> Result[(), OverflowError[i64]]:
    n, _ = p
    *n += 1
    Ok(())

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut pair = (1, "one")
    bump(&mut pair)?
    n, s = &pair
    print(*n, s)?
    Ok(())
```

```output
2 one
```

A [slice](../04-expressions/slices.md) with integer-literal bounds and step
selects components at compile time: `(1, "two", 3.0)[1:]` has type
`(str, f64)`, and `pair[::-1]` reverses a pair. It allocates nothing, so it
returns no `Result` and takes no `?`. Slices of affine components are rejected
for now.

Nested tuple targets mirror the value's shape: `((x, y), label) = value`.
Parentheses without a comma group a target; `(x,)` requires one component.
The same shapes work for owned and borrowed loop elements, comprehension
bindings and generator-expression bindings. Borrowing a nested
tuple keeps component-precise loans, so sibling components remain independent.
Starred unpacking is unsupported. A unit component binds a unit value like
any other component.

An owned list also supports unpacking with an exact runtime length check at
each list position in a nested target; tuple positions use their statically known
arity. See [collection rules](../../facilities/01-builtins/collections.md).
Tuples of integers, `bool`, strings, and nested tuples of those types are
copyable dictionary keys and set members. Hashing and equality use their
contents, with no formatting or string-key encoding.

Tuples whose components are integers, floats, strings, types that define
[`__cmp__`](../04-expressions/operators.md#equality-ordering-and-hashing), or
recursively orderable tuples support `<`, `<=`, `>`, and `>=`. Both operands must have exactly the same
type. They compare lexicographically: the first component pair that is not equal
decides, using that component's own comparison. Comparison allocates nothing,
works through references and in generic functions, and observes both operands.
Booleans, unit, collections, and classes and enums without `__cmp__` are not
orderable fields.

Float components keep their [IEEE comparisons](numbers.md), as Rust's tuple
comparison does, so wrapping a value in a tuple never changes a result. Signed
zeros are equal: `(-0.0,) < (0.0,)` is false and `(-0.0,) == (0.0,)` is true. A
NaN component reached before a deciding component leaves the tuples unordered,
and every ordered relation is false: `(nan, 0) < (nan, 1)` is false, while
`(0, nan) < (1, nan)` is true because the first component decides. Structural
`==` and `!=` compare components with `==`, so a tuple containing NaN is not
equal to itself.

```plenty
def main() -> Result[(), IoError]:
    nan = f64.NAN
    print((nan,) <= (nan,), (nan, 0) < (nan, 1), (0, nan) < (1, nan))?
    print((-0.0,) < (0.0,), (-0.0,) == (0.0,), (1, 2.5) < (1, 3.0))?
    Ok(())
```
```output
False False True
False True True
```

Sorting is the explicit total order. [`sort()`](../../facilities/01-builtins/lists.md#reordering-and-extending),
`sorted`, `sort_by_key` and their stable forms must place every value, so
negative zero precedes positive zero and all NaNs compare equal and follow every
number. The operators and the sort disagree where a signed zero or a NaN
decides. A NaN makes a sorted pair unordered. A signed zero can reverse one:
sorting `[(0.0, 0), (-0.0, 9)]` gives `[(-0.0, 9), (0.0, 0)]`, yet `>` sees
equal zeros, compares `9` with `0` and reports the first element greater.
[`std.math`](../../stdlib/math.md) `min`, `max`, `min_all` and `max_all` use
the sort's order for tuples, so they agree with `sorted`. A component with
`__cmp__` always gives one of three answers, so the operators and the sort treat
it alike.

Distinct components of a named tuple can be borrowed independently. Reads of
one component can continue while another is exclusively borrowed; whole-tuple
access overlaps all components. See [borrowing](../05-ownership/index.md) for
projection and collection-element loan rules.
