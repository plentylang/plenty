use std::path::Path;

mod support;
use support::run_file_stdout as run;

#[test]
fn anonymous_sums_render_members_and_source_type_names() {
    assert_eq!(
        run(r#"
import std.fmt
@copy
enum Named:
    Empty
    Pair(i64, str)
class Wrapper[T]:
    value: T
def main() -> Result[(), AllocError | IoError | std.fmt.FormatError]:
    error: IoError | ThreadError = ThreadError.System(11i32)
    result: Result[(), IoError | ThreadError] = Err(ThreadError.System(11i32))
    print(error, str.repr(&error)?)?
    print(str.repr(&result)?)?
    print(std.fmt.repr_string(&result)?)?
    mut out = std.fmt.string_formatter(500, 8)?
    std.fmt.represent(&result, &mut out)?
    print(std.fmt.finish(&out)?)?
    other: IoError | SpawnError[()] = IoError.Closed
    print(other)?
    pair: Named | i64 = Named.Pair(42, "hello")
    empty: Named | i64 = Named.Empty
    number: Named | i64 = 7
    unit: () | i64 = ()
    tuple: (i64,) | u64 = (8,)
    nested: Option[Named | i64] = Some(Named.Empty)
    print(pair, empty, number, unit, tuple, nested)?
    wrapped = Wrapper[IoError | ThreadError](ThreadError.System(12i32))
    print(wrapped)?
    Ok(())
"#),
        concat!(
            "ThreadError.System(11) ThreadError.System(11)\n",
            "Result[(), IoError | ThreadError].Err(ThreadError.System(11))\n",
            "Result[(), IoError | ThreadError].Err(ThreadError.System(11))\n",
            "Result[(), IoError | ThreadError].Err(ThreadError.System(11))\n",
            "IoError.Closed\n",
            "Named.Pair(42, \"hello\") Named.Empty 7 () (8,) Option[Named | i64].Some(Named.Empty)\n",
            "Wrapper[IoError | ThreadError](value=ThreadError.System(12))"
        )
    );
}

#[test]
fn scalars_bounds_bases_width_and_escaping() {
    assert_eq!(
        run(r#"
import std.fmt
def main() -> Result[(), AllocError | IoError | std.fmt.FormatError]:
    mut out = std.fmt.string_formatter(500, 8)?
    out.text("é🙂")?
    out.integer(i64.MIN, 0)?
    out.text("/")?
    out.unsigned(u64.MAX, 16, 0)?
    out.text("/")?
    out.integer(-12, 6)?
    out.text("/")?
    out.unsigned(5u64, 2, 5)?
    out.text("/")?
    out.boolean(True)?
    out.text("/")?
    out.floating(1.25, 9)?
    out.text("/")?
    out.floating(-0.0, 0)?
    out.text("/")?
    out.debug_text("a\n\0\"\\é🙂\t\r")?
    print(std.fmt.finish(&out)?)?
    Ok(())
"#),
        "é🙂-9223372036854775808/ffffffffffffffff/   -12/  101/True/   1.25e0/-0e0/\"a\\n\\u{0}\\\"\\\\é🙂\\t\\r\""
    );
}

#[test]
fn user_methods_and_aggregate_callbacks_are_static() {
    assert_eq!(
        run(r#"
import std.fmt
from std.fmt import Formatter, FormatError
from std.io import Cursor
pub class Person:
    name: str
    pub def display[W](self, out: &mut Formatter[W]) -> Result[(), FormatError]:
        out.text(&self.name)
    pub def debug[W](self, out: &mut Formatter[W]) -> Result[(), FormatError]:
        out.text("Person(")?
        out.debug_text(&self.name)?
        out.text(")")
def number(value: &i64, out: &mut Formatter[Cursor]) -> Result[(), FormatError]:
    out.integer(*value, 0)
def quoted(value: &str, out: &mut Formatter[Cursor]) -> Result[(), FormatError]:
    out.debug_text(value)
def main() -> Result[(), AllocError | IoError | std.fmt.FormatError]:
    person = Person("Amy")
    print(std.fmt.to_string(&person, 100, 8)?, std.fmt.to_debug(&person, 100, 8)?)?
    values = [1, -2, 3]?
    mut out = std.fmt.string_formatter(100, 8)?
    std.fmt.list_with(&values, &mut out, number)?
    pair = (42, "hello")
    std.fmt.pair_with(&pair, &mut out, number, quoted)?
    print(std.fmt.finish(&out)?)?
    Ok(())
"#),
        "Amy Person(\"Amy\")\n[1, -2, 3](42, \"hello\")"
    );
}

#[test]
fn quoted_field_reports_partial_writer_progress() {
    assert_eq!(
        run(r#"
import std.fmt as fmt
import std.bytes as binary
from std.io import StreamError

pub class Sink:
    left: i64

    pub def flush(self: &mut Sink) -> Result[(), StreamError]:
        Ok(())

    pub def write(self: &mut Sink, source: &[u8]) -> Result[i64, StreamError]:
        if self.left == 0:
            return Ok(0)
        unchecked:
            self.left -= 1
        Ok(1)

def main() -> Result[(), AllocError | IoError | FormatError]:
    mut scratch = binary.with_capacity(32)?
    scratch.resize(32, 0u8)?
    mut out = fmt.formatter(Sink(3), scratch, 80, 8)?
    value = "éé"
    match out.format(f"{value!r:>5}"):
        case Err(error):
            print(error, out.completed())?
        case Ok(_):
            print("unexpected")?
    Ok(())
"#),
        "std.fmt.FormatError.Output(std.io.StreamError.WriteZero) 3"
    );
}

#[test]
fn short_interrupted_zero_invalid_and_failed_writers_keep_progress() {
    assert_eq!(
        run(r#"
import std.fmt
import std.bytes
from std.bytes import Bytes
from std.io import StreamError
pub class Sink:
    calls: i64
    fail: i64
    pub def write(self: &mut Sink, source: &[u8]) -> Result[i64, StreamError]:
        next = checked:
            self.calls + 1
        self.calls = match next:
            case Ok(value):
                value
            case Err(_):
                return Err(StreamError.OutOfRange)
        if self.calls == 1:
            return Err(StreamError.Interrupted)
        if self.calls == 4:
            if self.fail == 0:
                return Ok(0)
            if self.fail == 1:
                oversized = checked:
                    len(source) + 1
                return match oversized:
                    case Ok(count):
                        Ok(count)
                    case Err(_):
                        Err(StreamError.OutOfRange)
            if self.fail == 2:
                return Err(StreamError.OutOfRange)
        Ok(1)
    pub def flush(self: &mut Sink) -> Result[(), StreamError]:
        Ok(())
def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | std.fmt.FormatError]:
    for mode in range(4):
        mut scratch = std.bytes.with_capacity(32)?
        scratch.resize(32, 0u8)?
        mut out = std.fmt.formatter(Sink(0, mode), scratch, 100, 8)?
        match out.text("🙂"):
            case Ok(_):
                print("ok", out.completed())?
            case Err(error):
                print(error, out.completed())?
    Ok(())
"#),
        "std.fmt.FormatError.Output(std.io.StreamError.WriteZero) 2\nstd.fmt.FormatError.Output(std.io.StreamError.InvalidProgress) 2\nstd.fmt.FormatError.Output(std.io.StreamError.OutOfRange) 2\nok 4"
    );
}

#[test]
fn size_spec_and_recursion_limits_are_recoverable() {
    assert_eq!(
        run(r#"
import std.fmt
from std.fmt import Formatter, FormatError
pub class Recursive:
    value: i64
    pub def display[W](self, out: &mut Formatter[W]) -> Result[(), FormatError]:
        std.fmt.display(self, out)
def failed[T](value: Result[T, FormatError]) -> bool:
    match value:
        case Ok(_):
            False
        case Err(_):
            True
def main() -> Result[(), AllocError | IoError | std.fmt.FormatError]:
    mut out = std.fmt.string_formatter(3, 2)?
    print(failed(out.unsigned(1u64, 3, 0)))?
    print(out.completed())?
    out.text("ab")?
    print(failed(out.text("é")), out.completed(), std.fmt.finish(&out)?)?
    recursive = Recursive(1)
    print(failed(std.fmt.display(&recursive, &mut out)))?
    out.enter()?
    out.leave()
    out.text("c")?
    print(std.fmt.finish(&out)?)?
    Ok(())
"#),
        "True\n0\nTrue 2 ab\nTrue\nabc"
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn streaming_uses_no_allocations_and_string_failures_are_values() {
    assert_eq!(
        run(r#"
import std.fmt
import std.bytes
import std.io
from std.fmt import Formatter, FormatError
@copy
pub enum Number:
    Value(i64)
    pub def display[W](self, out: &mut Formatter[W]) -> Result[(), FormatError]:
        match self:
            case Number.Value(value):
                out.text("value=")?
                out.integer(*value, 0)
def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | std.fmt.FormatError]:
    mut scratch = std.bytes.with_capacity(32)?
    scratch.resize(32, 0u8)?
    data = std.bytes.with_capacity(256)?
    mut out = std.fmt.formatter(std.io.cursor(data), scratch, 256, 8)?
    print("__test_fail_allocations_after_0__")?
    print("__test_begin_no_allocations__")?
    out.text("é🙂")?
    out.debug_text("a\n\0")?
    out.integer(i64.MIN, 22)?
    out.unsigned(u64.MAX, 16, 0)?
    out.floating(1.25, 8)?
    out.boolean(False)?
    value = Number.Value(7)
    std.fmt.display(&value, &mut out)?
    print("__test_restore_allocations__")?
    print("__test_end_no_allocations__")?
    print(out.completed())?
    print("__test_fail_allocations_after_0__")?
    failure = std.fmt.finish(&out)
    print("__test_restore_allocations__")?
    match failure:
        case Ok(_):
            print("unexpected")?
        case Err(_):
            print("allocation failed")?
    print("__test_fail_allocations_after_0__")?
    construction = std.fmt.string_formatter(32, 8)
    print("__test_restore_allocations__")?
    match construction:
        case Ok(_):
            print("unexpected")?
        case Err(_):
            print("construction failed")?
    Ok(())
"#),
        "74\nallocation failed\nconstruction failed"
    );
}

#[test]
fn floats_cover_extremes_and_bytes_fill_preserves_tail() {
    assert_eq!(
        run(r#"
import std.fmt
import std.bytes
def main() -> Result[(), AllocError | IoError | std.fmt.FormatError | std.bytes.BytesError]:
    mut out = std.fmt.string_formatter(256, 0)?
    out.floating(f64.INF, 0)?
    out.text(" ")?
    out.floating(-f64.INF, 0)?
    out.text(" ")?
    out.floating(f64.NAN, 0)?
    out.text(" ")?
    out.floating(1.7976931348623157e308, 0)?
    out.text(" ")?
    out.floating(5e-324, 0)?
    print(std.fmt.finish(&out)?)?
    mut bytes = std.bytes.with_capacity(40)?
    bytes.resize(40, 42u8)?
    print(bytes.write_float(1.25), bytes.len(), bytes.get(39))?
    Ok(())
"#),
        "inf -inf NaN 1.7976931348623157e308 5e-324\n6 40 42"
    );
}

#[test]
fn ordinary_visibility_ownership_and_contract_errors_remain_checked() {
    for (source, expected) in [
        (
            "import std.fmt\nfrom std.fmt import Formatter, FormatError\n@copy\nenum E:\n    V\n    pub def display[W](self, out: &mut Formatter[W]) -> Result[(), FormatError]:\n        out.text(\"value\")\ndef main() -> Result[(), AllocError | IoError]:\n    value = E.V\n    drop(std.fmt.to_string(&value, 32, 8))\n    Ok(())\n",
            "enum `E` is private",
        ),
        (
            "import std.fmt\ndef main() -> Result[(), AllocError | IoError]:\n    value = 42\n    drop(std.fmt.to_string(&value, 32, 8))\n    Ok(())\n",
            "display",
        ),
        (
            "import std.fmt\ndef main() -> Result[(), AllocError | IoError | std.fmt.FormatError]:\n    mut out = std.fmt.string_formatter(32, 8)?\n    view = &out\n    out.text(\"changed\")?\n    print(view.completed())?\n    Ok(())\n",
            "conflicting borrow",
        ),
        (
            "import std.fmt\ndef main() -> Result[(), AllocError | IoError | std.fmt.FormatError]:\n    out = std.fmt.string_formatter(32, 8)?\n    drop(copy(out))\n    Ok(())\n",
            "cannot be copied",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.plenty");
        std::fs::write(&path, source).unwrap();
        let error = plenty::check_file(&path, None).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn enum_display_borrows_payload_and_preserves_partial_output() {
    assert_eq!(
        run(r#"
import std.fmt
from std.fmt import Formatter, FormatError
@copy
pub enum Reading[T]:
    Missing
    Value(T)
    pub def display[W](self, out: &mut Formatter[W]) -> Result[(), FormatError]:
        match self:
            case Reading.Missing:
                out.text("missing")
            case Reading.Value(value):
                out.text("value=")?
                out.text(value)
    pub def debug[W](self, out: &mut Formatter[W]) -> Result[(), FormatError]:
        match self:
            case Reading.Missing:
                out.text("Missing")
            case Reading.Value(value):
                out.text("Value(")?
                out.debug_text(value)?
                out.text(")")
def main() -> Result[(), FormatError | IoError]:
    reading = Reading[str].Value("ready")
    print(std.fmt.to_string(&reading, 80, 8)?)?
    print(std.fmt.to_debug(&reading, 80, 8)?)?
    mut out = std.fmt.string_formatter(6, 8)?
    match std.fmt.display(&reading, &mut out):
        case Ok(_):
            print("unexpected")?
        case Err(error):
            print(error, out.completed(), std.fmt.finish(&out)?)?
    print(std.fmt.to_string(&reading, 80, 8)?)?
    print(std.fmt.to_string(&Reading[str].Missing, 80, 8)?)?
    Ok(())
"#),
        "value=ready\nValue(\"ready\")\nstd.fmt.FormatError.LimitExceeded 6 value=\nvalue=ready\nmissing"
    );
}

#[test]
fn relocated_compiler_has_formatting_without_repository_or_rust_tools() {
    let directory = tempfile::tempdir().unwrap();
    let compiler = support::install_toolchain(
        Path::new(env!("CARGO_BIN_EXE_plenty")),
        &directory.path().join("toolchain"),
    );
    let source = directory.path().join("main.plenty");
    std::fs::write(&source, "import std.fmt\ndef main() -> Result[(), AllocError | IoError | std.fmt.FormatError]:\n    mut out = std.fmt.string_formatter(32, 0)?\n    out.floating(1.25, 0)?\n    print(std.fmt.finish(&out)?)?\n    Ok(())\n").unwrap();
    let check = std::process::Command::new(&compiler)
        .arg("--check")
        .arg(&source)
        .env("PATH", "")
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let executable = directory.path().join("program");
    let built = std::process::Command::new(&compiler)
        .arg("--compile")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .env("PATH", "/usr/bin:/bin")
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let output = std::process::Command::new(executable).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"1.25e0\n");
}

#[test]
fn arbitrary_writer_errors_do_not_prevent_later_recovery() {
    assert_eq!(
        run(r#"
import std.bytes
import std.fmt
from std.bytes import Bytes
from std.io import StreamError
pub class Recovering:
    calls: i64
    pub def write(self: &mut Recovering, source: &[u8]) -> Result[i64, StreamError]:
        next = checked:
            self.calls + 1
        self.calls = match next:
            case Ok(value):
                value
            case Err(_):
                return Err(StreamError.OutOfRange)
        if self.calls == 1:
            return Err(StreamError.OutOfRange)
        Ok(len(source))
    pub def flush(self: &mut Recovering) -> Result[(), StreamError]:
        Ok(())
def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | FormatError]:
    mut scratch = std.bytes.with_capacity(32)?
    scratch.resize(32, 0u8)?
    mut output = std.fmt.formatter(Recovering(0), scratch, 20, 0)?
    print(output.text("x").is_err(), output.completed(), output.has_failed())?
    output.text("x")?
    print(output.completed(), output.has_failed(), output.writer.calls)?
    Ok(())
"#),
        "True 0 False\n1 False 2"
    );
}

#[test]
fn limits_above_the_ceiling_trap() {
    // Nested display recursion stays within the native stack, and numeric
    // spelling needs 32 scratch bytes; neither has a type, so both trap.
    for (call, message) in [
        (
            "std.fmt.string_formatter(8, NonNegative.try_from(65).unwrap())",
            "std.fmt.string_formatter: max_depth is above 64",
        ),
        (
            "std.fmt.stderr_formatter(8, NonNegative.try_from(65).unwrap())",
            "std.fmt.stderr_formatter: max_depth is above 64",
        ),
        (
            "std.fmt.formatter(std.io.cursor(std.bytes.empty()?), std.bytes.with_capacity(8)?, 8, 8)",
            "std.fmt.formatter: scratch is shorter than 32 bytes",
        ),
    ] {
        let source = format!(
            "import std.fmt\nimport std.io\nimport std.bytes\ndef main() -> Result[(), AllocError | IoError | std.bytes.BytesError | std.fmt.FormatError]:\n    drop({call}?)\n    Ok(())\n"
        );
        support::assert_file_traps(&source, message);
    }
}

#[test]
fn out_of_domain_limits_and_widths_are_compile_errors() {
    // Byte budgets, depths and widths are `NonNegative[i64]`, replacing the
    // old `InvalidSpec` results for negative values.
    for call in [
        "drop(std.fmt.string_formatter(-1, 8)?)",
        "drop(std.fmt.string_formatter(8, -1)?)",
        "std.fmt.string_formatter(8, 8)?.integer(1, -1)?",
        "std.fmt.string_formatter(8, 8)?.floating(1.0, -1)?",
        "std.fmt.string_formatter(8, 8)?.unsigned(1u64, 10, -1)?",
    ] {
        let source = format!(
            "import std.fmt\ndef main() -> Result[(), AllocError | IoError | std.fmt.FormatError]:\n    {call}\n    Ok(())\n"
        );
        let error = support::check_file_error(&source);
        assert!(error.contains("cannot be negative"), "{call}: {error}");
    }
}

#[test]
fn formatting_text_entry_points_accept_bounded_views() {
    assert_eq!(
        run(r#"
import std.fmt
def main() -> Result[(), AllocError | IoError | std.fmt.FormatError]:
    source = "!hé\0🙂!"
    value = &source[1:-1]
    mut out = std.fmt.string_formatter(200, 8)?
    out.text(value)?
    print(std.fmt.finish(&out)? == "hé\0🙂")?
    out = std.fmt.string_formatter(200, 8)?
    out.debug_text(value)?
    print(std.fmt.finish(&out)? == "\"hé\\u{0}🙂\"")?
    out = std.fmt.string_formatter(200, 8)?
    out.ascii_text(value)?
    print(std.fmt.finish(&out)? == "h\\u{e9}\0\\u{1f642}")?
    out = std.fmt.string_formatter(200, 8)?
    out.text_spec(value, &std.fmt.spec(width=6))?
    print(std.fmt.finish(&out)? == "hé\0🙂  ")?
    directions = "!>!"
    print(std.fmt.spec_fill(&source[2:3], &directions[1:2])? == "é")?
    print(std.fmt.spec_align(&directions[1:2])? == ">")?
    print(std.fmt.debug_string(value)? == "\"hé\\u{0}🙂\"")?
    print(std.fmt.ascii_string(value)? == "h\\u{e9}\0\\u{1f642}")?
    print(std.fmt.debug_string(&source[1:1])? == "\"\"")?
    Ok(())
"#),
        "True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue"
    );
}
