# Slices

A subscript whose brackets contain a top-level `:` is a slice. It copies the
selected elements into a new value and returns `Result[_, AllocError]`, so the
copy is visible as a `?`. A tuple slice allocates nothing and returns the tuple
itself (see [tuple slices](#tuple-slices)):

```plenty
def main() -> Result[(), AllocError | IoError]:
    xs = [0, 1, 2, 3, 4, 5]?
    print(xs[1:3]?)?
    print(xs[-2:]?)?
    print(xs[::2]?)?
    print(xs[::-1]?)?
    print("Aé🙂Z"[1:3]?)?
    Ok(())
```

```output
[1, 2]
[4, 5]
[0, 2, 4]
[5, 4, 3, 2, 1, 0]
é🙂
```

## Syntax

```text
slice = primary "[" [start] ":" [stop] [":" [step]] "]"
```

`xs[:]`, `xs[::]`, `xs[a:]`, `xs[:b]`, `xs[::c]` and `xs[a:b:c]` are all
slices. A slice has the precedence of indexing and the other postfix forms:
`xs[1:3]?[0]` indexes the copy and `s[1:]?.upper()?` calls a method on it.
A comma inside slice brackets is rejected: there are no multi-dimensional
subscripts. The receiver, then each written bound, evaluate once from left to
right. The receiver is only read, so a named receiver stays usable.

## Bounds and steps

`start` and `stop` are `i64` expressions or references to `i64`; other integer
types need a cast such as `i64(n)`. Positions count elements, Unicode scalars
for `str`, bytes for `Bytes` and `bytes`, and rows for `clist`.

Out-of-range bounds clamp exactly as in Python. A negative bound counts from the
end, and positions outside the receiver select nothing rather than trapping.
Omitted bounds depend on the sign of the step: a positive step runs from the
start to the end, and a negative step runs from the last element back to the
first.

The step has type `NonZero[i64]` and defaults to `1`, so a zero step cannot be
written or computed. A nonzero integer literal converts implicitly, and a literal
`0` is a compile error. A computed step needs an explicit conversion, which
reports a zero step as `RangeError`:

```plenty
def main() -> Result[(), AllocError | IoError | RangeError]:
    xs = [0, 1, 2, 3, 4, 5]?
    step = NonZero.try_from(len(xs) // 2)?
    print(xs[::step]?)?
    print(xs[100:]?)?
    print(xs[-100:2]?)?
    Ok(())
```

```output
[0, 3]
[]
[0, 1]
```

## Receivers and results

| Receiver | Result | Elements |
| --- | --- | --- |
| `list[T]` | `Result[list[T], AllocError]` | Duplicated with `copy()`; `Shared[T]` handles with `share()` |
| `str` | `Result[str, AllocError]` | Unicode scalars |
| `std.bytes.Bytes` | `Result[std.bytes.Bytes, AllocError]` | Bytes |
| `bytes` | `Result[std.bytes.Bytes, AllocError]` | Bytes; no import needed |
| `clist[T]` | `Result[clist[T], AllocError]` | Rows copied column by column |
| Tuple | The selected tuple, or `()`; no `Result` | Components selected at compile time |

A list slice of a nested list copies each selected inner list, so later changes
to the source do not reach the slice. A step-1 slice of a list whose elements
own no storage, such as `list[i64]`, is one block copy. Every slice reserves its
result storage once, before copying; allocation failure returns
`Err(AllocError.OutOfMemory)` and leaves the receiver unchanged.

List brackets do not inherit the source's allocator. To choose a provider for
an owning list copy with the same bounds and step, use
[`out.slice(&xs, ...)`](../../stdlib/alloc.md#copy-a-list-slice-with-an-output-allocator).

A list element type that `copy()` rejects, such as `std.bytes.Bytes`, is a
compile error. Transfer such elements out of an owned temporary with the
[`slice()` method](../../facilities/01-builtins/lists.md#slices) instead. A
`Shared` handle in an element, as in `list[(str, Shared[T])]`, gains another
owner, as [`copy()`](../05-ownership/01-bindings-moves-and-copies.md) does.

A `bytes` literal slice gives an owned `std.bytes.Bytes`. Slice syntax makes the
`Bytes` type available without an `import std.bytes` line; naming the type in a
signature still needs the import. The compiler loads `std.bytes` for this only
when some module of the program could produce a `bytes` value: one with a
`b"..."` literal, `include_bytes`, or the word `bytes`. A program that slices
only lists or text does not load it.

### Tuple slices

Tuple slice bounds and step must be integer literals, because the result type
depends on them: `(1, "two", 3.0)[1:]` has type `(str, f64)`. A slice that
selects no component is `()`. A tuple slice copies components inline and
allocates nothing, so it returns no `Result` and takes no `?`:

```plenty
def main() -> Result[(), IoError]:
    t = (1, "two", 3.0)
    tail: (str, f64) = t[1:]
    print(tail, t[::-1])?
    Ok(())
```

```output
("two", 3.0) (3.0, "two", 1)
```

A tuple whose selected components are affine is rejected; unpack it and copy
the components instead.

A clist receiver must be a named place, and the slice is subject to the same
borrow checks as other [clist](../../facilities/01-builtins/clists.md) reads.
The brackets create ordinary storage. To choose the allocator for the result,
use [`rows[start:stop:step]?` inside `with use(&out):`](../../stdlib/alloc.md#copy-a-columnar-list-slice).

## Slice views

`&xs[a:b]` borrows the selected elements in place, and `&mut xs[a:b]` borrows
them exclusively. A view copies nothing and allocates nothing, so it needs no
`?`. Use one to pass part of a list or buffer to a function:

```plenty
def total(values: &[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for x in values:
        sum += *x
    Ok(sum)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut xs = [1, 2, 3, 4, 5]?
    print(total(&xs[1:4])?)?
    tail = &mut xs[-2:]
    tail[0] = 40
    for x in &mut xs[:2]:
        *x *= 10
    print(xs)?
    Ok(())
```

```output
9
[10, 20, 3, 40, 5]
```

The bounds clamp as for a copying slice, so a view is empty rather than out of
range. A view selects adjacent elements, so it takes no step; copy every k-th
element with `xs[a:b:k]?`.

| Viewed value | Shared view | Exclusive view |
| --- | --- | --- |
| `list[T]` | `&[T]` | `&mut [T]` |
| `std.bytes.Bytes` | `&[u8]` | `&mut [u8]` |
| [`std.alloc.FixedList[T]`](../../stdlib/alloc.md#fixed-capacity-lists) | `&[T]` | `&mut [T]` |
| [`std.alloc.StaticList[T, N]`](../../stdlib/alloc.md#static-lists) | `&[T]` | `&mut [T]` |
| `bytes` | `&[u8]` | rejected: a literal is read-only |
| A view | A narrower view | A narrower view of an exclusive view |
| `Shared[list[T]]` | `&[T]` of the content | rejected: the content is shared |

`&[T]` and `&mut [T]` are types: parameters and local annotations may name
them. A list of `u8`, a `Bytes` buffer, and a `bytes` literal all give `&[u8]`,
so one `&[u8]` parameter reads any of them. The viewed value must be a named
place, such as `xs`, `self.items`, or `rows[0]`, or a `bytes` or `str`
literal, as in `&b"GET /"[:3]`. A shared view argument may also view a call
result, as in `w.write(&encode(x)?[2:])`: the result lives until the end of the
statement. A concrete element type supplies the context for a temporary
list literal. For example, a parameter of type `&[u8]` accepts `[]?`,
`&[]?` and `[0, 255]?` as byte lists.
Bind a call result to a name before binding a view of it to a name,
and before passing an exclusive view of it.

```plenty
def even(x: &i64) -> bool:
    two: NonZero[i64] = 2
    *x % two == 0

def main() -> Result[(), AllocError | IoError]:
    xs = [1, 2, 3, 4, 5]?
    middle = &xs[1:4]
    print(middle, iter(middle).filter(even).count())?
    data = b"abc"
    print(&data[1:])?
    Ok(())
```

```output
[2, 3, 4] 2
b"bc"
```

A view prints as a list (`[2, 3]`, or as a `bytes` literal `b"bc"` for `&[u8]`).
Byte views also support
[binary string operations and membership](../../stdlib/bytes-stringlike.md).
Because a view's length is fixed, `for i in range(len(v))`, `enumerate(v)`, and
converging `while lo < hi` reversals omit per-iteration bounds checks (see
[lists](../../facilities/01-builtins/lists.md)):

```plenty
def reverse(v: &mut [i64]) -> Result[(), OverflowError[i64]]:
    mut lo = 0
    mut hi = len(v) - 1
    while lo < hi:
        v.swap(lo, hi)
        lo += 1
        hi -= 1
    Ok(())

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut xs = [1, 2, 3, 4, 5]?
    reverse(&mut xs[1:])?
    print(xs)?
    Ok(())
```

```output
[1, 5, 4, 3, 2]
```

### Operations on views

A view reads and reorders its elements with the same contracts as
[lists](../../facilities/01-builtins/lists.md) (indexing, negative indices,
traps, evaluation order, `==`, and callbacks), with positions counted from the
start of the view. Length-changing operations belong to the owner:

| Operation | `list[T]` | `&[T]` | `&mut [T]` | Notes |
| --- | --- | --- | --- | --- |
| `len`, `v[i]`, `&v[i]`, `&v[a:b]`, `for`, `reversed`, `enumerate`, `iter`, `==`, `print` | yes | yes | yes | `for`/`iter` yield `&T` (or `&mut T` for `&mut [T]`) |
| `v.get`, `v.get_ref` | yes | yes | yes | Same contracts as [`list.get` / `get_ref`](../../facilities/01-builtins/lists.md#lookup-and-removal) |
| `v.get_mut`, `&mut v[i]`, `&mut v[a:b]`, `v[i] = x` | yes | read-only | yes | `v[i] = x` requires a `mut` binding; `get_mut` borrows the whole view |
| `in`, `not in`, `count`, `find`, `rfind` | yes | yes | yes | Same element types and IEEE float rules as [lists](../../facilities/01-builtins/lists.md#lookup-and-removal) |
| `swap`, `reverse`, `sort`, `sort_by_key`, `sort_stable_by_key`, `sort_by_cached_key` | yes | read-only | yes | Same contracts as [list reordering](../../facilities/01-builtins/lists.md#reordering-and-extending); affects only elements in the view |
| `list(v)?`, `v[a:b]?` | yes | yes | yes | Copy into owned `list[T]` via `copy()`/`share()` (no step; use `xs[a:b:k]?` on owner). On `&[u8]`, `v[a:b]?` is rejected; write `list(&v[a:b])?` |
| `sorted(v)?` | yes | copy first | copy first | Copy with `list(v)?`, then sort |
| `append`, `extend`, `insert`, `pop`, `clear`, `reserve` | yes | fixed length | fixed length | Call on the owning list after the view's last use |

`copy(v)` and `set(v)` are rejected in favor of `list(v)?`. To choose output
storage when materializing a view, use
[`list(v)?` inside `with use(&out):`](../../stdlib/alloc.md#copy-a-slice-view-into-a-list) (for
a list) or
[`out.slice_bytes(v, start, stop, step)?`](../../stdlib/alloc.md#copy-a-byte-slice-into-packed-storage)
(for packed `Bytes`).

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut rows = [[1]?, [2]?, [3]?]?
    tail = &mut rows[1:]
    match tail.get_mut(-1):
        case Some(row):
            row.append(30)?
        case Nothing:
            pass
    print(tail.get_ref(0), tail.get_ref(2).is_some())?
    print(rows)?
    Ok(())
```

```output
Option[&list[i64]].Some([2]) False
[[1], [2], [3, 30]]
```

```plenty
class Point:
    x: i64
    y: i64

def main() -> Result[(), AllocError | IoError]:
    mut xs = [4, 1, 2, 1, 3]?
    tail = &xs[1:]
    print(1 in tail, tail.count(1), tail.find(1), tail.rfind(1))?
    middle = tail[1:3]?
    print(middle, list(&xs[3:])?)?
    (&mut xs[1:]).reverse()
    print(xs)?
    points = [Point(0, 0), Point(1, 2)]?
    print(Point(1, 2) in &points[1:])?
    Ok(())
```

```output
True 2 Option[i64].Some(0) Option[i64].Some(2)
[2, 1] [1, 3]
[4, 3, 1, 2, 1]
True
```

```plenty
def length(word: &str) -> i64:
    len(word)

def main() -> Result[(), AllocError | IoError]:
    mut scores = [9, 4, 7, 1, 8]?
    (&mut scores[1:4]).sort()
    print(scores)?
    (&mut scores[:]).sort(True)
    print(scores)?
    mut words = ["kiwi", "plum", "fig", "pear", "date"]?
    (&mut words[1:]).sort_stable_by_key(length)?
    print(words)?
    Ok(())
```

```output
[9, 1, 4, 7, 8]
[9, 8, 7, 4, 1]
["kiwi", "fig", "plum", "pear", "date"]
```

### Views borrow their owner

A view holds a loan of its run of elements in its owner: a shared view a
shared loan, and an exclusive view an exclusive one, under the
[borrowing rules](../05-ownership/02-borrowing.md). While a view is live, its
owner cannot grow, shrink, move, or be reassigned, and `len(xs)` and `&xs`
conflict with an exclusive view. Two views are disjoint when one stops where
the other starts, at one literal or non-`mut` `i64` name, so `&mut xs[:m]` and
`&mut xs[m:]` can both be live. Overlapping or unprovable ranges, such as
`&mut xs[:3]` with `&xs[2:]`, conflict.
[Disjoint slice views](../05-ownership/02-borrowing.md#disjoint-slice-views)
states the full rule and why it is sound.

Where a view type is expected, a borrow of its owner converts to the whole
view, as `[:]` would: `&xs` or `&mut xs` for a list, `&buffer` or a `b"..."`
literal for `&[u8]`, and `&handle` for a `Shared` list. A reference binding to
an owner, such as an `xs: &list[i64]` parameter, converts too, as does a call
returning one, such as `total(pick(&bag))` for `pick(...) -> &list[i64]`; an
`&mut [T]` parameter needs a call returning `&mut list[T]`. The conversion
copies nothing and allocates nothing. Expected view types are parameters,
including a generic `&[T]`, and annotated locals.

A shared view parameter also lends a bare owned argument, as a `&T` parameter
does: `total(xs)` is `total(&xs)`. This covers lists, `Bytes` and `bytes`
values, `Shared` handles, projected owners such as `bag.items` or `*r`, and
call or `?` results such as `total(make()?)`,
which are held to the end of the statement. An `&mut [T]` parameter still
needs `&mut xs` or an existing exclusive view; exclusive access is never
inferred. A bare `str` is not lent as bytes; pass `s.as_bytes()`. For
example:

```plenty
def total(values: &[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for x in values:
        sum += *x
    Ok(sum)

def width(data: &[u8]) -> i64:
    len(data)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    xs = [1, 2, 3]?
    whole: &[i64] = &xs
    print(total(&xs)?, total(&xs[1:])?, total(whole)?, width(b"abc"))?
    print(total(xs)?, total([4, 5]?)?)?
    Ok(())
```

```output
6 5 6 3
6 9
```

`&xs[:]` keeps working. A `&T` type parameter takes a reference to a whole
value, not a view. Standard-library operations that read bytes take
[`&[u8]`](../../stdlib/bytes.md#byte-views), so `buffer.extend(&other[2:])` and
`writer.write(b"ok")` pass a view.
A function with a view parameter may return a reference into it: the first
reference or view parameter is the
[origin](../05-ownership/04-returned-references.md) of a returned reference.
Views may be passed to [scoped workers](../../facilities/03-concurrency/index.md).

A function may return a view (or `Option`/`Result` carrying one) under the
[returned-reference origin rule](../05-ownership/04-returned-references.md#returning-views),
and a direct view field makes its class a
[single-origin view class](../05-ownership/view-classes.md). Views cannot be
stored in tuples, collections, user enum payloads, or closure captures; store an
owned copy or index bounds when data must outlive the loan.

### Substring views

`&s[a:b]` on a `str` borrows the selected text in place as a `&strview`. Like
other views it copies nothing, allocates nothing, and takes no `?`. Bounds count
Unicode scalars with the same clamping as `s[a:b]?`, so a view always starts and
ends on a scalar boundary and `s[a:b]? == &s[a:b]`.

```plenty
def vowels(text: &strview) -> Result[i64, OverflowError[i64]]:
    mut n = 0
    for c in text:
        if c in "aeiouéö":
            n += 1
    Ok(n)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    s = "héllo, wörld"
    word = &s[7:]
    print(word, len(word), word.byte_len(), vowels(&s[:5])?)?
    print(word == "wörld", &s[:1] < word, "ör" in word, word.find("l"))?
    for c in reversed(&word[1:3]):
        print(c)?
    owned = word[:2]?
    print(owned)?
    Ok(())
```

```output
wörld 5 6 2
True True True Option[i64].Some(3)
r
ö
wö
```

For an independent `str` in selected storage, use
[`out.slice_text(view, start, stop, step)?`](../../stdlib/alloc.md#copy-a-text-slice-with-an-output-allocator).
Text brackets never select the source's provider.

`&strview` is distinct from `&str`:

- **Representation:** A `&str` points to a whole `str` whose [header](../../toolchain/02-architecture/values.md#strings) caches byte length and scalar count; a `&strview` holds the selected UTF-8 range's address and byte length. There is no owned `strview` or `&mut strview` because `str` is immutable.
- **Spelling and inference:** `&substr` is an alias for `&strview` (diagnostics print `&strview`). Taking `&s` without a view annotation produces `&str`, including in generic `&T` code.
- **Conversions at calls and locals:** A `&strview` parameter accepts `s` (implicit borrow), `&s`, a `&str`, or a `str` literal with zero copying or allocation (owned temporaries stay alive for the containing full expression). Annotated locals require an explicit borrow (`whole: &strview = &s`) or a literal.
- **No reverse conversion:** A `&str` parameter rejects `&strview`; declare the parameter `&strview` to accept both, or pass an owned slice copy (`f(s[a:b]?)`).

| Operation | Meaning |
| --- | --- |
| `len(v)` | Number of scalars; scans the view's text, as positions do |
| `v.to_str()` | Copy this view into an owned `Result[str, AllocError]` |
| `v.byte_len()` | Number of UTF-8 bytes; constant time |
| `v.as_bytes()` | Shared `&[u8]` over the selected UTF-8 bytes, without copying, allocating or scanning |
| `v[i]` | Scalar `i` as a one-scalar `str`; a negative index counts from the end, and an index outside the view traps |
| `&v[a:b]` | Narrower view; bounds count scalars from the start of `v` |
| `v[a:b:step]?`, `v.slice(a, b)` | An owned scalar slice, `Result[str, AllocError]`; copying slices support a step |
| `for c in v` | Each scalar as a one-scalar `str`; `reversed(v)`, `enumerate(v)`, and `iter(v)` also work |
| `v == w`, `v != w`, `<`, `<=`, `>`, `>=` | Compare by Unicode scalar value, as `str` does; either side may be a `str` or a `&strview` |
| `needle in text`, `needle not in text` | Substring membership; either operand may be a `str` or a `&strview` |
| `v.startswith(x)`, `v.endswith(x)` | Exact prefix or suffix; `x` is a `str` or a `&strview` |
| `v.find(x)`, `v.rfind(x)`, `v.count(x)` | First or last scalar position (`Option[i64]`), or nonoverlapping match count |
| `v.get(i)`, `ord(v)` | Optional scalar string at `i`, or the scalar value when the view contains exactly one scalar |
| `v.isascii()`, `v.isspace()`, `v.isdigit()`, `v.isalpha()`, `v.isalnum()` | The same predicates as on `str`; letter/digit predicates are ASCII, whitespace follows Unicode |
| `v.lower()`, `v.upper()`, `v.strip()`, `v.lstrip()`, `v.rstrip()` | Owned transformed text, `Result[str, AllocError]` |
| `v.concat(x)`, `v + x`, `x + v`, `v.repeat(n)` | Owned concatenated or repeated text, `Result[str, AllocError]` |
| `v.replace(old, new)`, `v.removeprefix(x)`, `v.removesuffix(x)` | Owned replacement or removal result; all text arguments accept strings or views |
| `v.split()`, `v.split(sep)`, `v.splitlines(keepends=False)` | Owned fields with the same separators, empty-field rules and line boundaries as `str` |
| `v.join(parts)` | Owned joined text; `parts` may be an existing iterable of `str` or a text view |
| `T.parse(v)` | Typed integer or floating-point parsing, with the same `ParseError` results as `str` |
| `print(v)`, `f"{v}"` | The text itself; `str.repr(v)` and `f"{v!r}"` quote it as a `str` |

Each scalar a loop or index yields fits in a string's inline form, so these
operations allocate nothing. Finding a bound, `len(v)`, `v[i]`, and searches
scan the selected text; an owning `str` caches its scalar count, a view does
not. Cache `len(v)` locally when a loop needs it repeatedly.

All text methods above accept either strings or views in their text operands,
including methods called on an owning string. They read the selected UTF-8
range directly and allocate only an owned result when required. A view cannot
stand in for an owning `str` argument to an arbitrary function. Shared views
may be stored in a
[borrowing list](../05-ownership/04-returned-references.md#lists-of-shared-borrows)
(`list[&strview]`, `list[&[T]]`), joined directly with `sep.join(&parts)?`, and
returned under the
[origin rule](../05-ownership/04-returned-references.md#returning-views).
String repetition uses `repeat(n)?`; `*` is rejected for
both strings and views. `str.from` converts numeric and boolean values, rather
than copying text, and there is no `str.format` method: formatting uses f-strings
and `std.fmt.Formatter`.

The byte view returned by `as_bytes()` keeps the text view's original loan,
including inline bytes stored in a string slot. It can be bound locally, passed
to any `&[u8]` reader, narrowed by byte positions, indexed, and iterated as an
ordinary byte view. It grants no mutable access to string storage. A function
may return this byte view under the same
[origin rules](../05-ownership/04-returned-references.md#returning-views)
as a narrowed slice, including a choice across multiple shared view inputs.

A substring view borrows its string as other views borrow their owner: while
live, the string cannot be reassigned or moved. Returning the view keeps that
loan in the caller; storing it in a `dict`, `set`, tuple, or user enum is
unsupported.

## Limits

- Slice assignment (`xs[1:3] = ys`), multi-dimensional slices (`m[1:2, 0]`),
  first-class `slice(...)` objects, and slicing a `dict` or `set` are
  unsupported.
- View classes cannot be stored in another class's fields:

```plenty-error
class Window:
    rows: &[i64]

class Owner:
    window: Window

def main() -> ():
    pass
```

```error
view classes cannot be stored in class fields
```

- Copy slices return `Result[_, AllocError]` (except tuple slices, which never
  allocate and take no `?`). Steps must be `NonZero[i64]`, and views take no
  step. Passing a `str` to `&[u8]` requires `s.as_bytes()`; passing a `&strview`
  to `&str` requires copying (`s[a:b]?`) or changing the parameter to
  `&strview`.

The [slice syntax proposal](https://github.com/plentylang/completed-proposals/blob/main/slice-syntax.md)
records the design and alternatives.
