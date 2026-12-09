# Blocking job slot reuse

A deadline can publish a timeout while native code still holds the job ID.
Taking that outcome drops the registry mutex between moving the outcome into
the callback and releasing its claim. Worker return and claim release can now
happen in either order. The physical slot must remain occupied until both have
finished. Once reused, the same actor can still present its old job handle.

## Actions and runtime boundaries

| Model | Runtime operation |
|---|---|
| `Admit`, `Start` | [Registry commit and start](../../../../plenty-runtime/src/blocking/registry.rs) assign a fresh generation to the slot, then hand the invocation and ID to a native worker. Admission combines a successful prepare and commit. |
| `Terminate("timeout")`, `CloseCancel` | Expiry or a cancelling close publishes the first terminal outcome and signals the token. Queued work becomes finished immediately. A close also prevents further admission. |
| `Abandon(g)` | An explicit abandon validates the handle before removing its waiter. Owner retirement and detach use the same waiter-removal transition, without needing a public handle. A running invocation retains its slot when its waiter leaves. |
| `Finish` | The worker returns with its original slot index and generation. A waiting job can publish once. A departed waiter can release the slot if no claimant is copying its outcome. |
| `BeginTake(g)`, `EndTake` | [Typed take](../../../../plenty-runtime/src/blocking/api.rs) locates the generation and checks the owner and format under the lock. A successful claim clears the waiter and retains the slot across copying or error handling. End-take releases the slot if execution has finished. |

## Bounds and results

Two sequential generations share one physical slot. Both use the same owner
and result format, so those checks cannot distinguish a stale handle. Both IDs
remain available to the caller after reuse. Rejected calls, failed admission,
and repeated cancellation with an existing outcome leave the registry unchanged.
The model represents timer expiry as an event. A finish at or after deadline
with a live waiter can be represented by expiry followed by finish. The native
implementation also checks the clock inside finish. The model omits copying
bytes, allocator failures, generation exhaustion, shutdown joins and scheduler
notification. The [pinned completion model](../blocking-completion/README.md)
checks wake, delivery and actor replacement.

TLC 2.19 explored 122 distinct states in each positive configuration:

- `PinsOwned` checks that the worker and result claimant each retain their
  original slot generation until release. `HandleIsolation` rejects a stale
  take or abandon. `StableResult` compares the visible outcome with the first
  one published for that generation.
- `UnboundedCall` lets native code run indefinitely. After the waiter leaves
  **and** the worker has returned, `AfterReturn` requires the slot to be
  released. Weak fairness of end-take assumes the claimant finishes its
  off-lock work and reacquires the registry mutex.
- `ReturningCall` also assumes weak fairness of worker finish. Under this
  additional assumption, every departed waiter's slot is eventually
  released (`DepartedReclaimed`). Neither property assumes that a live waiter
  consumes a result or that a replacement is admitted.

| Negative control | Counterexample |
|---|---|
| `EarlyAbandon` | Removing a running waiter's slot leaves the worker holding its old ID. |
| `EarlyEnd` | Releasing a timed-out claim before worker return frees the running job's slot. |
| `EarlyFinish` | Returning after a waiter claims a timeout frees the claimant's slot before end-take. |
| `IndexOnly` | An old handle abandons a same-owner replacement after physical reuse. |
| `LateOverwrite` | A late return replaces an already published terminal error. |
| `LeakFinish` | The final worker returns after the waiter leaves, but the slot stays occupied forever. |
| `StuckCall` | Without the worker-return assumption, a departed waiter's worker may hold its slot forever. |

The [native registry regression](../../../../plenty-runtime/src/blocking/api/tests.rs)
`timed_out_slot_waits_for_worker_and_result_claim_before_reuse` drives both
release orders, retries admission with one pin outstanding and checks that old
handles cannot take or abandon the same owner's replacement.

Run this profile with the [suite's pinned TLC jar](../../README.md):

```sh
python3 verification/tla/check.py --jar /tmp/tla2tools-1.7.4.jar actors/blocking-slot
```
