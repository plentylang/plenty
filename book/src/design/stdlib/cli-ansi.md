# `std.cli.ansi`

Use `std.cli.ansi(text)` to attach terminal styling to a string. The same
constructor is available as `ansi` from the `std.cli.ansi` module, alongside
`AnsiText`, `Color`, and `Mode`.

```plenty
import std.cli
from std.cli.ansi import Mode
from std.fmt import FormatError

def main() -> Result[(), IoError | FormatError]:
    status = std.cli.ansi("Ready", mode=Mode.Never).blue().bold()
    print(status)?
    Ok(())
```
```output
Ready
```

## Styling

`ansi(text: str, mode: Mode = Mode.Auto) -> AnsiText` retains the string.
Construction and styling share its immutable storage and allocate no text.
Style methods return a new value and can be chained.

| Operation | Methods |
|---|---|
| Foreground | `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, and their `bright_` variants |
| Background | The same names prefixed with `on_`, such as `on_blue` and `on_bright_black` |
| Dynamic color | `color(Color)` and `on_color(Color)`. Use a named variant such as `Color.BrightBlue`, `Color.Indexed(u8)`, or `Color.Rgb(u8, u8, u8)` |
| Indexed and RGB shorthand | `ansi_color(index)`, `on_ansi_color(index)`, `truecolor(red, green, blue)`, `on_truecolor(red, green, blue)`. Each argument is a `u8` |
| Attributes | `bold`, `dimmed`, `italic`, `underline`, `blink`, `reversed`, `hidden`, `strikethrough` |
| Clear or inspect | `clear()` and `normal()` remove all styling and retain the mode. `is_plain()` checks whether any styling is set |

Each new foreground or background replaces the previous color in that slot.
Attributes accumulate, and applying one twice has the same effect as applying
it once. `purple` aliases `magenta`, including bright and background forms.
`reverse` aliases `reversed`.

## Color policy

The mode controls whether rendering adds ANSI escapes.

- `Mode.Auto` honors `CLICOLOR_FORCE` when it is present and differs from `0`.
  Otherwise, the presence of `NO_COLOR` or `CLICOLOR=0` disables styling.
  Without these overrides, styling requires a terminal on standard output.
- `Mode.Always` emits styling even for redirected output. `Mode.Never`
  emits the original text verbatim.
- RGB styles emit 24-bit colors when `COLORTERM` is `truecolor` or `24bit`.
  Otherwise, they use the nearest of the 16 xterm palette colors. Indexed
  colors always use the supplied 256-color index when styling is enabled.

Automatic detection targets standard output. On Windows, the runtime enables
virtual-terminal processing on the stdout console while preserving its existing
flags. If a console cannot enable it, automatic mode writes plain text. Windows
PTYs recognized as terminals can use ANSI directly. Forced output attempts to
enable console processing and emits escapes even when the attempt fails.

## Text and formatting

`as_str() -> str` returns the original string with shared immutable storage.
Use it for existing `str` APIs. For a function that lends back an `&str`,
bind the result to a local and borrow that local. `AnsiText` has its own type
because it stores both the string and its style.

`print(value)` and ordinary f-string fields use the display hook. A field
that uses this hook rejects a format spec such as `{value:>10}` or
`{value:.6}` at compile time. Apply the spec to `value.as_str()` and style
the resulting string when you need both layout and color.
`value.to_string(max_bytes)` collects the same output, including any escape
bytes, within the supplied byte budget. It returns `FormatError.LimitExceeded`
if the output would exceed the budget. Display checks the complete
encoded size against the caller's remaining byte budget before writing
any of the styled value. It allocates a temporary buffer for the opening
escape sequence with a 64-byte limit. Allocation errors from that buffer
and environment lookups are reported through `FormatError.Allocation`.
A writer error can still leave partial output.
Absent or invalid UTF-8 environment values are treated as unset.

Styled output ends with a full SGR reset. When input contains an existing
`ESC[0m` sequence, the renderer reapplies the outer style after that reset.
The original string is preserved verbatim by `as_str()` and disabled
rendering, including any escape characters it already contains.

## Acknowledgements

- [colored 3.1.1](https://docs.rs/colored/3.1.1/colored/) (MPL-2.0) is the
  model for the chaining API, terminal policy, and RGB fallback palette.
