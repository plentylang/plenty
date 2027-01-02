# Standard library

Import modules from the reserved `std` namespace. Their sources and built-in
facilities ship with the compiler, so imports work offline without Cargo,
rustc, or a source installation. Names available without imports belong to
the [prelude](../language/02-source/names.md) and [built-in facilities](../facilities/index.md).

Native builds need a [linker](../toolchain/01-building/linking.md).
Programs that use native operations from [dataframes](dataframe-engine.md) or
[linear algebra](linalg.md) need the corresponding engine. An unused import alone needs neither.
Package executables importing a [GUI backend](gui-build.md) need its source
toolchain and locked native dependencies.

## Modules

<div class="text-comparison text-comparison-table" role="region" aria-label="Standard library modules" tabindex="0">

| Module | Contents | Error type |
|---|---|---|
| [`std.actor`](actor.md) | Supervised serial and parallel actors with isolated heaps, bounded mailboxes, timers, request-reply and restart | `ParallelStageError`, `ParallelStartError[N]`, `StartError`, `Undelivered[M]`, `TimerError`, `RequestError[M]` |
| [`std.actor.net`](actor-net.md) | Actor-per-connection TCP with admission limits, backpressure, deadlines and nonblocking lookup | `NetError`, `TimerError`, `BytesError` |
| [`std.actor.tls`](actor-tls.md) | TLS sessions in connection actors with plaintext backpressure | `TlsError`, `TimerError` |
| [`std.actor.blocking`](actor-blocking.md) | Bounded offload workers with independent byte payloads, typed completions and cancellation | `BlockingError`, `BlockingSubmitError` |
| [`std.actor.http.server`](actor-http-server.md) | HTTP/1.1 and HTTPS connection actors with bounded or streaming handlers, [WebSockets and event streams](actor-http-sockets.md), [shared services](actor-http-services.md), deadlines and draining | `ServerError` |
| [`std.actor.pubsub`](actor-pubsub.md) | Topics between the actors of a stage, over supervised shards with bounded mailboxes | `PubSubError`, `PublishError` |
| [`std.actor.webapp`](actor-webapp.md) | Phoenix channels, [services](actor-webapp-services.md), presence and [logging out](actor-webapp-logout.md) beside the pages of one web application | `SocketError`, `ServerError` |
| [`std.actor.webapp.assets`](actor-webapp-assets.md) | Browser scripts for live pages: Phoenix's channel client and the page patcher | — |
| [`std.actor.webapp.live`](actor-webapp-live.md) | Pages whose state stays on the server and that send the browser only what changed | `LiveError[E]` |
| [`std.actor.webapp.origin`](actor-webapp-origin.md) | Origin rules for WebSocket handshakes: same host, exact origins and subdomain wildcards | `OriginError` |
| [`std.actor.webapp.page`](actor-webapp-page.md) | HTML document around a rendered page, security policy, and fixed assets with `ETag` | `PageError` |
| [`std.actor.webapp.presence`](actor-webapp-presence.md) | Who is on a topic, in the messages of phoenix.js's `Presence` class | `PresenceError` |
| [`std.actor.webapp.reply`](actor-webapp-reply.md) | Complete responses, redirects, and sending them while the client reads | `ServerError` |
| [`std.actor.webapp.site`](actor-webapp-site.md) | Whole requests and small forms, with an origin check for methods that change something | The application's, usually `SiteError` |
| [`std.actor.webapp.session`](actor-webapp-session.md) | Visitor sessions in signed, expiring cookies | `SessionError` |
| [`std.actor.webapp.token`](actor-webapp-token.md) | Signed bytes or JSON claims with a purpose, an expiry and secret rotation | `TokenError` |
| [`std.actor.webapp.wire`](actor-webapp-wire.md) | Phoenix channel frames: bounded JSON text and binary encoding, without I/O | `WireError` |
| [`std.alloc`](alloc.md) | Explicit system and custom allocators, budgets and pools, fixed-capacity and inline static collections, growth protocols and safe byte blocks | `AllocError`, `BoxError[T]`, `CapacityError[T]`, `LayoutError`, `RegistrationError[P]` |
| [`std.archive`](archive.md) | TAR and ZIP streams with bounded extraction and explicit link policies | `ArchiveError` |
| [`std.atomic`](atomic.md) | Inline atomic integers and booleans with compile-time checked orderings, and fences | None |
| [`std.bigint`](bigint.md) | Signed arbitrary-precision integers, fallible arithmetic, bounded radix conversion and inline small values | `BigIntError` |
| [`std.bytes`](bytes.md) | Compact owning byte buffers with checked ranges, explicit copies and validated text conversion | `BytesError` |
| [`std.cache.lru`](cache-lru.md) | Fixed-capacity least-recently-used caches with constant-time lookup and eviction | `AllocError` |
| [`std.channel`](channel.md) | Bounded channels, endpoints and selection | Channel/send/receive/selection errors |
| [`std.cli`](cli.md) | Explicit typed options/positionals, repeatable values, generated help and lossless path arguments | `CliError` |
| [`std.cli.ansi`](cli-ansi.md) | Chainable terminal colors and text attributes with automatic stdout detection | `FormatError` |
| [`std.cli.fileinput`](cli-fileinput.md) | Buffered fallible UTF-8 lines across native paths or command-line files, with stdin fallback | `FileInputError` |
| [`std.cli.progress`](cli-progress.md) | Terminal-only stderr bars and spinners with counts, rates, ETA and throttled redraws | `ProgressError` |
| [`std.collections`](collections.md) | Frequency counters and owned binary heaps | `AllocError`, `OverflowError[i64]`, `CounterAddError[K]` |
| [`std.complex`](complex.md) | Double-precision complex arithmetic, polar form, elementary functions and display | None |
| [`std.decimal`](decimal.md) | Exact 38-digit arithmetic, scale-preserving display, rounding and amount splitting | `ParseError`, `RangeError`, `OverflowError[Decimal]`, `AllocError`, `FormatError` |
| [`std.compress`](compress.md) | Bounded gzip, zlib, DEFLATE and Brotli compression of buffers and `std.io` streams, and CRC-32 | `CompressError` |
| [`std.concurrent`](concurrent.md) | Executors, futures and parallel operations | Pool/submission/future/parallel errors |
| [`std.crypto`](crypto.md) | Digests, HMAC, BLAKE3 hashing/key derivation, constant-time comparison, AEAD encryption, Ed25519, X25519, and HKDF over `std.bytes` | `CryptoError`, `AdvancedError` |
| [`std.csv`](csv.md) | Streaming CSV readers and writers over `std.io` with explicit dialects, size limits, and positioned errors | `CsvError` |
| [`std.dataframe`](dataframe.md) | Optional Polars analytical expression plans, typed nullable columns, schema inspection, grouping, and CSV/Parquet I/O | `DataFrameError` |
| [`std.db.kv`](kv.md) | Ordered byte-key maps, atomic transactions and bounded scans over a versioned SQLite store | `KvError` |
| [`std.db.sqlite.rows`](sqlite-rows.md) | Named SQL columns decoded into serial classes, with atomic list append | `SerialError[ReadError]` |
| [`std.db.sqlite`](sqlite.md) | Prepared SQLite statements, typed parameters and reads, rollback-on-drop transactions and value-size limits | `DbError` |
| [`std.deque`](deque.md) | Owned generic ring buffers with constant-time removal at either end | `AllocError` |
| [`std.experimental.alloc`](experimental-alloc.md) | Experimental retained allocators, safe byte blocks and generic owned lists; not builtin allocator selection | `AllocError` |
| [`std.diff`](diff.md) | Myers and patience diffs for text, bytes and lists, including unified output | `AllocError` |
| [`std.encoding`](encoding.md) | Hex, base32/base64, MIME and custom alphabets, plus endian-aware integer and float packing | `EncodingError` |
| [`std.env`](env.md) | Environment variables as text or bytes, a detached snapshot, and the working directory | `IoError` |
| [`std.error`](error.md) | Explicit error mapping, operation/path context, descriptions, and standard-error reports | Mapper-selected error, `Context[E]`, `AllocError` |
| [`std.fmt`](fmt.md) | Writer-generic value/report formatting, bounded output and fallible strings | `FormatError` |
| [`std.fs`](fs.md) | Directory walks, metadata, links, canonical paths, rooted operations, temporary resources, bounded copies, deletion and globbing | `IoError`, `AllocError`, `WalkError`, `FsError`, `TreeCopyError` |
| [`std.fs.dirs`](fs/dirs.md) | Home and XDG configuration, cache, data and state directories | `IoError` |
| [`std.fs.lock`](fs/lock.md) | Owned Linux shared/exclusive advisory locks, nonblocking and cancellable deadline acquisition | `LockError` |
| [`std.fs.watch`](fs/watch.md) | Bounded Linux filesystem change batches, rename cookies, overflow and readiness waits | `WatchError`, `WaitError` |
| [`std.graph`](graph.md) | Directed and undirected graphs, stable handles, traversal, shortest paths, ordering, components and spanning trees | `AllocError`, `GraphError` |
| [`std.gui.immediate.egui`](gui-egui.md) | Single-pass labels, buttons and bounded editable text with checked responses | `EguiError` |
| [`std.gui.retained.iced.shader`](gui-iced-widgets/shader.md) | Opt-in wgpu fragment expressions | `IcedError` |
| [`std.gui.retained.iced`](gui-iced.md) | Retained model updates and validated row, column, text and button snapshots | `IcedError` |
| [`std.http`](http.md) | HTTP/1.1 headers and streamed fixed-length, chunked or close-delimited bodies | `HttpError` |
| [`std.http.decoder`](http-decoder.md) | Resumable bounded HTTP/1.x request framing over caller-supplied bytes, without I/O | `HttpError` |
| [`std.http.body`](http-body.md) | Bounded form, JSON and multipart request bodies with unnamed temporary upload files | `BodyError` |
| [`std.http.client`](http-client.md) | Pooled HTTP/1.1 requests with deadlines, cancellation, bounded redirects, proxies and idempotent replay | `ClientError` |
| [`std.http.cookie`](http-cookie.md) | Lenient cookie parsing and injection-checked Set-Cookie fields with secure defaults | `CookieError` |
| [`std.http.files`](http-files.md) | Rooted static files with symlink protection, media types and conditional requests | `FilesError` |
| [`std.http.https`](http-client.md#https) | `std.http.client` for `https` URLs through [`std.tls`](tls.md), verified by default, with `CONNECT` tunnels through a proxy | `ClientError` |
| [`std.http.proxy`](http-proxy.md) | The client address and scheme behind explicitly trusted reverse proxies; deployment guidance | `ProxyError` |
| [`std.http.routes`](http-routes.md) | Method and path patterns with captures, storable in an actor node | `RouteError` |
| [`std.http.server`](http-server.md) | HTTP/1.1 routing, bounded workers and admission, parked idle connections, deadlines and graceful shutdown | `ServerError` |
| [`std.http.sse`](sse.md) | Server-Sent Events with per-event flushing, retry hints and disconnect detection | `SseError` |
| [`std.http.tls`](http-server.md#https) | `std.http.server` over [`std.tls`](tls.md), with handshake deadlines | `ServerError` |
| [`std.http.typed`](http-typed.md) | Typed head parsing and writes, fixed/chunked/close-delimited bodies, and guarded connection recovery with concrete causes and progress | `FramingError[E]`, `Partial[E]` |
| [`std.http.websocket`](websocket.md) | RFC 6455 server and client handshakes, bounded messages, pings and shutdown | `WebSocketError` |
| [`std.http.websocket.session`](websocket-session.md) | The WebSocket protocol without I/O, for other transports and event loops | `SessionError` |
| [`std.http.wss`](websocket.md#wss) | `std.http.websocket` clients for `wss` URLs through [`std.tls`](tls.md) | `WebSocketError` |
| [`std.image`](image.md) | Owned 8-bit pixel buffers, bounded PNG decoding and encoding, cropping, colour conversion and resizing | `ImageError` |
| [`std.io`](io.md) | Byte streams, partial progress, retries, buffering, file and process adapters, and binary memory cursors | `StreamError`, `Partial`, `CopyError`, `CloseError`, `BinaryError` |
| [`std.io.typed`](io-typed.md) | Streams with caller-defined errors, buffering, adapters and exact read, write and copy helpers | `StepError[E]`, `Partial[E]`, `CopyFailure[R, W]` |
| [`std.serial`](serial.md) | Format-neutral typed codecs, derived or handwritten class/enum hooks, canonical bytes, and typed error paths | `SerialError[E]` |
| [`std.json`](json.md) | Strict bounded JSON event decoding, validating encoding and value trees | `JsonError` |
| [`std.jwt`](jwt.md) | Compact JWS signing and verification, key-bound algorithms and explicit-clock claim checks | `JwtError` |
| [`std.log`](log.md) | Structured log events sent to logfmt, bounded memory or a nonblocking channel | `LogError` |
| [`std.markdown`](markdown.md) | CommonMark 0.31.2 parsing into events and HTML rendering, under input, depth, and output limits | `MarkdownError` |
| [`std.template`](template.md) | Bounded Jinja-style text templates with explicit JSON values, HTML escaping, conditions, loops, named inheritance and [differences between renders](template-segments.md) | `TemplateError` |
| [`std.math`](math.md) | Floating-point functions, checked rounding, integer algorithms, integer and float helpers, and constants | `MathError`, `OverflowError[T]` |
| [`std.mime`](mime.md) | RFC 9110 media types, parameters, range matching and file extensions | `ParseError`, `AllocError` |
| [`std.net`](net.md) | TCP listeners and streams, UDP sockets, IP addresses and name lookup, with deadlines and cancellation | `NetError` |
| [`std.net.pool`](net-pool.md) | Connections to one server, lent to threads and actors in turn | `LeaseError` |
| [`std.net.transport`](net-transport.md) | One byte stream for protocol clients over TCP or TLS, with buffered input and an upgrade to TLS | `TransportError` |
| [`std.numeric`](numeric.md) | Shared `NumericError`/`Report` and accurate `f64` grids, summation (`fsum`), dot product, norm, differences, polynomial evaluation, fitting (`polyfit`) and roots (`roots`) | `NumericError` |
| [`std.numeric.differentiate`](numeric-differentiate.md) | Scalar Ridders/Richardson differentiation (orders 1–4) plus finite-difference `gradient`, `jacobian` and `hessian` | `NumericError` |
| [`std.numeric.fft`](numeric-fft.md) | Arbitrary-length complex and real Fast Fourier Transforms (`fft`, `ifft`, `rfft`, `irfft`) and frequency grids (`fftfreq`, `rfftfreq`) | `NumericError` |
| [`std.numeric.integrate`](numeric-integrate.md) | Adaptive Gauss–Kronrod quadrature (`quad`, finite and infinite limits), `trapezoid`, `simpson`, and ODE initial-value solvers (`solve_ivp`, stiff `solve_ivp_radau`) | `NumericError` |
| [`std.numeric.interpolate`](numeric-interpolate.md) | Piecewise linear, cubic spline (natural, clamped, not-a-knot) and monotone PCHIP 1-D interpolation | `NumericError` |
| [`std.numeric.optimize`](numeric-optimize.md) | Scalar and multivariate root finding, scalar and multivariate minimization (Nelder–Mead, BFGS, L-BFGS-B), nonlinear least squares, `curve_fit` and dense linear programming (`linprog`) | `NumericError` |
| [`std.numeric.special`](numeric-special.md) | Gamma, log-gamma, digamma, beta, regularized incomplete gamma/beta with inverses, and `erf`/`erfc`/`erfinv`/`erfcinv` | `NumericError` |
| [`std.order`](order.md) | The three-way comparison result `Order`, with `reverse` and `then`; also a prelude name | None |
| [`std.path`](path.md) | Lossless Linux paths, lexical operations, checked text conversion and escaped display | `IoError`, `AllocError` |
| [`std.process`](process.md) | Child processes with explicit arguments, pipes, bounded output, signals and reaping | `IoError`, `StreamError` |
| [`std.random`](random.md) | Caller-owned seeded generators with unbiased ranges, shuffling, and index sampling; not for secrets | `RandomError` |
| [`std.ready`](ready.md) | Readiness waits on pipes and other handles, bounded by a deadline and a cancellation token | `WaitError` |
| [`std.regex`](regex.md) | Linear-time text and byte regexes with captures, split and replacement under resource limits | `RegexError` |
| [`std.report`](report.md) | Bounded human-readable report rendering with `std.fmt` | `FormatError` |
| [`std.secrets`](secrets.md) | Operating-system entropy: secret bytes, hex and base64url tokens, and unbiased integers, with no fallback source | `SecretsError` |
| [`std.shlex`](shlex.md) | Shell-style word splitting and POSIX argument quoting, without execution or expansion | `ShlexError`, `AllocError` |
| [`std.sketch`](sketch.md) | Bounded distinct counts, sampled quantiles and frequent-item bounds with versioned checkpoints | `SketchError`, `AllocError`, `BytesError` |
| [`std.sketch.xor`](sketch-xor.md) | Static approximate membership over numeric identities with bounded construction | `SketchError`, `AllocError`, `BytesError` |
| [`std.sketch.cuckoo`](sketch-cuckoo.md) | Scalable approximate membership with bounded growth and receipt-directed deletion | `SketchError`, `AllocError`, `BytesError` |
| [`std.signal`](signal.md) | Wait or select on SIGTERM and SIGINT, or cancel a token on receipt | `SignalError`, `WaitError` |
| [`std.simd`](simd.md) | Portable fixed-lane values, masks, checked and wrapping arithmetic, selection, and bounded list loads/stores | None |
| [`std.stat`](stat.md) | Descriptive f64 statistics, inclusive quantiles, and continuous/discrete probability distributions with explicit RNG sampling | `StatError` |
| [`std.plot`](plot.md) | Layered charts from owned columns, `@serial` records, or record accessors, validated mappings, grouped statistics, and deterministic SVG/PNG output | `PlotError` |
| [`std.plot.dataframe`](plot-dataframe.md) | Bridge from `std.dataframe` frames and `Expr` aesthetics into `std.plot` with required-column extraction | `FramePlotError` |
| [`std.linalg`](linalg.md) | Dense f64 matrices, products, solves, LU, QR, Cholesky, SVD and eigen decompositions through an optional faer engine | `AllocError`, `LinalgError` |
| [`std.sync`](sync.md) | Cancellation tokens, `Mutex`, typed deadline waits, pool results and first-success races | `AllocError`, `RaceError` |
| [`std.system`](system.md) | CPU availability and bounded Linux procfs snapshots of system, storage and process metrics | `IoError`, `SystemError` |
| [`std.tempfile`](tempfile.md) | Owned temporary files and self-cleaning directories with context managers and ownership transfer | `IoError`, `FsError`, `StreamError`, `AllocError` |
| [`std.test`](test.md) | Reporting assertions, self-cleaning scratch directories, seeded generators, fake clocks and streams | `TestError` |
| [`std.text`](text.md) | Indexed borrowed fields, bounded builders, joining, scalar/word wrapping, shortening and indentation | `TextError` |
| [`std.thread`](thread.md) | Explicit scoped thread and owned-job imports | `ThreadError`, `SpawnError[F]` |
| [`std.time`](time.md) | Checked durations, monotonic instants and deadlines, wall timestamps, and sleep | `RangeError` |
| [`std.tls`](tls.md) | TLS 1.2/1.3 TCP streams, certificate verification, client authentication, ALPN, deadlines and cancellation | `TlsError` |
| [`std.toml`](toml.md) | Bounded TOML 1.0 parsing, value-tree writing and format-preserving edits | `TomlError` |
| [`std.unicode`](unicode.md) | Unicode 17 normalization, combining classes, and Mark classification | `TextError` |
| [`std.units`](units.md) | SI dimensions, prefixed and common units, physical constants, and dimension-aware square roots, sums and trigonometry over `Quantity` | `MathError`, `RangeError` |
| [`std.units.catalogue`](units-catalogue.md) | Every SI prefix on every SI unit and the other named units of NIST SP 811 | None |
| [`std.url`](url.md) | Strict RFC 3986 absolute URL parsing and formatting without normalization, component-aware percent encoding, and query pairs | `UrlError` |
| [`std.uuid`](uuid.md) | UUID values, canonical text and network bytes, random v4 and timestamp-prefixed v7 generation | `ParseError`, `BytesError`, `SecretsError`, `RangeError` |
| [`std.xml`](xml.md) | Bounded UTF-8 XML event readers and validating stream writers, without DTDs or external entities | `XmlError` |

</div>

[Standard library conventions](conventions.md) states the naming, error,
parameter and type rules public modules follow, and where modules still differ.

Planned modules appear only in the [backlog](../../backlog.md). The tutorial
introduces the library in
[Use the standard math library](../../tutorial/07-modules/03-standard-math.md),
[Enumerate and classify paths](../../tutorial/08-resources/21-directories.md), and
[Prune before descending](../../tutorial/08-resources/22-walking.md).

Clients for PostgreSQL, MySQL, MariaDB, Redis and Valkey are
[packages](client-packages.md) outside `std`.

## Importing a standard module

Standard modules use the ordinary
[import forms](../language/02-source/modules.md):

```plenty fragment
import std.math
import std.math as math
from std.math import sqrt, pi
from std.math import MathError as Error
```

An import binds only the names it lists. `import std.math` requires the full
`std.math.sqrt` qualification; an alias shortens it.

`std` is reserved. Each of these is an error:

- a `std` directory, `std.plenty`, or `std.plentyi` in the source root;
- a declaration named `std`;
- an import that binds a non-standard module as `std`.

An unknown standard module, including a bare `import std`, is an error that
lists the available modules. It never falls back to a local file.

## How standard modules are compiled

A standard module passes through ordinary parsing, visibility checks, type
checking, specialization, and native emission. Its private helpers stay private.
Repeated imports, through any alias or dependency path, share its nominal
types, so a `MathError` from one module equals a `MathError` from another.
The [scope rationale](../../proposals/standard-library-scope.md#plenty-or-native)
records when a module uses a native library instead of Plenty source.

The four concurrency modules export canonical builtin identities instead of
wrapper functions. Their imports reach the existing ownership and worker checks
directly, including scoped joins and blocking-wait diagnostics. Their prelude
spellings remain available. Importing one of these under its own builtin name
is permitted only when it denotes the same builtin; unrelated name collisions
remain errors. Generic constructor and error aliases retain the same types.

Embedded modules have toolchain identities such as `std/math.plenty`,
independent of the installation path. A diagnostic located inside a standard
module, such as a note on a generic helper instantiated with an unsupported
type, uses that name. The source-only APIs (`check_source`, `compile_source_*`)
have no source root, so they can import `std` modules but not project modules.

The [runtime packaging](../toolchain/02-architecture/runtime.md) page describes
how the sources ship with the compiler.

## Reading a module page

Each module page gives the signatures of its public functions and explains

- whether it returns a plain value or a `Result`, and which error variants it
  reports,
- whether it borrows or consumes its arguments,
- whether it allocates, and
- the limits that differ from the Python module of the same name.

Recoverable failures use typed errors: `std.math` defines `MathError`, while
`std.path` and `std.fs` share the native `IoError` and storage `AllocError`.
The filesystem walker adds `WalkError` to retain attempted paths and operations.
`?` propagates an error to a caller returning the same error type or
[`Failure`](../language/08-errors/01-sums-and-propagation.md).
[`std.error`](error.md) states the conventions modules follow for typed causes,
native codes, and allocation failure. Module functions accept
[named arguments and defaults](../language/06-functions/01-signatures-and-calls.md).
For the exact declaration, including defaults, hover over a function in an
editor using the [Plenty language server](../toolchain/01-building/language-server.md).

Defaults across modules (module pages note only exceptions):

- **Borrowed text inputs:** Read-only text parameters accept
  [`&strview`](text-input-views.md) (whole `str`, `&str`, or `&text[start:stop]`
  substring ranges) without a caller-side copy; APIs that retain a string handle
  or define protocol callbacks take ordinary `&str`
  ([ownership conventions](conventions.md#ownership)).
- **Implementation and targets:** Unless a module notes a wrapped native
  library, optional engine, or platform limit, it is written in checked Plenty
  and available on the supported native targets.

## Acknowledgements

- The breadth of [Python's standard library](https://docs.python.org/3/library/index.html) motivated the module catalogue.
