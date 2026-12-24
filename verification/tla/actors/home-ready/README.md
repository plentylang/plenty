# Home-local checkpoint queue

One home worker runs a CPU actor that may yield forever. A remote publisher can
make one peer runnable at any time. The controller may pause and resume the
home repeatedly. This isolates two boundaries in the pinned queue design for
issue #1072: servicing remote arrivals while local CPU work stays ready, and
registering for wakeup after the local queue empties.

| Action | Implementation obligation |
|---|---|
| `Finish(TRUE)` | At a checkpoint, retain the activation on its home and put it at the FIFO tail. Completing the CPU actor instead lets TLC explore the last-local-ticket case. |
| `Boundary` | Consult the home’s slow-path hint before claiming a slice. Import published work or acknowledge a pause under the directory lock. This model checks each turn. A batched implementation needs its own finite bound on the delay. |
| `Publish`, `Pause` | Make work or a pause request visible and signal an armed home. Publication and pause also set the home’s hint. A signal persists if the home has registered but has yet to enter poll. |
| `ObserveHint`, `Finish(TRUE)` | Observe a clean or dirty hint during the CPU slice. Preserve a new hint if a producer races that observation. During reconciliation append earlier arrivals before requeueing the yielding actor. |
| `Arm`, `Wait`, `Wake` | Recheck both the incoming queue and the run flag atomically with publishing the sleeper. Wait and consume the durable signal in separate steps. |
| `Resume` | Restart only after the home acknowledges. A claimed slice can complete during a pause request, and the local queue survives the pause. |

The implemented worker retains up to eight tickets. Its checkpoint fast path
appends to the home FIFO after acquiring the hint. Only the directory-locked
fill clears the hint, under the same mutex used by publishers. An empty home
rechecks the run state and incoming work while holding that mutex and registers
its wake descriptor before unlocking. The [native scheduler regression](https://github.com/plentylang/completed-proposals/blob/main/multicore-actors/evidence.md#home-ready-publication-and-sleeper-registration)
forces publication on either side of requeue and of sleeper registration.
The [worker-wake model](../worker-wake/README.md) separately covers a two-home
pause and selector readiness.

`Conserved` counts the CPU activation and published peer ticket across the
local queue and active slice. The only fairness premise is weak fairness of
worker steps, including finishing a claimed slice. Neither publication nor
controller commands are forced. Pause must eventually be acknowledged. Once
the stage stays running, an incoming peer must eventually finish even if
the CPU actor checkpoints forever. The state bounds omit selector events,
timers, allocator refusal, multiple incoming publishers and memory ordering.

Run the suite from the checkout with
`python3 verification/tla/check.py --jar PATH_TO_JAR actors/home-ready`.
The correct protocol exhausted 79 distinct states. Each negative control
breaks one ordering decision.

| Control | Counterexample reproduced by the model |
|---|---|
| `LateClear` | Read a clean hint, publish a peer, then clear the hint using the stale observation. The CPU actor can monopolise the home indefinitely. |
| `SkipImport` | Publish to an active home. Its CPU actor keeps yielding to itself, so the incoming peer never reaches the local queue. |
| `Prepend` | Import the peer behind the CPU actor. Putting that actor back at the front on every yield keeps the queued peer from running. |
| `MissMail` | Publish after the home observes empty and before it arms. Without the incoming-work recheck it goes to sleep with the ticket outstanding. |
| `MissPause` | Request pause in the same gap. Without the run-state recheck the home sleeps and the controller never receives its acknowledgement. |
