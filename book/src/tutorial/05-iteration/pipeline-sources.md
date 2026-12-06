# Number and combine pipeline inputs

Start a pipeline with `iter(source)` to use adapters on a collection, range,
or a free `enumerate` or `zip` source. A generator accepts adapters directly.

## Keep the original positions

```plenty
def main() -> Result[(), AllocError | IoError]:
    rolls = [3, 6, 2, 6, 6, 1]?
    for turn, roll in iter(&rolls).enumerate(1).skip(2).take(3):
        print(turn, *roll)?
    Ok(())
```

```output
3 2
4 6
5 6
```

Borrowing the rolls leaves the list available and yields references, so the
loop reads each roll with `*roll`. Numbering starts at one, before `skip(2)`
discards two rolls. Moving `enumerate(1)` after `skip(2)` would number the
three printed rolls from one.

## Pair corresponding items

`zip` walks the two lists together. It stops when either list runs out.

```plenty
def main() -> Result[(), AllocError | IoError]:
    names = ["Ada", "Bob", "Cal"]?
    present = [True, False, True]?
    for name, here in iter(&names).zip(&present):
        print(name, *here)?
    Ok(())
```

```output
Ada True
Bob False
Cal True
```

### Pair a finite list with an infinite generator

Assign players to alternating teams. The generator can keep yielding team
names forever, but `zip` stops as soon as it runs out of players.

```plenty
def teams() -> Generator[str]:
    while True:
        yield "Blue"
        yield "Gold"

def main() -> Result[(), AllocError | IoError]:
    players = ["Ada", "Bob", "Cal"]?
    for player, team in iter(&players).zip(teams()):
        print(player, team)?
    Ok(())
```

```output
Ada Blue
Bob Gold
Cal Blue
```

### Pair lists of different lengths

Suppose two counters report daily totals and one has fewer entries. `zip`
pairs totals only for days that both counters reported. To include every day, loop over
indices up to the longer length. `get(day).unwrap_or(0)` supplies zero for a
missing entry on either side.

```plenty
from std.math import max

def main() -> Result[(), AllocError | IoError]:
    east = [3, 5, 7]?
    west = [2, 4]?
    for east_total, west_total in iter(&east).zip(&west):
        print(*east_total, *west_total)?

    print("All days:")?
    for day in range(max(len(east), len(west))):
        print(east.get(day).unwrap_or(0), west.get(day).unwrap_or(0))?
    Ok(())
```

```output
3 2
5 4
All days:
3 2
5 4
7 0
```

## Join successive batches

Use `chain` when both sources yield the same item type and you want all the
items from each. The two owned lists move into the pipeline, and `collect()`
stores the readings in that order.

```plenty
def main() -> Result[(), AllocError | IoError]:
    morning = [3, 1]?
    evening = [4, 3]?
    readings: list[i64] = iter(morning).chain(evening).collect()?
    print(readings)?
    Ok(())
```

```output
[3, 1, 4, 3]
```
