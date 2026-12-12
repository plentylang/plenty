//! The contracts `std.alloc` documents for every fixed-capacity family, run
//! over each family that has them: `FixedList`/`StaticList`,
//! `FixedSet`/`StaticSet`, `FixedDict`/`StaticDict` and
//! `FixedBytes`/`StaticBytes`, with the builtin collection where the contract
//! is shared. See book/src/design/stdlib/alloc.md.
mod support;
use std::process::Command;
use support::assert_visible_stdout as native;

/// Run `source` and compare its output with `expected` in segments separated
/// by `--` lines. Lines within a segment compare as a multiset: the order in
/// which one statement drops several values is unspecified, but each must
/// be dropped exactly once, within that statement.
fn assert_segments(source: &str, expected: &str) {
    let output = support::run_stdout(source);
    let segments = |text: &str| -> Vec<Vec<String>> {
        text.trim_end()
            .split("\n--\n")
            .map(|segment| {
                let mut lines: Vec<String> = segment.lines().map(str::to_owned).collect();
                lines.sort();
                lines
            })
            .collect()
    };
    assert_eq!(segments(&output), segments(expected), "{source}\n{output}");
}

const TOKEN: &str = r#"class Token:
    id: i64

    def __del__(self) -> ():
        match print("drop", self.id):
            case _:
                pass
"#;

#[test]
fn dictionary_values_are_dropped_once_on_every_path() {
    let program = r#"from std.alloc import FixedDict, StaticDict, CapacityError, DictLike

TOKEN
def take[D: DictLike[i64, Token]](d: &mut D, key: i64) -> Result[(), IoError]:
    match d.pop(&key):
        case Some(t):
            print("took", t.id)?
        case Nothing:
            print("missing", key)?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut d = MAKE
    d.insert(1, Token(1)).unwrap()
    d.insert(2, Token(2)).unwrap()
    print("--")?
    match d.insert(3, Token(3)):
        case Err(CapacityError.Full((k, t))):
            print("back", k, t.id)?
        case Ok(_):
            print("room")?
    print("--")?
    match d.get_or_insert(4, Token(4)):
        case Err(CapacityError.Full((k, t))):
            print("back", k, t.id)?
        case Ok(_):
            print("room")?
    print("--")?
    match d.get_or_insert(1, Token(10)):
        case Ok(t):
            print("found", t.id)?
        case Err(_):
            print("full")?
    print("--")?
UPDATE    take(&mut d, 1)?
    take(&mut d, 1)?
    print("--")?
    d.clear()
    print("cleared", len(d))?
    print("--")?
    d.insert(6, Token(6)).unwrap()
    d.insert(7, Token(7)).unwrap()
    values = d.into_values()?
    print("values", len(values))?
    drop(values)
    print("--")?
    mut e = MAKE
    e.insert(8, Token(8)).unwrap()
    e.insert(9, Token(9)).unwrap()
    keys = e.into_keys()?
    print("keys", keys)?
    print("--")?
    mut f = MAKE
    f.insert(11, Token(11)).unwrap()
    print("end")?
    Ok(())
"#
    .replace("TOKEN", TOKEN);
    // `StaticDict` has no `update`.
    let update = r#"    mut other: dict[i64, Token] = {}?
    other.insert(2, Token(20))?
    other.insert(5, Token(50))?
    match d.update(other):
        case Err(CapacityError.Full(back)):
            print("back", len(back), back[&2].id, back[&5].id, len(d), d[&2].id)?
            drop(back)
        case Ok(_):
            print("room")?
    print("--")?
    mut present: dict[i64, Token] = {}?
    present.insert(2, Token(21))?
    d.update(present).unwrap()
    print("replaced", d[&2].id)?
    print("--")?
"#;
    let updated = "back 2 20 50 2 2\ndrop 20\ndrop 50\n--\ndrop 2\nreplaced 21\n--\n";
    let start = "--\nback 3 3\ndrop 3\n--\nback 4 4\ndrop 4\n--\ndrop 10\nfound 1\n--\n";
    let rest = "took 1\ndrop 1\nmissing 1\n--\ndrop LAST\ncleared 0\n--\n\
                values 2\ndrop 6\ndrop 7\n--\ndrop 8\ndrop 9\nkeys [8, 9]\n--\nend\ndrop 11\n";
    let fixed = program
        .replace("MAKE", "FixedDict[i64, Token].with_capacity(2)?")
        .replace("UPDATE", update);
    assert_segments(
        &fixed,
        &format!("{start}{updated}{}", rest.replace("LAST", "21")),
    );
    let fixed = program
        .replace("MAKE", "StaticDict[i64, Token, 2]()")
        .replace("UPDATE", "");
    assert_segments(&fixed, &format!("{start}{}", rest.replace("LAST", "2")));
}

#[test]
fn list_elements_are_dropped_once_on_every_path() {
    let program =
        r#"from std.alloc import FixedList, StaticList, CapacityError, IndexError, ListLike

TOKEN
def add[L: ListLike[Token]](xs: &mut L, id: i64) -> Result[(), IoError]:
    match xs.append(Token(id)):
        case Ok(_):
            print("added", id, xs.len())?
        case Err(_):
            print("rejected", id)?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut xs = MAKE
    add(&mut xs, 1)?
    add(&mut xs, 2)?
    print("--")?
    add(&mut xs, 3)?
    print("--")?
    match xs.insert(0, Token(4)):
        case Err(CapacityError.Full(t)):
            print("back", t.id)?
        case Err(IndexError.OutOfRange(t)):
            print("out of range", t.id)?
        case Ok(_):
            print("room")?
    print("--")?
    mut more: list[Token] = []?
    more.append(Token(5))?
    match xs.extend(more):
        case Err(CapacityError.Full(back)):
            print("back", len(back), back[0].id, len(xs), xs[0].id, xs[1].id)?
            drop(back)
        case Ok(_):
            print("room")?
    print("--")?
    match xs.pop():
        case Some(t):
            print("popped", t.id)?
        case Nothing:
            print("empty")?
    print("--")?
    mut fits: list[Token] = []?
    fits.append(Token(6))?
    xs.extend(fits).unwrap()
    print(len(xs), xs[0].id, xs[1].id)?
    print("--")?
    xs.clear()
    print("cleared", len(xs))?
    print("--")?
    xs.append(Token(7)).unwrap()
    print("end")?
    Ok(())
"#
        .replace("TOKEN", TOKEN);
    let expected = "added 1 1\nadded 2 2\n--\nrejected 3\ndrop 3\n--\nback 4\ndrop 4\n--\n\
                    back 1 5 2 1 2\ndrop 5\n--\npopped 2\ndrop 2\n--\n2 1 6\n--\n\
                    drop 1\ndrop 6\ncleared 0\n--\nend\ndrop 7\n";
    for make in [
        "FixedList[Token].with_capacity(2)?",
        "StaticList[Token, 2]()",
    ] {
        assert_segments(&program.replace("MAKE", make), expected);
    }
}

/// `extend` and `update` add everything or nothing: a rejected call leaves
/// the collection as it was and returns the argument whole. Entries already
/// present need no room, so a set or dictionary can be filled exactly.
#[test]
fn bulk_additions_are_all_or_nothing() {
    let sets = r#"from std.alloc import FixedSet, StaticSet, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut s = MAKE
    s.update({1, 2}?).unwrap()
    match s.update({2, 3, 4}?):
        case Err(CapacityError.Full(back)):
            print(len(back), 2 in back, 3 in back, 4 in back)?
        case Ok(_):
            print("room")?
    print(len(s), 1 in s, 2 in s, 3 in s, s.remaining())?
    s.update({1, 2, 3}?).unwrap()
    print(len(s), 3 in s, s.is_full())?
    print(s.update({4}?).is_err(), s.update({1, 3}?).is_ok(), len(s))?
    Ok(())
"#;
    for make in ["FixedSet[i64].with_capacity(3)?", "StaticSet[i64, 3]()"] {
        native(
            &sets.replace("MAKE", make),
            "3 True True True\n2 True True False 1\n3 True True\nTrue True 3",
        );
    }
    native(
        r#"from std.alloc import FixedDict, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut d = FixedDict[str, i64].with_capacity(3)?
    d.update({"a": 1, "b": 2}?).unwrap()
    match d.update({"b": 20, "c": 3, "e": 5}?):
        case Err(CapacityError.Full(back)):
            print(len(back), back["b"], back["c"], back["e"])?
        case Ok(_):
            print("room")?
    print(d, d.remaining())?
    d.update({"b": 20, "c": 3}?).unwrap()
    print(d, d.is_full())?
    print(d.update({"e": 5}?).is_err(), d.update({"a": 10}?).is_ok(), d)?
    Ok(())
"#,
        "3 20 3 5\n{\"a\": 1, \"b\": 2} 1\n{\"a\": 1, \"b\": 20, \"c\": 3} True\n\
         True True {\"a\": 10, \"b\": 20, \"c\": 3}",
    );
    let lists = r#"from std.alloc import FixedList, StaticList, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut xs = MAKE
    xs.extend([1, 2]?).unwrap()
    match xs.extend([3, 4]?):
        case Err(CapacityError.Full(back)):
            print(back)?
        case Ok(_):
            print("room")?
    print(xs, xs.remaining())?
    xs.extend([3]?).unwrap()
    empty_fits = xs.extend([]?).is_ok()
    one_more = xs.extend([4]?).is_err()
    print(xs, xs.is_full(), empty_fits, one_more)?
    Ok(())
"#;
    for make in ["FixedList[i64].with_capacity(3)?", "StaticList[i64, 3]()"] {
        native(
            &lists.replace("MAKE", make),
            "[3, 4]\n[1, 2] 1\n[1, 2, 3] True True True",
        );
    }
    let bytes = r#"from std.alloc import FixedBytes, StaticBytes

def main() -> Result[(), AllocError | IoError]:
    mut b = MAKE
    b.extend(b"ab").unwrap()
    rejected = b.extend(b"cd").is_err()
    print(rejected, b, b.remaining())?
    b.extend(b"c").unwrap()
    empty_fits = b.extend(b"").is_ok()
    one_more = b.push(100).is_err()
    print(b, b.is_full(), empty_fits, one_more)?
    Ok(())
"#;
    for make in ["FixedBytes.with_capacity(3)?", "StaticBytes[3]()"] {
        native(
            &bytes.replace("MAKE", make),
            "True b\"ab\" 1\nb\"abc\" True True True",
        );
    }
}

/// Within capacity, `insert` takes the builtin list's positions: `0` to
/// `len`, and negative indexes from the end.
#[test]
fn insert_positions_match_the_builtin_list() {
    native(
        r#"from std.alloc import FixedList, StaticList

def main() -> Result[(), AllocError | IoError]:
    mut b: list[i64] = []?
    mut f = FixedList[i64].with_capacity(6)?
    mut s = StaticList[i64, 6]()
    for (index, value) in [(0, 1), (1, 2), (-1, 3), (-3, 4), (4, 5), (0, 6)]?:
        b.insert(index, value)?
        f.insert(index, value).unwrap()
        s.insert(index, value).unwrap()
    print(b)?
    print(f)?
    print(s)?
    Ok(())
"#,
        "[6, 4, 1, 3, 2, 5]\n[6, 4, 1, 3, 2, 5]\n[6, 4, 1, 3, 2, 5]",
    );
}

/// `insert` checks the index before capacity, unlike `list.insert`, which
/// traps (issue #1084). An index outside `-len..=len` returns `OutOfRange` whether or
/// not the list is full; a valid index on a full list returns `Full`. Both
/// give the value back, and it is dropped once, by the caller.
#[test]
fn insert_reports_the_index_before_capacity() {
    let program = r#"from std.alloc import FixedList, StaticList, CapacityError, IndexError

TOKEN
def attempt(xs: &mut LIST, index: i64, id: i64) -> Result[(), IoError]:
    match xs.insert(index, Token(id)):
        case Ok(_):
            print("inserted", id)?
        case Err(CapacityError.Full(t)):
            print("full", t.id)?
        case Err(IndexError.OutOfRange(t)):
            print("out of range", t.id)?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut xs = MAKE
    xs.append(Token(1)).unwrap()
    xs.append(Token(2)).unwrap()
    attempt(&mut xs, -3, 3)?
    print("--")?
    attempt(&mut xs, 3, 4)?
    print("--")?
    attempt(&mut xs, 1000000, 5)?
    print("--")?
    attempt(&mut xs, -2, 6)?
    print("--")?
    attempt(&mut xs, -4, 7)?
    print("--")?
    attempt(&mut xs, 4, 8)?
    print("--")?
    attempt(&mut xs, i64.MIN, 9)?
    print("--")?
    attempt(&mut xs, i64.MAX, 12)?
    print("--")?
    attempt(&mut xs, 3, 10)?
    print("--")?
    attempt(&mut xs, 0, 11)?
    print("--")?
    print(len(xs), xs[0].id, xs[1].id, xs[2].id)?
    print("--")?
    Ok(())
"#
    .replace("TOKEN", TOKEN);
    // Not full: `-len - 1`, `len + 1` and far out of range; then a valid
    // insertion fills the list. Full: `-len - 1`, `len + 1`, `i64.MIN` and
    // `i64.MAX`, then valid indexes.
    let expected = "out of range 3\ndrop 3\n--\nout of range 4\ndrop 4\n--\n\
                    out of range 5\ndrop 5\n--\ninserted 6\n--\n\
                    out of range 7\ndrop 7\n--\nout of range 8\ndrop 8\n--\n\
                    out of range 9\ndrop 9\n--\nout of range 12\ndrop 12\n--\nfull 10\ndrop 10\n--\n\
                    full 11\ndrop 11\n--\n3 6 1 2\n--\ndrop 6\ndrop 1\ndrop 2\n";
    for (list, make) in [
        ("FixedList[Token]", "FixedList[Token].with_capacity(3)?"),
        ("StaticList[Token, 3]", "StaticList[Token, 3]()"),
    ] {
        assert_segments(
            &program.replace("LIST", list).replace("MAKE", make),
            expected,
        );
    }
}

/// Builtin `list.insert` still traps outside `-len..=len` (issue #1084).
#[test]
fn builtin_list_insert_outside_the_list_traps() {
    let source = r#"def main() -> Result[(), AllocError | IoError]:
    which = args()?[1]
    mut b = [1, 2]?
    if which == "0":
        b.insert(3, 0)?
    elif which == "1":
        b.insert(-3, 0)?
    print("not reached")?
    Ok(())
"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    plenty::compile_file_to_executable(&path, &executable, None)
        .unwrap_or_else(|error| panic!("{error}"));
    for case in 0..2 {
        let output = Command::new(&executable)
            .arg(case.to_string())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "case {case}: {stderr}");
        assert!(output.stdout.is_empty(), "case {case}");
        assert!(stderr.contains("list.insert"), "case {case}: {stderr}");
    }
}

/// Removing or reading from an empty collection returns `Nothing` in every
/// family, as for the builtin collections.
#[test]
fn empty_collections_return_nothing() {
    native(
        r#"from std.alloc import FixedList, StaticList, FixedSet, StaticSet, FixedDict, StaticDict, FixedBytes, StaticBytes

def main() -> Result[(), AllocError | IoError]:
    mut b: list[i64] = []?
    mut f = FixedList[i64].with_capacity(2)?
    mut s = StaticList[i64, 2]()
    print(b.pop().is_none(), b.pop(0).is_none(), b.get(0).is_none(), b.get(-1).is_none())?
    print(f.pop().is_none(), f.pop(0).is_none(), f.get(0).is_none(), f.get(-1).is_none())?
    print(s.pop().is_none(), s.pop(0).is_none(), s.get(0).is_none(), s.get(-1).is_none())?
    mut bs: set[i64] = set[i64]()?
    mut fs = FixedSet[i64].with_capacity(2)?
    mut ss = StaticSet[i64, 2]()
    print(bs.pop().is_none(), fs.pop().is_none(), ss.pop().is_none())?
    print(bs.discard(&1), fs.discard(&1), ss.discard(&1))?
    mut bd: dict[i64, i64] = {}?
    mut fd = FixedDict[i64, i64].with_capacity(2)?
    mut sd = StaticDict[i64, i64, 2]()
    print(bd.pop(&1).is_none(), fd.pop(&1).is_none(), sd.pop(&1).is_none())?
    print(bd.get(&1).is_none(), fd.get(&1).is_none(), sd.get(&1).is_none())?
    print(fd.get_ref(&1).is_none(), sd.get_mut(&1).is_none())?
    mut fb = FixedBytes.with_capacity(2)?
    mut sb = StaticBytes[2]()
    print(fb.pop().is_none(), sb.pop().is_none())?
    Ok(())
"#,
        "True True True True\nTrue True True True\nTrue True True True\n\
         True True True\nFalse False False\nTrue True True\nTrue True True\n\
         True True\nTrue True",
    );
}

/// Capacity zero is valid and always full: every addition is rejected with
/// its input, and empty additions succeed.
#[test]
fn zero_capacity_rejects_every_addition() {
    native(
        r#"from std.alloc import FixedList, StaticList, FixedSet, StaticSet, FixedDict, StaticDict, FixedBytes, StaticBytes, CapacityError

def main() -> Result[(), AllocError | IoError]:
    mut fl = FixedList[i64].with_capacity(0)?
    mut sl = StaticList[i64, 0]()
    mut fs = FixedSet[i64].with_capacity(0)?
    mut ss = StaticSet[i64, 0]()
    mut fd = FixedDict[i64, i64].with_capacity(0)?
    mut sd = StaticDict[i64, i64, 0]()
    mut fb = FixedBytes.with_capacity(0)?
    mut sb = StaticBytes[0]()
    print(fl.is_full(), sl.is_full(), fs.is_full(), ss.is_full(), fd.is_full(), sd.is_full(), fb.is_full(), sb.is_full())?
    print(fl.capacity(), sl.capacity(), fs.capacity(), ss.capacity(), fd.capacity(), sd.capacity(), fb.capacity(), sb.capacity())?
    match fl.append(1):
        case Err(CapacityError.Full(v)):
            print("list", v)?
        case Ok(_):
            pass
    match sl.insert(0, 2):
        case Err(CapacityError.Full(v)):
            print("list", v)?
        case _:
            pass
    match fs.add(3):
        case Err(CapacityError.Full(v)):
            print("set", v)?
        case Ok(_):
            pass
    match ss.insert(4):
        case Err(CapacityError.Full(v)):
            print("set", v)?
        case Ok(_):
            pass
    match fd.get_or_insert(5, 50):
        case Err(CapacityError.Full((k, v))):
            print("dict", k, v)?
        case Ok(_):
            pass
    match sd.insert(6, 60):
        case Err(CapacityError.Full((k, v))):
            print("dict", k, v)?
        case Ok(_):
            pass
    match fb.push(7):
        case Err(CapacityError.Full(v)):
            print("bytes", v)?
        case Ok(_):
            pass
    print(fl.append(1).is_err(), sl.append(1).is_err(), fl.insert(0, 1).is_err(), fs.insert(1).is_err(), ss.add(1).is_err())?
    print(fd.insert(1, 1).is_err(), sd.get_or_insert(1, 1).is_err(), sb.push(1).is_err())?
    print(fl.extend([1]?).is_err(), sl.extend([1]?).is_err(), fs.update({1}?).is_err(), ss.update({1}?).is_err(), fd.update({1: 1}?).is_err())?
    print(fb.extend(b"a").is_err(), sb.extend(b"a").is_err(), fb.resize(1, 0).is_err(), sb.resize(1, 0).is_err())?
    print(fl.extend([]?).is_ok(), sl.extend([]?).is_ok(), fs.update(set[i64]()?).is_ok(), ss.update(set[i64]()?).is_ok(), fd.update(dict[i64, i64]()?).is_ok())?
    print(fb.extend(b"").is_ok(), sb.extend(b"").is_ok(), fb.resize(0, 0).is_ok(), sb.resize(0, 0).is_ok())?
    print(fl.reserve(0).is_ok(), sl.reserve(0).is_ok(), fs.reserve(0).is_ok(), ss.reserve(0).is_ok(), fd.reserve(0).is_ok(), sd.reserve(0).is_ok(), fb.reserve(0).is_ok(), sb.reserve(0).is_ok())?
    print(fl.reserve(1).is_err(), sl.reserve(1).is_err(), fs.reserve(1).is_err(), ss.reserve(1).is_err(), fd.reserve(1).is_err(), sd.reserve(1).is_err(), fb.reserve(1).is_err(), sb.reserve(1).is_err())?
    fl.clear()
    sl.sort()
    fs.clear()
    sd.clear()
    fb.clear()
    print(fl, sl, fs, ss, fd, sd, fb, sb)?
    print(len(fl), len(sl), len(fs), len(ss), len(fd), len(sd), len(fb), len(sb))?
    Ok(())
"#,
        "True True True True True True True True\n0 0 0 0 0 0 0 0\n\
         list 1\nlist 2\nset 3\nset 4\ndict 5 50\ndict 6 60\nbytes 7\n\
         True True True True True\nTrue True True\nTrue True True True True\n\
         True True True True\nTrue True True True True\nTrue True True True\n\
         True True True True True True True True\nTrue True True True True True True True\n\
         [] [] set() set() {} {} b\"\" b\"\"\n0 0 0 0 0 0 0 0",
    );
}

/// A negative capacity request is `CapacityOverflow` for a fixed collection
/// and `Full(())` for a static one, which never reports `AllocError`.
#[test]
fn negative_capacity_requests() {
    native(
        r#"from std.alloc import FixedList, StaticList, FixedSet, StaticSet, FixedDict, StaticDict, FixedBytes, StaticBytes, CapacityError

def outcome(r: Result[(), CapacityError[()] | AllocError]) -> str:
    match r:
        case Ok(_):
            "ok"
        case Err(CapacityError.Full(_)):
            "full"
        case Err(AllocError.CapacityOverflow):
            "overflow"
        case Err(AllocError.OutOfMemory):
            "out of memory"

def built[T](r: Result[T, AllocError]) -> str:
    match r:
        case Ok(_):
            "ok"
        case Err(AllocError.CapacityOverflow):
            "overflow"
        case Err(AllocError.OutOfMemory):
            "out of memory"

def main() -> Result[(), AllocError | IoError]:
    mut fl = FixedList[i64].with_capacity(2)?
    mut sl = StaticList[i64, 2]()
    mut fs = FixedSet[i64].with_capacity(2)?
    mut ss = StaticSet[i64, 2]()
    mut fd = FixedDict[i64, i64].with_capacity(2)?
    mut sd = StaticDict[i64, i64, 2]()
    mut fb = FixedBytes.with_capacity(2)?
    mut sb = StaticBytes[2]()
    print(outcome(fl.reserve(-1)), outcome(fs.reserve(-1)), outcome(fd.reserve(-1)), outcome(fb.reserve(-1)), outcome(fb.resize(-1, 0)))?
    print(outcome(sl.reserve(-1)), outcome(ss.reserve(-1)), outcome(sd.reserve(-1)), outcome(sb.reserve(-1)), outcome(sb.resize(-1, 0)))?
    print(outcome(fl.reserve(2)), outcome(sl.reserve(2)), outcome(fl.reserve(3)), outcome(sl.reserve(3)))?
    print(outcome(fb.resize(2, 0)), outcome(sb.resize(2, 0)), outcome(fb.resize(3, 0)), outcome(sb.resize(3, 0)))?
    print(built(FixedList[i64].with_capacity(-1)), built(FixedSet[i64].with_capacity(-1)), built(FixedDict[i64, i64].with_capacity(-1)))?
    print(len(fb), len(sb), fb, sb)?
    Ok(())
"#,
        "overflow overflow overflow overflow overflow\nfull full full full full\n\
         ok ok full full\nok ok full full\noverflow overflow overflow\n\
         2 2 b\"\\x00\\x00\" b\"\\x00\\x00\"",
    );
}

/// Fixed and static collections compare by contents inside a class,
/// including a one-field wrapper class and a wrapper of a wrapper. A fixed
/// collection's capacity is not part of its value; a static one's is part of
/// its type.
#[test]
fn collections_inside_classes_compare_by_contents() {
    native(
        r#"from std.alloc import FixedList, StaticList, FixedSet, StaticSet, FixedDict, StaticDict, FixedBytes, StaticBytes

class Fixed:
    rows: FixedList[i64]
    tags: FixedSet[str]
    counts: FixedDict[str, i64]
    raw: FixedBytes

class Inline:
    rows: StaticList[i64, 2]
    tags: StaticSet[str, 2]
    counts: StaticDict[str, i64, 2]
    raw: StaticBytes[4]

class Raw:
    raw: StaticBytes[4]

class Tags:
    tags: FixedSet[str]

class Outer:
    inner: Raw

def fixed(capacity: i64, last: u8) -> Result[Fixed, AllocError]:
    mut f = Fixed(FixedList[i64].with_capacity(capacity)?, FixedSet[str].with_capacity(capacity)?, FixedDict[str, i64].with_capacity(capacity)?, FixedBytes.with_capacity(capacity)?)
    f.rows.append(1).unwrap()
    f.tags.add("a").unwrap()
    f.counts.insert("a", 1).unwrap()
    f.raw.push(last).unwrap()
    Ok(f)

def inline(last: u8) -> Inline:
    mut i = Inline(StaticList[i64, 2](), StaticSet[str, 2](), StaticDict[str, i64, 2](), StaticBytes[4]())
    i.rows.append(1).unwrap()
    i.tags.add("a").unwrap()
    i.counts.insert("a", 1).unwrap()
    i.raw.push(last).unwrap()
    i

def raw(last: u8) -> Raw:
    mut r = Raw(StaticBytes[4]())
    r.raw.push(last).unwrap()
    r

def tags(capacity: i64, extra: bool) -> Result[Tags, AllocError]:
    mut t = Tags(FixedSet[str].with_capacity(capacity)?)
    t.tags.add("x").unwrap()
    if extra:
        t.tags.add("y").unwrap()
    Ok(t)

def main() -> Result[(), AllocError | IoError]:
    print(fixed(2, 7)? == fixed(5, 7)?, fixed(2, 7)? == fixed(2, 8)?)?
    print(inline(7) == inline(7), inline(7) != inline(8))?
    print(raw(7) == raw(7), raw(7) == raw(8), Outer(raw(7)) == Outer(raw(7)), Outer(raw(7)) == Outer(raw(8)))?
    mut longer = raw(7)
    longer.raw.push(0).unwrap()
    print(longer == raw(7))?
    print(tags(1, False)? == tags(4, False)?, tags(2, False)? == tags(2, True)?)?
    print(inline(65))?
    print(Outer(raw(66)), tags(1, False)?)?
    Ok(())
"#,
        "True False\nTrue True\nTrue False True False\nFalse\nTrue False\n\
         Inline(rows=[1], tags={\"a\"}, counts={\"a\": 1}, raw=b\"A\")\n\
         Outer(inner=Raw(raw=b\"B\")) Tags(tags={\"x\"})",
    );
}

/// A static collection returned by a call compares directly, as a named one
/// does.
#[test]
fn temporary_static_collections_compare() {
    native(
        r#"from std.alloc import StaticList, StaticSet, StaticDict, StaticBytes

def words(n: i64) -> Result[StaticList[str, 2], AllocError]:
    mut xs = StaticList[str, 2]()
    xs.append(f"word {n} long enough to need its own storage"?).unwrap()
    Ok(xs)

def table(n: i64) -> Result[StaticDict[str, i64, 2], AllocError]:
    mut d = StaticDict[str, i64, 2]()
    d.insert(f"key {n} long enough to need its own storage"?, n).unwrap()
    Ok(d)

def main() -> Result[(), AllocError | IoError]:
    xs = words(1)?
    print(xs == words(1)?, words(2)? != xs, &xs == &words(1)?, words(1)? == words(2)?)?
    b = StaticBytes[2]()
    s = StaticSet[i64, 2]()
    print(b == StaticBytes[2](), StaticBytes[2]() == b, s == StaticSet[i64, 2]())?
    d = table(1)?
    print(d == table(1)?, table(2)? != d, table(1)? == table(2)?)?
    Ok(())
"#,
        "True True True False\nTrue True True\nTrue True False",
    );
}

/// Each temporary operand of `==` drops once, at the end of its statement.
/// When `?` returns from the right operand, the held left temporary drops
/// once, as does a temporary whose element is the left operand of `in`,
/// and a left place drops only at the end of its function. An operand
/// skipped by `and`, `or` or a conditional expression is never made, and a
/// loop condition, `break` or `continue` drops both temporaries each time.
#[test]
fn temporary_static_operands_drop_once() {
    let program = r#"from std.alloc import StaticList, StaticSet, StaticDict

TOKEN
def make(n: i64) -> StaticList[Token, 2]:
    match print("make", n):
        case _:
            pass
    mut xs = StaticList[Token, 2]()
    xs.append(Token(n)).unwrap()
    xs

def table(n: i64) -> StaticDict[i64, Token, 2]:
    match print("table", n):
        case _:
            pass
    mut d = StaticDict[i64, Token, 2]()
    d.insert(n, Token(n)).unwrap()
    d

def fails(n: i64, fail: bool) -> Result[StaticList[Token, 2], IoError]:
    if fail:
        return Err(IoError.Other)
    Ok(make(n))

def left_temporary(fail: bool) -> Result[bool, IoError]:
    r = make(10) == fails(11, fail)?
    Ok(r)

def left_place(fail: bool) -> Result[bool, IoError]:
    a = make(12)
    r = a == fails(13, fail)?
    Ok(r)

def ids(n: i64) -> StaticSet[i64, 2]:
    mut s = StaticSet[i64, 2]()
    s.add(n).unwrap()
    s

def failing_ids(fail: bool) -> Result[StaticSet[i64, 2], IoError]:
    if fail:
        return Err(IoError.Other)
    Ok(ids(14))

def left_element(fail: bool) -> Result[bool, IoError]:
    r = make(14)[0].id in failing_ids(fail)?
    Ok(r)

def loops() -> Result[(), AllocError | IoError]:
    mut i = 0
    while i < 3:
        unchecked:
            i += 1
        if make(20) == make(21):
            break
        if i == 2:
            continue
        print("while", i)?
        print("--")?
    for j in range(3):
        if make(j) != make(1):
            continue
        print("for", j)?
        break
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    flag = len(args()?) > 5
    print("failed", left_temporary(True).is_err())?
    print("--")?
    print("failed", left_place(True).is_err())?
    print("--")?
    print("failed", left_element(True).is_err())?
    print("--")?
    print("part", make(30)[0].id in ids(30), table(31)[&31].id not in ids(30))?
    print("--")?
    print("index", table(33)[&33].id, make(34)[-1].id)?
    print("--")?
    loops()?
    print("--")?
    named = make(5)
    print("--")?
    print("eq", make(1) == make(1), make(2) != named)?
    print("--")?
    print("dict", table(3) == table(3), table(4) != table(6))?
    print("--")?
    print("and", flag and make(7) == named)?
    print("--")?
    print("or", not flag or make(8) == named)?
    print("--")?
    print("cond", (make(9) == named) if flag else False)?
    print("--")?
    mut i = 0
    while make(i) != make(2):
        print("loop", i)?
        print("--")?
        unchecked:
            i += 1
    print("--")?
    print("end")?
    Ok(())
"#
    .replace("TOKEN", TOKEN);
    assert_segments(
        &program,
        "make 10\ndrop 10\nfailed True\n--\nmake 12\ndrop 12\nfailed True\n--\n\
         make 14\ndrop 14\nfailed True\n--\n\
         make 30\ntable 31\ndrop 30\ndrop 31\npart True True\n--\n\
         table 33\nmake 34\ndrop 33\ndrop 34\nindex 33 34\n--\n\
         make 20\nmake 21\ndrop 20\ndrop 21\nwhile 1\n--\n\
         make 20\nmake 21\ndrop 20\ndrop 21\n\
         make 20\nmake 21\ndrop 20\ndrop 21\nwhile 3\n--\n\
         make 0\nmake 1\ndrop 0\ndrop 1\n\
         make 1\nmake 1\ndrop 1\ndrop 1\nfor 1\n--\n\
         make 5\n--\nmake 1\nmake 1\nmake 2\ndrop 1\ndrop 1\ndrop 2\neq True True\n--\n\
         table 3\ntable 3\ntable 4\ntable 6\ndrop 3\ndrop 3\ndrop 4\ndrop 6\ndict True True\n--\n\
         and False\n--\nor True\n--\ncond False\n--\n\
         make 0\nmake 2\ndrop 0\ndrop 2\nloop 0\n--\n\
         make 1\nmake 2\ndrop 1\ndrop 2\nloop 1\n--\n\
         make 2\nmake 2\ndrop 2\ndrop 2\n--\nend\ndrop 5\n",
    );
}

/// A left operand of `==`, `!=`, `in` or `not in` that is a generic call, a
/// method call or a conditional expression is evaluated once, before a
/// temporary static collection on the right. Evaluating it twice would count
/// twice, or use `owned` after moving it.
#[test]
fn left_operands_beside_temporary_static_collections_are_evaluated_once() {
    native(
        r#"from std.alloc import StaticList, StaticSet

def one() -> StaticList[i64, 2]:
    mut xs = StaticList[i64, 2]()
    xs.append(1).unwrap()
    xs

def ones() -> StaticSet[i64, 2]:
    mut s = StaticSet[i64, 2]()
    s.add(1).unwrap()
    s

def tick(c: &mut i64) -> StaticList[i64, 2]:
    unchecked:
        *c += 1
    one()

def count(c: &mut i64) -> i64:
    unchecked:
        *c += 1
    1

def ident[T](x: T) -> T:
    x

class Counter:
    n: i64

    def list(self: &mut Counter) -> StaticList[i64, 2]:
        unchecked:
            self.n += 1
        one()

    def item(self: &mut Counter) -> i64:
        unchecked:
            self.n += 1
        1

def main() -> Result[(), AllocError | IoError]:
    flag = len(args()?) > 5
    mut c = 0
    print(ident(tick(&mut c)) == one(), ident(tick(&mut c)) != one(), c)?
    mut k = Counter(0)
    print(k.list() == one(), k.list() != one(), k.n)?
    mut d = 0
    print((tick(&mut d) if flag else tick(&mut d)) == one(), (tick(&mut d) if flag else tick(&mut d)) != one(), d)?
    mut e = 0
    print(ident(count(&mut e)) in one(), ident(count(&mut e)) not in ones(), e)?
    mut m = Counter(0)
    print(m.item() in ones(), m.item() not in one(), m.n)?
    mut f = 0
    print((count(&mut f) if flag else count(&mut f)) in one(), (count(&mut f) if flag else count(&mut f)) not in ones(), f)?
    owned = one()
    print(ident(owned) == one())?
    Ok(())
"#,
        "True False 2\nTrue False 2\nTrue False 2\nTrue False 2\nTrue False 2\nTrue False 2\nTrue",
    );
}

/// The left place of `==` is borrowed before a temporary right operand is
/// evaluated, so a call that modifies it is rejected, as for `list`.
#[test]
fn comparing_with_a_call_that_modifies_the_left_operand_is_rejected() {
    for (ty, make, add) in [
        ("list[i64]", "[]?", "xs.append(9)?"),
        (
            "StaticList[i64, 2]",
            "StaticList[i64, 2]()",
            "xs.append(9).unwrap()",
        ),
        (
            "StaticSet[i64, 2]",
            "StaticSet[i64, 2]()",
            "xs.add(9).unwrap()",
        ),
        (
            "StaticDict[i64, i64, 2]",
            "StaticDict[i64, i64, 2]()",
            "xs.insert(9, 9).unwrap()",
        ),
        ("StaticBytes[2]", "StaticBytes[2]()", "xs.push(9).unwrap()"),
    ] {
        let source = format!(
            r#"from std.alloc import StaticList, StaticSet, StaticDict, StaticBytes

def bump(xs: &mut {ty}) -> Result[{ty}, AllocError]:
    {add}
    Ok({make})

def main() -> Result[(), AllocError | IoError]:
    mut a: {ty} = {make}
    print(a == bump(&mut a)?)?
    Ok(())
"#
        );
        let error = support::check_file_error(&source);
        assert!(
            error.contains(":9:26: conflicting borrow: cannot modify or exclusively borrow `a` while it is borrowed"),
            "{ty}: {error}"
        );
        assert!(
            error.contains(":9:11: note: the shared borrow of `a` starts here"),
            "{ty}: {error}"
        );
    }
}

/// Every family of `i64` collections holding one `1`, with the statements
/// that build it in a function returning `Result[_, AllocError]`.
const INT_FAMILIES: [(&str, &str); 8] = [
    ("list[i64]", "xs = [1]?"),
    ("set[i64]", "mut xs = set[i64]()?\n    xs.add(1)?"),
    (
        "dict[i64, i64]",
        "mut xs = dict[i64, i64]()?\n    xs.insert(1, 1)?",
    ),
    (
        "FixedList[i64]",
        "mut xs = FixedList[i64].with_capacity(2)?\n    xs.append(1).unwrap()",
    ),
    (
        "StaticList[i64, 2]",
        "mut xs = StaticList[i64, 2]()\n    xs.append(1).unwrap()",
    ),
    (
        "StaticSet[i64, 2]",
        "mut xs = StaticSet[i64, 2]()\n    xs.add(1).unwrap()",
    ),
    (
        "StaticDict[i64, i64, 2]",
        "mut xs = StaticDict[i64, i64, 2]()\n    xs.insert(1, 1).unwrap()",
    ),
    (
        "StaticBytes[2]",
        "mut xs = StaticBytes[2]()\n    xs.push(1).unwrap()",
    ),
];

/// Every family of `str` collections holding the one string `word()`
/// returns, built as for [`INT_FAMILIES`].
const STR_FAMILIES: [(&str, &str); 7] = [
    ("list[str]", "xs = [word()?]?"),
    ("set[str]", "mut xs = set[str]()?\n    xs.add(word()?)?"),
    (
        "dict[str, i64]",
        "mut xs = dict[str, i64]()?\n    xs.insert(word()?, 1)?",
    ),
    (
        "FixedList[str]",
        "mut xs = FixedList[str].with_capacity(2)?\n    xs.append(word()?).unwrap()",
    ),
    (
        "StaticList[str, 2]",
        "mut xs = StaticList[str, 2]()\n    xs.append(word()?).unwrap()",
    ),
    (
        "StaticSet[str, 2]",
        "mut xs = StaticSet[str, 2]()\n    xs.add(word()?).unwrap()",
    ),
    (
        "StaticDict[str, i64, 2]",
        "mut xs = StaticDict[str, i64, 2]()\n    xs.insert(word()?, 1).unwrap()",
    ),
];

/// A place whose index has a side effect evaluates that index once on
/// either side of `==`, `!=`, `in` and `not in` and as an indexing base,
/// beside a temporary collection of every family, whether the place is in
/// a `list` or a `StaticList`.
#[test]
fn computed_place_indices_beside_temporaries_are_evaluated_once() {
    for (ty, fill) in INT_FAMILIES {
        let keyed = ty.contains("Set") || ty.contains("set") || ty.contains("ict");
        let (element, expected) = if keyed {
            // A dictionary's `d[k]` reads its owner for the row and the value.
            if ty.contains("ict") {
                ("print(rows[at(&mut e)][&1], e)?", "1 1")
            } else {
                ("print(e)?", "0")
            }
        } else {
            (
                "print(rows[at(&mut e)][at(&mut e)] in make()?, rows[at(&mut e)][at(&mut e)], e)?",
                "True 1 4",
            )
        };
        let mut outers = vec!["rows = [make()?]?".to_owned()];
        if ty.starts_with("Static") {
            outers.push(format!(
                "mut rows = StaticList[{ty}, 2]()\n    rows.append(make()?).unwrap()"
            ));
        }
        for outer in outers {
            let source = format!(
                r#"from std.alloc import FixedList, StaticList, StaticSet, StaticDict, StaticBytes

def make() -> Result[{ty}, AllocError]:
    {fill}
    Ok(xs)

def at(count: &mut i64) -> i64:
    unchecked:
        *count += 1
    0

def main() -> Result[(), AllocError | IoError]:
    {outer}
    mut c = 0
    print(rows[at(&mut c)] == make()?, make()? != rows[at(&mut c)], &rows[at(&mut c)] == make()?, c)?
    mut d = 0
    print(1 in rows[at(&mut d)], 2 not in rows[at(&mut d)], d)?
    mut e = 0
    {element}
    Ok(())
"#
            );
            let output = support::run_stdout(&source);
            assert_eq!(
                output.trim_end(),
                format!("True False True 3\nTrue True 2\n{expected}"),
                "{ty} in {outer}"
            );
        }
    }
}

/// A reference is the left operand of `in` and `not in` beside a temporary
/// collection of every family: a named reference, one returned by a call
/// and a borrowed element, with the element itself for comparison.
#[test]
fn references_are_left_operands_of_in_beside_temporary_collections() {
    for (ty, fill) in STR_FAMILIES {
        let source = format!(
            r#"from std.alloc import FixedList, StaticList, StaticSet, StaticDict

def word() -> Result[str, AllocError]:
    f"a word long enough to need its own storage {{1}}"

def make() -> Result[{ty}, AllocError]:
    {fill}
    Ok(xs)

def first(xs: &list[str]) -> &str:
    &xs[0]

def main() -> Result[(), AllocError | IoError]:
    ws = [word()?, "other"]?
    r = first(&ws)
    other = &ws[1]
    print(r in make()?, r not in make()?, other in make()?, other not in make()?)?
    print(first(&ws) in make()?, &ws[0] in make()?, ws[0] in make()?, &ws[1] not in make()?)?
    Ok(())
"#
        );
        let output = support::run_stdout(&source);
        assert_eq!(
            output.trim_end(),
            "True False False True\nTrue True True True",
            "{ty}"
        );
    }
    for (ty, fill) in INT_FAMILIES {
        if ty == "StaticBytes[2]" {
            continue;
        }
        let source = format!(
            r#"from std.alloc import FixedList, StaticList, StaticSet, StaticDict

def make() -> Result[{ty}, AllocError]:
    {fill}
    Ok(xs)

def first(xs: &list[i64]) -> &i64:
    &xs[0]

def main() -> Result[(), AllocError | IoError]:
    ns = [1, 2]?
    r = first(&ns)
    other = &ns[1]
    print(r in make()?, r not in make()?, other in make()?, first(&ns) in make()?, &ns[1] not in make()?)?
    Ok(())
"#
        );
        let output = support::run_stdout(&source);
        assert_eq!(output.trim_end(), "True False False True True", "{ty}");
    }
}

/// The owner of a left operand of `in` stays borrowed while the right
/// operand is evaluated, so a call that modifies it is rejected: for an
/// element in place beside every family, and for a named reference to one
/// beside a static collection.
#[test]
fn searching_a_call_that_modifies_the_left_operand_is_rejected() {
    for (ty, fill) in STR_FAMILIES {
        for (setup, needle) in [("", "ws[0]"), ("r = &ws[0]", "r")] {
            // Beside a builtin or `FixedList` temporary, a named reference
            // to a string is read before the call without holding its owner.
            if needle == "r" && !ty.starts_with("Static") {
                continue;
            }
            let source = format!(
                r#"from std.alloc import FixedList, StaticList, StaticSet, StaticDict

def word() -> Result[str, AllocError]:
    f"a word long enough to need its own storage {{1}}"

def wipe(ws: &mut list[str]) -> Result[{ty}, AllocError]:
    ws.clear()
    {fill}
    Ok(xs)

def main() -> Result[(), AllocError | IoError]:
    mut ws = [word()?]?
    {setup}
    print({needle} in wipe(&mut ws)?)?
    Ok(())
"#
            );
            let error = support::check_file_error(&source);
            assert!(
                error.contains(
                    "conflicting borrow: cannot modify or exclusively borrow `ws` while `ws[0]` is borrowed"
                ),
                "{ty} {needle}: {error}"
            );
        }
    }
}

/// A field or element of a temporary is the left operand of `in` and
/// `not in` beside a temporary collection of every family.
#[test]
fn parts_of_temporaries_are_left_operands_of_in() {
    for (ty, fill) in INT_FAMILIES {
        if ty == "StaticBytes[2]" {
            continue;
        }
        let source = format!(
            r#"from std.alloc import FixedList, StaticList, StaticSet, StaticDict

class Point:
    id: i64
    name: str

def make() -> Result[{ty}, AllocError]:
    {fill}
    Ok(xs)

def point(id: i64) -> Result[Point, AllocError]:
    Ok(Point(id, f"point {{id}}"?))

def points(id: i64) -> Result[list[Point], AllocError]:
    [point(id)?]

def fixed(id: i64) -> Result[FixedList[Point], AllocError]:
    mut ps = FixedList[Point].with_capacity(2)?
    ps.append(point(id)?).unwrap()
    Ok(ps)

def static(id: i64) -> Result[StaticList[Point, 2], AllocError]:
    mut ps = StaticList[Point, 2]()
    ps.append(point(id)?).unwrap()
    Ok(ps)

def table(id: i64) -> Result[StaticDict[i64, Point, 2], AllocError]:
    mut ps = StaticDict[i64, Point, 2]()
    ps.insert(id, point(id)?).unwrap()
    Ok(ps)

def main() -> Result[(), AllocError | IoError]:
    print(point(1)?.id in make()?, point(2)?.id not in make()?)?
    print(points(1)?[0].id in make()?, points(2)?[0].id in make()?)?
    print(fixed(1)?[0].id in make()?, fixed(2)?[0].id in make()?)?
    print(static(1)?[0].id in make()?, static(2)?[0].id in make()?)?
    print(table(1)?[&1].id in make()?, table(2)?[&2].id in make()?)?
    Ok(())
"#
        );
        let output = support::run_stdout(&source);
        assert_eq!(
            output.trim_end(),
            "True True\nTrue False\nTrue False\nTrue False\nTrue False",
            "{ty}"
        );
    }
}

/// `&mut a` on the left of `==` borrows `a` exclusively until the
/// comparison ends, so a right operand that reads `a` is rejected for every
/// family, and one that does not is compared.
#[test]
fn an_exclusively_borrowed_left_operand_stays_borrowed() {
    for (ty, fill) in INT_FAMILIES {
        let program = |right: &str| {
            format!(
                r#"from std.alloc import FixedList, StaticList, StaticSet, StaticDict, StaticBytes

def make() -> Result[{ty}, AllocError]:
    {fill}
    Ok(xs)

def peek(xs: &{ty}) -> Result[{ty}, AllocError]:
    make()

def main() -> Result[(), AllocError | IoError]:
    mut a = make()?
    print(&mut a == {right}, &mut a != {right})?
    Ok(())
"#
            )
        };
        assert_eq!(
            support::run_stdout(&program("make()?")).trim_end(),
            "True False",
            "{ty}"
        );
        let error = support::check_file_error(&program("peek(&a)?"));
        assert!(
            error.contains(":27: conflicting borrow: cannot read or borrow `a` while it is exclusively borrowed")
                && error.contains(":16: note: the exclusive borrow of `a` starts here"),
            "{ty}: {error}"
        );
    }
}

/// `==` and `!=` answer by contents for every operand shape of every
/// family and element type, the builtin `list` included: a name, an element at a literal,
/// computed or negative index, a field, a temporary, a whole list of them
/// and a class holding one. `one()` and `stale()` hold the same element,
/// `stale()` over a row left by a removal; `two()` holds one more. Each
/// comparison runs in its own function, as an assigned value and as an `if`
/// condition, and is the last use of the places it names.
#[test]
fn comparisons_of_every_operand_shape_answer_by_contents() {
    // (type, empty value, add `V`, remove the second value, the two values)
    let mut families: Vec<(String, String, &str, &str, &str, &str)> = vec![
        (
            "StaticBytes[2]".into(),
            "StaticBytes[2]()".into(),
            "xs.push(V).unwrap()",
            "xs.pop()",
            "1",
            "2",
        ),
        (
            "StaticSet[i64, 2]".into(),
            "StaticSet[i64, 2]()".into(),
            "xs.add(V).unwrap()",
            "xs.discard(&2)",
            "1",
            "2",
        ),
        (
            "StaticDict[i64, i64, 2]".into(),
            "StaticDict[i64, i64, 2]()".into(),
            "xs.insert(V, V).unwrap()",
            "xs.pop(&2)",
            "1",
            "2",
        ),
    ];
    // Sequences of plain, heap-owning, nested static and float elements.
    for (element, first, second) in [
        ("i64", "1", "2"),
        ("str", "\"a\".upper()?", "\"b\".upper()?"),
        ("StaticList[i64, 2]", "inner(1)", "inner(2)"),
        ("f64", "1.5", "2.5"),
    ] {
        families.extend([
            (
                format!("list[{element}]"),
                format!("list[{element}]()?"),
                "xs.append(V)?",
                "xs.pop()",
                first,
                second,
            ),
            (
                format!("FixedList[{element}]"),
                format!("FixedList[{element}].with_capacity(2)?"),
                "xs.append(V).unwrap()",
                "xs.pop()",
                first,
                second,
            ),
            (
                format!("StaticList[{element}, 2]"),
                format!("StaticList[{element}, 2]()"),
                "xs.append(V).unwrap()",
                "xs.pop()",
                first,
                second,
            ),
        ]);
    }
    let rows = "rows = [one()?]?\n    n = 0";
    let pair = |other: &str| format!("rows = [one()?]?\n    more = [{other}()?]?\n    n = 0");
    let held = "hs = [Holder(one()?)]?\n    h = Holder(stale()?)\n    n = 0";
    // (places, comparison, answer)
    let cases: Vec<(String, &str, bool)> = vec![
        (rows.into(), "rows[n] == one()?", true),
        (rows.into(), "rows[-1] == one()?", true),
        (rows.into(), "rows[n + 0] == one()?", true),
        (rows.into(), "rows[0] == one()?", true),
        (rows.into(), "one()? == rows[n]", true),
        (rows.into(), "one()? == rows[-1]", true),
        (rows.into(), "rows[n] == &one()?", true),
        (rows.into(), "&rows[n] == one()?", true),
        (rows.into(), "rows[n] != one()?", false),
        (rows.into(), "one()? != rows[n]", false),
        (rows.into(), "rows[n] == stale()?", true),
        (rows.into(), "stale()? == rows[n]", true),
        (rows.into(), "rows[n] != stale()?", false),
        (rows.into(), "rows[n] == two()?", false),
        (rows.into(), "two()? == rows[n]", false),
        (rows.into(), "rows[-1] == two()?", false),
        (rows.into(), "rows[n] != two()?", true),
        (rows.into(), "two()? != rows[n]", true),
        (rows.into(), "rows == [stale()?]?", true),
        (rows.into(), "[two()?]? == rows", false),
        (rows.into(), "rows != [two()?]?", true),
        ("n = 0".into(), "one()? == stale()?", true),
        ("n = 0".into(), "one()? != stale()?", false),
        ("n = 0".into(), "one()? == two()?", false),
        ("n = 0".into(), "stale()? != two()?", true),
        ("x = one()?".into(), "x == stale()?", true),
        ("x = one()?".into(), "two()? == x", false),
        ("x = one()?".into(), "x != two()?", true),
        ("x = one()?".into(), "x == &stale()?", true),
        ("x = one()?".into(), "&two()? == x", false),
        ("x = one()?".into(), "&x != &two()?", true),
        ("n = 0".into(), "&one()? == &stale()?", true),
        (pair("stale"), "rows[n] == more[n]", true),
        (pair("stale"), "rows[n] != more[-1]", false),
        (pair("stale"), "rows == more", true),
        (pair("stale"), "rows != more", false),
        (pair("two"), "rows[n] == more[n]", false),
        (pair("two"), "more[n] != rows[n]", true),
        (pair("two"), "rows == more", false),
        (pair("two"), "rows != more", true),
        (held.into(), "hs[n] == h", true),
        (held.into(), "h == hs[n]", true),
        (held.into(), "hs[-1] != h", false),
        (held.into(), "hs[n] == Holder(one()?)", true),
        (held.into(), "Holder(stale()?) == hs[n]", true),
        (held.into(), "hs[n] == Holder(two()?)", false),
        (held.into(), "Holder(two()?) != hs[n]", true),
        (held.into(), "hs[n].xs == h.xs", true),
        (held.into(), "hs[n].xs == stale()?", true),
        (held.into(), "two()? == hs[n].xs", false),
        (held.into(), "h.xs != two()?", true),
        (held.into(), "hs == [Holder(stale()?)]?", true),
        (held.into(), "hs != [Holder(two()?)]?", true),
    ];
    for (ty, empty, add, remove, first, second) in families {
        let add = |value: &str| add.replace('V', value);
        let mut source = format!(
            r#"from std.alloc import FixedList, StaticList, StaticSet, StaticDict, StaticBytes

class Holder:
    xs: {ty}

def inner(value: i64) -> StaticList[i64, 2]:
    mut xs = StaticList[i64, 2]()
    xs.append(value).unwrap()
    xs

def one() -> Result[{ty}, AllocError]:
    mut xs = {empty}
    {one}
    Ok(xs)

def two() -> Result[{ty}, AllocError]:
    mut xs = {empty}
    {one}
    {two}
    Ok(xs)

def stale() -> Result[{ty}, AllocError]:
    mut xs = {empty}
    {one}
    {two}
    {remove}
    Ok(xs)
"#,
            one = add(first),
            two = add(second),
        );
        let mut main = String::new();
        let mut expected = String::new();
        for (i, (places, comparison, answer)) in cases.iter().enumerate() {
            source.push_str(&format!(
                r#"
def value{i}() -> Result[bool, AllocError]:
    {places}
    answer = {comparison}
    Ok(answer)

def condition{i}() -> Result[bool, AllocError]:
    {places}
    if {comparison}:
        return Ok(True)
    Ok(False)
"#
            ));
            main.push_str(&format!(
                "    print(\"{comparison}:\", value{i}()?, condition{i}()?)?\n"
            ));
            let answer = if *answer { "True" } else { "False" };
            expected.push_str(&format!("{comparison}: {answer} {answer}\n"));
        }
        source.push_str(&format!(
            "\ndef main() -> Result[(), AllocError | IoError]:\n{main}    Ok(())\n"
        ));
        assert_eq!(support::run_stdout(&source), expected, "{ty}");
    }
}

/// A NaN element equals nothing, itself included, in every sequence family
/// as in `list`: by name, element, temporary, field, membership and inside
/// a class or a list.
#[test]
fn nan_elements_compare_unequal_in_every_family() {
    for (ty, empty, add) in [
        ("list[f64]", "list[f64]()?", "xs.append(nan)?"),
        (
            "FixedList[f64]",
            "FixedList[f64].with_capacity(2)?",
            "xs.append(nan).unwrap()",
        ),
        (
            "StaticList[f64, 2]",
            "StaticList[f64, 2]()",
            "xs.append(nan).unwrap()",
        ),
    ] {
        let source = format!(
            r#"from std.alloc import FixedList, StaticList
from std.math import nan

class Holder:
    xs: {ty}

def nans() -> Result[{ty}, AllocError]:
    mut xs = {empty}
    {add}
    Ok(xs)

def main() -> Result[(), AllocError | IoError]:
    xs = nans()?
    rows = [nans()?]?
    n = 0
    h = Holder(nans()?)
    print(xs == xs, xs != xs, nans()? == nans()?, nans()? != xs, xs == nans()?)?
    print(rows[n] == xs, rows[n] != nans()?, nans()? == rows[-1], rows == rows, rows[n] == rows[n])?
    print(nan in xs, nan not in nans()?, h == h, h.xs == xs, Holder(nans()?) != h)?
    if rows[n] == nans()?:
        print("equal")?
    Ok(())
"#
        );
        assert_eq!(
            support::run_stdout(&source),
            "False True False True False\nFalse True False False False\nFalse True False False True\n",
            "{ty}"
        );
    }
}

/// A static dictionary's value that is itself a static collection is read
/// in place by `d[k]`, as a `dict` value is: compared, searched and indexed.
/// It is changed through `get_mut`, as a `dict` value is.
#[test]
fn static_dictionary_values_are_read_in_place() {
    let program = |body: &str| {
        format!(
            r#"from std.alloc import StaticDict, StaticList, StaticSet

def main() -> Result[(), AllocError | IoError]:
    mut items = StaticList[i64, 2]()
    items.append(7).unwrap()
    mut lists = StaticDict[i64, StaticList[i64, 2], 2]()
    lists.insert(1, items).unwrap()
    lists.insert(2, StaticList[i64, 2]()).unwrap()
    mut members = StaticSet[i64, 2]()
    members.add(7).unwrap()
    mut sets = StaticDict[i64, StaticSet[i64, 2], 2]()
    sets.insert(1, members).unwrap()
    mut inner = StaticDict[i64, i64, 2]()
    inner.insert(7, 8).unwrap()
    mut dicts = StaticDict[i64, StaticDict[i64, i64, 2], 2]()
    dicts.insert(1, inner).unwrap()
    n = 1
{body}
    Ok(())
"#
        )
    };
    let reads = [
        ("lists[1] == lists[n]", "True"),
        ("lists[1] == lists[n + 1]", "False"),
        ("lists[1] != lists[2]", "True"),
        ("lists[n][0]", "7"),
        ("lists[1][-1]", "7"),
        ("lists[&1][0]", "7"),
        ("7 in lists[n]", "True"),
        ("7 in lists[2]", "False"),
        ("8 not in lists[1]", "True"),
        ("lists[n].len()", "1"),
        ("sets[1] == sets[n]", "True"),
        ("sets[n] != sets[1]", "False"),
        ("7 in sets[1]", "True"),
        ("8 in sets[n]", "False"),
        ("7 not in sets[1]", "False"),
        ("sets[1].len()", "1"),
        ("dicts[1] == dicts[n]", "True"),
        ("dicts[1][7]", "8"),
        ("dicts[n][7] == 8", "True"),
        ("7 in dicts[n]", "True"),
        ("8 in dicts[1]", "False"),
    ];
    let body: String = reads
        .iter()
        .map(|(read, _)| format!("    print({read})?\n"))
        .collect();
    let expected: String = reads
        .iter()
        .map(|(_, answer)| format!("{answer}\n"))
        .collect();
    assert_eq!(support::run_stdout(&program(&body)), expected);

    let by_index = "dictionary values cannot be borrowed mutably by index";
    for (statement, message) in [
        ("lists[1].append(8).unwrap()", by_index),
        ("lists[1][0] = 8", by_index),
        ("sets[1].add(8).unwrap()", by_index),
        (
            "taken = lists[1]",
            "cannot move an element out of a static collection",
        ),
        (
            "kept = &lists[1]\n    lists.insert(3, StaticList[i64, 2]()).unwrap()\n    print(kept[0])?",
            "conflicting borrow",
        ),
    ] {
        let error = support::check_file_error(&program(&format!("    {statement}")));
        assert!(error.contains(message), "{statement}: {error}");
    }
}

/// `in`, `not in` and indexing accept a static collection returned by a
/// call, a generic call, a method call or a conditional expression, as for
/// `list`. A copyable left operand of `in` is read before the call, so a
/// call that changes it does not affect the test, and one returned by
/// reference keeps its origin.
#[test]
fn temporary_static_collections_support_in_and_indexing() {
    native(
        r#"from std.alloc import StaticList, StaticSet, StaticDict, StaticBytes

def make() -> StaticList[i64, 2]:
    mut xs = StaticList[i64, 2]()
    xs.append(1).unwrap()
    xs

def sb() -> StaticBytes[2]:
    mut b = StaticBytes[2]()
    b.push(97).unwrap()
    b

def ss() -> StaticSet[i64, 2]:
    mut s = StaticSet[i64, 2]()
    s.add(1).unwrap()
    s

def sd() -> StaticDict[i64, i64, 2]:
    mut s = StaticDict[i64, i64, 2]()
    s.insert(1, 2).unwrap()
    s

def words() -> Result[StaticList[str, 2], AllocError]:
    mut xs = StaticList[str, 2]()
    xs.append(f"a word long enough to need its own storage"?).unwrap()
    Ok(xs)

def grow(n: &mut i64) -> StaticList[i64, 2]:
    *n = 5
    mut xs = StaticList[i64, 2]()
    xs.append(5).unwrap()
    xs

def ident[T](x: T) -> T:
    x

def fresh[const N: i64](a: &mut StaticList[i64, N]) -> StaticList[i64, N]:
    a.clear()
    mut xs = StaticList[i64, N]()
    xs.append(N).unwrap()
    xs

def sized[const N: i64]() -> bool:
    mut b = StaticList[i64, N]()
    N in fresh(&mut b) and 0 not in fresh(&mut b) and fresh(&mut b)[0] == N

class Holder:
    n: i64

    def list(self: &Holder) -> StaticList[i64, 2]:
        make()

    def table(self: &Holder) -> StaticDict[i64, i64, 2]:
        sd()

def first(xs: &list[str]) -> &str:
    &xs[0]

def word_set() -> Result[StaticSet[str, 2], AllocError]:
    mut s = StaticSet[str, 2]()
    s.add(f"a word long enough to need its own storage"?).unwrap()
    Ok(s)

def main() -> Result[(), AllocError | IoError]:
    print(1 in make(), 2 not in make(), 1 in ss(), 2 in ss(), 1 in sd(), 2 not in sd(), 97 in sb())?
    print(make()[0], sd()[&1], sb()[0], make()[-1])?
    w = f"a word long enough to need its own storage"?
    print(w in words()?, "x" in words()?, words()?[0])?
    mut n = 1
    print(n in grow(&mut n), n)?
    flag = len(args()?) > 5
    h = Holder(0)
    print(sized[2](), 1 in ident(make()), 2 not in ident(ss()), 1 in h.list(), 1 in h.table())?
    print(1 in (make() if flag else make()), 2 not in (ss() if flag else ss()))?
    print(ident(make())[0], ident(sd())[&1], h.list()[0], h.table()[&1])?
    print((make() if flag else make())[0], (sd() if flag else sd())[&1])?
    ws = [f"a word long enough to need its own storage"?]?
    print(first(&ws) in word_set()?, first(&ws) not in StaticSet[str, 2]())?
    Ok(())
"#,
        "True True True False True True True\n1 2 97 1\n\
         True False a word long enough to need its own storage\nFalse 5\n\
         True True True True True\nTrue True\n1 2 1 2\n1 2\nTrue True",
    );
}

/// `FixedList` and `FixedBytes` pass as `&mut [T]` slices, and a `FixedList`
/// element is assigned by index.
#[test]
fn fixed_lists_and_bytes_pass_as_mutable_slices() {
    native(
        r#"from std.alloc import FixedList, StaticList, FixedBytes, StaticBytes

def bump(v: &mut [i64]) -> ():
    v[0] = 42

def fill(v: &mut [u8]) -> ():
    v[0] = 65

def main() -> Result[(), AllocError | IoError]:
    mut f = FixedList[i64].with_capacity(2)?
    f.append(1).unwrap()
    f.append(2).unwrap()
    mut s = StaticList[i64, 2]()
    s.append(1).unwrap()
    bump(&mut f)
    bump(&mut s)
    f[1] = 7
    mut fb = FixedBytes.with_capacity(2)?
    fb.push(1).unwrap()
    mut sb = StaticBytes[2]()
    sb.push(1).unwrap()
    fill(&mut fb)
    fill(&mut sb)
    print(f, s, fb, sb)?
    Ok(())
"#,
        "[42, 7] [42] b\"A\" b\"A\"",
    );
}

#[test]
fn fixed_collections_nest_in_options_results_enums_and_lists() {
    native(
        r#"from std.alloc import FixedList, FixedDict, FixedSet, StaticList

enum Slot:
    Empty
    Held(FixedList[i64])

def main() -> Result[(), AllocError | IoError]:
    mut held = FixedList[i64].with_capacity(2)?
    held.append(3).unwrap()
    maybe: Option[FixedList[i64]] = Some(held)
    match maybe:
        case Some(xs):
            print("some", xs, xs.capacity())?
        case Nothing:
            pass
    mut d = FixedDict[str, i64].with_capacity(1)?
    d.insert("z", 26).unwrap()
    r: Result[FixedDict[str, i64], AllocError] = Ok(d)
    match r:
        case Ok(found):
            print("ok", found, found.is_full())?
        case Err(_):
            pass
    mut inner = FixedList[i64].with_capacity(1)?
    inner.append(9).unwrap()
    slot = Slot.Held(inner)
    match slot:
        case Slot.Held(xs):
            print("held", xs)?
        case Slot.Empty:
            pass
    mut rows: list[StaticList[i64, 2]] = []?
    mut row = StaticList[i64, 2]()
    row.append(1).unwrap()
    rows.append(row)?
    mut sets: list[FixedSet[i64]] = []?
    mut one = FixedSet[i64].with_capacity(1)?
    one.add(5).unwrap()
    sets.append(one)?
    print(rows, sets)?
    Ok(())
"#,
        "some [3] 2\nok {\"z\": 26} True\nheld [9]\n[[1]] [{5}]",
    );
}

/// Generic code reads a static list's `N` as a constant; protocol bounds see
/// `len` and `capacity`; a view parameter accepts either list family.
#[test]
fn generic_code_sees_sizes_and_views() {
    native(
        r#"from std.alloc import FixedList, StaticList, FixedSet, StaticSet, FixedDict, StaticDict, ListLike, SetLike, DictLike

protocol Summer:
    def total(self, xs: &[i64]) -> i64:
        pass

class Plain:
    start: i64

    def total(self, xs: &[i64]) -> i64:
        mut sum = self.start
        unchecked:
            for x in xs:
                sum += *x
        sum

def run[S: Summer](s: &S, xs: &[i64]) -> i64:
    s.total(xs)

def room[T, const N: i64](xs: &StaticList[T, N]) -> i64:
    N

def free[L: ListLike[i64]](xs: &L) -> i64:
    unchecked:
        xs.capacity() - xs.len()

def members[S: SetLike[str]](s: &S) -> i64:
    s.len()

def entries[D: DictLike[str, i64]](d: &D) -> i64:
    d.len()

def main() -> Result[(), AllocError | IoError]:
    mut f = FixedList[i64].with_capacity(3)?
    f.append(1).unwrap()
    f.append(2).unwrap()
    mut s = StaticList[i64, 4]()
    s.append(5).unwrap()
    empty = StaticList[str, 0]()
    print(room(&s), room(&empty))?
    print(free(&f), free(&s))?
    p = Plain(10)
    print(run(&p, &f), run(&p, &s), p.total(&f[1:]))?
    mut fs = FixedSet[str].with_capacity(3)?
    fs.add("q").unwrap()
    mut ss = StaticSet[str, 3]()
    ss.add("q").unwrap()
    ss.add("r").unwrap()
    mut fd = FixedDict[str, i64].with_capacity(2)?
    fd.insert("a", 1).unwrap()
    sd = StaticDict[str, i64, 2]()
    print(members(&fs), members(&ss), entries(&fd), entries(&sd))?
    Ok(())
"#,
        "4 0\n1 3\n13 15 12\n1 2 1 0",
    );
}

/// The documented limits and failures of `alloc.budget` and `alloc.pool`
/// as seen by fixed collections built from them.
#[test]
fn providers_report_their_limits_to_fixed_collections() {
    native(
        r#"import std.alloc as alloc
from std.alloc import FixedList, FixedDict

def outcome[T](r: Result[T, AllocError]) -> str:
    match r:
        case Ok(_):
            "ok"
        case Err(AllocError.OutOfMemory):
            "out of memory"
        case Err(AllocError.CapacityOverflow):
            "capacity overflow"

# The budget handle is dropped on return; the list it built keeps it alive.
def from_dropped_budget(root: &alloc.Allocator) -> Result[FixedList[i64], AllocError]:
    temporary = alloc.budget(root, 100000)?
    temporary.fixed_list[i64](3)

def main() -> Result[(), AllocError | IoError]:
    root = alloc.system()
    print(outcome(alloc.pool(&root, 4611686018427387905, 4)), outcome(alloc.pool(&root, 1024, 9223372036854775807)))?
    # Construction fails with the parent's error.
    zero = alloc.budget(&root, 0)?
    small = alloc.budget(&root, 8192)?
    print(outcome(alloc.budget(&zero, 1000)), outcome(alloc.pool(&zero, 1024, 4)), outcome(alloc.pool(&small, 65536, 4)))?
    mut kept = from_dropped_budget(&root)?
    kept.append(1).unwrap()
    kept.append(2).unwrap()
    print(kept)?
    tight = alloc.pool(&root, 1024, 64)?
    print(outcome(tight.fixed_list[i64](1000)), outcome(tight.fixed_set[i64](1000)), outcome(tight.fixed_dict[i64, i64](1000)), outcome(tight.fixed_bytes(4096)))?
    # A budget over a pool: the budget refuses first, and the pool still serves.
    slots = alloc.pool(&root, 16384, 32)?
    per_request = alloc.budget(&slots, 4096)?
    mut xs = per_request.fixed_list[i64](4)?
    xs.append(1).unwrap()
    print(xs, outcome(per_request.fixed_list[i64](1000)), outcome(slots.fixed_list[i64](1000)))?
    Ok(())
"#,
        "capacity overflow capacity overflow\nout of memory out of memory out of memory\n\
         [1, 2]\nout of memory out of memory out of memory out of memory\n\
         [1] out of memory ok",
    );
}

/// Compile and run a complete program that must succeed, returning its
/// stdout. With `PLENTY_TEST_VALGRIND` set it runs under valgrind, where an
/// invalid read or write fails the test.
fn run_checked(dir: &std::path::Path, source: &str) -> String {
    let executable = support::compile_file(dir, source);
    let mut command = if std::env::var_os("PLENTY_TEST_VALGRIND").is_some() {
        let mut command = Command::new("valgrind");
        command
            .args(["--quiet", "--error-exitcode=99"])
            .env("DEBUGINFOD_URLS", "")
            .arg(&executable);
        command
    } else {
        Command::new(&executable)
    };
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{source}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// An element type whose row is narrower than a 16-byte value: how to
/// spell it, build the value numbered `n`, read a place of it, and what
/// that value prints as.
struct Narrow {
    ty: String,
    make: Box<dyn Fn(i64) -> String>,
    read: &'static str,
    show: fn(i64) -> String,
    /// Whether the type is a set member and dictionary key.
    keyed: bool,
}

impl Narrow {
    /// `template` with `TY`, the values `M1` to `M7` and each `READ(place)`
    /// spelled for this type.
    fn expand(&self, template: &str) -> String {
        let mut source = template.replace("TY", &self.ty);
        for n in (1..=7).rev() {
            source = source.replace(&format!("M{n}"), &(self.make)(n));
        }
        let mut out = String::new();
        let mut rest = source.as_str();
        while let Some(start) = rest.find("READ(") {
            let end = start + rest[start..].find(')').unwrap();
            out.push_str(&rest[..start]);
            out.push_str(&self.read.replace("{}", &rest[start + 5..end]));
            rest = &rest[end + 1..];
        }
        out + rest
    }
}

/// Every element type stored in a row of its own width: the integers,
/// floats and `bool`, an `Atomic` of each type it accepts, a `@newtype` of
/// a scalar and of an atomic, and an integer domain.
fn narrow_elements() -> Vec<Narrow> {
    let number = |n: i64| n.to_string();
    let truth = |n: i64| (if n % 2 == 1 { "True" } else { "False" }).to_string();
    let atomic = "{}.load(Ordering.Relaxed)";
    let mut elements = Vec::new();
    for ty in ["i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64"] {
        elements.push(Narrow {
            ty: ty.into(),
            make: Box::new(move |n| format!("{ty}({n})")),
            read: "{}",
            show: number,
            keyed: true,
        });
        elements.push(Narrow {
            ty: format!("Atomic[{ty}]"),
            make: Box::new(move |n| format!("Atomic[{ty}]({n})")),
            read: atomic,
            show: number,
            keyed: false,
        });
    }
    for ty in ["f32", "f64"] {
        elements.push(Narrow {
            ty: ty.into(),
            make: Box::new(move |n| format!("{ty}({n})")),
            read: "{}",
            show: |n| format!("{n}.0"),
            keyed: false,
        });
    }
    elements.push(Narrow {
        ty: "bool".into(),
        make: Box::new(truth),
        read: "{}",
        show: truth,
        keyed: true,
    });
    elements.push(Narrow {
        ty: "Atomic[bool]".into(),
        make: Box::new(move |n| format!("Atomic[bool]({})", truth(n))),
        read: atomic,
        show: truth,
        keyed: false,
    });
    elements.push(Narrow {
        ty: "Id".into(),
        make: Box::new(|n| format!("Id(u8({n}))")),
        read: "{}.value",
        show: number,
        keyed: false,
    });
    elements.push(Narrow {
        ty: "Cell".into(),
        make: Box::new(|n| format!("Cell(Atomic[u16]({n}))")),
        read: "{}.value.load(Ordering.Relaxed)",
        show: number,
        keyed: false,
    });
    elements.push(Narrow {
        ty: "NonZero[u8]".into(),
        make: Box::new(|n| format!("NonZero[u8].try_from(u8({n})).unwrap()")),
        read: "{}",
        show: number,
        keyed: true,
    });
    elements
}

const NARROW_PRELUDE: &str = r#"from std.alloc import FixedList, StaticList, StaticSet, StaticDict
from std.atomic import Atomic, Ordering

@newtype
class Id:
    value: u8

@newtype
class Cell:
    value: Atomic[u16]
"#;

/// A static collection stores each element in a row of the element's own
/// width, so filling it to capacity, replacing, removing and reordering
/// elements writes nothing outside its rows: the fields declared before
/// and after it keep their values, and every element reads back. The same
/// holds for assigning an element of a `list` and a `FixedList`, whose
/// neighbouring rows keep theirs.
#[test]
fn narrow_rows_leave_neighbouring_storage_alone() {
    let lists = r#"
class Holder:
    before: i64
    xs: StaticList[TY, 3]
    between: i64
    d: StaticDict[i64, TY, 3]
    after: i64

def show(h: &Holder) -> Result[(), IoError]:
    print(h.before, h.between, h.after, len(h.xs), len(h.d))?
    for x in &h.xs:
        print(READ(x))?
    for k, v in h.d.items():
        print(k, READ(v))?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    mut h = Holder(-1, StaticList[TY, 3](), -1, StaticDict[i64, TY, 3](), -1)
    h.xs.append(M1).unwrap()
    h.xs.append(M2).unwrap()
    h.xs.append(M3).unwrap()
    h.d.insert(1, M1).unwrap()
    h.d.insert(2, M2).unwrap()
    h.d.insert(3, M3).unwrap()
    show(&h)?
    h.xs[2] = M4
    h.xs[0] = M5
    h.d.insert(3, M4).unwrap()
    show(&h)?
    x = h.xs.pop().unwrap()
    y = h.xs.pop(0).unwrap()
    z = h.d.pop(&1).unwrap()
    print(READ(x), READ(y), READ(z))?
    h.xs.insert(0, M6).unwrap()
    h.xs.append(M7).unwrap()
    h.xs.swap(0, 2)
    h.xs.reverse()
    h.d.insert(4, M6).unwrap()
    show(&h)?
    h.xs.clear()
    h.d.clear()
    show(&h)?
    mut ys = [M1, M2, M3]?
    ys[1] = M4
    mut zs = FixedList[TY].with_capacity(3)?
    zs.append(M1).unwrap()
    zs.append(M2).unwrap()
    zs.append(M3).unwrap()
    zs[1] = M4
    print(READ(ys[0]), READ(ys[1]), READ(ys[2]), READ(zs[0]), READ(zs[1]), READ(zs[2]))?
    Ok(())
"#;
    let keyed = r#"
class Holder:
    before: i64
    s: StaticSet[TY, 2]
    between: i64
    k: StaticDict[TY, i64, 2]
    after: i64

def show(h: &Holder, one: &TY, two: &TY) -> Result[(), IoError]:
    print(h.before, h.between, h.after, len(h.s), len(h.k), one in h.s, two in h.s, h.k[one], h.k[two])

def main() -> Result[(), AllocError | IoError]:
    mut h = Holder(-1, StaticSet[TY, 2](), -1, StaticDict[TY, i64, 2](), -1)
    one = M1
    two = M2
    h.s.add(one).unwrap()
    h.s.add(two).unwrap()
    h.k.insert(one, 10).unwrap()
    h.k.insert(two, 20).unwrap()
    show(&h, &one, &two)?
    h.s.discard(&one)
    removed = h.k.pop(&one)
    print(h.before, h.between, h.after, len(h.s), len(h.k), one in h.s, two in h.s, removed, h.k[two])?
    h.s.add(one).unwrap()
    h.k.insert(one, 30).unwrap()
    show(&h, &one, &two)?
    Ok(())
"#;
    for element in narrow_elements() {
        let show = |ns: &[i64], separator: &str| {
            ns.iter()
                .map(|n| (element.show)(*n))
                .collect::<Vec<_>>()
                .join(separator)
        };
        let pairs = |entries: &[(i64, i64)]| {
            entries
                .iter()
                .map(|(key, n)| format!("{key} {}", (element.show)(*n)))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let dir = tempfile::tempdir().unwrap();
        let output = run_checked(
            dir.path(),
            &element.expand(&format!("{NARROW_PRELUDE}{lists}")),
        );
        let expected = [
            "-1 -1 -1 3 3".to_owned(),
            show(&[1, 2, 3], "\n"),
            pairs(&[(1, 1), (2, 2), (3, 3)]),
            "-1 -1 -1 3 3".to_owned(),
            show(&[5, 2, 4], "\n"),
            pairs(&[(1, 1), (2, 2), (3, 4)]),
            show(&[4, 5, 1], " "),
            "-1 -1 -1 3 3".to_owned(),
            show(&[6, 2, 7], "\n"),
            // Removing key 1 moved the last row, key 3, into its place.
            pairs(&[(3, 4), (2, 2), (4, 6)]),
            "-1 -1 -1 0 0".to_owned(),
            show(&[1, 4, 3, 1, 4, 3], " "),
        ]
        .join("\n");
        assert_eq!(output.trim_end(), expected, "{}", element.ty);
        if !element.keyed {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        let output = run_checked(
            dir.path(),
            &element.expand(&format!("{NARROW_PRELUDE}{keyed}")),
        );
        assert_eq!(
            output.trim_end(),
            "-1 -1 -1 2 2 True True 10 20\n\
             -1 -1 -1 1 1 False True Option[i64].Some(10) 20\n\
             -1 -1 -1 2 2 True True 30 20",
            "{}",
            element.ty
        );
    }
}

/// A foreign pointer is stored in an 8-byte row: filling a `StaticList` of
/// them to capacity and assigning an element leaves the fields around the
/// list alone, and assigning elements of a `list` stays inside its rows.
#[test]
fn foreign_pointer_rows_leave_neighbouring_storage_alone() {
    let dir = tempfile::tempdir().unwrap();
    support::write_file(
        &dir.path().join("raw.plentyi"),
        "pub opaque Pointer\npub extern def entry() -> Pointer = object \"entry\"(size=8, align=8):\n    0: u64 = 123\n",
    );
    let output = run_checked(
        dir.path(),
        r#"import raw
from std.alloc import StaticList

class Holder:
    before: i64
    xs: StaticList[raw.Pointer, 2]
    after: i64

def main() -> Result[(), AllocError | IoError]:
    mut h = Holder(-1, StaticList[raw.Pointer, 2](), -1)
    h.xs.append(raw.entry()).unwrap()
    h.xs.append(raw.entry()).unwrap()
    print(h.before, h.after, len(h.xs))?
    h.xs[1] = raw.entry()
    h.xs.insert(0, raw.entry()).is_err()
    print(h.before, h.after, len(h.xs))?
    p = h.xs.pop().unwrap()
    h.xs.append(p).unwrap()
    h.xs.swap(0, 1)
    print(h.before, h.after, len(h.xs))?
    mut ys: list[raw.Pointer] = []?
    ys.append(raw.entry())?
    ys.append(raw.entry())?
    ys.append(raw.entry())?
    ys[0] = raw.entry()
    ys[2] = raw.entry()
    print(len(ys))?
    Ok(())
"#,
    );
    assert_eq!(output.trim_end(), "-1 -1 2\n-1 -1 2\n-1 -1 2\n3");
}

/// A fixed-capacity collection is its own type: no user method or function
/// receives one where it declares a growable collection, whatever its name
/// and whether the parameter is exclusive, shared or owned. Only the set
/// methods of `std` read a fixed set as their other operand.
#[test]
fn user_code_cannot_receive_a_fixed_collection_as_a_growable_one() {
    // Each family: its type, a constructor, the growable type a parameter
    // declares, and how the diagnostic names the family.
    let families = [
        (
            "FixedList[i64]",
            "FixedList[i64].with_capacity(1)?",
            "list[i64]",
        ),
        (
            "FixedSet[i64]",
            "FixedSet[i64].with_capacity(1)?",
            "set[i64]",
        ),
        (
            "FixedDict[i64, i64]",
            "FixedDict[i64, i64].with_capacity(1)?",
            "dict[i64, i64]",
        ),
        ("FixedBytes", "FixedBytes.with_capacity(1)?", "Bytes"),
        ("StaticList[i64, 1]", "StaticList[i64, 1]()", "list[i64]"),
        ("StaticSet[i64, 1]", "StaticSet[i64, 1]()", "set[i64]"),
        (
            "StaticDict[i64, i64, 1]",
            "StaticDict[i64, i64, 1]()",
            "dict[i64, i64]",
        ),
        ("StaticBytes[1]", "StaticBytes[1]()", "Bytes"),
    ];
    // Every method the fixed families forward to their storage, and other
    // names `std` gives a collection.
    let names = [
        "union",
        "intersection",
        "difference",
        "symmetric_difference",
        "issubset",
        "issuperset",
        "isdisjoint",
        "intersection_update",
        "difference_update",
        "update",
        "keys",
        "values",
        "items",
        "keys_snapshot",
        "values_snapshot",
        "add",
        "append",
        "get",
        "len",
    ];
    let modes = [("&mut ", "&mut "), ("&", "&"), ("", "")];
    // One thread for each family: the cases are independent compilations.
    std::thread::scope(|scope| {
        for (family, construct, growable) in families {
            scope.spawn(move || reject_as_growable(family, construct, growable, &names, &modes));
        }
    });
    // The set methods of `std` do read a fixed set as their other operand,
    // in either direction.
    native(
        r#"from std.alloc import FixedSet

def main() -> Result[(), AllocError | IoError]:
    mut a = FixedSet[i64].with_capacity(2)?
    a.add(1).unwrap()
    mut b = FixedSet[i64].with_capacity(2)?
    b.add(2).unwrap()
    mut s: set[i64] = {1, 3}?
    print(a.union(&b)?, a.isdisjoint(&b), s.union(&a)?, s.issuperset(&a), a.issubset(&s))?
    r = &a
    print(s.intersection(r)?, r.union(&s)?)?
    s.difference_update(&a)
    a.intersection_update(&b)
    print(s, a.len())?
    Ok(())
"#,
        "{1, 2} True {1, 3} True True\n{1} {1, 3}\n{3} 0",
    );
}

/// Check that neither a method named each of `names` nor a function accepts
/// a `family` collection for a `growable` parameter in each of `modes`.
fn reject_as_growable(
    family: &str,
    construct: &str,
    growable: &str,
    names: &[&str],
    modes: &[(&str, &str)],
) {
    let printed = |ty: &str| ty.replace("Bytes", "std.bytes.Bytes");
    for &(parameter, argument) in modes {
        let expected = format!(
            "expected {parameter}{}, got {parameter}std.alloc.{family}",
            printed(growable)
        );
        let program = |declaration: &str, call: &str| {
            format!(
                "from std.alloc import FixedList, FixedSet, FixedDict, FixedBytes, StaticList, StaticSet, StaticDict, StaticBytes\n\
                 from std.bytes import Bytes\n\n{declaration}\n\
                 def main() -> Result[(), AllocError | IoError]:\n    mut a = {construct}\n    {call}\n    Ok(())\n"
            )
        };
        for &name in names {
            let method = program(
                &format!(
                    "class Helper:\n    n: i64\n    def {name}(self, s: {parameter}{growable}) -> ():\n        pass\n"
                ),
                &format!("Helper(1).{name}({argument}a)"),
            );
            let error = support::check_error(&method);
            assert!(error.contains(&expected), "{method}\n{error}");
            // A method of the same name on a growable collection of the
            // family's own kind: the name resolves to `std`'s method only
            // when the receiver is a `std` collection.
            let same_kind = program(
                &format!(
                    "class Helper:\n    inner: {growable}\n    def {name}(self: &mut Helper, s: {parameter}{growable}) -> ():\n        pass\n\n\
                     def use(h: &mut Helper, a: {parameter}{family}) -> ():\n    h.{name}(a)\n"
                ),
                "pass",
            );
            let error = support::check_error(&same_kind);
            assert!(error.contains(&expected), "{same_kind}\n{error}");
        }
        let function = program(
            &format!("def receive(s: {parameter}{growable}) -> ():\n    pass\n"),
            &format!("receive({argument}a)"),
        );
        let error = support::check_error(&function);
        assert!(error.contains(&expected), "{function}\n{error}");
    }
}

/// An operation evaluates each receiver and operand written in it once,
/// in every family: here each is a list element whose index expression
/// counts its evaluations. `R` in an operation stands for that element.
#[test]
fn operations_evaluate_each_written_operand_once() {
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        List,
        Bytes,
        Set,
        Dict,
    }
    // Each family, whether it is a `std.alloc` type, and how to build one
    // holding 1 (for a dictionary, 1 under the key 1).
    let families = [
        ("list[i64]", Kind::List, false, "xs = [1]?"),
        (
            "set[i64]",
            Kind::Set,
            false,
            "mut xs = set[i64]()?\n    xs.add(1)?",
        ),
        (
            "dict[i64, i64]",
            Kind::Dict,
            false,
            "mut xs = dict[i64, i64]()?\n    xs.insert(1, 1)?",
        ),
        (
            "FixedList[i64]",
            Kind::List,
            true,
            "mut xs = FixedList[i64].with_capacity(2)?\n    xs.append(1).unwrap()",
        ),
        (
            "FixedSet[i64]",
            Kind::Set,
            true,
            "mut xs = FixedSet[i64].with_capacity(2)?\n    xs.add(1).unwrap()",
        ),
        (
            "FixedDict[i64, i64]",
            Kind::Dict,
            true,
            "mut xs = FixedDict[i64, i64].with_capacity(2)?\n    xs.insert(1, 1).unwrap()",
        ),
        (
            "FixedBytes",
            Kind::Bytes,
            true,
            "mut xs = FixedBytes.with_capacity(2)?\n    xs.push(1).unwrap()",
        ),
        (
            "StaticList[i64, 2]",
            Kind::List,
            true,
            "mut xs = StaticList[i64, 2]()\n    xs.append(1).unwrap()",
        ),
        (
            "StaticSet[i64, 2]",
            Kind::Set,
            true,
            "mut xs = StaticSet[i64, 2]()\n    xs.add(1).unwrap()",
        ),
        (
            "StaticDict[i64, i64, 2]",
            Kind::Dict,
            true,
            "mut xs = StaticDict[i64, i64, 2]()\n    xs.insert(1, 1).unwrap()",
        ),
        (
            "StaticBytes[2]",
            Kind::Bytes,
            true,
            "mut xs = StaticBytes[2]()\n    xs.push(1).unwrap()",
        ),
    ];
    let every = [
        "print(R)?",
        "t$ = f\"{R}\"?\n    print(t$)?",
        "print(R.len())?",
        "print(len(R))?",
        "c$ = copy(R)?\n    print(c$)?",
        "print(R == R, R != R)?",
        "print(&R == &R)?",
        "print(1 in R, 1 not in R)?",
        "for x in &R:\n        print(x)?",
    ];
    let sequence = [
        "print(R[0])?",
        "print(R[-1])?",
        "R[0] = 5",
        "s$ = &R[0:1]\n    print(s$)?",
        "s$ = &mut R[0:1]\n    s$[0] = 3",
        "for x in &mut R:\n        *x = 2",
        "for i, x in enumerate(&R):\n        print(i, x)?",
        "print(R[0] == R[0])?",
    ];
    let list = ["r$ = &R[0]\n    print(r$)?", "r$ = &mut R[0]\n    *r$ = 4"];
    let bytes = [
        "print(R.to_text()?)?",
        "print(R.slice(0, 1)?)?",
        "print(R.find(1, 0, 1))?",
        "print(R.matches(0, b\"\\x01\"))?",
        "v$: &[u8] = &R\n    print(v$)?",
        "R.extend(b\"\\x02\").unwrap()",
    ];
    let dict = [
        "for k in R.keys():\n        print(k)?",
        "for v in R.values():\n        print(v)?",
        "for v in (&mut R).values():\n        *v = 3",
        "for k, v in R.items():\n        print(k, v)?",
        "for i, k in enumerate(R.keys()):\n        print(i, k)?",
        "print(R.keys() == R.keys())?",
        "print(R[1])?",
        "print(R[1] == R[1])?",
        "r$ = &R[1]\n    print(r$)?",
        "print(R.get(&1), R.get_ref(&1))?",
        "match R.get_mut(&1):\n        case Some(v):\n            *v = 4\n        case Nothing:\n            pass",
    ];
    let mut set: Vec<String> = Vec::new();
    for (receiver, operand) in [("R", "&o"), ("o", "&R"), ("R", "&R")] {
        for method in [
            "union",
            "intersection",
            "difference",
            "symmetric_difference",
        ] {
            set.push(format!("print({receiver}.{method}({operand})?)?"));
        }
        for method in ["issubset", "issuperset", "isdisjoint"] {
            set.push(format!("print({receiver}.{method}({operand}))?"));
        }
        // An in-place update cannot name one set as both operands.
        if receiver != "R" || operand != "&R" {
            for method in ["intersection_update", "difference_update"] {
                set.push(format!("{receiver}.{method}({operand})"));
            }
        }
    }
    for (family, kind, fixed, fill) in families {
        let mut operations: Vec<String> = every.iter().map(|op| op.to_string()).collect();
        if fixed {
            operations.push("print(R.is_empty())?".into());
        }
        let mut add = |ops: &[&str]| operations.extend(ops.iter().map(|op| op.to_string()));
        match kind {
            Kind::List => {
                add(&sequence);
                add(&list);
            }
            Kind::Bytes => {
                add(&sequence);
                add(&bytes);
            }
            Kind::Dict => {
                add(&dict);
                add(&["for k, v in (&mut R).items():\n        *v = 3"]);
                // Static dictionaries have no snapshots.
                if !family.starts_with("Static") {
                    add(&["print(R.keys_snapshot()?)?", "print(R.values_snapshot()?)?"]);
                }
            }
            // Static sets have no set algebra.
            Kind::Set if family.starts_with("Static") => {}
            Kind::Set => operations.extend(set.iter().cloned()),
        }
        let mut body = String::new();
        let mut expected = String::new();
        for (index, operation) in operations.iter().enumerate() {
            // `$` keeps the names an operation binds apart from the others'.
            let operation = operation.replace('$', &index.to_string());
            body += &format!(
                "    {}\n    print(\"count\", n)?\n    n = 0\n",
                operation.replace('R', "rows[at(&mut n)]")
            );
            expected += &format!("count {}\n", operation.matches('R').count());
        }
        let source = format!(
            "from std.bytes import BytesError\n\
             from std.alloc import FixedList, FixedSet, FixedDict, FixedBytes, StaticList, StaticSet, StaticDict, StaticBytes\n\n\
             def make() -> Result[{family}, AllocError]:\n    {fill}\n    Ok(xs)\n\n\
             def at(n: &mut i64) -> i64:\n    unchecked:\n        *n += 1\n    0\n\n\
             def main() -> Result[(), AllocError | IoError | BytesError]:\n    \
             mut rows = [make()?]?\n    mut o = set[i64]()?\n    o.add(1)?\n    mut n = 0\n{body}    Ok(())\n"
        );
        let output = support::run_stdout(&source);
        let counts: String = output
            .lines()
            .filter(|line| line.starts_with("count "))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(counts, expected, "{family}\n{source}\n{output}");
    }
}

/// Iterating the keys, values or items of a static dictionary evaluates
/// the receiver once and reads that one dictionary, whether the receiver
/// is an element chosen by an expression with an effect, a reference a
/// call returns, or a temporary, which is dropped once after the loop.
#[test]
fn static_dictionary_iteration_evaluates_its_receiver_once() {
    let source = format!(
        r#"from std.alloc import StaticDict
{TOKEN}
class Holder:
    d: StaticDict[i64, Token, 2]
    n: i64

def one(key: i64, id: i64) -> StaticDict[i64, Token, 2]:
    mut d = StaticDict[i64, Token, 2]()
    d.insert(key, Token(id)).unwrap()
    d

def step(n: &mut i64) -> i64:
    index = *n
    unchecked:
        *n += 1
    index

def exclusive(h: &mut Holder) -> &mut StaticDict[i64, Token, 2]:
    unchecked:
        h.n += 1
    &mut h.d

def shared(h: &Holder, n: &mut i64) -> &StaticDict[i64, Token, 2]:
    unchecked:
        *n += 1
    &h.d

def fresh(n: &mut i64) -> StaticDict[i64, Token, 2]:
    unchecked:
        *n += 1
    one(9, *n)

def main() -> Result[(), AllocError | IoError]:
    mut xs: list[StaticDict[i64, Token, 2]] = []?
    xs.append(one(1, 11))?
    xs.append(one(2, 22))?
    xs.append(one(3, 33))?
    xs.append(one(4, 44))?
    mut n = 0
    for k, v in xs[step(&mut n)].items():
        print("items", k, v.id)?
    for k in xs[step(&mut n)].keys():
        print("keys", k)?
    for v in xs[step(&mut n)].values():
        print("values", v.id)?
    for v in (&mut xs[step(&mut n)]).values():
        v.id = 45
    last = &xs[3][4]
    print(n, last.id)?
    mut h = Holder(one(5, 55), 0)
    for k, v in exclusive(&mut h).items():
        print("exclusive items", k, v.id)?
    for k in exclusive(&mut h).keys():
        print("exclusive keys", k)?
    for v in exclusive(&mut h).values():
        print("exclusive values", v.id)?
    n = 0
    for k, v in shared(&h, &mut n).items():
        print("shared items", k, v.id)?
    for k in shared(&h, &mut n).keys():
        print("shared keys", k)?
    for v in shared(&h, &mut n).values():
        print("shared values", v.id)?
    print(h.n, n)?
    n = 0
    for k, v in fresh(&mut n).items():
        print("fresh items", k, v.id)?
    print("after", n)?
    for k in fresh(&mut n).keys():
        print("fresh keys", k)?
    print("after", n)?
    for v in fresh(&mut n).values():
        print("fresh values", v.id)?
    print("after", n)?
    Ok(())
"#
    );
    let dir = tempfile::tempdir().unwrap();
    let output = run_checked(dir.path(), &source);
    let expected = "items 1 11\nkeys 2\nvalues 33\n4 45\n\
         exclusive items 5 55\nexclusive keys 5\nexclusive values 55\n\
         shared items 5 55\nshared keys 5\nshared values 55\n3 3\n\
         fresh items 9 1\ndrop 1\nafter 1\n\
         fresh keys 9\ndrop 2\nafter 2\n\
         fresh values 3\ndrop 3\nafter 3\n\
         drop 55\ndrop 11\ndrop 22\ndrop 33\ndrop 45\n";
    assert_eq!(output, expected);
}

/// `(&mut d).items()` lends the values of a static dictionary that is an
/// element of a list, at a constant or computed index, in a binding or a
/// field, as it does for a `dict` there. The element is evaluated once, and
/// `keys()` and `values()` read the same element.
#[test]
fn exclusive_items_of_an_indexed_static_dictionary_change_its_values() {
    for (family, new, unwrap) in [
        ("dict[i64, i64]", "dict[i64, i64]()?", "?"),
        (
            "StaticDict[i64, i64, 2]",
            "StaticDict[i64, i64, 2]()",
            ".unwrap()",
        ),
    ] {
        let source = format!(
            r#"from std.alloc import StaticDict

class Holder:
    ds: list[{family}]

def one(key: i64, value: i64) -> Result[{family}, AllocError]:
    mut d = {new}
    d.insert(key, value){unwrap}
    unchecked:
        d.insert(key + 1, value + 1){unwrap}
    Ok(d)

def step(n: &mut i64) -> i64:
    index = *n
    unchecked:
        *n += 1
    index

def main() -> Result[(), AllocError | IoError]:
    mut xs = [one(1, 10)?, one(3, 30)?, one(5, 50)?]?
    for k, v in (&mut xs[0]).items():
        *v = 9
    print(xs)?
    mut i = 1
    for k, v in (&mut xs[i]).items():
        unchecked:
            *v += *k
    print(xs)?
    mut n = 1
    for k, v in (&mut xs[step(&mut n)]).items():
        unchecked:
            *v += 100 * *k
    print(n, xs)?
    for v in (&mut xs[step(&mut n)]).values():
        *v = 7
    n = 2
    for k in xs[step(&mut n)].keys():
        print("key", k)?
    j = 2
    for k, v in xs[j].items():
        print("item", k, v, xs[0][1])?
    print(n, xs)?
    mut h = Holder([one(1, 10)?, one(3, 30)?]?)
    for k, v in (&mut h.ds[0]).items():
        *v = 8
    for k, v in (&mut h.ds[i]).items():
        unchecked:
            *v += *k
    n = 0
    for k, v in (&mut h.ds[step(&mut n)]).items():
        unchecked:
            *v += 1
    print(n, h.ds)?
    Ok(())
"#
        );
        assert_eq!(
            support::run_stdout(&source),
            "[{1: 9, 2: 9}, {3: 30, 4: 31}, {5: 50, 6: 51}]\n\
             [{1: 9, 2: 9}, {3: 33, 4: 35}, {5: 50, 6: 51}]\n\
             2 [{1: 9, 2: 9}, {3: 333, 4: 435}, {5: 50, 6: 51}]\n\
             key 5\nkey 6\nitem 5 7 9\nitem 6 7 9\n\
             3 [{1: 9, 2: 9}, {3: 333, 4: 435}, {5: 7, 6: 7}]\n\
             1 [{1: 9, 2: 9}, {3: 33, 4: 35}]\n",
            "{family}"
        );
    }
}

/// While `(&mut xs[i]).items()` of a static dictionary lends its values,
/// the list stays borrowed, as it does for a `dict` element.
/// The conflict names the list, never a binding the compiler made.
#[test]
fn exclusive_items_of_an_indexed_static_dictionary_keep_the_list_borrowed() {
    for index in ["0", "i"] {
        for (family, new) in [
            ("dict[i64, i64]", "dict[i64, i64]()?"),
            ("StaticDict[i64, i64, 2]", "StaticDict[i64, i64, 2]()"),
        ] {
            for (access, action) in [
                ("print(xs)?", "read or borrow"),
                ("print(xs[0])?", "read or borrow"),
                ("xs.append({new})?", "modify or exclusively borrow"),
                ("xs[0] = {new}", "modify or exclusively borrow"),
            ] {
                let access = access.replace("{new}", new);
                let source = format!(
                    "from std.alloc import StaticDict\n\n\
                     def main() -> Result[(), AllocError | IoError]:\n    \
                     mut xs = [{new}]?\n    i = 0\n    \
                     for k, v in (&mut xs[{index}]).items():\n        \
                     {access}\n        *v = 1\n    Ok(())\n"
                );
                let error = support::check_error(&source);
                let case = format!("{family} [{index}] {access}\n{error}");
                assert!(error.contains("conflicting borrow"), "{case}");
                assert!(error.contains(&format!("cannot {action} `xs")), "{case}");
                assert!(!error.contains('$'), "{case}");
                assert!(!error.contains("without `mut`"), "{case}");
                assert!(error.contains("exclusively borrowed"), "{case}");
            }
        }
    }
}

/// The dictionary families the element-view tests compare: the type, an
/// empty value, and the suffix that handles a failed insertion.
const ELEMENT_FAMILIES: [(&str, &str, &str); 2] = [
    ("dict[i64, i64]", "dict[i64, i64]()?", "?"),
    (
        "StaticDict[i64, i64, 2]",
        "StaticDict[i64, i64, 2]()",
        ".unwrap()",
    ),
];

/// A program over lists of `family` dictionaries: `declarations`, then a
/// `main` that runs `body` with `xs = [{1: 10}, {2: 20}]`, `h.ds = [{3:
/// 30}]`, `i = 0` and `j = 1`, and prints `xs`.
fn element_program(
    (family, new, handle): (&str, &str, &str),
    declarations: &str,
    body: &str,
) -> String {
    let body: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "from std.alloc import StaticDict\n\n\
         class H:\n    ds: list[{family}]\n\n\
         def one(key: i64, value: i64) -> Result[{family}, AllocError]:\n    \
         mut d = {new}\n    d.insert(key, value){handle}\n    Ok(d)\n\n\
         def pick(xs: &list[{family}], i: i64) -> &{family}:\n    &xs[i]\n\n\
         {declarations}\n\
         def main() -> Result[(), AllocError | IoError]:\n    \
         mut xs = [one(1, 10)?, one(2, 20)?]?\n    mut h = H([one(3, 30)?]?)\n    \
         i = 0\n    j = 1\n{body}    print(xs)?\n    Ok(())\n"
    )
    .replace("{family}", family)
}

/// A function may return an item of a static dictionary that is an element
/// of its reference parameter, exactly where it may for a `dict`: through a
/// shared or exclusive element at a constant or computed index, a field's
/// element, a call's result, and a holder filled in the loop. An item of a
/// local or temporary dictionary is rejected.
#[test]
fn a_function_returns_an_item_of_an_indexed_static_dictionary() {
    let declarations = "\
def shared(xs: &list[{family}], i: i64) -> Option[&i64]:
    for k, v in xs[i].items():
        return Some(v)
    Nothing

def shared_first(xs: &list[{family}]) -> Option[&i64]:
    for k, v in xs[0].items():
        return Some(k)
    Nothing

def called(xs: &list[{family}], i: i64) -> Option[&i64]:
    for k, v in pick(xs, i).items():
        return Some(v)
    Nothing

def exclusive(xs: &mut list[{family}], i: i64) -> Option[&mut i64]:
    for k, v in (&mut xs[i]).items():
        return Some(v)
    Nothing

def exclusive_first(xs: &mut list[{family}]) -> Option[&mut i64]:
    for v in (&mut xs[0]).values():
        return Some(v)
    Nothing

def field(h: &mut H, i: i64) -> Option[&mut i64]:
    for k, v in (&mut h.ds[i]).items():
        return Some(v)
    Nothing

def held(xs: &mut list[{family}], i: i64) -> Option[&mut i64]:
    mut r: Option[&mut i64] = Nothing
    for k, v in (&mut xs[i]).items():
        r = Some(v)
        break
    r

def payload(xs: &list[{family}], i: i64) -> Option[&i64]:
    mut r: Option[&list[{family}]] = Nothing
    r = Some(xs)
    match r:
        case Some(l):
            for k, v in l[i].items():
                return Some(v)
        case Nothing:
            pass
    Nothing

def put(r: Option[&mut i64], value: i64) -> ():
    match r:
        case Some(p):
            *p = value
        case Nothing:
            pass

def show(r: Option[&i64]) -> Result[(), IoError]:
    match r:
        case Some(p):
            print(*p)
        case Nothing:
            print(\"nothing\")
";
    let body = "\
show(shared(&xs, j))?
show(shared_first(&xs))?
show(called(&xs, j))?
show(payload(&xs, j))?
put(exclusive(&mut xs, j), 21)
put(exclusive_first(&mut xs), 11)
put(field(&mut h, i), 31)
print(h.ds)?
put(held(&mut xs, i), 12)
";
    for family in ELEMENT_FAMILIES {
        let source = element_program(family, declarations, body);
        assert_eq!(
            support::run_stdout(&source),
            "20\n1\n20\n20\n[{3: 31}]\n[{1: 12}, {2: 21}]\n",
            "{source}"
        );
    }

    let local = "ys = [one(1, 2).unwrap()].unwrap()";
    for (returns, setup, receiver, result) in [
        ("&i64", local, "ys[i]", "return Some(v)"),
        ("&i64", local, "ys[0]", "return Some(v)"),
        ("&i64", local, "pick(&ys, i)", "return Some(v)"),
        ("&i64", "pass", "one(1, 2).unwrap()", "return Some(v)"),
        ("&mut i64", local, "(&mut ys[i])", "return Some(v)"),
        ("&mut i64", local, "(&mut ys[0])", "return Some(v)"),
        ("&mut i64", local, "(&mut ys[i])", "r = Some(v)"),
    ] {
        for family in ELEMENT_FAMILIES {
            let declarations = format!(
                "def bad(xs: &mut list[{{family}}], i: i64) -> Option[{returns}]:\n    \
                 mut {setup}\n    mut r: Option[{returns}] = Nothing\n    \
                 for k, v in {receiver}.items():\n        {result}\n    r\n"
            )
            .replace("mut pass", "pass");
            let source = element_program(family, &declarations, "");
            let error = support::check_error(&source);
            assert!(
                error.contains(
                    "returned reference must originate from the first reference parameter, `xs`"
                ),
                "{source}\n{error}"
            );
        }
    }
}

/// An item of a dictionary reached through a reference parameter other
/// than the first, or through a holder that may hold a local list, is not
/// returned, for a static dictionary as for a `dict`.
#[test]
fn a_returned_item_of_an_indexed_static_dictionary_names_its_parameter() {
    let second = "; this one borrows `xs`: make `xs` the first reference parameter";
    for receiver in ["xs[i]", "xs[0]", "pick(xs, i)", "xs.ds[i]"] {
        let parameter = if receiver.contains(".ds") {
            "H"
        } else {
            "list[{family}]"
        };
        let declarations = format!(
            "def bad(a: &list[{{family}}], xs: &{parameter}, i: i64) -> Option[&i64]:\n    \
             for k, v in {receiver}.items():\n        return Some(v)\n    Nothing\n"
        );
        for family in ELEMENT_FAMILIES {
            let source = element_program(family, &declarations, "");
            let error = support::check_error(&source);
            let expected = format!(
                "returned reference must originate from the first reference parameter, `a`{second}"
            );
            assert!(error.contains(&expected), "{source}\n{error}");
        }
    }

    let method = "\
class W:
    ds: list[{family}]

    def first(self: &W, i: i64) -> Option[&i64]:
        for k, v in self.ds[i].items():
            return Some(v)
        Nothing

    def bad(self: &W, other: &W, i: i64) -> Option[&i64]:
        for k, v in other.ds[i].items():
            return Some(v)
        Nothing
";
    let holder = "\
def bad(xs: &list[{family}], i: i64) -> Option[&i64]:
    ys = [one(5, 50).unwrap()].unwrap()
    mut r: Option[&list[{family}]] = Nothing
    r = Some(xs)
    match r:
        case Some(l):
            for k, v in l[i].items():
                return Some(v)
        case Nothing:
            pass
    r = Some(&ys)
    Nothing
";
    for (declarations, expected) in [
        (
            method,
            "first reference parameter, `self`; this one borrows `other`",
        ),
        (holder, "first reference parameter, `xs`"),
    ] {
        for family in ELEMENT_FAMILIES {
            let source = element_program(family, declarations, "");
            let error = support::check_error(&source);
            let case = format!("{source}\n{error}");
            assert!(
                error.contains("returned reference must originate"),
                "{case}"
            );
            assert!(error.contains(expected), "{case}");
        }
    }
}

/// A generator yields an item of a static dictionary that is an element of
/// its shared reference parameter, as it does for a `dict`, and copies of
/// the items of an exclusive one. An item of the frame's own dictionary, or
/// one through a `&mut` or owned parameter, is rejected, and so is a loop
/// over the frame's own dictionary that yields at all.
#[test]
fn a_generator_yields_an_item_of_an_indexed_static_dictionary() {
    let generator = |parameter: &str, item: &str, setup: &str, receiver: &str, value: &str| {
        format!(
            "def gen(xs: {parameter}, i: i64) -> Generator[{item}]:\n    {setup}\n    \
             for k, v in {receiver}.items():\n        yield {value}\n"
        )
    };
    let list = "&list[{family}]";
    for (parameter, item, receiver, value, argument, shown, output) in [
        (list, "&i64", "xs[i]", "v", "&xs", "*v", "20\n"),
        (list, "&i64", "xs[0]", "k", "&xs", "*v", "1\n"),
        (list, "&i64", "pick(xs, i)", "v", "&xs", "*v", "20\n"),
        ("&H", "&i64", "xs.ds[0]", "v", "&h", "*v", "30\n"),
        (
            "&mut list[{family}]",
            "i64",
            "(&mut xs[i])",
            "*v",
            "&mut xs",
            "v",
            "20\n",
        ),
    ] {
        let declarations = generator(parameter, item, "pass", receiver, value);
        let body = format!("for v in gen({argument}, j):\n    print({shown})?\n");
        for family in ELEMENT_FAMILIES {
            let source = element_program(family, &declarations, &body);
            assert_eq!(
                support::run_stdout(&source),
                format!("{output}[{{1: 10}}, {{2: 20}}]\n"),
                "{source}"
            );
        }
    }

    let local = "ys = [one(5, 50).unwrap()].unwrap()";
    let unsound = "a yielded reference must borrow through the generator's shared reference";
    let live = "cannot remain live across yield";
    for (parameter, item, setup, receiver, value, expected) in [
        ("&H", "&i64", local, "ys[0]", "v", unsound),
        ("&H", "&i64", local, "pick(&ys, i)", "v", unsound),
        ("&H", "&i64", "pass", "one(5, 50).unwrap()", "v", unsound),
        ("&mut list[{family}]", "&i64", "pass", "xs[i]", "v", unsound),
        ("list[{family}]", "&i64", "pass", "xs[i]", "v", unsound),
        ("&H", "i64", local, "ys[0]", "*v", live),
        ("&H", "i64", local, "pick(&ys, i)", "*v", live),
        ("&H", "i64", "pass", "one(5, 50).unwrap()", "*v", live),
    ] {
        let declarations = generator(parameter, item, setup, receiver, value);
        for family in ELEMENT_FAMILIES {
            let source = element_program(family, &declarations, "");
            let error = support::check_error(&source);
            let case = format!("{source}\n{error}");
            assert!(error.contains(expected), "{case}");
            assert!(!error.contains('$'), "{case}");
        }
    }
}

/// The loop that yields may stand in an `if`, a loop or a `match` arm, or
/// inside another such loop: it is accepted over the generator's shared
/// parameter and rejected over the frame's own list, for a static
/// dictionary as for a `dict`.
#[test]
fn a_generator_yields_static_dictionary_items_from_nested_blocks() {
    let shapes = [
        (
            "if i == 1:\n        for k, v in {list}[1].items():\n            yield v\n",
            "20\n",
        ),
        (
            "for n in range(2):\n        for k, v in {list}[i].items():\n            yield v\n",
            "20\n20\n",
        ),
        (
            "match {option}:\n        case Some(l):\n            for k, v in l[i].items():\n                \
             yield v\n        case Nothing:\n            pass\n",
            "20\n",
        ),
        (
            "for a, b in {list}[0].items():\n        for k, v in {list}[i].items():\n            \
             yield b\n            yield v\n",
            "10\n20\n",
        ),
        (
            "for a, b in xs[0].items():\n        for k, v in {list}[i].items():\n            \
             yield *v\n",
            "20\n",
        ),
        (
            "for a, b in {list}[0].items():\n        for k, v in xs[i].items():\n            \
             yield *v\n",
            "20\n",
        ),
    ];
    for (shape, output) in shapes {
        for family in ELEMENT_FAMILIES {
            let item = if shape.contains("yield *v") {
                "i64"
            } else {
                "&i64"
            };
            let shown = if item == "i64" { "v" } else { "*v" };
            let declare = |setup: &str, list: &str, option: &str| {
                format!(
                    "def gen(xs: &list[{{family}}], o: Option[&list[{{family}}]], i: i64) \
                     -> Generator[{item}]:\n    {setup}\n    {}",
                    shape.replace("{list}", list).replace("{option}", option)
                )
            };
            let body = format!("for v in gen(&xs, Some(&xs), j):\n    print({shown})?\n");
            let source = element_program(family, &declare("pass", "xs", "o"), &body);
            assert_eq!(
                support::run_stdout(&source),
                format!("{output}[{{1: 10}}, {{2: 20}}]\n"),
                "{source}"
            );

            let local = "ys = [one(5, 50).unwrap(), one(6, 60).unwrap()].unwrap()\n    \
                         mut p: Option[&list[{family}]] = Nothing\n    p = Some(&ys)";
            let source = element_program(family, &declare(local, "ys", "p"), &body);
            let error = support::check_error(&source);
            let case = format!("{source}\n{error}");
            assert!(
                error.contains("a yielded reference must borrow through the generator's")
                    || error.contains("cannot remain live across yield"),
                "{case}"
            );
            assert!(!error.contains('$'), "{case}");
        }
    }
}

/// An item of an indexed static dictionary kept past its loop keeps the
/// list borrowed as a `dict` item does: the element at a constant index,
/// the whole list at a computed one.
#[test]
fn a_kept_item_of_an_indexed_static_dictionary_keeps_the_list_borrowed() {
    let cases = [
        ("0", "xs[0] = one(7, 70)?", false),
        ("0", "xs.clear()", false),
        ("0", "xs[1] = one(7, 70)?", true),
        ("0", "pass", true),
        ("i", "xs[0] = one(7, 70)?", false),
        ("i", "xs.clear()", false),
        ("i", "xs[1] = one(7, 70)?", false),
        ("i", "pass", true),
    ];
    for (index, access, accepted) in cases {
        for leave in ["", "    break\n"] {
            for family in ELEMENT_FAMILIES {
                let body = format!(
                    "mut r: Option[&mut i64] = Nothing\n\
                     for k, v in (&mut xs[{index}]).items():\n    r = Some(v)\n{leave}\
                     {access}\n\
                     match r:\n    case Some(p):\n        *p = 5\n    case Nothing:\n        pass\n"
                );
                let source = element_program(family, "", &body);
                if accepted {
                    let second = if access == "pass" {
                        "{2: 20}"
                    } else {
                        "{7: 70}"
                    };
                    assert_eq!(
                        support::run_stdout(&source),
                        format!("[{{1: 5}}, {second}]\n"),
                        "{source}"
                    );
                } else {
                    let error = support::check_error(&source);
                    let case = format!("{source}\n{error}");
                    assert!(error.contains("conflicting borrow"), "{case}");
                    assert!(
                        error.contains("cannot modify or exclusively borrow `xs"),
                        "{case}"
                    );
                    assert!(error.contains("exclusively borrowed"), "{case}");
                    assert!(!error.contains('$'), "{case}");
                }
            }
        }
    }
}

/// While the items of an indexed static dictionary are lent, a second
/// borrow of the list is accepted or rejected as it is for a `dict`:
/// elements at different constant indices are separate, a computed index
/// covers the list, and the list cannot be moved or lent whole.
#[test]
fn item_loops_over_indexed_static_dictionaries_nest_like_dict_loops() {
    let nested = |outer: &str, inner: &str, inner_use: &str, outer_use: &str| {
        format!(
            "for k, v in {outer}.items():\n    for a, b in {inner}.items():\n        \
             {inner_use}\n    {outer_use}\n"
        )
    };
    let within = |index: &str, access: &str| {
        format!("for k, v in (&mut xs[{index}]).items():\n    {access}\n    *v = 2\n")
    };
    let write = ("*b = 1", "*v = 2");
    let cases = [
        (
            nested("(&mut xs[0])", "(&mut xs[1])", write.0, write.1),
            Ok("[{1: 2}, {2: 1}]\n"),
        ),
        (
            nested("(&mut xs[i])", "(&mut h.ds[i])", write.0, write.1),
            Ok("[{1: 2}, {2: 20}]\n"),
        ),
        (
            nested("xs[i]", "xs[j]", "print(a, b)?", "print(k, v)?"),
            Ok("2 20\n1 10\n[{1: 10}, {2: 20}]\n"),
        ),
        (
            within("0", "print(xs[1])?"),
            Ok("{2: 20}\n[{1: 2}, {2: 20}]\n"),
        ),
        (
            nested("(&mut xs[i])", "(&mut xs[j])", write.0, write.1),
            Err("conflicting borrow"),
        ),
        (
            nested("(&mut xs[0])", "(&mut xs[0])", write.0, write.1),
            Err("conflicting borrow"),
        ),
        (
            nested("xs[i]", "(&mut xs[i])", write.0, "print(k, v)?"),
            Err("conflicting borrow"),
        ),
        (
            nested("(&mut xs[i])", "xs[i]", "print(a, b)?", write.1),
            Err("conflicting borrow"),
        ),
        (
            "for a in xs[i].keys():\n    for k, v in (&mut xs[i]).items():\n        *v = 1\n    \
             print(a)?\n"
                .to_string(),
            Err("conflicting borrow"),
        ),
        (within("0", "xs[0].clear()"), Err("conflicting borrow")),
        (within("i", "xs[0].clear()"), Err("conflicting borrow")),
        (within("i", "print(xs[1])?"), Err("conflicting borrow")),
        (within("0", "w = &mut xs"), Err("conflicting borrow")),
        (within("i", "w = &mut xs"), Err("conflicting borrow")),
        (within("0", "ys = xs"), Err("moved")),
        (within("i", "ys = xs"), Err("moved")),
    ];
    for (body, expected) in cases {
        for family in ELEMENT_FAMILIES {
            let source = element_program(family, "", &body);
            match expected {
                Ok(output) => assert_eq!(support::run_stdout(&source), output, "{source}"),
                Err(message) => {
                    let error = support::check_error(&source);
                    let case = format!("{source}\n{error}");
                    assert!(error.contains(message), "{case}");
                    assert!(error.contains("`xs"), "{case}");
                    assert!(!error.contains('$'), "{case}");
                    // The note about views of one slice belongs to slices.
                    assert!(!error.contains("disjoint"), "{case}");
                }
            }
        }
    }
}

/// Rendering a byte buffer allocates only the text: a `StaticBytes`, alone
/// or as a field, takes exactly the allocations a `Bytes` and a
/// `FixedBytes` of the same content take, and when any of them fails the
/// operation returns the error and leaves the buffer as it was.
#[cfg(feature = "runtime-checks")]
#[test]
fn rendering_a_byte_buffer_allocates_only_its_text() {
    let families = [
        ("Bytes", "raw.with_capacity(48)?", "?"),
        ("FixedBytes", "FixedBytes.with_capacity(48)?", ".unwrap()"),
        ("StaticBytes[48]", "StaticBytes[48]()", ".unwrap()"),
    ];
    for (value, operation) in [
        ("b", "str.repr(&b)"),
        ("b", "print(&b)"),
        ("h.b", "str.repr(&h)"),
        ("h.b", "print(&h)"),
    ] {
        let mut profiles = Vec::new();
        for (family, construct, push) in families {
            // The outcome under each allocation budget, until one succeeds.
            let mut profile = Vec::new();
            for budget in 0..=16 {
                let output = support::run(&format!(
                    r#"from std.alloc import FixedBytes, StaticBytes
import std.bytes as raw
from std.bytes import Bytes

class Holder:
    b: {family}

def build() -> Result[{family}, AllocError]:
    mut b = {construct}
    for i in range(48):
        b.push(u8(i)){push}
    Ok(b)

def main() -> Result[(), AllocError | IoError]:
    b = build()?
    h = Holder(build()?)
    print("__test_fail_allocations_after_{budget}__")?
    result = {operation}
    print("__test_restore_allocations__")?
    match result:
        case Ok(_):
            print("success")?
        case Err(_):
            print("failed")?
    print(len(&{value}))?
    Ok(())
"#
                ));
                assert!(
                    output.status.success(),
                    "{family} {operation} budget {budget}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let stdout = String::from_utf8_lossy(&output.stdout);
                let lines: Vec<&str> = stdout
                    .lines()
                    .filter(|line| !line.starts_with("__test_") && !line.starts_with("b\""))
                    .filter(|line| !line.starts_with("Holder("))
                    .collect();
                assert_eq!(
                    lines.len(),
                    2,
                    "{family} {operation} budget {budget}: {stdout}"
                );
                assert_eq!(lines[1], "48", "{family} {operation} budget {budget}");
                profile.push(lines[0].to_owned());
                if lines[0] == "success" {
                    break;
                }
            }
            assert_eq!(
                profile.last().map(String::as_str),
                Some("success"),
                "{family} {operation}"
            );
            profiles.push((family, profile));
        }
        for (family, profile) in &profiles[1..] {
            assert_eq!(profile, &profiles[0].1, "{family} {operation}");
        }
    }
}

/// A large static dictionary or set prints each entry once, in insertion
/// order, with every key beside its own value, as the builtin one prints.
/// This checks the text only; it does not guard against quadratic rendering.
#[test]
fn a_large_static_dictionary_prints_like_a_dict() {
    let output = support::run_stdout(
        r#"from std.alloc import StaticDict, StaticSet

class Holder:
    d: StaticDict[i64, i64, 2000]

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut d = dict[i64, i64]()?
    mut s = set[i64]()?
    mut h = Holder(StaticDict[i64, i64, 2000]())
    mut t = StaticSet[i64, 2000]()
    for i in range(2000):
        d.insert(i * 7, i)?
        s.add(i * 7)?
        h.d.insert(i * 7, i).unwrap()
        t.add(i * 7).unwrap()
    for i in range(0, 2000, 3):
        d.insert(i * 7, -i)?
        h.d.insert(i * 7, -i).unwrap()
    print(d)?
    print(h.d)?
    print(s)?
    print(t)?
    Ok(())
"#,
    );
    let lines: Vec<&str> = output.lines().collect();
    let entries: Vec<String> = (0..2000)
        .map(|i| format!("{}: {}", i * 7, if i % 3 == 0 { -i } else { i }))
        .collect();
    assert_eq!(lines[0], format!("{{{}}}", entries.join(", ")));
    assert_eq!(lines[1], lines[0]);
    assert_eq!(lines[3], lines[2]);
    assert_eq!(lines.len(), 4);
}
