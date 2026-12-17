//! Experimental compiler only. Negative cases exercise the static pass;
//! positive cases run through normal ownership checks and the native runtime.
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

fn case(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("experiments/scoped-allocators/cases/{name}.arena")),
    )
    .unwrap()
}

fn check(source: &str) -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.arena");
    std::fs::write(&path, source).unwrap();
    plenty::scoped_alloc_spike(&path, None, None, &Default::default(), true)
        .map_err(|e| e.to_string())
}

fn reject(source: &str, reasons: &[&str]) {
    let error = check(source).expect_err(source);
    for expected in reasons {
        assert!(
            error.contains(expected),
            "expected {expected:?} in {error}\n{source}"
        );
    }
}

fn program(body: &str) -> String {
    let mut source = String::from("def main() -> Result[(), AllocError | IoError]:\n");
    for line in body.lines() {
        source.push_str(&format!("    {line}\n"));
    }
    source.push_str("    Ok(())\n");
    source
}

fn native(source: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.arena");
    let exe = dir.path().join("test");
    std::fs::write(&path, source).unwrap();
    plenty::scoped_alloc_spike(&path, None, Some(&exe), &Default::default(), true)
        .unwrap_or_else(|e| panic!("{source}\n{e}"));
    run(source, &exe)
}

fn run(source: &str, exe: &Path) -> String {
    let output = Command::new(exe).output().unwrap();
    assert!(output.status.success(), "{source}\n{output:?}");
    let out = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.stderr, b"", "{out}");
    balanced(&out);
    out
}

/// Low bits of the granted extent encode a per-parent sequence number.
/// Check the identity, not just totals: a double release could otherwise
/// cancel a leak. 'baseline' is printed immediately after the designated drop.
fn balanced(out: &str) {
    let mut live = BTreeMap::new();
    // Every provider that granted storage must run its destructor too.
    // A leaked shared handle can outlast perfectly balanced requests.
    let mut providers = std::collections::BTreeSet::new();
    let mut bytes = 0;
    for line in out.lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        let number = |word: &str| word.parse::<usize>().unwrap();
        match words.as_slice() {
            ["grant", label, seq, request, size] => {
                providers.insert(*label);
                let size = number(size);
                assert!(size >= number(request));
                assert_eq!(size % 64, number(seq) % 64);
                assert_eq!(live.insert((*label, size), number(seq)), None, "{line}");
                bytes += size;
            }
            ["free", label, size] => {
                let size = number(size);
                assert!(live.remove(&(*label, size)).is_some(), "{line}");
                bytes -= size;
            }
            ["destroy", label] => {
                providers.remove(*label);
                assert!(!live.keys().any(|(l, _)| l == label), "{line}: {live:?}")
            }
            ["baseline"] => assert_eq!((live.len(), bytes), (0, 0), "{live:?}"),
            _ => {}
        }
    }
    assert_eq!((live.len(), bytes), (0, 0), "{live:?}");
    assert!(
        providers.is_empty(),
        "providers never destroyed: {providers:?}"
    );
}

#[test]
fn ordinary_frontend_does_not_install_the_experimental_prelude() {
    let source = program("pool = bump(4096)?\nwith use(&pool):\n    xs = [1]?");
    check(&source).unwrap();
    let error = plenty::check_source(&source).unwrap_err().to_string();
    assert!(error.contains("bump"), "{error}");
}

#[test]
fn reclamation_after_explicit_drop_and_all_partial_exits() {
    let out = native(&case("reclaim"));
    assert_eq!(out.matches("baseline\n").count(), 1000);
    for iteration in out.split("baseline\n").take(1000) {
        assert_eq!(iteration.matches("grant parent ").count(), 3);
        assert_eq!(iteration.matches("free parent ").count(), 3);
    }
    let partial = native(&case("partial"));
    assert_eq!(partial.matches("True\nbaseline\n").count(), 6000);
    for n in 1..=3 {
        assert_eq!(
            partial.matches(&format!("refuse setup {n}\n")).count(),
            1000
        );
    }
    let exhaustion = native(&case("exhaust"));
    let count = exhaustion
        .lines()
        .find_map(|s| s.strip_prefix("full "))
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!((1..=256).contains(&count));
    let stacked = native(&case("stacked"));
    assert!(stacked.contains("destroy child\nfree parent "));
    assert!(stacked.ends_with("baseline\ndestroy parent\n"));
    let moved = native(&case("move"));
    assert_eq!(moved.matches("True\nbaseline\n").count(), 2);
}

#[test]
fn owner_scope_rejects_dependent_tails_and_reuses_pool_storage() {
    let output = native(&case("shorthand"));
    let mut parts = output.split("baseline\n");
    assert_eq!(parts.next().unwrap().matches("grant parent ").count(), 3);
    assert_eq!(parts.next().unwrap().matches("grant parent ").count(), 9);
    assert_eq!(parts.next(), Some("destroy parent\n"));
    let result = program("rows = with bump(8192)? as short:\n    [1, 2]?\nprint(rows)?");
    reject(
        &result,
        &["arena scope exit", "allocator `short`", "escaping value"],
    );
    let independent = result.replace("    [1, 2]?", "    with system():\n            [1, 2]?");
    assert_eq!(native(&independent), "[1, 2]\n");
    reject(&program("a = bump(4096)?\na.reset()"), &["cannot reset"]);
}

#[test]
fn nested_selection_growth_moves_and_exit_edges() {
    let source = case("basic");
    let out = native(&source);
    assert!(out.contains("[4, 5, 7, 1, 2, 3, 123]\n"));
    assert_eq!(out.matches("grant B ").count(), 3);
    assert!(out.contains("grant A 6 "));
    assert!(out.ends_with("destroy A\ndestroy B\n[8]\n"));
    reject(
        &source.replace("    drop(y)\n", ""),
        &["allocator `other`", "`y`", "explicit drop", "`make`"],
    );
    // A move into a newer slot also changes lexical cleanup on a later '?'.
    reject(
        &source.replace("reserve(1024).unwrap()", "reserve(1024)?"),
        &["error propagation", "`y`"],
    );
    let exits = native(&case("exits"));
    for (name, count) in [("inner", 6), ("early", 3), ("fail", 2), ("outer", 3)] {
        assert_eq!(
            exits.matches(&format!("grant {name} ")).count(),
            count,
            "{exits}"
        );
    }
    assert!(exits.ends_with("destroy inner\ndestroy outer\n[7]\n"));
    let system = native(&case("system"));
    assert_eq!(system.matches("grant arena ").count(), 6);
    assert_eq!(system.matches("grant pass ").count(), 3);
    assert!(system.ends_with("destroy pass\n[2]\n"));
}

#[test]
fn ordinary_handles_can_relocate_and_die_before_their_allocations() {
    let source = case("retained");
    let out = native(&source);
    assert!(out.contains("grant parent 8 "));
    assert!(out.ends_with("destroy parent\nbaseline\n"));
    // A refused append consumes the provider before values can be dropped.
    reject(
        &source.replace("alloc.budget", "budget"),
        &["allocator `provider`", "failed insertion", "`values`"],
    );
    reject(
        &source.replace("    drop(values)\n", ""),
        &["allocator `parent`", "`values`"],
    );
}

#[test]
fn shared_backing_and_detachment_include_each_element() {
    let names = case("format");
    let out = native(&names);
    assert_eq!(out.matches("grant scratch ").count(), 21);
    assert_eq!(out.matches("grant output ").count(), 6);
    assert!(out.contains("destroy scratch\n[\"independent long string number 0\""));
    let shallow = names.replace("detached_copy(&source)", "copy(source)");
    reject(
        &shallow,
        &[
            "allocator `scratch`",
            "durable[..]",
            "may depend",
            "shared backing",
        ],
    );
    // Keep scratch alive for the control. Only the outer list is new.
    // Each shared text block is released after the durable list is read.
    let retained = native(
        &shallow
            .replace("    drop(scratch)\n", "")
            .replace("    drop(durable)", "    drop(durable)\n    drop(scratch)"),
    );
    assert_eq!(retained.matches("grant output ").count(), 3);
    let (_, after_read) = retained.split_once("number 2\"]\n").unwrap();
    assert_eq!(after_read.matches("free scratch ").count(), 3);
    let refusal = native(&case("detach_failure"));
    assert!(refusal.contains("refuse out 5\n"));
    assert!(refusal.contains("destroy out\n[\"long temporary name 0\""));
    let captured = native(&case("captured"));
    assert_eq!(captured.matches("grant caller ").count(), 4);
    let source = case("independent");
    assert!(
        native(&source).contains("destroy scratch\nindependent output long temporary name 123")
    );
    reject(
        &source.replace(
            "f\"independent output {source[index[0]]}\"?",
            "source[index[0]]",
        ),
        &["result.name", "allocator `scratch`", "transform"],
    );
    reject(
        &source.replace("    drop(index)\n", ""),
        &["allocator `scratch`", "`index`", "build_index"],
    );
    let source = case("text");
    let text = native(&source);
    assert_eq!(text.matches("grant text ").count(), 2);
    assert!(text.contains("long string and another one again"));
    reject(
        &source.replace("    drop(first)\n", ""),
        &["allocator `a`", "`first`"],
    );
}

#[test]
fn distinct_owners_aggregate_paths_and_implicit_destruction() {
    let decl = "a = bump(8192)?\nb = bump(8192)?\nxs = with use(&a):\n    [1, 2]?\n";
    check(&program(&format!("{decl}drop(b)\ndrop(xs)\ndrop(a)"))).unwrap();
    reject(
        &program(&format!("{decl}pair = (xs, 1)\ndrop(a)")),
        &["allocator `a`", "pair.0"],
    );
    reject(
        &program("a = bump(4096)?\nwith use(&a):\n    drop(a)"),
        &["active selection"],
    );
    reject(
        &program("a = bump(4096)?\nb = bump(&a, 512)?\ndrop(a)"),
        &["`b` depends"],
    );
    reject(
        &program("mut x = [1]?\na = bump(4096)?\nx = with use(&a):\n    [42]?"),
        &["implicit return", "`x`"],
    );
    reject(
        &program("mut a = bump(4096)?\nx = with use(&a):\n    [42]?\na = bump(2048)?"),
        &["replacement", "`x`"],
    );
    check(&program("a = bump(4096)?\ndoc = (a, 1)")).unwrap();
    reject(
        &program("a = bump(4096)?\nb = a.share()"),
        &["retained handle"],
    );
    reject(
        &program("a = bump(4096)?\nwith use(&a):\n    b = a"),
        &["cannot move"],
    );
}

#[test]
fn collection_contents_can_be_discharged_without_forgetting_outer_storage() {
    let dictionary = case("dictionary");
    let out = native(&dictionary);
    assert!(out.ends_with("destroy A\ndestroy B\n"));
    let early = dictionary.replace("    drop(second)\n", "");
    reject(&early, &["allocator `a`", "second", "classify"]);
    reject(
        &early.replace("    drop(a)\n", ""),
        &["allocator `b`", "second"],
    );
    let source = case("discharge");
    assert_eq!(native(&source), "0\n");
    reject(
        &source.replace("    drop(record)\n", ""),
        &["allocator `a`", "record"],
    );
    reject(
        &source.replace("    results.clear()\n", ""),
        &["allocator `b`", "results[0].name"],
    );
    reject(
        &program("a = bump(4096)?\nmut xs = with use(&a):\n    [1]?\nxs.clear()\ndrop(a)"),
        &["`xs` depends"],
    );
    let mixed = "a = bump(4096)?\nmut xs: list[list[i64]] = []?\nwith use(&a):\n    xs.append([1]?)?\nxs.append([2]?)?\ndrop(xs.pop())\ndrop(a)";
    reject(&program(mixed), &["xs[0]"]);
    let conditional = "a = bump(4096)?\nmut xs: list[list[i64]] = []?\nif len(xs) == 0:\n    with use(&a):\n        xs.append([1]?)?\ndrop(a)";
    reject(&program(conditional), &["xs[0]"]);
    let looped = conditional.replace("if len(xs) == 0:", "for i in range(40):");
    reject(&program(&looped), &["xs[..]", "may depend"]);
    check(&program(&looped.replace("drop(a)", "xs.clear()\ndrop(a)"))).unwrap();
    check(&program(&mixed.replace("xs.pop()", "xs.pop(0)"))).unwrap();
    reject(
        &program(&mixed.replace("xs.pop()", "xs.pop(len(xs))")),
        &["xs[0]", "depends"],
    );
    reject(
        &program(&mixed.replace("xs.pop()", "xs.pop(len(\"abc\"))")),
        &["xs[0]", "depends"],
    );
    reject(
        &program(&mixed.replace("xs.pop()", "xs.pop(len(f\"{123}\"?))")),
        &["xs[..]", "may depend"],
    );
    let replaced = case("replace");
    let out = native(&replaced);
    assert!(out.contains("destroy A\npermanent [\"fresh\", \"second\"]"));
    reject(
        &replaced.replace("    drop(previous)\n", ""),
        &["allocator `a`", "previous"],
    );
    reject(
        &replaced.replace(
            "    previous = replace(names[0], \"fresh\")",
            "    previous = \"no transfer\"",
        ),
        &["allocator `a`", "names[0]"],
    );
    check(&replaced.replace(
        "previous = replace(names[0], \"fresh\")",
        "previous = names.pop(0).unwrap()",
    ))
    .unwrap();
}

#[test]
fn dictionary_lookup_can_share_a_value_or_its_fallback() {
    let lookup = case("lookup");
    let output = native(&lookup);
    assert!(output.contains("destroy B\nshared record number 42\nfree A "));
    assert!(output.ends_with("destroy A\nbaseline\n"));
    reject(
        &lookup.replace("    drop(saved)\n", ""),
        &[
            "allocator `a`",
            "`saved` may depend",
            "stored value or fallback",
        ],
    );
    reject(
        &lookup.replace("    names.clear()\n", ""),
        &["allocator `a`", "names[\"row\"]", "inserted into a table"],
    );
    // Both get(key, default) and Store.get(table, key) take two arguments.
    // Even a root lookup can keep a shared string alive past its table.
    for body in [
        r#"names = with use(&a):
    {"row": f"shared record number {42}"?}?
saved = names.get("row", "missing")"#,
        r#"names = {"row": "constant"}?
other = with use(&a):
    f"shared record number {42}"?
saved = names.get("absent", other)
drop(other)"#,
    ] {
        let prefix = format!("a = trace(\"A\", 0)?\n{body}\ndrop(names)");
        reject(
            &program(&format!("{prefix}\ndrop(a)\nprint(saved)?")),
            &["allocator `a`", "`saved` may depend"],
        );
        let safe = program(&format!("{prefix}\nprint(saved)?\ndrop(saved)\ndrop(a)"));
        let output = native(&safe);
        assert!(output.contains("shared record number 42\nfree A "));
        assert!(output.ends_with("destroy A\n"));
    }
}

#[test]
fn live_blocks_views_and_captured_handles_prevent_release() {
    let source = program(
        "a = budget(4096)?\nmut block = a.block(&spike_alloc.layout(16).unwrap())?\ntail = block.split_off(5)\ndrop(block)\ndrop(a)",
    );
    reject(&source, &["allocator `a`", "tail"]);
    check(&source.replace("    drop(a)", "    drop(tail)\n    drop(a)")).unwrap();
    let source =
        program("a = budget(4096)?\nxs = with use(&a):\n    [1, 2]?\nv = &xs[1:]\ndrop(a)");
    // The view borrows xs. Its owner is what requires release.
    reject(&source, &["allocator `a`", "`xs`"]);
    let source = program(
        "a = budget(4096)?\nsaved = with use(&a):\n    current()\nalias = saved.share()\ndrop(saved)\ndrop(a)",
    );
    reject(&source, &["allocator `a`", "alias"]);
    check(&source.replace("    drop(a)", "    drop(alias)\n    drop(a)")).unwrap();
    reject(
        &program(
            "a = budget(4096)?\nwith use(&a):\n    capture = current()\n    with system():\n        drop(a)",
        ),
        &["cannot move `a`", "active selection"],
    );
}

#[test]
fn refusal_in_an_element_releases_hidden_display_owners_before_the_context() {
    // At request 10 the first text is already in the list. The implicit
    // error return must drop both hidden display handles before inner.
    let source = r#"def build() -> Result[(), AllocError]:
    outer = trace("outer", 0)?
    inner = trace("inner", 10)?
    with use(&inner):
        values = [f"long temporary name {i}"? for i in range(3)]?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    print(build().is_err())?
    print("baseline")?
    Ok(())
"#;
    let out = native(source);
    let (_, after) = out.split_once("refuse inner 10\n").unwrap();
    assert!(after.starts_with("free inner "));
    assert!(after.ends_with("destroy inner\ndestroy outer\nTrue\nbaseline\n"));
}

#[test]
fn refusal_before_display_operands_keeps_unmoved_sources_live() {
    let prefix =
        "a = trace(\"A\", 0)?\nb = trace(\"B\", 1)?\nvalues = with use(&a):\n    [1, 2, 3]?";
    let refused = format!("{prefix}\nresult = with use(&b):\n    [values]\ndrop(result)");
    reject(
        &program(&format!("{refused}\ndrop(a)")),
        &["allocator `a`", "`values`", "may depend"],
    );
    // The failed outer reserve skips the move. The source really is cleaned
    // up after the marker at function exit, even with no later source read.
    let control = native(&program(&format!("{refused}\nprint(\"after refusal\")?")));
    assert!(control.contains("refuse B 1\nafter refusal\nfree A "));
    assert!(control.ends_with("destroy B\ndestroy A\n"));
    let propagated = format!("{prefix}\nother = a\nouter = [values]?\ndrop(outer)\ndrop(other)");
    reject(
        &program(&propagated),
        &["error propagation", "allocator `other`", "`values`"],
    );
    // On success the move did happen. Early release is legal after the
    // outer collection is destroyed, in the original declaration order.
    check(&program(&format!(
        "{prefix}\nouter = [values]?\ndrop(outer)\ndrop(a)"
    )))
    .unwrap();
}

#[test]
fn previously_rejected_safe_programs_pass_both_ownership_checks() {
    // The ten original conservative rejections have independent B13 controls.
    let safe = [
        (
            "recursion",
            "def step(done: bool) -> i64:\n    if done:\n        return 1\n    step(True)\n",
            "drop(step(False))",
        ),
        (
            "function value",
            "def id(n: i64) -> i64:\n    n\n",
            "f = id\ndrop(f(1))",
        ),
        (
            "callback",
            "def id(n: i64) -> i64:\n    n\n\ndef apply[F: Callable[[i64], i64]](f: &F) -> i64:\n    f(42)\n",
            "drop(apply(&id))",
        ),
        (
            "closure",
            "",
            "i = 1\nf = def [i]() -> i64:\n    i\ndrop(f())",
        ),
        (
            "generator",
            "def produce() -> Generator[i64]:\n    yield 1\n",
            "drop(produce())",
        ),
        (
            "worker",
            "def work() -> ():\n    pass\n",
            "with spawn(work).unwrap() as task:\n    task.join()",
        ),
        (
            "safe field order",
            "class Document:\n    nodes: list[i64]\n    arena: alloc.Allocator\n",
            "a = budget(4096)?\nnodes = a.list_with_capacity[i64](1)?\ndoc = Document(nodes, a)\ndrop(doc)",
        ),
        (
            "relocation",
            "",
            "a = budget(4096)?\nmut handles: list[alloc.Allocator] = []?\nhandles.append(a)?",
        ),
        (
            "loop precision",
            "",
            "a = budget(4096)?\nmut xs: list[list[i64]] = []?\nfor i in range(8):\n    xs.append([i]?)?\nxs.append(a.list_with_capacity[i64](1)?)?\ndrop(xs.pop())\ndrop(a)",
        ),
        (
            "conditional",
            "",
            "a = budget(4096)?\nmut xs: list[list[i64]] = []?\nif False:\n    xs.append(a.list_with_capacity[i64](1)?)?\ndrop(a)",
        ),
    ];
    for (name, header, body) in safe {
        let src = format!("import std.alloc as alloc\n{header}\n{}", program(body));
        let control = src.replace("budget(4096)", "alloc.budget(&alloc.system(), 4096)");
        plenty::check_source(&control)
            .unwrap_or_else(|e| panic!("{name} control failed\n{e}\n{control}"));
        check(&src).unwrap_or_else(|e| panic!("{name} failed\n{e}\n{src}"));
    }
    // This order would also destroy the provider before its sibling.
    reject(
        &format!(
            "import std.alloc as alloc\nclass Document:\n    arena: alloc.Allocator\n    nodes: list[i64]\n\n{}",
            program(
                "a = budget(4096)?\nnodes = a.list_with_capacity[i64](1)?\ndoc = Document(a, nodes)"
            )
        ),
        &["doc.arena", "pending value", "depends"],
    );
}

#[test]
fn recursive_and_indirect_effects_are_relative_to_each_callers_policy() {
    for (name, expected) in [("recursion", "[0] [0]\n"), ("callback", "[1] [2] [3]\n")] {
        let source = case(name);
        let out = native(&source);
        assert!(out.contains(expected));
        assert_eq!(out.matches("grant A ").count(), 3);
        assert_eq!(out.matches("grant B ").count(), 3);
        for (binding, owner) in [("x", "a"), ("y", "b")] {
            reject(
                &source.replace(&format!("    drop({binding})\n"), ""),
                &[
                    &format!("allocator `{owner}`"),
                    &format!("`{binding}`"),
                    "returned this backing",
                ],
            );
        }
    }
}

#[test]
fn closures_retain_construction_policy_and_write_through_borrowed_captures() {
    let source = case("closure");
    let out = native(&source);
    assert!(out.contains("destroy B\n[1]\nfree A "));
    assert!(!out.contains("grant B"));
    reject(
        &source.replace("    drop(f)\n", ""),
        &["allocator `a`", "f.allocator"],
    );
    reject(
        &source.replace("    drop(x)\n", ""),
        &["allocator `a`", "`x`", "closure"],
    );
    let source = case("capture_write");
    assert!(native(&source).contains("[\"long string 42\"]\nfree A "));
    reject(
        &source.replace("    xs.clear()\n", ""),
        &["xs[0]", "`closure` wrote to `xs`"],
    );
}

#[test]
fn a_known_suffix_can_be_replaced_and_removed_after_a_loop_in_another_function() {
    let source = case("suffix");
    let out = native(&source);
    assert!(out.ends_with("destroy B\nbaseline\n41\n"));
    reject(
        &source.replace("    drop(old)\n", ""),
        &["allocator `a`", "`old`"],
    );
    reject(
        &source.replace("    drop(xs.pop())\n", ""),
        &["allocator `b`", "xs[-1]"],
    );
    reject(
        &source.replace("replace(xs[-2]", "replace(xs[-1]"),
        &["allocator `a`", "xs[-2]"],
    );
}

#[test]
fn returned_records_move_distinct_rights_and_release_in_field_order() {
    let source = case("document");
    let out = native(&source);
    assert!(out.contains("destroy two\n[1]\nfree one "));
    assert!(out.ends_with("destroy one\nbaseline\n"));
    reject(
        &source.replace("    drop(nodes)\n", ""),
        &["doc.arena", "replacement", "`nodes`"],
    );
    reject(
        &source.replace("    nodes = doc.nodes\n    drop(nodes)\n", ""),
        &["doc.arena", "doc.nodes"],
    );
    let source = case("initializer");
    assert!(native(&source).ends_with("destroy A\nTrue\nbaseline\n"));
    // Both layouts are safe after full construction. A later failing
    // argument drops pending operands in reverse evaluation order.
    let bad = source
        .replace(
            "    ok: i64\n    arena: alloc.Allocator",
            "    arena: alloc.Allocator\n    ok: i64",
        )
        .replace("nodes, last()?, a", "nodes, a, last()?");
    reject(
        &bad,
        &["partial initialization", "pending value", "allocator `a`"],
    );
}

#[test]
fn relocating_an_allocator_does_not_change_its_identity() {
    let source = case("relocation");
    let out = native(&source);
    assert!(out.contains("[1, 2, 3]\nfree A "));
    assert_eq!(out.matches("grant A ").count(), 5);
    reject(
        &source.replace("    drop(values)\n", ""),
        &["handles[0]", "`values`"],
    );
    reject(
        &source.replace("    drop(values)", "    handles.clear()\n    drop(values)"),
        &["clear", "`values`"],
    );
    reject(
        &source.replace(
            "    drop(values)",
            "    drop(handles.pop())\n    drop(values)",
        ),
        &["explicit drop", "`values`"],
    );
}

#[test]
fn suspended_frames_and_yielded_values_have_separate_dependencies() {
    let source = case("generator");
    let out = native(&source);
    assert!(out.contains("destroy B\n[1]\nfree A "));
    assert!(!out.contains("grant B"));
    reject(
        &source.replace("    drop(it)\n", ""),
        &["generator", "`it`"],
    );
    reject(
        &source.replace("    drop(item)\n", ""),
        &["`item`", "yielded"],
    );
    let early = source.replace("next(it).unwrap()", "9");
    assert!(!native(&early).contains("grant "));
    // An unstarted producer keeps the handle even before any allocation.
    reject(&early.replace("    drop(it)\n", ""), &["`it`", "generator"]);
    let local = r#"def produce() -> Generator[list[i64]]:
    a = trace("inside", 0).unwrap()
    item = a.list_with_capacity[i64](8).unwrap()
    yield item

def main() -> ():
    mut it = produce()
    x = next(it).unwrap()
    drop(it)
    drop(x)
"#;
    reject(
        local,
        &["generator cancellation", "escaping value", "yielded"],
    );
}

#[test]
fn cancellation_does_not_join_or_discharge_worker_writes() {
    let source = case("cancellation");
    for test in [
        source.clone(),
        source.replace("            task.join()?\n", ""),
    ] {
        assert!(native(&test).contains("[[42]]\nfree A "));
        reject(
            &test.replace("    xs.clear()\n", ""),
            &["allocator `a`", "`work` wrote to `xs`"],
        );
    }
    let job = case("job");
    assert!(native(&job).contains("[42]\nfree A "));
    let early = job.replace(
        "        print(task.join()?)?\n    drop(a)",
        "        drop(a)\n        print(task.join()?)?",
    );
    reject(&early, &["allocator `a`", "`task`", "until join"]);
    let source = case("worker");
    assert!(native(&source).contains("[42]\nfree A "));
    reject(
        &source.replace("    drop(items)\n", ""),
        &["allocator `a`", "`items`"],
    );
}

#[test]
fn named_results_preserve_which_exit_wrote_the_destination() {
    let source = case("outcomes");
    assert_eq!(native(&source), "destroy A\nbaseline\n");
    let success = source.replace("== 2", "== 1");
    assert!(native(&success).ends_with("destroy A\nbaseline\n"));
    reject(
        &source.replace("            xs.clear()\n", ""),
        &["allocator `a`", "`make` wrote"],
    );
    // A literal length rules out the write, unlike a formatted string.
    check(
        &source
            .replace("f\"{0}\"?", "\"0\"")
            .replace("            xs.clear()\n", ""),
    )
    .unwrap();
    // When the second grant fails, the partially created argument is
    // discarded and the Err path can release the allocator immediately.
    assert!(
        native(&success.replace("trace(\"A\", 0)", "trace(\"A\", 2)"))
            .contains("refuse A 2\nfree A ")
    );
}

#[test]
fn arithmetic_unwinds_the_partly_built_list_at_the_inner_boundary() {
    let source = case("checked");
    let out = native(&source);
    let (overflow, success) = out.split_once("True\n").unwrap();
    assert_eq!(overflow.matches("free A ").count(), 3);
    assert!(success.contains("[1]\nfree A "));
    assert!(success.ends_with("destroy A\nbaseline\n"));
}

#[test]
fn uncertain_provider_selection_keeps_all_candidates_live() {
    let source = case("relocation")
        .replace(
            "    mut values",
            "    index = unchecked:\n        len(handles) - 1\n    mut values",
        )
        .replace("use(&handles[0])", "use(&handles[index])");
    assert!(native(&source).contains("[1, 2, 3]\nfree A "));
    reject(
        &source.replace("    drop(values)\n", ""),
        &["handles[0]", "`values` may depend"],
    );
    // The selection protects its owner beyond the last ordinary borrow.
    reject(
        &case("relocation").replace(
            "        [1, 2]?",
            "        xs = [1, 2]?\n        moved = handles.pop().unwrap()\n        xs",
        ),
        &["active selection"],
    );
}

#[test]
fn exchanging_an_arena_transfers_the_old_obligation() {
    let source = case("document").replace(
        "    nodes = doc.nodes\n    drop(nodes)\n    doc.arena = budget(4096)?\n    drop(doc.arena)",
        "    previous = replace(doc.arena, budget(4096)?)\n    drop(doc)\n    drop(previous)",
    );
    assert!(native(&source).ends_with("destroy one\nbaseline\n"));
    reject(
        &source.replace("    drop(doc)\n", ""),
        &["allocator `previous`", "doc.nodes"],
    );
}

#[test]
fn local_generator_cancellation_releases_the_frame_in_reverse_order() {
    let source = case("cancel_frame");
    let out = native(&source);
    assert!(out.ends_with("destroy inside\n"));
    assert_eq!(out.matches("free inside ").count(), 3);
    let exhausted = source.replace("    drop(it)", "    drop(next(it))\n    drop(it)");
    assert_eq!(native(&exhausted), out);
}

#[test]
fn an_unstarted_job_returned_in_spawn_error_retains_its_environment() {
    let source = r#"def job() -> Result[(), AllocError | SpawnError[OnceClosure[[], Result[list[i64], AllocError]]]]:
    a = trace("A", 0)?
    i = 42
    worker = with use(&a):
        def once [i]() -> Result[list[i64], AllocError]:
            [i]
    with spawn(worker)? as task:
        drop(task.join()?)
    drop(a)
    Ok(())

def main() -> ():
    drop(job())
"#;
    reject(
        source,
        &[
            "allocator `a`",
            "error propagation",
            "escaping value.Err.SpawnError",
        ],
    );
    let discard = source
        .replace("spawn(worker)?", "spawn(worker).drop_job()?")
        .replace(
            "SpawnError[OnceClosure[[], Result[list[i64], AllocError]]]",
            "SpawnError[()]",
        );
    assert!(native(&discard).ends_with("destroy A\n"));
}

#[test]
fn unsupported_selected_library_factories_cannot_silently_use_system_storage() {
    let source = r#"from std.collections import Counter
def make() -> Result[Counter[i64], AllocError]:
    Counter[i64]()

def main() -> Result[(), AllocError]:
    a = budget(8192)?
    x = with use(&a):
        make()?
    drop(a)
    drop(x)
    Ok(())
"#;
    reject(source, &["std.collections.Counter.new", "unrouted factory"]);
    check(&source.replace("with use(&a)", "with system()")).unwrap();
    reject(
        &program("a = budget(4096)?\nxs = (&a).list_with_capacity[i64](8)?\ndrop(xs)\ndrop(a)"),
        &["materialized borrow"],
    );
}

#[test]
fn controlled_closures_and_unstarted_frames_drop_captures_backwards() {
    let source = case("closure_owner");
    let out = native(&source);
    assert!(out.contains("0\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    reject(
        &source.replace("[a, xs]", "[xs, a]"),
        &["f.a", "pending value.xs"],
    );
    let source = case("frame_owner");
    assert_eq!(native(&source), out);
    let backwards = |source: &str| {
        source
            .replace(
                "a: alloc.Allocator, xs: list[i64]",
                "xs: list[i64], a: alloc.Allocator",
            )
            .replace("produce(a, xs)", "produce(xs, a)")
    };
    reject(&backwards(&source), &["generator cancellation", "`xs`"]);
    // Once resumed this body releases the dependent first. The constructor
    // must also support cancellation before the body runs.
    let unstarted = source
        .replace(
            "    yield len(xs)\n    drop(xs)",
            "    drop(xs)\n    yield 7",
        )
        .replace("    print(next(it).unwrap())?\n", "");
    assert!(native(&unstarted).ends_with("destroy A\nbaseline\n"));
    reject(
        &backwards(&unstarted),
        &[
            "unstarted generator cancellation",
            "frame.a",
            "pending value.xs",
        ],
    );
}

#[test]
fn workers_transfer_ownership_through_join_and_cleanup_unobserved_results() {
    let source = case("worker_owner");
    let out = native(&source);
    assert!(out.contains("[]\nfree A "));
    let automatic = source.replace(
        "        doc = task.join()?\n        print(doc.nodes)?\n        drop(doc)",
        "        pass",
    );
    assert_eq!(native(&automatic), out.replace("[]\n", ""));
    let wrong = automatic
        .replace(
            "    nodes: list[i64]\n    arena: alloc.Allocator",
            "    arena: alloc.Allocator\n    nodes: list[i64]",
        )
        .replace("Document(xs, a)", "Document(a, xs)");
    reject(
        &wrong,
        &["task.Ok.arena", "automatic join", "pending value.nodes"],
    );
    let source = case("worker_borrow");
    assert!(native(&source).ends_with("destroy A\nbaseline\n"));
    reject(
        &source.replace("    drop(xs)\n", ""),
        &["allocator `a`", "`xs`", "`work` returned"],
    );
}

#[test]
fn an_explicitly_borrowed_allocator_can_back_a_closure_result() {
    let source = r#"def main() -> Result[(), IoError | AllocError]:
    a = trace("A", 0)?
    f = def [&a]() -> Result[list[i64], AllocError]:
        a.list_with_capacity[i64](1)
    xs = f()?
    drop(f)
    drop(xs)
    drop(a)
    print("baseline")?
    Ok(())
"#;
    assert!(native(source).ends_with("destroy A\nbaseline\n"));
    reject(
        &source.replace("    drop(xs)\n", ""),
        &["allocator `a`", "`xs`", "closure"],
    );
}

#[test]
fn indirect_effects_include_every_target_and_distinguish_closure_captures() {
    let source = case("branch_callback");
    let other = source.replace("== 3", "== 0");
    let out = native(&source);
    assert!(out.contains("[1] [2] [3]\n"));
    assert_eq!(out.matches("grant A ").count(), 3);
    assert_eq!(out.matches("grant B ").count(), 3);
    let out = native(&other);
    assert!(out.contains("[1, 1] [2, 2] [3, 3]\n"));
    assert!(!out.contains("grant "));
    for input in [&source, &other] {
        reject(
            &input.replace("    drop(y)\n", ""),
            &["allocator `b`", "`y`"],
        );
    }

    let source = case("mixed_callback");
    let out = native(&source);
    assert!(out.contains("[1] [2] [3] [4, 5]\n"));
    assert_eq!(out.matches("grant A ").count(), 6);
    assert_eq!(out.matches("grant B ").count(), 3);
    reject(
        &source.replace("    drop(z)\n", ""),
        &["allocator `a`", "`z`"],
    );
}

#[test]
fn a_callee_can_clear_an_exclusive_field_before_consuming_its_provider() {
    let source = case("finish");
    assert!(native(&source).ends_with("destroy A\nbaseline\n[]\n"));
    reject(
        &source.replace("    xs.clear()\n    drop(a)", "    drop(a)\n    xs.clear()"),
        &[
            "allocator `a`",
            "explicit drop",
            "xs[0]",
            "storage acquired here",
        ],
    );
    let sibling = source.replace(
        "    finish(&mut both.xs, a)",
        "    both.live.append(a.list_with_capacity[i64](8)?)?\n    finish(&mut both.xs, a)",
    );
    reject(&sibling, &["call to `finish`", "both.live[0]"]);
}

#[test]
fn failed_worker_start_releases_arguments_in_reverse_order() {
    let source = case("worker_start");
    let out = native(&source);
    assert!(out.contains("ran\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    let wrong = source
        .replace(
            "a: alloc.Allocator, xs: list[i64]",
            "xs: list[i64], a: alloc.Allocator",
        )
        .replace("spawn(work, a, xs)", "spawn(work, xs, a)");
    reject(&wrong, &["failed worker start", "pending value.xs"]);
    #[cfg(feature = "runtime-checks")]
    {
        let refused = source.replace(
            "    drop(attempt())",
            "    print(\"__test_fail_thread_starts__\").unwrap()\n    drop(attempt())\n    print(\"__test_restore_thread_starts__\").unwrap()",
        );
        let expected = out
            .replace("ran\n", "")
            .replace("baseline\n", "__test_restore_thread_starts__\nbaseline\n");
        assert_eq!(
            native(&refused),
            format!("__test_fail_thread_starts__\n{expected}")
        );
    }
}

#[test]
fn a_borrowed_callback_writes_to_both_of_its_captures() {
    let source = case("capture_pair");
    let out = native(&source);
    assert!(out.contains("[\"long string 42\"]\nfree A "));
    for name in ["xs", "ys"] {
        reject(
            &source.replace(&format!("    {name}.clear()\n"), ""),
            &[&format!("{name}[0]"), "`apply` wrote to `writer`"],
        );
    }
    // The first capture can be published before the second allocation fails.
    let failing = source
        .replace("trace(\"A\", 0)", "trace(\"A\", 8)")
        .replace("apply(&mut writer)?", "drop(apply(&mut writer))");
    assert!(native(&failing).contains("refuse A 8\n[]\nfree A "));
    // Discarding the status joins both exits. The checker knows the
    // destination may contain a value but cannot promise its length.
    reject(
        &failing.replace("    ys.clear()\n", ""),
        &["ys[..]", "may depend", "`apply` wrote to `writer`"],
    );
}

#[test]
fn removing_the_last_summarized_element_transfers_its_dependency() {
    let source = case("counted");
    for (edit, size) in [("xs.pop(0).unwrap()", 8), ("replace(xs[0], [9]?)", 9)] {
        let input = source.replace("xs.pop(0).unwrap()", edit);
        let out = native(&input);
        assert!(out.contains(&format!("\n{size}\nfree A ")));
        assert!(out.ends_with("destroy A\nbaseline\n"));
        reject(
            &input.replace("    drop(item)\n", ""),
            &["`item`", "allocator `a`"],
        );
        reject(
            &input
                .replace("xs[0]", "xs[1]")
                .replace("xs.pop(0)", "xs.pop(1)"),
            &["xs[..]"],
        );
    }
    let empty = program(
        "a = budget(4096)?\nmut xs: list[list[i64]] = []?\nif len(xs) == 1:\n    xs.append(a.list_with_capacity[i64](1)?)?\ndrop(a)",
    );
    check(&empty).unwrap();
    reject(&empty.replace("== 1", "== 0"), &["xs[0]"]);
}

#[test]
fn a_known_key_discharges_only_the_removed_or_replaced_value() {
    let source = case("table");
    let out = native(&source);
    assert!(out.contains("destroy A\n1\nfree B "));
    assert!(out.ends_with("destroy B\n{\"second\": [42]}\n"));
    let pop = "remove(&mut table, \"first\")";
    for key in ["\"second\"", "f\"first{1}\"?"] {
        reject(
            &source.replace(pop, &format!("remove(&mut table, {key})")),
            &["allocator `a`", "table[\"first\"]"],
        );
    }
    reject(
        &source.replace(&format!("drop({pop})"), &format!("saved = {pop}")),
        &[
            "allocator `a`",
            "saved.Some",
            "`remove` returned this backing",
        ],
    );
    reject(
        &source.replace("    table.insert(\"second\", [42]?)?\n", ""),
        &["allocator `b`", "table[\"second\"]"],
    );
    let body = "a = budget(4096)?\nmut table: dict[i64, list[i64]] = {}?\ntable.insert(7, a.list_with_capacity[i64](1)?)?\ndrop(table.pop(7))\ndrop(a)";
    check(&program(body)).unwrap();
    reject(&program(&body.replace("pop(7)", "pop(8)")), &["table[7]"]);
}

#[test]
fn replacing_a_dictionary_value_keeps_the_original_key_backing() {
    let source = case("stored_key");
    let out = native(&source);
    assert!(out.contains("{\"item12345\": 2}\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    reject(
        &source.replace("    values.clear()\n", ""),
        &["allocator `a`", "values[..]", "inserted into a table"],
    );
}

#[test]
fn a_text_literal_index_counts_scalars_and_a_byte_index_counts_bytes() {
    let source = case("literal_index");
    assert!(native(&source).ends_with("destroy A\n[[30], [42]]\n"));
    reject(
        &source.replace("len(\"é\")", "\"é\".byte_len()"),
        &["allocator `a`", "xs[1]"],
    );
    let first = source
        .replace("[[30]?, a.list", "[a.list")
        .replace("len(\"é\")", "len(\"\")");
    assert!(native(&first).ends_with("destroy A\n[[42]]\n"));
}

#[test]
fn imprecise_collection_edits_have_safe_precise_alternatives() {
    // These are deliberate measurements of the remaining proof boundary.
    // Revisit the evidence page when a control starts passing directly.
    for (body, old, new) in [
        (
            "mut xs: list[list[i64]] = []?\nfor i in range(40):\n    xs.append([i]?)?\nxs.append(a.list_with_capacity[i64](1)?)?\ndrop(xs.pop(40))",
            "xs.pop(40)",
            "xs.pop()",
        ),
        (
            "mut table: dict[str, list[i64]] = {}?\ntable.insert(\"item7\", a.list_with_capacity[i64](1)?)?\ndrop(table.pop(f\"item{7}\"?))",
            "f\"item{7}\"?",
            "\"item7\"",
        ),
    ] {
        let source = program(&format!("a = budget(4096)?\n{body}\ndrop(a)"));
        let control = format!(
            "import std.alloc as alloc\n{}",
            source.replace("budget(4096)", "alloc.budget(&alloc.system(), 4096)")
        );
        plenty::check_source(&control).unwrap();
        reject(&source, &["allocator `a`"]);
        check(&source.replace(old, new)).unwrap();
    }
}

#[test]
fn collecting_a_suspended_producer_can_use_a_different_outer_policy() {
    let source = case("generator_list");
    let out = native(&source);
    assert!(out.contains("[[1], [2]]\n"));
    assert_eq!(out.matches("grant A ").count(), 6);
    assert_eq!(out.matches("grant B ").count(), 3);
    assert!(out.contains("destroy A\nfree B "));
    reject(
        &source.replace("    rows.clear()\n", ""),
        &["allocator `a`", "rows[..]"],
    );
    reject(
        &source.replace("    drop(rows)\n", ""),
        &["allocator `b`", "`rows`"],
    );
}

#[test]
fn constructors_and_conversions_propagate_every_refusal() {
    for (name, requests, value) in [
        ("constructors", 9, "[12] [] [0, 1, 2]\n"),
        ("conversion", 22, "[1, 2, 3, 4, 5, 6, 7] 987654321\n"),
    ] {
        let source = case(name);
        let out = native(&source);
        assert!(out.contains(value));
        assert_eq!(out.matches("grant A ").count(), requests);
        if name == "constructors" {
            assert_eq!(out.matches("capacity\n").count(), 1);
            // Empty owners keep their provider before first growth.
            reject(
                &source
                    .replace("    x.append(12)?\n", "")
                    .replace("    drop(x)\n", ""),
                &["allocator `a`", "`x`"],
            );
        }
        for item in ["x", "y"] {
            reject(
                &source.replace(&format!("    drop({item})\n"), ""),
                &["allocator `a`", &format!("`{item}`")],
            );
        }
        let mut sweep = source
            .replace("def main()", "def attempt(fail: i64)")
            .replace("trace(\"A\", 0)", "trace(\"A\", fail)");
        sweep.push_str(&format!(
            r#"
def main() -> ():
    for i in range(1, {}):
        print(attempt(i).is_err()).unwrap()
        print("baseline").unwrap()
"#,
            requests + 1
        ));
        let out = native(&sweep);
        let mut attempts = out.split_terminator("baseline\n");
        for i in 1..=requests {
            let failed = attempts.next().unwrap();
            assert!(failed.contains(&format!("refuse A {i}\n")), "{failed}");
            assert_eq!(failed.matches("grant A ").count(), i - 1);
            assert!(failed.ends_with("destroy A\nTrue\n"), "{failed}");
        }
        assert!(attempts.next().is_none());
    }
}

#[test]
fn selected_text_conversions_preserve_the_ordinary_spelling() {
    let values = r#"print(str.repr("hello\nworld")?)?
print(str.repr("quotes \" x \t !")?)?
print(str.repr(True)?)?
print(str.repr(-123)?)?
print(str.repr(2.5)?)?
print(str.repr([1, 2, 3]?)?)?
print(str.repr((1, "abc"))?)?
print(str.repr(b"abc")?)?
print(str.from(True)?)?
print(str.from(0.0)?)?
print(str.from(-7.125)?)?
print(str.from(1.0)?)?
print(str.from(1.0e-8)?)?
print(str.from(123456789)?)?"#;
    let selected = format!(
        "a = budget(2000000)?\nwith use(&a):\n    {}\ndrop(a)",
        values.replace('\n', "\n    ")
    );
    assert_eq!(native(&program(&selected)), native(&program(values)));
}

#[test]
fn a_consuming_row_cursor_keeps_nested_storage_on_move_and_on_share() {
    let owned = case("row_collect");
    let shared = owned.replace(
        "[[1]?, [2]?]?",
        r#"[f"long temporary name {1}"?, f"long temporary name {2}"?]?"#,
    );
    for (source, text) in [
        (&owned, "[[1], [2]]"),
        (
            &shared,
            "[\"long temporary name 1\", \"long temporary name 2\"]",
        ),
    ] {
        let out = native(source);
        assert!(out.contains(&format!("{text}\nfree A ")));
        assert!(out.contains("destroy A\nfree B "));
        reject(
            &source.replace("    rows.clear()\n", ""),
            &["allocator `a`", "rows[..]"],
        );
        reject(
            &source.replace("    drop(rows)\n", ""),
            &["allocator `b`", "`rows`"],
        );
    }
}

#[test]
fn counted_ranges_preserve_positions_only_across_the_actual_iterations() {
    let source = case("counted_loop");
    let out = native(&source);
    assert!(out.contains("destroy A\n[[0], [1], [2], [3], [4], [5], [6], [7]]\n"));
    let reverse = source.replace("range(8)", "range(16, 0, -2)");
    assert!(native(&reverse).contains("destroy A\n[[16], [14], [12], [10], [8], [6], [4], [2]]\n"));
    let empty = source
        .replace("range(8)", "range(5, 3)")
        .replace("pop(8)", "pop(0)");
    assert!(native(&empty).ends_with("destroy A\n[]\n"));
    reject(
        &source.replace("range(8)", "range(7)"),
        &["allocator `a`", "xs[7]"],
    );
    reject(
        &source.replace("pop(8)", "pop(7)"),
        &["allocator `a`", "xs[7]"],
    );
    for exit in ["break", "continue"] {
        let short = source.replace(
            "        xs.append",
            &format!("        if i == 1:\n            {exit}\n        xs.append"),
        );
        reject(&short, &["allocator `a`", "xs"]);
    }
}

#[test]
fn reused_effects_apply_to_each_destination_and_each_caller() {
    let source = r#"def fill(out: &mut list[str]) -> Result[(), AllocError]:
    out.append(f"retained string {42}"?)

def main() -> Result[(), AllocError]:
    a = bump(8192)?
    b = bump(8192)?
    mut first: list[str] = []?
    mut second: list[str] = []?
    mut third: list[str] = []?
    with use(&a):
        fill(&mut first)?
        fill(&mut second)?
    with use(&b):
        fill(&mut third)?
    first.clear()
    second.clear()
    drop(a)
    third.clear()
    drop(b)
    Ok(())
"#;
    assert_eq!(native(source), "");
    for (name, owner) in [("first", "a"), ("second", "a"), ("third", "b")] {
        reject(
            &source.replace(&format!("    {name}.clear()\n"), ""),
            &[
                &format!("allocator `{owner}`"),
                &format!("`fill` wrote to `{name}`"),
            ],
        );
    }
}

#[test]
fn returned_errors_and_mutation_before_failure_are_checked() {
    let diagnostic = case("diagnostic");
    let out = native(&diagnostic);
    assert!(out.contains("True\nfree caller "));
    assert!(out.ends_with("destroy caller\n"));
    reject(
        &diagnostic.replace("    drop(result)\n", ""),
        &["allocator `out`", "result.Err", "process"],
    );
    reject(
        &diagnostic.replace("with use(&caller)", "with use(&scratch)"),
        &["allocator `scratch`", "escaping value.Err"],
    );
    let source = case("escapes");
    reject(
        &source,
        &[
            "escaping value.Err",
            "error propagation",
            "diagnostic",
            "allocator selected here",
        ],
    );
    reject(
        &source.replace(
            "diagnostic()?\n    Ok(())",
            "return Err(f\"another long diagnostic {123}\".unwrap())",
        ),
        &["escaping value.Err", "return"],
    );
    check(&source.replace(
        "Err(f\"this is a long diagnostic {23}\".unwrap())",
        "Err(\"constant\")",
    ))
    .unwrap();
    let source = r#"def fill(out: &mut list[str]) -> Result[(), AllocError]:
    out.append(f"long diagnostic {23}"?)?
    Err(AllocError.OutOfMemory)

def main() -> Result[(), AllocError]:
    mut xs: list[str] = []?
    scratch = bump(8192)?
    with use(&scratch):
        fill(&mut xs)?
    xs.clear()
    Ok(())
"#;
    reject(source, &["error propagation", "`fill` wrote to `xs`"]);
}

#[test]
fn ranking_outlives_the_counter_but_retains_shared_keys() {
    let source = case("rank_keys");
    let output = native(&source);
    assert!(output.contains("[(\"independent key text 42\", 2)]\nfree keys "));
    assert!(output.ends_with("destroy keys\ndestroy rank\n"));
    let early = source.replace("    drop(best)\n", "");
    reject(&early, &["allocator `a`", "best[..]"]);
    reject(
        &early.replace("    drop(a)\n", ""),
        &["allocator `b`", "`best`"],
    );
}

#[test]
fn scoped_consumers_observe_their_storage_contracts() {
    let out = native(&case("collections"));
    assert!(out.contains("[2, 3] [1, 2, 3, 4] 2 3 ndependent long string chosen here\n"));
    assert!(out.contains("[2]\nfree A "));
    let url = native(&case("url"));
    assert_eq!(url.matches("grant parse ").count(), 3);
    assert!(url.contains("refuse deny 1\nTrue\n"));
    let counter = native(&case("counter"));
    assert!(counter.contains("refuse sort 7\n"));
    assert!(counter.contains("True\ndestroy sort\n"));
    assert_eq!(counter.matches("grant rank ").count(), 7);
    assert!(counter.contains("20\n"));
    let json = native(&case("json"));
    assert!(json.contains("refuse json 5\nTrue 1\ngrant json 6 "));
    assert!(json.contains("91 0\n"));
    assert!(json.contains("4 0\n"));
    assert_eq!(json.matches("grant writer ").count(), 2);
    assert!(json.contains("destroy json\n52 50 93\n"));
    reject(
        &case("json").replace("    drop(sink)\n", ""),
        &["allocator `writer`", "sink.data"],
    );
    let encoded = native(&case("encode"));
    assert_eq!(encoded.matches("grant bytes ").count(), 6);
    assert_eq!(encoded.matches("grant text ").count(), 7);
    assert!(encoded.contains("destroy bytes\n[123456789,987654321]\n"));
    let refused = native(
        &case("encode")
            .replace("\"text\", 0", "\"text\", 7")
            .replace(
                "json.encode_text(&tree, &bounds)?",
                "json.encode_text(&tree, &bounds).is_err()",
            ),
    );
    assert!(refused.contains("refuse text 7\n"));
    assert!(refused.contains("destroy bytes\nTrue\ndestroy text\n"));
}

#[test]
fn every_refusal_in_a_fresh_result_releases_the_completed_prefix() {
    let source = case("refusals");
    let output = native(&source);
    let mut checkpoints = output.split("baseline\n");
    for (name, requests) in [("url", 3), ("counter", 7), ("json", 7), ("names", 21)] {
        for failed in 1..=requests {
            let segment = checkpoints.next().unwrap();
            assert!(
                segment.contains(&format!("refuse {name} {failed}\n")),
                "{segment}"
            );
            assert_eq!(segment.matches("refuse ").count(), 1);
            assert_eq!(segment.matches("grant ").count(), failed - 1);
            assert_eq!(segment.matches("free ").count(), failed - 1);
            assert_eq!(segment.lines().filter(|&s| s == "True").count(), 1);
            assert!(segment.ends_with(&format!("destroy {name}\n")), "{segment}");
        }
    }
    assert_eq!(checkpoints.next(), Some(""));
    assert_eq!(checkpoints.next(), None);
    let explicit = source
        .replace(
            "parse(text).is_err()",
            "url.parse_in(&provider, text, 256).is_err()",
        )
        .replace(
            "counts.most_common(20)",
            "counts.most_common_in(&provider, 20)",
        )
        .replace(
            "json.encode_text(&tree",
            "json.encode_text_in(&provider, &tree",
        );
    assert_eq!(native(&explicit), output);
}

#[test]
fn explicit_storage_overrides_match_implicit_grant_and_refusal_traces() {
    let url = case("url");
    let explicit = url
        .replace(
            "with use(&a):\n        through_helper(text)?",
            "with use(&b):\n        url.parse_in(&a, text, 256)?",
        )
        .replace("    b = trace(\"deny\", 1)?\n", "")
        .replace("    parsed =", "    b = trace(\"deny\", 1)?\n    parsed =")
        .replace(
            "through_helper(text).is_err()",
            "url.parse_in(&b, text, 256).is_err()",
        );
    assert_eq!(native(&url), native(&explicit));
    let counter = case("counter");
    let explicit = counter
        .replace(
            "counts.most_common(20).is_err()",
            "counts.most_common_in(&fail, 20).is_err()",
        )
        .replace(
            "with use(&a):\n        counts.most_common(20)?",
            "counts.most_common_in(&a, 20)?",
        );
    for ranking in ["most_common", "least_common"] {
        assert_eq!(
            native(&counter.replace("most_common", ranking)),
            native(&explicit.replace("most_common", ranking)),
        );
    }
    for (name, implicit, explicit) in [
        (
            "json",
            "json.encoder(&json.limits())",
            "json.encoder_in(&out, &json.limits())",
        ),
        (
            "encode",
            "json.encode(&tree, &bounds)",
            "json.encode_in(&a, &tree, &bounds)",
        ),
        (
            "encode",
            "json.encode_text(&tree, &bounds)",
            "json.encode_text_in(&b, &tree, &bounds)",
        ),
        ("sqlite", "reader.collect()", "reader.collect_in(&a)"),
        ("kv", "scan.next()?.unwrap()", "scan.next_in(&b)?.unwrap()"),
        (
            "kv",
            "store.get(\"t\", b\"b\")",
            "store.get_in(\"t\", b\"b\", &read)",
        ),
    ] {
        let source = case(name);
        assert!(source.contains(implicit));
        assert_eq!(native(&source), native(&source.replace(implicit, explicit)));
    }
}

#[test]
fn ordinary_generic_helpers_in_another_package_inherit_the_callers_choice() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("experiments/scoped-allocators/cases/packages");
    let mut graph = plenty::project::SourceGraph::read(&root.join("graph.toml")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    graph.packages[0].root = dir.path().to_owned();
    graph.packages[0].directory = Some(dir.path().to_owned());
    let path = dir.path().join("main.arena");
    let source = case("packages/app/main");
    std::fs::write(&path, &source).unwrap();
    let exe = dir.path().join("test");
    plenty::scoped_alloc_spike(&path, Some(&graph), Some(&exe), &Default::default(), true).unwrap();
    let out = run(&source, &exe);
    assert_eq!(out.matches("grant package ").count(), 10);
    assert!(out.contains("refuse budget 2\nfree budget "));
    assert!(out.ends_with("True\ndestroy budget\n[\"independent package number 5\"]\n"));

    std::fs::write(&path, source.replace("    drop(rows)\n", "")).unwrap();
    let error = plenty::scoped_alloc_spike(&path, Some(&graph), None, &Default::default(), true)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`rows` depends")
            && error.contains("report")
            && error.contains("lib.plenty"),
        "{error}"
    );
}

#[test]
fn sqlite_retry_publishes_whole_rows_to_the_destination() {
    // The serialization stack proof only admits bounded provider adapters.
    // These callbacks print their scalar label on grant, its negation on
    // release, and zero on refusal.
    let source = case("sqlite");
    let out = native(&source);
    let lines: Vec<_> = out.lines().collect();
    for (grant, release, count) in [("1", "-1", 9), ("2", "-2", 11), ("3", "-3", 0)] {
        assert_eq!(lines.iter().filter(|&&s| s == grant).count(), count);
        assert_eq!(lines.iter().filter(|&&s| s == release).count(), count);
    }
    assert!(out.contains("0\n-2\n-2\nTrue 0\n"));
    assert!(out.contains("2 long text 1 128\n"));
    reject(
        &source.replace(
            "    drop(batch)",
            "    title = batch[0].name\n    drop(batch)",
        ),
        &["title", "allocator `a`"],
    );
    let mixed = case("mixed");
    let out = native(&mixed);
    assert!(out.contains("0\n-2\n-2\nTrue 2\n"));
    assert!(out.contains("3 long text 2 long text 1 128\n"));
    assert!(out.ends_with("0\n-2\n-2\n-2\n"));
    for (n, expected) in [(1, 9), (2, 12), (3, 0)] {
        for label in [n, -n] {
            assert_eq!(
                out.lines()
                    .filter(|line| *line == label.to_string())
                    .count(),
                expected
            );
        }
    }
    reject(
        &mixed.replace("    out.clear()\n", ""),
        &["allocator `a`", "out[..]"],
    );
    reject(
        &mixed.replace("    drop(out)\n", ""),
        &["allocator `b`", "`out`"],
    );
}

#[test]
fn kv_partial_copy_releases_before_retry_and_scan_does_not_retain_policy() {
    let source = case("kv");
    let out = native(&source);
    assert_eq!(out.matches("grant A ").count(), 2);
    assert_eq!(out.matches("free A ").count(), 2);
    assert_eq!(out.matches("grant B ").count(), 4);
    assert!(out.contains("True\ndestroy A\ngrant B 1 "));
    assert!(out.contains("97 65\n"));
    assert_eq!(out.matches("grant read ").count(), 2);
    assert!(out.contains("destroy B\ngrant read 1 "));
    assert!(out.contains("66\nfree read "));
    assert!(out.ends_with("destroy read\nTrue True\ndestroy C\n"));
    reject(
        &source.replace("    drop(found)\n", ""),
        &["allocator `read`", "`found`"],
    );
    for field in ["key", "value"] {
        let sibling = if field == "key" { "value" } else { "key" };
        reject(
            &source.replace(
                "    drop(entry)",
                &format!("    saved = entry.{field}\n    drop(entry.{sibling})"),
            ),
            &["allocator `b`", "saved"],
        );
    }
}
