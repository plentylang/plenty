# Compiler performance

How long does it take to build a program with 10,000 functions? The
`compiler-benchmark` harness generates 100 independent call chains, each
100 functions deep. It builds the program twice, once with ordinary functions
and once with generic functions. Plenty instantiates each generic function
once with `i64`.

## Build and run times

On 14 December 2026, Plenty built the ordinary program in **0.52 s** and
the generic program in **0.67 s**. It also produced the smallest binaries
and used the least peak build memory in both comparisons.

The harness pinned all six compilers to one logical CPU and recorded the
minimum time for each operation over up to three runs. It stops after two
for slow operations. Lower times are better.

| Compiler | Ordinary build | Generic build | Ordinary run | Generic run |
|---|---:|---:|---:|---:|
| Plenty 0.9.18 | 0.52 s | 0.67 s | 0.6 ms | 0.5 ms |
| C++ Clang 23.1.6 | 0.64 s | 1.00 s | 1.1 ms | 1.0 ms |
| Zig 0.16.0 | 1.85 s | 1.90 s | 0.8 ms | 0.8 ms |
| Rust 1.100.1 | 1.91 s | 2.52 s | 0.9 ms | 1.0 ms |
| C++ GCC 16.2.1 | 3.51 s | 4.18 s | 1.0 ms | 1.0 ms |
| Go 1.27.5 | 4.21 s | 4.94 s | 0.9 ms | 0.9 ms |

Run times include process startup and are too short to judge generated code
quality. The Go adapter discards the computed sum, so the optimizer may
remove work. For longer-running programs, see the
[Benchmarks Game suite](benchmarks-game.md).

## Plenty compilation speedup

Divide each compiler's build time by Plenty's build time for the same
workload. For example, Clang took 1.00 / 0.67 ≈ 1.49 times as long to
build the generic program. These ratios depend on the machine, compiler
versions and build flags used by each adapter.

| Compared with | Ordinary | Generic |
|---|---:|---:|
| C++ Clang | 1.23× | 1.49× |
| Zig | 3.56× | 2.84× |
| Rust | 3.67× | 3.76× |
| C++ GCC | 6.75× | 6.24× |
| Go | 8.10× | 7.37× |

## Reproduce the comparison

On Linux, use a checkout of `../compiler-benchmark` that includes the
Plenty adapter. Put `taskset`, `uv`, a release build of `plenty`, `rustc`,
`zig`, `go`, `clang++` and `g++` on `PATH`. The Plenty adapter passes
`--no-cache` to each build.

From the Plenty repository, run `just compiler-benchmark`. To use a different
checkout, run `just compiler-benchmark /path/to/compiler-benchmark`.
The equivalent command from the harness directory is

```sh
taskset -c 0 uv run --no-project --with psutil --with prettytable \
  python ./cbench \
  --languages Plenty,Rust:rustc,Zig:zig,Go:go,C++ \
  --fc 100 --fd 100 --rc 3 --progress none --ops build,run
```

In the `Total=Build+Run` column, the top line shows ordinary functions and
the bottom line shows generics. Multiply each component in µs per function
by 10 to get milliseconds for the whole program. For example, Plenty's
`52=52+0.06` gives 520 ms to build and 0.6 ms to run. The harness rounds
each component and the total separately.
