# A connection pool for threads and actors

Companion to [Protocol clients shared by threads and actors](../protocol-clients.md).
Status: **Implemented** as [`std.net.pool`](../../design/stdlib/net-pool.md),
which describes the actual interface. All [prototype gates](#prototype-gates)
pass on x86-64 Linux.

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

The program creates the pool in `main` and gets a copyable *handle*. The handle
holds only numbers, so an actor node or a message can contain it. Using the
handle of a closed pool returns an error.

`acquire` is a method of the handle, not of `Context`. Like
`TcpStream.read_before`, it parks an actor and blocks an ordinary thread. The
same helper therefore works in both, including in HTTP handlers, which receive
no `Context`.

```text
# Hypothetical
match self.database.acquire(&deadline, &cancel)?:
    case Acquired.Ready(lease):
        client = postgres.resume(lease)?
    case Acquired.Empty(slot):
        lease = slot.open(&deadline, &cancel)?
        client = postgres.connect(lease, &settings, &deadline, &cancel)?
client.query("select name from users where id = $1", &parameters, &deadline, &cancel)?
while client.next(&deadline, &cancel)?:
    use(client.text(0)?)
postgres.release(client)?
```

A client package hides the `match` behind its own `acquire`.

## Opening a connection

`Empty` grants a place in the pool without a connection. A socket or TLS session
that the borrower made itself would live in its own heap, so the slot does both
steps in the pool's storage:

| Hypothetical operation | Effect |
| --- | --- |
| `slot.open(&deadline, &cancel)` | Looks up the host, connects and turns the slot into a lease |
| `lease.start_tls(&deadline, &cancel)` | Performs the TLS handshake on the open socket |

Redis over TLS calls `start_tls` at once. PostgreSQL and MySQL first exchange
plaintext messages, as does SMTP with `STARTTLS`. `start_tls` fails if plaintext
input is unread, because an attacker could have inserted it before the
handshake.

Each pool serves one endpoint. `main` gives it the host, port, TLS server name,
`ClientConfig` and the client library's encoded settings, such as the user and
password. An actor value cannot hold `str`, so borrowers read these from the
pool instead of carrying them.

The client library does the protocol's part of the setup, so the pool contains
no protocol logic. The same client code can use an unpooled TCP or TLS stream
through the common transport.

## Use in HTTP servers

An application value passed to
[`serve_application`](../../design/stdlib/actor-http-services.md) or
[`std.actor.webapp`](../../design/stdlib/actor-webapp.md) can hold one handle for
each pool, such as Redis and PostgreSQL. The server copies the value for each
connection and needs no pool parameter.

Without services, pass a value to
[`serve_with` or `serve_scoped_with`](../../design/stdlib/actor-http-server.md#factories-with-settings).

## Rules

| Event | Result |
| --- | --- |
| `release` after a complete exchange | The connection becomes available |
| The lease or slot is dropped without `release` | Any connection closes and the place is freed |
| The borrower traps or is stopped, including during lookup, connection, TLS or authentication | The same, although destructors do not run |
| An operation fails, times out or is cancelled | The connection closes; a late reply can never reach another borrower |
| The pool is full | `acquire` waits until a place is free or the deadline passes |
| Too many borrowers are waiting | `acquire` fails at once |
| A waiting borrower's stage shuts down | Its entry leaves the queue |
| A connection is idle too long, or the peer closed it | It closes and is not lent |

Closing is the default because the pool cannot tell whether a protocol exchange
is complete. Only the client can, and it says so with `release`. The PostgreSQL
client, for example, releases only when the server reports no open transaction.

## Unread input

The lease owns the read buffer. A client that wrapped the lease in its own
`BufReader` could release a connection while that buffer still held input, and
the pool would not know. With one buffer, `release` closes the connection if any
input is unread, and returns an error. The end of the connection is not input:
if a TLS session has received `close_notify` and no data before it, `release`
closes the connection and succeeds. Over plain TCP the next idle check finds the
end, since looking for it in `release` would cost a system call each time.

One read from a TLS session returns the data of all complete records that it has
taken from the socket, up to the size of the client's buffer. A client can
therefore see a message that followed its last reply, as it can over plain TCP.

The pool checks an idle connection when it is next acquired, not in the
background. It reads what has arrived, without waiting:

| Input while idle | Result |
| --- | --- |
| None | The connection is lent |
| TLS control records only, such as TLS 1.3 session tickets | rustls processes them and the connection is lent |
| Application data | The connection closes, since the pool cannot tell a harmless notice from a protocol error |
| End of input, or an error | The connection closes |

Socket readability alone is not enough: many TLS 1.3 servers send tickets just
after the handshake. The amount read is bounded.

Without background checks, idle connections need no readiness registration. The
cost is that a connection closed by its peer keeps its descriptor until the
next `acquire`. Each `acquire` and `release` also closes connections that have
been idle too long. The peer can still close a connection just after the check,
so clients must handle a failed first request.

## Protocol state

An authenticated connection can have state beyond its byte stream, such as
server parameters or PostgreSQL's cancellation key. The client stores this as
bytes of bounded size when it releases the connection, and reads it back when it
resumes.

## Runtime safety

A trap [does not release a lock](../../design/stdlib/actor.md) that the actor
holds. The pool's native code must therefore follow these rules:

- Hold the pool lock only to update its records. Never allocate from an actor
  heap, run Plenty code, call rustls or perform I/O while holding it.
- Allocate all pool data, including rustls sessions, outside actor heaps.
- Give each rustls session its own bounded arena, so that a failed allocation
  closes one connection.
- Record the borrower of each slot, lease and queue entry, so that ending an
  actor can reclaim them.

## Prototype gates

These gates decided whether the design was practical. All pass;
[the qualification](../../development/connection-pool-qualification.md) records
the evidence and measurements. The gates were:

1. **Handoff:** actors on different workers use one TCP connection in turn, then
   one TLS connection, then one that starts in plaintext and upgrades to TLS.
   Readiness registration moves to the new borrower's worker, and no stale event
   reaches the previous one. A thread can take a turn too.
2. **Failure:** a trap with an unopened slot, and during lookup, connection, TLS
   handshake, authentication, a read and a write, frees the place and leaks no
   descriptor or memory. The pool stays usable.
3. **Waiting:** a parked `acquire` wakes when a place is freed, without blocking
   its stage and with bounded, first-come order across threads and actors.
4. **Shutdown:** stage shutdown and pool closure each finish while slots, leases
   and waiters exist.
5. **Reuse:** a TLS 1.3 connection that received session tickets while idle is
   lent again. One that received application data is not.
6. **Cost:** acquire and release time including the idle check, memory per idle
   TCP and TLS connection, and TLS throughput compared with a session in the
   actor's heap.

TLS carries the main risk. If rustls allocated from the process heap, an
allocation failure inside it would stop the process, where today it traps one
actor. The per-session arena prevents this, using the mechanism that already
contains RSA key operations. Every rustls call of a pooled session runs in its
arena, and a runtime test covers the largest session.

## Relation to existing pools

This pool does not by itself make `std.http.client` usable in actor handlers.
Besides its mutex-guarded pool, that client has:

- shared atomic counters and `str` configuration fields, which an actor node
  cannot hold;
- one pool for many origins, with a limit for each, while this pool serves one
  endpoint;
- system trust roots, which handlers may not load, unless the program supplies
  a configuration.

An HTTP client for actors needs its own design. It could reuse the lease and
the pool's storage.
