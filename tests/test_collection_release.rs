//! Dropping, clearing and overwriting collections whose entries own nothing,
//! next to ones whose entries do. Each owner must be released exactly once:
//! the `Res` destructor prints, and under `--all-features` the
//! allocation-checks runtime also checks every block at exit.
mod support;
use rstest::rstest;
use support::assert_visible_stdout as native;

const TYPES: &str = r#"
enum Color:
    Red
    Green
    Blue
enum Shape:
    Dot
    Line(i64, i64)
    Tinted(Color)
class Point:
    x: i64
    y: Option[f64]
class Res:
    name: str
    def __del__(self) -> ():
        print("drop", self.name).unwrap()
enum Slot:
    Empty
    Number(i64)
    Held(Res)
enum Outer:
    Flat(Color, i64)
    Nested(Slot)
    Both(i64, Slot)
class Half:
    tag: Option[i64]
    slot: Slot
"#;

/// Every element layout that owns nothing, including inline payloads, in each
/// way a list releases its elements.
#[rstest]
#[case::i8("i8", "i8(i)")]
#[case::i64("i64", "i")]
#[case::color("Color", "Color.Blue")]
#[case::option("Option[i64]", "Some(i)")]
#[case::nested_option("Option[Option[i64]]", "Some(Some(i))")]
#[case::shape("Shape", "Shape.Line(i, -i)")]
#[case::option_range("Option[range[i64]]", "Some(range(i))")]
#[case::tuple("(Color, Option[i64])", "(Color.Red, Some(i))")]
#[case::record("Point", "Point(i, Some(0.5))")]
#[case::option_record("Option[Point]", "Some(Point(i, Nothing))")]
#[case::array("array[Option[i64], 3]", "array[Option[i64], 3].filled(Some(i))")]
#[case::text("str", "(\"a heap-backed element \" + str.from(i)?)?")]
#[case::option_text("Option[str]", "Some((\"a heap-backed element \" + str.from(i)?)?)")]
#[case::option_list("Option[list[i64]]", "Some([i, i]?)")]
fn lists_release_every_element_layout(#[case] element: &str, #[case] value: &str) {
    native(
        &format!(
            r#"{TYPES}
class Holder:
    label: str
    rows: list[{element}]
enum Either:
    Nope
    Rows(list[{element}])
def make(n: i64) -> Result[list[{element}], AllocError]:
    mut out: list[{element}] = []?
    for i in range(n):
        out.append({value})?
    Ok(out)
def check(n: i64) -> Result[(), AllocError | IoError]:
    drop(make(n)?)
    mut rows = make(n)?
    expected = make(n)?
    rows.clear()
    print(len(rows))?
    rows.extend(make(n)?)?
    print(rows == expected)?
    for i in range(n):
        rows[i] = {value}
    drop(rows.pop())
    rows = make(n)?
    print(rows == expected)?
    mut nested = [make(n)?, []?, make(n)?]?
    nested[0] = make(1)?
    drop(nested.pop())
    mut holder = Holder("a holder with a heap label", make(n)?)
    holder.rows = make(n)?
    print(holder.rows == expected)?
    mut either = Either.Rows(make(n)?)
    either = Either.Rows(make(1)?)
    drop(either)
    either = Either.Nope
    boxed = Box(make(n)?)?
    print(*boxed == expected)?
    Ok(())
def main() -> Result[(), AllocError | IoError]:
    for n in [0, 1, 2, 4, 40]?:
        check(n)?
    Ok(())
"#
        ),
        &"0\nTrue\nTrue\nTrue\nTrue\n".repeat(5),
    );
}

/// Sets and dictionaries whose entries own nothing on either, one or both
/// sides, with removed rows, reused rows, overwritten values and a rebuilt
/// table.
#[rstest]
#[case::scalars("i64", "i", "i64", "i")]
#[case::option_value("i64", "i", "Option[i64]", "Some(i)")]
#[case::record_value("i64", "i", "Point", "Point(i, Some(0.5))")]
#[case::option_key("Option[i64]", "Some(i)", "Color", "Color.Green")]
#[case::tuple_key("(i64, u8)", "(i, 7u8)", "bool", "i % 2 == 0")]
#[case::owned_value("i64", "i", "str", "(\"a heap-backed value \" + str.from(i)?)?")]
#[case::owned_key(
    "str",
    "(\"a heap-backed key \" + str.from(i)?)?",
    "Option[i64]",
    "Some(i)"
)]
#[case::both_owned(
    "str",
    "(\"a heap-backed key \" + str.from(i)?)?",
    "Option[str]",
    "Some((\"a heap-backed value \" + str.from(i)?)?)"
)]
fn hashed_collections_release_every_entry_layout(
    #[case] key: &str,
    #[case] key_value: &str,
    #[case] value: &str,
    #[case] value_value: &str,
) {
    native(
        &format!(
            r#"{TYPES}
def key(i: i64) -> Result[{key}, AllocError]:
    Ok({key_value})
def value(i: i64) -> Result[{value}, AllocError]:
    Ok({value_value})
def table(n: i64) -> Result[dict[{key}, {value}], AllocError]:
    mut out: dict[{key}, {value}] = {{}}?
    for i in range(n):
        out.insert(key(i)?, value(i)?)?
    Ok(out)
def members(n: i64) -> Result[set[{key}], AllocError]:
    mut out: set[{key}] = set()?
    for i in range(n):
        out.add(key(i)?)?
    Ok(out)
def check(n: i64) -> Result[(), AllocError | IoError]:
    drop(table(n)?)
    drop(members(n)?)
    mut a = table(n)?
    mut b = members(n)?
    for i in range(0, n, 2):
        drop(a.pop(key(i)?))
        b.discard(key(i)?)
    print(len(a) == n // 2, len(b) == n // 2)?
    drop(copy(&a)?)
    drop(copy(&b)?)
    for i in range(n):
        a.insert(key(i)?, value(i)?)?
        b.add(key(i)?)?
    print(a == table(n)?, b == members(n)?)?
    a.clear()
    b.clear()
    print(len(a), len(b), key(0)? in a, key(0)? in b)?
    for i in range(n):
        a.insert(key(i)?, value(i)?)?
        b.add(key(i)?)?
    print(a == table(n)?, b == members(n)?)?
    a = table(1)?
    b = members(1)?
    Ok(())
def main() -> Result[(), AllocError | IoError]:
    for n in [0, 1, 2, 4, 40]?:
        check(n)?
    Ok(())
"#
        ),
        &"True True\nTrue True\n0 0 False False\nTrue True\n".repeat(5),
    );
}

/// Enums and records of which only some variants or fields own anything, at
/// any nesting depth, still run each destructor once and in order.
#[rstest]
#[case::list(
    "list[Slot]",
    "[Slot.Empty, Slot.Held(res(1)?), Slot.Number(2), Slot.Held(res(2)?)]?"
)]
#[case::nested(
    "list[Outer]",
    "[Outer.Flat(Color.Red, 1), Outer.Nested(Slot.Held(res(1)?)), Outer.Nested(Slot.Empty), Outer.Both(3, Slot.Held(res(2)?))]?"
)]
#[case::record(
    "list[Half]",
    "[Half(Some(1), Slot.Empty), Half(Nothing, Slot.Held(res(1)?)), Half(Some(2), Slot.Held(res(2)?))]?"
)]
#[case::option(
    "list[Option[Res]]",
    "[Nothing, Some(res(1)?), Nothing, Some(res(2)?)]?"
)]
#[case::values(
    "dict[i64, Slot]",
    "{1: Slot.Empty, 2: Slot.Held(res(1)?), 3: Slot.Held(res(2)?)}?"
)]
#[case::lists(
    "list[list[Slot]]",
    "[[Slot.Empty]?, [Slot.Held(res(1)?)]?, []?, [Slot.Number(1), Slot.Held(res(2)?)]?]?"
)]
#[case::optional_lists(
    "dict[Option[i64], Option[list[Slot]]]",
    "{Nothing: Nothing, Some(1): Some([Slot.Held(res(1)?), Slot.Empty]?), Some(2): Some([Slot.Held(res(2)?)]?)}?"
)]
#[case::boxed(
    "Box[array[Option[Res], 3]]",
    "Box([Some(res(1)?), Nothing, Some(res(2)?)])?"
)]
fn partly_owning_elements_release_once_in_order(#[case] ty: &str, #[case] value: &str) {
    let clear = if ty.starts_with("Box") {
        "drop(cleared)"
    } else {
        "cleared.clear()"
    };
    let once = "drop first resource\ndrop second resource\n";
    native(
        &format!(
            r#"{TYPES}
def res(n: i64) -> Result[Res, AllocError]:
    Ok(Res(("first" + " resource")? if n == 1 else ("second" + " resource")?))
def make() -> Result[{ty}, AllocError]:
    Ok({value})
def main() -> Result[(), AllocError | IoError]:
    drop(make()?)
    print("dropped")?
    mut cleared = make()?
    {clear}
    print("cleared")?
    mut target = make()?
    target = make()?
    print("assigned")?
    Ok(())
"#
        ),
        &format!("{once}dropped\n{once}cleared\n{once}assigned\n{once}"),
    );
}

/// A box or shared handle over storage that owns nothing.
#[test]
fn other_owners_of_plain_storage_release_their_blocks() {
    native(
        &format!(
            r#"{TYPES}
def main() -> Result[(), AllocError | IoError]:
    boxed = Box(array[Option[i64], 200].filled(Some(3)))?
    print((*boxed)[199])?
    drop(boxed)
    shared = Shared([Color.Red, Color.Blue]?)?
    other = shared.share()
    drop(shared)
    print(len(*other))?
    points = Box((Point(1, Nothing), [Some(1), Nothing]?))?
    print((*points)[0].x, len((*points)[1]))?
    Ok(())
"#
        ),
        "Option[i64].Some(3)\n2\n1 2",
    );
}

/// A refused allocation unwinds whatever was built, which the runtime checks
/// at exit.
#[cfg(feature = "runtime-checks")]
#[rstest]
#[case("[[Some(1), Nothing]?, [Some(2)]?]?")]
#[case("[{1: Some(1), 2: Nothing}?, {3: Some(2)}?]?")]
#[case("[{1, 2}?, {3}?]?")]
#[case("[(Color.Red, {1: (\"a heap-backed \" + \"value\")?}?), (Color.Blue, {}?)]?")]
fn refused_copies_release_partial_results(#[case] literal: &str) {
    for budget in 0..16 {
        native(
            &format!(
                r#"{TYPES}
def main() -> Result[(), AllocError | IoError]:
    source = {literal}
    print("__test_fail_allocations_after_{budget}__")?
    result = copy(&source)
    print("__test_restore_allocations__")?
    match result:
        case Ok(value):
            print(value == source)?
        case Err(_):
            print(True)?
    Ok(())
"#
            ),
            "True",
        );
    }
}
