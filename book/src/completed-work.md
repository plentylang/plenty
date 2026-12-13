# Completed work

Delivery history and retired backlog entries live here, separate from the
[backlog](backlog.md), which is the single maintained list of future work.

The [completed proposals archive](https://github.com/plentylang/completed-proposals/blob/main/index.md) holds the design rationale for shipped features and the outcomes of concluded investigations.

- [Windows trap diagnostics](completed-work/language-and-tooling.md#windows-trap-diagnostics).
- [Destructor-only cleanup](completed-work/language-and-tooling.md#destructor-only-cleanup).
- [Reusable pool links](completed-work/language-and-tooling.md#reusable-pool-links).
- [Inline block moves](completed-work/language-and-tooling.md#inline-block-moves).
- [Protocol return type diagnostics](completed-work/language-and-tooling.md#static-protocol-associated-types).
- [Recoverable list insertion](completed-work/language-and-tooling.md#recoverable-list-insertion).
- [Resident state for parallel actors](design/stdlib/actor-http-fixed-routes.md#resident-actor-state).
- [Nested matches on a compiler worker stack](completed-work/language-and-tooling.md#nested-matches-on-a-compiler-worker-stack).
- [Pairing unequal iterators with optional fill values](completed-work/language-and-tooling.md#pairing-unequal-iterators).
- [Summing numeric iterables](completed-work/libraries.md#summing-numeric-iterables).
- [Checking blocking calls from actor handlers](completed-work/libraries.md#b85-actors).
- [Paragraph editing in the local docs preview](development/documentation-deployment.md#edit-paragraphs-with-codex).
- [Newtype argument coercion](completed-work/language-and-tooling.md#newtype-argument-coercion).
- [Operator hook overloads](completed-work/language-and-tooling.md#operator-hook-overloads).
- [Values from resource scopes](completed-work/language-and-tooling.md#values-from-resource-scopes).
- [ANSI terminal styling](completed-work/libraries.md#ansi-terminal-styling).
- [Frequency counters](completed-work/libraries.md#frequency-counters).
- [Bigint division workspace](completed-work/libraries.md#bigint-division-workspace-issue-987).
- [Bigint two-limb division](completed-work/libraries.md#bigint-two-limb-division-issue-987).
- [Bigint single-word division](completed-work/libraries.md#bigint-single-word-division-issue-987).
- [Bigint parser workspace and paired product rows](completed-work/libraries.md#bigint-parser-workspace-and-paired-product-rows-issue-987).
- [Bigint vector multiplication for skewed operands](completed-work/libraries.md#bigint-vector-multiplication-for-skewed-operands-issue-987).
- [Bigint medium skewed products](completed-work/libraries.md#bigint-medium-skewed-products-issue-987).
- [Bigint recursive multiplication workspace](completed-work/libraries.md#bigint-recursive-multiplication-workspace-issue-987).
- [B86 exact decimals](completed-work/libraries.md#b86-exact-decimals).
- [Standard-library decimal core](completed-work/libraries.md#standard-library-decimal-core-issue-1023).
- [Bounded decimal core prototype](completed-work/libraries.md#bounded-decimal-core-prototype-issue-1020).
- [Buffered delimiter reads after refused growth](completed-work/language-and-tooling.md#buffered-delimiter-reads-after-refused-growth).
- [Bounded reads into selected storage](completed-work/language-and-tooling.md#bounded-reads-into-selected-storage).
- [Checked SQLite TEXT with spare blocks](completed-work/language-and-tooling.md#checked-sqlite-text-with-spare-blocks).
- [Compiled provider entry frames](completed-work/language-and-tooling.md#compiled-provider-entry-frames).
- [Checked system-only SQLite TEXT reads](completed-work/language-and-tooling.md#checked-system-only-sqlite-text-reads).
- [SQLite row publication retry](completed-work/language-and-tooling.md#sqlite-row-publication-retry).
- [SQLite selected text column reads](completed-work/language-and-tooling.md#sqlite-selected-text-column-reads).
- [SQLite BLOB destination reuse](completed-work/language-and-tooling.md#sqlite-blob-destination-reuse).
- [SQLite named row collection and native BLOB fields](completed-work/language-and-tooling.md#sqlite-named-row-collection).
- [SQLite BLOB retry on the current row](completed-work/language-and-tooling.md#sqlite-blob-retry-on-the-current-row).
- [Gzip finish after refused writer growth](completed-work/language-and-tooling.md#gzip-finish-after-refused-writer-growth).
- [Streaming gzip destination storage](completed-work/language-and-tooling.md#streaming-gzip-destination-storage).
- [JSON reader refill at the input limit](completed-work/language-and-tooling.md#json-reader-refill-at-the-input-limit).
- [Shared JSON decoder byte set](completed-work/language-and-tooling.md#shared-json-decoder-byte-set).
- [Shared JSON escape set](completed-work/language-and-tooling.md#shared-json-escape-set).
- [JSON tree writer allocation audit](completed-work/language-and-tooling.md#json-tree-writer-allocation-audit).
- [Base64 destination decoding](completed-work/language-and-tooling.md#base64-destination-decoding).
- [Selected byte buffers in the standard library](completed-work/language-and-tooling.md#selected-byte-buffers-in-the-standard-library).
- [Storage selection guide](completed-work/language-and-tooling.md#storage-selection-guide).
- [Compiler build timings](completed-work/performance.md#b19-profiling-and-concluded-investigations).
- [Dictionary key transfer](completed-work/language-and-tooling.md#dictionary-key-transfer).
- [Selected dictionary values](completed-work/language-and-tooling.md#selected-dictionary-values).
- [Consuming list storage](completed-work/language-and-tooling.md#consuming-list-storage).
- [Selected stable-sort workspace](completed-work/language-and-tooling.md#selected-stable-sort-workspace).
- [List ordering allocation audit](completed-work/language-and-tooling.md#list-ordering-allocation-audit).
- [Nested debug methods in structural fields can use selected scratch](completed-work/language-and-tooling.md#selected-nested-debug-methods).
- [Padded user formatting methods can use selected scratch](completed-work/language-and-tooling.md#selected-scratch-for-padded-user-hooks).
- [Padded quoted fields use the existing formatter](completed-work/language-and-tooling.md#padded-quoted-fields).
- [F-string field allocation audit](completed-work/language-and-tooling.md#f-string-field-allocation-audit).
- [Strict and lossy decoding of borrowed byte ranges](completed-work/language-and-tooling.md#decoding-borrowed-byte-ranges).
- [Selected byte replacement](completed-work/language-and-tooling.md#selected-byte-replacement).

- [Selected byte joining](completed-work/language-and-tooling.md#selected-byte-joining).

- [Language and tooling](completed-work/language-and-tooling.md): language
  foundations, ownership, calls, value parameters and bounded integers, project
  tooling and concurrency.
- [Checked-default validation](completed-work/checked-default-validation.md):
  branch-scoped semantic/native qualification, controlled measurements and limits.
- [Libraries and applications](completed-work/libraries.md): shipped library
  slices, HTTP acceptance, dataframes, plotting and actors.
  [Caller-site library arithmetic](completed-work/libraries.md#caller-site-library-arithmetic-issue-1021)
  and [nonzero standard-library values](completed-work/libraries.md#nonzero-standard-library-values-issue-1022)
  deliver the compiler prerequisites for `std.decimal`.
- [Compiler performance and SIMD](completed-work/performance.md): delivered
  optimizations, measurements and investigations that were closed or deferred,
  including the [k-nucleotide counting-loop investigation](completed-work/performance.md#k-nucleotide-counting-loop-investigation-issue-743)
  (issue #743).
  [Actor HTTPS request timing](completed-work/performance.md#actor-https-request-timing-issue-1081)
  separates socket time from work between requests.
  [Fresh callback entry](completed-work/performance.md#fresh-callback-entry-issue-1090)
  reduces the cost of starting an actor turn on x86-64 GNU/Linux.
  [Local readiness delivery](completed-work/performance.md#local-readiness-delivery-issue-1091)
  reduces actor mailbox and polling work.
  [Byte method access](completed-work/performance.md#byte-method-access-issue-741)
  records the narrow checked helpers delivered for issue #741 and the
  [loop-cached byte access](completed-work/performance.md#loop-cached-byte-access-issue-843)
  of issue #843, and the
  [one-word reference reads](completed-work/performance.md#one-word-reference-reads-issue-844)
  of issue #844.
  [Scalar floating-load folding](completed-work/performance.md#scalar-floating-load-folding-issue-980)
  removes the standalone input load from spectral-norm's inner loops.
  The [AVX scalar conversion optimization](completed-work/performance.md#avx-scalar-conversion-experiment-issue-1015)
  removes one register clear per pass by reusing the invariant numerator.

The [iced counter experiment](completed-work/libraries.md#iced-counter-experiment)
uses checked executable callbacks and a separately selected native archive.
[Source-built GUI packages](completed-work/libraries.md#source-built-gui-packages) now select either backend with an ordinary std import; the egui command picker adds bounded single-line editing.

[Explicit allocator experiments](completed-work/language-and-tooling.md#b13-explicit-allocator-experiments)
record the retained-system/arena probes, generic owned-payload gate and public
allocator selection for boxes, lists, dictionaries and sets, including
[set algebra on sets and dictionary key views](completed-work/language-and-tooling.md#public-selected-set-algebra),
[explicit copies](completed-work/language-and-tooling.md#public-selected-copy),
[key-view conversion](completed-work/language-and-tooling.md#public-selected-key-view-conversion),
[owning list slices](completed-work/language-and-tooling.md#public-selected-list-slices),
[view-to-list copies](completed-work/language-and-tooling.md#public-selected-view-to-list-copies),
[columnar list slices](completed-work/language-and-tooling.md#public-selected-columnar-list-slices),
[packed byte slices](completed-work/language-and-tooling.md#public-selected-packed-byte-slices),
[ASCII byte case and strip copies](completed-work/language-and-tooling.md#selected-ascii-byte-case-and-strip-copies) and
[text slices](completed-work/language-and-tooling.md#public-selected-text-slices) with an output allocator.
[Byte splitting](completed-work/language-and-tooling.md#selected-byte-splitting) now selects storage for both the list and each packed field.
The [submitting-worker callback check](completed-work/language-and-tooling.md#submitter-checks-allocator-callbacks) covers issue #1014.
[Shared handle views](completed-work/language-and-tooling.md#materialize-a-view-of-shared-handles) can be materialized without copying the payloads. [Two-part text concatenation](completed-work/language-and-tooling.md#selected-text-concatenation) now supports selected storage. [Joining a borrowed view of strings](completed-work/language-and-tooling.md#selected-borrowed-text-join) also supports selected storage. [Streaming joins](completed-work/language-and-tooling.md#selected-streaming-text-join) use selected scratch. [Text repetition](completed-work/language-and-tooling.md#selected-text-repetition) needs no scratch. [Literal replacement](completed-work/language-and-tooling.md#selected-literal-text-replacement) also supports selected storage. [Whitespace trimming](completed-work/language-and-tooling.md#selected-whitespace-trimming) supports selected storage. [Exact prefix and suffix removal](completed-work/language-and-tooling.md#selected-exact-affix-removal) also supports selected results. [Unicode case conversion](completed-work/language-and-tooling.md#selected-unicode-case-conversion) sizes storage after mapping. [Whitespace](completed-work/language-and-tooling.md#selected-whitespace-split) and [explicit-separator splitting](completed-work/language-and-tooling.md#selected-explicit-separator-split) cover both list and field storage. [Line splitting](completed-work/language-and-tooling.md#selected-line-splitting) also supports selected storage. The [quoted-text formatting audit](design/toolchain/02-architecture/allocation-sites.md#formatting-quoted-text-from-strrepr) documents the ordinary path; the [buffer inventory](design/toolchain/02-architecture/allocation-sites.md#formatter-buffers-and-packed-utf-8-copies) distinguishes formatter scratch from output. For quoted text, [`quote_text`](design/stdlib/alloc.md#quote-plain-text) provides direct selected output. [Collected formatting](design/stdlib/fmt.md#select-storage-for-collected-text) supports separate buffer and final allocators. [Structural field formatting](completed-work/language-and-tooling.md#selected-structural-field-scratch) can select temporary spelling storage.
The [Base64 boundary audit](completed-work/language-and-tooling.md#base64-allocation-audit) distinguishes returned storage from text staging. B13 remains open.

[Selected-field column zip](completed-work/performance.md#selected-field-column-zip-issue-888)
records the shared-cursor lowering and retained instruction evidence for issue #888.
[Conditional callback captures](completed-work/performance.md#conditional-callback-captures-issue-891)
records the removal of the remaining immutable fold-capture reloads.
The [immediate sum mapper record](completed-work/performance.md#immediate-sum-mappers-issue-1019)
covers the closure and checked-branch improvements for `map_or`.

[Returned builtin views](completed-work/language-and-tooling.md#b11-borrowing)
record the first-reference-origin return subset of issue #945, including
optional and fallible view results.

The [Rust-source backend decision](completed-work/language-and-tooling.md#rust-source-backend-proposal-rejected)
records the proposal's rejection on 2026-11-14; its experiments remain historical.

[Native executable callbacks](completed-work/language-and-tooling.md#native-executable-callbacks)
reuse the library ownership contract in an opt-in application build. The
[egui counter](completed-work/libraries.md#experimental-egui-counter) exercises it with immediate-mode input.

[Multiple transitive dependency versions](completed-work/language-and-tooling.md#b17-tooling-and-packaging)
record source identity, edge-specific locks and updates, provenance inspection,
and explicit shared-resource restrictions.

[Six rules for a consistent core](completed-work/language-and-tooling.md#six-rules-for-a-consistent-core)
records the delivered copy, formatting, iterator-source and parallel-callback
contracts (B88, B89, B91 and B93).

B IDs are stable. A record here means the **described subset** shipped or its
investigation concluded; it does not mean every conceivable extension of that
B item is implemented. Mixed items keep their remaining scope only in the
[backlog](backlog.md), linked from these records. A completed investigation may
have rejected an implementation rather than shipped one.

These are concise delivery records, not a second reference or a future-work
queue. The [reference](design/index.md) owns current behavior and limits;
[implementation status](design/toolchain/02-architecture/support.md) summarizes
support. Local issue/PR numbers identify records in the shared `issues.db`, not
GitHub records. Reproductions, claims and review state remain there.

## Shared integration fixture compilation

Shared test helpers compile once, reducing measured small-edit rebuild latency.
See the [delivery record](completed-work/language-and-tooling.md#shared-integration-fixture-compilation-2026-11-14)
and [test workflow](development/workflow.md#check-timing-reports).

## Derived serialization

Issue #781 completes B77 with shared JSON/TOML codecs for `@serial` classes and
enums, validated construction and defaults, canonical bytes, bounded reader
loading and measured costs. See the
[delivery record](completed-work/language-and-tooling.md#b77-derived-serialization-issue-781).

## Native qualification build reuse

Issue #850 adds isolated dependency caches and concurrent compiler/dataframe
builds to [native OS qualification](development/ci-workflow.md#native-os-qualification),
while preserving packaging audits and smoke coverage. See the
[delivery record](completed-work/language-and-tooling.md#native-qualification-build-reuse-issue-850).

## Declared template context shapes

Issue #838 adds [schema preflight and checked request rendering](design/stdlib/template-schema.md)
for every reachable field path, union alternative, loop and effective composed
layout. Runtime JSON rendering stays available; validation makes no compile-time
claim. See the [library delivery record](completed-work/libraries.md#declared-template-context-shapes).

## Text ownership comparison

The [Text operation tables](design/facilities/01-builtins/text.md#passing-assigning-and-copying-text)
spell out accepted and rejected argument, binding, slice, and explicit-copy
forms, including borrow lifetimes, backing storage, and nested results.
The function-argument table uses multiline signature/call excerpts and explains
when borrowing avoids reference-count work. It also shows whole-string and
substring arguments to `&substr`, including implicit borrowing of owned strings
at calls (issue #847), and explains the view interface's current operation limits.
The binding table keeps expressions on one line, wrapping their explanations
within the ordinary page width.

The reference now compares [Plenty text with Python, Rust, and C](design/facilities/01-builtins/text-compared.md),
including assignment costs, immutable storage, mutable construction, borrowed
views, and Unicode indexing. The comparison tables use a wider screen layout
and independently scroll on narrow screens. This documents existing behavior.

## Pattern matching comparison

The [Python and Rust comparison](design/language/04-expressions/matching.md#compared-to-python-and-rust)
clarifies arm-local shadowing versus Python captures, unsupported Plenty guards,
and Rust similarities and value-position differences. It documents existing
behavior with an executable shadowing example; no language feature is added.

## Reconciliation history

The backlog's full reconciliation on 2026-10-22 covered local `main` and merged
local PRs through #477, reference/tutorial content and the shared issues register.
Compiler/columnar follow-ups were checked on 2026-10-24 through #531. Later
merges added the delivered subsets recorded on these pages. The split from the
active backlog was made on 2026-10-31; it does not independently requalify every
historical claim or declare all remaining extensions complete.

B34's bounded cleanup/review, B71's typed HTTP acceptance, B76's initial numeric,
binary and nested dataframe expansion, B17 package tooling and the initial
B39–B70 library slices have landed. Their acceptance checks remain ongoing
regression requirements, not unfinished milestones.

## Maintaining the split

When work ships, update its reference, implementation status and runnable
lessons. Add a short delivery record here with issue/PR evidence and a reference
link. Remove the delivered scope from the active backlog; if an item still has
extensions, retain its ID there and link both ways. Do not copy outstanding
task lists into these pages or recycle retired B IDs.

## Explicit template interpolation contexts

Issue #834 adds [per-placeholder HTML escape contexts](design/stdlib/template.md#escaping-and-inheritance)
for raw template values. Text and quoted-attribute selectors defer encoding to
final emission, preserve bounded rendering, and keep explicit `safe` assertions
separate. Filter chaining, the conservative default and plain-text mode are
documented alongside the [library delivery record](completed-work/libraries.md#b38-library-breadth).

## Typed time and cancellable waits

Delivered B42.

Issue #635 aligns database busy timeouts, JWT validation, cookie lifetimes,
HTTP dates and SSE retry hints with `Duration` and `Timestamp`. WebSocket, SSE,
readiness and child deadline waits accept caller cancellation while preserving
server shutdown behavior. [`std.sync`](design/stdlib/sync.md#typed-deadline-waits)
provides typed channel, future, token and two-channel selection waits; explicit
millisecond primitives remain as low-level compatibility APIs (B42). Issue #792
makes the reference, tutorial and skill lead with the cancellable waits and
state that the channel, selection and future millisecond waits take no token,
with a lesson that ends a long selection on `SIGTERM`.

## Registered template fragments

Issue #835 adds [template includes](design/stdlib/template.md#reusable-fragments)
with explicit object contexts, isolated loop and inheritance scopes, and shared
render budgets. Reusable headers and row forms render directly without
application string concatenation or raw-markup trust assertions. The
[library record](completed-work/libraries.md#b38-library-breadth) also records
the delivered template subset.

## CPU availability and system inspection assessment

Delivered part of B38 in issue #716.

[`std.system.available_parallelism`](design/stdlib/system.md#available-parallelism)
provides a positive, fallible worker-count estimate, with bounded Linux affinity
and visible cgroup quota handling plus native Apple/Windows backends. Pool
examples teach explicit caller fallback. The
[coverage/backend assessment](design/stdlib/system-backends.md) records the
psutil-style platform gaps and Rust backend tradeoffs; the
[library delivery record](completed-work/libraries.md#b38-library-breadth) links
to the remaining B38 scope.

## Template literal whitespace control

Issue #837 delivers opt-in delimiter markers for adjacent ASCII source
whitespace, preserving default output, compact negative literals and original
byte diagnostics. See [the reference](design/stdlib/template.md#whitespace-control)
and [the library delivery record](completed-work/libraries.md#template-literal-whitespace-control).

## Bounded template conditions

Issue #836 adds [scalar comparisons, boolean expressions and `elif`](design/stdlib/template.md#expressions-and-conditional-branches)
so navigation and selection markup can use raw JSON IDs. Registered postorder
expression trees have an aggregate node cap and bounded depth; runtime boolean
operators short-circuit under the shared work budget. Strict scalar equality,
filter precedence and atomic registration remain explicit. A compatibility
follow-up preserves all 16,384 legacy negated placeholders under default limits
with a 32,768-node budget. Filter arguments,
arithmetic, ordering comparisons and calls remain unsupported.

## Checked HTML template rendering

Issue #839 adds opt-in structural preflight and inferred text/quoted-attribute
escaping for a bounded HTML subset. See [the contract](design/stdlib/template-html.md)
and [the delivery record](completed-work/libraries.md#checked-html-template-rendering).

## Bounded JSON pretty output

Issue #782 adds shared bounded pretty output for JSON events, trees and typed
values. See the [delivery record](completed-work/libraries.md#bounded-json-pretty-output-issue-782).

## HTTP response dates

Issue #786 adds automatic response dates with caller overrides and shared
bounded formatting. See the [delivery record](completed-work/libraries.md#http-response-dates-issue-786).

## Serialization diagnostics

Issue #783 adds bounded readable JSON/TOML causes, typed field paths and opt-in
source excerpts. See the [delivery record](completed-work/libraries.md#serialization-diagnostics-issue-783).

## HTTP malformed-capture responses

Issue #787 adds bounded custom pages for rejected captures while keeping
malformed input out of typed handlers. See the
[delivery record](completed-work/libraries.md#http-malformed-capture-responses-issue-787).

## Pool scheduler guidance (issue #895)

The [helper-loop lesson](tutorial/11-concurrency/scheduler-loops.md) and
[partial-preparation example](tutorial/11-concurrency/scheduler-preparation.md)
teach accepted helper-based submission/reception, receiver-last exit cleanup,
cooperative cancellation and typed-error preservation. The agent skill links
the same guidance. [Executor explanations](design/facilities/03-concurrency/executors.md#helper-based-schedulers)
distinguish scope-exit cleanup from mid-call shutdown and direct field borrowing
from the aggregate-argument gap. This changes guidance, not compiler acceptance.
The guidance distinguishes the bounded capture-free `Callable` exception
(issue #893) and discovered-versus-assumed shutdown provenance (issue #894),
delivered separately under [native concurrency](completed-work/language-and-tooling.md#b22-native-concurrency),
from remaining conservative helper limitations. Capability-bearing and erased
unknown calls, missing bodies and unrelated owned pools remain conservative;
neither the exception nor diagnostic witnesses establish deadlock freedom.
Tutorial integration (including skill fixtures), source links, Python helper
tests and the complete versioned-site build pass. Remaining concurrency scope stays in
[B22](backlog.md#scope-of-follow-on-work).
