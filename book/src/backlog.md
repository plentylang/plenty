# Backlog

This is the single maintained list of **remaining** language, compiler, runtime,
standard-library and tooling work. Entries are candidates, not promises about
syntax or delivery dates. Row order is a catalogue, not a priority list.

Delivered milestones and retired entries live in [Completed work](completed-work.md).
A B ID can appear there for its delivered subset and here for its remaining
extensions; IDs are never renumbered or reused. The
[implementation status](design/toolchain/02-architecture/support.md) and
[reference](design/index.md) describe what works today. [Proposals](proposals/index.md)
record rationale and alternatives, not another work queue.

## Current position

The highest priorities are to make allocation predictable, let more APIs
return borrows safely and reduce the memory cost of common values. Recent
[deliveries](completed-work.md) make these easier to tackle. Read-only APIs
now accept slices across the standard library, fixed-capacity tables support
consuming iteration, and generators can yield shared references into external
data. Borrowed dictionary lookups, cached sort keys and user-defined membership
also remove common workarounds.

Issue severity takes precedence over this ranking. Defects, reproductions,
claims and review state belong in the shared `issues.db`. These recommendations
leave ownership and API approval open. Preserve the installed-toolchain,
CLI/data, JSON-service, mutual-TLS and HTTP qualification checks.

### Next batches

| Priority | Work | First step |
| ---: | --- | --- |
| 1 | [B13 — allocator coverage](#b13-coverage-checklist) | Check typed serialization against provider stack bounds separately from [JSON encoder storage](design/stdlib/json.md#choose-encoder-storage). |
| 2 | B11 — broader stored references | Assess extending [single-origin view classes](design/language/05-ownership/view-classes.md) and [shared-view lists](design/language/05-ownership/04-returned-references.md#lists-of-shared-borrows) to multi-origin view classes, nested optional/fallible view payloads, or borrowed pipeline `reduce` over non-copyable items. |
| 3 | [B19 — record layout](#remaining-performance-work) | Use the [class field measurements](completed-work/performance.md#native-width-class-fields) to evaluate compact sum representations such as `Option[Box[T]]`. Compare size, copy cost and elapsed time. |
| 4 | B85 — actor HTTPS throughput | Improve the one-worker small GET and recheck all six cases on an idle host. Follow with mixed-load tail latency and native ARM qualification. |
| 5 | B96 — integer intervals | Build on `min`, `max` and enumeration bounds. Extend [comparison narrowing](design/language/03-types/intervals.md#limits) to `if` expressions, then consider `match` arms separately. |
| 6 | B76 — analytical workloads | Use large or rejection-heavy sales reports to decide where streaming multiple outputs pays off. |
| 7 | [B18 — macOS and Windows](#b18--macos-and-windows-implementation-sequence) | Establish native CI and test object formats, linking and calling conventions before broadening runtime support. |

**Suggested parallel work.** Start separate investigations for B13, B11 and
B19. Alongside them, scope independent changes for B96 and B22, stable
`sorted` copies (B37), early termination for parallel `any` and `all` (B75)
and JSON Lines (B51). Keep actor measurements separate from builds and tests.

### Lessons from the Blood comparison

The [comparison with Blood](design/comparisons/blood.md) suggests several
ways to make costs and failures easier to see. These are candidates within
the work areas below. They do not reorder the ranked batches.

- **Reproducible tests (B17).** With [bounded draw replay](completed-work/language-and-tooling.md#b17-tooling-and-packaging)
  available, focus on service substitution. For clocks, files and
  randomness, compare passing protocols explicitly with selecting services
  at compile time. Require visible dependencies and measure compilation,
  allocation and teaching costs before considering syntax.
- **Test selection (B17/B19).** Before skipping tests, compare predicted
  dependencies with full runs after body, signature, generic and effect
  changes. Include tests that depend on files or other external inputs.

### Performance evidence

[B101](completed-work/performance.md#b101--caller-context-in-view-loops-issue-1106)
reduced median elapsed time on x86-64 by 19.8% for mixed records and 48.6%
for digit classification. A static proof let the compiler skip caller-context
work in those loops. The HTTP decoder showed no clear timing gain. Apply the
same workload checks to shared slices created inside loops and redundant
text retain/release operations.

In the [x86-64 Linux actor comparison](development/http/actor-http-tls-comparison.md#warm-tls-throughput-after-checkpoint-changes),
five of six cases reached 80% of Axum throughput on 64 warm TLS connections.
Both one-worker GETs cleared the target in only five of eight rounds. Aim for
a repeatable margin across all six cases.

| Share of Axum throughput | Small GET | 16 KiB GET | Echo |
| --- | ---: | ---: | ---: |
| 1 worker | 79.45% | 80.40% | 83.00% |
| 4 workers | 85.23% | 85.67% | 82.42% |

### Workload and API decisions

- **B76 — analytical workloads:** fixed-size arrays, dictionary semantics,
  nested casts and broader list operations need separate scope. Use the
  [daily sales application](tutorial/special-purpose/dataframe-application.md)
  and `examples/sales_report/` as evidence: large or rejection-heavy workloads
  should guide multi-output streaming. Temporal/grouped as-of matching and
  time-bucketed/rolling aggregations need a separate workload before expanding
  the API.
- **B23/B76 — measured SIMD extensions:** packed views, wider shapes, broader
  predicates, maps/folds, runtime ISA selection and parallel scans need bounded
  legality and performance evidence. Account for code placement using the
  retained [placement research](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/placement-research.md).
- **B71 — additive error ergonomics:** reporting conveniences remain independent
  candidates, not prerequisites for typed HTTP composition.

Further library breadth, B11 stored-reference extensions and B72
state/linear-obligation experiments remain candidates requiring a concrete use
case and an agreed contract.

### Deliberate deferrals

- **B19 — module caching and streaming emission:** the
  [module-cache investigation](development/module-cache-investigation.md)
  rejected separately compiled modules, stored syntax trees and streaming
  emission. Replaying lowered modules could skip at most 20% of a real
  application's edit-build instructions, before its own costs.
  First measure sharing one frontend pass between the library check and the
  executable in `plenty build`. Reconsider replay if lowering unchanged modules
  then still dominates, or for a long-lived process; remote caching waits on a
  local per-module contract.
- **B22 — broader concurrency:** richer mapping/effects, streaming results,
  rendezvous, larger or send-side selection, richer pool identity/order and
  callback-effect inference remain deferred. Existing
  [channel](design/facilities/03-concurrency/channels.md#what-the-rule-does-not-decide)
  and [executor](design/facilities/03-concurrency/executors.md#shutdown-and-live-receivers)
  checks do not establish deadlock freedom. [Delivered subset](completed-work/language-and-tooling.md#b22-native-concurrency).
- Automatic parallelization (B24), optional backends (B20), stored-reference
  relationships (B11), broader callback erasure (B32) and automatic deep
  recursive operations (B33) require their own contracts and acceptance checks.

### Scope of follow-on work

**B22 — task models.** The [stackful-task investigation](proposals/stackful-tasks.md)
and [async/await exploration](proposals/async-await.md) do not commit Plenty to
either implementation. Before adoption, compare the same bounded TCP/HTTP
workload: I/O cancellation/registration lifetimes, allocation and failed-start
preservation, stack budgets, suspension/loan checks, memory and latency. Fixed
stacks trade pinning/relocation for reservations and fatal unchecked exhaustion.
Retaining native concurrency remains an option. Prefer library APIs over new
syntax; require bounded queues/backpressure, failed-send ownership, joins on
all exits, cooperative cancellation and partial-result cleanup. Scoped generic
tasks need not wait for heterogeneous callback storage in B32. Compare the
application code for the relevant [B104 scenarios](#b104--concurrency-ergonomics-and-qualification)
when evaluating a task model.

**B32 — additional callback representations.** Borrowed nonescaping erased
modes or worker-bound boxes need registry/event-handler use cases and a
specified invocation, move/drop, allocation-failure, capture-lifetime and
effect-certification contract first. Escaping borrowed captures depend on B11;
C ABI callbacks and foreign-library lifetimes remain B28.

## Work items

### Language, compiler and tooling

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B11 | Broader borrowing | Stored references and views beyond [single-origin view classes](design/language/05-ownership/view-classes.md), [lists of shared borrows](design/language/05-ownership/04-returned-references.md#lists-of-shared-borrows), and [indexed text fields](completed-work/libraries.md#indexed-text-fields-issue-1141); nested optional/fallible view payloads; borrowed pipeline `reduce` over non-copyable items; symbolic-index collection loans; field-precise loans through `mut` reference bindings; storing a borrowing generator in a class field (issue #899); parameters borrowing reference-carrying `Option`/`Result` (`&Option[&T]`, `&mut list[&strview]`, references to references); and per-name sub-place loans past an exclusive dereference. Preserve owner/variant stability and temporary lifetimes; measure precision against compile-time cost. [Archived proposal](https://github.com/plentylang/completed-proposals/blob/main/returned-reference-enums.md); [delivered subset](completed-work/language-and-tooling.md#b11-borrowing). |
| B12 | Practical I/O and iteration | Reassigning a binding to a frame borrowing another owner (storing a borrowing frame in a class field is B11). Cached scalar counts remain optional pending workload evidence. Explore [one borrowed text type](proposals/unified-borrowed-text.md) (unapproved; ordinary references and retained string handles remain supported). Further adapters need use cases; pipeline extensions are B75 and portable path semantics are B18. [Delivered subset](completed-work/language-and-tooling.md#b12-io-and-iteration). |
| B13 | Explicit allocator control | Extend allocator selection to remaining allocating language and `std` operations (keep system shorthand, forbid silent fallback). Extend [destination-owned SQLite field decoding](design/stdlib/sqlite-rows.md) beyond proven row/provider shapes. Audit remaining routing, provenance and scratch allocation. Retain explicit control for separate destinations and retries. Remaining [fixed-capacity](https://github.com/plentylang/completed-proposals/blob/main/fixed-capacity.md) work: decide `collect_into`, byte output ranges (`&mut [u8]`) and a bytes growth protocol; copying values holding fixed collections; decide how generic code can request `reserve` without breaking growth protocol implementations. [Sequence and checklist](#b13-explicit-allocator-implementation-sequence); [direction](https://github.com/plentylang/completed-proposals/blob/main/allocator-experiments.md); [delivered subset](completed-work/language-and-tooling.md#b13-explicit-allocator-experiments). |
| B14 | Typed error composition | Broader `Option`/`Result` adapters, typed composition of parsing/conversion errors, and loop-range proofs for shift counts as well as divisors. Preserve precise errors and use `Failure` only as a last resort; human-readable reporting extensions are B71. [Delivered subset](completed-work/language-and-tooling.md#b14-errors); [checked-default validation](completed-work/checked-default-validation.md). |
| B16 | Inference and value conveniences | Partial explicit type arguments, contextual literals across generic arguments, `NonZero[T]` module constants, saturating conversion, and zero-size unit storage (unit parameters still take an ABI register and unit fields/elements a slot). Require concrete use cases and contracts; parsing/conversion error composition is B14. [Delivered subset](completed-work/language-and-tooling.md#b16-values-and-syntax). |
| B17 | Modules, tooling and packaging | Shared per-user Git cache; semver tag selection (separate from multi-version support); per-module incremental objects (B19); re-exports and import-cycle policy; warning suppression and deny-warnings policy. LSP: document symbols, signature help, `case` pattern variants and incremental module re-checking. Measure changed-pipeline hosted savings for [release build reuse](completed-work/language-and-tooling.md#release-build-reuse-issue-859) (issues #859/#986) and [native qualification reuse](completed-work/language-and-tooling.md#native-qualification-build-reuse-issue-850) (issue #985). Further release targets are B18; `std` breadth is B38. Preserve deterministic lookup, standalone compilation and [reproducibility](design/toolchain/01-building/linking.md). See [tooling investigations](#tooling-investigations) and [delivered subset](completed-work/language-and-tooling.md#b17-tooling-and-packaging). |
| B18 | Windows and additional targets | Linux ARM64 is a release platform ([qualification](development/linux-aarch64.md), [glibc 2.28 audit](development/glibc-compatibility.md)); remaining ARM gates are dedicated hardware concurrency/signal stress, minimum kernel and page-size qualification, and release-libc-floor linalg qualification. ARM macOS and x86-64 Windows follow the [implementation sequence](#b18--macos-and-windows-implementation-sequence), [cross-platform assessment](proposals/cross-platform.md), [interface map](proposals/cross-platform/boundaries.md) and [toolchain experiments](proposals/cross-platform/experiments.md); Windows ARM64 remains deferred. Changing the linker alone does not add cross-compilation. The [Cosmopolitan/APE proposal](proposals/cosmopolitan.md) recommends a bounded x86-64 compatibility experiment before deciding on a broader port. |
| B19 | Measured codegen and storage | See [remaining performance work](#remaining-performance-work) and the [completed performance record](completed-work/performance.md). |
| B20 | Optional backends | Evaluate instruction and ABI coverage, tail calls, compile time, memory and runtime performance of the [LLVM and GCC experiments](completed-work/language-and-tooling.md#b20-experimental-backends). Evaluate the [libgccjit proposal](proposals/codegen-gcc.md) before adopting another production backend or common IR. Cranelift stays the production backend (the [Rust-source proposal](https://github.com/plentylang/completed-proposals/blob/main/rust-source-backend.md) was rejected). Rust crate dependencies are B17. |
| B22 | Native concurrency extensions | User-facing scoped pool jobs borrowing the submitting scope; broader iterator/closure mapping, streaming results, richer certified effects/types, rendezvous and broader selection; bounded blocking `Submitter` submit when needed. Mutable, one-shot, borrowed, generator-containing and indirect map callbacks, and generator frames in worker arguments/bodies (issue #909). Richer pool identity/order and callback effect inference. Preserve fallible submission and deterministic shutdown. See [follow-on scope](#scope-of-follow-on-work) and [delivered subset](completed-work/language-and-tooling.md#b22-native-concurrency). |
| B104 | Concurrency ergonomics and qualification | Build and maintain [representative programs](#b104--concurrency-ergonomics-and-qualification) to assess the cost of concurrency in application code. |
| B23 | SIMD extensions | Header caching and `Option` retest for transfers, guarded numerical state for transfers and parameter views, and broader call-boundary optimization (issue #929). Vector-count-owning views (needs B11 stored references), broader vector shapes, further predicates, [bitwise and 64-bit filter counts, column folds and range sources](proposals/automatic-simd.md), automatic lanes for consumed `Bytes`, `bytes` and `&array` loops, runtime ISA selection and parallel scans. Deterministic reciprocal square root estimates wait on integer lane shifts and float/integer lane bitcasts. Require separate evidence; hide alignment/tail/target bookkeeping, preserve checked arithmetic and ordered floating folds, and do not treat generic lists as packed arrays. Rejected experiments (declared-vector adoption issue #967, `rsqrtps` issue #946, [bitpacked clist](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/bitpacking.md) issue #655) are not scheduled. [Spikes/backend gates](https://github.com/plentylang/completed-proposals/blob/main/std-simd/evidence.md); [delivered subset](completed-work/performance.md#b23-simd). |
| B24 | Automatic parallelization | Deferred beyond B34. Require evidence that effects, cleanup, allocation failures and result ordering remain correct; a thread-count setting alone is insufficient. |
| B27 | Expanded C representations | Typed borrowed numeric/text/byte buffer exports beyond [C booleans](completed-work/language-and-tooling.md#c-boolean-interoperability) and [raw C host interfaces](completed-work/language-and-tooling.md#raw-c-host-interfaces); export text/byte buffers and views, error sums of payload-free enums, payload-carrying errors, recoverable returned ownership and explicit class-method adapters. Keep allocator provenance, output initialization and error-path transfer visible. [Owned export contract](design/facilities/04-interop/owned-exports.md). |
| B28 | Library loading/lifecycle | Generate loaders from extracted contracts without original export source; improve third-party C binding tooling and error detail. Target-specific C++ virtual-interface ABI and reference-counting validation (including VST3) with a pinned SDK and interface-identity harness. Typed/retained callback values, automatic C record layout, header-assisted bindings, checked alias-capable buffer abstractions, and complete `posix_spawn` bindings. Expand the [unloadable-library profile](design/facilities/04-interop/unloading.md) beyond Linux GNU x86-64 (broader runtime facilities, target qualification and unloadable generated loaders). [Current loaders](design/facilities/04-interop/loading.md); [delivered C interop](completed-work/language-and-tooling.md#raw-c-host-interfaces). |
| B29 | Further generic constraints | Protocol bounds on data, generic methods satisfying protocols, combined bounds/composition, generic aliases and enum constructor inference. Broader associated-type support for generic requirements, boxed protocols and anonymous sums; boxing builtin collections (`list`/`dict`/`set`). Check bodies against declared bounds so argument-independent errors stay at definitions; preserve explicit lookup and bounded specialization. Protocol access grants remain deferred ([rationale](https://github.com/plentylang/completed-proposals/blob/main/library-owned-operations.md)); [protocol method bodies](proposals/protocol-method-bodies.md) are unscheduled. [Boxed contract](design/language/07-generics/boxed-protocols.md); [delivered subset](completed-work/language-and-tooling.md#b29-generic-checking). |
| B32 | Broader callback storage | Borrowed and worker-bound erased modes, erased reference results and generator-containing environments in heap owners need separate contracts. Escaping borrowed storage depends on B11. See [follow-on scope](#scope-of-follow-on-work) and [delivered subset](completed-work/language-and-tooling.md#b32-callback-storage). |
| B33 | Deep recursive operations | Iterative fallible copy/format work storage and an explicit bounded-memory contract for structural equality/membership, without hidden allocation failure. Preserve cleanup, shared-string ownership and float/NaN behavior. [Rationale](proposals/recursive-data.md). |
| B36 | Named-call extensions | Finer protocol receiver tracking, deliberate builtin argument names and structured initialization for large records. Splats, variadics and `/`/`*` markers remain in the [unpacking proposal](proposals/keyword-arguments-and-unpacking.md). [Delivered subset](completed-work/language-and-tooling.md#b36-named-arguments-and-defaults). |
| B37 | Ordering extensions | Stable `sorted` copies without hidden allocation. Evaluate adaptive [Timsort/Powersort](proposals/timsort.md) merging and default-name migration only with measurements; use measured runtime-sort bounds (issue #331). [Delivered subset](completed-work/language-and-tooling.md#b37-ordering). |
| B38 | Standard-library breadth | See [standard library follow-ups](#standard-library-follow-ups) and [language ergonomics](#stdlib-driven-language-ergonomics). Further breadth requires a use case and scoped contract. Prefer Plenty unless native complexity/security justifies a wrapper; use the [engine criteria](design/toolchain/01-building/engines.md) for large native libraries. [Delivered modules](completed-work/libraries.md#b38-library-breadth). |

### Tooling investigations

These belong to B17 and are not scheduled implementation commitments:

- [Optional verification of Plenty programs](proposals/optional-verification.md)
  could check arithmetic justifications in `unchecked:` suites. Measure proof
  coverage, annotation effort and cost before considering broader contracts.
- [Model checking Plenty transition logic](proposals/transition-model-checking.md):
  try a second application beyond the two-job scheduler spike before designing
  reusable tooling.
- [Compiler boundaries](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring.md):
  a compilation session and further lowering-state extraction wait for a
  consumer; module replay remains B19.
- Single-file scripts: broader executable-cache toolchain coverage remains
  B17/B18; a script test command needs its own entry-point and discovery design.
  [Delivered subset](completed-work/language-and-tooling.md#b17-tooling-and-packaging).
- [Language editions](proposals/language-editions.md): wait for a concrete
  incompatible change; prove mixed-edition compilation with shared types/runtime
  before edition or migration tooling.
- [Rust crate dependencies](proposals/rust-crate-dependencies.md): next gate is
  real Plenty project integration with checked foreign owners and a coherent
  runtime build (generated C adapters are the proposal's recommendation).
- [Local semantic search](development/semantic-search.md): improve chunk
  boundaries and measure retrieval quality before deciding on committed index
  snapshots.

### Remaining performance work

B19 is evidence-driven; these are candidates, not an approved optimization
batch. Use [profiling](development/profiling.md),
[faster-linking evidence](proposals/faster-linking.md) and the
[completed performance record](completed-work/performance.md) as baselines.
Preserve checks, aliasing and floating-point order; bound compile-time and
code-size growth.

- **Generated code:** retain/release for text operands computed by calls or
  loaded in another block; dispatcher copies of sums with inline-record
  payloads; code size and compilation/link latency; ordinary shared range slices
  constructed inside loops still calling `plenty_byte_view`; a startup CPU check
  for shared and static libraries (which currently reject levels above
  `x86-64`). Revisit match density/size policies, additional spill-reload
  folding, statement packing or keeping a third field in a vector only when
  source-level measurements show a repeatable gain.
- **Intervals and arithmetic lowering:** checker intervals for general call
  results, broader loop counters and narrowing in `if` expressions,
  `match` arms and after `while` loops. Each B96 extension needs one
  exception-free rule. In
  codegen: signed dividends that may be negative, an x86-64 address-folded add
  of precomputed dividends in Cranelift (replacing subtract + two copies),
  loop-carried bounds for unsigned locals written by constant remainder, and
  `Bounded` intervals with negative lower bounds. Plain integer fields receive
  no inferred bound (whole-program inference was rejected).
- **Layout and cleanup:** packing for tuple and multi-field variant payloads,
  compact sum tags and niches (including `Option[Box[T]]`), relocation/release
  plans for records holding ranges, sums or managed fields, records over
  192 bytes, and tuple release plans. Measure inline copies
  beyond current runtime-copy paths; owned temporaries and nonscalar list rows
  still use runtime helpers. See the [inline text study](completed-work/performance.md#inline-text-in-records)
  for the trade-off between field width and allocation requests.
  [Flat-layout rationale](https://github.com/plentylang/completed-proposals/blob/main/flat-class-layout.md).
- **Serial frontend efficiency:** module-scope name hashing, builtin-sum
  interning and `Ty`/nominal-handle clone traffic (~10% of check samples with
  allocation excluded, issue #696; signature-map and nominal lock costs are
  below 2%). Whole-program table/cache misses still grow per-function cost at
  scale (issue #57); interned names or per-function batching need measurements.
  Further type-representation changes follow issue #302.
  [Measured attribution](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/performance.md#measured-attribution-issue-696).
- **Peak memory:** large generated programs peak during lowering, 7% above the
  peak of declaration preparation; a real application peaks in code generation
  ([measurements](development/module-cache-investigation.md#peak-memory)). Start
  with declaration preparation or the code-generation workers' memory.
- **Caching and lowering:** share one frontend pass between the library check and
  the executable in `plenty build`, keeping the check's coverage of modules the
  executable does not import and its open-module rules (issue #1149). [Deferred](#deliberate-deferrals): imported-interface lowering with
  explicit outputs, serialized operations/types, body-derived invalidation and
  per-function granularity for one-module programs (issue #317).
  A trusted opt-in remote cache waits on a local per-module contract; prove
  fresh-environment replay using
  [explicit module outputs](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/module-results.md)
  before persistence.
- **Upstream gates:** report/fix regalloc2's quadratic block-parameter handling
  before removing the 2,048-argument fallback; reopen issue #425's deferred
  arithmetic-check work only if Cranelift changes unfused overflow branches,
  frame setup or callee-save spills; folding a float reduction's load into
  `addsd` waits on Cranelift stop-counting block-call arguments as merging uses
  and merging the latch into the loop body (issue #853,
  `experiments/kernels/float-loads/upstream-use-state.md`).

### Stdlib-driven language ergonomics

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B71 | Error presentation | Benchmark-template migration after active comparisons, and separately scoped conveniences such as field-level redaction (e.g. URL userinfo). Case guards, implicit residual-set inference, empty sums, sum forwarding for mutable/consuming/`Self`-using/generic protocols and dynamic error objects remain deferred. Consider a shared bounded `std.error` context-chain type if more applications repeat the [documented pattern](design/stdlib/error.md#one-application-error-with-context) (issue #795). [Delivered subset](completed-work/libraries.md#b71-error-composition-and-http). |
| B72 | State/ownership ergonomics | Explore [typestate](https://github.com/plentylang/completed-proposals/blob/main/typestate-and-owned-transitions.md), runtime-state enums and real HTTP integration of the [owned-response experiment](https://github.com/plentylang/completed-proposals/blob/main/typestate-response-experiment.md). [Linear obligations](proposals/linear-obligations.md), [resolution scopes](proposals/linear-scope-resolution.md) and [integration boundaries](proposals/linear-integration.md) remain unapproved. Field moves through `Box`/`Shared`, per-element tuple tracking, partial destruction for `__del__` classes and whole-object destructuring need contracts. [Delivered subset](completed-work/language-and-tooling.md#b72-state-and-ownership). |
| B73 | Arenas/linked data | Before `std.arena`, replace caller namespaces with a safe arena-identity contract covering copy, concurrency, exhaustion, callbacks/movement cost, deletion/reuse, bad handles, affine cleanup, OOM preservation and tree/graph consumers. Keep linked lists, balanced trees and tries as examples until a workload justifies an API. Direct disjoint loans/worklists relate to B11; no intrusive-pointer extension implied. [Assessment/prototype](https://github.com/plentylang/completed-proposals/blob/main/arenas.md). |
| B75 | Pipeline extensions | Early stop for parallel `any`/`all` and integer range sources beyond `range[i64]`. Broader reusable iterator/view relationships are B12/B11. [Delivered subset](completed-work/language-and-tooling.md#b75-fluent-pipelines). |
| B76 | Columnar extensions | Temporal/grouped/floating as-of keys, time-bucketed/rolling aggregations, fixed-size arrays, dictionary semantics, nested casts and broader list operations need workload evidence. Validate use cases before static-schema/zero-copy machinery. For `clist`: row views/method adaptation, field references, affine fields, chunks, statistics, tombstones/vacuum and interchange. Broader SIMD/parallel scans are B23, borrowing B11/B12, pipelines B75. [Delivered subset](completed-work/libraries.md#b76-columnar-data). |
| B85 | Actor extensions | Raise one-worker small GET throughput from [79.45% of Axum](development/http/actor-http-tls-comparison.md#warm-tls-throughput-after-checkpoint-changes) to at least 80% on 64 warm TLS connections. Recheck all six cases after changes, especially the one-worker 16 KiB GET (80.40%). Compare mixed-load tail latency across batch sizes. Extend [actor HTTP qualification](development/http/actor-http-qualification.md) beyond x86-64 GNU/Linux: repeat four-worker native ARM measurements ([matrix](development/http/actor-http-resource-pressure.md#short-native-arm-matrix), [resident state](development/http/actor-http-fixed-routes.md#resident-actor-state-on-native-aarch64)) with dedicated client capacity to evaluate the 3.6× target; measure [inline checkpoint charging](development/http/actor-http-fixed-routes.md#inline-checkpoint-charging) on native AArch64; repeat [AArch64 pinned-worker qualification](https://github.com/plentylang/completed-proposals/blob/main/multicore-actors/qualification.md#guarded-stacks-and-host-signals-on-pinned-workers) on 16 KiB and 64 KiB kernels; extend [bounded TLS event-handler runs](development/http/actor-http-resource-pressure.md#verified-tls-with-a-blocked-upstream) to deployment traffic and longer runs including [home-local checkpoint queues](development/http/actor-http-home-residency.md#home-local-checkpoint-queues). Compare stage checkpoint budgets and qualify [budget scheduling](https://github.com/plentylang/completed-proposals/blob/main/actor-budget-scheduling.md) under sustained HTTP/TLS load and native AArch64 (signal, stack-overflow and tooling coverage). Add sliding-window/all-for-one restart, parent restart notices and an actor-specific `&mut self` spawn diagnostic. Give [web channels](design/stdlib/actor-webapp-services.md) their own timers, which need a service today. macOS heaps wait on B18. [Actor HTTP design](proposals/actor-http-server.md); [delivered subset](completed-work/libraries.md#b85-actors). |
| B80 | Plotting | Phase 5 of the [plotting proposal](proposals/std-plot.md): Milestone 3 geoms (`contour`, `density_2d`, `bin_2d`, `hex`, `polygon`, `quantile`), binned and `sec_axis` scales, `coord_polar`/`coord_radial`/`coord_trans`, and optional Polars stat push-down in `std.plot.dataframe`. [Delivered Phases 1–4](completed-work/libraries.md#b80-plotting). |
| B83 | Value-generic extensions | Derived sizes in signatures remain deferred; the optional internal `std.simd` rewrite over `array[T, N]` was declined because native SIMD lowering already targets the closed concrete lane enums. Index types tied to a view binding are a [proposal](proposals/value-dependent-types.md) gated on a measured whole-program gain. [Archived design](https://github.com/plentylang/completed-proposals/blob/main/value-generics.md); delivered [value parameters](completed-work/language-and-tooling.md#b83-value-parameters-and-b96-bounded-integers), [inline arrays](completed-work/language-and-tooling.md#b83-inline-arrays), and [per-instance static assertions](completed-work/language-and-tooling.md#b83-per-instance-static-assertions). |
| B87 | Std conventions | Align the deviations listed in [Standard library conventions](design/stdlib/conventions.md) as scheduled (booleans with B36, byte inputs with B39); file issues for untracked ones (`bounds:` vs `limits:`, `AllocError` unions, predicate names, `count()` sizes and `watch` shapes). |
| B96 | Bounded integer adoption | Further interval sources only when each is one exception-free rule (broader enumeration sources, narrowing in `if` expressions, after `while` loops and in `match` arms); adopt `Bounded` for `std.http.Limits.max_line`/`max_head` (`>= 2`) and fixed `std` ceilings (dynamic values currently still trap under ceiling metadata, issue #686). [Delivered subset](completed-work/language-and-tooling.md#b83-value-parameters-and-b96-bounded-integers). |

### Safety boundaries

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B98 | Stronger native trust and recovery boundaries | Assess and prototype the [safety-boundary proposal](proposals/trusted-safety-boundaries.md): explicit trusted modules and unchecked exports; checked foreign owners and owner-bound borrows; actor abandonment certification and conservative native callback crossings; transitive trust reports/admission policy; uniform callback safety guarantees. Proposed, not implemented or scheduled. Prefer confinement and recovery certification first; exact syntax and compatibility remain open. Related: B17 package policy, B22 effects, B85 actor isolation. |
| B99 | Trusted inline assembly | Unscheduled [proposal](proposals/inline-assembly.md). Prototype fixed-register scalar operands on x86-64 only when a concrete use case needs caller placement and a typed intrinsic fits poorly. Compare with C ABI calls and qualify allocation, effect checking and emission before adoption. Related: B98. |

### Units of measure

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B97 | Units plot axis labels | `std.plot` axis labels from quantity units (deferred; design open, including scale-appropriate display units such as `km` vs `m`; [candidate design](https://github.com/plentylang/completed-proposals/blob/main/units-of-measure.md#plot-axis-labels)). A `Positive[f64]` float domain is a separate follow-up. [Delivered compiler and stdlib support](completed-work/language-and-tooling.md#b97-compile-time-dimensions). |

### Runtime-independent protocol support

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B94 | Sans-I/O networking protocols | [Codec/session/driver direction](proposals/sans-io-protocols.md), with a [WebSocket session](completed-work/libraries.md#websocket-session-with-blocking-and-actor-server-drivers) shared by the blocking and actor server drivers. Remaining [acceptance gates](proposals/sans-io-protocols/websocket.md): an actor WebSocket client, which can take masking keys from [`std.secrets.os_now()`](design/stdlib/secrets.md#actor-handlers); coverage-guided fuzzing of the session; allocation-failure injection; and throughput, memory and fairness measurements with many idle and busy connections. Then decide the general convention from the [session contract](proposals/sans-io-protocols/contract.md). No universal protocol interface, new scheduler or wholesale HTTP rewrite. Broader protocols need separate scope under B38. |
| B103 | Protocol clients for threads and actors | [Proposal](proposals/protocol-clients.md). [Transport, pool, Redis, PostgreSQL and MySQL clients and their documentation delivered](completed-work/libraries.md#protocol-clients). [`kill`](design/stdlib/actor.md#killing-an-actor) ends one actor in any state. [`disconnected`](design/stdlib/actor-http-server.md#when-the-client-leaves) cancels a handler's waits when its HTTP client leaves. Remaining before this closes: a [100-seed pool stress run on AArch64](development/connection-pool-qualification.md#aarch64) (issue #1175), an hours-long run of the [soak with faults](development/database-soak.md) (issue #1176), and two findings of the first service built on the clients: a built-in retry on stale connections (issue #1180) and `str` fields in parallel HTTP handlers (issue #1181). Later, without issues yet: Redis subscriptions and PostgreSQL `LISTEN` as sessions, SMTP, `COPY`, array values, the binary format, statement caches, Redis Cluster, and pools on more targets. |

### Standard library follow-ups

Only outstanding extensions are listed here. Delivery records, issue/PR
references and reference links live in [Completed library work](completed-work/libraries.md).
B IDs keep their original scope; a closed initial issue does not approve a
follow-up, and all candidates require scope and acceptance checks.

| ID | Area | Remaining candidates |
| --- | --- | --- |
| B38 | Additional breadth | **GUI:** capturing callback environments, additional rendering features, egui data-bearing messages, broader input/accessibility/platform contracts, binary redistribution notices and nested pages/examples for any new widgets beyond the pinned [egui](https://docs.rs/egui/0.37.0/egui/widgets/index.html) and [iced](https://docs.rs/iced/0.14.0/iced/widget/index.html) bindings ([delivered GUI slices](completed-work/libraries.md#source-built-gui-packages)). **XML:** namespace URI resolution and tree/query APIs. **Watch:** recursive filesystem watches and automatic reconciliation. **Numerics:** float decomposition/adjacent values; constant function calls and `bytes` concatenation; post-core candidates in [numerics extensions](proposals/numerics-extensions.md) require a stated use case ([numerics core milestones 1–3 delivered](completed-work/libraries.md#b38-library-breadth)). **Linalg:** conditioning and sparse storage. **Image:** GIF/LZW/frames, baseline/progressive JPEG/encoding and WebP/VP8/VP8L/RIFF, then 16-bit buffers, streaming decode, metadata, resampling filters and the measured 2–6× Pillow speed gap (in Plenty under `Limits`). **Statistics/sketches:** broader numerical contracts; mergeable quantiles/frequent items, stronger tail accuracy and workload-led xor/fuse tuning. **System:** general cgroup accounting, CPU utilization sampling and filesystem free space ([assessment](design/stdlib/system-backends.md)). |
| B39 | Bytes | Stored views (B11); OS strings in `std.path`, `std.env`, `std.process` and `std.cli` remain `list[u8]`; text APIs accepting `&strview` are B12. [Delivered subset](completed-work/language-and-tooling.md#b12-io-and-iteration). |
| B40 | Binary streams | Unscheduled nonblocking descriptors, vectored I/O, peeking and erased streams. Typed open modes (an enum replacing `str` modes in builtin `open`, `std.io.open_file` and `open_path` together). |
| B41 | Error context | OS descriptions inside `describe`/`format` of builtin `IoError` causes (B14/B71; `native_message` is delivered). |
| B43 | Processes | Native process-readiness wakeups for deadline waits, child-to-child redirection, arbitrary descriptor remapping and dropped-child reaping policy. [Delivered process groups/waits](completed-work/libraries.md#typed-time-and-cancellable-waits). |
| B46 | Logs | JSON-lines sink, sampling/rate limits, per-module thresholds and span context. |
| B47 | Text/Unicode | Grapheme-aware text wrapping and broader classification; keep the external `unicode_text` package's Unicode version aligned with `std.unicode`. |
| B48 | Regex | Broader DFA/one-pass coverage (Unicode and assertions); full Unicode case folding, script and general-category properties. [Delivered acceleration](completed-work/libraries.md#b48-regex-acceleration) and [parsing APIs](completed-work/libraries.md#regex-parsing). |
| B49 | Collections/iterators | A separate container-to-iterator factory protocol and relaxed shared iterator-item lifetimes need concrete use cases. Further collections need use cases; Python `__len__`/`__contains__` names remain reserved (issue #645). [Delivered subset](completed-work/language-and-tooling.md#b49-length-method-dispatch). |
| B50 | Random/secrets | Jump/split streams, distributions/float ranges, weighted choice/element sampling, scratch-free secret integers and a zero-on-drop buffer. |
| B51 | JSON | Bulk scans outside string runs and JSON Lines. |
| B52 | TOML | Independent conformance checks (`toml-test`/reference crate); evaluate TOML 1.1. |
| B53 | CSV | Lenient parsing/recovery, header mapping/typed columns, non-UTF-8 encodings, multibyte delimiters and throughput benchmarks. |
| B54 | Encodings | Bulk native codec/packing throughput, streaming codecs and varints. |
| B55 | Filesystem | Passwd fallback, `XDG_RUNTIME_DIR` and `XDG_*_DIRS` search lists. |
| B56 | Concurrency primitives | Deadline and cancellable waits for acquiring a lock (`lock_before`) remain deferred; rwlocks and semaphores only with a concrete use case. |
| B60 | URLs | Relative resolution, normalization/equivalence, IDNA and form encoding. |
| B63 | HTTP client | WebSocket `permessage-deflate` and proxy tunnels (cookie jars and automatic content decoding were declined). |
| B64 | HTTP server | SSE client reader; waking SSE streams from channel messages rather than polling. |
| B65 | HTTP helpers | Static-file `Range` requests and directory indexes. |
| B66 | HTTP qualification | Generated route dispatch without user `match` waits on enum methods or existential protocol values; preserve existing qualification suites and [proxy fixture ownership](development/http/http-qualification.md#reverse-proxies) (issue #719). |
| B67 | Crypto | P-384/JWT ES384 and SHA-384 HMAC/JWT HS384; password storage (salt format, verification, parameter upgrades, Argon2) needs separate use-case and API review; [`pbkdf2_sha256`](design/stdlib/crypto-advanced.md#pbkdf2-hmac-sha-256) can serve it. |
| B68 | Compression | Gzip header access, zstd and trailing-zero tolerance; archives remain B69. |
| B69 | Archives | Policy-controlled link creation, mode/time restoration and streaming ZIP writes with data descriptors. |
| B70 | SQLite | Runtime allocator integration for accounting/failure injection, user-defined functions and backup API. |
| B78 | Diffs | Line-first pass for char/word diffs and diffs in `std.test` failures (B57). Performance baselines belong to B19. |
| B79 | Markdown | GFM tables, strikethrough/task lists and parser throughput beyond the recorded ~1 MB/s. |
| B82 | Graphs | Weak components, Prim/Floyd–Warshall, flow/matching, compaction, non-`f64` weights and `()` type arguments. |
| B100 | [Bigint arithmetic and radix conversion performance](backlog/bigint-performance.md) | Deferred after issue #987. Revisit decimal rendering or unequal multiplication below 256 limbs when a workload warrants it. |
| B102 | Live web applications | An asynchronous first mount, so that the first HTML of a [live page](design/stdlib/actor-webapp-live.md#mounting) can contain data held by another actor. Let an ordinary [`Application`](design/stdlib/actor-webapp.md#serving) page wait for a service's answer: a "later" reply that the site handler holds, a message to a service that carries the connection's address, and a second callback; only a `Host` can wait today. Clustering, uploads in live pages, nested live components, code reload and a generator need a workload first. Channel timers are B85. [Design](proposals/actor-webapp.md); [delivered subset](completed-work/libraries.md#live-web-applications). |

## Reconciled completed work

Delivery records and retired entries live in [Completed work](completed-work.md).
This heading remains as a link destination; completed-only B IDs no longer
appear here.

## Keeping this list useful

- Add, prioritize or split future work here. Keep IDs stable and link design
  detail rather than copying queues into proposals, tutorials or reference pages.
- Settle a candidate's scope and acceptance checks before implementation. Table
  order does not approve APIs or require every extension.
- Before syntax or builtins, state the user problem, why ordinary library code
  is insufficient, and ownership, allocation, compilation and teaching costs.
- On completion, move the delivered scope to [Completed work](completed-work.md),
  update reference, status and runnable lessons, and leave only genuine
  outstanding extensions here with a link to their delivery record.
- Issues, claims and review state stay in `issues.db`; reference pages describe
  implemented behavior. Use the [development workflow](development/workflow.md)
  for ongoing testing, documentation and performance practices.
- Historical proposals may contain old syntax or dependencies; introductory
  notices must say so. Future priorities belong here, not on completed-work
  pages.

A JIT and an interpreter remain out of scope. Async/await remains unadopted and
unscheduled under B22's investigation gates.

## B13 — explicit allocator implementation sequence

Public [`std.alloc`](design/stdlib/alloc.md) delivers system and compiled
custom-provider handles, safe byte blocks, selected builtin owners (boxes,
lists, dicts, sets), slices, copies and selected text/byte/formatting helpers
([delivered increments](completed-work/language-and-tooling.md#b13-explicit-allocator-experiments);
[design record](https://github.com/plentylang/completed-proposals/blob/main/allocator-experiments.md)). Implement the remaining
work in staged PRs:

3. **Complete the migration.** Extend [scoped selection](design/stdlib/alloc.md#scoped-selection)
   to remaining independent collection results,
   string operations, formatting paths, scratch buffers and allocating `std`
   APIs. Extend the [allocation-site inventory](design/toolchain/02-architecture/allocation-sites.md)
   as paths are audited, verifying routing, ownership and failure behavior.
   Update syntax, reference, tutorial and runnable examples together; package
   APIs must accept caller-provided allocators.
4. **Audit storage policies, not the absence of shorthand.** Use the
   [API review](completed-work/language-and-tooling.md#scoped-allocator-api-review)
   to distinguish independent storage choices from compiler dependencies.
   Check whether native byte and SQLite projections and generated formatting
   can call private helpers before narrowing their public interfaces. Verify
   failure and reuse behavior before replacing multi-stage policies. Document where
   every allocating operation obtains storage and provide a selectable path
   wherever callers need control. Test that ordinary independent results use the
   system policy, selected results and scratch use the requested provider
   without fallback, and owners grow and release through their retained
   provider, keeping allocation failure explicit in both interfaces.

### B13 coverage checklist

Use the [allocation-site inventory](design/toolchain/02-architecture/allocation-sites.md)
for verified paths and [Choose storage for a task](design/stdlib/alloc.md#choose-storage-for-a-task)
to distinguish owner growth from new results and scratch before proposing
another API. This is a family checklist, not a count of unaudited methods.

| Order | Family | Remaining work |
| --- | --- | --- |
| 1 | Collected formatting | [Field spellings](design/stdlib/fmt.md#select-scratch-for-conversions) audited through scalar conversions, quoted text and views, quantities, hooks and structural rendering. Reconcile writer and callback allocations separately. |
| 2 | Packed bytes and text conversions | Audited for slicing, ASCII case/strip, split, replace, join and strict/lossy UTF-8 decoding; check any remaining allocating byte/text conversions during reconciliation. |
| 3 | Other builtin results and temporary storage | Audit remaining collection constructors, transforms and text-producing methods. The inventory covers [updates and counter ranking](design/toolchain/02-architecture/allocation-sites.md#collection-updates-and-ranking), list ordering, consuming list growth and dictionary transfers. Keep independent output separate from borrowing, sharing and owner growth. |
| 4 | Library and package boundaries | See [bounded text construction](design/toolchain/02-architecture/allocation-sites.md#bounded-text-builders-and-joins), [shell words](design/toolchain/02-architecture/allocation-sites.md#shell-words), [Base32 storage](design/toolchain/02-architecture/allocation-sites.md#base32-storage), [hex and Base64 storage](design/toolchain/02-architecture/allocation-sites.md#hex-and-base64-storage), [key-value reads](design/toolchain/02-architecture/allocation-sites.md#key-value-lookups-and-scans), [SQLite results and staging](design/toolchain/02-architecture/allocation-sites.md#sqlite-results-and-staging) and the [URL storage inventory](design/toolchain/02-architecture/allocation-sites.md#url-components-and-query-pairs). Check typed serialization against provider stack bounds separately from [JSON encoder storage](design/stdlib/json.md#choose-encoder-storage). Continue auditing public APIs across the [module table](design/stdlib/index.md#modules) (encoding, parsing, serialization, file/stream I/O and native wrappers), recording which outputs and temporaries belong to the caller, writer/callback or foreign library. |
| 5 | Reconcile and close | Cross-check the public inventory against compiler-generated operations, runtime allocation sites and transitive helpers. Record ordinary policy and selection evidence (or rationale against selection) for every allocating path; exercise refusal without fallback, cleanup, growth and release. Unclassified paths keep B13 open. |

Ordinary system allocation and explicit selection are both permanent choices:
there is no ambient allocator, and inputs never choose the allocator for an
independent result. This is an API contract, not a security boundary preventing
foreign code from obtaining its own allocator. Scoped/resettable arenas remain a
separate lifetime contract. Cross-thread allocator safety is part of builtin
integration; thread-confined providers remain supported only by the experimental
generic owner.

## B18 — macOS and Windows implementation sequence

The [portability design](proposals/cross-platform.md) records rationale and
[toolchain evidence](proposals/cross-platform/experiments.md); this section owns
the work sequence. Target ARM64 macOS and x86-64 Windows while preserving both
Linux architectures. Use isolated child worktrees with agreed component
ownership; provision native CI execution before treating either port as tested.

| Work package | Dependency / owned components | Completion evidence |
| --- | --- | --- |
| B18.1 — backend and toolchain decisions | Standalone probes; pinned Cranelift, Zig/cargo-zigbuild, C/Rust adapters; compare Windows MSVC and GNU | Real Mach-O/COFF output and native CI execution of mixed ABI/tail/large-frame fixtures; record SDK/CRT/deployment choice and unwind strategy. Cross-link success alone is insufficient. |
| B18.2 — target and host separation | B18.1 findings; `toolchain`, frontend facts, cache/runtime identity | One target description, explicit build-host/compiler-host/output-target identities; incompatible combinations rejected; existing Linux suites pass. |
| B18.3 — object and linking interfaces | B18.2; object metadata/exports/source/trap/coverage records, drivers/distribution | ELF preserved; Mach-O/COFF metadata, retention, exports and relocation round trips pass; no GNU options leak into other drivers. |
| B18.4 — dependency and runtime builds | B18.1–2; `build.rs`, native sources, test hooks, engine helper | Both runtime modes and native dependencies match target; Cargo and embedded builds agree; choose direct-build vs. orchestrated Cargo with a measured prototype; no recursive Cargo lock contention. |
| B18.5 — runtime core | B18.3–4; memory, errors, entropy, threads, mutex/parking, signals/exceptions, actor recovery | Minimal native Plenty program, C callbacks, fallible allocation, secure randomness, stack protection and recovery tests pass on each OS; no success stubs or hidden allocation regressions. |
| B18.6 — OS contracts and services | Design alongside B18.1; implementation after B18.5; paths/resources/files/process/readiness/watch | Lossless names, full process status, rooted filesystem security and resource-aware cancellation tests; explicit watch/shutdown capabilities; separate portable contracts from Linux-only APIs. |
| B18.7 — library parity | B18.6; networking/DNS/TLS/HTTP, SQLite/KV, crypto/compression, dataframe/linalg | Real native execution, including both optional engines and CPU fallbacks; count skipped/early-return opt-ins separately; publish exact capability gaps before any preview. |
| B18.8 — developer workflows | B18.3–6; package CLI/cache/LSP/fuzz/export tools and tests | Extracted installation handles spaces/Unicode, literal arguments, replacement races, diagnostics and library hosts; explicitly report unqualified fuzz/sanitizer paths. |
| B18.9 — release admission | B18.7–8; native CI, packaging, notices, minimum-version audits, signing policy | Offline clean-machine compilation with documented prerequisites; tested target/engine artifacts, baseline OS/SDK/CRT evidence and signing/unsigned-preview policy. Preserve Linux ARM's outstanding hardware/release gates. Experimental macOS ARM64 (`.tar.gz`, macOS 11+, ad-hoc signed) and Windows x86-64 (`.zip`, Windows 10+, dynamic MSVC CRT, unsigned) archives exist with dataframe engines and smoke tests; remaining: library-parity smoke tests (B18.7), project workflows (B18.8), signing and notarization. |

Current status:

- Native CI passes full compiler/runtime builds, unit tests, platform-boundary
  checks, generated-program callback/result probes and the
  [native smoke suite](proposals/cross-platform/experiments.md#native-cranelift-ci-smoke-tests)
  on macOS ARM64 and Windows x86-64 MSVC, alongside Linux x86-64 and ARM64.
- Experimental Mach-O/COFF application output, centralized target facts (initial
  B18.2), native mutex/thread/signal/exception/entropy foundations (initial
  B18.5) and dataframe preview archives are in place.
- Remaining gates: large frames, unwind, Rust boundaries and runtime
  dependencies (B18.1); full OS contracts, standard-library parity, developer
  workflows and release admission (B18.5–9). Both new OS targets remain
  experimental, not release-qualified.
- B18.1 and B18.6 design research can run together; B18.3 and B18.4 can proceed
  in separate worktrees after the common target description settles. User-facing
  cross-compilation, Intel macOS and Windows ARM64 remain separate decisions.

## B104 — Concurrency ergonomics and qualification

Build a set of small, executable programs to check whether Plenty
[keeps concurrent programs simple](design/principles.md#keep-concurrent-programs-simple).
Record gaps where a program cannot yet be written.

| Application task | What to check |
|---|---|
| Fetch three URLs concurrently | Collect the results and account for each failure. |
| Return the first successful response | Cancel the other requests and handle the case where all fail. |
| Process 10,000 files | Keep at most eight in flight and release each file promptly. |
| Query a database from an HTTP handler | Reuse an ordinary query helper. End the lease on every exit and return the connection to the pool only if it is ready for another request. |
| Cancel a slow query when the HTTP client disconnects | Stop the work and ensure the next borrower gets a usable connection. |
| Share a cache across handlers | Coordinate updates without exposing synchronization details to each handler. |
| Restart a failed service | Bound retries and account for outstanding requests. |
| Shut down a server gracefully | Stop accepting work, drain or cancel pending requests and release resources. |

Revisit the examples periodically and when considering a new concurrency
abstraction. Compare idiomatic solutions with the same resource limits and
failure guarantees. Record the concepts, supporting types, coordination
code and lifecycle steps each caller needs, including on failure or
cancellation. Identify what the library or runtime could handle once for
all callers. Avoid line-count targets.
