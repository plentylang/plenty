# Plot uncertainty, intervals, and distributions

[`std.plot`](plot.md) draws caller-supplied lower and upper bounds as well as
per-group distributions and statistical summaries.

## Supplied intervals

- `geom_errorbar` draws a vertical interval with end caps.
- `geom_linerange` draws the interval without caps.
- `geom_pointrange` draws a vertical interval with a centre point at `y`
  (marker diameter scaled by `fatten=4.0`, in `(0, 100]`, with optional `shape`
  and `position`).
- `geom_ribbon` fills the area between bounds, sorted by `x` within each group.

Map bounds with `aes(x="time", ymin="lower", ymax="upper")` (plus continuous
`y` for `geom_pointrange`). A `y` mapping is optional and ignored by
`geom_errorbar`, `geom_linerange`, and `geom_ribbon`, so they can inherit a
centre-value mapping shared with points or a line. All four accept layer
data/mapping overrides, colour, alpha, linewidth, linetype, and `na_rm`.
Ribbons also accept fill. These layers draw caller-supplied bounds rather than
estimating intervals; for fitted regression bands, use
[`geom_smooth`](plot.md#grouping-positions-binning-distributions-and-smoothing).

### Bounds and transformations

Both bounds must be continuous columns. Finite `ymin > ymax` is an error at
construction. Equal bounds are valid. Both endpoints contribute to axis
training, including in facets.

Position transforms and limits apply to each bound. A row with a missing,
non-finite, out-of-domain, or scale-excluded endpoint is omitted, with a note
unless `na_rm=True`. Use coordinate limits to clip a visible interval without
removing its data. Reversed axes and `coord_flip` preserve the interval.

Linewidth is in millimetres. Error-bar `width` is the total cap width in
transformed `x` units (category spacing for discrete `x`); it defaults to `0.2`
and must lie in `(0, 1]`. On a log `x` axis it describes a distance in log
space. To display horizontal intervals, use `coord_flip`. (`xmin` and `xmax`
mappings are used by `geom_rect`.)

### Ribbon grouping and gaps

Ribbons require continuous `x`. Discrete colour/fill mappings or an explicit
group define separate bands. Colour and fill must be constant within each
continuous segment of a group; differing styles produce a rendering error
instead of arbitrarily choosing one. Duplicate `x` values within a segment
also produce an error. Use distinct `x` values for a well-defined band.

Missing bounds at a finite `x` split a ribbon into separate polygons. A segment
needs at least two valid rows to form a polygon. Coordinates are joined by
straight edges; no smoothing, interpolation between groups, or statistical
fitting occurs. Ribbons use identity positioning, not stacking.

## Distributions and statistical summaries

When starting from raw observations rather than precomputed bounds:

- `geom_boxplot` summarizes continuous `y` per `(x, group)` (with optional `x`)
  as a box spanning the 25th–75th percentiles with a median bar, whiskers
  extending up to `coef * IQR` (`coef=1.5`, non-negative), and outlier points
  styled via `outlier_colour`/`outlier_color`, `outlier_size` (1.5 mm),
  `outlier_shape` (`Shape.Circle`), and `outlier_alpha` (1.0). Defaults to
  `width=0.75` and `position=position_dodge2()`.
- `geom_violin` draws mirrored Gaussian kernel density estimates of continuous
  `y` per `(x, group)` (with optional `x`), using R's `stats::bw.nrd0`
  bandwidth scaled by `adjust=1.0` (or explicit `bw`), `trim=True`, `width=0.9`,
  `scale=ViolinScale.Area` (`Area`, `Count`, `Width`), and
  `position=position_dodge2(padding=0.0)`.
- `stat_summary` computes `(y, ymin, ymax)` from continuous `y` per `(x, group)`
  and renders the result using `geom=SummaryGeom.Pointrange` (`Pointrange`,
  `Point`, `Line`, `Col`, `Errorbar`, `Linerange`). Groups with no finite
  observations are skipped with a note.
  `SummaryGeom.Col` uses each group's centre as the column height. Stacking
  and normalization apply after aggregation. `linewidth` sets the outline
  width in millimetres.

| `SummaryFun` variant | Centre (`y`) | Interval (`ymin`, `ymax`) |
| --- | --- | --- |
| `SummaryFun.Mean` | Sample mean | Same as centre |
| `SummaryFun.Median` | Sample median | Same as centre |
| `SummaryFun.MeanSe` (default) | Sample mean | `mean ± mult * se` (`mult=1.0`, non-negative) |
| `SummaryFun.MeanSdl` | Sample mean | `mean ± mult * sd` (`mult=1.0`, non-negative) |
| `SummaryFun.MedianHilow` | Sample median | 2.5th and 97.5th percentiles |
| `SummaryFun.MinMax` | Sample mean | Sample minimum and maximum |

See [`std.plot`](plot.md#grouping-positions-binning-distributions-and-smoothing)
for full parameter lists and dodging options.
