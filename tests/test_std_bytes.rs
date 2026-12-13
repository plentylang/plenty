//! `std.bytes`: compact owning buffers and checked `&Bytes` range access.
mod support;
use support::check_file_error as rejected;

const HEADER: &str = "import std.bytes\nfrom std.bytes import Bytes, BytesError\n";

fn program(body: &str) -> String {
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    format!(
        "{HEADER}def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | RangeError | OverflowError[i64] | OverflowError[u8] | ZeroDivisionError]:\n{body}    Ok(())\n"
    )
}

fn output(source: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    plenty::compile_file_to_executable(&path, &executable, None)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let output = std::process::Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{source}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Exit status and stderr of a program expected to stop at a trap.
fn failure(source: &str) -> (Option<i32>, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    plenty::compile_file_to_executable(&path, &executable, None)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let output = std::process::Command::new(executable).output().unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn native(body: &str, expected: &str) {
    assert_eq!(
        output(&program(body)),
        expected.trim_matches('\n'),
        "{body}"
    );
}

/// B92 phase 3: each `call` after `setup` stops the program with `message`,
/// so an argument outside a range is a caller bug, not a value to handle.
fn traps(setup: &str, calls: &[(&str, &str)]) {
    for (call, message) in calls {
        let (status, stderr) = failure(&program(&format!("{setup}\n{call}\n")));
        assert_eq!(status, Some(1), "{call}\n{stderr}");
        assert!(
            stderr.contains(&format!(": {message}\n")),
            "{call}\n{stderr}"
        );
    }
}

#[test]
fn buffers_grow_shrink_and_report_explicit_capacity() {
    native(
        r#"
mut buffer = std.bytes.with_capacity(16)?
print(buffer.len(), buffer.capacity(), buffer.is_empty())?
for n in range(16):
    buffer.push(u8.try_from(n * 16)?)?
print(buffer.len(), buffer.capacity(), buffer.get(15))?
buffer.push(255u8)?
print(buffer.len(), buffer.capacity() >= 17)?
print(buffer.pop(), buffer.pop())?
buffer.truncate(2)
buffer.resize(4, 9u8)?
buffer.set(0, 7u8)
print(buffer.to_list()?)?
buffer.reserve(100)?
print(buffer.capacity() >= buffer.len() + 100, buffer.len())?
buffer.clear()
print(buffer.len(), buffer.pop(), buffer.capacity() >= 104)?
empty = std.bytes.empty()?
print(empty.len(), empty.capacity())?
"#,
        r#"
0 16 True
16 16 240
17 True
Option[u8].Some(255) Option[u8].Some(240)
[7, 16, 9, 9]
True 4
0 Option[u8].Nothing True
0 0
"#,
    );
}

#[test]
fn every_byte_value_survives_including_nul_and_invalid_utf8() {
    native(
        r#"
mut buffer = std.bytes.from_text("a\0é")?
print(buffer.len(), buffer.get(1), buffer.to_text()? == "a\0é")?
buffer.push(255u8)?
print(str.repr(buffer.to_text())?)?
print(buffer)?
print(buffer.to_list()?)?
values = [0u8, 128u8, 255u8, 10u8]?
packed = std.bytes.from_list(&values)?
print(packed.to_list()? == values, packed.len(), len(values))?
truncated = std.bytes.from_text("é")?.slice(0, 1)?
print(str.repr(truncated.to_text())?)?
"#,
        r#"
4 0 True
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
b"a\x00\xc3\xa9\xff"
[97, 0, 195, 169, 255]
True 4 4
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
"#,
    );
}

/// Issue #375: `to_text_range` converts a range without an intermediate
/// `Bytes`, with the same range rule and UTF-8 check as `slice` + `to_text`.
/// `Bytes`, `bytes`, and `&[u8]` print as one byte literal that reads back as
/// the same bytes, with no private field in the spelling (issue #596).
#[test]
fn printing_spells_a_byte_literal_that_reads_back() {
    let printed = output(&program(
        r#"
mut every = std.bytes.with_capacity(256)?
for value in range(256):
    every.push(u8(value))?
print(every)?
"#,
    ));
    let expected = (0..=255u8)
        .map(|byte| match byte {
            b'\\' => r"\\".to_string(),
            b'"' => r#"\""#.to_string(),
            b'\n' => r"\n".to_string(),
            b'\r' => r"\r".to_string(),
            b'\t' => r"\t".to_string(),
            0x20..=0x7e => char::from(byte).to_string(),
            _ => format!("\\x{byte:02x}"),
        })
        .collect::<String>();
    assert_eq!(printed, format!("b\"{expected}\""));
    let reread = output(&program(&format!(
        r#"
mut every = std.bytes.with_capacity(256)?
for value in range(256):
    every.push(u8(value))?
print(every == std.bytes.from_bytes({printed})?)?
"#
    )));
    assert_eq!(reread, "True");
    native(
        r#"
buffer = std.bytes.from_bytes(b"a\tb\r\n")?
print(buffer, b"a\tb\r\n", &buffer[1:3])?
print(str.repr(Some(std.bytes.from_text("x")?))?, [std.bytes.from_text("y")?]?)?
"#,
        r#"
b"a\tb\r\n" b"a\tb\r\n" b"\tb"
Option[std.bytes.Bytes].Some(b"x") [b"y"]
"#,
    );
}

#[test]
fn text_ranges_validate_the_range_and_its_utf8() {
    native(
        r#"
buffer = std.bytes.from_text("aé\0z")?
print(buffer.to_text_range(0, 5)? == "aé\0z", buffer.to_text_range(1, 3)?, buffer.to_text_range(4, 5)?)?
print(str.repr(buffer.to_text_range(2, 2))?)?
print(str.repr(buffer.to_text_range(0, 2))?)?
print(str.repr(buffer.to_text_range(2, 5))?)?
mut invalid = std.bytes.from_text("ok")?
invalid.push(255u8)?
print(str.repr(invalid.to_text_range(0, 2))?, str.repr(invalid.to_text_range(1, 3))?)?
"#,
        r#"
True é z
Result[str, std.bytes.BytesError].Ok("")
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
Result[str, std.bytes.BytesError].Ok("ok") Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
"#,
    );
    let message = "Bytes.to_text_range: start..stop is outside 0..=len()";
    traps(
        "buffer = std.bytes.from_text(\"a\u{e9}\\0z\")?",
        &[
            ("print(buffer.to_text_range(-1, 2)?)?", message),
            ("print(buffer.to_text_range(3, 2)?)?", message),
            ("print(buffer.to_text_range(0, 6)?)?", message),
        ],
    );
}

/// Issue #749: ranges up to seven bytes become inline strings and longer ones
/// are copied into uninitialized storage. ASCII skips the general validator;
/// lengths and contents are checked on both sides of the inline boundary and
/// with non-ASCII and invalid bytes at either end of the range.
#[test]
fn text_ranges_keep_utf8_and_scalar_counts_across_the_inline_boundary() {
    native(
        r#"
ascii = std.bytes.from_text("abcdefghijklmnopqrstuvwxyz")?
for stop in [1, 6, 7, 8, 9, 15, 16, 17, 26]?:
    text = ascii.to_text_range(0, stop)?
    print(stop, len(text), text.byte_len(), text)?
mixed = std.bytes.from_text("aé🙂bcdefghé")?
for (start, stop) in [(0, 7), (0, 8), (1, 3), (3, 7), (0, 16), (7, 16)]?:
    text = mixed.to_text_range(start, stop)?
    print(start, stop, len(text), text.byte_len(), text)?
for (start, stop) in [(0, 2), (2, 4), (4, 9), (0, 15), (2, 16), (15, 16)]?:
    print(str.repr(mixed.to_text_range(start, stop))?)?
mut late = std.bytes.from_text("abcdefghijklmnop")?
late.push(128u8)?
print(str.repr(late.to_text_range(0, 17))?, late.to_text_range(0, 16)?)?
mut short = std.bytes.from_text("abc")?
short.push(255u8)?
print(str.repr(short.to_text_range(0, 4))?, str.repr(short.to_text_range(3, 4))?)?
"#,
        r#"
1 1 1 a
6 6 6 abcdef
7 7 7 abcdefg
8 8 8 abcdefgh
9 9 9 abcdefghi
15 15 15 abcdefghijklmno
16 16 16 abcdefghijklmnop
17 17 17 abcdefghijklmnopq
26 26 26 abcdefghijklmnopqrstuvwxyz
0 7 3 7 aé🙂
0 8 4 8 aé🙂b
1 3 1 2 é
3 7 1 4 🙂
0 16 11 16 aé🙂bcdefghé
7 16 8 9 bcdefghé
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8) abcdefghijklmnop
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8) Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
"#,
    );
}

/// Issue #749: inline ranges need no allocation, and a failed copy of a long
/// non-ASCII range reports the failure and leaks nothing (checked at exit).
#[cfg(feature = "runtime-checks")]
#[test]
fn short_text_ranges_do_not_allocate_and_long_ones_report_failure() {
    native(
        r#"
mixed = std.bytes.from_text("aé🙂bcdefghé")?
print("__test_fail_allocations_after_0__")?
a = mixed.to_text_range(0, 7)
b = mixed.to_text_range(0, 0)
c = mixed.to_text_range(0, 16)
d = mixed.to_text_range(0, 2)
print("__test_restore_allocations__")?
print(str.repr(a)?)?
print(str.repr(b)?)?
print(str.repr(c)?)?
print(str.repr(d)?)?
"#,
        r#"
Result[str, std.bytes.BytesError].Ok("aé🙂")
Result[str, std.bytes.BytesError].Ok("")
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.Allocation(AllocError.OutOfMemory))
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
"#,
    );
}

/// Issue #375: the range form allocates only the text, so it succeeds when
/// every allocation after the first fails.
#[cfg(feature = "runtime-checks")]
#[test]
fn text_ranges_allocate_once() {
    native(
        r#"
long = std.bytes.from_text("<<a text too long for inline string storage>>")?
print("__test_fail_allocations_after_0__")?
a = long.to_text_range(2, 43)
print("__test_fail_allocations_after_1__")?
b = long.to_text_range(2, 43)
print("__test_restore_allocations__")?
print(str.repr(a)?)?
print(str.repr(b)?)?
"#,
        r#"
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.Allocation(AllocError.OutOfMemory))
Result[str, std.bytes.BytesError].Ok("a text too long for inline string storage")
"#,
    );
}

/// Issue #808: lossy conversion replaces each maximal subpart of an
/// ill-formed sequence with one U+FFFD and keeps valid runs, NUL included.
#[test]
fn lossy_text_replaces_maximal_subparts() {
    native(
        r#"
cases = [b"abc", b"a\x00b", b"", b"\xc0\xaf", b"\xe0\x80\xaf", b"\xf0\x80\x80\xaf", b"\xed\xa0\x80", b"\xed\xbf\xbf", b"\xf4\x90\x80\x80", b"\xf0\x9f\x99", b"x\xe2\x82", b"\xff\xfe\x80\xbf", b"a\xe2\x82\xacb\xf0\x9f\x99\x82c\x80", b"\x61\xf1\x80\x80\xe1\x80\xc2\x62\x80\x63\x80\xbf\x64"]?
for item in &cases:
    buffer = std.bytes.from_bytes(item)?
    text = buffer.to_text_lossy()?
    print(str.repr(text)?, len(text), text.byte_len())?
emoji = std.bytes.from_bytes(b"ab\xf0\x9f\x99\x82")?
print(str.repr(emoji.to_text_lossy_range(1, 5)?)?, emoji.to_text_lossy_range(2, 6)?, str.repr(emoji.to_text_lossy_range(3, 3)?)?)?
"#,
        r#"
"abc" 3 3
"a\0b" 3 3
"" 0 0
"��" 2 6
"���" 3 9
"����" 4 12
"���" 3 9
"���" 3 9
"����" 4 12
"�" 1 3
"x�" 2 4
"����" 4 12
"a€b🙂c�" 6 13
"a���b�c��d" 10 22
"b�" 🙂 ""
"#,
    );
    let message = "Bytes.to_text_lossy_range: start..stop is outside 0..=len()";
    traps(
        "buffer = std.bytes.from_text(\"abc\")?",
        &[
            ("print(buffer.to_text_lossy_range(-1, 2)?)?", message),
            ("print(buffer.to_text_lossy_range(2, 1)?)?", message),
            ("print(buffer.to_text_lossy_range(0, 4)?)?", message),
        ],
    );
}

/// Issue #808: windows over pseudo-random bytes near every UTF-8 boundary
/// decode exactly as Rust's `String::from_utf8_lossy`, which implements the
/// same maximal-subpart rule. Windows cut sequences at both ends.
#[test]
fn lossy_text_matches_rust_from_utf8_lossy() {
    const ALPHABET: [u8; 23] = [
        0x00, 0x41, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0, 0xc1, 0xc2, 0xdf, 0xe0, 0xe1,
        0xed, 0xee, 0xef, 0xf0, 0xf1, 0xf4, 0xf5, 0xff,
    ];
    let mut state = 0x2545_f491_u32;
    let corpus: Vec<u8> = (0..2048)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ALPHABET[(state >> 16) as usize % ALPHABET.len()]
        })
        .collect();
    let windows: Vec<(usize, usize)> = (0..corpus.len())
        .map(|start| (start, (start + start % 9).min(corpus.len())))
        .collect();
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let expected = windows
        .iter()
        .map(|&(start, stop)| hex(String::from_utf8_lossy(&corpus[start..stop]).as_bytes()))
        .collect::<Vec<_>>()
        .join("\n");
    let source = format!(
        "import std.bytes\nimport std.encoding\n\
         def main() -> Result[(), AllocError | IoError | OverflowError[i64] | std.encoding.EncodingError]:\n    \
         corpus = std.encoding.hex_decode(b\"{}\")?\n    \
         count = corpus.len()\n    \
         for start in range(count):\n        \
         mut stop = start + start % 9\n        \
         if stop > count:\n            \
         stop = count\n        \
         text = corpus.to_text_lossy_range(start, stop)?\n        \
         print(std.encoding.hex_text(&std.bytes.from_text(&text)?)?)?\n    \
         whole = std.encoding.hex_decode(b\"{}\")?\n    \
         print(std.encoding.hex_text(&std.bytes.from_text(&whole.to_text_lossy()?)?)?)?\n    \
         Ok(())\n",
        hex(&corpus),
        hex(&corpus),
    );
    let whole = hex(String::from_utf8_lossy(&corpus).as_bytes());
    assert_eq!(output(&source), format!("{expected}\n{whole}"));
}

/// Issue #808: valid input allocates only the text; invalid input also needs
/// one exactly sized scratch buffer (storage and owner), and each failure is reported with
/// nothing leaked (checked at exit).
#[cfg(feature = "runtime-checks")]
#[test]
fn lossy_text_reports_allocation_failure() {
    native(
        r#"
valid = std.bytes.from_text("<<a text too long for inline string storage>>")?
mut invalid = std.bytes.from_text("<<a text too long for inline string storage>>")?
invalid.set(1, 255u8)
print("__test_fail_allocations_after_0__")?
a = valid.to_text_lossy()
b = invalid.to_text_lossy()
print("__test_fail_allocations_after_1__")?
c = valid.to_text_lossy_range(2, 43)
d = invalid.to_text_lossy()
print("__test_fail_allocations_after_2__")?
e = invalid.to_text_lossy()
print("__test_fail_allocations_after_3__")?
f = invalid.to_text_lossy()
print("__test_restore_allocations__")?
print(str.repr(a)?)?
print(str.repr(b)?)?
print(str.repr(c)?)?
print(str.repr(d)?)?
print(str.repr(e)?)?
print(str.repr(f)?)?
"#,
        r#"
Result[str, AllocError].Err(AllocError.OutOfMemory)
Result[str, AllocError].Err(AllocError.OutOfMemory)
Result[str, AllocError].Ok("a text too long for inline string storage")
Result[str, AllocError].Err(AllocError.OutOfMemory)
Result[str, AllocError].Err(AllocError.OutOfMemory)
Result[str, AllocError].Ok("<�a text too long for inline string storage>>")
"#,
    );
}

#[test]
fn ranges_follow_one_rule_without_clamping_or_negative_offsets() {
    native(
        r#"
mut buffer = std.bytes.from_text("abc")?
tail = buffer.slice(3, 3)?
print(tail.len(), tail.capacity(), tail.to_text()? == "", buffer.find(97u8, 1, 1))?
print(buffer.to_list()?, buffer.len())?
"#,
        "0 0 True Option[i64].Nothing\n[97, 98, 99] 3",
    );
    traps(
        "mut buffer = std.bytes.from_text(\"abc\")?\nother = std.bytes.from_text(\"xy\")?",
        &[
            (
                "print(buffer.get(3))?",
                "Bytes.get: index is outside 0..len()",
            ),
            (
                "print(buffer.get(-1))?",
                "Bytes.get: index is outside 0..len()",
            ),
            ("buffer.set(3, 0u8)", "Bytes.set: index is outside 0..len()"),
            (
                "print(buffer.slice(-1, 2)?)?",
                "Bytes.slice: start..stop is outside 0..=len()",
            ),
            (
                "print(buffer.slice(2, 1)?)?",
                "Bytes.slice: start..stop is outside 0..=len()",
            ),
            (
                "print(buffer.slice(0, 4)?)?",
                "Bytes.slice: start..stop is outside 0..=len()",
            ),
            (
                "print(str.repr(buffer.find(0u8, 0, 4))?)?",
                "Bytes.find: start..stop is outside 0..=len()",
            ),
            (
                "buffer.fill(1, 4, 0u8)",
                "Bytes.fill: start..stop is outside 0..=len()",
            ),
            (
                "buffer.overwrite(2, &other[:2])",
                "Bytes.overwrite: offset..offset + len(source) is outside 0..=len()",
            ),
            (
                "buffer.overwrite(-1, &other[:1])",
                "Bytes.overwrite: offset..offset + len(source) is outside 0..=len()",
            ),
            (
                "buffer.truncate(4)",
                "Bytes.truncate: count is outside 0..=len()",
            ),
            (
                "buffer.truncate(-1)",
                "Bytes.truncate: count is outside 0..=len()",
            ),
        ],
    );
}

#[test]
fn explicit_copies_are_independent_and_compare_by_content() {
    native(
        r#"
mut buffer = std.bytes.from_text("hello world")?
mut word = buffer.slice(6, 11)?
mut whole = buffer.copy()?
print(whole == buffer, word == buffer, word.capacity())?
word.set(0, 87u8)
whole.fill(0, 5, 45u8)
print(buffer.to_text()?, word.to_text()?, whole.to_text()?)?
buffer.overwrite(0, &word[:5])
buffer.extend(&word)?
buffer.extend(&word[:1])?
buffer.extend(&word[5:5])?
print(buffer.to_text()?, buffer.find(87u8, 1, buffer.len()), buffer.find(0u8, 0, buffer.len()))?
"#,
        r#"
True False 5
hello world World ----- world
World worldWorldW Option[i64].Some(11) Option[i64].Nothing
"#,
    );
}

#[test]
fn shared_views_read_ranges_and_exclusive_views_write_in_place() {
    let source = format!(
        "{HEADER}{}",
        r#"
def checksum(view: &Bytes, start: i64, stop: i64) -> Result[i64, OverflowError[i64]]:
    mut total = 0
    for index in range(start, stop):
        total += i64(view.get(index))
    Ok(total)

def upper(view: &mut Bytes, start: i64, stop: i64) -> Result[(), OverflowError[u8]]:
    for index in range(start, stop):
        value = view.get(index)
        if value >= 97u8 and value <= 122u8:
            view.set(index, value - 32u8)
    Ok(())

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | OverflowError[i64] | OverflowError[u8]]:
    mut buffer = std.bytes.from_text("abc def")?
    view = &buffer
    print(checksum(view, 0, 3)?, checksum(view, 3, 3)?)?
    upper(&mut buffer, 4, 7)?
    print(buffer.to_text()?)?
    Ok(())
"#
    );
    assert_eq!(output(&source), "294 0\nabc DEF");
}

#[test]
fn growth_mutation_and_movement_are_rejected_while_a_view_is_live() {
    let check = |body: &str, expected: &str| {
        let source = format!(
            "{HEADER}def take(buffer: Bytes) -> i64:\n    buffer.len()\n{}",
            program(body).strip_prefix(HEADER).unwrap()
        );
        let error = rejected(&source);
        assert!(error.contains(expected), "{body}\n{error}");
    };
    let modify = "cannot modify or exclusively borrow `buffer` while it is borrowed";
    for relocation in [
        "buffer.push(1u8)?",
        "buffer.reserve(64)?",
        "buffer.resize(64, 0u8)?",
        "buffer.set(0, 1u8)",
        "buffer.clear()",
        "buffer.truncate(0)",
    ] {
        check(
            &format!(
                "mut buffer = std.bytes.from_text(\"abc\")?\nview = &buffer\n{relocation}\nprint(view.len())?"
            ),
            modify,
        );
    }
    check(
        "mut buffer = std.bytes.from_text(\"abc\")?\nview = &buffer\ncount = take(buffer)\nprint(view.len(), count)?",
        "cannot move `buffer` while it is borrowed",
    );
    check(
        "mut buffer = std.bytes.from_text(\"abc\")?\nview = &mut buffer\ncount = buffer.len()\nview.push(1u8)?\nprint(count)?",
        "cannot read or borrow `buffer` while it is exclusively borrowed",
    );
    check(
        "mut buffer = std.bytes.from_text(\"abc\")?\nbuffer.extend(&buffer)?",
        "cannot modify or exclusively borrow `buffer` while `buffer[:]` is borrowed",
    );
    check(
        "buffer = std.bytes.from_text(\"abc\")?\nbuffer.push(1u8)?",
        "mutable borrowing requires a mut binding",
    );
}

#[test]
fn buffers_are_resources_with_a_private_owner() {
    let check = |body: &str, expected: &str| {
        let error = rejected(&program(body));
        assert!(error.contains(expected), "{body}\n{error}");
    };
    check(
        "buffer = std.bytes.empty()?\nother = copy(buffer)?",
        "this resource cannot be copied",
    );
    check(
        "buffer = std.bytes.empty()?\nother = buffer\nprint(buffer.len())?",
        "moved",
    );
    check(
        "buffer = std.bytes.empty()?\nprint(buffer._owner)?",
        "private",
    );
    check("buffer = Bytes(__bytes_new(0)?)", "private");
}

#[test]
fn index_syntax_reads_and_writes_with_list_rules() {
    native(
        r#"
mut buffer = std.bytes.from_text("abcd")?
print(buffer[0], buffer[-1], buffer[-4])?
buffer[1] = 90u8
buffer[-1] = 33u8
buffer[0] += 1u8
print(buffer.to_text()?)?
mut total = 0
for index in range(buffer.len()):
    total += i64(buffer[index])
print(total)?
print(std.bytes.from_text("xyz")?[-1])?
"#,
        "97 100 97\nbZc!\n320\n122",
    );
}

#[test]
fn index_syntax_works_through_references_and_fields() {
    let source = format!(
        "{HEADER}{}",
        r#"
class Frame:
    data: Bytes

def poke(frame: &mut Frame, index: i64, value: u8) -> ():
    frame.data[index] = value

def first(buffer: &Bytes) -> u8:
    buffer[0]

def bump(buffer: &mut Bytes) -> Result[(), OverflowError[u8]]:
    buffer[-1] += 1u8
    Ok(())

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError]:
    mut frame = Frame(std.bytes.from_text("xyz")?)
    poke(&mut frame, -2, 65u8)
    bump(&mut frame.data).unwrap()
    print(first(&frame.data), frame.data[1], frame.data[2])?
    Ok(())
"#
    );
    assert_eq!(output(&source), "120 65 123");
}

#[test]
fn missing_byte_index_traps_with_the_list_message() {
    for (statement, message) in [
        (
            "print(buffer[3])?",
            "index out of bounds: index 3, length 3",
        ),
        (
            "buffer[-4] = 0u8",
            "index out of bounds: index -4, length 3",
        ),
        ("buffer[5] += 1u8", "index out of bounds: index 5, length 3"),
    ] {
        let source = program(&format!(
            "mut buffer = std.bytes.from_text(\"abc\")?\n{statement}"
        ));
        let (status, stderr) = failure(&source);
        assert_eq!(status, Some(1), "{statement}\n{stderr}");
        assert!(stderr.contains(message), "{statement}\n{stderr}");
        assert!(stderr.contains("main.plenty:5:"), "{statement}\n{stderr}");
    }
}

#[test]
fn iteration_yields_bytes_and_references_into_the_buffer() {
    // Issue #594: `&buffer` and `&mut buffer` loop over a view of the whole
    // buffer, as `&buffer[:]` does, so `&mut u8` writes reach the buffer.
    let source = program(
        r#"
mut buffer = std.bytes.from_text("abc")?
for value in &mut buffer:
    *value += 1u8
mut seen = list[u8]()?
for value in &buffer:
    seen.append(*value)?
for value in reversed(&buffer):
    seen.append(*value)?
print(seen)?
shout(&mut buffer)?
print(buffer.to_text()?)?
mut total = 0
for value in buffer:
    total += i64(value)
print(total)?
"#,
    );
    let source = format!(
        "{source}\ndef shout(text: &mut Bytes) -> Result[(), OverflowError[u8]]:\n    for value in text:\n        *value -= 32u8\n    Ok(())\n"
    );
    assert_eq!(output(&source), "[98, 99, 100, 100, 99, 98]\nBCD\n201");
}

#[test]
fn byte_index_and_iteration_misuse_is_rejected() {
    let check = |body: &str, expected: &str| {
        let error = rejected(&program(body));
        assert!(error.contains(expected), "{body}\n{error}");
    };
    check(
        "buffer = std.bytes.from_text(\"abc\")?\nfor value in &mut buffer:\n    pass",
        "mutable borrowing requires a mut binding",
    );
    check(
        "mut buffer = std.bytes.from_text(\"abc\")?\nfor value in &mut buffer:\n    buffer.push(1u8)?",
        "conflicting borrow",
    );
    check(
        "buffer = std.bytes.from_text(\"abc\")?\nbuffer[0] = 1u8",
        "immutable binding",
    );
    check(
        "mut buffer = std.bytes.from_text(\"abc\")?\nbuffer[0] = 300",
        "out of range for u8",
    );
    check(
        "buffer = std.bytes.from_text(\"abc\")?\nprint(buffer[\"a\"])?",
        "expected i64, got str",
    );
    check(
        "mut buffer = std.bytes.from_text(\"abc\")?\nfor value in &buffer:\n    buffer[0] = 1u8",
        "conflicting borrow",
    );
}

#[test]
fn fill_writes_a_validated_range_natively() {
    native(
        r#"
mut buffer = std.bytes.from_text("abcdef")?
buffer.fill(1, 4, 46u8)
buffer.fill(6, 6, 0u8)
print(buffer.to_text()?)?
"#,
        "a...ef",
    );
    traps(
        "mut buffer = std.bytes.from_text(\"abcdef\")?",
        &[
            (
                "buffer.fill(4, 7, 0u8)",
                "Bytes.fill: start..stop is outside 0..=len()",
            ),
            (
                "buffer.fill(3, 2, 0u8)",
                "Bytes.fill: start..stop is outside 0..=len()",
            ),
        ],
    );
}

#[test]
fn copy_within_moves_overlapping_ranges_in_place() {
    native(
        r#"
mut buffer = std.bytes.from_text("abcdef")?
buffer.copy_within(2, 6, 0)
print(buffer.to_text()?)?
buffer.copy_within(0, 4, 2)
print(buffer.to_text()?)?
buffer.copy_within(6, 6, 6)
buffer.copy_within(1, 1, 0)
buffer.copy_within(0, 6, 0)
print(buffer.to_text()?, buffer.len(), buffer.capacity())?
"#,
        "cdefef\ncdcdef\ncdcdef 6 6",
    );
    traps(
        "mut buffer = std.bytes.from_text(\"abcdef\")?",
        &[
            (
                "buffer.copy_within(0, 2, 5)",
                "Bytes.copy_within: the destination is outside 0..=len()",
            ),
            (
                "buffer.copy_within(0, 2, -1)",
                "Bytes.copy_within: the destination is outside 0..=len()",
            ),
            (
                "buffer.copy_within(4, 7, 0)",
                "Bytes.copy_within: start..stop is outside 0..=len()",
            ),
            (
                "buffer.copy_within(3, 2, 0)",
                "Bytes.copy_within: start..stop is outside 0..=len()",
            ),
            (
                "buffer.copy_within(0, 0, 7)",
                "Bytes.copy_within: the destination is outside 0..=len()",
            ),
        ],
    );
}

#[test]
fn transport_still_uses_list_u8_through_explicit_conversions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("payload.bin");
    let body = format!(
        r#"
path = encode_utf8("{}")?
mut payload = std.bytes.from_list(&[0u8, 255u8, 10u8]?)?
payload.extend(&std.bytes.from_text("é")?)?
write_bytes(&path, &payload.to_list()?)?
stored = std.bytes.from_list(&read_bytes(&path)?)?
print(stored == payload, stored.len())?
print(decode_utf8(&stored.slice(3, 5)?.to_list()?)?)?
encoded = std.bytes.from_list(&encode_utf8("naïve")?)?
print(encoded == std.bytes.from_text("naïve")?)?
"#,
        path.display()
    );
    native(&body, "True 5\né\nTrue");
    assert_eq!(std::fs::read(path).unwrap(), [0, 255, 10, 0xc3, 0xa9]);
}

#[test]
fn buffers_move_across_threads_channels_and_collections() {
    let source = format!(
        "{HEADER}{}",
        r#"
def work(data: Bytes) -> ():
    print(data.len(), data.get(3)).unwrap()

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | SendError[std.bytes.Bytes] | RecvError | SpawnError[()]]:
    mut buffer = std.bytes.from_text("abc")?
    buffer.push(200u8)?
    sender, receiver = channel[Bytes](1)?
    sender.send(buffer.copy()?)?
    received = receiver.recv()?
    print(received == buffer)?
    with spawn(work, buffer).drop_job()?:
        pass
    items = [std.bytes.empty()?, std.bytes.from_text("x")?]?
    print(len(items), items[1].len())?
    Ok(())
"#
    );
    assert_eq!(output(&source), "True\n4 200\n2 1");
}

#[cfg(feature = "runtime-checks")]
#[test]
fn in_place_operations_within_capacity_do_not_allocate() {
    native(
        r#"
mut buffer = std.bytes.with_capacity(32)?
source = std.bytes.from_text("abcd")?
buffer.extend(&source)?
print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
buffer.push(1u8)?
buffer.extend(&source)?
buffer.extend(&source[1:3])?
buffer.resize(20, 0u8)?
buffer.overwrite(12, &source[:4])
buffer.fill(16, 20, 7u8)
buffer.set(0, 65u8)
buffer.truncate(18)
first = buffer.get(0)
last = buffer.pop()
found = buffer.find(100u8, 0, buffer.len())
same = buffer == source
count = buffer.len()
room = buffer.capacity()
buffer.clear()
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(first, last, found, same, count, room, buffer.capacity())?
"#,
        "65 Option[u8].Some(7) Option[i64].Some(3) False 17 32 32",
    );
}

// Issue #298: float spellings were built in Rust `String`s, so a refused
// allocation aborted the program.
#[cfg(feature = "runtime-checks")]
#[test]
fn float_spellings_do_not_allocate() {
    native(
        r#"
mut buffer = std.bytes.with_capacity(4500)?
buffer.resize(4500, 0u8)?
print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
fixed = buffer.write_float_spec(-1.7976931348623157e308, 17, 4096, 0)
exponent = buffer.write_float_spec(1234.5, 2, 2, 0)
general = buffer.write_float_spec(0.00001, 3, 6, 0)
point = buffer.write_float_spec(12.0, 4, 3, 0)
display = buffer.write_float_spec(0.1, 5, 0, 0)
single = buffer.write_float_spec(0.1, 6, 0, 0)
short = buffer.write_float_spec(1.5, 1, 4096, 4490)
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(fixed, exponent, general, point, display, single, short)?
"#,
        "4407 8 5 4 3 3 -8588",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocation_failure_is_reported_and_leaves_buffers_unchanged() {
    let failure =
        "std.bytes.BytesError].Err(std.bytes.BytesError.Allocation(AllocError.OutOfMemory))";
    let constructor = "Result[std.bytes.Bytes, AllocError].Err(AllocError.OutOfMemory)";
    let allocation = "AllocError].Err(AllocError.OutOfMemory)";
    let expected = format!(
        "Result[(), {allocation}\n\
         Result[(), {allocation}\n\
         Result[(), {allocation}\n\
         Result[(), {allocation}\n\
         Result[std.bytes.Bytes, {allocation}\n\
         Result[std.bytes.Bytes, {allocation}\n\
         Result[list[u8], {allocation}\n\
         Result[str, {failure}\n\
         {constructor}\n\
         {constructor}\n\
         {constructor}\n\
         {constructor}\n\
         4 4 abcd"
    );
    // Results are bound while injection is active and rendered afterwards,
    // because rendering allocates. Process exit checks that nothing leaked.
    native(
        r#"
mut buffer = std.bytes.with_capacity(4)?
source = std.bytes.from_text("abcd")?
long = std.bytes.from_text("a text too long for inline string storage")?
values = [1u8, 2u8]?
buffer.extend(&source)?
print("__test_fail_allocations_after_0__")?
a = buffer.push(1u8)
b = buffer.extend(&source)
c = buffer.reserve(64)
d = buffer.resize(64, 0u8)
e = buffer.slice(1, 3)
f = buffer.copy()
g = buffer.to_list()
h = long.to_text()
i = std.bytes.with_capacity(8)
j = std.bytes.empty()
k = std.bytes.from_list(&values)
l = std.bytes.from_text("text")
print("__test_restore_allocations__")?
print(str.repr(a)?)?
print(str.repr(b)?)?
print(str.repr(c)?)?
print(str.repr(d)?)?
print(str.repr(e)?)?
print(str.repr(f)?)?
print(str.repr(g)?)?
print(str.repr(h)?)?
print(str.repr(i)?)?
print(str.repr(j)?)?
print(str.repr(k)?)?
print(str.repr(l)?)?
print(buffer.len(), buffer.capacity(), buffer.to_text()?)?
"#,
        &expected,
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn second_allocation_failure_releases_the_first() {
    // Storage takes two allocations (buffer, then owner); `to_text` and
    // `to_list` likewise build in steps. Failing each later step must free
    // the earlier ones, which the exit-time balance check verifies.
    let constructor = "Result[std.bytes.Bytes, AllocError].Err(AllocError.OutOfMemory)";
    let expected = format!(
        "{constructor}\n\
         {constructor}\n\
         {constructor}\n\
         Result[list[u8], AllocError].Err(AllocError.OutOfMemory)\n\
         {constructor}"
    );
    native(
        r#"
buffer = std.bytes.from_text("abcd")?
values = [1u8, 2u8]?
print("__test_fail_allocations_after_1__")?
a = std.bytes.with_capacity(8)
print("__test_fail_allocations_after_1__")?
b = buffer.slice(0, 4)
print("__test_fail_allocations_after_1__")?
c = std.bytes.from_list(&values)
print("__test_fail_allocations_after_1__")?
d = buffer.to_list()
print("__test_fail_allocations_after_1__")?
e = std.bytes.from_text("text")
print("__test_restore_allocations__")?
print(str.repr(a)?)?
print(str.repr(b)?)?
print(str.repr(c)?)?
print(str.repr(d)?)?
print(str.repr(e)?)?
"#,
        &expected,
    );
}

#[test]
fn impossible_sizes_are_allocation_errors_and_change_nothing() {
    let error = "AllocError].Err(AllocError";
    // One byte short of the address-space limit is a refused request; a total
    // beyond it cannot be expressed as a size at all.
    native(
        r#"
mut buffer = std.bytes.from_text("ab")?
room = buffer.capacity()
print(str.repr(std.bytes.with_capacity(9223372036854775807))?)?
print(str.repr(buffer.resize(9223372036854775807, 0u8))?)?
print(str.repr(buffer.reserve(9223372036854775807))?)?
print(str.repr(buffer.resize(-1, 0u8))?)?
print(str.repr(buffer.reserve(-1))?)?
print(str.repr(std.bytes.with_capacity(-1))?)?
print(buffer.len(), buffer.capacity() == room, buffer.to_text()?)?
"#,
        &format!(
            "Result[std.bytes.Bytes, AllocError].Err(AllocError.OutOfMemory)\n\
             Result[(), {error}.OutOfMemory)\n\
             Result[(), {error}.CapacityOverflow)\n\
             Result[(), {error}.CapacityOverflow)\n\
             Result[(), {error}.CapacityOverflow)\n\
             Result[std.bytes.Bytes, AllocError].Err(AllocError.CapacityOverflow)\n\
             2 True ab"
        ),
    );
}

#[test]
fn transport_moves_one_checked_range_per_call() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.bin");
    let body = format!(
        r#"
mut file = open("{}", "w+")?
source = std.bytes.from_list(&[0u8, 255u8, 13u8, 10u8, 65u8]?)?
print(std.bytes.write_file(&mut file, &source[1:5])?, std.bytes.write_file(&mut file, &source[2:2])?)?
file.seek(0)?
mut buffer = std.bytes.with_capacity(8)?
buffer.resize(8, 46u8)?
print(buffer.read_file(&mut file, 2, 8)?, buffer.to_list()?, buffer.capacity())?
print(buffer.read_file(&mut file, 0, 8)?, buffer.read_file(&mut file, 3, 3)?)?
print(buffer.read_stdin(0, 8)?, write_stderr_bytes(&source[4:4])?)?
print(write_stdout_bytes(&source[4:5])?, write_stdout_bytes(b"")?)?
file.close()?
print(str.repr(buffer.read_file(&mut file, 0, 8))?)?
print(str.repr(std.bytes.write_file(&mut file, &source))?)?
"#,
        path.display()
    );
    let closed = "Result[i64, IoError].Err(IoError.Closed)";
    native(
        &body,
        &format!("4 0\n4 [46, 46, 255, 13, 10, 65, 46, 46] 8\n0 0\n0 0\nA1 0\n{closed}\n{closed}"),
    );
    assert_eq!(std::fs::read(&path).unwrap(), [255, 13, 10, 65]);
    traps(
        &format!(
            "mut file = open(\"{}\", \"r\")?\nmut buffer = std.bytes.with_capacity(8)?\nbuffer.resize(8, 46u8)?",
            path.display()
        ),
        &[
            (
                "print(buffer.read_file(&mut file, 0, 9)?)?",
                "Bytes.read_file: start..stop is outside 0..=len()",
            ),
            (
                "print(buffer.read_stdin(-1, 2)?)?",
                "Bytes.read_stdin: start..stop is outside 0..=len()",
            ),
        ],
    );
}

// B90: `from_bytes` copies any byte view, not only a literal.
#[test]
fn from_bytes_copies_every_view_source() {
    native(
        r#"
owned = std.bytes.from_text("owned")?
listed = [1u8, 2u8, 3u8]?
literal = b"lit"
print(std.bytes.from_bytes(b"ab")?, std.bytes.from_bytes(&literal)?, std.bytes.from_bytes(&literal[1:])?)?
print(std.bytes.from_bytes(&owned)?, std.bytes.from_bytes(&owned[1:3])?, std.bytes.from_bytes(&owned[9:])?)?
mut copy = std.bytes.from_bytes(&listed)?
copy.push(4u8)?
print(copy, listed)?
"#,
        "b\"ab\" b\"lit\" b\"it\"\nb\"owned\" b\"wn\" b\"\"\nb\"\\x01\\x02\\x03\\x04\" [1, 2, 3]",
    );
}

#[test]
fn scans_find_bytes_sets_and_subsequences_at_absolute_offsets() {
    native(
        r#"
data = std.bytes.from_text("key = \"a,b\"; next\r\nrest")?
count = data.len()
print(str.repr(data.find(61u8, 0, count))?, str.repr(data.find(61u8, 5, count))?)?
print(str.repr(data.find(61u8, 0, 4))?, str.repr(data.find(116u8, 16, count))?)?
stops = std.bytes.from_text(",;\"")?
print(str.repr(data.find_in(&stops, 0, count))?, str.repr(data.find_in(&stops, 7, count))?)?
print(str.repr(data.find_in(&stops, 12, count))?, str.repr(data.find_in(&stops, 0, 6))?)?
blank = std.bytes.from_text(" \r\n")?
print(str.repr(data.find_not_in(&blank, 3, count))?, str.repr(data.find_not_in(&blank, 18, count))?)?
print(str.repr(data.find_not_in(&blank, 17, 19))?)?
none = std.bytes.empty()?
print(str.repr(data.find_in(&none, 0, count))?, str.repr(data.find_not_in(&none, 4, count))?)?
print(str.repr(data.find_in(&data, 9, count))?, str.repr(data.find_not_in(&data, 0, count))?)?
line = std.bytes.from_text("\r\n")?
print(str.repr(data.find_bytes(&line, 0, count))?, str.repr(data.find_bytes(&line, 0, 18))?)?
print(str.repr(data.find_bytes(&none, 7, count))?, str.repr(data.find_bytes(&data, 0, count))?)?
print(str.repr(none.find_bytes(&none, 0, 0))?, str.repr(none.find_bytes(&line, 0, 0))?)?
"#,
        "Option[i64].Some(4) Option[i64].Nothing\n\
         Option[i64].Nothing Option[i64].Some(16)\n\
         Option[i64].Some(6) Option[i64].Some(8)\n\
         Option[i64].Nothing Option[i64].Nothing\n\
         Option[i64].Some(4) Option[i64].Some(19)\n\
         Option[i64].Nothing\n\
         Option[i64].Nothing Option[i64].Some(4)\n\
         Option[i64].Some(9) Option[i64].Nothing\n\
         Option[i64].Some(17) Option[i64].Nothing\n\
         Option[i64].Some(7) Option[i64].Some(0)\n\
         Option[i64].Some(0) Option[i64].Nothing",
    );
}

#[test]
fn find_bytes_handles_periodic_needles_inside_a_range() {
    // Repetitive input made the first-byte search quadratic (issue #474);
    // the runtime unit tests cover the worst case at scale.
    native(
        r#"
mut data = std.bytes.with_capacity(4100)?
for _ in range(2000):
    data.extend(b"ab")?
data.extend(b"abbab")?
mut needle = std.bytes.with_capacity(201)?
for _ in range(100):
    needle.extend(b"ab")?
needle.push(98u8)?
print(str.repr(data.find_bytes(&needle, 0, data.len()))?)?
print(str.repr(data.find_bytes(&needle, 0, data.len() - 3))?)?
print(str.repr(data.find_bytes(&needle, 3900, data.len()))?)?
print(str.repr(data.find_bytes(b"bb", 1, data.len()))?)?
"#,
        "Option[i64].Some(3802)\n\
         Option[i64].Nothing\n\
         Option[i64].Nothing\n\
         Option[i64].Some(4001)",
    );
}

#[test]
fn scans_agree_with_a_byte_loop_on_every_range_of_a_long_buffer() {
    // Longer than the native eight-byte step, with every byte value present.
    native(
        r#"
mut data = std.bytes.with_capacity(300)?
for n in range(300):
    data.push(u8((n * 7) % 256))?
set = std.bytes.from_list(&[0u8, 255u8, 128u8, 44u8, 45u8]?)?
mut wrong = 0
for start in range(0, 300, 13):
    for stop in range(start, 300, 17):
        mut first = -1
        mut inside = -1
        mut outside = -1
        mut total = 0
        for index in range(start, stop):
            value = data.get(index)
            member = value == 0u8 or value == 255u8 or value == 128u8 or value == 44u8 or value == 45u8
            if value == 44u8:
                total += 1
                if first < 0:
                    first = index
            if member and inside < 0:
                inside = index
            if not member and outside < 0:
                outside = index
        match data.find(44u8, start, stop):
            case Some(index):
                if index != first:
                    wrong += 1
            case Nothing:
                if first >= 0:
                    wrong += 1
        match data.find_in(&set, start, stop):
            case Some(index):
                if index != inside:
                    wrong += 1
            case Nothing:
                if inside >= 0:
                    wrong += 1
        match data.find_not_in(&set, start, stop):
            case Some(index):
                if index != outside:
                    wrong += 1
            case Nothing:
                if outside >= 0:
                    wrong += 1
        if data.count(44u8, start, stop) != total:
            wrong += 1
print(wrong, data.count(44u8, 0, 300), data.count(1u8, 0, 0))?
"#,
        "0 1 0",
    );
}

#[test]
fn ranges_are_compared_with_bytes_and_text_without_copying() {
    native(
        r#"
data = std.bytes.from_text("true,false,né")?
word = std.bytes.from_text("xfalsey")?
print(data.matches(5, &word[1:6]), data.matches(4, &word[1:6]), data.matches(5, &word[1:7]))?
print(data.matches(0, &word[3:3]), data.matches(data.len(), &word[3:3]))?
print(data.matches(11, &word[1:6]), data.matches(data.len(), &word[1:2]), data.matches(0, &data))?
print(data.matches_text(0, "true"), data.matches_text(0, "true,"), data.matches_text(1, "true"))?
print(data.matches_text(11, "né"), data.matches_text(11, "néx"), data.matches_text(data.len(), ""))?
print(data.matches_text(data.len(), "x"))?
"#,
        "True False False\nTrue True\nFalse False True\nTrue True False\nTrue False True\nFalse",
    );
}

#[test]
fn runs_stop_at_the_first_non_ascii_or_invalid_byte() {
    native(
        r#"
mut data = std.bytes.from_text("plain text, then né and 日本")?
count = data.len()
print(count, data.ascii_run(0, count), data.ascii_run(18, count), data.ascii_run(19, count))?
print(data.ascii_run(5, 9), data.ascii_run(count, count))?
print(data.utf8_run(0, count), data.utf8_run(0, 18), data.utf8_run(0, 19), data.utf8_run(18, count))?
print(data.utf8_run(19, count), data.utf8_run(0, count - 1))?
data.set(3, 255u8)
print(data.utf8_run(0, count), data.utf8_run(4, count), data.ascii_run(0, count))?
"#,
        "31 18 18 19\n9 31\n31 18 18 31\n19 28\n3 31 3",
    );
}

#[test]
fn scans_reject_ranges_outside_the_buffer() {
    native(
        r#"
data = std.bytes.from_text("abcd")?
chars = std.bytes.from_text("b")?
print(data.matches(0, &chars[:2]), data.matches(0, &chars[1:0]))?
"#,
        "False True",
    );
    traps(
        "data = std.bytes.from_text(\"abcd\")?\nchars = std.bytes.from_text(\"b\")?",
        &[
            (
                "print(str.repr(data.find(98u8, -1, 2))?)?",
                "Bytes.find: start..stop is outside 0..=len()",
            ),
            (
                "print(str.repr(data.find(98u8, 3, 2))?)?",
                "Bytes.find: start..stop is outside 0..=len()",
            ),
            (
                "print(str.repr(data.find_in(&chars, 0, 5))?)?",
                "Bytes.find_in: start..stop is outside 0..=len()",
            ),
            (
                "print(str.repr(data.find_not_in(&chars, 5, 5))?)?",
                "Bytes.find_not_in: start..stop is outside 0..=len()",
            ),
            (
                "print(str.repr(data.find_bytes(&chars, 2, 1))?)?",
                "Bytes.find_bytes: start..stop is outside 0..=len()",
            ),
            (
                "print(data.count(98u8, 0, 5))?",
                "Bytes.count: start..stop is outside 0..=len()",
            ),
            (
                "print(data.ascii_run(-1, 0))?",
                "Bytes.ascii_run: start..stop is outside 0..=len()",
            ),
            (
                "print(data.utf8_run(4, 5))?",
                "Bytes.utf8_run: start..stop is outside 0..=len()",
            ),
            (
                "print(data.matches(-1, &chars[:1]))?",
                "Bytes.matches: offset is outside 0..=len()",
            ),
            (
                "print(data.matches(5, &chars[:0]))?",
                "Bytes.matches: offset is outside 0..=len()",
            ),
            (
                "print(data.matches_text(-1, \"a\"))?",
                "Bytes.matches_text: offset is outside 0..=len()",
            ),
            (
                "print(data.matches_text(5, \"\"))?",
                "Bytes.matches_text: offset is outside 0..=len()",
            ),
        ],
    );
}

// Issue #633: wrapping native storage as `Bytes` is a std-only intrinsic, so
// user code cannot turn a raw handle into a buffer that bypasses `Bytes`.
#[test]
fn adopting_native_storage_is_reserved_for_std() {
    let error = rejected(&program(
        "storage = __bytes_new(4)?\ndata = __bytes_adopt(storage)\n",
    ));
    assert!(
        error.contains("`__bytes_adopt` is reserved for the standard library"),
        "{error}"
    );
}

// Issue #632: `__trap` reports a std argument-contract violation at the
// caller; user code reports its own failures with `Result`.
#[test]
fn trap_intrinsic_is_reserved_for_std() {
    let error = rejected(&program("__trap(\"no\")\n"));
    assert!(
        error.contains("`__trap` is reserved for the standard library"),
        "{error}"
    );
}

// Issue #633: only std code may pass a `Bytes` buffer for a `ByteStorage`
// operand that is not a read-only source; user calls behave as before.
#[test]
fn user_intrinsic_calls_do_not_take_buffers_for_storage() {
    for body in [
        "data = std.bytes.from_text(\"abc\")?\nprint(__bytes_len(data))?\n",
        "mut data = std.bytes.from_text(\"abc\")?\nprint(__io_stdin_read(data, 0, 3))?\n",
    ] {
        let error = rejected(&program(body));
        assert!(
            error.contains("expected ByteStorage, got std.bytes.Bytes"),
            "{error}"
        );
    }
}

#[test]
fn literal_predicates_cover_all_bytes_and_keep_dynamic_scans() {
    let source = r#"
def scan(data: &[u8], set: &[u8]) -> Result[(), IoError]:
    print(__bytes_find_in(data, b"\xff\x00aba", 1u8), __bytes_find_in(data, b"\xff\x00aba", 0u8), __bytes_find_in(data, b"", 0u8))?
    print(__bytes_find_in(data, set, 1u8), __bytes_find_in(data, b"ab", 1u8))?
    Ok(())

def main() -> Result[(), IoError]:
    scan(b"\xffa\x00b\x80", b"\xff\x00aba")?
    scan(b"\x80\xff", b"\xff\x00aba")?
    scan(b"", b"\xff\x00aba")
"#;
    assert_eq!(output(source), "0 4 0\n0 1\n1 0 0\n1 -1\n-1 -1 -1\n-1 -1");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("main.plenty"), source).unwrap();
    let dump = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"))
        .current_dir(dir.path())
        .env("PLENTY_CACHE", "off")
        .args([
            "--dump",
            "clif-opt",
            "--dump-filter",
            "scan",
            "main.plenty",
            "-o",
            "-",
        ])
        .output()
        .unwrap();
    assert!(dump.status.success(), "{dump:?}");
    let clif = String::from_utf8(dump.stdout).unwrap();
    assert_eq!(clif.matches("plenty_bytes_find_table").count(), 3, "{clif}");
    assert_eq!(clif.matches("plenty_op_231").count(), 2, "{clif}");
}

#[test]
fn literal_predicates_respect_subview_bounds_for_every_byte() {
    native(
        r#"
mut data = std.bytes.with_capacity(256)?
for value in range(256):
    data.push(u8(value))?
for value in range(256):
    span = &data[value:value + 1]
    member = value == 0 or value == 127 or value == 128 or value == 255
    if __bytes_find_in(span, b"\x00\x7f\x80\xff\x00", 1u8) != (0 if member else -1):
        print("member", value)?
    if __bytes_find_in(span, b"\x00\x7f\x80\xff\x00", 0u8) != (-1 if member else 0):
        print("non-member", value)?
print(__bytes_find_in(&data[250:256], b"\x00\x7f\x80\xff\x00", 1u8))?
"#,
        "5",
    );
}
