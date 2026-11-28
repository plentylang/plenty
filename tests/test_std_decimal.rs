//! Exercise the shipped decimal module in both native compiler profiles.
use std::process::Command;

const PACKAGE: &str = "experiments/packages/decimal";

#[test]
fn numeric_core_and_allocation_contracts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(PACKAGE);
    for path in [
        "plenty.toml",
        "plenty.lock",
        "src/main.plenty",
        "tests/test_decimal.plenty",
    ] {
        let destination = root.join(path);
        std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
        std::fs::copy(package.join(path), destination).unwrap();
    }
    for fast in [true, false] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_plenty"));
        command
            .current_dir(root)
            .env("PLENTY_CACHE_DIR", root.join("cache"))
            .env_remove("PLENTY_TEST_SEED")
            .args(["test", "--locked", "--offline"]);
        if fast {
            command.arg("--fast-compile");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "fast-compile={fast}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let report = String::from_utf8(output.stdout).unwrap();
        assert!(report.contains("test_core_does_not_allocate"), "{report}");
    }
}

#[test]
fn decimal_comparison_and_divisor_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("decimal.plenty");
    for (expression, expected) in [
        ("left == right", "compare()"),
        ("left != right", "compare()"),
        ("decimal.nonzero_int(0)", "NonZero"),
        ("left.div(&right, 2, decimal.Rounding.HalfEven)", "NonZero"),
        ("left.allocate(0)", "Positive"),
    ] {
        std::fs::write(
            &path,
            format!(
                "import std.decimal as decimal\ndef main() -> ():\n    left = decimal.of(10, 1)\n    right = decimal.of(100, 2)\n    _ = {expression}\n"
            ),
        )
        .unwrap();
        let error = plenty::check_file(&path, None).unwrap_err().to_string();
        assert!(error.contains(expected), "{expression}: {error}");
    }
}

#[test]
fn overflow_traps_with_the_decimal_call_site() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let program = dir.path().join("program");
    std::fs::write(
        &path,
        r#"import std.decimal as decimal
def main() -> ():
    value = decimal.parse("99999999999999999999999999999999999999").unwrap()
    _ = value + decimal.from_int(1)
"#,
    )
    .unwrap();
    for optimize in [false, true] {
        plenty::compile_file_to_executable_with_options(
            &path,
            &program,
            None,
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .unwrap();
        let result = Command::new(&program).output().unwrap();
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "{error}");
        assert_eq!(error, "error: main.plenty:4:9: arithmetic overflow\n");
    }
}

#[test]
fn decimal_text_specs_reject_numeric_flags() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("decimal.plenty");
    for (spec, expected) in [("+s", "a sign"), ("=s", "alignment"), (",s", "grouping")] {
        std::fs::write(
            &path,
            format!(
                "import std.decimal as decimal\ndef main() -> ():\n    value = decimal.of(1245, 3)\n    drop(f\"{{value:{spec}}}\")\n"
            ),
        )
        .unwrap();
        let error = plenty::check_file(&path, None).unwrap_err().to_string();
        assert!(
            error.contains("format spec") && error.contains(expected),
            "{spec}: {error}"
        );
    }
}

#[test]
fn decimal_fixed_point_formats_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("decimal.plenty");
    std::fs::write(
        &path,
        r#"import std.decimal as decimal
from std.fmt import FormatError

def fixed(value: &decimal.Decimal) -> Result[str, AllocError]:
    f"{value:.2f}|{value:.2}|{value:.2F}"

def computed(value: &decimal.Decimal, places: i64) -> Result[str, AllocError | FormatError]:
    f"{value:.{places}F}"

def main() -> Result[(), AllocError | FormatError | IoError | ParseError]:
    tie_even = decimal.of(1245, 3)
    tie_odd = decimal.of(1235, 3)
    large = decimal.parse("9999999999999999999.995")?
    maximum = decimal.parse("99999999999999999999999999999999999999")?
    negative = decimal.of(-1, 3)
    places = 2
    print(fixed(&tie_even)?, computed(&tie_odd, places)?)?
    print(f"|{tie_even:>8.2s}|{tie_even:>{8}.{places}s}|{tie_even!s:.2}|"?)?
    match computed(&tie_even, 4097):
        case Err(FormatError.InvalidSpec):
            print("invalid precision")?
        case _:
            print("unexpected result")?
    print(f"{decimal.of(12501, 4):.1f}|{large:,.2f}|{maximum:.2f}"?)?
    print(f"{negative:.2f}|{negative:z.2f}|{decimal.of(20, 0):+#08.0f}"?)?
    print(f"{decimal.of(123450, 2):*>13_.2f}|{decimal.of(0, 38):.40f}"?)?
    Ok(())
"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plenty"))
        .env("PLENTY_CACHE_DIR", dir.path().join("cache"))
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        concat!(
            "1.24|1.24|1.24 1.24\n",
            "|      1.|      1.|1.|\n",
            "invalid precision\n",
            "1.3|10,000,000,000,000,000,000.00|99999999999999999999999999999999999999.00\n",
            "-0.00|0.00|+000020.\n",
            "*****1_234.50|0.0000000000000000000000000000000000000000\n"
        )
    );
}
