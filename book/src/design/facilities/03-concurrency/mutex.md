# Mutexes

`std.sync.Mutex[T]` holds a value that several workers change through shared
references or [shared owners](../01-builtins/shared.md), one lock holder at a
time. Use it when several values must change together to keep an invariant; a
single independent counter or flag is an [atomic](../../stdlib/atomic.md).
Operations are listed in [`std.sync`](../../stdlib/sync.md#mutext); runtime
lowering is in [concurrent runtime mechanisms](../../toolchain/02-architecture/concurrency.md#mutexes).

## Locking

`with place.lock() as value:` borrows the mutex at `place` shared, waits until
no other thread holds the lock, and binds `value: &mut T` for the block. `as`
may be omitted. The place is a name, a field, an element, or a dereference,
including a `&Mutex[T]` parameter, or a `Shared[Mutex[T]]` handle, which locks
the mutex through `*handle`; a temporary is rejected. `lock()` anywhere
other than a `with` manager is a compile-time error naming that form.

The lock is released on every exit from the block: its end, `return`, `?`,
`break`, and `continue`. Comma-separated managers nest, so
`with a.lock() as x, b.lock() as y:` takes `a` then `b` and releases `b` first.

`value` is an ordinary exclusive reference. Its loan belongs to the lock, not to
the mutex's owner, which stays shared-borrowed until the block ends: the mutex
cannot be moved, replaced, or consumed while locked. Like any local reference,
`value` cannot be stored, returned, captured by an anonymous function, or used
after the block.

`into_inner()` consumes an owned mutex and returns its value without locking.
Ownership proves that no thread holds or waits for the lock.

## Locking without waiting

`with place.lock_now()? as value:` takes the lock only if no thread holds it.
Otherwise it fails with `std.sync.LockError.WouldBlock` and `?` propagates the
error, so the block runs only while the lock is held. It does not wait or
record itself as a waiter. The place forms, binding, and unlock on every exit
are those of `lock()`. `lock_now()` is valid only in this propagated form;
`lock_now()` without `?`, or outside a `with` manager, is a compile-time error.
To handle a busy lock locally, put the block in a function and `match` its
result:

```plenty
from std.sync import Mutex, LockError

def add(cells: &list[Mutex[i64]], source: i64, target: i64) -> Result[(), LockError | OverflowError[i64]]:
    with cells[source].lock() as a, cells[target].lock_now()? as b:
        *b = *b + *a
    Ok(())

def report(result: Result[(), LockError | OverflowError[i64]]) -> Result[(), IoError | OverflowError[i64]]:
    match result:
        case Ok(_):
            print("added")?
        case Err(error):
            match error:
                case LockError.WouldBlock:
                    print("busy")?
                case overflow: OverflowError[i64]:
                    return Err(overflow)
                case _:
                    print("not acquired")?
    Ok(())

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    cells = [Mutex(1), Mutex(2)]?
    report(add(&cells, 0, 1))?
    # Both indices name one mutex, which the outer lock holds.
    report(add(&cells, 1, 1))?
    Ok(())
```

```output
added
busy
```

A failure in a comma header unwinds the managers before it: above, a busy
`cells[target]` releases `cells[source]` before `add` returns. `lock_now()`
produces only `WouldBlock`.

## Waiting for a condition

`with place.lock_when(ready, &deadline, &cancel)? as value:` takes the lock as
`lock()` does, then waits until `ready(value)` returns `True`, and runs the
block with the lock held. Use it when a thread must wait for another thread to
change the guarded value, such as a queue becoming non-empty or a phase
finishing. `ready` is called with `&T` and returns `bool`. Between checks the
waiter releases the lock and sleeps. Every unlock that follows a change wakes
the mutex's waiters, so the changing thread needs no notify call; each waiter
then relocks and checks its predicate again.

The wait ends with `std.sync.LockError.TimedOut` once the `std.time.Deadline`
passes, or `LockError.Cancelled` once the `CancellationToken` is cancelled; `?`
propagates the error after unlocking. Each round checks the token first and
then the predicate, so a predicate that holds when the deadline passes still
succeeds. A token cancelled during a sleep is seen within 10 ms. The deadline
is read once, when the manager starts, and compared with the real monotonic
clock, so a `Deadline` made from a [`FakeClock`](../../stdlib/test.md#test-doubles)
times out on real time. The place forms, `as` binding, and
unlock on every exit are those of `lock()`. `lock_when()` is valid only in this
propagated form.

```plenty
from std.sync import CancellationToken, Mutex, LockError
from std.time import Deadline, deadline_after, monotonic_now, seconds

class Jobs:
    done: i64

def finish(jobs: &Mutex[Jobs]) -> Result[(), OverflowError[i64]]:
    for _ in range(3):
        with jobs.lock() as j:
            j.done = j.done + 1
    Ok(())

def all_done(jobs: &Jobs) -> bool:
    jobs.done == 3

def main() -> Result[(), AllocError | IoError | LockError | RangeError | OverflowError[i64] | SpawnError[()]]:
    jobs = Mutex(Jobs(0))
    cancel = CancellationToken()?
    deadline = deadline_after(&monotonic_now(), &seconds(5))?
    with spawn(finish, &jobs)? as worker:
        with jobs.lock_when(all_done, &deadline, &cancel)? as j:
            print(j.done)?
        worker.join()?
    Ok(())
```

```output
3
```

`ready` is the name of a function, a local anonymous function, or a reference
to either, optionally written `&ready`. It takes the value as `&T`; `&mut T`
is an error, because a change made by the predicate would not wake other
waiters. The predicate runs while the lock is
held, so the compiler rejects one that can wait: one that locks a mutex, waits
on a channel, token, task, or pool, or calls a function whose body is not
visible, such as a `Callable` parameter or a boxed callable. Pass a named
function or an anonymous function instead; through a generic parameter, an
anonymous function is checked at each instantiation. A predicate is checked
the way [worker waits](executors.md) are, through its calls.

`lock_when()` is an error inside another lock block, or after a lock in the
same `with` header: the outer lock would stay held for the whole wait. A wait
inside a function called while a lock is held is not detected.

## Waits the compiler rejects

The compiler rejects single-function wait cycles across locks (whether taken by
`lock()`, `lock_now()`, or `lock_when()`), matching mutexes by type `Mutex[T]`:

- **Relocking in the block:** Locking a place already held by an enclosing lock
  block (`m` and `*m` match), including `lock_now()`.
- **Nesting locks that could alias:** Locking a `Mutex[T]` inside a lock of the
  same `T` when either place goes through a reference, `Shared` handle, or
  computed index (`cells[i]`). Distinct owned places (`a` and `b`, `cells[0]`
  and `cells[1]`) may nest; otherwise wrap one value in a distinct class or use
  `lock_now()` for the inner lock (a blocking `lock()` inside `lock_now()` is
  checked like `lock()`).
- **Joining a task under a lock:** Joining a scoped task (`task.join()` or
  leaving its `with` block) while holding a `Mutex[T]` reachable by the worker
  (same matching rules as [channel joins](channels.md#joins-and-live-endpoints)).
  Start the task outside the lock.
- **Waiting on a pool job under a lock:** Calling `future.result()` on a job
  that can reach `Mutex[T]` (traced like
  [future waits](futures.md#result-waits-and-live-receivers)) or shutting down
  a pool after submitting one (see
  [shutdown and held locks](executors.md#shutdown-and-held-locks)).
- **Yielding under a lock:** `yield` inside a lock block would hold the lock
  across suspension.

Relocks or joins inside a called function are not detected, and locking two
mutexes in opposite orders on different threads can still deadlock; always take
nested locks in one fixed order.

## No poisoning

A trap terminates the process without unwinding, so no program continues after
a holder fails mid-update. A Plenty mutex therefore has no poisoned state and
`lock()` has no error result.

## Not provided

There is no timed or cancellable wait for the lock itself (`lock_when()` waits
for the lock without a deadline, as `lock()` does), separate condition
variable or explicit notify, reentrant lock, read-write lock, fairness
guarantee, or unlocked access through `&mut Mutex[T]` (Rust's `get_mut`); lock
it instead. Executor and pool jobs own their inputs and cannot borrow a mutex;
give each job a share of a `Shared[Mutex[T]]`.
