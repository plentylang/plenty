# Build a package with dependencies

A package is a directory with a `plenty.toml` manifest and sources under
`src/`. Run `plenty new hello` for an executable package or
`plenty new shapes --lib` for a library; both also run `git init` when not
already inside a Git repository.

Here is a library package in `shapes/`:

```toml project-file shapes/plenty.toml
manifest-version = 1

[package]
name = "shapes"
version = "0.1.0"
```

`src/lib.plenty` is the library root that other packages import:

```plenty project-file shapes/src/lib.plenty
pub class Square:
    pub side: i64

    pub def area(self) -> Result[i64, OverflowError[i64]]:
        Ok(self.side * self.side)
```

An application beside it declares the library under `[dependencies]`. The key
is the import name, and `path` is relative to this manifest:

```toml project-file app/plenty.toml
manifest-version = 1

[package]
name = "app"
version = "0.1.0"

[dependencies]
geometry = { path = "../shapes" }
```

`src/main.plenty` builds an executable named after the package; other files
under `src/` are local modules:

```plenty project-file app/src/main.plenty
import geometry
from report import show

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    square = geometry.Square(4)
    show(square.area()?)
```

```plenty project-file app/src/report.plenty
pub def show(area: i64) -> Result[(), IoError]:
    print("area:")?
    print(area)?
    Ok(())
```

## Build and run

Run `plenty run` anywhere inside `app/`:

```sh plenty-project app
plenty run
```

```output
area:
16
```

- `plenty run` compiles an optimized binary to `target/optimized/app` and runs
  it; pass program arguments after `--` (`plenty run -- a b`). Unchanged
  rebuilds report `Fresh` and reuse the executable.
- Use `--fast-compile` (`target/fast-compile/`) for quicker edit-run cycles in
  large projects; runtime checks stay enabled, while measurements should use
  the default optimized build. See [CPU levels](../../design/toolchain/01-building/linking.md#cpu-levels)
  for target CPU options.
- The first build writes `plenty.lock`. Commit it with `plenty.toml`, and pass
  `--locked` in CI to fail if the lockfile would change.
- Related packages can share one lockfile and `target/` in a
  [workspace](../../design/toolchain/01-building/packages.md#workspaces).

## Git dependencies and updates

Dependencies can come from a Git tag or commit (for example, the official
[time-zone package](../../design/stdlib/time.md#civil-time-and-time-zones)):

```toml
[dependencies]
tz = { git = "https://github.com/plentylang/tz.git", tag = "v0.3.0", version = "0.3.0" }
```

Or add dependencies with the CLI, which updates `plenty.toml` and `plenty.lock`:

```text
plenty add geometry --path ../shapes
plenty add tz --git https://github.com/plentylang/tz.git --tag v0.3.0
```

Git dependencies are fetched into `.pkg/` and pinned by commit in `plenty.lock`
until you run `plenty update`. Different dependency branches may pin different
versions of a library (different instances have distinct types even when their
names match). Inspect the graph and update specific edges with:

```text
plenty graph --duplicates
plenty graph --why codec
plenty update geometry
plenty update geometry/codec
```

See [packages and targeted updates](../../design/toolchain/01-building/packages.md#targeted-updates)
for lockfile rules, edge resolution, and Git-path boundaries.

Dependency names are private to the package that declares them: `app` cannot
import `shapes`'s dependencies unless `app` declares them too, and a local
module cannot shadow a dependency name. Submodules inside a dependency are
reached as `import geometry.circles` unless the library root already defines
`circles` (see [modules and imports](../../design/language/02-source/modules.md)).

## Integration tests and checks

Programs in `tests/` are integration tests; each imports the package's library
by package name and passes on exit status `0`:

```plenty project-file shapes/tests/area.plenty
from shapes import Square

def main() -> Result[i32, OverflowError[i64]]:
    if Square(3).area()? == 9:
        Ok(0i32)
    else:
        Ok(1i32)
```

```sh plenty-project shapes
plenty test
```

```output
running 1 test
test area ... ok

test result: ok. 1 passed; 0 failed
```

See [Write tests with std.test](18-standard-test.md) for test functions and
assertions. Useful package commands:

- [`plenty fmt --diff`](../../design/toolchain/01-building/formatting.md)
  previews formatting changes. Use `plenty fmt` to apply them or
  `plenty fmt --check` to check formatting in CI.
- `plenty check` type-checks all targets without linking (add `--tests` to
  check `tests/` too) and warns about unimported files under `src/`. Put
  non-source fixtures and [`include_str`/`include_bytes`](../../design/toolchain/01-building/packages.md#included-files)
  assets outside `src/` (for example, in `data/`).
- `plenty build --timings` reports compile and link times; `plenty clean`
  removes `target/`. Single files run directly with `plenty FILE` (or `plentyc`
  for the standalone compiler).
