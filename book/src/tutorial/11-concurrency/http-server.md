# Serve HTTP requests

[`std.http.server`](../../design/stdlib/http-server.md) runs an HTTP/1.1
worker server on a [`std.net`](tcp-sockets.md) listener. Give it a route table
and one handler; it accepts connections, frames requests with
[`std.http`](../08-resources/30-http-messages.md), and stops when a
cancellation token is cancelled.

Each route maps a method and path pattern to a value of your route type
(usually an enum), which the handler matches on. For supervised per-connection
heaps and event-driven handlers, see
[Isolate HTTP connections with actors](actor-http-server.md).

```plenty
import std.http

import std.bytes
import std.http.server
import std.net
import std.time
from std.http.server import Exchange, TrailingSlash
from std.net import TcpStream
from std.sync import CancellationToken

pub enum Route:
    Home
    Hello(Greeting)
    NotFound
    MethodNotAllowed

pub class Greeting:
    pub opening: str

    pub def handle(self, exchange: &mut Exchange[TcpStream]) -> Result[(), AllocError | std.http.HttpError]:
        text = f"{self.opening}{exchange.params[0]}\n"?
        exchange.send_text(200, &text)?
        Ok(())

pub class App:
    pub def handle(self, route: &Route, exchange: &mut Exchange[TcpStream]) -> Result[(), AllocError | std.http.HttpError]:
        match route:
            case Route.Home:
                exchange.send_text(200, "home\n")?
            case Route.Hello(greeting):
                greeting.handle(exchange)?
            case Route.NotFound:
                exchange.send_text(404, "that page is missing\n")?
            case Route.MethodNotAllowed:
                mut head = std.http.response(405, "Method Not Allowed")?
                head.add("Allow", exchange.allowed_methods)?
                exchange.respond(head, b"choose an allowed method\n")?
        Ok(())

type FetchError = AllocError | IoError | std.bytes.BytesError | std.net.NetError | RangeError

def get(port: u16, path: &str) -> Result[str, FetchError]:
    never = CancellationToken()?
    deadline = std.time.deadline_after(&std.time.monotonic_now(), &std.time.seconds(5u32))?
    mut stream = std.net.connect(&std.net.loopback_v4(port), &deadline, &never)?
    request = std.bytes.from_text(&f"GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"?)?
    stream.write_all_before(&request, &deadline, &never)?
    mut reply = std.bytes.empty()?
    mut buffer = std.bytes.empty()?
    buffer.resize(512, 0u8)?
    while True:
        count = stream.read_before(&mut buffer, 0, 512, &deadline, &never)?
        if count == 0:
            break
        reply.extend(&buffer[:count])?
    text = reply.to_text()?
    status = text.split("\r\n")?[0]
    body = text.split("\r\n\r\n")?[1].strip()?
    Ok(f"{status} | {body}"?)

def client(port: u16, stop: CancellationToken) -> Result[(), FetchError]:
    with stop.cancel_on_exit():
        print(get(port, "/")?)?
        print(get(port, "/index.html")?)?
        print(get(port, "/hello/Ada%20L")?)?
        print(get(port, "/missing")?)?
    Ok(())

type ServerSetupError = std.http.server.ServerError | std.net.NetError

def main() -> Result[(), SpawnError[()] | IoError | AllocError | ServerSetupError | FetchError]:
    mut routes = std.http.server.router[Route]()?
    routes.add("GET", "/", Route.Home)?
    routes.add("GET", "/index.html", Route.Home)?
    routes.add("GET", "/hello/{name}", Route.Hello(Greeting("hello, ")))?
    routes.set_fallback(Some(Route.NotFound))
    routes.set_method_not_allowed(Some(Route.MethodNotAllowed))
    routes.set_trailing_slash(TrailingSlash.Redirect)
    listener = std.net.listen(&std.net.loopback_v4(0u16), 16)?
    port = listener.local_address()?.port
    stop = CancellationToken()?
    with spawn(client, port, stop.share()).drop_job()? as task:
        report = std.http.server.serve(listener, &routes, &App(), &std.http.server.config(), &stop)?
        task.join()?
        print(report.requests)?
    Ok(())
```
```output
HTTP/1.1 200 OK | home
HTTP/1.1 200 OK | home
HTTP/1.1 200 OK | hello, Ada L
HTTP/1.1 404 Not Found | that page is missing
4
```

`client` runs inside `with stop.cancel_on_exit():` so either completion or an
early error stops the server, and `task.join()?` reports any client failure
(see [cancel on every exit](cooperative-cancellation.md#cancel-on-every-exit)).
`ServerSetupError` includes `NetError` alongside `ServerError` because `main`
opens the listener directly.

## Routing and error pages

`router[Route]()` matches patterns in registration order. `{name}` captures one
path segment and stores its percent-decoded text in `exchange.params`. Multiple
patterns can share a variant (`/` and `/index.html` both map to `Route.Home`),
and a variant can carry its own sub-handler (`Greeting`). Forgetting a variant
in `handle` is a compile error:

```plenty-error
import std.http
from std.http.server import Exchange
from std.net import TcpStream

@copy
pub enum Route:
    Home
    Hello

pub class App:
    pub def handle(self, route: &Route, exchange: &mut Exchange[TcpStream]) -> Result[(), std.http.HttpError]:
        match route:
            case Route.Home:
                exchange.send_text(200, "home\n")?
        Ok(())

def main() -> Result[(), AllocError | IoError]:
    pass
    Ok(())
```

```error
non-exhaustive match; missing Route.Hello
```

- **Fallbacks:** `set_fallback` and `set_method_not_allowed` route unknown
  paths (`404`) and wrong methods (`405`, with `exchange.allowed_methods` for
  `Allow` and optional `OPTIONS` handling) through the same `match`. Pass
  `Nothing` to restore the built-in responses.
- **Trailing slashes:** `TrailingSlash.Redirect` redirects `/hello/Ada/` to
  `/hello/Ada` with `308` (preserving query text and method); the default
  `TrailingSlash.Exact` does not redirect. See
  [trailing-slash redirects](../../design/stdlib/http-server.md#trailing-slash-redirects).
- **Protocol checks and headers:** missing/malformed `Host` headers and invalid
  percent-escapes or UTF-8 in captures get `400` before routing (register a
  [bounded refusal renderer](../../design/stdlib/http-refusals.md) to customize
  those pages). The server reads the validated host into `exchange.authority`
  and adds a `Date` header unless your response supplies one (see
  [response dates](../../design/stdlib/http-server.md#response-dates)).

## Handler visibility and errors

`App`, `App.handle`, and `Route` are `pub` because `std.http.server.serve`
calls `handle` from another module. Worker threads share `&App` and `&routes`,
so `handle` borrows `self` and `route` immutably. Returning any `Err` from
`handle` sends `500` and increments `report.handler_errors`; see
[When a handler fails](../../design/stdlib/http-server.md#when-a-handler-fails).

## Shutdown, queues, and idle connections

`serve` runs on the calling thread until `stop` is cancelled, then stops
accepting, drains active connections within the drain timeout, joins workers,
and returns a `Report`. `config()` defaults to four workers, a queue of 16
waiting connections (overflow returns `503`), and per-phase deadlines.

Idle keep-alive connections and slow request heads wait on the server thread's
[selector](tcp-sockets.md#wait-on-many-connections) (capped by
`config.idle_connections`) instead of tying up worker threads; a connection
enters the worker queue once a complete request head arrives.

## HTTPS

`std.http.tls.serve` serves the same routes over [TLS](tls-streams.md) using a
`ServerConfig` and `Exchange[TlsTransport]`:

```text
import std.http.tls
from std.http.tls import TlsTransport

pub class App:
    pub def handle(self, route: &Route, exchange: &mut Exchange[TlsTransport]) -> Result[(), AllocError | std.http.HttpError]:
        ...

server = std.tls.server_config(&leaf_pem(), &leaf_key())?
report = std.http.tls.serve(listener, server, &routes, &App(), &config, &stop)?
```

Handshakes wait on the server's selector and must complete within
`config.handshake_timeout`. Routing, deadlines, and shutdown match plain HTTP.
