//! `std.alloc.StaticList`: a list whose capacity is a type argument and whose
//! storage is inline, so construction is infallible and never allocates.
mod support;
use support::assert_visible_stdout as native;

fn check_error(source: &str, expected: &str) {
    let error = support::check_file_error(source);
    assert!(error.contains(expected), "expected {expected}: {error}");
}

#[test]
fn operations_respect_the_static_capacity() {
    native(
        r#"from std.alloc import StaticList, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut xs = StaticList[i64, 3]()
    xs.append(1).unwrap()
    xs.insert(0, 0).unwrap()
    match xs.extend([5, 6]?):
        case Ok(_):
            print("extended")?
        case Err(CapacityError.Full(back)):
            print(f"rejected {back}"?)?
    print(xs.reserve(1).is_ok(), xs.reserve(2).is_ok(), xs.reserve(-1).is_ok())?
    mut ys = copy(xs)?
    ys.append(9).unwrap()
    print(f"{xs} {ys} {ys.capacity()} {ys.remaining()} {ys.is_full()} {len(ys)}"?)?
    print(ys.append(10).is_err(), ys.pop(), ys.pop(0), ys.get(0), ys.get(5))?
    ys.clear()
    print(ys, ys.capacity(), ys.is_empty())?
    zero = StaticList[i64, 0]()
    print(zero.is_full(), zero.capacity(), zero)?
    mut words = StaticList[str, 2]()
    words.append("a").unwrap()
    words.append("b").unwrap()
    words.swap(0, 1)
    print(words)?
    words.reverse()
    print(words)?
    Ok(())
"#,
        "rejected [5, 6]\nTrue False False\n[0, 1] [0, 1, 9] 3 0 True 3\nTrue Option[i64].Some(9) Option[i64].Some(0) Option[i64].Some(1) Option[i64].Nothing\n[] 3 True\nTrue 0 []\n[\"b\", \"a\"]\n[\"a\", \"b\"]",
    );
}

#[test]
fn affine_elements_are_destroyed_once() {
    native(
        r#"from std.alloc import StaticList, CapacityError

class Token:
    id: i64

    def __del__(self) -> ():
        match print("drop", self.id):
            case _:
                pass

def make() -> StaticList[Token, 2]:
    mut ts = StaticList[Token, 2]()
    ts.append(Token(1)).unwrap()
    ts.append(Token(2)).unwrap()
    ts

def main() -> Result[(), AllocError | IoError]:
    mut ts = make()
    match ts.append(Token(3)):
        case Ok(_):
            pass
        case Err(CapacityError.Full(t)):
            print("back", t.id)?
    match ts.insert(0, Token(4)):
        case Ok(_):
            pass
        case Err(CapacityError.Full(t)):
            print("insert back", t.id)?
    match ts.extend([Token(5)]?):
        case Ok(_):
            pass
        case Err(CapacityError.Full(back)):
            print("extend back", len(back))?
    match ts.pop(0):
        case Some(t):
            print("popped", t.id, ts[0].id)?
        case Nothing:
            pass
    ts.insert(0, Token(6)).unwrap()
    ts.clear()
    print("cleared")?
    ts.append(Token(7)).unwrap()
    print("end")?
    Ok(())
"#,
        "back 3\ndrop 3\ninsert back 4\ndrop 4\nextend back 1\ndrop 5\npopped 1 2\ndrop 1\ndrop 2\ndrop 6\ncleared\nend\ndrop 7",
    );
}

#[test]
fn fields_elements_moves_and_nested_lists() {
    native(
        r#"from std.alloc import StaticList

class Token:
    id: i64

    def __del__(self) -> ():
        match print("drop", self.id):
            case _:
                pass

class Point:
    x: i64
    name: str

class Holder:
    tag: i64
    items: StaticList[Point, 3]

def holder(n: i64) -> Result[Holder, AllocError]:
    mut h = Holder(n, StaticList[Point, 3]())
    h.items.append(Point(n, ("first point, " + "long enough to allocate")?)).unwrap()
    h.items.append(Point(n, "second")).unwrap()
    h.items.insert(0, Point(n, "inserted")).unwrap()
    Ok(h)

def main() -> Result[(), AllocError | IoError]:
    # Growing the list moves each holder, and with it the inline points.
    mut hs: list[Holder] = []?
    for i in range(20):
        hs.append(holder(i)?)?
    print(hs[19].items[0].name, hs[19].items[1].name, hs[3].items[2].x)?
    match hs[5].items.pop(0):
        case Some(p):
            print(p.name, hs[5].items[0].name, len(hs[5].items))?
        case Nothing:
            pass
    mut tokens: list[StaticList[Token, 2]] = []?
    tokens.append(StaticList[Token, 2]())?
    tokens[0].append(Token(1)).unwrap()
    tokens.append(StaticList[Token, 2]())?
    tokens[1].append(Token(2)).unwrap()
    moved = tokens.pop()
    print("moved", len(tokens))?
    mut nested = StaticList[StaticList[str, 2], 2]()
    mut inner = StaticList[str, 2]()
    inner.append(("deep string, " + "long enough to allocate")?).unwrap()
    nested.append(inner).unwrap()
    c = copy(nested)?
    print(c, nested == c, len(c[0]))?
    drop(moved)
    print("end")?
    Ok(())
"#,
        "inserted first point, long enough to allocate 3\ninserted first point, long enough to allocate 2\nmoved 1\n[[\"deep string, long enough to allocate\"]] True 1\ndrop 2\nend\ndrop 1",
    );
}

#[test]
fn views_iteration_indexing_and_shuffle() {
    native(
        r#"from std.alloc import StaticList
import std.random

def total(xs: &[i64]) -> i64:
    mut t = 0
    for x in xs:
        unchecked:
            t += *x
    t

def main() -> Result[(), AllocError | IoError]:
    mut xs = StaticList[i64, 4]()
    for n in range(4):
        xs.append(n).unwrap()
    xs[0] = 7
    print(len(xs), xs[0], xs[-1], total(&xs), total(&xs[1:3]))?
    for x in &mut xs:
        unchecked:
            *x += 1
    for x in &xs:
        print(*x)?
    mut rng = std.random.seeded(1)
    rng.shuffle(&mut xs)
    print(total(&xs), xs.capacity())?
    Ok(())
"#,
        "4 7 3 13 3\n8\n2\n3\n4\n17 4",
    );
}

#[test]
fn one_protocol_accepts_list_and_static_list() {
    native(
        r#"from std.alloc import StaticList

protocol Buffer:
    type Item
    type Error

    def append(self: &mut Buffer, value: Item) -> Result[(), Error]:
        pass

    def len(self) -> i64:
        pass

def fill[B: Buffer](out: &mut B, a: B.Item, b: B.Item) -> Result[i64, B.Error]:
    out.append(a)?
    out.append(b)?
    Ok(out.len())

def main() -> Result[(), AllocError | IoError]:
    mut words: list[str] = []?
    print(fill(&mut words, "a", "b")?)?
    mut tight = StaticList[str, 1]()
    print(str.repr(fill(&mut tight, "a", "b"))?, tight)?
    Ok(())
"#,
        "2\nResult[i64, std.alloc.CapacityError[str]].Err(std.alloc.CapacityError[str].Full(\"b\")) [\"a\"]",
    );
}

#[test]
fn list_search_sort_membership_and_equality() {
    native(
        r#"from std.alloc import StaticList

class Wrapper:
    items: StaticList[i64, 4]

def main() -> Result[(), AllocError | IoError]:
    mut xs = StaticList[i64, 4]()
    for value in [3, 1, 3]?:
        xs.append(value).unwrap()
    print(xs.count(3), xs.find(3), xs.rfind(3), xs.find(9))?
    match xs.get_ref(0):
        case Some(first):
            print(*first)?
        case Nothing:
            pass
    match xs.get_mut(-1):
        case Some(last):
            *last = 7
        case Nothing:
            pass
    xs.sort()
    print(xs, 7 in xs, 9 not in xs)?
    xs.sort(True)
    (&mut xs[:]).sort_by_key(def(x: &i64) -> i64: *x)
    mut ys = StaticList[i64, 4]()
    for value in [1, 3, 7]?:
        ys.append(value).unwrap()
    print(xs == ys, xs != ys, &xs == &ys)?
    print(Wrapper(copy(xs)?) == Wrapper(ys))?
    Ok(())
"#,
        "2 Option[i64].Some(0) Option[i64].Some(2) Option[i64].Nothing\n3\n[1, 3, 7] True True\nTrue False True\nTrue",
    );
}

/// A store of records keeps a value word per row that addresses the row's
/// payload, so swapping, sorting, reversing or shuffling rows must repair it
/// in a list of static lists and in a static list of static lists.
#[test]
fn moving_rows_of_record_stores_keeps_their_payloads() {
    native(
        r#"from std.alloc import StaticList
import std.random

class Point:
    x: i64
    name: str

def one(i: i64) -> Result[StaticList[Point, 2], AllocError]:
    mut s = StaticList[Point, 2]()
    s.append(Point(i, f"point {i} with a heap-allocated name"?)).unwrap()
    Ok(s)

def first(s: &StaticList[Point, 2]) -> i64:
    s[0].x

def xs(s: &StaticList[StaticList[Point, 2], 3]) -> Result[(), IoError]:
    print(s[0][0].x, s[1][0].x, s[2][0].x)?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut hs: list[StaticList[Point, 2]] = []?
    for i in range(3):
        hs.append(one(i)?)?
    hs.swap(0, 2)
    print(first(&hs[0]), first(&hs[2]), hs[0][0].name)?
    hs.sort_by_key(first)
    print(first(&hs[0]), first(&hs[2]))?
    hs.reverse()
    mut rng = std.random.seeded(3)
    rng.shuffle(&mut hs)
    hs.sort_by_key(first)
    c = copy(hs)?
    print(c == hs, hs[1][0].name)?
    drop(hs.pop())
    print(len(hs), c[2][0].name)?

    mut n = StaticList[StaticList[Point, 2], 3]()
    for i in range(2):
        n.append(one(i)?).unwrap()
    n.insert(0, one(2)?).unwrap()
    xs(&n)?
    n.swap(0, 2)
    xs(&n)?
    n.reverse()
    xs(&n)?
    rng.shuffle(&mut n)
    mut view = &mut n[:]
    view.sort_by_key(first)
    xs(&n)?
    d = copy(n)?
    print(d == n, n[2][0].name)?
    drop(n.pop(0))
    print(len(n), d)?
    Ok(())
"#,
        r#"2 0 point 2 with a heap-allocated name
0 2
True point 1 with a heap-allocated name
2 point 2 with a heap-allocated name
2 0 1
1 0 2
2 0 1
0 1 2
True point 2 with a heap-allocated name
2 [[Point(x=0, name="point 0 with a heap-allocated name")], [Point(x=1, name="point 1 with a heap-allocated name")], [Point(x=2, name="point 2 with a heap-allocated name")]]"#,
    );
}

/// A sort key receives a reference to each row. A value with inline storage,
/// such as a static list inside an option, result or enum, keeps that storage
/// after its slot, so the reference must name the row rather than a copy of
/// its value word.
#[test]
fn sort_keys_see_the_inline_storage_of_each_row() {
    native(
        r#"from std.alloc import StaticList
import std.alloc
from std.fmt import Formatter

class Point:
    x: i64
    name: str

enum Held:
    Empty
    Pair(i64, StaticList[Point, 2])

    pub def display[W](self, out: &mut Formatter[W]) -> Result[(), FormatError]:
        match self:
            case Held.Pair(_, s):
                out.format(f"pair {s[0].name}")
            case Held.Empty:
                out.format(f"empty")

def one(i: i64) -> Result[StaticList[Point, 2], AllocError]:
    mut s = StaticList[Point, 2]()
    s.append(Point(i, f"point {i} with a heap-allocated name"?)).unwrap()
    Ok(s)

def oid(o: &Option[StaticList[Point, 2]]) -> i64:
    match o:
        case Some(s):
            s[0].x
        case Nothing:
            -1

def nid(o: &Option[Option[StaticList[Point, 2]]]) -> i64:
    match o:
        case Some(Some(s)):
            s[0].x
        case _:
            -1

def rid(r: &Result[StaticList[Point, 2], str]) -> i64:
    match r:
        case Ok(s):
            s[0].x
        case Err(_):
            -1

def hid(h: &Held) -> i64:
    match h:
        case Held.Pair(_, s):
            s[0].x
        case Held.Empty:
            -1

def keys(os: &[Option[StaticList[Point, 2]]]) -> Result[(), IoError]:
    print(oid(&os[0]), oid(&os[1]), oid(&os[2]), oid(&os[3]))?
    Ok(())

def main() -> Result[(), AllocError | IoError | FormatError]:
    mut os: list[Option[StaticList[Point, 2]]] = []?
    for i in [2, -1, 0, 1]?:
        if i < 0:
            os.append(Nothing)?
        else:
            os.append(Some(one(i)?))?
    os.sort_by_key(oid)
    keys(&os)?
    os.sort_stable_by_key(oid, descending=True)?
    keys(&os)?
    mut view = &mut os[1:]
    view.sort_by_key(oid)
    keys(&os)?
    mut whole = &mut os[:]
    whole.sort_stable_by_key(oid)?
    keys(&os)?
    workspace = std.alloc.system()
    workspace.sort_stable_by_key(&mut os, oid, descending=True)?
    keys(&os)?
    print(os[0])?

    mut ns: list[Option[Option[StaticList[Point, 2]]]] = []?
    for i in [2, 0, 1]?:
        ns.append(Some(Some(one(i)?)))?
    ns.append(Some(Nothing))?
    ns.sort_by_key(nid)
    print(nid(&ns[0]), nid(&ns[1]), nid(&ns[3]))?

    mut rs: list[Result[StaticList[Point, 2], str]] = []?
    for i in [2, 0, 1]?:
        rs.append(Ok(one(i)?))?
    rs.append(Err("none"))?
    rs.sort_stable_by_key(rid)?
    print(rid(&rs[0]), rid(&rs[1]), rid(&rs[3]))?

    mut hs: list[Held] = []?
    hs.append(Held.Pair(3, one(3)?))?
    hs.append(Held.Empty)?
    hs.append(Held.Pair(1, one(1)?))?
    hs.sort_by_key(hid)
    print(hs)?
    print(f"{hs[2]}"?)?
    Ok(())
"#,
        r#"-1 0 1 2
2 1 0 -1
2 -1 0 1
-1 0 1 2
2 1 0 -1
Option[std.alloc.StaticList[Point, 2]].Some([Point(x=2, name="point 2 with a heap-allocated name")])
-1 0 2
-1 0 2
[Held.Empty, Held.Pair(1, [Point(x=1, name="point 1 with a heap-allocated name")]), Held.Pair(3, [Point(x=3, name="point 3 with a heap-allocated name")])]
pair point 3 with a heap-allocated name"#,
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn construction_filling_moving_and_dropping_never_allocate() {
    native(
        r#"from std.alloc import StaticList

class Holder:
    items: StaticList[i64, 32]

def build() -> StaticList[i64, 32]:
    mut xs = StaticList[i64, 32]()
    for n in range(32):
        xs.append(n).unwrap()
    xs

def work() -> i64:
    mut sum = 0
    mut xs = build()
    for round in range(3):
        unchecked:
            sum += xs[31]
        for x in &xs:
            unchecked:
                sum += *x
        xs.clear()
        for n in range(32):
            xs.append(n).unwrap()
    h = Holder(xs)
    unchecked:
        sum += len(h.items)
    sum

def main() -> Result[(), AllocError | IoError]:
    print("__test_begin_no_allocations__")?
    print("__test_fail_allocations_after_0__")?
    sum = work()
    print("__test_restore_allocations__")?
    print("__test_end_no_allocations__")?
    print(sum)?
    Ok(())
"#,
        "1613",
    );
}

#[test]
fn capacity_limits_are_compile_errors() {
    check_error(
        "from std.alloc import StaticList\n\ndef main() -> ():\n    xs = StaticList[i64, -1]()\n",
        "a static collection's capacity must be nonnegative",
    );
    let error = support::check_file_error(
        "from std.alloc import StaticList\n\ndef main() -> ():\n    xs = StaticList[i64, 8193]()\n",
    );
    assert!(
        error.contains("cannot instantiate `std.alloc.StaticList[i64, 8193]`")
            && error.contains("exceeds the inline storage limit of 65536 bytes")
            && error.contains("FixedList[T].with_capacity(n)"),
        "{error}"
    );
}

/// The capacity is part of the type, so only equal types compare, as for
/// arrays of different lengths.
#[test]
fn equality_requires_the_same_capacity() {
    check_error(
        "from std.alloc import StaticList\n\ndef main() -> ():\n    a = StaticList[i64, 3]()\n    b = StaticList[i64, 4]()\n    _ = a == b\n",
        "expected std.alloc.StaticList[i64, 3], got std.alloc.StaticList[i64, 4]",
    );
    native(
        r#"from std.alloc import StaticList

def same(x: &StaticList[i64, 3], y: &StaticList[i64, 3]) -> bool:
    x == y

def main() -> Result[(), AllocError | IoError]:
    mut a = StaticList[i64, 3]()
    a.append(1).unwrap()
    b = copy(a)?
    print(a == b, a != b, same(&a, &b), &a == &b)?
    Ok(())
"#,
        "True False True True",
    );
}

#[test]
fn storage_and_slot_store_are_private() {
    check_error(
        "def main() -> ():\n    xs = __Slots[i64, 2]()\n",
        "`__Slots` is reserved for the standard library; use `StaticList[T, N]` from `std.alloc`",
    );
    check_error(
        r#"from std.alloc import StaticList

def main() -> Result[(), AllocError | IoError]:
    xs = StaticList[i64, 2]()
    print(len(&xs._items[:]))?
    Ok(())
"#,
        "`std.alloc.StaticList._items` is private",
    );
    check_error(
        "from std.alloc import StaticList\n\ndef main() -> ():\n    mut xs = StaticList[i64, 2]()\n    xs.append(1).unwrap()\n    t = xs._items[0]\n",
        "`std.alloc.StaticList._items` is private",
    );
}

#[test]
fn borrows_through_the_storage_projection_are_checked() {
    let program = |body: &str| {
        format!(
            "from std.alloc import StaticList\n\ndef main() -> Result[(), AllocError | IoError]:\n    mut xs = StaticList[str, 3]()\n    xs.append(\"a\").unwrap()\n{body}    Ok(())\n"
        )
    };
    check_error(
        &program("    v = &xs[:]\n    xs.clear()\n    print(len(v))?\n"),
        "cannot modify or exclusively borrow `xs` while `xs[:]` is borrowed",
    );
    check_error(
        &program("    r = &xs[0]\n    drop(xs.pop())\n    print(*r)?\n"),
        "cannot modify or exclusively borrow `xs` while",
    );
    check_error(
        &program("    for x in &xs:\n        xs.clear()\n        print(*x)?\n"),
        "cannot modify or exclusively borrow `xs` while it is borrowed",
    );
    check_error(
        "from std.alloc import StaticList\n\nclass Token:\n    id: i64\n\ndef main() -> ():\n    mut ts = StaticList[Token, 2]()\n    ts.append(Token(1)).unwrap()\n    t = ts[0]\n",
        "cannot move an element out of a static collection; borrow it with `&xs[i]`",
    );
}
