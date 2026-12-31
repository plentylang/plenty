# Syntax cheat sheet

A compact summary of everyday Plenty, for readers who already know Python. Every
program on this page runs as a test, so the forms shown are current. Each
section links to the reference, which remains authoritative. The
[tutorial](../../tutorial/index.md) teaches the same material in order, and the
[standard library catalogue](../stdlib/index.md#modules) links to each module’s reference.
Clients for database servers are [packages](../stdlib/client-packages.md).

Builds optimize by default. Use `plenty --fast-compile FILE`,
`plenty script --fast-compile FILE`, or `plenty run --fast-compile` for shorter
edit-run cycles in large projects; runtime checks stay enabled. Package output
is in `target/optimized/` by default or `target/fast-compile/` with that flag.

## Raw text and conditional patterns

```plenty
import std.regex

def main() -> Result[(), IoError | std.regex.RegexError]:
    code = std.regex.compile(r"ID-(?P<n>\d+)")?
    if Some(g) = code.fullmatch("ID-42")?:
        print(g["n"])?
    Ok(())
```
```output
42
```

## Programs and printing

```plenty
def main() -> Result[(), AllocError | IoError]:
    # print returns Result[(), IoError]; `?` propagates the error.
    print("hello", 42)?
    # Collection literals allocate, so they return Result[_, AllocError].
    names = ["Ada", "Grace"]?
    print(len(names), names)?
    Ok(())
```
```output
hello 42
2 ["Ada", "Grace"]
```

Executable statements live in functions; module scope holds only declarations,
imports, `const` values, and compile-time `assert` checks. `main` returns `()`, `i32`,
`Result[(), E]`, or `Result[i32, E]`. A `Result` cannot be silently discarded:
use `?`, `match`, or `drop(result)`. See [entrypoint](../language/02-source/entrypoint.md),
[source files](../language/02-source/index.md), and [branches](../language/04-expressions/branches.md).

Imports and type aliases can also appear inside functions. Both names below
are visible from their declaration to the end of the block.

```plenty
def main() -> Result[(), IoError]:
    import std.math as math
    type Count = i64
    count: Count = math.max(3, 9)
    print(count)?
    Ok(())
```
```output
9
```

## Bindings and numbers

```plenty
import std.math as math

def main() -> Result[(), IoError | ParseError | OverflowError[i64]]:
    mut count = 0
    count += 1
    small = 7u8
    ratio: f64 = 1.5
    total = f64(count) + ratio
    print(count, small, total)?
    print(7 // 2, -7 // 2, 7 % 2, 7.0 / 2.0)?
    base = 2
    print(base.pow(10), (3).pow(2), math.abs(-4)?, math.max(3, 9))?
    print(i64.MAX, u8(200), i64.parse(" 12 ")?)?
    Ok(())
```
```output
1 7 2.5
3 -4 1 3.5
1024 9 4 9
9223372036854775807 200 12
```

- Bindings are immutable; `mut` declares a mutable one, once.
- There is no `int`: unsuffixed integers are `i64`, floats `f64`. Suffixes:
  `7u8`, `1.5f32`, `19.99d` (exact [decimal](../stdlib/decimal.md)). Integers may be hexadecimal, octal, or binary (`0xFFu8`,
  `0o755`, `0b1010`) and use `_` separators (`1_000_000`).
- Types never widen implicitly; cast with `f64(n)`, `u8(n)` (traps if out of
  range), `T.try_from(n)` (also for floats), or `T.wrapping_from(n)`. `T.parse(text)` returns
  `Result[T, ParseError]`.
- `//` floors; `%` is integer-only; no `**` (use `x.pow(n)`). Integer
  arithmetic returns errors from the function (`OverflowError[T]`,
  `ZeroDivisionError`, `ShiftCountError[T]`), omitted when
  [interval analysis](../language/03-types/intervals.md) or literal/constant
  divisors and shift counts prove safety. Operators still produce plain
  numbers, so return `Ok(...)` explicitly.
- `abs`, `min`, `max`, and `sum` come from [`std.math`](../stdlib/math.md).

Use `checked:` for local recovery instead of returning arithmetic errors from
the function, or `unchecked:` to assert preconditions and trap on violation:

```plenty
def scaled(n: i64, d: i64) -> Result[i64, OverflowError[i64] | ZeroDivisionError]:
    checked:
        n * 1000 // d

def main() -> Result[(), IoError]:
    print(scaled(7, 2).unwrap(), scaled(7, 0).is_err(), scaled(i64.MAX, 1).is_err())?
    Ok(())
```
```output
3500 True True
```

- Each function and closure keeps its own arithmetic contract; `?`, `return`,
  `break`, and `continue` inside `checked:`/`unchecked:` act on the enclosing
  function or loop.
- Domain types (`NonZero[T]`,
  [`Positive[T]`, `NonNegative[T]`](../language/03-types/numbers.md#positive-and-non-negative-integers),
  [`Bounded[T, lo, hi]`](../language/03-types/bounded.md)) convert literals at
  compile time, check computed values with `try_from(n)?`, and read back via
  `.get()`.
- Float arithmetic follows IEEE 754; use `x.div_checked(y)` for recoverable
  zero division.

See [numbers](../language/03-types/numbers.md#checked-blocks) and
[assignment](../language/04-expressions/assignment.md).

## Text

```plenty
def main() -> Result[(), AllocError | IoError]:
    name = "Ada"
    greeting = ("Hello, " + name)?
    print(greeting)?
    print(f"{name} has {len(name)} letters; pi is {f64.PI:.2f}")?
    words = "a,b,,c".split(",")?
    print(words, "-".join(&words)?, "  x ".strip()?)?
    print("hello".find("l"), "hello".startswith("he"), "ll" in "hello")?
    print(name[0], name[-1], "hello"[1:3]?, str.from(42)?)?
    Ok(())
```
```output
Hello, Ada
Ada has 3 letters; pi is 3.14
["a", "b", "", "c"] a-b--c x
Option[i64].Some(2) True True
A a el 42
```

In `print(f"{name}")?` the final `?` also handles building the f-string.

`str` is immutable. Building text returns `Result[str, AllocError]` (or adds
`FormatError` for f-strings with custom formatting hooks); `?` binds tighter
than `+`, so write `(a + b)?`. Escapes are `\n`, `\t`, `\r`, `\0`, `\\`, quotes,
and `\u{H...}`. `len` counts Unicode scalars; `byte_len()` counts bytes.
`name[1:]?` copies, while `&name[1:]` borrows a `&strview` (alias `&substr`); a
`&strview` parameter accepts `s`, `&s`, or `&s[a:b]` without copying. See
[text](../facilities/01-builtins/text.md),
[format strings](../language/04-expressions/format-strings.md), and
[substring views](../language/04-expressions/slices.md#substring-views).

## Collections

```plenty
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut items = [3, 1, 2]?
    items.append(4)?
    items.sort()
    print(items, items[0], items[-1], items.get(10))?
    print(items[1:3]?, items[::-1]?, items.pop(), 2 in items)?

    mut counts: dict[str, i64] = {}?
    for word in "a b a".split()?:
        *counts.get_or_insert(word, 0)? += 1
    counts.insert("b", 5)?
    match counts.get_mut("a"):
        case Some(count):
            *count += 10
        case Nothing:
            pass
    print(counts, counts.get("z"))?
    for word, count in counts.items():
        print(word, *count)?
    print(len(counts.keys()), "a" in counts.keys())?

    mut seen = {1, 2}?
    seen.add(2)?
    squares = [n * n for n in range(5) if n % 2 == 0]?
    print(len(seen), squares)?
    Ok(())
```
```output
[1, 2, 3, 4] 1 4 Option[i64].Nothing
[2, 3] [4, 3, 2, 1] Option[i64].Some(4) True
{"a": 12, "b": 5} Option[i64].Nothing
a 12
b 5
2 True
2 [0, 4, 16]
```

- Displays, comprehensions, `append`, `insert`, and `add` allocate and return
  `Result`; empty displays need a type (`xs: list[i64] = []?`). List
  [`insert(i, value)?`](../facilities/01-builtins/lists.md#insertion) returns
  `AllocError | IndexError[T]`.
- Indexing a missing element or key traps; use `get` (`Option[T]`), `get_ref`,
  or `get_mut`.
- Dictionaries have no indexed assignment: use `insert(k, v)?`, `get_mut(k)`,
  `get_or_insert(k, default)?`, `get_or_insert_with(k, factory)?`,
  `get_or_insert_bytes(&bytes[a:b], default)?`, or
  `for v in (&mut d).values():` / `(&mut d).items():`.

See [collections](../facilities/01-builtins/collections.md),
[lists](../facilities/01-builtins/lists.md), and
[dictionaries](../facilities/01-builtins/dictionaries.md).

## Tuples

```plenty
def div_mod(a: i64, b: i64) -> Result[(i64, i64), OverflowError[i64] | ZeroDivisionError]:
    Ok((a // b, a % b))

def main() -> Result[(), AllocError | IoError | OverflowError[i64] | ZeroDivisionError]:
    pair = (42, "cm")
    single: (i64,) = (7,)
    print(pair, pair[0], pair[-1], single[0])?
    quotient, remainder = div_mod(7, 2)?
    print(quotient, remainder, (1, "b") < (1, "c"))?
    mut point = (1, 2)
    x = &mut point[0]
    *x += 10
    print(point)?
    for n, unit in [(1, "kg"), (2, "m")]?:
        print(n, unit)?
    Ok(())
```
```output
(42, "cm") 42 cm 7
3 1 True
(11, 2)
1 kg
2 m
```

Tuples allocate nothing. Indices are integer literals; negative ones count from
the end, so `pair[-1]` is `pair[1]`. There is no `pair[0] = value`, so assign
through `&mut pair[0]`. Moving an owned component out needs whole-tuple
unpacking, including nested targets such as `(x, y), label = value`.
Starred targets are unsupported. `match` accepts tuple patterns such as
`case (Some(a), Some(b)):`. See
[tuples](../language/03-types/tuples.md) and
[assignment to several targets](../language/04-expressions/assignment.md#several-targets).

## Control flow and matching

```plenty
def classify(n: i64) -> str:
    match n:
        case 0:
            "zero"
        case 1 | 2 | 3:
            "small"
        case _:
            "many"

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut pending = [8, 4, 0]?
    while Some(i) = pending.pop():
        print(i, classify(i))?
    mut n = 4
    while n > 0:
        n -= 1
        if n == 2:
            continue
        elif n == 0:
            break
        print("n", n)?
    parity = "even" if n % 2 == 0 else "odd"
    print(parity)?
    for index, mut word in enumerate([" tea ", " coffee "]?):
        word = word.strip()?
        print(index, word)?
    Ok(())
```
```output
0 zero
4 many
8 many
n 3
n 1
even
0 tea
1 coffee
```

`for mut x in xs:` lets you reassign the local `x`. Use `for x in &mut xs:`
to write through `*x` to an element of a mutable list.

Block `if`, `match`, and `with` can supply the whole value of a binding, a
single-place assignment, or a `return`. With `text = with open(path)? as file:`,
the body can end in `file.read()?` and the owned text is available after the
file closes. See [conditional values](../language/04-expressions/branches.md#an-if-as-a-statements-value)
and [resource scopes](../language/08-errors/03-resource-scopes.md).

Use `with use(&provider):` to select a default allocator for a block and
its helpers. `with system():` selects system storage and `current()` shares
the active handle. [Scoped selection](../stdlib/alloc.md#scoped-selection)
ends when the block exits. Returned collections keep their storage.

[`with scratch(4096)?:`](../stdlib/alloc.md#isolated-scratch-storage)
reclaims temporary storage on exit. Finish with a value such as `len(rows)`
or copy out an owned result with `promote(rows)?`. For repeated batches,
nest `with scratch()?:` inside `with scratch_space(4096)?:`.

A suite's final expression is its value, so `return` is only needed for early
exits. An ordinary condition requires `bool`. A loop written
`while pattern = expression:` tests the pattern on each evaluation and ends
at the first mismatch. Chained comparisons
and loop `else` are rejected. `match` works on enums, classes, tuples, integers, `str`,
and `bool`, must be exhaustive, and has no guards. Tuple patterns nest within
enum/class payloads and each other. See
[matching](../language/04-expressions/matching.md) and
[loops](../language/04-expressions/loops.md).

## Functions and closures

```plenty
def scale(value: i64, factor: i64 = 2) -> Result[i64, OverflowError[i64]]:
    Ok(value * factor)

def increment(value: i64) -> Result[i64, OverflowError[i64]]:
    Ok(value + 1)

def apply[F: Callable[[i64], Result[i64, OverflowError[i64]]]](f: &F, value: i64) -> Result[i64, OverflowError[i64]]:
    f(value)

def main() -> Result[(), IoError | OverflowError[i64]]:
    print(scale(5)?, scale(5, factor=10)?)?
    offset = 100
    shift = def [offset](value: i64) -> Result[i64, OverflowError[i64]]:
        Ok(value + offset)
    print(apply(&increment, 1)?, apply(&shift, 1)?)?
    print(apply(&(def(value: i64) -> Result[i64, OverflowError[i64]]: Ok(value * 3)), 2)?)?
    Ok(())
```
```output
10 50
2 101
6
```

Every parameter and result has a type. Anonymous functions are
`def(params) -> T:`; `lambda` is rejected. Captures are explicit:
`def [x, mut y, &z, &mut w](...)`. Accept callbacks as `F: Callable[...]`
with `&F`, which takes named functions and closures; use `&mut F` for a
closure that changes a `mut` capture. See
[signatures](../language/06-functions/01-signatures-and-calls.md),
[function values](../language/06-functions/02-function-values.md), and
[closures](../language/06-functions/03-closures.md).

## Classes and enums

```plenty
@copy
class Point:
    x: f64
    y: f64

class Counter:
    name: str
    hits: i64

    def bump(self: &mut Counter) -> Result[(), OverflowError[i64]]:
        self.hits += 1
        Ok(())

    def report(self) -> i64:
        self.hits

@copy
enum Shape:
    Dot
    Circle(f64)
    Rect(f64, f64)

    def area(self) -> f64:
        match self:
            case Shape.Dot:
                0.0
            case Shape.Circle(radius):
                f64.PI * *radius * *radius
            case Shape.Rect(width, height):
                *width * *height

def unused(counter: &Counter) -> bool:
    match counter:
        case Counter(_, 0):
            True
        case Counter(name=_, hits=_):
            False

def main() -> Result[(), IoError | OverflowError[i64]]:
    mut counter = Counter("clicks", 0)
    counter.bump()?
    counter.bump()?
    print(counter.report(), counter)?
    print(Shape.Rect(2.0, 3.0).area(), Shape.Dot)?
    origin = Point(0.0, 0.0)
    mut shifted = origin
    shifted.x = 1.5
    print(origin, shifted)?
    print(unused(&counter))?
    Ok(())
```
```output
2 Counter(name="clicks", hits=2)
6.0 Shape.Dot
Point(x=0.0, y=0.0) Point(x=1.5, y=0.0)
False
```

- **Construction & receivers:** Classes have typed fields, a generated positional constructor, and no inheritance. An explicit `__init__` returns `()` or `Result[(), E]` (producing `Result[Class, E]`, with explicit `Ok(())`); construction adds no allocation error. Bare `self` borrows shared; `self: &mut Class` mutates; `self: Class` moves the receiver.
- **Membership:** A shared `def contains(self, item: i64) -> bool` enables `item in container` and `item not in container`. See [collection rules](../facilities/01-builtins/collections.md).
- **Move, copy, and fields:** Classes and enums move by default. `@copy` makes a class or enum copyable when all fields/payloads copy (no `__del__`); `T: CopyType` constrains generics ([copy classes](../language/03-types/classes.md#copy-classes), [copy enums](../language/03-types/enums.md#copy-enums)). Moving a field out of an owned binding disables whole-object use until reassigned ([moving fields](../language/05-ownership/01-bindings-moves-and-copies.md#moving-fields)).
- **Newtypes & operators:** `@newtype` on a one-field class forwards operators ([newtype forwarding](../language/04-expressions/operators.md#newtype-forwarding)); [`@coerce`](../language/03-types/classes.md#newtype-argument-coercion) also supplies the field to matching arguments. Classes and enums may define [arithmetic hooks](../language/04-expressions/operators.md) (`__add__`, `__rmul__`, `__neg__`, `__iadd__`); other `__name__` methods (`__eq__`, `__lt__`, `__str__`, `__len__`) are [rejected](../language/04-expressions/operators.md#reserved-method-names) (use `display`/`debug` and named methods).
- **Ordering:** `def __cmp__(self, other: &T) -> Order` gives a class or enum all six comparison operators, `sort`, `Heap`, `min`/`max` and ordered tuples. Compare parts with `a.compare(&b)`; chain them with `.then(...)` and flip one with `.reverse()`. A type with `__cmp__` is not a dictionary key. See [equality, ordering and hashing](../language/04-expressions/operators.md#equality-ordering-and-hashing).
- **Matching:** Enum variants are always qualified (`Shape.Dot`); matching a borrowed enum binds references (`*` to dereference). `case Counter(name, hits=0)` destructures a class with every field named once ([class patterns](../language/04-expressions/matching.md#class-patterns)). See [classes](../language/03-types/classes.md), [enums](../language/03-types/enums.md), and [borrowed matching](../language/05-ownership/06-borrowed-matching.md).

## Option, Result, and errors

```plenty
def parse_pair(text: str) -> Result[(i64, i64), AllocError | ParseError]:
    parts = text.split(",")?
    if len(parts) != 2:
        return Err(ParseError.Invalid)
    Ok((i64.parse(parts[0])?, i64.parse(parts[1])?))

def first_even(values: &list[i64]) -> Option[i64]:
    two: NonZero[i64] = 2
    for value in values:
        if *value % two == 0:
            return Some(*value)
    Nothing

def main() -> Result[(), AllocError | IoError | ParseError]:
    print(parse_pair("3,4")?)?
    match parse_pair("3"):
        case Ok(pair):
            print(pair)?
        case Err(error):
            print("bad input:", error)?
    values = [1, 3, 6]?
    print(first_even(&values), first_even(&values).unwrap_or(0))?
    print(first_even(&values).ok_or(ParseError.Invalid)?)?
    Ok(())
```
```output
(3, 4)
bad input: ParseError.Invalid
Option[i64].Some(6) 6
6
```

There is no `None` and no exceptions: absence is `Option[T]`
(`Some(x)`/`Nothing`), failure is `Result[T, E]` (`Ok(x)`/`Err(e)`). `?`
returns early on `Nothing` or `Err`; the function's error type must equal the
source's or contain it in an `A | B` union. `?` never converts an `Option` into
a `Result`: use `ok_or(error)?`. To wrap an error, map it explicitly:
`print(line).map_error(AppError.Io)?`. `unwrap()` traps. `print` shows the full
enum name, as in `Option[i64].Some(6)`. See
[propagation](../language/08-errors/01-sums-and-propagation.md) and
[anonymous sums](../language/03-types/anonymous-sums.md).

## Ownership and borrowing

```plenty
def total(values: &list[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for value in values:
        sum += *value
    Ok(sum)

def double_all(values: &mut list[i64]) -> Result[(), OverflowError[i64]]:
    for value in values:
        *value *= 2
    Ok(())

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut values = [1, 2, 3]?
    print(total(&values)?, total(values)?)?
    double_all(&mut values)?
    backup = copy(values)?
    moved = values
    print(moved, backup)?
    label = "team"
    other = label
    print(label, other)?
    Ok(())
```
```output
6 6
[2, 4, 6] [2, 4, 6]
team team
```

- **Copy vs. move:** Numbers, `bool`, `str`, `bytes`, ranges, and named function
  values copy. A tuple, `Option`, `Result`, or anonymous sum (`A | B`) copies
  when all of its parts copy. A class or enum copies only when it is declared
  `@copy`, and a generic one only when its payloads or fields also copy. Every
  other value moves: collections, boxes, closures that capture, generators, and
  other class or enum instances.
- **Explicit duplication:** `copy(x)?` duplicates eligible mutable values
  (retaining nested [`Shared`](../facilities/01-builtins/shared.md) handles);
  custom `__del__`, recursive data, generators, and captured closures cannot be
  copied.
- **Borrowing:** `&x` borrows shared; `&mut x` borrows exclusively. A `&T` or
  `&[T]` parameter borrows an owner implicitly (`&mut` is always written).
  Iterating `&list` yields `&T` (read with `*`). References cannot be stored in
  ordinary classes, enums, tuples, or collections.

See [moves and copies](../language/05-ownership/01-bindings-moves-and-copies.md)
and [borrowing](../language/05-ownership/02-borrowing.md).

## Generators

```plenty
def countdown(start: i64) -> Generator[i64]:
    mut n = start
    while n > 0:
        yield n
        # The loop proves 1 <= n <= i64.MAX, so decrement cannot overflow.
        unchecked:
            n -= 1

def main() -> Result[(), AllocError | IoError]:
    for n in countdown(3):
        print(n)?
    print(list(countdown(4))?, countdown(5).any(def(n: &i64) -> bool: *n == 2))?
    Ok(())
```
```output
3
2
1
[4, 3, 2, 1] True
```

A function containing `yield` returns `Generator[T]`; its body cannot use `?`.
Generators have the [pipeline](#local-pipelines) methods, such as
`any(predicate)`. See [generators](../language/09-iteration/03-generators.md).

## Local pipelines

- **Chains & lifetimes:** Build fluent pipelines with `iter(source).map(f).filter(p)` (generators expose the same methods) and consume them in a loop or terminal (`fold`, `count`, `collect`, etc.). Borrowed sources and captures stay borrowed until consumed. Use `.generator()` to package owned sources/captures (or parameter borrows) into a passable/returnable `Generator[T]`.
- **Adapters:** `enumerate`, `zip`, and `zip_longest` (with optional `fill=...`, else `Option` pairs) produce spread pair items; collect owned pairs into a typed `dict[K, V]` with `collect()`. `a.chain(b)` concatenates same-typed sources; `flat_map(f)` flattens owned iterable results; `filter_value(v)` keeps items equal to `v` (`True` by default, accepting `v` or `&v` for borrowed items).
- **Parallel streams:** After `.par(&pool).map(f)`, `.merge()` yields ordered fallible items and `.merge_unordered()` yields ready batches ([streaming worker results](../language/09-iteration/06-pipelines.md#streaming-worker-results)). See [local iterator pipelines](../language/09-iteration/06-pipelines.md).

```plenty
def add_square(total: i64, value: i64) -> Result[i64, OverflowError[i64]]:
    Ok(total + value * value)

def add_result(total: i64, value: Result[i64, OverflowError[i64]]) -> Result[i64, OverflowError[i64]]:
    Ok(total + value?)

def squares(stop: i64) -> Generator[Result[i64, OverflowError[i64]]]:
    iter(range(stop)).map(def(n: i64) -> Result[i64, OverflowError[i64]]: Ok(n * n)).generator()

def main() -> Result[(), IoError | OverflowError[i64]]:
    values = iter(range(5))
    print(values.try_fold(0, add_square)?)?
    print(squares(4).try_fold(0, add_result)?)?
    Ok(())
```
```output
30
14
```

## Python habits that Plenty rejects

| Python | Plenty |
| --- | --- |
| Statements at module level | Put them in `main` |
| `int`, `float` | `i64`, `f64`, or another width |
| `None` | `Nothing` in an `Option[T]` |
| `try`/`except`, `raise` | Return `Result`; handle with `?` or `match` |
| `xs = [1, 2]` | `xs = [1, 2]?` |
| `print(x)` as a statement | `print(x)?` |
| `"a" + b` | `("a" + b)?`, or an f-string with `?` |
| `x ** n` | `x.pow(n)` |
| `range(a, b, step)` with a computed step | `range(a, b, NonZero.try_from(step)?)`; a literal step converts |
| `abs(x)`, `min`, `max`, `sum(xs)` | Import `std.math`. Use `abs(x)?` or `abs_float(x)`, `min`, `max`, and `sum(&xs)?` for integer items or `sum(&xs)` for floats |
| `if items:` | `if len(items) > 0:` |
| `a < b < c` | `a < b and b < c` |
| `xs[1:3]`, `s[1:3]` | `xs[1:3]?`, `s[1:3]?`: a slice allocates a copy; `&xs[1:3]` borrows a list view, and `&s[1:3]` a `&strview`, in place |
| `lambda x: x + 1` | `def(x: i64) -> Result[i64, OverflowError[i64]]: Ok(x + 1)` inside brackets |
| `map(f, xs)`, `filter(p, xs)`, `reduce(f, xs, init)` | `iter(&xs).filter(p).map(f)`, `.fold(init, f)`; no import |
| `any(flags)`, `all(p(x) for x in xs)` | `iter(&flags).any()`, `iter(&xs).all(p)` |
| `d[k] = v` | `d.insert(k, v)?`, which adds or replaces |
| `d[k] += 1` | `*d.get_or_insert(k, 0)? += 1`, or `*v += 1` on `Some(v)` from `d.get_mut(k)` |
| `case x if x > 0:` | Test inside the arm |
| `class B(A):` | Composition or a [protocol](../language/07-generics/protocols.md) |
| Global variables | Pass values as parameters; `const` holds a number, quantity, `bool`, `str`, or `bytes` computed at compile time |
| `y = xs`, then using `xs` | `y = copy(xs)?`, or borrow with `&xs` |
| A name first bound inside an `if`, loop, or `match` arm, used after it | Bind `name = if condition:` (or `name = match value:`), or use `a if cond else b`; the binding ends with its block. Only [`if const`](../language/02-source/target-conditionals.md) arms open no scope |
| `x is None` | `x.is_none()`, or `match` on `Some`/`Nothing` |
| `"-" * 3` | `"-".repeat(3)?` |
| `del xs[i]` | `xs.pop(i)`, which returns an `Option` |
| `assert x` in a function | Return an error: `if not x: return Err(...)` |
| `xs.sort(key=key)` | `xs.sort_by_cached_key(key)?` for one key per element and stable ties |
| `xs.sort(reverse=True)` | `xs.sort(True)` |
| `open(path, "rb")` | `std.io.open_file(path, "r")?` for bytes; [modes](../facilities/02-io/files.md) take no `b` or `t` letter |

Three of the most common rejections:

```plenty-error
def main() -> ():
    print("hello")
    return
```
```error
cannot implicitly discard a Result
```

```plenty-error
def main() -> ():
    x = 2 ** 3
```
```error
exponentiation with `**` is not supported; use `base.pow(exponent)`
```

```plenty-error
def main() -> Result[(), AllocError | IoError]:
    values = [1, 2]?
    moved = values
    print(values)?
    Ok(())
```
```error
use of moved binding `values`
```

Run `plenty --check FILE` to type-check without building.

## Specialized features

| Feature | Reference |
| --- | --- |
| Fixed-capacity, static, and custom-allocator collections (`FixedList`, `StaticList`, `ListLike`) | [`std.alloc`](../stdlib/alloc.md) |
| Fixed inline `array[T, N]` and value generics (`const N: i64`) | [Arrays](../language/03-types/arrays.md), [value parameters](../language/07-generics/values.md) |
| Columnar storage (`clist[T]`) | [Columnar lists](../facilities/01-builtins/clists.md) |
| Derived JSON/TOML serialization (`@serial`) | [`@serial`](../stdlib/serial-derive.md) |
| Protocol associated types (`type Item`, `S: Source[Item = i64]`) | [Associated types](../language/07-generics/protocols.md#associated-types) |
| Compile-time dimensions and `Quantity[T, D]` | [Dimensions](../language/03-types/dimensions.md), [quantities](../language/03-types/quantities.md), [`std.units`](../stdlib/units.md) |
| Borrowed view classes and user iterators (`next(self: &mut Cursor)`) | [View classes](../language/05-ownership/view-classes.md), [user iterators](../language/09-iteration/08-user-iterators.md) |
| Foreign C exports, raw host interfaces, and initialized C objects | [Raw host interfaces](../facilities/04-interop/raw-host-interfaces.md), [host threads](../facilities/04-interop/host-threads.md#host-protocol-callbacks), [exported objects](../facilities/04-interop/exported-objects.md) |
