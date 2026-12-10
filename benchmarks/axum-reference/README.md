# Single-worker HTTPS reference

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
The actor executable is optional.
