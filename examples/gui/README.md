# Source-built GUI packages

To refresh the widget reference screenshots, build both widget packages with `plenty build --locked --offline`, then run `python3 -B examples/gui/capture_widget_examples.py` from the repository root. It needs Weston, Xwayland, xauth, Python Xlib and Pillow, and captures only the example windows on a new private display. The book uses checked-in PNGs; building it does not require a display.

Start with [setup and build commands](../../book/src/design/stdlib/gui-build.md)
and the [counter walkthrough](../../book/src/tutorial/special-purpose/gui-counters.md).
`iced_counter/`, `egui_counter/` and the `egui_command_picker/` and `iced_command_picker/` examples are independent ordinary Plenty packages.
For smaller programs, choose a binary from the [iced widget examples](../../book/src/design/stdlib/gui-iced-widgets.md) or [egui widget examples](../../book/src/design/stdlib/gui-egui-widgets.md).
The picker filters a small command list as you type; Enter displays the first match.
Run `python3 -B examples/gui/check_egui_picker.py --plenty target/debug/plenty`
to exercise real editing in both profiles on a private Weston/Xwayland display
(requires XTest, Python Xlib and Pillow).

Opt-in headless package validation, from the repository root:

```sh
CARGO_BUILD_JOBS=3 python3 -B examples/gui/check_packages.py --plenty target/debug/plenty
```

Uses temporary consumer packages and the checked-out compiler; both profiles
exercise redraws, checked failure with a full stderr, owner destruction,
repeated builds and build-only rejection of consuming callbacks without
replacing the last good binary. A rejected application argument consumes
entry without creating an owner.

`python3 -B examples/gui/check_build_races.py --plenty target/debug/plenty`
uses ordinary package builds with marker Cargo/linker stand-ins (no native
GUI dependencies or display). It pauses a driver before its archive read,
observes contention for that backend and that workspace output, lets an
independent build finish, then verifies the bytes, arguments and freshness of
the competing outputs. Add `--runtime-checks` for a compiler built with that
feature; the fixture checks that both GUI package links explicitly reject it
before Cargo runs or an executable is published.

## Background work and large feeds

Run `plenty run` from `iced_workers` for two independent panes, delayed
loads, failures and retries. Try **Fail** followed by **Replace** to see a
newer result win. In `iced_history`, jump to post 501 and drag the two
dividers to explore three virtual lists of 1,000 posts each.

The headless check above includes native worker linking and shutdown.
Run `python3 -B examples/gui/check_iced_desktop.py --plenty target/debug/plenty`
to exercise idle delivery, keyboard input, scrolling and resizing on a
private display with the same prerequisites as the picker check.
