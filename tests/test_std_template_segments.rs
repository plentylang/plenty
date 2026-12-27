//! Compiled templates: text, segmented trees and changes between renders.
mod support;

fn passes(name: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/std_template")
        .join(name);
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("program");
        plenty::compile_file_to_executable_with_options(
            &path,
            &executable,
            None,
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{name}\n{error}"));
        let output = std::process::Command::new(executable).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"ok\n");
    }
}

#[test]
fn generated_trees_join_to_the_html_and_changes_apply_to_the_next_tree() {
    passes("segments.plenty");
}

#[test]
fn segmented_forms_and_failures_follow_the_reference() {
    passes("segments_forms.plenty");
}

#[test]
fn a_kept_template_is_shared_outside_actor_heaps() {
    passes("kept.plenty");
}

#[cfg(feature = "runtime-checks")]
#[test]
fn keeping_a_template_reports_failed_allocation() {
    let output = support::run(
        r#"
import std.template
from std.template import TemplateError
def main() -> Result[(), TemplateError | AllocError | IoError]:
    mut pages = std.template.engine(&std.template.limits())?
    pages.add("page", "<b>x</b>")?
    page = pages.compile_html("page")?
    print("__test_fail_allocations_after_0__")?
    first = page.keep_forever()
    print("__test_fail_allocations_after_1__")?
    second = page.keep_forever()
    print("__test_restore_allocations__")?
    print(first.is_err(), second.is_err(), page.keep_forever()?.len() == page.len())?
    Ok(())
"#,
    );
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.ends_with(b"True True True\n"), "{output:?}");
}
