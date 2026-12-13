# Actor HTTPS instruction attribution

## Six-header requests

The six-field GET uses a lowercase host, user agent, accept, encoding,
connection and request ID. With 64 warm connections on x86-64 GNU/Linux,
the [burst procedure](#warm-connections-after-local-readiness-delivery)
gave these Callgrind costs per GET. The baseline is `992922d67`. A repeat
can vary with actor scheduling. Inclusive rows overlap.

| Work | Baseline | Compiled byte tables and byte iteration |
|---|---:|---:|
| Server | 59,045 | 50,665 |
| HTTP decoder, inclusive | 26,257 | 21,795 |
| Six field parses, inclusive | 12,778 | 8,362 |
| Thirteen validation runs, inclusive | 6,361 | 1,899 |
| Connection token search, inclusive | 5,530 | 1,797 |
| Checkpoint calls | 342 | 207 |

Axum took 20,517 instructions. The single-field GET already recognized
`Host:` directly and had little change (30,226 to 30,183). The compiler
now builds [literal byte tables](../../design/stdlib/bytes.md) once. All lengths use the same
native validation loop. Connection matching reads borrowed UTF-8 bytes,
folds only ASCII letters and rejects a non-ASCII element without losing a
later match. A close token still takes precedence.

With the owned decoder, the six fields required 13 text conversions
including the request target (4,145 inclusive instructions), six list
appends (5,179) and two collection destructions (3,115 across the request).

## Scoped request heads

The [scoped actor handler](../../design/stdlib/actor-http-server.md#scoped-handlers) reads
the route without materializing unused headers. The decoder validates
every field, records the request line and Host offsets and computes
framing, persistence and expectation flags in the same pass. A borrowed
cursor finds other fields on demand. A full table would store offsets even
for fields that the handler never reads. Keeping the original head bytes
also avoids lending out the decoder's reusable line buffer.

In a fresh x86-64 GNU/Linux Callgrind run starting at `0353f4f80`, the
six-field GET fell from 48,690 to 35,659 instructions. The first dump
covered 256 verified requests. Only the request target and Host value
needed byte-to-text conversion. The six list appends and both collection
destructions disappeared. Returning the large head in a nested result
introduced extra payload copies in an early version. The
[decoder](../../design/stdlib/http-decoder.md#compact-heads) writes the optional head into
the caller's output slot instead.

The allocation-failure test feeds six fields with `Host: localhost`.
The first successful allocation budget fell from 13 to 3. Every lower
budget produced an allocation error, cleared the output and poisoned the
decoder. Borrowed field iteration required no allocations.

### Decoder measurements

The `experiments/kernels/http-fields/heads.plenty` probe checks routing,
persistence and expectation on a pinned actor without TLS or sockets.
Times are median nanoseconds per request over ten alternating rounds on
one x86-64 CPU. The baseline uses the owned loop alone at `0353f4f80`.
Both current modes share the probe binary and select the loop at run time.

| Head | Feed size | Baseline ns | Owned ns | Compact ns | Extra live bytes, owned → compact | After reset, both |
|---|---:|---:|---:|---:|---:|---:|
| Host | 4,096 | 819 | 948 | 961 | 576 → 192 | 0 |
| Six fields | 4,096 | 2,043 | 2,265 | 1,500 | 1,408 → 384 | 0 |
| Six fields | 7 | 4,079 | 4,379 | 3,621 | 1,984 → 960 | 576 |
| 8,044 bytes | 4,096 | 18,227 | 6,579 | 6,873 | 33,344 → 32,896 | 24,576 |
| 8,044 bytes | 127 | 20,446 | 9,614 | 9,731 | 41,536 → 41,088 | 32,768 |

The heap readings exclude the input and fresh decoder. They measure
live allocator charges at delivery and after reset. The original loop
checked every byte of a fragmented line for LF and updated the started
flag repeatedly. Both paths now search a bounded span and stop checking
for nonblank input once the request starts. That accounts for most of
the long-head gain. Both retain line and section capacity. A single
Host field already had a fast path and the extra wire copy can outweigh
the time saved on list operations. Repeated field iteration also repeats
the delimiter search.

### Native HTTPS

Each counter sample covered 57,600 verified GETs on 64 warm connections
to a single worker. These are medians of four samples per server, using
`perf stat` in user mode. The owned column runs the original handler on
the updated library. The scoped column uses the updated benchmark.

| Per GET | Baseline | Owned | Scoped | Axum |
|---|---:|---:|---:|---:|
| Six fields, instructions | 48,141 | 48,960 | 34,760 | 19,768 |
| Six fields, cycles | 22,824 | 22,398 | 19,129 | 10,857 |
| Host, instructions | 28,285 | 28,796 | 27,677 | 16,282 |
| Host, cycles | 15,737 | 16,334 | 16,714 | 9,649 |

Separate throughput runs used 51,200 verified requests per server per
round, rotating server order and swapping CPU sets. For six fields,
the scoped handler won all ten rounds. Median requests per second rose
from 81,669 to 86,618, against 111,674 in Axum. With just Host, the
scoped handler won one of eight rounds. The median fell from 94,649 to
92,259, against 116,695 in Axum. The small instruction saving on that
route came with more cycles. This is a tradeoff for handlers that read
few fields from larger heads. These trials do not measure mixed-load
tail latency or the cost of consuming every field.

## Warm connections after local readiness delivery

A small GET took **29,689 user instructions in Plenty and 16,282 in Axum**
with native performance counters on x86-64 GNU/Linux. Plenty had taken
35,885 at `115fdec5b`. This removes 32% of the excess instructions and
brings the ratio from 2.20× to 1.82×. Median user cycles fell from 19,512
to 17,020, against 9,918 in Axum. Each of four counter runs attached
`perf stat` to a warmed single-worker server for 57,600 verified GETs on
64 connections. The [throughput trials](actor-http-tls-comparison.md#instruction-counts-under-load)
ran separately.

### What changed

- Moving an `Option[Mail]` through a scheduler or callback used to call
  the generic payload mover even for a scalar message. The compiler now
  checks the packed option and enum tags together. It copies only the
  active inline payload and repairs nested addresses using the same rules
  as for a bare enum. Unsupported layouts and inner enums with more than
  eight inline payload variants keep the generic fallback when the
  existing fixed-width optimization cannot handle them.
- HTTP used to build four byte membership tables per GET. At this revision, scans of up to
  32 bytes checked the bytes directly. Exact common methods and header
  names reuse literal strings after checking the delimiter. Other names
  retain their spelling. Length checks eliminate impossible header matches
  before converting the operands to text views.
- A TLS session that reported no plaintext waits for ciphertext or EOF
  before trying again. The transport skips clock samples when neither an
  idle deadline nor a queued write needs them. HTTP phase deadlines,
  actor budgets and signal-mask handling are unchanged.

### Where the instructions went

Callgrind 3.28.0 measured four bursts of 64 verified GETs to `/` with
`Host: localhost`. Each connection completed a warm-up GET before and
after instrumentation started. Counters were zeroed before the bursts
and dumped before shutdown. The actor process used the split reservation
described in [the single-connection measurement](#one-connection-at-a-time).
Native trials used the ordinary reservation.

| Exclusive user instructions per GET, rounded | Before | After | Axum |
|---|---:|---:|---:|
| rustls and ring | 3,741 | 3,719 | 3,818 |
| Generated actor functions with names | 4,920 | 4,582 | — |
| Generated HTTP functions with names | 3,694 | 2,992 | — |
| Actor HTTP server specializations | 3,002 | 3,052 | — |
| Actor TLS and network specializations | 1,327 | 1,228 | — |
| Core actor specializations | 268 | 319 | — |
| Other generated Plenty code | 978 | 768 | — |
| Checkpoint and native guard functions | 3,072 | 2,777 | — |
| Other actor runtime | 2,841 | 2,768 | — |
| Generic payload mover | 1,898 | 120 | — |
| Other Plenty runtime | 8,196 | 5,855 | — |
| Axum, Hyper, HTTP and routing | — | — | 5,869 |
| Tokio, tokio-rustls and Mio | — | — | 2,229 |
| Remaining symbols including libc | 2,496 | 1,989 | 4,982 |
| **Total** | **36,433** | **30,169** | **16,898** |

The generated names come from the profiles. For functions named
`__plenty_generic_*`, match the symbol to its source file in `index.txt`
from `plenty --dump asm --dump-std --dump-filter __plenty_generic_ examples/actor_https_server_bench.plenty -o DIR`
at each revision. The largest of these specializations, the HTTP
connection's `advance` method, still executes 1,433 instructions per GET
in its own body. Inlining limits comparisons between libraries.

The TLS libraries cost
about the same in both programs. The two signal-mask calls still cross
into the kernel, whose work neither counter includes.

Following callers gives a second view. The decoder fell from 8,776 to
6,255 instructions **including callees**. Request-line parsing fell from
1,989 to 1,032, framing declarations from 862 to 244 and authority
validation from 784 to 333. Across the whole request the generic payload
mover fell from 21.1 to 1.1 calls and from 2,325 to 187 inclusive
instructions. These costs overlap the table. The remaining 135.7
checkpoint calls and 74 pairs of native guards per GET account for
9% of Plenty's instructions inside those helpers alone. The most
frequent checkpoint callers are the short HTTP scans (13), decoder
step (12), authority validation (10) and selector event decoding (9).
The guard calls come from 42 distinct callers.

Download the [baseline](../../assets/actor-https-burst-actor.gz),
[updated actor](../../assets/actor-https-burst-actor-final.gz) and
[Axum](../../assets/actor-https-burst-axum.gz) profiles. Decompress with
`gzip -dc` and divide counts by 256. Callgrind and native counters use
different scheduling and instruction accounting. Compare builds within
each method.

## One connection at a time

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
