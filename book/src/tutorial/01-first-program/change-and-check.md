# Check a program and compile a binary executable

Change the greeting or calculation, then run the file again. Each run starts
a fresh process.

Use `plenty --check hello.plenty` to check syntax and types without
running the program. A check needs no linker. A run or native compilation needs
a `cc`-compatible linker driver installed.

To create an executable binary:

```sh
# Compile the program file "hello.plenty" and produce
# the binary executable "/tmp/hello-plenty"
plenty --compile hello.plenty -o /tmp/hello-plenty
# Now run the executable
/tmp/hello-plenty
```

The executable can run without Plenty installed, on a compatible host system.

The lessons use Cranelift. On Linux x86-64 you can also try the
[LLVM and GCC backends](../../design/toolchain/01-building/backends.md).
Run `plenty --backend gcc hello.plenty` with GCC 12 or later installed or
`plenty --backend llvm hello.plenty` with Clang 15 or later. To inspect the generated
code without either compiler, use `plenty --emit-c hello.plenty -o hello.c`
or `plenty --emit-llvm hello.plenty -o hello.ll`.

To ship an application directory instead:

```sh
plenty --compile hello.plenty --dist dist/hello
./dist/hello/hello
```

Choose a destination that does not already exist. Applications that require
optional native engines, such as those used by `std.dataframe` and `std.linalg`,
also get the exact libraries and packaged notices they need, without
development-machine lookup paths.

Parse and type errors prevent execution. A runtime error can happen after
earlier effects, such as printing. Use `--check` when you want feedback
without those effects, or `print(value)?` inside `main` to inspect a value.
