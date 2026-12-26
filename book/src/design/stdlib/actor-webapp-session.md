# std.actor.webapp.session

Remembers who a visitor is between requests, in a signed cookie. The server
stores nothing: the cookie holds an identity and optional JSON claims, signed
with [`std.actor.webapp.token`](actor-webapp-token.md).

**The visitor can read the contents**, but cannot change them. Store
identifiers, never secrets.

```plenty
import std.actor.webapp.session
import std.actor.webapp.token
import std.bytes
import std.time
from std.actor.webapp.session import SessionError
from std.actor.webapp.token import TokenError
from std.bytes import BytesError
from std.http import Header, RequestHead
from std.json import Json, Member

def main() -> Result[(), AllocError | IoError | TokenError | SessionError | BytesError]:
    # A real secret is random and comes from outside the source code.
    keys = std.actor.webapp.token.keys(b"0123456789abcdef0123456789abcdef")?
    sessions = std.actor.webapp.session.sessions(keys, "chat")?
    now = std.time.wall_now()

    # After checking a login, answer with this as the Set-Cookie value.
    claims = Json.Object([Member("theme", Json.Text("dark"))]?)
    cookie = sessions.start(b"user:7", &now, Some(&claims))?

    # The browser returns the part before the first semicolon.
    returned = cookie[:cookie.find(";").unwrap()]?
    head = RequestHead("GET", "/", 1, [Header("Cookie", returned)]?)
    match sessions.read(&head, &now)?:
        case Some(session):
            print("hello", std.bytes.to_text(session.identity())?)?
            stored = session.claims()?
            match stored.get("theme"):
                case Some(Json.Text(theme)):
                    print("theme", theme)?
                case _:
                    print("no theme")?
        case Nothing:
            print("please log in")?

    print(sessions.end()?)?
    Ok(())
```
```output
hello user:7
theme dark
__Host-chat=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Lax
```

## Functions

| Function | Result | Purpose |
|---|---|---|
| `sessions(keys: Keys, name: &strview)` | `Result[Sessions, SessionError]` | Settings for one application's sessions; takes the keys |
| `Sessions.lifetime` | `Duration` | How long a new session lasts; one day by default |
| `Sessions.allow_plain_http()` | `()` | Also work without HTTPS |
| `Sessions.start(identity: &[u8], now: &Timestamp, claims: Option[&Json] = Nothing)` | `Result[str, SessionError]` | The `Set-Cookie` value that starts or replaces a session |
| `Sessions.read(head: &RequestHead, now: &Timestamp)` | `Result[Option[Session], SessionError]` | The request's session |
| `Sessions.end()` | `Result[str, SessionError]` | The `Set-Cookie` value that removes the cookie |
| `Sessions.copy()` | `Result[Sessions, AllocError]` | Independent settings with the same keys, for another actor |
| `Session.identity()` | `&[u8]` | The bytes given to `start`; never empty |
| `Session.claims()` | `Result[Json, SessionError]` | The claims given to `start`, parsed on each call; `Json.Null` without claims |
| `Session.copy()` | `Result[Session, AllocError]` | An independent copy |

The identity says who the visitor is, such as a user id. Two identities are the
same when their bytes are equal. For a visitor without an account, use a random
identifier.

`read` returns `Nothing` when the visitor has no valid session: no cookie, an
altered or expired one, or one signed with other keys or for another name. It
also returns `Nothing` when the request has:

- Several cookies of the session's name. One of them could have been set by
  another site on the same domain.
- More than 256 cookies.

A session lasts `lifetime` from its `start`; reading it does not extend it.
Call `start` again to renew it.

Every method is valid in an actor callback. `Sessions` and `Session` can both be
stored in an actor node. To change the secret, use
[`Keys.accept_previous`](actor-webapp-token.md#changing-the-secret).

## The cookie

The cookie is `__Host-` followed by the name, with `Secure`, `HttpOnly`,
`SameSite=Lax` and `Path=/`. Browsers send it only over HTTPS and only to the
host that set it, and page scripts cannot read it.

`allow_plain_http` leaves out `Secure` and the prefix. Use it for local
development only: anyone on the network path can take a session sent over plain
HTTP.

`SameSite=Lax` keeps the cookie out of forms posted from other sites, but not
out of links to yours. Never change data in answer to a `GET`.

It is no defence against a page on a sibling subdomain, which counts as the same
site. A script on `evil.example.com` can open a WebSocket to `app.example.com`,
and the browser sends the cookie with it. The
[origin check](actor-webapp-origin.md) refuses those connections.

## Logout

`end` makes the browser forget the cookie. **It cannot revoke a copy.** Whoever
copied the cookie can use it until it expires. If that matters, use a short
`lifetime`, or store a random session identifier in the claims and check it against a
list on the server.

`end` does not close channel sockets that are open. Call `Reply.disconnect` with
`session.identity()` in the same reply, as in
[the chat lesson](../../tutorial/11-concurrency/chat-channels.md#know-who-is-speaking).

## Errors

| `SessionError` | Cause |
|---|---|
| `InvalidName` | The name is empty, over `max_name` (64 bytes), starts with `__`, or has a character a cookie name may not |
| `InvalidIdentity` | The identity is empty or over `max_identity`, 255 bytes |
| `TooLarge` | The claims take over `max_claims`, 2048 bytes, as JSON |
| `InvalidClaims` | JSON cannot represent the claims, or an object repeats a key |
| `InvalidTime` | The time is before 1970, or the expiry is out of range |
| `Allocation(AllocError)` | Memory allocation failed |

The limits keep the whole `Set-Cookie` value below the 4096 bytes that browsers
store.
