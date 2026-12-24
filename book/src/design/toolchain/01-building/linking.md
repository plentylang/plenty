# Native linking and targets

Native emission implements **`x86_64-unknown-linux-gnu`** and
**`aarch64-unknown-linux-gnu`**. ARM deployment qualification is described in
[Linux AArch64 development](../../../development/linux-aarch64.md). `--target TRIPLE`
requires an exact match between the requested target, packaged runtime, and
Cranelift ISA before emission. Unsupported explicit targets fail before source
loading. This flag does not enable cross-compilation. Checking is independent of
native emission unless a target is explicitly requested.

`--linker PATH` selects a `cc`-compatible driver; the default is `cc` on `PATH`.
Repeat `--link-arg ARG` to pass individual arguments after program/runtime inputs
and before the runtime's native dependencies. Static-library builds use
`--archiver PATH`, defaulting to `ar`; it must support deterministic `rcsD` mode.

With no `--linker` or `--link-arg` override, Plenty prefers **mold**, then **lld**,
then the driver's default linker. It looks for executable `ld.mold` or `ld.lld`
on `PATH` and checks that `cc -fuse-ld=NAME -Wl,--version` succeeds before
selecting one. An unavailable or rejected candidate falls through to the next
choice. A failure linking the actual program is reported without retrying with
a different linker.

Discovery runs once per compiler process; set `PATH` and the driver's
environment before starting it. When `cc` is a native driver and `mold` or
`lld` is selected, Plenty also runs `cc -###` once to capture the driver's
startup objects, library search directories, and default flags, then invokes
`ld.mold` or `ld.lld` directly for ordinary executable links. Bypassing the
`cc` → `collect2` → LTO-plugin chain saves a few milliseconds per link while
producing the same executable bytes. Wrappers, custom GCC specs, shared
libraries, `--fuzz`, toolchain-redirection variables, explicit `--linker` or
`--link-arg`, and unrecognized driver output fall back to `cc`.

The probe's result—selected linker, direct-link template, and GCC search
directories—is recorded in the [compile cache](../02-architecture/cache.md)
directory under `DIR/linker-probe/`, so later processes skip probing. A
record's key covers `PATH`, `COMPILER_PATH`, and the resolved path, size and
modification time of `cc` and of each `ld.mold` and `ld.lld` found on `PATH`:
installing, removing, upgrading or touching any of them causes a fresh probe,
and startup objects and driver configuration files referenced by the template
are checked for edits. The directory keeps the 64 newest records. With the
cache off (`PLENTY_CACHE=off`, `--no-cache`), or when toolchain-redirection
variables (`GCC_EXEC_PREFIX`, `LIBRARY_PATH`, `LD_PRELOAD`, `LD_AUDIT`,
`CCC_OVERRIDE_OPTIONS`) or relative `COMPILER_PATH` entries are set, probe
caching and direct replay are bypassed. Private GCC tool directories and
`specs` files are checked before direct replay; after replacing a private
linker or driver helper outside `PATH`, remove `DIR/linker-probe/` if needed.

`PLENTY_LINKER_THREADS=N` limits the automatically selected linker to `N`
threads: it adds `-Wl,--thread-count=N` for mold and `-Wl,--threads=N` for
lld. Unset or empty keeps the linker's default, and a value that is not a
positive integer fails the link. It does not apply to a linker selected with
`--link-arg` or found through `COMPILER_PATH`. mold uses every core by default,
which is fastest for one link; when many links run at once, as in a parallel
test run, each link's threads compete with the others, and one thread per link
finished 400 links at 8 at a time in about 60% of the time.

Pass `--verbose` to report the effective driver command. `--linker cc` opts out
of automatic selection and uses the driver's configured default; to pin a
particular linker, use e.g. `--link-arg -fuse-ld=bfd` or
`--link-arg -fuse-ld=mold`. Any explicit `--link-arg`, even `-lm`, disables
automatic selection. These options apply to both compiler binaries, including
shared libraries and fuzz executables. Object emission does not probe a linker.
In the Rust API, `CompileOptions::auto_linker = false` opts out; non-default
drivers and nonempty `link_args` also disable discovery. `verbose` reports the
command. The caller must explicitly disable `auto_linker` when selecting `cc`
itself, since assigning that default value cannot record an explicit override.

## Experimental backends

Cranelift is the production default. On Linux x86-64 at the baseline CPU
level, use `--backend cranelift`, `--backend llvm` or `--backend gcc` to
choose a backend for one file. `--llvm` is shorthand for `--backend llvm`.

| Command | Output |
|---|---|
| `plenty --backend gcc hello.plenty` | Compile and run |
| `plenty --backend llvm --compile hello.plenty -o hello` | Native executable |
| `plenty --backend gcc --emit-object hello.plenty -o hello.o` | Relocatable [application object](#external-build-systems) including Plenty data |
| `plenty --emit-llvm hello.plenty -o hello.ll` | LLVM IR before Clang optimization |
| `plenty --emit-c hello.plenty -o hello.c` | GNU C before GCC optimization |

Both experiments translate reachable Cranelift IR blocks. Inspect the
generated code without installing either compiler. Use `-o -` for standard
output. Check the files with `opt -passes=verify -disable-output hello.ll`
or `gcc -std=gnu11 -fsyntax-only hello.c`. The code references symbols
in a separate data object. Use `--emit-object` with the chosen backend
to get both code and data for external linking.

Native output requires `clang` with opaque-pointer LLVM IR support or
`gcc` with GNU C11 and vector builtins on `PATH` (tested with Clang 23
and GCC 16). The driver compiles at `-O2` by default or `-O0` with
`--fast-compile`. Plenty links the combined object with the packaged
runtime. Use `--verbose` to see the commands. Both experiments bypass
compilation caches.

For [checked serialization](../../stdlib/serial.md), both backends require
the driver's `-fstack-usage` report. Plenty uses the frame sizes from the
object it links. Missing or unbounded measurements stop the build.

The experiments cover dense matches, atomic operations and a subset of
portable vectors. Unsupported instructions fail compilation without a
Cranelift retry. Tail calls may consume stack. Use Cranelift for package
graphs, distribution builds, test hooks, C exports, libraries and `--dump`.

## CPU levels

`--cpu LEVEL` selects the x86-64 instruction set an executable's generated code
may use. `[build] cpu` in [plenty.toml](packages.md#manifest) sets it for a
package or script; `--cpu` overrides it. The levels are the x86-64 psABI's:

| Level | Code generation may use | Startup check also requires |
|---|---|---|
| `x86-64` (default) | SSE2 | nothing: no check is emitted |
| `x86-64-v2` | SSE3, SSSE3, SSE4.1, SSE4.2, POPCNT, CMPXCHG16B | LAHF/SAHF |
| `x86-64-v3` | v2, AVX, AVX2, FMA, BMI1, BMI2, LZCNT | MOVBE, F16C, OSXSAVE, and XCR0 enabling SSE and AVX state |

The list is closed: there is no `native` level, so an executable's instructions
never depend on the machine that compiled it. An unknown level is an error that
lists the valid ones, and a level other than `x86-64` on an AArch64 target is an
error. The default output is unchanged by this feature.

At `x86-64-v3`, Cranelift encodes SSE operations with VEX, uses three-operand
forms, and selects BMI and LZCNT instructions. Optimized code holds
`std.simd.f64x4` and `mask64x4` in one 256-bit `ymm` register each on Linux and
macOS; other `std.simd` shapes stay 128 bits wide, and Windows keeps `f64x4` as
two 128-bit halves because its calling convention preserves `xmm6`-`xmm15`.
Code generation never contracts `x * y + z` into a fused multiply-add, at any
level, so scalar and `std.simd` float results are bit-identical across levels.

Only a function that performs an `f64x4` operation, or inlines one, holds a
256-bit value. A function that only stores four `f64` values, such as a 4-tuple
or an `f64x4` it passes on, compiles as at `x86-64-v2` apart from VEX
encodings. If the backend cannot lower such a function's 256-bit form, the
compiler builds that function again with two 128-bit halves, which gives the
same results; a level never makes a program fail to compile. The
[`--dump`](../02-architecture/dump.md) header of such a function ends
with `simd=rebuilt-narrow`.

A function that holds a 256-bit value executes `vzeroupper` before every call
and return, so the runtime, C code compiled for SSE and other Plenty functions
never run with dirty upper halves, and no 256-bit value is live across a call:
it is spilled. In such a function every float spill slot and register move is
256 bits wide. Arguments and results are at most 128 bits: calls pass an
`f64x4` as they do at other levels. The 256-bit lowering is
a change in Plenty's [Cranelift fork](../../../development/workflow.md#cranelift-and-regalloc2-forks),
not upstream Cranelift.

**Startup check.** Above `x86-64`, the exported `plenty_main` is a trampoline
compiled at the baseline. It calls the runtime's `plenty_rt_require_cpu`, which
reads CPUID (and XCR0 through `xgetbv` only when OSXSAVE is set), before it calls
the program. The runtime's `main` runs only argument capture and stack-overflow
handler setup, both baseline code, before `plenty_main`; fuzz executables reach
the program through the same entry. A CPU without every required feature makes
the program print one line to stderr and exit with status 1 before any Plenty
code runs; nothing traps or aborts:

```text
error: this program requires an x86-64-v3 CPU (missing: fma, avx, avx2, ...)
```

There is no option to skip the check. `x86-64` executables contain no check and
no trampoline.

**Runtime.** The runtime library is compiled once at the baseline and linked into
programs of every level; it does not use instructions above SSE2.

**Libraries.** `--shared-library` and `--static-library` reject levels above
`x86-64`: a library has no entry point to run the check from, and its exports
can be called directly by a host on any CPU. A per-export check, or a load-time
check, is an open question in issue #962.

**Caches and reproducibility.** The level is part of the
[compile cache](../02-architecture/cache.md) keys of functions, program objects
and executables, and of the [build fingerprint](packages.md#build-reuse), so one
cache serves every level without mixing their code. The same sources, compiler
and level produce the same bytes. `--print-target --cpu LEVEL` prints the
target with the level; `--fast-compile` keeps the level.

## Symbols and debug information

Executables and shared libraries are linked with `-Wl,--strip-all`, which
drops the symbol table (`.symtab`, `.strtab`) and any `.debug_*` sections.
Generated code carries no debug information, and on Linux the embedded runtime
archives strip Rust standard-library debug sections and embedded LLVM bitcode
at compiler build time. Stripping leaves the loaded segments unchanged (`size`
reports the same `text`, `data` and `bss`), so it affects file size, not
memory use or speed.

Nothing reads these sections at run time. Trap reports find the failed check
through the compiler's site and trap-instruction tables, which the linker resolves as
relocations, not through symbols; the runtime prints no backtraces. A shared
library keeps its dynamic symbol table (`.dynsym`), so its exports and
`--verify-interface` are unaffected, and its embedded `.plenty.interface.*`
metadata is not a debug section.

`--no-strip` omits `-Wl,--strip-all` for `--compile` and `--shared-library`;
`plenty build` and `plenty run` accept it too. It keeps `.symtab`, `.strtab`,
and any `.debug_*` sections supplied by additional linked native objects (pure
Plenty builds on Linux have no runtime `.debug_*` sections). For single-file
compilation with `plenty` or `plentyc`, `--fast-compile` and `--no-strip` may
appear in either order before or after `--compile FILE`, including between the
mode and filename. Use `--no-strip` to inspect an executable with `nm`,
`perf`, or a debugger, or to split symbols and debug information into a
separate file:

```text
plenty --compile --no-strip app.plenty -o app
objcopy --only-keep-debug app app.debug
objcopy --strip-all --add-gnu-debuglink=app.debug app
```

`--fuzz` targets, `plenty test` executables, and explicit `--test-hooks` builds
are never stripped: they run
and are debugged where they are built. Static libraries are archives of
unlinked objects, so the final link decides; `--emit-object` likewise leaves
stripping to the external link (see below). In the Rust API,
`CompileOptions::strip` is `true` by default.

Stripping is part of the linker's deterministic output and does not change the
reproducibility contract below; package build fingerprints include it.

## Size budgets

`tests/test_executable_size.rs` fails when an empty program or a hello program
grows past its stripped-file or `.text` budget. The measurements and current
limits live beside `BUDGETS` in that file. x86-64 and ARM64 have separate limits,
as do ordinary runtimes and the `runtime-checks` feature's allocation accounting.
Compare both sizes: linker layout and segment alignment can increase the file
without increasing its code. ARM files with a separate read-only LOAD segment
after executable code and 64 KiB segment alignment use a separately measured
file-size budget. Compact layouts keep their smaller file limits, and both
layouts keep the same `.text` limits.

A failure preserves the measured executable, source, and `layout.txt` in the
directory printed by the test. The report records sizes, section offsets,
segment alignment, ELF producer comments, runtime-checks mode, Git revision,
and available toolchain versions. Missing version commands are recorded rather
than preventing artifact retention. Set `PLENTY_SIZE_ARTIFACT_DIR` to a dedicated
directory to retain successful measurements too; each sample gets its own
subdirectory. CI uploads these samples as `executable-size-ARCH-shard-N`
artifacts with seven-day retention, so comparisons can use the actual runner
ELFs. Failed Linux release builds also upload their samples as
`release-size-evidence-TARGET` artifacts with fourteen-day retention. Local
failures and explicitly requested samples remain until removed.
Tool versions queried during the test describe the current environment;
ELF producer comments can identify the actual linker (mold and lld record
their versions there).

The same file checks, for each `std` module with runtime native code, that
hello links none of that code, that importing any `std` module links none of
it, and that a program calling the module does link it. Its `NATIVE_MODULES`
table names each module, a program, and the symbols that prove the code is
linked: the module's [entry symbols](../02-architecture/runtime.md#entry-symbols)
and, for a vendored library, part of its symbol names. A new native wrapper
adds a row. Raising a budget is a reviewed change that records the new
measurement beside `BUDGETS`.

## Reproducible artifacts

Generated code uses the original x86-64/SSE2 baseline or generic ARMv8-A,
regardless of the compiler machine's CPU extensions. ARM does not require
optional LSE, SVE or crypto instructions. `--print-target` reports the native
triple and CPU baseline. Reproducibility applies within one target and fixed
toolchain; artifacts from different architectures have different bytes.
With the same compiler binary, source tree, module contents, and options,
application objects and extracted runtime artifacts are independent of source
directory, output name, time, user, and code-generation worker count. Static
archives use deterministic member timestamps, owner IDs, and modes.

Executables and shared libraries additionally depend on the linker driver,
its options, startup objects, and native libraries. Automatic selection makes
the available linkers and driver environment inputs too: pin the linker for
reproducible builds across machines. Package build fingerprints include the
automatically selected linker name. Different versions of the same tool still
require a clean rebuild after changing the native toolchain. Determinism is
checked with the locally selected toolchain; other linker implementations are
separate inputs. A program that reaches a [native engine](engines.md) also
depends on the engine's directory, which ordinary output records in `RUNPATH`.
[Distribution output](distributions.md) instead uses only `$ORIGIN` and copies
the selected engines and their notices.
Rebuilding the compiler also depends on rustc and its precompiled standard
library. Runtime compilation remaps project, output, and sysroot source paths;
it cannot rewrite paths already compiled into the Rust standard library.
Changing the compiler or any of these toolchain inputs can change output bytes.

Paths and arguments are passed directly, without a shell, expansion, or word
splitting. There is no `CC` environment override. The linker driver must accept
object/archive inputs, Unix native flags, and `-o OUT`; GCC and Clang do. Drivers
with different conventions need a wrapper. Choosing a driver does not expand
target support. Failures report its identity, status, and diagnostics.

## External build systems

`--emit-object` exports `plenty_main`. The default Cranelift backend needs no
linker for this step. Normally link one
application object, followed by the runtime archive extracted from the same
compiler build and its native arguments, one per line in `link-args.txt`. The
first argument is `-Wl,--gc-sections`. The object puts each function and data
object in its own section, so the linker drops every function `main` cannot
reach, including the unused functions of imported `std` modules, and then the
runtime code only they call, such as the [`std.crypto`](../../stdlib/crypto.md)
hashes, the [`std.compress`](../../stdlib/compress.md) codecs and the
[`std.tls`](../../stdlib/tls.md) stack. The
runtime supplies C `main`. `link-args.txt` lists only what linking requires,
so it does not strip; add `-Wl,--strip-all` (or `-s`) to match `plenty
--compile`. Neither object emission nor runtime extraction needs
Cargo or rustc on `PATH`.

Ordinary Plenty functions, including `pub` functions, use private symbols and
calling conventions. Application object output does not expose a C library API
or provide separate Plenty module compilation by default; use a library build
for exports, or opt into [executable callbacks](../../facilities/04-interop/exports.md#executable-callbacks)
with `--executable-exports NAME`. The latter also writes `NAME.h` beside the output.

For compiler-linked callback executables on Linux, an unused adapter does not by
itself require an optional [engine](engines.md). With the default `cc` driver,
the compiler follows relocations from `plenty_main`, retained metadata and symbols
referenced by explicit ELF relocatable `.o` inputs. It counts even references in
unused native object sections, including direct engine imports. With a custom
driver, archives, linker flags, scripts or other opaque inputs it conservatively
counts **all** application globals as possible roots. These cases can require an
engine the final binary would otherwise omit. Native dependencies hidden inside
opaque inputs remain the native caller’s responsibility.

For native Rust support, do not combine independently bundled Rust staticlibs:
Rust standard-library/global allocator definitions can collide. Build **one**
Cargo staticlib depending on `plenty-runtime` with its `executable` feature and
the selected native libraries in one graph; its C main forwards to
`plenty_runtime::main(argc, argv)` (native symbol `plenty_runtime_start`). Link
that archive and the Plenty object using `cc` and rustc's `--print native-static-libs`
requirements, not the compiler's bundled runtime or panic-handler redirects.
The Cargo runtime includes the same SQLite/Brotli configuration and embedded
application allocator/startup selection. Its normal Rust panic behavior is kept;
upstream OOM/panics are not made recoverable. Use the matching compiler/runtime
source revision. This is source/toolchain integration, not an installed-runtime
ABI or distribution guarantee.

On Linux GNU x86-64, `scripts/link_native_executable.py` builds the support
crate using `cargo rustc --locked` and links the reported archive and ordered
native arguments. It matches the manifest and library target in Cargo’s JSON
output, including for cached builds and non-default target directories. Set
`EXPECTED_GUARD` from the native caller’s reviewed ownership contract, **not**
from the header just built. The optional `--require-contract` uses the GNU
linker’s `--require-defined` so even a callback whose C prototype has not
changed cannot run with a different contract.

```sh
plenty --emit-object app.plenty --executable-exports app -o build/app.o
python3 scripts/link_native_executable.py --manifest-path support/Cargo.toml \
    --lib-name native_support --require-contract "$EXPECTED_GUARD" \
    build/app.o -o build/app
```

`--features`, `--release` and `--target-dir` apply to the support build;
additional native objects can follow `build/app.o`. This is an explicit final
link, not automatic support-crate discovery from imports.

The Rust API exposes `CompileOptions`, executable compilation with options,
`compile_source_to_object`, `compile_file_to_object`, and `emit_runtime`. Runtime
extraction returns archive and argument paths/values for build-system integration.
