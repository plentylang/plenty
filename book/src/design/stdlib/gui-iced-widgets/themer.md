# Themer

![iced Themer example window](screenshots/themer.png)

Apply iced’s built-in dark (`True`) or light (`False`) theme to one subtree. The theme supplies the background and the colors for plain and styled text.
Put a [container](container.md) inside the group to include padding in that
background. Close each group with `end()`. Siblings keep their enclosing theme.

From `examples/gui/iced_widgets`, run `plenty run --bin themer`.

```plenty build
{{#include ../../../../../examples/gui/iced_widgets/src/themer.plenty}}
```
