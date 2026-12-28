//! `dict`, `set` and `KeyView` keys that name a type declared later, or one
//! still being defined (issue #1126). `test_type_laws` covers which keys each
//! kind of declaration admits; these tests cover diagnostics and use.
mod support;
use support::{check_source, run};

const TYPES: &str = "\
enum Choice:
    One
    Two(i64)
class Point:
    x: i64
class Ratio:
    x: f64
enum Packet[T]:
    One(T)
class Window:
    source: &i64
";

fn check(declaration: &str) -> Result<(), String> {
    check_source(&format!(
        "{declaration}\n{TYPES}def main() -> ():\n    pass\n"
    ))
    .map(drop)
    .map_err(|error| error.to_string())
}

#[test]
fn unused_aliases_reject_invalid_keys_where_they_are_written() {
    for (declaration, expected) in [
        (
            "type A = dict[Ratio, i64]",
            "1:10: dictionary keys must satisfy KeyType; Ratio -> field x: f64 is not a supported key type",
        ),
        (
            "type A = set[Packet[Ratio]]",
            "1:10: set elements must satisfy KeyType; Packet[Ratio] -> variant One payload 1 -> field x: f64",
        ),
        (
            "type A = list[Option[dict[Point, set[Ratio]]]]",
            "1:34: set elements must satisfy KeyType; Ratio -> field x: f64",
        ),
        (
            "type A = Callable[[set[Ratio]], i64]",
            "1:20: set elements must satisfy KeyType; Ratio -> field x: f64",
        ),
        (
            "type A = set[Window]",
            "1:10: set elements must satisfy KeyType; Window -> field source: &i64",
        ),
        (
            "type A = KeyView[Ratio]",
            "1:10: KeyView requires a hashable key type; Ratio -> field x: f64",
        ),
        (
            "type A = B\ntype B = set[C]\ntype C = Ratio",
            "2:10: set elements must satisfy KeyType; Ratio -> field x: f64",
        ),
        (
            "class A:\n    held: set[A]",
            "2:11: set elements must satisfy KeyType; A -> field held: set[A] is not a supported key type",
        ),
    ] {
        let error = check(declaration).unwrap_err();
        assert!(error.contains(expected), "{declaration}: {error}");
    }
}

#[test]
fn key_views_and_boxed_protocols_accept_later_keys() {
    for declaration in [
        "type A = KeyView[Choice]",
        "type A = B\ntype B = dict[C, C]\ntype C = Point",
        "protocol P:\n    def f(self, x: dict[Choice, i64]) -> set[Point]:\n        pass\ntype A = Box[P]",
    ] {
        if let Err(error) = check(declaration) {
            panic!("{declaration}: {error}");
        }
    }
}

/// A key rejected inside a std definition is reported at the use.
#[test]
fn std_definitions_report_the_use_that_chose_the_key() {
    let import = "import std.cache.lru\n";
    let alias = |key| format!("{import}type A = std.cache.lru.LruCache[{key}, i64]");
    check(&alias("Packet[Point]")).unwrap();
    let error = check(&alias("Ratio")).unwrap_err();
    assert!(error.contains("2:10: cannot instantiate"), "{error}");
    assert!(
        error.contains("dictionary keys must satisfy KeyType"),
        "{error}"
    );
}

#[test]
fn aliased_collections_use_later_keys() {
    let output = run("\
type Table = dict[Choice, i64]
type Points = set[Point]
class Point:
    x: i64
enum Choice:
    One
    Two(i64)
def lookup(table: &Table, key: Choice) -> i64:
    match table.get(&key):
        case Some(value):
            value
        case Nothing:
            0
def main() -> Result[(), AllocError | IoError]:
    table: Table = {Choice.One: 10, Choice.Two(3): 20}?
    points: Points = {Point(1), Point(2), Point(1)}?
    print(lookup(&table, Choice.Two(3)))?
    print(lookup(&table, Choice.Two(4)))?
    print(len(points))?
    Ok(())
");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "20\n0\n2\n");
}

#[test]
fn aliases_name_keys_of_other_modules() {
    let dir = tempfile::tempdir().unwrap();
    let api = dir.path().join("api.plenty");
    let main = dir.path().join("main.plenty");
    let source = "pub type Table = dict[Key, i64]\npub enum Key:\n    One\npub class Ratio:\n    pub x: f64\n";
    std::fs::write(&api, source).unwrap();
    std::fs::write(
        &main,
        "import api\ntype Keys = set[api.Key]\ndef f(a: &api.Table, b: &Keys) -> ():\n    pass\ndef main() -> ():\n    pass\n",
    )
    .unwrap();
    if let Err(error) = plenty::check_file(&main, None) {
        panic!("{error}");
    }
    std::fs::write(&api, format!("{source}pub type Bad = set[Ratio]\n")).unwrap();
    let error = plenty::check_file(&main, None).unwrap_err().to_string();
    assert!(error.contains("api.plenty:6:16: set elements"), "{error}");
}
