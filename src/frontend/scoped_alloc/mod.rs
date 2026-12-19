//! Resolve allocator selection before generic specialization.
use super::*;

use modules::scoped::LocalUses;

mod native;
mod plan;
mod rewrite;
pub(super) use rewrite::check_binding;
#[cfg(feature = "scoped-alloc-spike")]
#[path = "../../../experiments/scoped-allocators/scratch.rs"]
pub(super) mod scratch;

#[cfg(feature = "scoped-alloc-spike")]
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
    let (loader, at) = modules::read_graph(path, graph, None, false)?;
    modules::scoped::resolve(loader, at, true, true, specialize)
}

pub(super) fn select(
    mut program: modules::Resolved,
    locals: LocalUses,
    specialize: bool,
) -> Result<modules::Resolved> {
    let mut plan = plan::analyze(&mut program, locals)?;
    if !specialize {
        plan.ordinary.retain(|name| plan.addresses.contains(name));
    }
    rewrite::program(&mut program, &plan);
    Ok(program)
}

pub(super) const DISPATCH: &str = "$scoped.dispatch";

pub(super) fn reserved(name: &str, experimental: bool) -> bool {
    matches!(name, "$scoped.current" | "$scoped.selection" | DISPATCH)
        || experimental && (name == "spike_promote" || example_provider(name).is_some())
}

pub(super) fn source_name(name: &str) -> &str {
    name.trim_end_matches("$selected")
}

pub(super) const PRIMITIVES: &str = "$allocator";

pub(super) fn primitive(name: &str, experimental: bool) -> bool {
    if !experimental {
        return matches!(name, "use" | "system" | "current");
    }
    matches!(
        name,
        "bump"
            | "trace"
            | "spare"
            | "current"
            | "use"
            | "system"
            | "scratch"
            | "scratch_space"
            | "promote"
    )
}

// Before resolution, look for potential uses to decide whether to load
// the prelude. Only the resolver can identify an unbound call.
pub(super) fn needs_support(
    f: &mut Function,
    experimental: bool,
    bound: impl Fn(&str) -> bool,
) -> bool {
    let routes = rewrite::routes(f, &mut HashSet::default(), &LocalUses::default());
    std::iter::once(&routes)
        .chain(routes.anonymous.iter().map(|(_, r)| r))
        .flat_map(|r| &r.calls)
        .any(|(name, _)| primitive(name, experimental) && !bound(name))
}

fn example_provider(name: &str) -> Option<&'static str> {
    match name {
        "SpikeBump" | "spike_bump" => Some("bump"),
        "SpikeTrace" | "spike_trace" => Some("trace"),
        "SpikeSpare" | "spike_spare" | "spike_spare_block" | "spike_register" => Some("spare"),
        _ => None,
    }
}

fn special(name: &str, primitive: &str) -> bool {
    name.split_once('.') == Some((PRIMITIVES, primitive))
}

fn arena_arity(name: &str) -> Option<usize> {
    if special(name, "bump") {
        Some(1)
    } else if special(name, "trace") || special(name, "spare") {
        Some(2)
    } else {
        None
    }
}

#[cfg(all(test, feature = "scoped-alloc-spike"))]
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

def use(size: i64) -> i64:
    size

def main() -> Result[(), AllocError]:
    # with use(&provider):
    provider = {call}(&system(), use(8192))?
    Ok(())
"#
                ),
            )
            .unwrap();
            let program = load(&path, None, true).unwrap();
            assert!(!program.functions.iter().any(|f| reserved(&f.name, true)));
            assert!(!program.classes.iter().any(|c| reserved(&c.name, true)));
        }
    }

    #[test]
    fn using_one_provider_does_not_register_the_other_examples() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.plenty");
        for (factory, expected) in [
            ("alloc.system()", None),
            ("trace(\"test\", 0)?", Some("trace")),
            ("bump(4096)?", Some("bump")),
            ("spare(1, 0)?", Some("spare")),
        ] {
            std::fs::write(
                &path,
                format!("import std.alloc as alloc\ndef main() -> Result[(), AllocError]:\n    with use({factory}):\n        drop([1]?)\n    Ok(())\n"),
            ).unwrap();
            let program = load(&path, None, true).unwrap();
            let examples: Vec<_> = program
                .classes
                .iter()
                .filter_map(|c| example_provider(&c.name))
                .collect();
            assert_eq!(examples, expected.as_slice());
            assert!(
                program
                    .functions
                    .iter()
                    .filter_map(|f| example_provider(&f.name))
                    .all(|name| Some(name) == expected)
            );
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
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.arena");
        std::fs::write(&path, source).unwrap();
        let (_, graph) = modules::file_graph(&path, None).unwrap();
        let program = load(&path, Some(&graph), true).unwrap();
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
