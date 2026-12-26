# `std.actor.pubsub`

Topics on one actor stage. An actor subscribes to a topic by name and receives
what others publish there. Subscribers and publishers need not know each other.

A fixed number of shard actors hold the subscriptions, and a hash of its name
places each topic on one of them. The module does not depend on HTTP; the usual
place for shards is among the [services of an HTTP server](actor-http-services.md).

## A chat server

What one WebSocket sends, every other WebSocket on the same path receives.

```plenty build
# A chat room for each path: what one WebSocket sends, the others receive.
import std.actor.http.server
import std.actor.pubsub
import std.http
import std.http.websocket.session
import std.net
import std.bytes
from std.actor import Context, Mail
from std.actor.http.server import Event, Notice, Response, ServerError, ServiceEvent, Services
from std.actor.pubsub import Client, Packet, PublishError, PubSubError, Shard, Subscription
from std.http.websocket.session import Message
from std.sync import CancellationToken

type AppError = AllocError | std.http.HttpError | std.bytes.BytesError | PubSubError | ServerError

# What actors send each other.
pub enum Post:
    Room(Packet[str])

def wrap(packet: Packet[str]) -> Notice[Post]:
    Notice[Post].Message(Post.Room(packet))

pub class Rooms[W]:
    pub shard: Shard[str, W]

    pub def started(self: &mut Rooms[W], context: &mut Context[Notice[Post], ServerError]) -> Result[(), AppError]:
        self.shard.started(context)?
        Ok(())

    pub def receive(self: &mut Rooms[W], event: ServiceEvent[Post], context: &mut Context[Notice[Post], ServerError]) -> Result[(), AppError]:
        match event:
            case ServiceEvent.Message(Post.Room(packet)):
                self.shard.receive(packet, context)?
            case ServiceEvent.Actor(Mail.Timer(timer)):
                drop(self.shard.timer(timer, context)?)
            case _:
                pass
        Ok(())

pub class Guest[W]:
    pub client: Client[str, W]
    pub room: Option[Subscription]

    pub def receive(self: &mut Guest[W], event: Event[Post], response: &mut Response, context: &mut Context[Notice[Post], ServerError]) -> Result[(), AppError]:
        match event:
            case Event.Head(head, target):
                if response.accept_websocket(&head, &std.http.websocket.session.config())?:
                    self.room = Some(self.client.subscribe(target.path.as_bytes(), context)?)
            case Event.WebSocket(Message.Text, data):
                text = data.to_text()?
                match self.room:
                    case Some(room):
                        match self.client.topic(room):
                            case Some(topic):
                                match self.client.publish(&topic[:], &text, self.room, context):
                                    case Ok(_):
                                        pass
                                    case Err(PublishError.Full):
                                        response.send_message_text("busy, try again")?
                                    case Err(_):
                                        response.send_message_text("not sent")?
                            case Nothing:
                                pass
                    case Nothing:
                        pass
            case Event.Message(Post.Room(packet)):
                match self.client.receive(packet, context)?:
                    case Some(std.actor.pubsub.Event.Subscribed(_)):
                        response.send_message_text("joined")?
                    case Some(std.actor.pubsub.Event.Message(_, text)):
                        response.send_message_text(&text)?
                    case Some(std.actor.pubsub.Event.Missed(_, count)):
                        response.send_message_text(&f"missed {count}"?)?
                    case _:
                        pass
            case Event.Actor(Mail.Timer(timer)):
                drop(self.client.timer(timer, context)?)
            case Event.WebSocket(Message.Close(_), _) | Event.Disconnected:
                self.client.close(context)
            case _:
                pass
        Ok(())

pub class Chat[W]:
    pub wrap: W

    pub def service(self, index: i64, known: &Services) -> Result[Rooms[W], AppError]:
        shard = std.actor.pubsub.shard[str, W](copy(&self.wrap)?, &std.actor.pubsub.settings())?
        Ok(Rooms[W](shard))

    pub def connection(self, known: &Services) -> Result[Guest[W], AppError]:
        client = std.actor.pubsub.client[str, W](&known.addresses, copy(&self.wrap)?, &std.actor.pubsub.settings(), 0u64)?
        Ok(Guest[W](client, Nothing))

    pub def duplicate(self) -> Result[Chat[W], AllocError]:
        Ok(Chat[W](copy(&self.wrap)?))

def main() -> Result[(), AllocError | std.net.NetError | ServerError]:
    listener = std.net.listen(&std.net.loopback_v4(8787u16), 16)?
    config = std.actor.http.server.config()
    # One for each of 256 connections, and two for each shard.
    mut services = std.actor.http.server.service_config(2)
    services.timers = 260
    services.connection_mailbox = 64
    stop = CancellationToken()?
    drop(std.actor.http.server.serve_application(listener, Nothing, Chat(wrap), &services, &config, &stop, Nothing, Nothing)?)
    Ok(())
```

## What is promised

- Subscribers receive one publisher's messages on one topic in the order it
  sent them. There is no order between topics or between publishers.
- Each subscription receives a message at most once. Messages published before
  `Subscribed` can be missed, and there is no history.
- A publisher never waits for subscribers. A subscriber without room in its
  mailbox misses the message, the others receive it, and the subscriber learns
  from `Missed` that it lost some.
- A subscriber that has stopped is removed at the next delivery to it.
- When a shard restarts its subscriptions are gone. Clients notice and
  subscribe again; see [Lost messages and restarts](#lost-messages-and-restarts).

## Joining a stage

The stage's message type carries packets. For a payload type `P`, give the
application's message enum a variant holding `Packet[P]`, and write a named
function `wrap` that turns a packet into the stage's message. `P` travels
between actors, so it holds text as `str` or `list[u8]` and cannot hold
`Bytes`.

`W` stands for the type of `wrap`. Give a class that holds a `Shard` or a
`Client` a type parameter for it, as `Rooms[W]` does above.

| Function | Result |
|---|---|
| `settings()` | `Settings` with the defaults |
| `shard[P, W](wrap, &settings)` | `Result[Shard[P, W], AllocError]` |
| `client[P, W](&shards, wrap, &settings, seed)` | `Result[Client[P, W], PubSubError]`; `NoShards` for an empty list |
| `publish(&shards, &wrap, topic, &message, exclude, context)` | `Result[(), PublishError]`: publishes without a client, for example from a service. `exclude` is an `Option[Address]` that receives nothing |

`shards` lists every shard, in the same order for all clients and publishers.
Give shards and clients the same settings. `seed` spreads the times at which
clients check their shards. Any value will do, because the time of creation is
mixed in.

Reserve one timer for each client and two for each shard. Their tag is 0.

## `Shard[P, W]`

A shard is part of an actor's node. The node passes on what it receives:

| Method | Contract |
|---|---|
| `started(context)` | `Result[(), PubSubError]`. Call it when the actor starts, also after a restart |
| `receive(packet, context)` | `Result[(), PubSubError]`. Handles one packet |
| `timer(timer, context)` | `Result[bool, PubSubError]`: whether the timer was the shard's own |
| `dropped()` | `u64`: messages that subscribers missed since the shard started |
| `topics()`, `subscriptions()` | `i64`: how many it holds now |
| `is_told(topic)` | `bool`: whether each subscriber of the topic that this run of the shard knows has in its mailbox every message handled so far, or a `Missed` that counts it |

After an error, end the handler with it so that the shard restarts.

## `Client[P, W]`

A client holds one actor's subscriptions, up to `per_client`. Give an actor one
client at a time: a new one, for example after a restart, ends the
subscriptions of the client before it as soon as it subscribes on the same
shard. Otherwise they end after [`silence()`](#limits).

| Method | Contract |
|---|---|
| `subscribe(topic, context)` | `Result[Subscription, PubSubError]`. `Event.Subscribed` or `Event.Refused` follows. Two subscriptions to one topic each receive its messages |
| `was_delayed(subscription)` | `bool`: whether messages published between `subscribe` and `Event.Subscribed` may be missing without a `Missed` event, because the shard had no room for the request or had to be asked again. It stays available until the subscription ends |
| `unsubscribe(subscription, context)` | `Result[bool, PubSubError]`: whether it was current. No event for it follows |
| `publish(topic, &message, exclude, context)` | `Result[(), PublishError]`. `exclude` is an `Option[Subscription]` of this client that does not receive the message |
| `receive(packet, context)` | `Result[Option[Event[P]], PubSubError]`: what a packet means |
| `timer(timer, context)` | `Result[bool, PubSubError]`: whether the timer was the client's own |
| `close(context)` | Ends every subscription. Call it when the connection ends |
| `topic(subscription)` | `Option[&list[u8]]`: the name of a current subscription |
| `subscriptions()` | `i64`: how many are current |
| `shard_for(topic)` | `Address`: the shard that keeps the topic. What an actor sends to it arrives after what it published on the topic |
| `confirmed(subscription)` | `Option[Instant]`: see [Knowing that nothing was missed](#knowing-that-nothing-was-missed) |

Pass every packet to `receive` and every timer to `timer`. A client that does
not see its timers loses its subscriptions.

A subscription made while its shard has no room is kept and sent again after 10
to 30 ms. While the shard stays full, the pause grows to at most a second.
`unsubscribe` likewise: until the shard has been told, the ended subscription
counts towards `per_client`.

If a shard has no room when `close` is called, it learns otherwise: from the
next delivery if the actor has stopped, or from the client's silence.

| `Event[P]` | Meaning |
|---|---|
| `Subscribed(subscription)` | Messages published from now on arrive |
| `Refused(subscription)` | The shard is at a limit. The subscription has ended |
| `Message(subscription, message)` | A publication |
| `Missed(subscription, count)` | Messages were lost here: how many, or 0 when the number is unknown |
| `Direct(message)` | `Packet.Direct(message)`, which any actor can send to this one without a topic |

`Subscription.key()` is a `u64` that identifies it within its client.

## Lost messages and restarts

`Missed` stands where messages were lost: those received before it were
published earlier, those after it later. An application that needs every
message loads its state again at that point.

| Cause | `count` |
|---|---|
| The subscriber's mailbox was full, or its heap had no room for the copy | The number lost |
| The shard restarted | 0 |
| The shard had not heard from the client for `silence()`, for example because its handler ran that long | 0 |

A client asks each of its shards at irregular intervals, `check` on average,
whether it is still known. Each check costs two messages, the question and the
answer. A shard that restarted answers that it does not know the client, and the
client subscribes again. Recovery after a restart therefore takes up to one
and a half `check` intervals, and clients do not all return at once. Publications
during that time are lost, and `Missed(subscription, 0)` replaces `Subscribed`.

A larger `check` costs less traffic and recovers later.

## Knowing that nothing was missed

`Missed` reports a restarted shard only when the client learns of it. An actor
that must not go on without its messages, such as one that waits to be told that
a login has ended, can look at `confirmed(subscription)`. It is the time at which
the client sent the last request or check that the shard agreed to.

- What was published before that time was delivered, will be delivered, is
  reported as `Missed`, or was lost with the shard after that time.
- It is `Nothing` until the shard first agrees, and from when the client learns
  that the shard forgot it until the shard agrees again.
- A shard that owes the client a `Missed` does not agree until it has sent it.

End the actor's work when `confirmed` is older than `Settings.silence()`. A
running shard forgets a client only later than that. A shard that restarts
forgets its clients at once.

## Limits

| `Settings` field | Default | Meaning |
|---|---:|---|
| `topics` | 16,384 | Topics with subscribers, per shard |
| `subscriptions` | 65,536 | Subscriptions, per shard |
| `topic_bytes` | 256 | Longest topic name; names have at least 1 byte |
| `per_client` | 64 | Subscriptions of one client |
| `check` | 5 s | How often a client checks its shards |

`Settings.silence()` is four times `check`: how long a shard remembers a client
that it does not hear from.

- One shard serves at most 1,024 subscribing actors. A process cannot have more
  actor heaps than that.
- Every publication to a topic passes through one shard, so more shards help
  many topics and not one busy topic.
- Topics reach the actors of one stage. There is no delivery between processes
  or machines.
- A subscriber's mailbox bounds what it can have waiting. Behind an HTTP server
  that is [`connection_mailbox`](actor-http-services.md#serviceconfig).

## Errors

| `PubSubError` | Meaning |
|---|---|
| `Allocation(AllocError)` | |
| `Timer(TimerError)` | No timer is free |
| `InvalidTopic` | The name is empty or longer than `topic_bytes` |
| `TooMany` | The client has `per_client` subscriptions |
| `NoShards` | The list of shards is empty |

| `PublishError` | Meaning. Nothing was sent |
|---|---|
| `Allocation(AllocError)` | |
| `InvalidTopic` | As above |
| `Full` | The shard's mailbox has no room; try again later or drop the message |
| `Gone` | The shard has stopped for good, or there is none |

## Acknowledgements

Topics with subscribers in the same system follow
[Phoenix.PubSub](https://hexdocs.pm/phoenix_pubsub/Phoenix.PubSub.html). No
Phoenix code is used.
