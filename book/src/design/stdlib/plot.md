# `std.plot`

Read-only text inputs accept whole strings and scalar-aligned substring views; see
[Text inputs and substring views](text-input-views.md) for borrowing and native-copy contracts.

`std.plot` draws layered charts as deterministic SVG files or byte streams.
It follows the layered grammar of graphics with ggplot2-style names, runs
entirely in Plenty, and needs no plotting runtime, R installation, display
server, or external shared library. Import it with `import std.plot as gg` or
`from std.plot import ...`.

See the [plotting tutorial](../../tutorial/07-modules/26-plotting.md) for
walkthroughs, [scales and guides](plot-scales.md) for axes and palettes,
[facets](plot-facets.md) for multi-panel layouts, and
[uncertainty and intervals](plot-intervals.md) for supplied bounds.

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
| `Column.MaybeText` | `list[Option[str]]` | Discrete (allows `Nothing`) |

`Table.height()` returns the row count and `Table.names()` returns
`Result[list[str], PlotError]`. `Table.share()` returns another immutable owner
of the same columns without allocating.

`columns(&dict[str, list[f64]])` copies numeric columns in dictionary key order.
`rows(&[T], list[Field[T]])` evaluates typed accessors over records or tuples
and builds a `Table`. Construct `Field[T]` entries with `num`, `integer`,
`text`, and `flag` (returning `Field.Num`, `Int`, `Text`, `Bool`); each takes a
column name and an owned callback such as `def(r: &Row) -> f64: r.x`, allocates
a boxed callback, and returns `Result[Field[T], PlotError]`. `rows` consumes the
field list and retains neither callbacks nor borrowed records.

`ggplot(data, mapping, components) -> Result[Plot, PlotError]` consumes `data`
and eagerly validates column names, required aesthetics, column kinds, and
component settings. `Plot.plus(components)` borrows the original plot and
returns an independent `Plot`, sharing its immutable tables and copying its
mappings and components; both plots remain usable.

All layer, scale, coordinate, facet, label, and theme constructors return
`Component` (wrapping `Layer`, `Labels`, `Theme`, `ThemeMod`, `PositionScale`,
`ColourScaleConfig`, `AestheticScale`, `ShapeScaleConfig`, `LinetypeScaleConfig`,
and `Facet`). Optional parameters that distinguish "omitted" from a default
accept `Unset` (`Unset.Unset`).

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

- `str` names a column. Numeric columns are continuous; text and bool columns
  are discrete. `Int` positions and continuous aesthetics convert to `f64`
  (subject to `f64` precision); factor labels preserve exact integers.
- `factor(name, levels=Nothing) -> Factor` treats a column as discrete. Without
  `levels`, numeric factors sort numerically and other levels sort lexically.
  `levels=Some([... ]?)` sets an explicit level order (levels must be distinct).
- `after_stat(name) -> AfterStat` maps a statistic computed by a layer on `y`:
  - `geom_bar`: `"count"`, `"prop"`
  - `geom_histogram`: `"count"`, `"density"`, `"ncount"`, `"ndensity"`, `"width"`
    (normalized per group)

`after_stat` on other aesthetics, `factor` on continuous-only aesthetics
(`alpha`, `size`), and unimplemented aesthetic slots (`linewidth`, `weight`,
`xmin`, `xmax`) return `PlotError.InvalidSetting`.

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
| `geom_point` | `x`, `y` | `size` (diameter mm, default 1.5), `shape: Shape`, `alpha`, `colour`/`color` |
| `geom_line` | `x`, `y` (sorted by `x` per group) | `linewidth` (mm, default 0.5), `linetype`, `alpha`, `colour`/`color` |
| `geom_path` | `x`, `y` (input order per group) | `linewidth` (0.5), `linetype`, `alpha`, `colour`/`color` |
| `geom_col` | `x`, continuous `y` | `fill`, `colour`/`color`, `width` (0.9), `alpha`, `position` (`Stack`) |
| `geom_bar` | `x` (omit `y` or use `after_stat`) | `fill`, `colour`/`color`, `width` (0.9), `alpha`, `position` (`Stack`) |
| `geom_histogram` | continuous `x` (omit `y` or `after_stat`) | `bins` (30, 1–10,000), `binwidth`, `boundary`, `center`, `fill`, `colour`/`color`, `alpha`, `position` (`Stack`) |
| `geom_errorbar` | `x`, `ymin`, `ymax` | `width` (0.2), `linewidth` (0.5), `linetype`, `alpha`, `colour`/`color` |
| `geom_linerange` | `x`, `ymin`, `ymax` | `linewidth` (0.5), `linetype`, `alpha`, `colour`/`color` |
| `geom_ribbon` | continuous `x`, `ymin`, `ymax` | `fill`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha` (0.3) |
| `geom_smooth` | continuous `x`, continuous `y` | `method=Smooth.Lm`, `se=True`, `level=0.95`, `n=80`, `colour`/`color` (`#3366FF`), `fill` (`#999999`), `linewidth` (1.0), `linetype`, `alpha` (0.4) |
| `geom_hline` | `yintercept` or mapped `y` | `yintercept: f64 \| i64 \| list[f64]`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha` (1.0), `inherit_aes=False` |
| `geom_vline` | `xintercept` or mapped `x` | `xintercept: f64 \| i64 \| list[f64]`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha` (1.0), `inherit_aes=False` |
| `geom_abline` | — | `slope=1.0`, `intercept=0.0`, `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha` (1.0), `inherit_aes=False` |
| `geom_segment` | `x`, `y`, `xend`, `yend` | `colour`/`color`, `linewidth` (0.5), `linetype`, `alpha` |
| `geom_text` | `x`, `y`, mapped or constant `label` | `label`, `colour`/`color`, `size` (3.88 mm), `alpha`, `hjust` (0.5), `vjust` (0.5), `nudge_x`/`nudge_y` (0.0), `angle` (0.0), `family`, `face=Face.Plain` |

Every geom accepts `na_rm: bool = False`, and numeric settings accept `f64 | i64`.
`size` and `linewidth` must lie in `(0, 100]` mm, `alpha` in `[0, 1]`, and bar or
error-bar `width` in `(0, 1]`.

### Grouping, positions, binning, and smoothing

Default groups follow the interaction of discrete mappings; an explicit `group`
replaces this rule. Bar positions use `Position` (`Identity`, `Stack`, `Dodge`,
`Fill`, `DodgeWidth(f64)`), constructed with `position_identity()`,
`position_stack()`, `position_fill()`, and `position_dodge(width=Unset.Unset)`
(`width` in `(0, 1e100]`). Positive and negative stacks accumulate separately in
reverse group order (matching the top-to-bottom legend). Dodge reserves one slot
for every group at each `x`. Bar `width` is in data units.

Histogram bins span the finite `x` range (or the range aligned to `boundary` or
`center`; setting both returns `Conflict`). Supply `binwidth` (`(0, 1e100]`) or
`bins` (1–10,000, default 30 with a note). At most 10,000 bins may be produced.
Bins are left-closed/right-open, with the final bin including the maximum;
identical values form a unit-width bin centred on that value, and empty bins
produce no rectangles. Count and bin layers require discrete colour/fill
mappings; an explicit group mixing different mapped colours reports `Conflict`.

`geom_smooth(method=Smooth.Lm)` fits ordinary least squares per group over `n`
grid points (`[2, 1000]`) and, when `se=True`, draws a pointwise Student-t
confidence band at `level` (`(0, 1)`). The band uses the first valid row’s
mapped `alpha` in each group, or 0.4 without a mapping. An explicit `alpha`
overrides the mapping. Rendering records a method note. Groups
with fewer than 3 finite observations omit the band with a note, and groups with
fewer than 2 distinct `x` values are skipped with a note.

Rows with missing, non-finite, or scale-excluded mapped values are omitted and
counted in returned notes; `na_rm=True` silences the note. Diagnostic counts
saturate at `i64.MAX`; semantic counts, groups, and numeric aggregates do not.
Missing values interrupt lines, paths, and ribbons within a group. Numeric data
magnitudes above `1e100` are rejected.

## Colours, scales, and guides

Colour strings accept all 657 lowercase R/X11 colour names, `grey0`–`grey100` /
`gray0`–`gray100`, `transparent`, and case-insensitive hex `#RRGGBB` or `#RRGGBBAA`.

Scales train across all layers, so a category or value maps consistently
everywhere; mixing discrete and continuous data on one scale returns
`WrongKind`. The last scale component for an aesthetic wins.

- **Position scales:** `scale_{x,y}_continuous`, `_discrete`, `_log10`, `_sqrt`,
  `_reverse`, plus `xlim`, `ylim`, and `lims`, with Wilkinson extended breaks,
  `LabelFormat` formatters, and `expand`.
- **Colour and fill scales:** default discrete HCL hue (`scale_{colour,color,fill}_hue`),
  default continuous RGB gradient (`_gradient`), diverging `_gradient2`,
  perceptual `_viridis_d`/`_viridis_c` (`Viridis`), greyscale `_grey`/`_gray`,
  ColorBrewer `_brewer` (`Brewer`), and named `_manual`. Continuous colour/fill
  scales draw a gradient colourbar guide.
- **Other aesthetic scales:** `scale_size` / `scale_size_continuous`,
  `scale_alpha` / `scale_alpha_continuous`, `scale_shape` / `scale_shape_discrete`
  / `scale_shape_manual` (`Shape`), and `scale_linetype` / `scale_linetype_discrete`
  / `scale_linetype_manual` (`Linetype`).

Legends are generated automatically from active non-position mappings. Discrete
colour and shape scales with the same title and levels merge into one legend, as
do identical colour and fill scales. See [scales and guides](plot-scales.md) for
full signatures, enums, interpolation, and validation rules.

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
multiple variables, fixed or free scales, and optional proportional panel sizing
(`space=` in `facet_grid`). See [facets](plot-facets.md).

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
  is inherited for future vertical side strips)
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
  (use `geom_text(vjust=...)` for per-label vertical anchoring).
- `element_line(colour="", color="", linewidth=, linetype=)` (`linewidth` in `[0, 100]`, `Linetype`)
- `element_rect(fill="", colour="", color="", linewidth=, linetype=)` (`linewidth` in `[0, 100]`)
- `element_blank()` suppresses drawing of that element (explicit child overrides
  in `theme(...)` un-blank their own subtree)

### Text metrics and layout preflight

Text measurement uses bundled Liberation Sans 2.1.5 advance widths and kerning
pairs (Regular and Bold across ASCII, Latin-1, Latin Extended-A, Greek, and
common plotting symbols, with fallback advances for wider scalars). SVG text
declares `Liberation Sans, Arial, Helvetica, sans-serif` (or `base_family`) and
emits `textLength` with `lengthAdjust="spacingAndGlyphs"` so planned bounding
boxes hold even when a viewer substitutes a fallback font.

Layout plans all titles, subtitles, captions, tags, wrapped or rotated tick
labels, legends, and facet panels before writing any SVG. Word wrapping splits
at word boundaries and splits overlong words between Unicode scalars; explicit
newlines start new lines. Tick boxes must not overlap. If elements cannot fit,
rendering returns `InvalidSetting` before writing to the supplied writer;
increase dimensions, shorten labels, use fewer breaks, or move/hide the legend.
Complex-script shaping and multi-column legends are not supported.

## Output and failures

`plot.save(path, width=6.0, height=4.0, units=Units.In, dpi=300.0)` writes an
`.svg` file and returns `Result[list[str], PlotError]`. `plot.write_svg(&mut writer, ...)`
streams to any [`std.io.Writer`](io.md) and returns notes. `width`, `height`,
and `dpi` accept `f64 | i64`, and both methods borrow `self` so a plot can be
rendered repeatedly. `Units` supports `In`, `Cm`, `Mm`, and `Px`; `dpi` must be
finite and positive and converts pixel dimensions to physical units without
rasterising SVG. Dimensions must be 2–100 inches per axis.

Rendering writes SVG fragments directly to the writer and flushes it (`save`
uses a 16 KiB buffer) rather than materialising the whole document in memory.
Output is byte-for-byte deterministic for identical inputs and toolchain:
two-decimal coordinates, fixed element order, sequential IDs, and no timestamps
or host font discovery.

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
| `UnknownColumn(str)` | Mapped or facet column absent from table |
| `DuplicateColumn(str)` | Duplicate column name in `table` |
| `ShapeMismatch(str)` | Unequal column lengths or mismatched `breaks`/`labels` lengths |
| `MissingAesthetic(str)` | Required aesthetic missing for a layer |
| `WrongKind(str)` | Discrete/continuous kind mismatch for a geom or scale |
| `Conflict(str)` | Conflicting spellings or components (`colour`+`color`, two coords, `boundary`+`center`, etc.) |
| `InvalidSetting(str)` | Out-of-range parameter, unknown colour, XML-forbidden text, or insufficient layout space |

## Current scope

Milestone 1 of the [plotting proposal](../../proposals/std-plot.md) is
implemented: the core layered grammar, 15 geoms, position/colour/aesthetic
scales, 8 complete themes plus `theme(...)`, multi-variable facets, bundled
Liberation Sans metrics, and deterministic streaming SVG.

Planned later milestones in the [backlog](../../backlog.md) cover loess
smoothing, seeded jitter, broader geoms (boxplot, violin, density, tile, area,
step, and more), date/datetime scales, a Plenty PNG rasteriser with embedded
glyph outlines, reflected `records()`, a separate `std.dataframe` bridge, and
polar/radial coordinates.

## Acknowledgements

- [ggplot2](https://ggplot2.tidyverse.org/) and Hadley Wickham's
  [A Layered Grammar of Graphics](https://vita.had.co.nz/papers/layered-grammar.html)
  provide the modelled API names, layered composition, aesthetic mappings,
  grouping, and stacked-bar semantics; no ggplot2 R code or data ships.
- [Liberation Sans](https://github.com/liberationfonts/liberation-fonts) 2.1.5
  supplies the bundled advance-width and kerning tables in
  `stdlib/internal/plot_metrics.plenty`, under the SIL Open Font License 1.1.
- [Viridis / matplotlib colormaps](https://bids.github.io/colormap/)
  (Nathaniel J. Smith, Stefan van der Walt, and Eric Firing) supply the bundled
  RGB stops in `stdlib/internal/plot_colours.plenty`, under CC0 1.0 Public Domain.
- [ColorBrewer 2.0](https://colorbrewer2.org/) by Cynthia Brewer, Mark Harrower,
  and The Pennsylvania State University supplies the bundled qualitative,
  sequential, and diverging palettes in `stdlib/internal/plot_colours.plenty`,
  under the Apache-2.0 licence.
- R / X11 `rgb.txt` named colour definitions supply the 657 lowercase named
  colours in `stdlib/internal/plot_colours.plenty`.
- Justin Talbot, Sharon Lin, and Pat Hanrahan,
  ["An Extension of Wilkinson's Algorithm for Positioning Tick Labels on Axes"](https://vis.stanford.edu/papers/tick-labels)
  (IEEE TVCG, 2010), describes the published extended axis-labeling algorithm
  implemented for automatic continuous breaks.
