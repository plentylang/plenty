# Services beside HTTP connections

A connection of [`std.actor.http.server`](actor-http-server.md) has a heap of
its own and ends with its client. A service is an actor that lives as long as
the server: it holds what connections share, such as a counter, a cache or the
[topics of `std.actor.pubsub`](actor-pubsub.md). Services start with the
server, restart when they fail, and stop after the last connection.

A server without services has none of their cost.

## A shared counter

```plenty build
import std.actor.http.server
import std.net
from std.actor import Address, Context
from std.actor.http.server import Event, Notice, Response, ServerError, ServiceEvent, Services
from std.sync import CancellationToken

type AppError = AllocError | OverflowError[i64] | ServerError

pub enum Note:
    # From a connection, with its address.
    Visit(Address)
    # The answer.
    Total(i64)

pub class Counter:
    pub total: i64

    pub def started(self: &mut Counter, context: &mut Context[Notice[Note], ServerError]) -> Result[(), AppError]:
        Ok(())

    pub def receive(self: &mut Counter, event: ServiceEvent[Note], context: &mut Context[Notice[Note], ServerError]) -> Result[(), AppError]:
        match event:
            case ServiceEvent.Message(Note.Visit(visitor)):
                self.total += 1
                # The visitor may have gone.
                drop(context.send(visitor, Notice[Note].Message(Note.Total(self.total))))
            case _:
                pass
        Ok(())

pub class Visitor:
    pub counter: Address

    pub def receive(self: &mut Visitor, event: Event[Note], response: &mut Response, context: &mut Context[Notice[Note], ServerError]) -> Result[(), AppError]:
        match event:
            case Event.End:
                if context.send(self.counter, Notice[Note].Message(Note.Visit(context.address()))).is_err():
                    response.send_text(503, "busy\n")?
            case Event.Message(Note.Total(total)):
                response.send_text(200, &f"visit {total}\n"?)?
            case _:
                pass
        Ok(())

def counter(index: i64, known: &Services) -> Result[Counter, AppError]:
    Ok(Counter(0))

def visitor(known: &Services) -> Result[Visitor, AppError]:
    Ok(Visitor(known.addresses[0]))

def main() -> Result[(), AllocError | std.net.NetError | ServerError]:
    listener = std.net.listen(&std.net.loopback_v4(8787u16), 16)?
    stop = CancellationToken()?
    services = std.actor.http.server.service_config(1)
    config = std.actor.http.server.config()
    drop(std.actor.http.server.serve_with_services(listener, Nothing, counter, visitor, &services, &config, &stop, Nothing)?)
    Ok(())
```

A service that fails between the message and its answer never answers. The
client then waits for `response_timeout`; a handler that should answer sooner
sets a timer, or uses [`Context.request`](actor.md#request-and-reply).

## Starting a server

| Function | Result |
|---|---|
| `serve_with_services(listener, tls, service, factory, settings, config, stop, pool)` | `Result[Report, ServerError]`, on one thread |
| `serve_with_services_parallel(listener, tls, service, factory, settings, config, stop, workers, pool)` | `Result[ParallelReport, ServerError]`, on `workers` threads |
| `serve_application(listener, tls, application, settings, config, stop, pool, own_pool)` | `Result[Report, ServerError]` |
| `serve_application_parallel(listener, tls, application, settings, config, stop, workers, pool, own_pool)` | `Result[ParallelReport, ServerError]` |

`tls` is `Option[ServerConfig]` and `pool` is `Option[&Pool]`, a
[blocking pool](actor-blocking.md) for services and connections. The other
arguments are as for the [other entry points](actor-http-server.md#choosing-a-server).

`service(index, &services)` builds service `index`, and builds it again when it
restarts. `factory(&services)` builds the handler of one connection. Both get
`Services`:

| Field | Meaning |
|---|---|
| `addresses: list[Address]` | Every service, by index. An address stays valid when its service restarts |
| `pool: Option[PoolKey]` | The attached pool, for `Context.submit_blocking`, or `submit_native_blocking` if it is a native pool |
| `own_pool: Option[PoolKey]` | The second pool of `serve_application`; `Nothing` with `serve_with_services` |
| `restarted: bool` | For a service: whether an earlier run of it had finished starting and then failed, so that connections may have used that run. An earlier run that failed while it started does not count. Always `False` for a connection |

`service` and `factory` must be named functions, so they cannot carry settings.
To give services and connections settings that the program computed, pass a
value with these methods to `serve_application`:

| Method of `Application` | Meaning |
|---|---|
| `service(self, index, &services)` | As the function above |
| `connection(self, &services)` | As the function above |
| `duplicate(self) -> Result[A, AllocError]` | An independent copy |

`own_pool` is also `Option[&Pool]`, for a framework that wraps applications. It
lets the framework run jobs that the application's pool would refuse, such as
writing to standard error, which only a
[native pool](actor-blocking.md#native-pools) allows. An application passes
`Nothing`.

The server duplicates the value for every connection it admits and every
service start, in the new actor's heap. Keep it small. Like every actor value
it can hold `Bytes` and named functions, but not `str` or closures.
[`std.actor.pubsub`](actor-pubsub.md#a-chat-server) has an example.

## `ServiceConfig`

`service_config(count)` returns these defaults:

| Field | Default | Meaning |
|---|---:|---|
| `count` | | Number of services, 0 to `max_services` (16) |
| `mailbox` | 1,024 | Messages one service can have waiting, up to 65,536 |
| `heap_limit` | 16 MiB | Budget per service; accepted range 256 KiB–64 MiB |
| `restarts` | 3 | Restarts allowed to one service within `window` |
| `window` | 5 s | |
| `timers` | 64 | Timers and pending requests that services and handlers together can have running, up to 1,000,000. The server adds what it needs itself, but all share one pool: services that use more than `timers` can make the server refuse connections |
| `connection_mailbox` | 16 | Messages one connection can have waiting, up to 65,536 |

A value outside its range returns `ServerError.InvalidConfig`.

Raise `connection_mailbox` when services or other connections send to one
connection in bursts. The room is allocated for every admitted connection,
outside its heap limit, whether it is used or not.

## The life of a service

| Method of `Service` | When |
|---|---|
| `started(&mut self, &mut context)` | Once after each start and restart |
| `receive(&mut self, event, &mut context)` | For each `ServiceEvent` |

| `ServiceEvent[M]` | Meaning |
|---|---|
| `Message(M)` | Sent by a connection or a service as `Notice[M].Message(value)` |
| `Actor(mail)` | A timer, request, reply, watched readiness or blocking result |
| `Stopping` | The server is shutting down. The service stops after this event |

The server listens from the beginning but admits connections only once every
service has started.

A service that returns an error or traps is restarted at the same address. Its
state, queued messages and timers are lost, so what must survive belongs in a
file or database. Its blocking jobs are cancelled, and the new instance never
hears their results. A native job that ignores its cancellation occupies its
pool thread until it ends. Connections are not told.

A service that needs more than `restarts` restarts within `window` ends the
**whole server**: open connections are dropped without a drain, and the entry
point returns `ServerError.ServiceStopped`. The same happens when a service can
never be built, or stops itself with `context.stop()`. Run the server under a process manager, or call the entry point
again with a new listener.

## Shutdown

1. No new connections are admitted, and idle ones close. The other handlers
   receive `Event.Stopping` and can still reach every service.
2. When the last connection has ended, or `drain_timeout` has passed, each
   service receives `ServiceEvent.Stopping`, after the messages it already has.
3. The server returns when every service has stopped, or after a second
   `drain_timeout`.

Shutdown therefore takes at most twice `drain_timeout`, even when a client does
not leave or a service does not finish. A service that is still busy then is
discarded and may never see `Stopping`. `ParallelReport.drained` is true only
when connections and services both finished in time.
