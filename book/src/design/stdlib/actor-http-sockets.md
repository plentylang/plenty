# WebSockets and event streams on actors

An [event handler](actor-http-streaming.md) in `std.actor.http.server` can
turn a request into a WebSocket or a stream of Server-Sent Events. The
connection keeps its actor, heap, mailbox and timers, so an idle client costs
no worker thread. Every event entry point supports both, over TCP and TLS, on
one worker or several. The lesson
[Push messages to browsers from actors](../../tutorial/11-concurrency/actor-live-connections.md)
shows a complete program.

Handlers for whole requests cannot keep a connection open; the methods
below return `ServerError.Unsupported` there.

## Accepting a WebSocket

Call `accept_websocket` when handling `Event.Head`:

```text
case Event.Head(head, target):
    if target.path == "/chat":
        rules = std.http.websocket.session.config()
        if response.accept_websocket(&head, &rules)?:
            response.send_message_text("welcome")?
```

It returns `Result[bool, ServerError]`. `False` means the request has been
answered instead and stays an ordinary request: 426 or 400 when it is not a
handshake, 503 while the server stops.

[`Config`](websocket-session.md#configuration) sets the subprotocol and the
largest frame and message received. A message is assembled in the
connection's heap, so keep `max_message` well below `Config.heap_limit`.

A browser sends cookies with a handshake from any site. Compare the `Origin`
field with the origins you expect before accepting:
`std.http.find(&head.headers, "origin")`.

## Exchanging messages

| Method | Contract |
|---|---|
| `send_message(kind, data: &[u8])` | Send one `Kind.Text` or `Kind.Binary` message; text must be UTF-8 |
| `send_message_text(&text)` | `send_message` of text |
| `ping(data: &[u8])` | Send a ping with at most 125 bytes |
| `close_websocket(code=1000, reason="")` | Start the closing handshake after messages already queued |
| `is_open()` | Whether messages or events can be sent |

The sending methods return `Result[(), ServerError]`. Received messages
arrive as `Event.WebSocket(message, bytes)`:

| Message | Bytes |
|---|---|
| `Message.Text`, `Message.Binary` | One whole message; text has been checked as UTF-8 |
| `Message.Close(code)` | The reason |

The server joins fragments, answers pings and discards pongs. A `Close`
carries the client's code, 1005 when it gave none, or 1006 when the
connection was lost. It is the connection's last event and arrives once,
after the messages already received, whichever side closed first. It does not
arrive when the handler fails or traps, or when shutdown is forced.

The server closes the WebSocket itself in these cases:

| Cause | Code |
|---|---|
| The client broke the framing rules | 1002 |
| Text is not UTF-8 | 1007 |
| A frame or message is over its limit | 1009 |
| The handler returned an error | 1011 |
| The server is stopping | 1001 |

A client has five seconds to answer a close, extended while queued output
is moving.

## Streaming events

| Method | Contract |
|---|---|
| `start_sse()` | Start a `text/event-stream` response |
| `start_sse_with(head)` | The same with your `200` head, such as one with CORS fields |
| `send_event(&data, event="", id=Nothing)` | Send one event |
| `send_comment(&text)` | Send comment lines, which clients ignore |
| `send_retry(&span)` | Ask the client to wait this long before reconnecting |
| `finish()` | End the stream |

The two starting methods return `Result[bool, ServerError]`: `False` means
the response is already complete, for `HEAD` and while the server stops. The
rest of the request body is discarded. [`std.http.sse`](sse.md#sending)
defines the fields and their checks.

A reconnecting `EventSource` sends the last id it received. Read it with
`std.http.find(&head.headers, "last-event-id")` and resume after it.

When the client goes away the handler receives `Event.Disconnected`, its
last event. A client that shuts down only its sending side counts as gone.
After `finish()` and the last of the output, the handler receives no more
events.

## Sending from outside the request

The handler receives `Event.Message` for application messages sent to its
actor, and `Event.Actor` for its timers and other actor mail. It can send to
the client from any of them. To push data to a client, send its connection
actor a message.

## Back-pressure

A message or event is queued whole or not at all:

| Error | Meaning |
|---|---|
| `OutputFull` | No room now. `Event.Writable` follows when there is |
| `WebSocket(SessionError.TooLarge)`, `Http(HttpError.BodyTooLarge)` | It can never fit in `pending_output` |

Returning `OutputFull` from the handler ends the connection. For a slow
client, handle the error: keep the message and send it on `Writable`, drop it
or close. Bound anything you keep.

Call `request_writable()` when the handler has more to send but nothing was
refused, for example to send a long list in parts. One `Event.Writable` follows
in a later turn, once at most half of `pending_output` is unsent. That holds
also when nothing is unsent. Several calls before the event count as one, and
outside an open WebSocket or event stream the call does nothing. A handler that
asks again on every `Writable` runs without pause while the client keeps up;
to wait for something else, use a timer.

While more than half of `pending_output` is unsent, the server stops
delivering received messages. A client that sends without reading therefore
fills its own socket buffers instead of the handler's queue.

## Timeouts and shutdown

`response_timeout` does not apply to these connections. `write_timeout` still
ends one whose output is stalled.

`Config.heartbeat` finds clients that vanished without closing. It is 30
seconds by default, and zero disables it. Set it on the configuration after
calling `config()`. A silent WebSocket is sent a ping, and is lost with code
1006 if nothing arrives in the next interval. An event stream is sent an
empty comment, so a lost client shows up as a failed write. No probe is sent
while output is waiting; `write_timeout` covers that case.

When the server drains, the handler receives `Event.Stopping` and may send a
last message or event. The server then closes the WebSocket with 1001 or
finishes the stream.

`Report.requests` counts a WebSocket when it is accepted and an event stream
when it ends. An event stream ended by a handler error counts as a failed
actor instead.

## Limits

- No WebSocket extensions, including `permessage-deflate`.
- WebSocket upgrades need HTTP/1.1; HTTP/2 is not supported.
- Received messages are delivered whole, not as fragments.
- No built-in history: resuming a stream is the handler's job.
