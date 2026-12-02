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

Extract the decision logic of a small application scheduler based on the
[tutorial's worker-pool examples](../tutorial/11-concurrency/scheduler-window.md).
Give the scenario two job IDs, one worker slot and one queue slot. Explore
admission, worker completion, a stop request, and the outcomes of trying to
cancel a queued job. Include the race in which the worker claims that job before
cancellation takes effect. Keep job bodies and the native pool behind the driver.
Use a real worker pool in a companion integration test for the handoff contract.

Check that each accepted job produces at most one terminal outcome, that an
admission refusal leaves the job with the submitter, and that shutdown completes
only after every accepted job has a terminal outcome. Check for a nonterminal
state with no enabled event in the modeled environment.

Seed a bug by treating a cancellation request as a terminal outcome before
confirmation. For example, the pool accepts a job, a stop request makes the
scheduler ask to cancel it, and the worker claims it before the driver can
cancel it. Cancellation reports that the job is already running, and the
worker later completes. A broken transition can emit both cancellation and
completion for the same job. The corrected transition waits for a successful
cancellation or a worker outcome before emitting a terminal result.

The checker should report the modeled events in order, indicate which were
delivered to the transition, and show the job state, emitted outcomes, and
violated property. Replay the delivered events in a normal Plenty regression
test. After the fix, the same sequence should yield one terminal outcome, and
exploration of the finite scenario should complete.

## Decide what to generalize after the experiment

The experiment succeeds if the live driver and harness call the same transition
function, the seeded bug produces a replayable trace, and the corrected scenario
finishes within practical test-suite limits. Record state counts and elapsed
time, and document which driver orderings were assumed and how they were tested.

Try a second application with different events, such as a Sans-I/O session
receiving EOF while a close timeout is pending, before designing a common
interface. Share mechanics that recur, such as exploration and trace formatting.
Keep event semantics and properties with the application. Plain code and a test
harness are enough for the experiment. A standard module, dedicated command,
language syntax, and translation to TLA+ are separate design decisions.
