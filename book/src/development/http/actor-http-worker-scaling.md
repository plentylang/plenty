# Actor HTTP worker scaling

On this four-core server allocation, two pinned workers handled **49.2% more CPU-heavy requests per second than one**. Every two-worker trial finished sooner than every one-worker trial. The two workers consumed 1.82–1.83 seconds of CPU per second of elapsed time in each trial, showing simultaneous execution. Four workers reached 3,174 requests/s against 3,271 for the serial server.

Four workers handled the mixed workload at **13,484 requests/s**, 22.9% above serial. Its overall p99 fell from 4.86 to 3.84 ms. Fast responses alone took longer at the tail, rising from 0.41 to 0.61 ms, while the CPU-heavy responses' p99 fell from 6.28 to 4.98 ms. A service that cares about a particular request class needs its own latency measurement.

## Rates and latency

Each row summarizes four fresh servers using the [final raw samples](../../assets/actor-http-workers.jsonl). Rates show the median and minimum–maximum. Times show the median of per-trial elapsed time and per-trial response latencies. Each trial checked 4,096 timed responses, eight warmups and one shutdown request. All 32 servers counted exactly 4,105 requests with zero rejections and zero protocol errors. Every parallel server reported a graceful drain.

| Workload | Workers | Requests/s, median (range) | Wall s | p50 ms | p99 ms | Fast p99 ms |
|---|---|---:|---:|---:|---:|---:|
| cpu | serial | 3,271 (3,265–3,283) | 1.25 | 2.40 | 4.28 | — |
| cpu | 1 | 1,427 (1,422–1,430) | 2.87 | 5.48 | 7.49 | — |
| cpu | 2 | 2,130 (2,116–2,134) | 1.92 | 3.65 | 5.62 | — |
| cpu | 4 | 3,174 (3,129–3,183) | 1.29 | 2.42 | 4.47 | — |
| mixed | serial | 10,973 (10,848–10,993) | 0.37 | 0.24 | 4.86 | 0.41 |
| mixed | 1 | 5,155 (5,096–5,212) | 0.79 | 0.43 | 10.72 | 0.79 |
| mixed | 2 | 9,032 (9,017–9,056) | 0.45 | 0.26 | 5.71 | 0.48 |
| mixed | 4 | 13,484 (13,258–13,637) | 0.30 | 0.21 | 3.84 | 0.61 |

## CPU and memory

The server and load generator shared an AMD Ryzen 7 7840HS running x86-64 GNU/Linux 7.3.3. Affinity exposed 16 logical CPUs on eight physical cores. The server received CPUs 0, 2, 4 and 6, one logical CPU on each of four physical cores, for every configuration. The client received 8, 10, 12 and 14 on four different physical cores. All visible cgroup v2 ancestors allowed unlimited CPU time. The machine’s one-minute load average declined from roughly 22 to 13 across the measured trials after an unrelated workload ended.

CPU columns are median CPU seconds per second of elapsed time. The server total includes its controller. Worker CPU sums the stage threads and excludes the controller. Even the busiest client trial used less than 0.22 of one core. The last columns give the highest process resident and virtual memory reported across the four trials.

| Workload | Workers | Server CPU/wall | Worker CPU/wall | Client CPU/wall | Peak RSS MiB | Peak VA GiB |
|---|---|---:|---:|---:|---:|---:|
| cpu | serial | 0.98 | — | 0.08 | 4.6 | 64.02 |
| cpu | 1 | 1.48 | 0.99 | 0.04 | 5.3 | 64.14 |
| cpu | 2 | 2.43 | 1.83 | 0.05 | 5.4 | 64.21 |
| cpu | 4 | 3.40 | 2.90 | 0.07 | 6.0 | 64.35 |
| mixed | serial | 0.96 | — | 0.19 | 4.8 | 64.02 |
| mixed | 1 | 1.44 | 0.97 | 0.11 | 5.4 | 64.14 |
| mixed | 2 | 2.32 | 1.74 | 0.15 | 5.6 | 64.21 |
| mixed | 4 | 3.18 | 2.65 | 0.21 | 6.0 | 64.35 |

With all clients connected, the serial, one-, two- and four-worker configurations used 1, 2, 3 and 5 threads and 23, 24, 27 and 33 file descriptors respectively. The 64 GiB virtual reservation contributes to the address-space high-water mark. Resident memory stayed below 6.1 MiB in these short runs. Slow peers, sustained memory pressure, TLS and streaming handlers require separate measurements.

An [initial sweep](../../assets/actor-http-workers-initial.jsonl) used the same requests, limits and host but an earlier build of the public API. The four-worker mixed rates varied from 7,678 to 13,386 requests/s, and the serial CPU-heavy rates from 2,138 to 3,203. Concurrent host activity rose during the slowest trials. Those samples are available separately to show the sensitivity to host load.

## Workloads

Eight persistent loopback connections each keep one HTTP/1.1 request in flight. The CPU-heavy handler runs the same 100,000 dependent integer mixing steps as the [private-stage experiment](actor-http-qualification.md#one-and-two-pinned-actor-workers). The client verifies HTTP 200 and the complete response body on every request. In the mixed case each connection sends seven fast requests for each CPU-heavy request. Starting the sequence at a different offset on each connection distributes slow requests throughout the run.

Each trial uses a new server and one warmup request per connection. Timing starts with the connections open. Each latency includes sending a request, waiting for the server and reading and verifying its complete response. Connecting, warmup and graceful shutdown are outside the timed interval. The single Python asyncio client uses closed-loop load. It submits a connection's next request only when its previous response has arrived.

All modes use one listener, 16 connection slots for the entire server, a 1 MiB admission heap, a 4 MiB limit per child and a 1,024-checkpoint budget. Eight connected clients and one acceptor occupy nine actor slots during the workload. Keep-alive permits 10,000 requests per connection. The serial case uses `serve`. The pinned configurations use `serve_parallel` with an explicit worker count. Each uses the same optimized executable and application handler.

## Controller pause notification at the default budget

Issue #1069 isolated the controller's pause notification from the mutex protecting worker queues. The controller now sleeps on a flag changed only at epoch boundaries. The [pause protocol](https://github.com/plentylang/completed-proposals/blob/main/multicore-actors/evidence.md#pausing-and-resuming-pinned-roots) still collects every worker's acknowledgement. Actor placement and the 1,024-checkpoint budget were identical in both builds.

The [paired trials and counters](../../assets/actor-http-pause-comparison.json) use the same host, affinity, workload and capacities as the comparison above. The baseline was commit `2ba5f7869`. Each of four repetitions shuffled the workload and worker count, then ran both optimized builds in random order for each pair. The table gives median throughput and, for mixed requests, the median of each trial's fast-response p99. All 262,144 timed responses and all 64 shutdown reports passed. The serial control also varied between builds.

| Workers | CPU-heavy req/s before → after | Mixed req/s before → after | Mixed fast p99 ms before → after |
|---|---:|---:|---:|
| Serial | 3,361 → 3,574 | 11,182 → 11,614 | 0.43 → 0.41 |
| 1 | 1,424 → 1,857 | 5,237 → 6,857 | 0.80 → 0.60 |
| 2 | 2,134 → 3,257 | 8,866 → 11,560 | 0.49 → 0.51 |
| 4 | 3,151 → 4,047 | 13,720 → 18,240 | 0.54 → 0.28 |

Separate instrumented CPU runs counted entries to `plenty_mutex_wait` on the controller and yield returns from `plenty_actor_turn_with_operations`. One worker's controller wait calls fell from 515,813 to 264; four workers' fell from 283,504 to 121. Every configuration still yielded 402,192 times for 4,104 CPU requests including warmup. These counts include userspace condition rechecks. They do not measure time asleep in the kernel.

At this revision four workers still shared the child transfer table. In a separate four-worker run, 206,626 of 316,597 entries to the mutex slow path came from `PinnedWorker.dispatch`, which takes and returns a child on each turn. The one-worker run had ten slow-path entries in total. User-space CPU samples at four workers also found 25% in the checkpoint function and 10% in context switching. The [home-residency comparison](actor-http-home-residency.md) measures the subsequent fix for issue #1071. The counts identify a source of contention; they do not assign a fraction of elapsed time to that lock.

## Reproduction on GNU/Linux

The final production compiler and standard library were built from commit `6fd8476d2` (local PR #1619). Use a checkout containing that public API and the benchmark sources.

Build the compiler and run from the repository root with cgroup v2, procfs, taskset, Python 3 and loopback access. Select disjoint physical cores for server and client. Each scheduler configuration receives the entire server CPU set. Save the output to reproduce the summary table.

```sh
cargo build --locked --bin plenty
target/debug/plenty --compile examples/actor_http_workers.plenty -o /tmp/actor-http-workers
python3 -B examples/actor_http_workers.py /tmp/actor-http-workers \
  --server-cpus 0,2,4,6 --client-cpus 8,10,12,14 --requests 4096 --repeats 4 > /tmp/actor-http-worker-samples.jsonl
python3 -B examples/actor_http_workers.py --summarize /tmp/actor-http-worker-samples.jsonl
```

The compiler used its default Cargo features. Plenty optimizes the application by default and embeds its optimized native runtime. The runner rotates which scheduler runs first on each repetition and alternates workload order. Each JSON line records a trial's HTTP counters, latency distribution per path, elapsed time, process CPU, individual worker CPU times, client CPU and memory. Linux supplies the server's resident and virtual high-water marks up to the end of the measured requests. The descriptor count is sampled with all eight warmed connections open. Client CPU divided by elapsed time measures how much of one core the single event loop used.

The shared report fields count HTTP requests, admission rejections and protocol errors. Pinned workers also report whether drain completed. The public parallel report has no counters for individual mailbox refusals or selector wakeups.
