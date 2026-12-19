# Split a program into modules

An import names a source file without executing it. Modules contain declarations
and imports; execution starts at the application's `main`. Names are private to
their module unless marked `pub`.

Save this companion file as `geometry.plenty`:

```plenty-file geometry.plenty
pub class Point:
    pub x: i64
    pub y: i64

    pub def squared_length(self) -> Result[i64, OverflowError[i64]]:
        Ok(self.x * self.x + self.y * self.y)

pub def make_point() -> Point:
    Point(3, 4)
```

Save the application beside it, for example as `main.plenty`:

```plenty
import geometry
from geometry import Point as Position

def main() -> Result[(), IoError | OverflowError[i64]]:
    point: Position = geometry.make_point()
    print(point.squared_length()?)?
    print(point.x)?
    Ok(())
```

```output
25
3
```

`import geometry` makes declarations reachable through `geometry.Name`.
`from geometry import Point as Position` binds just that type under a local name.
You can also write `import geometry as geo`, then use `geo.Point`. Aliases refer
to the same declaration. Two modules may each define `Point`; those are distinct
types.

When trying out a calculation, you can import a helper right where you need it.
Here both names are available only inside the branch.

```plenty
def main() -> Result[(), IoError]:
    count = 12
    if count > 0:
        from std.math import min as smaller
        type Count = i64
        shown: Count = smaller(count, 10)
        print(shown)?
    Ok(())
```

```output
10
```

Move the import to module scope if several functions need it. Either way,
Plenty checks the imported module at compile time.

Imports are absolute. `import tools.geometry` reads `tools/geometry.plenty`
under the source root. Directories provide namespaces and need no `__init__`
file. The root defaults to the entry file's directory. If the entry file is
deeper in the tree, select the root explicitly:

```sh
plenty --module-root src src/app/main.plenty
plenty --module-root src --compile src/app/main.plenty -o app
plenty --module-root src --check-module src/tools/geometry.plenty
```

`--check` checks a complete application and requires `main`. `--check-module`
checks a library and its imports without that requirement.

Checks also report an `unused-import` warning when an imported name or alias
has no use in its module. A type annotation such as `point: Position` counts as
a use. Remove imports you no longer need, but retain one that intentionally
includes another module in checking: deleting it can reduce validation coverage.
Warnings do not fail the check; see the [warning contract](../../design/toolchain/01-building/warnings.md#unused-import).
