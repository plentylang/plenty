# Process a pipeline in parallel

When each input can be processed independently, place `.par(&pool)` after
the source. The pool divides a list or an `i64` range into chunks. Each
worker runs the filters and maps for its chunk, and the terminal combines
their results. Small inputs here make the answers easy to check. In an
application, the work per chunk must justify the cost of submitting a job.

## Collect the batches above a threshold

Each instrument sends a batch of samples. Report the average for each
batch that averaged at least 90. Empty batches have no average.

```plenty
def has_samples(batch: &list[f64]) -> bool:
    len(batch) > 0

def average(batch: &list[f64]) -> f64:
    iter(batch).sum() / f64(len(batch))

def high(value: &f64) -> bool:
    *value >= 90.0

def main() -> Result[(), AllocError | IoError | PoolError | PoolMapError]:
    empty: list[f64] = []?
    batches = [[96.0, 94.0]?, empty, [42.0, 63.0]?, [91.0]?]?
    with ThreadPoolExecutor(2, 4)? as pool:
        alerts = (
            iter(&batches).par(&pool)
            .filter(has_samples)
            .map(average)
            .filter(high)
            .collect()?
        )
        print(alerts)?
    Ok(())
```

```output
[95.0, 91.0]
```

The pool has two workers and room for four queued jobs. The first filter
guarantees that `average` has at least one sample.
The second compares the resulting number. Workers borrow the batches
and may finish in any order. Collecting before printing keeps the
averages in input order.

## Count matches without collecting

To count how many batches had *any* high sample, let each worker stop
scanning its current batch as soon as it finds one. The outer `count()`
combines the chunk counts into one number.

```plenty
def high(sample: &i64) -> bool:
    *sample >= 90

def needs_review(batch: &list[i64]) -> bool:
    iter(batch).any(high)

def main() -> Result[(), AllocError | IoError | PoolError | PoolMapError]:
    batches = [[91, 62, 95]?, [42, 63]?, [99]?]?
    with ThreadPoolExecutor(2, 4)? as pool:
        print(iter(&batches).par(&pool).filter(needs_review).count()?)?
    Ok(())
```

```output
2
```

## Propagate a worker's error

For parallel parsing, use a map that returns a `Result` and finish with
`try_collect()`. This version takes ownership of the input lines.

```plenty
def reading(line: str) -> Result[i64, ParseError]:
    i64.parse(line)

def parse_batch(pool: &ThreadPoolExecutor, lines: list[str]) -> Result[list[i64], ParallelError[ParseError | AllocError]]:
    iter(lines).par(pool).map(reading).try_collect()

def main() -> Result[(), PoolError | AllocError | IoError | ParallelError[ParseError | AllocError]]:
    with ThreadPoolExecutor(2, 4)? as pool:
        print(parse_batch(&pool, ["18", "0", "24"]?)?)?
        bad = ["12", "broken", "9223372036854775808", "24"]?
        match parse_batch(&pool, bad):
            case Ok(values):
                print(values)?
            case Err(ParallelError.Worker(ParseError.Invalid)):
                print("invalid reading")?
            case Err(error):
                return Err(error)
    Ok(())
```

```output
[18, 0, 24]
invalid reading
```

The default split for this pool makes two chunks of two lines. One contains
`"broken"`, the
other a number outside the `i64` range. The earlier input's error wins,
so the caller receives `ParallelError.Worker(ParseError.Invalid)`. This
example handles that known bad batch and propagates other failures. The
terminal waits for accepted jobs before returning, so later inputs may
already have been processed.

## Write results as they arrive

Keep one file on the calling thread while workers measure names. With
`.merge()`, the first line belongs to the first name even if a later
worker finishes sooner. This example replaces `lengths.txt`.

```plenty
def length(name: &str) -> i64:
    len(name)

def main() -> Result[(), AllocError | IoError | PoolError | PoolMapError | FutureError]:
    names = ["Ada", "Robin", "Bo"]?
    with open("lengths.txt", "w")? as file:
        with ThreadPoolExecutor(2, 4)? as pool:
            lengths = iter(&names).par(&pool).map(length).merge()
            for item in lengths:
                n = item?
                file.write(f"{n}\n"?)?
    print(read_text("lengths.txt")?.strip()?)?
    Ok(())
```
```output
3
5
2
```

Each `item?` handles a possible failure while obtaining another result.
Earlier lines may already be on disk if a later operation fails. Use
`.merge_unordered()` when the writer can take whichever batch is ready.
Adapters after either merge run on the calling thread, so `.take(3)`
limits the whole stream to three items.

For choosing chunk counts and understanding numeric reductions, see
[Run a pipeline on a pool](../11-concurrency/parallel-pipelines.md).
The [parallel pipeline reference](../../design/language/09-iteration/06-pipelines.md#parallel-pipelines)
lists supported sources, callbacks, terminals, and their error types.
