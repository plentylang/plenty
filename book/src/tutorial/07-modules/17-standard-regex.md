# Match text with regular expressions

`std.regex` compiles a pattern once and searches many inputs with it. For
example, read a location and two coordinates from each line. A raw string
keeps the backslash in `\d`. Use `+` to require at least one digit.

```plenty
import std.regex

def main() -> Result[(), AllocError | IoError | ParseError | std.regex.RegexError]:
    at = std.regex.compile(r"(?P<loc>[A-Z]+) is at (?P<x>\d+),(?P<y>\d+)")?
    for line in ["A is at 123,456", "B is at 1,2 extra"]?:
        if Some(g) = at.fullmatch(line)?:
            x = i64.parse(g["x"])?
            y = i64.parse(g["y"])?
            print(g["loc"], x, y)?
        else:
            print("invalid line", line)?
    Ok(())
```
```output
A 123 456
invalid line B is at 1,2 extra
```

`fullmatch` requires the entire line. Indexing borrows the matched text, so
parsing the numbers needs no temporary strings. For an optional group use
`if Some(value) = g.name("suffix"):`. To keep a name after dropping the
captures, copy it with `g.text("loc")?`. Use `g.to_dict()?` to keep every
participating named group.

For many lines, allocate the matcher scratch once with
`mut scratch = at.capture_cursor()?` before the loop. Use
`at.fullmatch_with(line, &mut scratch)?` inside it. Each search starts at
the beginning of its line with a fresh work budget.

## Find matches

`find` returns the first match as byte offsets; `text` copies the matched
part. `find_all` returns every match and fails rather than return more than
its limit:

```plenty
import std.regex

def main() -> Result[(), AllocError | IoError | std.regex.RegexError]:
    year = std.regex.compile(r"\b(19|20)\d\d\b")?
    text = "Released 1999, revised 2024, not 12345."
    match year.find(text)?:
        case Some(found):
            print(found.start, found.end, found.text(text)?)?
        case Nothing:
            print("no year")?
    print(len(year.find_all(text, 10)?))?
    print(year.is_match("in 1850")?)?
    print(str.repr(year.find_all(text, 1))?)?
    Ok(())
```
```output
9 13 1999
2
False
Result[list[std.regex.Match], std.regex.RegexError].Err(std.regex.RegexError.LimitExceeded(std.regex.Limit.Matches))
```

An ordinary quoted string needs `\\` for each backslash in the pattern. `\d`, `\w`,
`\s` and `\b` are ASCII-only; for other scripts, use properties such as
`\p{Alphabetic}`.

## Groups and replacement

Parentheses capture. `(?P<name>...)` names a group. `captures` returns every
group of the first match; a group that did not take part is `Nothing`. In a
replacement template, `$1` and `${name}` insert a group and `$$` inserts a
dollar sign:

```plenty
import std.regex

def main() -> Result[(), AllocError | IoError | std.regex.RegexError]:
    date = std.regex.compile(r"(?P<year>\d{4})-(?P<month>\d{2})")?
    text = "from 2024-05 to 1999-12"
    if Some(groups) = date.captures(text)?:
        print(groups["year"])?
        print(groups[2])?
    print(date.replace_all(text, "${month}/$1", 100)?)?
    words = std.regex.compile(r"\s*,\s*")?
    print(" | ".join(words.split("red , green,blue", 10)?)?)?
    Ok(())
```
```output
2024
05
from 05/2024 to 12/1999
red | green | blue
```

The last argument of `replace_all` and `split` is a limit on the result size
or the number of pieces. Write `${1}0` when a group number is followed by a
digit. A bare `$name` is an error: use `${name}`.

## Errors and limits

A pattern error reports its byte offset. A pattern that would build too large
a matcher, and a search that would do too much work, are limit errors:

```plenty
import std.regex
from std.regex import Limits

def main() -> Result[(), AllocError | IoError | std.regex.RegexError]:
    for pattern in [r"total: (\d+", "(a{1000}){1000}"]?:
        if Err(error) = std.regex.compile(pattern):
            print(error)?
    tight = Limits(1000, 16, 100, 1000, 1000000, 100)
    word = std.regex.compile(r"\w+!", &tight)?
    if Err(error) = word.find("no exclamation mark in this sentence"):
        print(error)?
    Ok(())
```
```output
std.regex.RegexError.Syntax(std.regex.SyntaxError(offset=7, message="unclosed group"))
std.regex.RegexError.LimitExceeded(std.regex.Limit.Instructions)
std.regex.RegexError.LimitExceeded(std.regex.Limit.Work)
```

The default limits suit patterns written into a program. For patterns from
users, lower them to what a request may spend.

See the [`std.regex` reference](../../design/stdlib/regex.md) for the full
syntax, every limit, and searching bytes.
