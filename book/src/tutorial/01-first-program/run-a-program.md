# Run a program

Save this as `hello.plenty` (or `hello.p`; both extensions work):

```plenty
def main() -> Result[(), IoError]:
    print("Hello, Plenty!")?
    print(6 * 7)?
    Ok(())
```

```output
Hello, Plenty!
42
```

In your shell, in the directory where you saved the file, run:

```sh
plenty hello.plenty
```

A run compiles your file to a native executable and then runs it. If your shell
cannot find `plenty`, follow [Setting up](../00-setting-up.md) first.
Plenty [caches compiled code](../../design/toolchain/02-architecture/cache.md#single-file-executables)
automatically so new runs will skip compiling if nothing changed.

On Unix, you can put `#!/usr/bin/env plenty` before the first line, then run:

```sh
chmod +x hello.plenty
./hello.plenty
```

Execution begins at `main`; indentation controls block scope. Most code
examples in this book are complete runnable programs — copy, run, and modify
them to explore.

## Printing and errors

`print` writes values to standard output and returns `Result[(), IoError]`.
The `?` after each call returns any I/O error from `main`; see
[Absence and failure](../03-absence/index.md) for handling errors.
