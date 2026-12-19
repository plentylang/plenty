//! Public allocator selection through the regular compiler.
use super::test_std_alloc::assert_stdout;

#[test]
fn nested_calls_restore_the_default_and_owners_keep_their_storage() {
    assert_stdout(
        r#"import std.alloc as alloc

def build() -> Result[list[i64], AllocError]:
    [1, 2, 3]

def attempt() -> Result[(), AllocError]:
    with use(alloc.budget(&alloc.system(), 0)?):
        drop(build()?)
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    small = alloc.budget(&alloc.system(), 4096)?
    mut rows = with use(&small):
        build()?
    drop(small)
    print(attempt().is_err(), build().is_ok())?
    restricted = alloc.budget(&alloc.system(), 0)?
    callback = build
    with use(&restricted):
        print(callback().is_err(), current().box(1).is_err())?
        with system():
            print(callback().is_ok(), rows.reserve(4096).is_err())?
        print(build().is_err())?
    print(callback().is_ok(), rows)?
    Ok(())"#,
        "True True\nTrue True\nTrue True\nTrue\nTrue [1, 2, 3]\n",
    );
}

#[test]
fn workers_select_independently_and_growth_follows_the_original_choice() {
    let source = include_str!("../experiments/scoped-allocators/cases/workers.arena");
    let names = r#"["A walk in the garden", "A day by the river"]"#;
    let expected = |first: bool, second: bool| {
        let flags = |ok| {
            if ok {
                "True True True"
            } else {
                "False False False"
            }
        };
        format!(
            "first {}\nsecond {}\n{names} {names} True\n",
            flags(first),
            flags(second)
        )
    };
    assert_stdout(source, &expected(false, true));
    let swapped = source
        .replace("use(&small)", "SWAP")
        .replace("use(&large)", "use(&small)")
        .replace("SWAP", "use(&large)");
    assert_stdout(&swapped, &expected(true, false));
}

#[test]
fn selection_checks_its_operand_even_without_an_allocation() {
    for (expression, reason) in [
        ("use(1)", "std.alloc.Allocator"),
        ("use()", "one allocator"),
        ("system(1)", "no arguments"),
        ("use(current(1))", "no arguments"),
        ("system() as value", "no as binding"),
    ] {
        let source = format!("def main() -> ():\n    with {expression}:\n        pass\n");
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(error.contains(reason), "{source}: {error}");
    }
}

#[test]
fn experimental_names_are_unavailable_even_inside_selection() {
    for call in [
        "scratch(64)",
        "scratch_space(64)",
        "promote(1)",
        "bump(64)",
        "trace(1, 0)",
    ] {
        let source = format!("def main() -> ():\n    with system():\n        drop({call})\n");
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(error.contains("unknown function"), "{source}: {error}");
    }
}
