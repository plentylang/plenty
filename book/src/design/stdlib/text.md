# `std.text`

[Borrowed fields](#borrowed-fields), bounded reusable text construction,
joining, scalar wrapping and byte-set scans. [Word wrapping and indentation](text-wrapping.md) add Python-style
paragraph tools. Import `std.text`; every allocating operation returns
`Result[..., TextError]`.

`join` takes a collection of owned strings; only its separator is a `&strview`.

| Operation | Behavior |
|---|---|
| `builder(max_bytes: NonNegative[i64])` | New empty `Builder` |
| `Builder.byte_len()`, `Builder.limit()` | Current UTF-8 byte count and configured maximum |
| `Builder.append(text: &strview)` | Append a copy, or leave contents unchanged on failure |
| `Builder.clear()` | Empty the builder, retaining its allocation |
| `Builder.to_text()` | Independent UTF-8 string snapshot; builder remains reusable |
| `Builder.finish()` | Final UTF-8 string; consumes the builder on success or failure |
| `join(pieces: &[str], separator: &strview, max_bytes: NonNegative[i64])` | Separator between pieces, including empty pieces; empty list yields empty text |
| `hard_wrap(text: &strview, width: Positive[i64], max_bytes: NonNegative[i64])` | Hard wrap at `width` Unicode scalars, inserting LF |
| `fields(text: &strview, separator: &strview, max_fields: NonNegative[i64] = 65536)` | `Result[Fields, TextError]` with indexed access to borrowed substrings |
| `find_in(text: &strview, set: &[u8])` | `Option[i64]`: scalar position of the first ASCII scalar whose byte is in `set` |
| `find_not_in(text: &strview, set: &[u8])` | `Option[i64]`: scalar position of the first scalar that is not such a member: the end of a run |

`TextError` has `InvalidLimit`, `LimitExceeded`, `Allocation(AllocError)`, and
`Bytes(BytesError)` variants. Limits and widths are domain types, so
`InvalidLimit` only reports [wrapper](text-wrapping.md) indentation or a
placeholder that cannot fit. A literal converts where a limit is expected; a
computed value needs `NonNegative.try_from(value)?`. Byte-buffer failures preserve their typed cause;
normalization and the field index use the direct allocation variant. Builder
limits count output bytes. Appending checks the complete input size without allocating,
then appends atomically. Appends read the input byte view directly; neither
small scalar appends nor larger appends allocate a temporary encoding buffer. Empty appends allocate nothing. Invalid UTF-8 must be
handled at [byte decoding](bytes.md); `str` is always valid UTF-8. Embedded NUL
is preserved. Public builder operations preserve complete UTF-8.

Hard wrapping preserves every input scalar and existing LF, including final LF.
It never inserts an extra LF before an existing LF. It does not collapse spaces,
find word boundaries, calculate terminal display width, or keep grapheme clusters
together: a combining mark can begin a new line. Width and string positions are
scalar counts; the output limit and `byte_len` are byte counts.

### Borrowed fields

`fields` splits one source on a nonempty literal separator. Matches run left
to right without overlap, as for [explicit `split`](../facilities/01-builtins/text-splitting.md#explicit-separators).
An empty separator traps. Leading, adjacent and trailing separators keep their
empty fields. Empty input yields one empty field.

| Method | Result |
|---|---|
| `Fields.len() -> i64` | Number of fields, including empty ones |
| `Fields.get(index: i64) -> &strview` | Borrow field `index` in constant time. Indices outside `0 <= index < len(fields)` trap |

Call [substring methods](../language/04-expressions/slices.md#substring-views)
directly on a field. For example, `parts.get(0).byte_len()` reads the first
field's UTF-8 byte count without copying it.

The [view class](../language/05-ownership/view-classes.md) borrows the input
through the last use of the collection or a derived field. The separator is
free after the call. A returned field also borrows the collection. Bind both
the source and the collection to names before saving a field. To keep the
text longer, copy the field with `piece[:]?` or use `split` for owned strings.

Construction counts matches and then fills an index of one `i64` byte offset
per field, plus fixed list and view overhead. More than `max_fields` fields
returns `TextError.LimitExceeded` before allocating the index. Index allocation
failure returns `TextError.Allocation`. Neither construction nor lookup copies
the field text. Lookups allocate nothing. See the [split fields lesson](../../tutorial/08-resources/05-split-fields.md#borrow-fields-for-repeated-lookups).

### Segmentation and display width

The official [`unicode_text`](https://github.com/plentylang/unicode-text)
package provides [UAX #29](https://www.unicode.org/reports/tr29/) grapheme
cluster, word and sentence boundaries, and terminal display width following the
Rust `unicode-width` crate, with Unicode 17.0.0 data (versioned separately from
[`std.unicode`](unicode.md)'s 18.0.0 tables). It is plain Plenty; add it as a
[git dependency](../toolchain/01-building/packages.md#adding-dependencies):

```toml
[dependencies]
unicode_text = { git = "https://github.com/plentylang/unicode-text.git", tag = "v0.2.0" }
```

```plenty fragment
import unicode_text
from unicode_text import Ambiguous

def main() -> Result[(), AllocError | IoError]:
    text = "Hi 👩‍🔬! 日本語のテキスト。"
    print(unicode_text.grapheme_list(&text)?)?
    print(unicode_text.word_list(&text)?)?
    for span in unicode_text.sentences(text):
        print(span.start, span.stop)?
    print(unicode_text.width(&text, Ambiguous.Narrow))?
    print(unicode_text.width("±1", Ambiguous.Wide))?
    Ok(())
```

```text
["H", "i", " ", "👩‍🔬", "!", " ", "日", "本", "語", "の", "テ", "キ", "ス", "ト", "。"]
["Hi", "日", "本", "語", "の", "テキスト"]
0 8
8 17
25
3
```

`graphemes`, `word_bounds`, `words` and `sentences` are generators of `Span`
values carrying scalar positions and UTF-8 byte offsets, and allocate nothing;
the `*_list` forms return `Result[list[str], AllocError]`. `width` takes an
explicit `Ambiguous.Narrow` or `Ambiguous.Wide` for East Asian Ambiguous
characters and, like `unicode-width`, counts each control scalar as one column;
`scalar_width` returns `Nothing` for a control. The package README lists the
complete API, policies and data update procedure.

`find_in` and `find_not_in` are the `str` forms of the
[`Bytes` scans](bytes.md#scanning): `set` is a `Bytes` buffer or a `bytes`
literal, borrowed, and the whole text is scanned in one native call that
allocates nothing. Only ASCII scalars can be members; set bytes from `0x80`
match nothing, so a non-ASCII scalar never matches `find_in` and always stops
`find_not_in`. Results are scalar positions, as for `str.find`, and there are no
bounds arguments. Empty text gives `Nothing`; an empty set makes `find_in`
`Nothing` and `find_not_in` `Some(0)` for nonempty text. Use them to validate a
character class without a per-scalar loop:

```plenty
import std.text

def token(text: &strview) -> bool:
    text.byte_len() > 0 and std.text.find_not_in(text, b"!#$%&'*+-.^_`|~0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz").is_none()

def main() -> Result[(), AllocError | IoError]:
    print(token("GET"), token("G T"), token("GÉT"), std.text.find_in("a=b", b"="))?
    Ok(())
```
```output
True False False Option[i64].Some(1)
```

`find_in` costs O(text bytes), plus counting the scalars before a match;
`find_not_in` costs O(bytes up to the first non-member).

### Builder storage

The builder retains the allocator selected at construction for its `Bytes`
buffer. Appending inside another `with use` block grows the original buffer.
`clear` keeps its capacity. Every replacement releases the old block through
its owner. A failed append leaves the contents available for retry.

Each `to_text` or `finish` call selects storage for its own string. Inline
results need no separate allocation. With no active selection, new owners use
system storage. [Scoped selection](alloc.md#scoped-selection) never retries a
refused request with another allocator. Construction and growth failures use
`TextError.Allocation`. A refused string copy returns
`TextError.Bytes(BytesError.Allocation(...))`.

`join` uses the caller's selection for both a temporary builder and the
finished string. Even an inline result can require scratch storage. Allow
space for both during the copy. For a worked example, see
[retrying a snapshot](../../tutorial/04-collections/allocation.md#retry-a-text-snapshot).

`finish` releases the buffer on either outcome. Use `to_text` to keep the
builder for reuse or retry. Both copy O(output bytes). Other methods borrow
the builder. `append` and `clear` require exclusive access. Ordinary loan
checking rejects mutation while shared access remains live. There is no
global mutable state or thread affinity.

Appending takes O(input bytes) amortized time. Capacity grows geometrically
and may exceed the logical byte limit. Growth can temporarily retain both
old and replacement allocations. The byte limit does not bound peak memory.
Joining and hard wrapping take O(input + output bytes) amortized time, plus output
storage. Hard wrapping writes scalars directly into geometrically grown storage.

See the [runnable lesson](../../tutorial/08-resources/25-text-unicode.md).

See [word wrapping and indentation](text-wrapping.md) for `wrap`, `fill`,
`shorten`, `dedent`, `indent`, `indent_with`, and reusable `TextWrapper`.

Internal scalar and UTF-8 cursors use explicit arithmetic opt-outs justified
by actual input spans and checked builder budgets. Hyphen scanning clamps
lookahead to the input and adds an ASCII run's length to the byte cursor,
rather than forming a potentially overflowing sum of unrelated offsets.
Width/placeholder validation and input/output limits retain their existing
`TextError` contracts; caller arithmetic modes do not change them.

## Joining pieces

`std.text.join` borrows the pieces and separator and returns an owned string.
`max_bytes` bounds the UTF-8 output including separators. Exceeding it returns
`TextError.LimitExceeded`. The builder and final string can allocate. A failed
allocation is reported through `TextError` and leaves the inputs usable.

## Acknowledgements

- `Builder` is modelled on Go's [`strings.Builder`](https://pkg.go.dev/strings#Builder); `join` follows Python's [`str.join`](https://docs.python.org/3/library/stdtypes.html#str.join).

- Python's [`textwrap`](https://docs.python.org/3/library/textwrap.html) supplies the paragraph algorithms and API model; adapted CPython code is PSF-2.0, credited on the [paragraph tools page](text-wrapping.md).
