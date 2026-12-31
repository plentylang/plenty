# Streaming actor HTTP

[`std.actor.http.server`](actor-http-server.md) offers `serve_events` and
`serve_tls_events` for requests or responses that should progress in bounded
parts. They take the same listener, factory, configuration and stop token as
the complete-request entry points, and return `Result[Report, ServerError]`.
The TLS form additionally owns a `std.tls.ServerConfig`.

Use `serve_events_parallel(listener, factory, &config, &stop, workers)` for
plain TCP or `serve_tls_events_parallel(listener, tls, factory, &config, &stop, workers)`
for HTTPS to distribute connections across workers. Both return
`Result[ParallelReport, ServerError]` and use the [parallel worker limits,
eligibility checks and drain report](actor-http-server.md#parallel-whole-requests).
The compiler also checks that the application message type supports independent
copy and cleanup on a worker. For example, a handler can send a byte list as
`Notice[list[u8]].Message(payload)`. Sending can return `Undelivered.Full` when
the destination mailbox or heap has insufficient room. The connection's home
worker delivers its events in order and resumes any suspended callback.

The factory creates one mutable `Handler[M, E]` per connection. Its callbacks
and helper functions retain their own arithmetic contracts: include escaping
integer arithmetic errors in their declared result errors, independently of the
server's `ServerError` contract.

```text
def receive(self: &mut H, event: Event[M], response: &mut Response,
            context: &mut Context[Notice[M], ServerError]) -> Result[(), E]
```

## Events and stored state

| Event | Meaning |
|---|---|
| `Head(head, target)` | Validated request head and target |
| `Body(bytes)` | Owned decoded body bytes, bounded by the decoder's per-feed budget |
| `Trailers(fields)` | Validated chunked-body trailer fields |
| `End` | The complete request body has arrived |
| `Writable` | Response output progressed; offer previously unaccepted bytes again |
| `Message(value)` | A user `Notice.Message(value)` sent through the actor context |
| `Actor(mail)` | Unconsumed actor readiness, user timer, request/reply or child-exit mail |
| `WebSocket(message, bytes)` | A [WebSocket message](actor-http-sockets.md#exchanging-messages), or its close |
| `Disconnected` | The client of an [event stream](actor-http-sockets.md#streaming-events) went away |
| `Stopping` | One notification when this connection starts draining; finish pending work promptly |

Keep owned byte buffers, numeric state and actor-safe connection objects in
the handler. Text in a head or trailer event is for that callback; copy needed
text into `Bytes` before returning. Events are owned, so the handler decides
what body bytes to retain, consume or drop. Retained application data counts
against the connection's heap budget.

`Context` uses `Notice[M]` as its message type and `ServerError` as its actor
error type. Wrap user messages in `Notice.Message`. Other `Notice` variants
belong to server lifecycle/accounting and are not application commands.
Timer tags below zero are reserved by the server; use nonnegative tags for
application timers. `Event.Actor` preserves the original `Mail`, so existing
[`std.actor.net`](actor-net.md) and [`std.actor.tls`](actor-tls.md) state machines
can consume readiness and timers without reconstructing them.

After a keep-alive response flushes, the idle connection still delivers user
messages and application timers. These callbacks can update handler state.
Wait for the next `Head` before starting another response. If an idle callback
starts a response or returns `Err`, the server closes the connection without
sending or counting another reply.

For an outbound operation, retain a `Dialing` or `Connection` in the handler,
start it from a request callback, and pass its `Event.Actor(mail)` values to
the networking object's `handle` method with the supplied context. This lets the
connection continue receiving events while the outbound operation is pending.
For sequential work, the handler may instead [wait inside the socket
helper](actor.md#waiting-for-socket-io). Its own events queue until the handler
returns. Dependencies that also access files or acquire a contended lock
remain subject to the [blocking-effect check](actor.md#blocking-effects).
Custom child spawning from a connection handler is not supported; the server's
spawn hook is for connection admission. Application timers share a bounded
pool and can return `TimerError.Capacity`.

## Writing responses

| Operation | Contract |
|---|---|
| `start(head)` | Validate and queue an owned response head; `Result[(), ServerError]` |
| `write(source: &[u8])` | Queue part of `source`; returns accepted byte count or `ServerError` |
| `finish()` | Complete framing; a declared length must match; `Result[(), ServerError]` |
| `respond(head, &body)` | Queue and finish one whole response; it must fit |
| `send(status, &content_type, &body)` | Whole response with an automatically encoded head |
| `send_text(status, &text)` | Whole UTF-8 plain-text response |
| `pending()` | Bytes waiting in the application queue, excluding transport/TLS buffers |
| `space()` | Payload space presently available, after framing reserve |
| `is_started()`, `is_done()`, `is_stopping()` | Whether framing began, finished, or shutdown was requested |
| `close_after()` | Disable reuse after this response |
| `hold(held: bool)` | Keep the handler alive without its client; see [Holding a response](#holding-a-response) |
| `disconnected()` | Token that is cancelled if the client leaves during this callback; see [When the client leaves](actor-http-server.md#when-the-client-leaves) |
| `shutdown_server()` | Start server-wide draining; this response gets the shutdown grace period |

All whole-response operations return `Result[(), ServerError]`. `start` and
`respond` consume their heads; a failed call does not return the head for retry.
Byte inputs are borrowed and accepted bytes are copied into the bounded queue.

A successful `write` returns `0 <= count <= len(source)`. A short successful
write is back-pressure. Retain the suffix and resume it on `Writable`; do not
call `finish` until every intended byte was accepted. For an output offset
with `0 <= offset <= body.len()`, adding the accepted count from `body[offset:]`
stays within that same bound. Update the offset only after a successful write.
Do not spin on a zero-byte write. Transport progress drives subsequent events,
and request decoding pauses when response capacity is exhausted. Application
state needs its own bound too: a callback must not keep appending to a separate
buffer while the response is blocked.

`start` accepts a `Content-Length` header, or selects chunked output for
HTTP/1.1 when the length is absent. HTTP/1.0 uses close-delimited output in that
case. Do not supply `Transfer-Encoding` yourself. `respond` supplies the
content length and rejects caller-supplied framing headers. Bodyless statuses
and HEAD obey their framing rules; HEAD consumes offered body bytes without
sending them. Invalid lengths and sequencing return HTTP errors.

A response can begin while request bytes are still arriving. The server keeps
delivering body events under back-pressure, but conservatively closes that
connection after the response rather than reusing it. Finishing a response
before request `End` abandons the unread body and uses bounded lingering close.
For reusable ordinary request/response traffic, finish reading the request
before starting the response.

The server bounds decoder advancement per callback. Actor checkpoints let
other connections run during a long Plenty loop. This connection receives
its next event only after the current callback returns. Keep event handlers
bounded so that reads, writes and timers on the same connection can advance.

To keep a connection open for messages, use a
[WebSocket or event stream](actor-http-sockets.md).

## Holding a response

A connection normally ends as soon as its client is lost, and its handler with
it. Work that must finish either way, such as retrying a message to another
actor, calls `response.hold(True)`. While the response is held:

- Timers and messages reach the handler after the client has gone. It gets no
  event for the loss, but `disconnected()` then returns a cancelled token.
- Nothing changes for a client that is still there. Requests that it has
  already sent wait for this response.

The hold applies once the request has been received whole and until the response
starts. Release it with `hold(False)`, or start the response: if the client has
gone, the connection then ends and counts as failed. The next request on the
connection starts without a hold.

| Limit | Effect on a held response |
|---|---|
| `response_timeout` | Ends the connection and its handler without an event. Zero means no limit |
| `drain_timeout` | Does the same during shutdown, after `Event.Stopping` |
| `write_timeout` | Does the same if an earlier `100 Continue` cannot be sent |
| `capacity` | The connection keeps its place after its client has gone |

Clients that leave can therefore occupy places for as long as the handler holds
its responses. Hold for a short, fixed time.
