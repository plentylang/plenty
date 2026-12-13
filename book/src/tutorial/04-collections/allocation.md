# Handle allocation failures

Collection construction and growth return `Result[..., AllocError]`. Use `?`
to propagate a failure, or `match` to recover:

```plenty
def answers() -> Result[list[i64], AllocError]:
    mut values = list[i64].with_capacity(2)?
    values.append(21)?
    values.append(42)?
    Ok(values)

def main() -> Result[(), IoError]:
    match answers():
        case Ok(values):
            print(values)?
        case Err(AllocError.OutOfMemory):
            print("not enough memory")?
        case Err(AllocError.CapacityOverflow):
            print("requested capacity is too large")?
    Ok(())
```

```output
[21, 42]
```

`list[i64].with_capacity(2)?` builds an empty list with room for at least two
elements, so those two appends allocate no further list storage. When you do
not know the count ahead of time, use `list[i64]()`, `dict[str, i64]()`, or
`set[str]()`. Collection literals such as `[21, 42]` return the same `Result`
and reserve their full element count automatically.

For an existing mutable collection, `values.reserve(n)?` reserves room for `n`
**additional** elements beyond its current length. Growth operations (`append`,
`insert`, `add`) and `reserve` leave existing contents intact if allocation
fails, and drop owned arguments that could not be inserted. [List insertion](lists.md)
checks the index first and returns the value on an invalid position.

`AllocError` has two payload-free variants, neither of which allocates:

- `OutOfMemory`: the allocator rejected the request.
- `CapacityOverflow`: the requested size cannot be represented (including a
  negative capacity).

## Select collection storage explicitly

With [`std.alloc`](../../design/stdlib/alloc.md), you can choose a system or
custom allocator when constructing a collection. The collection keeps that
allocator for growth and cleanup, even after the allocator handle is dropped:

```plenty
import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    owner = alloc.system()
    mut values = owner.list_with_capacity[i64](2)?
    drop(owner)
    values.append(21)?
    values.append(42)?
    print(values)?
    Ok(())
```
```output
[21, 42]
```

`Allocator` provides matching constructors and copy operations for lists,
dictionaries, sets, byte buffers, strings, columnar lists, and boxes. Use
[budgets and pools](budgets-and-pools.md) to cap memory or serve storage from a
fixed startup region instead of the system allocator.

## Rules and limits

- **No hidden fallback:** if a selected allocator refuses a request, the
  operation returns `AllocError` rather than retrying with system storage.
- **No implicit redirection:** element expressions, builtin `copy`, bracket
  slices (`xs[1:4]?`), and ordinary constructors use system storage unless you
  call the corresponding `Allocator` method (such as `out.slice` or `out.copy`).
- **Retained storage:** appending to a collection uses that collection's own
  allocator.
- **Actor restriction:** retained `std.alloc` operations cannot coexist with
  actor operations in the same program.

See [capacity and reservation](../../design/examples/collections/capacity.md)
for reserving before insertion, and the [`std.alloc` reference](../../design/stdlib/alloc.md)
for the full constructor table, custom providers, and backing blocks.
