# std.actor.webapp.live

Pages whose state lives on the server. An ordinary request returns the page as
HTML. The browser then opens a socket, sends clicks and form edits as events,
and receives only the parts of the page that changed. The application writes no
JavaScript.

```plenty fragment
type CounterError = AllocError | ViewError

pub class Counter:
    pub count: i64

    pub def mount(self: &mut Counter, session: &Json, view: &mut View[Note]) -> Result[(), CounterError]:
        view.subscribe("counter")?
        Ok(())

    pub def event(self: &mut Counter, name: str, value: &Json, view: &mut View[Note]) -> Result[(), CounterError]:
        match name:
            case "inc":
                unchecked:
                    self.count += 1
                view.broadcast("counter", Note.Total(self.count), others=True)?
            case _:
                pass
        Ok(())

    pub def message(self: &mut Counter, message: Note, view: &mut View[Note]) -> Result[(), CounterError]:
        match message:
            case Note.Total(count):
                self.count = count
        Ok(())

    pub def missed(self: &mut Counter, view: &mut View[Note]) -> Result[(), CounterError]:
        Ok(())

    pub def template(self) -> bytes:
        b"counter"

    pub def context(self) -> Result[Json, CounterError]:
        Ok(Json.Object([Member("count", Json.Int(self.count))]?))
```

Its template uses the [attributes of the browser client](actor-webapp-assets.md#page-attributes):

```html
<button data-live-click="inc">Clicked {{ count }} times</button>
```

## Pages

`Page[M, E]` is a protocol. `M` is the application's message type and `E` the
page's error. Messages are copied to each receiver, so hold text in them as
`list[u8]`, not as `str` or `Bytes`.

| Method | Called |
|---|---|
| `mount(session, view)` | To set the state from the session signed into the page |
| `event(name, value, view)` | For a browser event |
| `message(message, view)` | For a message published to a topic the page subscribed to, or a service's answer |
| `missed(view)` | When messages on such a topic, or messages from the page, were lost |
| `template()` | After mounting, for the name given to `Pages.add` |
| `context()` | To render: the template's context for the present state |

If the template uses a class's fields as they are, mark the class
[`@serial`](serial-derive.md), and `context()` can make the tree with
[`std.json.to_value`](json-codecs.md). A `list[u8]` field becomes an array of
numbers, not text.

A connection's pages share one type. An application with several kinds of page
makes that type an enum, and `mount` selects the kind from the session.

### Mounting

`mount` runs for the HTTP response, again when the browser's socket joins, and
again after each reconnect. The first page is discarded once it is rendered.
While `view.is_connected()` is `False`, `mount` must have no effect beyond the
page's own state. A counter of visits incremented without that check counts
each visit twice.

Only the session survives a reconnect. Keep anything that must outlive the
connection in the application's own store.

`mount` cannot wait, so the first HTML cannot contain data held by another
actor. Render a placeholder such as "Loading", ask for the data with
`view.send`, and fill it in when `message` receives the answer.

If mounting for the socket selects another template than the one the HTML used,
the browser reloads the page.

### Events

An event's name and value come from the browser: check both, as with any
request. `value` is a JSON object whose members depend on the page's markup:

- A form field is text, but a name that occurs more than once gives an array.
  Accept both, because a visitor can send either.
- An unchecked checkbox with `data-live-change` of its own gives `""`.

A message may hold 1024 values, counting lists, objects and everything in them,
and 32 levels. `Config.max_values` sets the first. The server counts them before
it parses the message.

Every event is answered, with the difference if the page changed. An error
reply has one of these reasons. Only for `too_large` did the event reach the
page:

| Reason | Cause |
|---|---|
| `rate` | More than `Pages.max_events` in one second |
| `unknown` | Not an `event` message |
| `invalid` | Unknown type, no name or one over 255 bytes, or a value that is not an object |
| `too many values` | The message holds more values or levels than allowed |
| `too_large` | The page now [does not fit](#page-size) |

### Lost messages

A page that subscribes should read its data again from the source in `missed`.
The same call follows when a message the page sent or broadcast found no room
for a second and was dropped, so ask a service again there if its answer is
still due. A page that does none of this returns `Ok(())`. One call covers all messages
lost since the last, and one render follows it.

### View

Callbacks act on the connection through `View[M]`:

| Method | Effect |
|---|---|
| `is_connected()` | `False` in the HTTP render, where subscribing, broadcasting and sending do nothing |
| `identity()` | The `identity` given to `Pages.render` or `Pages.reply` |
| `redirect(path)` | Send the browser to a path of this site |
| `subscribe(topic)`, `unsubscribe(topic)` | Start or stop receiving messages of a topic |
| `broadcast(topic, message, others=False)` | Publish to a topic, this page included. `others=True` leaves out this connection |
| `send(service, message)` | Send to a service of the application. A name the server's `Config` lacks ends the page |

These calls take effect after the callback returns `Ok`, in order. At most 64
can wait for the connection; more give `ViewError.Full`, as can happen when a
client reads slowly.

A callback that returns this error ends the page. Where a message is only a
hint, such as "the list changed", ignore the error instead. Otherwise keep the
work in the page's state and try again in a later callback, or send one message
that covers many changes.

## Serving pages

| Item | Purpose |
|---|---|
| `pages(keys)` | An empty `Pages`, signing with [`Keys`](actor-webapp-token.md). Reads system entropy: call it at startup |
| `Pages.add(name: bytes, template: Compiled)` | Add a [compiled template](template-segments.md) |
| `Pages.reply(&shell, title, page, session, identity=Nothing)` | The whole response as a [`Reply`](actor-webapp-reply.md) |
| `Pages.render(page, session, &now, identity=Nothing)` | `First.Html(text)`, the page's root element, or `First.Redirect(path)` |
| `Pages.channel(topic, page)` | The channel for a topic `lv:<id>`, or `Nothing` for any other topic |
| `Pages.copy()` | A copy for another connection |
| `Pages.lifetime` | How long after rendering a page can join; one day |
| `Pages.max_events` | Events accepted from one page in a second; 50 |
| `Pages.max_tree` | Bytes of a page's [rendered tree](#page-size); 128 KiB |
| `Pages.max_pages` | Pages joined on [one connection](#memory); 4 |
| `Pages.prepare(&mut settings)` | Fits the server's `Config` to these pages. Call it before serving, after setting the limits above. Without it, rendering fails with `LiveError.Unprepared` |

`page` is a blank state that `mount` sets.

**A page behind a login must pass `identity`** to `reply` or `render`. The
`session` argument alone does not protect it: until the token expires, anyone
who has the HTML can join the page, even after the user logs out.
[Sessions and identity](#sessions-and-identity) gives the rules.

Call `Pages.add` only while the program starts. The memory of an added template
is never freed, because every connection reads the same bytes and none of them
owns them. Copying `Pages` adds no template.

A template cannot [add an attribute on a condition](template-html.md#composition-and-failure).

The application makes the channel in `Application.channel`, and copies its
`Pages` in `duplicate`:

```plenty fragment
    pub def channel(self: &mut Site, topic: str) -> Result[Option[Live[Counter, Note, CounterError]], LiveError[CounterError]]:
        self.pages.channel(&topic, Counter(0))
```

The server's `Config` needs two things for live pages:

```plenty fragment
app.pages.prepare(&mut settings)?
settings.sessions = Some(app.sessions.copy()?)
```

`prepare` lets visitors without a session join; the page's token still decides.
It also records the [memory](#memory) and the [message size](#page-size) that
the pages need. Serving fails with `InvalidConfig` if the `Config` allows less.
`sessions` reads the [session cookie](actor-webapp-session.md) that a page with
an identity requires.

## Sessions and identity

`session` is any JSON value `mount` needs, such as the number of a document.
The client can read it but not change it. With the identity and the page's id
it is limited to the [4096 bytes](actor-webapp-token.md) of a token.

The token is valid for one page: its id is part of the topic. The browser also
sends the address of the page when it joins. Pages ignore it, because a client
can send any address. Put what the page needs into the session.

Give the verified user as `identity`. Such a page joins only when the socket's
own session cookie names the same user, so a copied page is useless without the
cookie. A page without an identity needs only its token. `Pages.reply` sends
`Cache-Control: no-store` to keep pages out of caches; send it yourself when
you use `Pages.render`.

| Join refused with | Cause | The browser |
|---|---|---|
| `expired` | The token has expired, or the session now selects another template | Reloads the page, once |
| `unauthorized` | A changed or missing token, another page's token, or another user's socket | Reloads the page if it had worked, as after a logout; otherwise stops |
| `too_large` | The page [does not fit](#page-size) | Stops |
| `too_many` | The connection has `Pages.max_pages` pages. One document opens one connection, so tabs do not share the limit | Stops |

Two risks remain:

- Clearing the cookie does not close sockets that are open. Call
  `Reply.disconnect` in the same reply; it closes them after one second. A
  hidden tab reconnects, and so reloads, only when it is shown again. Until
  then its document holds the old content.
- A stolen session cookie works until it expires.

A join costs more than an event, because it mounts and renders the page. The
connection counts it as four messages against its rate.

## Page size

A page is sent to its socket as a [tree](template-segments.md#trees-and-changes)
in JSON, and each update as a difference. The tree and the difference may each
take `Pages.max_tree` bytes. The page's HTML may take four times as many,
because rows repeat text that the tree holds once.

**The page's context may take `max_tree` bytes too:** 64 for each value,
counting lists and objects, and the length of each text and key. The default
allows 2048 values without any text. A row `{"id": 1, "name": "..."}` with a
name of 20 bytes takes 218 bytes, so a page can show about 600 of them.

`max_tree` must be at least 5389 bytes less than `server.pending_output`,
because one message to a client holds a whole page.

A difference longer than `max_tree` is replaced by the whole tree when
the tree fits. Above the limit:

| When | Result |
|---|---|
| The HTTP request | `Pages.render` and `Pages.reply` return `LiveError.TooLarge(template, limit)` |
| The join | Refused with `too_large` |
| An update | The page keeps its state, and the browser keeps what it shows and gets one `too_large` event. The next update that fits brings it up to date |

Each also writes a line to standard error for the operator, unless
`Config.warnings` is off. For a join or an update it names the template and the
limit, once for each page.

The limit applies to the whole page after each update, however small the
difference is, so a page that is shown can also be loaded and joined again.

**Bound any text that a visitor submits before you store it or show it to
others.** Escaping makes text longer:

| Character | Bytes in the tree |
|---|---|
| `&` | 5 |
| `<`, `>` | 4 |
| `"` and `'` in an attribute | 6 |
| `"` in text, `\`, line break, tab | 2 |
| Other control characters | up to 6 |

One 64 KiB message can so take 384 KiB, three times the default limit, for
everyone who sees it. A bound of a few thousand bytes for each text, and a
bound on how many are shown, keeps every page small.

## Memory

A connection that needs more than `server.heap_limit` ends, with all its pages.
Serving therefore fails with `InvalidConfig` unless the limit covers the worst
case that `prepare` recorded:

```text
heap_limit >= 768 KiB + 4 * pending_output + (28 + 3 * max_pages) * max_tree
```

| Part | For |
|---|---|
| 768 KiB | The connection itself |
| 4 × `pending_output` | Output waiting for a slow client |
| 28 × `max_tree` | One render at its peak; a connection renders one page at a time |
| 3 × `max_tree` for each page | What the browser shows, and the page's own state |

The defaults need 6.8 MiB of the 8 MiB `heap_limit`. In measurements,
random large updates to four pages ended no connection at 60% of the formula,
and some at 50%.

**The last part allows each page `max_tree` bytes of its own**, for its fields
and the context it builds. The framework cannot limit these. Raise `heap_limit`
for pages that keep more, such as many rows of which they show a few.

`heap_limit` is a ceiling, not a reservation. A connection with one small page
takes about 600 KiB. If every one of the default 256 connections reached the
ceiling at once, they would take 2 GiB. For a server with less memory, lower
the limits together:

```plenty fragment
pages.max_tree = 32768
pages.max_pages = 2
settings.server.pending_output = 65536
settings.server.heap_limit = 3145728
```

## Slow clients

A page never queues more than one difference for later. When the connection's
output is full, the page keeps handling events and messages, and sends one
difference to the latest state once there is room. Events are answered then
too. A client that sends more than 64 events without reading a reply loses the
page.

An error from a callback ends that page only, and the browser joins again. An
error from `mount` refuses the join. A
trap ends the connection with all its pages; other connections continue.

## Limits

| Limit | Value |
|---|---|
| Template name | 1 to 64 of `a`-`z`, `0`-`9`, `_` |
| Topic | 255 bytes |
| Redirect path | 2048 bytes |
| Subscriptions, broadcasts and messages waiting for the connection | 64 |
| Rendered tree, or one difference | `Pages.max_tree`; 128 KiB by default |
| A page's context | `max_tree`, at 64 bytes for each value plus its text and keys |
| A message from the browser | 1024 values, 32 levels |
| HTML of a page | 4 × `max_tree` |
| Pages on one connection | `Pages.max_pages`; 4 by default |

Each open page also keeps a [snapshot](template-segments.md#storage-and-cost)
of what the browser shows, usually a small fraction of the HTML. That section
explains why comparing digests is safe.

## Errors

| Type | Variants |
|---|---|
| `LiveError[E]` | `Page(E)`, `Template`, `Token`, `Socket`, `UnknownTemplate`, `Unprepared`, `Id`, `Document`, `TooLarge(template, limit)`, `Allocation` |
| `PagesError` | `InvalidName` (also for a name already added), `Secrets`, `Allocation` |
| `ViewError` | `InvalidPath`, `InvalidTopic`, `Full`, `Allocation` |

## Acknowledgements

Mounting a page twice and sending only changed template values follow
[Phoenix LiveView](https://github.com/phoenixframework/phoenix_live_view)
(MIT). No LiveView code is included.
