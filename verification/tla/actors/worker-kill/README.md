# Kill and worker sleep

A kill can come from any thread. The actor's home must notice it when it is
busy with other turns and when it is about to sleep. Can a worker sleep beside
a kill, keep yielding past one, or start another turn of a killed actor? This [model](WorkerKill.tla) has two homes.
The near one owns an actor that yields at every checkpoint and one that waits
for mail. The far one owns an actor that waits for mail. Kills, messages,
pauses and resumes can arrive between any two steps. Actors can also stop by
themselves. Use the [suite command](../../README.md#run-the-checks) to run all
configurations.

## Model actions and implementation

All names are in [`std.actor`](../../../../stdlib/std/actor.plenty).

| Actions | Implementation boundary |
|---|---|
| `Kill` | `ParallelDirectory.kill` marks the actor. `link_kill` puts it on its home's kill list, sets the home's change flag and signals the home if it is armed. One lock covers all of it. |
| `Send` | `ParallelOperations.deliver` queues an actor that has no ticket and signals its armed home. |
| `Top`, `Collect` | `PinnedWorker.next_ticket` takes a kill in its first locked section. A worker with local tickets skips that section, and the second one, until its change flag is set. |
| `End` | The caller of `next_ticket` runs `end_killed`, which removes the local ticket with `HomeTickets.forget` and finishes the actor. |
| `Second` | The second locked section first goes back for a kill that arrived since `Top`. Otherwise it imports the home's queue with `fill`, or returns its tickets with `return_claims` during a pause. `has_work` is checked in the section that calls `RunBarrier.arm`. |
| `Poll`, `Disarm` | The native wait consumes the durable eventfd. A later locked section clears the sleeper entry. |
| `Yield`, `Park` | `dispatch` keeps a yielded ticket local while nothing has changed. |
| `Stop` | An actor that ends by itself leaves the kill list through `unlink_kill` before its slot can be reused. |
| `Pause`, `Resume` | `RunBarrier.pause` closes dispatch and signals armed homes. `ParallelControl.run` waits for every home before it opens another epoch. |

## What can end a sleep

A worker may arm its sleep only if every source of work either has nothing for
it or will still end the wait. `ParallelDirectory.has_work` is the single check
for sources that signal only armed homes.

| Source | Why it cannot be missed |
|---|---|
| Kill, message, spawn or other ready actor | `has_work`, under the lock that arms |
| Pause, last exit | The run flag and the occupied count, read under the same lock |
| Timer or wait deadline | `wait_deadline` bounds the wait |
| Socket | The selector is level-triggered |
| Finished blocking call | The producer writes to the home's eventfd whether or not it is armed ([model](../blocking-completion/README.md)) |
| Released heap pin | The last release writes to the home's durable eventfd |

This model covers the first two rows. A new source that signals only armed
homes belongs in `has_work`.

## Properties

| Name | Claim |
|---|---|
| `SleepsIdle` | A worker that would block has no kill and no queued ticket, and its epoch is open |
| `KillsConserved` | A killed actor is on its own home's list once, or being ended, until it is gone |
| `TicketsLive` | A live actor has at most one ticket, at its home. An ended actor has none |
| `KillServed`, `MailServed` | If the stage is eventually left running, every kill and message is served, even beside an actor that never stops yielding |
| `NoKilledStart` | No turn starts for an actor whose kill was accepted. A turn that was already running may end |
| `PauseCompletes`, `EpochEnds` | Every home leaves the epoch after a pause and after the last exit |

Weak fairness requires only that a worker that can keep stepping is eventually
scheduled. Nothing obliges anyone to send, kill, pause or resume.

## Evidence and limits

The [normal configuration](WorkerKill.cfg) exhausted **86,209 distinct states**
with all properties satisfied. Each control puts back one fault:

| Control | Fault | Violates |
|---|---|---|
| `ArmUnchecked` | The worker arms its sleep without looking for a kill | `SleepsIdle` |
| `KillUnsignalled` | A kill does not signal an armed home | `SleepsIdle` |
| `LastExitUnsignalled` | The last exit does not signal the other home | `SleepsIdle` |
| `LinkKept` | An actor that ends by itself stays on the kill list | `KillsConserved` |
| `TicketKept` | An ended actor keeps its local ticket | `TicketsLive` |
| `KillUnflagged` | A kill does not set the change flag | `KillServed` |
| `FlagCleared` | `fill` clears the change flag while a kill is pending | `KillServed` |
| `KillAfterTickets` | The second locked section looks for a kill only when it has no ticket | `NoKilledStart` |

`ArmUnchecked` is a fault that an early version of `kill` had. In its
five-state trace the kill arrives after the first locked section, finds no
sleeper to signal, and the worker then arms. `KillAfterTickets` is a fault that
a later version had. The kill arrives in the same gap, but its victim has a
ticket, and the worker starts it.

The model leaves out slot reuse, restarts, supervision, timers, sockets,
blocking calls and descriptor errors. It treats `end_killed` as one step, and
assumes finite turns and correct mutexes and eventfds.

These tests in `tests/test_std_actor.rs` exercise the implementation:

| Test | Covers |
|---|---|
| `a_kill_wakes_a_worker_that_is_about_to_sleep` | The gap between looking for kills and arming |
| `kill_races_with_stops_traps_and_other_kills` | Kills that race with other exits |
| `kill_ends_an_actor_in_any_state_and_tells_its_parent_once` | Each state an actor can be in |

`parallel_actor_counters_across_pinned_callbacks` in
`src/threading/parallel_actor.rs` holds a worker between its two locked
sections, kills an actor that has a queued or a local ticket, and requires the
worker to end it without another turn.
