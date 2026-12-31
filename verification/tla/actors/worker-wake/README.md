# Pinned worker sleep and wake

A worker decides under the stage directory lock to sleep, releases the lock,
then calls the kernel. Can work published in between leave it asleep? This
[model](WorkerWake.tla) puts a sender on one thread and an idle peer and a
parked writer on another. The sender publishes one message to the peer. Socket
readiness can arrive once, at any time, or never. The controller can pause
and resume repeatedly. Use the [suite command](../../README.md#run-the-checks)
to run both configurations.

## Model actions and implementation

| Actions | Implementation boundary |
|---|---|
| `Scan`, `Collect` | [PinnedWorker.next_ticket and collect_events](../../../../stdlib/std/actor.plenty) first sample the run flag, then poll the home selector without blocking. A pause after the sample can still allow collection. A private ready event enqueues the writer's saved continuation. |
| `Select` | A second locked check either observes pause, takes the home queue's head through `ParallelDirectory.take`, or calls `RunBarrier.arm` under that same lock once `has_work` finds nothing pending. Claiming the ticket transfers it out of the queue into the worker's current turn. |
| `Publish`, `Finish` | `ParallelOperations.deliver` commits already-copied mail, enqueues the idle peer and signals its armed home under the directory lock. `Finish` returns the modeled finite turn to the scheduler. A turn claimed before pause can finish and send after pause was requested. |
| `EnterPoll`, `ReturnPoll`, `SocketReady` | The [native worker signal and poll](../../../../plenty-runtime/src/actor_heap/native/worker.rs) use a durable eventfd and a separate selector descriptor. The wake bit represents a nonzero eventfd count. Poll can consume it immediately on entry. Socket readiness persists until the owner collects the event. |
| `Pause`, `Resume` | `RunBarrier.pause` closes dispatch and signals armed sleepers. `drive_epoch` and `serve` return and acknowledge from the scheduler stack. `ParallelControl.run` collects both acknowledgements before it can open a fresh epoch. |

The initial state represents a writer that has already registered its private
wait. Every actor has a fixed home. Each runnable queue can hold at most one
ticket per actor in reachable states. Monitoring counts tickets and concurrently
held turns across *both* homes. It checks home ownership, exclusive dispatch,
conservation of pending work, and that each acknowledged worker has no current
turn and stays acknowledged until resume. A requested pause must eventually
collect both acknowledgements.

Weak fairness requires that a worker which can keep stepping is eventually
scheduled, and a continuously enabled sender can finish publication. A worker
with an unreadable selector and an empty eventfd has no poll-return action.
When the controller eventually leaves the stage running, the sender must
publish, queued peer mail must be served, and a writer whose socket became
ready must complete its turn. The peer's guarantee holds even if the socket
never becomes writable. The model assumes finite turns and offers no deadline
bound for scheduling.

## Evidence and limits

The [normal configuration](WorkerWake.cfg) exhausted **835 distinct states**
with all invariants and progress properties satisfied. The
[lost-wake control](LostWake.cfg) changes only the mail wake into a pulse that
reaches threads already in poll. TLC explored **853 distinct states** and
violated `StrandedPeerServed`. The worker registers itself as a sleeper. The
remote sender queues mail and pulses before the worker enters poll. The worker
then waits with an empty eventfd and queued peer mail. Both threads can remain
idle forever while the stage is running. An unrelated later readiness event or
pause could hide this failure in a runtime test.

One writer completion abstracts the kernel write, including its bytes and any
retries. The model merges successful poll return with clearing the directory's
sleeper entry. A signal in the real gap can leave an extra wake pending, which
causes a redundant poll return. It also merges acknowledgement with the worker
leaving the epoch and abstracts delivery of the next successful Run command.
The proof obligations here assume successful descriptor operations, bounded
callbacks, nonempty actor placement and no pending heap retirements. Mailbox
copy and retirement, resource limits, timers, errors, shutdown and OS memory
ordering need separate evidence. The [stage-control runtime fixtures](../../../../tests/fixtures/actor/stage_control)
exercise the real worker scheduling and selector. The [accepted TCP fixture](../../../../tests/fixtures/actor/tcp_handoff)
exercises actual sockets, stack switching and descriptor cleanup.
