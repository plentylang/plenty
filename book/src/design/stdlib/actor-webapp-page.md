# std.actor.webapp.page

Writes the HTML document around a rendered page, and serves files compiled
into the program.

```plenty fragment
const STYLE: bytes = include_bytes("app.css")

mut shell = std.actor.webapp.page.shell("en")?
shell.add_style("/app.css")?

mut assets = std.actor.webapp.page.assets()?
assets.add("/app.css", STYLE)?
shell.add_client(&mut assets, "/socket")?

root = std.actor.webapp.page.live_root("counter", &session, &html)?
shell.reply(200, "Counter", &root)
```

## Documents

| Item | Purpose |
|---|---|
| `shell(language)` | A `Shell`: what the pages of an application share. `language` is the `lang` attribute |
| `Shell.add_style(url)`, `.add_icon(url)` | Append a link to the head |
| `Shell.add_script(url)` | Append a deferred script; scripts run in order after the document is parsed |
| `Shell.add_client(assets, socket)` | Serve [`phoenix.js` and `live.js`](actor-webapp-assets.md) at `/phoenix.js` and `/live.js`, and add both scripts. Add scripts that use them afterwards |
| `Shell.add_live_script(url, socket)` | The script of live pages, with the path of its socket |
| `Shell.set_policy(policy)` | Replace the Content-Security-Policy; empty sends none |
| `Shell.render(title, body, max_bytes=1048576)` | The document as `Bytes` |
| `Shell.reply(status, title, body, max_bytes=1048576)` | The document as a [`Reply`](actor-webapp-reply.md) |
| `live_root(id, session, body, max_bytes=1048576)` | The root element of a live page around `body` |

`body` is inserted as it is: pass HTML from `std.template`, never a visitor's
text. Titles, URLs, `id` and `session` are escaped. The browser can read
`session`, so [sign it](actor-webapp-token.md) and keep secrets out of it.

A URL is a path on this server or starts with `https://`; `javascript:`,
`data:` and `http:` URLs fail with `InvalidUrl`. A socket is always a path on
this server.

`Shell.reply` sends these fields:

| Field | Value |
|---|---|
| `Content-Security-Policy` | `default_policy`, or the one you set |
| `Cache-Control` | `no-store`, because a page can hold a visitor's session |
| `X-Content-Type-Options` | `nosniff` |
| `Referrer-Policy` | `strict-origin-when-cross-origin` |

`default_policy` allows scripts, styles, images and connections, including
WebSockets, on the page's own host only. Inline scripts, inline styles and
`<style>` elements do not work; put them in files. To load a script from another
server, add its URL to the shell and its origin to the policy.

## Assets

`assets()` makes an empty list. `Assets.add(path, content: bytes, caching)`
adds a file at one path. `Assets.answer(&head, &target)` returns
`Result[Option[Reply], PageError]`; `Nothing` means the path is not an asset.

Only the exact paths added are served. Paths are compared byte for byte
without decoding, and no file is opened, so a request cannot reach anything
else. The path's extension decides the content type.

| `Caching` | The browser |
|---|---|
| `Revalidate` (default) | Asks each time and gets `304` when it has the current file |
| `Immutable` | Does not ask again for a year |

Use `Immutable` only for a path that changes with the content, such as
`/app.3f9c.js`. Otherwise visitors keep the old file after you deploy a new one.

Assets answer `GET` and `HEAD`, and other methods with `405`. Each has a strong
`ETag` from its SHA-256, computed by `add`. Ranges and compression are not
supported.

## One copy for each connection

Build the shell and the assets once at startup. `Shell.copy()` and
`Assets.copy()` return an independent value for another actor, such as in an
application's `duplicate` method; their only error is `AllocError`. Copied
assets share the files and keep their `ETag` values.

## Errors

| `PageError` | Meaning |
|---|---|
| `InvalidUrl` | Neither a path on this server nor an `https` URL |
| `InvalidPolicy` | The policy contains a control character |
| `TooLarge` | The document exceeds `max_bytes`, or the head links exceed 64 KiB |
| `DuplicateAsset` | An asset with this path exists |
| `Reply(ServerError)` | The reply could not be built |
| `Allocation(AllocError)` | Out of memory |
