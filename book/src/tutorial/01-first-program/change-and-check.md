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

On Linux x86-64 with Clang installed, you can also try
`plenty --llvm hello.plenty`. The [experimental LLVM backend](../../design/toolchain/01-building/linking.md#experimental-llvm-backend)
supports a subset of programs. To see the LLVM instructions without running
the program, use `plenty --emit-llvm hello.plenty -o hello.ll`. This step
needs no Clang installation. The lessons use the default Cranelift backend.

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
