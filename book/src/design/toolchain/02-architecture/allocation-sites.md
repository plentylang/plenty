# Allocation sites: independent results and scratch storage

This inventory records where independent results and their temporary storage
come from, including paths that only borrow or transfer an existing
value. It is **not** an inventory of all language or std allocation. In
particular it excludes allocations made by expressions that produce the
operands, and allocations internal to user provider callbacks.

**Ordinary** independent results use the system interface, not a caller-set
ambient allocator or a provider inherited from an input. This describes the
storage policy, not a guarantee of a `malloc` call; runtime pools, inline
representations and actor-specific storage rules are distinct. **Selected** means the
caller supplies the output allocator; see [retained storage](allocator-storage.md)
for object, backing and release contracts. A retained leaf keeps its existing
provenance in either kind of result. Paths below are relative to the repository
root; native aggregate functions without a path are in
`plenty-runtime/src/aggregates.rs`.

## Bounded reads into existing storage

[`std.io.read_up_to`](../../stdlib/io.md) resizes the destination before each
reader call. Spare capacity covers the offered range without growth; otherwise
the destination's allocator pays. Refusal preserves earlier progress without
consuming input for the refused step. EOF or a reader error trims the unused
range but keeps any newly acquired capacity. The reader's own allocations
are independent.

Unlike `read_up_to`, `BufReader.read_until` fills its own buffer before trying
to append to the destination. Only a successful append advances the buffered
cursor. A retry can therefore finish the record without reading the inner stream
again, even if that stream has already advanced past the delimiter.

## SQLite results and staging

[`Statement.blob`](../../stdlib/sqlite.md) copies the current column to an
ordinary owner under the connection lock by default. Under selection
the compiler routes strict reads through `blob_in`, `text_in` and
`column_name_in`. Optional reads check for NULL before the strict read. Both `blob_in` and `blob_append` measure the BLOB while locked,
release the lock before allocating or growing the buffer, then reacquire
the column to copy the bytes. Measuring a zeroblob does not expand it.
SQLite may materialize it when copying after growth succeeds.

`text_in` and `column_name_in` validate UTF-8 and count scalars under the
lock. They allocate final storage while unlocked and reacquire the source
to fill it. No SQLite pointer or connection lock spans a provider callback.
Inline text needs no provider request.

[Typed collection](../../stdlib/sqlite-rows.md) selects the list at construction
or inherits the destination. Direct readers compare SQLite's borrowed name
against a static table of UTF-8 field names while locked. The table uses
`0xff` as a separator. A match returns a field index without a string copy.
Non-inline text, native BLOBs and decoded Base64 fields go straight into
the destination's storage. Failure rolls back initialized fields. Consuming
collection also drops the list and completed rows.

Standalone decoding, unknown-name diagnostics, serial error paths, connection
and statement owners, transaction state and copied engine messages use
ordinary storage. Opening a database, loading an extension and looking up
a parameter stage NUL-terminated strings there. Preparing SQL borrows its
input. SQLite copies bound values and owns its compiled programs and page
cache outside Plenty's allocator.

## Key-value lookups and scans

[`Store.get_in` and `Scan.next_in`](../../stdlib/kv.md#choose-result-storage)
use SQLite's `blob_in` for each returned buffer. A lookup prepares one
ordinary statement before it knows whether the key exists. A scan already
owns its statement. Neither read stages a copy in ordinary bytes.
A missing key or exhausted scan skips result construction. Empty buffers
require an owner even without payload storage.

Both scan methods share a pending row. If copying the value fails, the key
drops before the error returns. Only publishing the complete entry clears
the pending flag. A step failure ends the scan to prevent replay.

## Streaming gzip into an existing buffer

[`Decompressor.read`](../../stdlib/compress.md) overwrites the caller's range;
it does not reserve destination space. It serves pending decoded bytes before
reading more compressed input. The decoder owns its compressed-input buffer.
For gzip, `plenty-runtime/src/aggregates/compress.rs` (`create`) reserves a
separate output vector, allocates the native state and calls zlib-rs
`inflate::init` for codec workspace. None uses the destination's provider.
A provider count measures only the destination, not total decoder memory.

On gzip output, an inner writer backed by selected `Bytes` pays for its own
growth. After a short write, refusal during `finish` leaves the accepted prefix
in the writer and the undelivered tail in the compressor. Retrying `finish`
resumes delivery; the caller need not replay input or allocate codec workspace
through the writer's provider.

## URL components and query pairs

[`std.url`](../../stdlib/url.md#choose-storage) uses a private ordinary storage
adapter or the supplied allocator for byte buffers, UTF-8 copies and the
pair list. Parsing validates the borrowed input before copying components.
Rendering appends borrowed components and decimal port digits directly.
Percent decoding validates escapes before reserving decoded bytes. Text
without escapes goes directly from a byte view to owned text.

Query rendering checks the sum of escaped lengths and separators before
reserving a single buffer. A 100-pair query of `a+b` keys and `x&y` values
takes three provider requests for its byte owner, payload and final string.
All eight selected calls run from preallocated blocks with ordinary
allocations disabled in `tests/test_std_url.rs`.

## JSON reader refill

[`read_event`](../../stdlib/json.md) resizes the decoder's ordinary input window
before calling the reader. Refusal does not advance the stream; a successful
read can advance it one byte past the input limit to distinguish overflow from
EOF. Neither error rolls back earlier reads.

## JSON tree output: encoder storage versus writer storage

`std.json.write_value` borrows the tree and builds the complete representation
before calling the writer. For `{"k":["a\nb"]}`, the encoder owns two
byte buffers for pending JSON and nesting. `encoder_in`, `encode_in`,
`encode_text_in` and `write_value_in` select both buffers. `Bytes.empty_like`
preserves the provider across `take`, while one-shot encoding moves out the
finished buffer directly. The text variant decodes with the same provider.
Integer digits fit inline. Floats borrow the unused end of the nesting buffer
and restore its length before the next event. Exact decimal display uses a
32-byte scratch buffer and a 41-byte cursor from the output provider. The
34-byte escape set is a read-only literal shared by all encoders. Keys and text are
borrowed: unescaped runs and escape sequences go into the pending output,
not a separate quoted string. Spare capacity in the writer cannot serve any
of those encoder buffers. Allocations inside a writer are its own.

If encoding fails, the writer has not been called. Once delivery starts,
a writer error leaves accepted bytes in the destination. For example, accepting
four of those 14 JSON bytes leaves `{"k"` after any existing header. The error
offset is 14 (bytes encoded), not four (bytes accepted). The local encoder is
dropped. To resume delivery, retain an `Encoder` and call `write_pending`;
it keeps only the unaccepted suffix on error and does not flush the writer.
Typed serialization hooks have separate [stack checks](../../stdlib/serial.md).
A checked call that might invoke an unbounded provider can fail before entry.

## Bounded text builders and joins

[`std.text`](../../stdlib/text.md#builder-storage) separates the logical
UTF-8 limit from the selected storage budget. New storage defaults to the
system allocator when no selection is active.

| Path | Storage and failure |
|---|---|
| `builder` → `bounded` → `std.bytes.empty` | Select the buffer owner once. Even an empty builder needs its header. |
| `append` | Check the limit before writing. Up to four bytes, reserve on the owner when needed and push directly. Longer inputs extend from the borrowed byte view. Neither path allocates an encoding. Replacement can overlap the old block. Refusal preserves the old bytes. |
| `clear` | Reset length and keep the allocation. |
| `to_text` → `Bytes.to_text` | Copy into an inline value or one block selected at the call. A failed copy leaves the builder intact. |
| `finish` | Same copy, then release the original buffer through its owner even on error. |
| `join` | The current selection supplies the scratch builder, its growth and the result copy. The inputs are borrowed. All exits release scratch. |

`tests/test_std_alloc_text_builder.rs` records each allocation and release
across selection changes, refuses each stage of a growing join and runs
the complete paths on preallocated blocks with system requests disabled.

## Shell words

[`std.shlex`](../../stdlib/shlex.md#choose-storage) passes a private
`Ordinary` adapter for calls without a provider. `split_in` creates two
`empty_list[str]` owners before scanning. Each scalar fits inline. The
parser joins a completed word with `join_text`, appends it to the result
and reuses the piece list's capacity. A failed append drops the new word.
Errors also release both lists and earlier words.

`quote_in` validates the borrowed range before copying a plain argument
with `slice_text`. Other arguments go through `replace_text` and two
`concat_text` calls. The escaped string is released before appending
the closing quote. All three calls use the same provider.

## Base32 storage

[Base32 and Base32hex](../../stdlib/encoding-codecs.md#base32) share
`encode_radix` and `decode_radix` with custom alphabets. The fixed codecs
borrow static symbols and decode with scalar arithmetic. Both helpers
use `std.bytes.with_capacity` under the caller’s selection, independently
of the provider that owns the tables.

`custom_in` checks the symbol count before copying the alphabet with
`slice_bytes`. It checks byte length and padding range before reserving
the 128-byte reverse table. Duplicate, nonprintable and padding symbols
fail during table population. Both byte owners release on late failure.

Encoding reserves the padded size once. Decoding checks group length,
symbol count and trailing padding before reserving exact output. Invalid
symbols, interior padding or nonzero unused bits release that buffer.
Text input lends its UTF-8 range. Text output stages the encoded bytes
and calls `Bytes.to_text` under the same selection. For padded Base32 a single input byte produces
eight symbols, so every nonempty text result needs a separate block.

## Hex and Base64 storage

The [returning codecs](../../stdlib/encoding.md#choose-codec-storage)
in `stdlib/std/encoding.plenty` inherit the caller's selection. Hex expands each input
byte to two lowercase digits. Base64 and Base64url share `encode64` and
`decode64` with different alphabet and padding rules.

| Operation | Allocation and lifetime |
| --- | --- |
| Encode bytes | Check expansion, request exact capacity once and fill the result in place. |
| Decode bytes | Reject odd hex lengths or invalid Base64 lengths. Account for padding in standard Base64. Reserve the decoded size before checking digits, symbols or unused bits. Late errors drop the partial result. |
| Decode text | Borrow the UTF-8 range via `as_bytes` and follow the byte decoder path. |
| Encode text | Stage encoded bytes, then call `Bytes.to_text` under the same selection. Up to seven ASCII bytes fit inline. Success and refusal both release staging. |

[MIME Base64](../../stdlib/encoding-codecs.md#mime-line-wrapping)
passes the same storage through both stages. Encoding reserves the wrapped
size after encoding and releases the unwrapped bytes before `decode_text`.
Decoding counts non-whitespace bytes, allocates that exact capacity and
calls `base64_decode` under the selection. Indexed failures rescan the borrowed input to
recover the original offset without allocating an index table.

[PEM](../../stdlib/encoding-codecs.md#pem) borrows the label and checks
both boundaries and line lengths before requesting decode storage.
The compact body and decoded result each use exact capacity. `pem_index`
maps errors back to the source using the line ending width. Encoding
holds the padded body while filling the frame, then releases the body
before converting the frame to text. All stages share the caller's storage.

`append_base64` checks the padded size, reserves the entire suffix on
the destination and emits directly. Empty or already-reserved output
needs no new allocation.

For `base64_decode_append(source, &mut target)`, a target containing `H:`
receives `hello` from `aGVsbG8=`. With spare capacity the decoder writes in
one pass and truncates back to the original length on a late error.
With insufficient capacity it validates all input before requesting growth.
Thus `aGVsbG9=` reports `NonCanonical(6)` without an allocator request or
change to bytes, length or capacity. Only valid input that needs growth is
scanned twice. All three returning decoders reserve before symbol validation.

Ordinary `std.bytes.with_capacity` reserves backing before creating the
owner in `plenty-runtime/src/aggregates/byte_storage.rs`. Selected
`Allocator.bytes_with_capacity` creates an empty owner first, then reserves
backing. Empty results require only the owner. Both paths release any
provisional storage on failure and propagate `EncodingError.Allocation`.
The source buffer's allocator has no effect on these choices.

`tests/test_std_encoding.rs` checks refusal at each request, late rejection,
growth after dropping the handle and selected calls across hex, Base32, Base64 and custom codecs with ordinary
allocation disabled. Hex crosses the inline limit at four input bytes.
For Base64, five input bytes yield seven inline unpadded symbols
or eight padded symbols requiring a third block.

## Formatting: quoted text from `str.repr`

Consider an ordinary string containing a newline. The result includes quotes
and spells the newline as two bytes (backslash and `n`); the input is borrowed.
There are two distinct storage decisions:

1. **Temporary bytes.** Opcode 110 in `plenty-runtime/src/aggregates.rs`
   renders the string through `io::repr_text`. Quotes, escapes and UTF-8 bytes
   go into `render_buffer::Buffer`, a growable system-backed `Vec<u8>`.
   It checks the new length and reserves fallibly. Even a representation short
   enough to return inline uses this buffer.
2. **Returned string.** After rendering succeeds, `strings::try_new` reads the
   completed bytes. Up to seven UTF-8 bytes fit inline; longer output is copied
   into a new system-backed text block while the temporary bytes are still live.
   The temporary buffer is dropped on success or failure. Neither allocation
   uses the input string’s allocator; no partial string escapes on error.

Copying this result into selected storage afterwards would not give the caller
control over the original buffer or text allocation. For **plain quoted text**,
escape lengths depend only on the borrowed input: `out.quote_text(source)` (opcode 680) counts
the escaped bytes and scalars, then fills the final inline or selected text directly. That
argument does not extend to arbitrary values: rendering them twice could invoke
a user-defined debug method twice. This trace does not establish the storage
policy of f-strings, print destinations or custom formatting hooks.

`tests/test_fallible_format.rs` covers ordinary escaping, source preservation
on failure and allocation budgets across rendering and finalization. Those
tests do not exercise a selected formatting API.

## Formatter buffers and packed UTF-8 copies

* `std.fmt.formatter(writer, scratch, ...)` accepts the scratch `Bytes` from
  its caller. Scratch growth uses that owner; output storage is the writer’s
  responsibility. This does not change allocations inside a user's formatting
  method or the temporary `str.repr` used by `std.fmt.represent`.
* `std.fmt.string_formatter` creates both a 32-byte scratch buffer and an empty
  cursor buffer with ordinary `with_capacity`. Collected bytes grow in the
  cursor. `std.fmt.finish` borrows it and calls `Bytes.to_text`: the cursor is
  not transferred into the returned string. Supplying a selected streaming
  writer would not select this final conversion. `string_formatter_in` instead creates both buffer owners with the construction allocator. `finish_in` validates the cursor and uses the independent finish allocator for non-inline text; neither pass needs another buffer.
* `std.bytes.from_text(view)` returns an ordinary packed buffer. For the same
  bytes in selected storage, use `out.slice_bytes(view.as_bytes())`. The UTF-8
  view borrows the original text; only the packed result needs selected storage.
  This is encoding an already-valid text range, not decoding arbitrary bytes.

## Who pays for an f-string field?

A standalone f-string builds an ordinary `string_formatter` and calls
`finish`. Even when the final text fits inline, the collector still owns
scratch and cursor buffers. In contrast, `out.format(f"...")` writes to the
existing formatter and returns no string. With `string_formatter_in`, that
formatter's buffers grow through the construction allocator; a later
`finish_in` independently selects the final text. Neither choice changes
how the compiler spells a field on the ordinary `format` path.

| Field written to an existing formatter | Ordinary `format` | Selected `format_in(&scratch, ...)` |
| --- | --- | --- |
| Plain signed integer (`f"{n}"`) | `Formatter.integer` emits inline digits directly via `text` (no digit string; only formatter scratch/writer capacity). | Same. |
| Converted scalar (`{7!a}`, `{n!s:>8}`, `{flag!r}`) | Opcode 110 builds a render buffer and finishes inline or system text. | Opcode 682 uses `scratch` for render storage and non-inline text. |
| Text or text view `!a`, unpadded text view `!r` | `debug_string` collects `debug_text` with system buffers and finish. | `_debug_string_in` uses selected buffers and finish. Both preserve formatter control escapes, which differ from `quote_text`. |
| Quantity `!s` | Collects display including the unit in a private formatter. | Uses the same selected collector as a padded display hook. |
| Nested list, no hooks (`f"{rows}"`) | `std.fmt.represent` → opcode 110 renders into one system buffer, copies to inline/system text, then writes to outer formatter (even `[[]]` needs render scratch; refusal happens before sending bytes). | Opcode 682 grows its render buffer and finishes non-inline text through `scratch`. |
| User `display` without spec (`f"{item}"`) | Calls the hook directly on the outer formatter (hook's own allocations follow its code). | Same. |
| User `display` with width/spec (`f"{item:>12}"`) | Calls the hook once into a private ordinary `string_formatter`, finishes its text, then pads through the outer formatter. | Uses `string_formatter_in` and `finish_in` on `scratch` (same for padded `!a`). |

Without a spec, `!a` streams escapes from the completed spelling. With a
spec, `ascii_string` or `ascii_string_in` collects a second spelling before
layout. The selected quote and ASCII collectors measure the bytes of their
borrowed input's spelling and reserve the cursor once. This avoids growing
the cursor on every small write. Only text is scanned twice, so a user hook
runs once. `tests/test_std_alloc_field_repr.rs` exercises selected conversions
with system allocations disabled and checks refusal before field emission.

Nested hooks differ from top-level streaming hooks: a list element's `debug`
adapter returns a spelling to the runtime renderer, which appends it to the
aggregate's buffer (under `format_in`, using field `scratch` for the walk,
private formatter, and non-inline text). Refusal or hook error releases staged
storage without exposing a prefix or replaying the hook. Padded quoted plain
text (`debug_text_spec`) measures escaped inline pieces without a private
collector; unpadded `debug_text` writes directly.

Trace: `src/frontend/fstrings.rs` (template and field lowering, method
adapters), `stdlib/std/fmt.plenty` (integer, representation and collector
helpers), and `plenty-runtime/src/aggregates.rs` (`render`, `format` and
opcode 110). The [B13 checklist](../../../backlog.md#b13-coverage-checklist)
records the remaining work.

## Packed byte case and strip copies

Ordinary `std.bytes.lower` and `upper` copy with `from_bytes` and map ASCII in
that buffer. `strip`, `lstrip` and `rstrip` scan borrowed input and construct
ordinary `Bytes` from the surviving range (or return a new empty buffer).

Inside `with use(&out):` the ordinary copy uses selected storage.
Even an empty range uses the selected owner path. Compiled tests in
`tests/test_std_alloc_byte_case_strip.rs` cover refusal, cleanup, growth of an
empty result after the allocator handle drops, and disabled ordinary allocation.

## Copy

| Entry | Destination and ownership |
| --- | --- |
| `copy(value)` | `src/frontend/references.rs`: `copy_or_drop` observes the operand and emits `CollectionOp::TryCopy`. `src/codegen/collections.rs` supplies space for inline data. `collection_at` (33) calls `try_copy` with `CopyDestination::Ordinary`. Ordinary `try_copy_shared` can duplicate a foreign actor-heap string rather than retain it. |
| `out.copy(&value)` | `stdlib/std/alloc.plentyi`: `Allocator.copy` → `__allocator_copy` → `ALLOCATOR_COPY`. [Selected copy lowering](allocator-storage.md#selected-copy) supplies the **element** descriptor, packed value and frame space. `collection_at` calls `try_copy` with `Selected(&allocator)`. This is a local copy, not an actor transfer. Both entries borrow and use `check_explicit_copy`. Selected copy additionally rejects any result type that can carry a loan, including a named class with a slice field. Neither entry materializes views. |

`try_copy` relocates inline bytes into private storage (`ranges::copy_payload`)
before `try_copy_into` walks record fields and active variant payloads. Inactive
payloads cost nothing. `CopyDestination::{collection, boxed, copy_shared}` in
`plenty-runtime/src/aggregates/allocator_owners.rs` separates these cases:

- **New owners.** `try_copy_box` and `try_copy_collection` rebuild boxes, lists,
  dictionaries and sets. With `Selected`, object, bookkeeping, rows, order
  links and buckets, where present, use the output provider. Finite sets copy
  their bits into the owner; they need no bucket or row block. A dictionary
  with matching sequential layout can copy buckets instead of rehashing.
  Hash rows whose keys and values copy as bytes, with no removed row among
  them, are copied with their order links as blocks, as list rows are.
  Nested copies use the same destination. No heap staging area is needed for
  inline records: private result rows or box content hold them during the walk.
- **Existing leaves.** Selected copies retain immutable heap text and nested
  `Shared` handles, without allocating new backing or traversing the shared
  content. A bare `Shared` requires `share()`. Inline scalars, ranges and plain
  array payloads need no provider call.
- **Failure.** `abandon_copy` releases only completed fields and clears slots
  that still alias the source. The `OwnedValue` guard drops initialized rows,
  including a copied key if its value fails. Refusal by a selected provider
  returns its error without fallback. The source remains usable.

Tests: `tests/test_fallible_copy.rs` (ordinary copy and rollback),
`plenty-runtime/src/aggregates/allocator_owners/tests/recursive_copy.rs`
(direct selected-walker routing, 21-point failure injection, and inline-variant
relocation), and `tests/test_std_alloc_copy.rs` (compiled public wrapper,
zero-budget inline copy, worker unwinding, and shared-leaf retention).

## Dictionary key views and independent results

| Surface | Lowering and allocation site | Failure / source |
| --- | --- | --- |
| `d.keys()` and observations | `CollectionOp::KeyView` in `src/codegen/collections.rs` forwards the dictionary reference. Iteration, length, membership, equality (`src/frontend/operators.rs`) and set relationships require no snapshot. | Loan, no result allocation. `values()` and `items()` also project existing storage. Mutating filters are not independent results. |
| `keys.to_set()` | `KeyViewToSet` → `KEY_VIEW_TO_SET` → `try_members_copy(..., Ordinary)`. Allocates a set of keys, not a dictionary, and does not duplicate values. Matching sequential layouts can reuse the hash information by copying buckets. | Reserves for the source length before copying. On failure drops initialized output, not the dictionary. |
| Selected `keys.to_set()` | `ALLOCATOR_KEY_VIEW_TO_SET` → `try_key_view_to_set_in` → `try_members_copy(..., Selected)`. Same member walk as `keys.to_set()`, but the result owner and hash backing (or just the finite-set owner) use `out`. The result descriptor is `set[K]`, not `dict[K, V]`. | Copies only keys from the borrowed dictionary. Provider refusal releases partial storage and returns its `AllocError`, without changing keys or values. |
| Ordinary union, intersection, difference, symmetric difference involving a key view | `src/frontend/collections.rs` lowers set-like method operands; `src/codegen/collections.rs` passes `KeySetAlgebra` a **set-of-keys** result descriptor. `KEY_VIEW_*` → `try_set_algebra` → `try_set_algebra_with(..., Ordinary)`. | View/view or matching set/view (either order). Counts result members and reserves before copying. On error both inputs remain unchanged. |
| Selected `left.union(right)` and its three algebra siblings | The original operation preserves the operand types. `ALLOCATOR_SET_*` → `try_set_algebra_in` → `try_set_algebra_with(..., Selected)`. The compiler supplies the **result** `set[K]` descriptor independently of both input descriptors. | Borrows and probes keys in place; no input conversion or dictionary value copies. The selected provider pays for the independent result and any new key storage. Refusal unwinds partial output and preserves both sources, without fallback. |
| `d.keys_snapshot()` / `values_snapshot()`; `d.into_keys()` / `into_values()` | Separate dictionary **list** results: `TryKeys` / `TryValues` → `try_dictionary_snapshot`. Reserves ordinary list storage for all entries before retaining or transferring in insertion order. | Borrowed snapshots retain non-affine elements. An affine projected element must be transferred from a unique temporary or consumed dictionary, not duplicated from a borrow. `into_*` consumes the dictionary even if reserve fails; it does not return it. |

Independent key sets require duplicable keys; there is no implicit `set(view)`
or `list(view)` conversion. `try_push_members` retains simple keys, duplicates eligible affine keys in the
final row, or inserts bits for a finite set. Where layouts permit, the **result
table** temporarily indexes source slots and unused result value slots hold
known hashes; there is no separate scratch collection. The temporary index is
cleared before building the final index or rolling back.

Tests: `tests/test_dictionary_views.rs` and `tests/test_dictionary_snapshots.rs`
(ordinary views, algebra rollback, and snapshot retries);
`plenty-runtime/src/aggregates/allocator_owners/tests/{set_algebra,key_view_to_set}.rs`
(selected descriptor routing, rollback, and finite-set paths);
`tests/test_std_alloc_{set_algebra,key_view}.rs` (public wrappers, mixed
operand order, workers, and post-drop growth).

**Consuming into selected storage.** For keys, reserve `len(d)` slots with `out.list_with_capacity[K]` and append each key from `for key in d` (owned dictionary, not a view). No ordinary key snapshot is needed. Values drop with the source; if reservation fails in a function taking the dictionary by value, all its keys and values drop.

Selected `d.into_values()` uses `ALLOCATOR_INTO_VALUES` to run the same reservation and insertion-order transfer as ordinary `into_values`, with `CopyDestination::Selected` for the result list. No scratch list or nested copy is needed. The wrapper owns the dictionary and drops it on every exit.

## Consuming a list: destination growth versus new storage

- `dst.extend(src)`: `Collection::try_extend` reserves the additional row count against **dst** before appending entries. Sufficient capacity means zero requests. Refusal consumes and drops the entire source but leaves the destination unchanged. The source releases its own list storage; transferred fields retain their backing. No merge scratch or independent result.
- `temporary.slice(start, stop)`: the [owning slice inventory](#owning-slices-and-their-non-owning-lookalikes) describes its system-backed outer result. A caller can instead reserve a selected list for the clamped count and iterate the owned source, appending only matching indices. This moves affine rows directly; no staging list or deep copy. The loop owns the input even when reservation fails if the enclosing function takes it by value. It implements only the bounds the caller actually normalizes.

## Collection updates and ranking

- Dictionary and hash-set `update` consume the source. `Collection::try_update`
  reorders the source index by slot to reuse hashes while counting new keys.
  The destination reserves buckets, order links and rows through its retained
  provider before replacing any payload. A failed reserve can change capacity
  but preserves the destination contents. The consumed source releases its
  own storage. Finite sets combine bits directly. See
  `tests/test_collection_bulk.rs` for refusal at each growth step.
- `std.collections` heap construction from an owned list via `with_items`
  takes over its backing after dropping the previous list. Heapify and sifting
  use swaps. Deque growth builds replacement slots before moving live elements.
  Those slots become the new ring, so this is owner growth.
- [Counter ranking](../../stdlib/collections.md#ranking-storage) uses a min-heap
  of *k* signed scores when a query returns more than one but fewer than all
  keys. Complementing the counts reverses their order without overflowing at
  the signed minimum. The cutoff and its multiplicity determine which ties to
  copy in insertion order. The heap drops before allocating the result.
  The single-winner path tracks one scalar and the full ranking skips selection.
  The selected methods use the supplied provider for the heap, result list,
  key copies and stable merge block. `tests/test_std_collections.rs` checks
  rollback, tie order and a three-row query over 1,000 keys with system
  allocation disabled.

## List ordering: result versus workspace

| Operation | Who pays |
| --- | --- |
| `sorted(items)` | Makes an ordinary copy and sorts it. For an independently owned, naturally ordered result in selected storage, use `mut result = out.copy(&items)?` then `result.sort()`. Only the copy needs an allocator; existing shared leaves need not move. |
| `sort` and `sort_by_key` on a list or exclusive view | Reorder existing rows in place, with no heap workspace for the sort itself. Neither operation changes the allocating owner. A key callback can still allocate or fail under its own policy. |
| `sort_by_cached_key` on a list or exclusive view | Reserves a temporary list of key/index pairs before extracting keys. Uses the system policy by default or the selected provider for `workspace.sort_by_cached_key(&mut rows, key)`. Failure drops the partial cache before any permutation. |
| `sort_stable_by_key` on a list or exclusive view | Tests adjacent keys first. Already ordered input (including zero or one row) needs no workspace. Once an inversion is found, the runtime checks the size for half the rows, rounds to aligned words, and reserves an ordinary system-backed scratch vector. This happens **even for a selected list**. Workspace refusal leaves every row in place, although the key may already have run. |

`workspace.sort_stable_by_key(&mut rows, key)` uses the same merge and ordered-input scan, but the temporary aligned block belongs to `workspace`. The runtime borrows the provider before inspecting the descriptor. No selected owner escapes the call. Both ordinary stable entry points in `plenty-runtime/src/aggregates.rs` delegate to
`Rows::sort_stable_rows_by` in `plenty-runtime/src/entries/sort.rs`.
Merge scratch temporarily holds moved rows, not copies of their nested
owners. Those rows return to the list or view before scratch is freed;
a later key error can leave the input partly reordered but does not lose
elements. The [sorting reference](../../facilities/01-builtins/lists.md)
describes the ordering and callback contracts.

## Owning slices and their non-owning lookalikes

`src/frontend/slices.rs` dispatches on the receiver, not just the syntax.
`out.slice(&xs, ...)` and runtime bracket paths compute `(first, step, count)`
with `slice_positions`, not a heap list of positions. `list(v)`
instead reads a contiguous range whose bounds are already part of the view.

| Surface | Destination, nested data and failure |
| --- | --- |
| List brackets `xs[a:b:k]` | `ListSlice` → `try_list_slice_stepped`: ordinary list reserved for the selected count. Only adjacent rows whose elements own nothing and have no inline payload copy in bulk. Typed insertion gathers other rows and gives inline payloads destination-local addresses. Managed elements use `try_copy_into(..., Ordinary)` in their final rows. On failure the current slot is cleared and the guard drops the initialized prefix. Source is only read. |
| `out.slice(&xs, start, stop, step)` | `__allocator_list_slice` → `ALLOCATOR_LIST_SLICE` → `try_view_slice_stepped(..., Selected)`. Reserves for the selected count; even an empty list gets selected bookkeeping and object storage. Managed rows use the same destination recursively for new boxes and collections; text and `Shared` leaves can retain their backing. Provider refusal unwinds partial rows and storage without changing `xs` or trying another provider. |
| List method `xs.slice(a, b)` | Opcode 45 → `try_list_slice`: clamp and reserve an ordinary result list before any transfer. Retain non-affine elements; for affine elements the receiver must be a unique temporary. Move the selected elements **with their existing backing** and let temporary cleanup drop the rest (all on failed reserve). Not bracket deep-copy semantics. |
| Selected `list(v)` for shared handles | Selected list capacity for the view length, then one `share()` per position. No temporary list or new payload backing. Release drops the shares and returns list storage to its provider. |
| Selected `list(v)` for copyable elements | Reserve the result and copy each element using the current allocator. Failure drops the initialized prefix. |
| Ordinary list-view materialization | `view_slice` constructs an adjacent subview; `view_copy` / `view_share` in `src/frontend/view_methods.plenty` create an ordinary empty list, reserve and append `copy(element)?` or `element.share()`. Partial lists drop on error, the view is only read. No explicit step here; for a byte view choose `list(&v[a:b])?` or extend a `Bytes`. |
| `str.slice(a, b)`, text brackets and text-view copies | In `plenty-runtime/src/strings.rs`, the method uses `try_slice` / `scalar_range`; brackets use `try_stepped_slice`. For adjacent scalars copy the UTF-8 interval; for strided ASCII gather bytes, otherwise count encoded bytes and fill the final output in forward or reverse order. Short results can be inline; no gathered-character buffer. A view's `[:]` uses `TEXT_VIEW_COPY` in `aggregates/text_views.rs`; bounded/stepped copies use `try_stepped_slice_range` via `aggregates/text_ranges.rs` (both under `plenty-runtime/src/`). Only the owned text can require allocation; failure preserves the input. |
| `out.join_text_stream(separator, source)` | The Plenty loop appends each separator and piece to selected packed `Bytes` scratch. Opcode 672 finishes those bytes into inline text or one independent selected block. Scratch grows and releases through `out`; no list of strings or system fallback. |
| `out.join_text(separator, parts)` | Opcode 671 scans a borrowed `&[str]` twice: check the full byte and scalar counts, then copy directly to inline text or one retained provider block. No list of pieces, intermediate text, or generator scratch buffer. |
| `source.removeprefix(prefix)`, `source.removesuffix(suffix)` | Test the borrowed range with `startswith` or `endswith`, then copy the retained range with `out.slice_text`. No intermediate owned text, including for empty or unmatched affixes. |
| `source.splitlines(keepends=False)` | Opcode 679 counts lines with the ordinary line iterator, reserves the selected list, then copies each line inline or into selected storage. Partial construction uses the same cleanup as selected field splitting. |
| `source.split()` / `source.split(separator)` | Opcodes 678 (Unicode whitespace) and 677 (literal separator) reuse the native field iterators: count fields, reserve the selected list, then copy each field inline or into one selected text block. Native ownership guards release the initialized prefix on refusal; no intermediate field list or system fallback. |
| `source.lower()`, `source.upper()` | Opcode 676 counts bytes and scalars after Unicode mapping, then encodes directly into inline text or one retained provider block. No intermediate string or system fallback. |
| `source.strip()`, `source.lstrip()`, `source.rstrip()` | Opcode 675 selects the ends in the ordinary Unicode trimming walk. Copy the retained UTF-8 range into inline text or one provider block, without scratch or fallback, even if the input is unchanged. |
| `out.replace_text(source, old, new)` | Opcode 674 counts literal matches and checks byte and scalar lengths before copying directly into inline text or one retained provider block. No temporary match list, fallback, or sharing of unmatched long inputs. |
| `source.repeat(count)` | Opcode 673 checks repeated byte and scalar lengths, then doubles the initialized prefix inside the final result. Up to seven bytes stay inline; larger results use one retained provider block without scratch or fallback. Ordinary repetition uses the same fill with system storage. |
| `out.concat_text(left, right)` | Opcode 670 → `strings::try_concat_range_in`. Check combined byte and scalar lengths. Copy both borrowed ranges directly into the inline result or one retained provider block; no intermediate text or fallback. Ordinary view concatenation uses the same builder with system storage. |
| `out.slice_text(view, start, stop, step)` | Opcode 668 → `strings::try_stepped_slice_range_in`. Use the bracket scalar walk on the borrowed UTF-8 range. Up to seven encoded bytes are inline, otherwise `try_build_in` requests one checked block for the private prefix, ABI-compatible text header and trailing bytes. Header destruction moves out the block for release; its retained provider can run code. No fallback, gathered indices or intermediate text. |
| `bytes` literal / `Bytes` brackets | `BytesOp::SliceLiteral` / `Slice` → `BYTES_SLICE` in `src/bytes.rs`. `plenty-runtime/src/aggregates/byte_storage.rs`: `create(count)` reserves ordinary vector storage before allocating the header; if the header fails the vector drops. Copy or gather directly into that buffer and wrap it as `Bytes`. Source is only read. |
| `out.slice_bytes(view, start, stop, step)` | `__allocator_bytes_slice` → `ALLOCATOR_BYTES_SLICE` → `byte_storage::slice` with the output allocator. Normalize against the view length; copy the adjacent range or gather directly into the final packed rows, without a temporary list or index buffer. `byte_storage/buffer.rs::create_in` requests payload for the selected count (none if empty), then the owner, both through the provider. Object refusal releases provisional backing. The owner retains the provider for growth and release; a refused growth leaves the old bytes intact. No fallback. |
| Byte replacement | `std.bytes.replace` uses the current selection for its output buffer. |
| Byte join | `std.bytes.join` uses the current selection for its output buffer. |
| Lossy byte view to text | Ordinary `Bytes.to_text_lossy` and its range form use system scratch for malformed input. `out.decode_text_lossy(view)` measures valid runs and replacement characters, then writes those same fragments directly to inline text or one selected block. Neither path through the selected decoder needs a scratch allocation. |
| UTF-8 byte view to text | `out.decode_text(view)` scans the borrowed range without scratch. Invalid UTF-8 returns before allocation; valid input uses inline text or one independent selected block via the text finisher. No temporary `Bytes` or system retry. |
| Byte splitting | `std.bytes.split` and `split_whitespace` select both the result list and individual fields. Refusal unwinds the partial result. |
| `Bytes.slice(start, stop)` | `stdlib/std/bytes.plenty`: check `0 <= start <= stop <= len` (trap, not a clamped slice), `__bytes_new(width)?`, then `__bytes_append` from a borrowed byte range. Allocation errors do not change the source. |
| Named `clist` brackets | `ClistOp::Slice` → `slice` / `reserve` in `plenty-runtime/src/aggregates/clist.rs`. Reserve one `Columns` allocation for a nonempty result; copy one contiguous interval or gather strided primitive rows **per column**. Empty result can be null. Failed reserve leaves the source unchanged. |
| `rows[start:stop:step]?` inside `with use(&out):` | `ALLOCATOR_CLIST_SLICE` → `clist::slice` normalizes bounds and copies or gathers directly into the final typed columns. One selected block contains the provenance prefix, header and all columns. Even an empty result requests a header; no heap scratch. Growth requests a replacement from the same provider, copies live columns and publishes before releasing the old block. Refusal preserves length, capacity and data, without fallback. |
| Adjacent borrowed ranges | `&xs[a:b]`, allowed exclusive ranges and subviews lend existing storage; `&s[a:b]` lends UTF-8 by scalar bounds. No new owner, nested duplication or allocation-error result for the loan. |
| Tuple brackets | `tuple_slice` computes literal positions in the frontend and projects non-affine components to an inline tuple (or unit). No runtime position buffer, allocator or `Result`. |

Tests:

- **Ordinary slices and views:** `tests/test_slice_syntax.rs`,
  `tests/test_slicing.rs`, `tests/test_slice_views.rs`, `tests/test_str_views.rs`,
  and `tests/test_std_bytes.rs`.
- **Selected slices and splits:** `tests/test_std_alloc_{slice,copy_view,slice_text,slice_bytes,split_bytes,slice_clist}.rs`,
  `plenty-runtime/src/aggregates/allocator_owners/tests/list_slice.rs`, and
  `plenty-runtime/src/aggregates/byte_storage/tests/selected.rs`.
