# std.actor.webapp.site

Answers ordinary HTTP requests on the
[actor HTTP server](actor-http-server.md): pages, assets and small forms. An
application implements `Site`, which receives one complete request and returns
one [`Reply`](actor-webapp-reply.md).

```plenty build
import std.actor.http.server
import std.actor.webapp.origin
import std.actor.webapp.reply
import std.actor.webapp.site
import std.http.body
import std.http.routes
import std.net
from std.actor.http.server import ServerError
from std.actor.webapp.reply import Reply
from std.actor.webapp.site import Request, SiteError, SiteHandler
from std.http.routes import Match, Routes
from std.sync import CancellationToken

@copy
pub enum Route:
    Home
    Greet

pub class App:
    pub routes: Routes[Route]

    pub def answer(self: &mut App, request: &Request) -> Result[Reply, SiteError]:
        match self.routes.find(&request.head.method, &request.target.path)?:
            case Match.Found(index, _):
                match self.routes.route(index):
                    case Route.Home:
                        std.actor.webapp.reply.text(200, "home")
                    case Route.Greet:
                        greet(request)
            case Match.NotFound:
                std.actor.webapp.reply.not_found()
            case Match.MethodNotAllowed(allow):
                std.actor.webapp.reply.method_not_allowed(&allow)

def greet(request: &Request) -> Result[Reply, SiteError]:
    match request.form():
        case Ok(form):
            match form.get("name"):
                case Some(name):
                    std.actor.webapp.reply.text(200, name)
                case Nothing:
                    std.actor.webapp.reply.bad_request()
        case Err(error):
            std.actor.webapp.reply.text(std.http.body.status(&error), "The form could not be read\n")

def make_app() -> Result[SiteHandler[App, SiteError, ()], SiteError]:
    mut routes = std.http.routes.routes[Route]()?
    routes.add("GET", "/", Route.Home)?
    routes.add("POST", "/greet", Route.Greet)?
    origins = std.actor.webapp.origin.origins()?
    Ok(std.actor.webapp.site.site_handler[App, SiteError, ()](App(routes), origins)?)

def main() -> Result[(), AllocError | std.net.NetError | ServerError]:
    listener = std.net.listen(&std.net.loopback_v4(8787u16), 16)?
    stop = CancellationToken()?
    std.actor.http.server.serve_events(listener, make_app, &std.actor.http.server.config(), &stop)?
    Ok(())
```

| Item | Purpose |
|---|---|
| `protocol Site[E]` | `answer(self: &mut, request: &Request) -> Result[Reply, E]` |
| `Request.head`, `.target` | The request head and its parsed target |
| `Request.body` | The complete body, `Bytes`; empty when there is none |
| `Request.form(max_fields=256)` | `Result[Form, BodyError]`: the body of a submitted form |
| `Form.get(name)` | `Option[&str]`: the first field with this name |
| `Form.pairs` | Every field in order, as `std.url.Pair` |
| `site_handler[S, E, M](site, origins, max_body=65536)` | `Result[SiteHandler[S, E, M], ServerError]`: the server's connection handler. `M` is the message type of the server's actors, `()` for none |
| `SiteHandler.site` | The application, for a handler that wraps this one |
| `SiteError` | Union of the errors of the modules a page normally uses |

The server builds one `Site` per connection and uses it for all requests on
that connection. State shared between visitors belongs elsewhere.

## Errors

Use `SiteError` as `E`, or extend it: `type AppError = SiteError | MyError`.
An `Err` from `answer` is answered with `500`, and the connection closes.
Answer a visitor's mistake with a reply instead.

## Requests from other sites

A form on any site can post to your server, and the browser may attach the
visitor's cookies. A request with a method other than `GET`, `HEAD` or
`OPTIONS` therefore reaches `answer` only if its `Origin` is
[allowed](actor-webapp-origin.md); otherwise the reply is `403`. The default
rules allow the request's own host.

- Never change anything in answer to a `GET`: those requests are not checked.
- Current browsers send `Origin` with every `POST`. A request without it is
  probably from another kind of program and is refused too. For an API used by
  such programs, call `Origins.allow_missing()`; a browser that omits the field
  is then not stopped.
- `Origin: null` is refused. Browsers send it from sandboxed frames, and from
  pages with `Referrer-Policy: no-referrer`, so do not set that policy on a
  page with a form.

## Bodies

A body above `max_body` is answered with `413`, and the connection closes
without reading the rest. The server's own `Limits.max_body` applies first. The
body counts towards the actor's heap limit. For uploads and streams, write a
[`Handler`](actor-http-server.md) instead.

`form` accepts `application/x-www-form-urlencoded`, the default of an HTML
form. `multipart/form-data`, which file inputs need, fails with
`UnsupportedMediaType`. `std.http.body.status` turns an error into its HTTP
status, such as `400`, `413` or `415`.
