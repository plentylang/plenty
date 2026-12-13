# Compilation timing measurements

Historical compiler timing measurements; see
[Profiling the compiler](profiling.md) for current measurement commands and
[Code emission](../design/toolchain/02-architecture/emission.md#measuring-compilation)
for the benchmark harness.

## Compiler-benchmark comparison

A local run of [compiler-benchmark](https://github.com/nordlow/compiler-benchmark)
used 40,000 functions, three requested runs, and disabled caches (machine and
date were not recorded, so these numbers are not independently reproducible;
generated-code optimization was off and only the non-generic Plenty workload was
implemented):

| Compiler | Build + run (µs/function) |
| --- | ---: |
| Clang 22.1.8 | 172 |
| Plenty 0.2.4 | 233 |
| Zig 0.16.0 | 269 |
| GCC 16.2.1 | 367 |
| Go 1.26.10 | 440 |

Plenty's build took approximately 9.3 s with 176 MB peak RSS; all four adapter
tests passed, including native-result verification.

## `compile_bench` release runs (October 2026)

All runs below used an AMD Ryzen 7 7840HS (x86_64 Linux, 8 physical cores / 16
hardware threads) against the historical `compile_bench` template (~39 lines per
unit; see [checked-default validation](../completed-work/checked-default-validation.md)
for the current 40,003-line template).

### 2026-10-10 — Parallel emission and verifier removal

On 16 hardware threads: 4,000 units (156,003 lines) checked in 1.61 s; 16,000
units (624,003 lines) in 6.69 s. Parallel emission and omitting Cranelift
verification in release builds cut 1,000-unit AOT from 3.25 s to 0.87 s and
5,000-unit object emission from 16.9 s to 4.35 s (2.6 s checking; 13.2 s on one
core, isolating verifier removal).

### 2026-10-12 — Parallel body checking and phase breakdown

On 8 physical cores for 5,000 units (195,003 lines, five runs each), parallel
body checking cut the independent check from 0.48 s to 0.09 s and `--check`
from 1.81 s to 1.44 s:

| Phase | Threads | Time (s) |
|---|---|---:|
| Parsing and name resolution | 1 | 0.31 |
| Type resolution, class expansion, generic preparation, signatures | 1 | 0.35 |
| Lowering bodies to operations | 1 | 0.41 |
| Layout, operation validation, rest of the frontend | 1 | 0.13 |
| Independent check | 8 | 0.09 |
| Tail-call preparation; declaring functions, strings, adapters | 1 | 0.19 |
| Building IR and compiling it | 8 | 2.10 |
| Serializing and writing the object | 1 | 0.22 |

On one core, IR construction took 0.95 s and Cranelift compilation 13.1 s. On
all 16 threads in this session, thermal/frequency throttling dropped the clock
from 3.9 GHz to 1.1 GHz (9.9 s vs. 4.2 s); pin physical cores with
`taskset -c 0,2,4,6,8,10,12,14` when measuring.

### 2026-10-15 and 2026-10-16 — Parallel IR construction and frontend passes

- **2026-10-15 (8 cores, loaded host):** Moving IR construction onto worker
  threads reduced 5,000-unit object emission from 6.0–6.5 s to 5.7–5.9 s (3 runs
  each) and 20,000-unit emission from 25.8–26.7 s to 23.2–24.4 s (2 runs each),
  with unchanged CPU time and peak RSS. Per-function trap-site tables added
  0.4 MB of rodata to the 66.6 MB 5,000-unit object (0.2% on a linked 1,000-unit
  binary).
- **2026-10-16 (8 cores, loaded host):** Parallelizing name resolution, frame
  validation, tail-call preparation, and thread/executor adapter discovery cut
  those phases on 5,000 units from 99, 85, 47, and 35 ms to 48, 19, 35, and
  20 ms (`--check`: 1.77–2.02 s → 1.62–1.84 s; object emission: 6.1–7.9 s →
  6.0–6.3 s, five runs each; peak RSS unchanged).

### 2026-10-17 — Single-pass declaration resolution

On 8 logical processors (`taskset -c 0-7`, loaded host, medians of 9 runs for
5,000 units), resolving each declaration once without copying method bodies
cut signature registration from 85 ms to 28 ms and type resolution from 107 ms
to 86 ms:

| Phase | Threads | Before (ms) | After (ms) |
|---|---|---:|---:|
| Parsing | 1 | 279 | 279 |
| Name resolution | 1 and all | 53 | 53 |
| Type resolution | 1 | 107 | 86 |
| Public API check and class expansion | 1 | 63 | 64 |
| Generic preparation | 1 | 140 | 149 |
| Signature registration | 1 | 85 | 28 |
| Lowering bodies to operations | 1 | 465 | 462 |
| Frame validation | all | 24 | 25 |
| Independent check | all | 128 | 134 |
| Freeing the program | 1 | 121 | 124 |

`--check` moved from 1.51 s to 1.46 s (5,000 units), 0.30 s to 0.28 s (1,000
units), and 119 ms to 112 ms (21 stdlib imports); peak RSS fell from 406 MB to
404 MB. Parallelizing the remaining declaration phases (0.33 s total) would save
at most ~0.1 s and require thread-safe type tables; parallel parsing/lowering
measurements are in
[Frontend and checking](../design/toolchain/02-architecture/frontend.md).

### 2026-10-20 — glibc malloc vs. mimalloc

Paired alternating `--emit-object` runs for 5,000 units (medians of 3, load
average 4–7; wall time with `user + sys` CPU seconds):

| Cache | Cores | glibc | mimalloc |
|---|---|---|---|
| Off | 8 physical | 2.26 (7.7 + 0.41) | 1.98 (7.2 + 0.37) |
| Off | 16 hardware threads | 2.07 (10.7 + 0.61) | 1.74 (9.9 + 0.45) |
| Warm | 8 physical | 2.11 (3.7 + 1.55) | 1.42 (2.4 + 0.49) |
| Warm | 16 hardware threads | 2.13 (4.8 + 3.16) | 1.39 (2.9 + 0.57) |

With mimalloc, voluntary context switches dropped from 556,000 to 1,200 on the
warm 16-thread build (peak RSS 375 MB vs. 388–414 MB; 1,000-unit warm build
0.26 s vs. 0.37 s, peak RSS 110 MB vs. 92 MB). Because 16 threads stayed at
least as fast as 8, the default worker count equals available processors.
