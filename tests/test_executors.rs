mod support;

fn runs(source: &str, expected: &str) {
    let source = if source.lines().any(|line| line.starts_with("def main(")) {
        source.to_owned()
    } else {
        let source = support::program(source).replacen(
            "def main() -> ():",
            "def main() -> Result[(), OverflowError[i64]]:",
            1,
        );
        format!("{}    Ok(())\n", source.strip_suffix("    pass\n").unwrap())
    };
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("executor-test");
    support::compile_source_to_executable(&source, &executable)
        .unwrap_or_else(|e| panic!("{source}\n{e}"));
    let output = support::output_within(
        &mut std::process::Command::new(executable),
        b"",
        std::time::Duration::from_secs(15),
    );
    assert!(
        output.status.success(),
        "status {:?}; stdout {}; stderr {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn named_generic_and_owned_closure_jobs_return_typed_results() {
    runs(
        r#"
def identity[T](value: T) -> T:
    value
def square(value: i64) -> Result[i64, OverflowError[i64]]:
    Ok(value * value)
def later() -> Result[Future[list[i64]], AllocError | PoolError | SubmitError[OnceClosure[[], list[i64]]]]:
    with ThreadPoolExecutor(2, 1)? as pool:
        values = [3, 4]?
        job = def once [values]() -> list[i64]:
            values
        return Ok(pool.submit(job)?)
def main() -> Result[(), AllocError | FutureError | IoError | PoolError | SubmitError[Closure[[], Result[i64, OverflowError[i64]]]] | SubmitError[OnceClosure[[], Result[i64, OverflowError[i64]]]] | SubmitError[OnceClosure[[], list[i64]]] | SubmitError[OnceClosure[[], str]] | OverflowError[i64]]:
    with ThreadPoolExecutor(2, 2)? as pool:
        a = pool.submit(square, 6)?
        b = pool.submit(identity, "hello")?
        n = 7
        job = def [n]() -> Result[i64, OverflowError[i64]]:
            Ok(n + 1)
        c = pool.submit(job)?
        print(a.result()??)?
        print(b.result()?)?
        print(c.result()??)?
    future = later()?
    print(future.done())?
    print(future.result()?)?
    Ok(())
"#,
        "36\nhello\n8\nTrue\n[3, 4]\n",
    );
}

#[test]
fn map_is_ordered_for_ranges_owned_lists_and_inline_results() {
    runs(
        r#"
def square[T: IntType](value: T) -> Result[T, OverflowError[T]]:
    Ok(value * value)
def owned(values: list[i64]) -> list[i64]:
    values
def span(n: i64) -> Result[Option[range[i64]], OverflowError[i64]]:
    Ok(Some(range(n, n + 3)))
def main() -> Result[(), ParallelError[OverflowError[u8]] | ParallelError[OverflowError[i64]]]:
    with ThreadPoolExecutor(3, 1).unwrap() as pool:
        print(pool.map_result(square, range[u8](8))?).unwrap()
        values = [[1, 2].unwrap(), [3].unwrap()].unwrap()
        print(pool.map(owned, values).unwrap()).unwrap()
        print(pool.map_result(span, range(4))?).unwrap()
        print(pool.map_result(square, range(0))?).unwrap()
    Ok(())
"#,
        "[0, 1, 4, 9, 16, 25, 36, 49]\n[[1, 2], [3]]\n[Option[range].Some(range(0, 3, 1)), Option[range].Some(range(1, 4, 1)), Option[range].Some(range(2, 5, 1)), Option[range].Some(range(3, 6, 1))]\n[]\n",
    );
}

#[test]
fn pending_cancel_and_saturation_are_deterministic() {
    runs(
        r#"
def block(ready: Sender[i64], gate: Receiver[i64]) -> i64:
    ready.send(1).unwrap()
    gate.recv().unwrap()
def value() -> i64:
    9
def full[F: OnceCallable[[], i64]](pool: &ThreadPoolExecutor, job: F) -> i64:
    match pool.submit_nowait(job):
        case Ok(future):
            future.result().unwrap()
        case Err(error):
            match error:
                case SubmitError.Full(job):
                    job()
                case SubmitError.Shutdown(job):
                    -1
                case SubmitError.OutOfMemory(job):
                    -2
                case SubmitError.CapacityOverflow(job):
                    -3
ready, started = channel[i64](1).unwrap()
signal, gate = channel[i64](1).unwrap()
with ThreadPoolExecutor(1, 1).unwrap() as pool:
    running = pool.submit(block, ready, gate).unwrap()
    started.recv().unwrap()
    drop(started)
    print(running.done()).unwrap()
    print(running.cancel()).unwrap()
    pending = pool.submit(value).unwrap()
    n = 42
    fallback = def once [n]() -> i64:
        n
    print(full(pool, fallback)).unwrap()
    print(pending.cancel()).unwrap()
    print(pending.done()).unwrap()
    print(str.repr(pending.result()).unwrap()).unwrap()
    signal.send(7).unwrap()
    print(running.result().unwrap()).unwrap()
"#,
        "False\nFalse\n42\nTrue\nTrue\nResult[i64, FutureError].Err(FutureError.Cancelled)\n7\n",
    );
}

#[test]
fn cancel_pending_cancels_queued_jobs_and_keeps_the_pool_open() {
    runs(
        r#"
def block(ready: Sender[i64], gate: Receiver[i64]) -> i64:
    ready.send(1).unwrap()
    gate.recv().unwrap()
def value(n: i64) -> i64:
    n
ready, started = channel[i64](1).unwrap()
signal, gate = channel[i64](1).unwrap()
with ThreadPoolExecutor(1, 2).unwrap() as pool:
    running = pool.submit(block, ready, gate).unwrap()
    started.recv().unwrap()
    drop(started)
    first = pool.submit(value, 1).unwrap()
    second = pool.submit(value, 2).unwrap()
    pool.cancel_pending()
    pool.cancel_pending()
    print(first.done()).unwrap()
    print(str.repr(second.result()).unwrap()).unwrap()
    later = pool.submit(value, 3).unwrap()
    signal.send(7).unwrap()
    print(running.result().unwrap()).unwrap()
    print(later.result().unwrap()).unwrap()
    pool.shutdown()
    pool.cancel_pending()
"#,
        "True\nResult[i64, FutureError].Err(FutureError.Cancelled)\n7\n3\n",
    );
}

#[test]
fn shutdown_takes_no_argument_and_names_cancel_pending() {
    // Issue #631 replaced `shutdown(True)` with `cancel_pending()`.
    for argument in ["True", "False"] {
        let error = support::check_error(&format!(
            "with ThreadPoolExecutor(1, 1).unwrap() as pool:\n    pool.shutdown({argument})\n"
        ));
        assert!(
            error.contains(
                "shutdown() takes no argument; to drop queued jobs, call pool.cancel_pending() before pool.shutdown()"
            ),
            "{error}"
        );
    }
}

#[test]
fn mapping_workers_overlap_and_temporary_futures_compose() {
    runs(
        r#"
class Work:
    id: i64
    sender: Sender[i64]
    receiver: Receiver[i64]
def run(work: Work) -> i64:
    if work.id == 0:
        work.receiver.recv().unwrap()
    else:
        work.sender.send(1).unwrap()
    work.id
def square(n: i64) -> Result[i64, OverflowError[i64]]:
    Ok(n * n)
def main() -> Result[(), AllocError | FutureError | IoError | PoolError | PoolMapError | SubmitError[OnceClosure[[], Result[i64, OverflowError[i64]]]] | OverflowError[i64]]:
    sender, receiver = channel[i64](1)?
    inputs = [Work(0, sender.share(), receiver.share()), Work(1, sender, receiver)]?
    with ThreadPoolExecutor(2, 1)? as pool:
        print(pool.map(run, inputs)?)?
        print((pool.submit(square, 9)?).result()??)?
    Ok(())
"#,
        "[0, 1]\n81\n",
    );
}

#[test]
fn nested_inline_executor_errors_support_construction_copy_and_borrowing() {
    runs(
        r#"
def code(error: &PoolError) -> i32:
    match error:
        case PoolError.Thread(problem):
            match problem:
                case ThreadError.System(value):
                    *value
        case PoolError.Allocation(_):
            -1i32
mut error = PoolError.Thread(ThreadError.System(13))
match &mut error:
    case PoolError.Thread(problem):
        match problem:
            case ThreadError.System(value):
                # The constructed code is exactly 13, so adding 2 fits i32.
                unchecked:
                    *value = *value + 2i32
    case PoolError.Allocation(_):
        pass
print(code(&error)).unwrap()
print(copy(error).unwrap() == error).unwrap()
print(error).unwrap()
"#,
        "15\nTrue\nPoolError.Thread(ThreadError.System(15))\n",
    );
}

#[test]
fn unit_jobs_and_closed_map_have_ordinary_error_handling() {
    runs(
        r#"
def nothing() -> ():
    pass
def identity(value: i64) -> i64:
    value
def main() -> Result[(), AllocError | FutureError | IoError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(nothing)?
        future.result()?
        pool.shutdown()
        print(str.repr(pool.map(identity, [1, 2]?)).unwrap())?
    Ok(())
"#,
        "Result[list[i64], PoolMapError].Err(PoolMapError.Shutdown)\n",
    );
}

#[test]
fn handles_are_affine_and_worker_dependencies_are_rejected() {
    for (source, expected) in [
        (
            "def f() -> i64:\n    1\npool = ThreadPoolExecutor(1, 1).unwrap()\nfuture = pool.submit(f).unwrap()\nfuture.result().unwrap()\nfuture.result().unwrap()\n",
            "moved",
        ),
        (
            "pool = ThreadPoolExecutor(1, 1).unwrap()\ncopy(pool).unwrap()\n",
            "copied",
        ),
        (
            "n = 1\njob = def [&n]() -> i64:\n    n\npool = ThreadPoolExecutor(1, 1).unwrap()\npool.submit(job).unwrap()\n",
            "wholly owned",
        ),
        (
            "def work() -> ():\n    pool = ThreadPoolExecutor(1, 1).unwrap()\n    pass\npool = ThreadPoolExecutor(1, 1).unwrap()\npool.submit(work).unwrap()\n",
            "cannot enter worker",
        ),
        (
            "def seven() -> i64:\n    path = std.env.current_dir().unwrap()\n    std.env.set_current_dir(&path).unwrap()\n    7\ndef work() -> ():\n    f: Callable[[], i64] = seven\n    f()\n    pass\npool = ThreadPoolExecutor(1, 1).unwrap()\npool.submit(work).unwrap()\n",
            "changing the working directory",
        ),
        (
            "def work(future: Future[i64]) -> i64:\n    future.result().unwrap()\ndef one() -> i64:\n    1\npool = ThreadPoolExecutor(1, 1).unwrap()\nf = pool.submit(one).unwrap()\npool.submit(work, f).unwrap()\n",
            "cannot enter worker",
        ),
        (
            "def borrowed(f: &Future[i64]) -> &Future[i64]:\n    f\ndef one() -> i64:\n    1\npool = ThreadPoolExecutor(1, 1).unwrap()\nf = pool.submit(one).unwrap()\nborrowed(&f).result().unwrap()\n",
            "owned Future",
        ),
    ] {
        let source = format!("import std.env\n{}", support::program(source));
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(error.contains(expected), "expected {expected}: {error}");
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocation_failure_returns_the_entire_job_for_retry() {
    runs(
        r#"
def fallback[F: OnceCallable[[], i64]](pool: &ThreadPoolExecutor, job: F) -> i64:
    match pool.submit(job):
        case Ok(future):
            future.result().unwrap()
        case Err(error):
            match error:
                case SubmitError.OutOfMemory(job):
                    job()
                case SubmitError.CapacityOverflow(job):
                    job()
                case SubmitError.Shutdown(job):
                    job()
                case SubmitError.Full(job):
                    job()
with ThreadPoolExecutor(1, 1).unwrap() as pool:
    values = [range(20, 24)].unwrap()
    job = def once [values]() -> i64:
        values[0][2]
    print("__test_fail_allocations_after_0__").unwrap()
    answer = fallback(pool, job)
    print("__test_restore_allocations__").unwrap()
    print(answer).unwrap()
    pool.shutdown()
    n = 42
    other = def once [n]() -> i64:
        n
    print("__test_begin_no_allocations__").unwrap()
    second_answer = fallback(pool, other)
    print("__test_end_no_allocations__").unwrap()
    print(second_answer).unwrap()
"#,
        "__test_fail_allocations_after_0__\n__test_restore_allocations__\n22\n__test_begin_no_allocations__\n__test_end_no_allocations__\n42\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn creation_failures_are_inline_and_partial_native_startup_is_reclaimed() {
    runs(
        r#"
print(str.repr(ThreadPoolExecutor(1, 9223372036854775807)).unwrap()).unwrap()
print("__test_fail_allocations_after_0__").unwrap()
failed = ThreadPoolExecutor(2, 2)
print("__test_restore_allocations__").unwrap()
print(str.repr(failed).unwrap()).unwrap()
print("__test_one_thread_start__").unwrap()
partial = ThreadPoolExecutor(3, 2)
print("__test_restore_thread_starts__").unwrap()
print(str.repr(partial).unwrap()).unwrap()
"#,
        "Result[ThreadPoolExecutor, PoolError].Err(PoolError.Allocation(AllocError.CapacityOverflow))\n__test_fail_allocations_after_0__\n__test_restore_allocations__\nResult[ThreadPoolExecutor, PoolError].Err(PoolError.Allocation(AllocError.OutOfMemory))\n__test_one_thread_start__\n__test_restore_thread_starts__\nResult[ThreadPoolExecutor, PoolError].Err(PoolError.Thread(ThreadError.System(11)))\n",
    );
}

#[test]
fn future_collections_and_error_results_keep_ownership() {
    runs(
        r#"
def make(n: i64) -> Result[list[i64], i64]:
    if n == 1:
        return Err(n)
    Ok([n].unwrap())
class Holder:
    future: Future[Result[list[i64], i64]]
    def get(self: &mut Holder) -> bool:
        self.future.done()
with ThreadPoolExecutor(2, 2).unwrap() as pool:
    mut futures: list[Future[Result[list[i64], i64]]] = [].unwrap()
    for n in range(3):
        futures.append(pool.submit(make, n).unwrap()).unwrap()
    for future in futures:
        print(str.repr(future.result().unwrap()).unwrap()).unwrap()
    print(pool.map(make, range(3)).unwrap()).unwrap()
"#,
        "Result[list[i64], i64].Ok([0])\nResult[list[i64], i64].Err(1)\nResult[list[i64], i64].Ok([2])\n[Result[list[i64], i64].Ok([0]), Result[list[i64], i64].Err(1), Result[list[i64], i64].Ok([2])]\n",
    );
}

#[test]
fn early_exits_join_and_release_unclaimed_results_exactly_once() {
    runs(
        r#"
class Guard:
    sender: Sender[i64]
    def __del__(self) -> ():
        self.sender.send(1).unwrap()
        pass
def work(guard: Guard) -> Guard:
    guard
@copy
enum Exit:
    Requested
def leave(sender: &Sender[i64], mode: i64) -> Result[(), Exit | PoolError | SubmitError[OnceClosure[[], Guard]]]:
    with ThreadPoolExecutor(2, 1)? as pool:
        pool.submit(work, Guard(sender.share()))?
        if mode == 0:
            return Ok(())
        failed: Result[(), Exit] = Err(Exit.Requested)
        failed?
    Ok(())
def count(receiver: Receiver[i64]) -> Result[i64, OverflowError[i64]]:
    mut count = 0
    while True:
        match receiver.recv():
            case Ok(_):
                count = count + 1
            case Err(_):
                break
    Ok(count)
sender, receiver = channel[i64](8).unwrap()
with spawn(count, receiver).unwrap() as counter:
    leave(&sender, 0).unwrap()
    drop(leave(&sender, 1))
    for n in range(3):
        with ThreadPoolExecutor(1, 1).unwrap() as pool:
            pool.submit(work, Guard(sender.share())).unwrap()
            if n == 0:
                continue
            break
    drop(sender)
    print(counter.join()?).unwrap()
"#,
        "4\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn waiting_and_cleanup_after_submission_do_not_allocate() {
    runs(
        r#"
def work(values: list[range[i64]]) -> list[range[i64]]:
    values
with ThreadPoolExecutor(2, 2).unwrap() as pool:
    future = pool.submit(work, [range(8)].unwrap()).unwrap()
    print("__test_begin_no_allocations__").unwrap()
    print("__test_fail_allocations_after_0__").unwrap()
    values = future.result().unwrap()
    drop(values)
    pool.shutdown()
    print("__test_restore_allocations__").unwrap()
    print("__test_end_no_allocations__").unwrap()
"#,
        "__test_begin_no_allocations__\n__test_fail_allocations_after_0__\n__test_restore_allocations__\n__test_end_no_allocations__\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn map_failure_at_each_allocation_reclaims_inputs_jobs_and_partial_results() {
    for budget in 0..10 {
        let source = format!(
            r#"
def work(values: list[range[i64]]) -> list[range[i64]]:
    values
with ThreadPoolExecutor(2, 1).unwrap() as pool:
    inputs = [[range(3)].unwrap(), [range(4)].unwrap(), [range(5)].unwrap(), [range(6)].unwrap()].unwrap()
    print("__test_fail_allocations_after_{budget}__").unwrap()
    result = pool.map(work, inputs)
    print("__test_restore_allocations__").unwrap()
    drop(result)
"#
        );
        runs(
            &source,
            &format!("__test_fail_allocations_after_{budget}__\n__test_restore_allocations__\n"),
        );
    }
}

/// A job that sends until the queue disconnects; `main` starts on line 8.
const PRODUCE: &str = "def produce(sender: Sender[i64]) -> ():
    for n in range(10000):
        match sender.send(n):
            case Ok(_):
                pass
            case Err(_):
                return
";

/// The diagnostic for a shutdown that a surviving receiver could block forever.
fn blocked_shutdown(body: &str) -> String {
    let error = support::check_source(&format!("{PRODUCE}{body}"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("could block the job's send"), "{error}");
    error
}

fn accepted(body: &str) {
    support::check_source(&format!("{PRODUCE}{body}")).unwrap_or_else(|e| panic!("{body}\n{e}"));
}

#[test]
fn future_result_rejects_a_live_receiver_at_the_wait() {
    for (binding, wait) in [
        ("", "future.result()"),
        ("        moved = future\n", "moved.result()"),
    ] {
        let source = format!(
            "{PRODUCE}def main() -> Result[(), AllocError | FutureError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender)?
{binding}        {wait}?
        drop(receiver)
    Ok(())
"
        );
        let error = support::check_source(&source).unwrap_err().to_string();
        let line = if binding.is_empty() { "12:" } else { "13:" };
        assert!(error.starts_with(line), "{error}");
        assert!(error.contains("this result() waits for a job"), "{error}");
        assert!(
            error.contains("`receiver` still holds `Receiver[i64]`"),
            "{error}"
        );
        assert!(error.contains("the job is submitted here"), "{error}");
        assert!(error.contains("before waiting for the result"), "{error}");
    }
}

#[test]
fn future_result_tracks_unwrapped_and_matched_submission_results() {
    for binding in [
        "pool.submit(produce, sender).unwrap().result().unwrap()",
        "future = pool.submit(produce, sender).unwrap()\n    future.result().unwrap()",
        "submitted = pool.submit(produce, sender)\n    future = submitted.unwrap()\n    future.result().unwrap()",
        "match pool.submit(produce, sender):\n        case Ok(future):\n            future.result().unwrap()\n        case Err(error):\n            drop(error)",
    ] {
        let source = format!(
            "{PRODUCE}def main() -> ():
    pool = ThreadPoolExecutor(1, 1).unwrap()
    sender, receiver = channel[i64](1).unwrap()
    {binding}
    drop(receiver)
"
        );
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(error.contains("this result() waits for a job"), "{error}");
    }
}

#[test]
fn future_result_tracks_drop_job_submission_results() {
    // Issue #348: `drop_job()` keeps the submission's job on the future.
    for (body, holder) in [
        (
            "future = pool.submit(produce, sender).drop_job()?\n        future.result()?",
            "`receiver`",
        ),
        (
            "future = pool.submit(produce, sender).drop_job().unwrap()\n        future.result()?",
            "`receiver`",
        ),
        (
            "(pool.submit(produce, sender).drop_job()?).result()?",
            "`receiver`",
        ),
        (
            "match pool.submit(produce, sender).drop_job():\n            case Ok(future):\n                future.result()?\n            case Err(error):\n                drop(error)",
            "`receiver`",
        ),
        (
            "match pool.submit(produce, sender).drop_job():\n            case Ok(future):\n                kept = (receiver, future.result()?)\n                drop(kept)\n                return Ok(())\n            case Err(error):\n                drop(error)",
            "the expression being evaluated",
        ),
    ] {
        let source = format!(
            "{PRODUCE}def main() -> Result[(), AllocError | FutureError | PoolError | SubmitError[()]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        {body}
        drop(receiver)
    Ok(())
"
        );
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains(&format!(
                "this result() waits for a job that holds `Sender[i64]` while {holder} \
                 still holds `Receiver[i64]`"
            )) && error.contains("the job is submitted here"),
            "{body}\n{error}"
        );
    }
}

#[test]
fn a_drop_job_future_waits_after_the_receiver_is_dropped() {
    runs(
        &format!(
            "{PRODUCE}def main() -> Result[(), AllocError | IoError | FutureError | PoolError | SubmitError[()]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender).drop_job()?
        drop(receiver)
        future.result()?
    print(\"done\")?
    Ok(())
"
        ),
        "done\n",
    );
}

#[test]
fn a_successful_drop_job_submission_is_checked_at_shutdown() {
    blocked_shutdown(
        "def main() -> Result[(), AllocError | PoolError | SubmitError[()]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        drop(pool.submit(produce, sender).drop_job()?)
    drop(receiver)
    Ok(())
",
    );
}

#[test]
fn a_temporary_future_wait_is_checked_after_try() {
    let error = support::check_source(&format!(
        "{PRODUCE}def main() -> Result[(), AllocError | FutureError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    with ThreadPoolExecutor(1, 1)? as pool:
        sender, receiver = channel[i64](1)?
        (pool.submit(produce, sender)?).result()?
        drop(receiver)
    Ok(())
"
    ))
    .unwrap_err()
    .to_string();
    assert!(error.contains("this result() waits for a job"), "{error}");
}

#[test]
fn future_waits_keep_distinct_jobs_and_message_types_separate() {
    // The three submissions bind different functions returning `()`; one
    // job-free `SubmitError[()]` member covers all of them.
    accepted(
        "def noop() -> ():
    pass
def words(sender: Sender[str]) -> ():
    drop(sender)
def main() -> Result[(), AllocError | FutureError | PoolError | SubmitError[()]]:
    with ThreadPoolExecutor(3, 3)? as pool:
        sender, receiver = channel[i64](1)?
        texts, lines = channel[str](1)?
        blocked = pool.submit(produce, sender).drop_job()?
        other = pool.submit(words, texts).drop_job()?
        plain = pool.submit(noop).drop_job()?
        plain.result()?
        drop(lines)
        other.result()?
        drop(receiver)
        blocked.result()?
    Ok(())
",
    );
}

#[test]
fn future_result_accepts_dropped_or_ended_receiver_guards_and_early_exits() {
    for release in [
        "drop(receiver)",
        "with receiver as inbox:\n            pass",
        "if leave:\n            drop(receiver)\n        else:\n            return Ok(())",
    ] {
        accepted(&format!(
            "def main() -> Result[(), AllocError | FutureError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    leave = True
    with ThreadPoolExecutor(1, 1)? as pool:
        sender, receiver = channel[i64](1)?
        future = pool.submit(produce, sender)?
        {release}
        future.result()?
    Ok(())
"
        ));
    }
}

#[test]
fn timed_and_nonblocking_future_operations_allow_live_receivers() {
    runs(
        &format!(
            "{PRODUCE}def main() -> Result[(), AllocError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    with ThreadPoolExecutor(1, 1)? as pool:
        sender, receiver = channel[i64](1)?
        future = pool.submit(produce, sender)?
        future.done()
        future.wait_timeout(1)
        future.cancel()
        drop(receiver)
        match future.result():
            case Ok(_):
                pass
            case Err(_):
                pass
    Ok(())
"
        ),
        "",
    );
}

#[test]
fn receiver_guards_and_partial_drops_do_not_discharge_future_waits() {
    for before in [
        "with receiver as inbox:\n            future.result().unwrap()",
        "if flag:\n            drop(receiver)\n        future.result().unwrap()",
    ] {
        let error = support::check_source(&format!(
            "{PRODUCE}def main() -> ():
    flag = True
    with ThreadPoolExecutor(1, 1).unwrap() as pool:
        sender, receiver = channel[i64](1).unwrap()
        future = pool.submit(produce, sender).unwrap()
        {before}
"
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("this result() waits for a job"), "{error}");
    }
}

#[test]
fn result_errors_remain_recoverable_after_receiver_cleanup() {
    runs(
        r#"
def fail(sender: Sender[str]) -> Result[(), i64]:
    drop(sender)
    Err(42)
def main() -> Result[(), AllocError | FutureError | IoError | PoolError | SubmitError[OnceClosure[[], Result[(), i64]]]]:
    with ThreadPoolExecutor(1, 1)? as pool:
        sender, receiver = channel[str](1)?
        future = pool.submit(fail, sender)?
        drop(receiver)
        match future.result()?:
            case Ok(_):
                pass
            case Err(error):
                print(error)?
    Ok(())
"#,
        "42\n",
    );
}

#[test]
fn receiver_outside_the_pool_block_cannot_reach_the_shutdown() {
    // Issue #74: without the check this program hangs when the pool shuts down.
    let error = blocked_shutdown(
        "def main() -> Result[(), AllocError | IoError | PoolError | RecvError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(def once [sender]() -> (): produce(sender))?
        print(receiver.recv()?)?
    Ok(())
",
    );
    assert_eq!(
        error,
        "10:5: leaving its scope shuts down this pool after a job that holds `Sender[i64]` was \
         submitted, while `receiver` still holds `Receiver[i64]`: a full queue could block the \
         job's send, and the shutdown, forever\n  \
         9:5: note: `receiver` holds `Receiver[i64]`; drop it before the pool shuts down, or \
         guard it directly after the pool: `with ThreadPoolExecutor(...)? as pool, receiver as \
         inbox:`\n  \
         11:30: note: the job is submitted here\n  \
         12:15: note: `?` leaves the pool's scope here"
    );
}

#[test]
fn returned_receiver_cannot_outlive_the_shutdown_it_blocks() {
    // Issue #346: the returned value keeps the receiver until the function
    // returns, after its pools have drained the producer.
    let start = "def keep(receiver: Receiver[i64]) -> Receiver[i64]:
    receiver
def start(sender: Sender[i64], receiver: Receiver[i64]) -> Result[Receiver[i64], PoolError | SubmitError[OnceClosure[[], ()]]]:
";
    let main = "def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    drop(start(sender, receiver))
";
    for (body, note) in [
        (
            "    with ThreadPoolExecutor(1, 1)? as pool:\n        future = pool.submit(produce, sender)?\n        return Ok(receiver)\n",
            "13:9: note: the value returned here holds `Receiver[i64]`, moved from `receiver`, \
             until this function returns; drop the endpoint before the pool's scope ends instead \
             of returning it",
        ),
        // A pool binding shuts down as the frame is released.
        (
            "    pool = ThreadPoolExecutor(1, 1)?\n    future = pool.submit(produce, sender)?\n    return Ok(receiver)\n",
            "13:5: note: the value returned here",
        ),
        // So does the function's final expression.
        (
            "    pool = ThreadPoolExecutor(1, 1)?\n    future = pool.submit(produce, sender)?\n    Ok(receiver)\n",
            "13:5: note: the value returned here",
        ),
        // A returned call's arguments are in flight through the release too.
        (
            "    pool = ThreadPoolExecutor(1, 1)?\n    future = pool.submit(produce, sender)?\n    return Ok(keep(receiver))\n",
            "13:5: note: the value returned here",
        ),
    ] {
        let error = blocked_shutdown(&format!("{start}{body}{main}"));
        assert!(
            error.contains(
                "while the returned value still holds `Receiver[i64]`: a full queue could block \
                 the job's send, and the shutdown, forever"
            ) && error.contains(note),
            "{body}\n{error}"
        );
    }
    // A wait inside the returned expression sees the operands moved before it.
    let error = support::check_source(&format!(
        "{PRODUCE}def start(sender: Sender[i64], receiver: Receiver[i64]) -> Result[(Receiver[i64], ()), FutureError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender)?
        return Ok((receiver, future.result()?))
{main}"
    ))
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("this result() waits for a job that holds `Sender[i64]` while the returned value still holds `Receiver[i64]`")
            && error.contains("wait before moving the endpoint into the returned value"),
        "{error}"
    );
    accepted(&format!(
        "{start}    pool = ThreadPoolExecutor(1, 1)?\n    future = pool.submit(produce, sender)?\n    drop(receiver)\n    drop(pool)\n    unused, other = channel[i64](1).unwrap()\n    drop(unused)\n    Ok(other)\n{main}"
    ));
}

#[test]
fn failed_job_start_cannot_keep_its_receiver_alive_through_the_shutdown() {
    // Issue #344: the `SpawnError` keeps the consumer and its receiver until
    // the function returns, after the pool drains the producer.
    let error = blocked_shutdown(
        "def main() -> Result[(), AllocError | PoolError | SpawnError[OnceClosure[[], Result[i64, RecvError]]] | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    consumer = def once [receiver]() -> Result[i64, RecvError]:
        receiver.recv()
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender)?
        with spawn(consumer)?:
            pass
    Ok(())
",
    );
    assert!(
        error.contains(
            "while the error that `?` propagates still holds `Receiver[i64]`: a full queue could \
             block the job's send, and the shutdown, forever"
        ),
        "{error}"
    );
    assert!(
        error.contains(
            "14:14: note: the error that `?` propagates here holds `Receiver[i64]` until this \
             function returns"
        ),
        "{error}"
    );
}

#[test]
fn receiver_guard_order_decides_whether_it_outlives_the_shutdown() {
    runs(
        &format!(
            "{PRODUCE}def main() -> Result[(), AllocError | IoError | PoolError | RecvError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool, receiver as inbox:
        future = pool.submit(produce, sender)?
        print(inbox.recv()?)?
    print(\"done\")?
    Ok(())
"
        ),
        "0\ndone\n",
    );
    // Contexts exit in reverse order: this guard outlives the pool.
    let error = blocked_shutdown(
        "def main() -> Result[(), AllocError | IoError | PoolError | RecvError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    with receiver as inbox, ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender)?
        print(inbox.recv()?)?
    Ok(())
",
    );
    assert!(
        error.contains("note: `receiver` holds `Receiver[i64]`"),
        "{error}"
    );
    // A guard inside the pool's block ends before the pool does.
    runs(
        &format!(
            "{PRODUCE}def main() -> Result[(), AllocError | IoError | PoolError | RecvError | SubmitError[OnceClosure[[], ()]]]:
    with ThreadPoolExecutor(1, 1)? as pool:
        sender, receiver = channel[i64](1)?
        with receiver as inbox:
            future = pool.submit(produce, sender)?
            print(inbox.recv()?)?
    print(\"done\")?
    Ok(())
"
        ),
        "0\ndone\n",
    );
}

#[test]
fn every_way_a_pool_shuts_down_is_checked_for_surviving_receivers() {
    // The end of a block names no exit.
    let error = blocked_shutdown(
        "def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool:
        future = pool.submit(produce, sender).unwrap()
",
    );
    assert!(
        error.starts_with("10:10: leaving its scope shuts down this pool"),
        "{error}"
    );
    assert!(
        !error.contains("leaves") && !error.contains("returns"),
        "{error}"
    );

    // Locals are released last declared first, so this pool outlives nothing.
    let error = blocked_shutdown(
        "def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    pool = ThreadPoolExecutor(1, 1).unwrap()
    future = pool.submit(produce, sender).unwrap()
",
    );
    assert!(
        error.starts_with("10:5: leaving its scope shuts down this pool"),
        "{error}"
    );

    for (exit, note) in [
        ("return Ok(())", "14:17: note: the function returns here"),
        ("break", "14:17: note: `break` leaves the pool's scope here"),
        (
            "continue",
            "14:17: note: `continue` leaves the pool's scope here",
        ),
        ("print(n)?", "14:23: note: `?` leaves the pool's scope here"),
    ] {
        let error = blocked_shutdown(&format!(
            "def main() -> Result[(), AllocError | IoError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    for n in range(2):
        with ThreadPoolExecutor(1, 1)? as pool:
            future = pool.submit(produce, sender.share())?
            if n == 0:
                {exit}
    drop(receiver)
    Ok(())
"
        ));
        assert!(
            error.starts_with("11:9: leaving its scope shuts down this pool"),
            "{error}"
        );
        assert!(error.contains(note), "{error}");
    }

    for (shutdown, at) in [
        ("pool.shutdown()", "13:5"),
        ("drop(pool)", "13:10"),
        ("pool = ThreadPoolExecutor(1, 1)?", "13:5"),
    ] {
        let error = blocked_shutdown(&format!(
            "def main() -> Result[(), AllocError | IoError | PoolError | RecvError | SubmitError[OnceClosure[[], ()]]]:
    mut pool = ThreadPoolExecutor(1, 1)?
    sender, receiver = channel[i64](1)?
    future = pool.submit(produce, sender)?
    print(receiver.recv()?)?
    {shutdown}
    drop(receiver)
    Ok(())
"
        ));
        assert_eq!(
            error,
            format!(
                "{at}: this shuts down a pool after a job that holds `Sender[i64]` was \
                 submitted, while `receiver` still holds `Receiver[i64]`: a full queue could \
                 block the job's send, and the shutdown, forever\n  \
                 10:5: note: `receiver` holds `Receiver[i64]`; drop it, or end its `with` \
                 block, before shutting the pool down\n  \
                 11:35: note: the job is submitted here"
            )
        );
    }

    // A temporary pool shuts down at the end of its statement.
    let error = blocked_shutdown(
        "def main() -> Result[(), AllocError | IoError | PoolError | RecvError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    future = ThreadPoolExecutor(1, 1)?.submit(produce, sender)?
    print(receiver.recv()?)?
    Ok(())
",
    );
    assert!(
        error.starts_with("10:5: leaving its scope shuts down this pool"),
        "{error}"
    );
}

#[test]
fn shutdown_of_a_borrowed_pool_counts_receivers_the_caller_keeps() {
    let error = blocked_shutdown(
        "def run(pool: &ThreadPoolExecutor, inbox: &Receiver[i64], sender: Sender[i64]) -> Result[(), SubmitError[OnceClosure[[], ()]]]:
    future = pool.submit(produce, sender)?
    pool.shutdown()
    Ok(())
",
    );
    assert!(
        error.contains(
            "note: `inbox` holds `Receiver[i64]`; its owner outlives this call, so take the \
             receiver by value"
        ),
        "{error}"
    );
}

#[test]
fn a_job_submitted_in_one_iteration_is_seen_by_a_shutdown_in_the_next() {
    let error = blocked_shutdown(
        "def main() -> Result[(), AllocError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    mut pool = ThreadPoolExecutor(1, 1)?
    for n in range(3):
        pool.shutdown()
        pool = ThreadPoolExecutor(1, 1)?
        future = pool.submit(produce, sender.share())?
    drop(receiver)
    Ok(())
",
    );
    assert!(error.starts_with("12:9: this shuts down a pool"), "{error}");
    assert!(
        error.contains("14:39: note: the job is submitted here"),
        "{error}"
    );
}

#[test]
fn shutdowns_without_a_matching_live_receiver_are_accepted() {
    for body in [
        // The pool is declared first, so the receiver is released before it.
        "def main() -> Result[(), AllocError | IoError | PoolError | RecvError | SubmitError[OnceClosure[[], ()]]]:
    pool = ThreadPoolExecutor(1, 1)?
    sender, receiver = channel[i64](1)?
    future = pool.submit(produce, sender)?
    print(receiver.recv()?)?
    Ok(())
",
        // The receiver is dropped on every path that reaches the shutdown.
        "def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool:
        future = pool.submit(produce, sender).unwrap()
        drop(receiver)
",
        // A `submit(...)?` that fails has not moved its job into the pool.
        "def main() -> Result[(), AllocError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    with ThreadPoolExecutor(1, 1)? as pool:
        sender, receiver = channel[i64](1)?
        future = pool.submit(produce, sender)?
        drop(receiver)
    Ok(())
",
        // The job is submitted after the earlier pool has shut down.
        "def one() -> i64:
    1
def main() -> Result[(), AllocError | PoolError | SubmitError[OnceClosure[[], ()]] | SubmitError[OnceClosure[[], i64]]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as setup:
        ready = setup.submit(one)?
    with ThreadPoolExecutor(1, 1)? as pool, receiver as inbox:
        future = pool.submit(produce, sender)?
    Ok(())
",
        // The live receiver carries a different message type.
        "def main() -> Result[(), AllocError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    texts, lines = channel[str](1)?
    with ThreadPoolExecutor(1, 1)? as pool, receiver as inbox:
        future = pool.submit(produce, sender)?
    drop(texts)
    Ok(())
",
        // The job holds the receiver and the parent the sender.
        "def consume(inbox: Receiver[i64]) -> ():
    pass
def main() -> Result[(), AllocError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(consume, receiver)?
        pool.shutdown()
    drop(sender)
    Ok(())
",
    ] {
        accepted(body);
    }
}

/// `main` for issue #347 probes: `sender` goes to the job, `receiver` stays.
fn building_main(body: &str) -> String {
    format!(
        "def keep(receiver: Receiver[i64], done: bool) -> bool:
    drop(receiver)
    done
def finished(result: Result[(), FutureError]) -> bool:
    result.is_ok()
def count(sender: Sender[i64]) -> i64:
    drop(sender)
    1
def main() -> Result[(), AllocError | FutureError | IoError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
{body}    print(\"done\")?
    Ok(())
"
    )
}

#[test]
fn a_wait_inside_a_statement_rejects_endpoints_its_value_already_holds() {
    // Issue #347: the tuple, or the call's arguments, hold the receiver from
    // its move until the statement completes, across the nested wait.
    let pool = "    with ThreadPoolExecutor(1, 1)? as pool:\n        future = pool.submit(produce, sender)?\n";
    for (statement, at) in [
        (
            "        pair = (receiver, future.result()?)\n        inbox, _ = pair\n        drop(inbox)\n",
            "20:16",
        ),
        ("        drop((receiver, future.result()?))\n", "20:9"),
        (
            "        if keep(receiver, finished(future.result())):\n            pass\n",
            "20:12",
        ),
        (
            "        match keep(receiver, finished(future.result())):\n            case True:\n                pass\n            case False:\n                pass\n",
            "20:15",
        ),
        (
            "        for done in [keep(receiver, finished(future.result()))]?:\n            pass\n",
            "20:64",
        ),
    ] {
        let error = blocked_shutdown(&building_main(&format!("{pool}{statement}")));
        assert!(
            error.contains(
                "this result() waits for a job that holds `Sender[i64]` while the expression \
                 being evaluated still holds `Receiver[i64]`"
            ) && error.contains(&format!(
                "{at}: note: the expression here holds `Receiver[i64]`, moved from \
                 `receiver`, until the statement completes; wait in an earlier statement, \
                 before moving the endpoint"
            )),
            "{statement}\n{error}"
        );
    }
}

/// `main` for issue #350 probes: `index` evaluates a lock's computed index.
fn lock_index_main(index: &str) -> String {
    format!(
        "from std.sync import Mutex
def keep(receiver: Receiver[i64], done: bool) -> i64:
    drop(receiver)
    0
def slot(done: bool) -> i64:
    0
def main() -> Result[(), AllocError | IoError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    cells = [Mutex[i64](0)]?
    flags = [Mutex[bool](False)]?
    shared = [Shared(Mutex[i64](0))?]?
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender)?
{index}            *cell = 1
            print(*cell)?
    print(\"done\")?
    Ok(())
"
    )
}

#[test]
fn a_wait_inside_a_lock_place_rejects_endpoints_its_index_already_holds() {
    // Issue #350: the computed index holds the receiver from its move through
    // the nested wait, as any other `with` manager does.
    for (statement, at) in [
        (
            "        with cells[keep(receiver, future.result().is_ok())].lock() as cell:\n",
            "21:14",
        ),
        (
            "        with flags[0].lock() as flag, cells[keep(receiver, future.result().is_ok())].lock() as cell:\n",
            "21:39",
        ),
        (
            "        with shared[keep(receiver, future.result().is_ok())].lock() as cell:\n",
            "21:14",
        ),
    ] {
        let error = blocked_shutdown(&lock_index_main(statement));
        assert!(
            error.contains(
                "this result() waits for a job that holds `Sender[i64]` while the expression \
                 being evaluated still holds `Receiver[i64]`"
            ) && error.contains(&format!(
                "{at}: note: the expression here holds `Receiver[i64]`, moved from \
                 `receiver`, until the statement completes"
            )),
            "{statement}\n{error}"
        );
    }
    runs(
        &format!(
            "{PRODUCE}{}",
            lock_index_main(
                "        drop(receiver)\n        with cells[slot(future.result().is_ok())].lock() as cell:\n"
            )
        ),
        "1\ndone\n",
    );
}

#[test]
fn a_match_case_value_holds_its_endpoints_through_the_cases_shutdown() {
    // Issue #347: the case's pool shuts down after its final expression has
    // moved the receiver into the `match` value, before the binding stores it.
    let error = blocked_shutdown(&building_main(
        "    kept = match True:
        case True:
            pool = ThreadPoolExecutor(1, 1)?
            drop(pool.submit(produce, sender)?)
            receiver
        case False:
            drop(sender)
            receiver
    drop(kept)
",
    ));
    assert!(
        error.contains(
            "shuts down this pool after a job that holds `Sender[i64]` was submitted, while the \
             expression being evaluated still holds `Receiver[i64]`"
        ) && error.contains(
            "22:13: note: the expression here holds `Receiver[i64]`, moved from `receiver`, \
             until the statement completes; use the endpoint outside the pool's scope"
        ),
        "{error}"
    );
}

#[test]
fn statements_that_wait_before_moving_an_endpoint_are_accepted() {
    // Issue #347: a value that takes the endpoint after the wait, or only an
    // endpoint the job cannot block on, does not hold one through the wait.
    runs(
        &format!(
            "{PRODUCE}{}",
            building_main(
                "    drop(receiver)
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender)?
        pair = (future.result()?, 1)
        print(pair[1])?
",
            )
        ),
        "1\ndone\n",
    );
    runs(
        &format!(
            "{PRODUCE}{}",
            building_main(
                "    other, inbox = channel[str](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender)?
        drop(receiver)
        pair = (inbox, future.result()?)
        kept, _ = pair
        drop(kept)
        drop(other)
    kept = match True:
        case True:
            spare, unused = channel[i64](1)?
            drop(unused)
            spare
        case False:
            spare, unused = channel[i64](1)?
            drop(unused)
            spare
    print(count(kept))?
",
            )
        ),
        "1\ndone\n",
    );
}

/// Helpers that wait for a future's result or shut a pool down, reached by
/// direct, transitive, recursive, and indirect calls (issue #349).
const HELPERS: &str = "def finished(future: Future[()]) -> bool:
    future.result().is_ok()

def through(future: Future[()]) -> bool:
    finished(future)

def countdown(future: Future[()], n: i64) -> bool:
    if n == 0:
        return future.result().is_ok()
    # Calls start at 3 and reach this path only for n in 1..=3.
    previous = unchecked:
        n - 1
    countdown(future, previous)

def apply(wait: Callable[[Future[()]], bool], future: Future[()]) -> bool:
    wait(future)

def ignore(future: Future[()]) -> bool:
    drop(future)
    True

def keep(receiver: Receiver[i64], done: bool) -> i64:
    drop(receiver)
    0

def stop(pool: ThreadPoolExecutor) -> ():
    drop(pool)

def shut(pool: &ThreadPoolExecutor) -> ():
    pool.shutdown()

";

fn with_helpers(main: &str) -> String {
    format!("from std.concurrent import Future\n{PRODUCE}{HELPERS}{main}")
}

#[test]
fn calls_that_wait_for_a_passed_future_check_the_callers_receivers() {
    for (call, callee) in [
        ("finished(future)", "finished"),
        ("through(future)", "through"),
        ("countdown(future, 3)", "countdown"),
        // A call through a value is assumed to wait.
        ("apply(finished, future)", "apply"),
    ] {
        let error = support::check_source(&with_helpers(&format!(
            "def main() -> Result[(), AllocError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender)?
        ok = {call}
        drop(receiver)
    Ok(())
"
        )))
        .unwrap_err()
        .to_string();
        assert!(
            error.contains(&format!(
                "this call to `{callee}` can wait for the result of a job that holds \
                 `Sender[i64]` while `receiver` still holds `Receiver[i64]`"
            )),
            "{error}"
        );
        assert!(error.contains("before the call"), "{error}");
        assert!(error.contains("the job is submitted here"), "{error}");
    }
}

#[test]
fn a_call_that_waits_while_its_statement_holds_a_receiver_is_rejected() {
    let error = support::check_source(&with_helpers(
        "def main() -> Result[(), AllocError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(produce, sender)?
        index = keep(receiver, finished(future))
    Ok(())
",
    ))
    .unwrap_err()
    .to_string();
    assert!(
        error.contains(
            "this call to `finished` can wait for the result of a job that holds `Sender[i64]` \
             while the expression being evaluated still holds `Receiver[i64]`"
        ),
        "{error}"
    );
}

#[test]
fn calls_that_shut_down_a_passed_pool_check_the_callers_receivers() {
    for (call, callee) in [("stop(pool)", "stop"), ("shut(&pool)", "shut")] {
        let error = support::check_source(&with_helpers(&format!(
            "def main() -> Result[(), AllocError | PoolError]:
    sender, receiver = channel[i64](1)?
    pool = ThreadPoolExecutor(1, 1)?
    drop(pool.submit(produce, sender).drop_job())
    {call}
    drop(receiver)
    Ok(())
"
        )))
        .unwrap_err()
        .to_string();
        assert!(
            error.contains(&format!(
                "this call to `{callee}` can shut down a pool after a job that holds \
                 `Sender[i64]` was submitted, while `receiver` still holds `Receiver[i64]`"
            )),
            "{error}"
        );
    }
}

#[test]
fn calls_after_the_receiver_drops_or_that_do_not_wait_run() {
    for body in [
        "    drop(receiver)
    ok = finished(future)
    drop(other)",
        "    ok = ignore(future)
    drop(receiver)
    drop(other)",
        "    drop(receiver)
    stop(pool)
    drop(other)",
    ] {
        let source = with_helpers(&format!(
            "def main() -> Result[(), AllocError | IoError | PoolError | SubmitError[OnceClosure[[], ()]]]:
    sender, receiver = channel[i64](1)?
    unrelated, other = channel[str](1)?
    pool = ThreadPoolExecutor(1, 1)?
    future = pool.submit(produce, sender)?
{body}
    drop(unrelated)
    print(\"done\")?
    Ok(())
"
        ));
        runs(&source, "done\n");
    }
}

/// Helpers handed a pool by reference that submit a job to it, directly or
/// through a further call, and return nothing (issue #855).
const SUBMITTING: &str = "def go(pool: &ThreadPoolExecutor, sender: Sender[i64]) -> ():
    drop(pool.submit(produce, sender).drop_job())

def via(pool: &ThreadPoolExecutor, sender: Sender[i64]) -> ():
    go(pool, sender)

def give(pool: ThreadPoolExecutor, sender: Sender[i64]) -> ():
    go(&pool, sender)

class Holder:
    pool: ThreadPoolExecutor

";

fn submitting_main(body: &str) -> String {
    format!(
        "{PRODUCE}{SUBMITTING}def main() -> Result[(), AllocError | IoError | PoolError | str]:
    sender, receiver = channel[i64](1)?
    mut pool = ThreadPoolExecutor(1, 1)?
{body}    print(\"done\")?
    Ok(())
"
    )
}

#[test]
fn jobs_a_call_submits_to_a_passed_pool_block_its_shutdown() {
    for call in ["go(&pool, sender)", "via(&pool, sender)"] {
        for end in [
            "pool.shutdown()",
            "drop(pool)",
            "pool = ThreadPoolExecutor(1, 1)?",
        ] {
            let source = submitting_main(&format!("    {call}\n    {end}\n    drop(receiver)\n"));
            let error = support::check_source(&source).unwrap_err().to_string();
            assert!(
                error.contains(
                    "after a job that holds `Sender[i64]` was submitted, \
                     while `receiver` still holds `Receiver[i64]`"
                ),
                "{call}; {end}\n{error}"
            );
            assert!(
                error.contains("the job is submitted here"),
                "{call}; {end}\n{error}"
            );
        }
    }
}

/// A pool moved into the call shuts down inside it, after the job it submits;
/// a pool borrowed from a field shuts down with its holder.
#[test]
fn jobs_a_call_submits_block_a_moved_or_field_pool() {
    for (body, expected) in [
        (
            "    give(pool, sender)\n    drop(receiver)\n",
            "this call to `give` can shut down a pool after a job that holds `Sender[i64]` \
             was submitted, while `receiver` still holds `Receiver[i64]`",
        ),
        (
            "    holder = Holder(pool)\n    go(&holder.pool, sender)\n    drop(holder)\n    drop(receiver)\n",
            "this shuts down a pool after a job that holds `Sender[i64]` was submitted, \
             while `receiver` still holds `Receiver[i64]`",
        ),
    ] {
        let error = support::check_source(&submitting_main(body))
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{body}\n{error}");
    }
    runs(
        &submitting_main(
            "    holder = Holder(pool)\n    go(&holder.pool, sender)\n    drop(receiver)\n    drop(holder)\n",
        ),
        "done\n",
    );
}

/// The issue #855 reproduction: a later iteration replaces the pool that an
/// earlier one handed to the submitting helper. Jobs are matched to
/// receivers by message type, so `receiver` stands for the one each job feeds.
#[test]
fn a_pool_reassigned_after_a_submitting_call_in_a_loop_is_rejected() {
    let source = format!(
        "{PRODUCE}{SUBMITTING}def main() -> Result[(), AllocError | PoolError | str]:
    unrelated, receiver = channel[i64](1)?
    mut pool = ThreadPoolExecutor(1, 1)?
    for i in range(2):
        if i > 0:
            pool = ThreadPoolExecutor(1, 1)?
        sender, other = channel[i64](1)?
        drop(other)
        go(&pool, sender)
    drop(unrelated)
    drop(receiver)
    Ok(())
"
    );
    let error = support::check_source(&source).unwrap_err().to_string();
    assert!(
        error.contains("`receiver` still holds `Receiver[i64]`"),
        "{error}"
    );
}

#[test]
fn jobs_a_call_submits_run_once_the_receiver_drops() {
    runs(
        &submitting_main("    via(&pool, sender)\n    drop(receiver)\n    pool.shutdown()\n"),
        "done\n",
    );
}

/// Helpers that submit a job holding the sender they are handed to a pool of
/// their own and shut it down before returning, and are handed no pool
/// (issue #860).
const OWN_POOL: &str = "def scoped(sender: Sender[i64]) -> Result[(), PoolError | AllocError]:
    own = ThreadPoolExecutor(1, 1)?
    drop(own.submit(produce, sender).drop_job())
    Ok(())

def explicit(sender: Sender[i64]) -> Result[(), PoolError | AllocError]:
    own = ThreadPoolExecutor(1, 1)?
    drop(own.submit(produce, sender).drop_job())
    own.shutdown()
    Ok(())

def further(sender: Sender[i64]) -> Result[(), PoolError | AllocError]:
    scoped(sender)

def drains(sender: Sender[i64], inbox: Receiver[i64]) -> Result[(), PoolError | AllocError]:
    own = ThreadPoolExecutor(1, 1)?
    drop(own.submit(produce, sender).drop_job())
    drop(inbox)
    Ok(())

def private(count: i64) -> Result[(), PoolError | AllocError]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as own, receiver as inbox:
        drop(own.submit(produce, sender).drop_job())
    Ok(())

";

fn own_pool_main(body: &str) -> String {
    format!(
        "{PRODUCE}{OWN_POOL}def main() -> Result[(), AllocError | IoError | PoolError | str]:
    sender, receiver = channel[i64](1)?
{body}    print(\"done\")?
    Ok(())
"
    )
}

#[test]
fn a_call_that_shuts_down_its_own_pool_blocks_on_live_receivers() {
    for call in ["scoped", "explicit", "further"] {
        let source = own_pool_main(&format!("    {call}(sender)?\n    drop(receiver)\n"));
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(error.contains("pool shutdown is discovered"), "{error}");
        if call == "further" {
            assert!(error.contains("`further` calls `scoped`"), "{error}");
        }
        assert!(
            error.contains(if call == "explicit" {
                "explicit pool shutdown operation"
            } else {
                "owned-pool cleanup"
            }),
            "{error}"
        );
        assert!(
            error.contains(&format!(
                "this call to `{call}` can shut down a pool after a job that holds \
                 `Sender[i64]` was submitted, while `receiver` still holds `Receiver[i64]`"
            )),
            "{call}\n{error}"
        );
        assert!(
            error.contains("drop it, or end its `with` block, before the call"),
            "{call}\n{error}"
        );
    }
    // Handing the callee a share of the queue leaves the caller's own.
    let source = own_pool_main("    drains(sender, receiver.share())?\n    drop(receiver)\n");
    let error = support::check_source(&source).unwrap_err().to_string();
    assert!(
        error.contains("this call to `drains` can shut down a pool")
            && error.contains("`receiver` holds `Receiver[i64]`"),
        "{error}"
    );
    // A receiver moved into the call is the callee's to check, also as the
    // returned value's part.
    runs(
        &own_pool_main("    drop(drains(sender, receiver))\n"),
        "done\n",
    );
    runs(
        &format!(
            "{PRODUCE}{OWN_POOL}def main() -> Result[(), PoolError | AllocError]:
    sender, receiver = channel[i64](1)?
    drains(sender, receiver)
"
        ),
        "",
    );
}

/// The callee could take a receiver, but the returned value keeps the
/// caller's own through the call.
#[test]
fn a_returned_receiver_not_handed_to_the_call_blocks_its_own_pool() {
    let source = format!(
        "{PRODUCE}def go(sender: Sender[i64], spare: Option[Receiver[i64]]) -> Result[i64, PoolError | AllocError]:
    drop(spare)
    own = ThreadPoolExecutor(1, 1)?
    drop(own.submit(produce, sender).drop_job())
    Ok(1)

def make() -> Result[(Receiver[i64], i64), PoolError | AllocError]:
    sender, receiver = channel[i64](1)?
    return Ok((receiver, go(sender, Nothing)?))

def main() -> Result[(), PoolError | AllocError]:
    drop(make()?)
    Ok(())
"
    );
    let error = support::check_source(&source).unwrap_err().to_string();
    assert!(
        error.contains(
            "this call to `go` can shut down a pool after a job that holds `Sender[i64]` \
             was submitted, while the returned value still holds `Receiver[i64]`"
        ),
        "{error}"
    );
}

#[test]
fn a_call_that_shuts_down_its_own_pool_blocks_under_a_lock() {
    // `lock_now()` cannot wait, but the lock it takes is held like any other.
    for (lock, error_type) in [("lock()", ""), ("lock_now()?", " | LockError")] {
        let source = format!(
            "from std.sync import Mutex, LockError

def bump(counter: Shared[Mutex[i64]]) -> Result[(), OverflowError[i64]]:
    with counter.lock() as value:
        *value = *value + 1
    Ok(())

def bumping(counter: Shared[Mutex[i64]]) -> Result[(), PoolError | AllocError]:
    with ThreadPoolExecutor(1, 1)? as own:
        drop(own.submit(bump, counter).drop_job())
    Ok(())

def main() -> Result[(), AllocError | PoolError{error_type}]:
    counter = Shared(Mutex(0))?
    with counter.{lock} as value:
        bumping(counter.share())?
    Ok(())
"
        );
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains(
                "this call to `bumping` can shut down a pool after a job that can lock a \
                 `Mutex[i64]` was submitted, while this function holds a lock on a `Mutex[i64]`"
            ),
            "{source}\n{error}"
        );
    }
}

/// The receiver is gone before the call, and a helper whose job holds only
/// a sender it makes itself cannot hold the caller's.
#[test]
fn a_call_that_shuts_down_its_own_pool_runs_without_live_receivers() {
    runs(
        &own_pool_main("    drop(receiver)\n    further(sender)?\n"),
        "done\n",
    );
    runs(
        &own_pool_main("    private(0)?\n    drop(sender)\n    drop(receiver)\n"),
        "done\n",
    );
}

/// Helpers that return a future they are handed, or one they submit
/// themselves (issue #352).
const RETURNING: &str =
    "def submitted[T, F](result: Result[Future[T], SubmitError[F]]) -> Result[Future[T], str]:
    match result:
        case Ok(future):
            Ok(future)
        case Err(_):
            Err(\"submission failed\")

def same(future: Future[()]) -> Future[()]:
    future

def wrapped(future: Future[()]) -> Option[Future[()]]:
    Some(future)

def again[T, F](result: Result[Future[T], SubmitError[F]]) -> Result[Future[T], str]:
    submitted(result)

def start(pool: &ThreadPoolExecutor, sender: Sender[i64]) -> Result[Future[()], str]:
    submitted(pool.submit(produce, sender))

def finished(future: Future[()]) -> bool:
    future.result().is_ok()

def keep(receiver: Receiver[i64], done: bool) -> bool:
    drop(receiver)
    done

";

/// `main` for issue #352 probes: `sender` goes to the job, `receiver` stays,
/// and `other` stays live without a matching sender in any job.
fn returning_main(body: &str) -> String {
    format!(
        "from std.concurrent import Future
{PRODUCE}{RETURNING}def main() -> Result[(), AllocError | IoError | PoolError | str]:
    with ThreadPoolExecutor(1, 1)? as pool:
        sender, receiver = channel[i64](1)?
        unrelated, other = channel[str](1)?
{body}        drop(unrelated)
        drop(other)
    print(\"done\")?
    Ok(())
"
    )
}

#[test]
fn a_future_returned_by_a_helper_keeps_its_job() {
    let waits = "this result() waits for a job that holds `Sender[i64]` \
                 while `receiver` still holds `Receiver[i64]`";
    for (statement, expected) in [
        ("future = submitted(pool.submit(produce, sender))?", waits),
        (
            "submission = pool.submit(produce, sender)\n        future = submitted(submission)?",
            waits,
        ),
        (
            "future = same(pool.submit(produce, sender).unwrap())",
            waits,
        ),
        (
            "future = wrapped(pool.submit(produce, sender).unwrap()).unwrap()",
            waits,
        ),
        ("future = again(pool.submit(produce, sender))?", waits),
        (
            "future = same(same(pool.submit(produce, sender).unwrap()))",
            waits,
        ),
        // The callee submits the job itself.
        ("future = start(&pool, sender)?", waits),
    ] {
        let source = returning_main(&format!(
            "        {statement}\n        ok = future.result().is_ok()\n        drop(receiver)\n"
        ));
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(error.contains(expected), "{statement}\n{error}");
        assert!(
            error.contains("the job is submitted here"),
            "{statement}\n{error}"
        );
    }
}

#[test]
fn a_returned_future_is_checked_where_a_call_or_statement_waits_for_it() {
    for (statement, expected) in [
        // A call handed the returned future (issue #349).
        (
            "future = submitted(pool.submit(produce, sender))?\n        ok = finished(future)",
            "this call to `finished` can wait for the result of a job that holds `Sender[i64]` \
             while `receiver` still holds `Receiver[i64]`",
        ),
        // The statement holds `receiver` across the wait (issue #347).
        (
            "ok = keep(receiver, submitted(pool.submit(produce, sender))?.result().is_ok())",
            "this result() waits for a job that holds `Sender[i64]` \
             while the expression being evaluated still holds `Receiver[i64]`",
        ),
    ] {
        let source = returning_main(&format!("        {statement}\n"));
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(error.contains(expected), "{statement}\n{error}");
    }
}

#[test]
fn futures_returned_by_helpers_run_once_the_receiver_drops() {
    for statement in [
        "drop(receiver)\n        future = submitted(pool.submit(produce, sender))?\n        ok = future.result().is_ok()",
        "future = start(&pool, sender)?\n        drop(receiver)\n        ok = same(future).result().is_ok()",
        "future = again(pool.submit(produce, sender))?\n        drop(receiver)\n        ok = finished(future)",
    ] {
        runs(&returning_main(&format!("        {statement}\n")), "done\n");
    }
}

/// Methods on futures and executors read out of temporaries (issue #599
/// follow-up). Joining the worker first makes each temporary the last owner of
/// its future, so the result is destroyed at the end of the statement.
/// Completion alone does not synchronize the worker's future release.
/// Under `--all-features` the allocation-checks runtime also checks that the
/// executor in a temporary list was released.
#[test]
fn methods_on_temporary_projections_release_futures_and_executors() {
    runs(
        r#"
class Point:
    x: i64
    name: str
    def __del__(self: &mut Point) -> ():
        print("drop", self.name).unwrap()
class Hold:
    f: Future[Point]
def make() -> Point:
    Point(1, "r")
def main() -> Result[(), Failure]:
    with ThreadPoolExecutor(1, 4)? as pool:
        f = pool.submit(make)?
        g = pool.submit(make)?
        h = pool.submit(make)?
        pool.shutdown()
        print(f.wait_timeout(5000))?
        print([f]?[0].done())?
        print("after list")?
        print(g.wait_timeout(5000))?
        print(Hold(g).f.done())?
        print("after field")?
        print(h.wait_timeout(5000))?
        print([[h]?]?[0][0].done())?
        print("after nested")?
    [ThreadPoolExecutor(1, 4)?]?[0].shutdown()
    print("end")?
    Ok(())
"#,
        "True\nTrue\ndrop r\nafter list\nTrue\nTrue\ndrop r\nafter field\n\
         True\nTrue\ndrop r\nafter nested\nend\n",
    );
}

#[test]
fn pool_sizes_are_positive_domain_values() {
    for source in [
        "ThreadPoolExecutor(0, 2).unwrap()",
        "ThreadPoolExecutor(2, 0).unwrap()",
        "n = 2\nThreadPoolExecutor(n, 2).unwrap()",
    ] {
        let error = support::check_error(source);
        assert!(error.contains("Positive"), "{error}");
        if source.starts_with("n =") {
            assert!(error.contains("Positive.try_from(value)?"), "{error}");
        }
    }
    runs(
        r#"
def value() -> i64:
    9
def main() -> Result[(), PoolError | RangeError | SubmitError[()] | FutureError | IoError]:
    workers = Positive.try_from(1)?
    with ThreadPoolExecutor(workers, 2)? as pool:
        future = pool.submit(value).drop_job()?
        print(future.result()?)?
    Ok(())
"#,
        "9\n",
    );
}

// Issue #893: an unknown capture-free callback without access to pool
// capabilities must not turn a submission-only helper into a shutdown.
const UNRELATED_CALLBACKS: &str = "def ping() -> ():
    pass

def apply(f: Callable[[], ()]) -> ():
    f()

def through(f: Callable[[], ()]) -> ():
    apply(f)

def recursive(f: Callable[[], ()], again: bool) -> ():
    if again:
        recursive(f, False)
    else:
        f()

";

#[test]
fn unrelated_callable_does_not_shut_down_a_helpers_pool() {
    for call in ["apply(ping)", "through(ping)", "recursive(ping, True)"] {
        for (parameter, submit, argument) in [
            ("&ThreadPoolExecutor", "submit", "&pool"),
            ("Submitter", "submit_nowait", "pool.submitter()"),
        ] {
            let source = format!(
                "{UNRELATED_CALLBACKS}def produce(sender: Sender[i64]) -> ():
    drop(sender.send(1))

def helper(pool: {parameter}, sender: Sender[i64]) -> ():
    {call}
    drop(pool.{submit}(produce, sender).drop_job())

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool, receiver as inbox:
        helper({argument}, sender)
        print(inbox.recv().unwrap()).unwrap()
"
            );
            runs(&source, "1\n");
        }
    }
}

#[test]
fn callable_with_pool_authority_still_shuts_down_a_helpers_pool() {
    for (declaration, callback, call) in [
        (
            "def stop(pool: &ThreadPoolExecutor) -> ():\n    pool.shutdown()\n\ndef apply_pool(f: Callable[[&ThreadPoolExecutor], ()], pool: &ThreadPoolExecutor) -> ():\n    f(pool)\n",
            "",
            "apply_pool(stop, pool)",
        ),
        (
            "def apply_closure[F: Callable[[], ()]](f: &F) -> ():\n    f()\n",
            "    stop = def [&pool]() -> ():\n        pool.shutdown()\n",
            "apply_closure(&stop)",
        ),
    ] {
        let source = format!(
            "{declaration}def helper(pool: &ThreadPoolExecutor, sender: Sender[i64]) -> ():
    drop(pool.submit(produce, sender).drop_job())
{callback}    {call}

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool, receiver as inbox:
        helper(&pool, sender)
        drop(inbox.recv())
"
        );
        let error = blocked_shutdown(&source);
        assert!(error.contains("this call to `helper`"), "{error}");
        if callback.is_empty() {
            assert!(
                error.contains("assumed in `apply_pool`: indirect Callable call"),
                "{error}"
            );
        } else {
            assert!(
                error.contains("pool shutdown is discovered")
                    && error.contains("explicit pool shutdown operation"),
                "{error}"
            );
            assert!(!error.contains("assumed"), "{error}");
        }
    }
}

#[test]
fn unrelated_callable_does_not_hide_concrete_or_owned_shutdowns() {
    for shutdown in ["pool.shutdown()", "own = ThreadPoolExecutor(1, 1).unwrap()"] {
        for body in [
            format!("    apply(ping)\n    {shutdown}\n"),
            format!("    {shutdown}\n    apply(ping)\n"),
        ] {
            let source = format!(
                "{UNRELATED_CALLBACKS}def helper(pool: &ThreadPoolExecutor, sender: Sender[i64]) -> ():
    drop(pool.submit(produce, sender).drop_job())
{body}
def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool, receiver as inbox:
        helper(&pool, sender)
        drop(inbox.recv())
"
            );
            let error = blocked_shutdown(&source);
            assert!(error.contains("this call to `helper`"), "{error}");
        }
    }
}

#[test]
fn callable_handed_sender_can_create_and_shut_down_its_own_pool() {
    for (ty, argument, declaration, forwarded) in [
        ("Sender[i64]", "sender.share()", "", "sender"),
        (
            "list[Sender[i64]]",
            "[sender.share()].unwrap()",
            "",
            "sender[0].share()",
        ),
        (
            "&Holder",
            "&Holder(sender.share())",
            "class Holder:\n    sender: Sender[i64]\n\n",
            "sender.sender.share()",
        ),
    ] {
        let source = format!(
            "{declaration}def stop(sender: {ty}) -> ():
    own = ThreadPoolExecutor(1, 1).unwrap()
    drop(own.submit(produce, {forwarded}).drop_job())

def helper(f: Callable[[{ty}], ()], submitter: Submitter, sender: Sender[i64]) -> ():
    f({argument})
    drop(submitter.submit_nowait(produce, sender).drop_job())

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool, receiver as inbox:
        helper(stop, pool.submitter(), sender)
        drop(inbox.recv())
"
        );
        let error = blocked_shutdown(&source);
        assert!(error.contains("this call to `helper`"), "{error}");
    }
}

#[test]
fn callable_handed_mutex_can_create_and_shut_down_its_own_pool() {
    let source = "from std.sync import Mutex

def work(counter: Shared[Mutex[i64]]) -> ():
    with counter.lock() as value:
        pass

def stop(counter: Shared[Mutex[i64]]) -> ():
    own = ThreadPoolExecutor(1, 1).unwrap()
    drop(own.submit(work, counter).drop_job())

def helper(f: Callable[[Shared[Mutex[i64]]], ()], submitter: Submitter, counter: Shared[Mutex[i64]]) -> ():
    f(counter.share())
    drop(submitter.submit_nowait(work, counter).drop_job())

def main() -> ():
    counter = Shared(Mutex(0)).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool:
        with counter.lock() as value:
            helper(stop, pool.submitter(), counter.share())
";
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(
        error.contains("this call to `helper` is assumed capable of shutting down a pool")
            && error.contains("holds a lock on a `Mutex[i64]`"),
        "{error}"
    );
}

#[test]
fn erased_no_argument_callable_still_may_shut_down_a_pool() {
    let source = format!(
        "{UNRELATED_CALLBACKS}def helper(f: BoxedCallable[[], ()], submitter: Submitter, sender: Sender[i64]) -> ():
    f()
    drop(submitter.submit_nowait(produce, sender).drop_job())

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool, receiver as inbox:
        helper(BoxedCallable(ping).unwrap(), pool.submitter(), sender)
        drop(inbox.recv())
"
    );
    let error = blocked_shutdown(&source);
    assert!(
        error.contains("pool shutdown is assumed in `helper`: erased BoxedCallable call"),
        "{error}"
    );
}

#[test]
fn callable_destructors_and_returned_authority_stay_conservative() {
    for (declaration, ty, callback, invoke) in [
        (
            "class Guard:\n    def __del__(self) -> ():\n        pass\n\ndef finish(value: Guard) -> ():\n    drop(value)\n",
            "Callable[[Guard], ()]",
            "finish",
            "f(Guard())",
        ),
        (
            "def make() -> ThreadPoolExecutor:\n    ThreadPoolExecutor(1, 1).unwrap()\n",
            "Callable[[], ThreadPoolExecutor]",
            "make",
            "drop(f())",
        ),
    ] {
        let source = format!(
            "{declaration}def helper(f: {ty}, submitter: Submitter, sender: Sender[i64]) -> ():
    {invoke}
    drop(submitter.submit_nowait(produce, sender).drop_job())

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool, receiver as inbox:
        helper({callback}, pool.submitter(), sender)
        drop(inbox.recv())
"
        );
        let error = blocked_shutdown(&source);
        assert!(error.contains("this call to `helper`"), "{error}");
    }
}

#[test]
fn callable_handed_aggregate_pool_authority_remains_conservative() {
    let error = blocked_shutdown(
        "class Holder:
    pool: ThreadPoolExecutor

def stop(holder: &Holder) -> ():
    holder.pool.shutdown()

def helper(f: Callable[[&Holder], ()], holder: &Holder, sender: Sender[i64]) -> ():
    drop(holder.pool.submit(produce, sender).drop_job())
    f(holder)

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    holder = Holder(ThreadPoolExecutor(1, 1).unwrap())
    helper(stop, &holder, sender)
    drop(receiver)
",
    );
    assert!(error.contains("this call to `helper`"), "{error}");
}

#[test]
fn unrelated_callable_does_not_hide_callee_owned_job_cleanup() {
    for submit in [
        "own = ThreadPoolExecutor(1, 1).unwrap()\n    drop(own.submit(produce, sender).drop_job())",
        "drop(ThreadPoolExecutor(1, 1).unwrap().submit(produce, sender).drop_job())",
    ] {
        let error = blocked_shutdown(&format!(
            "{UNRELATED_CALLBACKS}def helper(sender: Sender[i64]) -> ():
    apply(ping)
    {submit}

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    helper(sender)
    drop(receiver)
"
        ));
        assert!(error.contains("this call to `helper`"), "{error}");
    }
}

// Issue #894: these fixtures must stay rejected for their original hazards;
// the added notes explain the effect, not a relaxation of shutdown checking.
#[test]
fn shutdown_diagnostics_explain_transitive_assumptions_at_both_entry_points() {
    for (ty, submit, argument) in [
        ("&ThreadPoolExecutor", "submit", "&pool"),
        ("Submitter", "submit_nowait", "pool.submitter()"),
    ] {
        let source = format!(
            "def ping(sender: Sender[i64]) -> ():
    drop(sender)

def apply(f: Callable[[Sender[i64]], ()], sender: Sender[i64]) -> ():
    f(sender)

def through(sender: Sender[i64], again: bool) -> ():
    if again:
        through(sender, False)
    else:
        apply(ping, sender)

def helper(pool: {ty}, sender: Sender[i64]) -> ():
    through(sender.share(), True)
    drop(pool.{submit}(produce, sender).drop_job())

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool, receiver as inbox:
        helper({argument}, sender)
        drop(inbox.recv())
"
        );
        let error = blocked_shutdown(&source);
        for expected in [
            "this call to `helper` is assumed capable of shutting down a pool",
            "`helper` calls `through`",
            "`through` calls `apply`",
            "pool shutdown is assumed in `apply`: indirect Callable call",
            "input/result types may expose pool authority or job hazards",
            "not by pool identity or call order",
            "`receiver` holds `Receiver[i64]`",
        ] {
            assert!(error.contains(expected), "missing {expected}: {error}");
        }
        if ty == "&ThreadPoolExecutor" {
            assert!(
                error.contains("pool capability passed through `pool`"),
                "{error}"
            );
            assert!(error.contains("the job is submitted here"), "{error}");
        } else {
            assert!(!error.contains("pool capability passed"), "{error}");
        }
        assert_eq!(error, blocked_shutdown(&source));
    }
}

#[test]
fn shutdown_diagnostics_explain_erased_protocol_calls() {
    let error = blocked_shutdown(
        "protocol Action:
    def act(self) -> ():
        pass

class Ping:
    def act(self) -> ():
        pass

def helper(action: &Box[Action], submitter: Submitter, sender: Sender[i64]) -> ():
    action.act()
    drop(submitter.submit_nowait(produce, sender).drop_job())

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    action = Box[Action](Ping()).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool, receiver as inbox:
        helper(&action, pool.submitter(), sender)
        drop(inbox.recv())
",
    );
    assert!(
        error.contains("pool shutdown is assumed in `helper`: erased boxed-protocol call"),
        "{error}"
    );
}

#[test]
fn shutdown_diagnostics_prefer_concrete_witnesses_after_capable_callbacks() {
    for shutdown in ["pool.shutdown()", "own = ThreadPoolExecutor(1, 1).unwrap()"] {
        let error = blocked_shutdown(&format!(
            "def ping(sender: Sender[i64]) -> ():
    drop(sender)

def apply(f: Callable[[Sender[i64]], ()], sender: Sender[i64]) -> ():
    f(sender)

def stop(pool: &ThreadPoolExecutor) -> ():
    {shutdown}

def helper(pool: &ThreadPoolExecutor, sender: Sender[i64]) -> ():
    apply(ping, sender.share())
    drop(pool.submit(produce, sender).drop_job())
    stop(pool)

def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool, receiver as inbox:
        helper(&pool, sender)
        drop(inbox.recv())
"
        ));
        let reason = if shutdown == "pool.shutdown()" {
            "explicit pool shutdown operation"
        } else {
            "owned-pool cleanup: local `own`"
        };
        assert!(error.contains(reason), "{error}");
        assert!(error.contains("`helper` calls `stop`"), "{error}");
        assert!(
            error.contains("pool shutdown is discovered in `stop`"),
            "{error}"
        );
        assert!(
            !error.contains("assumed") && !error.contains("calls `apply`"),
            "{error}"
        );
    }
}

/// Issue #902: a scheduler that is its jobs' only receiver hangs in blocking
/// `submit` once workers block on a full completion channel and the queue
/// fills. One worker, queue 1 and channel 1 fit three jobs; the fourth hangs.
/// This records the documented limitation (B22); the program is killed by the
/// watchdog below rather than left hanging.
#[test]
fn blocking_submission_before_receiving_hangs_once_completions_fill() {
    let program = |batch: usize| {
        format!(
            r#"type E = AllocError | IoError | PoolError | RecvError | OverflowError[i64] | SubmitError[()]

def work(value: i64, sender: Sender[i64]) -> ():
    drop(sender.send(value))

def dispatch(pool: &ThreadPoolExecutor, outbox: &Sender[i64], inbox: &Receiver[i64]) -> Result[i64, E]:
    mut i = 0
    while i < {batch}:
        drop(pool.submit(work, 1, outbox.share()).drop_job()?)
        i += 1
    mut total = 0
    while i > 0:
        total += inbox.recv()?
        i -= 1
    Ok(total)

def main() -> Result[(), E]:
    outbox, receiver = channel[i64](1)?
    with ThreadPoolExecutor(1, 1)? as pool, receiver as inbox:
        print(dispatch(pool, &outbox, inbox)?)?
    Ok(())
"#
        )
    };
    let (_dir, three) = support::build_file(&program(3));
    let output = support::output_within(
        &mut std::process::Command::new(three),
        b"",
        std::time::Duration::from_secs(15),
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "3\n");

    let (_dir, four) = support::build_file(&program(4));
    let mut child = std::process::Command::new(four)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("the saturated blocking scheduler finished with {status:?}");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
}

/// Issue #902: receiving one completion whenever `submit_nowait` reports
/// `Full`, then retrying the retained job, completes batches far larger than
/// workers + queue + channel capacity, for differing capacities, and keeps a
/// worker's typed error.
#[test]
fn receiving_on_full_completes_batches_beyond_pool_and_channel_capacity() {
    runs(
        r#"type Completion = Result[i64, OverflowError[i64]]
type ScheduleError = OverflowError[i64] | RecvError | SubmitError[()]

def square(value: i64) -> Result[i64, OverflowError[i64]]:
    Ok(value * value)

def work(value: i64, sender: Sender[Completion]) -> ():
    drop(sender.send(square(value)))

def receive_one(inbox: &Receiver[Completion], outstanding: &mut i64, received: &mut i64) -> Result[i64, ScheduleError]:
    completion = inbox.recv()?
    *outstanding -= 1
    *received += 1
    Ok(completion?)

def admit[F: OnceCallable[[], ()]](pool: &ThreadPoolExecutor, job: F, inbox: &Receiver[Completion], outstanding: &mut i64, received: &mut i64, total: &mut i64) -> Result[(), ScheduleError]:
    mut attempt = pool.submit_nowait(job)
    while True:
        match attempt:
            case Err(SubmitError.Full(job)):
                if *outstanding == 0:
                    attempt = pool.submit(job)
                else:
                    *total += receive_one(inbox, outstanding, received)?
                    attempt = pool.submit_nowait(job)
            case _ as other:
                drop(other.drop_job()?)
                break
    *outstanding += 1
    Ok(())

def dispatch(pool: &ThreadPoolExecutor, count: i64, poison: i64, outbox: &Sender[Completion], inbox: &Receiver[Completion]) -> Result[i64, ScheduleError]:
    mut outstanding = 0
    mut received = 0
    mut total = 0
    mut i = 1
    while i <= count:
        value = 9223372036854775807 if i == poison else i
        sender = outbox.share()
        job = def once [value, sender]() -> ():
            work(value, sender)
        admit(pool, job, inbox, &mut outstanding, &mut received, &mut total)?
        i += 1
    while outstanding > 0:
        total += receive_one(inbox, &mut outstanding, &mut received)?
    # Every accepted job's completion was received exactly once.
    if received != count:
        return Ok(-1)
    Ok(total)

def run(count: i64, poison: i64, workers: Positive[i64], queue: Positive[i64], completions: Positive[i64]) -> Result[i64, AllocError | PoolError | ScheduleError]:
    outbox, receiver = channel[Completion](completions)?
    with ThreadPoolExecutor(workers, queue)? as pool, receiver as inbox:
        return dispatch(pool, count, poison, &outbox, inbox)

def main() -> Result[(), AllocError | IoError | PoolError | ScheduleError]:
    print(run(50, 0, 1, 1, 1)?)?
    print(run(40, 0, 1, 3, 2)?)?
    print(run(40, 0, 3, 1, 1)?)?
    print(run(30, 0, 2, 2, 5)?)?
    match run(30, 7, 1, 1, 1):
        case Err(OverflowError(_)):
            print("worker error preserved")?
        case _ as other:
            drop(other?)
    Ok(())
"#,
        "42925\n22140\n22140\n9455\nworker error preserved\n",
    );
}

#[test]
fn race_ok_checks_the_callers_receiver_and_lock_before_waiting() {
    let channel = r#"from std.sync import race_ok

def main() -> Result[(), IoError | AllocError | PoolError]:
    stop = CancellationToken()?
    sender, receiver = channel[i64](1)?
    sender.send(1).unwrap()
    with ThreadPoolExecutor(2, 2)? as pool:
        a = def once [sender]() -> Result[i64, str]:
            drop(sender.send(2))
            Ok(10)
        b = def once () -> Result[i64, str]:
            Err("no answer")
        value = race_ok(pool, a, b, &stop).unwrap()
        drop(receiver)
        print(value)?
    Ok(())
"#;
    let error = support::check_source(channel).unwrap_err().to_string();
    assert!(
        error.contains("can wait for the result of a job that holds `Sender[i64]`"),
        "{error}"
    );
    assert!(
        error.contains("`receiver` still holds `Receiver[i64]`"),
        "{error}"
    );
    runs(
        &channel
            .replace("        drop(receiver)\n", "")
            .replace("        value =", "        drop(receiver)\n        value ="),
        "10\n",
    );

    // The loser cooperates with cancellation, then needs the caller's lock
    // for cleanup. The scope cannot unlock until the race returns.
    let locked = r#"from std.sync import race_ok, Mutex

def main() -> Result[(), IoError | AllocError | PoolError]:
    stop = CancellationToken()?
    started = CancellationToken()?
    lock = Shared(Mutex(10))?
    shared = lock.share()
    signal = started.share()
    cancel = stop.share()
    with ThreadPoolExecutor(2, 2)? as pool:
        a = def once [shared, signal, cancel]() -> Result[i64, str]:
            signal.cancel()
            cancel.wait()
            with shared.lock():
                Err("stopped")
        b = def once [started]() -> Result[i64, str]:
            started.wait()
            Ok(42)
        with lock.lock():
            print(race_ok(pool, a, b, &stop).unwrap())?
    Ok(())
"#;
    let error = support::check_source(locked).unwrap_err().to_string();
    assert!(
        error.contains("can wait for the result of a job that can lock a `Mutex[i64]`"),
        "{error}"
    );
    assert!(error.contains("before the call"), "{error}");
    runs(
        &locked.replace("        with lock.lock():\n    ", ""),
        "42\n",
    );
}

#[test]
fn helper_submission_waits_follow_calls_and_match_future_result_types() {
    let source = format!(
        "{PRODUCE}
def join(pool: &ThreadPoolExecutor, sender: Sender[i64]) -> ():
    future = pool.submit(produce, sender).unwrap()
    drop(future.result())

def relay(pool: &ThreadPoolExecutor, sender: Sender[i64]) -> ():
    join(pool, sender)

def main() -> Result[(), AllocError | PoolError]:
    sender, receiver = channel[i64](1)?
    with ThreadPoolExecutor(2, 2)? as pool:
        relay(pool, sender)
        drop(receiver)
    Ok(())
"
    );
    let error = support::check_source(&source).unwrap_err().to_string();
    assert!(
        error.contains("this call to `relay` can wait for the result"),
        "{error}"
    );
    // The waited job returns i64. Only the unrelated () job can send.
    runs(
        &source.replace(
            "drop(future.result())",
            "drop(future)\n    drop(pool.submit(def once () -> i64: 1).unwrap().result())",
        ),
        "",
    );
}

#[test]
fn race_ok_binds_named_replicas_and_returns_them_on_rejection() {
    runs(
        r#"from std.sync import race_ok as race, RaceError

def local() -> Result[i64, str]:
    Err("gone")

def remote() -> Result[i64, str]:
    Ok(42)

def main() -> Result[(), IoError | AllocError | PoolError]:
    stop = CancellationToken()?
    pool = ThreadPoolExecutor(2, 2)?
    print(race(&pool, local, remote, &stop).unwrap())?
    again = CancellationToken()?
    pool.shutdown()
    match race(&pool, second=remote, first=local, stop=&again):
        case Err(RaceError.First(SubmitError.Shutdown(first), second)):
            print(first().is_err(), second().unwrap())?
        case _ as other:
            drop(other)
    Ok(())
"#,
        "42\nTrue 42\n",
    );
}

#[test]
fn race_ok_requires_known_zero_argument_workers() {
    let source = r#"from std.sync import race_ok

def remote() -> Result[i64, str]:
    Ok(42)

def main() -> Result[(), IoError | AllocError | PoolError]:
    stop = CancellationToken()?
    with ThreadPoolExecutor(2, 2)? as pool:
        local = def once () -> Result[i64, str]:
            Err("gone")
        print(race_ok(pool, local, remote, &stop).unwrap())?
    Ok(())
"#;
    runs(source, "42\n");
    let indirect = source
        .replace("        print(", "        job = remote\n        print(")
        .replace("local, remote,", "local, job,");
    let error = support::check_source(&indirect).unwrap_err().to_string();
    assert!(error.contains("indirect Callable"), "{error}");
    let arity = source.replace("remote()", "remote(value: i64)");
    let error = support::check_source(&arity).unwrap_err().to_string();
    assert!(error.contains("must take no arguments"), "{error}");
}

#[test]
fn user_code_cannot_claim_a_future_is_ready() {
    let source = r#"def main() -> Result[(), AllocError | PoolError]:
    with ThreadPoolExecutor(1, 1)? as pool:
        future = pool.submit(def once () -> i64: 42).unwrap()
        drop(future.__ready_result())
    Ok(())
"#;
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(error.contains("Future supports result()"), "{error}");
}

#[test]
fn race_ok_waits_past_an_error_and_keeps_both_failures_in_input_order() {
    runs(
        r#"from std.sync import race_ok, RaceError, RaceFailure

type Outcome = Result[list[i64], str]

def main() -> Result[(), IoError | AllocError | PoolError]:
    with ThreadPoolExecutor(1, 2)? as pool:
        # One worker makes the error the first completion.
        stop = CancellationToken()?
        signal = stop.share()
        values = [42]?
        a = def once () -> Outcome:
            Err("early")
        b = def once [signal, values]() -> Outcome:
            if signal.wait_timeout_ms(20u64):
                return Err("cancelled too early")
            Ok(values)
        print(race_ok(pool, a, b, &stop).unwrap(), stop.is_cancelled())?
    with ThreadPoolExecutor(2, 2)? as pool:
        stop = CancellationToken()?
        ready = CancellationToken()?
        signal = ready.share()
        a = def once [ready]() -> Outcome:
            ready.wait()
            Err("left")
        b = def once [signal]() -> Outcome:
            signal.cancel()
            Err("right")
        match race_ok(pool, a, b, &stop):
            case Err(RaceError.Both(RaceFailure.Job(left), RaceFailure.Job(right))):
                print(left, right)?
            case _ as other:
                drop(other)
    with ThreadPoolExecutor(2, 2)? as pool:
        # A late success must be collected without replacing the winner.
        stop = CancellationToken()?
        signal = stop.share()
        ready = CancellationToken()?
        started = ready.share()
        values = [1]?
        other = [2]?
        first = def once [ready, values]() -> Outcome:
            ready.wait()
            Ok(values)
        second = def once [signal, started, other]() -> Outcome:
            started.cancel()
            signal.wait()
            Ok(other)
        print(race_ok(pool, first, second, &stop).unwrap())?
    Ok(())
"#,
        "[42] True\nleft right\n[1]\n",
    );
}

#[test]
fn race_ok_preserves_unsubmitted_jobs_and_leaves_other_work_alone() {
    runs(
        r#"from std.sync import race_ok, RaceError, RaceFailure

type Outcome = Result[list[i64], str]

def job(value: i64) -> OnceClosure[[], Outcome]:
    values = [value].unwrap()
    def once [values]() -> Outcome:
        Ok(values)

def main() -> Result[(), IoError | AllocError | PoolError | SubmitError[()] | FutureError]:
    stop = CancellationToken()?
    closed = ThreadPoolExecutor(1, 1)?
    closed.shutdown()
    match race_ok(&closed, job(1), job(2), &stop):
        case Err(RaceError.First(SubmitError.Shutdown(first), second)):
            print(first().unwrap(), second().unwrap(), stop.is_cancelled())?
        case _ as other:
            drop(other)
    # One busy worker and one vacant queue slot force the second rejection.
    gate = CancellationToken()?
    started = CancellationToken()?
    signal = started.share()
    release = gate.share()
    with ThreadPoolExecutor(1, 1)? as pool, gate.cancel_on_exit():
        busy = def once [signal, release]() -> i64:
            signal.cancel()
            release.wait()
            99
        unrelated = pool.submit(busy).drop_job()?
        started.wait()
        match race_ok(pool, job(3), job(4), &stop):
            case Err(RaceError.Second(SubmitError.Full(second), Err(RaceFailure.Future(FutureError.Cancelled)))):
                print(second().unwrap(), stop.is_cancelled())?
            case _ as other:
                drop(other)
        gate.cancel()
        print(unrelated.result()?)?
    Ok(())
"#,
        "[1] [2] False\n[4] True\n99\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn race_ok_returns_both_jobs_if_slot_allocation_fails() {
    runs(
        r#"from std.sync import race_ok, RaceError

def main() -> Result[(), AllocError | PoolError | IoError]:
    stop = CancellationToken()?
    with ThreadPoolExecutor(2, 2)? as pool:
        first = def once () -> Result[i64, str]:
            Ok(1)
        second = def once () -> Result[i64, str]:
            Ok(2)
        print("__test_fail_allocations_after_0__")?
        result = race_ok(pool, first, second, &stop)
        print("__test_restore_allocations__")?
        match result:
            case Err(RaceError.Allocation(AllocError.OutOfMemory, a, b)):
                print(a().unwrap(), b().unwrap(), stop.is_cancelled())?
            case _ as other:
                drop(other)
    Ok(())
"#,
        "__test_fail_allocations_after_0__\n__test_restore_allocations__\n1 2 False\n",
    );
}

#[test]
fn collector_waits_in_helpers_only_count_after_admission() {
    // The full channel keeps the first job blocked until start returns.
    let poll = r#"from std.sync import Completions

def start(pool: &ThreadPoolExecutor, sender: Sender[i64]) -> ():
    mut done = Completions[i64](1).unwrap()
    job = def once [sender]() -> i64:
        sender.send(2).unwrap()
        10
    drop(done.submit(pool, job).unwrap())
    drop(done.next_now())

def main() -> Result[(), IoError | AllocError | PoolError]:
    sender, receiver = channel[i64](1)?
    sender.send(1).unwrap()
    with ThreadPoolExecutor(1, 1)? as pool:
        start(pool, sender)
        print(receiver.recv().unwrap(), receiver.recv().unwrap()).unwrap()
        drop(receiver)
    Ok(())
"#;
    runs(poll, "1 2\n");

    for wait in [
        "drop(done.next())",
        "drop(done.submit(pool, def once () -> i64: 3).unwrap())",
    ] {
        let source = poll.replace("drop(done.next_now())", wait);
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains("this call to `start` can wait for the result")
                && error.contains("`receiver` still holds `Receiver[i64]`"),
            "{wait}\n{error}"
        );
    }

    // A wait on another result type, or a wait before the first
    // submission, cannot keep this job from sending.
    runs(
        &poll
            .replace("    job =", "    drop(done.next())\n    job =")
            .replace(
                "    drop(done.next_now())",
                "    mut other = Completions[bool](1).unwrap()\n    drop(other.next())",
            ),
        "1 2\n",
    );
}

#[test]
fn collector_submissions_follow_branches_and_loop_backedges() {
    let source = r#"from std.sync import Completions

def enqueue(pool: &ThreadPoolExecutor, done: &mut Completions[i64], sender: Sender[i64]) -> ():
    job = def once [sender]() -> i64:
        sender.send(2).unwrap()
        10
    drop(done.submit(pool, job).unwrap())

def start(pool: &ThreadPoolExecutor, sender: Sender[i64], choose: bool) -> ():
    mut done = Completions[i64](1).unwrap()
    if choose:
        enqueue(pool, &mut done, sender)
    else:
        enqueue(pool, &mut done, sender)

def main() -> Result[(), AllocError | PoolError]:
    sender, receiver = channel[i64](1)?
    sender.send(1).unwrap()
    with ThreadPoolExecutor(1, 1)? as pool:
        start(pool, sender, True)
        drop(receiver.recv().unwrap())
        drop(receiver.recv().unwrap())
        drop(receiver)
    Ok(())
"#;
    runs(source, "");
    let repeated = source.replace(
        "if choose:\n        enqueue(pool, &mut done, sender)\n    else:\n        enqueue(pool, &mut done, sender)",
        "for index in range(2):\n        enqueue(pool, &mut done, sender.share())",
    );
    let error = support::check_source(&repeated).unwrap_err().to_string();
    assert!(
        error.contains("this call to `start` can wait for the result"),
        "{error}"
    );
}

#[test]
fn completions_bound_in_flight_jobs_and_return_rejected_jobs_intact() {
    runs(
        r#"from std.sync import Completions

type Outcome = Result[i64, OverflowError[i64]]
type E = AllocError | IoError | PoolError | SubmitError[()] | FutureError | OverflowError[i64]

def square(value: i64) -> Outcome:
    Ok(value * value)

def run(count: i64, workers: Positive[i64], queue: Positive[i64], capacity: Positive[i64]) -> Result[i64, E]:
    mut done = Completions[Outcome](capacity)?
    mut total = 0
    with ThreadPoolExecutor(workers, queue)? as pool:
        for value in range(1, count + 1):
            match done.submit(pool, def once [value]() -> Outcome: square(value)).drop_job()?:
                case Some(outcome):
                    total += outcome??
                case Nothing:
                    pass
        while True:
            match done.next():
                case Some(outcome):
                    total += outcome??
                case Nothing:
                    break
    Ok(total)

def gated(started: Sender[()], gate: Receiver[()]) -> Outcome:
    drop(started.send(()))
    drop(gate.recv())
    Ok(1)

def main() -> Result[(), E | SendError[()] | RecvError]:
    print(run(50, 1, 1, 1)?)?
    print(run(40, 3, 1, 2)?)?
    print(run(30, 2, 2, 5)?)?
    # Rejected job comes back intact; the finished result stays queued.
    mut done = Completions[Outcome](1)?
    pool = ThreadPoolExecutor(1, 1)?
    drop(done.submit(&pool, def once () -> Outcome: Ok(9)).drop_job()?)
    pool.shutdown()
    match done.submit(&pool, def once () -> Outcome: Ok(4)):
        case Err(SubmitError.Shutdown(job)):
            print(job()?)?
        case _ as other:
            drop(other.drop_job())
    print(done.len())?
    match done.next():
        case Some(outcome):
            print(outcome??)?
        case Nothing:
            print("missing")?
    print(done.next().is_none())?
    # Queued jobs cancel; the running one finishes.
    mut held = Completions[Outcome](3)?
    gate_tx, gate_rx = channel[()](1)?
    started_tx, started_rx = channel[()](1)?
    with ThreadPoolExecutor(1, 2)? as busy, started_rx as started_inbox:
        drop(held.submit(busy, def once [started_tx, gate_rx]() -> Outcome: gated(started_tx, gate_rx)).drop_job()?)
        drop(held.submit(busy, def once () -> Outcome: Ok(2)).drop_job()?)
        drop(held.submit(busy, def once () -> Outcome: Ok(3)).drop_job()?)
        # The worker holds the gated job, so exactly the other two are queued.
        started_inbox.recv()?
        print(held.cancel_queued())?
        gate_tx.send(())?
        mut cancelled = 0
        while True:
            match held.next():
                case Some(Err(FutureError.Cancelled)):
                    cancelled += 1
                case Some(Ok(outcome)):
                    print(outcome?)?
                case Nothing:
                    break
        print(cancelled)?
    Ok(())
"#,
        "42925\n22140\n9455\n4\n1\n9\nTrue\n2\n1\n2\n",
    );
}

#[test]
fn completions_wait_with_deadlines_and_wake_messages() {
    runs(
        r#"from std.sync import Completions, WaitError
from std.time import deadline_after, milliseconds, seconds, monotonic_now

type Outcome = Result[i64, OverflowError[i64]]

def slow(value: i64, gate: Receiver[()]) -> Outcome:
    drop(gate.recv())
    Ok(value)

def started(signal: Sender[()]) -> Outcome:
    drop(signal.send(()))
    Ok(2)

def main() -> Result[(), AllocError | IoError | PoolError | SubmitError[()] | FutureError | OverflowError[i64] | WaitError | SendError[()] | SendError[str] | RangeError | RecvError]:
    mut done = Completions[Outcome](3)?
    stop = CancellationToken()?
    # An empty collector has nothing to wait for.
    soon = deadline_after(&monotonic_now(), &seconds(5u32))?
    print(done.next_before(&soon, &stop)?.is_none())?
    wake_tx, wake_rx = channel[str](1)?
    gate_tx, gate_rx = channel[()](4)?
    with ThreadPoolExecutor(1, 2)? as pool:
        done.submit(pool, def once [gate_rx]() -> Outcome: slow(7, gate_rx)).drop_job()?
        # Nothing finished: a short deadline times out.
        deadline = deadline_after(&monotonic_now(), &milliseconds(30u32))?
        match done.next_before(&deadline, &stop):
            case Err(WaitError.TimedOut):
                print("timed out")?
            case _ as other:
                drop(other)
        wake_tx.send("wake")?
        later = deadline_after(&monotonic_now(), &seconds(5u32))?
        match done.next_or_recv_before(&wake_rx, &later, &stop):
            case Ok(Selected.Second(message)):
                print(message)?
            case _ as other:
                drop(other)
        gate_tx.send(())?
        match done.next_or_recv_before(&wake_rx, &later, &stop):
            case Ok(Selected.First(outcome)):
                print(outcome??)?
            case _ as other:
                drop(other)
        print(done.is_empty())?
    # A waiting message wins over a finished job.
    mut ready = Completions[Outcome](2)?
    signal_tx, signal_rx = channel[()](1)?
    with ThreadPoolExecutor(1, 2)? as pool, signal_rx as signal_inbox:
        ready.submit(pool, def once () -> Outcome: Ok(1)).drop_job()?
        ready.submit(pool, def once [signal_tx]() -> Outcome: started(signal_tx)).drop_job()?
        # One worker runs jobs in order, so the first job has finished.
        signal_inbox.recv()?
        wake_tx.send("stop")?
        later = deadline_after(&monotonic_now(), &seconds(5u32))?
        match ready.next_or_recv_before(&wake_rx, &later, &stop):
            case Ok(Selected.Second(message)):
                print(message)?
            case _ as other:
                drop(other)
        match ready.next_or_recv_before(&wake_rx, &later, &stop):
            case Ok(Selected.First(outcome)):
                print(outcome??)?
            case _ as other:
                drop(other)
    Ok(())
"#,
        "True\ntimed out\nwake\n7\nTrue\nstop\n1\n",
    );
}

#[test]
fn completions_make_room_before_preparation_without_leaking_slots() {
    runs(
        r#"from std.sync import Completions

type Outcome = Result[i64, OverflowError[i64]]
type E = AllocError | IoError | PoolError | SubmitError[()] | FutureError | OverflowError[i64] | ParseError

def prepare(text: &str) -> Result[i64, ParseError]:
    i64.parse(*text)

def main() -> Result[(), E]:
    inputs = ["1", "x", "2", "y", "3", "4"]?
    mut done = Completions[Outcome](2)?
    mut total = 0
    mut failed = 0
    with ThreadPoolExecutor(1, 1)? as pool:
        for text in &inputs:
            # Make room before preparing, so a failed preparation holds no slot.
            if done.is_full():
                match done.next():
                    case Some(outcome):
                        total += outcome??
                    case Nothing:
                        pass
            match prepare(text):
                case Ok(value):
                    job = def once [value]() -> Outcome:
                        Ok(value * 10)
                    match done.submit(pool, job).drop_job()?:
                        case Some(_):
                            return Ok(())
                        case Nothing:
                            pass
                case Err(_):
                    failed += 1
        while True:
            match done.next():
                case Some(outcome):
                    total += outcome??
                case Nothing:
                    break
        print(done.next_now().is_none())?
    print(total)?
    print(failed)?
    Ok(())
"#,
        "True\n100\n2\n",
    );
}

#[test]
fn completions_wait_across_pools_and_preserve_slots_on_cancellation() {
    runs(
        r#"from std.sync import Completions, WaitError
from std.time import deadline_after, monotonic_now, seconds

def main() -> Result[(), AllocError | IoError | PoolError | SubmitError[()] | FutureError | RangeError | WaitError | SendError[()]]:
    mut done = Completions[i64](2)?
    gate, inbox = channel[()](1)?
    stop = CancellationToken()?
    soon = deadline_after(&monotonic_now(), &seconds(5u32))?
    with ThreadPoolExecutor(1, 1)? as a, ThreadPoolExecutor(1, 1)? as b:
        first = def once [inbox]() -> i64:
            drop(inbox.recv())
            1
        drop(done.submit(a, first).drop_job()?)
        stop.cancel()
        match done.next_before(&soon, &stop):
            case Err(WaitError.Cancelled):
                print(done.len())?
            case _ as unexpected:
                drop(unexpected)
        drop(done.submit(b, def once () -> i64: 2).drop_job()?)
        # A full submission must make progress on the other pool.
        print(done.submit(b, def once () -> i64: 3).drop_job()?.unwrap()?)?
        print(done.next().unwrap()?)?
        gate.send(())?
        last = done.next().unwrap()?
        print(last, done.is_empty())?
    Ok(())
"#,
        "1\n2\n3\n1 True\n",
    );
}

#[test]
fn completions_native_wait_is_private() {
    let error = support::check_error("__wait_for_any[i64](42, 0u64)");
    assert!(
        error.contains("reserved for the standard library"),
        "{error}"
    );
}
