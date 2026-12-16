# Limit how many entries a dictionary or set holds

A cache, a session table or a set of open connections often needs a hard
limit, like the queue in
[limit how many values a list holds](fixed-lists.md). `std.alloc` provides
`FixedDict[K, V]` and `FixedSet[T]`: a dictionary and a set whose capacity is
chosen once. Adding a new entry to a full one gives the entry back instead of
allocating:

```plenty
from std.alloc import FixedDict, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut sessions = FixedDict[str, i64].with_capacity(2)?
    for name in ["ada", "bo", "cy"]?:
        match sessions.insert(name, len(name)):
            case Ok(_):
                pass
            case Err(CapacityError.Full((rejected, _))):
                print(f"no room for {rejected}"?)?
    # Replacing the value of an existing key needs no room.
    sessions.insert("ada", 10).unwrap()
    print(sessions, sessions["ada"], "bo" in sessions)?
    Ok(())
```

```output
no room for cy
{"ada": 10, "bo": 2} 10 True
```

`insert` returns `Result[(), CapacityError[(str, i64)]]`; `Full` carries the
key and value as a tuple. Only a new key needs room, so replacing a value
never fails. As for every [dictionary](dictionaries.md), there is no
`sessions[name] = value`; `insert` is the only way to add an entry.

Removing an entry frees its slot, so the table can be filled again without
allocating:

```plenty
from std.alloc import FixedSet

def main() -> Result[(), AllocError | IoError]:
    mut ports = FixedSet[i64].with_capacity(2)?
    ports.add(3).unwrap()
    ports.add(5).unwrap()
    print(ports.add(7).is_err())?
    ports.discard(3)
    ports.add(7).unwrap()
    for port in &ports:
        print(port)?
    Ok(())
```

```output
True
5
7
```

Borrow with `for port in &ports` when you need the set again.
Use `for port in ports` to take ownership of each member and consume the
set. An owned dictionary loop takes the keys. For a lookup that needs a
fallback, `sessions.get("guest", 0)` returns zero if the key is missing
without using a slot.

Lookups, `in`, `keys()`, `values()`, `items()`, `pop`, `get` and set algebra
such as `union` work as for `dict` and `set`, and none of them change the
capacity. `FixedBytes` is the same idea for a byte buffer: `push` returns the
byte when the buffer is full.

The [`std.alloc` reference](../../design/stdlib/alloc.md#fixed-capacity-sets-and-dictionaries)
lists every operation and the current limits.
