# Multicore HTTP under resource pressure

The public whole-request and event servers share admission and completion accounting. This x86-64 GNU/Linux qualification runs both handlers with plain TCP and verified TLS, while healthy clients compete with trapped actors, heap allocation refusal, stalled input and output, and a full stage.

## Workload

One server process keeps constructing and draining stages until its controller reaches EOF. It cycles through whole-request TCP, whole-request TLS, event TCP and event TLS. The controller waits between stages so the client can sample process resources after the workers join. Each stage has twelve connection slots, a 32 MiB heap limit per actor and a 400 ms request-head timeout.

Each stage exercises the following outcomes.

- Twelve clients hold admitted connections, confirmed by a healthy response on each. Three additional peers must close without a response. The driver admits fresh verified connections after teardown, allowing transient admission refusals while the previous clients retire.
- Six keep-alive clients run for the configured interval, mixing seven fast requests with one CPU-heavy request. They check the HTTP status, length and body on every response, including the CPU-work checksum.
- A fault client repeatedly asks for a 64 MiB fallible allocation in a 32 MiB actor heap. It verifies the handler's 503 response and a successful request on the same connection. It then triggers a contained unwrap trap and checks that connection closes. On separate connections it withholds the end of a request head until the server returns 408, and sends a malformed header that must produce 400.
- A separate client requests a 6 MiB response with an 8 KiB socket receive buffer and pauses reading. Linux must report a TCP zero-window probe timer and queued server bytes for that specific socket. Another client then obtains a healthy response before the slow reader resumes and verifies every response byte. A new slow reader repeats the sequence every thirty seconds while mixed traffic continues.
- A final shutdown request must complete. The test compares the server's reported completions with the count of verified responses, including the 400, 408 and 503 replies. It separately reconciles capacity refusals and protocol errors and requires a graceful drain. It checks zero live actor heaps, used bytes, committed bytes and reserved stack bytes, plus a return to the process's initial descriptor and thread counts.

## Repeated stage results

The whole-request and event handlers ran on a Ryzen 7 7840HS, x86-64 GNU/Linux 7.3.3, using the default optimizing compiler. The client and server used separate sets of four physical cores. The one-worker process ran two cycles (eight stages). A separate four-worker process ran three cycles (twelve stages). Each stage held fifteen seconds of mixed keep-alive traffic. The table shows the range of healthy request rates and the highest per-stage p99 latency for each workload.

| Workers | Mode | Healthy requests/s | Fast p99 ms | CPU-heavy p99 ms |
|---:|---|---:|---:|---:|
| 1 | Whole HTTP | 7,846–8,537 | 1.30 | 6.85 |
| 1 | Whole HTTPS | 8,131–8,171 | 0.55 | 6.63 |
| 1 | Event HTTP | 8,421–8,844 | 0.48 | 6.44 |
| 1 | Event HTTPS | 7,580–8,316 | 1.60 | 7.73 |
| 4 | Whole HTTP | 31,636–32,945 | 0.22 | 1.68 |
| 4 | Whole HTTPS | 24,311–31,469 | 0.78 | 2.07 |
| 4 | Event HTTP | 29,457–34,677 | 0.51 | 2.05 |
| 4 | Event HTTPS | 31,717–33,052 | 0.26 | 1.54 |

The twenty stages reported **6,671,755 completed responses**, 60 admission refusals and 758 protocol errors. All 758 deliberate heap refusals returned 503 and the same connections recovered. All 758 trapped connections closed. Each of the 758 partial heads received 408, and all 20 slow readers recovered their complete bodies. Each stage drained gracefully and returned to three open descriptors, one thread and zero for all four actor resource counters.

| Workers | Sampled peak descriptors / threads | Peak RSS KiB | Post-drain RSS KiB after each four-mode cycle |
|---:|---|---:|---|
| 1 | 32 / 2 | 19,384 | 5,844, 5,844 |
| 4 | 41 / 5 | 20,184 | 6,024, 6,080, 6,080 |

## Two-minute live stages

A third process ran four workers through the same four modes, with two uninterrupted minutes of mixed traffic per stage. Every thirty seconds a fresh slow reader closed its advertised window. The table gives process RSS in KiB. The warm and final observations are the last sample of the five-second windows ending at 30 and 120 seconds. Peak includes the admission burst and sampled mixed traffic.

| Mode | Completed responses | Warm RSS | Final live RSS | Peak RSS | Drained RSS |
|---|---:|---:|---:|---:|---:|
| Whole HTTP | 3,912,155 | 6,536 | 6,544 | 18,908 | 5,248 |
| Whole HTTPS | 3,310,665 | 7,704 | 7,704 | 20,188 | 6,084 |
| Event HTTP | 3,597,582 | 7,432 | 7,436 | 19,796 | 6,176 |
| Event HTTPS | 3,889,424 | 7,688 | 7,688 | 20,184 | 6,176 |

The two-minute stages accounted for **14,709,826 responses**, 12 admission refusals and 1,190 protocol errors. They contained 1,190 traps, handled 1,190 actor-local allocation refusals, timed out 1,190 partial request heads and recovered 16 backpressured responses. All four stages drained and restored the process descriptor, thread and actor resource baselines.

## Two-hour whole-request pressure

The long-run driver rotates each healthy client's TCP or verified TLS connection after 4,096 timed requests, checks a fast response on the replacement, and includes that extra response in the admission report. This keeps all six clients active across the fixture's one-million-request connection limit. The fault and slow-reader clients continue on their original schedules.

Every healthy response contributes to the latency histograms. They count requests in at most 32 buckets per doubling of the duration and use fewer than 2,048 counters per path, independent of request count. The reported p50 and p99 are upper bounds for the nearest-rank quantiles, with at most 3.125% bucket rounding. The earlier short-run tables used individual timing samples.

On 2026-12-08 two optimized whole-request servers at revision `ce9e43e46` ran concurrently for 7,200 seconds on an AMD Ryzen 7 7840HS, x86-64 GNU/Linux with 4 KiB pages. The server binary had SHA-256 `ede4727addee6cd4dea83e2ce954203331b4144123aa19854e3fff201df58c26`. Driver revision `29faef8e6` supplied the measurement and drain checks. Each server used two pinned workers on separate physical cores. Each client driver used a third core. The commands in [Reproduction](#reproduction) specify the affinity and offered load.

| Protocol | Completed responses | Handled actor OOMs | Contained traps | Partial heads (408) | Malformed (400) | Recovered slow reads | Verified keep-alive replacements |
|---|---:|---:|---:|---:|---:|---:|---:|
| HTTP | 103,321,678 | 17,868 | 17,868 | 17,868 | 17,868 | 240 | 25,198 |
| Verified HTTPS | 101,002,677 | 17,703 | 17,703 | 17,703 | 17,703 | 240 | 24,633 |

Each handled actor OOM returned 503 and its connection then served a healthy request. Clients independently reconciled all **204,324,355 completed responses** with both server reports. Each server also refused three connections during the initial saturation probe. Both stages reported a successful drain and zero live actor heaps, used heap bytes, committed heap bytes and reserved stack bytes. Both native processes exited with status zero after the controllers closed their input.

| Protocol | Fast p50 / p99 (ms) | CPU request p50 / p99 (ms) | Peak RSS in each hour (KiB) | Live RSS at 7,200 s (KiB) | Drained RSS (KiB) |
|---|---:|---:|---:|---:|---:|
| HTTP | 0.152 / 1.082 | 1.967 / 4.457 | 19,176 | 6,740 | 5,820 |
| Verified HTTPS | 0.164 / 1.213 | 1.901 / 4.457 | 19,756 | 7,252 | 6,200 |

Latency upper bounds are rounded up to the nearest microsecond. Each server produced 1,440 five-second RSS windows. The maximum in the second hour matched the first. Each server started with three descriptors and one thread, peaked at 35 descriptors and three threads, and returned to the starting counts in the first post-drain observation. The [plain HTTP event-handler soak](#two-hour-x86-64-results-with-blocking-completions) adds native file completions. A production traffic mix and a long TLS event-handler run remain open.

An earlier attempt on the same host stopped after 29 minutes. At the last checkpoint, healthy clients had completed 17,483,564 timed HTTP requests and 16,432,424 timed HTTPS requests. An established HTTP client then received EOF and an HTTPS write failed with a broken pipe. Both stages failed qualification. Around the failure the host had exhausted its 39 GiB of swap and was spending much of each ten-second interval stalled on memory. Those logs did not capture the servers' native exit status. The retry kept the same admission, protocol, connection and shutdown checks and added host pressure and exit status to the driver log.

## Observing joined workers on Linux

A successful `pthread_join` can precede the joined task disappearing from Linux procfs. In one native pressure run the first post-drain observation saw an extra runnable task with flags `0x40004c` (`PF_EXITING` set). Four milliseconds later only the controller remained. The descriptor count was three in both observations (issue #1074).

The driver records the first resource snapshot. A descriptor mismatch, missing original task, or extra task without `PF_EXITING` fails immediately. After a successful drain, a task carrying that flag may take up to one second to disappear from procfs before the next stage can start. The report retains each observed exiting TID, state and flags, TIDs that vanished between directory listing and stat, and the maximum excess count already absent when listing began. The final count must equal the baseline. A standalone C control reproduces the observation immediately after joining its only worker.

```sh
cc -std=c11 -O2 -Wall -Wextra -Werror -pthread tests/fixtures/actor_http/proc_join.c -o /tmp/proc-join
taskset -c 0 /tmp/proc-join
```

## Short native ARM matrix

The manual **Native ARM actor qualification** workflow runs on `ubuntu-24.04-arm`. Select it in Actions, choose **Run workflow**, and select the revision to exercise. The run uses one, two, then four server cores as guest capacity permits. Each count starts one process and checks fifteen seconds of mixed traffic in each of the four HTTP/HTTPS whole-request and event modes. Each completed stage must satisfy the same accounting, slow-reader and teardown checks as the local pressure driver.

The same job measures the optimized CPU-heavy HTTP fixture with eight keep-alive connections, 8,192 checked requests per trial and three passes with alternating worker order. It retains raw throughput, latency, worker CPU time, client CPU time and the median speedup relative to one worker. Select **actor-arm-qualification** in the run's artifacts to obtain the reports, runner topology, revision, page size and cgroup quota. A failed run can leave partial reports. Check both job success and the matrix status before recording four-core evidence.

The driver selects one available logical CPU per guest core. With spare cores it puts clients on a separate set. On an exactly four-core runner the clients share the fourth server core during the four-worker row, which can lower measured scaling. The raw rows identify shared CPUs. A smaller guest still runs its available counts. The summary records `incomplete-four-core` when fewer than four cores were selected or the effective cgroup CPU quota was below four or unknown. A run on one guest page size qualifies only that configuration. These short trials complement the longer deployment workload.

Run `48072767148` exercised revision `332698d6b` on native AArch64 GNU/Linux with 4 KiB pages. All 12 pressure stages drained, accounting for 1,997,171 responses and recovering from 450 actor-local allocation refusals. Each process returned to its three-descriptor, single-thread baseline after each stage.

| Server workers | Median requests/s (range over three trials) | Speedup | Worker CPU seconds per wall second |
| ---: | ---: | ---: | ---: |
| 1 | 2,035 (2,019–2,036) | 1.00× | 1.00 |
| 2 | 3,872 (3,870–3,905) | 1.90× | 1.92 |
| 4 | 6,253 (5,997–6,265) | 3.07× | 3.15 |

The guest exposed four distinct cores with unlimited visible CPU quota. The load generator ran on CPU 3 throughout. Only the four-worker row shared a core with it. In the median-throughput four-worker trial the client consumed 0.35 CPU seconds over 1.31 seconds of wall time, about 27% of one core. Four workers reached 77% throughput efficiency relative to one and used 79% of the four cores' aggregate time. Measuring the 3.6× target with a dedicated load generator requires another guest or a separate client machine.

## Fixed-work actor stage without a network client

The manual ARM workflow's `fixed-work` option measures the scheduler on
one, two and four distinct guest cores. The process affinity mask contains
one logical CPU per selected core. Linux may move threads within that mask.
Actor placement stays on the assigned worker thread. All 32 actors are ready before the
driver enters the stage. Each actor runs eight million dependent integer
steps and increments a counter only after checking its final value.
Each fresh process must report all 32 checksums. The Python parent sleeps
while the stage runs.

The experiment compares checkpoint budgets of 1,024 and 64. Both pool modes
create the same idle native pool before measurement. One attaches it to
the stage. For each budget and worker count the driver runs two warm-up
pairs and eight measured pairs, alternating attachment order and reversing
the worker-count order on alternate passes. Stage elapsed time determines
speedup against the one-worker median for the same budget and attachment.
CPU seconds per wall second cover the whole child process including setup
and teardown. The artifact includes the binary digest, visible CPU quotas,
affinity and every raw observation. The summary includes the minimum and
maximum within-pair changes alongside the change in medians.

```sh
target/debug/plenty --no-cache --compile tests/fixtures/actor_http/fixed_work.plenty -o /tmp/actor-fixed-work
python3 -B tests/fixtures/actor_http/fixed_work.py /tmp/actor-fixed-work /tmp/actor-fixed-work-results
```

This workload measures how pinned callbacks and checkpoint overhead scale.
The [HTTP matrix](#short-native-arm-matrix) also includes socket handling,
request parsing, response writes and the load generator.

### Native ARM fixed-work results

Run `48283108233` used four Neoverse-N2 guest cores with no visible CPU
quota, 4 KiB pages and kernel `7.0.0-1020-azure`. Revision `fc05cfa3c`
produced binary SHA-256
`548a23e2e0781cf9a3705525da2836fda6d5f90f3cc5f5443200360598eb59e1`.
All 120 processes, including warm-ups, returned 32 correct checksums.

| Checkpoint budget | Workers | Unattached / attached median (ms) | Unattached / attached speedup | Attached process CPU s/wall s |
| ---: | ---: | ---: | ---: | ---: |
| 1,024 | 1 | 959.8 / 962.8 | 1.00× / 1.00× | 1.00 |
| 1,024 | 2 | 525.2 / 525.1 | 1.83× / 1.83× | 1.98 |
| 1,024 | 4 | 262.3 / 259.7 | 3.66× / 3.71× | 3.52 |
| 64 | 1 | 8,477.9 / 8,543.2 | 1.00× / 1.00× | 1.00 |
| 64 | 2 | 5,120.8 / 5,160.3 | 1.66× / 1.66× | 1.99 |
| 64 | 4 | 2,041.0 / 2,053.3 | 4.15× / 4.16× | 3.92 |

Both attachment modes exceeded the four-worker 3.6× stage speedup target
at both budgets. The tighter budget took 7.9 times as long on four workers
with the pool attached. Idle attachment changed median elapsed time by
less than 1% in every cell. Individual four-worker pairs ranged from −9.17%
to +1.55% at budget 1,024 and −1.26% to +1.27% at 64. These are observations
from one runner. The throughput ratios above four at budget 64 use separately
measured one-worker baselines.

## Mixed CPU and blocking-file event requests

The plain-HTTP event fixture puts six independent keep-alive clients on one
stage. Four request a checked 100,000-iteration arithmetic recurrence, one
requests a short healthy response, and one repeatedly submits an ordinary
file read to a single native worker. Connections turn over after 8,192
requests. Each file response includes the bytes read and two timestamps on
the process monotonic clock. The interval starts just before the worker
appends its timestamp and ends when the actor handles the matching
`Mail.Blocking`. It includes result publication and scheduling and ends before
the HTTP response write. The driver also measures each route end to end.

Before and after the traffic interval, a FIFO holds the only job slot. A
second file request must return 503 while a fast request succeeds. The client
then resets the waiting connection, releases the FIFO and verifies that a new
connection receives the correct file. A final FIFO read remains outstanding
while another connection requests shutdown. Releasing it must produce the
correct reply, a successful stage drain, zero actor heap and stack counters,
and the starting descriptor and thread counts. The reset exercises recovery
from a lost client. A native file read can remain blocked until the writer
releases it.

Each full 30-second window and the entire run require progress from all six
clients. The p99 limits for this loopback workload are 50 ms for fast
requests and worker-to-actor delivery, and 100 ms for CPU and file requests.
These regression thresholds allow scheduling jitter while keeping healthy
replies and file completion delivery below a tenth of a second at p99.
A request that receives no response within ten seconds fails the run.
Latency percentiles use upper histogram bounds. Since each client sends its
next request after its response, the proportions of the three routes can
vary by worker count. Aggregate request throughput measures this closed-loop
mix. The [fixed-work CPU trials](#short-native-arm-matrix) measure scaling
with a constant amount of work.

```sh
target/debug/plenty --no-cache --compile tests/fixtures/actor_http/mixed_blocking.plenty -o /tmp/event-blocking
python3 -B tests/fixtures/actor_http/mixed_blocking.py /tmp/event-blocking --seconds 30
python3 -B tests/fixtures/actor_http/mixed_blocking.py /tmp/event-blocking --workers 4 --seconds 7200
```

By default the harness picks one logical CPU per physical core for the server
and spare cores for the driver. On a four-core guest the driver shares the
last core in the four-worker row. Pass `--server-cpus` and `--client-cpus`
with comma-separated CPU IDs to pin a specific deployment. Each JSON row gives
the masks, binary digest, verified request counts, client and delivery latency,
server CPU time, sampled peak RSS and teardown observations. Progress records
on stderr include current RSS. The manual native ARM workflow saves its
short rows in `blocking.jsonl`.

### Numeric HTTP GET under mixed traffic

Pass `--numeric` to replace the file lane with a
[numeric HTTP GET](../../design/stdlib/http-client.md#numeric-get-for-blocking-workers) to a
controlled loopback origin. The driver starts this origin on its own CPU mask.
Each healthy fetch opens a fresh TCP connection and verifies the returned
body. Fast requests and four CPU-heavy clients continue running while the
fetch client exercises two faults. Each fault round checks the following.

- Once the origin has received the stalled request, it sends no response. A
  second fetch must receive 503 and a fast request must succeed. The numeric
  client must return its typed timeout at its 250 ms deadline, before the
  enclosing ten-second job deadline. A subsequent small fetch must succeed.
- A 256 KiB response fits the 512 KiB output limit and exceeds the 64 KiB
  worker allocation budget. The actor must observe
  `BlockingError.Allocation(AllocError.OutOfMemory)`, then serve a small fetch
  from the same one-worker pool.
- The driver reconciles origin route counts, completed HTTP responses and
  any 503s during recovery. It also checks the stage drain, returned thread
  and descriptor counts, and zero remaining actor heap and stack counters.

Faults run before and after each row, and during measured traffic after five
seconds and at roughly 30-second intervals thereafter. The timed request total
and latency histograms count regular requests. JSON reports fault rounds and
retries separately. The delivery histogram uses the same process clock and
worker-return and actor-callback boundaries as the file probe. Both
end-to-end fetch and CPU p99 must stay within 100 ms, and healthy fast and
delivery p99 within 50 ms.

```sh
python3 -B tests/fixtures/actor_http/mixed_blocking.py /tmp/event-blocking --numeric --workers 1 2 4 --seconds 30
```

On x86-64 GNU/Linux (kernel `7.3.8-300.fc45.x86_64`, 4 KiB pages), the
30-second rows used CPUs 0, 2, 4 and 6 for the server as needed, and CPUs
8, 10, 12 and 14 for the driver and origin. Each ran three fault rounds,
including one while the other five clients were active. The optimized
fixture at `7a586f221` had SHA-256
`addaab0d3925c087197592f84ec0f7fef0b151314fe8d2d68068f66ab612f37f`.

| Event workers | Regular requests | Numeric GETs | Requests/s | Fast / CPU / fetch p99 (ms) | Delivery p99 (ms) | Peak RSS (KiB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 207,687 | 47,468 | 6,923 | 0.401 / 8.651 / 3.211 | 0.102 | 6,160 |
| 2 | 412,038 | 68,945 | 13,734 | 0.262 / 6.291 / 2.163 | 0.084 | 6,252 |
| 4 | 598,912 | 84,251 | 19,963 | 0.238 / 1.966 / 1.376 | 0.319 | 6,784 |

The relative request mix changes with worker count and client response time.
All rows drained to three descriptors and one thread with zero live actor
heaps, heap commitment and stack reservation.

A 180-second four-worker run verified 3,698,812 regular requests including
477,342 numeric GETs. All eight fault rounds recovered on the first attempt.
Six ran during traffic. Worst recorded window p99 was 0.242 ms for fast
requests, 2.064 ms for CPU, 1.638 ms for fetch and 0.221 ms for delivery.
Peak sampled RSS was 6,892 KiB. Shutdown reconciled all 3,698,861 responses
and returned to three descriptors, one thread and zero actor memory counters.

#### Verified TLS with a blocked upstream

Use `--tls` to verify the fixture CA and the name `localhost` on every
client connection to the event server, including fault probes and shutdown.
The blocking worker still fetches from the same plain HTTP numeric origin.
Both transports run the same handler, payloads, client lanes and recovery
checks. Request latency starts after connection setup. Throughput includes
reconnection and fault handling.

```sh
python3 -B tests/fixtures/actor_http/mixed_blocking.py /tmp/event-blocking --numeric --tls --workers 1 2 4 --seconds 30
python3 -B tests/fixtures/actor_http/mixed_blocking.py /tmp/event-blocking --numeric --tls --workers 4 --seconds 180
```

The x86-64 rows used the Ryzen 7 7840HS, Linux `7.3.8-300.fc45.x86_64`,
4 KiB pages and the optimizing Plenty 0.9.13 compiler. Server workers used
CPUs 0, 2, 4 and 6 as needed. The Python clients and controlled origin used
CPUs 8, 10, 12 and 14. Both transports used executable SHA-256
`a4dd9e4a2e29134c72fc1100530859caba0bec86a1f4815c1e16c04398903f83`.
The table reports the second 30-second matrix, after host contention eased.
One-minute host load at the boundaries of these rows was 4.02–6.05 on 16
logical CPUs. An earlier matrix (load 28.59–38.05) achieved only 1,842–2,523
requests/s across both transports. Both matrices passed the same latency
and recovery gates. These are single observations per load condition, and
the share of traffic from each route varies with response time. The
[fixed-route HTTPS benchmark](actor-http-fixed-routes.md) holds each route count constant.

| Transport | Workers | Requests/s | Fast p99 (ms) | CPU p99 (ms) | Fetch p99 (ms) | Delivery p99 (ms) | Peak RSS (KiB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| HTTP | 1 | 6,841 | 0.410 | 9.437 | 3.277 | 0.104 | 6,500 |
| HTTP | 2 | 13,555 | 0.287 | 5.636 | 1.802 | 0.080 | 6,828 |
| HTTP | 4 | 20,798 | 0.233 | 1.933 | 1.606 | 0.084 | 7,392 |
| HTTPS | 1 | 6,727 | 0.459 | 9.437 | 3.342 | 0.115 | 7,224 |
| HTTPS | 2 | 12,852 | 0.303 | 6.685 | 2.294 | 0.094 | 7,484 |
| HTTPS | 4 | 18,405 | 0.254 | 1.769 | 1.442 | 0.090 | 8,016 |

All 36 fault rounds across the two matrices recovered on the first attempt. Every stage reconciled
its response count, returned to three descriptors and one thread, and
released all actor heaps and reserved stack bytes.

The 180-second four-worker HTTPS run verified 3,046,557 regular requests,
including 408,551 upstream fetches. All eight fault rounds recovered on
the first try, six during mixed traffic. Across 30-second windows the
highest fast-request p99 was 0.655 ms and delivery p99 was 0.311 ms.
Peak sampled RSS was 8,116 KiB. Shutdown reconciled all 3,046,606 responses
and returned to three descriptors, one thread and zero actor memory counters.

A separate 35-second four-worker TLS event stage used the
[slow-reader workload](#workload). Linux observed two zero-window stalls.
A fresh healthy request succeeded during each stall, both readers resumed
and verified the entire 6 MiB response, and the stage drained.

The manual ARM workflow's `mixed-tls` selection runs both 30-second matrices
and the 180-second TLS row. Check the recorded client and server CPU masks
before interpreting four-worker throughput.

#### Native ARM numeric GET results

On a four-core AArch64 GNU/Linux runner (kernel `7.0.0-1020-azure`, 4 KiB
pages), the client and loopback origin used CPU 3 throughout. The server
used CPUs 0 through N−1 for N workers, sharing CPU 3 in the four-worker row.
Run `48283119920` used revision `fc05cfa3c` and binary SHA-256
`32b1e8debbd865d9dad427b4017a29c691b0b916d6797b23e6d0551d28dd08c4`.
Each row measured 30 seconds.

| Workers | Regular requests | Numeric GETs | Requests/s | Fast / CPU / fetch p99 (ms) | Delivery p99 (ms) | Peak RSS (KiB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 134,907 | 38,301 | 4,497 | 0.639 / 12.321 / 2.753 | 0.168 | 6,248 |
| 2 | 246,821 | 46,902 | 8,227 | 0.483 / 7.733 / 2.064 | 0.147 | 6,500 |
| 4 | 232,293 | 26,976 | 7,743 | 1.212 / 2.359 / 2.687 | 0.688 | 7,000 |

All nine fault rounds recovered on the first attempt. Each stage accounted
for every response and returned to three descriptors, one thread and zero
actor heap and stack counters. Four workers reduced CPU-route p99, while the
fetch share of regular requests fell from 19% at two workers to 12% at four.
A four-worker throughput comparison with dedicated client capacity remains open.

### Short x86-64 results

The 30-second rows used an optimized fixture built at runtime revision
`61d0a7a3c` on x86-64 GNU/Linux, kernel `7.3.8-300.fc45.x86_64`, with 4 KiB
pages. The server used physical cores represented by CPUs 0, 2, 4 and 6 as
needed. The client used CPUs 8 and 10. The executable SHA-256 was
`54cc9d59e75bd034d94e33ec0836df828243f349bea620b4987ac985fa58b552`.

| Event workers | Timed requests | File completions | Requests/s | Server CPU s/wall s | Fast / CPU / file p99 (ms) | Delivery p99 (ms) | Peak RSS (KiB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 225,947 | 74,333 | 7,531 | 0.96 | 0.410 / 8.127 / 2.687 | 0.121 | 5,788 |
| 2 | 437,072 | 118,096 | 14,569 | 1.90 | 0.246 / 5.899 / 1.278 | 0.087 | 6,044 |
| 4 | 635,211 | 164,567 | 21,173 | 3.58 | 0.205 / 3.212 / 0.918 | 0.059 | 6,800 |

Each process returned to three descriptors and one thread. All six clients
made progress in each row. The four-worker process used about 90% of its
four CPUs. Its CPU-heavy clients completed 129,369 requests, compared with
19,012 at one worker. The relative shares of the routes changed with capacity.

### Two-hour x86-64 results with blocking completions

The same four-worker x86-64 fixture ran uninterrupted for 7,200 seconds
using the short matrix's executable and CPU sets. It completed
152,818,721 timed requests (21,225 requests/s). Of these, 41,327,385
returned the checked file and a pair of delivery timestamps. The server
used 3.52 CPU seconds per wall second.

| Sample | Responses | p50 (ms) | p99 (ms) | Worst checked p99 (ms) |
| --- | ---: | ---: | ---: | ---: |
| Fast request | 77,383,677 | 0.082 | 0.246 | 6.030 |
| CPU request | 34,107,659 | 0.820 | 2.360 | 8.651 |
| File request | 41,327,385 | 0.140 | 0.705 | 8.913 |
| Worker to actor | 41,327,385 | 0.019 | 0.064 | 2.425 |

All six clients made progress in every full sampling interval. The stage counted
152,818,729 completed responses, including the eight verified control
responses outside the timed interval. Server RSS peaked at 6,736 KiB.
The 120 minute-by-minute samples ranged from 6,648 to 6,736 KiB. After the final FIFO read completed and the
stage drained, RSS was 5,432 KiB. The server returned to its original
three descriptors and one thread, reported zero live heaps, used and
committed heap bytes, and reserved stack bytes, and exited successfully.
The short [native ARM run](#short-native-arm-results-with-blocking-completions)
covers the same workload.

### Short native ARM results with blocking completions

Run `48168768501` exercised fixture revision `e482dd0a1` on native AArch64
GNU/Linux with 4 KiB pages (kernel `7.0.0-1020-azure`). The guest exposed
four cores with unlimited visible CPU quota. The driver used CPU 3 throughout
and shared it with the server only in the four-worker row. The executable
SHA-256 was `06caf4ad3c89cd518df5c8403708ec0a9c393eaa3408f276d7a8f3de5b1c61f0`.

| Event workers | Timed requests | File completions | Requests/s | Server CPU s/wall s | Fast / CPU / file p99 (ms) | Delivery p99 (ms) | Peak RSS (KiB) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 263,528 | 100,618 | 8,784 | 1.00 | 0.320 / 6.030 / 0.443 | 0.095 | 6,012 |
| 2 | 516,320 | 175,951 | 17,210 | 1.97 | 0.168 / 3.867 / 0.259 | 0.057 | 6,268 |
| 4 | 612,187 | 166,237 | 20,405 | 3.29 | 0.492 / 2.556 / 0.771 | 0.087 | 6,808 |

All three 30-second rows passed the application, saturation and shutdown
checks and returned to three descriptors and one thread. The four-worker
row completed fewer file reads than the two-worker row while sharing a core
with the driver. This run covers plain HTTP event handlers offloading local
file reads on this guest and page size.

## Reproduction

Run on Linux with Python 3.11 or newer, loopback networking, readable process and TCP tables in procfs, and the repository's TLS fixture certificates. Choose available physical CPU sets for the server and client. Run these commands from the repository root.

```sh
target/debug/plenty --no-cache --compile tests/fixtures/actor_http/resource_pressure.plenty -o /tmp/actor-pressure
taskset -c 8,10,12,14 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 0,2,4,6 --workers 4 --rounds 3 --seconds 15
taskset -c 8,10,12,14 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 0,2,4,6 --workers 1 --rounds 2 --seconds 15
taskset -c 8,10,12,14 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 0,2,4,6 --workers 4 --rounds 1 --seconds 120
```

For two simultaneous long runs, give each server two separate physical cores and each client a different physical core. The commands below run in separate terminals. Each starts a fresh process for one uninterrupted two-hour stage. Adjust CPU numbers to the host topology.

```sh
taskset -c 8 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 0,2 --workers 2 --rounds 1 --modes http --seconds 7200 --keepalive-requests 4096 --progress-seconds 60 >http.jsonl 2>http.log
taskset -c 10 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 4,6 --workers 2 --rounds 1 --modes https --seconds 7200 --keepalive-requests 4096 --progress-seconds 60 >https.jsonl 2>https.log
```

The driver emits a JSON record per stage. When enabled, stderr progress records give elapsed time, verified client counts, cumulative latency quantiles, current server and driver process resources, and host memory, CPU and I/O pressure. On stage failure the driver records the server status before cleanup. It also reports the final exit code and whether it terminated the child. Expected actor traps appear on the server's stderr. Latencies cover individual healthy requests. Process CPU time also includes the fault and slow-reader work. The driver samples descriptors, threads and resident memory at saturation, then roughly every 100 ms during mixed traffic. It records the first, peak and last RSS sample for each five-second window. RSS includes runtime and allocator memory outside actor heaps. These rounds exercise actor-local memory limits, with no machine-wide OOM injection or kernel OOM kill. Deployment traffic and multi-hour TLS event-handler qualification remain open.
