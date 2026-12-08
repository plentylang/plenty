# Delivery and child construction experiments

These experiments address two design decisions for [multicore actors](../multicore-actors.md): how long to keep a retiring receiver's heap alive, and what an HTTP acceptor should pass to a connection worker. The Plenty controls use the compiler and runtime sources at `726a4f1f6` on x86-64 GNU/Linux. The concurrent experiments use explicit OS threads. A parallel Plenty stage remains to be implemented.

## Stage control and compiler checks

The private stage controller allocates a fixed directory of slots and worker loads. A root reservation counts against both limits immediately. The controller picks the least-loaded worker and rotates ties. Dropping the reservation retires its generation, including when dispatch never started. A worker can publish its own reservation once. An exhausted generation permanently consumes its slot. Placement and mailbox publication use the same directory mutex.

The compiler checks a concrete node, message and error type and the specialized turn, child construction, destruction and copy functions. It follows helpers, callable targets and implicit cleanup. Messages and errors must support the existing copy operation and have independently transferable fields. Nested lists of strings and bytes qualify. A shared handle inside a message fails even when ordinary `copy` can duplicate the handle. `std.bytes.Bytes` can be node state. Its explicit buffer-copy method still needs integration before a message containing that type can qualify.

The regression `parallel_actor_counters_across_pinned_callbacks` reserves two roots in **one** controller. Test-only worker startup admits each on a dedicated OS thread. Both must enter their guarded callbacks before either passes a barrier. The callbacks verify their assigned addresses, increment a shared counter 4,096 times each, saturate a second counter, reject a foreign handle and stop independently. A finite checkpoint budget forces suspension and resumption. A second pair reuses the slots with new generations. The controller checks both totals and zero live heaps after each pair. A separate transition check exercises duplicate and wrong-worker publication, stale reservations and generation exhaustion.

The controller can register counters between runs. It builds a new table of handles to the existing atomic cells and the new cell, then publishes the table only after every allocation succeeds. Registration takes time and temporary space proportional to the number of registered counters. Each root-start or run command carries one reference to the current table. The home installs it before entering actor code, including when resuming a suspended turn. An increment uses the worker’s table and the cell’s saturating atomic update without allocation or a registry lock.

The `counter_publication` regression starts two roots, refuses each successive allocation during registration, then mails the successful handle to both roots. Their first run rejects a foreign handle at the same index as an existing counter and updates both the existing and new counters. The [root-start regression](#starting-one-root-on-its-worker) also uses counters added while a reader is parked.

## Cross-worker mailbox delivery

The private controller gives each admitted root a bounded ring. A sender reserves an entry under the directory mutex and pins the destination's physical heap. The sender then runs Plenty's structural copy on its own thread with allocations charged to that heap. The receiver can continue allocating. Publication under the directory mutex determines FIFO order. An allocation refusal returns `Full(original)` while the same inbox remains open. Closing or replacing it before publication returns `Gone(original)`, including when the copy also failed.

Each physical slot issues a generation-checked delivery key. The allocator serializes free-list access only after the owner publishes that heap. A producer keeps a fallible system-allocated table of its unpublished blocks so a contained trap can reclaim them after abandoning its stack. This costs bookkeeping space proportional to the peak number of live allocations in a copy. The home worker closes the ring and drains committed mail outside the directory mutex. Discard reports an outstanding pin immediately. The owner can open a replacement on a fresh heap and retry the old discard after the last pin leaves.

The two-root regression sends nested lists both ways from guarded callbacks. Each receiver refuses an oversized copy, admits two messages in order and refuses a third while its ring is full. A second schedule pauses the sender between copy and commit, reopens the receiver under the same public address and reserves the replacement's only mailbox entry. Both a complete old copy and a partial allocation refusal must return the original as `Gone`. The replacement's reservation survives rollback and a subsequent send succeeds. With two free entries, a self-send that commits ahead of a paused producer arrives first. A separate controller send checks that dynamically built text survives discarding its source heap. A native regression separately traps a producer after reallocation, checks the receiver's own block survives rollback, and rejects the old delivery key after physical slot reuse.

## Scheduling pinned roots

The private worker owns its admitted nodes, selector and saved handler state. Each stage slot supplies one queue link. Each home worker has a FIFO of runnable slots in the shared directory. Admission queues the first turn. Taking a ticket records the physical incarnation and marks the actor running. At the end of a checkpoint slice the worker puts the actor behind its runnable peers. A completed handler goes to the back only if mail is waiting. A private I/O wait retains its mail without acquiring a ticket. Close removes a queued entry before the slot can be reused.

A sender committing to an idle actor queues it and signals the home worker's nonblocking Linux `eventfd` under the publication lock. Mail arriving during a turn needs no signal because turn completion checks the ring under the same lock. The descriptor stays readable across the interval between observing an empty queue and entering the kernel wait. When physical retirement encounters a pin, the owner records the heap in a fixed bitmap. Releasing the last pin on the closed heap signals that same descriptor. The worker retries pending retirements between dispatches and drains them before leaving its native scope.

The generated two-worker fixture exercises ordinary delivery through this dispatcher. A separate pair of CPU-bound roots on one worker alternates across checkpoint resumes. A barrier forces a send into the empty-check-to-wait interval. Replacement tests replay an old turn completion against the same public address, retain mail while a continuation is marked waiting and check reclamation of the old heap. A worker also returns from its driver while the controller holds a pin. Joining the worker after releasing that pin leaves zero live heaps. The [run observation barrier](#pausing-and-resuming-pinned-roots) uses the same durable wake.

### Home-ready publication and sleeper registration

The pinned stage-control fixture forces six schedules without timing sleeps. A CPU actor yields repeatedly with a clean home-local ticket while a separate OS thread sends mail through `ParallelOperations.send` to an idle peer on the same home. If the publication completes during the CPU slice, the peer runs on the very next turn. If that CPU ticket was already requeued, it runs once before the newly arrived peer. The existing ten-root FIFO case separately covers the eight-ticket cache overflowing across pause and resume.

For an idle home, the fixture publishes either mail or a pause at two points. One gate holds the nonblocking selector probe after it finds no events, while the directory still has no registered sleeper. Published work must dispatch, or the real epoch loop must acknowledge the pause, without entering a blocking poll. The other gate holds the worker just before the kernel wait, after the directory records its eventfd. The descriptor must be unreadable before publication and readable immediately afterward. Both gates use test-only native linker wrappers.

Five temporary faults in the scheduler reproduced the [home-ready model](qualification.md#tests-that-distinguish-the-designs) counterexamples. Clearing a new hint with a pre-turn snapshot, skipping import while the CPU remains ready, and prepending the yielding CPU each failed the peer-order assertion. Relying on an earlier empty-queue or running-state observation each caused an unarmed publication to reach the forbidden poll. These bounded tests check turn order and wake delivery. TLC separately checks liveness under weak worker fairness. Run the native fixture in both compiler modes with `cargo test --lib parallel_actor_counters_across_pinned_callbacks`.

## Pausing and resuming pinned roots

The private controller collects a readiness acknowledgement from each home worker after root admission. It then releases one run permit per worker. Between runs the workers sleep on bounded channels. During a run, a worker checks the pause flag and claims its next ticket under the same directory lock. If it needs to sleep, it registers its eventfd under that lock. The first deadline, cancellation or worker wait failure recorded during the run closes dispatch. Final logical exit wakes idle workers so they can drain physical retirements. Success becomes observable once the last owner completes that drain. Its wake reaches a worker even if the worker has yet to enter the kernel wait.

The controller waits on a separate pause flag. The directory lock orders opening an epoch, closing dispatch, and recording the first result. Each transition updates the controller's flag under its own mutex while the directory remains locked. A pause published before the controller starts waiting stays visible. Every home acknowledges the previous epoch before the controller clears the flag for another run. Ordinary queue operations can continue without waking the controller.

A worker finishes its claimed slice, including any synchronous message copy and node cleanup, and reaps its deferred physical heaps before acknowledging the pause. The controller collects every acknowledgement before returning. Pending mail and checkpointed stacks stay with their owners. A native call can delay this boundary.

The generated regression holds a sender between copying and publication, requests cancellation, and keeps the sender’s own heap pinned as it retires. At return the send has committed, the sender’s heap has been reclaimed and the receiver has yet to handle the message. Further runs deliver it once, report an injected worker wait error, time out while idle, and accept a controller message that stops the final root. Another regression holds the final root’s physical heap past logical exit, cancels and then releases the pin. The controller returns cancellation with zero live heaps. A CPU-bound root paused at a checkpoint completes exactly 1,024 increments across both runs. The public stage and its constructor still use the serial scheduler.

### General stage controller

The `parallel_stage` constructor checks stage capacity, worker count and selector batch size before allocation. The stage stores one mailbox size and checkpoint budget for all root and child admissions. Its controller observes heap bytes by revalidating the published incarnation under the native heap lifetime lock. A reused slot cannot report the replacement's bytes through an old address. Before admission, a rejected root returns its original node. If the worker command channel closes after accepting the node, the controller can report unavailability without returning ownership.

Both controller and callback `stop_actor` reserve an ordinary mailbox slot, including copies already in flight. The home dispatches `Mail.Stop` to the node, then retires it when the callback completes. A full ring or stale address returns false. The controller can add timer records between runs. It reserves all storage before changing the free list, keeping existing timer indices valid across refused and successful growth.

The `parallel_actor_controller_observes_and_reuses_workers` regression exercises two workers with one-entry inboxes on x86-64 GNU/Linux. It checks full and stale stop requests, callback delivery, live heap bytes before and after slot reuse, timer growth under allocation refusal, returned ownership on capacity failure, and repeated shutdown followed by admission. The same regression applies one lifecycle and delivery schedule to the serial and two-worker stages and checks all nine statistics, including failed reconstruction and abandoned child exits. Directory updates count events under the lock already held for delivery, admission or retirement. A compiler regression attempts to transfer an owning stage nested in a class to a worker thread. The [public constructor](../../design/stdlib/actor.md#parallel-stages) applies the same checks to application nodes. The [qualification gates](qualification.md#tests-that-distinguish-the-designs) describe the required native evidence.

## Child construction on the parent worker

The private dispatcher can hand a constructed node and its heap to a different home worker. The constructor opens the bounded mailbox before entering the hook. A message can fill that mailbox, but the child cannot take a turn yet. If the parent's node is still on its checkpointed stack, the scheduler retains the provisional child and retries after the parent returns.

The parent worker calls the ordinary spawn hook with the child heap current. A declined hook, a returned error or a trap releases the provisional child on that worker. The scheduler copies a returned error out before discarding the heap. On success it publishes the node in a preallocated stage slot, transfers the physical heap and its retirement wake descriptor, and queues the first turn under the publication locks. The home enters the fresh stack in `started` and then receives earlier mail. It also owns cleanup if it exits before the first turn. If the home withdraws before publication, the constructor drops the successfully built child and reports its stopped exit to the live parent.

After the first live turn the home keeps the child in its actor dictionary. The preallocated stage slot remains available if dictionary growth fails. The [home-residency experiment](../../design/stdlib/actor-http-home-residency.md) measures that change and exercises pause and retry with a live child in the fallback slot.

The generated `stage_control/child_handoff.plenty` fixture forces early mail into a one-entry ring on two OS threads. A successful hook calls `Context.stop`; the child still starts and processes its queued mail, as the [spawn hook contract](../../design/stdlib/actor.md#the-spawn-hook) requires. The fixture also covers a parked parent, `Nothing`, a heap-backed error, a contained trap and worker exit on either side of publication. The home observes an empty queue before either a successful handoff or a declined hook. In both cases its wake survives the interval before entering the kernel wait. A destructor checks its thread and the test counts its calls. The native last-pin regression keeps a delivery pin across the transfer, exits the constructor thread, then releases the pin while the home is waiting to reclaim the heap.

This fixture supplies both reservations directly. The [handler admission regression](#child-requests-from-handlers) exercises the same handoff from a running actor. The [accepted TCP stream regression](#accepted-tcp-streams-on-pinned-workers) extends this path to TCP nodes. The [TLS child handoff regression](#actor-owned-tls-child-handoff) covers server sessions and certificate rotation.

## Child requests from handlers

On a registered private worker, `Context.spawn` and `spawn_isolated` reserve a home, address, bounded mailbox, heap and activation before returning the address. The mailbox accepts sends immediately. Admission uses the process allocator for scheduler storage and restores the caller's heap before returning. Each activation retains up to 16 accepted requests in call order across checkpoints. The parent worker runs their hooks after a successful handler return, including when the handler requested a stop. A handler error or trap releases its entire unbuilt batch. A hook attempting either spawn operation receives `StartError.Capacity`.

An ordinary hook returning `Nothing` silently releases the child. An ordinary hook error is copied into the parent heap, where allocation refusal turns it into a memory trap. An ordinary error or trap ends the parent and releases later reservations. An isolated hook returning `Nothing`, an error or a trap delivers a [fenced child exit](#child-exits-across-workers) and processing continues.

The generated `stage_control/handler_spawn.plenty` regression starts a grandparent on one worker and constructs the parent on the other. It checks early mail, isolated exits behind a full mailbox, parent state updated after admission, hook-time refusals, the per-handler limit, cancellation of pending siblings, and the exit reason observed by the grandparent. An injected activation admission failure checks rollback and retry. A single-worker schedule parks two parents with pending children, then either resumes both or drops the worker. Both paths check that every address and physical heap is reclaimed.

## Supervised rebuilding on pinned workers

The private stage accepts `Context.restart` for the caller's own child as soon as spawn reserves its address. Each policy belongs to one parent incarnation and uses the serial stage's fixed window. A clean stop, exhausted allowance or failed replacement admission takes the final exit path. An orphan cannot acquire its old parent's policy through address reuse.

On failure or trap, the child's home admits a fresh heap of the original size. Under the directory mutex it rechecks the policy and parent, exchanges the mailboxes, and places one construction record in the parent's queue. The child keeps its address, stage slot and home. Senders can fill the fresh ring immediately. The old home drains the detached ring and retires the old heap after outstanding copies release their pins. An old sender cannot publish to the fresh ring.

The fresh activation travels to the parent worker with its selector unbound. The parent finishes any checkpointed handler before borrowing its node for construction. A successful hook hands the constructed node and heap back to the child's home, which binds the selector and runs `started` ahead of queued mail. An ordinary hook declining a replacement reports the original exit. An ordinary hook error or trap ends the parent. An isolated hook reports its own outcome and makes one attempt. A parent retiring before the hook runs drains the provisional mailbox and releases the replacement.

The generated stage-control regression checks fixed-window exhaustion and renewal, disabling a live policy, stop, failure, trap, allocation refusal, both construction modes, and delivery to the same address. Three two-worker schedules hold the old heap pinned and the parent parked across replacement. The parent sends into the fresh mailbox before the hook runs, then resumes or exits. One schedule retires the parent while the child's exit copy is still pinned. Each schedule checks reclaimed stage slots and zero live heaps.

## Requests across workers

A private stage can reserve a bounded number of request records when it creates its directory. A handler claims a record and a mailbox slot before copying its request into the receiver heap. Publication rechecks both physical incarnations. An unsuccessful admission returns the original message and restores both reservations.

An accepted request keeps its original monotonic deadline on the requester's home worker. That worker checks due records between turns and waits on its eventfd until the earliest deadline. Publishing an earlier deadline wakes an armed worker. Pausing an epoch preserves the deadline. The directory mutex orders answer publication, timeout and receiver retirement, including supervised replacement. A full requester mailbox or a failed answer copy returns the original answer and leaves the request pending. Timeout and receiver loss use the existing record for delivery and alternate with ordinary mail. Retiring the requester releases its records.

The generated stage-control tests exercise two workers exchanging requests through their handler contexts, an interrupted run resumed with a pending deadline, and a supervised child rebuilt at its original address. A separate schedule holds an answer after copying while a timeout or replacement wins, reuses the same record, and checks that the late answer returns its original value. The fixtures also check mailbox credit, allocation refusal, full-mailbox notices and physical heap reclamation.

The directory keeps a sorted deadline list per worker. Finding the earliest deadline takes constant time, insertion walks that worker's pending requests, and retirement scans the configured record table. These costs remain to be measured with the proposed HTTP workloads.

## Worker socket readiness and timers

Each home worker polls its selector before taking a runnable ticket. When its queue is empty, the worker waits on both the selector and its durable wake descriptor until the earliest timer or request deadline. A parked socket call keeps its original deadline and cancellation token. Its private wake can resume the saved callback even when ordinary mail fills the inbox. Public watches use the same bounded mailbox as messages and the same per-activation watch group as the serial stage. A child construction hook has no bound home selector and receives `WaitError.Stream(StreamError.Io(IoError.Unsupported))` if it tries to install a watch. The child can register in `started` on its home.

One-shots, repeating timers and requests share the stage's bounded clock table. A repeating timer can be scheduled for its next period while one notice waits for delivery. Missed periods coalesce. Cancelling removes any outstanding notice. Reclaiming the actor also releases its clocks, including when a supervised replacement keeps the same address.

The generated `stage_control` fixture runs two workers on x86-64 GNU/Linux. One registers a writable UDP watch and parks in a read on the same socket. The other waits for that home to arm its poll, then sends a byte from a timer callback. The reader resumes with an ordinary message or a queued watch occupying its one-slot mailbox. A separate test cancels the stage while the read is parked, sends between runs and verifies the saved read, pending timer and ordinary mail on resume. A single-home test makes a socket readable while a CPU-bound peer is runnable and checks that the reader gets a turn within two dispatches. The clock fixture checks cancellation of queued ticks, coalescing, exhaustion and stale handles after heap replacement. The handoff fixture checks the typed constructor error. The [TCP handoff regression](#accepted-tcp-streams-on-pinned-workers) covers accepted streams. The [TLS child regression](#actor-owned-tls-child-handoff) covers actor-owned sessions. The [native AArch64 run](qualification.md#guarded-stacks-and-host-signals-on-pinned-workers) exercised these fixtures on 4 KiB pages.

## Accepted TCP streams on pinned workers

A private parallel actor node can own a `TcpListener` or `TcpStream`. The compiler recognizes the two standard-library layouts during node handoff. Messages and errors still require an independent copy. The parent creates the listener in its first turn. Its isolated spawn hook calls `accept_now` while the provisional child heap is active. The accepted stream's cleanup entry follows that heap when the hook publishes it. The child can then register its read watch on its assigned worker.

The `tcp_handoff` regression uses two pinned workers and a real loopback peer. Each accepted stream gets the same descriptor number. The fixture records the worker that closes it, counts closes and checks the peer's EOF.

| Scenario | Expected observation |
|---|---|
| The hook accepts and traps | The constructor worker closes the stream. The parent receives the tagged trapped exit. |
| The child traps in `started` | The other worker closes the stream. The parent receives the tagged trapped exit. |
| The child starts a read watch | The home worker receives readiness, echoes a byte, removes the watch and closes on normal retirement. |
| Shutdown after publication and before dispatch | The child's home worker closes the stream. The child never enters `started`. |
| The cleanup table is full | `accept_now` returns `HandleLimit` before the kernel accept. Releasing cleanup entries allows the same queued peer to complete the echo. |

Every case ends with zero live actor heaps. The fixture registers its exit counter after starting the workers and registers a fresh one after shutdown. The same workers increment both during the corresponding runs. The [TLS child regression](#actor-owned-tls-child-handoff) builds on this admission path.

### TCP write backpressure

The `tcp_write_pressure` fixture exercises a saved `std.io.write_all` call on an accepted loopback stream. An isolated child owns the stream on a different worker from the acceptor. The child queues a message for an observer on its own worker, then offers 512 KiB with a position-dependent byte pattern. Small socket buffers and a peer that withholds reads produce a real short send followed by `EAGAIN`. The observer receives its message on the writer's OS thread before the write returns. The controller pauses the stage and checks that the writer's address and generation are still waiting on I/O.

In one run the controller lets the peer drain and resumes the stage. The peer checks each byte through EOF, and the acceptor receives the child's normal exit. In a separate run the controller shuts down while the child is still parked. The writer never returns from `write_all`, and the peer receives exactly the prefix accepted by the kernel followed by EOF. Both cases check closure on the writer's home worker and zero live actor heaps.

Run `cargo test --locked --all-features --lib parallel_actor_accepted_tcp_write_pressure` on GNU/Linux with loopback access. On x86-64, both the fast-compile and optimized executables passed 100 additional process runs each.

## DNS completion on pinned workers

The `pinned_dns` regression calls [`std.net.resolve`](../../design/stdlib/net.md#name-lookup) inside a pinned actor's first turn. A detached native helper runs GNU libc's `getaddrinfo`. The test directs one IPv4 query for a nonnumeric name to its own loopback UDP responder. The responder receives the question and withholds its reply until the fixture has checked that the actor is parked on its private selector. The resolver configuration is local to the test process.

In the completion case, a different actor handles a message on the resolver actor's OS thread and sends the DNS reply. The original actor returns from `resolve` exactly once on its home thread. It separately checks the expected address and requested port. In the shutdown case, a peer starts on the same thread while the query is outstanding. Shutdown reclaims every actor heap and closes the actor's end of the reply socketpair before the UDP responder can answer. The fixture observes EOF at the helper's end, then releases the late DNS reply and waits for the helper to exit. The abandoned callback never returns from `resolve`, including with an error. Both cases check zero live actor heaps and the disappearance of both original sockets from the process descriptor table. The fixture tracks each socket by device and inode because a worker wake descriptor can reuse its number immediately. The platform resolver can continue running after actor shutdown until its own reply or timeout.

Run `cargo test --locked --workspace --all-features --lib parallel_actor_parked_dns_completion_and_shutdown` on GNU/Linux with loopback access. The fast-compile and optimized executables each passed 500 additional x86-64 process runs, with six processes running concurrently.

### Actor-owned TLS child handoff

The private stage accepts the exact standard-library node layouts for `std.tls.ServerConfig` and `std.tls.Session`. During an actor turn, both client and server session constructors rebuild their borrowed configuration recipe in the active heap. The immutable recipe owns its certificate and key data. Each session owns a mutex-protected rustls connection. A compile-time Rust check requires transferable native payload fields in both wrappers. The handle sits in an ordinary storage header inside the stationary actor allocation. The stage transfers exclusive ownership of the child heap before its first turn. Mail and errors continue to require independent copies.

The `tls_child_handoff` regression creates certificate A's configuration in the parent actor's first turn. Its isolated hook accepts a real stream and calls `std.actor.tls.server` with that configuration in the provisional child heap. The parent replaces its configuration with certificate B and admits the second stream on the same listener. Both children run on the other pinned worker. An observer on the parent's worker releases the clients only after both hooks have completed and the parent heap has retired. Each client verifies the chain, hostname and exact DER leaf, sends application data and receives its echo and TLS close notification.

The fixture also traps a child after installation of its socket watch and shuts down a published child before its first turn. In the trap case the parent receives the contained unwrap trap. In each case the fixture checks exactly one close of the accepted socket on the child's home worker, followed by zero live heaps and zero charged bytes. Run `cargo test --locked --workspace --all-features --lib parallel_actor_tls_child_handoff_and_rotation` on GNU/Linux with loopback access. The regression exercises server admission on the private stage. The [whole-request HTTP regression](#whole-request-http-admission-and-drain) covers plain TCP admission. The [parallel HTTPS server](../../design/stdlib/actor-http-server.md#parallel-whole-requests) covers request handling, TLS failures and drain on x86-64. The TLS handoff regression passed in the [native AArch64 run](qualification.md#guarded-stacks-and-host-signals-on-pinned-workers). Sustained ARM HTTPS pressure needs separate measurement.

### Whole-request HTTP admission and drain

The public [`serve_parallel` entry](../../design/stdlib/actor-http-server.md#parallel-whole-requests) runs the existing whole-request HTTP acceptor and connection actors on an explicitly sized stage. The acceptor alone owns the listener. Its isolated hook accepts the socket, copies the factory and configuration and publishes the child to its assigned home. The home installs its watch and constructs its handler. Both the serial and pinned drivers use the same request-completion acknowledgements, drain deadline and stage-owned counters. After admission closes and the last child exits, the acceptor publishes drain completion once. Between epochs the controller can check the signal and the root's address generation while every worker retains its own nodes.

The `http_parallel` regression uses two workers and two real loopback clients. A small socket buffer and a peer withholding reads produce a short write and `EAGAIN` on a 1 MiB response. The second client completes a request on the other worker and initiates drain. When the slow peer resumes after the listener closes, it checks the complete response, and the controller reports two completed requests and a graceful drain. When the peer instead withholds reads until forced shutdown, it receives only a prefix and the controller reports one completed request and an expired drain. If the admission listener fails during startup, a second live actor reuses its slot. The controller detects the retired address generation and returns `ServerError.AdmissionStopped`.

The overlap case holds one HTTP handler inside its callback until a second handler enters on a different worker. For pre-dispatch shutdown, the fixture holds the first child's worker in its selector wait, observes handoff and publication, then cancels the real serving token with zero drain grace. The waiting worker returns after the controller has paused the epoch, leaving the published child for shutdown. Its first socket setup and its factory never run. Every accepted descriptor closes exactly once on its owner worker, the peer observes EOF, and every case ends with zero live heaps and zero charged bytes. Run `cargo test --locked --workspace --all-features --lib parallel_actor_http_admission_and_drain` on GNU/Linux with loopback access. Serial serving uses the original scheduler. The [parallel whole-request](../../design/stdlib/actor-http-server.md#parallel-whole-requests) and [parallel streaming](../../design/stdlib/actor-http-streaming.md) entry points run plain TCP and TLS on pinned workers.

### HTTP completion credit under mailbox contention

The `http_credit` fixture runs the whole-request HTTP acceptor and two connection actors on two pinned workers. It submits two pipelined requests in one loopback write. With the second request already buffered, the first connection finishes its first response and tries to submit `CompletedBy` to admission. The fixture holds the acceptor inside a turn with all sixteen ordinary mailbox entries occupied by committed messages. It then lets the acceptor consume those entries while the sender is inside its actual retry callback. That callback must publish the original completion.

With a free clock slot the retry arrives on the same private one-shot timer that the connection armed. With all four clock slots occupied, the connection instead queues a `Resume`. The first such callback runs while admission is still full and queues a replacement. Issue #1067 fixed a second flag clear during the original callback that could make the replacement look absent. The replacement publishes the completion once space is available. The fixture releases the occupied clocks before draining.

For the return credit, the connection fills its own mailbox before admission can send `Completed`. Admission retains the connection's address on refusal. While that acknowledgement is still pending, the other connection handles a real request, its client reads the response, and its own completion credit arrives. The first connection processes ordinary filler mail with the entire second request still buffered. Only after receiving its own credit does it dispatch the second request. Each run checks three distinct responses, one offer and one credit per completed request, a graceful drain, zero refusals and protocol errors in the HTTP report, and zero remaining actor heaps and bytes.

Run `cargo test --locked --workspace --all-features --lib parallel_actor_http_completion_credit_contention` on GNU/Linux with loopback access. The hooks run only in the fixture, around the original HTTP node callbacks. The [completion model](qualification.md#http-completion-and-drain-model) records its retry and progress assumptions separately.

### HTTP control retry after allocating mail rolls back

A pinned connection that cannot put its own `Resume` into the ordinary inbox can
retain the scalar message in a reserved cell of its physical inbox. The acceptor uses the same
fallback for a refused return credit. Admission allocates sixteen ordinary cells and one private
cell for the refused `Notice.Resume`. Repeated arming coalesces. The owner arms while
executing a callback. At the end of the turn, the scheduler sees the pending
record before the worker can sleep. Published ordinary mail and eligible
internal notices have priority. The owner removes the message under the directory
mutex before dispatching the
same HTTP callback used by an ordinary `Resume`. Retirement drops the record
with the inbox. The [TLA+ comparison](qualification.md#allocating-application-mail-and-retry-after-rollback)
explains why waiting for the last reservation to disappear is insufficient.

The `http_rollback` fixture starts the production connection and acceptor
callbacks with a completed response outstanding, two pinned homes and zero
shared clocks. Sixteen sender threads reserve the connection's entire inbox,
and sixteen reserve the acceptor's. Each sender copies a nested list whose
second row is larger than the receiver's 1 MiB heap. The fixture pauses the
senders after the copy attempt and before unreserving. With no ordinary mail
available, the connection and then the acceptor must each consume and rearm
their backup while both the destination and their own inbox are full. Releasing
the reservations returns the original messages to their senders. Admission
counts one response and the connection receives its credit.

Another run lets one of the acceptor's sixteen reservations publish a small
application message. This earlier ordinary turn returns the credit. Its
already-armed retry then runs and finds no obligation. A lifecycle case cancels
a run with a pending record, shuts down, reuses the address slot and verifies
the new generation stays idle until ordinary mail arrives. All cases release
their actor heaps. Run
`cargo test --locked --lib parallel_actor_http_retry_after_copy_rollback`
on GNU/Linux with loopback access. The fixture enters the HTTP callbacks
directly at completion. The [socket pressure fixture](#http-completion-credit-under-mailbox-contention)
covers the surrounding HTTP exchange.

## Reusable shutdown on pinned workers

The private controller closes admission on every home before it sends a shutdown command. In-flight copies recheck their destination and return the original message if shutdown has started. Each owner discards deferred construction, mail, clocks and child records. An idle node's destructor runs on its worker under trap containment. A parked activation is abandoned with its heap, including its private socket registration. Workers acknowledge only after the last copy pin releases their retired heaps. They keep their selectors, control channels and child endpoints for another run.

The controller can install a fresh root on its assigned worker between runs. Heap or mailbox admission failure returns the original node for retry. The worker runs the [first turn of the new root](#starting-one-root-on-its-worker) before it acknowledges the command.

The generated `stage_control` fixture cancels a two-worker run with an idle parent and child, a parked UDP reader, a saved spawn, an outstanding request and a pending timer. A remote sender holds the idle parent's heap pinned across shutdown. The sender gets its message back, the idle nodes are dropped on their owners, and a trapping destructor still permits cleanup of every heap. The parked reader's destructor never runs. Its UDP port can be rebound after shutdown. The fixture shuts down again, retries a rejected root with the same node, starts a new child, reuses all three clock entries and checks the accumulated counter and free actor slots. Another fixture withholds one home during startup. The controller drains the available home, returns a typed error and keeps admission closed until a successful shutdown retry.

## Stage-owned worker threads

The private stage owns a fixed-size executor. During startup each home takes one executor thread, creates its selector and wake descriptor on that thread, and reports readiness to the controller. Its service loop occupies that thread across runs and explicit shutdowns. Dropping the owner shuts down the actors, closes the command channels and joins the executor. A failed constructor follows the same ownership rules for resources it already acquired.

The lifetime regression runs with the ordinary executor thread entry. It refuses thread creation before any worker starts and again after two successful starts. It separately refuses the second home's wake descriptor and selector while the first home is serving commands. Each failed constructor returns the OS error, joins every created thread and restores the original open descriptor count. A subsequent stage runs two root message handlers at a barrier, shuts down, admits a new root, and drops it on its home during stage destruction. The regression checks the join count and zero live heaps after drop.

## Starting one root on its worker

While the stage is paused, the controller sends the new root to its assigned worker and waits for an acknowledgement. Once admission succeeds, that worker removes the new root's ticket from its own ready queue by slot. It releases the directory lock and dispatches one ordinary scheduler slice. Older runnable actors keep their places. A checkpoint leaves the root queued for a later run, and a socket wait leaves it parked. If the root stops, returns an error or traps in that slice, `start` returns the admitted address and sends to it already report `Gone`. Admission failure still returns the unstarted node.

The `root_start` fixture parks a UDP reader during its first turn, pauses a run at its deadline, and makes the socket readable. Further starts leave the reader, two peers' queued messages and a checkpointed root untouched. A parent can construct a child in its first turn. The child's own first turn and the parent's exit notification wait for an ordinary run. The fixture checks the resumed socket byte, the final checkpoint count, retry with the refused node and zero live heaps.

## Child exits across workers

A constructed child keeps its parent's address, physical incarnation and spawn tag. When a child handler stops, fails or traps, its worker closes the child's mailbox and records the parent's current mailbox position under the directory mutex. The child's address slot holds the notification until the parent takes it or closes its own mailbox. A full ring can still accept an exit. A failed handler's error is copied into the pinned parent heap outside the mutex. If the copy cannot fit, the notification carries `Trapped(Memory)`. Parent retirement during the copy discards the result and releases the pin.

The parent may deliver earlier ordinary mail while the copy runs. Once it reaches the recorded position it waits for the exit payload. Later ordinary mail and later exits stay behind it, even if a later copy finishes first. Fences use equality against a wrapping read position. Every outstanding fence lies within one bounded mailbox of that reader, and the reader cannot pass the first fence. This also handles two exits recorded at the same position.

The generated `stage_control/child_exit.plenty` regression fills a one-entry mailbox with the child's final send and pauses the worker just before publishing its exit. The parent consumes that message and accepts a newer one. A sibling finishes at the same fence while the first exit is paused. The parent observes both exits in retirement order before the newer message. The fixture starts the read position at `u64.MAX`, exhausts one child address generation, and checks reclamation after normal stop, a heap-backed error, a trap, a refused error copy and parent retirement during publication.

## Native heap ownership and trap recovery

The native router now reserves one address range for the process and assigns each occupied slot to one OS thread. The owner dispatches the guarded stack and retires the heap. It has exclusive access to the free lists until it publishes a delivery key. After publication the owner and pinned producers use the same allocator lock. A retiring owner removes each descriptor from the shared registry and releases the registry lock before closing it. Process-wide heap and stack queries read published counters without borrowing another owner's allocator or activation. The serial stage keeps its existing controller rule. A private native entry admits dedicated test workers after the controller has prepared the range. It uses the same alternate signal stack setup as ordinary Plenty workers and restores the thread’s previous stack configuration on return.

The regression `worker_heaps_contain_a_trap_while_two_guarded_stacks_are_parked` compiles a Plenty program with three single-worker stages. A serial stage on the original thread and two dedicated workers enter their `started` handlers together. Each creates and watches an actual selector inside its own heap. Test barriers then force this sequence.

1. All three live handlers identify different physical slots. Attempts to query or discard another worker’s slot return the invalid-heap result.
2. The serial actor and one worker allocate 32 KiB buffers under separate 128 KiB limits and yield at budget checkpoints. Their schedulers verify the actors are parked and the process totals include all three heaps and stacks.
3. The other worker tries the same allocation under an 8 KiB limit. Unwrapping the refusal traps the actor. The test pauses its selector close while a healthy worker creates and discards another heap. Before either parked handler resumes, the test observes exactly one close on the owning thread and verifies the descriptor is invalid.
4. Both survivors resume with their buffer contents, checksum and open descriptors intact. Each makes a fresh 4 KiB allocation and observes the charge on its own heap. Each stops normally and closes its selector once. After the workers join, the process reports zero live heaps, used bytes, committed bytes and reserved stack bytes. The program repeats the sequence with fresh threads in the same process.

Run `just test --filter worker_heaps_contain` on GNU/Linux. On x86-64 the standalone fixture passed 100 process runs in each compiler mode, with two lifecycles per run. It exercises generated Plenty handlers and the native router. The [cross-worker mailbox regression](#cross-worker-mailbox-delivery) extends this coverage to lifetime pins during retirement. The [native AArch64 run](qualification.md#guarded-stacks-and-host-signals-on-pinned-workers) also passed the worker heap isolation test on 4 KiB pages.

## Delivery during restart or memory pressure

The delivery experiment pauses a sender after it has copied one of two leaves. Another thread replaces the receiver under the same public address and reserves the replacement mailbox. On resume, the old sender can either finish copying or encounter an allocation refusal. In both schedules it returns `Gone` with the original leaves and leaves the replacement reservation intact. Rolling back the copied bytes takes the old heap’s live charge to zero. A separate lifetime pin still prevents reclamation until the sender releases it. With receiver growth in place of restart, the second leaf fails, the caller gets `Full`, and the receiver keeps its own allocation. The two native tests passed in 100 repetitions. Removing the incarnation check or letting an old abort clear the new reservation each made the restart test fail.

The native harness models a one-entry mailbox and a two-leaf copy with a byte counter, ordinary Rust-owned buffers and synchronized heap identity. It exercises interleavings on two threads. It does not execute Plenty's allocator or trap recovery on two threads.

The serial Plenty control exercises the real destination allocator. Two empty actor heaps each have an 8,192-byte limit. A send containing 40 lists of 32 integers fails; the returned value compares equal to the original and the receiver's live-byte count returns to zero. Over the same operation the runtime's committed-byte counter rises from 0 to 8,192 (pages made writable). A message containing one list of 256 integers then fits the fresh receiver and is refused by the receiver that handled the failed copy. Ten lists of 32 integers still fit that receiver. Its freed blocks are reusable within their size classes; the heap's bump pointer has advanced. Equal live-byte counts alone cannot predict whether a later message fits.

**Design decision.** Key both publication and rollback to the reserved incarnation. Keep mailbox capacity, live bytes and permission to reclaim a physical heap as separate conditions. If a replacement opens before rollback finishes, budget both physical heaps against the existing process limit. The [delivery protocol](runtime.md#delivery-while-another-handler-runs) specifies when to return `Gone` or `Full`. The [cross-worker mailbox regression](#cross-worker-mailbox-delivery) now exercises the allocator and the commit race. Publication ordering still needs qualification on native AArch64.

To reproduce, use the commands in `experiments/actor-delivery/README.md` at commit `c66532a0e` (local PR #1586). The control and protocol model are independent executables.

## HTTP child construction and worker handoff

The HTTP acceptor's spawn hook accepts the stream and makes a TLS session from its borrowed configuration while the child's heap is current. The child's `started` already installs the connection watch, runs the user factory and builds the HTTP buffers. No existing HTTP connection watch has to migrate. Three public-API probes, each compiled and run 20 times, separate the ownership questions:

| Execution path | Observation |
|---|---|
| Accepted TCP stream moved to an ordinary worker | The worker registered the stream on its own selector, received its read event, echoed one byte, unregistered and closed. The peer received the byte and EOF. |
| Server TLS session created on the system heap, moved to an ordinary worker | The creating thread dropped the server configuration before handoff. The worker completed a certificate-verified localhost handshake using in-memory TLS records and decrypted one application byte. |
| Isolated spawn on the shipped serial actor stage | A hook accepted a stream and trapped before returning a node. Another hook returned a child with the second stream and that child trapped in `started`. The parent received both tagged `Down(Trapped(Unwrap))` notifications and both peers observed EOF without explicit child closes. |

The TLS worker probe followed the system-heap path. In an actor, the runtime reconstructs private settings from the admitted configuration recipe. As a separate serial control, the existing `tests/fixtures/actor/tls_rotation.plenty` parent-retirement case (mode 5) completed 100 lifecycles with the child finishing the handshake after the parent heap was discarded; it reported `clean 100`. Neither control transfers that actor-private graph between threads.

**Design decision.** Hand off the provisional heap containing the socket, native session and node produced by the existing hook. The parent lends its configuration only while constructing the session. Keep the listener watch on the parent and install the connection watch in the child's first turn on its assigned worker. Publish ownership once; trap or cancellation before publication leaves cleanup with the constructor, and retirement after publication belongs to the home worker. Keep the existing isolated-construction outcome in both cases. The [TLS child regression](#actor-owned-tls-child-handoff) exercises actor-owned native cleanup and configuration rotation. Generic handler fields still need their own handoff checks.

For a future node that needs destination construction, separate the construction input type from the node type. A whole-node movability check sees every variant and field even if the session or user handler is absent during handoff. Carry the owned unwatched stream, eligible factory data, HTTP config and a snapshot of the native TLS recipe. Preserve certificate selection order, private key material, client-auth and trust settings, revocation lists, ALPN and version/cipher policy. The home worker can reconstruct private settings from that snapshot without retaining a reference into the acceptor. This alternative needs its own fallible copy, key-lifetime and containment review.

To reproduce the three standalone controls, use `experiments/actor-handoff/README.md` at commit `bbfa958b9` (local PR #1587). The two socket controls need local loopback access. EOF demonstrates closure to the peer. The [accepted TCP](#accepted-tcp-streams-on-pinned-workers) and [TLS](#actor-owned-tls-child-handoff) regressions also instrument the owning worker and detect a duplicate close.

## Serial supervision controls

Two existing generated-Plenty fixtures fix the lifecycle expectations across these boundaries. `tests/fixtures/actor/budget_rebuild.plenty` delivered `Reply.Gone` in all four combinations of ordinary/isolated spawn and declined/failed rebuilding, then reported zero live heaps. In `budget_supervision.plenty`, the child trapped, its parked parent resumed before the replacement was constructed, and the final counts were one trap, one restart and zero live heaps. These controls passed on the same compiler used for the spikes. Keep both when exercising retirement and child construction on different workers.
