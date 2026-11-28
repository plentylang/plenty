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

## SQLite BLOB result copies

[`Statement.blob`](../../stdlib/sqlite.md) reads the current SQLite column and
copies its bytes into a new ordinary Plenty owner. In
`plenty-runtime/src/aggregates/sqlite.rs` the column read and `from_slice` copy
run under the connection lock; neither advances the statement. Refusing this
result allocation tests Plenty storage, not SQLite's C-allocated workspace.

`blob_append` measures the BLOB under the connection lock, releases that lock before growing the caller’s buffer, and obtains the column pointer under lock to copy the suffix. No SQLite pointer spans a provider callback. Neither step allocates an ordinary Plenty result. Measuring a zeroblob does not expand it. SQLite may materialize it internally when copying, after the destination has accepted growth.

`Statement.text_in` measures valid UTF-8 and its scalar count under the connection lock. With the lock released, it allocates final text storage, then reacquires the current column to fill it. Neither a SQLite pointer nor the lock spans an allocator callback. Inline text has no provider request; non-inline text has no intermediate Plenty owner.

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

## JSON reader refill

[`read_event`](../../stdlib/json.md) resizes the decoder's ordinary input window
before calling the reader. Refusal does not advance the stream; a successful
read can advance it one byte past the input limit to distinguish overflow from
EOF. Neither error rolls back earlier reads.

## JSON tree output: encoder storage versus writer storage

`std.json.write_value` borrows the tree and builds the complete representation
before calling the writer. For `{"k":["a\nb"]}`, the encoder owns two
ordinary byte buffers: the pending JSON bytes and a nesting stack. The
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
This trace covers tree writing, not typed serialization hooks.

## Base64: packed result or text staging

The eight `base64_*` and `base64url_*` [codec functions](../../stdlib/encoding.md#codecs)
share `encode64` and `decode64` in `stdlib/std/encoding.plenty`. The `url` flag
changes alphabet and padding, not storage policy. Neither helper takes a
destination. There is no writer, user callback, or foreign codec workspace:
`symbol`, `sextet` and `symbol_at` use scalar arithmetic on borrowed bytes.
This trace excludes MIME wrapping, PEM and custom alphabets.

| Public operation | Before return | What escapes on success |
| --- | --- | --- |
| `_encode(source: &[u8])` | `base64_capacity` checks the expanded size; `encode64` reserves it once and `emit` calls `Bytes.push` within capacity. | The filled ordinary `Bytes`; no second buffer. |
| `_decode(source: &[u8])` | `decode64` checks length, discounts trailing padding for standard Base64, then reserves the exact decoded size **before** checking symbols and unused bits. `emit` fills that buffer. | The ordinary decoded `Bytes`. A late error drops the partly filled buffer. |
| `_from_text(text: &strview)` | `text.as_bytes()` lends the UTF-8 range directly to `decode64`. | Same as `_decode`; no input copy. |
| `_text(source: &[u8])` | The `Bytes` from `encode64` is **staging**. `Bytes.to_text` borrows it via `text_in` / `__bytes_to_text`; the runtime copies its ASCII bytes into text. | Only the `str`: up to seven bytes inline, otherwise one ordinary text block. The staging owner dies on success or refusal. |

`append_base64` differs from the returning codecs: it checks the padded size, reserves the entire suffix on the existing destination and emits directly. Empty or already-reserved output needs no new allocation. `Allocator.bytes_with_capacity(n)` constructs an empty selected owner and reserves its backing through that owner; refusal releases provisional storage.

For `base64_decode_append(source, &mut target)`, a target containing `H:`
receives `hello` from `aGVsbG8=`. With spare capacity the decoder writes in
one pass and truncates back to the original length on a late error.
With insufficient capacity it validates all input before requesting growth.
Thus `aGVsbG9=` reports `NonCanonical(6)` without an allocator request or
change to bytes, length or capacity. Only valid input that needs growth is
scanned twice. The ordinary returning decoder still reserves before validation
of the symbols.

One logical `Bytes` is not one allocation. `std.bytes.with_capacity` calls
`__bytes_new`; opcode 170 in `plenty-runtime/src/aggregates/byte_storage.rs`
calls `create`, reserving `Vec<u8>` backing before allocating the `Storage`
owner. Empty output needs the owner but no payload block. Owner refusal drops
the provisional vector; last release calls `destroy` to drop the vector and
free the owner. `plenty_bytes_push` needs no growth with space remaining.
For text, `to_text` in the same file handles inline ASCII or calls
`strings::try_from_utf8` (`plenty-runtime/src/strings.rs`). `lifted` propagates
text allocation failure as `EncodingError.Allocation`, as the codec does for
byte allocation. Neither path retries with another allocator.

A selected **source** does not select the result. An allocator can copy the
completed buffer with `slice_bytes`, or finalize encoded ASCII directly with
`decode_text`; neither selects the codec's original `Bytes`. The missing step
is choosing that exact-size owner and backing at construction, not choosing a
writer or changing the UTF-8 finisher.

`tests/test_std_encoding.rs` exercises capacity arithmetic, exact-size results,
refusal of backing, owner and long text, and release on late rejection. Under
`runtime-checks`, `base64_text_stages_bytes_even_for_an_inline_result` gives
both variants the same five input bytes: two allocations suffice for seven
unpadded symbols, but not for the eight-symbol padded string.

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

| Field written to an existing formatter | What happens before the writer receives it |
| --- | --- |
| Plain signed integer, `f"{n}"` | Lowering calls `Formatter.integer`. It computes the sign and magnitude, then `unsigned` emits one inline digit at a time through `text`. There is no separate decimal string or digit buffer. The formatter can still need scratch and writer capacity. This is not the path for every numeric spec. |
| Nested list of strings, no hooks, `f"{rows}"` | `std.fmt.represent` first calls `str.repr`. Runtime opcode 110 recursively writes the brackets, separators and quoted string elements into **one system render buffer**, not a string per row. It finishes that buffer and copies the spelling to inline or system text. Only then does `output.text` write it using the outer formatter. Even the short spelling `[[]]` needs rendering scratch. A render refusal occurs before any bytes of this field are sent; it does not undo earlier fields. With `output.format_in(&scratch, f"{rows}")`, opcode 682 uses the same recursive render walk without hooks, but grows its byte block and finishes non-inline field text through `scratch`, not the system. |
| User-defined `display`, `f"{item}"` versus `f"{item:>12}"` | With no spec, the generated caller passes the existing formatter to the hook. Writes use that formatter; allocations explicitly made inside the hook follow the hook's own code. With a width, the compiler instead invokes the hook **once** into a private ordinary string formatter, finishes its text, then pads it through the outer formatter. The inner scratch, cursor and non-inline text are system-backed even if the outer formatter is selected. With `out.format_in(&scratch, f"{item:>12}")` the same helper instead uses `string_formatter_in` and `finish_in` with the field allocator. Padded `!a` also selects the escaped spelling. The destination still applies layout and writes with its own resources. |

Nested hooks differ from a top-level streaming hook: a list element's
`debug` adapter returns a spelling to the runtime renderer, which appends
it to the aggregate's buffer. With `format_in`, both the walk and each nested
adapter use field scratch (including a large inline receiver slot if needed,
the private formatter and its non-inline text). Refusal or hook error releases
staged storage without exposing a prefix. Layout does not replay the hook.
Allocations requested by the callback itself are independent. Padded quoted **plain text** needs no private collector: `debug_text_spec` measures the escaped spelling using inline pieces. For a complete body the collected formatter reuses its own scratch and submits one write; streaming or precision-cut output writes visible scalars. Fill and cursor growth use the existing formatter. Without a spec, `debug_text` writes directly.

Trace: `src/frontend/fstrings.rs` (template and field lowering, method
adapters), `stdlib/std/fmt.plenty` (integer, representation and collector
helpers), and `plenty-runtime/src/aggregates.rs` (`render`, `format` and
opcode 110). The [B13 checklist](../../../backlog.md#b13-coverage-checklist)
records the remaining work.

## Packed byte case and strip copies

Ordinary `std.bytes.lower` and `upper` copy with `from_bytes` and map ASCII in
that buffer. `strip`, `lstrip` and `rstrip` scan borrowed input and construct
ordinary `Bytes` from the surviving range (or return a new empty buffer).

The corresponding `Allocator.*_bytes` methods in `stdlib/std/alloc.plentyi`
use [`slice_bytes`](#owning-slices-and-their-non-owning-lookalikes) for their
only allocation. Case conversion edits the selected copy; trimming computes
indices by testing membership in the borrowed set, then copies only the
surviving range. Neither needs a materialized set, temporary list or text.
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

Evidence distinguishes three boundaries:

1. `tests/test_fallible_copy.rs`: `failed_dictionary_value_copy_releases_the_pending_key_and_prior_entries`
   and `immutable_values_and_inactive_owned_variants_copy_without_allocating`
   exercise the ordinary path.
2. `plenty-runtime/src/aggregates/allocator_owners/tests/recursive_copy.rs`:
   `recursive_copy_routes_allocations_retains_leaves_and_unwinds_each_failure`
   calls the selected walker **directly**. With the source provider closed to
   new requests, it rejects each of 21 result allocations, checks releases,
   lookups and shared reference counts, then checks independence on success.
   `selected_copy_entry_relocates_inline_variant_before_copying_its_box`
   separately calls the native opcode.
3. `tests/test_std_alloc_copy.rs`: `selected_copy_reads_typed_references_and_returns_inline_results`
   uses the public wrapper with a zero-budget provider;
   `inline_copy_requires_no_heap_scratch` also forbids ordinary allocation.
   `selected_copy_on_worker_unwinds_nested_failure_and_retains_only_shared_content`
   checks the provider's `CapacityOverflow`, partial releases, a later successful
   copy, and the shared atomic after source destruction. These are compiled calls,
   not direct walker tests.

## Dictionary key views and independent results

| Surface | Lowering and allocation site | Failure / source |
| --- | --- | --- |
| `d.keys()` and observations | `CollectionOp::KeyView` in `src/codegen/collections.rs` forwards the dictionary reference. Iteration, length, membership, equality (`src/frontend/operators.rs`) and set relationships require no snapshot. | Loan, no result allocation. `values()` and `items()` also project existing storage. Mutating filters are not independent results. |
| `keys.to_set()` | `KeyViewToSet` → `KEY_VIEW_TO_SET` → `try_members_copy(..., Ordinary)`. Allocates a set of keys, not a dictionary, and does not duplicate values. Matching sequential layouts can reuse the hash information by copying buckets. | Reserves for the source length before copying. On failure drops initialized output, not the dictionary. |
| `out.to_set(keys)` | `Allocator.to_set` → `__allocator_key_view_to_set` → `ALLOCATOR_KEY_VIEW_TO_SET` → `try_key_view_to_set_in` → `try_members_copy(..., Selected)`. Same member walk as `keys.to_set()`, but the result owner and hash backing (or just the finite-set owner) use `out`. The result descriptor is `set[K]`, not `dict[K, V]`. | Copies only keys from the borrowed dictionary. Provider refusal releases partial storage and returns its `AllocError`, without changing keys or values. |
| Ordinary union, intersection, difference, symmetric difference involving a key view | `src/frontend/collections.rs` lowers set-like method operands; `src/codegen/collections.rs` passes `KeySetAlgebra` a **set-of-keys** result descriptor. `KEY_VIEW_*` → `try_set_algebra` → `try_set_algebra_with(..., Ordinary)`. | View/view or matching set/view (either order). Counts result members and reserves before copying. On error both inputs remain unchanged. |
| `out.union(left, right)` and its three algebra siblings | Trusted direct calls specialize the wrapper for shared sets and/or key views. `ALLOCATOR_SET_*` → `try_set_algebra_in` → `try_set_algebra_with(..., Selected)`. The compiler supplies the **result** `set[K]` descriptor independently of both input descriptors. | Borrows and probes keys in place; no input conversion or dictionary value copies. The selected provider pays for the independent result and any new key storage. Refusal unwinds partial output and preserves both sources, without fallback. |
| `d.keys_snapshot()` / `values_snapshot()`; `d.into_keys()` / `into_values()` | Separate dictionary **list** results: `TryKeys` / `TryValues` → `try_dictionary_snapshot`. Reserves ordinary list storage for all entries before retaining or transferring in insertion order. | Borrowed snapshots retain non-affine elements. An affine projected element must be transferred from a unique temporary or consumed dictionary, not duplicated from a borrow. `into_*` consumes the dictionary even if reserve fails; it does not return it. |

Independent key sets require duplicable keys; there is no implicit `set(view)`
or `list(view)` conversion. `try_push_members` retains simple keys, duplicates eligible affine keys in the
final row, or inserts bits for a finite set. Where layouts permit, the **result
table** temporarily indexes source slots and unused result value slots hold
known hashes; there is no separate scratch collection. The temporary index is
cleared before building the final index or rolling back.

Evidence: `tests/test_dictionary_views.rs` (`observations_never_allocate_and_algebra_failure_preserves_source`,
`tuple_key_views_compare_and_materialise_keys_with_independent_value_types`,
`each_algebra_allocation_can_fail_without_changing_either_source`,
`into_keys_allocation_failure_consumes_and_drops_affine_values_once`);
`tests/test_dictionary_snapshots.rs` (`each_snapshot_allocation_can_fail_and_retry`).

For selected algebra, `plenty-runtime/src/aggregates/allocator_owners/tests/set_algebra.rs`
checks result descriptors, provider routing and rollback, and that mixed calls
read keys without reading dictionary values. `tests/test_std_alloc_set_algebra.rs`
covers the public calls, including operand order, matching key types, local
loans, refusal and result lifetime.

For selected conversion, `plenty-runtime/src/aggregates/allocator_owners/tests/key_view_to_set.rs`
refuses each hash-result allocation, checks source lookups and value cleanup,
and exercises the native opcode with a finite-set descriptor.
`tests/test_std_alloc_key_view.rs` exercises the **public method** with a named
view and a direct `keys()` projection, including a scoped worker, provider
failure and growth after the source and allocator handle are dropped.

**Consuming into selected storage.** For keys, reserve `len(d)` slots with `out.list_with_capacity[K]` and append each key from `for key in d` (owned dictionary, not a view). No ordinary key snapshot is needed. Values drop with the source; if reservation fails in a function taking the dictionary by value, all its keys and values drop.

`out.into_values(d)` uses `ALLOCATOR_INTO_VALUES` to run the same reservation and insertion-order transfer as ordinary `into_values`, with `CopyDestination::Selected` for the result list. No scratch list or nested copy is needed. The wrapper owns the dictionary and drops it on every exit.

## Consuming a list: destination growth versus new storage

- `dst.extend(src)`: `Collection::try_extend` reserves the additional row count against **dst** before appending entries. Sufficient capacity means zero requests. Refusal consumes and drops the entire source but leaves the destination unchanged. The source releases its own list storage; transferred fields retain their backing. No merge scratch or independent result.
- `temporary.slice(start, stop)`: the [owning slice inventory](#owning-slices-and-their-non-owning-lookalikes) describes its system-backed outer result. A caller can instead reserve a selected list for the clamped count and iterate the owned source, appending only matching indices. This moves affine rows directly; no staging list or deep copy. The loop owns the input even when reservation fails if the enclosing function takes it by value. It implements only the bounds the caller actually normalizes.

## List ordering: result versus workspace

| Operation | Who pays |
| --- | --- |
| `sorted(items)` | Makes an ordinary copy and sorts it. For an independently owned, naturally ordered result in selected storage, use `mut result = out.copy(&items)?` then `result.sort()`. Only the copy needs an allocator; existing shared leaves need not move. |
| `sort` and `sort_by_key` on a list or exclusive view | Reorder existing rows in place, with no heap workspace for the sort itself. Neither operation changes the allocating owner. A key callback can still allocate or fail under its own policy. |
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
with `slice_positions`, not a heap list of positions. `out.copy_view(v)`
instead reads a contiguous range whose bounds are already part of the view.

| Surface | Destination, nested data and failure |
| --- | --- |
| List brackets `xs[a:b:k]` | `ListSlice` → `try_list_slice_stepped`: ordinary list reserved for the selected count. Only adjacent rows whose elements own nothing and have no inline payload copy in bulk. Typed insertion gathers other rows and gives inline payloads destination-local addresses. Managed elements use `try_copy_into(..., Ordinary)` in their final rows. On failure the current slot is cleared and the guard drops the initialized prefix. Source is only read. |
| `out.slice(&xs, start, stop, step)` | `__allocator_list_slice` → `ALLOCATOR_LIST_SLICE` → `try_list_slice_stepped(..., Selected)`. Reserves for the selected count; even an empty list gets selected bookkeeping and object storage. Managed rows use the same destination recursively for new boxes and collections; text and `Shared` leaves can retain their backing. Provider refusal unwinds partial rows and storage without changing `xs` or trying another provider. |
| List method `xs.slice(a, b)` | Opcode 45 → `try_list_slice`: clamp and reserve an ordinary result list before any transfer. Retain non-affine elements; for affine elements the receiver must be a unique temporary. Move the selected elements **with their existing backing** and let temporary cleanup drop the rest (all on failed reserve). Not bracket deep-copy semantics. |
| `out.share_view(v)` | Selected list capacity for the view length, then one `share()` per position. No temporary list or new payload backing. Release drops the shares and returns list storage to its provider. |
| `out.copy_view(v)` | `Allocator.copy_view` in `stdlib/std/alloc.plentyi` constructs a selected `list_with_capacity[T](len(v))`, then appends `out.copy(element)?` for each borrowed element. The view iterator reads both packed-byte and list-backed `&[u8]`; neither requires a temporary input list. New nested owners use the selected provider. A refusal drops the initialized prefix and list storage without modifying the source or retrying elsewhere. |
| Ordinary list-view materialization | `view_slice` constructs an adjacent subview; `view_copy` / `view_share` in `src/frontend/view_methods.plenty` create an ordinary empty list, reserve and append `copy(element)?` or `element.share()`. Partial lists drop on error, the view is only read. No explicit step here; for a byte view choose `list(&v[a:b])?` or extend a `Bytes`. |
| `str.slice(a, b)`, text brackets and text-view copies | In `plenty-runtime/src/strings.rs`, the method uses `try_slice` / `scalar_range`; brackets use `try_stepped_slice`. For adjacent scalars copy the UTF-8 interval; for strided ASCII gather bytes, otherwise count encoded bytes and fill the final output in forward or reverse order. Short results can be inline; no gathered-character buffer. A view's `[:]` uses `TEXT_VIEW_COPY` in `aggregates/text_views.rs`; bounded/stepped copies use `try_stepped_slice_range` via `aggregates/text_ranges.rs` (both under `plenty-runtime/src/`). Only the owned text can require allocation; failure preserves the input. |
| `out.join_text_stream(separator, source)` | The Plenty loop appends each separator and piece to selected packed `Bytes` scratch. Opcode 672 finishes those bytes into inline text or one independent selected block. Scratch grows and releases through `out`; no list of strings or system fallback. |
| `out.join_text(separator, parts)` | Opcode 671 scans a borrowed `&[str]` twice: check the full byte and scalar counts, then copy directly to inline text or one retained provider block. No list of pieces, intermediate text, or generator scratch buffer. |
| `out.removeprefix_text(source, prefix)`, `out.removesuffix_text(source, suffix)` | Test the borrowed range with `startswith` or `endswith`, then copy the retained range with `out.slice_text`. No intermediate owned text, including for empty or unmatched affixes. |
| `out.splitlines_text(source, keepends=False)` | Opcode 679 counts lines with the ordinary line iterator, reserves the selected list, then copies each line inline or into selected storage. Partial construction uses the same cleanup as selected field splitting. |
| `out.split_text(source)` / `out.split_text(source, separator)` | Opcodes 678 (Unicode whitespace) and 677 (literal separator) reuse the native field iterators: count fields, reserve the selected list, then copy each field inline or into one selected text block. Native ownership guards release the initialized prefix on refusal; no intermediate field list or system fallback. |
| `out.lower_text(source)`, `out.upper_text(source)` | Opcode 676 counts bytes and scalars after Unicode mapping, then encodes directly into inline text or one retained provider block. No intermediate string or system fallback. |
| `out.strip_text(source)`, `out.lstrip_text(source)`, `out.rstrip_text(source)` | Opcode 675 selects the ends in the ordinary Unicode trimming walk. Copy the retained UTF-8 range into inline text or one provider block, without scratch or fallback, even if the input is unchanged. |
| `out.replace_text(source, old, new)` | Opcode 674 counts literal matches and checks byte and scalar lengths before copying directly into inline text or one retained provider block. No temporary match list, fallback, or sharing of unmatched long inputs. |
| `out.repeat_text(source, count)` | Opcode 673 checks repeated byte and scalar lengths, then doubles the initialized prefix inside the final result. Up to seven bytes stay inline; larger results use one retained provider block without scratch or fallback. Ordinary repetition uses the same fill with system storage. |
| `out.concat_text(left, right)` | Opcode 670 → `strings::try_concat_range_in`. Check combined byte and scalar lengths. Copy both borrowed ranges directly into the inline result or one retained provider block; no intermediate text or fallback. Ordinary view concatenation uses the same builder with system storage. |
| `out.slice_text(view, start, stop, step)` | Opcode 668 → `strings::try_stepped_slice_range_in`. Use the bracket scalar walk on the borrowed UTF-8 range. Up to seven encoded bytes are inline, otherwise `try_build_in` requests one checked block for the private prefix, ABI-compatible text header and trailing bytes. Header destruction moves out the block for release; its retained provider can run code. No fallback, gathered indices or intermediate text. |
| `bytes` literal / `Bytes` brackets | `BytesOp::SliceLiteral` / `Slice` → `BYTES_SLICE` in `src/bytes.rs`. `plenty-runtime/src/aggregates/byte_storage.rs`: `create(count)` reserves ordinary vector storage before allocating the header; if the header fails the vector drops. Copy or gather directly into that buffer and wrap it as `Bytes`. Source is only read. |
| `out.slice_bytes(view, start, stop, step)` | `__allocator_bytes_slice` → `ALLOCATOR_BYTES_SLICE` → `byte_storage::slice` with the output allocator. Normalize against the view length; copy the adjacent range or gather directly into the final packed rows, without a temporary list or index buffer. `byte_storage/buffer.rs::create_in` requests payload for the selected count (none if empty), then the owner, both through the provider. Object refusal releases provisional backing. The owner retains the provider for growth and release; a refused growth leaves the old bytes intact. No fallback. |
| Byte replacement | Ordinary `std.bytes.replace` writes to a system buffer. `out.replace_bytes` writes directly to a selected packed owner, growing it as matches are processed. No scratch buffer or fallback; refusal unwinds the owner. |
| Byte join | Ordinary `std.bytes.join` writes to a system buffer. `out.join_bytes` writes directly to a selected packed owner, reserving once after preflighting the length. No scratch buffer or fallback; refusal unwinds the owner. |
| Lossy byte view to text | Ordinary `Bytes.to_text_lossy` and its range form use system scratch for malformed input. `out.decode_text_lossy(view)` measures valid runs and replacement characters, then writes those same fragments directly to inline text or one selected block. Neither path through the selected decoder needs a scratch allocation. |
| UTF-8 byte view to text | `out.decode_text(view)` scans the borrowed range without scratch. Invalid UTF-8 returns before allocation; valid input uses inline text or one independent selected block via the text finisher. No temporary `Bytes` or system retry. |
| Byte splitting | Ordinary `std.bytes.split` and `split_whitespace` append `from_bytes` copies to an ordinary list. `out.split_bytes` and `out.split_whitespace_bytes` scan borrowed bytes, construct the list with `out.empty_list[Bytes]()` and append each `out.slice_bytes` result, including empty fields. No intermediate ranges list or system scratch. Refusal unwinds the field under construction and list prefix without retry; list and field growth and destruction use their retained provider. |
| `Bytes.slice(start, stop)` | `stdlib/std/bytes.plenty`: check `0 <= start <= stop <= len` (trap, not a clamped slice), `__bytes_new(width)?`, then `__bytes_append` from a borrowed byte range. Allocation errors do not change the source. |
| Named `clist` brackets | `ClistOp::Slice` → `slice` / `reserve` in `plenty-runtime/src/aggregates/clist.rs`. Reserve one `Columns` allocation for a nonempty result; copy one contiguous interval or gather strided primitive rows **per column**. Empty result can be null. Failed reserve leaves the source unchanged. |
| `out.slice_clist(&rows, start, stop, step)` | `ALLOCATOR_CLIST_SLICE` → `clist::slice` normalizes bounds and copies or gathers directly into the final typed columns. One selected block contains the provenance prefix, header and all columns. Even an empty result requests a header; no heap scratch. Growth requests a replacement from the same provider, copies live columns and publishes before releasing the old block. Refusal preserves length, capacity and data, without fallback. |
| Adjacent borrowed ranges | `&xs[a:b]`, allowed exclusive ranges and subviews lend existing storage; `&s[a:b]` lends UTF-8 by scalar bounds. No new owner, nested duplication or allocation-error result for the loan. |
| Tuple brackets | `tuple_slice` computes literal positions in the frontend and projects non-affine components to an inline tuple (or unit). No runtime position buffer, allocator or `Result`. |

Evidence by path:

- `tests/test_slice_syntax.rs`: `list_slices_copy_owned_elements_and_share_handles`,
  `every_slice_allocation_failure_returns_err_and_keeps_the_source`,
  `clist_slice_allocation_failure_returns_err_and_keeps_the_source`,
  `tuple_slices_select_components_at_compile_time`.
- `tests/test_slicing.rs`: `temporary_slice_transfers_selected_owners_and_cleans_every_failure`
  and `string_slices_allocate_only_the_final_string_and_recover_on_failure`.
- `tests/test_slice_views.rs`: `views_add_no_allocations` versus
  `view_copies_recover_from_failure_mid_copy`;
  `tests/test_str_views.rs`: `as_bytes_allocates_nothing_and_direct_view_copy_reports_failure`.
- `tests/test_std_alloc_copy_view.rs`: public method on empty and nonempty ranges,
  packed bytes and list-backed bytes; partial nested-copy refusal on a worker,
  retained growth after source and handle drop, and compile-time rejections.
- `tests/test_std_alloc_slice_text.rs`: scalar bounds, release order, no ordinary
  scratch and refusal at the inline boundary. `selected_text_slices_keep_one_block_until_last_worker_release`
  checks cached text remains usable after source/handle drop and that final
  release on another thread returns the selected block exactly once.
- `tests/test_std_alloc_split_bytes.rs`: explicit and ASCII whitespace semantics,
  refusal during construction, independent inputs, retained empty list and
  field growth, empty-separator validation and no ordinary allocation.
- `tests/test_std_alloc_slice_clist.rs`: mixed widths, caller privacy, selected empty growth on a worker, refusal and direct strided gathering under ordinary allocation failure.
- `tests/test_std_alloc_slice_bytes.rs`: view-relative bounds on packed and
  list-backed inputs, loan end, provider refusal, and no ordinary scratch.
  `plenty-runtime/src/aggregates/byte_storage/tests/selected.rs` checks retained
  growth, rollback and ordinary `BYTES_SLICE` dispatch: the selected source's
  provider receives no request and is destroyed before the ordinary result grows.
- `tests/test_std_bytes.rs`: `ranges_follow_one_rule_without_clamping_or_negative_offsets`
  and `second_allocation_failure_releases_the_first`.

For **selected** list slices, `plenty-runtime/src/aggregates/allocator_owners/tests/list_slice.rs`
checks growth through the retained provider, each refusal in a nested copy,
shared leaves and source independence. It also checks that ordinary brackets do
not inherit a selected source provider. `tests/test_std_alloc_slice.rs` covers
the public method: default and explicit bounds, step refinement, worker loans,
provider refusal and result lifetime.
