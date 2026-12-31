# Protocol clients shared by threads and actors

> **Status: Partly implemented.** The common
> [transport](../design/stdlib/net-transport.md) and
> [connection pool](../design/stdlib/net-pool.md) exist, and the pool
> [passed its gates](../development/connection-pool-qualification.md).
> Actor handlers can draw [secret bytes](../design/stdlib/secrets.md#actor-handlers)
> and derive [PBKDF2 keys](../design/stdlib/crypto-advanced.md#pbkdf2-hmac-sha-256),
> and can be [built from a value](../design/stdlib/actor-http-server.md#factories-with-settings) such as
> a pool's handle. The Redis and PostgreSQL clients are complete; the MySQL
> client logs in.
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
| `std.secrets.os()` in a handler | Rejected: the entropy read can wait |
| A `TcpStream` in a message, on serial and parallel stages | Rejected: sockets cannot be copied |

The probes show that the structure works. They do not measure throughput,
memory or behavior under load. The compiler reports each rejected dependency
with its call path, so an unsuitable client fails to compile instead of
stalling a stage.

## Shared parts

### Transport

The HTTP client and server each declare a `Transport` protocol, with different
error types. New clients share one instead, `std.net.transport`:

- The transport owns the input buffer. Parsers look at pending bytes and consume
  them, so a pool can tell whether input is unread.
- `start_tls` changes an open connection to TLS, as PostgreSQL, MySQL and SMTP
  need. It fails if plaintext input is unread.
- One concrete error type covers socket, TLS and framing failures. A type
  parameter would appear in every client signature.
- A pool lease and an unpooled TCP or TLS stream both implement it.

The HTTP modules keep their public protocols, because changing them would break
programs without adding a capability.

### Entropy

PostgreSQL SCRAM authentication and WebSocket masking need secure random bytes.
[`std.secrets.os_now()`](../design/stdlib/secrets.md#actor-handlers) supplies
them to threads and actors. It never waits and never falls back to a weaker
source:

| Platform | Call |
| --- | --- |
| Linux | `getrandom` with `GRND_NONBLOCK`; an error if the system generator is not yet initialized |
| macOS | `getentropy`, as `std.secrets.os()` uses |
| Windows | `BCryptGenRandom`, as `std.secrets.os()` uses |

The macOS and Windows calls have no option to refuse a wait, but those systems
initialize their generators during startup. The same operation can supply the
masking keys that an actor WebSocket client needs.

### Cryptography

SCRAM-SHA-256 needs PBKDF2, which
[`std.crypto.pbkdf2_sha256`](../design/stdlib/crypto-advanced.md#pbkdf2-hmac-sha-256)
provides. Password storage stays in B67 of the [backlog](../backlog.md).

The server chooses the iteration count, and a native derivation cannot yield its
stage. The operation therefore runs in short steps, between which the handler
yields. The client also rejects counts above a configurable limit.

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
| 1 | Common transport | One test client passes over TCP, TLS and an upgrade, on a thread and in an actor |
| 2 | Pool with TCP, then TLS | The [prototype gates](protocol-clients/connection-pool.md#prototype-gates) pass |
| 3 | Nonblocking entropy, PBKDF2 in steps, and HTTP server entry points that accept a value | Each works in a handler |
| 4 | Redis commands | Handlers on a parallel stage share a pool under load |
| 5 | PostgreSQL: SCRAM, parameterized queries, transactions, cancellation | Works directly and through PgBouncer in transaction mode |
| 6 | MySQL and MariaDB, with TLS for full `caching_sha2_password` authentication | Steps 4 and 5 needed no change to the shared parts |
| 7 | An operation that ends one suspended actor, then optional cancellation when an HTTP client disconnects | The pool recovers every connection that the ended handler had borrowed |

PostgreSQL did change the shared parts, twice: `can_start_tls` on a transport,
and a lease that keeps its connection after a timeout until it is dropped, so
that the client can cancel its query first. MySQL's login needed nothing more.

The transport comes first because the pool's lease implements it. Step 3 does
not depend on the others. B103 in the [backlog](../backlog.md) lists the issues.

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

## Decisions on scope

- **Disconnected HTTP clients:** the first version relies on deadlines. A later
  step gives a handler an optional token that the server cancels when its client
  disconnects.
- **Large results:** the client has a cursor, like `step` in `std.db.sqlite`. It
  reads one row at a time into a reused buffer. A separate row reader would need
  a reference in a field, which the language does not allow.
- **Targets:** the pool starts on 64-bit Linux. Actors also need parked socket
  waits, which exist on x86-64 and AArch64 GNU/Linux. Unpooled clients work in
  ordinary programs wherever `std.net` does.
