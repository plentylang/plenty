# Store byte-keyed records

Use `std.db.kv` when a program needs named maps of byte keys and values, and
ordered scans, without writing SQL. Use `std.db.sqlite` when SQL queries,
joins or your own database schema are part of the application.

Batch related writes in a transaction. A failed operation propagated by `?`
drops the unfinished transaction and rolls the batch back:

```plenty
import std.db.kv as kv
import std.alloc as alloc
from std.bytes import BytesError

def main() -> Result[(), AllocError | kv.KvError | BytesError | IoError]:
    mut store = kv.memory()?
    mut transaction = store.begin()?
    store.put("names", b"user:42", b"Ada")?
    transaction.commit()?
    drop(transaction)

    copies = alloc.budget(&alloc.system(), 4096)?
    match store.get_in("names", b"user:42", &copies)?:
        case Some(name):
            print(name.to_text()?)?
        case Nothing:
            print("not found")?

    mut rows = store.scan_all("names", max_rows=20)?
    while Some(entry) = rows.next_in(&copies)?:
        print(entry.key.to_text()?, entry.value.to_text()?)?
    drop(rows)
    store.close()?
    Ok(())
```
```output
Ada
user:42 Ada
```

This example uses a private in-memory store. For persistence, replace
`kv.memory()` with `kv.connect("records.db")`; the default creates a new store or
opens an existing KV file. It rejects a database belonging to another schema.
`Mode.ReadOnly` opens an existing store without allowing writes.

The [budget](../04-collections/budgets-and-pools.md) limits the bytes held
by the lookup result and the scan's key and value buffers. Each iteration
drops its entry, freeing space for the next. If a copy fails, the scan
keeps the row for retry. Use `get` and `next` for ordinary storage.

Keys and values can contain arbitrary bytes. This example calls `to_text`
because the names are UTF-8. That conversion, statement handles and SQLite's
workspace are outside the budget. The row limit bounds the number of entries
returned. Finish or drop a scan before modifying the same store or ending
its transaction. Use `scan(table, start, stop, max_rows)`
for a byte range with inclusive start and exclusive stop.

The [reference](../../design/stdlib/kv.md) explains file compatibility,
per-row size limits, lock conflicts and scan lifetimes. The
[engine comparison](../../design/stdlib/kv-engine.md) explains why this API
uses SQLite rather than introducing a redb dependency.
