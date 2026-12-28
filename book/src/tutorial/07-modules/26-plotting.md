# Draw a chart

[`std.plot`](../../design/stdlib/plot.md) turns data into SVG or PNG charts
without an external plotting program. Its names follow
[ggplot2](https://ggplot2.tidyverse.org/). A plot combines a table, mappings
from column names to visual properties, and a list of layers and styling
choices.

Save the chart as an SVG and check the rendering notes:

```plenty
import std.plot as gg
from std.plot import Column, PlotError

def main() -> Result[(), AllocError | IoError | PlotError]:
    data = gg.table([
        ("hour", Column.Num([9.0, 12.0, 15.0]?)),
        ("temperature", Column.Num([16.0, 22.0, 20.0]?)),
    ]?)?
    chart = gg.ggplot(data, gg.aes("hour", "temperature"), [
        gg.geom_line(colour="navy"),
        gg.geom_point(colour="navy", size=2),
        gg.labs(title="Afternoon temperatures", x="Hour", y="Degrees C"),
        gg.theme_minimal(),
    ]?)?
    notes = chart.save("temperatures.svg")?
    print(notes)?
    Ok(())
```
```output
[]
```

{{#chart temperatures.svg Line chart showing 16 °C at 09:00, 22 °C at noon, and 20 °C at 15:00.}}

Open the file in a browser or include it in a document. Saving borrows the chart,
so you can save it again at another size or format: pass a `.png` path (for
example `chart.save("temperatures.png", dpi=150)?`) for a raster PNG, or
`text=gg.Text.Paths` on SVG output to embed vector glyph outlines instead of
viewer-dependent text. The default size is 6 by 4 inches. Set `width`,
`height`, and `units` to change it. To stream output to a writer, use
`chart.write_svg(&mut output)?` or `chart.write_png(&mut output)?`.

The distinction between **mapping** and **setting** matters. `aes(colour="kind")`
looks up a column and creates a colour scale and legend. `geom_point(colour="navy")`
uses one constant colour. Unknown column names fail when the plot is constructed.

## Plot your own records

Annotate a class with `@serial` (which asks the compiler to generate field
serialization hooks; see
[decode configuration into classes](30-typed-configuration.md) and
[derived serialization](../../design/stdlib/serial-derive.md)) and pass a slice
of records to `gg.records` to build a table directly from its scalar field
names. Pass `fields=["region", "amount"]?` to choose columns and their order.
You can leave out nested collections. Every row must have the same field
names, including the ones you leave out.

```plenty
import std.plot as gg
from std.plot import PlotError

@serial
class Sale:
    region: str
    amount: f64

def main() -> Result[(), AllocError | IoError | PlotError]:
    sales = [Sale("North", 12.0), Sale("South", 18.0), Sale("North", 5.0)]?
    data = gg.records(&sales)?
    base = gg.ggplot(data, gg.aes("region", "amount", fill="region"), [
        gg.geom_col(),
        gg.scale_fill_manual({"North": "navy", "South": "#D55E00"}?),
        gg.theme_minimal(),
    ]?)?
    labelled = base.plus([gg.labs(title="Sales by region", y="Sales")]?)?
    notes = labelled.save("sales-by-region.svg")?
    print(notes)?
    Ok(())
```
```output
[]
```

{{#chart sales-by-region.svg Sales by region. The North bar stacks 12 and 5 for a total of 17. The South bar reaches 18.}}

`geom_col` uses supplied heights and stacks rows at the same x by default. Use
`geom_bar` with no y mapping to count rows instead, `geom_histogram(binwidth=5)`
or `geom_density()` to inspect a numeric distribution, or `geom_boxplot()` and
`geom_violin()` to compare distributions across groups. For grouped bars,
`position=gg.position_dodge()` places groups side by side; for overplotted
points, `geom_jitter()` adds deterministic seeded jitter.

The named palette keeps each region's colour stable even if the input order
changes. Include every observed region; extra names are allowed. For numeric
colour mappings, choose `scale_colour_gradient`, `scale_colour_gradient2`,
`scale_colour_gradientn`, `scale_colour_distiller`, or `scale_colour_viridis_c`,
each with an automatic colourbar guide. See
[colour and fill scales](../../design/stdlib/plot-scales.md#colour-and-fill-scales)
for palettes, interpolation, identity scales, and guide customization.

`plus` leaves the original plot intact and shares its immutable data. `records`
copies field values from `@serial` classes while leaving the original records
usable. When you need derived columns (since `aes` does not evaluate strings as
expressions), non-`@serial` types, or `date`/`datetime` columns, use `rows` with
typed accessors such as `gg.num("total", def(s: &Sale) -> f64: s.amount * 1.1)?`.
For columns you already own, `table` moves the lists without copying them.
To chart a [`std.dataframe`](../../design/stdlib/dataframe.md) directly —
including dataframe `Expr` aesthetics — import the separate
[`std.plot.dataframe`](../../design/stdlib/plot-dataframe.md) submodule.

## Trend lines, palettes, and themes

Layer a trend line over points with `geom_smooth` (which defaults to local
regression, `Smooth.Loess`, or accepts `method=Smooth.Lm` for ordinary least
squares), pick a named palette with `scale_colour_brewer` (or
`scale_colour_viridis_d`), add subtitle and caption text via `labs`, and adjust
individual theme elements with `theme(...)`:

```plenty
import std.bytes
import std.io
import std.plot as gg
from std.bytes import BytesError
from std.plot import Brewer, Column, Legend, PlotError, Smooth

def main() -> Result[(), AllocError | IoError | PlotError | BytesError]:
    data = gg.table([
        ("weight", Column.Num([2.2, 2.6, 3.1, 3.5, 4.0]?)),
        ("mpg", Column.Num([31.0, 26.0, 22.0, 19.0, 15.0]?)),
        ("cyl", Column.Int([4, 4, 6, 6, 8]?)),
    ]?)?
    chart = gg.ggplot(data, gg.aes("weight", "mpg", colour=gg.factor("cyl")), [
        gg.geom_point(size=3),
        gg.geom_smooth(method=Smooth.Lm, colour="grey30"),
        gg.scale_colour_brewer(palette=Brewer.Set1),
        gg.labs(
            title="Fuel economy by weight",
            subtitle="Linear trend with 95% confidence band",
            caption="Sample measurements",
            x="Weight (1000 lb)",
            y="Miles per gallon",
            colour="Cylinders",
        ),
        gg.theme_minimal(base_size=12),
        gg.theme(legend_position=Legend.Bottom),
    ]?)?
    mut output = std.io.cursor(std.bytes.empty()?)
    notes = chart.write_svg(&mut output, width=7.0, height=5.0)?
    print(notes)?
    svg = output.data.to_text()?
    print("Fuel economy by weight" in svg, "Sample measurements" in svg)?
    Ok(())
```
```output
["`geom_smooth()` using method = 'lm'"]
True True
```

`gg.factor("cyl")` treats the integer column as discrete categories rather than
a continuous gradient. Setting `colour="grey30"` on `geom_smooth` overrides the
inherited `colour` mapping for that layer, fitting one line across all points
instead of one per cylinder count. To make the confidence band lighter while
keeping the line opaque, pass `alpha=0.2` to `geom_smooth`.

When observations overlap, try `gg.geom_point(size=3, alpha=0.5)`. Two points
of the same colour at the same location give about 75% opacity, making dense
clusters easier to spot in both SVG and PNG.

Missing and non-finite mapped values are omitted, with a note returned by the
renderer alongside statistical defaults such as the smoothing method. See the
[`std.plot` reference](../../design/stdlib/plot.md),
[scales and guides](../../design/stdlib/plot-scales.md), and
[facets](../../design/stdlib/plot-facets.md) for all geoms, themes, and layout
limits.
