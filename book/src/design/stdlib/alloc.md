# `std.alloc` — explicit retained allocators and safe byte blocks

`std.alloc` exposes an explicit system allocator and compiled custom providers.
It constructs ordinary `Box[T]`, `list[T]`, `dict[K, V]`, `set[T]`, `clist[T]` and packed [`Bytes`](bytes.md) owners.
Each retains the selected allocator for its own storage, so growth and cleanup
do not require the caller to keep the allocator handle. This is not comprehensive allocation control; see the
[remaining B13 scope](../../backlog.md#b13-explicit-allocator-implementation-sequence).

## Scoped selection

Use `with use(&provider):` to choose a default for fresh storage in a block
and its helpers. The initial default is the system allocator. Nested blocks
restore the previous choice on fallthrough, `return`, `?`, `break` and
`continue`. Neither manager accepts an `as` binding.

```plenty
import std.alloc as alloc

def build() -> Result[list[i64], AllocError]:
    [1, 2, 3]

def main() -> Result[(), AllocError | IoError]:
    with use(alloc.budget(&alloc.system(), 0)?):
        print(build().is_err())?
        with system():
            print(build().is_ok())?
        print(build().is_err())?
    Ok(())
```

```output
True
True
True
```

`with system():` temporarily selects system storage. `alloc.system()`
returns a system handle and `current()` shares the active handle.
Passing a newly created provider to `use` releases the scope's handle
at exit. A returned list keeps its own handle for growth and cleanup.
Its elements may each own storage from other providers. Ordinary drops
and custom destructors run as usual.

Synchronous calls, including callbacks, use the selection at the call.
A generator keeps the selection from creation. A spawned worker or
accepted pool job takes the selection at launch or submission.

Selection covers ordinary operations such as list literals, comprehensions
and text repetition. Explicit destination choices take precedence.
A budget limits requests made through that provider. It cannot cap all
memory used by a program. Some native operations and combinations with
custom storage, implicit method hooks or foreign declarations are
unsupported. See the [coverage notes](../../proposals/scoped-allocators/evidence.md#which-calls-actually-use-the-selected-provider).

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
| Return a separate value | Choose storage at the operation that creates the result. [Hex, Base64 and Base64url](encoding.md#choose-codec-storage), [Base32](encoding-codecs.md#base32), [MIME Base64](encoding-codecs.md#mime-line-wrapping), [PEM](encoding-codecs.md#pem) and [custom codecs](encoding-codecs.md#reusable-custom-encoding) accept `&out` first in their `_in` forms, including for text staging. |
| Parse or quote arguments | [Shell word storage](shlex.md#choose-storage) covers the returned list, owned strings and intermediate storage. |
| Read key-value records | [`get_in` and `next_in`](kv.md#choose-result-storage) select the returned value or both buffers of a scan entry. |
| Read SQLite data | Select [individual column results](sqlite.md#choose-result-storage) or use [`collect_in`](sqlite-rows.md) for a fresh list and supported row fields. |
| Process a URL | [Select URL storage](url.md#choose-storage) for component strings, query pairs, percent coding and rendering buffers. |
| Encode JSON | [Choose encoder storage](json.md#choose-encoder-storage) for pending bytes, nesting, numeric scratch and results. A writer controls its own storage. |
| Rank a counter | [`most_common_in` and `least_common_in`](collections.md#ranking-storage) use one allocator for the result and sorting workspace. A limit bounds both. |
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
list, `[1, 2]`. `FixedList` has no `sort_by_key`, `sort_stable_by_key` or `sort_by_cached_key`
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
| Dictionary `get(key, default: V) -> V` | Copies the stored value on a hit and returns the eagerly evaluated default on a miss. Requires a copyable value and never inserts. |
| Dictionary `into_keys(self) -> Result[list[K], AllocError]`, `into_values(self) -> Result[list[V], AllocError]` | As for `dict`: consumes the dictionary and returns a system-backed list. |
| `copy(s)?` | A new fixed collection of the same capacity from the system allocator, with copied entries. |

`FixedSet[T]` satisfies [`SetLike[T]`](#growth-protocols) with
`Error = CapacityError[T]`, and `FixedDict[K, V]` satisfies `DictLike[K, V]`
with `Error = CapacityError[(K, V)]`.

`for x in &s`, `for k in &d` and `for k, v in d.items()` iterate in insertion
order, and `print` shows the entries as a `set` or `dict` does; so do
`for k in r` and `for x in r` through a `&` or `&mut` reference binding `r`.
`for x in s` consumes a fixed set and yields owned members. `for k in d`
consumes a fixed dictionary and yields owned keys. Leaving the loop drops
unvisited entries and any remaining dictionary values.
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
| Dictionary `update(self: &mut, other: dict[K, V]) -> Result[(), CapacityError[dict[K, V]]]` | Replaces existing values in place and appends new keys in source order without allocating. If the new keys do not fit, returns the complete input in `Full` and leaves the destination untouched. |
| Dictionary `insert`, `get_or_insert`, `get(&key)`, `get_ref`, `get_mut`, `pop(&key)`, `clear`, `into_keys`, `into_values` | As for `FixedDict`. `into_keys` and `into_values` return system-backed lists, so they report `AllocError`. |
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

The protocols carry only growth and size. A concrete collection's
`reserve` can have a different error type from its insertion operation.
For example, a fixed list can reject an element with `CapacityError[T]`,
while reservation reports `CapacityError[()] | AllocError`. A generic function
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

### Shared rules for selected outputs

Every `Allocator` method below borrows `self` (`&Allocator`) and follows these
defaults unless its entry notes an exception:

- **Retention and independence:** Returned owners retain `out` for growth and
  release after the source and allocator handle drop. Empty owners still
  allocate their backing object. Ordinary builtin methods and bracket slices
  always use the system allocator regardless of the input's provider.
- **Inline text threshold:** Text-producing methods store up to **7 UTF-8
  bytes** (including empty text) inline without calling `out`. Longer results
  request one independent block from `out` (even when unchanged or copying a
  single element) with no scratch buffer unless noted.
- **Slice bounds (`start`, `stop`, `step`):** Bounds follow ordinary bracket
  slicing (`Unset.Unset` omits a bound, negative bounds count from the end and
  clamp, stop is exclusive). For a negative step, an omitted stop runs past
  index `0`, whereas `stop=-1` names the last element. `step: NonZero[i64]`
  accepts nonzero literals directly or `NonZero.try_from(k)?`.
- **Errors and rollback:** Unrepresentable lengths return
  `AllocError.CapacityOverflow`; provider refusal returns the provider's
  `AllocError` with no system fallback, releasing partial output and leaving
  inputs unchanged.
- **Checked serialization and worker waits:** When a program emits selected
  `clist`, `Bytes`, or `str` producers alongside a compiled custom provider,
  [checked serialization](serial.md) cannot bound provider callback stack use
  for operations that may grow or release those types (and rejects programs
  whose rejection path cannot be bounded), and
  [worker join/pool checks](../facilities/03-concurrency/channels.md#which-workers-can-wait)
  include mutex types held by compiled provider state. Shared read-only borrows
  (such as reading a length or scalar field) do not call the provider.

### Selected copies, slices and sorting

#### Consume dictionary values

`out.into_values(source) -> Result[list[V], AllocError]` consumes an owned
dictionary, reserving the result list in `out` before transferring values in
insertion order. Only the outer list uses `out`; values keep their backing. On
refusal the dictionary drops all keys and values; on success only the keys drop.

#### Select stable-sort workspace

`workspace.sort_stable_by_key(&mut rows, key, descending=False)` sorts a list
or `&mut [T]` view in place. Ordered input allocates nothing; otherwise one
temporary merge block is requested from `workspace` before moving rows and
released before return. A fallible `key` returning `Result[K, E]` adds `E` to
the error type and may fail after some rows have moved. Neither the row owner
nor allocations inside `key` change policy.

`workspace.sort_by_cached_key(&mut rows, key, descending=False)` reserves
one key/index pair per element in `workspace` before calling the key, even
for ordered input. Keys run in input order, once per row until the first
error. Any failure leaves rows in their original positions. The cache drops
before return. Allocations inside the key follow its own policy.

#### Copy a list slice with an output allocator

`Allocator.slice[T](self, source: &[T], start: i64 | Unset = Unset.Unset, stop: i64 | Unset = Unset.Unset, step: NonZero[i64] = 1) -> Result[list[T], AllocError]`
copies the selected elements into a list backed by `out`. Bounds are relative
to the source view. For example, `out.slice(&xs[2:5], 1)?` copies the last two
elements of that three-element view. `T` must
be loan-free and support explicit copying (no recursive owned types or custom
destructors; `@copy` is not required). Newly copied boxes and collections use
`out`; immutable text and `Shared` handles keep their existing backing. Use
`&xs[a:b]` to borrow without allocating, or `temporary.slice(a, b)` to transfer
affine elements without copying.

#### Copy a columnar list slice

`Allocator.slice_clist[T](self, source: &clist[T], start: i64 | Unset = Unset.Unset, stop: i64 | Unset = Unset.Unset, step: NonZero[i64] = 1) -> Result[clist[T], AllocError]`
copies selected rows column by column into a single selected block without
running initializers or materializing row objects. Requires access to every
field of the [primitive row class](../facilities/01-builtins/clists.md); `@copy`
is not required.

#### Copy a slice view into a list

- `Allocator.copy_view[T](self, source: &[T]) -> Result[list[T], AllocError]`
  copies every element of a slice view in order (a `&[u8]` produces `list[u8]`,
  not `Bytes`). Elements follow [`out.copy`](#copy-with-an-output-allocator) and
  reject bare `Shared[T]` elements.
- `Allocator.share_view[T](self, source: &[Shared[T]]) -> Result[list[Shared[T]], AllocError]`
  builds a selected list sharing each existing `Shared[T]` payload without
  moving or copying payloads.

#### Copy with an output allocator

`Allocator.copy[T](self, value: &T) -> Result[T, AllocError]` duplicates
`value` without moving it, using `out` for every newly copied `Box`, list,
dictionary or set (including inside records and active enum payloads). Inline
fields allocate nothing; immutable strings and nested `Shared` handles keep
their existing backing. `T` must be loan-free and satisfy explicit-copy rules
(no recursive types, generators, captured closures, bare `Shared`, or custom
destructors; `@copy` is not required). To copy elements of a view, use
[`copy_view`](#copy-a-slice-view-into-a-list).

### Selected byte operations

All methods below read `&[u8]` views without UTF-8 validation (preserving NUL
and high bytes) and return `Result[Bytes, AllocError]` (or
`Result[list[Bytes], AllocError]` for splits) backed by `out`.

#### Copy a byte slice into packed storage

`Allocator.slice_bytes(self, source: &[u8], start: i64 | Unset = Unset.Unset, stop: i64 | Unset = Unset.Unset, step: NonZero[i64] = 1) -> Result[Bytes, AllocError]`
copies the selected range (relative to **the view**) directly into packed
`Bytes` without an intermediate list. Unlike `buf.slice(a, b)?`, bounds clamp
and `step` is supported.

#### Change ASCII case or strip byte edges

| Method | Behavior |
| --- | --- |
| `lower_bytes(source)`, `upper_bytes(source)` | Map ASCII `A`–`Z` / `a`–`z` into independent packed `Bytes` |
| `strip_bytes(source, set)`, `lstrip_bytes(source, set)`, `rstrip_bytes(source, set)` | Trim ASCII whitespace (when `set` is omitted) or individual bytes in `set` from both/left/right ends |
| `replace_bytes(source, old, replacement)` | Nonoverlapping literal replacement; empty `old` inserts at every boundary; checks capacity as output grows |
| `join_bytes(separator, parts)` | Joins a list of elements borrowable as `&[u8]` (not `str`), checking total length before allocating |

#### Split byte views into fields

- `split_bytes(source, separator)` matches `separator` left-to-right without
  overlap, keeping empty fields (empty input gives one empty `Bytes`; empty
  separator traps before allocating).
- `split_whitespace_bytes(source)` skips runs of ASCII whitespace (empty or
  all-whitespace input gives an empty list).

Both the outer list and every `Bytes` field (including empty ones) retain `out`.

### Selected text operations

All text methods below take `&strview` inputs (except `decode_text*` taking
`&[u8]`, `join_text` taking `&[str]`, and `join_text_stream` consuming
`Generator[str]`) and return `Result[str, AllocError]` unless noted.

| Method | Behavior |
| --- | --- |
| `concat_text(left, right)` | Concatenates two views directly into inline or selected storage |
| `repeat_text(source, count)` | Repeats `source` `count` times (nonpositive count or empty input yields `""`; checks total length before allocating) |
| `replace_text(source, old, new)` | Nonoverlapping literal replacement (empty `old` inserts at every scalar boundary; sizes before allocating) |
| `strip_text(source)`, `lstrip_text`, `rstrip_text` | Trims Unicode `White_Space` from both/left/right ends |
| `removeprefix_text(source, prefix)`, `removesuffix_text` | Removes at most one exact prefix or suffix |
| `lower_text(source)`, `upper_text(source)` | Per-scalar Unicode case mapping (inline threshold applies to mapped UTF-8 length) |
| `quote_text(source)` | Double-quoted `str.repr` spelling (never invokes user `debug` methods) |
| `join_text(separator, parts: &[str])` | Measures borrowed pieces and writes directly without scratch |
| `join_text_stream(separator, source: Generator[str])` | Uses a selected scratch buffer (both scratch and final text can be live during finalization); refusal drops scratch, current item and generator |
| `split_text(source)` / `split_text(source, separator)` -> `Result[list[str], AllocError]` | Without `separator`: splits on Unicode `White_Space`, omitting empty fields. With `separator`: literal split keeping empty fields (empty literal is a compile error; computed empty separator traps before allocating). Both list and non-inline fields use `out` |
| `decode_text(source: &[u8]) -> Result[str, BytesError]` | Validates UTF-8 before allocating (`BytesError.InvalidUtf8` / `BytesError.Allocation`) |
| `decode_text_lossy(source: &[u8])` | Replaces each maximal malformed UTF-8 subpart with U+FFFD, measuring before writing without scratch |

#### Split text into lines

`splitlines_text(source, keepends=False) -> Result[list[str], AllocError]`
uses the same [line boundaries as `.splitlines()`](../facilities/01-builtins/text-splitting.md#lines)
(CRLF counts once; a final terminator adds no extra line; `keepends=True`
retains each terminator). Both the list and every line longer than 7 UTF-8
bytes use `out`.

#### Copy a text slice with an output allocator

`Allocator.slice_text(self, source: &strview, start: i64 | Unset = Unset.Unset, stop: i64 | Unset = Unset.Unset, step: NonZero[i64] = 1) -> Result[str, AllocError]`
copies a range counted in **Unicode scalars within the input view** (not UTF-8
bytes or grapheme clusters) directly into inline or selected storage with no
temporary index buffer.

### Dictionaries and sets

| Signature | Result on success |
| --- | --- |
| `Allocator.empty_dict[K: KeyType, V](self) -> Result[dict[K, V], AllocError]` | Empty dictionary with no reserved entries |
| `Allocator.dict_with_capacity[K: KeyType, V](self, capacity: i64) -> Result[dict[K, V], AllocError]` | Empty dictionary with room for at least `capacity` entries |
| `Allocator.empty_set[T: KeyType](self) -> Result[set[T], AllocError]` | Empty set with no reserved entries |
| `Allocator.set_with_capacity[T: KeyType](self, capacity: i64) -> Result[set[T], AllocError]` | Empty hash-backed set with room for at least `capacity` members, or a bitset covering its whole domain |

Capacity counts entries (zero is valid; negative or unrepresentable returns
`CapacityOverflow`). Hash-backed owners route object, rows, order links and
buckets through `out` across growth and rehash; [finite-domain bitsets](../facilities/01-builtins/sets.md#small-enum-bitsets)
allocate once with room for every member. Ordinary [collection rules](../facilities/01-builtins/collections.md)
(`KeyType`, heap-storable values) apply; selecting a table does not select
storage for nested values.

### Copy dictionary keys into a set

`Allocator.to_set[K: KeyType](self, view: KeyView[K]) -> Result[set[K], AllocError]`
materializes a dictionary's keys into a selected set without copying values.
Pass a named key view as `out.to_set(view)` (not `&view`) or `out.to_set(d.keys())`.
Keys must support explicit copying (no custom destructors; `@copy` not
required); immutable text in keys may keep its backing. Only this trusted
method declares a `KeyView` parameter: user functions and workers borrow the
dictionary itself (value types still participate in worker eligibility).

### Set algebra with an output allocator

| Signature | Members of the result |
| --- | --- |
| `Allocator.union[K: KeyType](self, left: &set[K], right: &set[K]) -> Result[set[K], AllocError]` | In either set |
| `Allocator.intersection[K: KeyType](self, left: &set[K], right: &set[K]) -> Result[set[K], AllocError]` | In both sets |
| `Allocator.difference[K: KeyType](self, left: &set[K], right: &set[K]) -> Result[set[K], AllocError]` | In `left` but not `right` |
| `Allocator.symmetric_difference[K: KeyType](self, left: &set[K], right: &set[K]) -> Result[set[K], AllocError]` | In exactly one set |

Direct calls accept a `&set[K]` or a dictionary `KeyView[K]` (`d.keys()`, or a
named `names = d.keys()` without `&`) in either position without materializing
the view as an input set; both operands must share the same `K`, while
dictionary value types may differ or be noncopyable. As a direct-call rule,
function values keep the `&set[K]` signatures, and key views cannot be stored,
returned, or sent to workers (borrow the dictionary inside the worker instead).
Only keys belonging in the result are copied (affine keys allowed; custom
destructors rejected at compile time).

### Selected boxes and collection

| Signature | Ownership, allocation and errors |
| --- | --- |
| `Allocator.box[T](self, value: T) -> Result[Box[T], BoxError[T]]` | Moves `value` into a concrete `Box[T]` backed by `out`; `BoxError.Allocation(value, error)` returns `value` unchanged on refusal |
| `Allocator.list[T](self, source: Generator[T]) -> Result[list[T], AllocError]` | Consumes `source` via ordinary `for`/`append` into a selected list (no capacity pre-reservation; elements are not flattened) |

- **`Allocator.box`:** Returns an ordinary concrete [`Box[T]`](../facilities/01-builtins/boxes.md)
  (not a protocol or callable object). Allocations already inside `T` keep
  their original allocators; borrowed values and hidden task/channel ownership
  are rejected.
- **`Allocator.list`:** Consumes `source` on every return (dropping captures,
  the uninserted item and partial list once on refusal so borrowed captures end
  their loans). Imposes no item cap of its own: bound the source or pass a
  budgeted allocator, or use `list_with_capacity` when the count is known.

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

A minimal forwarding provider delegates backing blocks to another allocator
handle (use the system handle directly unless adding a real policy):

```plenty
import std.alloc as alloc

pub class Forwarding:
    backing: alloc.Allocator

    pub def allocate(self: &mut Forwarding, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        self.backing.block(request)

    pub def release(self: &mut Forwarding, storage: alloc.ByteBlock) -> ():
        drop(storage)

def main() -> Result[(), alloc.RegistrationError[Forwarding] | AllocError | IoError]:
    bootstrap = alloc.system()
    backing = alloc.system()
    owner = alloc.allocator(&bootstrap, Forwarding(backing))?
    mut values = owner.list_with_capacity[i64](2)?
    drop(bootstrap)
    drop(owner)
    values.append(21)?
    values.append(42)?
    print(values)?
    Ok(())
```
```output
[21, 42]
```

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

**Costs.** Both providers add per-request callback overhead compared to the
system root, because every collection construction makes multiple provider
requests (three for a list, about five for a dictionary).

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

`Allocator` and `ByteBlock` are affine with private representations (use
`Allocator.share()` to clone a handle; `Layout` is copyable). Moving or
dropping one split `ByteBlock` does not invalidate sibling ranges; only the
final range releases the backing through its retained provider.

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
Static sets and dictionaries require a borrow for iteration. Static
collections do not provide set algebra, `keys_snapshot`, `values_snapshot`,
two-argument `StaticDict.get`, or the `StaticBytes` methods
`write_float`, `write_float_spec`, `read_file` and `read_stdin`; see the
[fixed-capacity collections proposal](https://github.com/plentylang/completed-proposals/blob/main/fixed-capacity.md).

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
