# Choosing storage for library results

**Partially implemented:** [SQLite row collection](../design/stdlib/sqlite-rows.md) supports ordinary results (including native BLOB fields) and existing destination lists; [explicit TEXT column reads](../design/stdlib/sqlite.md) also support selected storage. Configured reader allocation remains proposed. Choose storage where a value is constructed.
A reader can be configured to produce fresh values on a particular allocator;
a caller that already owns a destination can pass it for reuse. Neither choice
sets an allocator for the whole operation. This is an API design convention,
not a new language feature or a requirement to duplicate every allocating API.

## Start with two shipped readers

[`std.db.kv`](../design/stdlib/kv.md) already publishes independently owned
rows: `Scan.next()` returns `Result[Option[Entry], KvError]`. If copying the
key or value fails, the scan keeps the pending row. If SQLite stepping fails,
the scan terminates. This is a precedent for the recovery contract below,
not evidence from a second database backend: KV itself uses SQLite.

[`std.csv`](../design/stdlib/csv.md) solves a different problem. Its reader
fills one reusable `Record`, including field boundaries, not just a byte
buffer. A width error leaves the complete offending record available for
inspection; other read errors empty the record and stop the reader. Keep
that useful distinction. Common ownership rules need not mean common retry
rules, or require every reader to build a list.

## One reader, two ways to collect

Consider a query returning people with an integer ID, a name and a binary
photo. Today [SQLite](../design/stdlib/sqlite.md) exposes a statement and
individual column reads. In particular, `blob(column)` creates independent
ordinary `Bytes`. Copying those bytes into a pool afterwards still pays for
the ordinary intermediate. The proposed reader would decode directly into
the final owners.

These are **alternative setups** and illustrative spellings, not declarations:

```text
rows = query.rows[Person]()                          # ordinary result storage
rows = query.rows[Person](result_allocator=&pool)    # selected result storage
```

The consuming code is identical: `people = rows.collect()?`. Two owners make separate decisions: the collector creates the outer list;
the decoder constructs each row's fields. Fresh collection uses the reader's
result allocator for both by default. In contrast,
[`pool.list(generator)`](../design/stdlib/alloc.md) selects only the list:
it receives already-produced elements. Moving them cannot change how they
were constructed. An integer needs no allocation; an inline row
needs no separate row object. A name with independent backing or an owned
photo gets that backing from the result allocator. If a supported row
representation needs a separate allocation, that too is part of constructing
the result. A completed value retains the allocator it needs for growth and
release; it can outlive the reader. Selection does not imply that every
field allocates, or that copying an existing handle relocates its payload.

With an existing list, use `rows.collect_into(&mut people)?`. The list keeps
its own storage policy for both growth and newly decoded field backing. No field-specific builder is needed. Reserve an unpublished slot before decoding; initialize fields there, tracking which ones need cleanup. Commit the length only after all fields succeed. The [typed SQLite reader](../design/stdlib/sqlite-rows.md) implements this placement for supported implicit derived classes. Its generated field reads use the same destination policy for non-inline text, native BLOB and Base64 bytes. This operation **appends**; it neither clears the list nor
rebuilds existing rows. Reading one row at a time should use the same decoder
without constructing a list. For a caller processing one photo at a time, a
shipped `query.blob_append(column, &mut photo)` appends directly into a
reusable byte buffer. Clear it between photos to retain its capacity.

Use configured setup for repeated fresh reads, not a connection-wide setter
or an allocator argument on every read. The ordinary setup must remain an
ordinary path, not construct a retained system allocator handle: retained
providers have [actor and arena restrictions](https://github.com/plentylang/completed-proposals/blob/main/allocator-experiments.md#temporary-program-wide-allocatoractor-exclusion) that ordinary operations must not acquire. A driver must document the allocations it can route. It must not
silently substitute ordinary storage on refusal. A custom row decoder would
need an explicit way to receive the policy; arbitrary user code does not
inherit it. Column-to-field matching, custom decoder signatures and the
precise constructor spelling are not settled here. Start from
[`std.serial`](../design/stdlib/serial.md)'s built-in decoding and derived or
handwritten field hooks before inventing another row-mapping mechanism.
Reuse them where they fit; a positional SQL column and a serialized field
are not automatically interchangeable.

## Failure: publish one whole row at a time

Suppose the destination started with two rows. After five successful appends,
decoding the sixth photo fails. The list has seven complete rows, not eight
and not two. If list growth fails, decoding has not started. If a later field fails, release only fields already initialized in the unpublished slot. No partially initialized
row is visible. There is no `keep_partial` flag. Save the entry length before
the call; after inspecting the error, keep the additions or remove them with
existing [list operations](../design/facilities/01-builtins/lists.md):

```text
while people.len() > start:
    drop(people.pop())
```

Removing the suffix restores contents, not prior capacity, allocator callbacks
or external effects. `collect_into` mutably borrows the reader: the caller
still has it on either exit. In contrast, propose that fresh `collect()`
consume the reader, like the existing generator collector; on error it
releases the partial list. Use `collect_into` when recovery matters.

Distinguish **not published** from **not fetched**. Where the driver still
has the current row, leave the reader on the unpublished row after decode or
append failure. A retry must neither skip it nor append its predecessors
again. The caller may instead stop or explicitly skip a bad row. A retry
that decodes again can repeat custom decoder effects; row atomicity is not a
transaction around callbacks. If fetching fails or the driver loses the row,
report that separately from a retryable materialization failure. Do not promise
rewind on a forward-only transport. Error reporting must let callers tell
whether retry on this reader is supported.

## How existing modules inform the convention

| Existing operation | What the caller's storage choice does and does not cover |
|---|---|
| [Encoding](../design/stdlib/encoding.md): `base64_decode_append` | A complete decoded suffix goes into the destination; on failure its original contents and capacity survive. This stronger contract for one bounded input is not a promise to roll back an entire row stream. |
| [I/O](../design/stdlib/io.md): `read_up_to` | The destination owns its growth. A read can stop after appending a prefix; the error reports the completed byte count. The unit of progress here is bytes, not rows. |
| [Formatting](../design/stdlib/fmt.md): `string_formatter_in`, `format_in`, `finish_in` | Collector storage, field temporaries and final text are separate choices. Selecting result storage does not redirect allocations in a formatting hook. |
| [JSON](../design/stdlib/json.md): `write_pending` | The encoder owns staged output. A writer can accept a prefix; resume on the same encoder. Selecting the writer's buffer cannot select the encoder's stack or make delivery atomic. |
| [Compression](../design/stdlib/compress.md): gzip reads | Reading into an existing range overwrites it; it does not append. The destination cannot select the codec's input buffer, pending output or native workspace. |

For a new library, first identify the owner and the unit it publishes. Offer
a configured producer when several reads construct independent values under
one policy. Offer a destination operation when append, overwrite or reuse
matters, and say which it does. Name workspace separately only when the
implementation can honor that choice. In particular, SQLite's C allocator,
page cache and execution workspace are outside Plenty result allocation.
Configuring those would need a separate backend-specific contract; it is not
a prerequisite for result selection.

[`std.dataframe`](../design/stdlib/dataframe.md) marks a boundary, not a
model: Polars executes its own plans and owns native storage. The spelling
`collect()` says nothing about where Polars allocates or which failures it
can report. Do not design Plenty's allocator conventions around that wrapper.

## What to teach; what not to change

Teach three questions: am I creating a fresh value, reusing an owner, or
controlling workspace? Give each distinct need one recommended spelling.
Prefer existing `std.alloc` constructors and collectors when implementing
new producers. Extract a shared building block only when it makes actual
callers' code clearer across multiple libraries. Sharing implementation at
the cost of copying a record, obscuring recovery, or complicating the common
call is a poor trade.

Keep ordinary allocating expressions as fixed system shorthand, not an
ambient allocator scope. A comprehension that formats a string per element
has two allocation decisions. Rewriting it as a generator passed to
`pool.list` selects the list but not those strings; a fluent iterator chain
alone would not solve that either. Likewise distinguish a borrowed view
from an owning slice: only the latter needs independent result storage.
Preserve compact slicing and comprehensions for now. Revisit syntax only
with examples where alternatives improve both allocator control and clarity.

## Evidence needed before adopting a shared API

Exercise ordinary and selected readers through the same consumer. Use
one counting destination provider. With room reserved, let the sixth row's TEXT succeed and then refuse its BLOB allocation; verify the TEXT is released. Separately refuse destination growth before field decoding starts. Check list contents, cleanup, cursor
position, retry without duplicates and deliberate discard. Retain a result
past statement destruction. Test a fetch failure separately. Check that the
ordinary path introduces no retained-provider effect and that selected paths
preserve the existing actor/arena exclusions. In a prototype, calling selected allocation directly from a checked serial field decoder returned `Fault.StackLimit` before provider entry: the callback segment had no certified stack bound. A [system-only TEXT field read](../design/stdlib/serial.md) now has a budget. For a compiled provider, the rejection bridge itself can release text in a `Fault` variant, so certifying allocation alone is insufficient. A configured reader must resolve both boundaries, not disable the guard. The compiler records each emitted provider entry frame and its call to the Plenty wrapper. That is not a bound on a whole release: a preallocated block can come from another instance of the same provider type, and dropping it invokes the inner release before the outer release returns. The [checked decoder](../design/stdlib/serial.md) now admits a narrow concrete case: all spare blocks and bootstrap storage come directly from the system allocator and the provider callbacks and state cleanup have finite bounds. Nested or unknown block origins remain unproven. For supported row lists the bound also covers destination-backed field construction and cleanup on partial initialization.

Before standardizing
a driver interface, show that a second producer can implement the same
ownership and progress rules without hiding a full-result copy or pretending
it can retry a lost row.
