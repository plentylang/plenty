# `std.actor.http.server`

HTTP/1.1 with one supervised actor per connection, over plain TCP or TLS.
The server uses the [actor networking](actor-net.md), [actor TLS](actor-tls.md)
and [resumable HTTP decoder](http-decoder.md) modules. Application callbacks
run on one thread by default. Plain whole-request servers can opt into several pinned workers. A contained trap discards the connection's heap and closes
its tracked sockets; admission and unrelated connections continue.

The [qualification record](../../development/http/actor-http-qualification.md) separates tested
behavior from outstanding production-readiness gates. Qualification currently
targets x86-64 GNU/Linux. HTTP/2 and HTTP/3 are outside this implementation.

## A simple server

This server returns `home` for `GET /`. It only needs the path and method,
so `serve_scoped` lends the handler a request for the duration of each call.
The server calls `make_app` once per connection and reuses that `App` for
every request on it.

```plenty build
import std.http
import std.net
from std.actor.http.server import Response, ScopedRequest, ServerError, config, serve_scoped
from std.sync import CancellationToken

type HandlerError = AllocError | std.http.HttpError | ServerError

pub class App:
    pub def handle(self: &mut App, request: &ScopedRequest, response: &mut Response) -> Result[(), HandlerError]:
        if request.head.destination.path != "/":
            response.send_text(404, "Not Found\n")?
        elif request.head.method == "GET" or request.head.method == "HEAD":
            response.send_text(200, "home\n")?
        else:
            mut head = std.http.response(405, "Method Not Allowed")?
            head.add("Allow", "GET, HEAD")?
            response.respond(head, b"")?
        Ok(())

def make_app() -> Result[App, ServerError]:
    Ok(App())

def main() -> Result[(), AllocError | std.net.NetError | ServerError]:
    listener = std.net.listen(&std.net.loopback_v4(8787u16), 16)?
    stop = CancellationToken()?
    serve_scoped(listener, make_app, &config(), &stop)?
    Ok(())
```

Run the program and try `curl http://127.0.0.1:8787/` in another terminal.
Use `curl -i http://127.0.0.1:8787/missing` to see the 404 response.
Press Ctrl+C to stop the server. The [actor HTTP lesson](../../tutorial/11-concurrency/actor-http-server.md)
shows how to count requests per connection and shut down with the cancellation token.

## Choosing a server

Both HTTP servers remain supported, with different execution contracts.

| Choice | `std.http.server` | `std.actor.http.server` |
|---|---|---|
| Ordinary handlers | Sequential `Exchange` operations, shared handler | Complete bounded `Request`, mutable handler per connection |
| Streaming | Sequential reads and writes on workers | Events, partial writes, WebSockets, SSE and explicit resumable state |
| Scheduling | Bounded worker pool; idle heads wait off workers | One thread by default, or explicit workers for plain whole requests. Each connection yields at actor checkpoints |
| Contained failures | Returned errors; runtime traps end the process | Returned errors, handler traps and actor heap exhaustion |
| Existing helpers | Router, uploads, files, WebSockets and SSE | HTTP framing and response primitives; application dispatch |

Choose using the application's failure model, I/O needs and measured workload.
The [comparison harness](../../development/http/actor-http-qualification.md#performance-comparison)
does not assume that either implementation is faster. Actor factories and handlers follow the [actor
blocking-effect rules](actor.md#blocking-effects), including calls made by
their dependencies.

## Complete requests

`Response.send` takes its Content-Type as ordinary `&str`, sharing the existing
string handle in the response header. The body and `send_text` text remain
borrowed views. A selected Content-Type range needs an explicit owned copy.

The simple entry points are:

| Entry point | Contract |
|---|---|
| `serve(listener, factory, &config, &stop)` | Serve plain TCP until shutdown; returns `Result[Report, ServerError]` |
| `serve_with(listener, tls, factory, &config, &stop)` | The same lifecycle, for a [factory value](#factories-with-settings) and an `Option[ServerConfig]` |
| `serve_parallel(listener, factory, &config, &stop, workers)` | Serve plain TCP with an explicit worker count. Returns `Result[ParallelReport, ServerError]` |
| `serve_tls_parallel(listener, tls, factory, &config, &stop, workers)` | Serve whole requests over TLS on an explicit worker count. Returns `Result[ParallelReport, ServerError]` |
| `serve_tls(listener, tls, factory, &config, &stop)` | The same lifecycle using an owned `std.tls.ServerConfig` |
| `config()` | Default configuration, without starting a server |

The server takes ownership of the listener and factory, and of a supplied TLS
configuration. A failed setup releases these resources; they are not returned
for retry. This differs from a queue's failed submission: `serve` owns the
server lifecycle, including cleanup after an error. Configuration and the stop
token are borrowed for the call.

Except in `serve_with` and `serve_with_parallel`, `factory` is a named function returning
`Result[H, FE]`. The server calls it
inside each connection's heap. `H` implements `RequestHandler[E]`:

```text
def handle(self: &mut H, request: Request, response: &mut Response) -> Result[(), E]
```

The handler persists across requests on that connection. It is not shared
across connections. Factory and handler error types may differ. Its stored
fields must obey the [actor heap boundary](actor.md#the-spawn-hook):
text can be `str`, but shared owners and locks are rejected.
Build connection state in the factory instead of allocating it outside the actor heap.

`Request` owns `head: RequestHead`, `target: RequestTarget`, `body: Bytes` and
`trailers: list[Header]`. These values are temporary callback inputs. The
complete request body is buffered up to `config.limits.max_body`, subject also
to the actor's heap limit. Route using the validated target and method; the
worker server's `Exchange` and stored `Router` are not actor state.

Use `Response.send_text`, `send`, or `respond` for a whole bounded response.
It must fit in `pending_output` together with its encoded head and framing
reserve. Larger bodies use the [streaming interface](actor-http-streaming.md).
Returning without a response produces `500`; an unfinished response is
finished before the callback completes, which can fail on a length mismatch.

### Factories with settings

A named function cannot carry settings that `main` computed, such as the
[handle of a connection pool](net-pool.md). To give them to every handler, pass
`serve_with` or `serve_scoped_with` a value that implements
`HandlerFactory[H, E]`:

| Method | Meaning |
|---|---|
| `create(self) -> Result[H, E]` | The handler of one connection, made in that connection's heap |
| `duplicate(self) -> Result[Self, AllocError]` | An independent copy |

Both functions take `Option[ServerConfig]`: `Nothing` serves plain TCP. The
server duplicates the value for every connection that it admits, so keep it
small. It can hold numbers, `str`, `Bytes`, named functions and pool handles,
but not closures. Pass text on by naming it. Each connection gets
[its own copy](actor.md#text-in-a-node), which counts toward its heap limit:

```plenty build
import std.net
from std.actor.http.server import Request, Response, ServerError, config, serve_with_parallel
from std.sync import CancellationToken

pub class App:
    greeting: str
    region: Option[str]

    pub def handle(self: &mut App, request: Request, response: &mut Response) -> Result[(), AllocError | ServerError]:
        region = self.region.unwrap_or("nowhere")
        response.send_text(200, &f"{self.greeting} from {region}"?)

pub class Settings:
    greeting: str
    region: Option[str]

    pub def create(self) -> Result[App, AllocError]:
        Ok(App(self.greeting, self.region))

    pub def duplicate(self) -> Result[Settings, AllocError]:
        Ok(Settings(self.greeting, self.region))

def main() -> Result[(), AllocError | std.net.NetError | ServerError]:
    listener = std.net.listen(&std.net.loopback_v4(8787u16), 16)?
    stop = CancellationToken()?
    settings = Settings("Hello", Some("the north"))
    serve_with_parallel(listener, Nothing, settings, &config(), &stop, 4)?
    Ok(())
```

An error or trap in `create` or `duplicate`, or text that does not fit the
connection's heap, ends that connection only.

This server asks a backend over a pooled connection. The backend answers each
line with exactly two bytes. Every handler shares the pool, and waiting for the
backend does not block other connections:

```plenty build
import std.bytes
import std.net
import std.net.pool
from std.actor.http.server import Response, ScopedRequest, ServerError, config, serve_scoped_with
from std.net.pool import Acquired, Handle, LeaseError
from std.net.transport import TransportError
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

type HandlerError = AllocError | ServerError | LeaseError | TransportError | RangeError

pub class App:
    backend: Handle

    pub def handle(self: &mut App, request: &ScopedRequest, response: &mut Response) -> Result[(), HandlerError]:
        never = CancellationToken()?
        deadline = deadline_after(&monotonic_now(), &seconds(2u32))?
        mut lease = match self.backend.acquire(&deadline, &never)?:
            case Acquired.Ready(ready):
                ready
            case Acquired.Empty(slot):
                slot.open(&deadline, &never)?
        lease.write_all_before(b"status\n", &deadline, &never)?
        mut answer = std.bytes.with_capacity(2)?
        answer.resize(2, 0u8)?
        lease.read_exact_before(&mut answer, 0, 2, &deadline, &never)?
        # The whole answer has been read, so the next handler can use the
        # connection. After an error it is closed instead.
        lease.release(b"")?
        response.send(200, "text/plain", &answer[:])?
        Ok(())

pub class Apps:
    backend: Handle

    pub def create(self) -> Result[App, AllocError]:
        Ok(App(self.backend))

    pub def duplicate(self) -> Result[Apps, AllocError]:
        Ok(Apps(self.backend))

def main() -> Result[(), AllocError | std.net.NetError | ServerError | LeaseError]:
    pool = std.net.pool.create(std.net.pool.config("127.0.0.1", 9000u16)?)?
    listener = std.net.listen(&std.net.loopback_v4(8787u16), 16)?
    stop = CancellationToken()?
    serve_scoped_with(listener, Nothing, Apps(pool.handle()), &config(), &stop)?
    Ok(())
```

`serve_with_parallel` and `serve_scoped_with_parallel` take a worker count as
their last argument and return a [`ParallelReport`](#parallel-whole-requests).
All workers share the pool.

For services, a blocking pool or an event handler, use
[`serve_application`](actor-http-services.md).

### When the client leaves

A handler that waits for a database or another server normally goes on after
its client has gone, until its own deadline. To stop earlier, pass the token of
`response.disconnected()` to the waits:

```plenty fragment
gone = response.disconnected()?
mut client = self.database.acquire_checked(&deadline, &gone)?
client.query("select amount from stock", &[], &deadline, &gone)?
```

`disconnected(&mut self) -> Result[CancellationToken, ServerError]` works in
every kind of handler, over HTTP and HTTPS.

- The server cancels the token when the client closes or resets the connection,
  or shuts down only its sending side. A client that does the last may still
  read, so the handler should answer as usual.
- The token belongs to one call of the handler. Further calls to `disconnected`
  within it return the same token. After the handler returns, the server never
  cancels that token.
- Requests that the client has already sent stay queued and do not cancel it.
- A wait ends at once, but a long computation has to check `is_cancelled()`
  itself.
- A client that vanishes without closing, for example by losing its network, is
  not noticed. Keep a deadline.
- Like [waits inside a handler](actor.md#waiting-for-socket-io), this needs
  x86-64 or AArch64 GNU/Linux. Elsewhere it returns an error.
- An error returned after a loss ends the connection and counts as failed, like
  any other error of a handler.

Leave out the token where the work must finish without its client. For work that
goes on after the handler returns, see
[holding a response](actor-http-streaming.md#holding-a-response).

### Scoped handlers

When a handler reads only the route or a few fields, use
`serve_scoped`, `serve_tls_scoped`, `serve_scoped_parallel` or
`serve_tls_scoped_parallel`. Each takes the same arguments and returns the
same report and errors as the corresponding complete-request entry point.
The same limits, shutdown, TLS and worker rules apply. The factory returns
an implementation of `ScopedHandler[E]`.

```text
def handle(self: &mut H, request: &ScopedRequest, response: &mut Response) -> Result[(), E]
```

`request.head` is a [CompactHead](http.md#compact-request-heads).
Route on `request.head.destination.path` and `request.head.method`.
Use `for field in request.head.fields():` to read validated name and value
bytes without allocating a list or converting them to strings.
`request.body` is a bounded `Bytes` buffer. For chunked requests,
`request.trailers` is `Some(list[Header])`, including an empty list when
there were no trailer fields. Other requests have `Nothing`.

The callback borrows all of this data. Copy any bytes needed later into
the connection's heap and handle allocation failure. The server keeps
one bounded head buffer while receiving the body. Fragmented input can
also use [decoder scratch space](http-decoder.md#compact-heads). The
same actor heap limit applies to these buffers and to trailer parsing.
Use `RequestHandler` for a movable request or the
[event interface](actor-http-streaming.md) for a streaming body.

### Produce a fixed-length body in the queue

Use `response.respond_buffer(head, size, fill=0u8)?` when the handler knows
the final length and can generate bytes in place. It takes a `ResponseHead`
and a `NonNegative[i64]` length and returns `Result[&mut [u8], ServerError]`.
The writable view covers only the body. Every byte initially contains `fill`.
The response is complete as soon as the call succeeds. Fill the view during
the callback. The connection owns the bytes and resumes short TCP or TLS
writes from its saved offset after the callback returns.

On HEAD the returned view is empty even for a nonzero advertised length.
Iterate over the returned length, or check it before indexing. A 204 or
304 response requires size zero and omits Content-Length. As with `respond`,
the server supplies framing and rejects application Content-Length or
Transfer-Encoding. The encoded head, transmitted body and framing reserve
must fit the available queue. On a head, size or allocation error the caller
can handle the error and send a different response if none was started.
For an already borrowed payload, `send` and `respond` still accept a slice.

## Configuration and bounds

| Field | Default | Meaning |
|---|---:|---|
| `capacity` | 256 | At most this many connection actors; accepted range 1–1000 |
| `heap_limit` | 4 MiB | Budget per connection; accepted range 256 KiB–64 MiB |
| `input_buffer` | 4096 | TCP ciphertext or plaintext input size, at least 64 bytes |
| `output_buffer` | 16704 | TCP transport output ceiling, at least 64 bytes. Starts with at most 4096 bytes per connection and grows on demand |
| `pending_output` | 65536 | Application response queue, including its head; at least 512 bytes |
| `limits` | `std.http.limits()` | Maximum line, head, header count and decoded request body |
| `idle_timeout` | 5 s | Waiting for a request |
| `head_timeout` | 10 s | Receiving a request head |
| `body_timeout` | 30 s | Receiving its body |
| `write_timeout` | 10 s | Stalled transport output |
| `response_timeout` | 60 s | Completing a response |
| `handshake_timeout` | 10 s | Establishing TLS |
| `heartbeat` | 30 s | Silence before the server [probes a WebSocket or event stream](actor-http-sockets.md#timeouts-and-shutdown). Set it after calling `config()` |
| `drain_timeout` | 5 s | Grace period before forced stage shutdown. A server with services takes at most twice this long: once for connections, then once for [services](actor-http-services.md#shutdown) |
| `checkpoint_budget` | 1,024 | Checkpoints per actor turn in this server’s private stage, a `Positive[i64]`. Applies to the acceptor and all connection actors. |
| `max_requests` | 1000 | Maximum requests per connection, a `Positive[i64]` |

The default output ceiling fits 16 KiB of plaintext plus the actor TLS
layer's conservative framing allowance. Setting `output_buffer` to 4096
retains a 4 KiB ceiling. TLS drains ciphertext into reserved TCP output
storage. If transport growth runs out of memory after encryption, TLS
drains the ciphertext through the existing allocation. The HTTP response queue separately owns the bytes that must
survive a partial write and the end of the handler callback.

Zero turns off `idle_timeout`, `head_timeout`, `body_timeout`, `write_timeout`,
`response_timeout`, `handshake_timeout` and `heartbeat`. A zero `drain_timeout`
instead requests immediate teardown. Any of these durations above 146 years
counts as 146 years.

The independent heap, buffer and protocol limits
all apply: increasing `max_body` alone does not increase available memory.
The runtime has at most 1024 live actor heaps per process, including the server's
acceptor and any other stages. Capacity is not a promise that admission can
always reserve another heap or descriptor.

At capacity or when admission cannot reserve a child, the server closes a newly
accepted connection. It does not promise an HTTP `503` response for overload.
HTTP parse refusals use bounded lingering close so unread request bytes do not
immediately turn a completed response into a TCP reset. Its private lingering
state records only whether the 16 MiB drain threshold has been reached, not an
unbounded byte total; transport consumption still uses the full available input.

## Parallel whole requests

`serve_parallel` and `serve_tls_parallel` each dedicate `workers` OS threads to request processing. The calling
thread controls runs and shutdown. Choose an `i64` from 1 to 1024. An out-of-range
count returns `ServerError.InvalidConfig`. To base the count on CPU availability,
read [`std.system.available_parallelism()`](system.md) and pass its `.get()` value after handling the error.
The connection capacity and timer pool are shared across all workers. The server
keeps one admission actor and pins each connection to its assigned worker for
the connection's lifetime. Two connections can run handlers simultaneously.
Requests on one keep-alive connection run in order. With TLS, pass an owned
`std.tls.ServerConfig` after the listener. Each connection owns its TLS session
and performs its handshake, reads, writes and close on its home worker.

The compiler checks the concrete factory, handler, reachable callbacks and
cleanup for worker execution, even with one worker. Named factory functions,
factory values, `str`, owned byte buffers and ordinary numeric fields are supported. A
rejected field is named with the class that declares it. Calls to foreign
code require [worker-safe declarations](../facilities/04-interop/trusted-declarations.md#worker-threads)
as well as the actor blocking rules. Return `Err` from the handler for a
recoverable application failure just as with `serve`.

`ParallelReport` contains the stage-wide `requests`, `rejected`,
`protocol_errors` and `failed` counters, all `u64`, and `drained: bool`. A true
`drained` means admission confirmed it had no connections left during drain. A false value means
the grace period expired. In both cases each worker reclaims its actors and
the controller joins all worker threads before returning. Setup failures and
run errors also release acquired resources. Unsupported actor worker platforms
return `ServerError.Actor(StartError.Unsupported)`. The loopback integration
runs on x86-64 GNU/Linux. Native AArch64 qualification is outstanding.

For a reproducible TLS load check, compile `examples/actor_http_workers.plenty`
and run `python3 examples/actor_http_workers.py EXE --tls --workers 4 --repeats 1 --requests 65536`.
Eight persistent clients verify the test certificate and every response. On
x86-64 GNU/Linux, both the CPU-heavy and mixed runs counted 65,545 completions
(including warmup and shutdown), zero refusals, zero protocol errors and a
completed drain. The two-worker regression separately fills a two-connection
limit, checks that a third handshake is refused, then sends more requests over
both admitted sessions.

## Errors, reports and shutdown

`ServerError` distinguishes invalid configuration and loss of the acceptor,
and preserves allocation, byte-buffer, HTTP, network, TLS, timer, selector,
actor-start and time-range causes in named variants. Application failures are
classified as `Handler`; application error values are not sent to the peer.
Report application-specific diagnostics before returning them when needed,
using an operation that respects the nonblocking callback contract.

Once the server accepts a request head, a handler `Err` produces a generic
`500` if its response has yet to start. An error after output starts closes
the connection. Before a request head arrives, an application callback that
fails or attempts to start a response closes the connection without sending
or counting an HTTP reply. A trap closes the connection without a recoverable HTTP
answer. Isolated construction covers failures before the handler starts too.
It does not retry a partially handled request.

The serial and parallel reports count a response when the connection publishes
its completion to the stage's request counter. The connection does so once,
after the response is finished and both its pending output and the transport's
pending output are empty. This observes the local flush. The peer may still
have unread bytes. Publication precedes resetting the decoder for the next
pipelined request or retiring after the response. Publication requires neither
an acceptor turn nor a mailbox slot.

If the drain deadline expires, the driver shuts down the stage and reads its
final counters. A parallel stage joins its workers before the snapshot. An
increment published before the connection stops counts even if the actor was
subsequently suspended or destroyed. A response whose bytes left the local
queues but whose connection stopped before the increment is absent. The
deadline triggers shutdown and does not timestamp individual responses.

`rejected` counts admission refusals, and `protocol_errors` counts reported
parse failures. The counters saturate at `u64.MAX` and serving can continue
at that limit. The serial report's `actors` field includes the acceptor and
admitted construction attempts. A selector or setup failure returns `Err`.

A connection whose actor ends with an error counts as failed: in
`ParallelReport.failed`, which includes traps, and in the serial report's
`actors.failed`, with traps in `actors.trapped`. This covers a `factory` that
returns `Err`. The server then closes the connection without an answer, drops
the error value and keeps serving.
Connections still open when the drain deadline expires are not counted in
`ParallelReport.failed`.

The variants `Notice.CompletedBy(Address)` and `Notice.Completed` remain
reserved for source compatibility. They have no effect on request accounting.
Applications send `Notice.Message(value)`. The server uses `Resume`,
`Rejected` and `Drain` internally. A connection requesting server shutdown
retries a full admission mailbox with a private 1 ms timer. If the timer
pool is exhausted, a queued continuation can retry. Parallel actors have a
private continuation slot so that even a rolled-back mailbox reservation
can leave a retry eligible. Live application mail and timers still run.

Cancel the external stop token, or call `Response.shutdown_server()` from an
authorized application route, to start draining. Admission stops, and active
responses get the configured grace period. An idle connection closes at once,
without waiting for the client to close its side; a request it had already
received is answered first. After a response, the server waits up to 2 seconds
for the client to close, so that unread input cannot cost it the response.

Admission publishes a stage-owned completion signal after its last child exits.
The driver also checks that the admission actor still exists between runs.
The external driver then calls [stage shutdown](actor.md#actors-and-stages),
even if application mailboxes or timers are full. Early error returns also
drop the stage and reclaim its live heaps. Use [`std.signal.cancel_on`](signal.md#stopping-a-server)
outside the stage to turn process signals into cancellation.

## Reliability boundary

A CPU loop in an ordinary Plenty request handler yields to other connections
at [actor budget checkpoints](actor.md#actors-and-stages). The handler still
owns its connection until it returns. Long synchronous destructors and waits
inside unmarked foreign calls can still delay the entire stage, including forced drain. At the
end of drain, shutdown discards suspended handlers under the same cleanup
limits as a contained trap. Stack overflow and
internal runtime panics remain process-fatal. Traps do not roll back external
effects or run user destructors; foreign-library allocations and process-wide
locks have the [actor runtime's limits](actor.md#limits).

TLS sessions reconstruct their configuration inside the connection actor's heap;
traps reclaim it without retaining retired configurations. Configuration rotation
and repeated fresh server lifecycles can therefore release old TLS configurations.
Size connection heaps for the local certificate, key, trust-anchor and CRL graph;
see [TLS memory ownership](actor-tls.md#memory).
[Event handlers](actor-http-streaming.md) can also use an explicit worker count
and [offload blocking work](actor-blocking.md#http-event-handlers).
They can also hold [WebSockets and event streams](actor-http-sockets.md) open.
Connections can share state through [services](actor-http-services.md).

## Scheduler adapter

`Node[F, H]` is an opaque actor-dispatch adapter with private state. Its public
`started`, `receive` and `spawn` methods implement the lifecycle expected by
[`std.actor`](actor.md#actors-and-stages), using `Context[Notice[M], ServerError]`
and returning `ServerError`. `spawn` returns an optional child node. These
methods advance the server's admission or connection state; applications use
the `serve` entry points instead of constructing or driving nodes directly.
The type and lifecycle methods are public because the existing generic actor
dispatcher checks their visibility across module boundaries. This is a
visibility exception, not a new raw runtime hook.
