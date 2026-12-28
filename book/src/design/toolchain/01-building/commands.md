# Compiler commands

Source paths accept `.plenty` or `.p`; interface paths accept `.plentyi` or
`.pi`. Generated library companions keep the `.plentyi` spelling by default;
`--runtime-interface` can explicitly write either interface extension.


These commands compile single files. `plentyc` accepts exactly these commands;
`plenty` accepts them too, alongside [source formatting](formatting.md) and the [project commands](packages.md).

| Command | Behavior |
|---|---|
| `plenty FILE` | Reuse a cached executable or compile/link, run privately, then remove the temporary directory |
| `plenty --check FILE` | Check an application without emitting or executing code |
| `plenty --check-module FILE` | Check a module and imports without requiring `main` |
| `plenty --compile FILE -o OUT` | Produce a native executable (dynamic dependencies remain) |
| `plenty --compile FILE --dist DIR` | Publish a new [application distribution](distributions.md) with only reached engines and their notices |
| `plenty --emit-object FILE -o OUT` | Emit one application object, including imported modules; requires `main` |
| `--backend llvm` or `--backend gcc` with `FILE`, `--compile` or `--emit-object` | Generate code with [Clang or GCC](backends.md) instead of Cranelift (experimental, Linux x86-64) |
| `plenty --emit-llvm FILE -o OUT`, `plenty --emit-c FILE -o OUT` | Write the [LLVM IR or GNU C](backends.md#inspecting-generated-code) those backends compile |
| `--executable-exports NAME` with `--emit-object` or `--compile` | Publish checked [C callback adapters](../../facilities/04-interop/exports.md#executable-callbacks) and a matching `NAME.h` beside the output |
| `plenty --dump STAGES FILE -o DIR` | Write each function's [IR and machine code as text](../02-architecture/dump.md); `--dump-std` and `--dump-filter TEXT` select functions |
| `plenty --fuzz FILE -o OUT` | Produce a coverage-instrumented [libFuzzer executable](fuzzing.md) that runs `main` once per input; `--libfuzzer PATH` selects libFuzzer |
| `plenty --shared-library FILE --library-name NAME -o OUT` | Build a shared C library with generated header and interface |
| `plenty --static-library FILE --library-name NAME -o OUT` | Build a static C library with generated header and interface |
| `plenty --extract-interface LIBRARY --library-name NAME -o OUT` | Extract embedded source metadata without executing native code |
| `plenty --verify-interface LIBRARY INTERFACE` | Verify a generated contract and compatibility symbol |
| `plenty --runtime-interface FILE --library-name NAME -o OUT.plentyi` | Generate a typed runtime loader from checked export source, without loading a library or invoking native tools |
| `plenty --emit-runtime DIR` | Extract `libplenty_runtime.a`, `link-args.txt`, and `target.txt` |
| `plenty --print-target` | Print the packaged runtime's target and CPU baseline |
| `plenty --version` (`-V`) | Print the compiler's version and target: `plenty X.Y.Z (x86_64-unknown-linux-gnu)`, where `X.Y.Z` is the installed version |

Checking modes print [warnings](warnings.md) on stderr; they do not change the
exit status.

`--check-all-methods` with `--check` or `--check-module` also checks every
method of every instance the program creates of a generic class or enum it
declares, including methods nothing uses, which are otherwise
[checked only when used](../../language/07-generics/index.md#checking-every-method).
Types from `std` keep per-use checking.
Other modes reject it: compiling would emit those methods, and a reused cached
object would skip their check.

Code generation is optimized by default, including `plentyc`, object and shared
library output, fuzz targets and dumps. `--fast-compile` skips speed optimizations
for shorter edit-run cycles in large projects; it preserves all language checks.
`--release` remains a compatibility alias for the optimized default. See
[profiles](packages.md#profiles).

`--cpu LEVEL` selects the [CPU level](linking.md#cpu-levels) of an executable:
`x86-64` (default), `x86-64-v2` or `x86-64-v3`. Above `x86-64` the executable
checks the CPU at startup and exits with an error on one without the level.
Shared and static libraries reject levels above `x86-64`.

`--test-hooks` with `FILE` or `--compile` enables
[failure injection](../../stdlib/test.md#failure-injection) in an ordinary
executable. It does not arm failures automatically. Default builds have no hooks;
library, object-only, fuzz, and checking modes reject this flag.

`--compile` and `--shared-library` output is
[stripped](linking.md#symbols-and-debug-information) of its symbol table and
debug sections; `--no-strip` keeps them.

Compiled functions are reused from the
[compile cache](../02-architecture/cache.md), and so is a whole program's
object when none of its sources changed. `--no-cache` compiles without it,
`--no-program-cache` reuses functions but not programs or executables, `--cache-stats`
reports its hits and misses after compiling, and `plenty cache stats` and
`plenty cache clean` inspect and empty it.

With no arguments, `plenty` displays help. `--module-root DIR` selects the source
root for file commands. `--package-graph GRAPH` instead resolves imports through
a [package graph file](packages.md#package-graph-files) for `FILE`, `--check`,
`--check-module`, and `--compile`. Library builds do not require `main`; their exported
contracts follow the [C interface rules](../../facilities/04-interop/index.md).

Compile-and-run inherits standard streams, environment, and working directory.
It propagates the child's exit code; Unix signal termination becomes 128 plus
the signal number. Temporary objects and runtime files are removed on success
and failure. On supported Linux toolchains, single-file runs, `--compile`, and
`plenty script` (both run and `--compile`) reuse a
[cached executable](../02-architecture/cache.md#single-file-executables) by
default, avoiding linking when their inputs match. Other builds link normally.
Unix scripts can use `#!/usr/bin/env plenty` as their first line and be made
executable with `chmod +x FILE`; hashbang launches use the same caches.

For argument forwarding, optional embedded manifests and isolated dependency
resolution, use [`plenty script`](scripts.md), with the Unix shebang
`#!/usr/bin/env -S plenty script`. The compiler shortcuts above remain unchanged.

## Application profiles

On Linux, `plenty profile` compiles one file and its imports with Cranelift,
runs it with the usual standard streams and saves a JSON report. Use a new
output file for each run. Arguments after `--` go to the program. Add
`--test-hooks` to enable [failure injection](../../stdlib/test.md#failure-injection).

```sh
plenty profile parser.plenty -o before.json -- input.txt
plenty profile parser.plenty -o after.json --baseline before.json -- input.txt
```

A successful application run publishes a report. With `--baseline`, an
increase in any total prints the old and new values on stderr and exits
with status 2. Totals avoid false regressions from moving a line. Otherwise
the command returns 0. A failed program passes its status through without
publishing a report. A bad report path, version, target or inconsistent
baseline totals cause a command error.

Version 1 has `version`, `target` (the native triple), `totals`, and `sites`
keyed by `file:line:column`. Each row and the totals have five integer fields.

| Field | What counts |
|---|---|
| `allocations` | Successful allocation, zeroed allocation and reallocation requests |
| `requested_bytes` | Full requested sizes on success, including headers and alignment padding. Growth counts the entire new size. Freeing a block subtracts nothing |
| `failed_allocations` | Requests returning null. Capacity checks before a request contribute nothing |
| `text_copies` | Successful owned UTF-8 results from runtime text builders, including inline results and transformations |
| `copied_bytes` | UTF-8 payload bytes in those results, counted once each |

For example, copying eight ASCII bytes with `source[:8]?` adds eight copied
bytes. A seven-byte result fits inline but counts as seven copied bytes.
Borrowing `&source[:8]`, retaining a shared string and reading a literal add
none. Scalar indexing, machine-level moves, buffer growth copies and copies
of collection rows are outside the text counters.

Look for the operation in the Plenty helper that performs it. Native helpers
use the most recent source marker. Nested operations can share a position,
including work such as setting up the output buffer on the first print. All threads contribute
to the same rows until the program returns and flushes output. Work without
a source position appears under `<runtime>`. Join workers before returning.
The profiler counts requests through the runtime's global allocator and
explicit system storage for selected owners and static bytes. It excludes
internal allocations by foreign allocators, reuse within a provider and
report writing. These cumulative counts do not measure live or peak heap.

Compare the same input, target and compiler build. Scheduling and runtime
initialization can affect totals. Profiling bypasses the compiler caches and
adds probes to native calls. Measure elapsed time separately on an ordinary
build. A run exceeding 65,536 distinct active site records or a counter's
range fails without publishing partial totals.

## Offline help

Run `plenty help` in any directory to list short guides for this compiler
version. No project, network connection or native linker is needed.

```sh
plenty help --search slice
plenty help ownership
plenty help errors
plenty help allocation
plenty help std.text.join
plenty help std.text.Builder.append
```

Search checks topic names, explanations and examples, ignoring case. Each
guide includes a program and expected output from the tested book.
For an exact API lookup, use the public name as declared in the shipped
standard library. A short name such as `parse` can match more than one
module. The command lists qualified choices on standard error and exits
unsuccessfully on ambiguous or unknown names.

Lookup shows source declarations for functions, methods, types and constants.
Compiler-provided facilities without declarations are identified separately.
`std.text.join` also includes its allocation and limit contract. For other
operations, follow the module reference for detailed behavior. Book paths
are relative to a Plenty source checkout. Set `PLENTY_BOOK` to a local
`book/src` directory to print paths to matching files there. This setting
does not change the embedded documentation.

## Build timings

Run `plenty --timings --compile main.plenty -o app` or `plenty build --timings`
to print elapsed wall time in milliseconds on stderr. The `object` row covers
producing the object, including frontend checks, code generation and any cache
lookup or restore. The `linker` row measures the external linker driver from
launch to exit. The `build total` row includes both phases plus setup and
output handling for that target. For package targets it starts before fingerprinting
and includes the build-lock wait, freshness check, and recording a rebuilt target.
Fresh targets also report a total. Package-wide dependency resolution and program
or test execution are outside the per-target total.

A single-file build or check also accepts a trailing `--timings`. For example,
`plenty --emit-object --timings -o app.o --timings` reads a file named
`--timings`. If both filenames look like options, put the reporting flag first
to make the input and output explicit.

An executable cache hit or a fresh package executable prints the reason linking
was skipped. An object-only build has no linker row. Static libraries report
archiver time. Check and dump commands report the duration of their operation.
For per-function compiler phases and allocation counts, see
[Profiling the compiler](../../../development/profiling.md).
