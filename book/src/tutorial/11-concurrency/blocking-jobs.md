# Read a file without blocking the stage

An ordinary file read can wait for storage. Submit the read to a bounded
pool, keep its job in the actor and return from the callback. Other actors
can use the stage while the worker is in the filesystem.

This program reads a fixed file and records a successful read in a stage
counter. The worker maps the filesystem failure to its own fieldless error
type, and the actor handles it separately from a pool failure. The controller
owns the pool for the entire stage run.

```plenty
import std.actor
import std.bytes
from std.actor import Address, Context, Mail, StageCounter
from std.actor.blocking import BlockingError, CloseMode, Job, Limits, PoolKey, open_pool
from std.bytes import Bytes
from std.sync import CancellationToken
from std.time import Deadline, deadline_after, monotonic_now, seconds

pub enum ReadError:
    File
    Memory
    Cancelled

def load_note(input: Bytes, deadline: &Deadline, cancel: &CancellationToken) -> Result[Bytes, ReadError]:
    if cancel.is_cancelled() or deadline.expired(&monotonic_now()):
        return Err(ReadError.Cancelled)
    text = read_text("note.txt").map_error(def(_: IoError) -> ReadError: ReadError.File)?
    std.bytes.from_text(&text).map_error(def(_: AllocError) -> ReadError: ReadError.Memory)

pub enum ReaderError:
    Worker(ReadError)
    Pool(BlockingError)
    Allocation(AllocError)
    Deadline(RangeError)
    Unexpected

pub class Reader:
    pool: PoolKey
    count: StageCounter
    job: Option[Job[ReadError]]

    pub def started(self: &mut Reader, ctx: &mut Context[i64, ReaderError]) -> Result[(), ReaderError]:
        deadline = deadline_after(&monotonic_now(), &seconds(2)).map_error(ReaderError.Deadline)?
        input = std.bytes.empty().map_error(ReaderError.Allocation)?
        match ctx.submit_blocking(self.pool, load_note, input, &deadline):
            case Ok(job):
                self.job = Some(job)
                Ok(())
            case Err(problem):
                Err(ReaderError.Pool(problem.reason))

    pub def receive(self: &mut Reader, mail: Mail[i64, ReaderError], ctx: &mut Context[i64, ReaderError]) -> Result[(), ReaderError]:
        match mail:
            case Mail.Blocking(id):
                mut job = replace(self.job, Nothing).unwrap()
                if id != job.id():
                    return Err(ReaderError.Unexpected)
                match ctx.take_blocking(&mut job):
                    case Ok(Some(Ok(bytes))):
                        if bytes.len() == 5 and std.bytes.starts_with(&bytes[:], b"hello"):
                            drop(ctx.increment(self.count))
                        else:
                            return Err(ReaderError.Unexpected)
                    case Ok(Some(Err(cause))):
                        return Err(ReaderError.Worker(cause))
                    case Err(reason):
                        return Err(ReaderError.Pool(reason))
                    case Ok(Nothing):
                        return Err(ReaderError.Unexpected)
                ctx.stop()
            case _:
                pass
        Ok(())

    pub def spawn(self, tag: i64, child: Address, ctx: &mut Context[i64, ReaderError]) -> Result[Option[Reader], ReaderError]:
        Ok(Nothing)

def main() -> ():
    write_text("note.txt", "hello").unwrap()
    pool = open_pool(&Limits(1, 1, 0, 64, 65536)).unwrap()
    mut actors = std.actor.stage[Reader, i64, ReaderError](1, 0, 1).unwrap()
    key = actors.attach_blocking(&pool).unwrap()
    count = actors.add_counter().unwrap()
    drop(actors.start(Reader(key, count, Nothing), 65536).unwrap())
    cancel = CancellationToken().unwrap()
    until = deadline_after(&monotonic_now(), &seconds(3)).unwrap()
    actors.run(&until, &cancel).unwrap()
    print(actors.counter_value(count).unwrap()).unwrap()
    actors.shutdown()
    pool.close(CloseMode.Drain).unwrap()
    pool.wait(&until, &cancel).unwrap()
```
```output
1
```

The example has one possible job and uses `unwrap` in the controller so a
startup, allocation or shutdown error fails the program. A server should
handle `BlockingError.Capacity` when submitting, return an appropriate
response and abandon pending work on disconnect. The pool bounds worker
allocations and the bytes copied back to the actor. A filesystem read that
ignores cancellation can continue on a worker until the OS returns.
The [blocking pool reference](../../design/stdlib/actor-blocking.md) covers
shutdown, error transfer and the HTTP event-server entry points.


Use a [native pool](../../design/stdlib/actor-blocking.md#native-pools) when a
trusted job needs an ordinary blocking library, such as launching a compiler
with `std.process`. Open the pool with `open_native_pool(&NativeLimits(...))`
and submit with `ctx.submit_native_blocking`. The worker gets owned input bytes
and a borrowed `NativeContext` with its deadline and cancellation token. The
actor handles completion the same way. The native worker uses the normal
allocator, so size captured output and account for subprocess memory in your
application.
