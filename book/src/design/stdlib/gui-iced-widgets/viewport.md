# Keyed viewport and virtual lists

With [`run_desktop`](../gui-iced.md#desktop-applications), open
`frame.viewport(id, before=0.0f32, after=0.0f32)?` in a bounded parent.
This fills the available width and height. For each submitted row open
`frame.item(key)?`, add one or more children and call `frame.end()?`.
The row stacks its children without added spacing. End the viewport too.

IDs and keys are nonzero `u64` values. A viewport ID shares the control
namespace. Item keys must be unique within their viewport. Keep a post's
key and button action tied to the record as its position changes. A
duplicate or zero identifier returns `InvalidArgument`. A misplaced or
empty item returns `InvalidLayout`.

## Measurements and commands

`DesktopEvent.Scrolled(id, port)` supplies an owned `iced.Viewport` on
initial layout and when measurements change, including after a resize.
When a viewport returns after being hidden, it reports its restored position
even if its dimensions match the last layout.

| Field | Meaning |
| --- | --- |
| `offset`, `width`, `height`, `content_height` | Vertical offset, visible dimensions and full logical height in `f32` pixels |
| `anchor`, `within` | First visible key and pixel offset into it, or key zero in omitted space |
| `rows` | A bounded `list[(u64, f32)]` of submitted keys and measured heights, in order |

The viewport preserves a submitted anchor across prepends, height changes and
column moves. If the key disappears it uses the absolute offset. Positions
are retained for up to 1,024 recently shown viewport IDs. To load another page
when `offset + height` approaches `content_height`, record the requested cursor
in the model and suppress duplicates.

From update call `iced.scroll_to(id, offset)?` (zero for the top) or
`iced.scroll_to_item(id, key, offset=0.0f32)?`. The last command for an ID
wins. Submit the target viewport and any target item in the resulting frame
or the run returns `InvalidArgument`. Layout limits scrolling to the actual
range. Commands outside update return `InvalidContext`. Omitted heights
and offsets must be finite and in 0–16,777,216 logical pixels. Measured
positions use iced's whole-pixel scroll translation.

## Windowing a long history

Run `plenty run` from `examples/gui/iced_history`. Each feed represents
1,000 posts. Click **Middle** and select a post. Drag a divider or return
to the top. Only the middle feed jumps.

Estimate unmeasured heights, then replace estimates with `port.rows`.
Pass the total height before and after the submitted slice as `before` and
`after`. These gaps give the scrollbar its full range without creating a
widget for each omitted post. For wrapped content, treat old measurements
as estimates after a width or scale change.

The example budgets 18 fixed nodes plus three per submitted record, at
most 26 records per feed (252 nodes total). On unusually tall displays
this cap can leave part of the window blank. The normal frame and caption
limits apply, including 4,096 bytes per caption. Measurement lists and
commands can report allocation failure through `IcedError`.

```plenty build
{{#include ../../../../../examples/gui/iced_history/src/main.plenty}}
```
