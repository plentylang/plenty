# Iterable values and borrowing

`for name in iterable:` evaluates the iterable once. Owned collections and
generators transfer into the loop's hidden owner; it drops on exhaustion or
early exit. There is no implicit snapshot. Ranges, strings, and copyable
elements retain their ordinary copy semantics.

Iterating a range, as the source of `for`, `reversed`, `enumerate`, `zip`, a
comprehension, or a generator expression, compiles to a counted loop. The
element count is computed once, before the first iteration, and no step calls
the runtime, so it costs no more than the equivalent `while` loop. This holds
for a `range(...)` call written directly as the source and for a range value
stored in a variable, field, or generator frame or returned by a call. The loop
copies the range when it starts: changing a bound variable, or assigning a new
range to the variable, inside the body does not change the count. A generator
expression's outer source is stored in its frame, so each element also costs
one frame resume.

| Iterable | Yielded value |
| --- | --- |
| List | Element |
| Dictionary | Key, in insertion order |
| Set | Element, with no promised order |
| Range | Integer of the range's element type |
| String | Unicode scalar value as `str` |
| [`bytes`](../03-types/bytes.md) | Byte as `u8` |
| [`std.bytes.Bytes`](../../stdlib/bytes.md#index-syntax-and-iteration) | Byte as `u8` |
| Generator | Declared yielded value |
| [User iterator](08-user-iterators.md) | Its `next` method's `Option` payload |

Consuming list iteration transfers affine elements. `for item in &list`
preserves the list and always yields `&T`, including scalars and strings.
`for item in &mut list` yields `&mut T`, including scalar elements.
Existing collection references follow the same access mode. This includes
direct reference-returning calls: `for item in owner.column()`
and `iter(owner.column())` need no intermediate reference binding. The call
runs once when the source is prepared, and its returned loan protects the owner
through the loop, including backedges, against
invalidating mutation, movement, or destruction. Element loans follow the
[borrowing rules](../05-ownership/02-borrowing.md): only distinct literal list
indices are disjoint. Iteration
references cannot escape into stored references.

Borrowed temporary iterable owners remain alive through the loop and drop
when its scope exits, including on early exit.

Borrowed dictionary and set iteration yields shared references to keys or
elements. Borrowed range, string, and `bytes` iteration also yields shared
references; each refers to a computed value in an iteration-local slot and
cannot escape that iteration. A `Bytes` buffer has addressable storage:
`for b in &buffer` and `for b in &mut buffer` loop over a
[slice view](../04-expressions/slices.md#slice-views) of the whole buffer and
yield `&u8` or `&mut u8` into it. Comparisons and printing observe references uniformly;
dereference explicitly when passing an element to a function that takes a value
or storing it in a new collection. Other arithmetic observes numeric references
as well.
`for value in &mut g` [lends a generator](03-generators.md#lending-a-generator):
it advances the owner in place and keeps its remaining progress after `break`.
A shared generator reference cannot be a loop source. Use
`for item in copy(values)?` for an explicit independent snapshot when the
original must be mutated during iteration.

`for key, value in dictionary.items():` borrows a named dictionary or field
and preserves insertion order. Keys are `&K` and values are `&V`, regardless
of whether their types are copyable. `(&mut dictionary).items()` or
`&mut dictionary.items()` instead yields `&mut V` values with shared `&K`
keys. These loops allocate
no item tuples or snapshot buffers. `items()` is a loop/comprehension intrinsic,
not a storable iterator, and requires two distinct binding names (or `_`).
Its source loan prohibits invalidating dictionary mutation.

`dictionary.keys()` creates a bindable local `KeyView[K]`; iteration yields
`&K` in the same insertion order, without allocation. `dictionary.values()`
is a loop/comprehension source yielding `&V`, including affine values;
`(&mut dictionary).values()` yields `&mut V`; see
[updating every value](../../facilities/01-builtins/dictionaries.md#updating-every-value).
Both protect the whole dictionary under their loans. Collect explicitly (`[*key for key in d.keys()]?`), or
use `keys_snapshot()` / `values_snapshot()` for owned lists and `into_keys()` /
`into_values()` to consume the owner. See [dictionary views](../../facilities/01-builtins/dictionaries.md#snapshots-and-views)
for the key view's set operations and storage restrictions.

## Mutable loop bindings

In a `for` statement, `mut` before a name allows assignment to that local.
The source determines what the local holds. For a list `xs` of elements of
type `T`, the two choices combine as follows.

| Loop header | Type of `x` | Can assign to `x` | Can write through `x` to the list |
|---|---|---|---|
| `for x in xs:` | `T` | No | No |
| `for mut x in xs:` | `T` | Yes | No |
| `for x in &xs:` | `&T` | No | No |
| `for mut x in &xs:` | `&T` | Yes | No |
| `for x in &mut xs:` | `&mut T` | No | Yes |
| `for mut x in &mut xs:` | `&mut T` | Yes | Yes |

An owned list must be declared `mut` to take `&mut xs`. An existing exclusive
reference can also supply the elements. Assigning to a reference binding
follows the [reference reassignment rules](../05-ownership/03-reference-rebinding.md).
For example, a shared loop binding declared `mut` can select another element
of the same list. An exclusive loop already borrows the list, so taking a
second exclusive borrow of it inside the loop conflicts.

## Tuple targets

Loop, comprehension, and generator-expression targets support recursive tuple
unpacking (such as `for (x, y), label in rows`; outer tuple parentheses like
`for ((x, y), label) in rows` are equivalent, including over borrowed `zip` and
dictionary items):

- **Scoping:** Each target name creates a fresh local for that iteration, shadowing outer locals. Comprehension and generator-expression targets are always immutable. Each clause evaluates its source before introducing its bindings, which subsequent filters and sources can read.
- **Borrowed unpacking:** Over borrowed elements, each name borrows its component in place: `for n, s in &pairs` binds `&item[0]` and `&item[1]`, and `for n, s in &mut pairs` binds distinct `&mut` field borrows (allowing `swap(n, s)`, while conflicting with borrowing the whole list or another element).
- **Cost and protocol:** Iteration itself (including string scalar production and generator `next`) adds no allocation; iterable construction and body expressions keep their own contracts. User classes implement the exclusive [`next` method protocol](08-user-iterators.md) (no dunder protocol or async iteration). [Generator expressions](03-generators.md#generator-expressions) build lazy owned frames.

[Shared windows and chunks](07-windows.md) yield borrowed groups without
constructing a stored iterator or copying their elements.
