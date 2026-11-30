//! Integration tests for the binary's file-execution mode.
//!
//! `CARGO_BIN_EXE_plenty` is set by Cargo for binary integration tests; it
//! points at the built `plenty` executable. No extra dev-dep needed.
mod support;
use support::plenty_bin;

use std::io::Write;
use std::process::Command;

#[test]
fn builtin_file_operands_get_numeric_context_without_coercing_variables() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data.txt");
    let source = format!(
        r#"
def offset(n: u64) -> u64:
    n
def main() -> ():
    mut file = open("{}", "w+").unwrap()
    file.write("abc").unwrap()
    file.seek(0).unwrap()
    print(file.tell().unwrap()).unwrap()
    print(file.read(1).unwrap()).unwrap()
    file.truncate(2).unwrap()
    print(offset(0)).unwrap()
    file.close().unwrap()
"#,
        data.display()
    );
    let path = write_tempfile(&source, "numeric-context");
    let out = Command::new(plenty_bin()).arg(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"0\na\n0\n");
    for (argument, expected) in [
        ("n", "expected u64, got i64"),
        ("-1", "unary minus is not defined for unsigned type u64"),
        ("18446744073709551616", "out of range"),
    ] {
        let source = format!(
            "def main() -> ():\n    mut f = open(\"unused\").unwrap()\n    n = 0\n    f.seek({argument}).unwrap()\n    pass\n"
        );
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(error.contains(expected), "{argument}: {error}");
    }
}

/// Write `source` to a uniquely-named tempfile and return the path. The
/// caller is responsible for deleting it.
///
/// The nonce combines `process::id()` with an in-process atomic counter
/// rather than `SystemTime::now().as_nanos()` — two parallel test threads
/// can otherwise observe the same nanosecond and collide on the path.
fn write_tempfile(source: &str, label: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let path = std::env::temp_dir().join(format!("plenty-test-{label}-{nonce}.plenty"));
    let mut f = std::fs::File::create(&path).expect("create tempfile");
    f.write_all(source.as_bytes()).expect("write tempfile");
    path
}

#[test]
fn a_type_error_exits_nonzero_with_a_diagnostic() {
    // The type checker rejects the program before anything runs.
    let path = write_tempfile(
        "def main() -> ():\n    x: i64 = \"text\"\n    pass\n",
        "type-error",
    );
    let out = Command::new(plenty_bin())
        .arg(&path)
        .output()
        .expect("spawn");
    let _ = std::fs::remove_file(&path);

    assert!(!out.status.success(), "type error should exit non-zero");
    assert!(String::from_utf8_lossy(&out.stdout).is_empty());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("error:"),
        "stderr was {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_missing_file_exits_nonzero_with_a_diagnostic() {
    let out = Command::new(plenty_bin())
        .arg("/nonexistent/plenty/path/that/should/not/exist.plenty")
        .output()
        .expect("spawn");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("error:"), "stderr was {stderr:?}");
}

#[test]
fn the_help_flag_prints_usage_and_exits_zero() {
    for flag in ["-h", "--help"] {
        let out = Command::new(plenty_bin())
            .arg(flag)
            .output()
            .expect("spawn");
        assert!(out.status.success(), "`{flag}` should exit zero");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("Usage: plenty"),
            "{flag}: stdout was {stdout:?}"
        );
    }
}

#[test]
fn unrecognised_arguments_exit_nonzero() {
    let out = Command::new(plenty_bin())
        .args(["foo.plenty", "bar.plenty"])
        .output()
        .expect("spawn");
    assert!(!out.status.success(), "multiple files should be rejected");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unrecognised"), "stderr was {stderr:?}");
}

#[test]
fn no_arguments_print_help_without_starting_an_interactive_session() {
    let out = Command::new(plenty_bin()).output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("Usage: plenty FILE"));
    assert!(out.stderr.is_empty());
}

#[test]
fn expression_statements_are_discarded_unless_printed() {
    let path = write_tempfile(
        "def main() -> Result[(), OverflowError[i64]]:\n    40 + 2\n    Ok(())\n",
        "discard-result",
    );
    let out = Command::new(plenty_bin()).arg(&path).output().unwrap();
    let _ = std::fs::remove_file(path);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
}

/// Copy stdin to stdout through `std.io`.
const ECHO_STDIN: &str = "import std.bytes
import std.io
from std.bytes import BytesError
from std.io import CopyError

def main() -> Result[(), AllocError | BytesError | CopyError]:
    mut input = std.io.stdin()
    mut output = std.io.stdout()
    mut scratch = std.bytes.with_capacity(64)?
    scratch.resize(64, 0u8)?
    std.io.copy_all(&mut input, &mut output, &mut scratch)?
    Ok(())
";

#[test]
fn run_command_inherits_stdin() {
    use std::process::Stdio;
    let path = write_tempfile(ECHO_STDIN, "stdin");
    let mut child = Command::new(plenty_bin())
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"hello native input\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let _ = std::fs::remove_file(path);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"hello native input\n");
}

/// A directory as stdin makes `read` fail with EISDIR; that must not read as EOF.
#[cfg(unix)]
#[test]
fn stdin_read_error_is_not_eof() {
    let path = write_tempfile(ECHO_STDIN, "stdin-error");
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(plenty_bin())
        .arg(&path)
        .stdin(std::fs::File::open(dir.path()).unwrap())
        .output()
        .unwrap();
    let _ = std::fs::remove_file(path);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("error: main returned std.io.CopyError.Read(0, std.io.StreamError.Io("),
        "{stderr}"
    );
}

#[cfg(unix)]
#[test]
fn run_command_cleans_temporary_files_after_success_and_failure() {
    let workspace = tempfile::tempdir().unwrap();
    let scratch = workspace.path().join("scratch");
    std::fs::create_dir(&scratch).unwrap();
    let source = workspace.path().join("program.plenty");
    for (program, code, stdout, diagnostic) in [
        ("def main() -> ():\n    print(42).unwrap()\n", 0, "42\n", ""),
        (
            "def main() -> ():\n    print(42).unwrap()\n    unchecked:\n        1 // 0\n    pass\n",
            1,
            "42\n",
            "error: program.plenty:4:9: division by zero\n",
        ),
        (
            "def main() -> ():\n    print('must not execute').unwrap()\n    missing()\n",
            1,
            "",
            "unknown function",
        ),
    ] {
        std::fs::write(&source, program).unwrap();
        let out = Command::new(plenty_bin())
            .arg("program.plenty")
            .current_dir(workspace.path())
            .env("TMPDIR", &scratch)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), stdout, "{out:?}");
        if diagnostic.is_empty() {
            assert!(out.stderr.is_empty());
        } else if diagnostic.starts_with("error: program.plenty:") {
            assert_eq!(String::from_utf8_lossy(&out.stderr), diagnostic, "{out:?}");
        } else {
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(diagnostic),
                "{out:?}"
            );
        }
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
    }
}

#[cfg(unix)]
#[test]
fn checking_needs_no_linker_and_missing_linker_failure_cleans_up() {
    let workspace = tempfile::tempdir().unwrap();
    let empty_path = workspace.path().join("empty-path");
    let scratch = workspace.path().join("scratch");
    std::fs::create_dir(&empty_path).unwrap();
    std::fs::create_dir(&scratch).unwrap();
    let source = workspace.path().join("program.plenty");
    std::fs::write(&source, "def main() -> ():\n    print(42).unwrap()\n").unwrap();
    let checked = Command::new(plenty_bin())
        .arg("--check")
        .arg("--timings")
        .arg(&source)
        .env("PATH", &empty_path)
        .output()
        .unwrap();
    assert!(checked.status.success());
    assert!(checked.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&checked.stderr);
    assert!(stderr.starts_with("timing: check "), "{stderr}");
    assert!(!stderr.contains("linker"), "{stderr}");

    let run = Command::new(plenty_bin())
        .arg("--timings")
        .arg(&source)
        .env("PATH", &empty_path)
        .env("TMPDIR", &scratch)
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("failed to invoke linker driver `cc`"),
        "{stderr}"
    );
    assert!(stderr.contains("install gcc or clang"), "{stderr}");
    assert!(stderr.contains("timing: linker "), "{stderr}");
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
}

#[test]
fn compile_succeeds_when_the_timing_reader_closes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("main.p"), "def main() -> i32:\n    23i32\n").unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let executable = dir
        .path()
        .join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let status = Command::new(plenty_bin())
        .current_dir(dir.path())
        .args(["--timings", "--compile", "main.p", "-o"])
        .arg(&executable)
        .stderr(writer)
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(23));
}

#[test]
fn timings_spelling_is_literal_in_operand_position() {
    for binary in [env!("CARGO_BIN_EXE_plenty"), env!("CARGO_BIN_EXE_plentyc")] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("main.p"), "def main() -> ():\n    pass\n").unwrap();
        let compile = |args: &[&str]| {
            let output = Command::new(binary)
                .args(args)
                .current_dir(dir.path())
                .output()
                .unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(output.status.success(), "{args:?}: {stderr}");
            stderr
        };
        std::fs::copy(dir.path().join("main.p"), dir.path().join("--timings")).unwrap();
        let check = compile(&["--check", "--timings"]);
        assert!(!check.contains("timing:"), "{check}");
        let check = compile(&["--timings", "--check", "--timings"]);
        assert!(check.contains("timing: check "), "{check}");
        let source_path = dir.path().join("--timings");
        let source = std::fs::read(&source_path).unwrap();
        compile(&["--emit-object", "--timings", "-o", "reference.o"]);
        let object = std::fs::read(dir.path().join("reference.o")).unwrap();

        // A valid source in the destination makes a swapped input/output
        // observable even if the mistaken compilation would succeed.
        for (option, destination) in [("-o", "-o"), ("--output", "--output"), ("-o", "trailing.o")]
        {
            let path = dir.path().join(destination);
            std::fs::write(&path, "def main() -> i32:\n    42i32\n").unwrap();
            let timed = compile(&[
                "--emit-object",
                "--timings",
                option,
                destination,
                "--timings",
            ]);
            assert!(
                std::fs::read(&source_path).unwrap() == source,
                "source overwritten by {binary}"
            );
            assert!(
                std::fs::read(&path).unwrap() == object,
                "wrong object at {path:?}"
            );
            assert!(timed.contains("timing: object "), "{timed}");
        }
        let dump = compile(&[
            "--dump",
            "ops",
            "--timings",
            "-o",
            "source-dump",
            "--timings",
        ]);
        assert!(dump.contains("timing: dump "), "{dump}");
        assert!(dir.path().join("source-dump/index.txt").is_file());

        let quiet = compile(&["--emit-object", "main.p", "-o", "--timings"]);
        assert!(!quiet.contains("timing:"), "{quiet}");
        assert!(dir.path().join("--timings").is_file());
        let timed = compile(&[
            "--emit-object",
            "main.p",
            "--output",
            "--timings",
            "--timings",
        ]);
        assert!(timed.contains("timing: object "), "{timed}");
        let dump = compile(&[
            "--dump",
            "ops",
            "main.p",
            "--dump-filter",
            "--timings",
            "-o",
            "dump",
        ]);
        assert!(!dump.contains("timing:"), "{dump}");
        assert!(dir.path().join("dump/index.txt").is_file());
    }
}
