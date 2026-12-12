# Structural protocols

```plenty fragment
protocol Readable[T]:
    def read(self) -> T:
        pass

def read[T, R: Readable[T]](source: &R) -> T:
    source.read()
```

A protocol declares required ordinary method signatures with `pass` bodies.
A bound accepts a class or enum whose accessible inherent methods match every requirement,
even requirements unused by the generic body. Receiver borrowing, arity,
parameter types, and return type must match exactly; parameter names may differ.
There is no inheritance, registration, or import-driven method activation.

Bare `self` means a shared receiver. An owned requirement uses `self: Readable[T]`
or `self: Readable`; its implementation must also take its receiver by value.
Owned, shared and mutable receivers are distinct requirements. Mutable requirements use
`self: &mut Readable[T]` or `self: &mut Readable`. Within requirements the protocol's
own name denotes the implementing type, including in returned references.

Protocol arguments substitute into all requirements. Once an input determines
the implementing type, its accessible concrete signatures supply inference
evidence for other parameters, including nested types and returns. Evidence must
agree with ordinary arguments and callable constraints. A method type that no
arguments can fit, such as `-> ()` for `-> Result[(), E]`, does not satisfy the
protocol. For a concrete implementation, a protocol parameter absent from every
requirement still needs explicit arguments. A `Box[P[Args...]]` supplies its
fixed arguments directly. Inference follows known signatures without searching for a
type or implementation.

Visibility is checked from the bound's defining module before method signatures
supply evidence. Public contracts cannot expose private protocols, requirement
types, or concrete arguments. Importing a protocol adds no methods to a type.

A requirement may declare its own type parameters, each unconstrained or
constrained by one protocol. An implementation then declares a generic method
with as many parameters, the same constraints, and the same signature once its
parameter names are replaced by the requirement's; the names may differ.
Calls through the bound instantiate the implementation for each argument type:

```plenty
protocol Sized:
    def size(self) -> i64:
        pass

protocol Sink:
    def put[S: Sized](self: &mut Sink, item: &S) -> Result[i64, OverflowError[i64]]:
        pass

class Crate:
    width: i64

    def size(self) -> i64:
        self.width

@copy
enum Parcel:
    Letter
    Packet(i64)

    def size(self) -> i64:
        match self:
            case Parcel.Letter:
                1
            case Parcel.Packet(width):
                *width

class Total:
    sum: i64

    def put[T: Sized](self: &mut Total, item: &T) -> Result[i64, OverflowError[i64]]:
        self.sum += item.size()
        Ok(self.sum)

def feed[K: Sink, S: Sized](sink: &mut K, item: &S) -> Result[i64, OverflowError[i64]]:
    sink.put(item)

def main() -> Result[(), IoError | OverflowError[i64]]:
    mut total = Total(0)
    feed(&mut total, &Crate(3))?
    feed(&mut total, &Parcel.Letter)?
    print(feed(&mut total, &Parcel.Packet(4))?)?
    Ok(())
```
```output
8
```

`Crate` and `Parcel` both satisfy `Sized`, so `feed` accepts either. Use an
enum to model a sum type, a value that is one of several variants, and a class
to model a product type, a record that holds all of its fields. Either can meet
the same protocol.

A generic method cannot satisfy a requirement without type parameters, and a
non-generic method cannot satisfy one with them.

Protocols constrain class and enum arguments, the built-in `bytes`, lists,
dictionaries, and sets, and an explicit [protocol box](boxed-protocols.md)
exposing the identical protocol. A protocol alone is not a runtime value type.
`bytes` has one method, `len(self) -> i64`; the collections' methods are listed
in [builtin collections](#builtin-collections); other built-in types have none
to offer. Protocol
parameters cannot have their own bounds; protocol arguments can be unit but exclude
references, generators, and closure environments. Fields, inheritance, multiple
bounds, defaults, and lifecycle requirements are unsupported.

Generic bodies are checked per concrete instance. Requirements express the
minimum interface rather than a separately checked abstract body. `IntType`,
`FloatType`, [`CopyType`](index.md#copytype), [`KeyType`](index.md#keytype),
and [`ZeroTest`](index.md#zerotest)
remain separate built-in constraints.

## Builtin collections

A list, dictionary, or set satisfies a protocol when each requirement matches
one of its methods exactly, as for a class. Each method is offered with the
fixed signature below for the concrete collection type, so `list[str]` offers
`append(self: &mut list[str], value: str) -> Result[(), AllocError]`:

| Type | Methods |
|---|---|
| All three | `len(self) -> i64`; `clear(self: &mut C) -> ()`; `reserve(self: &mut C, additional: i64) -> Result[(), AllocError]` |
| `list[T]` | `capacity(self) -> i64`; `append(self: &mut C, value: T)` and `extend(self: &mut C, other: list[T])` both return `Result[(), AllocError]`. [`insert(self: &mut C, index: i64, value: T)`](../../facilities/01-builtins/lists.md#insertion) returns `Result[(), AllocError \| IndexError[T]]`; `pop(self: &mut C) -> Option[T]` and `pop(self: &mut C, index: i64) -> Option[T]`; `reverse(self: &mut C) -> ()`; `swap(self: &mut C, i: i64, j: i64) -> ()`; `get(self, index: i64) -> Option[T]` when `T` is copyable |
| `set[T]` | `add(self: &mut C, value: T) -> Result[(), AllocError]`; `insert(self: &mut C, value: T) -> Result[bool, AllocError]`; `discard(self: &mut C, value: &T) -> bool`; `pop(self: &mut C) -> Option[T]`; `update(self: &mut C, other: set[T]) -> Result[(), AllocError]` |
| `dict[K, V]` | `insert(self: &mut C, key: K, value: V) -> Result[(), AllocError]`; `pop(self: &mut C, key: &K) -> Option[V]`; `update(self: &mut C, other: dict[K, V]) -> Result[(), AllocError]`; `get(self, key: &K) -> Option[V]` and `get(self, key: &K, default: V) -> V` when `V` is copyable |

`C` stands for the collection type. A requirement may match either `pop`
overload. Observed arguments (`discard`, `pop(key)`, `get(key)`) are offered
borrowed only. Methods taking callables, reference-returning lookups such as
`get_ref`, searches needing element equality, sorting, views, and set algebra
are not offered. Associated types are determined from these signatures, so a
requirement `append(self: &mut Buffer, value: Item) -> Result[(), Error]` gives
`Item = T` and `Error = AllocError` for `list[T]`:

```plenty
protocol Buffer:
    type Item
    type Error

    def append(self: &mut Buffer, value: Item) -> Result[(), Error]:
        pass

    def len(self) -> i64:
        pass

def fill[B: Buffer](out: &mut B, a: B.Item, b: B.Item) -> Result[i64, B.Error]:
    out.append(a)?
    out.append(b)?
    Ok(out.len())

def main() -> Result[(), AllocError | IoError]:
    mut words: list[str] = []?
    print(fill(&mut words, "a", "b")?)?
    Ok(())
```
```output
2
```

Collections cannot be [boxed](boxed-protocols.md) as protocol objects.

For growing a collection, `std.alloc` declares
[`ListLike[T]`, `SetLike[T]` and `DictLike[K, V]`](../../stdlib/alloc.md#growth-protocols).
The builtin collections satisfy them through the methods above, and the
fixed-capacity and static collections through their own methods, with
`CapacityError` as `Error`.

## Associated types

A protocol can declare a type determined by its required methods. Write
`type Item` in the protocol and use `Item` in its requirements. Within a
generic signature or body, `S.Item` denotes the member of the protocol
bound on `S`.

```plenty fragment
protocol Source:
    type Item: KeyType

    def read(self) -> Option[Item]:
        pass

def read_once[S: Source](source: &S) -> Option[S.Item]:
    source.read()
```

If `read` returns `i64`, the compiler reports that `Source` requires
`Option[Item]`. A return type of `Option[i64]` lets it infer `Item = i64`.

The implementing type's accessible method signatures determine each
associated type. Every requirement must match after substitution, even if the
generic body never calls it. A declaration needs at least one occurrence of
each member in a position that can determine it, such as a return type, a
parameter, or an argument of `Option`. A member inside an anonymous sum or
dimension formula needs another occurrence to determine it. The inferred type
cannot contain references, views, generators, or closure environments.

A bound can require the inferred type to satisfy `IntType`, `FloatType`,
`CopyType`, `KeyType`, or `ZeroTest`. Write `S: Source[Item = i64]` to require an exact
associated type, or `D: Sink[Input = S.Item]` to require agreement with another
projection. Ordinary protocol arguments come first, as in
`S: TaggedSource[str, Item = i64]`. Equalities and a call's expected result
check the type already determined by method signatures. Projection types in
inferred call arguments use the normal default types for literals until the
implementing type is known.

Associated types on a static bound add no runtime storage or dispatch.
Protocols declaring associated types cannot form protocol boxes, forward over
anonymous sums, or declare generic method requirements. A generic method
requirement also cannot use a bound whose protocol declares associated types.
Associated type defaults and explicit class bindings are unsupported.
The [protocol tutorial](../../../tutorial/09-generics/generic-protocols.md#name-a-type-determined-by-a-method)
shows two bounds that share an item type. The [associated-types lesson](../../../tutorial/09-generics/associated-types.md)
shows how to apply projections, bounds, and equalities in small programs.

## Anonymous sums

An [anonymous sum](../03-types/anonymous-sums.md) satisfies a protocol bound
when every normalized member satisfies the protocol and every requirement can
be forwarded. In the generic body, each requirement call matches a shared
borrow of the sum and calls the active member's method once, passing the other
arguments unchanged. Nothing is allocated or erased, and member order and
aliases do not matter:

```plenty
protocol Labelled:
    def label(self) -> str:
        pass

class A:
    pub def label(self) -> str:
        return "a"

@copy
enum B:
    One
    pub def label(self) -> str:
        return "b"

def label[T: Labelled](value: &T) -> str:
    value.label()

def main() -> Result[(), IoError]:
    first: A | B = A()
    second: B | A = B.One
    print(label(&first), label(&second))?
    Ok(())
```
```output
a b
```

A requirement can be forwarded when:

- its receiver is `self` or `self: &P`; a mutable or consuming receiver is
  rejected;
- the implementing type `P` appears only as the receiver, so `-> P`,
  `other: &P` and `Box[P]` are rejected;
- it returns no reference or view into the member;
- each method type parameter appears in a forwarded argument, so the call
  determines it. A bound on such a parameter may name the protocol itself;
  the sum can then satisfy it.

A protocol with type parameters does not forward. The diagnostic names the
first requirement that cannot be forwarded and why. A member missing a
method, or with a mismatched signature, rejects the whole sum regardless of
which member is active. Member methods must be visible both from the
protocol's declaration, where the dispatcher is created, and from the bound.

Only the bound forwards. Within such a body, every value of that sum type
dispatches, not only those typed through the parameter. A direct call such as `second.label()` outside a
body bounded by the protocol is an error, even when every member has the
method and some protocol requires it: match on the sum instead. The one
exception is `sum.format(output)`, which dispatches through
[`std.fmt.Formattable`](../../stdlib/report.md).

## Design history

The [original protocol design](https://github.com/plentylang/completed-proposals/blob/main/protocols-generics-and-context-managers.md)
records the shipped foundation. [Protocol method bodies](../../../proposals/protocol-method-bodies.md)
propose defaults, final methods, and explicit private-hook grants; those
extensions are not implemented. For an existing-language solution, see
[library-owned operations](https://github.com/plentylang/completed-proposals/blob/main/library-owned-operations.md).
The [boxed protocol design](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols.md) records the
research and rationale for implemented [explicit erased owners](boxed-protocols.md).
