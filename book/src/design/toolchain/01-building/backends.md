# LLVM and GCC backends

Plenty generates machine code with Cranelift by default. Two experimental
backends compile a single file through Clang or GCC instead. Use them to compare
generated code and run time. Builds take longer because they run an external
compiler and bypass the [compile cache](../02-architecture/cache.md). For a worked example, see
[Compile with LLVM or GCC](../../../tutorial/13-using-the-compiler/compile-with-llvm-or-gcc.md).

## Prerequisites

Both backends require Linux on x86-64. They are included in the compiler, so
Plenty needs no special build.

| Backend | Compiler on `PATH` | Minimum version |
|---|---|---|
| `llvm` | `clang` | Clang 15; Clang 14 rejects the generated LLVM IR |
| `gcc` | `gcc` | GCC 12, for its vector shuffle builtin |

The command must be named exactly `clang` or `gcc`; a versioned name such as
`clang-18` is not found. Both backends also need the
[linking prerequisites](installing.md#requirements): Plenty links the final
executable with `cc`, even when Clang compiles the code.

Install both compilers and the linking prerequisites:

```sh
# Debian 13, Ubuntu 24.04
sudo apt-get update && sudo apt-get install gcc libc6-dev clang

# Fedora
sudo dnf install gcc clang

# Arch Linux
sudo pacman -Syu --needed gcc clang
```

Some older distributions package a compiler below the minimum:

| Distribution | Default versions | Alternative |
|---|---|---|
| Debian 12 | GCC 12, Clang 14 | For LLVM, install `clang-15` and put a `clang` link to it on `PATH` |
| AlmaLinux 8 | GCC 8.5, Clang 22 | Use the LLVM backend, or put a newer `gcc` on `PATH` |

Check what Plenty will run:

```sh
clang --version
gcc --version
cc --version
```

## Choosing a backend

`--backend` accepts `cranelift`, `llvm` or `gcc`. `--llvm` is shorthand for
`--backend llvm`. `plenty` and `plentyc` accept the same options.

| Command | Result |
|---|---|
| `plenty --backend llvm hello.plenty` | Compile with Clang and run |
| `plenty --backend gcc hello.plenty` | Compile with GCC and run |
| `plenty --backend llvm --compile hello.plenty -o hello` | Native executable |
| `plenty --backend gcc --emit-object hello.plenty -o hello.o` | Relocatable [application object](linking.md#external-build-systems) including Plenty data |

These options combine with either backend:

| Option | Effect |
|---|---|
| `--fast-compile` | Compile with `-O0`; the default is `-O2` |
| `--verbose` | Print the Clang or GCC command and the link command |
| `--timings` | Print the time spent in each build phase |
| `--linker PATH` | Select the final [link driver](linking.md); it does not change which compiler the backend runs |

## Inspecting generated code

These commands write the code passed to Clang or GCC, before optimization.
They need neither compiler installed. Use `-o -` for standard output.

| Command | Result |
|---|---|
| `plenty --emit-llvm hello.plenty -o hello.ll` | LLVM IR |
| `plenty --emit-c hello.plenty -o hello.c` | GNU C |

Check the files with `opt -passes=verify -disable-output hello.ll` or
`gcc -std=gnu11 -fsyntax-only hello.c`. They refer to data in a separate object,
so they do not link on their own. Use `--emit-object` to get code and data
together. For Cranelift IR and assembly, use [`--dump`](../02-architecture/dump.md).

## Limits

Use Cranelift for:

- packages: `plenty build`, `run`, `test` and `script` do not accept `--backend`,
  and the backends reject `--package-graph`
- [application distributions](distributions.md) (`--dist`), libraries and
  `--executable-exports`
- [CPU levels](linking.md#cpu-levels) above `x86-64`
- `--test-hooks`, `--fuzz` and `--dump`

Instruction coverage is partial. An unsupported operation stops the build with
an error; Plenty does not retry with Cranelift. Tail calls may consume stack.

For [checked serialization](../../stdlib/serial.md), Plenty reads frame sizes
from the compiler's `-fstack-usage` report. Missing or unbounded measurements
stop the build.

## Troubleshooting

| Message | Fix |
|---|---|
| `LLVM backend requires clang on PATH` or `GCC backend requires gcc on PATH` | Install the compiler, or add its unversioned command to `PATH` |
| `LLVM compilation failed` with `expected type` | Upgrade to Clang 15 or later |
| `external backend requires Linux x86-64` | Use Cranelift on this platform |
| `external backend requires baseline CPU and excludes ...` | Remove the listed option or use Cranelift |
