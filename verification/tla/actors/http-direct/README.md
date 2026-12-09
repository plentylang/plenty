# Direct HTTP completion and forced drain

Two connection actors on separate homes each finish a response. One can
also reset its decoder and serve a second pipelined request. Both increment
the same stage-owned request counter. Run the bounded checks from the repo
root with the pinned [TLC runner](../../README.md#run-the-checks).

```sh
python3 verification/tla/check.py --jar /tmp/tla2tools-1.7.4.jar actors/http-direct
```

## Implementation mapping

- `FinishWire` observes the [HTTP connection](../../../../stdlib/std/actor/http/server.plenty)
  reaching its finished response state with both the reply and transport output
  queues empty. The downstream peer can still disconnect before reading.
- `ReadCounter` and `Publish` model the shared saturating counter in
  [AtomicCounters.increment](../../../../stdlib/std/actor.plenty). A successful
  compare-exchange publishes the increment. A stale comparison reloads the
  competing value and retries. At saturation the connection observes the limit
  and can proceed. The model records published ticket identities independently
  so exact accounting can still be checked in the saturated run.
- `Reuse` resets the connection's decoder for its next pipelined request.
  `Retire` models ordinary retirement after finishing the current response.
  Both require its publication. The real server can also retire an incomplete
  response after I/O errors or discard a suspended connection at shutdown.
  Forced discard is represented by quiescence at any phase.
- `Down` removes the retired connection from admission's register. The graceful
  branch of `BeginShutdown` requires stop and an empty register. Delivery of
  drain broadcasts and publication of the drained flag are abstracted here.
- The forced branch begins at deadline expiry. `Park` allows each home to
  stop separately, with further work possible on an active home. In the
  parallel implementation the deadline signals a pause, `ParallelControl.run`
  collects all owners before returning to the driver, and the driver checks
  its deadline between runs. `Join` represents each shutdown acknowledgement
  after physical retirement. The serial stage already has a single idle
  owner between runs.
- `Snapshot` reads after every home has stopped and acknowledged. A connection
  paused after flush but before publication contributes zero for that response.
  A connection that publishes before parking contributes one, even if the
  deadline has elapsed or it never reaches decoder reset. This is a snapshot
  of completed publications at quiescence.

## Checks and boundaries

TLC 2.19 explored 292 distinct states with patient drain, 1,300 with a
deadline and 856 with a deadline and a counter limit of one. The first two
use limit three for at most three requests. In each positive run TLC checks
the capped published total, publication before reuse and ordinary retirement,
graceful exit after all completions, an exact final report, and eventual
return after a stop. The patient run assumes weakly fair worker service.
The deadline runs require eventual pause, retirement acknowledgements and
controller progress even if a connection stops making progress.

| Injected fault | Required counterexample |
|---|---|
| `BeforeFlush` lets a connection publish while serving | `ExactCount` finds a published ticket with no flush. |
| `DoubleCount` repeats an already published increment | The counter exceeds the number of distinct published responses. |
| `LostUpdate` permits a write based on a stale counter read | Two responses publish and one increment disappears. |
| `EarlyReuse` resets the decoder before publication | `PublicationOrder` finds an uncounted reused ticket. |
| `EarlyRetire` closes the finished response before publication | `PublicationOrder` finds an uncounted retired ticket. |
| `SnapshotAtDeadline` freezes the report at expiry | A home still publishes before it parks, and the final report misses it. |

The stage counter handle is valid for both workers throughout this model.
The model abstracts timer scheduling, HTTP parsing, TLS, I/O failures,
admission of new connections and memory allocation. The [runtime integration
tests](../../../../tests/test_std_actor_http_server.rs) exercise HTTP and stage
behavior. The [parallel actor checks](../../../../src/threading/parallel_actor.rs)
exercise the worker protocol.
