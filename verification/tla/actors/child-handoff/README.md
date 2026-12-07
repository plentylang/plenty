# Cleanup across pinned child handoff

A parent can acquire a resource in its child's heap before the home worker
has ever seen the node. If the run is cancelled then, which thread owns
cleanup? The answer depends on whether publication succeeds. The parent
worker finishes the hook it already entered. A successful handoff transfers
cleanup to the child's home even if shutdown precedes its first turn.

[ChildHandoff.tla](ChildHandoff.tla) follows one admitted child from the
parent callback through construction, publication, its first turn and
retirement. There are two workers, one transfer-table slot, one optional
early message, one independently held copy pin and one optional
heap-registered resource. Run the [pinned suite](../../README.md#run-the-checks)
from the repository root with
`python3 verification/tla/check.py --jar PATH_TO_TLA2TOOLS_JAR actors/child-handoff`.

## Protocol boundaries

| Model actions | Corresponding implementation events |
|---|---|
| `ParentCallback`, `ResumeParent`, `EarlyMail` | [ParallelOperations.admit_child and PinnedRoot.turn](../../../../stdlib/std/actor.plenty) retain the admitted request across a parent checkpoint. Its inbox accepts early mail while the queue link is `Constructing`. A successful parent callback enters `build_requests` before returning to the worker scheduler. A failed callback's pending request is disposed of by its parent worker. |
| `AcquireResource`, `HookReturns`, `Reject` | `build_child` runs the hook with the child's allocation target and trap boundary. Decline, error, trap, or refusal of the final handoff leaves the provisional root on the parent worker. The model combines outcomes that have the same cleanup owner. It abstracts home withdrawal as a failed publication attempt. |
| `Publish`, `ReturnParent`, `ParentRetires` | `publish_child` holds the transfer-table and directory locks together. [Native handoff](../../../../plenty-runtime/src/actor_heap/native/delivery.rs) checks the lifetime and binds the home selector, owner and wake descriptor. The parent moves the root into the transfer slot, enqueues the first ticket and signals the home. A successful hook can return to its caller after the home has already claimed the ticket. There is no separate home acknowledgement for child publication. |
| `TakeTicket`, `Enter`, `FinishTurn` | The [worker dispatcher](../../../../stdlib/std/actor.plenty) claims a ticket under the directory lock, then takes the child from the transfer table under its own lock. The home alone owns the checked-out root. A surviving child goes back in the slot. Normal stop or failure starts cleanup there. |
| `Cancel`, `AckPause`, `AfterPause` | `RunBarrier.pause` stops new ticket claims. A claimed home turn or a parent hook can still complete. Each worker acknowledges on its scheduler stack after reaping deferred retirements. Once both acknowledge, the controller can leave the stage paused, resume, or issue shutdown. Cancellation by itself releases no resource. |
| `ClearRoot`, `AckClear`, `Complete` | `ParallelControl.shutdown` closes admission between runs. `PinnedWorker.clear_children` takes only roots assigned to that home, and root teardown disposes of a parked parent's unbuilt requests. `clear` waits for the owner's deferred heaps before the worker acknowledges. The controller collects both acknowledgements before returning. |
| `Pin`, `Unpin`, `Retire`, `Reap` | [Physical discard](../../../../plenty-runtime/src/actor_heap.rs) can defer because a producer still holds a copy pin. The [last release](../../../../plenty-runtime/src/actor_heap/native/delivery.rs) signals the wake descriptor recorded in the lifetime at release. The [owner's reaper](../../../../plenty-runtime/src/actor_heap/native/worker.rs) retries on that worker. The quiet-owner scenario assumes no unrelated event rescues a lost signal. |

## Checked claims

The [normal configuration](ChildHandoff.cfg) exhausted **1,502 distinct
states**. The checks count responsibility independently across the constructor,
transfer table and checked-out home root, and compare it with native heap
ownership. Before retirement exactly one of those locations holds the root.
After logical retirement only its native owner can finish a deferred discard.
The model counts heap retirements and tracked-resource closes per worker.
Physical release requires one retirement and, if a resource was acquired,
exactly one close by the owner.

Publication and dispatch require an independently recorded successful hook
return. Early mail cannot make the provisional child runnable. A published child
eventually enters its first turn if the stage eventually stays running.
Workers acknowledge pause outside active work; a shutdown acknowledgement
also requires that worker's roots and deferred heaps to be clear. Starting
retirement eventually frees the heap. Completed shutdown leaves no child
root, retained heap or outstanding pin.

Weak fairness schedules continuously enabled parent and home work, a queued
first ticket, the outstanding producer's final release, and enabled reaps and
acknowledgements. The controller may leave the stage paused or keep a living
child admitted. There is no unconditional requirement to retire a live child.
The configs allow terminal stuttering and use explicit progress properties for
retirement, pause and shutdown.

## Independent negative controls

| Control | Counterexample |
|---|---|
| [EarlyPublish](EarlyPublish.cfg) | The constructor publishes while the hook is still running. No successful hook result exists to transfer. |
| [EarlyTicket](EarlyTicket.cfg) | Early mail queues an unbuilt child before the home owns it. |
| [LostTicket](LostTicket.cfg) | Publication installs the home root but omits its first ticket. A continuously running stage can leave the child unstarted forever. |
| [DuplicateRoot](DuplicateRoot.cfg) | Publication leaves both the constructor and the transfer slot responsible for the same root. |
| [HookAck](HookAck.cfg) | Cancellation during the hook lets the constructor acknowledge pause while it still holds the child and can publish. |
| [LostOwnerWake](LostOwnerWake.cfg) | A producer pins before publication. Shutdown retires the published child before its first turn. The final pin release signals the former constructor instead of the home, leaving the heap deferred forever. |
| [ClearAck](ClearAck.cfg) | A worker reports shutdown complete for its own command while one of its heaps still needs a final pin release and reap. |
| [LeakResource](LeakResource.cfg) | The constructor acquires a tracked resource and its hook fails. Disposal frees the heap without closing the resource. |

The resource token represents an outstanding registration that survives until
discard, including on an abandoned stack. Normal destructor ordering,
registration refusal, a particular TLS session or descriptor layout, and
all individual foreign-library drops require native tests. Permanent loss of
a worker, OS failures, later child turns, supervising a replacement, and the
contents or rollback of a mail copy are outside this bound. The
[mailbox model](../mailbox-restart/README.md) covers copy and restart, and
the [worker-wake model](../worker-wake/README.md) covers the selector wait.

The [construction fixture](../../../../tests/fixtures/actor/stage_control/child_handoff.plenty)
exercises early mail, parked parents and a withdrawn home. The
[TCP handoff fixture](../../../../tests/fixtures/actor/tcp_handoff) tests
real closes on the owning thread, including shutdown before first dispatch.
The [native delivery tests](../../../../plenty-runtime/src/actor_heap/native/delivery.rs)
also hold a construction pin across handoff and require the new owner to
wake after the constructor thread exits.
