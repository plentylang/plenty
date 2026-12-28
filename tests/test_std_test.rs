//! `std.test` assertions and fixtures, and the per-function test runner of
//! `plenty test`.
use std::path::Path;
use std::process::{Command, Output};

mod support;
use support::write_file as write;

fn run_program(source: &str) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    plenty::compile_file_to_executable(&path, &executable, None)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    Command::new(executable)
        .env("TMPDIR", dir.path())
        .output()
        .unwrap()
}

fn program(body: &str) -> String {
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    format!(
        "import std.test\n\ndef main() -> Result[(), AllocError | IoError | std.test.TestError | OverflowError[i64]]:\n{body}    Ok(())\n"
    )
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn passing_assertions_are_silent() {
    let output = run_program(&program(
        r#"
std.test.check(1 < 2, "ordered")?
std.test.equal(&3, &3)?
values = [1, 2]?
same = [1, 2]?
std.test.equal(&values, &same)?
std.test.equal(&"text", &"text")?
std.test.not_equal(&1u8, &2u8)?
std.test.less(&"a", &"b")?
std.test.close(0.1 + 0.2, 0.3, 0.000000001)?
std.test.close(f64.INF, f64.INF, 0.0)?
std.test.close(-f64.INF, -f64.INF, 0.0)?
good: Result[i64, IoError] = Ok(1)
std.test.is_ok(&good)?
bad: Result[i64, IoError] = Err(IoError.Closed)
std.test.is_err(&bad)?
done: Result[(), IoError] = Ok(())
std.test.is_ok(&done)?
closed: Result[(), IoError] = Err(IoError.Closed)
std.test.is_err(&closed)?
unit_error: Result[i64, ()] = Err(())
std.test.is_err(&unit_error)?
closed_shared: Result[Shared[i64], IoError] = Err(IoError.Closed)
std.test.is_err(&closed_shared)?
shared_error: Result[i64, Shared[i64]] = Ok(1)
std.test.is_ok(&shared_error)?
shared = Shared(5)?
held: Result[Shared[i64], IoError] = Ok(shared)
std.test.is_ok(&held)?
std.test.equal(&(), &())?
std.test.equal((), ())?
"#,
    ));
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(output.stderr.is_empty() && output.stdout.is_empty());
}

// A payload that str.repr rejects is shown as a marker instead of making the
// assertion impossible to instantiate (issue #809).
#[test]
fn unformattable_payloads_show_a_marker() {
    let source = "import std.sync\nimport std.test\n\ndef main() -> Result[(), std.test.TestError]:\n    held: Result[std.sync.Mutex[i64], IoError] = Ok(std.sync.Mutex(1))\n    std.test.is_ok(&held)?\n    std.test.is_err(&held)?\n    Ok(())\n";
    let output = run_program(source);
    assert_eq!(output.status.code(), Some(1));
    let report = stderr(&output);
    assert!(
        report.starts_with(
            "main.plenty:7:5: assertion failed: result is Err\n  value: <value cannot be formatted>\n"
        ),
        "{report:?}"
    );
}

#[test]
fn failed_assertions_show_their_values() {
    let cases = [
        (
            "std.test.equal(&2 + 2, &5)?",
            "assertion failed: left == right\n  left: 4\n right: 5\n",
        ),
        (
            "left = [\"a\", \"b\"]?\nright = [\"a\"]?\nstd.test.equal(&left, &right)?",
            "assertion failed: left == right\n  left: [\"a\", \"b\"]\n right: [\"a\"]\n",
        ),
        (
            "std.test.not_equal(&\"x\", &\"x\")?",
            "assertion failed: left != right\n  both: \"x\"\n",
        ),
        (
            "std.test.less(&3, &3)?",
            "assertion failed: left < right\n  left: 3\n right: 3\n",
        ),
        (
            "std.test.check(False, \"cache is warm\")?",
            "assertion failed: cache is warm\n",
        ),
        (
            "std.test.fail(\"unreachable branch\")?",
            "assertion failed: unreachable branch\n",
        ),
        (
            "std.test.close(1.0, 1.5, 0.25)?",
            "assertion failed: |left - right| <= tolerance\n      left: 1.0\n     right: 1.5\n tolerance: 0.25\n",
        ),
        (
            "nan = 0.0 / 0.0\nstd.test.close(nan, nan, 1.0)?",
            "assertion failed: |left - right| <= tolerance\n      left: NaN\n     right: NaN\n tolerance: 1.0\n",
        ),
        (
            "std.test.close(f64.INF, -f64.INF, 0.0)?",
            "assertion failed: |left - right| <= tolerance\n      left: inf\n     right: -inf\n tolerance: 0.0\n",
        ),
        (
            "result: Result[i64, IoError] = Err(IoError.Closed)\nstd.test.is_ok(&result)?",
            "assertion failed: result is Ok\n  error: IoError.Closed\n",
        ),
        (
            "result: Result[i64, IoError] = Ok(7)\nstd.test.is_err(&result)?",
            "assertion failed: result is Err\n  value: 7\n",
        ),
        (
            "result: Result[(), IoError] = Ok(())\nstd.test.is_err(&result)?",
            "assertion failed: result is Err\n  value: ()\n",
        ),
        (
            "result: Result[i64, ()] = Err(())\nstd.test.is_ok(&result)?",
            "assertion failed: result is Ok\n  error: ()\n",
        ),
        (
            "shared = Shared(5)?\nresult: Result[Shared[i64], IoError] = Ok(shared)\nstd.test.is_err(&result)?",
            "assertion failed: result is Err\n  value: <value cannot be formatted>\n",
        ),
        (
            "shared = Shared(5)?\nresult: Result[i64, Shared[i64]] = Err(shared)\nstd.test.is_ok(&result)?",
            "assertion failed: result is Ok\n  error: <value cannot be formatted>\n",
        ),
        (
            "std.test.not_equal(&(), &())?",
            "assertion failed: left != right\n  both: ()\n",
        ),
    ];
    for (body, expected) in cases {
        let output = run_program(&program(body));
        assert_eq!(output.status.code(), Some(1), "{body}");
        // Each case asserts on its last line; `program` starts the body on line 4.
        let line = 3 + body.lines().count();
        let expected = format!("main.plenty:{line}:5: {expected}");
        let report = stderr(&output);
        assert!(
            report.starts_with(&expected),
            "{body}\nexpected {expected:?}\ngot {report:?}"
        );
        assert!(
            report.ends_with("error: main returned std.test.TestError.Assertion\n"),
            "{report}"
        );
    }
}

#[test]
fn output_before_a_failure_is_flushed_first() {
    let output = run_program(
        "import std.test\n\ndef main() -> Result[(), AllocError | IoError | std.test.TestError]:\n    print(\"before\")?\n    std.test.equal(&1, &2)?\n    Ok(())\n",
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "before\n");
    assert!(stderr(&output).starts_with("main.plenty:5:5: assertion failed: left == right\n"));
}

#[test]
fn failures_name_the_user_code_that_asserted() {
    let output = run_program(
        r#"import std.test

def same_length(left: &str, right: &str) -> Result[(), std.test.TestError]:
    std.test.equal(&len(left), &len(right))?
    Ok(())

def main() -> Result[(), std.test.TestError]:
    same_length("ab", "ab")?
    same_length("ab", "abc")?
    Ok(())
"#,
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).starts_with("main.plenty:4:5: assertion failed: left == right\n"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn caller_location_hooks_are_reserved_for_std() {
    for call in [
        "drop(__caller_location())",
        "drop(__test_fault(0, 0, 0i32))",
        "x = 1\n    drop(__repr_if_formattable(x))",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.plenty");
        std::fs::write(&path, format!("def main() -> ():\n    {call}\n")).unwrap();
        let error = plenty::compile_file_to_executable(&path, &dir.path().join("program"), None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("is reserved for the standard library"),
            "{error}"
        );
    }
}

#[test]
fn failure_injection_needs_a_test_build() {
    let output = run_program(&program("std.test.fail_allocations_after(0u32)?"));
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output)
            .starts_with("error: failure injection needs `plenty test` or --test-hooks\n"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn scratch_directories_are_removed() {
    let output = run_program(
        r#"import std.fs
import std.path
import std.test
from std.test import Scratch

def make() -> Result[str, IoError | std.test.TestError]:
    scratch = std.test.scratch()?
    write_text(scratch.file("dropped.txt")?, "x")?
    Ok(scratch.path().to_text()?)

def main() -> Result[(), AllocError | IoError | std.test.TestError]:
    mut scratch = std.test.scratch()?
    std.test.check(scratch.path().is_absolute(), "absolute")?
    write_text(scratch.file("notes.txt")?, "hello")?
    std.test.equal(&read_text(scratch.file("notes.txt")?)?, &"hello")?
    scratch.root().create_dir(&std.path.from_text("nested")?)?
    write_text(scratch.file("nested")?.concat("/deep.txt")?, "deep")?
    kept = scratch.path().copy()?
    scratch.cleanup()?
    scratch.cleanup()?
    std.test.check(std.fs.metadata(&kept).is_err(), "removed by cleanup")?
    dropped = std.path.from_text(&make()?)?
    std.test.check(std.fs.metadata(&dropped).is_err(), "removed on drop")?
    other = std.test.scratch()?
    std.test.not_equal(&other.path().to_text()?, &kept.to_text()?)?
    Ok(())
"#,
    );
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn scratch_uses_tmpdir() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(
        &path,
        "import std.test\n\ndef main() -> Result[(), AllocError | IoError | std.test.TestError]:\n    scratch = std.test.scratch()?\n    print(scratch.path().to_text()?)?\n    Ok(())\n",
    )
    .unwrap();
    plenty::compile_file_to_executable(&path, &executable, None).unwrap();
    let base = dir.path().join("base");
    std::fs::create_dir(&base).unwrap();
    let output = Command::new(&executable)
        .env("TMPDIR", &base)
        .output()
        .unwrap();
    let printed = String::from_utf8(output.stdout).unwrap();
    let printed = Path::new(printed.trim_end());
    assert_eq!(printed.parent().unwrap(), base);
    assert!(
        printed
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("plenty-test-")
    );
    assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0);
    // A relative TMPDIR is ignored in favour of /tmp.
    let output = Command::new(&executable)
        .env("TMPDIR", "relative")
        .output()
        .unwrap();
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .starts_with("/tmp/plenty-test-")
    );
}

#[test]
fn seeds_come_from_the_environment() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(
        &path,
        "import std.random\nimport std.test\n\ndef main() -> Result[(), AllocError | IoError | std.test.TestError]:\n    mut rng = std.test.rng()?\n    mut expected = std.random.seeded(std.test.seed()?)\n    print(std.test.seed()?, rng.next_u64() == expected.next_u64())?\n    Ok(())\n",
    )
    .unwrap();
    plenty::compile_file_to_executable(&path, &executable, None).unwrap();
    let run = |seed: Option<&str>| {
        let mut command = Command::new(&executable);
        command.env_remove("PLENTY_TEST_SEED");
        if let Some(seed) = seed {
            command.env("PLENTY_TEST_SEED", seed);
        }
        command.output().unwrap()
    };
    assert_eq!(run(None).stdout, b"0 True\n");
    assert_eq!(run(Some("42")).stdout, b"42 True\n");
    let invalid = run(Some("-1"));
    assert_eq!(invalid.status.code(), Some(1));
    assert!(stderr(&invalid).starts_with("PLENTY_TEST_SEED is not a decimal u64\n"));
}

#[cfg(feature = "runtime-checks")]
#[test]
fn assertions_allocate_only_to_report_a_failure() {
    let output = run_program(&program(
        r#"
values = [1, 2, 3]?
same = [1, 2, 3]?
print("__test_begin_no_allocations__")?
std.test.equal(&values, &same)?
std.test.check(True, "free")?
std.test.close(1.0, 1.0, 0.0)?
print("__test_end_no_allocations__")?
"#,
    ));
    assert!(output.status.success(), "{}", stderr(&output));

    let output = run_program(
        "import std.test\n\ndef main() -> Result[(), AllocError | IoError | std.test.TestError]:\n    values = [1, 2, 3]?\n    other = [9]?\n    print(\"__test_fail_allocations_after_0__\")?\n    std.test.equal(&values, &other)?\n    Ok(())\n",
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).starts_with(
            "main.plenty:7:5: assertion failed: left == right\n  left: <no memory to show the value>\n"
        ),
        "{}",
        stderr(&output)
    );
}

// ---- plenty test ----

fn plenty(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_plenty"))
        .args(args)
        .current_dir(directory)
        .env("TMPDIR", directory)
        .env_remove("PLENTY_TEST_SEED")
        .output()
        .unwrap()
}

fn suite(root: &Path, files: &[(&str, &str)]) {
    write(
        &root.join("plenty.toml"),
        "manifest-version = 1\n[package]\nname = \"calc\"\nversion = \"0.1.0\"\n",
    );
    write(
        &root.join("src/lib.plenty"),
        "pub def add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:\n    Ok(a + b)\n",
    );
    for (path, text) in files {
        write(&root.join(path), text);
    }
}

const ARITHMETIC: &str = r#"import std.test
from calc import add

def test_adds() -> Result[(), std.test.TestError | OverflowError[i64]]:
    std.test.equal(&add(2, 2)?, &4)?
    Ok(())

def test_wrong() -> Result[(), IoError | std.test.TestError | OverflowError[i64]]:
    print("about to compare")?
    std.test.equal(&add(2, 2)?, &5)?
    Ok(())

def helper() -> i64:
    1

def test_unit() -> ():
    pass

def test_typed() -> Result[(), std.test.TestError]:
    std.test.check(helper() == 1, "helper")

def test_trap() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    values = [1]?
    print(values[helper() + 4])?
    Ok(())
"#;

#[test]
fn test_functions_run_in_their_own_processes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    suite(
        root,
        &[
            ("tests/arithmetic.plenty", ARITHMETIC),
            (
                "tests/program.plenty",
                "def main() -> Result[(), AllocError | IoError]:\n    print(\"program output\")?\n    Ok(())\n",
            ),
            (
                "tests/support/helpers.plenty",
                "pub def x() -> i64:\n    1\n",
            ),
        ],
    );
    let output = plenty(root, &["test"]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout,
        "running 6 tests
test arithmetic::test_adds ... ok
test arithmetic::test_wrong ... FAILED (returned Err)
test arithmetic::test_unit ... ok
test arithmetic::test_typed ... ok
test arithmetic::test_trap ... FAILED (exit status 1)
test program ... ok

failures:

---- arithmetic::test_wrong output ----
about to compare
arithmetic.plenty:10:5: assertion failed: left == right
  left: 4
 right: 5

---- arithmetic::test_trap output ----
error: arithmetic.plenty:24:11: index out of bounds: index 5, length 1

test result: FAILED. 4 passed; 2 failed
"
    );
    // Passing tests' output is captured and discarded.
    assert!(!stdout.contains("program output"));

    let listed = plenty(root, &["test", "--list"]);
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout),
        "arithmetic::test_adds\narithmetic::test_wrong\narithmetic::test_unit\narithmetic::test_typed\narithmetic::test_trap\nprogram\n"
    );

    let filtered = plenty(root, &["test", "add", "unit"]);
    assert!(filtered.status.success());
    assert_eq!(
        String::from_utf8_lossy(&filtered.stdout),
        "running 2 tests\ntest arithmetic::test_adds ... ok\ntest arithmetic::test_unit ... ok\n\ntest result: ok. 2 passed; 0 failed; 4 filtered out\n"
    );

    let uncaptured = plenty(root, &["test", "--no-capture", "program", "wrong"]);
    let stdout = String::from_utf8_lossy(&uncaptured.stdout);
    assert!(stdout.contains("about to compare\n") && stdout.contains("program output\n"));
    assert!(!stdout.contains("failures:"));
    assert!(String::from_utf8_lossy(&uncaptured.stderr).contains("assertion failed"));

    let none = plenty(root, &["test", "nothing-matches"]);
    assert!(none.status.success());
    assert_eq!(
        String::from_utf8_lossy(&none.stdout),
        "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 6 filtered out\n"
    );
    // Only files with selected tests are compiled.
    std::fs::remove_dir_all(root.join("target")).unwrap();
    assert!(plenty(root, &["test", "program"]).status.success());
    assert!(!root.join("target/optimized/tests/arithmetic").exists());
}

#[test]
fn seeds_and_fixtures_repeat_under_the_runner() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    suite(
        root,
        &[(
            "tests/random.plenty",
            r#"import std.test

def test_draw() -> Result[(), IoError | std.test.TestError]:
    mut rng = std.test.rng()?
    print(std.test.seed()?, rng.next_u64())?
    std.test.fail("show output")?
    Ok(())

def test_scratch_left_by_failure() -> Result[(), IoError | std.test.TestError]:
    scratch = std.test.scratch()?
    write_text(scratch.file("data")?, "x")?
    std.test.fail("after writing")?
    Ok(())

def test_scratch_left_by_trap() -> Result[(), AllocError | IoError | std.test.TestError]:
    scratch = std.test.scratch()?
    write_text(scratch.file("data")?, "x")?
    values = [1]?
    print(values[len(&values)])?
    Ok(())
"#,
        )],
    );
    let first = plenty(root, &["test", "--seed", "99"]);
    let second = plenty(root, &["test", "--seed", "99"]);
    assert_eq!(first.stdout, second.stdout);
    let stdout = String::from_utf8_lossy(&first.stdout);
    assert!(stdout.contains("\n99 "), "{stdout}");
    let default = String::from_utf8_lossy(&plenty(root, &["test"]).stdout).into_owned();
    assert!(default.contains("\n0 "), "{default}");
    // Every scratch directory was removed, including after a failure or a
    // trap, which skips destructors: the runner removes each test's TMPDIR.
    let leftovers: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("plenty-test-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    let output = plenty(root, &["test", "--seed", "x"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--seed \"x\" is not a u64"));
}

const PAGINATION: &str = r#"import std.test

def test_pages() -> Result[(), IoError | std.test.TestError | OverflowError[i64]]:
    mut trial = std.test.trial()?
    rows = trial.between(0, 1000)?
    print("rows", rows)?
    pages = rows // 25
    std.test.check(pages * 25 >= rows, "enough pages")?
    Ok(())

def test_pages_extra() -> Result[(), std.test.TestError]:
    std.test.fail("wrong function selected")
"#;

fn trial_output(root: &Path, args: &[&str], success: bool) -> String {
    let output = plenty(root, args);
    assert_eq!(output.status.success(), success, "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn replay_file(root: &Path) -> std::path::PathBuf {
    root.join("target/optimized/replays/calc")
        .join(format!("pagination{}", std::env::consts::EXE_SUFFIX))
        .join("test_pages.json")
}

#[test]
fn pagination_shrinks_and_replays_just_the_saved_case() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Both names match the substring. A full name must select just one.
    suite(root, &[("tests/pagination.plenty", PAGINATION)]);
    let run = |jobs| {
        trial_output(
            root,
            &[
                "test",
                "--seed",
                "992",
                "--trials",
                "4",
                "--jobs",
                jobs,
                "pagination::test_pages",
            ],
            false,
        )
    };
    let output = run("1");
    assert!(output.contains("original choices: [535]"), "{output}");
    assert!(output.contains("shrunk choices: [1]"), "{output}");
    assert!(output.contains("rows 1\n"), "{output}");
    let file = replay_file(root);
    let bytes = std::fs::read(&file).unwrap();
    let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(data["version"], 1);
    assert_eq!(data["seed"], 992);
    assert_eq!(data["choices"], serde_json::json!([[0, 1000, 1]]));
    assert_eq!(run("4"), output);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);

    let source = root.join("tests/pagination.plenty");
    let replay = |jobs| {
        trial_output(
            root,
            &["test", "--replay", file.to_str().unwrap(), "--jobs", jobs],
            false,
        )
    };
    let output = replay("4");
    assert_eq!(output, replay("1"));
    assert!(
        output.contains("reproduced assertion") && output.contains("rows 1\n"),
        "{output}"
    );
    assert!(!output.contains("wrong function") && !output.contains("probes"));
    for (from, to, message) in [
        ("0, 1000", "0, 999", "draw bounds changed"),
        ("trial.between(0, 1000)?", "1", "draws changed"),
        (
            "pages = rows",
            "drop(trial.between(0, 1000)?)\n    pages = rows",
            "extra draw",
        ),
        ("enough pages", "something else", "replay mismatch"),
        (
            "rows // 25",
            "(rows + 24) // 25",
            "replay mismatch (passed)",
        ),
    ] {
        write(&source, &PAGINATION.replace(from, to));
        let output = replay("1");
        assert!(
            output.contains(message) && !output.contains("reproduced assertion"),
            "{output}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
    }
}

#[test]
fn trial_ranges_discards_and_failures_keep_their_identity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    suite(
        root,
        &[(
            "tests/trials.plenty",
            r#"import std.test
from std.time import sleep, seconds

def test_passing() -> Result[(), std.test.TestError]:
    mut trial = std.test.trial()?
    value = trial.between(-5, 6)?
    if std.test.seed()? == 8u64:
        return std.test.discard()
    std.test.check(value >= -5 and value < 6, "in bounds")

def test_rejected() -> Result[(), std.test.TestError]:
    std.test.discard()

def test_distinct() -> Result[(), std.test.TestError | AllocError]:
    mut trial = std.test.trial()?
    rows = trial.between(0, 1000)?
    size = trial.between(-1000, -2)?
    if rows == 0:
        values = [1]?
        drop(values[len(values)])
    if rows == 1:
        return std.test.discard()
    if rows == 2:
        return std.test.fail("different assertion")
    std.test.fail("original assertion")

def test_identity() -> Result[(), std.test.TestError]:
    mut trial = std.test.trial()?
    if trial.between(0, 1000)? == 0:
        return std.test.equal(&"another", &": assertion failed: data")
    std.test.equal(&"original", &": assertion failed: data")

def test_timeout() -> Result[(), std.test.TestError]:
    mut trial = std.test.trial()?
    if trial.between(0, 1000)? == 0:
        sleep(&seconds(600u32))
    std.test.fail("preserved")

def test_bad_range() -> Result[(), std.test.TestError]:
    mut trial = std.test.trial()?
    drop(trial.between(1, 1)?)
    Ok(())

def test_too_many() -> Result[(), std.test.TestError]:
    mut trial = std.test.trial()?
    for _ in range(257):
        drop(trial.between(0, 1)?)
    Ok(())
"#,
        )],
    );
    let run = |filter, success| {
        trial_output(
            root,
            &[
                "test",
                "--trials",
                "3",
                "--timeout",
                "1",
                "--seed",
                "992",
                filter,
            ],
            success,
        )
    };
    let passed = trial_output(
        root,
        &["test", "--trials", "3", "--seed", "7", "passing"],
        true,
    );
    assert!(passed.contains("2 passed, 1 discarded"), "{passed}");
    assert!(run("rejected", false).contains("all trials discarded"));
    assert!(run("bad_range", false).contains("TestError.EmptyRange"));
    assert!(run("too_many", false).contains("TestError.LimitExceeded"));
    let output = run("distinct", false);
    assert!(
        output.contains("shrink candidate rejected: exit status 1"),
        "{output}"
    );
    assert!(
        output.contains("shrunk choices: [3, -3]") && output.contains("original assertion"),
        "{output}"
    );
    let output = run("identity", false);
    assert!(
        output.contains("shrunk choices: [1]") && output.contains("left: \"original\""),
        "{output}"
    );
    let output = run("timeout", false);
    assert!(
        output.contains("shrink candidate rejected: timed out after 1s"),
        "{output}"
    );
    assert!(
        output.contains("shrunk choices: [535]") && output.contains("preserved"),
        "{output}"
    );
}

#[test]
fn invalid_trial_commands_and_replay_files_fail_before_execution() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    suite(root, &[("tests/pagination.plenty", PAGINATION)]);
    for (args, reason) in [
        (&["test", "--trials", "0"][..], "positive count"),
        (
            &["test", "--seed", "18446744073709551615", "--trials", "2"],
            "seed range exceeds",
        ),
        (&["test", "--trials", "2"], "exactly one"),
        (
            &["test", "--replay", "file", "--seed", "1"],
            "selects its own",
        ),
        (
            &["test", "--trials", "2", "--no-capture"],
            "require captured",
        ),
    ] {
        let output = plenty(root, args);
        assert!(
            !output.status.success() && stderr(&output).contains(reason),
            "{output:?}"
        );
    }
    for text in [
        "{",
        "{}",
        r#"{"version":2}"#,
        r#"{"version":1,"choices":[[1,2,2]]}"#,
        &" ".repeat(65537),
    ] {
        write(&root.join("bad.json"), text);
        let output = plenty(root, &["test", "--replay", "bad.json"]);
        assert!(
            !output.status.success() && stderr(&output).contains("invalid replay"),
            "{output:?}"
        );
    }
    assert!(!root.join("target/optimized/tests").exists());
}

#[test]
fn discovery_errors_name_the_file() {
    let cases = [
        (
            "def main() -> i32:\n    0\n\ndef test_x() -> ():\n    pass\n",
            "both.plenty:1:1: a test file defines either `main` or `test_` functions, not both; move `test_x` to its own file",
        ),
        (
            "def helper() -> ():\n    pass\n",
            "both.plenty: a test file must define `main` or at least one `test_` function",
        ),
        (
            "def test_x(value: i64) -> ():\n    pass\n",
            "both.plenty:1:1: test function `test_x` must take no parameters and return `()` or `Result[(), E]`",
        ),
        (
            "def test_x() -> i64:\n    1\n",
            "test function `test_x` must take no parameters",
        ),
        (
            "def test_x[T]() -> ():\n    pass\n",
            "test function `test_x` must take no parameters",
        ),
        (
            "type Outcome = Result[(), AllocError | IoError]\n\ndef test_x() -> Outcome:\n    Ok(())\n",
            "test function `test_x` must take no parameters",
        ),
        ("def test_x() -> ():\n    undefined()\n", "both.plenty:2:5"),
    ];
    for (source, message) in cases {
        let dir = tempfile::tempdir().unwrap();
        suite(dir.path(), &[("tests/both.plenty", source)]);
        let output = plenty(dir.path(), &["test"]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{source}");
        assert!(
            stderr.contains(message),
            "{source}\nexpected {message:?}\ngot {stderr}"
        );
    }
}

#[test]
fn a_relocated_toolchain_runs_tests_offline() {
    let dir = tempfile::tempdir().unwrap();
    let toolchain = dir.path().join("toolchain/bin/plenty");
    std::fs::create_dir_all(toolchain.parent().unwrap()).unwrap();
    support::install_executable(Path::new(env!("CARGO_BIN_EXE_plenty")), &toolchain);
    let project = dir.path().join("project");
    suite(&project, &[("tests/arithmetic.plenty", ARITHMETIC)]);
    let output = Command::new(&toolchain)
        .args(["test", "adds"])
        .current_dir(&project)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(String::from_utf8_lossy(&output.stdout).contains("test arithmetic::test_adds ... ok"));
}

#[test]
fn returned_errors_are_named_only_when_they_say_something() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    suite(
        root,
        &[(
            "tests/errors.plenty",
            r#"import std.test

def test_explained() -> Result[(), std.test.TestError]:
    std.test.check(False, "explained")

# Tests `Failure` itself: it carries nothing to name.
def test_silent() -> Result[(), Failure]:
    Err(Failure.Unspecified)

def test_detailed() -> Result[(), IoError]:
    Err(IoError.Closed)
"#,
        )],
    );
    let output = plenty(root, &["test", "--jobs", "1"]);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "running 3 tests
test errors::test_explained ... FAILED (returned Err)
test errors::test_silent ... FAILED (returned Err)
test errors::test_detailed ... FAILED (returned Err)

failures:

---- errors::test_explained output ----
errors.plenty:4:5: assertion failed: explained

---- errors::test_detailed output ----
error: test_detailed returned IoError.Closed

test result: FAILED. 0 passed; 3 failed
"
    );
}

// Each test waits for a file the other creates, so they pass only when they
// run at the same time.
const RENDEZVOUS: &str = r#"import std.fs
import std.path
from std.time import milliseconds, seconds, sleep

def meet(mine: &str, theirs: &str) -> Result[(), AllocError | IoError]:
    write_text(mine, "here")?
    other = std.path.from_text(theirs)?
    for _ in range(500):
        if std.fs.metadata(&other).is_ok():
            return Ok(())
        sleep(&milliseconds(10u32))
    Err(IoError.Closed)

def test_first() -> Result[(), AllocError | IoError]:
    meet("first.flag", "second.flag")

def test_second() -> Result[(), AllocError | IoError]:
    meet("second.flag", "first.flag")

def test_forever() -> ():
    sleep(&seconds(600u32))
"#;

#[test]
fn tests_run_in_parallel_and_time_out() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    suite(root, &[("tests/meet.plenty", RENDEZVOUS)]);
    let started = std::time::Instant::now();
    let output = plenty(root, &["test", "--jobs", "3", "--timeout", "1"]);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "running 3 tests
test meet::test_first ... ok
test meet::test_second ... ok
test meet::test_forever ... FAILED (timed out after 1s)

test result: FAILED. 2 passed; 1 failed
"
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(60));

    // One at a time, the first test waits in vain until its timeout.
    for flag in ["first.flag", "second.flag"] {
        std::fs::remove_file(root.join(flag)).unwrap();
    }
    let output = plenty(
        root,
        &["test", "--jobs", "1", "--timeout", "1", "first", "second"],
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "running 2 tests
test meet::test_first ... FAILED (timed out after 1s)
test meet::test_second ... ok

test result: FAILED. 1 passed; 1 failed; 1 filtered out
"
    );

    for (args, message) in [
        (["--jobs", "0"], "--jobs \"0\" is not a positive count"),
        (
            ["--timeout", "0"],
            "--timeout \"0\" is not a positive number of seconds",
        ),
    ] {
        let output = plenty(root, &["test", args[0], args[1]]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
    }
}

#[test]
fn fake_clocks_and_streams() {
    let output = run_program(
        r#"import std.bytes
import std.io
import std.test
import std.time
from std.io import StreamError
from std.time import Clock, Instant, nanoseconds, seconds

def waited[C: Clock](clock: &C, start: &Instant) -> u64:
    clock.now().saturating_duration_since(start).as_seconds()

def main() -> Result[(), AllocError | IoError | RangeError | std.test.TestError | std.bytes.BytesError | StreamError | std.io.Partial | OverflowError[i64]]:
    mut clock = std.test.fake_clock(10u64)
    start = clock.now()
    std.test.equal(&waited(&clock, &start), &0u64)?
    clock.advance(&seconds(5u32))?
    std.test.equal(&waited(&clock, &start), &5u64)?
    clock.set(u64.MAX)
    past_end = clock.advance(&nanoseconds(1u64))
    std.test.is_err(&past_end)?
    out_of_range: Result[(), RangeError] = Err(RangeError.OutOfRange)
    std.test.equal(&past_end, &out_of_range)?
    real = std.time.monotonic_clock()
    std.test.less(&waited(&real, &real.now()), &60u64)?

    mut stream = std.test.fake_stream(std.bytes.from_text("hello world")?)?
    stream.limit(4)
    mut buffer = std.bytes.with_capacity(16)?
    buffer.resize(16, 0u8)?
    std.test.equal(&stream.read(&mut buffer, 0, 16)?, &4)?
    stream.fail_after(0, StreamError.Interrupted)?
    std.test.is_err(&stream.read(&mut buffer, 0, 16))?
    std.test.equal(&stream.read(&mut buffer, 0, 0)?, &0)?
    mut rest = std.bytes.empty()?
    std.test.equal(&std.io.read_up_to(&mut stream, &mut rest, 100)?, &7)?
    std.test.equal(&rest.to_text()?, &"o world")?

    stream.limit(0)
    message = std.bytes.from_text("abc")?
    stream.fail_after(1, StreamError.WriteZero)?
    std.test.equal(&stream.write(&message[:3])?, &3)?
    match stream.write(&message[:3]):
        case Err(StreamError.WriteZero):
            pass
        case _:
            std.test.fail("second write fails")?
    stream.limit(2)
    std.io.write_all(&mut stream, &message[:3])?
    stream.flush()?
    std.test.equal(&stream.output.to_text()?, &"abcabc")?
    std.test.equal(&stream.calls(), &11)?
    print("done")?
    Ok(())
"#,
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(output.stdout, b"done\n");
}

#[test]
fn fake_stream_schedule_overflow_preserves_the_pending_fault() {
    let output = run_program(
        r#"import std.test
import std.bytes
from std.io import StreamError

def main() -> Result[(), AllocError | IoError | StreamError | OverflowError[i64]]:
    mut stream = std.test.fake_stream(std.bytes.empty()?)?
    stream.flush()?
    stream.fail_after(1, StreamError.Interrupted)?
    failed = unchecked:
        stream.fail_after(i64.MAX, StreamError.WriteZero)
    wrapped = match failed:
        case Err(error):
            error.wrapped == i64.MIN
        case _:
            False
    print(wrapped, stream.calls() == 1)?
    stream.flush()?
    retained = match stream.flush():
        case Err(StreamError.Interrupted):
            True
        case _:
            False
    print(retained, stream.calls() == 3)?
    Ok(())
"#,
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(output.stdout, b"True True\nTrue True\n");
}

#[test]
fn fake_stream_call_counter_exhaustion_preserves_state() {
    let source = include_str!("../stdlib/std/test.plenty");
    let begin = source[source.find("    def begin(").unwrap()..]
        .split("\n\n")
        .next()
        .unwrap()
        .replace("self: &mut FakeStream", "self: &mut Counter");
    // Use the actual method with a tiny state mirror to reach i64.MAX
    // without issuing 2^63 calls. Only its receiver's type name changes.
    let output = run_program(&format!(
        r#"from std.io import StreamError

class Counter:
    _calls: i64
    _fault_at: i64
    _fault: Option[StreamError]

{begin}

def main() -> Result[(), AllocError | IoError]:
    mut counter = Counter(i64.MAX, i64.MAX, Some(StreamError.Interrupted))
    exhausted = match counter.begin():
        case Err(StreamError.OutOfRange):
            True
        case _:
            False
    print(exhausted, counter._calls == i64.MAX, counter._fault_at == i64.MAX, counter._fault.is_some())?
    Ok(())
"#
    ));
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(output.stdout, b"True True True True\n");
}

const FAULTS: &str = r#"import std.test

def test_allocations() -> Result[(), std.test.TestError]:
    std.test.fail_allocations_after(0u32)?
    failed = [1, 2, 3]
    std.test.restore_allocations()?
    match failed:
        case Err(error):
            std.test.equal(&error, &AllocError.OutOfMemory)?
        case Ok(_):
            std.test.fail("allocation succeeded")?
    restored = [1, 2, 3]
    std.test.is_ok(&restored)?
    Ok(())

def test_files() -> Result[(), IoError | std.test.TestError]:
    scratch = std.test.scratch()?
    name = scratch.file("a.txt")?
    write_text(&name, "kept")?
    std.test.fail_files_after(0u32, 5i32)?
    failed = read_text(&name)
    std.test.restore_files()?
    match failed:
        case Err(error):
            std.test.equal(&error, &IoError.System(5i32))?
        case Ok(_):
            std.test.fail("read succeeded")?
    std.test.equal(&read_text(&name)?, &"kept")?
    Ok(())

def test_later_files() -> Result[(), IoError | std.test.TestError]:
    scratch = std.test.scratch()?
    name = scratch.file("b.txt")?
    # The open succeeds and creates the file; the write fails.
    std.test.fail_files_after(1u32, 28i32)?
    written = write_text(&name, "x")
    std.test.restore_files()?
    std.test.is_err(&written)?
    std.test.equal(&read_text(&name)?, &"")?
    Ok(())
"#;

#[test]
fn test_builds_inject_allocation_and_file_failures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    suite(
        root,
        &[
            ("tests/faults.plenty", FAULTS),
            (
                "tests/program.plenty",
                "import std.test\n\ndef main() -> Result[(), AllocError | IoError | std.test.TestError]:\n    std.test.fail_allocations_after(0u32)?\n    std.test.is_err(&[1])?\n    std.test.restore_allocations()?\n    Ok(())\n",
            ),
        ],
    );
    let output = plenty(root, &["test"]);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        stderr(&output)
    );
}

fn symbols(executable: &Path) -> String {
    let output = Command::new("nm").arg(executable).output().unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    String::from_utf8(output.stdout).unwrap()
}

/// Default programs never contain the failure-injection hooks.
#[test]
fn only_test_builds_link_the_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    suite(root, &[("tests/faults.plenty", FAULTS)]);
    let source = root.join("main.plenty");
    write(
        &source,
        "import std.test\n\ndef main() -> Result[(), AllocError | IoError | std.test.TestError]:\n    std.test.fail_allocations_after(0u32)?\n    Ok(())\n",
    );
    let shipped = root.join("shipped");
    support::compile_unstripped(&source, &shipped);
    let shipped = symbols(&shipped);
    for hook in ["plenty_test_fault", "__wrap_malloc", "__wrap_read"] {
        assert!(!shipped.contains(hook), "{hook} in a shipped program");
    }

    let output = plenty(root, &["test"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let tested = symbols(&root.join("target/optimized/tests/calc/faults"));
    for hook in ["plenty_test_fault", "__wrap_malloc", "__wrap_read"] {
        assert!(tested.contains(hook), "{hook} missing from a test build");
    }
}

const ORDINARY_FAULTS: &str = r#"import std.test

def main() -> Result[(), std.test.TestError]:
    std.test.fail_allocations_after(0u32)?
    refused = [1, 2, 3]
    std.test.restore_allocations()?
    match refused:
        case Err(AllocError.OutOfMemory):
            pass
        case _:
            std.test.fail("admission must refuse")?
    std.test.is_ok(&[1, 2, 3])?
    Ok(())
"#;

#[test]
fn ordinary_executables_can_opt_into_failure_injection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(&root.join("main.plenty"), ORDINARY_FAULTS);
    for args in [
        vec!["--test-hooks", "main.plenty"],
        vec!["--release", "main.plenty", "--test-hooks"],
        vec!["--compile", "main.plenty", "--test-hooks", "-o", "server"],
    ] {
        let output = plenty(root, &args);
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
    }
    let output = Command::new(root.join("server")).output().unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(symbols(&root.join("server")).contains("__wrap_malloc"));
    // The same source and cache must not retain instrumented code by accident.
    let output = plenty(root, &["main.plenty"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("TestError.Unavailable"));
    for mode in ["--check", "--emit-object", "--shared-library", "--fuzz"] {
        let output = plenty(root, &[mode, "main.plenty", "--test-hooks"]);
        assert!(!output.status.success());
        assert!(stderr(&output).contains("--test-hooks requires"));
    }
}

#[test]
fn project_rebuilds_when_test_hooks_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    suite(root, &[("src/main.plenty", ORDINARY_FAULTS)]);
    for instrumented in [false, true, false, true] {
        let args = if instrumented {
            vec!["build", "--test-hooks", "--no-strip"]
        } else {
            vec!["build", "--no-strip"]
        };
        let output = plenty(root, &args);
        assert!(output.status.success(), "{}", stderr(&output));
        let executable = root.join("target/optimized/calc");
        assert_eq!(symbols(&executable).contains("__wrap_malloc"), instrumented);
        let output = Command::new(executable).output().unwrap();
        assert_eq!(output.status.success(), instrumented, "{}", stderr(&output));
    }
    let output = plenty(root, &["run", "--test-hooks"]);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// Run explicitly on Linux hosts with playpen and a systemd user manager.
#[test]
#[ignore = "requires playpen and access to the systemd user bus"]
fn ordinary_failure_injection_under_playpen_memory_limit() {
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("admission");
    let options = plenty::CompileOptions {
        test_hooks: true,
        ..Default::default()
    };
    plenty::compile_source_to_executable_with_options(ORDINARY_FAULTS, &executable, &options)
        .unwrap();
    let output = Command::new("playpen")
        .args([
            "--memory-limit",
            "128M",
            "--memory-swap-max",
            "0",
            "--private-tmp",
            "false",
            "--quiet",
            "--",
        ])
        .arg(executable)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn assertion_after_a_view_loop_names_the_assertion_call() {
    let output = run_program(
        r#"import std.bytes
import std.test

def main() -> Result[(), std.test.TestError]:
    ok = std.bytes.is_digit(b"12a")
    std.test.check(ok, "digits")?
    Ok(())
"#,
    );
    assert_eq!(output.status.code(), Some(1));
    let report = stderr(&output);
    assert!(
        report.starts_with("main.plenty:6:5: assertion failed: digits"),
        "{report}"
    );
}
