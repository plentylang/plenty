# Per-CPU small-block cache experiment

Run from the repository root on x86-64 Linux with glibc's rseq registration
enabled and CPU IDs below 256. The benchmark traps on an out-of-range ID.
It uses the host glibc symbols directly and has no fallback.

```sh
bash scripts/rseq/build.sh
python3 -B scripts/rseq/run.py
# One sample with 128 threads, batches of 32 and 24576 rounds per thread
target/rseq/bench rseq 128 32 24576
```

The build appends the harness to a private copy of
[small_pool.rs](../../plenty-runtime/src/small_pool.rs) under `target/rseq`.
The compiler, runtime and Plenty executables do not include it.
The runner writes raw results to `target/rseq/samples.csv`.

| Mode | Cache |
|---|---|
| tls | Production thread-local intrusive free lists |
| small | Same code with 8 KiB per class instead of 16 KiB |
| array | Private pointer stacks with a base pointer held by each worker |
| rseq | Same pointer stacks shared by threads running on the same logical CPU |

The array variants use the pool's slabs, refill policy and central lock.
They transfer one pointer at a time between a batch and the stack. A worker
can migrate between transfers. A push writes a slot above the visible stack
before committing the count. A pop reads a pointer and commits a lower
count before using it. On interruption the kernel redirects execution to
a retry that reads the CPU again. The only atomic counter measures aborts.

## Method

Each worker cycles through all 16 size classes. Each round allocates a
batch, stamps the blocks, checks the stamps and frees in allocation order.
Timing includes the barriers, cold fills and checks. It excludes thread
creation, teardown and the final scan of per-CPU caches for duplicates,
class mismatches and invalid counts. RSS growth uses smaps_rollup between
idle workers and the same workers parked after freeing their last batch.
It includes cache metadata and resident slab pages. It measures neither
peak RSS nor reclamation after thread exit.

## Measurements

Ryzen 7 7840HS, 8 cores and 16 logical CPUs, Linux 7.3.8, glibc 2.44,
rustc 1.100.1 with -O. Medians of seven fresh processes in shuffled order.
Each cell gives **million allocation/free pairs per second / RSS growth in KiB**.

| Threads | Batch | tls | small | array | rseq |
|---:|---:|---:|---:|---:|---:|
| 1 | 1 | 305 / 208 | 308 / 148 | 333 / 236 | 290 / 696 |
| 1 | 32 | 278 / 208 | 270 / 180 | 567 / 236 | 400 / 560 |
| 1 | 256 | 157 / 700 | 138 / 672 | 199 / 720 | 170 / 976 |
| 16 | 1 | 2220 / 2136 | 2230 / 1112 | 2243 / 2580 | 2047 / 2784 |
| 16 | 32 | 2399 / 2136 | 1840 / 1620 | 3524 / 2580 | 2552 / 2732 |
| 16 | 256 | 51.6 / 5532 | 34.4 / 4208 | 55.2 / 6180 | 47.1 / 5608 |
| 128 | 1 | 2064 / 16424 | 2152 / 8232 | 2167 / 19940 | 1974 / 3404 |
| 128 | 32 | 2172 / 16424 | 2106 / 12272 | 3148 / 19892 | 2473 / 3524 |
| 128 | 256 | 44.9 / 34800 | 30.0 / 23428 | 46.8 / 39312 | 43.4 / 11732 |

The 63 rseq runs recorded 1,565 retries. All integrity checks passed.
CPU placement matters. In five additional batch-32 runs per mode, pinning
one thread to CPU 0 brought median rseq growth down to 236 KiB. Restricting
128 threads to CPUs 0,2,4,6,8,10,12,14 brought it down to 2004 KiB.
A migrating thread can populate multiple caches and idle CPUs retain blocks.

Per-CPU sharing saved memory under oversubscription. At one thread per
logical CPU it cost memory. The private array had the highest median
throughput throughout, especially for batches of 32. It also hoists the
cache lookup and spends about 27 KiB of extra metadata per worker. The
results cannot isolate the cost of the linked list alone. Batches of 256
overflow many classes and drive all variants back to the central lock.

These are synthetic same-thread frees. Small differences are noisy.
The harness bypasses allocation routing and actor heaps. It does not test
cross-thread handoff, tail latency, or a full application. The fixed CPU
table reserves about 6.8 MiB of virtual space. A production design would
need a fallback and a way to reclaim idle caches safely.
