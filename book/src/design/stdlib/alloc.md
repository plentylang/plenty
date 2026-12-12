# `std.alloc` — explicit retained allocators and safe byte blocks

`std.alloc` exposes an explicit system allocator and compiled custom providers.
It constructs ordinary `Box[T]`, `list[T]`, `dict[K, V]`, `set[T]`, `clist[T]` and packed [`Bytes`](bytes.md) owners.
Each retains the selected allocator for its own storage, so growth and cleanup
do not require the caller to keep the allocator handle. This is not comprehensive allocation control; see the
[remaining B13 scope](../../backlog.md#b13-explicit-allocator-implementation-sequence).

## Choose storage for a task

Start with the ordinary operation. You don't need an allocator argument to
append to a list or grow a byte buffer: the destination already owns its
storage. Choose a different allocator only for the storage you want to control.

| Task | Where to choose |
| --- | --- |
| Grow a collection | Use `list[i64].with_capacity(n)?` for ordinary storage or `out.list_with_capacity[i64](n)?` for selected storage. After that, use the same `append` or `extend`. Moving elements doesn't move their nested backing. |
| Enforce a hard limit | Use a [`FixedList`](#fixed-capacity-lists), [`FixedSet` or `FixedDict`](#fixed-capacity-sets-and-dictionaries), or [`FixedBytes`](#fixed-capacity-byte-buffers): for example `FixedList[T].with_capacity(n)?` or `out.fixed_list[T](n)?`. Construction is the only allocation; adding beyond `n` returns the value in `CapacityError.Full` instead of growing. For a small limit fixed in the program, a [`StaticList[T, N]()`](#static-lists), [`StaticSet[T, N]()`, `StaticDict[K, V, N]()` or `StaticBytes[N]()`](#static-sets-dictionaries-and-byte-buffers) keeps its storage inline and never allocates. |
| Cap memory or avoid system allocation | Build owners from a [budget](#budgets-and-pools), `alloc.budget(&parent, max_bytes)?`, to cap the bytes they hold together, or from a [pool](#budgets-and-pools), `alloc.pool(&parent, max_bytes, max_blocks)?`, to reserve storage once at startup. |
| Accept any of these in one function | Bound a parameter by a [growth protocol](#growth-protocols), `ListLike[T]`, `SetLike[T]` or `DictLike[K, V]`. Each collection keeps its own error type. |
| Assemble bytes | Create a [`Bytes` buffer](bytes.md) once. Use `std.bytes.with_capacity(n)?` for ordinary storage or `out.bytes_with_capacity(n)?` for selected storage. Both start empty; zero capacity is valid. Both support the same operations, including [appending standard padded Base64](encoding.md#codecs). Writes within capacity need no growth; when growth is needed the destination's allocator can refuse. There is no automatic system retry. |
| Return a separate value | Consult the operation that creates it. For example, [Base64 encoding](encoding.md) returns ordinary bytes even if its input is selected. Copying those bytes into a selected buffer does not avoid the intermediate. |
| Choose temporary storage | A stable sort can use [selected merge workspace](#select-stable-sort-workspace) without changing the list's storage or the key function's allocations. For [collected formatting](fmt.md#select-storage-for-collected-text), choose collector buffers at construction, field temporaries at `format_in`, and the returned string at `finish_in`. Select just the roles you need. |

A growable buffer is not a promise that a whole operation is atomic. Check
the operation's error contract: reserving room before appending can avoid a
failure partway through a message; a writer may already have sent a prefix.
A refused `finish_in` leaves the formatter available for another finish.

This module also provides validated memory-layout requests and affine
zero-initialized byte blocks with checked access and disjoint splitting. These
are safe allocator backing types for custom policies: no raw pointers escape,
no copying is permitted, and blocks retain their provider through all operations.
Fresh block construction allocates metadata even for an empty range. Valid
layouts do not guarantee that metadata and payload can both be allocated.

Native runtime support is necessary for builtin storage and thread-safe retained
handles. The public wrappers are written in Plenty. The separate
[`std.experimental.alloc`](experimental-alloc.md) module remains thread-confined;
its handles and owner types are not interchangeable with these.

## Examples

### Explicit system allocator for lists

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    owner = alloc.system()
    mut values = owner.empty_list[i64]()?
    values.append(7)?
    values.append(8)?
    drop(owner)
    print(values)?
    Ok(())
```
```output
[7, 8]
```

### A queue with a hard limit

```plenty
from std.alloc import FixedList, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut queue = FixedList[str].with_capacity(2)?
    for name in ["a", "b", "c"]?:
        match queue.append(name):
            case Ok(_):
                pass
            case Err(CapacityError.Full(rejected)):
                print(f"busy: {rejected}"?)?
    print(queue, queue.remaining())?
    queue.clear()
    print(queue.is_empty(), queue.capacity())?
    Ok(())
```
```output
busy: c
["a", "b"] 0
True 2
```

### Safe byte blocks

```plenty
import std.alloc as alloc

def main() -> Result[(), alloc.LayoutError | AllocError | IoError]:
    owner = alloc.system()
    request = alloc.layout(10, alignment=64)?
    mut left = owner.block(&request)?
    print(left.len(), left.get(0))?
    mut right = left.split_off(5)
    drop(owner)
    left.set(4, 33u8)
    right.set(0, 44u8)
    print(left.len(), right.len(), left.get(4), right.get(0))?
    Ok(())
```
```output
10 0
5 5 33 44
```

## API

### Layout validation (allocation-free)

| Signature | Behavior |
| --- | --- |
| `layout(size: i64, alignment: i64 = 8) -> Result[Layout, LayoutError]` | Returns a validated, copyable request without allocating. Zero size is valid. Private fields prevent direct construction or mutation. |
| `Layout.size(self) -> i64` | Returns the requested size passed to `layout()`, not any rounded extent. |
| `Layout.alignment(self) -> i64` | Returns the requested alignment. |

`LayoutError` is copyable. Validation first rejects nonpositive or non-power-of-two
alignment with `InvalidAlignment`. It then rejects sizes outside
`0..=i64.MAX - (alignment - 1)` with `Allocation(AllocError.CapacityOverflow)`.
The factory never returns `OutOfMemory`. The error name distinguishes request
validation from the builtin `AllocError`; scalar alignment permits named errors
for invalid configuration rather than requiring a prevalidated integer domain.

### Allocator handles and lists

| Signature | Ownership, allocation and errors |
| --- | --- |
| `system() -> Allocator` | Creates an explicit system-root handle without allocation. It has no per-instance state or reference count to allocate. |
| `Allocator.share(self) -> Allocator` | Borrows the handle and returns another owning handle without allocation. Custom handles atomically retain their state; the system root has no reference count to increment. |
| `Allocator.empty_list[T](self) -> Result[list[T], AllocError]` | Borrows the allocator and creates an empty builtin list with zero row capacity. Object and bookkeeping storage still allocate. |
| `Allocator.list_with_capacity[T](self, capacity: i64) -> Result[list[T], AllocError]` | Borrows the allocator and creates an empty builtin list with at least the requested element capacity. Zero is valid; negative or unrepresentable capacity returns `CapacityOverflow`. |

### Fixed-capacity lists

`FixedList[T]` is a list whose capacity is chosen at construction and never
changes. Use it where exceeding a limit is an expected outcome the caller
handles, such as rejecting work when a queue is full. Construction is the only
operation that allocates; elements may still allocate while they are built.

| Signature | Ownership, allocation and errors |
| --- | --- |
| `FixedList[T].with_capacity(capacity: i64) -> Result[FixedList[T], AllocError]` | Creates an empty list holding at most `capacity` elements, with its storage reserved from the system allocator. `capacity()` reports exactly `capacity`; the underlying storage may round up. Zero is valid and always full; negative or unrepresentable capacity returns `CapacityOverflow`. Call it on the class; it has no receiver. |
| `Allocator.fixed_list[T](self, capacity: i64) -> Result[FixedList[T], AllocError]` | The same, with storage from this allocator, retained for release. |
| `append(self: &mut, value: T) -> Result[(), CapacityError[T]]` | Moves `value` in, or returns it in `Full(value)` when full. Never allocates. |
| `insert(self: &mut, index: i64, value: T) -> Result[(), CapacityError[T] \| IndexError[T]]` | Takes `list.insert`'s positions, `-len()..=len()`. The index is checked first: outside that range returns `value` in `IndexError.OutOfRange(value)`, whether or not the list is full. A valid index on a full list returns `Full(value)`. |
| `extend(self: &mut, other: list[T]) -> Result[(), CapacityError[list[T]]]` | All or nothing: moves every element of `other` if they all fit, otherwise returns `other` unchanged. |
| `reserve(self: &mut, additional: i64) -> Result[(), CapacityError[()] \| AllocError]` | `Ok` when `additional` more elements fit, otherwise `Full(())`; never allocates. A negative `additional` returns `AllocError.CapacityOverflow`, as `list.reserve` does. |
| `capacity()`, `remaining()`, `is_full()`, `len()`, `is_empty()` | Exactly the constructed capacity, `capacity() - len()`, and `len() == capacity()`. |
| `pop(self: &mut, index: i64 = -1) -> Option[T]`, `get(self, index: i64) -> Option[T]` | As for `list`. |
| `get_ref(self, index: i64) -> Option[&T]`, `get_mut(self: &mut, index: i64) -> Option[&mut T]` | As for `list`: lend an element in place. |
| `count(self, value: T) -> i64`, `find(self, value: T)`, `rfind(self, value: T) -> Option[i64]` | As for `list`. |
| `sort(self: &mut, descending: bool = False) -> ()` | As for `list`; never allocates. |
| `value in xs`, `xs == ys` | As for `list`: membership searches the elements, and equality compares elements only, not capacities, including inside another value's `==`. |
| `clear()`, `swap(i, j)`, `reverse()` | As for `list`; never allocate or release storage. There is no `truncate`. |
| `copy(xs)?` | A new `FixedList` of the same capacity from the system allocator, with copied elements. |

`CapacityError[T]` has one variant, `Full(T)`, which owns the rejected value,
following the
[convention for returning moved inputs](conventions.md#returning-moved-inputs).
`std.alloc` re-exports the prelude type `IndexError[T]` used by
[builtin list insertion](../facilities/01-builtins/lists.md#insertion).
Its one variant, `OutOfRange(T)`, owns the value rejected by an invalid
index. The caller can reuse it or drop it, running its destructor once.

A `FixedList` is also a viewed value: `&xs` and `&mut xs` give `&[T]` and
`&mut [T]` [slice views](../language/04-expressions/slices.md#slice-views),
and `&xs[a:b]` a narrower one. So `len(xs)`, `xs[i]`, `xs[i] = v`,
`for x in &xs`, `for x in &mut xs`, `rng.shuffle(&mut xs)` and any function
taking a view work as they do for a list. `print(xs)` shows the elements as a
list, `[1, 2]`. `FixedList` has no `sort_by_key` or `sort_stable_by_key`
methods; sort through a view instead, as
`(&mut xs[:]).sort_by_key(def(x: &i64) -> i64: *x)` or
`(&mut xs[:]).sort_stable_by_key(key)?`.

`FixedList[T]` satisfies [`ListLike[T]`](#growth-protocols) with
`Error = CapacityError[T]`. `FixedList.pop` takes an optional index, so a
protocol requirement `pop(self) -> Option[T]` does not match it; protocol
conformance requires the same parameters.

### Fixed-capacity sets and dictionaries

`FixedSet[T]` and `FixedDict[K, V]` are a `set` and a `dict` with the
[`FixedList`](#fixed-capacity-lists) contract: the capacity is chosen at
construction, construction is the only allocation, and adding beyond the
capacity returns the rejected input instead of growing.

| Signature | Ownership, allocation and errors |
| --- | --- |
| `FixedSet[T].with_capacity(capacity: i64) -> Result[FixedSet[T], AllocError]`, `FixedDict[K, V].with_capacity(capacity: i64) -> Result[FixedDict[K, V], AllocError]` | An empty table for at most `capacity` entries, from the system allocator. Zero is valid and always full; negative or unrepresentable capacity returns `CapacityOverflow`. Call them on the class. |
| `Allocator.fixed_set[T](self, capacity: i64)`, `Allocator.fixed_dict[K, V](self, capacity: i64)` | The same, with the table from this allocator, retained for release. |
| Set `add(self: &mut, value: T) -> Result[(), CapacityError[T]]`, `insert(self: &mut, value: T) -> Result[bool, CapacityError[T]]` | As for `set`; `insert` reports whether `value` was new. Adding a present member needs no room and never fails. |
| Dictionary `insert(self: &mut, key: K, value: V) -> Result[(), CapacityError[(K, V)]]` | Replacing an existing key never fails. A new key on a full dictionary returns `Full((key, value))`. |
| Dictionary `get_or_insert(self: &mut, key: K, default: V) -> Result[&mut V, CapacityError[(K, V)]]` | As for `dict`; a missing key on a full dictionary returns `Full((key, default))`. |
| `update(self: &mut, other)` | All or nothing: entries already present need no room. If the absent ones do not fit, returns `other` unchanged in `Full`. |
| `reserve(self: &mut, additional: i64) -> Result[(), CapacityError[()] \| AllocError]` | As for `FixedList`. |
| `capacity()`, `remaining()`, `is_full()`, `len()`, `is_empty()` | As for `FixedList`. |
| Set `discard(&value) -> bool`, `pop() -> Option[T]`; dictionary `pop(&key) -> Option[V]`, `get(&key) -> Option[V]`, `get_ref`, `get_mut`; `clear()` | As for `set` and `dict`. Removing an entry frees its slot in place. |
| `keys()`, `values()`, `items()`, `keys_snapshot()`, `values_snapshot()`; set algebra such as `union`, `issubset` and `intersection_update` | As for the builtin collection, which receives the call. A `FixedSet` is also accepted as the other operand. Results such as `s.union(&t)?` are ordinary `set`s. |
| `value in s`, `key in d`, `d[key]`, `s == t` | As for `set` and `dict`; equality ignores capacities. |
| Dictionary `into_keys(self) -> Result[list[K], AllocError]`, `into_values(self) -> Result[list[V], AllocError]` | As for `dict`: consumes the dictionary and returns a system-backed list. |
| `copy(s)?` | A new fixed collection of the same capacity from the system allocator, with copied entries. |

`FixedSet[T]` satisfies [`SetLike[T]`](#growth-protocols) with
`Error = CapacityError[T]`, and `FixedDict[K, V]` satisfies `DictLike[K, V]`
with `Error = CapacityError[(K, V)]`.

`for x in &s`, `for k in &d` and `for k, v in d.items()` iterate in insertion
order, and `print` shows the entries as a `set` or `dict` does; so do
`for k in r` and `for x in r` through a `&` or `&mut` reference binding `r`.
Builtin methods that grow without a capacity check, such as
`get_or_insert_with` and `symmetric_difference_update`, are not provided; use
`insert`, `get_or_insert` and `update`. As for every dictionary, there is no
`d[key] = value`.

The table is sized for the capacity once. Removal backward-shifts the probe
cluster and recycles the entry's row, so repeated insert and remove cycles at
capacity never allocate and leave no tombstones. A set of a
[small enum](../facilities/01-builtins/sets.md#small-enum-bitsets) uses the
builtin bitset, but its capacity is still the constructed one.

```plenty
from std.alloc import FixedDict, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut sessions = FixedDict[str, i64].with_capacity(2)?
    sessions.insert("ada", 1).unwrap()
    sessions.insert("bob", 2).unwrap()
    # Replacing an existing key needs no room.
    sessions.insert("ada", 3).unwrap()
    match sessions.insert("cy", 4):
        case Ok(_):
            pass
        case Err(CapacityError.Full((name, id))):
            print(f"busy: {name} {id}"?)?
    sessions.pop(&"bob")
    sessions.insert("cy", 4).unwrap()
    print(sessions, sessions.is_full())?
    Ok(())
```
```output
busy: cy 4
{"ada": 3, "cy": 4} True
```

### Fixed-capacity byte buffers

`FixedBytes` is a [`Bytes`](bytes.md) buffer with the same contract. It is
accepted wherever a `&[u8]` view is. These `Bytes` methods cannot grow and
work as for `Bytes`: `get`, `set`, `pop`, `truncate`, `clear`, `fill`,
`overwrite`, `copy_within`, `slice`, `find`, `find_in`, `find_not_in`,
`find_bytes`, `count`, `matches`, `matches_text`, `ascii_run`, `utf8_run`,
`to_list`, `to_text`, `to_text_range`, `to_text_lossy`,
`to_text_lossy_range`, `write_float`, `write_float_spec`, `read_file` and
`read_stdin`. The last four write only within `len()`, so `resize` the buffer
first. `push`, `extend`, `resize` and `reserve` are replaced by the checked
methods below. `Bytes.copy()` is not provided; use `copy(b)?` for a
`FixedBytes` or `b.slice(0, len(b))?` for a `Bytes`.

| Signature | Ownership, allocation and errors |
| --- | --- |
| `FixedBytes.with_capacity(capacity: i64) -> Result[FixedBytes, AllocError]`, `Allocator.fixed_bytes(self, capacity: i64)` | An empty buffer holding at most `capacity` bytes, from the system allocator or this allocator. |
| `push(self: &mut, value: u8) -> Result[(), CapacityError[u8]]` | Appends one byte, or returns it when full. |
| `extend(self: &mut, source: &[u8]) -> Result[(), CapacityError[()]]` | All or nothing. `source` is borrowed, so the error carries nothing. |
| `resize(self: &mut, count: i64, fill: u8) -> Result[(), CapacityError[()] \| AllocError]` | Shrinking always succeeds; a `count` beyond the capacity is `Full(())`, a negative one `CapacityOverflow`. |
| `reserve`, `capacity()`, `remaining()`, `is_full()`, `len()`, `is_empty()`, `copy(b)?`, `==` | As for `FixedList`. |

`print(b)` shows `b"..."`, and `b[i]` reads a byte.

`FixedBytes` and `StaticBytes` satisfy no [growth protocol](#growth-protocols):
`Bytes` names its growth `push`, not `append`. Code that only reads or
rewrites bytes takes a `&[u8]` or `&mut [u8]` view.

### Static lists

`StaticList[T, const N: i64]` is a list of at most `N` elements whose storage
is part of the value, like an [`array[T, N]`](../language/03-types/arrays.md).
Use it for a small limit known when the program is written, such as the
pending tokens of a parser. Construction cannot fail and never allocates, so a
program can hold one in a local, a field or a collection element without any
allocator.

| Signature | Ownership, allocation and errors |
| --- | --- |
| `StaticList[T, N]()` | An empty list. `N` must be a nonnegative constant; a negative `N`, or storage over the 65,536-byte inline limit, is a compile error that points to `FixedList`. |
| `append`, `insert`, `extend`, `pop`, `get`, `get_ref`, `get_mut`, `count`, `find`, `rfind`, `sort`, `clear`, `swap`, `reverse`, `in`, `==` | As for [`FixedList`](#fixed-capacity-lists), with the same signatures and `CapacityError[T]`, `IndexError[T]` and `CapacityError[list[T]]` errors. None allocates. `==` and `!=` need both sides to have the same type, capacity included, as for arrays: comparing `StaticList[i64, 3]` with `StaticList[i64, 4]` or a `FixedList` is a compile error. |
| `reserve(self: &mut, additional: i64) -> Result[(), CapacityError[()]]` | `Ok` when `additional` more elements fit, otherwise `Full(())`. Capacity operations on a static collection never report `AllocError`, so a negative `additional`, which `FixedList.reserve` reports as `CapacityOverflow`, is `Full(())` too. |
| `capacity()`, `remaining()`, `is_full()`, `len()`, `is_empty()` | `capacity()` is `N`. A generic function reads `N` as a constant through a value parameter, as in `def room[T, const N: i64](xs: &StaticList[T, N]) -> i64: N`. |
| `copy(xs)?` | Another `StaticList[T, N]` with copied elements. It allocates only for elements whose copies do; the `Result` reports their failure. A value containing static lists copies structurally. |

Equality differs between the families: a `FixedList` compares equal to
another `FixedList` with the same elements whatever their capacities, while a
`StaticList` compares only with a `StaticList` of the same type, `N` included.

Views, indexing, `for`, `rng.shuffle(&mut xs)` and printing work as for a
`FixedList`. `StaticList[T, N]` satisfies [`ListLike[T]`](#growth-protocols)
with `Error = CapacityError[T]`. Moving an element out by indexing is
rejected for a type that moves; borrow it with `&xs[i]`, take it with `pop`,
or copy it.

Moves copy the storage; borrows copy nothing. Moving, returning or passing a
`StaticList` by value copies all `N` slots, used or not, as for an array.
Pass a large one as `&xs` or `&mut xs`, or keep it in a field of a value that
lives on the heap. Destructors run once for each live element, when it is
removed, rejected or dropped with the list.

```plenty
from std.alloc import StaticList, CapacityError

class Parser:
    pending: StaticList[str, 2]

def push(parser: &mut Parser, token: str) -> Result[(), CapacityError[str]]:
    parser.pending.append(token)

def main() -> Result[(), AllocError | IoError]:
    mut parser = Parser(StaticList[str, 2]())
    for token in ["(", "x", ")"]?:
        match push(&mut parser, token):
            case Ok(_):
                pass
            case Err(CapacityError.Full(back)):
                print("full, got back", back)?
    print(parser.pending, parser.pending.capacity())?
    Ok(())
```
```output
full, got back )
["(", "x"] 2
```

### Static sets, dictionaries and byte buffers

`StaticSet[T, const N: i64]`, `StaticDict[K, V, const N: i64]` and
`StaticBytes[const N: i64]` are to [`FixedSet`, `FixedDict`](#fixed-capacity-sets-and-dictionaries)
and [`FixedBytes`](#fixed-capacity-byte-buffers) what `StaticList` is to
`FixedList`: the capacity is a type argument, the storage is part of the
value, and nothing they do allocates. A set or dictionary also holds its hash
index inline. Keys hash and compare as in the builtin `set` and `dict`.

| Signature | Ownership, allocation and errors |
| --- | --- |
| `StaticSet[T, N]()`, `StaticDict[K, V, N]()`, `StaticBytes[N]()` | Empty. `N` must be a nonnegative constant. The 65,536-byte inline limit applies to the whole value, index included: a `StaticSet[i64, 4094]` fits and a `StaticSet[i64, 4095]` is a compile error that points to `FixedSet`. Over-large `StaticDict` and `StaticBytes` errors point to `FixedDict` and `FixedBytes`. |
| Set `add`, `insert`, `update(set[T])`, `discard`, `pop`, `clear` | As for `FixedSet`, with the same `CapacityError` values. `pop()` removes the last row. |
| Dictionary `insert`, `get_or_insert`, `get`, `get_ref`, `get_mut`, `pop(&key)`, `clear`, `into_keys`, `into_values` | As for `FixedDict`. `into_keys` and `into_values` return system-backed lists, so they report `AllocError`. |
| `StaticBytes` `push`, `extend` | As for `FixedBytes`. |
| `StaticBytes` `resize(self: &mut, count: i64, fill: u8) -> Result[(), CapacityError[()]]` | As for `FixedBytes`, except that a negative `count`, like one beyond `N`, is `Full(())`: capacity operations on a static collection never report `AllocError`. Shrinking only lowers the length. |
| `StaticBytes` `get`, `set`, `pop`, `truncate`, `clear`, `fill`, `overwrite`, `copy_within`, `slice`, `find`, `find_in`, `find_not_in`, `find_bytes`, `count`, `matches`, `matches_text`, `ascii_run`, `utf8_run`, `to_list`, `to_text`, `to_text_range`, `to_text_lossy`, `to_text_lossy_range` | As for `FixedBytes`. A `StaticBytes` is accepted wherever a `&[u8]` view is, and `b[i]` reads a byte. |
| `reserve(self: &mut, additional: i64) -> Result[(), CapacityError[()]]`, `capacity()`, `remaining()`, `is_full()`, `len()`, `is_empty()`, `copy(x)?` | As for `StaticList`: `capacity()` is `N`, and a negative `additional` is `Full(())`. |
| `x in s`, `k in d`, `d[k]`, `==` | `d[k]` traps when the key is missing; use `get` to test. `==` ignores order but needs the same type, capacity included; it finds each entry through the other's index, so it takes linear time. As for every dictionary, there is no `d[k] = v` or `&mut d[k]`; use `get_mut`. |

`for x in &s`, `for k in &d`, `for v in d.values()`, `for k in d.keys()` and
`for k, v in d.items()` iterate in insertion order until an entry is removed:
removal moves the last row into the vacated one. As for `dict`,
`(&mut d).values()` and `(&mut d).items()` lend the values exclusively.
A loop evaluates its dictionary once, whatever expression names it: an
element such as `rows[next()]`, a reference a call returns, or a temporary,
which is dropped when the loop ends. `(&mut d).items()` and
`(&mut d).values()` take any place, as for `dict`: a binding, a field, or an
element at a constant or computed index such as `(&mut rows[i]).items()`.
Unlike `dict`, keys and values are separate stores, so a `d.keys()` view may
stay live while `(&mut d).values()` changes the values. A
`keys()` or `values()` result is a slice view of the rows, so it prints as a
list. `print` shows a set or
dictionary as the builtin does and a byte buffer as `b"..."`. Destructors run
once for each live entry, when it is replaced, removed, rejected or dropped
with the collection.

Each table has at most `N` rows and a power-of-two index of at least `2N`
entries, so probes stay short. Removal backward-shifts the probe run and
leaves no tombstones, so repeated insertion and removal at capacity never
degrades. Moving one by value copies all of its storage, as for `StaticList`.

`StaticSet[T, N]` satisfies [`SetLike[T]`](#growth-protocols) with
`Error = CapacityError[T]`, and `StaticDict[K, V, N]` satisfies
`DictLike[K, V]` with `Error = CapacityError[(K, V)]`.

```plenty
from std.alloc import StaticDict, StaticSet, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut seen = StaticSet[str, 4]()
    mut counts = StaticDict[str, i64, 2]()
    for word in ["to", "be", "or", "to"]?:
        seen.add(word).unwrap()
        match counts.get_or_insert(word, 0):
            case Ok(n):
                unchecked:
                    *n += 1
            case Err(CapacityError.Full((w, _))):
                print("no room for", w)?
    print(seen, counts, counts["to"])?
    Ok(())
```
```output
no room for or
{"to", "be", "or"} {"to": 2, "be": 1} 2
```

### Growth protocols

A function that adds to a caller's collection is generic over one of three
protocols. Each has an associated `Error`, determined by the collection's own
growth method, so a caller passing a builtin collection never sees a capacity
error. A function that only reads or rewrites elements takes a
[slice view](../language/04-expressions/slices.md#slice-views) instead.

```plenty fragment
pub protocol ListLike[T]:
    type Error
    def append(self: &mut ListLike[T], value: T) -> Result[(), Error]
    def len(self) -> i64
    def capacity(self) -> i64

pub protocol SetLike[T]:
    type Error
    def add(self: &mut SetLike[T], value: T) -> Result[(), Error]
    def insert(self: &mut SetLike[T], value: T) -> Result[bool, Error]
    def len(self) -> i64

pub protocol DictLike[K, V]:
    type Error
    def insert(self: &mut DictLike[K, V], key: K, value: V) -> Result[(), Error]
    def pop(self: &mut DictLike[K, V], key: &K) -> Option[V]
    def len(self) -> i64
```

| Protocol | Satisfied by, with `Error` |
| --- | --- |
| `ListLike[T]` | `list[T]` (`AllocError`); `FixedList[T]` and `StaticList[T, N]` (`CapacityError[T]`) |
| `SetLike[T]` | `set[T]` (`AllocError`); `FixedSet[T]` and `StaticSet[T, N]` (`CapacityError[T]`) |
| `DictLike[K, V]` | `dict[K, V]` (`AllocError`); `FixedDict[K, V]` and `StaticDict[K, V, N]` (`CapacityError[(K, V)]`) |

A class satisfies a protocol when it has each method with the same receiver,
parameters and result; its `Error` is whatever its `append`, `add`, `insert`
returns. `capacity()` is the room before reallocation for a `list` but the
hard limit for the fixed and static lists, so `capacity() - len()` cannot
predict in generic code whether the next `append` fails. `DictLike` requires `pop` rather than
`get`: `get` copies the value out and is rejected for a value type that moves,
while taking the value with `pop` and inserting a replacement works for any
`V`. Bound checks instantiate every required method, so a `get` requirement
would exclude such dictionaries even from functions that never read.

Bounds are resolved at compile time: each collection type gets its own copy of
the generic function, and a call through the bound compiles to the same
operation as a direct call, with no dispatch. These are static bounds only;
protocols with associated types cannot be [boxed](../language/07-generics/boxed-protocols.md).

The protocols carry only growth and size. `reserve` is left out because its
failure differs by family (`AllocError` for builtins, `CapacityError[()] |
AllocError` for the fixed collections, `CapacityError[()]` for the static
ones), and one associated `Error` would have to merge them. A generic function
that needs all-or-nothing growth appends and handles the error at the first
failure; the elements appended before it stay.

A protocol cannot require a method that returns a reference, so there is no
in-place update such as `get_or_insert` or `get_mut` through `DictLike`.
Update a value by taking it with `pop` and inserting the new one; the update
moves the key to the end of the iteration order.

Combine the collection's error with a function's own failures through a
generic error enum with a variant holding `L.Error`, as the
[allocation-failure convention](conventions.md#allocation-failure) prefers.
An anonymous sum with `L.Error` is not accepted.

```plenty
from std.alloc import CapacityError, FixedList, ListLike

enum ImportError[E]:
    Blank
    Store(E)

def import_names[L: ListLike[str]](out: &mut L, lines: list[str]) -> Result[i64, ImportError[L.Error]]:
    for line in lines:
        if len(line) == 0:
            return Err(ImportError[L.Error].Blank)
        match out.append(line):
            case Ok(_):
                pass
            case Err(error):
                return Err(ImportError[L.Error].Store(error))
    Ok(out.len())

def main() -> Result[(), AllocError | IoError]:
    mut names: list[str] = []?
    result: Result[i64, ImportError[AllocError]] = import_names(&mut names, ["ada", "bob", "cy"]?)
    match result:
        case Ok(count):
            print(count)?
        case Err(ImportError.Blank):
            print("blank line")?
        case Err(ImportError.Store(error)):
            return Err(error)
    mut two = FixedList[str].with_capacity(2)?
    match import_names(&mut two, ["ada", "bob", "cy"]?):
        case Ok(count):
            print(count)?
        case Err(ImportError.Blank):
            print("blank line")?
        case Err(ImportError.Store(CapacityError.Full(name))):
            print("no room for", name)?
    print(names, two)?
    Ok(())
```
```output
3
no room for cy
["ada", "bob", "cy"] ["ada", "bob"]
```

The annotation on `result` states the error for a `list[str]`:
`ImportError[AllocError]`, with no capacity variant.

### Consume dictionary values

`out.into_values(source)` consumes an owned dictionary and returns `Result[list[V], AllocError]`. It reserves the result in `out` before transferring values in insertion order. Only the outer list uses `out`; the values keep their backing. On refusal, the provider error is returned without retry and the dictionary drops all keys and values. On success, only the keys drop with the dictionary. Use `source.into_values()` for the ordinary system-backed result.

### Select stable-sort workspace

`workspace.sort_stable_by_key(&mut rows, key, descending=False)` sorts a list or exclusive slice view in place. Ordered input needs no allocation; otherwise the sort requests one temporary block from `workspace` before moving rows. Refusal leaves rows unchanged, with no fallback. The key may already have run. A key returning `Result[K, E]` adds `E` to the allocation error type and may fail after some rows have moved. The block is released before return. Neither the row owner nor allocations inside the key change policy.

### Copy a list slice with an output allocator

`Allocator.slice[T](self, source: &list[T], start: i64 | Unset = Unset.Unset, stop: i64 | Unset = Unset.Unset, step: NonZero[i64] = 1) -> Result[list[T], AllocError]`
borrows the allocator and the source. `out.slice(&xs, a, b, k)?` copies the
same elements, in the same order, as `xs[a:b:k]?`, but selects `out` for the
new list. Neither form inherits the source list's provider.

`Unset` is a copyable enum with one variant, `Unset.Unset`. Passing it for
`start` or `stop` is the same as omitting that argument. Integer bounds count
from the end when negative and clamp to the list, with an exclusive stop.
With a positive step the default range runs from zero to the length. With a
negative step it runs from the last element to *before* the first; `stop=-1`
instead names the last element. A nonzero step literal converts implicitly;
`0` is a compile error. For a computed `i64`, use `NonZero.try_from(k)?`:
zero returns `RangeError.OutOfRange` at the conversion, not at `slice`.

Only selected elements are duplicated. As in a [list bracket slice](../language/04-expressions/slices.md#receivers-and-results),
`T` need not be `CopyType`, but its owned parts must support explicit copying:
recursive owned data and custom destructors are rejected even for an empty
range. Elements cannot carry loans. Newly copied boxes and collections use
`out` throughout; immutable text can keep its backing, and each `Shared` handle
(including a whole list element) shares the same content.

The result has at most `len(source)` elements. Even an empty result allocates
its list object and bookkeeping. New owners retain the output provider for
growth and cleanup after the source and handle are dropped. An unrepresentable
allocation size returns `CapacityOverflow`; a provider refusal returns that
provider's `AllocError` without fallback. Either failure releases partial
copies and leaves the source intact.

This method takes a list, not a slice view, text, bytes or a columnar list.
Use `&xs[a:b]` to borrow a contiguous range without allocating. The two-bound
[list method](../facilities/01-builtins/lists.md#slices) `temporary.slice(a, b)` can
transfer affine elements with their existing storage instead of copying them.

### Copy a columnar list slice

`Allocator.slice_clist[T](self, source: &clist[T], start: i64 | Unset = Unset.Unset, stop: i64 | Unset = Unset.Unset, step: NonZero[i64] = 1) -> Result[clist[T], AllocError]`

`out.slice_clist(&rows, step=-1)?` makes an independent columnar list with
its rows in reverse order. Bounds and steps follow the [list slice rules](#copy-a-list-slice-with-an-output-allocator).
Like `rows[a:b:k]?`, the call requires access to every field of the
[primitive row class](../facilities/01-builtins/clists.md); `@copy` is not required.
It copies the selected values column by column without running initializers or
materializing temporary row objects. The result carries no loan from either input.

A single selected block holds the owner and the columns for at most
`len(source)` copied rows, with capacity rounded up for alignment. An empty
result still requests an owner so future growth uses `out`. An unrepresentable
layout returns `CapacityOverflow`; provider refusal returns its `AllocError`.
Neither changes the source or retries elsewhere. After the handle is dropped,
`reserve` and growing `append` still use its provider, as does final release.
A bracket slice of the result does **not** inherit its provider.

[Checked serialization](serial.md) accounts for callbacks even when a clist's
provider is not visible at the call site. When the program emits this method
and registers a compiled provider, checked segments that may grow or release
a clist have no finite stack budget. Reading the count or a scalar field
does not itself invoke a callback.

For [task joins and pool waits](../facilities/03-concurrency/channels.md#which-workers-can-wait),
constructing a selected clist can wait. When both the slice method and a
compiled provider are present, growing or dropping a clist can wait too,
including cleanup of a field, local, or queued message. The owner type does
not distinguish ordinary from selected storage. If a worker can construct the
slice through an allocator it receives, or grow or release a clist reachable
from its inputs, the [join-under-lock check](../facilities/03-concurrency/mutex.md#waits-the-compiler-rejects)
includes the mutex types held by compiled provider state. A shared borrow used
only to inspect a count or a scalar field does not call the provider.

### Share a view of handles into a list

`out.share_view(source)` takes `&[Shared[T]]` and returns `Result[list[Shared[T]], AllocError]`. The result list uses `out` for storage, growth and release. Each element shares its existing payload, including repeated handles to the same object. Neither the payloads nor the source list move. Allocation failure leaves the source unchanged and never retries on the system. Unlike `copy_view`, this operation explicitly asks to share each handle.

### Copy a slice view into a list

`Allocator.copy_view[T](self, source: &[T]) -> Result[list[T], AllocError]`
borrows the allocator and reads the view in order. Pass `out.copy_view(v)?`
when a helper has only the view, or `out.copy_view(&xs[a:b])?` to copy an
adjacent range. The result contains exactly `len(source)` elements. A `&[u8]`
over packed bytes (such as a `Bytes` buffer) and one over a `list[u8]` both
produce `list[u8]`, not `Bytes`. Views have no step; for a strided list copy
use [`out.slice`](#copy-a-list-slice-with-an-output-allocator) on the owner.

Each element follows [`out.copy`](#copy-with-an-output-allocator): newly
copied boxes and collections use `out` recursively, while immutable text and
nested `Shared` handles can keep their backing. Elements must be storable,
loan-free and eligible for explicit copy; they need not be `CopyType`.
Unlike ordinary [`list(v)?` and `v[a:b]?`](../language/04-expressions/slices.md#operations-on-views),
which call `share()` for a bare `Shared` element, `copy_view` rejects that
element type. There is no `share_view` method.

The result owns its list storage, even when empty, and retains the output
provider for growth and cleanup. It carries no source loan: a named view still
borrows its source until its last use, but the list can outlive both the source
and the allocator handle. An unrepresentable capacity returns `CapacityOverflow`;
a provider refusal returns the provider's `AllocError` without fallback. On
failure the method drops any partial list and copied elements. The source is
unchanged on either return.

### Copy a byte slice into packed storage

`Allocator.slice_bytes(self, source: &[u8], start: i64 | Unset = Unset.Unset, stop: i64 | Unset = Unset.Unset, step: NonZero[i64] = 1) -> Result[Bytes, AllocError]`
reads a byte view and returns an independent `std.bytes.Bytes`, not the
`list[u8]` that [`copy_view`](#copy-a-slice-view-into-a-list) returns.
Pass a `bytes` literal, a borrowed `Bytes` or `list[u8]`, or a subview. Bounds
apply to **the view**, not the underlying owner. For example,
`out.slice_bytes(&buf[2:6], step=-1)?` reverses just those four bytes if
`buf` is at least six bytes long.

As with [list slices](#copy-a-list-slice-with-an-output-allocator), negative
bounds count from the end, bounds clamp, and the stop is exclusive. Omit a
bound or pass `alloc.Unset.Unset` (with `import std.alloc as alloc`). For a
reverse step, an omitted stop lies *before* index zero; `stop=-1` names the
last byte instead. A nonzero literal step is accepted directly; convert a computed
`i64` with `NonZero.try_from(k)?` before the call.

The owner and its packed payload use `out`; an empty result still allocates
its owner. Only the selected bytes are copied (at most `len(source)`), directly
into their final storage without a temporary list.
The result carries no source loan and keeps the output provider for growth and
cleanup after both source and allocator handle are dropped. Unrepresentable
storage returns `CapacityOverflow`; a refusal returns the provider's `AllocError`
without fallback. Partial storage is released and the source is unchanged.

A [checked serializer](serial.md) cannot bound the stack used by a compiled
provider behind a `Bytes`. If the program emits both `slice_bytes` and compiled
provider registration, a segment that may grow or release byte storage can
return `Fault.StackLimit` before the segment runs, even for an ordinary buffer
or one with spare capacity. If the adapter's rejection path cannot be bounded
either, the compiler rejects the program instead.

By contrast, `buf[a:b:k]?` uses the same bounds but ordinary output storage,
regardless of `buf`'s provider. `buf.slice(a, b)?` also uses ordinary storage,
but takes no step and traps unless `0 <= a <= b <= buf.len()`.

### Change ASCII case or strip byte edges

`out.lower_bytes(source)` and `out.upper_bytes(source)` copy a borrowed `&[u8]`
into independent packed storage, mapping only ASCII `A`–`Z` or `a`–`z`.
High bytes and NUL are data, with no UTF-8 validation.

`out.strip_bytes(source, set)`, `out.lstrip_bytes(source, set)` and
`out.rstrip_bytes(source, set)` copy the bytes left after trimming both ends,
the left end or the right end. Omit `set` for ASCII whitespace (space, tab,
LF, CR, vertical tab and form feed), or supply a `&[u8]` of individual bytes
to remove. An empty set removes nothing. Neither input is changed or retained.

All five return `Result[Bytes, AllocError]`. They allocate only the final owner
and up to `len(source)` bytes of payload through `out`, even if the bytes
are unchanged. An empty result still needs a selected owner. As with
[`slice_bytes`](#copy-a-byte-slice-into-packed-storage), growth and release use
the retained provider. Size overflow or provider refusal is reported without
system fallback; provisional storage is released.

### Replace bytes in a frame

`out.replace_bytes(source, old, replacement)` returns `Result[Bytes, AllocError]`. Matches are nonoverlapping. An empty needle inserts the replacement before, between and after the source bytes. Even when nothing matches, the result is an independent copy. Capacity is checked as the output grows, not preflighted; an unrepresentable capacity returns `AllocError.CapacityOverflow`. The returned `Bytes`, including an empty result, retains `out` for growth and release. Refusal releases partial output without consuming the inputs or retrying with system storage.

### Join byte fields

`out.join_bytes(separator, parts)` returns `Result[Bytes, AllocError]`. Each list element must be borrowable as `&[u8]` (for example, `list[u8]` or `Shared[list[u8]]`, not `str`). As in [ordinary byte joining](bytes-stringlike.md#copies-allocation-and-joining), separators appear only between parts. If the total including separators exceeds `i64.MAX`, the method returns `AllocError.CapacityOverflow` before requesting storage. Otherwise it reserves the result and writes directly into it. The returned `Bytes`, including an empty result, retains `out` for growth and release. Refusal releases partial output without consuming the inputs or retrying with system storage.

### Split byte views into fields

`out.split_bytes(source, separator)` borrows two `&[u8]` views and returns
`Result[list[Bytes], AllocError]`. It matches the whole separator from left
to right without overlap, keeping leading, adjacent and trailing empty fields.
Empty input gives one empty `Bytes`. An empty separator traps before the first
provider request.

`out.split_whitespace_bytes(source)` borrows a `&[u8]` and returns the same
type. It skips runs of ASCII space, tab, LF, vertical tab, form feed and CR;
empty or all-whitespace input gives an empty list. Neither operation decodes
text. NUL and high bytes can occur in fields or in an explicit separator.

As with [ordinary byte splitting](bytes-stringlike.md), at most `len(source)`
bytes are copied across at most one more field than input bytes. Here the list
and **every field**, including an empty `Bytes`, retain `out` for later growth
and release. Inputs need not outlive the result. On allocation failure the
operation returns the `AllocError`, releases partial output and leaves the
inputs usable. There is no scratch buffer or system fallback.

### Join a generator of strings

`out.join_text_stream(separator, source)` borrows a `&strview` and consumes a `Generator[str]`. It returns `Result[str, AllocError]`. The join copies each piece into a growable UTF-8 byte buffer, inserting the separator only between pieces. It releases its handle to the piece before resuming the generator. The generator's own allocations keep their original policy.

Both the scratch buffer and any non-inline result use `out`. Even an empty stream can fail when creating scratch. During finalization, scratch and the result can both be live. Refusal drops the scratch, current item and generator (including its captures); it neither retries nor returns a resumable generator. Use `join_text` for an existing view to avoid scratch entirely.

### Join a borrowed view of strings

`out.join_text(separator, parts)` borrows a `&strview` and a `&[str]`, returning `Result[str, AllocError]`. The separator goes **between** elements, including empty elements. An empty view yields empty text. Even a single long element is copied into `out`, not retained from the input. The method measures the borrowed pieces, then writes directly into inline text (up to seven UTF-8 bytes) or one selected block. It uses no scratch buffer or system fallback. Failure leaves both inputs unchanged. This method does not accept one-pass generators; ordinary `separator.join(parts)` is unchanged.

### Remove a text prefix or suffix

`out.removeprefix_text(source, prefix)` and `out.removesuffix_text(source, suffix)` borrow whole strings or substrings (`&strview`) and return `Result[str, AllocError]`. They remove at most one exact match at the named end. An empty or absent affix leaves the contents unchanged, but the result is still independent: up to seven UTF-8 bytes fit inline, otherwise one block comes from `out`. No scratch or fallback is used. Ordinary `.removeprefix()` and `.removesuffix()` are unchanged.

### Split text into selected storage

`out.split_text(source)` borrows a whole string or substring (`&strview`) and returns `Result[list[str], AllocError]`. Like ordinary `.split()`, it splits on runs of Unicode `White_Space` and omits empty fields. NUL and U+200B (zero-width space) stay in the field. Empty or all-whitespace input produces an empty list that still uses `out` for later growth.

`out.split_text(source, separator)` borrows two whole strings or substrings (`&strview`) and returns `Result[list[str], AllocError]`. Like ordinary `.split(separator)`, it matches literally from left to right and preserves empty fields. Empty input gives one empty field. A literal empty separator is rejected at compile time; a computed empty separator traps before allocation rather than returning `AllocError`.

The list uses `out`, as does each field longer than seven UTF-8 bytes. Even when nothing matches, a long field is copied rather than shared with the source. On allocation failure the list and all completed fields are released, both inputs remain usable, and there is no system retry. Neither form changes ordinary `.split()` or `.splitlines()` policy or semantics.

### Split text into lines

`out.splitlines_text(source, keepends=False)` borrows a whole string or substring (`&strview`) and returns `Result[list[str], AllocError]`. It uses the same [line boundaries as ordinary `.splitlines()`](../facilities/01-builtins/text-splitting.md#lines): CRLF counts once, blank lines keep their positions, and a final terminator does not add another line. Pass `keepends=True` to include the original terminator in each line.

The list uses `out` even for empty input, so later growth of that empty list also uses `out`. Each line is copied independently: up to seven UTF-8 bytes (including any retained ending) fit inline; longer lines use `out`. There is no intermediate list or system retry. Refusal releases partial output and leaves the source usable.

Use `out.decode_text_lossy(source: &[u8]) -> Result[str, AllocError]` for display when malformed UTF-8 is acceptable. Like `Bytes.to_text_lossy_range`, it emits one U+FFFD per maximal malformed subpart, including a truncated trailing sequence. Only the selected range matters. It measures the repaired output before writing, without heap scratch; up to seven output bytes fit inline, otherwise one independent block comes from `out`. Unrepresentable length returns `AllocError.CapacityOverflow`; allocator refusal is propagated without system retry.

`out.decode_text(source: &[u8])` validates only the borrowed range. Both `&data` for a whole `Bytes` and `&data[start:stop]` work without an intermediate buffer. A range containing invalid or incomplete UTF-8 returns `BytesError.InvalidUtf8` before requesting storage. Up to seven UTF-8 bytes fit inline; longer text is copied into one selected block. Refusal returns `BytesError.Allocation` without system fallback.

### Quote plain text

`out.quote_text(source)` borrows text and returns its double-quoted `str.repr` spelling. It measures escapes before writing directly into the result. Up to seven UTF-8 bytes including quotes fit inline; otherwise it requests one block from `out`. Refusal leaves the source usable. This is not a general formatter and never calls a user-defined debug method.

### Convert text case with an output allocator

`out.lower_text(source)` and `out.upper_text(source)` borrow a whole string or substring (`&strview`) and return `Result[str, AllocError]`. They use the same per-scalar Unicode mappings as `.lower()` and `.upper()`: `ß` uppercases to `SS`, and `İ` lowercases to `i` plus a combining dot. The **mapped** UTF-8 length determines storage. Up to seven bytes fit inline; longer results use one block from `out`, even when no character changes. Neither method needs scratch storage or retries on the system; refusal leaves the source usable. Ordinary case conversion retains its system-storage policy.

### Trim text with an output allocator

`out.strip_text(source)` removes Unicode `White_Space` from both ends; `out.lstrip_text(source)` and `out.rstrip_text(source)` remove it only from the left or right. All three borrow a whole string or substring (`&strview`) and return `Result[str, AllocError]`. Interior whitespace is preserved. Empty or all-whitespace input yields empty text. Up to seven retained UTF-8 bytes fit inline; longer results use one block from `out` even if nothing was trimmed. There is no scratch or fallback, and refusal leaves the source usable. Ordinary `.strip()`, `.lstrip()`, and `.rstrip()` keep their system-storage policy.

### Replace literal text with an output allocator

`out.replace_text(source, old, new)` borrows three whole strings or substrings (`&strview`) and returns `Result[str, AllocError]`. Matches are literal, non-overlapping and replaced from left to right. An empty `old` inserts `new` at each Unicode scalar boundary, including both ends. The method checks the final size before allocation. Up to seven UTF-8 bytes fit inline; longer results use one block from `out`, even if nothing matched. It needs no scratch or system fallback. Refusal leaves all inputs usable. Ordinary `.replace()` keeps its system-storage policy.

### Repeat text with an output allocator

`out.repeat_text(source, count)` borrows a whole string or substring (`&strview`) and returns `Result[str, AllocError]`. A nonpositive `i64` count or an empty source yields empty text. If the repeated length exceeds `i64.MAX`, it returns `AllocError.CapacityOverflow` before calling the provider. Up to seven UTF-8 bytes fit inline. Longer results use one block from `out`, even when `count` is one. No scratch storage or fallback is needed; refusal leaves the source usable. Ordinary `source.repeat(count)` keeps its system-storage policy.

### Concatenate text with an output allocator

`out.concat_text(left, right)` borrows two text views (`&strview`), including whole strings, and returns `Result[str, AllocError]`. Up to seven **UTF-8 bytes** fit inline. For longer results it writes both ranges directly into one block from `out`, even if one input is empty. The result can outlive both inputs and the allocator handle. Refusal leaves both inputs usable, without a system retry. Ordinary `+` and `.concat()` keep their system-storage policy.

### Copy a text slice with an output allocator

`Allocator.slice_text(self, source: &strview, start: i64 | Unset = Unset.Unset, stop: i64 | Unset = Unset.Unset, step: NonZero[i64] = 1) -> Result[str, AllocError]`
returns independent immutable text. Pass a whole string, a literal, or a
[substring view](../language/04-expressions/slices.md#substring-views).
Bounds count **Unicode scalars within the input view**, not UTF-8 bytes or
grapheme clusters. As with text brackets, negative bounds count from the end,
bounds clamp, and the stop is exclusive. Omission (`alloc.Unset.Unset`) is
not the same as `-1` when stepping backwards. Pass a nonzero literal step or
convert a computed step with `NonZero.try_from(k)?`.

The result is no larger in bytes than the input. Up to seven UTF-8 bytes,
including empty text, fit in the result word without calling `out`. Longer
results request one block from `out` for the header and bytes; even a full
slice copies rather than sharing the input. There is no temporary string or
index buffer. The result outlives both the loan and the allocator handle;
counted copies retain the backing until the last release. An unrepresentable
layout returns `CapacityOverflow`; provider refusal returns its `AllocError`
without changing the input or retrying with system storage. Ordinary `s[a:b:k]?`
and `view[a:b:k]?` still use ordinary storage, regardless of the source.

**Checked serialization:** if the program emits both `slice_text` and a compiled
provider registration, releasing an owning `str` may call a provider with
unknown stack use. The checked rejection bridge takes a `Fault` that may itself
own a string, so even an adapter that simply returns its fault cannot prove
that rejection is safe. See [checked codec stack budgets](serial.md). Text
selection with no compiled provider does not impose that restriction.

**Worker waits:** with both a `slice_text` producer and a compiled provider,
constructing a slice or releasing an owning `str` can call code that waits.
This includes implicit cleanup of string fields. If the worker receives the
allocator used to construct the slice, or can release text from its inputs,
[join and pool checks](../facilities/03-concurrency/channels.md#which-workers-can-wait)
account for mutex types reachable through the provider, even though `str` does
not name the provider. Reading a length through a shared loan does not call it.

### Dictionaries and sets

| Signature | Result on success |
| --- | --- |
| `Allocator.empty_dict[K: KeyType, V](self) -> Result[dict[K, V], AllocError]` | An empty dictionary; no entries are reserved. |
| `Allocator.dict_with_capacity[K: KeyType, V](self, capacity: i64) -> Result[dict[K, V], AllocError]` | An empty dictionary with room for at least `capacity` entries. |
| `Allocator.empty_set[T: KeyType](self) -> Result[set[T], AllocError]` | An empty set; no hash entries are reserved. |
| `Allocator.set_with_capacity[T: KeyType](self, capacity: i64) -> Result[set[T], AllocError]` | An empty hash-backed set with room for at least `capacity` members, or a bitset with room for its whole domain. |

All four methods borrow the allocator. Even an empty owner allocates. For a
hash-backed collection, the object, bookkeeping, rows, insertion-order links
and buckets all use the selected allocator, including later reserve and rehash.
Partial construction releases any storage obtained. If growth fails, existing
entries and their lookup behavior are unchanged. Provider errors propagate as
`AllocError`, without retrying through the system allocator.

Both capacity arguments count entries, not bytes. Zero is valid; a negative or
unrepresentable request returns `AllocError.CapacityOverflow`. For a
[finite-domain bitset](../facilities/01-builtins/sets.md#small-enum-bitsets),
the constructor still checks the ordinary entry-count limit before calling the
provider. A valid request larger than the domain is allowed: the owner allocates
once, with room for every possible member regardless of the hint. Valid reserve
and insertion need no further backing allocation.

The [ordinary collection rules](../facilities/01-builtins/collections.md) apply:
keys and members must satisfy `KeyType`; dictionary values must be heap-storable.
For example, a reference or generator cannot be a stored value, and hidden task
or channel ownership is rejected. Selecting a table does not select storage for
nested values, even a string key constructed from bytes. Neither `copy` nor
ordinary set methods inherit an input's allocator for their result.

### Copy dictionary keys into a set

`Allocator.to_set[K: KeyType](self, view: KeyView[K]) -> Result[set[K], AllocError]`
borrows the allocator and the dictionary behind `view`. Pass a named key view
as `out.to_set(view)` (not `&view`), or project the keys directly as
`out.to_set(d.keys())`, including when `d` is a borrowed dictionary. Only the
keys are copied. They must support explicit copying: affine keys are allowed,
but keys containing custom cleanup are not. Values need not be copyable.

The independent set has one member per dictionary entry. It retains `out`'s
provider for its storage, growth and cleanup; immutable text in a key can keep
its existing backing. If allocation fails, the call releases partial output and
returns the provider's `AllocError` without fallback. Neither success nor failure
changes the dictionary, and a named view remains usable.

Only this trusted method can declare a `KeyView` parameter. User functions
borrow the dictionary and call `keys()` locally; they cannot take or return
the view. For a scoped worker, pass the eligible dictionary and allocator by
shared borrow, not the view as a job argument or capture. The dictionary's
value type still participates in worker eligibility checks.

### Set algebra with an output allocator

| Signature | Members of the result |
| --- | --- |
| `Allocator.union[K: KeyType](self, left: &set[K], right: &set[K]) -> Result[set[K], AllocError]` | In either set |
| `Allocator.intersection[K: KeyType](self, left: &set[K], right: &set[K]) -> Result[set[K], AllocError]` | In both sets |
| `Allocator.difference[K: KeyType](self, left: &set[K], right: &set[K]) -> Result[set[K], AllocError]` | In `left` but not `right` |
| `Allocator.symmetric_difference[K: KeyType](self, left: &set[K], right: &set[K]) -> Result[set[K], AllocError]` | In exactly one set |

A direct call to any of these four `std.alloc` methods accepts a shared set
or a dictionary's keys in either position. For example:

| Operands | Call |
| --- | --- |
| Two sets | `out.union(&a, &b)` |
| Set and key view | `out.intersection(&a, d.keys())` |
| Key view and set | `out.difference(d.keys(), &b)` |
| Two key views | `out.symmetric_difference(d.keys(), other.keys())` |

Both operands must have exactly the same `K`, whether inferred or written as in
`out.difference[str](names, &replied)`. For a local `names = d.keys()`, pass
`names`, not `&names`. The dictionary itself, `d.values()` and `d.items()` are
not algebra operands. Two dictionaries may have different, even noncopyable, value
types: the call probes and copies keys only. Unlike `out.to_set(view)`, which
copies every key into a set, algebra never materializes a view as an input set.
Only keys belonging in the result are copied.

This is a direct-call rule for these trusted methods, not a public overload or
a conversion to `&set[K]`. The declared signatures above still apply to
function values. A key view keeps its whole dictionary borrowed through the
call (until last use for a named view). It cannot be stored in a collection,
passed to or returned from a user function, or captured or passed to a job.
Pass the eligible dictionary itself by shared borrow and project its keys
inside the worker instead; eligibility includes the value type.

`K: KeyType` alone does not guarantee that a key can be duplicated. A legal
affine record key that supports explicit copying works without `@copy`. A key
with custom cleanup (`__del__`), even in a nested field or variant payload, is
rejected at compile time, even if the result would be empty.

The result is an independent `set[K]` that retains `out`'s provider for growth
and cleanup; neither input's provider is selected implicitly. Result storage, any scratch storage and any new allocations needed
to copy keys use that provider. Already shared leaves such as immutable strings
retain their existing backing. A finite-domain bitset needs just the result
owner allocation. If allocation fails, the operation releases partial output
and returns the `AllocError` without fallback. Both inputs remain unchanged on
success and failure.

### Copy with an output allocator

`Allocator.copy[T](self, value: &T) -> Result[T, AllocError]` borrows both
inputs. Use `out.copy(&value)?` to duplicate an existing value without moving
it. When the copy needs a new `Box`, list, dictionary or set, even inside a
record or active enum payload, `out` pays for the owner and its backing. These
owners keep that provider for growth and destruction after `out` is dropped.
Unlike `out.box(value)`, this does not move nested owners with their original
storage. Unlike builtin [`copy(value)`](../facilities/01-builtins/construction-copy.md#explicit-copying),
it chooses the destination explicitly.

Inline fields need no heap allocation of their own. Immutable strings can keep
the same backing; a nested `Shared` handle gains a reference to the same value,
not a copy of its contents. Selection does not migrate those shared leaves.
The walk is bounded by the existing value, not a producer; there is no
separate size parameter. If the provider refuses a request, the copy releases its partial
output and returns the `AllocError` without retrying through the source or
system allocator. The source stays usable on either return.

`T` must satisfy the builtin explicit-copy rules but need not implement
`CopyType`: a class with an owned list field can be copied without `@copy`,
but recursive types, generators, captured closures and records with custom
destruction cannot be duplicated. For a bare `Shared`, use `handle.share()`.

Selected copy additionally requires that `T` cannot carry a loan. For example,
a class with a `data: &[i64]` field is rejected: copying the field would copy
the view, not its backing. Wrapping a borrowed value does not remove its loan.
To copy the elements of a view into selected storage, use
[`out.copy_view(view)`](#copy-a-slice-view-into-a-list).
The ordinary worker borrow and transfer rules and the module's
[actor exclusion](#current-boundaries) still apply.

### Selected boxes and collection

| Signature | Ownership, allocation and errors |
| --- | --- |
| `Allocator.box[T](self, value: T) -> Result[Box[T], BoxError[T]]` | Borrows the allocator and moves `value` into one ordinary `Box[T]` allocation whose storage uses the selected allocator. Failure returns the unchanged value. |
| `Allocator.list[T](self, source: Generator[T]) -> Result[list[T], AllocError]` | Borrows the allocator and consumes `source`, building a new list with the selected allocator. Growth allocates as `append` does; no capacity is reserved from the source. |

`BoxError[T]` has one variant, `Allocation(T, AllocError)`. On failure it returns
the original value unchanged; nothing is moved into the box, and no fallback
allocator is tried.

A successful `Allocator.box` transfers the value into an ordinary concrete
`Box[T]`. Moves, borrows, `*box` extraction and destruction follow the
[boxes](../facilities/01-builtins/boxes.md) rules; the result is not a protocol
object or callable adaptation. The box keeps its allocator, so taking its content
with `*box` or dropping the box releases storage through that allocator after the
caller's handle is gone. Allocations already inside `T` keep their original
allocators. Borrowed values (`&x`) and values with hidden task or channel
ownership are rejected, as ordinary element rules require.

`Allocator.list` is ordinary `for` iteration: it creates an empty selected list,
as `empty_list` does, and appends each yielded element in order. Pass a generator
expression or generator call as the sole argument so `T` is inferred:
`owner.list(a for a in b)?`. Elements are ordinary elements, not flattened: a
generator of `Result[i64, AllocError]` produces `list[Result[i64, AllocError]]`.

The call consumes `source` on every return. On success the list owns every
yielded element. On failure, including one before the first resume, the
generator's captures, the current item not yet inserted and the partial list are
dropped exactly once, and the call returns `Err(AllocError)` with no resumable
generator. Loans held by the captures end when the call returns, so a borrowed
source can be used again afterwards.

The collector has no item limit of its own. The system root is unbounded, so a
source that never ends runs until allocation fails. An explicit provider may
refuse growth with `OutOfMemory`, which bounds the collection. Source termination
and allocations made while the generator produces elements remain the caller's
concern. When the element count is known, `list_with_capacity` reserves it
before appending.

### Custom providers

`Provider` requires public methods with these signatures (substitute the concrete
provider type for `Provider` in the receivers):

```plenty fragment
pub protocol Provider:
    def allocate(self: &mut Provider, request: &Layout) -> Result[ByteBlock, AllocError]:
        pass
    def release(self: &mut Provider, storage: ByteBlock) -> ():
        pass
```

`allocator[P: Provider](bootstrap: &Allocator, provider: P) -> Result[Allocator, RegistrationError[P]]`
borrows the explicit bootstrap and takes the provider by value. Registration
makes exactly **two allocations through that bootstrap**: a selected state box
for `P`, then the retained control allocation. There is no hidden system fallback.
Pre-existing allocations nested in `P` keep their original allocators; registration
does not migrate them.

`RegistrationError[P]` preserves ownership on failure:

- `Allocation(P, AllocError)` returns the original provider unchanged if either
  allocation fails, releasing any provisional storage without destroying `P`.
- `UnsupportedContext(P)` returns it unchanged when a native actor/arena context
  forbids registration, before allocating or transferring ownership. This is a
  runtime guard, not certification of arbitrary foreign provenance.

On success, handles and outstanding owners retain the provider and its bootstrap
storage until final cleanup. Provider callbacks are serialized. The compiler
certifies state, transitive callback effects and destructors for worker use even
when the program never spawns a worker; hidden task/channel ownership is rejected.
This does not relax ordinary element or borrow restrictions.

`allocate` receives the full backing request, including private metadata and
alignment padding, not just the user's payload size. It must return a block with
at least that extent and alignment; oversized blocks are accepted. Insufficient
extent or alignment traps before typed writes. When the backing is no longer
needed, `release` receives that **original full block with every byte zeroed**,
not a zero-length block.
The provider may cache it or drop it. Typed values have already been destroyed;
zeroing also hides padding and stale moved-owner representations.

Returned `AllocError` values remain recoverable without fallback. Traps in
allocation, release, transitive cleanup or final provider destruction are
**process-fatal**. Same-thread callback recursion traps rather than deadlocking;
cyclic dependencies between providers have no deadlock-freedom guarantee.
See the [custom-provider lesson](../../tutorial/04-collections/allocation.md#register-a-custom-provider)
for a minimal forwarding policy.

### Budgets and pools

Two providers written in Plenty cover the common policies. Each registers a
[custom provider](#custom-providers) through `parent` and returns its handle.

| Signature | Behavior |
| --- | --- |
| `budget(parent: &Allocator, max_bytes: NonNegative[i64]) -> Result[Allocator, AllocError]` | Forwards each request to `parent` and counts the bytes granted. A request that would take the count past `max_bytes` returns `OutOfMemory` without reaching `parent`. Releasing a block subtracts its extent. A limit of `0` refuses every request. |
| `pool(parent: &Allocator, max_bytes: NonNegative[i64], max_blocks: NonNegative[i64]) -> Result[Allocator, AllocError]` | Reserves a region of `max_bytes` (rounded down to a multiple of 16) and bookkeeping for `max_blocks` blocks from `parent`, then serves every request from them. It returns `OutOfMemory` when no suitable space or block remains, and never asks `parent` again. `max_bytes` above 2<sup>62</sup>, or `max_blocks` too large to count, returns `CapacityOverflow`. |

Construction allocates through `parent` and fails with its `AllocError`:
a budget makes the two [registration](#custom-providers) allocations; a pool
also reserves its region and two bookkeeping lists. Neither falls back to the
system allocator. Each handle retains `parent` until the last owner built
from it is dropped.

```plenty
import std.alloc as alloc
from std.alloc import CapacityError

def main() -> Result[(), AllocError | IoError]:
    root = alloc.system()
    slots = alloc.pool(&root, 16384, 32)?
    per_request = alloc.budget(&slots, 2048)?
    mut queue = per_request.fixed_list[str](4)?
    for name in ["ada", "bo", "cy", "di", "ed"]?:
        match queue.append(name):
            case Ok(_):
                pass
            case Err(CapacityError.Full(rejected)):
                print("full:", rejected)?
    print(queue)?
    print(per_request.fixed_list[i64](1000).is_err())?
    Ok(())
```
```output
full: ed
["ada", "bo", "cy", "di"]
True
```

**Budget counting.** A budget counts the full backing requests it grants,
including each block's private metadata and alignment padding, not payload
bytes. Every block from `Allocator.block` and every collection's storage
counts; storage selected elsewhere, such as an element built with an ordinary
constructor, does not. Growing a list asks for the new storage while the old
storage is still held, so both count until the copy finishes; a refused growth
leaves the count and the list unchanged. `share()` hands the same budget to
several owners. A budget whose parent is another budget enforces both limits:
the outer one also counts the inner one's registration and the metadata
added when the inner budget forwards a request. There is no query for the
bytes remaining, so a caller cannot tell the budget's refusal from its
parent's.

**Pool layout.** Blocks are carved from the end of the region and rounded up
to a size class: multiples of 16 bytes up to 256, then four classes per
doubling (320, 384, 448, 512, 640, ...). Rounding wastes at most 15 bytes
below 256 and at most a fifth of a larger block. A released block goes to the
free list of its class and is reused whole; a request takes a block of its own
class, carves a new one, or takes a free block of a larger class whole, in
that order. Every step does a bounded amount of work on storage reserved at
construction.

`ByteBlock` ranges cannot be rejoined, so the pool never splits or merges
free blocks. A region carved into small blocks cannot later serve a large
request, even when every block is free: size the region for the mix of
requests the program makes, or use one pool per size. Each of `max_blocks`
costs 88 bytes of bookkeeping, besides the region; an alignment gap left
while carving uses one too. `max_blocks` bounds the blocks ever carved, not
the blocks live at once, since released blocks are reused rather than
carved again.

A list or fixed list with capacity takes three blocks from its provider:
about 96 bytes and about 272 bytes of collection state, then its data. A
dictionary or fixed dictionary takes about five. Count these blocks when
choosing `max_blocks`: whatever its region size, a pool with 16 blocks holds
5 lists or 3 dictionaries.
Registering the pool takes about 2 KiB of state from `parent`, besides the
region and bookkeeping.

The region is aligned to 64 bytes. A request for a larger alignment always
returns `OutOfMemory`, even when a free block happens to lie on a suitable
address. A free block is reused only if its address meets the request's
alignment. Only the most recently released block of each class is examined,
so a request with a strict alignment can pass over an older, suitably
aligned block of its class and carve a new one instead. A pool receives back
only blocks it granted, because each block retains the provider that
allocated it.

**Threads and contexts.** Both handles can move to workers like any
`Allocator`. Provider callbacks are serialized, so a budget or pool shared by
several workers is a point of contention; give each worker its own, with a
shared parent if needed. Registering either inside an actor or arena context
traps, which compiled Plenty programs cannot reach: retained allocators and
actors are already rejected in the same program.

**Costs.** A pool reserves storage at startup and imposes a fixed memory
ceiling. Both providers add work to each request. In an optimized x86-64
Linux build, constructing a capacity-64 `FixedList[i64]`, appending and
reading one value, then dropping the list took about 1,516 instructions
with the system root, 6,546 with a budget and 8,598 with a pool.
These are whole-program user instruction counts divided by 100,000
iterations (`experiments/kernels/block-moves/blocks.plenty`).

The compiler moves the block and its raw storage through `Option` and
`Result` without walking their fields (issue #1083). Each list still makes
three provider requests. The pool keeps the link storage for each free
slot and overwrites it on reuse (issue #1087). Only the block itself moves
on and off the free list. The budget requests blocks
from its parent and releases them when they are returned. After running
the block destructor, the runtime skips the integer array because its
elements own nothing (issue #1088).

### Safe byte blocks

| Signature | Behavior |
| --- | --- |
| `Allocator.block(self, layout: &Layout) -> Result[ByteBlock, AllocError]` | Borrows both inputs and allocates exactly the requested zeroed byte range plus private metadata. Even zero size allocates. Metadata/layout overflow returns `CapacityOverflow`; unavailable storage returns `OutOfMemory`. |
| `ByteBlock.len(self) -> i64` | Returns the current range length; splitting changes it. |
| `ByteBlock.is_empty(self) -> bool` | Returns `len() == 0`. |
| `ByteBlock.alignment(self) -> i64` | Returns the actual start-address alignment of the block payload. A new block meets at least the requested alignment; splits may reduce it to one. |
| `ByteBlock.get(self, index: i64) -> u8` | Reads one byte. Index must satisfy `0 <= index < len()`, otherwise named trap. |
| `ByteBlock.set(self: &mut ByteBlock, index: i64, value: u8) -> ()` | Writes one byte. Index must satisfy `0 <= index < len()`, otherwise named trap. |
| `ByteBlock.split_off(self: &mut ByteBlock, at: i64) -> ByteBlock` | Leaves the first `at` bytes in `self` and returns the suffix without allocating or copying bytes. Requires `0 <= at <= len()`, otherwise traps. Both disjoint ranges retain the entire backing, even when empty. |

Invalid positions trap with the operation and argument, such as
`ByteBlock.get: index is outside 0..len()`. Alignment after a split describes
its new start address; splitting an aligned block at an odd offset yields
suffix alignment one.

The list constructors return `AllocError` when storage cannot be obtained.
Partial construction releases successful allocations through their selected
allocator. A failed growth leaves the existing list intact; a failed collection
drops its partial list as described in [selected boxes and collection](#selected-boxes-and-collection).
Element types must be heap-storable and must not hide task/channel ownership
behind erasure.

`Allocator` is affine: move it or explicitly call `share()`, rather than copying
it. Its representation is private. Lists retain the allocator through element
cleanup and storage release. The native system root uses explicit system
allocation rather than ambient actor/arena routing; it has no backing state to
free on final handle drop.

`ByteBlock` cannot be directly constructed, copied or cloned; its representation
is private. Shared read borrows remain supported. Moving or dropping one range
does not invalidate other ranges from the same backing. Only the final range
releases the backing through its retained provenance. `Layout` can be copied,
stored or discarded without allocation.

## Workers

Allocator handles and byte blocks may be moved to workers or shared through
checked borrows. Builtin boxes, lists, columnar lists, dictionaries and sets keep their ordinary
content-dependent worker and borrow rules. For example, a dictionary with
worker-local values cannot be moved to a worker just because its allocator can.
Selection neither adds an allocator type parameter nor permits concurrent mutation.
Byte blocks follow ordinary ownership and borrowing rules, allowing exclusive
write access only through `&mut` and shared read access through `&`.

```plenty
import std.alloc as alloc

def worker(owner: alloc.Allocator, input: i64) -> Result[i64, AllocError]:
    mut values = owner.empty_list[i64]()?
    values.append(input)?
    Ok(len(values))

def main() -> Result[(), AllocError | IoError | SpawnError[()]]:
    owner = alloc.system()
    with spawn(worker, owner.share(), 99).drop_job()? as task:
        print(task.join()?)?
    Ok(())
```
```output
1
```

## Current boundaries

There is no ambient selected allocator or fallback selection in this API.
Ordinary constructors keep their existing paths. Selecting an owner changes
where it obtains its backing, not where the surrounding code allocates. For
example, ordinary `copy(value)`, `view.to_set()`, bracket slices,
sorting scratch space and allocations made while producing elements or boxed
content are not redirected. `out.copy(&value)` selects only the copy itself;
it does not select storage for an expression that constructs `value`.

Fixed collection copies are limited. `copy(xs)?` keeps the capacity but takes its
storage from the system allocator, even for a list built with
`out.fixed_list`. A value holding a `FixedList`, such as a `list[FixedList[T]]`
or a class with a `FixedList` field, cannot be copied with `copy`: a
structural copy would size the new storage to the length. Copy its parts
explicitly. The same applies to `FixedSet`, `FixedDict` and `FixedBytes`.
Owned iteration, `for x in s`, is not available for a fixed set or dictionary;
iterate a borrow. A `FixedDict` has no two-argument `get(key, default)`.
Static collections do not provide set algebra, `keys_snapshot`,
`values_snapshot`, a `StaticDict.update`, or the `StaticBytes` methods
`write_float`, `write_float_spec`, `read_file` and `read_stdin`; see the
[fixed-capacity collections proposal](../../proposals/fixed-capacity.md).

The [growth protocols](#growth-protocols) leave out `reserve`, so a generic
function cannot ask for room before appending, and there is no protocol for
byte buffers.

`ByteBlock` is allocator backing, not a replacement for the general-purpose
[`Bytes`](bytes.md) transport buffer. There is no general typed-storage consumer,
byte-view API, reset arena or raw callback registration here.
A [budget](#budgets-and-pools) cannot report its remaining bytes, and a
[pool](#budgets-and-pools) cannot rejoin released blocks.

Retained allocator use cannot coexist with actor execution, abandonment or heap
operations anywhere in the same lowered program, including unrelated lowered
functions. Importing allocator and actor modules together can therefore be
rejected even without calls from `main`, including programs that only call the
pure `layout` factory. Private runtime binding entry points also reject ambient
actor/arena contexts before allocating or transferring ownership. Trusted separately compiled hosts
must keep retained owners out of actor/arena invocations; the binding checks do
not establish arbitrary foreign provenance or escaping lifetimes.

See [retained allocator storage](../toolchain/02-architecture/allocator-storage.md)
for native contracts and [allocation and traps](../language/08-errors/02-allocation-and-traps.md)
for recoverable allocation errors and callback traps.

## Acknowledgements

- [Zig](https://ziglang.org/documentation/master/#Allocator) inspired explicit
  allocator passing. No Zig code is included.
