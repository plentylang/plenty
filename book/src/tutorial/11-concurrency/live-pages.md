# Build a live page

A [channel](chat-channels.md) carries messages, and JavaScript in the browser
decides what to do with them. For many pages the server can do that work too. A
**live page** keeps its state in a Plenty value on the server. When the state
changes, the server renders the page's template again and sends the browser
only the values that differ.

This page has one button, and every visitor sees how often all of them have
pressed it. The program also plays two browsers, Ada and Bob:

```plenty
import std.actor.http.server
import std.actor.webapp
import std.actor.webapp.live
import std.actor.webapp.page
import std.actor.webapp.reply
import std.actor.webapp.token
import std.bytes
import std.http.client
import std.http.websocket
import std.net
import std.secrets
import std.template
import std.time
from std.actor.webapp import Bus, BusEvent, SocketError
from std.actor.webapp.live import Live, LiveError, Pages, PagesError, View, ViewError
from std.actor.webapp.page import PageError, Shell
from std.actor.webapp.reply import Reply
from std.actor.webapp.site import Request
from std.http.websocket import WebSocket
from std.json import Json, Member
from std.net import TcpStream
from std.sync import CancellationToken
from std.thread import spawn

const button: str = """<button data-live-click="press">Pressed {{ count }} times</button>"""

pub enum News:
    # From a page to the counter.
    Ask
    Press
    # From the counter to the pages.
    Total(i64)

# The one owner of the count, beside the connections.
pub class Counter:
    pub count: i64
    pub is_waiting: bool

    pub def started(self: &mut Counter, bus: &mut Bus[News]) -> Result[(), SocketError]:
        Ok(())

    pub def receive(self: &mut Counter, event: BusEvent[News], bus: &mut Bus[News]) -> Result[(), SocketError]:
        match event:
            case BusEvent.Message(News.Ask):
                if Some(page) = bus.sender():
                    if bus.send(page, News.Total(self.count)).is_err():
                        self.try_later(bus)?
            case BusEvent.Message(News.Press):
                unchecked:
                    self.count += 1
                self.tell(bus)?
            case BusEvent.Timer(_):
                self.is_waiting = False
                self.tell(bus)?
            case BusEvent.Unsent(_):
                self.try_later(bus)?
            case _:
                pass
        Ok(())

    def tell(self: &mut Counter, bus: &mut Bus[News]) -> Result[(), SocketError]:
        if bus.publish("counter", News.Total(self.count)).is_err():
            self.try_later(bus)?
        Ok(())

    # One timer is enough: `tell` sends the count as it is by then.
    def try_later(self: &mut Counter, bus: &mut Bus[News]) -> Result[(), SocketError]:
        if not self.is_waiting:
            bus.after(&std.time.milliseconds(100u32), 0)?
            self.is_waiting = True
        Ok(())

type ButtonError = AllocError | ViewError

# What one browser page shows.
pub class Button:
    pub count: i64

    pub def mount(self: &mut Button, session: &Json, view: &mut View[News]) -> Result[(), ButtonError]:
        view.subscribe("counter")?
        view.send("counter", News.Ask)?
        Ok(())

    pub def event(self: &mut Button, name: str, value: &Json, view: &mut View[News]) -> Result[(), ButtonError]:
        if name == "press":
            view.send("counter", News.Press)?
        Ok(())

    pub def message(self: &mut Button, message: News, view: &mut View[News]) -> Result[(), ButtonError]:
        if News.Total(count) = message:
            self.count = count
        Ok(())

    # Messages were lost: ask again.
    pub def missed(self: &mut Button, view: &mut View[News]) -> Result[(), ButtonError]:
        view.send("counter", News.Ask)?
        Ok(())

    pub def template(self) -> bytes:
        b"button"

    pub def context(self) -> Result[Json, ButtonError]:
        Ok(Json.Object([Member("count", Json.Int(self.count))]?))

type SiteFailure = LiveError[ButtonError] | PageError | AllocError

pub class Site:
    pub pages: Pages
    pub shell: Shell

    # The first page is ordinary HTML.
    pub def answer(self: &mut Site, request: &Request) -> Result[Reply, SiteFailure]:
        Ok(self.pages.reply(&self.shell, "Counter", Button(0), Json.Null)?)

    # The browser then opens a channel for it.
    pub def channel(self: &mut Site, topic: str) -> Result[Option[Live[Button, News, ButtonError]], SiteFailure]:
        Ok(self.pages.channel(&topic, Button(0))?)

    pub def service(self, name: str) -> Result[Counter, AllocError]:
        Ok(Counter(0, False))

    pub def duplicate(self) -> Result[Site, AllocError]:
        Ok(Site(self.pages.copy()?, self.shell.copy()?))

type VisitError = AllocError | ViewError | std.http.websocket.WebSocketError | std.http.client.ClientError | std.bytes.BytesError | RangeError | IoError

def attribute(html: &str, name: str) -> Result[str, AllocError]:
    rest = html.split(f"{name}=\""?)?
    end = rest[1].split("\"")?
    copy(end[0])

# Plays one browser, which has the page and a channel for it.
pub class Browser:
    pub topic: str
    pub socket: WebSocket[TcpStream]
    pub deadline: std.time.Deadline
    pub never: CancellationToken

    def send(self: &mut Browser, event: str, payload: &str) -> Result[(), VisitError]:
        text = f"[\"1\",\"1\",\"{self.topic}\",\"{event}\",{payload}]"?
        self.socket.send_text(&text, &self.deadline, &self.never)?
        Ok(())

    # Prints the next message without its topic, which is random.
    def show(self: &mut Browser) -> Result[(), VisitError]:
        mut text = std.bytes.empty()?
        drop(self.socket.receive(&mut text, &self.deadline, &self.never)?)
        parts = text.to_text()?.split(f"\"{self.topic}\","?)?
        print(parts[1])?
        Ok(())

def open_page(port: u16) -> Result[Browser, VisitError]:
    never = CancellationToken()?
    deadline = std.time.deadline_after(&std.time.monotonic_now(), &std.time.seconds(5u32))?
    client = std.http.client.client(std.http.client.config()?)?
    html = client.get(&f"http://127.0.0.1:{port}/"?, &deadline, &never)?.body.to_text()?
    id = attribute(&html, "data-live")?
    session = attribute(&html, "data-session")?
    url = f"ws://127.0.0.1:{port}/socket/websocket?vsn=2.0.0"?
    socket = std.http.websocket.connect(&url, &std.http.websocket.config(), &deadline, &never)?
    mut browser = Browser(f"lv:{id}"?, socket, deadline, never)
    browser.send("phx_join", &f"{{\"session\":\"{session}\"}}"?)?
    Ok(browser)

def visit(port: u16, stop: CancellationToken) -> Result[(), VisitError]:
    with stop.cancel_on_exit():
        mut ada = open_page(port)?
        ada.show()?
        mut bob = open_page(port)?
        bob.show()?
        ada.send("event", "{\"type\":\"click\",\"event\":\"press\",\"value\":{}}")?
        bob.show()?
    Ok(())

type StartError = SiteFailure | VisitError | PagesError | std.template.TemplateError | std.actor.webapp.token.TokenError | std.actor.http.server.ServerError | std.net.NetError | std.secrets.SecretsError

def main() -> Result[(), SpawnError[()] | StartError]:
    keys = std.actor.webapp.token.keys(&std.secrets.token_bytes(32)?)?

    mut templates = std.template.engine(&std.template.limits())?
    templates.add("button", button)?
    mut pages = std.actor.webapp.live.pages(keys.copy()?)?
    pages.add(b"button", templates.compile_html("button")?)?

    mut settings = std.actor.webapp.config(keys, "socket")?
    pages.prepare(&mut settings)?
    settings.add_service("counter")?
    # For this program's client only: browsers send an Origin.
    settings.origins.allow_missing()

    listener = std.net.listen(&std.net.loopback_v4(0u16), 16)?
    port = listener.local_address()?.port
    site = Site(pages, std.actor.webapp.page.shell("en")?)
    stop = CancellationToken()?
    with spawn(visit, port, stop.share()).drop_job()? as task:
        drop(std.actor.webapp.serve_with_services(listener, Nothing, site, settings, &stop, Nothing)?)
        task.join()?
    Ok(())
```
```output
"phx_reply",{"status":"ok","response":{"rendered":{"s":["<button data-live-click=\"press\">Pressed "," times</button>"],"d":["0"]}}}]
"phx_reply",{"status":"ok","response":{"rendered":{"s":["<button data-live-click=\"press\">Pressed "," times</button>"],"d":["0"]}}}]
"diff",{"diff":{"p":{"0":"1"}}}]
```

On joining, each browser gets the template's fixed text and its values. After
Ada's click, Bob gets one number. No HTML is sent again, however large the page.

## How a page lives

1. `Site.answer` returns the page as ordinary HTML, so it can be read before
   any script runs, and without JavaScript.
2. The browser opens a channel for the page, and `Site.channel` makes a second
   `Button`. `mount` runs both times. In the first, `subscribe` and `send` do
   nothing, because nobody is connected yet.
3. `event` runs for each click and `message` for each message. After either,
   the page is rendered and compared.

`data-live-click` names the event a click sends. Forms have `data-live-change`
and `data-live-submit`; the
[browser client's reference](../../design/stdlib/actor-webapp-assets.md#page-attributes)
lists them all. Names and values come from the browser, so check them as you
would check any request.

## Where to keep the data

A `Button` ends with its connection and is made again after a reconnect, so it
holds only what the browser shows. The count belongs to `Counter`, a *service*:
one actor beside the connections. It handles one message at a time, so two
clicks at once are both counted.

A page cannot wait for a service. It shows a blank state, asks with `send`, and
fills itself in when `message` gets the answer. `missed` runs when messages were
lost, and asks again.

## When the server is busy

A service that returns an error is started again with a new state, here zero. So
`Counter` does not pass on an error from `publish` or `send` with `?`. They
return `SocketError.Full` when too many messages are waiting, and a message that
waited a second without finding room comes back as `BusEvent.Unsent`. In both
cases `try_later` starts a timer, and `Timer` publishes the count to every page.

State that must survive a crash or a new version of the program belongs in a
file or database.

## Serve it to browsers

A browser needs the scripts that `Shell.add_client` adds to the page. Give
`Site` an `assets` field, copied in `duplicate` like the others:

```plenty fragment
# In main, before making the Site:
mut assets = std.actor.webapp.page.assets()?
mut shell = std.actor.webapp.page.shell("en")?
shell.add_client(&mut assets, "/socket")?

# First in Site.answer:
if Some(reply) = self.assets.answer(&request.head, &request.target)?:
    return Ok(reply)
```

`Shell` also sends a Content-Security-Policy that allows scripts and styles
[from your own server only](../../design/stdlib/actor-webapp-page.md#documents).

Remove `allow_missing` and check the origins of your site as in the
[chat lesson](chat-channels.md#check-where-a-page-came-from), which also covers
servers on `loopback_v4`. Keep
`pages.prepare`: it lets visitors without a login join, and makes serving fail
at once if `heap_limit` is too small for the pages.

Each page carries a signed token, and whoever has the page's HTML holds that
token. A page behind a login must therefore also name its visitor with
`identity`. Set up sessions as in the
[chat lesson](chat-channels.md#know-who-is-speaking), then:

```plenty fragment
# In Site.answer, with the visitor's session from `self.sessions.read`:
user = std.bytes.from_bytes(session.identity())?
Ok(self.pages.reply(&self.shell, "Counter", Button(0), Json.Null, identity=Some(&user))?)
```

Only a browser logged in as that visitor can then join, and logging out stops
the page. Putting the user in the page's `session` value does neither: such a
page works for anyone who has its HTML, even after the logout. See
[sessions and identity](../../design/stdlib/actor-webapp-live.md#sessions-and-identity).

You write no JavaScript. The client applies each difference to the page, leaves
the field being typed in alone, and joins again after a lost connection.

The repository's `examples/actor_live.plenty` is a complete application: a poll
with a form that explains mistakes, and a list that sorts itself by votes.
