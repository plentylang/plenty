# Share a socket helper with an actor

A protocol parser can read from a TCP stream in an ordinary function. If the
peer has sent only part of a field, that function waits. Called from an actor's
`started` or `receive` handler, the same function gives the stage back to its
peers until the socket is ready. Its arguments, local variables and place in
the parser survive the wait.

Here both sides call `read_tag` to read a one-byte protocol field. The actor
starts before the client sends the request.

```plenty
import std.bytes
from std.actor import Address, Context, Mail, StageError, StartError, stage
from std.io import Partial, StreamError, read_exact, write_all
from std.net import NetError, TcpStream, connect, listen, loopback_v4
from std.ready import WaitError
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

type TagError = AllocError | StreamError

def cause(error: Partial) -> StreamError:
    error.cause

def read_tag(stream: &mut TcpStream) -> Result[u8, TagError]:
    mut buffer = std.bytes.with_capacity(1)?
    buffer.resize(1, 0u8)?
    read_exact(stream, &mut buffer, 0, 1).map_error(cause)?
    Ok(buffer[0])

pub class Responder:
    stream: TcpStream

    pub def started(self: &mut Responder, context: &mut Context[(), TagError]) -> Result[(), TagError]:
        tag = read_tag(&mut self.stream)?
        if tag == b"?"[0]:
            write_all(&mut self.stream, b"Y").map_error(cause)?
        else:
            write_all(&mut self.stream, b"N").map_error(cause)?
        context.stop()
        Ok(())

    pub def receive(self: &mut Responder, mail: Mail[(), TagError], context: &mut Context[(), TagError]) -> Result[(), TagError]:
        Ok(())

    pub def spawn(self, tag: i64, child: Address, context: &mut Context[(), TagError]) -> Result[Option[Responder], TagError]:
        Ok(Nothing)

def main() -> Result[(), TagError | IoError | RangeError | NetError | StageError | StartError | WaitError]:
    cancel = CancellationToken()?
    deadline = deadline_after(&monotonic_now(), &seconds(5))?
    listener = listen(&loopback_v4(0u16), 1)?
    mut client = connect(&listener.local_address()?, &deadline, &cancel)?
    server = listener.accept(&deadline, &cancel)?
    mut actors = stage[Responder, (), TagError](1, 1, 1)?
    actors.start(Responder(server), 65536)?
    write_all(&mut client, b"?").map_error(cause)?
    actors.run(&deadline, &cancel)?
    print(read_tag(&mut client)? == b"Y"[0])?
    Ok(())
```
```output
True
```

The first `read_tag` waits inside the generic `read_exact` helper. `start`
returns, the client writes its question, and `run` resumes the actor to send
its answer. The second `read_tag` runs on the main thread. A premature EOF
in either call is `StreamError.UnexpectedEof`. A failed one-byte transfer
has moved zero bytes, so `cause` keeps the underlying error.

A parked handler still owns the current message. If the same actor needs to
process other mail while the socket is idle, use [readiness notifications and
single-attempt transfers](../../design/stdlib/actor-net.md#reading). For an
operation that must finish within a time limit, pass a deadline and token to
[`read_before` or `write_all_before`](../../design/stdlib/net.md#tcp). The
stage's own deadline determines when `run` returns to its caller.
