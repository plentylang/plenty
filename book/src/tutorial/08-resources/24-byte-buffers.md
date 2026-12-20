# Pack bytes in a compact buffer

`std.bytes.Bytes` is a contiguous byte buffer with checked byte-range
operations for binary frames, records, and I/O. (Use `list[u8]` when you want
ordinary list operations and element references.)

```plenty
import std.bytes
from std.bytes import BytesError

def checksum(view: &[u8]) -> Result[i64, OverflowError[i64]]:
    mut total = 0
    for byte in view:
        total += i64(*byte)
    Ok(total)

def main() -> Result[(), AllocError | IoError | BytesError | OverflowError[i64]]:
    mut frame = std.bytes.with_capacity(8)?
    frame.push(2u8)?
    frame.extend("hi".as_bytes())?
    frame.push(0u8)?
    frame.push(255u8)?
    print(frame.len(), frame.capacity(), frame)?
    print(checksum(&frame[1:3])?)?
    print(std.bytes.to_text(&frame[1:3])?)?
    print(str.repr(frame.to_text())?)?
    Ok(())
```
```output
5 8 b"\x02hi\x00\xff"
209
hi
Result[str, std.bytes.BytesError].Err(std.bytes.BytesError.InvalidUtf8)
```

- **Errors:** growth and copies return `AllocError`; UTF-8 decoding returns
  `BytesError.InvalidUtf8` on malformed bytes (NUL bytes are ordinary text).
  Use `to_text_lossy()` to replace invalid sequences with U+FFFD instead of
  failing (see [lossy text](../../design/stdlib/bytes.md#lossy-text)).
- **Range rules:** slice syntax (`&frame[1:3]` or `frame[1:3]?`) normalizes
  negative offsets and clamps to the buffer length, like a
  [list slice](../04-collections/slices.md). Explicit range methods such as
  `frame.slice(start, stop)?` require `0 <= start <= stop <= frame.len()` and
  [trap](../../design/language/08-errors/02-allocation-and-traps.md#trap-reports)
  otherwise; validate untrusted indices before calling them.
- **Formatting:** `print` formats `Bytes` as a byte literal (`\xhh` for
  non-ASCII); see [printing bytes](../../design/stdlib/bytes.md#printing) for
  hex output.

Borrowing a view (`&frame` or `&frame[1:3]`) prevents mutating `frame` while
the view is live, so growth cannot invalidate readers:

```plenty-error
import std.bytes

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError]:
    mut frame = std.bytes.from_text("hi")?
    view = &frame
    frame.push(0u8)?
    print(view.len())?
    Ok(())
```

```error
conflicting borrow: cannot modify or exclusively borrow `frame` while it is borrowed
```

## I/O, scanning, and indexing

Output builtins (`write_stdout_bytes`, `write_stderr_bytes`, `write_bytes`)
accept `&[u8]` directly. File-reading and argument builtins return `list[u8]`;
use `std.bytes.from_list` to copy one into a `Bytes`.

```plenty
import std.bytes

def main() -> Result[(), AllocError | IoError]:
    mut record = std.bytes.from_text("name=")?
    record.extend(b"\xff\0")?
    write_stdout_bytes(&record[0:5])?
    print(record.len(), record.find(61u8, 0, record.len()))?
    Ok(())
```
```output
name=7 Option[i64].Some(4)
```

Scan methods search a range in one call and return absolute indices: `find_in`
stops at any byte in a set, `find_not_in` skips a run, `matches_text` compares
in place, and `to_text_range` decodes a slice without an intermediate `Bytes`:

```plenty
import std.bytes

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | OverflowError[i64]]:
    line = std.bytes.from_text("name=Ada;  role=engineer")?
    mut at = 0
    while at < line.len():
        match line.find_in(b"=;", at, line.len()):
            case Some(index):
                print(index, line.to_text_range(at, index)?)?
                at = index + 1
            case Nothing:
                print("rest", line.to_text_range(at, line.len())?)?
                at = line.len()
    print(line.find_not_in(b" ", 9, line.len()))?
    print(line.matches_text(11, "role"), line.count(32u8, 0, line.len()))?
    Ok(())
```
```output
4 name
8 Ada
15   role
rest engineer
Option[i64].Some(11)
True 2
```

Indexing supports negative offsets and traps out of bounds (`get`/`set` reject
negative indices). `for b in &word` yields `u8`; `for b in &mut word` yields
`&mut u8` for in-place updates:

```plenty
import std.bytes

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | OverflowError[u8] | OverflowError[i64]]:
    mut word = std.bytes.from_text("plenty")?
    word[0] = 80u8
    word[-1] -= 32u8
    print(word.to_text()?, word[1])?
    mut vowels = 0
    for b in &word:
        if b == 101u8 or b == 89u8:
            vowels += 1
    print(vowels)?
    word.fill(1, 5, 46u8)
    print(word.to_text()?)?
    Ok(())
```
```output
PlentY 108
2
P....Y
```

## Byte literals and views

Fixed binary data such as magic headers or delimiters can be written as ASCII
byte literals (`b"..."` with `\xHH` escapes). Their type is `bytes`, stored in
read-only data with no allocation (non-ASCII characters like `b"é"` are
rejected; use `from_text` for UTF-8):

```plenty
import std.bytes

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    magic = b"\x89PNG"
    print(magic, len(magic), magic[1])?
    mut total = 0
    for byte in magic:
        total += i64(byte)
    print(total)?
    Ok(())
```
```output
b"\x89PNG" 4 80
366
```

Functions and `std` operations that read bytes take a `&[u8]`
[slice view](../../design/language/04-expressions/slices.md#slice-views),
accepting a `bytes` literal, a `Bytes` buffer, or a borrowed range without
copying:

```plenty
import std.bytes

def starts_png(data: &[u8]) -> bool:
    len(data) >= 4 and data[0] == 137u8 and data[1] == 80u8

def main() -> Result[(), AllocError | IoError]:
    magic = b"\x89PNG"
    mut header = std.bytes.from_bytes(magic)?
    header.extend(b"\r\n\x1a\n")?
    print(header.find_bytes(b"\r\n", 0, header.len()))?
    print(header.matches(0, &magic[:4]), header.find_in(b"\n\r", 0, header.len()))?
    print(starts_png(header), starts_png(&header[4:]), starts_png(b"GIF8"))?
    Ok(())
```
```output
Option[i64].Some(4)
True Option[i64].Some(4)
True False False
```

Copy a literal or view into a mutable `Bytes` with `from_bytes` or slicing
(`b"GET /index"[4:]?`). See [byte literals](../../design/language/03-types/bytes.md)
and the [`std.bytes` reference](../../design/stdlib/bytes.md).

## Process ASCII fields without decoding

Byte literals, buffers, and `&[u8]` views support ASCII string-like methods
(leaving bytes above 127 intact). Transforming methods return new `Bytes` and
can fail with `AllocError`:

```plenty
def main() -> Result[(), AllocError | IoError]:
    wire = b"  NAME=\xff\x00  "
    print(b"=" in wire, wire.find(b"="))?
    fields = wire.strip()?.lower()?.split(b"=")?
    print(b":".join(&fields)?)?
    Ok(())
```
```output
True Option[i64].Some(6)
b"name:\xff\x00"
```

`split()` with no argument splits on runs of ASCII whitespace. An explicit
separator preserves empty fields. `join` reads each field through a byte
view, so you can also join a list of shared byte buffers directly. See
[binary string operations](../../design/stdlib/bytes-stringlike.md).

## Decode a selected byte range

`std.bytes.to_text(view)` validates UTF-8 and copies a `&[u8]` view directly
into a `str` without an intermediate `Bytes`. Likewise, read-only text APIs
such as `std.net.parse_address(&line[start:stop])` accept a borrowed `&strview`
directly; see [Text inputs and substring views](../../design/stdlib/text-input-views.md).
