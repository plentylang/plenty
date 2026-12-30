# Columnar lists

`clist[T]` stores each field of an ordinary class in its own contiguous column
(**structure of arrays / SoA**) instead of grouping fields by record (**array
of structures / AoS**; see
[Wikipedia's AoS and SoA explanation](https://en.wikipedia.org/wiki/AoS_and_SoA)).
In an ordinary [class record](../../../design/language/03-types/classes.md),
scalar fields use their native widths with padding for alignment. For example,
placing two `u8` fields together before a `u64` saves space compared with
putting one on either side. A `clist` stores each column separately, so
reordering fields offers no such saving there.

Use `clist[T]` when hot loops visit many wide records but touch only a few
fields — contiguous columns pack more active fields into CPU cache lines for
both scalar loops and SIMD-accelerated counts.

## Choose an idiom

| Task | Using `list` | Using `clist` | Loop instructions, `list` / `clist` |
| --- | --- | --- | --- |
| [Aggregate one field](#aggregate-one-field) | Borrow rows and add the field | Select a column and `fold` | 6 / 5 |
| [Filter and aggregate two fields](#filter-and-aggregate-two-fields) | Test and sum fields of borrowed rows | Zip the selected columns and scan their scalar values | 9 / 8 |
| [Update positions](#update-positions-from-velocities) | Mutably borrow each row | Loop over indices and update selected fields | 15 / 14 |

The counts compare x86-64 instructions per loop pass for the eight-field
`Particle` below and measure generated work, **not elapsed-time speedup** or
cache behavior; measure representative inputs before choosing a layout. See the
archived [idiom measurements](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/idiom-measurements.md)
for the benchmark harness, 64-field schema, and C comparison.

The examples below share `particles.plenty` and define one module per task (use
[reserved construction](01-scanning.md) for large collections):

```plenty-file particles.plenty
pub class Particle:
    pub x: f64
    pub y: f64
    pub vx: f64
    pub vy: f64
    pub mass: f64
    pub temperature: f64
    pub health: i32
    pub team: i32

pub def example_list() -> Result[list[Particle], AllocError]:
    [Particle(1.0, 2.0, 0.5, 1.0, 3.0, 10.0, 100i32, 0i32),
     Particle(4.0, 5.0, 1.0, 0.5, 7.0, 30.0, 50i32, 1i32)]

pub def example_clist() -> Result[clist[Particle], AppendError[Particle]]:
    mut particles = clist[Particle]()
    particles.append(Particle(1.0, 2.0, 0.5, 1.0, 3.0, 10.0, 100i32, 0i32))?
    particles.append(Particle(4.0, 5.0, 1.0, 0.5, 7.0, 30.0, 50i32, 1i32))?
    Ok(particles)
```

## Aggregate one field

Borrow each row of a `list`, or fold one column of a `clist` directly without
reading other fields or allocating:

```plenty-file aggregate.plenty
from particles import Particle

pub def list_mass(particles: &list[Particle]) -> f64:
    mut total = 0.0
    for particle in particles:
        total += particle.mass
    total

def add_mass(total: f64, mass: f64) -> f64:
    total + mass

pub def clist_mass(particles: &clist[Particle]) -> f64:
    particles.column(Particle.mass).fold(0.0, add_mass)
```

## Filter and aggregate two fields

Select the needed columns and `zip` them in row order; the compiler scans both
columns with one cursor:

```plenty-file conditional.plenty
from particles import Particle

pub def list_hot_mass(particles: &list[Particle], threshold: f64) -> f64:
    mut total = 0.0
    for particle in particles:
        if particle.temperature >= threshold:
            total += particle.mass
    total

pub def clist_hot_mass(particles: &clist[Particle], threshold: f64) -> f64:
    mut total = 0.0
    temperatures = particles.column(Particle.temperature)
    masses = particles.column(Particle.mass)
    for temperature, mass in temperatures.zip(masses):
        if temperature >= threshold:
            total += mass
    total
```

A column pipeline borrows the whole `clist`, so finish it before mutating the
collection. These loops run scalar floating-point arithmetic in row order
(separate from [SIMD integer filter/count](02-counting.md)). `zip` also
supports `fold(init, fn)` where `fn` takes `(acc, a, b)`.

## Update positions from velocities

Update `clist` fields in place with an indexed loop rather than copying rows
with `copy_row` (which returns an independent copy):

```plenty-file advance.plenty
from particles import Particle

pub def list_advance(particles: &mut list[Particle], dt: f64) -> ():
    for particle in particles:
        particle.x += dt * particle.vx
        particle.y += dt * particle.vy

pub def clist_advance(particles: &mut clist[Particle], dt: f64) -> ():
    for i in range(len(particles)):
        particles[i].x += dt * particles[i].vx
        particles[i].y += dt * particles[i].vy
```

Because the loop does not resize `particles`, the compiler hoists the length
and accessed column pointers and touches only those four columns. Note that
[ordered removal](03-removing.md) shifts later indices, so an index is not a
stable entity ID.

## Run the examples

Save this program beside `particles.plenty`, `aggregate.plenty`,
`conditional.plenty`, and `advance.plenty`:

```plenty
from particles import Particle, example_list, example_clist
from aggregate import list_mass, clist_mass
from conditional import list_hot_mass, clist_hot_mass
from advance import list_advance, clist_advance

def main() -> Result[(), AllocError | AppendError[Particle] | IoError]:
    mut rows = example_list()?
    mut columns = example_clist()?
    print(list_mass(&rows), clist_mass(&columns))?
    print(list_hot_mass(&rows, 20.0), clist_hot_mass(&columns, 20.0))?
    list_advance(&mut rows, 2.0)
    clist_advance(&mut columns, 2.0)
    print(rows[0].x, rows[0].y, columns[0].x, columns[0].y)?
    Ok(())
```
```output
10.0 10.0
7.0 7.0
2.0 4.0 2.0 4.0
```

## Limits and lessons

`clist[T]` currently accepts only primitive numeric and boolean fields (no
strings, nested objects, borrowed row references, or mutable column views). Use
`list[T]` for general objects, or [dataframes](../dataframes.md) for analytical
queries and Parquet I/O.

- [Build and scan columnar records](01-scanning.md): reserve capacity, append
  records, scan a column, and update or copy a row.
- [Count matching integer values](02-counting.md): express a filter/count
  calculation that the compiler can accelerate with SIMD.
- [Remove rows and reuse storage](03-removing.md): take individual records or
  clear a batch while retaining capacity.

See the [columnar-list reference](../../../design/facilities/01-builtins/clists.md)
for supported types, ownership, allocation failures, and operation costs.
