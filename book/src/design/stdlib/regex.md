# std.regex

`import std.regex` compiles regular expressions and searches `str` text and
[`std.bytes`](bytes.md) buffers with them. A search runs in time linear in
the input for a compiled pattern: there is no backtracking. Every resource a
pattern or search can consume has an explicit limit. Pattern and search errors
use `RegexError`; arithmetic on freely constructed `Match` offsets has the
separate contract described below.

`compile` takes its retained pattern as ordinary `&str` and shares its owning
handle; compiling a selected range requires an explicit owned copy first. Byte
offsets are relative to the supplied `&strview`, and replacements return
owned strings. Text captures share the original string handle.

## Find and replace dates

Use `captures` to search anywhere in the text. A replacement template can
refer to each group by name.

```plenty
import std.regex
from std.regex import RegexError

def main() -> Result[(), AllocError | IoError | RegexError]:
    date = std.regex.compile(r"(?P<year>\d{4})-(?P<month>\d{2})-(?P<day>\d{2})")?
    text = "Released 2024-03-15, patched 2024-04-02."
    print(date.is_match(text)?)?
    if Some(groups) = date.captures(text)?:
        print("year", groups["year"])?
    else:
        print("no date")?
    print(len(date.find_all(text, 10)?))?
    print(date.replace_all(text, "${day}/${month}/${year}", 1000)?)?
    Ok(())
```
```output
True
year 2024
2
Released 15/03/2024, patched 02/04/2024.
```

## Parse a line in one of several formats

Compile each pattern once, before the loop. Use `fullmatch` when extra text
should make a line invalid. The first successful branch handles the line.
The raw string prefix keeps the backslash in `\d`.

```plenty
import std.regex

def main() -> Result[(), AllocError | IoError | ParseError | std.regex.RegexError]:
    at = std.regex.compile(r"(?P<loc>[A-Z]+) is at (?P<x>\d+),(?P<y>\d+)")?
    between = std.regex.compile(r"(?P<loc>[A-Z]+) is between (?P<a>[A-Z]+) and (?P<b>[A-Z]+)")?
    for line in ["A is at 123,456", "C is between A and B", "B is at 1,2 extra"]?:
        if Some(g) = at.fullmatch(line)?:
            x = i64.parse(g["x"])?
            y = i64.parse(g["y"])?
            print(g["loc"], x, y)?
        elif Some(g) = between.fullmatch(line)?:
            print(g["loc"], "midpoint of", g["a"], "and", g["b"])?
        else:
            print("invalid line", line)?
    Ok(())
```
```output
A 123 456
C midpoint of A and B
invalid line B is at 1,2 extra
```

The numbers are parsed directly from borrowed text. To keep just the location
name, use `g.text("loc")?`. For a long input, reuse the matcher storage as
in the following example.

## Read an optional group

Index a group when the pattern guarantees it participated. Use `name` or
`get` when the group can be absent. Here the last line has a colon followed
by an empty value, which is different from omitting the colon.

```plenty
import std.regex

def main() -> Result[(), AllocError | IoError | std.regex.RegexError]:
    label = std.regex.compile(r"(?P<key>\w+)(?::(?P<value>.*))?")?
    mut scratch = label.capture_cursor()?
    for line in ["debug", "color:blue", "note:"]?:
        if Some(g) = label.fullmatch_with(line, &mut scratch)?:
            if Some(value) = g.name("value"):
                print(g["key"], "value length", len(value))?
            else:
                print(g["key"], "no value")?
    Ok(())
```
```output
debug no value
color value length 4
note value length 0
```

## Keep named fields as a dictionary

`to_dict` copies the participating named groups. The dictionary owns its
values, so you can return it without keeping the input or the captures alive.
The byte limit counts the captured values together.

```plenty
import std.regex

def fields(line: &str) -> Result[dict[str, str], std.regex.RegexError | ParseError]:
    record = std.regex.compile(r"(?P<city>.+), (?P<country>[A-Z]{2})")?
    if Some(g) = record.fullmatch(line)?:
        return Ok(g.to_dict(max_bytes=100)?)
    Err(ParseError.Invalid)

def main() -> Result[(), std.regex.RegexError | ParseError | IoError]:
    row = fields("Montréal, CA")?
    print(row["city"], row["country"])
```
```output
Montréal CA
```

## Read every match in a string

Use `captures_iter` to process one match at a time. Each step can fail, so
apply `?` to the yielded result. Group zero is the entire match. Numbered
groups start at one, counting named groups too.

```plenty
import std.regex

def main() -> Result[(), AllocError | IoError | std.regex.RegexError]:
    pair = std.regex.compile(r"(?P<key>\w+)=(\d+)")?
    for result in pair.captures_iter("x=12 y=34"):
        g = result?
        print(g[0], g["key"], g[2])?
    Ok(())
```
```output
x=12 x 12
y=34 y 34
```

## Functions and types

| Item | Result | Contract |
|---|---|---|
| `limits()` | `Limits` | The default limits, listed below |
| `compile(pattern: &str, bounds: &Limits = limits())` | `Result[Regex, RegexError]` | The compiled pattern, or its first error |
| `escape(text: &strview, max_bytes: NonNegative[i64] = 1048576)` | `Result[str, RegexError]` | Escape metacharacters for literal matching outside a character class. The owned result is bounded by `max_bytes` (`Limit.Output`). |

`Limits(max_pattern_bytes, max_nesting, max_repeat, max_instructions,
max_memory, max_work)` has public `NonNegative[i64]` fields in that order. A
literal converts where a field is expected; a computed value needs
`NonNegative.try_from(value)?`.

| Field | Default | Bounds | Exceeded as |
|---|---|---|---|
| `max_pattern_bytes` | 65536 | Pattern length in bytes | `Limit.PatternBytes` |
| `max_nesting` | 128 | Depth of nested groups; at most 1000 | `Limit.Nesting` |
| `max_repeat` | 1000 | Each count in `{n}`, `{n,}`, `{n,m}` | `Limit.Repetition` |
| `max_instructions` | 100000 | Program instructions plus class items, after repetitions are expanded | `Limit.Instructions` |
| `max_memory` | 67108864 | Matcher scratch bytes for one search | `Limit.Memory` |
| `max_work` | 100000000 | Matcher steps in one call | `Limit.Work` |

`compile` traps when `max_nesting` is above 1000. Matcher
base scratch memory is `8 × (7n + 2ns + 2s + 8)` bytes for `n` instructions and `s`
capture slots (two per group, counting the whole match); `compile` checks it
for the largest `s` the regex can use, so no later search fails on memory.
An eligible search may also allocate a 66,048-byte DFA cache, only when it
fits in the remaining `max_memory` budget. Smaller budgets select the VM
without rejecting an otherwise valid pattern. The VM scratch remains
available for fallback; all allocations remain fallible.
The estimate is checked before comparison: an unrepresentable word estimate
also exceeds every representable byte budget and reports `Limit.Memory`.
Actual unrepresentable allocation extents report
`Allocation(AllocError.CapacityOverflow)` before any matcher array is allocated.
Work is checked against its remaining budget before increment, including when
`max_work` is `i64.MAX`; exhaustion remains `Limit.Work`, not an arithmetic
error. Repetition-count overflow likewise remains `Limit.Repetition`.


`RegexError` is:

| Variant | Meaning |
|---|---|
| `Syntax(SyntaxError)` | Invalid pattern or replacement template; `SyntaxError(offset, message)` gives the byte offset into it |
| `LimitExceeded(Limit)` | A limit was exceeded; also `Limit.Output` and `Limit.Matches` for the per-call limits below |
| `OutOfRange` | A start offset outside the input or inside a UTF-8 sequence, a `Match` outside its haystack, or a `Cursor` from another regex |
| `Allocation(AllocError)` | Allocation failed |

## Regex

All searches are leftmost-first, as in Perl and the Rust `regex` crate: of
the matches that start earliest, the one the pattern prefers wins
(`a|ab` matches `a` in `ab`; greedy repetitions prefer more).

| Method | Result | Contract |
|---|---|---|
| `group_count()` | `i64` | Groups, counting group 0 (the whole match) |
| `group_index(name: &strview)` | `Option[i64]` | The number of a named group |
| `instructions()` | `i64` | Program size, for choosing `max_work` |
| `is_match(text: &strview)` | `Result[bool, RegexError]` | Whether any match exists; stops at the first |
| `find(text: &strview)` | `Result[Option[Match], RegexError]` | The first match |
| `find_at(text: &strview, start: i64)` | `Result[Option[Match], RegexError]` | The first match at or after `start` |
| `group_names()` | `Result[list[str], RegexError]` | Named groups in declaration order, sharing their string handles |
| `captures(text: &str)` | `Result[Option[TextCaptures], RegexError]` | First match with borrowed group access |
| `captures_at(text: &str, start: i64)` | `Result[Option[TextCaptures], RegexError]` | As `captures`, from `start` |
| `fullmatch(text: &str)` | `Result[Option[TextCaptures], RegexError]` | Require the whole input, even with multiline mode, alternatives or lazy repetitions |
| `capture_spans(text: &strview)`, `capture_spans_at(text: &strview, start: i64)` | `Result[Option[Captures], RegexError]` | Offsets relative to the supplied range |
| `capture_cursor()` | `Result[Cursor, RegexError]` | Allocate scratch for all groups once |
| `fullmatch_with(text: &str, cursor: &mut Cursor)` | `Result[Option[TextCaptures], RegexError]` | Reuse that scratch for independent whole inputs |
| `find_iter(text: &strview)` | `Generator[Result[Match, RegexError]]` | Stream matching spans |
| `captures_iter(text: str)` | `Generator[Result[TextCaptures, RegexError]]` | Stream capture sets, sharing the input handle |
| `cursor()` | `Result[Cursor, RegexError]` | Iteration state for `next_match` |
| `next_match(text: &strview, cursor: &mut Cursor)` | `Result[Option[Match], RegexError]` | The next match, or `Nothing` after the last |
| `find_all(text: &strview, max_matches: i64)` | `Result[list[Match], RegexError]` | Every match in order |
| `split(text: &strview, max_pieces: i64)` | `Result[list[str], RegexError]` | The text between matches |
| `replace(text: &strview, template: &strview, max_bytes: i64)` | `Result[str, RegexError]` | `text` with the first match replaced |
| `replace_all(text: &strview, template: &strview, max_bytes: i64)` | `Result[str, RegexError]` | `text` with every match replaced |

`find_at` and `captures_at` start at a scalar boundary; assertions such as
`^` and `\b` still see the text before `start`. Iteration (`next_match`,
`find_all`, `split`, `replace_all`) follows the Rust `regex` crate: after an
empty match, the next search starts one scalar later, and an empty match
where the previous match ended is skipped. So `a*` on `baaa` matches at
0–0 and 1–4, and `split` of `"añ"` by the empty pattern gives `"", "a", "ñ", ""`.

Per-call limits: `find_all` fails with `Limit.Matches` rather than return more
than `max_matches` matches, and `split` rather than return more than
`max_pieces` pieces. `replace` and `replace_all` fail with `Limit.Output` when
the result would exceed `max_bytes` bytes.

A replacement template inserts group `n` for `$n` or `${n}`, a named group
for `${name}`, and `$` for `$$`; a group that did not take part inserts
nothing. Any other `$`, including `$name`, an unknown group, or an unclosed
`${`, is a `Syntax` error at the `$`. The template is checked before any
search.

Replacement appends the unmatched text and expanded template to a contiguous
buffer, checking the output byte limit before adding each span. It builds the
returned `str` from the completed buffer.

### Bytes

`is_match_bytes(data)`, `find_bytes(data, start)`,
`captures_bytes(data, start)`, `next_match_bytes(data, cursor)`, and
`find_all_bytes(data, max_matches)` search a `Bytes` buffer. Valid UTF-8
sequences are scalars as in text; each byte of an invalid sequence (including
an encoded surrogate) is one position that nothing matches, not even
`\P{Any}` or `[^a]`. Offsets are byte offsets into `data`, and `start` may be
any offset from 0 to `data.len()`; a start inside a sequence makes its
remaining bytes invalid positions.

### Text captures

A `TextCaptures` owns its offsets and shares the input string and group names.
Keeping one keeps the full input alive. Looking up group text borrows from the
capture set without copying. Use `capture_spans` for a substring view or when
only offsets should survive the search.

| Operation | Result | Meaning |
|---|---|---|
| `g["year"]`, `g[1]`, `g[0]` | `&strview` | Required group by name or number, with zero for the whole match |
| `g.name("year")`, `g.get(1)` | `Option[&strview]` | Absent or unmatched groups give `Nothing`. A participating empty group gives an empty view. |
| `g.span("year")`, `g.span_at(1)` | `Option[Match]` | Byte offsets |
| `g.len()` | `i64` | Slot count including group zero |
| `g.text("year")` | `Result[str, RegexError]` | Copy one required group |
| `g.to_dict(max_bytes=1048576)` | `Result[dict[str, str], RegexError]` | Copy participating named values, including empty ones |

Indexing and `text` trap on a missing group. The equivalent methods for
indexing are `require(name)` and `require_at(index)`. The dictionary limit
counts UTF-8 bytes of values, including overlapping captures separately.
Exceeding it returns `Limit.Output`. The pattern bounds the number of keys.
Allocation failures return `RegexError.Allocation`.

Both iterators reuse a cursor and reset the work budget per search. Creating
a generator is fallible. Each iterator yields a search error once and stops.

### Match, Captures and Cursor

`Match` has public fields `start` and `end` (byte offsets, end exclusive) and
methods `len() -> Result[i64, OverflowError[i64]]`, `is_empty()`,
`text(haystack: &strview)` and `bytes(data: &[u8])`. `len()` checks `end - start`:
public fields may contain arbitrary offsets, so representable negative lengths
are retained and unrepresentable differences return an arithmetic error.
`std.regex.view(text, span)?` borrows the matched range as a `&strview` and
reports `RegexError.OutOfRange` for invalid offsets or split UTF-8 scalars.
The text and byte methods copy the matched part and report `OutOfRange`
for a haystack it does not fit. Matches returned by a successful search have
ordered, nonnegative offsets and a representable length.

`Captures` has `len()` (equal to `group_count()`), `get(index: i64)` and
`name(name: &strview)`, each `Option[Match]`. Group 0 is the whole match; a group
outside the pattern or not taking part is `Nothing`. A group inside a
repetition holds its last iteration.

Capture indexing validates the group number before multiplying it by two;
out-of-range indices, including `i64.MAX`, return `Nothing`. Internal opt-outs
are bounded by validated scalar widths, pattern/input spans, configured nesting,
successful instruction emission and preflighted matcher array extents. Unlimited
replacement does not maintain a redundant total-replacements counter.

A `Cursor` holds the matcher scratch and position, so a loop over
`next_match` allocates scratch only when it is created. Use it with the regex
that made it; a different pattern, memory budget or work budget returns
`OutOfRange` before consulting cached transitions.

## Pattern syntax

| Syntax | Meaning |
|---|---|
| `x`, `\x` for punctuation `x` | A literal scalar |
| `\n \t \r \f \v`, `\xHH`, `\x{H...}` | Control characters and a scalar by hexadecimal value |
| `.` | Any scalar except `\n`; any scalar under `s` |
| `[abc]`, `[a-z]`, `[^...]` | A class, range, or negated class; `-` is literal first or last, `]` must be escaped |
| `\d \D` | ASCII digit `[0-9]`, or not |
| `\w \W` | ASCII word scalar `[0-9A-Za-z_]`, or not |
| `\s \S` | ASCII space `[\t\n\v\f\r ]`, or not |
| `\p{Name} \P{Name}` | Has the Unicode property, or not; also inside classes |
| `xy`, `x\|y` | Sequence; alternatives, the first preferred |
| `x* x+ x?` | 0 or more, 1 or more, 0 or 1; greedy |
| `x{n} x{n,} x{n,m}` | Counted repetition |
| `x*? x+? x?? x{n,m}?` | Lazy: prefer fewer |
| `(x)`, `(?P<name>x)`, `(?<name>x)` | Capturing group; names match `[A-Za-z_][A-Za-z0-9_]*` and are unique |
| `(?:x)`, `(?flags:x)` | Non-capturing group, optionally with flags |
| `(?flags)` | Set flags until the end of the enclosing group |
| `^ $` | Start and end of text; of a line under `m` |
| `\A \z` | Start and end of text |
| `\b \B` | ASCII word boundary, or not |

Properties are `Alphabetic`, `Lowercase`, `Uppercase`, `White_Space`,
`Numeric`, `Control`, `Mark` (general category M), `ASCII`, and `Any`. Flags
are `i` (case-insensitive), `m` (multi-line `^ $`), and `s` (`.` matches
`\n`); `(?i-m)` sets `i` and clears `m`.

Case-insensitive matching uses simple, one-scalar case mappings: a scalar
matches another when their lowercase or uppercase mappings agree, so `(?i)k`
matches the Kelvin sign and `(?i)σ` matches `Σ` and `ς`, but `(?i)ss` does
not match `ß`.

These are errors rather than silently different behavior: look-around
(`(?=`, `(?!`, `(?<=`, `(?<!`), backreferences (`\1`), nested classes and
POSIX classes (`[[:alpha:]]`), an empty class (`[]`), a repetition of a
repetition (`a**`; write `(?:a*)*`), a range with a class end (`[\d-z]`), the
`x` flag, and unknown escapes, properties, or flags. A pattern with an
unmatched `)` or `(` is an error too.

## Costs

Search is linear in the input for a fixed compiled pattern. The Pike VM
visits each instruction at most once per input position in each of its two
sets. Accelerators can add a bounded scan before transferring to the VM;
there is no unbounded backtracking. `max_work` caps matcher steps in each
call: `find`, `captures`, and `is_match` run one search; `find_all`, `split`,
and `replace_all` count every search they make; each `next_match` call is
counted separately. A native literal batch reserves the sum of its maximum
search spans before starting, charges each needle's actual search span, and
retains that charge across fallback. Even a match near the beginning can charge
an entire window; insufficient budget returns `Limit.Work` before the batch.
Short tails use the scalar filter. Work includes accelerated byte scans and uncached DFA
transitions, and is retained across fallback. Exact step counts depend on
the engine and its cache. Iteration can rescan text after a match, so choose
`max_work` for the whole call.

Without changing match semantics, the compiler selects fast paths for common
patterns: literal and ASCII prefix filters (using native substring search),
direct delimiter scans for simple greedy ASCII patterns, and a bounded lazy DFA
or one-pass table for small ASCII patterns without assertions or subgroup
captures. Patterns requiring subgroup captures or Unicode DFA transitions use
the Pike VM (with prefix filtering where applicable). Each search allocates
scratch; a `Cursor` reuses it across matches. See
[Benchmarks Game](../../development/benchmarks-game.md) for measured
regex-redux comparisons.

## Choices

The module uses its own matcher rather than the Rust `regex` crate because
that crate allocates infallibly (aborting on allocation failure) and its Unicode
tables would enlarge every program that imports `std.regex`. Native byte search
uses `memchr::memmem::find`, which allocates nothing and uses constant space.
Pattern syntax is the subset of the Rust crate's syntax with the same meaning,
except that Perl classes and `\b` are ASCII-only.

## Implementation and Unicode data

The parser, compiler and matching engines are Plenty code in the module:
a Pike VM, bounded ASCII prefix filters, direct byte searches, a lazy DFA and
a one-pass matcher.
The runtime supplies only primitives: Unicode properties and single-scalar
case mappings from the Rust toolchain's Unicode tables, and reads of borrowed
UTF-8 by byte offset. They do not allocate, except the one that copies a byte
range into a new `str`, which can fail with an allocation error.

`Alphabetic`, `Lowercase`, `Uppercase`, `White_Space`, `Numeric`, `Control`,
and case mappings use the Unicode version in the Rust compiler that builds
Plenty (`char::UNICODE_VERSION`). Their results may change when that toolchain
is upgraded. `Mark` uses the independently pinned Unicode 17.0.0 tables in
[`std.unicode`](unicode.md), as does that module's normalization. The two
data versions need not match; ASCII classes and byte-offset rules are unchanged
by Unicode table upgrades.

## Acknowledgements

- Syntax, match semantics and the prefilter/fallback strategy follow the Rust [`regex`](https://docs.rs/regex/1.12.3/regex/) crate 1.12.3.
- Matching uses Rob Pike's virtual machine, as described by Russ Cox in ["Regular Expression Matching: the Virtual Machine Approach"](https://swtch.com/~rsc/regexp/regexp2.html) (2009).

- Native byte substring search uses [`memchr`](https://docs.rs/memchr/2.8.4/) 2.8.4 (MIT OR Unlicense), including its SIMD implementations and portable fallbacks.
