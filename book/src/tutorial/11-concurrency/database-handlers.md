# Use databases from HTTP handlers

A handler of the [actor HTTP server](actor-http-server.md) can query a
database directly. While it waits for an answer, other handlers run on the same
worker. This lesson builds a small shop: `GET /apple` shows how many apples are
left and `POST /apple` sells one. PostgreSQL keeps the stock, and Redis caches
it.

The clients are [packages](../../design/stdlib/client-packages.md), so the
program is a [package with dependencies](../07-modules/16-packages.md) too:

```toml
{{#include ../../../../examples/shop_server/plenty.toml}}
```

The database has two tables:

```sql
{{#include ../../../../examples/shop_server/schema.sql}}
```

## The stock

`src/stock.plenty` does the database work and knows nothing about HTTP:

```plenty fragment
{{#include ../../../../examples/shop_server/src/stock.plenty}}
```

- **Borrow, use, release.** `begin` borrows a connection that is already logged
  in and starts a transaction on it. `acquire_checked` borrows one for a
  statement outside a transaction. `release` gives it back. An early return
  with `?` drops the client instead, which closes its connection. The next
  request then never sees half an answer or an open transaction.
- **Transactions.** `sell_in` changes two tables. If anything fails before
  `commit`, the client is dropped and PostgreSQL undoes both changes.
- **An unknown result.** If `commit` itself fails, `is_usable()` tells what that
  means. `True`: PostgreSQL answered, and the sale was undone. `False`: the
  connection was lost or the deadline passed, so PostgreSQL may have recorded
  the sale. `sell` then returns `Sale.Unknown`.
- **Closed connections.** A server may close a connection that waits in the
  pool. `begin` and `acquire_checked` notice that and use another one. They
  never repeat the shop's own statements, so one call of `sell` sells at most
  one item. A client that sends its `POST` again after an
  [unknown result](#the-server) may still buy two.
- **The cache may fail.** Each use of Redis gets 100 ms, and its errors are
  ignored. Without Redis the shop is slower but works.
- **The cache may be old.** A `GET` can read the stock just before a sale and
  store the amount just after it. The entry expires after 5 seconds, which
  limits how long the page can be wrong. `sell` never trusts the cache.

## The server

`src/main.plenty` turns requests into calls on the stock:

```plenty fragment
{{#include ../../../../examples/shop_server/src/main.plenty}}
```

- **Two pools for the program.** `main` owns them. `Database` is a small
  copyable value, so every handler can hold one, on any worker.
- **One deadline for a request.** It covers the wait for a free connection and
  every statement. Two seconds is less than the server's
  [`drain_timeout`](../../design/stdlib/actor-http-server.md) of 5 seconds, so
  a request that is running at shutdown can finish.
- **Clients that leave.** The server cancels `gone` when the client closes its
  connection. A `GET` then stops its query and frees the database connection
  for another request. A `POST` does not ask for the token, because its sale
  should not depend on whether the client waits for the answer.
- **Answers for failures.** A database that is busy, slow or unreachable gives
  `503`, and the client can try again later. An error that PostgreSQL reports is
  usually a mistake in the SQL: the handler returns it, and the server answers
  `500`. `is_transient` picks out the errors that a restart, a deadlock or a
  full server causes. They give `503` too.
- **The answer to an unknown sale.** A `503` would invite the client to buy
  twice, so the shop answers `500` with "the sale may have been recorded". A real
  shop would give each order a unique number, so that the client can look it up
  or safely send it again.
- **Shutdown.** `SIGTERM` or Ctrl-C cancels `stop`. The server finishes its
  requests and returns, and only then does `main` close the pools.

## Watch it

A service that runs for months should show what it holds. `src/monitor.plenty`
prints the state of both pools every `SHOP_REPORT_SECONDS`:

```plenty fragment
{{#include ../../../../examples/shop_server/src/monitor.plenty}}
```

- **Lent and waiting.** `waiting` above zero for long means that the pool is too
  small or the database too slow. `lent` must return to zero without traffic.
- **A thread of its own.** `main` starts it beside the server, and `stop` ends
  both. `main` reads the setting, so a wrong value ends the program at the start
  and not when the thread is joined.
- **Actor memory.** Only the server's threads can read `heaps_live` and
  `heap_bytes_used`, so a handler reports them at `/-/actors`. A public service
  would not show this path to everyone.

## Run it

From `examples/shop_server`, load `schema.sql` into a database named `shop`
that belongs to a user `shop`, start Redis, and run:

```sh
SHOP_DATABASE_PASSWORD=... plenty run
```

In another terminal:

```sh
curl http://127.0.0.1:8080/apple          # 3 left
curl -X POST http://127.0.0.1:8080/apple  # sold
curl http://127.0.0.1:8080/apple          # 2 left
```

`examples/shop_server/check.sh` does all of this in Docker, and also stops
Redis and suspends PostgreSQL to check the answers described above.

To choose the size of a pool, or to decide whether you also need PgBouncer, see
[pools and PgBouncer](../../design/stdlib/client-packages.md#a-pool-pgbouncer-or-both).
