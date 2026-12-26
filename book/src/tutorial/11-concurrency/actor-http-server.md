# Isolate HTTP connections with actors

[`std.actor.http.server`](../../design/stdlib/actor-http-server.md) gives each
connection its own handler and heap. A contained trap loses that connection;
other connections can continue. Its [qualification record](../../development/http/actor-http-qualification.md)
states which deployment checks have passed.

Start with a complete, bounded request handler. This endpoint counts requests
on one connection. The ordinary HTTP client runs on a separate native thread;
this lets the client send requests while the server runs. An actor handler
can [call socket helpers](actor-socket-helpers.md) directly. File access and
other operations that can block the stage are checked through dependencies
as well as the handler itself.

```plenty
import std.actor.http.server
import std.bytes
import std.http
import std.http.client
import std.net
import std.time
from std.actor.http.server import ScopedRequest, Response, ServerError
from std.sync import CancellationToken

type HandlerError = OverflowError[i64] | AllocError | std.http.HttpError | ServerError

pub class Counter:
    pub requests: i64

    pub def handle(self: &mut Counter, request: &ScopedRequest, response: &mut Response) -> Result[(), HandlerError]:
        if request.head.destination.path != "/":
            response.send_text(404, "Not Found")?
            return Ok(())
        if request.head.method != "GET" and request.head.method != "HEAD":
            mut head = std.http.response(405, "Method Not Allowed")?
            head.add("Allow", "GET, HEAD")?
            response.respond(head, b"")?
            return Ok(())
        self.requests += 1
        response.send_text(200, &str.from(self.requests)?)?
        Ok(())

def make_counter() -> Result[Counter, HandlerError]:
    Ok(Counter(0))

type VisitError = AllocError | IoError | std.bytes.BytesError | std.http.client.ClientError | RangeError

def visit(port: u16, stop: CancellationToken) -> Result[(), VisitError]:
    with stop.cancel_on_exit():
        client = std.http.client.client(std.http.client.config()?)?
        url = f"http://127.0.0.1:{port}/"?
        deadline = std.time.deadline_after(&std.time.monotonic_now(), &std.time.seconds(5u32))?
        never = CancellationToken()?
        for _ in range(2):
            reply = client.get(&url, &deadline, &never)?
            print(reply.status, reply.body.to_text()?)?
    Ok(())

def main() -> Result[(), SpawnError[()] | std.net.NetError | HandlerError | VisitError]:
    listener = std.net.listen(&std.net.loopback_v4(0u16), 16)?
    port = listener.local_address()?.port
    stop = CancellationToken()?
    with spawn(visit, port, stop.share()).drop_job()? as task:
        report = std.actor.http.server.serve_scoped_parallel(listener, make_counter, &std.actor.http.server.config(), &stop, 2)?
        task.join()?
        print(report.requests)?
    Ok(())
```
```output
200 1
200 2
2
```

The final argument to `serve_scoped_parallel` dedicates two workers to this server.
A second connection can execute its handler while the first is running.
The server keeps each connection on one worker, so the two requests over
the same connection still see consecutive counts. Use `serve_scoped(listener, factory,
&config, &stop)` for the single-threaded entry point. The
[parallel serving contract](../../design/stdlib/actor-http-server.md#parallel-whole-requests)
describes the worker checks and drain report. To serve HTTPS with the same handler, pass an owned TLS server configuration immediately after the listener in `serve_tls_scoped_parallel(listener, tls, factory, &config, &stop, workers)`.

`make_counter` runs inside the new connection's heap. Two connections get
different counters; the client here reuses one connection. The mutable
`handle` receiver updates only that connection's state. Store longer-lived
text as owned `Bytes`; the request's `str` fields are available during the
callback but cannot become fields of the actor's handler.

The counter only reads the method and path, so it borrows a
[scoped request](../../design/stdlib/actor-http-server.md#scoped-handlers).
This avoids building a list of strings for every header. To read a field,
[iterate over the head](../../design/stdlib/http.md#compact-request-heads)
during the callback. Use `serve_parallel` with an owned `Request` when you
need to move the body or pass the head to an existing `RequestHead` helper.

The handler checks the method as well as the path, includes `Allow` in its
405 response, and propagates response errors. HEAD follows the GET handler
but does not send body bytes. The client cancels the server even if a request
fails, and `task.join()?` preserves that failure rather than printing success.

The server uses 1,024 checkpoints per actor turn by default. To tune one
server, set `config.checkpoint_budget` on its configuration before calling
`serve_scoped`. A smaller budget gives a waiting peer a turn sooner during CPU-heavy
work. See the [actor scheduling contract](../../design/stdlib/actor.md#actors-and-stages).

The complete request body is bounded by protocol limits and the actor heap.
A whole response must fit the configured output queue. When generating a binary
body of known length, [write directly into the response queue](../../design/stdlib/actor-http-server.md#produce-a-fixed-length-body-in-the-queue)
to avoid a temporary body buffer. Use the
[event interface](../../design/stdlib/actor-http-streaming.md) for larger
streams or multi-step nonblocking work: retain progress, handle short writes,
and resume when output becomes writable. The `serve_events_parallel` and
`serve_tls_events_parallel` variants take the same explicit worker count.
Event handlers can also [keep WebSockets and event streams open](actor-live-connections.md).

Use the [worker server](http-server.md) when sequential handlers and its
routing/application helpers suit the service. Use the actor server when
connection isolation justifies an event-driven application model. A long
Plenty loop in an actor handler yields CPU time to other connections. That
connection can handle its next event only after the loop returns. An unmarked foreign
call that waits can stall the entire stage, and stack overflow ends the process.
See the [reliability boundary](../../design/stdlib/actor-http-server.md#reliability-boundary).
