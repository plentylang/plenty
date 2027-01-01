# Completed compiler performance and SIMD work

[Completed-work index](../completed-work.md) · [Remaining work](../backlog.md)

These are delivery/investigation records, not current benchmark guarantees or
an optimization queue. Workloads, methods and current measurements belong to
[profiling](../development/profiling.md); remaining B19/B23/B74 scope belongs
only to the [backlog](../backlog.md).

## Application profiles

B17/B19 (issue #1143) delivered [`plenty profile`](../design/toolchain/01-building/commands.md#application-profiles)
for Linux. Native runs report allocation requests and UTF-8 text copies by
source position, aggregate joined workers and compare totals against a saved
JSON profile. The compiler links a separate profiling runtime for this command.

On x86-64 Linux, 500,000 iterations summing `len(source[:8]?)` over the
literal `"0123456789"` added 500,000 allocations, 20 MB requested and 4 MB
of copied text. Summing `len(&source[:8])` added none. Both produced
4,000,000. Median loop CPU time rose from 19.30 to 26.90 ms for owned
text and from 10.16 to 12.76 ms for borrowed text with profiling enabled.
These are local overhead measurements on a busy machine, using C `clock()`
on one pinned CPU, three runs of 17 samples per variant, discarding the
first sample of each run. They exclude compilation and report writing.

## Native-width class fields

B19 delivered [naturally aligned class fields](../design/toolchain/02-architecture/values.md#class-field-layout).
An ordinary list adds a 16-byte slot to each record. Smaller rows reduced
scan times in all three cases.

| Fields in declaration order | Record bytes | List stride in bytes | 64 scans, original → layout only (ms) |
| --- | ---: | ---: | ---: |
| `bool, i8, u16, f32, i64` | 80 → 16 | 96 → 32 | 30.0 → 5.6 |
| `i64, i64` | 32 → 16 | 48 → 32 | 12.2 → 6.0 |
| `u8, i64, u8` | 48 → 32 | 64 → 48 | 19.0 → 10.9 |

The copy speedup came from skipping a second field walk. List insertion
already relocates inline payloads, so records without owned children need
no further copying. Changing the layout alone made copies slower in these
measurements.

| Fields | 16 copies and drops, original (ms) | Layout only (ms) | Skip second walk only (ms) | Both (ms) |
| --- | ---: | ---: | ---: | ---: |
| `bool, i8, u16, f32, i64` | 469 | 555 | 145 | 141 |
| `i64, i64` | 289 | 299 | 121 | 116 |
| `u8, i64, u8` | 351 | 386 | 122 | 129 |

Each run built 250,000 rows before timing, read the last row of each
copy and summed one `i64` field per scan. All checksums matched. Times are
local medians of eight runs after warmup on one pinned x86-64 CPU. Each
build ran twice in each position in the four-build sequence.

See [remaining layout work](../backlog.md#remaining-performance-work).

## Inline text in records

B19 (issue #1146) kept the seven-byte inline limit. The
[layout experiment](../development/profiling-allocation-results.md#inline-text-in-records)
compares 7, 15 and 23 bytes with borrowed access. A 15-byte payload fits
the measured list field slot but would widen the value passed to functions.
A 23-byte payload also increases the stride of every row in the prototype.
For 200,000 copies of a shared 96-byte label the seven-byte layout needed
one text block. Applications can avoid constructing an owner per field by
borrowing or retaining an existing owner.

## Parallel imported-module parsing (issue #1114)

Re-measuring the frontend under `mimalloc` after lazy embedded `std` lowering
showed imported-module reading and parsing taking 32–37% of `std`-heavy and
multi-module builds, with the glibc-era lowering slowdown gone on `std`-heavy
programs. `Loader` now prefetches reachable imported modules in breadth-first
waves on up to four worker threads (`MAX_PARSE_WORKERS = 4`), scheduling
known-large standard modules first and borrowing embedded `std` sources without
copying, while the serial DFS walk consumes pre-parsed ASTs in exact source
order so module order, program-cache inputs, cycle checks, and diagnostics are
independent of the worker count. Speculative parallel body lowering
(`claude/issue-59-lowering`) remains unadopted (see
[Compilation timings](../development/profiling-compilation-results.md#2026-12-22--parallel-imported-module-parsing-under-mimalloc-issue-1114)).

Measured in paired alternating runs on x86-64 Linux (release compiler,
8 physical cores unless noted, 2026-12-22, byte-identical emitted artifacts on
emission/compile runs):

- **12-module `std`-heavy probe** (36 transitive modules, 28,857 lines):
  `--check` 86.0 → 68.5 ms (-20.4%, RSS +6.0%), `--emit-object` 86.0 → 68.7 ms
  (-20.1%, RSS +3.0%), `--compile` 121.2 → 105.9 ms (-12.6%, RSS +2.2%).
- **Single broad import (`std.http.server`)**: `--check` 33.5 → 30.8 ms
  (-8.0%, RSS +5.7%), `--emit-object` 35.6 → 31.1 ms (-12.6%, RSS -0.2%).
- **Multi-module edits** (`scripts/bench_module_edits.py`, 10 modules × 100
  functions + `std.http.server`): uncached `--emit-object` 51.3 → 46.4 ms
  (-9.6%, RSS +0.8%); warm `body`/`interface`/`generic` edits -8.9% to -12.7%
  (RSS +1.1% to +2.5%).
- **20-module user program** (80,000 lines, all bodies lowered): `--check`
  420.2 → 375.7 ms (-10.6%, RSS +1.3%), `--emit-object` 711.1 → 674.6 ms
  (-5.1%, RSS +3.9%; on 16 hardware threads 679.8 → 645.8 ms, -5.0%,
  RSS +1.8%).

## Cached builtin sums and compact `Nominal` / `Ty::clone` (issue #1113)

Parameterless builtin sums (`Failure`, `AllocError`, `Result[(), AllocError]`,
`Trapped`, `ThreadError`, `RecvError`, `RecvTimeoutError`, `SelectError`,
`PoolError`, `FutureError`, `PoolMapError`, `LoadError`, `DataError`,
`CStrError`, `IoError`, `ParseError`, `RangeError`) are cached in `OnceLock<Ty>`
so callers share each `EnumType` and its populated layout/fact caches;
parameterized builtin error constructors also build their `EnumType` directly
without cloning temporary template sums. `Nominal<T>` moved to a single 8-byte
`Arc`-backed entry (down from 56 bytes, shrinking `Ty` from 64 to 24 bytes and
cutting nominal clone/drop to one atomic refcount update; `Owned` entries hold
the slot `Arc` directly and cache their weakened entry in `OnceLock`). Structural
children (`TyArc`, `CallableSig`, `ProtocolType`) track `has_weak` in O(1) so
strong `Ty::clone` shares storage without recursive tree scans, and local sums
with no table edges stay shared across `weaken()`.

Measured in interleaved runs on x86-64 Linux (release compiler, 2026-12-22):

- **`compile_bench --workload check`** (1,000 units / 40,003 lines, 5×5
  interleaved): median fell from 262.2 ms to 244.2 ms (-6.9%), peak RSS fell
  from 107.2 to 96.3 MiB (-10.2%), and `perf stat` recorded -4.4% instructions,
  -3.8% cycles, -5.6% branch misses, and -9.9% L1 data-cache load misses.
- **`compile_bench --workload scale`** (4,000 units / 160,003 lines, 3×3
  interleaved): median fell from 1,215.2 ms to 1,148.6 ms (-5.5%), peak RSS
  fell from 347.6 to 321.4 MiB (-7.5%).
- **`compile_bench --workload aot`** (1,000 units, `PLENTY_CACHE=off`, 3×3
  interleaved): median fell from 326.9 ms to 313.9 ms (-4.0%), peak RSS fell
  from 125.6 to 119.3 MiB (-5.0%).
- **12-module `std`-heavy probe (`--check`)**: `perf stat` recorded -5.9%
  instructions, -12.7% cycles, -11.3% L1 data-cache load misses, and -1.9% peak
  RSS (49.3 to 48.4 MiB), with byte-identical `--no-cache --compile` output.

## Lazy embedded std lowering (issue #1112)

Concrete functions and concrete class or enum methods from embedded `std`
sources now register their signatures, defaults, ceilings, constants, foreign
boundaries and AST-derived `returned_fields` up front, then park their bodies
until lowered code references them along any reachability edge (or ahead of the
queue when resolving an inferred generator return). Compiled definitions are
sorted back into declaration order after the lowering queue drains, and a unit
test eagerly checks all concrete bodies across every embedded `std` module.

Measured across 7 interleaved runs on x86-64 Linux (release compiler,
2026-12-22):

- **12-module `std`-heavy probe** (`std.http.server`, `std.http.client`,
  `std.db.sqlite`, `std.json`, `std.csv`, `std.toml`, `std.markdown`,
  `std.xml`, `std.url`, `std.regex`, `std.time`, `std.text`): `--check`
  median fell from 206.6 ms to 88.4 ms (-57.2%; peak RSS 73.2 to 49.6 MiB),
  and `--no-cache --compile` fell from 254.5 ms to 135.5 ms (-46.8%; peak RSS
  94.9 to 72.7 MiB) with a byte-identical 145,888-byte executable. Under
  `PLENTY_PROFILE=1`, `frontend::lower` fell from 147.9 ms to 41.7 ms
  (`lower_function`: 2,372 calls / 101.5 ms to single-digit calls;
  `ownership::check`: 2,381 calls / 38.8 ms to single-digit calls).
- **Multi-module edits** (`scripts/bench_module_edits.py`, 10 modules × 100
  functions, `import std.http.server`): uncached `--emit-object` fell from
  95.0 ms to 57.0 ms (-40.0%) and body/interface/generic edit rebuilds fell
  from 96.0–96.9 ms to 59.0–60.9 ms (-36.6% to -39.1%; peak RSS ~52.3 to
  45.5 MiB). The scalar control (`--import-std ""`) showed no regression
  (26.1 to 25.8 ms uncached; 27.0 to 26.4 ms body edit).

## B19 — Borrowed dictionary probes

[Dictionary lookup](../design/facilities/01-builtins/dictionaries.md#lookup-and-removal)
hashes borrowed text and byte ranges in place for membership, copied values
and shared or exclusive value loans. Probes compare the original bytes with
stored keys and never construct a temporary key.

## Type-checking arithmetic operator overloads (issue #1056)

Checking a candidate used to copy the whole function table, even to borrow an
ordinary local. Candidate checks now share the table until a write, such as a
generic specialization. Once an operand has a viable match, the compiler
skips candidates with a strictly lower rank and still checks ties for
ambiguity.

On the issue reproducer with 500 other functions and 200 class-to-class
additions, median release-compiler check time fell from 9.86 to 8.02 ms with
one hook and from 12.43 to 8.15 ms with two. These were 20 interleaved checks
per version on one x86-64 CPU with the compiler cache disabled.

## Direct regex span searches (issue #1017)

Complete short ASCII literal sets return matches from the packed filter.
Greedy single-byte delimiter pairs scan for the two delimiters on validated
text. Both paths reuse cursor scratch and count scan work. Patterns with
subgroup captures or assertions still use the general matcher. Delimiter
matching on raw bytes retains strict UTF-8 decoding.

The [regex-redux benchmark](../development/benchmarks-game/regex-redux.md)
matches the pinned Rust reference byte for byte. At FASTA size 5,000,000,
serial and parallel runs retire 17% fewer instructions. The remaining gap
is 2.32× Rust's instruction count. Compiling the serial program takes 3.8%
more instructions. The regression tests compare spans, splits and replacements
and check cumulative budgets, false candidates, UTF-8 boundaries and malformed
bytes. Phase measurements are in `experiments/regex/README.md`.

## Regex match iteration (issue #1016)

Bulk regex operations reuse one borrowed byte view and carry the next match in
matcher scratch. Public cursors still check the regex and start offset. Search
internals return work exhaustion directly and wrap it as `RegexError` when it
reaches a public call. At FASTA size 5,000,000, both Plenty variants of
[regex-redux](../development/benchmarks-game/regex-redux.md) retire about 35%
fewer instructions with identical output to the pinned Rust reference. The
reference still scans the dense patterns in fewer instructions. Phase
measurements and the rejected first version are in `experiments/regex/README.md`.
The regression tests compare spans, splits and replacements against the Rust
crate and check exact work limits, malformed input bytes and cursor validation.

## Buffered regex replacement (issue #971)

`std.regex.replace` and `replace_all` build output in one growing byte buffer.
Each append checks the existing byte cap, and capture, UTF-8 boundary, and
matcher work semantics stay the same. The experiment in
`experiments/regex/` isolates matcher and output costs. At FASTA size 5,000,000,
both Plenty variants of [regex-redux](../development/benchmarks-game/regex-redux.md)
use about 35% fewer instructions and 55% less peak resident memory, with
identical output to the pinned Rust reference.

## Parallel regex-redux (2026-11-12)

The [regex-redux benchmark](../development/benchmarks-game/regex-redux.md)
now has a parallel variant with nine pool workers, one per variant pattern,
while the main thread applies the five substitutions. Jobs own independent
compiled regexes and immutable handles to the same sequence bytes. Futures
preserve worker errors and print counts in pattern order; pool scope exit
joins accepted work on success and failure. The serial variant and historical
baseline remain available for comparison.

## Benchmarks Game source pages (2026-11-12)

The [suite inventory and baseline](../development/benchmarks-game.md) link to
one page per benchmark, showing the C or Rust reference and every available
Plenty variant. mdBook includes the actual source files at build time; Plenty
listings use `plenty fragment` so documentation tests do not execute them.
pidigits shows its reference and the existing implementation blocker.

## Benchmarks Game baseline refresh (2026-11-11)

The [full-suite baseline](../development/benchmarks-game.md#sizes-and-baseline)
was recalculated at main commit `1ade579c` (Plenty 0.8.25), with rebuilt native
references, three timed samples and a separate instruction/cycle count per
program. All 13 Plenty variants passed the small expected-output checks and
matched their full-size references; pidigits remains blocked on issue #481.
Against the 2026-11-10 baseline, instruction counts fell 51.4% for fasta,
67.1% for sequential k-nucleotide, 66.7% for parallel k-nucleotide and 38.5%
for n-body clist. No variant increased its instruction count. The programs,
sizes and build flags are unchanged; this refresh delivers measurements only.
Parallel k-nucleotide's timing spread is recorded beside the current table.

## B19: Generated code and storage

A successful list/view bounds check now proves that incrementing the same
`i64` index by one cannot overflow, while its dominance chain remains valid
(issue #930). This removes three instructions per n-body velocity pair and
reduces the complete benchmark from 2.050B to 1.996B instructions at one million
steps, with identical output. Bounds checks and non-dominating overflow checks
remain.

Dictionary hash probes read only the key instead of materializing an unused
key/value row (issue #931). The isolated hit path saves 29 instructions per
update, and k-nucleotide at fasta 50,000 saves about 3% of instructions with
identical output. Other helper costs remain; wall-time improvement was not
established on the shared machine.

Building a string from a byte range (`Bytes.to_text_range`) reads the buffer's
address and length with one helper, skips slice clamps when two unsigned
comparisons show the bounds in range, converts through a register-only helper
instead of the dispatcher, and packs an ASCII key of at most seven bytes
without a loop (issue #931, `experiments/key-construction/`). One key costs 105
instructions instead of 173; k-nucleotide at fasta 50,000 falls from 1.403B to
1.282B instructions (8.6%) with identical output, fasta by 1.3% and regex-redux
by 0.4%. The in-range slice path applies to every list, view and byte slice
with a written bound.

`dict.get_or_insert` passes its operands in registers to a narrow helper
instead of the dispatcher, probes text keys by word with byte comparison out
of the loop, hashes text without the streaming hasher, settles a hit without
building the miss's `Slot`, and answers an inline `str` key's hit in one
function with no call (issue #931, `experiments/dictionary-hits/`). An update
of a present key built from a byte range falls from 528 to 317 instructions
(3-byte key) and from 843 to 724 (18-byte key); Rust's `HashMap` entry update
takes 243 and 286 without key construction, against 333 and 371 here.
k-nucleotide at the quick benchmark size falls from 5.733B to 4.184B
instructions (27.0%) with identical output, and the parallel program by 26.2%;
regex-redux falls 1.4% and no other Benchmarks Game program changes. An
insert-heavy run of 400,000 new 6-byte keys falls 1.9%. Hash values, the table
and iteration order are unchanged.

A heap or literal `str` key's hit is one runtime function as well: it hashes,
probes and compares the stored key's bytes with no call, and reads the key
word and the value slot from one row check. The literal-key update falls from
334 to 226 instructions and from 14.5 to 11.3 ns (3 bytes) and from 371 to 262
and 16.6 to 12.7 ns (18 bytes); Rust takes 243 and 286 instructions, 12.1 and
13.6 ns. With the key built from a byte range, an 18-byte update falls from
722 to 615 instructions and from 31.5 to 29.6 ns. k-nucleotide at the quick
size falls from 4.161B to 3.778B instructions (9.2%) and from 281-289 ms to
272-278 ms on one core (3.2% to 4.7%), with identical output; no other
Benchmarks Game program's instruction count changes. An insert-heavy run of
400,000 new 12-byte keys takes 0.3% more instructions and the same time
within run-to-run variation.

`dict[str, V].get_or_insert_bytes(source, default)` looks a key up by a
borrowed view of its bytes and builds the owned `str` only on a miss (issue
#949, `experiments/dictionary-hits/`). `get_or_insert` takes an owned key, so
k-nucleotide built one per window and, on a hit, allocated, validated, copied,
compared and released it. An update of a present 18-byte key read from a byte
range falls from 613 to 247 instructions and from 131 to 54 cycles (28.5 to
11.6 ns); a 3-byte key from 292 to 204 instructions and 63 to 44-49 cycles.
Rust's `HashMap<String, i64>` looked up by a `&str` checked from the same
range takes 470 and 316 instructions, 97 and 70 cycles. A hit validates
nothing, because bytes equal to a stored key are valid UTF-8; a miss validates
before the key is built and returns `DataError.InvalidUtf8` without storing
anything. k-nucleotide at fasta 25,000,000 falls from 355.8B to 204.0B
instructions, 118.8B-124.6B to 68.9B-69.6B cycles and 25.7-27.4 s to
15.1-15.4 s on one pinned core; the parallel program from 9.40-9.57 s to
5.43-5.62 s on seven workers (the Rust reference: 12.3 s on seven threads).
Output is identical. The remaining hit time is memory: 44% of the hit
function's cycle samples are on the first bucket load, and cache misses per
run are unchanged at 256M.

- The CPU audit (`examples/cpu_codegen_audit/`, local PR #431) led to issues
  #360–#392. `--dump` exposes operations/CLIF/assembly (issue #360). Unborrowed
  locals stay in registers, narrow helpers replace dispatcher calls in borrowed
  loops/byte/text operations, last owned reads move, held text avoids retain/
  release, and SSE2 rounding is inline (issue #386).
- Separate `plenty_op_<N>` symbols permit native section GC. The measured
  stripped hello executable fell from 790 KB to 356 KB (issue #501,
  local PR #577). Default stripping and lean runtime linkage are also recorded
  under [B17](language-and-tooling.md#b17-tooling-and-packaging).
- Dense integer/tag matches use bounded jump tables at 256+ distinct values
  (issue #395; [measurements](../development/profiling-match-results.md#dense-match-dispatch)).
  String matches with 16+ literals binary-search one sorted table
  (issue #565; [measurements](../development/profiling-match-results.md#string-match-dispatch));
  other shapes retain chains.
- Inline class field copies/address rewrites and destructor-free release for
  up to eight owned fields shipped (issue #544, local PR #663). One-field
  destructor-free classes use their field representation (issue #547,
  local PR #666); class fields are flat and strings release in place
  (local PR #668).
- Inline copies/clears up to 192 bytes, in-place moved arguments and descriptor
  string-offset cleanup plans shipped (issue #550, local PR #669).
  Class components of tuples/multifield variants are flat; single-field
  Option/Result payloads keep the address layout (issue #551, local PR #670).
  See [flat-layout evidence](https://github.com/plentylang/completed-proposals/blob/main/flat-class-layout.md).
- Release builds inline small constructors/`__init__`/`new`, avoid release of
  fields initialized first and omit provably zero releases
  (issues #548/#549, local PRs #665/#667).
- Tail `list.pop()` avoids survivor relocation; other positions repair only the
  suffix (issue #52). Numeric/bool rows use natural 1/2/4/8-byte widths and
  lists omit the dictionary value slot (issue #531).
- Borrowed integer/float/bool list rows use inline reads/writes with unchanged
  bounds reporting. The recorded 3k-line dissimilar diff fell from 265 to
  100 ms (issue #509, local PR #598;
  [measurements](../development/profiling-allocation-results.md#inline-scalar-list-rows)).
- Collection access/removal, equality and string indexing work shipped
  (issues #18–#21). Layout and runtime constraints still follow the
  [reference](../design/toolchain/02-architecture/values.md), not these snapshots.

### Byte method access (issue #741)

`Bytes.get` and `Bytes.set` use narrow native helpers rather than the wide
collection dispatcher. The helpers share the dispatcher's strict index checks;
negative indices remain invalid for these methods. Slot/field receivers remain
borrowed through the call, while owned temporaries retain their normal cleanup.
The earlier ownership-copy and shared-inlining changes (issues #744 and #770)
already removed the original retain/release pairs and out-of-line Plenty method
calls. This change removes the remaining per-access argument/result scratch
blocks without changing public signatures or diagnostics.

The byte kernels (`experiments/kernels/bytes/README.md`) record the
scalar C comparison, optimized CLIF variants, instruction attribution and
whole-program/compilation measurements. The optimized caller kernel fell from
62 to 38 instructions per byte; the quick reverse-complement input used 25.3%
fewer instructions with identical
output. Caller-site bookkeeping, repeated checks and unused owner-word loads
remained (issues #842–#844); the result is not a claim of C-equivalent code.

### Loop-cached byte access (issue #843)

A loop that cannot resize or replace a `Bytes` buffer reads its length and
first-byte address once and accesses bytes directly; see the
[collections architecture](../design/toolchain/02-architecture/collections.md).
An index the loop does not prove in range keeps one unsigned comparison, and a
failing index traps through the method with unchanged messages and sites. The
byte kernel fell from 38 to 7 instructions per byte (C: 4); the remaining
difference is the range loop's separate down-counter and index. The quick
reverse-complement input used 81.5% fewer instructions with identical output.
In cached loops the caller scopes and unused owner-word loads (issues #842 and
#844) leave the loop with the calls; both were later removed from uncached
calls as well.

### Caller sites in inlined byte access (issue #842)

In optimized builds (the default), a user function that inlines `Bytes.get`,
`Bytes.set`, `Bytes.len` or `Bytes.push` no longer saves and restores the
thread-local caller around each call. The inlined trap records name the user
call site themselves; see [trap sites](../design/toolchain/02-architecture/runtime.md#trap-sites).
Trap messages and caller notes are unchanged. A loop that pushes to its buffer,
and so keeps the method calls, fell from 68 to 45 instructions per byte, with
no `plenty_caller_enter` call left in it. The quick reverse-complement input,
whose reversal `while` loop still calls the methods, used 14.3% fewer
instructions with identical output. Std bodies that call, loop or run
destructors still use the thread-local context.

### Transitive caller-context proofs (issue #948)

Direct calls now omit caller-site bookkeeping when their complete call graph
cannot read it. The analysis includes fallible native byte conversion, branches
and code-free owned values; indirect callbacks, generators, unknown operations,
traps and cleanup that invokes compiled code remain conservative. Inlined std
bodies can name their own trap caller in immutable records while calling proven
context-free helpers. Trap messages, positions and caller notes are preserved.

An isolated byte-view conversion falls from 130 to 97 instructions per call
for a 3-byte key and from 375 to 342 for a 12-byte key. Pinned CPU measurements
are about 8.0 to 5.8 ns and 16.7 to 14.5 ns respectively. Current k-nucleotide
uses borrowed keys and is unchanged within measurement spread. Removing the
outer scope around a single-site `Bytes.to_text_range` additionally requires
issue #958's terminal-call inlining; the combination drops 148 to 103 and
393 to 348 instructions in the range-construction kernels.

The remaining multi-site scope is removed by retaining proven
context-independent callees inside bounded, cleanup-free inline wrappers.
Terminal callees return through ordinary calls into the containing frame,
including inline result storage. Type-only markers cost no budget; all numeric
size limits are unchanged. The three-site dictionary kernels lose about 30
instructions per key, and an owned-key k-nucleotide comparison at fasta 500,000
drops from 7.33B to 6.84B instructions. Short inline-key kernels use less CPU;
heap-key kernels can use slightly more, and whole-program CPU measurements
remain too variable to establish a reliable speedup. Current borrowed-key
k-nucleotide is unchanged within measurement spread. Exact trap diagnostics and
cleanup exclusions remain regression-tested. Measurements, exclusions and
reproduction commands are in `experiments/kernels/caller-context/README.md`.

### B101 — Caller context in view loops (issue #1106)

A surviving caller save and restore cost 21 helper instructions on x86-64,
plus call setup and any spills. In 1,000 successful request-head decodes those
helpers accounted for 0.58% of instructions. On 64 warm HTTPS GETs through the
worker server they accounted for 0.04%. Many standard calls already omit them.

Inlined byte classifiers had a larger cost and no callee return address to
look up. The static proof now visits the loop condition and body, admitting
in-bounds view iteration and wrapping counter increments. Checked indexing,
unknown callbacks and cleanup retain their diagnostic requirements.

The return-address proposal is retired. A map distinguished two ordinary
calls on the same line, but cannot recover an inlined or discarded tail
frame. Native callbacks and switched stacks also require explicit boundaries.
The compiler and runtime keep the site records, context restores and live
caller lookup. See `experiments/kernels/caller-context/return-sites.md` for
the measurements, offline map and limitations.

### One-word reference reads (issue #844)

A read through a reference of a one-word value, such as the `Bytes` owner the
inlined `get` and `set` read through `self`, loads only the low slot word;
Cranelift kept the dead high word of a two-word load. Loops that keep the
`Bytes` method calls lose about one instruction per method call on top of
issue #842's change: the pushing byte kernel fell from 45 to 42 instructions
per byte. Other one-word reads through references benefit likewise. The fasta
benchmark used 1.0% fewer instructions and quick reverse-complement 0.09%
fewer; see `experiments/kernels/bytes/README.md`.

### k-nucleotide counting-loop investigation (issue #743)

The original issue was split into issues #744–#750, with follow-ups #755,
#757, #761 and #762. Their fixes or investigation decisions are delivered:

| Cost in the original report | Delivered outcome | Local PRs |
| --- | --- | --- |
| Count pairs around borrowed collection operands | Lookup operands stay in place; last reads move after their loans end; inserts adopt owned operands. | #939, #950, #971 |
| Atomic final release | A sole owner skips the locked decrement. The proposed plain retain was rejected as unsound because uncounted borrows can retain concurrently. | #938 |
| Thread-local counting | Design recorded; the single-threaded experiment removed locked counts without a measurable cycle gain on Zen 4, so it was closed unmerged. | #937, #944 |
| Generic key hashing | Top-level text/bytes and scalar keys use direct SipHash-1-3 paths. | #945 |
| Rehashing on a miss, growth and collisions | `dict.get_or_insert` performs one lookup; buckets retain hash bits for growth and reject unequal hashes before comparing keys. | #954, #956, #976 |
| Text-range allocation and validation | Builders fill uninitialized storage; ASCII ranges avoid separate UTF-8 validation and scalar counting; matched sum values avoid rebuilding wrapper payloads. | #943, #953 |
| Trap-site bookkeeping | Code-free releases and proven read-only std accessors omit caller-site bookkeeping. | #948 |

Both serial and parallel k-nucleotide benchmarks used `get_or_insert` for
counting when the investigation closed; they now use `get_or_insert_bytes`
(issue #949). This closes the original investigation, not every possible counting
optimization: required UTF-8 validation, eager default construction and
bookkeeping for helpers that can trap retain their contracts. See
[dictionary operations](../design/facilities/01-builtins/collections.md),
[sole-owner release](../design/toolchain/02-architecture/memory.md#sole-owner-release)
and the [rejected counting experiment](https://github.com/plentylang/completed-proposals/blob/main/thread-local-reference-counts.md#measured-result).
The child issue/PR records retain their measurements against different intermediate
revisions; their percentages must not be added or treated as a fresh combined
speedup. The original serial-versus-seven-thread wall-time ratio is likewise
not a current per-core comparison.

## n-body structural feasibility (issues #929 and #930)

The investigation in `experiments/nbody-structural/README.md` executes and checks
fixed-state scalar/vector IR against Plenty, C and Rust. At main `c7ca5a95`, one
million steps take 1,996M instructions in current Plenty, 857M in a fused-source
probe, and 673M with explicit five-body scalar locals. Cranelift vector IR takes
488M on baseline SSE2 and 389M with AVX enabled; native Rust takes 230M.
In one pinned timing session, current Plenty takes 102ms, the AVX prototype
38ms and Rust 28ms. These are feasibility probes, not shipped compiler gains.

Full state is bit-identical across the Plenty/C/IR probes over short and long
runs, with 2,560 additional randomized C/IR checks. Public Plenty SIMD still
loses the target shape through lane-extraction calls and aggregate storage.
The study provides complete loop instruction ledgers, reproducible generators,
counter observations, timing ranges and limitations. It supports scalar
replacement plus bounded expansion and native SIMD continuity; neither array
syntax alone nor indiscriminately higher inlining limits establishes that result.
The production benchmark, compiler and baseline ISA remain unchanged. Outstanding
implementation scope belongs to B19/B23/B83 in the [backlog](../backlog.md).

## Guarded numerical state (issue #930)

Optimized builds now automatically expand bounded inner ranges and promote small
numerical list/record cells across an outer loop, with size/fact guards and the
original loop as fallback. The [implemented limits and safety argument](../design/toolchain/02-architecture/numerical-loops.md)
cover preserved allocation failures, aliasing, floating expression order and
empty ranges. No source rewrite is needed for the original n-body benchmark.

`experiments/fixed-state/README.md` and its retained measurements report one
million steps falling from 1,995.713M to 702.713M instructions (64.8% fewer), and
104.89ms to 51.82ms in one rotating, pinned timing session. Native Rust rerun in
that session takes 229.636M instructions and 28.04ms. The fast loop has 280 scalar
FP instructions, 254 stack moves, 153 register copies, ten zeroing instructions
and five control instructions; no list accesses or checks remain inside it.

The cost is 12.0% more n-body compilation instructions and `advance` growing
from 6,259 to 14,286 bytes, including its fallback. Limits bound expansion,
promoted cells and added locals. Complete-state checks include the original
initial state and eighty randomized cases; fallback and allocation-failure
checks retain their original behavior. The
[n-body follow-up](#n-body-residual-optimization-issue-930) records
the subsequent SIMD and backend work.

### Paired divisions and square roots

The lowerer now computes [adjacent statements of one shape](../design/toolchain/02-architecture/numerical-loops.md#paired-statements)
in two `f64x2` lanes when they divide or take a square root. In n-body's
expanded step this pairs the ten magnitudes: five `sqrtpd` and five `divpd`
replace ten `sqrtsd` and ten `divsd`. Output is identical.

Per step, one pinned core, three interleaved rounds of `perf stat -r 5` over
five million steps, load average 2.5 to 2.8 (`experiments/nbody-spills/`):

| Build | Instructions | Cycles | ms per 5M steps |
|---|---:|---:|---:|
| Plenty before (`02f2e245`) | 647 | 236.4 | 256 |
| Plenty with paired statements | 652 | 220.0 | 236 |
| gcc 16.2 `-O3`, vectorization off | 549 | 221.5 | 239 |
| clang 22.1 `-O3`, vectorization off | 495 | 215.0 | 233 |
| Rust (LLVM vectorizes pairs) | 451 | 158.0 | 171 |

The gain is in cycles, not instructions: the divider and square-root unit
handle two lanes at the cost of one. Across eight binaries whose `advance`
starts at different addresses, the previous compiler takes 236.0 to 238.5
cycles per step and this one 220.5 to 225.1, so the change is not a placement
effect. The `std.simd` source variant (214 cycles) and the `clist` variant
(377 cycles) compile to the same code as before, as do all other programs
under `benchmarks/game` and `examples`.

Every instruction beyond C's is data movement; the loop has no checks or
address computation. Per step:

| Category | Before | Now | gcc | clang | Rust |
|---|---:|---:|---:|---:|---:|
| FP arithmetic, register operands | 280 | 240 | 229 | 215 | 138 |
| FP arithmetic, stack operand | 0 | 0 | 51 | 65 | 33 |
| Stack loads | 170 | 187 | 58 | 47 | 53 |
| Stack stores | 75 | 73 | 24 | 51 | 66 |
| Register copies | 107 | 112 | 184 | 97 | 92 |
| Lane rearrangements | 0 | 20 | 0 | 0 | 62 |
| Zeroing, other loads, control | 15 | 20 | 3 | 20 | 7 |
| Total | 647 | 652 | 549 | 495 | 451 |

Cranelift never uses a spilled value as a memory operand and the step
keeps more values live than the 16 vector registers hold. Two fork prototypes that let
regalloc2 leave read-only scalar operands in their spill slots removed 55
instructions and cost 17% more cycles: regalloc2 then keeps a value used only
by such operands in memory for its whole life. Rewriting the allocated code
of a hand-written kernel instead, folding a reload into the next instruction
when the reloaded register is not read again, gave 612 instructions and 220
cycles against 645 and 231; also retargeting reloads that feed a copy gave 569
and 213. The later [spill reload rewrite](#spill-reloads-folded-after-register-allocation-issue-930)
adopted memory-operand folding and store forwarding. The hand-written IR with
`x`/`y` pairs ran at 187 cycles and led to [keeping pairs in vector rows](#rows-of-pair-data-in-vectors).

### Clist columns as numerical state

`nbody_clist.plenty` is the n-body source with its bodies in a
`clist[Body]`. (`nbody.plenty` holds a `list[Body]` of a `@copy` class and
was already promoted.) [Guarded numerical state](../design/toolchain/02-architecture/numerical-loops.md)
did not recognize a clist, so each of the step's 245 field accesses kept its
bounds check, reloaded the index, row count and column address from the
stack, and read or wrote memory. The pass now takes a clist as a root, with
one row of an `f32` or `f64` column as a cell, and, for a row whose fields
are all floats, `clist[T].with_capacity` with a literal from two to eight as
a size hint.
Output is identical.

Per step, user mode, one pinned core, three interleaved rounds of
`perf stat -r 5` over five million steps, load average 3.6 to 5.0 from
unrelated work (`experiments/nbody-spills/`):

| Build | Instructions | Branches | Loads | Stores | Cycles | ms per 5M steps |
|---|---:|---:|---:|---:|---:|---:|
| `clist[Body]` before (`d2e335b2`) | 1,573 | 173 | 576 | 199 | 382.6 | 415 |
| `clist[Body]` now | 648 | 2 | 189 | 77 | 225.8 | 244 |
| `list[Body]` (unchanged) | 652 | 2 | 187 | 73 | 220.6 | 236 |
| gcc 16.2 `-O3`, scalar locals, vectorization off | 549 | 1 | 109 | 24 | 221.5 | 236 |
| clang 22.1 `-O3`, scalar locals, vectorization off | 495 | 1 | 120 | 51 | 215.1 | 229 |
| Rust, `[Body; 5]` | 451 | 1 | 94 | 66 | 157.9 | 169 |
| gcc `-O3`, heap array of structs, run-time length | 684 | 43 | 161 | 77 | 197.0 | 212 |
| gcc, same, vectorization off | 768 | 50 | 200 | 117 | 247.7 | 266 |
| clang `-O3`, heap array of structs, run-time length | 799 | 70 | 200 | 80 | 192.0 | 208 |
| clang, same, vectorization off | 879 | 70 | 218 | 115 | 257.1 | 277 |
| Rust, `Vec<Body>`, run-time length | 988 | 91 | 318 | 109 | 222.5 | 242 |

The run-time-length sources (`experiments/nbody-spills/aos/`) follow the
Plenty statement order and hide the body count from the optimizer, as a
caller's list does. The clist step now has the list step's shape: no
checks, no address computation, and four fewer instructions. It runs 2%
slower than the list step; the allocator places its spills differently. Across
eight binaries whose `advance` starts at different addresses the previous
compiler takes 373.8 to 407.6 cycles per step and this one 224.2 to 233.9.
Of the other programs under `benchmarks/game` and `examples`, all 36 that
compile alone produce the same binary as before.

With `--cpu x86-64-v3` the clist step takes 549 instructions and 214.0
cycles, and the list step 552 and 215.5.

gcc and clang reach 192 to 197 cycles on the array of structs by packing
`x`/`y` and `vx`/`vy` pairs into vectors; [rows](#rows-of-pair-data-in-vectors)
now do the same.

### Rows of pair data in vectors

Pairs of expanded `f64` locals that adjacent statements read together are now
[rows](../design/toolchain/02-architecture/numerical-loops.md#rows): the two
lanes of one `f64x2` value for the whole function. In n-body's expanded step
the `x` and `y` of each position, velocity and pair difference are twenty
rows. The ten differences, twenty velocity updates and five position updates
of `x` and `y` are one vector instruction each, and each pair of magnitudes
takes its `x` and `y` lanes from two difference rows with `punpcklqdq` and
`punpckhqdq` where it assembled them from four scalars. `z` and the masses
stay scalar. Output is identical, including the complete state for two to five
bodies and for infinite, NaN and subnormal intermediate values, at every CPU
level and against the unoptimized build.

AMD Zen 4, one pinned core, user mode, per step from the difference between
200,000 and 2,200,000 steps, minimum of five runs, load average 3.7 to 5.0
from unrelated work. Cycles / instructions:

| Program | x86-64 before | x86-64 now | x86-64-v3 before | x86-64-v3 now |
|---|---:|---:|---:|---:|
| `list[Body]` (`nbody.plenty`) | 219.2 / 652 | 185.5 / 494 | 215.2 / 552 | 183.7 / 424 |
| `clist[Body]` (`nbody_clist.plenty`) | 224.2 / 648 | 194.2 / 514 | 213.7 / 549 | 186.3 / 423 |
| `std.simd` `f64x2` magnitudes | 212.8 / 621 | 203.6 / 528 | 198.1 / 540 | 186.1 / 432 |
| `f64x4` magnitudes, `f64x2` tail | 213.0 / 617 | 203.3 / 530 | 206.6 / 550 | 188.9 / 433 |
| `f64x4` magnitudes, scalar tail | 225.5 / 667 | 200.0 / 534 | 218.3 / 523 | 192.2 / 429 |

x86-64-v2 matches x86-64 within 2 cycles for every program. Across eight
binaries whose `advance` starts at different addresses, the list step takes
220.2 to 222.1 cycles before and 186.3 to 187.1 now (197.2 at one address) at
x86-64, and 216.1 to 218.3 before and 184.6 to 185.6 now (191.4 at one) at
x86-64-v3; the clist step takes 225.1 to 227.8 before and 197.5 to 199.3 now
(202.6 at one). The source with scalar magnitudes is now as fast as or faster
than the `std.simd` variants, whose list transfers keep the magnitude inputs
in memory.

References in the same session (gcc 16.2.1, clang 22.1.8, rustc 1.99.1, `-O3`,
`-ffp-contract=off`), cycles / instructions:

| Reference | x86-64 | x86-64-v3 |
|---|---:|---:|
| gcc, five bodies in a fixed array | 181.9 / 605 | 187.4 / 502 |
| gcc, same, vectorization off | 247.6 / 694 | 235.2 / 581 |
| clang, five bodies in a fixed array | 186.9 / 425 | 203.3 / 335 |
| clang, same, vectorization off | 206.6 / 545 | 196.6 / 438 |
| gcc, heap array of structs, run-time length | 195.9 / 684 | 194.4 / 586 |
| clang, heap array of structs, run-time length | 190.9 / 809 | 186.4 / 686 |
| Rust, `[Body; 5]` | 157.3 / 451 | 197.3 / 395 |
| Rust, `Vec<Body>`, run-time length | 219.0 / 988 | 249.7 / 903 |

Plenty's step, whose body count is a run-time value behind a guard, is now
within 4 cycles of gcc and clang with the count in the source, and ahead of
both on the run-time-length sources at x86-64. Rust's fixed array at x86-64
remains 28 cycles ahead: LLVM also keeps `z` and the masses in vectors there.

Rows are 128 bits wide at every CPU level. A 256-bit row of `x`, `y`, `z` and
a spare lane was not built: at x86-64-v3 clang's and Rust's 256-bit code for
this step is 16 and 40 cycles slower than their 128-bit code on this machine,
a magnitude needs the sum of three lanes of one register, the step holds more
rows than there are registers, and the step with `f64x4` magnitudes is 7
cycles slower than with `f64x2` ones (the
[`f64x4` measurements](#f64x4-in-ymm-registers-issue-962-stage-4)).

The fixed-state fixture (`tests/fixtures/fixed-state.plenty`, three points)
pairs its first two points: 15 instructions per step from 20 at x86-64 and 10
from 13 at x86-64-v3. Its step is one dependency chain, 9.0 cycles before and
after with normal values and with zeros. Of 32 programs (`examples`, `examples/cpu_codegen_audit`,
`benchmarks/game`, `experiments/kernels/kernels.plenty` and the fixture), the
objects of all but the two n-body sources and the fixture are byte-identical
to the previous compiler's at x86-64, x86-64-v2 and x86-64-v3, and every
`--fast-compile` object is identical. `advance` shrinks from 13,225 to 12,879
bytes; compiling `nbody.plenty` and `examples/plot.plenty` takes 0.3% fewer
and 0.07% more instructions.

Subnormal operands change that fixture's step in both directions. The packed
instructions compute the lanes the scalar instructions computed, on the same
operands: a row holds two real locals, both loaded at entry, and no lane is
padding. No microcode assist is involved (`ex_ret_ucode_ops` stays zero); a
Zen 4 floating-point operation with a subnormal operand or result is slower,
and a packed one is slow when either lane is, delaying the other lane's
dependency chain as well. With a kernel that keeps its values (`* 1.0` in
place of `* 0.5`) and each point zero (z), subnormal (d) or normal (n), cycles
per step:

| Points 0, 1, 2 | x86-64 before | x86-64 now | x86-64-v3 before | x86-64-v3 now |
|---|---:|---:|---:|---:|
| z z z | 9.02 | 9.02 | 9.01 | 9.02 |
| n n n | 9.01 | 9.01 | 9.01 | 9.02 |
| d d d | 12.66 | 17.79 | 11.60 | 13.68 |
| d z z | 12.83 | 18.27 | 11.45 | 13.67 |
| d n n | 12.83 | 15.84 | 11.47 | 13.59 |
| z d d | 22.37 | 18.02 | 12.24 | 13.56 |
| z d n | 17.45 | 18.13 | 16.62 | 13.68 |
| n d n | 16.94 | 15.57 | 16.20 | 13.49 |
| n n d | 18.64 | 15.58 | 11.91 | 12.51 |
| z n d | 18.21 | 15.35 | 10.22 | 12.68 |

Scalar code spans 12.7 to 22.4 cycles at x86-64 and 10.2 to 16.6 at
x86-64-v3 by pattern; packed code spans 15.4 to 18.3 and 12.5 to 13.7. The
change is between 4.4 cycles saved and 5.4 lost at x86-64, and between 2.9
saved and 2.5 lost at x86-64-v3. The fixture's own values decay to the
`z d d` pattern: 18.1 cycles from 21.9 at x86-64 and 13.6 from 12.05 at
x86-64-v3. The row choice does not consider this: it cannot know a value's
range, and declining rows would give up the gain for normal values.

What remains in the step is data movement: 20 rows and the scalar `z` state
exceed the 16 vector registers, so rows are reloaded and stored around most
instructions, and the `z` differences are still assembled into lanes for the
magnitudes. [Folding reloads after register allocation](#spill-reloads-folded-after-register-allocation-issue-930)
removes part of that movement.

### Spill reloads folded after register allocation (issue #930)

The Cranelift fork rewrites spill reloads while emitting each x86-64 block,
after register allocation and without changing regalloc2. It applies to both
allocators, and so to `--fast-compile`, which uses the backtracking allocator
without optimization; the single-pass allocator serves only functions with
more than 2,048 branch arguments. Other targets are unchanged. Two rewrites
are kept, each behind a Cranelift setting that defaults to off
(`regalloc_fold_reloads`, `regalloc_forward_spills`) and that Plenty turns
on. `PLENTY_RELOAD_FOLD=off`, `operands` or `forwarding` selects neither or
one of them for comparisons:

- **Memory operand.** A reload whose register is read once, by a read-only
  XMM operand that accepts memory, and is written again in the same block
  before any other read: the instruction reads the spill slot and the reload
  is dropped. Legacy SSE packed instructions fault on an unaligned memory
  operand, so they fold only a slot at a multiple of 16 bytes from the frame
  pointer, and only in a function whose calling convention fixes the stack
  alignment at entry (System V, Windows fastcall, `fast`, `tail`); scalar
  and VEX instructions fold any slot. An instruction that modifies its
  operand, `insertps`, whose memory form reads different bytes, and EVEX
  forms do not fold. A destination that keeps part of its old value, such as
  that of `roundsd`, counts as a read of the register.
- **Store forwarding.** A reload of a slot stored earlier in the block from a
  register that still holds the value becomes a register copy, or nothing
  when it is the same register. This applies to every register class.

A third rewrite, moving a reload to the destination of the register copy that
was its only reader, removed 35 to 41 instructions per n-body step at x86-64
and no cycles, since the processor eliminates such copies at rename. It was
dropped. The regalloc2 route, letting the allocator assign a slot to a use
that accepts memory, had measured 17% slower in `experiments/nbody-spills`.

Functions with debug value labels are left alone. Spill slots are not in
stack maps, and the analysis does not cross block boundaries, so safepoints
and exception edges see the same slots as before.

Zen 4, one pinned core, cycles and instructions per n-body step (the
difference between 200,000 and 2,200,000 steps, minimum of five interleaved
runs), all four builds measured in one session. The `f64x2` sources are the
hand-vectorized variants of the fixed-state measurements; the `f64x4` source
holds each body's position and velocity in one `f64x4`.

| Source and level | Neither | Memory operand | Forwarding | Both |
|---|---:|---:|---:|---:|
| `list[Body]`, x86-64 | 188.4 / 494 | 181.3 / 465 | 182.2 / 494 | 176.8 / 466 |
| `clist[Body]`, x86-64 | 200.4 / 514 | 188.2 / 482 | 184.9 / 514 | 181.6 / 482 |
| `f64x2`, x and y paired, x86-64 | 209.6 / 549 | 204.5 / 515 | 209.4 / 549 | 203.4 / 515 |
| `f64x2`, locals, x86-64 | 213.3 / 642 | 208.5 / 604 | 211.3 / 641 | 207.8 / 603 |
| `f64x4`, x86-64 | 201.9 / 504 | 199.0 / 479 | 199.3 / 504 | 197.4 / 479 |
| `list[Body]`, x86-64-v3 | 186.1 / 424 | 185.0 / 394 | 181.5 / 424 | 177.6 / 395 |
| `clist[Body]`, x86-64-v3 | 187.5 / 423 | 184.0 / 392 | 178.9 / 423 | 172.1 / 393 |
| `f64x2`, x and y paired, x86-64-v3 | 200.9 / 413 | 196.0 / 385 | 200.4 / 413 | 196.0 / 385 |
| `f64x2`, locals, x86-64-v3 | 191.4 / 498 | 186.5 / 473 | 190.7 / 498 | 187.3 / 473 |
| `f64x4`, x86-64-v3 | 175.7 / 250 | 176.1 / 242 | 175.7 / 250 | 175.7 / 242 |

Forwarding removes almost no instructions (the copy replaces the load) and
gives 5 to 16 cycles for the two scalar sources; the memory operand removes
8 to 38 instructions and gives up to 12 cycles.

For reference at x86-64 and x86-64-v3: GCC 177.0 and 177.1, Clang 179.0 and
298.4, rustc 154.7 and 190.2 cycles. All three compilers use spilled values as
memory operands in `advance` (GCC 9, Clang 37 and rustc 48 instructions at
x86-64).

#### Every Benchmarks Game program

All twelve Plenty programs of `benchmarks/game` at their full sizes,
optimized, wall seconds, minimum of seven interleaved rounds, one run at a
time; single-threaded programs pinned to one core, the two parallel variants
to the eight physical cores. "Absent" is the same compiler with both rewrites
off: its object is byte-identical to the one main's compiler emits for all 24
rows. Executables from main's compiler were not used as the baseline because
they link a separately built runtime (2.27% more instructions executed by
regex-redux for the same program object).

| Program | Level | Absent s | Fold s | Change | Both s | Change | Object changed by | Verdict |
|---|---|---:|---:|---:|---:|---:|---|---|
| binary-trees.idiomatic | x86-64 | 19.699 | 19.647 | -0.3% | 19.742 | +0.2% | none | noise |
| binary-trees.idiomatic | x86-64-v3 | 19.976 | 19.764 | -1.1% | 19.859 | -0.6% | none | noise |
| fannkuch-redux.idiomatic | x86-64 | 23.481 | 23.478 | -0.0% | 23.688 | +0.9% | forwarding | noise |
| fannkuch-redux.idiomatic | x86-64-v3 | 24.475 | 24.528 | +0.2% | 25.061 | +2.4% | forwarding | slower: forwarding |
| fannkuch-redux.parallel | x86-64 | 3.260 | 3.101 | -4.9% | 3.182 | -2.4% | forwarding | noise |
| fannkuch-redux.parallel | x86-64-v3 | 3.169 | 3.145 | -0.7% | 3.092 | -2.4% | forwarding | noise |
| fasta.idiomatic | x86-64 | 1.639 | 1.649 | +0.6% | 1.645 | +0.4% | fold | noise |
| fasta.idiomatic | x86-64-v3 | 1.680 | 1.688 | +0.5% | 1.677 | -0.2% | fold | noise |
| k-nucleotide.idiomatic | x86-64 | 20.120 | 19.413 | -3.5% | 19.867 | -1.3% | fold and forwarding | noise |
| k-nucleotide.idiomatic | x86-64-v3 | 20.148 | 20.104 | -0.2% | 20.170 | +0.1% | fold and forwarding | noise |
| k-nucleotide.parallel | x86-64 | 8.521 | 8.498 | -0.3% | 8.511 | -0.1% | fold and forwarding | noise |
| k-nucleotide.parallel | x86-64-v3 | 8.835 | 8.570 | -3.0% | 8.789 | -0.5% | fold and forwarding | noise |
| mandelbrot.idiomatic | x86-64 | 12.277 | 12.260 | -0.1% | 12.257 | -0.2% | fold | noise |
| mandelbrot.idiomatic | x86-64-v3 | 12.235 | 12.213 | -0.2% | 12.211 | -0.2% | fold | noise |
| n-body.idiomatic | x86-64 | 2.024 | 1.963 | -3.0% | 1.912 | -5.5% | fold and forwarding | faster: fold and forwarding |
| n-body.idiomatic | x86-64-v3 | 2.102 | 2.022 | -3.8% | 1.973 | -6.1% | fold and forwarding | faster: fold and forwarding |
| n-body.clist | x86-64 | 2.312 | 2.104 | -9.0% | 2.021 | -12.6% | fold and forwarding | faster: fold and forwarding |
| n-body.clist | x86-64-v3 | 2.067 | 2.026 | -2.0% | 1.892 | -8.5% | fold and forwarding | faster: fold and forwarding |
| regex-redux.idiomatic | x86-64 | 3.605 | 3.577 | -0.8% | 3.541 | -1.8% | forwarding | faster: forwarding |
| regex-redux.idiomatic | x86-64-v3 | 3.600 | 3.646 | +1.3% | 3.510 | -2.5% | forwarding | faster: forwarding |
| reverse-complement.idiomatic | x86-64 | 0.386 | 0.380 | -1.4% | 0.383 | -0.8% | none | noise |
| reverse-complement.idiomatic | x86-64-v3 | 0.382 | 0.382 | -0.2% | 0.387 | +1.1% | none | noise |
| spectral-norm.idiomatic | x86-64 | 1.226 | 1.226 | -0.0% | 1.232 | +0.5% | forwarding | noise |
| spectral-norm.idiomatic | x86-64-v3 | 1.211 | 1.211 | +0.0% | 1.210 | -0.1% | forwarding | noise |

Noise was measured from pairs of byte-identical executables in the same
run: up to 1.4% for single-threaded programs and 4.9% (6.1% in cycles) for
the parallel ones. k-nucleotide allocates heavily on a machine whose swap
was full; its runs spread 1.4% to 6.4% from minimum to median, and its
executed instructions change by at most 0.15%. The machine was in
interactive use, and absolute times moved between runs: n-body with both
rewrites took 1.84 s in an earlier run and 1.91 s here, k-nucleotide 15 s
and 20 s.

- **n-body** is the only program that gains clearly. The memory operand and
  forwarding each contribute, as in the per-step table.
- **fannkuch-redux at x86-64-v3 is 2.4% slower, and forwarding causes it.**
  The memory-operand build is byte-identical to the build without rewrites.
  Forwarding turns three stack loads in `fannkuch` into register copies,
  each five bytes shorter, which moves the code after them by 5 to 15 bytes.
  Instructions executed (1,622.8 million at size 10) and branch
  mispredictions are unchanged; cycles at size 10 are 712.4 million
  without rewrites, 710.6 with the memory operand, 728.9 with forwarding
  and 728.3 with both (minimum of seven). The same three edits at x86-64
  cost 0.4%. The cause beyond code position was not isolated.
- **regex-redux** is 1.8% to 2.5% faster with forwarding, just above noise,
  at unchanged instruction counts.
- fasta, mandelbrot and spectral-norm objects change without a measurable
  effect; binary-trees and reverse-complement objects do not change.

`advance` for `list[Body]` goes from 1,599 to 1,568 instructions and 9,694 to
9,536 bytes at x86-64: 34 fewer loads from the stack (207 to 173), 31
floating-point instructions with a stack operand (none before) and 3 more
register copies. At x86-64-v3: 1,491 to 1,461 instructions, 8,847 bytes from
9,006, 203 to 170 stack loads. Stores are unchanged at 134. These counts
predate the rule for partial destinations, which costs one or two
instructions per step.

#### Checks on the rewritten code

regalloc2's checker runs before this pass, so the pass has its own:
`check_reload_folds` simulates each block's original and rewritten edits
symbolically and requires every operand to read the same value. It trusts
each instruction's operand and clobber declarations, does not decode the
rewritten instruction's bytes, and works within a block, as the pass does.

It runs when `regalloc_checker` is set and whenever `cranelift-codegen` is
built with debug assertions. Cargo's `dev` profile and this repository's `ci`
profile, which inherits it, keep debug assertions for dependencies, so the
compiler inside the test binaries of `just test`, of the pull request and
nightly workflows and of the release workflow's test jobs checks every
function it compiles. A function taken from the compiled-function cache is
not compiled and so not checked; the cache key includes the fork revisions,
and CI's test jobs are the only writers of the cache they restore.
`PLENTY_CACHE=off` checks everything. Release compilers run without the
check unless `PLENTY_REGALLOC_CHECKER=1` is set, which also enables
regalloc2's checker. In CI they compile only the smoke-test programs.

The decisions and the check are in `machinst/reload_fold.rs` of the fork and
have unit tests that need no backend: a slot rewritten between a reload and
its reader, an edit that reads the reloaded register after the reader, a
definition allocated to a stack slot, a written holding register, and
thirteen seeded wrong decisions that the check must reject. Tests of the x64
backend cover forwarding across a call under each calling convention's
clobber set, the conventions whose frame offsets are not known to be aligned,
and legacy packed operands on such a slot. Each of twelve faults seeded in
the pass makes at least one of these tests fail.

The pass depends on every instruction declaring each allocatable register it
writes. The audit of the x64 backend is recorded in that module's comment.
One write was covered only by the call's clobber set: the temporary (`r11`)
through which a call copies a stack-returned value to a spill slot. Every
convention clobbers `r11` except an ordinary call to a `preserve_all`
callee, which the verifier does not let return values. The pass now treats
that register as unknown after every call regardless. Plenty's objects did
not change.

Cranelift leaves a function with debug value labels as the allocator produced
it. Plenty sets source locations and never value labels, so its debug-info
builds get the same code.

A randomized driver in the fork (`cranelift/filetests/examples/reload_fold_fuzz.rs`,
generator `cranelift-fuzzgen` with mutation of accepted inputs; not libFuzzer,
since `cargo-fuzz` is not installed) compared the interpreter, native code
without rewrites and native code with them: 795,977 functions over 35
minutes on eight cores, 195,592 of them with changed machine code,
3,034,776 non-trapping inputs compared, across both allocators, SSE2, SSE4.1
and AVX2, and each rewrite alone and together, with no difference.

The full suite passes with both rewrites on and with both off (7,346 tests
each). Of 41 programs that compile (`examples`, `examples/cpu_codegen_audit`,
`benchmarks/game`, `experiments/kernels/kernels.plenty`, the fixed-state
fixtures and the packed-rows fixture), 34 objects change in optimized builds
and 26 with `--fast-compile`, the same sets at x86-64, x86-64-v2 and
x86-64-v3, and all 41 objects with the rewrites off equal those of main's
compiler. In each of the six configurations, 34 of the 38 programs that
finish within 20 seconds print the same output on and off. The other four
print timings or a port and differ between two runs of one build. Three
servers do not exit and were not compared.

Compilation, with a release compiler, the function cache off and one pinned
core: `compile_bench 1000 10 --workload aot`, minimum of seven interleaved
runs, is 1,680.0 ms with the rewrites off and 1,688.8 ms with both on (0.5%;
the seven runs of one configuration spread 3.3% to 3.7%). The compiler
executes 0.25% more instructions for `nbody.plenty`, 0.40% more for
`regexredux.plenty` and 0.38% more for `examples/plot.plenty`, and 0.24% to
0.43% more with `--fast-compile`.

The check, enabled alone in a compiler patched for the measurement, adds 5.4%
to the `compile_bench` minimum and 3.5% to 7.1% to the instruction counts of
those three programs (4.6% to 9.5% with `--fast-compile`).
`PLENTY_REGALLOC_CHECKER=1`, which adds regalloc2's checker, costs 23% on
`compile_bench` and 29% to 119% in instructions.

Not handled: a reload into an operand the instruction modifies, a reload
whose register is still live at the end of its block, and general-purpose
memory operands. The aligned legacy SSE fold relies on the caller honoring
the convention's stack alignment. Plenty's own functions use `tail`; `main`,
runtime entry points, thread adapters, generators and FFI callbacks use the
host C convention. `plenty_actor_enter` realigns before its call and
compiled programs do not switch stacks.

### n-body residual optimization (issue #930)

Guarded numerical state, paired magnitudes, vector rows and the spill
rewrites address the original hot path. On the optimized compiler at
`4465a43e`, the unchanged list benchmark retires 471 instructions per
step at x86-64 and 393 at x86-64-v3. The corresponding `clist` counts
are 480 and 393. The guarded steps have no per-pair collection checks
or collection address calculations. The isolated general-size velocity
kernel still takes 58 instructions per pair on the path with proved body
bounds and 69 on the fallback, against 34 for GCC's C kernel.

The residual work is deferred. The guarded list step still has 147
explicit stack moves at x86-64 and 142 at v3. Folding a reload into a
read/write operand needs a legal operand form that preserves its
register result, and extending the current pass across blocks needs
liveness and spill-slot proofs at each relevant edge. The native
three-component vector probe ran in 5.5% fewer cycles on Zen 4
with its private AVX2 kernel boundary. The
[measured source-level prototype](#rejected-declared-vector-adoption-issue-967)
failed the adoption gate. Revisit source packing or another spill
rewrite when an isolated case yields a representative source-level
improvement. The comparison and reproduction are in
`experiments/nbody-spills/README.md`.

## Value bounds and loop conditions

Instruction counts (`instructions:u`, x86-64, `--release`) against `28cb7214`,
with identical output:

| Program | Before | After | Change |
| --- | ---: | ---: | ---: |
| spectral-norm 2000 | 7,044,670,022 | 2,724,670,912 | −61.3% |
| mandelbrot 2000 | 2,813,304,987 | 2,096,572,752 | −25.5% |
| fasta 2,500,000 | 2,793,851,083 | 2,186,823,727 | −21.7% |
| n-body 500,000 | 351,380,217 | 345,880,163 | −1.6% |

The other Benchmarks Game programs change by at most 0.4%. The lowerings are
described under [value bounds](../design/toolchain/02-architecture/emission.md#value-bounds),
[floor division by a positive divisor](../design/toolchain/02-architecture/emission.md#floor-division-by-a-positive-divisor),
[loop counter checks](../design/toolchain/02-architecture/emission.md#loop-counter-checks)
and [constants in loops](../design/toolchain/02-architecture/emission.md#constants-in-loops).
Kernels and per-pass attribution are in `experiments/kernels/value-bounds/`;
issues #932, #933 and #934 record the remaining causes.

## Indexed loop conditions, range loop tests and `bytes` reads (issues #932 and #933)

A loop whose condition indexes a view or a cached list (`while limits[k] < r:`)
is rotated and its unit step has no overflow check; a unit-step `range` loop
whose body reads its variable tests it against the stop and keeps no
countdown; and a shared list's cached length and rows are read once before the
outermost loop that follows the binding. `len`, indexing and iteration of a
`bytes` value are inline loads, with a constant length for a known literal,
and no longer end a loop's cached `Bytes` header. Instruction counts against
`f0a789a7`, with identical output:

| Program | Before | After | Change |
| --- | ---: | ---: | ---: |
| fasta 2,500,000 | 2,186,826,930 | 1,647,914,707 | −24.6% |
| n-body clist 500,000 | 1,283,860,195 | 1,193,362,116 | −7.0% |
| fannkuch-redux 9 | 165,231,771 | 160,557,101 | −2.8% |
| n-body 500,000 | 345,878,086 | 352,880,013 | +2.0% |

The other Benchmarks Game programs change by at most 0.2%. In n-body the
optimized IR of `advance` is smaller (14 fewer subtractions, 3 fewer
compares) and its inner loops are equal or shorter, but the expanded step
loop is 14 instructions longer after register allocation. The lowerings are described under
[loop layout](../design/toolchain/02-architecture/emission.md#loop-layout),
[loop counter checks](../design/toolchain/02-architecture/emission.md#loop-counter-checks)
and [`bytes` values](../design/toolchain/02-architecture/emission.md#bytes-values).
Kernels and attribution are in `experiments/kernels/indexed-conditions/` and
`experiments/kernels/bytes-literals/`.

## Known returns and reference parameters (issues #936 and #937)

A return of an inlined call that built `Ok` or `Some` jumps past the caller's
`?` test, and the returns that built the failure variant go to the failure
path, so `rng.next()?` on a small method has no tag test. A reference
parameter is split into its address and tag shift once per function, which
lets Cranelift forward a stored field to the read after it, and a signed
remainder by a positive constant has a recorded bound. Instruction counts
against `5f43644d`, with identical output:

| Program | Before | After | Change |
| --- | ---: | ---: | ---: |
| n-body 500,000 | 353,093,346 | 328,092,973 | −7.1% |
| n-body unchecked 500,000 | 353,093,216 | 328,093,105 | −7.1% |
| fasta 2,500,000 | 1,648,133,194 | 1,608,132,163 | −2.4% |
| fannkuch-redux 9 | 160,775,453 | 160,372,355 | −0.3% |
| k-nucleotide (250k input) | 6,374,860,845 | 6,363,526,628 | −0.2% |
| reverse-complement (2.5M input) | 655,885,665 | 656,760,580 | +0.1% |

The other Benchmarks Game programs change by less than 0.01%. The fasta
generator still runs two overflow checks and a floor fixup per number,
because the range of the `seed` field is unknown; a `Bounded` field later
removed them
([remainder locals and bounded fields](#remainder-locals-and-bounded-fields-issues-940-and-937)).
The lowerings are described under
[known returns](../design/toolchain/02-architecture/emission.md#known-returns),
[reference parameters](../design/toolchain/02-architecture/emission.md#reference-parameters)
and [value bounds](../design/toolchain/02-architecture/emission.md#value-bounds).
Kernels and attribution are in `experiments/kernels/field-rng/`.

## Remainder locals and bounded fields (issues #940 and #937)

A local whose every write inside a loop is a remainder by a positive
constant, and whose value on entry is nonnegative and bounded, is nonnegative
and at most the largest of those bounds on every read in the loop. Reading a
`Bounded[T, lo, hi]` with `lo >= 0` records `0..hi` for the value, and
[`Bounded.from`](../design/language/03-types/bounded.md#proved-ranges) stores a
value whose range the checker proves, without a test. Construction of a
`Bounded` is a retyping of its integer, not a call. A plain integer field
still has no bound: the range is stated in the field's type, not inferred
from the program's writes.

fasta's generator keeps its seed in a `Bounded[i64, 0, IM - 1]` field. Its
per-number code went from 17 instructions to 9: both overflow checks, the
signed division's correction and the remainder's floor fixup are gone.
Against `9daa4a78`, identical output, 25,000,000, one pinned core of a
Ryzen 7 7840HS, `perf stat -r 5`, three interleaved rounds (load average 2.5):

| fasta | Instructions | Cycles | Time |
| --- | ---: | ---: | ---: |
| Before | 12,434.6M | 8,420M | 1,814 ms |
| After, source unchanged | 12,434.6M | 8,421M | 1,812 ms |
| After, `Bounded` seed | 10,634.6M | 7,213M | 1,550 ms |
| Change | −14.5% | −14.3% | −14.6% |

Kernels, per pass (instructions, and cycles from 409.6 million passes):

| Kernel | C | Before | After | C cycles | Before cycles | After cycles |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Field, plain `i64` | 15 | 24 | 24 | 20.0 | 18.0 | 18.0 |
| Field, `Bounded` (C: `uint64_t`) | 12 | n/a | 13 | 19.0 | n/a | 13.0 |
| Local | 16 | 20 | 13 | 14.0 | 18.3 | 13.0 |
| Local, two divisors on the arms of an `if` | 18 and 17 | 39 | 30 | 13.0 | 18.7 | 14.5 |
| Local written in an inner loop | 15 | 20 | 13 | 14.0 | 18.3 | 13.0 |
| Local with one write that is not a remainder | 18 | 23 | 23 | 16.0 | 19.0 | 19.0 |

The other Benchmarks Game programs emit the same code: binary-trees,
fannkuch-redux, mandelbrot, n-body (three variants), regex-redux,
reverse-complement and spectral-norm change by less than 0.002% in
instructions, and k-nucleotide's count varies by 0.1% between runs of one
binary. Compile time is unchanged: `compile_bench 1000 10 --workload aot`
medians of 561 to 564 ms before and 553 to 558 ms after, three interleaved
runs.

Remaining against C: one load not folded into the multiply (`Bounded`
field), two register moves (local), and the 6-instruction unsigned division
by 1000 where a dividend below 2^63 needs 2. The lowering is described under
[value bounds](../design/toolchain/02-architecture/emission.md#value-bounds).
Kernels, commands and attribution are in `experiments/kernels/field-rng/`.

## Overflow flags fused into branches (issue #934)

Cranelift 0.137 branched on the flags of `uadd_overflow` and the multiplies
only; a signed checked add or subtract was `add; seto; test; jne`. The
[Cranelift fork](../development/workflow.md#cranelift-and-regalloc2-forks)
takes the upstream rules for `sadd_overflow`, `ssub_overflow` and
`usub_overflow` (Wasmtime #14717), so each kept check is `add; jo` or
`sub; jb`. On x86-64 the compiler no longer replaces unsigned subtraction and
debug-build constant steps with an `icmp` on the result (issue #425); AArch64,
whose backend has no such rules, keeps that form. Instruction counts against
`5e7906ad`, with identical output:

| Program | Before | After | Change |
| --- | ---: | ---: | ---: |
| reverse-complement (2.5M input) | 656,759,429 | 603,009,387 | −8.2% |
| fasta 2,500,000 | 1,608,130,869 | 1,521,464,243 | −5.4% |
| fannkuch-redux 9 | 160,371,176 | 152,285,422 | −5.0% |
| regex-redux (250k input) | 2,541,075,263 | 2,505,730,957 | −1.4% |
| binary-trees 14 | 1,576,540,003 | 1,562,091,571 | −0.9% |
| k-nucleotide (250k input) | 6,365,167,778 | 6,326,091,692 | −0.6% |
| mandelbrot 2000 | 2,092,776,724 | 2,085,276,431 | −0.4% |
| n-body 500,000 | 328,091,878 | 327,091,479 | −0.3% |
| n-body clist 500,000 | 1,193,573,891 | 1,203,573,620 | +0.8% |

spectral-norm is unchanged. Program text shrinks 0.04% to 0.40% and compiler
instructions 0.2% to 0.3%. In n-body clist every innermost loop of `advance`
has the same per-pass count and the optimized IR is identical; the 20
instructions per step are 5 moves and a jump in outer-loop code whose
register assignment changed.

## Loads folded into branch compares (issue #935)

Cranelift 0.137 never merged a load into the instruction a block's branch
tests: the branch is lowered before the block's body, when no instruction
color was current, so `while limits[k] < r` was `mov (rows,k,8), %r; cmp; jl`.
Upstream has the same limit. The
[Cranelift fork](../development/workflow.md#cranelift-and-regalloc2-forks)
gives the branch its own color, so it merges a load under the rules a body
instruction follows (a single use, and no store or call between), on every
backend that merges loads. The x86-64 backend also merges a load on the left
of an integer compare, as `cmp %r, (mem)` or `cmp $imm, (mem)`; it merged
only a load on the right. The search loop is now
`add; cmp len; jae; cmp %r, (rows,k,8); jl`, 5 instructions per pass
(`experiments/kernels/indexed-conditions/`). Instruction counts against
`9dee6930`, with identical output:

| Program | Before | After | Change |
| --- | ---: | ---: | ---: |
| fasta 2,500,000 | 1,043,761,998 | 980,584,178 | −6.1% |
| regex-redux (250k input) | 2,519,233,464 | 2,513,778,748 | −0.2% |

fannkuch-redux, mandelbrot, n-body, spectral-norm, binary-trees and
reverse-complement are unchanged; k-nucleotide's difference is within its
run-to-run variation of 0.5%. Program text shrinks by up to 0.04%, and
compiler instructions change by −0.3% to +0.3%.

## Loop-exit blocks kept off the loop's allocation

A loop whose bounds-check failure path calls a reporting function before it
traps ran extra register moves on every pass. regalloc2 gave the failure
block the loop's depth, because Cranelift hands it over inside the loop's
span of the block order, and a value used by that call shared one bundle with
its uses in the loop, so the call's argument register became a requirement of
the whole loop. The
[regalloc2 fork](../development/workflow.md#cranelift-and-regalloc2-forks)
gives a block without successors depth 0 and, when it is entered from inside
a loop, gives each value's ranges in it a bundle of their own: the move into
the argument register runs on the exit edge. The fork's
`docs/cold-exit-block-splits.md` has the reproductions. Instruction counts
against `761f7813`, with identical output:

| Program | Before | After | Change |
| --- | ---: | ---: | ---: |
| n-body 500,000 | 327,092,611 | 323,092,572 | −1.2% |
| reverse-complement (2.5M input) | 603,009,834 | 602,718,127 | −0.05% |
| mandelbrot 2000 | 2,085,277,533 | 2,084,277,546 | −0.05% |
| regex-redux (250k input) | 2,505,731,496 | 2,505,963,327 | +0.01% |
| n-body clist 500,000 | 1,203,574,655 | 1,234,574,648 | +2.6% |

fasta, spectral-norm, binary-trees and fannkuch-redux are unchanged, and
k-nucleotide is within its run-to-run spread. The clist velocity kernel
(`experiments/kernels/clist/`) falls from 74 to 70 instructions per pass; the
other kernels are unchanged. Compiler instructions rise 0.07% to 0.22%.

n-body clist loses 62 instructions per step in `advance`'s velocity nest. The
unpatched allocator counted each failure block's use of the lengths of `dy`,
`dz` and `mag` at the inner loop's depth, which kept them in registers ahead
of a competing value; with that use at depth 0 they are spilled. The lengths
are reloaded on every outer pass and need not be (issue #943).

## Loop-nest header reads

A loop that caches a list's length and row address, or a clist's row count
and column addresses, read them before the innermost loop only, so a loop
nest read them again on every outer pass (issue #943). The reads now move
before the outermost enclosing loop that cannot resize, replace or retarget
the collection, and sibling inner loops share them; the
[collection architecture](../design/toolchain/02-architecture/collections.md)
has the rule. Instruction counts against `2d20ddf5`, with identical output:

| Program | Before | After | Change |
| --- | ---: | ---: | ---: |
| n-body clist 500,000 | 1,234,359,590 | 795,359,303 | −35.6% |
| fannkuch-redux 9 | 152,071,444 | 145,396,704 | −4.4% |
| k-nucleotide (250k input) | 6,333,662,438 | 6,331,082,087 | −0.04% |
| n-body 500,000 | 322,877,362 | 321,377,416 | −0.5% |
| n-body unchecked 500,000 | 322,877,023 | 321,377,198 | −0.5% |

fasta, spectral-norm, mandelbrot, binary-trees, reverse-complement and
regex-redux are unchanged. The clist velocity kernel
(`experiments/kernels/clist/`) falls from 70 instructions per pass to 58: with
the row count fixed across the nest, the pair loop gets a copy with four of
its six bounds checks, which is the copy that runs. Compiling these programs
takes 0.04% to 0.1% more instructions, and 4.7% for n-body clist, which gains
those loop copies; `compile_bench 1000 10 --workload aot` is unchanged (125.35
billion instructions, within 0.01%).

n-body's `advance` runs in the
[guarded numerical state pass](../design/toolchain/02-architecture/numerical-loops.md)'s
scalar loop, which uses no cached header. With the nest's ten header reads
left ahead of the guard, that loop had the same optimized Cranelift IR as
before and 17 more instructions per step (+2.6%): the allocator spilled the
step counter and added 13 register moves. The pass now returns those reads to
the fallback path, each before the loops that use it, and the scalar loop is
642 instructions per step against 645. Reads placed at the start of the
fallback instead leave it at 649, again with identical IR, so the remaining
variation is register allocation responding to code elsewhere in the
function; split placement is issue #939.

## B19: Compiler scale and caching

- Faster linking levers 1–4 shipped ([proposal](../proposals/faster-linking.md)):
  executable caching now covers `--compile` and `plenty script --compile` and
  reuses cached GCC search directories and deduplicated directory hashing;
  the embedded Linux runtime archives strip `.debug_*`, `.llvmbc`, and
  `.llvmcmd` at build time (each 18.6 → 10.4 MB, compiler binary −13.0 MB) and
  extract once into `DIR/runtime/` per build hash (cutting hello edit-loop peak
  RSS from 36.8 to 16.0 MB); and native Linux `cc` with `ld.mold`/`ld.lld`
  replays `cc -###` directly to the linker with byte-identical output and `cc`
  fallback. Paired local release medians on x86-64 Linux with mold: hello warm
  `--compile` 41.2 → 8.4 ms (−80%), hello edit loop 41.0 → 29.9 ms (−27%),
  hello warm single-file run 17.0 → 9.6 ms (−44%), `semantic_search` warm
  `--compile` 45.0 → 14.0 ms (−69%), and `semantic_search` edit loop 115.7 →
  101.0 ms (−13%).

- Warm single-file executable hits skip bundled-runtime extraction (issue #699).
  The measured no-op shebang median fell from 16.35 to 6.56 ms while preserving
  source/toolchain/native-input checks. See the
  [startup measurements and method](../development/script-startup.md).

- Cached collection element facts (issue #6), linear declaration/large-enum
  match checking (issues #53/#71), parallel native emission and the large-function
  single-pass allocation fallback (issues #55/#56) shipped. More than 2,048
  branch arguments select the fallback with a code-size/speed tradeoff.
- Operation checking/native IR construction/compilation run across cores with
  byte-identical output for any worker count (local PR #131); lookup, frame
  validation, tail-call preparation and adapter scans also parallelize
  (local PR #136). Declarations resolve once (issue #59, local PR #158).
- Compiler peak memory was measured at about 1.8 KB/source line for checking
  and 2.8 KB for object emission after exact-length syntax lists/40-byte tokens,
  duplicate-body removal and earlier release of tokens/operations
  (issues #422/#54). Whole-program check work is linear in instructions and
  std imports no longer enable per-function whole-program work (issue #57).
- Content-addressed compiled-function reuse shipped (issue #144, local PR #176).
  Buffered cache hashing/shared decoded stencils reduce repeated work
  (issue #316). Whole-object cache validation includes module text/import
  resolution (issue #317 stage 1, local PR #385).
- Generic naming is linear; template/program instance limits and dependency
  depth bounds permit finite declaration chains (issues #428/#430/#435,
  local PR #516). Templates release when no pending lowering needs them,
  reducing generic/ordinary checking memory from 1.92× to 1.37× in the
  recorded 200×200 case (issue #434, local PR #521). Instance-time substitution,
  moved template bodies, template-ID cache keys, symbol-keyed requirements and
  cheaper parser tokens reduced the checking instruction ratio to 1.37×
  (local PR #534).
- Cranelift 0.137's reused regalloc2 context reduced debug compile instructions
  4.2–4.7% in recorded workloads (issues #153/#421, local PR #528).
  Reusing cleared Cranelift Functions reduced ordinary construction allocation
  from 20.3 to 4.9 KB/function
  ([measurements](../development/profiling-allocation-results.md#reusing-function-storage)).
- Batched codegen results preserve deterministic output with fewer messages
  (local PR #368). Mimalloc removed glibc arena-lock contention, so the measured
  16-thread run was no slower than eight (issue #315, local PR #386).
  Linker preference chooses mold/lld while preserving overrides
  (issue #314, local PR #367).

## Compiler architecture assessment

A source-based [refactoring proposal](https://github.com/plentylang/completed-proposals/blob/main/compiler-refactoring.md)
records the compiler boundary assessment, file/symbol maps, alternatives and
validation gates. Its six steps are delivered: structured diagnostics (issue
#691), scoped recorder and teardown state (#692), the `op` and syntax-layer
splits (#693, #694), grouped pipeline state (#695) and a frontend lookup
profile that changed no representation (#696). The legacy stack syntax is
removed (#698). No speedup is claimed; remaining scope stays in the backlog.

## B19: Profiling and concluded investigations

Stock builds report [object, linker and total wall times](../design/toolchain/01-building/commands.md#build-timings) with `--timings`, including the reason a build skipped linking.

`--features profile` exposes hotpath timing/calls/allocations per phase
(issue #150, local PR #188); finer lowering/ownership/native rows and isolated
compile_bench workloads supported investigations #301–#305 (local PR #343).

| Investigation | Recorded outcome |
| --- | --- |
| #301 | Avoiding 128-bit slot split/join shifts halved AOT instructions and reduced register-allocation work 70% (local PR #351). |
| #303 | Borrowed loan-graph operations and liveness-buffer reuse cut ownership-check instructions 40% (local PR #352). |
| #302 | Shared token/nominal names first cut checking instructions 8.8% and allocations 25% (local PR #357); shared structural/callable children and FxHash tables brought the broader check-workload reduction to about 20% (local PRs #383/#389). Investigation closed. |
| #305 | The mixed-workload checking ratio was attributed to cache/TLB misses, not algorithmic work. |
| #304 | Warm-cache work was measured at roughly 45% frontend and 18% linking; [linking experiments](../proposals/faster-linking.md) record levers. |
| #59 | Parallel parsing, speculative lowering and declaration parallelism were evaluated but not adopted: small gains and higher peak memory. Declaration reuse landed. |
| #321 | Mimalloc and skipped command-line teardown were retained; arenas/bump allocation were measured and not adopted (local PR #388). |
| #317 | Stored syntax trees/separately compiled module artifacts did not pay; the investigation identified imported-interface lowering as a prerequisite for a useful lowered-module cache (local PR #392). See [module-cache investigation](../development/module-cache-investigation.md) and [module-edit baselines](../development/module-edits.md). |
| #1115 | Replaying lowered modules could skip at most 20% of a real application's edit-build instructions before its own costs, so no prototype was built. Syntax trees are already released per function, which cuts peak live heap 32% on a 20,000-unit program; streaming emission could cut at most 7% more. See the [2026-12-28 re-evaluation](../development/module-cache-investigation.md#re-evaluation-2026-12-28). |
| #436 | Substitution-environment lowering offered at most 2.6% and was set aside. Instance registration/header tokens explain the remaining generic gap. Closed. |
| #437 | Code placement affects SIMD measurements; retained [placement research](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/placement-research.md), no compiler fix. Closed as investigated/deferred. |
| #440 | Cranelift alias regions gave no gain and no sound general partition; reference targets can span frames/rows/fields/payloads. `test_memory_order` guards against unsound regions (local PR #529). |
| #441 | Cranelift 0.137 dead-store elimination was qualified against call/atomic cross-thread handoffs; release concurrency/coverage tests and >1 GiB frame diagnostics guard the contract (local PR #530). |

These outcomes are not active claims. Any revisit follows **B19** in the
[backlog](../backlog.md), with new evidence.

## B19: Traps and arithmetic lowering

One object-wide trap-site table and cold function check blocks reduced the
recorded 200×200 object size 34% and single-core emission 9%
(issue #420, local PR #505). Debug `cmp; jcc` overflow checks reduced that
benchmark's text 5.5% (issue #425, local PR #525). Cranelift 0.137 fuses unsigned
add/all multiply checks and keeps pooled float-mask lanes in registers
(issue #439, local PR #528).

PC-relative trap tables and executable `ud2`/SIGILL resume-to-report helpers
reduced recorded text 14% debug/11% release and compile instructions 7–9%
(issue #425, local PR #531). Libraries/fuzz/coverage retain helper calls.
Issue #425 was closed as deferred to upstream changes, not as proof that every
check/frame/spill cost disappeared. The [runtime reference](../design/toolchain/02-architecture/runtime.md)
owns the contract; upstream revisit gates are in **B19** of the [backlog](../backlog.md).

The Linux foreign-handler fixture repeats signal delivery until the tested read
completes, instead of assuming a scheduling delay puts the reader in the syscall
(issue #689). Restarting reads receive a pipe byte after repeated signals;
non-restarting reads must report `EINTR`, with a bounded watchdog. Delayed-entry
regressions retain the later checked-overflow report in debug and optimized builds.
This changes test synchronization, not runtime handler behavior.

## B23: SIMD

Vector operations stay packed in a `std.simd` kernel inlined into its caller
(issue #1116). The inlined copy had made a native call for each operation, passing
its lanes through memory, whenever the inliner chose to keep the kernel's callees
as calls. Folding 4,096 `u32` items took 17.4 cycles per item
on a Ryzen 7 7840HS and takes 0.51.

Masks stay in registers from a comparison to `any`, `all`, `count`, `invert`,
`and_mask`, `or_mask`, `xor_mask` and `select` on optimized x86-64 builds
(issue #1117). `count` indexes a 64-bit table of nibble counts with the mask's
sign bits, because baseline x86-64 has no population count. Cycles per item over
4,096 items on the same CPU, before both changes and after:

| Kernel | Before | After |
| --- | ---: | ---: |
| `i32x4` comparison and `count` | 14.25 | 0.51 |
| `i32x4` comparison, `select` and `wrapping_add` | 51.6 | 0.51 |
| `f64x4` range test (`and_mask`) and `count` | 38.1 | 1.02 |

Numeric `std.simd` constructors and `to_tuple()` now preserve native lanes through
unpacking on optimized x86-64 builds (issue #929). Unborrowed matching numeric
tuples used by destructuring can remain in vector SSA; calls and addressable
values retain the ordinary representation. The scalar fallback and public ABI
are unchanged.

The retained `experiments/simd-boundaries/` probes compare unchanged source at
main `56365416` with this lowering. The projection loop falls from 129 executed
instructions per iteration (including caller-context helpers) to 9, matching
C's loop. At one million steps, the public fixed-state x/y n-body probe falls
from 2,024.686M instructions to 545.684M, with same-session median time falling
from 253.75 ms to 51.12 ms. All 35 state fields and both energy lines are exact
across nine step counts. These are explicit-SIMD source probes: the original
list-based benchmark remains at 1,995.708M instructions. Automatic aggregate
scalar replacement and bounded loop expansion remain separate work.


Float vectors now provide allocation-free `sqrt()` with scalar fallback and
baseline x86-64 packed lowering (issue #929). IEEE edge cases and chained
vector-register operations are tested. Public list-transfer overhead still
prevents the n-body magnitude path from approaching the packed-pointer probe;
this adds a numerical primitive, not a benchmark speedup.

List loads and stores are packed on optimized x86-64 builds (issue #929): one
unaligned vector move after the scalar bodies' bounds test, with `Nothing` or
`False` for a span that does not fit. An unborrowed `Option[Vector]` local,
`match` and `unwrap()` keep the loaded vector native. The retained
`experiments/simd-transfers/` kernel falls from 4,194 executed instructions per
two pairs at main `d6ed6f91` to 79 with nested `match`; scalar source runs
36 and C 16. Header reloads, length arithmetic and bounds tests for each
transfer account for 44 of the 79. An n-body variant using the transfers falls
from 11,304M to 985M instructions at 500,000 steps and remains above the
scalar source's 323M, which alone qualifies for guarded numerical state; the
benchmark source stays scalar and every benchmark binary is unchanged.

Indexed access through slice views (issue #929) adds `len_*`, `tail_*`,
`get_*` and `set` for the four vector types: a vector index into a `&[Lane]` or
`&mut [Lane]` view, trapping outside the view's whole vectors. Optimized x86-64
builds test the index with one comparison and move one packed vector; a `range`
loop over views bound before it tests each count once and keeps the original
loop as the trapping fallback. The same kernel runs 17 instructions per two
pairs against C's 16 and 75 through transfers; the extra instruction doubles
the vector index, where C steps a byte offset. The n-body variant falls to
828M instructions at 500,000 steps. It remains above the scalar source's 323M
because its `advance` holds calls and so does not qualify for guarded numerical
state: the same step with a scalar magnitude loop in a view function runs
859M. The benchmark source stays scalar and every benchmark binary is
unchanged.

The lane conversions `f64x2.to_f32x4()`, `f32x4.to_f64x2()`,
`f64x4.to_f32x4()` and `f32x4.to_f64x4()` (issue #946) lower to `cvtpd2ps`
and `cvtps2pd` in optimized x86-64 builds and round exactly as the scalar
casts do.

A reciprocal square root estimate for the n-body magnitude step, as the fast
C and Rust programs use, was measured and declined (issue #946). The
prototype narrowed `d2` to `f32`, took `rsqrtps`, widened, and refined with
two Newton-Raphson steps in `f64`; it printed the same nine decimals as the
scalar program at 1,000 and 50,000,000 steps. On Zen 4, median over eight
code layouts, it cut cycles per step by 1.4% at the default level (211.7
against 214.7 with exact vector `sqrt` and `div`) and raised them by 1.6% at
`x86-64-v3` (203.2 against 199.9). The step is a latency chain through spilled
promoted cells, and the estimate frees the divider without shortening it. The
estimate's bits also differ between Intel and AMD, between targets and
between build profiles, which would have been the only exception to
`std.simd`'s identical results. A deterministic estimate, an integer
bit-trick first guess on `f64` lanes and three refinement steps, needs
integer lane shifts and float/integer lane bitcasts in `std.simd`.
`experiments/nbody-rsqrt/`
records the measurements. The Cranelift fork keeps the unused
`x86_rsqrtps` instruction.

[Guarded numerical state](../design/toolchain/02-architecture/numerical-loops.md)
now accepts `get_*`, `set`, `len_*`, `tail_*` and float lane arithmetic on a
view of all rows of a promoted list (issue #929). A vector is built from and
split into the scalar variables of its lanes, as C and Rust n-body sources do
with `loadl`/`loadh`. A first version read and wrote the lists in place with
unchecked packed moves: it ran 398M instructions and was slower than the
scalar source, because each packed load followed scalar stores to the same
rows. At main `22b70d80`, the n-body variant with view accesses falls from
722.1M to 314.1M instructions at 500,000 steps, below the scalar source's
321.6M, with identical output. At 5,000,000 steps on one pinned core of a
quiet machine it runs 1,080M cycles in 232 ms against 1,185M cycles in 254 ms
for the scalar source (means of three sets of ten runs). The transfer
variants are unchanged, the benchmark source stays scalar and every benchmark
binary is unchanged.

[Automatic integer-column filter/count](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/simd-counts.md)
uses baseline SSE2 SIMD with scalar tails in optimized builds: 16 lanes for
8-bit, 8 for 16-bit and 4 for 32-bit integer columns (issue #904).
One/two total comparisons joined by `and`, inclusive/exclusive ranges, reversed
operands and up to two immutable same-type scalar captures are supported.

[List and view pipelines](../design/language/09-iteration/06-pipelines.md#automatic-simd)
use the same lanes for `filter`/`count()` and for wrapping or bitwise folds with
total maps, over 8- to 64-bit integers. The fold recognizer evaluates the
straight-line loop body symbolically, so a plain `for` loop over a list or shared
view with the same body also qualifies. Cycles per element on x86-64, one pinned
core, best of three:

| Kernel | 3 elements | 17 | 100 | 100,000 |
|---|---:|---:|---:|---:|
| Count equal bytes | 6.40 → 7.12 | 2.79 → 1.43 | 2.19 → 0.50 | 2.20 → 0.29 |
| Count `i32` above a bound | 6.44 → 7.16 | 2.79 → 1.86 | 2.33 → 1.02 | 2.26 → 0.86 |
| Sum `u8` | 5.44 → 6.84 | 1.81 → 1.21 | 1.35 → 0.39 | 1.31 → 0.29 |
| Multiply, add and sum `u32` | 5.95 → 6.61 | 2.67 → 1.81 | 2.18 → 1.18 | 2.11 → 1.11 |
| Sum `i64` | 5.43 → 5.79 | 1.80 → 1.82 | 1.35 → 1.15 | 2.12 → 1.12 |

Consumed lists, including temporaries, use the same lanes. Their loop copies each
scalar out of its row, a shape the recognizer first missed. Per element,
instructions exclude building the list, and nanoseconds also exclude freeing it:

| Consuming kernel | 3 elements, instructions | 17, instructions | 100, ns | 100,000, ns |
|---|---:|---:|---:|---:|
| Count equal bytes | 23.7 → 27.0 | 14.1 → 5.9 | 0.61 → 0.06 | 0.67 → 0.03 |
| Count `i32` above a bound | 23.7 → 27.0 | 14.7 → 6.5 | 0.61 → 0.13 | 0.62 → 0.12 |
| Sum `u8` | 10.7 → 19.0 | 6.0 → 3.3 | 0.25 → 0.05 | 0.27 → 0.06 |
| Multiply, add and sum `u32` | 11.7 → 16.7 | 7.0 → 6.0 | 0.42 → 0.17 | 0.43 → 0.17 |
| Sum `i64` | 10.7 → 12.7 | 6.0 → 5.9 | 0.60 → 0.33 | 0.32 → 0.34 |

No program in the tree has such a loop on a hot path, so these are kernel
results only.

The initial [std.simd](../design/stdlib/simd.md) module provides four concrete
numeric vector shapes, masks, checked/wrapping arithmetic, selection, safe list
access and scalar fallback. [Bounded lowering/local promotion](https://github.com/plentylang/completed-proposals/blob/main/std-simd/implementation.md)
avoid repeated materialization in supported kernels. Direct integer wrapping
reductions avoid the spill reproduced in issue #444. These are delivered
subsets, not automatic packed generic arrays or a backend switch. Remaining
extensions stay **B23/B76** in the [backlog](../backlog.md). This delivers the
initial SIMD stage of the [memory and parallelism assessment](https://github.com/plentylang/completed-proposals/blob/main/memory-parallelism-and-simd.md),
which remains partly implemented for its public allocator design.

## B74: Collection hashing

Named enums with supported key payloads now use structural hashing in sets and
dictionary keys. Variant tags and all payload fields participate; nested named
enums, tuples and classes, including custom cleanup, are supported. Anonymous sums with supported members also qualify; their active member tag
and structural value define identity. Floats, boxes and recursive types remain excluded. These general key types use keyed runtime hashing. Supported finite enum and tuple domains with at
most 256 values use the bitset specialization described here. See [collections](../design/facilities/01-builtins/collections.md).


Collections use SipHash-2-4 with a per-process OS key (issue #329; issue #747
later moved to SipHash-1-3 with direct `str`, `bytes` and scalar key paths), and record
traversal performs linear field-offset work per pass (issue #330). The built-in `KeyType` constraint now exposes the same key admission rule on
functions, methods, classes and enums; see [generics](../design/language/07-generics/index.md#keytype).
Custom-cleanup keys use the same structural identity without making their
cleanup obligations copyable.

Class keys hash their fields rather than their addresses. Move-only class keys,
and enums containing them, transfer on insertion and owned extraction; lookups
and views borrow them. Set algebra and key-view `to_set()` create independent
copies, and affine `keys_snapshot()` requires an owned temporary, matching
`values_snapshot()`. Keys containing custom cleanup support borrowing,
transferring updates, in-place filtering and owned extraction. Non-mutating
algebra, `to_set()` and explicit copying reject them. Duplicate insertion keeps
the existing key owner and destroys the incoming owner. Regression tests cover
nested cleanup, generic boundaries, duplicate ownership and allocation failures.

### Small enum sets

The initial specialization used one membership word for payload-free named enums
with up to 64 variants, without entry/order/hash buffers or entropy reads.
The [wider implementation](#wide-enum-bitsets) extends this to 256. The collection owner
still allocates once. Membership, length, insertion/removal, same-type set
relationships and algebra use bit operations. Shared iteration uses immutable
canonical enum values, while normal source loans remain enforced. Mixed
operations with dictionary key views retain their existing semantics.

Allocation-failure tests cover the remaining owner allocation and allocation-free
mutation; boundary tests cover 1, 63, 64 and 65 variants. These initial
measurements cover payload-free enums at revision `f4aba2de`. Reproduction at
that revision is
`cargo build --locked --bin plenty` (without instrumentation features), then
`python3 scripts/bench_enum_sets.py target/debug/plenty --output /tmp/enum-sets.json`:
the same first 64 variants are exercised in a 64-variant bitset and a 65-variant
hash set. It checks equal results and alternates execution order. Native programs
use `--release`; measurements are observations, not performance assertions.

Measured on x86-64 AMD Ryzen 7 7840HS, with 200,000 rounds and median of five
runs per case. Each lookup round probes 64 values; each mutation round adds and
removes all 64. Union combines two disjoint 32-member sets; copy duplicates a
32-member set. These timings describe these workloads on this machine, not a
general speed guarantee.

| Workload | Bitset (seconds) | Hash fallback (seconds) | Speedup |
| --- | ---: | ---: | ---: |
| Lookup | 0.081969 | 0.357319 | 4.36× |
| Add and discard | 0.339045 | 1.598463 | 4.71× |
| Union | 0.012670 | 1.210755 | 95.56× |
| Copy | 0.013672 | 0.461085 | 33.72× |

### Finite payload enum sets

The finite-payload stage (`82bd5231`) extended bitsets to named enums and tuples
whose complete domains contain at most 64 values, recursively composed of booleans and named enums/tuples.
The compiler checks sums and products against the limit before generating
canonical values and variant offsets. Membership encodes the active payload with
mixed-radix indexing; algebra still operates directly on the mask. Immutable,
16-byte-aligned metadata includes nested inline records, preserving stable shared
references without runtime caches or allocations. The runtime type descriptor
now carries an optional finite-domain descriptor.

Tests cover nested multi-field enum/tuple values, every member of a 64-value
domain, the 65-value hash fallback, singleton/Option payloads, mixed dictionary views,
copying and iteration after source destruction, and allocation failure. The
benchmark at that revision also supports `--payload` to compare a six-boolean variant (64 values)
with the same variant plus an unused extra case (65 values). Integer/string
payloads and classes keep hash storage; the [wider implementation](#wide-enum-bitsets)
extends the finite-domain threshold to 256.

On the same AMD Ryzen 7 7840HS, 200,000 rounds and medians of five runs with
`--payload` produced the following observations. The workload counts match the
[payload-free benchmark](#small-enum-sets), but each key now carries six boolean fields.
These are measurements of these workloads, not general speed guarantees.

| Workload | Finite bitset (seconds) | Hash fallback (seconds) | Speedup |
| --- | ---: | ---: | ---: |
| Lookup | 0.584369 | 1.961403 | 3.36× |
| Add and discard | 1.594221 | 7.373249 | 4.62× |
| Union | 0.011405 | 4.927148 | 432.02× |
| Copy | 0.015694 | 1.980686 | 126.21× |

### Wide enum bitsets

Finite enum and tuple domains select their mask width from the complete type
domain: one 64-bit word for 1–64 values, two words for 65–128, and four words for
129–256. Operations dispatch to the selected width, including scalar membership,
popcount and algebra for the smallest domains. Clearing or draining preserves the
selection; sparse membership never narrows it. All alternatives fit within the
existing insertion-order storage, so collection owners do not grow. The canonical payload-free
tag table grows from 64 to 256 entries (one shared 4 KiB table); finite payload
metadata remains proportional to domain size and inline layout. Wider masks do
not change key admission or dictionary storage. No target-specific SIMD is needed.

Boundary tests cover 64/65, 128/129 and 256/257 values, including hash fallback.
Randomized membership and mixed-end iteration tests exercise every word; native
checks cover nested enum/tuple payloads, set algebra, dictionary views, copied
values, owner failure and allocation-free mutation.

Requested heap storage measured with the runtime's actual buffer capacities
(excluding allocator overhead and immutable type metadata):

| Members | Bitset bytes | Payload-free hash-set bytes |
| ---: | ---: | ---: |
| 0 | 176 | 176 |
| 4 | 176 | 496 |
| 64 | 176 | 4,272 |
| 128 | 176 | 8,368 |
| 256 | 176 | 16,560 |

Both owners are 176 bytes on this x86-64 build. The hash comparison uses a
257-variant enum and inserts the same tags without pre-reservation. Payload
hash rows can require more storage; canonical payload data is shared per type,
not part of these per-owner heap figures. For example, one eight-boolean variant
emits 256 × 16-byte canonical slots plus 256 × 128-byte payload records: 36 KiB
of shared value data, plus descriptors and alignment. This can outweigh the
heap saving for a small number of sparse sets; the optimization trades static
data for faster operations and smaller per-instance storage. Reproduce with
`cargo test -p plenty-runtime wide_enum_set_storage_measurements -- --nocapture`.

The benchmark accepts `--size 64|128|256`, `--payload`, `--members`, and
`--workloads`. Without a baseline compiler it adds unused variants to force a
257-value hash domain. `--baseline-compiler` instead compares identical programs
against an older compiler; this also checks the existing 64-value specialization.
Every result is checked, execution order alternates, and JSON records individual
wall and child CPU times as well as medians.

The wide-domain comparison uses the pre-change 64-value compiler, native
`--release` compilation without runtime instrumentation, and an AMD Ryzen 7
7840HS. Reported ratios use median user-plus-system CPU time over five runs.
Other work was running on the host; CPU time excludes scheduling waits but
cannot remove effects on clock speeds and caches. These are workload-specific
observations, not speed guarantees.

For the full-domain cases, 50,000 rounds each probe all values, add and remove
all values, union two disjoint half-domain sets, or copy a half-domain set.
Payload cases use seven or eight boolean fields. Sparse cases use four values
spread across the 256-value domain (two per input set) and 1,000,000 rounds.
Reproduce a full-domain case with:

```sh
cargo build --locked --bin plenty
python3 scripts/bench_enum_sets.py target/debug/plenty \
  --baseline-compiler /path/to/pre-change/plenty \
  --size 256 --payload --rounds 50000 --runs 5 --output /tmp/wide-enums.json
```

Use `--members 4 --rounds 1000000` for sparse cases, and omit `--payload` for
payload-free enums.

Speedups over the older hash-backed implementation:

| Domain / workload values | Lookup | Add/discard | Union | Copy |
| --- | ---: | ---: | ---: | ---: |
| 128, payload-free | 3.75× | 4.23× | 136.24× | 115.01× |
| 128, boolean payload | 4.15× | 4.46× | 696.99× | 410.92× |
| 256, payload-free | 3.56× | 4.12× | 198.95× | 192.41× |
| 256, boolean payload | 4.38× | 4.48× | 1342.00× | 849.87× |
| 256, four payload-free values | 2.91× | 3.64× | 4.47× | 8.90× |
| 256, four payload values | 3.64× | 3.79× | 26.00× | 22.92× |

[Raw measurements](data/enum-bitsets-256.json) retain every wall/CPU sample,
medians, settings, compiler hashes and the 64-value comparison. The gains at
both wider sizes and in sparse cases support the 256-value cutoff.

The 64-value comparison uses seven alternating runs: 2,000,000 rounds for union
and copy, 200,000 for lookup and mutation. Relative throughput changes against
the old scalar implementation were lookup +0.3%, add/discard +3.5%, union +1.4%, copy +163.6%. These are measured
medians, not guarantees of changes this small. Width is encoded once in the
storage alternative, with scalar operations for small domains. Copying reuses
the validated representation and allocates only the new owner, avoiding storage
reclassification and unnecessary reservation or membership counting.

## Selected-field column zip (issue #888)

Unadapted `clist` columns zipped together now use a shared cursor over their
shorter remaining range, with column pointers prepared once. Named and partially
advanced owned column plans preserve their positions; callbacks, filtering and
lent iterator state retain the general left-first pull path. The source owner
loans remain active throughout consumption.

The retained C/Plenty and IR probes in `experiments/kernels/clist-zip/`
attribute internal pending options, nested pull control and duplicate counters.
On the selected-field kernel, the static innermost-loop instruction span drops
from 43 to 8 for explicit zip and from 43 to 10 for zip/fold; indexed access stays
at 8 and scalar C at 7. These spans are not elapsed-time speedups. See the probe
for traced paths, whole-program instruction counts and remaining limits.

## Conditional callback captures (issue #891)

General call-site inlining now reuses the immutable scalar capture snapshots
already maintained for leaf callbacks. A conditional fold over two `clist`
columns no longer reloads the closure address and captured threshold each row;
its standalone and actual inlined loops both drop from 10 to 8 instructions,
matching the explicit column loop. Scalar C uses 7 because it folds a field
load into the floating addition.

The retained probes in `experiments/kernels/scalar-captures/` compare isolated
IR variants before the compiler change and verify snapshot movement, branch
assignment, closure replacement, mutable and borrowed captures, and float edge
cases. Whole-program instructions fall from 44,158,729 to 40,881,853 with the
same checksum. This is an instruction-count result, not an elapsed-time claim.

## Immediate sum mappers (issue #1019)

An immediate `map_or` closure with immutable scalar captures can keep
its snapshots in locals and pass them directly to the selected mapper.
The receiver, eager default and captures retain their evaluation order.
Match arms that produce an unmanaged sum can pass known success payloads
through `?`, including a boolean used as a branch condition. Overflow still
propagates through the original error path.

The retained probes in `experiments/kernels/sum-closure/` isolate the
callback and exercise it in a full dictionary scan. In the isolated x86-64
kernel the chained function shrinks from 583 to 68 bytes and shares the
explicit match's machine code. In full scans with unique and repeated keys,
the chained version retires about as many instructions as the explicit match.

## Checker intervals (issue #952)

The checker's [integer intervals](../design/language/03-types/intervals.md)
decide which arithmetic is infallible and pass the verdict to code
generation as `Op::Proved`, so the check is omitted exactly where the error
is. Code generation's own
[value bounds](../design/toolchain/02-architecture/emission.md#value-bounds)
still remove further checks, with the error left in the contract.

Against `584acca1`, one pinned core of a Ryzen 7 7840HS, `perf stat -r 5`,
three interleaved rounds (load average 2.4 to 4.1 from another task's builds
on other cores), identical output; cycles and time are the range of the
rounds:

| Program | Instructions | Cycles | Time |
| --- | ---: | ---: | ---: |
| fasta 25,000,000, before | 10,434.6M | 7,010M to 7,030M | 1,507 to 1,513 ms |
| fasta 25,000,000, after, generator returning `i64` | 10,434.6M | 7,045M to 7,073M | 1,513 to 1,522 ms |
| `field-rng` `fill_bounded`, before | 4,920.5M | 4,928M to 4,951M | 1,044 to 1,049 ms |
| `field-rng` `fill_bounded`, after, returning `i64` | 4,920.1M | 4,919M to 4,923M | 1,042 to 1,061 ms |

fasta executes the same instructions in the same loops and takes 0.5% more
cycles. Its hot loop is sensitive to where it is placed (the effect
investigated under issue #437): the previous fasta source, compiled by this
compiler to the same assembly as before, has that loop 32 bytes further into
its 64-byte line and takes 7,307M to 7,335M cycles, 4% more.

fasta's and `field-rng`'s loops are unchanged: value bounds had already
removed their checks, and intervals now remove the errors from their
signatures. Where only intervals prove the arithmetic, each loop loses its
overflow branches (`experiments/kernels/intervals/`, instructions per pass):

| Kernel | Before | After |
| --- | ---: | ---: |
| `(x & 1023) * 1000 - 500000` | 10 | 8 |
| `i64(x) * 3 - 7`, `x` an `i32` | 9 | 7 |
| `-(x % 1000) * 5` | 20 | 18 |

Compile time, `compile_bench 1000 10 --workload aot` on cores 0-7, five
interleaved runs: 442 to 469 ms before, 438 to 470 ms after (medians 448 and
445); 64.45 against 64.69 billion instructions (+0.4%).

At the time of these measurements, a method ending in a call stayed out of
the inline plan, so fasta's generator returned the local it stored.
[Terminal accessor inlining](#terminal-accessor-inlining-issue-958) now removes
that boundary for cleanup-free wrappers whose terminal targets also inline;
the benchmark keeps its equivalent local-return idiom.

## CPU levels (issue #962, stage 1)

[CPU levels](../design/toolchain/01-building/linking.md#cpu-levels) let an
executable use x86-64-v2 or x86-64-v3 instructions after a startup check.
Output is identical at every level for every program measured.

AMD Zen 4, one pinned core, nine interleaved rounds over five million steps
(n-body) or the argument shown, medians, after
[paired divisions and square roots](#paired-divisions-and-square-roots):

| Program | Instructions, x86-64 → v3 | Cycles, x86-64 → v3 |
|---|---:|---:|
| n-body, per step | 652 → 552 | 220.7 → 216.8 (-1.8%) |
| n-body, `std.simd` magnitudes, per step | 621 → 540 | 214.9 → 200.2 (-6.8%) |
| n-body, list of classes | -4.1% | -1.2% |
| mandelbrot (4000) | -23% | 0% |
| spectral-norm (2000) | -5.9% | -0.7% |
| fannkuch-redux (10) | 0% | 0% |

The v3 gain is three-operand VEX removing register copies: n-body's step has
112 register copies at x86-64 and 15 at v3, and 187 → 171 stack loads and
73 → 71 stores. Before paired statements, the same change saved 6.7% of
n-body's cycles (236 to 220); paired statements already removed most of that
time, and copies are cheap on Zen 4, which eliminates many at rename. Mandelbrot is latency-bound. Six padded n-body variants shift
`advance` in 16-byte steps; their minimum cycles per step are 219.5 to 221.3
at x86-64 and 216.0 to 217.3 at v3, so the gain is not a placement effect.
x86-64-v2 emits the same instructions as x86-64 in every user function of
these programs.

## `f64x4` as two `f64x2` halves (issue #962, stage 3)

[`std.simd.f64x4`](../design/stdlib/simd.md#values-and-construction) lowers
to two 128-bit `f64x2` halves at every CPU level. In n-body's magnitude loop
it costs the same as the work written with `f64x2`; the remaining difference
is the scalar tail.

AMD Zen 4, one pinned core, five million steps, three interleaved rounds over
eight padded layouts that shift `advance` in 16-byte steps; minimum per
layout, median across layouts. The ten pair distances are computed as five
`f64x2`, two `f64x4` and two scalar pairs, or eight `f64x4` lanes plus one
`f64x2`:

| Program | Cycles per step, x86-64 | v3 | Instructions, x86-64 | v3 |
|---|---:|---:|---:|---:|
| Scalar | 220.4 | 216.6 | 652 | 552 |
| `f64x2` magnitudes | 214.8 | 199.8 | 621 | 540 |
| `f64x4` magnitudes, scalar tail | 225.7 | 215.9 | 667 | 539 |
| `f64x4` magnitudes, `f64x2` tail | 213.3-214.0 | 200.2-200.8 | 617 | 540 |

With an `f64x2` tail the loop runs the same vector arithmetic as the `f64x2`
version (5 `sqrtpd`, 5 `divpd`, 20 `mulpd`, 10 `addpd`) and the same time.
With a scalar tail, the two remaining distances are
[paired](#paired-divisions-and-square-roots) by assembling lanes
(`xorpd`, `movsd`, `movlhps`) and the loop has 42 more register copies and 14
more spills. Layout spread is at most 3 cycles.

## `f64x4` in `ymm` registers (issue #962, stage 4)

At `--cpu x86-64-v3`, optimized `std.simd.f64x4` and `mask64x4` values are one
256-bit `ymm` register each, through x64 lowering rules in Plenty's Cranelift
fork (see [`std.simd` lowering](../design/stdlib/simd.md#rust-relationship-and-initial-limits)).
Results are bit-identical to x86-64, x86-64-v2 and the unoptimized scalar
bodies. Only a function that performs an `f64x4` operation uses `ymm`
registers, and one whose 256-bit form the backend rejects is rebuilt with two
halves. For 22 sample programs (examples, the fixed-state fixture and two
`f64x4` probes), every object is byte-identical to the stage 3 compiler's
except the probes' optimized v3 objects; `examples/plot.plenty`, whose
`std.plot` functions hold `(f64, f64, f64, f64)` tuples, is unchanged.

AMD Zen 4, core 0, release compiler, `PLENTY_CACHE=off`, three interleaved
rounds, minimum per program. List kernels over 1024-element `list[f64]` views,
cycles per element:

| Kernel at v3 | `f64x2` | `f64x4`, two halves | `f64x4`, `ymm` |
|---|---:|---:|---:|
| `y = a * x + y` (no FMA) | 0.572 | 0.788 | 0.576 |
| `x / y` | 2.432 | 2.394 | 1.204 |
| `sqrt(x)` | 4.411 | 4.426 | 2.255 |

Zen 4 executes 256-bit `vdivpd` and `vsqrtpd` at the per-lane rate of two
128-bit operations, so division and square root double. `axpy` is limited by
loads and stores; one 256-bit store per four elements matches the `f64x2` loop
and removes the halves' extra work. On Intel cores whose dividers are 128 bits
wide (Skylake to Golden Cove), 256-bit division and square root have twice the
reciprocal throughput of the 128-bit forms, so they are expected to gain
nothing per lane, while addition and multiplication have two 256-bit ports and
are expected to gain as on Zen 4. No Intel machine was available to measure.

n-body, five million steps, eight padded layouts, median across layouts
(cycles per step / instructions per step), at v3:

| Program | Two halves | `ymm` |
|---|---:|---:|
| `f64x2` magnitudes | 200.3 / 540 | 200.3 / 540 (unchanged code) |
| `f64x4` magnitudes, scalar tail | 216.0 / 539 | 213.7 / 523 |
| `f64x4` magnitudes, `f64x2` tail | 200.5 / 540 | 207.6 / 550 |

The magnitude loop is one `ymm` loop, but n-body is not limited by it: the
fixed-state pass keeps the bodies in scalar variables, so most of `advance` is
scalar arithmetic and spills. Once a function holds a 256-bit value, every
float spill and register move in it is 256 bits wide; the scalar spills of
`advance` double in width, and the `f64x2`-tail variant is 7.1 cycles slower
per step. A [prototype of narrow spills](#narrow-spills-beside-256-bit-values-issue-969-not-adopted)
later recovered 0.4 cycles, so spill width does not explain the difference on
Zen 4. Building an `f64x4` from scalar lanes pairs them in two
128-bit halves (`vmovlhps`) and joins the halves with `vinsertf128`. Inserting
each lane into the 256-bit value instead (`vbroadcastsd` and `vblendpd`) measured
211.2 cycles per step with the `f64x2` tail and 210.5 with the scalar tail, so
neither form is better for both variants; the halves match the lowering below
x86-64-v3.

## Narrow spills beside 256-bit values (issue #969, not adopted)

In a function that holds a 256-bit value, the Cranelift fork gives every
float-class value a 32-byte spill slot and moves it with `vmovupd %ymm`,
scalars and 128-bit vectors included. A prototype gave a value a 32-byte slot
only if its type is 256 bits wide and kept 16-byte slots, moved with VEX
`vmovdqu %xmm`, for the others. It needs a spill slot size per virtual register
in regalloc2 (`Function::vreg_spillslot_size`), so the Cranelift fork would
require the regalloc2 fork instead of accepting the crates.io release. The
measured gain does not justify that dependency, so the change was not adopted.

n-body with `f64x4` magnitudes and an `f64x2` tail
(`experiments/nbody-spills/nbody_f64x4.plenty`), `advance` at
`--cpu x86-64-v3`:

| `advance` | Fork | Prototype |
|---|---:|---:|
| 256-bit stack loads and stores of float registers | 303 | 6 |
| 128-bit stack loads and stores of float registers | 0 | 304 |
| Frame size, bytes | 14,720 | 13,568 |
| Instructions per step | 403.2 | 401.2 |
| Cycles per step | 185.4 | 185.0 |
| Cycles per step, `f64x2` magnitudes (identical code) | 178.5 | 178.4 |

AMD Zen 4, core 3, release compilers, `PLENTY_CACHE=off`, two million steps,
eight padded layouts, 21 interleaved rounds, minimum per layout, median across
layouts. Other builds ran on the machine during the measurement; the minimum
selects the undisturbed runs, and the `f64x2` program, whose code is the same
from both compilers, repeats within 0.3 cycles per layout. Output is
identical. No Intel machine was available to measure.

On Zen 4 a 256-bit load or store costs the same as a 128-bit one, so spill
width is not what makes this variant slower than the `f64x2` one: 6.6 of the
7 cycles remain and are not attributed. `advance` builds each 256-bit operand
from scalar variables and takes the result apart again, and has 59
`vzeroupper` instructions before calls and returns.

The prototype is on unpushed local branches named `claude/issue-969`:
regalloc2 commit `d9bb4e3` and Cranelift fork commit `289d8bb4d0`. In it a
scalar still has a 16-byte slot, the low half or low lane of a 256-bit value
keeps that value's 32-byte slot, and the single-pass allocator keeps 32-byte
slots.

## Unused range elements (issue #973)

Recognized direct 64-bit unit-step range loops whose body neither reads nor
borrows their element omit its stores and updates, retaining only the
remaining-iterations counter. Their length, start and step must match the
validated range-entry facts, so manual `while` counters that could be read
after the loop are unaffected. Stored ranges, reversed ranges, narrower
elements and other steps retain their existing lowering. The iterable's
evaluation, count validation and early-exit behavior are unchanged. Mandelbrot's `in_set` now uses `for _ in range(ITERATIONS)`
with an escape `break`, replacing the manual `while` counter and its
`unchecked:` increment.

The retained kernels, C comparison and instruction evidence are in
`experiments/kernels/unused-range/`. See [loop counter
checks](../design/toolchain/02-architecture/emission.md#loop-counter-checks)
for the lowering's restrictions.


## Bounded integer arguments (issue #972)

`Bounded[T, lo, hi]` keeps its nominal checking type while native values and
calls use the width of `T`. Its compiler-known `.get()` copies the field
without taking a local address, preserving shared receiver borrow checks.
Ordinary user-class calling conventions and runtime aggregate slots are unchanged.
The isolated spectral-norm helper drops its 32-byte borrowing frame and its
integer loads/stores. Both bounded matrix inner loops fall from 22 to 17
instructions on baseline x86-64; the equivalent C loops use 14.

The initial spill-fix delivery retained the unchecked spectral-norm benchmark.
Its measured bounded rewrite had 17/17 instructions against the original's
16/18, failing the
individual-loop nonregression gate even though total retired instructions at
`n = 2000` fall slightly (2,724.495M to 2,724.415M). Nine interleaved pinned-core
samples give median CPU times of 162.05/160.58 ms, with overlapping ranges;
this is evidence of no whole-program regression, not a reliable speedup claim.
Issue #977 investigated the remaining latch move and jump. The checked-in
kernels, IR variants, raw samples and reproduction instructions in
`experiments/kernels/bounded-arguments/README.md` record the attribution and
x86-64-v3 comparison. This delivery removes the
compiler spill. The [benchmark adoption](#bounded-spectral-norm-benchmark-issue-972)
uses the subsequently qualified latch scheduling.


## Terminal accessor inlining (issue #958)

Small wrappers ending in an accessor or another inlined direct call can now
inline into their callers. The wrapper must have no managed inputs or locals,
and every terminal target must itself be selected for scalar-leaf or general
inlining under the existing size bounds. Recursive, indirect and remaining
native tail calls keep their enclosing body out of this plan. Native tail-call
lowering and shared cleanup are unchanged; managed outer wrappers remain calls.

This fixes both `Rng.next` ending in `self.seed.get()` and an independent user
accessor chain. On baseline x86-64, the isolated bounded generator loop drops
from 7 instructions plus its 13-instruction callee to 12 instructions, matching
the equivalent unsigned C kernel. A checked user-accessor sum drops from 8 plus
its 6-instruction callee to 6 instructions; C uses 5 because it hoists the
unchanged field load. The remaining invariant-load limitation is the kind recorded in closed
issue #938, whose proposed hoisting change was declined after measurement.

Five interleaved pinned-core fasta runs (`n = 5,000,000`) retire 2,572.780M
instructions before and 1,957.818M after for the tail-accessor version, versus
1,961.159M for the unchanged local-return benchmark. Median CPU times are
349.98, 311.23 and 309.16 ms respectively; the latter two ranges overlap.
Exact output agrees with the benchmark fixture. Synthetic 1000-unit AOT
compilation uses 0.065% more instructions; real-program compile probes and raw
sample ranges are retained in `experiments/kernels/accessor-tail/README.md`,
with the Plenty/C kernels and CLIF substitution variants. This main-based
implementation is independent of issue #972's native Bounded representation.

## Paired declared-vector experiment (issue #967)

The native continuation integrates existing adjacent-magnitude pairing with
vector state, preserving scalar dot association and velocity-update order.
On the measured Zen 4 host, AVX2 wide n-body drops from 299 to 293 instructions
per step and improves median cycles by 6.23–6.61% against current v3 Plenty
across eight candidate function placements. The unpaired form remains slower;
baseline halves also remain slower than current baseline Plenty. Raw samples
retain outliers and zero-step controls.

Four-rounding-mode randomized/IEEE checks cover all state fields, final masked
exception flags, immutable masses, unaligned guarded boundaries and nonpositive
NULL trips. NaN payloads and trapping exception order are not promised.
No production compiler, public vector API or collection layout changes here.
The source-level continuation was subsequently rejected for adoption; its
[rejection record](#rejected-declared-vector-adoption-issue-967) preserves the
result and remote branch. See the retained experiment
`experiments/declared-vectors/paired.md` for attribution, raw data and reproduction.

## Scalar floating-load folding experiment (issue #980)

The qualified local experiment in `experiments/kernels/fp-load-folding/`
separates two barriers to folding spectral norm's input load into a multiply:
a body/latch block boundary and recursive multiplicity from register-only
successor arguments. The frontend candidate coalesces only optimized x86
scalar load/multiply/loop-carried-add opportunities without an owning-loop
continue. The backend candidate retains direct use counts and existing
side-effect, same-block and adjacency restrictions. Floating division,
multiplication and addition keep their original order.

The bounded A/AT loops fall from 17/17 to 16/16 instructions. Whole-program
instructions fall 5.8726%, while CPU time is effectively unchanged. Unchecked
spectral norm changes 16/18 to 17/17, and one small clist loop gains an
instruction; this is not a general per-loop nonregression result. Compilation
instruction costs rise about 0.23–0.28%. Explicit native integration with the
independent issue #977 scheduling candidate reaches C's 14/14 instructions.

The standalone candidate passes the complete uncached Plenty suite, focused
loop/trap/alias tests, f32/f64 optimized and fast-compile probes, six backend
use-state units, 684 native-ISA filetests and 2,048 bit-exact native matrix
cases with floating-exception parity and protected spans. The allocator check
retains the same 15 existing precise-output mismatches as its baseline; no
expectation was blessed. Fourteen benchmark output hashes match. Patches,
CLIF controls, native verifier and counter samples retain the evidence.

This experiment preserved the standalone candidate and its qualification. The
[production adoption](#scalar-floating-load-folding-issue-980) measures the
complete compiler with both backend changes.

## Scalar floating-load folding (issue #980)

The production and CLIF harness lockfiles select Cranelift `94ed85d10c`, which
keeps direct use counts and limits recursive use-count propagation to producers
that can be merged by instruction operands. Register-only successor arguments
and exception contexts still count as direct uses. Existing load-sinking
constraints preserve memory effects and trap ordering.

Plenty emits the latch test in the last body block for a single eligible
[scalar reduction](../design/toolchain/02-architecture/emission.md#loop-layout).
The bounded spectral-norm inner loops, including their inlined copies, fold
the input load into `mulsd` or `vmulsd`. The x86-64 loops go from 15 to 14
instructions per pass, matching GCC 16.2.1. The x86-64-v3 loops go from 14 to 13
and retain one extra instruction compared with C, a register zeroing before
integer-to-float conversion. The clist n-body momentum loop keeps its separate
latch and its original instruction count.

At `n = 2000`, spectral-norm retires about 160 million fewer user-mode
instructions on each CPU profile. CPU-time samples do not establish a speedup.
Across 38 sources, every observed loop-count change is a spectral reduction.
The native matrix verifier checks 2,048 cases across four rounding modes,
floating exception flags, protected span boundaries and over-limit early
returns. The Cranelift allocator integration run retains 15 assembly-output
mismatches with identical diagnostics at the two pins.

## AVX scalar conversion experiment (issue #1015)

Cranelift reuses the constant numerator's register for the
upper-lane input to an AVX signed integer-to-`f64` conversion. It requires an
adjacent scalar division as the conversion's sole use. The division reads
the converted low lane and takes its upper lane from the numerator. The
spectral-norm loops keep the numerator in a register. In a separate probe an
indirect call caused a spill, making the conversion depend on the reload.

Both bounded spectral-norm matrix loops go from 13 to 12 instructions per
pass on `x86-64-v3`, matching the isolated GCC kernels. Division, multiplication
and addition keep their order, and the input load remains folded into the
multiply. Neither matrix loop gains a spill. A native
comparison passed 2,048 bit-exact guarded-span cases across four rounding
modes, including floating exception flags and over-limit early returns.

The compiler and CLIF harness both pin published Cranelift revision
`8a6a6cbbf3`. At `n = 5500` on a Ryzen 7 7840HS, median spectral-norm
runtime fell from 1.581 s to 1.518 s. The patch, measurements and test
commands are in `experiments/kernels/avx-conversion/`.

## Declared-vector prototype (issue #967)

The bounded experiment in `experiments/declared-vectors/` compares matched
scalar, inline-array, ordinary and array-backed domain classes, existing SIMD,
C, and executable native SSA substitutions after the inline-array prerequisite.
No public `std.vector`, production lowering or benchmark replacement is delivered.

The direct recurrence has 9 scalar-local instructions, 18 array instructions,
16/15 existing SIMD instructions (baseline/v3), versus C's 7. Inlined domain
classes still materialize aggregates: 136 instructions per iteration for three
plain fields and 395 for an array-backed class. Native SSA substitutions reach
7 for two halves and 5 for a wide AVX2 vector, while preserving ordered scalar
semantics and constructing inactive operands before floating-point operations.
The dependency chain has similar cycles despite fewer instructions.

For the complete n-body state, native AVX2 wide uses 299 instructions per step
against current Plenty's 395. Its median cycles over one million steps are
181.84M versus 178.94M, with nonoverlapping sample ranges in this session. The whole-program
speedup gate has **not passed**. Baseline halves also lose to the current
program. Directly changing list storage to a fixed array regresses substantially;
local-hoisted variants show that inline storage alone does not remove access
and aggregate-copy costs. Production programs remain unchanged.

The retained experiment records instruction attribution, raw samples, source
compilation costs, full-state comparisons, randomized finite-state checks,
signed-zero/subnormal/infinity/NaN cases, exception parity and guard-page width
checks. It tests one explicit native ABI on one x86-64 host; general collection
layout, Vec4 and public API qualification remain outside this delivery. The
candidate preserves scalar ordered reduction/sqrt/div and does not integrate
current adjacent-magnitude pairing; this result does not reject all possible
native lowerings.
[Outstanding SIMD scope](../backlog.md) remains in B23; issue #967's vector adoption was subsequently rejected.


## Integer latch scheduling experiment (issue #977)

A local Cranelift experiment schedules integer-tested backedge arguments before
its condition, letting old-counter uses finish before its increment. The bounded
spectral-norm loops fall from 17/17 to 15/15 instructions, and the unchanged
unchecked benchmark falls from 16/18 to 16/16. Whole-program counts fall 11.74%
and 5.87% respectively; CPU samples overlap. The generated 1000-unit AOT
compilation probe increases 0.036% in instructions. No loop proof, arithmetic
check, floating operation or trap changes.

The isolated fork commit `d27f16528a` passes the complete cache-disabled Plenty
suite, focused loop/proof regressions, the fork's egraph and x64/AArch64 tests,
and native bitwise/escape controls. Pinned-allocator filetests retain precisely
the same 15 existing expected-output mismatches as the baseline. The patch,
kernels, raw samples and reproduction instructions are retained in
`experiments/kernels/counted-latch/`.

This milestone delivers qualification and the user-authorized publication of
`d27f16528a` to the Cranelift fork. The [issue #972 adoption](#bounded-spectral-norm-benchmark-issue-972)
selects it in the production and harness lockfiles. The
[escape-latch continuation](#counted-escape-latch-experiment-issue-977) qualifies
a further local reduction from 20 to 18 instructions. Issue #978 subsequently
removed the excess scalar copies and back jump in the standalone kernel.
The [floating-load delivery](#scalar-floating-load-folding-issue-980)
removes the remaining matrix load from the scheduled loop.


## Bounded spectral-norm benchmark (issue #972)

The production and CLIF harness lockfiles select the published Cranelift
`d27f16528a`. Spectral-norm uses `Bounded[i64, 0, MAX_N]` arguments and proved
`Index.from` conversions, removing its `unchecked:` arithmetic suite. Matrix
helpers guard their lengths to establish the argument bounds; command-line
validation and the algorithm's floating operation/reduction order are unchanged.

On x86-64, the bounded A/AT inner loops use 15/15 instructions versus the
previous production benchmark's 16/18, and the same new backend's unchecked
16/16. On x86-64-v3, the corresponding counts are 14/14, 15/17 and 15/15.
The experiment in `experiments/kernels/bounded-arguments/adoption/` retains
instruction lists and separate production/rewrite comparisons.
Nine alternating samples at `n = 2000` reduce whole-program instructions
2,724.604M→2,404.684M against production; median CPU times are 155.70/154.49 ms.
Against the unchecked benchmark on the same new backend, instructions fall
2,564.684M→2,404.684M and medians are 155.83/154.11 ms. CPU ranges overlap,
so this meets the measured nonregression gate without establishing a reliable
CPU speedup. Uncached source-compilation instructions rise 0.168%; raw samples
and ranges are retained with the experiment.
This milestone adopts the published integer-backedge scheduling. The
[floating-load delivery](#scalar-floating-load-folding-issue-980) builds on
it.


## Counted escape latch experiment (issue #977)

The original escape kernel used 18 instructions per pass with the local
candidate against the published d27 backend's 20 and C's 15. A
positive-entry private countdown in a loop with an early `break` uses a nonzero
latch; x64 reuses its decrement
flags and hoists dead-on-exit critical-backedge register copies, allowing the
empty edge's unconditional jump to collapse. The three remaining scalar copies
belong to issue #978. Zero/final counts, early exits and unordered floating
comparisons retain their behavior.

The candidate is recorded in `experiments/kernels/escape-latch/`, including the
local fork patch, baseline/candidate assembly and all 38 source-program loop
counts. It is separate from issue #972's production adoption of d27 (local PR
#1271) and from the [floating-load delivery](#scalar-floating-load-folding-issue-980).
Plenty shipped the private countdown lowering and retained the backend patch
as an experiment. Issue #977 was closed as deferred after rechecking against
production Cranelift `2986d9c583`. The full patch still leaves the original
standalone SSE2 loop at 16 instructions. It brings the inlined reproduction
from 20 to 18 and standalone and inlined Mandelbrot from 16 to 15. The retained
experiment records the narrower variants and their tradeoffs.

## Mandelbrot scalar-copy investigation (issue #978)

The x86-64 escape kernel and benchmark use 20 instructions per pass, including
six scalar copies. The scalar GCC kernel uses 15 instructions, including three
copies. Commuting only the second imaginary multiply lets its SSE2 result
reuse the loop's existing imaginary register and removes one backedge copy.
The experimental benchmark reaches 19 instructions per pass and retires 4.57%
fewer instructions at size 4000. All output bytes match the original and C.
The C/CLIF oracle passes 480,000 comparisons per profile, including unordered
inputs. AVX reduces the original loop to one scalar copy. Prioritizing
loop-edge coalescing in an allocator probe leaves the original loop unchanged
and increases the count in a rotated control.

The probes and measurements live in `experiments/kernels/escape-copies/`.
The fixed benchmark remains the compiler regression input.

The pinned Cranelift backend recognizes scalar floating-point recurrences on
optimized x86-64 without AVX. It keeps the imaginary update in its incoming
register, delays the real square past independent arithmetic, and saves the
unsquared update directly in the register used on the next pass. The unchanged
kernel and both the standalone and inlined benchmark loops go from six to
three scalar copies per pass, matching GCC. The backedge also becomes a direct
conditional branch, reducing the total from 20 to 16 instructions per pass.
The rewrite preserves cold layout and requires a fresh header parameter
for each execution. A backedge's values are indexed once, including for
wide loops whose candidates are rejected.
The compiler and standalone CLIF harness both pin the published Cranelift
revision `2986d9c583`. The retained patch, reproduction and measurements are
in `experiments/kernels/escape-copies/`.

## Rejected declared-vector adoption (issue #967)

The [archived proposal](https://github.com/plentylang/completed-proposals/blob/main/declared-vectors.md) preserves the candidate contract and evidence gates.

The source-level Vec3 prototype in local PR #1274 implemented the initial f64
API and private native-local lowering while retaining ordinary class storage.
Actual compiled Plenty n-body retired 22.25% fewer AVX2 instructions, but median
cycles were effectively tied (+0.24%; task-clock -0.47%). The default CPU
profile was 14.82% slower. The user rejected adoption; issue #967 is closed as
rejected and the prototype is not merged into main. No public `std.vector`,
compact vector layout, collection redesign or benchmark rewrite is delivered.

The implementation, detailed source report and raw sample identities are
preserved on remote branch `origin/codex/issue-967-source-vec3`, remote ref
`refs/heads/codex/issue-967-source-vec3`. Its report is
`experiments/declared-vectors/source.md`. Local raw evidence and exact compiler
binaries are archived under `target/merged-pr-evidence/pr-1274-rejected/`.
These are historical results, not a deferred implementation queue. Inline
arrays and the earlier native-only experiments remain independent deliveries.

## Reusing completed actor stacks (issue #1081)

GNU/Linux workers can exchange idle guarded stacks between callbacks. On
x86-64, 192 persistent HTTPS connections plus their acceptor reserved 193
stacks. After warm small GETs, their combined resident stack pages measured
7,720 KiB before the change, 40 KiB with one worker after it, and 160 KiB
with four. Each reading reproduced twice. Suspended actors still need
resident pages of their own.

Across eight paired rounds at 192 connections, throughput for a small GET,
a 16 KiB GET and a 1 KiB echo improved by 7.4%, 8.0% and 6.4% with one
worker and by 2.7%, 5.1% and 4.3% with four. At 64 connections the six
median changes ranged from −1.4% to +0.8%. These comparisons used the same
actor server before and after the change. The [Axum comparison](../development/http/actor-http-tls-comparison.md)
remains a separate qualification.

## Actor HTTPS request timing (issue #1081)

The equal-core benchmark can run the native 64-connection workload from
the checkout. A separate single-worker probe measures socket calls and
the intervals between them. The [request timing comparison](../development/http/actor-http-tls-comparison.md#where-the-single-worker-spends-time)
attributes 54–68% of the observed gap to the interval between a completed
write and the worker's next read.

Aligning each actor heap slot to 64 bytes increased the table by 8 KiB.
Across four paired rounds, single-worker throughput changed by −2.2% for
small GET, −1.5% for 16 KiB GET and +1.8% for echo. The experiment was
discarded. A second experiment skipped transfers and processing of empty
child-spawn request lists in `PinnedRoot.turn`. Across six paired rounds
the single-worker median changes were −2.6%, −1.1% and −1.7% respectively.
The original turn path remains in use. All six uninstrumented server
comparisons remained below 80% of Axum.

## Fresh callback entry (issue #1090)

A fresh actor callback on x86-64 GNU/Linux now inherits the worker's
signal mask directly. Its scheduler context is saved once before calling
the handler on a guarded stack. A regression test changes the actor and
scheduler masks independently across a checkpoint and a new turn.

Across four [paired HTTPS measurements](../development/http/actor-http-tls-comparison.md#fresh-callback-entry)
the mean small-GET interval between requests without a selector poll
fell from 2.65 to 2.30 µs. A worker still restores parked callbacks with
the full context switch. AArch64 keeps its existing entry path.

## Actor native guards (issue #1094)

[Actor HTTPS](../development/http/actor-http-tls-comparison.md#native-call-guards)
entered and left a suspension guard around native operations that could
never reenter Plenty. Identifying those imports and passing byte searches
and clock reads directly saved about 900 instructions per warmed small GET
on x86-64 GNU/Linux. Generated-code tests check both the unguarded scan
and protected stage setup. Charging at function entries remains.

## Local readiness delivery (issue #1091)

Pinned workers publish scalar watch messages without starting a heap copy
and can claim idle actors directly in FIFO order. A worker checks rebuilds
and mail under one lock. The HTTP selector and local ticket window now
both hold 64 entries. Regression cases cover reserved capacity, stale
incarnations, repeated readiness and returning a claim on pause.

In the [paired HTTPS runs](../development/http/actor-http-tls-comparison.md#local-readiness-delivery)
the mean one-worker interval between small GETs fell from 2.80 to 2.51 µs.
The larger batch may delay a newly ready socket. The throughput gap to
Axum remains on all three routes.

## Scoped request heads (issue #1097)

Complete actor requests used to build and destroy a header list even when
the handler read only the path. [Scoped handlers](../design/stdlib/actor-http-server.md#scoped-handlers)
borrow a validated head with one bounded wire copy. Streaming handlers
still receive owned heads. Both decoders use bounded byte searches when
gathering partial lines.

The [six-field HTTPS burst](../development/http/actor-https-instructions.md#scoped-request-heads)
retired 27% fewer instructions in Callgrind. At delivery the decoder held
384 extra actor heap bytes, down from 1,408. Fragmented heads still need
scratch capacity. Tests cover error ordering, allocation failure, borrowed
fields, reset, pipelining, expectations and trailers.

## HTTP field scans (issue #1096)

Repeated ASCII validation and scalar iteration dominated
[six-header requests](../development/http/actor-https-instructions.md#six-header-requests).
The compiler precomputes literal byte predicates and HTTP compares connection
tokens over borrowed bytes. Warmed Callgrind instructions fell 14% on x86-64
GNU/Linux. Tests cover binary sets, dynamic fallback, malformed fields,
mixed case, whitespace and close precedence. These measurements used owned headers.

## Actor HTTPS instructions (issue #1092)

Moving optional enum values with different payload layouts repeatedly
called a generic runtime walker. The compiler now selects eligible
payloads from the packed tags and repairs nested addresses directly.
HTTP avoids building byte tables for short spans, reuses common method
and field names, and skips impossible name matches. The actor transport
avoids redundant TLS reads and clock samples.

On x86-64 GNU/Linux, [warmed small GETs](../development/http/actor-https-instructions.md#warm-connections-after-local-readiness-delivery)
fell from 35,885 to 29,689 user instructions. Eight paired rounds per
worker count put [throughput](../development/http/actor-http-tls-comparison.md#instruction-counts-under-load)
at 79–85% of Axum across six comparisons. Scalar, empty and nested payload
cases and HTTP byte classification on both sides of the short-scan cutoff
have regression tests. Mixed-load tail latency remains unmeasured.

## Immediate enum moves (issue #1093)

A match could stage an inline payload several times before reading
its [tag and fields](../design/language/03-types/enums.md).
The native compiler now forwards a flat, unmanaged optional enum
parameter into a match at function entry. Each arm can read the
fields directly from the match temporary. The alternating optional
message loop on x86-64 GNU/Linux fell
from 114.5 to 69 instructions per pass. The match function shrank from
730 to 322 bytes. Broader forwarding slowed actor HTTPS. The entry
restriction restored the baseline server binary byte for byte. Tests cover
scratch slots, intervening calls, reassignment and nested payloads.

## Actor checkpoints, message dispatch and decoded heads

Three follow-ups reduced work on x86-64 GNU/Linux. Each measurement
covers a different workload.

| Change | Measurement |
| --- | --- |
| A worker keeps its active checkpoint budget in a thread-local counter and refills it on entry and resume (issue #1098). | In a warmed HTTPS burst with only a Host header, checkpoint helpers fell from 1,559 to 1,409 instructions per GET. |
| Eligible nested matches dispatch directly on packed tags. Fresh flat optional payloads can use their inlined constructor storage (issue #1099). | The alternating message loop fell from 69 to 18 instructions per message. |
| The compiler repairs eligible tuple payloads inside sums using the known field layout (issue #1100). | Returning a populated decoded head avoided one runtime walk. Median time for 200,000 requests in the decoder benchmark fell from 181.46 to 174.56 ms. |

The alternating message optimization produced a byte-identical actor
HTTPS server binary. In the [repeat 64-connection comparison](../development/http/actor-http-tls-comparison.md#warm-tls-throughput-after-checkpoint-changes)
on `a55a2af32`, five of six cases met the 80% Axum throughput target.
The one-worker small GET reached 79.45%.
