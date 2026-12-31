# Database client packages

Clients for databases are packages, not `std` modules, so that they can follow
their servers' releases. Each is Plenty source with no native library. The same
client works in ordinary code and in [actor](actor.md) handlers.

| Package | Servers tested | Provides |
|---|---|---|
| [`postgres`](https://github.com/plentylang/postgres) | PostgreSQL 15 and 19, PgBouncer in transaction mode | Parameterized statements, rows one at a time, transactions, cancellation, pool |
| [`mysql`](https://github.com/plentylang/mysql) | MySQL 8.4 and 9.7, MariaDB 11.8 and 12.3 | The same, under the same names |
| [`redis`](https://github.com/plentylang/redis) | Redis 8.12, Valkey 9.2 | Commands, pipelines, transactions, pool |

All three support TLS. For SQLite, use [`std.db.sqlite`](sqlite.md).

Add a package to `plenty.toml` and run `plenty fetch`:

```toml
[dependencies]
postgres = { git = "https://github.com/plentylang/postgres.git", tag = "v0.1.0" }
```

[Use databases from HTTP handlers](../../tutorial/11-concurrency/database-handlers.md)
builds a server with PostgreSQL and Redis. Each package's README describes its
interface.

## Targets

| Use | Works on |
|---|---|
| A connection of its own | Wherever [`std.net`](net.md#limits) can connect |
| A pool | 64-bit Linux |
| In actor handlers | Where [actors can wait for sockets](actor.md#waiting-for-socket-io) |

## A pool, PgBouncer, or both

They solve different problems:

| | Saves | Limits |
|---|---|---|
| Pool in the program | Connecting, TLS and login for each request | Connections of one process |
| PgBouncer | PostgreSQL's cost for each connection | Connections of all processes together |

- **One or a few processes:** use the pool alone. Keep `max_connections` times
  the number of processes below PostgreSQL's own `max_connections`, with room
  for administration.
- **Many processes, or many that start and stop:** add PgBouncer in transaction
  mode. Keep the pool, which still saves the connection to PgBouncer. In this
  mode a session setting made outside a transaction may not apply to the next
  one.

A pool needs far fewer connections than there are handlers. A handler holds one
only during its database work, and others wait their turn until their deadline.
Start with the default of 16 and raise it if `stats().waiting` stays above 0
while the database has capacity to spare.
