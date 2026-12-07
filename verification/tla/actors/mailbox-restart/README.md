# Mailbox copies across receiver retirement and restart

A sender can still be copying into a heap when the receiver's home worker
restarts the actor at the same public address. Which inbox receives the value,
which mailbox regains its credit, and who can reclaim the old heap?

[MailboxRestart.tla](MailboxRestart.tla) models one receiver address, two
producer threads with at most one ordinary send apiece, one entry per inbox,
and one possible retirement or same-address restart. Two physical heap keys,
`old` and `fresh`, name distinct incarnations. A credit reserves a mailbox entry.
A pin protects a heap for longer, through disposal of any unpublished blocks.

From the repository root, run the [pinned suite](../../README.md#run-the-checks)
with `python3 verification/tla/check.py --jar PATH_TO_TLA2TOOLS_JAR actors/mailbox-restart`.

## Where the model meets the implementation

| Actions | Implementation boundary |
|---|---|
| `Begin` | [ParallelDirectory.begin](../../../../stdlib/std/actor.plenty) checks ring space under the directory mutex. [Native delivery begin](../../../../plenty-runtime/src/actor_heap/native/delivery.rs) checks the lifetime key, pins the physical heap and reserves a credit. The model combines this locked admission and omits refused offers, which leave no live transfer. |
| `Allocate`, `FinishCopy` | A producer outside the directory lock routes structural-copy allocations to the captured heap. One block token stands for its journaled allocations. The copy may succeed, refuse allocation or trap after partial allocation. A refusal may already have unwound some or all allocations in the implementation. The model conservatively retains a token until cleanup. |
| `Resolve` | [ParallelOperations.deliver](../../../../stdlib/std/actor.plenty) rechecks the physical key under the mutex, commits a successful copy to that incarnation's ring, and calls native `unreserve` on the producer's captured transfer. A lost incarnation yields `Gone` even after a copy refusal. A refusal on the same live incarnation yields `Full`. |
| `Cleanup`, `End` | Dropping unpublished data and [delivery::end](../../../../plenty-runtime/src/actor_heap/native/delivery.rs) clean up on the original heap, then release the pin. A trapped producer also returns its pending credit through this path. The pin protects cleanup after the publication decision has already returned the credit. |
| `Detach`, `Discard` | [RootReservation.end and ParallelDirectory.replace_for_rebuild](../../../../stdlib/std/actor.plenty) detach or atomically replace the directory's inbox. The owner drains detached mail and asks [discard](../../../../plenty-runtime/src/actor_heap.rs) to retire the old physical heap. The model allows fresh admissions before that discard and combines the owner's drain with its discard attempt. |
| `End`, `Reap` | Native `end` signals the owner when the last pin leaves a closed lifetime. [worker::retire and worker::reap](../../../../plenty-runtime/src/actor_heap/native/worker.rs) retain the deferred physical slot and retry discard on its home. A single bit represents the durable signal. The quiet-owner scenario has no unrelated event to wake the thread. |

The [positive configuration](MailboxRestart.cfg) checks agreement between each
heap's native counts and the independent producer stages, the one-entry
capacity, payload provenance, ownership of unpublished blocks, and that no
freed heap has a pin or journaled block. It checks the send result against the
key observed at the decision, completion of every admitted transfer, and
eventual physical reclamation following logical retirement or restart.

Weak fairness applies to each admitted producer's next copy or cleanup step
and the owner's enabled discard and reap. An incoming send or a restart is
optional. Terminal states can stutter indefinitely, including a healthy idle
stage. Liveness does not assume progress from an absent final-pin wake.
TLC's deadlock check is disabled for these terminal states.

## Counterexamples and bounds

TLC 2.19 exhausted **1,899 distinct states** for the intended protocol. Each
control changes one decision and is checked separately.

| Control | Witness |
|---|---|
| [StalePublish](StalePublish.cfg) | A producer reserves the old ring. After restart it checks only that the public address exists and publishes its old payload into the fresh inbox. `PayloadIncarnation` fails. |
| [StealCredit](StealCredit.cfg) | A second producer reserves the fresh ring's only entry. The stale producer releases that fresh credit, leaving the old credit charged. `CreditsOwned` fails. |
| [WrongRollback](WrongRollback.cfg) | The stale producer uses the fresh key for cleanup. Its unpublished allocation survives on the old heap after cleanup claims to finish. `JournalOwned` fails. |
| [EarlyDiscard](EarlyDiscard.cfg) | The owner frees the old heap while a producer still holds a pin. `HeapProtected` fails before that producer even needs to touch the memory. |
| [LostLastWake](LostLastWake.cfg) | Discard defers because of an old pin. The producer cleans up and drops the last pin without signalling. The quiet owner can stutter forever with an unreclaimed heap, violating `OwnerReclaims`. |

Allocation size, block addresses and actual memory accesses are abstract.
The model stops at one replacement, does not reuse a physical heap slot, and
does not consume committed mail while the inbox is live. It covers ordinary
mail. Request records, parent exits, reconstruction policy, heap admission
failure, handler scheduling and allocator memory ordering have separate paths.

The [stage-control receiver race](../../../../tests/fixtures/actor/stage_control/private.plenty)
forces the real complete-copy and allocation-refusal outcomes across replacement,
holding a fresh reservation while the old producer resolves. The
[native retirement test](../../../../plenty-runtime/src/actor_heap/native/delivery.rs)
also traps a producer after reallocation, checks rollback against the receiver's
live memory and rejects a stale key after physical slot reuse.
