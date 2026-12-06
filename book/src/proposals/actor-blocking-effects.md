# Checking blocking operations in actor callbacks

The implemented check is documented in [actor blocking effects](../design/stdlib/actor.md#blocking-effects)
and the [foreign interface contract](../design/facilities/04-interop/trusted-declarations.md#actor-callbacks).
The design below records the original compile-time boundary. The socket
follow-up implemented [transparent handler suspension](../design/stdlib/actor.md#waiting-for-socket-io),
so the example diagnostic for a TCP readiness wait is historical.

Checking or building a program must reject an actor callback
that can block its stage thread, even when the wait is inside a dependency.
An HTTP handler waiting on a cache server stalls every connection on its stage.
[Budget checkpoints](actor-budget-scheduling.md) share CPU time while Plenty
code runs. A thread asleep in a syscall cannot reach a checkpoint.

## What the programmer sees

Suppose an HTTP actor calls a package's cache client. At compile time the checker would report
one call path through the package to the operation that may wait.

```text
error: actor callback Web.receive may block its stage
  Web.receive → cache.fetch → transport.read_reply → std.net.TcpStream.read_before
              → std.net.ready_for → std.ready.wait → __ready_wait
  read_before can wait for socket readiness until its deadline
  use read_now and return to the stage on WouldBlock
```

Show package names and source locations so an application author can find the
dependency call and its maintainer can find the wait. The same cache helper
remains available to synchronous callers and eligible worker threads.

## The may-block effect

Today the compiler's [native effect table](../design/facilities/03-concurrency/effects.md)
classifies both sleep and reading a clock as `Clock`. Both are eligible on
workers. Sleep waits for time to pass. Shutdown analysis asks whether
progress can depend on another thread in the program, so it too can allow a
timed sleep. Add a distinct may-block property to the primitive classification
for the actor check. It covers intentional waits, including bounded ones.
CPU cost, page faults and OS scheduling can also affect elapsed time.

| Operation reached from an actor callback | Compile-time decision |
| --- | --- |
| Pure computation, reading a clock, registering a socket watch | Accept |
| One read, write or accept on a proven nonblocking socket | Accept, including when it returns `WouldBlock` |
| Blocking socket read, ordinary file I/O, synchronous DNS, database call that can wait, printing to stdout | Reject, even if a particular call completes immediately |
| Sleep, potentially contended lock acquisition, join, waiting on a selector or future | Reject, including waits with a deadline |

Classify native primitives by their contract on every supported platform,
including cleanup and error paths. At the time of the proposal, `TcpStream.read_now`
and `TcpStream.read` both called `FileStream.read`. The first makes one attempt on
a nonblocking socket. The second can wait and retry. A readiness notification
can be stale, and an arbitrary file read can block. To distinguish these
calls, carry evidence of the socket's nonblocking mode to the actual read, or
introduce a narrow primitive that enforces that guarantee. Apply the same rule
to standard library and third-party wrappers.

## Socket reads inside an actor

Today an actor can call `TcpStream.read_now`. It processes any bytes returned.
On `WouldBlock` it can register read interest with `ctx.watch`, return from the
handler, and retry when `Mail.Ready` arrives. Other actors run while the socket
is idle. The [actor networking API](../design/stdlib/actor-net.md) implements
this pattern and also supports asynchronous DNS lookup and connection setup.

A socket read could also preserve its ordinary result contract by parking
the calling handler on `WouldBlock`. The [retained stack](actor-budget-scheduling.md)
already preserves local variables and the return point in a nested helper.
A budget yield keeps the actor runnable. For I/O the stage would instead
register the socket, park the activation until readiness, then resume the
same call to retry the read. Stale readiness can yield `WouldBlock` again.
Later mail must wait for that handler to finish. A readiness event that only
enqueues mail for the parked actor would therefore never wake the read.

Such an operation needs its own wake path, deadline and cancellation handling,
and cleanup of the watch on completion, socket closure or stage shutdown.
Parking requires a suspendable turn with no live borrow of shared stage state,
held mutex or protected native callback. Inside those contexts a one-attempt
read can still return `WouldBlock`. Ordinary disk I/O and opaque native calls
can block before returning control to Plenty. They require a suitable async
API or offload.

An explicit actor socket read could require a suspendable turn at its call
site. Giving ordinary `TcpStream.read` this behavior would also require the
effect checker to distinguish its two paths, including inside a helper shared
by actors and synchronous callers. The actor path would have to guarantee
that it can only complete immediately or park safely. Falling back to a
blocking read while holding a lock would stall the stage. The first release
can enforce the rule using the existing explicit socket operations.

## Which calls run on the stage?

The compiler already records the specialized wrapper on actor `ThreadOp::Run`
and `ThreadOp::Dispatch` operations. In a Plenty 0.9.9 probe, the typed
`run_turn` body called the concrete actor's `started` and `receive` methods.
Checking the actor accepted a reachable sleep and unmarked foreign call.
That compiler also rejected the new `@may_block` spelling as unknown.

Start the proposed check at the wrappers for turns, both spawn paths
(including reconstruction), and orderly destruction. Include HTTP factories,
mail copy and drop hooks, and error cleanup wherever the stage synchronously
executes application code. The scheduler may wait on its own selector between
turns. Calling the same wait from a callback would be a compile error.

The worker checker already walks typed bodies from each root, tracking visited
functions and predecessors. In a cross-package probe, `plenty check --offline`
accepted a worker using a path dependency. Adding `std.env.set_current_dir`
inside the dependency's callback produced a path through its helper, method
and specialized `std.error.map_error`. Removing the call restored a clean
check without changing the application. Reuse this walk and path reporting
with actor-specific execution edges for callbacks, generator resumption and
cleanup. Taking a function's address or queuing it on a worker does not
execute it on the stage. Worker transfer restrictions apply only to worker
certification.

A Plenty function may block if its own body can wait or if any callee can
wait on its behalf. This is the sense in which effects bubble up. Ordinary
helpers need no annotation. The existing worker walk discovers such paths
on demand. Apply the same rule to application, standard library and imported package bodies,
including generic instances. Follow one predecessor path to explain the error.
Rechecking after a dependency edit must pick up any new wait. For a prebuilt
Plenty library, emit the inferred marker for affected exports and include it
in the [interface fingerprint](../design/facilities/04-interop/contracts.md#compatibility-fingerprints).
Any cached summary must track changes to transitive bodies and declarations.

For an indirect Plenty call, use a known target where possible and otherwise
consider all possible targets. The existing closed-program callable analysis
can include unrelated functions of the same signature. Label such a candidate
as a possible target in the diagnostic. If a Plenty dispatch has no known
target set, reject that call with a distinct error explaining the missing
target information and showing the path from the actor.

The proposed [blocking-work pool](actor-blocking-work.md) illustrates the
execution boundary. Check admission, copying, queue-full handling and cleanup
on the actor thread. The submitted job runs under the worker's own rules.
Queuing work to another actor on the same stage still subjects that actor to
the check.

## Trusted foreign declarations

A binding author would mark a `.plentyi` `extern def` with `@may_block` when
the native call can wait. For example, a thread-safe device library might
expose its synchronous wait as follows.

```text
@thread_safe
@may_block
extern def wait_for_event(handle: i32) -> i32 = "device_wait_for_event"
```

A marked call contributes the same effect as a blocking builtin. An unmarked
foreign declaration contributes no blocking effect and needs no nonblocking
annotation. The binding author is responsible for native code, including its
synchronous callbacks, cleanup and every permitted target of an indirect
native address. Omitting the marker on a blocking call can hide a stage stall. Ordinary Plenty wrappers in a trusted
module still get their effect from their bodies. The existing
[`@thread_safe` rules](../design/facilities/04-interop/trusted-declarations.md#worker-threads)
still require `@thread_safe` for direct foreign calls on workers and forbid
indirect native calls there. A thread-safe native call may block.
Carry the marker from the parsed `foreign::Declaration` into `Op::ForeignCall`
alongside the worker annotation. Check that declarations of the same
C symbol agree on each annotation.

## Adoption and acceptance

Enforce the rule from the first release as an ordinary compile error. Default
check and build commands must reject the same offending program, and the
editor should report the same source location and call path. This gives tools
and packages one policy. The checker can ship independently of the blocking-work pool.

- Check one cross-package generic wrapper before and after a dependency edit
  introduces a wait. Verify a useful witness through recursion, a callback and
  an error-path destructor. The same helper should compile when used only
  outside actor execution.
- Check marked and unmarked foreign declarations, inconsistent declarations
  of one symbol, indirect native addresses and an export in a prebuilt library.
  Exercise an unresolved Plenty dispatch and an unrelated callable of the same
  signature to verify how conservative rejections are explained.
- Check blocking reads and deadline waits alongside one-attempt actor I/O.
  Run the shipped actor TCP, TLS and HTTP paths under default enforcement.
  Verify peer progress while a socket is idle and a retry returning
  `WouldBlock` after stale readiness. Move blocking output in repository
  examples and test handlers outside the stage as part of the implementation.

B85 and B22 track the actor and compiler scope in the [backlog](../backlog.md).
