# `std.actor.http.server`

HTTP/1.1 with one supervised actor per connection, over plain TCP or TLS.
The server uses the [actor networking](actor-net.md), [actor TLS](actor-tls.md)
and [resumable HTTP decoder](http-decoder.md) modules. Application callbacks
run on one thread by default. Plain whole-request servers can opt into several pinned workers. A contained trap discards the connection's heap and closes
its tracked sockets; admission and unrelated connections continue.

The [qualification record](actor-http-qualification.md) separates tested
behavior from outstanding production-readiness gates. Qualification currently
targets x86-64 GNU/Linux. HTTP/2 and HTTP/3 are outside this implementation.

## Choosing a server

Both HTTP servers remain supported, with different execution contracts.

| Choice | `std.http.server` | `std.actor.http.server` |
|---|---|---|
| Ordinary handlers | Sequential `Exchange` operations, shared handler | Complete bounded `Request`, mutable handler per connection |
| Streaming | Sequential reads and writes on workers | Events, partial writes and explicit resumable state |
| Scheduling | Bounded worker pool; idle heads wait off workers | One thread by default, or explicit workers for plain whole requests. Each connection yields at actor checkpoints |
| Contained failures | Returned errors; runtime traps end the process | Returned errors, handler traps and actor heap exhaustion |
| Existing helpers | Router, uploads, files, WebSockets and SSE | HTTP framing and response primitives; application dispatch |

Choose using the application's failure model, I/O needs and measured workload.
The [comparison harness](actor-http-qualification.md#performance-comparison)
does not assume that either implementation is faster. Actor factories and handlers follow the [actor
blocking-effect rules](actor.md#blocking-effects), including calls made by
their dependencies.

## Complete requests

`Response.send` takes its Content-Type as ordinary `&str`, sharing the existing
string handle in the response header. The body and `send_text` text remain
borrowed views. A selected Content-Type range needs an explicit owned copy.

Start with the runnable [actor HTTP lesson](../../tutorial/11-concurrency/actor-http-server.md).
The simple entry points are:

| Entry point | Contract |
|---|---|
| `serve(listener, factory, &config, &stop)` | Serve plain TCP until shutdown; returns `Result[Report, ServerError]` |
| `serve_parallel(listener, factory, &config, &stop, workers)` | Serve plain TCP with an explicit worker count. Returns `Result[ParallelReport, ServerError]` |
| `serve_tls_parallel(listener, tls, factory, &config, &stop, workers)` | Serve whole requests over TLS on an explicit worker count. Returns `Result[ParallelReport, ServerError]` |
| `serve_tls(listener, tls, factory, &config, &stop)` | The same lifecycle using an owned `std.tls.ServerConfig` |
| `config()` | Default configuration, without starting a server |

The server takes ownership of the listener and factory, and of a supplied TLS
configuration. A failed setup releases these resources; they are not returned
for retry. This differs from a queue's failed submission: `serve` owns the
server lifecycle, including cleanup after an error. Configuration and the stop
token are borrowed for the call.

`factory` is a named function returning `Result[H, FE]`. The server calls it
inside each connection's heap. `H` implements `RequestHandler[E]`:

```text
def handle(self: &mut H, request: Request, response: &mut Response) -> Result[(), E]
```

The handler persists across requests on that connection. It is not shared
across connections. Factory and handler error types may differ. Its stored
fields must obey the [actor heap boundary](actor.md#the-spawn-hook):
use owned `Bytes` for persistent text, not `str`, shared owners or locks.
Closures with captured state do not cross that boundary. Build connection
state in the factory instead of allocating it outside the actor heap.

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

## Configuration and bounds

| Field | Default | Meaning |
|---|---:|---|
| `capacity` | 256 | At most this many connection actors; accepted range 1–1000 |
| `heap_limit` | 4 MiB | Budget per connection; accepted range 256 KiB–64 MiB |
| `input_buffer`, `output_buffer` | 4096 each | TCP ciphertext or plaintext transport buffers; at least 64 bytes |
| `pending_output` | 65536 | Application response queue, including its head; at least 512 bytes |
| `limits` | `std.http.limits()` | Maximum line, head, header count and decoded request body |
| `idle_timeout` | 5 s | Waiting for a request |
| `head_timeout` | 10 s | Receiving a request head |
| `body_timeout` | 30 s | Receiving its body |
| `write_timeout` | 10 s | Stalled transport output |
| `response_timeout` | 60 s | Completing a response |
| `handshake_timeout` | 10 s | Establishing TLS |
| `drain_timeout` | 5 s | Grace period before forced stage shutdown |
| `checkpoint_budget` | 1,024 | Checkpoints per actor turn in this server’s private stage, a `Positive[i64]`. Applies to the acceptor and all connection actors. |
| `max_requests` | 1000 | Maximum requests per connection, a `Positive[i64]` |

Zero phase durations disable those phase timers. A zero drain duration instead
requests immediate teardown. The independent heap, buffer and protocol limits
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
owned byte buffers and ordinary numeric fields are supported. Calls to foreign
code require [worker-safe declarations](../facilities/04-interop/trusted-declarations.md#worker-threads)
as well as the actor blocking rules. Return `Err` from the handler for a
recoverable application failure just as with `serve`.

`ParallelReport` contains the stage-wide `requests`, `rejected` and
`protocol_errors` counters, all `u64`, and `drained: bool`. A true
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

A handler `Err` produces a generic `500` when a response has not started.
After output has started, an error closes the connection rather than adding a
second response. A trap closes the connection without a recoverable HTTP
answer. Isolated construction covers failures before the handler starts too.
It does not retry a partially handled request.

`Report.actors` is the underlying actor `Stats`; it includes the acceptor and
admitted construction attempts. `requests` counts completed responses,
`rejected` counts admission refusals, and `protocol_errors` counts reported
parse failures. These observation-only counters saturate at `u64.MAX`;
completion credit, admission and shutdown still progress normally at that limit.
The stage owns the counters, so forced drain includes events admission already
counted even if the acceptor is suspended when the deadline expires.
A selector or setup failure returns `Err` instead of a report.

A connection submits one completion at a time and waits for admission to
acknowledge it before starting another request. A full admission mailbox uses
a private 1 ms retry timer instead of runnable retries on every scheduling
round. Live application messages and timers continue to dispatch while it
waits; retirement retains pending completion and shutdown control. If the
shared timer pool is exhausted, the connection keeps at most one runnable
retry queued. If that retry finds admission full again, its replacement stays
marked as queued until the connection consumes it. On a parallel stage, a
refused self-send can also mean other workers have reserved every mailbox
slot for copies that may fail. Each actor has one private continuation slot
that lets the connection or acceptor retry even if every copy rolls back.
The home worker serves eligible ordinary mail first and clears the private
slot before invoking its callback.
Admission retains at most one pending acknowledgement per connection and retries
it when the child's mailbox is full. This bounds the added queue by `capacity`;
the stage reserves one additional timer record per connection. Phase deadlines
and the external forced-drain deadline continue to apply.

`Notice.CompletedBy(Address)` submits completion credit and `Notice.Completed`
returns it. These variants, `Resume`, `Rejected` and `Drain` are reserved for
server control; applications send `Notice.Message(value)`. The additional enum
variant requires updating exhaustive matches over `Notice`.

Cancel the external stop token, or call `Response.shutdown_server()` from an
authorized application route, to start draining. Admission stops, idle
connections close, and active responses get the configured grace period.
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
[Event handlers](actor-http-streaming.md) can also use an explicit worker count. WebSocket upgrades, dedicated
actor SSE helpers and blocking-work offload remain outside this module.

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
