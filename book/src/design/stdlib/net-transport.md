# std.net.transport

`import std.net.transport` gives a protocol client one byte stream with
buffered input, complete writes and an upgrade to TLS on the open connection.
A client written as a function or class over `Transport` runs over TCP or TLS,
on a thread or inside an [actor handler](actor.md), without change. Every wait
takes a deadline and a cancellation token.
[Writing a protocol client](protocol-clients.md) explains how to structure one.

```plenty
import std.bytes
import std.net.transport
from std.net import NetError, TcpListener, listen, loopback_v4
from std.net.transport import Transport, TransportError, require_line_before
from std.sync import CancellationToken
from std.time import Deadline, deadline_after, monotonic_now, seconds

type PingError = AllocError | TransportError | std.bytes.BytesError

# One request and its one-line reply, over any transport.
def ping[T: Transport](wire: &mut T, deadline: &Deadline, cancel: &CancellationToken) -> Result[str, PingError]:
    wire.write_all_before(b"PING\r\n", deadline, cancel)?
    length = require_line_before(wire, 512, deadline, cancel)?
    input = wire.pending()
    reply = std.bytes.to_text(&input[:length])?
    # The limit keeps length below 512, so adding the CRLF cannot overflow.
    unchecked:
        wire.consume(length + 2)
    Ok(reply)

def serve(listener: &TcpListener, deadline: &Deadline, cancel: &CancellationToken) -> Result[(), NetError]:
    mut client = listener.accept(deadline, cancel)?
    client.write_all_before(b"PONG\r\n", deadline, cancel)

def main() -> Result[(), PingError | NetError | SpawnError[()] | IoError | RangeError]:
    cancel = CancellationToken()?
    deadline = deadline_after(&monotonic_now(), &seconds(5))?
    listener = listen(&loopback_v4(0u16), 1)?
    port = listener.local_address()?.port
    with spawn(serve, &listener, &deadline, &cancel)? as server:
        mut wire = std.net.transport.connect("127.0.0.1", port, Nothing, &deadline, &cancel)?
        print(ping(&mut wire, &deadline, &cancel)?)?
        wire.close_before(&deadline, &cancel)?
        server.join()?
    Ok(())
```
```output
PONG
```

## The Transport protocol

`deadline` is `&Deadline` and `cancel` is `&CancellationToken` throughout.

| Method | Result | Contract |
|---|---|---|
| `pending()` | `&[u8]` | Input received but not consumed |
| `consume(count: i64)` | `()` | Drop the first `count` pending bytes; more than are pending traps |
| `fill_before(deadline, cancel)` | `Result[i64, TransportError]` | Wait for more input and add it to `pending`. The bytes added, or 0 at the end of the peer's output. `TooLarge` when the buffer is full |
| `read_exact_before(target: &mut Bytes, start: i64, stop: i64, deadline, cancel)` | `Result[(), TransportError]` | Fill `target[start:stop]`, from pending input first. `Closed` if input ends early. Traps if the range is outside `target` |
| `write_all_before(source: &[u8], deadline, cancel)` | `Result[(), TransportError]` | Send all of `source`. After a failure, an unknown prefix has been sent, unless the token was cancelled before the call: then nothing was |
| `start_tls(deadline, cancel)` | `Result[(), TransportError]` | Encrypt the connection and verify the server |
| `is_encrypted()` | `bool` | Whether `start_tls` succeeded and the connection is usable |
| `can_start_tls()` | `bool` | Whether the connection is open in plaintext and has TLS settings |

The transport owns the input buffer, so a parser reads `pending()` in place and
calls `consume` when it has finished with a message. Read a value that may be
larger than the buffer with `read_exact_before`, which receives directly into
the target.

`start_tls` returns `Unread` if input is pending. Someone on the network could
have inserted that input before the handshake, and a client must not treat it
as sent by the verified server.

PostgreSQL and MySQL clients ask the server for TLS in plaintext, and the
server then expects a handshake. Call `can_start_tls` before asking.

The protocol has no `close`: each implementation releases its own connection.

### Order of checks

Every implementation decides a call's result in this order:

1. A transport that failed or was closed returns `Closed`.
2. `start_tls` returns `AlreadyEncrypted`, `NoTlsConfig` or `Unread`, and
   `fill_before` returns `TooLarge` if the buffer is full.
3. A call that needs nothing from the connection succeeds: a read that pending
   input satisfies, or an empty write.
4. A cancelled token returns `Net(NetError.Cancelled)`, even if input is ready.
5. The call moves the bytes it can. The deadline matters only when it would
   have to wait, so a call after the deadline can succeed.

### Interrupted writes

A write that times out, is cancelled or loses its connection after it began
does not tell what the server received. The server may have received the whole
request and carried it out. Repeat a request only if running it twice is
harmless, or after asking the server for its outcome on a new connection.

## Stream

`Stream` is a `Transport` over its own connection.

| Function or method | Result | Contract |
|---|---|---|
| `connect(host: &strview, port: u16, tls: Option[&TlsSettings], deadline, cancel)` | `Result[Stream, TransportError]` | Resolve `host`, try each address in order, and turn off Nagle's algorithm |
| `close_before(deadline, cancel)` | `Result[(), TransportError]` | Close the connection, sending `close_notify` first under TLS. Does nothing on a stream that failed or was closed |

`TlsSettings(config, server_name)` holds a
[`ClientConfig`](tls.md#trust-roots-and-configuration) and the name that the
server's certificate must carry. `connect` borrows it and does not start TLS.
The client calls `start_tls` when its protocol says so: at once, or after
negotiating in plaintext. Without settings, `start_tls` returns `NoTlsConfig`.

Dropping a stream closes the socket without `close_notify`.

## Waiting for whole messages

Both functions work with any `Transport` and leave the input pending.

| Function | Result | Contract |
|---|---|---|
| `require_before(transport, count: i64, deadline, cancel)` | `Result[(), TransportError]` | Wait until `count` bytes are pending |
| `require_line_before(transport, limit: NonNegative[i64], deadline, cancel)` | `Result[i64, TransportError]` | Wait for a line ending in CRLF; its length without the CRLF. `TooLarge` if it is longer than `limit` |

Both return `Closed` if input ends first, and `TooLarge` if the message does not
fit in the transport's buffer.

## Implementing a transport

`TransportState` implements these rules once. `Stream` and the pool's
[`Lease`](net-pool.md) each hold one next to a `Carrier`, a type that only moves
bytes, and pass every call on to it. A type over another kind of connection can
do the same.

| `Carrier` method | Contract |
|---|---|
| `receive(target: &mut Bytes, start: i64, stop: i64, deadline, cancel)` | `Result[i64, TransportError]`: one read into `target[start:stop]`, or 0 at the end of input. A cancelled token fails it even if input is ready |
| `send(source: &[u8], deadline, cancel)` | `Result[(), TransportError]`: send all of `source`, which is never empty, or nothing if the token is already cancelled |
| `encrypt(deadline, cancel)` | `Result[(), TransportError]`: the whole TLS handshake. Not called with a cancelled token |
| `is_encrypted()`, `has_tls_settings()` | `bool` |
| `end(error: &TransportError)` | Called after the failure that ended the transport, and with `Closed` by every later operation. After `TimedOut` or `Cancelled` the connection may stay open; `Closed` must close it. No other method is called afterwards |

| Export | Contract |
|---|---|
| `transport_state()` | `Result[TransportState, TransportError]`: the state of an open transport, with an empty 16 KiB buffer |
| `state.pending()`, `state.consume(count: i64)` | As in `Transport` |
| `state.fill_before(carrier: &mut C, ...)`, and `read_exact_before`, `write_all_before`, `start_tls` | As in `Transport`, after the carrier |
| `state.is_encrypted(carrier: &C)`, `state.can_start_tls(carrier: &C)` | As in `Transport` |
| `state.is_open()` | `bool`: `False` after a failure or `close` |
| `state.close()` | End the use without calling the carrier; later calls return `Closed` |
| `from_net_error(error)`, `from_tls_error(error)` | The `TransportError` that names a `NetError` or `TlsError` |

## Errors

| `TransportError` | Cause | Transport afterwards |
|---|---|---|
| `Net(NetError)` | The socket failed, or the wait ended with `TimedOut` or `Cancelled` | Unusable. A [`Lease`](net-pool.md#when-a-connection-is-closed) keeps its connection for a moment after `TimedOut` or `Cancelled` |
| `Tls(TlsError)` | The handshake or an encrypted record failed | Unusable |
| `Closed` | Input ended inside a message, or the transport failed or was closed earlier | Unusable |
| `Unread` | `start_tls` found pending input | As before |
| `AlreadyEncrypted` | `start_tls` was called twice | As before |
| `NoTlsConfig` | The transport has no TLS settings | As before |
| `TooLarge` | More pending input was requested than the buffer or limit allows | As before |
| `Allocation(AllocError)` | An allocation failed | Unusable, if a connection was open |

A timeout also ends the transport: part of a request may have been sent, or
part of a reply received, and the next exchange could not tell where it starts.
An unusable transport has no pending input, and its other operations return
`Closed`.

## Costs and limits

`connect` allocates one 16 KiB input buffer, and the TLS session if there are
settings. Reads and writes on an open TCP stream allocate nothing. A line or
message part viewed in place is at most 16 KiB long.

Outbound connections work where [`std.net`](net.md#limits) supports them.
