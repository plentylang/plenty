# Child socket and TLS handoff spike

The three probes use public Plenty APIs at commit `726a4f1f6`. Each passed 20 times on x86-64 Linux. The threaded probes use ordinary OS workers. The actor probe exercises the shipped single-worker stage.

| Program | What the run establishes |
| --- | --- |
| [tcp.plenty](tcp.plenty) | A thread can accept a loopback connection and move the stream to an ordinary worker. The worker creates its own selector, receives the stream's read event with key 42, echoes one byte, unregisters, and closes the stream. The peer receives the byte and EOF. |
| [tls.plenty](tls.plenty) | An ordinary thread can construct a server TLS session, drop the original config, and move the session to a worker. The worker completes a certificate-verified handshake for localhost and decrypts one application byte. It uses the repository's TLS fixtures and exchanges records in memory. |
| [serial.plenty](serial.plenty) | An isolated spawn hook accepts a socket and traps. Its parent receives a tagged `Down` and accepts a second connection in a fresh hook. That hook returns a child holding the stream and the child's `started` traps. Both peers see EOF without explicit child closes. The parent observes both trapped exits. |

## Run

From the repository root, set `PLENTY` to a compiler built at the commit above. The TCP and serial controls need permission to bind a loopback socket. The TLS control reads the test certificates relative to this directory.

```sh
export PLENTY_CACHE=off
set -e
for name in tcp tls serial; do
    "$PLENTY" --check "experiments/actor-handoff/$name.plenty"
    "$PLENTY" --compile "experiments/actor-handoff/$name.plenty" -o "/tmp/plenty-handoff-$name"
done
for attempt in $(seq 20); do
    /tmp/plenty-handoff-tcp
    /tmp/plenty-handoff-tls
    /tmp/plenty-handoff-serial
done
```

The serial probe prints two expected contained `unwrap on Nothing` diagnostics, followed by `two isolated traps, two Down notifications, two peer EOFs`. A successful worker run prints `worker selector, echo and peer EOF passed` or `worker verified TLS handshake and application byte`.

## Consequences for isolated spawn

In the [HTTP actor](../../stdlib/std/actor/http/server.plenty), the spawn hook accepts the stream and constructs the server session while it can borrow the acceptor's TLS config. It copies the factory and HTTP config. The child's `started` method creates its connection, calls `wire.start(context)` to install the watch, creates the user handler and prepares its HTTP buffers. Placing `started` on the child's assigned worker gives the HTTP connection a worker-local watch from the outset. General spawn hooks that register resources themselves need separate rules.

Test a one-time transfer of the provisional child heap after the existing spawn hook returns. Before publication the producer owns rollback. After publication the assigned worker owns all execution and retirement. This design keeps the acceptor borrow within the factory call and lets the child retain the session from the config generation that admitted it. It requires the copied factory, native resources and whole child state to support moving between workers. A concrete socket and session passing does not certify generic user factories or handlers.

The [TLS runtime](../../plenty-runtime/src/aggregates/tls.rs) rebuilds server settings from the config recipe when an actor heap is active. The ordinary-worker probe exercised its system-heap path. The [actor heap and descriptor registry](../../plenty-runtime/src/actor_heap.rs) and [file ownership hooks](../../plenty-runtime/src/files.rs) also assume single-owner runtime state. A worker-safe allocator and descriptor registration protocol must preserve a single owner through publication. If the private TLS graph cannot transfer intact, construct the session on the destination worker from an independently owned recipe for the admitted config generation.

Repeat the serial trap test across actual actor workers after that integration. Check both peer EOFs and tagged exits under descriptor reuse, owner identity during discard and exactly-once disposal. Run [TLS rotation](../../tests/fixtures/actor/tls_rotation.plenty) across worker boundaries and retire the acceptor before resuming the admitted child. These checks cover child-heap movable state and private TLS teardown that the independent controls leave open.
