# Multicore actors

**Proposed for B85.** Let one stage run independent actors simultaneously on a bounded number of OS threads. A server with one actor per connection should be able to use several CPUs while keeping per-connection heap limits, serialized handlers and contained traps. One CPU-bound actor still occupies at most one CPU. The [actor reference](../design/stdlib/actor.md) describes the public single-thread stage. [Plain whole-request HTTP](../design/stdlib/actor-http-server.md#parallel-whole-requests) now exposes an opt-in pinned worker count.

## What we can reuse

A node owns its state. Sending a message already copies into the destination heap, reports a full mailbox or insufficient destination space immediately, and returns the original on failure. Actors already have generation-tagged addresses, bounded mailboxes, fair supervision notices and an identity independent of the currently executing callback. None of these needs a new application messaging model.

Three recent changes determine the design:

- [Budget checkpoints and retained stacks](actor-budget-scheduling.md) let ordinary code yield in the middle of a nested call. A suspended handler owns live borrows, a guarded stack, its context and its recovery state. Pin the activation to its original OS thread for its whole lifetime.
- The [blocking-effect check](actor-blocking-effects.md) follows synchronous operations through helpers, callbacks and cleanup. Retain it on every worker. Running more handlers concurrently also requires checking foreign thread safety and values crossing threads.
- [Socket suspension and parked watches](../design/stdlib/actor.md#waiting-for-socket-io) support private wakes for TCP, UDP, DNS and readiness waits. Preserve the existing deadline, cancellation, watch muting and mailbox ordering on the actor's own worker.

Copies address data ownership at the message boundary. Other boundaries need explicit rules. A spawn hook **borrows the parent while allocating in the child's heap**. Stage observation currently lends a reference to an idle node. A timer, reply, watch and actor exit can all race on different CPUs. The [runtime design](multicore-actors/runtime.md) specifies how these operations take effect.

The [two implementation spikes](multicore-actors/evidence.md) narrow the first prototype. A failed send must revalidate the destination even when its copy reports an allocation error. For HTTP, try transferring the provisional child heap once at the existing spawn-hook boundary: an ordinary worker accepted ownership of both an accepted socket and, in a separate probe, an initialized server TLS session. The [actor-specific TCP regression](multicore-actors/evidence.md#accepted-tcp-streams-on-pinned-workers) now verifies retirement on the destination worker. The [actor-owned TLS regression](multicore-actors/evidence.md#actor-owned-tls-child-handoff) also exercises this boundary across certificate rotation and parent retirement.

## Public interface and compatibility

Add an opt-in constructor and a distinct owning type in `std.actor`. Proposed spelling:

```text
parallel_stage[N, M, E](
    capacity: NonNegative[i64], mailbox: NonNegative[i64], events: Positive[i64],
    workers: Positive[i64], checkpoint_budget: Positive[i64] = default_checkpoint_budget
) -> Result[ParallelStage[N, M, E], ParallelStageError]
```

`workers` counts dedicated scheduler threads capable of running handlers. The calling thread controls the stage. To request one worker per available CPU, pass the result of [`std.system.available_parallelism()`](../design/stdlib/system.md) and handle its error at the call site. The count is fixed for the stage lifetime. It is an estimate on a quota-limited host. Choosing fewer workers than available CPUs is valid. Preserve the existing constructors, errors, single-thread ordering, and cost for existing programs. A parallel stage with one worker is useful for compatibility tests and still enforces the parallel eligibility rules.

- `capacity` bounds actors across the stage, `mailbox` bounds entries per actor, and `events` bounds the readiness batch **per worker**. Keep the existing slot ceiling and heap limits. Cap workers at 1,024 (the process heap-slot ceiling), require 1–64 events per worker, and check products before allocating. Report invalid configuration via `ParallelStageError.InvalidLimits`, allocation via `Allocation(AllocError)`, selector setup via `Wait(WaitError)`, unsupported targets via `Unsupported`, and worker startup via `WorkerStart(code: i64)` carrying the native error. Start all requested workers or unwind and join those already created. No silent reduction.
- Keep the existing `started`, `receive`, `spawn`, `Context[M, E]`, `Address`, mail, timer, request and exit interfaces. The stage handle is exclusive to its controlling thread. Addresses remain stage-local and usable on every worker within their stage. Giving workers independent stage namespaces would break parent/child communication.
- Expose `start`, `send`, `stop_actor`, `run(&deadline, &cancel)`, `add_timers`, counter operations, `live`, `stats`, `heap_used` and idempotent `shutdown`. Match their stage semantics with one ownership improvement: parallel `start(node, limit)` returns `Result[Address, ParallelStartError[N]]`; pre-admission failure returns `Rejected(node, StartError)`. On admission, transfer the node once to its worker and run the first turn of `started` there before returning the address, even if the actor yields, parks or terminates on that turn. Only that root gets a turn during `start`. As today, resources the root already owned before admission lie outside its heap; put trap-sensitive construction inside `started`.
- Provide observations only once all workers have paused. Stage counters and heap usage cover common server observations. Omit the borrowed `Stage.node` accessor on the parallel type: pausing prevents concurrent mutation but does not make an arbitrary node safe to inspect or drop on the controller thread. Applications can request an owned observation as a message. The serial stage keeps its existing borrow.
- Parallel workers run only during `run` and explicit lifecycle operations. On deadline, cancellation or selector failure, `run` wakes every worker, waits for all active turns to reach a safe suspension or return, then gives the controller exclusive access again. A later `run` resumes outstanding work. A deadline requests this pause; an uninterruptible native section can delay the return as it can today. A natural successful return requires no live actors or pending admissions.

## Placement and thread eligibility

Assign roots and newly admitted children to a worker with the fewest live and reserved actors, breaking ties round-robin. Count reservations immediately, so a burst of connections from one listener spreads across workers. Keep each actor on its assigned worker, including I/O resume, trap cleanup and restarts. A turn never overlaps another turn on the same actor. Dispatch remains fair within each worker; there is no ordering between independent handlers on different workers. A single central acceptor or a hot actor can remain a bottleneck.

Compile the parallel instantiation as a distinct callback entry context. Preserve the existing node, cross-heap copy, blocking and spawn-hook checks. Also check reachable calls, indirect candidates, destructors and trusted externs for execution on concurrent threads. Use the existing [worker and foreign type rules](../design/facilities/04-interop/trusted-declarations.md#worker-threads) for moved input and concurrently callable code. Merely marking a foreign call nonblocking does not certify thread safety. Internal stage operations need narrowly reviewed worker-safe implementations. Diagnostics should name the method, field or call path and the boundary it crosses.

A root or constructed child node crosses threads once before its first handler. Require its stored type to be movable at that point. A fresh heap can contain such a value without making every resource allocated during a later turn movable. Create thread-affine resources on the home worker and keep them local; if their type is stored in the transferred node and the compiler cannot prove a safe handoff, reject that instantiation. An owner-worker factory taking movable construction data is a possible extension for those nodes. Never infer movability for a file wrapper, TLS engine or user handle solely from the absence of a language reference. For `M` and `E`, initially admit recursively checked, independently copyable data with worker-safe copy and cleanup (including duplicated text and owned bytes). Reject shared identity, borrowed pointers and unverified custom providers or hooks at the parallel constructor, with a field path. This tighter initial type set affects only parallel stages.

## Design choices

Fixed placement protects saved machine contexts, thread-local runtime state and borrowed stack locals. Stealing running or suspended actors would require a separate portability and ownership proof. Distributing only roots while always keeping children with their parent would leave an entire HTTP listener tree on one CPU. Independent server processes remain a useful comparison, but cannot provide one stage's synchronous send, request and supervision semantics. A global lock held throughout each handler would preserve exclusivity while defeating CPU parallelism.

Keep the scheduler policy, lifecycle and mail protocols in Plenty wherever the language can express the ownership. Use private native operations for OS threads, guarded stack switching, allocator routing, synchronized publication and selector wakeups where the existing one-thread primitives cannot represent the invariants. [Qualification and rollout](multicore-actors/qualification.md) defines the evidence needed before exposing the API or enabling it for HTTP.
