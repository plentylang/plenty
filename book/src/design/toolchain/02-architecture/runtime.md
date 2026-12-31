# Runtime packaging

`plenty-runtime` is a Rust workspace crate using the standard library. Its
vendored dependencies include the RustCrypto crates behind
[`std.crypto`](../../stdlib/crypto.md#supply), zlib-rs behind
[`std.compress`](../../stdlib/compress.md#supply), rustls and its ring provider
behind [`std.tls`](../../stdlib/tls.md#supply), SQLite's C amalgamation behind
[`std.db.sqlite`](../../stdlib/sqlite.md#supply), and siphasher for
[collection hashing](collections.md#hash-storage).
Its private C ABI accepts fixed-width scalars and pointers to typed
storage. Generated code supplies valid initialized fields, bounded immutable
metadata, and checked ownership transfers; Rust owns buffers and narrowly scoped
unsafe operations handle raw storage, packed pointers, counts, and callbacks.
Native helpers returning a pair of 64-bit words follow the target C ABI. On Windows x64 the caller passes a pointer to the 16-byte result before the ordinary arguments. Linux and macOS targets return the pair in registers.

The compiler build invokes the selected rustc directly for Cargo's target,
avoiding recursive Cargo invocation and build-lock contention. It builds optimized
ThinLTO, abort-on-panic Rust static runtime archives (`libplenty_runtime.a`,
`libplenty_library_runtime.a`, and on Linux `libplenty_profile_runtime.a`) plus
shared pure-C static archives (`plenty_sqlite`, `plenty_brotli`,
`ring_core_0_17_14_`, and on Linux x86-64 the `plenty_bigint_*` vector kernels),
staging them in `lib/plenty/` beside `bin/`. Pure-C archives are kept separate so
they are not duplicated across runtime variants, and every file in `lib/plenty/`
is verified against its build-time SHA-256 digest before linking through a `cc`
driver. Runtime source and the Rust toolchain are not needed by an installed
compiler.

Direct native dependency builds use the pinned `cc` crate through
`plenty-runtime/native/cc_build.rs` for target compiler and archive selection.
SQLite and Brotli use native C options; ring selects its upstream assembly for
the target OS and architecture, including pregenerated COFF objects on Windows
x86-64. The GNU archive-symbol parser and panic-symbol redirects are Linux-only.
The standalone build-tool and source-selection tests do not by themselves
establish a working native compiler port.

Standard library Plenty sources live in `stdlib/` beside `bin/` (discovered
relative to the compiler executable, or through `PLENTY_STDLIB` /
`PLENTY_SYSROOT`). `std.math` is parsed and checked as an ordinary module, with a
stable toolchain identity; it is never loaded from the user's source root. Its
algorithms and error policy remain Plenty code, while numeric methods supply
IEEE/platform primitives. See the [standard library](../../stdlib/index.md) and
[the math contract](../../stdlib/math.md).

The application archive supplies C `main`, calling `plenty_main`. A separate
library archive omits both startup and that dependency. For an opt-in unified
Cargo native support archive, the runtime's `executable` feature selects the
same embedded application configuration and exposes startup as
`plenty_runtime_start`; the support crate's C main forwards to that routine.
[External native builds](../01-building/linking.md#external-build-systems)
use exactly one Cargo graph instead of combining separately bundled Rust
staticlibs. Shared-library export
maps hide runtime symbols. Both archives are built with the compiler.

Native emission validates the native target triple,
Cranelift's ISA and pointer type, and the packaged runtime target. Current layouts
depend on 64-bit pointers, 128-bit slots, little-endian metadata, the native C ABI
and fixed descriptor offsets. Cranelift names both Linux C conventions SystemV;
on AArch64 this implements AAPCS64, including aligned `u128` register pairs.
Ordinary Plenty functions keep the private Tail convention, with native adapters
at foreign boundaries. Layout assertions and native tests protect these
boundaries; selecting a linker does not validate a new platform.

## Target identities

The compiler's private `src/target.rs` module owns the admitted target table:
triple, architecture, OS, object format, pointer width, byte order and CPU
baseline. Frontend target facts and binary compatibility checks consume that
description. Tool discovery and command execution remain in `toolchain`;
target facts do not own compiler state or runtime OS services.

Cargo's `HOST` runs the build script; Cargo's `TARGET` identifies the compiler
executable's host. Those may differ when cross-building the compiler. Native
Plenty compilation requires the compiler host, packaged runtime and requested
program target to match. That check preserves cross-building the compiler
without offering cross-compilation through an installed Plenty compiler.
The target table includes both GNU/Linux targets plus experimental
`aarch64-apple-darwin` and `x86_64-pc-windows-msvc` paths. Experimental emission
uses AppleAarch64 or WindowsFastcall at C boundaries, Mach-O or COFF objects,
and native linker syntax. Mach-O interface records have aligned length frames
so combined metadata sections retain each library. These paths are being
qualified in native CI; they are not new release guarantees. See
[platform support](support.md).

## Runtime OS boundaries

The runtime keeps its compiler-facing ABI independent of native handles.
`threads` stores the native thread identity in one opaque word and delegates
creation and joining to Unix pthread or Windows HANDLE implementations.
Cancellation tokens keep their wake resource behind the native module; Linux
uses eventfd. Other systems retain the existing unavailable-readiness-wake
result, while ordinary token waiting uses the shared condition variable.

The generated mutex fast path remains the same atomic state protocol. Its
contended wait and wake operations use Linux futexes, Windows address waits,
or public pthread primitives on macOS. The macOS implementation shares static
parking storage and broadcasts on wake, avoiding private Darwin ulock APIs
and per-mutex allocations. Unrelated contended mutexes can wake together;
performance under heavy contention still needs native measurement.

Signal register access is selected by OS and architecture. Darwin's machine
context is a pointer to a separate record; Linux's is inline. The POSIX trap
and stack-overflow handlers use native errno access and signal conventions.
macOS stack exhaustion can arrive as SIGBUS or SIGSEGV, and its alternate
stack reservation accounts for Darwin's larger minimum. Existing host handlers
retain their signals. Windows uses vectored exception handlers and a per-thread stack guarantee.
Only registered checked-trap addresses are redirected; unrelated exceptions
continue through the host chain. Library threads do not install these handlers.

Resident-library loading also has native backends. POSIX uses libc's native
loader flags; Windows uses UTF-16 paths, native symbol lookup and module pinning.
The Windows byte-path boundary accepts UTF-8 and rejects invalid byte sequences;
it does not yet represent filenames containing unpaired UTF-16 surrogates.
Closing a lookup lease preserves the resident-code contract.

These boundaries and experimental output paths do not establish macOS or
Windows standard-library parity or release support. The native qualification
workflow tests synchronization separately so failures elsewhere in the runtime
do not prevent exercising these primitives. Native Windows exception subprocess tests pass in CI. Object
and linker support, actor recovery, OS services and end-to-end Plenty execution
remain qualification requirements in the [portability plan](../../../backlog.md#b18--macos-and-windows-implementation-sequence).

## Entry symbols

A standard module's native code is reachable only through its own entry
symbols. Generated code calls each runtime operation `N` through its own
exported function `plenty_op_<N>(arguments, descriptor, site)`; no dispatcher
shared between modules takes an operation number. `--gc-sections` keeps only the
entries a program calls and the code they reach, so a program that never
calls `std.net`, `std.process`, `std.crypto`, `std.compress`, `std.tls` or
`std.db.sqlite` links none of their runtime code. A dispatcher shared by
several modules would keep every module it reaches (issue #501). `hello world`
calls two entries. `BUDGETS` in `tests/test_executable_size.rs` bounds the
size of `hello world` and an empty program, and `NATIVE_MODULES` there checks
this for every module with native code; a new module adds a row there (see
[size budgets](../01-building/linking.md#size-budgets)).

The argument block has three 16-byte input slots at offsets 0, 16 and 32,
the result at 48, and further operands at 64 and 80. Most operations
initialize the first three words, padding omitted inputs with zero.
Box and allocator entries with a declared shorter prefix initialize only
that prefix. Offsets 64 and 80 hold actual fourth and fifth operands.
The result and spare words may be uninitialized. Runtime handlers must
avoid reading spare words even if an optimizer would discard the value.

The compiler and runtime share the prefix and scratch counts in
`plenty-runtime/src/collection_opcodes.rs`. Code generation checks its actual
native operand count against that contract, including hidden operands such as
a column field index. The runtime reads only the declared inputs and
supplies zero for unused elements of its local operand array. Adding a native
operation with more than three operands requires updating this shared contract.
No extra caller stores initialize spare words. Each entry inlines its constant
operation number and handler, so the operand count and handler selection fold
away rather than adding a runtime arity lookup.

`plenty_control`, `plenty_executor` and `plenty_channel` keep an operation
number. Each serves one facility (cancellation tokens, executors and channels
respectively), so a program that does not use it does not reach it.
Narrow helpers such as `plenty_list_len` and `plenty_text_find` take their operands in registers;
see [narrow native helpers](collections.md#narrow-native-helpers).

Boxed callable owners use an adapted box layout: a destruction header, concrete
content descriptor at byte 16, shared-call adapter address at byte 24, and typed
content slot at byte 32. A plain box has only the header before its content;
see [box destruction](memory.md#box-destruction). Runtime operation 128 consumes an environment,
allocates its box, and returns `Result`; failure drops the concrete content.
Erased descriptors use kind `J` for managed ownership and opaque formatting, while
the heap prefix retains the concrete box descriptor for relocation and cleanup.

Protocol objects reuse this prefix with a static method-table address at byte
24 and descriptor kind `j`. Each table entry is an adapter receiving a reference
to the same concrete payload slot. Mutable signatures preserve exclusive loans
in typed IR. Symbol requests intern tables by their ordered adapters, with native
function relocations resolved in deterministic emission order. Reachability
includes every adapter and its concrete method. Concrete descriptors retain
relocation and destructor behavior independently of the erased public type.

## Stack overflow

An executable exhausting its stack reports `error: stack overflow` on standard
error and aborts with `SIGABRT` (shell status 134). This applies to its main,
scoped-worker, and executor-worker threads. It does not unwind destructors or
context exits. Libraries leave signal handling to their host and register no
alternate signal stack on threads they create.

Executable startup installs a `SIGSEGV` handler unless one already exists. Each
thread reserves an alternate signal stack in its own entry frame—16 KiB on
x86-64 and 64 KiB on AArch64 (which saves larger register contexts)—and removes
it on return without heap allocation or mapping. Startup checks the runtime
page size and kernel minimum signal-stack size first; if the reserved stack is
too small, the default signal behavior remains. ARM qualification covers 4 KiB
pages.

Generated frames larger than one page probe each page:

- **Fault matching:** The handler recognizes a data fault below the entry frame and at most one page below the faulting stack pointer.
- **AArch64 loop probes:** Because loop probes leave `SP` unchanged, the compiler registers their store addresses in the read-only trap table (except in [explicit executable callback mode](../../facilities/04-interop/exports.md#executable-callbacks), which probes without registering these diagnostics). At registered addresses, the handler checks the negative probe offset in `x16` against the frame size in `x17` to compute the stack frontier.
- **Limits:** Other faults, and foreign code that skips stack pages, keep the default signal action. Stack sizes and core-file policy follow system limits.

## Rust panics

A Rust panic in the runtime is a runtime defect, not a Plenty error. An
executable reports it as `error: internal runtime panic at FILE:LINE:COLUMN:
MESSAGE` on standard error and aborts with `SIGABRT`, without unwinding or a
backtrace. A failed Rust allocation reports `error: memory allocation of N bytes
failed` and aborts, unless an actor handler contains it as a trap or it
happens inside a reserved arena call, which returns an error instead: see
[RSA allocation](../../stdlib/crypto-keys.md#allocation-and-key-material).
Plenty's own traps and errors are unaffected.

std's panic handler would link its panic hook and backtrace symbolizer into
every executable, even with abort-on-panic. The application archive's link
arguments therefore redirect std's `rust_begin_unwind` and
`__rust_alloc_error_handler` to the runtime's handlers with `-Wl,--defsym`, and
`--gc-sections` drops std's versions. Measured on 2026-10-26, hello world's
`.text` is 69 KB with the redirect and 271 KB without it. Libraries keep std's
handlers, since their host links them.

## Trap sites

An operation that can [trap](../../language/08-errors/02-allocation-and-traps.md)
passes its runtime helper a pointer to its source position. Positions are
sixteen-byte records (line, column, the offset to a length-prefixed file
name, and the caller field described below) in one read-only table per
object. Each function numbers its own records, deduplicated by position and
provenance, so its IR is built on any thread with the offsets known; the
thread placing the function appends them to the object's table and carries
the function's base offset in its relocation, and file names follow all the
records, each named once. The module loader supplies provenance;
a filename that resembles a standard module cannot acquire it. File names
are relative to the source root, which keeps objects
[independent of the source directory](../01-building/linking.md). The table
is a local symbol with no relocations, so each Plenty library in a program keeps
its own.

### Inline checks and trap table

Inline checks (integer overflow, division by zero, shift counts,
float-to-integer casts, `unwrap`) branch to a cold trap block shared by checks
of one kind at one position. Neither check form adds a helper call on the
passing path:

- **Trap-table mode (ordinary executables):** The cold block emits a single x86 `ud2` or AArch64 `udf` with a distinct Cranelift trap code, mapped in an object-local trap table of linker-resolved 32-bit offsets (no PIE relocations; pages stay unread until a trap fires). `plenty_main` registers the table and installs a `SIGILL` handler on the alternate signal stack (preserving any existing `SIGILL` handler's `SA_ONSTACK`, `SA_RESTART`, and mask for unrelated signals). On a listed address, the handler resumes into the check's C helper with the site record (restoring a call-compatible stack on x86, or PC, aligned SP, and argument registers on AArch64). Only functions reachable from exports and destructors appear in the table, preserving linker section GC.
- **Direct-call fallback:** Used after a function's 247 trap codes are exhausted, and for every check in libraries, `--fuzz` builds, and [explicit executable callback builds](../../facilities/04-interop/exports.md#executable-callbacks). Callback builds omit the startup trap table so it cannot root unused callback or destructor bodies past section GC; live references and type metadata retain needed bodies through ordinary relocations.
- **Constant checks:** When a check's condition folds to constant false (such as the zero test in `x // 10` or shift count in `x >> 13`), no branch or trap is emitted in debug or release builds.
- **Collection helpers:** Helpers that check an index, key, range parameter, or separator receive the site pointer as an argument (operations write their result at a fixed offset in the argument block to free an argument slot). Non-trapping operations and iteration reads pass null. The runtime reads the site record only when a trap fires and formats directly to stderr.

### Contained reports

A trap that ends the process writes its report with ordinary blocking writes.
One that an [actor](../../stdlib/actor.md#traps) contains must not wait, since
the worker runs other actors. `plenty-runtime/src/trap_report.rs` formats it
into a stack buffer and takes no lock:

| Standard error | Write |
|---|---|
| Regular file | `write` |
| Socket | `send` with `MSG_DONTWAIT` |
| Pipe or terminal | `pwritev2` with `RWF_NOWAIT` |
| Pipe or terminal without `RWF_NOWAIT` support | A nonblocking reopen through `/proc/self/fd`, else `poll` then `write` |

`O_NONBLOCK` is not set on the descriptor itself because other processes can
share it. Only the last fallback can wait, when another writer fills the pipe
between the two calls. A reporting thread would need a stack and a queue, and
would lose reports at exit.

### Std caller context

When an object embeds `std` functions, user calls into `std` save and restore a
thread-local pointer to the nearest user call site unless analysis proves the
context is unnecessary. Site records are immutable, so the context allocates
nothing; it identifies a call site, not a stack trace.

- **Context-free callee proof:** User calls skip saving/restoring when a transitive proof shows the callee never reads the context. Eligible operations are non-trapping native ops, branches, enum/class ops whose cleanup runs no compiled code, allocation and fallible byte-to-text conversion (errors do not read diagnostic context), and direct calls to other proven functions (including recursive components where every op and call qualifies). Unknown ops, indirect calls, generators, trapping ops, and code-running cleanups remain conservative (issues #750, #948).
- **Inlined `std` body proof:** An inlined `std` body also omits the context scope when only its own trap sites read it, rewriting those inlined records to name the user call site directly (issue #842). It may call proven context-free helpers, form borrowed views, and release code-free owners, but not helpers that can trap. Loops stay outside both proofs.
- **Caller field encoding:** `0` in user code, `1` in `std` code that reads the thread-local caller, or the signed byte offset to the user caller's record in the same table.
- **User-side saves:** Required around generator advancement, collection callbacks, and cleanups that may run compiled code (class `__del__`, generators, closures, channels, executors). Pure-runtime releases (strings, byte buffers, and records/boxes/collections of only those) skip it (issue #750). Direct user-to-user calls need no save; tail calls transfer the pointer without retaining the discarded frame.
- **Std-side and runtime saves:** `std` saves/restores only around indirect calls and direct calls that may alter the context (user tail-calls into `std`, indirect tail calls, generators, or functions without Plenty source). The runtime restores context after destructors, generator resumptions, and sort-key comparisons.
- **Formatting and threads:** A `std` trap prints its own site plus a caller note; user traps ignore the context. Worker threads start with no caller, and executor jobs clear it between jobs.

A null site prints the message alone. Stack overflow, the token front end, and
runtime contract failures such as a library object from another loaded instance
have no site.

## Validation

Native tests and compile-time layout assertions check public helper signatures
and private layouts. Miri exercises runtime storage with exposed-provenance
semantics for packed pointers; it cannot execute generated Cranelift code.
`runtime-checks` enables allocation counting and failure injection. Allocation-free
markers count successful allocations on the calling thread and keep a separate
baseline for each thread; failed attempts do not count, and failure injection is
also thread-local. Live-heap checkpoints count
bytes across the process, so workers must be idle or joined and any retained
worker storage counts toward the checkpoint's allowance. All workers and their
results must be cleaned up before the final allocation-balance check. A relocated
compiler test rejects per-program C/Rust runtime compilation.
The [runtime contributor guide](../../../runtime.md) lists validation commands.
