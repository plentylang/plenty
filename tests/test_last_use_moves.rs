//! A copyable owned local read for the last time is moved rather than copied
//! (issue #388): a `match` on an owned parameter and a payload binding read
//! once no longer count a new owner and release the old one. A borrowed local
//! moves only where none of its loans is live afterwards (issue #755).
mod support;
use support::assert_visible_stdout as native;

fn plenty(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(support::plenty_bin())
        .current_dir(dir)
        .env("PLENTY_CACHE", "off")
        .args(args)
        .output()
        .unwrap()
}

fn stdout(output: std::process::Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The dump section of the function named `name` in `file`.
fn section(dir: &std::path::Path, file: &str, name: &str) -> String {
    let text = std::fs::read_to_string(dir.join("out").join(file)).unwrap();
    let start = text
        .find(&format!("==== {name} "))
        .unwrap_or_else(|| panic!("{name} not dumped"));
    let rest = &text[start + 5..];
    rest[..rest.find("\n==== ").unwrap_or(rest.len())].to_string()
}

// `repeated` reads `word` in a loop and `kept` uses its scrutinee after the
// match, so both keep copies; `lent` reads a borrowed local; `guarded` checks
// that a destructor still runs at return.
const PROGRAM: &str = r#"@copy
enum Problem:
    Wrapped(AllocError)
    Empty

class Noisy:
    name: str

    def __del__(self) -> ():
        print("drop", self.name).unwrap()

def passed(result: Result[str, AllocError]) -> Result[str, Problem]:
    match result:
        case Ok(value):
            Ok(value)
        case Err(cause):
            Err(Problem.Wrapped(cause))

def repeated(word: str, n: i64) -> Result[str, AllocError]:
    mut out = ""
    for i in range(n):
        out = (out + word)?
    Ok(out)

def looped(word: str) -> Result[str, AllocError | OverflowError[i64]]:
    mut out = ""
    mut i = 0
    while True:
        i += 1
        if i == 2:
            continue
        elif i > 4:
            break
        out = (out + word)?
    Ok((out + word)?)

def chosen(flag: bool, word: str) -> Result[str, AllocError]:
    pair = (word, 3)
    if flag:
        first, n = pair
        return Ok(first)
    text, k = pair
    if k > 5:
        return Ok(text)
    print(text).unwrap()
    Ok((word + "!")?)

def lent(word: str) -> Result[(), AllocError | IoError]:
    r = &word
    t = word
    print(t)?
    print(*r)?
    Ok(())

def guarded(word: str) -> Result[str, AllocError | IoError]:
    noisy = Noisy(name=word)
    copied = word
    print("before return")?
    Ok(copied)

def captured(word: str) -> Result[str, AllocError]:
    f = def once [word](suffix: str) -> Result[str, AllocError]:
        word + suffix
    f("?")

def propagated(word: str, fail: bool) -> Result[str, Problem]:
    kept = word
    if fail:
        return Err(Problem.Empty)
    Ok(kept)

def kept(result: Result[str, AllocError]) -> Result[str, AllocError]:
    match result:
        case Ok(value):
            print(value).unwrap()
        case Err(cause):
            pass
    result

def main() -> Result[(), AllocError | IoError | Problem | OverflowError[i64]]:
    mut n = 0
    for i in range(1000):
        text = passed(("a" + str.from(i)?))?
        n += len(text)
    print(n)?
    print(repeated("ab", 3)?)?
    print(looped("x")?)?
    print(chosen(True, "yes")?)?
    print(chosen(False, "no")?)?
    lent("lent")?
    print(guarded("g")?)?
    print(captured("c")?)?
    print(propagated("p", False)?)?
    match propagated("q", True):
        case Ok(text):
            print(text)?
        case Err(problem):
            print("failed")?
    print(kept(Ok("k"))?)?
    print("__test_small_live_heap__")?
    Ok(())
"#;

const EXPECTED: &str =
    "3890\nababab\nxxxx\nyes\nno\nno!\nlent\nlent\nbefore return\ndrop g\ng\nc?\np\nfailed\nk\nk\n";

#[test]
fn last_use_moves_keep_behaviour() {
    native(PROGRAM, EXPECTED);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.plenty"), PROGRAM).unwrap();
    let output = stdout(plenty(dir.path(), &["--release", "p.plenty"]));
    let visible: String = output
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .flat_map(|line| [line, "\n"])
        .collect();
    assert_eq!(visible, EXPECTED);
}

#[test]
fn match_on_an_owned_parameter_moves_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.plenty"), PROGRAM).unwrap();
    let args = ["--release", "--dump", "ops,asm", "p.plenty", "-o", "out"];
    stdout(plenty(dir.path(), &args));
    // The parameter and the payload binding are moved, and reading the
    // scrutinee's tag counts no copy: no retain (operation 26) remains.
    let ops = section(dir.path(), "ops.txt", "passed");
    assert!(ops.contains("MoveLocal(0)"), "{ops}");
    assert!(ops.contains("MoveLocal(2)"), "{ops}");
    assert!(!ops.contains("LoadLocal(0)"), "{ops}");
    let asm = section(dir.path(), "asm.txt", "passed");
    assert!(!asm.contains("mov     $0x1A,%edi"), "{asm}");
    // A scrutinee read after the match stays a copy.
    let kept = section(dir.path(), "ops.txt", "kept");
    assert!(kept.contains("LoadLocal(0)"), "{kept}");
}

// Issue #391: a slot moved from on every path to its drop releases nothing at
// the drop. `partial_join` moves `word` on one path only, so its exit release
// stays. `wide` moves a two-word parameter into a tail call.
const DROPS: &str = r#"def consume(word: str) -> i64:
    word.find("b").unwrap_or(0)

def consume_opt(o: Option[str]) -> i64:
    match o:
        case Some(word):
            consume(word)
        case Nothing:
            0

def starts(word: str) -> bool:
    word.startswith("ab")

def both(word: str, flag: bool) -> Result[i64, OverflowError[i64]]:
    if flag:
        Ok(consume(word) + 1)
    else:
        Ok(consume(word) + 2)

def partial_join(word: str, flag: bool) -> i64:
    mut n = 0
    if flag:
        n = consume(word)
    n

def wide(o: Option[str]) -> i64:
    consume_opt(o)

def main() -> Result[(), AllocError | IoError | OverflowError[i64] | ZeroDivisionError]:
    mut total = 0
    for i in range(1000):
        word = ("ab" + str.from(i)?)?
        flag = i % 2 == 0
        if starts(word):
            total += both(word, flag)? + partial_join(word, flag)
        total += wide(Some(word)) + wide(Nothing)
    print(total)?
    print(both("abc", True)?)?
    print(both("abc", False)?)?
    print(partial_join("abc", True))?
    print(partial_join("abc", False))?
    print(wide(Some("xb")))?
    print("__test_small_live_heap__")?
    Ok(())
"#;

const DROPS_EXPECTED: &str = "4000\n2\n3\n1\n0\n1\n";

#[test]
fn moved_slot_drops_keep_behaviour() {
    native(DROPS, DROPS_EXPECTED);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.plenty"), DROPS).unwrap();
    let output = stdout(plenty(dir.path(), &["--release", "p.plenty"]));
    let visible: String = output
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .flat_map(|line| [line, "\n"])
        .collect();
    assert_eq!(visible, DROPS_EXPECTED);
}

#[test]
fn moved_slot_drops_emit_no_release() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.plenty"), DROPS).unwrap();
    let args = ["--release", "--dump", "clif-opt", "p.plenty", "-o", "out"];
    stdout(plenty(dir.path(), &args));
    // Calls to `plenty_release`, or to a runtime operation, which releases a
    // two-word value.
    let releases = |name: &str| {
        let text = section(dir.path(), "clif-opt.txt", name);
        let callees: Vec<String> = text
            .lines()
            .filter(|line| line.contains("plenty_release") || line.contains("plenty_op_"))
            .filter_map(|line| line.trim_start().split(" = ").next())
            .map(|callee| format!("call {callee}("))
            .collect();
        text.lines()
            .filter(|line| callees.iter().any(|callee| line.contains(callee.as_str())))
            .count()
    };
    // `starts` releases its receiver's copy once; the moved slot adds nothing.
    // `consume` is lowered in its callers (issue #722), so each lowered
    // body's own release of `word` is counted.
    assert_eq!(releases("starts"), 1);
    assert_eq!(releases("both"), 2);
    assert_eq!(releases("wide"), 0);
    // Moved on one path only: the exit release stays.
    assert_eq!(releases("partial_join"), 2);
}

// Issue #755: a borrowed local is moved at a read after which none of its
// loans is live. `ended`, `tally` (the k-nucleotide insert after `get_mut`) and
// `reborrowed` (a loop that re-borrows, read after the loop) move; the others
// keep a loan live past the read and must still copy: a returned reference, a
// closure capturing a reference, a reference carried around a loop, a
// match-bound payload reference, and a reference argument beside a value
// argument in one call. Generators cannot capture references.
const BORROWS: &str = r#"def size(word: &str) -> i64:
    len(word)

def same(word: &str) -> &str:
    word

def pair(a: &str, b: str) -> Result[str, AllocError]:
    a + b

def ended(word: str) -> Result[str, AllocError]:
    n = size(&word)
    kept = word
    if n > 100:
        return Ok("long")
    Ok(kept)

def tally(counts: &mut dict[str, i64], key: str) -> Result[(), AllocError | OverflowError[i64]]:
    match counts.get_mut(&key):
        case Some(count):
            *count += 1
        case Nothing:
            counts.insert(key, 1)?
    Ok(())

def reborrowed(word: str, n: i64) -> Result[str, AllocError]:
    mut out = ""
    for i in range(n):
        r = &word
        out = (out + *r)?
    kept = word
    Ok((out + kept)?)

def returned(word: str) -> Result[(), AllocError | IoError]:
    r = same(&word)
    kept = word
    print(kept)?
    print(*r)?
    Ok(())

def captured(word: str) -> Result[(), AllocError | IoError]:
    show = def [&word]() -> Result[(), AllocError | IoError]:
        print(word)
    kept = word
    print(kept)?
    show()?
    Ok(())

def carried(word: str) -> Result[(), AllocError | IoError | OverflowError[i64]]:
    r = &word
    mut i = 0
    mut kept = ""
    while i < 3:
        print(*r)?
        if i == 1:
            kept = word
        i += 1
    print(kept)?
    Ok(())

def matched(o: Option[str]) -> Result[(), AllocError | IoError]:
    match &o:
        case Some(text):
            kept = o
            print(*text)?
            match kept:
                case Some(again):
                    print(again)?
                case Nothing:
                    pass
        case Nothing:
            pass
    Ok(())

def both(word: str) -> Result[str, AllocError]:
    pair(&word, word)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    print(ended(("e" + "nded")?)?)?
    mut counts: dict[str, i64] = {}?
    for word in ["a", "b", "a", "c", "a"]?:
        tally(&mut counts, (word + "!")?)?
    for (key, count) in counts.items():
        print(f"{key}={*count}"?)?
    print(reborrowed(("r" + "b")?, 2)?)?
    returned(("ret" + "urned")?)?
    captured(("cap" + "tured")?)?
    carried(("car" + "ried")?)?
    matched(Some(("mat" + "ched")?))?
    print(both(("tw" + "o")?)?)?
    print("__test_small_live_heap__")?
    Ok(())
"#;

const BORROWS_EXPECTED: &str = "ended\na!=3\nb!=1\nc!=1\nrbrbrb\nreturned\nreturned\ncaptured\ncaptured\ncarried\ncarried\ncarried\ncarried\nmatched\nmatched\ntwotwo\n";

#[test]
fn borrowed_locals_keep_behaviour() {
    native(BORROWS, BORROWS_EXPECTED);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.plenty"), BORROWS).unwrap();
    let output = stdout(plenty(dir.path(), &["--release", "p.plenty"]));
    let visible: String = output
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .flat_map(|line| [line, "\n"])
        .collect();
    assert_eq!(visible, BORROWS_EXPECTED);
}

#[test]
fn borrowed_local_moves_once_its_loans_end() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.plenty"), BORROWS).unwrap();
    let args = ["--release", "--dump", "ops", "p.plenty", "-o", "out"];
    stdout(plenty(dir.path(), &args));
    let ops = |name: &str| section(dir.path(), "ops.txt", name);
    for (name, slot) in [("ended", 0), ("tally", 1), ("reborrowed", 0)] {
        let text = ops(name);
        assert!(
            text.contains(&format!("MoveLocal({slot})")),
            "{name}: {text}"
        );
        assert!(
            !text.contains(&format!("LoadLocal({slot})")),
            "{name}: {text}"
        );
    }
    for name in ["returned", "captured", "carried", "matched", "both"] {
        let text = ops(name);
        assert!(text.contains("LoadLocal(0)"), "{name}: {text}");
        assert!(!text.contains("MoveLocal(0)"), "{name}: {text}");
    }
}

// An element read out of a collection is a view of the collection's row,
// under a loan of the collection and with no `BorrowLocal`. Each comparison
// or print below is the last read of its collection, which must stay owned
// until the element has been used.
const ELEMENTS: &str = r#"class Named:
    name: str
    rank: i64

class Grid:
    cells: array[i64, 2]

def named() -> Result[Named, AllocError]:
    Ok(Named("hello".upper()?, 1))

# Longer than any inline or small-size-class text, so a freed row is reused.
def long(n: i64) -> Result[str, AllocError]:
    filler = "x".repeat(300)?
    f"{filler} {n}"

def listed(n: i64) -> Result[bool, AllocError]:
    rows = [named()?]?
    wanted = named()?
    Ok(wanted == rows[n])

def listed_first(n: i64) -> Result[bool, AllocError]:
    rows = [named()?]?
    wanted = named()?
    if rows[n] != wanted:
        return Ok(False)
    Ok(True)

def keyed(key: i64) -> Result[bool, AllocError]:
    rows = {1: named()?}?
    wanted = named()?
    Ok(wanted == rows[key])

def inline(n: i64) -> Result[bool, AllocError]:
    rows = [Grid([1, 2])]?
    wanted = Grid([1, 2])
    if wanted == rows[n]:
        return Ok(True)
    Ok(False)

def lengthy() -> Result[Named, AllocError]:
    Ok(Named(long(1)?, 1))

def nested(n: i64, m: i64) -> Result[bool, AllocError]:
    rows = [[lengthy()?]?]?
    wanted = lengthy()?
    Ok(wanted == rows[n][m])

def nested_keyed(key: i64, n: i64) -> Result[bool, AllocError]:
    rows = {1: [lengthy()?]?}?
    wanted = lengthy()?
    Ok(wanted == rows[key][n])

def copied(n: i64) -> Result[bool, AllocError]:
    rows = [lengthy()?]?
    wanted = lengthy()?
    row = copy(rows[n])?
    Ok(wanted == row)

def last() -> Result[bool, AllocError]:
    rows = [named()?, lengthy()?]?
    wanted = lengthy()?
    Ok(wanted == rows[-1])

def last_first() -> Result[bool, AllocError]:
    rows = [named()?, lengthy()?]?
    wanted = lengthy()?
    if rows[-1] != wanted:
        return Ok(False)
    Ok(True)

def shown(n: i64) -> Result[(), AllocError | IoError]:
    rows = [named()?]?
    grids = [Grid([1, 2])]?
    print(named()?, rows[n], grids[n])?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    print(listed(0)?, listed_first(0)?, keyed(1)?, inline(0)?)?
    print(nested(0, 0)?, nested_keyed(1, 0)?, copied(0)?, last()?, last_first()?)?
    shown(0)
"#;

#[test]
fn an_element_read_keeps_its_collection_owned() {
    native(
        ELEMENTS,
        "True True True True\nTrue True True True True\nNamed(name=\"HELLO\", rank=1) Named(name=\"HELLO\", rank=1) Grid(cells=array[1, 2])\n",
    );
}
