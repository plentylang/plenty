# TLA+ models for Plenty

Use this suite when changing concurrency protocols whose correctness depends on
event order. Each model lives with its finite TLC configurations and a guide
mapping its actions to the code that must implement them.

| Model | Protocol and bounds |
|---|---|
| [Blocking job slot reuse](actors/blocking-slot/README.md) | Two generations share one slot across timeout, cancellation, worker return and result-claim release. |
| [Pinned blocking completions](actors/blocking-completion/README.md) | Two jobs, a one-notice scan budget, a busy or parked home, actor restart and pool reattachment. |
| [Home-local checkpoint queue](actors/home-ready/README.md) | One repeatedly yielding CPU actor, one peer published from another worker, and pause across the last-local-ticket sleep boundary. |
| [Actor worker wake](actors/worker-wake/README.md) | Two pinned workers, one parked writer, one local peer, one remote sender and repeated pauses. |
| [Kill and worker sleep](actors/worker-kill/README.md) | Two pinned workers, one actor that always yields, two that wait for mail, a kill for each, messages, exits and repeated pauses. |
| [Connection pool handoff](actors/pool-handoff/README.md) | Up to three borrowers share one or two places across timeouts, cancellation, actor death, idle expiry and close. |
| [Actor mailbox restart](actors/mailbox-restart/README.md) | Two producers can copy across a receiver retirement or same-address replacement, with one mailbox entry per incarnation. |
| [Pinned child handoff](actors/child-handoff/README.md) | Two workers transfer one admitted child and its cleanup authority across cancellation and shutdown, with one optional resource and one copy pin. |
| [Direct HTTP completion](actors/http-direct/README.md) | Two workers publish up to three responses into one saturating stage counter before decoder reuse and retirement. The driver snapshots after all homes quiesce. |
| [Historical HTTP completion credits](actors/http-completion/README.md) | Two admitted connections share a one-slot acceptor mailbox, retry credits to one-slot child mailboxes and drain up to three responses. |
| [Historical HTTP credit retries](actors/http-retry/README.md) | Two clients, one-slot inboxes, private timers and self-Resume under finite and repeated contention. |
| [HTTP allocating mail rollback (credit-era model)](actors/http-rollback/README.md) | Two producers can roll back partially allocated payloads in a two-slot inbox while a client or acceptor retains HTTP control mail. |

## Run the checks

Install Java on your path (tested with OpenJDK 25) and Python 3. Obtain the
official TLA+ Tools 1.7.4 jar once. For example, from the repository root:

```sh
curl -fL https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar -o /tmp/tla2tools-1.7.4.jar
python3 verification/tla/check.py --jar /tmp/tla2tools-1.7.4.jar
```

The runner verifies the jar's SHA-256 before starting TLC 2.19, then runs the
registered cases offline. Each invocation gets its own temporary directory for
TLC's extracted modules and state graph. TLC 2.19 needs permission to open a
Java RMI socket even for a single local checker worker. The default checker
runs breadth-first with one worker, a fixed fingerprint polynomial and seed,
and a 512 MiB Java heap. To run one model, append its directory name, such as
`actors/worker-wake`. Redirect stdout to retain the complete results and
counterexample states.

The command succeeds when each positive configuration finishes exploration
and each negative control produces its expected counterexample.
It exits with an error on an unexpected pass, an invariant violation in a
liveness control, a parse error or a tool failure.

## Add a model

1. Give the protocol its own directory, TLA+ module and TLC configurations.
   Bound the participants, pending events and resources explicitly. Keep
   interleavings at the lock, publication and native wait boundaries visible.
2. Describe the implementation mapping, safety properties, fairness assumptions
   and omissions in the model's README. Name the runtime test that exercises the
   corresponding implementation, or identify the evidence still needed.
3. Include a positive configuration and a small change that should break a
   specific property. Register the module and cases in `MODELS` in
   [check.py](check.py). A safety control names the expected invariant. TLC identifies its failure in the trace. Temporal controls put their single
   named `PROPERTY` on the last line of the configuration. TLC 2.19 reports
   temporal failures collectively, so one property identifies the failed claim.
4. Run the suite and record the bounds, distinct-state count and interpretation
   of the counterexample. Update the source mapping when the implementation's
   ordering changes. Counts are evidence for a particular model revision.
