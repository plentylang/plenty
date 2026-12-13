# Backlog

This is the single maintained list of **remaining** language, compiler, runtime,
standard-library and tooling work. Entries are candidates, not promises about
syntax or delivery dates. Row order is a catalogue, not a priority list.

Delivered milestones and retired entries live in [Completed work](completed-work.md).
[Documentation fragment labels](completed-work/language-and-tooling.md#documentation-fragment-labels)
are delivered; fragment execution rules are unchanged.
A B ID can appear there for its delivered subset and here for its remaining
extensions; IDs are never renumbered or reused. The
[implementation status](design/toolchain/02-architecture/support.md) and
[reference](design/index.md) describe what works today. [Proposals](proposals/index.md)
record rationale and alternatives, not another work queue.

The experimental Windows x86-64 dataframe build and release packaging are
recorded in [completed work](completed-work/libraries.md#windows-x86-64-dataframe-packaging).
The macOS ARM64 dataframe subset is recorded in
[completed work](completed-work/libraries.md#macos-arm64-dataframe-packaging).
Broader native OS qualification remains in B18.7.
[Native qualification build reuse](completed-work/language-and-tooling.md#native-qualification-build-reuse-issue-850)
(issue #985) delivers concurrent stable/pinned preparation with packaging waiting
for all three jobs to complete, with measured baselines from run 43647440733
available for warm-run analysis; further hosted elapsed savings remain unmeasured.

## Current position

B34's bounded cleanup/review, B71's typed HTTP acceptance batch, B76's initial
dataframe datatype expansion, the initial B39–B70 library slices and B17 package
tooling have landed. Their delivery records are in [Completed work](completed-work.md).
Preserve their installed-toolchain, CLI/data, JSON-service, mutual-TLS and
HTTP qualification checks during further work.

Issue severity takes precedence over the batches below. Defects, reproductions,
claims and implementation/review status belong in the shared `issues.db`.
Nothing on this page assigns ownership or approves an API without a scoped
agreement and acceptance checks.

### Next batches

- **B76 — analytical workloads:** fixed-size arrays, dictionary semantics,
  nested casts and broader list operations need separate scope. Use the
  [daily sales application](tutorial/special-purpose/dataframe-application.md)
  and `examples/sales_report/` as evidence: truly large or rejection-heavy
  workloads should guide multi-output streaming. Temporal/grouped as-of
  matching and time-bucketed/rolling aggregations need a separate workload
  before expanding the API.
- **B23/B76 — measured SIMD extensions:** packed views, wider shapes, broader
  predicates, maps/folds, runtime ISA selection and parallel scans need bounded
  legality/performance evidence. Account for code placement using the retained
  [placement research](proposals/columnar-list/placement-research.md).
- **B71 — additive error ergonomics:** reporting conveniences remain independent
  candidates, not prerequisites for typed HTTP composition.

Further library breadth, B11 stored-reference extensions and B72
state/linear-obligation experiments remain candidates requiring a concrete use
case and an agreed contract. This sequence preserves the existing batch scope;
it does not schedule all catalogue entries.

### Deliberate deferrals

- **B19 — module caching and frontend scale:** serial efficiency, streaming
  lowering/emission and per-module caching need measurements and a focused
  batch. The [module-cache investigation](development/module-cache-investigation.md)
  rejected separately compiled modules and stored syntax trees. A lowered-module
  cache needs imported interfaces and invalidation by body-derived facts;
  its broad-import benchmark offered about 30 ms of frontend work in a 44 ms
  body-edit build. Revisit for frontend-bound std-heavy applications, using
  [module-edit measurements](development/module-edits.md) as the baseline.
  Remote caching waits on a local per-module contract.
- **B22 — broader concurrency:** richer mapping/effects, streaming results,
  rendezvous, larger or send-side selection remain deferred. Existing
  [channel](design/facilities/03-concurrency/channels.md#what-the-rule-does-not-decide)
  and [executor](design/facilities/03-concurrency/executors.md#shutdown-and-live-receivers)
  checks do not establish deadlock freedom. [Helper-scheduler guidance](completed-work.md#pool-scheduler-guidance-issue-895)
  is delivered (issue #895), covering the bounded capture-free `Callable`
  exception (issue #893) and discovered-versus-assumed shutdown provenance
  (issue #894), delivered separately under [native concurrency](completed-work/language-and-tooling.md#b22-native-concurrency).
  Richer pool identity/order and callback-effect inference remain outside that subset.
  [Several jobs in flight](tutorial/11-concurrency/scheduler-window.md) uses
  [`std.sync.Completions`](design/stdlib/sync.md#completionst), which owns
  admission and result delivery so the easiest pool use cannot form the
  submit/completion cycle (issue #902); a channel scheduler receives on `Full`.
  Its waits poll futures in 10 ms slices; a wait-for-any would replace that,
  either as a pool-level completion condition variable with a generation count
  (`next` would then borrow the pool) or as per-collector wakers registered on
  each future.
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
tasks need not wait for heterogeneous callback storage in B32.

**B32 — additional callback representations.** Shared, mutable and one-shot
erased owners exist. A borrowed nonescaping erased mode or worker-bound boxes
need registry/event-handler use cases and a specified invocation, move/drop,
allocation-failure, capture-lifetime and effect-certification contract first. Escaping borrowed captures depend on B11;
C ABI callbacks and foreign-library lifetimes remain B28.

## Work items

### Language, compiler and tooling

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B11 | Broader borrowing | Broader stored references and views beyond [single-origin view classes](design/language/05-ownership/view-classes.md), and nested optional/fallible view payloads; returning a borrow chosen among several reference parameters; symbolic-index collection loans; field-precise loans through `mut` reference bindings. Storing a borrowing generator in a class field, which needs the class to carry its loan (issue #899). Parameters borrowing a reference-carrying value (`&Option[&T]`, references to references); per-name loans for names bound below an exclusive payload, so copying one out leaves its siblings usable (sub-place loans past a dereference). Preserve owner/variant stability and temporary lifetimes; measure precision against compile-time cost. [Proposal](proposals/returned-reference-enums.md); [delivered subset, including returned builtin views, single-origin view classes and streaming user iterators from issue #945 and the `len` call-borrowing fix for issue #683](completed-work/language-and-tooling.md#b11-borrowing). |
| B12 | Practical I/O and iteration | [Builtin shared windows/chunks](completed-work/language-and-tooling.md#shared-windows-and-chunks-issue-950) are delivered (issue #950). [Streaming user iterators](completed-work/language-and-tooling.md#user-iterators-issue-945-step-3) are delivered (issue #945 step 3); broader stored borrowing is B11 and portable path semantics are B18. Documentation and editor guidance are reconciled for issue #882; the advisory [`text-view-parameter` lint](design/toolchain/01-building/warnings.md#text-view-parameter) delivers reader-parameter suggestions (issue #883). Builtin text operation parity, pure-Plenty readers, direct byte access and [runtime-backed text readers](completed-work/libraries.md#runtime-backed-text-input-views-issue-864) accepting `&strview` are [delivered](completed-work/language-and-tooling.md#b12-io-and-iteration), completing the read-only input scope of issue #864; cached scalar counts are optional pending workload evidence. [Template quote scanning](completed-work/libraries.md#template-quote-scanning) avoids repeated view indexing (issue #881). Explore [one borrowed text type](proposals/unified-borrowed-text.md), subject to naming, representation and generic-reference decisions; ordinary references for getters and retained string handles remain supported; no unification implementation approved. Generator composition (issue #872) is [delivered](completed-work/language-and-tooling.md#b12-io-and-iteration): lent generator loops, [joining different producers](design/language/09-iteration/03-generators.md#frame-ownership-and-identity) where a value is chosen, reassigned or returned (including `Option`/`Result` payloads, whether built there or already built, issue #900), and `next` on borrowed-item pipelines. [Borrowing generator frames](design/language/09-iteration/03-generators.md#borrowing-frames) deliver returned generators, generators wrapping borrowing generators, and `.generator()` over borrowed locals, reference, view and `&mut` sources (issue #899). [Reference items](design/language/09-iteration/03-generators.md#reference-items) (`Generator[&T]`, issue #912) are delivered, and a by-value `Generator[&T]` parameter is a returned-reference origin (issue #921); `.generator()` and comprehensions over reference items remain. Carried-reference generator parameters (issue #913) are delivered; a generator takes a pipeline as `&mut Generator[T]` after `.generator()`, not as a lent `&mut Iter[T]`. Remaining: storing a borrowing frame in a class field (B11), and reassigning a binding to a frame borrowing another owner. Further adapters need use cases; pipeline-specific extensions are B75. [Delivered subset](completed-work/language-and-tooling.md#b12-io-and-iteration). |
| B13 | Explicit allocator control | Extend [delivered allocator handles, selected builtin owners and blocks](completed-work/language-and-tooling.md#b13-explicit-allocator-experiments) to all allocating language/std operations; keep system shorthand and forbid silent fallback. [Package-declared allocators](proposals/package-allocators.md) are a separate, unscheduled proposal. Extend [destination-owned SQLite field decoding](design/stdlib/sqlite-rows.md) beyond the proven row and provider shapes; fresh selected result collection remains separate. Audit routing, provenance and scratch allocation beyond [list destinations](design/toolchain/02-architecture/allocator-storage.md#list-destination-facts) and [explicit text factory results](completed-work/language-and-tooling.md#explicit-text-factory-result-facts); scoped/resettable arena lifetimes remain separate. [Implementation sequence and acceptance checks](#b13-explicit-allocator-implementation-sequence); [direction and evidence](proposals/allocator-experiments.md). Bounded/inline-capacity containers can build on delivered B83 arrays/value parameters; [`FixedList[T]`](design/stdlib/alloc.md#fixed-capacity-lists), [`FixedSet[T]`, `FixedDict[K, V]`](design/stdlib/alloc.md#fixed-capacity-sets-and-dictionaries) and [`FixedBytes`](design/stdlib/alloc.md#fixed-capacity-byte-buffers) are delivered, with inserts within capacity no slower than the builtin ones; [`StaticList[T, N]`](design/stdlib/alloc.md#static-lists), with inline storage over a std-only slot store, is delivered; [`StaticSet[T, N]`, `StaticDict[K, V, N]` and `StaticBytes[N]`](design/stdlib/alloc.md#static-sets-dictionaries-and-byte-buffers), with an inline bucket index, are delivered ([step 4](proposals/fixed-capacity.md#implementation-sequence)); [growth protocols](design/stdlib/alloc.md#growth-protocols) `ListLike`, `SetLike` and `DictLike` are delivered (step 5), without `reserve`, `collect_into` or byte output ranges; a [byte budget and a startup pool](design/stdlib/alloc.md#budgets-and-pools) are delivered as providers written in Plenty (step 6), without a remaining-bytes query or block coalescing. [Inline block moves](completed-work/language-and-tooling.md#inline-block-moves) and [reusable pool links](completed-work/language-and-tooling.md#reusable-pool-links) are delivered (issues #1083 and #1087). [Destructor-only cleanup](completed-work/language-and-tooling.md#destructor-only-cleanup) is delivered (issue #1088). Std functions that only reorder or overwrite a caller's list (`Rng.shuffle`, `std.simd` transfers) already take views for them. All three list families share [recoverable index errors](completed-work/language-and-tooling.md#recoverable-list-insertion) on insertion (issue #1084). Remaining [fixed-capacity](proposals/fixed-capacity.md) work: retype the about 100 public std functions that take `&list[T]` where a `&[T]` view would serve; decide `collect_into` and whether byte output ranges (`&mut Bytes, start, stop`) move to `&mut [u8]` views, with a bytes growth protocol; copy a value that holds a fixed collection; owned iteration of fixed sets and dictionaries; `FixedDict.get(key, default)`; `StaticDict.update`; `reserve` in the growth protocols. |
| B14 | Typed error composition | Broader Option/Result adapters beyond the delivered fallback/mapping helpers (issues #800/#820), typed composition of parsing/conversion errors, and loop-range proofs for shift counts as well as divisors. Preserve precise errors and use `Failure` only as a last resort. Human-readable reporting extensions are B71. Checked-default core and its arithmetic-boundary rationale (issue #861), recoverable shift counts and float `try_from` (issue #862), module-constant divisor and shift-count proofs (issue #863), coordinated repository/benchmark-template adoption and bounded validation are recorded in the [delivered subset](completed-work/language-and-tooling.md#b14-errors) and [validation record](completed-work/checked-default-validation.md). |
| B16 | Inference and value conveniences | Partial explicit type arguments, contextual literals across generic arguments; `NonZero[T]` module constants; saturating conversion; zero-size unit storage (unit parameters still take an ABI register and unit fields/elements a slot). Require concrete use cases/contracts, not automatic extensions of today's inference. Parsing/conversion error composition is B14. [Delivered subset, including pattern-binding while loops, block-if statement values (issue #674), tuple patterns/nested unpacking (issue #675), expected types through class constructors, `Shared`/`Box` and later branch arms (issue #797), expected-result inference for generic calls (issue #873), ordinary type-parameter inference for lending calls (issue #874), and unit as an ordinary value type (issue #870)](completed-work/language-and-tooling.md#b16-values-and-syntax). |
| B17 | Modules, tooling and packaging | [Release automation and unified native checks](completed-work/language-and-tooling.md#b17-tooling-and-packaging) are delivered. Shared per-user Git cache; semver selection over tags (separate from multiple-version support); per-module incremental objects (B19); re-exports and import-cycle policy. Warning suppression and deny-warnings policy remain separate decisions after [unused-import diagnostics](completed-work/language-and-tooling.md#b17-tooling-and-packaging) (issue #818). Source formatting: evaluate and implement the conservative [`plenty fmt` proposal](proposals/plenty-fmt.md), with a shared whole-document LSP adapter; no formatter is delivered yet. LSP: document symbols, signature help, `case` pattern variants and incremental module re-checking; [find references and rename](completed-work/language-and-tooling.md#b17-tooling-and-packaging) are delivered. Preserve deterministic lookup, standalone compilation and [reproducibility](design/toolchain/01-building/linking.md). Release artifacts: four targets via `scripts/release/target.sh`, with manual dry runs of the release workflow. [Release build reuse](completed-work/language-and-tooling.md#release-build-reuse-issue-859) (issues #859/#986) records baseline runs; changed-pipeline hosted savings remain unmeasured. Further targets need runtime/linker/artifact tests (B18); std breadth is B38. [Manager installation](completed-work/language-and-tooling.md#plenty-manager-installation) is delivered for three hosts. Exploratory workflows are listed under [tooling investigations](#tooling-investigations). [Delivered subset](completed-work/language-and-tooling.md#b17-tooling-and-packaging), including [multiple transitive dependency versions](https://github.com/plentylang/completed-proposals/blob/main/multiversion-dependencies.md) with source identities, edge-specific pins, inspection and shared-resource restrictions, the [completed script design](https://github.com/plentylang/completed-proposals/blob/main/single-file-scripts.md) and [optimized build defaults](completed-work/language-and-tooling.md#optimized-builds-by-default-issue-723). Short file aliases are [delivered](completed-work/language-and-tooling.md#short-file-extensions-issue-851) (issue #851). |
| B18 | Windows and additional targets | Native GNU/Linux AArch64 compiler/runtime implementation is present alongside x86-64: baseline ARMv8-A code generation, target-aware native dependencies, Linux bindings, UDF traps, stack handling and AAPCS64 actor recovery. Qualification includes host SIGILL coexistence (issue #588), first actor-heap ownership (issue #589), and native libFuzzer discovery (issue #591). [Development and emulated qualification](development/linux-aarch64.md) records the reproducible harness; B17 owns artifact delivery. Native ARM CI passes the compiler/runtime suites, both optional engines and Docker proxy tests. Linux ARM64 is a release platform: archives are built and tested on native ARM runners and smoke-tested on AlmaLinux 8 and Debian 13. The [v0.8.9 artifact audit](development/glibc-compatibility.md) confirms glibc 2.28 compatibility for both Linux targets (issue #730). Remaining ARM gates: dedicated hardware concurrency/signal stress, minimum kernel and page-size qualification. Packaged linalg integration and tutorial tests pass under the ARM guest; that local artifact does not qualify the release libc floor. The updated [cross-platform assessment](proposals/cross-platform.md), [interface/source map](proposals/cross-platform/boundaries.md) and [toolchain experiments](proposals/cross-platform/experiments.md) guide ARM macOS and x86-64 Windows; Windows ARM64 remains deferred. Changing the linker alone does not add cross-compilation. The [Cosmopolitan/APE proposal](proposals/cosmopolitan.md) recommends a bounded x86-64 compatibility experiment and identical-artifact non-Linux qualification before deciding on a restricted profile or broader port. |
| B19 | Measured codegen and storage | See the [remaining performance work](#remaining-performance-work); [compiler build timings](completed-work/performance.md#b19-profiling-and-concluded-investigations) are available, and completed measurements and optimizations are in the [performance record](completed-work/performance.md). |
| B20 | Optional backends | Evaluate the [GCC proposal](proposals/codegen-gcc.md) before adopting another backend/common IR. The [Rust-source proposal](https://github.com/plentylang/completed-proposals/blob/main/rust-source-backend.md) was rejected on 2026-11-14; no further implementation is planned. Cranelift stays the production backend. Rust dependencies are B17. |
| B22 | Native concurrency extensions | User-facing scoped pool jobs borrowing the submitting scope; broader iterator/closure mapping, streaming results, richer certified effects/types, rendezvous and broader selection. `@thread_safe` foreign calls (issue #772) and `@thread_movable`/`@thread_shareable` opaque types, applied to `std.dataframe` (issue #833), and nonblocking worker-side submission through `Submitter` (issue #789) are delivered; a bounded blocking `Submitter` submit is deferred until a need appears. Errno capture is issue #779. Mutable, one-shot, borrowed, generator-containing and indirect map callbacks need separate scope, as do generator frames in worker arguments and bodies (issue #909 rejects generator arguments by name). Bounded capture-free callback shutdown precision (issue #893) and bounded shutdown-effect diagnostic witnesses (issue #894) are delivered; joins and nested submissions now share reachable list factory facts. Richer pool identity/order and callback effect inference remain outside that subset. The [actor blocking-effect check](completed-work/libraries.md#b85-actors) is delivered. Preserve fallible submission and deterministic shutdown. Task-model gates are under [follow-on scope](#scope-of-follow-on-work). [Delivered subset](completed-work/language-and-tooling.md#b22-native-concurrency). |
| B23 | SIMD extensions | Float-vector sqrt, float lane conversions between `f64x2`/`f64x4` and `f32x4` (issue #946) and native construction/tuple unpacking are [delivered](completed-work/performance.md#b23-simd); packed list transfers, indexed access through slice views and guarded numerical state over those view accesses are also delivered; header caching and the `Option` retest for transfers, guarded state for transfers and for views received as parameters, and broader call-boundary optimization remain in issue #929. A view type that owns its vector count (needs B11 references in fields), broader vector shapes, further predicates, total maps/modular folds, runtime ISA selection and parallel scans. [Declared-vector adoption](completed-work/performance.md#rejected-declared-vector-adoption-issue-967) (issue #967) was rejected after the source prototype's AVX2 cycles tied and its default profile was 14.82% slower. The unmerged implementation is preserved on `origin/codex/issue-967-source-vec3`; no vector adoption/layout/collection work is scheduled by that rejected investigation. Require separate evidence; hide alignment/tail/target bookkeeping, preserve checked arithmetic and ordered floating folds, and do not treat generic lists as packed arrays. A reciprocal square root estimate was measured and declined in issue #946: on Zen 4 n-body it gained 1.4% at the default level and lost 1.6% at `x86-64-v3`, and `rsqrtps` bits differ between vendors, targets and profiles; a deterministic estimate needs integer lane shifts and float/integer lane bitcasts ([record](completed-work/performance.md#b23-simd)). Bitpacked clist storage was measured and rejected in issue #655 ([bitpacked clist columns](proposals/columnar-list/bitpacking.md)). [Spikes/backend gates](proposals/std-simd/evidence.md); [delivered subset](completed-work/performance.md#b23-simd). |
| B24 | Automatic parallelization | Deferred beyond B34. Require evidence that effects, cleanup, allocation failures and result ordering remain correct; a thread-count setting alone is insufficient. |
| B27 | Expanded C representations | Typed borrowed numeric/text/byte buffer exports beyond [delivered C booleans](completed-work/language-and-tooling.md#c-boolean-interoperability) and the [delivered trusted raw host access](completed-work/language-and-tooling.md#raw-c-host-interfaces); export text/byte buffers and views, error sums of payload-free enums, payload-carrying errors, recoverable returned ownership and explicit class-method adapters. Keep allocator provenance, output initialization and error-path transfer visible. [Owned export contract](design/facilities/04-interop/owned-exports.md). |
| B28 | Library loading/lifecycle | Generate loaders from extracted contracts without original export source; improve third-party C binding tooling and error detail. Target-specific C++ virtual-interface ABI and reference-counting validation (including VST3), with a pinned SDK and native interface-identity harness, remain separate work. [Context-bound indirect host calls](completed-work/language-and-tooling.md#host-context-native-callbacks) are delivered. [Explicit executable adapters](completed-work/language-and-tooling.md#native-executable-callbacks) reuse the checked library interface. Typed/retained callback values, automatic C record layout and header-assisted bindings need separate contracts. The [initial unloadable-library profile](design/facilities/04-interop/unloading.md) supports Linux GNU x86_64 native hosts; broader runtime facilities, target qualification and unloadable generated loaders remain. [Explicit initialized data exports](completed-work/language-and-tooling.md#initialized-c-data-exports) provide immutable native objects with function/data relocations; typed layout derivation remains. [Raw C callback addresses and certified host-thread exports](completed-work/language-and-tooling.md#raw-c-host-interfaces) are delivered; automatic record layout and checked alias-capable buffer abstractions remain. [Current resident/thread-bound loaders](design/facilities/04-interop/loading.md). Call-scoped string vectors and immediate native errno capture are [delivered](completed-work/language-and-tooling.md#call-scoped-ffi-string-vectors-and-native-errors-issues-779780) (issues #779/#780); complete `posix_spawn` bindings still need their own record/ownership contracts. |
| B29 | Further generic constraints | Protocol bounds on data, generic methods satisfying protocols, combined bounds/composition, generic aliases and enum constructor inference. Check bodies against declared bounds so argument-independent errors stay at definitions; preserve explicit lookup and bounded specialization. [Library-owned operations](https://github.com/plentylang/completed-proposals/blob/main/library-owned-operations.md) favors composition/capabilities; protocol access grants remain deferred. [Protocol bodies](proposals/protocol-method-bodies.md) records agreed default/final dispatch, member-specific grants and definition-time contract checking, not automatic injection; no implementation scheduled. Static protocol associated types and return mismatch diagnostics (issue #1082) are [delivered](completed-work/language-and-tooling.md#static-protocol-associated-types). Broader associated-type support for generic requirements, boxed protocols and anonymous sums needs a separate contract. Builtin `list`/`dict`/`set` satisfying protocols through their builtin methods, with associated types, is [delivered](design/language/07-generics/protocols.md#builtin-collections) for [fixed-capacity collections](proposals/fixed-capacity.md#implementation-sequence), with std's [growth protocols](design/stdlib/alloc.md#growth-protocols) built on it; boxing them is not supported. Explicit `Box[P]` owners, shared/mutable dispatch and fixed-argument inference are delivered; see the [contract](design/language/07-generics/boxed-protocols.md). [Delivered implementation and investigation records](completed-work/language-and-tooling.md#b29-generic-checking). |
| B32 | Broader callback storage | Borrowed and worker-bound erased modes, erased reference results, and generator-containing environments in heap owners need their own contracts. Mutable and one-shot erased owners are delivered (issue #871). Escaping borrowed storage depends on B11; see [follow-on scope](#scope-of-follow-on-work). [Delivered subset](completed-work/language-and-tooling.md#b32-callback-storage). |
| B33 | Deep recursive operations | Iterative fallible copy/format work storage and an explicit bounded-memory contract for structural equality/membership, without hidden allocation failure. Preserve cleanup, shared-string ownership and float/NaN behavior. [Rationale](proposals/recursive-data.md). |
| B36 | Named-call extensions | Finer protocol receiver tracking, deliberate builtin argument names and structured initialization for large records. Splats, variadics and `/`/`*` markers remain in the [unpacking proposal](proposals/keyword-arguments-and-unpacking.md). [Delivered defaults/named calls](completed-work/language-and-tooling.md#b36-named-arguments-and-defaults). |
| B37 | Ordering extensions | Cached sort keys, stable `sorted` copies and user-defined ordering without hidden allocation. The [ordering proposal](proposals/user-type-ordering.md) recommends `__cmp__`/`Order` for comparisons/equality and runtime sorting, not dictionary keys. Stable key sorting shipped as a plain merge sort (issue #806); evaluate adaptive [Timsort/Powersort](proposals/timsort.md) merging and default-name migration only with measurements. Use measured runtime-sort bounds (issue #331). Until user ordering lands, `__cmp__` and the `__eq__`/`__lt__` family are compile errors (issue #613). Tuple operators use partial component comparison and sorting a total order (issue #616); a user `__cmp__` must fit that split. [Delivered subset](completed-work/language-and-tooling.md#b37-ordering). |
| B38 | Standard-library breadth | See [library follow-ups](#standard-library-follow-ups) and [ergonomics](#stdlib-driven-language-ergonomics). Further breadth requires a use case and scoped contract. Prefer Plenty unless native complexity/security justifies a wrapper; use the [engine criteria](design/toolchain/01-building/engines.md) for large native libraries. [Delivered modules](completed-work/libraries.md#b38-library-breadth). |
| B101 | Trap sites without caller-context frames | Std calls record the user call site with `plenty_caller_enter`/`plenty_caller_leave` (about 37 instructions per call in the fixed-capacity measurements). Instead, a trap in std code would walk frame pointers and map each return address through a table to the nearest user frame's site. Needs frame pointers preserved in Cranelift output, a return-address-to-site table, and AArch64 checks; it would replace the elision rules in `src/codegen/sites.rs` (issue #842) and the runtime's `CallerScope` restores. Keep trap output and `__caller_location` unchanged. |

### Tooling investigations

These belong to B17 and are not scheduled implementation commitments:

- [Model checking Plenty transition logic](proposals/transition-model-checking.md):
  the scheduler spike explores two jobs and replays counterexamples. Try a second
  application before designing reusable tooling.

- [Compiler boundaries](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring.md): structured
  diagnostics, scoped recorder/teardown policy, the `op` and syntax-layer splits
  and grouped pipeline state are delivered (issues #691–#695). A compilation
  session and further lowering-state extraction wait for a consumer. Module
  replay remains B19, not a wholesale frontend rewrite.

- Single-file script manifests, isolated dependency resolution, durable locks and
  argument forwarding are [delivered](completed-work/language-and-tooling.md#b17-tooling-and-packaging).
  [Git dependencies work with symlinked cache paths](completed-work/language-and-tooling.md#script-git-dependencies-with-a-symlinked-cache).
  Warm executable hits also [skip runtime extraction](development/script-startup.md)
  (issue #699).
  Broader executable-cache toolchain coverage remains B17/B18; a script test command
  would require its own entry-point/discovery design.
- [Language editions](proposals/language-editions.md): wait for a concrete
  incompatible change; prove mixed-edition compilation with shared types/runtime
  before edition or migration tooling.
- [Rust crate dependencies](proposals/rust-crate-dependencies.md): three prototypes
  compare Rust ABI, generated C adapters and Rust-source lowering. The next gate
  is real Plenty project integration with checked foreign owners and a coherent
  runtime build; generated C adapters are the proposal's recommendation.
- [Local semantic search](development/semantic-search.md): improve chunk boundaries
  and measure retrieval quality before deciding on committed index snapshots.
  The [Plenty script and native inference helper](development/semantic-search-corpus.md) are delivered.

### Remaining performance work

B19 is evidence-driven; these are candidates, not an approved optimization batch.
Dominated index-increment overflow elimination is [delivered](completed-work/performance.md#b19-generated-code-and-storage).
The [immediate sum mapper optimization](completed-work/performance.md#immediate-sum-mappers-issue-1019)
removes redundant capture copies and tag tests in checked `map_or` chains (issue #1019).
The [structural n-body study](completed-work/performance.md#n-body-structural-feasibility-issues-929-and-930)
led to [guarded numerical state and bounded loop expansion](completed-work/performance.md#guarded-numerical-state-issue-930)
for the original n-body source, to [paired divisions and square roots](completed-work/performance.md#paired-divisions-and-square-roots),
to [clist columns as numerical state](completed-work/performance.md#clist-columns-as-numerical-state)
to [rows of pair data kept in vectors](completed-work/performance.md#rows-of-pair-data-in-vectors)
and to [spill reloads folded after register allocation](completed-work/performance.md#spill-reloads-folded-after-register-allocation-issue-930)
(Cranelift fork, local PR #1232).
The [issue #930 disposition](completed-work/performance.md#n-body-residual-optimization-issue-930)
records the deferred n-body work.
Revisit folding additional spill reloads, packing source-level statements or
keeping a third field in a vector when a representative loop and source-level
measurements show a repeatable gain. Native constructors, tuple unpacking,
packed list transfers, indexed view accesses and guarded state for loops
containing those accesses are [delivered](completed-work/performance.md#b23-simd).
Preserve checks/aliasing and FP order; bound compile-time and code-size growth.
Array syntax alone does not deliver the measured gain.
Value bounds, positive-divisor floor division and counter checks in `and`
conditions are delivered (spectral-norm, mandelbrot and fasta kernels in
`experiments/kernels/value-bounds/`), as are rotated list-index conditions,
countdown-free unit-step range loops (issues #932 and #933;
`experiments/kernels/indexed-conditions/`), [countdown-only loops for unused
range elements](completed-work/performance.md#unused-range-elements-issue-973)
(issue #973), and inline `bytes` value reads
(`experiments/kernels/bytes-literals/`), and x86-64 branches on the flags of
every checked add and subtract (issue #934, in the Cranelift fork) and loads
folded into branch compares
([issue #935](completed-work/performance.md#loads-folded-into-branch-compares-issue-935),
in the Cranelift fork); the
remaining per-pass cost is for fasta a value live across a call before the loop and kept in a stack slot, which is reloaded and stored back on each pass when all registers are in use (issue #939 fixed fasta's `random_fasta`, its cold call blocks and its register-to-register moves). Issue #947 is closed as not worth fixing: two fork prototypes that remove those reloads from a cut-down loop left the real benchmarks unchanged and regressed n-body; see `experiments/kernels/loop-reloads/`. The regalloc2 fork keeps a trap path's call arguments from pinning registers across its loop ([loop-exit blocks](completed-work/performance.md#loop-exit-blocks-kept-off-the-loops-allocation)) and moves a split value's pieces into its spill bundle's register when that register is free (`docs/spill-bundle-registers.md` in the fork), and extends a stack-held value's register over a loop that uses it on every pass when a register is free there (`docs/loop-extension.md`); n-body clist's list and column headers are read once before the step loop ([loop-nest header reads](completed-work/performance.md#loop-nest-header-reads)). Known returns of inlined calls skip the `?` test (issue
#936), and a reference parameter's stored field is forwarded to the next read
(`experiments/kernels/field-rng/`).
[Terminal accessor wrappers](completed-work/performance.md#terminal-accessor-inlining-issue-958)
also inline when they own no cleanup and every terminal target itself inlines
(issue #958); real and indirect tail boundaries remain calls.
A local whose loop writes are all remainders by positive constants keeps a
bound across passes (issue #940), and a nonnegative `Bounded` field supplies
its bounds to arithmetic on `get` (issue #937), with `Bounded.from` storing a
proved range without a check:
[remainder locals and bounded fields](completed-work/performance.md#remainder-locals-and-bounded-fields-issues-940-and-937).
The checker's [integer intervals](design/language/03-types/intervals.md) make
arithmetic that fits its type infallible in the language and pass that
verdict to code generation (issue #952):
[checker intervals](completed-work/language-and-tooling.md#integer-intervals-in-the-checker-issue-952).
Remaining there: narrowing by a dominating `if` or `while` comparison, and
intervals for loop counters, `min`/`max` and call results, each only as one
exception-free rule.
An unsigned division or remainder by a constant uses a one-word reciprocal
chosen from the dividend's bound (issues #953 and #954), and the low product
(`imul; shr`) when the bound keeps it within 64 bits (issue #960):
[division by a constant](design/toolchain/02-architecture/emission.md#division-by-a-constant).
Remaining there: an add of the precomputed dividend in place of the subtract
and its two register copies needs a change to Cranelift's x86-64 address
folding; signed
dividends that may be negative keep Cranelift's sequence. An unsigned
remainder by a constant records its bound (issue #961), but an unsigned local
written in a loop carries none across passes.
Not done: a plain integer field gets no bound (whole-program inference from
its writes was rejected), `Bounded` intervals with a negative lower bound give
codegen no bound, and the checker still requires `OverflowError` in the
signature of arithmetic that codegen proves in range.
Lazy fallible dictionary initialization is [delivered](completed-work/language-and-tooling.md#lazy-dictionary-initialization-issue-966)
(issue #966). Key-only dictionary probes are [delivered](completed-work/performance.md#b19-generated-code-and-storage);
key construction from a byte range skips validated clamps and the dispatcher
(`experiments/key-construction/`), and `get_or_insert` hits skip the
dispatcher, the general key comparison and the streaming hasher
(`experiments/dictionary-hits/`); a heap key's hit is one runtime function.
`dict[str, V].get_or_insert_bytes` looks a key up by borrowed bytes and builds
it only on a miss (issue #949), which k-nucleotide now uses; its remaining hit
cost outside the hash is the cache miss on the bucket load. Its counting loops
now use shared windows (issue #950); ordinary shared range slices constructed inside
other loops still call `plenty_byte_view` on every pass. Not delivered:
borrowed-key `get`, `get_ref`, `get_mut` and `in` for `str` keys, a `&strview`
form, and a borrowed form for `dict[bytes, V]`.
[Transitive caller-context proofs](completed-work/performance.md#transitive-caller-context-proofs-issue-948)
are delivered (issue #948), including bounded wrappers retaining proven
context-independent native callees. Combined with terminal-call inlining
(issue #958), single-site and three-site `Bytes.to_text_range` kernels and the
larger owned-key k-nucleotide comparison omit that outer context scope.
The size budgets remain unchanged; no reliable whole-program CPU improvement
is established by the measurements.
Issue #931 records the earlier key-construction measurements.
Use [profiling](development/profiling.md), [faster-linking evidence](proposals/faster-linking.md)
and the [completed measurements](completed-work/performance.md) as baselines.
The [Benchmarks Game baseline refresh](completed-work/performance.md#benchmarks-game-baseline-refresh-2026-11-11)
records full-suite measurements at `1ade579c`; optimization scope remains here.
The [benchmark source pages](completed-work/performance.md#benchmarks-game-source-pages-2026-11-12)
make the measured programs available alongside that baseline.
A [nine-worker regex-redux variant](completed-work/performance.md#parallel-regex-redux-2026-11-12)
now also matches the reference's parallel pattern counting.
[Buffered replacement](completed-work/performance.md#buffered-regex-replacement-issue-971)
delivers the output-construction improvement (issue #971).
[Regex match iteration](completed-work/performance.md#regex-match-iteration-issue-1016)
reduces per-match overhead in dense substitutions (issue #1016). Broader regex
acceleration remains under B48.
The [k-nucleotide counting-loop investigation](completed-work/performance.md#k-nucleotide-counting-loop-investigation-issue-743)
(issue #743) is concluded; its delivered fixes and rejected counting experiment
are recorded there.

- **Generated code:** retain/release for text operands computed by calls or loaded
  in another block; dispatcher copies of sums with inline-record payloads;
  code size and compilation/link latency. Revisit match density/size policies
  only with application/CPU evidence. Opt-in
  [CPU levels](design/toolchain/01-building/linking.md#cpu-levels) x86-64-v2 and
  x86-64-v3 with a startup check and 128-bit VEX code are delivered (issue #962,
  stage 1; [measurements](completed-work/performance.md#cpu-levels-issue-962-stage-1)),
  as is `std.simd.f64x4` lowered as two 128-bit halves at every level (stage 3;
  [measurements](completed-work/performance.md#f64x4-as-two-f64x2-halves-issue-962-stage-3));
  rows of pair data in `f64x2` registers for expanded numerical state (stage 2,
  issue #930; [measurements](completed-work/performance.md#rows-of-pair-data-in-vectors));
  and 256-bit `ymm` registers for `f64x4` at x86-64-v3 through the Cranelift
  fork (stage 4;
  [measurements](completed-work/performance.md#f64x4-in-ymm-registers-issue-962-stage-4));
  remaining: a CPU check for shared and static libraries, which reject levels
  above x86-64 until one is designed. Narrow spills in functions that hold a
  256-bit value were measured and not adopted (issue #969;
  [measurements](completed-work/performance.md#narrow-spills-beside-256-bit-values-issue-969-not-adopted)).
  Strict byte-method dispatcher removal (issue #741), loop-cached byte
  access (issue #843), caller sites in inlined byte access (issue #842) and
  one-word reference reads (issue #844) are recorded in the
  [byte-access delivery record](completed-work/performance.md#byte-method-access-issue-741).
- **Layout/cleanup:** natural record-field packing beyond 16-byte slots, compact
  sum tags/niches, relocation/release plans for records holding ranges/sums/other
  managed fields, records over 192 bytes and tuple release plans. Measure inline
  copies beyond current runtime-copy paths; owned temporaries and nonscalar list
  rows still use runtime helpers. [Flat-layout rationale](https://github.com/plentylang/completed-proposals/blob/main/flat-class-layout.md).
  Box size (issue #814): a plain box of a class stores its record flat after
  its header, with no descriptor word, and small allocations come from the
  runtime's [size-class pool](design/toolchain/02-architecture/memory.md#small-block-pool),
  so a binary-trees node is a 48-byte block (C: a 32-byte chunk).
  **Deferred proposal:** `Option[Box[T]]` keeps a tag word rather than a null
  niche. A niche needs 8-byte sum slots rather than uniform 16-byte ones, so
  it waits for a proposal covering record packing; it would make the node
  32 bytes.
- **Serial frontend efficiency:** module-scope name hashing, builtin-sum
  interning and `Ty`/nominal-handle clone traffic (about 10% of check samples with
  allocation excluded; issue #696). The signature map and nominal fact/lock costs
  measured below 2% and are not candidates. Whole-program
  table/cache misses still increase per-function cost at scale (issue #57);
  interned names or per-function batch processing need measurements. Further
  type-representation changes follow the completed issue #302 investigations.
  [Measured attribution](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/performance.md#measured-attribution-issue-696)
  records the profile; existing frontend function symbols and type-fact caches
  are not missing features.
- **Peak memory:** lower and emit one function at a time instead of retaining
  full syntax/operation sets at phase boundaries (issue #54). IR construction's
  measured 7% of emission CPU limits scaling only above about fourteen cores.
- **Caching/lowering:** imported-interface lowering with explicit outputs and
  serialized operations/types; body-derived invalidation and per-function
  granularity for one-module programs (issue #317). Separately evaluate lowering
  only reachable `std` functions. A trusted opt-in remote cache follows a local
  per-module contract, not before it. Prove fresh-environment replay using
  [explicit module outputs](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/module-results.md)
  before persistence. See [deferrals](#deliberate-deferrals).
- **Upstream gates:** regalloc2's quadratic block-parameter handling needs an
  upstream report/fix before removing the 2,048-argument fallback. Reopen issue
  #425's deferred arithmetic-check work only when Cranelift changes unfused
  overflow branches, frame setup or callee-save spills; do not treat closed
  investigations as active claims. Folding a float reduction's load into
  `addsd` needs Cranelift to stop counting block-call arguments as merging
  uses, then a latch merged into the loop body (issue #853; write-up in
  `experiments/kernels/float-loads/upstream-use-state.md`).

### Stdlib-driven language ergonomics

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B71 | Error presentation | Benchmark-template migration after active comparisons, and separately scoped conveniences such as field-level redaction (for example URL userinfo, beyond shipped class/enum redaction). Case guards, implicit residual-set inference, empty sums, sum forwarding for mutable, consuming, `Self`-using or generic protocols, and dynamic error objects remain deferred ([shared-receiver bound forwarding](completed-work/language-and-tooling.md#protocols-on-anonymous-sums-issue-875) is delivered, issue #875); explicit residual member patterns are delivered (issue #824). A shared bounded `std.error` type for one application error with labels at several layers (a typed cause plus capped operation labels, like the [documented pattern](design/stdlib/error.md#one-application-error-with-context)) is a follow-up if more applications repeat it (issue #795). [Delivered composition/HTTP work](completed-work/libraries.md#b71-error-composition-and-http). |
| B72 | State/ownership ergonomics | Explore [typestate](https://github.com/plentylang/completed-proposals/blob/main/typestate-and-owned-transitions.md) and runtime-state enums. [Linear obligations](proposals/linear-obligations.md), [resolution scopes](proposals/linear-scope-resolution.md) and [integration boundaries](proposals/linear-integration.md) do not approve implementation or blanket std conversion. Real HTTP integration of the [owned-response experiment](https://github.com/plentylang/completed-proposals/blob/main/typestate-response-experiment.md) remains unexplored. Field moves through `Box`/`Shared`, per-element tuple tracking, partial destruction for `__del__` classes and whole-object destructuring need contracts. [Delivered subset](completed-work/language-and-tooling.md#b72-state-and-ownership). |
| B73 | Arenas/linked data | Before `std.arena`, replace caller namespaces with a safe arena-identity contract covering copy/concurrency/exhaustion, review callbacks/movement cost, and qualify deletion/reuse, bad handles, affine cleanup, OOM preservation and tree/graph consumers. Keep linked lists/trees as examples until a workload justifies an API; the [linked-list lesson](tutorial/04-collections/linked-lists.md) covers owned chains and index-based bidirectional links ([delivery](completed-work/language-and-tooling.md#linked-list-tutorial)), and [balanced-tree examples](design/examples/data-structures/balanced-trees.md) demonstrate B-tree/red-black insert/delete and invariant checks ([delivery](completed-work/language-and-tooling.md#balanced-tree-examples)); the [Unicode trie](design/examples/data-structures/trie.md) adds iterative prefix retrieval and pruning ([delivery](completed-work/language-and-tooling.md#unicode-trie-example)). Direct disjoint loans/worklists relate to B11; no intrusive-pointer extension implied. [Assessment/prototype](https://github.com/plentylang/completed-proposals/blob/main/arenas.md). |
| B75 | Pipeline extensions | [Pairing unequal iterators with optional fill values](completed-work/language-and-tooling.md#pairing-unequal-iterators) and [seeded serial sums over numeric iterables](completed-work/libraries.md#summing-numeric-iterables) are delivered. [Ordered and unordered streaming merges](design/language/09-iteration/06-pipelines.md#streaming-worker-results) are delivered. Early stop for parallel `any`/`all` and integer range sources beyond `range[i64]`. Broader reusable iterator/view relationships are B12/B11. The [diagnostic for advancing borrowed pairs](completed-work/language-and-tooling.md#diagnostic-for-advancing-borrowed-pairs-issue-1061) is fixed. The four original stages and their [pipeline tutorial](tutorial/05-iteration/pipelines.md) are [delivered](completed-work/language-and-tooling.md#b75-fluent-pipelines). |
| B76 | Columnar extensions | Temporal/grouped/floating as-of keys, time-bucketed/rolling aggregations, fixed-size arrays, dictionary semantics, nested casts and broader list operations need workload evidence. Validate use cases before static-schema/zero-copy machinery. For `clist`: row views/method adaptation, field references, affine fields, chunks, statistics, tombstones/vacuum and interchange. Broader SIMD/parallel scans need legality/performance evidence (B23); borrowing B11/B12, pipelines B75. [Delivered dataframe/clist subsets](completed-work/libraries.md#b76-columnar-data), including [shared-cursor column zip](completed-work/performance.md#selected-field-column-zip-issue-888) (issue #888) and [conditional callback captures](completed-work/performance.md#conditional-callback-captures-issue-891) (issue #891). |
| B85 | Actor extensions | Bring both single-worker GET routes within 20% of Axum and confirm the [other four results](design/stdlib/actor-http-tls-comparison.md#instruction-counts-under-load) under repeated load. Measure owned header costs (issue #1097) after [HTTP field scans](completed-work/performance.md#http-field-scans-issue-1096). After [local readiness delivery](completed-work/performance.md#local-readiness-delivery-issue-1091) and [cheaper message moves and parsing](completed-work/performance.md#actor-https-instructions-issue-1092), investigate tag tests after [immediate enum moves](completed-work/performance.md#immediate-enum-moves-issue-1093) (issue #1099) and checkpoint and native guard costs (issue #1094). Measure mixed-load tail latency with larger batches. Extend the recorded [actor HTTP qualification](design/stdlib/actor-http-qualification.md) beyond x86-64 GNU/Linux. Matched normal/fault comparisons are recorded; actor WebSocket/SSE adapters remain; WebSocket uses B94's shared session and [driver/upgrade contract](proposals/sans-io-protocols/websocket.md); after [socket suspension and parked watch handling](design/stdlib/actor.md#waiting-for-socket-io), [blocking-work offload](proposals/actor-blocking-work.md) for ordinary files and native calls has a [private bounded pool](proposals/actor-blocking-work/runtime.md#native-pool). Compare stage checkpoint budgets and qualify [budget scheduling](proposals/actor-budget-scheduling.md) under sustained HTTP/TLS load and on native AArch64, including signal, stack-overflow and tooling coverage. Qualify [multicore stages with pinned workers](proposals/multicore-actors.md), building on the [delivery and construction experiments](proposals/multicore-actors/evidence.md). After [accepted TCP handoff](proposals/multicore-actors/evidence.md#accepted-tcp-streams-on-pinned-workers), [write backpressure](proposals/multicore-actors/evidence.md#tcp-write-backpressure), [DNS completion](proposals/multicore-actors/evidence.md#dns-completion-on-pinned-workers) and [TLS child handoff](proposals/multicore-actors/evidence.md#actor-owned-tls-child-handoff), the [private plain HTTP driver](proposals/multicore-actors/evidence.md#whole-request-http-admission-and-drain) covers whole-request admission and drain. The [parallel whole-request entry points](design/stdlib/actor-http-server.md#parallel-whole-requests) cover plain TCP and TLS. Extend the [bounded TLS event-handler runs](design/stdlib/actor-http-resource-pressure.md#verified-tls-with-a-blocked-upstream) to deployment traffic and longer TLS runs. Repeat the four-worker [native ARM measurement](design/stdlib/actor-http-resource-pressure.md#short-native-arm-matrix) with dedicated client capacity to evaluate the 3.6× target. Sliding-window/all-for-one restart, parent restart notices and an actor-specific `&mut self` spawn diagnostic remain. macOS heaps wait on B18. [Actor HTTP design](proposals/actor-http-server.md), [delivered actors/network/TLS/HTTP](completed-work/libraries.md#b85-actors). |
| B80 | Plotting | Finish the [accepted core milestone](proposals/std-plot.md): remaining scales, smoothing, broader facet controls and font-measured layout. Then broader geoms/PNG, dates, reflected records and a separate dataframe bridge. [Delivered subset](completed-work/libraries.md#b80-plotting). |
| B83 | Inline arrays and value-generic extensions | Value parameters and `Bounded` are [delivered](completed-work/language-and-tooling.md#b83-value-parameters-and-b96-bounded-integers). [Inline arrays and contextual generic literals](completed-work/language-and-tooling.md#b83-inline-arrays) are delivered. Remaining accepted [design](proposals/value-generics.md): per-instance assertions, then measured internal SIMD rewrite (B23). The [static collections](proposals/fixed-capacity.md#the-static-collections) ([`StaticList[T, N]`](design/stdlib/alloc.md#static-lists), [`StaticSet`, `StaticDict` and `StaticBytes`](design/stdlib/alloc.md#static-sets-dictionaries-and-byte-buffers)) are delivered. Derived sizes in signatures remain deferred. Index types tied to a view binding are a [proposal](proposals/value-dependent-types.md) gated on a measured whole-program gain. |
| B87 | Std conventions | Public `std` APIs follow [Standard library conventions](design/stdlib/conventions.md). Align the listed deviations as they are scheduled (booleans with B36, byte inputs with B39); file issues for the untracked ones: `bounds:` vs `limits:`, `AllocError` unions, predicate names and `count()` sizes, `watch` shapes. Delivered: `ThreadPoolExecutor.cancel_pending()` replaces `shutdown(bool)` (issue #631); every thread start fails with `SpawnError`, and owned starts return their job (issue #630); native hooks are std-only intrinsics taking `&Bytes`, so `std.bytes` has no public hook methods (issue #633). |
| B96 | Bounded integer adoption | The `Bounded[T, lo, hi]` type, literal checks, checked runtime construction and `from` for [proved ranges](design/language/03-types/bounded.md#proved-ranges) (any argument whose [interval](design/language/03-types/intervals.md) lies in the bounds; issues #937 and #952) are [delivered](completed-work/language-and-tooling.md#b83-value-parameters-and-b96-bounded-integers). [Range loop counters and dominating comparisons](design/language/03-types/intervals.md#comparisons) are delivered (issue #970). [Native integer arguments and direct extraction](completed-work/performance.md#bounded-integer-arguments-issue-972) remove accessor spills (issue #972); the [bounded spectral-norm benchmark](completed-work/performance.md#bounded-spectral-norm-benchmark-issue-972) adopts the published latch scheduling and removes `unchecked:` (issue #972), meeting the individual-loop gate (15/15 instructions). The [SSE2 recurrence rewrite](completed-work/performance.md#mandelbrot-scalar-copy-investigation-issue-978) removes all three excess copies in the unchanged escape loop (20→16 total instructions, issue #978). Remaining: further interval sources only when each is one exception-free rule (`min`/`max`, `enumerate` indexes, narrowing after a `while` loop and in `match` arms are candidates); adopt it for `std.http.Limits.max_line`/`max_head` (`>= 2`) and fixed std ceilings. Existing ceiling metadata (issue #686) still checks static std inputs; dynamic values still trap under those APIs. |

B85's [general stage controller](proposals/multicore-actors/evidence.md#general-stage-controller) supports stop delivery, timer growth, paused heap observations and stage-wide statistics. Repeat the [4 KiB native AArch64 qualification](proposals/multicore-actors/qualification.md#guarded-stacks-and-host-signals-on-pinned-workers) on 16 KiB and 64 KiB kernels, including pinned stack guards and host signals.

B85's [fixed-route HTTPS diagnostic](design/stdlib/actor-http-fixed-routes.md) covers x86-64 worker placement and elapsed time for identical route counts. [Resident parallel actor state](design/stdlib/actor-http-fixed-routes.md#resident-actor-state) removes per-turn node relocation on the pinned workers. The [native AArch64 resident-state comparison](design/stdlib/actor-http-fixed-routes.md#resident-actor-state-on-native-aarch64) covers one and two workers. Repeat at four with dedicated client capacity. B85's [plain HTTP worker measurements](design/stdlib/actor-http-worker-scaling.md) cover eight persistent clients mixing fast and CPU-heavy requests. The [one- and four-worker pressure runs](design/stdlib/actor-http-resource-pressure.md) cover slow peers, faults and saturation. Extend the [bounded TLS event-handler runs](design/stdlib/actor-http-resource-pressure.md#verified-tls-with-a-blocked-upstream) to deployment traffic and longer TLS runs. Include the [home-local checkpoint queue](design/stdlib/actor-http-home-residency.md#home-local-checkpoint-queues) in those comparisons across worker counts and traffic mixes.

Measure [inline checkpoint charging](design/stdlib/actor-http-fixed-routes.md#inline-checkpoint-charging) on native AArch64. Fixed-size [direct HTTP response production](design/stdlib/actor-http-server.md#produce-a-fixed-length-body-in-the-queue) is delivered (issue #1079). The [demand-sized transport results](design/stdlib/actor-http-tls-comparison.md#demand-sized-actor-output) record the remaining gap to ordinary HTTPS.

The consistency milestones B88, B89, B91 and B93 are recorded in
[completed work](completed-work/language-and-tooling.md#six-rules-for-a-consistent-core).

### Safety boundaries

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B98 | Stronger native trust and recovery boundaries | Assess and prototype the [safety-boundary proposal](proposals/trusted-safety-boundaries.md): explicit trusted modules and unchecked exports; checked foreign owners and owner-bound borrows; actor abandonment certification and conservative native callback crossings; transitive trust reports/admission policy; uniform callback safety guarantees. Proposed, not implemented or scheduled. Prefer confinement and recovery certification as initial decisions; exact syntax and compatibility remain open. Related B17 package policy, B22 effects, and B85 actor isolation. |
| B99 | Trusted inline assembly | Unscheduled [proposal](proposals/inline-assembly.md). Prototype fixed-register scalar operands on x86-64 only when a concrete use case needs placement inside the caller and a typed intrinsic is a poor fit. Compare with existing C ABI calls and qualify allocation, effect checking and emission before adoption. Related B98. |

### Units of measure

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B97 | Units plot axis labels | `std.plot` axis labels from quantity units. Deferred; design open, including choosing a display unit that matches the values' scale (`km` rather than `m` for long distances). Candidate design: [plot axis labels](proposals/units-of-measure.md#plot-axis-labels). Compiler dimensions, Quantity operations, formatting, constants, scoped diagnostics, native erasure, [`std.units`](design/stdlib/units.md) with zero-copy `wrap_list`/`strip_list`, the [`std.units.catalogue`](design/stdlib/units-catalogue.md) of SP 811 units, and shared bodies for instances that differ only in dimension are [delivered](completed-work/language-and-tooling.md#b97-compile-time-dimensions). Design: [units of measure proposal](proposals/units-of-measure.md). A `Positive[f64]` float domain is a separate follow-up. |

### Runtime-independent protocol support

| ID | Remaining work | Scope / dependency |
| --- | --- | --- |
| B94 | Sans-I/O networking protocols | Agreed [codec/session/driver direction](proposals/sans-io-protocols.md), not implemented as a general convention. Validate with WebSocket: extract bounded framing/session/handshake logic; migrate the existing blocking/WSS driver without silent behavior changes; add the B85 actor driver with explicit upgrade ownership, entropy supply, timers, backpressure and shutdown. Follow the [session contract](proposals/sans-io-protocols/contract.md) and [acceptance gates](proposals/sans-io-protocols/websocket.md); retain existing regressions and add deterministic/fuzz, real TCP/TLS and actor resource/fairness evidence. No universal protocol interface, new scheduler or wholesale HTTP rewrite. Broader protocols require separate scope under B38. |

### Standard library follow-ups

Only outstanding extensions are listed here. Initial delivery records, issue/PR
references and reference links live in [Completed library work](completed-work/libraries.md).
B IDs keep their original scope; a closed initial issue does not approve a
follow-up. All candidates still require scope and acceptance checks.

| ID | Area | Remaining candidates |
| --- | --- | --- |
| B38 | Additional breadth | The [experimental GPUI slice](completed-work/libraries.md#experimental-gpui-host-binding) delivers one Linux x86-64 X11 window, bounded layout/text/clicks and Plenty state. The [source-built std GUI counters](completed-work/libraries.md#source-built-gui-packages) select iced or egui per executable. The [iced](design/stdlib/gui-iced-widgets.md) and [egui](design/stdlib/gui-egui-widgets.md) widget examples cover the current interfaces. Capturing GUI callback environments remains outside the [delivered command pickers](tutorial/special-purpose/gui-counters.md#filtering-commands-as-you-type). Track remaining widgets against the pinned [egui](https://docs.rs/egui/0.37.0/egui/widgets/index.html) and [iced](https://docs.rs/iced/0.14.0/iced/widget/index.html) catalogs. Group egui parsing, formatting, and image helpers with their owning widgets. The pinned widget catalogs now have illustrated bindings. Each delivered widget needs a nested page and a linked example; feature-gated rendering and data-bearing messages require explicit contracts. Broader input/accessibility/platform contracts and binary redistribution notices remain unqualified; require separate scope before expansion. XML namespace URI resolution and tree/query APIs; recursive filesystem watches/automatic reconciliation; accurate summation/norms, float decomposition/adjacent values and special functions (the [numerics core proposal](proposals/numerics.md) schedules summation, norms and special functions in its first milestone, with optimization, integration, ODEs, interpolation and FFT under `std.numeric`; it replaces issues #492 and #493); constant function calls and `bytes` concatenation. Linalg conditioning, least squares and sparse storage need separate scope. Image: GIF/LZW/frames, baseline/progressive JPEG/encoding and WebP/VP8/VP8L/RIFF, then 16-bit buffers, streaming decode, metadata, resampling filters and the measured 2–6× Pillow speed gap; implement in Plenty under the same `Limits`. Broader statistics need numerical contracts; sketches need mergeable quantiles/frequent items, stronger tail accuracy and workload-led xor/fuse tuning. System: general cgroup accounting beyond the [delivered CPU-availability estimate](completed-work/libraries.md#b38-library-breadth) (issue #716), CPU utilization sampling and filesystem free space; the [coverage/backend assessment](design/stdlib/system-backends.md) records portability and allocation boundaries. |
| B39 | Bytes | Allocation-free text byte views and direct view-to-`Bytes` copying are [delivered](completed-work/language-and-tooling.md#b12-io-and-iteration). Stored views (B11); OS strings in `std.path`, `std.env`, `std.process` and `std.cli` are `list[u8]`. Text APIs accepting `&strview` are B12. [Binary string operations](design/stdlib/bytes-stringlike.md) deliver ASCII search, classification, case conversion, stripping, splitting, replacement and list-based joining over byte views; list-view search, copying, reversal, in-place sorting and optional borrowed lookup are [delivered](completed-work/language-and-tooling.md#b12-io-and-iteration) (issues #866, #886 and #890). [Dataframe byte-view inputs delivered](completed-work/libraries.md#dataframe-byte-view-inputs-issue-657). |
| B40 | Binary streams | Unscheduled nonblocking descriptors, vectored I/O, peeking and erased streams. Typed open modes, an enum replacing `str` modes in builtin `open`, `std.io.open_file` and `open_path` together; literal and constant `str` modes are already checked at compile time for all three (issue #807). |
| B41 | Error context | OS descriptions inside `describe`/`format` of builtin `IoError` causes (B14/B71); [native code descriptions delivered](completed-work/libraries.md#native-error-descriptions-issue-907) as `native_message`. [Bounded JSON/TOML diagnostics delivered](completed-work/libraries.md#serialization-diagnostics-issue-783). |
| B43 | Processes | Native process-readiness wakeups for deadline waits, child-to-child redirection, arbitrary descriptor remapping, dropped-child reaping policy. [Explicit child-file inheritance delivered](completed-work/libraries.md#explicit-child-file-inheritance) (issue #777). [Isolated process groups and sessions delivered](completed-work/libraries.md#b43-process-groups-and-sessions) (issue #776). [Polling deadline/cancellation waits delivered](completed-work.md#typed-time-and-cancellable-waits). |
| B46 | Logs | JSON-lines sink, sampling/rate limits, per-module thresholds and span context. |
| B47 | Text/Unicode | Grapheme-aware text wrapping and broader classification; keep the external `unicode_text` package's Unicode version aligned with `std.unicode`. [Delivered paragraph tools](design/stdlib/text-wrapping.md). |
| B48 | Regex | Broader DFA/one-pass coverage (Unicode and assertions); full Unicode case folding, script and general-category properties. [Bounded ASCII accelerators](completed-work/libraries.md#b48-regex-acceleration) (issue #742) and [direct literal and delimiter matches](completed-work/performance.md#direct-regex-span-searches-issue-1017) (issue #1017) delivered. |
| B49 | Collections/iterators | `in` on user and std containers; a separate container-to-iterator factory protocol and relaxed shared iterator-item lifetimes need concrete use cases. [Streaming user iterators](completed-work/language-and-tooling.md#user-iterators-issue-945-step-3) are delivered (issue #945 step 3). [Strict borrowed-item chains](completed-work/language-and-tooling.md#borrowed-user-iterator-chains-issue-981) preserve per-poll receiver lifetimes (issue #981). `len()` method dispatch delivered ([record](completed-work/language-and-tooling.md#b49-length-method-dispatch), issue #623), Python `__len__`/`__contains__` names remain reserved (issue #645); [frequency counters](completed-work/libraries.md#frequency-counters) and [fixed-size heap operations](completed-work/libraries.md#fixed-size-heap-operations) are delivered. Further collections need use cases. |
| B50 | Random/secrets | Jump/split streams, distributions/float ranges, weighted choice/element sampling, scratch-free secret integers and a zero-on-drop buffer. |
| B51 | JSON | Bulk scans outside string runs and JSON Lines. [Bounded pretty output delivered](completed-work/libraries.md#bounded-json-pretty-output-issue-782). [Typed derived codecs (B77) delivered](completed-work/language-and-tooling.md#b77-derived-serialization-issue-781). |
| B52 | TOML | Independent conformance checks (`toml-test`/reference crate); evaluate TOML 1.1. |
| B53 | CSV | Lenient parsing/recovery, header mapping/typed columns, non-UTF-8 encodings, multibyte delimiters and throughput benchmarks. |
| B54 | Encodings | Bulk native codec/packing throughput, streaming codecs and varints. [IEEE float packing delivered](completed-work/libraries.md) (issue #656). |
| B55 | Filesystem | [Advisory locking and explicit child-file inheritance delivered](completed-work/libraries.md#explicit-child-file-inheritance) (issues #774/#777); [rooted recursive creation delivered](design/stdlib/fs/helpers.md#creating-a-directory-tree) (issue #906), with separate [ordinary-path creation](design/stdlib/fs/creation.md). Passwd fallback, `XDG_RUNTIME_DIR` and `XDG_*_DIRS` search lists. |
| B56 | Concurrency primitives | [Nonblocking `lock_now()`](completed-work/libraries.md#nonblocking-mutex-lock-issue-791-part-1) and [condition waits with `lock_when`](completed-work/libraries.md#mutex-condition-waits-issue-791-part-2) delivered (issue #791). Deadline and cancellable waits for the lock itself (`lock_before`) are deferred. Rwlocks and semaphores only with a concrete use case. |
| B60 | URLs | Relative resolution, normalization/equivalence, IDNA and form encoding. |
| B63 | HTTP client | WebSocket `permessage-deflate` and proxy tunnels; cookie jars/content decoding were declined, not scheduled. |
| B64 | HTTP server | [Typed fallback/method policy and opt-in slash redirects delivered](completed-work/libraries.md#http-routing-policies) (issue #784); [automatic response dates delivered](completed-work/libraries.md#http-response-dates-issue-786); [bounded malformed-capture rendering delivered](completed-work/libraries.md#http-malformed-capture-responses-issue-787). SSE client reader; waking SSE streams from channel messages rather than polling. |
| B65 | HTTP helpers | Static-file `Range` requests and directory indexes. |
| B66 | HTTP qualification | Generated route dispatch without user `match` waits on enum methods or existential protocol values; preserve existing qualification suites and [proxy fixture ownership](design/stdlib/http-qualification.md#reverse-proxies) (issue #719; [delivered scope](completed-work/libraries.md#b39b70-initial-delivery-slices)). |
| B67 | Crypto | P-384/JWT ES384 and SHA-384 HMAC/JWT HS384; password KDFs need separate use-case/API review. |
| B68 | Compression | Gzip header access, zstd and trailing-zero tolerance; archives remain B69. |
| B69 | Archives | [PAX decimal range correction](completed-work/libraries.md#b38-library-breadth) delivered (issue #705). Remaining: policy-controlled link creation, mode/time restoration and streaming ZIP writes with data descriptors. |
| B70 | SQLite | Runtime allocator integration for accounting/failure injection, user-defined functions and backup API. |
| B78 | Diffs | Line-first pass for char/word diffs and diffs in `std.test` failures (B57). Performance baselines belong to B19. |
| B79 | Markdown | GFM tables, strikethrough/task lists and parser throughput beyond the recorded ~1 MB/s. |
| B82 | Graphs | Weak components, Prim/Floyd–Warshall, flow/matching, compaction, non-`f64` weights and `()` type arguments. |
| B100 | [Bigint arithmetic and radix conversion performance](backlog/bigint-performance.md) | Deferred after issue #987. Revisit decimal rendering or unequal multiplication below 256 limbs when a workload warrants it. The linked page records the Malachite timings, experiments and acceptance checks. |

## Reconciled completed work

The delivery records and retired entries moved to [Completed work](completed-work.md).
This heading remains as a link destination; completed-only B IDs no longer
appear as work to select here.

## Keeping this list useful

- Add, prioritize or split future work here. Keep IDs stable and link design
  detail rather than copying queues into proposals, tutorials or reference pages.
- Settle a candidate's scope and acceptance checks before implementation. Table
  order does not approve APIs or require every extension.
- Before syntax/builtins, state the user problem, why ordinary library code is
  insufficient, and ownership, allocation, compilation and teaching costs.
- On completion, move the delivered scope to [Completed work](completed-work.md),
  update reference/status/runnable lessons, and leave only genuine outstanding
  extensions here with a link to their delivery record. Do not mark an entire
  mixed item done because its initial slice shipped.
- Issues, claims and review state stay in `issues.db`; reference pages describe
  implemented behavior. Use the [development workflow](development/workflow.md)
  for ongoing testing, documentation and performance practices.
- Historical proposals may contain old syntax/dependencies; introductory notices
  must say so. Future priorities belong here, not on completed-work pages.

A JIT and an interpreter remain out of scope, not waiting at the bottom of this
backlog. Async/await remains unadopted and unscheduled under B22's investigation gates.

## B13 — explicit allocator implementation sequence

The [retained system/arena experiment](completed-work/language-and-tooling.md#b13-explicit-allocator-experiments)
is delivered as a separate experiment. Public [`std.alloc`](design/stdlib/alloc.md)
now includes system and compiled custom-provider handles, validated layouts,
safe byte blocks, selected boxes and lists (including generator collection),
[selected dictionary and set constructors](completed-work/language-and-tooling.md#public-selected-dictionaries-and-sets),
[set algebra on sets and dictionary key views](completed-work/language-and-tooling.md#public-selected-set-algebra),
[explicit copies](completed-work/language-and-tooling.md#public-selected-copy),
[key-view conversion](completed-work/language-and-tooling.md#public-selected-key-view-conversion),
[owning list slices](completed-work/language-and-tooling.md#public-selected-list-slices),
[view-to-list copies](completed-work/language-and-tooling.md#public-selected-view-to-list-copies),
[columnar list slices](completed-work/language-and-tooling.md#public-selected-columnar-list-slices),
[packed byte slices](completed-work/language-and-tooling.md#public-selected-packed-byte-slices) and
[text slices](completed-work/language-and-tooling.md#public-selected-text-slices) with an output allocator.
The [design record](proposals/allocator-experiments.md) preserves the direction
and experimental evidence. The bounded stage-1 ownership gate delivered safe
external block providers, a generic owned collection, typed relocation, returned
inputs on failed growth and exactly-once cleanup. Its static provider parameter
and private slot ABI remain experimental, not builtin representations.

The [submitting-worker callback check](completed-work/language-and-tooling.md#submitter-checks-allocator-callbacks) covers provider waits (#1014).

Implement the remaining work in staged PRs:

3. **Complete the migration.** Migrate remaining independent collection results,
   other string operations beyond [line splitting](completed-work/language-and-tooling.md#selected-line-splitting), [whitespace](completed-work/language-and-tooling.md#selected-whitespace-split) and [explicit-separator splitting](completed-work/language-and-tooling.md#selected-explicit-separator-split), [case conversion](completed-work/language-and-tooling.md#selected-unicode-case-conversion), [exact affix removal](completed-work/language-and-tooling.md#selected-exact-affix-removal), [whitespace trimming](completed-work/language-and-tooling.md#selected-whitespace-trimming), [literal replacement](completed-work/language-and-tooling.md#selected-literal-text-replacement), [repetition](completed-work/language-and-tooling.md#selected-text-repetition), slicing, concatenation and the delivered [borrowed](completed-work/language-and-tooling.md#selected-borrowed-text-join) and [streaming](completed-work/language-and-tooling.md#selected-streaming-text-join) joins, formatting beyond [plain text quoting](design/stdlib/alloc.md#quote-plain-text), other scratch buffers
   and allocating std APIs. Extend the [allocation-site inventory](design/toolchain/02-architecture/allocation-sites.md)
   beyond the audited copy, key-view result, slice and [plain quoted-text formatting](design/toolchain/02-architecture/allocation-sites.md#formatting-quoted-text-from-strrepr) paths. Verify routing, ownership and failure behavior
   for each migrated operation. Update syntax, reference, tutorial and runnable
   examples together; package APIs must accept caller-provided allocators.
4. **Audit storage policies, not the absence of shorthand.** Every allocating
   operation must document where its storage comes from. Provide a selectable
   path wherever callers need control. Test that ordinary independent results
   use the system policy, selected results and their scratch use the requested
   provider without fallback, and owners grow and release through their retained
   provider. Both interfaces keep allocation failure explicit.

### B13 coverage checklist

Use the [allocation-site inventory](design/toolchain/02-architecture/allocation-sites.md)
for verified paths. This is a family checklist, not a count of unaudited methods.

Use [Choose storage for a task](design/stdlib/alloc.md#choose-storage-for-a-task) to distinguish owner growth from new results and scratch before proposing another API.

| Order | Family | What remains to check or implement |
| --- | --- | --- |
| 1 | Collected formatting | [Selected collector buffers and finalization](design/stdlib/fmt.md#select-storage-for-collected-text) are delivered. [Field audit](design/toolchain/02-architecture/allocation-sites.md#who-pays-for-an-f-string-field): plain integers stream, and padded quoted text uses the existing formatter. [Padded top-level hooks](completed-work/language-and-tooling.md#selected-scratch-for-padded-user-hooks) have a selected single-invocation path. [Structural fields, including nested debug hooks](design/stdlib/fmt.md#select-structural-field-scratch), support explicit scratch. Other temporary spellings (for example, a plain integer with `!a`) remain outside this path. |
| 2 | Packed bytes and text conversions | Use selected slicing for byte copies, including a text view’s UTF-8 bytes. [ASCII case and strip copies](design/stdlib/alloc.md#change-ascii-case-or-strip-byte-edges) and [byte splitting](design/stdlib/alloc.md#split-byte-views-into-fields) are delivered. [Byte replacement](design/stdlib/alloc.md#replace-bytes-in-a-frame) and [joining](design/stdlib/alloc.md#join-byte-fields) are delivered. Strict UTF-8 decoding of borrowed byte ranges now uses the selected text finisher. Lossy decoding of a borrowed range writes directly to inline or selected text without scratch. |
| 3 | Other builtin results and temporary storage | [List ordering audit](design/toolchain/02-architecture/allocation-sites.md#list-ordering-result-versus-workspace): selected copy plus natural sort already covers independent output. `workspace.sort_stable_by_key` now selects scratch for lists and exclusive views. Checked codecs distinguish selected row-list growth from reordering ([issue #1032 and cleanup evidence](completed-work/language-and-tooling.md#sqlite-row-reservation-before-decoding)). Consuming list extension and range transfer are [audited](design/toolchain/02-architecture/allocation-sites.md#consuming-a-list-destination-growth-versus-new-storage); both can use existing selected list storage. Owned dictionary iteration transfers keys into selected lists; `out.into_values(d)` transfers values directly. Audit remaining collection constructors, transforms and text-producing methods. Distinguish independent output from borrowing, sharing and growth of an existing owner. Inspect temporary work even when the result is inline or written in place. |
| 4 | Library and package boundaries | [Base64 and Base64url audit](design/toolchain/02-architecture/allocation-sites.md#base64-packed-result-or-text-staging): standard padded encoding now appends directly to a reusable buffer. Standard padded decoding now appends in place, validating before growth or restoring length on late rejection. Reassess URL and owned text workflows separately; a selected copy or text finish alone cannot remove staging. [JSON tree writing](design/toolchain/02-architecture/allocation-sites.md#json-tree-output-encoder-storage-versus-writer-storage) has independent encoder buffers; the encoder escape set and decoder plain-byte set no longer allocate. Selecting storage for pending output or the nesting stack remains separate. [Bounded and buffered delimiter reads into existing storage](design/toolchain/02-architecture/allocation-sites.md#bounded-reads-into-existing-storage) are covered. [JSON decoder refill](design/toolchain/02-architecture/allocation-sites.md#json-reader-refill) is covered. [Streaming gzip reads and writer growth refusal during finish](design/toolchain/02-architecture/allocation-sites.md#streaming-gzip-into-an-existing-buffer) are covered. [SQLite BLOB result copies](design/toolchain/02-architecture/allocation-sites.md#sqlite-blob-result-copies) are covered. Continue auditing the public APIs in the [module table](design/stdlib/index.md#modules), including encoding, parsing, serialization, file/stream I/O and native wrappers. Record which outputs and temporaries the caller can control, which belong to a writer or callback, and which belong to a foreign library. An output parameter alone is not evidence about internal allocations. |
| 5 | Reconcile and close | Cross-check the public inventory against compiler-generated operations, runtime allocation sites and transitive helpers. For every allocating path, record ordinary policy and evidence for selection or the reason it does not need selection. Exercise refusal without fallback, cleanup, growth and release. Unclassified paths keep B13 open. |

Ordinary system allocation and explicit selection are both permanent choices.
There is no ambient allocator, and neither input chooses the allocator for an
independent result. Callers can also obtain the system allocator explicitly. This is a language/API contract,
not a security boundary preventing foreign or third-party code from obtaining
its own allocator.

Scoped/resettable arenas remain a separate lifetime contract. Basic cross-thread
allocator safety is now part of builtin integration, not a deferred promise:
otherwise erased providers would bypass builtin owners' existing worker checks.
Thread-confined providers remain supported by the experimental generic owner.

## B18 — macOS and Windows implementation sequence

[Windows trap diagnostic tests](completed-work/language-and-tooling.md#windows-trap-diagnostics) accept mixed line endings (issue #1089).

The [portability design](proposals/cross-platform.md) records rationale and
[toolchain evidence](proposals/cross-platform/experiments.md); this section owns
the work sequence. Target ARM64 macOS and x86-64 Windows, preserving both Linux
architectures. Use isolated child worktrees based on the portability branch,
with component ownership agreed before concurrent edits. No local Mac/Windows
machine is assumed; provision CI execution before treating either port as tested.

| Work package | Dependency / owned components | Completion evidence |
| --- | --- | --- |
| B18.1 — backend and toolchain decisions | Standalone probes; pinned Cranelift, Zig/cargo-zigbuild, C/Rust adapters; compare Windows MSVC and GNU | Real Mach-O/COFF output and native CI execution of mixed ABI/Tail/large-frame fixtures; record SDK/CRT/deployment choice and unwind strategy. [Signal restart qualification](completed-work/performance.md#b19-traps-and-arithmetic-lowering) no longer assumes sleep-based reader scheduling (issue #689). Cross-link success alone is insufficient. |
| B18.2 — target and host separation | B18.1 findings; `toolchain`, frontend facts, cache/runtime identity | One target description, explicit build-host/compiler-host/output-target identities; incompatible combinations rejected; existing Linux suites pass. |
| B18.3 — object and linking interfaces | B18.2; object metadata/exports/source/trap/coverage records, drivers/distribution | ELF implementation preserved; Mach-O/COFF metadata, retention, exports and relocation round trips pass; no GNU options leak into other drivers. |
| B18.4 — dependency and runtime builds | B18.1–2; `build.rs`, native sources, test hooks, engine helper | Both runtime modes and native dependencies match target; Cargo and embedded builds agree; choose direct-build versus orchestrated Cargo using a measured prototype; no recursive Cargo lock contention. |
| B18.5 — runtime core | B18.3–4; memory, errors, entropy, threads, mutex/parking, signals/exceptions, actor recovery | Minimal native Plenty program, C callbacks, fallible allocation, secure randomness, stack protection and recovery tests pass on each OS; no success stubs or hidden allocation regressions. |
| B18.6 — OS contracts and services | Design decisions begin alongside B18.1; implementations depend on B18.5; paths/resources/files/process/readiness/watch | Lossless names, full process status, rooted filesystem security and resource-aware cancellation tests; explicit watch/shutdown capabilities; separate compatible portable contracts from Linux-only APIs. |
| B18.7 — library parity | B18.6; networking/DNS/TLS/HTTP, SQLite/KV, crypto/compression, dataframe/linalg | Real native execution, including both optional engines and CPU fallbacks; count skipped/early-return opt-ins separately; publish exact capability gaps before any preview. |
| B18.8 — developer workflows | B18.3–6; package CLI/cache/LSP/fuzz/export tools and tests | Extracted installation handles spaces/Unicode, literal arguments, replacement races, diagnostics and library hosts; explicitly report unqualified fuzz/sanitizer paths. |
| B18.9 — release admission | B18.7–8; native CI, packaging, notices, minimum-version audits, signing policy | Offline clean-machine compilation with documented prerequisites; tested target/engine artifacts, baseline OS/SDK/CRT evidence and signing/unsigned-preview policy. Preserve Linux ARM's outstanding hardware/release gates. Experimental macOS ARM64 (`.tar.gz`, macOS 11+) and Windows x86-64 (`.zip`, Windows 10+, dynamic MSVC CRT) archives include their dataframe engines and notices, with native unit tests, executable/library audits and clean-runner Parquet/application-relocation smoke tests. macOS uses ad-hoc signatures without notarization; Windows remains unsigned. Native execution evidence still depends on CI, including qualification after the [engine version-lookup fix](completed-work/language-and-tooling.md#b17-tooling-and-packaging) (issue #687) and [unused native-wrapper and executable-helper pruning](design/toolchain/02-architecture/emission.md) (issues #688 and #690) and [native distribution executable suffixes](completed-work/language-and-tooling.md#b17-tooling-and-packaging) (issue #697). Remaining: library-parity smoke tests (B18.7), project workflows (B18.8), signing/notarization. |

Current evidence: the [native CI smoke suite](proposals/cross-platform/experiments.md#native-cranelift-ci-smoke-tests)
passes on macOS ARM64, Windows x86-64 MSVC and Linux x86-64. The first B18.2 increment centralizes
target facts and compiler-host/runtime validation; it does not implement new
object formats or OS services. This is a partial
B18.1 gate: large frames, unwind, Rust boundaries and runtime dependencies still
need qualification. Both new OS targets are experimental; neither is release-qualified. The shared Apple archive-command
fix addresses issue #600; native build-tool tests run before the OS port build
and on both Linux architectures. The first B18.5 increment separates native
mutex waiting and thread handles, hides cancellation wake storage, and adds
Darwin signal-context and stack-handler support. Standalone native synchronization
tests run before the complete compiler build. Windows exception dispatch and per-thread stack guarantees are implemented with
standalone subprocess tests that pass on the native Windows runner. Native OS
entropy fixes dictionary initialization on non-Linux hosts (issue #604); Windows
no-replace bundle publication and portable graph fixtures address issues #605
and #606. The initial B18.3 increment enables experimental Mach-O/COFF
application output, native C conventions and linker syntax, with framed Mach-O
interface metadata. Native qualification now passes full compiler/runtime builds,
unit tests, platform-boundary checks and generated-program callback/result probes
on macOS ARM64 and Windows x86-64. Linux x86-64 and ARM64 CI also passes all
integration shards, both optional engines and Docker proxy tests. Full new-OS
standard-library parity and release admission remain gates; these results do not
complete B18.5–9.

B18.1 and B18.6 design research can run together; B18.3 and B18.4 can proceed in
separate worktrees after the common description settles. Keep independent OS
implementations separate after their contracts are agreed. A failing native
probe changes the design before target admission. User-facing cross-compilation,
Intel macOS and Windows ARM64 remain separate decisions, not implied outcomes.
