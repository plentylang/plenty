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
unstepped statement to start at the first row. `collect()` consumes the
reader and produces an ordinary list; on failure it discards partial results.
`collect_into(&mut out)` appends only complete rows and uses the list's
retained allocator for growth. `next()` reads one independently owned row.
After a column, schema or append failure, retry on the same reader to decode
the unpublished row again, or call `skip_pending()` to discard it. Skipping
does nothing if no row is pending. A fetch failure terminates the reader.
After fetching a row, `collect_into` reserves the next slot before decoding any columns, growing geometrically as for `append`. A growth refusal therefore takes precedence over a column error on the same row. A later decode error can leave spare capacity, but never increases the list length.

For an `@serial` class with an implicit constructor and 1–64 numeric, boolean, text, byte-buffer or optional fields of those types, the decoder writes each field into the reserved list slot. It tracks initialized fields even when the SQL columns arrive out of declaration order. It releases those fields on error or publishes the complete row on success. Explicit constructors, custom decoders and other row shapes still return a value for append. `next()` also returns an independent value. New non-inline text and owned byte fields on the direct path use the destination list’s storage policy. Native BLOBs copy directly; Base64 TEXT is validated before allocating and decoded into the final byte buffer. SQLite workspace and column-name scratch are not selected. Checked reads into a selected list require bounded provider callbacks and cleanup; unknown or nested provider backing is not supported. In a closed executable, the checker considers which list types can use the provider. For example, allocating a `list[i64]` does not impose callback budgets on an ordinary `list[Picture]` row read or make its fields carry that provider’s lock into a worker. This is a type-level check: two lists of the same row type are not distinguished. Module checks must allow for caller-supplied selected lists. Errors retain the serial field path when available.

Use scalar integer, real and text columns; booleans require integer 0 or 1.
NULL maps to an optional field. A `Bytes` field accepts a native BLOB directly, including empty BLOBs;
TEXT still accepts canonical padded Base64. Neither storage class requires a
change to the row declaration. Nested SQL projections are not implemented.
Use the [statement API](sqlite.md) for native BLOB reads, including direct append into selected storage.
