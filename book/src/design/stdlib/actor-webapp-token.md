# std.actor.webapp.token

Short signed tokens with a purpose and an expiry. Use one to give a page the
identity it presents when its socket connects.

**The browser can read a token.** The contents are signed, not encrypted: a
visitor cannot change them, but can decode them. Put identifiers in a token,
never secrets.

```plenty
import std.actor.webapp.token
import std.json
import std.time
from std.actor.webapp.token import TokenError
from std.json import JsonError

def main() -> Result[(), AllocError | IoError | TokenError | JsonError]:
    # A real secret is random and comes from outside the source code.
    keys = std.actor.webapp.token.keys(b"0123456789abcdef0123456789abcdef")?
    now = std.time.wall_now()
    hour = std.time.seconds(3600u32)

    claims = std.json.parse_text("{\"user\":7}", &std.json.limits())?
    token = keys.sign_json("live", &claims, &now, &hour)?
    print(std.json.encode_text(&keys.verify_json("live", &token, &now)?, &std.json.limits())?)?

    # A token for one purpose is refused for another.
    print(keys.verify_json("password reset", &token, &now).is_err())?
    Ok(())
```

```output
{"user":7}
True
```

## Functions

| Function | Result | Purpose |
|---|---|---|
| `keys(secret: &[u8])` | `Result[Keys, TokenError]` | A signing secret of at least 32 bytes |
| `keys_from_env(name: &strview)` | `Result[Keys, TokenError]` | `keys` with the value of an environment variable |
| `Keys.accept_previous(secret: &[u8])` | `Result[(), TokenError]` | Also verify tokens signed with this secret; replaces an earlier previous secret |
| `Keys.copy()` | `Result[Keys, AllocError]` | Independent keys with the same secrets, for another actor |
| `Keys.sign(purpose: &strview, payload: &[u8], now: &Timestamp, lifetime: &Duration)` | `Result[str, TokenError]` | Sign bytes |
| `Keys.verify(purpose: &strview, token: &strview, now: &Timestamp)` | `Result[Bytes, TokenError]` | Check a token and return its payload |
| `Keys.sign_json(purpose: &strview, claims: &Json, now: &Timestamp, lifetime: &Duration)` | `Result[str, TokenError]` | `sign` with claims encoded as compact JSON |
| `Keys.verify_json(purpose: &strview, token: &strview, now: &Timestamp)` | `Result[Json, TokenError]` | `verify`, then parse the claims |

A token is accepted while `now` is before the signing time plus `lifetime`,
rounded up to a whole second. The caller supplies the time, so tests need no
clock.

The text uses only `A-Z a-z 0-9 - _` and needs no escaping in a URL, an HTML
attribute or JSON. Signing the same values twice gives the same token.

Every method is valid in an actor callback. A `Keys` can be stored in an actor
node, and prints as `@redacted`.

## The secret at startup

Keep the secret in an environment variable, for example 32 random bytes as
hexadecimal. Call `keys_from_env` in `main` before opening the listener, so that
a missing or short secret stops the program with an error instead of failing on
every connection. The actor factory then calls it again for its own keys.

```plenty
import std.actor.webapp.token
from std.actor.webapp.token import Keys, TokenError

pub class App:
    pub keys: Keys

def make_app() -> Result[App, TokenError]:
    Ok(App(std.actor.webapp.token.keys_from_env("EXAMPLE_UNSET_SECRET")?))

def main() -> Result[(), IoError]:
    # A server would return this error from main.
    print(make_app().is_err())?
    Ok(())
```

```output
True
```

## Errors

| `TokenError` | Cause |
|---|---|
| `Malformed` | Not a token of this format, too long, or its authentic payload is not JSON (`verify_json`) |
| `Invalid` | Altered, signed for another purpose, or signed with another secret |
| `Expired` | Authentic, but its expiry has passed |
| `TooLarge` | The payload to sign is over `max_payload`, 4096 bytes |
| `InvalidClaims` | JSON cannot represent the claims, such as an infinite number |
| `InvalidPurpose` | The purpose is empty or over `max_purpose`, 255 bytes |
| `InvalidSecret` | The secret is under `min_secret`, 32 bytes |
| `MissingSecret` | The environment variable of `keys_from_env` is not set |
| `InvalidTime` | The time is before 1970, or the expiry is out of range |
| `Allocation(AllocError)` | Memory allocation failed |

Verification checks the token's length before decoding it, and its signature
before reading the expiry or parsing JSON. Signatures are compared in constant
time. A repeated object key is not detected when signing; `verify_json` then
reports `Malformed`.

A token cannot be revoked. Keep lifetimes short, or put a session identifier in
the token and look it up.

## Changing the secret

1. Start servers with the new secret in `keys` and the old one in
   `accept_previous`.
2. After the longest token lifetime, remove the old secret.

When several servers share the work, first deploy the new secret to all of them
as the previous one; otherwise a server not yet updated refuses new tokens.

## Format

A token is unpadded base64url of these bytes:

| Bytes | Content |
|---|---|
| 1 | Version, 1 |
| 8 | Expiry in Unix seconds, big-endian |
| 0 to 4096 | Payload |
| 32 | HMAC-SHA-256 tag |

The tag covers `std.actor.webapp.token`, a zero byte, the purpose's length as
one byte, the purpose, and every byte before the tag.

## Choosing between tokens and JWT

[`std.jwt`](jwt.md) serves tokens exchanged with other systems: it negotiates
algorithms and checks registered claims. A page session is read only by the
application that wrote it. This format therefore fixes one algorithm, leaving
no header for an attacker to choose, and includes the purpose in the signature,
so a token cannot be used where another kind is expected. `Phoenix.Token`
works the same way with two differences: it derives keys from its secret with
PBKDF2, which a random 32-byte secret does not need, and it lets the verifier
override the maximum age, where here the signer decides.

## Acknowledgements

The purpose argument and the signed-session design follow
[`Phoenix.Token`](https://hexdocs.pm/phoenix/Phoenix.Token.html) (MIT). No
Phoenix code is included.
