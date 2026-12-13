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

[Measured kernels and HTTPS runs](../../book/src/development/http/actor-http-fixed-routes.md#resident-actor-state)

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

Sum the periods by leaf symbol for the worker profile. To identify a caller,
use `perf script -D -i "/tmp/actor-$workers.data"`. For a sample on a home
TID inside the checkpoint, read the record's file offset from the
`PERF_RECORD_SAMPLE` header and its stack-field offset from
`ustack: size …, offset …`. In this x86-64 recording the field begins with
an eight-byte size followed by the saved bytes starting at the stack pointer.

For example, in the one-worker recording the sample at file offset
`0x10370` hit checkpoint entry (`0x3c1db0`), with stack-field offset
`0xd8`. The caller's return address is the first stack word here.

```sh
od -An -tx8 -N8 -j $((0x10370 + 0xd8 + 8)) /tmp/actor-1.data
```

This yields `00000000002b94de`, the instruction immediately after the call
in the checksum loop. Use the offsets from each new recording. In this binary
add another eight bytes when the sampled instruction follows the prologue
push and precedes or is the matching pop. Sum the periods by return address
and divide by the total checkpoint period on the worker TIDs.

## Inline checkpoint charging

Build the original fixtures separately with the stock and candidate release
compilers. Keep the CPU route at 100,000 checksum iterations in both builds.
Use `fixed_routes.py` as above for five alternating pairs at each of one
and four workers. Time a fresh process for each row. Two pairs were added
after the first three because host load varied during measurement.

The CPU-only control uses `tests/fixtures/actor_http/fixed_work.plenty`.
Compile it with the same flags as the server. With `kernel` set to that
executable, run the following for each build on the same physical core:

```sh
WORKERS=1 BUDGET=1024 ATTACH=0 perf stat -e cycles:u,instructions:u \
    -- taskset -c 0 "$kernel"
```

The second number printed must be 32, the number of verified actor checksums.
For peer progress, run three pairs of 30-second mixed HTTPS trials per worker count. Set `server`
to each server binary and adapt the CPU sets to the host topology.

```sh
python3 -B tests/fixtures/actor_http/mixed_blocking.py "$server" \
    --tls --numeric --workers 1 4 --seconds 30 \
    --server-cpus 0,2,4,6 --client-cpus 8,10,12,14
```

The driver checks per-client progress, response contents, bounded latency and
shutdown. Its latency histogram reports upper bounds for the fast, CPU and
fetch routes and for delivery from the blocking worker. For the one-worker
matched-load control, run three pairs with `--workers 1 --seconds 15
--requests-per-lane 1800` and the same CPU sets. Each lane schedules 120
requests per second and can catch up after delays. Latency starts when the
client sends the request. Repeat with server CPU 4 in reverse build order.
The CPU 4 measurements also recorded per-thread CPU and run-queue deltas
from Linux schedstat around the timed workload.

For the C instruction comparison, compile the standalone loop as an object.
Its external slow call can modify the activation's remaining budget.

```sh
gcc -O2 -c experiments/actor-state/charge.c -o /tmp/actor-charge.o
objdump -dr --disassemble=charge_loop /tmp/actor-charge.o
```
