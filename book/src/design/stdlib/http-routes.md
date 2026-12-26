# `std.http.routes`

A table of method and path patterns. `std.http.server.Router` uses it; an
actor handler uses it directly, because a table keeps its text as bytes and so
can be stored in an actor node.

```plenty
import std.http.routes
from std.http.routes import Match, RouteError

@copy
enum Page:
    Home
    User

def main() -> Result[(), AllocError | IoError | RouteError]:
    mut table = std.http.routes.routes[Page]()?
    table.add("GET", "/", Page.Home)?
    table.add("GET", "/users/{id}", Page.User)?
    match table.find("GET", "/users/42")?:
        case Match.Found(index, captures):
            match table.route(index):
                case Page.Home:
                    print("home")?
                case Page.User:
                    print("user", captures[0])?
        case Match.NotFound:
            print("404")?
        case Match.MethodNotAllowed(allow):
            print("405, Allow:", allow)?
    Ok(())
```

```output
user 42
```

| Item | Meaning |
|---|---|
| `routes[R]()` | `Result[Routes[R], RouteError]`: an empty table whose routes carry values of type `R` |
| `table.add(method, pattern, route: R)` | `Result[(), RouteError]`: append a route |
| `table.find(method, path)` | `Result[Match, RouteError]`: the route for a request |
| `table.find_literal(method, path)` | `Option[i64]`: the index `find` would report, when a route without captures decides it; allocates nothing. `Nothing` means only that `find` must be asked |
| `table.copy()` | `Result[Routes[R], RouteError]`: an independent table, such as for another actor; `R` must be a type that `copy` accepts |
| `table.route(index)` | `&R`: the value of a route |
| `Match.Found(index, captures)` | Routes are numbered in the order they were added; captures are in pattern order, still percent-encoded |
| `Match.NotFound` | No pattern matches the path |
| `Match.MethodNotAllowed(allow)` | Patterns match, but not for this method; `allow` is the value of an `Allow` field |
| `decode_captures(&captures)` | `Result[list[str], UrlError]`: percent-decoded captures. Answer `InvalidEscape` and `InvalidUtf8` with `400` |

## Patterns

A pattern starts with `/`. Each segment is one of:

| Segment | Matches |
|---|---|
| Literal text | Exactly that text |
| `{name}` | One nonempty segment |
| `{name...}`, last only | The rest of the path, possibly empty, slashes included |

Names are letters, digits and `_`. Literal text cannot contain `{`, `}` or
`?`. `method` is a method name, or `*` for any. A bad method or pattern fails
with `InvalidPattern`; a route with the same method and shape as an earlier one
fails with `DuplicateRoute`.

- The first route that matches wins, so add specific routes before general ones.
- A `GET` route also answers `HEAD`.
- Paths are compared byte for byte, before percent-decoding: `/%61` does not
  match `/a`. There is no `..` normalization, and `/a` and `/a/` differ.
- `path` excludes the query string. `RequestTarget.path` fits.

Lookup takes time proportional to the number of routes. `find` tries
`find_literal` first, so a route without captures needs no text copies.

A decoded capture can contain `/`, `..` or a NUL character, because `%2F` and
the like are decoded after matching. Never use one as a file path unchecked.

## Acknowledgements

- The pattern syntax follows Go's [`net/http` `ServeMux` patterns](https://pkg.go.dev/net/http#hdr-Patterns).
