# Push messages to browsers from actors

A chat page or live dashboard keeps a connection open for each visitor. On
the [worker server](websockets.md) each one holds a worker thread. On the
[actor server](actor-http-server.md) each one is an actor that uses only
memory while idle.

This program answers messages on a WebSocket at `/chat` and streams three
timed events from `/ticks`.

```plenty
import std.actor.http.server
import std.bytes
import std.http
import std.http.client
import std.http.websocket
import std.http.websocket.session
import std.net
import std.time
from std.actor import Context, Mail, TimerError
from std.actor.http.server import Event, Message, Notice, Response, ServerError
from std.sync import CancellationToken

type LiveError = ServerError | TimerError | OverflowError[i64] | std.bytes.BytesError | AllocError

pub class Live:
    pub ticks: i64

    def tick(self: &mut Live, response: &mut Response, context: &mut Context[Notice[()], ServerError]) -> Result[(), LiveError]:
        self.ticks += 1
        response.send_event(f"tick {self.ticks}"?, id=Some(str.from(self.ticks)?))?
        if self.ticks == 3:
            response.finish()?
        else:
            context.after(&std.time.milliseconds(20u32), 1)?
        Ok(())

    pub def receive(self: &mut Live, event: Event[()], response: &mut Response, context: &mut Context[Notice[()], ServerError]) -> Result[(), LiveError]:
        match event:
            case Event.Head(head, target):
                if target.path == "/chat":
                    if response.accept_websocket(&head, &std.http.websocket.session.config())?:
                        response.send_message_text("welcome")?
                elif target.path == "/ticks":
                    if response.start_sse()?:
                        self.tick(response, context)?
                else:
                    response.send_text(404, "Not Found")?
            case Event.WebSocket(Message.Text, data):
                response.send_message_text(&data.to_text()?.upper()?)?
            case Event.Actor(Mail.Timer(_)):
                if response.is_open():
                    self.tick(response, context)?
            case _:
                pass
        Ok(())

def make_live() -> Result[Live, LiveError]:
    Ok(Live(0))

type VisitError = std.http.websocket.WebSocketError | std.http.client.ClientError | std.bytes.BytesError | RangeError | AllocError | IoError

def visit(port: u16, stop: CancellationToken) -> Result[(), VisitError]:
    with stop.cancel_on_exit():
        never = CancellationToken()?
        deadline = std.time.deadline_after(&std.time.monotonic_now(), &std.time.seconds(5u32))?
        mut socket = std.http.websocket.connect(&f"ws://127.0.0.1:{port}/chat"?, &std.http.websocket.config(), &deadline, &never)?
        mut text = std.bytes.empty()?
        drop(socket.receive(&mut text, &deadline, &never)?)
        socket.send_text(" to the chat", &deadline, &never)?
        drop(socket.receive(&mut text, &deadline, &never)?)
        print(text.to_text()?)?
        socket.close(1000, "", &deadline, &never)?

        client = std.http.client.client(std.http.client.config()?)?
        reply = client.get(&f"http://127.0.0.1:{port}/ticks"?, &deadline, &never)?
        print(reply.body.to_text()?)?
    Ok(())

def main() -> Result[(), SpawnError[()] | std.net.NetError | ServerError | VisitError]:
    listener = std.net.listen(&std.net.loopback_v4(0u16), 16)?
    port = listener.local_address()?.port
    stop = CancellationToken()?
    with spawn(visit, port, stop.share()).drop_job()? as task:
        drop(std.actor.http.server.serve_events_parallel(listener, make_live, &std.actor.http.server.config(), &stop, 2)?)
        task.join()?
    Ok(())
```
```output
welcome TO THE CHAT
id: 1
data: tick 1

id: 2
data: tick 2

id: 3
data: tick 3


```

`accept_websocket` and `start_sse` answer the request and leave the
connection open. Both return `False` when there is nothing to continue: the
request was not a WebSocket handshake, say, and has been refused. The handler
then just waits for the next request.

The handler never waits. Each message, timer and application message is an
event, and between events the connection uses no thread. The timer checks
`is_open` because the client may have left before it fires.

This example lets a full output queue end the connection: `send_event`
returns `OutputFull`, and `?` passes it on. That suits small messages to
clients that can reconnect. To keep a slow client, handle `OutputFull` and
send again on [`Event.Writable`](../../design/stdlib/actor-http-sockets.md#back-pressure).

The server pings quiet WebSockets and closes them politely at shutdown. If
your site uses cookies, check the handshake's `Origin` field before accepting
it; any page can open a WebSocket to your server. The
[reference](../../design/stdlib/actor-http-sockets.md) covers close codes,
heartbeats and limits.

To send messages between visitors, [build a chat room with
channels](chat-channels.md). To keep a page up to date without writing
JavaScript, [build a live page](live-pages.md).
