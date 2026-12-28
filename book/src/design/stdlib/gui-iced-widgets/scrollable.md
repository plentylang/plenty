# Scrollable

![iced Scrollable example window](screenshots/scrollable.png)

Use `frame.scrollable(height)?` for a fixed `u16` height, including 65535.
Use `frame.scrollable_fill()?` in a bounded column to give the feed the
space left after the header and footer are measured. A wrapping footer
therefore shrinks the feed, and a short feed keeps the footer at the bottom.
Both forms take one child, often a column, and close with `end()`.

For measured rows, stable reading positions and commands, use a
[keyed viewport](viewport.md).

From `examples/gui/iced_widgets`, run `plenty run --bin scrollable`.

```plenty build
{{#include ../../../../../examples/gui/iced_widgets/src/scrollable.plenty}}
```
