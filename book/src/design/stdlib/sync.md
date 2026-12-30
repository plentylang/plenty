# `std.sync`

Exports `CancellationToken`, the existing
[cooperative cancellation facility](../facilities/03-concurrency/cancellation.md),
`Mutex[T]` and its `LockError`, the typed deadline waits, the pool result
collector `Completions[T]` and [`race_ok`](#first-successful-result). The imported
and prelude `CancellationToken` types are identical. Importing the token
adds no wrapper, allocation or effect permission. Import `Mutex` explicitly
through an item or module alias. Supported target: x86_64 Linux GNU.

`CancellationToken() -> Result[CancellationToken, AllocError]` creates an owned
shared state in one fallible allocation.

| Method | Result | Effect |
|---|---|---|
| `share()` | `CancellationToken` | Explicitly retain the same state |
| `cancel()` | `()` | Permanently request cancellation and wake token waiters |
| `is_cancelled()` | `bool` | Observe the request |
| `wait()` | `()` | Wait until cancellation is requested |
| `wait_timeout_ms(timeout_ms: u64)` | `bool` | Observe cancellation within the budget |
| `cancel_on_exit()` | `with` guard | Cancel on every exit from the `with` block; see [cancel on every exit](../facilities/03-concurrency/cancellation.md#cancel-on-every-exit) |

Methods borrow the handle, allocate nothing, and copy no captured data. Share
and observation have constant bookkeeping; cancellation also wakes waiters.
Lock contention and scheduling have no bounded latency. Tokens are safe to move
or explicitly share into eligible workers; borrowed handles retain ordinary
loans. Dropping the last handle releases the state but does not request stopping.
Cancellation is idempotent and does not reset.

A token does not interrupt instructions, cancel a future, or wake a channel
wait. Workers must return cooperatively, using bounded waits where needed.
[`std.time`](time.md) supplies deadline arithmetic and timeout conversion.

## Typed deadline waits

Use these waits for channels, futures and tokens in application code, and
always in a loop that must stop on request: a worker, a long poll, or a server
that drains on a signal. They borrow the handles, allocate nothing, and preserve the deadline across
wakeups. `deadline` and `cancel` are the last two parameters.

| Operation | Result |
|---|---|
| `recv_before(&receiver, &deadline, &cancel)` | `Result[T, WaitError]` |
| `send_before(&sender, value, &deadline, &cancel)` | `Result[(), SendBeforeError[T]]` |
| `select_recv_before(&first, &second, &deadline, &cancel)` | `Result[Selected[A, B], WaitError]` |
| `future_before(&future, &deadline, &cancel)` | `Result[(), WaitError]` |
| `cancelled_before(&token, &deadline, &cancel)` | `Result[(), WaitError]` |

`WaitError` has `TimedOut`, `Cancelled` and `Disconnected` (channels only).
Every `SendBeforeError[T]` variant (`TimedOut`, `Cancelled`, `Disconnected`)
returns the original unsent value, without copying it. Cancellation visible
before an attempt wins even over readiness. Otherwise an already-ready value
or disconnection wins over an expired deadline. Selection keeps the builtin's
first-receiver priority. Future observation leaves its result owned by the
future and does not cancel its worker. Token observation leaves its state intact.

Channel and future primitives cannot wake on a separate token, so these wrappers
sleep in slices of at most 10 ms, rechecking cancellation between slices. This
is a polling interval, not a hard latency guarantee under scheduler or lock
contention. Positive fractional milliseconds round up when passed to the native
wait, so a final slice can overrun by less than 1 ms. No deadline is restarted.

Low-level millisecond methods have explicit unit names: `send_timeout_ms`,
`recv_timeout_ms`, `wait_timeout_ms` on futures and tokens, and
`select_recv_timeout_ms`. The original `_timeout` spellings remain compatibility
aliases with the same millisecond units. They
[take no token](../facilities/03-concurrency/timed-selection.md): only a
token's own `wait_timeout_ms` observes a `CancellationToken`, and no token wakes
a channel, selection or future wait, so a stop request waits for the whole
budget. Do not pass a long
budget to a channel, selection or future primitive where shutdown must be
prompt; the [signal lesson](../../tutorial/11-concurrency/stop-on-signal.md#stop-a-long-wait-on-a-signal)
stops a long `select_recv_before` on `SIGTERM` instead.

## `Mutex[T]`

A value that workers update through shared references or
[`Shared[Mutex[T]]`](../facilities/01-builtins/shared.md) handles, one lock
holder at a time. See [mutexes](../facilities/03-concurrency/mutex.md) for the rules
and the deadlocks the compiler rejects.

```plenty
from std.sync import Mutex

class Stats:
    count: i64
    total: i64

def record(stats: &Mutex[Stats], value: i64) -> Result[(), OverflowError[i64]]:
    with stats.lock() as data:
        data.count = data.count + 1
        data.total = data.total + value
    Ok(())

def main() -> Result[(), SpawnError[()] | IoError | OverflowError[i64]]:
    stats = Mutex[Stats](Stats(0, 0))
    with spawn(record, &stats, 3)? as first, spawn(record, &stats, 4)? as second:
        first.join()?
        second.join()?
    final = stats.into_inner()
    print(final.total)?
    Ok(())
```
```output
7
```

The explicit joins handle each worker's arithmetic Result; merely leaving a
spawn scope waits for completion but does not propagate the worker's error.
An arithmetic failure unlocks the mutex on exit, retaining earlier mutations.

| Operation | Result | Effect |
|---|---|---|
| `Mutex[T](value)`, `Mutex(value)` | `Mutex[T]` | Store `value` unlocked, inline |
| `with mutex.lock() as value:` | binds `value: &mut T` | Wait for the lock, hold it for the block |
| `with mutex.lock_now()? as value:` | binds `value: &mut T`, or propagates `Err(LockError.WouldBlock)` | Take the lock only if it is free, hold it for the block |
| `with mutex.lock_when(ready, &deadline, &cancel)? as value:` | binds `value: &mut T`, or propagates `Err(LockError.TimedOut)` or `Err(LockError.Cancelled)` | Take the lock, wait until `ready(value)` holds, hold it for the block |
| `mutex.into_inner()` | `T` | Consume an owned mutex and return its value |

`T` is any type a generic class field can hold: no references, generators, or
borrowed environments. A mutex is affine, with no copy, equality, or
formatting. It is stored inline (32-bit state and sequence words beside `T`);
construction, locking, waiting, and unlocking allocate nothing. An uncontended lock and unlock are
inline atomic instructions; a contended one waits in the kernel.

`lock()` is valid only as a `with` manager, and `lock_now()` and `lock_when()`
only as propagated ones. All borrow the mutex shared, so no `mut` is needed,
and every exit from the block unlocks. `lock_now()` never waits and allocates
nothing; a failure leaves the lock to its holder. See
[locking without waiting](../facilities/03-concurrency/mutex.md#locking-without-waiting).
`lock_when()` takes a predicate over `&T`, a `std.time.Deadline`, and a
`CancellationToken`; every unlock after a change wakes its waiters, and the
compiler rejects a predicate that can wait. See
[waiting for a condition](../facilities/03-concurrency/mutex.md#waiting-for-a-condition).
There is no deadline or cancellation for waiting on the lock itself, and no
poisoning, reentrant locking, or fairness guarantee.

`enum LockError: WouldBlock | TimedOut | Cancelled` reports a lock that was not
acquired. `lock_now()` produces `WouldBlock`, and `lock_when()` produces
`TimedOut` and `Cancelled`. The variants match
[`std.fs.lock.LockError`](fs/lock.md); import one under an alias when a module
uses both.
`into_inner()` needs no lock: owning the mutex proves no other thread can hold
it.

Atomic integers and booleans are in [`std.atomic`](atomic.md). The shared
owner `Shared[T]` is a [prelude type](../facilities/01-builtins/shared.md).
Semaphores, separate condition variables, and read-write locks are not
exported; `lock_when()` is the condition wait.

## `Completions[T]`

`Completions[T]` collects the results of jobs submitted to a
`ThreadPoolExecutor`, in completion order. It is written in Plenty. The
[tutorial lesson](../../tutorial/11-concurrency/scheduler-window.md) shows a
complete scheduler.

`Completions[T](capacity: Positive[i64]) -> Result[Completions[T], AllocError]`
allocates `capacity` slots once. Each slot holds the `Future[T]` of one
accepted job until its result is handed back. Nothing else allocates; the pool
allocates each accepted job as `submit` does.

| Method | Result | Effect |
|---|---|---|
| `len()` | `i64` | Accepted jobs whose results were not handed back |
| `is_empty()` | `bool` | `len() == 0` |
| `is_full()` | `bool` | `len() == capacity()` |
| `capacity()` | `i64` | Slot count |
| `submit(&pool, job)` | `Result[Option[Result[T, FutureError]], SubmitError[F]]` | Blocking submission; when full, first waits for a finished job and returns its result |
| `next()` | `Option[Result[T, FutureError]]` | Wait for any finished job; `Nothing` when no job is outstanding |
| `next_now()` | `Option[Result[T, FutureError]]` | A finished job's result, without waiting |
| `next_before(&deadline, &cancel)` | `Result[Option[Result[T, FutureError]], WaitError]` | `next` that stops at the deadline or on cancellation |
| `next_or_recv_before(&receiver, &deadline, &cancel)` | `Result[Selected[Result[T, FutureError], M], WaitError]` | A message, or else a finished job's result |
| `cancel_queued()` | `i64` | Cancel jobs that have not started; returns how many |

`submit` and the `next` methods borrow `self` mutably; the others borrow it. `job` is any `OnceCallable[[], T]` the pool
accepts. Jobs return their results through their futures, so no worker waits
for the collector, and a blocking `submit` waits only for a worker to take a
queued job. That is why `Completions` cannot form the cycle described in
[submission and completion capacity](../facilities/03-concurrency/executors.md#submission-and-completion-capacity).
Accepted work is bounded by `capacity()`: a full collector accepts a job only
after one result is ready to hand back.

When the pool rejects a job, the `SubmitError[F]` holds the job passed in,
unchanged, and any finished result `submit` found stays in its slot for
`next`. `submit` never returns `Full`. A free slot remains free until the next
`submit`, so `is_full()` followed by `next()` makes room before an expensive or
fallible preparation, and nothing needs releasing if that preparation fails.

`next`, `next_before` and `submit` on a full collector can wake on any
outstanding job, including jobs from different pools. Finishing or cancelling
a job wakes the collector without a polling delay. Checking the slots takes
linear time in `capacity()` and allocates nothing. If several results are
ready, the first occupied ready slot wins. Completion order is approximate.

`next_before` checks for a result before cancellation and timeout.
`next_or_recv_before` checks cancellation first, then a message or
disconnection, then a result, then the deadline. A waiting message takes
priority even if jobs keep finishing. With no outstanding job it waits on
the receiver alone. While waiting on futures, both deadline methods wake at
least once per 10 ms sleep interval to recheck the separate token and, for
`next_or_recv_before`, the receiver. Scheduling and lock contention can
delay those checks.
With no outstanding job, `next` returns `Nothing` and `next_before` returns
`Ok(Nothing)` at once, as `Deque.pop` does on an empty deque; neither waits.

A cancelled job, or one dropped by `pool.cancel_pending()`, yields
`Some(Err(FutureError.Cancelled))`. Dropping a collector drops its futures; their
jobs still run, and the pool joins them at shutdown.

`Completions` does not own application state: cross-process locks, partially
prepared resources and their cleanup remain with the caller. It does not
cancel running jobs, which observe a
[`CancellationToken`](../facilities/03-concurrency/cancellation.md) when they
must stop early. Return a result instead of sending it to the scheduler
on a channel. A full collector can wait for the sender while the sender
waits for the scheduler to receive. The [result wait checks](../facilities/03-concurrency/futures.md#result-waits-and-live-receivers)
cover helpers that submit jobs and then wait for a slot. Use `next_now()`
to poll without waiting.

## First successful result

`race_ok(&pool, first, second, &stop) -> Result[T, RaceError[T, E, F, G]]`
runs two [pool jobs](../facilities/03-concurrency/executors.md) on a
borrowed executor. Each job takes no arguments and returns `Result[T, E]`.
Pass an owned closure or name a function directly, as in
`race_ok(&pool, local, remote, &stop)`. Each named function becomes a
one-shot job, so you can invoke it if submission fails. An indirect
`Callable` lacks the worker identity needed for the safety checks.
See the [two-replica example](../../tutorial/11-concurrency/scheduler-window.md#wait-for-the-first-success).

Use a fresh `CancellationToken` for `stop`. Give each job a share and pass
it to cancellable operations such as `recv_before` or
[`TcpStream.read_before`](net.md). Give I/O a deadline too. A running job
must cooperate and return. A blocking call that ignores the token can delay
the race indefinitely. Allow two free workers for concurrent progress.
Before calling, release any mutex the jobs may need, including during
cleanup. The [result wait checks](../facilities/03-concurrency/futures.md#result-waits-and-live-receivers)
also cover a caller holding a receiver that can block a job's send.

The first observed `Ok` wins. If both are ready on the same scan, the first
argument has priority. An error leaves the other job running. On success
`race_ok` signals `stop`, cancels any queued loser and collects both futures
before returning, discarding the other outcome. Only these jobs are affected
unless other work shares `stop`. A cancelled queued job cannot start, but the
queue may retain its captures until it removes the job
(see [future cancellation](../facilities/03-concurrency/futures.md)).

The call allocates two collector slots together and attempts
`submit_nowait` in argument order. Each submission needs one job cell.
Allow two free queue slots to avoid a `Full` error even if neither worker
has started. Waiting and cleanup allocate nothing.

| `RaceError[T, E, F, G]` | What the caller gets back |
|---|---|
| `Allocation(AllocError, F, G)` | Slot allocation failed. Both jobs are unstarted. |
| `First(SubmitError[F], G)` | The first submission failed. Its error owns the first job and the second was never submitted. |
| `Second(SubmitError[G], Result[T, RaceFailure[E]])` | The second submission failed. Its error owns the second job. The race signals `stop`, cancels the first job if queued and returns its outcome, even if it succeeded. |
| `Both(RaceFailure[E], RaceFailure[E])` | Neither job succeeded. Failures are in argument order. |

`RaceFailure[E]` distinguishes a job's `Job(E)` from a future's
`Future(FutureError)`. A rejected job retains its original captures,
including any share of a token the race has signalled. Cancellation is
permanent. The race leaves `stop` alone on `Allocation`, `First` and `Both`.

## Acknowledgements

- [Blood's `race_ok`](../comparisons/blood.md#concurrency-and-failure-isolation) inspired the choice to keep waiting after an early error.
- `Mutex` uses mutex 2 from Ulrich Drepper's ["Futexes Are Tricky"](https://www.akkadia.org/drepper/futex.pdf).
- Uses the Rust [`libc`](https://github.com/rust-lang/libc) crate for the target-specific Linux futex syscall number (MIT OR Apache-2.0).
