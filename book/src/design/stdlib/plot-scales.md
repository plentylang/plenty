# Plot scales and guides

[`std.plot`](plot.md) trains shared scales across every layer's effective data
and mapping. The last scale component for an aesthetic wins, including
components added with `plus`. Scale names supply axis and legend titles; `labs`
and guide titles override them.

```plenty
import std.bytes
import std.io
import std.plot as gg
from std.bytes import BytesError
from std.plot import Column, LabelFormat, PlotError

def main() -> Result[(), AllocError | IoError | PlotError | BytesError]:
    data = gg.table([
        ("requests", Column.Num([10.0, 100.0, 1000.0, 10000.0]?)),
        ("latency", Column.Num([2.0, 3.0, 5.0, 9.0]?)),
        ("share", Column.Num([0.15, 0.35, 0.65, 0.90]?)),
    ]?)?
    chart = gg.ggplot(data, gg.aes("requests", "latency", colour="share"), [
        gg.geom_point(size=3),
        gg.scale_x_log10(
            name="Requests per second",
            breaks=Some([10.0, 1000.0]?),
            labels=Some(["10", "1k"]?),
        ),
        gg.scale_y_continuous(name="Latency (ms)", limits=(0.0, 10.0)),
        gg.scale_colour_viridis_c(name="Share", labels=LabelFormat.Percent),
    ]?)?
    mut output = std.io.cursor(std.bytes.empty()?)
    drop(chart.write_svg(&mut output)?)
    svg = output.data.to_text()?
    print(">1k<" in svg, "Latency (ms)" in svg, "linearGradient" in svg, "%" in svg)?
    Ok(())
```
```output
True True True True
```

## Continuous position scales

`scale_x_continuous` and `scale_y_continuous` accept:

- `name: str = ""`
- `breaks: Option[list[f64]] = Nothing`
- `labels: Option[list[str]] | LabelFormat = Nothing`
- `limits: (f64, f64) | Unset = Unset.Unset`
- `transform: Transform = Transform.Identity` (`Identity`, `Log10`, `Sqrt`, `Reverse`)
- `expand: (f64, f64) | Unset = Unset.Unset`

`scale_{x,y}_log10`, `scale_{x,y}_sqrt`, and `scale_{x,y}_reverse` select those
transforms directly with the same parameters (except `transform`).

Breaks and limits are specified in original data units; ticks are placed in
transformed space and labelled in original units. Explicit string `labels`
require explicit `breaks` of equal length. Breaks must be distinct, finite,
within `±1e100`, and inside the transform domain; pass `breaks=Some([]?)` to
hide ticks. Limits must be finite, increasing, within `±1e100`, and inside the
transform domain.

When `breaks` is omitted, automatic ticks use Wilkinson's extended axis-labeling
algorithm (Talbot, Lin, and Hanrahan 2010), scoring candidate 1/2/2.5/3/4/5
multiples by simplicity, coverage, and target density (~5 ticks).

### Label formatting

Continuous position, colour/fill, size, and alpha scales accept a `LabelFormat`
value for `labels=`:

| `LabelFormat` variant | Output |
| --- | --- |
| `LabelFormat.Default` | Shortest distinguishing decimal (`g`-style, snapping near-zero to `0`) |
| `LabelFormat.Percent` | Multiplies by 100 and appends `%` |
| `LabelFormat.Comma` | Inserts thousands commas (e.g. `1,250`) |
| `LabelFormat.Dollar` | Formats with commas and leading `$` / `-$` |
| `LabelFormat.Scientific` | Compact scientific notation with trimmed trailing zeros |
| `LabelFormat.Number(accuracy)` | Rounds to multiples of positive finite `accuracy` with matching decimal places |

### Date and datetime position scales

`Column.Date` / `Column.MaybeDate` (proleptic Gregorian days since `1970-01-01`)
and `Column.DateTime` / `Column.MaybeDateTime` (`std.time.Timestamp` in UTC)
select date or datetime axes automatically. Construct date day counts with
`ymd(year, month, day) -> Result[i64, PlotError]` (`year` in `[-9999, 9999]`) or
`parse_date(text: &strview) -> Result[i64, PlotError]` (`YYYY-MM-DD`).

- `scale_x_date` and `scale_y_date` accept `name: str = ""`,
  `limits: (i64, i64) | (f64, f64) | Unset = Unset.Unset` (proleptic Gregorian
  days since `1970-01-01`, within `±1e9` days),
  `breaks: Option[list[f64]] = Nothing` (days since `1970-01-01`),
  `labels: Option[list[str]] = Nothing`, `date_breaks: str = ""`,
  `date_labels: str = ""`, and `expand: (f64, f64) | Unset = Unset.Unset`.
- `scale_x_datetime` and `scale_y_datetime` accept the same parameters, with
  `limits` preferring `(std.time.Timestamp, std.time.Timestamp)` and also
  accepting numeric UTC Unix epoch seconds (within `±8.64e13` seconds) for
  uniformity with `breaks: Option[list[f64]]`.
- Date and datetime axes do not accept continuous transforms (`log10`, `sqrt`,
  `reverse`); pairing a temporal column with a transformed scale returns
  `PlotError.WrongKind`.

When `breaks` is omitted, automatic calendar breaks choose clean year, month,
week, day, hour, minute, or second steps based on the axis span (capped at 500
breaks). Pass `date_breaks` such as `"1 month"`, `"2 weeks"`, `"5 days"`,
`"6 hours"`, `"15 mins"`, or `"30 secs"` (count in `[1, 1000000]`; date scales
accept `day`, `week`, `month`, and `year`, while datetime scales also accept
`sec`, `min`, and `hour`).

`date_labels` accepts `strftime`-style tokens: `%Y` (4-digit year), `%y`
(2-digit year), `%m` (`01`–`12`), `%d` (`01`–`31`), `%b` (short month), `%B`
(full month), `%a` (short weekday), `%H` (`00`–`23`), `%M` (`00`–`59`), `%S`
(`00`–`59`), and `%%` (literal `%`). When omitted, labels default to an
interval-appropriate format (`%Y`, `%b %Y`, `%b %d`, `%H:%M`, or `%H:%M:%S`).

### Axis expansion and limit shorthands

`expand=(mult, add)` pads each end of a non-degenerate range by
`span * mult + add` (`mult` in `[0, 10]`, `add` in `[0, 1e100]`, finite). Defaults are
`(0.05, 0.0)` for continuous axes and `(0.0, 0.6)` for discrete axes. Setting
`expand=False` on a coordinate component removes expansion on non-degenerate
ranges.

Shorthand limit components:

- `xlim(low, high)` and `ylim(low, high)` accept `f64 | i64` and set continuous
  scale limits.
- `lims(x=, y=)` accepts `(f64, f64)` for continuous limits or `list[str]` for
  discrete limits on either axis.

## Discrete position scales

`scale_x_discrete` and `scale_y_discrete` accept `name`, `limits`
(`Option[list[str]]`), `labels` (`Option[list[str]]`), and `expand`. Discrete
`limits` must contain distinct strings; they set category order, retain named
unused categories, and exclude rows in unlisted categories. `labels` must match
the resulting ordered level list. Without limits, levels follow
[mapping order](plot.md#mappings-and-layers).

## Limits, transforms, and coordinates

Scale limits remove out-of-range values **before** statistics; values outside a
transform's domain (such as non-positive values on `Log10`) are omitted too,
with removal notes unless `na_rm=True`. Missing or excluded values interrupt
lines, paths, steps, and ribbons.

Histograms and frequency polygons bin transformed `x` values. Supplied bar
heights and computed counts are transformed before stacking or dodging;
baselines sit at zero in transformed space (`1` in original units for `Log10`).

Coordinate components act **after** statistics and accept `xlim=`, `ylim=`, and
`expand=True` (all limits in original data units):

- `coord_cartesian` clips and zooms without excluding data from statistics.
- `coord_flip` swaps the displayed horizontal and vertical axes; `x` scale
  settings describe the `x` mapping.
- `coord_fixed(ratio=1.0, xlim=, ylim=, expand=True)` constrains the panel
  aspect ratio so one unit on `y` spans `ratio` times the physical length of one
  unit on `x` (`ratio` in `(0, 1e6]`).

## Colour and fill scales

Every colour scale has `scale_colour_*`, `scale_color_*`, and `scale_fill_*`
variants (`grey` scales also provide `gray` aliases). Discrete scales require
discrete data (use `factor` on numeric columns); continuous scales require
continuous data. Mismatches return `PlotError.WrongKind`.

### Discrete colour and fill scales

All discrete colour/fill scales (except `_identity`) accept `name=""`,
`na_value="grey50"` (paints missing values; `"red"` default on `grey`/`gray`;
pass `""` to omit missing rows), `limits: Option[list[str]] = Nothing`, and
`labels: Option[list[str]] = Nothing`. Palette scales use `direction: i64 = 1`
(`1` forward, `-1` reversed) verbatim from ggplot2 rather than a two-variant
enum:

| Family | Key parameters | Behavior |
| --- | --- | --- |
| `scale_*_hue` (default) | `h=(15.0, 375.0)`, `c=100`, `l=65`, `direction=1` | Evenly spaced HCL hues (`c` in `[0, 200]`, `l` in `[0, 100]`, `direction` `1` or `-1`) |
| `scale_*_manual` | `values: dict[str, str]` | Maps level labels to valid colours; every mapped/limited level must have an entry (extra entries allowed) |
| `scale_*_viridis_d` | `option=Viridis.Viridis`, `begin=0`, `end=1`, `direction=1` | Samples a Viridis colormap across `[begin, end]` (`[0, 1]`) |
| `scale_*_grey` / `_gray` | `start=0.2`, `end=0.8` | Gamma-2.2 spaced greys (`start`, `end` in `[0, 1]`) |
| `scale_*_brewer` | `palette=Brewer.Set1`, `direction=1` | ColorBrewer 2.0 palettes (qualitative palettes cycle; sequential/diverging sample across stops) |
| `scale_*_identity` | `name=""`, `na_value="grey50"`, `guide=False` | Uses valid colour strings directly from a discrete column; omits a legend unless `guide=True` |

`Viridis` variants: `Viridis`, `Magma`, `Inferno`, `Plasma`, `Cividis`.

`Brewer` variants:

- Qualitative: `Set1`, `Set2`, `Set3`, `Dark2`, `Paired`, `Pastel1`, `Pastel2`, `Accent`
- Sequential: `Blues`, `Greens`, `Greys`, `Oranges`, `Purples`, `Reds`, `YlGn`, `YlGnBu`, `YlOrBr`, `YlOrRd`
- Diverging: `RdBu`, `RdYlBu`, `RdYlGn`, `Spectral`, `PiYG`, `PRGn`, `BrBG`, `PuOr`

### Continuous colour and fill scales and colourbars

All continuous colour/fill scales accept `name=""`, `limits=(low, high)` (values
outside `[low, high]` are censored and painted with `na_value`, or omitted when
`na_value=""`), `breaks: Option[list[f64]] = Nothing`,
`labels: Option[list[str]] | LabelFormat = Nothing`, and `na_value="grey50"`:

| Family | Key parameters | Behavior |
| --- | --- | --- |
| `scale_*_gradient` (default) | `low="#132B43"`, `high="#56B1F7"` | Linear RGB interpolation between two valid named or `#RRGGBB` colours |
| `scale_*_gradient2` | `low="#832424"`, `mid="white"`, `high="#3A3A98"`, `midpoint=0.0` | Diverging two-segment RGB gradient symmetric around `midpoint` |
| `scale_*_gradientn` | `colours: list[str]`, `values: Option[list[f64]] = Nothing` | Multi-stop linear RGB gradient (`len(colours) >= 2`; optional `values` of equal length, non-decreasing in `[0, 1]`) |
| `scale_*_distiller` | `palette=Brewer.Blues`, `direction=-1` | Smoothly interpolates a ColorBrewer 2.0 palette across continuous values (`direction` `1` or `-1`) |
| `scale_*_viridis_c` | `option=Viridis.Viridis`, `begin=0`, `end=1`, `direction=1` | Continuous Viridis colormap (`begin`, `end` in `[0, 1]`) |

Non-constant continuous colour/fill scales draw a gradient colourbar guide with
9 stops by default (customizable via `guide_colourbar`) and Wilkinson (or
explicit) ticks formatted via `labels`. Constant continuous data draws a single
swatch.

## Size, alpha, shape, and linetype scales

| Constructor | Data kind | Key parameters and limits |
| --- | --- | --- |
| `scale_size` / `scale_size_continuous` | Continuous | `name`, `range=(1.0, 6.0)` (`0 < low <= high <= 100` mm), `limits`, `breaks`, `labels` (`Option[list[str]] \| LabelFormat`) |
| `scale_size_identity` | Continuous | `name=""`, `guide=False` (uses data values directly as mm in `(0, 100]`) |
| `scale_alpha` / `scale_alpha_continuous` | Continuous | `name`, `range=(0.1, 1.0)` (`0 <= low <= high <= 1`), `limits`, `breaks`, `labels` (`Option[list[str]] \| LabelFormat`) |
| `scale_alpha_identity` | Continuous | `name=""`, `guide=False` (uses data values directly as opacity in `[0, 1]`) |
| `scale_shape` / `scale_shape_discrete` | Discrete | `name`, `solid=True` (filled vs hollow markers), `limits`, `labels` |
| `scale_shape_manual` | Discrete | `values: dict[str, Shape]`, `name`, `limits`, `labels` (must cover every mapped level) |
| `scale_shape_identity` | Discrete | `name=""`, `solid=True`, `guide=False` (parses case-insensitive `"circle"`, `"triangle"`, `"square"`, `"plus"`, `"cross"`, `"diamond"`) |
| `scale_linetype` / `scale_linetype_discrete` | Discrete | `name`, `limits`, `labels` |
| `scale_linetype_manual` | Discrete | `values: dict[str, Linetype]`, `name`, `limits`, `labels` (must cover every mapped level) |
| `scale_linetype_identity` | Discrete | `name=""`, `guide=False` (parses case-insensitive `"solid"`, `"dashed"`, `"dotted"`, `"dotdash"`, `"longdash"`, `"twodash"`, `"blank"`) |

Default shapes cycle through `Shape.Circle`, `Triangle`, `Square`, `Plus`,
`Cross`, and `Diamond`. Default linetypes cycle through `Linetype.Solid`,
`Dashed`, `Dotted`, `Dotdash`, `Longdash`, and `Twodash` (`Linetype.Blank` omits
strokes). Each active non-identity scale generates a legend; discrete colour and
shape scales with the same title and levels merge into one legend.

## Guides

`guides(colour=, color=, fill=, size=, alpha=, shape=, linetype=)` configures or
hides individual guides by aesthetic (supplying both `colour` and `color`
returns `PlotError.Conflict`). Later `guides(...)` calls merge with earlier
ones, overriding only specified aesthetics. Each parameter accepts a
`GuideSpec` (`Auto`, `Hidden`, `LegendGuide`, `ColourbarGuide`), constructed
with:

- `guide_none() -> GuideSpec` hides the guide for that aesthetic.
- `guide_legend(title="", nrow=0, ncol=0, byrow=False, reverse=False, override_size=Unset.Unset, override_alpha=Unset.Unset) -> GuideSpec`:
  - `title` overrides the legend heading when nonempty.
  - `nrow` and `ncol` (`[0, 100]`, `0` automatic) arrange discrete keys into a
    multi-row or multi-column grid; `byrow=True` fills rows before columns.
  - `reverse=True` reverses key order.
  - `override_size` (`(0, 100]` mm) and `override_alpha` (`[0, 1]`) override
    key glyph size and opacity in the legend without changing the panel data.
- `guide_colourbar(title="", barwidth=Unset.Unset, barheight=Unset.Unset, nbin=9, reverse=False) -> GuideSpec` (alias `guide_colorbar`):
  - `title` overrides the colourbar heading when nonempty.
  - `barwidth` and `barheight` (`[4, 500]` pt) set colourbar dimensions.
  - `nbin` (`[2, 256]`, default `9`) sets the number of gradient colour stops.
  - `reverse=True` reverses the colourbar direction.
