# HTTP completion credits and drain

This model records the completion-credit protocol through commit `e2d09cacb`.
The [direct completion model](../http-direct/README.md) covers the current
request counter, decoder reuse and shutdown cutoff.


A response has three distinct milestones. The connection flushes its last
output byte, the acceptor counts its completion, and the connection receives
permission to reuse its decoder or close. A deadline can cut between any two.

[HttpCompletion.tla](HttpCompletion.tla) starts with two admitted connections,
each serving a request. One can serve a second pipelined request. There is one
ordinary mailbox slot per actor, shared by completions, credits and drain
messages. An application message initially occupies the second connection's
slot. The shipping server uses 16 ordinary slots. One suffices to force both
directions of the protocol to contend with other traffic. Run the
[pinned suite](../../README.md#run-the-checks) from the repository root with
`python3 verification/tla/check.py --jar PATH_TO_TLA2TOOLS_JAR actors/http-completion`.

## Mapping to the server

These actions correspond to [the HTTP server](../../../../stdlib/std/actor/http/server.plenty).

| Model actions | Server boundary |
|---|---|
| `FinishWire` | `Client.advance` sees a finished response with both the reply and transport output queues empty. The model logs its ticket in `flushed` and sets a local completion offer. This is a local write/flush boundary, without any guarantee of receipt by the remote peer. |
| `Offer` | `Client.flush_control` retains `completing` on a full parent mailbox. A private timer or fallback continuation retries. A successful send of `CompletedBy(address)` clears the offer and sets `awaiting`. An unsuccessful attempt stutters in the positive model. |
| `AcceptCompletion` | `Acceptor.receive(CompletedBy)` increments the stage's request counter and appends the return address. The model groups these instructions. If the callback is parked after the increment, the visible counter already includes that request and the child still lacks a credit. The model represents that cutoff with a pending credit. The acceptor's list is preallocated for the admitted child limit. |
| `SendCredit`, `Receive` | `Acceptor.flush_acknowledgements` retains an address on Full and attempts a self-Resume when any remain. Receipt of any later callback retries the scan. The model splits receipt and credit sending, permits either pending child to be visited first, and can schedule unrelated child mail between attempts. A successful send moves the obligation into the child's mailbox. Receipt there clears `awaiting` and sets `reported`. |
| `Reuse`, `Retire`, `Down` | `Client.advance` resets the decoder only after the credit, when keep-alive is allowed and local drain has not started. The model folds buffered input for the second request into that reset. Either a completed final response or the child's receipt of Drain allows close after credit. Transport linger and final `stop` are folded into retirement. Only admission's later `Mail.Down` removes the child from its register. |
| `RequestStop`, `SendDrain`, `AcceptDrain` | The external driver observes cancellation and retries ordinary Drain mail to the acceptor. Admission records the first drain, stops accepting and attempts ordinary Drain mail to each live child. A full inbox skips that child until a later broadcast. The connection already has a request in flight when it first receives Drain. |
| `Publish`, `Return("graceful")` | `Acceptor.done()` in the serial baseline checks drain and an empty admission register between stage runs. The stage-owned drain design publishes that condition at the end of an acceptor callback. The acceptor releases its empty list and increments the drained counter once. The model splits publication from the driver's later observation. The driver's graceful check needs only the published counter and reads no actor-local state. |
| `Expire`, `Return("forced")` | The driver recognizes the expired deadline between runs. Its forced shutdown can bypass a suspended actor, still-registered children and outstanding credits. `AdmissionCounters.report` reads the stage-owned request count after shutdown. The model freezes actor work on recognition and snapshots that count on return. |

The ticket numbers on messages are observer annotations. The implementation
sends an address to the acceptor and an unnumbered credit to the child. No
handler tests ticket equality before acting. `SingleFlight` checks that each
waiting connection's current ticket occupies exactly one location across the
acceptor mailbox, pending credits and child mailbox. `ExactCount` compares the
actual increment with distinct tickets observed by admission. `CreditOrder`
uses a separate log of *received* credits to check decoder reuse and retirement.
A graceful return requires the flush, count and credit logs to agree for all
completed work. A forced return requires the count known to admission at the
cutoff, including a counted response waiting for its credit and excluding a
flushed response whose notice admission has yet to process.

## Progress and fault controls

The [patient run](HttpCompletion.cfg) explored **2,792 distinct states**.
Transport and actor steps have weak fairness. The driver can choose whether
to request a stop. A blocked send can see its slot open and immediately fill
again through repeated Drain traffic. Strong fairness on individual retryable
sends gives each operation access if it has infinitely many opportunities.
Under these assumptions every flushed ticket eventually gets its credit, and
a requested drain eventually returns gracefully. Latency, retry work and
actual worker scheduling fairness require separate measurements.

Publication is one-shot. Its safety check compares the actual drained counter
with the independently tracked register. The patient driver must observe that
publication and return gracefully. Only a recognized deadline permits force.

The [deadline run](Deadline.cfg) explored **8,024 distinct states**. It assumes
only that the controller eventually recognizes an expired deadline and acts
on it if the server is still running.
A permanently stalled actor or transport need never act again. The server
still returns, and the report agrees with the acceptor's published count.
TLC checks the safety invariants under both sets of assumptions.

| Changed behavior | Expected counterexample |
|---|---|
| [DropOffer](DropOffer.cfg) treats Full as a successful send | A child waits forever for a notice its parent never received. |
| [DropCredit](DropCredit.cfg) drops a retained credit on Full | The request is counted but the connection never receives permission to retire or proceed. |
| [RepeatOffer](RepeatOffer.cfg) retries a successful offer while awaiting its credit | Admission counts two notices for the same response. |
| [EarlyReuse](EarlyReuse.cfg) resets after sending the notice | The old request has no received credit when the decoder opens the second one. |
| [EarlyPublish](EarlyPublish.cfg) publishes while the register still has children | The driver could observe a drain-complete counter before exit accounting. |
| [RepeatPublish](RepeatPublish.cfg) ignores release of the empty register | Repeated publication increments the drained counter twice. |
| [SkipPublish](SkipPublish.cfg) omits publication | Admission has finished, but a patient controller never learns it can return. |
| [ForceEarly](ForceEarly.cfg) permits forced return on a stop request alone | The driver forces shutdown without a recognized deadline. |
| [EarlyReturn](EarlyReturn.cfg) finishes as soon as admission sees Drain | The register still contains a connection. |
| [CountOnCredit](CountOnCredit.cfg) snapshots received credits at cutoff | A forced report loses a request already counted by admission. |

## Boundaries and runtime evidence

The model covers external cancellation during a finite request burst from two
admitted clients while the acceptor survives. It omits re-admission, unsolicited or forged
notices, the legacy bare `Completed` input to the acceptor, child-initiated
shutdown, traps/failed admission, address reuse, allocations and saturated
64-bit counters. A child denied its credit cannot retire in the patient
scenario, so a Gone credit target needs a separate lifetime or failure model.
Root loss is a separate driver error. The scheduler, timer pool, real callback
suspension, TLS, OS deadlines and socket/heap reclamation need runtime evidence. A fair send abstracts the
private retry timer, self-Resume and subsequent callbacks that make another
attempt possible. The [HTTP retry model](../http-retry/README.md) checks these
triggers under finite and repeated contention. Lost wakes upstream of this HTTP protocol belong to the
[worker wake model](../worker-wake/README.md).

The [HTTP integration tests](../../../../tests/test_std_actor_http_server.rs)
exercise pipelined keep-alive under completion pressure, exhausted timers,
application mail, peer EOF and a forced deadline with a perpetually full
mailbox. The acknowledgement probe in that revision
fills all 16 child slots to force the acceptor retry and checks stage-owned
counts after shutdown of a suspended acceptor.
