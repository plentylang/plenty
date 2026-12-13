# Delivery and child construction experiments

These experiments and regressions validate the [multicore actor design](../multicore-actors.md) and the shipped [parallel stage](../../design/stdlib/actor.md#parallel-stages): heap lifetime across retiring receivers, cross-worker delivery, pinned scheduling, pause/resume barriers, child handoff, and network/HTTP integration. Baseline Plenty controls ran on x86-64 GNU/Linux (`726a4f1f6` unless noted); AArch64 runs are linked where completed.

## Stage control and compiler checks

The stage controller allocates a fixed directory of actor slots and worker loads, picking the least-loaded worker (rotating ties) and retiring a generation on drop; an exhausted generation permanently consumes its slot. The compiler checks specialized turn, child construction, destruction, and copy functions for concrete node/message/error types across helpers, callables, and implicit cleanup: messages/errors must have independently transferable fields (shared handles fail; `std.bytes.Bytes` is allowed as node state but not yet in messages). Counters registered between runs publish a copy-on-write atomic handle table installed before actor entry so increments stay allocation- and lock-free.

| Regression | Exercised invariants |
| --- | --- |
| `parallel_actor_counters_across_pinned_callbacks` | Two roots on dedicated OS threads behind a barrier; address identity, 4,096 concurrent increments each, saturation, foreign-handle rejection, checkpoint suspension/resumption, slot reuse with new generations, zero live heaps; separate transition checks for duplicate/wrong-worker publication, stale reservations, and generation exhaustion. |
| `counter_publication` | Allocation refusal at each step of between-run counter registration, foreign handle at existing index rejected, both old and new counters updated (also exercised while a reader is parked in [root start](#starting-one-root-on-its-worker)). |

## Cross-worker mailbox delivery

Each admitted root has a bounded ring. Under the directory mutex, a sender reserves a slot and pins the receiver's physical heap (keyed by a generation-checked delivery key), then runs structural copy on its own thread charging the receiver's heap while the receiver stays active. Free-list locking turns on only after heap publication; producers keep a fallible system table of unpublished blocks for trap rollback. Publication orders FIFO: refusal on a live inbox returns `Full(original)`, while closing or replacing the inbox before publication returns `Gone(original)` even if the copy also failed.

| Fixture / schedule | Exercised invariants |
| --- | --- |
| Two-root nested-list send | Oversized copy refused, two messages admitted in FIFO order, third refused when full. |
| Paused copy vs. replacement | Complete copy and partial OOM refusal both return `Gone(original)` after same-address reopen; replacement's reservation survives rollback; self-send commits ahead of paused producer. |
| Source-heap drop & native trap | Dynamic text survives source-heap discard; trapping producer after reallocation leaves receiver's own blocks intact and rejects the stale delivery key after physical slot reuse. |

## Scheduling pinned roots

Each home worker owns its admitted nodes, selector, saved handler state, and a FIFO of runnable slot tickets in the shared directory. Checkpoint yields requeue behind runnable peers; completed turns requeue only if mail waits; private I/O waits keep mail queued without a ticket. Committing mail to an idle actor queues it and signals the home's nonblocking `eventfd` under the publication lock so the signal survives the empty-check-to-wait window. Pinned physical retirements record in a fixed bitmap and signal the same `eventfd` when the last pin leaves.

| Fixture / schedule | Exercised invariants |
| --- | --- |
| Two-worker delivery & CPU pair | Ordinary cross-worker dispatch; two CPU roots alternate across checkpoint resumes; barrier forces a send into the empty-check-to-wait window. |
| Replacement & deferred retirement | Stale turn completion ignored on reused address; mail retained during private wait; old heap reclaimed after controller releases pin post-driver return (`0` live heaps); shared durable wake verified by [pause/resume](#pausing-and-resuming-pinned-roots). |

### Home-ready publication and sleeper registration

Six sleep-free schedules in `cargo test --lib parallel_actor_counters_across_pinned_callbacks` (both compiler modes) verify home-local turn order and sleeper arming via test-only native linker wrappers:

| Schedule / fault injection | Verified behavior |
| --- | --- |
| Mail sent to idle peer during CPU slice | Peer runs next turn if published mid-slice, or after one turn if the CPU ticket had already requeued; ten-root FIFO covers 8-ticket cache overflow across pause/resume. |
| Idle home held post-probe (unarmed) and pre-wait (armed) | Mail or pause dispatches/acknowledges without entering a blocking poll when unarmed; `eventfd` flips from unreadable to readable immediately on armed publication. |
| Five injected scheduler faults | Reproducing the [home-ready model](qualification.md#tests-that-distinguish-the-designs) counterexamples (clearing a hint with a pre-turn snapshot, skipping import while CPU is ready, prepending yielding CPU, relying on stale empty-queue or running-state reads) each failed the corresponding assertion; TLC separately checks weak-fairness liveness. |

## Pausing and resuming pinned roots

After admission readiness, the controller releases one run permit per worker; between runs workers sleep on bounded channels. Under the directory lock, workers check the pause flag, claim tickets, or register their `eventfd` before sleeping. The first deadline, cancellation, or worker wait failure closes dispatch and flips a separate controller pause flag (so ordinary queue ops do not wake the controller). Each worker finishes its claimed slice, synchronous copies, cleanup, and deferred heap reclamation before acknowledging the epoch, preserving pending mail and checkpointed stacks.

| Schedule | Verified behavior |
| --- | --- |
| Cancel during paused copy + pinned retiring sender | Send commits, sender heap reclaims, receiver handles message on later run; injected worker wait error, idle timeout, and controller stop all report accurately. |
| Final root pinned past logical exit + cancel | Returns cancellation with zero live heaps once pin releases; checkpointed CPU root completes exactly 1,024 increments across paused runs. |

### General stage controller

`parallel_stage` validates capacity, worker count, and selector batch size before allocation, and stores one mailbox size and checkpoint budget for all admissions. Heap-byte observation revalidates the published incarnation under the heap lifetime lock; `stop_actor` reserves a normal mailbox slot (`Mail.Stop`) and returns `false` if full or stale; between-run timer growth pre-reserves storage so indices survive refusal.

`parallel_actor_controller_observes_and_reuses_workers` (x86-64 GNU/Linux, two workers, 1-entry inboxes) verifies full/stale stops, live bytes before/after slot reuse, timer-growth refusal, returned ownership on capacity refusal, repeated shutdown/readmission, parity across all nine stage statistics against the serial stage, and compile-time rejection of transferring an owning stage nested in a class. See [public parallel stages](../../design/stdlib/actor.md#parallel-stages) and [qualification gates](qualification.md#tests-that-distinguish-the-designs).

## Child construction on the parent worker

The parent worker opens the child's bounded mailbox (accepting early mail) and runs the spawn hook with the child heap active; if the parent is still on its checkpointed stack, construction retries after return. Declined hooks, errors (copied out first), and traps release the provisional child on the parent worker. Success publishes the node into a preallocated slot, transfers the physical heap and retirement `eventfd`, and queues `started` ahead of early mail; after the first turn the home moves the child into its actor dictionary (falling back to the preallocated slot on growth refusal, measured in [home residency](../../development/http/actor-http-home-residency.md)).

- **`stage_control/child_handoff.plenty`** (two OS threads, 1-entry ring): covers early mail, hook calling `Context.stop` (child still runs `started` and mail per the [spawn hook contract](../../design/stdlib/actor.md#the-spawn-hook)), parked parent, `Nothing`, heap-backed error, trap, home withdrawal before/after publication, empty-queue wake window, destructor thread/count checks, and a native last-pin regression releasing a delivery pin after the constructor thread exits.
- Extended by [handler admission](#child-requests-from-handlers), [accepted TCP streams](#accepted-tcp-streams-on-pinned-workers), and [TLS child handoff](#actor-owned-tls-child-handoff).

## Child requests from handlers

`Context.spawn` and `spawn_isolated` reserve home, address, mailbox, heap, and activation immediately (up to 16 queued per activation across checkpoints; hooks themselves receive `StartError.Capacity`). Hooks run after a successful handler return (even if `stop` was requested); a handler error or trap releases the whole batch. Ordinary hook failures copy the error to the parent heap (OOM becomes a memory trap) and end the parent; isolated hook outcomes deliver a [fenced child exit](#child-exits-across-workers) and continue.

- **`stage_control/handler_spawn.plenty`**: grandparent on worker 1, parent on worker 2; verifies early mail, isolated exits behind a full inbox, post-admission parent state updates, hook refusals, the 16-request limit, pending-sibling cancellation, grandparent exit observation, injected activation-admission rollback/retry, and full address/heap reclamation when parked parents resume or drop.

## Supervised rebuilding on pinned workers

`Context.restart` binds a fixed-window policy to one parent incarnation immediately after spawn reservation (clean stop, exhausted allowance, or failed replacement admission takes the final exit path; orphans cannot inherit policies via address reuse). On failure or trap, the child's home admits a fresh heap, exchanges mailboxes under the directory mutex while keeping address/slot/home, detaches and drains the old ring, and queues a construction record to the parent worker (with selector unbound until handoff back to the child's home).

- **Stage-control restart regression**: verifies window exhaustion/renewal, disabling a live policy, stop/failure/trap/OOM, ordinary vs. isolated modes, and same-address delivery. Three two-worker schedules pin the old heap and park the parent across replacement (including parent retirement while an exit copy is pinned), verifying reclaimed slots and zero live heaps.

## Requests across workers

A handler claims a bounded request record and mailbox slot before copying into the receiver heap; failure restores both. Accepted requests keep their monotonic deadline on the requester's home worker across pauses; the directory mutex orders reply publication, timeout, and receiver retirement/replacement. Full requester mail or failed reply copy returns the original reply and keeps the request pending; timeouts and receiver-loss notices use the reserved record and alternate with ordinary mail.

- **Stage-control request fixtures**: verify cross-worker exchanges, pause/resume with pending deadlines, supervised replacement at the same address, late answers racing timeout or replacement (returning original value without corrupting a reused record), mailbox credit, OOM refusal, and heap reclamation.
- **Complexity note:** Per-worker sorted deadline lists give O(1) earliest-deadline lookup, O(n) insertion over that worker's pending requests, and linear retirement scans over the configured table (to be profiled on HTTP workloads).

## Worker socket readiness and timers

Home workers poll their selector between bounded ticket batches and wait on both selector and `eventfd` until the earliest timer/request deadline when idle. Parked socket calls keep their deadline and cancellation token and resume on a private wake even when ordinary mail fills the inbox. On GNU/Linux, a home registers its first actor-owned file directly with the worker selector and groups additional or borrowed watches in a per-activation epoll fd (moving the direct watch into the group to mute public readiness while parked). Spawn hooks have no bound home selector and return `WaitError.Stream(StreamError.Io(IoError.Unsupported))`. Clocks (one-shots, repeating coalescing timers, requests) share a bounded table released on retirement or replacement.

- **`stage_control` readiness/clock fixtures** (x86-64 GNU/Linux and [native AArch64 4 KiB pages](qualification.md#guarded-stacks-and-host-signals-on-pinned-workers)): cover parked UDP read woken by remote timer with a full 1-slot inbox, pause/resume preserving parked read/timer/mail, readable socket preempting a CPU peer within two dispatches, queued tick cancellation, coalescing, exhaustion, stale handles after replacement, and constructor `Unsupported`. See also [TCP handoff](#accepted-tcp-streams-on-pinned-workers) and [TLS handoff](#actor-owned-tls-child-handoff).

## Accepted TCP streams on pinned workers

The compiler recognizes `TcpListener` and `TcpStream` layouts for node handoff (messages/errors still require independent copy). An isolated spawn hook calls `accept_now` in the provisional child heap so the stream's cleanup entry follows the heap to the child's home worker.

`tcp_handoff` (two pinned workers, loopback peer, reused fd numbers, zero live heaps across exit-counter re-registration) verifies:

| Scenario | Expected observation |
| --- | --- |
| Hook accepts and traps | Constructor worker closes stream; parent receives tagged trapped exit. |
| Child traps in `started` | Home worker closes stream; parent receives tagged trapped exit. |
| Child installs read watch | Home receives readiness, echoes byte, removes watch, closes on normal exit. |
| Shutdown post-publication, pre-dispatch | Home worker closes stream; `started` never runs. |
| Cleanup table full | `accept_now` returns `HandleLimit` before kernel accept; releasing entries lets queued peer echo. |

Extended by [TLS child handoff](#actor-owned-tls-child-handoff).

### TCP write backpressure

`cargo test --locked --all-features --lib parallel_actor_accepted_tcp_write_pressure` (100 extra runs each in fast-compile and optimized modes on x86-64 GNU/Linux) sends 512 KiB on an accepted loopback stream with small buffers and a stalled peer to force `EAGAIN` inside `std.io.write_all`:

- Same-worker observer receives mail while the writer stays parked; paused controller observes the waiting address/generation.
- Resumed drain delivers every byte through EOF and sends normal exit; forced shutdown while parked never returns from `write_all`, delivers only the kernel-accepted prefix + EOF, closes on the home worker, and leaves zero live heaps.

## DNS completion on pinned workers

`cargo test --locked --workspace --all-features --lib parallel_actor_parked_dns_completion_and_shutdown` (500 extra runs each in fast-compile and optimized modes, six concurrent processes, x86-64 GNU/Linux) calls [`std.net.resolve`](../../design/stdlib/net.md#name-lookup) (detached `getaddrinfo` helper) against a local loopback UDP responder withholding replies until the actor parks:

- **Completion:** same-thread peer runs while parked, releases the UDP reply, and `resolve` returns once on the home thread with the expected address/port.
- **Shutdown while parked:** closes the actor's reply socketpair before the UDP reply arrives (helper sees EOF and exits cleanly after late reply), never returns from `resolve`, leaves zero live heaps, and removes both sockets (tracked by device/inode) from the fd table. (The platform resolver thread itself may finish only on its own reply or timeout.)

### Actor-owned TLS child handoff

The stage recognizes `std.tls.ServerConfig` and `std.tls.Session` node layouts. Session constructors rebuild an immutable certificate/key recipe inside the active heap wrapping a mutex-protected rustls connection (compile-time checked for transferable native payloads), transferred exclusively with the child heap before its first turn.

`cargo test --locked --workspace --all-features --lib parallel_actor_tls_child_handoff_and_rotation` (passed on x86-64 and [native AArch64](qualification.md#guarded-stacks-and-host-signals-on-pinned-workers); sustained ARM HTTPS load pending):

- Parent admits stream 1 with cert A, rotates to cert B for stream 2, then retires its heap before clients proceed; both children complete DER-verified handshakes, echo data, and send TLS close alerts on the other worker.
- Trapping after watch setup delivers the contained unwrap trap; pre-dispatch shutdown closes the socket once on the home worker; every case ends with zero live heaps and zero charged bytes.
- Built on [whole-request HTTP admission](#whole-request-http-admission-and-drain) and shipped in the [parallel HTTPS server](../../design/stdlib/actor-http-server.md#parallel-whole-requests).

### Whole-request HTTP admission and drain

[`serve_parallel`](../../design/stdlib/actor-http-server.md#parallel-whole-requests) runs the acceptor (listener owner) and connection actors on pinned workers using the shared [connection-side completion publication](../../design/stdlib/actor-http-server.md#errors-reports-and-shutdown), drain deadline, and stage counters. [Parallel streaming](../../design/stdlib/actor-http-streaming.md) uses the same pinned-worker model.

`cargo test --locked --workspace --all-features --lib parallel_actor_http_admission_and_drain` (two workers, loopback clients):

| Case | Verified outcome |
| --- | --- |
| 1 MiB write backpressure + graceful drain | Second worker serves client 2 and starts drain; stalled peer resumes post-listener-close, verifies full body, controller reports 2 completions + graceful drain. |
| Stalled peer + forced shutdown | Peer gets prefix + EOF; controller reports 1 completion + expired drain. |
| Startup listener failure + slot reuse | Retired address generation detected; returns `ServerError.AdmissionStopped`. |
| Handler overlap & pre-dispatch cancel | Concurrent handlers overlap across workers; zero-grace cancel while worker waits in selector closes accepted fd once on owner without running factory or setup; zero live heaps/bytes. |

### HTTP completion credit under mailbox contention

At `e2d09cacb`, `http_credit` verified credit return and buffered pipelined requests under full acceptor/connection inboxes, timer exhaustion, and replacement `Resume` (issue #1067). After the [fixed-route experiment](../../development/http/actor-http-fixed-routes.md#isolating-completion-accounting) showed two extra actor turns per response, connections switched to direct completion publication under the [completion and drain model](qualification.md#http-completion-and-drain-model). `parallel_actor_http_direct_completion_with_parked_acceptor` parks admission, serves two pipelined requests, and verifies both completions appear in a zero-grace forced drain report.

### HTTP control retry after allocating mail rolls back

Admission allocates 16 ordinary inbox cells plus one private scalar slot for a refused `Notice.Resume` (used when retrying shutdown requests; repeated arming coalesces). Before sleeping, the worker dispatches the retained `Resume` after ordinary mail and eligible internal notices via the standard HTTP callback; retirement drops it with the inbox. See the [TLA+ comparison](qualification.md#allocating-application-mail-and-retry-after-rollback) for why waiting on reservation release is insufficient.

The historical `http_rollback` fixture (`e2d09cacb`, zero clocks, 16 sender threads forcing oversized-copy rollbacks) verified that backup continuations still count/credit completions once, mixed commits preserve retry, and shutdown leaves subsequent slot occupants idle.

## Reusable shutdown on pinned workers

The controller closes admission on every home before sending shutdown (in-flight copies recheck and return originals). Each owner drops deferred spawns, mail, clocks, and child records; idle destructors run trap-contained on the owner while parked activations abandon with their heaps and private sockets. Workers acknowledge once the last copy pin releases retired heaps, retaining selectors and channels for reuse; fresh roots installed between runs execute their [first turn](#starting-one-root-on-its-worker) before acknowledgement.

- **`stage_control` shutdown fixtures**: verify remote copy pin held across shutdown, trapping idle destructor still reclaiming every heap, parked UDP reader's destructor skipped and port rebindable, rejected root retry, clock/slot reuse, and partial-startup drain returning a typed error while keeping admission closed until retry.

## Stage-owned worker threads

A stage owns a fixed-size executor where each home initializes its selector and `eventfd` on its worker thread and loops across runs/shutdowns; dropping the stage shuts down actors, closes channels, and joins threads (with identical unwind on constructor failure).

- **Lifetime regression**: injects thread-creation failure (0 and 2 threads started) and second-home selector/`eventfd` failure while home 1 serves commands, verifying OS error return, full thread join, unchanged open-fd count, barriered runs, shutdown/readmission, drop cleanup, and zero live heaps.

## Starting one root on its worker

While paused, the controller sends a new root to its worker, which removes the root's ticket from its ready queue and runs one ordinary scheduler slice before acknowledging (leaving older runnable actors undisturbed; checkpoints stay queued; socket waits stay parked; immediate exit returns the admitted address with subsequent sends returning `Gone`).

- **`root_start` fixture**: parks a UDP reader in turn 1, pauses at deadline, makes the socket readable, and verifies further starts do not disturb the parked reader, queued peer mail, or a checkpointed root; also checks turn-1 child construction (deferred until normal run), refused-node retry, and zero live heaps.

## Child exits across workers

On child stop/failure/trap, its worker closes its mailbox, records the parent's current wrapping mailbox read position as a fence under the directory mutex, and holds the exit in the child's slot (bypassing full rings). Failed errors copy into the pinned parent heap outside the mutex (OOM becomes `Trapped(Memory)`). The parent delivers earlier ordinary mail, then waits at the fence before later mail or later exits—equality on a wrapping counter is safe because every fence lies within one bounded mailbox ahead of the reader.

- **`stage_control/child_exit.plenty`**: fills a 1-entry inbox, pauses exit publication while a sibling hits the same fence and newer mail arrives, starts the read counter at `u64.MAX`, exhausts a generation, and verifies retirement-ordered delivery and reclamation across stop, heap-backed error, trap, OOM error copy, and parent retirement mid-copy.

## Native heap ownership and trap recovery

The native router reserves one process address range and assigns each occupied slot to one owning OS thread (exclusive free-list access until delivery-key publication, then shared allocator lock). Retiring owners remove fds from the shared registry before closing them outside the lock; global heap/stack queries read atomic counters without borrowing foreign allocators. Workers share Plenty's alternate signal stack setup and restore the thread's prior stack config on return.

`just test --filter worker_heaps_contain` (`worker_heaps_contain_a_trap_while_two_guarded_stacks_are_parked`; 100 process runs per mode on x86-64 GNU/Linux; also passed on [native AArch64 4 KiB pages](qualification.md#guarded-stacks-and-host-signals-on-pinned-workers)) runs one serial stage and two dedicated workers together:

1. Distinct physical slots; cross-worker queries/discards return invalid-heap.
2. Two actors allocate 32 KiB under 128 KiB limits and yield at checkpoints while process totals account for all three heaps/stacks.
3. Third actor traps on 32 KiB under an 8 KiB limit; its paused selector close runs once on its owning thread while a healthy worker cycles another heap.
4. Both survivors resume with intact buffers/checksums/fds, allocate 4 KiB, stop cleanly, and leave zero live heaps, used/committed bytes, and reserved stack bytes across two lifecycles.

Extended to retirement pins by [cross-worker mailbox delivery](#cross-worker-mailbox-delivery).

## Delivery during restart or memory pressure

Early standalone probes (`experiments/actor-delivery/README.md` at `c66532a0e`, local PR #1586) settled the incarnation and memory accounting rules:

| Probe | Key finding |
| --- | --- |
| Two-thread model (100 reps) | Pausing a 2-leaf copy while the receiver restarts under the same public address returns `Gone(original)` for both complete copy and OOM refusal without disturbing the replacement's reservation; removing incarnation checks or letting old aborts clear reservations broke restart safety. Receiver growth instead returns `Full(original)` while keeping receiver allocations. |
| Serial allocator control (8,192 B heaps) | Failing a 40×32-int send restores live bytes to `0` while committed bytes stay `8,192` and the bump pointer advances: a 256-int list then fits a fresh heap but not the touched heap, while 10×32-int lists still fit via size-class reuse. Live bytes alone cannot predict future fit. |

**Design decision:** Key publication and rollback to the reserved incarnation, keep mailbox capacity / live bytes / physical reclamation permission separate, and budget overlapping replacement heaps against the process limit (specified in [delivery while another handler runs](runtime.md#delivery-while-another-handler-runs), exercised on the real allocator in [cross-worker mailbox delivery](#cross-worker-mailbox-delivery); publication ordering still needs native AArch64 qualification).

## HTTP child construction and worker handoff

Three standalone public-API probes (`experiments/actor-handoff/README.md` at `bbfa958b9`, local PR #1587; 20 runs each) plus `tests/fixtures/actor/tls_rotation.plenty` mode 5 (`clean 100` across parent retirement) settled connection handoff:

| Execution path | Observation |
| --- | --- |
| Accepted TCP stream moved to ordinary worker | Worker registered read watch, echoed byte, unregistered, and closed; peer saw byte + EOF. |
| System-heap server TLS session moved to ordinary worker | Creating thread dropped `ServerConfig` pre-handoff; worker completed verified localhost handshake and decrypted application data. |
| Isolated spawn on serial stage | Hook trap and `started` trap both delivered tagged `Down(Trapped(Unwrap))` and peer EOF without explicit closes. |

**Design decision:** Hand off the provisional child heap (socket, native TLS session rebuilt from borrowed config, and node) once at spawn-hook publication; keep listener watch on the parent and install the connection watch in `started` on the child's home worker (verified with single-close instrumentation in [accepted TCP](#accepted-tcp-streams-on-pinned-workers) and [TLS handoff](#actor-owned-tls-child-handoff); generic handler fields still need handoff checks). Any future destination-construction path must separate construction inputs from the node type and snapshot the full TLS recipe with its own fallible-copy and key-lifetime review.

## Serial supervision controls

Keep `tests/fixtures/actor/budget_rebuild.plenty` (`Reply.Gone` across all four ordinary/isolated × declined/failed combinations, `0` live heaps) and `budget_supervision.plenty` (child trap, parked parent resume before rebuild, `1` trap, `1` restart, `0` live heaps) as baseline controls when exercising cross-worker retirement and child construction.
