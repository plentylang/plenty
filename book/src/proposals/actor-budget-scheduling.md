# Actor budgets and retained stacks

Compiler-inserted checkpoints allow a `started` or `receive` handler to give
up the stage thread from inside an ordinary Plenty loop or nested function.
The implementation uses a guarded stack per admitted actor on x86-64 and
AArch64 GNU/Linux. The [actor reference](../design/stdlib/actor.md#actors-and-stages)
defines the public scheduling, observation and shutdown behavior.

## Checkpoint placement

A checkpoint at the outer handler entry would miss a helper that never
returns. The compiler charges function entry, including recursive calls, and
the destinations of backward edges in the lowered control-flow graph. Every
loop cycle contains at least one such edge. Applying the pass after lowering
covers inlined and specialized loops, including generator resume functions.
At a non-cold charged header with a simple branch that loops back directly
or through one other block, generated code reads the current activation's
remaining count. Function entry charges once and supplies the slot address. With no active actor the
loop skips the charge. The loop decrements a count above one in place. At one,
the runtime checks whether it can suspend. Dispatch reloads the same slot
before the frame resumes. Other charged headers call the runtime directly.
Calls that can switch stacks have ordinary call memory effects.

Each stage selects its quantum at construction, with a default of 1,024
checkpoints. Admission stores the stage setting in each activation, including
replacements. Dispatch reloads the remaining count on every start or resume. Helpers can use the same compiled
body inside and outside an actor. A checkpoint with no current activation
returns immediately. The amount of work between charges varies with the code,
so the quantum does not bound elapsed time.

## Exclusive access and suspension

Each activation owns its node, current mail, and a context with its actor's
identity. A context operation such as sending a message borrows the shared
stage only for that operation. The runtime binds this access to the current
dispatch and defers suspension until the borrow ends. Thus a suspended
handler can retain a borrow into its own node while a peer uses the stage's
mailboxes, selector and timer tables.

The stage keeps the suspended activation runnable and resumes it before
delivering further mail to that actor. Pending spawns and the actor's stop
request survive the switch. A parent builds requested children only when its
handler finishes. If a failed child needs its suspended parent's spawn hook,
the stage defers rebuilding it until that handler has finished.

The runtime switches only outside allocation and heap-to-heap copying,
foreign arenas, stage mutations and synchronous destruction. The compiler
guards native calls that can call back into Plenty, so the guard applies
through nested callbacks. A generator can resume on the owning actor's
stack. A held Plenty mutex also defers suspension until unlock. A long
protected operation can delay other actors. A blocked syscall still needs a nonblocking API or [blocking-work offload](actor-blocking-work.md).

## Runtime and cleanup

The actor and scheduler have separate stacks. Switching restores the active
heap, trap-recovery record, caller location, drop queue and last-trap status.
The trap boundary stays on the actor's stack across turns. Arguments and
results have stable storage independent of the scheduler's dispatch frame.
The scheduler uses libc contexts on the heap owner's thread.

Admission sizes the adapter from the concrete turn signature. A single
reservation holds its argument and result frame, the control record and a
1 MiB stack with inaccessible guard pages. `stack_bytes_reserved()`
accounts for that virtual storage. Heap accounting remains separate. Stack overflow is process-fatal.

Deadline expiry or cancellation leaves a suspended activation available for
another call to `Stage.run`. `Stage.shutdown` instead abandons the activation,
releases its stack and discards its heap under the existing contained-trap
cleanup rules. It skips that handler's local and node destructors. Idle node
destructors still run under containment. Shutdown releases reserved children
and deferred restarts without invoking spawn, restart or mail handlers.

## HTTP peer progress and checkpoint cost

On x86-64 GNU/Linux a loopback client issued a short GET after a handler on
another connection printed that it had begun 50 million iterations of
wrapping multiply and add. Both servers ran optimized Plenty code. Each
completed all 503 requests and reported zero traps and rejections.

| Workload | Run-to-completion baseline | Budget of 1024 |
|---|---:|---:|
| Short GET during the busy handler, elapsed | 51.3 ms | 1.0 ms |
| Same arithmetic in an actor, median of seven process runs | 57.8 ms | 218.0 ms |
| Sequential small GETs on a keep-alive connection, median of five batches of 100 | 4,322 requests/s | 3,607 requests/s |

These local measurements include OS scheduling and concurrent build activity.
The arithmetic loop highlights the cost of charging very small iterations.
The HTTP regression separately keeps one handler in an infinite loop, serves
a peer, then shuts down the stage and checks heap reclamation.

## Design evidence

The [native probe](actor-budget-scheduling/evidence.md) exercised the real
actor heap router and trap boundary on two guarded stacks before compiler
integration. It demonstrated resumed nested local borrows, allocation
routing, contained traps, and cooperative cancellation using explicit charges
and a test quantum of 17. Its timings and platform coverage do not describe
the stage scheduler.

Retaining the stack keeps actor methods and helpers in ordinary direct style,
at the cost of a per-actor virtual reservation. The earlier
[general stackful task investigation](stackful-tasks.md) considered a broader
task model. This implementation keeps each activation on its stage thread and
uses the existing actor isolation boundary. B85 tracks outstanding platform
and workload qualification in the [backlog](../backlog.md).
