# Choosing storage for library results

**Proposal, not implemented.** Choose storage where a value is constructed.
A reader can be configured to produce fresh values on a particular allocator;
a caller that already owns a destination can pass it for reuse. Neither choice
sets an allocator for the whole operation. This is an API design convention,
not a new language feature or a requirement to duplicate every allocating API.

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

The consuming code is identical: `people = rows.collect()?`. The reader
selects the new list's backing and the storage its built-in decoder needs to
construct each owned field. An integer needs no allocation; an inline row
needs no separate row object. A name with independent backing or an owned
photo gets that backing from the result allocator. If a supported row
representation needs a separate allocation, that too is part of constructing
the result. A completed value retains the allocator it needs for growth and
release; it can outlive the reader. Selection does not imply that every
field allocates, or that copying an existing handle relocates its payload.

With an existing list, use `rows.collect_into(&mut people)?`. The list keeps
its own allocator for growth, even if the reader uses a different allocator
for field backing. This operation **appends**; it neither clears the list nor
rebuilds existing rows. Reading one row at a time should use the same decoder
without constructing a list. For a caller processing one photo at a time, a
separate `query.blob_append(column, &mut photo)` could append directly into a
reusable byte buffer. Clear it between photos to retain its capacity.

The result policy belongs to the reader, not to mutable connection-wide
settings. A driver must document the allocations it can route. It must not
silently substitute ordinary storage on refusal. A custom row decoder would
need an explicit way to receive the policy; arbitrary user code does not
inherit it. Column-to-field matching, custom decoder signatures and the
precise constructor spelling are not settled here.

## Failure: publish one whole row at a time

Suppose the destination started with two rows. After five successful appends,
decoding the sixth photo fails. The list has seven complete rows, not eight
and not two. The same rule applies if decoding succeeds but list growth
fails: release the unpublished row and its fields. No partially initialized
row is visible. There is no `keep_partial` flag. Save the entry length before
the call; after inspecting the error, keep the additions or truncate back to
that length. Truncation restores contents, not prior capacity, allocator
callbacks or external effects. With fresh `collect()`, no caller owns the
partial list, so discard it on error.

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

## Evidence needed before adopting a shared API

Exercise ordinary and selected readers through the same consumer. Use
different counting providers for a pre-populated list and decoded fields;
refuse each independently on row six. Check list contents, cleanup, cursor
position, retry without duplicates and deliberate discard. Retain a result
past statement destruction. Test a fetch failure separately. Before standardizing
a driver interface, show that a second producer can implement the same
ownership and progress rules without hiding a full-result copy or pretending
it can retry a lost row.
