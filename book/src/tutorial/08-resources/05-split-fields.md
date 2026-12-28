# Split text into fields

Use `text.split(separator)` to split on an explicit, nonempty string. It
returns `Result[list[str], AllocError]`:

```plenty
def main() -> Result[(), AllocError | IoError]:
    line = "Ada::Bea::::"
    parts = line.split("::")?
    print(parts)?
    print(str.repr(" / ".join(parts)?)?)?
    print(line)?
    print("".split(",")?)?
    Ok(())
```
```output
["Ada", "Bea", "", ""]
"Ada / Bea /  / "
Ada::Bea::::
[""]
```

Adjacent and trailing separators preserve empty fields. Matches do not overlap:
`"aaaaa".split("aa")` succeeds with `["", "", "a"]`. A separator that does not
occur produces a single piece containing the whole input.

Each piece owns independent storage. Splitting borrows both inputs and leaves
them unchanged, including on allocation failure.

This program cannot produce its fields if splitting fails, so `?` returns the
error from `main`. The same policy handles failures from joining, formatting,
and printing. Use a `match` instead when you have a useful recovery action.

The compiler rejects a literal empty separator. Check `len(separator) > 0`
for a user-supplied separator to avoid a trap. `text.split()?` without a
separator splits on [runs of whitespace](../../design/facilities/01-builtins/text-splitting.md#whitespace).

## Borrow fields for repeated lookups

A parser may read a record several times without keeping any of its fields.
Use `std.text.fields` to keep an index into the record. It borrows the text
and allocates one integer per field, even when a field is very long.

```plenty
import std.text

def main() -> Result[(), IoError | std.text.TextError]:
    record = "Ada::London::::mathematician"
    parts = std.text.fields(record, "::", max_fields=4)?
    if len(parts) == 4:
        role = parts.get(3)
        print(parts.get(0), role)?
        print(parts.get(0), parts.get(1))?
        print(parts.get(2).byte_len())?
    Ok(())
```
```output
Ada mathematician
Ada London
0
```

The third field has zero bytes and counts toward the limit. `max_fields` bounds the
size of the index and rejects longer records. Checking the count also rules
out shorter records before indexing. Keep both `record` and `parts` alive
while using `role`. Choose `split` when the pieces need to outlive the record.
