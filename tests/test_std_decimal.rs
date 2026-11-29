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
fn invalid_places_traps_name_the_public_decimal_method() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let program = dir.path().join("program");
    let mut source = String::from(
        r#"import std.decimal as decimal
def main() -> ():
    arguments = args().unwrap()
    places = i64.parse(&arguments[2]).unwrap()
    divisor = decimal.nonzero_int(2)
    match arguments[1]:
"#,
    );
    let mut cases = Vec::new();
    for (operation, operands) in [
        ("quantize", ""),
        ("mul_quantize", "&2d, "),
        ("fma", "&2d, &1d, "),
        ("div", "&divisor, "),
    ] {
        for suffix in ["", "_with_status"] {
            let method = format!("{operation}{suffix}");
            source.push_str(&format!(
                "        case \"{method}\":\n            _ = 3d.{method}({operands}places, decimal.Rounding.HalfEven)\n"
            ));
            cases.push((method, source.lines().count()));
        }
    }
    source.push_str("        case _:\n            pass\n");
    std::fs::write(&path, source).unwrap();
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
        for (method, line) in &cases {
            for places in ["-1", "39"] {
                let result = Command::new(&program)
                    .args([method.as_str(), places])
                    .output()
                    .unwrap();
                assert!(!result.status.success());
                let error = String::from_utf8_lossy(&result.stderr);
                assert!(error.contains(&format!("main.plenty:{line}:")), "{error}");
                assert!(
                    error.contains(&format!("Decimal.{method}: places is outside 0..38")),
                    "{error}"
                );
            }
        }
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

#[test]
fn decimal_key_views_reject_automatic_equality() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.plenty");
    for (short, long) in [("short", "long"), ("(1, short)", "(1, long)")] {
        for (left, right) in [
            ("left.keys()", "right.keys()"),
            ("left.keys()", "members"),
            ("members", "left.keys()"),
        ] {
            for op in ["==", "!="] {
                let expression = format!("{left} {op} {right}");
                std::fs::write(
                    &path,
                    format!(
                        r#"import std.decimal as decimal
def main() -> Result[(), AllocError]:
    short = decimal.of(10, 1)
    long = decimal.of(100, 2)
    left = {{{short}: 1}}?
    right = {{{long}: 1}}?
    members = {{{long}}}?
    _ = {expression}
    Ok(())
"#
                    ),
                )
                .unwrap();
                let error = plenty::check_file(&path, None).unwrap_err().to_string();
                assert!(
                    error.contains("automatic equality is disabled") && error.contains("Decimal"),
                    "key {short}: {expression}: {error}"
                );
            }
        }
    }
}

#[test]
fn decimal_collection_keys_use_numeric_identity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.plenty");
    std::fs::write(
        &path,
        r#"import std.decimal as decimal
from std.decimal import Decimal
from std.test import check, TestError

@copy
class Key:
    amount: Decimal

@copy
enum Item:
    Amount(Key)
    Other(Key)

def main() -> Result[(), AllocError | IoError | ParseError | TestError]:
    short = decimal.of(10, 1)
    long = decimal.of(100, 2)
    mut totals = dict[Decimal, i64]()?
    totals.insert(short, 1)?
    for i in range(2, 256):
        totals.insert(decimal.from_int(i), i)?
    totals.insert(long, 8)?
    check(len(totals) == 255, "replacement count")?
    check(long in totals, "dictionary membership")?
    check(long in totals.keys(), "key view membership")?
    equivalent = {long}?
    check(equivalent.issubset(totals.keys()), "set subset of key view")?
    check(totals.keys().issuperset(&equivalent), "key view superset of set")?
    check(not totals.keys().isdisjoint(&equivalent), "key view overlaps set")?
    check(totals[long] == 8, "replacement value")?
    for key in totals.keys():
        check(key.scale() == 1, "original key scale")?
        break
    check(totals.pop(long).unwrap() == 8, "removal value")?
    check(short not in totals, "removed key")?
    mut amounts = set[Decimal]()?
    amounts.add(decimal.of(0, 38))?
    amounts.add(decimal.from_int(0))?
    amounts.add(short)?
    amounts.add(long)?
    amounts.add(-long)?
    check(len(amounts) == 3, "set deduplication")?
    check(decimal.of(0, 10) in amounts, "scaled zero")?
    check(-short in amounts, "negative equivalent")?
    check(decimal.from_int(10) not in amounts, "distinct numeric member")?
    large = decimal.parse("1234567890123456789.123456789012345678")?
    scaled = decimal.parse("1234567890123456789.1234567890123456780")?
    mut nested = dict[(i64, Item), i64]()?
    nested.insert((2, Item.Amount(Key(large))), 4)?
    check(nested[(2, Item.Amount(Key(scaled)))] == 4, "nested projection")?
    check((2, Item.Other(Key(scaled))) not in nested, "variant identity")?
    check((3, Item.Amount(Key(scaled))) not in nested, "tuple identity")?
    print("numeric keys ok")?
    Ok(())
"#,
    )
    .unwrap();
    for fast in [true, false] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_plenty"));
        command.env("PLENTY_CACHE_DIR", dir.path().join("cache"));
        if fast {
            command.arg("--fast-compile");
        }
        let output = command.arg(&path).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"numeric keys ok\n");
    }
}

#[test]
fn decimal_suffix_preserves_exact_values_and_scale() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    // The only decimal mention in this source is inside an f-string.
    std::fs::write(
        &path,
        "def main() -> ():\n    print(f\"{19.990d}\".unwrap()).unwrap()\n",
    )
    .unwrap();
    let exe = dir.path().join("program");
    plenty::compile_file_to_executable(&path, &exe, None).unwrap();
    assert_eq!(Command::new(&exe).output().unwrap().stdout, b"19.990\n");

    std::fs::write(
        &path,
        r#"from std.decimal import Decimal as Price
const PRICE: Price = 19.990d
const REFUND: Price = -PRICE
def total(value: Price = 1.50d) -> Price:
    value + PRICE
def main() -> ():
    print(PRICE).unwrap()
    print(REFUND).unwrap()
    print(total()).unwrap()
    print(.2500e+1d + 1d).unwrap()
    print(9999999999999999999_9999999999999999999d).unwrap()
    print(-0.00d).unwrap()
    print(0e999999999999999999999d).unwrap()
    print(1e-38d).unwrap()
"#,
    )
    .unwrap();
    for optimize in [false, true] {
        plenty::compile_file_to_executable_with_options(
            &path,
            &exe,
            None,
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .unwrap();
        let output = Command::new(&exe).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"19.990\n-19.990\n21.490\n3.500\n99999999999999999999999999999999999999\n0.00\n0\n0.00000000000000000000000000000000000001\n");
    }
}

#[test]
fn decimal_suffix_reports_invalid_literals_at_the_token() {
    for (literal, message) in [
        ("100000000000000000000000000000000000000d", "out of range"),
        ("1e38d", "out of range"),
        ("0e-39d", "out of range"),
        ("1.0e-38d", "out of range"),
        ("1e+d", "invalid decimal literal"),
        ("1._2d", "invalid decimal separator"),
        ("1e_1d", "invalid decimal separator"),
    ] {
        let source = format!("def main() -> ():\n    _ = {literal}\n");
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains("2:9:") && error.contains(message),
            "{literal}: {error}"
        );
    }
}

#[test]
fn decimal_pattern_diagnostics_distinguish_valid_and_invalid_literals() {
    let decimal_pattern =
        "decimal literal patterns are unsupported; use `value.compare(&amount) == Order.Equal`";
    for (subject, pattern, expected) in [
        ("19.99d", "19.99d", decimal_pattern),
        ("1", "1d", decimal_pattern),
        ("0d", "-.5e1d", decimal_pattern),
        ("0d", "1e+d", "invalid decimal literal"),
        ("0d", "1e38d", "decimal literal out of range"),
        ("1", "1.0", "a pattern cannot be a float"),
    ] {
        let source = format!(
            "def main() -> ():\n    match {subject}:\n        case {pattern}:\n            pass\n        case _:\n            pass\n"
        );
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains("3:14:") && error.contains(expected),
            "{pattern}: {error}"
        );
    }
    plenty::check_source("def main() -> ():\n    match 13:\n        case 0xd:\n            pass\n        case _:\n            pass\n").unwrap();
}
