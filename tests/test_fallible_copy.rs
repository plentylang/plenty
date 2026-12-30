//! Fallible duplication preserves the source and reclaims every partial result.
mod support;
use rstest::rstest;
use support::assert_visible_stdout as native;

#[test]
fn copied_records_and_collections_are_independent_and_sources_remain_usable() {
    native(
        r#"
class Point:
    x: i64
    values: list[i64]
def changed(source: &Point) -> Result[Point, AllocError]:
    mut result = copy(source)?
    result.x = 99
    result.values.append(42)?
    Ok(result)
def change_dictionary(source: &dict[str, list[i64]]) -> Result[dict[str, list[i64]], AllocError]:
    mut result = copy(source)?
    result.insert("key", [99].unwrap())?
    Ok(result)
point = Point(1, [2, 3].unwrap())
mapping = {"key": [1].unwrap()}.unwrap()
print(str.repr(changed(&point)).unwrap()).unwrap()
print(point).unwrap()
print(str.repr(change_dictionary(&mapping)).unwrap()).unwrap()
print(mapping).unwrap()
print(str.repr(copy({1, 2}.unwrap())).unwrap()).unwrap()
"#,
        "Result[Point, AllocError].Ok(Point(x=99, values=[2, 3, 42]))\nPoint(x=1, values=[2, 3])\nResult[dict[str, list[i64]], AllocError].Ok({\"key\": [99]})\n{\"key\": [1]}\nResult[set[i64], AllocError].Ok({1, 2})",
    );
}

// List insertion must relocate inline ranges even when no field needs
// cleanup and copying skips the second field walk. Overwriting the source
// before dropping it makes stale pointers observable in whole-list equality.
// Indexing snapshots a row and can repair its pointers before comparison.
#[test]
fn copied_ownerless_records_relocate_nested_ranges_on_copy_and_growth() {
    native(
        r#"
from std.alloc import StaticList

class Span:
    flag: bool
    code: i8
    bounds: range[i64]
    history: array[range[i64], 2]
    selected: Option[range[i64]]

class Row:
    tag: u8
    count: u16
    spans: StaticList[Span, 2]

def row(n: i64) -> Row:
    mut spans = StaticList[Span, 2]()
    history: array[range[i64], 2] = [range(1, n), range(2, n)]
    spans.append(Span(True, -7i8, range(n), history, Some(range(3, n)))).unwrap()
    Row(9u8, 320u16, spans)

def main() -> Result[(), IoError | AllocError]:
    mut source = [row(37)]?
    mut copied = copy(&source)?
    source[0] = row(99)
    print(copied == [row(37)]?, source == [row(99)]?)?
    drop(source)
    copied.reserve(copied.capacity())?
    copied.append(row(42))?
    print(copied == [row(37), row(42)]?)?
    Ok(())
"#,
        "True True\nTrue",
    );
}

/// Copies, and full slices, of lists of every element layout equal the source
/// and stay independent when either side changes. Lengths include zero, and one
/// source has just been popped, which can leave a dead row in its buffer.
#[rstest]
#[case::u8("u8", "u8(i % 251)", "7u8")]
#[case::i16("i16", "i16(i) - 20i16", "-7i16")]
#[case::i32("i32", "i32(i) - 20i32", "-7i32")]
#[case::i64("i64", "i - 20", "-7")]
#[case::f32("f32", "f32(i) / 2.0f32", "-0.5f32")]
#[case::f64("f64", "f64(i) / 2.0", "-0.5")]
#[case::boolean("bool", "i % 3 == 0", "True")]
#[case::unit("()", "()", "()")]
#[case::range("range[i64]", "range(i, 2 * i)", "range(90, 95)")]
#[case::plain_enum("Color", "pick(i, Color.Red, Color.Blue)", "Color.Green")]
#[case::option("Option[i64]", "pick(i, Some(i), Nothing)", "Some(-7)")]
#[case::nested_option(
    "Option[Option[i64]]",
    "pick(i, Some(Some(i)), Some(Nothing))",
    "Some(Some(-7))"
)]
#[case::option_range(
    "Option[range[i64]]",
    "pick(i, Some(range(i)), Nothing)",
    "Some(range(95))"
)]
#[case::wide_enum("Shape", "pick(i, Shape.Dot, Shape.Line(i, -i))", "Shape.Line(90, 95)")]
#[case::tuple("(i64, u8)", "(i, u8(i % 251))", "(-7, 7u8)")]
#[case::record("Point", "Point(i, f64(i))", "Point(-7, 0.5)")]
#[case::newtype("Meters", "Meters(i32(i))", "Meters(-7i32)")]
#[case::array(
    "array[i32, 3]",
    "array[i32, 3].filled(i32(i))",
    "array[i32, 3].filled(-7i32)"
)]
#[case::text("str", "str.repr(i)?", "(\"heap-backed \" + \"replacement text\")?")]
#[case::option_text(
    "Option[str]",
    "pick(i, Some(str.repr(i)?), Nothing)",
    "Some((\"heap-backed \" + \"replacement text\")?)"
)]
#[case::list("list[i64]", "[i, -i]?", "[-7]?")]
fn copied_lists_of_every_element_layout_are_independent(
    #[case] element: &str,
    #[case] value: &str,
    #[case] other: &str,
) {
    super::test_std_alloc::assert_stdout(
        &format!(
            r#"import std.test as t
enum Color:
    Red
    Green
    Blue
enum Shape:
    Dot
    Line(i64, i64)
class Point:
    x: i64
    y: f64
class Meters:
    n: i32
def pick[T](i: i64, even: T, odd: T) -> T:
    if i % 2 == 0:
        return even
    odd
def make(n: i64) -> Result[list[{element}], AllocError | FormatError]:
    mut out: list[{element}] = []?
    for i in range(n):
        unchecked:
            out.append({value})?
    Ok(out)
def check(n: i64) -> Result[(), AllocError | FormatError | t.TestError]:
    mut source = make(n)?
    expected = make(n)?
    mut copied = copy(&source)?
    sliced = source[:]?
    t.check(copied == expected, "copied == expected")?
    t.check(sliced == expected, "sliced == expected")?
    source.append({other})?
    t.check(copied == expected, "copied == expected")?
    source.clear()
    source.append({other})?
    t.check(copied == expected, "copied == expected")?
    t.check(sliced == expected, "sliced == expected")?
    copied.append({other})?
    t.check(copied.pop() == Some({other}), "copied.pop()")?
    t.check(len(source) == 1, "len(source) == 1")?
    again = copy(&copied)?
    drop(copied)
    t.check(again == expected, "again == expected")?
    Ok(())
def main() -> Result[(), AllocError | FormatError | IoError | t.TestError]:
    for n in [0, 1, 2, 15, 16, 17, 100]?:
        check(n)?
    print("done")?
    Ok(())
"#
        ),
        "done\n",
    );
}

#[test]
fn lists_nested_in_every_container_are_copied_independently() {
    native(
        r#"
class Holder:
    tag: i64
    data: list[i32]
enum Item:
    Empty
    Full(i64, list[i32])
class All:
    record: Holder
    item: Item
    pair: (u8, list[i32])
    option: Option[list[i32]]
    boxed: Box[list[i32]]
    rows: list[list[i32]]
    mapping: dict[i64, list[i32]]
def make(first: i32) -> Result[All, AllocError]:
    Ok(All(
        Holder(1, [first, 2i32]?),
        Item.Full(2, [first, 3i32]?),
        (3u8, [first, 4i32]?),
        Some([first, 5i32]?),
        Box([first, 6i32]?)?,
        [[first]?, []?, [7i32, 8i32]?]?,
        {1: [first]?, 2: []?}?,
    ))
mut source = make(1i32).unwrap()
mut copied = copy(&source).unwrap()
print(copied == source).unwrap()
source.record.data.append(9i32).unwrap()
source.rows[0].append(9i32).unwrap()
source.mapping.insert(1, [9i32].unwrap()).unwrap()
print(copied == make(1i32).unwrap()).unwrap()
copied.rows[2].clear()
print(source.rows, copied.rows).unwrap()
drop(source)
print(copied.record, copied.pair, copied.mapping).unwrap()
"#,
        "True\nTrue\n[[1, 9], [], [7, 8]] [[1], [], []]\nHolder(tag=1, data=[1, 2]) (3, [1, 4]) {1: [1], 2: []}",
    );
}

/// A list takes its rows' buffer and its header. A refused copy must release
/// what it holds, which the runtime checks at exit, and leave the source whole.
#[cfg(feature = "runtime-checks")]
#[rstest]
#[case("[1u8, 2u8, 3u8]", 2)]
#[case("[1, 2, 3]", 2)]
#[case("[Some(1), Nothing]", 2)]
#[case("[range(3), range(1, 4)]", 2)]
#[case("[[1, 2].unwrap(), [3].unwrap()]", 6)]
fn each_list_copy_allocation_can_fail(#[case] literal: &str, #[case] allocations: usize) {
    for budget in 0..=allocations {
        native(
            &format!(
                r#"
source = {literal}.unwrap()
print("__test_fail_allocations_after_{budget}__").unwrap()
result = copy(&source)
print("__test_restore_allocations__").unwrap()
match result:
    case Ok(value):
        print(value == source).unwrap()
    case Err(error):
        print(error).unwrap()
print(copy(&source).unwrap() == source).unwrap()
"#
            ),
            if budget == allocations {
                "True\nTrue"
            } else {
                "AllocError.OutOfMemory\nTrue"
            },
        );
    }
}

/// Copies of sets and dictionaries of every row layout keep the source's
/// order and equality, find the same keys, and stay independent when either
/// side changes. Sources are freshly filled, filled after reserving or
/// clearing more room than they need, left with removed entries, or refilled
/// after removals so that insertion order differs from storage order.
#[rstest]
#[case::set_u8("u8", "u8(i)", None)]
#[case::set_i32("i32", "i32(i) - 20i32", None)]
#[case::set_i64("i64", "i - 20", None)]
#[case::set_bool("bool", "i % 2 == 0", None)]
#[case::set_plain_enum("Color", "pick(i, Color.Red, Color.Blue)", None)]
#[case::set_option("Option[i64]", "pick(i, Some(i), Nothing)", None)]
#[case::set_wide_enum("Shape", "pick(i, Shape.Dot, Shape.Line(i, -i))", None)]
#[case::set_tuple("(i64, u8)", "(i, u8(i))", None)]
#[case::set_record("Point", "Point(i, -i)", None)]
#[case::set_newtype("Meters", "Meters(i32(i))", None)]
#[case::set_text("str", "(\"long shared key \" + str.repr(i)?)?", None)]
#[case::set_option_text("Option[str]", "pick(i, Some(str.repr(i)?), Nothing)", None)]
#[case::dict_u8("u8", "u8(i)", Some(("bool", "i % 3 == 0")))]
#[case::dict_i32("i32", "i32(i)", Some(("u8", "u8(i)")))]
#[case::dict_i64("i64", "i - 20", Some(("i64", "i * i")))]
#[case::dict_bool("bool", "i % 2 == 0", Some(("i32", "i32(i)")))]
#[case::dict_float("i64", "i", Some(("f64", "f64(i) / 2.0")))]
#[case::dict_unit("i64", "i", Some(("()", "()")))]
#[case::dict_enums(
    "Color",
    "pick(i, Color.Red, Color.Blue)",
    Some(("Option[i64]", "pick(i, Some(i), Nothing)"))
)]
#[case::dict_option("Option[i64]", "pick(i, Some(i), Nothing)", Some(("Color", "Color.Blue")))]
#[case::dict_wide_value("i64", "i", Some(("Shape", "pick(i, Shape.Dot, Shape.Line(i, -i))")))]
#[case::dict_tuple("(i64, u8)", "(i, u8(i))", Some(("i64", "i")))]
#[case::dict_record("i64", "i", Some(("Point", "Point(i, -i)")))]
#[case::dict_range("i64", "i", Some(("range[i64]", "range(i, 2 * i)")))]
#[case::dict_newtype("Meters", "Meters(i32(i))", Some(("Meters", "Meters(i32(i))")))]
#[case::dict_text_key("str", "str.repr(i)?", Some(("i64", "i")))]
#[case::dict_text_value("i64", "i", Some(("str", "(\"long shared value \" + str.repr(i)?)?")))]
#[case::dict_option_text("i64", "i", Some(("Option[str]", "pick(i, Some(str.repr(i)?), Nothing)")))]
#[case::dict_list("i64", "i", Some(("list[i64]", "[i, -i]?")))]
fn copied_sets_and_dictionaries_of_every_row_layout_are_independent(
    #[case] key: &str,
    #[case] key_value: &str,
    #[case] value: Option<(&str, &str)>,
) {
    let (ty, empty, add, remove) = match value {
        None => (
            format!("set[{key}]"),
            "set()?",
            format!("add({key_value})?"),
            "discard",
        ),
        Some((value, expression)) => (
            format!("dict[{key}, {value}]"),
            "{}?",
            format!("insert({key_value}, {expression})?"),
            "pop",
        ),
    };
    super::test_std_alloc::assert_stdout(
        &format!(
            r#"import std.test as t
enum Color:
    Red
    Green
    Blue
enum Shape:
    Dot
    Line(i64, i64)
class Point:
    x: i64
    y: i64
class Meters:
    n: i32
type Items = {ty}
type Fault = AllocError | FormatError | t.TestError
def pick[T](i: i64, even: T, odd: T) -> T:
    if i % 2 == 0:
        return even
    odd
def fill(out: &mut Items, start: i64, stop: i64) -> Result[(), Fault]:
    for i in range(start, stop):
        unchecked:
            out.{add}
    Ok(())
def remove(out: &mut Items, i: i64) -> Result[(), Fault]:
    unchecked:
        gone: {key} = {key_value}
        out.{remove}(gone)
    Ok(())
def make(shape: i64, n: i64) -> Result[Items, Fault]:
    mut out: Items = {empty}
    if shape == 1:
        out.reserve(300)?
    if shape == 2:
        fill(&mut out, 0, 60)?
        out.clear()
    fill(&mut out, 0, n)?
    last = n.wrapping_sub(1)
    if shape >= 3:
        for i in [1, 3, last]?:
            if i >= 0 and i < n:
                remove(&mut out, i)?
    if shape == 4:
        for i in [1, last, 3]?:
            if i >= 0 and i < n:
                fill(&mut out, i, i.wrapping_add(1))?
    Ok(out)
def change(out: &mut Items) -> Result[(), Fault]:
    for i in [0, 2, 7]?:
        remove(out, i)?
    fill(out, 0, 40)?
    remove(out, 20)
def check(shape: i64, n: i64) -> Result[(), Fault]:
    mut source = make(shape, n)?
    before = str.repr(source)?
    mut copied = copy(&source)?
    t.check(str.repr(copied)? == before, "same order")?
    t.check(copied == source and source == copied, "equal")?
    for i in range(45):
        unchecked:
            probe: {key} = {key_value}
            t.check((probe in copied) == (probe in source), "same members")?
    change(&mut copied)?
    t.check(str.repr(source)? == before, "source is independent")?
    again = copy(&source)?
    change(&mut source)?
    t.check(str.repr(again)? == before, "copy is independent")?
    t.check(str.repr(copied)? == str.repr(source)?, "same changes")?
    t.check(copied == source and source == copied, "equal after changes")?
    drop(source)
    copied.clear()
    fill(&mut copied, 0, n)?
    t.check(copied == make(0, n)?, "refilled")?
    Ok(())
def main() -> Result[(), IoError | Fault]:
    for shape in range(5):
        for n in [0, 1, 2, 7, 8, 9, 16, 17, 33]?:
            check(shape, n)?
    print("done")?
    Ok(())
"#
        ),
        "done\n",
    );
}

/// A set or dictionary takes a bucket array, order links, rows and a header.
/// A refused copy releases what it holds, which the runtime checks at exit,
/// and leaves the source whole. The larger sources outgrow their first table.
#[cfg(feature = "runtime-checks")]
#[rstest]
#[case::set("set[i64]", "set()", "add(i)")]
#[case::dict("dict[i64, i64]", "{}", "insert(i, -i)")]
#[case::small_rows("dict[u8, bool]", "{}", "insert(u8(i), True)")]
fn each_set_and_dictionary_copy_allocation_can_fail(
    #[case] ty: &str,
    #[case] empty: &str,
    #[case] add: &str,
) {
    for (n, budget) in [1, 9, 40]
        .into_iter()
        .flat_map(|n| (0..=4).map(move |budget| (n, budget)))
    {
        native(
            &format!(
                r#"
mut source: {ty} = {empty}.unwrap()
for i in range({n}):
    source.{add}.unwrap()
print("__test_fail_allocations_after_{budget}__").unwrap()
result = copy(&source)
print("__test_restore_allocations__").unwrap()
match result:
    case Ok(value):
        print(value == source, len(value)).unwrap()
    case Err(error):
        print(error, len(source)).unwrap()
print(copy(&source).unwrap() == source).unwrap()
"#
            ),
            &if budget == 4 {
                format!("True {n}\nTrue")
            } else {
                format!("AllocError.OutOfMemory {n}\nTrue")
            },
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn every_nested_record_enum_and_list_copy_allocation_can_fail() {
    // The outer list (2), its two inner lists (4), and the Items payload's
    // list (2). The Bundle and Items values themselves are inline.
    for budget in 0..=8 {
        native(
            &format!(
                r#"
enum Items:
    Batch(list[i64])
    Empty
class Bundle:
    name: str
    left: list[list[i64]]
    right: Result[Items, str]
def duplicate(source: &Bundle) -> Result[Bundle, AllocError]:
    copy(source)
source = Bundle(("cop" + "ied").unwrap(), [[1, 2].unwrap(), [3].unwrap()].unwrap(), Ok(Items.Batch([4, 5].unwrap())))
print("__test_fail_allocations_after_{budget}__").unwrap()
result = duplicate(&source)
print("__test_restore_allocations__").unwrap()
match result:
    case Ok(value):
        print(value == source).unwrap()
    case Err(error):
        print(error).unwrap()
print(source.name).unwrap()
print(source.left).unwrap()
print(str.repr(source.right).unwrap()).unwrap()
match duplicate(&source):
    case Ok(value):
        print(value == source).unwrap()
    case Err(error):
        print("retry failed").unwrap()
"#
            ),
            &format!(
                "{}\ncopied\n[[1, 2], [3]]\nResult[Items, str].Ok(Items.Batch([4, 5]))\nTrue",
                if budget == 8 {
                    "True"
                } else {
                    "AllocError.OutOfMemory"
                }
            ),
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn failed_dictionary_value_copy_releases_the_pending_key_and_prior_entries() {
    // Dictionary buffers and header (4), then each value's buffer/header (2).
    for budget in 0..=8 {
        native(
            &format!(
                r#"
source = {{("fi" + "rst").unwrap(): [1].unwrap(), ("sec" + "ond").unwrap(): [2].unwrap()}}.unwrap()
print("__test_fail_allocations_after_{budget}__").unwrap()
result = copy(source)
print("__test_restore_allocations__").unwrap()
match result:
    case Ok(value):
        print(value == source).unwrap()
    case Err(error):
        print(error).unwrap()
print(source).unwrap()
"#
            ),
            &format!(
                "{}\n{{\"first\": [1], \"second\": [2]}}",
                if budget == 8 {
                    "True"
                } else {
                    "AllocError.OutOfMemory"
                }
            ),
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn immutable_values_and_inactive_owned_variants_copy_without_allocating() {
    native(
        r#"
@copy
enum Label:
    Text(str)
text = ("hel" + "lo").unwrap()
label = Label.Text(text)
absent: Option[list[i64]] = Nothing
error: Result[list[i64], str] = Err(text)
print("__test_begin_no_allocations__").unwrap()
print("__test_fail_allocations_after_0__").unwrap()
a = copy(text)
b = copy(label)
c = copy(absent)
d = copy(error)
e = copy(18446744073709551615u64)
f = copy(-0.0f32)
g = copy(AllocError.OutOfMemory)
print("__test_restore_allocations__").unwrap()
print("__test_end_no_allocations__").unwrap()
print(str.repr(a).unwrap()).unwrap()
print(str.repr(b).unwrap()).unwrap()
print(str.repr(c).unwrap()).unwrap()
print(str.repr(d).unwrap()).unwrap()
print(str.repr(e).unwrap()).unwrap()
print(str.repr(f).unwrap()).unwrap()
print(str.repr(g).unwrap()).unwrap()
"#,
        "Result[str, AllocError].Ok(\"hello\")\nResult[Label, AllocError].Ok(Label.Text(\"hello\"))\nResult[Option[list[i64]], AllocError].Ok(Option[list[i64]].Nothing)\nResult[Result[list[i64], str], AllocError].Ok(Result[list[i64], str].Err(\"hello\"))\nResult[u64, AllocError].Ok(18446744073709551615)\nResult[f32, AllocError].Ok(-0.0)\nResult[AllocError, AllocError].Ok(AllocError.OutOfMemory)",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn propagation_drops_locals_without_consuming_the_borrowed_source() {
    native(
        r#"
class Guard:
    def __del__(self: &mut Guard) -> ():
        print("dropped").unwrap()
def duplicate(source: &list[i64], guard: Guard) -> Result[list[i64], AllocError]:
    result = copy(source)?
    print("unreachable").unwrap()
    Ok(result)
source = [1, 2].unwrap()
guard = Guard()
print("__test_fail_allocations_after_0__").unwrap()
result = duplicate(&source, guard)
print("__test_restore_allocations__").unwrap()
print(str.repr(result).unwrap()).unwrap()
print(source).unwrap()
"#,
        "dropped\nResult[list[i64], AllocError].Err(AllocError.OutOfMemory)\n[1, 2]",
    );
}

#[rstest]
#[case("copy()", "copy takes one argument")]
#[case("copy(1, 2)", "copy takes one argument")]
#[case(
    "class Guard:\n    def __del__(self: &mut Guard) -> ():\n        pass\nsource = Guard()\ncopy(source)",
    "cannot be copied"
)]
#[case(
    "class Guard:\n    def __del__(self: &mut Guard) -> ():\n        pass\nsource = [Guard()].unwrap()\ncopy(source)",
    "cannot be copied"
)]
#[case(
    "def values() -> Generator[i64]:\n    yield 1\nsource = values()\ncopy(source)",
    "cannot be copied"
)]
#[case(
    "source = [1].unwrap()\nloan = &mut source\nresult = copy(source)\nloan.append(2).unwrap()",
    "borrow"
)]
fn rejects_invalid_copies(#[case] source: &str, #[case] expected: &str) {
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(error.contains(expected), "{error}");
}
