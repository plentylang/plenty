# Runtime allocator trials

These opt-in experiments exercise the small-block pool in compiled Plenty
programs on Linux. No trial is enabled in a normal build.

| Build | Runtime configuration |
|---|---|
| base | Default thread-local free lists |
| transfer | Per-class exchange of full half-bins, with expiry and pressure recovery |
| adaptive | Whole bins shared only for size classes with recent slab lock contention |
| full | Whole bins shared without checking contention |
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
python3 -B scripts/pool_spike/apps/run.py --policy
python3 -B scripts/pool_spike/apps/long.py --policy
RUSTFLAGS='--cfg=pool_trial="transfer" --cfg=pool_trial="front"' \
  cargo test --locked -p plenty-runtime --features allocation-checks --lib
```

The build compiles each Plenty source once with the optimized compiler
and links that same object against seven release archives built by Cargo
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

## Whole-bin sharing with and without contention checks

The `--policy` runs compare adaptive sharing with `full`, which always
offers and accepts whole bins. Both use four slots per class, the same
sweep and retry policy, and a 264-byte thread-local cache on this host.
The difference includes the cost of detecting contention. The short
runs include the default allocator. The longer runs alternate the two
sharing policies. Results go to `policy.csv` and `long-policy.csv`.

### Idle memory and reuse

The standalone test `serial_workers_rotate_size_classes` runs 16 workers
one after another at a fixed clock time. Each allocates about 24 KiB in
a different size class, frees it and exits. With no contention, base and
adaptive recycle one 64 KiB slab across all workers. Full leaves one
partially occupied slab per class, keeping 1 MiB mapped until reclamation
in this test. These are slab mappings. The test does not measure RSS.

A separate clock-controlled test exercises two bursts. Renewing the
activation window keeps sharing available past the first deadline.
At expiry adaptive stops taking batches, even if a recent deposit is
younger than one second. A new burst can reuse that batch before a sweep.
The pressure retry can reclaim it even while sharing is inactive.

### Application comparison

Two sweeps used the same release executables on a busy shared host.
Each elapsed cell gives the median milliseconds for sweep one / sweep
two. Each sweep rotates three builds over nine rounds after warmup.
The last columns count rounds where adaptive finished sooner than
the indicated build. Worker counts refer to the thread pool. The
single-worker large log case uses 32 pages and the parallel large log
cases each use 96, so compare builds within a row.

| Workload | Base | Full | Adaptive | Faster than base | Faster than full |
|---|---:|---:|---:|---:|---:|
| Logs, 32 lines, 1 worker | 239 / 187 | 316 / 207 | 310 / 206 | 7/18 | 9/18 |
| Logs, 1024 lines, 1 worker | 261 / 327 | 295 / 326 | 319 / 334 | 6/18 | 4/18 |
| Logs, 1024 lines, 2 workers | 550 / 763 | 557 / 719 | 584 / 791 | 6/18 | 7/18 |
| Logs, 1024 lines, 4 workers | 495 / 669 | 439 / 592 | 399 / 640 | 15/18 | 4/18 |
| Logs, 1024 lines, 8 workers | 541 / 439 | 428 / 379 | 396 / 342 | 17/18 | 10/18 |
| Logs, 32 lines, 8 workers | 259 / 283 | 276 / 288 | 258 / 278 | 8/18 | 12/18 |
| JSON, 32 records, 8 workers | 292 / 247 | 304 / 263 | 292 / 269 | 12/18 | 11/18 |
| JSON, 256 records, 8 workers | 426 / 442 | 392 / 430 | 383 / 417 | 12/18 | 10/18 |

The second sweep added CPU milliseconds for the process tree, including
GNU time. On one worker the adaptive and base CPU medians were close
(160.7 vs 161.0 ms for short pages, 290.4 vs 291.2 ms for long pages).
Elapsed time often favored base. Scheduling noise makes the serial cost
uncertain. On eight workers with large pages, adaptive used 1064 ms of
CPU against 1235 ms for base and 1087 ms for full.

Across four alternating pairs of 1536-page runs, each sharing policy won
twice. Median elapsed time was 5.888 s for full and 6.194 s for adaptive.
All 432 short and eight long timed checks matched. The strongest evidence
for gating is reuse across serial workers. Sharing helps the large parallel
log workload with either policy. Full won 14 of 18 four-worker rounds
against adaptive, so measure activation cost under controlled load before
choosing a default.

## Does waiting for contention cost throughput?

Run `bash scripts/pool_spike/apps/build.sh`, then
`python3 -B scripts/pool_spike/apps/activation.py`. The latter writes
`target/pool-app/activation.csv`. Set `POOL_CPUS` to eight comma-separated
logical CPUs on distinct cores. Each process inherits the first N CPUs
for N workers. The default list uses even CPUs 0 through 14.

Both controls use adaptive's lock observation, counters and renewal.
`expired` starts with deadline 1 ms since boot, already expired on this
host. `prearmed` starts with permission to share in every class until
that class first renews. Cold classes can therefore share throughout
the run even if they never see eight misses. These controls measure the
effect of initial permission across classes, including extra sharing in
quiet classes. They cannot isolate the time to the eighth miss in a hot
class. The nonzero initializers keep both arrays in initialized data.
The runner checks identical linked `.text` and deadline addresses with
GNU objcopy and nm before timing.

Each fresh process splits 1024-line pages 64 times per page. Timings
include startup and teardown. Two sweeps reverse case and variant order,
rotating the first variant each round. Each sweep has one warmup and
16 timed rounds per case. The runner checks the expected count of
rejected entries on every invocation.

Median elapsed milliseconds across both sweeps on the same shared
Linux host follow. Adaptive here means the matched expired control.
The last column counts rounds where prearmed beat adaptive.

| Workers | Pages | Base | Adaptive | Prearmed | Full | Prearmed wins |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 1 | 5.77 | 5.77 | 5.63 | 5.56 | 23/32 |
| 1 | 32 | 151.07 | 151.06 | 144.32 | 145.54 | 30/32 |
| 2 | 2 | 7.72 | 6.85 | 6.89 | 7.17 | 12/32 |
| 2 | 96 | 299.72 | 287.13 | 288.57 | 286.02 | 16/32 |
| 4 | 4 | 9.60 | 7.72 | 7.47 | 7.73 | 22/32 |
| 4 | 96 | 200.18 | 168.10 | 166.47 | 168.39 | 15/32 |
| 8 | 8 | 19.71 | 13.39 | 12.74 | 12.71 | 16/32 |
| 8 | 96 | 223.08 | 117.91 | 117.00 | 116.36 | 15/32 |

All 1024 timed runs and 64 warmups matched. On 96 pages at four and
eight workers, adaptive beat base in every round. Median CPU time fell
from 752 to 642 ms and from 1105 to 750 ms respectively. The median
within-round change from adaptive to prearmed was under 1% in magnitude
at every worker count on 96 pages. The shorter four-worker case favored
prearmed by 4.3% within rounds, with a CPU difference under 0.5%.
The effect varied with worker count and the host was shared.

Keep the eight-miss threshold for further experiments. The clearest
benefit of immediate permission appeared with one worker on 32 pages
(about 4% lower paired elapsed and CPU time). A worker can consume its
own previous overflow. Test whether local reuse can capture that gain
without pinning slabs across worker lifetimes. A single log workload
does not justify enabling sharing by default.

## Cost without competing workers

After both build scripts, run these from the repository root on Linux.

```sh
POOL_CPUS=0 python3 -B scripts/pool_spike/apps/run.py --serial
POOL_CPUS=2 python3 -B scripts/pool_spike/apps/run.py --serial-controls
bash scripts/pool_spike/residency.sh
```

The first sweep pins each process to one CPU. Log splitting and JSON
use one pool worker plus the calling thread. Text wrapping and sets run
directly. The table shows median elapsed milliseconds and the median of
each round's percentage difference from base. Negative means faster.
There were 18 rounds per case, six for sets, with rotating launch order.

| Case | Base | Full | Adaptive | Full vs base | Adaptive vs base |
|---|---:|---:|---:|---:|---:|
| Logs, 32 lines | 77.5 | 78.3 | 77.3 | -0.3% | -0.3% |
| Logs, 1024 lines | 146.0 | 139.7 | 145.3 | -3.6% | -0.1% |
| JSON, 32 records | 170.0 | 175.3 | 176.7 | +3.0% | +4.0% |
| JSON, 256 records | 167.4 | 172.5 | 174.5 | +2.9% | +4.6% |
| Text wrapping | 377.4 | 388.7 | 375.3 | +3.0% | -1.1% |
| Sets | 3154.2 | 3046.8 | 3002.0 | -3.1% | -4.5% |

Median peak RSS for full differed from base by at most 64 KiB across
these cases. Whole-build comparisons include changes to code layout.

The second sweep on another core repeated JSON and text wrapping for
15 rounds and included the matched controls from the activation test.
Full took 3.4% and 4.0% longer than base on small and large JSON pages,
adaptive 4.8% and 4.3%. Both lost all 15 pairs on each JSON case. With
identical code and deadline addresses, prearmed beat expired in 12 of
15 rounds on each JSON case (1.7% and 2.2% shorter paired times).
For wrapping, full took 2.1% longer than base, adaptive 1.5% less,
and prearmed 0.4% less than expired. All 513 timed results matched.
The matched comparison keeps the adaptive machinery in both builds.
It cannot distinguish shared slow-path costs from binary layout effects
versus base. Investigate the JSON regression before changing defaults.

### Slab residency

The isolated test allocates and frees one burst at a time in each of
the 16 size classes, in allocation order. Either one thread visits
all classes or a new thread handles each class, joining before the next
starts. The fixed clock prevents expiry. Linux mincore counts resident
pages in distinct slabs observed through allocated blocks immediately
after the last worker exits. The test then drains and trims the pool.
These are slab pages only. The table gives KiB resident.

| Burst per class | One worker, all builds | Sequential workers, base or adaptive | Sequential workers, full |
|---|---:|---:|---:|
| 8 KiB | 140 | 12 | 12 |
| 24 KiB | 460 | 32 | 460 |
| 96 KiB | 1644 | 128 | 1644 |

One worker can keep blocks in private bins for all classes. After
worker exit, empty slabs are reusable by the next class. Full can leave
batches behind in the reserve, tying slabs to their original classes.
The 96 KiB case mapped 2 MiB with full versus 128 KiB with base or
adaptive across sequential workers. This deliberately stresses class
turnover before expiry. The reserve payload cap does not bound the
number of resident slab pages. Idle time alone does not run a sweep.

### Maintenance cost

Both policies need class locks, reserve lists, expiry, and failure
recovery. Adaptive adds a failed try-lock counter and window start under
the central mutex, an atomic deadline per class, and checks when offering
or taking a batch. There is no extra thread-local storage or extra lock.
On this target the 16 pressure records and deadlines take 384 bytes
before padding. The policy introduces two parameters (eight misses and
100 ms) and reuses the one-second decay interval. Tests must cover
activation, renewal, isolation between classes and expiry. The expired
and prearmed initializers serve only the benchmark.
