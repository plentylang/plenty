# Delivery and child construction experiments

These experiments address two design decisions for [multicore actors](../multicore-actors.md): how long to keep a retiring receiver's heap alive, and what an HTTP acceptor should pass to a connection worker. The Plenty controls use the compiler and runtime sources at `726a4f1f6` on x86-64 GNU/Linux. The concurrent experiments use explicit OS threads. A parallel Plenty stage remains to be implemented.

## Stage control and compiler checks

The private stage controller allocates a fixed directory of slots and worker loads. A root reservation counts against both limits immediately. The controller picks the least-loaded worker and rotates ties. Dropping the reservation retires its generation, including when dispatch never started. A worker can publish its own reservation once. An exhausted generation permanently consumes its slot. Only these short directory operations take the stage mutex.

The compiler checks a concrete node, message and error type and the specialized turn, child construction, destruction and copy functions. It follows helpers, callable targets and implicit cleanup. Messages and errors must support the existing copy operation and have independently transferable fields. Nested lists of strings and bytes qualify. A shared handle inside a message fails even when ordinary `copy` can duplicate the handle. `std.bytes.Bytes` can be node state. Its explicit buffer-copy method still needs integration before a message containing that type can qualify.

The regression `parallel_actor_counters_across_pinned_callbacks` reserves two roots in **one** controller. Test-only worker startup admits each on a dedicated OS thread. Both must enter their guarded callbacks before either passes a barrier. The callbacks verify their assigned addresses, increment a shared counter 4,096 times each, saturate a second counter, reject a foreign handle and stop independently. A finite checkpoint budget forces suspension and resumption. A second pair reuses the slots with new generations. The controller checks both totals and zero live heaps after each pair. A separate transition check exercises duplicate and wrong-worker publication, stale reservations and generation exhaustion.

This exercises worker-local stop and stage-wide counter publication. Remote mailbox delivery, supervision, pause, network readiness and public parallel stage admission still require the [scheduling qualification](qualification.md#tests-that-distinguish-the-designs).

## Native heap ownership and trap recovery

The native router now reserves one address range for the process and assigns each occupied slot to one OS thread. An owner alone changes its free lists, dispatches its guarded stack and retires the heap. A retiring owner removes each descriptor from the shared registry and releases the registry lock before closing it. Process-wide heap and stack queries read published counters without borrowing another owner's allocator or activation. The serial stage keeps its existing controller rule. A private native entry admits dedicated test workers after the controller has prepared the range. It uses the same alternate signal stack setup as ordinary Plenty workers and restores the thread’s previous stack configuration on return.

The regression `worker_heaps_contain_a_trap_while_two_guarded_stacks_are_parked` compiles a Plenty program with three single-worker stages. A serial stage on the original thread and two dedicated workers enter their `started` handlers together. Each creates and watches an actual selector inside its own heap. Test barriers then force this sequence.

1. All three live handlers identify different physical slots. Attempts to query or discard another worker’s slot return the invalid-heap result.
2. The serial actor and one worker allocate 32 KiB buffers under separate 128 KiB limits and yield at budget checkpoints. Their schedulers verify the actors are parked and the process totals include all three heaps and stacks.
3. The other worker tries the same allocation under an 8 KiB limit. Unwrapping the refusal traps the actor. The test pauses its selector close while a healthy worker creates and discards another heap. Before either parked handler resumes, the test observes exactly one close on the owning thread and verifies the descriptor is invalid.
4. Both survivors resume with their buffer contents, checksum and open descriptors intact. Each makes a fresh 4 KiB allocation and observes the charge on its own heap. Each stops normally and closes its selector once. After the workers join, the process reports zero live heaps, used bytes, committed bytes and reserved stack bytes. The program repeats the sequence with fresh threads in the same process.

Run `just test --filter worker_heaps_contain` on GNU/Linux. On x86-64 the standalone fixture passed 100 process runs in each compiler mode, with two lifecycles per run. It exercises generated Plenty handlers and the native router. Cross-worker message allocation, lifetime pins during retirement, single-stage supervision, ARM execution and throughput remain to be qualified.

## Delivery during restart or memory pressure

The delivery experiment pauses a sender after it has copied one of two leaves. Another thread replaces the receiver under the same public address and reserves the replacement mailbox. On resume, the old sender can either finish copying or encounter an allocation refusal. In both schedules it returns `Gone` with the original leaves and leaves the replacement reservation intact. Rolling back the copied bytes takes the old heap’s live charge to zero. A separate lifetime pin still prevents reclamation until the sender releases it. With receiver growth in place of restart, the second leaf fails, the caller gets `Full`, and the receiver keeps its own allocation. The two native tests passed in 100 repetitions. Removing the incarnation check or letting an old abort clear the new reservation each made the restart test fail.

The native harness models a one-entry mailbox and a two-leaf copy with a byte counter, ordinary Rust-owned buffers and synchronized heap identity. It exercises interleavings on two threads. It does not execute Plenty's allocator or trap recovery on two threads.

The serial Plenty control exercises the real destination allocator. Two empty actor heaps each have an 8,192-byte limit. A send containing 40 lists of 32 integers fails; the returned value compares equal to the original and the receiver's live-byte count returns to zero. Over the same operation the runtime's committed-byte counter rises from 0 to 8,192 (pages made writable). A message containing one list of 256 integers then fits the fresh receiver and is refused by the receiver that handled the failed copy. Ten lists of 32 integers still fit that receiver. Its freed blocks are reusable within their size classes; the heap's bump pointer has advanced. Equal live-byte counts alone cannot predict whether a later message fits.

**Design decision.** Key both publication and rollback to the reserved incarnation. Keep mailbox capacity, live bytes and permission to reclaim a physical heap as separate conditions. If a replacement opens before rollback finishes, budget both physical heaps against the existing process limit. The [delivery protocol](runtime.md#delivery-while-another-handler-runs) specifies when to return `Gone` or `Full`. Actual cross-thread allocation, publication ordering on ARM, and cleanup when a native actor trap abandons a stack still require integration tests.

To reproduce, use the commands in `experiments/actor-delivery/README.md` at commit `c66532a0e` (local PR #1586). The control and protocol model are independent executables.

## HTTP child construction and worker handoff

The HTTP acceptor's spawn hook accepts the stream and makes a TLS session from its borrowed configuration while the child's heap is current. The child's `started` already installs the connection watch, runs the user factory and builds the HTTP buffers. No existing HTTP connection watch has to migrate. Three public-API probes, each compiled and run 20 times, separate the ownership questions:

| Execution path | Observation |
|---|---|
| Accepted TCP stream moved to an ordinary worker | The worker registered the stream on its own selector, received its read event, echoed one byte, unregistered and closed. The peer received the byte and EOF. |
| Server TLS session created on the system heap, moved to an ordinary worker | The creating thread dropped the server configuration before handoff. The worker completed a certificate-verified localhost handshake using in-memory TLS records and decrypted one application byte. |
| Isolated spawn on the shipped serial actor stage | A hook accepted a stream and trapped before returning a node. Another hook returned a child with the second stream and that child trapped in `started`. The parent received both tagged `Down(Trapped(Unwrap))` notifications and both peers observed EOF without explicit child closes. |

The TLS worker probe followed the system-heap path. In an actor, the runtime reconstructs private settings from the admitted configuration recipe. As a separate serial control, the existing `tests/fixtures/actor/tls_rotation.plenty` parent-retirement case (mode 5) completed 100 lifecycles with the child finishing the handshake after the parent heap was discarded; it reported `clean 100`. Neither control transfers that actor-private graph between threads.

**Design decision.** First test handing off the provisional heap containing the socket, native session and node produced by the existing hook. The parent lends its configuration only while constructing the session. Keep the listener watch on the parent and install the connection watch in the child's first turn on its assigned worker. Publish ownership once; trap or cancellation before publication leaves cleanup with the constructor, and retirement after publication belongs to the home worker. Keep the existing isolated-construction outcome in both cases. Generic user fields, actor-owned native cleanup and configuration rotation still need certification. If an actor-private TLS graph cannot transfer intact, pass independently owned configuration data for that generation and build the session on the home worker.

For the fallback, separate the construction input type from the node type. A whole-node movability check sees every variant and field even if the session or user handler is absent during handoff. Carry the owned unwatched stream, eligible factory data, HTTP config and a snapshot of the native TLS recipe. Preserve certificate selection order, private key material, client-auth and trust settings, revocation lists, ALPN and version/cipher policy. The home worker can reconstruct private settings from that snapshot without retaining a reference into the acceptor. This alternative needs its own fallible copy, key-lifetime and containment review.

To reproduce the three standalone controls, use `experiments/actor-handoff/README.md` at commit `bbfa958b9` (local PR #1587). The two socket controls need local loopback access. EOF demonstrates closure to the peer. The integration test must also instrument the owning worker and check exactly one close even when the OS reuses a descriptor number.

## Serial supervision controls

Two existing generated-Plenty fixtures fix the lifecycle expectations across these boundaries. `tests/fixtures/actor/budget_rebuild.plenty` delivered `Reply.Gone` in all four combinations of ordinary/isolated spawn and declined/failed rebuilding, then reported zero live heaps. In `budget_supervision.plenty`, the child trapped, its parked parent resumed before the replacement was constructed, and the final counts were one trap, one restart and zero live heaps. These controls passed on the same compiler used for the spikes. Keep both when exercising retirement and child construction on different workers.
