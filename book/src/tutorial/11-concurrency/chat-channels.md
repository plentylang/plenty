# Build a chat room with channels

One browser on a [WebSocket](actor-live-connections.md) needs one actor. A chat
also needs messages to travel between actors, a way to say which room they are
for, and replies that match requests. Phoenix channels define all three, and
`std.actor.webapp` speaks their
protocol, so Phoenix's own JavaScript client works with a Plenty server.

A client **joins** a *topic*, here `room:lobby`. The server makes one `Channel`
value for each join, and that value handles the client's events on that topic.
In this program Ada and Bob join, and Ada says hello:

```plenty
import std.actor.webapp
import std.actor.webapp.reply
import std.actor.webapp.token
import std.bytes
import std.http.websocket
import std.net
import std.secrets
import std.time
from std.actor.http.server import ServerError
from std.actor.webapp import Event, Join, Socket, SocketError
from std.actor.webapp.reply import Reply
from std.actor.webapp.site import Request
from std.actor.webapp.wire import Payload
from std.bytes import Bytes, BytesError
from std.json import Json, Member
from std.sync import CancellationToken
from std.thread import spawn

type RoomError = AllocError | BytesError | SocketError

# One client in one room.
pub class Room:
    pub name: Bytes

    pub def join(self: &mut Room, payload: &Payload, socket: &mut Socket[()]) -> Result[Join, RoomError]:
        match payload:
            case Payload.Json(Json.Text(name)):
                self.name = std.bytes.from_text(name)?
                Ok(Join.Accept)
            case _:
                Ok(Join.Refuse("a name is needed"))

    pub def receive(self: &mut Room, event: Event[()], socket: &mut Socket[()]) -> Result[(), RoomError]:
        match event:
            case Event.Incoming("say", Payload.Json(Json.Text(text))):
                name = self.name.to_text()?
                message = Json.Object([Member("from", Json.Text(name)), Member("text", Json.Text(text))]?)
                socket.broadcast("said", &message)?
                socket.reply(&Json.Null)?
            case Event.Incoming(_, _):
                socket.reply_error("unknown event")?
            case _:
                pass
        Ok(())

# The application: ordinary requests, and a channel for each topic.
pub class Chat:
    pub def answer(self: &mut Chat, request: &Request) -> Result[Reply, ServerError]:
        std.actor.webapp.reply.not_found()

    pub def channel(self: &mut Chat, topic: str) -> Result[Option[Room], AllocError]:
        Ok(Some(Room(std.bytes.empty()?)) if topic == "room:lobby" else Nothing)

    # Each connection's actor gets a copy.
    pub def duplicate(self) -> Result[Chat, AllocError]:
        Ok(Chat())

type VisitError = std.http.websocket.WebSocketError | BytesError | RangeError | AllocError | IoError

# Plays two browsers.
def visit(port: u16, stop: CancellationToken) -> Result[(), VisitError]:
    with stop.cancel_on_exit():
        never = CancellationToken()?
        deadline = std.time.deadline_after(&std.time.monotonic_now(), &std.time.seconds(5u32))?
        url = f"ws://127.0.0.1:{port}/socket/websocket?vsn=2.0.0"?
        mut ada = std.http.websocket.connect(&url, &std.http.websocket.config(), &deadline, &never)?
        mut bob = std.http.websocket.connect(&url, &std.http.websocket.config(), &deadline, &never)?
        mut text = std.bytes.empty()?
        ada.send_text("[\"1\",\"1\",\"room:lobby\",\"phx_join\",\"Ada\"]", &deadline, &never)?
        drop(ada.receive(&mut text, &deadline, &never)?)
        bob.send_text("[\"1\",\"1\",\"room:lobby\",\"phx_join\",\"Bob\"]", &deadline, &never)?
        text.clear()
        drop(bob.receive(&mut text, &deadline, &never)?)
        print(text.to_text()?)?

        ada.send_text("[\"1\",\"2\",\"room:lobby\",\"say\",\"hello\"]", &deadline, &never)?
        text.clear()
        drop(bob.receive(&mut text, &deadline, &never)?)
        print(text.to_text()?)?
        ada.close(1000, "", &deadline, &never)?
        bob.close(1000, "", &deadline, &never)?
    Ok(())

type ChatError = VisitError | ServerError | std.net.NetError | std.secrets.SecretsError | std.actor.webapp.token.TokenError

def main() -> Result[(), SpawnError[()] | ChatError]:
    keys = std.actor.webapp.token.keys(&std.secrets.token_bytes(32)?)?
    mut settings = std.actor.webapp.config(keys, "socket")?
    # For this program's clients only; see below.
    settings.allow_anonymous("room:")?
    settings.origins.allow_missing()
    listener = std.net.listen(&std.net.loopback_v4(0u16), 16)?
    port = listener.local_address()?.port
    stop = CancellationToken()?
    with spawn(visit, port, stop.share()).drop_job()? as task:
        drop(std.actor.webapp.serve(listener, Nothing, Chat(), settings, &stop, Nothing)?)
        task.join()?
    Ok(())
```
```output
["1","1","room:lobby","phx_reply",{"status":"ok","response":{}}]
[null,null,"room:lobby","said",{"from":"Ada","text":"hello"}]
```

The first line answers Bob's join, and the second is Ada's message. `broadcast`
sends to everyone who joined the socket's topic, including the sender;
`broadcast_others` leaves the sender out. `reply` answers one event, and only
the client that sent it sees the reply. `Chat.channel` decides which topics
exist: `Nothing` refuses the join.

Clients on different threads share rooms too: `serve_parallel` takes a worker
count and needs no other change to the program.

## Connect a browser

`phoenix.js` writes those JSON messages for you:

```js
const socket = new Phoenix.Socket("/socket");
socket.connect();
const room = socket.channel("room:lobby", "Ada");
room.on("said", ({ from, text }) => show(`${from}: ${text}`));
room.join().receive("error", ({ reason }) => show(reason));
room.push("say", "hello").receive("ok", clearField);
```

It also reconnects and joins again when the connection drops or the server
restarts. The server keeps no messages, so anything said meanwhile is missed.

[`Shell.add_client`](../../design/stdlib/actor-webapp-page.md) serves the
script and adds it to your pages. Set messages as `textContent`, never as
`innerHTML`: they are text from strangers.

## Know who is speaking

This program lets anyone join under any name, which only suits a demonstration.
By default a client without an identity cannot join any topic, and a handshake
must carry the `Origin` of your own site. Remove `allow_anonymous` and
`allow_missing`, and give each visitor a
[session](../../design/stdlib/actor-webapp-session.md):

```plenty fragment
# At login, after checking who the visitor is:
reply.add("Set-Cookie", &self.sessions.start(name.as_bytes(), &std.time.wall_now())?)?

# In main:
settings.sessions = Some(sessions.copy()?)

# In Room.join:
match socket.identity():
    case Some(name):
        self.name = name.copy()?
    case Nothing:
        return Ok(Join.Refuse("unauthorized"))
```

The browser sends the cookie with the handshake, so the page needs no code for
it. The identity is read once, when the connection opens. Logging out stops new
connections, but another tab's open connection keeps its identity until it
closes.

The repository's `examples/actor_chat.plenty` is the complete application, with
a login form, pages and "Ada is typing".
