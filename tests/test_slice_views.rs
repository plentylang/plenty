//! Borrowed slice views `&xs[a:b]` and `&mut xs[a:b]` (issue #581). See
//! book/src/design/language/04-expressions/slices.md#slice-views.
mod support;

use rstest::rstest;

#[test]
fn list_views_clamp_index_and_iterate_in_place() {
    support::assert_stdout(
        r#"
def main() -> Result[(), AllocError | IoError]:
    xs = [1, 2, 3, 4, 5]?
    print(len(&xs[1:4]), len(&xs[-2:]), len(&xs[:-1]), len(&xs[:]))?
    print(len(&xs[3:1]), len(&xs[-100:100]), len(&xs[9:]))?
    v = &xs[1:4]
    print(v[0], v[2], v[-1])?
    for x in v:
        print(*x)?
    for x in reversed(&xs[3:]):
        print(*x)?
    for i, x in enumerate(&xs[2:]):
        print(i, *x)?
    w = &v[1:]
    print(len(w), w[0])?
    Ok(())
"#,
        "3 2 4 5\n0 5 0\n2 4 4\n2\n3\n4\n5\n4\n0 3\n1 4\n2 5\n2 3\n",
    );
}

/// Membership and search on list views use the element type's `==` and
/// count positions within the view (issue #866).
#[test]
fn views_search_their_elements() {
    support::assert_stdout(
        r#"
class P:
    a: i64
    b: str

@copy
class Q:
    a: i64

def has_three(v: &mut [i64]) -> bool:
    3 in v

def main() -> Result[(), AllocError | IoError]:
    mut xs = [1, 2, 3, 2]?
    print(1 in &xs[:], 1 in &xs[1:], 5 not in &xs[1:], has_three(&mut xs[2:]))?
    v = &xs[1:]
    print(v.count(2), v.find(2), v.rfind(2), v.find(9), v.rfind(1))?
    print(2 in &v[1:], (&v[1:]).find(2), (&v[3:]).count(2))?
    empty: list[i64] = []?
    print(1 in &empty[:], (&empty[:]).rfind(1))?
    ps = [P(1, "x"), P(2, "y"), P(1, "x")]?
    w = &ps[:]
    print(P(2, "y") in w, w.count(P(1, "x")), w.rfind(P(1, "x")))?
    qs = [Q(1), Q(2)]?
    print(Q(2) in &qs[:], (&qs[:]).find(Q(1)))?
    ls = [[1]?, [2, 3]?]?
    inner = [2, 3]?
    print(inner in &ls[:], (&ls[1:]).count(inner))?
    ss = ["a", "b", "a"]?
    first = &ss[0]
    print(first in &ss[1:], (&ss[:]).count(first), "c" in &ss[:])?
    fs = [0.0, -0.0, 1.0]?
    nan = 0.0 / 0.0
    print((&fs[:]).count(-0.0), nan in &fs[:])?
    us: list[i64 | str] = [1, "a"]?
    print("a" in &us[:], 1 in &us[1:])?
    data = [104u8, 105u8]?
    print(105u8 in &data[:], (&data[:]).find(105u8))?
    Ok(())
"#,
        "True False True True\n2 Option[i64].Some(0) Option[i64].Some(2) Option[i64].Nothing Option[i64].Nothing\nTrue Option[i64].Some(1) 0\nFalse Option[i64].Nothing\nTrue 2 Option[i64].Some(2)\nTrue Option[i64].Some(0)\nTrue 1\nTrue 2 False\n2 False\nTrue False\nTrue Option[i64].Some(1)\n",
    );
}

/// `list(v)?` and `v[a:b]?` copy a list view's elements into an owned list,
/// as a list's copying slice does: `copy()` for each element and `share()`
/// for a `Shared` handle (issue #866).
#[test]
fn views_copy_into_owned_lists() {
    support::assert_stdout(
        r#"
class P:
    a: i64
    b: str

def main() -> Result[(), AllocError | IoError]:
    mut xs = [1, 2, 3, 4]?
    v = &xs[1:]
    owned = list(v)?
    print(owned, v[1:]?, v[-1:]?, v[:]?, v[5:]?, list(&v[1:2])?)?
    ps = [P(1, "x"), P(2, "y")]?
    mut copied = list(&ps[1:])?
    copied[0].b = "z"
    print(copied, ps)?
    ls = [[1]?, [2, 3]?]?
    whole = &ls[:]
    mut nested = whole[1:]?
    nested[0].append(4)?
    print(nested, ls)?
    hs = [Shared(1)?, Shared(2)?]?
    handles = list(&hs[1:])?
    print(len(handles), *handles[0])?
    data = [104u8, 105u8]?
    print(list(&data[1:])?)?
    xs[0] = 9
    print(owned, xs)?
    Ok(())
"#,
        "[2, 3, 4] [3, 4] [4] [2, 3, 4] [] [3]\n[P(a=2, b=\"z\")] [P(a=1, b=\"x\"), P(a=2, b=\"y\")]\n[[2, 3, 4]] [[1], [2, 3]]\n1 2\n[105]\n[2, 3, 4] [9, 2, 3, 4]\n",
    );
}

/// `v.get(i)` returns a copy of element `i` of the view as `list.get` does,
/// counting a negative index from the view's end, with `Nothing` outside it
/// (issue #866).
#[test]
fn views_get_copies_of_non_affine_elements() {
    support::assert_stdout(
        r#"
@copy
class Q:
    a: i64

def main() -> Result[(), AllocError | IoError]:
    xs = [10, 20, 30]?
    v = &xs[1:]
    print(v.get(0), v.get(-1), v.get(2), v.get(-3), v.get(-9223372036854775807))?
    qs = [Q(1), Q(2)]?
    ss = ["a", "b"]?
    w = &ss[1:]
    print((&qs[:]).get(1), w.get(0), w.get(1))?
    empty: list[i64] = []?
    print((&empty[:]).get(0))?
    Ok(())
"#,
        "Option[i64].Some(20) Option[i64].Some(30) Option[i64].Nothing Option[i64].Nothing Option[i64].Nothing\nOption[Q].Some(Q(a=2)) Option[str].Some(\"b\") Option[str].Nothing\nOption[i64].Nothing\n",
    );
}

/// `v.reverse()` reorders an exclusive view's elements in place with
/// `list.reverse`'s contract, for every element type (issue #866).
#[test]
fn exclusive_views_reverse_in_place() {
    support::assert_stdout(
        r#"
class P:
    a: i64
    b: str

def main() -> Result[(), AllocError | IoError]:
    mut xs = [1, 2, 3, 4, 5]?
    (&mut xs[1:]).reverse()
    print(xs)?
    v = &mut xs[:2]
    v.reverse()
    (&mut xs[2:2]).reverse()
    (&mut xs[4:]).reverse()
    print(xs)?
    mut ps = [P(1, "x"), P(2, "y"), P(3, "z")]?
    (&mut ps[:]).reverse()
    print(ps)?
    mut ss = ["a", "b", "c", "d"]?
    (&mut ss[1:3]).reverse()
    print(ss)?
    Ok(())
"#,
        "[1, 5, 4, 3, 2]\n[5, 1, 4, 3, 2]\n[P(a=3, b=\"z\"), P(a=2, b=\"y\"), P(a=1, b=\"x\")]\n[\"a\", \"c\", \"b\", \"d\"]\n",
    );
}

/// Where a view type is expected, a borrow of its owner, a reference to
/// one, or a `bytes` literal converts to the whole view, as `[:]` would
/// (consistency rule 3, backlog B90).
#[test]
fn owners_convert_to_whole_views() {
    support::assert_stdout(
        r#"
import std.bytes

def total(values: &[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for x in values:
        sum += *x
    Ok(sum)

def double(values: &mut [i64]) -> Result[(), OverflowError[i64]]:
    for x in values:
        *x *= 2
    Ok(())

def count(t: &[u8]) -> i64:
    len(t)

def width[T](xs: &[T]) -> i64:
    len(xs)

def through(xs: &list[i64]) -> Result[i64, OverflowError[i64]]:
    total(xs)

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | OverflowError[i64]]:
    mut xs = [1, 2, 3]?
    print(total(&xs)?, total(&xs[:])?, through(&xs)?, width(&xs))?
    double(&mut xs)?
    print(xs)?
    buffer = std.bytes.from_text("abcd")?
    data = b"xyz"
    mut n = 0
    for i in range(3):
        n += count(b"ab")
    print(count(&buffer), count(&data), count(b""), width(b"pq"), n)?
    boxed = Box([4, 5]?)?
    shared = Shared([6, 7, 8]?)?
    print(total(&boxed)?, total(&shared)?)?
    mut v: &[i64] = &xs
    print(total(v)?)?
    v = &xs
    bytes_view: &[u8] = b"hi"
    print(v, bytes_view)?
    Ok(())
"#,
        "6 6 6 3\n[2, 4, 6]\n4 3 0 2 6\n9 21\n12\n[2, 4, 6] b\"hi\"\n",
    );
}

/// `iter(v)` fuses into the view's loop, so items are `&T`, or `&mut T` for
/// an exclusive view, as in `for x in v`.
#[test]
fn views_are_pipeline_sources() {
    support::assert_stdout(
        r#"
import std.bytes as bytes_mod

def even(x: &i64) -> bool:
    two: NonZero[i64] = 2
    return *x % two == 0

def ten(x: &i64) -> Result[i64, OverflowError[i64]]:
    return Ok(*x * 10)

def bump(x: &mut i64) -> Result[(), OverflowError[i64]]:
    *x += 100
    Ok(())

def add_ten(total: i64, value: Result[i64, OverflowError[i64]]) -> Result[i64, OverflowError[i64]]:
    Ok(total + value?)

def main() -> Result[(), AllocError | IoError | bytes_mod.BytesError | OverflowError[i64]]:
    mut xs = [1, 2, 3, 4, 5, 6]?
    view = &xs[1:5]
    print(iter(view).filter(even).count(), iter(&xs[1:5]).map(ten).try_fold(0, add_ten)?)?
    tens: list[i64] = iter(&xs[:3]).map(ten).try_collect()?
    print(tens, iter(reversed(&xs[:])).take(2).map(ten).try_fold(0, add_ten)?)?
    iter(&mut xs[4:]).try_for_each(bump)?
    print(xs)?
    buffer = bytes_mod.from_text("abc")?
    print(iter(&buffer[1:]).count())?
    Ok(())
"#,
        "2 140\n[10, 20, 30] 110\n[1, 2, 3, 4, 105, 106]\n2\n",
    );
}

/// A view prints as its target would: a `&[u8]` as a `bytes` literal, any
/// other view as a list, in `print`, `str.repr`, and f-strings. A `Bytes`
/// buffer itself keeps its own spelling.
#[test]
fn views_print_as_their_rows() {
    support::assert_stdout(
        r#"
import std.bytes
import std.fmt as fmt
from std.bytes import BytesError
from std.fmt import FormatError

class Point:
    x: i64
    y: i64

def show[T](v: &[T]) -> Result[(), AllocError | IoError]:
    print(v)?
    Ok(())

def main() -> Result[(), AllocError | IoError | FormatError | BytesError]:
    mut xs = [1, 2, 3, 4]?
    v = &xs[1:3]
    print(v, &xs[:0], len(v))?
    words = ["a", "b\n", "é"]?
    points = [Point(1, 2), Point(3, 4)]?
    pairs = [(1, "one"), (2, "two")]?
    print(&words[1:], &points[1:], &pairs[:])?
    nested = [[1, 2]?, [3]?]?
    floats = [1.5, -0.0]?
    print(&nested[:], &floats[:])?
    buffer = std.bytes.from_bytes(b"abc\x00\xff")?
    print(&buffer[1:3], &buffer[3:], &buffer[:0], buffer)?
    raw = [104u8, 105u8]?
    signed = [1i8, -2i8]?
    print(&raw[:], &signed[:])?
    show(&points[:1])?
    m = &mut xs[:2]
    m[0] = 9
    print(m)?
    print(str.repr(&xs[2:])?)?
    print(f"{&xs[1:3]} {&xs[:1]!r} {&words[2:]!a} [{&xs[:2]:>8}] {&buffer[3:]!a}"?)?
    mut out = fmt.string_formatter(100, 4)?
    w = &mut xs[2:]
    out.format(f"{w}|{w!s:<8}|")?
    print(fmt.finish(&out)?)?
    Ok(())
"#,
        concat!(
            "[2, 3] [] 2\n",
            "[\"b\\n\", \"é\"] [Point(x=3, y=4)] [(1, \"one\"), (2, \"two\")]\n",
            "[[1, 2], [3]] [1.5, -0.0]\n",
            "b\"bc\" b\"\\x00\\xff\" b\"\" b\"abc\\x00\\xff\"\n",
            "b\"hi\" [1, -2]\n",
            "[Point(x=1, y=2)]\n",
            "[9, 2]\n",
            "[3, 4]\n",
            "[2, 3] [9] [\"\\u{e9}\"] [  [9, 2]] b\"\\x00\\xff\"\n",
            "[3, 4]|[3, 4]  |\n",
        ),
    );
}

/// Codegen addresses view rows with a compile-time row size, which must match
/// the runtime's list layout for every element representation.
#[test]
fn views_address_rows_of_every_element_layout() {
    support::assert_stdout(
        r#"
@copy
enum Shape:
    Dot
    Square(i64)

class Point:
    x: i32
    y: i32

def main() -> Result[(), AllocError | IoError]:
    small = [1i8, -2i8, 3i8]?
    halves = [1i16, 2i16, 3i16]?
    floats = [1.5f32, 2.5f32, 3.5f32]?
    flags = [True, False, True]?
    wide = [1.0, 2.0, 3.0]?
    pairs = [(1, "a"), (2, "b"), (3, "c")]?
    options = [Some(1), Nothing, Some(3)]?
    ranges = [range(1), range(2), range(3)]?
    points = [Point(1, 2), Point(3, 4), Point(5, 6)]?
    shapes = [Shape.Dot, Shape.Square(4), Shape.Dot]?
    print((&small[1:])[1], (&halves[1:])[1], (&floats[1:])[1], (&flags[1:])[0])?
    print((&wide[1:])[1], (&pairs[1:])[1][1], (&options[1:])[1], len((&ranges[1:])[1]))?
    point = &points[1:]
    print(point[1].x, point[1].y)?
    match (&shapes[1:])[0]:
        case Shape.Square(side):
            print(side)?
        case Shape.Dot:
            print("dot")?
    Ok(())
"#,
        "3 3 3.5 False\n3.0 c Option[i64].Some(3) 3\n5 6\n4\n",
    );
}

#[test]
fn exclusive_views_write_elements_in_place() {
    support::assert_stdout(
        r#"
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut xs = [1, 2, 3, 4]?
    m = &mut xs[1:]
    m[0] = 20
    m[1], m[2] = m[2], m[1]
    for x in &mut xs[:2]:
        *x *= 10
    print(xs)?
    mut names = ["a", "b", "c"]?
    for name in &mut names[1:]:
        *name = "z"
    print(names)?
    mut rows = [[1]?, [2]?]?
    r = &mut rows[1:]
    r[0].append(3)?
    print(rows)?
    Ok(())
"#,
        "[10, 200, 4, 3]\n[\"a\", \"z\", \"z\"]\n[[1], [2, 3]]\n",
    );
}

/// Issue #729: `swap` on an exclusive view keeps `list.swap`'s contract for
/// scalar and managed rows: indices count from the view's start or end, and
/// equal indices leave the view unchanged.
#[test]
fn exclusive_views_swap_rows_in_place() {
    support::assert_stdout(
        r#"
class Guard:
    id: i64
    def __del__(self) -> ():
        print(self.id).unwrap()

def reverse(v: &mut [i64]) -> Result[(), OverflowError[i64]]:
    mut lo = 0
    mut hi = len(v) - 1
    while lo < hi:
        v.swap(lo, hi)
        lo += 1
        hi -= 1
    Ok(())

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut xs = [1, 2, 3, 4, 5, 6]?
    reverse(&mut xs[1:5])?
    v = &mut xs[:]
    v.swap(0, -1)
    v.swap(-3, -3)
    v.swap(v[5] + 1, len(v) - 1)
    print(xs)?
    mut ys = [1, 2, 3, 4]?
    m = 2
    left = &mut ys[:m]
    right = &mut ys[m:]
    left.swap(0, 1)
    right.swap(-1, 0)
    print(ys)?
    mut small: list[u8] = [1, 2, 3]?
    (&mut small[1:]).swap(0, 1)
    mut halves: list[f32] = [1.5f32, -0.0f32]?
    (&mut halves[:]).swap(0, 1)
    mut flags = [True, False, False]?
    (&mut flags[:2]).swap(-1, 0)
    print(small, halves, flags)?
    mut words = ["pear tree", "fig", ("app" + "le tree")?]?
    w = &mut words[1:]
    w.swap(0, 1)
    mut pairs = [(1, "a"), (2, "b")]?
    (&mut pairs[:]).swap(1, 0)
    mut rows = [[1]?, [2, 3]?]?
    (&mut rows[:]).swap(0, -1)
    mut maybe = [Some("x"), Nothing]?
    (&mut maybe[:]).swap(0, 1)
    print(words, pairs, rows, maybe)?
    mut guards = [Guard(1), Guard(2), Guard(3)]?
    (&mut guards[:]).swap(0, 2)
    print("swapped")?
    drop(guards)
    Ok(())
"#,
        concat!(
            "[6, 5, 1, 3, 2, 4]\n",
            "[2, 1, 4, 3]\n",
            "[1, 3, 2] [-0.0, 1.5] [False, True, False]\n",
            "[\"pear tree\", \"apple tree\", \"fig\"] [(2, \"b\"), (1, \"a\")] [[2, 3], [1]] [Option[str].Nothing, Option[str].Some(\"x\")]\n",
            "swapped\n3\n2\n1\n",
        ),
    );
}

#[rstest]
#[case("v.swap(0, 2)", "index out of bounds: index 2, length 2")]
#[case("v.swap(-3, 0)", "index out of bounds: index -3, length 2")]
#[case("v.swap(1, -3)", "index out of bounds: index -3, length 2")]
#[case("w.swap(0, 2)", "index out of bounds: index 2, length 2")]
fn view_swap_traps_on_an_index_outside_the_view(#[case] call: &str, #[case] expected: &str) {
    let output = support::run(&format!(
        "def main() -> Result[(), AllocError | IoError]:\n    mut xs = [1, 2, 3]?\n    mut words = [\"a\", \"b\", \"c\"]?\n    v = &mut xs[1:]\n    w = &mut words[:2]\n    {call}\n    print(xs)?\n    Ok(())\n"
    ));
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(expected), "{stderr}");
    assert!(output.stdout.is_empty());
}

#[test]
fn byte_views_share_one_element_type() {
    support::assert_stdout(
        r#"
import std.bytes as bytes_mod

def checksum(v: &[u8]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for b in v:
        sum += i64(*b)
    return Ok(sum)

def main() -> Result[(), AllocError | IoError | bytes_mod.BytesError | OverflowError[i64]]:
    raw = [104u8, 105u8]?
    mut buffer = bytes_mod.from_text("hi there")?
    literal = b"hi"
    print(checksum(&raw[:])?, checksum(&buffer[:2])?, checksum(&literal[:])?)?
    print(&raw[:] == &buffer[:2], &buffer[3:] != &literal[:])?
    upper = &mut buffer[:2]
    upper[0] = 72
    print(buffer.to_text()?)?
    tail = &literal[1:]
    print(len(tail), tail[0])?
    Ok(())
"#,
        "209 209 209\nTrue True\nHi there\n1 105\n",
    );
}

#[test]
fn views_compare_elementwise() {
    support::assert_stdout(
        r#"
class Point:
    x: i64

def main() -> Result[(), AllocError | IoError]:
    a = [1, 2, 3, 1, 2, 3]?
    print(&a[:3] == &a[3:], &a[:2] == &a[1:3], &a[:2] != &a[:3])?
    words = ["a", "b"]?
    other = ["x", "a", "b"]?
    print(&words[:] == &other[1:])?
    points = [Point(1), Point(2), Point(1)]?
    print(&points[:1] == &points[2:])?
    mut m = [1, 2]?
    view = &mut m[:]
    print(view == &a[:2])?
    Ok(())
"#,
        "True False True\nTrue\nTrue\nTrue\n",
    );
}

#[test]
fn view_parameters_take_part_of_an_owner() {
    support::assert_stdout(
        r#"
class Bag:
    items: list[i64]

    def head_total(self, n: i64) -> Result[i64, OverflowError[i64]]:
        return total(&self.items[:n])

def total(v: &[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for x in v:
        sum += *x
    return Ok(sum)

def bump(v: &mut [i64]) -> Result[(), OverflowError[i64]]:
    for x in v:
        *x += 1
    Ok(())

def count[T](v: &[T]) -> i64:
    return len(v)

def first(v: &[i64]) -> &i64:
    return &v[0]

def last_mut(v: &mut [i64]) -> &mut i64:
    if len(v) == 0:
        return &mut v[-1]
    last = unchecked:
        # A nonempty view has 1 <= len(v) <= i64.MAX; preserve the reference ABI.
        len(v) - 1
    return &mut v[last]

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut xs = [1, 2, 3, 4]?
    print(total(&xs[1:3])?, total(&xs[:])?, count(&xs[2:]))?
    bump(&mut xs[2:])?
    print(xs)?
    view = &xs[1:]
    print(total(view)?, *first(view))?
    slot = last_mut(&mut xs[:2])
    *slot = 9
    print(xs)?
    bag = Bag([5, 6, 7]?)
    print(bag.head_total(2)?)?
    Ok(())
"#,
        "5 10 2\n[1, 2, 4, 5]\n11 2\n[1, 9, 4, 5]\n11\n",
    );
}

#[test]
fn scoped_threads_borrow_views() {
    support::assert_stdout(
        r#"
def total(v: &[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for x in v:
        sum += *x
    return Ok(sum)

def bump(v: &mut [i64]) -> Result[(), OverflowError[i64]]:
    for x in v:
        *x += 1
    Ok(())

def main() -> Result[(), SpawnError[()] | AllocError | IoError | OverflowError[i64]]:
    mut xs = [1, 2, 3, 4]?
    with spawn(total, &xs[:2])? as a, spawn(total, &xs[2:])? as b:
        print(a.join()?, b.join()?)?
    with spawn(bump, &mut xs[1:])? as job:
        job.join()?
    print(xs)?
    Ok(())
"#,
        "3 7\n[1, 3, 4, 5]\n",
    );
}

#[test]
fn view_index_is_checked_against_the_view() {
    let output = support::run(
        r#"
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    xs = [1, 2, 3, 4]?
    v = &xs[1:3]
    i = len(xs) - 2
    print(v[i])?
    Ok(())
"#,
    );
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("index out of bounds: index 2, length 2"),
        "{stderr}"
    );
}

#[rstest]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]\nv[0] = 5",
    "cannot borrow a shared slice view as mutable; take an exclusive view with `&mut xs[a:b]`"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &mut xs[:]",
    "mutable borrowing requires a mut binding"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &xs[:]\nxs.append(3).unwrap()\nprint(len(v)).unwrap()",
    "conflicting borrow"
)]
#[case(
    "mut xs = [1, 2].unwrap()\na = &mut xs[:2]\nb = &xs[1:]\na[0] = b[0]",
    "conflicting borrow"
)]
#[case(
    "class Window:\n    v: &[i64]\nclass Holder:\n    window: Window",
    "view classes cannot be stored in class fields"
)]
#[case(
    "xs = [1, 2].unwrap()\nt = (&xs[:], 1)",
    "slice views cannot be stored in tuples yet (backlog B11)"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nys = [&mut xs[:]].unwrap()",
    "lists cannot store mutable references or exclusive views"
)]
#[case(
    "def total(v: &[i64]) -> i64:\n    0\nn = total(5)",
    "this parameter takes a slice view: pass `&xs` for a whole list or buffer, or `&xs[a:b]` for part of it"
)]
#[case(
    "def bump(v: &mut [i64]) -> ():\n    pass\nmut xs = [1, 2].unwrap()\nbump(xs)",
    "this parameter takes a slice view: pass `&mut xs` for a whole list or buffer, or `&mut xs[a:b]` for part of it"
)]
#[case(
    "def bump(v: &mut [i64]) -> ():\n    pass\nmut xs = [1, 2].unwrap()\nbump(&xs)",
    "this parameter takes an exclusive slice view, `&mut xs[a:b]`"
)]
#[case(
    "def bump(v: &mut [u8]) -> ():\n    pass\nbump(b\"ab\")",
    "a `bytes` literal is read-only"
)]
#[case(
    "def bump(v: &mut [i64]) -> ():\n    pass\nh = Shared([1, 2].unwrap()).unwrap()\nbump(&mut h)",
    "a Shared owner gives shared access only"
)]
#[case(
    "def n[T](t: &T) -> i64:\n    0\nxs = [1u8].unwrap()\nk = n(&xs[:])",
    "a slice view is passed to a `&[T]` or `&strview` parameter, not to a `&T` type parameter"
)]
#[case(
    "def bump(v: &mut [i64]) -> ():\n    pass\nmut xs = [1, 2].unwrap()\nbump(&xs[:])",
    "this parameter takes an exclusive slice view, `&mut xs[a:b]`"
)]
#[case(
    "xs = [1, 2].unwrap()\nb = &xs[:] == &xs",
    "a slice view equals another view, so view both sides, as `&xs[:]`"
)]
#[case(
    "xs = [1, 2].unwrap()\nb = &xs[:1] < &xs[1:]",
    "slice views support `==` and `!=`, not `<`"
)]
#[case("xs = [1, 2].unwrap()\nb = \"a\" in &xs[:]", "expected &i64, got &str")]
#[case(
    "hs = [Shared(1).unwrap()].unwrap()\nn = (&hs[:]).count(hs[0].share())",
    "values containing Shared owners do not support equality"
)]
#[case(
    "xs = [1, 2].unwrap()\nt = f\"{&xs[:]:d}\".unwrap()",
    "format spec `d` does not apply to &[i64]"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]\nw = v[::2].unwrap()",
    "so its copying slice takes no step"
)]
#[case(
    "xs = [1u8].unwrap()\nv = &xs[:]\nw = v[1:].unwrap()",
    "a copying slice of &[u8] could be a `list[u8]` or a `Bytes` buffer"
)]
#[case(
    "xs = [1, 2].unwrap()\nw = set(&xs[:]).unwrap()",
    "set() does not take a slice view; copy the elements first, `set(list(v)?)`"
)]
#[case(
    "xs = [1, 2].unwrap()\nw = copy(&xs[:]).unwrap()",
    "copy() does not take a slice view; copy its elements into a list with `list(v)?` or `v[a:b]?`"
)]
#[case(
    "class D:\n    a: i64\n    def __del__(self) -> ():\n        pass\nds = [D(1)].unwrap()\nw = list(&ds[:]).unwrap()",
    "copying a view of D copies each element, and D cannot be copied"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]\nn = v.count()",
    "view.count takes one element to search for"
)]
#[case(
    "xs = [[1].unwrap()].unwrap()\nv = &xs[:]\nn = v.get(0)",
    "get cannot return owned list[i64] values from a view"
)]
#[case(
    "hs = [Shared(1).unwrap()].unwrap()\nv = &hs[:]\nh = v.get(0)",
    "share the handle with `v[index].share()`"
)]
#[case(
    "mut xs = [[1].unwrap()].unwrap()\nv = &xs[:]\nn = v.get_mut(0)",
    "a shared slice view is read-only, so it has no `get_mut`"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]\nn = v.get()",
    "get requires one index argument"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]\nn = v.count(x=2)",
    "named arguments require a statically resolved function, method, or class constructor"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]\nn = v.find(item=2)",
    "named arguments require a statically resolved function, method, or class constructor"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\nv.frobnicate()",
    "a slice view has no method `frobnicate`"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]\nv.reverse()",
    "a shared slice view is read-only, so it has no `reverse`"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\n(&v).reverse()",
    "a shared slice view is read-only, so it has no `reverse`"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\nv.append(3).unwrap()",
    "`append` changes a list's length, and a slice view's length is fixed"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\nv.pop()",
    "`pop` changes a list's length, and a slice view's length is fixed"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\nb = 1 in &xs[:]\nv.reverse()",
    "conflicting borrow"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]\nv.swap(0, 1)",
    "a shared slice view is read-only, so it has no `swap`; take an exclusive view with `&mut xs[a:b]`"
)]
#[case(
    "def f(v: &[str]) -> ():\n    v.swap(0, 1)",
    "a shared slice view is read-only, so it has no `swap`"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\n(&v).swap(0, 1)",
    "a shared slice view is read-only, so it has no `swap`"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\nv.swap(0)",
    "swap requires two i64 indices"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\nv.swap(0, 1.0)",
    "expected i64, got f64"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\nw = &xs[:]\nv.swap(0, 1)\nprint(w).unwrap()",
    "conflicting borrow"
)]
#[case(
    "xs = [1, 2, 3].unwrap()\nv = &xs[::2]",
    "a slice view selects adjacent elements, so it takes no step"
)]
#[case("mut b = b\"abc\"\nv = &mut b[1:]", "a `bytes` literal is read-only")]
#[case(
    "n = len(&[1, 2].unwrap()[:1])",
    "a slice view borrows a named list, Bytes, bytes, or str value"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]?",
    "a slice view `&xs[a:b]` does not allocate, so it takes no `?`"
)]
#[case(
    "def f(v: &[&i64]) -> ():\n    pass",
    "a slice view's elements are list elements"
)]
#[case(
    "rows = [[1].unwrap()].unwrap()\nv = &rows[:]\nrow = v[0]",
    "cannot move an element out of a slice view"
)]
#[case(
    "def f(v: &&[i64]) -> ():\n    pass",
    "a slice view is already a borrow"
)]
#[case(
    "xs = [1, 2].unwrap()\nv = &xs[:]\nf = def() -> i64:\n    return len(v)",
    "anonymous functions cannot capture `v`"
)]
#[case(
    "mut xs = [1, 2].unwrap()\nv = &mut xs[:]\nv.frobnicate()",
    "a slice view has no method `frobnicate`; a view supports `len(v)`, `v[i]`, `&v[a:b]`, `v[a:b]?`, `list(v)?`, `==`, `in`, `v.count(x)`, `v.find(x)`, `v.rfind(x)`, `v.get(i)`, `for x in v`, `iter(v)`, and `print(v)`, and a `&mut [T]` view also `v[i] = x`, `v.swap(i, j)`, and `v.reverse()`"
)]
fn invalid_views_are_rejected(#[case] source: &str, #[case] expected: &str) {
    let error = support::check_diagnostic(source);
    assert!(error.contains(expected), "{source}\n{error}");
}

#[cfg(feature = "runtime-checks")]
#[test]
fn views_add_no_allocations() {
    let output = support::run(
        r#"
import std.bytes as bytes_mod

def total(v: &[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for x in v:
        sum += *x
    return Ok(sum)

def even(x: &i64) -> bool:
    two: NonZero[i64] = 2
    return *x % two == 0

def ten(x: &i64) -> Result[i64, OverflowError[i64]]:
    return Ok(*x * 10)

def add_ten(total: i64, value: Result[i64, OverflowError[i64]]) -> Result[i64, OverflowError[i64]]:
    Ok(total + value?)

def main() -> Result[(), AllocError | IoError | bytes_mod.BytesError | OverflowError[i64]]:
    mut xs = [1, 2, 3, 4, 5]?
    mut buffer = bytes_mod.from_text("abc")?
    mut sum = 0
    print("__test_begin_no_allocations__")?
    sum += total(&xs[1:4])?
    for x in &mut xs[:2]:
        *x += 1
    view = &xs[-2:]
    sum += view[0] + len(&view[1:])
    if &xs[:1] == &xs[1:2]:
        sum += 100
    tail = &mut buffer[1:]
    tail[0] = 66
    tail.swap(0, 0)
    (&mut xs[2:]).swap(0, -1)
    (&mut xs[2:]).swap(-1, 0)
    sum += i64(tail[1])
    sum += iter(&xs[1:4]).filter(even).count() + iter(&xs[:]).map(ten).try_fold(0, add_ten)?
    for b in &buffer:
        sum += i64(*b)
    print("__test_end_no_allocations__")?
    print(sum, xs, buffer.to_text()?)?
    Ok(())
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).ends_with("546 [2, 3, 3, 4, 5] aBc\n"),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

/// Searching and reversing a view allocate nothing, for scalar and string
/// elements; copying a view reserves its storage before the first element
/// (issue #866).
#[cfg(feature = "runtime-checks")]
#[test]
fn view_searches_add_no_allocations() {
    let output = support::run(
        r#"
def main() -> Result[(), AllocError | IoError]:
    mut xs = [1, 2, 3, 2]?
    names = ["a", "b"]?
    print("__test_begin_no_allocations__")?
    v = &xs[1:]
    found = 2 in v and "b" in &names[:] and 9 not in v
    n = v.count(2)
    m = (&names[:]).count("a")
    first = v.find(2)
    last = v.rfind(2)
    (&mut xs[:]).reverse()
    print("__test_end_no_allocations__")?
    print(found, n, m, first, last, xs)?
    print("__test_fail_allocations_after_0__")?
    copied = list(&xs[:])
    w = &names[:]
    part = w[1:]
    print("__test_restore_allocations__")?
    print(copied.is_err(), part.is_err())?
    Ok(())
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("True 2 1 Option[i64].Some(0) Option[i64].Some(2) [2, 3, 2, 1]\n"),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).ends_with("True True\n"),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

/// A copy of a view that fails part-way, after its storage is reserved,
/// returns `AllocError`, drops the partial copy, and leaves the source
/// intact; the exit leak check covers the `Shared` counts (issue #866).
#[cfg(feature = "runtime-checks")]
#[test]
fn view_copies_recover_from_failure_mid_copy() {
    let mut outcomes = Vec::new();
    for budget in 0..12 {
        let output = support::run(&format!(
            r#"
class P:
    a: i64
    b: list[i64]

def main() -> Result[(), AllocError | IoError]:
    ps = [P(1, [1]?), P(2, [2, 3]?), P(3, [4]?)]?
    hs = [Shared(1)?, Shared(2)?]?
    handles = &hs[:]
    print("__test_fail_allocations_after_{budget}__")?
    copied = list(&ps[:])
    print("__test_restore_allocations__")?
    print("__test_fail_allocations_after_{budget}__")?
    shared = handles[:]
    print("__test_restore_allocations__")?
    print(copied.is_err(), shared.is_err())?
    drop(copied)
    drop(shared)
    print(ps, *hs[0], *hs[1])?
    Ok(())
"#
        ));
        assert!(
            output.status.success(),
            "budget {budget}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            stdout.ends_with("[P(a=1, b=[1]), P(a=2, b=[2, 3]), P(a=3, b=[4])] 1 2\n"),
            "budget {budget}: {stdout}"
        );
        outcomes.push(stdout.lines().rev().nth(1).unwrap_or("").to_owned());
    }
    // The reservation takes the first two allocations, so a budget of 2
    // fails while copying the first element's list; `share()` allocates
    // nothing, so a `Shared` copy fails only in its reservation.
    assert_eq!(outcomes[0], "True True", "{outcomes:?}");
    assert!(outcomes[2].starts_with("True"), "{outcomes:?}");
    assert_eq!(outcomes[11], "False False", "{outcomes:?}");
}

/// Byte-reading std operations take `&[u8]` (B90 phase 3), so a `list[u8]`
/// view, part of a buffer and a literal pass where `ByteSource` rejected a
/// list and needed `start`/`stop` for a range.
#[test]
fn byte_reading_operations_take_any_byte_view() {
    let stdout = support::run_file_stdout(
        r#"
import std.bytes

def main() -> Result[(), std.bytes.BytesError | AllocError | IoError]:
    xs = [104u8, 105u8]?
    mut buffer = std.bytes.from_text("a")?
    buffer.extend(&xs)?
    buffer.extend(&xs[1:])?
    tail = std.bytes.from_text("xyz")?
    buffer.extend(&tail[-2:])?
    buffer.extend(b"!")?
    buffer.extend(&tail[5:9])?
    print(buffer, buffer.matches(1, &xs), buffer.find_bytes(&tail[1:], 0, buffer.len()))?
    Ok(())
"#,
    );
    assert_eq!(stdout.trim_end(), "b\"ahiiyz!\" True Option[i64].Some(4)");
}

/// `ByteSource` is removed (B90 phase 3); naming it points to `&[u8]`.
#[test]
fn naming_byte_source_points_to_byte_views() {
    for source in [
        "from std.bytes import ByteSource\n\ndef main() -> ():\n    pass\n",
        "import std.bytes\n\ndef f[S: std.bytes.ByteSource](x: &S) -> ():\n    pass\n\ndef main() -> ():\n    pass\n",
    ] {
        let error = support::check_file_error(source);
        assert!(
            error.contains("`std.bytes.ByteSource` was removed") && error.contains("`&[u8]`"),
            "{error}"
        );
    }
}

/// A shared view argument may view a call result, which is held until the
/// end of the statement, and a literal slice views static data.
#[test]
fn view_arguments_hold_call_results_and_slice_literals() {
    let stdout = support::run_file_stdout(
        r#"
import std.bytes

def total(xs: &[u8]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for x in xs:
        sum += i64(*x)
    Ok(sum)

def main() -> Result[(), std.bytes.BytesError | AllocError | IoError | OverflowError[i64]]:
    mut buffer = std.bytes.empty()?
    for word in ["ab", "cd"]?:
        buffer.extend(&std.bytes.from_text(word)?[1:])?
    buffer.extend(&b"GET /"[:3])?
    print(buffer, total(&[1u8, 2u8]?)?, total(&std.bytes.from_text("ab")?)?)?
    Ok(())
"#,
    );
    assert_eq!(stdout.trim_end(), "b\"bdGET\" 3 195");
}

#[test]
fn held_call_results_must_be_viewable() {
    let error = support::check_file_error(
        "import std.bytes\n\ndef f() -> i64:\n    1\n\n\
         def main() -> Result[(), std.bytes.BytesError | AllocError]:\n    \
         mut b = std.bytes.empty()?\n    b.extend(&f())?\n    Ok(())\n",
    );
    assert!(
        error.contains(
            "this parameter takes a slice view of a list, Bytes, bytes, or str value, got i64"
        ),
        "{error}"
    );
}

/// A shared view parameter lends a bare owned argument as `&` would
/// (issue #865): whole lists, projected owners, references, generic
/// elements, `Bytes`, `bytes` literals and call or `?` results. Nothing is
/// copied, and the owner stays usable or movable afterwards.
#[test]
fn shared_view_parameters_lend_bare_owners() {
    let stdout = support::run_file_stdout(
        r#"
import std.bytes

class Bag:
    items: list[i64]

def width(xs: &[i64]) -> i64:
    len(xs)

def first[T](xs: &[T]) -> &T:
    &xs[0]

def octets(data: &[u8]) -> i64:
    len(data)

def make() -> Result[list[i64], AllocError]:
    [4, 5, 6]

def eat(xs: list[i64]) -> i64:
    len(xs)

def main() -> Result[(), std.bytes.BytesError | AllocError | IoError]:
    xs = [1, 2]?
    r = &xs
    bag = Bag([7, 8, 9]?)
    buffer = std.bytes.from_bytes(b"abcd")?
    names = ["ada", "bob"]?
    print(width(xs), width(r), width(bag.items), *first(bag.items), *first(names))?
    print(octets(buffer), octets(b"xyz"), width(make()?), width([1, 2, 3, 4, 5]?))?
    handle = Shared([1, 2, 3]?)?
    print(std.bytes.from_bytes(buffer)?, width(handle), eat(xs))?
    Ok(())
"#,
    );
    assert_eq!(stdout.trim_end(), "2 2 3 7 ada\n4 3 3 5\nb\"abcd\" 3 2");
}

/// A bare temporary lent to a view parameter is held to the end of the
/// statement and released when a later argument's `?` returns early.
#[test]
fn bare_view_temporaries_are_released_on_a_later_error() {
    let output = support::run(
        r#"
class Res:
    name: str
    def __del__(self) -> ():
        print("drop", self.name).unwrap()

def count(xs: &[Res]) -> i64:
    len(xs)

def fail() -> Result[i64, str]:
    Err("stop")

def main() -> Result[(), AllocError | IoError | str]:
    print(count([Res("a"), Res("b")]?), fail()?)?
    Ok(())
"#,
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout, "drop a\ndrop b\n");
    assert!(!output.status.success());
}

/// The implicit loan conflicts like a written `&xs`, and exclusive access is
/// never inferred.
#[rstest]
#[case(
    "def both(xs: &[i64], ys: &mut list[i64]) -> ():\n    pass\nmut xs = [1, 2].unwrap()\nboth(xs, &mut xs)",
    "cannot modify or exclusively borrow `xs` while"
)]
#[case(
    "def width(xs: &[i64]) -> i64:\n    0\nxs = [1, 2].unwrap()\nys = xs\nn = width(xs)",
    "use of moved binding `xs`"
)]
#[case(
    "def width(xs: &[i64]) -> i64:\n    0\ndef make() -> i64:\n    1\nn = width(make())",
    "this parameter takes a slice view: pass `&xs` for a whole list or buffer"
)]
fn bare_view_arguments_follow_explicit_borrow_rules(#[case] body: &str, #[case] expected: &str) {
    let error = support::check_error(body);
    assert!(error.contains(expected), "{body}\n{error}");
}

/// A function or method call returning `&list[T]` or `&mut list[T]` converts
/// to the whole view. Shared results were accepted where the parameter took
/// `&list[T]`; `&mut` results are newly accepted. The
/// returned reference keeps its loan, so conflicts are still reported.
#[test]
fn reference_call_results_convert_to_views() {
    support::assert_stdout(
        r#"
import std.random
import std.simd as simd

class Bag:
    values: list[f64]
    ints: list[i64]

    def vals(self: &Bag) -> &list[f64]:
        &self.values

    def ints_mut(self: &mut Bag) -> &mut list[i64]:
        &mut self.ints

    def maybe(self: &Bag) -> Result[&list[f64], AllocError]:
        Ok(&self.values)

def make() -> Result[Bag, AllocError]:
    Ok(Bag([5.0, 6.0]?, [1]?))

def pick(bag: &Bag) -> &list[f64]:
    &bag.values

def pick_mut(bag: &mut Bag) -> &mut list[f64]:
    &mut bag.values

def ints(bag: &mut Bag) -> &mut list[i64]:
    &mut bag.ints

def width(xs: &[f64]) -> i64:
    len(xs)

def main() -> Result[(), AllocError | IoError]:
    mut bag = Bag([1.0, 2.0, 3.0]?, [1, 2]?)
    print(width(pick(&bag)))?
    v = simd.load_f64x2(pick(&bag), 1).unwrap()
    print(v.store(pick_mut(&mut bag), 0), bag.values)?
    mut rng = std.random.seeded(1u64)
    rng.shuffle(ints(&mut bag))
    rng.shuffle(bag.ints_mut())
    print(len(bag.ints), width(bag.vals()), simd.load_f64x2(make()?.vals(), 0))?
    print(simd.load_f64x2(bag.maybe()?, 1), width(&bag.maybe()?[1:]))?
    Ok(())
"#,
        "3\nTrue [2.0, 3.0, 3.0]\n2 3 Option[std.simd.f64x2].Some(std.simd.f64x2.Lanes(5.0, 6.0))\n\
         Option[std.simd.f64x2].Some(std.simd.f64x2.Lanes(3.0, 3.0)) 2\n",
    );
}

#[rstest]
#[case(
    "both(pick(&bag), pick_mut(&mut bag))",
    "conflicting borrow: cannot modify or exclusively borrow `bag.values[:]` while"
)]
#[case(
    "shuffle(pick(&bag))",
    "the call returns a shared reference `&list[f64]`; call one returning `&mut`"
)]
fn reference_call_results_keep_their_permissions(#[case] call: &str, #[case] expected: &str) {
    let source = format!(
        "class Bag:\n    values: list[f64]\n\
         def pick(bag: &Bag) -> &list[f64]:\n    &bag.values\n\
         def pick_mut(bag: &mut Bag) -> &mut list[f64]:\n    &mut bag.values\n\
         def both(a: &[f64], b: &mut [f64]) -> ():\n    pass\n\
         def shuffle(a: &mut [f64]) -> ():\n    pass\n\
         def main() -> ():\n    mut bag = Bag([1.0].unwrap())\n    {call}\n"
    );
    let error = support::check_file_error(&source);
    assert!(error.contains(expected), "{source}\n{error}");
}

/// `*r` names the owner a reference refers to, so it is lent like the owner
/// at a shared view parameter, as at a `&list[T]` parameter.
#[test]
fn dereferenced_owners_are_lent_to_view_parameters() {
    support::assert_stdout(
        "def width(xs: &[i64]) -> i64:\n    len(xs)\n\
         def inspect(xs: &list[i64]) -> i64:\n    len(xs)\n\
         xs = [1, 2, 3].unwrap()\nr = &xs\nprint(width(*r), inspect(*r)).unwrap()",
        "3 3\n",
    );
}

/// Text reaches a byte view through `as_bytes()`, never implicitly.
#[test]
fn bare_text_at_byte_views_suggests_as_bytes() {
    let error = support::check_error(
        "def width(data: &[u8]) -> i64:\n    len(data)\ns = \"abc\"\nn = width(s)",
    );
    assert!(
        error.contains("a `str` is text, so pass `s.as_bytes()` for its UTF-8 bytes"),
        "{error}"
    );
}

// Issue #931: a slice whose written bounds satisfy `0 <= start <= stop <= len`
// skips the clamps; every other combination still clamps as before.
#[test]
fn runtime_bounds_clamp_outside_the_in_range_path() {
    support::assert_stdout(
        r#"
import std.bytes as by

def size(xs: &list[i64], start: i64, stop: i64) -> i64:
    part = &xs[start:stop]
    len(part)

def first(xs: &list[i64], start: i64, stop: i64) -> i64:
    part = &xs[start:stop]
    if len(part) == 0:
        return 0
    part[0]

def tail(xs: &list[i64], start: i64) -> i64:
    part = &xs[start:]
    len(part)

def head(xs: &list[i64], stop: i64) -> i64:
    part = &xs[:stop]
    len(part)

def nested(xs: &list[i64], start: i64, stop: i64) -> i64:
    rest = &xs[1:]
    part = &rest[start:stop]
    len(part)

def count(data: &by.Bytes, start: i64, stop: i64) -> i64:
    part = &data[start:stop]
    len(part)

def main() -> Result[(), AllocError | IoError | by.BytesError]:
    xs = [1, 2, 3, 4, 5]?
    print(size(&xs, 0, 5), size(&xs, 1, 3), size(&xs, 2, 2), size(&xs, 5, 5))?
    print(first(&xs, 0, 5), first(&xs, 1, 3), first(&xs, 4, 5), first(&xs, 5, 5))?
    print(size(&xs, 3, 1), size(&xs, 0, 6), size(&xs, 6, 9), size(&xs, -2, 5), size(&xs, 1, -1))?
    print(first(&xs, 3, 1), first(&xs, 0, 6), first(&xs, 6, 9), first(&xs, -2, 5), first(&xs, 1, -1))?
    print(size(&xs, -9, 2), size(&xs, -9, -7), size(&xs, i64.MIN, i64.MAX), size(&xs, i64.MAX, i64.MIN))?
    print(tail(&xs, 0), tail(&xs, 5), tail(&xs, 6), tail(&xs, -1), tail(&xs, -9))?
    print(head(&xs, 0), head(&xs, 5), head(&xs, 6), head(&xs, -1), head(&xs, -9))?
    print(nested(&xs, 0, 4), nested(&xs, 1, 5), nested(&xs, -1, 4), nested(&xs, 3, 2))?
    data = by.from_text("abcde")?
    print(count(&data, 0, 5), count(&data, 2, 9), count(&data, -1, 5), count(&data, 4, 1), count(&data, 5, 5))?
    Ok(())
"#,
        "5 2 0 0\n1 2 5 0\n0 5 0 2 3\n0 1 0 4 2\n2 0 5 0\n5 0 0 1 5\n0 5 5 4 0\n4 3 1 0\n5 3 1 0 0\n",
    );
}
