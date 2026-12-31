#![allow(dead_code)] // Each integration test uses a different subset of helpers.

use std::path::Path;
use std::process::{Command, Output};

/// Match library evidence without Rust v0's instantiating-crate suffix.
///
/// A shared core helper can be instantiated in zlib-rs without being compression
/// code (issue #928). Demangling drops that suffix, but preserves library paths
/// in actual functions and type arguments. Native C names remain unchanged.
pub fn symbol_mentions_library(symbol: &str, library: &str) -> bool {
    // mold emits GOT entries with this suffix, which is not Rust mangling.
    let symbol = symbol.strip_suffix("$got").unwrap_or(symbol);
    format!("{:#}", rustc_demangle::demangle(symbol)).contains(library)
}

/// Copy `source` to a new executable at `destination` (issue #125).
///
/// Linux refuses to exec a file while any process holds it open for writing
/// (ETXTBSY). A child forked by another test thread inherits this process's
/// descriptors until it execs, and O_CLOEXEC cannot close them sooner, so a
/// file written here can stay busy after it is closed. Copying in a `cp`
/// child keeps the only write descriptor in a process nobody else forks.
pub fn install_executable(source: &Path, destination: &Path) {
    let status = Command::new("cp")
        .arg(source)
        .arg(destination)
        .status()
        .unwrap();
    assert!(status.success(), "cp {source:?} {destination:?}: {status}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(destination, mode).unwrap();
    }
}

/// Install a complete relocated toolchain (`bin/plenty`, `stdlib/`, `lib/plenty/`)
/// under `prefix` and return the path to `bin/plenty`.
pub fn install_toolchain(source_exe: &Path, prefix: &Path) -> std::path::PathBuf {
    let bin = prefix.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let name = source_exe
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("plenty"));
    let compiler = bin.join(name);
    install_executable(source_exe, &compiler);
    let runtime = prefix.join("lib").join("plenty");
    let staged = Command::new(source_exe)
        .arg("--stage-runtime")
        .arg(&runtime)
        .output()
        .unwrap();
    assert!(
        staged.status.success(),
        "staging runtime failed: {}",
        String::from_utf8_lossy(&staged.stderr)
    );
    let repo_stdlib = Path::new(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    let dest_stdlib = prefix.join("stdlib");
    copy_dir_all(&repo_stdlib.join("std"), &dest_stdlib.join("std"));
    copy_dir_all(&repo_stdlib.join("internal"), &dest_stdlib.join("internal"));
    compiler
}

fn copy_dir_all(source: &Path, destination: &Path) {
    std::fs::create_dir_all(destination).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let dst = destination.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst);
        } else {
            std::fs::copy(entry.path(), dst).unwrap();
        }
    }
}

/// Write an executable script at `path`; see [`install_executable`].
pub fn write_script(path: &Path, contents: &str) {
    let staged = path.with_extension("staged");
    std::fs::write(&staged, contents).unwrap();
    install_executable(&staged, path);
    std::fs::remove_file(staged).unwrap();
}

/// Strings of at most this many UTF-8 bytes are stored inline and never
/// allocate, so allocation-failure tests expect failure only for longer results.
#[allow(dead_code)]
pub const INLINE_MAX: usize = 7;

/// Complete the small statement/declaration fragments used by feature tests.
/// Entrypoint tests and tutorial programs go directly to the public compiler API.
/// This is fixture construction, not a language compatibility mode.
pub fn program(source: &str) -> String {
    if source.lines().any(|line| line.starts_with("def main(")) {
        return source.into();
    }
    let (declarations, statements) = split_fragment(source);
    // A loop is unit-valued, and a statement after `while True:` without a
    // `break` would be unreachable (issue #896), so a final loop needs no
    // `pass` to end `main`.
    let last = statements
        .lines()
        .rfind(|line| !line.trim().is_empty() && !line[4..].starts_with([' ', '#']));
    let ends_in_loop = last.is_some_and(|line| line[4..].starts_with("while "));
    let tail = if ends_in_loop { "" } else { "    pass\n" };
    format!("{declarations}\ndef main() -> ():\n{statements}{tail}")
}

fn split_fragment(source: &str) -> (String, String) {
    let mut declarations = String::new();
    let mut statements = String::new();
    let mut declaration = false;
    for line in source.lines() {
        if !line.starts_with(char::is_whitespace)
            && !line.starts_with([')', ']', '}'])
            && !line.trim().is_empty()
            && !line.starts_with('#')
        {
            declaration = ["def ", "type ", "class ", "enum ", "protocol ", "@"]
                .iter()
                .any(|prefix| line.starts_with(prefix));
        }
        if declaration {
            declarations.push_str(line);
            declarations.push('\n');
        } else {
            statements.push_str("    ");
            statements.push_str(line);
            statements.push('\n');
        }
    }
    (declarations, statements)
}

pub fn check_source(source: &str) -> Result<(), Box<dyn std::error::Error>> {
    plenty::check_source(&program(source))
}

/// [`check_source`] with `--check-all-methods` (issue #517).
pub fn check_all_methods(source: &str) -> Result<(), Box<dyn std::error::Error>> {
    let options = plenty::CheckOptions {
        all_methods: true,
        ..Default::default()
    };
    plenty::check_source_with_options(&program(source), &options).map(drop)
}

/// The lint warnings a passing check reports, as the command line prints them.
pub fn check_warnings(source: &str) -> Vec<String> {
    plenty::check_source_with_options(&program(source), &plenty::CheckOptions::default())
        .unwrap_or_else(|error| panic!("check failed: {error}"))
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// General language fixtures retain their unoptimized baseline. Optimization
/// regressions and CLI defaults are exercised explicitly by their own tests.
fn fixture_compile_options() -> plenty::CompileOptions {
    plenty::CompileOptions {
        optimize: false,
        ..Default::default()
    }
}

pub fn compile_source_to_executable(
    source: &str,
    output: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    plenty::compile_source_to_executable_with_options(
        &program(source),
        output,
        &fixture_compile_options(),
    )
}

pub fn run(source: &str) -> Output {
    let workspace = tempfile::tempdir().unwrap();
    let executable = workspace.path().join("program");
    compile_source_to_executable(source, &executable)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    Command::new(executable).output().unwrap()
}

/// Compile an argv-dispatched trap fixture once, then isolate each case in a
/// child process. The source selects the case using `args()?[1]`; operands at
/// the actual trap call sites can stay literals. Retain the optimized defaults
/// used by the original per-case trap fixtures, including runtime checks.
pub fn assert_trap_cases(source: &str, messages: &[String]) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    plenty::compile_file_to_executable(&path, &executable, None)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    for (case, message) in messages.iter().enumerate() {
        let output = Command::new(&executable)
            .arg(case.to_string())
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "case {case}: {source}\n{stderr}"
        );
        assert!(
            stderr.contains(&format!(": {message}\n")),
            "case {case}: {source}\n{stderr}"
        );
    }
}

/// Put a fragment in a typed function so its final value can be printed by main.
pub fn assert_value(source: &str, ty: &str, expected: &str) {
    let (declarations, statements) = split_fragment(source);
    let call = if ty == "()" {
        "test_result()".to_owned()
    } else {
        "print(test_result()).unwrap()".to_owned()
    };
    let program = format!(
        "{declarations}\ndef test_result() -> {ty}:\n{statements}\ndef main() -> ():\n    {call}\n"
    );
    let output = run(&program);
    assert!(
        output.status.success(),
        "{program}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        expected,
        "{program}"
    );
}

// Shared run-and-compare helpers (issue #276). Files import these under their
// historical local names, so test bodies are unchanged.

/// Run a fragment and compare its whole stdout with `expected`.
pub fn assert_stdout(source: &str, expected: &str) {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

/// Run a fragment and compare stdout, minus `__test_` lines, with `expected`
/// after trimming its trailing whitespace.
pub fn assert_visible_stdout(source: &str, expected: &str) {
    let output = run(source);
    assert!(
        output.status.success(),
        "{source}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let visible = stdout
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(visible, expected.trim_end(), "{source}");
}

/// Like [`assert_visible_stdout`], but `expected` must match exactly.
pub fn assert_filtered_stdout(source: &str, expected: &str) {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        text.lines()
            .filter(|s| !s.starts_with("__test_"))
            .collect::<Vec<_>>()
            .join("\n"),
        expected
    );
}

/// Run a fragment that must succeed and return its stdout.
pub fn run_stdout(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Assert that a process succeeded, reporting its stderr otherwise.
pub fn assert_success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// The diagnostic for a fragment that must be rejected.
pub fn check_diagnostic(source: &str) -> String {
    check_source(source).unwrap_err().to_string()
}

/// The diagnostic for a fragment that must be rejected, with a named panic.
pub fn check_error(source: &str) -> String {
    check_source(source)
        .expect_err("source should be rejected")
        .to_string()
}

/// The diagnostic for a complete program, checked as `main.plenty`, that must
/// be rejected.
pub fn check_file_error(source: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = write_main(dir.path(), source);
    match plenty::check_file(&path, None) {
        Ok(()) => panic!("accepted:\n{source}"),
        Err(error) => error.to_string(),
    }
}

/// Write `source` to `dir/main.plenty` and return its path.
pub fn write_main(dir: &Path, source: &str) -> std::path::PathBuf {
    let path = dir.join("main.plenty");
    if source.lines().any(|line| line == "import observations") {
        std::fs::write(
            dir.join("observations.plentyi"),
            include_str!("../fixtures/actor/observations.plentyi"),
        )
        .unwrap();
    }
    std::fs::write(&path, source).unwrap();
    path
}

/// Write `text` to `path`, creating its parent directories.
pub fn write_file(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Compile a complete program as `dir/main.plenty` into `dir/program`.
pub fn compile_file(dir: &Path, source: &str) -> std::path::PathBuf {
    let path = write_main(dir, source);
    let executable = dir.join("program");
    plenty::compile_file_to_executable_with_options(
        &path,
        &executable,
        None,
        &fixture_compile_options(),
    )
    .unwrap_or_else(|error| panic!("{error}\n{source}"));
    executable
}

/// Compile a complete program in a new temporary directory, which the caller
/// keeps alive while it runs the executable.
pub fn build_file(source: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let executable = compile_file(dir.path(), source);
    (dir, executable)
}

/// Compile `path` into `executable` with its symbol table, which ordinary
/// builds strip, for tests that check what the linker kept.
pub fn compile_unstripped(path: &Path, executable: &Path) {
    let options = plenty::CompileOptions {
        strip: false,
        ..fixture_compile_options()
    };
    plenty::compile_file_to_executable_with_options(path, executable, None, &options)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// [`build_file`] keeping the symbol table; see [`compile_unstripped`].
pub fn build_unstripped(source: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    compile_unstripped(&path, &executable);
    (dir, executable)
}

/// Compile and run a complete program; see [`build_file`].
pub fn run_file(source: &str) -> Output {
    let (_dir, executable) = build_file(source);
    std::process::Command::new(executable).output().unwrap()
}

/// Compile and run a complete program that must stop at a trap whose report
/// contains `message`.
pub fn assert_file_traps(source: &str, message: &str) {
    let output = run_file(source);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{source}\n{stderr}");
    assert!(stderr.contains(message), "{source}\n{stderr}");
}

/// Compile and run a complete program that must succeed, returning stdout
/// without `__test_` lines.
pub fn run_file_stdout(source: &str) -> String {
    let directory = tempfile::tempdir().unwrap();
    let result = std::process::Command::new(compile_file(directory.path(), source))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Compile and run a complete HTTP program with null stdin. Returns stdout
/// with CRLF shown as `|`, `__test_` lines removed and trailing space trimmed.
pub fn http_program_output(source: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    plenty::compile_file_to_executable_with_options(
        &path,
        &executable,
        None,
        &fixture_compile_options(),
    )
    .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let output = std::process::Command::new(executable)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{source}\nstatus {:?}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .replace("\r\n", "|")
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_owned()
}

/// Remove generated Date fields from wire snapshots; date-specific tests use
/// the unmodified output and validate their count and IMF-fixdate value.
pub fn without_http_dates(text: &str) -> String {
    text.split_inclusive('|')
        .filter(|field| !field.starts_with("Date: "))
        .collect()
}

/// Run `prelude` followed by `main`; see [`http_program_output`].
pub fn assert_http_program(prelude: &str, main: &str, expected: &str) {
    assert_eq!(
        http_program_output(&format!("{prelude}{main}")),
        expected.trim_end()
    );
}

/// Lowercase hexadecimal digits for `data`.
pub fn hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Directory of the test TLS certificates and keys.
pub fn tls_fixtures() -> String {
    format!("{}/tests/fixtures/tls", env!("CARGO_MANIFEST_DIR"))
}

/// Path to the freshly built `plenty` binary.
pub fn plenty_bin() -> &'static str {
    env!("CARGO_BIN_EXE_plenty")
}

/// Whether `symbol` is the entry `plenty_op_<N>` of a runtime operation `N`
/// in `operations`.
pub fn operation_in(symbol: &str, operations: std::ops::Range<u32>) -> bool {
    symbol
        .strip_prefix("plenty_op_")
        .and_then(|number| number.parse().ok())
        .is_some_and(|number| operations.contains(&number))
}

/// Run `command` with `input` on stdin, panicking if it outlives `limit`.
///
/// Tests used to wrap programs in coreutils `timeout`, but the uutils
/// `timeout` on newer CI images rejects arguments that are not UTF-8.
/// Reading output and writing stdin on their own threads keeps either pipe
/// from filling and blocking the child.
pub fn output_within(command: &mut Command, input: &[u8], limit: std::time::Duration) -> Output {
    use std::io::{Read, Write};
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let reader = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            pipe.read_to_end(&mut bytes).unwrap();
            bytes
        })
    };
    let stdout = reader(Box::new(child.stdout.take().unwrap()));
    let stderr = reader(Box::new(child.stderr.take().unwrap()));
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("subprocess timed out after {limit:?}: {command:?}");
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    writer.join().unwrap();
    Output {
        status,
        stdout: stdout.join().unwrap(),
        stderr: stderr.join().unwrap(),
    }
}

/// A native call in the final assembly listing, on either supported ISA.
/// Match instruction fields so symbol names/comments cannot masquerade as calls.
pub fn native_call(line: &str) -> bool {
    let instruction = line.split('#').next().unwrap_or(line);
    let mnemonic = if cfg!(target_arch = "aarch64") {
        "bl"
    } else {
        "call"
    };
    instruction
        .split_whitespace()
        .any(|field| field == mnemonic)
}

/// A branch, jump or return in the final assembly listing, on either
/// supported ISA. A64 calls (`bl`, `blr`) are not branches here.
pub fn native_branch(line: &str) -> bool {
    let Some(mnemonic) = line
        .split('#')
        .next()
        .unwrap_or(line)
        .split_whitespace()
        .nth(1)
    else {
        return false;
    };
    if cfg!(target_arch = "aarch64") {
        matches!(
            mnemonic,
            "b" | "br" | "ret" | "cbz" | "cbnz" | "tbz" | "tbnz"
        ) || mnemonic.starts_with("b.")
    } else {
        mnemonic.starts_with('j') || mnemonic == "ret"
    }
}

/// The listing of `name` in a `--dump asm` file, without its header line. A
/// function that shares another's code lists only that function's symbol;
/// this returns the listing of the code it runs.
pub fn asm_body<'a>(asm: &'a str, name: &str) -> &'a str {
    let header =
        |part: &&str, matches: &dyn Fn(&str) -> bool| part.lines().next().is_some_and(matches);
    let mut body = asm
        .split("==== ")
        .find(|part| header(part, &|line| line.starts_with(&format!("{name} "))))
        .unwrap_or_else(|| panic!("missing assembly for {name}"));
    loop {
        let code = body.split_once('\n').map_or("", |(_, code)| code);
        let Some(symbol) = code.trim_start().strip_prefix("; shares the code of ") else {
            return code;
        };
        let symbol = symbol.lines().next().unwrap().trim();
        let key = format!(" symbol={symbol} ");
        body = asm
            .split("==== ")
            .find(|part| header(part, &|line| line.contains(&key)))
            .unwrap_or_else(|| panic!("missing assembly for {symbol}"));
    }
}
