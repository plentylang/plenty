//! Public allocator selection through the regular compiler.
use super::test_std_alloc::assert_stdout;

#[test]
fn nested_calls_restore_the_default_and_owners_keep_their_storage() {
    assert_stdout(
        r#"import std.alloc as alloc

def build() -> Result[list[i64], AllocError]:
    [1, 2, 3]

def attempt() -> Result[(), AllocError]:
    with use(alloc.budget(&alloc.system(), 0)?):
        drop(build()?)
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    small = alloc.budget(&alloc.system(), 4096)?
    mut rows = with use(&small):
        build()?
    drop(small)
    print(attempt().is_err(), build().is_ok())?
    restricted = alloc.budget(&alloc.system(), 0)?
    callback = build
    with use(&restricted):
        print(callback().is_err(), current().box(1).is_err())?
        with system():
            print(callback().is_ok(), rows.reserve(4096).is_err())?
        print(build().is_err())?
    print(callback().is_ok(), rows)?
    Ok(())"#,
        "True True\nTrue True\nTrue True\nTrue\nTrue [1, 2, 3]\n",
    );
}

#[test]
fn workers_select_independently_and_growth_follows_the_original_choice() {
    let source = include_str!("../experiments/scoped-allocators/cases/workers.arena");
    let names = r#"["A walk in the garden", "A day by the river"]"#;
    let expected = |first: bool, second: bool| {
        let flags = |ok| {
            if ok {
                "True True True"
            } else {
                "False False False"
            }
        };
        format!(
            "first {}\nsecond {}\n{names} {names} True\n",
            flags(first),
            flags(second)
        )
    };
    assert_stdout(source, &expected(false, true));
    let swapped = source
        .replace("use(&small)", "SWAP")
        .replace("use(&large)", "use(&small)")
        .replace("SWAP", "use(&large)");
    assert_stdout(&swapped, &expected(true, false));
}

#[test]
fn selection_checks_its_operand_even_without_an_allocation() {
    for (expression, reason) in [
        ("use(1)", "std.alloc.Allocator"),
        ("use()", "one allocator"),
        ("system(1)", "no arguments"),
        ("use(current(1))", "no arguments"),
        ("system() as value", "no as binding"),
    ] {
        let source = format!("def main() -> ():\n    with {expression}:\n        pass\n");
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(error.contains(reason), "{source}: {error}");
    }
}

#[test]
fn experimental_names_are_unavailable_even_inside_selection() {
    for call in ["bump(64)", "trace(1, 0)"] {
        let source = format!("def main() -> ():\n    with system():\n        drop({call})\n");
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(error.contains("unknown function"), "{source}: {error}");
    }
}

#[test]
fn selected_storage_keeps_concrete_task_channel_and_callback_types() {
    assert_stdout(
        r#"import std.alloc as alloc

def identity(n: i64) -> i64:
    n

def main() -> ():
    with use(alloc.budget(&alloc.system(), 65536).unwrap()):
        with ThreadPoolExecutor(1, 1).unwrap() as pool:
            jobs = [pool.submit(identity, 42).unwrap()].unwrap()
            for job in jobs:
                print(job.result().unwrap()).unwrap()
        callbacks = [BoxedCallable(identity).unwrap()].unwrap()
        print(callbacks[0](7)).unwrap()
        sender, receiver = channel[i64](1).unwrap()
        senders = [sender].unwrap()
        drop(senders)
        drop(receiver)
    with use(alloc.budget(&alloc.system(), 0).unwrap()):
        tx, rx = channel[i64](1).unwrap()
        print([tx].is_err(), Box(rx).is_err()).unwrap()"#,
        "42\n7\nTrue True\n",
    );
}

#[test]
fn selected_storage_does_not_hide_a_receiver_from_wait_checks() {
    let source = r#"def produce(sender: Sender[i64]) -> ():
    for n in range(10):
        drop(sender.send(n))

def main() -> ():
    with use(current()):
        sender, receiver = channel[i64](1).unwrap()
        receivers = [receiver].unwrap()
        with ThreadPoolExecutor(1, 1).unwrap() as pool:
            future = pool.submit(produce, sender).unwrap()
            drop(future.result())
            drop(receivers)"#;
    let error = plenty::check_source(source).unwrap_err().to_string();
    assert!(error.contains("this result() waits for a job"), "{error}");
    assert!(error.contains("receivers"), "{error}");
}

#[test]
fn promotion_survives_workspace_reuse_and_helpers_keep_their_names() {
    assert_stdout(
        r#"def promote_result(x: i64) -> i64:
    x

def rebuild_result(x: i64) -> i64:
    x

def main() -> Result[(), IoError | AllocError]:
    with scratch_space(4096)?:
        kept = with scratch()?:
            promote([("first " + "long batch")?]?)?
        count = with scratch()?:
            values = [("other " + "long batch")?]?
            len(values)
        print(kept, promote_result(rebuild_result(count)))?
    Ok(())"#,
        "[\"first long batch\"] 1\n",
    );
}

#[test]
fn scratch_runs_observable_cleanup_before_each_exit() {
    let (steps, _) = include_str!("../experiments/scoped-allocators/cases/scratch_exits.arena")
        .split_once("def main()")
        .unwrap();
    assert_stdout(
        &format!(
            r#"{steps}def main() -> ():
    print(step(False, False).unwrap()).unwrap()
    print(step(True, False).unwrap()).unwrap()
    print(step(False, True).is_err()).unwrap()"#
        ),
        "local 3\n3\nlocal 3\n3\nlocal 3\nTrue\n",
    );
}

#[test]
fn scratch_checks_transitive_effects_and_outer_writes() {
    for (body, reason) in [
        ("send_work()", "scratch cannot isolate"),
        ("outer = 2", "scratch cannot modify"),
    ] {
        let source = format!(
            r#"def send_work() -> ():
    drop(channel[i64](1))

def main() -> Result[(), AllocError]:
    mut outer = 1
    with scratch(4096)?:
        {body}
    Ok(())"#
        );
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(error.contains(reason), "{source}: {error}");
    }
}

#[test]
fn block_import_does_not_hide_selection_in_another_function() {
    assert_stdout(
        r#"def other() -> ():
    from std.alloc import system
    drop(system())

def main() -> ():
    with system():
        other()"#,
        "",
    );
}

#[test]
fn entry_types_do_not_shadow_locals_in_allocator_dependencies() {
    for declaration in [
        "class scratch:\n    count: i64",
        "enum scratch:\n    A",
        "type scratch = i64",
    ] {
        let source =
            format!("{declaration}\n\ndef main() -> ():\n    with system():\n        pass");
        plenty::check_source(&source).unwrap();
    }
}

#[test]
fn a_block_import_alone_does_not_enable_selection_restrictions() {
    plenty::check_source(
        r#"@newtype
class Count:
    n: i64

def main() -> ():
    from std.alloc import system
    drop(system())"#,
    )
    .unwrap();
}

#[test]
fn scratch_checks_only_exit_hooks_that_run_inside_the_region() {
    let program = |body: &str| {
        format!(
            r#"class Guard:
    value: i64

    def __enter__(self: &mut Guard) -> ():
        pass

    def __exit__(self: &mut Guard) -> ():
        drop(channel[i64](1))

def main() -> Result[(), AllocError]:
    {body}
"#
        )
    };
    for exit in [
        "pass\n    Ok(())",
        "return Ok(())",
        "drop([1]?)\n    Ok(())",
    ] {
        let source = program(&format!(
            "with scratch(4096)?:\n        with Guard(1):\n            {exit}"
        ));
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains("scratch cannot isolate") && error.contains("Guard.__exit__"),
            "{source}: {error}"
        );
    }
    let source = program("with Guard(1):\n        with scratch(4096)?:\n            return Ok(())");
    plenty::check_source(&source).unwrap();
}
