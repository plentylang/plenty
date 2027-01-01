# std.net.pool

`import std.net.pool` keeps connections to one server open and lends them to
threads and [actors](actor.md) in turn, so that a borrower does not wait for a
new connection and login. A borrowed connection is a
[`Transport`](net-transport.md#the-transport-protocol), so the same client code
runs over it and over a connection of its own.
The [database packages](client-packages.md) have pools ready to use;
[writing a protocol client](protocol-clients.md#support-the-pool) explains how
to add one.

```plenty
import std.bytes
import std.net.pool
from std.net import NetError, TcpListener, listen, loopback_v4
from std.net.pool import Acquired, Handle, LeaseError
from std.net.transport import TransportError, require_line_before
from std.sync import CancellationToken
from std.time import Deadline, deadline_after, monotonic_now, seconds

type PingError = AllocError | LeaseError | TransportError | std.bytes.BytesError

# Asks on an idle connection, or on a new one if none is idle.
def ping(pool: Handle, deadline: &Deadline, cancel: &CancellationToken) -> Result[str, PingError]:
    mut wire = match pool.acquire(deadline, cancel)?:
        case Acquired.Ready(lease):
            lease
        case Acquired.Empty(slot):
            # A real client also logs in here.
            slot.open(deadline, cancel)?
    wire.write_all_before(b"PING\r\n", deadline, cancel)?
    length = require_line_before(&mut wire, 512, deadline, cancel)?
    input = wire.pending()
    reply = std.bytes.to_text(&input[:length])?
    # The limit keeps length below 512, so adding the CRLF cannot overflow.
    unchecked:
        wire.consume(length + 2)
    # The reply is complete, so the next borrower can use the connection.
    wire.release(b"")?
    Ok(reply)

def serve(listener: &TcpListener, deadline: &Deadline, cancel: &CancellationToken) -> Result[(), NetError]:
    mut client = listener.accept(deadline, cancel)?
    mut request = std.bytes.from_text("PING\r\n").unwrap()
    for _ in range(2):
        # A real server would read until the end of the request.
        client.read_before(&mut request, 0, 6, deadline, cancel)?
        client.write_all_before(b"PONG\r\n", deadline, cancel)?
    Ok(())

def main() -> Result[(), PingError | NetError | SpawnError[()] | IoError | RangeError]:
    cancel = CancellationToken()?
    deadline = deadline_after(&monotonic_now(), &seconds(5))?
    listener = listen(&loopback_v4(0u16), 1)?
    port = listener.local_address()?.port
    mut pool = std.net.pool.create(std.net.pool.config("127.0.0.1", port)?)?
    with spawn(serve, &listener, &deadline, &cancel)? as server:
        print(ping(pool.handle(), &deadline, &cancel)?)?
        print(ping(pool.handle(), &deadline, &cancel)?)?
        server.join()?
    print("connections opened:", pool.stats().opened)?
    pool.close(&deadline, &cancel)?
    Ok(())
```
```output
PONG
PONG
connections opened: 1
```

## Pool and configuration

Create the pool in `main` and keep it there. Give each thread or actor a
`Handle`: a copyable number that can be a field of an actor's node or message.

| Function or method | Result | Contract |
|---|---|---|
| `config(host: str, port: u16)` | `Result[Config, LeaseError]` | The defaults below |
| `create(config: Config)` | `Result[Pool, LeaseError]` | An empty pool. `Allocation(CapacityOverflow)` above 65,535 connections, 4,294,967,295 waiters or state bytes, or 256 pools in the process |
| `Pool.handle()` | `Handle` | |
| `Pool.stats()` | `Stats` | `lent`, `idle`, `waiting`, `side` and the total `opened`, each read separately. Zeros once closed |
| `Pool.close(deadline, cancel)` | `Result[(), LeaseError]` | See [closing](#closing) |

| `Config` field | Default | Meaning |
|---|---|---|
| `host: str`, `port: u16` | | The server |
| `tls: Option[TlsSettings]` | `Nothing` | Lets clients [encrypt](#tls) connections. `create` copies the settings and returns `Transport(Tls(InvalidName))` for a bad server name |
| `setup: Bytes` | empty | Settings of the client library, such as a user and password in its own encoding. Overwritten with zeros when the pool is freed |
| `max_connections: Positive[i64]` | 16 | Connections lent and idle |
| `max_waiters: NonNegative[i64]` | 256 | Callers waiting in `acquire` |
| `max_side: NonNegative[i64]` | 2 | [Side connections](#side-connections), beyond `max_connections` |
| `max_state: NonNegative[i64]` | 4096 | Bytes that `release` may store |
| `max_idle: Duration` | 5 minutes | An idle connection older than this is closed at the next `acquire` or `release` |

## Borrowing

| Method | Result | Contract |
|---|---|---|
| `Handle.acquire(deadline, cancel)` | `Result[Acquired, LeaseError]` | `Ready(Lease)` with an idle connection, or `Empty(Slot)` when the pool has room for another. Otherwise waits for one |
| `Handle.side(deadline, cancel)` | `Result[Lease, LeaseError]` | A new side connection |
| `Handle.setup()` | `Result[Bytes, LeaseError]` | A copy of `Config.setup` |
| `Slot.open(self: Slot, deadline, cancel)` | `Result[Lease, LeaseError]` | Connects, trying each address of the host in order, with Nagle's algorithm off |
| `Lease.state()` | `Result[Bytes, LeaseError]` | What the last borrower stored; empty for a new connection. `Closed` after a failed operation |
| `Lease.release(self: Lease, state: &[u8])` | `Result[(), LeaseError]` | Returns the connection with `state` for the next borrower |

`Lease` also has the methods of `Transport`.

- **Waiting.** Callers are served in order of arrival. A waiting actor is
  suspended while others on its stage run; a waiting thread blocks. When
  `max_waiters` callers wait, `acquire` returns `QueueFull` at once.
- **Order of reuse.** The most recently used connection is lent first, so a
  pool larger than its load lets the others expire.
- **State.** `state` lets a client keep facts about the connection, such as the
  server's parameters or its prepared statements, without asking again.
- **One handler.** An actor cannot store a `Slot` or `Lease` in its node or send
  one: it borrows and returns within one handler. A thread may own one freely.

## TLS

`Config.tls` does not encrypt anything by itself. The client calls
`Lease.start_tls` on each new connection, at once or after an exchange in
plaintext, as its protocol says. The connection then stays encrypted for later
borrowers: `is_encrypted` returns `True`, and `start_tls` returns
`AlreadyEncrypted`.

The checks and errors are those of [`std.tls`](tls.md). If a session runs out of
memory, the call returns `Allocation` and closes only that connection.

## When a connection is closed

Only `release` makes a connection available again. Call it once every reply has
been read and the protocol is ready for a new request. Anything else closes the
connection and frees its room:

- The lease is dropped, including after an early return with `?`.
- A read or write fails, times out or is cancelled. A reply may still be on its
  way, and must not reach the next borrower. The lease then returns `Closed`.
  After a timeout or a cancellation the connection closes at the next read or
  write, or when the lease is dropped, so that the client can cancel its request
  on a [side connection](#side-connections) first.
- `start_tls` fails, except with `Unread`, `AlreadyEncrypted` or `NoTlsConfig`.
- `release` finds input that was not consumed (`Unread`), even if the server
  closed the connection after it, or more than `max_state` bytes
  (`StateTooLarge`).
- The borrowing actor traps, or its stage is shut down.

`acquire` also closes an idle connection that the server has closed or sent
data on, and tries the next one. TLS control records, such as session tickets,
do not count as data unless they exceed 64 KiB. A server may close a connection
just after this check, so the first request can fail with `Closed`. Whether to
repeat it depends on the request and is left to the client.

A server that closes the connection after its last reply does not make `release`
fail, with or without TLS. The connection is not lent again.

Some servers send a message before they close, such as PostgreSQL's
`terminating connection due to administrator command`. The pool cannot tell it
from an unexpected reply, so `release` returns `Unread`. A client that knows its
protocol checks `pending()` first. If that holds exactly such a message, it
drops the lease and reports success. If a long reply has left too little room in
the buffer, `pending()` lacks part or all of the message, and `release` returns
`Unread`.

## Side connections

Some protocols cancel a running query with a short message on a second
connection. `Handle.side` opens one to the same server without using one of the
`max_connections`. It never waits: with `max_side` open it returns `QueueFull`.
`release` closes it.

A client should close the request's own connection as soon as it has cancelled,
and not leave that to its caller. A proxy may have kept the request waiting,
ignored the cancellation, and start the request later. After `TimedOut` or
`Cancelled`, an empty write to the failed lease closes its connection. On a
healthy lease it does nothing:

```plenty fragment
drop(lease.write_all_before(b"", deadline, cancel))
```

## Closing

`Pool.close` rejects new borrowers with `Closed`, wakes those that wait, closes
idle connections and shuts lent ones down, so that a borrower's read or write
returns `Closed`. It then waits until every borrower has dropped or released its
slot or lease. After `StillLent`, the pool stays closed and `close` can be called
again.

Dropping the `Pool` does the same without waiting.

## Errors

| `LeaseError` | Cause |
|---|---|
| `Closed` | The pool or the connection is closed |
| `QueueFull` | Too many waiters or side connections |
| `TimedOut`, `Cancelled` | The deadline passed, or the token was cancelled |
| `Unread`, `StateTooLarge` | `release` closed the connection instead of returning it |
| `StillLent` | `close` ended before every borrower had let go |
| `Unsupported` | Not 64-bit Linux |
| `Transport(TransportError)` | Resolving or connecting failed, or the TLS settings are invalid |
| `Allocation(AllocError)` | Out of memory, or a limit is too large |

## Limits

- A pool serves one host and port, and needs 64-bit Linux. Lending to actors
  also needs [stacks for waiting handlers](actor.md).
- There is no background task: connections are checked and expire only when a
  borrower calls the pool.
- Each lease allocates a 16 KiB input buffer in the borrower's heap.
- A TLS session has at most 768 KiB, outside the borrower's heap. Only the part
  it has used occupies memory.
- Sessions are not resumed: each new connection makes a full handshake.
- A program that creates a pool links the TLS library, even if it sets no `tls`.
