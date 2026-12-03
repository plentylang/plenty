use std::path::{Path, PathBuf};
use std::process::Command;

fn compile(directory: &Path, source: &str) -> PathBuf {
    let path = directory.join("main.plenty");
    let executable = directory
        .join("ansi")
        .with_extension(std::env::consts::EXE_EXTENSION);
    std::fs::write(&path, source).unwrap();
    plenty::compile_file_to_executable(&path, &executable, None)
        .unwrap_or_else(|error| panic!("{error}"));
    executable
}

fn command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    for name in ["CLICOLOR_FORCE", "NO_COLOR", "CLICOLOR", "COLORTERM"] {
        command.env_remove(name);
    }
    command
}

fn output(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .replace("\r\n", "\n")
}

#[test]
fn string_interop_and_style_chaining() {
    let directory = tempfile::tempdir().unwrap();
    let executable = compile(
        directory.path(),
        r#"
import std.cli
from std.cli.ansi import ansi, Color, Mode
from std.fmt import FormatError

def owned(text: str) -> str:
    text

def borrowed(text: &str) -> &str:
    text

def viewed(text: &strview) -> i64:
    text.byte_len()

def main() -> Result[(), IoError | AllocError | FormatError]:
    styled = std.cli.ansi("βé", mode=Mode.Always).red().on_blue().bold().bold().blue()
    print(styled)?
    print(f"<{styled}>"?)?
    raw = styled.as_str()
    print(f"|{raw:>3.1}|"?)?
    print(owned(styled.as_str()), *borrowed(&raw), viewed(styled.as_str()))?
    heap_text = ansi("β".repeat(32)?).blue().as_str()
    print(owned(heap_text) == *borrowed(heap_text), heap_text.byte_len())?
    print(styled.clear(), styled.normal().is_plain(), styled.is_plain())?
    print(ansi("x", mode=Mode.Never).color(Color.Blue))?
    print(ansi("x", mode=Mode.Always).italic().dimmed().underline().blink().reverse().hidden().strikethrough().bright_purple().on_bright_cyan())?
    nested = ansi("é\u{1b}[0m🙂\u{1b}[0m", mode=Mode.Always).on_ansi_color(0u8).ansi_color(255u8)
    print(nested.to_string(100)?)?
    print(styled.to_string(18)?.byte_len(), styled.to_string(17).is_err())?
    Ok(())
"#,
    );
    let reset = "\x1b[0m";
    let nested = "\x1b[48;5;0;38;5;255m";
    assert_eq!(
        output(command(&executable).env("NO_COLOR", "1")),
        format!(
            "\x1b[1;44;34mβé{reset}\n<\x1b[1;44;34mβé{reset}>\n|  β|\nβé βé 4\nTrue 64\nβé True False\nx\n\x1b[2;3;4;5;7;8;9;106;95mx{reset}\n{nested}é{reset}{nested}🙂{reset}{nested}{reset}\n18 True\n"
        )
    );
}

#[test]
fn styled_fields_reject_format_specs() {
    for field in ["styled:.6", "styled:>10", "styled!s:.{precision}"] {
        let source = format!(
            r#"
from std.cli.ansi import ansi, Mode
from std.fmt import FormatError

def main() -> Result[(), IoError | AllocError | FormatError]:
    styled = ansi("ready", mode=Mode.Always).blue()
    precision = 6
    print(f"|{{{field}}}|"?)?
    Ok(())
"#
        );
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains("`AnsiText` display does not accept a format spec"),
            "{field}: {error}"
        );
    }
}

#[test]
fn limit_failure_leaves_stream_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let executable = compile(
        directory.path(),
        r#"
import std.fmt
from std.cli.ansi import ansi, Mode
from std.fmt import FormatError

def main() -> Result[(), IoError | FormatError]:
    styled = ansi("é\u{1b}[0m🙂", mode=Mode.Always).blue()
    mut limited = std.fmt.stderr_formatter(24, 1)?
    limited.text(">")?
    match std.fmt.display(styled, &mut limited):
        case Err(FormatError.LimitExceeded):
            print(limited.completed())?
        case _:
            print("expected LimitExceeded")?
    limited.text("later")?
    mut exact = std.fmt.stderr_formatter(24, 1)?
    std.fmt.display(styled, &mut exact)?
    Ok(())
"#,
    );
    let result = command(&executable).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(String::from_utf8_lossy(&result.stdout).trim_end(), "1");
    assert_eq!(
        result.stderr,
        ">later\x1b[34mé\x1b[0m\x1b[34m🙂\x1b[0m".as_bytes()
    );
}

const AUTO: &str = r#"
from std.cli import ansi
from std.fmt import FormatError

def main() -> Result[(), IoError | FormatError]:
    print(ansi("color").truecolor(0u8, 0u8, 255u8).on_truecolor(255u8, 0u8, 0u8))?
    Ok(())
"#;

#[test]
fn redirected_output_and_environment_precedence() {
    let directory = tempfile::tempdir().unwrap();
    let executable = compile(directory.path(), AUTO);
    let fallback = "\x1b[101;34mcolor\x1b[0m\n";
    let rgb = "\x1b[48;2;255;0;0;38;2;0;0;255mcolor\x1b[0m\n";
    assert_eq!(output(&mut command(&executable)), "color\n");
    assert_eq!(output(command(&executable).env("CLICOLOR", "1")), "color\n");
    assert_eq!(
        output(command(&executable).env("CLICOLOR_FORCE", "0")),
        "color\n"
    );
    assert_eq!(
        output(
            command(&executable)
                .env("CLICOLOR_FORCE", "1")
                .env("CLICOLOR", "0")
                .env("NO_COLOR", "")
        ),
        fallback
    );
    for color_term in ["24bit", "truecolor"] {
        assert_eq!(
            output(
                command(&executable)
                    .env("CLICOLOR_FORCE", "1")
                    .env("COLORTERM", color_term)
            ),
            rgb
        );
    }
}

#[cfg(unix)]
#[test]
fn automatic_color_uses_terminal_and_respects_opt_out() {
    let directory = tempfile::tempdir().unwrap();
    let executable = compile(directory.path(), AUTO);
    let result = output(
        command(Path::new("python3"))
            .args([
                "-c",
                r#"
import os
import pty
import subprocess
import sys

for override, expected in [
    ({}, b"\x1b[101;34mcolor\x1b[0m\r\n"),
    ({"CLICOLOR": "0"}, b"color\r\n"),
    ({"NO_COLOR": ""}, b"color\r\n"),
    ({"CLICOLOR_FORCE": "0"}, b"\x1b[101;34mcolor\x1b[0m\r\n"),
]:
    master, slave = pty.openpty()
    try:
        subprocess.run(
            [sys.argv[1]], stdout=slave, timeout=20, check=True,
            env={**os.environ, **override},
        )
        assert os.read(master, 4096) == expected
    finally:
        os.close(slave)
        os.close(master)
"#,
            ])
            .arg(executable),
    );
    assert!(result.is_empty(), "{result}");
}
