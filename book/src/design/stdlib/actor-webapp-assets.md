# `std.actor.webapp.assets`

The browser files for live pages, embedded in the compiler. A program contains
only the files it names.

| Constant | Type | Contents |
|---|---|---|
| `PHOENIX_JS` | `bytes` | Phoenix's channel client; defines the global `Phoenix` |
| `PHOENIX_LICENSE` | `bytes` | The MIT notice to include wherever `PHOENIX_JS` is redistributed |
| `LIVE_JS` | `bytes` | The live page client; defines the global `PlentyLive` |

[`Shell.add_client`](actor-webapp-page.md#documents) serves and loads both
scripts. Without it, load them in this order, with `defer`. `data-socket` is the path of the
socket, `/live` by default; the client connects to `/live/websocket`.

```html
<script defer src="/phoenix.js"></script>
<script defer src="/live.js" data-socket="/live"></script>
```

## Page attributes

Each live page is an element with `data-live="<id>"` and
`data-session="<token>"`. The client joins the page's channel with that
token and the address's path and query. The signed token is the proof of who
is asking: the socket itself carries no token.

These attributes work inside the element:

| Attribute | Effect |
|---|---|
| `data-live-click="event"` | Send `event` on a click |
| `data-live-change="event"` | Send `event` when a form or a single control is edited |
| `data-live-submit="event"` | Send `event` instead of submitting the form |
| `data-live-key="event"` | Send `event` on a key press |
| `data-value-<name>="text"` | Add `<name>` to the value of a click or key event |
| `data-live-keys="Enter Escape"` | Limit `data-live-key` to these [key names](https://developer.mozilla.org/en-US/docs/Web/API/UI_Events/Keyboard_event_key_values); `Space` is the space key |
| `data-live-debounce="ms"` | Quiet time before a text edit is sent; 250 by default |
| `data-live-reset` | Clear the form after a submit is answered, unless it was edited since. The answer can set it to `"false"` to keep the form, such as after a mistake; its input then counts as unsaved |
| `data-live-ignore` | Leave the element and its contents alone after the first render |
| `data-live-hook="Name"` | Call the hook `Name` for this element |
| `id`, `data-key` | Identify an element among its siblings, so a reordered list keeps its elements |

Event values are objects of text:

| Event | Value |
|---|---|
| Click | The `data-value-*` attributes |
| Key | The same, and `key` |
| Change or submit of a form | Fields by name. A repeated name gives a list; files are omitted; a submit includes the button used |
| Change of a single control | Its `name`, or `value` if unnamed. An unchecked checkbox gives `""`; several choices in a `<select multiple>` give a list |

The live element has the class `live-connected`, `live-loading` (joining, or
waiting for a reply) or `live-error`. A connected page that has become too
large to send has both `live-connected` and `live-error`, and keeps its last
contents until the server's page fits again.

When the server refuses an event, its element gets the bubbling DOM event
`live-refused`, or the live element does if that one is gone. `detail` has the
event's `name` and the [`reason`](actor-webapp-live.md#events). The page shows
nothing by itself; a deferred script can:

```js
document.addEventListener("live-refused", ({ detail }) => {
  document.getElementById("notice").textContent =
    detail.reason === "rate" ? "Too fast. Try again." : "That did not work.";
});
```

Put `notice` outside the live element, or updates may clear it.

## Updates

- Focus, selection and scroll positions survive an update.
- A control's value changes only when the server's value for it changes. The
  new value waits while the control has the focus, or while an event from its
  form is unanswered; if the user enters something meanwhile, it is not shown.
  A focused checkbox or radio button does not wait for the focus. A focused
  control with input that was neither reported by `data-live-change` nor
  submitted never shows it.
- Input also stays while the user clicks or has the focus on a submit button of
  its form, so what they submit is what they saw. What they enter after a submit
  outlives its answer.
- So a handler that corrects a field to the value it already had changes
  nothing on the page. Show a message as well.
- A control whose `name` changes is a new control and loses its input, so do not
  number names by position. The same goes for the `value` of a checkbox or radio
  button. An editable element
  (`contenteditable`) needs `data-live-ignore`, or updates undo the edits.
- Events are dropped while the page is disconnected.
- A hidden page that loses its connection reconnects when it is shown again.
- After a reconnect the server starts a new page. What the user has entered is
  kept, and `data-live-change` forms with such input are sent again. That can
  overwrite a newer value, so save shared data on `submit`, not on `change`.
  Once a submit has been answered, the server's newer values replace its
  fields. If the handler rejected the input, set `data-live-reset="false"` in
  the answer, or a reconnect can replace what the user entered. Set it also on a
  form whose submit saves nothing, such as a search.
- Give a `data-live-click` button inside a form `type="button"`. Otherwise Enter
  in a field presses it if it comes before the submit button.
- A script that changes a field must dispatch an `input` event on it. Otherwise
  the change does not count as input.
- If the connection ends before a form sent again is answered, the next try
  waits 1 second, then 2, up to 30.
- A second click on a submit button sends a second event, also before the first
  is answered. Handlers must expect it.
- An update that does not fit the page changes nothing; the client joins again
  for a complete page. It does the same if an event has no reply in 10 seconds.
- Redirects are followed only to paths on the same origin.

A refused join is retried with increasing delays, except for some reasons:

| Refused as | The page |
|---|---|
| `expired` | Is loaded again, once |
| `unauthorized` | Is loaded again if it had worked, as after a [logout](actor-webapp-session.md#logout); otherwise stops |
| `too_large`, `too_many` | Stops |

Once all live elements of a page have stopped, its socket is closed.

## Hooks

A hook connects other scripts to an element. All three functions are optional.
Define hooks in a deferred script after `live.js`:

```js
PlentyLive.hooks.Chart = {
  mounted(element) {},
  updated(element) {},
  destroyed(element) {}
}
```

## Security

The client inserts the server's markup without sanitizing it. Escaping is the
job of the server's templates, so connect only to the origin that served the
page. Neither script uses `eval` or inline scripts or styles. This policy is
enough for them and for a page with its own stylesheet and forms. Write it as
one line in [`Shell.set_policy`](actor-webapp-page.md#documents):

```text
default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self';
base-uri 'none'; form-action 'self'; frame-ancestors 'none'
```

With `require-trusted-types-for 'script'`, also allow the policy
`plenty-live`.

## Acknowledgements

- [Phoenix](https://github.com/phoenixframework/phoenix) (MIT): `PHOENIX_JS` is
  its unmodified JavaScript client, version 1.8.19. `LIVE_JS` follows the
  model of Phoenix LiveView.
