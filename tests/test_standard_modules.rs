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
