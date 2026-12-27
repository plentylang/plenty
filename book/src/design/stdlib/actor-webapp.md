# std.actor.webapp

Web applications with Phoenix channels on the
[actor HTTP server](actor-http-server.md). Clients join topics over one
WebSocket; ordinary requests go to the application's pages. Phoenix's own
JavaScript client, `phoenix.js`, works with it.
[Build a chat room with channels](../../tutorial/11-concurrency/chat-channels.md)
introduces it step by step.

In this application a member may join the topic of their own account. Other
code notifies them by publishing a `Note`:

```plenty build
import std.actor.webapp
import std.actor.webapp.reply
import std.actor.webapp.token
import std.bytes
import std.net
import std.secrets
from std.actor.http.server import ServerError
from std.actor.webapp import Event, Join, Socket, SocketError
from std.actor.webapp.reply import Reply
from std.actor.webapp.site import Request
from std.actor.webapp.wire import Payload
from std.bytes import BytesError
from std.json import Json
from std.sync import CancellationToken

# What channels send each other. Text travels as list[u8].
pub enum Note:
    Text(list[u8])

type AccountError = AllocError | BytesError | SocketError

pub class Account:
    # Authorizes the topic: the factory below does not see the identity.
    pub def join(self: &mut Account, payload: &Payload, socket: &mut Socket[Note]) -> Result[Join, AccountError]:
        match socket.identity():
            case Some(member):
                own = f"account:{member.to_text()?}"?
                Ok(Join.Accept if socket.topic()? == own else Join.Refuse("unauthorized"))
            case Nothing:
                Ok(Join.Refuse("unauthorized"))

    pub def receive(self: &mut Account, event: Event[Note], socket: &mut Socket[Note]) -> Result[(), AccountError]:
        match event:
            case Event.Incoming("notify", Payload.Json(Json.Text(text))):
                note = Note.Text(list(text.as_bytes())?)
                socket.publish(&socket.topic()?, note)?
                socket.reply(&Json.Null)?
            case Event.Message(Note.Text(data)):
                socket.push("note", &Json.Text(std.bytes.to_text(&data)?))?
            case Event.Incoming(_, _):
                socket.reply_error("unknown event")?
            case _:
                pass
        Ok(())

pub class App:
    pub def answer(self: &mut App, request: &Request) -> Result[Reply, ServerError]:
        std.actor.webapp.reply.not_found()

    pub def channel(self: &mut App, topic: str) -> Result[Option[Account], AllocError]:
        Ok(Some(Account()) if topic.startswith("account:") else Nothing)

    pub def duplicate(self) -> Result[App, AllocError]:
        Ok(App())

type AppError = ServerError | std.net.NetError | std.secrets.SecretsError | std.actor.webapp.token.TokenError

def main() -> Result[(), AllocError | AppError]:
    keys = std.actor.webapp.token.keys(&std.secrets.token_bytes(32)?)?
    settings = std.actor.webapp.config(keys, "socket")?
    listener = std.net.listen(&std.net.loopback_v4(4000u16), 64)?
    stop = CancellationToken()?
    drop(std.actor.webapp.serve(listener, Nothing, App(), settings, &stop)?)
    Ok(())
```

`token_bytes` makes a new secret at every start, which logs everybody out: a real
application loads a fixed one.

## Serving

| Function | Application |
|---|---|
| `serve(listener, tls, app, settings, stop)` | An `Application`: pages and channels |
| `serve_with_services(listener, tls, app, settings, stop, pool)` | A `Staffed`: also runs [services](actor-webapp-services.md) |
| `serve_host(listener, tls, host, settings, stop, pool)` | A `Host`: handles the server's events itself, for uploads and streams |
| `serve_parallel`, `serve_with_services_parallel`, `serve_host_parallel` | The same on several threads, with `workers: i64` after `stop` |

`tls` is `Option[ServerConfig]` and `pool` is `Option[&Pool]`, for
[blocking work](actor-webapp-services.md#files-and-databases). They return the actor HTTP server's
`Report` or `ParallelReport`, and fail with `ServerError`: `InvalidConfig` for
settings that contradict each other.
Cancelling `stop` closes sockets with 1001 and ends the server within twice
`server.drain_timeout`. The server runs on Linux.

For a site served over HTTPS, here or by a proxy, also refuse its `http` pages
with [`SameHost.HttpsOnly`](actor-webapp-origin.md#the-requests-own-host).

| `Application` method | Purpose |
|---|---|
| `answer(self: &mut, request: &Request) -> Result[Reply, PE]` | Every request but the socket's, as in [`Site`](actor-webapp-site.md) |
| `channel(self: &mut, topic: str) -> Result[Option[C], CE]` | A new channel for a topic; `Nothing` refuses it |
| `duplicate(self) -> Result[Self, AllocError]` | A copy, made twice for each connection and once for each service start |

`duplicate` should only copy. Prepare templates, keys and routes before
`serve`, so that a connection repeats none of that work. Several kinds of
channel go into one class or enum that dispatches.

### A Host

Write a `Host` only if a page must stream, receive an upload in parts, or wait
for a job or a service. It implements every method:

| `Host` method | Purpose |
|---|---|
| `receive(self: &mut, event, response: &mut Response, context: &mut Context[Notice[Traffic[P]], ServerError]) -> Result[(), HE]` | Every `Event[Traffic[P]]` of the [HTTP server](actor-http-streaming.md) that does not belong to a channel socket |
| `channel`, `service`, `duplicate` | As in a `Staffed` |
| `attached(self: &mut, pool: PoolKey) -> ()` | Called before the first event if there is a pool. Keep the key for `context.submit_blocking` |
| `disconnects(self: &mut) -> Option[list[Bytes]]` | Called after each `receive`: identities to [log out](actor-webapp-logout.md) |
| `settled(self: &mut, accepted: bool, response: &mut Response) -> Result[(), HE]` | Whether those disconnects were accepted. Send the reply now |

A [`Replies`](actor-webapp-reply.md#in-your-own-handler) provides the last two:
return its `disconnects()`, and pass `settled` on. A `Host` that logs nobody out
returns `Nothing` and `Ok(())`. Nothing checks the origin of a `Host`'s requests
for you: before a request changes anything, compare the result of
[`Origins.check`](actor-webapp-origin.md) with `Verdict.Allowed`.

## Channels

A channel is a value inside its connection's actor. One connection holds every
topic its client joined, and handles one event at a time, so a channel needs no
locks and must not block.

| `Channel` method | Purpose |
|---|---|
| `join(self: &mut, payload: &Payload, socket: &mut Socket[P]) -> Result[Join, E]` | Decide whether this client may use the topic |
| `receive(self: &mut, event: Event[P], socket: &mut Socket[P]) -> Result[(), E]` | Handle one event |

**Authorize every topic in `join`.** `channel` only says which topics exist.

| `Join` | Reply to the client |
|---|---|
| `Accept`, `Reply(json)`, `Encoded(bytes)` | `ok`, with an empty object or this response |
| `Refuse(text)`, `RefuseWith(json)` | `error`, with `{"reason": text}` or this response |

A refused or failed join leaves nothing behind: its pushes and subscriptions
are dropped. Pushes of an accepted join follow the reply, and no broadcast
arrives before it.

| `Event[P]` | Meaning |
|---|---|
| `Incoming(name, payload)` | The client pushed an event |
| `Message(P)` | Published to a subscribed topic, or sent by a service |
| `Writable` | There is room again after `SocketError.Full` |
| `Missed` | Messages were lost; only after `handle_missed` |
| `Unsent` | A publication, `send` or `disconnect` was dropped |
| `Untracked(key)` | The presence service had no room for this presence |
| `Closing` | The client left, joined again or disconnected. The last event |

An `Err` from `receive` ends that channel with `phx_error`, and `phoenix.js`
joins again. An `Err` from `join` answers `join crashed`. A trap ends the whole
connection.

## Socket

| Method | Purpose |
|---|---|
| `identity()`, `session()` | Who the client is: `Option[&Bytes]`, `Option[&Session]` |
| `topic()` | This channel's topic |
| `channels(prefix)` | How many of this socket's topics start with `prefix` |
| `push(event, &json)` | Send an event to this client |
| `reply(&json)`, `reply_error(reason)`, `reply_error_with(&json)` | Answer the `Incoming` event, once |
| `take_request()`, `set_request(ref)` | Answer in a later event: keep what the first returns, and pass it to the second before replying |
| `broadcast(event, &json)`, `broadcast_others(event, &json)` | Send to every client on this topic, or all but this one |
| `publish(topic, message, others=False)` | Send a `P` to every channel and service subscribed to `topic` |
| `publish_post(topic, post, others=False)` | Send clients a frame made once by `frame(&topic, &event, &payload)` or `frame_encoded`, which fail with `WireError` |
| `subscribe(topic)`, `unsubscribe(topic)` | Receive `Message` for another topic. Its broadcasts to clients are ignored |
| `send(service, message)` | Send a `P` to a service |
| `track(key, &meta)`, `untrack(key)`, `watch_presence()` | [Presence](#presence) |
| `disconnect(identity)` | [Close every socket of an identity](actor-webapp-logout.md) |
| `has_room()` | Whether one more publication or `send` fits |
| `largest_payload()` | Bytes of JSON that fit one frame |
| `handle_missed()` | Receive `Missed` instead of ending |
| `report(what)` | Write a line for the operator |

`push_encoded`, `reply_encoded` and `broadcast_encoded` take bytes that the
caller guarantees are one JSON value. `push_binary` and `reply_binary` send
binary frames.

`P` is copied between actors, so it cannot hold `str` or `Bytes`. Send text as
`list[u8]`: `list(text.as_bytes())?` makes it, and `std.bytes.to_text(&data)?`
reads it.

Publications from one connection to one topic arrive in order, at most once. A
message published while nobody listens is gone.

## When messages do not fit

Every queue is bounded, and none makes another client wait.

| What does not fit | Result |
|---|---|
| A `push` or `reply` in the client's output queue | `SocketError.Full`; nothing was sent, and `Writable` follows |
| A publication or `send` in the connection's own queue, `max_tasks` | The same |
| A frame that can never fit | `SocketError.TooLarge` |
| A publication or `send` in another actor's mailbox | Tried for a second, then dropped with `Unsent` |
| A broadcast for a client that reads too slowly | Lost for that client: its channel ends with `phx_error`, or receives `Missed` after `handle_missed` |
| Any write for `server.write_timeout`, 10 s | The connection is closed |

Returning `SocketError.Full` from `receive` ends the channel, so use `?` where
joining again is a good recovery. Otherwise keep the state, and send its latest
value at `Writable`. After `Missed`, send the client the current state. After
`Unsent`, do the same through a service or let the client repeat its request;
the event does not say what was dropped.

`phoenix.js` joins again one second after each `phx_error`, since a successful
join resets its longer delays. A client that is always too slow first has to
read what was already queued, which limits how often it starts again. If joining
sends much state, use `handle_missed` and send less.

## Identity

`config(keys, purpose)` verifies the [token](actor-webapp-token.md) that a page
passes as `authToken`:

```js
const socket = new Phoenix.Socket("/socket", { authToken: token });
```

Use `authToken`, not `params: { token }`: parameters are part of the URL, which
proxies log. The framework logs neither.

| Handshake | `identity()` |
|---|---|
| A valid token | The token's whole payload |
| No token, and a valid session with `settings.sessions` set | The [session's](actor-webapp-session.md) identity |
| An authentic token that has expired | As without a token. If that gives `Nothing`, the page can ask for a new one |
| Neither | `Nothing` |
| A valid token and a valid session with different identities | The handshake is refused |
| A malformed or altered token, or one for another purpose | The handshake is refused |

A client without an identity can join only topics that start with a prefix given
to `allow_anonymous`. For any other it reads `unauthorized`, whether or not the
topic exists.

`settings.origins` names the pages that may open the socket and post forms; the
default is the server's own host. The browser sends a session cookie with every
handshake, even one that another site's page starts. **If you turn the
[origin check](actor-webapp-origin.md) off and use sessions, any site can open a
socket as your visitor, read what it receives and act for them.** A token given
to the page has no such risk.

### Logging out

An open socket keeps its identity after a logout.
[`Reply.disconnect`](actor-webapp-logout.md) closes every socket of an identity
and reports success only if that is certain. Channels and services can
disconnect an identity too, without that certainty.

## Presence

`track(key, &meta)` shows this client on the topic, and `phoenix.js`'s
`Presence` class keeps the list in the browser. `watch_presence` sends the list
without adding to it. Everybody on the topic receives the changes.

A presence ends with `untrack` or its channel. After a lost machine, or a trap
in the connection, it stays until its lease ends, 30 seconds by default.
`settings.presence` holds the [limits](actor-webapp-presence.md#limits), and
`Nothing` turns the service off.

## Services

A channel has no timers, shares no memory with other connections and must not
block. Shared state, repeated work, files and databases belong in a
[service](actor-webapp-services.md): one actor that runs beside the connections
and exchanges messages with channels.

## Limits

| `Config` field | Default | Beyond it |
|---|---|---|
| `max_message` | 65536 bytes | The socket closes with 1009. `phoenix.js` connects and joins again |
| `max_values` | 1024 JSON values in a payload | The message is answered with an error |
| `max_events` per `interval` | 500 per 5 s | Closes with 1008. A join counts as four, so allow more than four times the topics that a page joins |
| `max_topics` | 100 joined topics | The join is refused: `too many channels joined` |
| `max_subscriptions` | 128 per socket or service | `SocketError.TooManySubscriptions` |
| `max_tasks` | 64 waiting publications | `SocketError.Full` |
| `max_tracks` | 16 presences per socket | `SocketError.TooManyTracks` |
| `idle` | 60 s without a joined topic | Closes with 4000; heartbeats do not count |
| `mailbox` | 256 messages per connection | Broadcasts are lost, as for a slow client |
| `max_body` | 65536 bytes | `413` |
| `shards` | 1 actor distributing publications | |
| `shard_topics`, `shard_subscriptions` | 16384 and 65536 per shard | The shard refuses the topic, and the channel ends with `phx_error` |
| `service_timers` | 64 per service | `SocketError.TooManyTimers` |
| `service_jobs` | 16 per service | `BlockingError.Capacity` |

Malformed messages close the socket with 1008. A topic has at most 255 bytes.
`server` is the [HTTP server's configuration](actor-http-server.md), with two
other defaults and one more rule:

- `server.pending_output`, 264 KiB, is what may wait for one slow client. 256
  such clients use about 66 MiB. Lower it if your messages are small; the
  minimum is 16 KiB.
- `server.heap_limit`, 8 MiB, bounds each connection, so 256 connections can
  use 2 GiB at worst. `channel_heap` and `channel_payload` state what your
  channels need, and `serve` refuses settings with less.
  [Live pages](actor-webapp-live.md) set both.
- `server.response_timeout` must be `0`, which turns it off, or at least 3
  seconds. `serve` refuses other values with `ServerError.InvalidConfig`,
  because a [logout's reply](actor-webapp-logout.md) can wait for about two
  seconds.

An identified socket also subscribes to its identity, so that it can be
disconnected. If that is refused or may have lost something, the socket closes
with 1013 and `phoenix.js` connects again. This has consequences:

- A shard with no topics left refuses every identified socket. At the defaults,
  about 164 sockets with 100 topics each are enough. Do not let one client join
  arbitrary topics.
- After a shard fails, its identified sockets close and reconnect, usually
  within nine seconds and always within 21. Anonymous ones get `phx_error` and
  join again.
- A shard so busy that it answers none of a socket's checks for 20 seconds
  loses that identified socket too, since a disconnect might not reach it.

## Failures for the operator

The server writes a line to standard error when a callback fails, a message is
dropped or a disconnect is lost, and for `Socket.report` and `Bus.report`. Give
`report` fixed text, never a client's data; 200 bytes are used.

One connection or service writes at most 5 lines in 10 seconds and the server
50, then a count of the rest. `settings.warnings = False` turns the lines off.

**Something must always read standard error.** The runtime also reports each trap
there, whatever `warnings` is, and waits until the line is written. If standard
error is a full pipe that nobody reads, one trap stops every connection on its
thread until somebody reads it. A file has no such problem.

- Lines that wait at shutdown can be lost, and a failure of the service that
  writes them is not reported.
- If the pipe is full, the server's own lines are dropped. Two things can block
  this service and shutdown until someone reads: another process that fills the
  same pipe at the wrong moment, and a terminal that nobody reads, such as that
  of a lost `ssh` session.
- The server also runs without a standard error; lines are then dropped.

## Differences from Phoenix

- Only serializer version 2 is supported, which current `phoenix.js` uses, and
  only the WebSocket transport.
- A join without a `join_ref` closes the socket with 1008.
- Channels of one socket share an actor. Phoenix gives each its own process, so
  there a crash ends only that channel, and here a trap ends the socket.
- A channel has no timers and no `intercept`.
- Topics belong to one server and are not distributed between machines.

## Acknowledgements

The protocol and the behaviour of channels follow
[Phoenix](https://github.com/phoenixframework/phoenix), by Chris McCord and
contributors, under the MIT license. The server side contains no Phoenix code.
[`std.actor.webapp.assets`](actor-webapp-assets.md) includes Phoenix's
JavaScript client, `phoenix.js`, under the same license.
