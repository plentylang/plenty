# Writing a protocol client

Write a network protocol once, over
[`std.net.transport`](net-transport.md), and it works over TCP and TLS, on
threads and in [actor](actor.md) handlers, with its own connection or one from
a [pool](net-pool.md). The examples are shortened from the
[`redis`](https://github.com/plentylang/redis) package, a complete client of
about 800 lines.

## Choose the structure

| The client reads | Examples | Structure |
|---|---|---|
| Only while it waits for an answer | Redis commands, PostgreSQL, MySQL, SMTP | A sequential client: write the request, read the answer, return it |
| At any time | WebSocket, Redis subscriptions, MQTT, HTTP/2 | A session without I/O: takes input and events, returns output and events |

Prefer the sequential client. In an actor, a socket wait suspends the handler
and frees its worker, so no second, asynchronous version is needed. Its limit
is that a suspended handler receives no mail. A protocol that must serve its
peer and its mailbox together needs a session and a small driver for each
place it runs. [`std.http.websocket.session`](websocket-session.md) is an example.

## Separate the codec from I/O

Put parsing and serialization in a module that never sees a transport. The
decoder keeps what it has parsed, takes input in pieces of any size, and says
how much it used:

```plenty fragment
pub class Decoder:
    # Returns how many bytes of `input` it used. Stops after one reply.
    pub def feed(self: &mut Decoder, input: &[u8]) -> Result[i64, RespError]:

    # The decoded reply, once.
    pub def take(self: &mut Decoder) -> Option[Reply]:
```

The server controls everything the decoder reads. Limit the length of a line, a
value and a whole reply, the number of elements, and the depth of nesting.
Check a length before allocating for it, and make the limits settings.

## Join them in the client

The client owns its transport and is generic over it:

```plenty fragment
def receive(self: &mut Client[T], deadline: &Deadline, cancel: &CancellationToken) -> Result[Reply, RedisError]:
    while True:
        used = self._decoder.feed(self._transport.pending()).map_error(from_resp)?
        self._transport.consume(used)
        if Some(reply) = self._decoder.take():
            return Ok(reply)
        if self._transport.fill_before(deadline, cancel).map_error(from_transport)? == 0:
            return Err(RedisError.Closed)
```

- **Deadlines.** Every method that can wait takes `deadline` and `cancel` last
  and passes them on. Do not invent a timeout inside the client.
- **Write once.** Collect a small request in a buffer and send it with one
  `write_all_before`.
- **Consume exactly.** Leave bytes after the answer in `pending`. Nobody asked
  for them, so the next request must fail instead of taking them as its answer.
- **Keep a usable flag.** Clear it before the first write and set it after the
  last byte of the answer. If a call returns early for any reason, the flag
  stays clear and later calls return `Closed`. An error that the server reports
  in a complete answer leaves the client usable.
- **Encryption.** If the protocol starts TLS itself, call `can_start_tls` to
  learn whether the caller asked for it, then `start_tls`. If the server
  refuses, return an error; never continue in plaintext.
- **Secrets.** Mark classes that hold a password `@redacted`, and keep
  passwords out of errors.
- **One error type.** Wrap the transport's and the codec's errors in it, with
  `Allocation` as its own variant. Give the server's own errors a method
  `is_transient`, true if the server's state was the cause and not the request,
  so that a service can answer `503` or `500` without a list of codes.

A handler must not block its worker. The compiler checks this for every call a
handler makes, so call the client from a handler in a test. Use
[`std.secrets.os_now()`](secrets.md#actor-handlers) for random bytes and
[`std.crypto.pbkdf2_sha256`](crypto-advanced.md#pbkdf2-hmac-sha-256) for SCRAM
keys, which are safe there.

## Support the pool

A `Lease` is a transport, so the client needs only a way in and a way out:

| Step | What the client does |
|---|---|
| Create | Encodes its login settings into `Config.setup`; the pool stores them for later connections |
| `Acquired.Ready(lease)` | Builds a client on the lease without logging in |
| `Acquired.Empty(slot)` | Opens the slot, reads `Handle.setup` and logs in |
| Release | Calls `Lease.release` only if the usable flag is set and the connection is as a new borrower expects it |

- **Changed connections.** Undo what a borrower changed, or drop the lease.
  Redis drops it after commands such as `SELECT` or `WATCH`.
- **Facts about the connection.** Store what the next borrower would have to
  ask again, such as the server's parameters, with `release` and read it with
  `Lease.state`.
- **Stale connections.** A server can close an idle connection just before it is
  borrowed. If the first request on a `Ready` lease ends with `Closed`, a reset
  or `TlsError.Truncated` before any answer, return `Stale`. The server may have
  run the request, so never repeat one of the caller's.
- **Borrowing a working connection.** Spare callers the retry loop with
  operations that repeat only harmless requests. `Database.begin` of the SQL
  clients repeats `BEGIN`; `Database.acquire_checked` repeats a ping, for one
  round trip on a reused connection. The loop ends because a new connection is
  never stale, and the caller's deadline and token cover all of it.
- **Cancellation.** If the protocol cancels a request over a second connection,
  use [`Handle.side`](net-pool.md#side-connections) while still holding the
  lease that timed out. Close that lease's connection once the server has acted.

Wrap the handle in a copyable class of your own, as `redis.Database` does, so
that users never see slots and leases.

## Test it

| Test | Finds |
|---|---|
| Decode every sample whole, then split at each byte | State lost between reads |
| Decode every prefix, and samples with damaged lengths | Traps and unbounded allocation |
| Fuzz the decoder: any split must give the same result as the whole | Combinations nobody thought of |
| A scripted server that closes, stalls or sends too much at each step | A usable flag that is set too early |
| The same tests from `main`, a serial actor and a parallel actor | Blocking calls and other assumptions about threads |
| Every supported version of the real server | Wrong readings of the specification |
