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

Execution begins at the `main` function. Indentation controls block scope.

The example at the top of the page with `def main` was a complete runnable
program as you saw. Most of the code examples in this documentation are like
that. I recommend copying and running them yourself, and modifying them to
explore the language in more depth.

## The `print` statement

You’ll use `print` often. It’s a quick way to see what values your program is
working with while you debug it.

Printing can fail. If Plenty can’t write the output, `print` returns an
`IoError`. The `?` after each call returns that error from `main` if printing
fails. See [Absence and failure](../03-absence/index.md) for how to handle errors.
