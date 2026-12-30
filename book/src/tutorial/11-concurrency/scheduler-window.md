# Keep several jobs in flight

The [helper-loop scheduler](scheduler-loops.md) keeps one job outstanding.
To keep several running at once, collect their results with
[`std.sync.Completions`](../../design/stdlib/sync.md#completionst), which holds
a bounded number of accepted jobs and returns ready outcomes as slots become available:

```plenty
from std.sync import Completions

type Outcome = Result[i64, OverflowError[i64]]
type ScheduleError = ParseError | OverflowError[i64] | FutureError | SubmitError[()]

def square(value: i64) -> Outcome:
    Ok(value * value)

def add(total: &mut i64, finished: Option[Result[Outcome, FutureError]]) -> Result[(), ScheduleError]:
    match finished:
        case Some(outcome):
            *total += outcome??
        case Nothing:
            pass
    Ok(())

def dispatch(pool: &ThreadPoolExecutor, inputs: &list[str], done: &mut Completions[Outcome]) -> Result[i64, ScheduleError]:
    mut total = 0
    for text in inputs:
        value = i64.parse(*text)?
        job = def once [value]() -> Outcome:
            square(value)
        add(&mut total, done.submit(pool, job).drop_job()?)?
    while not done.is_empty():
        add(&mut total, done.next())?
    Ok(total)

def run(inputs: &list[str], workers: Positive[i64], queue: Positive[i64], in_flight: Positive[i64]) -> Result[i64, AllocError | PoolError | ScheduleError]:
    mut done = Completions[Outcome](in_flight)?
    with ThreadPoolExecutor(workers, queue)? as pool:
        return dispatch(pool, inputs, &mut done)

def main() -> Result[(), AllocError | IoError | PoolError | ScheduleError]:
    inputs = ["1", "2", "3", "4", "5", "6", "7", "8"]?
    print(run(&inputs, 1, 1, 1)?)?
    print(run(&inputs, 2, 3, 4)?)?
    overflowing = ["1", "9223372036854775807", "2", "3", "4"]?
    match run(&overflowing, 1, 1, 1):
        case Err(OverflowError(_)):
            print("worker error preserved")?
        case _ as other:
            drop(other?)
    Ok(())
```
```output
204
204
worker error preserved
```

Each job returns its result directly instead of sending on a channel. `submit`
returns `Nothing` while a slot is free; when `done` is full, it waits for one
finished job, submits the new job, and returns `Some(outcome)`. `next` returns
the same `Option` while draining, and `outcome??` propagates `FutureError` and
then the job's `OverflowError`.

If the pool rejects a job (`Shutdown`, `OutOfMemory`, or `CapacityOverflow`),
the error carries the unstarted job and leaves finished results untouched in
`done`. Match the error instead of calling `.drop_job()?` when you need to
recover the job (see [recovering rejected submissions](submission-backpressure.md)).

## Make room before preparing

When building a job is expensive or acquires a resource, free a slot before
preparing it:

```plenty fragment
if done.is_full():
    add(&mut total, done.next())?
job = prepare(text)?   # may fail; nothing was reserved
add(&mut total, done.submit(pool, job).drop_job()?)?
```

Because only this scheduler submits through `done`, the freed slot stays open
during `prepare`, and a failed preparation leaves nothing to release. Keep
locks and partial state in your own variables (see
[partial preparation](scheduler-preparation.md)).

## Wait with a deadline or a stop request

- `done.next_before(&deadline, &cancel)` bounds a wait with `Result[_, WaitError]`.
- `done.next_or_recv_before(&receiver, &deadline, &cancel)` waits for a
  finished job or a channel message, returning `Selected.First(result)` or
  `Selected.Second(message)` (waiting messages win over finished jobs so stop
  requests are not starved).
- `done.cancel_queued()` cancels unstarted jobs, which report
  `Some(Err(FutureError.Cancelled))`.

Any finished job wakes the collector, even when an earlier job is blocked.
The deadline methods also check for cancellation and wake messages after
at most 10 ms of sleeping. On an early return, dropping `done`
discards unread results while the pool finishes and joins accepted jobs.

## Why it cannot hang

A scheduler that submits work and receives results over a bounded channel
can deadlock. Once the channel fills, workers may block sending results
while the scheduler waits for a slot to submit the next job.

Here each job writes its result into its own future. A full collector
waits for one job to finish, and a full pool queue waits for a worker
to take a job. Neither needs the scheduler to receive a message. The
collector holds at most the number of slots you chose at construction.

The same rule applies inside a helper. If it submits several jobs, one
may have to finish before the helper returns. Return the result through
the future so the caller can wait safely. To poll without waiting, use
`done.next_now()`. It returns `Nothing` when no result is ready.

## Wait for the first success

The first replica to reply might report an error. `done.next()` gives you
that error immediately. [`race_ok`](../../design/stdlib/sync.md#first-successful-result)
waits for a successful reply from either of two jobs. Here one channel has
lost its sender and the other holds an answer.

```plenty
from std.sync import race_ok, recv_before, WaitError
from std.time import deadline_after, monotonic_now, seconds

type Reply = Result[str, WaitError]

def main() -> Result[i32, AllocError | IoError | PoolError | RangeError | SendError[str]]:
    gone, local = channel[str](1)?
    drop(gone)
    sender, remote = channel[str](1)?
    sender.send("answer")?
    stop = CancellationToken()?
    deadline = deadline_after(&monotonic_now(), &seconds(2u32))?
    other = copy(deadline)?
    left = stop.share()
    right = stop.share()
    first = def once [local, deadline, left]() -> Reply:
        recv_before(&local, &deadline, &left)
    second = def once [remote, other, right]() -> Reply:
        recv_before(&remote, &other, &right)
    with ThreadPoolExecutor(2, 2)? as pool:
        match race_ok(pool, first, second, &stop):
            case Ok(reply):
                print(reply)?
                Ok(0i32)
            case Err(_):
                Ok(1i32)
```
```output
answer
```

Give both jobs the same deadline and shares of a fresh stop token.
When one succeeds, the race signals the token and waits for the other job
to finish. `recv_before` observes that signal even if the channel stays
empty. A plain `recv` could leave the caller waiting forever.

The closures carry the receivers, deadlines and tokens. For jobs that need
no inputs, pass function names directly, as in
`race_ok(pool, local_lookup, remote_lookup, &stop)`. End any lock scope
the jobs need before starting the race. Even a cancelled job may need that
lock to finish cleanup.

This example exits with status 1 on failure. If you need to recover
resources, match [`RaceError`](../../design/stdlib/sync.md#first-successful-result).
It keeps both failures in input order or gives back any unsubmitted jobs.

## Without `Completions`: a completion channel

Use a channel when jobs send multiple messages or another thread receives them.
Never block in `submit` while owing the channel a receive: call `submit_nowait`,
and on `Full(job)`, receive one completion to unblock a worker and retry the
**same** job:

```plenty
type Completion = Result[i64, OverflowError[i64]]
type ScheduleError = ParseError | OverflowError[i64] | RecvError | SubmitError[()]

def square(value: i64) -> Result[i64, OverflowError[i64]]:
    Ok(value * value)

def work(value: i64, sender: Sender[Completion]) -> ():
    # Disconnection means the scheduler abandoned reception during cleanup.
    drop(sender.send(square(value)))

def receive_one(inbox: &Receiver[Completion], outstanding: &mut i64) -> Result[i64, ScheduleError]:
    completion = inbox.recv()?
    *outstanding -= 1
    Ok(completion?)

def admit[F: OnceCallable[[], ()]](pool: &ThreadPoolExecutor, job: F, inbox: &Receiver[Completion], outstanding: &mut i64, total: &mut i64) -> Result[(), ScheduleError]:
    mut attempt = pool.submit_nowait(job)
    while True:
        match attempt:
            case Err(SubmitError.Full(job)):
                if *outstanding == 0:
                    # No completion of ours is owed, so waiting cannot block a worker of ours.
                    attempt = pool.submit(job)
                else:
                    *total += receive_one(inbox, outstanding)?
                    attempt = pool.submit_nowait(job)
            case _ as other:
                drop(other.drop_job()?)
                break
    *outstanding += 1
    Ok(())

def dispatch(pool: &ThreadPoolExecutor, inputs: &list[str], outbox: &Sender[Completion], inbox: &Receiver[Completion]) -> Result[i64, ScheduleError]:
    mut outstanding = 0
    mut total = 0
    for text in inputs:
        value = i64.parse(*text)?
        sender = outbox.share()
        job = def once [value, sender]() -> ():
            work(value, sender)
        admit(pool, job, inbox, &mut outstanding, &mut total)?
    while outstanding > 0:
        total += receive_one(inbox, &mut outstanding)?
    Ok(total)

def run(inputs: &list[str], workers: Positive[i64], queue: Positive[i64], completions: Positive[i64]) -> Result[i64, AllocError | PoolError | ScheduleError]:
    outbox, receiver = channel[Completion](completions)?
    with ThreadPoolExecutor(workers, queue)? as pool, receiver as inbox:
        return dispatch(pool, inputs, &outbox, inbox)

def main() -> Result[(), AllocError | IoError | PoolError | ScheduleError]:
    inputs = ["1", "2", "3", "4", "5", "6", "7", "8"]?
    print(run(&inputs, 1, 1, 1)?)?
    print(run(&inputs, 2, 3, 1)?)?
    overflowing = ["1", "9223372036854775807", "2", "3", "4"]?
    match run(&overflowing, 1, 1, 1):
        case Err(OverflowError(_)):
            print("worker error preserved")?
        case _ as other:
            drop(other?)
    Ok(())
```
```output
204
204
worker error preserved
```

`outstanding` tracks accepted jobs whose completion has not been received
(bounded by `workers + queue + completions`). When `submit_nowait` returns
`Full(job)` and `outstanding > 0`, `receive_one` blocks on real progress rather
than busy-spinning, and `Full(job)` returns the unstarted job for retry without
re-preparing it.

This channel protocol requires:

- Each accepted job sends exactly one completion, received only by this
  scheduler (subtract cancelled jobs yourself if you call `pool.cancel_pending()`).
- Other submitters to the same pool do not wait on this scheduler.
- Rejected jobs are retried, never run inline (running a sending job inline can
  block the sole receiver).

On early error, the last-entered `receiver` guard drops first, disconnecting
blocked senders so the pool drains and joins. For stop signals or deadlines,
use [deadline-aware selection](channel-selection.md#wait-until-a-deadline-or-a-stop-request)
and preserve partially prepared state as in
[partial preparation](scheduler-preparation.md).
