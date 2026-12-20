use super::*;

// Check the decision itself. Correct output alone cannot distinguish an
// elided walk from successful ordinary destruction.
fn decisions(source: &str, specialize: bool, bulk: bool) -> Vec<bool> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.arena");
    std::fs::write(&path, source).unwrap();
    let sources = Sources::Scoped {
        path: &path,
        graph: None,
        specialize,
        bulk,
    };
    let mut heap = Heap::default();
    let program = sources.compile(&mut heap).unwrap();
    sources.check_program(&program).unwrap();
    let mut decisions = Vec::new();
    threading::walk(&program.ops, &mut |op| {
        if let Op::ForeignCall { declaration, sig } = op
            && let Target::Intrinsic(intrinsic) = &declaration.target
        {
            match &**intrinsic {
                Intrinsic::Scratch { bulk, .. } => {
                    // A restart takes the workspace by reference and returns
                    // nothing. Only a fresh region needs another owner.
                    assert!(matches!(
                        (sig.inputs.len(), sig.outputs.len()),
                        (1, 0) | (2, 1)
                    ));
                    decisions.push(bulk.get().copied().unwrap_or(false))
                }
                Intrinsic::Allocator {
                    opcode: ALLOCATOR_SCRATCH,
                    ..
                } => decisions.push(false),
                _ => {}
            }
        }
    });
    decisions.sort_unstable();
    decisions
}

#[test]
fn local_grouping_and_row_iteration_qualify_for_bulk_cleanup() {
    for (job, bulk) in [
        (
            include_str!("../../../experiments/scoped-allocators/jobs/group.plenty"),
            true,
        ),
        (
            include_str!("../../../experiments/scoped-allocators/jobs/rows.plenty"),
            true,
        ),
        (
            include_str!("../../../experiments/scoped-allocators/jobs/words.plenty"),
            true,
        ),
        // B13: the JSON codec also builds a closure, outside the local proof.
        (
            include_str!("../../../experiments/scoped-allocators/jobs/parse.plenty"),
            false,
        ),
    ] {
        let source = format!(
            r#"{job}
def main() -> Result[(), AllocError | OverflowError[i64]]:
    with scratch_space(65536)?:
        with scratch()?:
            drop(job()?)
    Ok(())
"#
        );
        for specialize in [true, false] {
            assert_eq!(decisions(&source, specialize, true), [false, bulk], "{job}");
        }
    }
}

#[test]
fn shared_inputs_must_have_plain_contents_for_bulk_cleanup() {
    let source = format!(
        r#"{}
def main() -> Result[(), AllocError | OverflowError[i64]]:
    readings = [sample for sample in range(512)]?
    samples = &readings[:]
    with scratch(32768)?:
        drop(job(samples)?)
    Ok(())
"#,
        include_str!("../../../experiments/scoped-allocators/jobs/readings.plenty")
    );
    let external = r#"
def main() -> Result[(), AllocError]:
    words = [("a long " + "external name")?]?
    samples = &words[:]
    with scratch(32768)?:
        rows = [samples[0]]?
    Ok(())
"#;
    for specialize in [true, false] {
        assert_eq!(decisions(&source, specialize, true), [true]);
        assert_eq!(decisions(external, specialize, true), [false]);
    }
}

#[test]
fn local_iteration_keeps_observable_cleanup() {
    let source = r#"
class Observed:
    number: i64
    def __del__(self) -> ():
        pass

def main() -> Result[(), AllocError]:
    with scratch(4096)?:
        mut results: dict[i64, Observed] = {}?
        rows = [1, 2, 1]?
        for n in rows:
            first = results.get_or_insert(n, Observed(n))?
    Ok(())
"#;
    assert_eq!(decisions(source, true, true), [false]);
    let plain = source.replace("    def __del__(self) -> ():\n        pass", "");
    assert_eq!(decisions(&plain, true, true), [true]);
}

#[test]
fn helpers_growth_records_and_loop_exits_are_bulk_candidates() {
    let source = include_str!("../../../experiments/scoped-allocators/cases/scratch_bulk.arena");
    for specialize in [true, false] {
        assert_eq!(decisions(source, specialize, true), [true, true]);
        assert_eq!(decisions(source, specialize, false), [false, false]);
    }
}

#[test]
fn arithmetic_inside_a_helper_preserves_bulk_cleanup() {
    let source = r#"
def values(n: i64) -> Result[list[Box[i64]], AllocError]:
    [Box(i + 1)? for i in range(n)]

def main() -> Result[(), AllocError]:
    with scratch(4096)?:
        rows = values(8)?
    Ok(())
"#;
    assert_eq!(decisions(source, true, true), [true]);
    assert!(!local_collection(&CollectionOp::TextTryConcat));
}

#[test]
fn reusable_space_decides_cleanup_per_batch() {
    let source = r#"
class Observed:
    rows: list[i64]
    def __del__(self) -> ():
        pass

def main() -> Result[(), AllocError]:
    with scratch_space(4096)?:
        with scratch()?:
            local = Observed([1]?)
        with scratch()?:
            rows = [Box(1)?]?
    Ok(())
"#;
    for specialize in [true, false] {
        assert_eq!(decisions(source, specialize, true), [false, false, true]);
        assert_eq!(decisions(source, specialize, false), [false, false, false]);
    }
}

#[test]
fn reading_the_monotonic_clock_keeps_the_bulk_path() {
    let source = r#"
import std.time

def main() -> Result[(), AllocError]:
    stamp = with scratch(4096)?:
        rows = [Box(1)?]?
        std.time.monotonic_now()
    Ok(())
"#;
    assert_eq!(decisions(source, true, true), [true]);
    assert!(!local_collection(&CollectionOp::Time(
        crate::time::TimeOp::Sleep
    )));
}

#[test]
fn promotion_rebuilds_an_independent_result_on_either_exit() {
    for source in [
        include_str!("../../../experiments/scoped-allocators/cases/scratch_promote.arena"),
        include_str!("../../../experiments/scoped-allocators/cases/scratch_errors.arena"),
        include_str!("../../../experiments/scoped-allocators/cases/scratch_growth.arena"),
        r#"
def main() -> Result[(), IoError | AllocError]:
    names = with scratch(4096)?:
        name = ("a long " + "local string")?
        promote([name, name]?)?
    print(names)?
    Ok(())
"#,
    ] {
        assert_eq!(decisions(source, true, true), [true], "{source}");
    }
}

#[test]
fn an_unrelated_callback_preserves_bulk_cleanup_and_promotion() {
    let source = r#"
def make() -> Result[list[i64], AllocError]:
    [42]

def main() -> Result[(), AllocError]:
    f = make
    with system():
        drop(f()?)
    rows = with scratch(4096)?:
        promote([Box(7)?]?)?
    Ok(())
"#;
    for specialize in [false, true] {
        assert_eq!(decisions(source, specialize, true), [true]);
        let called = source.replace(
            "promote([Box(7)?]?)?",
            "local = make\n        promote(local()?)?",
        );
        assert_eq!(decisions(&called, specialize, true), [false]);
    }
}

#[test]
fn separate_scopes_decide_independently_and_unknown_sources_keep_drops() {
    let mixed = include_str!("../../../experiments/scoped-allocators/cases/scratch_cleanup.arena");
    assert_eq!(decisions(mixed, true, true), [false; 4]);
    let local = mixed.replace("Box(other()?)?", "Box(42)?");
    assert_eq!(decisions(&local, true, true), [false, false, false, true]);
    let observer = include_str!("../../../experiments/scoped-allocators/cases/scratch_exits.arena");
    assert_eq!(decisions(observer, true, true), [false, false]);
}

#[test]
fn inner_promotion_makes_the_enclosing_region_a_retained_parent() {
    let source = r#"
def main() -> Result[(), AllocError]:
    with scratch(8192)?:
        rows = with scratch(4096)?:
            promote([Box(42)?]?)?
    Ok(())
"#;
    assert_eq!(decisions(source, true, true), [false, true]);
}

#[test]
fn a_plain_helper_result_does_not_hide_its_internal_cleanup() {
    let source = r#"
class Observed:
    value: i64

    def __del__(self) -> ():
        pass

def build() -> Result[i64, AllocError]:
    items = [Observed(42)]?
    Ok(len(items))

def count() -> Result[i64, AllocError]:
    build()

def main() -> Result[(), AllocError]:
    with scratch(4096)?:
        rows = [count()?]?
    Ok(())
"#;
    assert_eq!(decisions(source, true, true), [false]);
    let plain = source.replace("Observed(42)", "42");
    assert_eq!(decisions(&plain, true, true), [true]);
}
