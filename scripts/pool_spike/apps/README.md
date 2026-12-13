# Runtime allocator trials

These opt-in experiments exercise the small-block pool in compiled Plenty
programs on Linux. No trial is enabled in a normal build.

| Build | Runtime configuration |
|---|---|
| base | Default thread-local free lists |
| transfer | Per-class exchange of full half-bins, with expiry and pressure recovery |
| adaptive | Whole bins shared only for size classes with recent slab lock contention |
| grow | Gradual refills, using the default linked lists |
| front | Gradual refills and a 32-pointer array ahead of each list |
| combined | Transfer plus front |

The [standalone experiments](../README.md) explain the refill policy.
The runtime trials use the actual global allocation router. They cover
blocks up to 256 bytes with alignment up to 16. Actor heaps and arenas
have their own paths.

## Retention and failure

Transfer keeps two half-bins per worker and class. Combined uses one
half-bin behind the array. Each class can also share eight half-bins.
The class locks move ownership of whole lists. Individual blocks remain
charged to their slabs until a list returns to the central pool.

The reserve can hold just under 1 MiB of payload across all classes.
Partially occupied slabs can keep additional pages resident. A refill
or exchange checks a coarse clock. At most once a second a worker drains
shared batches at least one second old. Completely idle processes do no
background work. Empty slabs then follow the pool's usual decay policy.
If a refill cannot obtain a single block, the allocator drains all shared
batches, including fresh ones, and retries. The same retry applies after
thread-local destruction. Thread-private blocks remain private and the
test failure-injection gate runs before the cache lookup.

## Reproduction

Run from the repository root with GNU time and the system C linker.
The benchmark defaults to one logical CPU per physical core on the test
machine. Set `POOL_CPUS` to a comma-separated list of eight allowed CPU
IDs on other hosts.

```sh
bash scripts/pool_spike/build.sh
bash scripts/pool_spike/apps/build.sh
python3 -B scripts/pool_spike/apps/run.py
python3 -B scripts/pool_spike/apps/long.py
python3 -B scripts/pool_spike/apps/run.py --adaptive
python3 -B scripts/pool_spike/apps/long.py --adaptive
RUSTFLAGS='--cfg=pool_trial="transfer" --cfg=pool_trial="front"' \
  cargo test --locked -p plenty-runtime --features allocation-checks --lib
```

The build compiles each Plenty source once with the optimized compiler
and links that same object against six release archives built by Cargo
with the executable feature. This controls for compiler output. Cargo's
runtime build differs from the compiler's vendored thin-LTO packaging.
The runner rotates execution order and compares output on every run.
It skips one warmup per build and records end-to-end wall time and peak
RSS in `target/pool-app/apps.csv`. The text wrapper's own timer is excluded
from its checksum. Serial workloads run on the first CPU in the set.

The two parallel workloads accept worker count, page size and task
count. The log program counts rejected requests in even-sized pages
repeatedly split into lines. The records program parses and re-encodes
pages of JSON objects. Both use a thread pool with a bounded queue and
fixed valid inputs. Their unwrap calls make a failed workload fail the run.
The set and text programs are the repository's existing examples.

## Initial application results

Ryzen 7 7840HS, Linux x86-64, rustc 1.100.1, CPUs 0,2,4,6,8,10,12,14.
Two sweeps used the same executables. The workstation was shared. Some of
the first sweep overlapped local builds. The table shows both sweeps'
median elapsed milliseconds, with 10 measured runs per parallel case
and 5 per serial case in each sweep. Lower is better.

| Workload | Base | Transfer | Grow | Front | Combined |
|---|---:|---:|---:|---:|---:|
| Logs, 32 lines, 8 workers | 37 / 81 | 39 / 83 | 37 / 86 | 38 / 87 | 38 / 85 |
| Logs, 1024 lines, 8 workers | 247 / 301 | 152 / 207 | 253 / 301 | 248 / 312 | 158 / 229 |
| Logs, 1024 lines, 1 worker | 235 / 291 | 195 / 280 | 207 / 275 | 203 / 294 | 207 / 293 |
| JSON, 32 records, 8 workers | 105 / 151 | 93 / 149 | 98 / 150 | 99 / 142 | 97 / 156 |
| JSON, 256 records, 8 workers | 169 / 222 | 175 / 218 | 167 / 210 | 171 / 223 | 176 / 221 |
| Text wrapping | 616 / 434 | 637 / 434 | 499 / 408 | 568 / 410 | 557 / 413 |
| Sets | 4288 / 5457 | 3618 / 5876 | 4352 / 5699 | 4640 / 5698 | 6114 / 6016 |

Only transfer and combined repeatedly improved large parallel log pages
by a substantial margin. Transfer alone cut elapsed time by 38% and 31%.
It gave no reliable benefit on small pages or JSON. The compact array
added 4,224 bytes of TLS per worker over gradual refills alone without a
consistent application gain. The set timings varied substantially even
for identical binaries. Treat small differences and the set ranking as
inconclusive. All checksums matched.

### Longer run

Run `python3 -B scripts/pool_spike/apps/long.py` to check the large parallel
log case over multiple sweep intervals. It processes 1,536 tasks instead
of 96 and checks the expected match count. After one warmup, four pairs
alternate order. The results are in `target/pool-app/long.csv`.

| Median | Base | Transfer |
|---|---:|---:|
| Elapsed | 4.61 s | 4.15 s |
| Peak RSS | 4280 KiB | 4428 KiB |
| Voluntary context switches | 349520 | 21067 |

Transfer lost two pairs and won two on this busy host. The reduction in
voluntary context switches held in every pair. These counts include all
blocking in the process. A separate perf stat sample on the shorter
parallel log case counted 9.92 billion user instructions for base and
9.83 billion for transfer. The instruction counts and context switches
are consistent with less waiting as the main benefit.

Keep the trials opt-in. The useful case was concurrent bursts of many
short-lived strings. This evidence does not justify the additional
retention and scheduling costs across all programs. The tests force
mapping failure in isolation. They do not measure tail latency, OS
memory pressure or an actor workload.

## Adaptive transfer

The adaptive trial keeps the default thread-local bins. Only refills and
flushes try the slab lock before waiting. A failed attempt counts against
the requesting size class, even if a different class held the shared lock.
Eight misses within a 100 ms window enable sharing for one second.
Subsequent groups of eight can renew that period. These are exploratory
thresholds. Expiry stops new transfers until contention returns. The
ordinary sweep reclaims old shared blocks.

When a free overflows a bin, the worker keeps the last block and offers the
full list to the reserve. If the class is inactive or its four slots are
full, the normal half-bin flush applies. A successful transfer needs no
extra per-thread bin, no list walk and no capacity check on cache hits.
The four full bins per class retain at most 1 MiB across all classes.
The shared array, deadlines and counters add process-wide storage.
On x86-64 the cache TLS symbol occupied 264 bytes in base and adaptive,
compared with 520 bytes in transfer.

The adaptive sweep ran separately on the same host with the earlier
baseline and transfer executables. Compare columns within this table.
Each cell gives median wall milliseconds from nine interleaved runs after
warmup. All 162 checksums matched across variants.

| Workload | Base | Transfer | Adaptive |
|---|---:|---:|---:|
| Logs, 32 lines, 1 worker | 79.34 | 79.25 | 78.80 |
| Logs, 1024 lines, 1 worker | 147.69 | 144.17 | 149.12 |
| Logs, 32 lines, 8 workers | 29.54 | 27.58 | 27.36 |
| Logs, 1024 lines, 8 workers | 207.69 | 102.41 | 99.08 |
| JSON, 32 records, 8 workers | 61.39 | 58.76 | 62.65 |
| JSON, 256 records, 8 workers | 117.88 | 102.65 | 110.29 |

Four longer pairs on 1,536 large log pages each gave the following medians.
Adaptive finished sooner in every pair. The two single-worker log timings
above were within 1% of base. JSON performance depended on page size.

| Metric | Base | Adaptive |
|---|---:|---:|
| Elapsed | 3.314 s | 1.580 s |
| Peak RSS | 4262 KiB | 4088 KiB |
| Voluntary context switches | 1,063,908 | 36,170 |

The strongest result is specific to allocation-heavy parallel log processing.
The experiment changes both gating and transfer size, so the results cannot
isolate their individual contributions. Keep the trial opt-in pending more
workloads and contention thresholds. The isolated checks in the standalone
build script exercise window reset, activation, isolation between classes,
expiry and pressure recovery. The adaptive runtime suite uses
`RUSTFLAGS='--cfg=pool_trial="adaptive"'` with the test command above.
