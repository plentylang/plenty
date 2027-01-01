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
| `--clients`, `--pause` | 48 clients, 100 at most, each with a mean pause of 0.05 s between requests: up to about 900 requests/s. The pause must be much longer than an answer takes, about 2 ms |
| `--postgres`, `--redis` | Checkouts of the client packages, instead of the versions in `plenty.toml` |
| `--program` | A shop that is already built |

`PLENTY` names the compiler if it is not on the `PATH`. On an 8-core machine the
soak needs less than one core.

It writes to `--output`, which may not hold the results of another run:

| File | Contents |
| --- | --- |
| `cycles.jsonl` | One line for each cycle, about 1 KB: the fault, answers, times, resources at rest, peaks and the first 10 problems |
| `summary.json` | Totals, the memory verdict and the first 100 problems, replaced after each cycle |

The exit status is 0 if every check passed and 1 if the shop failed one. Any
other status means that the soak could not go on or was interrupted; `error` in
the summary says why. Docker commands that only read are tried five times.

Ctrl-C and `SIGTERM` stop it within seconds. However it ends, it first ends its
processes and removes its containers, and further signals do not interrupt that.
Only a `SIGKILL` leaves the containers. The first line of output shows the label
of the run, which finds them:

```sh
docker rm --force --volumes $(docker ps --all --quiet --filter label=plenty-shop-soak=RUN)
```

## A cycle

Each cycle stocks new items and runs one fault: 5 s of load, the fault, 10 s of
load, then rest. The first cycle has no fault and gives the baseline. Every
fault comes once, in random order, before any comes again. A round of seven
takes about three minutes.

| Fault | [Errors](#checks) allowed |
| --- | --- |
| `restart_database`: stop or kill PostgreSQL, start it up to 4 s later | Yes |
| `slow_database`: delay its replies by 20, 100 or 400 ms for 6 s | Yes |
| `silent_database`: delay them by 3 s, longer than the shop's deadline of 2 s | Yes |
| `kill_sessions`: end all sessions 3 to 8 times, half a second apart | Yes |
| `restart_cache`: stop or kill Redis, start it up to 4 s later | No |
| `slow_cache`: delay its replies by 50 or 500 ms; the shop waits 100 ms | No |
| `leave_early`: 4 to 12 more clients break off within a request or before its answer | No |

A proxy between the shop and its servers makes the delays. It refuses
connections while a server is down, because Docker may give the server's port to
another program.

The shop goes on with the request of a client that has left. The clients of
`leave_early` therefore come in waves of up to 80 connections, and each wave
waits until the shop has ended most of the one before. Without that, a busy
machine reaches the server's limit of 256 connections, and it refuses others.

A server may take up to five minutes to start again. Any number of requests may
fail meanwhile.

## Checks

**Sales.** The clients record every answer. After each cycle, for each item:

- sales in the database ≥ sales answered `sold`, or a confirmed sale is lost;
- sales in the database ≤ those plus sales of unknown result. Otherwise a sale
  is repeated, or was recorded although the answer denied it;
- the stock has fallen by exactly the number of sales;
- `none left` was answered only if nothing is left.

A sale has an unknown result if its answer never arrived or was an error other
than `try again later`. It may have happened or not, and the results count both.
Most sales are of items that only one request asks for, so one lost or repeated
sale is found even among unknown ones.

**Answers.** During the faults marked above, a request may get one of the shop's
answers for a failed database:

- 503, `try again later`: nothing was sold;
- 500, `the sale may have been recorded`: the connection or the deadline ended
  during the `commit` of a `POST`.

Nothing else is allowed, in any fault: no other status or text, no broken
connection and no answer that is not HTTP. A shop that takes a failed query for
an empty result, and answers 404 for an item in stock, therefore fails.

**Time to answer.** Every answer must come within 4 s, faults or not:

- 2 s is the shop's deadline for all the work of a request;
- 1 s is the `cancel_budget` of the PostgreSQL client. After a deadline, it takes
  up to that long to cancel the statement on the server. During
  `silent_database` this takes all of it, so many answers come after 3.0 s;
- 1 s is spare for a busy machine. If the driver itself ran late, the limit rises
  by that time.

`slowest_seconds` in the summary has the longest answer. A healthy shop shows
about 3.0.

**Recovery.** A request that starts 2 s or more after the end of a fault must
succeed. Those that started before the end can hold every pooled connection for
3 s, the deadline and the `cancel_budget`. A request that starts 1 s after the end
waits as long, so it gets one of them. The other second is spare.

`recovery` is the time from the end of a fault to the start of the last request
that failed. A healthy shop shows about 0, so a longer time deserves a look even
if the run passes. The summary has the longest, and the number of failed requests
for each fault.

**Faults that took place.** Each fault must show an effect that its own code does
not report, or the cycle fails:

| Fault | Evidence |
| --- | --- |
| `restart_database` | PostgreSQL gives another start time, and the shop's pool opened connections |
| `restart_cache` | Redis gives another run identifier, and the shop's pool opened connections |
| `slow_database`, `silent_database`, `slow_cache` | The proxy measured at least 10 replies that waited 90% of the delay |
| `kill_sessions` | PostgreSQL counts killed sessions, and the shop's pool opened connections |
| `leave_early` | At least 10 clients left within a request, and 10 before an answer came |

**Load.** In the 5 s before the fault, and from 2 to 10 s after it, the clients
must get at least a quarter of `clients / pause` answers per second: 240 by
default. The pauses set the rate, not the speed of the machine. At a quarter,
the mean answer takes three pauses, 150 ms instead of 2 ms. Other work on the
machine does not slow answers by that much: with load averages of 20 to 55 on 16
threads, the rate stayed above 500.

**Resources.** Within 15 s after the load ends:

- no connection is lent, awaited or in use for a cancellation;
- threads, actor heaps, their bytes and descriptors other than idle pooled
  connections equal the baseline exactly. The baseline is what three samples in
  a row show after the first cycle, because the actor of a connection that has
  just closed may still be there;
- neither pool holds more than 16 connections, and no server has a connection
  that the pool does not know;
- no PostgreSQL session is at work.

**Memory.** The kernel reports the anonymous memory at rest after each cycle,
resident and swapped. It includes memory that the allocator keeps, so it cannot
be compared exactly. Two rules apply:

- It may never exceed the first value by more than 8 MiB.
- Over the second half of the run, it may not grow by more than 1 MiB.

Growth is the median slope between all pairs of cycles (Theil–Sen), times the
number of cycles. The rules are applied once, at the end.

- *A slow leak does not pass.* A leak continues, so its growth is proportional
  to the length of the run. `detectable_bytes` in the summary gives the smallest
  steady leak that the run would find:

  | Run | Per request | Per cycle | Each time one given fault runs |
  | --- | --- | --- | --- |
  | 6 hours | 0.15 bytes | 2.3 KB | 16 KB |
  | 10 minutes | 5 bytes | 81 KB | 565 KB |

- *Allocator noise does not fail.* An allocator reaches a plateau, usually
  early, and single peaks or one step hardly move the median slope. The
  allowance covers the rest. Memory at rest moves in steps and keeps its level
  between them, so its values are not independent, and tests for a trend that
  assume so give false alarms. The worst case is a random walk, in which no step
  is ever taken back. With the steps of two clean runs of 10 minutes, 0.4% of
  3,000 simulated walks of six hours grew by more than 1 MiB.

`growth_by_chance` in the summary makes the same estimate from the steps of the
run itself: the growth that such a walk exceeds in 1 of 100 runs. If it is above
1 MiB, a verdict of growth is less certain than this.

A smaller leak, or one that happened only in the first half, passes the second
rule. Leaks of pooled connections, descriptors or actors do not depend on it.

**The end.** `SIGTERM` must end the shop with status 0 within 15 s.

### When the machine stalls

If the whole machine stands still for more than about 2 s, the shop's deadlines
pass, and it gives its answers for a failed database. After 5 s it also closes
idle connections, so some requests find theirs broken. Outside the database
faults nothing excuses these failures, and the cycle fails, as it should: the
driver cannot know the cause. Each problem says how late the driver ran, and
`lag_seconds` in `cycles.jsonl` has the same for every cycle. It is the longest
delay of a timer that fires ten times a second, normally below 0.1 s.

| Failed cycle | Likely cause |
| --- | --- |
| `lag_seconds` above 2, and only those two answers, broken connections or too few answers | The machine stalled. Judge the other cycles by their own lines, and repeat the run |
| `lag_seconds` above 2, and any other problem, such as a lost sale or a connection not returned | The shop. A stall excuses none of these |
| `lag_seconds` below 2 | The shop, or a stall that the driver did not share |

`problems` in the line of a cycle lists failed requests last, and `answers` counts
every kind of answer and failure.

The driver does not see a stall of PostgreSQL or the shop alone, so a low lag
does not rule one out. The failures then look like a defect of the shop. The
system's log, and the logs of Docker, may show the cause.

## Detection

Each defect was put in a copy of the shop, which then ran with `--program`. Where
one fault is named, a copy of the driver ran only that one.

| Defect | Run | Found |
| --- | --- | --- |
| 64 bytes lost in 3 of 10 sales of a single item, about 10 bytes for each request | 9 min | At the end: from 1.9 to 5.4 MiB, 1.7 MiB of it in the second half |
| 256 bytes lost in every sale of a single item | 3 min | At the end: from 3.6 to 17.3 MiB |
| The same, while the machine swaps the shop out every 3 s | 150 s | At the end: from 4.2 to 20.5 MiB, almost all of it swapped. A clean shop passes |
| One descriptor lost in each cycle | 45 s | Every cycle after the first |
| One sale answered `sold` without a `commit` | 45 s | Every cycle |
| One sale made twice | 45 s | Every cycle |
| A failed query taken for an empty result: 404 | 50 s, only `silent_database` | Every cycle with the fault: 61 wrong answers |
| A deadline of 12 s instead of 2 s for one item in ten | 50 s, only `silent_database` | Every cycle with the fault: answers after 6.0 and 9.0 s |
| Each connection refuses for 6 s after a database error | 80 s | Every cycle with `restart_database` or `silent_database` |
| An unknown sale answered `try again later` | 60 s, only `silent_database` and `slow_database` | In two of three cycles: sales recorded although the answer denied them. The third delayed replies by only 0.1 s |
| An unknown sale answered `sold` | 60 s, only `kill_sessions`, `restart_database` and `silent_database` | The cycle with `kill_sessions`: lost sales of 12 items |
| A plain 500 if PostgreSQL ends the session | 60 s, only `kill_sessions` and `restart_database` | Every cycle with `kill_sessions` |
| The shop killed | 1 min | At once, with its exit status |

These were put in a copy of the driver:

| Defect | Run | Found |
| --- | --- | --- |
| Faults that do nothing | 60 s | Every cycle after the first, for each missing piece of evidence |
| Clients that pause 40 times longer after the first cycle | 25 s | Every cycle after the first: about 25 answers/s |

Two copies must pass, and do: one that keeps PostgreSQL down for 35 s, with
32,843 failed requests, and one whose database replies 8 times slower while
clients leave, with at most 87 actors.

`scripts/test_shop_soak.py` tests the rules themselves.

## Results

On an AMD Ryzen 7 7840HS with Linux 7.3.8, PostgreSQL 19.0 and Redis 8.12.2:

| Run | Requests | Sales confirmed | Unknown, of which happened | Slowest answer | Longest rest until all is returned | Memory at rest, first and highest | Result |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 10 min, seed 1 | 467,054 | 225,650 | 5,155, 4,624 | 3.0 s | 5.9 s | 1.80 and 1.95 MiB | Passed |
| 10 min, seed 2 | 461,070 | 222,886 | 3,286, 2,960 | 3.0 s | 5.9 s | 1.80 and 1.94 MiB | Passed |
| 6 h, seed 1 | 16,257,633 | 7,833,967 | 163,093, 146,306 | 3.0 s | 5.9 s | 1.80 and 1.96 MiB | Passed |

Every fault ran three or four times in each short run, and 137 or 138 times in
the long one, which had 963 cycles. In all runs:

- No request that began after the end of a fault failed, so `recovery` was 0.
- The slowest answers came during `silent_database`, then `slow_database` with
  2.4 s. The other cycles took 0.3 s at most.
- Nearly all sales of unknown result are those of clients that left early: all
  but 131 in the short runs and 2,250 in the long one.
- The longest rest is that of the first cycle, which waits for three equal
  samples. The others took 2.4 s at most in the short runs and 4.0 s in the long
  one.

In the long run, memory at rest reached 1.96 MiB within 200 cycles and did not
grow in the second half. The machine did other work during all three.
