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

Use `rows.reader[T](statement).with_text_in(pool)` to move an allocator handle into a reader once. Its `next()` and `collect_into(&mut out)` construct non-inline `str` fields directly with that allocator. Refusal is a column error; the row stays pending for retry or `skip_pending()`. The returned text can outlive the reader. The destination list keeps its own allocator. Column names, BLOB and Base64 byte fields, and SQLite workspace are not selected. This reader has no fresh `collect()`; the [checked decoder's provider limits](serial.md) still apply.

`reader[T](statement)` takes ownership of the prepared statement. Supply an
unstepped statement to start at the first row. `collect()` consumes the
reader and produces an ordinary list; on failure it discards partial results.
`collect_into(&mut out)` appends only complete rows and uses the list's
retained allocator for growth. `next()` reads one independently owned row.
After a column, schema or append failure, retry on the same reader to decode
the unpublished row again, or call `skip_pending()` to discard it. Skipping
does nothing if no row is pending. A fetch failure terminates the reader.
Errors retain the serial field path when available.

Use scalar integer, real and text columns; booleans require integer 0 or 1.
NULL maps to an optional field. The default reader uses ordinary column copies. A `Bytes` field accepts a native BLOB directly, including empty BLOBs;
TEXT still accepts canonical padded Base64. Neither storage class requires a
change to the row declaration. Selected byte-field backing and nested SQL projections
are not implemented.
Use the [statement API](sqlite.md) for native BLOB reads, including direct append into selected storage.
