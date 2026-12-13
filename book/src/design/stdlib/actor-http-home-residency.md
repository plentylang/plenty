# Keeping a connection actor on its worker

At the default 1,024-checkpoint budget, keeping a child on its home worker raised four-worker CPU-heavy HTTP throughput from **4,222 to 7,928 requests/s**. One worker also improved, from **1,910 to 2,413 requests/s**. Four workers therefore delivered **3.29×** the updated single worker's throughput, or 82% parallel efficiency. They consumed **3.71 cores** on average. Reaching 3.6× on this comparison would take about 8,687 requests/s. The separate serial scheduler handled 3,387 requests/s.


## What changed

Previously a connection's home fetched its actor from a stage-wide transfer table on every turn and returned it after every checkpoint suspension or completed callback. On this handler, a single HTTP request runs 100,000 dependent integer mixing steps and yields about 98 times. Different workers repeatedly acquired the same mutex to run unrelated actors.

The constructor still publishes a new child in its preallocated transfer slot. The home takes the child on first dispatch. If it is still live at the end of that turn, the home reserves room in its own actor dictionary and moves it there. Subsequent turns borrow it in place. If reservation fails, the home returns the child to its transfer slot and can retry after another turn. Shutdown can find a child before its first dispatch, after a failed reservation, or in the home dictionary. The native regression refuses allocations on the child's home, observes the already-started child back in the slot, pauses the stage, then resumes it and verifies retirement.

## Throughput and latency

The [HTTP benchmark](actor-http-worker-scaling.md#workloads) ran eight persistent connections, 4,096 timed requests per trial, four paired repetitions, and the same four physical server cores in every row. Each pair randomized build order. The client verified all 262,144 timed responses and all 64 shutdown reports. Each parallel stage drained. Entries show medians. CPU usage includes the stage controller.

| Workers | CPU-heavy req/s before → after | Server CPU/wall after | Mixed req/s before → after | Mixed fast p99 ms before → after |
|---|---:|---:|---:|---:|
| Serial | 3,686 → 3,387 | 0.98 | 11,954 → 11,296 | 0.42 → 0.44 |
| 1 | 1,910 → 2,413 | 0.98 | 7,036 → 8,343 | 0.59 → 0.50 |
| 2 | 3,338 → 4,506 | 1.92 | 11,656 → 15,670 | 0.44 → 0.31 |
| 4 | 4,222 → 7,928 | 3.71 | 18,530 → 26,356 | 0.27 → 0.26 |

These rows compare merged `main` with the signed implementation at `fd78173a8`. The two builds' serial CPU rates differed by 8.1%. An earlier development build measured 8,139 req/s with four workers and 2,485 with one, also about 3.28×. The isolation and profiling experiments below used that earlier build.

## Separate stages and thread affinity

A second experiment assigned exactly one physical core per worker, kept the eight clients and 8,192 total requests fixed, and used a single client event loop. An independent one-worker server on each core splits both the actor directory and the HTTP acceptor. Clients were distributed evenly across the processes before warmup. A third configuration retained one stage and pinned each worker thread to its own CPU after warmup. All rows used the updated build. Four repetitions were shuffled.

| Workers | One stage, req/s | Same stage with per-thread affinity | Independent one-worker processes |
|---|---:|---:|---:|
| 1 | 2,419 | — | — |
| 2 | 4,600 | 4,614 | 4,788 |
| 4 | 7,835 | 7,828 | 10,000 |

All four individually pinned trials fell inside the range of the four ordinary shared-stage trials. Separate processes used 3.88 cores versus 3.67 for the shared stage. More than one effect contributes to the difference: the measured independent servers each had their own timers, mailboxes and completion-credit acceptor as well as a private scheduler. They also have fewer connections per stage and a separate process-wide runtime.

## Where the remaining time goes

In separate four-worker runs of 4,096 requests, slow-path mutex entries fell from **392,112 to 165,324**. The baseline recorded 256,716 entries in child dispatch. The updated build recorded zero there, 104,288 in ticket selection and 50,881 in turn completion and related turn operations. At one worker there were only thirteen slow entries before and five after.

A second probe timed a pseudorandom one in 32 slow acquisitions with a monotonic clock, including spinning or sleeping within the acquisition. Each of four runs served 8,192 timed requests in about 1.04 seconds. Scaling the samples by 32 estimated **0.197–0.207 summed thread-seconds** in slow acquisitions per run. Ticket selection and turn operations accounted for 92.5–94.4% of sampled duration. The probe includes startup and shutdown, adds overhead, and excludes uncontended lock instructions, critical sections after acquisition and cache traffic elsewhere. Eliminating time spent waiting on those calls alone would recover only a fraction of the split-process advantage.

A follow-up prototype polled the selector before taking the directory lock, combining event publication, epoch validation and ticket selection under one lock. Four paired repetitions measured 8,027 → 8,005 CPU-heavy requests/s with four workers and 2,459 → 2,314 with one. Mixed four-worker throughput was 26,216 → 26,527. Serial CPU throughput also varied by 8% between the executables. The experiment gave no absolute four-worker CPU gain. The production dispatcher retains the original pause and poll ordering. Local issue #1072 contains the prototype patch.

To dilute HTTP work, another control increased the recurrence from 100,000 to 12,800,000 steps per request and reduced timed requests from 8,192 to 64. Both runs performed 819.2 million timed mixing steps. At budget 1,024, one worker served 23.75 long requests/s and four served 82.58 (3.48×), using 3.91 cores. Four independent processes served 93.90. With a budget larger than the entire handler the corresponding rates were 70.30, 243.84 and 279.73. The absolute cost of frequent yields is substantial even with one worker. Both the shared scheduler and HTTP's per-request coordination merit separate measurements. These loopback experiments use one x86-64 Linux host and closed-loop clients.

## Home-local checkpoint queues

A running pinned worker retains dispatch tickets in FIFO order. General
stages retain up to eight. The [HTTP pool](actor-http-tls-comparison.md#local-readiness-delivery)
retains up to 64 to match its selector batch. Both use a fixed array of 64
tickets per worker.
The directory marks each ticket as claimed while the worker holds it. Another
worker can publish mail to that actor without giving it a second turn. A
checkpoint appends its continuation behind the work already waiting on its
home. If more tickets are ready than fit locally, the directory keeps the
overflow in its existing queue. The scheduler allocates no storage per turn.

The home can append a watch ticket directly when the actor is idle, no
exit notice is pending, the directory queue is empty and the local queue
has space. It checks mailbox capacity under the directory lock, counting
reservations held by remote copies. The readiness message stays in the
mailbox until dispatch, so normal priority rules still apply.

The home still reaps deferred heaps and checks its earliest timer before
dispatch. Directory enqueue, timer installation and epoch changes
set a per-home atomic flag under the directory mutex. The home checks the flag
before dispatching from the local queue. Under the same mutex it imports new
work, records the earliest deadline and clears the flag when the directory
queue is empty. On pause it returns the undispatched prefix ahead of later
arrivals. An idle home still checks for work and arms its durable wake under
the directory mutex. The regression inserts two arrivals while the home holds
one ticket for dispatch and seven locally. It pauses after the checkpoint
and checks all ten actors keep their order on resume.

With four physical cores, the local queue served **9,135 CPU-heavy requests/s**
against **2,394** on one pinned worker (3.82× throughput, 95% parallel
efficiency). Four workers used 3.69 cores on average. The serial scheduler
in the same build served 3,321 requests/s. The four-worker CPU rate ranged
from 9,108 to 9,207 across four repetitions, compared with 7,794 to 7,862
for the baseline.

| Workers | CPU-heavy req/s before → after | Server CPU/wall after | Mixed req/s before → after | Mixed fast p99 ms before → after |
|---|---:|---:|---:|---:|
| Serial | 3,329 → 3,321 | 0.98 | 11,252 → 11,228 | 0.456 → 0.434 |
| 1 | 2,347 → 2,394 | 0.98 | 8,164 → 8,222 | 0.516 → 0.530 |
| 2 | 4,497 → 4,760 | 1.92 | 15,583 → 16,260 | 0.318 → 0.302 |
| 4 | 7,834 → 9,135 | 3.69 | 25,912 → 29,181 | 0.292 → 0.235 |

On the four-worker CPU workload, per-worker CPU/wall was 0.87, 0.89, 0.89
and 0.96 (medians ordered by utilization in each trial). Increasing the loop
to 12,800,000 steps per request dilutes the HTTP admission and completion
overhead. The updated server handled 24.16 long requests/s at one worker,
92.14 at four workers in one stage, and 92.42 across four one-worker
processes (three repetitions). A development variant that checked the
directory on every turn with any outstanding timer gave essentially equal
four-worker CPU throughput to its baseline (8,016 versus 8,021). Caching
the earliest deadline lets the common case stay local even when a connection
has an idle or response timer armed.

The [raw queue measurements](../../assets/actor-http-home-queue.json)
record executable hashes, trial order, per-thread CPU and latency. Follow the
[benchmark procedure](actor-http-worker-scaling.md#reproduction-on-gnulinux)
on the baseline `5307cb70a` and the queue implementation. Each of four
repetitions shuffled worker count and workload, then shuffled the two builds
within each pair. The runner verified 262,144 timed requests and 64 server
reports across the 64 short-handler trials. The long-handler control used
the [isolation procedure](#reproduction) with 64 requests per trial. All measurements
used one x86-64 GNU/Linux host.

## Reproduction

The [raw trials and probe totals](../../assets/actor-http-home-residency.json) include executable hashes. The merged baseline was `558486b04`. Build the optimized `examples/actor_http_workers.plenty` separately on baseline and candidate using `--no-cache`. Use the [HTTP benchmark procedure](actor-http-worker-scaling.md#reproduction-on-gnulinux) for mixed and serial trials. For the isolation comparison run:

```sh
python3 -B examples/actor_http_worker_isolation.py /tmp/baseline /tmp/candidate \
    --workers 1 2 4 --modes shared pinned processes --requests 8192 --repeats 4
```

Choose disjoint physical cores with `--server-cpus` and `--client-cpus`. The process controls count all workers against a common timed interval. For the long-handler control change the loop bound to `12800000` and the expected checksum to `967437777607157234u64`, build fresh executables with budgets 1,024 and 1,000,000,000, and run with `--requests 64 --workers 1 4 --modes shared processes`.

In the raw data, `verified` is the signed implementation comparison, `http` is the earlier development build, `poll` is the selector-order experiment, `paired` scales the CPU set with worker count, and `affinity` compares thread pinning and separate processes. The `budgets` and `long` series vary the budget of the short and long handler respectively. The `sample` groups record calls, sampled calls and accumulated sampled nanoseconds, in that order. Rates and utilization in different series were measured independently.
