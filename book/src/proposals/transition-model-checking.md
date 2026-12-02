# Model checking Plenty transition logic

**Proposed for exploration.** See the [tooling investigations](../backlog.md#tooling-investigations)
for priority.

## Share the decision code

Plenty checks ownership, worker eligibility and some patterns that can block
joins or shutdown. The [bounded-channel rules](../design/facilities/03-concurrency/channels.md#what-the-rule-does-not-decide)
leave application-level questions open. Can cancellation race with completion
and report a job twice? Can shutdown lose a job that was already accepted?
These questions depend on which events arrive and in what order.

Let applications check a small, explicit state machine using the same Plenty
function that makes those decisions in production. The application supplies a
finite scenario, the events that can occur, and the properties to check. The
checker visits every reachable state in that scenario and reports the event
sequence that leads to a violation. This takes the state-and-transition approach
from [TLA+](https://lamport.azurewebsites.net/tla/high-level-view.html). The
existing [Sans-I/O session proposal](sans-io-protocols/contract.md#time-and-external-dependencies)
describes a similar boundary for networking.

## The boundary between a transition and its driver

A transition takes an explicit state and one event. It returns an updated state
and a bounded list of requested actions. It must terminate, behave deterministically
for the supplied inputs, and avoid waiting or consulting external state. The
driver performs the requested actions and feeds back any outcomes that can affect
later decisions. Time, cancellation, admission failure, and other external
observations enter as events. Production state can mutate in place if exploration
can give each branch an independent copy. Use small value state and review the
reachable calls by hand in the prototype.

A driver must serialize events at the transition boundary. For example, an
instruction to start a job puts the protocol in a pending state. Worker admission
and refusal are separate outcomes if either can happen. The harness must model
which outcomes the driver can deliver and which orderings it guarantees. A
transition is one step in the model. The driver is responsible for making that
step correspond to how the application processes events.

## Explore a finite scenario

Start with plain Plenty and a breadth-first search in a test harness. A scenario
defines the initial application and environment state, enumerates enabled events,
and models how requested actions change the environment. Its limits specify
such things as available job IDs, worker slots, queue capacity, and allowed
external failures. Completeness depends on the event generator covering all
behaviors claimed for that scenario.

Compare states by value. The comparison must include all application and
environment state that can affect future events or checks, including pending
actions and any property-monitor state. Reusing an incomplete state key can
silently skip a counterexample. Retain one predecessor and its event for each
new state so a failure can show a shortest trace in the modeled steps. An
invariant on a transition can also inspect the emitted actions before the
successor is deduplicated.

Check invariants, forbidden transitions, and nonterminal states with no enabled
events. The scenario explicitly identifies successful terminal states. If a
worker or timer can still wake the system, the scenario must supply that wake
as an enabled event. A cycle can still prevent progress even if every state
has an enabled event. A later liveness check would need a way to express
fairness and other progress assumptions.

Report whether exploration completed, found a violation, or stopped at a
resource limit. Report the scenario bounds with every result. An unexpected
transition error, harness failure, or exhausted search budget leaves the check
incomplete. An explicitly modeled operation failure is an ordinary event.
A complete run establishes the checked properties only for reachable states
under the scenario's bounds and assumptions. Driver fidelity, native thread
scheduling, and synchronization internals require their own tests.

## Start with scheduler shutdown

Use a small application scheduler based on the
[tutorial's worker-pool examples](../tutorial/11-concurrency/scheduler-window.md).
Give the scenario two job IDs, one worker slot and one queue slot. Explore
nonblocking admission, worker claims and completion, stop, and cancellation.
Keep job bodies and native pool operations behind the driver.

The driver takes ownership of the future when submission succeeds and returns
the original job on refusal. On stop, it closes admission and requests
cancellation of outstanding futures. [`Future.cancel()`](../design/facilities/03-concurrency/futures.md)
returns `True` when cancellation succeeds and `False` after the worker starts
or completes. Use the result of consuming each future as the single source of
terminal outcomes, including `FutureError.Cancelled`. The scheduler may proceed
to native pool shutdown once every accepted job has been accounted for.

Check that each accepted job produces at most one terminal outcome, that an
admission refusal leaves the job with the submitter, and that the scheduler
cannot close with any accepted job unaccounted for. Check for a nonterminal
state with no enabled event in the modeled environment.

### Runnable spike

From the checkout, run `plenty examples/transition_model_checking/main.plenty`.
The finite harness and the real-pool probe both call the same job transition
and shutdown predicate. The harness retains a predecessor for each visited state
and replays the reported event sequence through the model.

The seed deliberately emits an outcome on a cancellation request. The shortest
trace is admit, stop, cancel, collect. Cancellation succeeds on that path, so
collecting the cancelled future exposes the duplicate. A second replay inserts
a worker claim before cancellation and a worker finish before collection. Both
traces expose the seeded bug and pass with the correction.

The corrected search exhausted 107 reachable states. It reached both a refused
admission and shutdown after accounting for two accepted jobs. Projecting the
visited-state key onto scheduler status and the property monitor, with the
worker phase and pending cancellation omitted, cut exploration to 11 states
and lost the two-job shutdown path. The probe also held a worker with a channel
gate and filled its queue. A further submission returned its original closure.
Cancellation returned true for the queued job and false for the running and
completed job. Shutdown became eligible only after both futures were collected.

The compiled probe passed 20 repeated runs with Plenty 0.9.6. Median elapsed
time was about 3.3 ms on the development machine, including process startup and
the real-pool probe. The model assumes one offer per job and no offers after
stop. After stop the modeled driver attempts cancellation on each outstanding
future before collecting it. The model omits when cancelled queue entries
release capacity because admission is already closed. It models full-queue
refusal. Allocation failure, retry, and concurrency within the driver are
outside the scenario.

## Decide what to generalize after the experiment

Try a second application with different events, such as a Sans-I/O session
receiving EOF while a close timeout is pending, before designing a common
interface. Share mechanics that recur, such as exploration and trace formatting.
Keep event semantics and properties with the application. Plain code and a test
harness are enough for the experiment. A standard module, dedicated command,
language syntax, and translation to TLA+ are separate design decisions.
