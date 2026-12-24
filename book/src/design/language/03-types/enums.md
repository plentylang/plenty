# Enums

```plenty fragment
@copy
enum Reading:
    Missing
    Value(i64)
    Invalid(str)
```

Enums are nominal module-level types. Variants have fixed positional payloads;
nullary declarations omit parentheses. `Reading.Value(7)` and
`Reading.Value.new(7)` return `Reading` directly. Nullary variants use
`Reading.Missing` or `Reading.Missing.new()`.

Construction allocates nothing. Payload expressions evaluate first and transfer
their values into the enum; their own allocation and error contracts still apply.
Payloads can include primitive values, classes, collections, tuples, other enums,
unit, and resolved owned closures. Declared enums are affine by default, even
when every payload copies. Use [`@copy`](#copy-enums) to opt into implicit
copying. See [the copy rule](../05-ownership/01-bindings-moves-and-copies.md). References and generator-containing values
cannot be user enum payloads. Standard `Option`/`Result` wrappers can contain
generators, including through nested standard wrappers. A function result may
carry a reference in the `Some` or `Ok` payload; such a value is held only in a
local and never stored, as described in
[optional and fallible references](../05-ownership/05-optional-references.md).

Constructors can qualify variants with an enum name, transparent alias, or
explicit generic instance; patterns use the enum name or an alias and never
type arguments. Public enums expose every variant.

A payload variant named without arguments is a
[function value](../06-functions/02-function-values.md): `Reading.Value` has
type `Callable[[i64], Reading]`, and a variant with two payloads takes two
arguments. Pass it where a callable is expected, for example
`i64.parse(text).map_error(ConfigError.InvalidCount)` or
`iter(range(3)).map(Reading.Value)`. A generic enum needs an explicit instance,
as in `Wrapped[i64].One`, or a concrete expected `Callable` whose result names
that instance. This includes `Option[i64].Some`, `Result[i64, str].Ok`, and
`Result[i64, str].Err`. The prelude `Some`, `Ok`, and `Err` specialize from an
expected callable signature, for example
`wrap: Callable[[i64], Option[i64]] = Some`. Nullary variants remain values of
the enum, not functions. A constructor value cannot have unit or generator
payload parameters; use a closure for those signatures.
Enums with permitted element types can be list elements or dictionary values;
they can also be dictionary keys or set elements when every payload is a
[supported key type](../../facilities/01-builtins/collections.md). Hashing includes
the variant tag and payloads. Recursive enums remain excluded. Anonymous sums qualify when every member is a supported key type.

Equality compares nominal identity, variant, and payload contents, including IEEE
float comparisons. An enum has no order by default: variants are not ordered by
declaration. Defining [`__cmp__`](../04-expressions/operators.md#equality-ordering-and-hashing)
supplies the order and replaces the equality; such an enum is not a key.
Printing uses qualified variant names unless the enum defines
[`display` or `debug`](../../facilities/01-builtins/formatting.md#user-formatting-methods). Automatic equality and formatting reject
recursive data types.

[Matching](../04-expressions/matching.md) selects variants and binds payloads.
Standard [Option and Result](../08-errors/index.md) add prelude constructors and
contextual inference. Generic enums follow [generic data](../07-generics/data.md).

When a function immediately matches an `Option[E]` parameter, the native
compiler can copy the payload straight into the match temporary and read
the tag and fields there. This applies when `E` is an enum with inline
storage, no managed fields and no fields that need inline storage of
their own. The optimization leaves the ownership rules unchanged.

## Copy enums

`@copy` on the line before `enum` declares a copy enum. Every payload of every
variant must copy; a nullary variant has no payload to check. Ordinary value
use then leaves the source usable, and copying never allocates:

```plenty
@copy
enum Reading:
    Missing
    Value(i64)

def main() -> Result[(), IoError]:
    reading = Reading.Value(7)
    duplicate = reading
    print(reading, duplicate)?
    Ok(())
```
```output
Reading.Value(7) Reading.Value(7)
```

The compiler checks the declaration even if the enum is never instantiated.
A payload that always moves, such as `list[T]`, is rejected there. A generic
`@copy` enum copies only when its payloads copy: `Wrapped[i64]` copies and
`Wrapped[list[i64]]` moves for this declaration:

```plenty fragment
@copy
enum Wrapped[T]:
    Value(T)
```

A `T: CopyType` bound restricts the enum to arguments that copy. See
[generic data](../07-generics/data.md) and [CopyType](../07-generics/index.md#copytype).

The builtin `Option` and `Result` wrappers, tuples, and anonymous sums keep
structural copying: they copy when all their parts copy, without an annotation.

## Methods

An enum can declare ordinary methods alongside its variants:

```plenty fragment
@copy
enum Reading:
    Missing
    Value(i64)

    def number(self) -> i64:
        match self:
            case Reading.Missing:
                0
            case Reading.Value(value):
                *value
```

Bare `self` borrows the enum; `self: &mut Reading` takes an exclusive borrow.
Matching that receiver borrows the active payload under the ordinary matching
rules. Methods may have their own generic parameters and use named arguments
and defaults under the ordinary method rules. Generic enum parameters come from
the receiver, as described in [generic data](../07-generics/data.md).

Methods are private to their defining module unless declared `pub def`.
Enum methods follow the class rule for
[reserved names](../04-expressions/operators.md#reserved-method-names): a
`__name__` method must be an operator hook, since enums have no
lifecycle or context hooks.
Variant and method names must be distinct. Class lifecycle hooks are not enum
methods: variant construction and automatic payload destruction retain their
existing behavior. Anonymous sums cannot declare methods. They forward a shared-receiver
protocol, such as [`std.fmt.Formattable`](../../stdlib/report.md), when every
member satisfies it; see
[protocols on anonymous sums](../07-generics/protocols.md#anonymous-sums).
Direct method calls on a sum are not forwarded, except `format`.

Enums can satisfy [structural protocols](../07-generics/protocols.md) with
accessible matching methods. They can also supply `display` and `debug` methods
for [`std.fmt`](../../stdlib/fmt.md); builtin printing and entrypoint reports
select these hooks before structural rendering. See
[entrypoint reports](../../toolchain/01-building/entry-report.md) for the
transitional `Formattable.format` fallback.
