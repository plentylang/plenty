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

## Reproduction

Run on Linux with Python 3.11 or newer, loopback networking, readable process and TCP tables in procfs, and the repository's TLS fixture certificates. Choose available physical CPU sets for the server and client. Run these commands from the repository root.

```sh
target/debug/plenty --no-cache --compile tests/fixtures/actor_http/resource_pressure.plenty -o /tmp/actor-pressure
taskset -c 8,10,12,14 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 0,2,4,6 --workers 4 --rounds 3 --seconds 15
taskset -c 8,10,12,14 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 0,2,4,6 --workers 1 --rounds 2 --seconds 15
taskset -c 8,10,12,14 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 0,2,4,6 --workers 4 --rounds 1 --seconds 120
```

The driver emits a JSON record per stage. Expected actor traps appear on the server's stderr. Latencies cover individual healthy requests. Process CPU time also includes the fault and slow-reader work. The driver samples descriptors, threads and resident memory at saturation, then roughly every 100 ms during mixed traffic. It records the first, peak and last RSS sample for each five-second window. RSS includes runtime and allocator memory outside actor heaps. These rounds exercise actor-local memory limits, with no machine-wide OOM injection or kernel OOM kill. Longer deployment soaks remain open.
