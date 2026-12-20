# Dictionaries

Dictionaries use the [common collection rules](collections.md).
[`insert(key, value)`](construction-copy.md) adds a key or replaces its
value. Counting uses `*counts.get_or_insert(key, 0)? += 1`, which looks the
key up once; see [lookup and removal](#lookup-and-removal). The `?` exposes
allocation failure.

Dictionaries have no indexed assignment. `dictionary[key] = value`,
`dictionary[key] += n`, and `&mut dictionary[key]` are compile errors whose
messages name `insert` or `get_mut`: key presence is a run-time fact, so a
write through an absent key would trap where `--check` cannot see it.
Reading `dictionary[key]` remains, and traps on an absent key.
Writing through `dictionary[key].field` or calling a mutating method on
`dictionary[key]` is rejected the same way; use `get_mut` for one key, or
[a mutable value loop](#updating-every-value) for every value.

```plenty
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut stock = {"apples": 3}?
    stock.insert("pears", 5)?
    match stock.get_mut("apples"):
        case Some(count):
            *count -= 1
        case Nothing:
            pass
    print(stock)?
    Ok(())
```

```output
{"apples": 2, "pears": 5}
```

## Updating every value

`for value in (&mut dictionary).values():` lends each value as `&mut V` in
insertion order; `for key, value in (&mut dictionary).items():` adds a shared
`&K` key. `&mut dictionary.items()` is the same loop. Each step reaches the
next entry directly, with no key lookup, item tuple, or copy, so it works for
affine values and allocates nothing. Inside a function taking
`d: &mut dict[K, V]`, write `(&mut d).values()`; `d.values()` stays a shared
loop.

```plenty
class Player:
    name: str
    hp: i64
    items: list[str]

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut players = {"ada": Player("Ada", 3, []?), "lin": Player("Lin", 9, []?)}?
    for player in (&mut players).values():
        player.hp += 10
        player.items.append("potion")?
    for key, player in (&mut players).items():
        if *key == "lin":
            player.hp = 0
            break
    for key, player in players.items():
        print(*key, player.hp, player.items)?
    Ok(())
```

```output
ada 13 ["potion"]
lin 0 ["potion"]
```

The loop holds an exclusive loan of the whole dictionary until it ends:

- The body cannot insert, remove, clear, read, or borrow the dictionary again
  (including through `get_mut` or a nested loop). `break`, `return`, and `?`
  end the loan without dropping or moving any value.
- Yielded references are loop-local and cannot be stored, assigned to an outer
  reference binding, or returned unless the function takes the dictionary as
  its first reference parameter.
- `(&mut dictionary).values()` and `(&mut dictionary).items()` are immediate
  loop sources and cannot be bound to a name. There is no `values_mut()` or
  `items_mut()`: the exclusive receiver selects the mutable loop, as
  `for x in &mut xs` does for a list.
- To update values while adding or removing keys, collect keys first with
  `keys_snapshot()` and use `get_mut` per key.

## Lookup and removal

| Operation | Result | Behavior |
| --- | --- | --- |
| `d.get(key)` | `Option[V]` | Copy a [copyable](../../language/05-ownership/01-bindings-moves-and-copies.md) value, or `Nothing` |
| `d.get(key, default)` | `V` | Copy value, or return eagerly evaluated `default` (does not insert) |
| `d.get_ref(key)` | `Option[&V]` | Lend value shared (any `V`), or `Nothing` |
| `d.get_mut(key)` | `Option[&mut V]` | Lend value exclusively (any `V`), or `Nothing` |
| `d.get_or_insert(key, default)` | `Result[&mut V, AllocError]` | Hash once; insert eager `default` if absent, then lend `&mut V` |
| `d.get_or_insert_with(key, factory)` | `Result[&mut V, AllocError]` or `Result[&mut V, DictInitError[E]]` | Hash once; call zero-arg `factory` only if absent, then lend `&mut V` |
| `d.get_or_insert_bytes(source, default)` | `Result[&mut V, DataError]` | On `dict[str, V]`, look up by `source: &[u8]`; validate UTF-8 and build `str` only if absent |
| `d.pop(key)` | `Option[V]` | Remove entry, drop key, and move value out (any `V`), or `Nothing` |

For `get` (with or without a default), `get_ref`, `get_mut`, `in` and
`not in`, a `dict[str, V]` also accepts a `&strview` or `&[u8]` key.
A `dict[bytes, V]` accepts a `&[u8]` key. Lookups compare the bytes in
place without allocating. Invalid UTF-8 bytes always miss a `str` key.
The view is needed only during lookup. A returned reference borrows
the dictionary.

Shared rules:

- **Evaluation and borrowing:** Arguments evaluate once left to right before the
  receiver is borrowed. Read lookups (`get`, `get_ref`) accept references and
  allocate nothing; `get_ref` holds a shared whole-dictionary loan until its
  last use. Mutating lookups (`get_mut`, `get_or_insert*`) hold an exclusive
  whole-dictionary loan until their last use (`replace(*value, new)` swaps a
  value in place without moving its entry).
- **Presence and copying:** `0`, `False`, `""`, and a stored `Nothing`
  (`Some(Nothing)`) are present values. `get` copies eligible values (see
  [copying and borrowed lookup](collections.md#copying-and-borrowed-lookup)) so
  results outlive source mutation; use `get_ref` or `get_mut` for affine
  values.
- **Growth and failure:** On a hit, `get_or_insert*` keeps the stored entry and
  drops the incoming key and unused default or owned factory captures. On an
  allocation or factory error, incoming operands drop and the dictionary is
  unchanged.
- **Removal and complexity:** `pop` takes no default, allocates nothing,
  preserves capacity and remaining insertion order, and appends a reinserted
  key at the end. Expected lookup/removal cost is O(1) with well-distributed
  keys (linear under adversarial collisions).

**Lazy insertion (`get_or_insert_with`).** A factory returning `V` yields
`Result[&mut V, AllocError]`; one returning `Result[V, E]` yields
`Result[&mut V, DictInitError[E]]` (`Factory(E)` or `Allocation(AllocError)`).
Named functions, owned closures (including `def once`), and references to
reusable closures are accepted. Unrelated factory borrows end with the call;
capturing the dictionary itself conflicts with the exclusive receiver loan.

```plenty
def empty_group() -> Result[list[str], AllocError]:
    []

def main() -> Result[(), AllocError | DictInitError[AllocError] | IoError | OverflowError[i64]]:
    mut counts: dict[str, i64] = {}?
    for word in "to be or not to be".split()?:
        *counts.get_or_insert(word, 0)? += 1
    mut lengths: dict[i64, list[str]] = {}?
    for word in counts.keys():
        lengths.get_or_insert_with(len(*word), empty_group)?.append(*word)?
    print(counts, lengths)?
    Ok(())
```

```output
{"to": 2, "be": 2, "or": 1, "not": 1} {2: ["to", "be", "or"], 3: ["not"]}
```

**Byte-key lookup (`get_or_insert_bytes`).** Available only on `dict[str, V]`.
`source` is any `&[u8]` (such as `&buffer[a:b]`, a `bytes` literal, or
`text.as_bytes()`) and is borrowed only for the call. Bytes hash identically to
`str`, so a hit avoids UTF-8 validation and key allocation. A miss validates
UTF-8 before storing (`DataError.InvalidUtf8` or `DataError.Allocation(error)`),
leaving the dictionary unchanged and dropping `default` on error.

```plenty
import std.bytes

def main() -> Result[(), AllocError | IoError | OverflowError[i64] | DataError]:
    sequence = std.bytes.from_text("GGTATTGGT")?
    mut counts: dict[str, i64] = {}?
    for start in range(sequence.len() - 2):
        *counts.get_or_insert_bytes(&sequence[start:start + 3], 0)? += 1
    print(counts)?
    match counts.get_or_insert_bytes(b"\xff", 0):
        case Ok(count):
            print(*count)?
        case Err(DataError.InvalidUtf8):
            print("not UTF-8", len(counts))?
        case Err(DataError.Allocation(error)):
            return Err(error)
    Ok(())
```

```output
{"GGT": 2, "GTA": 1, "TAT": 1, "ATT": 1, "TTG": 1, "TGG": 1}
not UTF-8 6
```

## Snapshots and views

| Operation | Result | Ownership and allocation |
| --- | --- | --- |
| `d.keys()` | `KeyView[K]` | Local shared view yielding `&K`; allocates nothing; supports set operations |
| `d.values()` | Local view | Local shared view yielding `&V`; allocates nothing |
| `d.items()` | Local view | Local shared view yielding `(&K, &V)` without item tuples; allocates nothing |
| `d.keys_snapshot()` / `d.values_snapshot()` | `Result[list[K/V], AllocError]` | New system-backed list in insertion order; affine selected elements require an owned temporary |
| `d.into_keys()` / `d.into_values()` | `Result[list[K/V], AllocError]` | Consumes `d` and transfers elements in insertion order without copying |

**Borrowed views (`keys`, `values`, `items`).**

- Each view can be bound to a local and iterated repeatedly in insertion order
  with an independent cursor (`len(view)` is O(1); `iter(view)` starts a
  pipeline whose `items()` callbacks take separate key and value parameters).
  Automatic box dereferencing applies, including nested and borrowed boxes.
- A bound view holds a shared loan on the whole dictionary until its last use,
  blocking mutation and moves. Views cannot be stored in fields, collections,
  tuples, enums, generators, or captures, bound from temporaries (immediate
  loops may borrow temporaries), conditionally bound, passed to or returned from
  user functions, or given to `drop`, `copy`, `set`, or `list`.
- **`KeyView[K]` set operations:** `key in view` / `not in`, `==` / `!=`
  (order-insensitive set equality against `KeyView[K]` or `set[K]`, even across
  different value types, requiring automatic key equality), `issubset`,
  `issuperset`, and `isdisjoint` (O(n) expected, no allocation, also valid for
  `Decimal` keys). `to_set()`, `union`, `intersection`, `difference`, and
  `symmetric_difference` return `Result[set[K], AllocError]` (unspecified
  order, reserving before insertion and leaving sources unchanged on failure);
  they copy move-only keys and reject keys with `__del__`. Mixed `set`/`KeyView`
  operands work in either order without explicit `&`, as do
  `set.intersection_update(view)` and `set.difference_update(view)`. Set
  operators (`|`, `&`, `<=`) are unsupported.
- To choose output storage for a key set or set algebra without building a
  temporary set, use [`view.to_set()?` inside `with use(&out):`](../../stdlib/alloc.md#copy-dictionary-keys-into-a-set)
  or the [allocator's set-algebra methods](../../stdlib/alloc.md#set-algebra-with-an-output-allocator).

**Owned snapshots and transfers (`*_snapshot`, `into_*`).**

- `keys_snapshot()` and `values_snapshot()` reserve the full list before
  copying or transferring (two allocations when nonempty, one when empty) and
  leave observed dictionaries unchanged on failure. If the selected side is
  affine, the receiver must be an owned temporary (consumed on either outcome;
  use `copy(d)?.keys_snapshot()` to preserve a named owner); the unselected side
  may be affine even on a named dictionary.
- `into_keys()` and `into_values()` consume any owned dictionary directly
  (including affine payloads or keys with `__del__`), transferring elements
  without copying and dropping the remaining source once on failure.
- Both build system-backed lists regardless of the dictionary's allocator. To
  choose output storage, reserve a list with
  [`out.list_with_capacity`](../../stdlib/alloc.md#allocator-handles-and-lists)
  and iterate `for key in dictionary:`, or call
  [`dictionary.into_values()?` inside `with use(&out):`](../../stdlib/alloc.md#consume-dictionary-values).

## Transferring an update

`dictionary.update(other) -> Result[(), AllocError]` requires exclusive access
and consumes a same-typed owned dictionary on every outcome. Existing keys keep
their position and key owner; incoming values replace old values. New keys append
in source insertion order.

All storage for absent keys is reserved before replacement or insertion. Failure
preserves destination contents and lookup behavior, though capacity may change,
and drops the source. Success transfers entries without copying; old values drop
in source traversal order after replacement. Empty and replacement-only updates,
or updates fitting reserved capacity, allocate no runtime storage.

Use `update(copy(source)?)` to preserve the source. References, pair iterables,
and keyword updates are unsupported.
