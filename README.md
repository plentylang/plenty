# Plenty

Plenty is a statically typed language with Python-inspired syntax that compiles to native code.
It draws inspiration from:

- Python (syntax and standard library)
- Rust (safety)
- Zig (allocation)
- Erlang (concurrency)
- Go (interfaces)
- D (fast compilation)

## Install Plenty

**Linux x86_64 (glibc 2.28 or later) and Apple Silicon macOS** use the same shell installer.

```sh
curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL https://github.com/plentylang/plenty-manager/releases/latest/download/install.sh | sh
```

On **Windows x64**, download and run [plenty-manager-init.exe](https://github.com/plentylang/plenty-manager/releases/latest/download/plenty-manager-init.exe).

Add the directory printed by setup to your `PATH`. In a terminal with the updated
`PATH`, install the stable compiler and check its version.

```sh
plenty-manager update
plenty --version
```

For linker prerequisites and the ARM64 Linux compiler archive, see [Setting up](book/src/tutorial/00-setting-up.md).

## Documentation

- [Install Plenty](book/src/design/toolchain/01-building/installing.md) and [Learn Plenty](book/src/tutorial/index.md)
- [Language and standard library reference](book/src/design/index.md)
- [Development workflow](book/src/development/workflow.md) and [backlog](book/src/backlog.md)
- [Online documentation](https://plentylang.org/docs/) and [current development documentation](https://plentylang.org/docs/dev/)

## Demo

Here's a small word counter:

```python
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    text = "small language big ideas small programs"
    mut counts: dict[str, i64] = {}?
    for word in text.split()?:
        *counts.get_or_insert(word, 0)? += 1
    print(counts)?
    Ok(())
```

- Bindings are immutable unless declared `mut`.
- `get_or_insert` looks up each word once and lends its count. The `*` lets us update it in place.
- `?` propagates allocation and I/O failures. The checked increment can also
  return `OverflowError[i64]`, so `main` declares all three errors.

Save it as `main.plenty` and compile a native executable:

```sh
plenty --compile main.plenty --release -o main
./main
```

Output:

```text
{"small": 2, "language": 1, "big": 1, "ideas": 1, "programs": 1}
```

Or run it directly in script mode:

```sh
plenty script main.plenty
```

Script mode caches the compiled executable for fast subsequent runs.
For an executable script, add `#!/usr/bin/env -S plenty script` as the first
line of `main.plenty`, then run:

```sh
chmod +x main.plenty
./main.plenty
```

Edit and run again; Plenty recompiles when needed.

## License

Plenty is licensed under either of [Apache License, Version 2.0](LICENSE-APACHE)
or [MIT license](LICENSE-MIT), at your option.
