//! Standard library catalogue and editor analysis checks.
use plenty::ide;

#[test]
fn catalogue_lists_every_standard_module_once() {
    let catalogue = include_str!("../book/src/design/stdlib/index.md");
    let mut documented: Vec<_> = catalogue
        .lines()
        .filter(|line| line.starts_with("| [`std."))
        .map(|line| line.split('`').nth(1).unwrap())
        .collect();
    let mut known: Vec<_> = ide::standard_modules()
        .iter()
        .map(|(name, _)| *name)
        .collect();
    documented.sort_unstable();
    known.sort_unstable();
    assert_eq!(documented, known);
}

#[test]
fn standard_module_imports_have_no_semantic_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        for (module, _) in ide::standard_modules() {
            let path = dir
                .path()
                .join(format!("{}.plenty", module.replace('.', "_")));
            std::fs::write(&path, format!("import {module}\n")).unwrap();
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, move || {
                    let analysis = ide::analyze(&path, None, Default::default());
                    assert!(
                        analysis.diagnostics.is_empty(),
                        "{module}: {:?}",
                        analysis.diagnostics
                    );
                })
                .unwrap();
        }
    });
}

#[test]
fn editor_records_unused_standard_enum_methods() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    std::fs::write(&path, "import std.simd\n").unwrap();
    let analysis = ide::analyze(&path, None, Default::default());
    for (name, public) in [
        ("std.simd.i32x4.wrapping_add", true),
        ("std.simd.mask32x4.select", true),
        ("std.simd.i32x4.selected", false),
    ] {
        let method = analysis.symbols.iter().find(|s| s.name == name).unwrap();
        assert_eq!(method.kind, ide::SymbolKind::Method);
        assert_eq!(method.declaration.starts_with("pub "), public, "{name}");
    }
}

#[test]
fn offline_help_works_from_a_relocated_compiler_without_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("moved install").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let compiler = bin.join(format!("plenty{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_plenty"), &compiler).unwrap();
    let run = |args: &[&str], success: bool| {
        let output = std::process::Command::new(&compiler)
            .current_dir(dir.path())
            .env_remove("PLENTY_BOOK")
            .env("PATH", "")
            .arg("help")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{args:?}: {output:?}");
        if success {
            assert!(output.stderr.is_empty(), "{output:?}");
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(text.starts_with(concat!("plenty ", env!("CARGO_PKG_VERSION"))));
            text
        } else {
            assert!(output.stdout.is_empty());
            String::from_utf8(output.stderr).unwrap()
        }
    };
    let topics = run(&[], true);
    for topic in ["ownership", "errors", "allocation"] {
        assert!(topics.contains(topic));
        let text = run(&[topic], true);
        let path = text.split_once("Book: ").unwrap().1.trim();
        let page =
            std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
                .unwrap()
                .replace("\r\n", "\n");
        let body = text
            .split_once('\n')
            .unwrap()
            .1
            .split_once("Book: ")
            .unwrap()
            .0;
        assert!(page.contains(body), "{body}");
        assert!(body.contains("```plenty\ndef ") && body.contains("```output\n"));
    }
    assert!(run(&["ownership"], true).contains("&scores[1:]"));
    assert!(run(&["--search", "SLICE"], true).contains("ownership"));
    assert!(run(&["--search", "unfindable"], false).contains("no help topic"));
    let join = run(&["std.text.join"], true);
    assert_eq!(join, run(&["std.text.join"], true));
    let header = include_str!("../stdlib/std/text.plenty")
        .lines()
        .find(|line| line.starts_with("pub def join("))
        .unwrap()
        .trim_end_matches(':');
    assert!(join.contains(header), "{join}");
    assert!(join.contains("can allocate") && join.contains("TextError.LimitExceeded"));
    assert!(join.contains("book/src/design/stdlib/text.md"));
    assert!(run(&["std.text.Builder.append"], true).contains("pub def append("));
    assert!(run(&["std.text.bounded"], false).contains("unknown"));
    assert!(run(&["std.text.append"], false).contains("unknown"));
    let error = run(&["parse"], false);
    assert!(
        error.contains("ambiguous")
            && error.contains("std.url.parse")
            && error.contains("std.json.parse"),
        "{error}"
    );
    assert_eq!(error, run(&["parse"], false));
    assert!(run(&["--search"], false).contains("usage"));
    let named = std::process::Command::new(&compiler)
        .current_dir(dir.path())
        .env(
            "PLENTY_BOOK",
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("book/src"),
        )
        .args(["help", "std.text.join"])
        .output()
        .unwrap();
    assert!(named.status.success());
    assert!(
        String::from_utf8(named.stdout)
            .unwrap()
            .contains(env!("CARGO_MANIFEST_DIR"))
    );
}
