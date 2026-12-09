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

## Checkpoint frequency in the checksum handler

To reproduce the diagnostic, copy `mixed_blocking.plenty` and its sibling
`fixed_route_probe.plentyi` to a temporary directory. In the copy only,
change `range(100000)` to `range(12500)` and repeat the checksum assignment
eight times in the loop body. Compile both fixtures with the same optimized
compiler and `--no-cache --no-strip`. Run the fixed-route driver as above
at one and four workers. Alternate the order between rounds. The checksum
and expected response bodies stay identical. The unrolled fixture gives
other actors fewer opportunities to run during each CPU request.

For caller attribution on x86-64, profile the original binary once at each
worker count. Point `server` at that binary and `workers` at the worker count.

```sh
perf record --user-callchains --call-graph dwarf,4096 -F 199 -e cycles:u \
    -o "/tmp/actor-$workers.data" -- \
    python3 -B tests/fixtures/actor_http/fixed_routes.py "$server" \
        --workers "$workers" --cpu-requests 48000 --fetches 0 \
    > "/tmp/actor-$workers.json"
homes=$(jq -r '[.lanes[].home] | unique | join(",")' "/tmp/actor-$workers.json")
perf script -G -i "/tmp/actor-$workers.data" --tid "$homes" -F tid,period,ip,sym
objdump -d --disassemble=plenty_actor_checkpoint "$server"
objdump -d --disassemble=__plenty_fn___plenty_class_MixedHandler.receive "$server"
```

Sum the periods by leaf symbol for the worker profile. For checkpoint samples,
read the immediate return address from the captured user stack at the offset
set by the checkpoint prologue. Match the return address to the instruction
after the call in the generated handler. The [checkpoint cost
measurements](../../book/src/design/stdlib/actor-http-fixed-routes.md#checkpoint-cost-in-the-cpu-route)
identify both addresses for the profiled build.
