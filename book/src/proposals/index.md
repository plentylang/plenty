# Proposals

Proposals record design rationale and rejected alternatives. The
[reference](../design/index.md) defines current behavior; the
[backlog](../backlog.md) tracks future work. If a proposal disagrees with the
reference, follow the reference.

The implemented [multiple-version dependency design](https://github.com/plentylang/completed-proposals/blob/main/multiversion-dependencies.md)
covers independent transitive upgrades and explicit shared-resource restrictions;
the [package reference](../design/toolchain/01-building/packages.md#dependencies)
defines its current contract.

## Status

Each main proposal opens with a status note linking to the governing reference,
identifying differences in what shipped, and naming remaining backlog items.
Companion pages identify their parent and whether their examples are hypothetical.

| Status | Meaning |
| --- | --- |
| Implemented | The design shipped. The page keeps the rationale. |
| Partly implemented | Some of it shipped. The block says which parts. |
| Not implemented | Nothing shipped. The page is the design record for future work. |
| Investigation complete | An assessment reached a decision; it does not imply feature implementation. |
| Rejected | A decision closed the proposal without further implementation planned; its design and evidence remain historical. |

Proposal text retains its original wording: it may describe shipped features as
future work or show syntax that never shipped. Proposal code is not compiled by
the test suite.

When a change implements or alters a design, update its status note. When the
agreed scope ships or an investigation concludes, including an explicit rejection,
publish the proposal and its companion pages in the
[completed proposals archive](https://github.com/plentylang/completed-proposals).
Add them to the archive index and verify the published files before removing
them from the book. Update incoming links and redirect the old book URLs.
Partly implemented and unimplemented proposals stay here while work continues.

The status scan used reference, implementation, and regression coverage at
local `main` commit `74fa81d8` on 2026-10-20; it did not rerun every feature
test. Later reviews reconciled HTTP acceptance, error composition, and anonymous
sums at `4e40c4fc` on 2026-10-23, and entry points, modules, executable
lessons, and the next language phase at `161e1c63` on 2026-10-24.

## Find a design by topic

| Topic | Start here | Related decisions |
| --- | --- | --- |
| Rust compiler architecture and performance | [Compiler boundaries](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring.md) | [Diagnostics](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/diagnostics.md), [frontend/session state](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/frontend-and-sessions.md), [identity and facts](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/performance.md), [module replay](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/module-results.md) |
| Runtime-independent networking protocols | [Codec, session and driver architecture](sans-io-protocols.md) | [Session contract](sans-io-protocols/contract.md), [runtime integration](sans-io-protocols/drivers.md), [WebSocket acceptance](sans-io-protocols/websocket.md) |
| Executable scripts and embedded metadata | [Single-file scripts](https://github.com/plentylang/completed-proposals/blob/main/single-file-scripts.md) | [Modules and entry points](https://github.com/plentylang/completed-proposals/blob/main/entrypoints-modules-and-tutorials.md), [current packages](../design/toolchain/01-building/packages.md) |
| Source formatting and editor integration | [`plenty fmt`](plenty-fmt.md) | [Implementation and validation](plenty-fmt/implementation.md), [current language server](../design/toolchain/01-building/language-server.md) |
| Mixed-edition packages and language evolution | [Package language editions](language-editions.md) | [Current packages](../design/toolchain/01-building/packages.md), [script metadata](https://github.com/plentylang/completed-proposals/blob/main/single-file-scripts.md) |
| Protocol bodies, defaults, `final`, and private hooks | [Protocol method bodies](protocol-method-bodies.md) | [Agreed rules](protocol-method-bodies/final-and-visibility.md), [short programs](protocol-method-bodies/examples.md), [existing wrappers and capabilities](https://github.com/plentylang/completed-proposals/blob/main/library-owned-operations.md) |
| Heterogeneous protocol objects | [Boxed protocols](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols.md) | [Explicit ownership and method contract](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols/contract.md), [implementation design](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols/implementation.md), [research evidence](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols/evidence.md) |
| Error composition | [Composition overview](https://github.com/plentylang/completed-proposals/blob/main/error-composition.md) | [Anonymous sums and the `Failure` policy](https://github.com/plentylang/completed-proposals/blob/main/error-sets.md), [completed reporting](https://github.com/plentylang/completed-proposals/blob/main/error-formatting.md), [typed-stream evidence](https://github.com/plentylang/completed-proposals/blob/main/error-composition/streams-and-evidence.md) |
| Classes carrying borrowed data | [View classes with one borrowed origin](https://github.com/plentylang/completed-proposals/blob/main/view-classes.md) | [Ownership contract](https://github.com/plentylang/completed-proposals/blob/main/view-classes/contract.md), [qualification gates](https://github.com/plentylang/completed-proposals/blob/main/view-classes/implementation.md), [returned builtin views](../design/language/05-ownership/04-returned-references.md#returning-views) |
| Borrowed text and substrings | [One borrowed text type](unified-borrowed-text.md) | [Representation and migration](unified-borrowed-text/representation.md), [evidence and naming](unified-borrowed-text/evidence.md), [current text contract](../design/facilities/01-builtins/text.md) |
| Bounds checks removed by types | [Value-dependent types for check elimination](value-dependent-types.md) | [`Bounded`](../design/language/03-types/bounded.md), [value generics](value-generics.md), [unchecked blocks](../design/language/03-types/numbers.md#unchecked-blocks) |
| Compile-time sizes and fixed inline arrays | [Value generic parameters](value-generics.md) | [Fixed capacity and inline storage](memory-parallelism-and-simd.md#fixed-capacity-and-inline-storage), [portable `std.simd` API](std-simd/api.md) |
| Capacity limits and backpressure | [Fixed-capacity collections](fixed-capacity.md) | [Custom allocator providers](../design/stdlib/alloc.md#custom-providers), [fixed inline arrays](../design/language/03-types/arrays.md) |
| Native trust and memory safety | [Stronger safety boundaries](trusted-safety-boundaries.md) | [Foreign ownership and trust](trusted-safety-boundaries/native.md), [actor recovery](trusted-safety-boundaries/recovery.md), [current unsafe boundary](../design/comparisons/rust.md#unsafe-code) |
| CPU instructions in compiled functions | [Trusted inline assembly](inline-assembly.md) | [Trusted declarations](../design/facilities/04-interop/trusted-declarations.md), [native emission](../design/toolchain/02-architecture/emission.md) |
| Native platforms and libraries | [Cross-platform assessment](cross-platform.md) | [FFI](ffi-and-dynamic-libraries.md), [export contracts](ffi-export-contracts.md), [GCC backend](codegen-gcc.md) |
| Allocation and parallel execution | [Explicit allocator experiments](allocator-experiments.md), [result storage across libraries](result-storage.md), [package-declared allocators](package-allocators.md), [memory, parallelism, and SIMD](memory-parallelism-and-simd.md) | [Allocation audit](https://github.com/plentylang/completed-proposals/blob/main/allocation-audit.md), [shipped concurrency](https://github.com/plentylang/completed-proposals/blob/main/native-concurrency.md) |
| Cooperative suspension and owned tasks | [Async/await exploration](async-await.md), [Go-style scoped tasks](stackful-tasks.md) | [Async ownership and cleanup](async-await/ownership.md), [async spike evidence](async-await/evidence.md), [stackful runtime choices](stackful-tasks/runtime.md), [stackful spike evidence](stackful-tasks/evidence.md), [linear execution responsibility](linear-integration.md) |
| Iteration and adapter chains | [Fluent iterator pipelines](https://github.com/plentylang/completed-proposals/blob/main/fluent-iterators.md) | [Shipped generators](https://github.com/plentylang/completed-proposals/blob/main/generators.md), [parallel execution](memory-parallelism-and-simd.md) |
| Declared geometric vectors (rejected) | [Declared vectors for related floating components](https://github.com/plentylang/completed-proposals/blob/main/declared-vectors.md) | [Numeric/layout contract](https://github.com/plentylang/completed-proposals/blob/main/declared-vectors/contract.md), [evidence gates](https://github.com/plentylang/completed-proposals/blob/main/declared-vectors/evidence.md), [inline arrays](value-generics.md) |
| Portable vector operations and automatic SIMD | [Portable `std.simd`](std-simd.md) | [API contract](std-simd/api.md), [pipeline recognition](std-simd/automatic.md), [backend evidence](std-simd/evidence.md) |
| Columnar record storage | [Columnar lists](columnar-list.md) | [Ownership and API](columnar-list/contract.md), [chunks and deletion](columnar-list/chunks.md), [layout evidence](columnar-list/evidence.md), [Plenty implementation spike](columnar-list/implementation-spike.md) |
| Analytical dataframes | [Polars embedding](https://github.com/plentylang/completed-proposals/blob/main/polars-dataframes.md) | [Native interface and measured costs](https://github.com/plentylang/completed-proposals/blob/main/polars-dataframes/evidence.md) |
| Plotting and data visualisation | [std.plot](std-plot.md) | [Examples beside ggplot2 and plotnine](std-plot/examples.md) |
| Scientific numerics: optimization, integration, ODEs, special functions | [Numerics core](numerics.md) | [API sketch](numerics/api.md), [crate evaluation](numerics/crates.md), [`std.linalg`](../design/stdlib/linalg.md), [`std.stat`](../design/stdlib/stat.md) |
| Physical units and dimensional analysis | [Units of measure](units-of-measure.md) | [precedents](units-of-measure/precedents.md), [spike evidence](units-of-measure/evidence.md), [domain types](https://github.com/plentylang/completed-proposals/blob/main/domain-types.md), [value generics](value-generics.md) |

Companion examples and evidence do not imply additional implementation commitments.

## Completed

See [Completed proposals](https://github.com/plentylang/completed-proposals/blob/main/index.md) for shipped designs and their
reference pages, concluded investigations, and rejected designs. Further
extensions remain tracked in the backlog; a rejected proposal does not imply
an implementation commitment.

Issue #945 step 2 delivers [single-origin view classes](../design/language/05-ownership/view-classes.md) under the [approved contract](https://github.com/plentylang/completed-proposals/blob/main/view-classes.md), including explicit one-parent initializers for multiple shared fields. Step 3 adds [streaming user iterators](../design/language/09-iteration/08-user-iterators.md) under the same strict receiver lifetime. Broader borrowing remains B11/B12/B49 work.

The 2026-11-08 classification review moved derived serialization (B77),
structural keys (B74), checked-default arithmetic (B14), and the Polars
foundation (B76), together with concluded arena, typestate and thread-local
reference-count investigations. It checked current reference and delivery
records and local merge metadata; it did not rerun their feature suites.

## Partly implemented

| Proposal | Shipped | Remaining |
| --- | --- | --- |
| [Value generic parameters](value-generics.md) | [Value parameters](../design/language/07-generics/values.md), [`Bounded`](../design/language/03-types/bounded.md), and [inline arrays](../design/language/03-types/arrays.md) | B83 per-instance assertions; B96 std adoption |
| [Recursive owned data](recursive-data.md) | [Recursive storage](../design/language/03-types/recursive-data.md) through `Box[T]` | B11, B33 |
| [Typed ranges, generic calls, and expression-local inference](typed-ranges-and-expression-inference.md) | [Typed ranges](../design/facilities/01-builtins/ranges.md), contextual literals, explicit type arguments | B12, B16, B32 |
| [C interop and dynamic libraries](ffi-and-dynamic-libraries.md) | [Imports, linking, exports, and resident loading](../design/facilities/04-interop/index.md) | B18, B27, B28 |
| [Generated library contracts and C headers](ffi-export-contracts.md) | [Exports](../design/facilities/04-interop/exports.md), [contracts](../design/facilities/04-interop/contracts.md) | B27, B28 |
| [Fallible memory, parallel execution, and SIMD](memory-parallelism-and-simd.md) | [Fallible allocation](../design/language/08-errors/02-allocation-and-traps.md), [concurrency](../design/facilities/03-concurrency/index.md), [initial SIMD](../completed-work/performance.md#b23-simd), [inline arrays](../design/language/03-types/arrays.md) | B13 allocator control; B23 SIMD extensions; B24 automatic parallelization |
| [Standard library scope](standard-library-scope.md) | [Embedded library](../design/stdlib/index.md), including data formats, TLS, HTTP, SQLite, signals and testing | Remaining B38–B70 scope |
| [Keyword arguments, defaults, and static unpacking](keyword-arguments-and-unpacking.md) | [Named calls and fresh defaults](https://github.com/plentylang/completed-proposals/blob/main/named-arguments-and-fresh-defaults.md) under the narrower design | B36: splats and signature markers remain separate candidates |
| [Units of measure](units-of-measure.md) | [Dimensions](../design/language/03-types/dimensions.md) and [`Quantity[T, D]`](../design/language/03-types/quantities.md), erased to their storage type (issue #701) | B97: plot axis labels; `std.units` and shared instance bodies shipped |
| [Returned enums that carry references](returned-reference-enums.md) | [Optional and fallible references](../design/language/05-ownership/05-optional-references.md), phase 1 (issue #520) | B11: mutable holders, parameters, borrowed pipelines and getters |
| [Portable `std.simd` and automatic pipeline SIMD](std-simd.md) | [Explicit SIMD](../design/stdlib/simd.md) with portable lanes and bounded native lowering | B23: broader API and automatic pipeline transformations |
| [Columnar lists](columnar-list.md) | [Primitive-field `clist`](../design/facilities/01-builtins/clists.md) with local scalar pipelines | B76: richer views, fields, chunks and interchange |
| [Timsort for stable, adaptive sorting](timsort.md) | [Stable key sorting](../design/facilities/01-builtins/lists.md) using merge sort (issue #806) | B37: adaptive merging and default-name migration remain proposals |
| [Actor budgets and retained stacks](actor-budget-scheduling.md) | Compiler checkpoints, per-handler contexts, and guarded actor stacks ([actors and stages](../design/stdlib/actor.md#actors-and-stages)) | B85: sustained load and AArch64 qualification; archive once closed |
| [Checking blocking operations in actor callbacks](actor-blocking-effects.md) | Compile-time checks for blocking waits in Plenty dependencies and foreign bindings ([blocking effects](../design/stdlib/actor.md#blocking-effects)) | B85, B22: archive once follow-up blocking-work offload settles |

## Not implemented

| Proposal | Backlog |
| --- | --- |
| [Stronger safety boundaries](trusted-safety-boundaries.md) — trusted modules, checked foreign owners, actor abandonment certification, transitive trust policy, and callback guarantees | B98; related B17, B22, B85 |
| [Trusted inline assembly](inline-assembly.md) — fixed-register x86-64 prototype with a native-code trust boundary | B99 |
| [One borrowed text type](unified-borrowed-text.md) — exploratory unification of `&str` and `&substr`; representation and generic-reference semantics remain adoption gates | B12; returned text relates to B11 |
| [Runtime-independent networking protocols](sans-io-protocols.md) — agreed codec/session/driver direction; complete shared WebSocket session and both drivers remain proposed | B94, B85 |
| [Model checking Plenty transition logic](transition-model-checking.md) — explore finite event orderings against shared application logic and replay counterexamples | B17 |
| [Multicore actors](multicore-actors.md) — proposed pinned workers, synchronous cross-worker delivery and supervision | B85 |
| [Blocking work for actors](actor-blocking-work.md) — bounded native workers, independent job ownership and event-based completion | B85 |
| [Async/await exploration](async-await.md) — owned movable frames, fallible admission and synchronous cancellation; isolated spike only | Unscheduled exploration; async implementation remains out of scope pending an adoption decision |
| [Cosmopolitan and Actually Portable Executables](cosmopolitan.md) — bounded compatibility experiment before any runtime/platform commitment | B18, B17 |
| [Package language editions](language-editions.md) — exploratory compatibility mechanism; no editions implemented | B17 |
| [Using Rust crates in Plenty](rust-crate-dependencies.md) — three prototypes favor generated C adapters over a Cargo/rustc graph; production integration remains | B17, related B20 |
| [Linear obligations](linear-obligations.md), including [aggregate and error rules](linear-obligations/values-and-errors.md) — opt-in non-abandonment | B72 (issue #149) |
| [Synchronous resolution scopes](linear-scope-resolution.md) — consuming scope policy; depends on linear obligations | B72 (issue #149) |
| [Linearity, typestate, and execution responsibility](linear-integration.md) — shared boundaries and deferred worker/async contracts | B72 (issue #149) |
| [GCC backend (`plenty_codegen_gcc`)](codegen-gcc.md) | B20 |
| [User-defined ordering](user-type-ordering.md) — one three-way `__cmp__` hook | B37 |
| [Go-style scoped tasks](stackful-tasks.md), with [runtime choices](stackful-tasks/runtime.md) and [native spike evidence](stackful-tasks/evidence.md) — exploratory fixed-stack alternative; no lightweight scheduler adopted | B22 investigation; implementation uncommitted |
| [Faster linking](faster-linking.md) — measured link costs; caching the executable, running the linker directly and reusing the extracted runtime archive; object-format changes do not pay | B19; related B17 |
| [Numerics core](numerics.md) — `std.numeric` in Plenty over `std.linalg`; a scoped SciPy subset in three milestones; `basin` and `numeris` not adopted | B38 (replaces issues #492, #493) |
| [Value-dependent types for check elimination](value-dependent-types.md) — `Index[v]` tied to an immutable view binding, after constant `Bounded` facts and a measurement gate; solver refinements and full dependent types rejected | B83 |

## Design assessments with remaining implementation

| Assessment | Decision / related backlog |
| --- | --- |
| [Native macOS, Windows, and AArch64 support](cross-platform.md) | Native ports need target-aware builds, ABI validation and OS/stdlib contracts before release packaging. B18, with B17/B12 dependencies. |
| [Protocol method bodies](protocol-method-bodies.md) | Core default/final dispatch and member-specific grants agreed; definition-time contract checking required. No automatic method injection. Not implemented or scheduled (B29). |
