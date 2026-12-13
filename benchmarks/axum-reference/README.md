# Equal-core HTTPS reference

Build the Plenty compiler from this checkout, then run these commands from
the repository root on x86-64 Linux. The driver requires CPU IDs 0, 2, 4,
6, 8, 10, 12 and 14 to identify eight distinct physical cores.

```sh
cargo build --release --bin plenty
target/release/plenty --compile examples/https_server_bench.plenty -o /tmp/ordinary-https
target/release/plenty --compile examples/actor_https_server_bench.plenty -o /tmp/actor-https
cargo build --locked --release --manifest-path benchmarks/axum-reference/Cargo.toml --target-dir /tmp/axum-target
python3 -B benchmarks/axum-reference/compare.py /tmp/axum-target/release/axum-reference /tmp/ordinary-https /tmp/actor-https > /tmp/https-results.jsonl
```

The ordinary server has one request worker and a dedicated admission thread,
both pinned to the same CPU. Axum uses one Tokio thread. The actor server uses
one pinned worker. The client checks the certificate, TLS version, HTTP
status, full response body and shutdown counts. The small GET returns 13 bytes,
the large GET returns 16 KiB, and the POST echoes 1 KiB. TLS handshakes and
shutdown are outside the timed interval. The 16 connections each have at
most one outstanding request. To compare throughput, compute the median
requests/s separately for each route and server. An ordinary/Axum ratio
of 0.80 meets the target for that route. Record per-request server CPU time
alongside throughput to expose client or host limits.


To compare two ordinary-server revisions, supply the Axum and candidate
executables followed by `--previous-ordinary /path/to/parent-server`.
For actor changes, pass the candidate as the actor executable and
`--previous-actor /path/to/parent-actor`. Both actor builds use the parallel
entry point with one worker. Compute actor/Axum and actor/ordinary ratios for
each route separately.

Pass `--workers 4` to give each server four physical cores and put the
clients on four other physical cores. Axum uses four Tokio runtime workers
for connections and Plenty uses four workers. With the default
`--workers 1`, Axum uses its current-thread runtime. Compare the median
actor/Axum throughput separately at each worker count and on each route.

## Native 64-connection actor comparison

The native load generator uses four single-threaded Rust processes, each
with 16 TLS 1.3 connections. This reproduces the higher-concurrency workload
for issue #1081. From the repository root, after building the actor executable
as above, run the following commands on an otherwise idle machine.

```sh
cargo build --locked --release --manifest-path benchmarks/axum-reference/Cargo.toml --target-dir /tmp/axum-target --bin axum-reference --example load
for workers in 1 4; do
    python3 -B benchmarks/axum-reference/compare.py /tmp/axum-target/release/axum-reference \
        --actor-only /tmp/actor-https --native-client /tmp/axum-target/release/examples/load \
        --workers "$workers" --count 800 --rounds 4 > "/tmp/actor-$workers.jsonl"
done
```

Add `--previous-actor PATH` for a paired comparison. Each JSONL file starts
with machine details and executable hashes. Each trial reports 51,200 timed
requests, 64 warmups and one shutdown request (51,265 in the server report).
The driver starts the clock after all clients have verified a warm response
on every connection and stops when the last process confirms completion.
It records aggregate throughput and CPU time. For per-request latency, use
the Python client or the [mixed-load probe](../../experiments/kernels/actor-guards/README.md#mixed-load-latency)
with `--native` to sample all 48 connections across three routes.
Compare the medians of `requests_s` for each server,
route and worker count separately. Keep the 16- and 64-connection results
separate because both concurrency and client implementation differ.

Set `BENCH_SIX_HEADERS=1` on the native comparison command for the
[six-field workload](../../experiments/kernels/http-fields/README.md).
Both GET routes send the same six fields to each server. The echo request
is unchanged. Unset the variable for the one-field baseline.

## Timing the single-worker request path

On x86-64 GNU/Linux the optional probe timestamps the server's socket calls
with the monotonic clock. Use a separate run for throughput. With the native
binaries built as above, run from the repository root.

```sh
cc -shared -fPIC -O2 -Wall -Wextra -Werror benchmarks/axum-reference/socket_phases.c -ldl -o /tmp/socket-phases.so
python3 -B benchmarks/axum-reference/compare.py /tmp/axum-target/release/axum-reference \
    --actor-only /tmp/actor-https --native-client /tmp/axum-target/release/examples/load \
    --socket-probe /tmp/socket-phases.so --workers 1 --rounds 6 --count 900 > /tmp/phases.jsonl
```

Each `phases_ns` value is the mean elapsed nanoseconds for one interval.
`receive` and `send` cover the socket calls. `received_to_send` starts
when the read returns and ends when the write starts. `sent_to_receive`
starts when the write returns and ends when the worker enters its next
read, usually for another connection. N requests provide N−1 complete
intervals between requests. These times include preemption and probe overhead.

This diagnostic depends on one receive followed by one send per request.
The driver rejects trials with unexpected call order or counts, including
short transfers that require extra calls. The probe observes `recv`, `send`,
`sendmsg` and `writev`. It applies only to these loopback fixtures.

The probe also marks the worker's next socket event after an `epoll_wait`.
The `gaps` object splits complete send-return to receive-entry intervals
into `with_epoll_wait` and `without_epoll_wait`. For each group, sum
`total_ns` across trials and divide by the group's summed `count` to get
the mean. The marker records any call, including a nonblocking poll.
Recompile the probe with the driver when changing revisions because they
share the event format. Add `--previous-actor PATH` to time a baseline
alongside the new actor and Axum.
