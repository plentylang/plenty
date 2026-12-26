# Live web applications on actors

Many browsers connected to actors, topics that broadcast to them, presence,
and server-rendered pages that update in place. The model is
[Phoenix](https://www.phoenixframework.org/). This page fixes the interfaces
between the parts; each part's reference page is authoritative once it lands.

## Modules

| Module | Contents |
|---|---|
| `std.actor.http.server` | Application services beside the connections |
| `std.actor.pubsub` | Topics on one stage; no HTTP dependency |
| `std.actor.webapp` | Configuration, routes, channels, serving |
| `std.actor.webapp.wire` | Channel message encoding, without I/O |
| `std.actor.webapp.token` | Signed, expiring tokens |
| `std.actor.webapp.presence` | Who is on each topic |
| `std.actor.webapp.live` | Live pages |
| `std.template` | Segmented rendering and differences |

PubSub and segmented templates are useful alone, so they sit outside
`webapp`. Dependencies point from `webapp` to them, never back.

## Constraints that shape the design

- A process has at most 1,024 actor heaps and a server at most 1,000
  connections. A channel is therefore state inside its connection's actor,
  not an actor of its own. An error returned by a channel ends that channel;
  a trap ends the socket, and the client reconnects and rejoins.
- A node cannot hold `str`, so application state that outlives a callback
  keeps text in `Bytes`. Callbacks still receive ordinary `str` and `Json`.
- A stage has one message type, copied per receiver. Mailboxes are bounded.
- A restarted actor keeps its address and loses its state.

## Services

A program starts a fixed number of services when the server starts. Each is a
supervised child of the acceptor, restarted in place, so its address stays
valid. Every service and connection factory receives the list of service
addresses. Connections are admitted after all services have started. If a
service exceeds its restart limit, serving ends with an error. During a drain,
services outlive the connections. Services work on serial and parallel
servers, with and without TLS and a blocking pool.

## PubSub

Topics are divided by hash among a fixed number of shard services. The
stage's message type is `Packet[P]`, where `P` is the application payload:
subscription commands, publications, deliveries, and direct messages.

- Order is promised per publisher and topic only. Delivery is at most once.
- A publisher never waits. A full subscriber misses the message; the drop is
  counted, and the subscriber learns that it missed messages.
- A subscriber that has gone is removed at the next delivery.
- Fan-out runs in bounded slices, so a large topic cannot hold a worker.
- A publisher can exclude one address, for broadcasts to everyone else.
- A restarted shard has no subscribers. Subscribers detect this and
  subscribe again, without a burst that overflows the shard's mailbox.

## Channels

The wire format is Phoenix's version 2: JSON text
`[join_ref, ref, topic, event, payload]`, and its binary frames. The published
`phoenix.js` client works unchanged. The reserved events are `phx_join`,
`phx_leave`, `phx_reply`, `phx_error`, `phx_close`, and `heartbeat` on topic
`phoenix`. A reply's payload is `{"status": "ok" | "error", "response": {}}`.

The application supplies one channel type, usually an enum, and a factory that
maps a topic to a channel or refuses it. A channel has callbacks for join,
an incoming event, an application message, and leaving. Its socket argument
can push, reply, broadcast, broadcast to others, and read the connection's
verified identity.

## Live pages

A page is a state type with callbacks for mounting, events and messages, and
one that returns the template context as `Json`. The first request renders
ordinary HTML. The client then joins topic `lv:<id>` with the page's signed
token, and the server sends differences.

A rendered template is a tree. `value` is escaped text, a node or a list:

| Form | Meaning |
|---|---|
| `{"s": [text...], "d": [value...]}` | Node: static text around dynamic values |
| `{"s": [text...], "e": [[value...]...]}` | List: one row of values per item |
| `{"p": {"<index>": change}}` | Change some values of a node |
| `{"n": length, "r": {"<row>": {"<index>": change}}, "a": [[value...]...]}` | Change a list: its new length, changed rows, appended rows |

A `change` is a `value` that replaces the old one, or a `p` or `n` form. `r`
and `a` may be absent. `s` always has one more entry than its values.

| Channel event | Direction | Payload |
|---|---|---|
| `phx_join` | client | `{"session": token, "url": text}`; the reply is `{"rendered": node}` |
| `event` | client | `{"type": "click" \| "change" \| "submit" \| "key", "event": name, "value": object}`; the reply is `{"diff": change}`, or `{}` |
| `diff` | server | `{"diff": change}` |
| `redirect` | server | `{"to": path}` |

The page root is `<div data-live="<id>" data-session="<token>">`. Elements
bind events with `data-live-click`, `data-live-change`, `data-live-submit` and
`data-live-key`, whose value is the event name. `data-value-<name>` attributes
become the click's `value`. The checked template engine already accepts
`data-` attributes. The document shell and script tags come from `webapp`, not
from a template, and need no inline script.

## Security

- A socket is refused unless its `Origin` matches the request's host or a
  configured origin.
- Tokens carry a purpose and an expiry, and are compared in constant time.
- Every join is authorized by the application's factory or `join`.
- Topics per socket, message size, and events per interval are bounded.
- Dynamic values are escaped by position in full renders and differences.

## Not in this version

Clustering between machines, uploads, nested live components, code reload,
and a project generator.
