//! Single-file LLVM backend acceptance tests. Clang is optional for Plenty.
use std::process::Command;

fn compiler() -> Command {
    Command::new(env!("CARGO_BIN_EXE_plenty"))
}

#[test]
fn rejects_other_modes() {
    let output = compiler()
        .args(["--llvm", "--check", "missing.p"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--llvm requires FILE"));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::*;

    const FIB: &str = "def fib(n: i32) -> i32:
    if n < 2:
        return n
    unchecked:
        fib(n - 1) + fib(n - 2)

def main() -> i32:
    fib(8)
";

    #[test]
    fn missing_clang_is_reported_without_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fib.p");
        std::fs::write(&file, FIB).unwrap();
        let output = compiler()
            .env("PATH", dir.path())
            .arg("--llvm")
            .arg(file)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("requires clang on PATH"),
            "{output:?}"
        );
    }

    #[test]
    fn unsupported_instruction_identifies_the_function() {
        // B20: replace this rejection check when LLVM atomics land.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("atomic.p");
        std::fs::write(
            &file,
            "from std.atomic import Atomic, Ordering
def main() -> i32:
    a = Atomic[i32](10)
    a.load(Ordering.Relaxed)
",
        )
        .unwrap();
        let output = compiler().arg("--llvm").arg(file).output().unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("__plenty_fn_main") && error.contains("atomic_load"),
            "{error}"
        );
    }

    #[test]
    fn recursive_exit_status_and_runtime_examples() {
        if Command::new("clang").arg("--version").output().is_err() {
            eprintln!("skipping LLVM execution tests without clang");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fib.p");
        std::fs::write(&file, FIB).unwrap();
        for flags in [&[][..], &["--fast-compile"][..]] {
            let result = compiler()
                .arg("--llvm")
                .args(flags)
                .arg(&file)
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(21), "{result:?}");
        }
        let checked = dir.path().join("checked.p");
        std::fs::write(
            &checked,
            "def add(n: i64) -> Result[i64, OverflowError[i64]]:
    Ok(n + 1)

def main() -> i32:
    match add(9223372036854775807):
        case Err(_):
            42
        case Ok(_):
            1
",
        )
        .unwrap();
        let result = compiler().arg("--llvm").arg(checked).output().unwrap();
        assert_eq!(result.status.code(), Some(42), "{result:?}");
        for example in ["classes", "collections", "callback_registry", "countbytes"] {
            let path = format!("examples/{example}.plenty");
            let exe = dir.path().join(example);
            let mut reference = None;
            for flags in [&[][..], &["--llvm"][..]] {
                let build = compiler()
                    .args(flags)
                    .args(["--compile", &path, "-o"])
                    .arg(&exe)
                    .output()
                    .unwrap();
                assert!(build.status.success(), "{example}: {build:?}");
                let mut run = Command::new(&exe);
                if example == "countbytes" {
                    run.arg(&file);
                }
                let result = run.output().unwrap();
                assert!(result.status.success(), "{example}: {result:?}");
                if let Some(expected) = reference {
                    assert_eq!(result, expected, "{example}");
                }
                reference = Some(result);
            }
        }
    }
}
