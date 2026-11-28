//! C fixtures validate actual ABI calls, not just interface parsing.

mod support;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use support::assert_success as success;

fn fixture(root: &Path, shared: bool) -> PathBuf {
    fixture_source(root, shared, include_str!("fixtures/ffi.c"))
}

fn fixture_source(root: &Path, shared: bool, code: &str) -> PathBuf {
    let source = root.join("fixture.c");
    std::fs::write(&source, code).unwrap();
    let object = root.join("fixture.o");
    success(
        Command::new("cc")
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-fPIC", "-c"])
            .arg(source)
            .arg("-o")
            .arg(&object)
            .output()
            .unwrap(),
    );
    let library = root.join(if shared {
        "libfixture.so"
    } else {
        "libfixture.a"
    });
    if shared {
        success(
            Command::new("cc")
                .arg("-shared")
                .arg(object)
                .arg("-o")
                .arg(&library)
                .output()
                .unwrap(),
        );
    } else {
        success(
            Command::new("ar")
                .arg("rcs")
                .arg(&library)
                .arg(object)
                .output()
                .unwrap(),
        );
    }
    library
}

fn run(root: &Path, source: &str, library: PathBuf) -> Output {
    run_with_optimization(root, source, library, false)
}

fn run_with_optimization(root: &Path, source: &str, library: PathBuf, optimize: bool) -> Output {
    let path = root.join("main.plenty");
    std::fs::write(&path, source).unwrap();
    let executable = root.join("program");
    let options = plenty::CompileOptions {
        optimize,
        link_args: vec![library.into_os_string()],
        ..Default::default()
    };
    plenty::compile_file_to_executable_with_options(&path, &executable, None, &options).unwrap();
    let output = if std::env::var_os("PLENTY_TEST_VALGRIND").is_some() {
        Command::new("valgrind")
            .args([
                "--quiet",
                "--error-exitcode=99",
                "--leak-check=full",
                "--errors-for-leak-kinds=definite,indirect,possible",
            ])
            .arg(executable)
            .output()
            .unwrap()
    } else {
        Command::new(executable).output().unwrap()
    };
    success(output)
}

const RAW: &str = r#"
pub opaque Token
pub extern def narrow(a: i8, b: u8, c: i16, d: u16, e: i32, f: u32, g: i64, h: u64) -> i64 = "fixture_narrow"
pub extern def small(value: i8) -> i8 = "fixture_small"
pub extern def unsigned(value: u64) -> u64 = "fixture_unsigned"
pub extern def real(a: f32, b: f64) -> f64 = "fixture_real"
pub extern def single(value: f32) -> f32 = "fixture_single"
pub extern def token() -> Token = "fixture_token"
pub extern def value(token: Token) -> i64 = "fixture_value"
pub extern def reset() -> () = "fixture_reset"
"#;

#[test]
fn numeric_strided_views_borrow_scalars_without_exposing_slot_padding() {
    for shared in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let library = fixture(temp.path(), shared);
        std::fs::write(temp.path().join("native.plentyi"), r#"
pub extern def scale(input: &list[f64] as strided, output: &mut list[f64] as strided) -> f64 = "fixture_strided"
pub extern def narrow(input: &mut list[i8] as strided) -> i64 = "fixture_strided_i8"
"#).unwrap();
        let output = run(
            temp.path(),
            r#"
import native
def main() -> Result[(), AllocError | IoError]:
    source = [1.5, -2.0, 3.5]?
    mut target = [0.0, 0.0, 0.0]?
    print(native.scale(&source, &mut target), source, target)?
    empty: list[f64] = []?
    mut empty_out: list[f64] = []?
    print(native.scale(&empty, &mut empty_out))?
    mut small = [127i8, -128i8, 1i8]?
    print(native.narrow(&mut small), small, i64(small[0]))?
    Ok(())
"#,
            library,
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "3.0 [1.5, -2.0, 3.5] [3.0, -4.0, 7.0]\n0.0\n0 [-7, -7, -7] -7\n"
        );
    }
}

#[test]
fn strided_numeric_subviews_lend_only_the_selected_rows() {
    for shared in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let library = fixture(temp.path(), shared);
        std::fs::write(
            temp.path().join("native.plentyi"),
            r#"pub extern def scale(input: &[f64] as strided, output: &mut [f64] as strided) -> f64 = "fixture_strided"
pub extern def narrow(input: &mut [i8] as strided) -> i64 = "fixture_strided_i8"
"#,
        )
        .unwrap();
        let output = run(
            temp.path(),
            r#"
import native

def scale(input: &[f64], output: &mut [f64]) -> f64:
    native.scale(input, output)

def main() -> Result[(), AllocError | IoError]:
    mut values = [9.0, -2.0, 3.5, 0.0, 0.0, 8.0]?
    split = 3
    print(scale(&values[1:split], &mut values[split:5]), values)?
    print(scale(&values[6:], &mut values[:0]))?
    mut small = [127i8, -128i8, 1i8, 64i8]?
    print(native.narrow(&mut small[1:3]), small)?
    Ok(())
"#,
            library,
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "1.5 [9.0, -2.0, 3.5, -4.0, 7.0, 8.0]\n0.0\n-127 [127, -7, -7, 64]\n"
        );
    }
}

#[test]
fn strided_byte_views_accept_literal_buffer_list_and_subviews() {
    for shared in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let library = fixture(temp.path(), shared);
        std::fs::write(
            temp.path().join("native.plentyi"),
            r#"pub extern def sum(value: &[u8] as strided) -> u64 = "fixture_strided_bytes"
pub extern def fill(value: &mut [u8] as strided) -> i64 = "fixture_strided_i8"
"#,
        )
        .unwrap();
        let output = run(
            temp.path(),
            r#"
import native
import std.bytes

def forwarded(value: &[u8]) -> u64:
    native.sum(value)

def main() -> Result[(), AllocError | IoError]:
    mut buffer = std.bytes.from_bytes(b"a\0b")?
    values = [97u8, 0u8, 98u8]?
    print(native.sum(b"a\0b"), native.sum(&buffer), native.sum(&values))?
    print(native.sum(&buffer[1:]), native.sum(&values[1:]), forwarded(&values[:2]))?
    print(native.sum(b""), native.sum(&buffer[99:]), native.sum(&values[2:1]))?
    print(native.sum(&std.bytes.from_bytes(b"hi")?))?
    print(native.fill(&mut buffer[1:2]), native.sum(&buffer))?
    Ok(())
"#,
            library,
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "195 195 195\n98 98 97\n0 0 0\n209\n0 444\n"
        );
    }
}

#[test]
fn strided_adapters_reject_non_numeric_elements_and_overlapping_loans() {
    for ty in ["str", "bool", "list[i64]", "Option[i64]"] {
        for view in [
            format!("&list[{ty}]"),
            format!("&[{ty}]"),
            format!("&mut [{ty}]"),
        ] {
            rejected(
                &format!("pub extern def call(values: {view} as strided) -> () = \"call\"\n"),
                "import native\ndef main() -> ():\n    pass\n",
                "no supported C ABI",
            );
        }
    }
    rejected(
        "pub extern def call(a: &[f64] as strided, b: &mut [f64] as strided) -> () = \"call\"\n",
        "import native\ndef main() -> Result[(), AllocError]:\n    mut xs = [1.0, 2.0, 3.0]?\n    native.call(&xs[:2], &mut xs[1:])\n    Ok(())\n",
        "borrow",
    );
    rejected(
        "pub extern def call(a: &list[f64] as strided, b: &mut list[f64] as strided) -> () = \"call\"\n",
        "import native\ndef main() -> Result[(), AllocError]:\n    mut xs = [1.0]?\n    native.call(&xs, &mut xs)\n    Ok(())\n",
        "borrow",
    );
}

#[test]
fn scalar_and_opaque_calls_link_statically_and_dynamically() {
    for shared in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let library = fixture(temp.path(), shared);
        std::fs::write(temp.path().join("native.plentyi"), RAW).unwrap();
        let output = run(
            temp.path(),
            r#"
import native
def main() -> Result[(), IoError]:
    native.reset()
    print(native.narrow(-2, 250, -300, 65000, -70000, 4000000000, -9, 42))?
    print(native.small(-127))?
    print(native.unsigned(18446744073709551615u64))?
    print(native.real(1.5f32, 2.25))?
    print(native.single(3.5))?
    token = native.token()
    print(token.is_null())?
    print(native.Token.null().is_null())?
    print(native.value(token))?
    Ok(())
"#,
            library,
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "3999994981\n-127\n18446744073709551615\n3.75\n3.5\nFalse\nTrue\n42\n"
        );
    }
}

fn rejected(interface: &str, source: &str, message: &str) {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("native.plentyi"), interface).unwrap();
    let source_path = temp.path().join("main.plenty");
    std::fs::write(&source_path, source).unwrap();
    let error = plenty::check_file(&source_path, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains(message), "expected {message:?}, got {error}");
}

#[test]
fn declarations_are_explicit_and_private_layouts_do_not_cross_c() {
    let main = "import native\ndef main() -> ():\n    pass\n";
    rejected(
        "extern def first(x: i32) -> i32 = \"same\"\nextern def second(x: f64) -> i32 = \"same\"\n",
        main,
        "conflicting C signatures",
    );
    for ty in ["str", "list[i64]", "Option[i64]", "&str", "&mut list[u8]"] {
        rejected(
            &format!("extern def bad(value: {ty}) -> () = \"fixture_bad\"\n"),
            main,
            "no supported C ABI",
        );
    }
    rejected(
        "extern def bad[T](value: T) -> T = \"bad\"\n",
        main,
        "cannot be generic",
    );
    rejected(
        "extern def bad() -> () = \"plenty_release\"\n",
        main,
        "reserved",
    );
    rejected(
        "opaque Secret\npub extern def leak() -> Secret = \"leak\"\n",
        main,
        "public signature exposes private type",
    );
    rejected(
        "extern def hidden() -> i64 = \"hidden\"\n",
        "import native\ndef main() -> i64:\n    native.hidden()\n",
        "private",
    );
    rejected(
        "pub opaque A\npub opaque B\npub extern def use(value: A) -> () = \"use\"\n",
        "import native\ndef main() -> ():\n    native.use(native.B.null())\n",
        "expected",
    );
    let error =
        plenty::check_source("extern def call() -> () = \"call\"\ndef main() -> ():\n    pass\n")
            .unwrap_err()
            .to_string();
    assert!(error.contains("trusted .plentyi"), "{error}");
}

#[test]
fn ambiguous_source_and_interface_modules_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    for name in ["native.plenty", "native.plentyi"] {
        std::fs::write(temp.path().join(name), "").unwrap();
    }
    let main = temp.path().join("main.plenty");
    std::fs::write(&main, "import native\ndef main() -> ():\n    pass\n").unwrap();
    assert!(
        plenty::check_file(&main, None)
            .unwrap_err()
            .to_string()
            .contains("ambiguous module")
    );
}

fn adapters(root: &Path) {
    std::fs::write(
        root.join("native.plentyi"),
        include_str!("fixtures/ffi.plentyi"),
    )
    .unwrap();
}

fn visible(output: Output) -> String {
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn borrowed_scalar_outputs_and_text_adapters_match_c() {
    let temp = tempfile::tempdir().unwrap();
    let library = fixture(temp.path(), false);
    adapters(temp.path());
    let output = run(
        temp.path(),
        r#"
import native
def main() -> Result[(), AllocError | CStrError | IoError]:
    mut a = 0i8
    mut b = 0u16
    mut c = 0.0f32
    mut d = 0.0f64
    mut e = 0i64
    native.outputs(&mut a, &mut b, &mut c, &mut d, &mut e)
    print(a)?
    print(b)?
    print(c)?
    print(d)?
    print(native.read(&e))?
    text = "é\0A"
    print(native.byte_count(&text))?
    empty = ""
    print(native.byte_count(&empty))?
    character = text[0]
    print(native.byte_count(&character))?
    short = text.slice(0, 3)?
    print(native.byte_count(&short))?
    print(str.repr(native.strings(&character, &empty)).unwrap())?
    good = "é"
    print(str.repr(native.strings(&good, &empty)).unwrap())?
    print(str.repr(native.strings(&good, &text)).unwrap())?
    print(str.repr(native.strings(&text, &good)).unwrap())?
    native.string_void(&good)?
    print(native.text_calls())?
    print(native.string_float(&good)?)?
    print(native.pointer_value(&good)?)?
    Ok(())
"#,
        library,
    );
    assert_eq!(
        visible(output),
        "-128\n65535\n1.5\n-2.25\n-9223372036854775808\n429\n0\n364\n429\nResult[u64, CStrError].Ok(2)\nResult[u64, CStrError].Ok(2)\nResult[u64, CStrError].Err(CStrError.EmbeddedNul)\nResult[u64, CStrError].Err(CStrError.EmbeddedNul)\n4\n2.5\n42"
    );
}

#[test]
fn owned_foreign_handles_drop_on_success_failure_and_transfer() {
    let temp = tempfile::tempdir().unwrap();
    let library = fixture(temp.path(), true);
    adapters(temp.path());
    let output = run(
        temp.path(),
        r#"
import native
def main() -> Result[(), native.NativeError | native.Resource | CStrError | IoError]:
    mut first = native.create(0)?
    first.set(17)
    print(first.value())?
    moved = first
    print(native.live())?
    drop(moved)
    print(native.live())?
    drop(native.create(1))
    drop(native.create(2))
    print(native.live())?
    drop(native.acquire_pair(2))
    invalid = "bad\0text"
    drop(native.convert_owned(native.create(0)?, &invalid))
    print(native.live())?
    match native.transfer(native.create(0)?, 1):
        case Ok(_):
            print("unexpected")?
        case Err(owner):
            print(owner.value())?
    print(native.live())?
    native.transfer(native.create(0)?, 0)?
    print(native.live())?
    drop(native.consume(native.create(0)?, 1))
    native.consume(native.create(0)?, 0)?
    print(native.live())?
    Ok(())
"#,
        library,
    );
    assert_eq!(visible(output), "17\n1\n0\n0\n0\n42\n0\n0\n0");
}

#[test]
fn acquire_pair_adds_fresh_values_and_releases_owners_in_both_modes() {
    for shared in [false, true] {
        for optimize in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let library = fixture(temp.path(), shared);
            adapters(temp.path());
            let output = run_with_optimization(
                temp.path(),
                r#"
import native
def main() -> Result[(), native.NativeError | IoError]:
    native.acquire_pair(0)?
    print(native.live())?
    print(native.acquire_pair(2).is_err(), native.live())?
    Ok(())
"#,
                library,
                optimize,
            );
            assert_eq!(
                visible(output),
                "84\n0\nTrue 0",
                "shared={shared}, optimize={optimize}"
            );
        }
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn c_string_allocation_failure_reclaims_earlier_buffers_and_skips_c_call() {
    for (budget, optimize) in
        (0..=2).flat_map(|budget| [false, true].map(|optimize| (budget, optimize)))
    {
        let temp = tempfile::tempdir().unwrap();
        let library = fixture(temp.path(), false);
        adapters(temp.path());
        let source = format!(
            r#"
import native
def main() -> Result[(), AllocError | native.NativeError | IoError]:
    a = "hello"
    b = "é"
    print("__test_fail_allocations_after_{budget}__")?
    result = native.strings(&a, &b)
    print("__test_restore_allocations__")?
    print(str.repr(result).unwrap())?
    print(native.text_calls())?
    print("__test_fail_allocations_after_0__")?
    owner = native.create(0)
    print("__test_restore_allocations__")?
    drop(owner)
    print(native.opened())?
    print(native.live())?
    print("__test_begin_no_allocations__")?
    count = native.byte_count(&a)
    print("__test_end_no_allocations__")?
    print(count)?
    owned = native.create(0)?
    print("__test_fail_allocations_after_0__")?
    converted = native.convert_owned(owned, &a)
    print("__test_restore_allocations__")?
    print(str.repr(converted).unwrap())?
    print(native.live())?
    Ok(())
"#
        );
        let actual = visible(run_with_optimization(
            temp.path(),
            &source,
            library,
            optimize,
        ));
        let result = if budget == 2 {
            "Result[u64, CStrError].Ok(7)\n1"
        } else {
            "Result[u64, CStrError].Err(CStrError.Allocation(AllocError.OutOfMemory))\n0"
        };
        // Constructing the owner needs no allocation, so the handle opens and closes.
        assert_eq!(
            actual,
            format!(
                "{result}\n1\n0\n532\nResult[(), CStrError].Err(CStrError.Allocation(AllocError.OutOfMemory))\n0"
            ),
            "budget={budget}, optimize={optimize}"
        );
    }
}

#[test]
fn adapters_reject_invalid_types_and_preserve_borrow_rules() {
    let main = "import native\ndef main() -> ():\n    pass\n";
    rejected(
        "extern def bad(text: &str as c_string) -> i64 = \"bad\"\n",
        main,
        "Result[T, CStrError]",
    );
    rejected(
        "extern def bad(text: &mut str as utf8) -> i64 = \"bad\"\n",
        main,
        "text adapters require &str",
    );
    rejected(
        "extern def bad(text: &str as bytes) -> i64 = \"bad\"\n",
        main,
        "expected utf8, c_string, c_strings, errno or strided",
    );
    rejected(
        "pub extern def write(a: &mut i64, b: &i64) -> () = \"write_both\"\n",
        "import native\ndef main() -> ():\n    mut n = 1\n    native.write(&mut n, &n)\n",
        "borrow",
    );
    rejected(
        include_str!("fixtures/ffi.plentyi"),
        "import native\ndef main() -> ():\n    source = native.create(0).unwrap()\n    moved = source\n    print(source.value()).unwrap()\n",
        "moved",
    );
    rejected(
        include_str!("fixtures/ffi.plentyi"),
        "import native\ndef main() -> ():\n    source = native.create(0).unwrap()\n    copy(source).unwrap()\n",
        "cannot be copied",
    );
}

#[test]
fn packed_string_vectors_and_errno_capture_preserve_native_abi() {
    for shared in [false, true] {
        for optimize in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let library = fixture(temp.path(), shared);
            std::fs::write(temp.path().join("native.plentyi"), r#"
@thread_safe
pub extern def vector(values: &list[str] as c_strings, tail: &str as c_string) -> Result[u64, CStrError] = "fixture_c_strings"
@thread_safe
pub extern def capture(error: &mut i32 as errno, text: &str as c_string, code: i32) -> Result[i32, CStrError] = "fixture_errno_text"
"#).unwrap();
            let output = run_with_optimization(
                temp.path(),
                r#"
import native
def main() -> Result[(), AllocError | CStrError | IoError]:
    values = ["", "é", "longer than inline"]?
    empty: list[str] = []?
    tail = "z"
    print(native.vector(&values, &tail)?, native.vector(&empty, &tail)?, values)?
    mut error = 999i32
    print(native.capture(&mut error, &tail, 42i32)?, error)?
    blank = ""
    print(native.capture(&mut error, &blank, 73i32)?, error)?
    bad = "a\0b"
    print(native.capture(&mut error, &bad, 5i32).is_err(), error)?
    bad_values = ["valid", "a\0b"]?
    print(native.vector(&bad_values, &tail).is_err(), bad_values)?
    Ok(())
"#,
                library,
                optimize,
            );
            assert_eq!(
                visible(output),
                "321 1 [\"\", \"é\", \"longer than inline\"]\n-1 42\n0 73\nTrue 73\nTrue [\"valid\", \"a\\0b\"]",
                "shared={shared}, optimize={optimize}"
            );
        }
    }
}

#[test]
fn errno_and_vector_adapters_reject_invalid_shapes() {
    let main = "import native\ndef main() -> ():\n    pass\n";
    for ty in ["&i32", "&mut i64", "i32", "&mut list[i32]"] {
        rejected(
            &format!("extern def bad(error: {ty} as errno) -> i32 = \"bad\"\n"),
            main,
            "no supported C ABI",
        );
    }
    for ty in ["&mut list[str]", "list[str]", "&list[i64]", "&str"] {
        rejected(
            &format!(
                "extern def bad(values: {ty} as c_strings) -> Result[i32, CStrError] = \"bad\"\n"
            ),
            main,
            "no supported C ABI",
        );
    }
    rejected(
        "extern def bad(a: &mut i32 as errno, b: &mut i32 as errno) -> () = \"bad\"\n",
        main,
        "only one errno",
    );
    rejected(
        "extern def bad(values: &list[str] as c_strings) -> i32 = \"bad\"\n",
        main,
        "Result[T, CStrError]",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn packed_vector_allocation_failure_rolls_back_and_keeps_errno_output() {
    for budget in 0..=2 {
        for optimize in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let library = fixture(temp.path(), false);
            std::fs::write(temp.path().join("native.plentyi"), r#"
pub extern def vector(values: &list[str] as c_strings, tail: &str as c_string, error: &mut i32 as errno) -> Result[u64, CStrError] = "fixture_c_strings"
"#).unwrap();
            let source = format!(
                r#"
import native
def main() -> Result[(), AllocError | IoError]:
    values = ["one", "é"]?
    tail = "last"
    mut error = 999i32
    print("__test_fail_allocations_after_{budget}__")?
    value = native.vector(&values, &tail, &mut error)
    print("__test_restore_allocations__")?
    print(value.is_ok(), values)?
    if value.is_err():
        print(error)?
    Ok(())
"#
            );
            let output = visible(run_with_optimization(
                temp.path(),
                &source,
                library,
                optimize,
            ));
            assert_eq!(
                output,
                if budget == 2 {
                    "True [\"one\", \"é\"]"
                } else {
                    "False [\"one\", \"é\"]\n999"
                }
            );
        }
    }
}

#[test]
fn errno_capture_is_thread_local_and_keeps_worker_certification() {
    let temp = tempfile::tempdir().unwrap();
    let library = fixture(temp.path(), false);
    std::fs::write(temp.path().join("native.plentyi"), r#"
@thread_safe
pub extern def capture(text: &str as c_string, code: i32, error: &mut i32 as errno) -> Result[i32, CStrError] = "fixture_errno_text"
"#).unwrap();
    let source = r#"
import native
def work(code: i32) -> Result[bool, CStrError]:
    text = "worker"
    mut error = 0i32
    for _ in range(1000):
        if native.capture(&text, code, &mut error)? != -1i32 or error != code:
            return Ok(False)
    Ok(True)
def main() -> Result[(), AllocError | CStrError | IoError | SpawnError[()]]:
    with spawn(work, 42i32).drop_job()? as a, spawn(work, 73i32).drop_job()? as b:
        print(a.join()?, b.join()?)?
    Ok(())
"#;
    assert_eq!(visible(run(temp.path(), source, library)), "True True");
    rejected(
        "pub extern def capture(error: &mut i32 as errno) -> i32 = \"getpid\"\n",
        "import native\ndef worker() -> i32:\n    mut error = 0i32\n    native.capture(&mut error)\ndef main() -> Result[(), SpawnError[()]]:\n    with spawn(worker).drop_job()? as task:\n        drop(task.join())\n    Ok(())\n",
        "thread",
    );
}

#[test]
fn errno_snapshot_precedes_every_post_call_helper_in_native_ir() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("native.plentyi"), "pub extern def capture(text: &str as c_string, code: i32, error: &mut i32 as errno) -> Result[i32, CStrError] = \"fixture_errno_text\"\n").unwrap();
    let input = temp.path().join("main.plenty");
    std::fs::write(&input, "import native\ndef main() -> Result[(), CStrError]:\n    text = \"hello\"\n    mut error = 0i32\n    drop(native.capture(&text, 42i32, &mut error)?)\n    Ok(())\n").unwrap();
    for optimize in [false, true] {
        let dump = plenty::dump_file(
            &input,
            None,
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
            &plenty::DumpOptions {
                stages: vec![plenty::DumpStage::Clif, plenty::DumpStage::ClifOpt],
                ..Default::default()
            },
        )
        .unwrap();
        for (name, text) in dump.files {
            if !name.starts_with("clif") {
                continue;
            }
            let mut found = false;
            for section in text.split("==== ") {
                let Some(native) = section
                    .lines()
                    .find(|line| line.contains("fixture_errno_text"))
                else {
                    continue;
                };
                let Some(errno) = section
                    .lines()
                    .find(|line| line.contains("plenty_ffi_errno"))
                else {
                    continue;
                };
                let native_id = native.split('=').next().unwrap().trim();
                let errno_id = errno.split('=').next().unwrap().trim();
                let calls: Vec<_> = section
                    .lines()
                    .filter(|line| line.contains(" call "))
                    .collect();
                if let Some(index) = calls
                    .iter()
                    .position(|line| line.contains(&format!("call {native_id}(")))
                {
                    assert!(
                        calls[index + 1].contains(&format!("call {errno_id}(")),
                        "errno is not the first call after native return: {section}"
                    );
                    found = true;
                }
            }
            assert!(found, "missing native errno call in {name}: {text}");
        }
    }
}

#[test]
fn errno_supports_void_scalar_and_function_address_calls_without_buffers() {
    let temp = tempfile::tempdir().unwrap();
    let library = fixture(temp.path(), false);
    std::fs::write(
        temp.path().join("native.plentyi"),
        r#"
pub opaque Function
pub extern def address() -> Function = "fixture_errno_address"
pub extern def direct(code: i32, error: &mut i32 as errno) -> () = "fixture_errno_void"
pub extern def indirect(target: Function, error: &mut i32 as errno, code: i32) -> () = target
"#,
    )
    .unwrap();
    for optimize in [false, true] {
        assert_eq!(
            visible(run_with_optimization(
                temp.path(),
                r#"
import native
def main() -> Result[(), IoError]:
    mut error = 0i32
    native.direct(42i32, &mut error)
    print(error)?
    native.indirect(native.address(), &mut error, 73i32)
    print(error)?
    Ok(())
"#,
                library.clone(),
                optimize
            )),
            "42\n73"
        );
    }
}

// A GUI package deliberately cannot link a runtime-checks archive. Exercise
// its real Plenty commit path against a deterministic changed-text producer.
#[cfg(feature = "runtime-checks")]
#[test]
fn egui_text_edit_keeps_original_at_every_allocation_failure() {
    let temp = tempfile::tempdir().unwrap();
    let library = fixture_source(
        temp.path(),
        false,
        r#"
#include <stdint.h>
#include <stddef.h>
uint32_t pleg_v1_reject_edit(uint64_t token, uint32_t status) { (void)token; return status; }
uint32_t pleg_v1_text_edit(uint64_t token, uint64_t id, const uint8_t *p, size_t len, int64_t *count) {
    (void)token; (void)p; (void)len;
    *count = id == 0 ? 0 : id == 1 ? -2 : 48;
    return 1;
}
uint32_t pleg_v1_copy_edit(uint64_t token, uint8_t *p, size_t len, size_t stride) {
    (void)token;
    for (size_t i = 0; i < len; i++) p[i * stride] = 'x';
    return 0;
}
"#,
    );
    for optimized in [false, true] {
        let lines = visible(run_with_optimization(
            temp.path(),
            r#"
import std.gui.immediate.egui as egui

def main() -> Result[(), AllocError | IoError]:
    mut original = "é"
    ui = egui.Ui(1u64)
    match ui.text_edit(1u64, &mut original):
        case Err(egui.EguiError.NativeFailure):
            print(original)?
        case _:
            print("bad negative length accepted")?
    print(ui.text_edit(0u64, &mut original).is_ok(), len(original))?
    for budget in range(16):
        mut text = "original-é猫"
        marker = f"__test_fail_allocations_after_{budget}__"?
        print(marker)?
        result = egui.Ui(1u64).text_edit(2u64, &mut text)
        print("__test_restore_allocations__")?
        match result:
            case Err(egui.EguiError.OutOfMemory):
                print(text)?
            case Ok(True):
                print(text)?
                return Ok(())
            case _:
                print("unexpected status")?
    Ok(())
"#,
            library.clone(),
            optimized,
        ));
        let mut all = lines.lines();
        assert_eq!(all.next(), Some("é"));
        assert_eq!(all.next(), Some("True 0"));
        let mut lines: Vec<_> = all.collect();
        assert_eq!(lines.pop(), Some("x".repeat(48).as_str()));
        assert!(
            lines.len() >= 2 && lines.iter().all(|&s| s == "original-é猫"),
            "{lines:?}"
        );
    }
}
