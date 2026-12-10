//! `std.alloc` growth protocols: `ListLike`, `SetLike` and `DictLike` let one
//! generic function grow an ordinary, fixed or static collection, each with
//! its own `Error`.
mod support;
use support::assert_visible_stdout as native;

fn check_error(source: &str, expected: &str) {
    let error = support::check_file_error(source);
    assert!(error.contains(expected), "expected {expected}: {error}");
}

#[test]
fn one_list_function_serves_all_three_lists() {
    native(
        r#"from std.alloc import CapacityError, FixedList, ListLike, StaticList

def fill[T, L: ListLike[T]](out: &mut L, a: T, b: T) -> Result[i64, L.Error]:
    out.append(a)?
    out.append(b)?
    Ok(out.len())

def room[T, L: ListLike[T]](out: &L) -> i64:
    unchecked:
        out.capacity() - out.len()

def main() -> Result[(), AllocError | IoError]:
    mut xs: list[i64] = []?
    # The error type for an ordinary list is exactly AllocError.
    plain: Result[i64, AllocError] = fill(&mut xs, 1, 2)
    print(plain?)?
    mut fixed = FixedList[i64].with_capacity(3)?
    first: Result[i64, CapacityError[i64]] = fill(&mut fixed, 1, 2)
    print(first.is_ok(), room(&fixed))?
    match fill(&mut fixed, 3, 4):
        case Ok(_):
            print("unexpected")?
        case Err(CapacityError.Full(back)):
            print("back", back)?
    mut inline = StaticList[str, 1]()
    match fill(&mut inline, "a", "b"):
        case Ok(_):
            print("unexpected")?
        case Err(CapacityError.Full(back)):
            print("back", back)?
    print(xs, fixed, inline, room(&inline))?
    Ok(())
"#,
        "2\nTrue 1\nback 4\nback b\n[1, 2] [1, 2, 3] [\"a\"] 0",
    );
}

#[test]
fn list_error_has_no_capacity_variant() {
    // Exhaustive over the AllocError variants only: a capacity variant in the
    // projected error would make this match non-exhaustive or ill-typed.
    native(
        r#"from std.alloc import ListLike, SetLike, DictLike

enum FillError[E]:
    Negative(i64)
    Store(E)

def load[L: ListLike[i64]](out: &mut L, values: &[i64]) -> Result[i64, FillError[L.Error]]:
    for v in values:
        if *v < 0:
            return Err(FillError[L.Error].Negative(*v))
        match out.append(*v):
            case Ok(_):
                pass
            case Err(e):
                return Err(FillError[L.Error].Store(e))
    Ok(out.len())

def mark[S: SetLike[i64]](out: &mut S, v: i64) -> Result[bool, S.Error]:
    out.add(v)?
    out.insert(v)

def put[D: DictLike[i64, i64]](out: &mut D, k: i64) -> Result[i64, D.Error]:
    out.insert(k, k)?
    Ok(out.len())

def describe(error: AllocError) -> str:
    match error:
        case AllocError.OutOfMemory:
            "out of memory"
        case AllocError.CapacityOverflow:
            "capacity overflow"

def main() -> Result[(), AllocError | IoError]:
    mut xs: list[i64] = []?
    match load(&mut xs, &[1, 2, -3]?):
        case Ok(n):
            print(n)?
        case Err(FillError.Negative(v)):
            print("negative", v, xs)?
        case Err(FillError.Store(e)):
            print(describe(e))?
    mut s: set[i64] = set[i64].new()?
    match mark(&mut s, 5):
        case Ok(fresh):
            print(fresh)?
        case Err(e):
            print(describe(e))?
    mut d: dict[i64, i64] = {}?
    match put(&mut d, 7):
        case Ok(n):
            print(n)?
        case Err(e):
            print(describe(e))?
    Ok(())
"#,
        "negative -3 [1, 2]\nFalse\n1",
    );
}

#[test]
fn sets_and_dictionaries_of_every_kind() {
    native(
        r#"from std.alloc import CapacityError, DictLike, FixedDict, FixedSet, SetLike, StaticDict, StaticSet

def count_new[S: SetLike[str]](seen: &mut S, words: list[str]) -> Result[i64, S.Error]:
    mut fresh = 0
    for word in words:
        if seen.insert(word)?:
            unchecked:
                fresh += 1
    Ok(fresh)

def tally[D: DictLike[str, i64]](counts: &mut D, words: list[str]) -> Result[i64, D.Error]:
    for word in words:
        n = match counts.pop(&word):
            case Some(n):
                n
            case Nothing:
                0
        unchecked:
            counts.insert(word, n + 1)?
    Ok(counts.len())

def words() -> Result[list[str], AllocError]:
    ["to", "be", "or", "to"]

def main() -> Result[(), AllocError | IoError]:
    mut s: set[str] = set[str].new()?
    plain: Result[i64, AllocError] = count_new(&mut s, words()?)
    print(plain?)?
    mut fs = FixedSet[str].with_capacity(2)?
    match count_new(&mut fs, words()?):
        case Ok(_):
            print("unexpected")?
        case Err(CapacityError.Full(word)):
            print("set back", word, len(fs))?
    mut ss = StaticSet[str, 3]()
    print(count_new(&mut ss, words()?).unwrap_or(-1))?
    mut d: dict[str, i64] = {}?
    print(tally(&mut d, words()?)?, d)?
    mut fd = FixedDict[str, i64].with_capacity(2)?
    match tally(&mut fd, words()?):
        case Ok(_):
            print("unexpected")?
        case Err(CapacityError.Full((word, n))):
            print("dict back", word, n, fd)?
    mut sd = StaticDict[str, i64, 4]()
    full: Result[i64, CapacityError[(str, i64)]] = tally(&mut sd, words()?)
    print(full.unwrap_or(-1), sd)?
    Ok(())
"#,
        "3\nset back or 2\n3\n3 {\"be\": 1, \"or\": 1, \"to\": 2}\ndict back or 1 {\"to\": 1, \"be\": 1}\n3 {\"or\": 1, \"be\": 1, \"to\": 2}",
    );
}

#[test]
fn rejected_affine_values_return_through_the_generic_path() {
    native(
        r#"from std.alloc import CapacityError, DictLike, FixedList, ListLike, SetLike, StaticDict, StaticList

class Token:
    id: i64

    def __del__(self) -> ():
        match print("drop", self.id):
            case _:
                pass

def push[L: ListLike[Token]](out: &mut L, token: Token) -> Result[(), L.Error]:
    out.append(token)

def put[D: DictLike[i64, Token]](out: &mut D, key: i64, token: Token) -> Result[(), D.Error]:
    out.insert(key, token)

def main() -> Result[(), AllocError | IoError]:
    mut fixed = FixedList[Token].with_capacity(1)?
    push(&mut fixed, Token(1)).unwrap()
    match push(&mut fixed, Token(2)):
        case Ok(_):
            pass
        case Err(CapacityError.Full(t)):
            print("fixed back", t.id)?
    mut inline = StaticList[Token, 1]()
    push(&mut inline, Token(3)).unwrap()
    match push(&mut inline, Token(4)):
        case Ok(_):
            pass
        case Err(CapacityError.Full(t)):
            print("static back", t.id)?
    mut d = StaticDict[i64, Token, 1]()
    put(&mut d, 1, Token(5)).unwrap()
    match put(&mut d, 2, Token(6)):
        case Ok(_):
            pass
        case Err(CapacityError.Full((k, t))):
            print("dict back", k, t.id)?
    print("end")?
    Ok(())
"#,
        "fixed back 2\ndrop 2\nstatic back 4\ndrop 4\ndict back 2 6\ndrop 6\nend\ndrop 5\ndrop 3\ndrop 1",
    );
}

#[test]
fn a_user_collection_satisfies_the_list_protocol() {
    native(
        r#"from std.alloc import ListLike

enum RingError:
    Closed

class Ring:
    items: list[i64]
    open: bool

    def append(self: &mut Ring, value: i64) -> Result[(), RingError]:
        if not self.open:
            return Err(RingError.Closed)
        if len(self.items) == 2:
            _ = self.items.pop(0)
        match self.items.append(value):
            case _:
                Ok(())

    def len(self) -> i64:
        len(self.items)

    def capacity(self) -> i64:
        2

def fill[L: ListLike[i64]](out: &mut L, n: i64) -> Result[i64, L.Error]:
    for i in range(n):
        out.append(i)?
    Ok(out.len())

def main() -> Result[(), AllocError | IoError]:
    mut ring = Ring([]?, True)
    result: Result[i64, RingError] = fill(&mut ring, 5)
    print(result.is_ok(), ring.items)?
    ring.open = False
    match fill(&mut ring, 1):
        case Ok(_):
            print("unexpected")?
        case Err(RingError.Closed):
            print("closed")?
    Ok(())
"#,
        "True [3, 4]\nclosed",
    );
}

#[test]
fn types_without_the_methods_are_rejected() {
    check_error(
        r#"from std.alloc import ListLike

class Counter:
    n: i64

    def len(self) -> i64:
        self.n

def fill[L: ListLike[i64]](out: &mut L) -> Result[(), L.Error]:
    out.append(1)

def main() -> ():
    mut c = Counter(0)
    drop(fill(&mut c))
"#,
        "missing method `append`",
    );
    // A set has no `capacity`, so it is not a list.
    check_error(
        r#"from std.alloc import ListLike

def fill[L: ListLike[i64]](out: &mut L) -> Result[(), L.Error]:
    out.append(1)

def main() -> Result[(), AllocError]:
    mut s: set[i64] = set[i64].new()?
    drop(fill(&mut s))
    Ok(())
"#,
        "missing method `append`",
    );
    // A list has no `add`, so it is not a set.
    check_error(
        r#"from std.alloc import SetLike

def mark[S: SetLike[i64]](out: &mut S) -> Result[(), S.Error]:
    out.add(1)

def main() -> Result[(), AllocError]:
    mut xs: list[i64] = []?
    drop(mark(&mut xs))
    Ok(())
"#,
        "missing method `add`",
    );
    // An error type that does not fit `Result[(), Error]`.
    check_error(
        r#"from std.alloc import ListLike

class Sink:
    items: list[i64]

    def append(self: &mut Sink, value: i64) -> ():
        pass

    def len(self) -> i64:
        0

    def capacity(self) -> i64:
        0

def fill[L: ListLike[i64]](out: &mut L) -> Result[(), L.Error]:
    out.append(1)

def main() -> Result[(), AllocError]:
    mut s = Sink([]?)
    drop(fill(&mut s))
    Ok(())
"#,
        "ListLike.append",
    );
}
