# Compile with LLVM or GCC

Plenty generates machine code with Cranelift, which compiles quickly. On Linux
x86-64 you can compile a single file through Clang (LLVM) or GCC instead. These
backends are experimental. Try them on a program that spends most of its time
calculating, where a different optimizer may produce faster code.

Save this as `collatz.plenty`. It finds the starting number below one million
that takes the most steps to reach 1:

```plenty
def steps(start: i64) -> Result[i64, OverflowError[i64]]:
    mut n = start
    mut count = 0
    while n != 1:
        n = n // 2 if n % 2 == 0 else 3 * n + 1
        count += 1
    Ok(count)

def main() -> Result[(), IoError | OverflowError[i64]]:
    mut best = 1
    mut longest = 0
    for start in range(1, 1_000_000):
        count = steps(start)?
        if count > longest:
            best = start
            longest = count
    print(best, longest)?
    Ok(())
```

```output
837799 524
```

## Install a compiler

You need Clang 15 or later for LLVM, or GCC 12 or later. On Debian 13 or
Ubuntu 24.04, this installs both:

```sh
sudo apt-get update && sudo apt-get install gcc libc6-dev clang
```

See [prerequisites](../../design/toolchain/01-building/backends.md#prerequisites)
for other distributions.

## Choose a backend

Add `--backend` when you run the file:

```sh
plenty --backend llvm collatz.plenty
plenty --backend gcc collatz.plenty
```

The program prints the same answer each time. The backend changes the machine
code, not the language rules: overflow in `steps` is still returned as an error.

## Compare run times

Build one executable per backend, so that you time the program without its
compilation:

```sh
plenty --compile collatz.plenty -o collatz-cranelift
plenty --backend llvm --compile collatz.plenty -o collatz-llvm
plenty --backend gcc --compile collatz.plenty -o collatz-gcc

time ./collatz-cranelift
time ./collatz-llvm
time ./collatz-gcc
```

Run each one several times. The fastest backend depends on the program and the
machine, and the difference may be small. Programs that mostly wait for files or
the network gain little from a different backend.

LLVM and GCC builds take longer and are not cached. Keep the default while you
edit, and measure before choosing another backend for a finished program.

## Read the generated code

You can write out the code Plenty passes to each compiler, without installing
either one:

```sh
plenty --emit-llvm collatz.plenty -o collatz.ll
plenty --emit-c collatz.plenty -o collatz.c
```

Search either file for `steps` to find the function.

The backends compile single files, not [packages](../07-modules/16-packages.md),
and stop with an error on an operation they do not support. See
[LLVM and GCC backends](../../design/toolchain/01-building/backends.md) for all
options and limits.
