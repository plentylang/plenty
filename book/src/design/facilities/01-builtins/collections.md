# Collections

For primitive-field class records scanned by field, see
[columnar lists](clists.md). Their packed columns and borrowed scalar pipelines
have a deliberately smaller interface than ordinary lists.

`list[T]`, `dict[K, V]`, and `set[T]` have concrete element types, including
nested collections. Dictionary keys and set members are integers, `bool`, `str`,
`bytes`, [`Decimal`](../../stdlib/decimal.md#construction-and-comparison), or
tuples, classes, enums and anonymous sums recursively containing those types.
Every class field and every payload of every variant must be a supported key
type. Hashing includes class fields, variant tags and payload contents,
independently of where the value is stored. A decimal key or field is
identified by its numeric value across scales. Ordinary classes move into a
collection; `@copy` classes keep their usual copy behavior. Stored keys are
exposed only through shared borrows, so their identity cannot change in place.
Floats, collections, boxes and recursive types are not supported keys.
Keys with custom `__del__` cleanup are supported, including nested cleanup,
but cannot be duplicated: copying collections, non-mutating set algebra and
key-view `to_set()` reject these keys. Borrowing and ownership transfers work normally. User-defined hash/equality hooks remain unsupported. See the
[heterogeneous collections tutorial](../../../tutorial/heterogeneous-collections/index.md).
Lists and dictionary values can hold [unit](../../language/03-types/index.md),
but unit is not a key type. Sets of supported finite enums or tuples with at most 256 possible values
use [bitsets](sets.md#small-enum-bitsets) instead; they do not hash or request entropy.

Dictionary and hash-backed set bucket selection uses SipHash-1-3 over the complete key,
the schedule Rust's `HashMap`, CPython and Swift use. A `str`, `bytes`,
integer or `bool` key is hashed as its contents alone; keys nested in tuples, classes and
enums are framed by field count, variant tag and string length. One secret 128-bit key is
obtained from OS entropy on the process's first hash operation and shared across
worker threads. Initialization and hashing allocate no runtime storage.
Constructing or reserving an empty collection does not need entropy. The first
hash may wait for the OS entropy source to initialize. If the OS cannot
provide the key, the operation traps with `collection hashing requires OS
entropy`; there is no predictable fallback. Interrupted reads retry.

Randomized bucket placement makes precomputed hash-flooding inputs harder to
construct; it does not guarantee worst-case constant-time lookup. Hash values
are private implementation details, not persistent identifiers or cryptographic
digests. No test-mode fixed seed is needed: dictionary insertion order is
independent of buckets. Set iteration order remains unspecified.

Lists preserve order and duplicates. Dictionaries preserve first insertion
order: replacing a value keeps its key's position. Sets remove duplicates and
promise no iteration order. When the element, key, and value types support
automatic equality, collections compare structurally. List order matters,
while dictionary insertion order and set order are ignored. Structural
comparisons allocate nothing. Collections have no identity test.

`len(collection) -> i64`, `in`, and `not in` observe collections;
`collection.len()` is the same length as a method, and `items.capacity()`
reports how many elements a list can hold without reallocating. These methods
let collections satisfy [protocols](../../language/07-generics/protocols.md#builtin-collections). Dictionary
membership tests keys. Indexed reads use `i64` list indices (including negative
indices) or the dictionary's key type; missing keys and out-of-bounds indices
[trap](../../language/08-errors/02-allocation-and-traps.md) with exit status
one, reporting the source position. An index is one expression evaluated once; multiple
comma-separated indices are rejected. [`std.bytes.Bytes`](../../stdlib/bytes.md#index-syntax-and-iteration)
uses the list index rules for `buffer[i]` reads and writes.

`len(value)` also calls an accessible ordinary `def len(self) -> i64` method
on a class or enum, including standard-library containers such as
[`Deque`](../../stdlib/deque.md) and [`Bytes`](../../stdlib/bytes.md).
It borrows the receiver, including a temporary, and evaluates it once. A mutable
or owned receiver, extra parameters, method type parameters, or another return
type does not meet this contract; call such methods directly instead. The method
body determines its cost and whether it allocates. Built-in collections retain
their intrinsic length operations. Shared arguments follow the ordinary
[call borrowing rules](../../language/05-ownership/02-borrowing.md):
`len(&"ada")`, `len(&b"abc")`, and `len(&make_collection())` are valid.
Borrowing itself does not allocate; producing the argument may allocate.

For classes and enums, `item in container` calls an accessible ordinary
`def contains(self, item: T) -> bool` method. The method takes a shared
receiver and one copyable value, shared reference or shared view. Methods
with their own type parameters do not qualify. The item evaluates first,
then the container, each once. `not in` negates the result. Built-in
membership operations take precedence.
A type being iterable or indexable does not imply that it supports membership.

Collections move on assignment, owned calls, and returns. Independent duplication
uses [copy](construction-copy.md). Indexed reads do not extract affine owners:
use an explicit element reference, an owned removal operation, or copying.
Element loans protect the whole collection unless they use distinct
nonnegative integer literal list indices. See
[borrowing](../../language/05-ownership/index.md) and
[iteration](../../language/09-iteration/index.md).

Flat unpacking also consumes a list: `a, b = values` requires exactly two
elements and transfers their owners; `_` drops an ignored element. A length
mismatch traps at the unpacking expression before any target is written.
Unpacking itself allocates nothing. Borrowed lists, nested targets, and starred
targets are unsupported; explicitly copy a list first to preserve it.

`replace(collection[index], value)` transfers the previous element out while
writing its replacement. It requires exclusive access, evaluates the replacement
before the target index, and adds no allocation. List indices must exist.
Dictionaries reject it, as they reject all
[indexed writes](dictionaries.md); use `replace(*value, replacement)` on a
reference from `get_mut`.

## Shared mutation rules

Mutation requires a named `mut` binding, mutable class field, or exclusive
reference. For a named collection, arguments and indices evaluate before the
target is exclusively borrowed, so `items.append(len(items))` is valid.
When a call supplies the `&mut` receiver, its loan is already active while
the method arguments run. For example, an argument to
`groups.get_or_insert(key, []?)?.append(value)?` may use an independent
value, but reading `groups` there would conflict with its exclusive loan.
An owned temporary collection cannot serve as a mutating receiver.

## Copying and borrowed lookup

Optional lookups named `get`, and `peek` for containers with an order such as
caches and heaps, return a copy: `dictionary.get(key) -> Option[V]` and
`list.get(index) -> Option[T]`. Indexing traps on a missing key or index
instead.

A copying `get` has no hidden cost. It accepts only
[copyable values](../../language/05-ownership/01-bindings-moves-and-copies.md):
scalars, immutable strings, ranges, function values, eligible `@copy` class
or enum instances, and tuples, `Option`, `Result` or anonymous sums of those.
Copying one is a fixed-size copy; a string shares its immutable storage. Neither allocates nor duplicates a buffer.
Every collection and every class or enum instance not declared `@copy` is
affine, and `get` rejects it at compile time ("get cannot return owned dictionary values"), so owned data is
never copied by accident.

Copying is the default because the common case reads a small value and uses it
directly, as in `counts.get(key, 0) + 1`. A borrowing `get` would need a
dereference at each such use, and its `get(key, default)` form could not exist:
returning either the stored value or the default would choose between two
borrows, which [returned references](../../language/05-ownership/04-returned-references.md)
do not allow.

Borrowed forms take a suffix: `get_ref` and `peek_ref` for shared references,
`get_mut` and `peek_mut` for exclusive ones. Builtin and standard library
containers follow the same rule, so the method name tells the reader whether
they hold a copy or a borrow. User functions can return
[`Option[&V]`](../../language/05-ownership/05-optional-references.md).
Dictionaries and lists provide both optional borrowed lookups:
[`dictionary.get_ref` and `get_mut`](dictionaries.md#lookup-and-removal), and
[`list.get_ref` and `get_mut`](lists.md#lookup-and-removal). They work for
every value type, including affine ones, and return `Nothing` for a missing key
or index.

A borrowed lookup observes its key or index once, before it borrows the
receiver, and performs one lookup. It moves, copies, and allocates nothing. The
result holds a loan of the whole collection until its last use, shared for
`get_ref` and exclusive for `get_mut`; a `Nothing` result holds none. While a
`get_ref` result is live the collection can be read but not changed; while a
`get_mut` result is live it cannot be used at all.

`collection.clear() -> ()` removes all entries while retaining capacity and
allocating no runtime storage. Removed owners drop before return: lists in
element order, dictionaries in insertion order with keys before values, sets in
unspecified order. Independent immutable owners survive. Empty clear is harmless.

See [construction and copying](construction-copy.md) for constructors, growth,
reservation, and failures, then [lists](lists.md), [dictionaries](dictionaries.md),
and [sets](sets.md) for their operations.
