# Logging out of a web application

An open socket of a [`std.actor.webapp`](actor-webapp.md) server keeps its
identity after a logout. These close every socket of an identity, on all
workers:

| Method | For | If it cannot be done |
|---|---|---|
| `Reply.disconnect(identity)` | A logout request | The client receives `503` |
| `Socket.disconnect(identity)` | A channel | Often `Event.Unsent`, but it can be lost without a word |
| `Bus.disconnect(identity)` | A service | Often `BusEvent.Unsent(Nothing)`, but it can be lost without a word |

`identity` is the bytes that `Socket.identity` gives a channel.

Each socket first handles the messages that reached its queue before the
disconnect. Then it receives nothing more, and closes with 4001 a second later.
Usually its queue is empty and it stops at once. With slow handlers and many
messages waiting it can go on for seconds, at most about 20.

**Use `Reply.disconnect` where a socket must not stay open.** The other two are
lost if a topic shard fails before it handles them.

```plenty fragment
mut out = std.actor.webapp.reply.see_other("/")?
out.disconnect(member)?
```

## What the reply promises

The server sends the reply once every open socket of the identity has the
disconnect in its queue. **That does not mean that they have stopped.** Each is
sure to close: normally a second later, and within 21 seconds if it is far
behind or a topic shard fails at that moment.

Otherwise the client receives a plain `503` instead of the reply and its fields.
The visitor keeps the cookie, so let them try again.

| Cause of a `503` | Lasts |
|---|---|
| The topic shard that passes the disconnect on had no room for a second, or did not confirm it within another | Until the load falls |
| That shard restarted after a failure and does not know all sockets yet | 21 s |
| A socket of the identity has no room in its queue | Until it catches up or closes; [longer if somebody wants it to](#when-a-logout-keeps-failing) |
| The server is shutting down | |

After a `503`, some or all of the sockets may have been closed. While a shard is
so overloaded that its queue takes over a second, logouts receive `503` although
their sockets usually do close. More `shards` help.

- Normally the wait is one exchange of messages between actors. It is at most
  about two seconds, so `server.response_timeout` must be `0` (off) or at least
  3 seconds. A shorter `drain_timeout` can end the wait at shutdown.
- A client that leaves, or a reply that cannot be sent, does not stop the
  disconnect.
- The connection serves nothing else while it waits, and keeps its place in
  `server.capacity` even if its client has gone. While a shard is overloaded, a
  client that sends many logouts and leaves can use up `capacity` for those two
  seconds. Limit the rate of logouts, as of any request, in the proxy.
- One reply can disconnect at most 16 identities. If `answer` returns an error,
  it disconnects nobody.

## When a logout keeps failing

Somebody else who has the visitor's cookie or token can make logouts fail for
as long as they like: they open sockets, keep their queues full, and connect
again when they are closed. This needs a slow handler that clients can trigger,
and is easiest with a small `mailbox`. The visitor's own sockets still close,
but the browser keeps its cookie, which matters on a shared computer.

So offer a second way out after a `503`: a request whose reply deletes the
[session cookie](actor-webapp-session.md) and does not call `disconnect`. It
always succeeds, and says nothing about other open sockets. Do not make it the
first choice, since the visitor cannot repeat the logout without the cookie.

## What a disconnect does not do

- **It revokes nothing.** A cookie or token that is still valid opens a new
  socket. To keep somebody out, refuse them in `join`.
- The browser drops its cookie when the logout's reply arrives. A reply that
  takes over a second lets a page connect again with the old one.
- It compares whole identities. Tokens for one member that differ, for example
  by a device name, are different identities.
- A socket whose handshake is in progress when the logout arrives usually stays
  open, even if its client learns of the open socket before the logout's reply.
- A `Socket.disconnect` that is waiting for room is tried once more when its
  socket closes. If that fails there is only a line for the operator, and after
  a trap not even that. The same holds for a service that fails.
