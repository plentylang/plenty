# Handle allocation failures

Collection construction returns `Result[collection, AllocError]`. Use `?` to
propagate a failure, or `match` to recover:

```plenty
def answers() -> Result[list[i64], AllocError]:
    mut values = list[i64].with_capacity(2)?
    values.append(21)?
    values.append(42)?
    Ok(values)

def main() -> Result[(), IoError]:
    match answers():
        case Ok(values):
            print(values)?
        case Err(AllocError.OutOfMemory):
            print("not enough memory")?
        case Err(AllocError.CapacityOverflow):
            print("requested capacity is too large")?
    Ok(())
```

```output
[21, 42]
```

`list[i64].with_capacity(2)?` constructs an empty list with room for at least
two elements. Appending those elements needs no further list storage allocation.
Use `list[i64]()` when you do not know the capacity ahead of time.
`dict[str, i64]()` and `set[str]()`
construct the other collection kinds. Displays such as `[21, 42]` return the
same kind of allocation result; extract their collection with `?` too.
List displays reserve their full element count automatically. Both mutable and
immutable list bindings benefit. Element expressions may still allocate.

For an existing mutable collection, `values.reserve(n)?` reserves room for
`n` **additional** elements beyond its current length. Existing contents remain
unchanged if reservation fails.

Growth also returns a result: `append` for lists, `insert` for dictionaries,
and `add` for sets. When growth fails, these operations keep the existing
contents and drop owned arguments. [List insertion](lists.md) checks the
position before growth and gives the value back if the position is invalid.

`AllocError` has two payload-free variants. `OutOfMemory` means the
allocator rejected a request. `CapacityOverflow` means its size cannot be
represented. Neither variant needs allocation.

## Select collection storage explicitly

With [`std.alloc`](../../design/stdlib/alloc.md), you can choose a system or
custom allocator when you construct a collection. The collection keeps that
allocator for growth and cleanup, even after the handle is dropped:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    owner = alloc.system()
    mut values = owner.list_with_capacity[i64](2)?
    drop(owner)
    values.append(21)?
    values.append(42)?
    print(values)?
    Ok(())
```
```output
[21, 42]
```

The same choice is available for dictionaries and sets. Here the dictionary
reserves space for two scores. The set of absent players starts empty and
obtains its hash storage on demand:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    owner = alloc.system()
    mut scores = owner.dict_with_capacity[str, i64](2)?
    mut absent = owner.empty_set[str]()?
    drop(owner)
    scores.insert("Ada", 21)?
    scores.insert("Lin", 42)?
    absent.add("Jo")?
    print(scores["Lin"], "Jo" in absent)?
    Ok(())
```
```output
42 True
```

Use `empty_dict` if the number of keys is unknown, or `set_with_capacity` to
reserve for a known number of members. These constructors select the table's
storage, not the storage used to build a string key. See the
[dictionary and set allocation contract](../../design/stdlib/alloc.md#dictionaries-and-sets)
for capacity errors and the fixed-size bitset case.

## Choose storage for a set result

Suppose a guest list maps each invitee to their party size. To find invitees
who haven't replied, compare the dictionary's keys with the set of replies.
Call `difference` on the allocator that should pay for the result:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    invited = {"Ada": 2, "Lin": 1}?
    replied = {"Lin"}?
    out = alloc.system()
    pending = out.difference(invited.keys(), &replied)?
    print("Ada" in pending, "Lin" in pending)?
    print(len(invited), len(replied))?
    Ok(())
```
```output
True False
2 1
```

`invited.keys()` borrows the names in place. There's no intermediate set of
invitees, and the party sizes are never copied. Both inputs stay unchanged
even if allocation fails. The same form works for `union`, `intersection` and
`symmetric_difference`. See
[set algebra with an output allocator](../../design/stdlib/alloc.md#set-algebra-with-an-output-allocator)
for key-copy requirements.

## Keep the player names without copying the scores

If all you need is a membership check now, use `name in scores` without
allocating. To keep the names after the scores change, borrow the dictionary
and let the caller choose storage for an independent set:

```plenty
import std.alloc as alloc

def player_names(scores: &dict[str, i64], out: &alloc.Allocator) -> Result[set[str], AllocError]:
    out.to_set(scores.keys())

def main() -> Result[(), AllocError | IoError]:
    mut scores = {"Ada": 21, "Lin": 42}?
    out = alloc.system()
    names = player_names(&scores, &out)?
    scores.clear()
    print("Ada" in names, len(names), len(scores))?
    Ok(())
```
```output
True 2 0
```

Only the keys are copied, so this also works when the scores are replaced by
values that cannot be copied. If you already have `view = scores.keys()`, use
`out.to_set(view)?`. A failure leaves `scores` unchanged. See the
[key conversion contract](../../design/stdlib/alloc.md#copy-dictionary-keys-into-a-set).

## Copy a value into selected storage

Suppose you need a working copy of a score sheet. Call `copy` on the allocator
that should pay for it. The sheet itself is a record; its list needs new storage
so edits to the copy leave the original alone:

```plenty
import std.alloc as alloc

class Sheet:
    scores: list[i64]

def main() -> Result[(), AllocError | IoError]:
    original = Sheet([21, 42]?)
    out = alloc.system()
    mut working = out.copy(&original)?
    drop(out)
    working.scores.append(63)?
    print(original.scores)?
    print(working.scores)?
    Ok(())
```
```output
[21, 42]
[21, 42, 63]
```

If allocation fails, `?` propagates the error; the call itself does not consume
`original` even then. Text and nested `Shared` handles keep their existing
backing. See [copy with an output allocator](../../design/stdlib/alloc.md#copy-with-an-output-allocator)
for which values can be copied.

## Copy selected list elements

To keep a reversed score list in storage chosen by the caller, use `out.slice`.
It borrows the scores; the result can outlive them:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    scores = [70, 85, 90]?
    out = alloc.system()
    reversed_scores = out.slice(&scores, step=-1)?
    print(out.slice(&scores, stop=-1, step=-1)?)?
    drop(scores)
    print(reversed_scores)?
    Ok(())
```
```output
[]
[90, 85, 70]
```

Both calls start at the last score. With `stop=-1`, that same score is the
exclusive stop, so nothing is copied. Omitting `stop` lets the reverse walk
include the first score. If you just need to read adjacent scores in place,
borrow `&scores[a:b]` instead. See the [list slice allocation contract](../../design/stdlib/alloc.md#copy-a-list-slice-with-an-output-allocator).

## Keep scores from a borrowed view

A helper that saves a run of scores doesn't need the whole list or the
caller's indices. Take a view of just those scores and use `copy_view` to
keep them in storage the caller chooses:

```plenty
import std.alloc as alloc

def save_scores(out: &alloc.Allocator, scores: &[i64]) -> Result[list[i64], AllocError]:
    out.copy_view(scores)

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    mut scores = [70, 85, 90, 75]?
    saved = save_scores(&out, &scores[1:3])?
    scores[1] = 100
    print(saved, scores)?
    Ok(())
```
```output
[85, 90] [70, 100, 90, 75]
```

When the elements are `Shared` handles, use `out.share_view` instead. The new list can outlive its source without copying the shared values:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    handles = [Shared(12)?, Shared(34)?]?
    saved = alloc.system().share_view(&handles[1:])?
    drop(handles)
    print(len(&saved))?
    Ok(())
```

```output
1
```

`&scores[1:3]` borrows without allocating. Only `copy_view` makes a new list,
so the saved scores stay the same when the caller updates the original. For a
helper that just reads the scores, use the view directly and skip the copy.
See [copy a slice view into a list](../../design/stdlib/alloc.md#copy-a-slice-view-into-a-list).

## Move rows into selected storage

Use `destination.extend(source)?` to transfer **all** rows. To keep only a
range of an owned list, reserve the result and consume the source. Here the
range is the first two rows. Neither loop iteration nor append copies an
inner list; rows outside the range are dropped.

```plenty
import std.alloc as alloc
import std.math as math

def first_two(out: &alloc.Allocator, rows: list[list[i64]]) -> Result[list[list[i64]], AllocError]:
    mut kept = out.list_with_capacity[list[i64]](math.min(2, len(rows)))?
    for i, row in enumerate(rows):
        if i < 2:
            kept.append(row)?
    Ok(kept)

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    kept = first_two(&out, [[1]?, [2]?, [3]?]?)?
    print(kept)?
    Ok(())
```
```output
[[1], [2]]
```

## Move dictionary keys into selected storage

Iterating an owned dictionary yields its keys in insertion order. Reserve before
the loop so a failure drops the intact input. Use `for key in rows`, not
`rows.keys()`: the latter borrows the keys rather than transferring them.

```plenty
import std.alloc as alloc

def labels(out: &alloc.Allocator, rows: dict[str, i64]) -> Result[list[str], AllocError]:
    mut result = out.list_with_capacity[str](len(rows))?
    for key in rows:
        result.append(key)?
    Ok(result)

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    print(labels(&out, {"west": 2, "east": 1}?)?)?
    Ok(())
```
```output
["west", "east"]
```

For values, use [`out.into_values(rows)?`](#keep-dictionary-values-in-insertion-order) to transfer directly into a selected list. The ordinary `rows.into_values()?` builds a system-backed list.

## Select stable-sort workspace

To keep equal-key rows in input order, lend the rows and select only the
temporary merge storage. The list keeps its original allocator.

```plenty
import std.alloc as alloc

def group(row: &(i64, str)) -> i64:
    row[0]

def main() -> Result[(), AllocError | IoError]:
    mut rows = [(2, "first"), (1, "low"), (2, "last")]?
    alloc.system().sort_stable_by_key(&mut rows, group)?
    print(rows)?
    Ok(())
```

```output
[(1, "low"), (2, "first"), (2, "last")]
```

## Keep dictionary values in insertion order

Use `out.into_values(rows)` when you need the values but not their keys.
Only the new outer list uses `out`; the inner lists move without copying.

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    rows = {"west": [2]?, "east": [1]?}?
    out = alloc.system()
    print(out.into_values(rows)?)?
    Ok(())
```
```output
[[2], [1]]
```

## Assemble a message in a reusable buffer

Choose storage at construction. For an ordinary buffer, use
`std.bytes.with_capacity(0)?` instead; the message-building code stays the same.

```plenty
import std.alloc as alloc
import std.encoding as encoding
from std.bytes import BytesError

def main() -> Result[(), AllocError | encoding.EncodingError | BytesError | IoError]:
    out = alloc.system()
    mut message = out.bytes_with_capacity(0)?
    message.extend(b"H:")?
    encoding.append_base64(&mut message, b"hi")?
    print(message.to_text()?)?
    Ok(())
```
```output
H:aGk=
```

Zero means no initial capacity, not a size limit. A failed Base64 append
leaves the header intact; it never emits a partial suffix.

To append decoded bytes after a header, leave the buffer alone. To start
another message, clear it first: the length becomes zero but capacity stays.

```plenty
import std.bytes
import std.encoding as encoding

def main() -> Result[(), AllocError | encoding.EncodingError | std.bytes.BytesError | IoError]:
    mut message = std.bytes.with_capacity(7)?
    message.extend(b"H:")?
    encoding.base64_decode_append(b"aGVsbG8=", &mut message)?
    print(message.to_text()?)?
    message.clear()
    encoding.base64_decode_append(b"aGk=", &mut message)?
    print(message.to_text()?)?
    Ok(())
```
```output
H:hello
hi
```

## Keep part of a byte frame

Suppose a frame wraps its payload in brackets. To save the payload in reverse
order, lend just the interior to `slice_bytes`. The result is a packed buffer
you can grow, not a list of numbers:

```plenty
import std.alloc as alloc
import std.bytes as binary

def main() -> Result[(), AllocError | IoError]:
    frame = binary.from_bytes(b"[abc]")?
    out = alloc.system()
    mut payload = out.slice_bytes(&frame[1:4], step=-1)?
    drop(frame)
    drop(out)
    payload.push(33u8)?
    print(payload)?
    Ok(())
```
```output
b"cba!"
```

The reverse step starts at the last byte of the **view**, `c`. The saved
payload no longer borrows the frame, and `push` uses its retained provider.
Use [`copy_view`](../../design/stdlib/alloc.md#copy-a-slice-view-into-a-list)
instead when you want all the viewed bytes in a `list[u8]`.

## Normalize a padded byte label

A binary field may contain bytes that aren't valid text. To save a label with
its padding removed and its ASCII letters in lower case, select storage for
both copies:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    label = out.strip_bytes(b"\x00\xffID \x00", b"\x00 ")?
    saved = out.lower_bytes(&label)?
    print(saved)?
    Ok(())
```
```output
b"\xffid"
```

The trim set removes NUL or space at either edge, in any order. The byte
`0xff` is neither padding nor an ASCII letter, so it survives both copies.
See [case and strip copies](../../design/stdlib/alloc.md#change-ascii-case-or-strip-byte-edges).

## Replace bytes in a frame

Rewrite a binary delimiter without decoding the payload as text.

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    print(out.replace_bytes(b"\xff::end", b"::", b"/")?)?
    Ok(())
```
```output
b"\xff/end"
```

## Join byte fields

When a protocol requires a different delimiter, join the borrowed fields directly into a selected byte buffer.

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    parts = out.split_bytes(b"\xff::end", b"::")?
    print(out.join_bytes(b"/", &parts)?)?
    Ok(())
```
```output
b"\xff/end"
```

## Keep fields from a byte frame

If an empty field marks a missing value, split on an explicit separator.
For a command whose arguments are separated by runs of ASCII whitespace, use
`split_whitespace_bytes` instead. Neither operation requires valid UTF-8:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    fields = out.split_bytes(b"name||\xff", b"|")?
    words = out.split_whitespace_bytes(b" GET\t\xff\r\n")?
    print(len(&fields), fields[1], fields[2])?
    print(len(&words), words[0], words[1])?
    Ok(())
```
```output
3 b"" b"\xff"
2 b"GET" b"\xff"
```

The [list and its fields](../../design/stdlib/alloc.md#split-byte-views-into-fields)
are independent owners. If you take the empty field out and push bytes into
it later, it still uses `out`.

## Keep text from a borrowed label

To keep a piece after the label changes, copy it into a `str`. Use
`out.slice_text` when the caller supplies the allocator. Here the view
excludes the brackets, and the step reverses whole Unicode scalars, not
individual UTF-8 bytes:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    mut label = "[a界🙂é]"
    saved = out.slice_text(&label[1:-1], step=-1)?
    label = "[new]"
    print(saved, label)?
    Ok(())
```
```output
é🙂界a [new]
```

If you only need to read the piece while the label stays in place, use
`&label[1:-1]` by itself. That lends the UTF-8 bytes and never allocates.

## Build a label from two text views

Use `concat_text` to choose where a combined label lives without first making an owned copy of each part.

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    route = "/reports"
    label = out.concat_text("Daily ", &route[1:])?
    print(label)?
    Ok(())
```

```output
Daily reports
```

For a borrowed list range, join its elements directly rather than repeatedly concatenating a growing string:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    parts = ["root", "reports", "daily"]?
    path = alloc.system().join_text("/", &parts[1:])?
    print(path)?
    Ok(())
```

```output
reports/daily
```

If the names arrive one at a time, pass the generator itself. The join consumes it and uses the same allocator for temporary bytes and the final path.

```plenty
import std.alloc as alloc

def names() -> Generator[str]:
    yield "reports"
    yield "daily"

def main() -> Result[(), AllocError | IoError]:
    print(alloc.system().join_text_stream("/", names())?)?
    Ok(())
```

```output
reports/daily
```

## Repeat a text pattern

To make a divider, repeat the pattern directly into the chosen storage rather than building a list of pieces to join:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    print(alloc.system().repeat_text("─", 4)?)?
    Ok(())
```

```output
────
```

## Replace a literal in a label

Choose the allocator for the edited label without changing the original:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    label = "reports/daily"
    print(alloc.system().replace_text(label, "/", " · ")?)?
    Ok(())
```

```output
reports · daily
```

To keep a cleaned label, borrow the original and choose storage for the trimmed text:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    label = "  daily report  "
    print(alloc.system().strip_text(label)?)?
    Ok(())
```

```output
daily report
```

To drop a literal suffix rather than whitespace, pass the exact spelling. Only the last copy is removed:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    print(alloc.system().removesuffix_text("notes.bak.bak", ".bak")?)?
    Ok(())
```

```output
notes.bak
```

## Choose storage for an uppercase label

A Unicode letter can map to more than one output letter. The allocator is charged for the result, not the input length:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    label = "die Straße"
    print(alloc.system().upper_text(label)?)?
    Ok(())
```

```output
DIE STRASSE
```

## Decode one field of a binary frame

Pass just the UTF-8 field, not the binary header or trailer. The decoded text
does not borrow the frame.

```plenty
import std.alloc as alloc
from std.bytes import BytesError

def main() -> Result[(), BytesError | IoError]:
    frame = b"\xffcaf\xc3\xa9 noir\xfe"
    name = alloc.system().decode_text(&frame[1:-1])?
    print(name)?
    Ok(())
```
```output
café noir
```

For a display label, you may prefer to keep readable bytes rather than reject
the whole field. Use lossy decoding only when replacing malformed input is
acceptable:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    frame = b"[port \xe2\x82]"
    print(alloc.system().decode_text_lossy(&frame[1:-1])?)?
    Ok(())
```
```output
port �
```

## Keep the UTF-8 bytes of a text field

Borrow the text’s bytes before copying them. Converting to an ordinary
`Bytes` first would allocate an unnecessary intermediate buffer.

```plenty
import std.alloc as alloc

def save(out: &alloc.Allocator, field: &strview) -> Result[i64, AllocError]:
    data = out.slice_bytes(field.as_bytes())?
    Ok(data.len())

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    print(save(&out, "café")?)?
    Ok(())
```

```output
5
```

## Quote a text field

Use `quote_text` to keep embedded newlines and quotes visible in plain text:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    print(out.quote_text("first\nsecond")?)?
    Ok(())
```

```output
"first\nsecond"
```

## Keep delimited fields

Use `split_text` when the caller supplies storage for both the list and its text. Omit the separator to read words across runs of whitespace. Pass a separator when empty fields have positions you need to keep:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    words = out.split_text("  name\t status  ")?
    print(len(&words), words[1])?
    fields = out.split_text("name||status", "|")?
    print(len(&fields), fields[1].byte_len(), fields[2])?
    Ok(())
```

```output
2 status
3 0 status
```

## Keep a sample of columnar rows

Use `slice_clist` to save every other reading in the caller's allocator. The
saved readings have their own columns, so you can clear the original rows:

```plenty
import std.alloc as alloc

class Reading:
    sequence: i64
    level: f64

def main() -> Result[(), AppendError[Reading] | AllocError | IoError]:
    mut readings = clist[Reading]()
    readings.append(Reading(10, 1.5))?
    readings.append(Reading(11, 2.0))?
    readings.append(Reading(12, 2.5))?
    out = alloc.system()
    sample = out.slice_clist(&readings, step=2)?
    readings.clear()
    print(sample[0].sequence, sample[1].level)?
    Ok(())
```
```output
10 2.5
```

For the same rows in ordinary storage, write `readings[::2]?` instead.

## Reuse a buffer across database rows

When processing one photo at a time, choose storage once. Clearing the buffer
keeps its capacity; [SQLite](../../design/stdlib/sqlite.md) appends the next
BLOB without first constructing an ordinary byte buffer.

```plenty
import std.alloc as alloc
import std.db.sqlite as sql

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    pool = alloc.system()
    mut photo = pool.bytes_with_capacity(32)?
    mut db = sql.memory(4096)?
    mut stmt = db.prepare("SELECT x'0061ff' UNION ALL SELECT x'ff'")?
    while stmt.step()?:
        photo.clear()
        stmt.blob_append(0, &mut photo)?
        print(photo.len())?
    Ok(())
```

```output
3
1
```

For an independent SQLite TEXT result, call `stmt.text_in(column, &pool)?`
while positioned on the row. Unlike reading ordinary text and then copying it
into the pool, this constructs the final string directly. Storage selection
does not affect SQLite's own memory use.

## Box a value and collect a generator

`owner.box(value)` moves a value into an ordinary `Box[T]` allocated through the
selected allocator. `owner.list(source)` consumes a generator and returns a list
that keeps the allocator. Both report allocation failures through `?`:

```plenty
import std.alloc as alloc

def main() -> Result[(), alloc.BoxError[i64] | AllocError | IoError]:
    owner = alloc.system()
    mut boxed = owner.box(41)?
    reference = &mut *boxed
    *reference = 42
    value = *boxed
    print(value)?
    values = owner.list(index for index in range(3))?
    drop(owner)
    print(values)?
    Ok(())
```
```output
42
[0, 1, 2]
```

A mutable borrow such as `&mut *boxed` edits the content in place. Taking it with
`*boxed` moves the content out and releases the box's storage through its
retained allocator.

If boxing fails, `BoxError.Allocation` returns the original value unchanged, so
the caller can keep it or retry elsewhere rather than losing it.

The generator expression yields each index in order; see
[generators](../../design/language/09-iteration/03-generators.md).
The collector infers its element type from the generator and does not reserve
capacity from the source. When the count is known, reserve it with
`list_with_capacity` and append, as the
[collection storage example](#select-collection-storage-explicitly) shows.
The collector does not cap its input, so bound a generator that could run long
before collecting it. A failed collection consumes the generator too: its
captured values and partial list are dropped once, and the call returns the
`AllocError`.

## Allocate backing blocks

For allocator backing storage, `layout` validates a byte size and alignment
without allocating. `block` allocates zeroed bytes; even zero-size blocks allocate
metadata. Use [`Bytes`](../../design/stdlib/bytes.md) for ordinary byte I/O.

```plenty
import std.alloc as alloc

def main() -> Result[(), alloc.LayoutError | AllocError | IoError]:
    owner = alloc.system()
    request = alloc.layout(10)?
    mut block = owner.block(&request)?
    mut tail = block.split_off(5)
    drop(owner)
    tail.set(0, 42u8)
    print(block.len(), block.get(0), tail.get(0))?
    Ok(())
```
```output
5 0 42
```

Splitting transfers disjoint ranges without allocation or copying. Each range,
including an empty one, retains the full backing until the last range is dropped.
Blocks can be borrowed for reading, but cannot be copied into overlapping owners.

## Register a custom provider

A provider supplies backing blocks and receives them back for reuse or disposal.
This minimal forwarding policy delegates to a separate backing handle. Its public
methods satisfy `alloc.Provider`; no raw pointers or private hooks are needed.
The bootstrap pays for registration, while `backing` supplies later requests:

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

Use the system handle directly when forwarding adds no policy; this example
isolates the provider contract rather than offering an allocation optimization.
Registration makes two allocations through the explicit bootstrap (state box
and control allocation), with no hidden fallback. Either failure returns the
unchanged provider in `RegistrationError.Allocation`; `?` preserves that complete
error here. A native unsupported context returns `UnsupportedContext` with the
provider. Success lets lists and blocks outlive both initiating handles.
Pre-existing allocations inside the provider are not redirected.

The request includes private metadata and padding. `release` receives the full
original backing with all bytes zeroed, so a caching policy can safely reuse it.
Callbacks serialize, and the compiler checks worker-safe state, effects and
cleanup even without `spawn`. Return allocation errors rather than trapping:
callback traps, including cleanup traps, terminate the process.

To cap the bytes a task holds, or to reserve storage once at startup, use
the providers in [Cap memory with a budget or a pool](budgets-and-pools.md)
instead of writing your own.

## Current limits

Retained allocator operations cannot coexist with actor operations anywhere in
the lowered program, including unused imports and layout-only use. Selection
does not redirect element expressions, builtin `copy`, `view.to_set()`, ordinary
set methods or bracket slices to an input's allocator. The ordinary rules for storing, borrowing and moving
values to workers still apply. Ordinary constructors remain available by design. Use `xs[1:4]?` for a new
list with ordinary system storage, or `out.slice(&xs, 1, 4)?` to charge the
copy to `out`. Both can fail. If `out` refuses, the copy does not retry with
system storage. Appending to an existing list uses that list’s allocator.
Resettable arenas are not part of this interface.

Use [capacity and reservation](../../design/examples/collections/capacity.md)
to obtain storage before inserting values you want to keep if reservation
fails. For byte-oriented allocator policies, see the safe-block section of
[`std.alloc`](../../design/stdlib/alloc.md#safe-byte-blocks).
