# Actor HTTP TLS comparison

Matched measurements for [`std.http.server`](http-server.md) and
[`std.actor.http.server`](actor-http-server.md). The
[actor qualification record](actor-http-qualification.md) retains the original
comparison and the platform limits.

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
[`respond_buffer`](actor-http-server.md#produce-a-fixed-length-body-in-the-queue).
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
