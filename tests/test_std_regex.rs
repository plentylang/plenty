//! `std.regex`: a Pike VM in Plenty, checked against the `regex` crate on a
//! shared syntax subset, plus syntax errors, limits, linear-time bounds,
//! bytes input, worker threads, and allocation failure.
mod support;
use support::build_file as build;

const HEADER: &str = r#"import std.bytes
import std.regex
from std.bytes import Bytes
from std.regex import Regex, RegexError, Limits, Limit, Match

def span(start: i64, end: i64) -> Result[str, AllocError | IoError]:
    parts = [str.repr(start)?, str.repr(end)?]?
    Ok("-".join(parts)?)

def spans(found: &list[Match]) -> Result[str, AllocError | IoError]:
    mut parts = list[str].new()?
    for index in range(len(found)):
        parts.append(span(found[index].start, found[index].end)?)?
    Ok(",".join(parts)?)

# Existence, every match, then the groups of the first match.
def report(regex: &Regex, text: &str) -> Result[str, AllocError | IoError | std.regex.RegexError]:
    found = regex.find_all(text, 1000)?
    mut groups = list[str].new()?
    match regex.capture_spans(text)?:
        case Some(caps):
            for index in range(caps.len()):
                match caps.get(index):
                    case Some(item):
                        groups.append(span(item.start, item.end)?)?
                    case Nothing:
                        groups.append("_")?
        case Nothing:
            groups.append("none")?
    parts = [str.repr(regex.is_match(text)?)?, spans(&found)?, " ".join(groups)?]?
    Ok(" | ".join(parts)?)

def check(pattern: &str, text: &str) -> Result[str, AllocError | IoError | std.regex.RegexError]:
    limits = std.regex.limits()
    match std.regex.compile(pattern, &limits):
        case Ok(regex):
            report(&regex, text)
        case Err(error):
            Ok(str.repr(error)?)

def shown[T](result: Result[T, RegexError]) -> Result[str, AllocError | IoError]:
    match result:
        case Ok(_):
            Ok("ok")
        case Err(error):
            Ok(str.repr(error)?)

def repeated(text: &str, count: i64) -> Result[str, AllocError | IoError]:
    mut parts = list[str].new()?
    for _ in range(count):
        parts.append(copy(text)?)?
    Ok("".join(parts)?)
"#;

fn program(body: &str) -> String {
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    format!(
        "{HEADER}def main() -> Result[(), AllocError | IoError | std.regex.RegexError | std.bytes.BytesError | RangeError | OverflowError[i64]]:\n{body}    Ok(())\n"
    )
}

fn output(source: &str) -> String {
    let (_dir, executable) = build(source);
    run_output(&executable, &[], source)
}

/// Runs a built program with `args` and returns its stdout without test
/// markers. `source` only labels a failure.
fn run_output(executable: &std::path::Path, args: &[&str], source: &str) -> String {
    let output = std::process::Command::new(executable)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}\n{source}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("std.regex.RegexError.", "")
        .replace("std.regex.SyntaxError", "SyntaxError")
        .replace("std.regex.Limit.", "")
}

fn native(body: &str, expected: &str) {
    assert_eq!(
        output(&program(body)),
        expected.trim_matches('\n'),
        "{body}"
    );
}

/// A Plenty string literal.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Patterns with the `regex` crate spelling where it differs: Perl classes
/// and word boundaries are ASCII-only here, and properties use other names.
const PATTERNS: &[(&str, &str)] = &[
    ("a", ""),
    ("abc", ""),
    ("", ""),
    ("a|ab", ""),
    ("ab|a", ""),
    ("a*", ""),
    ("a+", ""),
    ("a?", ""),
    ("a*?", ""),
    ("a+?", ""),
    ("a??", ""),
    ("a{2}", ""),
    ("a{2,}", ""),
    ("a{2,3}", ""),
    ("a{2,3}?", ""),
    ("a{0}b", ""),
    ("x*", ""),
    ("(a)(b)?", ""),
    ("(a|b)*c", ""),
    ("(a*)*", ""),
    ("(a*)+b", ""),
    ("(a|ab)(c|bcd)(d*)", ""),
    ("((a)|(b))+", ""),
    ("(a+)(b+)?", ""),
    ("(?:ab)+", ""),
    ("(?:a|b)*?b", ""),
    ("(a?){3}a{3}", ""),
    ("^a", ""),
    ("a$", ""),
    ("^$", ""),
    ("^", ""),
    ("$", ""),
    ("(?m)^a", ""),
    ("(?m)c$", ""),
    ("(?m)^$", ""),
    ("(?m)^\\w+$", "(?m)^[0-9A-Za-z_]+$"),
    (".", ""),
    (".+", ""),
    ("(?s).+", ""),
    ("(?s)a.b", ""),
    ("..", ""),
    ("[a-c]+", ""),
    ("[^a-c]+", ""),
    ("[abc-]+", ""),
    ("[-a]", ""),
    ("[\\]x]+", ""),
    ("\\.", ""),
    ("\\x41|\\x{e9}", ""),
    ("[\\t\\n ]+", ""),
    ("(?i)abc", ""),
    ("(?i)σ", ""),
    ("(?i)k", ""),
    ("(?i)[a-z]+", ""),
    ("(?i)[^k]", ""),
    ("(?i:a)b", ""),
    ("a(?i)b", ""),
    ("(?i)a(?-i)b", ""),
    ("(?i)é", ""),
    ("\\d+", "[0-9]+"),
    ("\\w+", "[0-9A-Za-z_]+"),
    ("\\s+", "[\\t\\n\\x0B\\x0C\\r ]+"),
    ("\\D+", "[^0-9]+"),
    ("\\W+", "[^0-9A-Za-z_]+"),
    ("[\\d_]+", "[0-9_]+"),
    ("\\bfoo\\b", "(?-u:\\b)foo(?-u:\\b)"),
    ("\\Bo\\B", "(?-u:\\B)o(?-u:\\B)"),
    ("\\b", "(?-u:\\b)"),
    ("\\Afoo", ""),
    ("foo\\z", ""),
    ("(?P<word>[a-z]+)=(?P<num>[0-9]+)", ""),
    ("(?<x>a)|(?<y>b)", ""),
    ("(a)|b", ""),
    ("\\p{Lowercase}+", ""),
    ("\\p{Uppercase}+", ""),
    ("\\P{Alphabetic}+", ""),
    ("\\p{Numeric}", "\\p{N}"),
    ("[\\p{Uppercase}0-9]+", ""),
    ("\\p{White_Space}+", ""),
    ("\\p{Mark}", "\\p{M}"),
    ("\\p{Control}", "\\p{Cc}"),
    ("\\p{Any}", ""),
    ("é+", ""),
    ("[é-ü]+", ""),
    ("ü|é", ""),
    ("agggtaaa|tttaccct", ""),
    ("[cgt]gggtaaa|tttaccc[acg]", ""),
    ("a[act]ggtaaa|tttacc[agt]t", ""),
    ("abxy|cdzw", ""),
    ("ab[cd]", ""),
    ("[a]b[cd]", ""),
    ("(?:ab|cd)+e", ""),
    ("(ab)|(abcd)", ""),
    ("(abcd)|(ab)", ""),
    ("ab(?:cd|)", ""),
    ("ab[^x]*c", ""),
    ("abé|cdü", ""),
    ("(?P<x>ab)|(?P<y>cd)", ""),
    ("(?:|ab)*c", ""),
    ("(?:ab?)*c", ""),
    ("a{0,3}bc", ""),
    (">[^\\n]*\\n|\\n", ""),
    ("aND|caN|Ha[DS]|WaS", ""),
    ("a[NSt]|BY", ""),
    ("<[^>]*>", ""),
    ("a[^z]*z|b+", ""),
    ("ab*?|c+?", ""),
    ("ab*|c+", ""),
    ("(?:|a)b?", ""),
    ("(?:a?|)b", ""),
    ("[^z]*z", ""),
    ("[^z]*?z", ""),
    ("ab|a[^z]*z", ""),
];

const HAYSTACKS: &[&str] = &[
    "",
    "a",
    "ab",
    "abc",
    "aaa",
    "baaab",
    "xaxbxc",
    "foo bar foo",
    "aab abb",
    "AbC abc",
    "x=1 yy=22",
    "line1\nline2\nc\n",
    "\n",
    "café über",
    "ΣσςK k",
    "a.b-c]x",
    "12 ab_3\t!",
    "abcbcd",
    "Ⅻ ٣ 7",
    "e\u{301}\u{7}A",
    "zzabzwcdxyabxycdzw",
    "abababcdabéxcdücdabe",
    "tttacccaagggtaaacgggtaaaagggtaaa",
    "aNDcaNHaDHaSWaSaNBYaSt",
    ">header\nacgt\n>another\n",
    "éabxxxcüababc",
    "abbbb ccc az aaaaaz",
    "<abc><é><><abc",
    "abbbbbbbbbbbbbbbbbbbbb",
    "aéab",
    "abéabc",
    "ab€abc",
    "ab😀abc",
    "abé€😀abcabéabd",
];

fn expected(pattern: &str, text: &str) -> String {
    let regex = regex::Regex::new(pattern).unwrap_or_else(|error| panic!("{pattern}: {error}"));
    let spans = regex
        .find_iter(text)
        .map(|m| format!("{}-{}", m.start(), m.end()))
        .collect::<Vec<_>>()
        .join(",");
    let groups = match regex.captures(text) {
        Some(caps) => (0..caps.len())
            .map(|index| {
                caps.get(index)
                    .map_or("_".to_owned(), |m| format!("{}-{}", m.start(), m.end()))
            })
            .collect::<Vec<_>>()
            .join(" "),
        None => "none".to_owned(),
    };
    format!(
        "{} | {spans} | {groups}",
        if regex.is_match(text) {
            "True"
        } else {
            "False"
        }
    )
}

#[test]
fn matches_agree_with_the_regex_crate() {
    let patterns = PATTERNS
        .iter()
        .map(|(pattern, _)| quoted(pattern))
        .collect::<Vec<_>>()
        .join(", ");
    let haystacks = HAYSTACKS
        .iter()
        .map(|text| quoted(text))
        .collect::<Vec<_>>()
        .join(", ");
    let body = format!(
        "patterns = [{patterns}]?\n\
         haystacks = [{haystacks}]?\n\
         for p in range(len(patterns)):\n\
         \x20   for h in range(len(haystacks)):\n\
         \x20       print(check(&patterns[p], &haystacks[h])?)?\n"
    );
    let actual = output(&program(&body));
    let mut lines = actual.lines();
    let mut failures = Vec::new();
    for (pattern, rust) in PATTERNS {
        let rust = if rust.is_empty() { pattern } else { rust };
        for text in HAYSTACKS {
            let line = lines.next().unwrap_or("<missing>");
            let want = expected(rust, text);
            if line != want {
                failures.push(format!("{pattern:?} on {text:?}: got {line}, want {want}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn bulk_iteration_matches_rust_on_small_haystacks_and_substring_boundaries() {
    let source = program(
        r#"
argv = args()?
pattern = std.regex.compile(&argv[1], &std.regex.limits())?
template = argv[2]
for i in range(3, len(argv)):
    # The enclosing alphanumerics must be invisible to anchors and boundaries.
    wrapped = f"a{argv[i]}b"?
    text = &wrapped[1:-1]
    mut cursor = pattern.cursor()?
    mut singles = list[Match].new()?
    while True:
        match pattern.next_match(text, &mut cursor)?:
            case Some(item):
                singles.append(item)?
            case Nothing:
                break
    all = pattern.find_all(text, 4096)?
    pieces = pattern.split(text, 4096)?
    print(spans(&singles)?, "|", spans(&all)?, "|", "~".join(&pieces)?, "|",
        pattern.replace(text, &template, 8192)?, "|", pattern.replace_all(text, &template, 8192)?)?
"#,
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, &source).unwrap();
    plenty::compile_file_to_executable(&path, &executable, None).unwrap();
    let mut haystacks = vec![String::new()];
    let mut level = vec![String::new()];
    for _ in 0..=3 {
        level = level
            .iter()
            .flat_map(|prefix| ['a', 'b', 'é', '<', '>'].map(|c| format!("{prefix}{c}")))
            .collect();
        haystacks.extend(level.iter().cloned());
    }
    haystacks.extend(["<a><é><>", "aNaStBYa", "a🙂bée\u{301}"].map(str::to_owned));
    haystacks.extend(
        [
            "||a|", "|a||b|", "|||", "|🙂|", "||é||", "<<é>>", "<><a", ">><<", "aNaS", "aNBY", "ad",
        ]
        .map(str::to_owned),
    );
    haystacks.push("é".repeat(40));
    haystacks.push(format!("{}<{}><", "z".repeat(1024), "🙂".repeat(256)));
    haystacks.push("<a><é><>aNBYaSt".repeat(8));

    for (pattern, oracle, template) in [
        ("a[NSt]|BY", "a[NSt]|BY", "[$0]"),
        ("<[^>]*>", "<[^>]*>", "[$0]"),
        ("<[^>]*?>", "<[^>]*?>", "[$0]"),
        ("<[^>]+>", "<[^>]+>", "[$0]"),
        (r"\|[^|][^|]*\|", r"\|[^|][^|]*\|", "[$0]"),
        (r"\|[^|]*\|", r"\|[^|]*\|", "[$0]"),
        ("(a[NSt])|BY", "(a[NSt])|BY", "[$1:$0]"),
        ("^a[NSt]|BY$", "^a[NSt]|BY$", "[$0]"),
        ("a[NSt](?:x|)|BY", "a[NSt](?:x|)|BY", "[$0]"),
        ("<[^x]*>", "<[^x]*>", "[$0]"),
        ("<([^>]*)>", "<([^>]*)>", "[$1:$0]"),
        ("<[^>]{0,2}>", "<[^>]{0,2}>", "[$0]"),
        ("a|ab", "a|ab", "[$0]"),
        ("ab|a", "ab|a", "[$0]"),
        ("", "", "-"),
        ("a*", "a*", "-"),
        ("a*?", "a*?", "-"),
        ("^|$", "^|$", "[$0]"),
        (r"\b", r"(?-u:\b)", "-"),
        ("(?P<item>a)?b", "(?P<item>a)?b", "${item}$$$0"),
        ("(?P<item>é|a)*", "(?P<item>é|a)*", "[${item}]"),
    ] {
        let oracle = regex::Regex::new(oracle).unwrap();
        let args = [pattern, template]
            .into_iter()
            .chain(haystacks.iter().map(String::as_str))
            .collect::<Vec<_>>();
        let actual = run_output(&executable, &args, &source);
        let lines = actual.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), haystacks.len(), "pattern {pattern:?}");
        for (text, actual) in haystacks.iter().zip(lines) {
            let spans = oracle
                .find_iter(text)
                .map(|m| format!("{}-{}", m.start(), m.end()))
                .collect::<Vec<_>>()
                .join(",");
            let split = oracle.split(text).collect::<Vec<_>>().join("~");
            let first = oracle.replace(text, template);
            let all = oracle.replace_all(text, template);
            assert_eq!(
                actual,
                format!("{spans} | {spans} | {split} | {first} | {all}"),
                "pattern {pattern:?}, template {template:?}, haystack {text:?}",
            );
        }
    }
}

#[test]
fn accelerators_preserve_offsets_and_fall_back_with_small_budgets() {
    native(
        r#"
mut bounds = std.regex.limits()
bounds.max_memory = 4000
slow = std.regex.compile("ab|cd|[0-9]x", &bounds)?
fast = std.regex.compile("ab|cd|[0-9]x", &std.regex.limits())?
text = "éabxcdab"
print(spans(&slow.find_all(text, 10)?)?)?
print(spans(&fast.find_all(text, 10)?)?)?
print(fast.find_at(text, 3)?.unwrap().start)?
print(shown(fast.find_at(text, 1))?)?
data = std.bytes.from_bytes(b"\xffab\xc3\xa9cd\x80ab")?
print(spans(&fast.find_all_bytes(&data, 10)?)?)?
print(fast.is_match_bytes(&data)?)?
mut tiny = std.regex.limits()
tiny.max_work = 0
zero = std.regex.compile("ab|cd", &tiny)?
print(shown(zero.find("ab"))?)?
print(shown(zero.is_match("ab"))?)?
filter = std.regex.compile("abx|cdy", &tiny)?
print(shown(filter.capture_spans("abx"))?)?
"#,
        "2-4,5-7,7-9\n2-4,5-7,7-9\n5\nOutOfRange\n1-3,5-7,8-10\nTrue\nLimitExceeded(Work)\nLimitExceeded(Work)\nLimitExceeded(Work)",
    );
}

#[test]
fn dfa_restarts_after_complete_utf8_scalars() {
    // A failed partial match must not hide later matches. Exercise both the
    // native literal-prefix restart and the DFA without a literal prefix.
    native(
        r#"
for pattern in ["ab[cd0-9]", "[a]b[cd0-9]"]?:
    r = std.regex.compile(&pattern, &std.regex.limits())?
    for scalar, width in [("é", 2), ("€", 3), ("😀", 4)]?:
        text = f"ab{scalar}abcab{scalar}abd"?
        first = 2 + width
        second = first + 5 + width
        print(r.is_match(&text)?)?
        m = r.find(&text)?.unwrap()
        c = r.capture_spans(&text)?.unwrap().get(0).unwrap()
        print(m.start == first and m.end == first + 3, c.start == first and c.end == first + 3)?
        later = r.find_at(&text, first + 3)?.unwrap()
        caps = r.capture_spans_at(&text, first + 3)?.unwrap().get(0).unwrap()
        print(later.start == second and later.end == second + 3, caps.start == second)?
        all = r.find_all(&text, 10)?
        print(len(all) == 2 and all[0].start == first and all[1].start == second)?
        mut cursor = r.cursor()?
        a = r.next_match(&text, &mut cursor)?.unwrap()
        b = r.next_match(&text, &mut cursor)?.unwrap()
        print(a.start == first and b.start == second, r.next_match(&text, &mut cursor)?.is_none())?
        print(r.replace_all(&text, "X", 100)? == f"ab{scalar}Xab{scalar}X"?)?
        print("|".join(r.split(&text, 10)?)? == f"ab{scalar}|ab{scalar}|"?)?
        tail = f"ab{scalar}"?
        print(not r.is_match(&tail)?, r.find(&tail)?.is_none())?
        data = std.bytes.from_text(&text)?
        print(r.is_match_bytes(&data)?, r.find_bytes(&data, 0)?.unwrap().start == first)?
variable = std.regex.compile("a+b", &std.regex.limits())?
for text in ["aéab", "a€ab", "a😀ab", "aé€😀ab"]?:
    print(variable.is_match(&text)?, variable.find(&text)?.is_some())?
# Invalid bytes remain independent non-matching units, never scalar widths.
r = std.regex.compile("ab[cd]", &std.regex.limits())?
data = std.bytes.from_bytes(b"ab\xffabcab\xc3abdab\x80abc")?
print(spans(&r.find_all_bytes(&data, 10)?)?, r.is_match_bytes(&data)?)?
"#,
        &format!(
            "{}{}3-6,9-12,15-18 True",
            "True\nTrue True\nTrue True\nTrue\nTrue True\nTrue\nTrue\nTrue True\nTrue True\n"
                .repeat(6),
            "True True\n".repeat(4),
        ),
    );
}

#[test]
fn cached_cursor_rejects_different_patterns_and_search_limits() {
    native(
        r#"
bounds = std.regex.limits()
a = std.regex.compile("ab|cd", &bounds)?
b = std.regex.compile("ef|gh", &bounds)?
mut cursor = a.cursor()?
print(a.next_match("abxef", &mut cursor)?.unwrap().start)?
print(shown(b.next_match("abxef", &mut cursor))?)?
mut small = std.regex.limits()
small.max_work = 1
c = std.regex.compile("ab|cd", &small)?
print(shown(c.next_match("abxef", &mut cursor))?)?
small.max_work = bounds.max_work
small.max_memory = 4000
d = std.regex.compile("ab|cd", &small)?
print(shown(d.next_match("abxef", &mut cursor))?)?
print(a.next_match("abxcd", &mut cursor)?.unwrap().start)?
"#,
        "0\nOutOfRange\nOutOfRange\nOutOfRange\n3",
    );
}

#[test]
fn bulk_work_limits_accumulate_while_cursor_calls_reset() {
    native(
        r#"
mut limits = std.regex.limits()
limits.max_work = 9
tight = std.regex.compile("a", &limits)?
mut failed = tight.cursor()?
print(shown(tight.next_match("aaa", &mut failed))?)?
limits.max_work = 10
mut r = std.regex.compile("a", &limits)?
mut cursor = r.cursor()?
for i in range(3):
    print(r.next_match("aaa", &mut cursor)?.unwrap().start == i)?
print(r.next_match("aaa", &mut cursor)?.is_none())?
print(r.replace("aaa", "x", 3)?)?
limits.max_work = 29
r = std.regex.compile("a", &limits)?
print(shown(r.find_all("aaa", 3))?)?
print(shown(r.split("aaa", 4))?)?
print(shown(r.replace_all("aaa", "x", 3))?)?
limits.max_work = 30
r = std.regex.compile("a", &limits)?
print(spans(&r.find_all("aaa", 3)?)?)?
print(r.split("aaa", 4)? == ["", "", "", ""]?)?
print(r.replace_all("aaa", "x", 3)?)?
print(shown(r.find_all("aaa", 2))?)?
print(shown(r.split("aaa", 3))?)?
print(shown(r.replace_all("aaa", "x", 2))?)?
# Unlike the text search, byte search examines the final position without
# using the text literal prefilter.
limits.max_work = 33
r = std.regex.compile("a", &limits)?
print(shown(r.find_all_bytes(b"aaa", 3))?)?
limits.max_work = 34
r = std.regex.compile("a", &limits)?
print(spans(&r.find_all_bytes(b"aaa", 3)?)?)?
"#,
        r#"
LimitExceeded(Work)
True
True
True
True
xaa
LimitExceeded(Work)
LimitExceeded(Work)
LimitExceeded(Work)
0-1,1-2,2-3
True
xxx
LimitExceeded(Matches)
LimitExceeded(Matches)
LimitExceeded(Output)
LimitExceeded(Work)
0-1,1-2,2-3
"#,
    );
}

#[test]
fn cursor_revalidates_changed_inputs_and_empty_matches_advance_by_decoded_units() {
    native(
        r#"
r = std.regex.compile("", &std.regex.limits())?
mut cursor = r.cursor()?
print(r.next_match("aa", &mut cursor)?.unwrap().start)?
print(r.next_match("aa", &mut cursor)?.unwrap().start)?
print(shown(r.next_match("é", &mut cursor))?)?
print(shown(r.next_match("", &mut cursor))?)?
print(r.next_match("aa", &mut cursor)?.unwrap().start)?
print(r.next_match("aa", &mut cursor)?.is_none())?
data = b"Q\xc3\xa9\xff\xf0\x9f\x99\x82\xe2\x82Z"
view = &data[1:10]
mut byte_cursor = r.cursor()?
mut found = list[Match].new()?
while True:
    match r.next_match_bytes(view, &mut byte_cursor)?:
        case Some(item):
            found.append(item)?
        case Nothing:
            break
print(spans(&found)?)?
print(spans(&r.find_all_bytes(view, 6)?)?)?
"#,
        r#"
0
1
OutOfRange
OutOfRange
2
True
0-0,2-2,3-3,7-7,8-8,9-9
0-0,2-2,3-3,7-7,8-8,9-9
"#,
    );
}

#[test]
fn dfa_cache_exhaustion_falls_back_without_losing_matches() {
    // Every binary suffix occurs, forcing more than 64 reachable subsets.
    // No c occurs until the end, so an existence search must fill the cache.
    let mut text = String::new();
    for bits in 0..256 {
        for bit in (0..8).rev() {
            text.push(if bits & (1 << bit) == 0 { 'a' } else { 'b' });
        }
    }
    let pattern = "[ab]*a[ab]{7}c";
    let body = format!(
        "r = std.regex.compile({}, &std.regex.limits())?\n\
         print(r.is_match({})?)?\n\
         print(r.is_match({})?)?\n",
        quoted(pattern),
        quoted(&text),
        quoted(&format!("{text}aaaaaaaaac")),
    );
    native(&body, "False\nTrue");
}

#[test]
fn syntax_errors_report_the_byte_offset() {
    let cases = [
        "ab)",
        "(ab",
        "a**",
        "a{2}{3}",
        "*a",
        "a|+",
        "{2}",
        "a{3,2}",
        "a{x}",
        "a{2",
        "[]a]",
        "[a",
        "[[:alpha:]]",
        "[z-a]",
        "[\\d-z]",
        "[\\b]",
        "\\1",
        "\\q",
        "\\",
        "\\x4",
        "\\x{110000}",
        "\\x{d800}",
        "\\p{Greek}",
        "\\pL",
        "é(?=a)",
        "(?<!a)",
        "(?P<1x>a)",
        "(?<a>x)(?<a>y)",
        "(?x)a",
        "(?)",
        "(?i-m-s)",
        "(?i",
        "(?",
        "(?-",
    ];
    let body = cases
        .iter()
        .map(|pattern| format!("print(check({}, \"\")?)?\n", quoted(pattern)))
        .collect::<String>();
    let expected = r#"
Syntax(SyntaxError(offset=2, message="unopened group"))
Syntax(SyntaxError(offset=0, message="unclosed group"))
Syntax(SyntaxError(offset=2, message="repetition of a repetition; use a group"))
Syntax(SyntaxError(offset=4, message="repetition of a repetition; use a group"))
Syntax(SyntaxError(offset=0, message="repetition operator missing expression"))
Syntax(SyntaxError(offset=2, message="repetition operator missing expression"))
Syntax(SyntaxError(offset=0, message="repetition operator missing expression"))
Syntax(SyntaxError(offset=1, message="invalid repetition; the minimum exceeds the maximum"))
Syntax(SyntaxError(offset=1, message="invalid repetition; expected `{n}`, `{n,}`, or `{n,m}`"))
Syntax(SyntaxError(offset=1, message="invalid repetition; expected `{n}`, `{n,}`, or `{n,m}`"))
Syntax(SyntaxError(offset=1, message="empty class; write a literal `]` as `\\]`"))
Syntax(SyntaxError(offset=0, message="unclosed class"))
Syntax(SyntaxError(offset=1, message="nested class; write a literal `[` as `\\[`"))
Syntax(SyntaxError(offset=1, message="invalid range; the start exceeds the end"))
Syntax(SyntaxError(offset=3, message="invalid range; a range joins two scalars"))
Syntax(SyntaxError(offset=1, message="assertion inside a class"))
Syntax(SyntaxError(offset=0, message="backreferences are not supported"))
Syntax(SyntaxError(offset=0, message="unknown escape"))
Syntax(SyntaxError(offset=0, message="incomplete escape"))
Syntax(SyntaxError(offset=0, message="invalid hexadecimal escape; expected `\\xHH` or `\\x{H...}`"))
Syntax(SyntaxError(offset=0, message="escape is not a Unicode scalar value"))
Syntax(SyntaxError(offset=0, message="escape is not a Unicode scalar value"))
Syntax(SyntaxError(offset=0, message="unknown property; expected Alphabetic, Lowercase, Uppercase, White_Space, Numeric, Control, Mark, ASCII, or Any"))
Syntax(SyntaxError(offset=0, message="expected `{` after `\\p` or `\\P`"))
Syntax(SyntaxError(offset=2, message="look-around is not supported"))
Syntax(SyntaxError(offset=0, message="look-around is not supported"))
Syntax(SyntaxError(offset=0, message="invalid group name; expected `[A-Za-z_][A-Za-z0-9_]*`"))
Syntax(SyntaxError(offset=7, message="duplicate group name"))
Syntax(SyntaxError(offset=0, message="unknown flag; expected `i`, `m`, or `s`"))
Syntax(SyntaxError(offset=0, message="empty flag group"))
Syntax(SyntaxError(offset=0, message="repeated `-` in flags"))
Syntax(SyntaxError(offset=0, message="unclosed group"))
Syntax(SyntaxError(offset=0, message="unclosed group"))
Syntax(SyntaxError(offset=0, message="unclosed group"))
"#;
    native(&body, expected);
}

#[test]
fn captures_names_and_replacement_templates() {
    native(
        r#"
limits = std.regex.limits()
date = std.regex.compile("(?P<year>\\d{4})-(?P<month>\\d{2})(-(?P<day>\\d{2}))?", &limits)?
text = "from 2024-05 to 1999-12-31"
print(date.group_count(), date.group_index("month"), date.group_index("nope"))?
caps = date.capture_spans(text)?.unwrap()
print(caps.len(), caps.name("year").unwrap().text(text)?, caps.name("day").is_some())?
later = date.capture_spans_at(text, 8)?.unwrap()
print(later.name("day").unwrap().text(text)?, later.get(3).unwrap().text(text)?, later.get(9).is_some())?
print(date.replace(text, "${day}.${month}.$1", 100)?)?
print(date.replace_all(text, "<$0>$$${2}0", 100)?)?
print(shown(date.replace_all(text, "${month", 100))?)?
print(shown(date.replace_all(text, "$month", 100))?)?
print(shown(date.replace_all(text, "${week}", 100))?)?
print(shown(date.replace_all(text, "$5", 100))?)?
print(shown(date.replace_all(text, "$0$0", 42))?)?
print(date.replace_all(text, "$0$0", 43)?)?
words = std.regex.compile("\\s*,\\s*", &limits)?
parts = words.split("a , b,,c ,", 10)?
print(len(parts), "|".join(parts)?)?
print(shown(words.split("a,b,c", 2))?)?
print(len(words.split("", 1)?))?
empty = std.regex.compile("", &limits)?
print(empty.replace_all("añb", "-", 100)?)?
print("|".join(empty.split("añ", 10)?)?)?
word = std.regex.compile("(?P<word>é)x", &limits)?
dense = repeated("éx", 128)?
print(word.replace_all(dense, "${word}🙂", 768)? == repeated("é🙂", 128)?)?
print(shown(word.replace_all(dense, "${word}🙂", 767))?)?
"#,
        r#"
5 Option[i64].Some(2) Option[i64].Nothing
5 2024 False
31 -31 False
from .05.2024 to 1999-12-31
from <2024-05>$050 to <1999-12-31>$120
Syntax(SyntaxError(offset=0, message="unclosed `${`"))
Syntax(SyntaxError(offset=0, message="`$` must be followed by a group number, `{name}`, or `$`"))
Syntax(SyntaxError(offset=0, message="unknown group name"))
Syntax(SyntaxError(offset=0, message="unknown group"))
LimitExceeded(Output)
from 2024-052024-05 to 1999-12-311999-12-31
5 a|b||c|
LimitExceeded(Matches)
1
-a-ñ-b-
|a|ñ|
True
LimitExceeded(Output)
"#,
    );
}

#[test]
fn iteration_and_offsets() {
    native(
        r#"
limits = std.regex.limits()
text = "añ aa ñ"
any = std.regex.compile("a*", &limits)?
print(spans(&any.find_all(text, 100)?)?)?
mut cursor = any.cursor()?
mut count = 0
while True:
    match any.next_match(text, &mut cursor)?:
        case Some(item):
            count += 1
        case Nothing:
            break
print(count, any.next_match(text, &mut cursor)?.is_some())?
print(shown(any.find_all(text, 4))?)?
print(shown(any.find_at(text, 2))?)?
print(shown(any.find_at(text, 99))?)?
print(any.find_at(text, 3)?.unwrap().start)?
word = std.regex.compile("\\bñ", &limits)?
print(word.find(text)?.is_some())?
other = std.regex.compile("b", &limits)?
mut foreign = other.cursor()?
print(shown(any.next_match(text, &mut foreign))?)?
m = any.find_at(text, 4)?.unwrap()
print(m.start, m.end, m.len()?, m.is_empty(), m.text(text)?)?
print(shown(Match(1, 2).text(text))?)?
print(shown(Match(0, 99).text(text))?)?
print(any.instructions() > 0)?
"#,
        r#"
0-1,3-3,4-6,7-7,9-9
5 False
LimitExceeded(Matches)
OutOfRange
OutOfRange
3
True
OutOfRange
4 6 2 False aa
OutOfRange
OutOfRange
True
"#,
    );
}

#[test]
fn unicode_properties_and_case_folding() {
    native(
        r#"
limits = std.regex.limits()
letters = std.regex.compile("\\p{Alphabetic}+", &limits)?
text = "Ωμέγα 42 ٣Ⅻx"
print(spans(&letters.find_all(text, 100)?)?)?
print(spans(&std.regex.compile("\\p{Numeric}+", &limits)?.find_all(text, 100)?)?)?
print(spans(&std.regex.compile("[\\p{Mark}\\p{ASCII}]+", &limits)?.find_all(text, 100)?)?)?
print(spans(&std.regex.compile("\\d+", &limits)?.find_all(text, 100)?)?)?
print(spans(&std.regex.compile("\\w+", &limits)?.find_all(text, 100)?)?)?
folded = std.regex.compile("(?i)ωμ[Έa]", &limits)?
print(folded.find("ΩΜέ")?.is_some(), folded.find("ωμΈ")?.is_some())?
print(std.regex.compile("(?i)ss", &limits)?.is_match("ß")?)?
print(std.regex.compile("(?i)\\x{212A}", &limits)?.is_match("k")?)?
"#,
        r#"
0-10,16-20
11-13,14-19
10-14,19-20
11-13
11-13,19-20
True True
False
True
"#,
    );
}

#[test]
fn bytes_input_decodes_strict_utf8() {
    native(
        r#"
limits = std.regex.limits()
mut data = std.bytes.from_text("aé")?
data.push(255u8)?
data.push(98u8)?
data.push(204u8)?
data.push(129u8)?
data.push(237u8)?
data.push(160u8)?
data.push(128u8)?
print(data.len())?
print(spans(&std.regex.compile(".", &limits)?.find_all_bytes(&data, 100)?)?)?
print(spans(&std.regex.compile("[^a]", &limits)?.find_all_bytes(&data, 100)?)?)?
print(spans(&std.regex.compile("\\p{Mark}", &limits)?.find_all_bytes(&data, 100)?)?)?
print(spans(&std.regex.compile("é\\P{Any}?b", &limits)?.find_all_bytes(&data, 100)?)?)?
e = std.regex.compile("é", &limits)?
print(e.is_match_bytes(&data)?, e.find_bytes(&data, 0)?.unwrap().start, e.find_bytes(&data, 3)?.is_some())?
print(shown(e.find_bytes(&data, 11))?)?
caps = std.regex.compile("(a)(é)", &limits)?.captures_bytes(&data, 0)?.unwrap()
print(caps.get(2).unwrap().bytes(&data)?.len())?
mut cursor = e.cursor()?
print(e.next_match_bytes(&data, &mut cursor)?.unwrap().end)?
"#,
        r#"
10
0-1,1-3,4-5,5-7
1-3,4-5,5-7
5-7

True 1 False
OutOfRange
2
3
"#,
    );
}

#[test]
fn limits_are_enforced() {
    native(
        r#"
base = std.regex.limits()
print(shown(std.regex.compile("abc", &Limits(2, 128, 1000, 100000, 67108864, 100000000)))?)?
print(shown(std.regex.compile("", &Limits(100, 0, 1000, 100000, 67108864, 100000000)))?)?
print(shown(std.regex.compile("a|b", &Limits(100, 0, 1000, 100000, 67108864, 100000000)))?)?
print(shown(std.regex.compile("(a)", &Limits(100, 0, 1000, 100000, 67108864, 100000000)))?)?
print(shown(std.regex.compile("(a)", &Limits(100, 1, 1000, 100000, 67108864, 100000000)))?)?
print(shown(std.regex.compile("((a))", &Limits(100, 1, 1000, 100000, 67108864, 100000000)))?)?
print(shown(std.regex.compile("((a))", &Limits(100, 2, 1000, 100000, 67108864, 100000000)))?)?
print(shown(std.regex.compile("a{1001}", &base))?)?
print(shown(std.regex.compile("a{99999999999999999999}", &base))?)?
print(shown(std.regex.compile("(a{1000}){1000}", &base))?)?
print(shown(std.regex.compile("abcdef", &Limits(100, 128, 1000, 8, 67108864, 100000000)))?)?
print(shown(std.regex.compile("[abc]", &Limits(100, 128, 1000, 2, 67108864, 100000000)))?)?
print(shown(std.regex.compile("(a)(b)(c)", &Limits(100, 128, 1000, 100, 1000, 100000000)))?)?
small = std.regex.compile("a+b", &Limits(100, 128, 1000, 100, 100000, 200))?
print(shown(small.find("aaaaaaaaaab"))?)?
print(shown(small.find(&repeated("a", 100)?))?)?
mut deep = list[str].new()?
for _ in range(1001):
    deep.append("(")?
print(shown(std.regex.compile(&"".join(deep)?, &base))?)?
"#,
        r#"
LimitExceeded(PatternBytes)
ok
ok
LimitExceeded(Nesting)
ok
LimitExceeded(Nesting)
ok
LimitExceeded(Repetition)
LimitExceeded(Repetition)
LimitExceeded(Instructions)
LimitExceeded(Instructions)
LimitExceeded(Instructions)
LimitExceeded(Memory)
ok
LimitExceeded(Work)
LimitExceeded(Nesting)
"#,
    );
}

#[test]
fn a_nesting_limit_above_the_ceiling_traps() {
    support::assert_file_traps(
        &program(
            "drop(std.regex.compile(\"a\", &Limits(100, NonNegative.try_from(1001).unwrap(), 1000, 100, 1000, 100000000)))",
        ),
        "std.regex.compile: max_nesting is above 1000",
    );
}

#[test]
fn negative_limits_are_compile_errors() {
    // Every field is `NonNegative[i64]`, replacing the old `InvalidLimits` case.
    let error = support::check_file_error(&program(
        "drop(std.regex.compile(\"a\", &Limits(-1, 128, 1000, 100, 1000, 100000000)))",
    ));
    assert!(error.contains("cannot be negative"), "{error}");
}

/// Patterns that take exponential time in a backtracking matcher. Here the
/// work per input position is bounded by twice the program size (one set
/// insertion and one step per instruction), so a work limit of
/// `2 * instructions * (n + 1)` always suffices.
#[test]
fn pathological_patterns_run_in_linear_time() {
    let patterns = [
        "(a*)*b",
        "(x+x+)+y",
        "(a|aa)*c",
        "(a?){30}a{30}b",
        "(?:a*)*$x",
        "((a+)+)+!",
    ];
    let mut body = String::from(
        "for size in [10, 1000, 20000]?:\n    text = repeated(\"a\", size)?\n    x = repeated(\"x\", size)?\n",
    );
    for (i, pattern) in patterns.iter().enumerate() {
        body.push_str(&format!(
            "    probe{i} = std.regex.compile({p}, &std.regex.limits())?\n\
             \x20   work{i} = NonNegative.try_from(2 * probe{i}.instructions() * (size + 1))?\n\
             \x20   regex{i} = std.regex.compile({p}, &Limits(65536, 128, 1000, 100000, 67108864, work{i}))?\n\
             \x20   found{i} = regex{i}.find(&text)?.is_some() or regex{i}.find(&x)?.is_some()\n\
             \x20   print(found{i}, regex{i}.is_match(&text)?, regex{i}.capture_spans(&text)?.is_some())?\n",
            p = quoted(pattern)
        ));
    }
    let started = std::time::Instant::now();
    let out = output(&program(&body));
    assert_eq!(out, ["False False False"; 18].join("\n"));
    // 20 000 bytes through six patterns, four searches each.
    assert!(started.elapsed() < std::time::Duration::from_secs(60));
}

#[test]
fn regexes_work_in_worker_threads() {
    let source = format!(
        r#"{HEADER}
def work(text: str) -> Result[(), AllocError | IoError | std.regex.RegexError]:
    regex = std.regex.compile("(?P<w>\\w+) (?P<x>\\w+)", &std.regex.limits())?
    print(regex.replace(&text, "${{x}} ${{w}}", 100)?)?
    Ok(())

def main() -> Result[(), AllocError | IoError | SpawnError[()]]:
    with spawn(work, "thread worker").drop_job()?:
        pass
    Ok(())
"#
    );
    assert_eq!(output(&source), "worker thread");
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocation_failure_is_reported_without_leaks() {
    // Each allocation in compiling and matching fails in turn; every failure
    // is reported, and the exit-time balance check finds no leaks. One
    // program reads its budget marker from argv, so each budget is a run,
    // not a link (issue #409).
    let source = program(
        r#"
argv = args()?
limits = std.regex.limits()
text = "key=value; other=thing"
print(argv[1])?
result = run(&limits, text)
print("__test_restore_allocations__")?
print(result)?
"#,
    )
    .replace(
        "def main()",
        r#"def run(limits: &Limits, text: &str) -> str:
    match std.regex.compile("(?P<k>\\w+)=(?P<v>[a-z]+)", limits):
        case Ok(regex):
            match regex.replace_all(text, "${v}:${k}", 100):
                case Ok(out):
                    match regex.find_all(text, 10):
                        case Ok(found):
                            if len(found) == 2:
                                return out
                            return "wrong"
                        case Err(error):
                            return "find failed"
                case Err(error):
                    return "replace failed"
        case Err(error):
            return "compile failed"

def main()"#,
    );
    let (_dir, executable) = build(&source);
    let mut reported = 0;
    for after in 0..80 {
        let marker = format!("__test_fail_allocations_after_{after}__");
        let out = run_output(&executable, &[&marker], &source);
        if out == "value:key; thing:other" {
            assert!(after > 10, "{after}");
            break;
        }
        assert!(out.ends_with("failed"), "{after}: {out}");
        reported += 1;
    }
    assert!(reported > 10);
}

#[cfg(feature = "runtime-checks")]
#[test]
fn accelerator_allocations_fail_cleanly_and_cursors_search_without_allocating() {
    let source = program(
        r#"
argv = args()?
print(argv[1])?
result = probe(&argv[2])
print("__test_restore_allocations__")?
print(str.repr(result)?)?
"#,
    )
    .replace(
        "def main()",
        r#"def probe(pattern: &str) -> Result[bool, RegexError]:
    regex = std.regex.compile(pattern, &std.regex.limits())?
    mut cursor = regex.cursor()?
    text = ("z".repeat(2048).map_error(RegexError.Allocation)? + "ab<ab>cd<cd>abc_def_abc_def").map_error(RegexError.Allocation)?
    # All native batches, lazy transitions and one-pass searches reuse storage.
    print("__test_fail_allocations_after_0__").unwrap()
    first = regex.next_match(&text, &mut cursor)?
    second = regex.next_match(&text, &mut cursor)?
    Ok(first.is_some() and second.is_some())

def main()"#,
    );
    let (_dir, executable) = build(&source);
    for pattern in ["ab|cd", "<[^>]*>", "<[^>]*?>", "abc|def", "ab|cd|[0-9]x"] {
        let mut succeeded = false;
        for after in 0..512 {
            let marker = format!("__test_fail_allocations_after_{after}__");
            let out = run_output(&executable, &[&marker, pattern], &source);
            if out.ends_with(".Ok(True)") {
                succeeded = true;
                break;
            }
            assert!(out.contains("Allocation("), "{pattern}, {after}: {out}");
        }
        assert!(succeeded, "did not reach a successful search for {pattern}");
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn compile_allocation_failure_is_reported_as_allocation() {
    // Issue #258: the empty bytes buffer allocated last in compile reported
    // its allocation failure as `OutOfRange`. The budget comes from argv, as
    // above.
    let source = program(
        r#"
argv = args()?
limits = std.regex.limits()
print(argv[1])?
result = run(&limits)
print("__test_restore_allocations__")?
print(result)?
"#,
    )
    .replace(
        "def main()",
        r#"def run(limits: &Limits) -> str:
    match std.regex.compile("(?P<k>\\w+)=(?P<v>[a-z]+)", limits):
        case Ok(regex):
            return "compiled"
        case Err(error):
            match error:
                case RegexError.Allocation(cause):
                    return "allocation"
                case _:
                    return "other"

def main()"#,
    );
    let (_dir, executable) = build(&source);
    let mut reported = 0;
    for after in 0..80 {
        let marker = format!("__test_fail_allocations_after_{after}__");
        let out = run_output(&executable, &[&marker], &source);
        if out == "compiled" {
            break;
        }
        assert_eq!(out, "allocation", "{after}");
        reported += 1;
    }
    assert!(reported > 10);
}

/// B90: byte searches take `&[u8]` views; offsets are relative to the view,
/// and `Match.bytes` copies from the same view.
#[test]
fn byte_searches_take_views() {
    native(
        r#"
limits = std.regex.limits()
frame = std.bytes.from_bytes(b"xxab1ab2yy")?
pattern = std.regex.compile("ab[0-9]", &limits)?
print(spans(&pattern.find_all_bytes(&frame[2:8], 10)?)?, pattern.is_match_bytes(b"zab9")?)?
found = pattern.find_bytes(&frame[2:], 1)?.unwrap()
print(span(found.start, found.end)?, found.bytes(&frame[2:])?.to_text()?)?
print(found.bytes(&frame[:3]).is_err())?
"#,
        "0-3,3-6 True\n3-6 ab2\nTrue",
    );
}

fn output_with_optimization(source: &str, optimize: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    let options = plenty::CompileOptions {
        optimize,
        test_hooks: true,
        ..Default::default()
    };
    plenty::compile_file_to_executable_with_options(&path, &executable, None, &options)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    run_output(&executable, &[], source)
}

#[test]
fn regex_representation_helpers_check_repetition_memory_and_output_without_allocating() {
    let library = include_str!("../stdlib/std/regex.plenty");
    let helpers =
        &library[library.find("def repeat_digit(").unwrap()..library.find("def zeros(").unwrap()];
    let source = format!(
        r#"{HEADER}
{helpers}
def capacity(result: Result[(i64, i64, i64), RegexError]) -> bool:
    match result:
        case Err(RegexError.Allocation(AllocError.CapacityOverflow)):
            True
        case _:
            False

def main() -> Result[(), IoError]:
    print("__test_fail_allocations_after_0__")?
    print("__test_begin_no_allocations__")?
    repeat = repeat_digit(922337203685477580, 7, i64.MAX).unwrap() == i64.MAX
    excessive = repeat_digit(922337203685477580, 8, i64.MAX).is_err() and repeat_digit(922337203685477580, 7, 9223372036854775806).is_err()
    slot = capture_slot(4611686018427387903, 1).unwrap() == i64.MAX
    slot_over = capture_slot(4611686018427387904, 0).is_err()
    words = matcher_words(1, 1).unwrap() == 23
    memory = matcher_words(i64.MAX, 1).is_err() and matcher_words(1, i64.MAX).is_err()
    extents = machine_extents(3074457345618258601, 0).unwrap()
    capacities = capacity(machine_extents(3074457345618258602, 0)) and capacity(machine_extents(1, i64.MAX))
    output = output_extent(i64.MAX, 0, i64.MAX).unwrap() == i64.MAX
    too_big = output_extent(i64.MAX, 1, i64.MAX).is_err()
    print("__test_restore_allocations__")?
    print("__test_end_no_allocations__")?
    print(repeat, excessive, slot, slot_over, words, memory)?
    print(extents, capacities, output, too_big)?
    Ok(())
"#
    );
    for optimize in [false, true] {
        assert_eq!(
            output_with_optimization(&source, optimize),
            "True True True True True True\n(6148914691236517202, 0, 9223372036854775807) True True True"
        );
    }
}

#[test]
fn match_length_is_fallible_without_changing_range_validation_or_negative_lengths() {
    let source = program(
        r#"
print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
a = Match(0, i64.MAX).len().unwrap() == i64.MAX
b = Match(0, i64.MIN).len().unwrap() == i64.MIN
c = Match(i64.MAX, 0).len().unwrap() == -9223372036854775807
d = Match(i64.MIN, 0).len().is_err()
e = Match(0, -1).len().unwrap() == -1
f = Match(i64.MIN, i64.MAX).len().is_err()
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(a, b, c, d, e, f)?
print(shown(Match(-1, 0).text(""))?)?
print(shown(Match(1, 0).bytes(b"x"))?)?
regex = std.regex.compile("(a)", &std.regex.limits())?
caps = regex.capture_spans("a")?.unwrap()
print(caps.get(i64.MAX).is_none(), caps.get(i64.MIN).is_none(), caps.get(2).is_none(), caps.get(1).unwrap().len()?)?
"#,
    );
    for optimize in [false, true] {
        assert_eq!(
            output_with_optimization(&source, optimize),
            "True True True True True True\nOutOfRange\nOutOfRange\nTrue True True 1"
        );
    }
}

#[test]
fn maximal_regex_budgets_preserve_protocol_limits_and_error_precedence() {
    let source = program(
        r#"
mut bounds = std.regex.limits()
bounds.max_repeat = NonNegative.try_from(i64.MAX).unwrap()
bounds.max_memory = NonNegative.try_from(i64.MAX).unwrap()
bounds.max_work = NonNegative.try_from(i64.MAX).unwrap()
bounds.max_instructions = 10
print(shown(std.regex.compile("a{9223372036854775807}", &bounds))?)?
print(shown(std.regex.compile("a{9223372036854775808}", &bounds))?)?
print(shown(std.regex.compile("a{999999999999999999999999999999999999}", &bounds))?)?
regex = std.regex.compile("a", &bounds)?
print(regex.replace_all("aba", "z", i64.MAX)?)?
print(shown(regex.split("aba", i64.MIN))?)?
print(shown(regex.replace_all("a", "${999999999999999999999999999999999999x}", i64.MAX))?)?
print(shown(regex.replace_all("a", "${999999999999999999999999999999999999}", i64.MAX))?)?
"#,
    );
    for optimize in [false, true] {
        assert_eq!(
            output_with_optimization(&source, optimize),
            "LimitExceeded(Instructions)\nLimitExceeded(Repetition)\nLimitExceeded(Repetition)\nzbz\nLimitExceeded(Matches)\nSyntax(SyntaxError(offset=0, message=\"invalid group reference\"))\nSyntax(SyntaxError(offset=0, message=\"unknown group\"))"
        );
    }
}

#[test]
fn vm_add_work_budget_checks_before_increment_at_i64_max() {
    let library = include_str!("../stdlib/std/regex.plenty");
    let constants = &library[library.find("const op_char:").unwrap()
        ..library.find("const assert_text_start:").unwrap()];
    let vm = &library[library.find("class Vm:").unwrap()
        ..library
            .find("    # Shift-And over a conservative ASCII prefix.")
            .unwrap()];
    let vm = vm.replace("    _dfa: Dfa\n", "");
    let zeros =
        &library[library.find("def held[").unwrap()..library.find("def integers(").unwrap()];
    let source = format!(
        r#"import std.bytes
from std.bytes import Bytes
from std.regex import RegexError, Limit
{constants}
{zeros}
class Regex:
    _op: list[i64]
    _x: list[i64]
    _y: list[i64]

    def holds(self, kind: i64, at: i64, text: &strview, data: &[u8], textual: bool) -> bool:
        False

{vm}
def work_error(result: Result[(), Limit]) -> bool:
    match result:
        case Err(Limit.Work):
            True
        case _:
            False

def main() -> Result[(), AllocError | IoError | RegexError]:
    program = Regex([op_match]?, [0]?, [0]?)
    mut vm = Vm(1, 0, zeros(2)?, zeros(2)?, zeros(2)?, zeros(0)?, zeros(7)?, zeros(1)?, zeros(1)?, 9223372036854775806, i64.MAX)
    print("__test_fail_allocations_after_0__")?
    print("__test_begin_no_allocations__")?
    success = vm.add(&program, 0, 0, 0, "", b"", False).is_ok()
    exact = vm._work == i64.MAX
    exhausted = work_error(vm.add(&program, 1, 0, 0, "", b"", False))
    unchanged = vm._work == i64.MAX
    # A thread already in set 0 consumes no additional work.
    visited = vm.add(&program, 0, 0, 0, "", b"", False).is_ok()
    print("__test_restore_allocations__")?
    print("__test_end_no_allocations__")?
    print(success, exact, exhausted, unchanged, visited)?
    Ok(())
"#
    );
    for optimize in [false, true] {
        assert_eq!(
            output_with_optimization(&source, optimize),
            "True True True True True"
        );
    }
}

#[test]
fn text_byte_view_borrows_inline_heap_and_substrings() {
    support::assert_stdout(
        r#"
def show(data: &[u8]) -> Result[(), IoError]:
    print(data)?
    Ok(())

def temporary() -> Result[str, AllocError]:
    "é".repeat(4)

def main() -> Result[(), AllocError | IoError]:
    inline = "aé"
    heap = "aé".repeat(4)?
    show(__regex_text_bytes(&inline))?
    show(__regex_text_bytes(&heap))?
    show(__regex_text_bytes(&heap[1:3]))?
    show(__regex_text_bytes(&temporary()?))?
    show(__regex_text_bytes(""))?
    Ok(())
"#,
        "b\"a\\xc3\\xa9\"\nb\"a\\xc3\\xa9a\\xc3\\xa9a\\xc3\\xa9a\\xc3\\xa9\"\nb\"\\xc3\\xa9a\"\nb\"\\xc3\\xa9\\xc3\\xa9\\xc3\\xa9\\xc3\\xa9\"\nb\"\"\n",
    );
}

#[test]
fn text_byte_view_cannot_escape_or_mutate_its_owner() {
    for source in [
        "text = \"abc\"\nv = __regex_text_bytes(&text)",
        "def escape(text: &str) -> &[u8]:\n    __regex_text_bytes(text)",
    ] {
        assert!(support::check_diagnostic(source).contains("view"));
    }
    let error = support::check_diagnostic(
        r#"
def consume(data: &[u8], text: &mut str) -> i64:
    len(data)
mut text = "abc"
n = consume(__regex_text_bytes(&text), &mut text)
"#,
    );
    assert!(error.contains("borrow"), "{error}");
}

#[test]
fn dfa_prefix_skips_charge_every_byte_and_keep_false_candidates() {
    native(
        r#"
mut limits = std.regex.limits()
limits.max_work = 5
r = std.regex.compile("ab|cd|[0-9]x", &limits)?
print(r.is_match("zzzzz")?)?
print(shown(r.is_match("zzzzzz"))?)?
print(r.is_match("ézzz")?)?
print(shown(r.is_match("ézzzz"))?)?
data = std.bytes.from_bytes(b"\xffzzzz")?
print(r.is_match_bytes(&data)?)?
full = std.regex.compile("ab|cd|[0-9]x", &std.regex.limits())?
print(spans(&full.find_all("adcbcdab", 10)?)?)?
"#,
        "False\nLimitExceeded(Work)\nFalse\nLimitExceeded(Work)\nFalse\n4-6,6-8",
    );
}

#[test]
fn direct_span_searches_charge_work_and_preserve_raw_byte_semantics() {
    native(
        r#"
mut limits = std.regex.limits()
limits.max_work = 2
exact = std.regex.compile("a[NSt]|BY", &limits)?
print(spans(&exact.find_all("aN", 10)?)?)?
print(exact.is_match("at")?)?
print(exact.capture_spans("BY")?.unwrap().get(0).unwrap().end)?
print(exact.find("aY")?.is_none())?
print(shown(exact.find("aYa"))?)?
print(shown(exact.find_all("aNBY", 10))?)?

limits.max_work = 4
delimited = std.regex.compile("<[^>]*>", &limits)?
print(spans(&delimited.find_all("<é>", 10)?)?)?
print(delimited.is_match("<é>")?)?
print(delimited.find("<éx")?.is_none())?
print(shown(delimited.find("<éx>"))?)?
print(spans(&delimited.find_all("<><>", 10)?)?)?
print(shown(delimited.find_all("<><>x", 10))?)?

padding = repeated("z", 1100)?
text = f"{padding}<é>"?
limits.max_work = 1103
print(shown(std.regex.compile("<[^>]*>", &limits)?.find(&text))?)?
limits.max_work = 1104
print(std.regex.compile("<[^>]*>", &limits)?.find(&text)?.unwrap().start)?
same = std.regex.compile("[|][^|]+[|]", &std.regex.limits())?
print(same.find("||é|")?.unwrap().start)?
raw_delimited = std.regex.compile("<[^>]*>", &std.regex.limits())?
data = std.bytes.from_bytes(b"<\xff><\xc3\xa9><><\xc3><")?
print(spans(&raw_delimited.find_all_bytes(&data, 10)?)?)?
data_invalid = std.bytes.from_bytes(b"<\xff>")?
print(raw_delimited.is_match_bytes(&data_invalid)?)?
raw_exact = std.regex.compile("a[NSt]|BY", &std.regex.limits())?
literals = std.bytes.from_bytes(b"a\xffN\xf0BYaS\xc3\xa9aY")?
print(spans(&raw_exact.find_all_bytes(&literals, 10)?)?)?
"#,
        concat!(
            "0-2\nTrue\n2\nTrue\nLimitExceeded(Work)\nLimitExceeded(Work)\n",
            "0-4\nTrue\nTrue\nLimitExceeded(Work)\n0-2,2-4\nLimitExceeded(Work)\n",
            "LimitExceeded(Work)\n1100\n1\n3-7,7-9\nFalse\n4-6,6-8",
        ),
    );
}

#[test]
fn prefix_scan_accounts_at_the_maximum_work_counter() {
    let library = include_str!("../stdlib/std/regex.plenty");
    let scan = &library[library.find("def prefix_candidate(").unwrap()
        ..library.find("# A bounded lazy DFA.").unwrap()];
    let source = format!(
        r#"import std.bytes
from std.regex import Limit
class Regex:
    _filter_width: i64
    _filter: list[i64]
    _filter_start: i64
    _filter_accept: i64
    _literals: list[str]
{scan}
def main() -> Result[(), AllocError | IoError | Limit]:
    mut masks = list[i64].new()?
    for _ in range(256):
        masks.append(0)?
    mut program = Regex(1, masks, 1, 1, list[str].new()?)
    print(prefix_candidate(&program, b"zzzzz", 0, 9223372036854775802, i64.MAX)?)?
    print(prefix_candidate(&program, b"zzzzzz", 1, 9223372036854775802, i64.MAX)?)?
    print(prefix_candidate(&program, b"zzzzzz", 0, 9223372036854775802, i64.MAX).is_err())?
    print(prefix_candidate(&program, b"", 0, i64.MAX, i64.MAX)?)?
    mut data = std.bytes.from_bytes(b"z")?
    data.resize(2048, 0u8)?
    program._filter_width = 8
    program._literals = ["abcdefgh", "ijklmnop"]?
    print(prefix_candidate(&program, &data, 0, 9223372036854772721, i64.MAX)?)?
    print(prefix_candidate(&program, &data, 0, 0, 3085).is_err())?
    print(prefix_candidate(&program, &data, 0, 0, 3086)?)?
    Ok(())
"#
    );
    assert_eq!(
        output(&source),
        "(-1, 9223372036854775807)\n(-1, 9223372036854775807)\nTrue\n(-1, 9223372036854775807)\n(-1, 9223372036854775807)\nTrue\n(-1, 3086)"
    );
}

#[test]
fn packed_prefix_paths_agree_with_regex_on_overlaps_and_fallbacks() {
    // Eight width-eight lanes exercise bit 63. Nine paths, epsilon cycles,
    // optional groups and unequal alternatives exercise conservative fallback.
    let patterns = [
        "agggtaaa|tttaccct",
        "[cgt]gggtaaa|tttaccc[acg]",
        "ab|bc",
        "a[NSt]|BY",
        "(abc)|(bca)|(cab)",
        "(?:ab|bc){3}",
        "(?:ab|bc){4}",
        "a{8}|b{8}|c{8}|d{8}|e{8}|f{8}|g{8}|h{8}",
        "a{8}|b{8}|c{8}|d{8}|e{8}|f{8}|g{8}|h{8}|i{8}",
        "(?:a?)*abc|xyz",
        "(?:abc|bcd)+?",
        "^abc|bcd$",
        "abc|bcdef",
        "(?i)abc|xyz",
        "abc|éxy",
    ];
    let texts = [
        "",
        "ab",
        "abc",
        "bcdef",
        "zzabcxyzbcd",
        "abcabcabcbcabc",
        "abababbcbcbcabcbcab",
        "aggtacctagggtaaatttaccct",
        "éabc😀bcdéxy",
        "hhhhhhhhiiiiiiiiaaaaaaaabbbbbbbbccccccccddddddddeeeeeeeeffffffffgggggggg",
    ];
    let ps = patterns
        .iter()
        .map(|p| quoted(p))
        .collect::<Vec<_>>()
        .join(", ");
    let ts = texts
        .iter()
        .map(|t| quoted(t))
        .collect::<Vec<_>>()
        .join(", ");
    let body = format!(
        "patterns = [{ps}]?\ntexts = [{ts}]?\nfor p in &patterns:\n    for t in &texts:\n        print(check(p, t)?)?\n"
    );
    let wants = patterns
        .iter()
        .flat_map(|p| texts.iter().map(move |t| expected(p, t)))
        .collect::<Vec<_>>();
    assert_eq!(output(&program(&body)), wants.join("\n"));
}

#[test]
fn packed_filter_rejects_cross_alternative_false_candidates_with_exact_budget() {
    native(
        r#"
mut limits = std.regex.limits()
limits.max_work = 8
r = std.regex.compile("agggtaaa|tttaccct", &limits)?
# The old position union admitted this cross-alternative combination, then
# exhausted its eight-byte budget in the DFA. Packed lanes reject it directly.
print(r.is_match("aggtacct")?)?
print(r.is_match("ézzzzzz")?)?
print(shown(r.is_match("aggtacctz"))?)?
data = std.bytes.from_bytes(b"\xffggtacct")?
print(r.is_match_bytes(&data)?)?
"#,
        "False\nFalse\nLimitExceeded(Work)\nFalse",
    );
}

#[test]
fn native_literal_batches_keep_boundary_matches_priority_and_bytes() {
    let patterns = [
        "agggtaaa|tttaccct",
        "[cgt]gggtaaa|tttaccc[acg]",
        "a[NSt]|BY",
        "(abc)|(bca)|(cab)",
        "(?:ab|bc){3}",
        "abcdefgh|ijklmnop|qrstuvwx|yzABCDEF|GHIJKLMN|OPQRSTUV|WXYZ0123|456789ab",
        "abc|bcdef",
        "^abc|bcd$",
    ];
    let mut texts = Vec::new();
    for offset in [0, 1016, 1017, 1020, 1023, 2034] {
        texts.push(format!(
            "{}agggtaaatttaccctabcabcdefghijklmnop{}bcd",
            "z".repeat(offset),
            "z".repeat(2100)
        ));
    }
    // Width two restarts at 63 after the scalar probe and 1086 after
    // the first native window. Exercise the byte on each side.
    for offset in [62, 63, 64, 1085, 1086, 1087] {
        texts.push(format!("{}aNBY{}", "z".repeat(offset), "z".repeat(2100)));
    }
    texts.push(format!("{}{}", "é😀".repeat(400), "456789ab"));
    let ps = patterns
        .iter()
        .map(|p| quoted(p))
        .collect::<Vec<_>>()
        .join(", ");
    let ts = texts
        .iter()
        .map(|t| quoted(t))
        .collect::<Vec<_>>()
        .join(", ");
    let body = format!(
        "patterns = [{ps}]?\ntexts = [{ts}]?\nfor p in &patterns:\n    for t in &texts:\n        print(check(p, t)?)?\n"
    );
    let wants = patterns
        .iter()
        .flat_map(|p| texts.iter().map(move |t| expected(p, t)))
        .collect::<Vec<_>>();
    assert_eq!(output(&program(&body)), wants.join("\n"));
    native(
        r#"
mut data = std.bytes.from_bytes(b"\xff")?
for _ in range(2040):
    data.push(0u8)?
data.extend(b"tttaccct")?
r = std.regex.compile("agggtaaa|tttaccct", &std.regex.limits())?
print(r.is_match_bytes(&data)?)?
print(__regex_bytes_find(b"\xffabc\0", "abc"))?
print(__regex_bytes_find(b"", ""))?
print(__regex_bytes_find(b"", "abc"))?
"#,
        "True\n1\n0\n-1",
    );
}

#[test]
fn regex_text_views_and_explicit_owned_patterns_preserve_ranges() {
    assert_eq!(
        output(&program(
            r#"
limits = std.regex.limits()
mut pattern = "!(?P<word>é+)!"
owned_pattern = pattern[1:-1]?
regex = std.regex.compile(&owned_pattern, &limits)?
pattern = "replaced after compilation"
names = "!word!"
print(regex.group_index(&names[1:-1]).unwrap())?
source = "!aéé\0éz!"
text = &source[1:-1]
print(regex.is_match(text)?)?
found = regex.find(text)?.unwrap()
print(found.start, found.end, found.text(text)? == "éé")?
print(regex.find_at(text, 6)?.unwrap().text(text)? == "é")?
caps = regex.capture_spans(text)?.unwrap()
print(caps.name(&names[1:-1]).unwrap().text(text)? == "éé")?
print(regex.capture_spans_at(text, 6)?.unwrap().get(0).unwrap().text(text)? == "é")?
mut cursor = regex.cursor()?
print(regex.next_match(text, &mut cursor)?.unwrap().start)?
print(len(regex.find_all(text, 4)?))?
print(regex.split(text, 4)? == ["a", "\0", "z"]?)?
template = "!${word}x!"
print(regex.replace(text, &template[1:-1], 30)? == "aééx\0éz")?
print(regex.replace_all(text, &template[1:-1], 30)? == "aééx\0éxz")?
empty = &source[1:1]
print(not regex.is_match(empty)?, regex.find(empty)?.is_none())?
"#
        )),
        "1\nTrue\n1 5 True\nTrue\nTrue\nTrue\n1\n2\nTrue\nTrue\nTrue\nTrue True"
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn compilation_shares_pattern_storage_without_an_extra_full_text_copy() {
    let source = r#"
import std.regex

def needed(pattern: &str) -> Result[i64, AllocError | IoError]:
    bounds = std.regex.limits()
    for budget in range(300):
        marker = "__test_fail_allocations_after_".concat(str.from(budget)?)?.concat("__")?
        print(marker)?
        result = std.regex.compile(pattern, &bounds)
        print("__test_restore_allocations__")?
        if result.is_ok():
            return Ok(budget)
    Ok(-1)

def main() -> Result[(), AllocError | IoError]:
    # Redundant flag changes increase source size without adding instructions.
    short = needed("a")?
    long = needed("(?i)(?-i)(?i)(?-i)(?i)(?-i)(?i)(?-i)(?i)(?-i)a")?
    print(short >= 0, short == long)?
    Ok(())
"#;
    assert_eq!(output_with_optimization(source, false), "True True");
}

#[test]
fn fullmatch_agrees_with_anchored_regex_on_all_capture_spans() {
    let patterns = PATTERNS
        .iter()
        .map(|(p, _)| quoted(p))
        .collect::<Vec<_>>()
        .join(", ");
    let texts = HAYSTACKS
        .iter()
        .map(|s| quoted(s))
        .collect::<Vec<_>>()
        .join(", ");
    let actual = output(&program(&format!(
        r#"
texts = [{texts}]?
for pattern in [{patterns}]?:
    regex = std.regex.compile(pattern)?
    mut scratch = regex.capture_cursor()?
    for text in &texts:
        if Some(g) = regex.fullmatch_with(text, &mut scratch)?:
            mut groups = list[str].new()?
            for i in range(g.len()):
                if Some(m) = g.span_at(i):
                    groups.append(span(m.start, m.end)?)?
                else:
                    groups.append("_")?
            print(" ".join(groups)?)?
        else:
            print("none")?
"#
    )));
    let mut lines = actual.lines();
    for (pattern, rust) in PATTERNS {
        let rust = if rust.is_empty() { pattern } else { rust };
        let oracle = regex::Regex::new(&format!(r"\A(?:{rust})\z")).unwrap();
        for text in HAYSTACKS {
            let expected = oracle.captures(text).map_or_else(
                || "none".to_owned(),
                |groups| {
                    groups
                        .iter()
                        .map(|m| {
                            m.map_or_else(
                                || "_".to_owned(),
                                |m| format!("{}-{}", m.start(), m.end()),
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                },
            );
            assert_eq!(
                lines.next(),
                Some(expected.as_str()),
                "{pattern:?} on {text:?}"
            );
        }
    }
    assert_eq!(lines.next(), None);
}

#[test]
fn temporary_capture_indexes_borrow_for_one_expression() {
    native(
        r#"
pattern = std.regex.compile(r"(?P<s>\w+)")?
print(std.regex.compile(".")?.fullmatch("x")?.unwrap()[0])?
print(pattern.captures("123")?.unwrap()["s"].to_str()?)?
for result in pattern.captures_iter("one two"):
    print(result?[0])?
"#,
        "x\n123\none\ntwo",
    );
    let error = support::check_file_error(&program(
        r#"
pattern = std.regex.compile("(?P<s>.+)")?
v = pattern.fullmatch("abc")?.unwrap()["s"]
print(v)?
"#,
    ));
    assert!(
        error.contains("a reference to a temporary cannot be stored"),
        "{error}"
    );
}

#[test]
fn full_matches_borrow_text_and_keep_named_and_numbered_spans() {
    native(
        r#"
pattern = std.regex.compile(r"(?P<word>é|éé)(?P<num>\d+?)(?P<empty>)(?P<opt>x)?")?
mut source = "éé123"
groups = pattern.fullmatch(source)?.unwrap()
source = "different"
print(groups[0], groups["word"], groups[2], groups.len())?
print(groups.span("word").unwrap().end, groups.span_at(2).unwrap().start)?
print(groups.name("opt").is_none(), groups.get(99).is_none(), groups.name("empty").is_some())?
print(groups.text("word")?, groups["num"].to_str()?)?
fields = groups.to_dict()?
print(len(fields), fields["word"], fields["num"], "empty" in fields, "opt" in fields)?
print(groups.to_dict(6).is_err(), pattern.group_names()?)?
print(pattern.fullmatch("!é1")?.is_none(), pattern.fullmatch("é1!")?.is_none())?
"#,
        r#"éé123 éé 123 5
4 4
True True True
éé 123
3 éé 123 True False
True ["word", "num", "empty", "opt"]
True True"#,
    );
}

#[test]
fn fullmatch_cursor_restarts_and_iterators_progress_after_empty_matches() {
    native(
        r#"
pattern = std.regex.compile(r"(?P<n>a*?)")?
mut scratch = pattern.capture_cursor()?
for line in ["", "aa", "ab", "a"]?:
    if Some(g) = pattern.fullmatch_with(line, &mut scratch)?:
        print(len(g["n"]))?
    else:
        print("none")?
for result in pattern.find_iter("éx"):
    print(result?.start)?
for result in pattern.captures_iter("éx"):
    groups = result?
    print(groups.span_at(0).unwrap().end)?
literal = r"a+b[0](é).\^$|*?{}"
escaped = std.regex.escape(literal)?
print(std.regex.compile(escaped)?.fullmatch(literal)?.is_some(), std.regex.escape(".", 1).is_err())?
"#,
        "0\n2\nnone\n1\n0\n2\n3\n0\n2\n3\nTrue True",
    );
}

#[test]
fn capture_loans_and_byte_boundaries_are_checked() {
    native(
        r#"
text = "aé日"
item = Match(1, 3)
v = std.regex.view(text, item)?
print(v, std.regex.view(text, Match(2, 3)).is_err(), std.regex.view(text, Match(1, 99)).is_err())?
regex = std.regex.compile("(?P<x>é)")?
groups = regex.captures_at(text, 1)?.unwrap()
i = 0
print(groups[i + 1], groups["x"] == v, groups[0].to_str()?, groups[0 + 1])?
print(groups["x"] in &text[:], groups[0] not in &text[2:])?
"#,
        "é True True\né True é é\nTrue True",
    );
    let private = support::check_file_error(
        "def read(s: &strview) -> ():\n    pass\ndef main() -> ():\n    read(__regex_text_view(\"é\", 0, 1))\n",
    );
    assert!(
        private.contains("reserved for the standard library"),
        "{private}"
    );
    for read in [r#"g["x"]"#, "g[1]", r#"g.name("x").unwrap()"#] {
        let error = support::check_file_error(&program(&format!(
            r#"regex = std.regex.compile("(?P<x>.)")?
g = regex.fullmatch("a")?.unwrap()
v = {read}
drop(g)
print(v)?"#
        )));
        assert!(error.contains("while it is borrowed"), "{error}");
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn borrowed_reads_need_no_allocations_even_for_long_groups() {
    native(
        r#"
regex = std.regex.compile("(?P<word>.+)")?
g = regex.fullmatch("a long non-inline capture")?.unwrap()
print("__test_fail_allocations_after_0__")?
a = g["word"]
b = g[1]
same = a == b
print("__test_restore_allocations__")?
print(same, a)?"#,
        "True a long non-inline capture",
    );
}
