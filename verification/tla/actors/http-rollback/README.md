# HTTP completion retries after allocating mail rolls back

This model records the completion-credit protocol through commit `e2d09cacb`.
The [direct completion model](../http-direct/README.md) covers the current
request counter, decoder reuse and shutdown cutoff.


A full mailbox can consist entirely of unpublished reservations. A failed
self-Resume then has no existing ordinary callback to rely on if every copy
rolls back. This [model](HttpRollback.tla) follows the actor retaining one
outgoing `CompletedBy` offer or one outgoing acknowledgement. It compares
the ordinary HTTP retry, a wake subscribed to reservation rollback, and a
proposed dedicated one-shot retry record. The
[HTTP retry model](../http-retry/README.md) covers the surrounding two-client
protocol, including unfair senders and ordinary timer fallback.

Run `python3 verification/tla/check.py --jar PATH_TO_TLA2TOOLS_JAR actors/http-rollback`
from the repository root with the [pinned tools](../../README.md#run-the-checks).

## Bounds and implementation boundaries

Each run chooses a live connection or acceptor as the local actor. It has a
two-slot FIFO, one retained control message to send, and two independent
producers that can each reserve one slot and copy one allocating application
message. The remote peer starts with its only slot occupied. It can free that
slot, receive the control, and count its receipt. The client can obtain or be
refused its normal private retry timer on each attempt. The acceptor tries a
self-Resume directly. One shared timer, one dedicated record and a queued
ordinary Resume are separate model states.

| Model action | Runtime correspondence or proposed behavior |
|---|---|
| `Reserve`, `Allocate` | `ParallelDirectory.begin` checks committed **and reserved** ring capacity. `ParallelOperations.deliver` copies into the destination heap outside the directory lock. Each producer's journal token stands for a successfully allocated first field. [Actor delivery](../../../../stdlib/std/actor.plenty) |
| `Publish`, `Abort` | A successful copy commits into its reserved slot. Refusal on a later field rolls back the partial copy. No application callback is published on that path. The model combines release of capacity and journal cleanup when aborting. The native implementation has distinct unreserve and cleanup operations, covered by the [native delivery code](../../../../plenty-runtime/src/actor_heap/native/delivery.rs) and [mailbox ownership model](../mailbox-restart/README.md). |
| `TrySend`, `PlanRetry`, `PrimaryTurn`, `OrdinaryTurn` | `Client.flush_control` retains a refused completion, tries the shared timer pool and falls back to self-Resume. A stored primary timer defers retry to its own callback. `Acceptor.flush_acknowledgements` retains the refused address and tries a self-Resume. An ordinary callback in this bound reaches the appropriate flush. [HTTP server](../../../../stdlib/std/actor/http/server.plenty) |
| `BackupDue`, `BackupTurn`, `FinishBackupTurn` | In the proposed dedicated protocol, a refused self-Resume arms an actor-owned one-shot record allocated at admission. Rearming coalesces with an already armed or due record. Expiration bypasses the ordinary ring and application timer pool. The home consumes the old record before running the callback, then checks the current obligation. A replacement armed during that callback survives its return. |
| `Abort` with `watching` | The alternative registers interest in local capacity release atomically with observing Full. Rollback posts a durable callback for that waiter. A successful publication can instead deliver ordinary mail. This gives the release-watcher design a complete subscription and home-dispatch path. Today's `unreserve(0)` releases ordinary capacity. Physical heap reclamation and publication wakeups have their own semantics. |

`CopyOwnership` compares the two producers' journal tokens and FIFO entries
with the states of their copies. Reserved slots plus published entries stay
within capacity, including when a partial copy fails. The two
[client](ClientRollback.cfg) and [acceptor](AcceptorRollback.cfg) controls
each reach the same nine-state shape. Both producers reserve slots and
allocate. The HTTP actor's remote send and local self-Resume see Full. In
the client run the ordinary timer pool is exhausted. Both producers then
abort. The retained operation has no timer, ordinary callback, active turn
or in-flight producer left.

## Protocol comparison

| Configuration | Assumptions and result |
|---|---|
| [Publishing](Publishing.cfg) | All admitted copies publish and Full reflects capacity. The ordinary protocol completed in both roles across **610 states**. |
| [ReleaseOnly](ReleaseOnly.cfg) | Copies can roll back. An atomically registered release watcher completed across **1,078 states** if local self-send refusal always meant capacity pressure. |
| [Dedicated](Dedicated.cfg) | Copies can roll back and a self-send can also be refused with room remaining. The peer may refuse one control copy with spare capacity before accepting it. Across **4,280 states**, every retained operation had a local trigger even if every unrelated producer subsequently aborted. The peer received one control exactly once. |

A release watcher requires new coordination at the directory and native
rollback boundaries. Merely signaling a worker cannot run an actor with
no dispatchable item. Delaying subscription until after observing Full
misses a concurrent release. Even atomic subscription has no event to wait
for when Full reports a failed copy into an otherwise empty target.
The dedicated design needs one reusable record per admitted actor, including
the acceptor. It gives the actor a retry source for both refusal mechanisms
without waiting for a later release. This is a proposed runtime change.

TLC applies weak fairness to continuously enabled peer turns, actor callback
steps, copy resolution and due timer delivery. Each producer participates at
most once, and the peer eventually has room and permits a successful copy.
These assumptions give eventual receipt. Persistent OOM, repeated adversarial
arrivals, elapsed time, memory overhead, actor retirement and worker wake
latency require separate evidence. A failed self-send with spare capacity is
a conservative test of the actor API's Full result: the actual HTTP Resume
is a scalar enum arm, so this check does not imply Resume allocates.

## Counterexamples to incorrect designs

| Control | Failure TLC must report |
|---|---|
| [ClientRollback](ClientRollback.cfg), [AcceptorRollback](AcceptorRollback.cfg) | The ordinary callback path disappears on final rollback in each role. `NoOrphan` fails. |
| [LateWatch](LateWatch.cfg) | All reservations can disappear before an unprotected subscription. `NoOrphan` fails. |
| [SpareCapacity](SpareCapacity.cfg) | The release-only watcher sleeps after a refusal with no reservation to release. `NoOrphan` fails. |
| [ThroughRing](ThroughRing.cfg) | Posting an expired backup into the ordinary full ring loses the wake if those copies roll back. `NoOrphan` fails. |
| [ClearRearm](ClearRearm.cfg) | A returning callback clears its newly rearmed backup. `NoOrphan` fails. |
| [SkipDispatch](SkipDispatch.cfg) | A due record exists but never reaches the actor. `Complete` fails. |
| [Replay](Replay.cfg) | A stale due callback blindly issues a second send after an ordinary turn already sent it. `ExactlyOnce` fails. |
| [GhostMail](GhostMail.cfg) | An aborted allocating payload appears as ordinary mail. `CopyOwnership` fails. |

## Runtime mapping

The [HTTP rollback regression](https://github.com/plentylang/completed-proposals/blob/main/multicore-actors/evidence.md#http-control-retry-after-allocating-mail-rolls-back)
uses a seventeenth physical mailbox cell as the dedicated record owned by an HTTP actor incarnation.
Unlike a separate expiring timer, this continuation becomes eligible when the
arming actor finishes its turn. This folds `BackupDue` into the end-of-turn
readiness check. `RootReservation.pop` consumes the reserved message before callback
dispatch. Every eligible normal item takes priority and can progress the same
obligation first. A stale continuation then runs the usual HTTP control checks.

The regression uses the full sixteen-slot inbox with every slot held by an
in-flight allocating copy, including a run with independent rollback of all
sixteen reservations in both directions. It also mixes successful publication
with rollback and cancels and shuts down with a record pending. The controller
reuses that address slot for a new actor and verifies that the old record is
gone. Run `cargo test --locked --lib parallel_actor_http_retry_after_copy_rollback`
on GNU/Linux with loopback access.
