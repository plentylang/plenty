# Per-turn actor state cost

`turn.plenty` runs one pinned actor through 100,000 self-messages. Each
turn mutates and checks the last inline word. The final counter must print
`1`. Build the same file with each compiler and vary only the array width.
For example, from the repository root:

```sh
for width in 1 32 256; do
    sed "s/^const width: i64 = 256$/const width: i64 = $width/" \
        experiments/actor-state/turn.plenty > "/tmp/actor-$width.plenty"
    target/release/plenty --no-cache --no-strip --compile \
        "/tmp/actor-$width.plenty" -o "/tmp/actor-$width"
    taskset -c 0 "/tmp/actor-$width"
    perf stat -e cycles:u,instructions:u -- taskset -c 0 "/tmp/actor-$width"
done
```

For the full server, use the fixed-route driver with 16 TLS connections,
48,000 CPU-route requests and zero fetches. The driver adds two fast
requests per CPU request. For each of the worker counts 1, 2 and 4, run
both binaries on fresh servers in alternating order and retain the JSON
rows. Use the same physical server and client CPU sets for both binaries.

```sh
target/release/plenty --no-cache --no-strip --compile \
    tests/fixtures/actor_http/mixed_blocking.plenty -o /tmp/actor-server
python3 -B tests/fixtures/actor_http/fixed_routes.py /tmp/actor-server \
    --workers 1 2 4 --lanes 16 --cpu-requests 48000 --fetches 0
```

[Measured kernels and HTTPS runs](../../book/src/design/stdlib/actor-http-fixed-routes.md#resident-actor-state)
