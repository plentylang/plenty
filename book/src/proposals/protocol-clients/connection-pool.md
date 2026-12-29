# A connection pool for threads and actors

Companion to [Protocol clients shared by threads and actors](../protocol-clients.md).
Status: **Not implemented.** The interface below is hypothetical.

## Problem

Actors cannot share a pool made from existing parts:

- Messages are copied between heaps, and a socket has no copy operation.
- An actor node cannot hold `Shared` or a lock.
- A TLS session made in a handler lives in that actor's heap and is lost with it.

An actor can own the connections and run queries for others. That works today,
but it copies every row between heaps, and a transaction must span several
messages.

## Proposal: lend, do not move

The pool lives outside every actor heap and keeps ownership of its connections.
A borrower gets a *lease*, a small value that implements the common transport
protocol. Reads and writes through the lease copy bytes between the borrower's
buffers and the connection. The socket and TLS session never change heaps.

A stage attaches the pool and gives actors a copyable key, as for
[blocking pools](../../design/stdlib/actor-blocking.md). Threads use the pool
directly.

```text
# Hypothetical
match context.acquire(self.database, &deadline, &cancel)?:
    case Acquired.Ready(lease):
        client = postgres.resume(lease)?
    case Acquired.Empty(slot):
        client = postgres.connect(slot, &settings, &deadline, &cancel)?
rows = client.query("select name from users where id = $1", &parameters, &deadline, &cancel)?
client.release()?
```

`Empty` grants a place in the pool without a connection. The borrower connects
and authenticates with the same sequential code as any other caller, so the
pool contains no protocol logic.

## Rules

| Event | Result |
| --- | --- |
| `release` after a complete exchange | The connection becomes available |
| The lease is dropped without `release` | The connection closes |
| The borrower traps or is stopped | The connection closes and its place is freed, although destructors do not run |
| An operation fails, times out or is cancelled | The connection closes; a late reply can never reach another borrower |
| The pool is full | `acquire` parks until a place is free or the deadline passes |
| Too many borrowers are waiting | `acquire` fails at once |
| A connection is idle too long, or the peer closed it | It closes and is not lent |

Closing is the default because the pool cannot tell whether a protocol exchange
is complete. Only the client can, and it says so with `release`. The PostgreSQL
client, for example, releases only when the server reports no open transaction.

## Protocol state

An authenticated connection can have state beyond its byte stream, such as
server parameters or PostgreSQL's cancellation key. The
client stores this as bytes of bounded size when it releases the connection,
and reads it back when it resumes. Releasing with unread input closes the
connection. So does input that arrives while the connection is idle: the pool
cannot tell a harmless notice from a protocol error.

## Prototype gates

The prototype decides whether the design is practical. It must show:

1. **Handoff:** actors on different workers use one TCP connection in turn, then
   one TLS connection. Readiness registration moves to the new borrower's
   worker, and no stale event reaches the previous one.
2. **Failure:** a trap during a read, a write and a TLS handshake closes the
   connection, frees its place and leaks no descriptor or memory.
3. **Waiting:** a parked `acquire` wakes when a place is freed, without blocking
   its stage and with bounded, first-come order.
4. **Shutdown:** stage shutdown and pool closure each finish while leases and
   waiters exist.
5. **Cost:** acquire and release time, memory per idle TCP and TLS connection,
   and TLS throughput compared with a session in the actor's heap.

TLS carries the main risk. rustls would allocate from the process heap instead
of the actor's heap. An allocation failure inside it would then stop the
process, where today it traps one actor. In return, all connections could share
one parsed configuration. If this trade is unacceptable, use a pool actor for
TLS connections and leases for TCP.

## Relation to existing pools

The HTTP client's pool is behind a mutex, which actor handlers may not acquire.
Consider moving it to this pool after the prototype. That would let handlers
use `std.http.client` directly instead of a blocking worker.
