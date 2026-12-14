# `std.actor.blocking`

An actor submits bounded work to an explicitly owned pool and receives
`Mail.Blocking(JobId)` on its own stage when the result is available. The stage
can deliver other messages while a worker is inside a blocking file read.
Serial stages and pinned stages on GNU/Linux use the same API.

## Creating and attaching a pool

`open_pool(&Limits(max_workers, max_jobs, max_input_bytes, max_output_bytes,
max_worker_bytes))` returns `Result[Pool, BlockingError]`. All sizes are
`i64`. Workers, jobs and worker bytes must be positive. Input and output
limits can be zero. A typed worker error needs eight output bytes.
Opening the pool starts `max_workers` job threads and one deadline monitor.
Invalid limits return `BlockingError.InvalidLimits`. On targets without the
native pool, opening it returns `BlockingError.Unsupported`.
The registry counts queued, running, completed and abandoned-running jobs.
A running job retains its slot until it physically exits.

Create and own the pool outside the actors. `stage.attach_blocking(&pool)`
returns a copyable `PoolKey`; put that key in the actors that need it.
A pool can attach to one stage at a time. Each stage may attach several
pools. Stage shutdown detaches them and cancels outstanding jobs.
A stage can attach a pool again after shutdown. The new attachment gets a
different key.

On a pinned stage, a worker checks for new completions with an atomic load
at each checkpoint. It can take cached local work and refill its ready queue
without inspecting idle pools. A new completion wakes the owning worker
and prompts it to inspect the attached pools. A full batch keeps that scan
pending for a later checkpoint so another runnable actor can take its turn.

## Native pools

Use `open_native_pool(&NativeLimits(max_workers, max_jobs, max_input_bytes,
max_output_bytes)) -> Result[Pool, BlockingError]` for trusted work that needs
ordinary worker-thread operations such as `std.process.Command.spawn()`.
Each pool owns its threads and job registry. The four limits follow the same
validation rules as their budgeted counterparts. A native job uses the normal allocator
and its working allocations share the host process's memory.

Submit with `ctx.submit_native_blocking(key, worker, bytes, &deadline)`. The
capture-free worker takes `(Bytes, &NativeContext) -> Result[Bytes, E]`,
where `E` is a fieldless enum. `NativeContext.deadline` is the supplied
deadline and `NativeContext.cancel` is the job's cancellation token. Native
workers follow the ordinary worker-thread checks. Job input is owned by the
worker and results cross back as bytes or a fieldless enum.

Both submission methods return `Result[Job[E], BlockingSubmitError]`. A key
for the other kind of pool returns the original input with
`reason = BlockingError.InvalidJob`. Native jobs use
the same completion, admission, transfer, and cancellation rules as budgeted
jobs.

## Submitting and receiving

A budgeted worker must be a named function with the signature
`(Bytes, &Deadline, &CancellationToken) -> Result[Bytes, E]`.
The compiler checks the concrete worker, its calls and destructors.
The initial transfer format supports fieldless error enums. Blocking
whole-file `read_text` is supported. A worker can check its cancellation
token and deadline. Admission and queue waiting count against that deadline.

`ctx.submit_blocking(key, worker, bytes, &deadline)` returns
`Result[Job[E], BlockingSubmitError]`. An error includes the original
`input` and a typed `reason`. Admission copies the input before publishing
the independent job. `BlockingError.Capacity` lets the application apply
backpressure immediately. Dropping an accepted job handle abandons its
result and requests cancellation.

When `Mail.Blocking(id)` arrives, compare the ID to `job.id()` and call
`ctx.take_blocking(&mut job)`. The result is
`Result[Option[Result[Bytes, E]], BlockingError]`. `Ok(Nothing)` means
pending. A completed result is consumed once. The stage copies success bytes
back into that actor’s heap; a transfer allocation failure reclaims the
independent result. The outer error reports infrastructure conditions such as
a timeout, invalid/stale job, or allocation failure. The inner error preserves
the worker’s concrete enum variant. Explicit abandonment uses
`ctx.abandon_blocking(&mut job)`.

Actor retirement and supervision cancel the old incarnation’s outstanding
jobs, including when a trap skips node destructors. Completion notifications
use registry storage reserved at admission. An actor can receive them even
with no mailbox slots or user timers.

## HTTP event handlers

Use `serve_events_with_pool` or `serve_tls_events_with_pool` from
`std.actor.http.server`. For pinned workers use
`serve_events_parallel_with_pool` or `serve_tls_events_parallel_with_pool`.
These take the same arguments as their ordinary event-server counterparts
and a final `&Pool`. The handler factory receives a `PoolKey`. Submit from
the event callback, retain the job and its request correlation ID, then
respond on `Event.Actor(Mail.Blocking(id))`. Abandon pending jobs when the
request ends or the client disconnects. Explicit retry of a side-effecting
operation requires an application-level policy.

## Closing and failure boundaries

`pool.close(CloseMode.Drain)` stops accepting jobs. `CloseMode.Cancel` also
signals pending and running jobs. After closure use
`pool.wait(&deadline, &cancel)` to bound the controller’s wait. Dropping the
owning pool joins its OS threads. A worker executing an uncooperative foreign
call can outlive its deadline and delay that join.

In a budgeted pool, each job pays for cumulative Plenty allocation requests, including reallocations. A budget refusal produces outer `BlockingError.Allocation(AllocError.OutOfMemory)` even if the worker handles the refused allocation and returns normally. Native
thread stacks and foreign-library allocations lie outside it. A worker trap,
stack overflow or native crash can terminate the process. Use a separate
process for work that requires crash containment. See the [native pool
contract](../../proposals/actor-blocking-work/runtime.md#native-pool) for
resource accounting and supported targets.

The [numeric HTTP GET adapter](http-client.md#numeric-get-for-blocking-workers)
accepts the worker deadline and token, with a fieldless error type and bounded
response framing. Each submitted fetch has its own worker allocation budget.
