# `std.plot.dataframe`

Bridge between [`std.dataframe`](dataframe.md) and [`std.plot`](plot.md).
Keeping it in a separate submodule ensures programs that import only `std.plot`
never depend on or link the [optional Polars engine](dataframe-engine.md), and
programs that import only `std.dataframe` never pull in `std.plot`. An unused
import of `std.plot.dataframe` does not require the engine either.

```plenty dataframe
import std.bytes
import std.dataframe as df
import std.io
import std.plot as gg
import std.plot.dataframe as ggdf
from std.bytes import BytesError
from std.plot.dataframe import FramePlotError

def main() -> Result[(), df.DataFrameError | gg.PlotError | FramePlotError | AllocError | IoError | BytesError]:
    cars = df.frame([
        df.column_f64("wt", [2.6, 3.1, 3.8]?)?,
        df.column_f64("mpg", [22.8, 21.0, 15.2]?)?,
        df.column_i64("cyl", [4, 6, 8]?)?,
    ]?)?
    chart = ggdf.ggplot_frame(
        &cars,
        ggdf.aes(
            x="wt",
            y=df.col("mpg")?.mul(df.lit(0.425)?)?.alias("kpl")?,
            colour=gg.factor("cyl"),
        ),
        [gg.geom_point(size=2), gg.theme_minimal()]?,
    )?
    mut out = std.io.cursor(std.bytes.empty()?)
    drop(chart.write_svg(&mut out)?)
    svg = out.data.to_text()?
    print("<svg" in svg, ">kpl<" in svg, ">cyl<" in svg)?
    Ok(())
```
```output
True True True
```

## Plotting frames and `Expr` aesthetics

`ggplot_frame(frame: &df.DataFrame, mapping: gg.Mapping | FrameMapping, components: list[gg.Component]) -> Result[gg.Plot, FramePlotError]`
borrows `frame`, consumes `mapping` and `components`, extracts only the columns
the specification uses, and validates and builds an ordinary `std.plot.Plot`.
The returned plot behaves identically to one built with `std.plot.ggplot` (it
supports `plus`, `save`, `write_svg`, and `write_png`), and `frame` stays
usable afterwards.

- **Column-name mappings (`gg.aes`):** `ggplot_frame` asks
  [`std.plot.required_columns`](plot.md#data-and-ownership) for mandatory
  columns and `std.plot.optional_columns` for mixed-data facet columns, checks
  mandatory names and present optional facet columns against `frame.schema()`,
  and extracts only those columns directly by exact literal name. Unused
  columns in `frame` — including unsupported nested or binary columns — are
  never read, and absent optional facet columns are skipped so root layers
  repeat across panels defined by another layer's `data=` table.
- **Expression aesthetics (`ggdf.aes`):** `ggdf.aes(...) -> FrameMapping`
  accepts the same 19 parameters as `std.plot.aes` (`x`, `y`, `colour`/`color`,
  `fill`, `alpha`, `size`, `shape`, `linetype`, `linewidth`, `group`, `label`,
  `weight`, `xmin`, `xmax`, `ymin`, `ymax`, `xend`, `yend`), all defaulting to
  `""`. The first ten accept `FrameAes = str | gg.Factor | gg.AfterStat | df.Expr | FrameFactor`;
  the remaining nine accept `FrameCol = str | df.Expr`.
- **`ggdf.factor(value: str | df.Expr, levels: Option[list[str]] = Nothing) -> FrameFactor`**
  marks a column name or dataframe expression as discrete, with optional
  distinct level ordering. Both `gg.factor("cyl")` and `ggdf.factor("cyl")` are
  accepted in `ggdf.aes(...)`.

`ggdf.aes` and `ggdf.factor` return plain values (`FrameMapping` and
`FrameFactor`), consume their arguments, do not allocate, and defer validation
to `ggplot_frame`.

When a `FrameMapping` contains no `df.Expr` aesthetics, `ggplot_frame` extracts
columns directly without constructing a Polars query. When one or more
aesthetics carry a `df.Expr`, `ggplot_frame` extracts plain columns directly by
exact literal name (so names such as `"*"` or `"^x$"` are never interpreted as
Polars wildcard or regex selectors), inspects each `df.Expr` aesthetic's output
schema, and evaluates all `df.Expr` aesthetics in one
`frame.lazy()?.select(...)?.collect()?` pass before extraction. Polars `select`
determines output height for expression-only plots (for example, a lone literal
produces one row); when plain columns are also extracted, a one-row expression
result (such as a literal or aggregate) is broadcast to `frame.height()`.

Use `.alias("name")?` on an expression to set its column name and default axis
or legend title. If a single-column expression's output name collides with a
selected plain column, an active facet variable (even one absent from `frame`
in a mixed-data faceted plot), or an earlier expression (for example `x="wt"`
alongside an unaliased `y=df.col("wt")?.mul(df.lit(2.0)?)?`), `ggplot_frame`
assigns a unique disambiguated name such as `"wt (y)"` so distinct aesthetics
never collide in `select` or accidentally introduce a missing facet column;
`scale_*(name=...)` and `labs(...)` override it as usual.
(A single Polars expression that itself fails schema resolution — such as
`df.col("*")?.alias("a")?` on a multi-column frame — surfaces its Polars error
as `FramePlotError.DataFrame`.)

Layers with their own `data=other_table` do not demand columns from `frame`.
To build a standalone `std.plot.Table` for a layer or reuse across plots, call
`from_frame`.

## Extracting tables directly

`from_frame(frame: &df.DataFrame, columns: list[str] | gg.Unset = gg.Unset.Unset) -> Result[gg.Table, FramePlotError]`
borrows `frame` and copies the selected columns into a `std.plot.Table`:

- Omitting `columns` extracts every column in `frame.schema()` order (up to
  4,096 columns).
- Passing `columns: list[str]` takes ownership of the list and extracts only
  those columns in the given order, checking for empty names, duplicates,
  missing columns, unsupported dtypes, and the 4,096-column limit before
  copying any data. Because anonymous sum members must be owned types in
  Plenty, `columns` takes `list[str] | gg.Unset` (matching `std.plot.records`
  `fields=`). Passing `columns=[]?` returns an empty table.

## Column dtype conversions

All supported columns are read through `std.dataframe`'s nullable bulk readers
(`values_*_nullable`), so Polars nulls become `Nothing` in `std.plot`'s
nullable `Column` variants. Every column's dtype is checked before any values
are extracted.

| `std.dataframe.DType` | `std.plot.Column` | Notes |
| --- | --- | --- |
| `F64`, `F32` | `Column.MaybeNum` | `F32` widens to `f64` |
| `I8`, `I16`, `I32`, `I64`, `U8`, `U16`, `U32` | `Column.MaybeInt` | Exact widening to `i64` |
| `U64` | `Column.MaybeInt` | Values up to `i64.MAX`; larger values fail with `Plot(InvalidSetting)` (cast to `F64` first) |
| `Decimal(precision, scale)` | `Column.MaybeNum` | Converts via `Decimal.to_f64()` |
| `Bool` | `Column.MaybeBool` | Discrete (`"TRUE"` / `"FALSE"`) |
| `String` | `Column.MaybeText` | Discrete |
| `Date` | `Column.MaybeDate` | Exact widening from `i32` epoch days to `i64` |
| `Datetime(unit, Nothing \| Some("UTC"))` | `Column.MaybeDateTime` | `Milliseconds`, `Microseconds`, and `Nanoseconds` convert to `std.time.Timestamp` with floor seconds |
| `Datetime(_, Some(other))` | Rejected (`Plot(WrongKind)`) | Named non-UTC timezones are rejected; normalize to naive or UTC before importing |
| `Binary`, `List`, `Struct`, `Other(_)` | Rejected (`Plot(WrongKind)`) | Cast or project to scalar columns in `std.dataframe` first |

## Errors, allocation, and limits

`from_frame` and `ggplot_frame` return `Result[..., FramePlotError]`:

| Variant | Meaning |
| --- | --- |
| `Plot(std.plot.PlotError)` | Missing plain or selected column (with bounded available-column summary and did-you-mean suggestion), unsupported dtype (`WrongKind`), aesthetic `df.Expr` whose schema inspection succeeds with zero or multiple columns (`ShapeMismatch`), `u64` above `i64.MAX` or column cap exceeded (`InvalidSetting`), duplicate column name (`DuplicateColumn`), mapping/geom conflicts, and any downstream `std.plot.ggplot` validation error |
| `DataFrame(std.dataframe.DataFrameError)` | Polars schema inspection (including missing columns or invalid aliases inside a `df.Expr`, such as `df.col("*")?.alias("a")?` on a multi-column frame), expression evaluation (`select`/`collect`), or typed column extraction error |
| `Allocation(AllocError)` | Plenty-side allocation failure in the bridge |

At most 4,096 columns may be extracted in a single `from_frame` or
`ggplot_frame` call. Unknown-column diagnostics cap displayed available column
names to 16 entries (within a 512-byte budget, truncating individual names at
128 bytes and summarizing omitted columns as `... (N more)`) and scan at most
4,096 schema entries for nearest-match suggestions. Plenty-side allocations are
fallible; Polars engine allocations inside `std.dataframe` remain subject to
the [native OOM limitation](dataframe.md#semantics-and-limits).
