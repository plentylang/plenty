# Remove set members

Use `values.discard(value)` to remove a member from a mutable set. It returns
`True` if the member was present and removed, or `False` if it was absent:

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut names = {"Ada", "Bea"}?
    name = "Ada"
    print(names.discard(name))?
    print(names.discard(name))?
    print(name)?
    print("Bea" in names)?
    print(len(names))?
    names.add(name)?
    print(len(names))?
    Ok(())
```

```output
True
False
Ada
True
1
2
```

The argument is observed, so `name` remains usable. Discarding a stored zero,
`False`, or empty string still returns `True`.
Removal allocates nothing and preserves capacity for reuse. Like dictionary
removal, it has expected constant cost for well-distributed keys, apart from
hashing and cleanup; heavy hash collisions can still slow it down.
Use an exclusive reference when removing members through a function parameter.

Use `values.pop()` to take out a member without naming it. It returns the
member as `Some`, or `Nothing` once the set is empty, so a `while` loop can
drain the set:

```plenty
def main() -> Result[(), AllocError | IoError]:
    mut pending = {"build", "test"}?
    mut done: set[str] = set()?
    while Some(task) = pending.pop():
        done.add(task)?
    print(len(done))?
    print(len(pending))?
    print(pending.pop())?
    Ok(())
```

```output
2
0
Option[str].Nothing
```

The member chosen is unspecified. Popping allocates nothing and moves the
member's owner out of the set.
