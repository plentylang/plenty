//! `std.alloc.StaticSet`, `StaticDict` and `StaticBytes`: keyed collections
//! and a byte buffer whose capacity is a type argument and whose storage is
//! inline. Construction is
//! infallible and nothing they do allocates.
mod support;
use support::assert_visible_stdout as native;

fn check_error(source: &str, expected: &str) {
    let error = support::check_file_error(source);
    assert!(error.contains(expected), "expected {expected}: {error}");
}

#[test]
fn set_operations_respect_the_static_capacity() {
    native(
        r#"from std.alloc import StaticSet, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut s = StaticSet[i64, 3]()
    print(s.add(5).is_ok(), s.insert(7).unwrap(), s.insert(5).unwrap(), s.add(9).is_ok())?
    match s.add(11):
        case Ok(_):
            print("added")?
        case Err(CapacityError.Full(back)):
            print("rejected", back)?
    # A present member needs no room.
    print(s.add(5).is_ok(), s.is_full(), s.remaining(), s.capacity(), len(s))?
    print(s.reserve(0).is_ok(), s.reserve(1).is_ok(), s.reserve(-1).is_ok())?
    print(5 in s, 6 in s, 6 not in s, s)?
    print(s.discard(&7), s.discard(&7), s)?
    mut more: set[i64] = set[i64].with_capacity(2)?
    more.add(1)?
    more.add(2)?
    match s.update(more):
        case Ok(_):
            print("updated")?
        case Err(CapacityError.Full(back)):
            print("update rejected", len(back))?
    print(s.pop(), s, s.is_empty())?
    t = copy(s)?
    s.clear()
    print(s, t, s.is_empty(), t.capacity())?
    zero = StaticSet[i64, 0]()
    print(zero, zero.capacity(), zero.is_full())?
    Ok(())
"#,
        "True True False True\nrejected 11\nTrue True 0 3 3\nTrue False False\nTrue False True {5, 7, 9}\nTrue False {5, 9}\nupdate rejected 2\nOption[i64].Some(9) {5} False\nset() {5} True 3\nset() 0 True",
    );
}

#[test]
fn dict_operations_respect_the_static_capacity() {
    native(
        r#"from std.alloc import StaticDict, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut d = StaticDict[str, i64, 2]()
    print(d.insert("a", 1).is_ok(), d.insert("b", 2).is_ok())?
    match d.insert("c", 3):
        case Ok(_):
            print("inserted")?
        case Err(CapacityError.Full((k, v))):
            print("rejected", k, v)?
    # Replacing an existing key needs no room.
    print(d.insert("a", 10).is_ok(), d, d["a"], len(d), d.is_full())?
    match d.get_or_insert("b", 0):
        case Ok(v):
            unchecked:
                *v += 5
        case Err(_):
            pass
    match d.get_mut(&"a"):
        case Some(v):
            unchecked:
                *v += 1
        case Nothing:
            pass
    print(d.get(&"a"), d.get(&"z"), "b" in d, "z" in d, d)?
    print(d.reserve(1).is_ok(), d.reserve(-3).is_ok())?
    for k, v in d.items():
        print(k, *v)?
    for k in d.keys():
        print(k)?
    for v in d.values():
        print(*v)?
    for k in &d:
        print(k)?
    c = copy(d)?
    print(d.pop(&"a"), d.pop(&"a"), d, c == d, c)?
    d.clear()
    print(d, d.is_empty(), d.remaining())?
    print(c.into_values()?)?
    Ok(())
"#,
        "True True\nrejected c 3\nTrue {\"a\": 10, \"b\": 2} 10 2 True\nOption[i64].Some(11) Option[i64].Nothing True False {\"a\": 11, \"b\": 7}\nFalse False\na 11\nb 7\na\nb\n11\n7\na\nb\nOption[i64].Some(11) Option[i64].Nothing {\"b\": 7} False {\"a\": 11, \"b\": 7}\n{} True 2\n[11, 7]",
    );
}

#[test]
fn missing_dict_key_traps() {
    support::assert_file_traps(
        r#"from std.alloc import StaticDict

def main() -> Result[(), AllocError | IoError]:
    mut d = StaticDict[i64, i64, 2]()
    d.insert(1, 2).unwrap()
    print(d[3])?
    Ok(())
"#,
        "StaticDict: key is not present",
    );
}

/// Iteration follows insertion order until a removal, which moves the last
/// row into the vacated one.
#[test]
fn iteration_order_is_insertion_order_with_removal_moving_the_last_row() {
    native(
        r#"from std.alloc import StaticSet, StaticDict

def main() -> Result[(), AllocError | IoError]:
    mut s = StaticSet[str, 4]()
    for w in ["d", "a", "c", "b"]?:
        s.add(w).unwrap()
    print(s)?
    s.discard(&"a")
    print(s)?
    mut d = StaticDict[i64, str, 4]()
    for i in range(4):
        d.insert(10 - i, "x").unwrap()
    _ = d.pop(&9)
    print(d)?
    Ok(())
"#,
        "{\"d\", \"a\", \"c\", \"b\"}\n{\"d\", \"b\", \"c\"}\n{10: \"x\", 7: \"x\", 8: \"x\"}",
    );
}

/// Equality ignores order and compares members by value, as for the builtin
/// collections.
#[test]
fn equality_ignores_order_and_requires_the_same_type() {
    native(
        r#"from std.alloc import StaticSet, StaticDict, StaticBytes

class Wrapper:
    s: StaticSet[str, 3]

def main() -> Result[(), AllocError | IoError]:
    mut a = StaticSet[str, 3]()
    mut b = StaticSet[str, 3]()
    for w in ["x", "y", "z"]?:
        a.add(w).unwrap()
    for w in ["z", "x", "y"]?:
        b.add(w).unwrap()
    print(a == b, a != b, &a == &b)?
    b.discard(&"y")
    print(a == b)?
    b.add("w").unwrap()
    print(a == b)?
    mut p = StaticDict[i64, str, 2]()
    mut q = StaticDict[i64, str, 2]()
    p.insert(1, "one").unwrap()
    p.insert(2, "two").unwrap()
    q.insert(2, "two").unwrap()
    q.insert(1, "one").unwrap()
    print(p == q)?
    q.insert(1, "uno").unwrap()
    print(p == q)?
    c = copy(a)?
    print(Wrapper(c) == Wrapper(a))?
    mut x = StaticBytes[4]()
    mut y = StaticBytes[4]()
    x.extend(b"ab").unwrap()
    y.extend(b"ab").unwrap()
    print(x == y)?
    y.set(1, 99)
    print(x == y)?
    Ok(())
"#,
        "True False True\nFalse\nFalse\nTrue\nFalse\nTrue\nTrue\nFalse",
    );
    check_error(
        "from std.alloc import StaticSet\n\ndef main() -> ():\n    a = StaticSet[i64, 3]()\n    b = StaticSet[i64, 4]()\n    _ = a == b\n",
        "expected std.alloc.StaticSet[i64, 3], got std.alloc.StaticSet[i64, 4]",
    );
    check_error(
        "from std.alloc import StaticDict\n\ndef main() -> ():\n    a = StaticDict[i64, i64, 3]()\n    b = StaticDict[i64, i64, 2]()\n    _ = a == b\n",
        "expected std.alloc.StaticDict[i64, i64, 3], got std.alloc.StaticDict[i64, i64, 2]",
    );
    check_error(
        "from std.alloc import StaticBytes\n\ndef main() -> ():\n    a = StaticBytes[3]()\n    b = StaticBytes[2]()\n    _ = a == b\n",
        "expected std.alloc.StaticBytes[3], got std.alloc.StaticBytes[2]",
    );
}

/// A static set or dictionary wrapped in a one-field class, or in two levels
/// of them, still compares as a set or dictionary: order is ignored and
/// dictionary values count.
#[test]
fn wrapped_static_tables_compare_as_keyed() {
    native(
        r#"from std.alloc import StaticSet, StaticDict

class WS:
    s: StaticSet[i64, 3]

class WD:
    d: StaticDict[str, i64, 4]

class WWD:
    w: WD

class WWS:
    w: WS

def main() -> Result[(), AllocError | IoError]:
    mut s = StaticSet[i64, 3]()
    mut t = StaticSet[i64, 3]()
    s.add(1).unwrap()
    s.add(2).unwrap()
    t.add(2).unwrap()
    t.add(1).unwrap()
    print(WS(copy(s)?) == WS(copy(t)?), WWS(WS(copy(s)?)) == WWS(WS(copy(t)?)))?
    t.add(3).unwrap()
    print(WS(copy(s)?) == WS(copy(t)?))?
    mut a = StaticDict[str, i64, 4]()
    mut b = StaticDict[str, i64, 4]()
    a.insert("k", 1).unwrap()
    a.insert("j", 2).unwrap()
    b.insert("j", 2).unwrap()
    b.insert("k", 1).unwrap()
    print(WD(copy(a)?) == WD(copy(b)?), WWD(WD(copy(a)?)) == WWD(WD(copy(b)?)))?
    b.insert("k", 9).unwrap()
    print(WD(copy(a)?) == WD(copy(b)?), WWD(WD(copy(a)?)) == WWD(WD(copy(b)?)))?
    print(WWD(WD(a)), WS(s))?
    Ok(())
"#,
        "True True\nFalse\nTrue True\nFalse False\nWWD(w=WD(d={\"k\": 1, \"j\": 2})) WS(s={1, 2})",
    );
}

/// Hashing and equality match the builtin collections for enum, record,
/// bool and tuple keys.
#[test]
fn keys_hash_and_compare_as_in_builtin_collections() {
    native(
        r#"from std.alloc import StaticSet, StaticDict

enum Colour:
    Red
    Green
    Blue

class Point:
    x: i64
    name: str

def main() -> Result[(), AllocError | IoError]:
    mut colours = StaticDict[Colour, i64, 3]()
    colours.insert(Colour.Green, 1).unwrap()
    colours.insert(Colour.Red, 2).unwrap()
    colours.insert(Colour.Green, 3).unwrap()
    print(colours, Colour.Blue in colours, colours[Colour.Green])?
    mut points = StaticSet[Point, 2]()
    points.add(Point(1, ("a long name that lives " + "on the heap")?)).unwrap()
    print(Point(1, "a long name that lives on the heap") in points, Point(2, "a") in points)?
    mut bools = StaticSet[bool, 2]()
    bools.add(True).unwrap()
    print(True in bools, False in bools)?
    mut tuples = StaticSet[(i64, str), 2]()
    tuples.add((1, "a")).unwrap()
    print((1, "a") in tuples, (1, "b") in tuples)?
    Ok(())
"#,
        "{Colour.Green: 3, Colour.Red: 2} False 3\nTrue False\nTrue False\nTrue False",
    );
}

#[test]
fn affine_values_return_in_full_and_are_destroyed_once() {
    native(
        r#"from std.alloc import StaticSet, StaticDict, CapacityError

class Token:
    id: i64

    def __del__(self) -> ():
        match print("drop", self.id):
            case _:
                pass

def make() -> StaticDict[str, Token, 2]:
    mut d = StaticDict[str, Token, 2]()
    d.insert("one", Token(1)).unwrap()
    d.insert("two", Token(2)).unwrap()
    d

def main() -> Result[(), AllocError | IoError]:
    mut d = make()
    match d.insert("three", Token(3)):
        case Ok(_):
            pass
        case Err(CapacityError.Full((k, t))):
            print("back", k, t.id)?
    # Replacing drops the old value.
    d.insert("one", Token(4)).unwrap()
    print("replaced")?
    match d.pop(&"two"):
        case Some(t):
            print("popped", t.id)?
        case Nothing:
            pass
    d.insert("five", Token(5)).unwrap()
    print("end")?
    Ok(())
"#,
        "back three 3\ndrop 3\ndrop 1\nreplaced\npopped 2\ndrop 2\nend\ndrop 4\ndrop 5",
    );
}

/// Records, strings and nested static collections move with their container;
/// swapping or moving rows of a list of them keeps their inline storage.
#[test]
fn records_strings_moves_nesting_and_list_swaps() {
    native(
        r#"from std.alloc import StaticSet, StaticDict, StaticBytes

class Point:
    x: i64
    name: str

class Holder:
    id: i64
    names: StaticDict[str, Point, 2]

def holder(n: i64) -> Result[Holder, AllocError]:
    mut h = Holder(n, StaticDict[str, Point, 2]())
    h.names.insert(f"key {n} long enough to allocate"?, Point(n, f"point {n} long enough to allocate"?)).unwrap()
    Ok(h)

def first(h: &Holder) -> i64:
    mut out = -1
    for _, p in h.names.items():
        out = p.x
    out

def main() -> Result[(), AllocError | IoError]:
    mut hs: list[Holder] = []?
    for i in range(20):
        hs.append(holder(i)?)?
    print(first(&hs[19]), hs[3].names[f"key 3 long enough to allocate"?].name)?
    hs.swap(0, 19)
    hs.reverse()
    print(first(&hs[0]), first(&hs[19]))?
    hs.sort_by_key(first)
    print(first(&hs[0]), first(&hs[19]))?
    moved = hs.pop().unwrap()
    print(moved.names, len(hs))?

    mut sets: list[StaticSet[str, 2]] = []?
    for i in range(3):
        mut s = StaticSet[str, 2]()
        s.add(f"member {i} long enough to allocate"?).unwrap()
        sets.append(s)?
    sets.swap(0, 2)
    print(sets[0], f"member 0 long enough to allocate"? in sets[2])?
    c = copy(sets)?
    print(c == sets)?

    mut nested = StaticDict[i64, StaticSet[str, 2], 2]()
    mut inner = StaticSet[str, 2]()
    inner.add(("inner " + "string long enough to allocate")?).unwrap()
    nested.insert(1, inner).unwrap()
    n2 = copy(nested)?
    print(nested == n2, n2)?

    mut bufs: list[StaticBytes[8]] = []?
    for i in range(3):
        mut b = StaticBytes[8]()
        b.push(u8(i)).unwrap()
        bufs.append(b)?
    bufs.swap(0, 2)
    print(bufs)?
    Ok(())
"#,
        "19 point 3 long enough to allocate\n0 19\n0 19\n{\"key 19 long enough to allocate\": Point(x=19, name=\"point 19 long enough to allocate\")} 19\n{\"member 2 long enough to allocate\"} True\nTrue\nTrue {1: {\"inner string long enough to allocate\"}}\n[b\"\\x02\", b\"\\x01\", b\"\\x00\"]",
    );
}

/// A sort key receives a reference to each row, which must reach the inline
/// storage after the value's slot.
#[test]
fn sort_keys_over_options_of_static_dicts() {
    native(
        r#"from std.alloc import StaticDict

def one(i: i64) -> Result[StaticDict[str, i64, 2], AllocError]:
    mut d = StaticDict[str, i64, 2]()
    d.insert(f"key {i} long enough to allocate"?, i).unwrap()
    Ok(d)

def oid(o: &Option[StaticDict[str, i64, 2]]) -> i64:
    match o:
        case Some(d):
            mut out = -1
            for v in d.values():
                out = *v
            out
        case Nothing:
            -1

def main() -> Result[(), AllocError | IoError]:
    mut os: list[Option[StaticDict[str, i64, 2]]] = []?
    for i in [2, -1, 0, 1]?:
        if i < 0:
            os.append(Nothing)?
        else:
            os.append(Some(one(i)?))?
    os.sort_by_key(oid)
    print(oid(&os[0]), oid(&os[1]), oid(&os[2]), oid(&os[3]))?
    os.sort_stable_by_key(oid, descending=True)?
    print(oid(&os[0]), oid(&os[3]), os[0])?
    Ok(())
"#,
        "-1 0 1 2\n2 -1 Option[std.alloc.StaticDict[str, i64, 2]].Some({\"key 2 long enough to allocate\": 2})",
    );
}

#[test]
fn static_bytes_operations_and_views() {
    native(
        r#"from std.alloc import StaticBytes, CapacityError
from std.bytes import BytesError

def total(xs: &[u8]) -> i64:
    mut t = 0
    for x in xs:
        unchecked:
            t += i64(*x)
    t

def main() -> Result[(), AllocError | IoError | BytesError]:
    mut b = StaticBytes[8]()
    b.extend(b"hello").unwrap()
    print(b, len(b), b[0], b.find(108, 0, 5), b.count(108, 0, 5), total(&b), total(&b[1:3]))?
    print(b.extend(b"world").is_err())?
    print(b, b.remaining())?
    match b.push(33):
        case Ok(_):
            print(b.to_text()?)?
        case Err(CapacityError.Full(v)):
            print("full", v)?
    b.overwrite(0, b"J")
    b.copy_within(1, 3, 3)
    print(b, b.matches(0, b"Je"), b.matches_text(0, &"Jel"), b.find_bytes(b"el", 1, 6))?
    print(b.resize(8, 46).is_ok(), b.resize(9, 0).is_err())?
    print(b, b.get(0))?
    print(b.pop())?
    b.truncate(2)
    b.fill(0, 1, 65)
    print(b.reserve(6).is_ok(), b.reserve(7).is_ok())?
    print(b, b.to_list()?, b.slice(0, 1)?)?
    b.clear()
    print(b, b.is_empty())?
    c = copy(b)?
    print(c == b)?
    Ok(())
"#,
        "b\"hello\" 5 104 Option[i64].Some(2) 2 532 209\nTrue\nb\"hello\" 3\nhello!\nb\"Jelel!\" True True Option[i64].Some(1)\nTrue True\nb\"Jelel!..\" 74\nOption[u8].Some(46)\nTrue False\nb\"Ae\" [65, 101] b\"A\"\nb\"\" True\nTrue",
    );
}

/// The same protocol accepts the builtin, fixed and static collections.
#[test]
fn one_protocol_accepts_builtin_and_static_collections() {
    native(
        r#"from std.alloc import StaticSet, StaticDict

protocol Members:
    type Item
    type Error

    def add(self: &mut Members, value: Item) -> Result[(), Error]:
        pass

    def len(self) -> i64:
        pass

protocol Table:
    type Key
    type Value
    type Error

    def insert(self: &mut Table, key: Key, value: Value) -> Result[(), Error]:
        pass

def fill[M: Members](out: &mut M, a: M.Item, b: M.Item) -> Result[i64, M.Error]:
    out.add(a)?
    out.add(b)?
    Ok(out.len())

def put[T: Table](out: &mut T, k: T.Key, v: T.Value) -> Result[(), T.Error]:
    out.insert(k, v)

def main() -> Result[(), AllocError | IoError]:
    mut words: set[str] = set[str].with_capacity(2)?
    print(fill(&mut words, "a", "b")?)?
    mut tight = StaticSet[str, 1]()
    print(fill(&mut tight, "a", "b").is_err(), tight)?
    mut d = StaticDict[str, i64, 1]()
    print(put(&mut d, "k", 1).is_ok(), put(&mut d, "j", 2).is_err(), d)?
    Ok(())
"#,
        "2\nTrue {\"a\"}\nTrue True {\"k\": 1}",
    );
}

fn stress_set(capacity: usize, seed: u64) -> String {
    // Few more keys than rows, so the collection often fills.
    let range = capacity + capacity / 4 + 4;
    format!(
        r#"from std.alloc import StaticSet
import std.random

def main() -> Result[(), AllocError | IoError | OverflowError[i64] | std.random.RandomError]:
    mut rng = std.random.seeded({seed})
    mut s = StaticSet[i64, {capacity}]()
    mut mirror = set[i64].with_capacity({capacity})?
    mut bad = 0
    # Start full so that rejection, and removal from a full table, are
    # exercised from the first round.
    for k in range({capacity}):
        s.add(k).unwrap()
        mirror.add(k)?
    for round in range(20000):
        k = rng.between(0, {range})?
        op = rng.below(10)?
        if op < 8:
            added = s.add(k).is_ok()
            if added and k not in mirror:
                mirror.add(k)?
            if added != (k in mirror):
                bad += 1
        elif op == 8:
            if s.discard(&k) != mirror.discard(&k):
                bad += 1
        else:
            match s.pop():
                case Some(v):
                    if not mirror.discard(&v):
                        bad += 1
                case Nothing:
                    if len(mirror) != 0:
                        bad += 1
        if len(s) != len(mirror) or len(s) > {capacity}:
            bad += 1
        probe = rng.between(0, {range})?
        if (probe in s) != (probe in mirror):
            bad += 1
    for v in &s:
        if v not in mirror:
            bad += 1
    print(bad, len(s) == len(mirror))?
    Ok(())
"#
    )
}

fn stress_dict(capacity: usize, seed: u64) -> String {
    // Few more keys than rows, so the collection often fills.
    let range = capacity + capacity / 4 + 4;
    format!(
        r#"from std.alloc import StaticDict
import std.random

def main() -> Result[(), AllocError | IoError | OverflowError[i64] | std.random.RandomError]:
    mut rng = std.random.seeded({seed})
    mut d = StaticDict[i64, i64, {capacity}]()
    mut mirror = dict[i64, i64].with_capacity({capacity})?
    mut bad = 0
    for k in range({capacity}):
        d.insert(k, k).unwrap()
        mirror.insert(k, k)?
    for round in range(20000):
        k = rng.between(0, {range})?
        op = rng.below(10)?
        if op < 8:
            if d.insert(k, round).is_ok():
                mirror.insert(k, round)?
            elif k in mirror or len(mirror) < {capacity}:
                bad += 1
        else:
            if d.pop(&k) != mirror.pop(&k):
                bad += 1
        if len(d) != len(mirror):
            bad += 1
        probe = rng.between(0, {range})?
        if d.get(&probe) != mirror.get(&probe):
            bad += 1
    for k, v in d.items():
        if mirror.get(k) != Some(*v):
            bad += 1
    print(bad, len(d) == len(mirror))?
    Ok(())
"#
    )
}

/// Random operations against builtin mirrors, at the smallest capacities and
/// at the largest that fit the inline limit.
#[test]
fn randomized_operations_match_builtin_mirrors() {
    for (capacity, seed) in [(0, 1), (1, 2), (7, 3), (4094, 4)] {
        native(&stress_set(capacity, seed), "0 True");
    }
    for (capacity, seed) in [(0, 5), (1, 6), (7, 7), (2048, 8)] {
        native(&stress_dict(capacity, seed), "0 True");
    }
}

/// Random string and record keys and values against builtin mirrors, with
/// moves through a list and an order-insensitive comparison at the end.
#[test]
fn randomized_string_and_record_entries_match_builtin_mirrors() {
    native(STRESS_TEXT, "0\n0\n0\n0");
}

const STRESS_TEXT: &str = r#"from std.alloc import StaticDict, StaticSet
import std.random

class Point:
    x: i64
    name: str

def key(k: i64) -> Result[str, AllocError]:
    if k % 3 == 0:
        return Ok(f"k{k}"?)
    Ok(f"a fairly long heap key number {k} padding"?)

def run(seed: u64) -> Result[i64, AllocError | IoError | OverflowError[i64] | std.random.RandomError]:
    mut rng = std.random.seeded(seed)
    mut d = StaticDict[str, Point, 61]()
    mut s = StaticSet[Point, 37]()
    mut dm = dict[str, Point].with_capacity(61)?
    mut sm = set[Point].with_capacity(37)?
    mut bad = 0
    mut holder: list[StaticDict[str, Point, 61]] = []?
    for round in range(30000):
        k = rng.between(0, 90)?
        op = rng.below(14)?
        if op < 6:
            ok = d.insert(key(k)?, Point(round, key(k + 1)?)).is_ok()
            if ok:
                dm.insert(key(k)?, Point(round, key(k + 1)?))?
            elif len(dm) < 61 or key(k)? in dm:
                bad += 1
        elif op < 8:
            if d.pop(&key(k)?) != dm.pop(&key(k)?):
                bad += 1
        elif op < 10:
            p = Point(k % 50, key(k % 50)?)
            ok = s.insert(copy(p)?)
            match ok:
                case Ok(new):
                    if new == (p in sm):
                        bad += 1
                    sm.add(p)?
                case Err(_):
                    if len(sm) < 37 or p in sm:
                        bad += 1
        elif op == 10:
            p = Point(k % 50, key(k % 50)?)
            if s.discard(&p) != sm.discard(&p):
                bad += 1
        elif op == 11:
            # Move the dict through a list and back.
            holder.append(d)?
            holder.append(StaticDict[str, Point, 61]())?
            holder.swap(0, 1)
            d = holder.pop().unwrap()
            holder.clear()
        elif op == 12 and rng.below(50)? == 0:
            d.clear()
            dm.clear()
            s.clear()
            sm.clear()
        else:
            match s.pop():
                case Some(v):
                    if not sm.discard(&v):
                        bad += 1
                case Nothing:
                    if len(sm) != 0:
                        bad += 1
        if len(d) != len(dm) or len(s) != len(sm):
            bad += 1
        probe = key(rng.between(0, 90)?)?
        if (probe in d) != (probe in dm):
            bad += 1
        if probe in d:
            if d[probe].x != dm.get_ref(&probe).unwrap().x:
                bad += 1
    for k, v in d.items():
        match dm.get_ref(k):
            case Some(w):
                if w.x != v.x or w.name != v.name:
                    bad += 1
            case Nothing:
                bad += 1
    for p in &s:
        if p not in sm:
            bad += 1
    # Equality with the same entries inserted in reverse row order.
    mut keys: list[str] = []?
    for k in d.keys():
        keys.append(copy(k)?)?
    mut reversed = StaticDict[str, Point, 61]()
    while len(keys) > 0:
        k = keys.pop().unwrap()
        v = copy(&d[k])?
        reversed.insert(k, v).unwrap()
    if not (reversed == d) or (len(d) > 1 and not equal_rows(&reversed, &d)):
        bad += 1
    Ok(bad)

def equal_rows(a: &StaticDict[str, Point, 61], b: &StaticDict[str, Point, 61]) -> bool:
    # Whether the rows also share their order; reversal makes them differ.
    mut same = True
    for x, y in zip(a.keys(), b.keys()):
        if x != y:
            same = False
    not same

def main() -> Result[(), AllocError | IoError | OverflowError[i64] | std.random.RandomError]:
    for seed in [1u64, 2u64, 3u64, 4u64]?:
        print(run(seed)?)?
    Ok(())
"#;

/// Equality ignores insertion order at the largest capacities.
#[test]
fn equality_of_reversed_rows_at_the_largest_capacities() {
    native(
        r#"from std.alloc import StaticDict, StaticSet

def main() -> Result[(), AllocError | IoError]:
    mut a = StaticSet[i64, 4094]()
    mut b = StaticSet[i64, 4094]()
    for i in range(4094):
        a.add(i).unwrap()
        b.add(4093 - i).unwrap()
    print(a == b)?
    b.discard(&0)
    b.add(-1).unwrap()
    print(a == b)?
    mut c = StaticDict[i64, i64, 2048]()
    mut d = StaticDict[i64, i64, 2048]()
    for i in range(2048):
        c.insert(i, i * 2).unwrap()
        d.insert(2047 - i, (2047 - i) * 2).unwrap()
    print(c == d)?
    d.insert(5, 0).unwrap()
    print(c == d)?
    Ok(())
"#,
        "True\nFalse\nTrue\nFalse",
    );
}

/// As for `dict`, `(&mut d).values()` and `(&mut d).items()` lend values
/// exclusively, while an index cannot.
#[test]
fn values_change_through_exclusive_views_only() {
    native(
        r#"from std.alloc import StaticDict

def main() -> Result[(), AllocError | IoError]:
    mut d = StaticDict[str, i64, 4]()
    d.insert("a", 1).unwrap()
    d.insert("b", 2).unwrap()
    for k, v in (&mut d).items():
        unchecked:
            *v += len(k)
    for v in (&mut d).values():
        unchecked:
            *v *= 10
    # Keys and values are separate stores, so a key view may stay live.
    for k in d.keys():
        for v in (&mut d).values():
            if *k == "a":
                *v = 0
    print(d)?
    Ok(())
"#,
        "{\"a\": 0, \"b\": 0}",
    );
    let prefix = "from std.alloc import StaticDict\n\ndef main() -> ():\n    mut d = StaticDict[i64, i64, 2]()\n    d.insert(1, 2).unwrap()\n";
    for body in ["    r = &mut d[1]\n", "    old = replace(d[1], 5)\n"] {
        check_error(
            &format!("{prefix}{body}"),
            "dictionary values cannot be borrowed mutably by index",
        );
    }
    // A conflict names the dictionary, not its private value store.
    check_error(
        &format!(
            "{prefix}    vs = (&mut d).values()\n    d.pop(&1)\n    for v in vs:\n        *v = 3\n"
        ),
        "cannot modify or exclusively borrow `d` while it is exclusively borrowed",
    );
    check_error(
        &format!("{prefix}    for v in d.values():\n        *v = 0\n"),
        "assignment requires an exclusive reference",
    );
}

/// `StaticBytes` never reports `AllocError`: a negative size is `Full(())`,
/// where `FixedBytes` reports `CapacityOverflow`. Shrinking lowers the live
/// count.
#[test]
fn static_bytes_sizes_match_fixed_bytes() {
    native(
        r#"from std.alloc import StaticBytes, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut b = StaticBytes[8]()
    b.extend(b"abcdef").unwrap()
    match b.resize(-1, 0):
        case Err(CapacityError.Full(_)):
            print("full")?
        case Ok(_):
            print("resized")?
    print(b.reserve(-1).is_err())?
    b.truncate(4)
    print(b, len(b))?
    b.resize(2, 0).unwrap()
    b.resize(5, 120).unwrap()
    print(b)?
    b.clear()
    b.push(1).unwrap()
    print(b.resize(9, 0).is_err())?
    print(b, len(b))?
    Ok(())
"#,
        "full\nTrue\nb\"abcd\" 4\nb\"abxxx\"\nTrue\nb\"\\x01\" 1",
    );
    support::assert_file_traps(
        "from std.alloc import StaticBytes\n\ndef main() -> ():\n    mut b = StaticBytes[4]()\n    b.truncate(1)\n",
        "StaticBytes.truncate",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn construction_filling_moving_and_dropping_never_allocate() {
    native(
        r#"from std.alloc import StaticSet, StaticDict, StaticBytes

class Holder:
    s: StaticSet[i64, 32]
    d: StaticDict[i64, i64, 32]
    b: StaticBytes[32]

def build() -> Holder:
    mut h = Holder(StaticSet[i64, 32](), StaticDict[i64, i64, 32](), StaticBytes[32]())
    for n in range(32):
        h.s.add(n).unwrap()
        h.d.insert(n, n).unwrap()
        h.b.push(u8(n)).unwrap()
    h

def work() -> i64:
    mut sum = 0
    mut h = build()
    for round in range(3):
        for k in &h.s:
            unchecked:
                sum += *k
        for k, v in h.d.items():
            unchecked:
                sum += *k + *v
        if 5 in h.s and 7 in h.d:
            unchecked:
                sum += h.d[7] + i64(h.b[3])
        for n in range(16):
            h.s.discard(&n)
            _ = h.d.pop(&n)
        h.s.clear()
        h.d.clear()
        h.b.clear()
        for n in range(32):
            h.s.add(n).unwrap()
            h.d.insert(n, n).unwrap()
            h.b.push(u8(n)).unwrap()
    moved = h
    unchecked:
        sum += len(moved.s) + len(moved.d) + len(moved.b)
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
        "4590",
    );
}

#[test]
fn capacity_limits_are_compile_errors() {
    for ty in [
        "StaticSet[i64, -1]",
        "StaticDict[i64, i64, -1]",
        "StaticBytes[-1]",
    ] {
        check_error(
            &format!(
                "from std.alloc import StaticSet, StaticDict, StaticBytes\n\ndef main() -> ():\n    xs = {ty}()\n"
            ),
            "a static collection's capacity must be nonnegative",
        );
    }
    // The largest capacity within the documented inline limit.
    native(
        "from std.alloc import StaticSet\n\ndef main() -> Result[(), IoError]:\n    s = StaticSet[i64, 4094]()\n    print(s.capacity())?\n    Ok(())\n",
        "4094",
    );
    for (ty, hint) in [
        (
            "StaticSet[i64, 4095]",
            "use `FixedSet` for a larger capacity",
        ),
        (
            "StaticDict[i64, i64, 2049]",
            "use `FixedDict` for a larger capacity",
        ),
    ] {
        check_error(
            &format!(
                "from std.alloc import StaticSet, StaticDict\n\ndef main() -> ():\n    xs = {ty}()\n    drop(xs)\n"
            ),
            hint,
        );
    }
    check_error(
        "from std.alloc import StaticBytes\n\ndef main() -> ():\n    xs = StaticBytes[65536]()\n",
        "FixedBytes.with_capacity(n)",
    );
}

/// A static dictionary has no indexed assignment; the diagnostic points to
/// `insert`.
#[test]
fn indexed_assignment_points_to_insert() {
    check_error(
        "from std.alloc import StaticDict\n\ndef main() -> ():\n    mut d = StaticDict[i64, i64, 2]()\n    d[1] = 2\n",
        "insert",
    );
}

#[test]
fn static_update_preflights_new_keys_and_moves_values_once() {
    native(
        r#"from std.alloc import StaticDict, CapacityError

class Token:
    id: i64
    def __del__(self) -> ():
        match print("drop", self.id):
            case _:
                pass

def main() -> Result[(), AllocError | IoError]:
    mut d = StaticDict[str, Token, 2]()
    d.insert("a", Token(1)).unwrap()
    match d.update({"a": Token(2), "b": Token(3), "c": Token(4)}?):
        case Err(CapacityError.Full(back)):
            print("unchanged", d["a"].id, len(d))?
            for key, value in back.items():
                print(key, value.id)?
        case Ok(_):
            pass
    d.update({"a": Token(5), "b": Token(6)}?).unwrap()
    d.update({"a": Token(7)}?).unwrap()
    for key, value in d.items():
        print(key, value.id)?
    Ok(())
"#,
        "unchanged 1 1\na 2\nb 3\nc 4\ndrop 2\ndrop 3\ndrop 4\ndrop 1\ndrop 5\na 7\nb 6\ndrop 7\ndrop 6",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn static_update_does_not_allocate() {
    native(
        r#"from std.alloc import StaticDict

def main() -> ():
    mut d = StaticDict[i64, list[i64], 2]()
    rows = {1: [3].unwrap(), 2: [4].unwrap()}.unwrap()
    print("__test_begin_no_allocations__").unwrap()
    print("__test_fail_allocations_after_0__").unwrap()
    d.update(rows).unwrap()
    print("__test_restore_allocations__").unwrap()
    print("__test_end_no_allocations__").unwrap()
    print(d).unwrap()
"#,
        "{1: [3], 2: [4]}",
    );
}

#[test]
fn owned_rows_are_private_to_std() {
    check_error(
        r#"def main() -> ():
    rows = {1:2}.unwrap()
    for key, value in rows.__owned_items():
        pass
"#,
        "unsupported dictionary method",
    );
}

#[test]
fn static_update_handles_zero_capacity_and_deleted_rows() {
    native(
        r#"from std.alloc import StaticDict, CapacityError

def main() -> ():
    mut d = StaticDict[i64, i64, 0]()
    empty: dict[i64, i64] = {}.unwrap()
    d.update(empty).unwrap()
    match d.update({1: 2}.unwrap()):
        case Err(CapacityError.Full(back)):
            print(len(d), back).unwrap()
        case Ok(_):
            pass
    mut other = {3: 30, 2: 20, 1: 10}.unwrap()
    other.pop(2).unwrap()
    mut table = StaticDict[i64, i64, 3]()
    table.insert(1, 0).unwrap()
    table.insert(4, 40).unwrap()
    table.update(other).unwrap()
    print(table).unwrap()
"#,
        "0 {1: 2}\n{1: 10, 4: 40, 3: 30}",
    );
}

#[test]
fn static_update_transfers_inline_option_payloads_exactly_once() {
    native(
        r#"from std.alloc import StaticDict

class Token:
    id: i64
    def __del__(self) -> ():
        print("drop", self.id).unwrap()

def main() -> ():
    mut d = StaticDict[str, Option[Token], 4]()
    rows: dict[str, Option[Token]] = {"a": Some(Token(1)), "b": Nothing, "c": Some(Token(2))}.unwrap()
    d.update(rows).unwrap()
    rows2: dict[str, Option[Token]] = {"b": Some(Token(3)), "a": Nothing}.unwrap()
    d.update(rows2).unwrap()
    print("ready").unwrap()
    drop(d)
"#,
        "drop 1\nready\ndrop 3\ndrop 2",
    );
}
