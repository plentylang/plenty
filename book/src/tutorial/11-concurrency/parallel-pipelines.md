# Run a pipeline on a pool

`.par(&pool)` runs a [pipeline](../05-iteration/parallel-pipelines.md)'s `map`,
`filter` and `filter_value` steps on pool workers. Finish with `collect`,
`try_collect`, `count`, `any`, `all`, `sum`, `min`, `max` or `reduce` to combine
chunks, or [merge their results](../05-iteration/parallel-pipelines.md#write-results-as-they-arrive)
to continue iteration on the calling thread.

```plenty
def score(n: i64) -> i64:
    seven: NonZero[i64] = 7
    remainder = n % seven
    # Floor remainder is 0..6, so its square fits even for arbitrary n.
    unchecked:
        remainder * remainder % seven

def positive(n: &i64) -> bool:
    *n > 0

def main() -> Result[(), AllocError | IoError | PoolMapError | PoolError | OverflowError[i64]]:
    with ThreadPoolExecutor(4, 4)? as pool:
        scores = iter(range(0, 10)).par(&pool).map(score).filter(positive).collect()?
        print(scores)?
        print(iter(range(0, 10)).par(&pool).map(score).sum()?)?
    Ok(())
```

```output
[1, 4, 2, 2, 4, 1, 1, 4]
19
```

The pool splits the input into one contiguous chunk per worker, and each
chunk runs the fused steps as one job. Results come back in input order. Every
terminal returns a `Result`, because submitting work can fail or the pool can
be shut down. Integer `sum` also returns `OverflowError[T]` for the first
serial left-to-right overflowing addition, including its exact `wrapped`
payload. It retains the mapped numbers until every job has finished, then adds
them in input order; callbacks run once, not again to recover the error. This
costs temporary storage proportional to the surviving items. Caller arithmetic
modes do not change this public result.

A list source works the same way. `iter(xs)` consumes the list; `iter(&xs)`
borrows it, yields `&i64` items as a serial pipeline does, and leaves `xs`
usable afterward. The chunks read the list in place instead of copying it.

```plenty
def big(n: &i64) -> bool:
    *n > 10

def main() -> Result[(), AllocError | IoError | PoolMapError | PoolError | OverflowError[i64]]:
    with ThreadPoolExecutor(4, 4)? as pool:
        xs = [3, 14, 15, 9, 26]?
        print(iter(&xs).par(&pool).filter(big).count()?)?
        print(iter(&xs).par(&pool).sum()?)?
        print(xs)?
    Ok(())
```

```output
3
67
[3, 14, 15, 9, 26]
```

Callbacks run concurrently. `map`, `filter`, `any`, and `all` accept named
functions, stored capture-free closures, thin `Callable` values, class or
payload-variant constructors, and reusable closures that own their captures
without mutating them. The compiler certifies their worker effects; a thin
callable checks every matching code address in the closed program.
`reduce` still requires a named function, as does `pool.reduce_tree`. Side effects can occur in
any chunk order. Put `enumerate` before `.par`:
the chunk offsets carry the index. An overflowing enumeration index still
terminates the process (even in a `checked:` caller); it is separate from a
recoverable sum overflow.

The chunking is fixed by the input length and the pool's worker count. A
floating-point `sum` adds each chunk, then adds the chunk totals, so it can
differ from a serial sum. `reduce` groups the same way: each chunk, then the
chunk results in order. Pass `chunks=N` to fix the count, for example
`.par(&pool, chunks=8)`, when the same answer is needed from pools of any
size. `chunks` has type `Positive[i64]`; a computed count uses
`Positive.try_from(count)?`, which rejects zero or negative values before
the pipeline starts. The [reference](../../design/language/09-iteration/06-pipelines.md#parallel-pipelines)
lists the rules and error types.
