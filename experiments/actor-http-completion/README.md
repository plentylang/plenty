# HTTP completion accounting experiment

These patches reproduce two diagnostic builds from `e2d09cacb`, the last
commit used for the baseline measurements. The server at that revision
used acceptor credit. Current serving uses direct completion publication.
Both experiments change the point at which forced shutdown can observe a
completion. Their successful graceful reports establish exact counts only
for the measured workload.

The baseline uses the stock server. The credited patch passes the existing
request counter to each connection and increments it upon receipt of credit.
The direct patch increments that same counter when the response finishes
flushing and lets the connection advance immediately. Both keep the same
parallel stage counter implementation and the same handler, TLS, CPU work
and load generator.

Build one executable for each variant from the same commit, using Cargo's
default dev profile for the compiler and Plenty's default optimized output.
Set `variant` to `baseline`, `credited` or `direct` in the corresponding
clean worktree at `e2d09cacb`. Set `experiment` to the absolute path of this
experiment directory in the checkout containing the patches and reducers.

```sh
if test "$variant" != baseline; then
    git apply "$experiment/$variant.patch"
fi
cargo build --locked --bin plenty --target-dir target
target/debug/plenty --no-cache --no-strip --compile \
    tests/fixtures/actor_http/mixed_blocking.plenty -o "/tmp/$variant-server"
```

Use the fixed-route harness on Linux with eight physical cores. The measured
order was baseline/credited/direct, credited/direct/baseline, then
direct/baseline/credited. Each invocation starts a fresh server.

```sh
driver=tests/fixtures/actor_http/fixed_routes.py
python3 -B "$driver" "/tmp/$variant-server" --workers 4 --cpu-requests 48000 --fetches 0
```

For the separate instruction profiles, repeat once per variant at 799 Hz.
The reducer includes samples on the four actor threads throughout the server
lifetime. Its values estimate retired user instructions by summing sample
periods. The timing runs use the driver barrier around the client quotas.

```sh
perf record -F 799 -e instructions:u -o "/tmp/$variant.data" -- \
    python3 -B "$driver" "/tmp/$variant-server" --workers 4 --cpu-requests 48000 --fetches 0 \
    > "/tmp/$variant.jsonl"
perf script -i "/tmp/$variant.data" --comms "$variant-server" -F tid,event,period,ip,sym | \
    python3 -B "$experiment/leaf_profile.py" "/tmp/$variant.jsonl"
```

For the caller comparison, rebuild stock and direct separately with
`PLENTY_RUNTIME_RUSTFLAGS=-Cforce-frame-pointers=yes` on the Cargo build.
Compile the server and dump its own generic symbol index, then record as
above with `--user-callchains --call-graph fp` added to `perf record`.
Use the recorded binary's process name with `--comms`.

```sh
target/debug/plenty --dump ops --dump-std --dump-filter __plenty_generic \
    tests/fixtures/actor_http/mixed_blocking.plenty -o "/tmp/symbols-$variant"
perf script -i "/tmp/$variant.data" --comms "$variant-server" -F tid,event,period,ip,sym | \
    python3 -B "$experiment/callers.py" \
        "/tmp/$variant.jsonl" "/tmp/symbols-$variant/index.txt"
```

In the stock frame-pointer binary from the run data, the return addresses
`0x368565` in `PinnedRoot.turn` and `0x30cc4e` in `run_turn` both follow
calls to `plenty_op_117` with the descriptor at `0x492878`.
Its inline width is `0x7a0` and the type name starts at `0x2203b8`.
The compiler emits operation 117 in `src/codegen/inline.rs`, and the runtime
dispatches it to `ranges::copy_payload` in `plenty-runtime/src/aggregates.rs`.

[Measurements and interpretation](../../book/src/development/http/actor-http-fixed-routes.md#isolating-completion-accounting)

An additional comparison used the final implementation, including its idle
callback checks. With the same four-worker, 144,000-request workload, median
elapsed time was 8.075 s for the stock credit build and 5.460 s for direct
publication (32.4% less elapsed time). The six fresh servers ran in stock,
direct, direct, stock, stock, direct order. All had four lanes per worker and
reported 144,017 requests including probes and shutdown. The
[production check](production-check.jsonl) groups the rows by variant.
