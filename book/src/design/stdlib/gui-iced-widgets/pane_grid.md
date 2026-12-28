# PaneGrid

![iced PaneGrid showing Contents and Reading pane](screenshots/pane_grid.png)

Start a two-pane split with `pane_grid(side_by_side, first_percent)`, add exactly two children, then call `end()`. The first child is on the left when side by side, or on top otherwise. Give it 1–99 percent of the split. Each pane can contain a group or another split.

Run `plenty run --bin pane_grid` from `examples/gui/iced_widgets`. **Toggle width** changes the first pane’s share in the Plenty model.

For a draggable divider in `run_desktop`, open
`frame.split(id, axis, ratio, minimum=50u16)?` with two children. Use
`iced.Split.Columns` for left and right or `iced.Split.Rows` for top and bottom.
The nonzero `u64` ID shares the control namespace. The `f32` ratio is the
first pane's share of this split, from 0 to 1 inclusive. The minimum in
logical pixels applies to each pane when space permits. A directly nested
split can raise the minimum on its own side to fit its children. The divider
shares space equally if both minima cannot fit. A zero minimum or
invalid ratio returns `InvalidArgument`.

The resize cursor and widened grab area belong to the divider. Store the
proposed `DesktopEvent.Resized(id, ratio)` in the model and supply it on
the next view. Give nested splits separate IDs and ratios, as in the
[history example](viewport.md).

```plenty build
{{#include ../../../../../examples/gui/iced_widgets/src/pane_grid.plenty}}
```
