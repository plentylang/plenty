# Windowed counters and a command picker

Which part of a click changes the model? Try the two complete source packages
`examples/gui/iced_counter` and `examples/gui/egui_counter` with the
[GUI build instructions](../../design/stdlib/gui-build.md). Each defines a
Plenty `State` with an integer field, provides a factory, and propagates the
result of `run` from `main`. The iced example passes `create`, `view`, and `update` to `run`. The egui
example passes ordinary functions to `run(create=create, draw=draw)`; the
toolkit borrows the driver while Plenty owns the state.

**Retained:** read `iced_counter/src/main.plenty`. The shared `view` loan
submits a label and two buttons with distinct action IDs. A click calls
`update` with an exclusive loan: only this callback changes the model. The
new view reflects the new count. Try `plenty run -- --headless 1 1 2`: these
actions produce `Count: 0`, `1`, `2`, `0`. The teaching counter deliberately
reports `LimitExceeded` at a million instead of wrapping or ignoring input.

Try wrapping the counter’s entire column in a
[themer](../../design/stdlib/gui-iced-widgets/themer.md). Open it with
`frame.themer(True)?` before the column and close it with another
`frame.end()?` after the column. Run the window to see the dark background
extend to all four edges.

For equal-width digits, replace `frame.text(&label)?` with
`frame.styled_text(&label, iced.Typography.Body, family=iced.FontFamily.Monospace)?`.
To choose a specific installed family, try
`family=iced.FontFamily.Named("DejaVu Sans Mono")`.
The other labels keep their default font. Restart the app after installing
a family so the renderer can discover it at startup.

**Immediate:** read `egui_counter/src/main.plenty`. `draw` has the exclusive
loan. The order here is the interaction order:

```plenty fragment
if ui.button(&"Increment")?:
    state.increment().map_error(count_limit)?
if ui.button(&"Reset")?:
    state.count = 0
label = f"Count: {state.count}".map_error(egui.allocation)?
ui.label(&label)
```

`?` separates a failed button call from a successful call with no click.
`plenty run -- --headless 20,15 20,15 20,36` feeds real pointer events to
egui and prints the painted labels. The same value appears on several frames:
redrawing is not another click. In either package `plenty run` without the
headless arguments opens the native window on your own display. The runners
read all process arguments themselves: passing a filename instead of
`--headless` returns an error, not a window for that file. Never store
a frame/UI token for a later callback.

## Filtering commands as you type

Run `plenty run` in `examples/gui/egui_command_picker` using the same
[source setup](../../design/stdlib/gui-build.md). Click the field and type
`file`: only **Open file** and **Save file** remain. Press Enter without modifiers to display
**Selected: Open file**. Nothing is executed. A case-sensitive substring
filter and the original command order make the first match predictable;
submitting an empty result leaves the previous selection alone.

```plenty fragment
mut select = ui.text_edit(1u64, &mut state.query)?
for command in &state.commands:
    if state.query in *command:
        ui.label(command)?
        if select:
            state.selected = *command
            select = False
```

The edit, filter and selection all happen in `draw`. The field always has
ID `1u64`, whether four commands match or none. The toolkit remembers where
you were typing; the string in `State` is the source of truth. There is no
second filtered list to allocate and synchronize. `?` propagates a rejected
edit; it does not overwrite the query with an empty string. See the
[single-line editing contract](../../design/stdlib/gui-egui.md#editing-a-single-line).

## A retained command picker

![The iced command picker with four available commands](screenshots/iced_command_picker.png)

Run `plenty run` in `examples/gui/iced_command_picker`. Type **file** and click
**Save file**. Now type a query with no matches: the rows disappear but
**Selected: Save file** remains. Selecting a command records its name; it never executes it.

The field sends a `TextChanged` event. Only `update` changes the query or selection;
`view` derives the matching buttons without storing another list. Each command
keeps its action ID when other rows disappear. To try the same transitions
without a window, run `plenty run -- --headless 1:file 4 1:zzz`.

```plenty build
{{#include ../../../../examples/gui/iced_command_picker/src/main.plenty}}
```

## Background loads

Run `plenty run` in `examples/gui/iced_workers`. Click **Load**, then
**Increment** and scroll before the answer arrives. Leave the mouse alone.
The page changes when the worker finishes. **Fail** simulates a failed
request. Try **Load** again, or click **Replace** while a failure is pending.
The faster replacement wins even when the earlier failure arrives last.

Create the pool in `main` so startup errors reach the caller and the owner
outlives the window. Move a submitter and a reply channel into
[`run_desktop`](../../design/stdlib/gui-iced.md#desktop-applications).
A successful submission reserves one of three reply slots. Count old
requests until their replies arrive, even after replacing them.

The worker sleeps to stand in for slow I/O. It sends once without waiting,
then calls `iced.wake()`. One wake can cover several replies. Drain the
bounded inbox and compare generations **before** clearing the busy flag.
Only a current success replaces the displayed page. When the window
closes, the inbox can disconnect and the pool joins its remaining jobs
outside the loop. A real network request also needs a deadline or cancellation.

To replay the failure, replacement and counter click without a window, run
`plenty run -- --headless 2 4 3 wait wait`. For a larger model see
[keyed viewports](../../design/stdlib/gui-iced-widgets/viewport.md).
For a photo feed, decode previews on the worker. Use [image_fill](../../design/stdlib/gui-iced-widgets/image.md) in each visible row so the photo follows the column width. Include the preview height in your scrolling estimates.

```plenty build
{{#include ../../../../examples/gui/iced_workers/src/main.plenty}}
```
