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
[HTTPS attribution](../../../book/src/development/http/actor-https-instructions.md).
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
`/echo`, with 900 requests per lane. By default an additional Python
connection discards 50 small GETs under load and measures 200 more,
including Python overhead. Pass `--samples 400` to reproduce the original
longer trial.

To measure each route directly, time requests on the 48 existing lanes.
This mode opens no extra probe connection.

```sh
taskset -c 14 python3 -B experiments/kernels/actor-guards/mixed.py \
    --native --samples 250 \
    /tmp/axum-target/release/examples/load 0 8,10,12 /tmp/before /tmp/after
```

Each lane discards 50 requests under load, times 250 exchanges including
client scheduling and response verification, then keeps sending requests
until it reaches 900. A fast lane never waits for slower lanes to finish
sampling. Once the connections close, each client pools 4,000 measurements
and reports nearest-rank p50, p99 and maximum latency in microseconds.
Compare per-route results across trials with the same mode and sample count.

In both modes the script checks that sampling ended before **any** lane
finished, then verifies request counts and server drain. Reduce the sample
count for both builds if a lane finishes too early. These closed-loop
measurements cannot characterize open-loop arrivals or application deadlines.
