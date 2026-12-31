# Return a reference to a field

A function returning `&T` or `&mut T` borrows from its first reference
parameter. For a method, that is `self`. The caller keeps the original
value alive and borrowed until the result's last use.

```plenty
class Pair:
    left: i64
    right: i64
    def left_ref(self: &mut Pair) -> &mut i64:
        &mut self.left

def main() -> Result[(), IoError]:
    mut pair = Pair(1, 2)
    left = pair.left_ref()
    *left = 8
    print(pair.left)?
    Ok(())
```
```output
8
```

A mutable returned reference requires the first reference parameter to be
`&mut`. A temporary receiver cannot supply a reference that outlives it.

A lookup can borrow a key for the call and return a reference into the
collection.

```plenty
def score(scores: &dict[str, i64], name: &str) -> &i64:
    &scores[*name]

def main() -> Result[(), AllocError | IoError]:
    scores = {"ada": 3, "bob": 5}?
    mut name = "bob"
    points = score(&scores, &name)
    name = "eve"
    print(*points)?
    print(name)?
    Ok(())
```
```output
5
eve
```

The key's loan ends when `score` returns, so `name` can change while `points`
is live. If every return borrows `name`, put `name` first.

## Choose between several inputs

At a direct call, a returned borrow—whether `&strview`, `&[T]`, `&T`, `&mut T`,
`Option`, `Result`, or a `list` of shared borrows—can come from the first
reference parameter or any additional compatible lending parameter. For
example, a parser can use a default label when the supplied text is empty.

```plenty
def label(text: &strview, fallback: &strview) -> &strview:
    if len(text) == 0:
        return fallback
    text

def main() -> Result[(), IoError]:
    mut line = "name=Ada"
    mut default = "unknown"
    name = label(&line[5:], default)
    print(name)?
    line = "name="
    default = "anonymous"
    print(label(&line[5:], default))?
    Ok(())
```
```output
Ada
anonymous
```

`name` keeps both `line` and `default` borrowed until the first `print`.
After that, the caller can change either string. A lookup key used only
to make the choice can change as soon as the function returns.
See [choosing between multiple inputs](../../design/language/05-ownership/04-returned-references.md#choosing-between-multiple-inputs)
for `&mut`, optional returns, borrowing lists, temporary arguments and limits.

## Return a borrow that may be absent

A search may find nothing. Return `Option[&T]`, or `Option[&mut T]` to let the
caller change what was found. `Some` must borrow the first reference parameter;
`Nothing` borrows nothing:

```plenty
class Item:
    name: str
    count: i64

def find(items: &mut list[Item], name: &str) -> Option[&mut Item]:
    for item in items:
        if item.name == name:
            return Some(item)
    Nothing

def add(items: &mut list[Item], name: str) -> Result[(), AllocError | OverflowError[i64]]:
    match find(items, &name):
        case Some(item):
            item.count += 1
        case Nothing:
            items.append(Item(name, 1))?
    Ok(())

def main() -> Result[(), AllocError | IoError | AllocError | OverflowError[i64]]:
    mut items: list[Item] = []?
    add(&mut items, "ada")?
    add(&mut items, "bob")?
    add(&mut items, "ada")?
    for item in items:
        print(item.name)?
        print(item.count)?
    Ok(())
```
```output
ada
2
bob
1
```

Match the result directly. In the `Some` arm, `item` borrows `items`, so the
list cannot change there. The `Nothing` arm holds no borrow, so it can append.
`Result[&T, E]` works the same way with `Ok`; its error cannot hold a reference.
`?` and `unwrap()` also produce the reference, and `unwrap_or(&fallback)`
produces it or a borrowed fallback, keeping both borrowed while it is used.
`map_or(0, def (item: &Item) -> i64: item.count)` passes the reference to the
mapper.

The result can be held in a local until it is matched, or passed to a
parameter of the same type. The parameter borrows what the argument borrows:

```plenty
class Item:
    name: str

def find(items: &list[Item], name: &str) -> Option[&Item]:
    for item in items:
        if item.name == name:
            return Some(item)
    Nothing

def show(found: Option[&Item]) -> Result[(), IoError]:
    match found:
        case Some(item):
            print(item.name)?
        case Nothing:
            print("missing")?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    items = [Item("ada")]?
    show(find(&items, "ada"))?
    show(find(&items, "bob"))?
    Ok(())
```
```output
ada
missing
```

Such a result cannot be stored in a list or a field: match it and store an
owned copy or an index. The
[reference](../../design/language/05-ownership/05-optional-references.md)
lists every rule, including `mut` holders that start as `Nothing` and `if` or
`match` values that choose between such results.

Shared arguments can borrow temporaries, as in `size("ada")` for a `size(s: &str)`
function. The temporary lives through the expression. A result borrowing it may
be used immediately, but cannot be stored or returned. Mutable temporaries are
unsupported.

An exclusive method can use a completed read of its receiver as an argument.
This also works through an existing exclusive reference:

```plenty
import std.bytes
from std.bytes import Bytes

def clear(buffer: &mut Bytes) -> ():
    buffer.fill(0, buffer.len(), 0u8)

def main() -> Result[(), AllocError | IoError]:
    mut buffer = std.bytes.from_list([1u8, 2u8]?)?
    clear(&mut buffer)
    print(buffer.to_list()?)?
    Ok(())
```
```output
[0, 0]
```

The receiver is reserved first, arguments run left to right, and exclusive
access begins when the method starts. Arguments may read the receiver, but
cannot mutate or move it, or pass a reference into it that remains live during
the call. For nested mutations, compute the inner result in a separate local
before calling the outer method.

## Keep borrowed data with state

Use a view class when a borrowed source needs state and several operations.
Its borrowed fields are fixed at construction, while ordinary state can change
through a mutable receiver:

```plenty
class Cursor:
    data: &[i64]
    position: i64
    def remaining(self: &Cursor) -> &[i64]:
        &self.data[self.position:]

def main() -> Result[(), AllocError | IoError]:
    values = [2, 4, 6]?
    cursor = Cursor(&values, 1)
    rest = cursor.remaining()
    print(rest[0])?
    Ok(())
```
```output
4
```

`cursor` keeps `values` borrowed. The returned `rest` also keeps `cursor`
borrowed until its last use; moving or changing the cursor before then is
rejected. For a single stateless operation, a free function taking `&[i64]`
is simpler. View classes stay local or travel through ordinary calls and
scoped worker inputs; use owning data when it must be stored independently.
See [view classes](../../design/language/05-ownership/view-classes.md) for
exclusive fields, copy rules and storage limits.
