# Generic data and methods

```plenty fragment
class Cell[T]:
    value: T

    def read(self) -> T:
        self.value

@copy
enum Choice[T]:
    Value(T)
```

`Cell[u8](7)` constructs a `Cell[u8]` directly using the ordinary class rules.
Class constructor parameters can be inferred from generated field order or an
explicit initializer's signature: `Cell(7u8)` selects `u8`, while `Cell(7)` selects
`i64`.

An expected instance of the class supplies every argument, exactly as an
explicit list would. The expectation comes from an annotation, a parameter, a
field, a return type, or an enclosing constructor such as `Some`, `Shared`, or
`Box`. A fallible constructor matches the success payload of an expected
`Result`, including a `?` operand's. The arguments then take their contextual
types, so `cell: Cell[list[i64]] = Cell([]?)` and
`f(Shared(Mutex([]?))?)` for a `Shared[Mutex[list[i64]]]` parameter need no
explicit list. Any other expectation, such as an anonymous sum, leaves
inference to the arguments, and the value widens as usual. Without an expected
instance, output-only or phantom parameters need explicit arguments. Generic
functions and methods use the same evidence; see
[expected results](inference.md#expected-results).

A constructor's enum qualifier requires explicit arguments:
`Choice[u8].Value(7)` constructs a concrete instance. A
[pattern](../04-expressions/matching.md) takes none, because the matched value
supplies them: `case Choice.Value(value):` matches it. Aliases can name
complete instances. Different arguments produce different nominal identities
even when a parameter is absent from every payload. This includes
[value parameters](values.md): `Tag[3]` and `Tag[4]` are distinct instances.

Bare `self` uses the current concrete class or enum; an explicit mutable receiver is
`self: &mut Cell[T]` or `self: &mut Choice[T]`. A by-value receiver is
`self: Cell[T]` or `self: Choice[T]` (the current-owner spellings `Cell` and
`Choice` also infer their declared parameters). Ordinary methods may declare their own parameters and
integer, protocol, or callable constraints. Data parameters are already fixed
by the receiver; method parameters cannot shadow them. Lifecycle methods cannot
add parameters.

Explicit method calls use `receiver.method[Types](arguments)`. Supply every method
parameter without repeating data parameters. Inferred method arguments follow
ordinary [inference](inference.md). Methods with their own type parameters
accept named arguments and omitted defaults on generic classes and enums.
Fields and temporary owned receivers support
generic method calls; returned references retain their ordinary named-receiver
and lifetime restrictions. Brackets beginning with a local binding index a
callable field instead, as in `table.callbacks[index](argument)`.

Data parameters accept `IntType`, `FloatType`, `CopyType`, `KeyType`,
[`ZeroTest`](index.md#zerotest), `Callable`, and `OnceCallable` constraints;
protocol bounds on data are unsupported. Callable signatures may mention other
data parameters and contribute constructor inference evidence. Explicit instances
and aliases are checked too; unused declaration bounds still require valid
signature shapes.

Data type arguments can be [unit](../03-types/index.md) but not references or generators. Resolved owned
closures can be arguments; see [stored callables](../06-functions/index.md).
Generic fields, construction, moves, and destruction keep their ordinary data
semantics, including [recursive storage](../03-types/recursive-data.md).

Public instances must expose public concrete arguments, including phantom
parameters and types named only in callback constraints. Declaration and member
visibility apply normally. A generic method does not currently satisfy a
protocol's monomorphic method requirement.
