# Services of a web application

A service is one actor that runs beside the connections of a
[`std.actor.webapp`](actor-webapp.md) server. A channel has no timers and shares
no memory with other connections. State that connections share, and work that
repeats, belong in a service.

1. `settings.add_service("tally")?` names it.
2. `Staffed.service(name)` builds it, at every start.
3. `Service.started(bus)` subscribes and starts timers, before connections are
   admitted.
4. `Service.receive(event, bus)` handles `BusEvent.Message`, `Timer(tag)`,
   `Blocking(id)`, `Missed`, `Unsent(caller)` and `Stopping`.

| `Bus` method | Purpose |
|---|---|
| `after(&delay, tag)` | `Timer(tag)` once. Start it again there to repeat |
| `publish(topic, message, others=False)` | As in `Socket` |
| `broadcast(&topic, &event, &json)`, `broadcast_encoded` | Send to the clients on a topic |
| `subscribe(topic)`, `unsubscribe(topic)` | Receive a topic's messages |
| `sender()` | The channel whose `send` is being handled. It can be kept |
| `send(caller, message)` | Answer that channel only |
| `submit_blocking`, `submit_native_blocking`, `take_blocking`, `abandon_blocking` | [Blocking work](#files-and-databases) |
| `disconnect(identity)` | [Close an identity's sockets](actor-webapp-logout.md) |
| `report(what)` | As in `Socket` |

An error or trap restarts a service with fresh state and no subscriptions;
messages sent to it meanwhile can be late or lost. More than three restarts in
five seconds stop the server. A service gets no `Writable`: after `Full`, use a
timer. An answer too large for one connection delays the service's other answers
to that connection by up to a second.

## Files and databases

Reading a file or querying a database blocks a thread, so no callback may do it.
Let one service own the work: it runs jobs on a
[blocking pool](actor-blocking.md), and channels and live pages ask it by
message. Give the pool to `serve_with_services`.

Here a channel asks for a file, and the service answers when a job has read it:

```plenty build
import std.actor.webapp
import std.actor.webapp.reply
import std.actor.webapp.token
import std.bytes
import std.net
import std.secrets
import std.time
from std.actor.blocking import BlockingError, Job, NativeContext, NativeLimits, open_native_pool
from std.actor.http.server import ServerError
from std.actor.webapp import Bus, BusEvent, Caller, Event, Join, Socket, SocketError
from std.actor.webapp.reply import Reply
from std.actor.webapp.site import Request
from std.actor.webapp.wire import Payload
from std.bytes import Bytes, BytesError
from std.json import Json
from std.sync import CancellationToken

enum ReadError:
    Failed

# Runs on the pool, where blocking is allowed.
def load(path: Bytes, context: &NativeContext) -> Result[Bytes, ReadError]:
    name = path.to_text().map_error(def(_cause: BytesError) -> ReadError: ReadError.Failed)?
    text = read_text(&name).map_error(def(_cause: IoError) -> ReadError: ReadError.Failed)?
    std.bytes.from_text(&text).map_error(def(_cause: AllocError) -> ReadError: ReadError.Failed)

pub enum Note:
    # The client's request, which comes back with the answer.
    Load(list[u8])
    Loaded(list[u8], list[u8])
    Failed(list[u8])

type NewsError = AllocError | BytesError | SocketError | BlockingError | RangeError

class Call:
    job: Job[ReadError]
    channel: Caller
    request: list[u8]

pub class Files:
    calls: list[Call]

    pub def started(self: &mut Files, bus: &mut Bus[Note]) -> Result[(), NewsError]:
        Ok(())

    pub def receive(self: &mut Files, event: BusEvent[Note], bus: &mut Bus[Note]) -> Result[(), NewsError]:
        match event:
            case BusEvent.Message(Note.Load(request)):
                if Some(channel) = bus.sender():
                    deadline = std.time.deadline_after(&std.time.monotonic_now(), &std.time.seconds(5u32))?
                    match bus.submit_native_blocking(load, std.bytes.from_text("news.txt")?, &deadline):
                        case Ok(job):
                            self.calls.append(Call(job, channel, request))?
                        case Err(_):
                            bus.send(channel, Note.Failed(request))?
            case BusEvent.Blocking(id):
                for at in range(len(self.calls)):
                    if self.calls[at].job.id() == id:
                        if Some(call) = self.calls.pop(at):
                            self.answer(call, bus)?
                        break
            case _:
                pass
        Ok(())

    def answer(self, call: Call, bus: &mut Bus[Note]) -> Result[(), NewsError]:
        mut job = call.job
        note = match bus.take_blocking(&mut job):
            case Ok(Some(Ok(data))):
                Note.Loaded(call.request, list(&data[:])?)
            case _:
                Note.Failed(call.request)
        bus.send(call.channel, note)?
        Ok(())

pub class News:
    pub def join(self: &mut News, payload: &Payload, socket: &mut Socket[Note]) -> Result[Join, NewsError]:
        Ok(Join.Accept)

    pub def receive(self: &mut News, event: Event[Note], socket: &mut Socket[Note]) -> Result[(), NewsError]:
        match event:
            case Event.Incoming("read", _):
                if Some(request) = socket.take_request():
                    socket.send("files", Note.Load(list(&request[:])?))?
            case Event.Message(Note.Loaded(request, text)):
                socket.set_request(std.bytes.from_bytes(&request[:])?)
                socket.reply(&Json.Text(std.bytes.to_text(&text)?))?
            case Event.Message(Note.Failed(request)):
                socket.set_request(std.bytes.from_bytes(&request[:])?)
                socket.reply_error("not available")?
            case _:
                pass
        Ok(())

pub class App:
    pub def answer(self: &mut App, request: &Request) -> Result[Reply, ServerError]:
        std.actor.webapp.reply.not_found()

    pub def channel(self: &mut App, topic: str) -> Result[Option[News], AllocError]:
        Ok(Some(News()) if topic == "news" else Nothing)

    pub def service(self, name: str) -> Result[Files, AllocError]:
        Ok(Files(list[Call]()?))

    pub def duplicate(self) -> Result[App, AllocError]:
        Ok(App())

type AppError = ServerError | BlockingError | std.net.NetError | std.secrets.SecretsError | std.actor.webapp.token.TokenError

def main() -> Result[(), AllocError | AppError]:
    keys = std.actor.webapp.token.keys(&std.secrets.token_bytes(32)?)?
    mut settings = std.actor.webapp.config(keys, "socket")?
    settings.allow_anonymous("news")?
    settings.add_service("files")?
    # Two threads, 32 jobs, 4 KiB in and 64 KiB out.
    pool = open_native_pool(&NativeLimits(2, 32, 4096, 65536))?
    listener = std.net.listen(&std.net.loopback_v4(4000u16), 64)?
    stop = CancellationToken()?
    drop(std.actor.webapp.serve_with_services(listener, Nothing, App(), settings, &stop, Some(&pool))?)
    Ok(())
```

`token_bytes` makes a new secret at every start, which logs everybody out: a real
application loads a fixed one.

The methods of `Bus` work as those of an actor's
[`Context`](actor-blocking.md#submitting-and-receiving), without the pool's key:

| Method | Result |
|---|---|
| `submit_blocking(worker, input, &deadline)`, `submit_native_blocking(...)` | `Result[Job[E], BlockingSubmitError]`; use the one for your kind of pool |
| `take_blocking(&mut job)` | `Result[Option[Result[Bytes, E]], BlockingError]`, after `BusEvent.Blocking(job.id())` |
| `abandon_blocking(&mut job)` | Cancels the job. No event follows |

- A refused job has the `reason` `Capacity` if the service has `service_jobs`
  jobs or the pool is full, and `InvalidJob` if the server has no pool or one of
  the other kind.
- A job counts until its result is taken, it is abandoned or its deadline
  passes. One that ignores its cancellation can still occupy the pool after it.
- A result is copied into the service's heap, 16 MiB by default. One without
  room there is lost: `take_blocking` returns `BlockingError.Allocation`, and
  cannot be repeated. The service keeps running if it handles the error.
- When a service ends, its jobs are cancelled. The service that replaces it
  hears of none of them, and the clients that waited get no answer.
- A job that ignores its cancellation keeps its thread, and shutdown waits for
  it. Check `context.cancel` in long jobs and set timeouts on foreign calls.

`Application.answer` cannot wait, so the first HTML of a page cannot contain
what a service knows. Let the page join a channel for it, or serve that page
from a `Host`, which submits jobs with its `Context` and responds at
`Event.Actor(Mail.Blocking(id))`.
