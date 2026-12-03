# Style terminal text

Wrap a string with `std.cli.ansi` before applying styles. Use the default mode
in command-line tools so a terminal can show color and redirected output stays
plain. This example uses `Mode.Never` so its output is the same in a terminal
and in the example runner.

```plenty
import std.cli
from std.cli.ansi import Mode
from std.fmt import FormatError

def bracketed(text: &strview) -> Result[str, AllocError]:
    f"[{text}]"

def main() -> Result[(), IoError | FormatError | AllocError]:
    status = std.cli.ansi("Ready", mode=Mode.Never).green().bold()
    print(status)?
    print(bracketed(status.as_str())?)?
    Ok(())
```
```output
Ready
[Ready]
```

Pass the styled value to `print` to apply the output policy. Call `as_str()`
to pass the original string to other text APIs. See
[`std.cli.ansi`](../../design/stdlib/cli-ansi.md) for color choices,
environment overrides, and collecting styled output into a string.
