# Keep a bounded set or dictionary inline

[`StaticList`](static-lists.md) keeps a list's storage inside the value.
`StaticSet[T, N]`, `StaticDict[K, V, N]` and `StaticBytes[N]` from
`std.alloc` do the same for the [fixed sets and dictionaries](fixed-tables.md)
and for a byte buffer. Construction returns the collection itself, and no
operation allocates:

```plenty
from std.alloc import StaticDict, StaticSet, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut open_ports = StaticSet[i64, 2]()
    for port in [80, 443, 80, 8080]?:
        match open_ports.add(port):
            case Ok(_):
                pass
            case Err(CapacityError.Full(rejected)):
                print("no room for port", rejected)?
    print(open_ports, 443 in open_ports)?

    mut retries = StaticDict[str, i64, 2]()
    retries.insert("ada", 1).unwrap()
    retries.insert("bob", 3).unwrap()
    # Replacing an existing key needs no room.
    retries.insert("ada", 2).unwrap()
    for name, count in retries.items():
        print(name, *count)?
    print(retries["bob"], retries.get(&"cy"))?
    Ok(())
```

```output
no room for port 8080
{80, 443} True
ada 2
bob 3
3 Option[i64].Nothing
```

`for name, count in retries.items()` unpacks each entry into two names;
[dictionary key/value loops](../05-iteration/02-unpack-items.md) explain this
form. Adding `80` a second time succeeds without using room, as for a
`FixedSet`.
For several replacements at once, pass an owned dictionary to
`retries.update(changes)`. If there are too many new names, the error
returns all of `changes` and no retry count changes.

Entries come out in the order they were added until one is removed: removal
moves the last entry into the gap. The capacity is part of the type, so two
static sets compare with `==` only when their capacities match; the order of
their entries doesn't matter.

A `StaticBytes[N]` is a byte buffer of at most `N` bytes. `push` gives a byte
back when the buffer is full, and the buffer can be passed wherever a byte
view such as `&[u8]` is expected:

```plenty
from std.alloc import StaticBytes

def checksum(data: &[u8]) -> i64:
    mut sum = 0
    for byte in data:
        sum = sum ^ i64(*byte)
    sum

def main() -> Result[(), IoError]:
    mut frame = StaticBytes[4]()
    if frame.extend(b"ok").is_err():
        print("frame too long")?
    frame.push(33).unwrap()
    print(frame, checksum(&frame), frame.remaining())?
    Ok(())
```

```output
b"ok!" 37 1
```

The whole value, including a set's or dictionary's index, must fit the
65,536-byte inline limit; a larger capacity is a compile error that suggests
the matching fixed collection. See
[static sets, dictionaries and byte buffers](../../design/stdlib/alloc.md#static-sets-dictionaries-and-byte-buffers)
for every operation.
