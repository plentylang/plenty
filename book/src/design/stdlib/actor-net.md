# `std.actor.net`

Read-only text inputs accept whole strings and scalar-aligned substring views; see
[Text inputs and substring views](text-input-views.md) for borrowing and native-copy contracts.

TCP for [`std.actor`](actor.md): a listener that starts one actor per
connection, a connection with bounded buffers and deadlines, and connect and
name lookup that do not block the stage. A connection's buffers are allocated
in its actor's heap when it is admitted; handling readiness and timers
allocates nothing. A trap in a connection actor closes that connection only.

Supported target: x86-64 Linux, as for [`std.actor`](actor.md).

Connection cursor arithmetic is bounded by the allocated input/output buffers;
invalid consume/commit/forward counts retain their existing `NetError` causes.
Output reservation compares the requested count with remaining space without
first adding it to the cursor, so even an `i64.MAX` request cannot overflow that
comparison. Deadlines beyond the clock range clamp to the last instant.
`Listener.refused()` is an observation-only total and saturates at `i64.MAX`;
the live-child count remains an exact admission count. A matching `Down` when
no child is live returns `NetError.Stream(StreamError.Io(IoError.InvalidInput))`
before changing that count.

A server echoes one connection. It also starts a client as its own child,
under a different tag. The client dials it and checks the echo:

```plenty
from std.actor import Address, Context, Mail, StageCounter, StartError, TimerError, heaps_live, StageError, stage
from std.actor.net import Admission, Connection, Dialing, Limits, Listener, connection, dial, listener
from std.net import NetError, SocketAddress, listen, loopback_v4
from std.ready import WaitError
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

type Fault = AllocError | NetError | TimerError | StartError | IoError | OverflowError[i64]

# Spawn tags: the listener's connections and the client.
const connection_tag: i64 = 0
const client_tag: i64 = 1

pub enum Step:
    Waiting(SocketAddress)
    Dialing(Dialing)
    Talking(Connection)

# The client verifies the entire reply when the peer finishes sending.
pub class Client:
    pub step: Step
    pub echoed: StageCounter

    pub def started(self: &mut Client, context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        match &self.step:
            case Step.Waiting(address):
                self.step = Step.Dialing(dial(address, &seconds(5), context)?)
            case _:
                pass
        Ok(())

    pub def receive(self: &mut Client, mail: &Mail[i64, Fault], context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        match &mut self.step:
            case Step.Dialing(attempt):
                match attempt.handle(mail, context)?:
                    case Some(stream):
                        mut call = connection(stream, &Limits(64, 64, seconds(5), seconds(5)))?
                        call.start(context)?
                        call.write(b"hello, actors", context)?
                        call.shutdown_write(context)?
                        self.step = Step.Talking(call)
                    case Nothing:
                        pass
            case Step.Talking(call):
                events = call.handle(mail, context)?
                if events.ended:
                    if call.available() == len(b"hello, actors") and call.input().matches(call.input_start(), b"hello, actors"):
                        context.increment(self.echoed)
                    call.close(context)?
                    context.stop()
            case Step.Waiting(_):
                pass
        Ok(())

# Serves connections and stops once its one connection and the client have
# both stopped.
pub class Server:
    pub listener: Listener
    pub ended: i64
    pub echoed: StageCounter

pub enum Node:
    Serving(Server)
    Echoing(Connection)
    Calling(Client)

    pub def started(self: &mut Node, context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        match self:
            case Node.Serving(server):
                server.listener.start(context)?
                context.spawn(client_tag, 65536)?
            case Node.Echoing(echo):
                echo.start(context)?
            case Node.Calling(client):
                client.started(context)?
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[i64, Fault], context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        match self:
            case Node.Serving(server):
                server.listener.handle(&mail, context)?
                match mail:
                    case Mail.Down(_, _, _):
                        server.ended += 1
                        if server.ended == 2:
                            context.stop()
                    case _:
                        pass
            case Node.Echoing(echo):
                events = echo.handle(&mail, context)?
                if echo.available() > 0:
                    echo.forward(echo.available(), context)?
                if events.ended and echo.available() == 0:
                    echo.shutdown_write(context)?
                if not echo.reading() and echo.pending() == 0:
                    context.stop()
            case Node.Calling(client):
                client.receive(&mail, context)?
        Ok(())

    # Builds each child by its tag: a connection's actor, with its buffers in
    # the child's heap, or the client.
    pub def spawn(self, tag: i64, child: Address, context: &mut Context[i64, Fault]) -> Result[Option[Node], Fault]:
        match self:
            case Node.Serving(server):
                if tag == client_tag:
                    return Ok(Some(Node.Calling(Client(Step.Waiting(server.listener.local_address()?), server.echoed))))
                match server.listener.accept()?:
                    case Some(echo):
                        Ok(Some(Node.Echoing(echo)))
                    case Nothing:
                        Ok(Nothing)
            case _:
                Ok(Nothing)

def main() -> Result[(), AllocError | IoError | StageError | WaitError | NetError]:
    socket = listen(&loopback_v4(0u16), 16)?
    limits = Limits(4096, 4096, seconds(30), seconds(30))
    server = listener(socket, limits, 100, 65536, connection_tag, Admission.Refuse)?
    mut actors = stage[Node, i64, Fault](8, 4, 8)?
    actors.add_timers(8)?
    echoed = actors.add_counter()?
    actors.start(Node.Serving(Server(server, 0, echoed)), 65536).unwrap()
    actors.run(&deadline_after(&monotonic_now(), &seconds(10)).unwrap(), &CancellationToken()?)?
    stats = actors.stats()
    print("verified replies", actors.counter_value(echoed).unwrap())?
    print(stats.started, stats.stopped, heaps_live())?
    Ok(())
```
```output
verified replies 1
3 3 0
```

The repository's `examples/actor_echo.plenty` is a longer echo server: a
connection whose first byte is `X` traps, and only that connection closes.

## Listening

A `Listener` belongs to one actor, which watches the socket and starts a child
actor for each connection. Call `start` from the actor's `started` and pass
every mail to `handle`. On readiness, `handle` spawns one child with the
listener's `tag` and heap limit; the actor's [spawn hook](actor.md#the-spawn-hook)
then calls `accept`, which accepts the connection and allocates its buffers in
the child's heap. A `Down` from a child with the listener's tag frees its
place; `handle` ignores readiness of other handles and other children's
`Down`, so the actor can watch other handles and start other children under
other tags, as the client in the example above is.

At most `capacity` connections are live. A connection that arrives at capacity,
or when the stage has no free slot or heap, is handled by `Admission`:

| `Admission` | At capacity |
|---|---|
| `Pause` | Stops accepting until a connection ends. Arrivals wait in the kernel's backlog; once it is full the kernel drops further attempts, so peers wait on their own connect timeouts |
| `Refuse` | Accepts and closes the connection at once, so the peer sees it end without data. `refused()` counts them |

Pause suits short connections and load bursts; Refuse tells peers at once,
which suits clients that retry elsewhere. At the descriptor limit
(`NetError.HandleLimit`), both stop accepting until a connection ends.

## Connections

A `Connection` owns its stream and two buffers sized by `Limits`. Call `start`
from the actor's `started`, and pass every mail to `handle`; it reads, writes
and checks deadlines, and returns what happened as `Events`:

| Field | Meaning |
|---|---|
| `mine` | The mail was about this connection |
| `received` | Bytes this mail added to the input |
| `ended` | The peer finished sending; no more input will arrive |
| `writable` | Output space freed after `write` accepted less than it was offered |
| `drained` | All output has been sent |
| `expired` | `Option[Expired]`: a deadline passed; see [Deadlines](#deadlines) |

`handle` acts only on `Mail.Ready` for its own socket, so one actor can hold
several connections. Each mail reads at most once and
writes at most four times, so a fast connection cannot hold the stage.
Readiness is level-triggered, so unread input brings another `Mail.Ready`.

### Reading

Received bytes are `input()[input_start():input_stop()]`, read in place. Call
`consume(count)` once they are handled. When the input buffer is full the
connection stops reading, so the kernel's buffers fill and the peer's sends
block in turn; `consume` resumes reading. A request larger than `Limits.input`
must be handled in parts or refused.

### Writing and back-pressure

`connection.send_tls_now(&mut session)` offers queued ciphertext to the socket once when earlier output has drained. It returns the number of bytes sent, or zero when output is pending or the socket would block. The session retains unsent bytes. Successful sends count towards the connection’s idle and write-progress deadlines.


`write(source)` copies as much of the byte slice as fits
into the output buffer, sends what the socket accepts at once, and returns the
count accepted. A short count is back-pressure: keep the rest and offer it
again when `Events.writable` is set. `forward(count)` moves received input to
the output, for echoing and relaying. `pending()` and `space()` report the
output buffer.

For many idle peers, `connection_with_initial_output(stream, &limits,
initial_limit)` takes ownership of the stream and allocates at most
`initial_limit` bytes of the configured output in the current heap. A
larger write, forward or in-place reservation grows the buffer as needed,
up to `limits.output`. `space()` includes the room available by growing.
Write only within the slice starting at `output_stop()` and covering the
count returned by `reserve`. Leave the buffer length unchanged.
Construction can return `AllocError` and closes the consumed stream on
failure, as `connection` does. A later growth failure returns
`NetError.Stream(StreamError.Allocation(cause))` and preserves queued
bytes. The ordinary `connection` constructor allocates the full output
size at construction.

### Closing

`shutdown_write` ends output once pending bytes are sent; the peer then reads
end of input, and reading continues. `close` closes the socket at once,
discarding unsent output. An actor whose connection is done stops with
`Context.stop`; dropping the connection closes the socket. A reset or other
socket failure is returned by `handle` as an error, and returning it ends the
actor with `Exit.Failed`.

## Deadlines

| Deadline | Set by | Ends when |
|---|---|---|
| Idle | `Limits.idle` | No bytes moved either way for this long |
| Stall | `Limits.stall` | Pending output made no progress for this long, such as a peer that stopped reading |
| Read | `read_within(&span)` | Input did not finish before `clear_read_deadline`; bounds how long a request may take to arrive |

A zero duration turns a `Limits` deadline off. A duration above 146 years
counts as 146 years. `handle` reports a passed
deadline once in `Events.expired`; the actor decides what to do, usually
`close` and `stop`. Idle and stall then restart from now, and the read deadline
is cleared.

Each connection uses one [actor timer](actor.md#timers), re-armed only when it
fires or a sooner deadline starts, so moving data does not create or cancel
timers. A stage needs `add_timers` with one record per connection that has a
deadline, and one per `dial` or `lookup` with a timeout.

## Outbound connections and lookup

`dial(&address, &timeout, context)` starts a nonblocking connect and returns a
`Dialing`; `lookup(host, port, &timeout, context)` starts a name lookup and
returns a `Resolving`. Pass every mail to their `handle`, which returns
`Nothing` until the result is ready, then the stream or the addresses, or the
error. A zero timeout waits indefinitely; a passed one is `NetError.TimedOut`.
`abandon` stops waiting. Make a `Connection` from a dialled stream with
`connection(stream, &limits)`.

The lookup runs the system resolver on a helper thread, as
[`std.net.resolve`](net.md#name-lookup) does, so the stage keeps running. Its
request and reply are allocated outside the actor's heap, so a trap in the
actor while the lookup runs does not affect the helper thread. At most 32
lookups run at once in a process; another fails with `TryAgain`.

Use `std.net.resolve` or `connect` to wait inside the current handler while
other actors run. Use `lookup` or `dial` when the same actor must receive
other mail before the result arrives. See [waiting for socket I/O](actor.md#waiting-for-socket-io).

## Memory

A connection actor's heap holds its node, both buffers and 192 bytes of other
state, measured with `Context.heap_used()` after `started`: 2240 bytes with
1 KiB buffers and 8384 with 4 KiB buffers. The heap limit passed to
`listener` reserves address space; memory is committed as the heap is used.
The stage's slot, mailbox and timer records are allocated by `stage` and
`add_timers`. Admission allocates the buffers; nothing else on the
connection's path allocates. `lookup` allocates its result list in the actor's
heap.

## Exports

| Export | Contract |
|---|---|
| `Limits(input, output, idle, stall)` | Buffer sizes in bytes (`Positive[i64]`) and deadlines; see [Deadlines](#deadlines) |
| `listener(socket, limits, capacity: Positive[i64], heap: Positive[i64], tag, admission)` | `Result[Listener, NetError]`; traps for a `heap` above [`max_heap_limit`](actor.md) |
| `Listener.start(context)` | `Result[(), NetError]` |
| `Listener.handle(&mail, context)` | `Result[bool, NetError]`: `True` for mail the listener used |
| `Listener.accept()` | `Result[Option[Connection], NetError \| AllocError]`: in the spawn hook; `Nothing` when no connection waits, and the hook should return `Nothing` |
| `Listener.live()`, `refused()`, `tag()`, `local_address()` | Admitted connections not yet ended, connections refused, the child tag, the bound address |
| `connection_with_initial_output(stream, &limits, initial_limit: Positive[i64])` | `Result[Connection, AllocError]`, with [demand-sized output](#writing-and-back-pressure) |
| `connection(stream, &limits)` | `Result[Connection, AllocError]`: buffers in the current heap |
| `Connection.start(context)` | `Result[(), NetError \| TimerError]` |
| `Connection.handle(&mail, context)` | `Result[Events, NetError \| TimerError]` |
| `Connection.input()`, `input_start()`, `input_stop()`, `available()` | The input buffer and the unconsumed range |
| `Connection.consume(count, context)` | `Result[(), NetError \| TimerError]` |
| `Connection.write(&source[start:stop], context)` | `Result[i64, NetError \| TimerError]`: bytes accepted; `Stream(StreamError.Io(IoError.Closed))` after `shutdown_write` or `close`, and `InvalidInput` for a range outside `source` |
| `Connection.forward(count, context)` | `Result[i64, NetError \| TimerError]`: bytes moved from input to output |
| `Connection.pending()`, `space()` | Unsent output bytes; bytes `write` would accept now |
| `Connection.reserve(wanted: NonNegative[i64])`, `output()`, `output_stop()`, `commit(count, context)` | Produce output in place: `reserve` compacts and returns `Result[i64, NetError]`, the room up to `wanted`; write into `output()` from `output_stop()`; `commit` sends the `count` bytes written. For layers such as [`std.actor.tls`](actor-tls.md) |
| `Connection.acknowledge_now()` | Acknowledge received data at once (`TCP_QUICKACK`), as `TcpStream.acknowledge_now` in [`std.net`](net.md); best effort |
| `Connection.read_within(&span, context)`, `clear_read_deadline()` | Set or clear the read deadline |
| `Connection.shutdown_write(context)`, `close(context)` | End output after pending bytes; close at once |
| `Connection.reading()`, `closed()`, `stream()` | Whether input may still arrive; whether closed; the stream |
| `dial(&address, &timeout, context)` | `Result[Dialing, NetError \| TimerError]` |
| `Dialing.handle(&mail, context)` | `Result[Option[TcpStream], NetError]`: `Refused`, `Unreachable`, `TimedOut` and other connect errors |
| `lookup(host, port, &timeout, context)` | `Result[Resolving, NetError \| TimerError]` |
| `Resolving.handle(&mail, context)` | `Result[Option[list[SocketAddress]], NetError]`: `NameNotFound`, `TryAgain`, `TimedOut` |
| `Dialing.abandon(context)`, `Resolving.abandon(context)` | `Result[(), NetError]`: stop waiting and cancel the timer |

| Type | Values |
|---|---|
| `Admission` | `Pause`, `Refuse` |
| `Expired` | `Idle`, `Read`, `Write` (the stall deadline) |
| `Events` | As in [Connections](#connections); copyable |

## Limits

- TCP only; [`std.actor.tls`](actor-tls.md) adds TLS.
- The input size and the maximum output size are fixed. Input is read in place, so a
  message must fit in `Limits.input` to be handled whole.
- A trap closes the actor's sockets without a graceful shutdown; the peer
  sees a reset or end of input.
