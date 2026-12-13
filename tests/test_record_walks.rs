//! Records the compiler knows at compile time skip the runtime's generic
//! field walks (issue #550): large record copies and clears stay inline, a
//! local moved straight into a call is passed in place, and a class's
//! descriptor records which strings it owns and whether its bytes move
//! without repair, so list rows release and relocate without visiting each
//! field. Under `--all-features` the allocation-checks runtime also checks at
//! exit that every string was released exactly once.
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

/// The assembly of the function whose dump section name starts with `name`.
fn section(text: &str, name: &str) -> String {
    let start = text
        .find(&format!("==== {name}"))
        .unwrap_or_else(|| panic!("{name} not dumped"));
    let rest = &text[start + 5..];
    rest[..rest.find("\n==== ").unwrap_or(rest.len())].to_string()
}

const COPY_PAYLOAD: &str = "# plenty_copy_inline_payload";

const PATHS: &str = r#"class Point:
    x: i64
    y: i64

class Segment:
    start: Point
    end: Point
    label: str

class Path:
    first: Segment
    second: Segment
    id: i64

def total(s: &Segment) -> Result[i64, OverflowError[i64]]:
    Ok(s.start.x + s.start.y + s.end.x + s.end.y)

def path(n: i64) -> Result[Path, AllocError | OverflowError[i64]]:
    a = Segment(Point(n, n + 1), Point(n + 2, n + 3), ("a" + str.from(n)?)?)
    b = Segment(Point(-n, 0), Point(0, -n), "b")
    Ok(Path(a, b, n))

def keep(p: Path) -> Path:
    p

def weight(p: Path) -> Result[i64, OverflowError[i64]]:
    Ok(total(&p.first)? + total(&p.second)? + p.id)

def relay(n: i64) -> Result[i64, AllocError | OverflowError[i64]]:
    p = path(n)?
    q = path(n + 1)?
    # `p` moves in place while `q` is still live, and `q` after another call.
    first = weight(p)?
    Ok(first + weight(keep(q))?)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut rows: list[Path] = []?
    for i in range(5):
        rows.append(keep(path(i)?))?
    mut sum = 0
    for r in &rows:
        sum += total(&r.first)? + total(&r.second)?
    print(sum, relay(3)?)?
    last = rows.pop()
    match last:
        case Some(p):
            print(p.first.label, p.id)?
        case Nothing:
            pass
    rows[0] = path(9)?
    print(rows[0].first.label, len(rows))?
    mut maybe: list[Option[Path]] = [Some(path(2)?), Nothing]?
    maybe.append(Some(path(3)?))?
    mut labels: dict[str, Segment] = {}?
    for n in [4, 5, 6]?:
        p = path(n)?
        key = "x" if n != 5 else "y"
        labels.insert(key, p.first)?
    print(labels["x"].label, len(maybe))?
    Ok(())
"#;

#[test]
fn string_records_release_and_relocate_once() {
    native(PATHS, "50 33\na4 4\na9 4\na6 3\n");
}

fn assembly(source: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.plenty"), source).unwrap();
    let args = ["--release", "--dump", "asm", "p.plenty", "-o", "out"];
    let output = plenty(dir.path(), &args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::read_to_string(dir.path().join("out").join("asm.txt")).unwrap()
}

/// Copies of records larger than Cranelift's 32-byte inline limit used to
/// call `memmove`, and clears `memset`; a `Path` record is 176 bytes.
#[test]
fn large_record_copies_stay_inline() {
    let text = assembly(PATHS);
    for name in [
        "path ",
        "keep ",
        "weight ",
        "relay ",
        "Path.new ",
        "Segment.new ",
    ] {
        let asm = section(&text, name);
        // Cranelift loads libcall addresses, which the dump names `%Memmove`.
        for call in ["%Memmove", "%Memcpy", "%Memset", COPY_PAYLOAD] {
            assert!(!asm.contains(call), "{name} calls {call}:\n{asm}");
        }
    }
}

/// A class with `__del__` keeps the release walk: its destructor runs before
/// its fields are released, in field order, and a string-only sibling record
/// in the same row is released without it.
const ORDERED: &str = r#"class Res:
    name: str
    def __del__(self) -> ():
        print("drop", self.name).unwrap()

class Tag:
    text: str
    other: str

class Row:
    tag: Tag
    a: Res
    b: Res
    after: Tag

def row(n: str) -> Result[Row, AllocError]:
    Ok(Row(Tag((n + "t")?, "u"), Res((n + "a")?), Res((n + "b")?), Tag("v", (n + "w")?)))

def main() -> Result[(), AllocError | IoError]:
    mut rows: list[Row] = []?
    rows.append(row("x")?)?
    rows.append(row("y")?)?
    print(rows[1].tag.text, rows[0].after.other)?
    Ok(())
"#;

#[test]
fn destructor_records_keep_field_order() {
    native(ORDERED, "yt xw\ndrop xa\ndrop xb\ndrop ya\ndrop yb\n");
}

/// ByteBlock has a destructor. Its array field has no
/// internal addresses to repair when the enclosing sum moves (issue #1083).
#[test]
fn block_moves_through_sums_skip_the_payload_walk() {
    let source = r#"import std.alloc as alloc

def take(xs: &mut list[alloc.ByteBlock]) -> Option[alloc.ByteBlock]:
    xs.pop()

def wrap(block: alloc.ByteBlock) -> Result[alloc.ByteBlock, AllocError]:
    Ok(block)

def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    root = alloc.system()
    mut block = root.block(&alloc.layout(64)?)?
    block.set(3, 42u8)
    mut xs = [block]?
    moved = wrap(take(&mut xs).unwrap())?
    print(moved.len(), moved.get(3), take(&mut xs).is_none())?
    Ok(())
"#;
    native(source, "64 42 True");
    let text = assembly(source);
    for name in ["take ", "wrap "] {
        let asm = section(&text, name);
        assert!(!asm.contains(COPY_PAYLOAD), "{asm}");
    }
}

/// An array of sums can contain addresses into its own elements.
#[test]
fn arrays_with_internal_addresses_still_relocate() {
    let source = r#"class Point:
    x: i64
    y: i64

class Row:
    points: array[Option[Point], 2]
    id: i64

def nested(n: i64) -> Option[Row]:
    Some(Row([Some(Point(n, 2)), Nothing], n))

def main() -> Result[(), IoError]:
    row = nested(7).unwrap()
    match &row.points[0]:
        case Some(p):
            print(p.x, p.y)?
        case Nothing:
            pass
    Ok(())
"#;
    native(source, "7 2");
    let asm = section(&assembly(source), "nested ");
    assert!(asm.contains(COPY_PAYLOAD), "{asm}");
}

/// Allocator.block receives the raw words in a Result before it constructs
/// the block. Also exercise a payload smaller than a machine word.
#[test]
fn flat_array_sum_payloads_skip_the_walk() {
    let source = r#"def raw(data: array[u64, 3]) -> Result[array[u64, 3], AllocError]:
    Ok(data)

def short(data: array[u8, 3]) -> Option[array[u8, 3]]:
    Some(data)

def main() -> Result[(), IoError | AllocError]:
    words = raw([1u64, 2u64, 3u64])?
    bytes = short([4u8, 5u8, 6u8]).unwrap()
    print(words[2], bytes[2])?
    Ok(())
"#;
    native(source, "3 6");
    let text = assembly(source);
    for name in ["raw ", "short "] {
        let asm = section(&text, name);
        assert!(!asm.contains(COPY_PAYLOAD), "{asm}");
    }
}

#[test]
fn optional_enum_checks_the_inner_tag_before_moving_a_payload() {
    let source = include_str!("../experiments/kernels/actor-mail/mail.plenty");
    native(source, "250000000000");
    let text = assembly(source);
    for name in ["make ", "value ", "main "] {
        let asm = section(&text, name);
        assert!(!asm.contains(COPY_PAYLOAD), "{asm}");
    }
}

#[test]
fn optional_enum_moves_repair_nested_addresses_and_preserve_scalars() {
    let source = r#"class Point:
    x: i64
    y: i64

class Named:
    point: Point
    label: str

enum Item:
    Empty
    Number(i64)
    Pair(i64, i64)
    Object(Named)

def relay(item: Option[Item]) -> Option[Item]:
    item

def show(item: Option[Item]) -> ():
    match relay(item):
        case Some(Item.Object(obj)):
            print(obj.label, obj.point.x, obj.point.y).unwrap()
        case Some(Item.Pair(a, b)):
            print(a, b).unwrap()
        case Some(Item.Number(n)):
            print(n).unwrap()
        case Some(Item.Empty):
            print("empty").unwrap()
        case Nothing:
            print("nothing").unwrap()

def main() -> ():
    show(Nothing)
    show(Some(Item.Empty))
    show(Some(Item.Number(-1)))
    show(Some(Item.Number(0)))
    show(Some(Item.Pair(4, 5)))
    show(Some(Item.Object(Named(Point(6, 7), str.from(8).unwrap()))))
"#;
    native(source, "nothing\nempty\n-1\n0\n4 5\n8 6 7");
    assert!(!section(&assembly(source), "relay ").contains(COPY_PAYLOAD));
}

#[test]
fn matching_an_optional_pair_dispatches_without_a_local_frame() {
    let dir = tempfile::tempdir().unwrap();
    let source = include_str!("../experiments/kernels/actor-mail/mail.plenty");
    let lowered = |program: &str| {
        std::fs::write(dir.path().join("p.plenty"), program).unwrap();
        let output = plenty(
            dir.path(),
            &["--release", "--dump", "clif-opt", "p.plenty", "-o", "-"],
        );
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let dump = lowered(source);
    let direct = section(&dump, "value ");
    assert!(!direct.contains("explicit_slot"), "{direct}");
    assert_eq!(direct.matches("brif").count(), 2, "{direct}");
    // Each Ready field occupies a 16-byte slot, but only its low word
    // feeds the xor. Loading both slots in full reads two unused words.
    assert_eq!(direct.matches("load.i64 ").count(), 2, "{direct}");
    assert!(!direct.contains("load.i128 "), "{direct}");

    // Inlining make needs only the parity branch, two packed tag
    // comparisons and the loop backedge. Copying its result retests
    // each constructor for a non-null word and an inline payload.
    let main = section(&dump, "main ");
    assert_eq!(main.matches("brif").count(), 4, "{main}");

    // An intervening call ends the proof that the caller's slot is untouched.
    let later =
        lowered(&source.replace("    match item:", "    print(0).unwrap()\n    match item:"));
    assert!(
        section(&later, "value ").contains("explicit_slot 32,"),
        "{later}"
    );
}

#[test]
fn scalar_fields_share_a_payload_with_a_tagged_value_and_an_owned_string() {
    native(
        r#"enum Packet:
    Data(i8, bool, f32, Option[u64], str)
    Empty

def show(packet: Packet) -> ():
    match packet:
        case Packet.Data(n, flag, ratio, count, label):
            print(n, flag, ratio, count.unwrap(), label).unwrap()
        case Packet.Empty:
            print("empty").unwrap()

def main() -> ():
    show(Packet.Data(-7i8, True, 1.5f32, Some(18446744073709551615u64), str.from(42).unwrap()))
"#,
        "-7 True 1.5 18446744073709551615 42",
    );
}

#[test]
fn enum_payload_outlives_reassignment_after_a_transfer() {
    native(
        r#"enum Packet:
    Pair(i64, i64)
    Empty

def show(item: Option[Packet]) -> ():
    match item:
        case Some(Packet.Pair(x, y)):
            print(x, y).unwrap()
        case _:
            print("empty").unwrap()

def main() -> ():
    mut item: Option[Packet] = Some(Packet.Pair(3, 5))
    saved = item
    item = Some(Packet.Pair(7, 11))
    show(saved)
    show(item)
    show(Nothing)
"#,
        "3 5\n7 11\nempty",
    );
}

#[test]
fn packed_match_preserves_arm_order_mutation_and_trap_site() {
    let source = r#"enum Packet:
    Empty
    Number(i64)
    Pair(i64, i64)

def value(item: Option[Packet], count: &mut i64) -> i64:
    match item:
        case Some(Packet.Pair(x, y)):
            *count = (*count).wrapping_add(1)
            x.wrapping_sub(y)
        case Some(Packet.Number(n)):
            n
        case _:
            -7

def main() -> ():
    mut count = 0
    print(value(Some(Packet.Pair(9, 2)), &mut count)).unwrap()
    print(value(Some(Packet.Number(0)), &mut count)).unwrap()
    print(value(Some(Packet.Number(-1)), &mut count)).unwrap()
    print(value(Some(Packet.Empty), &mut count)).unwrap()
    print(value(Nothing, &mut count), count).unwrap()
"#;
    native(source, "7\n0\n-1\n-7\n-7 1");
    let dir = tempfile::tempdir().unwrap();
    let trap = source.replace("x.wrapping_sub(y)", "Option[i64].Nothing.unwrap()");
    std::fs::write(dir.path().join("trap.plenty"), trap).unwrap();
    let dump = plenty(
        dir.path(),
        &["--release", "--dump", "clif-opt", "trap.plenty", "-o", "-"],
    );
    assert!(dump.status.success(), "{dump:?}");
    let value = section(&String::from_utf8(dump.stdout).unwrap(), "value ");
    assert!(!value.contains("explicit_slot 96,"), "{value}");
    let output = plenty(dir.path(), &["--release", "trap.plenty"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("trap.plenty:10:13: unwrap on Nothing"),
        "{error}"
    );
}

#[test]
fn tuple_result_repairs_owned_fields_across_return_and_reassignment() {
    let source = r#"class Label:
    name: str
    def __del__(self) -> ():
        print("drop", self.name).unwrap()

class Head:
    label: Option[Label]
    id: i64

def decode(n: i64) -> Result[(i64, Option[Head]), i64]:
    if n < 0:
        return Err(n)
    mut head: Option[Head] = Nothing
    if n > 0:
        head = Some(Head(Some(Label(("id" + str.from(n).unwrap()).unwrap())), n))
    Ok((n, head))

def show(result: Result[(i64, Option[Head]), i64]) -> ():
    match result:
        case Ok(pair):
            n, head = pair
            match head:
                case Some(h):
                    print(n, h.id, h.label.unwrap().name).unwrap()
                case Nothing:
                    print("empty", n).unwrap()
        case Err(code):
            print("error", code).unwrap()

def main() -> ():
    mut item = decode(1)
    saved = item
    item = decode(2)
    show(saved)
    show(item)
    show(decode(0))
    show(decode(-7))
"#;
    native(
        source,
        "1 1 id1\ndrop id1\n2 2 id2\ndrop id2\nempty 0\nerror -7",
    );
    let asm = section(&assembly(source), "decode ");
    assert!(!asm.contains(COPY_PAYLOAD), "{asm}");
}

#[test]
fn tuple_result_in_record_obeys_repair_limit() {
    let source = r#"class Point:
    x: i64
    y: i64

class Envelope:
    result: Result[(i64, Option[Point]), i64]
    id: i64

def relay(e: Envelope) -> Envelope:
    e

def main() -> ():
    e = relay(Envelope(Ok((1, Some(Point(2, 3)))), 4))
    n, p = e.result.unwrap()
    print(n, p.unwrap().y, e.id).unwrap()
"#;
    native(source, "1 3 4");
    let asm = section(&assembly(source), "relay ");
    assert!(!asm.contains(COPY_PAYLOAD), "{asm}");

    // The result slot and eight optional points exceed the record budget.
    let large = source
        .replace("Option[Point]", &["Option[Point]"; 8].join(", "))
        .replace("Some(Point(2, 3))", &["Some(Point(2, 3))"; 8].join(", "))
        .replace("n, p =", "n, p, _, _, _, _, _, _, _ =");
    native(&large, "1 3 4");
    let asm = section(&assembly(&large), "relay ");
    assert!(asm.contains(COPY_PAYLOAD), "{asm}");
}

#[test]
fn tuple_takes_last_field_directly_from_addressed_local() {
    let source = include_str!("../experiments/kernels/tuple-result/head.plenty");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("head.plenty"), source).unwrap();
    let dump = plenty(
        dir.path(),
        &["--release", "--dump", "clif-opt", "head.plenty", "-o", "-"],
    );
    assert!(dump.status.success(), "{dump:?}");
    let text = String::from_utf8(dump.stdout).unwrap();
    let decode = section(&text, "decode ");
    // The local includes a 16-byte header. Only a separate snapshot
    // would need a slot the size of the bare CompactHead payload.
    assert!(decode.contains("explicit_slot 240,"), "{decode}");
    assert!(!decode.contains("explicit_slot 224,"), "{decode}");
    // In main, destructuring and unwrapping may each need a slot.
    // Inlining decode must not add another one.
    let main = section(&text, "main ");
    assert!(main.matches("explicit_slot 224,").count() <= 2, "{main}");
}
