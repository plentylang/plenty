# HTTP field scans

The kernels search 24 bytes for a control byte other than horizontal tab.
The set is a literal. Each program prints 23000000. From the repository root
with the [kernel harness](../README.md) built, run

```sh
k=experiments/kernels/http-fields
gcc -O2 -fno-tree-loop-distribute-patterns "$k/scan.c" -o /tmp/scan-c
target/release/plenty --compile --no-strip "$k/scan.plenty" -o /tmp/scan
target/release/plenty --dump ops,clif-opt,asm "$k/scan.plenty" -o /tmp/scan-dump
target/kernel-harness/release/plenty-kernel-harness "$k/scan.clif"
for bin in /tmp/scan /tmp/scan-c; do
    perf stat -e cycles:u,instructions:u taskset -c 0 "$bin"
    valgrind --tool=callgrind --callgrind-out-file="$bin.cg" "$bin"
    callgrind_annotate --threshold=99 "$bin.cg"
done
```

On x86-64, comparing with `992922d67`, the reduced CLIF wrapper falls from
33 instructions to seven. The latter has five for the frame and return,
one for the table address and one call. The loop in the native helper
matches GCC at six instructions per rejected byte. It loads a byte, tests
the table, branches, increments, compares and branches back.

| Executed instructions per pass, excluding startup | Before | After | C |
|---|---:|---:|---:|
| Loop and inlined argument preparation | 34 | 13 | 6 |
| View construction | 12 | 6 | 0 |
| Generic dispatcher | 29 | 0 | 0 |
| Search including any table setup | 277 | 155 | 145 |
| Total | 352 | 174 | 151 |

The remaining difference includes the source view, passing its bounds,
checking the table length, handling an empty slice and the frame.

## Whole server

Build the [reference and actor servers](../../../benchmarks/axum-reference/README.md)
with symbols. On x86-64 GNU/Linux, Callgrind 3.28 rejects the 64 GiB actor
heap reservation. The optional preload library splits just that mapping into
contiguous 1 GiB pieces. Use it only with Callgrind. Leave the environment
variable unset for the usual one-field GET.

```sh
k=experiments/kernels/http-fields
gcc -shared -fPIC -O2 "$k/reserve.c" -o /tmp/reserve.so
BENCH_SIX_HEADERS=1 python3 -B "$k/profile.py" /tmp/actor-https /tmp/actor.cg /tmp/reserve.so
BENCH_SIX_HEADERS=1 python3 -B "$k/profile.py" /tmp/axum-target/release/axum-reference /tmp/axum.cg
callgrind_annotate --tree=both --threshold=100 --auto=no /tmp/actor.cg.1
```

Divide the first dump by 256. Exclude warmup and shutdown. Inclusive costs
overlap. Use native runs without the preload library for timing.

## Owned and compact request heads

Build the probe with the release compiler. Each run uses one pinned actor
with a large checkpoint budget. It repeatedly feeds the same request,
checks the route, persistence and expectation, collects End and resets the
decoder. There are no sockets or TLS. Run both modes on the same idle CPU.

```sh
k=experiments/kernels/http-fields
target/release/plenty --compile --no-strip "$k/heads.plenty" -o /tmp/heads
for mode in owned compact; do
    taskset -c 4 /tmp/heads "$mode" 6 4096 50000
    perf stat -e cycles:u,instructions:u taskset -c 4 /tmp/heads "$mode" 6 7 13000
done
```

Arguments after the mode are shape, maximum bytes per feed and repetitions.
Shape 1 sends the usual Host field. Shape 6 matches the six-field burst.
Shape 2 adds a long value for an 8,044-byte head. Try 4,096 and 127 bytes
per feed for this shape. The decoder caps each feed at 4,096 bytes.

Output gives completed repetitions, extra actor heap bytes while the last
head is live, and extra bytes after reset. The baseline includes the input
and fresh decoder. These are allocator charges including retained scratch
capacity. They exclude stack storage and do not measure peak memory.
Alternate execution order between rounds and divide elapsed time by the
completed count. Both modes in this binary use the improved line search.
To time the original search, build the owned loop with the baseline compiler
after removing the compact branch and its CompactHead import.
