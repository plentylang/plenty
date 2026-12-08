# Pinned blocking completions

A busy home can run cached local tickets without taking the directory lock. A
parked home can sleep indefinitely on its selector and worker eventfd. Both must
observe a terminal blocking job once the home and its owner receive service.

## Protocol and implementation mapping

| Model action | Runtime boundary |
|---|---|
| `Prepare`, `Commit` | [Registry](../../../../plenty-runtime/src/blocking/registry.rs) reserves a slot before input copying. Retirement can invalidate the reservation before commit. The model captures the attachment and actor incarnation at reservation, then compares them at commit. |
| `Publish`, `FinishLate` | Registry finish or expiry stores the first terminal outcome and calls [home publication](../../../../plenty-runtime/src/blocking/wake.rs) while holding the pool mutex. A timeout can be taken while the native call still runs. Its later return releases the worker's claim without changing the outcome. |
| `Checkpoint`, `Scan`, `Record` | [PinnedWorker.next_ticket and ParallelDirectory.collect_blocking](../../../../stdlib/std/actor.plenty) sample the home epoch before scanning the registry and retain that sample. A publication after an empty scan and before the worker records its sample must still cause a later scan. An exactly full batch sets a continuation even when the home dispatches a local CPU ticket. |
| `Dispatch`, `Wake` | A busy peer always supplies another checkpoint. In the parked profile, the home may enter [worker poll](../../../../plenty-runtime/src/actor_heap/native/worker.rs) with no timeout or external traffic. The eventfd stays readable across the decision to sleep and coalesces multiple publications until the home consumes it. |
| `Mail`, `Take` | The directory holds a pending flag. Under its lock, the scheduler resolves the current actor key, and `pool_mail` queries the registry for the attachment, address and incarnation. The registry tracks `notified` and `delivered` separately. [Typed take](../../../../plenty-runtime/src/blocking/api.rs) checks the job generation, owner and format, and moves the outcome out exactly once. |
| `Invalidate`, `Reattach` | Actor retirement removes matching waiters and invalidates their preparing reservations. [Detaching the pool](../../../../plenty-runtime/src/blocking/pool.rs) does the same for every owner while holding its mutex. A fresh attachment or replacement actor can submit new jobs. |

The registry waiter is authoritative for dispatch. A previously noticed job has
no independent queued copy of its ID in the directory. A stale directory hint
can cause an empty lookup after retirement. The model collapses that lookup to
stuttering and makes waiter invalidation atomic. A callback that already took
its result owns it even if teardown follows.

## Bounds and obligations

Two jobs share one pool and one home. The scan budget is one notice (eight in
the runtime), so a full scan can leave a second eligible job. Each job ID is
used for one submission; numeric slot reuse and generation wrap are outside
the model. The replacement profile permits one same-address restart and one
detach/reattach, independently, while jobs are preparing, running or observed.
The other profiles keep owner identity fixed and exercise a permanently busy or
parking home. The first checkpoint forces a scan, as at the start of a run epoch.

`LiveOwner` excludes waiters belonging to a retired owner. `StableResult`
preserves the first outcome across a late worker return. `AtMostOnce` checks
that each job produces at most one mail delivery and at most one successful
take, in that order. `Observed` starts at terminal **publication**. If the
waiter stays live, a fair home eventually delivers its reserved mail and its
callback takes the result. Retirement or detach explicitly discharges the
obligation.

Weak fairness covers the home scheduler step, service of each noticed job and
the consuming callback. No fairness assumption requires admission, worker
return, timeout, restart or reattachment. Each profile permits quiescence. The
model treats application callbacks as consumers of their notified job. It
omits direct polling/early take, explicit abandonment, allocation failures,
paused stages, pool shutdown, selector errors and competing traffic after the
two submissions. It does not bound callback latency. The epoch models coherent
publication under the native mutex and a retained eventfd; CPU memory-order
implementations, stripe collisions, counter wrap and descriptor lifetime need
native tests.

## Reproduce

From the repository root, with the [suite's pinned TLC jar](../../README.md):

```sh
python3 verification/tla/check.py --jar /tmp/tla2tools-1.7.4.jar actors/blocking-completion
```

TLC 2.19 exhausted 3,384 distinct states for the busy home, 4,914 for the
parking home, and 119,242 for the parking home with restart and reattachment.
Both jobs can span the lifecycle transitions independently. Each positive
configuration checks the invariants and the temporal property.

| Fault | Counterexample |
|---|---|
| `MissCheckpoint` | With no epoch increment a busy home skips the scan forever, although its eventfd is readable. |
| `MissPark` | Without the eventfd signal a sleeping home never samples the new epoch. |
| `MissBatch` | Two completions arrive before a scan. The epoch matches after the first notice and the second waits forever. |
| `LateSample` | Reading the epoch after an empty scan acknowledges a racing publication without seeing its result. |
| `StaleCommit` | A snapshot started before invalidation commits a job for its former owner. |
| `OverwriteTimeout` | A worker returns after its timeout and replaces the first outcome. |
| `RepeatedMail`, `RepeatedTake` | A second delivery or take violates per-job counts. |

[Native registry tests](../../../../plenty-runtime/src/blocking/api/tests.rs)
exercise timeout while running, retirement during snapshot, independent wake
descriptors, wrong owner/format and physical slot reuse. The
[pinned actor fixtures](../../../../tests/test_std_actor.rs) cover completion
delivery while parked and while peer actors checkpoint continuously.
