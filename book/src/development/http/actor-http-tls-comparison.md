# Actor HTTP TLS comparison

Matched measurements for [`std.http.server`](../../design/stdlib/http-server.md) and
[`std.actor.http.server`](../../design/stdlib/actor-http-server.md). The
[actor qualification record](actor-http-qualification.md) retains the original
comparison and the platform limits.

## Warm TLS throughput after checkpoint changes

On `a55a2af32`, **five of six routes and worker counts met 80% of
Axum throughput**. The one-worker small GET reached 79.45%. The
one-worker 16 KiB GET passed narrowly at 80.40%. Each cleared the
threshold in five of eight individual rounds.

The [release trials and executable hashes](../../assets/actor-https-a55a2af32.json)
cover 4,915,200 timed requests on one Ryzen 7 7840HS running x86-64
GNU/Linux. The native driver in `benchmarks/axum-reference/compare.py`
used `--actor-only` and `--native-client` with `--rounds 8 --count 800`
at each worker count. Four client processes verified responses on 64
warm TLS connections. Each trial timed 51,200 requests. GETs sent only
the Host header. CPU sets and server order rotated across rounds.

Throughput is median requests/s per server. The target uses **the
actor median divided by the Axum median**. The range and pass count
use ratios within each round. CPU is median server CPU time in
µs/request for actor and Axum respectively.

| Workers | Route | Actor | Axum | Share | Round range | Rounds ≥80% | CPU |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | Small GET | 95,587 | 120,314 | 79.45% | 75.9%–89.5% | 5/8 | 7.81 / 5.66 |
| 1 | 16 KiB GET | 65,116 | 80,991 | 80.40% | 74.7%–88.4% | 5/8 | 12.30 / 9.38 |
| 1 | Echo | 87,166 | 105,022 | 83.00% | 81.5%–89.4% | 8/8 | 8.40 / 6.54 |
| 4 | Small GET | 341,851 | 401,093 | 85.23% | 80.3%–92.7% | 8/8 | 8.40 / 6.54 |
| 4 | 16 KiB GET | 220,455 | 257,325 | 85.67% | 71.0%–106.8% | 7/8 | 13.96 / 11.33 |
| 4 | Echo | 310,594 | 376,860 | 82.42% | 75.2%–87.1% | 7/8 | 8.98 / 7.32 |

Four-worker 16 KiB GET had the widest spread. These runs compare
servers at one revision after the [checkpoint and dispatch changes](../../completed-work/performance.md#actor-checkpoints-message-dispatch-and-decoded-heads).
They do not isolate individual optimizations or measure mixed-load
tail latency.

## Native call guards

On x86-64 GNU/Linux the [warmed burst](actor-https-instructions.md#warm-connections-after-local-readiness-delivery)
on `0b7e1ce65` entered a native guard 74 times per small GET. Request-line
parsing accounted for five, request-target checks for four and fixed
response setup for four. Checkpoints were spread across 78 callers,
including validation runs (13), decoder steps (12) and authority checks
(10). These costs are separate. Checkpoints charge work to the actor,
while guards defer suspension across native callbacks.

The compiler now omits guards for specific runtime imports that cannot
call Plenty and uses narrow calls for the monotonic clock and single-byte
search. The same profile recorded 30 guard pairs and 29,328 instructions
per GET, down from 30,226. Checkpoint calls stayed near 136, with about
1,747 instructions in that helper. Foreign calls, potential allocator
callbacks and destruction keep their protection.

## Instruction counts under load

The [instruction profiles](actor-https-instructions.md#warm-connections-after-local-readiness-delivery)
show where the compiler, HTTP parser and transport removed work. Native
user instructions per small GET fell by 17%. TLS encryption and socket
I/O still consume time on every request.

The [release measurements](../../assets/actor-https-work.json) compare
against `115fdec5b` on x86-64 GNU/Linux. Eight rounds per worker count
rotated CPU sets and run order. Each trial timed 51,200 checked requests
over 64 warm TLS connections. Rates are median requests/s. Change is the
median of the paired changes. Share divides the two median rates.

| Workers | Route | Before | After | Change | Axum | Share |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | Small GET | 89,906 | 93,602 | +4.4% | 117,926 | 79.4% |
| 1 | 16 KiB GET | 60,654 | 63,404 | +4.7% | 80,303 | 79.0% |
| 1 | Echo | 79,786 | 83,802 | +4.9% | 104,562 | 80.1% |
| 4 | Small GET | 325,604 | 338,634 | +2.2% | 419,382 | 80.7% |
| 4 | 16 KiB GET | 231,046 | 241,617 | +6.4% | 285,873 | 84.5% |
| 4 | Echo | 296,717 | 311,542 | +5.2% | 386,196 | 80.7% |

One worker improved in 20 of 24 pairs and four workers in 21 of 24.
The four-worker small GET had the least consistent improvement, with
paired changes from −15.3% to +16.5%. Both single-worker GET medians
remained below 80% of Axum. These trials do not measure mixed-load
tail latency.

## Local readiness delivery

A worker used to start a cross-heap copy for a socket readiness message,
even though it contains only a watch key and flags. The worker now checks
reserved capacity and publishes those values under the directory lock.
When the [local queue](actor-http-home-residency.md#home-local-checkpoint-queues)
has room and no older directory ticket or exit fence intervenes, it claims
the idle actor directly. Dispatch checks rebuilds and mail with one lock
acquisition and uses ownership of the node to distinguish a completed
callback from a suspended one.

The HTTP pool now collects up to 64 events and can service up to 64 turns
before polling again. This amortizes selector work across busy connections.
It can also delay discovery of a newly ready socket during a long batch.
Timers and newly published work still get checked between turns. General
parallel stages keep their eight-turn limit.

The [release trials](../../assets/actor-https-readiness.json) compare against
`e08164883`, including [fresh callback entry](#fresh-callback-entry), on
x86-64 GNU/Linux. Each of eight rounds timed 51,200 checked requests over
64 warm TLS connections with rotating CPU sets and run order. Rates are
median requests/s. Change is the median paired change. Share divides the
two median rates.

| Workers | Route | Before | After | Change | Axum | Share |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | Small GET | 88,590 | 91,878 | +4.7% | 120,928 | 76.0% |
| 1 | 16 KiB GET | 61,758 | 64,171 | +4.2% | 83,218 | 77.1% |
| 1 | Echo | 79,342 | 83,625 | +4.9% | 107,518 | 77.8% |
| 4 | Small GET | 312,448 | 323,629 | +2.6% | 423,183 | 76.5% |
| 4 | 16 KiB GET | 217,049 | 224,135 | +4.2% | 294,240 | 76.2% |
| 4 | Echo | 282,591 | 298,715 | +4.6% | 379,535 | 78.7% |

One worker improved in 22 of 24 pairs. Excluding the unusually slow
seventh small-GET baseline would still give +4.7%. Four workers improved
in 18 of 24 pairs with changes from −15.3% to +36.9%. No median reached
80% of Axum. These trials measure throughput only, leaving tail latency
under mixed loads unmeasured.

Four separate one-worker probe rounds measured mean microseconds from
send return to the next receive entry. The small GET had a poll in
25,623 of 204,796 intervals before and 3,520 after. Larger batches change
which intervals include a poll, so the two no-poll samples cover different
subsets of requests.

| Route | All before | All after | Axum all | No poll before | No poll after | Axum no poll |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Small GET | 2.80 | 2.51 | 0.54 | 2.28 | 2.17 | 0.39 |
| 16 KiB GET | 2.94 | 2.64 | 0.56 | 2.38 | 2.24 | 0.41 |
| Echo | 2.86 | 2.47 | 0.57 | 2.32 | 2.13 | 0.43 |

A separate trace of 5,120 warmed small GETs counted 644 calls to
`epoll_wait` before, 93 after and 87 for Axum. Both Plenty versions made
10,240 signal-mask calls. Across four separate runs of 57,600 small GETs,
median user-space instructions per request fell from 37,868 to 35,886
and cycles from 21,223 to 19,630. Axum used 16,284 instructions and
10,264 cycles. These counts cover the entire server request path. They
cannot attribute all remaining work to scheduling.

## Fresh callback entry

On x86-64 GNU/Linux a fresh actor callback used to capture the worker
context, construct a new context and swap into it. That swap installed the
signal mask the worker already had. Now the worker saves its scheduler
context once with `getcontext` and calls the adapter on the empty guarded
stack. A yield or completion still switches back through `swapcontext`.
Parked callbacks still resume through the full context switch. Scheduling
order, checkpoint budgets and mailbox handling are unchanged.

The [paired trials](../../assets/actor-https-entry.json) used the same
64 persistent connections and both versions of the actor server under
the same probe. These are mean microseconds from send return to the
next receive entry on one worker. Each route and server contributed
204,796 complete intervals across four rounds. The probe marked calls
to `epoll_wait` without timing the context functions. Compare within
this run because the [earlier diagnostic](#inside-the-gap-between-requests)
included extra timestamps.

| Route | All gaps before | All gaps after | No poll before | No poll after | Axum no poll |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small GET | 3.13 | 2.81 | 2.65 | 2.30 | 0.38 |
| 16 KiB GET | 3.36 | 3.07 | 2.82 | 2.47 | 0.40 |
| 1 KiB echo | 3.16 | 2.79 | 2.66 | 2.29 | 0.43 |

The small GET saved about 0.35 µs without a poll, leaving 1.92 µs
relative to Axum. Scheduler bookkeeping, mail delivery and the work on
either side of a callback still contribute to the interval. This probe
does not separate those costs.

Uninstrumented release runs used eight rounds of 57,600 checked requests
per route, server and worker count. CPU sets and run order alternated.
Rates are median requests/s. Change is the median of the eight paired
percentage changes. The Axum share divides the two median rates.
CPU is median server CPU time per request in µs before and after.

| Workers | Route | Before | After | Change | Axum | Share | CPU |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | Small GET | 85,547 | 88,438 | +3.6% | 122,655 | 72.1% | 8.68 → 8.42 |
| 1 | 16 KiB GET | 59,325 | 60,600 | +2.8% | 83,471 | 72.6% | 13.63 → 13.37 |
| 1 | Echo | 77,827 | 79,513 | +2.0% | 108,463 | 73.3% | 9.72 → 9.55 |
| 4 | Small GET | 292,567 | 307,906 | +3.6% | 423,369 | 72.7% | 9.72 → 9.20 |
| 4 | 16 KiB GET | 219,807 | 222,544 | +3.0% | 281,466 | 79.1% | 14.41 → 13.89 |
| 4 | Echo | 273,573 | 281,479 | +3.1% | 384,243 | 73.3% | 10.76 → 10.42 |

All 24 single-worker pairs improved. Four-worker results were noisier,
with 19 of 24 pairs improving and individual changes from −4.7% to +16.4%.
No median reached the 80% target.

A separate single-worker trace counted 10,240 signal-mask calls for
5,120 warmed small GETs, down from [15,360](#inside-the-gap-between-requests).
The worker still saves the scheduler mask and restores it on return.
Across four separate warmed counter runs the median user cycles per
small GET fell from 21,292 to 20,662 and user instructions from 37,958
to 37,871. User counters exclude the kernel work saved by skipping a syscall.

## Where the single worker spends time

These measurements predate [direct entry on fresh callbacks](#fresh-callback-entry).

The largest difference on all three routes was **between requests**. After
a small response write returned, Plenty took 3.45 µs to enter the next
socket read. Axum took 0.57 µs. This is the worker moving on to another
request, usually on a different connection. It includes finishing the
current turn, finding ready work and entering another turn.

These are extra nanoseconds per request for Plenty relative to Axum.
The socket probe measured elapsed time across six rounds per server and
route, with 57,600 verified requests per round. Each value is the difference
of the two means, rounded independently.

| Route | Inside receive | Receive return to send entry | Inside send | Send return to next receive | Total gap |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small GET | 83 | 1,019 | 266 | 2,887 | 4,255 |
| 16 KiB GET | 87 | 2,234 | 162 | 2,948 | 5,431 |
| 1 KiB echo | 81 | 1,043 | 199 | 2,677 | 4,001 |

Every timed request used one receive and one send. The middle interval
includes TLS, parsing, application work and response construction. For the
16 KiB GET, Plenty fills a buffer on each request and Axum uses static
bytes. The socket calls themselves took substantial time in both servers.
Together they explain only 0.25–0.35 µs of the difference. Timings include
preemption and instrumentation overhead.

### Inside the gap between requests

A separate small-GET trace also timestamped selector and context calls.
Of Plenty's 3.52 µs between requests, about 0.41 µs followed the send
before switching back, 0.43 µs elapsed returning to the scheduler,
1.25 µs ran between scheduler return and fresh context setup outside
`epoll_wait`, and 0.22 µs was in `epoll_wait`. Context setup took 0.45 µs
including `getcontext` and the interval before `swapcontext`. Switching
in and reaching the next read took 0.77 µs. The additional timestamps
increase the measured interval. These values describe that trace alone.

The same trace separated intervals containing a selector poll from
intervals without one. Across six rounds, **even without a poll** Plenty
averaged 2.94 µs between requests and Axum 0.37 µs. A larger selector
batch alone cannot eliminate that difference.

| Small GET interval | Plenty count | Plenty mean | Axum count | Axum mean |
| --- | ---: | ---: | ---: | ---: |
| No `epoll_wait` | 302,372 | 2.94 µs | 339,730 | 0.37 µs |
| Includes `epoll_wait` | 43,222 | 7.60 µs | 5,864 | 9.89 µs |

Each round has 57,599 complete intervals. Rows include all the work in
each interval, including dispatch of newly collected events.

Separate counts over 5,120 warmed small requests found 15,360 signal-mask
calls in Plenty and zero in Axum. Plenty called `epoll_wait` 643 times
and Axum 87 times. Call counts alone cannot determine elapsed cost.

Four user-space cycle profiles with 57,600 small requests each sampled
22,387 cycles per Plenty request and 10,141 per Axum request. Classifying
samples by stack pointer placed 15,841 Plenty cycles on actor stacks and
6,244 on non-main threads outside actor stacks. Main-thread and missing
stack samples account for the remainder. The 6,244 cycles include
`PinnedRoot.turn` (934 exclusive cycles), `RootReservation.pop` (353),
payload copying (347), `PinnedWorker.next_ticket` (265) and
`WorkerQueues.enqueue` (265). Axum also schedules work. The entire worker
cost cannot be counted as excess. On actor stacks, allocating and releasing
shared heap blocks together accounted for 925 cycles, borrowed string
views for 684 and entry checkpoints for 665. These samples exclude kernel
time and cannot be added to wall times.

### Throughput without probes

The [trial records](../../assets/actor-https-phases.json) cover revision
`92d7d4a08` on x86-64 GNU/Linux. Four native TLS clients drove 64 warmed
connections on separate physical cores from the server. Each rate is the
median of six interleaved rounds of 51,200 timed requests. The driver
rotated CPU sets and server order, verified response bytes and reconciled
shutdown reports. Reproduction commands are in
`benchmarks/axum-reference/README.md`.

| Workers | Route | Actor requests/s | Axum requests/s | Actor / Axum |
| ---: | --- | ---: | ---: | ---: |
| 1 | Small GET | 84,765 | 121,672 | 69.7% |
| 1 | 16 KiB GET | 55,663 | 81,017 | 68.7% |
| 1 | 1 KiB echo | 77,126 | 106,852 | 72.2% |
| 4 | Small GET | 303,017 | 432,159 | 70.1% |
| 4 | 16 KiB GET | 219,395 | 290,429 | 75.5% |
| 4 | 1 KiB echo | 276,847 | 385,274 | 71.9% |

## Borrowing byte storage during growth

TCP input and HTTP response construction grow buffers through an exclusive
borrow. Passing that borrow through `Bytes.reserve`, `resize` and `extend`
avoids retaining and releasing the backing storage around each operation.
On x86-64, a million reserve/extend/read/shrink iterations retired 311 million
userspace instructions, down from 439 million. The same loop in C retired
38 million. All three produced the same checksum.

On a warmed small HTTPS GET this saved 246 userspace instructions. Across six
paired trials per route and worker count, median throughput changes ranged
from −1.6% to +0.7%. The byte-buffer improvement produced no consistent
server throughput gain.

## Single-core Axum reference

On a Ryzen 7 7840HS, a release Axum 0.8.9 server with Tokio's current-thread
runtime and the ordinary Plenty server both served the same prebuilt 16 KiB
body over HTTP/1.1 and TLS 1.3. They used rustls 0.23.48 with ring and the
same certificate. The entire server process ran on one logical CPU. Four
client processes on separate physical cores checked all 14,400 response
bodies per trial, across 16 persistent connections. The clients warmed each
connection before timing. Each placement ran in both server orders.

| Four-round 16 KiB comparison | Median requests/s | Median server CPU µs/request |
| --- | ---: | ---: |
| Axum | 77,483 | 8.7 |
| Ordinary Plenty before the changes | 16,602 | 48.6 |
| With fixed-width HTTP date formatting | 16,972 | 47.2 |
| With immediate TCP transfers and room for TLS record overhead | 20,384 | 39.6 |

In a separate diagnostic, processing requests on the admission thread
reached 30,976 requests/s. This version prevented admission from advancing
during blocking handlers. The shipping server keeps its dedicated admission
thread. Deferring body-reader construction alone gave essentially the same
throughput as the ordinary worker.

A separate three-route run showed substantial host variability. The 16 KiB
Axum samples ranged from 19,252 to 32,750 requests/s. The table gives
within-run medians and the individual samples retain elapsed and CPU times.
Absolute rates from these two runs should be compared only within each run.

| HTTPS workload | Axum requests/s | Ordinary Plenty requests/s | One actor worker requests/s |
| --- | ---: | ---: | ---: |
| Small GET | 41,861 | 11,782 | 10,270 |
| 16 KiB GET | 22,976 | 8,049 | 6,067 |
| 1 KiB echo | 26,850 | 9,315 | 8,407 |

The ordinary server remains below 80% of Axum on every route.
[Individual trials and binary hashes](../../assets/https-axum-single.json)

A four-round follow-up on the same 16 KiB workload measured 20,065
requests/s for the ordinary server before combining writes, 21,680
afterwards and 80,743 for Axum. All 57,600 timed responses per binary
passed body verification. The ordinary server reached 27% of Axum.
[Individual follow-up trials](../../assets/https-axum-combined.json)

### Reusing a recently active connection on one worker

The ordinary worker can take a recently served connection directly from a
bounded queue shared with admission. Admission enforces idle limits and
can reclaim a connection while the handler blocks. The table gives median
requests/s over four x86-64 rounds. Each binary completed 57,600 verified
responses per route. All server threads shared one logical CPU.

| Route | Before reuse | With reuse | Axum | With reuse / Axum |
| --- | ---: | ---: | ---: | ---: |
| Small GET | 25,046 | 51,525 | 113,745 | 45% |
| 16 KiB GET | 20,457 | 40,874 | 75,339 | 54% |
| 1 KiB echo | 23,077 | 47,297 | 93,431 | 51% |

[Per-trial throughput, server CPU, latency and shutdown counts](../../assets/https-axum-worker-reuse.json)

### Reusing worker buffers and parsed input

On x86-64, the ordinary server keeps one set of request and response buffers
per worker. The request job and TLS stream state stay in stable allocations
as a connection moves between the worker and admission. A worker parses
complete gathered heads in place and can append a complete fixed-length
request body directly to the handler's destination. Literal routes preserve
registration order. Repeated fixed responses can reuse a validated header
for the current second.

The three binaries ran in interleaved order over eight rounds with alternating
CPU placement. Each served 115,200 verified responses per route. The table
gives median requests/s from the single-core HTTPS harness.

| Route | Parent Plenty | Revised Plenty | Axum | Revised Plenty / Axum |
| --- | ---: | ---: | ---: | ---: |
| Small GET | 55,179 | 93,394 | 104,012 | 89.8% |
| 16 KiB GET | 40,055 | 61,721 | 73,719 | 83.7% |
| 1 KiB echo | 47,782 | 80,808 | 92,192 | 87.7% |

The parent includes the borrowed enum-tag compiler change. This comparison
covers warm ordinary HTTPS on one x86-64 machine. Host load affects both
servers. The [individual trials](../../assets/https-axum-worker-buffers.json) include binary
hashes, server CPU time, placement, latency and shutdown counts.

## Single-worker actor HTTPS after readiness batching

Eight interleaved rounds used the same ordinary Plenty and Axum binaries
as the ordinary worker-buffer comparison, and compared the whole-request
actor server before and after the changes. Each server used one physical
core. Sixteen persistent connections on four separate client cores verified
115,200 timed response bodies per route and server. The table gives median
requests per second on this Ryzen 7 7840HS.

| Route | Parent actor | Revised actor | Ordinary Plenty | Axum | Actor / Axum |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small GET | 25,702 | 63,679 | 97,106 | 119,992 | 53.1% |
| 16 KiB GET | 16,520 | 45,962 | 66,249 | 85,149 | 54.0% |
| 1 KiB echo | 23,315 | 57,961 | 86,231 | 107,368 | 54.0% |

A worker can dispatch several ready actors between selector polls. A
connection keeps its HTTP and TLS state together between turns and reuses a
validated header for matching fixed responses. The whole-request adapter
can give its handler the parsed request directly when a fixed body is
already buffered. The measurements cover these changes together. They
exclude TLS setup and cold connections. The [individual trials](../../assets/https-actor-single-worker.json)
include binary hashes, CPU time, placement, latency and shutdown counts.

## Four-worker Axum reference

Axum used four Tokio workers for connections and Plenty used four actor
workers. Each server process was restricted to four physical cores, while
four client processes shared sixteen persistent TLS connections on four
other physical cores. The groups exchanged places between rounds. Each
binary served 57,600 verified timed responses per route across four rounds.

| Route | Actor requests/s | Axum requests/s | Actor / Axum |
| --- | ---: | ---: | ---: |
| Small GET | 202,336 | 191,204 | 105.8% |
| 16 KiB GET | 137,749 | 140,960 | 97.7% |
| 1 KiB echo | 175,444 | 181,530 | 96.6% |

All three routes exceeded 80% of Axum on this workload. The clients used
about 3.1–3.2 cores, and Axum used about 1.7–1.8 cores. Higher concurrency
or a faster client could change the throughput ratio. The [trial records](../../assets/https-actor-four-worker.json)
include both processes' CPU measurements and the exact binary hashes.

## Delivering decoded requests into caller storage

The decoder can place its event directly in the connection's storage. Compiled
actor code enters its native-call guard when a last release drains destructors.
Byte access, retain and inline payload relocation can run directly. The table
compares the release builds with sixteen established HTTPS connections. Each
number is the median requests/s across eight interleaved rounds for one worker
or four rounds for four workers.

| Workers | Route | Parent actor | Revised actor | Axum | Actor / Axum |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | Small GET | 44,793 | 49,184 | 94,735 | 51.9% |
| 1 | 16 KiB GET | 28,581 | 34,469 | 63,671 | 54.1% |
| 1 | 1 KiB echo | 39,741 | 43,887 | 80,528 | 54.5% |
| 4 | Small GET | 112,862 | 123,972 | 100,397 | 123.5% |
| 4 | 16 KiB GET | 88,910 | 90,777 | 78,196 | 116.1% |
| 4 | 1 KiB echo | 112,592 | 115,583 | 93,831 | 123.2% |

A second control used four native Rust TLS clients driving 64 persistent
connections. Each connection checked the status, length and full response
body for 800 timed requests. All server reports reconciled the warm requests,
timed requests and shutdown. Medians across four interleaved rounds follow.

| Workers | Route | Actor requests/s | Axum requests/s | Actor / Axum |
| ---: | --- | ---: | ---: | ---: |
| 1 | Small GET | 29,332 | 84,688 | 34.6% |
| 1 | 16 KiB GET | 20,242 | 47,551 | 42.6% |
| 1 | 1 KiB echo | 26,413 | 69,133 | 38.2% |
| 4 | Small GET | 162,094 | 310,226 | 52.3% |
| 4 | 16 KiB GET | 113,569 | 185,571 | 61.2% |
| 4 | 1 KiB echo | 154,881 | 288,774 | 53.6% |

The higher-concurrency measurement changes both the client implementation
and the number of connections. It exposes a gap to Axum at both worker counts.
Other activity on this shared host also varied between runs. The
[trial records and native client source](../../assets/https-actor-decoder-moves.json)
include per-run CPU usage and the paired executable comparisons.

## Matching the HTTP readiness batch to worker turns

A pinned HTTP worker could collect 64 level-triggered events and service at
most eight tickets before polling again. On a busy worker this repeatedly
polled the same per-actor watch groups before their actors could read.
This experiment reduced the HTTP batch to eight events. The
[64-turn HTTP window](#local-readiness-delivery) later raised both bounds
together. The general stage
retains its configured selector capacity and the eight-turn polling bound.

With one worker, 64 persistent connections and 5,185 verified small requests,
including warmup and shutdown, strace counted 42,333 epoll waits with the
larger batch and 6,347 with eight events. The throughput measurements below
ran separately without tracing. Four interleaved rounds per comparison used
the native TLS clients and affinity rotation described above. The gain
column compares with the parent actor build. The last three columns use a
separate direct comparison against Axum.

| Workers | Route | Gain over parent | Actor requests/s | Axum requests/s | Actor / Axum |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | Small GET | +50.0% | 62,598 | 107,137 | 58.4% |
| 1 | 16 KiB GET | +27.5% | 37,957 | 73,416 | 51.7% |
| 1 | 1 KiB echo | +35.9% | 54,805 | 96,729 | 56.7% |
| 4 | Small GET | +7.3% | 191,306 | 344,040 | 55.6% |
| 4 | 16 KiB GET | +10.1% | 137,564 | 209,413 | 65.7% |
| 4 | 1 KiB echo | +8.3% | 176,739 | 297,656 | 59.4% |

The [individual trials](../../assets/https-actor-ready-batch.json) include
server and client CPU time per elapsed second and shutdown counters. The
80% throughput target remains open for both worker counts.

## Passing enum moves in registers

The compiled mover receives the two packed value words, the type descriptor
and the destination directly. It returns the new low word. The caller retains
the original high word, including its discriminants. The compiler records
the width of an enum discriminant in the move plan. Older plans leave that
byte zero and the runtime derives the width from the variant count.

For 32 warmed small HTTPS GETs on x86-64, passing these operands through the
general dispatcher had required about 20 calls per GET. Recording the width
reduced the instructions inside the payload mover reached by those calls from
2,639 to 2,150. Passing the operands in registers then reduced the whole
trace from 43,695 to 42,818 instructions per GET. With 64 persistent
connections and one worker, four native runs measured a median of 40,233
retired userspace instructions per GET before both changes and 39,317 after.
The median within-round throughput changes for small GET, 16 KiB GET and
1 KiB echo were +0.5%, +2.6% and −3.4% on one worker, and −0.1%, +3.6% and
−1.0% on four. The throughput effect varies by route.

## Moving enum payloads during actor turns

The compiler records how each enum variant moves. A runtime move can copy a
fixed-size payload directly, keep a scalar in its value word, or read the
nested tag. Variants containing internal addresses still use relocation.
This applies to compiled programs that move enum payloads, including messages
and HTTP results in an actor turn.

Four interleaved rounds per route compared this compiler change alone with
the eight-event HTTP worker on x86-64. Each sample used 64 persistent TLS
connections and 51,200 timed requests. The throughput column is the median
of the within-round ratios. CPU columns are median server microseconds per
request. Small GET throughput varied across rounds on this shared host.

| Workers | Route | Throughput change | Parent µs | With variant metadata µs |
| ---: | --- | ---: | ---: | ---: |
| 1 | Small GET | +6.0% | 16.21 | 14.36 |
| 1 | 16 KiB GET | +1.9% | 26.07 | 25.78 |
| 1 | 1 KiB echo | +1.7% | 18.26 | 17.19 |
| 4 | Small GET | -0.8% | 15.82 | 15.14 |
| 4 | 16 KiB GET | +11.3% | 26.76 | 23.83 |
| 4 | 1 KiB echo | +8.3% | 19.73 | 17.77 |

In four separate one-worker measurements of 57,600 warm small GETs, median
userspace instructions per request fell from 50,910 to 42,423 (16.7%).
All benchmark trials validated the response contents and completion counts.
The [measurements](../../assets/https-actor-payload-copies.json) compare two
actor builds. The [matched Axum throughput target](#matching-the-http-readiness-batch-to-worker-turns)
remains open.

## Sending small TLS records directly

A small application write used to drain rustls into the TCP output buffer, then
send those same bytes to the socket. When TCP has no earlier output, the actor
can send directly from rustls. The one-slice case uses Linux `send` with
`MSG_DONTWAIT | MSG_NOSIGNAL`. Multiple slices use `sendmsg`. After a short
write, the bounded output buffer takes the remaining ciphertext.

Six paired x86-64 rounds used 64 persistent connections and 51,200 checked
responses per trial. Each cell gives the median paired change in requests/s
against the selector-poll revision. [Individual trials](../../assets/actor-https-single-record-send.json)

| Workers | Small GET | 16 KiB GET | 1 KiB echo |
|---:|---:|---:|---:|
| 1 | +2.8% | +2.4% | 0.0% |
| 4 | +3.3% | +1.5% | +1.9% |

The warmed one-connection small GET trace fell from 44,452 to 43,090
userspace instructions per request. A separate small-response run forced
5,315 would-block results and 5,315 sends of 13 bytes across direct and
buffered writes. All response bodies validated. The server drained with
5,185 accounted requests including shutdown and zero rejections or errors.

## Sending full TLS records directly

On x86-64 Linux a full 16 KiB TLS application record can go straight from
rustls to the socket when the TCP output queue is empty. This removed one
16,406-byte ciphertext copy per response in a run of 5,184 large responses.
The encryption input copy remained. A second run forced 1,728 would-block
results and 1,728 sends of just 13 bytes. All bodies validated and the
server counted 5,185 requests including shutdown, with zero rejections or errors.
A separate small-response run counted zero direct sends.

Four paired rounds compared this change with the enum-payload revision above,
using 64 persistent connections and 51,200 timed requests in each trial.
For the 16 KiB GET, median throughput rose from 13,438 to 13,519 requests/s
at one worker and from 27,430 to 30,458 at four. Median server CPU per
request fell from 49.02 to 45.51 µs and from 41.99 to 38.96 µs respectively.
The host was busy and absolute rates varied substantially between runs.

A separate four-round comparison used the same clients, core sets and rotation
for the actor server and Axum. Each entry is median requests per second.
The [raw results](../../assets/actor-https-direct-send.json) include the
server and client CPU utilization and completion report for every trial.

| Workers | Response | Actor | Axum | Actor / Axum |
|---:|---|---:|---:|---:|
| 1 | Small GET | 56,900 | 102,297 | 55.6% |
| 1 | 16 KiB GET | 36,072 | 68,295 | 52.8% |
| 1 | 1 KiB echo | 47,981 | 90,839 | 52.8% |
| 4 | Small GET | 207,925 | 348,623 | 59.6% |
| 4 | 16 KiB GET | 145,136 | 174,037 | 83.4% |
| 4 | 1 KiB echo | 194,170 | 290,346 | 66.9% |

## Where the actor server spends extra work

The x86-64 instruction profiles below compare an experimental actor binary
that offered every application write directly to TCP with the matched Axum
server. Both used the same encrypted requests and response validation. Each
cell covers two runs of 57,600 timed requests, with the server and client
core sets exchanged between runs. The counts estimate retired userspace
instructions from exclusive samples at a fixed hardware-counter period.

| Workers | Response | Actor instructions/request | Axum instructions/request | Difference |
|---:|---|---:|---:|---:|
| 1 | Small GET | 41,149 | 16,261 | 24,888 |
| 1 | 16 KiB GET | 67,337 | 38,035 | 29,302 |
| 1 | 1 KiB echo | 50,169 | 22,729 | 27,440 |
| 4 | Small GET | 40,945 | 16,613 | 24,332 |
| 4 | 16 KiB GET | 67,148 | 39,059 | 28,089 |
| 4 | 1 KiB echo | 50,012 | 24,209 | 25,803 |

For a one-worker small GET, 6,880 actor instructions landed in ownership,
heap allocation and enum copying routines, 3,231 in actor checkpoints and
native-call guards, and 3,314 in named scheduler routines. Axum also allocates
and schedules work. Exclusive symbols identify the routines being charged,
but do not establish how much of each cost can be removed. On the 16 KiB GET,
named cryptographic routines took 21,928 instructions on Plenty and 21,917
on Axum, despite a 29,302-instruction gap for the complete request.

A separate warmed syscall trace over 5,120 small GETs on one worker recorded
one receive and one send per request in both servers. Plenty made 15,360
signal-mask calls and 5,850 epoll waits. Axum made zero signal-mask calls
and 89 epoll waits. Tracing individual descriptors in a repeat run on the
full-record-only binary showed 649 waits on the worker selector and 5,188 on
64 per-connection watch groups. The worker polls each ready group to recover
the watch key and event flags. The extra polling is a candidate for a direct
single-watch path that preserves private socket waits and actor retirement.
Syscall tracing was used for counts only.

Stack traces for a separate 256-request run attributed 256 signal-mask
queries to `getcontext` and 512 mask switches to `swapcontext`. A debugger
counted 407 calls to `plenty_actor_release` during four warmed small GETs.
Of those, 202 passed a null moved-out slot, 40 passed an immortal value, and
16 passed inline values. Those cases return immediately. The HTTP framing
function `declared` alone accounted for 44 of the null calls. Debugger
counts include worker bookkeeping during the measured interval.

## Borrowing TLS buffers during actor turns

On x86-64, a debugger counted calls over four small GETs on a warmed TLS
connection. Blocking inside the debugger was used only for call attribution.
The previous binary made 140 retains and 407 releases. Actor-instrumented
cleanup now tests moved-out slots before entering the runtime. TLS state and
record operations borrow their session handle, and TLS reads and ciphertext
drains borrow their destination buffer. The same trace recorded 71 retains
and 136 releases, including zero releases of a null slot. In the previous
binary, 24 retains in the decrypt routine came from loading the session and
output buffer for 12 TLS reads.

In four paired hardware-counter runs on one worker, the median fell from
42,408 to 41,278 userspace instructions per small GET (2.7%). Each run used
57,600 timed requests. Elapsed throughput against the parent was mixed.
For one worker, small GET was flat, 16 KiB GET fell 5.8%, and echo rose
2.3%. For four workers the changes were −0.9%, +2.4%, and +0.3%.

A separate comparison used 64 persistent connections, four rounds, and
51,200 timed requests per trial. Client and server core sets switched each
round. Every trial verified responses and drained the server.

| Workers | Response | Actor req/s | Axum req/s | Actor / Axum |
|---:|---|---:|---:|---:|
| 1 | Small GET | 69,068 | 113,445 | 60.9% |
| 1 | 16 KiB GET | 45,856 | 79,900 | 57.4% |
| 1 | 1 KiB echo | 60,964 | 100,437 | 60.7% |
| 4 | Small GET | 252,680 | 396,062 | 63.8% |
| 4 | 16 KiB GET | 178,267 | 207,173 | 86.0% |
| 4 | 1 KiB echo | 212,059 | 333,002 | 63.7% |

## Delivering socket readiness directly

An HTTPS connection actor watches its own socket. Registering that socket on
the worker selector lets the kernel return its readiness flags with the actor's
routing key. The previous registration woke the worker for the actor's epoll
group, then needed a second system call to read the socket flags. Public events
still enter the bounded actor mailbox. Private waits and borrowed file
registrations use the [worker watch group](https://github.com/plentylang/completed-proposals/blob/main/multicore-actors/evidence.md#worker-socket-readiness-and-timers).

With 64 persistent connections and one worker, tracing 5,120 timed small
GETs counted 5,794 `epoll_wait` calls before this change and 641 after it.
The parent polled 65 distinct descriptors. The new build polled one. Both
servers reported 5,185 requests including warmup and shutdown, with zero
errors or rejections.

The first direct-watch build also changed the optimizer's register choices
in the checkpoint routine. Even a checkpoint with budget remaining saved and
restored four extra registers. Keeping the yield path out of line removed
those saves. Four paired runs counted 42,642 userspace instructions per
small GET before this adjustment and 41,263 after it. Both builds charge the
same checkpoints.

Four paired x86-64 rounds against Axum produced these median requests per
second. Server and client ran on disjoint cores and exchanged CPU sets between
rounds. Other build activity shared the host, so the syscall counts give a
more reproducible measure of the work removed.

| Workers | Response | Actor req/s | Axum req/s | Actor / Axum |
| ---: | --- | ---: | ---: | ---: |
| 1 | Small GET | 72,311 | 112,323 | 64.4% |
| 1 | 16 KiB GET | 45,104 | 77,290 | 58.4% |
| 1 | 1 KiB echo | 63,133 | 99,473 | 63.5% |
| 4 | Small GET | 223,022 | 375,581 | 59.4% |
| 4 | 16 KiB GET | 155,918 | 205,747 | 75.8% |
| 4 | 1 KiB echo | 205,847 | 333,680 | 61.7% |

## Constructing empty HTTP collections

The HTTP decoder constructs a header list and a trailer list for each small
GET. Both start empty. The runtime now allocates each collection header once,
writes its initial value directly, and reserves element storage when capacity
is first requested. In a warmed trace of 32 verified HTTPS GETs on x86-64,
the two constructions together fell from 978 to 622 userspace instructions
per request. Appending the first header still cost 993 instructions.

Across four native runs with one worker, the median fell from 40,691 to
40,371 retired userspace instructions per small GET. With 64 persistent
connections, median throughput rose from 75,877 to 81,091 requests/s for that
route. Four-worker echo throughput fell from 268,757 to 257,744 requests/s
in the same experiment. The instruction counts isolate a small saving;
the throughput differences also include run-to-run variation.

The [warmed request call graphs](actor-https-instructions.md) attribute payload copies and HTTP parsing to their callers.

## Storage for actor callback contexts

A handler receives a context that can briefly borrow its stage's operations.
The compiler uses the type of an empty optional field to identify the stage.
The old field reserved inline space for the entire stage even though it was
always empty. An optional box names the same type and occupies a fixed-size
slot. The runtime still obtains the stage address from the active dispatch and
checks its type. Constructing the context allocates no box.

A debugger counted calls to glibc's active copy and clear routines during
four small TLS GETs on one warmed connection. The direct caller and byte
count identified four 624-byte copies and one 624-byte clear of the callback
context per request. All five disappeared with the smaller witness. The
x86-64 callback's stack frame shrank from 7,328 to 1,232 bytes in this build.

| Per small GET | Actor parent | Actor with compact witness | Axum |
| --- | ---: | ---: | ---: |
| libc copy calls | 43 | 39 | 19 |
| Bytes copied by libc | 5,464 | 2,968 | 2,039 |
| Bytes cleared by libc | 2,640 | 2,016 | 66 |

The debugger excludes inlined operations. Four paired 57,600-request runs
isolating the witness on the TLS-borrow revision measured 41,319 versus
40,764 userspace instructions per small GET. Axum's copies included its
routing and middleware state. The remaining actor copies include the
readiness message passed from the scheduler to the callback.

With direct socket readiness and the smaller witness together, four
interleaved rounds per route gave the following medians. Against the
direct-watch parent, the elapsed changes were mixed. One-worker small GET
fell 5.8% and echo rose 19.8%. Four-worker small GET rose 8.5% and echo
fell 2.1%. The comparison uses 64 persistent client connections and validates
every response. [Individual trials](../../assets/actor-https-context-witness.json)

| Workers | Response | Actor req/s | Axum req/s | Actor / Axum |
| ---: | --- | ---: | ---: | ---: |
| 1 | Small GET | 73,848 | 118,715 | 62.2% |
| 1 | 16 KiB GET | 51,099 | 78,678 | 64.9% |
| 1 | 1 KiB echo | 64,998 | 104,639 | 62.1% |
| 4 | Small GET | 221,878 | 373,123 | 59.5% |
| 4 | 16 KiB GET | 179,562 | 209,487 | 85.7% |
| 4 | 1 KiB echo | 254,270 | 357,120 | 71.2% |

## Equal-core parallel HTTPS on x86-64

On 2026-12-10, the ordinary and parallel whole-request actor servers used
the same optimized compiler at `2453e4da6`. Each served 16 persistent,
certificate-verified TLS 1.3 connections on a Ryzen 7 7840HS. In each
trial four client processes on four separate physical cores checked all
14,400 response bodies. One request per connection warmed the TLS session
and application before timing. The measured workload excludes startup,
handshakes and shutdown. The actor server retained its default stage quantum.

The paired entries give **ordinary / actor** medians over four runs.
Throughput, server CPU per request and process peak RSS are from fixed work
at full client speed. The final column is a separate trial at **6,000
requests/s total**, with the same requests, route and connections. Its p99
runs from the scheduled send time to the validated response, including
client delay. The [individual trials](../../assets/actor-https-x86-parity.json)
also report p99 measured from the actual send.

| Route | Cores | Requests/s | Actor/ordinary | CPU µs/request | Peak RSS MiB | Paced p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Small GET | 1 | 23,674 / 24,056 | 1.02× | 35.8 / 37.8 | 6.0 / 7.9 | 2.18 / 2.82 |
| Small GET | 4 | 78,262 / 76,169 | 0.97× | 34.0 / 39.2 | 6.8 / 8.3 | 1.72 / 4.69 |
| 1 KiB echo | 1 | 22,179 / 20,714 | 0.93× | 37.5 / 44.1 | 6.0 / 7.9 | 2.40 / 2.56 |
| 1 KiB echo | 4 | 88,832 / 69,675 | 0.78× | 35.8 / 42.0 | 6.8 / 8.2 | 2.21 / 1.82 |
| 16 KiB GET | 1 | 15,863 / 11,419 | 0.72× | 51.0 / 71.2 | 6.0 / 8.4 | 2.19 / 2.89 |
| 16 KiB GET | 4 | 57,343 / 36,098 | 0.63× | 49.3 / 75.0 | 6.9 / 8.7 | 1.91 / 2.78 |

Small replies were within 3% on throughput at both core counts. The actor
server used more CPU per request on every route. The largest gap was the
16 KiB reply. Moving from one to four cores increased its throughput by
3.61× for the ordinary server and 3.16× for actors. One-minute host load
ranged from 3.12 to 12.62 in the main matrix. Trial order was reversed on
each placement, and both servers saw both placements. These short loopback
trials measure this traffic mix and concurrency.

### 16 KiB output-buffer probe

At `2453e4da6` the default actor transport had 4 KiB of output space. TLS reserves some
of it for record overhead. Even when the socket can accept the entire
response, the connection must submit the 16 KiB body in pieces. The
ordinary server and the stock actor server were rerun alongside a build
whose only configuration change was `config.output_buffer = 32768`.

Across four within-round comparisons per worker count, the median throughput
ratio for the larger buffer versus the stock actor buffer was 1.17× on one
core and 1.10× on four. Server CPU per request fell in seven of eight
pairs. The median CPU reductions were 13% and 10%, respectively. Median
peak RSS rose by about 0.55 MiB on each configuration with 16 connections.
The larger buffer delivered a median 80% and 84% of ordinary throughput
in the same measurement rounds.
One one-core pair saw a 40% throughput drop with the larger buffer. The
results include that pair.

Two separate one-worker profiles per default server sampled user cycles
during the warmed 16 KiB workload. Actor checkpoint and native enter/leave
routines together accounted for 12.7–13.5% of sampled actor cycles.
Memory movement and TLS encryption appeared in both servers. Leaf samples
do not identify which callers caused that work. The [demand-sized output measurements](#demand-sized-actor-output) follow up on these samples.

### Demand-sized actor output

A warmed 16 KiB GET previously took six TLS plaintext writes, six ciphertext
drains and six nonblocking TCP writes per response. With the new default, each
count fell to two. The connection still sent itself one resume message per
response. These counts come from a separate debugger run over 16 validated
responses on one connection. The timed runs used uninstrumented executables.

The actor HTTP server now starts with up to 4,096 bytes of TCP output and
grows to a default ceiling of 16,448 bytes when a write needs it.
TLS drains ciphertext directly into a reserved range of that buffer.
An HTTP handler's borrowed body still needs an owned queue while a partial
write waits for another turn.

In four rounds of the three-server comparison, each server had 16 warm
connections, identical bodies and an equal number of physical cores.
Entries are medians, in the order **ordinary / stock actor / demand-sized actor**.

| Cores | 16 KiB GET requests/s | Server CPU µs/request | Peak RSS MiB |
| ---: | ---: | ---: | ---: |
| 1 | 16,424 / 12,232 / 15,612 | 49.0 / 66.0 / 54.5 | 6.02 / 8.35 / 8.87 |
| 4 | 57,257 / 38,213 / 51,367 | 45.8 / 67.4 / 54.5 | 6.85 / 8.78 / 9.23 |

The demand-sized actor delivered 95% of ordinary throughput on one core and
90% on four. Active large writers used about 0.5 MiB more process RSS than
stock with 16 connections. With 96 idle TLS clients that had each received
a small reply, both actor builds had a median incremental RSS of 105.75
KiB per connection across four samples.

A separate paired matrix compared **stock / demand-sized actor** under full
load and at 6,000 requests/s. The paced p99 includes client scheduling delay.

| Route | Cores | Requests/s | CPU µs/request | Paced p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Small GET | 1 | 24,822 / 24,722 | 36.5 / 36.8 | 1.78 / 1.90 |
| Small GET | 4 | 74,867 / 52,722 | 41.0 / 42.7 | 1.58 / 2.41 |
| 1 KiB echo | 1 | 14,527 / 16,828 | 66.7 / 62.2 | 2.34 / 6.20 |
| 1 KiB echo | 4 | 91,093 / 90,795 | 37.8 / 37.5 | 1.61 / 1.52 |
| 16 KiB GET | 1 | 12,164 / 15,343 | 66.3 / 55.9 | 30.30 / 3.42 |
| 16 KiB GET | 4 | 46,788 / 60,124 | 65.3 / 53.8 | 1.66 / 2.35 |

The four-core small GET result prompted eight more alternating pairs on the
same placements. Their medians were 85,282 / 87,129 requests/s and 35.1 /
36.5 CPU µs/request. The apparent throughput loss did not repeat. Tail
latency varied on the shared host. The slowest one-core paced large trial
delivered 5,410 / 5,676 requests/s. These runs support a large-write CPU
improvement and leave deployment latency to be measured under representative
load. The [raw trials, binary hashes and trace](../../assets/actor-https-demand-output.json)
include both sets of small GET results.

To repeat the comparison, compile the stock actor and ordinary executables
at the baseline revision in the artifact. Build the actor fixture at the
recorded implementation revision using the same release settings. Pass the
stock and new actor executables as the two positional arguments to
`https_parity.py` for the paired matrix. For the three-way large-response
comparison, pass ordinary and stock positionally and the new actor as
`--buffer-probe`.

### Generating a 16 KiB response directly

For a fixed body, an actor handler can now fill the HTTP queue through
[`respond_buffer`](../../design/stdlib/actor-http-server.md#produce-a-fixed-length-body-in-the-queue).
The borrowed actor fixture kept 16 KiB of repeated bytes per active handler
and copied them on each reply. The direct fixture asks the queue to initialize
the same body with `fill=120u8`. All three servers returned identical bytes.

| Server | One worker, requests/s | Four workers, requests/s |
|---|---:|---:|
| Ordinary HTTPS | 16,077 | 60,205 |
| Actor, cached borrowed body | 15,027 | 47,025 |
| Actor, directly filled body | 15,256 | 47,535 |

Each cell is the median of four x86-64 trials with 16 warm TLS connections and
14,400 verified responses per trial. Server and client CPU placements swapped
between rounds. All three fixtures used the same compiler and TLS settings.
Direct production removed the source buffer and its copy. Median throughput
rose 1.5% and 1.1%, within the variation between trials. Median peak process
RSS fell by 178 and 346 KiB. These results cover a repeated-byte body. A
serializer that overwrites each byte also pays for the initial fill.
The [individual trials and executable hashes](../../assets/actor-https-direct-body.json)
include CPU time, RSS, latency and shutdown counts.

### Reproduce the x86-64 matrix

Use a release build of Plenty and eight distinct physical cores. The driver
checks that the specified logical CPUs have distinct sibling sets. The
server uses CPU 0 or CPUs 0,2,4,6 while clients use 8,10,12,14. The
alternate placement swaps those sets and uses CPU 8 for one worker.
Each configuration runs twice at each placement.

```sh
plenty --no-cache --no-strip --compile examples/https_server_bench.plenty -o /tmp/ordinary-https
plenty --no-cache --no-strip --compile examples/actor_https_server_bench.plenty -o /tmp/actor-https
driver=tests/fixtures/actor_http/https_parity.py
python3 -B "$driver" /tmp/ordinary-https /tmp/actor-https
sed '/config.capacity = setting/i\    config.output_buffer = 32768' examples/actor_https_server_bench.plenty > /tmp/actor_32k.plenty
plenty --no-cache --no-strip --compile /tmp/actor_32k.plenty -o /tmp/actor-32k
python3 -B "$driver" /tmp/ordinary-https /tmp/actor-https --buffer-probe /tmp/actor-32k
```

## Single-stage comparison from November 2026

Measured on 2026-11-01 at source revision `c397a845`, after the private TLS
configuration reconstruction (issue #641) and completion-credit changes
(issue #644). The [raw results and replay sources](../../assets/actor-https-comparison.json)
retain all samples, source fixtures, the driver, a reproduction script, an
independent validation script, compiler/native hashes and machine load snapshots.
Compiler SHA-256:
`13c6ed9514305a6d67592417265034555283bb7e8635188dcddc77091c907aa6`.
The compiler was built with `cargo build --locked --bin plenty`; native fixtures
used `--release --compile` with `PLENTY_CACHE=off`.

The Ryzen 7 7840HS host ran Linux 7.2.11 x86-64 GNU/Linux. One worker and the
single actor stage used CPU 0; four workers used physical cores 0, 2, 4 and 6.
Clients used physical cores 8, 10, 12 and 14. Three rounds alternated
worker/actor/four-worker order, reversing it in the middle round. Every workload
started a fresh server, with 5,000 requests at the stated concurrency. All
270,000 measured requests completed with zero failures or missing responses.
Idle measurements used 984 connections in each configuration. No task-local
builds or search indexing ran during measurement; unrelated shared-host activity
was uncontrolled. The host's one-minute load average was 2.88 before and 2.72
after the complete run.

## HTTPS throughput and latency

Median requests/second across three samples:

| Workload | One worker / one core | Actor / one core | Four workers / four cores |
|---|---:|---:|---:|
| Small, 1 keep-alive client | 18,876 | 25,956 | 20,925 |
| Small, 16 keep-alive clients | 21,874 | 34,379 | 89,255 |
| Small, 64 keep-alive clients | 19,955 | 28,641 | 64,121 |
| New connection, 16 clients | 3,788 | 3,794 | 4,465 |
| 16 KiB response, 16 clients | 14,279 | 13,332 | 51,283 |
| 1 KiB POST echo, 16 clients | 21,051 | 30,171 | 84,747 |

The actor leads the equal-core small-response and echo cases in these samples;
one worker leads the 16 KiB case, and four worker cores have substantially higher
concurrent throughput. New-connection throughput is nearly equal between the
single-core configurations. Those measurements compared the implementations after both fixes landed.

Median sample p99 latency in milliseconds (new-connection latency includes TLS
and the HTTP response):

| Workload | One worker | Actor | Four workers |
|---|---:|---:|---:|
| Small, 1 keep-alive client | 0.092 | 0.064 | 0.085 |
| Small, 16 keep-alive clients | 1.576 | 0.579 | 0.443 |
| Small, 64 keep-alive clients | 28.137 | 22.583 | 19.484 |
| New connection, 16 clients | 5.313 | 5.394 | 4.324 |
| 16 KiB response, 16 clients | 1.817 | 1.441 | 0.575 |
| 1 KiB POST echo, 16 clients | 0.981 | 0.629 | 0.367 |

The 64-client p99 values are high for all configurations. The three p99 samples
range from 24.349–32.037 ms for one worker, 22.431–22.710 ms for the actor,
and 16.729–24.064 ms for four workers. Short loopback runs on a shared host do
not establish a service latency objective or sustained deployment capacity.
ApacheBench drives keep-alive workloads; four parallel curl processes drive new
connections, without certificate verification, as in the historical comparison.

## TLS handshake and idle memory

A separate Python probe made 1,000 new connections at concurrency 16 per sample,
three samples per configuration: 9,000 successful verified TLS handshakes and
validated HTTP responses. It used one shared client SSL context loaded with the
fixture CA. Every session negotiated TLS 1.3 with `TLS_AES_256_GCM_SHA384` and
reported no session reuse. Timing begins after TCP connect and ends when the
client's TLS handshake returns, before the HTTP request. It includes client
verification, scheduling and library overhead; it does not isolate server CPU
cost or prove that the server has consumed the client's Finished message.

| Measurement | One worker | Actor | Four workers |
|---|---:|---:|---:|
| Median sample handshake p50, ms | 1.782 | 3.630 | 1.383 |
| Median sample handshake p99, ms | 3.489 | 5.443 | 5.192 |
| Median incremental idle RSS, KiB/connection | 41.12 | 57.80 | 41.42 |

The actor fixture uses 16.68 KiB more incremental idle RSS than one worker,
including its private per-session configuration, for this ECDSA P-256 certificate
fixture. This comparison does not isolate configuration memory from other actor
overhead. Idle RSS is a process resident-memory difference
with connection capacity raised to 1,000, not an actor heap high-water mark or
a general heap-sizing recommendation. The [historical 45.86 KiB actor TLS figure](actor-http-qualification.md#recorded-comparison)
predates the ownership change. Different certificate chains, root sets,
record sizes and application state need their own measurement.

## TLS failures and recovery

A separate descriptive probe combined 32 stalled TLS request heads, four healthy
clients and 100 intentional handler traps per batch. Across four actor batches,
all 4,000 healthy requests and 400 post-batch recovery requests succeeded;
all 400 trap requests ended without a successful response. Healthy-request p99,
including TLS setup, ranged from 1.699 to 2.957 ms. After each batch RSS was
5,128 KiB and the descriptor count was six; before fault injection RSS was
5,124 KiB. Shutdown succeeded with exactly 4,501 completed requests (including
100 baseline requests and `/stop`), 400 trapped actors, zero rejected admissions
and zero lost messages. Abrupt client TLS closes also increment actor failure
counts; they do not mean those complete HTTP responses failed.

Both worker configurations completed their 100-request baselines, then exited
with status 1 on the first handler trap; neither served recovery requests.
This demonstrates the actor containment contract for these injected traps.
It is one fault run per configuration, with a fixed root TLS configuration,
not a configuration-rotation soak, an allocation-failure test, or a new platform
qualification. The actor server's production-readiness limits remain unchanged.

Replay from the recorded source revision with ApacheBench, curl, taskset and a
compiler built there. Extract the scripts from this artifact before switching
to that checkout, then pass its path and compiler to the replay script:

```sh
python3 - <<'PYREPLAY'
import json
from pathlib import Path
record = json.loads(Path("book/src/assets/actor-https-comparison.json").read_text())
Path("/tmp/actor-https-replay.py").write_text(record["reproduction_script"])
Path("/tmp/actor-https-validate.py").write_text(record["validation_script"])
PYREPLAY
TLS_CHECKOUT=/path/to/checkout-of-c397a845
python3 /tmp/actor-https-replay.py "$TLS_CHECKOUT" \
    "$TLS_CHECKOUT/target/debug/plenty" /tmp/actor-https-replayed
python3 /tmp/actor-https-validate.py /tmp/actor-https-replayed/results.json
```

Adapt CPU affinities to the host. Keep newly recorded results separate from the
published artifact; numerical RSS stability and negotiated-cipher assertions in
the validation script describe this fixture and platform, and may need adjustment
elsewhere.
