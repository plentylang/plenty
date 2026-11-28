//! The standard library signature index (issue #359) is generated from the
//! public declarations the compiler's own editor analysis records for each
//! `std` module, so it cannot drift from the sources. Module summaries come
//! from the hand-written table in `design/stdlib/index.md`, whose rows must
//! match the compiler's module list. Rewrite the page after a stdlib change:
//!
//! ```sh
//! UPDATE_STDLIB_INDEX=1 cargo test --locked --test integration test_stdlib_index::
//! ```
use plenty::ide::{self, File, Symbol, SymbolKind};
use std::path::{Path, PathBuf};

const PAGE: &str = "design/stdlib/signatures.md";

fn book_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("book/src")
}

struct Row {
    module: String,
    link: String,
    contents: String,
    errors: String,
}

/// The rows of the module table: ``| [`std.x`](x.md) | contents | errors |``.
fn module_table() -> Vec<Row> {
    let index = std::fs::read_to_string(book_src().join("design/stdlib/index.md")).unwrap();
    index
        .lines()
        .filter(|line| line.starts_with("| [`std."))
        .map(|line| {
            let cells: Vec<&str> = line.split(" | ").collect();
            assert_eq!(cells.len(), 3, "module table row needs three cells: {line}");
            let (name, link) = cells[0]
                .trim_start_matches("| [`")
                .split_once("`](")
                .unwrap_or_else(|| panic!("module cell needs a link: {line}"));
            Row {
                module: name.into(),
                link: link.trim_end_matches(')').into(),
                contents: cells[1].trim().into(),
                errors: cells[2].trim_end_matches('|').trim().into(),
            }
        })
        .collect()
}

/// The public declarations of `module`'s source, in source order, members
/// indented under their class, enum, or protocol. An enum's variants share
/// one line.
fn declarations(module: &str, symbols: &[Symbol]) -> Vec<String> {
    let file = File::Standard(format!("{}.plenty", module.replace('.', "/")));
    let interface = File::Standard(format!("{}.plentyi", module.replace('.', "/")));
    let mut own: Vec<&Symbol> = symbols
        .iter()
        .filter(|s| {
            s.location
                .as_ref()
                .is_some_and(|l| l.file == file || l.file == interface)
        })
        .collect();
    own.sort_by_key(|s| {
        let l = s.location.as_ref().unwrap();
        (l.line, l.column)
    });
    let public = |s: &Symbol| s.declaration.starts_with("pub ");
    let top = |s: &Symbol| {
        s.name.rsplit_once('.').map(|(owner, _)| owner) == Some(module)
            && matches!(
                s.kind,
                SymbolKind::Function
                    | SymbolKind::Class
                    | SymbolKind::Enum
                    | SymbolKind::Protocol
                    | SymbolKind::Constant
                    | SymbolKind::TypeAlias
            )
    };
    let owners: Vec<&Symbol> = own
        .iter()
        .copied()
        .filter(|s| top(s) && public(s))
        .collect();
    let mut lines: Vec<String> = Vec::new();
    let mut variants_of = None;
    for symbol in &own {
        let shown = symbol.declaration.trim_start_matches("pub ");
        if owners.iter().any(|o| o.name == symbol.name) {
            lines.push(shown.to_string());
            variants_of = None;
            continue;
        }
        if !matches!(
            symbol.kind,
            SymbolKind::Field | SymbolKind::Method | SymbolKind::Variant
        ) {
            continue;
        }
        let Some((owner, _)) = symbol.name.rsplit_once('.') else {
            continue;
        };
        let Some(owner) = owners.iter().find(|o| o.name == owner) else {
            continue;
        };
        // split_text has one compiler-bound arity in addition to its written
        // declaration. Index the typed body under its public call spelling.
        if symbol.name == "std.alloc.Allocator._split_text_whitespace" {
            lines.push(format!(
                "    {}",
                shown.replacen("_split_text_whitespace", "split_text", 1)
            ));
            continue;
        }
        // Variants and protocol requirements are public with their owner.
        let member_public = public(symbol)
            || symbol.kind == SymbolKind::Variant
            || owner.kind == SymbolKind::Protocol;
        if !member_public {
            continue;
        }
        let caller;
        let shown = if symbol.arithmetic {
            let (signature, result) = shown
                .rsplit_once(" -> Result[")
                .expect("standard arithmetic method must declare Result directly");
            let (success, _) = result
                .rsplit_once(", OverflowError[")
                .expect("standard arithmetic method must declare OverflowError directly");
            caller = format!("{signature} -> {success}  [checked overflow]");
            &caller
        } else {
            shown
        };
        let variant = symbol.kind == SymbolKind::Variant;
        match lines.last_mut() {
            Some(line) if variant && variants_of == Some(&owner.name) => {
                line.push_str(" | ");
                line.push_str(shown);
            }
            _ => lines.push(format!("    {shown}")),
        }
        variants_of = variant.then_some(&owner.name);
    }
    lines
}

fn inspect(module: &str, dir: &Path) -> (Vec<String>, Vec<String>) {
    let path = dir.join(format!("{}.plenty", module.replace('.', "_")));
    std::fs::write(&path, format!("import {module}\n")).unwrap();
    let analysis = ide::analyze(&path, None, Default::default());
    let messages = analysis
        .diagnostics
        .iter()
        .map(|d| d.message.clone())
        .collect();
    (declarations(module, &analysis.symbols), messages)
}

fn analyze(module: &str, dir: &Path) -> Vec<String> {
    let (lines, messages) = inspect(module, dir);
    assert!(messages.is_empty(), "{module}: {messages:?}");
    lines
}

/// mdBook's heading id for ``## `std.x.y` ``: punctuation is dropped.
fn anchor(module: &str) -> String {
    module
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// One module's section, starting with the blank line before its heading.
fn section(row: &Row, lines: &[String], provided: &[&str]) -> String {
    let mut text = format!("\n## `{}`\n\n{}.", row.module, row.contents);
    if row.errors != "None" {
        text.push_str(&format!(" Errors: {}.", row.errors));
    }
    text.push_str(&format!(" [Reference]({}).\n", row.link));
    if !provided.is_empty() {
        let names: Vec<String> = provided.iter().map(|n| format!("`{n}`")).collect();
        text.push_str(&format!(
            "\nCompiler-provided: {}. Their signatures are on the reference page.\n",
            names.join(", ")
        ));
    }
    if !lines.is_empty() {
        text.push_str("\n```text\n");
        for line in lines {
            text.push_str(line);
            text.push('\n');
        }
        text.push_str("```\n");
    }
    text
}

/// The page: an introduction, a module list giving each section's line
/// range (issue #578: agents read files with a line cap, so the map must
/// come first), then the sections.
fn render(rows: &[Row], listings: &[Vec<String>], provided: &[Vec<&str>]) -> String {
    let intro = "# Standard library signatures\n\n\
         <!-- Generated by tests/test_stdlib_index.rs; do not edit. -->\n\n\
         Every public declaration of each `std` module, one line each, so you can\n\
         check that an operation exists and what it returns before reading its\n\
         module page. The page states the contracts: ownership, allocation, error\n\
         variants, and limits. `pub` is omitted. Fields, methods, and variants are\n\
         indented under their owner. Summaries come from the\n\
         [module table](index.md#modules). Methods marked `[checked overflow]`\n\
         yield the listed type. A [`checked:` block](../language/03-types/numbers.md#checked-blocks)\n\
         captures their typed overflow.\n\n\
         <!-- contributors-only -->\n\
         After changing a standard module, regenerate this page with\n\
         `UPDATE_STDLIB_INDEX=1 cargo test --locked --test integration test_stdlib_index::`.\n\
         <!-- /contributors-only -->\n\n\
         ## Modules\n\n\
         Each section's lines in this file, so one module can be read alone.\n\n";
    let sections: Vec<String> = rows
        .iter()
        .zip(listings)
        .zip(provided)
        .map(|((row, lines), provided)| section(row, lines, provided))
        .collect();
    // The list has one line per module, so its length, and therefore every
    // section's position, is known before the line numbers are written.
    let mut next = intro.lines().count() + rows.len() + 1;
    let mut toc = String::new();
    for (row, text) in rows.iter().zip(&sections) {
        // Each section opens with a blank line; its range starts at the heading.
        let first = next + 1;
        let last = next + text.lines().count() - 1;
        toc.push_str(&format!(
            "- [`{}`](#{}): {first}-{last}\n",
            row.module,
            anchor(&row.module)
        ));
        next = last + 1;
    }
    let mut page = String::from(intro);
    page.push_str(&toc);
    for text in &sections {
        page.push_str(text);
    }
    page
}

/// Checks that each module list entry names the lines its section occupies.
fn check_line_ranges(page: &str, rows: &[Row]) {
    let lines: Vec<&str> = page.lines().collect();
    for (i, row) in rows.iter().enumerate() {
        let prefix = format!("- [`{}`](#", row.module);
        let entry = lines
            .iter()
            .find(|l| l.starts_with(&prefix))
            .unwrap_or_else(|| panic!("module list lacks {}", row.module));
        let (first, last) = entry.rsplit_once(": ").unwrap().1.split_once('-').unwrap();
        let (first, last): (usize, usize) = (first.parse().unwrap(), last.parse().unwrap());
        assert_eq!(lines[first - 1], format!("## `{}`", row.module));
        let after = lines.get(last).copied();
        match rows.get(i + 1) {
            Some(next) => {
                assert_eq!(
                    after,
                    Some(""),
                    "{}: range must end before a blank line",
                    row.module
                );
                assert_eq!(lines[last + 1], format!("## `{}`", next.module));
            }
            None => assert_eq!(
                last,
                lines.len(),
                "{}: last range must end the page",
                row.module
            ),
        }
    }
}

#[test]
fn unused_public_enum_methods_are_indexed() {
    let dir = tempfile::tempdir().unwrap();
    let lines = analyze("std.simd", dir.path());
    assert!(lines.iter().any(|line| line.contains("def wrapping_add(")));
    assert!(lines.iter().any(|line| line.contains("def select[")));
    assert!(!lines.iter().any(|line| line.contains("def selected(")));
}

#[test]
fn decimal_arithmetic_shows_call_site_results() {
    let dir = tempfile::tempdir().unwrap();
    let lines = analyze("std.decimal", dir.path());
    assert!(lines.iter().any(|line| line
        == "    def quantize(self, places: i64, mode: Rounding) -> Decimal  [checked overflow]"));
    assert!(lines.iter().any(|line| line
        == "    def div_rem(self, divisor: &NonZero[Decimal], mode: Rounding) -> (Decimal, Decimal)  [checked overflow]"));
    assert!(lines.iter().any(|line| line
        == "    def allocate(self, parts: Positive[i64]) -> Result[list[Decimal], AllocError]"));
}

#[test]
fn signature_index_matches_standard_sources() {
    let rows = module_table();
    let standard = ide::standard_modules();
    let mut tabled: Vec<&str> = rows.iter().map(|r| r.module.as_str()).collect();
    let mut known: Vec<&str> = standard.iter().map(|(name, _)| *name).collect();
    tabled.sort_unstable();
    known.sort_unstable();
    assert_eq!(
        tabled, known,
        "design/stdlib/index.md's module table must list every standard module once"
    );

    let dir = tempfile::tempdir().unwrap();
    let (listings, diagnostics): (Vec<Vec<String>>, Vec<Vec<String>>) =
        std::thread::scope(|scope| {
            let handles: Vec<_> = rows
                .iter()
                .map(|row| {
                    let dir = dir.path();
                    std::thread::Builder::new()
                        .stack_size(64 << 20)
                        .spawn_scoped(scope, move || inspect(&row.module, dir))
                        .unwrap()
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).unzip()
        });
    let provided: Vec<Vec<&str>> = rows
        .iter()
        .map(|row| {
            let (_, names) = standard.iter().find(|(n, _)| *n == row.module).unwrap();
            names.clone()
        })
        .collect();
    let page = render(&rows, &listings, &provided);
    check_line_ranges(&page, &rows);

    let path = book_src().join(PAGE);
    if std::env::var_os("UPDATE_STDLIB_INDEX").is_some() {
        // Declaration extraction does not require valid function bodies. Allow
        // regeneration during a coordinated language migration, but still fail
        // this test below until every module's semantic diagnostics are fixed.
        std::fs::write(&path, &page).unwrap();
    } else {
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            current == page,
            "{PAGE} is out of date; rerun with UPDATE_STDLIB_INDEX=1 (see tests/test_stdlib_index.rs)"
        );
    }
    let failures: Vec<_> = rows
        .iter()
        .zip(&diagnostics)
        .filter_map(|(row, messages)| {
            messages.first().map(|message| {
                format!(
                    "{}: {} diagnostics; first: {message}",
                    row.module,
                    messages.len()
                )
            })
        })
        .collect();
    assert!(
        failures.is_empty(),
        "standard module semantic errors:\n{}",
        failures.join("\n")
    );
}
