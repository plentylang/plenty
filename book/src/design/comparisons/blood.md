# Blood

Plenty and [Blood](https://blood-lang.org/) both compile to native code, check
borrows without lifetime parameters and let a caller propagate typed errors
with `?`. Both can parse fields without copying their text, shrink a failing
randomized test and show where a program allocates.

The differences become clearer when something goes wrong. If a list cannot
grow, Plenty lets the caller handle the allocation error. When two
replicas race to answer a request, both languages can wait past an early
error and cancel the loser. Plenty makes the pool, stop token and recovery
of unsubmitted jobs explicit.

This comparison describes Plenty as documented in this book. The Blood
side uses Anomaly's `dev` guides and selected sources reviewed on
28 December 2026. The Plenty examples run with the book tests. The Blood
examples illustrate its documented behavior.
Blood describes itself as early pre-alpha. Its safety statement records
known gaps in the ownership checker and warns against production use of its
unaudited cryptography and TLS. Neither language's design alone establishes
the safety of a particular compiler build.

## Which would you choose?

### Working with data and resources

| If the job is to… | Good fit | Deciding factor |
|---|---|---|
| [Borrow a result from multiple inputs](#borrowing-a-result-from-either-input) | Both | Plenty infers multiple origins from function bodies at direct calls with no extra signature syntax. Blood can also name origins explicitly on signatures |
| Keep fields from one or more buffers without copying their text | Both | Both store shared views in lists (`list[&strview]`, `Vec<view str>`) and mix sources in one collection; Plenty also offers indexed field tables (`std.text.fields`) |
| [Store many labels](#the-cost-of-text) | Depends | Blood fits 23 bytes inline on 64-bit targets. Plenty fits seven and shares long text when copied |
| Keep serving requests after an allocation fails | Plenty | Recoverable growth errors, allocator selection and bounded storage |
| Require a resource to be explicitly consumed | Blood | Linear types and checked obligations on exit |
| Make overflow recoverable or rule it out by construction | Plenty | Typed arithmetic errors and compiler-proved integer intervals |
| Express a predicate beyond an integer range | Blood | Refinements and function contracts |
| Store different implementations behind one interface | Plenty | Structural protocols and explicit boxed dispatch |

### Testing and running services

| If the job is to… | Good fit | Deciding factor |
|---|---|---|
| [Shrink and replay a failing input](#reproducing-a-failure) | Both | Plenty replays bounded integer draws in native tests. Blood can replay recorded choices in its VM |
| Run a request against a simulated host | Blood | Statically selected services, failure simulation and deterministic task tests |
| [React to the first completion](#concurrency-and-failure-isolation) | Both | Plenty's `Completions.next` returns one result. Blood's `race` also cancels and joins the rest |
| Wait for the first successful replica and join the loser | Both | Plenty's `race_ok` takes two pool jobs and a shared stop token |
| Restart one failed component of a Linux service | Plenty | Supervised actors with separate heaps and bounded mailboxes |

### Building and measuring applications

| If the job is to… | Good fit | Deciding factor |
|---|---|---|
| Turn a short script into a native program | Plenty | Run one file directly, with familiar imports, comprehensions and named arguments |
| [Look up a standard library signature offline](#from-an-edit-to-a-measurement) | Both | `plenty help std.text.join` shows one declaration. `blood guide std` lists common signatures |
| Compare allocation and copy counts across runs | Both | Plenty tracks allocation requests and text copies on Linux. Blood also compares instruction counts |
| Inspect the live heap | Blood | Its profiler can show which allocations remain live at exit |
| Find tests that reach a changed function | Blood | The compiler tracks dependencies between definitions |
| Check physical units in calculations and plot a report | Plenty | Quantities in typed code, dataframes for queries and a plotting library |
| Distribute to browsers and mobile hosts | Blood | WebAssembly and more cross-compilation targets |

These judgments concern the work a programmer has to do. Runtime speed,
build latency and peak memory need [matched measurements](#measuring-performance).

## Borrowing a result from either input

Suppose a parser receives a default label and an optional override in separate
buffers. It should return the chosen text without copying it. Blood can
describe both possible sources of a result.

```blood
fn label(fallback: view str, override_text: view str, use_override: bool) -> view str {
    if use_override { override_text } else { fallback }
}
```

Blood infers the origins. A signature can also bound them with
`from { fallback, override_text }`. The caller must keep both sources valid
until the last use of the result. A view into a local owner cannot
escape. A `Vec<view str>` can keep several such loans alive. For example,
`std.text.split_views` can build a collection of fields without copying the
text of every field. The vector itself may need storage.

Plenty infers the returned origins of a
[returned borrow](../language/05-ownership/04-returned-references.md#choosing-between-multiple-inputs)
at direct calls across `&strview`, `&[T]`, `&T`, `&mut T`, `Option`, `Result`,
and [lists of shared borrows](../language/05-ownership/04-returned-references.md#lists-of-shared-borrows)
(`list[&strview]`, `list[&T]`, `list[&[T]]`), without adding origin syntax to
signatures.

```plenty
def label(fallback: &strview, override_text: &strview, use_override: bool) -> &strview:
    if use_override:
        return override_text
    fallback

def main() -> Result[(), AllocError | IoError]:
    a = "default"
    b = "custom"
    chosen = [label(a, b, False), label(a, b, True)]?
    print(",".join(&chosen)?)?
    Ok(())
```
```output
default,custom
```

Every returned origin stays valid through the last use of the result, while a
parameter used only as a lookup key is free after the call. Multi-origin
inference requires a direct call and includes the first reference parameter;
recursive calls, `Callable` values, and boxed protocols keep the single-origin
rule. A `list[&strview]` or `list[&T]` unions the origins of every element
inserted into it, can be read across calls via `&list[...]` or returned by
value, and rejects `&mut list[...]` parameters to keep container mutation
sound without lifetime variables. For a parser over one buffer that wants no
per-field descriptor array, [`std.text.fields`](../stdlib/text.md#borrowed-fields)
also indexes field boundaries in a single-origin
[view class](../language/05-ownership/view-classes.md).

### Ownership at the call site

Blood borrows ordinary parameters for reading. `mut` and `move` distinguish
exclusive access and transfer at calls, with some shorthand for receivers.
Plenty declares shared parameters with `&T` and can borrow the argument
implicitly. A by-value parameter copies a copyable argument and moves an
affine one. Plenty requires `mut` for a reassignable local. Blood's `let`
bindings permit reassignment.

Both languages track the last use of a borrow and allow moves from individual
fields under restrictions. Blood goes further for resources such as task
handles and file descriptors. A `linear` value has to be consumed exactly
once on structured exits. A `defer` can arrange that consumption, and
`errdefer` can undo work only on failure. Plenty relies on
[destruction](../language/05-ownership/07-destruction.md) and
[`with` scopes](../language/08-errors/03-resource-scopes.md). These make
ordinary cleanup convenient. Requiring an explicit decision such as
commit or rollback is a separate guarantee. Neither language promises to
run ordinary scope cleanup on a trap.

## The cost of text

For a million short labels, the threshold for inline text can matter more
than the speed of a string comparison. For a long document referenced in
many places, the cost of duplicating an owner may dominate.

| Operation | Plenty | Blood |
|---|---|---|
| Construct short text | Up to 7 UTF-8 bytes inline | Up to 23 bytes inline in a 24-byte `str` on 64-bit targets |
| Duplicate an owning long string | Retain shared immutable storage | Explicit duplication of uniquely owned text |
| Take a substring | `&s[a:b]` borrows, `s[a:b]?` makes an owning copy | `s[a..b]` borrows, `.clone()` can make an owning copy |
| Choose text boundaries | Unicode scalar indices | Byte offsets that must be UTF-8 boundaries |
| Borrow a collection element | Index a borrowed list or use `get_ref` | Index a `Vec` or use `get_view`. `Vec.get` clones |

In a Plenty 0.9.20 test with [allocation failure injection](../stdlib/test.md#failure-injection)
armed before slicing `"0123456789"`, `source[:7]` succeeded, `source[:8]`
returned an allocation error and `&source[:8]` produced `01234567`. All
three used the same literal. The difference came from constructing the
result. A literal itself needs no allocation.

Blood also documents a 24-byte vector buffer descriptor and an 8-byte box
on 64-bit targets. Ordinary buffers have unique ownership. Explicit shared
handles can use atomic counts. Plenty's [runtime](../toolchain/02-architecture/memory.md)
can pay for retaining and releasing shared text even when copying no bytes.

A [Plenty layout experiment](../../development/profiling-allocation-results.md#inline-text-in-records)
tested 200,000 records with an integer and a label. Allowing 23 inline
bytes avoided 200,000 allocations for eight-byte labels but increased the
modeled row stride from 48 to 64 bytes even for empty labels. The experiment
compares layouts within one prototype. It gives no relative timing for
the two languages. See [Plenty text](../facilities/01-builtins/text.md) and
[value representations](../toolchain/02-architecture/values.md).

## When growth fails

Blood's `Vec.push` may grow the buffer and has no recoverable allocation
error in its signature. `Vec.try_push` has a useful but narrower contract.
It inserts within available capacity and returns the item if there is no
room. A program can reserve space first and use that operation in a loop.

Plenty's [growing operations](../language/08-errors/02-allocation-and-traps.md)
return a `Result`. `AllocError.OutOfMemory` reports a refused request and
`AllocError.CapacityOverflow` an impossible size. Failed growth preserves
logical contents and order. The operation's contract determines what happens
to a consumed argument. Previous I/O and other argument effects can remain
visible.

```plenty
import std.alloc as alloc

def build() -> Result[list[i64], AllocError]:
    [1, 2, 3]

def main() -> Result[(), AllocError | IoError]:
    with use(alloc.budget(&alloc.system(), 0)?):
        print(build().is_err())?
    print(build().is_ok())?
    Ok(())
```
```output
True
True
```

The first call can report refusal to its caller. Leaving the block restores
the previous allocator. [`std.alloc`](../stdlib/alloc.md) also offers pools,
custom providers, fixed-capacity collections and isolated scratch storage.
A budget counts live bytes granted through that provider. For example,
[`std.text.join`](../stdlib/text.md#builder-storage) uses the selected
allocator for both its temporary buffer and its result. Even a result
that fits inline can need temporary storage.

Some allocations, including those in native libraries, can fall outside
the budget. Plenty also prevents a program from combining retained
allocators with actor execution.

Blood's `@budget` answers a different question. A test can set a maximum
number of allocations, buffer copies or steps. Exceeding a runtime budget
traps. A loop that repeatedly allocates and frees one block might exceed a
count limit while staying under a live-byte limit. Both measurements are
useful when reviewing a parser that promises to reuse its buffers.

## Errors, arithmetic and contracts

Blood separates an operation's result, the services it requires and the
failures it can raise. A function can declare `needs { S } fails { E }`,
propagate with `?`, supply a default with `??` or catch selected failures.
It also has `Option` and `Result`. In a function returning `Result`, using
`?` on a `Result` requires the same error type.

Plenty uses [ordinary sums](../language/08-errors/01-sums-and-propagation.md)
throughout. `?` can widen an error into a declared union without losing its
type. A word counter illustrates the cost of precision. Constructing and
growing the dictionary can fail, increasing a count can overflow, and writing
the answer can fail.

```plenty
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut counts: dict[str, i64] = {}?
    for word in "small language big ideas small programs".split()?:
        *counts.get_or_insert(word, 0)? += 1
    print(counts)?
    Ok(())
```
```output
{"small": 2, "language": 1, "big": 1, "ideas": 1, "programs": 1}
```

[`get_or_insert`](../facilities/01-builtins/dictionaries.md) looks up each
word once and lends the counter for mutation. The compiler sees an arbitrary
`i64` in that slot. It cannot infer a bound from this particular input.
By contrast, the types alone suffice to prove the average below safe.

```plenty
def add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)

def mean(a: u8, b: u8) -> i64:
    (i64(a) + i64(b)) // 2

def main() -> Result[(), IoError]:
    print(add(i64.MAX, 1).is_err(), mean(255, 255))?
    Ok(())
```
```output
True 255
```

The sum in `mean` lies between 0 and 510 and the divisor is nonzero.
[Integer intervals](../language/03-types/intervals.md) remove the checks
and the obligation to declare those errors. `checked:` permits local
recovery. [`Bounded`](../language/03-types/bounded.md) carries an inclusive
integer range through a function boundary.

Blood traps on ordinary integer overflow by default and offers
`@overflow(wrap)`. Out-of-range integer-to-integer conversions wrap.
[Plenty conversions](../language/03-types/numbers.md) distinguish a checked
cast that can trap, a recoverable `try_from` and explicit `wrapping_from`.

Blood can express more general predicates, for example
`type Percent = u64 where self <= 100`, and allows `requires` and `ensures`
on functions. `Percent.check(n)` gives an option for an untrusted input.
Its compiler can eliminate proved arithmetic and bounds checks. A written
contract alone does not establish a proof. Plenty's
[dimensions](../language/03-types/dimensions.md) and
[quantities](../language/03-types/quantities.md) handle another kind of
mistake at compile time, such as adding time to distance.

## Substituting services in tests

A test of a cache expiry rule should be able to advance time without
sleeping. Blood puts the service requirement in the function signature.
The test supplies a clock fixed at zero. Blood's clock counts nanoseconds,
so the deadline below is ten seconds after zero.

```blood
fn expired(deadline: u64) -> bool needs { std.sys.Clock } {
    std.sys.Clock.now() >= deadline
}

test "before expiry" {
    provide { std.sys.Clock.Fixed } { assert expired(10_000_000_000) == false }
}
```

The same mechanism can provide an in-memory filesystem to a whole call tree
or wrap a service with logging. Blood resolves service implementations at
compile time. Its package manifests can also restrict access to host
services. Caller-supplied services and trusted native code have separate
rules. These controls do not isolate an untrusted process.

Plenty passes the clock as a value satisfying a [protocol](../language/07-generics/protocols.md).
Here the test controls both sides of the boundary.

```plenty
import std.test
import std.time
from std.time import Clock, Instant

def expired[C: Clock](clock: &C, start: &Instant) -> bool:
    clock.now().saturating_duration_since(start).as_seconds() >= 10

def main() -> Result[(), IoError | RangeError]:
    mut clock = std.test.fake_clock(0u64)
    start = clock.now()
    print(expired(&clock, &start))?
    clock.advance(&std.time.seconds(10u32))?
    print(expired(&clock, &start))?
    Ok(())
```
```output
False
True
```

The explicit argument makes the choice visible and allows two different
clocks at one call site. With three or four services, even helpers
that only pass them on need extra parameters. Blood's approach is especially useful there.
Plenty already checks [worker effects](../facilities/03-concurrency/effects.md)
and rejects blocking work in actor handlers. Those checks answer whether
an operation is allowed in a context. Substituting its implementation is
a separate problem.

### Reproducing a failure

Take a pagination function that computes `rows // 25` with integer division.
A useful property is that the returned pages can hold every row. Starting
with 535 rows, Blood's documented example shrinks a failing run to one row.
The [Plenty pagination test](../../tutorial/07-modules/18-standard-test.md#find-a-small-failing-example)
finds the same counterexample in native processes. The smaller example
points straight to the missing partial page.

| Task | Plenty | Blood |
|---|---|---|
| Repeat a randomized test | [`plenty test --trials N`](../toolchain/01-building/packages.md#randomized-tests) runs consecutive seeds and `--replay FILE` repeats recorded draws | Run a seed or a range, record choices on a tape and replay a failure token |
| Find a small counterexample | Bounded search for smaller [integer draws](../stdlib/test.md#bounded-draws) that fail the same assertion | Built-in shrinking for supported tests, plus property and differential tests in `verify` |
| Force a failure | [`std.test`](../stdlib/test.md) has fake streams and clocks and thread-local file and allocation failure injection | Replace service layers, including simulated file and disk operations |
| Explore event order | Native tests with controlled inputs and explicit synchronization | VM fibers, virtual time, traces and a library for exploring finite models |

The execution engine matters. In Blood's VM, deterministic tasks can
suspend for simulated time. With the native deterministic implementation a
fork can run inline, so the first branch of a race can win despite a longer
sleep. A simulated test and a native stress test answer different questions.
Plenty runs compiled tests in separate processes and has no interpreter.

## Concurrency and failure isolation

Consider a read replicated across two servers. Blood's `race` selects the
first reply, including an error. To keep waiting after an
early error, use `race_ok`. The distinction matters when the nearby server
returns a failure quickly. The scope cancels losing work and joins it.
`all` cancels siblings on failure and `with_timeout` adds a deadline.
A timeout can only finish promptly if the work cooperates with cancellation.

Plenty provides [scoped threads, executors, futures and channels](../facilities/03-concurrency/index.md).
[`Completions`](../stdlib/sync.md) limits outstanding jobs and hands back
results as they finish. If submission fails, the caller gets the job back.
A job finishing in any slot wakes the collector, even when jobs run in
different pools. Taking one completion leaves other jobs running.

For two replicas, [`std.sync.race_ok`](../stdlib/sync.md#first-successful-result)
waits past an early error. On success it signals a shared token, cancels
queued losing work and collects the other future before returning.
A running read must use the token to stop promptly. If the pool rejects
the second job, the caller gets it back along with the first job's outcome.

For a service that must survive a handler trap, Plenty offers a different
unit of recovery. On x86-64 and AArch64 GNU/Linux,
[supervised actors](../stdlib/actor.md) have bounded mailboxes and individual
heaps. A trap discards the failed actor's heap, closes its files and
notifies the parent. The parent can restart a worker while other actors
continue. Messages are copied into the receiving heap and an unsuccessful
send returns the message. That isolation has a cost for large payloads.
[Actor HTTP services](../stdlib/actor-http-server.md) and
[live applications](../stdlib/actor-webapp.md) apply the model to network
clients. The Blood task guide describes joining and cancellation without
a comparable per-actor recovery guarantee.

## Writing and distributing applications

### Interfaces, iteration and code generation

Plenty uses indentation, imports and aliases, keyword arguments, comprehensions
and explicit closure captures. [Generators](../language/09-iteration/03-generators.md)
can suspend a computation and [pipelines](../language/09-iteration/06-pipelines.md)
can fuse a sequence of transformations. A generator body cannot use `?`.
A fallible producer can yield `Result` items and let the consumer decide
when to stop.

Blood uses braces, qualified names and a prelude. Labels in a call can fill
a configuration struct. A read-only guard can refine a `match` arm, where
Plenty uses a test inside the arm. Blood supports collection operations
such as `map` and `fold`, and loops that explicitly pass state into the
next iteration.

The difference becomes more visible when a library needs to hold on to a
callback or a collection of renderers.

- Plenty supports [stored closures](../language/06-functions/04-consuming-and-stored-closures.md),
  associated types in protocols and [boxed protocol objects](../language/07-generics/boxed-protocols.md).
  Constructing a `Box[P]` can fail with `AllocError`. Calls through the box
  add no allocation of their own. The set of boxable types and signatures
  is restricted.
- Blood's guide limits capturing closures to direct arguments and lists
  associated types, generic trait methods and `dyn` among the gaps. A finite
  set of implementations can use an enum. A service can select an
  implementation for a scope.
- Blood can run code at compile time for `@derive`, including JSON, CLI and
  HTTP generation. `blood show NAME --expanded` reveals the generated code.
  Plenty offers [compile-time constants](../language/02-source/modules.md#constants)
  and specific facilities such as [`@serial`](../stdlib/serial-derive.md)
  for JSON and TOML.

### Libraries and targets

For a sales report, Plenty combines [columnar lists](../facilities/01-builtins/clists.md)
with a compile-time schema, [Polars-backed dataframes](../stdlib/dataframe.md)
for lazy CSV and Parquet queries, and [plotting](../stdlib/plot.md).
The [daily sales application](../../tutorial/special-purpose/dataframe-application.md)
shows how to quarantine invalid rows before joining and exporting.
[Numeric routines](../stdlib/numeric.md) cover integration, differentiation,
optimization and transforms. Dataframes and linear algebra use optional
native engines with their own deployment requirements.

Blood's first-party packages cover desktop and browser UI, terminal
applications, SQL, HTTP/2, gRPC and many file formats. Its catalogue marks
several packages, including Arrow, Parquet and BLAS, as early. A format
reader, a query engine and a plotting library address different parts of
an analysis. Check the operations an application needs, the native
dependencies and the testing status of each package.

Both toolchains support workspaces, locked Git dependencies, C interfaces
and native libraries. Plenty can [run a single file](../toolchain/01-building/scripts.md)
without a project and cache its executable. Blood expects a package or
workspace for checking, testing and building.

| Target | Plenty | Blood |
|---|---|---|
| GNU/Linux x86-64 and ARM64 | Native release builds | Native x86-64 and cross-built ARM64 releases, with ARM64 smoke tests under QEMU |
| macOS | Experimental Apple Silicon support | Apple Silicon release, Intel cross-compilation |
| Windows | Experimental x86-64 support | Experimental x86-64 and ARM64, with different test coverage |
| WebAssembly | No supported target | Browser and WASI targets, with different host and syscall support |
| Mobile | No supported target | Apple SDK static libraries and Android ARM64 cross-compilation with an NDK |

Emitting an object does not establish full library support. For example,
Plenty's actor recovery is Linux-specific and Blood's WebAssembly tasks run
in turn. A blocking receive that needs a later task can prevent progress.
See [Plenty platform qualifications](../toolchain/02-architecture/support.md)
and Blood's `docs/targets.md`.

## From an edit to a measurement

Both compilers ship offline help that works outside a project. Plenty draws
its short guides from the book and tests the word counter in its README.
Inside a project, Blood can also trace callers and find the tests that
reach a definition.

| Question | Blood | Plenty |
|---|---|---|
| How do I avoid a copy? | `blood guide ownership` and `blood guide traps` | [`plenty help ownership`](../toolchain/01-building/commands.md#offline-help) and [ownership reference](../language/05-ownership/index.md) |
| What does this function accept? | `blood map --sig NAME` and `blood show NAME` | `plenty help std.text.join` for a public declaration or [language server](../toolchain/01-building/language-server.md) hover in context |
| What depends on it? | `blood show NAME --callers` and `blood test --list NAME` for tests reaching a definition | Editor references and `plenty test --list` with name filters |
| What code was emitted? | `blood profile ENTRY --fn NAME --asm` | [`plenty --dump`](../toolchain/02-architecture/dump.md) with a function filter |
| Did the change increase costs? | `blood bench` and `blood profile` with saved comparisons, allocations, copies and live heap | [Application profiles](../toolchain/01-building/commands.md#application-profiles) on Linux with saved baselines for allocation requests and text copies |

Blood's incremental store tracks dependencies between definitions. A body
edit can invalidate tests without requiring every caller to be type-checked
again. A signature change can affect those callers. Plenty caches
[functions and program objects](../toolchain/02-architecture/cache.md)
and [reuses package targets](../toolchain/01-building/packages.md#build-reuse).
`plenty check` rechecks. Reusing an executable saves compilation but says
nothing about whether its tests must run again. A helper's borrowed result
or worker effects can change when its body changes even if the written
signature stays the same.

For performance work, distinguish [profiling the compiler](../../development/profiling.md)
from measuring the application it produced. Blood's `--self-profile`
measures the tool itself. `blood profile ENTRY --alloc` measures the program.
On Linux, `plenty profile parser.plenty -o run.json` attributes allocation
requests and copied text bytes to source positions. Compare totals with
`--baseline` and time the ordinary executable separately. A parser that
frees each buffer before requesting the next can have a high allocation
count and a small live heap. Blood's `--heap-live` shows what remains
allocated at exit.

## Measuring performance

There are no head-to-head timings here. Plenty normally uses Cranelift and
also has [experimental LLVM and GCC backends](../toolchain/01-building/backends.md).
Blood emits LLVM IR and supports link-time and profile-guided optimization.
Their x86-64 defaults differ. Plenty targets an SSE2 baseline and Blood
defaults to x86-64-v3. Compare a common CPU level on the same host, then
report default builds separately.

| Workload | Hold constant | Measure |
|---|---|---|
| Hello world and a multi-module application | Program output, dependency graph, edit and cache state | Startup, cold build, warm check, body edit, signature edit, link time and stripped size |
| Word count, CSV and JSON | Input bytes, Unicode handling, validation, ownership of retained fields | Throughput, allocation count, copied bytes and peak resident memory |
| A million records with labels | Field types, label lengths around 7 and 23 bytes, duplication frequency | Record stride, traversal time and memory after dropping the input |
| Matrix multiplication and parallel reduction | Numeric precision, operation order, library backend and worker count | Elapsed time, scaling and result accuracy |
| HTTP echo and competing replicas | Payload, connections, deadlines, cancellation and error policy | Throughput, median and tail latency, memory and time to stop losing work |
| Ingestion with a memory ceiling | Same process limit, input and required behavior on refusal | Rows retained, reported failures, cleanup and ability to continue |

Check results before timing. Separate cold and warm runs, alternate the
order, repeat each case and publish the spread along with toolchain versions
and flags. Keep instrumented allocation runs separate from timing runs.
Compare a shared process limit separately from each language's own budget
mechanism. The [module-edit method](../../development/module-edits.md)
gives an example of checking output equivalence across edits.

## What Plenty can learn

A parser can index two records with `std.text.fields` and pass
`defaults.get(i)` and `overrides.get(i)` directly to a function that
[chooses a label](#borrowing-a-result-from-either-input). The indexes
take space, but neither lookup copies the field text. Both records and
their indexes must stay alive through the last use of the chosen label.

On Linux, an [application profile](../toolchain/01-building/commands.md#application-profiles)
can show where the parser allocates and how many text bytes it copies.
If a [randomized test](#reproducing-a-failure) finds a bad field selection,
Plenty can shrink the integer draws and replay the failing case.

Two questions remain for the [follow-up experiments](../../backlog.md#lessons-from-the-blood-comparison).

1. **[How should a test substitute services?](#substituting-services-in-tests)**
   Give a cache a fake clock and an in-memory filesystem. Compare passing
   both explicitly with selecting them at compile time. Can readers tell
   which helpers use each service? Measure build time and allocations.
2. **[Which tests can safely be skipped?](#from-an-edit-to-a-measurement)**
   Use dependencies to predict which tests a change to a body, signature,
   generic definition or worker effect could break. Compare each selection
   with a full run. Include tests that read files outside the compiler's
   dependency graph.

## Reading the Blood sources

[Blood's project site](https://blood-lang.org/) demonstrates services,
verification, incremental checking and code generation. For the specific
contracts used here, run `blood guide` with the topic below or read the
corresponding card under `docs/guide/` in the Anomaly Blood source tree.
Installed cards describe the installed release and can differ from `dev`.

| Topic | Guide cards | Further detail in the source tree |
|---|---|---|
| Views, text, moves and linear values | `ownership`, `bytes`, `traps` | `docs/features/ownership-spec.md`, `std/vec.blood` |
| Types, services, failures and contracts | `language`, `effects` | `std/sys.blood`, `compiler/prove/README.md`, `.github/SECURITY.md` |
| Scheduling and test replay | `concurrency`, `testing` | `std/tasks.blood`, `pkg/verify/README.md` |
| Cost and build behavior | `perf`, `upgrading` | `docs/blood-defaults.md`, `docs/compiler-workflow.md` |
| Packages, interfaces and platforms | `packages`, `ui`, `ffi` | `pkg/README.md`, `docs/targets.md`, `compiler/codegen/target_profile.blood` |
