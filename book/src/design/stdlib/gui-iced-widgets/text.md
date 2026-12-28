# Text

![iced Text example window](screenshots/text.png)

A text node can be the whole view. This one shows **Ready**. With no buttons there are no valid actions, so the application omits `update`.

`frame.styled_text(&caption, style, tone=iced.Tone.Normal, family=iced.FontFamily.SansSerif)?` borrows the same
bounded string. Choose `iced.Typography.Title` (28, bold), `Heading` (20,
semibold), `Body` (16) or `Metadata` (13). The active theme supplies
`iced.Tone.Normal`, `Primary`, `Muted`, `Success` and `Error`. Include a text
cue such as **Load failed** alongside the color.

Choose a generic family for each label with `family=iced.FontFamily.Monospace`,
for example. The other choices are `SansSerif` (default), `Serif`, `Cursive`
and `Fantasy`. The system resolves each family to a font. Two choices can
look alike when fonts are unavailable. Size, weight and tone are independent
of the family.

Use `iced.FontFamily.Named("DejaVu Sans")` for an installed family. The
renderer may fall back when a family or glyph is missing. On Linux, startup
also checks the `fonts` subdirectories of absolute `XDG_DATA_HOME` and
`XDG_DATA_DIRS` entries for desktop exports. Setting `FONTCONFIG_FILE`
disables that extra search.

A name must
contain a non-whitespace character, contain no control characters and fit
in 256 UTF-8 bytes. Each use counts toward the frame text budget. iced
requires names to live for the process lifetime, so the binding shares each
distinct name and accepts up to 4,096 per process. Use a fixed set of family
names or a bounded font catalogue.

From `examples/gui/iced_widgets`, run `plenty run --bin text`.

```plenty build
{{#include ../../../../../examples/gui/iced_widgets/src/text.plenty}}
```
