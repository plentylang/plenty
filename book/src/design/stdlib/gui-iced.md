# `std.gui.retained.iced`

Import `std.gui.retained.iced as iced` for a bounded retained-mode tree. See
[GUI source builds](gui-build.md) for setup and the counter package. Plenty
owns the model and event policy; iced supplies the window, layout, font
handling, event loop and software renderer.

## Widgets and layout

| Example | Call | Effect |
| --- | --- | --- |
| [Text](gui-iced-widgets/text.md) | `frame.text(&message)` | Displays borrowed text; no action. |
| [Button](gui-iced-widgets/button.md) | `frame.button(&caption, action)` | Sends a nonzero action ID on click. |
| [Row](gui-iced-widgets/row.md) | `frame.row()` … `frame.end()` | Arranges children from left to right. |
| [Column](gui-iced-widgets/column.md) | `frame.column()` … `frame.end()` | Stacks children from top to bottom. |

The [widget catalog](gui-iced-widgets.md) also covers selection controls, progress, spacing and layered layout.

Use `iced.run_events(create=create, view=view, update=update)` for value-bearing controls. Its update callback takes `(&mut State, iced.Event)`. Buttons and other action-only widgets deliver `Action(id)`; sliders deliver `SliderChanged(id, value)` and text inputs deliver `TextChanged(id, text)`. Use `iced.run` with a `u64` update for action-only views. It rejects value-bearing events.

## Desktop applications

`iced.run_desktop(state, view, update)` moves the initial model into the loop.
Create resources that have their own startup errors in `main`. The loop owns
and drops the model on return, including admission and setup failures.
The view has the same signature as for `run`. Pass an update function taking
`(&mut State, iced.DesktopEvent)` and returning `Result[(), iced.IcedError]`.
The [worker example](../../tutorial/special-purpose/gui-counters.md#background-loads)
keeps the executor in `main` and puts its submitter and reply channel in the model.

| DesktopEvent | When update runs |
| --- | --- |
| `Started` | Once before the first view. Start work or set timers here. |
| `Input(event)` | An ordinary `iced.Event` from a control. |
| `Wake` | One or more calls to `iced.wake()`. |
| `Timer(id)` | A monotonic deadline is due. |
| `KeyPressed(key)` | An identified key press, including events handled by focused controls. Auto-repeat is excluded. |
| `Resized(id, ratio)` | A [pane divider](gui-iced-widgets/pane_grid.md) moved. |
| `Scrolled(id, port)` | Initial layout or a change to a [keyed viewport](gui-iced-widgets/viewport.md). |

Only `run_desktop` delivers measurements and enables divider dragging.
In a view shared with `run` or `run_events`, keyed viewports scroll normally
and splits display the supplied ratios.

All callbacks run serially on the main thread. The desktop runner accepts the
same headless actions as `run_events` (`ID`, `ID:text`, `ID=value`). Add `wait` to
consume one wake or due timer, with a five-second timeout returning
`NativeFailure`. Headless snapshots have no layout or keyboard events.

### Workers and timers

`iced.wake() -> bool` is the worker-safe call. Publish a reply **before**
signalling. The signal has no payload and coalesces until dispatch. It returns
`False` outside a live desktop run, including after close. A successful signal
cannot guarantee delivery if the window closes. A worker never waits for a
callback. Drain with `recv_nowait()` in `Wake` and call `wake()` again if the
batch limit is reached. Reserve enough channel slots for all outstanding
replies and handle rejected submissions. Discard stale generations before
changing either data or busy status.

Call these functions from the desktop update with a nonzero `u64` ID. Timer
IDs have their own namespace. Each returns `Result[(), IcedError]`.

| Call | Effect |
| --- | --- |
| `iced.after(id, &delay)` | Deliver one event. Reuse an ID on each edit to debounce a search. |
| `iced.every(id, &interval)` | Deliver periodically, scheduling from delivery time. Missed intervals coalesce. Guard a slow operation with a busy flag. |
| `iced.cancel_timer(id)` | Remove the schedule. An absent ID succeeds. |

Both spans are positive [durations](time.md). Either schedule replaces the
previous one for that ID. A run holds at most 256 schedules and cancels them
on exit. Zero IDs or durations return `InvalidArgument`, excess schedules
return `LimitExceeded`, and setting a timer outside the loop returns
`InvalidContext`. The desktop loop uses one waiting thread for all deadlines
and wakes. Failure to start it returns `NativeFailure`.

### Window, keyboard and scale

Before entering any runner, the main thread can call these setup functions.
Each copies its input, returns `Result[(), IcedError]` and replaces any prior
setting of the same kind. Callbacks cannot change startup settings.

- `iced.window(&title, &app_id, width, height, min_width=1u16, min_height=1u16)`
  sets the title, X11 application class, initial size and minimum size. Without
  setup, the title is **Plenty iced** and the size is 480 × 280. Use nonempty
  strings without NUL, at most 4,096 UTF-8 bytes each. The minimum cannot
  exceed the initial size. Desktop grouping and minimum enforcement depend on
  the window manager.
- `iced.window_icon(pixels, width, height)` copies a borrowed `&[u8]` of
  exactly four RGBA bytes per pixel, at most 256 × 256. The desktop controls
  icon display.

Dimensions use positive `u16` logical pixels like the fixed widget dimensions
(icon sizes count source pixels). Invalid sizes or strings return
`InvalidArgument`, excess input returns `LimitExceeded`, and late setup
returns `InvalidContext`.

`Key.name` is the modified character or iced key name such as `Enter`.
`control`, `shift`, `alt` and `logo` are booleans. Ctrl without Alt keeps
native editing commands and suppresses printable shortcut text. Match both
`+` and `=` for zoom in. Store the scale in the model and call
`frame.zoom(scale)?` each view. The window uses the last finite `f32` factor
in 0.25–4.0, default 1.0, for layout, drawing and hit testing. An invalid
factor fails the frame with `InvalidArgument`.

Use [styled text](gui-iced-widgets/text.md), [disabled buttons](gui-iced-widgets/button.md)
and [fill-height scrolling](gui-iced-widgets/scrollable.md) to keep controls
readable and in place. All frame calls use the snapshot checks below.

## Example: a counter

Click **Increment** and the button sends action `1` to `update`. The next read-only `view` displays the new count; **Reset** sends action `2`.
After [setting up the source build](gui-build.md#source-installation-and-host),
run from the checkout root:

```sh
(cd examples/gui/iced_counter && plenty run)
```

```plenty build
{{#include ../../../../examples/gui/iced_counter/src/main.plenty}}
```

## Running the application

`iced.run(create=create, view=view, update=update)` enters once on the process main thread and reads the original
process arguments after the executable name. No arguments opens a window;
`--headless [ACTION ...]` renders the initial snapshot, then dispatches each
decimal `u64` action against the current snapshot. A malformed or unknown ID
returns `InvalidArgument`. Other first arguments, including an application
filename, return `InvalidArgument` **before** creating state. Parsing those
arguments in Plenty does not remove them. Even rejected arguments consume
the one main-thread entry: a second call returns `InvalidContext`.

Pass ordinary function values or capture-free closures; callback variables can be selected at runtime. Display-only apps can omit `update`: an action delivered to the default handler returns `InvalidArgument`. After admission, Plenty calls `create` once and makes two checked setup allocations for its callback environment and driver. Native code borrows the driver only during `run`. The read-only `view` receives `&State` and `&Frame`, opens `row()` or `column()`
containers, appends `text(&label)` and `button(&caption, action)` nodes and
balances each container with `end()`. The bridge copies the borrowed UTF-8
spans before returning. One balanced root, at most 16 open containers, 1,024
nodes, 4,096 bytes per caption and 262,144 bytes of text per render.
Menu choices have separate limits of 16,384 entries and 2 MiB of labels
across all pick lists and combo boxes in one render. Each label still has
the 4,096-byte caption limit. Action IDs
are nonzero unique `u64` identifiers, not indexes. `&str` captions use the
reviewed no-copy UTF-8 extern adapter, not a `&strview` conversion. Failures
inside an admitted operation on the matching frame latch: no partial tree is published even if an error is ignored.

The iced view reads the last validated snapshot. Its update validates the
clicked action against that snapshot, calls `update(&mut State, action)`, then
renders again after the exclusive loan ends. No widget keeps a Plenty loan.
A stale/wrong-thread frame or repeated/nested entry returns `InvalidContext`.
Invalid structure returns `InvalidLayout`; invalid input, exceeded caps and
native failures have separate variants. `allocation` maps `AllocError` to
`OutOfMemory` or `CapacityOverflow`: flat variants preserve the payload-free
callback ABI. If iced returns a native loop error while closing after a checked
callback failure, the checked error takes precedence. `run` returns checked callback errors and releases an established owner through its original
Plenty destructor on exit (including checked failure); mutation is not rolled
back. Native rendering and font allocations can abort on OOM; this is not a
recovery guarantee for traps, panics that abort, or process termination.

## Acknowledgements

- [iced](https://iced.rs/), Héctor Ramón and contributors (MIT): widgets, application update/view and native window integration, pinned to iced 0.14.0.
- [tiny-skia](https://docs.rs/tiny-skia/0.11.4/) (BSD-3-Clause): software rasterization.
- [winit](https://docs.rs/winit/0.30.13/) (Apache-2.0): window events and X11 integration.
- `iced_graphics` embeds the Iced Icons font. Audit this asset as well as the renderer crate notices before redistribution.
- The in-tree [GPUI experiment](../../completed-work/libraries.md#experimental-gpui-host-binding) informed the bounded tree and owner tests; it is not a dependency.
