# std.db.sqlite.rows

Decode a flat [SQLite](sqlite.md) projection into a class using its
[`@serial` field names](serial-derive.md), not SELECT order. Use SQL aliases
to match those names. Derived decoding rejects duplicate, missing required,
and unknown fields when decoding a row. An empty query does not check its
projection. Normal serial defaults and optional-field rules apply.

```plenty
import std.db.sqlite as sql
import std.db.sqlite.rows as rows

@serial
class Pair:
    left: i64
    right: i64

def main() -> Result[(), IoError]:
    mut db = sql.memory(1048576).unwrap()
    stmt = db.prepare("SELECT 2 AS right, 1 AS left").unwrap()
    reader = rows.reader[Pair](stmt)
    result = reader.collect().unwrap()
    print(result[0].left, result[0].right)?
    Ok(())
```

```output
1 2
```

`reader[T](statement)` takes ownership of the prepared statement. Supply an
unstepped statement to start at the first row.

| Operation | Result and recovery |
|---|---|
| `collect()` | Consume the reader and return an ordinary list. Failure discards partial results. |
| `collect_in(&pool)` | Consume the reader and return a list backed by the supplied [allocator](alloc.md). Failure discards partial results, including any completed rows. |
| `collect_into(&mut out)` | Append complete rows using the destination's allocator. Keep the reader and completed rows on failure. |
| `next()` | Read one independently owned row and keep the reader. |

After a column, schema or append failure, `next` and `collect_into` let you
retry the unpublished row or call `skip_pending()` to discard it. Skipping
does nothing if no row is pending. A fetch failure terminates the reader.

Each collection method reserves the next slot after fetching a row and
before decoding columns. Capacity grows geometrically as for `append`.
A growth refusal takes precedence over a column error. A later decode
error can leave spare capacity in `out` without increasing its length.

## Direct-slot decoding and allocator selection

All three collection methods write fields straight into the reserved slot
for an `@serial` class with an implicit constructor, no destructor and 1–64
numeric, boolean, text, byte-buffer or optional fields of those types.
Only complete rows become visible. Failure releases initialized fields
even when SQL columns arrive out of declaration order.

The list's allocator supplies non-inline text and owned bytes on this path.
Matching a declared name needs no temporary string. Native BLOBs copy
directly. Base64 text is validated before allocating the final buffer.
Unknown names copied for diagnostics and serial error paths use ordinary
storage. SQLite manages its own workspace.

Explicit constructors, custom decoders, other shapes and `next()` build a
standalone value using the decoder's own storage policy. A selected list
retains these values with their original backing.

Checked decoding requires bounded allocator callbacks and cleanup. For
example, a budget can back a list of numeric rows. For direct text and byte
fields, use a system handle or a provider with provably system-backed spare
blocks. The provider can read each block's length and alignment during
release. The compiler can reject a budget or another nested provider here.
Use [individual column reads](sqlite.md#choose-result-storage) to budget
these copies independently.

In a closed executable, checks distinguish list types. A selected
`list[i64]` does not affect an ordinary `list[Picture]`, though two lists
of the same row type are treated alike. Module checks allow for selected
lists from callers. Errors retain the serial field path when available.

Use scalar integer, real and text columns; booleans require integer 0 or 1.
NULL maps to an optional field. A `Bytes` field accepts a native BLOB directly, including empty BLOBs;
TEXT still accepts canonical padded Base64. Neither storage class requires a
change to the row declaration. Nested SQL projections are not implemented.
Use the [statement API](sqlite.md) for native BLOB reads, including direct append into selected storage.
