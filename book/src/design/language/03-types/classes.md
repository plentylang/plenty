# Classes and construction

A class declares typed fields and associated methods. It has no inheritance,
dynamic attributes, class variables, properties, or runtime method lookup.

```plenty fragment
class Point:
    x: i64
    y: i64

    def squared_length(self) -> Result[i64, OverflowError[i64]]:
        Ok(self.x * self.x + self.y * self.y)
```

Without `__init__`, the generated constructor takes fields in declaration order.
`Point(3, 4)` and `Point.new(3, 4)` return `Point` directly. Construction itself
allocates nothing; arguments and initializer operations retain their own error
contracts. `new` is a reserved class member.

The compiler stores fields in declaration order. In a class record, a `bool`
uses one byte and each integer or float uses its declared width. Padding
aligns each scalar to its width, so grouping small fields can save space.
The [record layout](../../toolchain/02-architecture/values.md#class-field-layout)
is private to Plenty. Use explicit encodings for files and network messages.

A class name without arguments is a [function value](../06-functions/02-function-values.md)
with the constructor's positional signature: `make = Point` lets
`make(3, 4)` construct a point. A generic class needs an explicit instance,
such as `Cell[i64]`, or a concrete expected `Callable` result naming the class
instance. Constructor values require all positional arguments; parameter names
and defaults belong to the statically resolved constructor call. Taking the
value allocates nothing and preserves constructor visibility and fallibility.

An explicit `__init__` overrides the generated constructor and returns either
`()` or `Result[(), E]`. The fallible form makes both constructor spellings
and constructor function values return precisely `Result[Class, E]`. The declared
error type is independent of the caller's arithmetic mode; successful fallible
initializers write explicit `Ok(())`. Non-unit Result success types are rejected.
Storage itself allocates nothing, so construction does not add `AllocError`.
Initializer operations and parameter defaults must declare or explicitly map
their actual errors into `E`, including allocation failures when applicable.
`__del__` and `__exit__` still require `()`; cleanup cannot propagate failure.
Class parameters in an initializer output, including a parameter naming the
whole Result, are substituted before validating that output. Unit class type
arguments remain unsupported; a concrete unit alias can still name an
initializer output in an otherwise valid generic class.
Fields may contain classes, enums, tuples, collections, and resolved owned
closures, but not generators or unit. Direct references and builtin views
make a [single-origin view class](../05-ownership/view-classes.md), with scoped
storage and fixed borrowed fields.

Every successful initializer exit must initialize every field. Branches merge
their definitely initialized fields; a loop alone cannot establish initialization
because it may run zero times. Field assignments performed inside an `if` or
`match` block used as a binding or assignment's value do not establish
initialization after that value block. Assign the selected value directly to
`self.field` instead; the outer assignment initializes that field. See
[conditional values](../04-expressions/branches.md#an-if-as-a-statements-value).
Initialized fields may be read. Borrowing or
passing the whole partially initialized instance is rejected, and initialization
cannot be delegated to another method. Constructors accept named arguments,
using field names for generated constructors and parameter names for explicit
initializers. Explicit initializer parameter defaults are inherited by both
constructor spellings. See [call rules](../06-functions/01-signatures-and-calls.md).
Field defaults, constructor overloading, and static methods are unsupported.

Failed initialization destroys initialized fields and remaining owned arguments
and skips the class's destructor. The destructor becomes active only after
successful initialization; see [cleanup](../05-ownership/index.md).

Classes can define [arithmetic operator hooks](../04-expressions/operators.md)
such as `__add__` and `__neg__`, compiled as direct method calls. Any other
`__name__` method besides `__init__`, `__del__`, `__enter__` and `__exit__` is
[rejected](../04-expressions/operators.md#reserved-method-names), so Python
special methods such as `__str__` and `__len__` cannot be silently ignored.

Class identity is nominal. `==` compares fields, unless the class defines
[`__cmp__`](../04-expressions/operators.md#equality-ordering-and-hashing),
which supplies equality and all four ordering operators. Classes can
[opt out of equality](#opting-out-of-equality).
Printing uses `Point(x=3, y=4)` unless the class defines
[`display` or `debug`](../../facilities/01-builtins/formatting.md#user-formatting-methods).
Separate hooks such as `__eq__`, `__lt__` and `__hash__` are rejected.
Automatic equality and formatting reject recursive data. Instance moves, field access, and explicit
duplication follow [ownership](../05-ownership/index.md); receiver signatures
follow [methods](../06-functions/index.md), and constructor access follows
[visibility](../02-source/visibility.md).

A [class pattern](../04-expressions/matching.md#class-patterns) such as
`case Point(x, y=0):` takes a class apart in `match`, written like the
generated constructor with every field named once.

## One-field classes

A class with exactly one field and no `__del__` is represented as that field.
Wrapping a value in such a class, reading its field, or moving the field out
does not copy or allocate, so a wrapper such as `class Handle: _file: File`
costs the same as the bare `File`. The field's type is unrestricted: a scalar,
`str`, a collection, an enum, or another class. Nothing in the source changes:
the class keeps its name, methods, equality, and printing
(`Handle(_file=...)`), and the field keeps its
[visibility](../02-source/visibility.md). A one-field class with `__del__` keeps a separate
record because its cleanup state needs storage. See
[value representations](../../toolchain/02-architecture/values.md).

A field whose type is another class stores that class's fields inside the
owner, at a fixed position. Reading `path.start.x` costs the same as reading a
field of `path` itself, and moving or returning `path` copies its bytes once,
with no per-field address work. This is not visible in source: nested fields
still move, borrow, and run `__del__` as other fields do.

## Opting out of equality

Use `@no_equality` when fieldwise equality would give a misleading answer.
For example, a decimal can preserve trailing zeroes for display while using
a method to compare its numeric value. Use that method for comparisons.

A class with this annotation cannot be compared with `==` or `!=`, including
through structural equality of a containing value. Searches that use automatic
equality, such as list membership, are rejected for the same reason. The class
and any containing class, enum, or tuple are ineligible as dictionary keys or
set elements unless the compiler provides a key projection, as it does for
[`std.decimal.Decimal`](../../stdlib/decimal.md#construction-and-comparison).
The annotation composes with `@copy` and leaves storage and formatting alone. It
conflicts with `__cmp__`, which defines `==`.

## Copy classes

`@copy` on the line before `class` declares a copy class. Its instances copy on
ordinary value use, as copyable tuples and [`@copy` enums](enums.md#copy-enums) do: assignment, owned argument
passing, return, collection insertion, capture, and by-value receivers
(`self: Point`) all leave the source usable. Copying duplicates the inline
fields and never allocates; string fields share immutable storage. `copy(value)`
still accepts the instance. Other classes remain affine.

```plenty
@copy
class Point:
    x: i64
    y: i64

def main() -> Result[(), IoError]:
    p = Point(1, 2)
    mut q = p
    q.x = 5
    print(p, q)?
    Ok(())
```

```output
Point(x=1, y=2) Point(x=5, y=2)
```

The declaration is checked as a whole:

- Every field must copy: a scalar, `str`, another `@copy` class or enum, or a
  tuple, `Option`, `Result`, or anonymous sum whose parts copy. The error names
  the field and its type.
- The class cannot define `__del__`, because each copy would run it.

A generic `@copy` class copies when its type arguments copy, as a tuple does.
`Pair[i64]` and `Pair[str]` copy; `Pair[list[i64]]` is accepted and moves. The
field rule is checked at the definition, whether or not the class is used: a
field must copy whenever every type argument copies. `T`, `(T, U)`, `Option[T]`
and `Pair[T]` qualify; a field such as `items: list[T]` or `b: Box[T]` moves
for every argument and is reported at its declaration. A
[`CopyType` bound](../07-generics/index.md#copytype) (or `IntType` or
`FloatType`) restricts the class to instances that copy:

```plenty
@copy
class Pair[T]:
    left: T
    right: T

def main() -> Result[(), AllocError | IoError]:
    numbers = Pair(1, 2)
    copied = numbers
    lists = Pair([1]?, [2]?)
    moved = lists
    print(numbers, copied, moved)?
    Ok(())
```

```output
Pair[i64](left=1, right=2) Pair[i64](left=1, right=2) Pair[list[i64]](left=[1], right=[2])
```

Equality, printing, field access, and matching are unchanged. Classes are
[collection keys](../../facilities/01-builtins/collections.md) when every
field is a supported key type and the class neither opts out of equality nor
defines `__cmp__`.
A class containing decimals can be a key using their numeric projection even
though automatic equality is disabled. Custom `__del__` cleanup is allowed, including in
nested fields; such keys cannot be copied for set algebra or key-view `to_set()`.
Hashing reads their
fields structurally, just as equality does. Ordinary instances move into the
collection; `@copy` instances copy. `__hash__` and `__eq__` hooks are unsupported.

### Annotations

An annotation is `@name` alone on a line directly before a declaration. The
set is closed and compiler-known; there are no user decorators. The
annotations are `@copy`, `@newtype`, `@coerce`, `@no_equality`, `@redacted`, `@serial`,
`@thread_safe`, `@may_block`, `@host_callback`, `@thread_movable`, and `@thread_shareable`.
`@copy` and `@redacted` apply to classes and enums. `@newtype`, `@coerce` and
`@no_equality` apply to classes. These annotations also apply to public declarations. [`@serial`](../../stdlib/serial-derive.md)
applies to classes and enums and generates missing format-neutral codec hooks.
Inside such a type, `@serial.name("wire")` above a field or variant is the one
member annotation; it sets the member's
[wire name](../../stdlib/serial-derive.md#wire-names).
`@thread_safe` applies to `extern def` in a trusted interface and to
[`export def`](../../facilities/04-interop/host-threads.md); see
[worker threads](../../facilities/04-interop/trusted-declarations.md#worker-threads).
[`@may_block`](../../facilities/04-interop/trusted-declarations.md#actor-callbacks)
applies to trusted `extern def` declarations that can wait on their caller’s thread.
[`@host_callback`](../../facilities/04-interop/host-threads.md#host-protocol-callbacks)
applies only to trusted indirect `extern def` declarations.
`@thread_movable` and `@thread_shareable` apply only to `opaque` declarations;
see [opaque types on worker threads](../../facilities/04-interop/trusted-declarations.md#opaque-types-on-worker-threads).
An unknown name, arguments, a repeated annotation, or an
annotation before any other declaration, member, or statement is an error.

`@newtype` makes a class forward its field's operators; see
[newtype forwarding](../04-expressions/operators.md#newtype-forwarding). The
class must declare exactly one field and cannot define `__init__`. It can
have type parameters (`@newtype class Wrapper[T]: value: T`) and `__del__`.

`@copy` and `@newtype` are independent. `@newtype` does not imply `@copy`: a
`@newtype` class over `i64` still moves on assignment unless it is also
`@copy`. Forwarded operators borrow their operands, so `a + a` and reusing `a`
after `a + b` work either way. A class can carry both annotations, in either
order, with the same meaning:

```plenty
@newtype
@copy
class Seconds:
    value: f64

def main() -> Result[(), IoError]:
    a = Seconds(1.5)
    b = a
    print(a + b)?
    Ok(())
```
```output
Seconds(value=3.0)
```

Neither annotation changes layout or printing. Every class with one field and
no `__del__` uses the [one-field representation](#one-field-classes), with or
without `@newtype`, and a `@newtype` value prints as its class
(`Seconds(value=3.0)`). Annotation names follow
`@` and do not reserve words: `copy` remains an ordinary name, and the builtin
`copy(value)` is unaffected.

### Newtype argument coercion

Add `@coerce` to a [`@newtype` class](../04-expressions/operators.md#newtype-forwarding)
to let callers pass it to a function or method expecting its field type.
The match is exact after type arguments are instantiated. For example, a
`Label` wrapping `str` can satisfy a `str` or `&str` parameter. A parameter
of type `Label` still receives the wrapper. An unconstrained generic
parameter infers `Label`. For a generic `pair[T](left: T, right: T)`,
`pair("first", label)` supplies conflicting types for `T`. Writing
`pair[str]("first", label)` fixes the parameter type and enables coercion.

At a value parameter, the field copies or [moves](../05-ownership/01-bindings-moves-and-copies.md#moving-fields)
under the ordinary field-access rules. At a shared parameter, `f(label)`,
`f(&label)` and passing an existing `&Label` all borrow the field in place.
A returned reference keeps the original loan. A temporary wrapper can supply
a copyable field or lend its field for the full expression. Bind the wrapper
first to move out an affine field. A class with a destructor must keep all
its affine fields initialized.

Built-in methods follow the same rule for concrete argument types. For
example, `"prefix".startswith(label)` observes the string in `label`.
A list's `count` observes a matching wrapped element, while `append`
takes it by value.

The annotation grants callers access to this conversion across module
boundaries, including for a private field. Explicit field reads and the
field constructor keep their [usual visibility](../02-source/visibility.md).
Coercion projects one field at a call. Mutable-reference parameters,
operators, assignments, and container element types retain their ordinary
type checks. The wrapped value itself cannot satisfy a wrapper parameter.

### Redacted types

`@redacted` on a class or enum hides its contents from every automatic
formatting path: `print`, `str.repr`, f-string fields, and the report `main`
writes for a returned error. The value renders as its type name followed by
`(@redacted)`, at any nesting depth: in a list, dictionary, tuple, `Option`,
`Result`, enum payload, or another class's field.

```plenty
@redacted
class ApiKey:
    secret: str

class Client:
    host: str
    key: ApiKey

def main() -> Result[(), AllocError | IoError]:
    client = Client("example.com", ApiKey("hunter2"))
    print(client)?
    print([ApiKey("other")]?)?
    print(client.key.secret.byte_len())?
    Ok(())
```
```output
Client(host="example.com", key=ApiKey(@redacted))
[ApiKey(@redacted)]
7
```

The rules:

- Redaction applies to the whole value. There is no per-field form; a class
  that mixes secret and public data either is redacted entirely or keeps its
  secret in a separate redacted field type, as `Client` does above.
- The name includes type arguments and module qualification as ordinary
  printing would: a generic `Secret[T]` prints `Secret[i64](@redacted)`.
- A generic wrapper over a redacted type is not itself redacted;
  `Holder[ApiKey]` prints `Holder[ApiKey](item=ApiKey(@redacted))`. A `@newtype`
  over a redacted type likewise prints its own name with the redacted field.
- In an f-string, `!r`, `!s`, `!a`, `=`, and every format spec give the same
  `ApiKey(@redacted)`; there is no conversion that reveals the contents. Padding and
  alignment apply to the marker.
- Explicit formatting is unaffected: a `display` or `debug` method the
  type defines is used by `print`, `str.repr` and f-strings as for any other
  type, and a
  [`std.report`](../../stdlib/report.md) `Formattable` implementation still
  writes what it chooses.
- Field access, equality, hashing, ordering, matching, moves, and layout are
  unchanged. `@redacted` combines with `@copy` and `@newtype` in any order.

Redaction is a guard against accidental logging, not a security boundary:
code that can read a field can still print it.

