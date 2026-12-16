//! `std.env` and `std.process`: environment reads and owned children, run
//! against real local programs (`sh`, `cat`, `printf`, `sleep`).

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Stdio};

const PRELUDE: &str = r#"import std.bytes
import std.time
import std.env
import std.io
import std.path
import std.process
from std.bytes import Bytes
from std.io import StreamError
from std.process import Child, Command, ExitStatus, Output, Stdio
from std.time import Instant

def text(bytes: &Bytes) -> Result[str, AllocError | IoError | std.bytes.BytesError]:
    Ok(bytes.to_text()?)

# A command with the three streams piped.
def piped(program: &str, arguments: &list[str]) -> Result[Command, AllocError | IoError]:
    mut built = std.process.command(program)?
    for argument in arguments:
        built.arg(argument)?
    built.stdin(Stdio.Piped)
    built.stdout(Stdio.Piped)
    built.stderr(Stdio.Piped)
    Ok(built)

def sh(script: &str) -> Result[Command, AllocError | IoError]:
    mut built = std.process.shell(script)?
    built.stdin(Stdio.Piped)
    built.stdout(Stdio.Piped)
    built.stderr(Stdio.Piped)
    Ok(built)

def collected(built: &Command) -> Result[Output, AllocError | IoError | std.io.StreamError]:
    mut child = built.spawn()?
    Ok(child.output(1000000)?)

def bad[T, E](result: &Result[T, E]) -> bool:
    match result:
        case Ok(_):
            False
        case Err(_):
            True

def absent[T](option: &Option[T]) -> bool:
    match option:
        case Some(_):
            False
        case Nothing:
            True

# Text holding a NUL, which no argument, variable or path can carry.
def nul() -> Result[str, AllocError | IoError]:
    Ok(decode_utf8([110u8, 0u8, 108u8]?)?)

def out_text(built: &Command) -> Result[str, AllocError | IoError | std.io.StreamError | std.bytes.BytesError]:
    output = collected(built)?
    text(&output.stdout)

def out_list(built: &Command) -> Result[list[u8], AllocError | IoError | std.io.StreamError | std.bytes.BytesError]:
    output = collected(built)?
    Ok(output.stdout.to_list()?)

def elapsed(start: &Instant) -> u64:
    std.time.monotonic_now().saturating_duration_since(start).as_nanoseconds()

def show(status: &ExitStatus) -> Result[(), AllocError | IoError]:
    print(status.success(), status.code(), status.signal())?
    Ok(())
"#;

fn program(body: &str) -> String {
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    format!(
        "{PRELUDE}\ndef main() -> Result[(), AllocError | IoError | std.process.WaitError | std.bytes.BytesError | std.io.StreamError | OverflowError[i64]]:\n{body}    Ok(())\n"
    )
}

/// Runs the program with a known environment; stdout and stderr are captured.
fn run(source: &str) -> String {
    run_with_optimization(source, false)
}

fn run_with_optimization(source: &str, optimize: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    let options = plenty::CompileOptions {
        optimize,
        test_hooks: true,
        ..Default::default()
    };
    plenty::compile_file_to_executable_with_options(&path, &executable, None, &options)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let output = Command::new(executable)
        .current_dir(dir.path())
        .env("PLENTY_TEST_PLAIN", "plain value")
        .env("PLENTY_TEST_EMPTY", "")
        .env("PLENTY_TEST_RAW", OsStr::from_bytes(b"raw\xff"))
        .env_remove("PLENTY_TEST_ABSENT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{source}\n{stderr}");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end_matches('\n')
        .to_owned()
}

fn native(body: &str, expected: &str) {
    assert_eq!(run(&program(body)), expected.trim_matches('\n'), "{body}");
}

fn private_helper<'a>(source: &'a str, name: &str) -> &'a str {
    let marker = format!("def {name}");
    let start = source.find(&marker).unwrap();
    source[start..].split("\n\n").next().unwrap()
}

#[cfg(feature = "runtime-checks")]
#[test]
fn terminated_reserves_only_new_bytes_and_preserves_failed_mutations() {
    let library = include_str!("../stdlib/std/process.plenty");
    let helpers = ["allocated", "extent", "has_nul", "terminated"]
        .map(|name| private_helper(library, name))
        .join("\n\n");
    let source = format!(
        r#"import std.test

{helpers}

def fresh(capacity: i64, used: i64) -> Result[list[u8], AllocError]:
    mut target = list[u8].with_capacity(capacity)?
    for index in range(used):
        target.append(65u8)?
    Ok(target)

def main() -> Result[(), AllocError | IoError | std.test.TestError]:
    mut first = fresh(16, 13)?
    mut second = fresh(16, 15)?
    mut repeated = fresh(32, 24)?
    mut failed = fresh(16, 13)?
    pair = [120u8, 121u8]?
    four = [1u8, 2u8, 3u8, 4u8]?
    empty = list[u8].new()?
    std.test.fail_allocations_after(0u32)?
    a = terminated(&mut first, &pair)
    b = terminated(&mut second, &empty)
    c = terminated(&mut repeated, &pair)
    d = terminated(&mut repeated, &four)
    e = terminated(&mut failed, &four)
    std.test.restore_allocations()?
    std.test.check(a.is_ok() and b.is_ok() and c.is_ok() and d.is_ok(), "existing capacity is enough")?
    std.test.equal(&len(first), &16)?
    std.test.equal(&first[13], &120u8)?
    std.test.equal(&first[14], &121u8)?
    std.test.equal(&first[15], &0u8)?
    std.test.equal(&len(second), &16)?
    std.test.equal(&second[15], &0u8)?
    std.test.equal(&len(repeated), &32)?
    std.test.equal(&repeated[26], &0u8)?
    std.test.equal(&repeated[31], &0u8)?
    allocation_failed = match e:
        case Err(IoError.Data(DataError.Allocation(AllocError.OutOfMemory))):
            True
        case _:
            False
    std.test.check(allocation_failed, "a required allocation fails")?
    std.test.equal(&len(failed), &13)?
    std.test.equal(&failed[12], &65u8)?
    print("ok")?
    Ok(())
"#
    );
    for optimize in [false, true] {
        assert_eq!(run_with_optimization(&source, optimize), "ok");
    }
}

#[test]
fn process_extent_helpers_preserve_typed_representation_errors() {
    let library = include_str!("../stdlib/std/process.plenty");
    let chunk = library
        .lines()
        .find(|line| line.starts_with("const chunk:"))
        .unwrap();
    let source = format!(
        r#"from std.io import StreamError
{chunk}
{extent}

{drain_extent}

def main() -> Result[(), AllocError | IoError]:
    print(extent(i64.MAX, 0).unwrap() == i64.MAX)?
    size_error = match extent(i64.MAX, 1):
        case Err(IoError.Data(DataError.Allocation(AllocError.CapacityOverflow))):
            True
        case _:
            False
    print(size_error)?
    print(drain_extent(0, 0).unwrap() == 1)?
    print(drain_extent(9223372036854767615, i64.MAX).unwrap() == i64.MAX)?
    probe_error = match drain_extent(9223372036854767616, i64.MAX):
        case Err(StreamError.Allocation(AllocError.CapacityOverflow)):
            True
        case _:
            False
    print(probe_error)?
    full_error = match drain_extent(i64.MAX, i64.MAX):
        case Err(StreamError.Allocation(AllocError.CapacityOverflow)):
            True
        case _:
            False
    print(full_error)?
    print(drain_extent(2, 1).is_err(), drain_extent(-1, 1).is_err())?
    Ok(())
"#,
        extent = private_helper(library, "extent"),
        drain_extent = private_helper(library, "drain_extent"),
    );
    for optimize in [false, true] {
        assert_eq!(
            run_with_optimization(&source, optimize),
            "True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue True"
        );
    }
}

#[test]
fn env_reads_text_bytes_and_absence() {
    native(
        r#"
print(std.env.get("PLENTY_TEST_PLAIN")?)?
print(std.env.get("PLENTY_TEST_EMPTY")?)?
print(std.env.get("PLENTY_TEST_ABSENT")?)?
print(str.repr(std.env.get("PLENTY_TEST_RAW"))?)?
name = encode_utf8("=PLENTY_TEST_RAW=")?
print(std.env.get_bytes(&name[1:-1])?)?
"#,
        r#"
Option[str].Some("plain value")
Option[str].Some("")
Option[str].Nothing
Result[Option[str], IoError].Err(IoError.Data(DataError.InvalidUtf8))
Option[list[u8]].Some([114, 97, 119, 255])
"#,
    );
}

#[test]
fn byte_view_inputs_preserve_temporary_list_context() {
    native(
        r#"
print(std.env.valid_name(&[].unwrap()), std.env.valid_name([65].unwrap()))?
print(std.env.valid_name(list()?), std.env.valid_name(&list().unwrap()))?
print(std.env.valid_name(&([65] if True else [0])?))?
print(std.env.valid_name([]? if False else [65]?))?
"#,
        "False True\nFalse False\nTrue\nTrue\n",
    );
}

#[test]
fn shared_views_infer_generic_list_results_without_forcing_other_owners() {
    let source = r#"import std.env
import std.bytes

def empty[T]() -> Result[list[T], AllocError]:
    list[T].new()

def identity[T](x: T) -> T:
    x

def main() -> Result[(), AllocError | IoError]:
    print(std.env.valid_name(&empty()?), std.env.valid_name(empty().unwrap()))?
    print(std.env.valid_name(identity([65]?)), std.env.valid_name(identity(x=[66].unwrap())))?
    print(std.env.valid_name(identity(std.bytes.from_list(b"A")?)))?
    Ok(())
"#;
    assert_eq!(run(source), "False False\nTrue True\nTrue");
}

#[test]
fn env_rejects_names_no_variable_can_have() {
    native(
        r#"
print(str.repr(std.env.get(""))?)?
print(str.repr(std.env.get("A=B"))?)?
print(str.repr(std.env.get(&nul()?))?)?
"#,
        r#"
Result[Option[str], IoError].Err(IoError.InvalidInput)
Result[Option[str], IoError].Err(IoError.InvalidInput)
Result[Option[str], IoError].Err(IoError.InvalidInput)
"#,
    );
}

#[test]
fn env_vars_snapshot_holds_every_variable_once() {
    native(
        r#"
plain = encode_utf8("PLENTY_TEST_PLAIN")?
raw = encode_utf8("PLENTY_TEST_RAW")?
mut seen = 0
for variable in &std.env.vars()?:
    if variable.name == plain:
        print(&variable.value)?
        seen += 1
    if variable.name == raw:
        print(&variable.value)?
        seen += 1
print(seen)?
"#,
        r#"
[112, 108, 97, 105, 110, 32, 118, 97, 108, 117, 101]
[114, 97, 119, 255]
2
"#,
    );
}

/// Isolate the snapshot from the test runner's environment so allocation
/// budgets and native ordering have deterministic, bounded coverage.
fn snapshot_program(program: &str, entries: &[(&[u8], &[u8])]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("snapshot.plenty");
    let executable = dir.path().join("snapshot");
    std::fs::write(&source, program).unwrap();
    plenty::compile_file_to_executable(&source, &executable, None).unwrap();
    let mut command = Command::new(executable);
    command.env_clear();
    for (name, value) in entries {
        command.env(OsStr::from_bytes(name), OsStr::from_bytes(value));
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "snapshot exited {}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn env_snapshot_preserves_empty_values_native_bytes_and_order() {
    let body = r#"
snapshot = std.env.vars()?
print(len(snapshot))?
for variable in &snapshot:
    print(&variable.name, &variable.value)?
"#;
    assert_eq!(snapshot_program(&program(body), &[]), "0");
    // Command stores environment entries in key order; include a non-UTF-8
    // name as well as a value, and an '=' belonging to the value.
    assert_eq!(
        snapshot_program(
            &program(body),
            &[(b"Z", b"x=y"), (b"A", b""), (b"\xff", b"\xfe")]
        ),
        "3\n[65] []\n[90] [120, 61, 121]\n[255] [254]"
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn env_snapshot_allocation_failures_are_fallible_and_release_partial_results() {
    let mut body = String::new();
    let mut probes = String::new();
    for budget in 0..64 {
        body.push_str(&format!("probe_{budget}()?\n"));
        // Separate functions keep the sweep below the per-function local-slot
        // limit and drop each snapshot before starting the next attempt.
        probes.push_str(&format!(
            r#"
def probe_{budget}() -> Result[(), AllocError | IoError]:
    print("__test_fail_allocations_after_{budget}__").unwrap()
    result = std.env.vars()
    print("__test_restore_allocations__").unwrap()
    match result:
        case Err(IoError.Data(DataError.Allocation(AllocError.OutOfMemory))):
            print("oom")?
        case Err(other):
            print(other)?
        case Ok(snapshot):
            print(len(snapshot))?
            for variable in &snapshot:
                print(&variable.name, &variable.value)?
    Ok(())
"#
        ));
    }
    let source = format!("{}\n{probes}", program(&body));
    let output = snapshot_program(&source, &[(b"A", b""), (b"Z", b"x=y"), (b"\xff", b"\xfe")]);
    let mut lines = output.lines();
    let mut failures = 0;
    let mut successes = 0;
    for budget in 0..64 {
        match lines.next() {
            Some("oom") => {
                assert_eq!(successes, 0, "allocation failure after success at {budget}");
                failures += 1;
            }
            Some("3") => {
                assert_eq!(lines.next(), Some("[65] []"));
                assert_eq!(lines.next(), Some("[90] [120, 61, 121]"));
                assert_eq!(lines.next(), Some("[255] [254]"));
                successes += 1;
            }
            other => panic!("unexpected result at allocation budget {budget}: {other:?}"),
        }
    }
    assert!(failures > 1, "must exercise partially built snapshots");
    assert!(successes > 0, "sweep must cover every allocation");
    assert_eq!(lines.next(), None);
    // runtime-checks verifies at process exit that every failed attempt and
    // every successful snapshot released all its allocations.
}

#[test]
fn current_dir_reads_and_changes_the_working_directory() {
    native(
        r#"
before = std.env.current_dir()?
print(before.is_absolute())?
root = std.path.from_text("/")?
std.env.set_current_dir(&root)?
print(std.env.current_dir()?.to_text()?)?
missing = std.path.from_text("/plenty-no-such-directory")?
print(str.repr(std.env.set_current_dir(&missing))?)?
# A child started afterwards inherits the change.
mut built = piped("pwd", &list[str].new()?)?
print(out_text(&built)?)?
"#,
        r#"
True
/
Result[(), IoError].Err(IoError.System(2))
/

"#,
    );
}

#[test]
fn arguments_reach_the_child_without_shell_parsing() {
    native(
        r#"
mut built = piped("printf", &["%s|"]?)?
built.arg("a; echo b")?
built.arg("$HOME `id` $(id)")?
built.arg("x | y && z > /dev/null")?
built.arg("*  two  spaces")?
built.arg("'quoted' \"double\" \\")?
built.arg("")?
built.arg("line\nbreak")?
output = collected(&built)?
print(text(&output.stdout)?)?
show(&output.status)?
"#,
        "a; echo b|$HOME `id` $(id)|x | y && z > /dev/null|*  two  spaces|'quoted' \"double\" \\||line\nbreak|\nTrue Option[i32].Some(0) Option[i32].Nothing",
    );
}

#[test]
fn shell_is_the_explicit_way_to_parse_a_script() {
    native(
        r#"
output = collected(&sh("echo one; echo two | tr a-z A-Z; echo three >&2")?)?
print(text(&output.stdout)?)?
print(text(&output.stderr)?)?
"#,
        "one\nTWO\n\nthree\n",
    );
}

#[test]
fn arguments_and_variables_need_not_be_utf8() {
    native(
        r#"
mut built = piped("printf", &["%s"]?)?
built.arg_bytes(&[255u8, 254u8, 32u8, 195u8]?)?
print(out_list(&built)?)?
mut env = piped("printenv", &["PLENTY_TEST_CHILD"]?)?
env.env_bytes(&encode_utf8("PLENTY_TEST_CHILD")?, &[128u8, 61u8, 129u8]?)?
print(out_list(&env)?)?
# The parent's own non-UTF-8 variable is inherited unchanged.
mut inherited = piped("printenv", &["PLENTY_TEST_RAW"]?)?
print(out_list(&inherited)?)?
"#,
        r#"
[255, 254, 32, 195]
[128, 61, 129, 10]
[114, 97, 119, 255, 10]
"#,
    );
}

#[test]
fn rejected_pieces_leave_the_command_unchanged() {
    native(
        r#"
print(bad(&std.process.command("")))?
print(bad(&std.process.command(&nul()?)))?
mut built = piped("printf", &["%s|"]?)?
print(str.repr(built.arg(&nul()?))?)?
print(str.repr(built.env("", "value"))?)?
print(str.repr(built.env("A=B", "value"))?)?
print(str.repr(built.env("NAME", &nul()?))?)?
print(str.repr(built.env_remove("A=B"))?)?
print(str.repr(built.current_dir(&std.path.from_bytes([47u8, 0u8]?)))?)?
print(str.repr(built.current_dir(&std.path.from_bytes(list[u8].new()?)))?)?
built.arg("kept")?
print(out_text(&built)?)?
"#,
        r#"
True
True
Result[(), IoError].Err(IoError.InvalidInput)
Result[(), IoError].Err(IoError.InvalidInput)
Result[(), IoError].Err(IoError.InvalidInput)
Result[(), IoError].Err(IoError.InvalidInput)
Result[(), IoError].Err(IoError.InvalidInput)
Result[(), IoError].Err(IoError.InvalidInput)
Result[(), IoError].Err(IoError.InvalidInput)
kept|
"#,
    );
}

#[test]
fn child_environment_and_directory_are_per_command() {
    native(
        r#"
script = "echo \"$PLENTY_TEST_PLAIN|$PLENTY_TEST_NEW|${PLENTY_TEST_EMPTY-unset}\"; pwd"
mut built = sh(script)?
built.env("PLENTY_TEST_NEW", "first")?
built.env("PLENTY_TEST_NEW", "second")?
built.env_remove("PLENTY_TEST_EMPTY")?
built.current_dir(&std.path.from_text("/usr")?)?
built.current_dir(&std.path.from_text("/")?)?
print(out_text(&built)?)?
# The parent is untouched.
print(std.env.get("PLENTY_TEST_NEW")?, std.env.get("PLENTY_TEST_EMPTY")?)?
print(std.env.current_dir()?.to_text()? == "/")?
mut bare = piped("/usr/bin/env", &list[str].new()?)?
bare.env("DROPPED", "by the clear")?
bare.env_clear()
bare.env("ONLY", "this")?
print(out_text(&bare)?)?
"#,
        "plain value|second|unset\n/\n\nOption[str].Nothing Option[str].Some(\"\")\nFalse\nONLY=this\n",
    );
}

#[test]
fn spawn_failure_is_an_error_value() {
    native(
        r#"
mut missing = std.process.command("/plenty-no-such-directory/program")?
print(bad(&missing.spawn()))?
match missing.spawn():
    case Ok(_):
        print("spawned")?
    case Err(error):
        print(error)?
mut unnamed = std.process.command("plenty-no-such-program-on-path")?
match unnamed.spawn():
    case Ok(_):
        print("spawned")?
    case Err(error):
        print(error)?
mut data = std.process.command("/etc/passwd")?
match data.spawn():
    case Ok(_):
        print("spawned")?
    case Err(error):
        print(error)?
mut nowhere = std.process.command("true")?
nowhere.current_dir(&std.path.from_text("/plenty-no-such-directory")?)?
match nowhere.spawn():
    case Ok(_):
        print("spawned")?
    case Err(error):
        print(error)?
# A failed spawn leaves nothing behind and the command still works.
nowhere.current_dir(&std.path.from_text("/")?)?
mut child = nowhere.spawn()?
show(&child.wait()?)?
"#,
        r#"
True
IoError.System(2)
IoError.System(2)
IoError.System(13)
IoError.System(2)
True Option[i32].Some(0) Option[i32].Nothing
"#,
    );
}

#[test]
fn exit_status_reports_a_code_or_a_signal() {
    native(
        r#"
mut failing = std.process.shell("exit 7")?
mut child = failing.spawn()?
show(&child.wait()?)?
# The status is kept: waiting again does not touch the OS.
show(&child.wait()?)?
match child.try_wait()?:
    case Some(status):
        show(&status)?
    case Nothing:
        print("running")?
mut high = std.process.shell("exit 255")?
mut last = high.spawn()?
show(&last.wait()?)?
mut suicide = std.process.shell("kill -11 $$")?
mut crashed = suicide.spawn()?
show(&crashed.wait()?)?
"#,
        r#"
False Option[i32].Some(7) Option[i32].Nothing
False Option[i32].Some(7) Option[i32].Nothing
False Option[i32].Some(7) Option[i32].Nothing
False Option[i32].Some(255) Option[i32].Nothing
False Option[i32].Nothing Option[i32].Some(11)
"#,
    );
}

#[test]
fn a_running_child_can_be_polled_terminated_and_killed() {
    native(
        r#"
mut sleeper = std.process.command("sleep")?
sleeper.arg("60")?
mut child = sleeper.spawn()?
print(child.id() > 1)?
match child.try_wait()?:
    case Some(_):
        print("ended")?
    case Nothing:
        print("running")?
child.terminate()?
show(&child.wait()?)?
# After reaping, a signal is a no-op rather than a hazard for a reused pid.
print(str.repr(child.terminate())?, str.repr(child.kill())?, str.repr(child.signal(1))?)?

mut second = sleeper.spawn()?
print(str.repr(second.signal(0))?, str.repr(second.signal(65))?)?
second.kill()?
show(&second.wait()?)?

# SIGTERM can be ignored; SIGKILL cannot.
mut stubborn = sh("trap '' TERM; echo ready; while :; do sleep 1; done")?
mut third = stubborn.spawn()?
mut out = std.io.from_file(third.take_stdout().unwrap())
mut line = std.bytes.empty()?
match std.io.read_up_to(&mut out, &mut line, 6):
    case Ok(count):
        print(count, text(&line)?)?
    case Err(_):
        print("read failed")?
third.terminate()?
print(absent(&third.wait_timeout(&std.time.milliseconds(200u32), &CancellationToken().unwrap())?))?
third.kill()?
show(&third.wait()?)?
"#,
        r#"
True
running
False Option[i32].Nothing Option[i32].Some(15)
Result[(), IoError].Ok(()) Result[(), IoError].Ok(()) Result[(), IoError].Ok(())
Result[(), IoError].Err(IoError.InvalidInput) Result[(), IoError].Err(IoError.InvalidInput)
False Option[i32].Nothing Option[i32].Some(9)
6 ready

True
False Option[i32].Nothing Option[i32].Some(9)
"#,
    );
}

#[test]
fn wait_timeout_returns_early_or_gives_up() {
    native(
        r#"
mut quick = std.process.shell("sleep 0.05; exit 3")?
mut child = quick.spawn()?
start = std.time.monotonic_now()
match child.wait_timeout(&std.time.seconds(30u32), &CancellationToken().unwrap())?:
    case Some(status):
        show(&status)?
    case Nothing:
        print("timed out")?
print(elapsed(&start) < 10000000000u64)?

mut sleeper = std.process.command("sleep")?
sleeper.arg("60")?
mut slow = sleeper.spawn()?
print(absent(&slow.wait_timeout(&std.time.milliseconds(0u32), &CancellationToken().unwrap())?))?
before = std.time.monotonic_now()
print(absent(&slow.wait_timeout(&std.time.milliseconds(120u32), &CancellationToken().unwrap())?))?
waited = elapsed(&before)
print(waited >= 120000000u64, waited < 10000000000u64)?
slow.kill()?
show(&slow.wait()?)?
"#,
        r#"
False Option[i32].Some(3) Option[i32].Nothing
True
True
True
True True
False Option[i32].Nothing Option[i32].Some(9)
"#,
    );
}

#[test]
fn large_output_on_both_pipes_does_not_deadlock() {
    // The child copies 1 MiB of stdin to stdout and stderr at once: every
    // pipe (64 KiB each) fills many times over unless all three are served.
    native(
        r#"
mut input = std.bytes.with_capacity(0)?
input.resize(1048576, 120u8)?
input.set(0, 60u8)
input.set(1048575, 62u8)
mut child = sh("tee /dev/stderr")?.spawn()?
match child.communicate(&input, 2000000):
    case Ok(output):
        show(&output.status)?
        print(output.stdout.len(), output.stderr.len())?
        print(output.stdout.get(0), output.stdout.get(1048575), output.stderr.get(0), output.stderr.get(1048575))?
        print(output.stdout.find(0u8, 0, 1048576))?
    case Err(_):
        print("failed")?

# Output only, with nothing fed: stderr first, then stdout.
mut noisy = sh("head -c 300000 /dev/zero >&2; head -c 200000 /dev/zero; exit 4")?.spawn()?
match noisy.output(300000):
    case Ok(output):
        show(&output.status)?
        print(output.stdout.len(), output.stderr.len())?
    case Err(_):
        print("failed")?
"#,
        r#"
True Option[i32].Some(0) Option[i32].Nothing
1048576 1048576
60 62 60 62
Option[i64].Nothing
False Option[i32].Some(4) Option[i32].Nothing
200000 300000
"#,
    );
}

#[test]
fn output_beyond_the_limit_is_refused_and_the_child_stays_owned() {
    native(
        r#"
mut exact = sh("printf 12345")?.spawn()?
match exact.output(5):
    case Ok(output):
        print(text(&output.stdout)?)?
    case Err(_):
        print("failed")?
mut over = sh("printf 123456")?.spawn()?
match over.output(5):
    case Ok(_):
        print("accepted")?
    case Err(error):
        print(error)?
show(&over.wait()?)?

# An endless writer: the limit bounds memory, then the caller decides.
mut endless = piped("yes", &list[str].new()?)?.spawn()?
match endless.output(100000):
    case Ok(_):
        print("accepted")?
    case Err(error):
        print(error)?
match endless.try_wait()?:
    case Some(_):
        print("ended")?
    case Nothing:
        print("running")?
endless.kill()?
show(&endless.wait()?)?
"#,
        r#"
12345
std.io.StreamError.OutOfRange
True Option[i32].Some(0) Option[i32].Nothing
std.io.StreamError.OutOfRange
running
False Option[i32].Nothing Option[i32].Some(9)
"#,
    );
}

/// B95: the output limit is `NonNegative[i64]`, so a negative literal is a
/// compile error.
#[test]
fn negative_output_limit_literal_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    std::fs::write(
        &path,
        program("mut child = sh(\"true\")?.spawn()?\ndrop(child.output(-1))\n"),
    )
    .unwrap();
    let error = plenty::check_file(&path, None).unwrap_err().to_string();
    assert!(error.contains("NonNegative"), "{error}");
}

#[test]
fn taken_pipes_are_files_with_partial_reads_and_writes() {
    native(
        r#"
mut child = piped("cat", &list[str].new()?)?.spawn()?
mut stdin = child.take_stdin().unwrap()
mut stdout = child.take_stdout().unwrap()
print(absent(&child.take_stdin()), absent(&child.take_stdout()))?
source = std.bytes.from_text("partial")?
print(std.bytes.write_file(&mut stdin, &source[:4])?)?
mut buffer = std.bytes.with_capacity(0)?
buffer.resize(64, 46u8)?
# A read returns what has arrived, not the 64 bytes asked for.
mut count = buffer.read_file(&mut stdout, 0, 64)?
print(count, text(&buffer.slice(0, count)?)?)?
print(std.bytes.write_file(&mut stdin, &source[4:7])?)?
count = buffer.read_file(&mut stdout, 0, 64)?
print(count, text(&buffer.slice(0, count)?)?)?
# The pipe ends enforce their direction.
print(str.repr(buffer.read_file(&mut stdin, 0, 1))?, str.repr(std.bytes.write_file(&mut stdout, &source[:1]))?)?
# Nothing here holds stdin, so the caller closes it to end the child's input.
stdin.close()?
print(buffer.read_file(&mut stdout, 0, 64)?)?
show(&child.wait()?)?
stdout.close()?
"#,
        r#"
True True
4
4 part
3
3 ial
Result[i64, IoError].Err(IoError.NotReadable) Result[i64, IoError].Err(IoError.NotWritable)
0
True Option[i32].Some(0) Option[i32].Nothing
"#,
    );
}

#[test]
fn pipes_work_through_std_io_streams() {
    native(
        r#"
mut child = piped("tr", &["a-z", "A-Z"]?)?.spawn()?
mut writer = std.io.from_file(child.take_stdin().unwrap())
mut reader = std.io.from_file(child.take_stdout().unwrap())
source = std.bytes.from_text("through streams\n")?
match std.io.write_all(&mut writer, &source):
    case Ok(_):
        pass
    case Err(_):
        print("write failed")?
match writer.close():
    case Ok(_):
        pass
    case Err(_):
        print("close failed")?
mut out = std.bytes.empty()?
match std.io.read_up_to(&mut reader, &mut out, 100):
    case Ok(count):
        print(count, text(&out)?)?
    case Err(_):
        print("read failed")?
show(&child.wait()?)?
"#,
        "16 THROUGH STREAMS\n\nTrue Option[i32].Some(0) Option[i32].Nothing",
    );
}

#[test]
fn writing_to_a_child_that_has_gone_is_an_error_not_a_signal() {
    native(
        r#"
mut child = piped("true", &list[str].new()?)?.spawn()?
print(absent(&child.wait_timeout(&std.time.seconds(30u32), &CancellationToken().unwrap())?))?
mut stdin = child.take_stdin().unwrap()
source = std.bytes.from_text("unread")?
print(str.repr(std.bytes.write_file(&mut stdin, &source))?)?
print(str.repr(stdin.write("text"))?)?
stdin.close()?

# communicate stops feeding and still reports the status.
mut input = std.bytes.with_capacity(0)?
input.resize(1048576, 120u8)?
mut gone = sh("exit 9")?.spawn()?
match gone.communicate(&input, 100):
    case Ok(output):
        show(&output.status)?
        print(output.stdout.len(), output.stderr.len())?
    case Err(_):
        print("failed")?
# A reader that takes only part of the input.
mut partial = sh("head -c 10")?.spawn()?
match partial.communicate(&input, 100):
    case Ok(output):
        show(&output.status)?
        print(text(&output.stdout)?)?
    case Err(_):
        print("failed")?
print("alive")?
"#,
        r#"
False
Result[i64, IoError].Err(IoError.System(32))
Result[i64, IoError].Err(IoError.System(32))
False Option[i32].Some(9) Option[i32].Nothing
0 0
True Option[i32].Some(0) Option[i32].Nothing
xxxxxxxxxx
alive
"#,
    );
}

#[test]
fn stdio_modes_select_null_inherited_or_piped_streams() {
    native(
        r#"
mut quiet = std.process.shell("echo hidden; echo hidden >&2; cat")?
quiet.stdin(Stdio.Null)
quiet.stdout(Stdio.Null)
quiet.stderr(Stdio.Null)
mut child = quiet.spawn()?
print(absent(&child.take_stdin()), absent(&child.take_stdout()), absent(&child.take_stderr()))?
# Nothing is piped, so there is nothing to collect.
match child.output(10):
    case Ok(output):
        show(&output.status)?
        print(output.stdout.len(), output.stderr.len())?
    case Err(_):
        print("failed")?
# Inherit is the default: the child writes to this program's stdout.
mut loud = std.process.shell("echo inherited")?
mut second = loud.spawn()?
show(&second.wait()?)?
# A stream switched back from Piped is not captured.
mut mixed = sh("echo out; echo err >&2")?
mixed.stderr(Stdio.Null)
output = collected(&mixed)?
print(text(&output.stdout)?, output.stderr.len())?
"#,
        r#"
True True True
True Option[i32].Some(0) Option[i32].Nothing
0 0
inherited
True Option[i32].Some(0) Option[i32].Nothing
out
 0
"#,
    );
}

#[test]
fn waited_children_are_reaped() {
    // /proc/PID/task/PID/children lists live and zombie children alike.
    native(
        r#"
census = "cat /proc/$PPID/task/$PPID/children | wc -w"
mut quick = std.process.command("true")?
for round in range(40):
    mut child = quick.spawn()?
    if round & 1 == 0:
        child.wait()?
    else:
        child.wait_timeout(&std.time.seconds(30u32), &CancellationToken().unwrap())?
print(out_text(&sh(census)?)?)?

"#,
        "1\n",
    );
}

// A checked build reports the record of an unreaped child as a leak at exit,
// so this policy is only observable without the allocation accounting.
#[cfg(not(feature = "runtime-checks"))]
#[test]
fn a_dropped_child_is_neither_stopped_nor_reaped() {
    native(
        r#"
census = "cat /proc/$PPID/task/$PPID/children | wc -w"
mut quick = std.process.command("true")?
mut ids = list[i64].new()?
for round in range(3):
    child = quick.spawn()?
    ids.append(child.id())?
std.time.sleep(&std.time.milliseconds(300u32))
print(out_text(&sh(census)?)?)?
print(ids[0] != ids[1], ids[1] != ids[2])?
"#,
        "4\n\nTrue True",
    );
}

#[test]
fn a_command_is_reusable_and_children_are_independent() {
    native(
        r#"
mut built = sh("read line; echo \"got $line\"")?
mut first = built.spawn()?
mut second = built.spawn()?
print(first.id() != second.id())?
# Answer the second child first: neither blocks the other.
late = second.communicate(&std.bytes.from_text("second\n")?, 100)?
early = first.communicate(&std.bytes.from_text("first\n")?, 100)?
print(text(&late.stdout)?, text(&early.stdout)?)?
"#,
        "True\ngot second\n got first\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocation_failure_is_reported_before_anything_is_spawned() {
    // Process exit checks that nothing leaked.
    native(
        r#"
mut built = std.process.command("true")?
name = encode_utf8("an argument long enough to need more storage than the command holds")?
print("__test_fail_allocations_after_0__")?
argument = built.arg_bytes(&name)
variable = built.env_bytes(&name, &name)
started = bad(&built.spawn())
fresh = bad(&std.process.command_bytes(&name))
print("__test_restore_allocations__")?
print(str.repr(argument)?, str.repr(variable)?)?
print(started, fresh)?
mut child = built.spawn()?
show(&child.wait()?)?
"#,
        r#"
Result[(), IoError].Err(IoError.Data(DataError.Allocation(AllocError.OutOfMemory))) Result[(), IoError].Err(IoError.Data(DataError.Allocation(AllocError.OutOfMemory)))
True True
True Option[i32].Some(0) Option[i32].Nothing
"#,
    );
}

/// Issue #128: a child forked by one thread holds a copy of another thread's
/// write descriptor until it execs, so running a just-written program can
/// fail with ETXTBSY. The script is rewritten through the runtime's own file
/// path (`open(..., "w")` keeps the mode the harness gave it) and run while
/// four threads keep spawning, so the retry in spawn is what keeps it passing.
#[test]
fn a_just_written_program_runs_while_other_threads_spawn() {
    let source = format!(
        r##"{PRELUDE}
def churn(rounds: i64) -> Result[i64, AllocError | IoError | OverflowError[i64]]:
    mut ran = 0
    for _ in range(rounds):
        mut child = std.process.command("/bin/true")?.spawn()?
        if child.wait()?.success():
            ran += 1
    Ok(ran)

def rewrite_and_run(rounds: i64) -> Result[i64, AllocError | IoError | OverflowError[i64]]:
    mut ran = 0
    for _ in range(rounds):
        with open("tool", "w")? as stream:
            stream.write("#!/bin/sh\nexit 7\n")?
        started = std.process.command("./tool")?.spawn()
        if bad(&started):
            print(str.repr(started)?)?
        mut child = started?
        match child.wait()?.code():
            case Some(code):
                if code == 7i32:
                    ran += 1
            case Nothing:
                pass
    Ok(ran)

def main() -> Result[(), AllocError | IoError | SpawnError[()] | OverflowError[i64]]:
    with spawn(churn, 400).drop_job()? as a:
        with spawn(churn, 400).drop_job()? as b:
            with spawn(churn, 400).drop_job()? as c:
                with spawn(churn, 400).drop_job()? as d:
                    print(rewrite_and_run(300)?)?
                    print(a.join()? + b.join()? + c.join()? + d.join()?)?
    Ok(())
"##
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, &source).unwrap();
    plenty::compile_file_to_executable(&path, &executable, None)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let tool = dir.path().join("tool");
    std::fs::write(&tool, "").unwrap();
    std::fs::set_permissions(&tool, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    for _ in 0..3 {
        let output = Command::new(&executable)
            .current_dir(dir.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}{stderr}");
        assert_eq!(stdout, "300\n1600\n");
    }
}

#[test]
fn child_wait_cancellation_leaves_the_child_running_and_reapable() {
    native(
        r#"
mut command = std.process.command("sleep")?
command.arg("60")?
mut child = command.spawn()?
cancel = CancellationToken()?
cancel.cancel()
deadline = std.time.deadline_after(&std.time.monotonic_now(), &std.time.seconds(30u32)).unwrap()
match child.wait_before(&deadline, &cancel):
    case Err(std.process.WaitError.Cancelled):
        print("cancelled")?
    case _:
        print("wrong result")?
print(child.try_wait()?.is_none())?
child.kill()?
print(child.wait()?.success())?
"#,
        "cancelled\nTrue\nFalse",
    );
}

#[test]
fn inherited_files_are_selected_per_command_during_concurrent_spawns() {
    let source = format!(
        r#"{PRELUDE}
import std.test

def launch(built: Command) -> ():
    for attempt in range(8):
        mut child = built.spawn().unwrap()
        output = child.output(4096).unwrap()
        if not output.status.success():
            print(output.stderr.to_text().unwrap()).unwrap()
            std.test.check(False, "child descriptor selection failed").unwrap()

def main() -> Result[(), AllocError | IoError]:
    with open("a", "w")? as file:
        file.write("a")?
    with open("b", "w")? as file:
        file.write("b")?
    # Both original files and both command copies are open during every fork.
    # Each exec must see exactly the requested copy, not an original or its peer.
    with open("a", "r")? as a:
        with open("b", "r")? as b:
            mut first = std.process.command("/usr/bin/python3")?
            mut second = std.process.command("/usr/bin/python3")?
            script = "import os,sys\nwanted=int(sys.argv[1])\nassert os.read(wanted,1)==sys.argv[2].encode()\nidentities=[(os.stat(p).st_dev,os.stat(p).st_ino) for p in ['a','b']]\nseen=[]\nfor fd in range(3,256):\n try:\n  st=os.fstat(fd)\n except OSError:\n  continue\n if (st.st_dev,st.st_ino) in identities: seen.append(fd)\nassert seen==[wanted], seen\nos.lseek(wanted,0,0)"
            first.arg("-c")?
            first.arg(script)?
            first_fd = first.inherit_file(&a)?
            first.arg(&str.from(first_fd)?)?
            first.arg("a")?
            first.stdout(Stdio.Piped)
            first.stderr(Stdio.Piped)
            second.arg("-c")?
            second.arg(script)?
            second_fd = second.inherit_file(&b)?
            second.arg(&str.from(second_fd)?)?
            second.arg("b")?
            second.stdout(Stdio.Piped)
            second.stderr_to_stdout()
            second.process_group(std.process.ProcessGroup.NewSession)
            first.stderr_to_stdout()
            first.process_group(std.process.ProcessGroup.NewGroup)
            first.stdin(Stdio.File(open("/dev/null", "r")?))
            second.stdin(Stdio.File(open("/dev/null", "r")?))
            with spawn(launch, first).unwrap() as left:
                with spawn(launch, second).unwrap() as right:
                    left.join()
                    right.join()
    print("ok")?
    Ok(())
"#
    );
    for optimize in [false, true] {
        assert_eq!(run_with_optimization(&source, optimize), "ok");
    }
}

#[test]
fn inherited_files_outlive_source_close_and_validate_limits_and_spawn_failure() {
    native(
        r#"
mut file = open("/dev/null", "r")?
mut built = std.process.command("/usr/bin/python3")?
built.arg("-c")?
built.arg("import os,sys; assert os.read(int(sys.argv[1]),1)==b''")?
for index in range(64):
    drop(built.inherit_file(&file)?)
limit_rejected = match built.inherit_file(&file):
    case Err(IoError.InvalidInput):
        True
    case _:
        False
print(limit_rejected)?
built.clear_inherited_files()
fd = built.inherit_file(&file)?
built.arg(&str.from(fd)?)?
mut missing = std.process.command("/definitely/not/a/program")?
drop(missing.inherit_file(&file)?)
file.close()?
closed_rejected = match built.inherit_file(&file):
    case Err(IoError.Closed):
        True
    case _:
        False
print(closed_rejected)?
print(bad(&missing.spawn()), bad(&missing.spawn()))?
missing.clear_inherited_files()
mut child = built.spawn()?
built.clear_inherited_files()
print(child.wait()?.success())?
# Clearing is idempotent and the released configuration remains reusable.
built.clear_inherited_files()
print(bad(&std.process.command("/definitely/not/a/program")?.spawn()))?
"#,
        "True\nTrue\nTrue True\nTrue\nTrue",
    );
}

#[test]
fn process_groups_and_sessions_are_established_before_exec() {
    native(
        r#"
mut built = piped("/usr/bin/python3", &list[str].new()?)?
built.arg("-c")?
built.arg("import os,sys; print(os.getpgrp()==os.getpid(), os.getsid(0)==os.getpid(), sys.argv[1])")?
built.arg("literal ; '$HOME' | *")?
built.process_group(std.process.ProcessGroup.NewGroup)
print(out_text(&built)?)?
built.process_group(std.process.ProcessGroup.NewSession)
print(out_text(&built)?)?
# Resetting the mode restores inheritance; a reusable command makes fresh leaders.
built.process_group(std.process.ProcessGroup.Inherit)
print(out_text(&built)?)?
built.process_group(std.process.ProcessGroup.NewSession)
print(out_text(&built)?)?
"#,
        "True False literal ; '$HOME' | *\n\nTrue True literal ; '$HOME' | *\n\nFalse False literal ; '$HOME' | *\n\nTrue True literal ; '$HOME' | *",
    );
}

#[test]
fn group_termination_reaches_descendants_and_reaping_disables_signals() {
    // The forked descendant and leader both retain stdout. EOF proves that
    // group termination stopped both. Alarms bound a broken implementation.
    native(
        r#"
mut built = piped("/usr/bin/python3", &list[str].new()?)?
built.arg("-c")?
built.arg("import os,signal; pid=os.fork(); signal.alarm(10); print('ready', flush=True) if pid==0 else None; signal.pause()")?
built.process_group(std.process.ProcessGroup.NewSession)
mut child = built.spawn()?
mut reader = std.io.from_file(child.take_stdout().unwrap())
mut ready = std.bytes.empty()?
print(std.io.read_up_to(&mut reader, &mut ready, 6).unwrap(), text(&ready)?)?
print(str.repr(child.signal_group(0))?, str.repr(child.signal_group(65))?)?
cleanup_start = std.time.monotonic_now()
child.terminate_group()?
# Do not reap the leader until every required group signal has been sent.
show(&child.wait()?)?
mut end = std.bytes.empty()?
print(std.io.read_up_to(&mut reader, &mut end, 1).unwrap(), elapsed(&cleanup_start) < 5000000000u64)?
print(str.repr(child.terminate_group())?, str.repr(child.kill_group())?)?
# Inherited groups must never be targeted, even after their child was reaped.
mut inherited = std.process.command("true")?.spawn()?
print(str.repr(inherited.kill_group())?)?
inherited.wait()?
print(str.repr(inherited.kill_group())?)?
"#,
        "6 ready\n\nResult[(), IoError].Err(IoError.InvalidInput) Result[(), IoError].Err(IoError.InvalidInput)\nFalse Option[i32].Nothing Option[i32].Some(15)\n0 True\nResult[(), IoError].Ok(()) Result[(), IoError].Ok(())\nResult[(), IoError].Err(IoError.InvalidInput)\nResult[(), IoError].Err(IoError.InvalidInput)",
    );
}

#[test]
fn timeout_and_cancellation_keep_an_isolated_group_available_for_cleanup() {
    native(
        r#"
mut built = piped("/usr/bin/python3", &list[str].new()?)?
built.arg("-c")?
built.arg("import os,signal; signal.signal(signal.SIGTERM, signal.SIG_IGN); pid=os.fork(); signal.alarm(10); print('ready', flush=True) if pid==0 else None; signal.pause()")?
built.process_group(std.process.ProcessGroup.NewGroup)
mut child = built.spawn()?
mut reader = std.io.from_file(child.take_stdout().unwrap())
mut ready = std.bytes.empty()?
print(std.io.read_up_to(&mut reader, &mut ready, 6).unwrap(), text(&ready)?)?
child.terminate_group()?
cancel = CancellationToken()?
print(child.wait_timeout(&std.time.milliseconds(30u32), &cancel)?.is_none())?
cancel.cancel()
match child.wait_timeout(&std.time.seconds(30u32), &cancel):
    case Err(std.process.WaitError.Cancelled):
        print("cancelled")?
    case _:
        print("wrong result")?
cleanup_start = std.time.monotonic_now()
child.kill_group()?
show(&child.wait()?)?
mut end = std.bytes.empty()?
print(std.io.read_up_to(&mut reader, &mut end, 1).unwrap(), elapsed(&cleanup_start) < 5000000000u64)?
"#,
        "6 ready\n\nTrue\ncancelled\nFalse Option[i32].Nothing Option[i32].Some(9)\n0 True",
    );
}

#[test]
fn isolated_spawn_failure_is_reported_and_command_remains_reusable() {
    native(
        r#"
mut built = std.process.command("/plenty-no-such-directory/program")?
built.process_group(std.process.ProcessGroup.NewGroup)
print(str.repr(built.spawn())?)?
built.process_group(std.process.ProcessGroup.NewSession)
print(str.repr(built.spawn())?)?
mut good = std.process.command("true")?
good.process_group(std.process.ProcessGroup.NewSession)
mut first = good.spawn()?
show(&first.wait()?)?
mut second = good.spawn()?
show(&second.wait()?)?
"#,
        "Result[std.process.Child, IoError].Err(IoError.System(2))\nResult[std.process.Child, IoError].Err(IoError.System(2))\nTrue Option[i32].Some(0) Option[i32].Nothing\nTrue Option[i32].Some(0) Option[i32].Nothing",
    );
}

#[test]
fn exited_unreaped_leader_still_anchors_descendant_cleanup() {
    native(
        r#"
mut built = piped("/usr/bin/python3", &list[str].new()?)?
built.arg("-c")?
# The descendant reports ready only after /proc proves the leader is a zombie.
# Its alarm bounds failures without relying on a shell or an orphan's cleanup.
built.arg("import os,signal,time\nleader=os.getpid()\npid=os.fork()\nif pid: os._exit(0)\nsignal.alarm(10)\nwhile open('/proc/%d/stat'%leader).read().split()[2]!='Z': time.sleep(.001)\nprint('ready',flush=True)\nsignal.pause()")?
built.process_group(std.process.ProcessGroup.NewSession)
mut child = built.spawn()?
mut reader = std.io.from_file(child.take_stdout().unwrap())
mut ready = std.bytes.empty()?
print(std.io.read_up_to(&mut reader, &mut ready, 6).unwrap(), text(&ready)?)?
cleanup_start = std.time.monotonic_now()
child.kill_group()?
show(&child.wait()?)?
mut end = std.bytes.empty()?
print(std.io.read_up_to(&mut reader, &mut end, 1).unwrap(), elapsed(&cleanup_start) < 5000000000u64)?
"#,
        "6 ready\n\nTrue Option[i32].Some(0) Option[i32].Nothing\n0 True",
    );
}

/// Issue #778: a stream redirected to a file keeps the file's open mode, so
/// an append-mode log keeps its earlier bytes and a reused command appends
/// every child's output.
#[test]
fn a_stream_redirected_to_an_append_mode_file_keeps_existing_bytes() {
    native(
        r#"
with open("log", "w")? as seed:
    seed.write("earlier\n")?
mut logged = std.process.shell("echo out; echo err >&2")?
logged.stdout(Stdio.File(open("log", "a")?))
logged.stderr(Stdio.File(open("log", "a")?))
for _ in range(2):
    mut child = logged.spawn()?
    print(absent(&child.take_stdout()), absent(&child.take_stderr()))?
    show(&child.wait()?)?
print(out_text(&sh("cat log")?)?)?
# Mode "w" truncates when the file is opened, before any child runs.
mut fresh = std.process.shell("echo replaced")?
fresh.stdout(Stdio.File(open("log", "w")?))
show(&fresh.spawn()?.wait()?)?
print(out_text(&sh("cat log")?)?)?
"#,
        r#"
True True
True Option[i32].Some(0) Option[i32].Nothing
True True
True Option[i32].Some(0) Option[i32].Nothing
earlier
out
err
out
err

True Option[i32].Some(0) Option[i32].Nothing
replaced
"#,
    );
}

#[test]
fn stderr_to_stdout_shares_a_file_a_pipe_or_null() {
    native(
        r#"
script = "echo one; echo two >&2; echo three"
mut to_file = std.process.shell(script)?
to_file.stdout(Stdio.File(open("both", "a")?))
to_file.stderr_to_stdout()
show(&to_file.spawn()?.wait()?)?
print(out_text(&sh("cat both")?)?)?
# One pipe carries both streams; stderr is not piped separately.
mut to_pipe = std.process.shell(script)?
to_pipe.stdout(Stdio.Piped)
to_pipe.stderr_to_stdout()
mut child = to_pipe.spawn()?
output = child.output(1000)?
print(text(&output.stdout)?, output.stderr.len())?
mut quiet = std.process.shell(script)?
quiet.stdout(Stdio.Null)
quiet.stderr_to_stdout()
show(&quiet.spawn()?.wait()?)?
# A later stderr choice replaces the merge.
mut split = sh(script)?
split.stderr_to_stdout()
split.stderr(Stdio.Piped)
parts = collected(&split)?
print(text(&parts.stdout)?, text(&parts.stderr)?)?
"#,
        r#"
True Option[i32].Some(0) Option[i32].Nothing
one
two
three

one
two
three
 0
True Option[i32].Some(0) Option[i32].Nothing
one
three
 two
"#,
    );
}

#[test]
fn redirected_stdin_reads_a_file_and_replacing_a_file_closes_it() {
    native(
        r#"
with open("input", "w")? as seed:
    seed.write("from a file\n")?
mut reader = std.process.command("cat")?
reader.stdin(Stdio.File(open("input")?))
reader.stdout(Stdio.Piped)
print(out_text(&reader)?)?
# Each replacement drops the file it supersedes; the remaining files keep
# their streams.
mut built = std.process.shell("cat; echo err >&2")?
built.stdin(Stdio.File(open("input")?))
built.stdout(Stdio.File(open("first", "w")?))
built.stderr(Stdio.File(open("errors", "w")?))
built.stdout(Stdio.File(open("second", "w")?))
built.stdin(Stdio.Null)
built.stdin(Stdio.File(open("input")?))
show(&built.spawn()?.wait()?)?
print(out_text(&sh("wc -c < first; cat second errors")?)?)?
"#,
        r#"
from a file

True Option[i32].Some(0) Option[i32].Nothing
0
from a file
err
"#,
    );
}

#[test]
fn a_redirection_with_the_wrong_direction_or_a_closed_file_fails_to_spawn() {
    native(
        r#"
with open("existing", "w")? as seed:
    seed.write("kept\n")?
mut to_reader = std.process.command("true")?
to_reader.stdout(Stdio.File(open("existing")?))
match to_reader.spawn():
    case Ok(_):
        print("started")?
    case Err(error):
        print(str.repr(error)?)?
mut from_writer = std.process.command("true")?
from_writer.stdin(Stdio.File(open("existing", "a")?))
match from_writer.spawn():
    case Ok(_):
        print("started")?
    case Err(error):
        print(str.repr(error)?)?
mut closed = open("existing", "a")?
closed.close()?
mut to_closed = std.process.command("true")?
to_closed.stderr(Stdio.File(closed))
match to_closed.spawn():
    case Ok(_):
        print("started")?
    case Err(error):
        print(str.repr(error)?)?
print(out_text(&sh("cat existing")?)?)?
"#,
        r#"
IoError.NotWritable
IoError.NotReadable
IoError.Closed
kept
"#,
    );
}

#[test]
fn a_worker_thread_spawns_a_child_that_appends_to_a_file() {
    let source = format!(
        r##"{PRELUDE}
def logged(rounds: i64) -> Result[i64, AllocError | IoError | OverflowError[i64]]:
    mut built = std.process.shell("echo line")?
    built.stdout(Stdio.File(open("log", "a")?))
    built.stderr_to_stdout()
    mut ran = 0
    for _ in range(rounds):
        mut child = built.spawn()?
        if child.wait()?.success():
            ran += 1
    Ok(ran)

def main() -> Result[(), AllocError | IoError | SpawnError[()] | OverflowError[i64] | std.io.StreamError | std.bytes.BytesError]:
    with spawn(logged, 20).drop_job()? as a:
        with spawn(logged, 20).drop_job()? as b:
            print(a.join()? + b.join()?)?
    print(out_text(&sh("wc -l < log")?)?)?
    Ok(())
"##
    );
    assert_eq!(run(&source), "40\n40");
}

#[test]
fn isolated_groups_preserve_file_redirection_cwd_environment_and_stream_merging() {
    native(
        r#"
drop(out_text(&sh("mkdir child-dir")?)?)
with open("input", "w")? as file:
    file.write("data\n")?
for mode in [std.process.ProcessGroup.NewGroup, std.process.ProcessGroup.NewSession]?:
    mut missing = std.process.command("/plenty-no-such-directory/program")?
    missing.stdout(Stdio.File(open("log", "a")?))
    missing.stderr_to_stdout()
    missing.process_group(mode)
    print(bad(&missing.spawn()), bad(&missing.spawn()))?
    mut built = std.process.command("/usr/bin/python3")?
    built.arg("-c")?
    built.arg("import os,sys; assert os.getpgrp()==os.getpid(); assert (os.getsid(0)==os.getpid())==(sys.argv[1]=='session'); assert os.path.basename(os.getcwd())=='child-dir'; assert os.environ['ONLY']=='set' and 'HOME' not in os.environ; data=os.read(0,100); os.write(1,b'out '+data); os.write(2,b'err\\n')")?
    built.arg("session" if mode == std.process.ProcessGroup.NewSession else "group")?
    built.current_dir(&std.path.from_text("child-dir")?)?
    built.env_clear()
    built.env("ONLY", "set")?
    built.stdin(Stdio.File(open("input", "r")?))
    built.stderr_to_stdout()
    built.process_group(mode)
    built.stdout(Stdio.File(open("input", "r")?))
    print(bad(&built.spawn()))?
    built.stdout(Stdio.File(open("log", "a")?))
    mut child = built.spawn()?
    print(absent(&child.take_stdout()), absent(&child.take_stderr()), child.wait()?.success())?
print(out_text(&sh("cat log")?)?)?
"#,
        "True True\nTrue\nTrue True True\nTrue True\nTrue\nTrue True True\nout data\nerr\nout data\nerr\n",
    );
}

#[test]
fn isolated_group_cleanup_closes_a_merged_pipe_held_by_descendants() {
    native(
        r#"
for mode in [std.process.ProcessGroup.NewGroup, std.process.ProcessGroup.NewSession]?:
    mut built = std.process.command("/usr/bin/python3")?
    built.arg("-c")?
    built.arg("import os,sys,signal; assert os.read(int(sys.argv[1]),1)==b''; pid=os.fork(); signal.alarm(10); os.write(2,b'ready\\n') if pid==0 else None; signal.pause()")?
    with open("/dev/null", "r")? as file:
        fd = built.inherit_file(&file)?
        built.arg(&str.from(fd)?)?
    built.stdin(Stdio.Null)
    built.stdout(Stdio.Piped)
    built.stderr_to_stdout()
    built.process_group(mode)
    mut child = built.spawn()?
    print(absent(&child.take_stderr()))?
    mut reader = std.io.from_file(child.take_stdout().unwrap())
    mut ready = std.bytes.empty()?
    print(std.io.read_up_to(&mut reader, &mut ready, 6).unwrap(), text(&ready)?)?
    cleanup_start = std.time.monotonic_now()
    child.kill_group()?
    print(child.wait()?.signal())?
    mut end = std.bytes.empty()?
    print(std.io.read_up_to(&mut reader, &mut end, 1).unwrap(), elapsed(&cleanup_start) < 5000000000u64)?
"#,
        "True\n6 ready\n\nOption[i32].Some(9)\n0 True\nTrue\n6 ready\n\nOption[i32].Some(9)\n0 True",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn isolated_merged_pipe_pre_spawn_allocation_failure_preserves_configuration() {
    // Fault only the fallible Plenty request allocation. Rust Command's host
    // allocations remain outside the recoverable-allocation contract.
    native(
        r#"
for mode in [std.process.ProcessGroup.NewGroup, std.process.ProcessGroup.NewSession]?:
    mut built = std.process.command("/bin/sleep")?
    built.arg("60")?
    with open("/dev/null", "r")? as file:
        drop(built.inherit_file(&file)?)
    built.stdout(Stdio.Piped)
    built.stderr_to_stdout()
    built.process_group(mode)
    print("__test_fail_allocations_after_0__")?
    result = built.spawn()
    print("__test_restore_allocations__")?
    failed = match result:
        case Err(IoError.Data(DataError.Allocation(AllocError.OutOfMemory))):
            True
        case Ok(child):
            mut unexpected = child
            unexpected.kill_group()?
            unexpected.wait()?
            False
        case Err(error):
            return Err(error)
    print(failed)?
    # The same configuration remains valid after request allocation failed.
    mut retry = built.spawn()?
    retry.kill_group()?
    print(retry.wait()?.signal())?
"#,
        "True\nOption[i32].Some(9)\nTrue\nOption[i32].Some(9)",
    );
}

#[test]
fn inherited_files_remain_distinct_from_redirection_with_groups_and_merged_streams() {
    // Check both fixture file identities: the selected copy must survive, but
    // neither original redirection source may leak. Host-owned inheritable
    // descriptors are outside this command's ownership and may also survive.
    native(
        r#"
with open("shared", "w")? as file:
    file.write("data")?
for mode in [std.process.ProcessGroup.NewGroup, std.process.ProcessGroup.NewSession]?:
    mut built = std.process.command("/usr/bin/python3")?
    built.arg("-c")?
    built.arg("import os,sys; fd=int(sys.argv[1]); identities=[(os.stat(p).st_dev,os.stat(p).st_ino) for p in ['shared','combined.log']]; seen=[]\nfor n in range(3,512):\n try: s=os.fstat(n)\n except OSError: continue\n if (s.st_dev,s.st_ino) in identities: seen.append(n)\nassert seen==[fd],seen\nassert os.getpgrp()==os.getpid()\nassert (os.getsid(0)==os.getpid())==(sys.argv[2]=='session')\nassert os.read(0,4)==b'data'\nassert os.read(fd,4)==b'data'\nos.lseek(fd,0,0)\nos.lseek(0,0,0)\nprint('out',flush=True);print('err',file=sys.stderr,flush=True)")?
    with open("shared", "r")? as source:
        fd = built.inherit_file(&source)?
        built.arg(&str.from(fd)?)?
    # A different owner for the same inode must still close across exec.
    built.stdin(Stdio.File(open("shared", "r")?))
    built.arg("session" if mode == std.process.ProcessGroup.NewSession else "group")?
    built.process_group(mode)
    built.stdout(Stdio.File(open("combined.log", "a")?))
    built.stderr_to_stdout()
    for attempt in range(2):
        mut child = built.spawn()?
        print(child.wait()?.success())?
    # Replacing a redirection cannot corrupt the independently held allowlist.
    built.stdout(Stdio.Piped)
    for attempt in range(2):
        mut child = built.spawn()?
        result = child.output(4096)?
        print(result.status.success(), result.stderr.len())?
        print(result.stdout.to_text()?.strip()?)?
with open("combined.log", "r")? as log:
    print(log.read()?.strip()?)?
"#,
        "True\nTrue\nTrue 0\nout\nerr\nTrue 0\nout\nerr\nTrue\nTrue\nTrue 0\nout\nerr\nTrue 0\nout\nerr\nout\nerr\nout\nerr\nout\nerr\nout\nerr",
    );
}

/// Host-owned inheritable descriptors must not be mistaken for leaked
/// redirection sources (issue #845). Inject them only after fork so parallel
/// tests cannot inherit this regression's extra descriptors.
#[cfg(target_os = "linux")]
#[test]
fn inherited_redirection_checks_allow_unrelated_host_descriptors() {
    use std::os::unix::process::CommandExt;

    unsafe extern "C" {
        fn dup(fd: i32) -> i32;
    }

    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "test_std_env_process::inherited_files_remain_distinct_from_redirection_with_groups_and_merged_streams",
            "--test-threads=1",
        ])
        .stdin(Stdio::null());
    // SAFETY: dup is async-signal-safe and clears close-on-exec on each new
    // descriptor. The child inherits stdin, and exec/exit releases the copies.
    unsafe {
        command.pre_exec(|| {
            if dup(0) < 0 || dup(0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("1 passed; 0 failed"), "{stdout}");
}

#[test]
fn inherited_file_configuration_survives_redirected_spawn_failure_and_reuse() {
    native(
        r#"
for mode in [std.process.ProcessGroup.NewGroup, std.process.ProcessGroup.NewSession]?:
    mut file = open("/dev/null", "r")?
    mut missing = std.process.command("/definitely/not/a/program")?
    drop(missing.inherit_file(&file)?)
    missing.stdout(Stdio.File(open("failure.log", "a")?))
    missing.stderr_to_stdout()
    missing.process_group(mode)
    print(bad(&missing.spawn()), bad(&missing.spawn()))?
    missing.clear_inherited_files()
    mut built = std.process.command("/usr/bin/python3")?
    built.arg("-c")?
    built.arg("import os,sys; assert os.read(int(sys.argv[1]),1)==b''; print('ok',flush=True); print('merged',file=sys.stderr,flush=True)")?
    fd = built.inherit_file(&file)?
    built.arg(&str.from(fd)?)?
    file.close()?
    built.stdout(Stdio.File(open("/dev/null", "r")?))
    built.stderr_to_stdout()
    built.process_group(mode)
    print(bad(&built.spawn()), bad(&built.spawn()))?
    built.stdout(Stdio.Piped)
    for attempt in range(2):
        mut child = built.spawn()?
        result = child.output(4096)?
        print(result.status.success())?
        print(result.stdout.to_text()?.strip()?)?
"#,
        "True True\nTrue True\nTrue\nok\nmerged\nTrue\nok\nmerged\nTrue True\nTrue True\nTrue\nok\nmerged\nTrue\nok\nmerged",
    );
}

#[test]
fn exec_replaces_pid_and_preserves_native_arguments_environment_and_status() {
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("proxy");
    let source = r#"import std.process

def main() -> Result[(), AllocError | IoError]:
    mut command = std.process.command("/bin/sh")?
    command.arg("-c")?
    command.arg("printf '%s\\n' \"$$\"; printf '%s%s' \"$1\" \"$RAW\"; exit 37")?
    command.arg("proxy")?
    command.arg_bytes(&[254u8]?)?
    command.env_bytes(&[82u8, 65u8, 87u8]?, &[255u8]?)?
    command.exec()
"#;
    plenty::compile_source_to_executable(source, &executable).unwrap();
    let child = Command::new(&executable)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(37));
    assert_eq!(
        output.stdout,
        [format!("{pid}\n").into_bytes(), vec![254, 255]].concat()
    );
}

#[test]
fn exec_preserves_signal_termination() {
    use std::os::unix::process::ExitStatusExt;
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("proxy");
    let source = r#"import std.process

def main() -> Result[(), AllocError | IoError]:
    mut command = std.process.command("/bin/sh")?
    command.arg("-c")?
    command.arg("kill -TERM $$")?
    command.exec()
"#;
    plenty::compile_source_to_executable(source, &executable).unwrap();
    assert_eq!(
        Command::new(executable).status().unwrap().signal(),
        Some(15)
    );
}

#[test]
fn failed_exec_returns_errors_without_changing_cwd_or_streams() {
    assert_eq!(
        run(&program(
            r#"
mut command = std.process.command("/definitely-not-a-plenty-executable")?
print(bad(&command.exec()))?
mut changed = std.process.command("/bin/sh")?
changed.current_dir(&std.path.from_text("/")?)?
print(bad(&changed.exec()))?
changed.stdout(Stdio.Piped)
print(bad(&changed.exec()))?
print("still running")?
"#
        )),
        "True\nTrue\nTrue\nstill running"
    );
}

#[test]
fn failed_exec_restores_close_on_exec_on_explicit_file_copies() {
    assert_eq!(
        run(&program(
            r#"
file = open("held", "w")?
mut replacement = std.process.command("/definitely-not-a-plenty-executable")?
fd = replacement.inherit_file(&file)?
print(bad(&replacement.exec()))?
mut probe = std.process.command("/bin/sh")?
probe.arg("-c")?
probe.arg(&f"test ! -e /proc/self/fd/{fd}"?)?
mut child = probe.spawn()?
print(child.wait()?.success())?
"#
        )),
        "True\nTrue"
    );
}

#[test]
fn failed_exec_preserves_ignored_signal_dispositions() {
    use std::os::unix::process::CommandExt;
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("proxy");
    let source = r#"import std.process

def main() -> Result[(), AllocError | IoError]:
    bad = std.process.command("/definitely-not-a-plenty-executable")?
    match bad.exec():
        case Err(_):
            pass
        case Ok(_):
            pass
    mut command = std.process.command("/bin/sh")?
    command.arg("-c")?
    command.arg("kill -PIPE $$; printf survived")?
    command.exec()
"#;
    plenty::compile_source_to_executable(source, &executable).unwrap();
    let mut command = Command::new(executable);
    unsafe extern "C" {
        fn signal(number: i32, handler: usize) -> usize;
    }
    // SAFETY: Linux SIGPIPE=13 and SIG_IGN=1; only this child is changed.
    unsafe {
        command.pre_exec(|| {
            signal(13, 1);
            Ok(())
        });
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"survived");
}
