# Draw a chart

[`std.plot`](../../design/stdlib/plot.md) turns data into SVG without an external
plotting program. Its names follow [ggplot2](https://ggplot2.tidyverse.org/).
A plot combines a table, mappings from column names to visual properties, and
a list of layers and styling choices.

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
so you can save it again at another size. The default is 6 by 4 inches. Set
`width`, `height`, and `units` to change it. To stream SVG to a writer, use
`chart.write_svg(&mut output)?`.

The distinction between **mapping** and **setting** matters. `aes(colour="kind")`
looks up a column and creates a colour scale and legend. `geom_point(colour="navy")`
uses one constant colour. Unknown column names fail when the plot is constructed.

## Plot your own records

Typed accessors turn lists of ordinary classes into columns. Compute derived
values in these accessors, where Plenty can type-check them; `aes` does not
evaluate strings as expressions.

```plenty
import std.plot as gg
from std.plot import PlotError

class Sale:
    region: str
    amount: f64

def main() -> Result[(), AllocError | IoError | PlotError]:
    sales = [Sale("North", 12.0), Sale("South", 18.0), Sale("North", 5.0)]?
    data = gg.rows(&sales, [
        gg.text("region", def(s: &Sale) -> str: s.region)?,
        gg.num("amount", def(s: &Sale) -> f64: s.amount)?,
    ]?)?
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
`geom_bar` with no y mapping to count rows instead, or `geom_histogram(bins=20)`
with a continuous x mapping to count numeric intervals. For grouped bars,
`position=gg.position_dodge()` places groups side by side.

The named palette keeps each region's colour stable even if the input order
changes. Include every observed region; extra names are allowed. For a numeric
colour mapping, use `gg.scale_colour_gradient(low="#132B43", high="#56B1F7")`
to choose endpoints instead. The legend follows the chosen colours. See
[manual palettes and gradients](../../design/stdlib/plot.md#manual-palettes-and-gradients)
for interpolation and validation rules.

`plus` leaves the original plot unchanged and shares its immutable data. `rows`
copies selected values, so the original records also remain usable. For columns
you already own, `table` moves the lists without copying them.

Missing and non-finite mapped values are omitted, with a note returned by the
renderer. Both examples print these notes.
See the [reference](../../design/stdlib/plot.md) for supported layers, layout
limits, and differences from the larger plotting proposal.
