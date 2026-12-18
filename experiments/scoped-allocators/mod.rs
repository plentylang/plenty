//! Opt-in routing for issue #1107. This pass only chooses where to pass a
//! policy. The ownership checker proves reclamation on the resulting typed IR.
use super::*;

mod plan;
mod rewrite;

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
    // Avoid loading std.alloc just to check an ordinary standalone kernel.
    // An import may contain any primitive. False positives (e.g. comments)
    // only load the prelude. Both paths always run the full proof.
    let text = std::fs::read_to_string(path)?;
    let needs_support = text
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| {
            matches!(
                word,
                "import" | "with" | "current" | "detached_copy" | "spike_alloc"
            ) || arena_arity(word).is_some()
                || support_function(word)
                || support_class(word)
        });
    let appendix = needs_support.then_some(include_str!("support.inc"));
    let mut program = modules::load_graph_with(path, graph, true, appendix, false)?;
    let mut plan = plan::analyze(&mut program)?;
    if !specialize {
        plan.ordinary.retain(|name| plan.addresses.contains(name));
    }
    rewrite::program(&mut program, &plan);
    Ok(program)
}

fn support_function(name: &str) -> bool {
    matches!(
        name,
        "spike_bump"
            | "spike_budget"
            | "spike_pool"
            | "spike_current"
            | "spike_box"
            | "spike_trace"
            | "spike_detach"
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
        "std.url.parse" => "std.url.parse_in",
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
        ("collect", 0) => "collect_in",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let plan = plan::analyze(&mut program).unwrap();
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
    with bump(4096)? as storage:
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
    second = middle(3)?
    Ok(())
"#;
        let mut program = modules::single(source).unwrap();
        let plan = plan::analyze(&mut program).unwrap();
        assert_eq!(
            plan.selected,
            HashSet::from_iter(["build".into(), "middle".into(), "alternate".into()])
        );
        rewrite::program(&mut program, &plan);
        for (name, count) in [
            ("main", 0),
            ("local", 0),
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
