# Native actor guards

The stage in `guard.plenty` enables retained-stack instrumentation. Its
`started` callback calls the same byte search as the counted loop. The
million timed searches run outside an active handler, so checkpoints take
their inactive path. The whole-server experiment covers active handlers.

```sh
k=experiments/kernels/actor-guards
gcc -O2 -fno-tree-loop-distribute-patterns "$k/guard.c" -o /tmp/guard-c
target/release/plenty --compile --no-strip "$k/guard.plenty" -o /tmp/guard
target/release/plenty --dump ops,clif-opt,asm --dump-filter scan "$k/guard.plenty" -o /tmp/guard-dump
target/kernel-harness/release/plenty-kernel-harness "$k/guard.clif"
for bin in /tmp/guard /tmp/guard-c; do
    perf stat -e cycles:u,instructions:u taskset -c 0 "$bin"
done
```

Both print 6000000. On x86-64, compared with `0b7e1ce65`, the reduced
[CLIF variants](guard.clif) compile to 36 instructions for the original
wrapper, 28 without guards and 18 for the narrow call. The last has seven
frame, stack and return instructions, four saves and restores, four
argument moves around the checkpoint, a needle constant and two calls.
GCC uses 12 instructions including a call to `memchr`.

| Executed instructions per pass, excluding startup | Before | After | C |
|---|---:|---:|---:|
| Loop and inlined argument preparation | 24 | 11 | 6 |
| Native guard helpers | 14 | 0 | 0 |
| Entry or loop checkpoint | 9 | 9 | 0 |
| View construction | 6 | 6 | 0 |
| Search and dispatch | 59 | 46 | 32 |
| Total | 112 | 72 | 38 |

Callgrind 3.28 required the same actor reservation workaround as the
[HTTPS attribution](../../../book/src/design/stdlib/actor-https-instructions.md).
The C search includes its wrapper, one PLT jump and 19 instructions in
the AVX2 implementation of `memchr`. Plenty scans the short tail in scalar
code. Startup, including actor admission, is included in native timings.

## Mixed-load latency

Rebuild the [native client](../../../benchmarks/axum-reference/README.md)
and two actor servers. Supply a server core and three client cores, pinning
the Python probe on another core. Reverse the order and rotate core sets
between trials.

```sh
taskset -c 14 python3 -B experiments/kernels/actor-guards/mixed.py \
    /tmp/axum-target/release/examples/load 0 8,10,12 /tmp/before /tmp/after
```

Each client holds 16 verified TLS connections on one of `/`, `/16k` and
`/echo`, with 900 requests per lane. A persistent small GET probe discards
50 requests under load and measures 200 more, including Python overhead.
Pass `--samples 400` to reproduce the original longer trial. The native
client reports elapsed nanoseconds to the last and first lane finishes.
The script rejects a trial if even one lane could have finished during
sampling. It verifies the responses, final server counts and drain.
Percentiles use nearest rank. Keep the sample count fixed across runs.
This is a closed-loop comparison. It cannot characterize open-loop arrivals
or application deadlines.
