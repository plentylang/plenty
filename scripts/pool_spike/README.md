# Small-block cache and slab contention experiments

These are standalone experiments. They use the runtime's actual
[slabs and production cache](../../plenty-runtime/src/small_pool.rs).
They do not change Plenty executables.

```sh
bash scripts/pool_spike/build.sh
python3 -B scripts/pool_spike/run.py
# One run with 16 workers doing 1024 rounds of 256 allocations each
target/pool-spike/bench swap 16 256 1024 mixed
target/pool-spike/profile swap 16 256 1024 mixed
```

The build joins a private copy of the pool with the experiment to access
its internal types. It runs a test that refuses mappings, transfers live
blocks between threads, checks contents and uniqueness, drains the reserves
and verifies that every observed slab returns to the empty list.

## Strategies

| Mode | What changes |
|---|---|
| base | Production alloc and free |
| list | Same linked-list policy in the experimental TLS wrapper |
| short | List with an initial refill of 32 blocks per class |
| compact | Short with a stack of 32 pointers per class in front of the list |
| hoist | Compact with the worker's TLS lookup explicitly outside the loop |
| grow | Compact with gradual refills up to the usual first half-bin |
| shard | List with independent slab pools and locks per class |
| swap | Two half-bins per thread and class, with a shared reserve for overflow |
| both | Compact plus the reserve, with one half-bin behind the array |

The stack stores pointers separately, so a sequence of pops avoids chasing
links through the returned blocks. Excess frees go onto a linked list.
The first 32 blocks served by a cold cache come from that list. A stack
hit becomes possible once a block has been freed. The grow strategy asks
for 32, 32, 64, 128 and so on, clipping the last request to the balance of
the original first refill. Subsequent requests use the production batch size.

The reserve accepts up to eight full half-bins per class. A transfer moves
a head pointer and count under the class lock. Blocks remain charged to
their slabs. An empty reserve or a full one sends the request to the usual
central pool after releasing the class lock. Sharding instead gives each
class its own empty-slab list, preventing reuse between classes.

## Method

The runner writes raw samples and medians under `target/pool-spike`.
Workers allocate one batch, stamp each block, verify it and free in allocation
order. Mixed cycles through all 16 classes, one class per round. Fixed always
uses 256-byte blocks. Workers start together and can drift between rounds.
Timing includes cold fills and the barriers but excludes thread creation,
teardown and draining the reserves. All timed frees are on the allocating
thread. The harness bypasses global allocator routing and actor heaps.

RSS growth in KiB comes from Linux smaps_rollup between idle workers and
the same workers parked after their last free. All strategies are linked
into one binary, so TLS storage already resident at worker startup falls
outside this delta. The runner reports per-worker cache structure size
separately. The reserve byte count measures cached payload after workers
exit, excluding any other space tied up in partially occupied slabs.

The profile binary times mutex acquisition separately from throughput runs.
Each percentage divides summed acquisition times by worker count times
elapsed time. It includes clock overhead and scheduling delays. The list
control instruments the experimental equivalent of the production policy.
The production baseline itself has no probes.

## Results

Ryzen 7 7840HS, Linux x86-64, rustc 1.100.1 with -O. The table shows median
million allocation/free pairs per second over seven shuffled runs per case.
A dash means the runner skipped that pairing. The workstation was shared
and the short parallel runs varied widely.

| Workers | Batch | Classes | Base | Compact | Grow | Shard | Swap | Both |
|---:|---:|---|---:|---:|---:|---:|---:|---:|
| 1 | 1 | mixed | 271 | 240 | 225 | — | — | 232 |
| 1 | 32 | mixed | 273 | 542 | 567 | — | — | 501 |
| 1 | 64 | mixed | 271 | 267 | 263 | — | — | 343 |
| 16 | 32 | mixed | 1545 | 2346 | 2508 | — | — | 2216 |
| 16 | 33 | mixed | 1682 | 2716 | 2664 | — | — | 2569 |
| 16 | 64 | mixed | 1666 | 1571 | 1552 | — | — | 2042 |
| 16 | 256 | mixed | 52 | — | 48 | 275 | 553 | 531 |
| 16 | 256 | fixed | 37 | — | 34 | 34 | 155 | 147 |
| 16 | 1024 | mixed | 38 | — | 36 | 117 | 99 | 100 |
| 128 | 256 | mixed | 43 | — | 39 | 131 | 148 | 130 |
| 128 | 1024 | mixed | 29 | — | 28 | 61 | 48 | 47 |

### Compact cache

The array helped most when a batch fit the front. With one worker at 32
blocks the short list delivered 184 million pairs/s, compact 542 and hoist
520. Explicitly hoisting the lookup was unnecessary for this win. At one
block grow lost ground and by 64 the advantage disappeared.

The compact and grow cache structures occupy 4,864 bytes per worker versus
256 for production and about 27 KiB for the earlier full pointer array.
At 128 workers the following RSS growth excludes already resident TLS.

| Batch | Base KiB | Compact KiB | Grow KiB |
|---:|---:|---:|---:|
| 32 | 16424 | 8836 | 8836 |
| 33 | 17452 | 25140 | 13884 |
| 64 | 24556 | 25144 | 20988 |

Compact takes an entire half-bin after the first 32 blocks. Gradual refills
avoid the excess at 33. At 32 the short list had the same RSS growth as
compact, attributing the saving to refill size. A worker using few classes
may pay more in metadata than it saves on refills.

### Slab contention

In three diagnostic runs per case at 16 workers with mixed 256-block bursts,
the list control made 96,608 slab lock acquisitions and spent 89.75% of
available worker time acquiring them. Sharding kept the count and reduced
the fraction to 53.86%. Swap made 5,587 slab acquisitions and 94,688 reserve
acquisitions, spending 57.87% and 3.16% of worker time on them respectively.
The reserve moves most work to a much shorter critical section.

For one fixed class sharding provides no parallelism. At 1024 mixed blocks
sharding won on throughput but RSS growth rose from 13,592 to 22,700 KiB
at 16 workers. Swap used 12,892 KiB there. The reserve retained 952,576
payload bytes at worker exit in the corresponding diagnostic runs. It can
hold up to 1 MiB and pin more slab space. A production design needs an idle
drain policy and a way to return cached blocks under allocation pressure.

### Longer repeats

Run `python3 -B scripts/pool_spike/repeat.py` for six fresh pairs per case,
alternating order. These longer samples were more stable. Prefer these
medians in million pairs/s for the size of the effect.

| Workers | Batch | Classes | Base | Variant | Rate | Relative |
|---:|---:|---|---:|---|---:|---:|
| 1 | 1 | mixed | 279 | grow | 242 | 0.87× |
| 1 | 32 | mixed | 270 | grow | 560 | 2.07× |
| 16 | 32 | mixed | 2061 | grow | 2633 | 1.28× |
| 16 | 256 | mixed | 49.0 | swap | 768 | 15.7× |
| 16 | 256 | fixed | 36.0 | swap | 153 | 4.25× |
| 16 | 1024 | mixed | 36.2 | swap | 109 | 3.02× |

Prioritize testing whole-batch transfer under real application loads.
The compact cache needs evidence that short bursts are common enough
to justify extra TLS storage and slower individual allocations. These
measurements do not cover application latency or memory pressure.
