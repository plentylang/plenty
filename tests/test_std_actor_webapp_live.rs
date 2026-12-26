//! `std.actor.webapp.live`: the first render and its token.

fn passes(name: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/actor_webapp")
        .join(name);
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("program");
    plenty::compile_file_to_executable_with_options(
        &path,
        &executable,
        None,
        &plenty::CompileOptions::default(),
    )
    .unwrap_or_else(|error| panic!("{name}\n{error}"));
    let output = std::process::Command::new(executable).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"ok\n");
}

#[test]
fn the_first_render_signs_its_page_and_refuses_bad_input() {
    passes("live_render.plenty");
}

#[cfg(target_os = "linux")]
#[test]
fn copies_for_connections_do_not_keep_templates_again() {
    passes("live_copies.plenty");
}
