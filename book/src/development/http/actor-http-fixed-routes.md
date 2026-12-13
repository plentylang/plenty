# Fixed-route HTTPS scaling

The [mixed TLS pressure test](actor-http-resource-pressure.md#verified-tls-with-a-blocked-upstream)
checks recovery with a fixed number of clients. Faster routes can contribute
more or fewer requests as worker count changes. This Linux diagnostic gives
each client an exact quota and measures the time to finish all of them.

## Workload and accounting

Each mixed row completes 48,000 fast responses, 24,000 checked 100,000-step
CPU responses and 5,000 verified numeric HTTP fetches. All incoming
requests use verified HTTPS. Four independent Python processes drive
persistent connections. The controller runs the plain HTTP loopback origin
on the client CPU mask. The single fetch connection admits one upstream
request at a time to the one-worker blocking pool.

With eight or sixteen mixed connections, each connection cycles through
fast, CPU, fast. A separate control retains the original assignment of
four CPU-only connections and one fast-only connection, alongside the fetch
connection. Another control uses sixteen mixed connections and omits the
5,000 upstream fetches. Compare worker counts within a workload.

Before the start signal, every connection performs a TLS handshake and asks
its actor for the Linux thread ID via a fixture-only call to glibc
`gettid()`. The controller reads all server threads' `/proc/PID/task/TID/schedstat`
before releasing the clients and after their final replies. Clients hold
connections open until that second snapshot. Thread IDs associate placement
and request completion times with a specific worker. Timings exclude TLS
handshakes, probe requests, connection close and stage shutdown. Every row
checks the response payloads, stage and origin counts, zero actor memory
counters and return to the baseline descriptor and thread counts.

Linux reports time executing and time runnable on the kernel run queue.
Subtracting both from wall time estimates time off the run queue. This
residual includes socket and synchronization waits and time after a home's
last connection has finished. The snapshot and client barrier boundaries
introduce a small timing error. The counters cover an actor worker's entire
thread, including runtime and kernel work. They do not sample call stacks.

## x86-64 results

On a Ryzen 7 7840HS running Linux 7.3.8, the server used one logical CPU
per physical core from 0, 2, 4 and 6. The four client processes and the
origin shared cores 8, 10, 12 and 14. The optimizing Plenty 0.9.13 compiler
built one binary for all rows. The [raw observations](../../assets/actor-fixed-routes.jsonl)
include the executable hash, affinity masks, scheduling counters per TID,
home and completion time per connection, resource counts and host load.

Each cell is the median of three fresh servers. The speedup divides the
one-worker median by the four-worker median within the same row.

| Layout | 1 worker (s) | 2 workers (s) | 4 workers (s) | Four-worker speedup |
| --- | ---: | ---: | ---: | ---: |
| Dedicated routes (6 connections) | 15.084 | 7.979 | 5.380 | 2.80× |
| 8 mixed + 1 fetch | 15.736 | 7.799 | 4.404 | 3.57× |
| 16 mixed + 1 fetch | 17.211 | 8.297 | 4.342 | 3.96× |
| 16 mixed, upstream omitted | 15.749 | 7.758 | 4.025 | 3.91× |

With the dedicated routes, one worker owned both the fast connection and a
CPU connection in every four-worker trial. It executed for 4.95–5.02 CPU
seconds and served the final reply each time. The three other workers
finished their assigned connections by 3.61 seconds in every trial. The
upstream fetches finished by 2.08 seconds. In the median-elapsed trial,
the workers accumulated 6.68 worker-seconds between their respective last
replies and the end of the batch. Waiting runnable for CPU accounted for
less than one worker-second across all four threads in that trial.
The concentration of work on a few persistent connections explains why
adding workers could leave substantial capacity idle during the drain.

With sixteen mixed connections and one fetch connection, the identical
77,000 requests took a median 17.211, 8.297 and 4.342 seconds on one, two
and four workers, respectively. Four workers achieved 3.96×. The
four-worker trials ranged from 4.309 to 4.607 seconds. The medians for the
whole server process were 0.97, 1.88 and 3.47 CPU seconds per wall second.
Elapsed speedup and average core utilization measure different things.
For example, the actor worker threads used a median 16.21 CPU seconds in
the one-worker rows and 14.63 CPU seconds in the four-worker rows.

The median-elapsed four-worker trial gives one example of when capacity
became idle. Columns in seconds are measured over the same 4.342-second
interval. Worker labels follow ascending kernel thread ID.

| Worker | Mixed lanes | Fetch lane | Executing | Runnable, waiting for CPU | Off run queue | Last reply at |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| 1 | 3 | yes | 3.16 | 0.49 | 0.69 | 3.77 |
| 2 | 5 | | 4.15 | 0.05 | 0.15 | 4.34 |
| 3 | 4 | | 3.33 | 0.03 | 0.98 | 3.48 |
| 4 | 4 | | 4.00 | 0.03 | 0.31 | 4.16 |

Worker 2 carried the largest CPU/fast quota and served the final reply.
Worker 3 had already finished all its requests 0.86 seconds earlier. The
fetch lane finished at 2.56 seconds, well before the last mixed response.
Across the four homes, 1.62 worker-seconds elapsed after their respective
last replies. Those intervals account for much of the unused capacity at
the end of this finite batch. Equal lane counts alone also leave variation:
workers 3 and 4 both carried four mixed connections.

Increasing the mixed lane count from eight to sixteen changed four-worker
elapsed time by about 1.4%. Much of the higher speedup ratio comes from a
slower one-worker baseline at sixteen lanes. Removing the fetch lane still
left a tail: in all three no-fetch trials every worker had four identical
mixed lanes, yet one worker consumed 3.88–3.92 CPU seconds and the others
consumed 3.28–3.31 each. The scheduling counters locate this difference
in execution time. They cannot identify the instructions responsible.

### Where the extra execution time went

A separate [user-mode CPU profile](../../assets/actor-fixed-routes-profile.json)
doubled the no-fetch quota to 48,000 CPU and 96,000 fast requests. All four
workers had four identical connections. The slowest worker ran for 7.89 CPU
seconds versus 6.65–6.73 for the others. Summed instruction sample periods
estimated 62.55 billion retired instructions on that worker versus
55.03–55.17 billion on each peer. The extra time included additional
instructions executed on that thread.

In this build, the HTTP acceptor counted completions and returned credit
to connection actors. In this profile only the slowest worker had samples
in the HTTP actor context's counter increment. The three symbols with the
largest excess sampled instructions versus the mean of the other workers
were record slot traversal, payload byte access and payload relocation.
Together they accounted for about 3.32 billion of the 7.45 billion
instruction difference. The checkpoint routine was busy on all four
workers and differed by only 0.14 billion between this worker and the peer
mean. These are sampled leaf symbols across the server lifetime. The shared
value-handling routines have multiple callers, so this profile cannot assign
the entire difference to completion handling.

### Isolating completion accounting

A controlled x86-64 experiment separated the counter increment from the
two actor messages used to publish it. Sixteen verified HTTPS connections
each sent 3,000 CPU and 6,000 fast requests. All runs placed four connections
on each of four workers. All 144,000 replies passed payload validation, and
every server reported 144,017 requests including the sixteen placement probes
and shutdown. The driver also checked graceful drain, actor memory and file
descriptor and thread counts.

All three binaries came from the same optimized Plenty 0.9.14 build settings.
The baseline server at `e2d09cacb` incremented the stage counter in the acceptor. One diagnostic
build moved the increment into the connection's credit handler, preserving
the entire message exchange. Another incremented the same counter on the
connection at the response flush boundary and continued immediately. That
removed the completion offer, return credit and associated actor turns.
Each timing is a median of three fresh servers in rotated order. The gap is
the busiest worker's CPU time minus the mean of the other three, computed
within each run before taking its median.

| Completion mechanism | Wall seconds | Four workers' total CPU seconds | Busiest worker's excess CPU seconds |
| --- | ---: | ---: | ---: |
| Stock acceptor count and credit | 8.283 | 28.154 | 1.228 |
| Connection count, credit retained | 8.143 | 27.784 | 1.199 |
| Connection count at flush, credit removed | 5.809 | 22.301 | 0.016 |

Moving the increment alone left nearly all of the imbalance. Removing the
round trip reduced elapsed time by 30% and total worker CPU time by 21%.
The savings extend to the connections' workers as well as the acceptor's.
Each measured batch in the stock protocol requires 144,000 successful
completion offers and 144,000 successful return credits, before any retries.

Separate instruction profiles of the same workload give the following
estimated billions of retired user instructions across the four actor threads.
The profiles include process startup and shutdown on those threads. The three
aggregate columns are disjoint sampled leaf symbols.

| Completion mechanism | All instructions | Record slot traversal | Payload size | Payload relocation | Checkpoint |
| --- | ---: | ---: | ---: | ---: | ---: |
| Stock | 228.07 | 33.75 | 7.17 | 17.42 | 89.67 |
| Connection count, credit retained | 228.87 | 34.70 | 8.34 | 17.23 | 89.12 |
| Connection count at flush, credit removed | 176.53 | 13.68 | 3.50 | 6.55 | 90.54 |

The three aggregate routines account for about 34.6 billion of the
51.5 billion fewer instructions between stock and direct counting. Payload
size here measures instructions computing a size, not bytes transferred.

A separate pair of profiles rebuilt the Rust runtime with frame pointers.
For samples in those same three routines, the nearest Plenty caller was
usually the code that passes actor state into and out of a turn:

| Nearest Plenty caller | Stock (billion instructions) | Direct (billion instructions) |
| --- | ---: | ---: |
| `PinnedRoot.turn` | 33.78 | 13.04 |
| `run_turn` | 15.30 | 5.44 |
| All other callers combined | 6.45 | 3.68 |

These two callers explain 30.6 billion of the 33.4 billion instruction
reduction in the three routines in the frame-pointer comparison (92%).
In the stock binary, a hot call site in each function passes the type
descriptor for `Option[std.actor.http.server.Node[…]]` to the inline payload
copy helper. This is the actor state that goes into a turn and comes back
in its result. Moving its inline records requires field traversal and
repairing internal addresses. The type descriptor reserves 1,952 bytes
for inline payload storage; active variant sizes can differ. The nearest
caller was ordinary mailbox delivery for just 0.31 billion stock instructions
in these three routines. That figure covers only these sampled leaves.
It excludes other costs of delivery, scheduling and synchronization.

The server now publishes from the connection before decoder reuse or retirement.
The [report contract](../../design/stdlib/actor-http-server.md#errors-reports-and-shutdown) defines
the cutoff when drain expires. These timings describe the three experimental
builds based on `e2d09cacb`. The [run data and instruction profiles](../../assets/actor-http-completion.json)
include thread placement, per-worker CPU time and binary hashes.

### Resident actor state

The pinned scheduler used to move the node into the callback and return it
alongside the handler result. The callback now borrows the node in its
activation and returns only the outcome. Message copying and the handler's
work remain part of the measurement.

One x86-64 actor sent itself 100,000 integer messages. Each handler checked
and incremented the last word of an inline array. Each cell is a median
of three process runs pinned to one CPU. Elapsed time was measured separately
from user-mode performance counters.

| Inline words | Stock seconds | Resident seconds | Stock billion instructions | Resident billion instructions |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 0.450 | 0.323 | 3.23 | 1.58 |
| 32 | 0.701 | 0.325 | 7.56 | 1.58 |
| 256 | 2.264 | 0.321 | 38.83 | 1.58 |

The generated 256-word turn adapter's stack reservation fell from 2,336
bytes to 80. The old adapter called the inline payload relocation helper
(`plenty_op_117`) to return the node. The new adapter returns just the
handler result. Both generated handlers still update the word at a fixed
offset, as does a C pointer to the same array.

The HTTPS comparison used the parent revision `661c0511c` and the resident
implementation on an AMD Ryzen 7 7840HS. Each row represents three fresh
servers per binary with the same 16 verified TLS connections, 48,000 CPU
requests and 96,000 fast requests. The driver validated all bodies, counted
144,017 requests including placement probes and shutdown, and checked that
the actor heaps, descriptors and threads drained. Four separate physical
cores supplied the clients. Utilization is the sum of the actor workers'
CPU seconds divided by elapsed time and worker count.

| Workers | Stock seconds | Resident seconds | Stock requests/s | Resident requests/s | Resident worker CPU utilization |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 24.176 | 23.221 | 5,956 | 6,201 | 97.3% |
| 2 | 10.739 | 10.199 | 13,409 | 14,119 | 96.2% |
| 4 | 5.423 | 5.196 | 26,556 | 27,714 | 96.1% |

Four workers completed the batch 4.2% sooner and consumed 19.92 worker
CPU seconds, down from 20.84. Throughput on four workers was 4.47 times
the one-worker throughput in the resident build and 4.46 times in the
stock build. The experiment measures application throughput with all
server threads sharing the selected CPU set. These ratios apply to this
machine and workload. The [individual runs](../../assets/actor-resident-state.json)
include both binaries' worker scheduling times, placements and kernel counters.

### Resident actor state on native AArch64

A four-core Neoverse-N2 GNU/Linux runner repeated the 144,000-request
HTTPS workload with 16 verified TLS connections. Server threads shared
CPU 0 or CPUs 0–1. Four client processes shared CPUs 2–3 in both cases.
Three rounds alternated the stock and resident builds at each worker count.
Each fresh server passed response, completion and resource-drain checks.

| Workers | Stock seconds | Resident seconds | Stock requests/s | Resident requests/s | Stock / resident worker CPU seconds |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 29.929 | 26.501 | 4,811 | 5,434 | 29.89 / 26.47 |
| 2 | 14.254 | 12.599 | 10,102 | 11,429 | 28.09 / 25.00 |

Resident state reduced median elapsed time by 11.5% at one worker and
11.6% at two. All six within-round pairs favored resident state. The
runner had four physical cores, so these measurements cover up to two
server workers with dedicated client capacity. The [12 ARM observations
and runner topology](../../assets/actor-resident-arm.json) identify the
exact workflow and both source revisions. To reproduce, build the release
compiler and the optimized fixture separately at each revision. Use the
fixed-route driver with `cpu_plan(siblings, 2)`, 48,000 CPU requests,
zero fetches and one or two workers.

### Checkpoint cost in the CPU route

On the same resident x86-64 binary, the fixed-route driver sent 48,000 CPU
requests and 96,000 fast requests over 16 persistent TLS connections. Each
CPU response verifies a checksum after 100,000 dependent updates. This puts
4.8 billion checksum loop iterations into each batch.

| Pinned workers | Worker user cycles in `plenty_actor_checkpoint` | Of checkpoint cycles, returning to the checksum backedge |
| ---: | ---: | ---: |
| 1 | 42.7% | 95.9% |
| 4 | 49.8% | 98.4% |

One fresh run per worker count sampled user cycles at 199 Hz. The counts
cover the reported home TIDs over their full lifetimes, including warmup
and shutdown. Elapsed and worker CPU times in the timing runs cover the
request batch between the client barriers. Each sample contributes its
recorded period. On both runs more than 99% of
checkpoint cycles landed in the instructions from entry through the first
return. That path reads the current activation from thread-local storage,
checks and updates its remaining budget and returns on the usual case. The
samples give little support to shared scheduler contention as the cause of
this particular cost.

The disassembly identifies the immediate caller precisely. At the loop head,
`call plenty_actor_checkpoint` returns to `0x2b94de`, immediately before
the shift, XOR and wrapping multiply. For samples in the checkpoint, the
saved x86-64 stack holds the return address at the stack pointer on entry
and after the register pop, or eight bytes above it after the push. Matching
that address avoids dependence on unwinding the generated actor stack.
These addresses apply to the binary with SHA-256
`2686c042a2095942dc4dc3747bb69521b5d5a299ad87fc873241b5cfbb607c65`.

A diagnostic build grouped eight successive checksum updates within each
of 12,500 iterations. Disassembly confirmed one checkpoint call for the
eight multiplies. The original handler and the variant performed identical
checksum work and returned identical bodies. The driver verified request
accounting and resource drain on every run.

| Workers | Original loop, seconds | Eight updates per iteration, seconds | Throughput ratio |
| ---: | ---: | ---: | ---: |
| 1 | 25.973 | 11.527 | 2.25× |
| 4 | 5.176 | 2.777 | 1.86× |

These are medians of three fresh servers per configuration in alternating
order. Shared-host load varied, including script tests during part of the
run. All three paired rounds favored the grouped variant at both counts.
Grouping also reduces loop branches and opportunities to yield. These times
measure the combined effect. A runtime optimization must preserve the
checkpoint budget and peer progress. The [individual measurements and caller
periods](../../assets/actor-checkpoint-profile.json) retain the sample totals,
server hashes and per-run worker and client CPU times.

### Inline checkpoint charging

The compiler now fetches a pointer to the running activation's budget when a
function contains an eligible short loop. On x86-64 the checksum loop tests
that pointer, loads the 64-bit count, compares it with one, and decrements
and stores it while budget remains. Only exhaustion takes the runtime call.
The checksum and the loop backedge still run once per iteration.

The C control implements the same null and budget checks before a checksum
update. GCC at `-O2` places the null test outside its active-actor loop.
Both builds emit a load, a comparison and conditional branch, a decrement
and a store for the active charge. Plenty also tests for the inactive case
inside the loop. The original Plenty build called the runtime each iteration
and looked up the activation in thread-local storage there.

On the normal active path with budget left, x86-64 executes 15 charge
instructions in the original loop (including the call and return) and seven
in the inline loop. In the fixed-work kernel, 32 actors each completed eight
million checksum updates on one worker at a budget of 1,024. Across three
alternating pairs, median retired user instructions fell from 7.07 to 5.02
billion. The difference is close to eight instructions per iteration.
Median user cycles fell from 4.50 to 2.90 billion. These counters include
the whole process, including actual yields and scheduler work.

A charge-count regression measures the smallest stage budget that lets the
first turn finish a counting loop. Extending the same loop from eight to
32 iterations costs exactly 24 extra charges. The wide-budget, single-charge
and resumed-turn cases run in optimized and fast-compile modes.

The x86-64 fixed-route HTTPS comparison used 16 TLS lanes, 48,000 CPU
requests and 96,000 fast requests per run. Server and client ran on
separate physical cores. The table gives medians across five pairs with
alternating build order. Worker CPU sums the connection-home threads.

| Workers | Stock elapsed | Inline elapsed | Stock worker CPU | Inline worker CPU |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 23.85 s | 21.24 s | 23.14 s | 20.59 s |
| 4 | 6.21 s | 5.18 s | 23.39 s | 19.58 s |

Inline charging finished sooner in all five one-worker pairs and four of
the five four-worker pairs. In the first four-worker pair, under heavy host
load, elapsed time increased from 17.54 to 22.39 seconds even though worker
CPU fell. The [individual measurements](../../assets/actor-inline-checkpoint.json)
include thread timings and host pressure. Native AArch64 performance remains
unmeasured for this change.

Six other TLS clients ran concurrently for 30 seconds per build: one fast
route, four CPU routes and one numeric fetch with injected upstream faults.
Each client sent its next request after the last reply. All clients made
progress, stayed within the driver's latency limits and drained. Across
three pairs, the median fast-route p99 increased from 0.32 to 0.57 ms on
one worker and from 0.40 to 0.43 ms on four. CPU-route p99 changed from
7.60 to 9.44 ms and from 1.28 to 1.02 ms, respectively. Fixed-work speedups
therefore do not imply lower latency under saturated mixed traffic.

To separate peer latency from changes in the saturated route mix, six
clients each scheduled 1,800 requests over 15 seconds on one worker.
Each run served exactly 10,800 requests plus the fault and shutdown
controls. Latency runs from send to reply and excludes client pacing time.
The table shows medians of three p99 observations per build and server
placement. Client cores stayed fixed.

| Server CPU | Fast p99, stock → inline | CPU-route p99, stock → inline | Fetch p99, stock → inline |
| ---: | ---: | ---: | ---: |
| 0 | 0.67 → 3.21 ms | 2.56 → 6.16 ms | 2.42 → 7.60 ms |
| 4 | 5.24 → 3.80 ms | 9.70 → 6.95 ms | 10.75 → 8.65 ms |

The second placement and reversed trial order gave the opposite sign for
the median differences. On CPU 4, summed server-thread run-queue delay
ranged from 1.93 to 5.37 seconds during a 15-second trial. This shared
host demonstrates peer progress within the tested limits. It leaves the
effect on deployment tail latency uncertain.

## Reproduction

Use an x86-64 GNU/Linux host with separate physical cores for the server and
load generator, Python 3.11 or newer, and readable per-thread scheduling
statistics. The driver caps each row at 120 seconds. Run from the repository root.

```sh
target/debug/plenty --no-cache --compile tests/fixtures/actor_http/mixed_blocking.plenty -o /tmp/fixed-routes
driver=tests/fixtures/actor_http/fixed_routes.py
python3 -B "$driver" /tmp/fixed-routes --workers 1 2 4 4 2 1 2 4 1
python3 -B "$driver" /tmp/fixed-routes --workers 4 2 1 1 2 4 2 4 1 --lanes 8
python3 -B "$driver" /tmp/fixed-routes --workers 1 2 4 4 2 1 2 4 1 --fetches 0
python3 -B "$driver" /tmp/fixed-routes --workers 4 2 1 1 2 4 2 4 1 --dedicated --lanes 4
```

To repeat the supplementary profile, build the same optimized source with
`--no-strip` and record user-mode cycles and instructions on the driver and
its children. Match samples to the actor home TIDs in the JSON output.

```sh
target/debug/plenty --no-cache --no-strip --compile tests/fixtures/actor_http/mixed_blocking.plenty -o /tmp/profile-server
perf record -F 499 -e cycles:u -e instructions:u -o /tmp/routes.data -- python3 -B "$driver" /tmp/profile-server --workers 4 --cpu-requests 48000 --fetches 0
perf script -i /tmp/routes.data --comms profile-server -F tid,event,period,ip,sym
```
