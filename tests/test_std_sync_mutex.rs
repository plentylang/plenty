//! `std.sync.Mutex`: lexically scoped locks, unlock on every exit, and the
//! compile-time checks for waits that could never finish.
mod support;
use support::check_file_error as rejected;

const HEADER: &str = "from std.fmt import FormatError\nfrom std.sync import Mutex, LockError\n";

fn program(body: &str) -> String {
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    format!(
        "{HEADER}def main() -> Result[(), AllocError | IoError | FormatError]:\n{body}    Ok(())\n"
    )
}

fn output(source: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    plenty::compile_file_to_executable(&path, &executable, None)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let output = support::output_within(
        &mut std::process::Command::new(&executable),
        b"",
        std::time::Duration::from_secs(60),
    );
    assert!(
        output.status.success(),
        "{source}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string()
}

fn rejects(source: &str, message: &str) {
    let error = rejected(source);
    assert!(error.contains(message), "{source}\n{error}");
}

fn rejects_body(body: &str, message: &str) {
    rejects(&program(body), message);
}

#[test]
fn workers_update_a_compound_record_together() {
    let source = format!(
        r#"{HEADER}
class Stats:
    count: i64
    total: i64
    torn: bool

def record(stats: &Mutex[Stats], value: i64) -> Result[(), OverflowError[i64]]:
    for _ in range(100000):
        with stats.lock() as data:
            data.count = data.count + 1
            data.total = data.total + value
    Ok(())

def check(stats: &Mutex[Stats], rounds: i64) -> Result[(), OverflowError[i64]]:
    for _ in range(rounds):
        with stats.lock() as data:
            # Every worker adds 3 or 4 per count; the sum of both always
            # lies between those bounds when observed under the lock.
            if data.total < 3 * data.count or data.total > 4 * data.count:
                data.torn = True
    Ok(())

def main() -> Result[(), IoError | SpawnError[()] | OverflowError[i64]]:
    stats = Mutex[Stats](Stats(0, 0, False))
    with spawn(record, &stats, 3)? as a, spawn(record, &stats, 4)? as b, spawn(record, &stats, 3)? as c, spawn(record, &stats, 4)? as d, spawn(check, &stats, 50000)? as observer:
        check(&stats, 50000)?
        observer.join()?
        d.join()?
        c.join()?
        b.join()?
        a.join()?
    final = stats.into_inner()
    print(final.count)?
    print(final.total)?
    print(final.torn)?
    Ok(())
"#
    );
    assert_eq!(output(&source), "400000\n1400000\nFalse");
}

#[test]
fn every_exit_unlocks() {
    let source = format!(
        r#"{HEADER}
def early(m: &Mutex[i64]) -> Result[i64, OverflowError[i64]]:
    with m.lock() as v:
        *v = *v + 1
        if *v > 0:
            return Ok(*v)
    Ok(0)

def failing(m: &Mutex[i64]) -> Result[i64, str | OverflowError[i64]]:
    with m.lock() as v:
        *v = *v + 1
        bad: Result[i64, str] = Err("stopped")
        bad?
    Ok(0)

def main() -> Result[(), IoError | OverflowError[i64]]:
    m = Mutex(0)
    print(early(&m)?)?
    match failing(&m):
        case Ok(_):
            pass
        case Err(error):
            match error:
                case stopped: str:
                    print(stopped)?
                case overflow: OverflowError[i64]:
                    return Err(overflow)
    for i in range(5):
        with m.lock() as v:
            *v = *v + 1
            if i == 1:
                continue
            if i == 3:
                break
    with m.lock() as v:
        print(*v)?
    mut i = 0
    while True:
        i = i + 1
        with m.lock() as v:
            *v = *v + 10
            if i == 2:
                continue
            if i == 4:
                break
    with m.lock():
        pass
    print(m.into_inner())?
    Ok(())
"#
    );
    assert_eq!(output(&source), "1\nstopped\n6\n46");
}

#[test]
fn mutexes_live_in_ordinary_owners() {
    let source = format!(
        r#"{HEADER}
class Noisy:
    label: str

    def __del__(self: &mut Noisy) -> ():
        print("dropped").unwrap()

class Pair:
    items: Mutex[list[i64]]
    size: Mutex[i64]

def put[T](m: &Mutex[list[T]], value: T) -> Result[(), AllocError]:
    with m.lock() as values:
        values.append(value)?
    Ok(())

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    shared = Pair(Mutex([1]?), Mutex(0))
    put(&shared.items, 5)?
    with shared.items.lock() as items, shared.size.lock() as size:
        *size = len(*items)
    with shared.size.lock() as size:
        print(*size)?
    boxed = Box(Mutex(7))?
    with (*boxed).lock() as v:
        *v = *v * 2
    with (*boxed).lock() as v:
        print(*v)?
    cells = [Mutex(1), Mutex(2)]?
    with cells[1].lock() as v:
        *v = 10
    for i in range(2):
        with cells[i].lock() as v:
            print(*v)?
    moved = Mutex[str]("text")
    again = moved
    print(again.into_inner())?
    noisy = Mutex(Noisy("kept"))
    inner = noisy.into_inner()
    print(inner.label)?
    Ok(())
"#
    );
    assert_eq!(output(&source), "2\n14\n1\n10\ntext\nkept\ndropped");
}

#[test]
fn borrowed_mutexes_lock_through_references() {
    let source = format!(
        r#"{HEADER}
def bump(m: &mut Mutex[i64]) -> Result[(), OverflowError[i64]]:
    with m.lock() as v:
        *v = *v + 1
    with (*m).lock() as v:
        *v = *v + 1
    Ok(())

def main() -> Result[(), IoError | OverflowError[i64]]:
    mut m = Mutex(1)
    bump(&mut m)?
    m = Mutex(10)
    bump(&mut m)?
    print(m.into_inner())?
    Ok(())
"#
    );
    assert_eq!(output(&source), "12");
}

#[test]
fn spawning_outside_the_lock_is_accepted() {
    let source = format!(
        r#"{HEADER}
def work(m: &Mutex[i64]) -> Result[(), OverflowError[i64]]:
    with m.lock() as v:
        *v = *v + 1
    Ok(())

def main() -> Result[(), IoError | SpawnError[()] | OverflowError[i64]]:
    m = Mutex(1)
    with spawn(work, &m)? as task:
        with m.lock() as v:
            *v = *v + 1
        task.join()?
    print(m.into_inner())?
    Ok(())
"#
    );
    assert_eq!(output(&source), "3");
}

#[test]
fn locks_nest_and_workers_start_inside_them() {
    let source = format!(
        r#"{HEADER}
def double(value: i64) -> Result[i64, OverflowError[i64]]:
    Ok(value * 2)

def main() -> Result[(), IoError | SpawnError[()] | OverflowError[i64]]:
    nested = Mutex(Mutex(3))
    with nested.lock() as inner:
        with inner.lock() as value:
            *value = *value + 1
    counter = Mutex(5)
    with counter.lock() as value:
        with spawn(double, *value).drop_job()? as task:
            *value = task.join()?
    print(nested.into_inner().into_inner())?
    print(counter.into_inner())?
    Ok(())
"#
    );
    assert_eq!(output(&source), "4\n10");
}

/// Locking allocates nothing, and `into_inner` moves a heap value out
/// without leaking or releasing it twice.
#[cfg(feature = "runtime-checks")]
#[test]
fn locks_allocate_nothing_and_into_inner_keeps_the_heap_balanced() {
    let source = format!(
        r#"{HEADER}
def main() -> Result[(), AllocError | IoError | FormatError | LockError]:
    words = Mutex([f"word {{n}}"? for n in range(2000)]?)
    print("__test_begin_no_allocations__")?
    with words.lock() as values:
        values.reverse()
    with words.lock_now()? as values:
        values.reverse()
    with words.lock_now()? as values:
        values.reverse()
    print("__test_end_no_allocations__")?
    values = words.into_inner()
    print(values[0])?
    drop(values)
    print("__test_small_live_heap__")?
    Ok(())
"#
    );
    let visible: Vec<_> = output(&source)
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .map(str::to_owned)
        .collect();
    assert_eq!(visible, ["word 1999"]);
}

#[test]
fn import_aliases_name_the_same_type() {
    let source = r#"import std.sync as sync
from std.sync import Mutex as Guarded

def main() -> Result[(), IoError | OverflowError[i64]]:
    a = sync.Mutex[i64](1)
    b: Guarded[i64] = Guarded(2)
    with a.lock() as x, b.lock() as y:
        *x = *x + *y
    print(a.into_inner())?
    Ok(())
"#;
    assert_eq!(output(source), "3");
    rejects(
        "def main() -> ():\n    m = Mutex(1)\n",
        "unknown function `Mutex`",
    );
}

#[test]
fn relocking_in_the_same_block_is_rejected() {
    let relock = "would wait for itself forever; use the existing binding, or release the lock before relocking";
    rejects_body(
        "m = Mutex(1)\nwith m.lock() as a:\n    with m.lock() as b:\n        pass",
        &format!("`m` is already locked by an enclosing `with` block, so this lock {relock}"),
    );
    rejects_body(
        "m = Mutex(1)\nwith m.lock() as a, m.lock():\n    pass",
        "`m` is already locked",
    );
    rejects(
        &format!(
            "{HEADER}class Pair:\n    a: Mutex[i64]\n\ndef f(p: &Pair) -> ():\n    with p.a.lock():\n        with (*p).a.lock():\n            pass\n\ndef main() -> ():\n    pass\n"
        ),
        "`p.a` is already locked",
    );
}

#[test]
fn joining_while_holding_a_reachable_lock_is_rejected() {
    let worker = "def work(m: &Mutex[i64]) -> Result[(), OverflowError[i64]]:\n    with m.lock() as v:\n        *v = *v + 1\n    Ok(())\n\n";
    let hang = "a task whose worker can lock a `Mutex[i64]` while this function holds a lock on a `Mutex[i64]`: the worker could wait for that lock, and this join, forever";
    rejects(
        &format!(
            "{HEADER}{worker}def main() -> Result[(), SpawnError[()]]:\n    m = Mutex(1)\n    with m.lock() as a:\n        with spawn(work, &m)?:\n            pass\n    Ok(())\n"
        ),
        &format!("leaving this `with` block joins {hang}"),
    );
    rejects(
        &format!(
            "{HEADER}{worker}def main() -> Result[(), SpawnError[()]]:\n    m = Mutex(1)\n    with spawn(work, &m)? as task:\n        with m.lock() as a:\n            drop(task.join())\n    Ok(())\n"
        ),
        &format!("this join waits for {hang}"),
    );
    rejects(
        &format!(
            "{HEADER}{worker}def main() -> Result[(), SpawnError[()]]:\n    m = Mutex(1)\n    with m.lock() as a:\n        with spawn(work, &m)?:\n            pass\n    Ok(())\n"
        ),
        "note: the lock is acquired here; end the lock's `with` block before this one, or start the task outside it",
    );
    rejects(
        &format!(
            "{HEADER}{worker}def main() -> Result[(), SpawnError[()]]:\n    m = Mutex(1)\n    with m.lock() as v, spawn(work, &m)?:\n        pass\n    Ok(())\n"
        ),
        &format!("leaving this `with` block joins {hang}"),
    );
}

#[test]
fn yield_inside_a_lock_is_rejected() {
    rejects(
        &format!(
            "{HEADER}def values() -> Generator[i64]:\n    m = Mutex(1)\n    with m.lock() as v:\n        yield *v\n\ndef main() -> ():\n    pass\n"
        ),
        "yield inside a mutex lock block would keep the lock held while the generator is suspended; release the lock before yielding",
    );
}

#[test]
fn lock_is_only_a_with_manager() {
    let form = "lock() is valid only as a `with` manager: `with mutex.lock() as value:`";
    rejects_body("m = Mutex(1)\nm.lock()", form);
    rejects_body("x = Mutex(1).lock()", form);
    rejects(
        &format!(
            "{HEADER}def make() -> Mutex[i64]:\n    Mutex(1)\n\ndef main() -> ():\n    with make().lock() as v:\n        pass\n"
        ),
        "lock() requires a named mutex or a field of one; bind the mutex to a name first",
    );
    rejects_body(
        "m = Mutex(1)\nwith m.lock(1) as v:\n    pass",
        "lock takes no arguments",
    );
    rejects_body(
        "m = Mutex(1)\nm.get()",
        "Mutex has no method `get`; it supports `with mutex.lock() as value:`, `with mutex.lock_now()? as value:`, `with mutex.lock_when(ready, &deadline, &cancel)? as value:`, and into_inner()",
    );
}

#[test]
fn the_locked_reference_stays_in_its_block() {
    rejects_body(
        "m = Mutex(1)\nwith m.lock() as v:\n    kept = [v]?",
        "lists cannot store mutable references or exclusive views",
    );
    rejects_body(
        "m = Mutex(1)\nmut kept: list[&i64] = []?\nwith m.lock() as v:\n    kept.append(&*v)?\nprint(kept)?",
        "conflicting borrow",
    );
    rejects(
        &format!(
            "{HEADER}def keep(m: &mut Mutex[i64]) -> &mut i64:\n    with m.lock() as v:\n        return v\n\ndef main() -> ():\n    pass\n"
        ),
        "returned reference must originate from the first reference parameter",
    );
    rejects_body(
        "m = Mutex(1)\nwith m.lock() as v:\n    f = def() -> i64:\n        *v\n    f()",
        "anonymous functions cannot capture `v`",
    );
}

#[test]
fn a_locked_mutex_cannot_move() {
    rejects_body(
        "m = Mutex(1)\ndrop((&m).into_inner())",
        "into_inner consumes an owned mutex, not a reference",
    );
    rejects_body(
        "m = Mutex(1)\nwith m.lock() as v:\n    n = m",
        "conflicting borrow: cannot move `m` while it is borrowed",
    );
    rejects_body(
        "m = Mutex(1)\nwith m.lock() as v:\n    m.into_inner()",
        "conflicting borrow: cannot move `m` while it is borrowed",
    );
    rejects(
        &format!(
            "{HEADER}def f(m: &Mutex[i64]) -> i64:\n    m.into_inner()\n\ndef main() -> ():\n    pass\n"
        ),
        "into_inner consumes an owned mutex, not a reference",
    );
}

#[test]
fn mutexes_have_no_value_operations() {
    rejects_body(
        "m = Mutex(1)\nprint(m == m)?",
        "values containing mutexes do not support equality",
    );
    rejects_body("m = Mutex(1)\nprint(m)?", "mutexes cannot be printed");
    rejects_body(
        "m = Mutex(1)\nprint(f\"{m}\"?)?",
        "mutexes cannot be formatted",
    );
    rejects_body("m = Mutex(1)\nn = copy(m)", "cannot be copied");
    rejects_body(
        "m = Mutex(1)\nprint(m.value)?",
        "a Mutex's fields are private; reach its value with `with mutex.lock() as value:`",
    );
}

#[test]
fn lock_now_acquires_or_reports_would_block() {
    let source = format!(
        r#"{HEADER}
def bump(m: &Mutex[i64]) -> Result[i64, LockError | OverflowError[i64]]:
    with m.lock_now()? as v:
        *v = *v + 1
        return Ok(*v)

def show(result: Result[i64, LockError | OverflowError[i64]]) -> Result[(), IoError]:
    match result:
        case Ok(value):
            print(value)?
        case Err(error):
            match error:
                case LockError.WouldBlock:
                    print("busy")?
                case _:
                    print("other error")?
    Ok(())

# Possibly aliasing places nest only with lock_now: it fails instead of
# waiting for itself.
def add(cells: &list[Mutex[i64]], i: i64, j: i64) -> Result[i64, LockError | OverflowError[i64]]:
    with cells[i].lock() as a, cells[j].lock_now()? as b:
        *b = *b + *a
        return Ok(*b)

def work(m: &Mutex[i64]) -> Result[(), OverflowError[i64]]:
    with m.lock() as v:
        *v = *v + 1
    Ok(())

# A failing lock_now joins the task without holding a lock.
def race(m: &Mutex[i64]) -> Result[(), SpawnError[()] | LockError | OverflowError[i64]]:
    with spawn(work, m)?, m.lock_now()? as v:
        *v = *v + 10
    Ok(())

def main() -> Result[(), AllocError | IoError | SpawnError[()] | LockError | OverflowError[i64]]:
    m = Mutex(1)
    show(bump(&m))?
    with m.lock():
        show(bump(&m))?
    cells = [Mutex(1), Mutex(2)]?
    show(add(&cells, 0, 1))?
    show(add(&cells, 1, 1))?
    # The failed lock_now unwound the comma header and released cells[1].
    show(add(&cells, 1, 0))?
    drop(race(&m))
    with m.lock_now()? as v:
        print(*v)?
    Ok(())
"#
    );
    let printed = output(&source);
    let lines: Vec<_> = printed.lines().collect();
    assert_eq!(lines[..5], ["2", "busy", "3", "busy", "4"], "{printed}");
    // The worker either runs before or after the attempt; it always adds one.
    assert!(matches!(lines[5..], ["13"] | ["3"]), "{printed}");
}

#[test]
fn lock_now_fails_while_another_thread_holds_the_lock() {
    let source = format!(
        r#"{HEADER}
def hold(m: &Mutex[i64], locked: Sender[()], release: Receiver[()]) -> Result[(), OverflowError[i64] | SendError[()]]:
    with m.lock() as v:
        *v = *v + 1
        locked.send(())?
        drop(release.recv())
    Ok(())

def attempt(m: &Mutex[i64]) -> Result[(), LockError]:
    with m.lock_now()? as v:
        unchecked:
            *v = *v + 10
    Ok(())

def main() -> Result[(), AllocError | IoError | SpawnError[()] | RecvError | SendError[()]]:
    m = Mutex(0)
    locked_tx, locked_rx = channel[()](1)?
    release_tx, release_rx = channel[()](1)?
    with spawn(hold, &m, locked_tx, release_rx)?, locked_rx as locked, release_tx as release:
        locked.recv()?
        print(attempt(&m).is_err())?
        release.send(())?
    print(attempt(&m).is_ok())?
    print(m.into_inner())?
    Ok(())
"#
    );
    assert_eq!(output(&source), "True\nTrue\n11");
}

#[test]
fn lock_now_diagnostics() {
    rejects_body(
        "m = Mutex(1)\nwith m.lock() as a:\n    with m.lock_now()? as b:\n        pass",
        "`m` is already locked by an enclosing `with` block, so this lock_now() always fails; use the existing binding, or release the lock before relocking",
    );
    rejects(
        &format!(
            "{HEADER}def main() -> Result[(), LockError]:\n    m = Mutex(1)\n    with m.lock_now()? as a, m.lock_now()? as b:\n        pass\n    Ok(())\n"
        ),
        "this lock_now() always fails",
    );
    // A blocking lock nested in a lock_now block is checked as under lock().
    rejects(
        &format!(
            "{HEADER}def main() -> Result[(), LockError]:\n    m = Mutex(1)\n    r = &m\n    with r.lock_now()? as a:\n        with m.lock() as b:\n            pass\n    Ok(())\n"
        ),
        "this locks `m` while an enclosing `with` block holds a lock on `r`",
    );
    let form = "lock_now() is valid only as a propagated `with` manager: `with mutex.lock_now()? as value:`";
    rejects_body("m = Mutex(1)\nwith m.lock_now() as v:\n    pass", form);
    rejects_body("m = Mutex(1)\nm.lock_now()?", form);
    rejects_body(
        "m = Mutex(1)\nwith m.lock_now(1)? as v:\n    pass",
        "lock_now takes no arguments",
    );
    rejects(
        &format!(
            "{HEADER}def make() -> Mutex[i64]:\n    Mutex(1)\n\ndef main() -> Result[(), LockError]:\n    with make().lock_now()? as v:\n        pass\n    Ok(())\n"
        ),
        "lock_now() requires a named mutex or a field of one; bind the mutex to a name first",
    );
    rejects_body(
        "m = Mutex(1)\nwith m.lock_now()? as v:\n    pass",
        "`?` operand error std.sync.LockError cannot propagate as",
    );
    rejects(
        &format!(
            "{HEADER}def values() -> Generator[i64]:\n    m = Mutex(1)\n    with m.lock_now()? as v:\n        yield *v\n\ndef main() -> ():\n    pass\n"
        ),
        "yield inside a mutex lock block",
    );
}

const WHEN_HEADER: &str = "from std.time import Deadline, deadline_after, deadline_at, milliseconds, monotonic_now, seconds\n";

#[test]
fn lock_when_waits_for_changes_and_reports_timeout_and_cancellation() {
    let source = format!(
        r#"{HEADER}from std.sync import CancellationToken
{WHEN_HEADER}

class Turns:
    turn: i64
    total: i64

# Four workers take 200 turns each in order: every turn waits for the unlock
# that ends the previous one.
def take(turns: &Mutex[Turns], me: i64, deadline: &Deadline, cancel: &CancellationToken) -> Result[(), LockError | OverflowError[i64] | ZeroDivisionError]:
    mine = def [me](t: &Turns) -> bool:
        t.turn % 4 == me
    for _ in range(200):
        with turns.lock_when(&mine, deadline, cancel)? as t:
            t.turn = t.turn + 1
            t.total = t.total + me
    Ok(())

def never(t: &Turns) -> bool:
    False

def stuck(turns: &Mutex[Turns], cancel: CancellationToken) -> Result[(), LockError | RangeError]:
    deadline = deadline_after(&monotonic_now(), &seconds(60))?
    with turns.lock_when(never, &deadline, &cancel)?:
        pass
    Ok(())

def started(t: &Turns) -> bool:
    True

def main() -> Result[(), AllocError | IoError | FormatError | RangeError | LockError | OverflowError[i64] | ZeroDivisionError | SpawnError[()]]:
    turns = Mutex(Turns(0, 0))
    cancel = CancellationToken()?
    deadline = deadline_after(&monotonic_now(), &seconds(60))?
    with spawn(take, &turns, 0, &deadline, &cancel)? as a, spawn(take, &turns, 1, &deadline, &cancel)? as b, spawn(take, &turns, 2, &deadline, &cancel)? as c, spawn(take, &turns, 3, &deadline, &cancel)? as d:
        a.join()?
        b.join()?
        c.join()?
        d.join()?
    with turns.lock() as t:
        print(f"{{t.turn}} {{t.total}}"?)?
    # A predicate that holds succeeds even after the deadline.
    passed = deadline_at(&monotonic_now())
    with turns.lock_when(started, &passed, &cancel)? as t:
        print("ready at the deadline")?
    soon = deadline_after(&monotonic_now(), &milliseconds(20))?
    match stuck_until(&turns, &soon, &cancel):
        case Err(LockError.TimedOut):
            print("timed out")?
        case _:
            print("unexpected")?
    stop = CancellationToken()?
    with spawn(stuck, &turns, stop.share())? as waiter:
        stop.cancel()
        match waiter.join():
            case Err(LockError.Cancelled):
                print("cancelled")?
            case _:
                print("unexpected")?
    with turns.lock_now()? as t:
        print(t.turn)?
    Ok(())

def stuck_until(turns: &Mutex[Turns], deadline: &Deadline, cancel: &CancellationToken) -> Result[(), LockError]:
    with turns.lock_when(never, deadline, cancel)?:
        pass
    Ok(())
"#
    );
    assert_eq!(
        output(&source),
        "800 1200\nready at the deadline\ntimed out\ncancelled\n800"
    );
}

#[test]
fn lock_when_diagnostics() {
    let program = |definitions: &str| {
        format!(
            "{HEADER}from std.sync import CancellationToken\n{WHEN_HEADER}\ndef ready(v: &i64) -> bool:\n    *v > 0\n\n{definitions}\ndef main() -> ():\n    pass\n"
        )
    };
    let waiter = |line: &str| {
        program(&format!(
            "def f(m: &Mutex[i64], o: &Mutex[i64], d: &Deadline, c: &CancellationToken) -> Result[(), LockError]:\n{line}\n    Ok(())\n"
        ))
    };
    let holding = "lock_when() would wait while this function holds a lock on `o`, keeping that mutex locked for as long as it waits";
    rejects(
        &waiter(
            "    with o.lock():\n        with m.lock_when(ready, d, c)? as v:\n            pass",
        ),
        holding,
    );
    rejects(
        &waiter("    with o.lock(), m.lock_when(ready, d, c)? as v:\n        pass"),
        holding,
    );
    rejects(
        &waiter(
            "    with m.lock_when(ready, d, c)?:\n        with m.lock_when(ready, d, c)?:\n            pass",
        ),
        "lock_when() would wait while this function holds a lock on `m`",
    );
    // The predicate runs with the mutex locked, so it must not wait.
    let waits = "can wait, lock a mutex, or call a function whose body is not known here; it runs while the mutex is locked";
    rejects(
        &program(
            "def blocks(v: &i64) -> bool:\n    match CancellationToken():\n        case Ok(t):\n            t.wait()\n        case Err(_):\n            pass\n    True\n\ndef f(m: &Mutex[i64], d: &Deadline, c: &CancellationToken) -> Result[(), LockError]:\n    with m.lock_when(blocks, d, c)?:\n        pass\n    Ok(())\n",
        ),
        &format!("the `lock_when` predicate `blocks` {waits}"),
    );
    rejects(
        &program(
            "def blocks(v: &i64) -> bool:\n    match CancellationToken():\n        case Ok(t):\n            t.wait()\n        case Err(_):\n            pass\n    True\n\ndef f(m: &Mutex[i64], d: &Deadline, c: &CancellationToken) -> Result[(), LockError]:\n    check = def (v: &i64) -> bool:\n        blocks(v)\n    with m.lock_when(&check, d, c)?:\n        pass\n    Ok(())\n",
        ),
        &format!("the `lock_when` predicate {waits}"),
    );
    // A function value's body is not known where it is called.
    rejects(
        &program(
            "def f(m: &Mutex[i64], r: Callable[[&i64], bool], d: &Deadline, c: &CancellationToken) -> Result[(), LockError]:\n    with m.lock_when(r, d, c)?:\n        pass\n    Ok(())\n",
        ),
        &format!("the `lock_when` predicate {waits}"),
    );
    rejects(
        &waiter("    with m.lock_when((def (v: &i64) -> bool: True), d, c)?:\n        pass"),
        "lock_when's predicate must be named",
    );
    rejects(
        &program(
            "def count(v: &i64) -> i64:\n    *v\n\ndef f(m: &Mutex[i64], d: &Deadline, c: &CancellationToken) -> Result[(), LockError]:\n    with m.lock_when(count, d, c)?:\n        pass\n    Ok(())\n",
        ),
        "lock_when's predicate must return bool, not i64",
    );
    let mutating = "lock_when's predicate must take the value as `&T`, not `&mut T`";
    rejects(
        &program(
            "def bump(v: &mut i64) -> bool:\n    *v = 1\n    True\n\ndef f(m: &Mutex[i64], d: &Deadline, c: &CancellationToken) -> Result[(), LockError]:\n    with m.lock_when(bump, d, c)?:\n        pass\n    Ok(())\n",
        ),
        mutating,
    );
    rejects(
        &waiter(
            "    bump = (def (v: &mut i64) -> bool: True)\n    with m.lock_when(&bump, d, c)?:\n        pass",
        ),
        mutating,
    );
    rejects(
        &waiter("    with m.lock_when(ready, c, d)?:\n        pass"),
        "lock_when's second argument must name a std.time `Deadline`: `&deadline`",
    );
    rejects(
        &waiter("    with m.lock_when(ready, d, d)?:\n        pass"),
        "lock_when's third argument must name a `CancellationToken`: `&cancel`",
    );
    rejects(
        &waiter("    with m.lock_when(ready, d)?:\n        pass"),
        "lock_when takes three arguments: `lock_when(ready, &deadline, &cancel)`",
    );
    let form = "lock_when() is valid only as a propagated `with` manager: `with mutex.lock_when(ready, &deadline, &cancel)? as value:`";
    rejects(
        &waiter("    with m.lock_when(ready, d, c) as v:\n        pass"),
        form,
    );
    rejects(&waiter("    m.lock_when(ready, d, c)?"), form);
    rejects(
        &program(
            "def f(m: &Mutex[i64], d: &Deadline, c: &CancellationToken) -> Result[(), AllocError]:\n    with m.lock_when(ready, d, c)?:\n        pass\n    Ok(())\n",
        ),
        "`?` operand error std.sync.LockError cannot propagate as",
    );
}

#[test]
fn joining_under_a_lock_now_is_rejected() {
    let worker = "def work(m: &Mutex[i64]) -> Result[(), OverflowError[i64]]:\n    with m.lock() as v:\n        *v = *v + 1\n    Ok(())\n\n";
    rejects(
        &format!(
            "{HEADER}{worker}def main() -> Result[(), SpawnError[()] | LockError]:\n    m = Mutex(1)\n    with m.lock_now()? as a:\n        with spawn(work, &m)?:\n            pass\n    Ok(())\n"
        ),
        "leaving this `with` block joins a task whose worker can lock a `Mutex[i64]` while this function holds a lock on a `Mutex[i64]`",
    );
}

#[test]
fn typed_deadlines_poll_ready_values_and_preserve_unsent_ownership() {
    let source = r#"
import std.sync
import std.time

def main() -> Result[(), AllocError | IoError]:
    cancel = CancellationToken()?
    sender, receiver = channel[list[i64]](1)?
    unused, other = channel[i64](1)?
    expired = std.time.deadline_at(&std.time.monotonic_now())
    original = [7, 8]?
    std.sync.send_before(&sender, original, &expired, &cancel).unwrap()
    blocked = [9, 10]?
    match std.sync.send_before(&sender, blocked, &expired, &cancel):
        case Err(std.sync.SendBeforeError.TimedOut(value)):
            print(value)?
        case _:
            print("wrong send result")?
    match std.sync.select_recv_before(&receiver, &other, &expired, &cancel):
        case Ok(Selected.First(value)):
            print(value)?
        case _:
            print("wrong selection")?
    cancel.cancel()
    match std.sync.send_before(&sender, [11]?, &expired, &cancel):
        case Err(std.sync.SendBeforeError.Cancelled(value)):
            print(value)?
        case _:
            print("wrong cancelled send")?
    print(std.sync.recv_before(&receiver, &expired, &cancel).is_err())?
    print(std.sync.cancelled_before(&cancel, &expired, &cancel).is_err())?
    Ok(())
"#;
    assert_eq!(output(source), "[9, 10]\n[7, 8]\n[11]\nTrue\nTrue");
}

#[test]
fn typed_waits_observe_cross_thread_cancellation_and_keep_future_results() {
    let source = r#"
import std.sync
import std.time

def stop_later(token: &CancellationToken) -> ():
    std.time.sleep(&std.time.milliseconds(30u32))
    token.cancel()

def value() -> i64:
    42

def main() -> Result[(), AllocError | SpawnError[()] | PoolError | IoError | RangeError]:
    cancel = CancellationToken()?
    sender, receiver = channel[i64](1)?
    deadline = std.time.deadline_after(&std.time.monotonic_now(), &std.time.seconds(10u32))?
    with spawn(stop_later, &cancel)?:
        match std.sync.recv_before(&receiver, &deadline, &cancel):
            case Err(std.sync.WaitError.Cancelled):
                print("cancelled")?
            case _:
                print("wrong result")?
    clean = CancellationToken()?
    pool = ThreadPoolExecutor(1, 1)?
    future = pool.submit(value).unwrap()
    std.sync.future_before(&future, &deadline, &clean).unwrap()
    print(future.result().unwrap())?
    pool.shutdown()
    Ok(())
"#;
    assert_eq!(output(source), "cancelled\n42");
}
