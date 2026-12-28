mod support;
use rstest::rstest;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use support::{check_source, compile_source_to_executable};

#[rstest]
#[case("type int = i32\nx: int = 42i32\nx", "i32", "42\n")]
#[case(
    "type int = i64\ndef f(x: int) -> Result[int, OverflowError[int]]:\n    Ok(x + 1)\ndef main() -> Result[(), IoError | OverflowError[int]]:\n    value: i64 = f(41)?\n    print(value)?\n    Ok(())",
    "i64",
    "42\n"
)]
#[case(
    "type int = i32\ndef f(x: int) -> Result[int, OverflowError[int]]:\n    Ok(x + int(1))\ndef main() -> Result[(), IoError | OverflowError[int]]:\n    value: i32 = f(int(41))?\n    print(value)?\n    Ok(())",
    "i32",
    "42\n"
)]
#[case(
    "x: Count = 42u16\ntype Count = Word\ntype Word = u16\nx",
    "u16",
    "42\n"
)]
#[case(
    "def f(x: Count) -> Count:\n    x\ntype Count = u8\nf(42u8)",
    "u8",
    "42\n"
)]
#[case("type Byte = u8\nByte.wrapping_from(257)", "u8", "1\n")]
#[case("Count(42)\ntype Count = u16", "u16", "42\n")]
#[case("type Count = i32\nCount = 42i32\nx: Count = Count\nx", "i32", "42\n")]
#[case("type Signed = i64\nSigned(-2i8)", "i64", "-2\n")]
#[case(
    "type Flag = bool\ndef yes() -> Flag:\n    True\nyes()",
    "bool",
    "True\n"
)]
#[case(
    "type Text = str\ndef greet() -> Text:\n    return 'hello'\ngreet()",
    "str",
    "hello\n"
)]
#[case("type Done = ()\ndef done() -> Done:\n    return\ndone()", "()", "")]
#[case(
    "type First = Done\ntype Done = ()\ndef done() -> First:\n    pass\ndone()",
    "()",
    ""
)]
#[case(
    "type Count = u32\nmut x: Count = 1u32\nx = Count(42)\nx",
    "u32",
    "42\n"
)]
#[case(
    "type Metres = i64\ntype Seconds = i64\ndef main() -> Result[(), IoError | OverflowError[Metres]]:\n    x: Metres = 20\n    y: Seconds = 22\n    value: i64 = x + y\n    print(value)?\n    Ok(())",
    "i64",
    "42\n"
)]
#[case(
    "type Count = i32\ndef f() -> Count:\n    local: Count = 42i32\n    return local\nf()",
    "i32",
    "42\n"
)]
fn aliases_are_transparent(#[case] source: &str, #[case] ty: &str, #[case] expected: &str) {
    if source.lines().any(|line| line.starts_with("def main(")) {
        support::assert_stdout(source, expected);
    } else {
        support::assert_value(source, ty, expected);
    }
}

#[rstest]
#[case("x: int = 1", "unknown type `int`")]
#[case("def f(x: int) -> i64:\n    x", "unknown type `int`")]
#[case("int(42)", "unknown function `int`")]
#[case("42int", "invalid integer suffix")]
#[case("type int = i32\nx: int = 42i64", "expected i32, got i64")]
#[case("type int = i32\n42int", "invalid integer suffix")]
#[case("type A = Missing", "unknown type `Missing`")]
#[case("type A = A", "cyclic type alias")]
#[case("type A = B\ntype B = C\ntype C = A", "cyclic type alias")]
#[case("type A = i64\ntype A = i32", "already defined")]
#[case("type i64 = i32", "cannot redefine builtin")]
#[case("type str = u8", "cannot redefine builtin")]
#[case("type print = i32", "cannot redefine builtin")]
#[case(
    "type X = i32\ndef X() -> i32:\n    0i32",
    "conflicts with a type alias"
)]
#[case(
    "def X() -> i32:\n    0i32\ntype X = i32",
    "conflicts with a type alias"
)]
#[case(
    "def main() -> ():\n    x: Local = 1\n    type Local = i64",
    "unknown type `Local`"
)]
#[case(
    "def main() -> ():\n    if True:\n        type Local = i32\n    x: Local = 1",
    "unknown type `Local`"
)]
#[case("def main() -> ():\n    type A = Missing", "unknown type `Missing`")]
#[case("def main() -> ():\n    type A = i64\n    type A = u8", "conflicts")]
#[case("def main() -> ():\n    type i64 = i32", "conflicts")]
#[case("def main() -> ():\n    type A = List[Missing]", "unknown type")]
#[case(
    "def main() -> ():\n    import std.math as m\n    import std.math as m",
    "conflicts"
)]
#[case(
    "def main() -> ():\n    if True:\n        from std.math import max as bigger\n    drop(bigger(1, 2))",
    "unknown function"
)]
#[case(
    "def main() -> ():\n    drop(bigger(1, 2))\n    from std.math import max as bigger",
    "unknown function"
)]
#[case(
    "def main() -> ():\n    type UnitAlias = ()\n    UnitAlias()",
    "only numeric types support cast syntax"
)]
#[case("type A i32", "expected `=`")]
#[case("type A = 32", "expected a type")]
#[case("type A = i32 + i64", "end of the type alias declaration")]
#[case("type Done = ()\nx: Done = 42", "expected (), got i64")]
#[case(
    "type Text = str\nText('hello')",
    "only numeric types support cast syntax"
)]
#[case("type Done = ()\nDone()", "only numeric types support cast syntax")]
fn invalid_aliases_are_diagnosed(#[case] source: &str, #[case] expected: &str) {
    let error = check_source(source).unwrap_err().to_string();
    assert!(
        error.contains(expected),
        "expected {expected:?}, got {error:?}"
    );
    assert!(
        error.chars().next().unwrap().is_ascii_digit(),
        "missing source position: {error}"
    );
}

#[test]
fn long_forward_alias_chains_do_not_require_recursive_resolution() {
    let mut source = (0..10_000)
        .map(|i| format!("type T{i} = T{}\n", i + 1))
        .collect::<String>();
    source.push_str("type T10000 = u8\nx: T0 = 42u8\nx");
    support::assert_value(&source, "u8", "42\n");
}

#[test]
fn native_aliases_have_the_same_abi_and_cast_behavior_as_their_targets() {
    let source = "type int = i32\ntype Byte = u8\ntype Count = int\ntype Text = str\ntype Flag = bool\ntype Done = ()\ndef bump(x: Count) -> Result[int, OverflowError[int]]:\n    if x < 0i32:\n        return Ok(int(0))\n    Ok(x + 1i32)\ndef done() -> Done:\n    return\ndef message() -> Text:\n    return 'hello'\ndef yes() -> Flag:\n    True\ndef main() -> Result[(), IoError | OverflowError[Count]]:\n    done()\n    print(bump(int(41))?)?\n    print(Byte.wrapping_from(257))?\n    print(message())?\n    print(yes())?\n    Ok(())";
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = std::env::temp_dir().join(format!(
        "plenty-alias-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let file = base.with_extension("plenty");
    let executable = base.with_extension("exe");
    std::fs::write(&file, support::program(source)).unwrap();
    let run_output = Command::new(env!("CARGO_BIN_EXE_plenty"))
        .arg(&file)
        .output();
    let compiled = compile_source_to_executable(source, &executable);
    let native = compiled
        .as_ref()
        .ok()
        .map(|_| Command::new(&executable).output());
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(executable);
    compiled.unwrap();
    let run_output = run_output.unwrap();
    let native = native.unwrap().unwrap();
    assert!(run_output.status.success());
    assert!(native.status.success());
    assert_eq!(run_output.stdout, b"42\n1\nhello\nTrue\n");
    assert_eq!(native.stdout, run_output.stdout);
}

#[test]
fn block_declarations_follow_source_order_and_specialize() {
    support::assert_stdout(
        r#"
def identity[T](value: T) -> T:
    type Local = T
    result: Local = value
    result

def main() -> Result[(), IoError]:
    x = 1
    import std.math as math
    if x == 1:
        type Word = u8
        from std.math import max as pick
        value: Word = Word(42)
        print(identity(value), pick(x, 2))?
    else:
        type Word = i32
        from std.math import min as pick
        print(Word(0), pick(x, 2))?
    for i in range(2):
        import std.math
        type Number = i64
        n: Number = std.math.max(i, x)
        print(math.min(identity(n), 1))?
    Ok(())
"#,
        "42 2\n1\n1\n",
    );
}

#[test]
fn discarded_scopes_do_not_add_dependencies() {
    check_source("if const target.pointer_width == 32:\n    def unused() -> ():\n        import missing\ndef main() -> ():\n    if const target.pointer_width == 32:\n        import missing\n    else:\n        import std.math as m\n    drop(m.min(1, 2))").unwrap();
}

#[test]
fn local_alias_expansion_is_bounded() {
    let mut source = String::from("def main() -> ():\n    type T0 = i64\n");
    for i in 1..30 {
        source.push_str(&format!("    type T{i} = (T{0}, T{0})\n", i - 1));
    }
    let error = check_source(&source).unwrap_err().to_string();
    assert!(error.contains("implementation limit"), "{error}");
}

/// Issue #1127: a list of views must not outlive the list its views borrow.
#[test]
fn an_alias_cannot_smuggle_views_into_a_list() {
    let source = "\
class View:
    data: &list[i64]
type Views = list[View]
def keep(views: &mut Views, view: View) -> Result[(), AllocError]:
    views.append(view)
def leak(views: &mut Views) -> Result[(), AllocError]:
    owner = [11, 22, 33]?
    keep(views, View(&owner))
def main() -> Result[(), AllocError | IoError]:
    mut views: Views = []?
    leak(&mut views)?
    for n in views[0].data:
        print(*n)?
    Ok(())
";
    let error = check_source(source).unwrap_err().to_string();
    assert!(
        error.starts_with("3:14: view classes cannot be stored in collections"),
        "{error}"
    );
}

/// The alias is blamed, not a use of it or a generic declaration it applies.
#[test]
fn invalid_storage_is_reported_at_the_alias() {
    let users = [
        "",
        "class User:\n    held: Alias\n",
        "enum User:\n    One(Alias)\n",
        "type User = Option[Alias]\n",
        "def user(x: Alias) -> ():\n    pass\n",
    ];
    let view = "class View:\n    data: &i64\n";
    let generic = "\
class Cell[T]:
    held: T
class Tag[T]:
    n: i64
enum Packet[T]:
    One(T)
class Cursor[T]:
    data: &T
";
    // The marked type is the one that breaks a rule.
    for target in [
        "^list[View]",
        "dict[i64, ^list[View]]",
        "^dict[i64, View]",
        "^Box[View]",
        "Option[^Box[View]]",
        "^tuple[i64, View]",
        "^Result[i64, View]",
        "^Option[Option[View]]",
        "(^View | i64)",
        "Cell[^View]",
        "Tag[^View]",
        "Packet[^View]",
        "list[Cell[^View]]",
        "^list[Cursor[i64]]",
        "Callable[[^list[View]], i64]",
        "&^list[View]",
    ] {
        let marker = target.find('^').unwrap();
        let alias = format!("type Alias = {}\n", target.replace('^', ""));
        for user in users {
            // No reference may be an enum payload, whatever it refers to.
            if target.starts_with('&') && user.starts_with("enum") {
                continue;
            }
            for source in [
                format!("{alias}{user}{view}{generic}"),
                format!("{view}{generic}{user}{alias}"),
                format!("{view}{alias}{user}{generic}"),
            ] {
                let line = source.lines().position(|l| l == alias.trim_end()).unwrap() + 1;
                let at = format!("{line}:{}: ", "type Alias = ".len() + marker + 1);
                let source = format!("{source}def main() -> ():\n    pass\n");
                let error = check_source(&source).unwrap_err().to_string();
                assert!(error.starts_with(&at), "expected {at}{error}\n{source}");
            }
        }
    }
}

/// An importer that never names the alias sees the error where it is declared.
#[test]
fn invalid_storage_is_reported_in_the_declaring_module() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("api.plenty"),
        "type Views = list[View]\nclass View:\n    data: &i64\n",
    )
    .unwrap();
    let main = dir.path().join("main.plenty");
    std::fs::write(&main, "import api\ndef main() -> ():\n    pass\n").unwrap();
    let error = plenty::check_file(&main, None).unwrap_err().to_string();
    assert!(error.contains("api.plenty:1:14: "), "{error}");
    assert!(
        error.contains("view classes cannot be stored in collections"),
        "{error}"
    );
}
