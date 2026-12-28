# Button

![iced Button example window](screenshots/button.png)

Click **Approve** to change **Waiting** to **Approved**. The button declares an action; `update`, not `view`, changes the model. Try `plenty run --bin button -- --headless 1` to dispatch that action without a window.

`frame.disabled_button(&caption)?` draws a disabled button with the same
caption budget and no action ID. Use it while a request is pending. Check
the busy flag in the update too.

From `examples/gui/iced_widgets`, run `plenty run --bin button`.

```plenty build
{{#include ../../../../../examples/gui/iced_widgets/src/button.plenty}}
```
