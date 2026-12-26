# std.actor.webapp.origin

Decides whether the page that opened a WebSocket may do so. A browser attaches
cookies to a handshake from any site, and the same-origin policy does not apply
to WebSockets. Check the `Origin` field before accepting a socket that relies
on cookies.

```plenty fragment
import std.actor.webapp.origin
from std.actor.webapp.origin import SameHost, Verdict

mut rules = std.actor.webapp.origin.origins()?
rules.allow("https://app.example.com")?
rules.allow("https://*.example.org")?

# When handling Event.Head(head, target):
match rules.check(&head, &target):
    case Verdict.Allowed:
        accepted = response.accept_websocket(&head, &socket_rules)?
    case _:
        response.send_text(403, "Forbidden")?
```

## Functions

| Function | Result | Purpose |
|---|---|---|
| `origins()` | `Result[Origins, OriginError]` | Allow only the request's own host and port |
| `Origins.allow(origin: &strview)` | `Result[(), OriginError]` | Also allow an origin or a wildcard |
| `Origins.set_same_host(rule: SameHost)` | `()` | Change the rule for the request's own host |
| `Origins.allow_missing()` | `()` | Accept requests without `Origin` |
| `Origins.copy()` | `Result[Origins, OriginError]` | Independent rules with the same content, for another actor |
| `Origins.check(head: &RequestHead, target: &RequestTarget)` | `Verdict` | Judge a request; never allocates |

`Origins` can be stored in an actor node.

| `Verdict` | Meaning |
|---|---|
| `Allowed` | The page may connect |
| `Missing` | No `Origin` field |
| `Invalid` | Several `Origin` fields, `null`, or a value that is not `http(s)://host[:port]` |
| `Refused` | A valid origin that is not allowed |

`OriginError` is `InvalidOrigin` or `Allocation(AllocError)`.

## The request's own host

| `SameHost` | Allowed |
|---|---|
| `Allow` (default) | `http` or `https` origins with the request's host and port |
| `HttpsOnly` | The same, `https` only |
| `Refuse` | Only origins added with `allow` |

Hosts compare without regard to case. If the request's `Host` has no port, it
is taken as the default port of the origin's scheme. This works behind a proxy
that ends TLS and passes `Host` on: the page's `https://example.com` matches
`Host: example.com` although the server itself sees plain HTTP.

The server cannot tell from the request which scheme the browser used, so
`Allow` also accepts the `http` page of an `https` site. Use `HttpsOnly` in
production when the site is served over TLS.

If a proxy replaces `Host`, add the public origin with `allow`.
`X-Forwarded-Host` and similar fields are ignored because a client can send
them.

DNS rebinding makes a hostile site's name resolve to your server, so its
`Origin` and `Host` agree. For a server reachable only on a private network or
localhost, use `Refuse` with a list of origins.

## Configured origins

An added origin is `http://` or `https://`, a host, and an optional port. The
scheme and port must match exactly; an absent port means the scheme's default.
Paths, a trailing `/`, and user information are errors.

`https://*.example.org` allows every subdomain at any depth, but not
`example.org` itself. The wildcard must be the whole first label, before a name
of at least two labels, so `https://*.com` is an error. A name such as
`https://*.co.uk` is accepted although anyone can register below it; the public
suffix list is not consulted.

Internationalized names must be given in their `xn--` form, as browsers send
them. A trailing dot makes a different host, as it does in browsers.

## Requests without an origin

Browsers send `Origin` with every WebSocket handshake. A request without it is
from another kind of client and is refused by default. `allow_missing` admits
such clients. That does not weaken the protection of browser users, but such a
client can also send any `Origin` it likes: this check protects visitors from
other sites and never authenticates a client. Use a
[signed token](actor-webapp-token.md) for that.

## Acknowledgements

The rules follow the `check_origin` option of
[`Phoenix.Endpoint`](https://hexdocs.pm/phoenix/Phoenix.Endpoint.html) (MIT),
with three differences: a missing origin is refused, the default compares the
request's host and port instead of a configured host, and `*.` excludes the
parent host itself. No Phoenix code is included.
