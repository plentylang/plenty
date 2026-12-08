# Multicore actor qualification

The [parallel stage](../multicore-actors.md) changes allocator and scheduling assumptions below ordinary actor code. Qualify real overlap before exposing the API. Correct output from two callbacks can also be produced by a serial scheduler.

The [delivery and construction experiments](evidence.md) record the forced schedules, real compiler controls and remaining integration gates.

## Delivery sequence

| Milestone | Evidence needed to proceed |
|---|---|
| Heap and activation probe | [Exercised on x86-64 GNU/Linux](evidence.md#native-heap-ownership-and-trap-recovery) with two native workers and an ordinary serial stage in one process. Retain the regression and repeat on native AArch64. |
| Stage control and compiler checks | [Private stage control](evidence.md#stage-control-and-compiler-checks) separates worker execution, stage counters and root reservations. The private constructor checks specialized callbacks and transfer types. The two-worker regression exercises these operations on guarded stacks. |
| Cross-worker ordinary mail | [Private delivery](evidence.md#cross-worker-mailbox-delivery) covers bounded reservation, destination charging, publication against replacement and rollback after a producer trap. |
| Root scheduling | [Private pinned workers](evidence.md#scheduling-pinned-roots) dispatch ordinary mail and checkpoint resumes, wake on publication and reclaim deferred physical heaps. |
| Run observation | The [private run barrier](evidence.md#pausing-and-resuming-pinned-roots) pauses and resumes pinned roots across cancellation, deadline and worker wait errors, with outstanding copies and heap retirement accounted for. |
| Child handoff | The [private construction path](evidence.md#child-construction-on-the-parent-worker) retains early mail and transfers a fresh node, heap and cleanup responsibility to its registered home. |
| Child exits | [Pinned child retirement](evidence.md#child-exits-across-workers) delivers ordered exits to a surviving parent through a full mailbox and reclaims the child slot on delivery or parent retirement. |
| Stage lifecycle and supervision | The [handler spawn regression](evidence.md#child-requests-from-handlers) covers admission and ordinary and isolated construction failures. The [restart regression](evidence.md#supervised-rebuilding-on-pinned-workers) exercises same-address reconstruction, parked parents and parent loss during exit copying. The [request regression](evidence.md#requests-across-workers) covers completion races, replacement and pause/resume. The [worker readiness and timer regression](evidence.md#worker-socket-readiness-and-timers) covers parked UDP reads and timers across a pause. The [reusable shutdown regression](evidence.md#reusable-shutdown-on-pinned-workers) covers owner teardown, copy retirement and fresh admission. The [stage-owned worker regression](evidence.md#stage-owned-worker-threads) covers thread creation, partial-start unwind and joins. The [root-start regression](evidence.md#starting-one-root-on-its-worker) covers synchronous first-turn dispatch while peers stay paused. Ship the constructor only after the concurrency, resource and platform checks below pass. |
| Network and HTTP | The [accepted TCP regression](evidence.md#accepted-tcp-streams-on-pinned-workers) covers traps, normal retirement, shutdown before first dispatch, cleanup capacity and descriptor reuse. The [TCP write backpressure regression](evidence.md#tcp-write-backpressure) covers a parked writer, same-worker progress, drain and shutdown. The [DNS regression](evidence.md#dns-completion-on-pinned-workers) covers helper completion, same-worker progress and shutdown with a reply outstanding. The [TLS child handoff regression](evidence.md#actor-owned-tls-child-handoff) covers certificate rotation, parent retirement and socket cleanup. The [whole-request HTTP regression](evidence.md#whole-request-http-admission-and-drain) covers private plain TCP admission, output backpressure, counted completion, bounded drain and pre-dispatch shutdown. The [credit contention regression](evidence.md#http-completion-credit-under-mailbox-contention) exercises both full-mailbox directions, private timer delivery and runnable retry after timer exhaustion. The [public plain whole-request API](../../design/stdlib/actor-http-server.md#parallel-whole-requests) covers overlapping callbacks and pre-dispatch shutdown. The two-worker whole-request TLS regression covers handshake timeout, trapped handlers, normal close and drain. The [parallel streaming variants](../../design/stdlib/actor-http-streaming.md) have a two-worker loopback regression over plain TCP and TLS. The [mixed-load matrix](../../design/stdlib/actor-http-resource-pressure.md) qualifies repeated public stages under faults, saturation and slow peers on x86-64 GNU/Linux. |

Keep blocking file/library work under the separate [blocking-work proposal](../actor-blocking-work.md). Multicore execution neither makes a blocking call cooperatively suspend nor supplies permission for an actor to create arbitrary threads.

## HTTP completion and drain model

A connection can flush a response before admission counts it, and admission
can count it before the connection receives its credit. The bounded model in
`verification/tla/actors/http-completion` follows two admitted connections
across both boundaries. They compete for one admission mailbox slot and each
has one inbox slot. One connection can reuse its decoder for a pipelined
request. The model checks one outstanding credit per connection, exact
counting at admission, and credit receipt before decoder reuse or retirement.

TLC explored 2,792 states with fair transport, actor turns and mailbox retries.
Every flushed response received its credit and a requested drain returned
after admission observed both exits and published its drained counter. With only deadline progress assumed, TLC
explored 8,024 states. Forced return preserved the published count even when
an actor stopped making progress. Ten negative controls exercised lost offers
and credits on Full, duplicate successful sends, early decoder reuse, early,
repeated or missing drain publication, and incorrect return or report. Run
`python3 verification/tla/check.py --jar PATH_TO_TLA2TOOLS_JAR actors/http-completion`.
The [HTTP qualification](../../design/stdlib/actor-http-qualification.md)
records implementation evidence. The model abstracts the scheduler, timers,
socket operations and resource reclamation.

### HTTP retry triggers

The companion model in `verification/tla/actors/http-retry` checks what
schedules a new send after a full mailbox. With two clients, a one-slot
acceptor and one slot per child, TLC explored 5,721 states under finite
traffic. Both clients received credit even when the private timer pool
refused retries. A self-Resume or existing ordinary mail can run the
callback. When a reservation occupies the last slot, the model requires
its producer to publish that mail.

TLC explored 8,383 states with an external producer allowed to keep
competing for the acceptor inbox. Retained work continued to get callbacks.
One counterexample showed a sender repeatedly getting Full despite those
callbacks. Another showed that a rolled-back reservation can leave a
timer-exhausted client with no trigger at all. The finite-workload result
assumes successful copying, live participants and weak scheduling fairness.
It gives no wall-clock bound. Seven additional controls dropped or mishandled
timers, Resume or eligible ordinary callbacks. One reproduced issue #1067:
clearing the old Resume flag again in the live drive path erased the flag
for a replacement Resume already queued by the retry.
Run `python3 verification/tla/check.py --jar PATH_TO_TLA2TOOLS_JAR actors/http-retry`.

### Allocating application mail and retry after rollback

A completion offer or return credit can outlive every entry that made its
local mailbox appear full. In `verification/tla/actors/http-rollback`, two
producers each reserve a slot and allocate part of an application payload.
The client (after shared timer exhaustion) or acceptor cannot enqueue Resume.
If both copies roll back, the ordinary protocol leaves the retained operation
with no scheduled callback. Each role has a nine-state counterexample.

An atomic subscription to capacity release recovered across 1,078 states
when Full meant capacity pressure. It missed a refused copy with spare room,
which has no later reservation release. A proposed one-shot retry record
reserved per actor at admission bypasses both the ordinary inbox and the
application timer pool. The home consumes it before dispatch and rechecks
the current obligation. TLC checked 4,280 states with rollback and transient
copy refusal. Both roles reached exactly one receipt under finite interference
and weak scheduling fairness. The ordinary publishing baseline checked 610
states. Run `python3 verification/tla/check.py --jar PATH_TO_TLA2TOOLS_JAR actors/http-rollback`.

The parallel whole-request servers use scalar control mail. The public parallel event
servers also carry application mail. The HTTP and HTTPS loopback regression sends
a 61,440-byte list through a connection’s own inbox and streams the exact bytes
back through a 1 KiB pending output queue while a second connection is open. The [runtime retry regression](evidence.md#http-control-retry-after-allocating-mail-rolls-back)
covers reservation-only pressure, mixed publication, stale continuation
delivery and slot reuse across shutdown. The production record becomes eligible
at the end of the arming callback, with no timer expiration needed.

## Tests that distinguish the designs

Use test-only barriers and scheduling hooks in the runtime. No production handler should acquire a user lock to participate in the harness. Run operations in both orders at each forced race. Model-check the small reserve/publish/retire and worker sleep/wake state machines independently of the stack-switching code; then exercise the actual generated Plenty program and native runtime.

The executable TLA+ worker-wake model in `verification/tla/actors/worker-wake`
places a parked writer and an idle peer on one home and a sender on the other.
TLC exhausted 835 distinct states with durable wakes. It checked exclusive
dispatch, stable pause acknowledgements and eventual service under weak worker
fairness when the stage stays running. Turning the mail wake into a pulse
produced a counterexample: publication happens after the home arms its wait
and before it enters poll, stranding the peer's queued mail. Run the registered cases
with `python3 verification/tla/check.py --jar PATH_TO_TLA2TOOLS_JAR`. The suite
setup and tool pin are in `verification/tla/README.md`. These results cover the
bounded protocol; the [worker regressions](evidence.md#worker-socket-readiness-and-timers)
exercise selector and stack behavior.

The home-local queue model in `verification/tla/actors/home-ready`
checks one indefinitely yielding CPU actor, one peer published from another
worker and repeated controller pauses. TLC exhausted 79 distinct states.
Checking incoming mail only when local work runs out starves the peer.
Putting a checkpoint resume at the FIFO head can starve even an imported peer.
After observing an empty local queue, omitting either the mail recheck or the
pause recheck when arming the sleeper can strand that operation. Clearing a scheduling hint after another
worker sets it can strand mail behind a CPU actor. The [forced native schedules](evidence.md#home-ready-publication-and-sleeper-registration) exercise both sides of publication and sleeper registration. Each of the five corresponding scheduler mutations failed the native regression.

The mailbox model in `verification/tla/actors/mailbox-restart` puts two
producers around one logical retirement or same-address replacement. TLC
exhausted 1,899 states with a one-entry inbox for each incarnation. It checked
that stale copies cannot publish or take the fresh credit, rollback uses the
pinned heap, and a quiet owner eventually reclaims it. Five controls reproduced
stale publication, stolen credit, wrong-heap rollback, premature discard and
a lost final-pin wake. Run this model by appending `actors/mailbox-restart` to
the suite command. The [delivery regression](evidence.md#cross-worker-mailbox-delivery)
exercises the generated copy and native allocator.

| Scenario | Required observation |
|---|---|
| Two CPU-bound actors, two available CPUs | Both enter live callbacks on different OS threads before either may finish. A nonblocking test probe records overlap, distinct thread IDs, and stable identity across repeated checkpoint and socket resumes. A watchdog fails an accidentally serial implementation. Concurrent-entry count for any single actor is at most one. |
| Bounded copies | Saturate one mailbox with simultaneous senders; exactly the admitted entries appear once. Fail each allocation in a nested copy, including simultaneous receiver growth. Original input on refusal, receiver heap accounting, mailbox contents and request slots remain consistent. Exercise self-send, reciprocal sends, parent errors and unpublishable copies during retirement. |
| Requests, restart and exits | Race answer vs timeout vs retirement; obtain one terminal outcome per pending request whose requester survives. Restart with the same public address while old copies and wakes are in flight. Fill the parent mailbox, queue a child's final mail, interleave new sends and verify the exit fence, rebasing, generation exhaustion and eventual slot reclamation. |
| Parked I/O | Reuse the socket wait, parked-watch, datagram and backpressure fixtures. A read parked behind a full mailbox wakes directly, an always-writable explicit watch does not spin, and a second group error preserves already collected events. Repeat with cancellation, deadlines, forced shutdown, recycled descriptor numbers and remote sends to a sleeping home worker. |
| Construction and containment | Keep the parent parked when a child needs rebuilding. Exercise plain and isolated hooks returning a node, error, trap or `Nothing`; queue mail before construction. Trap on A while B is deep inside a handler. Check the survivor's locals, heap identity and tracked descriptors, as well as actor-local TLS/session cleanup. |
| Pause and resource bounds | Cancel or time out during copy, callback, I/O and retirement. After return all workers have acknowledged pause and counters stay still. Resume, shut down twice, start again, drop. Inject failures at each worker start, selector/wake creation, mailbox and guarded stack allocation. After teardown, return to baseline thread, descriptor, heap and stack counts. |
| Compile-time isolation | Reject unsafe externs in reachable callbacks or cleanup, non-movable root/child state, aliases hidden in nested messages, and custom allocation providers without an approved transfer path. Accept the same valid nested data on different workers; serial-only programs keep compiling unchanged. |

Run parallel and serial stages together on native x86-64 and AArch64 GNU/Linux. Exercise the supported page sizes and stack fault/host-signal coexistence. Use a thread race detector on native metadata tests and on stack-switch integration where supported with fiber annotations. Record tool coverage and exclusions. Stress many stage lifetimes, simultaneous initialization, mixed request failures and descriptor reuse under small heap limits. An actor exceeding its own heap should lose only its request or actor as specified. A cgroup OOM kill is outside the containment contract.

### Guarded stacks and host signals on pinned workers

The native test `parallel_actor_worker_lifetime_guard_and_host_signal` starts two pinned homes and checks that each receive callback runs outside its pthread stack. Each callback raises a thread-directed `SIGILL` and verifies that the preinstalled host handler ran on that worker's alternate signal stack. Both callbacks reach a barrier after delivery. A second process follows the same path and exhausts one actor's guarded stack through generated Plenty recursion. It must terminate with `SIGABRT` and the stack-overflow diagnostic. Both compiler modes passed on native x86-64 and AArch64 GNU/Linux with 4 KiB pages.

Native AArch64 run `48044342656` tested revision `ce9e43e46fa9bdb52788af2f82cd6931070dc11f`. All four hosted GNU/Linux shards reported `aarch64` and 4,096-byte pages.

| Shard | Job ID | Reported passing cases |
| --- | --- | ---: |
| 1 | 147401488585 | 2,073 |
| 2 | 147401488524 | 2,018 |
| 3 | 147401488435 | 2,073 |
| 4 | 147401488525 | 1,943 |

The JUnit reports include all 14 pinned-stage qualification cases and four further cases covering guarded-stack recovery, host signal handling, worker heap isolation and allocating application mail. None of these 18 cases was skipped. This run establishes functional coverage on 4 KiB pages. Native 16 KiB and 64 KiB kernels require separate runs. Sustained HTTP/HTTPS pressure and throughput scaling require timed workloads.

The existing CI jobs named `Tests (ubuntu-24.04-arm, shard 1/4)` through `4/4` run `cargo nextest run --locked --workspace --all-features` on native AArch64 GNU/Linux. To qualify a revision, record its commit, the four successful runner results, the native architecture and actual page size printed by the runner’s **Record native ARM actor qualification environment** step. Check the shards' JUnit reports for the controller, scoped worker, containment, guarded-stack and host-signal cases. To rerun its 14 pinned-stage qualification cases, use `cargo nextest run --locked --workspace --all-features -E 'test(/^threading::parallel_actor::tests::parallel_actor_/) or test(=threading::parallel_actor::tests::public_parallel_http_checks_the_factory_and_handler)'`. Record any skipped cases and validate each additional supported page size on a matching runner. The x86-64 native metadata ThreadSanitizer run covers paused heap observation racing retirement and slot reuse, separately from generated actor stack switching.

The [manual native ARM matrix](../../design/stdlib/actor-http-resource-pressure.md#short-native-arm-matrix) records mixed HTTP/HTTPS pressure and one-, two- and four-worker scaling for its selected revision.

## HTTP adoption and measurements

Keep the serial HTTP entry points source-compatible. Use a separate opt-in parallel entry point so serial-only factories and handlers retain their existing type rules. Start with plain TCP complete-request serving; qualify TLS and event/streaming variants separately. Share parsing, admission limits and draining code. One admission actor owns the listener, with each accepted connection becoming a child placed across the workers. Keep connection limits, request counts and completion credits stage-wide. Preserve isolated factory failure and accept/restart behavior.

The [TCP handoff regression](evidence.md#accepted-tcp-streams-on-pinned-workers) exercises the hook-to-`started` boundary for accepted sockets. The [TLS child handoff regression](evidence.md#actor-owned-tls-child-handoff) exercises this boundary with an actor-private server session. It checks both admitted certificate generations after parent retirement, normal close, contained trap and shutdown before first dispatch on x86-64 GNU/Linux. The [HTTP drain regression](evidence.md#whole-request-http-admission-and-drain) exercises the shared stage-owned completion signal and a separate root-liveness check. The pinned driver reads the address generation under the directory lock between epochs. A slow connection can finish within the grace period or remain blocked until forced shutdown.

Measure optimized builds at one, two, four and the available CPU count, recording affinity/quota, worker count, checkpoint budget, actor count, heap limits and offered load. Keep the same **total** capacity across runs. Compare the existing serial stage, parallel stage with one worker, multiple workers and the bounded worker HTTP server on the same host. Include independent CPU-heavy actors, a hot shared destination, cross-worker ping-pong, idle sockets and mixed short/long TCP and TLS requests. Report wall time, requests/s, median and p99 latency, CPU usage, mailbox refusals, wakeups, threads/descriptors, reserved address space and peak resident memory.

The CPU acceptance case must demonstrate both simultaneous progress and a reproducible wall-time improvement for two independent CPU-bound actors on two available cores over the same parallel stage with one worker. Report repeated runs and dispersion. Require the existing HTTP correctness/fault corpus, bounded memory under saturation and idle workers that sleep. Treat contention, imbalance or a serial acceptor that dominates throughput as measured limitations. Leave automatic sizing, active-actor migration and changing the default scheduler for a separate decision based on these results.
