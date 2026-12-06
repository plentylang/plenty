# Checking blocking operations in actor callbacks

**Proposed.** A compile-time check would reject an actor callback that can
synchronously wait for I/O, a timer, a lock or another task. Today a dependency
called from an HTTP handler can start waiting inside a socket read and stall
every connection on its stage. [Budget checkpoints](actor-budget-scheduling.md)
share CPU time when Plenty code runs. A thread asleep in a syscall cannot
reach a checkpoint.

## What the programmer sees

Suppose an HTTP actor calls a package's cache client. The client hides a socket
read behind two ordinary functions. The compiler could report the full path.

```text
error: actor callback Web.receive may block its stage
  Web.receive → cache.fetch → transport.read_reply → std.net.TcpStream.read_before
  read_before can wait for socket readiness until its deadline
  use read_now and handle WouldBlock by returning to the stage
```

Include the call sites, even across package boundaries. The same cache helper
remains available to synchronous programs and eligible worker threads. A
package upgrade that introduces the wait should produce this diagnostic when
the application is checked again. Code that needs to keep the actor responsive
can already register a watch and resume work on `Mail.Ready`. The
[actor networking API](../design/stdlib/actor-net.md) also offers asynchronous
DNS lookup and connection setup.

## An independent effect

Track whether an operation *may block the calling thread*, independently of
its [worker-thread effect](../design/facilities/03-concurrency/effects.md).
Worker code can sleep and perform I/O. The existing shutdown analysis asks
whether progress depends on another thread in the program, so it deliberately
treats a timed sleep and standard-stream output differently from the proposed
actor check. A sleep stalls a stage, and stdout can be a full pipe.

| Operation | Proposed actor check |
| --- | --- |
| Pure computation, clock read, registering a socket watch | Accept |
| One socket read, write or accept with a proven nonblocking handle | Accept, including a result of `WouldBlock` |
| Blocking socket read, file I/O, synchronous DNS, database call that can wait, printing to stdout | Reject |
| Sleep, potentially contended lock acquisition, join, waiting on a selector or future | Reject, including deadline-bounded waits |

Classify native primitives explicitly. An operation's progress contract applies
on every supported platform and error path. For example, `TcpStream.read_now`
and `TcpStream.read` both call `FileStream.read`. The latter also waits and
retries. A generic file read can block even after a readiness notification.
Preserve the proof that a socket is in nonblocking mode through the immediate
operation, or introduce a narrow primitive that enforces that guarantee.
Apply the same proof to std and third-party wrappers. The proposed
effect concerns intentional waits. CPU cost, page faults and OS scheduling
still affect elapsed time.

## Reachability and trust

Start at the specialized actor entry points for `started`, `receive`, both
forms of `spawn` (including reconstruction), and orderly destruction. Follow
application code invoked by the stage synchronously, including HTTP factories,
copy and drop hooks for queued mail, and error cleanup. The scheduler's own
selector wait belongs outside these roots. Calling that same wait from a
handler must still fail.

Infer effects from Plenty bodies in the application and its dependencies.
Reuse the compiler's reachable-body traversal and call-chain diagnostics.
Follow specialized generic functions, recursive cycles, callbacks, generator
resumption, and implicit cleanup. For an indirect call, check all possible
executed targets. The existing closed-program callable analysis can
conservatively include unrelated functions of the same signature. Prefer a
known concrete target where available. If an erased call or native dependency
has no verifiable target or contract, report *cannot establish nonblocking
behavior* at that call and show the path from the actor.

An ordinary wrapper cannot assert away its callee's effects. For a foreign
operation, propose a separately audited nonblocking guarantee in its
[trusted declaration](../design/facilities/04-interop/trusted-declarations.md).
The guarantee must cover cleanup and any synchronous callbacks. A callback
target with unknown effects still prevents certification. An existing
`@thread_safe` declaration certifies cross-thread use and supplies no evidence
about waits. Any cached dependency summary must be compiler-produced and
invalidated when the transitive implementation or trusted contracts change.

The proposed [blocking-work pool](actor-blocking-work.md) illustrates a
legitimate boundary. Check admission, copying, queue-full handling and cleanup
on the actor thread. Check the submitted job under the worker's own rules.
The actor returns to the stage without joining the job. Queuing work to a
second actor on the same stage still subjects that actor to the check.

## Adoption and acceptance

Introduce an opt-in diagnostic first. Exercise the shipped actor TCP, TLS and
HTTP stack, including native dependencies and cleanup paths. Migrate examples
that print from handlers to report observations outside the stage. Enable a
compile error by default once these paths are accounted for. The checker can
ship independently of a general blocking-work pool.

Test an across-package call through a generic helper, a recursive call chain,
a blocking callback, a destructor on an error path, and an opaque foreign
call. Include a dependency edit that turns a previously accepted helper into a
blocking one. Acceptance cases should include the real actor HTTP/TLS stack,
a stale readiness notification followed by `WouldBlock`, and an application
that uses a blocking helper exclusively outside actor execution. B85 and B22
track the actor and compiler scope in the [backlog](../backlog.md).
