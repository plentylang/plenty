# Fetch an upstream resource from an actor

A proxying handler can accept a request, submit a blocking GET, and return
to the stage while it waits. The example runs the HTTP server on two pinned
workers with one additional worker for the outbound request. Start an HTTP
origin on `127.0.0.1:18080` serving `/resource`, or edit the `upstream` constant.
From the repository root run `plenty examples/actor_http_fetch.plenty`. It
prints its loopback port. Request `/fetch` at that port for the upstream
body, `/health` to check the stage, and `/stop` to shut it down.

```plenty build
{{#include ../../../../examples/actor_http_fetch.plenty}}
```

A client can select `/fetch` but cannot supply an arbitrary origin. The
worker accepts a copied URL, passes its deadline and cancellation token to
[numeric_get](../../design/stdlib/http-client.md#numeric-get-for-blocking-workers),
and accepts at most two redirects. Both the HTTP body limit and the pool's
output limit are 16 KiB. The 1 MiB per-job allocation budget also covers URL
parsing, temporary headers, buffering, and growth of the result. A response
larger than the configured body limit fails without publishing a partial body.

One request can occupy the worker and its job slot. A concurrent `/fetch`
receives 503 and `/health` on a different connection can run immediately. A timed-out job yields 504,
an unsuccessful upstream response yields 502, and worker allocation refusal
yields 503. On completion the connection actor takes its own job result and
sends the response. On `Event.Stopping` the handler abandons its pending job and sends 503.
When the connection actor retires, dropping its outstanding job also requests
cancellation from the [pool](../../design/stdlib/actor-blocking.md). A client
may half-close its sending side and still receive its response. A timed-out
or abandoned job keeps its worker slot until the native call returns. The
explicit pool drain waits for running jobs before exit.
