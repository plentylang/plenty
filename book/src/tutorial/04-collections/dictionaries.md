# Associate keys with values

A `dict[K, V]` maps keys of one type to values of another. Keys may be integers,
booleans, strings, bytes, or tuples of supported keys; values can include collections.
Named enums can also be keys when their payloads are supported key types; see
[heterogeneous dictionaries](../heterogeneous-collections/dictionaries.md).
The `keys()` and `values()` loops below borrow their elements: `*name` reads
the value behind a reference. The [borrowing lesson](borrowing.md)
explains references in detail.

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut scores: dict[str, i64] = {"Ada": 10, "Grace": 20}?
    scores.insert("Ada", 12)?
    scores.insert("Lin", 30)?
    print(scores["Ada"])?
    print("Grace" in scores)?
    for name in scores.keys():
        print(*name)?
    for score in scores.values():
        print(*score)?

    Ok(())
```

```output
12
True
Ada
Grace
Lin
12
20
30
```

`insert` adds a key or replaces the value of an existing one, which keeps its
insertion position. Adding a key can allocate, so `insert` returns an
allocation result. Dictionaries have no indexed assignment: `scores["Ada"] = 12`
is a compile error. Reading `scores["Ada"]` traps when the key is missing.

To change a value in place, `get_mut` returns `Option[&mut V]`: a mutable
reference when the key is present, or `Nothing`:

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut groups = {"first": [10, 20]?}?
    match groups.get_mut("first"):
        case Some(group):
            group[0] = 11
            group.append(30)?
        case Nothing:
            pass
    print(groups)?
    Ok(())
```

```output
{"first": [11, 20, 30]}
```

`get_mut` allocates nothing. The reference borrows the whole dictionary
exclusively, so the dictionary cannot be read or changed while it is live.
To change every value, loop over `(&mut groups).values()` instead of calling
`get_mut` per key; [dictionary key/value loops](../05-iteration/02-unpack-items.md)
show the mutable form.

To count or group, a missing key needs a starting value. `get_or_insert(key,
default)` inserts the default when the key is absent, then returns a mutable
reference to the stored value. It finds the key with one lookup. Inserting can
allocate, so it returns a `Result`; `?` propagates the `AllocError`:

```plenty
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut counts: dict[str, i64] = {}?
    for word in ["red", "blue", "red"]?:
        *counts.get_or_insert(word, 0)? += 1
    print(counts)?
    Ok(())
```

```output
{"red": 2, "blue": 1}
```

When the stored value is a collection, call a method directly on the
reference. Here each key holds the set of lights connected to it:

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut connected: dict[str, set[str]] = {}?
    leader = "6"
    for other in ["9", "8"]?:
        connected.get_or_insert(leader, set[str]()?)?.add(other)?
    print(connected == {"6": {"8", "9"}?}?)?
    Ok(())
```

```output
True
```

The first `?` in `set[str]()?` handles allocating the empty set. This cost is
paid even for a light already in the dictionary. The `?` after
`get_or_insert(...)` yields the stored set's exclusive reference, and the
last `?` handles growing that set. Once you can [pass functions as values](../10-functions/named-callbacks.md),
use `get_or_insert_with(key, factory)` to construct a default only when the
key is missing. It also accepts fallible factories; see
[lazy dictionary defaults](../../design/facilities/01-builtins/dictionaries.md#lookup-and-removal).

When a name occupies part of a larger string, use a
[borrowed slice](../../design/language/04-expressions/slices.md) to avoid
copying it. For example, if `line` starts with `"Ada,"`, then
`scores.get(&line[:3], 0)` looks up `"Ada"` directly. A borrowed byte
range also works for both string and byte keys.

`get_or_insert` takes an owned key. When a `str` key is still a range of a
[byte buffer](../08-resources/24-byte-buffers.md), building it for every lookup
allocates and copies even when the key is present.
`counts.get_or_insert_bytes(&buffer[a:b], 0)?` looks the key up by those bytes
and builds the `str` only when it is absent; see
[dictionary lookup](../../design/facilities/01-builtins/dictionaries.md#lookup-and-removal).

`keys()` and `values()` borrow elements in insertion order without allocating.
The references protect the dictionary from mutation while they are used.
Keep a key view in a local when checking several properties:

```plenty
def main() -> Result[(), AllocError | IoError]:
    scores = {"Ada": 12, "Grace": 20}?
    names = scores.keys()
    expected = {"Ada", "Grace", "Lin"}?
    print(len(names), "Ada" in names, names.issubset(&expected))?
    print(names.union(&expected)? == expected)?
    Ok(())
```
```output
2 True True
True
```

Read-only checks return plain values. Set algebra and `names.to_set()` allocate
an owned set and return an allocation result. Use `out.union(names, &expected)?`
to [choose storage for a union](../../design/stdlib/alloc.md#set-algebra-with-an-output-allocator), or `out.to_set(names)?` to
[choose storage for just the names](../../design/stdlib/alloc.md#copy-dictionary-keys-into-a-set).
The view stays local: use
`scores.keys_snapshot()?` or `scores.values_snapshot()?` when an owned ordered
list must outlive the borrow. For mutable payloads,
`copy(groups)?.values_snapshot()?` requests independent copies explicitly.
`into_keys()` and `into_values()` consume a dictionary into an ordered list.
See the [full view contract](../../design/facilities/01-builtins/dictionaries.md#snapshots-and-views)
for restrictions and cost details. `{}` is an empty dictionary; select its types
with an annotation or a constructor such as `dict[str, i64]()?`.

## Count frequencies

Use `Counter` from `std.collections` to count repeated values and find the
most and least frequent ones. Blue and green each have one vote. Blue appears
first in the input, so it wins the tie in both rankings.

```plenty
from std.collections import Counter, CounterAddError

def main() -> Result[(), AllocError | IoError | OverflowError[i64] | CounterAddError[str]]:
    votes = ["red", "blue", "green"]?
    mut colours = Counter[str]()?
    colours.update(&votes)?
    colours.add("red")?
    print(colours.most_common(2)?)?
    print(colours.least_common(1)?)?
    print(colours.count(&"yellow"))?
    Ok(())
```
```output
[("red", 2), ("blue", 1)]
[("blue", 1)]
0
```

For a correction, pass a signed amount such as `colours.add("red", -1)?`.
If an adjustment fails, `CounterAddError` carries the incoming key and the cause.
See [Counter](../../design/stdlib/collections.md#counter) for totals and removal.

## Reuse a borrowed view

Bind a shared view when several observations use the same dictionary. The
view keeps the dictionary borrowed until its last use; it creates no snapshot.

```plenty
def main() -> Result[(), AllocError | IoError]:
    scores = {"Ada": 10, "Grace": 20}?
    values = scores.values()
    entries = scores.items()
    print(len(values), len(entries))?
    for score in values:
        print(*score)?
    for name, score in entries:
        print(*name, *score)?
    print(iter(values).count())?
    Ok(())
```
```output
2 2
10
20
Ada 10
Grace 20
2
```

Use `iter(view)` for transformations and terminals. Item-view callbacks take
a key and a value parameter. Start with `iter(scores.items())`; the view
itself has no pipeline methods.
