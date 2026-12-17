//! Developer-only experiment for issue #1107. Stop before rewriting if the
//! proof fails. The normal compiler has no scoped allocation mode or prelude.
use super::*;

mod checker;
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
    let mut plan = checker::analyze(&program)?;
    if !specialize {
        plan.ordinary.clear();
    }
    rewrite::program(&mut program, &plan);
    Ok(program)
}

fn support_function(name: &str) -> bool {
    matches!(
        name,
        "spike_bump"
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
        let program = modules::single(&source).unwrap();
        let plan = checker::analyze(&program).unwrap();
        assert_eq!(plan.ordinary.len(), 26);
        assert!(plan.selected.is_empty());
    }

    #[test]
    fn small_nested_list_destruction_matches_concrete_ownership() {
        // Enumerate concrete placements independently of the dependency
        // representation. Removing a position discharges only its payload.
        // A saved removal transfers that payload to an earlier cleanup slot.
        let selection = ["system()", "use(&a)", "use(&b)"];
        let mut checked = 0;
        for layout in 0..3_usize.pow(4) {
            let outer = layout % 3;
            let [x, y, z] = [3, 9, 27].map(|n| (layout / n) % 3);
            let mut prefix = format!(
                "def main() -> Result[(), AllocError]:\n    a = bump(8192)?\n    b = bump(8192)?\n    mut xs: list[list[i64]] = with {}:\n        []?\n",
                selection[outer]
            );
            for item in [x, y, z] {
                prefix.push_str(&format!(
                    "    with {}:\n        xs.append([1]?)?\n",
                    selection[item]
                ));
            }
            for (edit, live) in [
                ("pass", vec![x, y, z]),
                ("drop(xs.pop())", vec![x, y]),
                ("drop(xs.pop(0))", vec![y, z]),
                ("drop(xs.pop(-2))", vec![x, z]),
                ("drop(xs.pop(5))", vec![x, y, z]),
                ("xs[1] = [2]?", vec![x, z]),
                ("xs.clear()", vec![]),
                ("saved = xs.pop(0)\n    xs.clear()", vec![x]),
            ] {
                for (id, name) in [(1, "a"), (2, "b")] {
                    let source = format!("{prefix}    {edit}\n    drop({name})\n    Ok(())\n");
                    let program = modules::single(&source).unwrap();
                    let result = checker::analyze(&program);
                    if outer == id || live.contains(&id) {
                        let error = result
                            .err()
                            .unwrap_or_else(|| panic!("unsafe acceptance\n{source}"));
                        assert!(
                            error.to_string().contains(&format!(
                                "cannot destroy allocator `{name}` during explicit drop"
                            )),
                            "{error}\n{source}"
                        );
                    } else if let Err(error) = result {
                        panic!("unnecessary rejection\n{error}\n{source}");
                    }
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 1296);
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
        let plan = checker::analyze(&program).unwrap();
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
