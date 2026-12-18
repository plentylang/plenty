//! Shell-word parsing and POSIX quoting without a shell in the implementation.
mod support;

use std::process::Command;

fn literal(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn program(body: &str) -> String {
    format!(
        "import std.shlex\nfrom std.shlex import ShlexError\ndef main() -> Result[(), ShlexError | AllocError | IoError]:\n{}    Ok(())\n",
        body.lines()
            .map(|line| format!("    {line}\n"))
            .collect::<String>()
    )
}

#[test]
fn quotes_escapes_whitespace_and_literal_shell_syntax() {
    let cases: &[(&str, &[&str])] = &[
        ("", &[]),
        (" \t\r\n", &[]),
        ("a '' \"\" b", &["a", "", "", "b"]),
        ("a' b'\" c\"d", &["a b cd"]),
        (r"a\ b \# \\", &["a b", "#", "\\"]),
        ("'a\\b\nc'", &["a\\b\nc"]),
        ("\"a\\$b\\`c\\\"d\\\\e\\q\"", &["a$b`c\"d\\e\\q"]),
        ("a\\\nb \\\n c \"d\\\ne\"", &["ab", "c", "de"]),
        ("\\\n", &[]),
        ("é🙂 'two words'\u{a0}end", &["é🙂", "two words\u{a0}end"]),
        (
            "$HOME *.txt a|b x;y $(id) ~ #literal",
            &["$HOME", "*.txt", "a|b", "x;y", "$(id)", "~", "#literal"],
        ),
    ];
    let mut body = String::new();
    for (n, (input, expected)) in cases.iter().enumerate() {
        let expected = expected
            .iter()
            .map(|x| literal(x))
            .collect::<Vec<_>>()
            .join(", ");
        body.push_str(&format!(
            "expected{n}: list[str] = [{expected}]?\nprint(std.shlex.split({})? == expected{n})?\n",
            literal(input),
        ));
    }
    assert_eq!(
        support::run_file_stdout(&program(&body)),
        vec!["True"; cases.len()].join("\n")
    );
}

#[test]
fn comments_are_opt_in_and_start_only_between_words() {
    let source = program(
        r##"
print(std.shlex.split("a # ignored\nb", comments=True)? == ["a", "b"]?)?
print(std.shlex.split("a#b '#' \\# ''#x", True)? == ["a#b", "#", "#", "#x"]?)?
print(std.shlex.split("# ignored 'unterminated \\\nnext", True)? == ["next"]?)?
print(std.shlex.split("a # b")? == ["a", "#", "b"]?)?
"##,
    );
    assert_eq!(support::run_file_stdout(&source), "True\nTrue\nTrue\nTrue");
}

#[test]
fn malformed_input_has_scalar_positions_and_no_partial_result() {
    let source = program(
        r##"
print(str.repr(std.shlex.split("é 'unfinished"))?)?
print(str.repr(std.shlex.split("a \"unfinished"))?)?
print(str.repr(std.shlex.split("é \\"))?)?
print(str.repr(std.shlex.split("é\0"))?)?
print(str.repr(std.shlex.quote("é\0"))?)?
print(str.repr(std.shlex.split("#\0", True))?)?
"##,
    );
    let output = support::run_file_stdout(&source);
    for (line, expected) in output.lines().zip([
        "UnclosedQuote(2)",
        "UnclosedQuote(2)",
        "TrailingEscape(2)",
        "Nul(1)",
        "Nul(1)",
        "Nul(1)",
    ]) {
        assert!(line.contains(expected), "{line}");
    }
    assert_eq!(output.lines().count(), 6);
}

#[test]
fn quote_roundtrips_arbitrary_text_through_parser_and_real_posix_shell() {
    let source = r#"import std.env
import std.shlex
def main() -> Result[(), IoError | AllocError | std.shlex.ShlexError]:
    input = std.env.get("PLENTY_SHLEX_INPUT")?.unwrap_or("")
    quoted = std.shlex.quote(input)?
    words = std.shlex.split(quoted)?
    if len(words) != 1 or words[0] != input:
        return Err(std.shlex.ShlexError.Nul(-1))
    print(quoted)?
    Ok(())
"#;
    let (_dir, executable) = support::build_file(source);
    let controls: String = (1..=127u8).map(char::from).collect();
    for input in [
        "",
        "simple/word-1.txt",
        "a'b",
        "two words",
        "$(printf BAD); `id` $HOME * ? [x]",
        "\n\t\r\\\"'",
        "é🙂\u{a0}",
        &controls,
    ] {
        let result = Command::new(&executable)
            .env("PLENTY_SHLEX_INPUT", input)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let quoted = String::from_utf8(result.stdout).unwrap();
        let quoted = quoted.strip_suffix('\n').unwrap();
        let shell = Command::new("/bin/sh")
            .args(["-c", &format!("printf '%s' {quoted}")])
            .output()
            .unwrap();
        assert!(
            shell.status.success(),
            "{}",
            String::from_utf8_lossy(&shell.stderr)
        );
        assert_eq!(shell.stdout, input.as_bytes(), "{quoted}");
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocation_failure_cleans_partial_words_and_quoted_text() {
    let mut body = String::new();
    for budget in 0..24 {
        body.push_str(&format!(
            r#"
print("__test_fail_allocations_after_{budget}__")?
split{budget} = std.shlex.split("firstword 'second very long argument for allocation' third")
print("__test_restore_allocations__")?
print(str.repr(split{budget})?)?
print("__test_fail_allocations_after_{budget}__")?
quote{budget} = std.shlex.quote("a long shell argument with 'apostrophes' and spaces")
print("__test_restore_allocations__")?
print(str.repr(quote{budget})?)?
"#
        ));
    }
    let output = support::run_file_stdout(&program(&body));
    assert_eq!(output.lines().count(), 48);
    assert!(output.contains("OutOfMemory"));
    assert!(output.contains(".Ok("));
    // Allocation failure is the domain error's variant, not a separate
    // `AllocError` alternative (B92 rule 5).
    for line in output.lines() {
        assert!(
            line.contains(".Ok(")
                || line.contains(
                    "ShlexError].Err(std.shlex.ShlexError.Allocation(AllocError.OutOfMemory))"
                ),
            "{line}"
        );
    }
}

#[test]
fn shell_word_operations_accept_borrowed_ranges() {
    assert_eq!(
        support::run_file_stdout(&program(
            r#"
source = "!one 'café 🙂'!"
print(std.shlex.split(&source[1:-1])? == ["one", "café 🙂"]?)?
safe = "!café!"
print(std.shlex.quote(&safe[1:-1])? == "'café'")?
plain = "!file.txt!"
print(std.shlex.quote(&plain[1:-1])? == "file.txt")?
print(std.shlex.split(&plain[1:1])? == list[str]().unwrap())?
"#
        )),
        "True\nTrue\nTrue\nTrue"
    );
}

#[test]
fn selected_storage_preserves_errors_and_releases_partial_words_and_quotes() {
    let source = r#"
from std.shlex import ShlexError, split_in, quote_in

def main() -> Result[(), IoError | ShlexError]:
    for n in range(24):
        out = budget("split", n, AllocError.CapacityOverflow)
        match split_in(&out, "firstword 'second very long argument' third"):
            case Err(ShlexError.Allocation(AllocError.CapacityOverflow)):
                pass
            case Ok(words):
                print(words)?
                break
            case _:
                print("wrong error")?
    for n in range(6):
        out = budget("quote", n)
        match quote_in(&out, "long 'argument'"):
            case Err(ShlexError.Allocation(AllocError.OutOfMemory)):
                pass
            case Ok(word):
                print(word)?
                break
            case _:
                print("wrong error")?
    none = budget("none", 0)
    match quote_in(&none, "é\0"):
        case Err(ShlexError.Nul(at)):
            print(at)?
        case _:
            print("expected Nul")?
    print(quote_in(&none, "plain")?, quote_in(&none, "longplain").is_err())?
    drop(none)
    late = budget("late", 32)
    source = "!longfirst é 'unfinished!"
    match split_in(&late, &source[1:-1]):
        case Err(ShlexError.UnclosedQuote(at)):
            print(at)?
        case _:
            print("expected UnclosedQuote")?
    drop(late)
    Ok(())
"#;
    let mut expected = String::new();
    for n in 0..11 {
        expected.push_str(&format!("refused split\nsplit 0 {n}\n"));
    }
    expected.push_str("[\"firstword\", \"second very long argument\", \"third\"]\nsplit 0 11\n");
    for n in 0..3 {
        expected.push_str(&format!("refused quote\nquote 0 {n}\n"));
    }
    expected.push_str(
        r#"'long '"'"'argument'"'"''
quote 0 3
1
refused none
plain True
none 0 0
12
late 23 9
"#,
    );
    super::test_std_alloc::assert_stdout(
        &format!("{}{source}", super::test_std_alloc_set_algebra::POLICY),
        &expected,
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn selected_words_quotes_and_growth_need_no_ordinary_storage() {
    super::test_std_alloc::assert_stdout(
        r#"import std.alloc as alloc
import std.shlex as shlex

pub class Pool:
    blocks: list[alloc.ByteBlock]
    pub def allocate(self: &mut Pool, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        self.blocks.pop().ok_or(AllocError.OutOfMemory)
    pub def release(self: &mut Pool, block: alloc.ByteBlock) -> ():
        self.blocks.append(block).unwrap()

def main() -> Result[(), IoError | AllocError | shlex.ShlexError]:
    root = alloc.system()
    layout = alloc.layout(2048, 64).unwrap()
    mut blocks = list[alloc.ByteBlock]()?
    for _ in range(24):
        blocks.append(root.block(&layout)?)?
    out = alloc.allocator(&root, Pool(blocks)).unwrap()
    line = "!one 'café 🙂' '' # skip\nlast\\ word!"
    arg = "!O'Brien 🙂!"
    safe = "!simple-file.txt!"
    print("__test_fail_allocations_after_0__")?
    print("__test_begin_no_allocations__")?
    mut words = shlex.split_in(&out, &line[1:-1], comments=True)?
    quoted = shlex.quote_in(&out, &arg[1:-1])?
    parsed = shlex.split_in(&out, &quoted)?
    plain = shlex.quote_in(&out, &safe[1:-1])?
    drop(out)
    words.reserve(32)?
    print("__test_end_no_allocations__")?
    print("__test_restore_allocations__")?
    print(words, parsed, plain)?
    Ok(())
"#,
        concat!(
            "__test_fail_allocations_after_0__\n__test_begin_no_allocations__\n",
            "__test_end_no_allocations__\n__test_restore_allocations__\n",
            "[\"one\", \"café 🙂\", \"\", \"last word\"] [\"O'Brien 🙂\"] simple-file.txt\n"
        ),
    );
}

#[test]
fn ordinary_calls_allow_actors_and_selected_calls_observe_provider_locks() {
    super::test_std_alloc::assert_stdout(
        r#"import std.actor as actors
import std.shlex as shlex
def main() -> Result[(), IoError | shlex.ShlexError]:
    quoted = shlex.quote("two words")?
    print(actors.heaps_live(), shlex.split(&quoted)?)?
    Ok(())
"#,
        "0 [\"two words\"]\n",
    );
    for call in [
        r#"shlex.split_in(out, "two words")"#,
        r#"shlex.quote_in(out, "two words")"#,
    ] {
        super::test_std_alloc_slice_clist::check_provider_join(
            &format!(
                r#"import std.shlex as shlex
def work(out: &alloc.Allocator) -> ():
    drop({call})"#
            ),
            "with spawn(work, &out).drop_job().unwrap() as task:\n        with guard.lock():\n            task.join()",
            "\"ordinary\"",
            true,
            Some("worker can lock a `Mutex[i64]`"),
        );
    }
}
