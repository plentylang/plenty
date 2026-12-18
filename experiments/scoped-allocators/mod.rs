//! Opt-in scoped defaults and isolated scratch blocks for issue #1109.
use super::*;

use modules::scoped::LocalUses;

mod plan;
mod rewrite;
pub(super) mod scratch;

pub(super) fn load(
    path: &std::path::Path,
    graph: Option<&crate::project::SourceGraph>,
    specialize: bool,
) -> Result<modules::Resolved> {
    let single;
    let graph = if let Some(graph) = graph {
        graph
    } else {
        single = modules::file_graph(path, None)?.1;
        &single
    };
    let (mut program, locals) = modules::scoped::load(path, graph)?;
    let mut plan = plan::analyze(&mut program, locals)?;
    if !specialize {
        plan.ordinary.retain(|name| plan.addresses.contains(name));
    }
    rewrite::program(&mut program, &plan);
    Ok(program)
}

pub(super) fn reserved(name: &str) -> bool {
    support_function(name) || support_class(name)
}

pub(super) fn source_name(name: &str) -> &str {
    name.trim_end_matches("$selected")
        .trim_end_matches("$dispatch")
}

// Before name resolution, only unqualified calls can name an experiment
// primitive. An explicit import like "from std.alloc import budget" wins.
pub(super) fn needs_support(f: &mut Function, imported: impl Fn(&str) -> bool) -> bool {
    rewrite::routes(f, &mut HashSet::default(), &LocalUses::default())
        .calls
        .iter()
        .any(|(name, _)| {
            !name.contains('.')
                && (arena_arity(name).is_some()
                    || matches!(
                        name.as_str(),
                        "current" | "use" | "system" | "scratch" | "promote"
                    ))
                && !imported(name)
        })
}

fn support_function(name: &str) -> bool {
    matches!(
        name,
        "spike_bump"
            | "spike_budget"
            | "spike_pool"
            | "spike_current"
            | "spike_promote"
            | "spike_box"
            | "spike_trace"
            | "spike_spare"
            | "spike_spare_block"
            | "spike_register"
    )
}

fn support_class(name: &str) -> bool {
    matches!(
        name,
        "SpikeSelection" | "SpikeBump" | "SpikeTrace" | "SpikeSpare"
    )
}

// Unresolved experiment primitives in a dependency have its module prefix.
fn special(name: &str, primitive: &str) -> bool {
    name.rsplit('.').next() == Some(primitive) && !name.starts_with("std.")
}

fn arena_arity(name: &str) -> Option<usize> {
    if special(name, "bump") || special(name, "budget") {
        Some(1)
    } else if special(name, "pool") || special(name, "trace") || special(name, "spare") {
        Some(2)
    } else {
        None
    }
}

fn selected_function(name: &str) -> Option<&'static str> {
    Some(match name {
        "std.fmt.string_formatter" => "std.fmt.string_formatter_in",
        "std.fmt.finish" => "std.fmt.finish_in",
        "std.url.parse" => "std.url.parse_in",
        "std.url.encode_bytes" => "std.url.encode_bytes_in",
        "std.url.decode_bytes" => "std.url.decode_bytes_in",
        "std.url.encode" => "std.url.encode_in",
        "std.url.decode" => "std.url.decode_in",
        "std.url.query_pairs" => "std.url.query_pairs_in",
        "std.url.query_text" => "std.url.query_text_in",
        "std.json.encode" => "std.json.encode_in",
        "std.json.encode_text" => "std.json.encode_text_in",
        "std.json.encoder" => "std.json.encoder_in",
        _ => return None,
    })
}

fn selected_method(name: &str, arity: usize) -> Option<&'static str> {
    Some(match (name, arity) {
        ("most_common", _) => "most_common_in",
        ("least_common", _) => "least_common_in",
        ("next", 0) => "next_in",
        ("get", 2) => "get_in",
        ("column_name", 1) => "column_name_in",
        ("text", 1) => "text_in",
        ("blob", 1) => "blob_in",
        ("optional_text", 1) => "optional_text_in",
        ("optional_blob", 1) => "optional_blob_in",
        ("collect", 0) => "collect_in",
        ("to_string", 0) => "to_string_in",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_imports_and_retained_handles_do_not_install_the_prelude() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.plenty");
        for (import, call) in [
            ("import std.alloc as alloc", "alloc.budget"),
            ("from std.alloc import budget", "budget"),
        ] {
            std::fs::write(
                &path,
                format!(
                    r#"{import}
from std.alloc import system

def main() -> Result[(), AllocError]:
    # with use(&provider):
    provider = {call}(&system(), 8192)?
    Ok(())
"#
                ),
            )
            .unwrap();
            let program = load(&path, None, true).unwrap();
            assert!(!program.functions.iter().any(|f| support_function(&f.name)));
            assert!(!program.classes.iter().any(|c| support_class(&c.name)));
        }
    }

    #[test]
    fn repeated_calls_do_not_expand_the_whole_dynamic_tree() {
        let mut source = String::from("def f0(x: i64) -> i64:\n    x\n");
        for i in 1..=24 {
            let prev = i - 1;
            source.push_str(&format!(
                "\ndef f{i}(x: i64) -> i64:\n    f{prev}(f{prev}(x))\n"
            ));
        }
        source.push_str("\ndef main() -> ():\n    drop(f24(1))\n");
        let mut program = modules::single(&source).unwrap();
        let plan = plan::analyze(&mut program, LocalUses::default()).unwrap();
        assert_eq!(plan.ordinary.len(), 26);
        assert!(plan.selected.is_empty());
    }

    #[test]
    fn only_a_path_to_an_inherited_factory_needs_an_argument() {
        let source = r#"
def identity(i: i64) -> i64:
    i

def build(i: i64) -> Result[list[i64], AllocError]:
    [identity(i)]

def local() -> Result[(), AllocError]:
    storage = bump(4096)?
    with use(&storage):
        rows = build(1)?
    Ok(())

def temporary() -> Result[(), AllocError]:
    with scratch(4096)?:
        rows = build(1)?
    Ok(())

def middle(i: i64) -> Result[list[i64], AllocError]:
    build(identity(i))

def alternate(i: i64) -> Result[list[i64], AllocError]:
    build(identity(i))

def main() -> Result[(), AllocError]:
    a = bump(4096)?
    with use(&a):
        first = middle(2)?
        cached = alternate(2)?
        local()?
        temporary()?
    second = middle(3)?
    Ok(())
"#;
        let mut program = modules::single(source).unwrap();
        let plan = plan::analyze(&mut program, LocalUses::default()).unwrap();
        assert_eq!(
            plan.selected,
            HashSet::from_iter([
                "build".into(),
                "middle".into(),
                "alternate".into(),
                "temporary".into()
            ])
        );
        rewrite::program(&mut program, &plan);
        for (name, count) in [
            ("main", 0),
            ("local", 0),
            // Only scratch needs the caller's policy for arena setup.
            ("temporary", 1),
            ("identity", 1),
            ("alternate", 2),
            ("middle", 1),
            ("middle$selected", 2),
            ("build", 1),
            ("build$selected", 2),
        ] {
            let f = program.functions.iter().find(|f| f.name == name).unwrap();
            assert_eq!(f.inputs.len(), count, "{name}");
        }
    }
}
