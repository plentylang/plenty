# Proposals

Proposals record design rationale and rejected alternatives. The
[reference](../design/index.md) defines current behavior; the
[backlog](../backlog.md) tracks future work. If a proposal disagrees with the
reference, follow the reference.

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

## Find a design by topic

| Topic | Start here | Related decisions |
| --- | --- | --- |
| Rust compiler architecture and performance | [Compiler boundaries](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring.md) | [Diagnostics](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/diagnostics.md), [frontend/session state](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/frontend-and-sessions.md), [identity and facts](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/performance.md), [module replay](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring/module-results.md) |
| Database and other protocol clients | [One client for threads and actors](protocol-clients.md) | [Connection pool](protocol-clients/connection-pool.md), [sessions without I/O](sans-io-protocols.md) |
| Runtime-independent networking protocols | [Codec, session and driver architecture](sans-io-protocols.md) | [Session contract](sans-io-protocols/contract.md), [runtime integration](sans-io-protocols/drivers.md), [WebSocket acceptance](sans-io-protocols/websocket.md) |
| Executable scripts, dependencies, and manager | [Single-file scripts](https://github.com/plentylang/completed-proposals/blob/main/single-file-scripts.md) | [Multiple-version dependencies](https://github.com/plentylang/completed-proposals/blob/main/multiversion-dependencies.md), [modules and entry points](https://github.com/plentylang/completed-proposals/blob/main/entrypoints-modules-and-tutorials.md), [toolchain manager](https://github.com/plentylang/completed-proposals/blob/main/plenty-manager.md), [current packages](../design/toolchain/01-building/packages.md) |
| Source formatting and editor integration | [`plenty fmt`](https://github.com/plentylang/completed-proposals/blob/main/plenty-fmt.md) | [Implementation and validation](https://github.com/plentylang/completed-proposals/blob/main/plenty-fmt/implementation.md), [current language server](../design/toolchain/01-building/language-server.md) |
| Mixed-edition packages and language evolution | [Package language editions](language-editions.md) | [Current packages](../design/toolchain/01-building/packages.md), [script metadata](https://github.com/plentylang/completed-proposals/blob/main/single-file-scripts.md) |
| Protocol bodies, defaults, `final`, and private hooks | [Protocol method bodies](protocol-method-bodies.md) | [Agreed rules](protocol-method-bodies/final-and-visibility.md), [short programs](protocol-method-bodies/examples.md), [existing wrappers and capabilities](https://github.com/plentylang/completed-proposals/blob/main/library-owned-operations.md) |
| Heterogeneous protocol objects | [Boxed protocols](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols.md) | [Explicit ownership and method contract](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols/contract.md), [implementation design](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols/implementation.md), [research evidence](https://github.com/plentylang/completed-proposals/blob/main/boxed-protocols/evidence.md) |
| Error composition | [Composition overview](https://github.com/plentylang/completed-proposals/blob/main/error-composition.md) | [Anonymous sums and the `Failure` policy](https://github.com/plentylang/completed-proposals/blob/main/error-sets.md), [completed reporting](https://github.com/plentylang/completed-proposals/blob/main/error-formatting.md), [typed-stream evidence](https://github.com/plentylang/completed-proposals/blob/main/error-composition/streams-and-evidence.md) |
| Classes carrying borrowed data | [View classes with one borrowed origin](https://github.com/plentylang/completed-proposals/blob/main/view-classes.md) | [Ownership contract](https://github.com/plentylang/completed-proposals/blob/main/view-classes/contract.md), [qualification gates](https://github.com/plentylang/completed-proposals/blob/main/view-classes/implementation.md), [returned builtin views](../design/language/05-ownership/04-returned-references.md#returning-views) |
| Optional and fallible references | [Returned enums that carry references](https://github.com/plentylang/completed-proposals/blob/main/returned-reference-enums.md) | [Current contract](../design/language/05-ownership/05-optional-references.md), [borrowed lookups](../design/facilities/01-builtins/collections.md#copying-and-borrowed-lookup) |
| Borrowed text and substrings | [One borrowed text type](unified-borrowed-text.md) | [Representation and migration](unified-borrowed-text/representation.md), [evidence and naming](unified-borrowed-text/evidence.md), [current text contract](../design/facilities/01-builtins/text.md) |
| Proofs of application behavior | [Optional verification of Plenty programs](optional-verification.md) | [Verifier design and experiments](optional-verification/tooling.md), [integer intervals](../design/language/03-types/intervals.md) |
| Bounds checks removed by types | [Value-dependent types for check elimination](value-dependent-types.md) | [`Bounded`](../design/language/03-types/bounded.md), [value generics](https://github.com/plentylang/completed-proposals/blob/main/value-generics.md), [unchecked blocks](../design/language/03-types/numbers.md#unchecked-blocks) |
| Compile-time sizes and fixed inline arrays | [Value generic parameters](https://github.com/plentylang/completed-proposals/blob/main/value-generics.md) | [Fixed capacity and inline storage](https://github.com/plentylang/completed-proposals/blob/main/memory-parallelism-and-simd.md#fixed-capacity-and-inline-storage), [portable `std.simd` API](https://github.com/plentylang/completed-proposals/blob/main/std-simd/api.md) |
| Capacity limits and backpressure | [Fixed-capacity collections](https://github.com/plentylang/completed-proposals/blob/main/fixed-capacity.md) | [Custom allocator providers](../design/stdlib/alloc.md#custom-providers), [fixed inline arrays](../design/language/03-types/arrays.md) |
| Native trust and memory safety | [Stronger safety boundaries](trusted-safety-boundaries.md) | [Foreign ownership and trust](trusted-safety-boundaries/native.md), [actor recovery](trusted-safety-boundaries/recovery.md), [current unsafe boundary](../design/comparisons/rust.md#unsafe-code) |
| CPU instructions in compiled functions | [Trusted inline assembly](inline-assembly.md) | [Trusted declarations](../design/facilities/04-interop/trusted-declarations.md), [native emission](../design/toolchain/02-architecture/emission.md) |
| Native platforms and libraries | [Cross-platform assessment](cross-platform.md) | [FFI](ffi-and-dynamic-libraries.md), [export contracts](ffi-export-contracts.md), [GCC backend](codegen-gcc.md) |
| Allocation and parallel execution | [Explicit allocator experiments](https://github.com/plentylang/completed-proposals/blob/main/allocator-experiments.md), [scoped allocators](https://github.com/plentylang/completed-proposals/blob/main/scoped-allocators.md), [result storage across libraries](result-storage.md), [memory, parallelism, and SIMD](https://github.com/plentylang/completed-proposals/blob/main/memory-parallelism-and-simd.md) | [Rejected package-declared allocators](https://github.com/plentylang/completed-proposals/blob/main/package-allocators.md), [Allocation audit](https://github.com/plentylang/completed-proposals/blob/main/allocation-audit.md), [shipped concurrency](https://github.com/plentylang/completed-proposals/blob/main/native-concurrency.md) |
| Actors, multicore stages, and blocking offload | [Multicore actors](https://github.com/plentylang/completed-proposals/blob/main/multicore-actors.md), [actor HTTP server](actor-http-server.md), [blocking work for actors](actor-blocking-work.md) | [Budget scheduling](https://github.com/plentylang/completed-proposals/blob/main/actor-budget-scheduling.md), [blocking effects](https://github.com/plentylang/completed-proposals/blob/main/actor-blocking-effects.md), [actor reference](../design/stdlib/actor.md) |
| Cooperative suspension and owned tasks | [Async/await exploration](async-await.md), [Go-style scoped tasks](stackful-tasks.md) | [Async ownership and cleanup](async-await/ownership.md), [async spike evidence](async-await/evidence.md), [stackful runtime choices](stackful-tasks/runtime.md), [stackful spike evidence](stackful-tasks/evidence.md), [linear execution responsibility](linear-integration.md) |
| Iteration and adapter chains | [Fluent iterator pipelines](https://github.com/plentylang/completed-proposals/blob/main/fluent-iterators.md) | [Shipped generators](https://github.com/plentylang/completed-proposals/blob/main/generators.md), [parallel execution](https://github.com/plentylang/completed-proposals/blob/main/memory-parallelism-and-simd.md) |
| Declared geometric vectors (rejected) | [Declared vectors for related floating components](https://github.com/plentylang/completed-proposals/blob/main/declared-vectors.md) | [Numeric/layout contract](https://github.com/plentylang/completed-proposals/blob/main/declared-vectors/contract.md), [evidence gates](https://github.com/plentylang/completed-proposals/blob/main/declared-vectors/evidence.md), [inline arrays](https://github.com/plentylang/completed-proposals/blob/main/value-generics.md) |
| Portable vector operations and automatic SIMD | [Automatic SIMD for pipelines](automatic-simd.md) | [Portable `std.simd`](https://github.com/plentylang/completed-proposals/blob/main/std-simd.md), [API contract](https://github.com/plentylang/completed-proposals/blob/main/std-simd/api.md), [backend evidence](https://github.com/plentylang/completed-proposals/blob/main/std-simd/evidence.md) |
| Columnar record storage | [Columnar lists](columnar-list.md) | [Ownership and API](columnar-list/contract.md), [chunks and deletion](columnar-list/chunks.md), [layout evidence](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/evidence.md), [Plenty implementation spike](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/implementation-spike.md) |
| Analytical dataframes | [Polars embedding](https://github.com/plentylang/completed-proposals/blob/main/polars-dataframes.md) | [Native interface and measured costs](https://github.com/plentylang/completed-proposals/blob/main/polars-dataframes/evidence.md) |
| Plotting and data visualisation | [`std.plot`](std-plot.md) | [Examples beside ggplot2 and plotnine](std-plot/examples.md) |
| Scientific numerics: optimization, integration, ODEs, special functions | [Numerics core](https://github.com/plentylang/completed-proposals/blob/main/numerics.md), [Numerics extensions](numerics-extensions.md) | [API sketch](https://github.com/plentylang/completed-proposals/blob/main/numerics/api.md), [crate evaluation](https://github.com/plentylang/completed-proposals/blob/main/numerics/crates.md), [`std.numeric`](../design/stdlib/numeric.md), [`std.linalg`](../design/stdlib/linalg.md), [`std.stat`](../design/stdlib/stat.md) |
| Physical units and dimensional analysis | [Units of measure](https://github.com/plentylang/completed-proposals/blob/main/units-of-measure.md) | [precedents](https://github.com/plentylang/completed-proposals/blob/main/units-of-measure/precedents.md), [spike evidence](https://github.com/plentylang/completed-proposals/blob/main/units-of-measure/evidence.md), [domain types](https://github.com/plentylang/completed-proposals/blob/main/domain-types.md), [value generics](https://github.com/plentylang/completed-proposals/blob/main/value-generics.md) |

Companion examples and evidence do not imply additional implementation commitments.

## Completed

See [Completed proposals](https://github.com/plentylang/completed-proposals/blob/main/index.md) for shipped designs and their
reference pages, concluded investigations, and rejected designs. Further
extensions remain tracked in the [backlog](../backlog.md); a rejected proposal
does not imply an implementation commitment.

## Partly implemented

| Proposal | Shipped | Remaining |
| --- | --- | --- |
| [Recursive owned data](recursive-data.md) | [Recursive storage](../design/language/03-types/recursive-data.md) through `Box[T]` | B11, B33 |
| [Typed ranges, generic calls, and expression-local inference](typed-ranges-and-expression-inference.md) | [Typed ranges](../design/facilities/01-builtins/ranges.md), contextual literals, explicit type arguments | B12, B16, B32 |
| [C interop and dynamic libraries](ffi-and-dynamic-libraries.md) | [Imports, linking, exports, and resident loading](../design/facilities/04-interop/index.md) | B18, B27, B28 |
| [Generated library contracts and C headers](ffi-export-contracts.md) | [Exports](../design/facilities/04-interop/exports.md), [contracts](../design/facilities/04-interop/contracts.md) | B27, B28 |
| [Choosing storage for library results](result-storage.md) | [SQLite row collection](../design/stdlib/sqlite-rows.md) and explicit allocator containers | B13 remaining library result storage |
| [Standard library scope](standard-library-scope.md) | [Embedded library](../design/stdlib/index.md), including data formats, TLS, HTTP, SQLite, signals and testing | Remaining B38–B70 scope |
| [`std.plot`](std-plot.md) | [Phases 1–4 SVG/PNG plotting, `@serial` `records()`, and `std.plot.dataframe` bridge](../design/stdlib/plot.md) | B80 phase 5 (`contour`/`density_2d`/`bin_2d`/`hex`/`polygon`/`quantile` geoms, binned/`sec_axis` scales, `coord_polar`/`coord_radial`/`coord_trans`, optional Polars stat push-down); B97 quantity axis labels |
| [Keyword arguments, defaults, and static unpacking](keyword-arguments-and-unpacking.md) | [Named calls and fresh defaults](https://github.com/plentylang/completed-proposals/blob/main/named-arguments-and-fresh-defaults.md) under the narrower design | B36: splats and signature markers remain separate candidates |
| [Automatic SIMD for pipelines](automatic-simd.md) | [Filter counts and wrapping folds over lists and views](../design/language/09-iteration/06-pipelines.md#automatic-simd) | B23: bitwise and 64-bit filters, column folds and ranges |
| [Columnar lists](columnar-list.md) | [Primitive-field `clist`](../design/facilities/01-builtins/clists.md) with local scalar pipelines and automatic SIMD counts | B76: richer views, fields, chunks and interchange |
| [Timsort for stable, adaptive sorting](timsort.md) | [Stable key sorting](../design/facilities/01-builtins/lists.md) using merge sort | B37: adaptive merging and default-name migration remain proposals |
| [An HTTP server on supervised actors](actor-http-server.md) | [`std.actor.http.server`](../design/stdlib/actor-http-server.md) whole-request and streaming servers | B85: performance, WebSocket/SSE, sustained load and AArch64 qualification |
| [Blocking work for actors](actor-blocking-work.md) | [`std.actor.blocking`](../design/stdlib/actor-blocking.md) worker pools for whole-file reads and numeric plain HTTP GET | B85: TLS, DNS, and database worker qualification |
| [Faster linking](faster-linking.md) | [Executable cache](../design/toolchain/02-architecture/cache.md#single-file-executables) for `--compile` and runs, cached extracted runtime archive, stripped embedded Linux runtime archives, and [direct `ld.mold`/`ld.lld` replay](../design/toolchain/01-building/linking.md) | B19: shared run-only runtime library (lever 5) and wild linker tracking (lever 6) remain unscheduled |

## Not implemented

| Proposal | Backlog |
| --- | --- |
| [Stronger safety boundaries](trusted-safety-boundaries.md) — trusted modules, checked foreign owners, actor abandonment certification, transitive trust policy, and callback guarantees | B98; related B17, B22, B85 |
| [Trusted inline assembly](inline-assembly.md) — fixed-register x86-64 prototype with a native-code trust boundary | B99 |
| [One borrowed text type](unified-borrowed-text.md) — exploratory unification of `&str` and `&substr`; representation and generic-reference semantics remain adoption gates | B12; returned text relates to B11 |
| [Protocol clients shared by threads and actors](protocol-clients.md) — sequential request/response clients, a common transport and a pool that lends connections | B103; related B85, B94 |
| [Runtime-independent networking protocols](sans-io-protocols.md) — agreed codec/session/driver direction; complete shared WebSocket session and both drivers remain proposed | B94, B85 |
| [Optional verification of Plenty programs](optional-verification.md) — check arithmetic invariants and explore function contracts, failure behavior and resource use | B17 |
| [Model checking Plenty transition logic](transition-model-checking.md) — explore finite event orderings against shared application logic and replay counterexamples | B17 |
| [Async/await exploration](async-await.md) — owned movable frames, fallible admission and synchronous cancellation; isolated spike only | Unscheduled exploration; async implementation remains out of scope pending an adoption decision |
| [Cosmopolitan and Actually Portable Executables](cosmopolitan.md) — bounded compatibility experiment before any runtime/platform commitment | B18, B17 |
| [Package language editions](language-editions.md) — exploratory compatibility mechanism; no editions implemented | B17 |
| [Using Rust crates in Plenty](rust-crate-dependencies.md) — three prototypes favor generated C adapters over a Cargo/rustc graph; production integration remains | B17, related B20 |
| [Linear obligations](linear-obligations.md), including [aggregate and error rules](linear-obligations/values-and-errors.md) — opt-in non-abandonment | B72 (issue #149) |
| [Synchronous resolution scopes](linear-scope-resolution.md) — consuming scope policy; depends on linear obligations | B72 (issue #149) |
| [Linearity, typestate, and execution responsibility](linear-integration.md) — shared boundaries and deferred worker/async contracts | B72 (issue #149) |
| [GCC backend (`plenty_codegen_gcc`)](codegen-gcc.md) | B20 |
| [Go-style scoped tasks](stackful-tasks.md), with [runtime choices](stackful-tasks/runtime.md) and [native spike evidence](stackful-tasks/evidence.md) — exploratory fixed-stack alternative; no lightweight scheduler adopted | B22 investigation; implementation uncommitted |
| [Value-dependent types for check elimination](value-dependent-types.md) — `Index[v]` tied to an immutable view binding, after constant `Bounded` facts and a measurement gate; solver refinements and full dependent types rejected | B83 |
| [Numerics extensions](numerics-extensions.md) — forward-mode automatic differentiation, ODE events/BVP/multidimensional quadrature, constrained/global optimization, 2-D interpolation/FFT, Bessel/elliptic functions, matrix functions, hypothesis tests, signal processing and spatial search | B38 |

## Design assessments with remaining implementation

| Assessment | Decision / related backlog |
| --- | --- |
| [Native macOS, Windows, and AArch64 support](cross-platform.md) | Native ports need target-aware builds, ABI validation and OS/stdlib contracts before release packaging. B18, with B17/B12 dependencies. |
| [Protocol method bodies](protocol-method-bodies.md) | Core default/final dispatch and member-specific grants agreed; definition-time contract checking required. No automatic method injection. Not implemented or scheduled (B29). |
