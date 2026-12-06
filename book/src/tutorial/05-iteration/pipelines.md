# Chain iteration steps with `iter`

Suppose a timing log records durations in seconds. A negative entry means
the timer failed. To report short runs in whole minutes, keep the valid times,
convert seconds to minutes, then keep runs lasting under two minutes.

```plenty
def valid_time(seconds: &i64) -> bool:
    *seconds >= 0

def whole_minutes(seconds: i64) -> i64:
    seconds // 60

def short_run(minutes: &i64) -> bool:
    *minutes < 2

def main() -> Result[(), AllocError | IoError]:
    seconds = [180, -1, 119, 45, 120]?
    minutes: list[i64] = (
        iter(seconds)
        .filter(valid_time)
        .map(whole_minutes)
        .filter(short_run)
        .collect()?
    )
    print(minutes)?
    Ok(())
```

```output
[1, 0]
```

Each item travels through the steps in the order written. The first
`filter` borrows the seconds value to decide whether to keep it. For each
survivor, `map` passes the value to `whole_minutes` and emits its return
value. The second `filter` sees **minutes**. For example, 120 passes the
first filter, becomes 2, and drops out at the second filter. Pass each
function by name so the pipeline can call it for each item.

## Choose a terminal

`iter`, `filter`, and `map` describe work. A *terminal* drives that work
and returns a result. Here `collect()` builds the list in input order.
The annotation supplies its collection type, and `?` propagates allocation
failure. The filters and map run as one loop without intermediate lists.

If you only need the number of short runs, end the same chain with `count()`.
To process the minutes one at a time, loop over the filtered pipeline.
A pipeline is single-use. Here `iter(seconds)` also consumes the list.
Use `iter(&seconds)` to keep it available. A borrowed list yields references,
so its map would take `&i64` and read the value with `*seconds`.

See the [reference table of all terminals and their return types](../../design/language/09-iteration/06-pipelines.md#terminals).
For runnable examples, choose the task you need.

- <span id="add-up-and-find-extremes"></span><span id="test-boolean-items"></span>[Count, sum, or test pipeline items](pipeline-terminals.md).
- [Handle errors in a pipeline](pipeline-errors.md).
- <span id="pair-join-and-collect"></span>[Number and combine inputs](pipeline-sources.md).
- <span id="take-one-item-then-continue"></span><span id="lend-a-pipeline-to-a-function"></span>[Advance or lend a pipeline and resume it](pipeline-progress.md).
- [Process a pipeline in parallel](parallel-pipelines.md).
