//! Compiled templates: text, segmented trees and changes between renders.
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
