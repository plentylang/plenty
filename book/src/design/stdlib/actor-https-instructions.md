# Actor HTTPS instruction attribution

A single warmed HTTPS GET on x86-64 took **45,144 userspace instructions in the actor server and 17,855 in Axum** under Callgrind. The client verified the same 13-byte response each time. This trace isolates one request at a time on one connection. The [native throughput comparison](actor-http-tls-comparison.md#storage-for-actor-callback-contexts) keeps 64 connections active and amortizes polling across ready actors.

| Operation | Calls per GET | Instructions per GET | Accounting |
|---|---:|---:|---|
| Plenty HTTP decoder step | 1 | 8,913 | Including callees |
| ↳ Parse request line and headers | 1 | 5,214 | Part of decoder step |
| ↳ Apply framing, resolve request target and produce head event | 1 | 3,076 | Part of decoder step |
| Hyper HTTP/1 server transaction parse | 1 | 1,413 | Including callees |
| Plenty generic payload-copy entry | 20.1 | 2,995 | Including callees |
| Plenty actor checkpoint | — | 2,311 | Function alone |
| Plenty native-call guard entry and exit | — | 1,527 | Both functions alone |
| Plenty HTTP byte-set search | 4 | 1,063 | Function alone |
| Plenty text-view dispatcher | 19 | 1,125 | Function alone |

The parser rows cover different responsibilities. Plenty's decoder also resolves the authority, checks framing limits and constructs the owned request-head event. Target resolution accounts for 1,829 instructions within its 3,076-instruction head-event path. Four HTTP token and value scans build byte lookup tables for fixed sets. These measurements identify work to examine while preserving validation and the decoder's error ordering.

The generic payload-copy entry ran five times inside the callback, four inside the pinned root turn, three during directory event delivery, three in the HTTP connection dispatch specialization, two when popping the reservation inbox, twice in the turn adapter and once in the HTTP decoder. Occasional worker bookkeeping accounts for the fractional call. A move of the active payload can occur at several internal handoffs even when the actor receives a single external event.

The counts come from Callgrind 3.28.0 on actor revision `27ebad3fa` and the Axum reference in the matched benchmark. Each server used one worker. After the TLS handshake and a successful GET, the driver enabled instrumentation, warmed one more GET, zeroed the counters, issued 32 verified GETs with `Host: localhost`, dumped counters and disabled instrumentation before shutdown. Callgrind rejected the actor runtime's initial 64 GiB reservation in one mapping. For this trace, a preload library reserved the same contiguous range in 1 GiB pieces, with the original protection and mapping flags. Native throughput measurements use the ordinary reservation.

The compressed profiles retain caller edges and instruction counts. Decompress one with `gzip -dc` and run `callgrind_annotate --tree=both --threshold=100 --auto=no PROFILE`, or open it with KCachegrind. Divide instruction counts by 32 for per-request costs. Inclusive rows overlap with their callees. Callgrind counts userspace instructions and excludes time spent in the kernel. [Actor profile](../../assets/actor-https-callgrind-actor.gz) · [Axum profile](../../assets/actor-https-callgrind-axum.gz)
