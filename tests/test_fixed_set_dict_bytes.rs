//! `std.alloc.FixedSet`, `FixedDict` and `FixedBytes`: collections whose
//! capacity is chosen once. Adding beyond it returns the rejected value in
//! `CapacityError.Full` instead of growing.
mod support;
use support::assert_visible_stdout as native;

fn check_error(source: &str, expected: &str) {
    let error = support::check_file_error(source);
    assert!(error.contains(expected), "expected {expected}: {error}");
}

#[test]
fn set_operations_respect_the_fixed_capacity() {
    native(
        r#"from std.alloc import FixedSet, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut s = FixedSet[i64].with_capacity(2)?
    s.add(1).unwrap()
    print(s.insert(2).unwrap(), s.insert(2).unwrap())?
    # A present member needs no room, so it never fails.
    s.add(1).unwrap()
    match s.add(3):
        case Err(CapacityError.Full(v)):
            print("full", v)?
        case Ok(_):
            print("room")?
    print(len(s), s.capacity(), s.remaining(), s.is_full(), 1 in s, 3 not in s, s)?
    print(str.repr(s.update({1, 2}?))?)?
    # The rejected builtin set comes back whole; its print order is
    # unspecified, so check its members.
    match s.update({2, 5}?):
        case Err(CapacityError.Full(rejected)):
            print("rejected", len(rejected), 2 in rejected, 5 in rejected, len(s))?
        case Ok(_):
            print("room")?
    removed = s.discard(&1)
    print(removed, s.remaining(), s.reserve(1).is_ok(), s.reserve(2).is_err())?
    s.update({7}?).unwrap()
    print(s)?
    popped = s.pop()
    print(popped.is_some(), len(s))?
    s.clear()
    print(s.is_empty(), s.capacity())?
    empty = FixedSet[i64].with_capacity(0)?
    print(empty.is_full(), FixedSet[i64].with_capacity(-1).is_err())?
    Ok(())
"#,
        "True False\nfull 3\n2 2 0 True True True {1, 2}\nResult[(), std.alloc.CapacityError[set[i64]]].Ok(())\nrejected 2 True True 2\nTrue 1 True True\n{2, 7}\nTrue 1\nTrue 2\nTrue True",
    );
}

#[test]
fn dict_insert_replaces_without_room_and_rejects_new_keys_when_full() {
    native(
        r#"from std.alloc import FixedDict, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut d = FixedDict[str, i64].with_capacity(1)?
    d.insert("a", 1).unwrap()
    d.insert("a", 2).unwrap()
    print(d["a"], d.get(&"a"), d.get(&"z"), len(d), d.is_full(), "a" in d, d)?
    match d.insert("b", 3):
        case Err(CapacityError.Full((k, v))):
            print("full", k, v)?
        case Ok(_):
            pass
    match d.get_or_insert("b", 0):
        case Err(CapacityError.Full((k, v))):
            print("full", k, v)?
        case Ok(_):
            pass
    match d.get_or_insert("a", 0):
        case Ok(v):
            unchecked:
                *v += 10
        case Err(_):
            pass
    rejected = d.update({"a": 0, "c": 1}?)
    print(d, str.repr(rejected)?)?
    print(d.pop(&"a"), d.is_empty(), d.remaining())?
    d.update({"c": 4}?).unwrap()
    reserved = d.reserve(0)
    print(d, reserved.is_ok(), FixedDict[str, i64].with_capacity(-1).is_err())?
    Ok(())
"#,
        "2 Option[i64].Some(2) Option[i64].Nothing 1 True True {\"a\": 2}\nfull b 3\nfull b 0\n{\"a\": 12} Result[(), std.alloc.CapacityError[dict[str, i64]]].Err(std.alloc.CapacityError[dict[str, i64]].Full({\"a\": 0, \"c\": 1}))\nOption[i64].Some(12) True 1\n{\"c\": 4} True True",
    );
}

#[test]
fn dict_views_iteration_and_forwarded_lookups() {
    native(
        r#"from std.alloc import FixedDict, FixedSet

def main() -> Result[(), AllocError | IoError]:
    mut d = FixedDict[str, i64].with_capacity(3)?
    d.insert("a", 1).unwrap()
    d.insert("b", 2).unwrap()
    for k, v in d.items():
        print(k, *v)?
    for v in (&mut d).values():
        unchecked:
            *v *= 10
    for k in d.keys():
        print(k)?
    for k in &d:
        print(*k)?
    match d.get_mut(&"a"):
        case Some(v):
            unchecked:
                *v += 1
        case Nothing:
            pass
    match d.get_ref(&"b"):
        case Some(v):
            print(*v)?
        case Nothing:
            pass
    print(d, d.keys_snapshot()?)?
    mut s = FixedSet[str].with_capacity(3)?
    s.add("a").unwrap()
    s.add("q").unwrap()
    print(s.issubset(d.keys()), s.intersection(d.keys())?, d.keys().isdisjoint(&s))?
    plain = {"q", "r"}?
    both = s.union(&plain)?
    print(len(both), "a" in both, "q" in both, "r" in both, plain.intersection(&s)?, plain.issuperset(&s))?
    s.difference_update(&plain)
    for x in &s:
        print(*x)?
    Ok(())
"#,
        "a 1\nb 2\na\nb\na\nb\n20\n{\"a\": 11, \"b\": 20} [\"a\", \"b\"]\nFalse {\"a\"} False\n3 True True True {\"q\"} False\na",
    );
}

#[test]
fn bytes_operations_respect_the_fixed_capacity() {
    native(
        r#"from std.alloc import FixedBytes, CapacityError

def total(xs: &[u8]) -> i64:
    mut t = 0
    for x in xs:
        unchecked:
            t += i64(*x)
    t

def main() -> Result[(), AllocError | IoError]:
    mut b = FixedBytes.with_capacity(3)?
    b.extend(b"ab").unwrap()
    print(b.extend(b"cd").is_err(), len(b))?
    b.push(99).unwrap()
    match b.push(1):
        case Err(CapacityError.Full(v)):
            print("full", v)?
        case Ok(_):
            pass
    print(b, b[0], b[-1], 98 in b, total(&b), total(&b[1:]), b.find(99, 0, 3))?
    b[0] = 65
    for x in &mut b:
        unchecked:
            *x += 1
    for x in &b:
        print(*x)?
    print(b.to_text_lossy()?, b.slice(0, 2)?)?
    print(b.pop(), b.remaining())?
    print(str.repr(b.resize(4, 0))?, str.repr(b.reserve(-1))?)?
    b.resize(3, 120).unwrap()
    b.truncate(1)
    print(b, b.is_full(), b.capacity(), FixedBytes.with_capacity(-1).is_err())?
    Ok(())
"#,
        "True 2\nfull 1\nb\"abc\" 97 99 True 294 197 Option[i64].Some(2)\n66\n99\n100\nBcd b\"Bc\"\nOption[u8].Some(100) 1\nResult[(), AllocError | std.alloc.CapacityError[()]].Err(std.alloc.CapacityError[()].Full(())) Result[(), AllocError | std.alloc.CapacityError[()]].Err(AllocError.CapacityOverflow)\nb\"B\" False 3 True",
    );
}

#[test]
fn protocols_accept_builtin_and_fixed_receivers() {
    native(
        r#"from std.alloc import FixedSet, FixedDict, FixedBytes
import std.bytes

protocol Members:
    type Item
    type Error

    def add(self: &mut Members, value: Item) -> Result[(), Error]:
        pass

    def insert(self: &mut Members, value: Item) -> Result[bool, Error]:
        pass

    def discard(self: &mut Members, value: &Item) -> bool:
        pass

    def pop(self: &mut Members) -> Option[Item]:
        pass

    def len(self) -> i64:
        pass

protocol Table:
    type Key
    type Value
    type Error

    def insert(self: &mut Table, key: Key, value: Value) -> Result[(), Error]:
        pass

    def get(self, key: &Key) -> Option[Value]:
        pass

    def pop(self: &mut Table, key: &Key) -> Option[Value]:
        pass

    def len(self) -> i64:
        pass

protocol Sink:
    type Error

    def push(self: &mut Sink, value: u8) -> Result[(), Error]:
        pass

    def len(self) -> i64:
        pass

protocol Grow:
    type Error

    def reserve(self: &mut Grow, additional: i64) -> Result[(), Error]:
        pass

    def clear(self: &mut Grow) -> ():
        pass

def collect[S: Members](out: &mut S, a: S.Item, b: S.Item) -> Result[i64, S.Error]:
    out.add(a)?
    out.insert(b)?
    out.discard(&a)
    Ok(out.len())

def count[T: Table](out: &mut T, a: T.Key, b: T.Key, v: T.Value) -> Result[i64, T.Error]:
    out.insert(a, v)?
    out.insert(b, v)?
    Ok(out.len())

def emit[S: Sink](out: &mut S) -> Result[i64, S.Error]:
    out.push(104)?
    out.push(105)?
    Ok(out.len())

def prep[G: Grow](out: &mut G, n: i64) -> Result[(), G.Error]:
    out.clear()
    out.reserve(n)?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut s: set[i64] = set[i64].with_capacity(0)?
    print(collect(&mut s, 1, 2)?)?
    mut f = FixedSet[i64].with_capacity(1)?
    print(str.repr(collect(&mut f, 1, 2))?)?
    mut d: dict[str, i64] = {}?
    print(count(&mut d, "a", "b", 1)?)?
    mut g = FixedDict[str, i64].with_capacity(1)?
    print(str.repr(count(&mut g, "a", "b", 1))?, g.get(&"a"), g.pop(&"a"))?
    mut plain = std.bytes.empty()?
    print(emit(&mut plain)?)?
    mut fixed = FixedBytes.with_capacity(1)?
    print(str.repr(emit(&mut fixed))?, fixed)?
    prep(&mut s, 4)?
    print(prep(&mut f, 1).is_ok(), prep(&mut g, 2).is_err(), prep(&mut fixed, 1).is_ok())?
    Ok(())
"#,
        "1\nResult[i64, std.alloc.CapacityError[i64]].Err(std.alloc.CapacityError[i64].Full(2))\n2\nResult[i64, std.alloc.CapacityError[tuple[str, i64]]].Err(std.alloc.CapacityError[tuple[str, i64]].Full((\"b\", 1))) Option[i64].Some(1) Option[i64].Some(1)\n2\nResult[i64, std.alloc.CapacityError[u8]].Err(std.alloc.CapacityError[u8].Full(105)) b\"h\"\nTrue True True",
    );
}

#[test]
fn rejected_affine_values_are_returned_and_dropped_once() {
    native(
        r#"from std.alloc import FixedSet, FixedDict, CapacityError

class Token:
    id: i64

    def __del__(self) -> ():
        print("drop", self.id).unwrap()

class Name:
    id: i64
    label: str

def main() -> Result[(), AllocError | IoError]:
    mut d = FixedDict[i64, Token].with_capacity(1)?
    d.insert(1, Token(10)).unwrap()
    match d.insert(2, Token(20)):
        case Err(CapacityError.Full((k, t))):
            print("rejected", k, t.id)?
        case Ok(_):
            pass
    print("replace")?
    d.insert(1, Token(11)).unwrap()
    print("pop")?
    match d.pop(&1):
        case Some(t):
            print("popped", t.id)?
        case Nothing:
            pass
    mut s = FixedSet[Name].with_capacity(1)?
    s.add(Name(1, "a")).unwrap()
    match s.add(Name(2, "b")):
        case Err(CapacityError.Full(n)):
            print("rejected", n.label)?
        case Ok(_):
            pass
    print("end")?
    Ok(())
"#,
        "rejected 2 20\ndrop 20\nreplace\ndrop 10\npop\npopped 11\ndrop 11\nrejected b\nend",
    );
}

#[test]
fn copy_keeps_capacity_and_equality_ignores_it() {
    native(
        r#"from std.alloc import FixedSet, FixedDict, FixedBytes

def dup(r: &FixedDict[str, i64]) -> Result[FixedDict[str, i64], AllocError]:
    copy(r)

def main() -> Result[(), AllocError | IoError]:
    mut s = FixedSet[str].with_capacity(4)?
    s.add("x").unwrap()
    t = copy(s)?
    mut small = FixedSet[str].with_capacity(1)?
    small.add("x").unwrap()
    print(t.capacity(), t == s, small == s, t)?
    mut d = FixedDict[str, i64].with_capacity(3)?
    d.insert("k", 1).unwrap()
    e = dup(&d)?
    print(e.capacity(), e == d, e)?
    mut b = FixedBytes.with_capacity(5)?
    b.extend(b"hi").unwrap()
    c = copy(&b)?
    print(c.capacity(), c == b, c)?
    Ok(())
"#,
        "4 True True {\"x\"}\n3 True {\"k\": 1}\n5 True b\"hi\"",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn fill_remove_and_refill_never_allocate() {
    // Many cycles of filling and emptying stay within the capacity reserved
    // at construction.
    native(
        r#"from std.alloc import FixedSet, FixedDict, FixedBytes

def work(s: &mut FixedSet[i64], d: &mut FixedDict[i64, i64], b: &mut FixedBytes) -> i64:
    mut sum = 0
    mut key = 0
    for round in range(200):
        for n in range(32):
            unchecked:
                key = round * 32 + n
            s.add(key).unwrap()
            d.insert(key, n).unwrap()
            b.push(u8(n)).unwrap()
        unchecked:
            sum += d[round * 32 + 31] + i64(b[31])
        for k, v in d.items():
            unchecked:
                sum += *v
        for n in range(32):
            unchecked:
                key = round * 32 + n
            if round % 2 == 0:
                s.discard(&key)
                d.pop(&key)
            else:
                s.pop()
        if round % 2 == 1:
            d.clear()
        b.clear()
    sum

def main() -> Result[(), AllocError | IoError]:
    mut s = FixedSet[i64].with_capacity(32)?
    mut d = FixedDict[i64, i64].with_capacity(32)?
    mut b = FixedBytes.with_capacity(32)?
    print("__test_begin_no_allocations__")?
    print("__test_fail_allocations_after_0__")?
    sum = work(&mut s, &mut d, &mut b)
    print("__test_restore_allocations__")?
    print("__test_end_no_allocations__")?
    print(sum, len(s), len(d), len(b))?
    Ok(())
"#,
        "111600 0 0 0",
    );
}

#[test]
fn growth_outside_the_class_and_shape_mismatches_are_rejected() {
    let program = |body: &str| {
        format!(
            "from std.alloc import FixedSet, FixedDict, FixedBytes\n\ndef total(xs: &[i64]) -> i64:\n    0\n\ndef main() -> Result[(), AllocError | IoError]:\n    mut s = FixedSet[i64].with_capacity(2)?\n    mut d = FixedDict[str, i64].with_capacity(2)?\n    mut b = FixedBytes.with_capacity(2)?\n{body}    Ok(())\n"
        )
    };
    check_error(&program("    d[\"a\"] = 1\n"), "insert");
    check_error(
        &program("    d.get_or_insert_with(\"a\", def() -> i64: 1)\n"),
        "get_or_insert_with",
    );
    check_error(
        &program("    s.symmetric_difference_update({1}?)\n"),
        "symmetric_difference_update",
    );
    check_error(&program("    print(total(&s))?\n"), "slice view");
    check_error(
        &program(
            "    mut outer: list[FixedSet[i64]] = []?\n    outer.append(s)?\n    c = copy(outer)?\n",
        ),
        "a fixed-capacity collection is copied only on its own",
    );
    check_error(
        &program("    k = d.keys()\n    d.insert(\"a\", 1).unwrap()\n    print(len(k))?\n"),
        "while it is borrowed",
    );
}

#[test]
fn reference_bindings_iterate_as_their_storage() {
    native(
        r#"from std.alloc import FixedSet, FixedDict

def walk(r: &FixedDict[str, i64], s: &FixedSet[i64]) -> Result[(), IoError]:
    for k in r:
        print(k)?
    for x in s:
        print(x)?
    for k, v in r.items():
        print(k, v)?
    Ok(())

def walk_mut(r: &mut FixedDict[str, i64], s: &mut FixedSet[i64]) -> Result[(), IoError]:
    for k in r:
        print("mut", k)?
    for x in s:
        print("mut", x)?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut d = FixedDict[str, i64].with_capacity(2)?
    d.insert("a", 1).unwrap()
    d.insert("b", 2).unwrap()
    mut s = FixedSet[i64].with_capacity(2)?
    s.add(5).unwrap()
    walk(&d, &s)?
    walk_mut(&mut d, &mut s)?
    Ok(())
"#,
        "a\nb\n5\na 1\nb 2\nmut a\nmut b\nmut 5",
    );
}

#[test]
fn small_enum_sets_keep_the_constructed_capacity() {
    native(
        r#"from std.alloc import FixedSet

@copy
enum Small:
    A
    B
    C

def main() -> Result[(), AllocError | IoError]:
    mut e = FixedSet[Small].with_capacity(2)?
    print(e.insert(Small.B).unwrap(), e.insert(Small.B).unwrap())?
    e.add(Small.A).unwrap()
    print(e.add(Small.C).is_err(), len(e), e.is_full(), Small.A in e, Small.C in e)?
    print(e.discard(Small.A), e.remaining())?
    e.add(Small.C).unwrap()
    for x in &e:
        print(x)?
    print(e, FixedSet[Small].with_capacity(0)?.add(Small.A).is_err())?
    Ok(())
"#,
        "True False\nTrue 2 True True False\nTrue 1\nSmall.B\nSmall.C\n{Small.B, Small.C} True",
    );
}

#[test]
fn every_capacity_fills_exactly() {
    // Table sizes are powers of two, so test each side of several.
    native(
        r#"from std.alloc import FixedSet, FixedDict, FixedBytes

def fill(n: i64) -> Result[bool, AllocError | IoError]:
    mut s = FixedSet[i64].with_capacity(n)?
    mut d = FixedDict[i64, str].with_capacity(n)?
    mut b = FixedBytes.with_capacity(n)?
    for k in range(n):
        mut key = 0
        unchecked:
            key = k * 7919
        s.add(key).unwrap()
        d.insert(key, "x").unwrap()
        b.push(1).unwrap()
    exact = len(s) == n and len(d) == n and len(b) == n
    full = s.is_full() and d.is_full() and b.is_full()
    rejected = s.add(-1).is_err() and d.insert(-1, "y").is_err() and b.push(0).is_err()
    Ok(exact and full and rejected)

def main() -> Result[(), AllocError | IoError]:
    mut failed = 0
    for n in [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256, 257, 1023, 1024, 1025, 4096]?:
        if not fill(n)?:
            print("failed", n)?
            unchecked:
                failed += 1
    print(failed)?
    Ok(())
"#,
        "0",
    );
}

#[test]
fn byte_writers_and_dict_conversions_are_forwarded() {
    native(
        r#"from std.alloc import FixedDict, FixedBytes

def main() -> Result[(), AllocError | IoError]:
    mut d = FixedDict[str, i64].with_capacity(3)?
    d.insert("a", 1).unwrap()
    d.insert("b", 2).unwrap()
    mut e = FixedDict[str, i64].with_capacity(3)?
    e.insert("c", 3).unwrap()
    print(d.into_keys()?, e.into_values()?)?
    mut b = FixedBytes.with_capacity(40)?
    b.resize(32, 0u8).unwrap()
    n = b.write_float_spec(1.25, 1, 3, 0)
    print(n, b.to_text_range(0, n).unwrap())?
    # A spelling longer than the buffer reports the room it needs and
    # writes nothing past len().
    print(b.write_float_spec(1.25, 1, 40, 0), b.len(), b.capacity())?
    print(b.write_float(2.5) > 0, b.len())?
    Ok(())
"#,
        "[\"a\", \"b\"] [3]\n5 1.250\n-42 32 40\nTrue 32",
    );
}

#[test]
fn eager_get_and_owned_iteration() {
    native(
        r#"from std.alloc import FixedDict, FixedSet

def fallback() -> i64:
    print("default").unwrap()
    8

def lookup(d: &FixedDict[str, i64]) -> i64:
    d.get(&"a", fallback())

def empty() -> FixedDict[str, i64]:
    FixedDict[str, i64].with_capacity(0).unwrap()

def make() -> FixedSet[i64]:
    mut s = FixedSet[i64].with_capacity(2).unwrap()
    s.add(3).unwrap()
    s.add(2).unwrap()
    s

def main() -> ():
    mut d = FixedDict[str, i64].with_capacity(2).unwrap()
    d.insert("a", 0).unwrap()
    d.insert("b", 1).unwrap()
    print(lookup(&d), d.get("missing", 9), len(d), empty().get("a", 7)).unwrap()
    for key in d:
        print(key).unwrap()
    for member in make():
        print(member).unwrap()
"#,
        "default\n0 9 2 7\na\nb\n3\n2",
    );
}

#[test]
fn owned_iteration_consumes_fixed_table_and_cleans_up_early_exit() {
    native(
        r#"from std.alloc import FixedDict

class Token:
    id: i64
    def __del__(self) -> ():
        match print("drop", self.id):
            case _:
                pass

def main() -> ():
    mut d = FixedDict[str, Token].with_capacity(2).unwrap()
    d.insert("a", Token(1)).unwrap()
    d.insert("b", Token(2)).unwrap()
    for key in d:
        print(key).unwrap()
        break
    print("done").unwrap()
"#,
        "a\ndrop 1\ndrop 2\ndone",
    );
    for ty in ["FixedSet[i64]", "FixedDict[i64, i64]"] {
        check_error(
            &format!(
                "from std.alloc import FixedSet, FixedDict\ndef main() -> ():\n    data = {ty}.with_capacity(1).unwrap()\n    for key in data:\n        pass\n    print(len(data)).unwrap()\n"
            ),
            "moved",
        );
    }
}

#[test]
fn eager_lookup_requires_copyable_values() {
    check_error(
        r#"from std.alloc import FixedDict
def main() -> ():
    d = FixedDict[str, list[i64]].with_capacity(2).unwrap()
    print(d.get("a", [1].unwrap())).unwrap()
"#,
        "get cannot return owned dictionary values",
    );
}

#[test]
fn moving_affine_keys_between_tables_drops_each_owner_once() {
    native(
        r#"from std.alloc import StaticDict, FixedDict, FixedSet

class Key:
    n: i64
    def __del__(self) -> ():
        print("key", self.n).unwrap()

def main() -> ():
    mut d = StaticDict[Key, Key, 2]()
    d.update({Key(1): Key(2)}.unwrap()).unwrap()
    d.update({Key(1): Key(3), Key(4): Key(5)}.unwrap()).unwrap()
    print("dropping").unwrap()
    drop(d)
    mut other = FixedDict[Key, i64].with_capacity(2).unwrap()
    other.insert(Key(6), 0).unwrap()
    other.insert(Key(7), 1).unwrap()
    mut s = FixedSet[Key].with_capacity(2).unwrap()
    for key in other:
        s.add(key).unwrap()
    for item in s:
        print("member", item.n).unwrap()
        break
    print("done").unwrap()
"#,
        "key 2\nkey 1\ndropping\nkey 1\nkey 4\nkey 3\nkey 5\nmember 6\nkey 6\nkey 7\ndone",
    );
}

#[test]
fn default_get_handles_unwrapped_factories_once_and_preserves_receiver_loans() {
    native(
        r#"from std.alloc import FixedDict

def make() -> Result[FixedDict[str, i64], AllocError]:
    print("made").unwrap()
    mut d = FixedDict[str, i64].with_capacity(1)?
    d.insert("a", 9).unwrap()
    Ok(d)

def main() -> Result[(), AllocError]:
    print(FixedDict[str, i64].with_capacity(0).unwrap().get("a", 7)).unwrap()
    print(make().unwrap().get("a", 4), make()?.get("b", 6)).unwrap()
    mut d = make()?
    packet = b"abc"
    print((&mut d).get("a", 3), d.get(&packet[:1], 6), d.get(&packet[:2], 6)).unwrap()
    Ok(())
"#,
        "7\nmade\nmade\n9 6\nmade\n9 9 6",
    );
    check_error(
        r#"from std.alloc import FixedDict

def modify(d: &mut FixedDict[str, i64]) -> i64:
    d.insert("b", 7).unwrap()
    8

def main() -> ():
    mut d = FixedDict[str, i64].with_capacity(2).unwrap()
    print(d.get("a", modify(&mut d))).unwrap()
"#,
        "conflicting borrow",
    );
}

#[test]
fn owned_iteration_requires_exclusive_ownership_of_fixed_tables() {
    check_error(
        r#"from std.alloc import FixedDict

def main() -> ():
    d = FixedDict[str, i64].with_capacity(2).unwrap()
    keys = d.keys()
    for key in d:
        print(key, len(keys)).unwrap()
"#,
        "conflicting borrow",
    );
}
