# `std.plot`

Read-only text inputs accept whole strings and scalar-aligned substring views; see
[Text inputs and substring views](text-input-views.md) for borrowing and native-copy contracts.

`std.plot` draws layered charts as deterministic SVG or PNG files and byte streams.
It follows the layered grammar of graphics with ggplot2-style names, runs
entirely in Plenty, and needs no plotting runtime, R installation, display
server, or external shared library. Import it with `import std.plot as gg` or
`from std.plot import ...`.

See the [plotting tutorial](../../tutorial/07-modules/26-plotting.md) for
walkthroughs, [`std.plot.dataframe`](plot-dataframe.md) for plotting
[`std.dataframe`](dataframe.md) frames and `Expr` aesthetics without coupling
`std.plot` to Polars, [scales and guides](plot-scales.md) for axes, palettes,
and guides, [facets](plot-facets.md) for multi-panel layouts, and
[uncertainty and intervals](plot-intervals.md) for bounds, distributions, and
summaries.

```plenty
import std.plot as gg
from std.plot import Column, PlotError

def main() -> Result[(), AllocError | IoError | PlotError]:
    data = gg.table([
        ("day", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
        ("visits", Column.Num([120.0, 150.0, 90.0, 180.0]?)),
    ]?)?
    chart = gg.ggplot(data, gg.aes("day", "visits"), [
        gg.geom_line(),
        gg.geom_point(),
        gg.labs(title="Daily visits"),
    ]?)?
    notes = chart.save("visits.svg", width=6.0, height=4.0)?
    print(notes)?
    svg = read_text("visits.svg")?
    print(svg.startswith("<svg"), "Daily visits" in svg)?
    Ok(())
```
```output
[]
True True
```

## Data and ownership

`table(list[(str, Column)]) -> Result[Table, PlotError]` consumes named columns
without copying their lists. Columns must have equal lengths and unique nonempty
names; an empty table has height zero.

| `Column` variant | Payload | Scale kind |
| --- | --- | --- |
| `Column.Num` | `list[f64]` | Continuous |
| `Column.Int` | `list[i64]` | Continuous (discrete with `factor`) |
| `Column.Text` | `list[str]` | Discrete |
| `Column.Bool` | `list[bool]` | Discrete (`"TRUE"` / `"FALSE"`) |
| `Column.MaybeNum` | `list[Option[f64]]` | Continuous (allows `Nothing`) |
| `Column.MaybeInt` | `list[Option[i64]]` | Continuous (discrete with `factor`; allows `Nothing`) |
| `Column.MaybeText` | `list[Option[str]]` | Discrete (allows `Nothing`) |
| `Column.MaybeBool` | `list[Option[bool]]` | Discrete (`"TRUE"` / `"FALSE"`; allows `Nothing`) |
| `Column.Date` | `list[i64]` | Continuous date (days since `1970-01-01`) |
| `Column.MaybeDate` | `list[Option[i64]]` | Continuous date (allows `Nothing`) |
| `Column.DateTime` | `list[std.time.Timestamp]` | Continuous UTC timestamp |
| `Column.MaybeDateTime` | `list[Option[std.time.Timestamp]]` | Continuous UTC timestamp (allows `Nothing`) |

Construct calendar day counts for `Column.Date` and `Column.MaybeDate` with
`ymd(year, month, day) -> Result[i64, PlotError]` (`year` in `[-9999, 9999]`,
proleptic Gregorian calendar) or `parse_date(text: &strview) -> Result[i64, PlotError]`
(`YYYY-MM-DD`).

`Table.height()` returns the row count and `Table.names()` returns
`Result[list[str], PlotError]`. `Table.share()` returns another immutable owner
of the same columns without allocating.

`records(&[T], fields=Unset.Unset) -> Result[Table, PlotError]` is the
recommended way to build a `Table` from a sequence of `@serial` classes (or
types with a handwritten [`std.serial`](serial.md) `__encode__` hook). It
streams fields through `std.serial.encode` directly into plot columns without
building an intermediate tree (via the non-constructible `RecordEncoder`
adapter):

- Scalar fields become columns under their wire names (up to 4,096 fields per
  record): `f32`/`f64` → `Num`, signed integers and `u8`/`u16`/`u32`/`u64` up
  to `i64.MAX` → `Int`, `str`, nullary `@serial` enum variants, and
  `std.bytes.Bytes`/`bytes` (canonical padded Base64 per `std.serial`) → `Text`,
  `bool` → `Bool`; `Box[T]` is transparent. `Option[T]` fields with any
  `Nothing` produce `MaybeNum`, `MaybeInt`, `MaybeText`, or `MaybeBool`; a
  column where every row is `Nothing` becomes `MaybeNum`. Handwritten encoders
  that mix integers and floats in one column widen that column to `Num` or
  `MaybeNum`.
- Pass `fields: list[str] | Unset` to select and order a subset of fields (up
  to 4,096). The builder takes ownership of the list and uses it for the
  column names. You can pass a literal such as `fields=["wt", "mpg"]?`.
  Every record must have the same set of up to 4,096 unique top-level field
  names, including unselected fields. Field order can vary between records.
  The builder tracks these names for validation and stores only selected
  values. Serialization traverses unselected values, including nested records,
  lists, sets, dictionaries, tuples, and payload enums up to depth 256.
- `WrongKind` identifies the row and includes the path supplied by the
  encoder (for example `record[0].meta`). In handwritten hooks, use
  [`std.serial.at`](serial.md#handwritten-hooks) to supply field names.
  Each row must encode as a record.
  Scalars, arrays, tuples, dictionaries (even empty ones), and derived enums
  cannot serve as rows. Selected fields cannot contain nested records,
  collections, tuples, or payload enums, or change between incompatible
  scalar kinds.
- `InvalidSetting` covers empty field names, selected unsigned values above
  `i64.MAX`, field or nesting limits, and `std.serial` faults `StackLimit`
  and `OutOfRange`. A requested field absent from the first record produces
  `UnknownColumn` with the available fields and a suggestion for a near match.
  Duplicate names produce `DuplicateColumn`. Missing or extra fields in
  later records produce `ShapeMismatch`.
- An empty input slice validates the requested names for duplicates, empty
  names, and the 4,096-column limit. It returns an empty table because there
  is no record to supply field names or types. An explicit `fields=[]?`
  validates each record and returns an empty table. Records with no fields
  also produce an empty table. `RecordEncoder.start_serial_dictionary`
  distinguishes empty dictionaries from those records.

`columns(&dict[str, list[f64]])` copies numeric columns in dictionary key order.
`rows(&[T], list[Field[T]])` evaluates typed accessors over records or tuples
and builds a `Table`; use it for derived values, non-`@serial` types, or
`date`/`datetime` columns. Construct `Field[T]` entries with `num`, `integer`,
`text`, `flag`, `date`, and `datetime` (returning `Field.Num`, `Int`, `Text`,
`Bool`, `Date`, `DateTime`); each takes a column name and an owned callback
such as `def(r: &Row) -> f64: r.x`, allocates a boxed callback, and returns
`Result[Field[T], PlotError]`. `rows` consumes the field list and retains
neither callbacks nor borrowed records.

`required_columns(mapping: &Mapping, components: &[Component]) -> Result[list[str], PlotError]`
validates the mapping and active facet structure (reporting `Conflict` or
`InvalidSetting` on invalid mappings or facets) and returns the deduplicated
list of column names strictly required from the root plot table (covering root
mappings, layers without their own `data=`, and the active facet when no layer
with its own `data=` already supplies all facet columns; `after_stat(...)`
entries are excluded).
`optional_columns(mapping: &Mapping, components: &[Component]) -> Result[list[str], PlotError]`
returns facet columns that a root-data layer uses when present in the root
table, but that are not mandatory because another layer with its own `data=`
already supplies all facet columns (returning `[]` otherwise). Pass these to
`records(&xs, fields=...)` or custom data adapters to copy only the columns a
chart uses; [`std.plot.dataframe`](plot-dataframe.md) uses both to extract only
needed columns from a Polars frame while preserving mixed-data faceting.

`ggplot(data, mapping, components) -> Result[Plot, PlotError]` consumes `data`
and eagerly validates column names, required aesthetics, column kinds, and
component settings. `Plot.plus(components)` borrows the original plot and
returns an independent `Plot`, sharing its immutable tables and copying its
mappings and components; both plots remain usable.

All layer, scale, coordinate, facet, label, theme, guide, and font constructors
return `Component` (wrapping `Layer`, `Labels`, `Theme`, `ThemeMod`,
`PositionScale`, `ColourScaleConfig`, `AestheticScale`, `ShapeScaleConfig`,
`LinetypeScaleConfig`, `Facet`, `Guides`, and `Font`). Optional parameters that
distinguish "omitted" from a default accept `Unset` (`Unset.Unset`).

## Mappings and layers

`aes(...) -> Mapping` maps column **names** (not expressions) to aesthetics:

- Position and endpoints: `x`, `y`, `xmin`, `xmax`, `ymin`, `ymax`, `xend`, `yend`
- Visual aesthetics: `colour` (alias `color`), `fill`, `alpha`, `size`, `shape`,
  `linetype`, `linewidth`
- Grouping, labels, and weights: `group`, `label`, `weight`

Supplying both nonempty `colour` and `color` returns `PlotError.Conflict`. An
empty string leaves an aesthetic unset. `x`, `y`, `colour`, `color`, `fill`,
`alpha`, `size`, `shape`, `linetype`, and `linewidth` accept
`Aes = str | Factor | AfterStat`; `group`, `label`, `weight`, `xmin`, `xmax`,
`ymin`, `ymax`, `xend`, and `yend` accept `str`:

- `str` names a column. Numeric and temporal columns are continuous; text and
  bool columns are discrete. `Int` and `MaybeInt` positions and continuous
  aesthetics convert to `f64` (subject to `f64` precision); factor labels
  preserve exact integers.
- `factor(name, levels=Nothing) -> Factor` treats a column as discrete. Without
  `levels`, numeric factors sort numerically and other levels sort lexically.
  `levels=Some([... ]?)` sets an explicit level order (levels must be distinct).
- `after_stat(name) -> AfterStat` maps a statistic computed by a layer on `y`:
  - `geom_bar`: `"count"`, `"prop"`
  - `geom_histogram`, `geom_freqpoly`: `"count"`, `"density"`, `"ncount"`,
    `"ndensity"`, `"width"` (normalized per group)
  - `geom_density`: `"density"`, `"count"`, `"scaled"`, `"ndensity"`

`after_stat` on other aesthetics, `factor` on continuous-only aesthetics
(`alpha`, `size`, `linewidth`), and unimplemented aesthetic slots (`linewidth`,
`weight`) return `PlotError.InvalidSetting`.

Constants belong on a geom (`geom_point(colour="red")`), not in `aes()`. When
`aes(colour="red")` names a missing column that is a valid colour, `UnknownColumn`
suggests passing it as a geom setting; near-miss column names receive a
did-you-mean hint.

Every geom accepts `data=`, `mapping=`, and `inherit_aes=`. Omitted `data` uses
the plot table; supplied `data` is an owned `Table` and may have different
columns and row counts. A layer mapping overrides only its nonempty aesthetics;
use `inherit_aes=False` to start from an empty mapping. Reference-line geoms
(`geom_hline`, `geom_vline`, `geom_abline`) default to `inherit_aes=False`; all
other geoms default to `inherit_aes=True`.

| Constructor | Required / key aesthetics | Notable parameters and defaults |
| --- | --- | --- |
| `geom_point` | `x`, `y` | `size` (diameter mm, default 1.5), `shape: Shape`, `alpha`, `colour`/`color`, `position` (`Identity`) |
| `geom_jitter` | `x`, `y` | `width`, `height`, `seed=42u64`, `size`, `shape: Shape`, `alpha`, `colour`/`color` |
| `geom_line` | `x`, `y` (sorted by `x` per group) | `linewidth` (mm, default 0.5), `linetype`, `alpha`, `colour`/`color` |
| `geom_path` | `x`, `y` (input order per group) | `linewidth` (0.5), `linetype`, `alpha`, `colour`/`color` |
| `geom_step` | `x`, `y` (sorted by `x` per group) | `direction=StepDirection.Hv` (`Hv`, `Vh`, `Mid`), `linewidth` (0.5), `linetype`, `alpha`, `colour`/`color` |
| `geom_area` | `x`, continuous `y` | `fill`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha`, `position` (`Stack`) |
| `geom_col` | `x`, continuous `y` | `fill`, `colour`/`color`, `width` (0.9), `alpha`, `position` (`Stack`) |
| `geom_bar` | `x` (omit `y` or use `after_stat`) | `fill`, `colour`/`color`, `width` (0.9), `alpha`, `position` (`Stack`) |
| `geom_histogram` | continuous `x` (omit `y` or `after_stat`) | `bins` (30, 1–10,000), `binwidth`, `boundary`, `center`, `fill`, `colour`/`color`, `alpha`, `position` (`Stack`) |
| `geom_freqpoly` | continuous `x` (omit `y` or `after_stat`) | `bins` (30, 1–10,000), `binwidth`, `boundary`, `center`, `linewidth` (0.5), `linetype`, `alpha`, `colour`/`color`, `position` (`Identity`) |
| `geom_density` | continuous `x` (omit `y` or `after_stat`) | `adjust=1.0`, `bw`, `n=512` (`[2, 2048]`), `trim=False`, `fill`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha`, `position` (`Identity`) |
| `geom_boxplot` | optional `x`, continuous `y` | `width` (0.75), `coef=1.5`, `outlier_colour`/`outlier_color`, `outlier_size` (1.5), `outlier_shape=Shape.Circle`, `outlier_alpha` (1.0), `fill`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha`, `position` (`position_dodge2()`) |
| `geom_violin` | optional `x`, continuous `y` | `width` (0.9), `scale=ViolinScale.Area` (`Area`, `Count`, `Width`), `trim=True`, `adjust=1.0`, `bw`, `fill`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha`, `position` (`position_dodge2(padding=0.0)`) |
| `geom_errorbar` | `x`, `ymin`, `ymax` | `width` (0.2), `linewidth` (0.5), `linetype`, `alpha`, `colour`/`color` |
| `geom_linerange` | `x`, `ymin`, `ymax` | `linewidth` (0.5), `linetype`, `alpha`, `colour`/`color` |
| `geom_pointrange` | `x`, continuous `y`, `ymin`, `ymax` | `fatten=4.0` (`(0, 100]`), `shape: Shape`, `linewidth` (0.5), `linetype`, `alpha`, `colour`/`color`, `position` (`Identity`) |
| `geom_ribbon` | continuous `x`, `ymin`, `ymax` | `fill`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha` (0.3) |
| `geom_smooth` | continuous `x`, continuous `y` | `method=Smooth.Loess` (`Loess`, `Lm`), `se=True`, `level=0.95`, `n=80`, `span=0.75` (`(0, 10]`), `degree=2` (`1` or `2`), `colour`/`color` (`#3366FF`), `fill` (`#999999`), `linewidth` (1.0), `linetype`, `alpha` (0.4) |
| `stat_summary` | `x`, continuous `y` | `fun=SummaryFun.MeanSe`, `mult=1.0`, `geom=SummaryGeom.Pointrange`, `colour`/`color`, `fill`, `size`, `linewidth` (0.5), `width` (0.2), `alpha`, `position` (`Identity`) |
| `geom_tile` | `x`, `y` | `width`, `height` (`(0, 1e100]`), `fill`, `colour`/`color`, `linewidth` (0.1), `linetype`, `alpha` |
| `geom_raster` | `x`, `y` | `fill`, `hjust=0.5`, `vjust=0.5`, `alpha` |
| `geom_rect` | continuous `xmin`, `xmax`, `ymin`, `ymax` | `fill`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha` |
| `geom_hline` | `yintercept` or mapped `y` | `yintercept: f64 \| i64 \| list[f64]`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha`, `inherit_aes=False` |
| `geom_vline` | `xintercept` or mapped `x` | `xintercept: f64 \| i64 \| list[f64]`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha`, `inherit_aes=False` |
| `geom_abline` | — | `slope=1.0`, `intercept=0.0`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha=1.0`, `inherit_aes=False` |
| `geom_segment` | `x`, `y`, `xend`, `yend` | `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha` |
| `geom_text` | `x`, `y`, mapped or constant `label` | `label`, `colour`/`color`, `size` (3.88 mm), `alpha`, `hjust` (0.5), `vjust` (0.5), `nudge_x`/`nudge_y` (0.0), `angle` (0.0), `family`, `face=Face.Plain` |
| `geom_label` | `x`, `y`, mapped or constant `label` | `label`, `colour`/`color`, `fill`, `size` (3.88 mm), `alpha`, `hjust` (0.5), `vjust` (0.5), `nudge_x`/`nudge_y` (0.0), `label_padding=0.25`, `label_r=0.15`, `label_size=0.25` (each `[0, 10]`), `family`, `face=Face.Plain` |

Every geom accepts `na_rm: bool = False`, and numeric settings accept `f64 | i64`.
`size` and `linewidth` must lie in `(0, 100]` mm, `alpha` in `[0, 1]`, and bar,
boxplot, violin, or error-bar `width` in `(0, 1]` (`geom_tile` accepts positive
`width` and `height` up to `1e100`).

### Grouping, positions, binning, distributions, and smoothing

Default groups follow the interaction of discrete mappings; an explicit `group`
replaces this rule. Position adjustments use `Position` (`Identity`, `Stack`,
`Dodge`, `Fill`, `DodgeWidth(f64)`, `Dodge2(Option[f64], f64, Preserve)`,
`Jitter(Option[f64], Option[f64], u64)`):

- `position_identity()`, `position_stack()`, and `position_fill()` place layers
  directly, stack positive and negative values separately in reverse group order
  (matching the top-to-bottom legend), or normalize stacks to unit height.
  Stacked areas split at interpolated zero crossings. Each outline follows
  the edge away from its baseline, including below zero.
- `position_dodge(width=Unset.Unset)` (`width` in `(0, 1e100]`) reserves one
  slot for every group at each `x`.
- `position_dodge2(width=Unset.Unset, padding=0.1, preserve=Preserve.Total)`
  dodges variable-width groups such as boxplots (`padding` in `[0, 1)`;
  `Preserve.Total` keeps constant total width across `x` buckets, while
  `Preserve.Single` keeps constant element width).
- `position_jitter(width=Unset.Unset, height=Unset.Unset, seed=42u64)` adds
  deterministic uniform noise via a seeded `std.random` generator (`width` and
  `height` in `[0, 1e100]`, defaulting to `0.4` times data resolution).
  `geom_jitter(...)` is shorthand for `geom_point(position=position_jitter(...))`.
  SVG and PNG apply point opacity per marker, so overlapping points accumulate
  opacity.

Histogram and frequency-polygon bins span the finite `x` range (or the range
aligned to `boundary` or `center`; setting both returns `Conflict`). Supply
`binwidth` (`(0, 1e100]`) or `bins` (1–10,000, default 30 with a note). At most
10,000 bins may be produced. Bins are left-closed/right-open, with the final bin
including the maximum; identical values form a unit-width bin centred on that
value, and empty histogram bins produce no rectangles. Count, bin, and density
layers require discrete colour/fill mappings; an explicit group mixing different
mapped colours reports `Conflict`.

`geom_density` and `geom_violin` estimate Gaussian kernel densities using R's
`stats::bw.nrd0` Silverman rule-of-thumb bandwidth scaled by `adjust` (`> 0`),
or an explicit positive `bw`. `geom_density` evaluates over `n` grid points
(`[2, 2048]`, default 512) and extends `3 * bw` past the data unless
`trim=True`. `geom_violin` scales half-widths by `ViolinScale.Area` (equal area
across violins), `ViolinScale.Count` (proportional to observation count), or
`ViolinScale.Width` (equal maximum width). `geom_boxplot` draws quartiles with
whiskers extending to the furthest data point within `coef * IQR` (`coef >= 0`)
and plots points beyond the whiskers as outliers.

`geom_smooth` defaults to `Smooth.Loess` (tricube-weighted local regression with
`span=0.75` in `(0, 10]` and `degree=2` in `{1, 2}`); inputs with more than 250
finite observations fit on an interpolation grid and note interpolation.
`Smooth.Lm` fits ordinary least squares. Both evaluate over `n` grid points
(`[2, 1000]`) and, when `se=True`, draw a pointwise Student-t confidence band at
`level` (`(0, 1)`). The band uses the first valid row’s mapped `alpha` in each
group, or 0.4 without a mapping; an explicit `alpha` overrides the mapping.
Rendering records a method note. Groups with insufficient degrees of freedom
omit the band with a note, and groups with fewer than 2 distinct `x` values are
skipped with a note.

`stat_summary` aggregates continuous `y` per `(x, group)` using `SummaryFun`
(`Mean`, `Median`, `MeanSe`, `MeanSdl`, `MedianHilow`, `MinMax`) with
non-negative `mult` (multiplier for standard error or standard deviation) and
draws with `SummaryGeom` (`Pointrange`, `Point`, `Line`, `Col`, `Errorbar`,
`Linerange`). See [uncertainty and intervals](plot-intervals.md) for details.

`geom_tile` and `geom_raster` infer default cell widths and heights from the
smallest positive spacing along each axis (`1.0` for discrete axes); `geom_rect`
draws explicit continuous rectangles with `xmin <= xmax` and `ymin <= ymax`.

Rows with missing, non-finite, or scale-excluded mapped values are omitted and
counted in returned notes; `na_rm=True` silences the note. Diagnostic counts
saturate at `i64.MAX`; semantic counts, groups, and numeric aggregates do not.
Missing values interrupt lines, paths, steps, and ribbons within a group.
Numeric data magnitudes above `1e100` are rejected.

## Colours, scales, and guides

Colour strings accept all 657 lowercase R/X11 colour names, `grey0`–`grey100` /
`gray0`–`gray100`, `transparent`, and case-insensitive hex `#RRGGBB` or `#RRGGBBAA`.

Scales train across all layers, so a category or value maps consistently
everywhere; mixing discrete and continuous data on one scale returns
`WrongKind`. The last scale component for an aesthetic wins.

- **Position scales:** `scale_{x,y}_continuous`, `_discrete`, `_date`,
  `_datetime`, `_log10`, `_sqrt`, `_reverse`, plus `xlim`, `ylim`, and `lims`,
  with Wilkinson extended breaks, automatic calendar breaks, `LabelFormat`
  formatters, `strftime` date labels, and `expand`.
- **Colour and fill scales:** default discrete HCL hue (`scale_{colour,color,fill}_hue`),
  default continuous RGB gradient (`_gradient`), diverging `_gradient2`,
  multi-stop `_gradientn`, perceptual `_viridis_d`/`_viridis_c` (`Viridis`),
  greyscale `_grey`/`_gray`, ColorBrewer `_brewer` and continuous `_distiller`
  (`Brewer`), named `_manual`, and pass-through `_identity`. Continuous
  colour/fill scales draw a gradient colourbar guide.
- **Other aesthetic scales:** `scale_size` / `scale_size_continuous` /
  `scale_size_identity`, `scale_alpha` / `scale_alpha_continuous` /
  `scale_alpha_identity`, `scale_shape` / `scale_shape_discrete` /
  `scale_shape_manual` / `scale_shape_identity` (`Shape`), and `scale_linetype`
  / `scale_linetype_discrete` / `scale_linetype_manual` /
  `scale_linetype_identity` (`Linetype`).
- **Guides:** `guides(...)` customizes or hides individual legends and
  colourbars via `GuideSpec`, `guide_none()`, `guide_legend(...)`, and
  `guide_colourbar(...)` / `guide_colorbar(...)`.

Legends are generated automatically from active non-position mappings (except
identity scales, which default to `guide=False`). Discrete colour and shape
scales with the same title and levels merge into one legend, as do identical
colour and fill scales. See [scales and guides](plot-scales.md) for full
signatures, enums, interpolation, and validation rules.

## Labels, coordinates, facets, and themes

`labs(title=, subtitle=, caption=, tag=, x=, y=, colour=, color=, fill=, size=, alpha=, shape=, linetype=)`
overrides nonempty labels; default axis and legend titles come from scale names
or mapped column names (or `after_stat` names). Later nonempty settings win;
supplying both `colour` and `color` in one call returns `Conflict`. Convenience
helpers: `xlab(label)`, `ylab(label)`, and `ggtitle(label, subtitle="")`.

Only one coordinate component is allowed per plot (`Conflict` otherwise):

- `coord_cartesian(xlim=, ylim=, expand=True)` clips and zooms **after**
  statistics in original data units.
- `coord_flip(xlim=, ylim=, expand=True)` swaps the displayed horizontal and
  vertical axes after scale training.
- `coord_fixed(ratio=1.0, xlim=, ylim=, expand=True)` locks the physical y-to-x
  aspect ratio per data unit (`ratio` in `(0, 1e6]`).

`facet_wrap` and `facet_grid` split layers into labelled panels with single or
multiple variables, fixed or free scales, `Labeller` choices, optional margins
panels (`margins=True`), and optional proportional panel sizing (`space=` in
`facet_grid`). See [facets](plot-facets.md).

### Complete themes and `theme(...)`

Complete themes set the visual style and reset prior `theme(...)` edits:
`theme_grey` (default, alias `theme_gray`), `theme_bw`, `theme_minimal`,
`theme_classic`, `theme_light`, `theme_dark`, `theme_void`, and `theme_linedraw`.
Every complete theme accepts `base_size` (`[1, 100]` pt, default `11`),
`base_family` (default Liberation Sans stack), `ink`, `paper`, and
`legend_position` (`Legend.Right`, `Left`, `Top`, `Bottom`, `Hidden`; default
`Right`).

`theme(...)` modifies individual elements on top of the active complete theme,
following ggplot2's element inheritance tree:

- Layout scalars: `legend_position: Legend`, `panel_spacing` (`[0, 1000]` pt, gap between facet panels), `plot_margin` (`[0, 1000]` pt)
- Text elements (`TextElement = ElementText | ElementBlank | Unset`): `text`,
  `title`, `plot_title`, `plot_subtitle`, `plot_caption`, `plot_tag`,
  `axis_title`, `axis_title_x`, `axis_title_y`, `axis_text`, `axis_text_x`,
  `axis_text_y`, `legend_title`, `legend_text`, `strip_text`, `strip_text_x`,
  `strip_text_y` (combined top facet strips use `strip_text_x`; `strip_text_y`
  is inherited for vertical side strips)
- Line elements (`LineElement = ElementLine | ElementBlank | Unset`): `line`,
  `axis_line`, `axis_line_x`, `axis_line_y`, `axis_ticks`, `axis_ticks_x`,
  `axis_ticks_y`, `panel_grid`, `panel_grid_major`, `panel_grid_major_x`,
  `panel_grid_major_y`, `panel_grid_minor`, `panel_grid_minor_x`,
  `panel_grid_minor_y`
- Rectangle elements (`RectElement = ElementRect | ElementBlank | Unset`):
  `rect`, `plot_background`, `panel_background`, `panel_border` (pass
  `fill="transparent"` when overriding a theme whose `rect` has an opaque fill),
  `legend_background`, `legend_key`, `strip_background`

Construct element overrides with:

- `element_text(family="", face=, colour="", color="", size=, hjust=, vjust=, angle=, margin=)`
  (`size` in `[1, 100]` pt, `hjust`/`vjust`/`angle` within `±1e6`, `margin` in
  `[0, 1000]` pt, `Face.Plain | Bold | Italic | BoldItalic`). `family`, `face`,
  `colour`/`color`, `size`, and `angle` apply to all text elements; `hjust`
  aligns `plot_title`, `plot_subtitle`, `plot_caption`, `axis_title_x`, and
  `strip_text_x`; `margin` sets spacing in points around titles, captions, axis
  titles, and facet strips; `vjust` is validated and inherited in the theme tree
  (use `geom_text(vjust=...)` or `geom_label(vjust=...)` for per-label vertical
  anchoring).
- `element_line(colour="", color="", linewidth=, linetype=)` (`linewidth` in `[0, 100]`, `Linetype`)
- `element_rect(fill="", colour="", color="", linewidth=, linetype=)` (`linewidth` in `[0, 100]`)
- `element_blank()` suppresses drawing of that element (explicit child overrides
  in `theme(...)` un-blank their own subtree)

### Text metrics, fonts, and layout preflight

Text measurement uses bundled Liberation Sans 2.1.5 advance widths and kerning
pairs (Regular and Bold across ASCII, Latin-1, Latin Extended-A, Greek, and
common plotting symbols, with fallback advances for wider scalars). Bundled
Liberation Sans 2.1.5 subset TrueType outlines supply glyph curves for PNG
rendering and for SVG with `text=Text.Paths`.

To render with another TrueType (`.ttf`) font, load it with
`font_file(path, family="") -> Result[Font, PlotError]` (up to 64 MiB; omitting
`family` extracts the font's name table entry) and attach it with
`use_font(font) -> Component`. `Font.share()` returns another immutable owner
without copying the font bytes, and `Font.family()` returns the resolved family
name. When rendering `Text.Paths` or PNG, characters missing from the active
font render as `.notdef` and append a note to the returned notes list.

With `text=Text.Font` (default), SVG text declares
`Liberation Sans, Arial, Helvetica, sans-serif` (or `base_family` / loaded font
family) and emits `textLength` with `lengthAdjust="spacingAndGlyphs"` so
planned bounding boxes hold even when a viewer substitutes a fallback font. With
`text=Text.Paths`, text is emitted as vector `<path>` outlines so rendering is
independent of viewer fonts.

Layout plans all titles, subtitles, captions, tags, wrapped or rotated tick
labels, legends, and facet panels before writing any output. Word wrapping
splits at word boundaries and splits overlong words between Unicode scalars;
explicit newlines start new lines. Tick boxes must not overlap. If elements
cannot fit, rendering returns `InvalidSetting` before writing to the supplied
writer; increase dimensions, shorten labels, use fewer breaks, or move/hide the
legend. Complex-script shaping is not supported.

## Output and failures

`plot.save(path, width=6.0, height=4.0, units=Units.In, dpi=300.0, text=Text.Font)`
writes an `.svg` or `.png` file (selected by extension) and returns
`Result[list[str], PlotError]`. `plot.write_svg(&mut writer, width=6.0, height=4.0, units=Units.In, dpi=300.0, text=Text.Font)`
streams SVG to any [`std.io.Writer`](io.md) and returns notes.
`plot.write_png(&mut writer, width=6.0, height=4.0, units=Units.In, dpi=300.0)`
renders to an anti-aliased RGBA pixel buffer via a pure-Plenty scanline
rasteriser and encodes PNG through [`std.image`](image.md). `Text` accepts
`Text.Font` or `Text.Paths` (ignored for PNG, which always rasterises glyph
outlines).

`width`, `height`, and `dpi` accept `f64 | i64`, and all three output methods
borrow `self` so a plot can be rendered repeatedly. `Units` supports `In`, `Cm`,
`Mm`, and `Px`; `dpi` must be finite and positive and converts between physical
units and pixels. Physical dimensions must be 2–100 inches per axis. PNG output
additionally enforces a maximum of 16,384 × 16,384 pixels and a 256 MiB pixel
buffer.

SVG rendering writes fragments directly to the writer and flushes it (`save`
uses a 16 KiB buffer) rather than materialising the whole document in memory.
Output is byte-for-byte deterministic for identical inputs and toolchain:
two-decimal SVG coordinates, fixed element order, sequential IDs, fixed PNG
compression level, and no timestamps or host font discovery.

`save` truncates an existing destination before layout preflight and is not
atomic; for transactional publication, write to a temporary file and rename on
success.

All errors are returned as `PlotError` (no library messages are printed, and all
allocations are fallible):

| Variant | Meaning |
| --- | --- |
| `Allocation(AllocError)` | Memory allocation failure |
| `Write(i64, StreamError)` | Stream write failure (`i64` is bytes written in the failing fragment) |
| `Io(StreamError)` | File open, flush, or close failure |
| `UnknownColumn(str)` | Mapped, facet, or `records` `fields=` column absent from table/record |
| `DuplicateColumn(str)` | Duplicate column or field name in `table` or `records` |
| `ShapeMismatch(str)` | Unequal column lengths, cross-row missing/extra fields in `records`, or mismatched `breaks`/`labels` or `colours`/`values` lengths |
| `MissingAesthetic(str)` | Required aesthetic missing for a layer |
| `WrongKind(str)` | Discrete/continuous kind mismatch, or non-record/nested/incompatible field kind in `records` |
| `Conflict(str)` | Conflicting spellings or components (`colour`+`color`, two coords, `boundary`+`center`, etc.) |
| `InvalidSetting(str)` | Out-of-range parameter, unknown colour, malformed font, XML-forbidden text, `records` limit/range/empty-name failure, or insufficient layout space |

## Current scope

Phases 1–4 of the [plotting proposal](../../proposals/std-plot.md) are
implemented: the core layered grammar, `@serial` `records()`,
`required_columns`, the separate [`std.plot.dataframe`](plot-dataframe.md)
bridge with `Expr` aesthetics, 27 geoms plus `stat_summary`, position,
temporal, colour, identity, and aesthetic scales, `guides(...)`, 8 complete
themes plus `theme(...)`, multi-variable facets with `Labeller` and `margins`,
bundled Liberation Sans metrics and subset outlines, custom `.ttf` loading,
deterministic streaming SVG (`Text.Font` and `Text.Paths`), and pure-Plenty PNG
rendering.

Planned future work in the [backlog](../../backlog.md) covers 2D and quantile
geoms (`contour`, `density_2d`, `bin_2d`, `hex`, `polygon`, `quantile`), binned
and secondary-axis scales, and polar/radial/transformed coordinates.

## Acknowledgements

- [ggplot2](https://ggplot2.tidyverse.org/) and Hadley Wickham's
  [A Layered Grammar of Graphics](https://vita.had.co.nz/papers/layered-grammar.html)
  provide the modelled API names, layered composition, aesthetic mappings,
  grouping, and stacked-bar semantics; no ggplot2 R code or data ships.
- [Liberation Sans](https://github.com/liberationfonts/liberation-fonts) 2.1.5
  supplies the bundled advance-width and kerning tables and subset TrueType
  glyph outlines, under the SIL Open Font License 1.1.
- [Viridis / matplotlib colormaps](https://bids.github.io/colormap/)
  (Nathaniel J. Smith, Stefan van der Walt, and Eric Firing) supply the bundled
  RGB stops, under CC0 1.0 Public Domain.
- [ColorBrewer 2.0](https://colorbrewer2.org/) by Cynthia Brewer, Mark Harrower,
  and The Pennsylvania State University supplies the bundled qualitative,
  sequential, and diverging palettes, under the Apache-2.0 licence.
- R / X11 `rgb.txt` named colour definitions supply the 657 lowercase named
  colours.
- Justin Talbot, Sharon Lin, and Pat Hanrahan,
  ["An Extension of Wilkinson's Algorithm for Positioning Tick Labels on Axes"](https://vis.stanford.edu/papers/tick-labels)
  (IEEE TVCG, 2010), describes the published extended axis-labeling algorithm
  implemented for automatic continuous breaks.
- William S. Cleveland, "Robust Locally Weighted Regression and Smoothing
  Scatterplots" (*JASA* 74, 1979), and R's `stats::loess` defaults describe the
  tricube-weighted local regression method implemented for `geom_smooth`.
- B. W. Silverman, *Density Estimation for Statistics and Data Analysis* (1986),
  and R's `stats::bw.nrd0` describe the rule-of-thumb bandwidth selector used by
  `geom_density` and `geom_violin`.
- Howard Hinnant's [date algorithms](https://howardhinnant.github.io/date_algorithms.html)
  (`days_from_civil` / `civil_from_days`) describe the proleptic Gregorian
  calendar conversions used for date and datetime axes.
