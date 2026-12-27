# Live web applications on actors

Many browsers connected to actors, topics that broadcast to them, presence,
and server-rendered pages that update in place. The model is
[Phoenix](https://www.phoenixframework.org/). This version is
[delivered](../completed-work/libraries.md#live-web-applications); the
reference pages are authoritative, and this page records why the parts are
shaped as they are.

## Modules

| Module | Contents |
|---|---|
| [`std.actor.http.server`](../design/stdlib/actor-http-services.md) | Application services beside the connections |
| [`std.actor.pubsub`](../design/stdlib/actor-pubsub.md) | Topics on one stage; no HTTP dependency |
| [`std.actor.webapp`](../design/stdlib/actor-webapp.md) | Configuration, channels, services, serving |
| [`std.actor.webapp.wire`](../design/stdlib/actor-webapp-wire.md) | Channel message encoding, without I/O |
| [`std.actor.webapp.token`](../design/stdlib/actor-webapp-token.md), [`session`](../design/stdlib/actor-webapp-session.md), [`origin`](../design/stdlib/actor-webapp-origin.md) | Who a client is, and which pages may connect |
| [`std.actor.webapp.presence`](../design/stdlib/actor-webapp-presence.md) | Who is on each topic |
| [`std.actor.webapp.site`](../design/stdlib/actor-webapp-site.md), [`page`](../design/stdlib/actor-webapp-page.md), [`reply`](../design/stdlib/actor-webapp-reply.md), [`assets`](../design/stdlib/actor-webapp-assets.md) | Ordinary requests, page shells and scripts |
| [`std.actor.webapp.live`](../design/stdlib/actor-webapp-live.md) | Live pages |
| [`std.template`](../design/stdlib/template-segments.md) | Segmented rendering and differences |

PubSub and segmented templates are useful alone, so they sit outside
`webapp`. Dependencies point from `webapp` to them, never back.

## Constraints that shape the design

- A process has at most 1,024 actor heaps and a server at most 1,000
  connections. A channel is therefore state inside its connection's actor,
  not an actor of its own. An error returned by a channel ends that channel;
  a trap ends the socket, and the client reconnects and rejoins.
- A message between actors cannot hold `str` or `Bytes`, so text travels as
  `list[u8]`.
- A stage has one message type, copied per receiver. Mailboxes are bounded.
- A restarted actor keeps its address and loses its state.

## Decisions

| Decision | Reason |
|---|---|
| Services are supervised children of the acceptor, restarted in place | Their addresses stay valid, so connections need no registry |
| Connections are admitted after all services start, and services outlive them in a drain | No handler meets a missing service |
| Topics are hashed onto a fixed number of shard services | One actor orders each topic, and more shards add capacity |
| A publisher never waits; a full subscriber misses the message and learns of it | One slow client cannot delay the others |
| Fan-out runs in bounded slices | A large topic cannot hold a worker |
| Channels use Phoenix's version 2 format | The published `phoenix.js` works without changes |
| Live pages have their own difference format and client, over channels | Phoenix LiveView's format follows its own template engine and is not a public interface |
| Page shells and script tags come from `webapp`, not a template | Pages need no inline script, so a strict content security policy works |
| Every join is authorized; a client without an identity is refused outside allowed prefixes | Forgetting the check fails closed |

### Logging out

A logout must not report success while a socket of that identity can stay open
unnoticed. Three cases break a simple broadcast: a shard that failed has
forgotten its subscribers, a shard's mailbox can be full, and a socket's
mailbox can be full.

- The shard, not the publisher, confirms that every subscriber it knows has the
  disconnect. Until then the HTTP reply is held; without confirmation it is a
  `503`.
- A shard that replaced a failed one confirms nothing for 21 seconds.
- A socket that gets no answer from its shard for 20 seconds closes itself, so
  none outlives that time unknown to the new shard.

A `200` therefore means that each open socket has the disconnect queued.
[Logging out](../design/stdlib/actor-webapp-logout.md) states what the
application still has to do. The checks cost about 0.5% of a core for each
1,000 identified clients.

## Not in this version

Clustering between machines, uploads in live pages, nested live components,
code reload, and a project generator. The [backlog](../backlog.md) (B102) lists
the scheduled extensions.
