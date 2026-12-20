# Splitting text that is already in memory

`splitlines()` returns an independent list without line endings. Pass
`True` to keep the original endings. A final newline does not add an extra
empty line, and empty text produces an empty list. Unlike file reads, this method
also recognizes Unicode line/paragraph separators and the other Python-style
text line boundaries.

```plenty
def main() -> Result[(), AllocError | IoError]:
    print("first\r\n\nlast\n".splitlines()?)?
    print("first\r\nlast".splitlines(True)?)?
    print("".splitlines()?)?
    Ok(())
```
```output
["first", "", "last"]
["first\r\n", "last"]
[]
```

Choose [storage for the list and its lines](../../design/stdlib/alloc.md#split-text-into-lines)
at the call site. The helper can use the usual string method.

```plenty
import std.alloc as alloc

def read_lines(text: &strview) -> Result[list[str], AllocError]:
    text.splitlines(True)

def main() -> Result[(), AllocError | IoError]:
    out = alloc.system()
    with use(&out):
        print(read_lines("first\r\nlast\n")?)?
    Ok(())
```
```output
["first\r\n", "last\n"]
```
