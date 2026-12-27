# std.actor.webapp.reply

Complete HTTP responses for the [actor HTTP server](actor-http-server.md). A
[`Site`](actor-webapp-site.md) returns a `Reply`; a connection handler of your
own sends one with `Replies`.

```plenty fragment
mut out = std.actor.webapp.reply.see_other("/account")?
out.add("Set-Cookie", &cookie)?
```

| Function | Result |
|---|---|
| `reply(status, content_type, body: Bytes)` | A reply that owns its body |
| `constant(status, content_type, body: bytes)` | A body from the program, such as `include_bytes`; not copied |
| `text(status, body)` | Plain UTF-8 text |
| `empty(status)` | No body, for `204`, `304` and redirects |
| `see_other(location)` | `303`: the browser fetches `location` with `GET`. The usual answer to a form |
| `bad_request()`, `not_found()` | `400` and `404` with a short text |
| `method_not_allowed(allow)` | `405` with an `Allow` field |
| `Reply.add(name, value)` | Append a response field; repeat it for several cookies |
| `Reply.status()` | The status |
| `Reply.disconnect(identity)` | Close every channel socket of `identity`, for a logout; at most `max_disconnects` (16) per reply |
| `is_local(url)` | Whether a redirect to `url` stays on this server |
| `is_value(source: &[u8])` | Whether the bytes are allowed in a field value |

Constructors and `add` fail with `ServerError`. `add` refuses these with
`HttpError.InvalidHeader`:

- a line break or other control character in the name or value, so text from a
  visitor cannot add a field
- `Content-Length`, `Connection` and `Transfer-Encoding`, which the server sets
- a second `Content-Type`; give the type to the constructor

The encoded head must fit in the server's `pending_output`.

## Disconnecting an identity

A reply with a `disconnect` waits until every channel socket of the identity is
sure to close, and becomes a `503` if that is unknown.
[Logging out](actor-webapp-logout.md) gives the causes and limits.

## Redirects chosen by the visitor

A login page often returns the visitor to an address from the request. Sent
unchecked, a link to your site can then lead to any other site. Check it:

```plenty fragment
target = wanted if std.actor.webapp.reply.is_local(wanted) else "/"
std.actor.webapp.reply.see_other(target)
```

`is_local` accepts text that starts with exactly one `/` and contains no space,
control character or backslash. It refuses `//host` and `/\host`, which
browsers read as another server.

## In your own handler

Keep one `Replies` per connection, made with `replies()`:

| Method | Use |
|---|---|
| `handle(&event, response)` | Call first for every event. `True` means the event belonged to a reply in progress |
| `offer(reply, &head, response)` | At `Event.Head`: answer without reading a body |
| `send(reply, response)` | At `Event.End`, after reading the body |
| `disconnects()` | After each event: the identities to disconnect for the reply in progress, once |
| `settled(accepted, response)` | After `disconnects` returned some: send the reply, or `503` if they were not accepted |

A reply with a `disconnect` is not sent until `settled` is called. A `Host` of
`std.actor.webapp` returns `disconnects()` and passes `settled` on; a handler
without channels should not call `Reply.disconnect`.

A reply larger than the output queue is sent in pieces as the client reads.

The connection stays open after a reply, with one exception. An offered reply
with status `400` or above to a request that has a body is sent at once and
closes the connection, because the body is not read. With a lower status, the
body is received and ignored. `send` before `Event.End` also closes.
