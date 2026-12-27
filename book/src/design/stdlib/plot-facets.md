# Plot facets

[`std.plot`](plot.md) splits a plot into labelled panels. Facets use column
names (or lists of column names), not formulas; any name containing `~` fails
with a hint.

- `facet_wrap(facets, nrow=0, ncol=0, scales=Scales.Fixed, labeller=Labeller.LabelBoth)`
  accepts `facets: str | list[str]` and wraps panels across a rectangular grid.
  `nrow` and `ncol` default to zero (automatic) and must lie in `[0, 1000]`;
  when both are nonzero, `nrow * ncol` must accommodate every panel. With
  multiple facet variables, only combinations observed in at least one complete
  layer produce panels. The 1,000-panel limit counts these observed
  combinations. Empty data keeps one panel.
- `facet_grid(rows="", cols="", scales=Scales.Fixed, space=Scales.Fixed, labeller=Labeller.LabelBoth, margins=False)`
  accepts `str | list[str]` for `rows` and `cols`. Either dimension may be
  omitted, and every row/column combination is retained, including empty
  combinations. Setting `margins=True` appends an `(all)` margin row, column,
  and grand-total panel containing all rows across the marginalized dimension
  while keeping any literal `"(all)"` data value distinct.

At least one facet variable must be named, and all facet variable names across
`rows` and `cols` must be nonempty and distinct. Levels sort by mapping order:
text lexically, numbers numerically. Missing or non-finite facet values form a
separate `(missing)` panel rather than being discarded; a literal string
`"(missing)"` remains distinct. `Labeller` controls strip headings:

- `Labeller.LabelBoth` (default) displays `name = value` entries
  (comma-separated within a dimension, newline-separated between `rows` and
  `cols`).
- `Labeller.LabelValue` displays only the `value` labels.

The last facet component wins, including when added with `plus`.

## Layers and statistics

Facet columns are read from each layer's effective table independently of `aes`.
At least one layer must contain every requested facet variable. A layer missing
a facet variable repeats across all levels of that variable (for example, a
reference line without a `site` column appears in every panel). A layer with
only one grid dimension repeats across the missing dimension.

Counts, histogram bins, densities, boxplots, violins, summaries, smooth fits,
and bar positions are computed separately per panel. Non-position scales
(colour, fill, size, alpha, shape, linetype) train across all layers and panels
and share one legend. Position scales train before statistics, and their final
ranges include panel-specific counts, stacks, smooth bands, and interval bounds.

## Fixed, free, and proportional panels

Both constructors accept `scales=Scales.Fixed` (default), `Free`, `FreeX`, or
`FreeY`.

For `facet_wrap`, free axes train independently per panel. For `facet_grid`, `x`
scales are shared within each column and `y` scales within each row even when
free, preserving grid alignment. Explicit scale or coordinate limits apply to
every panel, and discrete scale limits retain their explicit order. Fixed
histogram `x` scales share common bin boundaries; free `x` scales bin
independently within each scale group.

`facet_grid` also accepts `space=Scales.Fixed` (default), `Free`, `FreeX`, or
`FreeY`. When `space` is free on an axis, column widths or row heights scale
proportionally to each column or row's displayed axis span after reserving
space for axes and labels. Every panel must be at least 40 pt on each axis.

`coord_flip` swaps displayed axes after scale training; `FreeX` always refers to
the `x` mapping, so its displayed direction flips accordingly.

## Layout and limits

All panel layouts are preflighted before any SVG or PNG is written, with common
panel margins so plotting areas align. Axis titles and ticks repeat per panel;
plot title, subtitle, caption, tag, and legends appear once. Increase output
dimensions when panels or labels cannot fit; panels are never silently omitted.

At most 1,000 panels are supported (including margin panels when
`margins=True`). Explicit facet level ordering beyond column ordering and
interior-axis suppression are not supported.

Rendering materialises panel tables with fallible allocations and shares text
values; panels selecting every row share the original table. Broadcast layers
repeat their prepared geometry, so memory and preparation time grow with panel
count and repeated rows. SVG fragments stream directly to the writer.
