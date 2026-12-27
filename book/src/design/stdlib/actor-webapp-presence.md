# std.actor.webapp.presence

A record of who is on a topic, kept in the form that phoenix.js's `Presence`
class reads. One user may be present several times, for example with two tabs.

The module does no input or output. A service passes it requests and elapsed
time, and sends the messages it returns. The service, its timer and its mailbox
are outside this module.

```plenty
import std.actor.webapp.presence
import std.bytes
import std.time
from std.actor.webapp.presence import Output, Presence

def broadcasts(presence: &mut Presence) -> Result[(), AllocError | IoError]:
    presence.tick(&std.time.milliseconds(250u32))
    while Some(output) = presence.next()?:
        match output:
            case Output.Broadcast(topic, event, payload):
                print(std.bytes.to_text(&topic).unwrap(), event, std.bytes.to_text(&payload).unwrap())?
            case _:
                pass
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut presence = std.actor.webapp.presence.presence(std.actor.webapp.presence.limits())?
    # Usually a request from a connection asks for this.
    presence.resync(b"room:1")?
    broadcasts(&mut presence)
```

```output
room:1 presence_state {}
```

## From a request to a message

1. A connection describes a presence with `track`, which checks it, and sends
   the resulting `Track` to the service.
2. The connection sends `Track.renewal()` every third of the lease until it
   untracks the presence.
3. The service gives each request to `Presence.receive`, and sends the output if
   there is one.
4. The service calls `Presence.tick` regularly, then `Presence.next` until it
   returns `Nothing`, and broadcasts each output. It can pause while there are
   no `topics()` and `settling()` is false.

Changes between two ticks are combined. A presence that is untracked and
tracked again in that time causes no message, and changed metadata causes one
message with both a join and a leave. A tick every 250 ms keeps the delay
unnoticeable.

| Function | Result | Purpose |
|---|---|---|
| `track(owner: Address, channel: i64, topic: &[u8], key: &strview, meta: &[u8], max_meta: NonNegative[i64] = 1024)` | `Result[Track, PresenceError]` | Check and encode a presence. `meta` is the text of a JSON object |
| `Track.renewal()` | `Result[Track, AllocError]` | The same presence, to be sent again |
| `limits()` | `Limits` | The default limits |
| `presence(limits: Limits)` | `Result[Presence, AllocError]` | An empty record, for a service that starts |
| `Presence.receive(request: Request)` | `Result[Option[Output], AllocError]` | Apply one request |
| `Presence.tick(elapsed: &Duration)` | `()` | Advance the leases |
| `Presence.next()` | `Result[Option[Output], AllocError]` | The next message to broadcast after a tick |
| `Presence.resync(topic: &[u8])` | `Result[(), AllocError]` | Send the topic's whole state after the next tick |
| `Presence.settling()` | `bool` | Whether clients may still show what an earlier record held |
| `Presence.topics()`, `Presence.entries()` | `i64` | Topics in the record, and presences on all of them |

A presence is identified by its owner, channel, topic and key. Tracking it again
replaces its metadata.

| `Request` | Meaning |
|---|---|
| `Track(Track)` | Add, change or renew a presence |
| `Untrack(owner, channel, topic, key)` | Remove one presence |
| `Watch(owner, channel, topic)` | Send this channel the topic's state |
| `Keep(owner, channel, topic)` | This channel still shows the topic. Repeat it like a renewal after `Watch` |
| `Leave(owner, channel, topic)` | Remove the presences of a channel that ended |
| `Gone(owner)` | Remove the presences of a connection that ended |

| `Output` | Meaning |
|---|---|
| `Push(owner, channel, event, payload)` | Send to one channel |
| `Broadcast(topic, event, payload)` | Send to everybody on the topic |
| `Refused(owner, channel, topic, key, refusal)` | A `Track` was not recorded: `TopicFull` or `ServiceFull` |

Topics, keys and payloads are UTF-8 in `list[u8]`, because actor messages are
copied. The events are `state_event`, `"presence_state"`, and `diff_event`,
`"presence_diff"`.

## Sending in order

phoenix.js replaces what it knows when it receives a `presence_state`, so an old
state that arrives after a newer diff undoes that diff.

- Subscribe the channel to the topic before sending `Watch`. phoenix.js holds
  the diffs that arrive before the state.
- Send outputs in the order in which they are returned.
- If a `Push` cannot be queued, drop it and let the channel send `Watch` again.
- If a `Broadcast` cannot be queued, call `resync`.

## Lost connections and restarts

A presence ends when its lease does, 30 seconds after the last `Track`, even if
the connection never said that it was gone. `tick` counts at most a tenth of the
lease for each call, so a paused process does not end every lease at once.

A new record assumes for half a lease that it replaces one that failed. During
that time a renewal is recorded without a message, since clients already know the
presence. Then every topic's whole state is sent. Presences that were renewed
keep their `phx_ref`, so clients see no change; those that ended with the old
record disappear.

A state sent earlier in this period can lack presences that are not yet
renewed. Clients then miss them until the period ends. It is sent:

- in answer to `Watch`
- after `resync`, when a broadcast could not be queued
- in place of a diff over `topic_bytes`

A topic whose presences all ended with the old record is not in the new one. From
half a lease to one and a half leases after the start, `Keep` for such a topic is
answered with an empty state, so clients see the change at their next renewal.

## Limits

| `Limits` field | Default | Bounds |
|---|---|---|
| `topics` | 1024 | Topics with at least one presence |
| `entries` | 1024 | Presences on a topic |
| `topic_bytes` | 49152 | The size of any payload |
| `total_bytes` | 4194304 | Keys and metadata of all topics |
| `lease` | 30 seconds | Time between renewals; from one second to one day |

A diff larger than `topic_bytes` is replaced by the whole state. A refused change
of metadata keeps the earlier metadata and renews its lease.

Every request searches the topics and the presences of one topic in turn. For
many busy topics, run several services and choose one by topic.

| `PresenceError` | Cause |
|---|---|
| `InvalidTopic` | The topic is over `max_topic_bytes`, 1024 bytes |
| `InvalidKey` | The key is empty or over `max_key_bytes`, 256 bytes |
| `InvalidMeta` | Not a JSON object, nested over 16 levels, a repeated member, or a member named `phx_ref` or `phx_ref_prev` |
| `MetaTooLarge` | The metadata is over `max_meta` bytes |
| `Allocation(AllocError)` | Memory allocation failed |

## Differences from Phoenix.Presence

- The record belongs to one service on one server; it is not replicated.
- Changed metadata has no `phx_ref_prev`, which phoenix.js does not read.
- There is no `fetch` callback. Put what clients should see in the metadata.

## Acknowledgements

The messages and the idea of tracking metadata by key follow
[`Phoenix.Presence`](https://hexdocs.pm/phoenix/Phoenix.Presence.html) (MIT). No
Phoenix code is included.
