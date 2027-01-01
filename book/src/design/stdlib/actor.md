# `std.actor`

Supervised actors on a serial stage or a [parallel stage](#parallel-stages) with a fixed number of workers. Every actor owns a heap: its handlers
allocate there, and a trap in a handler discards that heap, closes the files
the actor opened, and tells the actor's parent. The rest of the program keeps
running. Messages are copied into the receiver's heap, mailboxes are bounded
and allocated when the actor starts, and a send that cannot be delivered
returns the message.

Attach a [blocking pool](actor-blocking.md) to run work outside the stage.
Choose a budgeted pool for audited operations or a [native pool](actor-blocking.md#native-pools)
for trusted work such as launching a subprocess.

Implemented targets: x86-64 and AArch64 GNU/Linux. Elsewhere `supported()` is
`False` and starting an actor returns `StartError.Unsupported`. The ARM heap
and AAPCS64 recovery path are part of [ARM qualification](../../development/linux-aarch64.md);
native hardware validation remains a release gate.

A boss starts two workers. One answers; the other has a bug and traps. The boss
receives the answer and both exits:

```plenty
from std.actor import Address, Context, Exit, Mail, StageCounter, heap_bytes_used, heaps_live, StageError, stage
from std.ready import WaitError
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

type Fault = AllocError | OverflowError[i64]

@copy
pub enum Job:
    Square(i64)
    Answer(i64)

pub class Boss:
    pub me: Option[Address]
    pub ended: i64
    pub correct: StageCounter

pub class Worker:
    pub boss: Address

pub enum Node:
    Leading(Boss)
    Working(Worker)

    pub def started(self: &mut Node, context: &mut Context[Job, Fault]) -> Result[(), Fault]:
        match self:
            case Node.Leading(boss):
                boss.me = Some(context.address())
                good = context.spawn(1, 65536).unwrap()
                bad = context.spawn(2, 65536).unwrap()
                context.send(good, Job.Square(7)).unwrap()
                context.send(bad, Job.Square(-1)).unwrap()
            case Node.Working(_):
                pass
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[Job, Fault], context: &mut Context[Job, Fault]) -> Result[(), Fault]:
        match self:
            case Node.Leading(boss):
                match mail:
                    case Mail.Message(Job.Answer(value)):
                        if value == 49:
                            context.increment(boss.correct)
                    case Mail.Down(_, _, Exit.Stopped):
                        boss.ended += 1
                    case Mail.Down(_, _, Exit.Trapped(_)):
                        boss.ended += 1
                    case _:
                        pass
                if boss.ended == 2:
                    context.stop()
            case Node.Working(worker):
                match mail:
                    case Mail.Message(Job.Square(value)):
                        if value < 0:
                            # A bug: unwrapping Nothing traps.
                            missing: Option[i64] = Nothing
                            missing.unwrap()
                        context.send(worker.boss, Job.Answer(value * value)).unwrap()
                        context.stop()
                    case _:
                        pass
        Ok(())

    # Runs with the new child's heap current; see "The spawn hook".
    pub def spawn(self, tag: i64, child: Address, context: &mut Context[Job, Fault]) -> Result[Option[Node], Fault]:
        match self:
            case Node.Leading(boss):
                Ok(Some(Node.Working(Worker(boss.me.unwrap()))))
            case Node.Working(_):
                Ok(Nothing)

def main() -> Result[(), AllocError | IoError | StageError | WaitError]:
    mut actors = stage[Node, Job, Fault](8, 4, 4)?
    correct = actors.add_counter()?
    root = Node.Leading(Boss(Nothing, 0, correct))
    actors.start(root, 65536).unwrap()
    actors.run(&deadline_after(&monotonic_now(), &seconds(5)).unwrap(), &CancellationToken()?)?
    stats = actors.stats()
    print("correct answers", actors.counter_value(correct).unwrap())?
    print(stats.started, stats.stopped, stats.trapped, heaps_live(), heap_bytes_used())?
    Ok(())
```
```output
correct answers 1
3 2 1 0 0
```

The trap also prints its usual message to standard error, followed by
`note: contained in an actor; its heap is discarded`.

For TCP servers and clients, [`std.actor.net`](actor-net.md) provides a
listener with one actor per connection, bounded connection buffers, deadlines,
and nonblocking connect and lookup. The repository's
`examples/actor_echo.plenty` is an echo server built on it; a connection whose
first byte is `X` traps, and only that connection closes.

## Blocking effects

The compiler rejects an actor callback that can block the stage thread. The
check follows the calls the handler makes through application and dependency
code, including specialized helpers, callbacks and synchronous cleanup. A
diagnostic gives the call path to the blocking operation. A helper used only
by synchronous callers can still perform blocking I/O.

For an indirect call whose target is unknown, the checker considers the
functions whose addresses are taken with the same signature in the program.
The diagnostic labels a candidate from this set as a `possible target`.
This can include a function selected only by an unrelated caller.

The checker also considers cleanup of owned arguments, locals and temporary
values. A helper that moves an owner intact into its result can therefore
be rejected if the owner's destructor waits. Borrowing an owner or
forwarding a reference leaves the referent alive.

File I/O, printing, sleep, contended lock acquisition and waiting on a
user-owned selector can stall every actor on the stage. Use stage counters
for metrics and write them after `run` returns. Socket operations can
[wait for readiness inside the handler](#waiting-for-socket-io).

In a [trusted foreign declaration](../facilities/04-interop/trusted-declarations.md#actor-callbacks),
`@may_block` declares a possible wait in native code. An unmarked extern
contributes no blocking effect. The binding author is responsible for any
waits inside it, including in its cleanup and native callbacks.

## Waiting for socket I/O

On x86-64 and AArch64 GNU/Linux, a `started` or `receive` handler can use the
same socket helper as an ordinary caller. For example, `std.io.read_exact`
over a `TcpStream` can park in the middle of a partially received field.
The stage runs other actors and later resumes that call with its buffer and
offset intact. A plain TCP read or write waits without a deadline. Use
`read_before` or `write_all_before` to bound the operation. See the runnable
[shared socket helper](../../tutorial/11-concurrency/actor-socket-helpers.md).

TCP accept and connect, UDP send and receive, name resolution and
[`std.ready.wait`](ready.md#functions) also support this kind of wait.
Readiness, a deadline or cancellation can wake a parked call. A stale
readiness report causes a socket operation to retry against its original
deadline. The wake goes directly to the parked handler, even with a full
mailbox. Mail, including timers and `Stop`, waits for the handler to finish.
If the actor needs to process other mail while I/O is pending, use
`Context.watch` with `read_now`, `write_now` or `accept_now`, or let
[actor connections](actor-net.md#reading) manage the readiness messages.
A writable watch can stay registered while the handler waits for a read.
The stage collects a batch of readiness for the parked actor, queues what
fits, and lets the stage sleep. The private wake enables that actor’s watches
again. Queued mail keeps its place, and handles that are still ready can
produce another `Mail.Ready` as mailbox space becomes available.

Spawn hooks, destructors and calls made while holding a mutex or running a
protected native callback cannot suspend. A socket operation that would
need to park in one of these contexts returns `StreamError.Io(IoError.Unsupported)`,
wrapped in the operation's usual error type. An immediate operation such as
`accept_now` reports `WouldBlock` when the socket has no work.

## Actors and stages

A serial stage runs one actor at a time. On x86-64 and AArch64 GNU/Linux, a
`started` or `receive` handler can yield inside an ordinary Plenty loop or
nested call. The compiler inserts checkpoints at function entries and loop
cycles. Each stage has a positive checkpoint budget, set at construction and
fixed for its lifetime. Each new or resumed turn gets the full budget. The default
is 1,024. A smaller budget gives runnable peers earlier turns; a larger budget
reduces trips to the scheduler. When the budget runs out, the
scheduler gives the other runnable actors a turn. Stack locals, the current
message and the actor's identity survive until the handler resumes. New mail,
including `Mail.Stop`, waits for the current handler to finish.

`Stage.start` runs the first turn of the root's `started` handler before it
returns. Between calls to `run`, use `Stage.node(address)` to read an idle
node's counters or copy an owned snapshot. A node type that holds `str` has no
such view, because [its text ends with the actor's heap](#text-in-a-node);
report its state in a message or with a counter. `Stage.node` returns
`Nothing` while a handler is suspended, while a node awaits construction, or
after the address stops identifying a live actor. `Stage.heap_used(address)` still returns `Some` for
a suspended actor. End a node borrow before running or mutating the stage.

`Stage.run` checks its deadline and cancellation between rounds. A timeout or
cancellation can return control while a handler is inside a loop or waiting
for a socket. A later `run` continues scheduling it, including any outstanding
socket wait and its original deadline. A checkpoint counts work approximately.
The compiler suppresses suspension while native code could call back
into Plenty with borrowed state or locks held. A short list of runtime
operations, including byte searches and clock reads, cannot call back
and need no entry or exit guard. This leaves function and loop charges
unchanged. Foreign calls and potential allocator callbacks retain their
guards. Unreported waits inside foreign calls, callbacks invoked from protected native operations, synchronous
destructors and spawn hooks can still delay all actors and deadline checks.

`Stage.shutdown()` releases queued mail, timers, tracked handles, pending
spawns and restarts. It runs idle node destructors under containment. For a
suspended handler it abandons the activation and discards its stack and heap
under the [contained-trap cleanup rules](#traps), skipping the node and local
destructors. Shutdown needs no mailbox or timer capacity and runs no `Stop`,
`Down` or restart callbacks. Repeated shutdown is safe. Starting actors again
preserves the stage's statistics and gives the new actors fresh addresses.
Dropping a stage calls `shutdown` automatically. Drain application work before
this final cleanup when graceful completion matters.

A `Stage[N, M, E]` runs actors of one node type `N`, message type `M` and error
type `E`. `N` is a public class or enum with three public methods:

| Method | Called |
|---|---|
| `started(self: &mut N, context: &mut Context[M, E]) -> Result[(), E]` | Once, before any mail |
| `receive(self: &mut N, mail: Mail[M, E], context: &mut Context[M, E]) -> Result[(), E]` | For each delivered mail |
| `spawn(self, tag: i64, child: Address, context: &mut Context[M, E]) -> Result[Option[N], E]` | On the parent, after a handler that called `Context.spawn` returns; builds the child with the child's heap current. `Nothing` stops the child at once. See [the spawn hook](#the-spawn-hook) |

`M` and `E` must be copyable with `copy`; delivery copies them into another
heap. Use an enum node type to run several kinds of actor on one stage, as in
the example.

### The spawn hook

The `spawn` hook runs the parent's code while the child's heap is current, so
everything it allocates belongs to the child. Two rules keep the parent's heap
and the child's apart:

- The hook takes `self` as a shared borrow. It cannot store a value in the
  parent's node, so nothing it allocates outlives the child's heap there, and
  it cannot move a value out of the parent's node into the child.
- The node type holds only values that a shared borrow neither aliases nor
  changes: numbers, `bool`, `str`, `bytes`, `Bytes`, files and sockets,
  functions, [`std.tls`](tls.md) configurations and sessions,
  and lists, dicts, sets, boxes, classes and enums of these. `Mutex.lock`,
  for example, gives `&mut` through a shared borrow. The compiler rejects a
  node holding `Shared`, a lock, an atomic, a channel, a closure or a task,
  and names the type, its field and the class that declares it:

```text
error: an actor node cannot hold `Shared[i64]` (field `hits` of `Cache`): its `spawn` hook reads the node while the child's heap is current, and this value could be shared or changed through that borrow; store plain values, `str` or `Bytes`, and keep shared state in one actor that others reach by message
```

The hook runs synchronously. A supervised child that needs rebuilding while
its parent is suspended waits for the parent's handler to finish.

The hook builds the child's node from copies of what it reads, and creates
values the child owns, such as an accepted socket, inside the hook. A hook
declared `self: &mut N` is rejected with `cannot borrow shared reference as
mutable` in the standard library's `run_spawn`.

#### Text in a node

A hook passes on text by naming it, as in
`Ok(Some(Node(self.name, self.region)))`. When the hook returns, the stage
copies the text that the child shares with its parent into the child's heap,
so the child can outlive the parent. The text of a node given to `Stage.start`
is copied in the same way before `started` runs.

- Each copy counts toward the child's heap limit. Literals and text of at most
  7 bytes need no copy.
- If the heap has no room, the exit is `Trapped(TrapKind.Memory)`: of the
  child after `spawn_isolated`, of the parent after `spawn`, and of the root
  itself after `Stage.start`.

In the hook, `Context.spawn` and `Context.spawn_isolated` return
`StartError.Capacity`, and `Context.stop` has no effect. `Context.address`
returns the child's address there, so a parent that gives its children its own
address stores it first. With ordinary `spawn`,
an error or trap in the hook ends the parent: the hook is the parent's code.
An error is copied to the parent's heap before the child's heap is discarded.

Use `Context.spawn_isolated(tag, heap_limit)` when construction itself belongs
to the child's failure boundary, such as admitting a network connection. A
hook error or trap ends only the attempted child and delivers
`Down(child, tag, Exit.Failed(error))` or `Exit.Trapped(kind)` to its parent.
Returning `Nothing` delivers `Exit.Stopped`. The notification does not require
room in the parent's mailbox. A failed setup releases the child's heap,
tracked handles and timers before another attempt can reuse its slot.
`Stats.started` includes these admitted attempts, even if they never reach
their `started` method.

Child exits follow the mail already queued for the parent when the child
stopped, including the child's final messages. Newer mail cannot postpone
`Down` indefinitely: an acceptor can recover retired connection slots even
while new readiness keeps arriving.

Isolation also applies when the stage rebuilds an isolated child under a
restart policy. A replacement hook that fails or traps ends the child and
notifies its parent immediately; it is not retried recursively. A replacement
hook returning `Nothing` reports `Stopped`. Ordinary child handler failures
continue to follow the configured restart policy.

| Export | Contract |
|---|---|
| `stage[N, M, E](capacity, mailbox, events)` | `Result[Stage[N, M, E], StageError]`: at most `capacity` live actors, `mailbox` messages per actor, `events` ready handles per wait. Allocates every slot table now. Uses `default_checkpoint_budget` (1,024). |
| `stage_with_budget[N, M, E](capacity, mailbox, events, checkpoint_budget)` | Constructs the same stage with a `Positive[i64]` checkpoint budget for roots, children and replacements. |
| `Stage.start(node, limit: Positive[i64])` | `Result[Address, StartError]`: a root actor with a heap of `limit` bytes. Allocates its mailbox now |
| `Stage.send(to, message)` | `Result[(), Undelivered[M]]` |
| `Stage.stop_actor(to)` | `bool`: queues `Mail.Stop`; `False` when the actor has stopped or its mailbox is full |
| `Stage.kill(to)` | `bool`: ends the actor now without asking it; `False` when it has already stopped. See [Killing an actor](#killing-an-actor) |
| `Stage.run(&deadline, &cancel)` | `Result[(), WaitError]`: delivers mail and readiness until no actor is live; fails when the deadline passes or `cancel` is cancelled first |
| `Stage.live()` | Live actors |
| `Stage.stats()` | `Stats` |
| `Stage.heap_used(actor)` | `Option[i64]`: bytes in the actor's heap, `Nothing` once it has stopped |
| `Stage.add_timers(count)` | `Result[(), AllocError]`: allocates `count` more records for timers and pending requests; a stage starts with none |
| `Context.address()` | The running actor's `Address` |
| `Stage.attach_blocking(&pool)`, `ParallelStage.attach_blocking(&pool)` | Attaches the pool and returns its stage-scoped key. See [blocking pools](actor-blocking.md). |
| `Context.submit_blocking(key, worker, bytes, &deadline)` | Submits a budgeted job and returns a typed handle. A refusal returns the original input. |
| `Context.submit_native_blocking(key, worker, bytes, &deadline)` | Submits a [native job](actor-blocking.md#native-pools) with the same handle and input ownership rules. |
| `Context.take_blocking(&mut job)`, `Context.abandon_blocking(&mut job)` | Takes the result if ready or abandons a job owned by this actor. |
| `Context.send(to, message)` | `Result[(), Undelivered[M]]` |
| `Context.stop()` | Stops the running actor after this handler returns |
| `Context.stop_actor(to)` | As `Stage.stop_actor` |
| `Context.kill(to)` | As `Stage.kill`, once the running handler returns or is suspended. An actor that names itself stops as with `Context.stop` |
| `Context.spawn(tag, limit: Positive[i64])` | `Result[Address, StartError]`: reserves a child slot, heap and mailbox now; the parent's `spawn` hook builds the child after the handler returns |
| `Stage.add_counter(initial=0u64)` | Returns `Result[StageCounter, AllocError]`. The stage owns the counter until the stage is dropped. |
| `Context.increment(counter)` | Increments the counter up to `u64.MAX`. Returns `False` for a counter from another stage. |
| `Stage.counter_value(counter)` | Returns `Option[u64]`. A published count is readable between runs, including when its writer is suspended or after shutdown. A counter from another stage returns `Nothing`. |
| `Context.restart(child, limit, &window)` | `bool`: restarts the child when it fails or traps, at most `limit` times per `window`; see [Restart](#restart) |
| `Context.resize_mailbox(child, capacity: Positive[i64])` | `Result[(), StartError]`: gives a child of the running actor another mailbox size; see [Mailbox size](#mailbox-size) |
| `Context.after(&delay, tag)`, `every(&period, tag)` | `Result[Timer, TimerError]`: delivers `Mail.Timer` once after `delay`, or every `period` |
| `Context.cancel(timer)` | `bool`: no `Mail.Timer` for it follows; `False` when it has already ended |
| `Context.request(to, message, &timeout)` | `Result[Request, RequestError[M]]`: queues `Mail.Request`; exactly one `Mail.Reply` follows |
| `Context.reply(request, message)` | `Result[(), Undelivered[M]]`: answers a request this actor received |
| `Context.heap_used()` | Bytes in the running actor's heap |
| `Context.watch(&handle, interest)` | `Result[Watch, WaitError]`: delivers the handle's readiness as `Mail.Ready(watch, readiness)`; see [Watching handles](#watching-handles) |
| `Context.unwatch(&handle)` | `Result[(), WaitError]`: stops delivering it |
| `supported()` | Whether this target has actor heaps |
| `heaps_live()`, `heap_bytes_used()`, `heap_bytes_committed()` | Process totals over all actor heaps, for [any thread](#reading-the-totals) |
| `stack_bytes_reserved()` | Process-wide virtual bytes reserved for actor stacks, guard pages, control records and callback storage, for any thread |
| `max_heap_limit` | 64 MiB, the largest heap limit; `Stage.start`, `Context.spawn` and `Context.spawn_isolated` trap above it |
| `max_spawns` | 16 spawn requests per handler |
| `max_capacity` | 1,048,576, the largest stage `capacity`; `stage` returns `StageError.Allocation(CapacityOverflow)` for a negative capacity or one above it |

| Type | Values |
|---|---|
| `Address` | A slot and a generation. A stopped actor's address is never reused; `key()` returns it as `u64` |
| `Mail[M, E]` | `Message(M)`, `Ready(Watch, Readiness)`, `Down(Address, i64, Exit[E])` (the child, its spawn tag, its exit), `Stop`, `Timer(Timer)`, `Request(Request, M)`, `Reply(Request, Reply[M])`, `Blocking(JobId)` |
| `Timer` | `tag()`, and `key()` as `u64` |
| `Watch` | `key()` as `u64`, to tell watched handles apart; copyable |
| `Request` | `key()` as `u64`, to match a reply to its request |
| `Reply[M]` | `Answer(M)`, `TimedOut`, `Gone` (the receiver stopped or restarted first) |
| `TimerError` | `Capacity` (every timer record is in use), `Range` (a zero period, or a time out of range) |
| `RequestError[M]` | `Full(M)`, `Gone(M)` as for `Undelivered`; `Capacity(M)`: no free timer record |
| `Exit[E]` | `Stopped`, `Failed(E)`, `Trapped(TrapKind)` |
| `TrapKind` | `Memory`, `Index`, `Arithmetic`, `Unwrap`, `Other`; see [Traps](#traps) |
| `Undelivered[M]` | `Full(M)`: the mailbox is full or the receiver's heap cannot hold the copy. `Gone(M)`: the receiver has stopped |
| `StageError` | `Allocation(AllocError)` (slot tables, or a capacity that is negative or over `max_capacity`: `CapacityOverflow`), `Wait(WaitError)` (the readiness selector) |
| `StartError` | `Unsupported`, `Capacity` (no free slot, or `max_spawns` reached), `Heaps` (1024 heaps live or a heap or stack reservation failed), `Mailbox` (its allocation failed) |
| `Stats` | `started`, `stopped`, `failed`, `trapped`, `restarted`, `delivered`, `full` (refused sends, and readiness deferred by a full mailbox), `gone` (sends and readiness for stopped actors), `lost` (`Down` for a parent that had stopped) |

### Delivery

Each round visits the actors that were runnable when the round began. A visit
resumes a suspended handler, starts a new actor, or delivers one item of mail.
A handler that has exhausted its checkpoint budget stays runnable even with
an empty mailbox. A handler parked on I/O becomes runnable when its wait
wakes. After each round the stage polls its selector while runnable work remains. Readiness is level-triggered: an actor has at most one
`Mail.Ready` queued per handle, and readiness that finds a full mailbox is
reported again on a later wait. Due timers and ended requests wait outside the mailbox and
alternate with mailbox deliveries, so they never need mailbox room and neither
kind delays the other indefinitely.

`Stop` stops the actor after its handler returns. An `Err(error)` from any
handler stops the actor and gives its parent `Exit.Failed(error)`, copied into
the parent's heap; if that copy does not fit, the parent sees
`Exit.Trapped(TrapKind.Memory)`.
Destructors run for a stopped or failed actor's node.

### Mailbox size

A child starts with the stage's `mailbox` size. `Context.resize_mailbox(child,
capacity)` replaces its mailbox while it is empty. Call it in the handler that
spawned the child, before sending: after that, mail can arrive at any time.

| Result | Reason |
|---|---|
| `Ok(())` | The mailbox now holds `capacity` messages. The size survives [restarts](#restart). A later child in the same slot starts with the stage's size again |
| `Err(StartError.Capacity)` | `child` has queued mail, has stopped, or is not a child of the running actor. Queued messages stay where they are |
| `Err(StartError.Mailbox)` | The new mailbox could not be allocated. The child keeps the one it had |

The storage comes from the system allocator, not the child's heap limit.

### Supervision

Every actor started by `Context.spawn` has a parent; the parent receives
`Mail.Down(child, tag, exit)` after the child's last message, so a reply always
arrives before the `Down` that follows it. `tag` is the one the child was
spawned with, so a parent can tell kinds of children apart without recording
their addresses. `Down` never needs mailbox room and
is never refused: the child's slot holds the exit until the parent receives
it, so a stopped child occupies one unit of `capacity` until then. When the
parent has already stopped, the exit is dropped and counted in `Stats.lost`. A
stopping actor's undelivered mail is dropped, and so are its children's
pending exits.

A parent can also call `Context.spawn` again on `Down`, or ask the stage to
restart the child.

### Watching handles

`Context.watch(&handle, interest)` delivers a handle's readiness to the running
actor as `Mail.Ready(watch, readiness)`. It takes any
[`std.ready.Watchable`](ready.md#selectors) handle: `std.net`'s `TcpStream`,
`TcpListener`, `UdpSocket`, `Connecting` and `Lookup`. The returned `Watch` is
the one the mail carries, so an actor watching several handles compares
`watch.key()` to find which is ready. Watching a watched handle again changes
its interest and returns the same `Watch`. `Context.unwatch(&handle)` stops
delivery, and so does closing the handle.

On retained-stack targets, the first watch for an actor opens one kernel
selector. All its watches share that descriptor until it stops or restarts.
Registration uses the existing stage event buffer and allocates no Plenty heap
memory. The key includes the handle's descriptor number and the
actor's slot. A closed handle's number can be reused by a later
handle, which then has the same key; readiness already queued for the closed
one can reach the new one, and its nonblocking calls return `WouldBlock`.

## Parallel stages

`parallel_stage[N, M, E](capacity, mailbox, events, workers, checkpoint_budget = default_checkpoint_budget)` creates a `ParallelStage[N, M, E]`. Each worker is a dedicated OS thread with its own scheduler. New actors go to a least-loaded worker and stay there through checkpoints, socket waits and restarts. Two actors can run at the same time. One actor processes one callback at a time. Ordering between actors on different workers depends on scheduling.

After a socket readiness batch, a pinned worker can dispatch up to eight
already-queued turns before polling its selector again. Workers still check
published work and expired deadlines between turns and poll before going idle.

Capacity and mailbox size accept nonnegative counts. Capacity bounds all live and reserved actors together and cannot exceed 1,048,576. The mailbox count applies to each actor. The readiness batch is 1–64 events per worker, workers is 1–1,024, and the checkpoint budget is positive. Pass [`std.system.available_parallelism()`](system.md) to choose a count based on the process’s CPU allowance. Each worker uses a thread, selector and wake descriptor even with no actors.

The constructor returns `ParallelStageError.InvalidLimits` for counts above the supported ceilings, `Allocation(AllocError)` for allocation failure, `Wait(WaitError)` for selector setup failure, `WorkerStart(code)` for a native worker startup failure, or `Unsupported` on an unsupported runtime. A failed constructor cleans up workers already started.

| Controller operation | Result and ownership |
| --- | --- |
| `start(node, heap_limit)` | Returns an `Address` after running the new root’s first slice on its worker. `ParallelStartError.Rejected(node, cause)` returns the unstarted node with its `StartError`. `Unavailable(Some(node))` returns the node when it could not be handed to the worker. `Unavailable(Nothing)` means the worker took ownership and its acknowledgement was lost. |
| `send(to, message)`, `stop_actor(to)` | Send copies the message into the receiver’s heap. `Undelivered.Full(message)` and `Undelivered.Gone(message)` return the source value. A stop request takes an ordinary mailbox slot and returns a boolean. |
| `kill(to)` | Ends an actor without asking it and returns a boolean. The next `run` completes it. See [Killing an actor](#killing-an-actor). |
| `run(&deadline, &cancel)` | Dispatch on all workers until the stage empties or the deadline, cancellation or a selector error requests a pause. A `WaitError` is returned after workers acknowledge the pause. Resume outstanding work with another call. |
| `add_timers(count)`, `add_counter(initial = 0u64)`, `counter_value(handle)` | Timer and request slots and counter handles are stage-wide. Growing either table can return `AllocError`. Counter reads return `Option[u64]`. |
| `live()`, `stats()`, `heap_used(address)` | Read a paused stage from its controller. Heap usage returns `Nothing` for a retired address. Use messages to obtain owned snapshots of application state. |
| `shutdown()` | Releases actor resources on their home workers and can return `WaitError`. Repeated calls are safe. Subsequent roots can reuse the same workers. Dropping the stage joins the threads. |

Create parallel stages on the application thread that controls the process-wide actor heap reservation. Each stage handle stays on that thread. The compiler rejects constructing or moving a stage inside an ordinary Plenty worker. In an executable that also calls the actor runtime from native threads, attempting to initialize it from a second application thread after the owner has been chosen terminates the process with an owner-thread diagnostic. This runtime contract applies to serial and parallel stages and lies outside `ParallelStageError`.

A parallel actor keeps its node in a typed slot alongside the callback frame in its guarded activation mapping. Admission reserves both before the actor starts. The node stays at the same address during a handler, across checkpoints and between turns. This storage counts toward the activation mapping. Allocations made by the handler count toward its actor heap limit. A completed handler leaves the node available for child construction or cleanup. Shutdown abandons a suspended handler under the [contained-trap cleanup rules](#traps).

An address belongs to its stage. Passing it to an unrelated stage can name an unrelated actor with the same slot and generation. The compiler checks the concrete node, message and error types and reachable callback and cleanup code at construction. Node state must be safe to hand to its worker; `str` is, because [each node owns its text](#text-in-a-node). Mail and errors must be independently copyable across worker heaps. For example, a node may hold `std.bytes.Bytes`, but a message carrying mutable byte data uses `list[u8]`. Owned text in a message is duplicated into the receiver’s heap. Nested references, shared mutable handles and worker-unsafe foreign calls fail these checks. Serial stages keep their existing type rules. [Run independent actors on two workers](../../tutorial/11-concurrency/parallel-actors.md) shows a complete example.

## Arithmetic limits

Observation-only `Stats` totals saturate at `i64.MAX`; saturation never changes
mail delivery, admission, errors or cleanup. Slot and timer/request generations
never wrap: after an identity with generation `u32.MAX` ends, its slot or record
is permanently retired. A pending `Down` still retains its payload and is
delivered (or dropped during parent cleanup) before the exhausted slot is
forgotten. Later admission uses the existing capacity errors when no reusable
slot or record remains. Timer-record table sizes beyond their 32-bit key index
range return `AllocError.CapacityOverflow` before appending.

Mailbox ordering counters are not lifetime totals. Before their representation
would overflow, the stage subtracts the delivered prefix from both counters and
all of that mailbox's pending `Down` fences, clamping only already-passed fences
to zero. Ready exits stay ready and future exits retain their exact remaining
prefix distance. No callback or allocation runs during rebasing. Clearing an
actor drains its queued messages and child exits before counters are reset on
slot reuse; restarting also clears those queues.

## Timers, requests and restart

A lead actor asks a counting service for its count, crashes it, and asks
again. The request queued behind the crash is answered `Gone`, since the
restart drops the old actor's mail; the retry reaches the restarted service,
whose count starts again:

```plenty
from std.actor import Address, Context, Mail, Reply, StageCounter, StageError, stage
from std.ready import WaitError
from std.sync import CancellationToken
from std.time import deadline_after, milliseconds, monotonic_now, seconds

type Fault = AllocError | OverflowError[i64]

@copy
pub enum Job:
    Get
    Count(i64)
    Crash

pub class Lead:
    pub service: Option[Address]
    pub answers: i64
    pub first_counts: StageCounter
    pub gone: StageCounter

pub enum Node:
    Leading(Lead)
    Counting(i64)

    pub def started(self: &mut Node, context: &mut Context[Job, Fault]) -> Result[(), Fault]:
        match self:
            case Node.Leading(lead):
                service = context.spawn(0, 65536).unwrap()
                # Up to 3 restarts a minute.
                context.restart(service, 3, &seconds(60))
                context.request(service, Job.Get, &seconds(1)).unwrap()
                lead.service = Some(service)
            case Node.Counting(_):
                pass
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[Job, Fault], context: &mut Context[Job, Fault]) -> Result[(), Fault]:
        match self:
            case Node.Leading(lead):
                service = lead.service.unwrap()
                match mail:
                    case Mail.Reply(_, Reply.Answer(Job.Count(count))):
                        if count == 1:
                            context.increment(lead.first_counts)
                        lead.answers += 1
                        if lead.answers == 1:
                            context.send(service, Job.Crash).unwrap()
                            context.request(service, Job.Get, &seconds(1)).unwrap()
                        else:
                            context.after(&milliseconds(10), 0).unwrap()
                    case Mail.Reply(_, Reply.Gone):
                        context.increment(lead.gone)
                        context.request(service, Job.Get, &seconds(1)).unwrap()
                    case Mail.Timer(_):
                        context.stop_actor(service)
                    case Mail.Down(_, _, _):
                        context.stop()
                    case _:
                        pass
            case Node.Counting(count):
                match mail:
                    case Mail.Request(request, Job.Get):
                        *count += 1
                        context.reply(request, Job.Count(*count)).unwrap()
                    case Mail.Message(Job.Crash):
                        missing: Option[i64] = Nothing
                        missing.unwrap()
                    case _:
                        pass
        Ok(())

    pub def spawn(self, tag: i64, child: Address, context: &mut Context[Job, Fault]) -> Result[Option[Node], Fault]:
        Ok(Some(Node.Counting(0)))

def main() -> Result[(), AllocError | IoError | StageError | WaitError]:
    mut actors = stage[Node, Job, Fault](2, 4, 1)?
    # Records for timers and pending requests.
    actors.add_timers(4)?
    first_counts = actors.add_counter()?
    gone = actors.add_counter()?
    actors.start(Node.Leading(Lead(Nothing, 0, first_counts, gone)), 65536).unwrap()
    actors.run(&deadline_after(&monotonic_now(), &seconds(5)).unwrap(), &CancellationToken()?)?
    stats = actors.stats()
    print("counts of one", actors.counter_value(first_counts).unwrap())?
    print("gone", actors.counter_value(gone).unwrap())?
    print(stats.trapped, stats.restarted)?
    Ok(())
```
```output
counts of one 2
gone 1
1 1
```

### Timers

`Context.after(&delay, tag)` delivers `Mail.Timer(timer)` once, and
`Context.every(&period, tag)` every `period` starting one period from now;
`timer.tag()` is the caller's tag. A tick still undelivered when the next
falls due absorbs it, and ticks missed while the stage was busy are skipped
rather than delivered late in a burst. `Context.cancel(timer)` ends a timer,
and no `Mail.Timer` for it is delivered afterwards. An actor's timers end when
it stops.

Timers need records, which `Stage.add_timers(count)` allocates outside every
actor heap; a stage starts with none, and `after`, `every` and `request` return
`Capacity` when every record is in use. Starting, firing and cancelling a
timer allocate nothing. `Stage.run` waits on the selector until the earlier of
its deadline and the next due timer; the timer's wake-up is not a timeout.

An unrepresentable `now + delay` returns `TimerError.Range` before reserving
or scheduling a record. Repeating timers skip missed ticks and clamp their
next deadline to the last representable instant. Mailbox/runnable ring indices
and timer-heap indices use bounded arithmetic, including at representation
limits, rather than relying on a potentially overflowing index sum.

### Request and reply

`Context.request(to, message, &timeout)` copies `message` into the receiver's
heap like `send`, queues it as `Mail.Request(request, message)`, and returns
the `Request`. The receiver answers with `Context.reply(request, answer)`,
which copies the answer into the requester's heap and queues it as
`Mail.Reply(request, Reply.Answer(answer))` in the requester's mailbox, after
the messages the receiver sent before it. Exactly one `Mail.Reply` reaches the
requester for each request:

- `Answer(M)` when the receiver replies in time;
- `TimedOut` when `timeout` passes first;
- `Gone` when the receiver stops or restarts first.

A late or second `reply`, a `reply` to a request sent to another actor, and a
`reply` after the requester stopped return `Undelivered.Gone`. A pending
request holds a timer record until its reply. Handlers do not block, so the
requester handles other mail while it waits. Compare `request.key()` to match
replies when several requests are pending.

A request timeout beyond the representable clock range is clamped to the last
instant, rather than returning an arithmetic error or consuming its message on
an overflow path.

### Restart

`Context.restart(child, limit, &window)` makes the stage restart a child of
the running actor when it fails or traps. Restart is opt-in per child; `limit`
0 turns it off. On a restart:

1. The child's queued mail, timers and child exits are dropped, requests sent
   to it are answered `Gone`, and its heap is discarded.
2. A heap of the child's original limit is reserved, and the parent's `spawn`
   hook builds the child again with its original tag. The address stays, so
   other actors can keep sending to it.
3. The new child runs `started` before any mail. `Stats.restarted` counts it.

The parent receives no mail for a restart. At most `limit` restarts happen per
`window`, counted from the first restart in the window. After that, or when
the hook returns `Nothing` or no heap can be reserved, the child stops and the
parent receives `Down` with its exit. Requests accepted while reconstruction
was deferred receive `Gone` if the replacement stops before answering.
When the hook fails or traps, the parent
ends as for any hook error, and the child's exit is counted in `Stats.lost`.

Restart suits service actors that the hook can rebuild from the tag. An actor
built around a resource the hook took once, such as an accepted connection,
cannot be rebuilt: its socket was closed with its heap. Children that a
restarted actor had started keep running without a parent.

## Memory accounting

Each heap reserves a 64 MiB address range and commits pages as its size
classes grow. A heap's limit counts the bytes of its live blocks, each rounded
up to its size class; an allocation over the limit fails like any other
allocation, as `AllocError` where the program handles it. A handler that
returns that error fails its actor:

```plenty
from std.actor import Address, Context, Mail, heap_bytes_used, heaps_live, StageError, stage
from std.ready import WaitError
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

type Fault = AllocError | OverflowError[i64]

pub class Greedy:
    pub size: i64

    pub def started(self: &mut Greedy, context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        # 8 bytes for each of a million values do not fit in 64 KiB.
        values: list[i64] = [0 for _ in range(self.size)]?
        self.size = len(values)
        context.stop()
        Ok(())

    pub def receive(self: &mut Greedy, mail: Mail[i64, Fault], context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        Ok(())

    pub def spawn(self, tag: i64, child: Address, context: &mut Context[i64, Fault]) -> Result[Option[Greedy], Fault]:
        Ok(Nothing)

def main() -> Result[(), AllocError | IoError | StageError | WaitError]:
    mut actors = stage[Greedy, i64, Fault](1, 1, 1)?
    actors.start(Greedy(1000000), 65536).unwrap()
    actors.run(&deadline_after(&monotonic_now(), &seconds(5)).unwrap(), &CancellationToken()?)?
    print(actors.stats().failed, heaps_live(), heap_bytes_used())?
    Ok(())
```
```output
1 0 0
```

An allocation failure the handler does not handle, such as one inside a
runtime operation that cannot report it, is contained like a trap.
`std.crypto`'s RSA operations reserve their memory in the heap first and
return `Allocation` when it does not fit; see
[RSA allocation](crypto-keys.md#allocation-and-key-material).

`heap_bytes_used()` is the sum of every heap's used bytes and
`heap_bytes_committed()` the pages made writable; discarding a heap returns
both. At most 1024 heaps are live per process.

Admission reserves the callback argument and result frame together with a
fixed 1 MiB stack, a guard page at either end of the stack and its control
record. A parallel stage also reserves its node slot in this mapping. If reservation fails, the start returns `StartError.Heaps` before
running the handler or publishing a child address. `stack_bytes_reserved()` measures these virtual mappings
separately from the actor heap limit. Physical memory use depends on the
pages touched. Discarding an actor releases its mappings.

On GNU/Linux, a worker can reuse its most recently completed callback's
guarded stack for a fresh callback. The two actors exchange their idle stack
reservations. A suspended callback keeps its stack and resumes at the same
addresses. This lets short callbacks share resident pages while preserving
the full stack reservation for every admitted actor.

On x86-64 GNU/Linux a fresh callback starts directly on its guarded stack
after the worker saves its scheduler context. It inherits the current
signal mask. A callback that suspends retains its own mask and registers.
Returning to the scheduler restores the worker's saved context in either
case. The [HTTPS comparison](../../development/http/actor-http-tls-comparison.md#fresh-callback-entry)
measures the effect on short turns.

Each handler has its own `Context`. It borrows shared stage tables only while
performing an operation such as sending mail or registering a timer. The root
node passed to `Stage.start` was built outside its heap. Any storage it
already owns stays outside and can leak if the actor traps or a suspended
handler is abandoned. Build large state in `started` instead.

### Reading the totals

Any thread can read the four process totals at any time, whether or not a stage
exists. A service can report them from its monitoring thread:

```plenty fragment
from std.actor import heap_bytes_used, heaps_live
from std.sync import CancellationToken

def monitor(stop: CancellationToken) -> ():
    while not stop.wait_timeout_ms(10000):
        drop(print("actors", heaps_live(), "bytes", heap_bytes_used()))
```

- Each heap keeps its own counts, and a call adds them up without stopping the
  workers. While actors run, the heaps are read at slightly different moments,
  so a total is an estimate, and two calls need not agree with each other.
- While no stage is running, the totals are exact.
- `heaps_live()` counts a stopped actor until its heap is discarded.
- A call checks 1024 heap slots. That suits a report every second, not a check
  on every message.
- The compiler rejects these calls in work submitted to a
  [budgeted blocking pool](actor-blocking.md).

## Traps

A trap in a handler, including an allocation failure that cannot be returned:

- discards the actor's heap, returning its memory;
- closes tracked descriptors, including files and sockets opened by the actor
  and the wake descriptor of a cancellation token created on its heap.
  Closing a watched socket also removes it from the stage's selector;
- gives the parent `Exit.Trapped(kind)`;
- does not run destructors for the trapped actor's node or the handler's
  locals. Memory on the actor's heap is returned with it, but what the node
  received from outside leaks: in `start(Worker([1, 2]?), 65536)`, the list
  belongs to the caller's allocator. Start the node with empty options and
  fill them in `started` to avoid this.

`kind` is a `TrapKind`:

| Kind | Cause |
|---|---|
| `Memory` | An allocation failure the program cannot handle, or an exit that does not fit the parent's heap |
| `Index` | A list, string, byte or slice index out of bounds, or a missing dictionary key |
| `Arithmetic` | Integer overflow, division by zero, an invalid shift or a lossy cast |
| `Unwrap` | `unwrap` on `Nothing` or `Err` |
| `Other` | Any other runtime error, such as a failed assertion |

The message appears on standard error only; reporting the kind allocates
nothing. Writing it never waits, so a pipe nobody reads cannot stop the
stage. A message that does not fit is cut short or dropped, and the next one
that fits starts with a count:

```text
note: 3 earlier trap reports are missing or cut short; standard error was full
```

A trap flushes standard output first, which waits when a handler has printed
to a full pipe.

These are not contained and end the process:

- stack overflow;
- internal runtime panics;
- an allocation failure while no handler is running.

A lock or other process-wide state held at the moment of a trap stays as it
was. Allocations made by C libraries through FFI, such as SQLite's, are outside
actor heaps and are neither limited nor freed by a trap.

## Killing an actor

`stop_actor` asks: the request waits in the mailbox, and an actor suspended in
a socket read handles it only after the read ends. `kill` ends the actor
whatever it is doing. It needs no room in the mailbox.

| Actor | What `kill` does |
|---|---|
| Suspended in a wait or at a checkpoint | Abandons the handler, with the [cleanup of a trap](#traps): no destructors run |
| Idle | Drops the node, running its destructors. A trap in one is contained |
| Spawned but not built | Never calls the `spawn` hook |
| Waiting for a [restart](#restart) | Never restarts it |

In every case its queued mail, timers, watches, tracked descriptors and
blocking jobs are released, its open requests end with `Reply.Gone`, and a
[pooled connection](net-pool.md) it had borrowed is closed and its place
freed. The parent receives one `Down` with `Exit.Killed`, and a restart policy
does not apply. `Stats.stopped` includes killed actors. The actor's children
live on, as after a trap.

`kill` returns `True` once for an actor; a second call and `send` find it gone.
An address of an earlier actor never affects the one that now has its slot.
`True` does not promise `Exit.Killed`: an actor that stops, fails or traps
before the stage can end it reports that instead.

On a parallel stage the actor's own worker ends it between turns. A handler
running on another worker first reaches a checkpoint, a wait or its end.
A native call has no checkpoints, so a long one delays the kill until it
returns.

Prefer `stop_actor` for an actor that answers its mail: it can finish its work
and close its connections in order.

## Limits

- Serial stages run on the thread that creates the first actor heap; heap
  operations from other application threads fail, except [reading the
  totals](#reading-the-totals) and `supported()`. Starting a thread inside a
  handler traps the actor because the thread could outlive the heap holding its
  task. Experimental multicore pinned-worker runtime evidence is tracked in
  [multicore actors evidence](https://github.com/plentylang/completed-proposals/blob/main/multicore-actors/evidence.md).
- Copying a message copies owned values. Where `copy` would share storage
  instead, a `str` is duplicated and any other shared value stops the program
  with a runtime error.
- One message type per stage; a request and its reply are both `M`.
- Restart is one-for-one: a child's restart does not stop or restart its
  siblings, and the parent is not stopped when the restart limit is reached.
- The process tracks up to 4,096 actor-owned descriptors for contained cleanup.
  On Linux, accepting a TCP connection requires a free entry; a full table
  returns `NetError.HandleLimit` and leaves the peer queued. Other files opened
  beyond the limit may stay open after a trap. A token that cannot register its
  wake descriptor falls back to bounded cancellation checks.
- A stage holds at most `max_capacity` (1,048,576) actors (20-bit watch-key
  slot).

## Acknowledgements

- Parents receiving their children's exits follow Erlang/OTP
  [supervisors](https://www.erlang.org/doc/apps/stdlib/supervisor.html); no
  Erlang code is used.
- Uses the Rust [`libc`](https://github.com/rust-lang/libc) crate for Linux memory mapping and GNU/Linux stack switching (MIT OR Apache-2.0).
