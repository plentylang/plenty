//! The ordinary suite checks optional linking without installing Polars.
//! PLENTY_DATAFRAME_TESTS=1 additionally requires and exercises the real engine.
mod support;
use std::path::{Path, PathBuf};
use std::process::Command;
use support::assert_success;

fn compile(root: &Path, source: &str, engine: Option<PathBuf>) -> Result<PathBuf, String> {
    let input = root.join("main.plenty");
    let output = root.join("program");
    std::fs::write(&input, source).unwrap();
    let options = plenty::CompileOptions {
        dataframe_engine: engine,
        ..Default::default()
    };
    plenty::compile_file_to_executable_with_options(&input, &output, None, &options)
        .map_err(|error| error.to_string())?;
    Ok(output)
}

fn dynamic(path: &Path) -> String {
    String::from_utf8(
        assert_success(
            Command::new("readelf")
                .arg("-d")
                .arg(path)
                .output()
                .unwrap(),
        )
        .stdout,
    )
    .unwrap()
}

fn engine_under_test() -> PathBuf {
    PathBuf::from(std::env::var_os("PLENTY_DATAFRAME_ENGINE").expect("engine under test"))
        .canonicalize()
        .expect("selected dataframe engine must exist")
}

#[test]
fn decimal_columns_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("decimal column execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_decimal.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe decimal ok\n"
    );
    assert!(!temp.path().join("decimal.csv").exists());
}

#[test]
fn nested_numeric_and_binary_columns_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("nested scalar execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_nested_scalars.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe nested scalars ok\n"
    );
}

#[test]
fn nested_columns_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("nested execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_nested.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe nested ok\n"
    );
}

#[test]
fn unused_dataframe_does_not_need_or_link_engine() {
    for source in [
        "def main() -> ():\n    pass\n",
        "import std.dataframe\ndef main() -> ():\n    pass\n",
        "import std.dataframe as df\ndef unused() -> Result[df.Expr, df.DataFrameError]:\n    df.col(\"x\")\ndef main() -> ():\n    pass\n",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let binary = compile(temp.path(), source, Some(temp.path().join("missing.so"))).unwrap();
        assert!(!dynamic(&binary).contains("plenty_dataframe"));
        assert_success(Command::new(binary).output().unwrap());
    }
}

#[test]
fn dependency_use_reports_missing_engine_even_with_cached_object() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("analytics.plenty"), "import std.dataframe as df\npub def expression() -> Result[df.Expr, df.DataFrameError]:\n    df.col(\"x\")\n").unwrap();
    let source = "import analytics\nimport std.dataframe as df\ndef main() -> Result[(), df.DataFrameError]:\n    x = analytics.expression()?\n    Ok(())\n";
    for _ in 0..2 {
        let error = compile(temp.path(), source, Some(temp.path().join("missing.so"))).unwrap_err();
        assert!(
            error.contains("std.dataframe requires the optional Polars engine"),
            "{error}"
        );
        assert!(error.contains("PLENTY_DATAFRAME_ENGINE"), "{error}");
    }
}

#[test]
fn dataframe_end_to_end_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!(
            "real dataframe engine tests require PLENTY_DATAFRAME_TESTS=1; covered by the dataframe CI job"
        );
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let dependencies = dynamic(&binary);
    assert!(
        dependencies.contains("libplenty_dataframe_v1.so"),
        "{dependencies}"
    );
    assert!(
        !dependencies.contains("/libplenty_dataframe_v1.so"),
        "SONAME must make deployment relocatable"
    );
    let result = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            // Cargo prepends target directories to LD_LIBRARY_PATH. Do not
            // accidentally load an older same-SONAME engine from that cache.
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(String::from_utf8(result.stdout).unwrap(), "dataframe ok\n");
}

#[test]
fn joins_sorts_and_slices_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("query operation execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_queries.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe queries ok\n"
    );
}

#[test]
fn typed_nullable_columns_and_schema_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("typed dataframe execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_types.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe types ok\n"
    );
}

#[test]
fn all_numeric_widths_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("numeric dataframe execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_numeric.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe numeric types ok\n"
    );
}
#[test]
fn binary_columns_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("binary dataframe execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_binary.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe binary ok\n"
    );
}

#[test]
fn expanded_expressions_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("expression execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_expressions.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe expressions ok\n"
    );
}

#[test]
fn csv_and_streaming_io_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("CSV/streaming execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    for (name, bytes) in [
        (
            "custom.csv",
            b"id;active;note\n001;true;\"\"\n002;NA;NA\n003;false;\"\xe9\x9b\xaa;quoted\"\n"
                .as_slice(),
        ),
        ("inference.csv", b"v\n1\ntwo\n".as_slice()),
        ("tokens.csv", b"value\n\"NA\"\n\"\"\nNA\nx\n".as_slice()),
        ("bad_utf8.csv", b"s\n\xff\n".as_slice()),
        ("empty_typed.csv", b"id,name\n".as_slice()),
    ] {
        std::fs::write(temp.path().join(name), bytes).unwrap();
    }
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_io.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe io ok\n"
    );
}

#[test]
fn full_semi_anti_joins_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("join execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_joins.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe joins ok\n"
    );
}

#[test]
fn checked_integer_asof_joins_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("as-of execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_asof.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe asof ok\n"
    );
}

#[test]
fn dates_and_datetimes_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("datetime execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_datetime.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "dataframe datetime ok\n"
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn binary_literal_has_no_plenty_side_allocation_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("binary literal allocation test requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        r#"
import std.dataframe as df
import std.bytes

def main() -> Result[(), df.DataFrameError | AllocError | IoError]:
    buffer = std.bytes.from_bytes(b"xabcy")?
    values = [97u8, 98u8, 99u8]?
    print("__test_begin_no_allocations__")?
    a = df.lit_binary(b"abc")?
    b = df.lit_binary(&buffer[1:4])?
    c = df.lit_binary(&values)?
    d = df.lit_binary(b"")?
    print("__test_end_no_allocations__")?
    Ok(())
"#,
        Some(engine.clone()),
    )
    .unwrap();
    assert_success(
        Command::new(binary)
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
}

#[test]
fn extent_add_checks_representation_limits_without_engine_or_allocation() {
    let library = include_str!("../stdlib/std/dataframe.plentyi");
    let helper = library[library.find("def extent_add(").unwrap()..]
        .split("\n\n")
        .next()
        .unwrap();
    let source = format!(
        r#"
@copy
enum DataFrameError:
    Allocation(AllocError)

{helper}

def capacity_error(value: Result[i64, DataFrameError]) -> bool:
    match value:
        case Err(DataFrameError.Allocation(AllocError.CapacityOverflow)):
            True
        case _:
            False

def main() -> Result[(), IoError]:
    print("__test_begin_no_allocations__")?
    empty = extent_add(0, 1).unwrap() == 1
    last = extent_add(i64.MAX, 0).unwrap() == i64.MAX
    boundary = extent_add(9223372036854775806, 1).unwrap() == i64.MAX
    overflow = capacity_error(extent_add(i64.MAX, 1))
    packed = capacity_error(extent_add(9223372036854775806, 2))
    print("__test_end_no_allocations__")?
    print(empty, last, boundary, overflow, packed)?
    Ok(())
"#
    );
    for optimize in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let input = temp.path().join("main.plenty");
        let binary = temp.path().join("program");
        std::fs::write(&input, &source).unwrap();
        let options = plenty::CompileOptions {
            optimize,
            test_hooks: true,
            ..Default::default()
        };
        plenty::compile_file_to_executable_with_options(&input, &binary, None, &options).unwrap();
        let output = assert_success(Command::new(binary).output().unwrap());
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains("True True True True True\n"), "{stdout}");
    }
}

#[test]
fn dataframe_fixtures_typecheck_without_optional_engine() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut paths = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "plenty")
                && path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("dataframe")
        })
        .collect::<Vec<_>>();
    paths.sort();
    assert!(!paths.is_empty());
    for path in paths {
        plenty::check_file(&path, None)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

/// Every engine type is `@thread_shareable` and every call `@thread_safe`
/// (issue #833), so worker certification needs no engine.
#[test]
fn dataframe_values_are_certified_for_workers_without_engine() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("main.plenty");
    std::fs::write(&input, include_str!("fixtures/dataframe_workers.plenty")).unwrap();
    plenty::check_file(&input, None).unwrap();
}

#[test]
fn dataframe_values_move_share_and_drop_on_workers_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("worker execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_workers.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "4\n168.0\n3\n[\"north\", \"south\", \"north\", \"south\"]\n85.0\n4\n84.0\ndataframe workers ok\n"
    );
}

#[test]
fn plot_dataframe_unused_does_not_need_or_link_engine() {
    for source in [
        "import std.plot as gg\nfrom std.plot import Column, PlotError\ndef main() -> Result[(), PlotError | AllocError]:\n    t = gg.table([(\"x\", Column.Num([1.0, 2.0]?)), (\"y\", Column.Num([3.0, 4.0]?))]?)?\n    p = gg.ggplot(t, gg.aes(\"x\", \"y\"), [gg.geom_point()]?)?\n    drop(p)\n    Ok(())\n",
        "import std.plot.dataframe\ndef main() -> ():\n    pass\n",
        "import std.dataframe as df\nimport std.plot as gg\nimport std.plot.dataframe as ggdf\ndef unused(frame: &df.DataFrame) -> Result[gg.Table, ggdf.FramePlotError]:\n    ggdf.from_frame(frame)\ndef main() -> ():\n    pass\n",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let binary = compile(temp.path(), source, Some(temp.path().join("missing.so"))).unwrap();
        assert!(!dynamic(&binary).contains("plenty_dataframe"));
        assert_success(Command::new(binary).output().unwrap());
    }
}

#[test]
fn plot_dataframe_use_reports_missing_engine() {
    let temp = tempfile::tempdir().unwrap();
    let source = concat!(
        "import std.dataframe as df\n",
        "import std.plot as gg\n",
        "import std.plot.dataframe as ggdf\n",
        "def main() -> Result[(), df.DataFrameError | ggdf.FramePlotError | AllocError]:\n",
        "    f = df.frame([df.column_f64(\"x\", [1.0, 2.0]?)?]?)?\n",
        "    t = ggdf.from_frame(&f)?\n",
        "    drop(t)\n",
        "    Ok(())\n",
    );
    let error = compile(temp.path(), source, Some(temp.path().join("missing.so"))).unwrap_err();
    assert!(
        error.contains("std.dataframe requires the optional Polars engine"),
        "{error}"
    );
    assert!(error.contains("PLENTY_DATAFRAME_ENGINE"), "{error}");
}

#[test]
fn plot_dataframe_from_frame_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("plot dataframe bridge execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_plot_from_frame.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        concat!(
            "height 3 cols 17\n",
            "reorder_ok True\n",
            "date_exact True True\n",
            "dt_ms_exact True\n",
            "dt_us_exact True\n",
            "dt_ns_exact True\n",
            "dec_and_scalars_exact True\n",
            "u64_exact True\n",
            "u64_overflow_ok True\n",
            "unknown_hint_ok True\n",
            "dup_ok True\n",
            "empty_name_ok True\n",
            "empty_sel 0 0\n",
            "zero_cols 0 0\n",
            "zero_rows 0 [\"x\", \"g\"]\n",
            "cap_ok True\n",
            "wide_diag_ok True True\n",
            "long_name_diag_ok True True\n",
            "frame_still_usable 3\n",
            "dataframe plot from_frame ok\n",
        )
    );
}

#[test]
fn plot_dataframe_ggplot_and_exprs_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("plot dataframe ggplot execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let binary = compile(
        temp.path(),
        include_str!("fixtures/dataframe_plot_ggplot.plenty"),
        Some(engine.clone()),
    )
    .unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        concat!(
            "plain_svg True True True\n",
            "plain_png True\n",
            "zero_expr_fast_path True\n",
            "expr_svg True True True\n",
            "collide_default True\n",
            "collide_scale_name True\n",
            "collide_numbered True\n",
            "colslot_expr True True\n",
            "hist_expr True True\n",
            "layer_data True\n",
            "empty_plus True\n",
            "special_star_ok True True\n",
            "special_regex_ok True\n",
            "scalar_bcast_ok True\n",
            "mixed_wrap_ok True True\n",
            "mixed_grid_ok True True\n",
            "mixed_wrap_reserved_ok True\n",
            "mixed_grid_reserved_ok True\n",
            "err_conflict True\n",
            "err_alpha_fac True\n",
            "err_lw True\n",
            "err_weight True\n",
            "err_after_stat_expr True\n",
            "err_after_stat_plain True\n",
            "err_empty_fac_gg True\n",
            "err_empty_fac_ggdf True\n",
            "err_dup_levels True\n",
            "err_unknown True\n",
            "err_expr_missing True\n",
            "err_expr_dtype True\n",
            "err_expr_wildcard True\n",
            "err_expr_zero_cols True\n",
            "err_expr_wildcard_alias True\n",
            "dataframe plot ggplot ok\n",
        )
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn plot_dataframe_allocation_failure_preserves_retry_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("plot dataframe OOM execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let budgets = [0, 1, 2, 3, 5, 8, 14, 24, 28, 32, 36, 42, 60, 100, 150, 300];
    let mut source = String::from(
        r#"import std.dataframe as df
import std.plot as gg
import std.plot.dataframe as ggdf
from std.plot import PlotError
from std.plot.dataframe import FramePlotError

"#,
    );
    let mut calls = String::new();
    for budget in budgets {
        calls.push_str(&format!("    probe_{budget}(&cars)?\n"));
        source.push_str(&format!(
            r#"def probe_{budget}(cars: &df.DataFrame) -> Result[(), df.DataFrameError | gg.PlotError | FramePlotError | AllocError | IoError]:
    sel = ["wt", "mpg"]?
    print("__test_fail_allocations_after_{budget}__")?
    r1 = ggdf.from_frame(cars, columns=sel)
    print("__test_restore_allocations__")?
    match r1:
        case Ok(t):
            print("ok1", t.height())?
        case Err(FramePlotError.Allocation(AllocError.OutOfMemory)):
            print("oom1_bridge")?
        case Err(FramePlotError.Plot(PlotError.Allocation(AllocError.OutOfMemory))):
            print("oom1_plot")?
        case Err(FramePlotError.DataFrame(df.DataFrameError.Allocation(AllocError.OutOfMemory))):
            print("oom1_df")?
        case Err(FramePlotError.DataFrame(df.DataFrameError.Message(IoError.Data(DataError.Allocation(AllocError.OutOfMemory))))):
            print("oom1_df")?
        case Err(e):
            print("bad1", e)?
    expr = df.col("mpg")?.mul(df.lit(0.425)?)?.alias("kpl")?
    comps = [gg.geom_point()]?
    print("__test_fail_allocations_after_{budget}__")?
    r2 = ggdf.ggplot_frame(cars, ggdf.aes("wt", expr), comps)
    print("__test_restore_allocations__")?
    match r2:
        case Ok(_):
            print("ok2")?
        case Err(FramePlotError.Allocation(AllocError.OutOfMemory)):
            print("oom2_bridge")?
        case Err(FramePlotError.Plot(PlotError.Allocation(AllocError.OutOfMemory))):
            print("oom2_plot")?
        case Err(FramePlotError.DataFrame(df.DataFrameError.Allocation(AllocError.OutOfMemory))):
            print("oom2_df")?
        case Err(FramePlotError.DataFrame(df.DataFrameError.Message(IoError.Data(DataError.Allocation(AllocError.OutOfMemory))))):
            print("oom2_df")?
        case Err(e):
            print("bad2", e)?
    bad_sel = ["mpgg"]?
    print("__test_fail_allocations_after_{budget}__")?
    r3 = ggdf.from_frame(cars, columns=bad_sel)
    print("__test_restore_allocations__")?
    match r3:
        case Err(FramePlotError.Plot(PlotError.UnknownColumn(_))):
            print("err3_unknown")?
        case Err(FramePlotError.Allocation(AllocError.OutOfMemory)):
            print("oom3_bridge")?
        case Err(FramePlotError.DataFrame(df.DataFrameError.Allocation(AllocError.OutOfMemory))):
            print("oom3_df")?
        case Err(FramePlotError.DataFrame(df.DataFrameError.Message(IoError.Data(DataError.Allocation(AllocError.OutOfMemory))))):
            print("oom3_df")?
        case Ok(_):
            print("bad3_ok")?
        case Err(e):
            print("bad3", e)?
    ok_retry = ggdf.from_frame(cars, columns=["wt"]?)?
    if ok_retry.height() != 3:
        print("retry_bad")?
    Ok(())

"#
        ));
    }
    source.push_str(&format!(
        r#"def main() -> Result[(), df.DataFrameError | gg.PlotError | FramePlotError | AllocError | IoError]:
    cars = df.frame([
        df.column_f64("wt", [2.5, 3.0, 3.5]?)?,
        df.column_f64("mpg", [25.0, 20.0, 16.0]?)?,
        df.column_i64("cyl", [4, 6, 8]?)?,
    ]?)?
{calls}    Ok(())
"#
    ));
    let binary = compile(temp.path(), &source, Some(engine.clone())).unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect();
    assert_eq!(lines.len(), budgets.len() * 3, "{stdout}");
    assert!(
        lines.contains(&"oom1_bridge") && lines.contains(&"oom1_df") && lines.contains(&"ok1 3"),
        "{lines:?}"
    );
    assert!(
        lines.contains(&"oom2_bridge")
            && lines.contains(&"oom2_plot")
            && lines.contains(&"oom2_df")
            && lines.contains(&"ok2"),
        "{lines:?}"
    );
    assert!(
        lines.contains(&"oom3_bridge")
            && lines.contains(&"oom3_df")
            && lines.contains(&"err3_unknown"),
        "{lines:?}"
    );
    assert!(
        lines.iter().all(|line| matches!(
            *line,
            "ok1 3"
                | "oom1_bridge"
                | "oom1_plot"
                | "oom1_df"
                | "ok2"
                | "oom2_bridge"
                | "oom2_plot"
                | "oom2_df"
                | "err3_unknown"
                | "oom3_bridge"
                | "oom3_df"
        )),
        "{lines:?}"
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn plot_dataframe_wide_long_name_diagnostic_is_bounded_with_real_engine() {
    if std::env::var_os("PLENTY_DATAFRAME_TESTS").is_none() {
        eprintln!("plot dataframe wide diagnostic execution requires PLENTY_DATAFRAME_TESTS=1");
        return;
    }
    let engine = engine_under_test();
    let temp = tempfile::tempdir().unwrap();
    let source = r#"import std.dataframe as df
import std.plot as gg
import std.plot.dataframe as ggdf
from std.plot import PlotError
from std.plot.dataframe import FramePlotError

def main() -> Result[(), df.DataFrameError | gg.PlotError | FramePlotError | AllocError | IoError]:
    mut prefix_parts = list[str]()?
    for _ in range(29):
        prefix_parts.append("0123456789")?
    prefix = "".join(&prefix_parts)?
    mut cols = list[df.Column]()?
    for i in range(4100):
        name = f"{prefix}_{i}"?
        cols.append(df.column_f64(&name, []?)?)?
    for i in range(16):
        sname = f"short_{i}"?
        cols.append(df.column_f64(&sname, []?)?)?
    wide = df.frame(&cols)?
    # Before stopping display truncation at MAX_DIAG_BYTES, 4,100 long names required >90,000
    # allocations; with display_full + early break, frame.schema() (~29k) + bounded diagnostic
    # fits comfortably within 40,000 allocations.
    sel = ["missing"]?
    print("__test_fail_allocations_after_40000__")?
    res = ggdf.from_frame(&wide, columns=sel)
    print("__test_restore_allocations__")?
    match res:
        case Err(FramePlotError.Plot(PlotError.UnknownColumn(msg))):
            print("bounded_long_ok", msg.byte_len() <= 1024, "more)" in msg)?
        case Ok(_):
            print("bounded_long_bad_ok")?
        case Err(other):
            print("bounded_long_bad", other)?
    Ok(())
"#;
    let binary = compile(temp.path(), source, Some(engine.clone())).unwrap();
    let output = assert_success(
        Command::new(binary)
            .current_dir(temp.path())
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .env("POLARS_MAX_THREADS", "2")
            .output()
            .unwrap(),
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = stdout
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect();
    assert_eq!(lines, vec!["bounded_long_ok True True"], "{stdout}");
}
