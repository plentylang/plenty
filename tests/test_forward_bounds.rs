//! `KeyType` and `CopyType` bounds on generic data whose argument reaches a
//! type still being defined (issue #1132). `test_type_laws` covers which
//! arguments each kind of declaration admits; these tests cover diagnostics,
//! recursion and use.
mod support;
use support::{check_source, run};

const TYPES: &str = "\
class Key[K: KeyType]:
    table: dict[K, i64]
@copy
class Copied[K: CopyType]:
    value: K
@copy
class KeyTag[K: KeyType]:
    x: i64
@copy
class CopyTag[K: CopyType]:
    x: i64
@copy
class Cell[T]:
    value: T
@copy
enum Packet[T]:
    One(Cell[T])
@copy
enum Wrap[T]:
    One(T)
@copy
enum Nest[T]:
    One(Wrap[T])
class Ratio:
    x: f64
";

fn check(declaration: &str) -> Result<(), String> {
    check_source(&format!(
        "{declaration}\n{TYPES}def main() -> ():\n    pass\n"
    ))
    .map(drop)
    .map_err(|error| error.to_string())
}

fn rejects(declaration: &str, expected: &str) {
    let error = check(declaration).expect_err(declaration);
    assert!(error.contains(expected), "{declaration}: {error}");
}

#[test]
fn unused_aliases_reject_invalid_arguments_where_they_are_written() {
    for (declaration, expected) in [
        (
            "type A = Key[Packet[Ratio]]",
            "1:10: Packet[Ratio] does not satisfy KeyType; Packet[Ratio] -> variant One payload 1 -> field value -> field x: f64 is not a supported key type",
        ),
        (
            "type A = Copied[Packet[Ratio]]",
            "1:10: Packet[Ratio] does not satisfy CopyType: it moves on ordinary use",
        ),
        // `Nest` holds only enums, whose own definitions say whether they copy.
        (
            "type A = CopyTag[Nest[list[i64]]]",
            "1:10: Nest[list[i64]] does not satisfy CopyType: it moves on ordinary use",
        ),
        (
            "type A = list[Option[KeyTag[Packet[f64]]]]",
            "1:22: Packet[f64] does not satisfy KeyType; Packet[f64] -> variant One payload 1 -> field value: f64",
        ),
        (
            "type A = B\ntype B = KeyTag[C]\ntype C = Packet[f64]",
            "2:10: Packet[f64] does not satisfy KeyType",
        ),
        (
            "class A[T]:\n    held: KeyTag[Packet[T]]\ntype B = A[f64]",
            "2:11: Packet[f64] does not satisfy KeyType",
        ),
    ] {
        rejects(declaration, expected);
    }
}

#[test]
fn a_type_may_satisfy_the_bound_of_its_own_field() {
    for declaration in [
        "class Node:\n    tag: KeyTag[Node]",
        "@copy\nclass Node:\n    tag: CopyTag[Node]",
        "class Left:\n    tag: KeyTag[Right]\nclass Right:\n    tag: KeyTag[Left]",
    ] {
        if let Err(error) = check(declaration) {
            panic!("{declaration}: {error}");
        }
    }
    rejects(
        "class Node:\n    held: Key[Node]",
        "2:11: Node does not satisfy KeyType; Node -> field held -> field table: dict[Node, i64] is not a supported key type",
    );
    rejects(
        "class Node:\n    next: Box[Node]\n    tag: KeyTag[Node]",
        "3:10: Node does not satisfy KeyType; Node -> field next: Box[Node] is not a supported key type",
    );
    rejects(
        "@copy\nclass Node:\n    held: Copied[Node]",
        "`Node` contains itself and would have infinite size",
    );
    rejects(
        "class Grow[K: KeyType]:\n    a: Box[Grow[Packet[K]]]\n    b: Box[Grow[Cell[K]]]\ntype A = Grow[i64]",
        "type `Grow` expands without end",
    );
}

/// The bound is the cause of an error inside the generic declaration.
#[test]
fn the_bound_is_reported_before_the_declaration_it_guards() {
    rejects(
        "class Table[K: CopyType]:\n    keys: set[K]\ntype A = Table[Packet[Ratio]]",
        "3:10: Packet[Ratio] does not satisfy CopyType",
    );
}

#[test]
fn std_bounds_are_reported_in_the_users_code() {
    let source = |argument: &str| {
        format!(
            "import std.alloc\nimport std.collections\ntype A = std.collections.Counter[{argument}]\ntype B = std.alloc.StaticSet[{argument}, 4]"
        )
    };
    check(&source("Packet[i64]")).unwrap();
    rejects(
        &source("Packet[Ratio]"),
        "3:10: Packet[Ratio] does not satisfy KeyType; Packet[Ratio] -> variant One payload 1 -> field value -> field x: f64",
    );
}

#[test]
fn aliased_instances_run() {
    let output = run("\
type Table = Lookup[Shape[i64]]
type Pair = Twice[Shape[i64]]
class Lookup[K: KeyType]:
    table: dict[K, i64]
class Twice[T: CopyType]:
    value: T
    def both(self) -> tuple[T, T]:
        (self.value, self.value)
@copy
enum Shape[T]:
    Dot(Point[T])
@copy
class Point[T]:
    x: T
def main() -> Result[(), AllocError | IoError]:
    lookup: Table = Lookup({Shape[i64].Dot(Point(1)): 10, Shape[i64].Dot(Point(2)): 20}?)
    pair: Pair = Twice(Shape[i64].Dot(Point(2)))
    first, second = pair.both()
    print(lookup.table[&first])?
    print(first == second)?
    Ok(())
");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "20\nTrue\n");
}
