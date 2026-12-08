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

## Observing joined workers on Linux

A successful `pthread_join` can precede the joined task disappearing from Linux procfs. In one native pressure run the first post-drain observation saw an extra runnable task with flags `0x40004c` (`PF_EXITING` set). Four milliseconds later only the controller remained. The descriptor count was three in both observations (issue #1074).

The driver records the first resource snapshot. A descriptor mismatch, missing original task, or extra task without `PF_EXITING` fails immediately. After a successful drain, a task carrying that flag may take up to one second to disappear from procfs before the next stage can start. The report retains each observed exiting TID, state and flags, TIDs that vanished between directory listing and stat, and the maximum excess count already absent when listing began. The final count must equal the baseline. A standalone C control reproduces the observation immediately after joining its only worker.

```sh
cc -std=c11 -O2 -Wall -Wextra -Werror -pthread tests/fixtures/actor_http/proc_join.c -o /tmp/proc-join
taskset -c 0 /tmp/proc-join
```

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

The driver emits a JSON record per stage. When enabled, stderr progress records give elapsed time, verified client counts, cumulative latency quantiles, and current server and driver process resources. Expected actor traps appear on the server's stderr. Latencies cover individual healthy requests. Process CPU time also includes the fault and slow-reader work. The driver samples descriptors, threads and resident memory at saturation, then roughly every 100 ms during mixed traffic. It records the first, peak and last RSS sample for each five-second window. RSS includes runtime and allocator memory outside actor heaps. These rounds exercise actor-local memory limits, with no machine-wide OOM injection or kernel OOM kill. Longer deployment soaks and native AArch64 measurements remain open.
