//! `std.alloc.FixedList`: a list whose capacity is chosen once. Insertion
//! beyond it returns the value in `CapacityError.Full` instead of growing.
mod support;
use support::assert_visible_stdout as native;

fn check_error(source: &str, expected: &str) {
    let error = support::check_file_error(source);
    assert!(error.contains(expected), "expected {expected}: {error}");
}

#[test]
fn operations_respect_the_fixed_capacity() {
    native(
        r#"from std.alloc import FixedList, CapacityError
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    mut xs = FixedList[i64].with_capacity(3)?
    xs.append(1).unwrap()
    xs.insert(0, 0).unwrap()
    match xs.extend([5, 6]?):
        case Ok(_):
            print("extended")?
        case Err(CapacityError.Full(back)):
            print(f"rejected {back}"?)?
    print(xs.reserve(1).is_ok(), xs.reserve(2).is_ok())?
    mut ys = copy(xs)?
    ys.append(9).unwrap()
    print(f"{xs} {ys} {ys.capacity()} {ys.remaining()} {ys.is_full()} {len(ys)}"?)?
    print(ys.append(10).is_err(), ys.pop(), ys.pop(0), ys.get(0), ys.get(5))?
    ys.clear()
    print(ys, ys.capacity(), ys.is_empty())?
    zero = FixedList[i64].with_capacity(0)?
    print(zero.is_full(), zero.capacity())?
    match FixedList[i64].with_capacity(-1):
        case Ok(_):
            print("negative accepted")?
        case Err(e):
            print(e)?
    out = alloc.system()
    mut words = out.fixed_list[str](2)?
    words.append("a").unwrap()
    words.append("b").unwrap()
    words.swap(0, 1)
    print(words)?
    words.reverse()
    print(words)?
    Ok(())
"#,
        "rejected [5, 6]\nTrue False\n[0, 1] [0, 1, 9] 3 0 True 3\nTrue Option[i64].Some(9) Option[i64].Some(0) Option[i64].Some(1) Option[i64].Nothing\n[] 3 True\nTrue 0\nAllocError.CapacityOverflow\n[\"b\", \"a\"]\n[\"a\", \"b\"]",
    );
}

#[test]
fn rejected_and_stored_affine_elements_are_destroyed_once() {
    native(
        r#"from std.alloc import FixedList, CapacityError

class Token:
    id: i64

    def __del__(self) -> ():
        match print("drop", self.id):
            case _:
                pass

def main() -> Result[(), AllocError | IoError]:
    mut ts = FixedList[Token].with_capacity(1)?
    ts.append(Token(1)).unwrap()
    match ts.append(Token(2)):
        case Ok(_):
            pass
        case Err(CapacityError.Full(t)):
            print("back", t.id)?
    print("end")?
    Ok(())
"#,
        "back 2\ndrop 2\nend\ndrop 1",
    );
}

#[test]
fn views_iteration_indexing_and_shuffle() {
    native(
        r#"from std.alloc import FixedList
import std.random

def total(xs: &[i64]) -> i64:
    mut t = 0
    for x in xs:
        unchecked:
            t += *x
    t

def main() -> Result[(), AllocError | IoError]:
    mut xs = FixedList[i64].with_capacity(4)?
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
fn one_protocol_accepts_list_and_fixed_list() {
    native(
        r#"from std.alloc import FixedList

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
    mut fixed = FixedList[str].with_capacity(3)?
    print(str.repr(fill(&mut fixed, "a", "b"))?)?
    mut tight = FixedList[str].with_capacity(1)?
    print(str.repr(fill(&mut tight, "a", "b"))?, tight)?
    Ok(())
"#,
        "2\nResult[i64, std.alloc.CapacityError[str]].Ok(2)\nResult[i64, std.alloc.CapacityError[str]].Err(std.alloc.CapacityError[str].Full(\"b\")) [\"a\"]",
    );
}

#[test]
fn construction_is_the_only_allocation_from_the_given_allocator() {
    native(
        &format!(
            r#"{}
from std.alloc import FixedList

def main() -> Result[(), AllocError | IoError]:
    # As for `list_with_capacity`: the list record and its row storage.
    out = budget("fixed", 3)
    mut xs = out.fixed_list[i64](64)?
    for round in range(2):
        for n in range(64):
            xs.append(n).unwrap()
        print(len(xs), xs.append(0).is_err())?
        xs.clear()
    Ok(())
"#,
            super::test_std_alloc_set_algebra::POLICY
        ),
        "64 True\n64 True\nfixed 0 3",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn filling_reading_iterating_and_refilling_never_allocate() {
    native(
        r#"from std.alloc import FixedList

def work(xs: &mut FixedList[i64]) -> i64:
    mut sum = 0
    for round in range(3):
        for n in range(32):
            xs.append(n).unwrap()
        unchecked:
            sum += xs[31]
        for x in &*xs:
            unchecked:
                sum += *x
        xs.clear()
    sum

def main() -> Result[(), AllocError | IoError]:
    mut xs = FixedList[i64].with_capacity(32)?
    print("__test_begin_no_allocations__")?
    print("__test_fail_allocations_after_0__")?
    sum = work(&mut xs)
    print("__test_restore_allocations__")?
    print("__test_end_no_allocations__")?
    print(sum, len(xs), xs.capacity())?
    Ok(())
"#,
        "1581 0 32",
    );
}

#[test]
fn copy_keeps_capacity_but_nested_copies_are_rejected() {
    check_error(
        r#"from std.alloc import FixedList

def main() -> Result[(), AllocError | IoError]:
    xs = FixedList[i64].with_capacity(2)?
    mut outer: list[FixedList[i64]] = []?
    outer.append(xs)?
    c = copy(outer)?
    Ok(())
"#,
        "a fixed-capacity collection is copied only on its own, as `copy(xs)?`",
    );
    check_error(
        r#"from std.alloc import FixedList

def main() -> Result[(), AllocError | IoError]:
    xs = FixedList[i64].with_capacity(2)?
    zs = xs[1:]
    Ok(())
"#,
        "take a view, `&xs[a:b]`, or copy the whole value with `copy(xs)?`",
    );
}

#[test]
fn storage_and_capacity_are_private() {
    check_error(
        r#"from std.alloc import FixedList

def main() -> Result[(), AllocError | IoError]:
    xs = FixedList[i64]([1]?, 100)
    Ok(())
"#,
        "`std.alloc.FixedList.__new__` is private",
    );
    check_error(
        r#"from std.alloc import FixedList

def main() -> Result[(), AllocError | IoError]:
    xs = FixedList[i64].with_capacity(2)?
    print(xs._items)?
    Ok(())
"#,
        "`std.alloc.FixedList._items` is private",
    );
}

#[test]
fn std_only_mechanisms_are_rejected_in_user_code() {
    check_error(
        "@storage\nclass Mine:\n    items: list[i64]\n\ndef main() -> ():\n    pass\n",
        "`@storage` is reserved for the standard library",
    );
    check_error(
        "class Mine:\n    items: list[i64]\n\n    def make() -> Mine:\n        Mine([]?)\n\ndef main() -> ():\n    pass\n",
        "methods require a self receiver",
    );
    check_error(
        "def main() -> Result[(), AllocError]:\n    mut xs = list[i64].with_capacity(2)?\n    xs.__push_within(1)\n    Ok(())\n",
        "`__push_within` is reserved for the standard library",
    );
    check_error(
        r#"from std.alloc import FixedList

def main() -> Result[(), AllocError | IoError]:
    xs = FixedList[i64].with_capacity(2)?
    ys = xs.with_capacity(3)?
    Ok(())
"#,
        "`with_capacity` is a type function: call it on the class, as `FixedList[T].with_capacity(...)`",
    );
}

#[test]
fn list_search_sort_membership_and_equality() {
    native(
        r#"from std.alloc import FixedList

class Wrapper:
    items: FixedList[i64]

class Pair:
    id: i64
    items: FixedList[i64]

def main() -> Result[(), AllocError | IoError]:
    mut xs = FixedList[i64].with_capacity(5)?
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
    print(xs)?
    mut ys = FixedList[i64].with_capacity(3)?
    for value in [1, 3, 7]?:
        ys.append(value).unwrap()
    print(xs == ys, xs != ys, &xs == &ys)?
    ys.clear()
    print(xs == ys)?
    mut zs = FixedList[i64].with_capacity(9)?
    for value in [1, 3, 7]?:
        zs.append(value).unwrap()
    print(Wrapper(copy(xs)?) == Wrapper(copy(zs)?), Pair(1, copy(xs)?) == Pair(1, zs))?
    Ok(())
"#,
        "2 Option[i64].Some(0) Option[i64].Some(2) Option[i64].Nothing\n3\n[1, 3, 7] True True\n[1, 3, 7]\nTrue False True\nFalse\nTrue True",
    );
}

#[test]
fn reserve_matches_a_growth_protocol_and_copy_accepts_references() {
    native(
        r#"from std.alloc import FixedList, CapacityError

protocol Grow:
    type Error

    def reserve(self: &mut Grow, additional: i64) -> Result[(), Error]:
        pass

    def clear(self: &mut Grow) -> ():
        pass

def prep[B: Grow](out: &mut B, n: i64) -> Result[(), B.Error]:
    out.clear()
    out.reserve(n)?
    Ok(())

def dup(r: &FixedList[i64]) -> Result[FixedList[i64], AllocError]:
    copy(r)

def main() -> Result[(), AllocError | IoError]:
    mut grows: list[i64] = []?
    prep(&mut grows, 2)?
    mut fixed = FixedList[i64].with_capacity(3)?
    print(prep(&mut fixed, 3).is_ok(), prep(&mut fixed, 4).is_ok())?
    for n in [-5, 4]?:
        match fixed.reserve(n):
            case Ok(_):
                print("ok")?
            case Err(AllocError.CapacityOverflow):
                print("overflow")?
            case Err(CapacityError.Full(_)):
                print("full")?
            case Err(_):
                print("other")?
    fixed.append(1).unwrap()
    a = copy(&fixed)?
    b = dup(&fixed)?
    print(a, a.capacity(), b, b.capacity())?
    Ok(())
"#,
        "True False\noverflow\nfull\n[1] 3 [1] 3",
    );
}

#[test]
fn insert_and_extend_return_rejected_affine_values() {
    native(
        r#"from std.alloc import FixedList, CapacityError

class Token:
    id: i64

    def __del__(self) -> ():
        match print("drop", self.id):
            case _:
                pass

def main() -> Result[(), AllocError | IoError]:
    mut ts = FixedList[Token].with_capacity(2)?
    ts.append(Token(1)).unwrap()
    match ts.extend([Token(2), Token(3)]?):
        case Ok(_):
            pass
        case Err(CapacityError.Full(back)):
            print("extend back", len(back))?
    ts.insert(0, Token(4)).unwrap()
    match ts.insert(0, Token(5)):
        case Ok(_):
            pass
        case Err(CapacityError.Full(t)):
            print("insert back", t.id)?
    print("end", ts[0].id, ts[1].id)?
    Ok(())
"#,
        "extend back 2\ndrop 2\ndrop 3\ninsert back 5\ndrop 5\nend 4 1\ndrop 4\ndrop 1",
    );
}

#[test]
fn borrows_through_the_storage_projection_are_checked() {
    let program = |body: &str| {
        format!(
            "from std.alloc import FixedList\n\ndef main() -> Result[(), AllocError | IoError]:\n    mut xs = FixedList[str].with_capacity(3)?\n    xs.append(\"a\").unwrap()\n{body}    Ok(())\n"
        )
    };
    check_error(
        &program("    v = &xs\n    xs.clear()\n    print(v[0])?\n"),
        "cannot modify or exclusively borrow `xs` while it is borrowed",
    );
    check_error(
        &program("    r = &xs[0]\n    xs.pop()\n    print(*r)?\n"),
        "cannot modify or exclusively borrow `xs` while `xs[0]` is borrowed",
    );
    check_error(
        &program("    v = &mut xs\n    xs.clear()\n    print(v)?\n"),
        "cannot modify or exclusively borrow `xs` while it is exclusively borrowed",
    );
    check_error(
        &program("    for x in &xs:\n        xs.clear()\n        print(*x)?\n"),
        "cannot modify or exclusively borrow `xs` while it is borrowed",
    );
}

#[test]
fn allocator_copy_and_field_moves_point_to_copy() {
    check_error(
        r#"from std.alloc import FixedList
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    xs = FixedList[i64].with_capacity(2)?
    ys = alloc.system().copy(&xs)?
    Ok(())
"#,
        "`Allocator.copy` cannot copy a fixed-capacity collection; use `copy(xs)?`",
    );
    check_error(
        r#"from std.alloc import FixedList

class Holder:
    items: FixedList[i64]

def take(h: &Holder) -> FixedList[i64]:
    h.items

def main() -> Result[(), AllocError | IoError]:
    Ok(())
"#,
        "copy it with copy(value.field)?",
    );
}
