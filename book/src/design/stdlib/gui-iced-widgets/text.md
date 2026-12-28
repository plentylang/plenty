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

From `examples/gui/iced_widgets`, run `plenty run --bin text`.

```plenty build
{{#include ../../../../../examples/gui/iced_widgets/src/text.plenty}}
```
