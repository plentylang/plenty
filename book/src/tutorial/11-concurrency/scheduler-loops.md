# Submit and receive in a helper loop

A scheduler can submit work and receive completions in ordinary helper
functions while the owning pool stays open. This example keeps **one accepted
job outstanding** at a time, avoiding deadlock between the work queue and
completion channel. To keep several jobs in flight, use `std.sync.Completions`
as in [keeping several jobs in flight](scheduler-window.md).

```plenty
@copy
enum Stopped:
    Cancelled

type WorkError = OverflowError[i64] | Stopped
type ScheduleError = ParseError | WorkError | RecvError | SubmitError[()]

def calculate(value: i64, stop: &CancellationToken) -> Result[i64, WorkError]:
    if stop.is_cancelled():
        return Err(Stopped.Cancelled)
    Ok(value * value)

def work(value: i64, stop: CancellationToken, sender: Sender[Result[i64, WorkError]]) -> ():
    outcome = calculate(value, &stop)
    # Disconnection means the scheduler abandoned reception during cleanup.
    # Computation failures travel in the message, not in an ignored future.
    drop(sender.send(outcome))

def submit_run(pool: &ThreadPoolExecutor, value: i64, stop: CancellationToken, sender: Sender[Result[i64, WorkError]]) -> Result[(), SubmitError[()]]:
    future = pool.submit(work, value, stop, sender).drop_job()?
    drop(future)
    Ok(())

def dispatch(pool: &ThreadPoolExecutor, inputs: &list[str], stop: &CancellationToken, outbox: &Sender[Result[i64, WorkError]], inbox: &Receiver[Result[i64, WorkError]]) -> Result[i64, ScheduleError]:
    mut total = 0
    for text in inputs:
        value = i64.parse(*text)?
        submit_run(pool, value, stop.share(), outbox.share())?
        total += inbox.recv()??
    Ok(total)

def run(inputs: &list[str], stop: &CancellationToken) -> Result[i64, AllocError | PoolError | ScheduleError]:
    with stop.cancel_on_exit():
        outbox, receiver = channel[Result[i64, WorkError]](1)?
        with ThreadPoolExecutor(1, 1)? as pool, stop.cancel_on_exit(), receiver as inbox:
            return dispatch(pool, inputs, stop, &outbox, inbox)

def main() -> Result[(), AllocError | IoError | PoolError | ScheduleError]:
    inputs = ["1", "2", "3"]?
    stop = CancellationToken()?
    print(run(&inputs, &stop)?)?
    invalid = ["1", "invalid"]?
    invalid_stop = CancellationToken()?
    match run(&invalid, &invalid_stop):
        case Err(ParseError.Invalid):
            print("setup error preserved")?
        case _ as other:
            drop(other?)
    overflowing = ["9223372036854775807"]?
    overflow_stop = CancellationToken()?
    match run(&overflowing, &overflow_stop):
        case Err(OverflowError(_)):
            print("worker error preserved")?
        case _ as other:
            drop(other?)
    cancelled = CancellationToken()?
    cancelled.cancel()
    match run(&inputs, &cancelled):
        case Err(Stopped.Cancelled):
            print("cancelled")?
        case _ as other:
            drop(other?)
    Ok(())
```
```output
14
setup error preserved
worker error preserved
cancelled
```

`inbox.recv()??` propagates a channel error first and the worker's `WorkError`
second. `submit_run` drops the future handle on success (which neither joins
nor cancels the accepted job) and uses `.drop_job()?` to discard an unstarted
job's captures on failure. If rejected work needs retry or resource cleanup,
use the [owned-job form](owned-worker-jobs.md) instead of `.drop_job()`.

## Cleanup at exit is not cleanup during a call

`receiver` is the last `with` manager so it drops first on any exit,
disconnecting blocked senders before `stop` cancels and `pool` joins accepted
jobs. The outer `stop.cancel_on_exit()` also covers channel or pool setup
failure. Keep in mind:

- **No extra receiver aliases:** dropping `receiver` disconnects the channel
  only when no other receiver handle exists.
- **Cooperative cancellation:** checking `stop` does not interrupt a blocking
  `send`, child wait, or foreign call. Use a
  [cancellable deadline operation](deadlines.md) such as `std.sync.send_before`
  when a wait must observe cancellation while the receiver stays alive, and
  release held locks before joining.
- **Live during helpers:** `receiver` stays open throughout `dispatch`, so a
  helper must not shut down the pool mid-call while a producer may be blocked
  sending. Likewise, drop `receiver` before
  [waiting on a future](future-cancellation-and-waits.md#jobs-that-send).

## When the current checker rejects a larger helper

The deadlock checker accepts ordinary helpers like `dispatch` above, but may
conservatively reject a helper that calls erased/capability-bearing callbacks
or owns another pool while submitting transitively. Read the diagnostic's call
chain first; see
[helper-based schedulers](../../design/facilities/03-concurrency/executors.md#helper-based-schedulers)
for the exact static rules (`discovered` versus `assumed` shutdowns and
`Submitter` limits).

When a rejected call graph requires restructuring:

- Move only the dispatch loop into the pool-owning `with` block, keeping
  `prepare`, `submit_run`, and completion bookkeeping in small helpers so only
  `submit_run` receives the pool.
- When batching preparation, keep already-prepared resources in caller-owned
  state so a later error cleans them up cleanly (see
  [partial preparation](scheduler-preparation.md)).
- Never wrap the pool in a class to evade the check, and never ignore
  `SubmitError.Full` or spin on `submit_nowait` without receiving progress (see
  [keeping several jobs in flight](scheduler-window.md) and
  [recovering rejected submissions](submission-backpressure.md)).
