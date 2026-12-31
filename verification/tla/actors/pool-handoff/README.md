# Connection pool handoff

A connection that comes back to a full pool goes straight to the longest
waiter. That waiter may be giving up, or being killed, at the same moment. Can
a connection be lost or lent twice, or a waiter be forgotten? This
[model](PoolHandoff.tla) has two or three borrowers and one or two places.
Borrowers wait, time out, cancel, connect, lose a connection to the idle check,
return it, and end in any state. Idle connections expire and the pool can close
at any time. Use the [suite command](../../README.md#run-the-checks) to run all
configurations.

## Model actions and implementation

The state is in the [pool registry](../../../../plenty-runtime/src/aggregates/pool/registry.rs).
Each step on it holds the pool's lock. Events are signalled, and descriptors
closed, by `After.settle` once the lock is released.

| Actions | Implementation boundary |
|---|---|
| `Acquire` | `State.acquire` takes the waiter's grant, an idle connection or a free place, or joins the queue. [`obtained`](../../../../stdlib/std/net/pool.plenty) calls it first, after its event became readable, and once more after its deadline. |
| `Timeout`, `Cancel`, `GiveUp` | The wait ends without a grant and calls `State.leave`. A grant can still arrive before it. |
| `Leave`, `GiveBack` | `leave` passes a granted place on through `give_back`, which chooses the longest waiter. |
| `Connect`, `Replace`, `Return` | `install` or `secure`, `replace` after a failed idle check, and `release` or `abandon` |
| `Die` | `reclaim` takes back everything that a trapped, killed or discarded actor had. |
| `Signal` | The write to a borrower's eventfd, at any time after the lock was released |
| `ExpireIdle` | `State.expire` |
| `Close`, `Tell`, `DropIdle`, `Finish` | `close` marks all waiters in one step, then signals them and drops idle connections one at a time. `finish` completes once nothing is outstanding. |

## Properties

| Name | Claim |
|---|---|
| `PlacesConserved` | Each place is free, idle, held by one borrower or granted to one waiter |
| `NoWaitBesidePlace` | Nobody waits while a place is idle or free |
| `OldestFirst` | No waiter is granted a place before an earlier one |
| `WaitersPresent` | Every queue entry belongs to a borrower that is waiting |
| `NoEmptyWake` | A readable event always has a reason, so a waiter never spins |
| `FinishedEmpty` | A closed pool has all its places back and no waiters |
| `Served` | Every wait ends if borrowers return their loans |
| `CloseWakes` | Closing ends every wait, even if no loan is returned |
| `CloseCompletes` | Closing finishes if borrowers return their loans |

Weak fairness covers steps that a thread has begun: a woken waiter's call, the
write to an event, and the closing thread's work. No deadline has to pass.
`Spec` also assumes that a loan ends. `KeptLoans` does not.

## Evidence and limits

| Configuration | Bounds | Distinct states |
|---|---|---:|
| `OnePlace` | Three borrowers, one place | 18,269 |
| `TwoPlaces` | Three borrowers, two places | 10,241 |
| `Reuse` | Two borrowers with two requests each, one place | 15,213 |
| `KeptLoans` | As `OnePlace`, and loans may last forever | 18,269 |

All four satisfy their properties. Each control puts back one fault:

| Control | Fault | Violates |
|---|---|---|
| `GrantLost` | A waiter that leaves drops the place it was just granted | `PlacesConserved` |
| `Overtaken` | A returned connection becomes idle while others wait | `NoWaitBesidePlace` |
| `NewestFirst` | The newest waiter is served first | `OldestFirst` |
| `WaiterForgotten` | An actor that ends stays in the queue | `WaitersPresent` |
| `GrantUnsignalled` | A granted waiter is not signalled | `Served` |
| `CloseForgotten` | Closing does not tell the waiters | `CloseWakes` |

The model leaves out the waiter limit, connection attempts that fail, TLS,
saved state, descriptors and allocation failure. A borrower's number stands for
its heap, so heap address reuse is not covered.

The [pool tests](../../../../tests/test_std_net_pool.rs) exercise the
implementation with actors, threads and random faults. The runtime test
`a_waiter_that_leaves_after_a_grant_passes_the_connection_on` fixes the order
that `GrantLost` needs, because random timing does not reach it.
