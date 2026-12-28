# Function storage and list-row measurements

Historical optimization measurements; see [Profiling the compiler](profiling.md) for the profiling guide.

## Reusing function storage

The B19 follow-up measured on 2026-10-22 reuses the cleared Cranelift `Function`
already held by each emission worker. Ordinary user functions take its buffers
before building IR and return them through the existing compilation path.
Cache hits and misses both clear function state. Generated adapters and
generator bodies still start with fresh IR; there is no additional pool or
Cranelift patch. Larger buffers can remain until that worker finishes.

On the AMD Ryzen 7 7840HS, pinned to eight physical cores
(`taskset -c 0,2,4,6,8,10,12,14`), a release `profile-alloc` build running
`compile_bench 1000 1 --workload aot --no-warmup` reported these exclusive
allocations (the profiler's KB/MB units):

| Allocation | Before | Reused storage |
|---|---:|---:|
| `build_user_function`, cache disabled, per call | 20.3 KB | 4.9 KB |
| Same phase, all 7,001 calls | 138.5 MB | 33.4 MB |
| Same phase, warm function cache | 138.5 MB | 33.5 MB |
| Whole run, warm function cache | 642.4 MB | 535.5 MB |

Function construction allocated about 76% less; total warm-cache allocation
fell about 17%. These replace the older 34.7 KB/function observation in B19;
other compiler improvements had already reduced that baseline. The whole-program
cache is disabled by `compile_bench`, so a warm run still builds each function's
IR. Baseline and changed 1,000-unit program objects were byte-identical.

Feature-disabled release binaries were then run in three alternating pairs
on the same cores, with no other agent builds or tests running. The default
Plenty compilation mode was used; times include checking, emission, runtime
extraction and linking. Disabled-cache and warm-cache processes used five
timed repetitions after one warm-up; each cold-cache process used a new empty
directory and one repetition without warm-up. Values below are medians of
the three process results; RSS is peak resident memory from `/usr/bin/time`.

| Units | Function cache | Before, ms | Reuse, ms | Before, MiB | Reuse, MiB |
|---:|---|---:|---:|---:|---:|
| 1,000 | Disabled | 438 | 402 | 116.3 | 117.1 |
| 1,000 | Cold | 527 | 534 | 94.9 | 97.1 |
| 1,000 | Warm | 307 | 313 | 120.1 | 120.0 |
| 5,000 | Disabled | 2,317 | 2,261 | 404.1 | 405.8 |
| 5,000 | Cold | 2,263 | 2,385 | 384.6 | 384.4 |
| 5,000 | Warm | 1,620 | 1,799 | 402.5 | 402.6 |

Latency differences changed sign between paired runs. For example, the three
5,000-unit warm-cache pairs changed by +1.6%, +24.2% and -0.4%; these noisy
runs establish no consistent speedup. Peak memory stayed similar on these
many-function workloads. The reason to retain this small change is its
allocation reduction without an extra pool or dependency.

A separate warm-cache `perf stat -e instructions,cycles` comparison pinned to
one core (`taskset -c 0`, 1,000 units, three repetitions plus warm-up) counted
11.811 billion user-space instructions before and 11.532 billion after
(-2.4%); cycles were 9.190 and 9.151 billion. This single pair supports lower
compiler work, while adding no reliable latency claim.

## Inline scalar list rows

Issue #509 found `std.diff`'s Myers loop spending most of its time in runtime
calls: on 3,000 dissimilar lines, `perf` attributed 30% of cycles to
`plenty_list_scalar_get`, 27% to the `Entries::get` it called and 19% to
`plenty_list_scalar_set`, against 21% in the `std.diff` functions. The access
forms were borrowed `&list[i64]` parameters indexed in `while` loops and list
fields of a `&mut` record read and written in the same loop. Only `for` loops
over an unchanged borrowed parameter hoisted a row view, so these forms called
the runtime per element.

Codegen now reads and writes borrowed scalar list rows inline through the
fixed offsets in `plenty-runtime/src/list_layout.rs` ([collections](../design/toolchain/02-architecture/collections.md#narrow-native-helpers)).
Screening came first: `--dump asm` of `std.diff.common_prefix` shows each read
as three loads from the owner, the index normalization, an unsigned compare
and the row load, with a cold call to `plenty_trap_list_index`; afterwards
`perf` attributes 94% of the cycles to `std.diff` functions and none to list
helpers. User-space instructions and cycles (`perf stat`, one run, pinned to
the eight physical cores):

| Benchmark | Instructions before / after | Cycles before / after |
|---|---:|---:|
| `dis.plenty` (3k dissimilar lines, Myers) | 33.31 / 12.85 billion | 7.79 / 3.49 billion |
| `bench.plenty` (all cases) | 81.10 / 38.73 billion | 17.90 / 9.24 billion |
| `large.plenty` (50k lines, 150 edits) | 7.51 / 7.18 billion | 2.59 / 2.37 billion |

Best of three interleaved runs of `bench.plenty`'s five-repetition minimums
(load average 0.5): dissimilar 3k Myers 265 to 100 ms, patience 265 to 100 ms;
repetitive 3k 7.8 to 3.9 ms for both; similar 3k Myers 2.03 to 1.94 ms;
large 50k Myers 38.4 to 36.2 ms, patience unchanged at 54 ms. Edit counts are
identical. The large case is dominated by splitting and interning lines. The
benchmark programs are outside the repository; issue #509 names them.

Compile cost is small: `--compile` of `bench.plenty` rose from 418.9 to 423.0
million instructions (1.0%), its executable's `.text` grew 644 bytes, and
`compile_bench 1000 10 --workload aot` stayed at 76.2 billion instructions.
`std.diff.middle_snake` grew from 3,320 to 4,168 bytes of machine code.

## Inline text in records

**Keep the seven-byte limit.** Wider inline values reduced memory use
for separately constructed labels of 8, 15 and 23 UTF-8 bytes. The
15-byte prototype fits the current field slot. Adopting it would
widen a standalone `str` from one word to two and affect arguments and
tagged values. The prototype measures none of those costs. A 23-byte
payload also adds 16 bytes to every row here. That space buys nothing for
empty labels or long shared strings.

### Reproduce the comparison

On Linux with a 64-bit little-endian target, build Plenty and run the
experiment on an available CPU. The CSV contains a row per case and layout.

```sh
cargo build --locked --bin plenty
taskset -c 10 python3 -B experiments/text-layout/run.py target/debug/plenty > run.csv
```

The runner first checks `check.plenty` with
[`plenty profile`](../design/toolchain/01-building/commands.md#application-profiles)
and allocation failure injection. A seven-byte slice succeeded without
allocating, an eight-byte slice failed and borrowing the same eight bytes
succeeded. With allocation enabled, 2,048 eight-byte slices requested
81,920 bytes. Copying one 96-byte owner into 1,024 rows requested no
additional storage. Reserving 2,048 versus 1,024 list rows added 49,152
bytes, giving a 48-byte stride.

The C prototype isolates the [record layout](../design/toolchain/02-architecture/values.md).
Each row has a 16-byte leading slot, an integer slot and one or two
slots for the label. The low bit distinguishes inline bytes from a pointer.
Heap text has a 32-byte header, payload padded to eight bytes and atomic
reference counts. The borrowing control stores a byte offset and reads a
fixed-width view into the input during traversal. It needs the source to
stay live. The model omits scalar boundary lookup, list bookkeeping,
generated code and call conventions.

### Results

Each process takes a prebuilt input, constructs 200,000 records, hashes
each ID and every label byte, then releases the records. Repeated inputs
cycle through eight labels, constructing a fresh result each time.
Unique inputs use a different suffix per row. In both sets half the
nonempty labels start with `é` and half use ASCII. Empty input has only
one possible label. For shared input, the owning variants retain one
96-byte ASCII label per array and copy the handle into every row. All
layouts produced matching checksums for every input.

The following rows show selected medians. The full 56 cases are in
`experiments/text-layout/results.csv`. Allocations and retained bytes
count requests for the record array and text blocks live before traversal.
Peak RSS includes the process and the source buffer, which stays live for
all layouts. The source occupies one byte plus the label width times
200,000, or 97 bytes for the shared case. Times cover construction,
traversal and release from prebuilt input. RSS is Linux `VmHWM`. Each median uses 11 fresh processes with
randomized layout order. Measurements on 2026-12-28 used CPU 10 on a
Ryzen 7 7840HS, Linux x86-64, GCC 16.2.1 `-O3` and glibc 2.44. Other
builds were active, so wall time includes variable scheduling delays.
Use the CPU times to check the direction of large differences.

| Input | Limit (B) | Stride (B) | Allocations | Retained bytes | Peak KiB | Wall ms | CPU ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| unique 8 B | 7 | 48 | 200,001 | 17,600,000 | 22,032 | 37.500 | 20.680 |
| unique 8 B | 15 | 48 | 1 | 9,600,000 | 12,688 | 15.518 | 9.234 |
| unique 8 B | 23 | 64 | 1 | 12,800,000 | 15,760 | 22.869 | 11.581 |
| unique 8 B | borrow | 48 | 1 | 9,600,000 | 12,688 | 16.758 | 7.777 |
| unique 23 B | 7 | 48 | 200,001 | 20,800,000 | 28,048 | 25.020 | 23.355 |
| unique 23 B | 15 | 48 | 200,001 | 20,800,000 | 28,048 | 25.085 | 23.354 |
| unique 23 B | 23 | 64 | 1 | 12,800,000 | 18,704 | 14.148 | 13.416 |
| unique 23 B | borrow | 48 | 1 | 9,600,000 | 15,632 | 9.548 | 9.232 |
| repeat 24 B | 7 | 48 | 200,001 | 20,800,000 | 28,304 | 25.468 | 23.733 |
| repeat 24 B | 15 | 48 | 200,001 | 20,800,000 | 28,304 | 24.553 | 23.623 |
| repeat 24 B | 23 | 64 | 200,001 | 24,000,000 | 31,376 | 27.300 | 25.739 |
| repeat 24 B | borrow | 48 | 1 | 9,600,000 | 15,760 | 10.030 | 9.400 |
| shared 96 B | 7 | 48 | 2 | 9,600,128 | 11,152 | 22.035 | 20.707 |
| shared 96 B | 15 | 48 | 2 | 9,600,128 | 11,152 | 22.344 | 20.809 |
| shared 96 B | 23 | 64 | 2 | 12,800,128 | 14,224 | 23.791 | 23.136 |
| shared 96 B | borrow | 48 | 1 | 9,600,000 | 11,152 | 19.868 | 19.584 |

At eight bytes the 15-byte variant saves 40 bytes per record. The
23-byte variant spends 16 of those bytes on the larger row. At 24 bytes
every owning layout allocates per field. For repeated long labels,
sharing an owner cuts the text cost to one 128-byte block. Borrowing
removes even that request when the input outlives the records.
