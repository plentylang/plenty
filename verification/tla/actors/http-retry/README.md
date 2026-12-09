# HTTP completion retry triggers

This model records the completion-credit protocol through commit `e2d09cacb`.
The [direct completion model](../http-direct/README.md) covers the current
request counter, decoder reuse and shutdown cutoff.


After a send returns Full, what will make the actor try again? This model
follows two live connections offering one flushed response each to a live
acceptor. Each actor has one ordinary mailbox slot. A client gets credit only
after the acceptor processes its completion and the client receives the reply.
The [completion and drain model](../http-completion/README.md) separately checks
exact counting, decoder reuse and the two shutdown outcomes.

Run `python3 verification/tla/check.py --jar PATH_TO_TLA2TOOLS_JAR actors/http-retry`
from the repository root with the [pinned tools](../../README.md#run-the-checks).
The [model](HttpRetry.tla) keeps timer delivery, each actor's current callback,
and published and reserved mailbox slots separate.

## Where the next callback comes from

| Actions | Correspondence to the [server](../../../../stdlib/std/actor/http/server.plenty) |
|---|---|
| `TryOffer`, `PlanRetry` | `Client.flush_control` retains `completing` when `CompletedBy` fails. A successful offer sets `awaiting`. On Full, it first asks for a private 1 ms retry timer. The model admits both allocation and exhaustion on each attempt. On exhaustion it calls `Client.resume`. Successful self-send queues Resume and sets `resuming`. An existing Resume is coalesced. Other mail can occupy the slot before fallback runs. |
| `TimerDue`, `TakeTimer`, `ChildMail` | The runtime owns the timer event separately from ordinary mail. When the matching timer reaches `Client.receive`, it clears the stored retry handle *before* `flush_control`. Other mail can run while that timer is outstanding, but cannot spend it or issue an early retry. A Resume clears its own `resuming` flag. When there is no timer, ordinary callbacks retry a retained offer even when it was their own mail that earlier prevented the self-send. |
| `DriveResume` | On a live connection, `Client.receive` releases the incoming Resume flag before `flush_control`. That flush can queue a replacement. The remaining `Client.drive` processing for the old message must preserve the new flag. The positive model implements this ordering. The late-clear control reproduces the pre-fix ordering from issue #1067. |
| `ParentMail`, `TryCredit`, `FinishScan` | `Acceptor.receive(CompletedBy)` appends the return address. `flush_acknowledgements` visits each retained address once per scan. Full keeps an address for another scan. With addresses left, the acceptor tries one coalesced self-Resume. A full inbox can already contain the callback that will rescan. Scan and final self-send have separate transitions so the parent inbox can fill during the callback. |
| `ReserveOther`, `ResolveReservation` | `ParallelDirectory.begin` charges a slot even while a producer copies. `ParallelOperations.deliver` publishes successful copies, or releases their reservations without publication on failure. The positive configurations assume a live target and successful publication. Only published mail is eligible for `ChildMail` or `ParentMail`. [Actor delivery](../../../../stdlib/std/actor.plenty) and [native reservation bookkeeping](../../../../plenty-runtime/src/actor_heap/native/delivery.rs) implement these boundaries. |

The initial parent inbox and one child inbox contain ordinary work. The
other child may already have queued a Resume while flushing its response.
`Other` stands for an eligible ordinary message, such as payload/maintenance
mail on admission or application mail on a child. It must reach the relevant
control flush. A successful new admission returns early from the acceptor's
Ready callback. Pinned listener readiness can itself occupy the ordinary
ring in `ParallelDirectory`. The finite workload starts after admission
and assumes any occupying message reaches the flush. `SkipParentMail`
shows the risk if the only available callback bypasses that flush. It also
omits handler failure, address reuse, child-initiated stop and forced deadlines.

## Finite traffic, repeated contention and lost triggers

The [finite workload](HttpRetry.cfg) allows one additional producer to reserve
and then publish ordinary mail to any actor. TLC explored **5,721 states**.
It checked that every retained offer has an active callback, a live retry
timer, or a usable ordinary-mail trigger. A retained credit likewise needs
an active acceptor callback or another eligible inbox event. If the event is
still reserved, its producer must publish before the callback can run.
`ResumeRecorded` checks the coalescing flag against the actually queued
Resume. Under weak fairness of continuously runnable callback steps, timer
expiry/delivery and reservation resolution, both clients receive credit.
There is no fairness assumption on obtaining a mailbox slot.

The [repeated-contention run](Contention.cfg) lets that producer return to the
acceptor arbitrarily often. TLC explored **8,383 states**. `OfferService` and
`CreditService` still hold. A waiting offer returns to a send attempt, and an
acceptor with a retained credit reaches another scan of that address. Weak
fairness then makes each continuously enabled attempt execute, whether it
succeeds or sees Full. The
[sender starvation check](SenderStarvation.cfg) asks for both completions
under those same assumptions and produces a counterexample. One client gets
credit. Each time the other retries, a producer already holds the last slot.
The client continues to receive Resume and try again. This is a limit on
sender fairness even when every retry trigger works.

The [rollback check](Rollback.cfg) instead relaxes the publication assumption.
A client fails its offer to a full acceptor. A producer reserves the client's
last local slot. With all retry timers occupied, the self-Resume is refused.
Rollback then empties that slot without posting mail. The client still owes
its offer and now has no callback, timer or message. This five-state trace
identifies exactly which guarantee is lost when a capacity reservation can
disappear. Native delivery also reports Full if payload copying fails on a
live target with spare capacity. Such a failure alone promises no future
callback. The [allocating-mail rollback model](../http-rollback/README.md) compares
ordinary retries, a release watcher and a dedicated retry record under
partial-copy rollback. The positive retry-trigger model here covers the scalar `Notice[i64]` control arms
used by the private plain whole-request path under successful copying. It
does not establish eventual service with trapped producers, failed payload
copies, or independently missing worker wakes. The
[mailbox retirement model](../mailbox-restart/README.md) checks ownership of
rolled-back copies and the [worker wake model](../worker-wake/README.md)
checks wake delivery.

## Deliberate faults

| Changed behavior | Expected failure |
|---|---|
| [SkipDelivery](SkipDelivery.cfg) never delivers a due timer | The timer still exists, but its connection never reaches another attempt. `OfferService` fails. |
| [StaleTimerKey](StaleTimerKey.cfg) consumes the private timer without clearing its retry handle | Every subsequent ordinary callback can still be suppressed by a spent timer. `NoOrphan` fails. |
| [LateClear](LateClear.cfg) clears `resuming` again in `drive` after processing the same Resume in `receive` | A replacement Resume remains queued with no flag. `ResumeRecorded` fails in seven states, reproducing issue #1067. |
| [SkipFallback](SkipFallback.cfg) omits the self-Resume on timer exhaustion | A client with an empty inbox has no retry source. |
| [SkipChildMail](SkipChildMail.cfg) consumes other ordinary mail without flushing control | The mail that prevented fallback Resume is spent without retrying the offer. |
| [SkipAcceptorResume](SkipAcceptorResume.cfg) ends a blocked scan without a self-send | The acceptor retains a credit with an empty inbox and no callback. |
| [SkipParentMail](SkipParentMail.cfg) bypasses the acknowledgement sweep on other ordinary mail | An acceptor that relied on its occupied inbox consumes its last trigger. |

Each of the final four controls violates `NoOrphan`. The two boundary checks
above use the same runner to require their specific counterexamples. Neither
disables a retry callback.

[Runtime HTTP tests](../../../../tests/test_std_actor_http_server.rs) exercise
exhausted timers, delivered application mail and timers during completion
pressure, and a bounded retry-work budget with pipelined clients. The
acknowledgement probe in that revision
fills all 16 real client slots and observes the retained credit arrive after
they drain. The model does not measure work bounds or scheduler latency.
