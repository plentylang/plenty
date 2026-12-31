//! A rejected storage type names its own cause (issue #10): eligibility is
//! unchanged, only the explanation differs.
mod support;
use rstest::rstest;
use support::check_source;

const UNRESOLVED: &str =
    "a closure signature does not name a concrete environment, so it cannot be stored in";
const COUNT: &str =
    "def count(n: i64) -> Generator[i64]:\n    for i in range(n):\n        yield i\n";

fn main_body(body: &str) -> String {
    format!("{COUNT}def main() -> Result[(), AllocError | IoError]:\n{body}    Ok(())\n")
}

#[rstest]
#[case::annotated_list(
    "def make_jobs(n: i64) -> Result[list[Closure[[], i64]], AllocError]:\n    callback = def [n]() -> i64:\n        n\n    [callback]\ndef main() -> ():\n    pass\n",
    "collections"
)]
#[case::annotated_dictionary_value(
    "def main() -> Result[(), AllocError | IoError]:\n    x: dict[str, OnceClosure[[], i64]] = {}?\n    Ok(())\n",
    "collections"
)]
#[case::class_field(
    "class C:\n    field: Closure[[], i64]\ndef main() -> ():\n    pass\n",
    "class fields"
)]
#[case::enum_payload(
    "enum E:\n    A(Closure[[], i64])\ndef main() -> ():\n    pass\n",
    "enum payloads"
)]
#[case::generic_argument(
    "class Owner[T]:\n    value: T\ndef main() -> ():\n    x: Option[Owner[Closure[[], i64]]] = Nothing\n",
    "generic data"
)]
fn unresolved_closure_signatures_explain_the_missing_environment(
    #[case] source: &str,
    #[case] place: &str,
) {
    let error = check_source(source).unwrap_err().to_string();
    assert!(error.contains(&format!("{UNRESOLVED} {place};")), "{error}");
    assert!(error.contains("bounded by Callable"), "{error}");
    assert!(!error.contains("generator"), "{error}");
}

#[rstest]
#[case::list("    fs = [f]?\n", "collections")]
#[case::dictionary("    fs = {\"a\": f}?\n", "collections")]
#[case::tuple("    pair = (f, 1)\n", "tuples")]
#[case::boxed("    b = Box(f)?\n", "a box")]
fn borrowed_captures_are_not_reported_as_generators(#[case] store: &str, #[case] place: &str) {
    let source = main_body(&format!(
        "    values = [1, 2, 3]?\n    f = def [&values](i: i64) -> i64:\n        values[i]\n{store}"
    ));
    let error = check_source(&source).unwrap_err().to_string();
    let expected = format!("closures with borrowed captures cannot be stored in {place}");
    assert!(error.contains(&expected), "{error}");
}

#[rstest]
#[case::generator_display("    xs = [count(2)]?\n", "generators cannot be stored in collections")]
#[case::generator_in_sum(
    "    xs: list[Option[Generator[i64]]] = []?\n",
    "generators cannot be stored in collections"
)]
#[case::generator_box(
    "    b: Option[Box[Generator[i64]]] = Nothing\n",
    "generators cannot be stored in a box"
)]
#[case::captured_generator(
    "    source = count(2)\n    job = def once [mut source]() -> i64:\n        0\n    jobs = [job]?\n",
    "closures that capture generators cannot be stored in collections"
)]
#[case::reference_display(
    "    a = [1]?\n    d = {1: &a}?\n",
    "references cannot be stored in collections"
)]
#[case::reference_tuple(
    "    pair: Option[tuple[&i64, i64]] = Nothing\n",
    "references cannot be stored in tuples"
)]
fn other_rejected_storage_names_its_cause(#[case] body: &str, #[case] expected: &str) {
    let error = check_source(&main_body(body)).unwrap_err().to_string();
    assert!(error.contains(expected), "{error}");
}

#[test]
fn declarations_name_references_and_generators_separately() {
    for (source, expected) in [
        (
            "class C:\n    field: &i64\nclass Owner:\n    view: C",
            "view classes cannot be stored in class fields",
        ),
        (
            "class C:\n    field: Generator[i64]",
            "generators cannot be stored in class fields",
        ),
        (
            "@copy\nenum E:\n    A(&i64)",
            "references cannot be stored in enum payloads",
        ),
        (
            "enum E:\n    A(Generator[i64])",
            "generators cannot be stored in enum payloads",
        ),
    ] {
        let error = check_source(source).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn owned_resolved_environments_remain_storable() {
    let source = main_body(
        "    n = 2\n    f = def [n]() -> i64:\n        n\n    fs = [f]?\n    pair = (fs, 1)\n",
    );
    check_source(&source).unwrap();
}

/// An enum that held a view inside a sum outlived the list the
/// view borrows.
#[test]
fn an_enum_payload_cannot_smuggle_a_view_out_of_its_owner() {
    let view = "class View:\n    data: &list[i64]\n";
    let slot = "enum Slot:\n    One(View | i64)\n";
    let rest = "\
def peek(slot: &Slot) -> Result[(), IoError]:
    match slot:
        case Slot.One(inner):
            match inner:
                case View(data):
                    print(data)?
                case _:
                    pass
    Ok(())
def make() -> Result[Slot, AllocError]:
    owner = [11, 22, 33]?
    Ok(Slot.One(View(&owner)))
def main() -> Result[(), AllocError | IoError]:
    slot = make()?
    other = [77, 88, 99]?
    peek(&slot)?
    print(other)?
    Ok(())
";
    for (source, line) in [
        (format!("{view}{slot}{rest}"), 4),
        (format!("{slot}{view}{rest}"), 2),
    ] {
        let error = check_source(&source).unwrap_err().to_string();
        let expected = format!("{line}:9: anonymous sum members must be storable owned types");
        assert!(error.starts_with(&expected), "{error}");
    }
}

/// Matching the view inside such a payload panicked.
#[test]
fn matching_a_view_inside_an_invalid_payload_is_an_error() {
    let source = "\
class View:
    data: &list[i64]
enum Slot:
    One(View | i64)
def main() -> Result[(), AllocError]:
    xs = [1, 2, 3]?
    slot = Slot.One(View(&xs))
    match slot:
        case Slot.One(View(view)):
            for n in view.data:
                pass
        case _:
            pass
    Ok(())
";
    let error = check_source(source).unwrap_err().to_string();
    assert!(
        error.starts_with("4:9: anonymous sum members must be storable owned types"),
        "{error}"
    );
}

/// The payload is blamed at the type that breaks a rule, as a class field is.
#[test]
fn invalid_payloads_are_reported_where_the_type_is_written() {
    let nominals = "\
class View:
    data: &i64
class Cell[T]:
    held: T
enum Packet[T]:
    One(T)
";
    // The marked type is the one that breaks a rule.
    for (payload, reason) in [
        ("^View", "view classes cannot be stored in "),
        ("^Option[View]", "an Option or Result carrying a reference"),
        ("^Generator[i64]", "generators cannot be stored in "),
        (
            "^list[View]",
            "view classes cannot be stored in collections",
        ),
        ("Box[^View | i64]", "anonymous sum members"),
        ("list[^View | i64]", "anonymous sum members"),
        ("Option[^View | i64]", "anonymous sum members"),
        ("Cell[^View | i64]", "anonymous sum members"),
        ("Packet[^View | i64]", "anonymous sum members"),
        (
            "^SendError[View]",
            "references cannot be stored in enum payloads",
        ),
        ("Callable[[^View | i64], i64]", "anonymous sum members"),
        (
            "Callable[[^list[View]], i64]",
            "view classes cannot be stored in collections",
        ),
        (
            "Callable[[], ^list[View]]",
            "view classes cannot be stored in collections",
        ),
        (
            "BoxedCallable[[^Box[View]], i64]",
            "view classes cannot be stored in a box",
        ),
    ] {
        let marker = payload.find('^').unwrap();
        let written = payload.replace('^', "");
        // A field may be rejected for the whole type or for the part.
        for (declaration, column, reason) in [
            (format!("class User:\n    held: {written}\n"), 11, ""),
            (format!("enum User:\n    One({written})\n"), 9, reason),
            (
                format!(
                    "enum User[T]:\n    One({written}, T)\ndef f(u: &User[i64]) -> ():\n    ()\n"
                ),
                9,
                reason,
            ),
        ] {
            for (source, line) in [
                (format!("{declaration}{nominals}"), 2),
                (format!("{nominals}{declaration}"), 8),
            ] {
                let source = format!("{source}def main() -> ():\n    pass\n");
                let error = check_source(&source).unwrap_err().to_string();
                let expected = format!("{line}:{}: {reason}", column + marker);
                assert!(
                    error.starts_with(&expected),
                    "expected {expected}, got {error}\n{source}"
                );
            }
        }
    }
}

/// A signature names types without storing them.
#[test]
fn payloads_may_name_views_in_signatures() {
    check_source(
        "\
enum Reader:
    Apply(Callable[[View], i64])
    Find(Callable[[&list[i64]], Option[View]])
class View:
    data: &list[i64]
def first(view: View) -> i64:
    data = view.data
    data[0]
def main() -> Result[(), AllocError | IoError]:
    xs = [1, 2, 3]?
    match Reader.Apply(first):
        case Reader.Apply(read):
            print(read(View(&xs)))?
        case _:
            pass
    Ok(())
",
    )
    .unwrap();
}

/// A class that held a view inside a sum outlived the list the view borrows.
/// The generic view was missed in either order, because its instance is
/// always defined after the class that first names it.
#[test]
fn a_class_field_cannot_smuggle_a_view_out_of_its_owner() {
    let rest = "\
def make() -> Result[SLOT, AllocError]:
    owner = [11, 22, 33]?
    Ok(SLOT(VIEW(&owner)))
def main() -> Result[(), AllocError | IoError]:
    slot = make()?
    other = [77, 88, 99]?
    match &slot.one:
        case View(data):
            print(data)?
        case _:
            pass
    print(other)?
    Ok(())
";
    let plain = "class View:\n    data: &list[i64]\n";
    let generic = "class View[T]:\n    data: &list[T]\n";
    for (view, slot, used, field) in [
        (plain, "Slot", "Slot", "View"),
        (generic, "Slot", "Slot", "View[i64]"),
        (plain, "Slot[T]", "Slot[i64]", "View"),
        (generic, "Slot[T]", "Slot[i64]", "View[T]"),
    ] {
        let slot = format!(
            "class {slot}:\n    one: {field} | i64\n    def __init__(self, v: {field}) -> ():\n        self.one = v\n"
        );
        let rest = rest
            .replace("SLOT", used)
            .replace("VIEW", &field.replace("[T]", "[i64]"));
        for (source, line) in [
            (format!("{view}{slot}{rest}"), 4),
            (format!("{slot}{view}{rest}"), 2),
        ] {
            let error = check_source(&source).unwrap_err().to_string();
            let expected = format!("{line}:10: anonymous sum members must be storable owned types");
            assert!(error.starts_with(&expected), "{error}\n{source}");
        }
    }
}

/// Enums and aliases that hold such a class blame its field.
#[test]
fn an_invalid_field_is_reported_through_its_holders() {
    let view = "class View:\n    data: &i64\n";
    let slot = "class Slot:\n    one: View | i64\n    def __init__(self, v: View) -> ():\n        self.one = v\n";
    for holder in ["enum User:\n    One(Slot)\n", "type User = list[Slot]\n"] {
        for parts in [
            [view, slot, holder],
            [view, holder, slot],
            [slot, view, holder],
            [slot, holder, view],
            [holder, view, slot],
            [holder, slot, view],
        ] {
            let declarations = parts.concat();
            let before = &declarations[..declarations.find("    one:").unwrap()];
            let line = before.lines().count() + 1;
            let source = format!("{declarations}def main() -> ():\n    pass\n");
            let error = check_source(&source).unwrap_err().to_string();
            let expected = format!("{line}:10: anonymous sum members must be storable owned types");
            assert!(error.starts_with(&expected), "{error}\n{source}");
        }
    }
}

/// A field that is itself a reference, slice view or owned value of a type
/// declared later stays legal, and its class works as a view.
#[test]
fn borrowed_fields_may_name_types_declared_later() {
    let nominals = "\
class Plain:
    n: i64
";
    let users = "\
class Window:
    rows: &[Plain]
    def __init__(self, rows: &[Plain]) -> ():
        self.rows = rows
class Pick:
    one: &(Plain | i64)
class Sum:
    one: Plain | i64
    def __init__(self, n: i64) -> ():
        self.one = Plain(n)
class Editor[T]:
    data: &mut T
";
    let main = "\
def main() -> Result[(), AllocError | IoError]:
    rows = [Plain(1), Plain(2)]?
    print(len(Window(&rows).rows))?
    sum = Sum(3)
    pick = Pick(&sum.one)
    match pick.one:
        case Plain(n):
            print(n)?
        case _:
            pass
    mut plain = Plain(4)
    mut editor = Editor(&mut plain)
    editor.data.n = 5
    print(plain.n)?
    Ok(())
";
    for source in [
        format!("{nominals}{users}{main}"),
        format!("{users}{main}{nominals}"),
    ] {
        support::assert_stdout(&source, "2\n3\n5\n");
    }
}
