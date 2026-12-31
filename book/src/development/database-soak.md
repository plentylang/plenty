# Database client soak

`examples/shop_server/soak.py` runs the
[shop server](../tutorial/11-concurrency/database-handlers.md) for hours under
concurrent load and repeated faults. It checks that the
[PostgreSQL and Redis clients](../design/stdlib/client-packages.md), their
pools and the [actor HTTP server](../design/stdlib/actor-http-server.md) keep
their books straight and give back everything they use.

## Run it

It needs Linux, Python 3.11, Docker and a `plenty` compiler. It starts its own
servers on free loopback ports:

```sh
systemd-inhibit --what=sleep:idle \
    examples/shop_server/soak.py 6h --output target/soak/long --seed 1
```

| Option | Meaning |
| --- | --- |
| `--seed` | Chooses the order and details of the faults, and what each client asks for |
| `--clients`, `--pause` | 48 clients, each with a mean pause of 0.05 s between requests: about 800 requests/s |
| `--postgres`, `--redis` | Checkouts of the client packages, instead of the versions in `plenty.toml` |
| `--program` | A shop that is already built |

`PLENTY` names the compiler if it is not on the `PATH`. On an 8-core machine the
soak needs less than one core.

It writes to `--output`, which may not hold the results of another run:

| File | Contents |
| --- | --- |
| `cycles.jsonl` | One line for each cycle, about 1 KB: the fault, answers, times, resources at rest and peaks |
| `summary.json` | Totals, the memory verdict and the first 100 problems, replaced after each cycle |

The exit status is 0 if every check passed, 1 if the shop failed one, and 2 if
the soak could not go on or was interrupted. Ctrl-C and `SIGTERM` stop it
within seconds, and it removes its containers and processes. After a `SIGKILL`,
remove the containers with this command, which also ends any other soak:

```sh
docker rm --force --volumes $(docker ps --all --quiet --filter label=plenty-shop-soak)
```

## A cycle

Each cycle stocks new items and runs one fault: 5 s of load, the fault, 10 s of
load, then rest. The first cycle has no fault and gives the baseline. Every
fault comes once, in random order, before any comes again. A round of seven
takes about three minutes.

| Fault | Requests may fail |
| --- | --- |
| `restart_database`: stop or kill PostgreSQL, start it up to 4 s later | Yes |
| `slow_database`: delay its replies by 20, 100 or 400 ms for 6 s | Yes |
| `silent_database`: delay them by 3 s, longer than the shop's deadline of 2 s | Yes |
| `kill_sessions`: end all sessions 3 to 8 times, half a second apart | Yes |
| `restart_cache`: stop or kill Redis, start it up to 4 s later | No |
| `slow_cache`: delay its replies by 50 or 500 ms; the shop waits 100 ms | No |
| `leave_early`: 4 to 12 more clients break off within a request or before its answer | No |

A proxy between the shop and its servers makes the delays.

## Checks

**Sales.** The clients record every answer. After each cycle, for each item:

- sales in the database ≥ sales answered `sold`, or a confirmed sale is lost;
- sales in the database ≤ those plus sales of unknown result, or a sale is
  repeated;
- the stock has fallen by exactly the number of sales;
- `none left` was answered only if nothing is left.

A sale has an unknown result if its answer was an error or never arrived. It may
have happened or not, and the results count both. Most sales are of items that
only one request asks for, so one lost or repeated sale is found even among
unknown ones.

**Recovery.** Requests may fail only during the faults marked above and for 5 s
after them.

**Resources.** Within 15 s after the load ends:

- no connection is lent, awaited or in use for a cancellation;
- threads, actor heaps, their bytes and descriptors other than idle pooled
  connections equal the baseline exactly;
- neither pool holds more than 16 connections, and no server has a connection
  that the pool does not know;
- no PostgreSQL session is at work.

**Memory.** The kernel reports anonymous resident memory at rest after each
cycle. It includes memory that the allocator keeps, so it cannot be compared
exactly. Two rules apply:

- It may never exceed the first value by more than 8 MiB.
- Over the second half of the run, it may not grow by more than 1 MiB if the
  growth is also beyond chance.

Growth is the median slope between all pairs of cycles (Theil–Sen). Chance is
judged by how many pairs rise and how many fall (Mann–Kendall), at 1 in 1,000.

- *Allocator noise does not fail.* An allocator reaches a plateau, usually early.
  Single peaks and one late step hardly move the median slope, and random
  variation has no direction.
- *A slow leak does not pass.* A leak continues, so its growth is proportional
  to the length of the run, while noise is not. `detectable_bytes_per_request`
  in the summary gives the smallest steady leak that the run would find.
  In six hours that is about 0.15 bytes for each request; in ten minutes, 5.

A smaller leak, or one that happened only in the first half, passes the second
rule. Leaks of pooled connections, descriptors or actors do not depend on it.

**The end.** `SIGTERM` must end the shop with status 0 within 15 s.

## Detection

Each defect was put in a copy of the shop, which then ran with `--program`:

| Defect | Run | Found |
| --- | --- | --- |
| 64 bytes lost in 3 of 10 sales of a single item, about 10 bytes for each request | 9 min | At the end: memory grew by 2.4 MB over the last 13 cycles, beyond the allowance |
| 256 bytes lost in every sale of a single item | 3 min | At the end: memory rose by 20 MB, beyond the band |
| One descriptor lost in each cycle | 45 s | Every cycle after the first |
| One sale answered `sold` without a `commit` | 45 s | Every cycle |
| One sale made twice | 45 s | Every cycle |
| The shop killed | 1 min | At once, with its exit status |

`scripts/test_shop_soak.py` tests the rules themselves.

## Results

On an AMD Ryzen 7 7840HS with Linux 7.3.8, PostgreSQL 19.0 and Redis 8.12.2:

| Run | Requests | Sales confirmed | Unknown, of which happened | Longest rest until all is returned | Memory at rest, first and highest | Result |
| --- | --- | --- | --- | --- | --- | --- |
| 10 min, seed 1 | 472,878 | 227,032 | 11,834, 5,146 | 2.3 s | 1.79 and 2.03 MiB | Passed |
| 10 min, seed 2 | 470,970 | 226,958 | 10,846, 3,394 | 2.0 s | 1.80 and 1.94 MiB | Passed |

Every fault ran three or four times in each. No request that began after the
end of a fault failed. The run of several hours has not been made.
