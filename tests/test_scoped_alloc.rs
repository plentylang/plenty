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
    let mut bytes = 0;
    for line in out.lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        let number = |word: &str| word.parse::<usize>().unwrap();
        match words.as_slice() {
            ["grant", label, seq, request, size] => {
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
                assert!(!live.keys().any(|(l, _)| l == label), "{line}: {live:?}")
            }
            ["baseline"] => assert_eq!((live.len(), bytes), (0, 0), "{live:?}"),
            _ => {}
        }
    }
    assert_eq!((live.len(), bytes), (0, 0), "{live:?}");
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
    // The marker for a static owner cannot be hidden in a list.
    reject(
        &source.replace("alloc.budget", "budget"),
        &["cannot transfer allocator `provider`", "aggregates"],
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
    reject(
        &program("a = bump(4096)?\ndoc = (a, 1)"),
        &["cannot transfer allocator", "aggregates"],
    );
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
    reject(&program(conditional), &["xs[..]", "may depend"]);
    let looped = conditional.replace("if len(xs) == 0:", "for i in range(3):");
    reject(&program(&looped), &["xs[..]", "may depend"]);
    check(&program(&looped.replace("drop(a)", "xs.clear()\ndrop(a)"))).unwrap();
    check(&program(&mixed.replace("xs.pop()", "xs.pop(0)"))).unwrap();
    reject(
        &program(&mixed.replace("xs.pop()", "xs.pop(len(xs))")),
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
        &["allocator `a`", "names[..]", "inserted into a table"],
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
    reject(&source, &["allocator `a`", "`v`"]);
    let source = program(
        "a = budget(4096)?\nsaved = with use(&a):\n    current()\nalias = saved.share()\ndrop(saved)\ndrop(a)",
    );
    reject(&source, &["allocator `a`", "alias"]);
    check(&source.replace("    drop(a)", "    drop(alias)\n    drop(a)")).unwrap();
    reject(
        &program(
            "a = budget(4096)?\nwith use(&a):\n    capture = current()\n    with system():\n        drop(a)",
        ),
        &["allocator `a`", "capture"],
    );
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
fn safe_programs_outside_the_proof_subset_have_checked_retained_controls() {
    // This is a deliberately difficult sample, not a population estimate.
    // Each control must pass the real compiler so syntax errors cannot be
    // counted as conservative rejections.
    let safe = [
        (
            "recursion",
            "def step(done: bool) -> i64:\n    if done:\n        return 1\n    step(True)\n",
            "drop(step(False))",
            "recursive",
        ),
        (
            "function value",
            "def id(n: i64) -> i64:\n    n\n",
            "f = id\ndrop(f(1))",
            "function value",
        ),
        (
            "callback",
            "def id(n: i64) -> i64:\n    n\n\ndef apply[F: Callable[[i64], i64]](f: &F) -> i64:\n    f(42)\n",
            "drop(apply(&id))",
            "function value",
        ),
        (
            "closure",
            "",
            "i = 1\nf = def [i]() -> i64:\n    i\ndrop(f())",
            "capture",
        ),
        (
            "generator",
            "def produce() -> Generator[i64]:\n    yield 1\n",
            "drop(produce())",
            "generator",
        ),
        (
            "worker",
            "def work() -> ():\n    pass\n",
            "with spawn(work).unwrap() as task:\n    task.join()",
            "worker scope",
        ),
        (
            "safe field order",
            "class Document:\n    nodes: list[i64]\n    arena: alloc.Allocator\n",
            "a = budget(4096)?\nnodes = a.list_with_capacity[i64](1)?\ndoc = Document(nodes, a)\ndrop(doc)",
            "aggregates",
        ),
        (
            "relocation",
            "",
            "a = budget(4096)?\nmut handles: list[alloc.Allocator] = []?\nhandles.append(a)?",
            "aggregates",
        ),
        (
            "loop precision",
            "",
            "a = budget(4096)?\nmut xs: list[list[i64]] = []?\nfor i in range(8):\n    xs.append([i]?)?\nxs.append(a.list_with_capacity[i64](1)?)?\ndrop(xs.pop())\ndrop(a)",
            "may depend",
        ),
        (
            "conditional",
            "",
            "a = budget(4096)?\nmut xs: list[list[i64]] = []?\nif False:\n    xs.append(a.list_with_capacity[i64](1)?)?\ndrop(a)",
            "may depend",
        ),
    ];
    for (name, header, body, reason) in safe {
        let src = format!("import std.alloc as alloc\n{header}\n{}", program(body));
        let control = src.replace("budget(4096)", "alloc.budget(&alloc.system(), 4096)");
        plenty::check_source(&control)
            .unwrap_or_else(|e| panic!("{name} control failed\n{e}\n{control}"));
        reject(&src, &[reason]);
    }
    // This order would also destroy the provider before its sibling.
    reject(
        &format!(
            "import std.alloc as alloc\nclass Document:\n    arena: alloc.Allocator\n    nodes: list[i64]\n\n{}",
            program(
                "a = budget(4096)?\nnodes = a.list_with_capacity[i64](1)?\ndoc = Document(a, nodes)"
            )
        ),
        &["aggregates"],
    );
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
            "diagnostic()?",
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
