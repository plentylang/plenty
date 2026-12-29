# Protocol clients shared by threads and actors

> **Status: Not implemented.** Actors can already
> [wait for sockets inside a handler](../design/stdlib/actor.md#waiting-for-socket-io);
> the common transport, actor-safe entropy and connection pool are proposed.
> B103 in the [backlog](../backlog.md) tracks the work.

Plenty should support many network protocols, starting with Redis and
PostgreSQL. Each client must work in an ordinary program and in an actor, such
as a handler of the [actor HTTP server](../design/stdlib/actor-http-server.md),
without a second implementation.

## Decision

Choose the structure by when the client must read:

| Protocol | Examples | Structure |
| --- | --- | --- |
| Only while waiting for an answer | Redis commands, PostgreSQL queries, MySQL, SMTP | One sequential client, generic over its transport |
| At any time | WebSocket, Redis subscriptions, PostgreSQL `LISTEN`, MQTT, HTTP/2 | A [session without I/O](sans-io-protocols.md) with a sequential and an actor driver |

PostgreSQL can also send notices and parameter changes unprompted. A sequential
client handles them during its next read.

A sequential client works in both places because a socket wait inside an actor
handler parks the actor and frees its stage. The program needs no `async`
variant of the client or its callers.

A parked handler receives no mail until it returns. It cannot react to a
disconnected HTTP client, a timer or `Stop`. Every operation therefore takes a
`Deadline` and a `CancellationToken`. A protocol that must handle its peer and
its mailbox together needs the session structure.

Both structures keep parsing and serialization in functions without I/O, so
tests can supply split and malformed input directly.

## Evidence

Probes on 2026-12-29 used a serial stage on x86-64 GNU/Linux and a loopback
server that sent its reply in three delayed pieces. One generic function,
`ping[T: Wire](wire: &mut T, ...)`, wrote a Redis `PING` and read the reply.

| Probe | Result |
| --- | --- |
| `ping` over TCP from `main` and from an actor | Both succeeded; another actor's 50 ms timer ran nine times during the actor's call |
| `ping` over `TlsStream` from an actor | Succeeded, with nine timer runs |
| `std.http.client` in a handler | Rejected: its pool acquires a mutex |
| `std.secrets` in a handler | Rejected: the entropy read can wait |
| A `TcpStream` in a message, on serial and parallel stages | Rejected: sockets cannot be copied |

The probes show that the structure works. They do not measure throughput,
memory or behavior under load. The compiler reports each rejected dependency
with its call path, so an unsuitable client fails to compile instead of
stalling a stage.

## Shared parts

### Transport

The HTTP client and server each declare a `Transport` protocol. Both have
`read_before` and `write_before`; they differ in error type, and the server
adds `shutdown`. Add one protocol for deadline-bounded byte streams, implemented
for TCP and TLS, and use it in every new client. Decide whether the HTTP
modules can adopt it without breaking their public API.

PostgreSQL, MySQL and SMTP start in plaintext and then change the same
connection to TLS. The protocol, or a second one for connections that support
it, must include that step.

The error type is the main open question. A concrete transport error is simple
to use. A type parameter preserves more detail but appears in every signature.

### Entropy

PostgreSQL SCRAM authentication and WebSocket masking need secure random bytes.
Add one operation for threads and actors that never waits and never falls back
to a weaker source:

| Platform | Call |
| --- | --- |
| Linux | `getrandom` with `GRND_NONBLOCK`; an error if the system generator is not yet initialized |
| macOS | `getentropy`, as `std.secrets` uses now |
| Windows | `BCryptGenRandom`, as `std.secrets` uses now |

The macOS and Windows calls have no option to refuse a wait. Confirm that they
are acceptable in a handler before supporting clients there. This operation also
supplies the masking keys that an actor WebSocket client lacks.

### Cryptography

SCRAM-SHA-256 needs PBKDF2, which `std.crypto` does not provide. The runtime's
`ring` dependency implements it. Coordinate the API with the password functions
in B67 of the [backlog](../backlog.md).

The server chooses the iteration count, and a native derivation cannot yield its
stage. The client must reject counts above a configurable limit. Measure whether
the default limit is fast enough for a handler or the derivation must run in a
[blocking pool](../design/stdlib/actor-blocking.md).

MySQL 8's default `caching_sha2_password` sometimes needs the password itself.
The client sends it only over TLS. Without TLS, the server expects RSA-OAEP
encryption, which `std.crypto` lacks; the first version returns an error
instead.

### Connection pool

Reuse avoids repeating TCP, TLS and authentication for each request. The
[connection pool](protocol-clients/connection-pool.md) lends authenticated
connections to threads and actors.

## Delivery order

| Step | Work | Continue when |
| --- | --- | --- |
| 1 | Prototype the pool with TCP and TLS | The [prototype gates](protocol-clients/connection-pool.md#prototype-gates) pass |
| 2 | Common transport and nonblocking entropy | One test client passes over TCP and TLS, on a thread and in an actor |
| 3 | Redis commands | Handlers on a parallel stage share a pool under load |
| 4 | PostgreSQL: SCRAM, parameterized queries, transactions, cancellation | Works directly and through PgBouncer in transaction mode |
| 5 | MySQL and MariaDB, with TLS for full `caching_sha2_password` authentication | Steps 3 and 4 needed no change to the shared parts |

Publish the clients as packages. The transport, entropy operation and pool
belong in `std`, since they need runtime support or are shared by packages.

PgBouncer limits connections across processes; the pool saves connection setup
within one. The PostgreSQL client must therefore not assume that session
settings or named prepared statements survive a transaction.

## Alternatives

| Alternative | Why it is not the default |
| --- | --- |
| A session and two drivers for every protocol | Costs explicit state and driver code that request/response protocols do not need |
| Separate blocking and actor clients | Doubles the protocol code, tests and fixes |
| Bindings to `libpq`, `hiredis` and similar libraries | Their socket waits block the stage, and each adds a native dependency |
| Blocking clients in a [worker pool](../design/stdlib/actor-blocking.md) | Occupies a thread for each waiting query and passes only bytes |

## Open questions

- Should cancellation reach a parked handler when its HTTP client disconnects?
  Without it, a query runs until it finishes or reaches its deadline.
- Can large results stream through a borrowed row reader without buffering?
- Which targets come first? Parked socket waits exist on x86-64 and AArch64
  GNU/Linux only.
