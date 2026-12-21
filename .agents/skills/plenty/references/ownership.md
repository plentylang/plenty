# Ownership, borrowing, and allocation

Every value has one owner, which cleans it up at the end of its scope. There
is no garbage collector and no hidden allocation.

## Moves and copies

Numbers, `bool`, `str`, `bytes`, ranges, and named function values copy. A
tuple, `Option`, `Result`, or anonymous sum (`A | B`) copies when all of its
parts copy. A class or enum copies only when it is declared `@copy`, and a
generic one only when its payloads or fields also copy. Every other value
moves: collections, boxes, closures that capture, generators, and other class
or enum instances.

A moved name is unusable. `copy(x)?` explicitly duplicates eligible owned
mutable contents; it is fallible. Ordinary `str` assignment needs no `copy`:

```plenty
def main() -> Result[(), AllocError | IoError]:
    names = ["Ada", "Grace"]?
    backup = copy(names)?
    kept = names
    print(kept, backup)?
    label = "team"
    other = label
    print(label, other)?
    Ok(())
```
```output
["Ada", "Grace"] ["Ada", "Grace"]
team team
```

## Explicit class copy and Shared content

`@copy` controls implicit copying on ordinary value use. An eligible class
without it still supports explicit `copy(value)?`. In this example the list
becomes independent, while both records retain owners of one atomic value:

```plenty
from std.atomic import Atomic, Ordering

class Snapshot:
    names: list[str]
    updates: Shared[Atomic[i64]]

def main() -> Result[(), AllocError | IoError]:
    original = Snapshot(["Ada"]?, Shared(Atomic[i64](0))?)
    mut duplicate = copy(original)?
    duplicate.names.append("Grace")?
    duplicate.updates.store(7, Ordering.Relaxed)
    print(len(original.names), len(duplicate.names))?
    print(original.updates.load(Ordering.Relaxed), duplicate.updates.load(Ordering.Relaxed))?
    Ok(())
```
```output
1 2
7 7
```

This is not permission to deep-copy every type: custom destruction, recursive
data, generators and captured closures restrict explicit copying. For example:

```plenty-error
class Resource:
    def __del__(self: &mut Resource) -> ():
        pass

def main() -> Result[(), AllocError]:
    resource = Resource()
    duplicate = copy(resource)?
    Ok(())
```
```error
cannot be copied
```

For a handle itself, use `another = handle.share()`, not `copy(handle)`.
Sharing allocates nothing and gives shared access, not a mutable alias. Put
synchronized mutation behind `Atomic` or `Mutex` as appropriate. Read the
[copy eligibility rules](../../../../book/src/design/language/05-ownership/01-bindings-moves-and-copies.md)
and [Shared contracts](../../../../book/src/design/facilities/01-builtins/shared.md)
before choosing ownership for a larger object graph.

## Borrowing in signatures

The parameter type states the access. `&T` borrows for reading, and the
caller may pass the owner directly. `&mut T` borrows exclusively, and the
caller must write `&mut`. A bare `T` takes ownership.

```plenty
def longest(words: &list[str]) -> i64:
    mut best = 0
    for word in words:
        if len(*word) > best:
            best = len(*word)
    best

def shout(words: &mut list[str]) -> Result[(), AllocError]:
    for word in words:
        *word = word.upper()?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut words = ["plenty", "of", "room"]?
    print(longest(words))?
    shout(&mut words)?
    print(words)?
    Ok(())
```
```output
6
["PLENTY", "OF", "ROOM"]
```

Iterating `&list[T]` or `&mut list[T]` yields `&T` or `&mut T`; read and
replace through `*`. `for key, value in d.items():` borrows each value;
read it with `*value`. `for value in (&mut d).values():` and
`(&mut d).items()` lend `&mut V` and lock the whole dictionary until the loop
ends.

Rules:

- A borrow lasts until its last use. Mutating the owner while a later use of a
  borrow remains is a `conflicting borrow` error.
- Direct borrowed fields form a single-origin view class. Fields are fixed
  after initialization; methods returning a borrow keep the receiver and source
  alive. Use locals/calls, one Option/Result success wrapper or scoped worker
  inputs. Shared `@copy` classes may copy; exclusive classes have exactly one
  borrowed field and always move. No heap storage, nested borrowing records,
  generator suspension, lifecycle hooks or owned captures. See
  [view classes](../../../../book/src/design/language/05-ownership/view-classes.md).
  An exclusive `next(self: &mut Cursor) -> Option[T]` method supplies the
  [user iterator protocol](../../../../book/src/design/language/09-iteration/08-user-iterators.md).
  Use `for item in &mut cursor` to preserve progress. A borrowed item keeps
  both cursor and source loaned until last use; another advance conflicts.
- Other references cannot be stored in user enums, tuples or collections.
- A function returning `&T` borrows the result from its first reference
  parameter; it cannot return a reference to a local or an owned parameter.
  When in doubt, return an owned value.
- Prefer `&strview` for read-only text and `&[T]` for read-only sequence
  inputs (accepting whole lists, subranges, `FixedList`, and `StaticList`
  without copying); use `&list[T]` when list-specific operations or generic
  `&T` require it. Use ordinary `&str` for generic reference interfaces or
  access to a whole owning string handle, and `str` when retaining an owning
  value. A view that must become owned requires an explicit text copy,
  `view.to_str()?` or `view[:]?`.

## Classes

```plenty
class Account:
    owner: str
    balance: i64

    def deposit(self: &mut Account, amount: i64) -> Result[(), OverflowError[i64]]:
        self.balance += amount
        Ok(())

    def describe(self) -> Result[str, AllocError]:
        Ok(f"{self.owner}: {self.balance}"?)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut account = Account("Ada", 10)
    account.deposit(5)?
    print(account.describe()?)?
    Ok(())
```
```output
Ada: 15
```

The constructor is positional and generated from the fields. Bare `self`
borrows the receiver; `self: &mut Class` mutates it; `self: Class` consumes it.

## Allocation is explicit

Anything that may allocate returns `Result[_, AllocError]`: displays,
comprehensions, `append`, `insert`, `add`, `reserve`, `copy`, string building
(`+`, `join`, `split`, `strip`, `upper`), and f-strings
(`Result[str, AllocError]`; `AllocError | FormatError` when a field runs a
`display`/`debug` method or a spec is computed; direct f-strings inside
`print(f"...")?` propagate through the outer `?`). To route allocations in a
block to a custom provider or temporary arena, use `with use(&provider):` or
`with scratch(size)?:` ([scoped selection](../../../../book/src/design/stdlib/alloc.md#scoped-selection)).
Reserve when the size is known:

```plenty
def squares(count: i64) -> Result[list[i64], AllocError | OverflowError[i64]]:
    mut values = list[i64].with_capacity(count)?
    for n in range(count):
        values.append(n * n)?
    Ok(values)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    print(squares(4)?)?
    Ok(())
```
```output
[0, 1, 4, 9]
```

Empty collections need a type: `xs: list[i64] = []?` or `list[i64]()?`.
Indexing a missing element or key traps; `xs.get(i)` and `d.get(k)` return
`Option`.

## Files are owned resources

`with open(path)? as file:` closes the file when the block ends, even on
error. Whole-file helpers `read_text(path)` and `write_text(path, text)` open
and close for you.

```plenty
def count_lines(path: &str) -> Result[i64, IoError | OverflowError[i64]]:
    mut count = 0
    with open(path)? as file:
        while True:
            line = file.readline()?
            if line == "":
                break
            count += 1
    Ok(count)

def main() -> Result[(), IoError | OverflowError[i64]]:
    write_text("lines.txt", "one\ntwo\n")?
    print(count_lines("lines.txt")?)?
    Ok(())
```
```output
2
```

`readline()` keeps the newline and returns `""` at end of file. A file is not
iterable with `for`.
