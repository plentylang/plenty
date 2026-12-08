# Run independent actors on two workers

Count the primes below 50,000 by splitting the candidate numbers between two
actors. Each actor receives a pair of bounds, tests divisors on its own
worker, and counts the primes it finds. The controller reads the two counters
in range order after both actors stop.

```plenty
from std.actor import Address, Context, Mail, ParallelStageError, ParallelStartError, StageCounter, Undelivered, parallel_stage
from std.math import isqrt
from std.ready import WaitError
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

type Interval = (u64, u64)

type Fault = ZeroDivisionError | OverflowError[u64]

def is_prime(number: u64) -> Result[bool, Fault]:
    if number < 2:
        return Ok(False)
    limit = isqrt(number)
    mut divisor = 2u64
    while divisor <= limit:
        if number % divisor == 0:
            return Ok(False)
        divisor = divisor + 1
    Ok(True)

pub class PrimeCounter:
    found: StageCounter

    pub def started(self: &mut PrimeCounter, ctx: &mut Context[Interval, Fault]) -> Result[(), Fault]:
        Ok(())

    pub def receive(self: &mut PrimeCounter, mail: Mail[Interval, Fault], ctx: &mut Context[Interval, Fault]) -> Result[(), Fault]:
        match mail:
            case Mail.Message((first, end)):
                mut candidate = first
                while candidate < end:
                    if is_prime(candidate)?:
                        drop(ctx.increment(self.found))
                    candidate = candidate + 1
                ctx.stop()
            case _:
                pass
        Ok(())

    pub def spawn(self, tag: i64, child: Address, ctx: &mut Context[Interval, Fault]) -> Result[Option[PrimeCounter], Fault]:
        Ok(Nothing)

def main() -> Result[(), AllocError | IoError | RangeError | ParallelStageError | ParallelStartError[PrimeCounter] | Undelivered[Interval] | WaitError]:
    mut actors = parallel_stage[PrimeCounter, Interval, Fault](2, 1, 1, 2)?
    low = actors.add_counter()?
    high = actors.add_counter()?
    first = actors.start(PrimeCounter(low), 65536)?
    second = actors.start(PrimeCounter(high), 65536)?
    actors.send(first, (0u64, 25000u64))?
    actors.send(second, (25000u64, 50000u64))?
    cancel = CancellationToken()?
    while actors.live() > 0:
        deadline = deadline_after(&monotonic_now(), &seconds(5))?
        match actors.run(&deadline, &cancel):
            case Ok(_) | Err(WaitError.TimedOut):
                pass
            case Err(reason):
                return Err(reason)
    print(actors.counter_value(low).unwrap(), actors.counter_value(high).unwrap())?
    Ok(())
```
```output
2762 2371
```

The constructor reserves two actor slots, with one ordinary mailbox entry per
actor and a readiness batch of one event per worker. The two workers live
until the controller drops the stage. Each `start` runs the new actor’s first
slice on its home worker. The controller queues both intervals before calling
`run`, so the workers can scan them concurrently. The order in which the
actors finish does not affect the results. On a deadline pause, the controller
resumes the finite search with a fresh deadline before reading either counter.

A full mailbox or a failed copy returns the original interval as
`Undelivered.Full`. A stale address returns it as `Undelivered.Gone`. A server
can match these errors and choose whether to retry or discard the work.
The [parallel stage reference](../../design/stdlib/actor.md#parallel-stages)
describes root admission, the allowed payloads and what happens on timeout.
