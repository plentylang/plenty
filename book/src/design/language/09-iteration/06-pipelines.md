# Local iterator pipelines

`iter(source)` starts a lazy, single-use pipeline. It needs no import. Source
expressions and callback captures are evaluated immediately, from left to right;
items are visited only when a loop, comprehension, or terminal consumes it.
The compiler fuses the adapters into the source's ordinary iteration loop.
Generators expose the same adapters and terminals directly:
`numbers(100).filter(even).map(square).collect()` is equivalent to starting
with `iter(numbers(100))`. Each adapter extends the fused plan.

Adapter and terminal methods belong to iterator values: pipelines and
generators. Collections, ranges, views, free `enumerate`/`zip` sources and
`dictionary.items()` need `iter(source)` before these methods. For example,
write `iter(zip(&xs, &ys)).count()` or `iter(&xs).zip(&ys).count()`.

```plenty
class Payment:
    name: str
    cents: i64

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    payments = [Payment("bob", 120), Payment("ada", 300), Payment("bob", 80)]?
    selected = iter(&payments).filter(def(p: &Payment) -> bool: p.name == "bob")
    total = selected.map(def(p: &Payment) -> i64: p.cents).sum()?
    print(total)?
    Ok(())
```

```output
200
```

Use a plain loop when the body has several statements and a comprehension when
building a collection is clearest. Pipelines are useful for borrowed
transformations and reductions that would otherwise need nested generator
adapters or an intermediate collection.

## Sources and lifetime

Sources follow the [ordinary iteration rules](01-iterables.md): owned
collections and generators move into the pipeline; borrowed collections retain
their loan. Integer ranges use counted loops. Text, bytes and collection views
keep their ordinary item types. A [slice view](../04-expressions/slices.md#slice-views)
keeps its owner's loan and yields `&T`, or `&mut T` for an exclusive view, as
in `iter(&xs[1:4]).filter(even).count()`.

A source may be a reference-returning call, such as `iter(owner.column())`.
The call runs once during construction; its owner stays borrowed until the
pipeline is consumed or dropped. An intermediate reference binding is optional.

A local may have an `Iter[T]` annotation. Its concrete source and callback
identity remain part of its type, so a pipeline local cannot be reassigned to
another pipeline, even one over the same source; the diagnostic names the
expression and line that built each. Bind the new pipeline to a new name, or
choose the source where the pipeline is built, as in `iter(&a if c else &b)`.
Consuming it, adapting it, or `drop(p)` moves
it; a second use is rejected. Dropping it releases the owned source and
captures without advancing a generator or calling a callback. Early exit from
an owning consumer releases the unconsumed source and captures.

Pipelines cannot be returned, passed by value, shared, captured, or put in
stored data. A generator body may loop over a pipeline, bind one and advance
it with `next`, including across `yield`; see
[pipelines in generator bodies](03-generators.md#pipelines-in-generator-bodies)
for the borrow rule. A pipeline can be [lent](#lending-a-pipeline) to a
`&mut Iter[T]` parameter, and an eligible pipeline can leave its scope after
explicit [`.generator()` conversion](#returning-a-resumable-stream). A pipeline
over borrowed data, such as a local, a reference or view parameter, or a
`&mut` source, converts to a frame that keeps that borrow; a returned frame may
borrow only through the function's reference parameters. A pipeline with
borrowed callback captures cannot leave its scope.

## Advancing one item

`next(p)` takes one item from a pipeline local in its creating scope and
returns `Option[T]`. The binding must be `mut`; `next(&mut p)` is equivalent.
The pipeline keeps its progress, so a later `next`, loop, adapter or terminal
continues after the items already taken:

```plenty
def parse_row(line: str) -> Result[i64, ParseError]:
    i64.parse(line)

def main() -> Result[(), AllocError | IoError | ParseError]:
    lines = ["reading", "", "42", "17"]?
    mut rows = iter(lines).filter(def(line: &str) -> bool: *line != "")
    print(next(rows))?
    readings: list[i64] = rows.map(parse_row).try_collect()?
    print(readings)?
    Ok(())
```

```output
Option[str].Some("reading")
[42, 17]
```

`next` expands the fused step inline: there is no frame and no dispatch. It
returns `Nothing` once the pipeline is exhausted, and every later `next`,
loop or terminal sees an empty pipeline: `take_while` stays stopped after its
first rejected item, and `zip` stays stopped after either side ends. Loans
held by the pipeline stay live until it is consumed or dropped, so mutating a
borrowed source between two `next` calls is a borrow error. `next` on a
consumed pipeline is a use of a moved binding.

On a pipeline of references, such as `iter(&names)` or
`iter(&mut scores)`, `next` returns `Option[&T]` or `Option[&mut T]`. The item
borrows the pipeline's source, not the pipeline, so it stays usable after
`drop(p)` and can be returned through a parameter the source borrows from:

```plenty
def first_long(names: &list[str]) -> Option[&str]:
    mut p = iter(names).filter(def(n: &str) -> bool: len(n) > 3)
    next(p)

def main() -> Result[(), AllocError | IoError]:
    names = ["Bo", "Robin", "Luca"]?
    match first_long(&names):
        case Some(name):
            print(name)?
        case Nothing:
            print("no match")?
    Ok(())
```

```output
Robin
```

While an item is live, the source cannot be mutated, and two `&mut` items
from one pipeline cannot be live together. An item whose type holds a
reference inside other data, such as an `enumerate` pair `(i64, &T)`, is
rejected. Map the pair to an owned value before calling `next`, or unpack it
in a `for` loop to use the borrowed component directly.

## Lending a pipeline

A function can take a pipeline as `&mut Iter[T]`, consume part of it, and
return. The lender then continues after the items the borrower took:

```plenty
enum HeaderError:
    Empty
    Unexpected

def skip_header(rows: &mut Iter[str]) -> Result[(), HeaderError]:
    match next(rows):
        case Some(header):
            if header == "reading":
                Ok(())
            else:
                Err(HeaderError.Unexpected)
        case Nothing:
            Err(HeaderError.Empty)

def main() -> Result[(), HeaderError | AllocError | IoError]:
    lines = ["", "reading", "42", "17"]?
    mut rows = iter(lines).filter(def(line: &str) -> bool: *line != "")
    skip_header(&mut rows)?
    print(rows.count())?
    Ok(())
```

```output
2
```

The lender writes `&mut p` and the binding must be `mut`. Inside the borrower,
`p` supports `next(p)`, `for x in p`, terminals, and adapters that build a
sub-pipeline consumed in the borrower. A `break`, `return` or `?` inside the
borrower's loop leaves the remaining items in the pipeline. The borrower may
lend `p` on, as `f(p)` or `f(&mut p)`, including recursively. It cannot move,
return, store or capture `p`, and `&Iter[T]`, by-value `Iter[T]` parameters
and `Iter` results are rejected, as are `Iter` parameters of exported and
foreign functions.

The lend is exclusive and lasts until the call returns. A later argument of
the same call cannot use `p`: `f(&mut p, next(p))` and `f(&mut p, p.count())`
are conflicting-borrow errors, as they are for a generator. Take the item in
an earlier statement instead.

A pipeline can be lent as a
[named argument](../06-functions/01-signatures-and-calls.md) in any order,
and to a borrower whose defaults are omitted: `f(p=&mut p, x=1)` is
`f(1, &mut p)` for `def f(x: i64, p: &mut Iter[i64])`. Arguments still
run in written order, so `f(p=&mut p, x=next(p).unwrap_or(0))` is a
conflicting borrow, while `f(x=next(p).unwrap_or(0), p=&mut p)` takes the item
before the lend.

The borrower writes the pipeline's state back when it returns, so a
recursive call in tail position cannot reuse its frame and is rejected; bind
the result to a local and return the local. See
[recursion and tail calls](../06-functions/06-tail-calls.md).

`&mut Iter[T]` names only the item type. Like a `&mut Generator[T]`
parameter, the borrower is compiled once per lent pipeline, as a frame
specialization; recursive and repeated lends of the same pipeline share it.
A method can take a lent pipeline the same way, and a
[scoped worker](../../facilities/03-concurrency/threads.md#scope-and-loans)
can take one as a `spawn` argument; the lend then lasts until the end of the
`with` block. Pool jobs own their inputs, so `submit` cannot take one.

A generic borrower infers its type parameters like any generic call: from
the lent pipelines' item types, the ordinary arguments, callable bounds and
the expected result together. Each argument is evaluated once, left to right,
and conflicting evidence is an error:

```plenty
def tagged[T, K](p: &mut Iter[T], tag: K) -> Option[(K, T)]:
    match next(p):
        case Some(value):
            Some((tag, value))
        case Nothing:
            Nothing

def main() -> Result[(), IoError]:
    mut p = iter(range(3))
    print(tagged(&mut p, "first"))?        # T = i64, K = str
    print(tagged[i64, i32](&mut p, 5))?    # explicit type arguments
    Ok(())
```

```output
Option[tuple[str, i64]].Some(("first", 0))
Option[tuple[i32, i64]].Some((5, 1))
```

Type parameters bind to the item type, not to a particular pipeline; each
lent pipeline still gets its own frame specialization. The item type also
gives context to the other arguments: a literal `0` passed for `fallback: T`
beside a lent pipeline of `u8` is a `u8`.

A borrower is checked only through the calls that lend it a pipeline. One
that no call lends a pipeline to is not checked, like an unused generic
function, so its errors appear when the first lending call is added.

The lender keeps the pipeline's loans live across the call, so mutating a
borrowed source while the pipeline is unfinished stays a borrow error. Lending
a pipeline whose binding a consumer already moved is a use of a moved binding.

Costs and limits:

- Lent pipeline state is passed by stack pointer with no heap allocation, and
  `next(p)` expands inline (a pipeline that is never lent pays nothing; see
  [call-site lowering](../../toolchain/02-architecture/emission.md#lent-pipelines)).
  A lent pipeline may need at most 64 state slots.
- References held by the pipeline (borrowed source or closure-literal captures)
  are read-only in the borrower; the lender's loans cover them.
- A pipeline of references (`&mut Iter[&T]`) keeps the lender's source borrowed
  for the whole call. Items cannot leave the call (including `Option[&T]` from
  `next(p)` or `p.find(...)`), and generic borrowers require a concrete `T` because type
  arguments cannot be references.
- A pipeline holding a reference inside stored state (such as a closure with
  borrowed captures bound to a local first) cannot be lent; write the closure
  literal directly inside the adapter call instead.

## Returning a resumable stream

`.generator()` consumes a pipeline and transfers its prepared source, callback
environments, counters and other iteration state into one concrete
[generator frame](03-generators.md). It takes no arguments and adds no heap
allocation. It does not revisit source expressions, reconstruct callbacks, or
advance the source. Adapters remain fused inside the frame; `next` resumes
that frame until its next accepted item or exhaustion.

```plenty
def whole_minutes(seconds: i64) -> i64:
    seconds // 60

def minutes(seconds: list[i64]) -> Generator[i64]:
    iter(seconds).map(whole_minutes).generator()

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    times = [120, 45, 180]?
    print(minutes(times).sum()?)?
    Ok(())
```

```output
5
```

The result can be returned, passed to a generator-consuming helper, moved,
advanced with `next`, or used as another fluent source. Callback captures must
be owned. The source may be owned, or borrowed through a shared reference or
view parameter of the converting function or a borrowing generator:

```plenty
def evens(xs: &list[i64]) -> Generator[i64]:
    iter(xs).filter(def(x: &i64) -> bool: *x % 2 == 0).map(def(x: &i64) -> i64: *x).generator()

def main() -> Result[(), AllocError | IoError]:
    mut xs = [1, 2, 3, 4]?
    for v in evens(&xs):
        print(v)?
    xs.append(6)?
    Ok(())
```
```output
2
4
```

The frame then [borrows like a generator function's](03-generators.md#borrowing-frames):
the caller keeps `xs` borrowed until the stream's last use, so changing `xs`
while the stream may still resume is rejected.
A local frame can borrow a local owner or a `&mut` source for its lifetime.
A returned frame may carry source loans rooted in reference or view
parameters. Callback captures must be owned.

A pipeline of shared references into external data converts directly to
`Generator[&T]`. Each [reference item](03-generators.md#reference-items)
keeps the sources borrowed through its last use, even after the generator
advances or is dropped. Map mutable references and pairs containing
references to owned values before conversion. Do the same for
[streaming items](08-user-iterators.md#borrowed-items-are-streaming-items)
and references to computed range or text items. Those references can expire
on the next advance. The resulting frame
follows the [producer and frame rules](03-generators.md#frame-ownership-and-identity).

Dropping an unstarted or partly consumed frame releases all its owned state
without invoking more callbacks. Exhaustion is stable. A zip frame preserves
left-first pulls and drops an unmatched left item when the right input ends.
Mutable owned captures keep their state between resumptions.

Conversion is always explicit. An expected `Generator[T]` type does not convert
an `Iter[T]`, and a generator expression over an unconverted pipeline is not
an alternative conversion spelling. Prefer local consumption when a resumable
stream does not need to cross a function boundary.

## Adapters

| Method | Behavior |
| --- | --- |
| `map(f)` | Call `(Item) -> U` once per item; emit the returned value |
| `filter(f)` | Retain items for which the shared-reference predicate is true |
| `take(n)` | Emit at most `n` items; zero or negative `n` advances nothing |
| `skip(n)` | Discard the first `n` items; zero or negative `n` skips nothing |
| `take_while(f)` | Stop at the first false shared-reference predicate, dropping that item; stay stopped |
| `filter_value(value=True)` | Retain items equal to `value`, compared with `==`; no callback |
| `enumerate(start=0)` | Emit the checked `i64` index and item; count accepted items at this point in the chain |
| `zip(right)` | Pull one accepted item from each input, left first; stop when either ends and stay stopped |
| `zip_longest(right[, fill])` | Pair accepted items until both inputs end. Supply a fill value for missing items, or omit it to receive two options. |
| `chain(other)` | Emit every item of this pipeline, then every item of `other` |
| `flat_map(f)` | Call `(Item) -> source` once per item; emit each item of the returned source |

**Callback rules.** Predicates receive `&T` (even for owned `T` or `&mut T`
items); mapping receives the item itself. Parameters and results require
explicit types. Serial pipelines accept any reusable callable by value: named
functions, anonymous functions, closures with owned or borrowed captures,
`Callable` values, `BoxedCallable`/`BoxedMutCallable`, and class or
payload-variant constructors (generic constructors need explicit type
arguments, such as `map(Option[i64].Some)`). One-shot callables (`def once`,
`BoxedOnceCallable`) and function references (`&f`) are rejected. `map` cannot
return borrowed values (or `Option`/`Result` carrying one); map to owned values
instead.

Each callback keeps its own
[declared arithmetic contract](../03-types/numbers.md#function-arithmetic-contracts)
and never inherits the consumer's `checked:` or `unchecked:` mode (use
`try_fold` for a callback returning `Result[A, E]`). Closure literals written
directly in an adapter are lowered into the loop with the same capture
evaluation and lifetime semantics as a call.

`filter_value(value)` evaluates `value` once, at construction, and compares
each item with `item == value` in the loop; the item passes through unchanged.
The value takes the item type `T` as its expected type, so `filter_value(2)`
over `u8` items needs no suffix, but it is not otherwise converted; a different
type is rejected at the call. For a borrowed `&T` or `&mut T` item, `value` may
be a `T` or a shared `&T`, and the comparison reads through both references
(`*item == *value`). A borrowed value keeps its loan until the pipeline is
consumed or dropped, like a borrowed source; moving or assigning its owner
while the pipeline is live is a borrow error. Owned items require a `T`.

Any type that `==` accepts is allowed, with the same semantics. In particular,
floats use IEEE equality: a `NaN` value keeps nothing and `-0.0` keeps `0.0`.
The argument defaults to `True`, so `filter_value()` keeps true `bool` items and
is a type error for any other item type. Pair items are rejected; use `filter`
with a two-parameter predicate. An owned value is dropped with the pipeline, and
a `.generator()` conversion moves it into the frame.

Free `enumerate(source[, start])`, `zip(left, right)`, and
`dictionary.items()` are iteration sources. Wrap them in `iter(...)` to start
a chain; for example, `iter(dictionary.items()).filter(keep).count()`.
A pair item spreads into two callback parameters: `map` and `for_each` receive
the components themselves. Predicates borrow each component for the call.
`fold` and `try_fold` take `(accumulator, left, right)`, and `reduce` takes
`(accumulator_pair, left, right)`. The accumulator is always one value, even
when it is a tuple. Only the item's top level spreads. Owned nested pairs are
ordinary tuples; a nested pair containing references cannot be formed.

Zip pulls through each arm's filters and skips independently. If the right
arm ends, a left item may already have been consumed; that unmatched item is
dropped. Ending a consumer drops both arms and their pending items. Enumeration
permits a final index of `i64.MAX`, trapping only if another item is available.
There is a 64-adapter/type-depth limit, alongside expression nesting limits.

`zip_longest(right)` pulls left first, then right. Each side stops advancing
after its first exhausted pull. Two empty inputs yield zero pairs. A finite
input paired with an infinite one keeps yielding until the consumer stops.

With `zip_longest(right, fill=0)`, a missing item takes the value `0`.
The fill can also be positional. It is evaluated once when the pipeline is
built. Both inputs must yield the same implicitly copyable value type `T`,
either owned or through a shared or mutable reference. The pair has type
`(T, T)` and the fill must have type `T`.

Without a fill, the inputs can have different item types `A` and `B`. The
pair components have types `Option[A]` and
`Option[B]`. Borrowed items keep their references inside the options. Use
two loop bindings to consume those options locally, or map to owned values
before storing a pair. Each item must be a valid payload for `Some`.

For an owned item `T`, a predicate takes `&Option[T]`. For an item of type
`&T` or `&mut T`, it takes `Option[&T]`. After a filter accepts the row, the
consumer gets the original option, including its write access for `&mut T`.
A move-only option carrying a loan can be consumed with `map` or a loop.
The adapter needs no intermediate collection. See
[pairing lists of different lengths](../../../tutorial/05-iteration/pipeline-sources.md#pair-lists-of-different-lengths).

`chain(other)` accepts any pipeline source, including another pipeline. Both
sides must yield exactly the same item type, pair shape included. The second
source is evaluated at construction but not advanced until the first ends. A
`take_while` that stops the first side moves on to the second; it does not end
the chain. Both sources retain their construction loans. A strict borrowed
[user-iterator item](08-user-iterators.md) additionally retains the selected
receiver's poll loan; another advance is rejected while an earlier item is
still used, including across the switch between sources.

`flat_map(f)` calls `f` for an outer item only when the previous inner source
has ended. One rule applies: the callback returns any owned iterable (a list,
set, dictionary, `str`, `bytes`, range, or generator), and `flat_map` emits its
items as a `for` loop over that value would. A reference, a `Result`, a
non-iterable value, or a nested `Iter` is rejected; borrowed outer items are
allowed, but the returned source may not borrow them. Each inner source is released as
soon as it ends, and an unfinished one is released when the consumer exits or
the pipeline is dropped. Inner items are owned, so `flat_map` adds no loan.

## Terminals

| Method | Result and behavior |
| --- | --- |
| `fold(initial, f)` | Left fold with callback `(A, Item) -> A` |
| `reduce(f)` | Left fold without an initial value; `Option[Item]`, empty is `Nothing` |
| `count()` | Checked `i64` item count |
| `sum()`, `sum(start)` | Sum from zero or the supplied start. Integer addition returns a `Result`; float addition returns a value. Eligible newtypes preserve the wrapper. |
| `min()` / `max()` | Least / greatest numeric or `str` item in `Option[Item]`; empty is `Nothing`; ties keep the first |
| `any([f])` / `all([f])` | Short-circuit predicate (shared-reference `f`), or omit `f` for `bool`/`&bool` items; empty is false / true |
| `find(f)` | First matching item in `Option[Item]`, then release the rest |
| `for_each(f)` | Call `(Item) -> ()` for each item |
| `try_fold(initial, f)` | Left fold with `(A, Item) -> Result[A, E]`, stopping at the callback's first error |
| `try_for_each(f)` | Call `(Item) -> Result[(), E]`, stopping at the callback's first error |
| `collect()` | Build an expected `list[T]`, `set[T]`, or `dict[K, V]`; return `Result[Collection, AllocError]` |
| `try_collect()` | Collect `Result[T, E]` items, returning `Result[Collection, E | AllocError]` |
| `generator()` | Transfer an eligible plan into a lazy `Generator[Item]` |

There are no free `any` or `all` functions. On a pipeline of references,
`find` returns `Option[&T]` or `Option[&mut T]` borrowing the pipeline's source
(with the same rules as `next`, rejecting items that carry a reference inside
other data such as `(i64, &T)`). `reduce` copies a borrowed `&T`/`&mut T` item
when `T` is copyable (as `sum`, `min`, and `max` do); map non-copyable borrowed
items to owned values first.

`sum`, `min`, and `max` read borrowed `&T` or `&mut T` items by value
(`*item`) and add no allocation; pairs, tuples, and unsupported types are
rejected (map them first, or use `fold`/`reduce`):

- **`sum()` and `sum(start)`:** Accept numeric items (starting from zero or a supplied value of the item type). Integer sums stop on the first overflow and return `Result[T, OverflowError[T]]` (even inside `unchecked:`; an outer `checked:` block does not catch terminal results). Float sums return the item type using sequential IEEE 754 addition (no compensated summation; any `NaN` yields `NaN`; empty `sum()` is `0.0`). Coercible numeric newtypes with forwarded addition preserve their wrapper; see the [iterable sum reference](../../stdlib/math.md#summing-an-iterable).
- **`min()` and `max()`:** Take no arguments and accept numeric and `str` items (copying the selected `str`). Float comparisons follow IEEE 754-2019 `minimum`/`maximum` (`-0.0 < 0.0`; any `NaN` yields `Some(NaN)` with the first `NaN`, consuming every item), matching [`std.math.min_all` and `max_all`](../../stdlib/math.md).

Collecting needs an expected collection type, from a binding annotation,
argument, or return type. There is no default collection:

```plenty
def tens(n: i64) -> i64:
    n // 10

def buckets() -> Result[set[i64], AllocError]:
    iter(range(8, 12)).map(tens).collect()

def main() -> Result[(), AllocError | IoError]:
    values: list[i64] = iter(range(8, 12)).map(tens).collect()?
    print(values, buckets()?)?
    Ok(())
```

```output
[0, 0, 1, 1] {0, 1}
```

Borrowed items must be mapped to owned values before collection. Dictionary
collection consumes owned `(K, V)` pairs; the last value for a duplicate key
wins. `try_collect` into a dictionary needs `Result[(K, V), E]` items.
A failed collection drops its partial
output and the remaining owned source. `try_collect` stops at the first item
error. `try_fold` and `try_for_each` instead stop on callback errors: their
callbacks must explicitly handle any `Result` items. They add no allocation
error of their own.

## Parallel pipelines

`.par(&pool)` runs subsequent parallel steps on a `ThreadPoolExecutor`'s workers until a terminal or a merge.
The pool is borrowed: write `&pool`, or pass a `&ThreadPoolExecutor` value.

```plenty
import std.system

def length(name: &str) -> i64:
    len(name)

def main() -> Result[(), AllocError | PoolError | PoolMapError | IoError]:
    workers = std.system.available_parallelism().unwrap_or(1)
    names = ["Ada", "Robin", "Bo"]?
    with ThreadPoolExecutor(workers, 64)? as pool:
        lengths = iter(&names).par(&pool).map(length).collect()?
        longest = iter(&names).par(&pool, chunks=2).map(length).max()?
        print(lengths, longest)?
    Ok(())
```

```output
[3, 5, 2] Option[i64].Some(5)
```

The example imports `std.system` and chooses one worker on a failed availability
query. Keep an explicit application/user count when supplied; see
[CPU availability](../../stdlib/system.md#available-parallelism).

| Part | Accepted |
|---|---|
| Source | an owned `list[T]`, a borrowed `&list[T]`, or a `range[i64]`, through `iter(source)`, `iter(source).enumerate(start)` or `iter(enumerate(source, start))` |
| Steps after `par` | `map`, `filter`, and `filter_value` |
| Callbacks for `map`, `filter`, `any`, `all` | named functions, reusable immutable closures with owned captures, stored capture-free closures, thin `Callable` values, and class or payload-variant constructors; all must pass worker certification |
| Terminals | `collect`, `try_collect`, `count`, `any`, `all`, `sum`, `min`, `max`, `reduce` |
| Return to serial iteration | [`merge()` and `merge_unordered()`](#streaming-worker-results) |

`enumerate` must come before `par`. Other steps (`take`, `skip`, `take_while`,
`zip`, `zip_longest`, `chain`, `flat_map`) are rejected after `par`, as are
steps before it other than `enumerate`. Generators, other range types, and
lists reached through `&mut` are rejected. A parallel pipeline
must end in a terminal or a merge. The parallel portion cannot be stored, looped over with `for`, converted
to a generator, or advanced with `next`. `fold`, `try_fold`, `for_each`, and
`try_for_each` are rejected because their callbacks have no associativity
guarantee or would run in no fixed order. Mutable, one-shot, and borrowing
closures are rejected; callbacks also pass the
[worker eligibility checks](../../facilities/03-concurrency/parallel-map.md).
Thin `Callable` values are certified against every matching address in the
closed program, including constructors (see
[thin callable targets](../../facilities/03-concurrency/effects.md#thin-callable-targets)).
`reduce` accepts only named functions (including generic ones).

**Borrowed sources.** As in a serial pipeline, `iter(&xs).par(&pool)` yields
`&T` items, and the list stays usable afterward. Every chunk reads its rows of
`xs` in place. `collect`, `try_collect` and `reduce` cannot store `&T` items;
`map` them to owned values first. `sum`, `min`, `max` and `filter_value` read
through the reference, as in the serial form.

An owned list is consumed: each chunk moves its items out of the list's rows,
and the list is dropped after every chunk has finished, which drops any items a
chunk did not consume (after an early `any`/`all` exit or a callback error, or
in chunks never submitted). Each item is dropped exactly once.

`filter_value(value=True)` follows the serial rules: `value` is evaluated once,
on the calling thread, takes the item type, and is compared with `==`. Every
chunk compares against that one value, so the items (or, for `&T` items, the
referenced values) must be copyable (scalars, `str`, and tuples of them); use `filter` for other item types. The value must
also pass the worker checks.

**Chunks.** For parallel terminals the source is split into contiguous chunks, and each chunk runs the
fused steps as one pool job. By default the chunk count is the
pool's worker count, read when the pipeline runs. `.par(&pool, chunks=N)` sets
it explicitly; `N` has type `Positive[i64]`. A positive literal converts at
compile time; zero or negative literals are compile errors. Convert a computed
count once with `Positive.try_from(count)?`, which returns `RangeError.OutOfRange`
for zero or negative values. An input with fewer items than the count gets
one chunk per item, so no chunk is empty. Chunk boundaries depend only on the
input length and the count, never on scheduling.

**Terminals.**

| Terminal | Result |
|---|---|
| `collect()` | `Result[list[U], PoolMapError]`, in input order |
| `try_collect()` on `Result[U, E]` items | `Result[list[U], ParallelError[E \| AllocError]]` |
| `count()` | `Result[i64, PoolMapError]` |
| `any(keep)`, `all(keep)`; `any()`, `all()` on `bool` items | `Result[bool, PoolMapError]` |
| `sum()` on integer items | `Result[T, PoolMapError \| OverflowError[T]]` |
| `sum()` on float items | `Result[T, PoolMapError]` |
| `min()`, `max()` | `Result[Option[T], PoolMapError]` |
| `reduce(f)` | `Result[Option[T], PoolMapError]` for `(T, T) -> T`; `Result[Option[T], PoolMapError \| E]` for `(T, T) -> Result[T, E]` |

`try_collect` reports the lowest-index error across chunks, as
[`map_result`](../../facilities/03-concurrency/parallel-map.md) does; worker
chunk allocation failure is `ParallelError.Worker(AllocError)`. `any` and `all`
evaluate every chunk with no cross-chunk short-circuiting.

Integer `sum` retains each chunk's mapped numeric values, waits for the jobs
to finish, then adds the values serially in input order. It returns the first
`OverflowError[T]`, with the exact `wrapped` result of the failing addition,
whenever the serial left-to-right running total would leave the type's range.
Later cancellation does not erase an overflow; an incoming negative total can
rescue a prefix that would overflow if its chunk started at zero. This ordinary
`Result` contract is independent of the caller's default, `checked:` or
`unchecked:` mode. Map and filter callbacks are not replayed to find the error;
on a successful mapping pass each runs exactly once per item reaching it.
Allocation or submission failure can prevent some items from being visited.

Floating-point `sum` adds each chunk serially, then adds the chunk totals in
input order, preserving IEEE behavior (including infinity and NaN). It can
differ from the serial sum, since chunk totals regroup the additions; it is
deterministic for a given input length and chunk count.
With the default count, a different pool size can change the result; pass
`chunks=N` when the same answer is needed from any pool.

`min` and `max` take each chunk's serial result and combine them in input
order, so they equal the serial results: the first NaN in input order wins,
and `-0.0` is less than `0.0`. Empty input gives `Nothing`.

`reduce(f)` takes a named function `(T, T) -> T` or
`(T, T) -> Result[T, E]`. The latter returns
`Result[Option[T], PoolMapError | E]`, preserving E without wrapping it in
`ParallelError`. Like float `sum`, it reduces each
chunk serially, left to right, on its worker, then reduces the chunk results in
input order, skipping chunks with no items; empty input gives `Nothing`. No list
of all items is built. The result is deterministic for a given input length and
chunk count, but it can differ from the serial left fold when `f` is not
associative, and with the default count a different pool size can change it.
Code that needs one grouping for any pool or chunk count can collect the items
and use [`pool.reduce_tree`](../../facilities/03-concurrency/parallel-reduce.md),
whose fixed adjacent-pair tree does not depend on the worker count. Neither
reduction uses integer `sum`'s serial-prefix grouping.

For a fallible reducer, each chunk stops at its first callback error, and all
accepted chunk jobs drain before results are inspected. Infrastructure failure
returns `PoolMapError` first; otherwise the earliest failed chunk (or earliest
cross-chunk combine error) wins. Empty input and singleton chunks invoke no
combining callback. Inline closures and indirect `Callable` reducers are
unsupported; named generic functions are accepted.

**Errors and order.** A closed pool returns `ParallelError.Shutdown` from
`try_collect` and `PoolMapError.Shutdown` from other terminals; allocation
failures use the corresponding `Allocation` variant. Callbacks may run in any
order on any worker, and every submitted chunk drains before the terminal
returns (releasing partial outputs and captures once). Enumeration index
overflow traps as in serial `enumerate`, even inside `checked:`.

Arguments are evaluated in written order, as in a serial pipeline: the source,
the `enumerate` start, the pool and `chunks` arguments of `par`, then each later
step's value or callback captures and the terminal's arguments, left to right.
The pool stays borrowed until the terminal returns, so a later argument cannot
move it.

**Cost.** Splitting a list or range allocates one small list of chunk bounds
without copying the source's rows. Each chunk is one pool job,
and its worker reads the items from the source's rows. Collecting terminals allocate one
output list per chunk, then append each chunk's storage to one reserved result
list. Integer `sum` also allocates a numeric output list per chunk and retains
all surviving mapped values until the ordered addition pass; this uses O(n)
temporary numeric storage, not just O(chunks) totals. It does not build a
flattened list. The scalar additions themselves allocate nothing, but the
parallel terminal is allocating and fallible. Float `sum` and `reduce` allocate
nothing beyond the chunk lists and the jobs.

Each chunk is still a pool job, so with fewer than a few thousand cheap items
the job overhead exceeds the work. See the
[parallel pipeline measurements](../../../development/profiling-parallel-pipeline-results.md#parallel-pipelines).

### Streaming worker results

`.merge()` yields results in source order. `.merge_unordered()` yields
items from whichever batch is ready, preserving order within each batch.
A slow first batch can delay ordered output. Both produce a
`Generator[Result[U, PoolMapError | FutureError]]`. A `for` loop can use
`item?` to propagate failures. A serial `.take(10).try_collect()?` collects
the first ten items. A plain `.count()` counts yielded items, including an error item. If a map
already returned a `Result`, its result is the inner value and its error
stays distinct. [Writing merged results to a file](../../../tutorial/05-iteration/parallel-pipelines.md#write-results-as-they-arrive)
shows a single writer.

The thread advancing the generator runs all later adapters. Construction
evaluates the source, pool, and callback captures in written order. The first
pull starts submission. Workers own bounded batches of input. An owned list
moves its elements. For a borrowed list, each element must be copyable.
The worker receives a shared reference to the copy in its batch. Pass an
owned list for affine input elements. Both adapters require
owned worker outputs. The generator keeps the pool and any borrowed input
live while it can be advanced.

Jobs process at most 64 input items each. The requested chunk count (the
worker count by default) sets the target batch size by dividing the input
length and rounding up, subject to that cap. The smaller of the worker
count and requested chunk count limits the number of jobs in flight. Submission
resumes as the consumer finishes batches. The pool's queue capacity is
separate. When other jobs fill that queue, the stream can yield a ready batch
while it waits to submit more work. Unordered ties between ready batches have no guaranteed order.

Dropping the stream waits for its accepted jobs and discards buffered output.
A worker must be able to finish when the consumer stops reading.
A pool shutdown during submission or an allocation failure yields one
`Err(PoolMapError)`. Cancellation of an accepted job by `cancel_pending()`
yields `Err(FutureError.Cancelled)`. After this error the stream is exhausted.
Earlier writes and worker side effects are retained. Empty input yields
nothing and submits no jobs.

## Automatic SIMD

Optimized builds use 128-bit vector lanes for two kinds of loop over a
borrowed or consumed list, or a slice view, of integers. No annotation is
needed, and results are the same as with `--fast-compile`.

| Loop | Elements | Requirements |
|---|---|---|
| One `filter`, then `count()` | 8-, 16- and 32-bit integers | The predicate makes one comparison, or two joined by `and`, against constants or immutable by-value captures of the element type |
| `fold`, optionally after `map` | 8- to 64-bit integers | The accumulator has the element type and changes only by `wrapping_add`, `&`, `\|` or `^` |

```plenty
def count_newlines(data: &[u8]) -> i64:
    iter(data).filter(def(b: &u8) -> bool: *b == 10u8).count()

def checksum(words: &list[u32]) -> u32:
    iter(words).map(
        def(x: &u32) -> u32: x.wrapping_mul(3u32).wrapping_add(7u32)
    ).fold(0u32, def(acc: u32, x: u32) -> u32: acc.wrapping_add(x))

def main() -> Result[(), AllocError | IoError]:
    data = [97u8, 10u8, 98u8, 10u8]?
    words = [1u32, 2u32, 3u32]?
    print(count_newlines(&data[:]), checksum(&words))?
    Ok(())
```

```output
2 39
```

- Maps and folds may use `wrapping_add`, `wrapping_sub`, `&`, `|`, `^`,
  constants and captured scalars of the element type. `wrapping_mul` qualifies
  for 16- and 32-bit elements.
- A `for x in xs:` loop with the same body qualifies as a fold.
- The source must be a list, borrowed or consumed, or a shared view. A mutable
  view runs one element at a time, as does consuming a
  [`Bytes`](../../stdlib/bytes.md) buffer or looping over a `bytes` value;
  iterate over `&data[:]` instead.
- A `filter` predicate may be a named function. A named function in a map or
  fold runs one element at a time.
- The scalar loop finishes the last one to sixteen elements, so inputs shorter
  than a vector gain nothing and pay a small setup cost.
- Checked arithmetic, floating-point folds, conversions between types and other
  adapters run one element at a time.

Integer `clist` columns have the same
[filter counts](../../facilities/01-builtins/clists.md#automatic-simd-counts).
Use [`std.simd`](../../stdlib/simd.md) to write lanes explicitly.

## Cost

A local (non-parallel) pipeline adds no heap allocation or per-adapter
generator frame; sources, callbacks, and destructors keep their own costs:

- **Reservation:** `collect()` reserves once for known-length range or list
  pipelines using only `map`, `take`, `skip`, `enumerate`, or `chain` of two
  known-length sides; `filter`, `filter_value`, `zip`, `zip_longest`,
  `flat_map`, and unknown-length sources grow as needed.
- **Callbacks:** Closure literals lower directly into the loop; small leaf
  callbacks inline in optimized builds (see
  [call-site inlining](../../toolchain/02-architecture/emission.md#call-site-inlining)
  and the [serial pipeline benchmark](../../../development/profiling-pipeline-results.md#serial-pipeline-callbacks)).
- **Explicit `.generator()`:** Adds one suspension frame for the whole
  pipeline rather than one per adapter.

See the [fluent iterators design proposal](https://github.com/plentylang/completed-proposals/blob/main/fluent-iterators.md)
for design rationale.
