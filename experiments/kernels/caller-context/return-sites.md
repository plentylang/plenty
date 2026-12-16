# Caller context and return addresses (issue #1106)

## Decision

Keep explicit context at unresolved boundaries. Extend the static proof
through loops whose entire condition and body qualify, including the
in-bounds view iterator and its wrapping increment. No changes to the site
encoding, runtime, native ABI, actor budgets, trap checks or message text.
The inlined byte classifier had a measurable cost and no callee return PC.
The measured HTTP applications have little helper cost to recover.

## Return-PC experiment

Build [pair.plenty](pair.plenty) with the release compiler using
`--fast-compile --no-strip --compile` and pass the binary to
`python3 return_sites.py BINARY`. This is a layout probe only. Use default
optimisation for all performance runs.

[The offline prototype](return_sites.py) reads final x86-64 ELF disassembly
and file-backed site records. The two ordinary calls to the same method
on one line returned to 0x20c9db and 0x20ca0c in the baseline build.
They map to 0x206858 and 0x206868, user positions 4:6 and 4:19. An adjacent
PC misses. Two pairs of signed 32-bit image-relative offsets take 16 bytes.
The test repeats with a simulated relocation bias. This is a fixture-specific
demonstration, not a way to infer sites from arbitrary machine code. A real
emitter would need final call offsets and site relocations, a range check
or wider encoding, a per-image index, and retention through section
collection and stripping.

The optimized classifier in [digits.plenty](digits.plenty) executes inside
the user loop. There is no call instruction to index. A native tail transfer
also discards its caller's frame. Walking to an older return address can
silently blame an unrelated call. A safe implementation would have to
start at a known generated frame, prove live stack bounds and alignment
before each load, require progress, and stop at unknown frames, native
transitions, callbacks and stack switches. Each mapping would have to
outlive use, including callbacks across independently loaded libraries.
An explicit fallback at the boundary would have to be established before
the transfer. Preserving frame pointers in generated code supplies none of
the native-frame or mapping-lifetime proofs.

In particular, the following paths need context even outside trap handling.

- `plenty_write_caller_location` can read it live. A missing caller emits no
  note. Inlined std trap records can name a user position directly by signed
  distance. Other std records use the saved caller.
- Exports save and restore around re-entry so no site in an unloaded library
  remains current. Runtime callbacks in aggregates and generators hold
  `CallerScope` across generated code, which may tail-call std.
- Executor and blocking workers clear the caller around jobs. Actor recovery
  restores it on failure, and native activation carries it over a stack
  switch. Inheriting another job's or suspended actor's location would be
  incorrect.

The prototype reads no live stack. It did not qualify real PIE, stripped
map retention, independent image registration or native AArch64. These are
prerequisites for reconsidering runtime lookup, for which the measurements
below give no justification. The chosen proof changes ordinary CLIF, so
the compiled-function cache sees a new key without a site schema change.

## Measurements

Baseline `a55a2af32`, Ryzen 7 7840HS, Linux x86-64, release compilers built
with `cargo build --locked --release --bin plenty` (the prototype build also
requested `--example compile_bench`). Optimized output,
`PLENTY_CACHE=off`, `--no-strip --compile`. Callgrind counts include startup
except for TLS. Compile-plus-link timings used default stripping.
For TLS the worker server in
`examples/https_server_bench.plenty` ran with WORKERS=1 and IDLE=32.
Use the TLS fixtures from `examples/http_server_bench.py`, one verified
connection to localhost and `GET / HTTP/1.1` with just a Host header. Warm
once before and once after enabling instrumentation, zero, verify 64 replies
against the 13-byte body, dump and stop. These counts exclude the client.

| Workload | Dynamic pairs before → after | Instructions before → after |
|---|---:|---:|
| [Digits](digits.plenty), 10M windows | 10,000,000 → 0 | 727,806,901 → 467,806,894 |
| [Records](records.plenty), 1M records | 1,750,001 → 1 | 165,088,959 → 110,589,844 |
| [Decoder](../tuple-result/head.plenty), 1,000 requests | 3,002 → 3,002 | 10,864,941 → 10,864,948 |
| [Conversion](view-3-1000000.plenty), 1M views | 1 → 1 | 91,316,803 → 91,316,810 |
| HTTPS, 64 warm GETs | 64 → 64 | 3,196,919 → 3,208,244 |

The decoder, conversion and TLS executables were byte-identical across
builds. In decoder main, setup enters twice. The loop enters for the
compact-head feed, the empty feed and reset. The TLS handler enters around
the response. Their helper-only costs are 63,042 and 1,344 instructions
respectively. The conversion's sole pair is outside the hot loop.

The linked digits main contains the inlined loop. Removing each pair
saves 13 + 8 helper instructions, two calls, two stack reloads (site and
data) and one move of the saved caller into the leave argument. Neither loop
contains dynamic spill stores. The frame shrinks from 192 to 128 bytes,
main from 555 to 412 bytes, and the site table from 65 to 49 bytes.
Unstripped sizes fall from 2,510,176 to 2,509,784 bytes for digits and
2,543,704 to 2,543,432 for records. No extra table ships.

## Timings and attribution

Pin to CPU 4, alternate order, warm twice per variant, take 13 elapsed
samples (41 for a failing fresh process, 7 for compile plus link). Compare
native instructions and cycles separately with `perf stat -r 3 -e cycles:u,instructions:u`.
[Raw trials](return-sites.json) use milliseconds except for ApacheBench.
Other compiler work shared the host. Only the two classifier workloads
show non-overlapping elapsed ranges.

| Workload | Baseline ms, median [min–max] | Static proof ms, median [min–max] | User cycles, millions before → after |
|---|---:|---:|---:|
| Digits | 38.21 [36.61–41.95] | 19.66 [17.98–23.32] | 164.70 → 84.81 |
| Records including construction and cleanup | 19.47 [17.70–23.86] | 15.62 [14.81–16.45] | 42.52 → 30.60 |
| Decoder, 1,000 requests | 1.65 [1.56–3.65] | 1.60 [1.54–1.91] | 4.52 → 4.39 |
| Decoder, range raised to 100,000 | 92.74 [90.09–101.94] | 91.73 [89.22–97.90] | 398.42 → 396.71 |
| Conversion | 7.00 [6.78–9.33] | 6.93 [6.77–7.12] | 27.24 → 27.00 |
| Cold process, three-byte Bytes.get(3) trap | 0.63 [0.57–0.88] | 0.61 [0.57–0.76] | 0.54 → 0.54 |
| Compile digits | 44.09 [43.11–47.47] | 44.69 [43.22–47.39] | |
| Compile decoder | 130.01 [119.49–136.94] | 128.94 [126.00–142.84] | |
| Compile HTTPS server | 420.63 [413.64–453.29] | 438.89 [421.12–466.75] | |

The [C floor](digits.c) built with GCC 16.2.1 `-O2` took 13.35 ms
[12.53–16.09] and 53.05M cycles. It aborts on a short input where Plenty
would clamp a slice. Both report 5,000,000 matches on the supplied data.
Average linked loop instructions over four shifts, excluding startup:

| Variant | Instructions/window |
|---|---:|
| GCC | 30.25 |
| Scoped inlined classifier | 72.75 |
| Same classifier, static proof | 46.75 |

The remaining 16.5 instructions over GCC consist of one net setup
instruction (including GCC alignment NOPs), five view and loop-entry
instructions, two extra instructions per byte over 2.75 bytes (boolean
initialization and separate low/high comparisons), 2.5 to materialize and
merge the result, and 2.5 for the result branch and checked count increment.
The count, slice and byte checks were outside this change.

For HTTPS, alternate fresh worker servers nine times on CPU 4 using
`examples/http_server_bench.py`'s Server and run_ab with WORKERS=1,
IDLE=64, CPU 8 for the client and 16 persistent connections. After 1,024
warmups per server, 12,288 small GETs per trial gave 80,936 [77,187–83,556]
versus 79,673 [72,245–83,992] requests/s. All completed without errors.
The identical binaries demonstrate the noise floor, not a throughput change.

The release `compile_bench 1000 10 --workload aot` with cache disabled
measured 424.53 vs 431.27 ms median including checking and linking,
21.968B vs 21.964B user instructions for the full command including warmup.
No compile-time improvement is claimed. Optimized and fast-compile builds
with both cold and warm caches produced byte-identical diagnostics for
the out-of-range lookup and identical output for the two-call fixture.
