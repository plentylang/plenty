//! Pure-Plenty plotting: grammar contracts, deterministic SVG and failures.
mod support;

fn program(body: &str) -> String {
    format!(
        "import std.plot as gg\nimport std.io\nimport std.bytes\nfrom std.plot import Column, PlotError\nfrom std.io import StreamError\nfrom std.bytes import BytesError\ndef main() -> Result[(), AllocError | IoError | PlotError | BytesError]:\n{}    Ok(())\n",
        body.lines()
            .map(|line| format!("    {line}\n"))
            .collect::<String>()
    )
}

fn render(body: &str) -> String {
    render_size(body, 6.0, 4.0)
}

fn render_size(body: &str, width: f64, height: f64) -> String {
    support::run_file_stdout(&program(&format!(
        "{body}\nmut output = std.io.cursor(std.bytes.empty()?)\nnotes = p.write_svg(&mut output, width={width:.1}, height={height:.1})?\nprint(output.data.to_text()?)?"
    )))
}

fn snapshot(name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/plot")
        .join(format!("{name}.svg"));
    if std::env::var_os("UPDATE_PLOT_SNAPSHOTS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("{}\n", actual.trim_end())).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(path).unwrap().trim_end(),
        actual.trim_end()
    );
}

#[test]
fn intervals_and_ribbons_include_their_bounds_in_axis_training() {
    let svg = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("mean", Column.Num([2.0, 4.0, 3.0]?)), ("low", Column.Num([1.0, 2.0, 1.5]?)), ("high", Column.Num([3.0, 6.0, 4.5]?))]?)?
p = gg.ggplot(data, gg.aes("x", "mean", ymin="low", ymax="high"), [gg.geom_ribbon(fill="blue", alpha=0.2), gg.geom_errorbar(), gg.geom_line(), gg.geom_point(), gg.theme_minimal()]?)?
"#,
    );
    assert_eq!(svg.matches("<polygon ").count(), 1);
    assert_eq!(svg.matches("<circle ").count(), 3);
    let bars = svg
        .split("data-geom=\"errorbar\"")
        .nth(1)
        .unwrap()
        .split("</g>")
        .next()
        .unwrap();
    assert_eq!(bars.matches("<line ").count(), 9);
    assert!(svg.contains(">6</text>"));
    snapshot("intervals-ribbon", &svg);
}

#[test]
fn ribbons_break_at_missing_bounds_and_ranges_flip() {
    let svg = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 1.0, 2.0, 3.0, 4.0]?)), ("low", Column.Num([0.0, 1.0, 2.0, 1.0, 0.0]?)), ("high", Column.MaybeNum([Some(2.0), Some(3.0), Nothing, Some(3.0), Some(2.0)]?))]?)?
p = gg.ggplot(data, gg.aes("x", ymin="low", ymax="high"), [gg.geom_ribbon(), gg.geom_linerange(), gg.coord_flip()]?)?
"#,
    );
    assert_eq!(svg.matches("<polygon ").count(), 2);
    let ranges = svg
        .split("data-geom=\"linerange\"")
        .nth(1)
        .unwrap()
        .split("</g>")
        .next()
        .unwrap();
    assert_eq!(ranges.matches("<line ").count(), 4);
}

#[test]
fn wrapped_facets_share_colours_and_repeat_reference_layers() {
    let svg = render_size(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0, 10.0, 20.0]?)), ("site", Column.Text(["North", "North", "South", "South"]?)), ("kind", Column.Text(["B", "A", "A", "B"]?))]?)?
reference = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([5.0, 5.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="kind"), [gg.geom_point(), gg.geom_line(data=reference, mapping=gg.aes("x", "y"), inherit_aes=False, colour="navy"), gg.facet_wrap("site", ncol=2), gg.labs(title="Results by site"), gg.theme_minimal()]?)?
"#,
        10.0,
        4.0,
    );
    assert_eq!(svg.matches("data-panel=").count(), 2);
    assert_eq!(svg.matches("data-geom=\"line\"").count(), 2);
    assert_eq!(svg.matches("<circle ").count(), 4);
    assert!(svg.contains("id=\"panel-0\"") && svg.contains("id=\"panel-1\""));
    // One shared legend, not one guide per panel.
    assert_eq!(svg.matches(">kind</text>").count(), 1);
    snapshot("facet-wrap", &svg);
}

#[test]
fn facet_counts_are_computed_per_panel_and_free_y_changes_ranges() {
    let body = r#"
data = gg.table([("x", Column.Text(["A", "A", "A"]?)), ("site", Column.Text(["North", "North", "South"]?))]?)?
p = gg.ggplot(data, gg.aes("x"), [gg.geom_bar(), gg.facet_wrap("site", ncol=2, scales=SCALES)]?)?
"#;
    let heights = |svg: &str| -> Vec<f64> {
        svg.split("data-geom=\"bar\"")
            .skip(1)
            .map(|part| {
                part.split("<rect ")
                    .nth(1)
                    .unwrap()
                    .split("height=\"")
                    .nth(1)
                    .unwrap()
                    .split('"')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap()
            })
            .collect()
    };
    let fixed = render_size(&body.replace("SCALES", "gg.Scales.Fixed"), 8.0, 4.0);
    let free = render_size(&body.replace("SCALES", "gg.Scales.FreeY"), 8.0, 4.0);
    let fixed = heights(&fixed);
    let free = heights(&free);
    assert!((fixed[0] - 2.0 * fixed[1]).abs() < 0.02);
    assert!((free[0] - free[1]).abs() < 0.02);
}

#[test]
fn facet_grid_retains_empty_combinations_and_supports_free_scales() {
    let svg = render_size(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 100.0]?)), ("y", Column.Num([1.0, 20.0, 30.0]?)), ("region", Column.Text(["North", "South", "South"]?)), ("period", Column.Text(["Before", "Before", "After"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.facet_grid(rows="region", cols="period", scales=gg.Scales.Free), gg.theme_minimal()]?)?
"#,
        10.0,
        8.0,
    );
    assert_eq!(svg.matches("data-panel=").count(), 4);
    assert_eq!(svg.matches("<circle ").count(), 3);
    snapshot("facet-grid", &svg);
}

#[test]
fn facet_and_interval_validation_is_eager() {
    for (mapping, component, expected) in [
        (
            "gg.aes(\"x\", \"y\")",
            "gg.geom_errorbar()",
            "MissingAesthetic",
        ),
        (
            "gg.aes(\"x\", ymin=\"high\", ymax=\"low\")",
            "gg.geom_ribbon()",
            "InvalidSetting",
        ),
        (
            "gg.aes(\"site\", ymin=\"low\", ymax=\"high\")",
            "gg.geom_ribbon()",
            "WrongKind",
        ),
        (
            "gg.aes(\"x\", \"y\")",
            "gg.geom_point(), gg.facet_wrap(\"missing\")",
            "InvalidSetting",
        ),
        (
            "gg.aes(\"x\", \"y\")",
            "gg.geom_point(), gg.facet_wrap(\"site\", ncol=1, nrow=1)",
            "InvalidSetting",
        ),
    ] {
        let source = program(&format!(
            "data = gg.table([(\"x\", Column.Num([1.0, 2.0]?)), (\"y\", Column.Num([2.0, 3.0]?)), (\"low\", Column.Num([1.0, 2.0]?)), (\"high\", Column.Num([3.0, 4.0]?)), (\"site\", Column.Text([\"A\", \"B\"]?))]?)?\nmatch gg.ggplot(data, {mapping}, [{component}]?):\n    case Err(error):\n        print(error)?\n    case Ok(_):\n        print(\"unexpected\")?"
        ));
        assert!(support::run_file_stdout(&source).contains(expected));
    }
}

#[test]
fn facets_keep_missing_categories_and_allow_immutable_replacement() {
    let output = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?)), ("site", Column.MaybeText([Some("A"), Nothing, Some("B")]?))]?)?
base = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point()]?)?
changed = base.plus([gg.facet_wrap("site", ncol=1)]?)?
mut first = std.io.cursor(std.bytes.empty()?)
mut second = std.io.cursor(std.bytes.empty()?)
drop(base.write_svg(&mut first)?)
drop(changed.write_svg(&mut second, width=6.0, height=10.0)?)
print("data-panel" in first.data.to_text()?, "site = (missing)" in second.data.to_text()?)?
"#,
    ));
    assert_eq!(output, "False True");
}

#[test]
fn facet_layout_preflights_every_panel_before_writing() {
    let output = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("site", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.facet_wrap("site", ncol=2)]?)?
mut output = std.io.cursor(std.bytes.empty()?)
match p.write_svg(&mut output, width=2.0, height=2.0):
    case Err(PlotError.InvalidSetting(_)):
        print(output.data.len())?
    case _:
        print("wrong")?
"#,
    ));
    assert_eq!(output, "0");
}

#[test]
fn transformed_intervals_keep_bound_order_and_report_invalid_domains() {
    let output = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("low", Column.Num([0.0, 10.0]?)), ("high", Column.Num([10.0, 100.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", ymin="low", ymax="high"), [gg.geom_errorbar(), gg.scale_y_log10()]?)?
mut output = std.io.cursor(std.bytes.empty()?)
print(p.write_svg(&mut output)?)?
print(output.data.to_text()?)?
"#,
    ));
    assert!(output.contains("Removed 1 rows"));
    let geometry = output
        .split("data-geom=\"errorbar\"")
        .nth(1)
        .unwrap()
        .split("</g>")
        .next()
        .unwrap();
    assert_eq!(geometry.matches("<line ").count(), 3);
    let svg = render(
        r#"
data = gg.table([("x", Column.Num([1.0]?)), ("low", Column.Num([1.0]?)), ("high", Column.Num([3.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", ymin="low", ymax="high"), [gg.geom_errorbar(), gg.scale_y_reverse(), gg.coord_flip()]?)?
"#,
    );
    assert!(svg.contains("data-geom=\"errorbar\""));
}

#[test]
fn grid_reference_layers_repeat_only_across_the_missing_dimension() {
    let svg = render_size(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?)), ("row", Column.Text(["N", "N", "S"]?)), ("col", Column.Text(["A", "B", "A"]?))]?)?
reference = gg.table([("x", Column.Num([1.5]?)), ("y", Column.Num([2.5]?)), ("row", Column.Text(["N"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.geom_point(data=reference, colour="red"), gg.facet_grid(rows="row", cols="col")]?)?
"#,
        10.0,
        8.0,
    );
    let counts: Vec<_> = svg
        .split("data-panel=")
        .skip(1)
        .map(|panel| panel.matches("<circle ").count())
        .collect();
    assert_eq!(counts, [2, 2, 1, 0]);
}

#[test]
fn ribbons_reject_ambiguous_shapes_and_styles() {
    for (x, fill) in [("[1.0, 1.0]?", ""), ("[1.0, 2.0]?", ", fill=\"x\"")] {
        let output = support::run_file_stdout(&program(&format!(
            "data = gg.table([(\"x\", Column.Num({x})), (\"low\", Column.Num([1.0, 2.0]?)), (\"high\", Column.Num([3.0, 4.0]?))]?)?\np = gg.ggplot(data, gg.aes(\"x\", ymin=\"low\", ymax=\"high\"{fill}), [gg.geom_ribbon()]?)?\nmut output = std.io.cursor(std.bytes.empty()?)\nmatch p.write_svg(&mut output):\n    case Err(PlotError.Conflict(_)):\n        print(\"ambiguous\")?\n    case _:\n        print(\"wrong\")?"
        )));
        assert_eq!(output, "ambiguous");
    }
}

#[test]
fn wrap_layout_handles_fractional_cell_dimensions_and_unused_cells() {
    let svg = render_size(
        r#"
data = gg.table([("x", Column.Text(["A", "A", "A", "A", "A"]?)), ("site", Column.Text(["One", "Two", "Three", "Four", "Five"]?))]?)?
p = gg.ggplot(data, gg.aes("x"), [gg.geom_bar(), gg.facet_wrap("site", ncol=3)]?)?
"#,
        10.0,
        7.0,
    );
    assert_eq!(svg.matches("data-panel=").count(), 5);
    assert_eq!(svg.matches("data-geom=\"bar\"").count(), 5);
}

#[test]
fn layer_data_and_mapping_train_shared_scales() {
    let svg = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([2.0, 3.0]?)), ("g", Column.Text(["B", "A"]?))]?)?
summary = gg.table([("at", Column.Num([1.0, 3.0]?)), ("mean", Column.Num([2.5, 4.0]?)), ("series", Column.Text(["A", "C"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [gg.geom_point(), gg.geom_point(data=summary, mapping=gg.aes("at", "mean", colour="series"), inherit_aes=False)]?)?
"#,
    );
    let circles: Vec<_> = svg
        .lines()
        .filter(|line| line.contains("<circle "))
        .collect();
    assert_eq!(circles.len(), 4);
    // Three trained levels ("A", "B", "C") use ggplot2's 3-colour HCL hue palette.
    for (circle, colour) in circles
        .iter()
        .zip(["#00BA38", "#F8766D", "#F8766D", "#619CFF"])
    {
        assert!(circle.contains(colour), "{circle}");
    }
    snapshot("layer-data", &svg);
}

#[test]
fn layers_override_individual_aesthetics_and_can_disable_inheritance() {
    let svg = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([2.0, 3.0]?)), ("other", Column.Num([4.0, 5.0]?))]?)?
counts = gg.table([("category", Column.Text(["a", "a", "b"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.geom_line(mapping=gg.aes(y="other")), gg.scale_y_continuous(breaks=Some([2.0, 5.0]?), labels=Some(["low", "high"]?))]?)?
"#,
    );
    assert_eq!(svg.matches("<circle ").count(), 2);
    assert!(svg.contains(">low</text>"));
    assert!(svg.contains(">high</text>"));
    let svg = render(
        r#"
data = gg.table([("unused", Column.Num([1.0]?))]?)?
counts = gg.table([("category", Column.Text(["a", "a", "b"]?))]?)?
p = gg.ggplot(data, gg.aes("missing", "also_missing"), [gg.geom_bar(data=counts, mapping=gg.aes("category"), inherit_aes=False)]?)?
"#,
    );
    assert!(svg.contains("data-geom=\"bar\""));
}

#[test]
fn continuous_scales_transform_positions_and_label_original_units() {
    let svg = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 10.0, 100.0]?)), ("y", Column.Num([1.0, 4.0, 9.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.scale_x_log10(breaks=Some([1.0, 10.0, 100.0]?), labels=Some(["one", "ten", "hundred"]?)), gg.scale_y_continuous(transform=gg.Transform.Sqrt, breaks=Some([1.0, 4.0, 9.0]?))]?)?
"#,
    );
    let circles: Vec<_> = svg
        .lines()
        .filter(|line| line.contains("<circle "))
        .collect();
    assert_eq!(circles.len(), 3);
    let coords: Vec<_> = circles
        .iter()
        .map(|line| {
            line.split("cx=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .parse::<f64>()
                .unwrap()
        })
        .collect();
    assert!(((coords[1] - coords[0]) - (coords[2] - coords[1])).abs() < 0.02);
    assert!(svg.contains(">hundred</text>"));
    snapshot("transformed-axes", &svg);
}

#[test]
fn discrete_limits_order_filter_and_label_categories_across_layers() {
    let svg = render(
        r#"
data = gg.table([("x", Column.Text(["a", "b", "c"]?)), ("y", Column.Num([1.0, 2.0, 3.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.scale_x_discrete(limits=Some(["c", "a", "unused"]?), labels=Some(["Third", "First", "Empty"]?))]?)?
"#,
    );
    let circles: Vec<_> = svg
        .lines()
        .filter(|line| line.contains("<circle "))
        .collect();
    assert_eq!(circles.len(), 2);
    assert!(svg.contains(">Third</text>") && svg.contains(">Empty</text>"));
    snapshot("ordered-axis", &svg);
}

#[test]
fn scale_limits_filter_histograms_but_coordinate_limits_only_zoom() {
    let data = r#"data = gg.table([("x", Column.Num([0.0, 1.0, 2.0, 3.0, 4.0]?))]?)?"#;
    for (component, removed) in [
        ("gg.scale_x_continuous(limits=(1.0, 3.0))", true),
        ("gg.coord_cartesian(xlim=(1.0, 3.0))", false),
    ] {
        let output = support::run_file_stdout(&program(&format!(
            "{data}\np = gg.ggplot(data, gg.aes(\"x\"), [gg.geom_histogram(bins=2), {component}]?)?\nmut output = std.io.cursor(std.bytes.empty()?)\nprint(p.write_svg(&mut output)?)?"
        )));
        assert_eq!(output.contains("Removed 2 rows"), removed, "{output}");
    }
}

#[test]
fn layer_and_position_scale_errors_are_eager() {
    for (components, expected) in [
        (
            "gg.geom_point(mapping=gg.aes(y=\"missing\"))",
            "UnknownColumn",
        ),
        ("gg.geom_point(inherit_aes=False)", "MissingAesthetic"),
        (
            "gg.geom_point(), gg.scale_x_log10(limits=(0.0, 10.0))",
            "InvalidSetting",
        ),
        (
            "gg.geom_point(), gg.scale_x_continuous(breaks=Some([1.0, 1.0]?))",
            "InvalidSetting",
        ),
        (
            "gg.geom_point(), gg.scale_x_continuous(labels=Some([\"a\"]?))",
            "InvalidSetting",
        ),
        (
            "gg.geom_point(), gg.scale_x_continuous(breaks=Some([1.0]?), labels=Some([]?))",
            "ShapeMismatch",
        ),
        ("gg.geom_point(), gg.scale_x_discrete()", "WrongKind"),
        (
            "gg.geom_point(), gg.geom_point(mapping=gg.aes(x=\"category\"))",
            "WrongKind",
        ),
    ] {
        let output = support::run_file_stdout(&program(&format!(
            "data = gg.table([(\"x\", Column.Num([1.0]?)), (\"y\", Column.Num([2.0]?)), (\"category\", Column.Text([\"A\"]?))]?)?\nmatch gg.ggplot(data, gg.aes(\"x\", \"y\"), [{components}]?):\n    case Err(error):\n        print(error)?\n    case Ok(_):\n        print(\"unexpected success\")?"
        )));
        assert!(output.contains(expected), "{output}");
    }
}

#[test]
fn plus_preserves_layer_tables_and_replaces_axis_scales() {
    let output = support::run_file_stdout(&program(
        r#"
empty = gg.table([]?)?
data = gg.table([("x", Column.Num([1.0, 10.0]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
base = gg.ggplot(empty, gg.aes(), [gg.geom_point(data=data, mapping=gg.aes("x", "y"))]?)?
changed = base.plus([gg.scale_x_log10(breaks=Some([1.0, 10.0]?), labels=Some(["First", "Last"]?))]?)?
mut first = std.io.cursor(std.bytes.empty()?)
mut second = std.io.cursor(std.bytes.empty()?)
drop(base.write_svg(&mut first)?)
drop(changed.write_svg(&mut second)?)
print("First" in first.data.to_text()?, "First" in second.data.to_text()?)?
"#,
    ));
    assert_eq!(output, "False True");
}

#[test]
fn shared_continuous_colour_range_and_reversed_axis() {
    let svg = render(
        r##"
a = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([1.0]?)), ("c", Column.Num([0.0]?))]?)?
b = gg.table([("x", Column.Num([2.0]?)), ("y", Column.Num([2.0]?)), ("c", Column.Num([10.0]?))]?)?
p = gg.ggplot(a, gg.aes("x", "y", colour="c"), [gg.geom_point(), gg.geom_point(data=b), gg.scale_colour_gradient(low="#000000", high="#ffffff"), gg.scale_x_reverse()]?)?
"##,
    );
    let circles: Vec<_> = svg
        .lines()
        .filter(|line| line.contains("<circle "))
        .collect();
    assert!(circles[0].contains("#000000"));
    assert!(circles[1].contains("#ffffff"));
    let x = |s: &str| {
        s.split("cx=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .parse::<f64>()
            .unwrap()
    };
    assert!(x(circles[0]) > x(circles[1]));
}

#[test]
fn long_labels_wrap_within_the_page_and_expand_margins() {
    let svg = render(
        r#"
data = gg.table([("category", Column.Text(["Northern coastal district", "Southern mountain district"]?)), ("value", Column.Num([2.0, 4.0]?)), ("group", Column.Text(["Observations from primary survey", "Observations from follow-up survey"]?))]?)?
p = gg.ggplot(data, gg.aes("category", "value", fill="group"), [gg.geom_col(), gg.labs(title="A comparison of regional survey totals with deliberately long descriptive labels", x="Survey region", y="Recorded observations", fill="Survey collection method"), gg.theme_minimal()]?)?
"#,
    );
    assert!(svg.contains(">Northern</text>") || svg.contains(">Northern coastal</text>"));
    assert!(!svg.contains(">Northern coastal district</text>"));
    // SVG textLength is the layout contract, including with fallback fonts.
    // Check every unrotated text box against the physical canvas bounds.
    let mut rotated = false;
    for line in svg.lines() {
        if line.contains("rotate(-90)") {
            rotated = true;
        } else if line == "</g>" {
            rotated = false;
        } else if line.starts_with("<text ") && !rotated {
            let attr = |name: &str| -> f64 {
                line.split(&format!("{name}=\""))
                    .nth(1)
                    .unwrap()
                    .split('"')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap()
            };
            let x = attr("x");
            let width = attr("textLength");
            let start = if line.contains("text-anchor=\"middle\"") {
                x - width / 2.0
            } else if line.contains("text-anchor=\"end\"") {
                x - width
            } else {
                x
            };
            assert!(start >= -0.02 && start + width <= 432.02, "{line}");
            assert!(attr("y") >= 0.0 && attr("y") <= 288.0, "{line}");
        }
    }
    snapshot("wrapped-labels", &svg);
}

#[test]
fn layout_failure_precedes_stream_output_and_larger_dimensions_recover() {
    let output = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Text(["North", "South"]?)), ("y", Column.Num([2.0, 4.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="x"), [gg.geom_point(), gg.labs(title="A detailed description that needs more room"), gg.theme_minimal(base_size=20)]?)?
mut small = std.io.cursor(std.bytes.empty()?)
match p.write_svg(&mut small, width=2.0, height=2.0):
    case Err(PlotError.InvalidSetting(_)):
        print("layout", small.data.len())?
    case _:
        print("wrong")?
mut large = std.io.cursor(std.bytes.empty()?)
print(p.write_svg(&mut large, width=10.0, height=6.0)?)?
"#,
    ));
    assert_eq!(output, "layout 0\n[]");
}

#[test]
fn flipped_multiline_labels_and_explicit_line_breaks() {
    let svg = render(
        r#"
data = gg.table([("x", Column.Text(["First region with a long name", "Second region with a long name"]?)), ("y", Column.Num([2.0, 4.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_col(), gg.coord_flip(), gg.labs(title="Regional results\nSecond title line"), gg.theme_classic()]?)?
"#,
    );
    assert!(svg.contains(">Regional results</text>"));
    assert!(svg.contains(">Second title line</text>"));
    snapshot("flipped-wrapped-labels", &svg);
}

#[test]
fn categorical_positions_are_shared_across_independent_tables() {
    let svg = render(
        r#"
a = gg.table([("x", Column.Text(["B"]?)), ("y", Column.Num([1.0]?))]?)?
b = gg.table([("x", Column.Text(["A", "B"]?)), ("y", Column.Num([2.0, 3.0]?))]?)?
p = gg.ggplot(a, gg.aes("x", "y"), [gg.geom_point(), gg.geom_point(data=b)]?)?
"#,
    );
    let xs: Vec<_> = svg
        .lines()
        .filter(|line| line.contains("<circle "))
        .map(|line| {
            line.split("cx=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .parse::<f64>()
                .unwrap()
        })
        .collect();
    assert_eq!(xs[0], xs[2]);
    assert!(xs[1] < xs[0]);
}

#[test]
fn log_histogram_omits_invalid_domain_values_before_binning() {
    let output = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([0.0, 1.0, 10.0, 100.0]?))]?)?
p = gg.ggplot(data, gg.aes("x"), [gg.geom_histogram(bins=2), gg.scale_x_log10()]?)?
mut output = std.io.cursor(std.bytes.empty()?)
print(p.write_svg(&mut output)?)?
print(output.data.to_text()?)?
"#,
    ));
    assert!(output.contains("Removed 1 rows"));
    let geometry = output
        .split("data-geom=\"histogram\"")
        .nth(1)
        .unwrap()
        .split("</g>")
        .next()
        .unwrap();
    let heights: Vec<_> = geometry
        .lines()
        .filter(|line| line.contains("<rect "))
        .map(|line| {
            line.split("height=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .parse::<f64>()
                .unwrap()
        })
        .collect();
    assert_eq!(heights.len(), 2);
    assert!((heights[1] - 2.0 * heights[0]).abs() < 0.02);
}

#[test]
fn scatter_line_and_escaping_snapshot() {
    let svg = render(
        r##"
data = gg.table([("x", Column.Num([3.0, 1.0, 2.0]?)), ("y", Column.Num([4.0, 2.0, 1.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_line(color="#123456"), gg.geom_point(size=3), gg.labs(title="A < B & \"quoted\"", x="Distance", y="Value"), gg.theme_minimal()]?)?
"##,
    );
    assert_eq!(svg.matches("<circle ").count(), 3);
    assert!(svg.contains("A &lt; B &amp; &quot;quoted&quot;"));
    snapshot("scatter-line", &svg);
}

#[test]
fn manual_palettes_follow_names_and_keep_independent_legends() {
    let svg = render(
        r##"
data = gg.table([("x", Column.Text(["B", "A"]?)), ("y", Column.Num([2.0, 3.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="x", fill="x"), [gg.scale_color_manual({"B": "#112233", "A": "#445566"}?), gg.geom_col(position=gg.position_identity()), gg.scale_fill_manual({"A": "#abcdef", "B": "#fedcba"}?)]?)?
"##,
    );
    assert!(svg.contains("fill=\"#fedcba\" stroke=\"#112233\""));
    assert!(svg.contains("fill=\"#abcdef\" stroke=\"#445566\""));
    // Separate scales on the same column must both appear in the guides.
    for colour in ["#112233", "#445566", "#abcdef", "#fedcba"] {
        assert!(svg.contains(&format!("fill=\"{colour}\" stroke=\"none\"")));
    }
    snapshot("manual-palettes", &svg);
}

#[test]
fn gradients_map_endpoints_midpoint_and_constant_values() {
    let svg = render(
        r##"
data = gg.table([("x", Column.Num([0.0, 1.0, 2.0]?)), ("y", Column.Num([1.0, 1.0, 1.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="x"), [gg.geom_point(), gg.scale_color_gradient(low="#000000", high="#FE8040")]?)?
"##,
    );
    let circles: Vec<_> = svg
        .lines()
        .filter(|line| line.contains("<circle "))
        .collect();
    assert!(svg.contains("<linearGradient "), "{svg}");
    for (circle, colour) in circles.iter().zip(["#000000", "#7f4020", "#fe8040"]) {
        assert!(circle.contains(colour), "{circle}");
        assert!(svg.contains(&format!("stop-color=\"{colour}\"")), "{svg}");
    }
    assert_eq!(circles.len(), 3);
    snapshot("custom-gradient", &svg);
    let constant = render(
        r##"
data = gg.table([("x", Column.Num([0.0]?)), ("y", Column.Num([1.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", fill="y"), [gg.geom_col(), gg.scale_fill_gradient(low="#000000", high="#FE8040")]?)?
"##,
    );
    assert_eq!(constant.matches("fill=\"#7f4020\"").count(), 2);
}

#[test]
fn scale_replacement_is_immutable_and_constants_override_mappings() {
    let output = support::run_file_stdout(&program(
        r##"
data = gg.table([("x", Column.Text(["A"]?)), ("y", Column.Num([1.0]?))]?)?
base = gg.ggplot(data, gg.aes("x", "y", colour="x"), [gg.geom_point(), gg.scale_colour_manual({"A": "red"}?)]?)?
changed = base.plus([gg.scale_colour_manual({"A": "blue"}?)]?)?
mut first = std.io.cursor(std.bytes.empty()?)
mut second = std.io.cursor(std.bytes.empty()?)
drop(base.write_svg(&mut first)?)
drop(changed.write_svg(&mut second)?)
print("fill=\"red\"" in first.data.to_text()?, "fill=\"blue\"" in second.data.to_text()?)?
"##,
    ));
    assert_eq!(output.trim(), "True True");
    let svg = render(
        r##"
data = gg.table([("x", Column.Text(["A"]?)), ("y", Column.Num([1.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="x"), [gg.scale_colour_manual({"A": "red"}?), gg.geom_point(colour="navy")]?)?
"##,
    );
    assert!(svg.contains("fill=\"navy\""));
    assert!(!svg.contains("fill=\"red\""));
}

#[test]
fn invalid_scales_fail_at_construction() {
    for (mapping, scale, expected) in [
        (
            "colour=\"x\"",
            "gg.scale_colour_manual({\"B\": \"red\"}?)",
            "InvalidSetting",
        ),
        (
            "colour=\"y\"",
            "gg.scale_colour_manual({\"1\": \"red\"}?)",
            "WrongKind",
        ),
        ("fill=\"x\"", "gg.scale_fill_gradient()", "WrongKind"),
        (
            "colour=\"x\"",
            "gg.scale_colour_manual({\"A\": \"\"}?)",
            "InvalidSetting",
        ),
        (
            "colour=\"y\"",
            "gg.scale_colour_gradient(low=\"#12zz00\")",
            "InvalidSetting",
        ),
        (
            "fill=\"y\"",
            "gg.scale_fill_gradient(high=\"#ffffff80\")",
            "InvalidSetting",
        ),
    ] {
        let source = program(&format!(
            "data = gg.table([(\"x\", Column.Text([\"A\"]?)), (\"y\", Column.Num([1.0]?))]?)?\nmatch gg.ggplot(data, gg.aes(\"x\", \"y\", {mapping}), [gg.geom_point(), {scale}]?):\n    case Err(error):\n        print(error)?\n    case Ok(_):\n        print(\"unexpected success\")?"
        ));
        assert!(support::run_file_stdout(&source).contains(expected));
    }
}

#[test]
fn stacked_signed_bars_and_flipped_counts_snapshots() {
    let data = r#"data = gg.table([("category", Column.Text(["B", "A", "A", "B", "B"]?)), ("value", Column.Num([3.0, 2.0, 4.0, -2.0, -1.0]?)), ("group", Column.Text(["first", "first", "second", "first", "second"]?))]?)?"#;
    let svg = render(&format!(
        "{data}\np = gg.ggplot(data, gg.aes(\"category\", \"value\", fill=\"group\"), [gg.geom_col(), gg.labs(title=\"Signed stacks\")]?)?"
    ));
    snapshot("signed-stacks", &svg);
    let svg = render(&format!(
        "{data}\np = gg.ggplot(data, gg.aes(\"category\", fill=\"group\"), [gg.geom_bar(), gg.coord_flip(), gg.theme_classic()]?)?"
    ));
    snapshot("flipped-counts", &svg);
}

#[test]
fn histogram_endpoint_missing_values_and_zoom() {
    let source = program(
        r#"
data = gg.table([("x", Column.MaybeNum([Some(0.0), Some(1.0), Some(2.0), Some(3.0), Some(4.0), Nothing, Some(f64.NAN), Some(f64.INF)]?))]?)?
p = gg.ggplot(data, gg.aes("x"), [gg.geom_histogram(bins=2), gg.coord_cartesian(xlim=(1.0, 3.0))]?)?
mut output = std.io.cursor(std.bytes.empty()?)
notes = p.write_svg(&mut output)?
print(notes)?
print(output.data.to_text()?)?
"#,
    );
    let output = support::run_file_stdout(&source);
    let (notes, svg) = output.split_once('\n').unwrap();
    assert!(notes.contains("Removed 3 rows"));
    assert!(notes.contains("uses 2 equal-width bins"));
    // Coordinate zoom preserves the counts, including the maximum endpoint.
    snapshot("histogram-zoom", svg);
}

#[test]
fn record_accessors_columns_shared_tables_and_immutable_plus() {
    let source = format!(
        "class Record:\n    x: i64\n    y: f64\n    name: str\n    active: bool\n{}",
        program(
            r#"
records = [Record(10, 2.5, "ten", True), Record(2, 1.5, "two", False)]?
t = gg.rows(&records, [gg.integer("x", def(r: &Record) -> i64: r.x)?, gg.num("y", def(r: &Record) -> f64: r.y)?, gg.text("name", def(r: &Record) -> str: r.name)?, gg.flag("active", def(r: &Record) -> bool: r.active)?]?)?
print(t.height(), t.names()?)?
base = gg.ggplot(t.share(), gg.aes(gg.factor("x"), "y", colour="active"), []?)?
first = base.plus([gg.geom_point()]?)?
second = base.plus([gg.geom_col(fill="blue")]?)?
mut empty = std.io.cursor(std.bytes.empty()?)
mut dots = std.io.cursor(std.bytes.empty()?)
mut bars = std.io.cursor(std.bytes.empty()?)
drop(base.write_svg(&mut empty)?)
drop(first.write_svg(&mut dots)?)
drop(second.write_svg(&mut bars)?)
print("<circle " in empty.data.to_text()?, "<circle " in dots.data.to_text()?, "data-geom=\"col\"" in bars.data.to_text()?)?
print(len(records), t.height())?
source = {"a": [1.0, 2.0]?}?
copied = gg.columns(&source)?
print(copied.height(), copied.names()?)?
"#
        )
    );
    assert_eq!(
        support::run_file_stdout(&source),
        "2 [\"x\", \"y\", \"name\", \"active\"]\nFalse True True\n2 2\n2 [\"a\"]"
    );
}

#[test]
fn validation_precedes_rendering() {
    let output = support::run_file_stdout(&program(
        r#"
match gg.table([("x", Column.Num([1.0]?)), ("x", Column.Num([1.0]?))]?):
    case Err(error):
        print(error)?
    case Ok(_):
        print("wrong")?
match gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([]?))]?):
    case Err(error):
        print(error)?
    case Ok(_):
        print("wrong")?
t = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([2.0]?)), ("name", Column.Text(["A"]?))]?)?
maps = [gg.aes("typo", "y"), gg.aes("x"), gg.aes("x", "y", colour="name", color="name")]?
for mapping in maps:
    match gg.ggplot(t.share(), mapping, [gg.geom_point()]?):
        case Err(error):
            print(error)?
        case Ok(_):
            print("wrong")?
components = [gg.geom_point(size=-1), gg.geom_point(alpha=2), gg.geom_point(colour="red", color="blue"), gg.geom_point(colour="url(evil)"), gg.geom_histogram(bins=0), gg.coord_cartesian(xlim=(2.0, 1.0))]?
for component in components:
    match gg.ggplot(t.share(), gg.aes("x", "y"), [component]?):
        case Err(error):
            print(error)?
        case Ok(_):
            print("wrong")?
match gg.ggplot(t, gg.aes("name"), [gg.geom_histogram()]?):
    case Err(error):
        print(error)?
    case Ok(_):
        print("wrong")?
"#,
    ));
    assert!(!output.contains("wrong"), "{output}");
    assert_eq!(output.lines().count(), 12);
    for expected in [
        "DuplicateColumn",
        "ShapeMismatch",
        "UnknownColumn",
        "MissingAesthetic",
        "Conflict",
        "InvalidSetting",
        "WrongKind",
    ] {
        assert!(output.contains(expected), "{output}");
    }
}

#[test]
fn continuous_colour_discrete_factor_order_and_determinism() {
    let svg = render(
        r#"
t = gg.table([("x", Column.Int([10, 2, -1]?)), ("y", Column.Num([1.0, 2.0, 3.0]?))]?)?
p = gg.ggplot(t, gg.aes(gg.factor("x"), "y", colour="y"), [gg.geom_point(), gg.theme_minimal()]?)?
"#,
    );
    assert!(svg.find(">-1</text>").unwrap() < svg.find(">2</text>").unwrap());
    assert!(svg.find(">2</text>").unwrap() < svg.find(">10</text>").unwrap());
    assert!(svg.contains("fill=\"#132b43\""));
    assert!(svg.contains("fill=\"#56b1f7\""));
    let output = support::run_file_stdout(&program(
        r#"
t = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([2.0, 1.0]?))]?)?
p = gg.ggplot(t, gg.aes("x", "y"), [gg.geom_point()]?)?
mut a = std.io.cursor(std.bytes.empty()?)
mut b = std.io.cursor(std.bytes.empty()?)
drop(p.write_svg(&mut a)?)
drop(p.write_svg(&mut b)?)
print(a.data.to_text()? == b.data.to_text()?)?
"#,
    ));
    assert_eq!(output, "True");
}

#[test]
fn labels_distinguish_large_offsets_and_constant_colour_has_one_key() {
    let svg = render(
        r#"
t = gg.table([("x", Column.Num([1000000000.0, 1000000001.0, 1000000002.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?))]?)?
p = gg.ggplot(t, gg.aes("x", "y"), [gg.geom_point()]?)?
"#,
    );
    assert!(svg.contains(">1000000001</text>"), "{svg}");
    let svg = render(
        r#"
t = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([1.0]?))]?)?
p = gg.ggplot(t, gg.aes("x", "y", colour="y"), [gg.geom_point()]?)?
"#,
    );
    // Constant continuous colour renders one colour swatch key (no gradient bar).
    assert!(!svg.contains("<linearGradient "), "{svg}");
    assert_eq!(svg.matches("fill=\"#356e9d\"").count(), 2, "{svg}");
}

#[test]
fn paths_and_lines_break_at_missing_y() {
    for geom in ["geom_path", "geom_line"] {
        let svg = render(&format!(
            r#"
t = gg.table([("x", Column.Num([0.0, 1.0, 2.0, 3.0]?)), ("y", Column.MaybeNum([Some(0.0), Nothing, Some(2.0), Some(3.0)]?))]?)?
p = gg.ggplot(t, gg.aes("x", "y"), [gg.{geom}(), gg.theme_classic()]?)?
"#
        ));
        let geometry = svg
            .split("data-geom=")
            .nth(1)
            .unwrap()
            .split("</g>")
            .next()
            .unwrap();
        assert_eq!(geometry.matches("<line ").count(), 1, "{geometry}");
    }
}

#[test]
fn writer_failure_and_invalid_output_dimensions() {
    let source = format!(
        r#"
pub class Stalled:
    remaining: i64
    pub def write(self: &mut Stalled, data: &[u8]) -> Result[i64, StreamError]:
        count = self.remaining
        self.remaining = 0
        Ok(count)
    pub def flush(self: &mut Stalled) -> Result[(), StreamError]:
        Ok(())
{}"#,
        program(
            r#"
t = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([2.0]?))]?)?
p = gg.ggplot(t, gg.aes("x", "y"), [gg.geom_point()]?)?
mut stalled = Stalled(7)
match p.write_svg(&mut stalled):
    case Err(error):
        print(error)?
    case Ok(_):
        print("wrong")?
match p.write_svg(&mut stalled, width=-1.0):
    case Err(PlotError.InvalidSetting(_)):
        print("dimensions")?
    case _:
        print("wrong")?
match p.save("invalid.pdf"):
    case Err(PlotError.InvalidSetting(_)):
        print("format")?
    case _:
        print("wrong")?
"#
        )
    );
    assert_eq!(
        support::run_file_stdout(&source),
        "std.plot.PlotError.Write(7, std.io.StreamError.WriteZero)\ndimensions\nformat"
    );
}

#[test]
fn dodge_and_proportion_stacks_snapshots() {
    let data = r#"t = gg.table([("x", Column.Text(["B", "A", "A", "B"]?)), ("y", Column.Num([3.0, 2.0, 4.0, 1.0]?)), ("g", Column.Text(["first", "first", "second", "second"]?))]?)?"#;
    for (position, name) in [
        ("position_dodge", "dodged"),
        ("position_fill", "proportions"),
    ] {
        let svg = render(&format!(
            "{data}\np = gg.ggplot(t, gg.aes(\"x\", \"y\", fill=\"g\"), [gg.geom_col(position=gg.{position}()), gg.theme_minimal()]?)?"
        ));
        snapshot(name, &svg);
    }
}

#[test]
fn empty_missing_and_extreme_data_return_errors_without_panics() {
    let output = support::run_file_stdout(&program(
        r#"
empty = gg.table([("x", Column.Num([]?)), ("y", Column.Num([]?))]?)?
p = gg.ggplot(empty, gg.aes("x", "y"), [gg.geom_point()]?)?
mut out = std.io.cursor(std.bytes.empty()?)
print(p.write_svg(&mut out)?)?
missing = gg.table([("x", Column.Num([1.0]?)), ("y", Column.MaybeNum([Nothing]?))]?)?
quiet = gg.ggplot(missing, gg.aes("x", "y"), [gg.geom_point(na_rm=True)]?)?
print(quiet.write_svg(&mut out)?)?
huge = gg.table([("x", Column.Num([1.0e200]?)), ("y", Column.Num([1.0]?))]?)?
match gg.ggplot(huge, gg.aes("x", "y"), [gg.geom_point()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("magnitude")?
    case _:
        print("wrong")?
normal = gg.table([("x", Column.Num([0.0, 1.0]?)), ("y", Column.Num([0.0, 1.0]?))]?)?
zoom = gg.ggplot(normal, gg.aes("x", "y"), [gg.geom_point(), gg.coord_cartesian(xlim=(0.0, 1.0e-200))]?)?
match zoom.write_svg(&mut out):
    case Err(PlotError.InvalidSetting(_)):
        print("zoom")?
    case _:
        print("wrong")?
"#,
    ));
    assert_eq!(output, "[]\n[]\nmagnitude\nzoom");
}

#[test]
fn aggregated_aesthetics_do_not_silently_choose_the_first_colour() {
    let output = support::run_file_stdout(&program(
        r#"
t = gg.table([("x", Column.Num([1.0, 1.0]?)), ("c", Column.Num([1.0, 2.0]?))]?)?
match gg.ggplot(t.share(), gg.aes("x", colour="c"), [gg.geom_bar()]?):
    case Err(PlotError.WrongKind(_)):
        print("discrete required")?
    case _:
        print("wrong")?
p = gg.ggplot(t, gg.aes("x", colour=gg.factor("c"), group="x"), [gg.geom_bar()]?)?
mut output = std.io.cursor(std.bytes.empty()?)
match p.write_svg(&mut output):
    case Err(PlotError.Conflict(_)):
        print("ambiguous group")?
    case _:
        print("wrong")?
"#,
    ));
    assert_eq!(output, "discrete required\nambiguous group");
}

#[test]
fn units_convert_without_rasterising_and_private_state_is_protected() {
    let output = support::run_file_stdout(&program(
        r#"
t = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([2.0]?))]?)?
p = gg.ggplot(t, gg.aes("x", "y"), [gg.geom_point()]?)?
mut output = std.io.cursor(std.bytes.empty()?)
drop(p.write_svg(&mut output, width=600.0, height=400.0, units=gg.Units.Px, dpi=100.0)?)
print("width=\"432.00pt\"" in output.data.to_text()?)?
"#,
    ));
    assert_eq!(output, "True");
    let diagnostic = support::check_diagnostic(&program(
        r#"
t = gg.table([]?)?
p = gg.Plot(t, gg.aes(), []?)
"#,
    ));
    assert!(diagnostic.contains("private"), "{diagnostic}");
}

#[test]
fn saved_svg_matches_streamed_output() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("chart.svg");
    let body = format!(
        r#"
t = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([2.0, 1.0]?))]?)?
p = gg.ggplot(t, gg.aes("x", "y"), [gg.geom_line(), gg.geom_point()]?)?
drop(p.save({:?})?)
"#,
        path.to_str().unwrap()
    );
    let svg = render(&body);
    assert_eq!(
        std::fs::read_to_string(path).unwrap().trim_end(),
        svg.trim_end()
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn faceted_interval_allocation_failure_preserves_retry() {
    let mut body = String::from(
        r#"
t = gg.table([("x", Column.Num([1.0, 2.0, 1.0, 2.0]?)), ("low", Column.Num([1.0, 2.0, 3.0, 4.0]?)), ("high", Column.Num([2.0, 3.0, 4.0, 5.0]?)), ("site", Column.Text(["A", "A", "B", "B"]?))]?)?
p = gg.ggplot(t, gg.aes("x", ymin="low", ymax="high"), [gg.geom_ribbon(), gg.geom_errorbar(), gg.facet_wrap("site")]?)?
"#,
    );
    let mut helpers = String::new();
    let budgets: Vec<_> = (0..128)
        .step_by(16)
        .chain([512, 1024, 4096, 16384])
        .collect();
    for budget in &budgets {
        body.push_str(&format!("facet_check{budget}(&p)?\n"));
        helpers.push_str(&format!(
            r#"
def facet_check{budget}(p: &gg.Plot) -> Result[(), AllocError | PlotError | BytesError | IoError]:
    mut output = std.io.cursor(std.bytes.empty()?)
    print("__test_fail_allocations_after_{budget}__")?
    attempted = p.write_svg(&mut output, width=10.0, height=4.0)
    print("__test_restore_allocations__")?
    match attempted:
        case Ok(_):
            print("rendered")?
        case Err(error):
            print(error)?
    mut retry = std.io.cursor(std.bytes.empty()?)
    drop(p.write_svg(&mut retry, width=10.0, height=4.0)?)
    Ok(())
"#
        ));
    }
    let output = support::run_file_stdout(&format!("{}\n{helpers}", program(&body)));
    assert_eq!(output.lines().count(), budgets.len());
    assert!(
        output.contains("OutOfMemory") && output.contains("rendered"),
        "{output}"
    );
    assert!(
        output
            .lines()
            .all(|line| line == "rendered" || line.contains("OutOfMemory")),
        "{output}"
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocation_failure_preserves_the_plot_for_retry() {
    let mut body = String::from(
        r#"
t = gg.table([("x", Column.Num([0.0, 1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?)), ("group", Column.Text(["A", "A", "A"]?))]?)?
p = gg.ggplot(t, gg.aes("x", "y", colour="group", fill="y"), [gg.geom_line(), gg.geom_point(), gg.scale_colour_manual({"A": "navy"}?), gg.scale_fill_gradient()]?)?
"#,
    );
    let mut helpers = String::new();
    let budgets: Vec<_> = (0..256).step_by(8).chain([512, 1024, 4096]).collect();
    for budget in &budgets {
        body.push_str(&format!("check{budget}(&p)?\n"));
        helpers.push_str(&format!(
            r#"
def check{budget}(p: &gg.Plot) -> Result[(), AllocError | PlotError | BytesError | IoError]:
    mut output = std.io.cursor(std.bytes.empty()?)
    print("__test_fail_allocations_after_{budget}__")?
    attempted = p.write_svg(&mut output)
    print("__test_restore_allocations__")?
    match attempted:
        case Ok(_):
            print("rendered")?
        case Err(error):
            print(error)?
    mut retry = std.io.cursor(std.bytes.empty()?)
    drop(p.write_svg(&mut retry)?)
    Ok(())
"#
        ));
    }
    let output = support::run_file_stdout(&format!("{}\n{helpers}", program(&body)));
    assert_eq!(output.lines().count(), budgets.len());
    assert!(output.contains("OutOfMemory"), "{output}");
    assert!(output.contains("rendered"), "{output}");
    assert!(
        output
            .lines()
            .all(|line| line == "rendered" || line.contains("OutOfMemory")),
        "{output}"
    );
}

fn output_with_optimization(source: &str, optimize: bool) -> String {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("main.plenty");
    let binary = temp.path().join("program");
    std::fs::write(&input, source).unwrap();
    let options = plenty::CompileOptions {
        optimize,
        test_hooks: true,
        ..Default::default()
    };
    plenty::compile_file_to_executable_with_options(&input, &binary, None, &options)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let output = support::assert_success(std::process::Command::new(binary).output().unwrap());
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn diagnostic_increment_and_hex_channel_boundaries_do_not_allocate() {
    let library = include_str!("../stdlib/std/plot.plenty");
    let helpers = ["def diagnostic_increment(", "def hex_channel("]
        .map(|name| {
            library[library.find(name).unwrap()..]
                .split("\n\n")
                .next()
                .unwrap()
        })
        .join("\n\n");
    let source = format!(
        r##"
{helpers}

def main() -> Result[(), IoError]:
    print("__test_begin_no_allocations__")?
    first = diagnostic_increment(0) == 1
    last = diagnostic_increment(9223372036854775806) == i64.MAX
    saturated = diagnostic_increment(i64.MAX) == i64.MAX
    low = hex_channel("#000000", 1) == 0.0
    high = hex_channel("#FFFFFF", 3) == 255.0
    mixed = hex_channel("#0000fF", 5) == 255.0
    print("__test_end_no_allocations__")?
    print(first, last, saturated, low, high, mixed)?
    Ok(())
"##
    );
    for optimize in [false, true] {
        assert_eq!(
            output_with_optimization(&source, optimize),
            "True True True True True True"
        );
    }
}

#[test]
fn facet_panel_and_setting_extremes_keep_existing_errors() {
    let source = program(
        r#"
for count in range(1000, 1002):
    data = gg.table([("x", Column.Int([i for i in range(count)]?)), ("key", Column.Int([i for i in range(count)]?))]?)?
    wrapped = gg.ggplot(data.share(), gg.aes("x"), [gg.geom_bar(), gg.facet_wrap(["x", "key"]?)]?)
    print(wrapped.is_ok() == (count == 1000))?
    value = gg.ggplot(data, gg.aes("x"), [gg.geom_bar(), gg.facet_wrap("key")]?)
    if count == 1000:
        print(value.is_ok())?
    else:
        match value:
            case Err(PlotError.InvalidSetting(message)):
                print(message == "at most 1000 facet panels are supported")?
            case _:
                print(False)?
data = gg.table([("x", Column.Int([1]?)), ("key", Column.Int([1]?))]?)?
print(gg.ggplot(data.share(), gg.aes("x"), [gg.geom_bar(), gg.facet_wrap("key", nrow=1000, ncol=1000)]?).is_ok())?
for count in [i64.MIN, i64.MAX]?:
    match gg.ggplot(data.share(), gg.aes("x"), [gg.geom_bar(), gg.facet_wrap("key", ncol=count)]?):
        case Err(PlotError.InvalidSetting(message)):
            print(message == "facet row/column counts must be between 0 (automatic) and 1000")?
        case _:
            print(False)?
"#,
    );
    for optimize in [false, true] {
        assert_eq!(
            output_with_optimization(&source, optimize),
            ["True"; 7].join("\n")
        );
    }
}

#[test]
fn histogram_maximum_bins_retains_final_endpoint() {
    let source = program(
        r#"
data = gg.table([("x", Column.Num([0.0, 0.5, 1.0]?))]?)?
p = gg.ggplot(data, gg.aes("x"), [gg.geom_histogram(bins=10000)]?)?
mut output = std.io.cursor(std.bytes.empty()?)
drop(p.write_svg(&mut output)?)
print(output.data.to_text()?)?
"#,
    );
    for optimize in [false, true] {
        let svg = output_with_optimization(&source, optimize);
        let bars = svg
            .split("data-geom=\"histogram\"")
            .nth(1)
            .unwrap()
            .split("</g>")
            .next()
            .unwrap();
        assert_eq!(bars.matches("<rect ").count(), 3);
    }
}

fn render_with_notes(body: &str, width: f64, height: f64) -> (String, Vec<String>) {
    let out = support::run_file_stdout(&program(&format!(
        "{body}\nmut output = std.io.cursor(std.bytes.empty()?)\nnotes = p.write_svg(&mut output, width={width:.1}, height={height:.1})?\nprint(output.data.to_text()?)?\nprint(\"__NOTES_BEGIN__\")?\nfor note in &notes:\n    print(note)?\nprint(\"__NOTES_END__\")?"
    )));
    let (svg, rest) = out
        .split_once("\n__NOTES_BEGIN__\n")
        .unwrap_or_else(|| panic!("missing notes sentinel in output:\n{out}"));
    let notes_block = rest
        .split("__NOTES_END__")
        .next()
        .unwrap_or_else(|| panic!("missing notes end sentinel in output:\n{out}"));
    let notes = notes_block
        .lines()
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect();
    (svg.to_string(), notes)
}

fn assert_valid_svg(svg: &str) {
    let trimmed = svg.trim();
    assert!(
        trimmed.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""),
        "SVG missing root element:\n{trimmed}"
    );
    assert!(
        trimmed.ends_with("</svg>"),
        "SVG missing closing tag:\n{trimmed}"
    );
    assert!(
        !trimmed.contains("NaN") && !trimmed.contains("inf\"") && !trimmed.contains("inf,"),
        "SVG contains non-finite coordinates:\n{trimmed}"
    );
    assert_eq!(
        trimmed.matches("<g ").count() + trimmed.matches("<g>").count(),
        trimmed.matches("</g>").count(),
        "unbalanced <g> tags"
    );
    assert_eq!(
        trimmed.matches("<defs>").count(),
        trimmed.matches("</defs>").count(),
        "unbalanced <defs> tags"
    );
    assert_eq!(
        trimmed.matches("<clipPath ").count(),
        trimmed.matches("</clipPath>").count(),
        "unbalanced <clipPath> tags"
    );
    assert_eq!(
        trimmed.matches("<text ").count(),
        trimmed.matches("</text>").count(),
        "unbalanced <text> tags"
    );
}

fn parse_attr(tag: &str, attr: &str) -> f64 {
    let needle = format!("{attr}=\"");
    tag.split(&needle)
        .nth(1)
        .unwrap_or_else(|| panic!("missing attribute {attr} in tag: {tag}"))
        .split('"')
        .next()
        .unwrap()
        .parse()
        .unwrap_or_else(|e| panic!("non-numeric attribute {attr} in tag {tag}: {e}"))
}

fn parse_clip_rect(svg: &str, id: &str) -> (f64, f64, f64, f64) {
    let marker = format!("<clipPath id=\"{id}\"><rect ");
    let rect = svg
        .split(&marker)
        .nth(1)
        .unwrap_or_else(|| panic!("missing clipPath id={id}"))
        .split("/>")
        .next()
        .unwrap();
    (
        parse_attr(rect, "x"),
        parse_attr(rect, "y"),
        parse_attr(rect, "width"),
        parse_attr(rect, "height"),
    )
}

fn parse_points_attr(tag: &str) -> Vec<(f64, f64)> {
    let pts = tag
        .split("points=\"")
        .nth(1)
        .unwrap_or_else(|| panic!("missing points attribute in: {tag}"))
        .split('"')
        .next()
        .unwrap();
    pts.split_whitespace()
        .map(|pair| {
            let (x, y) = pair.split_once(',').unwrap();
            (x.parse::<f64>().unwrap(), y.parse::<f64>().unwrap())
        })
        .collect()
}

fn geom_section<'a>(svg: &'a str, geom: &str) -> &'a str {
    let needle = format!("<g data-geom=\"{geom}\"");
    let start = svg
        .find(&needle)
        .unwrap_or_else(|| panic!("missing data-geom=\"{geom}\""));
    let slice = &svg[start..];
    let mut depth = 0usize;
    let mut pos = 0usize;
    while pos < slice.len() {
        let next_open = slice[pos..].find("<g");
        let next_close = slice[pos..].find("</g>");
        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                let ch = slice.as_bytes().get(pos + o + 2).copied().unwrap_or(0);
                if ch == b' ' || ch == b'>' {
                    depth += 1;
                }
                pos += o + 2;
            }
            (_, Some(c)) => {
                depth -= 1;
                pos += c + 4;
                if depth == 0 {
                    return &slice[..pos];
                }
            }
            _ => break,
        }
    }
    panic!("unclosed data-geom=\"{geom}\" group");
}

// ============================================================================
// Milestone 1: Gallery examples & complete records program
// ============================================================================

#[test]
fn gallery_example_1_scatter_factor_colour_hcl() {
    let svg = render(
        r#"
mtcars = gg.table([
    ("wt", Column.Num([2.62, 2.88, 2.32, 3.22, 3.44, 3.46]?)),
    ("mpg", Column.Num([21.0, 21.0, 22.8, 21.4, 18.7, 18.1]?)),
    ("cyl", Column.Int([6, 6, 4, 6, 8, 6]?)),
]?)?
p = gg.ggplot(mtcars, gg.aes("wt", "mpg", colour=gg.factor("cyl")), [
    gg.geom_point(size=2),
]?)?
"#,
    );
    assert_valid_svg(&svg);
    let pts = geom_section(&svg, "point");
    assert_eq!(pts.matches("<circle ").count(), 6);
    assert!(
        pts.contains("fill=\"#F8766D\""),
        "expected HCL red for cyl=4"
    );
    assert!(
        pts.contains("fill=\"#00BA38\""),
        "expected HCL green for cyl=6"
    );
    assert!(
        pts.contains("fill=\"#619CFF\""),
        "expected HCL blue for cyl=8"
    );
    assert!(
        !svg.contains("<linearGradient"),
        "factor(cyl) must be discrete"
    );
    assert!(svg.contains(">4</text>") && svg.contains(">6</text>") && svg.contains(">8</text>"));
}

#[test]
fn gallery_example_2_points_and_lm_smooth() {
    let (svg, notes) = render_with_notes(
        r#"
mtcars = gg.table([
    ("wt", Column.Num([2.32, 2.62, 2.88, 3.22, 3.44, 3.84]?)),
    ("mpg", Column.Num([22.8, 21.0, 21.0, 21.4, 18.7, 15.2]?)),
]?)?
p = gg.ggplot(mtcars, gg.aes("wt", "mpg"), [
    gg.geom_point(),
    gg.geom_smooth(method=gg.Smooth.Lm),
]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg);
    assert!(
        notes
            .iter()
            .any(|n| n == "`geom_smooth()` using method = 'lm'"),
        "expected lm smooth note, got: {notes:?}"
    );
    let smooth = geom_section(&svg, "smooth");
    assert_eq!(
        smooth.matches("<polygon ").count(),
        1,
        "expected 95% SE ribbon"
    );
    assert_eq!(
        smooth.matches("<polyline ").count(),
        1,
        "expected fitted line"
    );
}

#[test]
fn gallery_example_3_histogram_binwidth_and_density() {
    let (svg_counts, notes_counts) = render_with_notes(
        r#"
diamonds = gg.table([
    ("price", Column.Num([350.0, 420.0, 610.0, 780.0, 820.0, 1150.0, 1490.0, 1620.0]?)),
]?)?
p = gg.ggplot(diamonds, gg.aes("price"), [
    gg.geom_histogram(binwidth=500),
]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_counts);
    assert!(
        notes_counts.is_empty(),
        "explicit binwidth should emit no 30-bin note, got: {notes_counts:?}"
    );
    assert!(svg_counts.contains(">count</text>"));
    let hist_counts = geom_section(&svg_counts, "histogram");
    assert!(hist_counts.matches("<rect ").count() >= 3);

    let (svg_default, notes_default) = render_with_notes(
        r#"
diamonds = gg.table([
    ("price", Column.Num([350.0, 420.0, 610.0, 780.0, 820.0, 1150.0, 1490.0, 1620.0]?)),
]?)?
p = gg.ggplot(diamonds, gg.aes("price"), [
    gg.geom_histogram(),
]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_default);
    assert!(
        notes_default
            .iter()
            .any(|n| n.contains("30 equal-width bins")),
        "default histogram should note 30 bins, got: {notes_default:?}"
    );

    let svg_density = render(
        r#"
diamonds = gg.table([
    ("price", Column.Num([250.0, 400.0, 600.0, 750.0, 800.0, 1100.0, 1250.0, 1400.0]?)),
]?)?
p = gg.ggplot(diamonds, gg.aes("price", gg.after_stat("density")), [
    gg.geom_histogram(binwidth=500, boundary=0),
]?)?
"#,
    );
    assert_valid_svg(&svg_density);
    assert!(svg_density.contains(">density</text>"));
    let hist_d = geom_section(&svg_density, "histogram");
    assert_eq!(hist_d.matches("<rect ").count(), 3);
}

#[test]
fn gallery_example_4_bars_fill_and_position_dodge() {
    let svg = render(
        r#"
diamonds = gg.table([
    ("cut", Column.Text(["Ideal", "Ideal", "Ideal", "Premium", "Premium", "Good", "Good"]?)),
    ("clarity", Column.Text(["SI1", "SI1", "VS1", "SI1", "VS1", "SI1", "VS1"]?)),
]?)?
p = gg.ggplot(diamonds, gg.aes("cut", fill="clarity"), [
    gg.geom_bar(position=gg.position_dodge(width=0.8)),
]?)?
"#,
    );
    assert_valid_svg(&svg);
    assert!(svg.contains(">count</text>"));
    assert!(svg.contains(">clarity</text>"));
    let bars = geom_section(&svg, "bar");
    let rects: Vec<(f64, f64)> = bars
        .split("<rect ")
        .skip(1)
        .map(|r| (parse_attr(r, "x"), parse_attr(r, "width")))
        .collect();
    assert_eq!(rects.len(), 6);
    // Dodged bars must not overlap horizontally.
    let mut sorted = rects.clone();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    for pair in sorted.windows(2) {
        assert!(
            pair[0].0 + pair[0].1 <= pair[1].0 + 0.05,
            "dodged bars overlap: {:?} vs {:?}",
            pair[0],
            pair[1]
        );
    }
}

#[test]
fn gallery_example_5_facets_wrap_and_grid_via_immutable_plus() {
    let out = support::run_file_stdout(&program(
        r#"
mpg = gg.table([
    ("displ", Column.Num([1.8, 2.0, 2.5, 3.0, 3.5, 4.0, 2.2, 2.8, 3.2, 4.5, 5.0, 5.5]?)),
    ("hwy", Column.Num([29.0, 31.0, 26.0, 24.0, 22.0, 19.0, 28.0, 25.0, 23.0, 18.0, 16.0, 15.0]?)),
    ("class", Column.Text(["compact", "compact", "midsize", "midsize", "suv", "suv", "subcompact", "subcompact", "pickup", "pickup", "minivan", "minivan"]?)),
    ("drv", Column.Text(["f", "f", "f", "4", "4", "4", "f", "f", "4", "4", "f", "4"]?)),
    ("cyl", Column.Int([4, 4, 6, 6, 8, 8, 4, 6, 6, 8, 6, 8]?)),
]?)?
base = gg.ggplot(mpg, gg.aes("displ", "hwy"), [gg.geom_point()]?)?
wrapped = base.plus([gg.facet_wrap("class", ncol=3)]?)?
grid = base.plus([gg.facet_grid(rows="drv", cols="cyl")]?)?

mut out_w = std.io.cursor(std.bytes.empty()?)
drop(wrapped.write_svg(&mut out_w, width=10.0, height=6.0)?)
print(out_w.data.to_text()?)?
print("__SPLIT__")?
mut out_g = std.io.cursor(std.bytes.empty()?)
drop(grid.write_svg(&mut out_g, width=10.0, height=6.0)?)
print(out_g.data.to_text()?)?
print("__SPLIT__")?
mut out_b = std.io.cursor(std.bytes.empty()?)
drop(base.write_svg(&mut out_b, width=6.0, height=4.0)?)
print(out_b.data.to_text()?)?
"#,
    ));
    let parts: Vec<&str> = out.split("\n__SPLIT__\n").collect();
    assert_eq!(parts.len(), 3);
    let (wrapped_svg, grid_svg, base_svg) = (parts[0], parts[1], parts[2]);
    assert_valid_svg(wrapped_svg);
    assert_valid_svg(grid_svg);
    assert_valid_svg(base_svg);

    assert_eq!(wrapped_svg.matches("data-panel=").count(), 6);
    // 6 panels with ncol=3 -> panels 0,1,2 on row 0 (same translate y), panels 3,4,5 on row 1.
    let ys: Vec<f64> = wrapped_svg
        .split("data-panel=\"")
        .skip(1)
        .map(|s| {
            s.split("translate(")
                .nth(1)
                .unwrap()
                .split(',')
                .nth(1)
                .unwrap()
                .split(')')
                .next()
                .unwrap()
                .parse::<f64>()
                .unwrap()
        })
        .collect();
    assert_eq!(ys.len(), 6);
    assert!((ys[0] - ys[1]).abs() < 0.01 && (ys[1] - ys[2]).abs() < 0.01);
    assert!((ys[3] - ys[4]).abs() < 0.01 && (ys[4] - ys[5]).abs() < 0.01);
    assert!(ys[3] > ys[0] + 10.0);

    // Grid has 2 drv rows x 3 cyl cols = 6 panels.
    assert_eq!(grid_svg.matches("data-panel=").count(), 6);
    assert!(grid_svg.contains("drv = 4") && grid_svg.contains("cyl = 8"));

    // Base plot remains unfaceted and usable after both .plus(...) calls.
    assert_eq!(base_svg.matches("data-panel=").count(), 0);
    assert_eq!(base_svg.matches("<circle ").count(), 12);
}

#[test]
fn gallery_example_6_brewer_labs_minimal_bottom_legend() {
    let svg = render(
        r#"
mtcars = gg.table([
    ("wt", Column.Num([2.32, 2.62, 2.88, 3.22, 3.44, 3.84]?)),
    ("mpg", Column.Num([22.8, 21.0, 21.0, 21.4, 18.7, 15.2]?)),
    ("gear", Column.Int([4, 4, 4, 3, 3, 5]?)),
]?)?
p = gg.ggplot(mtcars, gg.aes("wt", "mpg", colour=gg.factor("gear")), [
    gg.geom_point(size=3),
    gg.scale_colour_brewer(palette=gg.Brewer.Set1),
    gg.labs(title="Fuel economy by weight", x="Weight (1000 lb)", y="Miles per gallon", colour="Gears"),
    gg.theme_minimal(base_size=12),
    gg.theme(legend_position=gg.Legend.Bottom),
]?)?
"#,
    );
    assert_valid_svg(&svg);
    let pts = geom_section(&svg, "point");
    assert!(pts.contains("fill=\"#E41A1C\""), "Set1 colour 0");
    assert!(pts.contains("fill=\"#377EB8\""), "Set1 colour 1");
    assert!(pts.contains("fill=\"#4DAF4A\""), "Set1 colour 2");
    assert!(svg.contains(">Fuel economy by weight</text>"));
    assert!(svg.contains(">Weight (1000 lb)</text>"));
    assert!(svg.contains(">Miles per gallon</text>"));
    assert!(svg.contains(">Gears</text>"));
    let (_, panel_top, _, panel_h) = parse_clip_rect(&svg, "panel");
    let legend_tag = svg
        .lines()
        .find(|line| line.contains(">Gears</text>"))
        .unwrap();
    let legend_y = parse_attr(legend_tag, "y");
    assert!(
        legend_y > panel_top + panel_h,
        "bottom legend y={legend_y} should sit below panel bottom={}",
        panel_top + panel_h
    );
}

#[test]
fn gallery_example_7_complete_car_records_program() {
    let temp = tempfile::tempdir().unwrap();
    let svg_path = temp.path().join("cars.svg");
    let source = format!(
        r#"
from std.plot import ggplot, aes, factor, geom_point, geom_smooth, labs
from std.plot import rows, num, integer, text, Smooth, PlotError

class Car:
    model: str
    wt: f64
    mpg: f64
    cyl: i64

def main() -> Result[(), PlotError | AllocError | IoError]:
    cars = [
        Car("Mazda RX4", 2.620, 21.0, 6),
        Car("Datsun 710", 2.320, 22.8, 4),
        Car("Hornet Sportabout", 3.440, 18.7, 8),
        Car("Valiant", 3.460, 18.1, 6),
    ]?

    table = rows(&cars, [
        text("model", def(c: &Car) -> str: c.model)?,
        num("wt", def(c: &Car) -> f64: c.wt)?,
        num("mpg", def(c: &Car) -> f64: c.mpg)?,
        integer("cyl", def(c: &Car) -> i64: c.cyl)?,
    ]?)?

    p = ggplot(table, aes("wt", "mpg", colour=factor("cyl")), [
        geom_point(size=2),
        geom_smooth(method=Smooth.Lm, colour="grey30"),
        labs(x="Weight (1000 lb)", y="Miles per gallon", colour="Cylinders"),
    ]?)?

    notes = p.save("{}", width=6.0, height=4.0)?
    for note in &notes:
        print(note)?
    Ok(())
"#,
        svg_path.display()
    );
    let stdout = support::run_file_stdout(&source);
    assert!(
        stdout.contains("`geom_smooth()` using method = 'lm'"),
        "expected lm note in stdout: {stdout}"
    );
    let svg = std::fs::read_to_string(&svg_path).unwrap();
    assert_valid_svg(&svg);
    let pts = geom_section(&svg, "point");
    assert_eq!(pts.matches("<circle ").count(), 4);
    assert!(pts.contains("#F8766D") && pts.contains("#00BA38") && pts.contains("#619CFF"));
    let smooth = geom_section(&svg, "smooth");
    // Constant colour="grey30" overrides inherited colour grouping -> ONE line, ONE band.
    assert_eq!(smooth.matches("<polyline ").count(), 1);
    assert_eq!(smooth.matches("<polygon ").count(), 1);
    assert!(
        smooth.contains("stroke=\"#4d4d4d\""),
        "grey30 must resolve to #4d4d4d in smooth line:\n{smooth}"
    );
}

// ============================================================================
// Milestone 1: Smoothing edge cases & OLS mathematical cross-check
// ============================================================================

#[test]
fn smooth_se_false_and_grouped_fits() {
    let svg_no_se = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)), ("y", Column.Num([2.0, 4.1, 5.9, 8.2]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_smooth(method=gg.Smooth.Lm, se=False)]?)?
"#,
    );
    assert_valid_svg(&svg_no_se);
    let smooth_no_se = geom_section(&svg_no_se, "smooth");
    assert_eq!(smooth_no_se.matches("<polyline ").count(), 1);
    assert_eq!(smooth_no_se.matches("<polygon ").count(), 0);

    let svg_grouped = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0, 1.0, 2.0, 3.0, 4.0]?)),
    ("y", Column.Num([1.0, 2.1, 2.9, 4.2, 8.0, 6.2, 4.1, 1.9]?)),
    ("g", Column.Int([1, 1, 1, 1, 2, 2, 2, 2]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour=gg.factor("g")), [gg.geom_point(), gg.geom_smooth(method=gg.Smooth.Lm)]?)?
"#,
    );
    assert_valid_svg(&svg_grouped);
    let smooth_g = geom_section(&svg_grouped, "smooth");
    assert_eq!(smooth_g.matches("<polyline ").count(), 2);
    assert_eq!(smooth_g.matches("<polygon ").count(), 2);
    assert!(smooth_g.contains("stroke=\"#F8766D\""));
    assert!(smooth_g.contains("stroke=\"#00BFC4\""));
}

#[test]
fn smooth_preserves_adjacent_large_coordinates() {
    // The true mean lies halfway between two representable x values.
    for (extra_x, extra_y, se) in [
        ("", "", "False"),
        (
            ", 10000000000000000.0, 10000000000000002.0",
            ", 0.0, 2.0",
            "True",
        ),
    ] {
        let svg = render(&format!(
            r#"
data = gg.table([
    ("x", Column.Num([10000000000000000.0, 10000000000000002.0{extra_x}]?)),
    ("y", Column.Num([0.0, 2.0{extra_y}]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(), gg.geom_smooth(n=2, se={se}),
    gg.scale_x_continuous(breaks=Some([]?)),
]?)?
"#
        ));
        let points: Vec<_> = geom_section(&svg, "point")
            .split("<circle ")
            .skip(1)
            .map(|tag| (parse_attr(tag, "cx"), parse_attr(tag, "cy")))
            .collect();
        let smooth = geom_section(&svg, "smooth");
        let fit = parse_points_attr(smooth.split_once("<polyline ").unwrap().1);
        assert_eq!(fit, points[..2]);
        if se == "True" {
            let band = parse_points_attr(smooth.split_once("<polygon ").unwrap().1);
            assert_eq!(band, [fit[0], fit[1], fit[1], fit[0]]);
        }
    }
}

#[test]
fn smooth_band_uses_mapped_alpha_unless_overridden() {
    let body = r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 1.0, 2.0, 3.0]?)),
    ("y", Column.Num([1.0, 3.0, 2.0, 5.0, 7.0, 6.0]?)),
    ("a", Column.Num([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", alpha="a", group="a"), [
    gg.geom_smooth(method=gg.Smooth.Lm, n=3), gg.scale_alpha(name="Opacity", range=(0.2, 0.9)),
]?)?
"#;
    let mapped = render(body);
    let smooth = geom_section(&mapped, "smooth");
    assert!(mapped.contains(">Opacity</text>"));
    assert!(smooth.contains(r#"fill-opacity="0.20""#));
    assert!(smooth.contains(r#"fill-opacity="0.90""#));

    let fixed = render(&body.replace("n=3", "n=3, alpha=0.4"));
    assert!(!fixed.contains(">Opacity</text>"));
    assert_eq!(
        geom_section(&fixed, "smooth")
            .matches(r#"fill-opacity="0.40""#)
            .count(),
        2
    );
}

#[test]
fn smooth_degenerate_groups_and_eager_validation() {
    let (svg_n2, notes_n2) = render_with_notes(
        r#"
data = gg.table([("x", Column.Num([1.0, 4.0]?)), ("y", Column.Num([2.0, 8.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.geom_smooth(method=gg.Smooth.Lm)]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_n2);
    let s2 = geom_section(&svg_n2, "smooth");
    assert_eq!(s2.matches("<polyline ").count(), 1);
    assert_eq!(s2.matches("<polygon ").count(), 0);
    assert!(
        notes_n2
            .iter()
            .any(|n| n.contains("at least 3 finite observations")),
        "expected n=2 SE omission note, got: {notes_n2:?}"
    );

    let (svg_n1, notes_n1) = render_with_notes(
        r#"
data = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([2.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.geom_smooth(method=gg.Smooth.Lm)]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_n1);
    let s1 = geom_section(&svg_n1, "smooth");
    assert_eq!(s1.matches("<polyline ").count(), 0);
    assert_eq!(s1.matches("<polygon ").count(), 0);
    assert!(
        notes_n1
            .iter()
            .any(|n| n.contains("skipped a group with fewer than 2 distinct x values")),
        "expected n=1 skip note, got: {notes_n1:?}"
    );

    let (svg_const, notes_const) = render_with_notes(
        r#"
data = gg.table([("x", Column.Num([2.0, 2.0, 2.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.geom_smooth(method=gg.Smooth.Lm)]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_const);
    let sc = geom_section(&svg_const, "smooth");
    assert_eq!(sc.matches("<polyline ").count(), 0);
    assert_eq!(sc.matches("<polygon ").count(), 0);
    assert!(
        notes_const
            .iter()
            .any(|n| n.contains("skipped a group with fewer than 2 distinct x values")),
        "expected constant-x skip note, got: {notes_const:?}"
    );

    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([2.0, 4.0, 6.0]?))]?)?
for bad_level in [0.0, 1.0, -0.5, 1.2]?:
    match gg.ggplot(data.share(), gg.aes("x", "y"), [gg.geom_smooth(level=bad_level)]?):
        case Err(PlotError.InvalidSetting(_)):
            print("ok_level")?
        case _:
            print("bad_level")?
for bad_n in [0, 1, 1001]?:
    match gg.ggplot(data.share(), gg.aes("x", "y"), [gg.geom_smooth(n=bad_n)]?):
        case Err(PlotError.InvalidSetting(_)):
            print("ok_n")?
        case _:
            print("bad_n")?
"#,
    ));
    assert_eq!(
        out.trim(),
        "ok_level\nok_level\nok_level\nok_level\nok_n\nok_n\nok_n"
    );
}

#[test]
fn smooth_lm_coordinates_and_se_band_match_ols_math() {
    // Exact OLS setup: x = 1..5, y = (2 + 3*x) + [0.5, -0.5, 0, -0.5, 0.5]
    // => slope = 3.0, intercept = 2.0, RSS = 1.0, df = 3, s = sqrt(1/3), t_0.975,3 = 3.182446305.
    let svg = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0]?)),
    ("y", Column.Num([5.5, 7.5, 11.0, 13.5, 17.5]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.geom_smooth(method=gg.Smooth.Lm, n=9, level=0.95),
    gg.coord_cartesian(xlim=(1.0, 5.0), ylim=(0.0, 20.0), expand=False),
]?)?
"#,
        8.0,
        6.0,
    );
    assert_valid_svg(&svg);
    let (left, top, pw, ph) = parse_clip_rect(&svg, "panel");
    let to_data = |(px, py): (f64, f64)| -> (f64, f64) {
        let x = 1.0 + (px - left) / pw * 4.0;
        let y = 0.0 + (top + ph - py) / ph * 20.0;
        (x, y)
    };

    let smooth = geom_section(&svg, "smooth");
    let poly_tag = smooth
        .split("<polygon ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    let line_tag = smooth
        .split("<polyline ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    let fit_pts: Vec<(f64, f64)> = parse_points_attr(line_tag)
        .into_iter()
        .map(to_data)
        .collect();
    let band_pts: Vec<(f64, f64)> = parse_points_attr(poly_tag)
        .into_iter()
        .map(to_data)
        .collect();

    assert_eq!(fit_pts.len(), 9);
    assert_eq!(band_pts.len(), 18);
    let t_crit = 3.182_446_305_f64;
    let s = (1.0_f64 / 3.0).sqrt();

    for (j, &(x, y)) in fit_pts.iter().enumerate() {
        let expected_x = 1.0 + 0.5 * (j as f64);
        let expected_y = 2.0 + 3.0 * expected_x;
        assert!(
            (x - expected_x).abs() < 0.02,
            "grid x[{j}]={x} != {expected_x}"
        );
        assert!(
            (y - expected_y).abs() < 0.05,
            "fit y[{j}]={y} != {expected_y}"
        );
        let (ux, uy) = band_pts[j];
        let (lx, ly) = band_pts[17 - j];
        assert!((ux - expected_x).abs() < 0.02 && (lx - expected_x).abs() < 0.02);
        let upper_half = uy - y;
        let lower_half = y - ly;
        assert!(
            (upper_half - lower_half).abs() < 0.05,
            "SE band asymmetric at x={expected_x}: upper={upper_half}, lower={lower_half}"
        );
        let leverage = 0.2 + (expected_x - 3.0).powi(2) / 10.0;
        let expected_margin = t_crit * s * leverage.sqrt();
        assert!(
            (upper_half - expected_margin).abs() < 0.05,
            "SE margin at x={expected_x}: got {upper_half}, expected {expected_margin}"
        );
    }
}

// ============================================================================
// Milestone 1: Reference & annotation geoms
// ============================================================================

#[test]
fn reference_lines_hline_vline_and_abline() {
    // Scalar, list, mapped, dashed linetype, and log10 out-of-domain omission for hline.
    let (svg_h, notes_h) = render_with_notes(
        r#"
data = gg.table([("x", Column.Num([1.0, 10.0]?)), ("y", Column.Num([1.0, 100.0]?))]?)?
refs = gg.table([("ref", Column.Num([5.0, 25.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.geom_hline(yintercept=10, linetype=gg.Linetype.Dashed, colour="red"),
    gg.geom_hline(yintercept=[-1.0, 0.0, 50.0]?, colour="blue"),
    gg.geom_hline(data=refs, mapping=gg.aes(y="ref"), colour="green"),
    gg.scale_y_log10(),
]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_h);
    assert!(
        notes_h
            .iter()
            .any(|n| n == "Removed 2 hline intercepts outside transform domain or missing."),
        "expected log10 hline omission note, got: {notes_h:?}"
    );
    let hlines: Vec<&str> = svg_h
        .split("data-geom=\"hline\"")
        .skip(1)
        .map(|s| s.split("</g>").next().unwrap())
        .collect();
    assert_eq!(hlines.len(), 3);
    assert_eq!(hlines[0].matches("<line ").count(), 1);
    assert!(hlines[0].contains("stroke-dasharray="));
    assert_eq!(
        hlines[1].matches("<line ").count(),
        1,
        "only positive y=50 survives log10"
    );
    assert_eq!(
        hlines[2].matches("<line ").count(),
        2,
        "mapped refs draw 2 lines"
    );

    // hline + vline under coord_flip swap horizontal/vertical orientation.
    let svg_flip = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 10.0]?)), ("y", Column.Num([0.0, 20.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.geom_hline(yintercept=10),
    gg.geom_vline(xintercept=[2.0, 6.0]?),
    gg.coord_flip(),
]?)?
"#,
    );
    assert_valid_svg(&svg_flip);
    let hline_flip = geom_section(&svg_flip, "hline");
    let hl_tag = hline_flip
        .split("<line ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    assert!(
        (parse_attr(hl_tag, "x1") - parse_attr(hl_tag, "x2")).abs() < 0.01,
        "flipped hline must be vertical: {hl_tag}"
    );
    let vline_flip = geom_section(&svg_flip, "vline");
    assert_eq!(vline_flip.matches("<line ").count(), 2);
    let vl_tag = vline_flip
        .split("<line ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    assert!(
        (parse_attr(vl_tag, "y1") - parse_attr(vl_tag, "y2")).abs() < 0.01,
        "flipped vline must be horizontal: {vl_tag}"
    );

    // abline(slope=2, intercept=1) normal and flipped.
    let svg_ab = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 4.0]?)), ("y", Column.Num([0.0, 10.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.geom_abline(slope=2, intercept=1, colour="tomato"),
    gg.coord_cartesian(xlim=(0.0, 4.0), ylim=(0.0, 10.0), expand=False),
]?)?
"#,
    );
    assert_valid_svg(&svg_ab);
    let (left, top, pw, ph) = parse_clip_rect(&svg_ab, "panel");
    let ab_tag = geom_section(&svg_ab, "abline")
        .split("<line ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    let y1_data = (top + ph - parse_attr(ab_tag, "y1")) / ph * 10.0;
    let y2_data = (top + ph - parse_attr(ab_tag, "y2")) / ph * 10.0;
    assert!((parse_attr(ab_tag, "x1") - left).abs() < 0.05);
    assert!((parse_attr(ab_tag, "x2") - (left + pw)).abs() < 0.05);
    assert!(
        (y1_data - 1.0).abs() < 0.05,
        "expected y(0)=1, got {y1_data}"
    );
    assert!(
        (y2_data - 9.0).abs() < 0.05,
        "expected y(4)=9, got {y2_data}"
    );

    let svg_ab_flip = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 4.0]?)), ("y", Column.Num([0.0, 10.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.geom_abline(slope=2, intercept=1),
    gg.coord_flip(xlim=(0.0, 4.0), ylim=(0.0, 10.0), expand=False),
]?)?
"#,
    );
    assert_valid_svg(&svg_ab_flip);
    let (fl, ft, fpw, fph) = parse_clip_rect(&svg_ab_flip, "panel");
    let abf_tag = geom_section(&svg_ab_flip, "abline")
        .split("<line ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    // On flipped axes: horizontal is y (0..10), vertical is x (0..4).
    let fy1 = (parse_attr(abf_tag, "x1") - fl) / fpw * 10.0;
    let fy2 = (parse_attr(abf_tag, "x2") - fl) / fpw * 10.0;
    let fx1 = (ft + fph - parse_attr(abf_tag, "y1")) / fph * 4.0;
    let fx2 = (ft + fph - parse_attr(abf_tag, "y2")) / fph * 4.0;
    assert!((fx1 - 0.0).abs() < 0.05 && (fy1 - 1.0).abs() < 0.05);
    assert!((fx2 - 4.0).abs() < 0.05 && (fy2 - 9.0).abs() < 0.05);
}

#[test]
fn geom_segment_trains_endpoints_flips_and_drops_missing() {
    let (svg, notes) = render_with_notes(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0]?)),
    ("y", Column.Num([2.0, 3.0]?)),
    ("xend", Column.MaybeNum([Some(10.0), Nothing]?)),
    ("yend", Column.MaybeNum([Some(20.0), Some(5.0)]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", xend="xend", yend="yend"), [gg.geom_segment()]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg);
    assert!(svg.contains(">10</text>") && svg.contains(">20</text>"));
    let segs = geom_section(&svg, "segment");
    assert_eq!(segs.matches("<line ").count(), 1);
    assert!(
        notes.iter().any(|n| n.contains("Removed 1 rows")),
        "expected missing endpoint note, got: {notes:?}"
    );
    let line = segs
        .split("<line ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    assert!(parse_attr(line, "x2") > parse_attr(line, "x1"));
    assert!(parse_attr(line, "y2") < parse_attr(line, "y1"));

    let svg_flip = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0]?)),
    ("y", Column.Num([2.0]?)),
    ("xend", Column.Num([10.0]?)),
    ("yend", Column.Num([2.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", xend="xend", yend="yend"), [gg.geom_segment(), gg.coord_flip()]?)?
"#,
    );
    assert_valid_svg(&svg_flip);
    let fline = geom_section(&svg_flip, "segment")
        .split("<line ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    // Constant y=2..2 becomes vertical segment (x1 == x2) under coord_flip.
    assert!(
        (parse_attr(fline, "x1") - parse_attr(fline, "x2")).abs() < 0.01,
        "flipped horizontal segment should be vertical: {fline}"
    );
}

#[test]
fn geom_text_labels_alignment_nudge_angle_face_size_and_flip() {
    let svg = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 3.0]?)),
    ("y", Column.Num([2.0, 6.0]?)),
    ("lbl", Column.Text(["Alpha", "Beta"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_text(mapping=gg.aes(label="lbl"), hjust=0.0, vjust=0.0, nudge_x=0.5, nudge_y=1.0, angle=45, face=gg.Face.Bold, size=6),
    gg.geom_text(label="Const", hjust=1.0, vjust=1.0, size=3),
]?)?
"#,
    );
    assert_valid_svg(&svg);
    let sections: Vec<&str> = svg
        .split("data-geom=\"text\"")
        .skip(1)
        .map(|s| s.split("</g>").next().unwrap())
        .collect();
    assert_eq!(sections.len(), 2);
    assert!(sections[0].contains(">Alpha</text>") && sections[0].contains(">Beta</text>"));
    assert!(sections[0].contains("text-anchor=\"start\""));
    assert!(sections[0].contains("rotate(-45.00)"));
    assert!(sections[0].contains("font-weight=\"bold\""));
    let first_tag = sections[0]
        .split("<text ")
        .nth(1)
        .unwrap()
        .split('>')
        .next()
        .unwrap();
    let second_tag = sections[1]
        .split("<text ")
        .nth(1)
        .unwrap()
        .split('>')
        .next()
        .unwrap();
    assert!(parse_attr(first_tag, "font-size") > parse_attr(second_tag, "font-size"));
    assert!(sections[1].contains(">Const</text>"));
    assert!(sections[1].contains("text-anchor=\"end\""));

    // Verify nudge shifts coordinates and coord_flip swaps them.
    let svg_base = render(
        r#"
data = gg.table([("x", Column.Num([2.0, 8.0]?)), ("y", Column.Num([2.0, 8.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_text(label="P"), gg.coord_cartesian(xlim=(0.0, 10.0), ylim=(0.0, 10.0), expand=False)]?)?
"#,
    );
    let svg_nudged = render(
        r#"
data = gg.table([("x", Column.Num([2.0, 8.0]?)), ("y", Column.Num([2.0, 8.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_text(label="P", nudge_x=1.0, nudge_y=1.0), gg.coord_cartesian(xlim=(0.0, 10.0), ylim=(0.0, 10.0), expand=False)]?)?
"#,
    );
    let svg_vjust = render(
        r#"
data = gg.table([("x", Column.Num([2.0, 8.0]?)), ("y", Column.Num([2.0, 8.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_text(label="P", vjust=1.0), gg.coord_cartesian(xlim=(0.0, 10.0), ylim=(0.0, 10.0), expand=False)]?)?
"#,
    );
    let t_base = geom_section(&svg_base, "text")
        .split("<text ")
        .nth(1)
        .unwrap();
    let t_nudged = geom_section(&svg_nudged, "text")
        .split("<text ")
        .nth(1)
        .unwrap();
    let t_vjust = geom_section(&svg_vjust, "text")
        .split("<text ")
        .nth(1)
        .unwrap();
    assert!(parse_attr(t_nudged, "x") > parse_attr(t_base, "x") + 5.0);
    assert!(parse_attr(t_nudged, "y") < parse_attr(t_base, "y") - 5.0);
    assert!(parse_attr(t_vjust, "y") > parse_attr(t_base, "y") + 1.0);

    let svg_flip = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 9.0]?)), ("y", Column.Num([8.0, 2.0]?)), ("lbl", Column.Text(["Hi", "Lo"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", label="lbl"), [gg.geom_text(), gg.coord_flip()]?)?
"#,
    );
    assert_valid_svg(&svg_flip);
    let tf = geom_section(&svg_flip, "text");
    let hi_x = parse_attr(tf.split("<text ").nth(1).unwrap(), "x");
    let lo_x = parse_attr(tf.split("<text ").nth(2).unwrap(), "x");
    // Under coord_flip, horizontal position comes from y: Hi (y=8) is to the right of Lo (y=2).
    assert!(hi_x > lo_x + 20.0);
}

// ============================================================================
// Milestone 1: Histogram alignment, after_stat, & factor(..., levels=)
// ============================================================================

#[test]
fn histogram_alignment_after_stat_and_validation() {
    let svg_bound = render(
        r#"
data = gg.table([("x", Column.Num([0.5, 1.5, 2.5]?))]?)?
p = gg.ggplot(data, gg.aes("x"), [
    gg.geom_histogram(binwidth=2.0, boundary=0.0),
    gg.coord_cartesian(xlim=(-2.0, 6.0), expand=False),
]?)?
"#,
    );
    let svg_center = render(
        r#"
data = gg.table([("x", Column.Num([0.5, 1.5, 2.5]?))]?)?
p = gg.ggplot(data, gg.aes("x"), [
    gg.geom_histogram(binwidth=2.0, center=0.0),
    gg.coord_cartesian(xlim=(-2.0, 6.0), expand=False),
]?)?
"#,
    );
    assert_valid_svg(&svg_bound);
    assert_valid_svg(&svg_center);
    let b_rect = geom_section(&svg_bound, "histogram")
        .split("<rect ")
        .nth(1)
        .unwrap();
    let c_rect = geom_section(&svg_center, "histogram")
        .split("<rect ")
        .nth(1)
        .unwrap();
    // boundary=0 starts bin at x=0; center=0 starts bin at x=-1 -> center bin starts further left.
    assert!(
        parse_attr(c_rect, "x") < parse_attr(b_rect, "x") - 10.0,
        "center=0 bin should start left of boundary=0 bin"
    );

    // after_stat: density, ncount, ndensity on histogram; prop on geom_bar.
    for stat_name in ["density", "ncount", "ndensity"] {
        let svg_s = render(&format!(
            r#"
data = gg.table([("x", Column.Num([0.5, 0.8, 1.2, 2.5]?))]?)?
p = gg.ggplot(data, gg.aes("x", gg.after_stat("{stat_name}")), [
    gg.geom_histogram(binwidth=2.0, boundary=0.0),
]?)?
"#
        ));
        assert_valid_svg(&svg_s);
        assert!(svg_s.contains(&format!(">{stat_name}</text>")));
        if stat_name == "ncount" || stat_name == "ndensity" {
            assert!(
                svg_s.contains(">1</text>"),
                "{stat_name} should normalize max to 1"
            );
        }
    }

    let svg_prop = render(
        r#"
data = gg.table([("cat", Column.Text(["A", "A", "A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("cat", gg.after_stat("prop")), [gg.geom_bar()]?)?
"#,
    );
    assert_valid_svg(&svg_prop);
    assert!(svg_prop.contains(">prop</text>"));
    let prop_bars: Vec<f64> = geom_section(&svg_prop, "bar")
        .split("<rect ")
        .skip(1)
        .map(|r| parse_attr(r, "height"))
        .collect();
    assert_eq!(prop_bars.len(), 2);
    // Count ratio is 3:1 (0.75 vs 0.25).
    assert!((prop_bars[0] / prop_bars[1] - 3.0).abs() < 0.05);

    // Eager error checks: boundary+center conflict, >10000 bins, invalid after_stat.
    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([0.0, 20000.0]?))]?)?
match gg.ggplot(data.share(), gg.aes("x"), [gg.geom_histogram(binwidth=1.0, boundary=0.0, center=0.5)]?):
    case Err(PlotError.Conflict(_)):
        print("conflict_ok")?
    case _:
        print("conflict_fail")?
p_over = gg.ggplot(data.share(), gg.aes("x"), [gg.geom_histogram(binwidth=1.0)]?)?
mut buf = std.io.cursor(std.bytes.empty()?)
match p_over.write_svg(&mut buf):
    case Err(PlotError.InvalidSetting(msg)):
        print("10000" in msg)?
    case _:
        print(False)?
match gg.ggplot(data.share(), gg.aes("x", gg.after_stat("bogus")), [gg.geom_histogram()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("bogus_ok")?
    case _:
        print("bogus_fail")?
"#,
    ));
    assert_eq!(out.trim(), "conflict_ok\nTrue\nbogus_ok");
}

#[test]
fn factor_custom_levels_ordering_dropping_and_duplicate_rejection() {
    let (svg, notes) = render_with_notes(
        r#"
data = gg.table([
    ("lvl", Column.Text(["low", "high", "other", "mid"]?)),
    ("y", Column.Num([1.0, 3.0, 9.0, 2.0]?)),
]?)?
p = gg.ggplot(data, gg.aes(gg.factor("lvl", levels=Some(["high", "mid", "low"]?)), "y"), [
    gg.geom_point(),
]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg);
    // "other" is unlisted -> dropped -> 3 points + note.
    let pts = geom_section(&svg, "point");
    assert_eq!(pts.matches("<circle ").count(), 3);
    assert!(notes.iter().any(|n| n.contains("Removed 1 rows")));
    // Tick labels appear left-to-right in custom order: high, mid, low.
    let tick_x = |lbl: &str| -> f64 {
        let line = svg
            .lines()
            .find(|l| l.contains(&format!(">{lbl}</text>")))
            .unwrap_or_else(|| panic!("missing tick {lbl}"));
        parse_attr(line, "x")
    };
    assert!(tick_x("high") < tick_x("mid") && tick_x("mid") < tick_x("low"));

    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("lvl", Column.Text(["a", "b"]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
match gg.ggplot(data, gg.aes(gg.factor("lvl", levels=Some(["a", "a"]?)), "y"), [gg.geom_point()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("dup_ok")?
    case _:
        print("dup_fail")?
"#,
    ));
    assert_eq!(out.trim(), "dup_ok");
}

// ============================================================================
// Milestone 1: Coordinates & limit helpers
// ============================================================================

#[test]
fn coord_fixed_preserves_physical_aspect_ratio() {
    for ratio in [1.0_f64, 2.0_f64] {
        let svg = render_size(
            &format!(
                r#"
data = gg.table([("x", Column.Num([0.0, 10.0]?)), ("y", Column.Num([0.0, 5.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.coord_fixed(ratio={ratio:.1}, xlim=(0.0, 10.0), ylim=(0.0, 5.0), expand=False),
]?)?
"#
            ),
            8.0,
            6.0,
        );
        assert_valid_svg(&svg);
        let (_, _, pw, ph) = parse_clip_rect(&svg, "panel");
        let actual_ratio = (ph / 5.0) / (pw / 10.0);
        assert!(
            (actual_ratio - ratio).abs() < 0.02,
            "coord_fixed(ratio={ratio}) gave physical aspect {actual_ratio} (pw={pw}, ph={ph})"
        );
    }

    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([0.0, 1.0]?)), ("y", Column.Num([0.0, 1.0]?))]?)?
for bad in [0.0, -1.0]?:
    match gg.ggplot(data.share(), gg.aes("x", "y"), [gg.geom_point(), gg.coord_fixed(ratio=bad)]?):
        case Err(PlotError.InvalidSetting(_)):
            print("ok")?
        case _:
            print("fail")?
"#,
    ));
    assert_eq!(out.trim(), "ok\nok");
}

#[test]
fn coord_cartesian_expand_false_and_limit_helpers() {
    let svg_no_exp = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 10.0]?)), ("y", Column.Num([0.0, 10.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.coord_cartesian(expand=False)]?)?
"#,
    );
    let svg_exp = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 10.0]?)), ("y", Column.Num([0.0, 10.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point()]?)?
"#,
    );
    assert_valid_svg(&svg_no_exp);
    let (left0, _, pw0, _) = parse_clip_rect(&svg_no_exp, "panel");
    let cxs0: Vec<f64> = geom_section(&svg_no_exp, "point")
        .split("<circle ")
        .skip(1)
        .map(|c| parse_attr(c, "cx"))
        .collect();
    assert!((cxs0[0] - left0).abs() < 0.05);
    assert!((cxs0[1] - (left0 + pw0)).abs() < 0.05);

    let (left1, _, pw1, _) = parse_clip_rect(&svg_exp, "panel");
    let cxs1: Vec<f64> = geom_section(&svg_exp, "point")
        .split("<circle ")
        .skip(1)
        .map(|c| parse_attr(c, "cx"))
        .collect();
    assert!(cxs1[0] > left1 + 5.0 && cxs1[1] < left1 + pw1 - 5.0);

    // xlim / ylim filter out-of-range observations.
    let (svg_lim, notes_lim) = render_with_notes(
        r#"
data = gg.table([("x", Column.Num([-5.0, 2.0, 8.0, 15.0]?)), ("y", Column.Num([1.0, 5.0, 15.0, 25.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.xlim(0, 10), gg.ylim(0, 20)]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_lim);
    assert_eq!(
        geom_section(&svg_lim, "point").matches("<circle ").count(),
        2
    );
    assert!(notes_lim.iter().any(|n| n.contains("Removed 2 rows")));

    // lims(x=(0.0, 10.0), y=list[str])
    let svg_lims = render(
        r#"
data = gg.table([
    ("x", Column.Num([2.0, 5.0, 8.0]?)),
    ("y", Column.Text(["a", "b", "c"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.lims(x=(0.0, 10.0), y=["b", "a"]?)]?)?
"#,
    );
    assert_valid_svg(&svg_lims);
    assert_eq!(
        geom_section(&svg_lims, "point").matches("<circle ").count(),
        2
    );
    assert!(svg_lims.contains(">b</text>") && svg_lims.contains(">a</text>"));
    assert!(!svg_lims.contains(">c</text>"));
}

// ============================================================================
// Milestone 1: Colour scales, R colour names, & non-colour aesthetic scales
// ============================================================================

#[test]
fn colour_scales_hue_gradient2_viridis_grey_brewer_and_r_names() {
    // scale_colour_hue custom range & direction
    let svg_hue = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?)), ("g", Column.Text(["A", "B", "C"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [gg.geom_point(), gg.scale_colour_hue(h=(60.0, 300.0), direction=-1)]?)?
"#,
    );
    assert_valid_svg(&svg_hue);
    assert!(!geom_section(&svg_hue, "point").contains("#F8766D"));

    // scale_colour_gradient2(midpoint=0)
    let svg_g2 = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?)), ("v", Column.Num([-10.0, 0.0, 10.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="v"), [gg.geom_point(), gg.scale_colour_gradient2(midpoint=0)]?)?
"#,
    );
    assert_valid_svg(&svg_g2);
    let g2_pts = geom_section(&svg_g2, "point");
    assert!(g2_pts.contains("fill=\"#832424\""), "low endpoint");
    assert!(
        g2_pts.contains("fill=\"#ffffff\""),
        "midpoint=0 maps to white"
    );
    assert!(g2_pts.contains("fill=\"#3a3a98\""), "high endpoint");

    // scale_colour_viridis_d & _c for Viridis, Plasma, Cividis
    for (variant, lo_hex, hi_hex) in [
        ("Viridis", "#440154", "#FDE725"),
        ("Plasma", "#0D0887", "#F0F921"),
        ("Cividis", "#00204D", "#FFEA46"),
    ] {
        let svg_vd = render(&format!(
            r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("g", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [gg.geom_point(), gg.scale_colour_viridis_d(option=gg.Viridis.{variant})]?)?
"#
        ));
        assert_valid_svg(&svg_vd);
        let pvd = geom_section(&svg_vd, "point");
        assert!(
            pvd.contains(lo_hex) && pvd.contains(hi_hex),
            "viridis_d {variant}"
        );

        let svg_vc = render(&format!(
            r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("v", Column.Num([0.0, 1.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="v"), [gg.geom_point(), gg.scale_colour_viridis_c(option=gg.Viridis.{variant})]?)?
"#
        ));
        assert_valid_svg(&svg_vc);
        let pvc = geom_section(&svg_vc, "point");
        assert!(
            pvc.contains(lo_hex) && pvc.contains(hi_hex),
            "viridis_c {variant}"
        );
    }

    // scale_colour_grey == scale_colour_gray
    let svg_grey = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("g", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [gg.geom_point(), gg.scale_colour_grey()]?)?
"#,
    );
    let svg_gray = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("g", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [gg.geom_point(), gg.scale_colour_gray()]?)?
"#,
    );
    assert_valid_svg(&svg_grey);
    assert_eq!(svg_grey, svg_gray);
    assert!(geom_section(&svg_grey, "point").contains("#333333"));
    assert!(geom_section(&svg_grey, "point").contains("#CCCCCC"));

    // scale_colour_brewer: qualitative Set1, sequential Blues, diverging RdBu
    for (palette, hex0, hex1) in [
        ("Set1", "#E41A1C", "#377EB8"),
        ("Blues", "#F7FBFF", "#08306B"),
        ("RdBu", "#67001F", "#053061"),
    ] {
        let svg_b = render(&format!(
            r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("g", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [gg.geom_point(), gg.scale_colour_brewer(palette=gg.Brewer.{palette})]?)?
"#
        ));
        assert_valid_svg(&svg_b);
        let pb = geom_section(&svg_b, "point");
        assert!(pb.contains(hex0) && pb.contains(hex1), "Brewer.{palette}");
    }

    // R named colours render as #rrggbb
    let svg_r = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(colour="grey30"),
    gg.geom_line(colour="steelblue4"),
    gg.geom_hline(yintercept=1.5, colour="tomato"),
    gg.geom_vline(xintercept=1.5, colour="forestgreen"),
]?)?
"#,
    );
    assert_valid_svg(&svg_r);
    assert!(geom_section(&svg_r, "point").contains("fill=\"#4d4d4d\""));
    assert!(geom_section(&svg_r, "line").contains("stroke=\"#36648b\""));
    assert!(geom_section(&svg_r, "hline").contains("stroke=\"#ff6347\""));
    assert!(geom_section(&svg_r, "vline").contains("stroke=\"#228b22\""));
}

#[test]
fn non_colour_aesthetic_scales_size_alpha_shape_and_linetype() {
    // scale_size + scale_alpha
    let svg_sa = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0]?)),
    ("sz", Column.Num([10.0, 50.0, 100.0]?)),
    ("al", Column.Num([0.0, 0.5, 1.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", size="sz", alpha="al"), [
    gg.geom_point(),
    gg.scale_size(range=(2.0, 8.0)),
    gg.scale_alpha(range=(0.2, 0.9)),
]?)?
"#,
    );
    assert_valid_svg(&svg_sa);
    let radii: Vec<f64> = geom_section(&svg_sa, "point")
        .split("<circle ")
        .skip(1)
        .map(|c| parse_attr(c, "r"))
        .collect();
    assert_eq!(radii.len(), 3);
    assert!(radii[0] < radii[1] && radii[1] < radii[2]);
    assert!(geom_section(&svg_sa, "point").contains("opacity=\"0.20\""));
    assert!(geom_section(&svg_sa, "point").contains("opacity=\"0.90\""));
    assert!(svg_sa.contains(">sz</text>") && svg_sa.contains(">al</text>"));

    // All 6 default shapes + solid=False + manual shape + merged colour+shape legend
    let svg_6 = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]?)),
    ("s", Column.Text(["a", "b", "c", "d", "e", "f"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", shape="s"), [gg.geom_point(), gg.scale_shape()]?)?
"#,
    );
    assert_valid_svg(&svg_6);
    let p6 = geom_section(&svg_6, "point");
    assert_eq!(p6.matches("<circle ").count(), 1, "Circle");
    assert_eq!(p6.matches("<polygon ").count(), 2, "Triangle + Diamond");
    assert_eq!(p6.matches("<rect ").count(), 1, "Square");
    assert_eq!(p6.matches("<path ").count(), 2, "Plus + Cross");

    let svg_hollow = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("g", Column.Text(["a", "b"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g", shape="g"), [gg.geom_point(), gg.scale_shape(solid=False)]?)?
"#,
    );
    assert_valid_svg(&svg_hollow);
    assert!(geom_section(&svg_hollow, "point").contains("fill=\"none\" stroke="));
    // Merged colour + shape legend has ONE legend title, not two.
    assert_eq!(svg_hollow.matches(">g</text>").count(), 1);

    let svg_manual_sh = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("g", Column.Text(["a", "b"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", shape="g"), [gg.geom_point(), gg.scale_shape_manual({"a": gg.Shape.Diamond, "b": gg.Shape.Cross}?)]?)?
"#,
    );
    assert_valid_svg(&svg_manual_sh);
    let pms = geom_section(&svg_manual_sh, "point");
    assert_eq!(pms.matches("<polygon ").count(), 1);
    assert_eq!(pms.matches("<path ").count(), 1);

    // scale_linetype + scale_linetype_manual
    let svg_lt = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 1.0, 2.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("g", Column.Text(["a", "a", "b", "b"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", linetype="g"), [
    gg.geom_line(),
    gg.scale_linetype_manual({"a": gg.Linetype.Dashed, "b": gg.Linetype.Dotted}?),
]?)?
"#,
    );
    assert_valid_svg(&svg_lt);
    let lines = geom_section(&svg_lt, "line");
    assert_eq!(lines.matches("stroke-dasharray=").count(), 2);
    assert!(svg_lt.contains(">g</text>"));

    let svg_lt_def = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 1.0, 2.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("g", Column.Text(["a", "a", "b", "b"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", linetype="g"), [gg.geom_line(), gg.scale_linetype()]?)?
"#,
    );
    assert_valid_svg(&svg_lt_def);
    assert!(geom_section(&svg_lt_def, "line").contains("stroke-dasharray="));
}

#[test]
fn number_labels_preserve_large_integers_and_fine_decimal_steps() {
    let svg = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([1000000000000000.0, 1000000000000001.0]?)),
    ("y", Column.Num([1.0e-13, 2.0e-13]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.scale_x_continuous(breaks=Some([1000000000000000.0, 1000000000000001.0]?), labels=gg.LabelFormat.Number(1.0)),
    gg.scale_y_continuous(breaks=Some([1.0e-13, 2.0e-13]?), labels=gg.LabelFormat.Number(1.0e-13)),
]?)?
"#,
        10.0,
        5.0,
    );
    for label in [
        "1000000000000000",
        "1000000000000001",
        "0.0000000000001",
        "0.0000000000002",
    ] {
        assert!(
            svg.contains(&format!(">{label}</text>")),
            "{label} missing from {svg}"
        );
    }
}

#[test]
fn label_formats_and_unknown_column_diagnostics() {
    let svg_pct = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 0.5, 1.0]?)), ("y", Column.Num([1000.0, 2000.0, 3000.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.scale_x_continuous(breaks=Some([0.0, 0.5, 1.0]?), labels=gg.LabelFormat.Percent),
    gg.scale_y_continuous(breaks=Some([1000.0, 2000.0, 3000.0]?), labels=gg.LabelFormat.Comma),
]?)?
"#,
    );
    assert_valid_svg(&svg_pct);
    assert!(svg_pct.contains(">50%</text>") && svg_pct.contains(">100%</text>"));
    assert!(svg_pct.contains(">1,000</text>") && svg_pct.contains(">3,000</text>"));

    let svg_fmt2 = render(
        r#"
data = gg.table([("x", Column.Num([100.0, 1000.0]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.scale_x_continuous(breaks=Some([100.0, 1000.0]?), labels=gg.LabelFormat.Dollar),
    gg.scale_y_continuous(breaks=Some([1.0, 1.5, 2.0]?), labels=gg.LabelFormat.Number(0.01)),
]?)?
"#,
    );
    assert_valid_svg(&svg_fmt2);
    assert!(svg_fmt2.contains(">$1,000</text>"));
    assert!(svg_fmt2.contains(">1.50</text>"));

    let svg_sci = render(
        r#"
data = gg.table([("x", Column.Num([1000.0, 50000.0]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.scale_x_continuous(breaks=Some([1000.0, 50000.0]?), labels=gg.LabelFormat.Scientific),
]?)?
"#,
    );
    assert_valid_svg(&svg_sci);
    assert!(svg_sci.contains("e+03</text>") || svg_sci.contains("e+04</text>"));

    // Invalid Number(0.0) and UnknownColumn hints.
    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("wt", Column.Num([1.0, 2.0]?)), ("mpg", Column.Num([20.0, 30.0]?)), ("cyl", Column.Int([4, 6]?))]?)?
match gg.ggplot(data.share(), gg.aes("wt", "mpg"), [gg.geom_point(), gg.scale_x_continuous(labels=gg.LabelFormat.Number(0.0))]?):
    case Err(PlotError.InvalidSetting(_)):
        print("zero_acc_ok")?
    case _:
        print("zero_acc_fail")?
match gg.ggplot(data.share(), gg.aes("wt", "mpg", colour="cly"), [gg.geom_point()]?):
    case Err(PlotError.UnknownColumn(msg)):
        print("did you mean \"cyl\"?" in msg)?
    case _:
        print(False)?
match gg.ggplot(data.share(), gg.aes("wt", "mpg", colour="blue"), [gg.geom_point()]?):
    case Err(PlotError.UnknownColumn(msg)):
        print("pass colour=\"blue\" to a geom instead of aes()" in msg)?
    case _:
        print(False)?
"#,
    ));
    assert_eq!(out.trim(), "zero_acc_ok\nTrue\nTrue");
}

// ============================================================================
// Milestone 1: Themes, element tree, legends, & labels
// ============================================================================

#[test]
fn all_eight_builtin_themes_and_ink_paper_overrides() {
    let body_for = |theme_call: &str| {
        format!(
            r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([2.0, 4.0, 6.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), {theme_call}]?)?
"#
        )
    };
    let grey = render(&body_for("gg.theme_grey()"));
    let gray = render(&body_for("gg.theme_gray()"));
    let bw = render(&body_for("gg.theme_bw()"));
    let minimal = render(&body_for("gg.theme_minimal()"));
    let classic = render(&body_for("gg.theme_classic()"));
    let light = render(&body_for("gg.theme_light()"));
    let dark = render(&body_for("gg.theme_dark()"));
    let void_t = render(&body_for("gg.theme_void()"));
    let linedraw = render(&body_for("gg.theme_linedraw()"));
    for svg in [
        &grey, &gray, &bw, &minimal, &classic, &light, &dark, &void_t, &linedraw,
    ] {
        assert_valid_svg(svg);
    }
    assert_eq!(grey, gray);
    assert!(grey.contains("fill=\"#EBEBEB\""));
    assert!(bw.contains("stroke=\"#333333\""));
    assert!(minimal.contains("stroke=\"#EBEBEB\""));
    assert!(classic.contains("stroke=\"black\"") && !classic.contains("stroke=\"#EBEBEB\""));
    assert!(light.contains("stroke=\"#B3B3B3\""));
    assert!(dark.contains("fill=\"#7F7F7F\""));
    assert!(!void_t.contains(">x</text>") && !void_t.contains(">y</text>"));
    assert!(linedraw.contains("stroke=\"black\""));

    let custom = render(&body_for("gg.theme_minimal(ink=\"navy\", paper=\"ivory\")"));
    assert_valid_svg(&custom);
    assert!(custom.contains("fill=\"navy\""));
    assert!(custom.contains("fill=\"#fffff0\""));
}

#[test]
fn theme_element_inheritance_blanking_unblanking_and_text_styling() {
    let svg_blank = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.theme_minimal(),
    gg.theme(panel_grid=gg.element_blank()),
]?)?
"#,
    );
    assert_valid_svg(&svg_blank);
    // Minimal has no axis lines or ticks, so blanking panel_grid removes all <line> elements.
    assert_eq!(svg_blank.matches("<line ").count(), 0);

    let svg_unblank = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.theme_minimal(),
    gg.theme(
        panel_grid=gg.element_blank(),
        panel_grid_major_y=gg.element_line(colour="red"),
    ),
]?)?
"#,
    );
    assert_valid_svg(&svg_unblank);
    let red_lines: Vec<&str> = svg_unblank
        .lines()
        .filter(|l| l.starts_with("<line "))
        .collect();
    assert!(
        !red_lines.is_empty(),
        "selective un-blanking should restore major y grid"
    );
    for line in &red_lines {
        assert!(line.contains("stroke=\"red\""), "unexpected line: {line}");
        assert!(
            (parse_attr(line, "y1") - parse_attr(line, "y2")).abs() < 0.01,
            "only horizontal major y gridlines should be restored: {line}"
        );
    }

    let svg_text = render(
        r#"
data = gg.table([("x", Column.Text(["Alpha", "Beta", "Gamma"]?)), ("y", Column.Num([1.0, 2.0, 3.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.theme(axis_text_x=gg.element_text(face=gg.Face.Bold, angle=45)),
]?)?
"#,
    );
    assert_valid_svg(&svg_text);
    let alpha_tag = svg_text
        .lines()
        .find(|l| l.contains(">Alpha</text>"))
        .unwrap();
    assert!(alpha_tag.contains("font-weight=\"bold\""));
    assert!(alpha_tag.contains("rotate(-45.00)"));
}

#[test]
fn legend_positions_and_labels_helpers() {
    let for_pos = |pos: &str| {
        render(&format!(
            r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("grp", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="grp"), [gg.geom_point(), gg.theme(legend_position=gg.Legend.{pos})]?)?
"#
        ))
    };
    let s_right = for_pos("Right");
    let s_left = for_pos("Left");
    let s_top = for_pos("Top");
    let s_bottom = for_pos("Bottom");
    let s_hidden = for_pos("Hidden");
    for svg in [&s_right, &s_left, &s_top, &s_bottom, &s_hidden] {
        assert_valid_svg(svg);
    }
    assert!(!s_hidden.contains(">grp</text>"));

    let pos_of = |svg: &str| -> (f64, f64) {
        let tag = svg.lines().find(|l| l.contains(">grp</text>")).unwrap();
        (parse_attr(tag, "x"), parse_attr(tag, "y"))
    };
    let (rl, _, rpw, _) = parse_clip_rect(&s_right, "panel");
    assert!(pos_of(&s_right).0 > rl + rpw);
    let (ll, _, _, _) = parse_clip_rect(&s_left, "panel");
    assert!(pos_of(&s_left).0 < ll);
    let (_, tt, _, _) = parse_clip_rect(&s_top, "panel");
    assert!(pos_of(&s_top).1 < tt);
    let (_, bt, _, bph) = parse_clip_rect(&s_bottom, "panel");
    assert!(pos_of(&s_bottom).1 > bt + bph);

    // labs(title, subtitle, caption, tag, color), xlab, ylab, ggtitle
    let svg_labs = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("g", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [
    gg.geom_point(),
    gg.labs(title="Initial", subtitle="Sub1", caption="Source: test", tag="Fig 1", color="Group"),
    gg.xlab("X axis"),
    gg.ylab("Y axis"),
    gg.ggtitle("Main Title", subtitle="Sub Title"),
]?)?
"#,
    );
    assert_valid_svg(&svg_labs);
    assert!(svg_labs.contains(">Main Title</text>"));
    assert!(svg_labs.contains(">Sub Title</text>"));
    assert!(svg_labs.contains(">Source: test</text>"));
    assert!(svg_labs.contains(">Fig 1</text>"));
    assert!(svg_labs.contains(">Group</text>"));
    assert!(svg_labs.contains(">X axis</text>"));
    assert!(svg_labs.contains(">Y axis</text>"));

    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([1.0]?))]?)?
match gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.labs(colour="A", color="B")]?):
    case Err(PlotError.Conflict(_)):
        print("labs_conflict_ok")?
    case _:
        print("labs_conflict_fail")?
"#,
    ));
    assert_eq!(out.trim(), "labs_conflict_ok");
}

// ============================================================================
// Milestone 1: Multi-var facets & free space
// ============================================================================

#[test]
fn sparse_wrap_limits_observed_tuples_and_preserves_level_order() {
    let svg = render_size(
        r#"
values = [i for i in range(31, -1, -1)]?
data = gg.table([("a", Column.Int(copy(&values)?)), ("b", Column.Int(values))]?)?
p = gg.ggplot(data, gg.aes("a", "b"), [
    gg.geom_point(), gg.facet_wrap(["a", "b"]?, ncol=8),
]?)?
"#,
        32.0,
        16.0,
    );
    assert_eq!(svg.matches("data-panel=").count(), 32);
    let mut rest = svg.as_str();
    for i in 0..32 {
        rest = rest
            .split_once(&format!("a = {i}, b = {i}</text>"))
            .unwrap()
            .1;
    }
}

#[test]
fn multivar_facet_wrap_and_facet_grid_free_space() {
    // 3 observed combinations out of 4 possible (a, b) pairs -> 3 panels.
    let svg_mw = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 1.0, 2.0, 1.0, 2.0]?)),
    ("y", Column.Num([1.0, 2.0, 2.0, 3.0, 3.0, 4.0]?)),
    ("a", Column.Text(["A", "A", "A", "A", "B", "B"]?)),
    ("b", Column.Int([1, 1, 2, 2, 1, 1]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.facet_wrap(["a", "b"]?)]?)?
"#,
        10.0,
        5.0,
    );
    assert_valid_svg(&svg_mw);
    assert_eq!(svg_mw.matches("data-panel=").count(), 3);
    assert!(svg_mw.contains("a = A, b = 1"));
    assert!(svg_mw.contains("a = A, b = 2"));
    assert!(svg_mw.contains("a = B, b = 1"));
    assert!(!svg_mw.contains("a = B, b = 2"));

    // facet_grid with scales=FreeX, space=FreeX gives proportional column widths.
    let svg_free = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([0.0, 3.0, 0.0, 9.0, 0.0, 3.0, 0.0, 9.0]?)),
    ("y", Column.Num([1.0, 2.0, 1.0, 2.0, 3.0, 4.0, 3.0, 4.0]?)),
    ("r", Column.Text(["R1", "R1", "R1", "R1", "R2", "R2", "R2", "R2"]?)),
    ("c", Column.Text(["narrow", "narrow", "wide", "wide", "narrow", "narrow", "wide", "wide"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.facet_grid(rows="r", cols="c", scales=gg.Scales.FreeX, space=gg.Scales.FreeX),
]?)?
"#,
        12.0,
        6.0,
    );
    assert_valid_svg(&svg_free);
    assert_eq!(svg_free.matches("data-panel=").count(), 4);
    let (_, _, w_narrow, _) = parse_clip_rect(&svg_free, "panel-0");
    let (_, _, w_wide, _) = parse_clip_rect(&svg_free, "panel-1");
    assert!(
        (w_wide - w_narrow * 3.0).abs() < 0.03,
        "space=FreeX should make wide column proportionally wider: narrow={w_narrow}, wide={w_wide}"
    );

    // Compare against space=Fixed where column widths are equal.
    let svg_fixed = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([0.0, 3.0, 0.0, 9.0, 0.0, 3.0, 0.0, 9.0]?)),
    ("y", Column.Num([1.0, 2.0, 1.0, 2.0, 3.0, 4.0, 3.0, 4.0]?)),
    ("r", Column.Text(["R1", "R1", "R1", "R1", "R2", "R2", "R2", "R2"]?)),
    ("c", Column.Text(["narrow", "narrow", "wide", "wide", "narrow", "narrow", "wide", "wide"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.facet_grid(rows="r", cols="c", scales=gg.Scales.FreeX, space=gg.Scales.Fixed),
]?)?
"#,
        12.0,
        6.0,
    );
    assert_valid_svg(&svg_fixed);
    let (_, _, fw0, _) = parse_clip_rect(&svg_fixed, "panel-0");
    let (_, _, fw1, _) = parse_clip_rect(&svg_fixed, "panel-1");
    assert!(
        (fw0 - fw1).abs() < 0.05,
        "space=Fixed should keep equal column widths: {fw0} vs {fw1}"
    );
}

// ============================================================================
// Milestone 1 audit regression tests (blockers 1-15)
// ============================================================================

#[test]
fn xlim_ylim_preserve_scale_transforms_in_either_order() {
    for order in [
        "gg.scale_x_log10(), gg.xlim(1, 100)",
        "gg.xlim(1, 100), gg.scale_x_log10()",
    ] {
        let svg = render(&format!(
            r#"
data = gg.table([("x", Column.Num([1.0, 10.0, 100.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), {order}]?)?
"#
        ));
        assert_valid_svg(&svg);
        let cxs: Vec<f64> = geom_section(&svg, "point")
            .split("<circle ")
            .skip(1)
            .map(|c| parse_attr(c, "cx"))
            .collect();
        assert_eq!(cxs.len(), 3);
        let d1 = cxs[1] - cxs[0];
        let d2 = cxs[2] - cxs[1];
        assert!(
            (d1 - d2).abs() < 0.5,
            "log10 spacing should survive xlim in order `{order}`: {cxs:?}"
        );
    }
}

#[test]
fn colour_na_value_and_continuous_limits_censoring() {
    let svg_paint = render(
        r##"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("v", Column.MaybeNum([Some(0.0), Some(5.0), Some(20.0), Nothing]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="v"), [
    gg.geom_point(),
    gg.scale_colour_gradient(low="#000000", high="#ffffff", limits=(0.0, 10.0), na_value="red"),
]?)?
"##,
    );
    assert_valid_svg(&svg_paint);
    let pts = geom_section(&svg_paint, "point");
    assert_eq!(pts.matches("<circle ").count(), 4);
    assert_eq!(pts.matches("fill=\"red\"").count(), 2, "{pts}");

    let svg_omit = render(
        r##"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("v", Column.MaybeNum([Some(0.0), Some(5.0), Some(20.0), Nothing]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="v"), [
    gg.geom_point(),
    gg.scale_colour_gradient(low="#000000", high="#ffffff", limits=(0.0, 10.0), na_value=""),
]?)?
"##,
    );
    assert_valid_svg(&svg_omit);
    assert_eq!(
        geom_section(&svg_omit, "point").matches("<circle ").count(),
        2
    );
}

#[test]
fn ribbon_default_alpha_bar_mapped_alpha_and_reference_single_alpha() {
    let svg_rib = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0]?)),
    ("lo", Column.Num([0.0, 1.0, 0.5]?)),
    ("hi", Column.Num([2.0, 3.0, 2.5]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", ymin="lo", ymax="hi"), [gg.geom_ribbon()]?)?
"#,
    );
    assert_valid_svg(&svg_rib);
    let rib = geom_section(&svg_rib, "ribbon");
    assert!(rib.contains("fill-opacity=\"0.30\""), "{rib}");

    let svg_bar = render(
        r#"
data = gg.table([
    ("x", Column.Text(["A", "B"]?)),
    ("y", Column.Num([2.0, 4.0]?)),
    ("a", Column.Num([0.2, 0.9]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", alpha="a"), [gg.geom_col()]?)?
"#,
    );
    assert_valid_svg(&svg_bar);
    let col = geom_section(&svg_bar, "col");
    assert!(col.contains("fill-opacity=\"0.10\""), "{col}");

    let svg_ref = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.geom_hline(yintercept=1.5, alpha=0.5),
    gg.geom_vline(xintercept=1.5, alpha=0.5),
    gg.geom_abline(slope=1.0, intercept=0.0, alpha=0.5),
]?)?
"#,
    );
    assert_valid_svg(&svg_ref);
    for name in ["hline", "vline", "abline"] {
        let sec = geom_section(&svg_ref, name);
        assert!(
            !sec.contains("stroke-opacity="),
            "{name} should not double-apply alpha: {sec}"
        );
    }
}

#[test]
fn abline_reversed_axis_clipping_and_reference_line_mapped_validation() {
    // Under scale_y_reverse(), y = x goes from (x=1, y=1) at top-left to (x=3, y=3) at bottom-right.
    let svg_rev = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 3.0]?)), ("y", Column.Num([1.0, 3.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.scale_y_reverse(),
    gg.geom_abline(slope=1.0, intercept=0.0),
]?)?
"#,
    );
    assert_valid_svg(&svg_rev);
    let ab = geom_section(&svg_rev, "abline");
    let line = ab.split("<line ").nth(1).unwrap();
    let x1 = parse_attr(line, "x1");
    let y1 = parse_attr(line, "y1");
    let x2 = parse_attr(line, "x2");
    let y2 = parse_attr(line, "y2");
    // As x increases, reversed y increases downward -> (x2 - x1) and (y2 - y1) have the same sign.
    assert!((x2 - x1) * (y2 - y1) > 0.0, "{line}");

    // Extreme slope/intercept clips cleanly without non-finite coordinates.
    let svg_clip = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 10.0]?)), ("y", Column.Num([0.0, 10.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.geom_abline(slope=1.0e50, intercept=-1.0e51),
]?)?
"#,
    );
    assert_valid_svg(&svg_clip);
    assert!(!svg_clip.contains("inf") && !svg_clip.contains("NaN"));

    // Discrete mapped y on geom_hline is rejected with WrongKind.
    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("c", Column.Text(["A", "B"]?))]?)?
match gg.ggplot(data, gg.aes(y="c"), [gg.geom_hline(inherit_aes=True)]?):
    case Err(PlotError.WrongKind(_)):
        print("ok")?
    case _:
        print("unexpected")?
"#,
    ));
    assert_eq!(out.trim(), "ok");
}

#[test]
fn faceted_discrete_labels_coord_fixed_facets_and_facet_tag() {
    // Facet panel missing a discrete level must not fail when discrete labels are supplied.
    let svg_lbl = render_size(
        r#"
data = gg.table([
    ("x", Column.Text(["A", "B", "A"]?)),
    ("y", Column.Num([1.0, 2.0, 3.0]?)),
    ("g", Column.Text(["k1", "k2", "k1"]?)),
    ("p", Column.Text(["P1", "P1", "P2"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [
    gg.geom_point(),
    gg.scale_x_discrete(labels=Some(["Alpha", "Beta"]?)),
    gg.scale_colour_hue(labels=Some(["One", "Two"]?)),
    gg.facet_wrap("p", ncol=2),
    gg.labs(title="Faceted", tag="A", caption="Source"),
    gg.theme(legend_position=gg.Legend.Bottom, plot_margin=12),
]?)?
"#,
        10.0,
        5.0,
    );
    assert_valid_svg(&svg_lbl);
    assert!(svg_lbl.contains(">Alpha</text>") && svg_lbl.contains(">One</text>"));
    assert!(svg_lbl.contains(">A</text>") && svg_lbl.contains(">Source</text>"));

    // coord_fixed + facets converges cleanly without runaway margin shrinkage.
    let svg_fix = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([0.0, 10.0, 0.0, 5.0]?)),
    ("y", Column.Num([0.0, 5.0, 0.0, 10.0]?)),
    ("p", Column.Text(["P1", "P1", "P2", "P2"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.coord_fixed(ratio=1.0),
    gg.facet_wrap("p", ncol=2, scales=gg.Scales.Free),
]?)?
"#,
        10.0,
        5.0,
    );
    assert_valid_svg(&svg_fix);
    assert_eq!(svg_fix.matches("data-panel=").count(), 2);
}

#[test]
fn guide_break_filtering_per_group_density_overrides_and_xml_preflight() {
    // Out-of-range break in colourbar must not shift labels onto the wrong remaining breaks.
    let svg_cbar = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("v", Column.Num([2.0, 10.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="v"), [
    gg.geom_point(),
    gg.scale_colour_viridis_c(breaks=Some([0.0, 5.0, 10.0]?), labels=Some(["zero", "five", "ten"]?)),
]?)?
"#,
    );
    assert_valid_svg(&svg_cbar);
    assert!(!svg_cbar.contains(">zero</text>"), "{svg_cbar}");
    assert!(svg_cbar.contains(">five</text>") && svg_cbar.contains(">ten</text>"));

    // Constant geom_text(label=...), geom_line(linetype=...), and aes(size=...) on geom_line().
    let svg_ovr = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0]?)),
    ("y", Column.Num([1.0, 3.0, 2.0]?)),
    ("g", Column.Text(["A", "B", "A"]?)),
    ("sz", Column.Num([10.0, 50.0, 100.0]?)),
    ("lbl", Column.Text(["one", "two", "three"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", size="sz", linetype="g", label="lbl"), [
    gg.geom_line(linewidth=0.5, linetype=gg.Linetype.Dashed),
    gg.geom_point(),
    gg.geom_text(label="FIXED"),
]?)?
"#,
    );
    assert_valid_svg(&svg_ovr);
    assert!(geom_section(&svg_ovr, "text").contains(">FIXED</text>"));
    assert!(!geom_section(&svg_ovr, "text").contains(">one</text>"));
    // Line must use linewidth=0.5mm (~1.42pt), NOT size scale (up to 6mm).
    let ln = geom_section(&svg_ovr, "line");
    assert!(ln.contains("stroke-width=\"1.42\""), "{ln}");
    assert!(ln.contains("stroke-dasharray="), "{ln}");

    // Grouped histogram after_stat("ncount") peaks at 1.0 for every group independently.
    let svg_hist = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0]?)),
    ("g", Column.Text(["big", "big", "big", "big", "big", "small", "small"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", gg.after_stat("ncount"), fill="g"), [
    gg.geom_histogram(bins=2, position=gg.position_dodge()),
]?)?
"#,
    );
    assert_valid_svg(&svg_hist);
    let heights: Vec<f64> = geom_section(&svg_hist, "histogram")
        .split("<rect ")
        .skip(1)
        .map(|r| parse_attr(r, "height"))
        .collect();
    assert_eq!(heights.len(), 2);
    assert!(
        (heights[0] - heights[1]).abs() < 0.5,
        "per-group ncount should peak equally at 1.0: {heights:?}"
    );

    // Unsupported after_stat aesthetic & XML control character in geom_text preflight cleanly.
    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
match gg.ggplot(data.share(), gg.aes("x", "y", fill=gg.after_stat("count")), [gg.geom_point()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("bad_stat")?
    case _:
        print("unexpected")?
p_bad = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_text(label="\u{7}")]?)?
mut out_buf = std.io.cursor(std.bytes.empty()?)
match p_bad.write_svg(&mut out_buf):
    case Err(PlotError.InvalidSetting(_)):
        print("preflight", out_buf.data.len())?
    case _:
        print("unexpected")?
"#,
    ));
    assert_eq!(out.trim(), "bad_stat\npreflight 0");
}

#[test]
fn round2_facet_flip_space_free_discrete_labels_strips_and_plot_level_aes() {
    // Blocker 1: facet_grid + coord_flip + scales=FreeX + space=FreeX scales row heights proportionally.
    let svg_flip = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([0.0, 3.0, 0.0, 9.0]?)),
    ("y", Column.Num([1.0, 2.0, 1.0, 2.0]?)),
    ("r", Column.Text(["R1", "R1", "R2", "R2"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.coord_flip(),
    gg.facet_grid(rows="r", scales=gg.Scales.FreeX, space=gg.Scales.FreeX),
]?)?
"#,
        8.0,
        8.0,
    );
    assert_valid_svg(&svg_flip);
    let (_, _, _, h_narrow) = parse_clip_rect(&svg_flip, "panel-0");
    let (_, _, _, h_wide) = parse_clip_rect(&svg_flip, "panel-1");
    assert!(
        (h_wide - h_narrow * 3.0).abs() < 0.03,
        "coord_flip + facet_grid(rows=..., scales=FreeX, space=FreeX) should give R2 taller panel: {h_narrow} vs {h_wide}"
    );

    // Blocker 2: scales=FreeX with scale_x_discrete(labels=Some(...)) maps each panel level to its own label.
    let svg_free_lbl = render_size(
        r#"
data = gg.table([
    ("x", Column.Text(["A", "B", "B"]?)),
    ("y", Column.Num([1.0, 2.0, 3.0]?)),
    ("p", Column.Text(["P1", "P1", "P2"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.scale_x_discrete(labels=Some(["Alpha", "Beta"]?)),
    gg.facet_wrap("p", ncol=2, scales=gg.Scales.FreeX),
]?)?
"#,
        10.0,
        4.0,
    );
    assert_valid_svg(&svg_free_lbl);
    let panel1 = svg_free_lbl
        .split("data-panel=\"1\"")
        .nth(1)
        .unwrap()
        .split("</g>\n</g>\n</g>")
        .next()
        .unwrap();
    assert!(panel1.contains(">Beta</text>"), "{panel1}");
    assert!(!panel1.contains(">Alpha</text>"), "{panel1}");

    // Blocker 3: theme(plot_title=element_blank()) must NOT wipe out facet strips; strip_text=element_blank() does.
    let svg_strip_ok = render_size(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("p", Column.Text(["P1", "P2"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.facet_wrap("p", ncol=2),
    gg.theme(plot_title=gg.element_blank()),
]?)?
"#,
        10.0,
        4.0,
    );
    assert_valid_svg(&svg_strip_ok);
    assert!(svg_strip_ok.contains("p = P1") && svg_strip_ok.contains("p = P2"));

    let svg_strip_blank = render_size(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("p", Column.Text(["P1", "P2"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.facet_wrap("p", ncol=2),
    gg.theme(strip_text=gg.element_blank()),
]?)?
"#,
        10.0,
        4.0,
    );
    assert_valid_svg(&svg_strip_blank);
    assert!(!svg_strip_blank.contains("p = P1") && !svg_strip_blank.contains("p = P2"));

    // Blocker 4: plot-level invalid aes rejected even with 0 layers; after_stat("") rejected eagerly.
    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
match gg.ggplot(data.share(), gg.aes("x", "y", colour="x", color="y"), []?):
    case Err(PlotError.Conflict(_)):
        print("conflict_0")?
    case _:
        print("unexpected")?
match gg.ggplot(data.share(), gg.aes("x", "y", alpha=gg.factor("x")), [gg.geom_hline(yintercept=1)]?):
    case Err(PlotError.InvalidSetting(_)):
        print("bad_factor")?
    case _:
        print("unexpected")?
match gg.ggplot(data, gg.aes("x", gg.after_stat("")), [gg.geom_bar()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("empty_stat")?
    case _:
        print("unexpected")?
"#,
    ));
    assert_eq!(out.trim(), "conflict_0\nbad_factor\nempty_stat");
}

#[test]
fn review_fixes_colours_metrics_stats_and_int_dimensions() {
    // X11/R named colours green, grey, gray, purple must resolve to X11 hex consistently with gradients.
    let svg_x11 = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("c", Column.Text(["a", "b", "c", "d"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="c"), [
    gg.geom_point(),
    gg.scale_colour_manual({"a": "green", "b": "grey", "c": "gray", "d": "purple"}?),
]?)?
"#,
    );
    assert_valid_svg(&svg_x11);
    let pts = geom_section(&svg_x11, "point");
    assert!(
        pts.contains("fill=\"#00ff00\""),
        "green must be X11 #00ff00: {pts}"
    );
    assert!(
        pts.contains("fill=\"#bebebe\""),
        "grey/gray must be X11 #bebebe: {pts}"
    );
    assert!(
        pts.contains("fill=\"#a020f0\""),
        "purple must be X11 #a020f0: {pts}"
    );
    assert!(!pts.contains("fill=\"green\""), "{pts}");
    assert!(!pts.contains("fill=\"grey\""), "{pts}");
    assert!(!pts.contains("fill=\"purple\""), "{pts}");

    // Gradient rounding: identical endpoints must not lose 1 LSB, and 0.5 midpoint rounds to #808080.
    let svg_grad = render(
        r##"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?)), ("v", Column.Num([0.0, 0.5, 1.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="v"), [
    gg.geom_point(),
    gg.scale_colour_gradient(low="#000000", high="#ffffff"),
]?)?
"##,
    );
    assert_valid_svg(&svg_grad);
    let gpts = geom_section(&svg_grad, "point");
    assert!(
        gpts.contains("fill=\"#808080\""),
        "0.5 midpoint should round to #808080: {gpts}"
    );

    let svg_const = render(
        r##"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("v", Column.Num([0.0, 1.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="v"), [
    gg.geom_point(),
    gg.scale_colour_gradient(low="#030303", high="#030303"),
]?)?
"##,
    );
    assert!(
        geom_section(&svg_const, "point").contains("fill=\"#030303\""),
        "{svg_const}"
    );

    // format_comma and LabelFormat.Dollar must not emit scientific notation around [999999.5, 1000000).
    let svg_comma = render(
        r#"
data = gg.table([("x", Column.Num([999999.0, 1000000.0]?)), ("y", Column.Num([999999.0, 1000000.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.scale_x_continuous(breaks=Some([999999.0, 999999.5, 1000000.0]?), labels=gg.LabelFormat.Comma),
    gg.scale_y_continuous(breaks=Some([999999.0, 999999.5, 1000000.0]?), labels=gg.LabelFormat.Dollar),
]?)?
"#,
    );
    assert_valid_svg(&svg_comma);
    assert!(svg_comma.contains(">999,999.5</text>"), "{svg_comma}");
    assert!(svg_comma.contains(">$999,999.5</text>"), "{svg_comma}");
    assert!(!svg_comma.contains("1e+06"), "{svg_comma}");

    // Integer width/height/dpi on write_svg and save, plus histogram precision & geom_text/theme bounds.
    let out = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([-100.0, -95.0, -90.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?))]?)?
p_ok = gg.ggplot(data.share(), gg.aes("x", "y"), [gg.geom_point()]?)?
mut buf = std.io.cursor(std.bytes.empty()?)
drop(p_ok.write_svg(&mut buf, width=6, height=4, dpi=300)?)
print(len(buf.data) > 0)?

# Histogram boundary/center precision loss rejected cleanly.
p_hb = gg.ggplot(data.share(), gg.aes("x"), [gg.geom_histogram(binwidth=1.0, boundary=1.0e20)]?)?
mut b1 = std.io.cursor(std.bytes.empty()?)
match p_hb.write_svg(&mut b1):
    case Err(PlotError.InvalidSetting(_)):
        print("hist_boundary_err")?
    case _:
        print("unexpected_hb")?

p_hc = gg.ggplot(data.share(), gg.aes("x"), [gg.geom_histogram(binwidth=1.0, center=1.0e20)]?)?
mut b2 = std.io.cursor(std.bytes.empty()?)
match p_hc.write_svg(&mut b2):
    case Err(PlotError.InvalidSetting(_)):
        print("hist_center_err")?
    case _:
        print("unexpected_hc")?

# Sub-ULP binwidth in default bins, explicit binwidth, power-of-2 boundary, and constant large x rejected cleanly.
ulp_df = gg.table([("x", Column.Num([1.0e10, 1.0e10 + 1.9073486328125e-6]?))]?)?
p_ulp = gg.ggplot(ulp_df, gg.aes("x"), [gg.geom_histogram(bins=4)]?)?
mut b3 = std.io.cursor(std.bytes.empty()?)
match p_ulp.write_svg(&mut b3):
    case Err(PlotError.InvalidSetting(_)):
        print("hist_ulp_err")?
    case _:
        print("unexpected_ulp")?

half_ulp_df = gg.table([("x", Column.Num([1.0e15, 1.0e15 + 0.45, 1.0e15 + 0.55, 1.0e15 + 3.0]?))]?)?
p_hu1 = gg.ggplot(half_ulp_df.share(), gg.aes("x"), [gg.geom_histogram()]?)?
mut b4 = std.io.cursor(std.bytes.empty()?)
match p_hu1.write_svg(&mut b4):
    case Err(PlotError.InvalidSetting(_)):
        print("hist_half_ulp_default")?
    case _:
        print("unexpected_hu1")?

p_hu2 = gg.ggplot(half_ulp_df, gg.aes("x"), [gg.geom_histogram(binwidth=0.1)]?)?
mut b5 = std.io.cursor(std.bytes.empty()?)
match p_hu2.write_svg(&mut b5):
    case Err(PlotError.InvalidSetting(_)):
        print("hist_half_ulp_bw")?
    case _:
        print("unexpected_hu2")?

pow2_df = gg.table([("x", Column.Num([9007199254740990.0, 9007199254740991.0, 9007199254740992.0, 9007199254740994.0]?))]?)?
p_pow2 = gg.ggplot(pow2_df, gg.aes("x"), [gg.geom_histogram(binwidth=1.0)]?)?
mut b6 = std.io.cursor(std.bytes.empty()?)
match p_pow2.write_svg(&mut b6):
    case Err(PlotError.InvalidSetting(_)):
        print("hist_pow2_err")?
    case _:
        print("unexpected_pow2")?

const_big_df = gg.table([("x", Column.Num([1.0e20, 1.0e20]?))]?)?
p_cbig = gg.ggplot(const_big_df, gg.aes("x"), [gg.geom_histogram()]?)?
mut b7 = std.io.cursor(std.bytes.empty()?)
match p_cbig.write_svg(&mut b7):
    case Err(PlotError.InvalidSetting(_)):
        print("hist_const_big_err")?
    case _:
        print("unexpected_cbig")?

# geom_text extreme vjust / nudge_x, Hue range, and theme scalars rejected eagerly.
match gg.ggplot(data.share(), gg.aes("x", "y"), [gg.geom_text(label="hi", vjust=1.0e308)]?):
    case Err(PlotError.InvalidSetting(_)):
        print("vjust_err")?
    case _:
        print("unexpected_vjust")?
match gg.ggplot(data.share(), gg.aes("x", "y"), [gg.geom_text(label="hi", nudge_x=1.75e308)]?):
    case Err(PlotError.InvalidSetting(_)):
        print("nudge_err")?
    case _:
        print("unexpected_nudge")?
match gg.ggplot(data.share(), gg.aes("x", "y", colour=gg.factor("x")), [gg.geom_point(), gg.scale_colour_hue(h=(-1.0e308, 1.0e308))]?):
    case Err(PlotError.InvalidSetting(_)):
        print("hue_err")?
    case _:
        print("unexpected_hue")?
match gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.theme(panel_spacing=1.0e308)]?):
    case Err(PlotError.InvalidSetting(_)):
        print("spacing_err")?
    case _:
        print("unexpected_spacing")?
"#,
    ));
    assert_eq!(
        out.trim(),
        "True\nhist_boundary_err\nhist_center_err\nhist_ulp_err\nhist_half_ulp_default\nhist_half_ulp_bw\nhist_pow2_err\nhist_const_big_err\nvjust_err\nnudge_err\nhue_err\nspacing_err"
    );
}

#[test]
fn review_fixes_linetype_blank_ribbon_preflight_and_extreme_refs() {
    // Linetype.Blank on smooth, ribbon, and errorbar must emit valid XML without malformed attributes.
    let svg_blank = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("y", Column.Num([2.0, 4.0, 6.0, 8.0]?)),
    ("lo", Column.Num([1.0, 3.0, 5.0, 7.0]?)),
    ("hi", Column.Num([3.0, 5.0, 7.0, 9.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_ribbon(mapping=gg.aes(ymin="lo", ymax="hi"), fill="steelblue", linetype=gg.Linetype.Blank),
    gg.geom_smooth(method=gg.Smooth.Lm, linetype=gg.Linetype.Blank),
    gg.geom_errorbar(mapping=gg.aes(ymin="lo", ymax="hi"), linetype=gg.Linetype.Blank),
]?)?
"#,
    );
    assert_valid_svg(&svg_blank);
    assert!(!svg_blank.contains("\"none/>"), "{svg_blank}");
    let rib = geom_section(&svg_blank, "ribbon");
    assert!(
        rib.contains("<polygon ") && rib.contains("stroke=\"none\""),
        "{rib}"
    );
    let sm = geom_section(&svg_blank, "smooth");
    assert!(
        sm.contains("<polygon ") && !sm.contains("<polyline "),
        "{sm}"
    );
    let eb = geom_section(&svg_blank, "errorbar");
    assert!(
        !eb.contains("<line "),
        "errorbar with Linetype.Blank should skip stem and caps: {eb}"
    );

    // Ribbon conflicts must fail during preflight with ZERO bytes written to the writer.
    let out = support::run_file_stdout(&program(
        r#"
dup = gg.table([
    ("x", Column.Num([1.0, 1.0]?)),
    ("lo", Column.Num([0.0, 0.0]?)),
    ("hi", Column.Num([2.0, 3.0]?)),
]?)?
p_dup = gg.ggplot(dup, gg.aes("x", ymin="lo", ymax="hi"), [gg.geom_ribbon()]?)?
mut o1 = std.io.cursor(std.bytes.empty()?)
match p_dup.write_svg(&mut o1):
    case Err(PlotError.Conflict(_)):
        print(len(o1.data))?
    case _:
        print("unexpected_dup")?

vary = gg.table([
    ("x", Column.Num([1.0, 2.0]?)),
    ("lo", Column.Num([0.0, 0.0]?)),
    ("hi", Column.Num([2.0, 3.0]?)),
    ("f", Column.Text(["a", "b"]?)),
    ("g", Column.Text(["same", "same"]?)),
    ("p", Column.Text(["P1", "P1"]?)),
]?)?
p_vary = gg.ggplot(vary, gg.aes("x", ymin="lo", ymax="hi", fill="f", group="g"), [
    gg.geom_ribbon(),
    gg.facet_wrap("p"),
]?)?
mut o2 = std.io.cursor(std.bytes.empty()?)
match p_vary.write_svg(&mut o2):
    case Err(PlotError.Conflict(_)):
        print(len(o2.data))?
    case _:
        print("unexpected_vary")?
"#,
    ));
    assert_eq!(out.trim(), "0\n0");

    // Extreme geom_hline/vline must never emit inf/-inf SVG coordinates.
    let svg_ext = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 1.0e-250]?)), ("y", Column.Num([0.0, 1.0e-250]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.geom_hline(yintercept=1.0e100),
    gg.geom_vline(xintercept=1.0e100),
]?)?
"#,
    );
    assert_valid_svg(&svg_ext);
    assert!(!svg_ext.contains("inf"), "{svg_ext}");
}

#[test]
fn review_fixes_facets_strips_panel_spacing_and_legend_margins() {
    // 1. Faceted plot with bordered plot_background draws plot_background only once (not inside panels).
    let svg_bg = render_size(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("p", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.facet_wrap("p", ncol=2),
    gg.theme(plot_background=gg.element_rect(fill="white", colour="red", linewidth=1.0)),
]?)?
"#,
        8.0,
        4.0,
    );
    assert_valid_svg(&svg_bg);
    assert_eq!(svg_bg.matches("stroke=\"red\"").count(), 1, "{svg_bg}");

    // 2. panel_spacing shifts panel-1 X translation rightward.
    let svg_sp0 = render_size(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("p", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.facet_wrap("p", ncol=2), gg.theme(panel_spacing=0)]?)?
"#,
        8.0,
        4.0,
    );
    let svg_sp24 = render_size(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("p", Column.Text(["A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.facet_wrap("p", ncol=2), gg.theme(panel_spacing=24)]?)?
"#,
        8.0,
        4.0,
    );
    assert_valid_svg(&svg_sp0);
    assert_valid_svg(&svg_sp24);
    let p1_x = |svg: &str| -> f64 {
        let marker = "<g data-panel=\"1\" transform=\"translate(";
        let rest = svg.split(marker).nth(1).unwrap();
        rest.split(',').next().unwrap().parse::<f64>().unwrap()
    };
    assert!(
        p1_x(&svg_sp24) > p1_x(&svg_sp0) + 10.0,
        "panel_spacing=24 should shift panel 1 right"
    );

    // 3. Long facet strip wraps strictly within strip_background [left, left + pw].
    let svg_strip = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0]?)),
    ("y", Column.Num([1.0, 2.0]?)),
    ("p", Column.Text(["Very Long Category Name That Must Wrap Inside Strip", "Short"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_point(), gg.facet_wrap("p", ncol=2), gg.theme_bw()]?)?
"#,
        8.0,
        4.0,
    );
    assert_valid_svg(&svg_strip);
    let p0 = svg_strip
        .split("data-panel=\"0\"")
        .nth(1)
        .unwrap()
        .split("data-panel=\"1\"")
        .next()
        .unwrap();
    let strip_rect = p0.lines().find(|l| l.contains("fill=\"#D9D9D9\"")).unwrap();
    let strip_w = parse_attr(strip_rect, "width");
    for line in p0
        .lines()
        .filter(|l| l.contains("Very") || l.contains("Category") || l.contains("Strip"))
    {
        let tl = parse_attr(line, "textLength");
        assert!(
            tl <= strip_w + 0.1,
            "strip textLength {tl} exceeded strip_w {strip_w}: {line}"
        );
    }

    // 4. plot_margin=0 and plot_margin=20 with all 4 legend positions stay inside [0, w] x [0, h].
    for pm in [0, 20] {
        for pos in ["Left", "Right", "Top", "Bottom"] {
            let svg = render_size(
                &format!(
                    r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 1.0, 2.0]?)),
    ("y", Column.Num([1.0, 2.0, 2.0, 1.0]?)),
    ("g", Column.Text(["A", "B", "A", "B"]?)),
    ("p", Column.Text(["P1", "P1", "P2", "P2"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [
    gg.geom_point(),
    gg.facet_wrap("p", ncol=2),
    gg.theme(legend_position=gg.Legend.{pos}, plot_margin={pm}, legend_background=gg.element_rect(fill="white", colour="blue")),
]?)?
"#
                ),
                10.0,
                5.0,
            );
            assert_valid_svg(&svg);
            let leg_rect = svg.lines().find(|l| l.contains("stroke=\"blue\"")).unwrap();
            let lx = parse_attr(leg_rect, "x");
            let ly = parse_attr(leg_rect, "y");
            let lw = parse_attr(leg_rect, "width");
            let lh = parse_attr(leg_rect, "height");
            assert!(
                lx >= -0.01 && ly >= -0.01,
                "pm={pm} pos={pos}: negative legend rect ({lx}, {ly})"
            );
            assert!(
                lx + lw <= 720.01 && ly + lh <= 360.01,
                "pm={pm} pos={pos}: legend rect overflows canvas"
            );
        }
    }

    // 5. Empty facet panel with density histogram must not stretch sibling density y-axis to 1.0.
    let svg_empty_facet = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0]?)),
    ("r", Column.Text(["R1", "R1", "R1", "R1", "R1", "R1", "R1", "R1", "R1", "R1", "R2"]?)),
    ("c", Column.Text(["C1", "C1", "C1", "C1", "C1", "C1", "C1", "C1", "C1", "C1", "C2"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", gg.after_stat("density")), [
    gg.geom_histogram(binwidth=20.0),
    gg.facet_grid(rows=["r"]?, cols=["c"]?),
]?)?
"#,
        8.0,
        6.0,
    );
    assert_valid_svg(&svg_empty_facet);
    // Max density is <= 0.05; if empty panel's untrained (0,1) polluted bounds, tick "1" would appear.
    assert!(
        !svg_empty_facet.contains(">1</text>"),
        "empty facet stretched density y-axis to 1: {svg_empty_facet}"
    );
}

#[test]
fn review_fixes_rotated_text_ticks_y_title_coord_fixed_and_size_guide() {
    // 1. Rotated geom_text applies vjust in the rotated frame (same translate pivot, different local y).
    let svg_v0 = render(
        r#"
data = gg.table([("x", Column.Num([5.0]?)), ("y", Column.Num([5.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_text(label="Rot", angle=90, vjust=0.0),
    gg.coord_cartesian(xlim=(0.0, 10.0), ylim=(0.0, 10.0), expand=False),
]?)?
"#,
    );
    let svg_v1 = render(
        r#"
data = gg.table([("x", Column.Num([5.0]?)), ("y", Column.Num([5.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_text(label="Rot", angle=90, vjust=1.0),
    gg.coord_cartesian(xlim=(0.0, 10.0), ylim=(0.0, 10.0), expand=False),
]?)?
"#,
    );
    let t0 = geom_section(&svg_v0, "text")
        .lines()
        .find(|l| l.contains("<text "))
        .unwrap();
    let t1 = geom_section(&svg_v1, "text")
        .lines()
        .find(|l| l.contains("<text "))
        .unwrap();
    assert_eq!(
        t0.split("transform=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap(),
        t1.split("transform=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap(),
        "rotated geom_text pivot should not shift with vjust"
    );
    assert!(
        parse_attr(t1, "y") > parse_attr(t0, "y") + 1.0,
        "local y should reflect vjust: {t0} vs {t1}"
    );

    // 2. Horizontal axis_title_y (angle=0) stays strictly on canvas and left of y-ticks.
    let svg_hy = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([10.0, 20.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.labs(y="Measurement Value"),
    gg.theme(axis_title_y=gg.element_text(angle=0)),
]?)?
"#,
    );
    assert_valid_svg(&svg_hy);
    let ytitle_line = svg_hy
        .lines()
        .find(|l| l.contains(">Measurement Value</text>"))
        .unwrap();
    let ytx = parse_attr(ytitle_line, "x");
    let ytw = parse_attr(ytitle_line, "textLength");
    assert!(
        ytx - ytw / 2.0 >= 0.0,
        "horizontal y_title clipped off left edge: {ytitle_line}"
    );
    let panel_rect = svg_hy
        .lines()
        .find(|l| l.contains("fill=\"#EBEBEB\""))
        .unwrap();
    let panel_left = parse_attr(panel_rect, "x");
    assert!(
        ytx + ytw / 2.0 < panel_left - 10.0,
        "horizontal y_title overlaps y-ticks: {ytitle_line}"
    );

    // 3. ±90° rotated x-axis ticks must not overshoot into x_title.
    for angle in [90, -90] {
        let svg_rt = render_size(
            &format!(
                r#"
data = gg.table([("x", Column.Text(["CategoryOne", "CategoryTwo"]?)), ("y", Column.Num([3.0, 5.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_col(),
    gg.labs(x="Category"),
    gg.theme(axis_text_x=gg.element_text(angle={angle}, size=14)),
]?)?
"#
            ),
            6.0,
            5.0,
        );
        assert_valid_svg(&svg_rt);
        let tick_line = svg_rt
            .lines()
            .find(|l| l.contains(">CategoryOne</text>"))
            .unwrap();
        let tick_tl = parse_attr(tick_line, "textLength");
        let tick_tr = tick_line
            .split("translate(")
            .nth(1)
            .unwrap()
            .split(')')
            .next()
            .unwrap();
        let tick_y: f64 = tick_tr.split(',').nth(1).unwrap().parse().unwrap();
        let xtitle_line = svg_rt
            .lines()
            .find(|l| l.contains(">Category</text>"))
            .unwrap();
        let xtitle_baseline = parse_attr(xtitle_line, "y");
        let xtitle_top = xtitle_baseline - parse_attr(xtitle_line, "font-size");
        assert!(
            tick_y + tick_tl <= xtitle_top + 0.5,
            "angle={angle} x-tick bottom ({}) overlapped x_title top ({})",
            tick_y + tick_tl,
            xtitle_top
        );
    }

    // 4. coord_fixed with long wrapped x_title + caption: fits cleanly when re-solve has room,
    //    and rejects with InvalidSetting (0 bytes written) when too narrow/tall to fit.
    let svg_cf_x = render(
        r#"
data = gg.table([("x", Column.Num([0.0, 2.0]?)), ("y", Column.Num([0.0, 2.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.labs(x="Horizontal Axis Title That Wraps", caption="Caption Line"),
    gg.coord_fixed(ratio=2.5),
]?)?
"#,
    );
    assert_valid_svg(&svg_cf_x);
    let cap_line = svg_cf_x
        .lines()
        .find(|l| l.contains(">Caption Line</text>"))
        .unwrap();
    let cap_top = parse_attr(cap_line, "y") - parse_attr(cap_line, "font-size");
    for xline in svg_cf_x
        .lines()
        .filter(|l| l.contains("Horizontal") || l.contains("Wraps"))
    {
        assert!(
            parse_attr(xline, "y") < cap_top,
            "wrapped x_title overlapped caption: {xline} vs {cap_line}"
        );
    }
    let cf_reject = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([0.0, 2.0]?)), ("y", Column.Num([0.0, 2.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.labs(x="A Very Long Horizontal Axis Title That Wraps Many Times", caption="Caption Line"),
    gg.coord_fixed(ratio=5.0),
]?)?
mut out = std.io.cursor(std.bytes.empty()?)
match p.write_svg(&mut out):
    case Err(PlotError.InvalidSetting(_)):
        print(len(out.data))?
    case _:
        print("unexpected")?
"#,
    ));
    assert_eq!(cf_reject.trim(), "0");

    let svg_cf_leg = render(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]?)),
    ("g", Column.Text(["G1", "G2", "G3", "G4", "G5", "G6", "G7", "G8"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g"), [
    gg.geom_point(),
    gg.labs(caption="Footer"),
    gg.scale_y_continuous(breaks=Some([1.0, 8.0]?)),
    gg.coord_fixed(ratio=0.1),
    gg.theme(legend_background=gg.element_rect(fill="white", colour="purple")),
]?)?
"#,
    );
    assert_valid_svg(&svg_cf_leg);
    let leg_rect = svg_cf_leg
        .lines()
        .find(|l| l.contains("stroke=\"#a020f0\""))
        .unwrap();
    let leg_bot = parse_attr(leg_rect, "y") + parse_attr(leg_rect, "height");
    let foot_line = svg_cf_leg
        .lines()
        .find(|l| l.contains(">Footer</text>"))
        .unwrap();
    let foot_top = parse_attr(foot_line, "y") - parse_attr(foot_line, "font-size");
    assert!(
        leg_bot <= foot_top + 0.5 && leg_bot <= 288.01,
        "side legend overlapped caption/canvas: {leg_bot} vs {foot_top}"
    );

    // 5. SizeGuide legend labels align on a single column x, and distinct LabelFormat keeps both colour and fill legends.
    let svg_sz = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 3.0]?)), ("y", Column.Num([1.0, 2.0, 3.0]?)), ("s", Column.Num([10.0, 50.0, 100.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", size="s", colour="s", fill="s"), [
    gg.geom_point(),
    gg.geom_col(),
    gg.scale_size(range=(1.0, 8.0), breaks=Some([10.0, 90.0]?)),
    gg.scale_colour_gradient(labels=gg.LabelFormat.Comma),
    gg.scale_fill_gradient(labels=gg.LabelFormat.Dollar),
]?)?
"#,
    );
    assert_valid_svg(&svg_sz);
    assert!(
        svg_sz.contains("panel-cbar-c") && svg_sz.contains("panel-cbar-f"),
        "distinct LabelFormat must keep both colour and fill colourbars"
    );
    let sz_labels: Vec<f64> = svg_sz
        .lines()
        .filter(|l| l.contains(">10</text>") || l.contains(">90</text>"))
        .filter(|l| l.contains("text-anchor=\"start\""))
        .map(|l| parse_attr(l, "x"))
        .collect();
    assert_eq!(sz_labels.len(), 2, "{svg_sz}");
    assert!(
        (sz_labels[0] - sz_labels[1]).abs() < 0.01,
        "SizeGuide labels misaligned: {sz_labels:?}"
    );
}

// ============================================================================
// Milestone 2: LOESS, new geoms/stats, dates, scales/guides/facets, fonts/PNG
// ============================================================================

fn program_with(header: &str, body: &str) -> String {
    format!(
        "import std.plot as gg\nimport std.io\nimport std.bytes\nfrom std.plot import Column, PlotError\nfrom std.io import StreamError\nfrom std.bytes import BytesError\n{header}\ndef main() -> Result[(), AllocError | IoError | PlotError | BytesError]:\n{}    Ok(())\n",
        body.lines()
            .map(|line| format!("    {line}\n"))
            .collect::<String>()
    )
}

fn render_size_with(header: &str, body: &str, width: f64, height: f64) -> String {
    support::run_file_stdout(&program_with(
        header,
        &format!(
            "{body}\nmut output = std.io.cursor(std.bytes.empty()?)\nnotes = p.write_svg(&mut output, width={width:.1}, height={height:.1})?\nprint(output.data.to_text()?)?"
        ),
    ))
}

fn render_with_notes_header(
    header: &str,
    body: &str,
    width: f64,
    height: f64,
) -> (String, Vec<String>) {
    let out = support::run_file_stdout(&program_with(
        header,
        &format!(
            "{body}\nmut output = std.io.cursor(std.bytes.empty()?)\nnotes = p.write_svg(&mut output, width={width:.1}, height={height:.1})?\nprint(output.data.to_text()?)?\nprint(\"__NOTES_BEGIN__\")?\nfor note in &notes:\n    print(note)?\nprint(\"__NOTES_END__\")?"
        ),
    ));
    let (svg, rest) = out
        .split_once("\n__NOTES_BEGIN__\n")
        .unwrap_or_else(|| panic!("missing notes sentinel in output:\n{out}"));
    let notes_block = rest
        .split("__NOTES_END__")
        .next()
        .unwrap_or_else(|| panic!("missing notes end sentinel in output:\n{out}"));
    let notes = notes_block
        .lines()
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect();
    (svg.to_string(), notes)
}

#[test]
fn m2_loess_default_smoothing_and_interpolation() {
    // 1. Default geom_smooth() uses Smooth.Loess (span=0.75, degree=2) and matches
    //    R stats::loess(y ~ x, span=0.75, degree=2, control=loess.control(surface="direct"))
    //    on y = sin(x) + 0.1 * cos(3 * x) over 25 equally spaced x in [0, 6].
    let dataset = r#"
mut xs = list[f64]()?
mut ys = list[f64]()?
for i in range(25):
    x = f64(i) * 0.25
    xs.append(x)?
    ys.append(std.math.sin(x).unwrap_or(0.0) + 0.1 * std.math.cos(3.0 * x).unwrap_or(0.0))?
data = gg.table([("x", Column.Num(xs)), ("y", Column.Num(ys))]?)?
"#;
    let body = format!(
        "{dataset}\np = gg.ggplot(data, gg.aes(\"x\", \"y\"), [\n    gg.geom_point(),\n    gg.geom_smooth(n=13),\n    gg.coord_cartesian(xlim=(0.0, 6.0), ylim=(-1.5, 1.5), expand=False),\n]?)?"
    );
    let (svg, notes) = render_with_notes_header("import std.math", &body, 8.0, 6.0);
    assert_valid_svg(&svg);
    assert!(
        notes.iter().any(|n| n.contains("'loess'")),
        "expected default smooth note mentioning 'loess', got: {notes:?}"
    );
    assert!(
        notes.iter().all(|n| !n.contains("interpolated")),
        "n=25 must use exact LOESS, not interpolated: {notes:?}"
    );

    let (left, top, pw, ph) = parse_clip_rect(&svg, "panel");
    let to_data = |(px, py): (f64, f64)| -> (f64, f64) {
        let x = (px - left) / pw * 6.0;
        let y = -1.5 + (top + ph - py) / ph * 3.0;
        (x, y)
    };
    let smooth = geom_section(&svg, "smooth");
    let poly_tag = smooth
        .split("<polygon ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    let line_tag = smooth
        .split("<polyline ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    let fit_pts: Vec<(f64, f64)> = parse_points_attr(line_tag)
        .into_iter()
        .map(to_data)
        .collect();
    let band_pts: Vec<(f64, f64)> = parse_points_attr(poly_tag)
        .into_iter()
        .map(to_data)
        .collect();
    assert_eq!(fit_pts.len(), 13);
    assert_eq!(band_pts.len(), 26);

    // Reference values from R stats::loess(y ~ x, span=0.75, degree=2, surface="direct").
    let r_ref: [(f64, f64, f64, f64); 13] = [
        (0.0, 0.028977, -0.086529, 0.144483),
        (0.5, 0.522801, 0.454945, 0.590657),
        (1.0, 0.833637, 0.775137, 0.892136),
        (1.5, 0.957524, 0.894495, 1.020553),
        (2.0, 0.902545, 0.836269, 0.968822),
        (2.5, 0.588743, 0.522466, 0.655020),
        (3.0, 0.120434, 0.054157, 0.186711),
        (3.5, -0.350126, -0.416403, -0.283849),
        (4.0, -0.720747, -0.787024, -0.654471),
        (4.5, -0.918517, -0.981546, -0.855488),
        (5.0, -0.911719, -0.970218, -0.853219),
        (5.5, -0.716179, -0.784035, -0.648323),
        (6.0, -0.325369, -0.440874, -0.209863),
    ];
    for (j, &(rx, rfit, rlo, rhi)) in r_ref.iter().enumerate() {
        let (fx, fy) = fit_pts[j];
        let (ux, uy) = band_pts[j];
        let (lx, ly) = band_pts[25 - j];
        assert!(
            (fx - rx).abs() < 0.015,
            "grid x[{j}]: got {fx}, expected {rx}"
        );
        assert!(
            (fy - rfit).abs() < 0.015,
            "LOESS fit y[{j}] at x={rx}: got {fy}, expected {rfit}"
        );
        assert!((ux - rx).abs() < 0.015 && (lx - rx).abs() < 0.015);
        assert!(
            (uy - rhi).abs() < 0.02,
            "LOESS upper SE[{j}] at x={rx}: got {uy}, expected {rhi}"
        );
        assert!(
            (ly - rlo).abs() < 0.02,
            "LOESS lower SE[{j}] at x={rx}: got {ly}, expected {rlo}"
        );
    }

    // 2. degree=1 and custom span=1.5 match R stats::loess reference peaks/troughs.
    for (args, exp_15, exp_45) in [
        ("n=13, degree=1", 0.619042_f64, -0.622532_f64),
        ("n=13, span=1.5", 0.633239_f64, -0.562137_f64),
    ] {
        let variant_body = format!(
            "{dataset}\np = gg.ggplot(data, gg.aes(\"x\", \"y\"), [\n    gg.geom_smooth({args}),\n    gg.coord_cartesian(xlim=(0.0, 6.0), ylim=(-1.5, 1.5), expand=False),\n]?)?"
        );
        let v_svg = render_size_with("import std.math", &variant_body, 8.0, 6.0);
        assert_valid_svg(&v_svg);
        let (vl, vt, vw, vh) = parse_clip_rect(&v_svg, "panel");
        let v_line = geom_section(&v_svg, "smooth")
            .split("<polyline ")
            .nth(1)
            .unwrap()
            .split("/>")
            .next()
            .unwrap();
        let v_pts: Vec<(f64, f64)> = parse_points_attr(v_line)
            .into_iter()
            .map(|(px, py)| ((px - vl) / vw * 6.0, -1.5 + (vt + vh - py) / vh * 3.0))
            .collect();
        assert_eq!(v_pts.len(), 13);
        assert!(
            (v_pts[3].1 - exp_15).abs() < 0.02,
            "LOESS ({args}) at x=1.5: got {}, expected {exp_15}",
            v_pts[3].1
        );
        assert!(
            (v_pts[9].1 - exp_45).abs() < 0.02,
            "LOESS ({args}) at x=4.5: got {}, expected {exp_45}",
            v_pts[9].1
        );
    }

    // 3. Large n=300 uses interpolated LOESS and emits the interpolated note.
    let big_body = r#"
mut xs = list[f64]()?
mut ys = list[f64]()?
for i in range(300):
    x = f64(i) * 6.0 / 299.0
    xs.append(x)?
    ys.append(std.math.sin(x).unwrap_or(0.0))?
data = gg.table([("x", Column.Num(xs)), ("y", Column.Num(ys))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_smooth(n=90),
    gg.coord_cartesian(xlim=(0.0, 6.0), ylim=(-1.5, 1.5), expand=False),
]?)?
"#;
    let (big_svg, big_notes) = render_with_notes_header("import std.math", big_body, 8.0, 6.0);
    assert_valid_svg(&big_svg);
    assert!(
        big_notes.iter().any(|n| n.contains("interpolated")),
        "expected n=300 LOESS note to mention 'interpolated', got: {big_notes:?}"
    );
    let (bl, bt, bw, bh) = parse_clip_rect(&big_svg, "panel");
    let big_smooth = geom_section(&big_svg, "smooth");
    assert_eq!(big_smooth.matches("<polygon ").count(), 1);
    let big_line = big_smooth
        .split("<polyline ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    let big_pts: Vec<(f64, f64)> = parse_points_attr(big_line)
        .into_iter()
        .map(|(px, py)| ((px - bl) / bw * 6.0, -1.5 + (bt + bh - py) / bh * 3.0))
        .collect();
    assert_eq!(big_pts.len(), 90);
    // Peak and trough match R stats::loess(sin(x) ~ x, span=0.75, degree=2): peak=0.9445, trough=-0.9176.
    let peak_y = big_pts
        .iter()
        .map(|p| p.1)
        .fold(f64::NEG_INFINITY, f64::max);
    let trough_y = big_pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    assert!(
        (peak_y - 0.9445).abs() < 0.015 && (trough_y + 0.9176).abs() < 0.015,
        "interpolated LOESS diverged from R stats::loess on sin(x): peak={peak_y}, trough={trough_y}"
    );
}

#[test]
fn m2_geoms_area_density_freqpoly_step_and_summary() {
    // 1. geom_area: Stack, Fill, Identity + coord_flip.
    let area_data = r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 1.0, 2.0, 3.0]?)),
    ("y", Column.Num([2.0, 4.0, 2.0, 1.0, 3.0, 5.0]?)),
    ("g", Column.Text(["A", "A", "A", "B", "B", "B"]?)),
]?)?
"#;
    // Stack: totals at x=1,2,3 are 3, 7, 7.
    let svg_area_stack = render_size(
        &format!(
            "{area_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\", fill=\"g\"), [\n    gg.geom_area(position=gg.position_stack()),\n    gg.coord_cartesian(xlim=(1.0, 3.0), ylim=(0.0, 8.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_area_stack);
    let (al, at, aw, ah) = parse_clip_rect(&svg_area_stack, "panel");
    let area_sec = geom_section(&svg_area_stack, "area");
    let area_polys: Vec<Vec<(f64, f64)>> = area_sec
        .split("<polygon ")
        .skip(1)
        .map(|s| {
            parse_points_attr(s.split("/>").next().unwrap())
                .into_iter()
                .map(|(px, py)| (1.0 + (px - al) / aw * 2.0, (at + ah - py) / ah * 8.0))
                .collect()
        })
        .collect();
    assert_eq!(area_polys.len(), 2);
    // Max stacked y at x=1,2,3 across the two polygons must equal 3, 7, 7.
    for (idx, expected_top) in [(0usize, 3.0_f64), (1, 7.0), (2, 7.0)] {
        let max_y = area_polys
            .iter()
            .map(|p| p[idx].1)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (max_y - expected_top).abs() < 0.06,
            "stacked area top[{idx}]={max_y} != {expected_top}"
        );
    }

    // Fill: upper boundary reaches 1.0 at all x.
    let svg_area_fill = render_size(
        &format!(
            "{area_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\", fill=\"g\"), [\n    gg.geom_area(position=gg.position_fill()),\n    gg.coord_cartesian(xlim=(1.0, 3.0), ylim=(0.0, 1.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_area_fill);
    let (fl, ft, fw, fh) = parse_clip_rect(&svg_area_fill, "panel");
    let fill_polys: Vec<Vec<(f64, f64)>> = geom_section(&svg_area_fill, "area")
        .split("<polygon ")
        .skip(1)
        .map(|s| {
            parse_points_attr(s.split("/>").next().unwrap())
                .into_iter()
                .map(|(px, py)| (1.0 + (px - fl) / fw * 2.0, (ft + fh - py) / fh))
                .collect()
        })
        .collect();
    assert_eq!(fill_polys.len(), 2);
    for idx in 0..3 {
        let max_y = fill_polys
            .iter()
            .map(|p| p[idx].1)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (max_y - 1.0).abs() < 0.02,
            "fill area top[{idx}]={max_y} != 1.0"
        );
    }

    // Identity: both polygons share y=0 baseline and peak at 4 and 5 respectively.
    let svg_area_id = render_size(
        &format!(
            "{area_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\", fill=\"g\"), [\n    gg.geom_area(position=gg.position_identity(), alpha=0.5),\n    gg.coord_cartesian(xlim=(1.0, 3.0), ylim=(0.0, 6.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_area_id);
    let (il, it, iw, ih) = parse_clip_rect(&svg_area_id, "panel");
    let id_polys: Vec<Vec<(f64, f64)>> = geom_section(&svg_area_id, "area")
        .split("<polygon ")
        .skip(1)
        .map(|s| {
            parse_points_attr(s.split("/>").next().unwrap())
                .into_iter()
                .map(|(px, py)| (1.0 + (px - il) / iw * 2.0, (it + ih - py) / ih * 6.0))
                .collect()
        })
        .collect();
    assert_eq!(id_polys.len(), 2);
    for poly in &id_polys {
        // Return path (last 3 points) must lie on baseline y=0.
        for pt in &poly[3..] {
            assert!(pt.1.abs() < 0.05, "identity area baseline not at 0: {pt:?}");
        }
    }

    // Area + coord_flip: horizontal values span 0..7 along SVG x-axis.
    let svg_area_flip = render_size(
        &format!(
            "{area_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\", fill=\"g\"), [\n    gg.geom_area(),\n    gg.coord_flip(xlim=(1.0, 3.0), ylim=(0.0, 8.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_area_flip);
    let (fpl, _fpt, fpw, _fph) = parse_clip_rect(&svg_area_flip, "panel");
    let max_flip_x = geom_section(&svg_area_flip, "area")
        .split("<polygon ")
        .skip(1)
        .flat_map(|s| parse_points_attr(s.split("/>").next().unwrap()))
        .map(|(px, _)| (px - fpl) / fpw * 8.0)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (max_flip_x - 7.0).abs() < 0.08,
        "flipped stacked area max value={max_flip_x} != 7.0"
    );

    // 2. geom_density: Silverman KDE integral ~= 1, scaled peak == 1, adjust, trim, stack.
    let dens_data = r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0]?))]?)?
"#;
    let svg_dens = render_size(
        &format!(
            "{dens_data}\np = gg.ggplot(data, gg.aes(\"x\", y=gg.after_stat(\"density\")), [\n    gg.geom_density(fill=\"steelblue\", alpha=0.3),\n    gg.coord_cartesian(xlim=(-2.0, 8.0), ylim=(0.0, 0.5), expand=False),\n]?)?"
        ),
        8.0,
        5.0,
    );
    assert_valid_svg(&svg_dens);
    let (dl, dt, dw, dh) = parse_clip_rect(&svg_dens, "panel");
    let dens_sec = geom_section(&svg_dens, "density");
    assert_eq!(dens_sec.matches("<polygon ").count(), 1);
    let dens_line = dens_sec
        .split("<polyline ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    let dens_pts: Vec<(f64, f64)> = parse_points_attr(dens_line)
        .into_iter()
        .map(|(px, py)| (-2.0 + (px - dl) / dw * 10.0, (dt + dh - py) / dh * 0.5))
        .collect();
    let trapz: f64 = dens_pts
        .windows(2)
        .map(|w| 0.5 * (w[0].1 + w[1].1) * (w[1].0 - w[0].0))
        .sum();
    assert!(
        (trapz - 1.0).abs() < 0.03,
        "KDE density should integrate to ~1.0, got {trapz}"
    );
    let (peak_x, default_peak_y) = dens_pts
        .iter()
        .copied()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    assert!(
        (peak_x - 3.0).abs() < 0.25,
        "KDE peak should be near x=3.0, got {peak_x}"
    );
    // Untrimmed extends past [1.0, 5.0].
    assert!(
        dens_pts.first().unwrap().0 < 0.9 && dens_pts.last().unwrap().0 > 5.1,
        "untrimmed density should extend beyond [1, 5]: {}..{}",
        dens_pts.first().unwrap().0,
        dens_pts.last().unwrap().0
    );

    // after_stat("scaled") normalizes peak to 1.0; trim=True restricts domain to [1, 5].
    let svg_dens_scaled = render_size(
        &format!(
            "{dens_data}\np = gg.ggplot(data, gg.aes(\"x\", y=gg.after_stat(\"scaled\")), [\n    gg.geom_density(trim=True),\n    gg.coord_cartesian(xlim=(0.0, 6.0), ylim=(0.0, 1.2), expand=False),\n]?)?"
        ),
        8.0,
        5.0,
    );
    assert_valid_svg(&svg_dens_scaled);
    let (sl, st, sw, sh) = parse_clip_rect(&svg_dens_scaled, "panel");
    let scaled_pts: Vec<(f64, f64)> = geom_section(&svg_dens_scaled, "density")
        .split("<polyline ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap()
        .pipe(parse_points_attr)
        .into_iter()
        .map(|(px, py)| ((px - sl) / sw * 6.0, (st + sh - py) / sh * 1.2))
        .collect();
    let scaled_peak = scaled_pts
        .iter()
        .map(|p| p.1)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (scaled_peak - 1.0).abs() < 0.02,
        "after_stat(scaled) peak={scaled_peak} != 1.0"
    );
    assert!(
        (scaled_pts.first().unwrap().0 - 1.0).abs() < 0.05
            && (scaled_pts.last().unwrap().0 - 5.0).abs() < 0.05,
        "trim=True should restrict x to [1, 5], got {}..{}",
        scaled_pts.first().unwrap().0,
        scaled_pts.last().unwrap().0
    );

    // adjust=0.4 produces a sharper/taller peak than adjust=2.0.
    let dens_peak_for_adjust = |adj: f64| -> f64 {
        let s = render_size(
            &format!(
                "{dens_data}\np = gg.ggplot(data, gg.aes(\"x\"), [\n    gg.geom_density(adjust={adj:.1}),\n    gg.coord_cartesian(xlim=(-2.0, 8.0), ylim=(0.0, 1.0), expand=False),\n]?)?"
            ),
            6.0,
            4.0,
        );
        let (_, t, _, h) = parse_clip_rect(&s, "panel");
        let line = geom_section(&s, "density")
            .split("<polyline ")
            .nth(1)
            .unwrap()
            .split("/>")
            .next()
            .unwrap();
        parse_points_attr(line)
            .into_iter()
            .map(|(_, py)| (t + h - py) / h)
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let narrow_peak = dens_peak_for_adjust(0.4);
    let wide_peak = dens_peak_for_adjust(2.0);
    assert!(
        narrow_peak > default_peak_y && default_peak_y > wide_peak,
        "expected adjust=0.4 peak ({narrow_peak}) > default ({default_peak_y}) > adjust=2.0 ({wide_peak})"
    );

    // Stacked density with 2 overlapping groups.
    let svg_dens_stack = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0, 1.5, 2.5, 3.5, 4.5, 5.5]?)),
    ("g", Column.Text(["A", "A", "A", "A", "A", "B", "B", "B", "B", "B"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", fill="g"), [
    gg.geom_density(position=gg.position_stack()),
    gg.coord_cartesian(xlim=(-2.0, 8.0), ylim=(0.0, 1.0), expand=False),
]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_dens_stack);
    let (_, dst, _, dsh) = parse_clip_rect(&svg_dens_stack, "panel");
    let ds_sec = geom_section(&svg_dens_stack, "density");
    assert_eq!(ds_sec.matches("<polygon ").count(), 2);
    let stacked_max_y = ds_sec
        .split("<polygon ")
        .skip(1)
        .flat_map(|s| parse_points_attr(s.split("/>").next().unwrap()))
        .map(|(_, py)| (dst + dsh - py) / dsh)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        stacked_max_y > 0.35,
        "stacked overlapping densities should exceed single-group peak (~0.23), got {stacked_max_y}"
    );

    // 3. geom_freqpoly: bins, binwidth, after_stat("density").
    let fp_data = r#"
data = gg.table([("x", Column.Num([0.5, 0.8, 1.2, 2.5, 2.6, 2.9, 3.5, 5.5]?))]?)?
"#;
    let svg_fp_bw = render_size(
        &format!(
            "{fp_data}\np = gg.ggplot(data, gg.aes(\"x\"), [\n    gg.geom_freqpoly(binwidth=2.0, boundary=0.0),\n    gg.coord_cartesian(xlim=(0.0, 6.0), ylim=(0.0, 5.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_fp_bw);
    let (fbl, fbt, fbw, fbh) = parse_clip_rect(&svg_fp_bw, "panel");
    let fp_pts: Vec<(f64, f64)> = geom_section(&svg_fp_bw, "freqpoly")
        .split("<polyline ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap()
        .pipe(parse_points_attr)
        .into_iter()
        .map(|(px, py)| ((px - fbl) / fbw * 6.0, (fbt + fbh - py) / fbh * 5.0))
        .collect();
    // Bins [0,2)=3, [2,4)=4, [4,6]=1 at midpoints 1, 3, 5.
    assert_eq!(fp_pts.len(), 3, "unexpected freqpoly points: {fp_pts:?}");
    for (pt, (ex, ey)) in fp_pts.iter().zip([(1.0, 3.0), (3.0, 4.0), (5.0, 1.0)]) {
        assert!(
            (pt.0 - ex).abs() < 0.05 && (pt.1 - ey).abs() < 0.05,
            "freqpoly bin mismatch: got {pt:?}, expected ({ex}, {ey})"
        );
    }

    // bins=4 and after_stat("density"): sum(y * bw) == 1.0.
    let svg_fp_dens = render_size(
        &format!(
            "{fp_data}\np = gg.ggplot(data, gg.aes(\"x\", y=gg.after_stat(\"density\")), [\n    gg.geom_freqpoly(bins=4),\n    gg.coord_cartesian(xlim=(-1.0, 7.0), ylim=(0.0, 1.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_fp_dens);
    let (fdl, fdt, fdw, fdh) = parse_clip_rect(&svg_fp_dens, "panel");
    let fpd_pts: Vec<(f64, f64)> = geom_section(&svg_fp_dens, "freqpoly")
        .split("<polyline ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap()
        .pipe(parse_points_attr)
        .into_iter()
        .map(|(px, py)| (-1.0 + (px - fdl) / fdw * 8.0, (fdt + fdh - py) / fdh))
        .collect();
    assert!(fpd_pts.len() >= 3 && fpd_pts.len() <= 5);
    let bw_est = fpd_pts[1].0 - fpd_pts[0].0;
    let total_area: f64 = fpd_pts.iter().map(|p| p.1 * bw_est).sum();
    assert!(
        (total_area - 1.0).abs() < 0.05,
        "freqpoly after_stat(density) area={total_area} != 1.0"
    );

    // 4. geom_step: Hv, Vh, Mid, missing-value breaks, and coord_flip.
    let extract_step_segs = |svg: &str| -> Vec<(f64, f64, f64, f64)> {
        let (l, t, w, h) = parse_clip_rect(svg, "panel");
        geom_section(svg, "step")
            .split("<line ")
            .skip(1)
            .map(|tag| {
                let x1 = parse_attr(tag, "x1");
                let y1 = parse_attr(tag, "y1");
                let x2 = parse_attr(tag, "x2");
                let y2 = parse_attr(tag, "y2");
                (
                    (x1 - l) / w * 4.0,
                    (t + h - y1) / h * 4.0,
                    (x2 - l) / w * 4.0,
                    (t + h - y2) / h * 4.0,
                )
            })
            .collect()
    };
    let step_data = r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0]?)),
    ("y", Column.Num([1.0, 3.0, 2.0]?)),
]?)?
"#;
    let svg_hv = render_size(
        &format!(
            "{step_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\"), [\n    gg.geom_step(direction=gg.StepDirection.Hv),\n    gg.coord_cartesian(xlim=(0.0, 4.0), ylim=(0.0, 4.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    let hv_segs = extract_step_segs(&svg_hv);
    assert_eq!(hv_segs.len(), 4);
    for (seg, exp) in hv_segs.iter().zip([
        (1.0, 1.0, 2.0, 1.0),
        (2.0, 1.0, 2.0, 3.0),
        (2.0, 3.0, 3.0, 3.0),
        (3.0, 3.0, 3.0, 2.0),
    ]) {
        assert!(
            (seg.0 - exp.0).abs() < 0.03
                && (seg.1 - exp.1).abs() < 0.03
                && (seg.2 - exp.2).abs() < 0.03
                && (seg.3 - exp.3).abs() < 0.03,
            "Hv segment {seg:?} != {exp:?}"
        );
    }

    let svg_vh = render_size(
        &format!(
            "{step_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\"), [\n    gg.geom_step(direction=gg.StepDirection.Vh),\n    gg.coord_cartesian(xlim=(0.0, 4.0), ylim=(0.0, 4.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    let vh_segs = extract_step_segs(&svg_vh);
    assert_eq!(vh_segs.len(), 4);
    for (seg, exp) in vh_segs.iter().zip([
        (1.0, 1.0, 1.0, 3.0),
        (1.0, 3.0, 2.0, 3.0),
        (2.0, 3.0, 2.0, 2.0),
        (2.0, 2.0, 3.0, 2.0),
    ]) {
        assert!(
            (seg.0 - exp.0).abs() < 0.03
                && (seg.1 - exp.1).abs() < 0.03
                && (seg.2 - exp.2).abs() < 0.03
                && (seg.3 - exp.3).abs() < 0.03,
            "Vh segment {seg:?} != {exp:?}"
        );
    }

    let svg_mid = render_size(
        &format!(
            "{step_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\"), [\n    gg.geom_step(direction=gg.StepDirection.Mid),\n    gg.coord_cartesian(xlim=(0.0, 4.0), ylim=(0.0, 4.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    let mid_segs = extract_step_segs(&svg_mid);
    assert_eq!(mid_segs.len(), 6);
    for (seg, exp) in mid_segs.iter().zip([
        (1.0, 1.0, 1.5, 1.0),
        (1.5, 1.0, 1.5, 3.0),
        (1.5, 3.0, 2.0, 3.0),
        (2.0, 3.0, 2.5, 3.0),
        (2.5, 3.0, 2.5, 2.0),
        (2.5, 2.0, 3.0, 2.0),
    ]) {
        assert!(
            (seg.0 - exp.0).abs() < 0.03
                && (seg.1 - exp.1).abs() < 0.03
                && (seg.2 - exp.2).abs() < 0.03
                && (seg.3 - exp.3).abs() < 0.03,
            "Mid segment {seg:?} != {exp:?}"
        );
    }

    // Missing value breaks step into two runs: [1,2] and [4,5] -> 2 steps = 4 lines (not 8).
    let svg_step_na = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0]?)),
    ("y", Column.MaybeNum([Some(1.0), Some(2.0), Nothing, Some(3.0), Some(1.0)]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.geom_step(na_rm=True)]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_step_na);
    assert_eq!(
        geom_section(&svg_step_na, "step").matches("<line ").count(),
        4
    );

    // Step + coord_flip: Hv maps (1,1)->(1,2)->(3,2) in flipped (x=data_y, y=data_x).
    let svg_step_flip = render_size(
        &format!(
            "{step_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\"), [\n    gg.geom_step(direction=gg.StepDirection.Hv),\n    gg.coord_flip(xlim=(0.0, 4.0), ylim=(0.0, 4.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_step_flip);
    let flip_segs = extract_step_segs(&svg_step_flip);
    assert_eq!(flip_segs.len(), 4);
    assert!(
        (flip_segs[0].0 - 1.0).abs() < 0.03
            && (flip_segs[0].1 - 1.0).abs() < 0.03
            && (flip_segs[0].2 - 1.0).abs() < 0.03
            && (flip_segs[0].3 - 2.0).abs() < 0.03,
        "flipped Hv first segment wrong: {:?}",
        flip_segs[0]
    );

    // 5. stat_summary: all 6 SummaryFun variants & all 6 SummaryGeom variants.
    // Group A: [2, 4, 6, 8] -> mean=5, median=5, sd=sqrt(20/3)=2.581989, se=1.290994, min=2, max=8.
    // Group B: [10, 10, 14, 26] -> mean=15, median=12, min=10, max=26.
    let sum_data = r#"
data = gg.table([
    ("g", Column.Text(["A", "A", "A", "A", "B", "B", "B", "B"]?)),
    ("y", Column.Num([2.0, 4.0, 6.0, 8.0, 10.0, 10.0, 14.0, 26.0]?)),
]?)?
"#;
    let sd_a = (20.0_f64 / 3.0).sqrt();
    let se_a = sd_a / 2.0;
    for (fun_name, exp_y_a, exp_lo_a, exp_hi_a) in [
        ("Mean", 5.0, 5.0, 5.0),
        ("Median", 5.0, 5.0, 5.0),
        ("MeanSe", 5.0, 5.0 - se_a, 5.0 + se_a),
        ("MeanSdl", 5.0, 5.0 - 2.0 * sd_a, 5.0 + 2.0 * sd_a),
        ("MedianHilow", 5.0, 2.0, 8.0),
        ("MinMax", 5.0, 2.0, 8.0),
    ] {
        let mult_arg = if fun_name == "MeanSdl" {
            ", mult=2.0"
        } else {
            ""
        };
        let svg_s = render_size(
            &format!(
                "{sum_data}\np = gg.ggplot(data, gg.aes(\"g\", \"y\"), [\n    gg.stat_summary(fun=gg.SummaryFun.{fun_name}{mult_arg}, geom=gg.SummaryGeom.Pointrange),\n    gg.coord_cartesian(ylim=(-5.0, 35.0), expand=False),\n]?)?"
            ),
            6.0,
            4.0,
        );
        assert_valid_svg(&svg_s);
        let (_, st, _, sh) = parse_clip_rect(&svg_s, "panel");
        let to_y = |py: f64| -5.0 + (st + sh - py) / sh * 40.0;
        let sec = geom_section(&svg_s, "summary");
        let circles: Vec<f64> = sec
            .split("<circle ")
            .skip(1)
            .map(|t| to_y(parse_attr(t, "cy")))
            .collect();
        let lines: Vec<(f64, f64)> = sec
            .split("<line ")
            .skip(1)
            .map(|t| {
                let a = to_y(parse_attr(t, "y1"));
                let b = to_y(parse_attr(t, "y2"));
                (a.min(b), a.max(b))
            })
            .collect();
        assert_eq!(circles.len(), 2, "SummaryFun.{fun_name} circle count");
        assert_eq!(lines.len(), 2, "SummaryFun.{fun_name} line count");
        assert!(
            (circles[0] - exp_y_a).abs() < 0.25,
            "SummaryFun.{fun_name} A center={} != {exp_y_a}",
            circles[0]
        );
        if fun_name == "MedianHilow" {
            // MedianHilow uses 2.5%..97.5% quantiles inside [2, 8].
            assert!(
                lines[0].0 >= 1.9 && lines[0].0 <= 2.6 && lines[0].1 >= 7.4 && lines[0].1 <= 8.1,
                "SummaryFun.MedianHilow A interval={:?} out of expected quantile range",
                lines[0]
            );
        } else {
            assert!(
                (lines[0].0 - exp_lo_a).abs() < 0.25 && (lines[0].1 - exp_hi_a).abs() < 0.25,
                "SummaryFun.{fun_name} A interval={:?} != ({exp_lo_a}, {exp_hi_a})",
                lines[0]
            );
        }
    }

    // Verify all 6 SummaryGeom render targets emit expected SVG primitives.
    for (geom_name, exp_circles, exp_lines, exp_rects) in [
        ("Pointrange", 2usize, 2usize, 0usize),
        ("Point", 2, 0, 0),
        ("Line", 0, 1, 0),
        ("Col", 0, 0, 2),
        ("Errorbar", 0, 6, 0),
        ("Linerange", 0, 2, 0),
    ] {
        let extra = if geom_name == "Line" {
            ", mapping=gg.aes(\"g\", \"y\", group=\"grp\")"
        } else {
            ""
        };
        let svg_g = render_size(
            &format!(
                "data = gg.table([\n    (\"g\", Column.Text([\"A\", \"A\", \"B\", \"B\"]?)),\n    (\"y\", Column.Num([2.0, 6.0, 10.0, 14.0]?)),\n    (\"grp\", Column.Text([\"all\", \"all\", \"all\", \"all\"]?)),\n]?)?\np = gg.ggplot(data, gg.aes(\"g\", \"y\"), [\n    gg.stat_summary(fun=gg.SummaryFun.MeanSe, geom=gg.SummaryGeom.{geom_name}, fill=\"steelblue\"{extra}),\n]?)?"
            ),
            6.0,
            4.0,
        );
        assert_valid_svg(&svg_g);
        let sec = geom_section(&svg_g, "summary");
        assert_eq!(
            sec.matches("<circle ").count(),
            exp_circles,
            "SummaryGeom.{geom_name} circles: {sec}"
        );
        assert_eq!(
            sec.matches("<line ").count(),
            exp_lines,
            "SummaryGeom.{geom_name} lines: {sec}"
        );
        assert_eq!(
            sec.matches("<rect ").count(),
            exp_rects,
            "SummaryGeom.{geom_name} rects: {sec}"
        );
    }
}

trait PipeExt: Sized {
    fn pipe<B, F: FnOnce(Self) -> B>(self, f: F) -> B {
        f(self)
    }
}
impl<T> PipeExt for T {}

#[test]
fn m2_geoms_boxplot_violin_pointrange_tile_raster_rect_label_jitter() {
    // 1. geom_boxplot: exact Q1/median/Q3/whiskers + outlier + dodge2 + coord_flip.
    // Sorted n=9: [10, 12, 14, 15, 16, 18, 20, 22, 40]
    // R type-7 quantiles: Q1=14, median=16, Q3=20, IQR=6, upper fence=29 -> whiskers 10..22, outlier 40.
    let svg_box = render_size(
        r#"
data = gg.table([
    ("g", Column.Text(["A", "A", "A", "A", "A", "A", "A", "A", "A"]?)),
    ("y", Column.Num([10.0, 12.0, 14.0, 15.0, 16.0, 18.0, 20.0, 22.0, 40.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("g", "y"), [
    gg.geom_boxplot(fill="lightblue", outlier_colour="red"),
    gg.coord_cartesian(ylim=(0.0, 50.0), expand=False),
]?)?
"#,
        6.0,
        5.0,
    );
    assert_valid_svg(&svg_box);
    let (_, bt, _, bh) = parse_clip_rect(&svg_box, "panel");
    let to_y = |py: f64| (bt + bh - py) / bh * 50.0;
    let box_sec = geom_section(&svg_box, "boxplot");
    let rect_tag = box_sec
        .split("<rect ")
        .nth(1)
        .unwrap()
        .split("/>")
        .next()
        .unwrap();
    let ry = parse_attr(rect_tag, "y");
    let rh = parse_attr(rect_tag, "height");
    let q3_got = to_y(ry);
    let q1_got = to_y(ry + rh);
    assert!(
        (q1_got - 14.0).abs() < 0.25 && (q3_got - 20.0).abs() < 0.25,
        "boxplot Q1={q1_got}, Q3={q3_got} != (14, 20)"
    );
    let box_lines: Vec<(f64, f64, f64, f64)> = box_sec
        .split("<line ")
        .skip(1)
        .map(|t| {
            (
                parse_attr(t, "x1"),
                to_y(parse_attr(t, "y1")),
                parse_attr(t, "x2"),
                to_y(parse_attr(t, "y2")),
            )
        })
        .collect();
    assert_eq!(box_lines.len(), 3, "expected 2 whiskers + 1 median line");
    // Lower whisker 10..14, upper whisker 20..22, horizontal median at 16.
    assert!((box_lines[0].1 - 10.0).abs() < 0.25 && (box_lines[0].3 - 14.0).abs() < 0.25);
    assert!((box_lines[1].1 - 20.0).abs() < 0.25 && (box_lines[1].3 - 22.0).abs() < 0.25);
    assert!(
        (box_lines[2].1 - 16.0).abs() < 0.25 && (box_lines[2].3 - 16.0).abs() < 0.25,
        "median line y={:?} != 16.0",
        box_lines[2]
    );
    assert_eq!(box_sec.matches("<circle ").count(), 1);
    let out_cy = to_y(parse_attr(box_sec.split("<circle ").nth(1).unwrap(), "cy"));
    assert!((out_cy - 40.0).abs() < 0.25, "outlier y={out_cy} != 40.0");

    // Boxplot with position_dodge2(padding=0.2, preserve=Preserve.Single) + coord_flip.
    let svg_box_d2 = render_size(
        r#"
data = gg.table([
    ("cat", Column.Text(["A", "A", "A", "A", "A", "A", "B", "B", "B"]?)),
    ("sub", Column.Text(["S1", "S1", "S1", "S2", "S2", "S2", "S1", "S1", "S1"]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 2.0, 4.0, 6.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("cat", "y", fill="sub"), [
    gg.geom_boxplot(position=gg.position_dodge2(padding=0.2, preserve=gg.Preserve.Single)),
]?)?
"#,
        7.0,
        4.0,
    );
    assert_valid_svg(&svg_box_d2);
    let d2_rects: Vec<(f64, f64)> = geom_section(&svg_box_d2, "boxplot")
        .split("<rect ")
        .skip(1)
        .map(|t| (parse_attr(t, "x"), parse_attr(t, "width")))
        .collect();
    assert_eq!(d2_rects.len(), 3);
    // Preserve.Single gives all 3 boxes identical width; padding=0.2 leaves a clear gap between A's two boxes.
    assert!(
        (d2_rects[0].1 - d2_rects[1].1).abs() < 0.5 && (d2_rects[0].1 - d2_rects[2].1).abs() < 0.5,
        "Preserve.Single widths differ: {d2_rects:?}"
    );
    let mut a_boxes = vec![d2_rects[0], d2_rects[1]];
    a_boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(
        a_boxes[1].0 > a_boxes[0].0 + a_boxes[0].1 + 1.0,
        "padding=0.2 should create gap between dodged boxes: {a_boxes:?}"
    );

    let svg_box_flip = render_size(
        r#"
data = gg.table([
    ("g", Column.Text(["A", "A", "A", "A", "A"]?)),
    ("y", Column.Num([10.0, 14.0, 16.0, 20.0, 22.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("g", "y"), [
    gg.geom_boxplot(),
    gg.coord_flip(ylim=(0.0, 30.0), expand=False),
]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_box_flip);
    let (fl, _, fw, _) = parse_clip_rect(&svg_box_flip, "panel");
    let fb_sec = geom_section(&svg_box_flip, "boxplot");
    let fb_med = fb_sec.split("<line ").nth(3).unwrap();
    let med_x1 = parse_attr(fb_med, "x1");
    let med_x2 = parse_attr(fb_med, "x2");
    assert!(
        (med_x1 - med_x2).abs() < 0.05 && ((med_x1 - fl) / fw * 30.0 - 16.0).abs() < 0.25,
        "flipped boxplot median line not vertical at x=16: x1={med_x1}, x2={med_x2}"
    );

    // 2. geom_violin: Area, Count, Width + symmetry + coord_flip.
    let violin_stats = |scale_variant: &str, flip: bool| -> Vec<(f64, f64)> {
        let coord = if flip { ", gg.coord_flip()" } else { "" };
        let s = render_size(
            &format!(
                r#"
mut gs = list[str]()?
mut ys = list[f64]()?
for i in range(10):
    gs.append("Small")?
    ys.append(f64(i) * 0.5)?
for i in range(30):
    gs.append("Large")?
    ys.append(f64(i) * 0.4)?
data = gg.table([("g", Column.Text(gs)), ("y", Column.Num(ys))]?)?
p = gg.ggplot(data, gg.aes("g", "y", fill="g"), [
    gg.geom_violin(scale=gg.ViolinScale.{scale_variant}){coord},
]?)?
"#
            ),
            7.0,
            5.0,
        );
        assert_valid_svg(&s);
        let vsec = geom_section(&s, "violin");
        let polys: Vec<Vec<(f64, f64)>> = vsec
            .split("<polygon ")
            .skip(1)
            .map(|t| parse_points_attr(t.split("/>").next().unwrap()))
            .collect();
        assert_eq!(
            polys.len(),
            2,
            "expected 2 violin polygons for {scale_variant}"
        );
        // Verify symmetry of each closed violin polygon around its axis.
        polys
            .iter()
            .map(|pts| {
                assert!(pts.len() >= 10 && pts.len() % 2 == 0);
                let half = pts.len() / 2;
                let mut max_hw = 0.0_f64;
                let center = if flip {
                    0.5 * (pts[0].1 + pts[pts.len() - 1].1)
                } else {
                    0.5 * (pts[0].0 + pts[pts.len() - 1].0)
                };
                for k in 0..half {
                    let p_r = pts[k];
                    let p_l = pts[pts.len() - 1 - k];
                    if flip {
                        assert!((p_r.0 - p_l.0).abs() < 0.05, "flipped violin asymmetric x");
                        let mid = 0.5 * (p_r.1 + p_l.1);
                        assert!((mid - center).abs() < 0.15, "flipped violin off-center");
                        max_hw = max_hw.max((p_r.1 - p_l.1).abs() * 0.5);
                    } else {
                        assert!((p_r.1 - p_l.1).abs() < 0.05, "violin asymmetric y");
                        let mid = 0.5 * (p_r.0 + p_l.0);
                        assert!((mid - center).abs() < 0.15, "violin off-center");
                        max_hw = max_hw.max((p_r.0 - p_l.0).abs() * 0.5);
                    }
                }
                // Shoelace polygon area.
                let mut area2 = 0.0_f64;
                for i in 0..pts.len() {
                    let j = (i + 1) % pts.len();
                    area2 += pts[i].0 * pts[j].1 - pts[j].0 * pts[i].1;
                }
                (max_hw, area2.abs() * 0.5)
            })
            .collect()
    };
    let v_width = violin_stats("Width", false);
    assert!(
        (v_width[0].0 - v_width[1].0).abs() < 0.5,
        "ViolinScale.Width must equalize max half-widths: {v_width:?}"
    );
    let v_area = violin_stats("Area", false);
    let area_ratio = v_area[0].1 / v_area[1].1;
    assert!(
        (area_ratio - 1.0).abs() < 0.12,
        "ViolinScale.Area must equalize polygon areas: {v_area:?} (ratio={area_ratio})"
    );
    let v_count = violin_stats("Count", false);
    // Alphabetical level order: [0]="Large" (30 obs), [1]="Small" (10 obs) -> ~3x area ratio.
    let count_ratio = v_count[0].1 / v_count[1].1;
    assert!(
        count_ratio > 2.2,
        "ViolinScale.Count must scale area with n (30 vs 10): {v_count:?} (ratio={count_ratio})"
    );
    let _ = violin_stats("Area", true);

    // 3. geom_pointrange: ymin/ymax/y + fatten scaling + coord_flip.
    let pr_svg = |fatten: f64, flip: bool| -> String {
        let coord = if flip {
            "gg.coord_flip(xlim=(0.0, 4.0), ylim=(0.0, 10.0), expand=False)"
        } else {
            "gg.coord_cartesian(xlim=(0.0, 4.0), ylim=(0.0, 10.0), expand=False)"
        };
        render_size(
            &format!(
                r#"
data = gg.table([
    ("x", Column.Num([1.0, 3.0]?)),
    ("y", Column.Num([4.0, 7.0]?)),
    ("lo", Column.Num([2.0, 5.0]?)),
    ("hi", Column.Num([6.0, 9.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", ymin="lo", ymax="hi"), [
    gg.geom_pointrange(fatten={fatten:.1}),
    {coord},
]?)?
"#
            ),
            6.0,
            4.0,
        )
    };
    let svg_pr4 = pr_svg(4.0, false);
    let svg_pr8 = pr_svg(8.0, false);
    assert_valid_svg(&svg_pr4);
    let r4 = parse_attr(
        geom_section(&svg_pr4, "pointrange")
            .split("<circle ")
            .nth(1)
            .unwrap(),
        "r",
    );
    let r8 = parse_attr(
        geom_section(&svg_pr8, "pointrange")
            .split("<circle ")
            .nth(1)
            .unwrap(),
        "r",
    );
    assert!(
        (r8 - 2.0 * r4).abs() < 0.05,
        "fatten=8.0 should double circle radius over fatten=4.0: r4={r4}, r8={r8}"
    );
    let svg_pr_flip = pr_svg(4.0, true);
    assert_valid_svg(&svg_pr_flip);
    let prf_line = geom_section(&svg_pr_flip, "pointrange")
        .split("<line ")
        .nth(1)
        .unwrap();
    assert!(
        (parse_attr(prf_line, "y1") - parse_attr(prf_line, "y2")).abs() < 0.05,
        "flipped pointrange line must be horizontal"
    );

    // 4. geom_tile & geom_raster: auto-inferred cell size, explicit width/height, hjust/vjust.
    let grid_data = r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 1.0, 2.0]?)),
    ("y", Column.Num([10.0, 10.0, 20.0, 20.0]?)),
    ("z", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
]?)?
"#;
    let svg_tile_auto = render_size(
        &format!(
            "{grid_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\", fill=\"z\"), [\n    gg.geom_tile(),\n    gg.coord_cartesian(xlim=(0.0, 3.0), ylim=(0.0, 30.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_tile_auto);
    let (_, _, tw_p, th_p) = parse_clip_rect(&svg_tile_auto, "panel");
    let tile_rects: Vec<(f64, f64)> = geom_section(&svg_tile_auto, "tile")
        .split("<rect ")
        .skip(1)
        .map(|t| {
            (
                parse_attr(t, "width") / tw_p * 3.0,
                parse_attr(t, "height") / th_p * 30.0,
            )
        })
        .collect();
    assert_eq!(tile_rects.len(), 4);
    for (dw, dh) in &tile_rects {
        assert!(
            (dw - 1.0).abs() < 0.03 && (dh - 10.0).abs() < 0.3,
            "auto tile size=({dw}, {dh}) != (1.0, 10.0)"
        );
    }

    let svg_tile_exp = render_size(
        &format!(
            "{grid_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\", fill=\"z\"), [\n    gg.geom_tile(width=0.5, height=4.0),\n    gg.coord_cartesian(xlim=(0.0, 3.0), ylim=(0.0, 30.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    let (_, _, tw2, th2) = parse_clip_rect(&svg_tile_exp, "panel");
    let first_exp = geom_section(&svg_tile_exp, "tile")
        .split("<rect ")
        .nth(1)
        .unwrap();
    let exp_w = parse_attr(first_exp, "width") / tw2 * 3.0;
    let exp_h = parse_attr(first_exp, "height") / th2 * 30.0;
    assert!(
        (exp_w - 0.5).abs() < 0.03 && (exp_h - 4.0).abs() < 0.25,
        "explicit tile size=({exp_w}, {exp_h}) != (0.5, 4.0)"
    );

    // geom_raster: no stroke, hjust/vjust shifts cells by (0.5 - hjust) * w, (0.5 - vjust) * h.
    let svg_rast_c = render_size(
        &format!(
            "{grid_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\", fill=\"z\"), [\n    gg.geom_raster(),\n    gg.coord_cartesian(xlim=(0.0, 4.0), ylim=(0.0, 40.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    let svg_rast_o = render_size(
        &format!(
            "{grid_data}\np = gg.ggplot(data, gg.aes(\"x\", \"y\", fill=\"z\"), [\n    gg.geom_raster(hjust=0.0, vjust=0.0),\n    gg.coord_cartesian(xlim=(0.0, 4.0), ylim=(0.0, 40.0), expand=False),\n]?)?"
        ),
        6.0,
        4.0,
    );
    let rc_sec = geom_section(&svg_rast_c, "raster");
    assert!(rc_sec.contains("stroke=\"none\""));
    let (rcl, rct, rcw, rch) = parse_clip_rect(&svg_rast_c, "panel");
    let (rol, rot, row_w, roh) = parse_clip_rect(&svg_rast_o, "panel");
    let r1 = rc_sec.split("<rect ").nth(1).unwrap();
    let r2 = geom_section(&svg_rast_o, "raster")
        .split("<rect ")
        .nth(1)
        .unwrap();
    let x_c = (parse_attr(r1, "x") - rcl) / rcw * 4.0;
    let x_o = (parse_attr(r2, "x") - rol) / row_w * 4.0;
    let y_c = (rct + rch - (parse_attr(r1, "y") + parse_attr(r1, "height"))) / rch * 40.0;
    let y_o = (rot + roh - (parse_attr(r2, "y") + parse_attr(r2, "height"))) / roh * 40.0;
    assert!(
        ((x_o - x_c) - 0.5).abs() < 0.05 && ((y_o - y_c) - 5.0).abs() < 0.4,
        "raster hjust=0,vjust=0 shift wrong: dx={}, dy={}",
        x_o - x_c,
        y_o - y_c
    );

    // 5. geom_rect: exact xmin/xmax/ymin/ymax corners.
    let svg_rect = render_size(
        r#"
data = gg.table([
    ("x1", Column.Num([1.0, 4.0]?)),
    ("x2", Column.Num([3.0, 7.0]?)),
    ("y1", Column.Num([2.0, 5.0]?)),
    ("y2", Column.Num([6.0, 9.0]?)),
]?)?
p = gg.ggplot(data, gg.aes(xmin="x1", xmax="x2", ymin="y1", ymax="y2"), [
    gg.geom_rect(fill="coral", colour="black"),
    gg.coord_cartesian(xlim=(0.0, 10.0), ylim=(0.0, 10.0), expand=False),
]?)?
"#,
        6.0,
        4.0,
    );
    assert_valid_svg(&svg_rect);
    let (rl, rt, rw, rh) = parse_clip_rect(&svg_rect, "panel");
    let r_tags: Vec<(f64, f64, f64, f64)> = geom_section(&svg_rect, "rect")
        .split("<rect ")
        .skip(1)
        .map(|t| {
            let rx = parse_attr(t, "x");
            let ry = parse_attr(t, "y");
            let w = parse_attr(t, "width");
            let h = parse_attr(t, "height");
            (
                (rx - rl) / rw * 10.0,
                (rx + w - rl) / rw * 10.0,
                (rt + rh - (ry + h)) / rh * 10.0,
                (rt + rh - ry) / rh * 10.0,
            )
        })
        .collect();
    assert_eq!(r_tags.len(), 2);
    for (got, exp) in r_tags
        .iter()
        .zip([(1.0, 3.0, 2.0, 6.0), (4.0, 7.0, 5.0, 9.0)])
    {
        assert!(
            (got.0 - exp.0).abs() < 0.05
                && (got.1 - exp.1).abs() < 0.05
                && (got.2 - exp.2).abs() < 0.05
                && (got.3 - exp.3).abs() < 0.05,
            "geom_rect corners {got:?} != {exp:?}"
        );
    }

    // 6. geom_label: rounded <rect rx=... ry=...> + <text> + label_padding / label_r.
    let label_svg = |pad: f64, r: f64| -> String {
        render_size(
            &format!(
                r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0]?)),
    ("y", Column.Num([2.0, 4.0]?)),
    ("lbl", Column.Text(["Alpha", "Beta"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", label="lbl"), [
    gg.geom_label(fill="ivory", colour="navy", label_padding={pad:.2}, label_r={r:.2}),
]?)?
"#
            ),
            6.0,
            4.0,
        )
    };
    let svg_lbl1 = label_svg(0.25, 0.15);
    let svg_lbl2 = label_svg(0.60, 0.45);
    assert_valid_svg(&svg_lbl1);
    assert_valid_svg(&svg_lbl2);
    let lsec1 = geom_section(&svg_lbl1, "label");
    let lsec2 = geom_section(&svg_lbl2, "label");
    assert_eq!(lsec1.matches("<rect ").count(), 2);
    assert!(lsec1.contains(">Alpha</text>") && lsec1.contains(">Beta</text>"));
    let lr1 = lsec1.split("<rect ").nth(1).unwrap();
    let lr2 = lsec2.split("<rect ").nth(1).unwrap();
    assert!(
        parse_attr(lr1, "rx") > 0.0 && (parse_attr(lr1, "rx") - parse_attr(lr1, "ry")).abs() < 0.01
    );
    assert!(
        parse_attr(lr2, "rx") > parse_attr(lr1, "rx") * 2.5,
        "larger label_r should increase rx: {} vs {}",
        parse_attr(lr1, "rx"),
        parse_attr(lr2, "rx")
    );
    assert!(
        parse_attr(lr2, "width") > parse_attr(lr1, "width") + 4.0
            && parse_attr(lr2, "height") > parse_attr(lr1, "height") + 4.0,
        "larger label_padding should enlarge label box"
    );

    // 7. geom_jitter & position_jitter: deterministic seed, distinct seeds, bounded perturbation.
    let jitter_body = |layer_expr: &str| -> String {
        format!(
            r#"
data = gg.table([
    ("x", Column.Num([2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0]?)),
    ("y", Column.Num([5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 5.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    {layer_expr},
    gg.coord_cartesian(xlim=(1.0, 3.0), ylim=(4.0, 6.0), expand=False),
]?)?
"#
        )
    };
    let j_a1 = render_size(
        &jitter_body("gg.geom_jitter(width=0.2, height=0.1, seed=123u64)"),
        6.0,
        4.0,
    );
    let j_a2 = render_size(
        &jitter_body("gg.geom_jitter(width=0.2, height=0.1, seed=123u64)"),
        6.0,
        4.0,
    );
    let j_pos = render_size(
        &jitter_body(
            "gg.geom_point(position=gg.position_jitter(width=0.2, height=0.1, seed=123u64))",
        ),
        6.0,
        4.0,
    );
    let j_b = render_size(
        &jitter_body("gg.geom_jitter(width=0.2, height=0.1, seed=999u64)"),
        6.0,
        4.0,
    );
    assert_eq!(
        j_a1, j_a2,
        "same jitter seed must be byte-for-byte identical"
    );
    assert_eq!(
        j_a1, j_pos,
        "geom_jitter and geom_point(position_jitter) with same seed must match"
    );
    assert_ne!(j_a1, j_b, "different jitter seeds must differ");

    let (jl, jt, jw, jh) = parse_clip_rect(&j_a1, "panel");
    let j_pts: Vec<(f64, f64)> = geom_section(&j_a1, "point")
        .split("<circle ")
        .skip(1)
        .map(|t| {
            (
                1.0 + (parse_attr(t, "cx") - jl) / jw * 2.0,
                4.0 + (jt + jh - parse_attr(t, "cy")) / jh * 2.0,
            )
        })
        .collect();
    assert_eq!(j_pts.len(), 8);
    let mut moved = 0usize;
    for &(jx, jy) in &j_pts {
        assert!(
            (jx - 2.0).abs() <= 0.215 && (jy - 5.0).abs() <= 0.115,
            "jitter exceeded bounds (0.2, 0.1): ({jx}, {jy})"
        );
        if (jx - 2.0).abs() > 0.01 || (jy - 5.0).abs() > 0.01 {
            moved += 1;
        }
    }
    assert!(
        moved >= 6,
        "expected jitter to perturb points, moved={moved}"
    );
}

#[test]
fn m2_dates_datetimes_and_calendar_scales() {
    // 1. ymd / parse_date leap-day handling, validation, Column.{Date,MaybeDate,DateTime,MaybeDateTime}, rows().
    let out = support::run_file_stdout(&program_with(
        r#"
import std.time

pub class Event:
    pub day: i64
    pub when: std.time.Timestamp
    pub val: f64

def event_day(e: &Event) -> i64:
    e.day

def event_when(e: &Event) -> std.time.Timestamp:
    std.time.Timestamp(e.when.seconds, e.when.nanoseconds)

def event_val(e: &Event) -> f64:
    e.val
"#,
        r#"
leap = gg.ymd(2024, 2, 29)?
parsed = gg.parse_date("2024-02-29")?
print(leap == parsed)?
match gg.ymd(2023, 2, 29):
    case Err(PlotError.InvalidSetting(_)):
        print("nonleap_ymd_err")?
    case _:
        print("unexpected")?
match gg.parse_date("2023-02-29"):
    case Err(PlotError.InvalidSetting(_)):
        print("nonleap_parse_err")?
    case _:
        print("unexpected")?
match gg.parse_date("bad-date"):
    case Err(PlotError.InvalidSetting(_)):
        print("bad_parse_err")?
    case _:
        print("unexpected")?

# Build table via rows() with date() and datetime() accessors.
d1 = gg.ymd(2024, 1, 1)?
d2 = gg.ymd(2024, 4, 1)?
events = [
    Event(d1, std.time.Timestamp(1718438400, 0u32), 10.0),
    Event(d2, std.time.Timestamp(1718467200, 0u32), 20.0),
]?
rt = gg.rows(&events, [
    gg.date("d", event_day)?,
    gg.datetime("ts", event_when)?,
    gg.num("v", event_val)?,
]?)?
pr = gg.ggplot(rt, gg.aes("d", "v"), [gg.geom_point()]?)?
mut buf = std.io.cursor(std.bytes.empty()?)
drop(pr.write_svg(&mut buf)?)
print(len(buf.data) > 100)?

# MaybeDate and MaybeDateTime tolerate Nothing with na_rm=True.
mt = gg.table([
    ("md", Column.MaybeDate([Some(d1), Nothing, Some(d2)]?)),
    ("mt", Column.MaybeDateTime([
        Some(std.time.Timestamp(1718438400, 0u32)),
        Nothing,
        Some(std.time.Timestamp(1718467200, 0u32)),
    ]?)),
    ("v", Column.Num([1.0, 2.0, 3.0]?)),
]?)?
pm = gg.ggplot(mt, gg.aes("md", "mt"), [gg.geom_point(na_rm=True)]?)?
mut buf2 = std.io.cursor(std.bytes.empty()?)
drop(pm.write_svg(&mut buf2)?)
print(len(buf2.data) > 100)?

# Temporal mismatch rejections -> WrongKind.
num_tbl = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([3.0, 4.0]?))]?)?
match gg.ggplot(num_tbl.share(), gg.aes("x", "y"), [gg.geom_point(), gg.scale_x_date()]?):
    case Err(PlotError.WrongKind(_)):
        print("num_on_date_wk")?
    case _:
        print("unexpected")?
match gg.ggplot(num_tbl, gg.aes("x", "y"), [gg.geom_point(), gg.scale_x_datetime()]?):
    case Err(PlotError.WrongKind(_)):
        print("num_on_dt_wk")?
    case _:
        print("unexpected")?
dt_tbl = gg.table([
    ("d", Column.Date([d1, d2]?)),
    ("ts", Column.DateTime([
        std.time.Timestamp(1718438400, 0u32),
        std.time.Timestamp(1718467200, 0u32),
    ]?)),
    ("y", Column.Num([1.0, 2.0]?)),
]?)?
match gg.ggplot(dt_tbl.share(), gg.aes("d", "y"), [gg.geom_point(), gg.scale_x_datetime()]?):
    case Err(PlotError.WrongKind(_)):
        print("date_on_dt_wk")?
    case _:
        print("unexpected")?
match gg.ggplot(dt_tbl, gg.aes("ts", "y"), [gg.geom_point(), gg.scale_x_date()]?):
    case Err(PlotError.WrongKind(_)):
        print("dt_on_date_wk")?
    case _:
        print("unexpected")?
"#,
    ));
    assert_eq!(
        out.trim(),
        "True\nnonleap_ymd_err\nnonleap_parse_err\nbad_parse_err\nTrue\nTrue\nnum_on_date_wk\nnum_on_dt_wk\ndate_on_dt_wk\ndt_on_date_wk"
    );

    // 2. scale_x_date automatic breaks across multi-year, multi-month, multi-week, multi-day spans.
    let svg_years = render_size(
        r#"
data = gg.table([
    ("d", Column.Date([gg.ymd(2020, 1, 1)?, gg.ymd(2025, 1, 1)?]?)),
    ("y", Column.Num([1.0, 5.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("d", "y"), [gg.geom_line(), gg.scale_x_date()]?)?
"#,
        7.0,
        4.0,
    );
    assert_valid_svg(&svg_years);
    assert!(
        svg_years.contains(">2020</text>")
            && svg_years.contains(">2022</text>")
            && svg_years.contains(">2024</text>"),
        "expected multi-year breaks in:\n{svg_years}"
    );

    let svg_months = render_size(
        r#"
data = gg.table([
    ("d", Column.Date([gg.ymd(2024, 1, 1)?, gg.ymd(2024, 8, 1)?]?)),
    ("y", Column.Num([1.0, 8.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("d", "y"), [gg.geom_line(), gg.scale_x_date()]?)?
"#,
        7.0,
        4.0,
    );
    assert_valid_svg(&svg_months);
    assert!(
        svg_months.contains("2024") || svg_months.contains("Jan") || svg_months.contains("Mar"),
        "expected multi-month date tick labels"
    );

    let svg_weeks = render_size(
        r#"
data = gg.table([
    ("d", Column.Date([gg.ymd(2024, 3, 1)?, gg.ymd(2024, 4, 20)?]?)),
    ("y", Column.Num([1.0, 4.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("d", "y"), [gg.geom_line(), gg.scale_x_date()]?)?
"#,
        7.0,
        4.0,
    );
    assert_valid_svg(&svg_weeks);
    assert!(
        svg_weeks.contains("Mar") || svg_weeks.contains("Apr") || svg_weeks.contains("2024-03"),
        "expected multi-week date tick labels"
    );

    let svg_days = render_size(
        r#"
data = gg.table([
    ("d", Column.Date([gg.ymd(2024, 5, 1)?, gg.ymd(2024, 5, 6)?]?)),
    ("y", Column.Num([1.0, 6.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("d", "y"), [gg.geom_line(), gg.scale_x_date()]?)?
"#,
        7.0,
        4.0,
    );
    assert_valid_svg(&svg_days);
    assert!(
        svg_days.contains("05-02") || svg_days.contains("May 02") || svg_days.contains("May 2"),
        "expected multi-day date tick labels in:\n{svg_days}"
    );

    // Explicit date_breaks="1 month" and date_labels="%b %Y" on both x and y date scales.
    let svg_explicit_date = render_size(
        r#"
data = gg.table([
    ("dx", Column.Date([gg.ymd(2024, 1, 1)?, gg.ymd(2024, 4, 1)?]?)),
    ("dy", Column.Date([gg.ymd(2024, 1, 1)?, gg.ymd(2024, 3, 1)?]?)),
]?)?
p = gg.ggplot(data, gg.aes("dx", "dy"), [
    gg.geom_point(),
    gg.scale_x_date(date_breaks="1 month", date_labels="%b %Y"),
    gg.scale_y_date(date_breaks="1 month", date_labels="%b %Y"),
]?)?
"#,
        8.0,
        5.0,
    );
    assert_valid_svg(&svg_explicit_date);
    for lbl in ["Jan 2024", "Feb 2024", "Mar 2024", "Apr 2024"] {
        assert!(
            svg_explicit_date.contains(&format!(">{lbl}</text>")),
            "missing explicit date label '{lbl}'"
        );
    }

    // 3. scale_x_datetime & scale_y_datetime with sub-day hour/minute breaks & "%H:%M" labels.
    // 2024-06-15 08:00:00 UTC = 1718438400; +8h = 1718467200; +30m = 1718440200.
    let svg_dt = render_size_with(
        "import std.time",
        r#"
data = gg.table([
    ("tx", Column.DateTime([std.time.Timestamp(1718438400, 0u32), std.time.Timestamp(1718467200, 0u32)]?)),
    ("ty", Column.DateTime([std.time.Timestamp(1718438400, 0u32), std.time.Timestamp(1718440200, 0u32)]?)),
]?)?
p = gg.ggplot(data, gg.aes("tx", "ty"), [
    gg.geom_line(),
    gg.scale_x_datetime(date_breaks="2 hours", date_labels="%H:%M"),
    gg.scale_y_datetime(date_breaks="10 mins", date_labels="%H:%M"),
]?)?
"#,
        8.0,
        5.0,
    );
    assert_valid_svg(&svg_dt);
    for lbl in [
        "08:00", "10:00", "12:00", "14:00", "16:00", "08:10", "08:20", "08:30",
    ] {
        assert!(
            svg_dt.contains(&format!(">{lbl}</text>")),
            "missing datetime label '{lbl}'"
        );
    }
}

#[test]
fn m2_scales_distiller_gradientn_identity_guides_and_facets() {
    // 1. scale_colour_distiller / scale_fill_distiller: direction=-1 vs direction=1 reverses palette.
    let dist_body = |dir: i64| -> String {
        format!(
            r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0]?)),
    ("v", Column.Num([0.0, 0.5, 1.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="v", fill="v"), [
    gg.geom_col(),
    gg.geom_point(),
    gg.scale_colour_distiller(palette=gg.Brewer.Blues, direction={dir}),
    gg.scale_fill_distiller(palette=gg.Brewer.Blues, direction={dir}),
]?)?
"#
        )
    };
    let svg_d_neg = render_size(&dist_body(-1), 6.0, 4.0);
    let svg_d_pos = render_size(&dist_body(1), 6.0, 4.0);
    assert_valid_svg(&svg_d_neg);
    assert_valid_svg(&svg_d_pos);
    let extract_fills = |svg: &str, geom: &str, tag: &str| -> Vec<String> {
        geom_section(svg, geom)
            .split(tag)
            .skip(1)
            .map(|s| {
                s.split("fill=\"")
                    .nth(1)
                    .unwrap()
                    .split('"')
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect()
    };
    let neg_fills = extract_fills(&svg_d_neg, "col", "<rect ");
    let pos_fills = extract_fills(&svg_d_pos, "col", "<rect ");
    assert_eq!(neg_fills.len(), 3);
    assert_eq!(neg_fills[0], pos_fills[2]);
    assert_eq!(neg_fills[2], pos_fills[0]);
    assert_ne!(neg_fills[0], neg_fills[2]);

    // 2. scale_colour_gradientn / scale_fill_gradientn with and without values=Some([...]).
    let gradn_even = render_size(
        r##"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0]?)),
    ("v", Column.Num([0.0, 0.5, 1.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="v", fill="v"), [
    gg.geom_col(),
    gg.geom_point(),
    gg.scale_colour_gradientn(["#ff0000", "#00ff00", "#0000ff"]?),
    gg.scale_fill_gradientn(["#ff0000", "#00ff00", "#0000ff"]?),
]?)?
"##,
        6.0,
        4.0,
    );
    let even_fills = extract_fills(&gradn_even, "col", "<rect ");
    assert_eq!(even_fills, vec!["#ff0000", "#00ff00", "#0000ff"]);

    let gradn_vals = render_size(
        r##"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("v", Column.Num([0.0, 0.2, 0.5, 1.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", fill="v"), [
    gg.geom_col(),
    gg.scale_fill_gradientn(["#ff0000", "#00ff00", "#0000ff"]?, values=Some([0.0, 0.2, 1.0]?)),
]?)?
"##,
        6.0,
        4.0,
    );
    let val_fills = extract_fills(&gradn_vals, "col", "<rect ");
    assert_eq!(val_fills[0], "#ff0000");
    assert_eq!(val_fills[1], "#00ff00");
    assert_ne!(
        val_fills[2], "#00ff00",
        "v=0.5 must lie between green and blue"
    );
    assert_eq!(val_fills[3], "#0000ff");

    // 3. Identity scales: colour, fill, size, alpha, shape, linetype (guide=False vs True + eager rejection).
    let id_svg = |guide: bool| -> String {
        let gstr = if guide { "True" } else { "False" };
        render_size(
            &format!(
                r##"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("y", Column.Num([2.0, 3.0, 2.5, 3.5]?)),
    ("col", Column.Text(["#112233", "#112233", "#445566", "#445566"]?)),
    ("fl", Column.Text(["#aabbcc", "#aabbcc", "#ddeeff", "#ddeeff"]?)),
    ("sz", Column.Num([3.0, 3.0, 6.0, 6.0]?)),
    ("al", Column.Num([0.35, 0.35, 0.75, 0.75]?)),
    ("sh", Column.Text(["diamond", "diamond", "square", "square"]?)),
    ("lt", Column.Text(["dotted", "dotted", "dashed", "dashed"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="col", fill="fl", size="sz", alpha="al", shape="sh", linetype="lt"), [
    gg.geom_col(),
    gg.geom_point(),
    gg.geom_line(mapping=gg.aes("x", "y", linetype="lt", group="lt"), inherit_aes=False),
    gg.scale_colour_identity(name="ColId", guide={gstr}),
    gg.scale_fill_identity(name="FillId", guide={gstr}),
    gg.scale_size_identity(name="SizeId", guide={gstr}),
    gg.scale_alpha_identity(name="AlphaId", guide={gstr}),
    gg.scale_shape_identity(name="ShapeId", guide={gstr}),
    gg.scale_linetype_identity(name="LtId", guide={gstr}),
]?)?
"##
            ),
            10.0,
            12.0,
        )
    };
    let svg_id_off = id_svg(false);
    let svg_id_on = id_svg(true);
    assert_valid_svg(&svg_id_off);
    assert_valid_svg(&svg_id_on);
    assert!(
        !svg_id_off.contains(">ColId</text>") && !svg_id_off.contains(">FillId</text>"),
        "identity scales with guide=False must hide legends"
    );
    assert!(
        svg_id_on.contains(">ColId</text>")
            && svg_id_on.contains(">FillId</text>")
            && svg_id_on.contains(">SizeId</text>")
            && svg_id_on.contains(">AlphaId</text>")
            && svg_id_on.contains(">ShapeId</text>")
            && svg_id_on.contains(">LtId</text>"),
        "identity scales with guide=True must show legends"
    );
    // Verify identity legend keys actually use the identity glyphs/dasharrays/sizes/alphas (not defaults).
    let shape_leg = svg_id_on
        .split(">ShapeId</text>")
        .nth(1)
        .unwrap()
        .split(">SizeId</text>")
        .next()
        .unwrap();
    assert!(
        shape_leg.contains("<polygon ") && shape_leg.contains("fill=\"black\""),
        "identity shape legend should render diamond polygon & square rect: {shape_leg}"
    );
    let lt_leg = svg_id_on.split(">LtId</text>").nth(1).unwrap();
    assert!(
        lt_leg.contains("stroke-dasharray=\"1.20,3.60\"")
            && lt_leg.contains("stroke-dasharray=\"4.80,4.80\""),
        "identity linetype legend should render dotted and dashed lines: {lt_leg}"
    );
    assert!(geom_section(&svg_id_off, "col").contains("fill=\"#aabbcc\""));
    let pt_sec = geom_section(&svg_id_off, "point");
    assert!(pt_sec.contains("fill=\"#112233\"") && pt_sec.contains("<polygon "));
    assert!(pt_sec.contains("opacity=\"0.35\""));
    let sq_w = parse_attr(pt_sec.split("<rect ").nth(1).unwrap(), "width");
    let exp_sq_w = 6.0 * 72.0 / 25.4;
    assert!(
        (sq_w - exp_sq_w).abs() < 0.05,
        "identity size square width={sq_w} != {exp_sq_w}"
    );
    let line_sec = geom_section(&svg_id_off, "line");
    assert!(
        line_sec.contains("stroke-dasharray=\"1.42,4.25\"")
            && line_sec.contains("stroke-dasharray=\"5.67,5.67\""),
        "identity linetype geom_line should render both dotted and dashed lines: {line_sec}"
    );

    // Eager rejection of invalid identity values.
    let id_errs = support::run_file_stdout(&program(
        r#"
t_col = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([1.0]?)), ("c", Column.Text(["not-a-colour"]?))]?)?
match gg.ggplot(t_col, gg.aes("x", "y", colour="c"), [gg.geom_point(), gg.scale_colour_identity()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("bad_col")?
    case _:
        print("unexpected")?
t_sz = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([1.0]?)), ("s", Column.Num([-2.0]?))]?)?
match gg.ggplot(t_sz, gg.aes("x", "y", size="s"), [gg.geom_point(), gg.scale_size_identity()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("bad_size")?
    case _:
        print("unexpected")?
t_al = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([1.0]?)), ("a", Column.Num([1.5]?))]?)?
match gg.ggplot(t_al, gg.aes("x", "y", alpha="a"), [gg.geom_point(), gg.scale_alpha_identity()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("bad_alpha")?
    case _:
        print("unexpected")?
t_sh = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([1.0]?)), ("sh", Column.Text(["octagon"]?))]?)?
match gg.ggplot(t_sh, gg.aes("x", "y", shape="sh"), [gg.geom_point(), gg.scale_shape_identity()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("bad_shape")?
    case _:
        print("unexpected")?
t_lt = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?)), ("lt", Column.Text(["zigzag", "zigzag"]?))]?)?
match gg.ggplot(t_lt, gg.aes("x", "y", linetype="lt"), [gg.geom_line(), gg.scale_linetype_identity()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("bad_lt")?
    case _:
        print("unexpected")?
"#,
    ));
    assert_eq!(
        id_errs.trim(),
        "bad_col\nbad_size\nbad_alpha\nbad_shape\nbad_lt"
    );

    // 4. guides(): guide_none, guide_legend (title, ncol=2, byrow=True, reverse=True, override_size/alpha),
    //    guide_colourbar (title, barwidth=16, barheight=90, nbin=16, reverse=True), colour+color conflict.
    let svg_guides = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("g", Column.Text(["G1", "G2", "G3", "G4"]?)),
    ("v", Column.Num([0.0, 33.0, 66.0, 100.0]?)),
    ("s", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", colour="g", fill="v", size="s"), [
    gg.geom_col(),
    gg.geom_point(),
    gg.guides(
        size=gg.guide_none(),
        colour=gg.guide_legend(title="Custom Groups", ncol=2, byrow=True, reverse=True, override_size=5, override_alpha=0.5),
        fill=gg.guide_colourbar(title="Scale Bar", barwidth=16, barheight=90, nbin=16, reverse=True),
    ),
]?)?
"#,
        9.0,
        6.0,
    );
    assert_valid_svg(&svg_guides);
    assert!(
        !svg_guides.contains(">s</text>"),
        "guide_none should suppress size legend"
    );
    assert!(svg_guides.contains(">Custom Groups</text>"));
    assert!(svg_guides.contains(">Scale Bar</text>"));
    // Verify ncol=2, byrow=True, reverse=True: order is [G4, G3, G2, G1], so G4 (col 0, row 0) and G3 (col 1, row 0)
    // share y and G4.x < G3.x, while G2 (col 0, row 1) has same x as G4 and larger y.
    let text_xy = |lbl: &str| -> (f64, f64) {
        let line = svg_guides
            .lines()
            .find(|l| l.contains(&format!(">{lbl}</text>")))
            .unwrap_or_else(|| panic!("missing legend label {lbl}"));
        (parse_attr(line, "x"), parse_attr(line, "y"))
    };
    let p_g4 = text_xy("G4");
    let p_g3 = text_xy("G3");
    let p_g2 = text_xy("G2");
    let p_g1 = text_xy("G1");
    assert!(
        (p_g4.1 - p_g3.1).abs() < 0.5 && p_g4.0 < p_g3.0 - 5.0,
        "byrow=True reverse=True row 0 should be [G4, G3]: G4={p_g4:?}, G3={p_g3:?}"
    );
    assert!(
        (p_g4.0 - p_g2.0).abs() < 0.5 && p_g2.1 > p_g4.1 + 5.0 && (p_g2.1 - p_g1.1).abs() < 0.5,
        "byrow=True reverse=True row 1 should be [G2, G1]: G2={p_g2:?}, G1={p_g1:?}"
    );
    // override_size=5 -> r = 5 * 72 / 25.4 / 2 = 7.09; override_alpha=0.5 -> opacity 0.50.
    assert!(
        svg_guides.contains("r=\"7.09\"") && svg_guides.contains("opacity=\"0.50\""),
        "override_size=5 / override_alpha=0.5 not reflected in legend keys"
    );
    // Colourbar: width=16.00, height=90.00, 16 stops, reversed gradient y1="0" y2="1".
    assert!(
        svg_guides.contains("width=\"16.00\" height=\"90.00\" fill=\"url(#"),
        "colourbar barwidth=16/barheight=90 missing"
    );
    assert_eq!(svg_guides.matches("<stop offset=").count(), 16);
    assert!(
        svg_guides.contains("x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\""),
        "colourbar reverse=True should flip linearGradient direction"
    );

    // guides(colour=..., color=...) conflict.
    let g_conf = support::run_file_stdout(&program(
        r#"
d = gg.table([("x", Column.Num([1.0]?)), ("y", Column.Num([1.0]?)), ("g", Column.Text(["A"]?))]?)?
match gg.ggplot(d, gg.aes("x", "y", colour="g"), [gg.geom_point(), gg.guides(colour=gg.guide_none(), color=gg.guide_none())]?):
    case Err(PlotError.Conflict(_)):
        print("guides_conflict")?
    case _:
        print("unexpected")?
"#,
    ));
    assert_eq!(g_conf.trim(), "guides_conflict");

    // 5. facet_wrap labeller: LabelBoth vs LabelValue.
    let fw_body = |labeller: &str| -> String {
        format!(
            r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0]?)),
    ("y", Column.Num([1.0, 2.0]?)),
    ("site", Column.Text(["North", "South"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.facet_wrap("site", labeller=gg.Labeller.{labeller}),
]?)?
"#
        )
    };
    let svg_lb = render_size(&fw_body("LabelBoth"), 7.0, 4.0);
    let svg_lv = render_size(&fw_body("LabelValue"), 7.0, 4.0);
    assert!(svg_lb.contains(">site = North</text>") && svg_lb.contains(">site = South</text>"));
    assert!(
        svg_lv.contains(">North</text>")
            && svg_lv.contains(">South</text>")
            && !svg_lv.contains("site = North")
    );

    // 6. facet_grid(..., margins=True): 3x3 panels & literal "(all)" data stays distinct from margin "(all)".
    let svg_margins = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("r", Column.Text(["R1", "R1", "R2", "R2"]?)),
    ("c", Column.Text(["C1", "C2", "C1", "C2"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.facet_grid(rows="r", cols="c", margins=True),
]?)?
"#,
        10.0,
        8.0,
    );
    assert_valid_svg(&svg_margins);
    assert_eq!(svg_margins.matches("data-panel=").count(), 9);
    // 4 data cells (4 pts) + 2 row marginals (4 pts) + 2 col marginals (4 pts) + 1 grand total (4 pts) = 16 circles.
    assert_eq!(svg_margins.matches("<circle ").count(), 16);
    assert!(svg_margins.contains("(all)"));

    // Literal "(all)" data value must NOT merge with synthetic "(all)" margin panel!
    let svg_lit_all = render_size(
        r#"
data = gg.table([
    ("x", Column.Num([1.0, 2.0, 3.0]?)),
    ("y", Column.Num([1.0, 2.0, 3.0]?)),
    ("r", Column.Text(["R1", "R1", "R1"]?)),
    ("c", Column.Text(["(all)", "B", "B"]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.facet_grid(rows="r", cols="c", margins=True),
]?)?
"#,
        10.0,
        6.0,
    );
    assert_valid_svg(&svg_lit_all);
    // Rows: ["R1", margin "(all)"] = 2; Cols: ["(all)", "B", margin "(all)"] = 3 -> 6 panels.
    assert_eq!(svg_lit_all.matches("data-panel=").count(), 6);
    // Per panel in row 0: literal "(all)" has 1 pt, "B" has 2 pts, margin "(all)" has 3 pts; row 1 (margin) repeats 1+2+3 = 6 -> 12 total.
    let panel_counts: Vec<usize> = svg_lit_all
        .split("data-panel=\"")
        .skip(1)
        .map(|chunk| {
            chunk
                .split("data-panel=\"")
                .next()
                .unwrap()
                .matches("<circle ")
                .count()
        })
        .collect();
    assert_eq!(
        panel_counts,
        vec![1, 2, 3, 1, 2, 3],
        "literal '(all)' data must remain distinct from margin '(all)' panel: {panel_counts:?}"
    );
}

#[test]
fn m2_text_paths_font_file_and_png_rendering() {
    // 1. write_svg(..., text=Text.Paths): emits <path d="..."/> and ZERO <text elements;
    //    missing glyph (U+1F600) records .notdef note.
    let paths_out = support::run_file_stdout(&program(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([2.0, 4.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.labs(title="temp \u{1F600}", x="Time", y="Value"),
]?)?
mut out = std.io.cursor(std.bytes.empty()?)
notes = p.write_svg(&mut out, width=6.0, height=4.0, text=gg.Text.Paths)?
print(out.data.to_text()?)?
print("__NOTES__")?
for note in &notes:
    print(note)?
"#,
    ));
    let (svg_paths, notes_part) = paths_out.split_once("\n__NOTES__\n").unwrap();
    assert_valid_svg(svg_paths);
    assert_eq!(
        svg_paths.matches("<text ").count(),
        0,
        "Text.Paths must emit zero <text elements"
    );
    assert!(
        svg_paths.matches("<path d=\"").count() >= 5,
        "Text.Paths must emit glyph <path d=...> elements"
    );
    assert!(
        notes_part.contains("Missing glyph(s) rendered as .notdef."),
        "expected .notdef note for U+1F600, got: {notes_part}"
    );

    // 2. font_file + use_font in Text.Paths & PNG, plus missing/corrupt font error handling.
    let tmp_dir = tempfile::tempdir().unwrap();
    let corrupt_font = tmp_dir.path().join("corrupt.ttf");
    std::fs::write(&corrupt_font, b"not a valid truetype font file at all").unwrap();
    let bold_ttf = tmp_dir.path().join("bold_subset.ttf");
    std::fs::write(
        &bold_ttf,
        extract_embedded_ttf_bytes("def liberation_sans_bold_ttf() -> bytes:"),
    )
    .unwrap();
    let saved_png = tmp_dir.path().join("saved.png");
    let missing_font = tmp_dir.path().join("missing.ttf");
    let saved_png_str = saved_png.to_string_lossy().replace('\\', "/");
    let missing_str = missing_font.to_string_lossy().replace('\\', "/");
    let corrupt_str = corrupt_font.to_string_lossy().replace('\\', "/");
    let bold_ttf_str = bold_ttf.to_string_lossy().replace('\\', "/");

    let font_and_png_out = support::run_file_stdout(&format!(
        r##"
import std.plot as gg
import std.io
import std.bytes
import std.image
from std.plot import Column, PlotError
from std.io import StreamError
from std.bytes import BytesError
from std.image import ImageError

def has_non_white_pixels(img: &std.image.Image) -> Result[bool, ImageError]:
    mut non_white = 0
    for y in range(0, img.height(), 4):
        for x in range(0, img.width(), 4):
            r = img.get(x, y, 0)?
            g = img.get(x, y, 1)?
            b = img.get(x, y, 2)?
            if r < 245u8 or g < 245u8 or b < 245u8:
                unchecked:
                    non_white += 1
    Ok(non_white > 50)

def main() -> Result[(), AllocError | IoError | PlotError | BytesError | ImageError | StreamError]:
    # Missing & corrupt font files return clean PlotError.
    match gg.font_file("{missing_str}"):
        case Err(PlotError.Io(_)):
            print("missing_font_io")?
        case _:
            print("unexpected_missing")?
    match gg.font_file("{corrupt_str}"):
        case Err(PlotError.InvalidSetting(_)):
            print("corrupt_font_err")?
        case _:
            print("unexpected_corrupt")?

    # Valid portable TTF font_file + use_font works in both Text.Paths and PNG, differing from default regular font.
    bold_font = gg.font_file("{bold_ttf_str}", family="CustomBold")?
    print(bold_font.family() == "CustomBold")?
    data = gg.table([("x", Column.Num([1.0, 2.0]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
    p_def = gg.ggplot(data.share(), gg.aes("x", "y"), [
        gg.geom_point(),
        gg.labs(title="Bold vs Regular"),
    ]?)?
    p_bold = gg.ggplot(data.share(), gg.aes("x", "y"), [
        gg.geom_point(),
        gg.labs(title="Bold vs Regular"),
        gg.use_font(bold_font.share()),
    ]?)?
    mut svg_def = std.io.cursor(std.bytes.empty()?)
    mut svg_bold = std.io.cursor(std.bytes.empty()?)
    drop(p_def.write_svg(&mut svg_def, width=4.0, height=3.0, text=gg.Text.Paths)?)
    drop(p_bold.write_svg(&mut svg_bold, width=4.0, height=3.0, text=gg.Text.Paths)?)
    print(svg_def.data.to_text()? != svg_bold.data.to_text()?)?
    print(not ("<text " in svg_bold.data.to_text()?))?
    mut svg_font_def = std.io.cursor(std.bytes.empty()?)
    mut svg_font_bold = std.io.cursor(std.bytes.empty()?)
    drop(p_def.write_svg(&mut svg_font_def, width=4.0, height=3.0, text=gg.Text.Font)?)
    drop(p_bold.write_svg(&mut svg_font_bold, width=4.0, height=3.0, text=gg.Text.Font)?)
    font_bold_txt = svg_font_bold.data.to_text()?
    print("font-family=\"CustomBold\"" in font_bold_txt and font_bold_txt != svg_font_def.data.to_text()?)?

    mut png_def = std.io.cursor(std.bytes.empty()?)
    mut png_bold = std.io.cursor(std.bytes.empty()?)
    drop(p_def.write_png(&mut png_def, width=4.0, height=3.0, dpi=72.0)?)
    drop(p_bold.write_png(&mut png_bold, width=4.0, height=3.0, dpi=72.0)?)
    print(png_def.data != png_bold.data)?

    # Byte-for-byte determinism across repeated write_png & save("...png") + exact dimensions + expected pixel colour.
    red_tbl = gg.table([
        ("x1", Column.Num([0.0]?)),
        ("x2", Column.Num([10.0]?)),
        ("y1", Column.Num([0.0]?)),
        ("y2", Column.Num([10.0]?)),
    ]?)?
    p_red = gg.ggplot(red_tbl, gg.aes(xmin="x1", xmax="x2", ymin="y1", ymax="y2"), [
        gg.geom_rect(fill="#ff0000", colour="transparent"),
        gg.coord_cartesian(xlim=(0.0, 10.0), ylim=(0.0, 10.0), expand=False),
        gg.theme_void(),
    ]?)?
    mut p1 = std.io.cursor(std.bytes.empty()?)
    mut p2 = std.io.cursor(std.bytes.empty()?)
    drop(p_red.write_png(&mut p1, width=2.5, height=2.0, dpi=100.0)?)
    drop(p_red.write_png(&mut p2, width=2.5, height=2.0, dpi=100.0)?)
    print(p1.data == p2.data)?

    drop(p_red.save("{saved_png_str}", width=2.5, height=2.0, dpi=100.0)?)
    mut f = std.io.open_file("{saved_png_str}", "r")?
    mut saved_bytes = std.bytes.empty()?
    limit: NonNegative[i64] = 10485760
    match std.io.read_up_to(&mut f, &mut saved_bytes, limit):
        case Ok(_):
            pass
        case Err(partial):
            drop(f.close())
            return Err(partial.cause)
    f.close()?
    print(p1.data == saved_bytes)?

    img_red = std.image.decode(&p1.data, &std.image.limits())?
    print(img_red.width())?
    print(img_red.height())?
    # Center pixel must be pure red (#ff0000), opaque.
    cr = img_red.get(125, 100, 0)?
    cg = img_red.get(125, 100, 1)?
    cb = img_red.get(125, 100, 2)?
    ca = img_red.get(125, 100, 3)?
    print(cr > 240u8 and cg < 15u8 and cb < 15u8 and ca > 240u8)?

    # theme_void() has transparent background at corner (0, 0).
    corner_a = img_red.get(0, 0, 3)?
    print(corner_a == 0u8)?

    # Faceted PNG with strips + discrete legend + colourbar.
    fac_tbl = gg.table([
        ("x", Column.Num([1.0, 2.0, 1.0, 2.0]?)),
        ("y", Column.Num([1.0, 3.0, 2.0, 4.0]?)),
        ("site", Column.Text(["North", "North", "South", "South"]?)),
        ("grp", Column.Text(["A", "B", "A", "B"]?)),
        ("val", Column.Num([0.0, 50.0, 75.0, 100.0]?)),
    ]?)?
    p_fac = gg.ggplot(fac_tbl, gg.aes("x", "y", colour="grp", fill="val"), [
        gg.geom_col(),
        gg.geom_point(size=4.0),
        gg.facet_wrap("site", ncol=2),
        gg.labs(title="Faceted PNG"),
    ]?)?
    mut b_fac = std.io.cursor(std.bytes.empty()?)
    drop(p_fac.write_png(&mut b_fac, width=6.0, height=4.0, dpi=72.0)?)
    img_fac = std.image.decode(&b_fac.data, &std.image.limits())?
    print(img_fac.width() == 432 and img_fac.height() == 288 and has_non_white_pixels(&img_fac)?)?

    # Rotated text/ticks PNG.
    rot_tbl = gg.table([
        ("cat", Column.Text(["CategoryOne", "CategoryTwo"]?)),
        ("y", Column.Num([2.0, 5.0]?)),
    ]?)?
    p_rot = gg.ggplot(rot_tbl, gg.aes("cat", "y", label="cat"), [
        gg.geom_col(fill="steelblue"),
        gg.geom_text(angle=30.0, colour="black"),
        gg.theme(axis_text_x=gg.element_text(angle=45.0)),
    ]?)?
    mut b_rot = std.io.cursor(std.bytes.empty()?)
    drop(p_rot.write_png(&mut b_rot, width=5.0, height=4.0, dpi=72.0)?)
    img_rot = std.image.decode(&b_rot.data, &std.image.limits())?
    print(img_rot.width() == 360 and img_rot.height() == 288 and has_non_white_pixels(&img_rot)?)?

    # M2 geoms PNG: boxplot + violin + label + smooth.
    m2_tbl = gg.table([
        ("x", Column.Num([1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0]?)),
        ("y", Column.Num([1.0, 2.0, 3.0, 4.0, 2.0, 4.0, 5.0, 7.0, 3.0, 4.0, 6.0, 8.0]?)),
        ("g", Column.Text(["G1", "G1", "G1", "G1", "G2", "G2", "G2", "G2", "G3", "G3", "G3", "G3"]?)),
    ]?)?
    lbl_tbl = gg.table([("x", Column.Num([2.0]?)), ("y", Column.Num([7.5]?)), ("t", Column.Text(["Peak"]?))]?)?
    p_m2 = gg.ggplot(m2_tbl, gg.aes("x", "y"), [
        gg.geom_violin(mapping=gg.aes("x", "y", group="g"), fill="lavender", alpha=0.5),
        gg.geom_boxplot(mapping=gg.aes("x", "y", group="g"), width=0.2, fill="white"),
        gg.geom_smooth(colour="darkred"),
        gg.geom_label(data=lbl_tbl, mapping=gg.aes("x", "y", label="t"), inherit_aes=False, fill="lightyellow"),
    ]?)?
    mut b_m2 = std.io.cursor(std.bytes.empty()?)
    drop(p_m2.write_png(&mut b_m2, width=6.0, height=4.0, dpi=72.0)?)
    img_m2 = std.image.decode(&b_m2.data, &std.image.limits())?
    print(img_m2.width() == 432 and img_m2.height() == 288 and has_non_white_pixels(&img_m2)?)?

    # Preflight error writes 0 bytes to writer.
    mut b_err = std.io.cursor(std.bytes.empty()?)
    match p_red.write_png(&mut b_err, width=-1.0, height=2.0, dpi=72.0):
        case Err(PlotError.InvalidSetting(_)):
            print(len(b_err.data))?
        case _:
            print("unexpected_dim_err")?

    dup = gg.table([("x", Column.Num([1.0, 1.0]?)), ("lo", Column.Num([0.0, 0.0]?)), ("hi", Column.Num([2.0, 3.0]?))]?)?
    p_dup = gg.ggplot(dup, gg.aes("x", ymin="lo", ymax="hi"), [gg.geom_ribbon()]?)?
    mut b_dup = std.io.cursor(std.bytes.empty()?)
    match p_dup.write_png(&mut b_dup, width=3.0, height=2.0, dpi=72.0):
        case Err(PlotError.Conflict(_)):
            print(len(b_dup.data))?
        case _:
            print("unexpected_conflict")?
    Ok(())
"##
    ));
    assert_eq!(
        font_and_png_out.trim(),
        "missing_font_io\ncorrupt_font_err\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\n250\n200\nTrue\nTrue\nTrue\nTrue\nTrue\n0\n0"
    );
}

fn extract_embedded_ttf_bytes(fn_header: &str) -> Vec<u8> {
    let src = include_str!("../stdlib/internal/plot_font_data.plenty");
    let after = src
        .split_once(fn_header)
        .expect("font data function not found")
        .1;
    let lit_start = after.find("b\"").expect("byte literal start") + 2;
    let bytes = after.as_bytes();
    let mut out = Vec::new();
    let mut i = lit_start;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            break;
        }
        if b == b'\\' {
            i += 1;
            match bytes[i] {
                b'x' => {
                    let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
                    out.push(u8::from_str_radix(hex, 16).unwrap());
                    i += 3;
                }
                b'n' => {
                    out.push(b'\n');
                    i += 1;
                }
                b'r' => {
                    out.push(b'\r');
                    i += 1;
                }
                b't' => {
                    out.push(b'\t');
                    i += 1;
                }
                b'\\' => {
                    out.push(b'\\');
                    i += 1;
                }
                b'"' => {
                    out.push(b'"');
                    i += 1;
                }
                b'0' => {
                    out.push(0);
                    i += 1;
                }
                other => panic!("unexpected escape: \\{}", other as char),
            }
        } else {
            out.push(b);
            i += 1;
        }
    }
    out
}

fn build_composite_bomb_ttf() -> Vec<u8> {
    // 9-glyph valid-header TTF where glyphs 0..7 each reference glyph i+1 16 times -> 16^8 > 1024 budget.
    let num_glyphs: u16 = 9;
    let mut glyf = Vec::new();
    let mut loca_offsets = Vec::new();
    for gid in 0..8u16 {
        loca_offsets.push(glyf.len() as u32);
        glyf.extend_from_slice(&(-1i16).to_be_bytes()); // composite
        glyf.extend_from_slice(&0i16.to_be_bytes());
        glyf.extend_from_slice(&0i16.to_be_bytes());
        glyf.extend_from_slice(&100i16.to_be_bytes());
        glyf.extend_from_slice(&100i16.to_be_bytes());
        for c in 0..16u16 {
            let flags: u16 = 0x0002 | if c + 1 < 16 { 0x0020 } else { 0 };
            glyf.extend_from_slice(&flags.to_be_bytes());
            glyf.extend_from_slice(&(gid + 1).to_be_bytes());
            glyf.push(0);
            glyf.push(0);
        }
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
    }
    // Glyph 8: empty glyph.
    loca_offsets.push(glyf.len() as u32);
    loca_offsets.push(glyf.len() as u32);

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes()); // unitsPerEm
    head[50..52].copy_from_slice(&1i16.to_be_bytes()); // indexToLocFormat = 1 (32-bit)

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x00010000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut maxp = vec![0u8; 6];
    maxp[0..4].copy_from_slice(&0x00005000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());

    let mut hmtx = Vec::new();
    for _ in 0..num_glyphs {
        hmtx.extend_from_slice(&600u16.to_be_bytes());
        hmtx.extend_from_slice(&0i16.to_be_bytes());
    }

    let mut loca = Vec::new();
    for off in &loca_offsets {
        loca.extend_from_slice(&off.to_be_bytes());
    }

    // cmap format 4 mapping 'A' (65) -> gid 0 (our composite bomb root)
    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
    cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID 3
    cmap.extend_from_slice(&1u16.to_be_bytes()); // encodingID 1
    cmap.extend_from_slice(&12u32.to_be_bytes()); // subtable offset
    let seg_count: u16 = 2;
    let sub_len: u16 = 14 + seg_count * 8 + 2;
    cmap.extend_from_slice(&4u16.to_be_bytes()); // format 4
    cmap.extend_from_slice(&sub_len.to_be_bytes());
    cmap.extend_from_slice(&0u16.to_be_bytes()); // language
    cmap.extend_from_slice(&(seg_count * 2).to_be_bytes());
    cmap.extend_from_slice(&4u16.to_be_bytes()); // searchRange
    cmap.extend_from_slice(&1u16.to_be_bytes()); // entrySelector
    cmap.extend_from_slice(&0u16.to_be_bytes()); // rangeShift
    // endCode: [65, 0xFFFF]
    cmap.extend_from_slice(&65u16.to_be_bytes());
    cmap.extend_from_slice(&0xFFFFu16.to_be_bytes());
    cmap.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
    // startCode: [65, 0xFFFF]
    cmap.extend_from_slice(&65u16.to_be_bytes());
    cmap.extend_from_slice(&0xFFFFu16.to_be_bytes());
    // idDelta: [-65 (maps 65 -> 0), 1]
    cmap.extend_from_slice(&(-65i16).to_be_bytes());
    cmap.extend_from_slice(&1i16.to_be_bytes());
    // idRangeOffset: [0, 0]
    cmap.extend_from_slice(&0u16.to_be_bytes());
    cmap.extend_from_slice(&0u16.to_be_bytes());

    let tables: [(&[u8; 4], Vec<u8>); 6] = [
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
    ];
    let mut all_tables: Vec<(&[u8; 4], Vec<u8>)> = tables.into_iter().collect();
    all_tables.push((b"maxp", maxp));
    all_tables.sort_by_key(|(tag, _)| **tag);

    let num_tables = all_tables.len() as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&0x00010000u32.to_be_bytes());
    out.extend_from_slice(&num_tables.to_be_bytes());
    out.extend_from_slice(&64u16.to_be_bytes());
    out.extend_from_slice(&2u16.to_be_bytes());
    out.extend_from_slice(&48u16.to_be_bytes());

    let mut offset = 12u32 + (num_tables as u32) * 16;
    for (tag, data) in &all_tables {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let padded = (data.len() + 3) & !3;
        offset += padded as u32;
    }
    for (_, data) in &all_tables {
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    out
}

#[test]
fn m2_round1_review_regressions() {
    let tmp_dir = tempfile::tempdir().unwrap();
    let bomb_ttf = tmp_dir.path().join("bomb.ttf");
    std::fs::write(&bomb_ttf, build_composite_bomb_ttf()).unwrap();
    let bomb_str = bomb_ttf.to_string_lossy().replace('\\', "/");

    // 1. parse_date accepts &strview slices; temporal axes reject continuous transforms;
    //    density/violin extreme bw/adjust & stat_summary extreme mult rejected;
    //    density explicit group colour conflict rejected; composite glyph DAG bomb rejected.
    let out = support::run_file_stdout(&format!(
        r##"
import std.plot as gg
import std.io
import std.bytes
import std.image
from std.plot import Column, PlotError
from std.io import StreamError
from std.bytes import BytesError
from std.image import ImageError

def main() -> Result[(), AllocError | IoError | PlotError | BytesError | ImageError | StreamError]:
    iso = "2024-02-29T12:00:00Z"
    print(gg.parse_date(&iso[0:10])? == gg.ymd(2024, 2, 29)?)?

    d_tbl = gg.table([("d", Column.Date([gg.ymd(2024, 1, 1)?, gg.ymd(2024, 6, 1)?]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
    match gg.ggplot(d_tbl, gg.aes("d", "y"), [gg.geom_point(), gg.scale_x_reverse()]?):
        case Err(PlotError.WrongKind(_)):
            print("date_rev_rejected")?
        case _:
            print("unexpected_date_rev")?

    dens_tbl = gg.table([
        ("x", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
        ("g", Column.Text(["all", "all", "all", "all"]?)),
        ("c", Column.Text(["red", "blue", "red", "blue"]?)),
    ]?)?
    p_dconf = gg.ggplot(dens_tbl.share(), gg.aes("x", colour="c", group="g"), [gg.geom_density()]?)?
    mut o_dc = std.io.cursor(std.bytes.empty()?)
    match p_dconf.write_svg(&mut o_dc):
        case Err(PlotError.Conflict(_)):
            print("density_conflict")?
        case _:
            print("unexpected_density_conflict")?

    match gg.ggplot(dens_tbl.share(), gg.aes("x"), [gg.geom_density(bw=1.0e308)]?):
        case Err(PlotError.InvalidSetting(_)):
            print("bw_cap")?
        case _:
            print("unexpected_bw_cap")?

    match gg.ggplot(dens_tbl.share(), gg.aes("g", "x"), [gg.geom_violin(adjust=1.0e9)]?):
        case Err(PlotError.InvalidSetting(_)):
            print("adjust_cap")?
        case _:
            print("unexpected_adjust_cap")?

    match gg.ggplot(dens_tbl.share(), gg.aes("g", "x"), [gg.stat_summary(mult=1.0e308)]?):
        case Err(PlotError.InvalidSetting(_)):
            print("mult_cap")?
        case _:
            print("unexpected_mult_cap")?

    # Composite glyph DAG bomb returns clean InvalidSetting with 0 bytes written (single & faceted).
    bomb_font = gg.font_file("{bomb_str}")?
    p_bomb = gg.ggplot(dens_tbl.share(), gg.aes("x", "x"), [
        gg.geom_point(),
        gg.labs(title="A"),
        gg.use_font(bomb_font.share()),
    ]?)?
    mut o_bomb = std.io.cursor(std.bytes.empty()?)
    match p_bomb.write_svg(&mut o_bomb, width=4.0, height=3.0, text=gg.Text.Paths):
        case Err(PlotError.InvalidSetting(msg)):
            print("composite" in msg and len(o_bomb.data) == 0)?
        case _:
            print("unexpected_bomb")?
    p_bomb_fac = gg.ggplot(dens_tbl.share(), gg.aes("x", "x"), [
        gg.geom_point(),
        gg.facet_wrap("c"),
        gg.labs(title="A"),
        gg.use_font(bomb_font),
    ]?)?
    mut o_bomb_fac = std.io.cursor(std.bytes.empty()?)
    match p_bomb_fac.write_svg(&mut o_bomb_fac, width=4.0, height=3.0, text=gg.Text.Paths):
        case Err(PlotError.InvalidSetting(msg)):
            print("composite" in msg and len(o_bomb_fac.data) == 0)?
        case _:
            print("unexpected_bomb_fac")?

    # Zoomed PNG with huge off-panel dashed segment finishes cleanly without hanging/OOM.
    huge_tbl = gg.table([("x", Column.Num([0.0, 1.0e10]?)), ("y", Column.Num([0.0, 1.0]?))]?)?
    p_dash = gg.ggplot(huge_tbl, gg.aes("x", "y"), [
        gg.geom_line(linetype=gg.Linetype.Dashed),
        gg.coord_cartesian(xlim=(0.0, 10.0), ylim=(0.0, 2.0)),
    ]?)?
    mut o_dash = std.io.cursor(std.bytes.empty()?)
    drop(p_dash.write_png(&mut o_dash, width=4.0, height=3.0, dpi=72.0)?)
    img_dash = std.image.decode(&o_dash.data, &std.image.limits())?
    print(img_dash.width() == 288 and img_dash.height() == 216)?

    # Boxplot PNG with Linetype.Blank & alpha=0.25 renders filled box without median bar (pure fill colour in middle).
    bp_tbl = gg.table([
        ("g", Column.Text(["A", "A", "A", "A", "A", "A"]?)),
        ("y", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0, 20.0]?)),
    ]?)?
    p_bp = gg.ggplot(bp_tbl, gg.aes("g", "y"), [
        gg.geom_boxplot(fill="#ff0000", colour="#0000ff", linetype=gg.Linetype.Blank, alpha=0.25, outlier_alpha=1.0),
    ]?)?
    mut o_bp = std.io.cursor(std.bytes.empty()?)
    drop(p_bp.write_png(&mut o_bp, width=4.0, height=3.0, dpi=72.0)?)
    img_bp = std.image.decode(&o_bp.data, &std.image.limits())?
    # Verify NO pure blue (#0000ff) border/median pixels were drawn since linetype=Blank (only red fill + outlier).
    mut blue_px = 0
    for y in range(0, img_bp.height()):
        for x in range(0, img_bp.width()):
            r = img_bp.get(x, y, 0)?
            g = img_bp.get(x, y, 1)?
            b = img_bp.get(x, y, 2)?
            if b > 200u8 and r < 40u8 and g < 40u8:
                unchecked:
                    blue_px += 1
    # Only the single outlier circle at y=20 is blue (~20-40 px), NOT a ~100+ px wide box+median+whisker.
    print(blue_px > 0 and blue_px < 80)?
    Ok(())
"##
    ));
    assert_eq!(
        out.trim(),
        "True\ndate_rev_rejected\ndensity_conflict\nbw_cap\nadjust_cap\nmult_cap\nTrue\nTrue\nTrue\nTrue"
    );

    // 2. geom_density under scale_y_log10() and positive scale_y_continuous(limits=(0.05, 1.0)) retains curves.
    let svg_dlog = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 2.5, 3.0, 4.0]?))]?)?
p = gg.ggplot(data, gg.aes("x"), [gg.geom_density(fill="steelblue"), gg.scale_y_log10()]?)?
"#,
    );
    assert_valid_svg(&svg_dlog);
    assert!(
        geom_section(&svg_dlog, "density").contains("<polygon ")
            && geom_section(&svg_dlog, "density").contains("<polyline "),
        "density under scale_y_log10 must render filled curve"
    );

    let svg_dlim = render(
        r#"
data = gg.table([("x", Column.Num([1.0, 2.0, 2.5, 3.0, 4.0]?))]?)?
p = gg.ggplot(data, gg.aes("x"), [gg.geom_density(fill="steelblue"), gg.scale_y_continuous(limits=(0.05, 1.0))]?)?
"#,
    );
    assert_valid_svg(&svg_dlim);
    assert!(
        geom_section(&svg_dlim, "density").contains("<polygon ")
            && geom_section(&svg_dlim, "density").contains("<polyline "),
        "density under positive y limits must render filled curve"
    );

    // 3. stat_summary(size=10.0, linewidth=1e-310) has finite radius, and continuous x + explicit group connects lines.
    let svg_sum_fin = render(
        r#"
data = gg.table([("x", Column.Text(["a", "a"]?)), ("y", Column.Num([1.0, 2.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [gg.stat_summary(size=10.0, linewidth=1.0e-310)]?)?
"#,
    );
    assert_valid_svg(&svg_sum_fin);
    assert!(!svg_sum_fin.contains("inf"), "{svg_sum_fin}");

    let svg_sum_line = render(
        r#"
data = gg.table([
    ("t", Column.Num([1.0, 1.0, 2.0, 2.0, 3.0, 3.0]?)),
    ("y", Column.Num([1.0, 3.0, 2.0, 4.0, 5.0, 7.0]?)),
    ("arm", Column.Text(["A", "A", "A", "A", "A", "A"]?)),
]?)?
p = gg.ggplot(data, gg.aes("t", "y", group="arm"), [gg.stat_summary(geom=gg.SummaryGeom.Line)]?)?
"#,
    );
    assert_valid_svg(&svg_sum_line);
    assert_eq!(
        geom_section(&svg_sum_line, "summary")
            .matches("<line ")
            .count(),
        2,
        "continuous x + explicit group stat_summary(Line) must connect t=1->2->3"
    );

    // 4. geom_violin default centers single-group violins squarely on their x ticks.
    let svg_vc = render(
        r#"
data = gg.table([
    ("g", Column.Text(["A", "A", "A", "B", "B", "B"]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]?)),
]?)?
p = gg.ggplot(data, gg.aes("g", "y", fill="g"), [gg.geom_violin()]?)?
"#,
    );
    assert_valid_svg(&svg_vc);
    let tick_a_x = parse_attr(
        svg_vc.lines().find(|l| l.contains(">A</text>")).unwrap(),
        "x",
    );
    let vpoly = geom_section(&svg_vc, "violin")
        .split("<polygon ")
        .nth(1)
        .unwrap();
    let vpts = parse_points_attr(vpoly);
    let min_vx = vpts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let max_vx = vpts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let mid_vx = 0.5 * (min_vx + max_vx);
    assert!(
        (mid_vx - tick_a_x).abs() < 1.0,
        "violin A center ({mid_vx}) drifted off tick A ({tick_a_x})"
    );

    // 5. geom_pointrange with vertical jitter keeps point strictly inside its vertical segment.
    let svg_prj = render(
        r#"
data = gg.table([
    ("x", Column.Text(["a", "a", "a"]?)),
    ("y", Column.Num([5.0, 5.0, 5.0]?)),
    ("lo", Column.Num([4.9, 4.9, 4.9]?)),
    ("hi", Column.Num([5.1, 5.1, 5.1]?)),
]?)?
p = gg.ggplot(data, gg.aes("x", "y", ymin="lo", ymax="hi"), [
    gg.geom_pointrange(position=gg.position_jitter(width=0.2, height=0.5, seed=7u64)),
]?)?
"#,
    );
    assert_valid_svg(&svg_prj);
    let pr_sec = geom_section(&svg_prj, "pointrange");
    let lines: Vec<_> = pr_sec.lines().filter(|l| l.contains("<line ")).collect();
    let circles: Vec<_> = pr_sec.lines().filter(|l| l.contains("<circle ")).collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(circles.len(), 3);
    for (ln, ci) in lines.iter().zip(circles.iter()) {
        let y1 = parse_attr(ln, "y1");
        let y2 = parse_attr(ln, "y2");
        let cy = parse_attr(ci, "cy");
        assert!(
            cy >= y1.min(y2) - 0.5 && cy <= y1.max(y2) + 0.5,
            "jittered pointrange circle cy={cy} detached from segment [{y1}, {y2}]"
        );
    }

    // 6. geom_label(hjust=0.0, vjust=0.0) box left edge == px and bottom edge == py (SVG/PNG parity).
    let svg_lbl0 = render(
        r#"
data = gg.table([("x", Column.Num([5.0]?)), ("y", Column.Num([5.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(),
    gg.geom_label(label="Tag", hjust=0.0, vjust=0.0),
    gg.coord_cartesian(xlim=(0.0, 10.0), ylim=(0.0, 10.0), expand=False),
]?)?
"#,
    );
    assert_valid_svg(&svg_lbl0);
    let pt_tag = geom_section(&svg_lbl0, "point")
        .lines()
        .find(|l| l.contains("<circle "))
        .unwrap();
    let px = parse_attr(pt_tag, "cx");
    let py = parse_attr(pt_tag, "cy");
    let lbl_rect = geom_section(&svg_lbl0, "label")
        .lines()
        .find(|l| l.contains("<rect "))
        .unwrap();
    let bx = parse_attr(lbl_rect, "x");
    let by = parse_attr(lbl_rect, "y");
    let bh = parse_attr(lbl_rect, "height");
    assert!((bx - px).abs() < 0.2, "hjust=0 label bx={bx} != px={px}");
    assert!(
        ((by + bh) - py).abs() < 0.2,
        "vjust=0 label bottom={} != py={py}",
        by + bh
    );

    // 7. SVG/PNG parity for mapped alpha stroke-opacity on label, violin, col, summary(Col), and bar linetypes.
    let svg_stroke_op = render(
        r#"
d_lbl = gg.table([("x", Column.Text(["A"]?)), ("y", Column.Num([1.0]?)), ("t", Column.Text(["hi"]?)), ("a", Column.Num([0.25]?))]?)?
d_v = gg.table([
    ("g", Column.Text(["A", "A", "A", "A"]?)),
    ("y", Column.Num([1.0, 2.0, 3.0, 4.0]?)),
    ("a", Column.Num([0.25, 0.25, 0.25, 0.25]?)),
    ("lt", Column.Text(["dashed", "dashed", "dashed", "dashed"]?)),
]?)?
d_bar = gg.table([
    ("g", Column.Text(["A", "B"]?)),
    ("y", Column.Num([2.0, 3.0]?)),
    ("a", Column.Num([0.25, 0.5]?)),
    ("lt", Column.Text(["dashed", "blank"]?)),
]?)?
p = gg.ggplot(d_bar, gg.aes("g", "y", alpha="a", linetype="lt"), [
    gg.geom_col(colour="black"),
    gg.geom_violin(data=d_v.share(), mapping=gg.aes("g", "y", alpha="a"), inherit_aes=False),
    gg.stat_summary(data=d_v, mapping=gg.aes("g", "y", alpha="a", linetype="lt"), inherit_aes=False, geom=gg.SummaryGeom.Col, colour="black"),
    gg.geom_label(data=d_lbl, mapping=gg.aes("x", "y", label="t", alpha="a"), inherit_aes=False),
    gg.scale_alpha_identity(),
    gg.scale_linetype_identity(),
]?)?
"#,
    );
    assert_valid_svg(&svg_stroke_op);
    assert!(
        geom_section(&svg_stroke_op, "label").contains("stroke-opacity=\"0.25\""),
        "mapped alpha geom_label border must emit stroke-opacity"
    );
    assert!(
        geom_section(&svg_stroke_op, "violin").contains("stroke-opacity=\"0.25\""),
        "mapped alpha geom_violin outline must emit stroke-opacity"
    );
    let col_sec = geom_section(&svg_stroke_op, "col");
    assert!(
        col_sec.contains("stroke-opacity=\"0.25\"")
            && col_sec.contains("stroke-dasharray=")
            && col_sec.contains("stroke=\"none\""),
        "geom_col must honour stroke-opacity, dashed linetype, and blank linetype: {col_sec}"
    );
    let sum_col_sec = geom_section(&svg_stroke_op, "summary");
    assert!(
        sum_col_sec.contains("stroke-opacity=\"0.25\"")
            && sum_col_sec.contains("stroke-dasharray="),
        "stat_summary(Col) must honour stroke-opacity and linetype: {sum_col_sec}"
    );
}

// At 72 dpi SVG points and PNG pixels share a coordinate system. Sample inside
// the marks so edge antialiasing and two-decimal SVG rounding don't matter.
fn render_svg_and_png(body: &str) -> (String, impl Fn(f64, f64) -> [u8; 4]) {
    let source = format!(
        r#"import std.plot as gg
import std.io
import std.bytes
import std.image
import std.encoding
from std.plot import Column, PlotError
from std.bytes import BytesError
from std.image import ImageError
from std.encoding import EncodingError

def main() -> Result[(), AllocError | IoError | PlotError | BytesError | ImageError | EncodingError]:
{}
    mut svg = std.io.cursor(std.bytes.empty()?)
    drop(p.write_svg(&mut svg, width=4, height=3)?)
    print(svg.data.to_text()?)?
    mut png = std.io.cursor(std.bytes.empty()?)
    drop(p.write_png(&mut png, width=4, height=3, dpi=72)?)
    image = std.image.decode(&png.data, &std.image.limits())?
    print(std.encoding.hex_text(image.pixels())?)?
    Ok(())
"#,
        body.lines()
            .map(|line| format!("    {line}\n"))
            .collect::<String>()
    );
    let out = support::run_file_stdout(&source);
    let (svg, rgba) = out.rsplit_once('\n').unwrap();
    assert_eq!(rgba.len(), 288 * 216 * 8);
    let rgba = rgba.to_owned();
    (svg.to_owned(), move |x: f64, y: f64| {
        let start = (y as usize * 288 + x as usize) * 8;
        u32::from_str_radix(&rgba[start..start + 8], 16)
            .unwrap()
            .to_be_bytes()
    })
}

#[test]
fn signed_area_splits_at_interpolated_crossing_on_both_baselines() {
    // At x=1 A leaves the negative stack at 0 and joins the positive stack at 1.
    let (svg, pixel) = render_svg_and_png(
        r##"
data = gg.table([("x", Column.Num([0.0, 4.0, 0.0, 4.0]?)),
                 ("y", Column.Num([-1.0, 3.0, 1.0, 1.0]?)),
                 ("g", Column.Text(["A", "A", "B", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", fill="g"), [
    gg.geom_area(colour="black"),
    gg.scale_fill_manual({"A": "#FF0000", "B": "#0000FF"}?),
    gg.coord_cartesian(xlim=(0.0, 4.0), ylim=(-2.0, 5.0), expand=False),
    gg.theme_void(),
]?)?
"##,
    );
    let (l, t, w, h) = parse_clip_rect(&svg, "panel");
    let x = |v: f64| l + w * v / 4.;
    let y = |v: f64| t + h * (5. - v) / 7.;
    let area = geom_section(&svg, "area");
    assert_eq!(area.matches("<polygon ").count(), 3);
    let edges: Vec<_> = area
        .split("<polyline ")
        .skip(1)
        .map(parse_points_attr)
        .collect();
    for (edge, expected) in edges
        .iter()
        .take(2)
        .zip([[(0., -1.), (1., 0.)], [(1., 1.), (4., 4.)]])
    {
        assert_eq!(edge.len(), 2);
        for (&(px, py), (vx, vy)) in edge.iter().zip(expected) {
            assert!(
                (px - x(vx)).abs() < 0.03 && (py - y(vy)).abs() < 0.03,
                "{area}"
            );
        }
    }
    assert_eq!(edges.len(), 3);
    assert_eq!(pixel(x(0.25), y(-0.4)), [255, 0, 0, 255]);
    assert_eq!(pixel(x(0.9), y(-0.4))[3], 0);
    assert_eq!(pixel(x(1.), y(0.5)), [0, 0, 255, 255]);
}

#[test]
fn summary_columns_stack_group_means_and_scale_outlines() {
    let body = r##"
data = gg.table([("x", Column.Num([1.0, 1.0, 1.0]?)),
                 ("y", Column.Num([2.0, 4.0, 1.0]?)),
                 ("g", Column.Text(["A", "A", "B"]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y", fill="g"), [
    gg.stat_summary(geom=gg.SummaryGeom.Col, width=1, linewidth=5, position=gg.position_stack()),
    gg.scale_fill_manual({"A": "#FF0000", "B": "#0000FF"}?),
    gg.coord_cartesian(xlim=(0.0, 2.0), ylim=(0.0, 5.0), expand=False),
    gg.theme_void(),
]?)?
"##;
    let (svg, pixel) = render_svg_and_png(body);
    let (l, t, w, h) = parse_clip_rect(&svg, "panel");
    let cols = geom_section(&svg, "summary");
    let bars: Vec<_> = cols.split("<rect ").skip(1).collect();
    assert_eq!(bars.len(), 2);
    assert_eq!(parse_attr(bars[0], "stroke-width"), 14.17);
    assert!((parse_attr(bars[0], "y") - (t + h * 0.2)).abs() < 0.03);
    assert!((parse_attr(bars[0], "height") - h * 0.6).abs() < 0.03);
    assert_eq!(pixel(l + w / 2., t + h * 0.3), [255, 0, 0, 255]);
    assert_eq!(pixel(l + w / 2., t + h * 0.9), [0, 0, 255, 255]);
    assert_eq!(pixel(l + w / 4. + 4., t + h / 2.), [0, 0, 0, 255]);

    let flipped = body
        .replace("position_stack", "position_fill")
        .replace("coord_cartesian", "coord_flip")
        .replace("ylim=(0.0, 5.0)", "ylim=(0.0, 1.0)");
    let (svg, pixel) = render_svg_and_png(&flipped);
    let (l, t, w, h) = parse_clip_rect(&svg, "panel");
    let col = geom_section(&svg, "summary")
        .split("<rect ")
        .nth(1)
        .unwrap();
    assert!((parse_attr(col, "x") - (l + w * 0.25)).abs() < 0.03);
    assert!((parse_attr(col, "width") - w * 0.75).abs() < 0.03);
    assert_eq!(pixel(l + w * 0.125, t + h / 2.), [0, 0, 255, 255]);
    assert_eq!(pixel(l + w * 0.6, t + h / 2.), [255, 0, 0, 255]);
}

#[test]
fn point_alpha_accumulates_per_marker_in_svg_and_png() {
    let (svg, pixel) = render_svg_and_png(
        r#"
data = gg.table([("x", Column.Num([1.0, 1.0, 2.0]?)), ("y", Column.Num([1.0, 1.0, 1.0]?))]?)?
p = gg.ggplot(data, gg.aes("x", "y"), [
    gg.geom_point(alpha=0.5, size=6),
    gg.coord_cartesian(xlim=(0.0, 3.0), ylim=(0.0, 2.0), expand=False),
    gg.theme_void(),
]?)?
"#,
    );
    let points = geom_section(&svg, "point");
    assert_eq!(parse_attr(points, "opacity"), 1.);
    let circles: Vec<_> = points
        .split("<circle ")
        .skip(1)
        .map(|s| s.split("/>").next().unwrap())
        .collect();
    assert_eq!(circles.len(), 3);
    for (circle, alpha) in circles.iter().zip([192, 192, 128]) {
        assert_eq!(parse_attr(circle, "opacity"), 0.5);
        assert_eq!(
            pixel(parse_attr(circle, "cx"), parse_attr(circle, "cy"))[3],
            alpha
        );
    }
}

fn run_plot_with_header(header: &str, body: &str) -> String {
    let dedented = body
        .lines()
        .map(|line| line.strip_prefix("    ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    support::run_file_stdout(&program_with(header, &dedented))
}

#[test]
fn records_serial_class_and_plot_match_rows() {
    let output = run_plot_with_header(
        r#"
@serial
@copy
enum Species:
    Setosa
    Versicolor
    Virginica

@serial
class Sample:
    @serial.name("sample_name")
    name: str
    wt: f64
    mpg: f32
    cyl: i64
    gears: u16
    auto: bool
    species: Species
    _secret: i32
"#,
        r#"
    samples = [
        Sample("Mazda", 2.62, 21.0f32, 6, 4u16, False, Species.Setosa, 10i32),
        Sample("Datsun", 2.32, 22.8f32, 4, 4u16, True, Species.Versicolor, 20i32),
        Sample("Hornet", 3.44, 18.7f32, 8, 3u16, True, Species.Virginica, 30i32),
    ]?
    from_records = gg.records(&samples)?
    print(from_records.height(), from_records.names()?)?

    from_rows = gg.rows(&samples, [
        gg.num("wt", def(s: &Sample) -> f64: s.wt)?,
        gg.num("mpg", def(s: &Sample) -> f64: f64(s.mpg))?,
        gg.integer("cyl", def(s: &Sample) -> i64: s.cyl)?,
    ]?)?

    p1 = gg.ggplot(from_records.share(), gg.aes("wt", "mpg", colour=gg.factor("cyl")), [
        gg.geom_point(size=2),
        gg.geom_smooth(method=gg.Smooth.Lm, colour="grey30"),
        gg.labs(title="Cars", colour="Cylinders"),
    ]?)?
    p2 = gg.ggplot(from_rows, gg.aes("wt", "mpg", colour=gg.factor("cyl")), [
        gg.geom_point(size=2),
        gg.geom_smooth(method=gg.Smooth.Lm, colour="grey30"),
        gg.labs(title="Cars", colour="Cylinders"),
    ]?)?
    mut c1 = std.io.cursor(std.bytes.empty()?)
    mut c2 = std.io.cursor(std.bytes.empty()?)
    n1 = p1.write_svg(&mut c1)?
    n2 = p2.write_svg(&mut c2)?
    print(c1.data.to_text()? == c2.data.to_text()?, n1 == n2)?

    # Verify unit-enum text column, boolean column, and sub-slice borrowing.
    p3 = gg.ggplot(from_records, gg.aes("species", "wt", fill="auto"), [
        gg.geom_col(position=gg.position_dodge()),
    ]?)?
    mut c3 = std.io.cursor(std.bytes.empty()?)
    _ = p3.write_svg(&mut c3)?
    svg3 = c3.data.to_text()?
    print("Setosa" in svg3, "TRUE" in svg3, "FALSE" in svg3)?

    sub = gg.records(&samples[1:3])?
    print(sub.height())?
"#,
    );
    assert_eq!(
        output.trim(),
        "3 [\"sample_name\", \"wt\", \"mpg\", \"cyl\", \"gears\", \"auto\", \"species\", \"_secret\"]\nTrue True\nTrue True True\n2"
    );
}

#[test]
fn records_optional_fields_and_maybe_columns() {
    let output = run_plot_with_header(
        r#"
@serial
class Obs:
    x: f64
    y: Option[f64]
    cyl: Option[i64]
    tag: Option[str]
    ok: Option[bool]
    empty: Option[f64]
    boxed: Box[f64]
"#,
        r#"
    # Exercise both null-first backfill and value-first promotion.
    items = [
        Obs(1.0, Nothing, Some(4), Nothing, Some(True), Nothing, Box(10.0)?),
        Obs(2.0, Some(3.5), Nothing, Some("b"), Nothing, Nothing, Box(20.0)?),
        Obs(3.0, Some(5.0), Some(6), Some("a"), Some(False), Nothing, Box(30.0)?),
        Obs(4.0, Some(f64.NAN), Some(4), Some("b"), Some(True), Nothing, Box(40.0)?),
    ]?
    t = gg.records(&items)?
    print(t.height(), t.names()?)?

    # Plot nullable numeric + nullable integer factor + nullable bool facet.
    p = gg.ggplot(t.share(), gg.aes("x", "y", colour=gg.factor("cyl")), [
        gg.geom_point(),
        gg.facet_wrap("ok"),
    ]?)?
    mut cur = std.io.cursor(std.bytes.empty()?)
    notes = p.write_svg(&mut cur)?
    svg = cur.data.to_text()?
    print(len(notes) > 0, ">4<" in svg, ">6<" in svg, ">4.0<" not in svg)?

    # Plot nullable integer as continuous axis + boxed f64.
    p2 = gg.ggplot(t, gg.aes("cyl", "boxed"), [gg.geom_point()]?)?
    mut cur2 = std.io.cursor(std.bytes.empty()?)
    notes2 = p2.write_svg(&mut cur2)?
    print(len(notes2) > 0)?

    # Direct Column.MaybeInt and Column.MaybeBool via table().
    manual = gg.table([
        ("k", Column.MaybeInt([Some(2), Nothing, Some(10)]?)),
        ("f", Column.MaybeBool([Some(True), Some(False), Nothing]?)),
        ("v", Column.Num([1.0, 2.0, 3.0]?)),
    ]?)?
    pm = gg.ggplot(manual, gg.aes("k", "v", colour="f"), [gg.geom_point()]?)?
    mut cur3 = std.io.cursor(std.bytes.empty()?)
    _ = pm.write_svg(&mut cur3)?
    svg3 = cur3.data.to_text()?
    print("TRUE" in svg3, "FALSE" in svg3)?
"#,
    );
    assert_eq!(
        output.trim(),
        "4 [\"x\", \"y\", \"cyl\", \"tag\", \"ok\", \"empty\", \"boxed\"]\nTrue True True True\nTrue\nTrue True"
    );
}

#[test]
fn records_fields_filter_skips_nested_and_preserves_order() {
    let output = run_plot_with_header(
        r#"
@serial
class Meta:
    source: str
    nested: list[i64]

@serial
enum Mode:
    Idle
    Value(i64)
    Pair(str, i64)

@serial
class Order:
    id: i64
    amount: f64
    region: str
    meta: Meta
    tags: list[str]
    counts: dict[str, i64]
    coords: (f64, f64)
    mode: Mode
"#,
        r#"
    orders = [
        Order(1, 12.5, "North", Meta("web", [1, 2]?), ["a", "b"]?, {"k": 1}?, (1.0, 2.0), Mode.Value(7)),
        Order(2, 18.0, "South", Meta("api", [3]?), []?, {"k": 2, "m": 3}?, (3.0, 4.0), Mode.Pair("p", 9)),
        Order(3, 9.5, "North", Meta("pos", []?), ["c"]?, {}?, (5.0, 6.0), Mode.Idle),
    ]?
    t = gg.records(&orders, fields=["region", "amount"]?)?
    print(t.height(), t.names()?)?

    p = gg.ggplot(t, gg.aes("region", "amount"), [gg.geom_col()]?)?
    mut cur = std.io.cursor(std.bytes.empty()?)
    _ = p.write_svg(&mut cur)?
    svg = cur.data.to_text()?
    print("North" in svg, "South" in svg)?

    # Explicit empty fields list produces an empty table while validating records.
    empty_sel = gg.records(&orders, fields=[]?)?
    print(empty_sel.height(), empty_sel.names()?)?

    # Empty input slice produces an empty table.
    no_orders: list[Order] = []?
    empty_in = gg.records(&no_orders)?
    empty_in_f = gg.records(&no_orders, fields=["amount"]?)?
    print(empty_in.height(), empty_in.names()?, empty_in_f.height(), empty_in_f.names()?)?
"#,
    );
    assert_eq!(
        output.trim(),
        "3 [\"region\", \"amount\"]\nTrue True\n0 []\n0 [] 0 []"
    );
}

#[test]
fn records_rejects_nested_and_invalid_inputs_with_paths() {
    let output = run_plot_with_header(
        r#"
@serial
class Meta:
    source: str

@serial
enum Mode:
    Idle
    Value(i64)

@serial
class WithMeta:
    x: f64
    meta: Meta

@serial
class WithList:
    x: f64
    tags: list[str]

@serial
class WithSet:
    x: f64
    ids: set[i64]

@serial
class WithTuple:
    x: f64
    pair: (i64, i64)

@serial
class WithDict:
    x: f64
    extra: dict[str, f64]

@serial
class WithMode:
    x: f64
    mode: Mode

@serial
class WithBigU64:
    x: f64
    big: u64
"#,
        r#"
    wm = [WithMeta(1.0, Meta("a"))]?
    match gg.records(&wm):
        case Err(PlotError.WrongKind(msg)):
            print("meta", "record[0].meta" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&wm, fields=["meta"]?):
        case Err(PlotError.WrongKind(msg)):
            print("meta_sel", "record[0].meta" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    wl = [WithList(1.0, ["a"]?)]?
    match gg.records(&wl):
        case Err(PlotError.WrongKind(msg)):
            print("list", "record[0].tags" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    mut s = set[i64]()?
    s.add(1)?
    ws = [WithSet(1.0, s)]?
    match gg.records(&ws):
        case Err(PlotError.WrongKind(msg)):
            print("set", "record[0].ids" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    wt = [WithTuple(1.0, (1, 2))]?
    match gg.records(&wt):
        case Err(PlotError.WrongKind(msg)):
            print("tuple", "record[0].pair" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    wd = [WithDict(1.0, {"a": 1.0}?)]?
    match gg.records(&wd):
        case Err(PlotError.WrongKind(msg)):
            print("dict", "record[0].extra" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    wmode = [WithMode(1.0, Mode.Idle), WithMode(2.0, Mode.Value(5))]?
    match gg.records(&wmode):
        case Err(PlotError.WrongKind(msg)):
            print("enum_payload", "record[1].mode" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    wbig = [WithBigU64(1.0, 10u64), WithBigU64(2.0, 9223372036854775808u64)]?
    match gg.records(&wbig):
        case Err(PlotError.InvalidSetting(msg)):
            print("u64", "record[1].big" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    scalars = [1, 2]?
    match gg.records(&scalars):
        case Err(PlotError.WrongKind(msg)):
            print("scalar", "record[0]" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    arrays = [[1]?]?
    match gg.records(&arrays):
        case Err(PlotError.WrongKind(msg)):
            print("array", "record[0]" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    enums_unit = [Mode.Idle]?
    match gg.records(&enums_unit):
        case Err(PlotError.WrongKind(msg)):
            print("unit_enum", "record[0]" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    enums_pay = [Mode.Value(1)]?
    match gg.records(&enums_pay):
        case Err(PlotError.WrongKind(msg)):
            print("pay_enum", "record[0]" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    dicts = [{"x": 1.0}?]?
    match gg.records(&dicts):
        case Err(PlotError.WrongKind(msg)):
            print("top_dict", "record[0]" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&wm, fields=["x", "mtea"]?):
        case Err(PlotError.UnknownColumn(msg)):
            print("unknown", "mtea" in msg, "did you mean \"meta\"" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&wm, fields=["x", "x"]?):
        case Err(PlotError.DuplicateColumn(msg)):
            print("dup_field", msg == "x")?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&wm, fields=[""]?):
        case Err(PlotError.InvalidSetting(msg)):
            print("empty_field", "empty" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?
"#,
    );
    assert_eq!(
        output.trim(),
        "meta True\nmeta_sel True\nlist True\nset True\ntuple True\ndict True\nenum_payload True\nu64 True\nscalar True\narray True\nunit_enum True\npay_enum True\ntop_dict True\nunknown True True\ndup_field True\nempty_field True"
    );
}

#[test]
fn records_handwritten_encode_edge_cases() {
    let output = run_plot_with_header(
        r#"
import std.serial

class Reordered:
    mode: i64

    def __encode__[E, S: std.serial.Encoder[E]](self, out: &mut S) -> Result[(), std.serial.SerialError[E]]:
        std.serial.wrap(out.start_object())?
        if self.mode == 0:
            std.serial.at(std.serial.wrap(out.field("x")), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.integer(1)), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.field("y")), std.serial.Step.Field("y"))?
            std.serial.at(std.serial.wrap(out.decimal(2.5)), std.serial.Step.Field("y"))?
        else:
            std.serial.at(std.serial.wrap(out.field("y")), std.serial.Step.Field("y"))?
            std.serial.at(std.serial.wrap(out.integer(4)), std.serial.Step.Field("y"))?
            std.serial.at(std.serial.wrap(out.field("x")), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.decimal(3.5)), std.serial.Step.Field("x"))?
        std.serial.wrap(out.end_object())

class BadSchema:
    mode: i64

    def __encode__[E, S: std.serial.Encoder[E]](self, out: &mut S) -> Result[(), std.serial.SerialError[E]]:
        if self.mode == 5:
            return Ok(())
        std.serial.wrap(out.start_object())?
        if self.mode == 0:
            std.serial.at(std.serial.wrap(out.field("x")), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.integer(1)), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.field("y")), std.serial.Step.Field("y"))?
            std.serial.at(std.serial.wrap(out.integer(2)), std.serial.Step.Field("y"))?
        elif self.mode == 1:
            # Type mismatch on x
            std.serial.at(std.serial.wrap(out.field("x")), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.text("bad")), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.field("y")), std.serial.Step.Field("y"))?
            std.serial.at(std.serial.wrap(out.integer(2)), std.serial.Step.Field("y"))?
        elif self.mode == 2:
            # Duplicate field in one row
            std.serial.at(std.serial.wrap(out.field("x")), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.integer(1)), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.field("x")), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.integer(2)), std.serial.Step.Field("x"))?
        elif self.mode == 3:
            # Missing field y on row 1
            std.serial.at(std.serial.wrap(out.field("x")), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.integer(1)), std.serial.Step.Field("x"))?
        elif self.mode == 4:
            # Extra field z on row 1
            std.serial.at(std.serial.wrap(out.field("x")), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.integer(1)), std.serial.Step.Field("x"))?
            std.serial.at(std.serial.wrap(out.field("y")), std.serial.Step.Field("y"))?
            std.serial.at(std.serial.wrap(out.integer(2)), std.serial.Step.Field("y"))?
            std.serial.at(std.serial.wrap(out.field("z")), std.serial.Step.Field("z"))?
            std.serial.at(std.serial.wrap(out.integer(3)), std.serial.Step.Field("z"))?
        elif self.mode == 6:
            # Empty field name
            std.serial.at(std.serial.wrap(out.field("")), std.serial.Step.Field(""))?
            std.serial.at(std.serial.wrap(out.integer(1)), std.serial.Step.Field(""))?
        std.serial.wrap(out.end_object())
"#,
        r#"
    reord = [Reordered(0), Reordered(1)]?
    t = gg.records(&reord)?
    reord_h = t.height()
    reord_names = t.names()?
    pr = gg.ggplot(t, gg.aes("x", "y"), [
        gg.geom_point(),
        gg.coord_cartesian(xlim=(0.0, 5.0), ylim=(0.0, 5.0), expand=False),
    ]?)?
    mut c_r = std.io.cursor(std.bytes.empty()?)
    drop(pr.write_svg(&mut c_r)?)
    print("reord", reord_h, reord_names, c_r.data.to_text()?.count("<circle ") == 2)?

    match gg.records(&[BadSchema(0), BadSchema(1)]?):
        case Err(PlotError.WrongKind(msg)):
            print("kind", "record[1].x" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[BadSchema(2)]?):
        case Err(PlotError.DuplicateColumn(msg)):
            print("dup", "record[0].x" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[BadSchema(0), BadSchema(3)]?):
        case Err(PlotError.ShapeMismatch(msg)):
            print("missing", "record[1]" in msg, "y" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[BadSchema(0), BadSchema(4)]?):
        case Err(PlotError.ShapeMismatch(msg)):
            print("extra", "record[1].z" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[BadSchema(5)]?):
        case Err(PlotError.WrongKind(msg)):
            print("noop", "record[0]" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[BadSchema(6)]?):
        case Err(PlotError.InvalidSetting(msg)):
            print("empty_name", "record[0]" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?
"#,
    );
    assert_eq!(
        output.trim(),
        "reord 2 [\"x\", \"y\"] True\nkind True\ndup True\nmissing True True\nextra True\nnoop True\nempty_name True"
    );
}

#[test]
fn records_maybe_columns_scales_facets_geoms_and_promotions() {
    let output = run_plot_with_header(
        r#"
import std.serial

@serial
class NullableMix:
    # Null-first int & bool, value-first num & text, all-nothing.
    n_int: Option[i64]
    n_bool: Option[bool]
    v_num: Option[f64]
    v_text: Option[str]
    all_null: Option[f64]
    x: f64

class PromoRow:
    step: i64

    def __encode__[E, S: std.serial.Encoder[E]](self, out: &mut S) -> Result[(), std.serial.SerialError[E]]:
        std.serial.wrap(out.start_object())?
        std.serial.at(std.serial.wrap(out.field("mi_to_mn")), std.serial.Step.Field("mi_to_mn"))?
        if self.step == 0:
            std.serial.at(std.serial.wrap(out.integer(1)), std.serial.Step.Field("mi_to_mn"))?
        elif self.step == 1:
            std.serial.at(std.serial.wrap(out.null()), std.serial.Step.Field("mi_to_mn"))?
        else:
            std.serial.at(std.serial.wrap(out.decimal(3.5)), std.serial.Step.Field("mi_to_mn"))?
        std.serial.at(std.serial.wrap(out.field("mn_to_mi")), std.serial.Step.Field("mn_to_mi"))?
        if self.step == 0:
            std.serial.at(std.serial.wrap(out.decimal(1.5)), std.serial.Step.Field("mn_to_mi"))?
        elif self.step == 1:
            std.serial.at(std.serial.wrap(out.null()), std.serial.Step.Field("mn_to_mi"))?
        else:
            std.serial.at(std.serial.wrap(out.integer(4)), std.serial.Step.Field("mn_to_mi"))?
        std.serial.wrap(out.end_object())
"#,
        r#"
    rows = [
        NullableMix(Nothing, Nothing, Some(10.0), Some("alpha"), Nothing, 1.0),
        NullableMix(Some(10), Some(True), Nothing, Nothing, Nothing, 2.0),
        NullableMix(Some(2), Some(False), Some(30.0), Some("beta"), Nothing, 3.0),
        NullableMix(Some(10), Some(True), Some(20.0), Some("alpha"), Nothing, 4.0),
    ]?
    t = gg.records(&rows)?

    # Numeric factor ordering on MaybeInt: "2" must appear before "10" (not lexical "10" < "2"),
    # and multi-layer merge with Column.Int preserves numeric order.
    extra = gg.table([
        ("x", Column.Num([5.0]?)),
        ("v_num", Column.Num([25.0]?)),
        ("n_int", Column.Int([100]?)),
    ]?)?
    p_fac = gg.ggplot(t.share(), gg.aes("x", "v_num", colour=gg.factor("n_int")), [
        gg.geom_point(),
        gg.geom_point(data=extra),
    ]?)?
    mut c_fac = std.io.cursor(std.bytes.empty()?)
    drop(p_fac.write_svg(&mut c_fac)?)
    svg_fac = c_fac.data.to_text()?
    leg_at = svg_fac.find(">n_int<").unwrap_or(-1)
    leg = svg_fac[leg_at:]? if leg_at >= 0 else ""
    pos2 = leg.find(">2<").unwrap_or(-1)
    pos10 = leg.find(">10<").unwrap_or(-1)
    pos100 = leg.find(">100<").unwrap_or(-1)
    print("fac_order", leg_at >= 0 and pos2 >= 0 and pos2 < pos10 and pos10 < pos100)?

    # MaybeBool in facet_wrap and facet_grid renders TRUE, FALSE, and (missing) strips.
    p_fw = gg.ggplot(t.share(), gg.aes("x", "v_num"), [
        gg.geom_point(),
        gg.facet_wrap("n_bool"),
    ]?)?
    mut c_fw = std.io.cursor(std.bytes.empty()?)
    drop(p_fw.write_svg(&mut c_fw, width=10.0, height=6.0)?)
    svg_fw = c_fw.data.to_text()?
    print("facet_wrap", "TRUE" in svg_fw, "FALSE" in svg_fw, "(missing)" in svg_fw)?

    p_fg = gg.ggplot(t.share(), gg.aes("x", "v_num"), [
        gg.geom_point(),
        gg.facet_grid(cols="n_bool"),
    ]?)?
    mut c_fg = std.io.cursor(std.bytes.empty()?)
    drop(p_fg.write_svg(&mut c_fg, width=10.0, height=5.0)?)
    svg_fg = c_fg.data.to_text()?
    print("facet_grid", "TRUE" in svg_fg, "FALSE" in svg_fg, "(missing)" in svg_fg)?

    # MaybeInt on scale_x_log10 and geom_boxplot; MaybeBool on geom_bar.
    p_log = gg.ggplot(t.share(), gg.aes("n_int", "x"), [
        gg.geom_point(),
        gg.scale_x_log10(breaks=Some([2.0, 5.0, 10.0]?)),
    ]?)?
    mut c_log = std.io.cursor(std.bytes.empty()?)
    notes_log = p_log.write_svg(&mut c_log)?
    print("log10", len(notes_log) > 0, "<circle " in c_log.data.to_text()?)?

    p_box = gg.ggplot(t.share(), gg.aes("v_text", "n_int"), [gg.geom_boxplot()]?)?
    mut c_box = std.io.cursor(std.bytes.empty()?)
    drop(p_box.write_svg(&mut c_box)?)
    svg_box = c_box.data.to_text()?
    print("boxplot", "alpha" in svg_box, "beta" in svg_box)?

    p_bar = gg.ggplot(t.share(), gg.aes("n_bool"), [gg.geom_bar()]?)?
    mut c_bar = std.io.cursor(std.bytes.empty()?)
    drop(p_bar.write_svg(&mut c_bar)?)
    svg_bar = c_bar.data.to_text()?
    print("bar", "TRUE" in svg_bar, "FALSE" in svg_bar)?

    # MaybeBool rejected on continuous scale and continuous aesthetics.
    match gg.ggplot(t.share(), gg.aes("n_bool", "x"), [gg.geom_point(), gg.scale_x_continuous()]?):
        case Err(PlotError.WrongKind(_)):
            print("bool_cont_scale", True)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?
    match gg.ggplot(t.share(), gg.aes("x", "x", size="n_bool"), [gg.geom_point()]?):
        case Err(PlotError.WrongKind(_)):
            print("bool_size", True)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?
    match gg.ggplot(t.share(), gg.aes("x", "x", alpha="n_bool"), [gg.geom_point()]?):
        case Err(PlotError.WrongKind(_)):
            print("bool_alpha", True)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    # All-Nothing column becomes continuous MaybeNum and drops rows with a note.
    p_null = gg.ggplot(t, gg.aes("x", "all_null"), [gg.geom_point()]?)?
    mut c_null = std.io.cursor(std.bytes.empty()?)
    notes_null = p_null.write_svg(&mut c_null)?
    print("all_null", len(notes_null) > 0, "<circle " not in c_null.data.to_text()?)?

    # MaybeInt -> MaybeNum and MaybeNum -> MaybeInt promotions drop row 1 and plot 2 valid points.
    promo = [PromoRow(0), PromoRow(1), PromoRow(2)]?
    tp = gg.records(&promo)?
    pp = gg.ggplot(tp, gg.aes("mi_to_mn", "mn_to_mi"), [
        gg.geom_point(),
        gg.coord_cartesian(xlim=(0.0, 4.0), ylim=(0.0, 5.0), expand=False),
    ]?)?
    mut c_p = std.io.cursor(std.bytes.empty()?)
    notes_p = pp.write_svg(&mut c_p)?
    svg_p = c_p.data.to_text()?
    # 2 valid points (1.0, 1.5) and (3.5, 4.0); row 1 dropped as missing.
    print("promo", len(notes_p) > 0, svg_p.count("<circle ") == 2)?
"#,
    );
    assert_eq!(
        output.trim(),
        "fac_order True\nfacet_wrap True True True\nfacet_grid True True True\nlog10 True True\nboxplot True True\nbar True True\nbool_cont_scale True\nbool_size True\nbool_alpha True\nall_null True True\npromo True True"
    );
}

#[test]
fn records_poisoning_limits_boundaries_and_bytes() {
    let output = run_plot_with_header(
        r#"
import std.serial

class SwallowsErr:
    row: i64
    retry: bool

    def __encode__[E, S: std.serial.Encoder[E]](self, out: &mut S) -> Result[(), std.serial.SerialError[E]]:
        std.serial.wrap(out.start_object())?
        std.serial.wrap(out.field("x"))?
        if self.row == 0:
            std.serial.wrap(out.integer(10))?
        else:
            _ = out.text("bad")
            if self.retry:
                std.serial.wrap(out.integer(20))?
            else:
                return Ok(())
        std.serial.wrap(out.end_object())

class DeepSkip:
    depth: i64
    as_object: bool

    def __encode__[E, S: std.serial.Encoder[E]](self, out: &mut S) -> Result[(), std.serial.SerialError[E]]:
        std.serial.wrap(out.start_object())?
        std.serial.wrap(out.field("keep"))?
        std.serial.wrap(out.integer(1))?
        std.serial.wrap(out.field("deep"))?
        for _ in range(self.depth):
            if self.as_object:
                std.serial.wrap(out.start_object())?
                std.serial.wrap(out.field("n"))?
            else:
                std.serial.wrap(out.start_array())?
        std.serial.wrap(out.integer(0))?
        for _ in range(self.depth):
            if self.as_object:
                std.serial.wrap(out.end_object())?
            else:
                std.serial.wrap(out.end_array())?
        std.serial.wrap(out.end_object())

class WideRecord:
    count: i64

    def __encode__[E, S: std.serial.Encoder[E]](self, out: &mut S) -> Result[(), std.serial.SerialError[E]]:
        std.serial.wrap(out.start_object())?
        for i in range(self.count):
            name = match f"f{i}":
                case Ok(s):
                    s
                case Err(e):
                    return Err(std.serial.error(out.allocation(e)))
            std.serial.wrap(out.field(&name))?
            std.serial.wrap(out.integer(i))?
        std.serial.wrap(out.end_object())

class FaultEmitter:
    kind: i64

    def __encode__[E, S: std.serial.Encoder[E]](self, out: &mut S) -> Result[(), std.serial.SerialError[E]]:
        if self.kind == 0:
            return Err(std.serial.error(out.reject(std.serial.Fault.OutOfRange)))
        if self.kind == 1:
            return Err(std.serial.error(out.reject(std.serial.Fault.StackLimit)))
        Err(std.serial.error(out.reject(std.serial.Fault.Unrepresentable)))

class FilteredDrift:
    mode: i64

    def __encode__[E, S: std.serial.Encoder[E]](self, out: &mut S) -> Result[(), std.serial.SerialError[E]]:
        std.serial.wrap(out.start_object())?
        if self.mode == 0:
            std.serial.wrap(out.field("a"))?
            std.serial.wrap(out.integer(1))?
            std.serial.wrap(out.field("b"))?
            std.serial.wrap(out.integer(2))?
        elif self.mode == 1:
            std.serial.wrap(out.field("a"))?
            std.serial.wrap(out.integer(1))?
        else:
            std.serial.wrap(out.field("a"))?
            std.serial.wrap(out.integer(1))?
            std.serial.wrap(out.field("a"))?
            std.serial.wrap(out.integer(3))?
            std.serial.wrap(out.field("b"))?
            std.serial.wrap(out.integer(2))?
        std.serial.wrap(out.end_object())

@serial
class EmptyRecord:
    pass

@serial
class BoundaryRow:
    zero: u64
    max_ok: u64
    min_i64: i64
    huge: u64
    raw: std.bytes.Bytes

@serial
class Node:
    val: i64
    next: Option[Box[Node]]

@serial
class WithTree:
    x: f64
    tree: Node
"#,
        r#"
    # Sticky _failed poison prevents silent data loss when __encode__ swallows an Err.
    match gg.records(&[SwallowsErr(0, True), SwallowsErr(1, True)]?):
        case Err(PlotError.WrongKind(msg)):
            print("poison_retry", "already failed" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[SwallowsErr(0, False), SwallowsErr(1, False)]?):
        case Err(PlotError.WrongKind(msg)):
            print("poison_ok", "already failed" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    # Exact u64/i64 boundaries, skipping unselected u64.MAX, and Bytes base64 Text column.
    raw = std.bytes.from_bytes(b"hi")?
    brows = [BoundaryRow(0u64, 9223372036854775807u64, -9223372036854775807 - 1, 18446744073709551615u64, raw)]?
    tb = gg.records(&brows, fields=["zero", "max_ok", "min_i64", "raw"]?)?
    tb_h = tb.height()
    pb = gg.ggplot(tb, gg.aes("raw", "zero", colour=gg.factor("max_ok"), shape=gg.factor("min_i64")), [gg.geom_point()]?)?
    mut c_b = std.io.cursor(std.bytes.empty()?)
    drop(pb.write_svg(&mut c_b, width=9.0)?)
    svg_b = c_b.data.to_text()?
    print("bounds_bytes", tb_h == 1, "aGk=" in svg_b, "9223372036854775807" in svg_b, "-9223372036854775808" in svg_b)?

    # fields=[]? still rejects non-records; empty slice still validates fields.
    scalars = [1, 2]?
    match gg.records(&scalars, fields=[]?):
        case Err(PlotError.WrongKind(_)):
            print("empty_fields_scalar", True)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    dicts = [{"x": 1.0}?]?
    match gg.records(&dicts, fields=[]?):
        case Err(PlotError.WrongKind(_)):
            print("empty_fields_dict", True)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    # There is no key event to distinguish an empty dictionary from an empty class.
    empty_dicts = [dict[str, i64]()?]?
    if Err(PlotError.WrongKind(msg)) = gg.records(&empty_dicts):
        print("empty_dict", "record[0]" in msg)?
    if Err(PlotError.WrongKind(_)) = gg.records(&empty_dicts, fields=[]?):
        print("empty_dict_filtered")?

    empty_rows: list[BoundaryRow] = []?
    match gg.records(&empty_rows, fields=[""]?):
        case Err(PlotError.InvalidSetting(msg)):
            print("empty_slice_empty_name", "empty" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&empty_rows, fields=["a", "a"]?):
        case Err(PlotError.DuplicateColumn(msg)):
            print("empty_slice_dup", msg == "a")?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    # 0-field record with fields=["x"]? reports "record has no fields".
    empties = [EmptyRecord()]?
    print("empty_class", gg.records(&empties)?.height())?
    match gg.records(&empties, fields=["x"]?):
        case Err(PlotError.UnknownColumn(msg)):
            print("zero_fields", "record has no fields" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    # Filtered row-1 missing and duplicate field errors.
    match gg.records(&[FilteredDrift(0), FilteredDrift(1)]?, fields=["a", "b"]?):
        case Err(PlotError.ShapeMismatch(msg)):
            print("filt_missing", "record[1]" in msg and "b" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[FilteredDrift(0), FilteredDrift(2)]?, fields=["a", "b"]?):
        case Err(PlotError.DuplicateColumn(msg)):
            print("filt_dup", "record[1]" in msg and "a" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    # Projection skips values but validates the full top-level schema.
    if Err(PlotError.ShapeMismatch(msg)) = gg.records(&[FilteredDrift(0), FilteredDrift(1)]?, fields=["a"]?):
        print("skip_missing", "record[1]" in msg and "b" in msg)?
    if Err(PlotError.ShapeMismatch(msg)) = gg.records(&[FilteredDrift(1), FilteredDrift(0)]?, fields=[]?):
        print("skip_extra", "record[1]" in msg and "b" in msg)?
    if Err(PlotError.DuplicateColumn(msg)) = gg.records(&[FilteredDrift(0), FilteredDrift(2)]?, fields=["b"]?):
        print("skip_dup", "record[1]" in msg and "a" in msg)?
    if Err(PlotError.DuplicateColumn(_)) = gg.records(&[FilteredDrift(2)]?, fields=[]?):
        print("skip_dup_first")?

    # Skip nesting depth: 256 succeeds, 257 fails (arrays and objects).
    ok_arr = gg.records(&[DeepSkip(256, False)]?, fields=["keep"]?)?
    ok_obj = gg.records(&[DeepSkip(256, True)]?, fields=["keep"]?)?
    print("skip_256", ok_arr.height() == 1, ok_obj.height() == 1)?

    match gg.records(&[DeepSkip(257, False)]?, fields=["keep"]?):
        case Err(PlotError.InvalidSetting(msg)):
            print("skip_257_arr", "256" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[DeepSkip(257, True)]?, fields=["keep"]?):
        case Err(PlotError.InvalidSetting(msg)):
            print("skip_257_obj", "256" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    # Field count caps: 4096 succeeds and 4097 fails for both fields= and unfiltered records.
    mut exact_max = list[str]()?
    for i in range(4096):
        exact_max.append(f"f{i}"?)?
    ok_max_sel = gg.records(&[WideRecord(4096)]?, fields=exact_max)?
    ok_max_wide = gg.records(&[WideRecord(4096)]?)?
    print("cap_4096", ok_max_sel.height() == 1, len(ok_max_sel.names()?) == 4096, len(ok_max_wide.names()?) == 4096)?

    mut too_many = list[str]()?
    for i in range(4097):
        too_many.append(f"c{i}"?)?
    match gg.records(&empty_rows, fields=too_many):
        case Err(PlotError.InvalidSetting(msg)):
            print("cap_fields", "4096" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    projected = gg.records(&[WideRecord(4096), WideRecord(4096)]?, fields=["f4095"]?)?
    print("cap_projection", projected.height(), projected.names()?)?
    if Err(PlotError.InvalidSetting(msg)) = gg.records(&[WideRecord(4097)]?, fields=["f4096"]?):
        print("cap_filtered", "4096" in msg)?
    if Err(PlotError.InvalidSetting(msg)) = gg.records(&[WideRecord(4096), WideRecord(4097)]?, fields=[]?):
        print("cap_filtered_later", "record[1]" in msg and "4096" in msg)?

    match gg.records(&[WideRecord(4097)]?):
        case Err(PlotError.InvalidSetting(msg)):
            print("cap_wide", "4096" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    # RecordEncoder.reject mappings for Fault.OutOfRange, StackLimit, Unrepresentable.
    match gg.records(&[FaultEmitter(0)]?):
        case Err(PlotError.InvalidSetting(msg)):
            print("fault_range", "supported range" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[FaultEmitter(1)]?):
        case Err(PlotError.InvalidSetting(msg)):
            print("fault_stack", "stack limit" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    match gg.records(&[FaultEmitter(2)]?):
        case Err(PlotError.WrongKind(msg)):
            print("fault_unrep", "plot table" in msg)?
        case Ok(_):
            print("unexpected ok")?
        case Err(err):
            print("unexpected err", err)?

    # Recursive @serial type exercises std.serial stack budgeting with RecordEncoder.
    leaf = Node(1, Nothing)
    root = Node(2, Some(Box(leaf)?))
    trees = [WithTree(3.5, root)]?
    tt = gg.records(&trees, fields=["x"]?)?
    print("recursive", tt.height() == 1, tt.names()? == ["x"]?)?
"#,
    );
    assert_eq!(
        output.trim(),
        "poison_retry True\npoison_ok True\nbounds_bytes True True True True\nempty_fields_scalar True\nempty_fields_dict True\nempty_dict True\nempty_dict_filtered\nempty_slice_empty_name True\nempty_slice_dup True\nempty_class 0\nzero_fields True\nfilt_missing True\nfilt_dup True\nskip_missing True\nskip_extra True\nskip_dup True\nskip_dup_first\nskip_256 True True\nskip_257_arr True\nskip_257_obj True\ncap_4096 True True True\ncap_fields True\ncap_projection 2 [\"f4095\"]\ncap_filtered True\ncap_filtered_later True\ncap_wide True\nfault_range True\nfault_stack True\nfault_unrep True\nrecursive True True"
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn records_allocation_failure_preserves_retry() {
    let header = r#"
@serial
class Meta:
    tag: str
    xs: list[i64]

@serial
class RecItem:
    a: Option[i64]
    b: Option[f64]
    c: Option[str]
    d: Option[bool]
    empty: Option[f64]

@serial
class RecOrder:
    region: str
    amount: f64
    meta: Meta
"#;
    let mut body = String::from(
        r#"
items = [
    RecItem(Nothing, Some(1.0), Nothing, Some(True), Nothing),
    RecItem(Some(4), Nothing, Some("k"), Nothing, Nothing),
    RecItem(Some(6), Some(2.5), Some("m"), Some(False), Nothing),
]?
orders = [
    RecOrder("North", 10.0, Meta("w", [1, 2]?)),
    RecOrder("South", 20.0, Meta("a", [3]?)),
]?
"#,
    );
    let mut helpers = String::new();
    let budgets: Vec<_> = (0..64).step_by(4).chain([128, 256]).collect();
    for budget in &budgets {
        body.push_str(&format!("rec_check{budget}(&items, &orders)?\n"));
        helpers.push_str(&format!(
            r#"
def rec_check{budget}(items: &[RecItem], orders: &[RecOrder]) -> Result[(), AllocError | PlotError | BytesError | IoError]:
    print("__test_fail_allocations_after_{budget}__")?
    r1 = gg.records(items)
    print("__test_restore_allocations__")?
    match r1:
        case Ok(t):
            print("ok1", t.height())?
        case Err(PlotError.Allocation(AllocError.OutOfMemory)):
            print("oom1")?
        case Err(e):
            print("bad1", e)?

    sel = ["region", "amount"]?
    print("__test_fail_allocations_after_{budget}__")?
    r2 = gg.records(orders, fields=sel)
    print("__test_restore_allocations__")?
    match r2:
        case Ok(t):
            print("ok2", t.height())?
        case Err(PlotError.Allocation(AllocError.OutOfMemory)):
            print("oom2")?
        case Err(e):
            print("bad2", e)?

    # Exercise format_record_error and unknown_record_field under tight allocation budgets.
    print("__test_fail_allocations_after_{budget}__")?
    r3 = gg.records(orders)
    print("__test_restore_allocations__")?
    match r3:
        case Err(PlotError.WrongKind(_)):
            print("err3")?
        case Err(PlotError.Allocation(AllocError.OutOfMemory)):
            print("oom3")?
        case Ok(_):
            print("bad3_ok")?
        case Err(e):
            print("bad3", e)?

    bad_sel = ["region", "amout"]?
    print("__test_fail_allocations_after_{budget}__")?
    r4 = gg.records(orders, fields=bad_sel)
    print("__test_restore_allocations__")?
    match r4:
        case Err(PlotError.UnknownColumn(_)):
            print("err4")?
        case Err(PlotError.Allocation(AllocError.OutOfMemory)):
            print("oom4")?
        case Ok(_):
            print("bad4_ok")?
        case Err(e):
            print("bad4", e)?

    # Borrowed inputs remain cleanly usable for retry.
    ok_retry = gg.records(items)?
    if ok_retry.height() != 3:
        print("retry_bad")?
    Ok(())
"#
        ));
    }
    let output = support::run_file_stdout(&format!("{}\n{helpers}", program_with(header, &body)));
    assert_eq!(output.lines().count(), budgets.len() * 4);
    assert!(
        output.contains("oom1") && output.contains("ok1 3"),
        "{output}"
    );
    assert!(
        output.contains("oom2") && output.contains("ok2 2"),
        "{output}"
    );
    assert!(
        output.contains("oom3") && output.contains("err3"),
        "{output}"
    );
    assert!(
        output.contains("oom4") && output.contains("err4"),
        "{output}"
    );
    assert!(
        output.lines().all(|line| matches!(
            line,
            "ok1 3" | "oom1" | "ok2 2" | "oom2" | "err3" | "oom3" | "err4" | "oom4"
        )),
        "{output}"
    );
}

#[test]
fn required_columns_covers_mappings_layers_facets_and_errors() {
    let header = "@serial\nclass Row:\n    x: f64\n    y: f64\n    cyl: i64\n    lbl: str\n    grp: str\n    unused: list[i64]\n";
    let body = r#"m1 = gg.aes("x", "y", colour=gg.factor("cyl"), fill="cyl")
c1 = gg.required_columns(&m1, &[gg.geom_point()]?)?
print("c1", c1)?

# Layer overrides and after_stat; layer-local data= columns are excluded.
other = gg.table([("ox", Column.Num([1.0]?)), ("oy", Column.Num([2.0]?))]?)?
m2 = gg.aes("x", y=gg.after_stat("density"))
c2 = gg.required_columns(&m2, &[
    gg.geom_histogram(),
    gg.geom_text(mapping=gg.aes(y="y", label="lbl")),
    gg.geom_line(data=other, mapping=gg.aes("ox", "oy"), inherit_aes=False),
    gg.facet_grid(rows=["grp", "cyl"]?, cols="x"),
]?)?
print("c2", c2)?

# Multiple facets: last facet wins.
c3 = gg.required_columns(&gg.aes("x", "y"), &[
    gg.geom_point(),
    gg.facet_wrap("old_facet"),
    gg.facet_wrap("grp"),
]?)?
print("c3", c3)?

# When every layer provides its own data=, facet columns are not demanded from root.
other2 = gg.table([("ox", Column.Num([1.0]?)), ("oy", Column.Num([2.0]?)), ("grp", Column.Text(["a"]?))]?)?
c4 = gg.required_columns(&gg.aes(), &[
    gg.geom_point(data=other2, mapping=gg.aes("ox", "oy"), inherit_aes=False),
    gg.facet_wrap("grp"),
]?)?
print("c4", c4)?

# With zero layers, required_columns still reports facet columns (no layer table supplies them).
c5 = gg.required_columns(&gg.aes("x", "y"), &[gg.facet_wrap("grp")]?)?
print("c5", c5)?

# Mixed-data facets: when a layer's data= supplies all facet columns, they move to optional_columns.
other_fac = gg.table([
    ("ox", Column.Num([1.0]?)),
    ("oy", Column.Num([2.0]?)),
    ("r", Column.Text(["R1"]?)),
    ("c", Column.Text(["C1"]?)),
]?)?
c_mix_req = gg.required_columns(&gg.aes("x", "y"), &[
    gg.geom_point(),
    gg.geom_point(data=other_fac.share()),
    gg.facet_grid(rows="r", cols="c"),
]?)?
c_mix_opt = gg.optional_columns(&gg.aes("x", "y"), &[
    gg.geom_point(),
    gg.geom_point(data=other_fac.share()),
    gg.facet_grid(rows="r", cols="c"),
]?)?
print("c_mix", c_mix_req, c_mix_opt)?

# Partial layer data (only "r", missing "c") cannot satisfy all facet columns, so both stay required.
other_part = gg.table([("ox", Column.Num([1.0]?)), ("r", Column.Text(["R1"]?))]?)?
c_part_req = gg.required_columns(&gg.aes("x", "y"), &[
    gg.geom_point(),
    gg.geom_point(data=other_part.share()),
    gg.facet_grid(rows="r", cols="c"),
]?)?
c_part_opt = gg.optional_columns(&gg.aes("x", "y"), &[
    gg.geom_point(),
    gg.geom_point(data=other_part.share()),
    gg.facet_grid(rows="r", cols="c"),
]?)?
print("c_part", c_part_req, c_part_opt)?

# Root-data layer with inherit_aes=False still includes root mapping (for plus) plus layer mapping.
c6 = gg.required_columns(&gg.aes("x", "y"), &[
    gg.geom_point(mapping=gg.aes("cyl", "lbl"), inherit_aes=False),
]?)?
print("c6", c6)?

# Layer with data=other and default inherit_aes=True excludes layer-local mapping columns.
other3 = gg.table([("ox", Column.Num([1.0]?)), ("oy", Column.Num([2.0]?))]?)?
c7 = gg.required_columns(&gg.aes("x", "y"), &[
    gg.geom_point(data=other3, mapping=gg.aes(colour="ox")),
]?)?
print("c7", c7)?

# Explicit factor("") on colour alongside color is a conflict in gg.aes.
match gg.required_columns(&gg.aes("x", "y", colour=gg.factor(""), color="cyl"), &[gg.geom_point()]?):
    case Err(PlotError.Conflict(_)):
        print("err_empty_fac_conflict", True)?
    case Ok(xs):
        print("err_empty_fac_conflict_ok", xs)?
    case Err(e):
        print("err_empty_fac_conflict_bad", e)?

# Composability with gg.records(..., fields=required_columns(...)): skips nested `unused`.
items = [Row(1.0, 2.0, 4, "a", "n", [10, 20]?), Row(2.0, 4.0, 6, "b", "s", [30]?)]?
sel = gg.required_columns(&gg.aes("x", "y", colour=gg.factor("cyl")), &[gg.geom_point(), gg.facet_wrap("grp")]?)?
tbl = gg.records(&items, fields=sel)?
print("records_sel", tbl.names()?, tbl.height())?

# Error cases: colour+color conflict, formula facet, duplicate factor levels, linewidth.
match gg.required_columns(&gg.aes("x", "y", colour="cyl", color="grp"), &[gg.geom_point()]?):
    case Err(PlotError.Conflict(_)):
        print("err_conflict", True)?
    case Ok(xs):
        print("err_conflict_ok", xs)?
    case Err(e):
        print("err_conflict_bad", e)?

match gg.required_columns(&gg.aes("x", "y"), &[gg.geom_point(mapping=gg.aes(colour="a", color="b"))]?) :
    case Err(PlotError.Conflict(_)):
        print("err_layer_conflict", True)?
    case Ok(xs):
        print("err_layer_conflict_ok", xs)?
    case Err(e):
        print("err_layer_conflict_bad", e)?

match gg.required_columns(&gg.aes("x", "y"), &[gg.geom_point(), gg.facet_wrap("a ~ b")]?):
    case Err(PlotError.InvalidSetting(_)):
        print("err_formula", True)?
    case Ok(xs):
        print("err_formula_ok", xs)?
    case Err(e):
        print("err_formula_bad", e)?

match gg.required_columns(&gg.aes("x", "y", colour=gg.factor("cyl", levels=Some(["4", "4"]?))), &[gg.geom_point()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("err_dup_levels", True)?
    case Ok(xs):
        print("err_dup_levels_ok", xs)?
    case Err(e):
        print("err_dup_levels_bad", e)?

match gg.required_columns(&gg.aes("x", "y", linewidth="cyl"), &[gg.geom_point()]?):
    case Err(PlotError.InvalidSetting(_)):
        print("err_lw", True)?
    case Ok(xs):
        print("err_lw_ok", xs)?
    case Err(e):
        print("err_lw_bad", e)?
"#;
    let output = support::run_file_stdout(&program_with(header, body));
    assert_eq!(
        output,
        concat!(
            "c1 [\"x\", \"y\", \"cyl\"]\n",
            "c2 [\"x\", \"y\", \"lbl\", \"grp\", \"cyl\"]\n",
            "c3 [\"x\", \"y\", \"grp\"]\n",
            "c4 []\n",
            "c5 [\"x\", \"y\", \"grp\"]\n",
            "c_mix [\"x\", \"y\"] [\"r\", \"c\"]\n",
            "c_part [\"x\", \"y\", \"r\", \"c\"] []\n",
            "c6 [\"x\", \"y\", \"cyl\", \"lbl\"]\n",
            "c7 [\"x\", \"y\"]\n",
            "err_empty_fac_conflict True\n",
            "records_sel [\"x\", \"y\", \"cyl\", \"grp\"] 2\n",
            "err_conflict True\n",
            "err_layer_conflict True\n",
            "err_formula True\n",
            "err_dup_levels True\n",
            "err_lw True",
        )
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn required_columns_allocation_failure_preserves_retry() {
    let budgets = [0, 1, 2, 3, 5, 8, 12, 20, 40, 80];
    let mut body = String::from(
        "m = gg.aes(\"x\", \"y\", colour=gg.factor(\"cyl\"))\n\
         comps = [gg.geom_point(), gg.geom_text(mapping=gg.aes(label=\"lbl\")), gg.facet_wrap(\"grp\")]?\n",
    );
    for budget in budgets {
        body.push_str(&format!(
            r#"
print("__test_fail_allocations_after_{budget}__")?
r_{budget} = gg.required_columns(&m, &comps)
print("__test_restore_allocations__")?
match r_{budget}:
    case Ok(cols):
        print("ok", len(cols))?
    case Err(PlotError.Allocation(AllocError.OutOfMemory)):
        print("oom")?
    case Err(e):
        print("bad", e)?
retry_{budget} = gg.required_columns(&m, &comps)?
if len(retry_{budget}) != 5:
    print("retry_bad")?
"#
        ));
    }
    let output = support::run_file_stdout(&program(&body));
    assert_eq!(output.lines().count(), budgets.len());
    assert!(
        output.contains("oom") && output.contains("ok 5"),
        "{output}"
    );
    assert!(
        output.lines().all(|line| matches!(line, "oom" | "ok 5")),
        "{output}"
    );
}
