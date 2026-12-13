# Completed language and tooling work

[Completed-work index](../completed-work.md) · [Remaining work](../backlog.md)

These records describe delivered subsets and concluded decisions. References
own current contracts; extensions of a mixed B item stay in the backlog.

## Windows trap diagnostics

The compiler test fixture accepts LF and CRLF in the same diagnostic (issue #1089).
On Windows the fatal allocator callback note can end in CRLF even when the trap
and caller lines end in LF. The test still checks the full message, both source
locations and the exit status. Runtime output is unchanged.

## Destructor-only cleanup

A [budget](../design/stdlib/alloc.md#budgets-and-pools) returns storage by
dropping the parent block. The runtime used to visit each integer in that
block after its destructor ran. It now skips field cleanup for a class
whose only cleanup is its destructor (issue #1088). Tests cover observer
counts, disarmed records, nested budgets and refusal followed by reuse.
See the [record release plan](../design/toolchain/02-architecture/values.md).

## Reusable pool links

The [startup pool](../design/stdlib/alloc.md#budgets-and-pools) now keeps
each free slot’s three link words after handing out its block (issue #1087).
When a block returns, the pool overwrites those words. Only a new peak
number of free blocks needs to initialize another triple. The pool still
reserves 88 bytes per slot at startup. Tests exercise mixed classes, moving
a chain’s head and middle, exhaustion and reuse without allocation.

## Inline block moves

The compiler now moves `ByteBlock` through `Option` and `Result` without
calling the runtime payload copier (issue #1083). The same applies
to the raw array returned by the allocation primitive. Neither layout
contains addresses into itself. The destructor still runs on release.
See [budget and pool costs](../design/stdlib/alloc.md#budgets-and-pools)
and the comparison in `experiments/kernels/block-moves/`.

## Recoverable list insertion

[Builtin list insertion](../design/facilities/01-builtins/lists.md#insertion)
now checks the position before growth and returns the unused value in
`IndexError.OutOfRange` (issue #1084). Fixed and static lists share this
prelude type through `std.alloc`. Allocation failure still drops the
submitted value. Tests cover boundary positions, unchanged contents,
ownership and allocation refusal.

## Book navigation and installation

The [setup guide](../tutorial/00-setting-up.md) gives the archive installation steps,
and the [installation reference](../design/toolchain/01-building/installing.md#requirements)
maintains platform requirements and Linux linker packages.

## Automatic Neovim indentation

The [Neovim runtime](../design/toolchain/01-building/neovim.md#indentation)
adds indentation for suite bodies, conditional clauses, match arms, and
bracket continuations. Headless checks exercise typing and reindentation
without syntax highlighting. When more than one enclosing suite could accept
a clause, the script uses the current indentation as a hint. Issue #1070
keeps Enter at the indentation of a standalone comment, including after a
section heading outside a nested suite. Headless checks cover the cursor
column and a second Enter across a blank line.

## Nested matches on a compiler worker stack

Issue #1068 reduces the frontend stack used to lower nested matches.
Pattern validation and decision-tree construction finish before the compiler
lowers the case bodies. The existing regression test compiles 62 levels of
nested matches on a 2 MiB worker stack using an unoptimized generic x86-64
compiler with its cache disabled, then checks the executable's output. The
language's nesting limit is unchanged.

## Newtype argument coercion

Issue #1053 adds [`@coerce` on newtypes](../design/language/03-types/classes.md#newtype-argument-coercion).
A function accepting the wrapped value or a shared reference can take an
opted-in wrapper across module boundaries. Field moves and returned borrows
follow the caller's ownership and lifetime rules.

## Operator hook overloads

Classes and enums can select [arithmetic hooks](../design/language/04-expressions/operators.md#signatures-and-resolution) by operand type. A mixed hook can coexist with same-newtype forwarding.

## Reporting new set members

[`set.insert(value)?`](../design/facilities/01-builtins/sets.md#inserting-a-member)
returns whether it added a new member, so a traversal can schedule each value
on its first visit. `set.add(value)?` still yields `()`.

## Values from resource scopes

Issue #1047 lets a [`with` suite](../design/language/08-errors/03-resource-scopes.md)
produce a value for an outer binding, assignment, or return. A file read can
now supply owned text directly. Execution tests cover cleanup before use of
the result, nested managers, early exits and rejection of escaping manager borrows.
Borrow tests cover references selected from outer owners, wrapped entry results,
and generators that borrow through a scope.

## B13 — explicit allocator experiments

### Buffered delimiter reads after refused growth

A counting-provider test verifies that retrying `read_until` on the same reader appends the refused segment once and preserves read-ahead for the following record.

### Bounded reads into selected storage

Native tests for `read_up_to` distinguish refused growth after a short read from successful growth followed by EOF or a reader error. No API change.

### Checked SQLite TEXT with spare blocks

A [checked SQLite field decoder](../design/stdlib/serial.md) can now use a counting provider with spare blocks and registration storage obtained directly from the system allocator. The test reads non-inline text, releases a selected tag rejected by a derived enum decoder, and observes allocation refusal without fallback. Nested block backing, custom bootstrap storage and recursive release still prevent safe rejection; a recursive allocation helper is not entered. No reader-wide allocation policy or runtime representation changed.

### Compiled provider entry frames

The [checked serialization](../design/stdlib/serial.md) budget graph now records each native allocation and release entry, the call to its Plenty wrapper, and argument space. Missing frames and unguarded cycles are not finite bounds. A SQLite TEXT test demonstrates nested release through a second instance of the same preallocated provider. No new custom-provider codec path is admitted by frame accounting alone. When a reject path cannot be bounded, the diagnostic names the function and reports the specific cause, such as an unknown callback or an unavailable native frame.

### Checked system-only SQLite TEXT reads

A [checked decoder](../design/stdlib/serial.md) can now construct a non-inline SQLite TEXT field with a retained system handle when the emitted program has no compiled provider adapters. The compiler skips a code-free allocator use marker and recognizes the native-only TEXT read and handle release. It still rejects unbounded compiled provider cleanup on the fault-reporting path.

### SQLite row reservation before decoding

A [typed SQLite reader](../design/stdlib/sqlite-rows.md) reserves room in the destination before decoding. Growth refusal leaves the fetched row pending without running field decoders. The native runtime can write SQLite TEXT and BLOB into an unpublished row using the destination allocator. A runtime test reads columns in reverse declaration order: BLOB refusal on row six releases its TEXT, preserves five rows, and permits retry on the same statement row. The generated decoder now writes supported implicitly constructed classes directly into the list slot and rolls back just the initialized fields. Compiled tests cover reordered columns, an alias, an absent optional field, BLOB and Base64, retry and skip. The compiler dump verifies field placement instead of a whole-row decode. On the direct path, TEXT, native BLOB and Base64 fields use the destination’s storage policy. A compiled counting provider refuses row six’s BLOB after TEXT succeeds: exactly one release precedes the error, five rows remain visible, and retry produces all seven rows. Starting empty, a separate provider sees three row-buffer allocations for ten two-integer rows. An ordinary destination also works with an unrelated block, dictionary or set provider. Worker joins and nested submissions distinguish those ordinary fields from fields that can retain the provider’s mutex. Using an unproven provider for the destination is still rejected. The field reads retain SQLite handle effects. Stack budgets, direct joins and nested submissions now use the same list-type analysis. A selected `list[i64]` elsewhere in a closed executable does not add callbacks to an ordinary `list[Picture]` row read. Module checks remain conservative about caller-supplied lists. Tests at the 64-field limit cover all-optional text and byte records. Payload helpers translate SQL NULL outside the generated field arms so those records fit the compiler’s local-slot limit. Row placement, reader selection, and the native stack proof share a field classifier; constructor eligibility and safe destruction remain separate checks.

The worker and checked-stack analyses now share [list destination facts](../design/toolchain/02-architecture/allocator-storage.md#list-destination-facts) for list growth, SQLite payload ownership, and partial-row cleanup. The same three passes also share the rules for growth of an existing byte buffer or column list, including the sender-address buffer of a datagram receive. Worker admission and runtime behavior are unchanged. Checked codecs now budget allocation for growth of a selected row list, not for reversing or swapping its rows. The stack proof still includes release of owned operands and their fields.

### Explicit text factory result facts

Worker ownership, nested submission and codegen checks share [explicit text factory result facts](../design/toolchain/02-architecture/allocator-storage.md#explicit-text-factory-results). Join produces text; split can select both list backing and its text fields. Unknown factories retain the conservative list-backing fallback. No change to allocator routing or worker admission is intended.

### SQLite row publication retry

A [typed reader](../design/stdlib/sqlite-rows.md) collecting into a prepopulated selected list preserves five completed appends when its destination refuses growth on the sixth row. A same-reader retry publishes that row exactly once. A later SQLite step error terminates the reader without losing completed rows. This tests the destination's allocator, not a configured field allocator.

### SQLite selected text column reads

[`Statement.text_in`](../design/stdlib/sqlite.md) constructs independent text in the selected allocator; validation, refusal, same-row retry and owner lifetime are tested. Ordinary statement use retains its existing effects.

### SQLite BLOB destination reuse

[Statement.blob_append](../design/stdlib/sqlite.md) copies the current BLOB into caller storage. Counting-provider coverage distinguishes refused growth, same-row retry and capacity reuse.

### SQLite named row collection

[SQLite row readers](../design/stdlib/sqlite-rows.md) derive field mapping from std.serial, retain unpublished rows for retry and respect an existing destination list’s allocator. `Bytes` fields accept native BLOBs directly and retain Base64 TEXT compatibility. Field storage remains ordinary.

### SQLite BLOB retry on the current row

A forced Plenty allocation refusal leaves the current BLOB available for retry. The regression verifies the returned bytes after stepping through a distinct second row to completion.

### Gzip finish after refused writer growth

A one-byte writer and a provider that refuses growth once exercise partial delivery during gzip finalization. Retrying on the same compressor produces the uninterrupted stream byte for byte.

### Streaming gzip destination storage

A counting-provider and reader regression checks that one-byte gzip reads drain pending output into an existing selected range. The [allocation inventory](../design/toolchain/02-architecture/allocation-sites.md#streaming-gzip-into-an-existing-buffer) traces native storage separately.

### JSON reader refill at the input limit

A recording reader distinguishes window allocation refusal, an exact-fit EOF probe, and one byte consumed past the limit. No API change.

### Shared JSON decoder byte set

The decoder borrows its plain ASCII set instead of constructing it for each input. The window, nesting stack, and token scratch remain per decoder.

### Shared JSON escape set

The encoder scans a static byte literal rather than constructing an owned escape set for each document. Pending output and nesting state still use ordinary buffers.

### JSON tree writer allocation audit

[Traced encoder and writer storage](../design/toolchain/02-architecture/allocation-sites.md#json-tree-output-encoder-storage-versus-writer-storage). Native coverage separates allocation refusal before the first write from writer failure after an accepted prefix. No API or runtime change.

### Base64 destination decoding

[`base64_decode_append`](../design/stdlib/encoding.md#codecs) decodes into ordinary or selected `Bytes` without a second owner. Malformed input leaves the destination unchanged without requesting growth.

### Selected byte buffers in the standard library

The selected formatter, byte join and replacement, and streaming text join use
`bytes_with_capacity` to create buffers, not a slice of an empty literal. The
constructor itself still uses the selected slice primitive to create its owner.

### Storage selection guide

[Choose storage for a task](../design/stdlib/alloc.md#choose-storage-for-a-task) links ordinary list, byte-buffer and formatting operations to the point where the caller chooses storage.

### Selected nested debug methods

[`Formatter.format_in`](../design/stdlib/fmt.md#select-structural-field-scratch)
now stages each nested `debug` spelling using the field allocator. Layout and
ASCII escaping reuse the rendered spelling. `tests/test_std_alloc_field_repr.rs`
covers invocation order, refusal partway through a field, callback errors,
writer progress and execution with ordinary allocations disabled. The selection
does not change ordinary formatting or allocations requested by callback code.

### Base64 allocation audit

Traced the ordinary Base64 and Base64url byte and text functions from borrowed
input to [packed output and text staging](../design/toolchain/02-architecture/allocation-sites.md#base64-packed-result-or-text-staging).
The text allocation budget test distinguishes inline output from allocation-free
encoding. No public API changed; selecting the codec buffer remains in [B13](../backlog.md#b13-coverage-checklist).

### Selected structural field scratch

The [field audit](../design/toolchain/02-architecture/allocation-sites.md#who-pays-for-an-f-string-field)
found an ordinary buffer behind aggregate f-string fields, even with a selected
collector. `output.format_in(&scratch, f"{rows}")` builds hook-free structural
spellings through the selected allocator. Render refusal precedes any write of
this field. `tests/test_std_alloc_field_repr.rs` exercises refusal, nested values,
layout, writer progress and preallocated scratch without system allocation.
This first step covered structural values without hooks.

### Submitter checks allocator callbacks

Issue #1014 extends the [submitting-worker wait rule](../design/facilities/03-concurrency/executors.md) to allocator callbacks and registered state destruction. The check matches coordination types rather than allocator instances; it does not ban all custom allocation on pool workers.

### Dictionary key transfer

Verified insertion order and exactly-once cleanup when consuming an owned dictionary into a selected key list, including refusal before transfer. No new key API is needed.

### Selected dictionary values

`Allocator.into_values` consumes a dictionary into a selected list in insertion order. Reservation failure consumes the intact source; success transfers values without changing their backing.

### Consuming list storage

Verified destination-only growth and refusal for `extend`, and selected range transfer by consuming an owned list into a pre-reserved destination. Neither needs a new allocator API. The ordinary transfer slice still constructs its result in system storage.

### Selected stable-sort workspace

`Allocator.sort_stable_by_key` sorts lists and exclusive views without changing row ownership. Disordered input reserves one selected scratch block; ordered input skips the provider.

### List ordering allocation audit

The [allocation inventory](../design/toolchain/02-architecture/allocation-sites.md#list-ordering-result-versus-workspace) distinguishes the copied result of `sorted` from the workspace of in-place stable sorting and any allocations inside a key callback. No API changed.

### Selected scratch for padded user hooks

[`Formatter.format_in`](../design/stdlib/fmt.md#select-scratch-for-a-user-formatting-method) selects field scratch independently of the destination. A padded `display` or `debug` runs once into selected storage, including the temporary spelling for `!a`. Existing output limits, progress and ordinary actor formatting are unchanged. This does not select storage inside the user's method or migrate aggregate representation.

### Padded quoted fields

Plain quoted text with a format spec writes to the existing formatter without building a second cursor or materializing the field string. Width and precision count the escaped spelling's scalars. Hook rendering is unchanged.

### F-string field allocation audit

The [field inventory](../design/toolchain/02-architecture/allocation-sites.md#who-pays-for-an-f-string-field) distinguishes direct integer output, staged nested representation, and storage inside and around formatting hooks. No formatting behavior or API changed.

### Decoding borrowed byte ranges

`Allocator.decode_text_lossy` replaces malformed subparts without intermediate storage, including when a borrowed field cuts a UTF-8 sequence.

`Allocator.decode_text` accepts a byte view directly, preserving whole-buffer calls and avoiding a temporary packed copy. Invalid UTF-8 is reported before allocation.

### Selected byte replacement

[`Allocator.replace_bytes`](../design/stdlib/alloc.md#replace-bytes-in-a-frame) returns independent selected packed bytes. Matches are nonoverlapping. An empty needle inserts the replacement before, between and after the source bytes. Even when nothing matches, the result is an independent copy.

### Selected byte joining

[`Allocator.join_bytes`](../design/stdlib/alloc.md#join-byte-fields) returns independent selected packed bytes. The method borrows the list and its byte parts. It checks the total length, including separators, before requesting storage, then reserves the result and writes directly into it.

### Selected byte splitting

[`Allocator.split_bytes` and `split_whitespace_bytes`](../design/stdlib/alloc.md#split-byte-views-into-fields) split borrowed binary data without a system temporary. Each packed field and the list retain the allocator, including empty results. A refusal releases partial output without changing the inputs.

### Selected whitespace split

Omitting the separator in [`Allocator.split_text`](../design/stdlib/alloc.md#split-text-into-selected-storage) skips runs of Unicode whitespace. Even an empty result retains its growth allocator.

The [quoted-text formatting audit](../design/toolchain/02-architecture/allocation-sites.md#formatting-quoted-text-from-strrepr) traces ordinary `str.repr` scratch and result storage. [`Allocator.quote_text`](../design/stdlib/alloc.md#quote-plain-text) now quotes borrowed text directly into inline or selected storage without a growable buffer.

The [formatter buffer and UTF-8 copy inventory](../design/toolchain/02-architecture/allocation-sites.md#formatter-buffers-and-packed-utf-8-copies) distinguishes caller-supplied scratch from collected output and shows how to copy a text range’s UTF-8 bytes directly into selected storage.

[Collected formatting](../design/stdlib/fmt.md#select-storage-for-collected-text) now accepts an allocator for scratch and cursor growth and an independent allocator for finishing valid UTF-8 into text.

### Selected line splitting

[`Allocator.splitlines_text`](../design/stdlib/alloc.md#split-text-into-lines) builds a selected list and independent lines directly from the ordinary line iterator, optionally retaining each original terminator.

### Selected explicit-separator split

[`Allocator.split_text`](../design/stdlib/alloc.md#split-text-into-selected-storage) routes the list and its independently owned fields through the selected allocator. Partial output is released on refusal.

### Selected Unicode case conversion

[`Allocator.lower_text` and `upper_text`](../design/stdlib/alloc.md#convert-text-case-with-an-output-allocator) size and write the mapped Unicode result directly into inline or selected storage.

### Selected exact affix removal

[`Allocator.removeprefix_text` and `removesuffix_text`](../design/stdlib/alloc.md#remove-a-text-prefix-or-suffix) remove one exact prefix or suffix and use the selected allocator for the independent result. Both reuse `slice_text` in Plenty.

### Selected whitespace trimming

[`Allocator.strip_text`, `lstrip_text`, and `rstrip_text`](../design/stdlib/alloc.md#trim-text-with-an-output-allocator) trim Unicode whitespace and copy the retained text directly into inline or selected storage.

### Selected literal text replacement

[`Allocator.replace_text`](../design/stdlib/alloc.md#replace-literal-text-with-an-output-allocator) copies literal replacements into inline or selected storage without scratch. Ordinary replacement is unchanged.

### Selected text repetition

[`Allocator.repeat_text`](../design/stdlib/alloc.md#repeat-text-with-an-output-allocator) repeats borrowed text directly into inline or selected storage after checking the total length. Ordinary repetition is unchanged.

### Selected streaming text join

[`Allocator.join_text_stream`](../design/stdlib/alloc.md#join-a-generator-of-strings) consumes a generator, releases each yielded string before resuming it, and routes both its growable UTF-8 buffer and the final text through the chosen allocator.

### Selected borrowed text join

[`Allocator.join_text`](../design/stdlib/alloc.md#join-a-borrowed-view-of-strings) joins a borrowed view of strings directly into inline or selected result storage. Generator input and formatting are not part of this operation.

### Selected text concatenation

[`Allocator.concat_text`](../design/stdlib/alloc.md#concatenate-text-with-an-output-allocator) copies two borrowed UTF-8 ranges directly into inline or allocator-selected result storage. It does not change ordinary concatenation, joining or formatting.

### Materialize a view of shared handles

[`Allocator.share_view`](../design/stdlib/alloc.md#share-a-view-of-handles-into-a-list) returns an independent selected list and shares the existing payload at every input position. Empty ranges, repeated handles, provider refusal and retained growth are covered by compiled tests. General `copy_view` still rejects direct `Shared` elements.
### Public selected text slices

[`Allocator.slice_text`](../design/stdlib/alloc.md#copy-a-text-slice-with-an-output-allocator)
copies Unicode scalars from a borrowed whole string or substring into an
independent `str`. The [label example](../tutorial/04-collections/allocation.md#keep-text-from-a-borrowed-label)
shows that the input can change immediately afterwards. Short results stay
inline; longer results retain the output provider, including when dropped on
a worker. See the [slice inventory](../design/toolchain/02-architecture/allocation-sites.md#owning-slices-and-their-non-owning-lookalikes)
for routing and regression tests. Other allocating text operations remain B13 work.

### Public selected columnar list slices

[`Allocator.slice_clist`](../design/stdlib/alloc.md#copy-a-columnar-list-slice)
copies primitive row fields into their final columns without heap scratch.
The result keeps the output allocator for growth and release, even for an
empty selection. Bracket slicing remains ordinary. The [sampled readings
example](../tutorial/04-collections/allocation.md#keep-a-sample-of-columnar-rows)
shows source independence. This selects owning slices, not all clist constructors.

### Public selected packed byte slices

[`Allocator.slice_bytes`](../design/stdlib/alloc.md#copy-a-byte-slice-into-packed-storage)
lets callers copy a range or stride from a byte view straight into packed
`Bytes` using the output allocator. The [frame example](../tutorial/04-collections/allocation.md#keep-part-of-a-byte-frame)
grows the result after dropping the frame and allocator handle. Ordinary byte
brackets and the strict `Bytes.slice` method do not inherit a provider.
The [slice inventory](../design/toolchain/02-architecture/allocation-sites.md#owning-slices-and-their-non-owning-lookalikes)
records routing, rollback and regression coverage. This selects byte-slice
results, not storage for all allocating `std.bytes` operations.

### Selected ASCII byte case and strip copies

[Selected case and strip operations](../design/stdlib/alloc.md#change-ascii-case-or-strip-byte-edges)
produce packed byte buffers without first allocating an ordinary result. They
preserve arbitrary binary data outside the ASCII mappings or selected trim
set. The [padded label example](../tutorial/04-collections/allocation.md#normalize-a-padded-byte-label)
uses both operations without decoding. Tests cover allocation refusal, release
of provisional backing, and retained growth even when all bytes were trimmed.

### Public selected view-to-list copies

[`Allocator.copy_view`](../design/stdlib/alloc.md#copy-a-slice-view-into-a-list)
lets a helper with only a `&[T]` return an owned `list[T]` in caller-selected
storage. It copies just the viewed elements, using the selected provider for
new nested owners too. The [scores example](../tutorial/04-collections/allocation.md#keep-scores-from-a-borrowed-view)
shows the result surviving an edit to the source. `tests/test_std_alloc_copy_view.rs`
covers list and packed-byte inputs, refusal partway through a nested copy,
retained growth, and loan and element restrictions. The [allocation-site inventory](../design/toolchain/02-architecture/allocation-sites.md#owning-slices-and-their-non-owning-lookalikes)
distinguishes this method from ordinary view copy/share.

### Public selected list slices

[`Allocator.slice`](../design/stdlib/alloc.md#copy-a-list-slice-with-an-output-allocator)
lets callers choose storage for selected list elements without first copying
an entire list. It borrows the input and uses bracket bounds and copy rules;
`Unset.Unset` represents an omitted bound without reserving any `i64` value.
The [allocation lesson](../tutorial/04-collections/allocation.md#copy-selected-list-elements)
shows why an omitted reverse stop differs from `-1`.

`tests/test_std_alloc_slice.rs` covers public calls and rejection cases. The
[allocation-site inventory](../design/toolchain/02-architecture/allocation-sites.md#owning-slices-and-their-non-owning-lookalikes)
identifies separate native tests of retained growth, shared leaves and rollback.
Other owning slice paths remain in [B13](../backlog.md#b13-explicit-allocator-implementation-sequence).

### Public selected key-view conversion

[`out.to_set(view)`](../design/stdlib/alloc.md#copy-dictionary-keys-into-a-set)
materializes just the keys of a borrowed dictionary in a caller-selected set.
Values stay in place even when they cannot be copied. The trusted method takes
an existing view or a `keys()` projection; user functions still borrow the
dictionary, as in the [player names example](../tutorial/04-collections/allocation.md#keep-the-player-names-without-copying-the-scores).

`tests/test_std_alloc_key_view.rs` covers the public calls, refusal and scoped
worker rules. The [allocation-site inventory](../design/toolchain/02-architecture/allocation-sites.md#dictionary-key-views-and-independent-results)
identifies the separate native rollback and finite-set tests. For binary operations, see
[selected set algebra](#public-selected-set-algebra).

### Public selected copy

[`Allocator.copy`](../design/stdlib/alloc.md#copy-with-an-output-allocator)
exposes the destination-aware copy walk for eligible values, not just members
of a set result. Newly duplicated owners use the output provider throughout;
inline data needs no heap scratch and retained leaves keep their provenance.
Partial failure returns `AllocError` and leaves the source intact. The
[allocation lesson](../tutorial/04-collections/allocation.md#copy-a-value-into-selected-storage)
shows a copied record whose nested list grows after the handle is dropped.

`tests/test_std_alloc_copy.rs` covers typed references, inline results, a worker
copy with a refusing provider, and compiler restrictions. The
[allocation-site inventory](../design/toolchain/02-architecture/allocation-sites.md)
distinguishes that compiled entry from direct native walker coverage and from
ordinary key-view and slice results. See [B13](../backlog.md#b13-explicit-allocator-implementation-sequence)
for remaining scope.

### Public selected set algebra

[`Allocator.union`, `intersection`, `difference` and `symmetric_difference`](../design/stdlib/alloc.md#set-algebra-with-an-output-allocator)
let callers choose the provider for an independent result rather than relying on
ordinary set allocation. Direct calls now accept matching sets or dictionary
key views in either position without changing the public set/set declarations.
Both inputs stay borrowed and unchanged on error. No input set is materialized
and dictionary values are not copied. The result and any newly allocated key
copies use the chosen provider; existing shared leaves retain their backing.
Legal affine keys need not be `@copy`; keys with custom cleanup are rejected.

`tests/test_std_alloc_set_algebra.rs` covers the four public calls on hash sets
and bitsets, mixed operands and argument order, partial provider failure,
worker borrows, result lifetime and type restrictions. The [allocation lesson](../tutorial/04-collections/allocation.md#choose-storage-for-a-set-result)
shows how to select an allocator for a difference. Other independent collection
results and the storage-policy audit remain in [B13](../backlog.md#b13-explicit-allocator-implementation-sequence).

### Private selected set algebra

The native runtime can build an independent result with a provider distinct
from either input's provider. Tests cover failure during result construction,
result lifetime after input destruction, and compact finite sets. This covers
four operations on borrowed ordinary sets. Recursive copying now uses the
result allocator for new boxes and collections while retaining shared leaves.
Native tests cover a legal affine record key and, separately, all 21 allocation
failure points in a nested dictionary copy. This initial increment changed no public binding. See [independent set results](../design/toolchain/02-architecture/allocator-storage.md#independent-set-results).

### Public selected dictionaries and sets

[`Allocator.empty_dict`, `dict_with_capacity`, `empty_set` and `set_with_capacity`](../design/stdlib/alloc.md#dictionaries-and-sets)
construct ordinary builtin owners. Hash-backed owners retain the selected
allocator for the object, rows, order links and buckets through growth and drop.
Finite-domain sets keep their inline bitset in one selected owner allocation.
Selection does not change key admission, borrowing or worker transfer, or choose
an allocator for nested strings, independent copies or set-algebra results.
`tests/test_std_alloc_dict_set.rs` covers the public constructors; see the
[runnable allocation lesson](../tutorial/04-collections/allocation.md#select-collection-storage-explicitly).

### Private selected hash-table storage

Hash-backed dictionaries and sets can retain an explicit allocator for their
rows, order links and bucket tables in the native runtime. Previously, those
links and buckets used ordinary vectors even though dense lists already
supported selected rows. Native tests exercise growth with ambient allocation
refused, sparse relocation, failed rehash and cross-provider cleanup. See
[native hash-table storage](../design/toolchain/02-architecture/allocator-storage.md#native-hash-table-storage)
for the failure contract. This earlier runtime increment did not expose Plenty constructors.

### Public selected boxes and generator collection

[`Allocator.box`](../design/stdlib/alloc.md#selected-boxes-and-collection) moves a
value into an ordinary concrete `Box[T]` whose storage uses the selected
allocator. Success transfers ownership; failure returns the unchanged value in
`BoxError[T].Allocation`. The box keeps its provider for taking and destruction.
Its compiled path uses the private `__allocator_box` intrinsic (opcode 658) with a
borrowed source and a success-only commit, so allocations already inside the
content keep their original allocators.

[`Allocator.list`](../design/stdlib/alloc.md#selected-boxes-and-collection)
collects a generator as ordinary Plenty iteration over a selected empty list and
`append`. It adds no collector intrinsic and reserves no capacity from the source.
The call consumes the generator on every return: failures drop its captures, the
current uninserted item and the partial list exactly once, with no resumable
result. The collector has no item cap of its own; the system root is unbounded,
and source termination and producer allocations remain the caller's concern.

The collector's consuming-failure and no-cap policies are narrow exceptions in the
[std conventions](../design/stdlib/conventions.md#returning-moved-inputs), with
their limit recorded under [Limits](../design/stdlib/conventions.md#limits). The
rule is not relaxed for other std APIs. Actor exclusion, callback safety and
registration's two bootstrap allocations are unchanged. Issue #994 fixes native
allocator dispatch to reject unsupported contexts before reading descriptors;
ten bounded arena subprocess probes exercise both actual dispatcher entry paths.

Coverage is in `tests/test_std_alloc_consumers.rs`. The [B13 migration](../backlog.md#b13-explicit-allocator-implementation-sequence)
extends beyond these constructors and the collector.

### Public compiled custom providers

[`std.alloc`](../design/stdlib/alloc.md#custom-providers) now registers ordinary
Plenty providers through `allocator(bootstrap, provider)`. Previously only the
system root was publicly selectable. Public mutable `allocate`/`release`
methods use safe blocks; state, effects and destructors are worker-certified
even without `spawn`. Serialized callbacks allow retained handles to keep the
existing builtin list type and its element-dependent restrictions.

Registration makes exactly two explicit-bootstrap allocations (selected state
box and control), with no hidden fallback. Both failure points return the
original provider unchanged in `RegistrationError[P]`; success retains provider
and bootstrap storage through owner cleanup. Existing nested allocations are
not redirected. Requests include metadata/padding; release receives the full
original backing zeroed, after typed cleanup. Returned allocation errors remain
recoverable; callback, transitive-cleanup and final-state traps are process-fatal.
Whole-program actor exclusion and native context guards remain in force, not a
certificate for arbitrary foreign provenance.

`tests/test_std_alloc_provider.rs` supplies compiled coverage for retention,
failure/rollback, worker execution, callback serialization, private ABI transfer,
block validation, fatal traps and admission. The registration allocation-budget
case requires `runtime-checks`. Validation passed: 332 compiler, 6,975 integration
and 341 runtime tests, executable book examples, Clippy and the complete 3,324-page
docs-site check. Focused Valgrind coverage traced 36 successful compiled executions;
30 trap executions ran natively, not under Valgrind. The PR records full counts,
ignored tests and timing evidence.

This delivers public compiled custom providers, not comprehensive allocation
control. Selected boxes and generator collection were then still outstanding; the
[public selected-box milestone](#public-selected-boxes-and-generator-collection)
later delivered them. Broader language/std allocator coverage remains in
[B13](../backlog.md#b13-explicit-allocator-implementation-sequence).
Scoped/resettable arenas and thread-confined experiments stay separate.

### Earlier increments

The records below retain each increment's scope and validation at delivery;
limitations subsequently removed are superseded by the public bridge above.

The [first public allocator binding](../design/stdlib/alloc.md) (`std.alloc`)
exposes the explicit system allocator to application code. `system()` obtains an
allocation-free system-root handle, `Allocator.share()` yields another handle, and
`empty_list[T]()`/`list_with_capacity[T](capacity)` construct builtin `list[T]`
with that allocator selected. Handles support workers; lists retain their
ordinary element-dependent worker and borrowing rules. Allocation failure returns `AllocError` with
`OutOfMemory`/`CapacityOverflow` variants. Five focused integration tests cover
handle escape and list growth, worker transfer and construction/destruction,
nested records with exact-once destruction, and actor heap rejection. That increment
excluded custom providers, boxing, generator collection and the full
std-wide migration. This is groundwork for complete allocator selection, not
yet completion of B13.

The [safe-block binding](../design/stdlib/alloc.md#safe-byte-blocks) adds copyable,
validated `Layout` requests and affine `ByteBlock` owners. Layout validation and
disjoint splitting allocate nothing; even empty ranges retain backing. Block
creation zeroes bytes, preserves allocation errors and supports requested
alignment. Private representation prevents forging or duplicating owners;
checked borrows permit worker reads and exclusive mutation. Compiled tests cover
validation/privacy, zeroing/alignment, moves/returns/container relocation,
workers, bounds traps and allocation-free splitting under injected failure.
Native tests cover custom-provider error preservation and final backing/provider
destruction on a worker. Public custom-provider registration was not yet present.

The [experimental std module](../design/stdlib/experimental-alloc.md) supplies
retained system and bounded arena handles plus an integer-only list. Small
programs exercise either allocator and both together, including growth after
caller handles are dropped. Existing generator syntax already accepts
`allocator.list(a for a in b)?`; no parser change was needed. Seven integration
tests cover routing, partial failures, parent lifetimes and conservative thread
rejection; executable cases pass with optimization off/on and under Valgrind,
including injected failures of real C allocations. This is a narrow prototype,
not builtin allocator support or completion of B13. The
[evidence](../proposals/allocator-experiments.md) records its boundaries;
remaining scope stays in [B13](../backlog.md).

The safe backing-block increment adds checked `ByteBlock` ownership, disjoint
splitting and a `BlockProvider` protocol. An ordinary external bump allocator
manages those blocks without raw pointers; returned storage survives the policy
object and original allocator handle. Byte extents, zero initialization,
alignment after splits, failure cleanup, private construction, prohibited copying
and thread confinement have executable checks. The expanded allocator suite
passes with optimization off/on and its successful cases under Valgrind,
including injected metadata/backing allocation failures; complete docs checks
also pass.

The [generic owner](../design/stdlib/experimental-owned-list.md) completes the
bounded stage-1 gate. `OwnedList[T, P]` retains the provider by value, moves owned
elements through checked backing storage with private compiler slot operations,
and returns emptied buffers through the provider's `release` callback before
destroying it. Failed growth preserves existing values and returns the rejected
input; partial construction cleans up exactly once. Tests cover nested records,
arrays, enums, strings and collections, custom destructors, zero/unit payloads,
provider cache reuse, malformed providers and actual allocation failures, in both
compilation modes with Valgrind. Builtin owner integration, a permanent allocator
handle representation and the comprehensive migration remain B13 work.

The [native retained-handle substrate](../design/toolchain/02-architecture/allocator-storage.md)
adds explicit bootstrap allocation, checked owned backing, atomic retention and
serialized Rust provider callbacks. Thirteen native tests cover failures,
alignment, lifetime, cache reuse and worker cleanup, with Valgrind checks.
The system root bypasses ambient actor/arena routing while preserving allocation
instrumentation. This is native infrastructure only: compiler-certified Plenty
callbacks, builtin list/box lowering and the migration are not implemented by it.

Native constructors now route ordinary box/list object storage and list row
growth through selected providers. They retain provenance through iterative
child destruction, release replaced buffers only after inline relocation, and
preserve existing rows on failure. Eleven new native tests include nested owned
records, callback ordering, partial allocation failures, worker cleanup and a
10,000-node box graph on a small stack; combined allocator checks pass Valgrind.
These constructors initially had no compiler or public Plenty binding.

Native allocator allocation/release/destruction scopes now prevent actor and
arena recovery from abandoning their locks or moved ownership. Callback traps
are process-fatal; returned allocation errors remain recoverable. Eleven
subprocess cases exercise real recovery frames, while scope tests cover nesting,
thread isolation, allocation-free entry/reporting and native Rust unwinding.
This is not compiler certification of provider state or effects.

Private compiler admission groundwork now checks provider state, callback
receivers, transitive/indirect effects and destructors without a worker spawn.
It rejects actor operations reachable from callbacks. Native registration rejects
active actor/arena contexts before allocating or taking state, returning the
provider unchanged. Nine compiler tests and a bounded native probe cover these
checks. At that stage there was no frontend constructor or compiled callback ABI;
initial integration was chosen to exclude actor/arena
interoperability rather than silently reroute allocations.

This work also fixes issue #990: worker and hidden-ownership traversal skipped
fixed-array elements. Arrays, including zero-length type witnesses, now preserve
element thread contracts and destructor checks. Two compiled-program regressions
reject unqualified opaque elements and unsafe destructors; a valid movable-owner
array destroys its elements on a worker. These checks do not change allocator
selection in existing programs.

Issue #991 fixed managed cleanup escaping the allocator callback boundary during
an existing destruction pass. Callbacks now use an isolated nested drop queue,
so their managed cleanup finishes before the callback returns or unlocks its
provider. The outer queue is restored on normal return and native Rust unwinding.
Three native tests cover callback kinds and queue isolation, recoverable allocation
failure, and iterative cleanup of 10,000 nodes on a 128 KiB stack. Three additional
actor subprocess cases confirm that transitive cleanup traps remain process-fatal.
Header/ABI layouts are unchanged; no public bridge is added.

Private admission now excludes retained allocator use and actor operations in
the same lowered program. A new `ThreadOp::AllocatorUse` marker covers system-only
use; provider registration also implies use. The check scans unused and unrelated
bodies before the no-worker fast path, including actor heap observation helpers.
Five new tests cover system-only use, unrelated/unused and nested bodies,
feature-alone compatibility and thread-safe exports. Neither marker initially had a
frontend producer, leaving existing programs unchanged. That increment did not complete
public bindings or certify foreign-host and ambient-arena boundaries.

## Shared integration fixture compilation (2026-11-14)

Integration tests now compile their existing shared fixture helpers once,
with compatibility imports preserving every feature test. Matched three-run
probes reduce a small test-edit rebuild from 28.24 to 13.99 seconds and a small
frontend-edit rebuild from 42.48 to 29.83 seconds on the measured development
configuration. Test contents and the full-suite feature graph are unchanged.
The [test workflow](../development/workflow.md#check-timing-reports) also
supports saved focused reports and explicit build/execution parallelism.
These are rebuild measurements; no warm execution speedup is claimed.

## Allocator fork filetests (issue #979)

The [fork integration check](../development/fork-filetests.md) exports the exact
Cranelift and regalloc2 revisions locked by Plenty, runs Cranelift's x64
filetests with its registry allocator and Plenty's allocator separately, and
retains commands, dependency trees, lockfiles and diagnostics. It never blesses
expected output or modifies the fork checkouts. Cranelift keeps its registry
dependency; allocator-dependent output differences require explicit review.

## Lazy dictionary initialization (issue #966)

`dict.get_or_insert_with(key, factory)` accepts infallible and fallible
zero-argument functions or closures, including owned one-shot factories.
A hit skips the body and releases unused captures. A miss retains its hash
and vacant bucket across the callback; factory or growth failure publishes
no entry. `DictInitError[E]` preserves factory errors and dictionary allocation
errors separately. The result borrows only the dictionary. See
[dictionary lookup](../design/facilities/01-builtins/dictionaries.md#lookup-and-removal).

## Diverging `while True:` loops (issue #896)

A `while` loop whose condition is the literal `True` and whose body has no
`break` leaving it is a control-flow exit, like `return`. It can end a function
that returns a value, and a statement after it is rejected as unreachable. A
`break` in a nested loop does not count; one in an `if`, `match`, `with` or
checked suite does. One shared predicate decides this for type checking, the
operation checker, ownership analysis and code generation. The standard
library, tutorial and tests no longer write unreachable fallback results after
such loops. See
[loops that never finish](../design/language/04-expressions/loops.md#loops-that-never-finish).

## Module-local iteration builtins (issue #898)

Calls to `iter`, `enumerate`, `zip`, `reversed`, `any` and `all` bind in the
module that writes them, as `replace` calls do. An entrypoint declaration of one
of these names no longer changes pipeline sources, loop adapters, comprehension
sources or the `any`/`all` diagnostics in imported modules, and an unqualified
value use in an imported module no longer resolves to the entrypoint's function.
See [module name resolution](../design/language/02-source/modules.md).

## Module-local replacement calls (issue #892)

Builtin `replace` calls bind in their defining module before imported declarations
are combined. An entrypoint helper named `replace` no longer breaks imported
`std.test` methods. Regression coverage exercises imported generic functions and
methods, user aliases, direct and indirect user calls, local shadowing, and public
diagnostic spelling. See [module name resolution](../design/language/02-source/modules.md).

## Documentation fragment labels

The book marks `plenty fragment` excerpts with a bordered **Fragment · not
executed** label above the code. Syntax colours remain unchanged; the label
stays outside copied source. These excerpts remain excluded from runnable
documentation tests. See [runnable documentation](../development/workflow.md#runnable-documentation).

## Completed proposal classification

The [completed proposal index](https://github.com/plentylang/completed-proposals/blob/main/index.md)
groups delivered derived serialization (B77), structural keys
(B74), checked-default arithmetic (B14), the Polars foundation (B76), and the
already completed boxed-protocol design. Concluded arena, typestate and
thread-local reference-count investigations live there with explicit outcomes;
none implies a new arena API, linear obligations or a non-atomic count mode.
Current reference/delivery records and local merge metadata establish this
classification. Feature suites were not rerun for this documentation move.
The index and its companion pages moved to the separate archive in November 2026.
Partly delivered and unimplemented designs retain their entries in the
[book’s proposal index](../proposals/index.md).

## Joins with nonblocking workers (issue #793)

A join, pool shutdown, or result wait is no longer rejected for a live opposite
endpoint when the worker or job cannot wait for anything: its code, including
helpers, destructors, and workers it starts, performs no operation that can
block until another thread or process acts. Every operation counts as a wait
except an explicit list: computation, `nowait` queue operations, sleeps,
standard-stream I/O including `print`, `std.ready.wait_now`, and a few handle
operations that never block. Calls through values still count as waits.
[Which workers can wait](../design/facilities/03-concurrency/channels.md#which-workers-can-wait)
documents the rule.

## Endpoints in moved fields (issue #794)

Join, pool shutdown, and result-wait checks no longer count an endpoint in a
field moved out of a binding on every path: `wake = ends.wake` and
`drop(ends.inbox)` now release `ends` as a `match` destructure does. Moves on
only some paths, and fields assigned again, still count, including nested
fields. Loop bodies are checked again from the state their back edges
reach, closing an earlier gap: a binding moved before a loop and assigned in
its body was not counted at a join earlier in the body, so a program that
hangs in its second iteration was accepted. A join after such a loop now
also counts the assigned endpoint; before, the whole-binding form was
accepted and hung. Merging paths where a value is
partly moved on one and moved on another now leaves it partly moved; before,
`if a: drop(sender) else: if b: drop(sender)` counted `sender` as moved on
every path, so a later join was accepted although the remaining path still
held it.
[Joins and live endpoints](../design/facilities/03-concurrency/channels.md#joins-and-live-endpoints)
states the rule.

## Handwritten serialization codecs (issue #781)

[`std.serial`](../design/stdlib/serial.md) supplies statically specialized
built-in codecs, private class/enum hooks and `SerialError[E]` with bounded
error paths. [Typed JSON entry points](../design/stdlib/json-codecs.md) encode
and decode complete buffers and convert directly to/from an owning `Json`
tree under explicit depth, node and text budgets. Handwritten decoding retains
control over defaults, unknown fields and validated construction. This was the
first usable contract milestone. The
[B77 completion](#b77-derived-serialization-issue-781) adds derivation, TOML,
byte representations and reader loading after the measurement/review gate.

## B77 — derived serialization (issue #781)

[`@serial`](../design/stdlib/serial-derive.md) generates missing private hooks
for classes and enums using the ordinary checked `std.serial` boundary.
Nested generic and custom codecs compose; constructor invariants, absent-only
defaults, unknown/missing/duplicate policies and available typed error paths
are retained. Hooks can be overridden independently. Wide records use tuple
field slots and shared helpers rather than exhausting compiler locals.

[Typed TOML codecs](../design/stdlib/toml-codecs.md) use bounded owning trees;
[JSON loading](../design/stdlib/json-codecs.md) includes a bounded event reader
adapter with its public owned reader retained on failure. Both formats share
canonical padded base64 for bytes. Runtime decoding returns owning `Bytes`;
static `bytes` literal storage has no runtime constructor. TOML distinguishes
optional class fields from map entries, so omission cannot delete dictionary
keys. Constructors and defaults may return `Fault`, `AllocError` or
`AllocError | Fault`; allocation failures use the format's allocation fault
(issue #905), including through a class type parameter such as
`Result[(), E]` (issue #914). Other error domains require a handwritten
decoding hook to choose a typed mapping.

The [measurement record](../development/serialization-measurements.md)
documents cold compile/object costs, the structured 8 MB workload and
handwritten comparisons. Static specialization has a substantial code-size
cost; no performance-free abstraction or parity with a schema-free event scan
is claimed. Runtime reflection and user macros were not prerequisites.

[Wire names](../design/stdlib/serial-derive.md#wire-names) (issue #908) give a
field or variant one explicit encoded name with `@serial.name("...")`. The
compiler rejects clashing, redundant and ineffective names; the source name is
not accepted as an alias. Naming policies and aliases remain unsupported.

## Native qualification build reuse (issue #850)

[Native OS qualification](../development/ci-workflow.md#native-os-qualification)
runs three independent preparation jobs on each of macOS ARM64 and Windows
x86-64, then a dependent packaging job: the `compiler` job qualifies stable
Rust with boundary checks, build and unit tests, and Darwin stack-probe tests;
`release-compiler` and `dataframe` jobs independently prepare pinned-release
compiler and engine with their separate caches; `package` audits and assembles
the same-run products for smoke checks. Checkout and cache setup ensure LF
line-ending preservation, consistent `CARGO_TERM_COLOR`, and Rust-version
participation in cache keys. Pinned jobs no longer upgrade stable before cache
restoration.

Local release builds keep their complete default behavior; explicit
prepare/package phases support the CI split. Release baselines and
custom-runtime-flag cache safeguards are preserved. A measured portability
run (43647440733 at 6a466afb) spanned 1038 seconds total: macOS compiler 802
seconds, Windows compiler 641 seconds, Windows engine 127 seconds; the prior
run (43626875810) spanned 1682 seconds. Cached-condition variations prevent
speedup attribution; the baseline record is available for warm-run analysis.
The issue #985 follow-up passed a 381-test local Python suite (four skipped),
actionlint and the complete docs-site checks. The changed workflow has not
been run on hosted runners; elapsed savings remain unmeasured.

## Release build reuse (issue #859)

The [release workflow](../development/releasing.md#what-the-workflow-does)
prepares native compilers and dataframe engines concurrently. The Linux
follow-up (issue #986) overlaps compiler preparation and the full all-feature
`ci`-profile workspace suite with independent dataframe and linalg validation
in the same pinned glibc 2.28 images. Packaging requires all preparation matrices
to succeed, then audits their same-run tar artifacts before unchanged
fresh-distribution smoke checks. Local `build.sh` defaults remain serial and
complete; explicit setup/prepare/engine/package phases support CI.

Compatible native dependency caches share keys with main-branch qualification.
Linux compiler/engine caches are separate; a manual Linux dry run on `main`
can seed them, but no seeding is claimed here. New keys start cold and
tag-private caches do not warm unrelated tags. Toolchains, CPU/libc baselines,
full suites including doctests, notices, archive audits and publish gates are
unchanged. A final timing-report job retains summaries and raw timestamps for
30 days when produced; cancellation can prevent reporting.

Successful Release run 43434502863 at ff7f7a81 spanned 2518 seconds; Linux
x86-64 and ARM64 preparation took 1864 and 1832 seconds respectively. In
failed run 43647440161 at 6a466afb, the x86-64 job took 1646 seconds, with
about 401 seconds of integration execution followed by 573 seconds of engine
preparation. These are old-pipeline baselines, not speedup measurements. Local
validation covered 383 Python tests (four skipped), actionlint, ShellCheck and
phase fixtures; hosted execution and changed-pipeline savings remain unmeasured.

## Short file extensions (issue #851)

Source files accept `.p` as an alias for `.plenty`, and trusted interfaces
accept `.pi` as an alias for `.plentyi`. Module lookup, package targets and
tests, declaration moves, runtime-interface output, and Neovim detection
recognize the aliases. Multiple spellings of one imported module are rejected
with the conflicting paths; a source and interface with the same stem remain
ambiguous. Inferred package targets and test modules reject duplicate spellings
as well. Existing extensions and generated companion names remain supported.

Package initialization refuses an existing short default source before writing
a scaffold. Agent skill trials preserve all source/interface spellings in saved
artifacts and recognize their compiler invocations and diagnostics.

## Source roots are real directories (issue #840)

A package's `src/`, and the `tests/` of a package under test, can no longer be
symbolic links, for the package being built as well as its dependencies.
Imports and includes are bounded by the real source root, so a dependency's
linked `src` could read and embed files from any directory it named.
[Dependencies](../design/toolchain/01-building/packages.md#dependencies)
documents the rule.

## Included files in packages (issue #788)

`include_str` and `include_bytes` in a package may read any file in its package
directory, the directory containing `plenty.toml`, so embedded files no longer
have to live among the sources. Confinement follows `..` and symbolic links, a
nested package's files stay its own, and build reuse rehashes the files a build
read. Single files and scripts are unchanged. [Included
files](../design/toolchain/01-building/packages.md#included-files) documents the
rule.

## Package check coverage (issue #805)

`plenty check` now warns about each `.plenty` file below a package's `src/`
that no target imports, and ends with a summary of the targets checked and the
`src/` files they reached. [Check coverage](../design/toolchain/01-building/packages.md#check-coverage)
documents the rule: fixtures and other unbuilt sources belong outside `src/`.

## Coarse check timing reports

[Local check reports](../development/workflow.md#check-timing-reports) retain
full-suite compilation/execution timings and local CI step durations, including
failures, as Markdown and JSON. [CI reports](../development/ci-workflow.md#timings)
summarize Actions jobs and steps automatically and support historical run
comparisons, keeping parallel runner time separate from elapsed span.

## Embedded-runtime dependency reuse (issue #829)

[Embedded-runtime Rust dependency caching](../development/ci-workflow.md#embedded-runtime-rust-dependencies)
retains the 27 fixed vendored rlibs across runtime edits and feature-only
rebuilds, with source/toolchain content keys and artifact validation. Test
shards restore these dependencies independently of the compiler workspace
cache. [Native and runtime archive reuse](#native-and-runtime-archive-reuse-issue-832)
extends this boundary for issue #832. A local probe
reduced the vendored stage from 18.95 to 0.46 seconds; whole-build timing was
inconclusive because the remaining stages varied. Hosted savings have not
been measured.

## Native and runtime archive reuse (issue #832)

[Native compilation and runtime archive caching](../development/ci-workflow.md#native-and-runtime-archive-reuse)
reuse native objects through ccache's preprocessor mode and retain separately
keyed application/library runtime archives with their link metadata. Runtime
keys include actual native/Rust artifacts, source, configuration and toolchain
contents. Local Linux check commands use an optional installed ccache; hosted
test shards restore both caches independently of Cargo workspace cleanup.

Forced local build-script probes took 139.54 seconds with native/runtime
reuse disabled and 5.27 seconds warm, with 67 native preprocessor hits and
byte-identical outputs. A runtime source edit rebuilt both archives; restoring
the source reused them again. These samples ran under varying shared-host
load. Hosted transfer costs and overall test-suite/CI savings have not been
established.

## Native-engine dependency caches (issue #827)

[Optional-engine CI caches](../development/ci-workflow.md#dependency-cache)
use separate compiler and engine target directories. Compiler cache cleanup
can no longer traverse the engine target and remove its Polars or faer
dependencies. A new engine cache key repopulates the corrected layout; actual
hosted cache-hit savings still need measurement. Local engine-build defaults
and installed-library paths are unchanged.

## Linux release glibc verification (issue #730)

The [v0.8.9 artifact audit](../development/glibc-compatibility.md) confirms the
published glibc 2.28 baseline for both Linux architectures, including both
optional engines. It separates the ARM build tool's 2.30 requirement from
release requirements and records baseline execution and qualification limits.

## Agent skill refresh

The [Plenty agent skill](../development/agent-skill.md) now distinguishes
trapping and assumed unchecked arithmetic and routes readers to boxed protocols,
structural collection keys and quantities. Published skill assemblies include
the language reference so those contracts remain accessible outside the compiler
checkout.
Issue #810 adds task-oriented capability discovery and a versioned gap-verification
workflow, with executable typed partial-error and cancellable-shutdown examples.
Applied examples distinguish string assignment, explicit class copying and nested
Shared ownership, and package guidance covers module privacy, one-way imports,
cycles, target/test coverage and current editor limits. Publication bundles the
linked concurrency and editor setup contracts as well as the existing API pages.

Issue #738 corrected the module line ranges in the former generated signature
index. The book and skill retired that listing and now use the
[standard library catalogue](../design/stdlib/index.md#modules) to find each
module’s reference.

## Experiment arithmetic migration

Local issue #737 updates stored and generated experiment inputs for checked
integer arithmetic. The fannkuch kernels propagate overflow errors; infallible
Rust ABI comparisons retain explicit trapping suites. The experiment smoke
check covers source inputs, expected rejections and generated fixtures without
claiming to refresh historical performance measurements.


## Optional-engine check build reuse (issue #828)

[Engine CI checks](../development/ci-workflow.md#ci-build-caches-and-timings)
and `just ci dataframe linalg` use `runtime-checks` consistently for module
tests and runnable tutorial examples. The sales report uses the CLI already
built for the integration tests. These checks reuse one feature configuration
and avoid a separate sales-report compiler build. Allocation-failure checks
remain enabled, and the
dedicated default-feature build retains its separate coverage.

## Range-trap fixture reuse (issue #830)

The I/O range and fixed-width encoding trap tests compile 18 reusable fixtures
instead of 154 separate programs. Each invalid input still runs in its own
child process and checks exit status and the operation-specific trap text.
Argument dispatch selects among the original literal call sites, preserving
constant-input coverage, empty-input checks and reader/transport variants.
The fixtures retain optimized compilation and runtime checks.

## B83 value parameters and B96 bounded integers

[Value parameters](../design/language/07-generics/values.md) specialize functions,
methods, classes and enums on integer and boolean constants. Resolved values
participate in nominal identity and structural inference; typed substitution
makes them available in bodies without runtime fields. A const parameter can
use a preceding `T: IntType`, supporting signed and unsigned bound widths.

[`Bounded[T, lo, hi]`](../design/language/03-types/bounded.md) checks inclusive
bounds at instantiation, admits in-range literals in expected contexts, and
provides `try_from` returning `RangeError` for computed input and `get` for
explicit extraction. It reuses private copy-class storage and ownership.
Regression tests cover widths, boundaries, aliases, imports, privacy, generic
functions/methods/enums, inference, body forwarding, expected literal contexts,
copying and moves. The runnable tutorial teaches validation at input boundaries.
`Bounded[T, lo, hi].from(value)` (issue #937) converts without a run-time
check when the checker proves the range from the argument's form: `x % c`
with a positive constant, `x & c` with a nonnegative constant, or a `Bounded`
value whose interval lies inside the target. Every other argument is a compile
error naming `try_from`; there is no unchecked conversion.

Issue #970 added two interval sources. The variable of a `for` loop over a
`range(...)` call lies between the start and the stop, for a positive or
negative literal or constant step. An integer comparison narrows an immutable
local, parameter or integer loop variable in the suites, `while` body, `and`
and `or` operands, and early-exit continuations where it holds; `!=`, `mut`
locals, fields, elements and calls never narrow. The k-nucleotide benchmarks
dropped their `unchecked:` suite. See [range loops](../design/language/03-types/intervals.md#range-loops)
and [comparisons](../design/language/03-types/intervals.md#comparisons).

This slice uses `Bounded` as the first consumer rather than requiring arrays.
[Remaining B83/B96 scope](../backlog.md) stays in the backlog.

## B97 compile-time dimensions

[Dimension declarations and algebra](../design/language/03-types/dimensions.md)
provide nominal bases, transparent derived aliases, `One`, normalized products
and quotients, integer powers, and exact roots. Dimensions are interned types
without values and are admitted by the `Dimension` generic constraint.
Generic input expressions remain structurally inferable; output/body expressions
are checked per instance. Tests compare random expressions against a dense
reference evaluator and cover exponent boundaries, imports, privacy and generic
diagnostics.

The second stage of issue #701 adds [Quantity core](../design/language/03-types/quantities.md):
coherent-value construction, `get`, float `to`/`from`, domain `try_from`,
dimension-aware operators and compound assignments. Numeric widths, domain
preservation/erasure and checked failures use existing arithmetic rules.
Tests cover storage/result dimensions, rejection rules, evaluation order,
collection/reference destinations and allocation denial.

The third stage adds coherent-unit display and numeric format specs, normalized
quantity debug output in aggregates, and writer methods through `std.fmt`.
Unit spellings are static metadata, with no per-value dimension tag. Tests cover
numeric widths and domains, normalized symbols, conversions, nested specs,
writer limits and allocation denial.

The fourth stage adds compile-time Quantity module constants: construction,
quantity arithmetic, coherent-value extraction and float unit conversion.
Dimensions and storage domains survive evaluation; overflow and invalid
constant expressions are compile errors. Imports, forward references, static
assertions and skipped branches follow the existing constant rules.

The fifth stage adds scoped dimension-alias notes to type mismatches, quantity
operators, constant checks, generic inference and dimension errors. Notes select
the first visible matching alias in declaration/import order, respecting import
bindings, visibility and generic-parameter shadowing. Canonical type identity and
runtime formatting remain unchanged; tests cover nested types, defining-module
scope, editor checks and concurrent compilations.

The sixth stage completes issue #701's native erasure: Quantity parameters and
results use their storage type's ABI, construction/projection are direct, and
unit constants substitute folded values. The x86-64 release probe produces
identical instructions to plain `f32`/`f64` for addition, multiplication and
conversion by a parameter or constant unit. Tests cover numeric bits across
calls, references, aggregates, closures, generators and workers in both modes.
Domain-backed quantity aliases also resolve safely before storage definitions
are finalized.

[`std.units`](../design/stdlib/units.md) is embedded Plenty: the seven SI base
dimensions, distinct derived aliases, prefixed SI and common exact units, the
exact SI defining and CODATA 2022 constants, and dimension-aware `sqrt`,
`cbrt`, `hypot`, `sum`, `mean`, `abs`, `clamp` and `std.math` wrappers. Celsius,
Fahrenheit and `std.time.Duration` convert at the boundary; `to_duration`
rejects negative, NaN and out-of-range times. Symbols print in declaration
order within a module, so `std.units` quantities read `kg*m/s^2`.
`wrap_list` and `strip_list` convert between `list[f64]` and
`list[Quantity[f64, D]]` by replacing the list header's type descriptor, with
no copy or allocation.

Instances that differ only in dimension
[share one body](../design/toolchain/02-architecture/emission.md#identical-code-folding):
the object places identical code once, for any function not used as a value.
`Quantity[T, D](x)` written with explicit type arguments, as generic bodies
must, now retags its value as other constructions do, instead of calling the
constructor; that made `std.units` generic bodies such as `sum` and `hypot`
identical across dimensions.

[`std.units.catalogue`](../design/stdlib/units-catalogue.md) adds every SI
prefix on every SI unit and the other named units of NIST SP 811 appendix B,
built from their definitions and tested against SP 811's factors. It is a
separate module so its 768 constants cost compile time only where imported.
[B97](../backlog.md#units-of-measure) retains plot axis labels from units.

## Heterogeneous collections tutorial

The [heterogeneous collections section](../tutorial/heterogeneous-collections/index.md)
follows classes and enums. Runnable lessons teach enum wrappers with shared
methods and anonymous-sum lists, sets, and dictionary keys and values. The
lessons show mixed keys, mixed values, and both together, while preserving
distinct member identities. Separate typed collections remain an alternative
for independent lookup domains. Lessons also cover [custom-cleanup keys](../tutorial/heterogeneous-collections/sets.md#keys-with-custom-cleanup),
transferring keys and borrowing views without duplicating cleanup obligations.

## Unicode trie example

The [runnable trie](../design/examples/data-structures/trie.md) stores exact
Unicode strings, including the empty key, with insertion, lookup, pruning
deletion, sorted prefix enumeration, and longest-prefix matching. Private
parent/sibling IDs support iterative operations and slot reuse. Model/invariant
checks cover permutation pairs, Unicode mixed histories and 256-way sibling
lists. Retained-result checks drop original key/query/trie owners before reuse
pressure and comparison. Allocation-failure sweeps cover insertion and prefix
results, and a Linux small-stack test handles
a 100,000-scalar key. This is a teaching set, not a `std` API, compressed trie,
or normalization policy. B73's general arena qualification remains outstanding.

## Balanced-tree examples

[Executable B-tree and left-leaning red-black sets](../design/examples/data-structures/balanced-trees.md)
implement integer-key insertion, lookup, deletion, ordered traversal and private
slot reuse directly in Plenty. A sorted-list model and independent structural
validators check exhaustive five-key permutation pairs, multi-level trees and
mixed histories. Runtime allocation-failure sweeps check preservation and retry;
deletion and reuse are checked with allocation disabled. These are educational
examples, not new `std` APIs or storage-engine performance qualification.
B73's general arena identity/deletion qualification remains outstanding.

## Linked-list tutorial

The [linked-list lesson](../tutorial/04-collections/linked-lists.md) demonstrates
owned singly linked push/pop and mutable traversal, then index-based doubly
linked append and bidirectional traversal. Executable examples preserve existing
links on allocation failure. Deletion, slot reuse and public handle validation
are explicitly outside this teaching implementation; B73 remains unchanged.

## Documentation interpolation colours

The default Ayu documentation theme colours f-string interpolation expressions
and their braces cyan, distinct from surrounding string text. Nested tokens
retain their syntax colours; other themes are unchanged.

## B11: Borrowing

A [returned exclusive reference](../design/language/05-ownership/04-returned-references.md)
can receive a mutating method call directly. This lets a dictionary of
collections update an entry with `get_or_insert(...)?.add(value)?`, with the
dictionary loan active through the call.

Issue #945 step 2 adds [single-origin view classes](../design/language/05-ownership/view-classes.md):
fixed direct borrowed fields, shared copies or one exclusive field, generic
calls, one standard success wrapper and scoped worker inputs. Method results
keep both the receiver and actual source borrowed. Ordinary owned fields keep
normal cleanup, including partial initialization. Borrowed records use the
private inline ABI without borrowing length bits for sum tags. Heap storage,
generator suspension, erased captures and C exports remain rejected. The user
iterator protocol is separate step-3 work in B11. Multiple shared fields use
the user-accepted explicit initializer deriving them from one borrowed parent;
generated constructors do not infer relationships between independent inputs.

Borrowed enum matching/payload loans, reference rebinding within the original
place, precise first-reference return origins and disjoint literal-index loans
landed (issues #1/#30/#41, local PRs #488/#490). Optional/fallible returned
references (`Option[&T]`/`Result[&T, E]`) shipped as phase 1 (issue #520,
local PR #622). Immutable holders initialized with `Nothing`, `Err(e)`, or
`Some`/`Ok` around one borrow nothing (issue #867). Reference-carrying
parameters and `mut` holders shipped as the first part of issue #868, and
`if`/`match` values producing these types as the second. The third added
started-empty holders that choose between owners, nested patterns through the
carried reference, and `unwrap_or(&default)`. The fourth lowers `map_or`,
`map_or_else` and `unwrap_or_else` on borrowed payloads as a `match`, and
lets a loop re-evaluate an `if`/`match` value while an earlier copy is live.
`if`/`match` values and inline conditionals then produced plain `&T` and
`&mut T` from different owners, joined as `unwrap_or` joins its operands
(issue #897).
`dict.get_mut` replaced dictionary indexed assignment
(issue #580, local PR #696); `dict.get_ref` and `list.get_ref`/`get_mut`
followed with the same whole-collection loan (issue #869); heap and graph
reference getters shipped (local PR #629).

Local dictionary key/value views (issue #396), list/byte slice views
(issue #581), mutable Bytes loops (issue #594), proven disjoint slice/loop-field
loans (issue #593) and scalar-indexed `&substr` substring views (issue #595)
are implemented. Methods on owned temporaries can lend within the statement
(issue #597), calls returning mutable references can be assigned through
(issue #598), and method receivers projected from temporaries borrow in place
(issue #599). `len` also normalizes explicit shared borrows of literals and
owned temporaries, preserving full-expression cleanup without allocating for
the borrow itself (issue #683).

Returned builtin views (`&[T]`, `&mut [T]`, and `&strview`) follow the
first-reference origin rule (issue #945, step 1), including one `Option` or
`Result` success wrapper. The result preserves the owner's loan until last
use, rejects local or temporary escapes, and retains bounds checks. View
classes and the user iterator protocol are outside this delivered subset.

Element and view projections retain their actual storage origin when an index
expression borrows another argument (issue #974). Such incidental borrows no
longer allow a result from a later parameter or local owner to escape under the
first parameter's loan. A valid result keeps its storage borrowed without
extending the index argument's loan. Named element projections evaluate indices
once in source order before taking addresses, allowing owner reads in exclusive
element indices without keeping an address across index calls.

See [borrowing](../design/language/05-ownership/02-borrowing.md),
[returned references](../design/language/05-ownership/04-returned-references.md),
[optional references](../design/language/05-ownership/05-optional-references.md)
and [slices/views](../design/language/04-expressions/slices.md).
Outstanding relationships remain **B11** in the [backlog](../backlog.md).

## B49: Length method dispatch

`len(value)` calls an accessible ordinary shared `len(self) -> i64` method on
classes and enums, including standard `Deque`, `Bytes`, and heap containers
(issue #623). Owners, references, and temporaries follow ordinary method
borrowing and cleanup. Unsupported length and membership diagnostics name the
actual operand type rather than claiming every iterable supports the operation.
See the [collection contracts](../design/facilities/01-builtins/collections.md).
User-container membership remains **B49** in the
[backlog](../backlog.md); Python `__len__` and `__contains__` names remain reserved.

## B12: I/O and iteration

The advisory [`text-view-parameter` lint](../design/toolchain/01-building/warnings.md#text-view-parameter)
suggests `&strview` for free-function `str` and ordinary `&str` parameters used
only in recognized text reads (issue #883). It preserves ownership-dependent
uses and fixed callable contracts, uses resolved view-input signatures for
forwarding, and reports through CLI checks and the language server. Conservative
exclusions and the scalar-length scanning tradeoff are documented with the lint.

A documentation consistency pass reconciles the delivered text/view and byte
contracts across the reference, tutorial, repository agent skill, and proposals
(issue #882). Reader examples use direct byte borrows instead of temporary
buffers; allocation tables distinguish borrowed input from owned output.
Neovim syntax highlighting recognizes `strview` and its `substr` alias.
Ordinary string references and generic-reference examples remain supported.

Read-only text inputs in 120 pure-Plenty standard-library declarations accept
`&strview`, including substring ranges: text builders and wrapping, formatting,
regex, JSON/TOML and Markdown parsing, Unicode normalization, codecs, URLs,
MIME, shell words, templates, diffs, and HTTP text helpers. Byte-oriented readers
inspect `as_bytes()` directly. Whole-handle retention parameters keep ordinary `&str` and share their
existing immutable storage; selected ranges need an explicit owned copy at
those boundaries. Parsed results and working buffers keep fallible allocation
contracts. Allocation-budget regressions protect the existing HTTP request,
cookie and router sharing behavior (issue #135), and cover compiled patterns,
template names, MIME values and response metadata. Text decoders borrow input
bytes directly; partial output-owner failures release their allocated storage.
Ordinary generic references, serialization callbacks, and MIME getters remain
unchanged. See the [input inventory](../design/stdlib/text-input-views.md) for
exceptions, runtime-reader coverage and allocation contracts. This delivers the
pure-Plenty reader portion of issue #864; runtime-backed readers are recorded
with their separate implementation.

Text and substring views expose `as_bytes()`, a constant-time shared byte borrow
that preserves the original string loan, including inline slots. Byte iteration
uses the existing `&[u8]` view rules. `std.bytes.from_text` accepts substring
views and copies directly into an owned buffer without an intermediate owning
string. Ordinary `&str`/generic references, scalar indexing/iteration and the
two-word view representation are unchanged. This delivers the byte-access slice
of issue #864; broader read-only inputs are covered by the reader records above. The [Text reference](../design/facilities/01-builtins/text.md) and
[byte views](../design/stdlib/bytes.md#byte-views) describe the contracts.

Ordinary `Bytes` slices and cached loop accesses use separate shared and
exclusive native address helpers (issue #1013). A loop with a cached write
borrows its buffer exclusively for setup and uses that address for both reads
and writes. If an earlier loan may still be live at entry, the setter borrows
at its original call site. See the [collection lowering](../design/toolchain/02-architecture/collections.md).

Builtin text operations now accept substring views directly: scalar lookup,
search, classification, transformations, splitting/joining, copying slices
(including steps), repetition, numeric parsing and `ord`. String and view
operands mix in text methods, concatenation and membership. The selected range
is read without an intermediate owning string; result ownership and errors
match existing string operations. Ordinary whole-string operations retain their
cached-count and sharing paths. The [substring-view operation inventory](../design/language/04-expressions/slices.md#substring-views)
records supported operations and remaining storage/protocol limits.
Incoming view parameters can also be forwarded through recursive native tail
calls, including aliases and narrower ranges. The proof requires every outgoing
loan to remain rooted in an incoming reference/view parameter; local owned text
and temporary owners remain rejected (issue #878).

The separate borrowed text view is named `&strview`; the original `&substr`
spelling remains a compatible alias. Ordinary `&str` references, generic `&T`
and the two-word view layout keep their existing semantics. See
[substring views](../design/language/04-expressions/slices.md#substring-views).

`for value in &mut g` and `for value in g` through a `&mut Generator[T]`
parameter advance a lent generator in place (issue #872, slice 1). Items are
owned; `break`, `return` and `?` leave the remaining items with the owner,
which drops the suspended frame at its own scope end. Comprehensions and
`enumerate` accept the lent source. The loop holds the exclusive loan, so
advancing the generator again in the body is a borrow error, and the loan
cannot cross `yield`. The [generator reference](../design/language/09-iteration/03-generators.md#lending-a-generator)
adds a capability matrix of where item types suffice and where producer
identity must match; mismatched producers now name the frame identity in the
diagnostic. Joining different producers and borrowed-item pipeline `next`
remain under B12.

A factory may return different producers with one item type from `return`,
a tail `if`/`else` or a tail `match` (issue #872, slice 2). Its output is a
[joined frame](../design/language/09-iteration/03-generators.md#frame-ownership-and-identity)
sized for the largest member; each member frame is copied into it at the
return. Frames carry their own resume, drop and relocation entries, so the
join needs no tag and no allocation. Nested and generic factories flatten into
one member set, and a member that contains the factory is rejected as a
recursive layout. A conditional expression `a if c else b` and an `if` or
`match` value join their branches the same way wherever they appear, including
across `yield` in a generator body; a branch that exits with `return`, `break`
or `continue` takes no part.

Issue #872 slice 3 completes generator composition. Reassigning a local joins
its producers, including inside a loop, and a `Some(...)` or `Ok(...)` built
where a value is chosen, reassigned or returned joins the producers it holds.
A value whose type was fixed before a different producer met it makes the
checker check that function again with the joined type there; no erased
generator or allocation is needed. An `Option`/`Result` value already built
with one producer, such as a call result or a parameter, joins too
(issue #900): its success payload's frame moves into the joined storage,
keeping the tag and any `Err` payload, and allocates nothing. `next` on a pipeline of
references returns `Option[&T]` or `Option[&mut T]` borrowing the pipeline's
source: the item outlives `drop(p)`, may be returned through the source's
origin parameter, and conflicts with source mutation and a second live
`&mut` item; a lent pipeline's item cannot leave the borrower. See
[advancing one item](../design/language/09-iteration/06-pipelines.md#advancing-one-item).

Generators borrow through reference parameters (issue #899, first slice). A
generator function may take `&T`, `&mut T` and view parameters, and
`.generator()` converts a pipeline whose source is borrowed through a shared
reference or view parameter, or is a borrowing generator. The call result
keeps every argument loan until its last use, so the caller cannot change the
borrowed data while the frame may resume, and a function may return such a
generator when it borrows only through its own reference parameters. A
conditional or `if`/`match` value choosing between borrowing generators keeps
every arm's loans, and a generator passed by value keeps its loans until the
call returns. Storage that would lose the loan (`Option`/`Result` payloads,
tuples, class fields, by-value closure captures) is rejected. See
[borrowing frames](../design/language/09-iteration/03-generators.md#borrowing-frames).
A second slice lets a generator parameter be a borrowing generator, so a
generator can wrap or relay one and keep its loans, and lets `.generator()`
convert a pipeline over a borrowed local, a `&mut` source or a reference
binding; the frame keeps the source borrowed as the pipeline does.

Generators yield shared references (issue #912). `Generator[&T]` lends: each
item borrows the frame's sources, not the frame, so it outlives advancing or
dropping the generator and conflicts with changes to the source. A yielded
reference must borrow through a shared reference or view parameter or be an
item of such a generator; `Generator[&mut T]` is rejected. Collecting reference
items into a collection, and assigning a borrowing generator through a
`&mut Generator` reference, are rejected. See
[reference items](../design/language/09-iteration/03-generators.md#reference-items).
A by-value `Generator[&T]` parameter is a returned-reference origin (issue
#921), ordered with reference parameters, so a function consuming the
generator can return one of its items; the caller's result keeps the
argument's frame loans, including any `&mut` source the frame borrows.
Because the origin is positional, a function whose first such parameter is the
generator, such as `def f(g: Generator[&str], xs: &list[str]) -> &str`, can no
longer return a borrow of the later `xs`; no code in the repository used that
form.
A generator body may also hold an item taken with `next` through a
`&mut Generator[&T]` parameter across `yield` (issue #922): the item's hidden
referent is marked as caller data, as a carried-reference parameter's is.
A by-value `Generator[&T]` parameter of a generator body now has such a
referent too (issue #926), so its items, including those taken by `next` after
moving it to a `mut` local, may be yielded and held across `yield`.

Generator parameters may carry a reference, as `Option[&T]` or
`Result[&mut T, E]` (issue #913). The frame keeps the argument's loan as it
keeps a reference parameter's, and may yield references through a shared one.
Generators do not take lent pipelines: the caller converts the pipeline with
`.generator()` and passes `&mut Generator[T]`, and the diagnostic says so. A
resumable lent-pipeline representation in the frame was considered and
rejected, since the conversion already works and adds no frame representation. See
[borrowing frames](../design/language/09-iteration/03-generators.md#borrowing-frames).

Generator bodies loop over, bind and advance pipelines (issue #924). They
previously accepted only a pipeline consumed by a terminal in one expression.
A pipeline's state is ordinary frame state, and the ownership checker's
existing rule decides which of its loans may cross `yield`: those of reference
and view parameters may, those of frame locals may not. See
[pipelines in generator bodies](../design/language/09-iteration/03-generators.md#pipelines-in-generator-bodies).

List slice views `&[T]` and `&mut [T]` gained list read and fixed-length
operations (issue #866): `in`, `count`, `find` and `rfind` search the view with
the element type's `==` and allocate nothing; `v.get(i)` copies a non-affine
element as `list.get` does; `list(v)?` and `v[a:b]?` copy elements as a list's
copying slice does; `v.reverse()` reorders an exclusive view in place. Each
specializes an ordinary Plenty helper for the element type. A list's `count`,
`find` and `rfind` now take every element type `in` takes, through the same
helpers. `v.get_ref(i)` and, on an exclusive view, `v.get_mut(i)` lend a row
or return `Nothing`, with `list.get_ref`'s and `list.get_mut`'s contracts and
a loan of the whole view; the lookup compiles inline (issue #890).
Length-changing methods name the fixed length, and `v[a:b]?` on a `&[u8]` asks for
the result type. A `u8` literal now loads the
byte-view methods of `std.bytes`, so `[104u8]` views reach them without an
import. The [operation table](../design/language/04-expressions/slices.md#operations-on-views)
compares views with lists.
Exclusive views gained `sort`, `sort_by_key` and `sort_stable_by_key` (issue
#886) with the list sorts' contracts. The runtime sorts now run over a borrowed
row range, which a list and a view both supply, so a view sort executes the
same code as a list sort of the same elements.

Text-file iteration, uniform borrowed iteration and borrowed temporary source
lifetimes shipped (issues #30/#75). Allocation-free enumerate/zip/reversed
sources and boolean reductions (issue #35) now compose through B75 pipelines;
free `any`/`all` were removed (local PR #562). Binary buffering is B39/B40;
lossless Unix arguments/binary I/O (issue #61), native Linux `std.path` and
local dictionary views are delivered. The finder exercises NUL-separated input
and output with `--null`; directory traversal/metadata shipped for issue #60.

See [iteration](../design/language/09-iteration/01-iterables.md) and
[native paths](../design/stdlib/path.md). **B12** in the
[backlog](../backlog.md) owns reusable/escaping views and portable paths.

## B14: Errors

[General anonymous sums](../design/language/03-types/anonymous-sums.md) preserve
payloads, normalize membership and support injection/widening. Precise errors,
`?` and explicit success values replaced the former `try`/`try_` allocation
conventions; `Failure` is a last resort (issue #342), not the recommended default.
`Option.unwrap_or` and `ok_or` shipped as part of issue #35.
[Sum fallback conveniences](../design/language/08-errors/01-sums-and-propagation.md#defaults-and-recovery)
(issues #800/#820) add Result.unwrap_or, lazy unwrap_or_else on both sums,
Option.ok_or_else, and map_or/map_or_else on both sums. Owned consuming
callbacks preserve conditional evaluation and cleanup; returning a Result from
both mapping branches handles a fallible fallback without special propagation.
Both sums also provide message-bearing expect with caller-located traps. B71 records typed
presentation and `Result.map_error`/variant mapper values (issue #556).

[Arithmetic hooks](../design/language/04-expressions/operators.md) shipped for
classes/enums, including reflected and explicit in-place methods (issue #512).
One-field `@newtype` forwarding preserves nominal typing and explicit-hook
precedence (issue #555). [`checked:` blocks](../design/language/03-types/numbers.md#checked-blocks)
return typed integer overflow/zero-division errors for arithmetic written in the
block; float `div_checked` and nontrapping `MIN % -1` accompanied them
(issue #557). The lexical private callback channel from issue #614 (B93)
is superseded by independent declared function/closure error contracts in the
[checked-default compiler core](https://github.com/plentylang/completed-proposals/blob/main/checked-by-default/implementation.md#current-implementation).
The [reference rationale](../design/language/03-types/numbers.md#function-arithmetic-contracts)
and [numeric tutorial](../tutorial/02-values/numeric-operations.md#recover-from-overflow)
explain why native arithmetic uses the function's declared error boundary:
formulas stay readable without per-operator propagation syntax, while callers
handle explicit error contracts rather than stack-unwinding exceptions
(issue #861).
Shifts follow the same boundary: a count that is not an integer literal can
fail with `ShiftCountError[T]`, an out-of-range literal count is a compile
error, and left shifts still discard high bits. Casts keep trapping; float
arguments to `T.try_from` give their recoverable form with the cast's
truncation (issue #862). Integer module constants prove divisors, shift
counts and masks as their literals do (issue #863; see
[literal divisors](#literal-divisors-issue-796)).
That core also supports lexical `unchecked:` suites. Their
[build modes](../design/language/03-types/numbers.md#unchecked-blocks) followed
(local PR #924): `--unchecked trap` checks the preconditions by default,
`--unchecked assume` omits the checks outside `std`, and `unchecked trap:`
always traps; caches key on the mode. Issue #764 extends assumed suites to list,
slice-view and `Bytes` index reads, writes and borrows: indices must be
nonnegative and in range, and both bounds checks and negative normalization
are omitted. Trapping scopes, other indexing and `std` keep their contracts.
The `--unchecked` option and assumed suites were later removed, a breaking
command-line change: `--unchecked` is now an unknown option in `plenty`,
`plentyc` and `plenty script`. Every `unchecked:` suite traps on a violation.
The `unchecked trap:` spelling was removed in the same breaking change; it is
now a syntax error that suggests `unchecked:`.
The private
callback channel is removed. Initial std migration covers math helpers, bytes
and time: integer reductions preserve typed overflow payloads, separate float
helpers retain infallible IEEE values, serial pipeline sums return public
results, and key sorting transports fallible callbacks' ordinary errors.
Encoding sizes, stream extents, formatting counters, filesystem budgets and
entropy-source offsets now preserve their existing error contracts or use
bounds-proven opt-outs. Filesystem walks reserve only newly appended frames
(issue #702); an allocation-failure regression distinguishes failure before
reservation from failure while scanning a popped sibling. Coordinated adoption
of remaining std modules, tests/examples and documentation is **not complete**
and remains B14.

Core HTTP decimal/chunk sizes, networking/readiness, bounded text operations,
deterministic random helpers and testing streams are migrated. HTTP accepts the
full representable Content-Length range without overflowing an ASCII-digit
intermediate (issue #703); larger lengths remain protocol errors. HTTP and DNS
reply-buffer extents report existing allocation-capacity errors before consuming
another chunk. `FakeStream.fail_after` now returns a precise overflow result and
preserves the previous schedule on failure. Counter exhaustion returns stream
OutOfRange before mutation. Representation-limit probes exercise the actual
private helpers without huge allocations, and RNG golden/reference sequences,
text-wrap compatibility/allocation tests and testing-toolchain checks pass.

URL output sizing, process request/output extents and incremental HTTP decoder
arithmetic are migrated. URL expansion checks its final representation before
allocation; terminal scans stop at the input endpoint. Process argument encoding
reserves only additional bytes (issue #704), with zero-allocation spare-capacity
and failed-mutation tests in debug and optimized output. Existing allocation
causes remain intact. The process and readiness suites pass; incremental decoder
parity tests pass apart from the still-unmigrated actor integration.

Typed HTTP framing and client arithmetic now preserve existing typed transport
causes and progress. Complete chunk wire extents are checked before delivery;
representation failure is OutOfRange, separate from invalid transport counts.
Boundary tests use an affine cause type without constructing huge buffers and
verify allocation-free arithmetic in debug and optimized output. Client
deadline saturation, bounded counters and callback independence are explicit.
The I/O range integration and typed composition/prototype examples pass;
those cross-module dependencies were resolved by the coordinated checkpoint
below.

JSON position arithmetic now reports the existing InputTooLarge fault before
advancing a failing byte or ASCII-run cursor; input/output budgets and partial
output progress remain intact. Unicode normalization arithmetic has explicit
scalar-ceiling, successful-append and positive-index bounds. Both public APIs
are unchanged. The component's 35 runtime-check tests pass on an isolated build
target, including optimized/unoptimized boundaries and the Unicode normalization
corpus; independent review found no defects. A separately reviewed TOML/regex
checkpoint adds 40 passing component tests and preserves parse errors, document
edit atomicity, regex work/memory limits and replacement error precedence.
Public Match lengths now expose typed subtraction overflow; TOML location
exhaustion uses InputTooLarge with unavailable zero coordinates at the valid
offset. XML/CSV and broader adoption were not yet included at that checkpoint.

The coordinated numerical, transport, server and actor checkpoint is integrated
with independent source reviews. Ordinary integer SIMD operations return
lane-typed overflow results; floats and explicit wrapping operations retain
their contracts. Complex powers cover the full signed exponent range; matrix
construction/indexing and statistics keep their typed errors. Diagnostic logger,
server-report and actor counters saturate under the user-approved policy.
Exact streamed progress, allocation extents, crypto/DER/UUID and JWT time bounds
retain existing errors rather than hiding overflow.

Actor identity generations never wrap: exhausted slots and clock records retire.
Mailbox rebasing preserves every target-owned child-exit fence and prefix order;
affine callback arithmetic errors reach the parent without leaking actor heaps.
Combined targeted runtime-check validation reports 733 passes, two failures in
still-unmigrated HTTP body/cookie dependencies and one pre-existing ignored test.
Full crypto, JWT, HTTPS, standalone server/client and actor TLS tests now pass
together. The optional native-engine linalg bodies were initially unrun;
broad documentation examples, remaining modules and full measurements were
not yet included at that checkpoint.

Reviewed CLI/progress arithmetic now preserves exact work counts and output-failure
state; the countbytes example exposes its aggregate overflow contract. Dataframe
extents retain allocation-capacity causes, and plot counts/layout/rendering have
explicit bounds without changing numerical aggregates. All 48 plot tests pass;
the initial 13 dataframe native-engine self-skips were later replaced by real
engine execution: all 17 dataframe and nine linalg tests pass, including native
relocation and allocation cleanup after fixture-only arithmetic fixes.
HTTP body/cookie helpers preserve semantic TooLarge errors and multipart/upload
ownership. Actor HTTP has equivalent bounded lingering state without clamping
actual consumed bytes; its 26 TCP/TLS/control/error tests pass. Remaining HTTP
core failures still reach websocket. A reviewed proxy/helper checkpoint restores
all 19 helper tests, preserving descriptor/cancellation/RFC/bulk-scan assertions.
XML/CSV arithmetic preserves exact positions and explicit pending-output flushing
at representation exhaustion. Temporary/system/watch/SQLite wrappers and
compression retain their domain errors and resource/progress contracts; real
procfs/inotify/SQLite and gzip/Brotli interop tests run. Actor HTTP interop retains
curl and all 600 corpus mutations. Optional sqlite-vec and Docker cases remain
unrun at this checkpoint.

The final reviewed std arithmetic checkpoints cover archive, HTTP files/SSE/
WebSocket, MIME/template/markdown, sketches and diff/image. Public mutable diff
lengths return overflow Results. File metadata above i64.MAX is rejected before
conditional validators (issue #706); all 11 file adapter tests now pass after
MIME integration. The combined final component selection has 143 scoped passes,
followed by image 23, Markdown 10, math 23 and registry/index 2 passes. The index
reports no remaining diagnosed module. New byte-ring PNG filter operations are
explicitly wrapping; parser columns, numerical sketch totals and semantic output
progress remain checked rather than saturated. Independent review prompted a
Markdown source-comment correction and an image OOM fixture change to exercise
conversion rather than copying; both were applied and validated.
These are focused checkpoints, not full-suite/native/export/performance acceptance.
Reviewed parallel integer sums now expose precise first-overflow Results after
workers drain, preserving serial-prefix behavior and callbacks-once semantics.
All 30 pipeline tests pass. The initial implementation retains O(n) numeric values
and combines them serially; no performance improvement is claimed. Generated
split/count helpers have source bounds and exact extent errors; enumeration keeps
its explicit trapping boundary.
Reviewed early/advanced lessons, reference and skill examples use public callback
Results and explicit worker error handling. The reviewed generic deque, heap,
graph and LRU arithmetic checkpoint preserves public declarations and exact
allocation/ownership contracts; its 49 targeted tests pass. Full executable
documentation now has all 20 tests passing, rather than the initial 3 / 17.
Reviewed fallible tree/pipeline reducers preserve ordinary callback Results,
typed worker-error ownership and deterministic selection; 24 parallel and 37
parallel-pipeline tests pass. Pair adapters reconstruct only the existing
two-field split and retain affine field/error cleanup. Registry success alone did not cover these
generic instantiations. Native export/FFI fixture adoption preserves scalar and
fieldless error ABIs, C/C++ guard-page assertions and exact resource cleanup;
its 23 component tests pass. Repository fixtures/examples, full native and
all-features validation were not yet complete at that checkpoint. An earlier all-features
baseline compiled successfully but reported 4,465 passes, 1,109 failures and
eight ignores; 27 confirmed self-skips are included in the reported passes.
That snapshot predates the generic/native follow-ups and is not a current pass.
A newer complete gate at `ff52bd7e` compiled with 4,813 reported passes, 813
failures and eight ignores, including the same 27 optional self-skips. No failed
outer name is new relative to the older baseline, and no std-source diagnostic
remains. Reviewed borrowing, tail/stack, control/trap and flow/shared fixture
batches subsequently pass all 568 parent-run cases, including 258 identical
failed names from that snapshot. No fresh whole-suite pass is inferred from
these scoped results. Reviewed concurrency and collection fixture batches add
183 and 428 passing parent-run cases with native worker/guard-page/ownership
oracles retained. The pre-existing propagated numeric-literal context defect
(issue #710) is repaired through a non-evaluating success-payload hint. A rebuilt
main baseline rejects the original source; normal/release native regressions and
the unchanged unsuffixed-literal callable oracle now pass. Parent checks cover
all 109 callable and ten literal-form cases. One unoptimized range-generator
oracle was precisely updated with explicit user approval to require its bounded
helper and caller-provenance calls; this does not establish zero-call or
performance equivalence.

Reviewed generalized initializer errors preserve exactly the declared E, including
generic whole-result parameters, aliases, named defaults and constructor values.
Construction adds no AllocError implicitly. Partial initialization and affine
error/default ownership are tested in both native modes; all 114 constructor/
checked-default cases pass. Issue #709's partial-self closure-capture guard is
integrated, while destructor/context exits remain infallible and C-export error
layouts are unchanged. Generator/serial-pipeline fixture adoption has 184 passing
cases with suspension, fusion, allocation and drop oracles intact; its corrected
imported-callback test separately proves inlining and isolated cold/warm/edit cache
behavior. HTTP qualification retains real TCP/TLS/curl/corpus/installed-toolchain
assertions, with 15 passing cases and precise aggregate-overflow context. These are
scoped checkpoints, not a substitute for the red whole-workspace baseline.
The historical `af8aa15d` gate had 5,375 reported passes, 259 failures and
eight ignores. After the reviewed final fixture and example batches, the complete
host gate at `2ef36dce` passes 5,650 tests with zero failures and eight existing
ignores. All 259 exact failed names now pass, along with sixteen new outer tests;
all 27 known optional self-skips execute their bodies. Real native dataframe,
linalg, tutorial engine, Docker, libFuzzer and Neovim execution is recorded.
Existing external engines were not rebuilt; transient host-tool conditionals are
not exhaustively traced. Two selected ignored trials pass separately. This green
snapshot does not establish performance acceptance or validate the pending shared
Unit checked-suite repair (issue #712). Reviewed shipped examples and structure companions pass 20 structure tests and all three
exhaustive-example tests. The explicitly run sqlite-vec transaction/inference
preservation trial passes with deterministic test inference, not a real embedding
model. Local skill assembly passes 19 sync tests and 152-page/837-target link
validation; no publication, agent trial or performance acceptance is inferred.
A native adapter audit found and repaired inline sort-error ownership (issue
#711): typed caller-owned storage now receives the payload before the comparator
returns. Reviewed native range/managed-error and layout regressions pass in both
modes without heap allocation; all 21 checked-default cases pass after parent
integration. Native probes did not reproduce wrong output before the repair;
the pre-repair structural regression distinguishes the lifetime/layout fix.
The independently reviewed Unit checked-suite verifier repair (issue #712) is
also integrated: Unit success preserves its entry type stack, while nonunit
behavior remains unchanged. Five verifier tests and four native both-mode tests
cover mutations, cleanup, propagation and floating division. A new comparison
baseline fork contains the identical production repair, explicitly labelled
“main + #712 fix”; final common-fix build and full-gate validation remain separate.
Reviewed call-retention probes preserve their arithmetic and error oracles and
require actual optimized native leaf calls, not source-policy inference.
Independent final-pin untimed review accepts all 124 check/native-build
configurations, 284 exact runtime cases and six optimized native call gates on
the common-fix baseline/candidate pair. The full 1000/4000-unit corpora compile
and execute their designated checksum entrypoints in all four modes and both
generated profiles. All 24 cleanup outcomes pass; four C/I zero-allocation
intervals have four genuinely allocating controls. These bounded calling-thread
checks do not establish allocation totals, timing, size or whole-suite acceptance.
Reviewed checkpoint continuation observes all 5,667 registered pairs across
stages: 5,659 passes and eight normal ignores, including all 27 optional bodies.
The separate uninterrupted post-#712 run completes both zero-test doctest packages
but fails one Caddy readiness assertion: concurrent fixtures selected the same
HTTP port. Its 5,658 passes, one failure and eight ignores remain a failed gate;
issue #719 tracks a separate fixture fix, not an established arithmetic regression.
A later user-approved isolated fork applies only that reviewed Rust fixture patch,
leaving production compiler/runtime/std and native Plenty fixtures unchanged.
Its uninterrupted host gate passes 5,669 tests with zero failures and eight normal
ignores, including all 27 optional bodies and ten added fixture helpers; both
actual zero-test doctest packages complete. Independent review accepts this bounded
host qualification. Neither PR branch is merged or rewritten, and the earlier
failed run is not relabelled. Missing wrapper classifications, sampled-process
limits, older compatible engines and the disclosed non-test pre-clean observation
gap remain explicit limits.
Exploratory runtime/compiler/code smokes pass 16 runtime samples, 32 compiler
samples and 12 code reports, retaining full corpus sizes, native oracles, optimized
call gates and allocation-proof integrity. One sample without warmups is not
performance acceptance. The first two-job profile attempt remains blocked before
either producer by issue #731's authenticated-system-tool alias defect. The
reviewed repair preserves strict non-tool alias rejection and consumes the exact
authenticated record bytes; 102 profile and 182 combined controller mocks pass.
The new external driver passes independent review and 58 synthetic methods, then
a fresh two-job smoke succeeds.

The full approved schedules complete serially: 2466 timed general jobs (366
warmups and 2100 samples), all 22 code reports and all 16 official profile jobs.
Exact attributed requests and approximate binary-unit byte displays remain
separate metrics. Independent evidence review finds no issues with collection,
not a general speedup or whole-proposal acceptance. Existing optimized code is
inspected in 20 representative native symbols: guard/result/cleanup/return
structures are accounted for, including the C→I corpus's extra widening/tag test
and shared-cleanup differences. A bounded native/export audit establishes no
new defect; neither review claims universal ABI coverage.

The compiler benchmark template now uses precise independent arithmetic Results,
without changing the original workload, controls or five tests. Four new tests
bring its example suite to nine passes, including actual 1000/4000-unit checking,
native checksums and mutation/failure paths. Fifteen arithmetic integration tests,
formatting and strict workspace/all-target Clippy pass. Frozen comparison inputs
remain unchanged. See [collected results and limits](checked-default-validation.md)
for distributions, attribution, source bridging and bounded code analysis.
Separate pre-existing archive-decimal and PNG-framing limits were recorded
as issues #705 and #707, outside these arithmetic checkpoints. The
[archive decimal boundary fix](libraries.md#b38-library-breadth) addresses #705.

Class match patterns shipped with issue #558.
Outstanding conveniences stay **B14/B71** in the [backlog](../backlog.md).

## B16: Values and syntax

[`while pattern = expression:`](../design/language/04-expressions/loops.md#looping-while-a-pattern-matches)
binds a matching value for one iteration and exits on a mismatch. A queue
consumer can pop and process an item in the same test.

Unit `()` is an ordinary value type (issue #870): it binds, passes as a
direct or generic parameter, instantiates user generic data, classes,
protocols, closures and function values, and is stored in fields, tuples,
lists, dict values, `Box`, `Shared`, generators and channels. Generic helpers
such as `std.sync.send_before` therefore accept `T = ()` and report
`SendBeforeError[()]`. Unit is not hashable, so it is not a set element or dict
key. Its representation is unchanged: one dummy word, so storage is not yet
zero-size outside the channel ring; see
[unit](../design/language/03-types/index.md).

Block `if`/`elif`/`else` supports whole-RHS bindings, single-place assignments,
and explicit returns with the same contextual types, cleanup and lifetime
restrictions as match-valued statements (issue #674). Arbitrary expression
nesting remains intentionally unsupported; see
[conditional values](../design/language/04-expressions/branches.md#an-if-as-a-statements-value).

Tuple component borrows (issue #68), once-only numeric augmented-assignment
index evaluation (issue #32), checked casts/explicit wrapping conversions
(issues #39/#65), `RangeError` conversions and unsigned-negation checks
(issues #66/#67) shipped. Copying [slice syntax](../design/language/04-expressions/slices.md)
and `NonZero[i64]` range/slice steps shipped (issues #579/#584, local PR #698).
Negative literal tuple indices are supported (issue #583); nested `Shared`
handles gain owners in copies/slices (issue #582).

Hex/octal/binary integer literals and `\u{...}` string escapes shipped
(issues #563/#564). `@redacted` classes/enums format as `TypeName(@redacted)`
through automatic paths, including std secret-bearing types (issue #586).
`Bytes` now prints a round-tripping byte literal (issue #596).
See [numbers](../design/language/03-types/numbers.md),
[text escapes](../design/facilities/01-builtins/text.md#escapes) and
[redacted types](../design/language/03-types/classes.md#redacted-types).
Recursive tuple match patterns and nested tuple unpacking in declarations,
assignments, loops, comprehensions and generator-expression targets shipped
(issue #675). Product coverage,
affine cleanup and borrowed component loans use the existing pattern and tuple
machinery. Guards, general aliases and starred targets remain unsupported; see
[matching](../design/language/04-expressions/matching.md#tuple-patterns) and
[tuples](../design/language/03-types/tuples.md).

Remaining inference/value candidates stay **B16** in the [backlog](../backlog.md).

## B17: Tooling and packaging

[Release automation](../development/releasing.md#release) checks the starting commit
against GitHub main and successful CI before invoking cargo-release. Tag pushes
build and publish versioned assets without repeating the CI suites.
[Native qualification](../development/ci-workflow.md#native-os-qualification)
keeps stable checks in portability, pinned builds in archives and timing in unified CI.

[Multiple transitive dependency versions](https://github.com/plentylang/completed-proposals/blob/main/multiversion-dependencies.md)
are implemented with exact source identities, one outgoing mapping per source,
per-owner direct-name uniqueness and distinct compiler nominal/generic/boxed
identities. Version-2 locks preserve edge-specific pins and migrate old locks
without refreshing commits. Targeted alias/path/owner-edge updates, duplicate
and provenance inspection, explicit graph/test ownership, and per-linked-closure
`shared-resources` checks complete this design's scope. Independent workspace
programs can retain different instances in one lock; path sources remain live.
There is no registry solver, implicit upgrade policy or global runtime isolation.
See [packages](../design/toolchain/01-building/packages.md#dependencies).

[`plenty script`](../design/toolchain/01-building/scripts.md) delivers executable
shebang scripts, lossless Unix argument forwarding, strict optional embedded
manifests, isolated path/Git resolution, cached and durable locks, and original-source
diagnostics. Per-script private cache state and resolution locks keep generated files
out of source directories; warm runs reuse objects and eligible Linux executables.
Check/compile modes, editor header handling and cache inspection/cleanup accompany
the runner. A script test command and broader executable-cache platforms remain
outside this delivery. The [completed proposal](https://github.com/plentylang/completed-proposals/blob/main/single-file-scripts.md)
records the rationale (local PR #851).

File imports/visibility, reserved embedded `std`, the `plentyc`/`plenty` split,
strict manifests, pinned Git/path dependencies, locks/offline mode, workspaces,
project commands/tests, per-target build reuse and `--package-graph` shipped
(issue #45, local PRs #124/#130). Native artifacts use a fixed baseline,
deterministic archives and runtime path remapping (issue #58). Release archives
and distribution smoke tests are established (issue #151, local PR #187);
[releasing](../development/releasing.md) owns the current workflow.

Default stripping/`--no-strip` (issue #500, local PR #575), removal of linked
Rust panic/backtrace code (issue #503, local PR #576), executable size budgets
(issue #502, local PR #580) and reachability-rooted destructors
(issue #506, local PR #581) reduce unused native linkage. Release/no-strip
option ordering is fixed (issue #590, local PR #732).

Single-file compile-and-run now caches linked executables by default on
supported Linux toolchains, including hashbang launches. Native dependency
and toolchain identities invalidate reuse; entries share cache inspection,
cleanup and eviction. Linker wrappers, including GCC-private overrides, are
excluded before executable lookup (issue #676). Wrapper regressions isolate GCC's
private search paths and verify linker selection, including the manylinux GCC
toolchain that prefers its private `ld` over PATH (issue #679). Explicit build
outputs, project runs, custom linkers, non-Linux hosts and instrumented builds
still link normally.
See the
[executable cache contract](../design/toolchain/02-architecture/cache.md#single-file-executables).

The [language server](../design/toolchain/01-building/language-server.md)
provides diagnostics, hover, definition, completion and simple-local inferred
type hints, with Neovim integration (issues #155/#554, local PR #196).
Find references searches the declaring package and the workspace members that
depend on it, through the package index shared with move-to-module (issue
#821, slice 1). Rename of module-level declarations, import aliases and locals
is checked before and after the edit and refuses what it cannot verify
(issue #821). References and definition resolve named arguments, constructor
keywords, `case` variants and fields, and variant constructors (issue #876,
slice 1). References cover members in uninstantiated generic bodies, by the
types written there, and rename covers fields, methods and enum variants
(issue #876, slice 2), and parameters with their named arguments (issue #876,
slice 3).
Compile-time constants/static assertions, embedded data and `if const target.*`
shipped (local PR #628). Module constant indexing and import/module diagnostics
were improved (issues #562/#568/#587).

Import-binding warnings use the existing CLI/LSP warning channel (issue #818).
Resolution counts uses in all declarations, including type positions and generic
bodies, independently of executable reachability. Package targets keep their
own import scopes, and an unused binding still loads and checks its module.
The [warning contract](../design/toolchain/01-building/warnings.md#unused-import)
explains intentional validation imports and target-conditional scope.

The local [semantic-search trial](../development/semantic-search.md) has
repository extraction, incremental synchronization/deletion detection and hybrid
queries in Plenty. The [repository script](../development/semantic-search-corpus.md)
runs with `plenty script`, verifies setup assets and uses a native tokenizer
and ONNX helper while retaining the existing index identity.
[Packages](../design/toolchain/01-building/packages.md) and
[linking](../design/toolchain/01-building/linking.md) own current contracts.
Outstanding tooling/investigation scope stays **B17** in the [backlog](../backlog.md).

Engine-notices packaging reads the Plenty version directly from the root
`Cargo.toml` with Python's TOML parser, avoiding the nested Bash version lookup
that failed in Windows release CI (issue #687). Regression fixtures cover release
and prerelease versions, LF/CRLF manifests, unrelated version keys and a repository
path with spaces/Unicode. These local fixture checks do not substitute for a
native Windows release build.

Generated standard-library foreign wrappers retain their loader provenance for
unused-definition pruning (issue #688). Bare unused `std.dataframe`/`std.linalg`
imports emit no engine symbols in debug or optimized objects; required native
calls retain ordinary engine discovery. This fixes the Windows release smoke
failure after packaging; native Windows CI must still confirm the archive run.
Windows executable emission also omits unreachable user helpers and generators
from its temporary COFF object (issue #690), eliminating native imports only
those bodies require. Explicit objects, library objects and dumps retain their
inspection contract; missing reached imports remain linker errors. Actual COFF
links cover the unused-helper case and a reached-call negative control, in
both optimization modes. Native Windows execution remains a CI qualification
requirement. See the [emission policy](../design/toolchain/02-architecture/emission.md).

Distribution output appends the native executable suffix to the source stem
(issue #697), producing `analysis.exe` on Windows while preserving dotted stems
and Unix names. Filename regression tests cover both suffix conventions; the
existing native archive smoke test still checks dataframe distribution and
relocation. Native Windows execution remains a CI qualification requirement.

### Script Git dependencies with a symlinked cache

Issue #1064 fixes valid Git dependencies being rejected when a script's
[cache path](../design/toolchain/01-building/scripts.md#storage-and-locks)
contains a symbolic link. Resolution checks package directories against the
canonical checkout root. CLI tests cover loading a Git dependency through a
symlinked cache ancestor and rejecting a package directory that escapes its
snapshot.

## B21: Documentation authoring

Executable Markdown checked by `tests/test_tutorial.rs` remains the lesson
source; generated literate lessons were evaluated and not adopted
(local PR #537). See the [documentation design](https://github.com/plentylang/completed-proposals/blob/main/entrypoints-modules-and-tutorials.md).
This is a concluded decision, not an implementation waiting in the backlog.

## B22: Native concurrency

Scoped native threads, structural eligibility/reachable effect checks, consuming
jobs with failed-start ownership, bounded MPMC channels, executors, ordered
fallible map/tree reduction, cooperative cancellation, timed waits and
receive-pair selection complete the committed batch. Named workers accept owned
arguments and map callbacks share eligible immutable reusable environments
(issue #28). Sending-task join/shutdown guards (issues #12/#74), receiving-worker
join checks (issue #108) and blocking future-result checks (issue #109) landed.

Atomics/mutexes can be shared through scoped loans or `Shared`, with cycle and
lock-held wait checks (issue #326, local PR #366); HTTP client sharing followed
(local PR #369). Parallel terminals drain before return and borrow list sources
in place (issue #455, local PR #571). Foreign calls whose `.plentyi`
declaration carries the binding author's
[`@thread_safe`](../design/facilities/04-interop/trusted-declarations.md#worker-threads)
promise are certified on workers, including from destructors; unannotated
calls stay rejected (issue #772). Opaque types declared
[`@thread_movable` or `@thread_shareable`](../design/facilities/04-interop/trusted-declarations.md#opaque-types-on-worker-threads)
may be held by worker code and cross as their contract allows; every
`std.dataframe` and `std.linalg` call is `@thread_safe`, and dataframe values
built in steps use movable builders so no call writes through a shareable
pointer (issue #833). Channels accept unit messages as wake-only signals; a
unit queue stores only a count (issue #790). Workers submit through a
nonblocking [`Submitter`](../design/facilities/03-concurrency/executors.md#submit-from-workers),
with a check that a submitting job does not wait without a time limit on a
queue, token, mutex, or joined thread its submitted jobs can reach (issue #789).

Worker joins and nested submissions now share [reachable list factory facts](../design/facilities/03-concurrency/executors.md#submit-from-workers).
An unused factory in a closed executable no longer adds a spurious provider-lock
hazard or poison the [native stack proof](../design/toolchain/02-architecture/emission.md).
Tests run the SQLite row workers in both compilation modes, reject the called
factory, and check modules with no list factory. Selection is still matched by type, not by value.

Shutdown summaries distinguish unknown future waits from unknown shutdowns
(issue #893, bounded precision): unrelated capture-free callbacks with data-only
signatures no longer reject borrowed-pool or `Submitter` submission helpers.
Executor regressions cover direct/transitive/recursive callbacks, pool authority,
callee-owned cleanup, sender/lock capabilities, erasure and destructor limits.
Concrete effects remain visible after unknown calls. Pool identity/order,
unrelated concrete local pools and aggregate-argument coverage remain limited;
this is not general effect inference or a deadlock-freedom proof.

Shutdown diagnostics retain deterministic, bounded call-chain witnesses and
callee source positions (issue #894). Both handed-pool and callee-owned-pool
checks distinguish discovered shutdown/owned cleanup from assumed opaque-call
effects, preferring concrete witnesses. Cached effects and their explanations
share one summary per specialized function. Tests cover recursion, long chains,
missing bodies, capability-bearing/erased callbacks, owned cleanup and source
provenance. This changes explanations, not the accepted program set; pool
identity/order and aggregate-only argument limitations remain unchanged.

See [threads](../design/facilities/03-concurrency/threads.md),
[channels](../design/facilities/03-concurrency/channels.md),
[executors](../design/facilities/03-concurrency/executors.md) and
[parallel operations](../design/facilities/03-concurrency/parallel-map.md).
Broader concurrency/task models stay **B22** in the [backlog](../backlog.md).

## B29: Generic checking

Callable bounds on data, use-site instantiation diagnostics and per-value
argument blame (including aliases/projections) shipped
(issues #40/#518/#519/#526, local PRs #620/#638). Generic class/enum methods are
checked/emitted when used or required by a protocol/destructor
(issue #515, local PR #616); `--check-all-methods` checks the program's own
instances, not dependency/std types (issue #517, local PR #621).
See [generic data](../design/language/07-generics/data.md).
The [library-owned operations investigation](https://github.com/plentylang/completed-proposals/blob/main/library-owned-operations.md)
completed in issue #145 (local PR #177): existing owning wrappers and optional
capabilities meet the assessed use cases; no language or stdlib change was approved.
Future default/final methods and private-hook grants belong to the separate
[protocol-body proposal](../proposals/protocol-method-bodies.md).
Additional bounds/default-body contracts remain **B29** in the [backlog](../backlog.md).

The [boxed protocol investigation](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols.md) records a
proposed `Box[P]` contract, compiler/runtime integration map and qualification
criteria. Four original probes established the then-current rejection of protocol-valued
boxes, concrete boxed method calls, and single-method erasure of class/enum
instances through `BoxedCallable`. The subsequent implementation adds explicit
`Box[P](value)?`, shared/mutable
method tables over one concrete payload, fixed protocol argument inference,
identical-protocol generic bounds, aggregate storage and descriptor-driven
cleanup. Executable lessons cover heterogeneous lists and dictionary values.
Borrowed outputs, consuming or generic requirements, copying, keys and native
transfer remain unsupported. `Shared` contents and hidden executor/future, channel-endpoint or
erased-callback payloads are conservatively rejected. See the
[implemented contract](../design/language/07-generics/boxed-protocols.md).

### Static protocol associated types

When a method's return type has the wrong shape for associated type
inference, the diagnostic names the method, its actual return type and the
protocol's required return type (issue #1082).

A structural protocol can name a type determined by its required method
signatures. Generic functions can project the type through a bound and require
exact equality between projections without exposing another type parameter.
The compiler resolves the projection during specialization. The
[reference](../design/language/07-generics/protocols.md#associated-types)
documents the inference and visibility rules. The [executable tutorial](../tutorial/09-generics/associated-types.md)
applies projections to device readings, configuration parsing, catalog lookup,
and alert delivery. Integration tests cover
explicit and inferred calls, equality conflicts, unused requirements, built-in
bounds, and cross-module visibility.

Generic method requirements, protocol boxes, anonymous-sum forwarding, and
recursive associated constraints remain outside this subset.

## B32: Callback storage

Owned concrete reusable/consuming environments and worker eligibility work in
ordinary aggregates. Explicit fallible `BoxedCallable` supports heterogeneous
owned shared-call storage (issue #25). `BoxedMutCallable` stores mutable
closures behind a mutable-borrow call, and `BoxedOnceCallable` stores one-shot
jobs whose call consumes and frees the box (issue #871). The reference
compares every callback kind by position and cost, and a mismatch between two
closure producers suggests the matching erased owner. See the
[storage decision](https://github.com/plentylang/completed-proposals/blob/main/stored-closures.md) and
[boxed callable reference](../design/language/06-functions/05-boxed-callables.md).
Borrowed and worker-bound erased modes stay **B32** in the [backlog](../backlog.md).

## B36: Named arguments and defaults

Named functions/methods/constructors have static name binding, source-order
argument evaluation, fresh per-call defaults, callee-local propagation and
nonescaping default loans. See [call rules](../design/language/06-functions/01-signatures-and-calls.md)
and the [completed design](https://github.com/plentylang/completed-proposals/blob/main/named-arguments-and-fresh-defaults.md).
Additional call forms stay **B36** in the [backlog](../backlog.md).

## B37: Ordering

Natural list sorting, swap and multi-target assignment (issue #31), lexicographic
strings (issue #22), allocation-free unstable `sort_by_key`/fallible `sorted`
(issue #64) and tuple relations/heap ordering (issue #111) shipped. Runtime
introsort with heapsort fallback uses generated native key comparators and
cached tuple field offsets (issue #331).
`sort_stable_by_key` keeps equal keys in input order with a merge sort whose
`floor(n/2)`-row workspace is reserved before any move, returning
`AllocError` with the list unchanged; ordered input allocates nothing
(issue #806).
Tuple operators compare components with their own operators, as Rust's tuple
`PartialOrd` does: signed zeros are equal and a NaN component makes every ordered
relation false. Sorting keeps its separate total order (issue #616, superseding
the total tuple-operator order of local PR #771).
See [lists](../design/facilities/01-builtins/lists.md).
Additional ordering contracts stay **B37** in the [backlog](../backlog.md).

## B72: State and ownership

HTTP assembly no longer needs placeholder heads, empty-string copies or dummy
Results (issues #134–#136). Owned method receivers reuse by-value call rules;
`std.text.Builder.finish()` adopts them. Field moves from owned locals/`self`
are path-tracked with reassignment and cleanup rules (issue #534).
The [owned-response experiment](https://github.com/plentylang/completed-proposals/blob/main/typestate-response-experiment.md)
validated retry ownership, partial-write reporting and exactly-once cleanup,
without implementing real HTTP integration. See [field moves](../design/language/05-ownership/01-bindings-moves-and-copies.md#moving-fields).
Remaining experiments/ownership extensions stay **B72** in the [backlog](../backlog.md).

## B75: Fluent pipelines

All four [proposal stages](https://github.com/plentylang/completed-proposals/blob/main/fluent-iterators.md) shipped: local
borrowed/owned fused plans, adapters/pair callbacks and fallible terminals;
explicit owned `.generator()` conversion; chain/flat_map and callback-free
filtering/reductions; resumable/lendable plans; and explicit chunked parallel
terminals. `std.iter` was removed in favor of this surface (local PR #545).
Generator methods resolve concrete producers (issue #401), known lengths reserve
capacity, and affine cleanup/callback performance fixes landed
(issues #398/#399/#452/#455).

Delivery evidence includes local PRs #540/#543/#546–#548/#551/#552/#554–#556/#560/#562;
issue #371 is fixed. See [pipelines](../design/language/09-iteration/06-pipelines.md)
and [callback measurements](../development/profiling-pipeline-results.md#serial-pipeline-callbacks).
The [iteration tutorial](../tutorial/05-iteration/pipelines.md) teaches filter/map chains,
fallible callbacks, and parallel terminals with executable examples.
[Streaming worker results](../design/language/09-iteration/06-pipelines.md#streaming-worker-results) adds ordered and ready-batch merges with bounded in-flight work, serial adapters, and fallible iteration.
Only the remaining extensions are **B75** in the [backlog](../backlog.md).

### Diagnostic for advancing borrowed pairs (issue #1061)

When a pipeline item contains a reference inside a pair, `next` rejects it.
The diagnostic now suggests mapping to an owned value before calling `next`
or unpacking the pair in a `for` loop to use its components directly.
The pipeline diagnostic regression test checks both suggestions.
Pipeline map callbacks still require owned results.

### Pairing unequal iterators

The serial [`zip_longest` adapter](../tutorial/05-iteration/pipeline-sources.md#pair-lists-of-different-lengths)
preserves every accepted item from either input. Callers can supply a fill value once for all missing items, or omit it to distinguish missing items from reported values with two options.

## B84: Copy classes

Nongeneric `@copy` classes copy on ordinary use when every field copies and no
`__del__` is declared (issue #535, local PR #655). This also introduced the
closed declaration-annotation mechanism. See [copy classes](../design/language/03-types/classes.md#copy-classes).
Generic `@copy` classes copy when their type arguments copy, and a field that moves for every argument is rejected at the class; the built-in `CopyType` bound requires a type argument that copies (local PR #785). Dictionary keys remain **B74** in the [backlog](../backlog.md).

## B90: Owner-to-view conversion

Issue #847 extends shared call borrowing to `&substr` parameters: whole strings
in bindings, fields, collection elements, and temporary expressions borrow
implicitly, as at `&str` parameters. The call preserves argument order, source
loans, and full-expression temporary cleanup without copying or retaining text.
Annotated view locals still require an explicit borrow; other view types keep
their existing conversion rules.

Issue #865 applies the same rule to shared `&[T]` parameters: a bare owned
list, `Bytes`, `bytes` value, projected owner or call result is lent as if
written `&xs`, including at generic `&[T]` parameters. `&mut [T]` parameters
still require `&mut`.

`&xs`, `&mut xs`, `&s`, reference bindings and `b"..."`/`str` literals convert
to whole views at view types, and `&Shared[T]` converts to `&T` like `Box`
(local PR #784). Byte-reading std APIs, including the prelude byte writers and
every public read-only `&Bytes` input, take `&[u8]`, and `ByteSource` is
removed; `&b"..."[a:b]` views literal data and a shared view argument can view
a call result (local PR #800). See [slice views](../design/language/04-expressions/slices.md#slice-views)
and the [proposal](https://github.com/plentylang/completed-proposals/blob/main/consistency-rules.md#rule-3-an-owner-converts-to-its-view).

## Retired foundations

These original B IDs have no separate active initial-delivery task. A delivery
may have later evolved; use linked references for today's behavior, particularly
dictionary writes and exact target support.

| ID | Delivered scope / decision |
| --- | --- |
| B01 | Linker selection via CLI/Rust options, cc-compatible drivers, verbose output, argument fidelity and deterministic native/mock tests; mold/lld preference (issue #314). [Linking](../design/toolchain/01-building/linking.md). |
| B02 | Application object output and embedded-runtime extraction without a linker on PATH, with external-driver tests. [Commands](../design/toolchain/01-building/commands.md). |
| B03 | Validation of the packaged x86-64 Linux GNU target, runtime triple and pointer layout before emission. This does not claim additional targets shipped. [Runtime packaging](../design/toolchain/02-architecture/runtime.md). |
| B04 | Trusted `.plentyi` C scalar/opaque-pointer imports and native ABI fixtures. [Declarations](../design/facilities/04-interop/trusted-declarations.md). |
| B05 | Ownership-aware pointer/UTF-8/C-string adapters, opaque handles, cleanup and partial/failing transfer fixtures. [Adapters](../design/facilities/04-interop/borrowing-text.md). |
| B06 | Static/shared C exports, scalar/Result adapters, factories/destruction, transfer contracts, embedded interfaces, SHA-256 guards and verification. [Exports](../design/facilities/04-interop/exports.md). |
| B07 | Typed resident runtime loaders, exact metadata/symbol checks, ownership-preserving adapters and allocation-free error tests. [Loading](../design/facilities/04-interop/loading.md). |
| B08 | Function values, explicit reusable/consuming closure environments, factories/inference, callable constraints, captured generator frames and lifecycle cleanup. [Closures](../design/language/06-functions/03-closures.md). |
| B09 | Initial generic classes/enums, `IntType` bounds, inference, generic methods, structural contracts, specialization limits/reuse and allocation/drop checks. [Generics](../design/language/07-generics/index.md). |
| B10 | Box/collection-bounded self/mutual recursive source types and aliases, finite type graphs, and allocation-free cleanup of 100,000-node chains on a 256 KiB stack. [Recursive data](../design/language/03-types/recursive-data.md). |
| B15 | Qualified/nested/or/scalar patterns, inferred generic arguments, whole-scrutinee `case _ as name` and match-valued bindings/assignments/returns (issues #36/#114/#118). Omitting user enum qualifiers was declined. [Matching](../design/language/04-expressions/matching.md). |
| B25 | Concrete inline generator frames, producer specialization and no-allocation construction/move/resume/drop tests. Resume scratch storage covers the full inline yield layout, including large records (issue #768). [Generators](../design/language/09-iteration/03-generators.md). |
| B26 | Copyable inline ranges with allocation-free calls, indexing, membership and repeat traversal. [Ranges](../design/facilities/01-builtins/ranges.md). |
| B30 | Ordinary nested updates without enclosing copies/allocations, with saved-index/RHS ordering and alias/failure cleanup tests. Dictionary updates subsequently moved to `insert`/`get_mut` (issue #580). [Assignment](../design/language/04-expressions/assignment.md). |
| B31 | Callable-simplicity audit retained `Callable`/`Closure`, ordinary generic callback records, mismatch guidance and closure source locations (issue #24). |
| B34 | Bounded post-concurrency cleanup/review through local main `736fe80`: ownership, diagnostics, inline storage, cleanup, typed reporting, collection conveniences, compiler scaling, reproducibility and docs. Later channel checks are recorded under B22. |
| B35 | Inline classes/tuples/enums with allocation-free storage construction, recursive heap boundaries and boxed C handles (issue #17). Fallible argument expressions/custom initializers retain their failures. [Classes](../design/language/03-types/classes.md). |

Other retired premises: deterministic runtime cleanup replaces leaked string/heap
storage; strings already carry lengths and embedded NULs; the precompiled runtime
is embedded, not rebuilt from C per program. Function type inference, unit type
arguments in function specializations (issue #110), catch-all matching and the
mdBook migration are delivered. Integer bitwise operations, checked shift counts
and explicit wrapping arithmetic shipped for issue #33.

[Outstanding work](../backlog.md) is not duplicated here.

## Constructor function values

B93's constructor subset (issue #618): class constructors and payload-bearing
variants, including `Some`, `Ok`, and `Err`, are positional function values.
Concrete expected callable results specialize generic constructors; explicit
instances work without context. Pipelines accept constructor values, and shared
or mutable callback arguments can borrow their code addresses. Fallible class
initializers keep `Result[Class, AllocError]` as their callable result. See
[function values](../design/language/06-functions/02-function-values.md) and
[B93 delivery](#b93-callable-forms).

## B95: Integer domain types

`Positive[T]` and `NonNegative[T]` for signed integers now provide literal
conversion, fallible run-time conversion, private construction, `.get()`,
domain-preserving arithmetic with checked overflow, ordinary comparisons,
copying, scalar formatting and hashing. Explicit `NonZero.from(positive)` and
`NonNegative.from(positive)` widen without failure or allocation.
Invalid element diagnostics suggest `NonZero[uN]` or `uN` only for unsigned
integers, not floats or other unsupported types (issue #700).

See [integer domains](../design/language/03-types/numbers.md#positive-and-non-negative-integers).
Plain integer dividends accept `NonZero[T]` and `Positive[T]` divisors for
`//`, `%` and augmented assignment, preserving floor semantics while omitting
the zero guard (issue #664). A `NonZero` divisor retains signed division
overflow handling; a `Positive` divisor also removes the impossible `-1`
overflow/remainder guard. Checked blocks infer only the remaining failures.
The std migration is [B95: Std limit domains](#b95-std-limit-domains).

## B95: Positive concurrency counts

Builtin `channel` capacity, `ThreadPoolExecutor` worker/queue counts and
parallel pipeline `chunks` now take `Positive[i64]` (issue #665). Literals
are checked at compile time; computed counts use `Positive.try_from` once.
Channel construction returns `AllocError`; `PoolError` retains only
`Allocation(AllocError)` and `Thread(ThreadError)`. Parallel chunks need no
run-time positivity trap. Existing queue ownership, startup rollback, bounds
and allocation-failure contracts are preserved.

See [channels](../design/facilities/03-concurrency/channels.md),
[executors](../design/facilities/03-concurrency/executors.md) and
[parallel chunks](../design/language/09-iteration/06-pipelines.md).
The remaining std APIs are [B95: Std limit domains](#b95-std-limit-domains).

## B95: Std limit domains

Std parameters and `Limits` fields with a fixed lower bound of 0 or 1 take
`NonNegative[i64]` or `Positive[i64]`, completing migration groups A–C of the
[domain types proposal](https://github.com/plentylang/completed-proposals/blob/main/domain-types.md). This covers
url, kv, markdown, json, toml, xml, regex, template, text, fmt, report, log,
csv, io, process, fs, tempfile, system, archive, compress, image, stat, math,
sketch, http (client, body, form, multipart, typed, websocket), jwt, crypto
and the actor, actor networking, TLS and HTTP server entry points.

The now-impossible `Err` cases are gone: `UrlError.InvalidLimit`,
`BodyError.InvalidLimit`, `KvError.InvalidLimit`, xml `Fault.InvalidLimits`,
`CsvError.OutOfRange`, `BytesError.OutOfRange`, `StartError.Limit` and
`SystemError.InvalidInput` among them. Fixed ceilings (json and xml depth 1024,
regex nesting 1000, template and fmt depth 64, hkdf size 8160, actor heap
limit, image dimensions) trap with a message naming the operation and
argument. `std.actor.net.connection` returns `AllocError`. The
[conventions](../design/stdlib/conventions.md#invalid-arguments) state the rule
for new APIs.

`std.http.Limits.max_line`/`max_head` (`>= 2`) stay `i64` until `Bounded`
(B96). Fixed std ceilings now reject statically known out-of-range arguments
(issue #686), including module-domain constants, named arguments, generated
config constructors, direct field updates and `replace` of a field. Std-only
metadata preserves the existing integer types and runtime traps for dynamic
values; indirect calls and writes through separately borrowed fields keep those
runtime checks. See [the checking mechanism](../design/toolchain/02-architecture/frontend.md#std-ceiling-checking).
Std first used private getter functions for constant limits;
domain-typed module constants (issue #685) replaced them.

## Local dictionary views

B91's dictionary-view consistency slice (issue #624) makes `values()` and
`items()` reusable shared local views with constant-time `len` and pipeline
sources. Set observations, algebra, and filter mutations accept dictionary
key views. Views keep their dictionary borrowed and remain local-only; mutable
value/item iteration stays immediate. See [dictionary views](../design/facilities/01-builtins/dictionaries.md#snapshots-and-views)
and the [B91 delivery](#b91-iteration-sources).

Issue #803 documents `(&mut d).values()` and `(&mut d).items()` as the way to
[update every value](../design/facilities/01-builtins/dictionaries.md#updating-every-value)
without a per-key `get_mut`. `values_mut()`, `items_mut()` and `iter_mut()`,
indexed field or method writes, and writes through a shared value loop now
name that form in their diagnostics.

## Structural key diagnostics

Rejected dictionary keys, set members, key views and `KeyType` arguments now
identify the first unsupported nested component in declaration order. Paths
name class fields, enum variants and one-based payload/tuple positions; custom
cleanup and anonymous sums have specific explanations. Key admission remains
unchanged. See [the generic constraint reference](../design/language/07-generics/index.md#finding-an-unsupported-key-field)
and [B74](../backlog.md#stdlib-driven-language-ergonomics) for remaining key design decisions.

## Optimized builds by default (issue #723)

All compilation entry points now optimize generated code by default. The
[fast-compile profile](../design/toolchain/01-building/packages.md#profiles)
trades runtime optimization for shorter compilation without changing language
checks. Package output uses `target/optimized/` and `target/fast-compile/`;
`--release` remains an alias for the default. Profile-separated cache reuse and
explicit two-profile regression tests accompany the change. Integration with
call-site inlining preserves caller handling of C string conversion errors
(issue #724) and shared cleanup for tail calls with managed locals (issue #725).

## Literal divisors (issue #796)

A `//` or `%` divisor written as an integer literal now removes the arithmetic
errors it rules out: a nonzero literal adds no `ZeroDivisionError`, and a
literal other than `-1` adds no signed `OverflowError[T]`, so `x // 2` needs
no error contract. Constants, variables and guards still prove nothing; typed
`NonZero[T]` and `Positive[T]` divisors carry other proofs. See
[checked blocks](../design/language/03-types/numbers.md#checked-blocks).

An integer module constant now proves what the literal it folds to proves, as
a divisor, a shift count, or the mask in `n & L`, including imported, aliased
and forward constants and those initialized by constant expressions. Constants
of `0` and signed `-1` keep their errors, an out-of-range constant count is a
compile error, and locals, guards and negated constants still prove nothing
(issue #863).

## Call-scoped FFI string vectors and native errors (issues #779/#780)

Trusted interfaces accept `&list[str] as c_strings`: one fallible packed owner
holds a null-terminated pointer table and NUL-terminated UTF-8 copies. Empty
vectors, embedded NUL refusal, layout overflow and left-to-right cleanup follow
the existing `CStrError` contract. The temporary never becomes a Plenty pointer.

A Plenty-only `&mut i32 as errno` output captures the calling thread's native
C error immediately after native return, before any adapter cleanup. Conversion
failure leaves it unchanged; wrappers retain responsibility for interpreting the
native status and whether errno is meaningful. Existing scalar return ABIs and
worker certification remain intact. Windows support concerns CRT errno, not
`GetLastError` or a separate foreign CRT. Neither operation adds arbitrary pointer
dereference, retained pointers or C record support. See the
[adapter contracts](../design/facilities/04-interop/borrowing-text.md).

## Expected types through constructors and branches (issue #797)

An expected instance of a generic class supplies its constructor's type
arguments, so the arguments take contextual types: `Pair([]?, [1]?)` for a
`Pair[list[i64]]`, or a fallible constructor's `Result` payload. `Shared(...)`
and `Box(...)` pass an expected owner's content type to their value, through
`?`, so `f(Shared(Mutex([]?))?)` fills a `Shared[Mutex[list[i64]]]` parameter.
Without an expected type, the first continuing arm of a block `if` or `match`
supplies the expected type of the arms after it, as the inline conditional
does; a first arm of `Nothing` or an empty collection reports that it needs an
annotation. Generic function calls still infer only from their arguments. See
[generic data](../design/language/07-generics/data.md) and
[match values](../design/language/04-expressions/matching.md).

## Expected-result inference for generic calls (issue #873)

A concrete expected result type supplies type arguments to generic function
and method calls, so `values: list[u8] = empty()?` needs no `empty[u8]()`.
The expectation comes from annotations, return types, concrete parameters,
fields, `Some`/`Ok` and `?`. A generic position whose type it determines takes
that type as its context, so `k: u8 = same(3)` types the literal as `u8` and
nested calls receive the expectation. Anonymous-sum positions supply no
evidence because values widen into them. A parameter determined differently by
the arguments and the expected result is an error. See
[type argument inference](../design/language/07-generics/inference.md#expected-results).

## Lending calls infer ordinary type parameters (issue #874)

A generic call that lends a pipeline as `&mut Iter[T]` uses the same
inference as other generic calls: lent item types, ordinary arguments,
callable bounds and the expected result together. `tagged(&mut p, "first")`
for `def tagged[T, K](p: &mut Iter[T], tag: K) -> Option[(K, T)]` now infers
`K = str` instead of requiring explicit type arguments. Arguments are lowered
once, left to right; each lent pipeline keeps its own frame specialization and
the lender's loans stay live across the call. See
[lending a pipeline](../design/language/09-iteration/06-pipelines.md#lending-a-pipeline).

## Protocols on anonymous sums (issue #875)

An anonymous sum satisfies any protocol bound, not only `std.fmt.Formattable`, when
every member satisfies it and every requirement has a shared receiver, uses
the implementing type only as that receiver, returns no reference and has
method type parameters its arguments determine. Each requirement call in the
bounded body dispatches once to the active member through a synthesized
`match` on a shared borrow, without allocation. Direct method calls on a sum
are unchanged: only `format` forwards. Mutable, consuming,
`Self`-using and generic protocols are rejected with the reason. See
[protocols on anonymous sums](../design/language/07-generics/protocols.md#anonymous-sums).

## Integer intervals in the checker (issue #952)

The checker derives an inclusive [interval](../design/language/03-types/intervals.md)
for every integer expression from fixed rules: literals, module constants,
`T.MIN`/`T.MAX`, `get()` on `Bounded`, `NonNegative` and `Positive`, `len()`,
immutable locals, and `+ - * // % & << >>`, unary minus and integer casts.
Arithmetic whose result interval fits its type adds no `OverflowError`, a
divisor that excludes zero adds no `ZeroDivisionError`, and
[`Bounded.from`](../design/language/03-types/bounded.md#proved-ranges) accepts
any argument whose interval lies in the bounds. Parameters, `mut` locals,
fields and call results have the full range, and conditions do not narrow.

A proved operation reaches code generation as `Op::Proved` or a `Divisor`
proof, so one decision removes both the error and the check. A signature may
still declare an error its body cannot return. A `checked:` block's error type
[ignores interval proofs](../design/language/03-types/intervals.md#checked-blocks),
so a block stays valid when its arithmetic is proved. fasta's generator now returns a plain `i64`;
[measurements](performance.md#checker-intervals-issue-952).

## Raw C host interfaces

Trusted interface declarations now expose scalar/pointer raw loads and stores,
byte offsets, resident immutable strings and writable storage, and the addresses
of exported C adapters. Exports accept opaque pointers and opt into exact
protocol symbol names. `@thread_safe` scalar/pointer exports check their
reachable effects for host-thread entry. Ordinary references retain their
aliasing rules; raw pointer bindings carry explicit native lifetime and
synchronization obligations. See [raw host interfaces](../design/facilities/04-interop/raw-host-interfaces.md)
and [host threads](../design/facilities/04-interop/host-threads.md).

The implementation is exercised by C callers using stable descriptors, callback
addresses and overlapping scalar buffers, and by rejection checks for unsafe
worker effects. C-layout classes, typed callback values, inferred raw-pointer
lifetimes and real-time guarantees are not delivered. B27/B28 retain the
remaining interface scope.

## Checking package tests (issue #919)

`plenty check --tests` also type-checks each package's `tests/` files as
`plenty test` compiles them, without linking or running them, so tests that
need a native library built are checkable.
[Checking tests](../design/toolchain/01-building/packages.md#checking-tests)
documents the flag. The experiment checks in `tests/test_experiments.rs`
(issue #918) use it in place of wrapping each test file in a temporary
consumer package.

## C boolean interoperability

B27 now includes C `_Bool`/C++ `bool` imports and exports, direct and indirect
calls, shared/exclusive scalar borrows, `Result[bool, E]` success outputs and
generated static/runtime wrappers. Trusted raw boolean access reads or writes
exactly one byte; loads normalize zero/nonzero and stores write 0/1. Native
C/C++ tests cover both truth values and adjacent-byte canaries. See the
[ABI contract](../design/facilities/04-interop/trusted-declarations.md).

## Host-context native callbacks

Trusted indirect `extern def` declarations accept `@host_callback` for native
operations permitted by the current foreign host protocol context. Certified
exports follow the permission through helpers, callables and destructors;
ordinary Plenty workers retain the stricter any-thread requirement. Generated
interfaces omit worker certification for host-context-dependent exports and
include the distinction in their contract fingerprint. Native coverage includes
count/get/void record callbacks, independent concurrent records and ordered
handoff. See [host protocol callbacks](../design/facilities/04-interop/host-threads.md#host-protocol-callbacks).

This does not infer callback signatures, record layout, protocol phase,
reentrancy or lifetimes. Those remain trusted binding obligations; real-time
execution and unload safety remain outside this change.

## Initialized C data exports

Trusted interfaces can emit exact native data symbols with explicit size,
alignment, unsigned/byte initializers and relocations to exported C functions
or other objects. Objects survive unused-accessor pruning, work in static and
shared libraries, and contribute to interface fingerprints. The compiler checks
field bounds, alignment, overlap, target existence and symbol collisions.
Native C fixtures cover descriptor discovery before any Plenty call, callback
invocation, data/self relocations and zero padding. GNU/Linux 64-bit layouts are
admitted; execution is tested on x86-64. Automatic C class layout, typed callback
validation, signed/floating initializer expressions and header import remain
outside this subset. See [initialized exports](../design/facilities/04-interop/exported-objects.md).
ELF library ABI symbols also use protected visibility (issue #925): host symbols
cannot replace native callback addresses or data/self relocations. Incompatible
shared-data COPY relocations fail at link time; dlsym and PIC consumers preserve
object identity. Undefined foreign imports continue to resolve dynamically.


## Unloadable shared-library profile

Linux GNU x86_64 shared libraries can opt into `--unloadable-library`.
Transitive checks admit audited computation, ordinary allocations and collections,
and reject runtime facilities without teardown contracts. The library runtime
uses the system allocator, avoiding application pool TLS destructors that pin
code on long-lived foreign threads. Native tests exercise repeated physical
unloading with concurrent persistent host threads, allocation/free, owned handle
destruction, and fresh static storage after reload. Trusted foreign bindings
must leave no callbacks, background work or registrations behind. Other targets,
generators, thread facilities, IO/native engines and Plenty's resident generated
loaders remain outside this increment. See the [contract](../design/facilities/04-interop/unloading.md).


## Rust-source backend proposal rejected

The [Rust-source backend proposal](https://github.com/plentylang/completed-proposals/blob/main/rust-source-backend.md)
was closed at the user's direction on 2026-11-14, with no further
implementation planned. Its checked scalar emitter, hand-lowered probes and
measurements remain a historical experiment; no production backend was
adopted. Experiment sources and the developer spike are retained. B20 keeps
the GCC assessment, and Rust dependency integration remains B17.

## Shared windows and chunks (issue #950)

Builtin list, byte and text owners/views support allocation-free shared
[window and chunk loop sources](../design/language/09-iteration/07-windows.md),
also usable in eager comprehensions. Positive widths yield
overlapping full windows or disjoint chunks with a short final piece;
nonpositive widths yield nothing. Text widths count Unicode scalars. Loans
protect the source through backedges and every retained window's last use.
The cursor proves each descriptor's range, removing per-window slicing checks.

The kernel comparison in `experiments/windows/README.md` records C/Rust
comparisons, about 2.8% fewer moving-sum instructions and 5.2% fewer serial
k-nucleotide instructions, with noisy CPU measurements reported separately.
User iterator protocols and view classes are delivered separately by issue #945;
mutable windows remain outside this delivered scope. Broader borrowing and
iteration remain B11/B12.

## User iterators (issue #945 step 3)

Classes with an accessible `next(self: &mut Self) -> Option[T]` method are
[user iterators](../design/language/09-iteration/08-user-iterators.md).
Owning loops move or copy the source once; exclusive lending preserves
progress after early exit. `next(source)` and `next(&mut source)` dispatch
through ordinary method checking, as do direct calls. Generic view cursors
can lend references, views or view-class items under the existing strict
receiver lifetime: an earlier live item prevents another advance.

Existing loop plans support eager comprehensions, enumeration, paired sources
and local pipelines without a runtime iterator descriptor or allocation.
Ordinary owned state can convert into a generator; existing view-class
suspension, reference storage, transfer and erasure restrictions remain.
Hidden owners have explicit lexical-end checks even without managed fields,
and normal carried-loan registration preserves suspension and receiver/source
stability through loops, backedges and borrowed-item pipeline consumers.

The [cursor lesson](../tutorial/06-data/user-iterators.md) teaches a named
exclusive loan and recommended owning collection construction. A relaxed
shared-item lifetime, separate container factory protocol, arbitrary `flat_map`
sources, parallel user sources and direct builtin collection conversion remain
outside this delivery. Strict borrowed-item `chain` joins were delivered
separately in issue #981, preserving each selected receiver's lifetime. The
reference states those boundaries. This completes
the three delivered steps in issue #945 without lifting broader B11/B12 limits.

## B83 inline arrays

[Fixed inline arrays](../design/language/03-types/arrays.md) provide checked
constant lengths, complete literals and copy/factory construction, runtime
indexing, shared/exclusive borrowed iteration, structural equality and printing,
and tuple-like ownership. Generic arguments recognize array shape through
references, tuples and nested arrays. Fallible factories and literal failures
clean only the initialized prefix.

Dense nested array payloads are distinct from padded outer ABI storage; a
nested pair of three-byte arrays occupies six logical bytes. Existing class
layout is unchanged. This prerequisite does not deliver public vector APIs,
array arithmetic, a SIMD rewrite, or flattened `clist` array lanes.
[Remaining B83 scope](../backlog.md) stays in the backlog.

## Borrowed user-iterator chains (issue #981)

[`chain`](../design/language/09-iteration/06-pipelines.md) accepts matching
strict borrowed items from structural user iterators. Its item joins are
created after the selected poll, using the checker's existing conditional-value
loan holders. The join retains receiver stability and external source loans;
keeping an earlier item live still prevents another advance across backedges,
`continue`, source switches, nested chains and lent or resumed pipelines.
No relaxed shared-item lifetime or runtime descriptor is introduced.

## Six rules for a consistent core

The accepted consistency scope is delivered across B88–B93. The
[completed proposal](https://github.com/plentylang/completed-proposals/blob/main/consistency-rules.md) retains the
survey evidence and alternatives. Its historical arithmetic examples predate
[checked defaults](../design/language/03-types/numbers.md#function-arithmetic-contracts).
B90's [owner-to-view conversion](#b90-owner-to-view-conversion) and B92's
allocation/error policy were delivered earlier. Broader container membership
stays B49, and std convention deviations stay B87.

### B88: Copy rule

Declared enums now move by default and opt into implicit copying with `@copy`,
like classes. The declaration checks every variant payload, including unused
and generic declarations; generic instances copy only when their payloads copy.
Builtin `Option`, `Result`, tuples and anonymous sums retain structural copying.
The migration annotates existing enums whose contracts require copying across
std, examples, tests and documentation. The same copy rule remains checked
across the reference, cheatsheet and both agent-skill sources. See
[copy enums](../design/language/03-types/enums.md#copy-enums) and
[ownership](../design/language/05-ownership/01-bindings-moves-and-copies.md).

### B89: Formatting path

Entrypoint error reports use `display`, completing the default spelling shared
by `print` and f-strings. `debug` remains the precise spelling for `str.repr`,
`!r` and aggregate elements. Report fallback and reporting failures retain their
bounded stderr and exit-status contract. This completes the earlier formatting
and shared-formatter deliveries (issues #615 and #634). See
[entrypoint reports](../design/toolchain/01-building/entry-report.md).

### B91: Iteration sources

Only pipelines and generators expose adapter and terminal methods. Free
`enumerate`, `zip`, and dictionary `items()` remain sources for loops,
comprehensions and `iter(...)`; wrap them in `iter` before chaining methods.
This completes the source boundary alongside uniform dictionary views (issue
#624), copyable borrowed `find`/`reduce` items (issue #621), and `iter(...)`
diagnostics (issue #622). `len` method dispatch was delivered by issue #623;
container membership remains B49. See
[pipeline sources](../design/language/09-iteration/06-pipelines.md#sources-and-lifetime).

### B93: Callable forms

Parallel pipeline `map`, `filter`, `any`, and `all` accept stored capture-free
closures, thin `Callable` values and class or payload-variant constructors,
subject to the existing closed-program worker certification. Every matching
thin code address must be eligible. This complements serial callable forms,
constructor values, mutable named-function borrows and the earlier checked
callback work (issues #614 and #617–#620). Each callback now follows its declared
[arithmetic contract](../design/language/03-types/numbers.md#function-arithmetic-contracts).
Parallel `reduce` and `pool.reduce_tree` retain their named-function contracts;
mutable, borrowing and one-shot parallel callbacks remain excluded. The
`spawn`, `submit`, `map` and `map_result` pool entry contracts are unchanged.
See [parallel pipelines](../design/language/09-iteration/06-pipelines.md#parallel-pipelines)
and [thin target certification](../design/facilities/03-concurrency/effects.md#thin-callable-targets).

## Process replacement for executable proxies (issue #988)

`std.process.Command.exec` provides Linux process replacement with native argument
and environment bytes, direct PID/status/signal behavior and explicitly inherited
file copies. Failed replacement preserves working directory, standard streams,
signal dispositions and descriptor flags. Relative executable paths and setup
that would alter the calling process before execution are rejected. See
[process replacement](../design/stdlib/process.md#replacing-the-current-process).

The separately maintained [Plenty toolchain manager](../proposals/plenty-manager.md) uses this boundary
for offline compiler selection and installation leases.

## Plenty manager installation

The [setup guide](../tutorial/00-setting-up.md#install-with-plenty-manager) covers
the shared shell installer for Linux x86_64 and Apple Silicon macOS and the
standalone Windows x64 installer. Manager v0.1.2 installs the stable compiler
from GitHub Releases and exposes it through the manager's bin directory.
ARM64 Linux users can install the compiler archive directly.

## Native executable callbacks

An application object or executable can publish [explicit checked callbacks](../design/facilities/04-interop/exports.md#executable-callbacks)
with the generated C ownership contract. Unused checked bodies do not root
native dependencies through startup metadata. A native support crate can link
one [Cargo executable runtime](../design/toolchain/01-building/linking.md#external-build-systems)
and require the expected whole-interface guard. This is explicit build-system
integration, not a change to ordinary applications or packages.

## Exact decimal literals

The lowercase `d` suffix constructs a [decimal](../design/stdlib/decimal.md)
directly from its source digits. It preserves trailing zeros and supports
decimal exponents, digit separators, and typed module constants. The compiler
reports out-of-range coefficients and scales at the literal.
