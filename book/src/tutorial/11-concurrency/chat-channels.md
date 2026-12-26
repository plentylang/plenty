# Build a chat room with channels

One browser on a [WebSocket](actor-live-connections.md) needs one actor. A chat
also needs messages to travel between actors, a way to say which room they are
for, and replies that match requests. Phoenix channels define all three, and
`std.actor.webapp` speaks their protocol, so Phoenix's own JavaScript client
works with a Plenty server.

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
        drop(std.actor.webapp.serve(listener, Nothing, Chat(), settings, &stop)?)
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
room.on("said", ({ from, text }) => showMessage(from, text));
room.join().receive("error", ({ reason }) => show(reason));
room.push("say", "hello").receive("ok", clearField);
```

It also reconnects and joins again when the connection drops or the server
restarts. The server keeps no messages, so anything said meanwhile is missed.

[`Shell.add_client`](../../design/stdlib/actor-webapp-page.md) serves the
script and adds it to your pages, and `Shell` sends them with a
[Content-Security-Policy](../../design/stdlib/actor-webapp-page.md#documents)
that allows scripts and styles from your own server only. Set messages as `textContent`, never as
`innerHTML`: they are text from strangers. Give the name an element of its own
too, or a visitor called `Ada: hi` seems to be Ada saying "hi".

## Know who is speaking

This program lets anyone join under any name, which only suits a demonstration.
Remove `allow_anonymous`, and a client without an identity cannot join any
topic. Then give each visitor a
[session](../../design/stdlib/actor-webapp-session.md), kept in a signed cookie:

```plenty fragment
# In main, before `keys` is given to config. Chat holds `sessions` in a field.
mut sessions = std.actor.webapp.session.sessions(keys.copy()?, "chat")?

# In main, once there are settings:
settings.sessions = Some(sessions.copy()?)

# In Chat.answer, after checking who the visitor is:
reply.add("Set-Cookie", &self.sessions.start(name.as_bytes(), &std.time.wall_now())?)?

# In Room.join, instead of reading the payload:
match socket.identity():
    case Some(name):
        self.name = name.copy()?
        Ok(Join.Accept)
    case Nothing:
        Ok(Join.Refuse("unauthorized"))
```

Check a name before you start its session. Some characters are invisible or
reverse the text around them, so two different names can look the same. The
complete application below accepts 1 to 20 characters: ASCII without controls,
and accented Latin letters. That is simple and too strict for many real names.

The cookie is for HTTPS only. To try the program over plain HTTP on your own
machine, call `sessions.allow_plain_http()` before copying `sessions`.

The browser sends the cookie with the handshake, so the page needs no code for
it. The identity is read once, when the connection opens, so clearing the cookie
does not end connections that are already open. Logging out must do both:

```plenty fragment
# In Chat.answer, when the visitor posts to /logout:
reply.add("Set-Cookie", &self.sessions.end()?)?
if Some(session) = self.sessions.read(&request.head, &std.time.wall_now())?:
    reply.disconnect(session.identity())?
```

`disconnect` closes every socket of that identity, in all tabs and browsers and
on all of the server's threads. Each socket first handles the messages that were
already waiting for it. Then it receives nothing more, and closes one second
later. `phoenix.js` then connects again by itself. A browser without the cookie
has no identity now, and `Room.join` refuses it. The page should then stop
trying and show the login form, so change its `room.join()` to:

```js
room.join().receive("error", ({ reason }) => {
  socket.disconnect();
  if (reason === "unauthorized") location.replace("/");
});
```

A server that is too busy to pass the disconnect on within a second answers with
`503` instead, without the `Set-Cookie`. Nobody has been logged out then, and the
visitor should know. If the page has a logout form with the id `leave` and an
element `status`, send the form from the script:

```js
const status = document.getElementById("status");
document.getElementById("leave").addEventListener("submit", async (event) => {
  event.preventDefault();
  const answer = await fetch("/logout", { method: "POST", redirect: "manual" }).catch(() => null);
  if (answer?.type === "opaqueredirect") location.replace("/");
  else status.textContent = "Still logged in. Try again.";
});
```

With `redirect: "manual"`, `fetch` reports the redirect that follows a logout as
`opaqueredirect`. Every other answer, or none, means that the cookie is still
there.

`disconnect` revokes nothing. Whoever still has a valid cookie or token for that
identity, such as the same visitor in another browser, connects again. To keep
somebody out, let `Room.join` refuse them. Reply quickly too: the browser drops
its cookie only when the reply arrives, and a tab that reconnects before then is
let in again.

## Check where a page came from

Remove `allow_missing` too. Browsers name the site a page came from in the
`Origin` field, and this program's own client does not send one. Pages served
from the same host and port as the socket are then accepted without further
settings, and other sites are refused, so they cannot use your visitors'
cookies. If your pages are on another address, name it:

```plenty fragment
settings.origins.allow("https://example.com")?
```

Once your site is on HTTPS, call
[`settings.origins.set_same_host(SameHost.HttpsOnly)`](../../design/stdlib/actor-webapp-origin.md#the-requests-own-host),
so that its plain HTTP address is refused. For a server that stays on
`loopback_v4`, as here, or on a private network, list its origins and use
`SameHost.Refuse`, which also stops
[DNS rebinding](../../design/stdlib/actor-webapp-origin.md#the-requests-own-host).

## Show who is here

Each connection can announce its visitor, here at the end of `Room.join`:

```plenty fragment
socket.track(&self.name.to_text()?, &Json.Object([]?))?
```

Every client on the topic is told when that list changes, and `phoenix.js`
keeps it up to date:

```js
const presence = new Phoenix.Presence(room);
presence.onSync(() => showNames(presence.list((name) => name)));
```

A visitor with two tabs is listed once, with two entries in `metas`. A visitor
whose connection breaks without a goodbye stays listed for up to 30 seconds. A
hidden tab that lost its connection returns to the list when it is shown again,
because `phoenix.js` waits until then to reconnect.

The repository's `examples/actor_chat.plenty` is the complete application, with
a login form, pages, a list of who is here, and "Ada is typing".
