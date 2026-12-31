# Completed language and tooling work

[Completed-work index](../completed-work.md) · [Remaining work](../backlog.md)

These records describe delivered subsets and concluded decisions. References
own current contracts; extensions of a mixed B item stay in the backlog.

## B20 experimental backends

The [single-file backends](../design/toolchain/01-building/backends.md)
translate lowered functions to LLVM IR for Clang or GNU C for GCC.
Both produce native Linux x86-64 executables and relocatable objects,
sharing the frontend, runtime data and linker with Cranelift. Both lower
jump tables, atomics, floating-point operations and portable vector masks
and conversions. Checked codecs use native stack measurements from the
selected compiler. `--emit-llvm` and `--emit-c` expose the generated code.
[Backend evaluation](../backlog.md#language-compiler-and-tooling) remains open.

## Imports and type aliases in blocks

[Imports](../design/language/02-source/modules.md) and
[type aliases](../design/language/03-types/aliases.md) can be declared at
their point of use in a function or nested block. Dependencies are resolved
at compile time. Local aliases can refer to enclosing type parameters.

## Mutable loop bindings

A [`for` target](../design/language/09-iteration/01-iterables.md#mutable-loop-bindings)
can declare a mutable local independently of the source's access mode.
Tuple targets select mutability per name.

## Access through borrowed fields

Methods, field reads and writes reach directly through a
[borrowed class field](../design/language/05-ownership/view-classes.md#access-through-a-borrowed-field).
Exclusive access requires an exclusive field and an exclusive holder.

## Callback parameter diagnostics

Missing callback borrows are reported by parameter position with the required
reference spelling when the parameter type has an unambiguous alias.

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

The [bounded text audit](../design/toolchain/02-architecture/allocation-sites.md#bounded-text-builders-and-joins)
confirmed that builder growth follows the original owner while snapshots
and finished strings use the selection at the call (issue #1147). Refusing
providers verified cleanup and retry. Preallocated storage covered the
builder and join paths with system allocation disabled.

[Scoped selection](../design/stdlib/alloc.md#scoped-selection) lets callers
choose a provider for ordinary helpers and workers. A collection retains
its storage when it leaves the block. The [budget lesson](../tutorial/04-collections/budgets-and-pools.md)
shows how to reuse the same helper across calls.

Read-only sequence inputs across 25 standard modules accept `&[T]`, including
[`Allocator.slice`](../design/stdlib/alloc.md), statistics and dataframe
constructors. This lets callers borrow subranges and fixed-capacity storage.
Direct `math.sum` calls accept iterables, including views. Its seeded function
value keeps its `&list[T]` parameter for callable compatibility.

Public [`std.alloc`](../design/stdlib/alloc.md) delivers explicit allocator
handles, compiled custom providers, safe byte blocks and selected builtin
owners, slices, copies, text/byte operations, formatting scratch and audited
library I/O. See [Choose storage for a task](../design/stdlib/alloc.md#choose-storage-for-a-task)
and the [allocation-site inventory](../design/toolchain/02-architecture/allocation-sites.md);
remaining migration and audit scope stays in
[B13](../backlog.md#b13-explicit-allocator-implementation-sequence).

[List comprehensions](../design/language/09-iteration/02-comprehensions.md)
over several constant ranges can reserve the full result in advance.
[Scoped allocator selection](../design/stdlib/alloc.md#scoped-selection)
follows ordinary calls and worker jobs. Existing owners retain their storage
policy. The [migration](https://github.com/plentylang/completed-proposals/blob/main/scoped-allocators/migration.md) replaced
36 allocator methods and 18 codec overloads with ordinary calls inside
`with use(&out):`. Separate destinations and retry paths retain explicit APIs.
[Scratch scopes](../design/stdlib/alloc.md#isolated-scratch-storage) isolate
temporary work, support explicit deep promotion and allow workspace reuse
between batches. Observable cleanup runs before reclamation.

### Scoped allocator API review

Use ordinary operations inside `with use(&out):` whenever they preserve
the same storage, failure and cleanup behavior. The follow-up review
covered 20 allocator methods and 42 generic storage adapters. It removed
nine public entries in addition to the initial 54.

| Retired entry | Replacement |
|---|---|
| `Allocator.list` | Create the generator first. Collect it with `[item for item in source]` under the result provider. This preserves capture cleanup before partial-list cleanup on append failure. |
| `Encoding.text_in`, `hex_text_in`, `base32_text_in`, `base32hex_text_in`, `base64_text_in`, `base64url_text_in` | Call `text` or the matching `*_text` function. For two providers, [encode bytes and convert the result separately](../design/stdlib/encoding.md#choose-codec-storage). Check application limits on logical lengths before allocating. |
| SQLite `Statement.optional_text_in`, `optional_blob_in` | Use `optional_text` and `optional_blob`. NULL skips allocation. A refused copy leaves the current row available. |

These entries retain a distinct contract or support a caller that cannot
yet use ordinary operations alone. The table groups related names by module.

| Retained entries | Why one selection is insufficient |
|---|---|
| `Allocator.block`, `share`, `box` | Request a raw block, retain a provider handle, or recover the original value after a refused box allocation. |
| `empty_list`, `list_with_capacity`, `copy`, `sort_stable_by_key`, `sort_by_cached_key` | Shell and URL parsing request lists from a policy. Pools charge bookkeeping to their parent. Ranking separates heap, copies and merge space. Both sorts can select workspace independently of key callbacks. |
| `slice`, `slice_bytes`, `bytes_with_capacity`, `decode_text`, `decode_text_lossy` | Selected byte operations use these adapters, including conversion to lists and lossy decoding from borrowed ranges. Codecs request exact capacities and validated text through generic storage. Hiding compiler-only dependencies requires internal call support. |
| `join_text`, `replace_text`, `slice_text`, `concat_text` | Shell policies can separate the word list from its strings, or escaping from final assembly. |
| `quote_text`, `join_text_stream` | Direct sizing avoids formatter allocations for quoting. Streaming join uses a growable byte buffer with its own refusal points. |
| Encoding `custom_in` and the `encode_in`, `decode_in`, `text_in`, `from_text_in` families for `base64mime` and `pem` | Policies can separate alphabet and reverse table, compact and decoded data, or base64 and framing. The decoders translate errors back to original input offsets. |
| URL `encode_bytes_in`, `decode_bytes_in`, `encode_in`, `decode_in`, `parse_in`, `to_string_in`, `query_pairs_in`, `query_text_in` | A policy can limit the exact post-escape length without duplicating validation. It can place pair lists, temporary buffers and component strings separately. |
| SQLite `column_name_in`, `text_in`, `blob_in`, rows `collect_in` | The compiler routes selected native reads through the strict adapters. A reader can allocate its result list independently of decoded fields. |
| KV `get_in`, `next_in` | Separate statement storage from the returned value or route keys and values separately while retaining a pending row on refusal. |
| JSON `encoder_in`, `encode_in`, `encode_text_in`, `write_value_in` | Separate pending bytes, stack, final text and the writer's own allocations. |
| Formatting `string_formatter_in`, `finish_in`, `ascii_string_in` | Generated formatting calls these helpers for scratch, escaping and final output. `Formatter.format_in` also selects field scratch independently of the destination. |
| Collections `most_common_in`, `least_common_in` | A ranking policy can charge the cutoff heap, copied keys and sort workspace to different providers. |
| Shell `split_in`, `quote_in` | Separate list and word providers, or temporary escaped text and final spelling. A reusable splitter would also need to clear partial words on failure. |

### Fixed table operations

[Fixed tables](../design/stdlib/alloc.md#fixed-capacity-sets-and-dictionaries)
support consuming loops over set members and dictionary keys. A fixed
dictionary can return an eager default for a missing key. Static dictionaries
accept all-or-nothing updates from an owned dictionary, transferring entries
without an intermediate allocation.

### Public compiled custom providers

[`std.alloc`](../design/stdlib/alloc.md#custom-providers) registers ordinary
Plenty providers through `allocator(bootstrap, provider)`. Public mutable
`allocate`/`release` methods use safe `ByteBlock` owners; state, effects and
destructors are worker-certified even without `spawn`, and serialized callbacks
keep the ordinary builtin owner types and restrictions.

Registration makes two explicit-bootstrap allocations (state box and control)
with no silent fallback, returning the unchanged provider in
`RegistrationError[P]` on refusal and retaining provider and bootstrap storage
through owner cleanup. Release receives the full original backing zeroed after
typed cleanup. Returned allocation errors are recoverable; callback,
transitive-cleanup and final-state traps are process-fatal. Whole-program actor
exclusion and native context guards remain enforced (`tests/test_std_alloc_provider.rs`).

### Selected builtin owners, slices and copies

- **Boxes, lists and generator collection:** `Allocator.box` moves a value into
  a `Box[T]` backed by the selected allocator (returning the unchanged value in
  `BoxError[T].Allocation` on refusal; private `__allocator_box` intrinsic).
  A [scoped comprehension](../design/stdlib/alloc.md#selected-boxes-and-collection)
  consumes the generator and releases its captures on failure.
  Issue #994 fixed native allocator dispatch to reject unsupported contexts
  before reading descriptors (`tests/test_std_alloc_consumers.rs`).
- **Dictionaries, sets and algebra:** `empty_dict`, `dict_with_capacity`,
  `empty_set`, `set_with_capacity` (`tests/test_std_alloc_dict_set.rs`),
  `to_set` for dictionary key views (`tests/test_std_alloc_key_view.rs`),
  `into_values` and `union`/`intersection`/`difference`/`symmetric_difference`
  on matching sets or dictionary key views (`tests/test_std_alloc_set_algebra.rs`).
  Hash-backed owners retain the selected allocator across growth and drop;
  finite-domain sets keep inline bitsets in one selected allocation.
- [URL storage](../design/stdlib/url.md#choose-storage) covers parsing,
  rendering, percent codecs and query pairs. Query assembly uses one sized
  buffer and writes escaped fields directly.
- [JSON encoding](../design/stdlib/json.md#choose-encoder-storage) selects
  pending output, nesting, numeric scratch and results. `Bytes.empty_like()`
  preserves the allocator across chunk handoff. Worker join checks include
  callbacks through selected byte owners.
- **[Counter ranking](../design/stdlib/collections.md#ranking-storage):**
  `most_common_in` and `least_common_in` select the provider for temporary
  counts, stable sort and the returned list. Limited rankings copy only
  winning keys. Audited dictionary and set update scratch and rollback.
- **Copies, slices and ordering:** `Allocator.copy` (`tests/test_std_alloc_copy.rs`),
  `copy_view` (`tests/test_std_alloc_copy_view.rs`), `share_view` (materializing
  shared handles without copying payloads), `slice` (`tests/test_std_alloc_slice.rs`),
  `slice_clist` and `sort_stable_by_key` (selecting scratch only on disordered
  input). Audited consuming list `extend`/range transfer and dictionary key
  transfer into selected lists without adding new APIs.
- **Worker safety:** issue #1014 extended the
  [submitting-worker wait rule](../design/facilities/03-concurrency/executors.md)
  to allocator callbacks and registered state destruction.

### Selected text, bytes and formatting

- **[Shell words](../design/stdlib/shlex.md#choose-storage)** use the selected
  allocator for the list, word assembly and owned strings in `split_in`, and
  for escaping and the result in `quote_in`.
- **Text operations:** `slice_text`, `concat_text`, `join_text`,
  `join_text_stream`, `repeat_text`, `replace_text`, `strip_text`/`lstrip_text`/
  `rstrip_text`, `removeprefix_text`/`removesuffix_text`, `lower_text`/
  `upper_text`, `split_text` (whitespace and explicit separator),
  `splitlines_text` and `quote_text` write inline or selected storage directly
  without system temporaries and release partial output on refusal.
- **Byte operations:** `bytes_with_capacity`, `slice_bytes`, ASCII case/strip
  copies, `split_bytes`/`split_whitespace_bytes`, `replace_bytes`, `join_bytes`,
  and `decode_text`/`decode_text_lossy` over borrowed byte ranges (validating
  UTF-8 before allocation and avoiding scratch on lossy decoding).
- **Formatting:** [collected formatting](../design/stdlib/fmt.md#select-storage-for-collected-text)
  accepts separate buffer and final-text allocators.
  [`Formatter.format_in`](../design/stdlib/fmt.md#select-structural-field-scratch)
  selects field scratch for [conversions](../design/stdlib/fmt.md#select-scratch-for-conversions)
  of scalars, text views, strings and quantities, padded `display`/`debug` hooks, structural fields
  and nested `debug` spellings (`tests/test_std_alloc_field_repr.rs`). Padded
  quoted fields stream directly to the existing formatter without materializing
  a temporary.

### Selected SQLite, JSON, Base64, gzip and stream I/O

- **SQLite row decoding and column reads:**
  [typed SQLite readers](../design/stdlib/sqlite-rows.md) derive field mapping
  from `std.serial`, reserve destination list space before decoding, write
  supported implicitly constructed classes directly into the list slot (rolling
  back initialized fields on refusal so the statement row remains pending for
  retry), and accept native BLOBs alongside Base64 TEXT. `collect_in` builds a
  fresh selected list. Direct readers match declared column names without
  allocating strings. [Statement reads](../design/stdlib/sqlite.md#choose-result-storage)
  select name, text, BLOB and optional result storage with same-row retry. Checked decoders support system-only and preallocated
  counting-provider TEXT reads (`std.serial` budget graphs account for native
  allocation/release wrapper frames). Worker joins, nested submissions and
  checked-stack proofs share
  [list destination facts](../design/toolchain/02-architecture/allocator-storage.md#list-destination-facts)
  and [explicit text factory result facts](../design/toolchain/02-architecture/allocator-storage.md#explicit-text-factory-results).
- **[Key-value results](../design/stdlib/kv.md#choose-result-storage):**
  `Store.get_in` selects value storage and `Scan.next_in` selects both entry
  buffers. Either scan read can retry a pending row after refusal.
- **JSON, Base64, gzip and streams:** JSON decoders and encoders borrow static
  plain-ASCII and escape byte sets instead of allocating per document, with
  refill and tree-writer storage audited in the
  [allocation-site inventory](../design/toolchain/02-architecture/allocation-sites.md#json-tree-output-encoder-storage-versus-writer-storage).
  [Hex, Base64 and Base64url](../design/stdlib/encoding.md#choose-codec-storage)
  and [both Base32 alphabets](../design/stdlib/encoding-codecs.md#base32)
  support selected storage for byte results, text staging and returned strings.
  [MIME Base64](../design/stdlib/encoding-codecs.md#mime-line-wrapping)
  uses the selected allocator for wrapping, whitespace removal and results.
  [PEM](../design/stdlib/encoding-codecs.md#pem) uses it for the Base64
  body, framed output, text conversion and decoded bytes.
  [Custom codecs](../design/stdlib/encoding-codecs.md#reusable-custom-encoding)
  select table storage independently of each operation’s result and staging.
  [`base64_decode_append`](../design/stdlib/encoding.md#codecs) decodes into
  caller-selected `Bytes` without growth on malformed input. Streaming gzip
  drains into selected output and recovers from refused writer growth during
  finalization; `read_until` and `read_up_to` preserve read-ahead and short-read
  state on refused growth.

### Earlier increments and native substrate

- **Initial public bindings:** `std.alloc.system()`, `Allocator.share()`,
  `empty_list`/`list_with_capacity`, copyable validated `Layout` and affine
  zeroed `ByteBlock` with allocation-free disjoint splitting.
- **Stage-1 experimental prototypes:** retained system/bounded-arena handles
  ([`experimental-alloc`](../design/stdlib/experimental-alloc.md),
  [evidence](https://github.com/plentylang/completed-proposals/blob/main/allocator-experiments.md)) and the generic
  [`OwnedList[T, P]`](../design/stdlib/experimental-owned-list.md) proving safe
  external block providers, typed relocation, failed-growth input preservation
  and exact-once cleanup.
- **Native retained-handle substrate:** explicit bootstrap allocation, atomic
  retention, serialized Rust provider callbacks and selected storage for
  boxes, dense lists and hash-backed dictionaries/sets
  ([allocator storage](../design/toolchain/02-architecture/allocator-storage.md)).
- **Recovery and admission groundwork:** allocation/release/destruction scopes
  preventing actor/arena recovery from abandoning provider locks; isolated
  nested drop queues during callback cleanup (issue #991); fixed-array element
  traversal in worker/destructor checks (issue #990); and whole-program
  `ThreadOp::AllocatorUse` exclusion against actor operations.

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

Issue #1105 adds [integer interval sources](../design/language/03-types/intervals.md#sources)
for standard integer minima and maxima and immutable zero-based enumeration
indexes on fresh forward list, array and view cursors.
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

General body-inferred [multi-origin borrowing](../design/language/05-ownership/04-returned-references.md#choosing-between-multiple-inputs)
and [lists of shared borrows](../design/language/05-ownership/04-returned-references.md#lists-of-shared-borrows)
landed without extra signature syntax (issue #1170). Direct calls infer any
number of additional compatible lending parameters beyond the declared first
reference parameter across `&T`, `&mut T`, `&[T]`, `&mut [T]`, `&strview`,
`Option`, `Result`, view classes, and borrowing lists; recursive calls,
`Callable` values, and boxed protocols retain the single-origin rule.
`list[&T]`, `list[&[T]]`, and `list[&strview]` union the origins of all
inserted elements onto the container loan, support read-only `&list[...]`
parameters, by-value returns, equality, membership, sorting, copying, slicing,
and `sep.join(&parts)?`, and reject `&mut list[...]` parameters and heap
storage escapes.

Earlier, a [shared view](../design/language/05-ownership/04-returned-references.md#choosing-between-multiple-inputs)
could select between two shared view parameters, including the first reference
parameter (issue #1140). Direct calls keep both possible sources borrowed
through the last use, including subviews and forwarding calls. A lookup
key used only for the choice is released at the call.

On 500 pairs of forwarding functions and later-declared selectors, median
`--check` CPU time for single-source results went from 104.3 to 107.0 ms.
Selecting between two inputs took 109.7 ms. These are unoptimized compiler
measurements on one x86-64 CPU, with caching off and 21 interleaved runs
after warmup. The workload exercises forward calls in every pair.

The [returned reference](../design/language/05-ownership/04-returned-references.md)
diagnostic names conflicting sources and recommends choosing in the caller
or returning an owner. It suggests reordering parameters only when one
parameter supplies every returned borrow (issue #1139).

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
reference getters shipped (local PR #629). Borrowed pipeline `find` returns
`Option[&T]` or `Option[&mut T]` borrowing the pipeline's source (matching
`next`), and `find` in `std.http`, `std.http.cookie`, `std.http.body`,
`std.json`, and `std.toml` returns `Option[&T]` directly rather than an index.

Local dictionary key/value views (issue #396), list/byte slice views
(issue #581), mutable Bytes loops (issue #594), proven disjoint slice/loop-field
loans (issue #593) and scalar-indexed `&substr` substring views (issue #595)
are implemented. Methods on owned temporaries can lend within the statement
(issue #597), calls returning mutable references can be assigned through
(issue #598), and method receivers projected from temporaries borrow in place
(issue #599). `len` also normalizes explicit shared borrows of literals and
owned temporaries, preserving full-expression cleanup without allocating for
the borrow itself (issue #683).

The initial support for returning builtin views (`&[T]`, `&mut [T]`, and
`&strview`) covered the first reference parameter and one `Option` or
`Result` success wrapper (issue #945, step 1). The result preserves the owner's loan until last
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
Membership on classes and enums calls an accessible shared `contains`
method with one shared or copyable argument and a boolean result. Both
operators evaluate the item before the container. Python `__len__` and
`__contains__` names remain reserved.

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

[Generator expressions](../design/language/09-iteration/03-generators.md#generator-expressions)
can borrow shared sources and captures and yield shared references.
Text `join` consumes generators of owned or borrowed strings. Comprehensions
can read borrowed items to produce owned elements.

[Pipeline conversion](../design/language/09-iteration/06-pipelines.md#returning-a-resumable-stream)
preserves shared reference items borrowed from external sources. Streaming
items tied to a cursor advance and mutable references require an owned mapping.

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

- **Anonymous sums and combinators:** [general anonymous sums](../design/language/03-types/anonymous-sums.md)
  preserve payloads, normalize membership and support injection/widening.
  Precise errors, `?` and explicit success values replaced legacy `try`/`try_`
  allocation conventions (`Failure` is a last resort, issue #342). `Option`/
  `Result` gained `unwrap_or`, `unwrap_or_else`, `ok_or`, `ok_or_else`,
  `map_or`, `map_or_else` and caller-located `expect` (issues #35, #800, #820;
  [defaults and recovery](../design/language/08-errors/01-sums-and-propagation.md#defaults-and-recovery)).
  Class match patterns shipped with issue #558.
- **Operators and `checked:` blocks:** [arithmetic hooks](../design/language/04-expressions/operators.md)
  (including reflected and in-place methods, issue #512), `@newtype` forwarding
  (issue #555) and [`checked:` blocks](../design/language/03-types/numbers.md#checked-blocks)
  with float `div_checked` and nontrapping `MIN % -1` (issue #557).
- **Checked-default arithmetic core:** native arithmetic follows each function's
  or closure's declared error boundary instead of per-operator propagation
  syntax (issue #861; [reference](../design/language/03-types/numbers.md#function-arithmetic-contracts),
  [implementation record](https://github.com/plentylang/completed-proposals/blob/main/checked-by-default/implementation.md#current-implementation)).
  Dynamic shifts can fail with `ShiftCountError[T]`, out-of-range literal shift
  counts are compile errors, and float arguments to `T.try_from` provide
  recoverable truncating conversion (issue #862). Integer module constants prove
  divisors, shift counts and masks like literals (issue #863;
  [literal divisors](#literal-divisors-issue-796)). Generalized initializers
  preserve declared `E` without adding `AllocError`, and partial-`self` closure
  capture is guarded (issue #709).
- **`unchecked:` simplification (breaking CLI/syntax change):** lexical
  `unchecked:` suites originally shipped with `--unchecked trap|assume` and
  `unchecked trap:` (local PR #924; issue #764 extended assumed suites to
  list/view/`Bytes` indexing). Both `--unchecked` and `unchecked trap:` were
  later removed: every `unchecked:` suite traps on violation, and the obsolete
  private callback channel (issue #614) was removed.
- **Standard-library and repository migration:** every `std` module, parallel
  reductions, FFI/export fixtures, runnable docs/skill examples and the
  benchmark template migrated to explicit arithmetic error contracts (preserving
  domain errors such as `OutOfRange`/`InputTooLarge`/`TooLarge` and saturating
  diagnostic counters). Migration fixed filesystem walk reservation (issue #702),
  full-range HTTP `Content-Length` parsing (#703), process-arg capacity growth
  (#704), archive PAX decimal parsing (#705,
  [library record](libraries.md#b38-library-breadth)), `i64.MAX` file metadata
  rejection (#706), propagated numeric-literal context (#710), inline sort-error
  ownership (#711) and `Unit` checked-suite verification (#712).
- **Qualification:** full host validation (including optional dataframe/linalg
  engines, Docker, libFuzzer, Neovim and executable docs) and controlled timing,
  code-inspection and benchmark runs completed after fixing a concurrent port
  collision in Caddy tests (issue #719) and an authenticated-tool alias bug in
  the profile driver (issue #731). See
  [checked-default validation](checked-default-validation.md) for measured
  results and observation limits.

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

The tutorial suite runs the README word counter as a release executable
and a script, checking both against the published output. The example uses
one dictionary lookup and declares checked increment overflow (issue #1138).

[Offline help](../design/toolchain/01-building/commands.md#offline-help)
pairs tested tutorial examples with output and looks up public declarations
in the embedded standard modules (issue #1142).

[Source formatting](../design/toolchain/01-building/formatting.md) shares a
parser-backed formatter between `plenty fmt` and whole-document LSP requests.
Both re-lex and parse the result to check token spellings, suite structure
and comment attachment. Directory formatting, read-only checks, unified diffs
and standard input are available outside packages. The [formatter proposal](https://github.com/plentylang/completed-proposals/blob/main/plenty-fmt.md)
records the style and preservation rules.

[Release automation](../development/releasing.md#release) checks the starting commit
against GitHub main and successful CI before invoking cargo-release. Tag pushes
build and publish versioned assets without repeating the CI suites.
[Native qualification](../development/ci-workflow.md#native-os-qualification)
keeps stable checks in portability, pinned builds in archives and timing in unified CI.

[Randomized tests](../design/toolchain/01-building/packages.md#randomized-tests)
run a range of seeds in native processes, shrink bounded `std.test` draws
that fail the same assertion and replay a versioned counterexample (issue #1144).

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

The [unused-result warning](../design/toolchain/01-building/warnings.md#unused-result)
identifies a local Result that goes unread, including a value overwritten
by another assignment in the same block.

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

[`std.sync.race_ok`](../design/stdlib/sync.md#first-successful-result) takes
two named functions or owned closures, waits past an early error and
cancels and collects the loser on success. The compiler checks the caller's
live receivers and locks when a helper submits and collects work.
The race preserves both failures in input order and returns unsubmitted
jobs on setup or queue failure. The [replica example](../tutorial/11-concurrency/scheduler-window.md#wait-for-the-first-success)
compares this with taking the first completion.

[Completions](../design/stdlib/sync.md#completionst) waits on every occupied
slot (issue #1145). A generation counter and condition variable per pool would
need a second mechanism when one collector takes jobs from several pools.
A process-wide counter would wake unrelated collectors. Instead, the job's
phase lock protects one pointer to a stack waiter. A future has one owner.
Registration checks readiness under that lock, and cleanup unlinks every
registered slot before the waiter goes away. A completion or cancellation
sets a flag under the waiter lock so a wakeup during registration survives
until the collector sleeps. Registration, cleanup and the ready scan take
linear time in capacity. Waiting adds no allocation or global lock.

On x86-64 Linux, a two-worker, two-slot collector held its first job on
a channel while the second slept for 1 ms and returned `monotonic_now()`.
The collector measured the time from that timestamp through `next()`, then
resubmitted the second job. Five runs of 100 results with optimized Plenty
programs and runtime checks gave the following delivery delays in microseconds.

| Runtime | Median | p95 | p99 |
|---|---:|---:|---:|
| Poll first slot (2bd4a46f5) | 8,998 | 9,708 | 11,247 |
| Per-collector notification | 18 | 40 | 718 |

With a single 1 s sleeper in the same setup, median whole-process CPU time
over five runs fell from 3.14 to 1.60 ms and voluntary context switches from
105 to 8. Concurrent builds affected scheduling. These measurements include
dispatch and process overhead and impose no timing threshold on tests.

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

Pool scheduler guidance (issue #895) adds the
[helper-loop lesson](../tutorial/11-concurrency/scheduler-loops.md),
[partial-preparation example](../tutorial/11-concurrency/scheduler-preparation.md)
and [executor explanations](../design/facilities/03-concurrency/executors.md#helper-based-schedulers)
covering helper submission/reception, receiver-last exit cleanup and the
boundary between #893/#894 and remaining conservative checks.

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
`sort_by_cached_key` reserves a key/index list, calls the key once per row
in source order and permutes rows only on success. Both lists and exclusive
views support system or caller-selected workspace.
Tuple operators compare components with their own operators, as Rust's tuple
`PartialOrd` does: signed zeros are equal and a NaN component makes every ordered
relation false. Sorting keeps its separate total order (issue #616, superseding
the total tuple-operator order of local PR #771).
A class or enum defines its order and equality with one three-way
`__cmp__(self, other: &T) -> Order`. Operators call the hook directly; sorting,
tuples and containers reach it through a comparison slot in the runtime type
descriptor. `Order` is a prelude name from `std.order`, `x.compare(&y)` gives
built-in values the same answer, and `std.time.Duration` is ordered. In a tuple,
such a component always gives one of three answers, so only float components
keep the operator/sort split. The
[design and measurements](https://github.com/plentylang/completed-proposals/blob/main/user-type-ordering.md) record the
alternatives.
See [operators](../design/language/04-expressions/operators.md#equality-ordering-and-hashing) and [lists](../design/facilities/01-builtins/lists.md).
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

A propagated builtin `print` accepts direct f-string arguments and propagates
their construction errors before writing the line.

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

The separately maintained [Plenty toolchain manager](https://github.com/plentylang/completed-proposals/blob/main/plenty-manager.md) uses this boundary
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

## B83 per-instance static assertions

[Per-instance static assertions](../design/language/07-generics/values.md#per-instance-static-assertions)
accept leading `assert CONDITION` and `assert CONDITION, MESSAGE` clauses in
class, enum, function and method bodies (after an optional docstring in
functions and methods). Operand rules reject locals, parameters, fields, calls
and type parameters once at declaration; generic assertions evaluate once per
instantiation—including data-only type uses with no methods called—and report
failures at the requiring use with a note at the assertion. Nongeneric
declarations evaluate once at compile time. `assert` remains an ordinary name
elsewhere in function bodies, as a field or enum variant name, and in ordinary
calls or assignments.
[Remaining B83 scope](../backlog.md) stays in the backlog.
