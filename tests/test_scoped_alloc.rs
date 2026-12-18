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

#[derive(Default)]
struct Requests {
    total: usize,
    peak_bytes: usize,
    peak_blocks: usize,
}

/// Low bits of the granted extent encode a per-parent sequence number.
/// Check the identity, not just totals: a double release could otherwise
/// cancel a leak. 'baseline' is printed immediately after the designated drop.
fn balanced(out: &str) -> Requests {
    let mut live = BTreeMap::new();
    // A retained handle can outlast perfectly balanced requests. Include
    // providers which never granted a block and repeated uses of a label.
    let mut providers = BTreeMap::new();
    let mut bytes = 0;
    let mut requested = 0;
    let mut requests = Requests::default();
    for line in out.lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        let number = |word: &str| word.parse::<usize>().unwrap();
        match words.as_slice() {
            ["create", label] => {
                assert!(providers.insert(*label, 0).is_none(), "{line}");
            }
            ["grant", label, seq, request, size] => {
                let last = providers.get_mut(label).expect(line);
                assert!(*last < number(seq), "{line}");
                *last = number(seq);
                let size = number(size);
                let request = number(request);
                assert!(size >= request);
                assert_eq!(size % 64, number(seq) % 64);
                assert_eq!(live.insert((*label, size), request), None, "{line}");
                bytes += size;
                // A budget charges the unpadded request, even when a trace
                // provider needs a larger block to distinguish two grants.
                requested += request;
                requests.total += request;
                requests.peak_bytes = requests.peak_bytes.max(requested);
                requests.peak_blocks = requests.peak_blocks.max(live.len());
            }
            ["refuse", label, seq] => {
                let last = providers.get_mut(label).expect(line);
                assert!(*last < number(seq), "{line}");
                *last = number(seq);
            }
            ["free", label, size] => {
                let size = number(size);
                requested -= live.remove(&(*label, size)).expect(line);
                bytes -= size;
            }
            ["destroy", label] => {
                assert!(providers.remove(label).is_some(), "{line}");
                assert!(!live.keys().any(|(l, _)| l == label), "{line}: {live:?}")
            }
            ["baseline", keep @ ..] => {
                assert_eq!((live.len(), bytes, requested), (0, 0, 0), "{live:?}");
                assert_eq!(
                    providers.keys().copied().collect::<Vec<_>>(),
                    keep,
                    "unexpected providers at {line}"
                );
            }
            ["grant" | "free" | "refuse" | "create" | "destroy", ..] => {
                panic!("malformed allocator event: {line}")
            }
            _ => {}
        }
    }
    assert_eq!((live.len(), bytes, requested), (0, 0, 0), "{live:?}");
    assert!(
        providers.is_empty(),
        "providers never destroyed: {providers:?}"
    );
    requests
}

#[test]
#[should_panic(expected = "unexpected providers at baseline")]
fn a_provider_with_no_grants_can_also_miss_its_deadline() {
    balanced("create A\nbaseline\ndestroy A\n");
}

#[test]
fn ordinary_frontend_does_not_install_the_experimental_prelude() {
    let source = program("pool = bump(4096)?\nwith use(&pool):\n    xs = [1]?");
    check(&source).unwrap();
    let error = plenty::check_source(&source).unwrap_err().to_string();
    assert!(error.contains("bump"), "{error}");
}

#[test]
fn a_method_can_select_storage_without_importing_the_drivers_aliases() {
    let source = r#"import std.alloc as spike_alloc

class Request:
    def number(self: &Request) -> Result[i64, AllocError]:
        scratch = trace("method", 0)?
        rows = with use(&scratch):
            [4, 5]?
        Ok(rows[1])

def main() -> Result[(), IoError | AllocError]:
    request = Request()
    print(request.number()?)?
    other = spike_alloc.budget(&spike_alloc.system(), 4096)?
    rows = other.list_with_capacity[i64](1)?
    drop(other)
    print(rows)?
    Ok(())
"#;
    let out = native(source);
    assert!(out.starts_with("create method\ngrant method 1 "));
    assert!(out.ends_with("destroy method\n5\n[]\n"));
    // The prelude's import must also be invisible in the other direction.
    reject(
        &source.replace("import std.alloc as spike_alloc\n", ""),
        &["spike_alloc"],
    );
    reject(
        "def main() -> ():\n    pass\n\ndef spike_budget() -> ():\n    pass\n",
        &["main.arena:4:", "`spike_budget` reserved"],
    );
}

#[test]
fn reclamation_after_explicit_drop_and_all_partial_exits() {
    let out = native(&case("reclaim"));
    assert_eq!(out.matches("baseline parent\n").count(), 1000);
    for iteration in out.split("baseline parent\n").take(1000) {
        assert_eq!(iteration.matches("grant parent ").count(), 3);
        assert_eq!(iteration.matches("free parent ").count(), 3);
    }
    let partial = native(&case("partial"));
    assert_eq!(partial.matches("True\nbaseline parent").count(), 6000);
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
    assert!(stacked.ends_with("baseline parent\ndestroy parent\n"));
    let moved = native(&case("move"));
    assert_eq!(moved.matches("True\nbaseline parent\n").count(), 2);
}

#[test]
fn registration_retains_both_the_parent_and_the_provider_label() {
    let source = case("provider_state");
    let output = native(&source);
    let attempts: Vec<_> = output
        .split_terminator("baseline names parent\ndestroy parent\ndestroy names\nbaseline\n")
        .collect();
    assert_eq!(attempts.len(), 6);
    for (fail, attempt) in attempts.iter().enumerate() {
        let label = format!("child-with-a-long-label-{fail}");
        let (_, after) = attempt.split_once(&format!("destroy {label}\n")).unwrap();
        assert!(after.starts_with("free names "), "{attempt}");
        assert_eq!(after.matches("free names ").count(), 1);
        assert_eq!(attempt.contains("[40, 41, 42]"), fail == 0);
        assert_eq!(
            attempt.contains("registration refused"),
            matches!(fail, 1 | 2)
        );
        assert_eq!(attempt.contains("list refused"), fail > 2);
        if fail > 0 {
            assert!(attempt.contains(&format!("refuse parent {fail}\n")));
        }
    }
    for owner in ["names", "parent"] {
        let early = source.replace(&format!("    drop({owner})\n"), "").replace(
            "            drop(child)",
            &format!("            drop({owner})\n            drop(child)"),
        );
        reject(
            &early,
            &[
                &format!("allocator `{owner}`"),
                "`child` depends on it",
                "`trace` returned this backing",
            ],
        );
    }
}

#[test]
fn owner_scope_rejects_dependent_tails_and_reuses_pool_storage() {
    let output = native(&case("shorthand"));
    let mut parts = output.split("baseline parent\n");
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
            "`durable[0]` depends",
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
    check(&program("a = bump(4096)?\nb = a.share()")).unwrap();
    reject(
        &program("a = bump(4096)?\nb = a.share()\ndrop(a)"),
        &["allocator `a`", "`b` depends"],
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
        &program(&mixed.replace("xs.pop()", "xs.pop(len(f\"{123.0:.0f}\"?))")),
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
            "`saved` depends",
            "lookup returned the stored value",
        ],
    );
    reject(
        &lookup
            .replace("names.get(\"row\"", "names.get(f\"r{1.0:.0f}\"?")
            .replace("    drop(saved)\n", ""),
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
            &["allocator `a`", "`saved` depends"],
        );
        let safe = program(&format!("{prefix}\nprint(saved)?\ndrop(saved)\ndrop(a)"));
        let output = native(&safe);
        assert!(output.contains("shared record number 42\nfree A "));
        assert!(output.ends_with("destroy A\n"));
    }
}

#[test]
fn only_definite_membership_discharges_a_lookup_fallback() {
    let source = case("membership");
    let out = native(&source);
    assert!(out.contains("destroy A\nselected value 2\nfree B "));
    assert!(out.ends_with("destroy B\nempty\nbaseline\n"));
    let member = source.replace(
        "pick(&values, \"key\", fallback)",
        "if \"key\" in values:\n        values[\"key\"]\n    else:\n        fallback",
    );
    assert_eq!(native(&member), out);
    for edit in [
        member.replace("\"key\" in values", "\"other\" in values"),
        source.replace("values, \"key\", fallback", "values, \"other\", fallback"),
    ] {
        reject(&edit, &["allocator `a`", "`selected` depends"]);
    }
    for edit in [
        source.replace(
            "values, \"key\", fallback",
            "values, f\"k{1.0:.0f}\"?, fallback",
        ),
        source.replace(
            "    with use(&b):\n        values.insert",
            "    if len(f\"{1.0:.0f}\"?) == 1:\n        with use(&b):\n            values.insert",
        ),
    ] {
        reject(&edit, &["allocator `a`", "`selected` may depend", "`pick`"]);
    }
    reject(
        &source.replace("    drop(selected)\n", ""),
        &["allocator `b`", "`selected` depends"],
    );
}

#[test]
fn popping_an_unknown_entry_transfers_only_the_value() {
    let source = case("unknown_key");
    let out = native(&source);
    assert!(out.contains("destroy A\nOption[list[i64]].Some([2])\nfree B "));
    assert!(out.ends_with("destroy B\nbaseline\n"));
    reject(
        &source.replace("    values.clear()\n", ""),
        &["allocator `a`", "values[..]"],
    );
    reject(
        &source.replace("    drop(saved)\n", ""),
        &["allocator `b`", "saved.Some"],
    );
}

fn refused_prefix(complete: &str, attempt: &str, label: &str, n: usize, after: &str) {
    let grant = format!("grant {label} {n} ");
    let refusal = format!("refuse {label} {n}\n");
    let (prefix, cleanup) = attempt.split_once(&refusal).expect(attempt);
    assert_eq!(prefix, complete.split_once(&grant).unwrap().0);
    let frees = cleanup.strip_suffix(after).expect(attempt);
    assert!(
        frees.lines().all(|line| line.starts_with("free ")),
        "{cleanup}"
    );
}

fn refusal_series(out: &str, label: &str, count: usize, after: &str) {
    let start = format!("create {label}\n");
    let attempts = out.split(&start).skip(1).collect::<Vec<_>>();
    assert_eq!(attempts.len(), count);
    for (prior, attempt) in attempts.iter().enumerate() {
        assert_eq!(attempt.matches(&format!("grant {label} ")).count(), prior);
        assert_eq!(attempt.matches(&format!("free {label} ")).count(), prior);
        assert!(attempt.contains(&format!("refuse {label} {}\n", prior + 1)));
        assert!(
            attempt.contains(&format!("True\ndestroy {label}\n{after}")),
            "{attempt}"
        );
    }
}

#[test]
fn nested_integer_copies_and_slices_rebuild_each_row_in_the_destination() {
    let source = case("nested_slice");
    let out = native(&source);
    let mut runs = out.split_terminator("baseline\n");
    for last in ["[10, 11, 42]", "[12, 13, 42]"] {
        let run = runs.next().unwrap();
        assert_eq!(run.matches("grant A ").count(), 9);
        assert_eq!(run.matches("grant B ").count(), 10);
        refusal_series(run, "retry", 9, "intact 13\n");
        let (_, after) = run.split_once("destroy A\n").unwrap();
        let (outer, growth) = after.split_once("create other\n").unwrap();
        assert_eq!(outer.matches("free B ").count(), 6);
        let (growth, row) = growth
            .split_once(&format!("destroy other\n{last}\n"))
            .unwrap();
        assert!(growth.starts_with("grant B 10 ") && growth.contains("\nfree B "));
        assert!(!growth.contains("other"));
        assert_eq!(row.matches("free B ").count(), 3);
        assert!(row.ends_with("destroy B\n"));
    }
    assert!(runs.next().is_none());
    for direction in ["True", "False"] {
        let input = source.replace(
            "test(True)?\n    test(False)?",
            &format!("test({direction})?"),
        );
        reject(
            &input.replace("    drop(row)\n    drop(b)", "    drop(b)\n    drop(row)"),
            &["allocator `b`", "`row`", "`rebuild` returned"],
        );
        let shared = input
            .replace("list[list[i64]]", "list[list[str]]")
            .replace(
                "[[10, 11]?, [12, 13]?]?",
                "[[\"long first name\"[:]?]?, [\"long second name\"[:]?]?]?",
            )
            .replace("groups[1][1]", "groups[1][0]")
            .replace("row.append(42)", "row.append(\"new\")");
        reject(&shared, &["allocator `a`", "`copied[0][0]` depends"]);
    }
}

#[test]
fn copying_a_list_of_text_can_release_both_list_buffers_before_the_text() {
    let source = case("shared_slice");
    let out = native(&source);
    assert_eq!(out.matches("grant A ").count(), 3);
    assert_eq!(out.matches("grant B ").count(), 3);
    assert_eq!(out.matches("grant C ").count(), 1);
    assert!(out.contains("destroy A\nfree B "));
    assert!(
        out.contains("destroy B\nOption[str].Some(\"the retained string belongs to C\")\nfree C ")
    );
    assert!(out.ends_with("destroy C\nbaseline\n"));
    for copy in ["(&source[:])[:]?", "source[:]?", "copy(source)?"] {
        let input = source.replace("(&source[:])[:]?", copy);
        assert_eq!(native(&input), out);
        let early = input.replace(
            "    drop(label)\n    drop(c)",
            "    drop(c)\n    drop(label)",
        );
        reject(
            &early,
            &[
                "allocator `c`",
                "`label.Some`",
                "main.arena:6:9: storage acquired here",
            ],
        );
    }
}

#[test]
fn slices_release_excluded_text_and_transfer_each_row_in_order() {
    let source = case("trim");
    let out = native(&source);
    assert_eq!(out.matches("grant out ").count(), 3);
    assert!(out.contains("destroy edges\nThe last line of text\nfree body "));
    assert!(out.contains("destroy body\nfree out "));
    assert!(out.contains("destroy out\nThe first line of text\nfree title "));
    assert!(out.ends_with("destroy title\nbaseline\n"));
    let ordinary = source.replace("with use(&out)", "with system()");
    let root = native(&ordinary);
    assert!(!root.contains("grant out "));
    for (input, expected) in [(&source, &out), (&ordinary, &root)] {
        for slice in [
            "lines[-3:3]",
            "lines[1:3:1]",
            "middle = &lines[1:-1]\n    middle[:]",
            "full = &lines[:]\n    full[1:-1]",
        ] {
            assert_eq!(native(&input.replace("lines[1:-1]", slice)), *expected);
        }
        let reversed = input.replace("lines[1:-1]", "lines[2:0:-1]");
        assert_eq!(
            native(&reversed.replacen("rows.pop()", "rows.pop(0)", 1)),
            *expected
        );
        reject(&reversed, &["allocator `body`", "`rows[0]` depends"]);
        for (bounds, retained) in [
            ("0:-1", "`rows[0]` depends"),
            ("1:", "`rows[2]` depends"),
            ("len(f\"{1.0:.0f}\"?):-1", "`rows[..]` may depend"),
        ] {
            reject(
                &input.replace("lines[1:-1]", &format!("lines[{bounds}]")),
                &["allocator `edges`", retained, "`trim` returned"],
            );
        }
    }

    let moved = source
        .replace("lines: &list[str]", "lines: list[str]")
        .replace("lines[1:-1]", "lines.slice(1, -1)")
        .replace(
            "with use(&out):\n        trim(&lines)?\n    drop(lines)",
            "trim(lines)?",
        );
    assert_eq!(native(&moved), root);
}

#[test]
fn shared_view_reads_release_container_storage_and_preserve_shared_elements() {
    let source = case("view_reads");
    let out = native(&source);
    assert!(out.contains(
        "destroy rows\ndestroy a\n88 the second result is 22 the second result is 22\nfree b "
    ));
    assert!(out.ends_with("destroy b\nmissing\nbaseline\n"));
    let alternate = source
        .replace("choose(&rows[1:], -1)", "choose(&rows[:], 1)")
        .replace("maybe(&rows[:], 1)", "maybe(&rows[1:], -1)")
        .replace("maybe(&rows[:], -3)", "maybe(&rows[1:], 1)");
    assert_eq!(native(&alternate), out);
    for (from, to, retained, via) in [
        ("rows[1:], -1", "rows[:], 0", "picked", "choose"),
        ("rows[:], 1", "rows[:], -2", "optional", "maybe"),
        ("rows[:], -3", "rows[:], 0", "missing", "maybe"),
    ] {
        reject(
            &source.replace(from, to),
            &[
                "allocator `a`",
                &format!("`{retained}` depends"),
                &format!("`{via}` returned"),
            ],
        );
    }
    for name in ["picked", "optional"] {
        reject(
            &source.replace(&format!("    drop({name})\n"), ""),
            &["allocator `b`", &format!("`{name}` depends")],
        );
    }
}

#[test]
fn short_view_loops_keep_origins_through_forward_and_reverse_iteration() {
    let source = case("trim");
    for (view, pop) in [
        ("&lines[1:-1]", "rows.pop()"),
        ("reversed(&lines[1:-1])", "rows.pop(0)"),
    ] {
        let body = format!(
            "mut items: list[str] = []?\n    for value in {view}:\n        items.append(*value)?\n    Ok(items)"
        );
        let program = source
            .replace("lines[1:-1]", &body)
            .replacen("rows.pop()", pop, 1);
        let out = native(&program);
        assert!(out.contains("destroy edges\nThe last line of text\nfree body "));
        assert!(out.contains("destroy out\nThe first line of text\nfree title "));
        let wrong = if pop == "rows.pop()" {
            "rows.pop(0)"
        } else {
            "rows.pop()"
        };
        reject(
            &program.replacen(pop, wrong, 1),
            &["allocator `body`", "`rows[0]` depends", "`trim` returned"],
        );
    }
}

#[test]
fn repeated_copies_of_an_unknown_entry_preserve_new_nested_text() {
    let source = case("repeat_copy");
    let update = source.replace(
        r#"next.insert(f"key {2.0:.0f}"?, [name]?)?"#,
        r#"next.update({f"key {2.0:.0f}"?: [name]?}?)?"#,
    );
    for input in [source, update] {
        let out = native(&input);
        assert!(out.contains(r#"{"key 1": ["plain"], "key 2": ["the retained second name"]}"#));
        assert!(out.ends_with("destroy A\nbaseline\n"));
        let clear = input.replace("    final =", "    mut final =").replace(
            "    drop(final)\n    drop(a)",
            "    final.clear()\n    drop(a)\n    drop(final)",
        );
        assert_eq!(native(&clear), out);
        let premature = input
            .replace("    drop(a)\n", "")
            .replace("    print(final)", "    drop(a)\n    print(final)");
        reject(
            &premature,
            &[
                "allocator `a`",
                "`final[..]` may depend",
                "copy may retain shared backing",
                "main.arena:7:9: storage acquired here",
            ],
        );
    }
}

#[test]
fn structural_copy_separates_a_stored_key_a_shared_field_and_a_rebuilt_field() {
    let source = case("copied_record");
    let out = native(&source);
    refusal_series(&out, "retry", 9, "intact 1\n");
    assert_eq!(out.matches("grant A ").count(), 9);
    assert_eq!(out.matches("grant B ").count(), 9);
    assert_eq!(out.matches("grant keys ").count(), 1);
    assert_eq!(out.matches("grant text ").count(), 1);
    let after = out.split_once("destroy A\n").unwrap().1;
    let (key, remaining) = after.split_once("destroy keys\n").unwrap();
    assert!(key.starts_with("free keys ") && key.lines().count() == 1);
    let (containers, fields) = remaining
        .split_once("this label is shared [10, 11]\n")
        .unwrap();
    assert_eq!(containers.matches("free B ").count(), 6);
    assert_eq!(fields.matches("free B ").count(), 3);
    assert!(
        fields.starts_with("free text ") && fields.ends_with("destroy text\ndestroy B\nbaseline\n")
    );

    let before_lookup = |name| {
        source
            .replace(&format!("    drop({name})\n"), "")
            .replace("    payload =", &format!("    drop({name})\n    payload ="))
    };
    let stored = "duplicate[\"the stored lookup key\"] (stored key)";
    reject(&before_lookup("keys"), &["allocator `keys`", stored]);
    reject(
        &before_lookup("text"),
        &[
            "allocator `text`",
            "duplicate[\"the stored lookup key\"].Some.value.label",
            "copy may retain shared backing",
        ],
    );
    reject(
        &source
            .replace("    drop(b)\n", "")
            .replace("    print(row.label", "    drop(b)\n    print(row.label"),
        &[
            "allocator `b`",
            "`row.sizes` depends",
            "lookup returned the stored value",
        ],
    );
    // A missing lookup leaves the stored key live. Defer unwrap
    // until after the conflicting drop, so that path is reachable.
    reject(
        &source
            .replace("key\").unwrap()", "keys\")")
            .replace("*payload.unwrap()", "*payload.unwrap().unwrap()"),
        &["allocator `keys`", stored],
    );
}

#[test]
fn lists_taken_from_copied_boxes_and_dictionaries_keep_the_destination() {
    for (create, take) in [
        ("Box([1, 2]?)?", "*duplicate"),
        (
            "{1: [1, 2]?}?",
            "duplicate.pop(1).unwrap()\ndrop(duplicate)",
        ),
    ] {
        let input = program(&format!(
            r#"a = trace("A", 0)?
b = trace("B", 0)?
original = with use(&a):
    {create}
mut duplicate = with use(&b):
    copy(original)?
drop(original)
drop(a)
mut values = {take}
values.reserve(128)?
values.append(3)?
print(values)?
drop(values)
drop(b)
print("baseline")?"#
        ));
        let out = native(&input);
        let after = out.split_once("destroy A\n").unwrap().1;
        assert_eq!(after.matches("grant B ").count(), 1);
        assert!(after.contains("[1, 2, 3]\nfree B ") && after.ends_with("destroy B\nbaseline\n"));
        reject(
            &input.replace("    drop(values)\n", ""),
            &["allocator `b`", "`values`"],
        );
    }
}

#[test]
fn byte_slices_and_subsequent_growth_keep_their_own_provider() {
    let source = case("byte_slice");
    let out = native(&source);
    refusal_series(&out, "crop", 4, "baseline\n");
    refusal_series(&out, "reverse", 2, "8 111\n");
    assert_eq!(out.matches("grant A ").count(), 4);
    assert_eq!(out.matches("grant B ").count(), 3);
    assert!(out.contains("refuse B 3\nTrue 8\ngrant B 4 "));
    assert!(out.contains("destroy A\n16 101 111 111 101\nTrue\nfree B "));
    assert!(out.ends_with("destroy B\nbaseline\n"));
    // Clearing removes all bytes, but capacity and future growth
    // continue to use B.
    reject(
        &source.replace(
            "    drop(second)\n    drop(b)",
            "    drop(b)\n    drop(second)",
        ),
        &["allocator `b`", "`second` depends", "slice_bytes"],
    );
}

#[test]
fn byte_construction_and_decoding_follow_the_selected_provider_through_each_failure() {
    let source = case("byte_converter");
    let out = native(&source);
    let attempts: Vec<_> = out.split_terminator("baseline\n").collect();
    assert_eq!(attempts.len(), 24);
    for (n, attempt) in attempts[..23].iter().enumerate() {
        assert_eq!(attempt.matches("grant bytes ").count(), n);
        assert!(attempt.contains(&format!("refuse bytes {}\n", n + 1)));
        assert!(attempt.contains("AllocError.OutOfMemory"));
        assert!(attempt.ends_with("destroy bytes\n"));
    }
    assert_eq!(out.matches("BytesError.Allocation").count(), 3);
    assert_eq!(attempts[23].matches("grant bytes ").count(), 23);
    assert!(attempts[23].contains(r#"("�long sample text for the byte converter", 39, 35, 41)"#));

    let mut explicit = source.replace("    mut buf", "    pool = current()\n    mut buf");
    for (ordinary, selected) in [
        ("binary.empty()", "pool.bytes_with_capacity(0)"),
        ("binary.to_text(source=&buf)", "pool.decode_text(&buf)"),
        (
            "binary.from_text(text=&text)",
            "pool.slice_bytes(text.as_bytes())",
        ),
        (
            "binary.from_bytes(source=&first)",
            "pool.slice_bytes(&first)",
        ),
        (
            "second.slice(4, second.len())",
            "pool.slice_bytes(&second[4:])",
        ),
        ("sub.to_list()", "pool.slice(&sub[:])"),
        ("binary.from_list(values=&data)", "pool.slice_bytes(&data)"),
        ("third.copy()", "pool.slice_bytes(&third)"),
        ("copied.to_text()", "pool.decode_text(&copied)"),
        (
            "copied.to_text_range(4, copied.len())",
            "pool.decode_text(&copied[4:])",
        ),
        (
            "binary.with_capacity(capacity=3)",
            "pool.bytes_with_capacity(3)",
        ),
        ("bad.to_text_lossy()", "pool.decode_text_lossy(&bad)"),
        (
            "bad.to_text_lossy_range(1, bad.len())",
            "pool.decode_text_lossy(&bad[1:])",
        ),
    ] {
        assert!(explicit.contains(ordinary));
        explicit = explicit.replace(ordinary, selected);
    }
    assert_eq!(native(&explicit), out);
    reject(
        &source.replace("    drop(result)\n", ""),
        &[
            "allocator `out`",
            "`result.Ok.0` depends",
            "`convert` returned this backing",
        ],
    );
}

#[test]
fn byte_copies_choose_fresh_providers_and_empty_like_keeps_the_source() {
    let source = case("byte_owners");
    let out = native(&source);
    for (label, grants) in [("source", 4), ("rows", 5), ("labels", 1)] {
        assert_eq!(out.matches(&format!("grant {label} ")).count(), grants);
    }
    assert!(out.contains("destroy source\ngrant labels 1 "));
    assert!(out.contains("112 29\nfree rows "));
    assert!(out.contains("destroy rows\npreserve the input allocation\nfree labels "));
    for (value, owner) in [
        ("next", "source"),
        ("copied", "rows"),
        ("data", "rows"),
        ("text", "labels"),
    ] {
        reject(
            &source.replace(&format!("    drop({value})\n"), ""),
            &[
                &format!("allocator `{owner}`"),
                &format!("`{value}` depends"),
            ],
        );
    }
}

#[test]
fn byte_validation_precedes_allocation_and_preserves_checked_ranges() {
    let out = native(&case("byte_errors"));
    assert!(out.starts_with("create bytes\nrefuse bytes 1\ndestroy bytes\n"));
    assert_eq!(out.matches("BytesError.InvalidUtf8").count(), 3);
    assert!(out.ends_with("BytesError.Allocation(AllocError.OutOfMemory)) True\nbaseline\n"));

    let source = case("byte_converter").replace("second.slice(4,", "second.slice(-4,");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.arena");
    let exe = dir.path().join("test");
    std::fs::write(&path, source).unwrap();
    plenty::scoped_alloc_spike(&path, None, Some(&exe), &Default::default(), true).unwrap();
    let output = Command::new(exe).current_dir(dir.path()).output().unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Bytes.slice: start..stop is outside 0..=len()")
    );
}

#[test]
fn selected_byte_calls_report_the_declared_parameters() {
    let source = case("byte_converter");
    for (before, after, reason) in [
        (
            "empty()",
            "empty(4)",
            "`std.bytes.empty` expects 0 arguments, got 1",
        ),
        (
            "values=&data",
            "source=&data",
            "unknown named argument `source` for `std.bytes.from_list`",
        ),
        (
            "source=&first",
            "&first, 1",
            "`std.bytes.from_bytes` expects 1 arguments, got 2",
        ),
        (
            "source=&first",
            "&first, 1, start=0",
            "`std.bytes.from_bytes` expects at most 1 arguments, got 3",
        ),
        (
            "copied.to_text()",
            "copied.to_text(1)",
            "method `to_text` expects 0 arguments",
        ),
        (
            "4, copied.len()",
            "start=4",
            "missing argument `stop` for `__plenty_class_std.bytes.Bytes.to_text_range`",
        ),
    ] {
        let invalid = source.replace(before, after);
        reject(&invalid, &[reason]);
        reject(
            &invalid.replace("with use(&out):", "with system():"),
            &[reason],
        );
    }
}

#[test]
fn slice_dispatch_respects_the_source_type_and_evaluates_a_temporary_once() {
    let source = r#"import std.bytes

def text() -> Result[str, IoError]:
    print("one call")?
    Ok("twice sliced text")

def main() -> Result[(), IoError | AllocError]:
    a = trace("A", 0)?
    b = trace("B", 0)?
    literal = b"abc"
    values = with use(&a):
        [1u8, 2u8, 3u8]?
    tail: list[u8] = with use(&b):
        values[1:]?
    drop(values)
    drop(a)
    with use(&b):
        data: std.bytes.Bytes = literal[::-1]?
        words: str = text()?[1:]?[:-1]?
        shorter = (&words[1:])[:-1]?
        print(data[0], tail, words, shorter)?
    drop(tail)
    drop(b)
    print("baseline")?
    Ok(())
"#;
    let out = native(source);
    assert_eq!(out.matches("one call\n").count(), 1);
    assert_eq!(out.matches("grant B ").count(), 8);
    let value = "99 [2, 3] wice sliced tex ice sliced te\n";
    assert!(out.contains(value), "{out}");
    let root = native(&source.replace("with use(&b)", "with system()"));
    assert!(!root.contains("grant B "));
    assert!(root.contains(value), "{root}");
    for policy in ["use(&b)", "system()"] {
        let input = source.replace("with use(&b)", &format!("with {policy}"));
        for (replacement, reason) in [
            ("(&values[:])[1:]?", "a copying slice of &[u8]"),
            ("(&values[:])[::-1]?", "copying slice takes no step"),
        ] {
            reject(&input.replace("values[1:]?", replacement), &[reason]);
        }
    }
}

#[test]
fn nested_detachment_rebuilds_every_row_and_unwinds_every_prefix() {
    let source = case("nested_copy");
    let out = native(&source);
    let grants = out.matches("grant B ").count();
    assert_eq!(grants, 13);
    refusal_series(&out, "retry", grants, "intact source row 1 has item 1\n");
    assert!(out.contains(concat!(
        "destroy A\n[[\"source row 0 has item 0\", \"source row 0 has item 1\"], ",
        "[\"source row 1 has item 0\", \"source row 1 has item 1\"]]\nfree B "
    )));
    assert!(out.ends_with("destroy B\nbaseline\n"));
    reject(
        &source.replace("detached_copy(row)", "copy(row)"),
        &["allocator `a`", "`fresh[0][0]` depends", "transform"],
    );
    reject(
        &source.replace("    drop(fresh)\n", ""),
        &["allocator `b`", "`fresh`"],
    );
}

#[test]
fn boxes_keep_the_ordinary_error_type_and_consume_the_value_on_refusal() {
    let source = case("boxed");
    let out = native(&source);
    assert!(out.starts_with("42\ncreate B\ncreate A\n"));
    assert_eq!(out.matches("grant B ").count(), 1);
    assert!(out.contains("destroy B\n[7]\nfree A "));
    assert!(out.contains("destroy A\nbaseline\ncreate failed\n"));
    assert!(out.contains("refuse failed 1\nfree other "));
    assert!(out.ends_with("destroy other\nAllocError.OutOfMemory\ndestroy failed\nbaseline\n"));
    let propagated = source.replace("    Box(value)", "    Ok(Box(value)?)");
    assert_eq!(native(&propagated), out);
    reject(
        &source.replace(
            "    saved = *boxed\n    drop(b)",
            "    drop(b)\n    saved = *boxed",
        ),
        &[
            "allocator `b`",
            "`boxed`",
            "main.arena:14:5: storage acquired here",
            "`wrap` returned this backing",
        ],
    );
    // An explicit type parameter requests protocol erasure. The policy
    // rewrite must never discard it and emit an ordinary concrete box.
    reject(
        &source.replace("    Box(value)", "    Box[T](value)"),
        &["requires a protocol"],
    );
}

#[test]
fn explicit_box_refusal_transfers_the_original_document_for_retry() {
    let source = case("retry_box");
    let out = native(&source);
    assert!(
        out.contains("refuse first 1\ndestroy first\nAllocError.OutOfMemory [8]\ngrant second 1 ")
    );
    assert!(out.contains("destroy second\n[8]\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    assert_eq!(out.matches("grant A ").count(), 3);
    let succeeded = native(&source.replace("\"first\", 1", "\"first\", 0"));
    assert!(succeeded.contains("destroy A\nfree first "));
    assert!(!succeeded.contains("grant second"));
    reject(
        &source.replace(
            "saved = *retry\n            drop(second)",
            "drop(second)\n            saved = *retry",
        ),
        &["allocator `second`", "`retry`"],
    );
}

#[test]
fn the_original_in_a_box_error_can_escape_even_when_success_drops_the_box() {
    let source = case("box_error");
    let out = native(&source);
    assert!(out.contains("refuse B 1\nfree A "));
    assert!(out.ends_with("destroy A\nTrue\ndestroy B\nbaseline\n"));
    let succeeded = native(&source.replace("\"B\", 1", "\"B\", 0"));
    assert!(succeeded.ends_with("destroy A\nFalse\ndestroy B\nbaseline\n"));
    let escaped = source
        .replace(
            "Result[(), AllocError]",
            "Result[(), AllocError | alloc.BoxError[list[i64]]]",
        )
        .replace("with use(out):\n        Box(rows)?", "out.box(rows)?");
    reject(
        &escaped,
        &[
            "allocator `a`",
            "during error propagation",
            "escaping value.Err.std.alloc.BoxError[list[i64]].Allocation.original",
        ],
    );
}

#[test]
fn taking_a_boxed_arena_frees_the_box_before_its_owner() {
    let source = case("box_owner");
    let out = native(&source);
    assert_eq!(out.matches("grant A ").count(), 1);
    assert!(out.contains("free A "));
    assert!(out.ends_with("unboxed\ndestroy A\nbaseline\n"));
    let whole = source.replace(
        "saved = *boxed\n    print(\"unboxed\")?\n    drop(saved)",
        "drop(boxed)",
    );
    reject(&whole, &["allocator `boxed.value`", "pending value"]);
}

#[test]
fn shared_storage_needs_a_system_scope_and_retains_each_inner_dependency() {
    let source = case("shared");
    let out = native(&source);
    assert!(out.contains("first\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    reject(
        &source.replace("    drop(two)\n", ""),
        &["allocator `a`", "two.value"],
    );
    let inherited = source.replace(
        "with system():\n            publish(nodes)?",
        "publish(nodes)?",
    );
    for edit in [
        inherited.replace("publish(nodes)?", "Shared(nodes)?"),
        inherited.replace("    Shared(nodes)", "    Shared[list[i64]](nodes)"),
        inherited,
    ] {
        reject(
            &edit,
            &[
                "Shared construction under a selected allocator",
                "with system()",
            ],
        );
    }
    reject(
        &program(
            "a = trace(\"A\", 0)?\nfirst = Shared(a)?\nsecond = first.share()\ndrop(first)\ndrop(second)",
        ),
        &["shared ownership of a controlled allocator"],
    );
}

#[test]
fn live_blocks_views_and_captured_handles_prevent_release() {
    let source = format!(
        "import std.alloc as alloc\n{}",
        program(
            "a = budget(4096)?\nmut block = a.block(&alloc.layout(16).unwrap())?\ntail = block.split_off(5)\ndrop(block)\ndrop(a)"
        ),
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
        &program("a = budget(4096)?\nsaved = with use(&a):\n    current()\ndrop(a)"),
        &[
            "main.arena:4:9: storage acquired here",
            "main.arena:4:9: `current` returned this backing",
        ],
    );
    reject(
        &program(
            "a = budget(4096)?\nwith use(&a):\n    capture = current()\n    with system():\n        drop(a)",
        ),
        &["cannot move `a`", "active selection"],
    );
}

#[test]
fn shared_handles_keep_the_original_provider_through_later_growth() {
    let source = case("tracked_share");
    let out = native(&source);
    assert_eq!(out.matches("grant A ").count(), 4);
    assert!(out.contains("grant A 4 "));
    assert!(out.contains("[1]\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    let refused = native(
        &source
            .replace("trace(\"A\", 0)", "trace(\"A\", 4)")
            .replace("xs.reserve(128)?", "print(xs.reserve(128).is_err())?"),
    );
    assert!(refused.contains("refuse A 4\nTrue\n[1]\nfree A "));
    assert!(refused.ends_with("destroy A\nbaseline\n"));
    for (action, path) in [
        ("drop(handoff)", "handoff"),
        ("handles.clear()", "handles[0]"),
        ("drop(xs)", "xs"),
    ] {
        reject(
            &source.replace(&format!("    {action}\n"), ""),
            &["allocator `a`", &format!("`{path}`")],
        );
    }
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

// The value on the right is a declaration. Each later use of the
// same spelling denotes a resolved local or callable parameter.
#[test]
fn a_local_callable_can_share_a_name_with_its_selected_target() {
    let source = case("callback");
    let shadowed = source
        .replace("f: &F", "make: &F")
        .replace("    f(n)", "    make(n)")
        .replace("    f = make", "    make = make")
        .replace("f(1)?", "make(1)?")
        .replace("&f, 2", "&make, 2")
        .replace("f(3)?", "make(3)?");
    assert_eq!(native(&source), native(&shadowed));
    for (name, owner) in [("x", "a"), ("y", "b")] {
        reject(
            &shadowed.replace(&format!("    drop({name})\n"), ""),
            &[
                &format!("allocator `{owner}`"),
                &format!("`{name}` depends"),
            ],
        );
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
    let padded = source.replace(
        "prefix(&mut xs, 40)",
        "prefix(&mut xs, len(f\"{1:040d}\"?))",
    );
    // Both spellings pad to 40 columns. An explicit fill and alignment
    // are outside the subset reconstructed by the allocator checker.
    let variable = padded.replace(":040d", ":0>40d");
    assert_eq!(native(&padded), out);
    assert_eq!(native(&variable), out);
    for (input, a, b) in [
        (&source, "xs[40]", "xs[41]"),
        (&padded, "xs[40]", "xs[41]"),
        (&variable, "xs[-2]", "xs[-1]"),
    ] {
        reject(
            &input.replace("    drop(xs.pop())\n", ""),
            &["allocator `b`", b],
        );
        reject(
            &input.replace("replace(xs[-2]", "replace(xs[-1]"),
            &["allocator `a`", a],
        );
    }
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
fn borrowed_entries_update_the_original_slot_and_preserve_sibling_origins() {
    let source = case("borrowed_rows");
    let out = native(&source);
    assert_eq!(out.matches("grant A ").count(), 3);
    assert_eq!(out.matches("grant B ").count(), 3);
    assert!(out.contains("{\"left\": [[7]], \"right\": [[7]]}\nTrue\nfree A "));
    assert!(out.contains("destroy A\n[7, 8]\nfree B "));
    assert!(out.ends_with("destroy B\nbaseline\n"));
    for (action, label, key) in [
        ("remove(&mut values, \"left\").unwrap()", "a", "left"),
        ("rows.clear()", "b", "right"),
    ] {
        let call = format!("publish(&mut values, \"{key}\")?");
        let line = source.lines().position(|s| s.trim() == call).unwrap() + 1;
        reject(
            &source.replace(&format!("    {action}\n"), ""),
            &[
                &format!("allocator `{label}`"),
                &format!("`values[\"{key}\"][0]` depends"),
                &format!("main.arena:{line}:9: `publish` wrote to `values`"),
            ],
        );
    }
    reject(
        &source.replace("get_mut(-1)", "get_mut(len(f\"{1.0:.0f}\"?))"),
        &["uncertain borrowed element"],
    );
}

#[test]
fn an_optional_loan_of_an_owning_document_preserves_the_original_sibling() {
    let source = case("documents");
    let marker = "    print(docs[\"first\"].nodes)?";
    let borrowed = source.replace(
        marker,
        "    found = docs.get_ref(\"first\")\n    docref = found.unwrap()\n    print(docref.nodes)?",
    );
    assert_eq!(native(&borrowed), native(&source));
    for mutation in [
        "    x = docs.get_mut(\"second\").unwrap()\n    x.arena = budget(128)?",
        "    match docs.get_mut(\"second\"):\n        case Some(x):\n            x.arena = budget(128)?\n        case _:\n            pass",
    ] {
        reject(
            &source.replace(marker, mutation),
            &[
                "allocator `docs[\"second\"].arena`",
                "replacement",
                "`docs[\"second\"].nodes` depends",
            ],
        );
    }
}

#[test]
fn dictionary_values_move_their_rights_and_keep_their_field_order() {
    let source = case("documents");
    let out = native(&source);
    assert!(out.contains("destroy two\n[1]\nreplaced 2\nfree three "));
    assert!(out.contains("destroy three\n[1]\nfree one "));
    assert!(out.ends_with("destroy one\nbaseline\n"));
    reject(
        &source.replace("    drop(nodes)\n", ""),
        &["allocator `doc.arena`", "`nodes` depends", "`take`"],
    );
    for (action, reason) in [
        ("docs.clear()", "during clear"),
        (
            "docs.insert(\"second\", make(\"three\")?)?",
            "during dictionary replacement",
        ),
    ] {
        let alias = "saved = docs[\"second\"].arena.share()";
        reject(
            &source.replace(action, &format!("{alias}\n    {action}\n    drop(saved)")),
            &[
                "allocator `docs[\"second\"].arena`",
                reason,
                "`saved` depends",
            ],
        );
        check(&source.replace(action, &format!("{alias}\n    drop(saved)\n    {action}"))).unwrap();
    }
    reject(
        &source.replace("docs.insert(\"first\"", "docs.insert(f\"record{1.0:.0f}\"?"),
        &["unknown dictionary key"],
    );
    reject(
        &source.replace(
            "take(&mut docs, \"first\")",
            "take(&mut docs, f\"record{1.0:.0f}\"?)",
        ),
        &["uncertain dictionary key"],
    );
}

#[test]
fn a_refused_dictionary_insertion_destroys_the_submitted_document() {
    let source = case("document_failure");
    let out = native(&source);
    let attempts: Vec<_> = out.split("create outer\n").skip(1).collect();
    assert_eq!(attempts.len(), 6);
    for (prior, attempt) in attempts.iter().enumerate() {
        assert_eq!(attempt.matches("grant outer ").count(), prior);
        assert_eq!(attempt.matches("free outer ").count(), prior);
        if prior < 5 {
            assert!(attempt.contains(&format!("refuse outer {}\n", prior + 1)));
            assert!(attempt.ends_with("True\ndestroy outer\nbaseline\n"));
        } else {
            assert!(attempt.contains("[1]\nfree inner "));
            assert!(attempt.ends_with("False\ndestroy outer\nbaseline\n"));
        }
        if prior < 2 {
            assert!(!attempt.contains("create inner"));
        } else {
            assert_eq!(attempt.matches("free inner ").count(), 3);
            assert!(attempt.contains("destroy inner\nfree outer "));
        }
    }
    let reversed = source
        .replace(
            "nodes: list[i64]\n    arena: alloc.Allocator",
            "arena: alloc.Allocator\n    nodes: list[i64]",
        )
        .replace("Document(nodes, a)", "Document(a, nodes)");
    reject(&reversed, &["failed insertion", "pending value.nodes"]);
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
    assert_eq!(native(&source), "create A\ndestroy A\nbaseline\n");
    let success = source.replace("== 2", "== 1");
    assert!(native(&success).ends_with("destroy A\nbaseline\n"));
    reject(
        &source.replace("            xs.clear()\n", ""),
        &["allocator `a`", "`make` wrote"],
    );
    // Floating point formatting keeps both outcomes possible. The
    // spelling of an integer conversion rules out the success branch.
    check(
        &source
            .replace("f\"{0.0:.0f}\"?", "f\"{0!r}\"?")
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
fn an_empty_json_array_keeps_its_growth_policy_and_unknown_calls_need_a_contract() {
    let source = r#"import std.json as json

def main() -> Result[(), AllocError]:
    bounds = json.limits()
    a = budget(8192)?
    x = with use(&a):
        json.parse_text("[]", &bounds)
    drop(x)
    drop(a)
    Ok(())
"#;
    check(source).unwrap();
    reject(
        &source.replace("    drop(x)\n", ""),
        &[
            "allocator `a`",
            "`x.Ok` may depend",
            "`Text`, `Array`, `Object`",
            "`std.json.parse_text` returned",
        ],
    );
    check(&source.replace("with use(&a)", "with system()")).unwrap();
    reject(
        &source.replace(r#"parse_text("[]""#, r#"parse_decimal("123".as_bytes()"#),
        &["library call `std.json.parse_decimal`"],
    );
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
        &[
            "allocator `a`",
            "values[\"item12345\"] (stored key)",
            "inserted into a table",
        ],
    );
}

#[test]
fn updating_and_removing_a_row_releases_the_key_separately_from_the_value() {
    let source = case("key_transfer");
    let out = native(&source);
    assert!(out.contains("destroy B\nupdated 1\nfree A "));
    assert!(out.contains("destroy A\nOption[list[i64]].Some([42]) 0\nfree C "));
    assert!(out.ends_with("destroy C\nbaseline\n"));
    reject(
        &source.replace("    drop(saved)\n", ""),
        &["allocator `c`", "saved.Some"],
    );
    reject(
        &source.replace("label 7\")", "label 8\")"),
        &["allocator `a`", "(stored key)"],
    );
    reject(
        &source.replace(
            "        table.insert(key(7)?, [7]?)?",
            "        if len(f\"{1.0:.0f}\"?) == 2:\n            table.insert(key(7)?, [7]?)?",
        ),
        &["allocator `b`", "(stored key)"],
    );
    let cleared = source.replace("    replacement =", "    table.clear()\n    replacement =");
    reject(&cleared, &["allocator `b`", "(stored key)"]);
    let direct = source.replace(
        "table.update({replacement: [42]?}?)?",
        "table.insert(replacement, [42]?)?",
    );
    assert!(native(&direct).contains("destroy B\nupdated 1\nfree A "));
}

#[test]
fn set_discard_destroys_a_member_and_pop_transfers_the_remaining_member() {
    let source = case("set_transfer");
    let out = native(&source);
    assert!(
        out.contains("True\ndestroy B\n1\nOption[str].Some(\"independent spelling 7\")\nfree A ")
    );
    assert!(out.ends_with("destroy A\nbaseline\n"));
    reject(
        &source.replace("spelling 8\")", "spelling 9\")"),
        &["allocator `b`", "names[\"independent spelling 8\"]"],
    );
    reject(
        &source.replace("    drop(saved)\n", ""),
        &["allocator `a`", "saved.Some"],
    );
    let uncertain = source.replace("names.discard(\"independent spelling 8\")", "names.pop()");
    reject(&uncertain, &["allocator `b`", "names"]);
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
fn computed_keys_distinguish_spelling_from_storage() {
    let source = case("formatted_key");
    let out = native(&source);
    assert!(out.contains("destroy A\nindependent query item7 0\nfree B "));
    assert!(out.ends_with("destroy B\nbaseline\n"));
    reject(
        &source.replace("key(7)", "key(8)"),
        &["allocator `a`", "table[\"independent query item7\"]"],
    );
    reject(
        &source.replace("    drop(query)\n", ""),
        &["allocator `b`", "`query`"],
    );
    let body = "a = budget(4096)?\nmut table: dict[str, list[i64]] = {}?\ntable.insert(\"item7\", a.list_with_capacity[i64](1)?)?\ndrop(table.pop(f\"item{7}\"?))\ndrop(a)";
    for query in ["item{7}", "item{7!r}", "item{7!a}", "item{7!s}"] {
        check(&program(&body.replace("item{7}", query))).unwrap();
    }
    for query in ["item{8!r}", "item{7:02}", "item{7.0:.0f}"] {
        reject(
            &program(&body.replace("item{7}", query)),
            &["allocator `a`", "table[\"item7\"]"],
        );
    }
    let mixed = source
        .replace(
            "independent query item{n}",
            "é{{{n}}} {True} {False} {word} 🚀",
        )
        .replace("    f\"", "    word = \"example\"\n    f\"")
        .replace("independent query item7", "é{7} True False example 🚀");
    assert!(native(&mixed).contains("destroy A\né{7} True False example 🚀 0\n"));
    for field in ["n:01d", "n:d"] {
        let width = source.replace("item{n}", &format!("item{{{field}}}"));
        assert_eq!(native(&width), out);
    }
    // The converted field uses extra scratch. Its final backing is
    // independent of the stored value even though the spelling matches.
    let converted = source.replace("item{n}", "item{n!r}");
    assert!(native(&converted).contains("destroy A\nindependent query item7 0\nfree B "));
    reject(
        &converted.replace("    drop(query)\n", ""),
        &["allocator `b`", "`query` depends"],
    );
    let unknown = source.replace("item{n}", "item{7.0:.0f}");
    reject(&unknown, &["allocator `a`", "table", "may depend"]);
    let explicit = unknown.replace(
        "    drop(a)",
        "    print(len(table))?\n    table.clear()\n    drop(a)",
    );
    assert!(native(&explicit).contains("0\ndestroy A\nindependent query item7 0\n"));
}

#[test]
fn padded_key_releases_the_key_separately_from_the_popped_value() {
    let source = case("padded_key");
    let out = native(&source);
    let grants = out.matches("grant A ").count();
    assert_eq!(grants, 13);
    let mut attempts = out.split("baseline\n");
    for failed in 1..=grants {
        let attempt = attempts.next().unwrap();
        assert_eq!(attempt.matches("grant retry ").count(), failed - 1);
        assert_eq!(attempt.matches("free retry ").count(), failed - 1);
        assert!(attempt.contains(&format!("refuse retry {failed}\n")));
        assert!(attempt.ends_with("True\ndestroy retry\n"));
    }
    let success = attempts.next().unwrap();
    assert!(success.contains("reading number -007 section   5\nfree A "));
    assert!(success.contains("destroy A\nOption[list[i64]].Some([42]) 0\nfree B "));
    assert!(success.ends_with("destroy B\n"));
    assert_eq!(attempts.next(), Some(""));
    assert_eq!(attempts.next(), None);
    for changed in [
        source.replace("-007", "00-7"),
        source.replace("section   5", "section  5"),
    ] {
        reject(
            &changed,
            &[
                "allocator `a`",
                "table[\"reading number -007 section   5\"] (stored key)",
            ],
        );
    }
    reject(
        &source.replace("    drop(saved)\n", ""),
        &["allocator `b`", "saved.Some"],
    );
}

#[test]
fn quoted_keys_separate_input_storage_peak_bytes_and_cumulative_growth() {
    let source = case("quoted_key");
    let out = native(&source);
    let runs = out
        .strip_prefix("limits False True False True\nlimits False True False False\n")
        .unwrap();
    let (failures, complete) = runs
        .strip_suffix("baseline\n")
        .unwrap()
        .rsplit_once("baseline\n")
        .unwrap();
    let start = complete.find("create keys\n").unwrap();
    let key_events = complete[start..]
        .lines()
        .filter(|line| line.split_whitespace().nth(1) == Some("keys"))
        .collect::<Vec<_>>()
        .join("\n");
    let usage = balanced(&key_events);
    assert_eq!(usage.total, 3680);
    assert_eq!((usage.peak_bytes, usage.peak_blocks), (976, 9));
    assert_eq!(key_events.matches("grant keys ").count(), 46);
    let mut attempts = failures.split("baseline\n");
    for n in 1..=46 {
        refused_prefix(
            &key_events,
            attempts.next().unwrap(),
            "keys",
            n,
            "True\ndestroy keys\n",
        );
    }
    assert!(attempts.next().is_none());
    let spelling = r#"record 7/True "Caf\u{e9} \"a\" \n\u{1f642} data""#;
    assert_eq!(spelling.len(), 48);
    assert!(complete.contains(&format!("destroy source\n{spelling}\nfree keys ")));
    assert!(complete.ends_with("destroy keys\nOption[list[i64]].Some([42]) 0\n"));
    reject(
        &source.replace("record 7/True", "record 7/False"),
        &[
            "allocator `keys`",
            "record 7/True",
            "(stored key)",
            "main.arena:2:5: storage acquired here",
        ],
    );
    reject(
        &source.replace("    drop(name)\n", ""),
        &["allocator `keys`", "`name` depends"],
    );
}

#[test]
fn quoted_key_proofs_agree_with_native_text_on_controls_and_unicode_boundaries() {
    use std::fmt::Write as _;

    // Let the ordinary formatter supply the expected bytes. The table
    // keeps its value's provider live until the selected query matches.
    let spell = r#"def spell(word: str) -> Result[str, AllocError]:
    f"{word!r}/{word!a}"
"#;
    let boundary = [
        0x7ff, 0x800, 0xd7ff, 0xe000, 0xffff, 0x10000, 0x1f642, 0x10ffff,
    ];
    let mut render = format!(
        r#"{spell}
def main() -> Result[(), IoError | AllocError]:
    for n in range(256):
        print(spell(chr(u32.wrapping_from(n)).unwrap())?)?
"#
    );
    for code in boundary {
        writeln!(render, "    print(spell(\"\\u{{{code:x}}}\")?)?").unwrap();
    }
    render.push_str("    Ok(())\n");
    let output = native(&render);
    assert_eq!(output.lines().count(), 256 + boundary.len());

    let mut lookups = format!(
        r#"{spell}
def lookup(word: str, expected: str) -> Result[(), AllocError | IoError]:
    a = budget(4096)?
    mut table: dict[str, list[i64]] = {{}}?
    table.insert(expected, a.list_with_capacity[i64](8)?)?
    b = budget(4096)?
    query = with use(&b):
        spell(word)?
    found = table.pop(query).is_some()
    drop(a)
    if not found:
        print(expected, query)?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
"#
    );
    for (code, expected) in (0..256).chain(boundary).zip(output.lines()) {
        writeln!(lookups, "    lookup(\"\\u{{{code:x}}}\", {expected:?})?").unwrap();
    }
    assert_eq!(native(&format!("{lookups}    Ok(())\n")), "");
    reject(
        &format!("{lookups}    lookup(\"é\", \"different\")?\n    Ok(())\n"),
        &["allocator `a`", "table[\"different\"]", "depends on it"],
    );
}

#[test]
fn decimal_keys_match_the_native_formatter_up_to_the_byte_limit() {
    let source = program(
        r#"a = budget(4096)?
mut table: dict[str, list[i64]] = {}?
table.insert("ITEM", a.list_with_capacity[i64](8)?)?
query = f"FMT"?
drop(table.pop(query))
drop(a)
print(query, len(table))?"#,
    );
    for (field, literal) in [
        ("{-7i8:4}", "  -7"),
        ("{255u8:04}", "0255"),
        ("{0:06d}", "000000"),
        ("{1234:02d}", "1234"),
        ("{-9223372036854775808:022d}", "-009223372036854775808"),
        ("{9223372036854775807u64:020d}", "09223372036854775807"),
        ("{7:01d}{8:01d}", "78"),
        ("{7:>1d}", "7"),
        ("{-7:>4d}", "  -7"),
        ("{-7i8!r}{255u8!a}{0i32!s}", "-72550"),
        ("{True!r}/{False!s}/{True!a}", "True/False/True"),
        ("é{7:062d}", &format!("é{}7", "0".repeat(61))),
    ] {
        let example = source.replace("ITEM", literal).replace("FMT", field);
        assert_eq!(native(&example), format!("{literal} 0\n"));
        reject(
            &example.replace(&format!("\"{literal}\""), "\"different\""),
            &["allocator `a`", "table[\"different\"]", "depends on it"],
        );
    }
    let long = source
        .replace("ITEM", &format!("é{}7", "0".repeat(62)))
        .replace("FMT", "é{7:063d}");
    reject(&long, &["allocator `a`", "table[..]", "may depend"]);
    for unknown in ["{7:4096d}", "{7:0>1d}", "{7.0:.0f}"] {
        reject(
            &source.replace("ITEM", "7").replace("FMT", unknown),
            &["allocator `a`", "table[\"7\"]", "may depend"],
        );
    }
}

#[test]
fn list_positions_after_long_ranges() {
    let source = case("long_range");
    let operation = "append(&mut xs, i)?";
    assert!(native(&source).ends_with("destroy A\nbaseline\n40 [39]\n"));
    let inline = source.replace(operation, "xs.append([i]?)?");
    check(&inline).unwrap();
    check(&inline.replace("40", "1000000")).unwrap();
    let reverse = source.replace("range(40)", "range(80, 0, -2)");
    assert!(native(&reverse).ends_with("destroy A\nbaseline\n40 [2]\n"));
    let twice = source.replace(operation, "xs.append([i]?)?\n        xs.append([i]?)?");
    check(&twice.replace("pop(40)", "pop(80)")).unwrap();
    let both = source.replace(operation, "if i == 22:\n            append(&mut xs, i)?\n            continue\n        xs.append([i]?)?");
    check(&both).unwrap();
    // Exactly one iteration skips the append, even after the body of
    // the loop has been extracted into a helper.
    let skip = source
        .replace(
            operation,
            "if i == 22:\n            continue\n        append(&mut xs, i)?",
        )
        .replace("pop(40)", "pop(39)");
    let skipped = native(&skip);
    assert!(skipped.ends_with("destroy A\nbaseline\n39 [39]\n"));
    assert_eq!(native(&skip.replace("pop(39)", "pop()")), skipped);
    check(
        &skip
            .replace("range(40)", "range(1000000)")
            .replace("pop(39)", "pop(999999)"),
    )
    .unwrap();
    let two = skip
        .replace(
            "continue",
            "continue\n        if i == 23:\n            continue",
        )
        .replace("pop(39)", "pop(38)");
    let skipped_twice = native(&two);
    assert!(skipped_twice.ends_with("destroy A\nbaseline\n38 [39]\n"));
    assert_eq!(native(&two.replace("pop(38)", "pop()")), skipped_twice);
    reject(
        &two.replace("pop(38)", "pop(39)"),
        &["allocator `a`", "xs[38]"],
    );
    // The fifth comparison exceeds the bound for a single loop path.
    let many = (24..=26).fold(two.replace("pop(38)", "pop(35)"), |program, k| {
        program.replace(
            operation,
            &format!("if i == {k}:\n            continue\n        {operation}"),
        )
    });
    reject(&many, &["allocator `a`", "xs"]);
    assert!(native(&many.replace("pop(35)", "pop()")).ends_with("destroy A\nbaseline\n35 [39]\n"));
    let varying = skip
        .replace("i == 22", "len(xs) == 22")
        .replace("pop(39)", "pop(22)");
    let capped = native(&varying);
    assert!(capped.ends_with("destroy A\nbaseline\n22 [21]\n"));
    assert_eq!(native(&varying.replace("pop(22)", "pop()")), capped);
    check(&varying.replace("range(40)", "range(1000000)")).unwrap();
    let stop = varying.replace("continue", "break");
    assert_eq!(native(&stop), capped);
    assert_eq!(native(&stop.replace("len(xs) == 22", "i == 22")), capped);
    let final_write = stop.replace("break", "append(&mut xs, 100)?\n            break");
    reject(&final_write, &["xs[22]", "depends on it"]);
    assert!(
        native(&final_write.replace("pop(22)", "pop(23)"))
            .ends_with("destroy A\nbaseline\n23 [100]\n")
    );
    for (index, live) in [(21, 21), (23, 22)] {
        reject(
            &varying.replace("pop(22)", &format!("pop({index})")),
            &["allocator `a`", &format!("xs[{live}]"), "depends on it"],
        );
    }
    for (index, live) in [(39, 39), (41, 40)] {
        reject(
            &source.replace("pop(40)", &format!("pop({index})")),
            &["allocator `a`", &format!("xs[{live}]")],
        );
    }
    for early in [
        "if i == 22:\n            break",
        "if i == 22:\n            continue",
        "if len(xs) == 22:\n            continue",
        "if len(xs) == 22:\n            xs.append([8]?)?",
        "xs.clear()",
        "xs = []?",
    ] {
        let changed = source.replace(operation, &format!("{early}\n        {operation}"));
        reject(&changed, &["allocator `a`", "xs"]);
        check(&changed.replace("pop(40)", "pop()")).unwrap();
    }
}

#[test]
fn growth_can_pause_and_resume_in_descending_iteration_order() {
    let source = case("capped");
    let output = native(&source);
    assert!(output.ends_with("destroy A\nbaseline\n22 24 [68] [50] [0] [22]\n"));
    assert_eq!(native(&source.replace("pop(24)", "pop()")), output);
    assert_eq!(native(&source.replace("break", "continue")), output);
    for (before, after, kept, last) in [
        ("i > 50", "i > 20", 17, 19),
        ("len(kept) == 22", "len(kept) == 21", 21, 23),
        ("len(xs) == 12", "len(xs) == 30", 22, 23),
        ("len(kept) == 22", "len(kept) == 23", 23, 25),
    ] {
        let changed = source.replace(before, after);
        let live = last.min(24);
        reject(&changed, &["allocator `a`", &format!("xs[{live}]")]);
        let fixed = changed.replace("pop(24)", &format!("pop({last})"));
        let out = native(&fixed);
        assert!(out.contains(&format!("destroy A\nbaseline\n{kept} {last} ")));
    }
}

#[test]
fn counted_branches_distinguish_visited_values_from_skipped_values() {
    let source = case("filtered");
    assert!(native(&source).ends_with("destroy A\nbaseline\n40 [2] [47]\n"));
    let more = source.replace("== 22", "== 21");
    let less = source.replace("!= 47", "!= 48");
    let lower = source.replace("i == 22", "i <= 22");
    let upper = source.replace("i != 47", "47 <= i");
    for (input, pos, output) in [
        (&more, 41, "41 [2] [47]\n"),
        (&less, 39, "39 [4] [2]\n"),
        (&lower, 30, "30 [24] [47]\n"),
        (&upper, 51, "51 [43] [45]\n"),
    ] {
        reject(input, &["allocator `a`", "xs"]);
        let changed = input.replace("pop(40)", &format!("pop({pos})"));
        assert!(native(&changed).ends_with(output));
    }
    let twice = source.replacen("            continue", "            append(&mut xs, i)?", 1);
    reject(&twice, &["allocator `a`", "xs"]);
    assert!(native(&twice.replace("pop(40)", "pop(42)")).ends_with("42 [2] [47]\n"));
}

#[test]
fn branch_choices_keep_distinct_owners_for_returns_writes_and_operands() {
    let source = case("branch_owner");
    for (condition, old, updated, second, n) in [
        ("== 3", "red", "orange", "yellow", 8),
        ("== 4", "blue", "pink", "green", 9),
    ] {
        let out = native(&source.replace("== 3", condition));
        assert!(out.contains(&format!("destroy {old}\ncreate {second}\n")));
        assert!(out.contains(&format!("destroy {second}\n[{n}]\nfree {updated} ")));
        assert!(out.ends_with(&format!("destroy {updated}\nbaseline\n")));
    }
    reject(
        &source.replace("    drop(nodes)\n", ""),
        &[
            "first.arena",
            "`nodes` depends",
            "`change` wrote to `holder`",
        ],
    );
    reject(
        &source.replace("    drop(nodes)", "    if left:\n        drop(nodes)"),
        &["first.arena", "`nodes` may depend"],
    );
    let still_live = source.replace(
        "    drop(second)",
        "    saved = second.nodes\n    drop(second.arena)\n    drop(saved)",
    );
    reject(&still_live, &["second.arena", "`saved` depends"]);
}

#[test]
fn each_item_can_outlive_the_unrelated_provider_after_cancellation() {
    let source = case("yield_order");
    let out = native(&source);
    assert!(out.contains("destroy B\n[1]\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    let direct = source.replace("take(&mut it)", "next(it).unwrap()");
    assert_eq!(native(&direct), out);
    let moved = source.replace(
        "    second = take(&mut it)\n    drop(it)",
        "    mut moved = it\n    second = take(&mut moved)\n    drop(moved)",
    );
    assert_eq!(native(&moved), out);
    let other = source.replace(
        "    drop(second)\n    drop(b)\n    print(first)?\n    drop(first)\n    drop(a)",
        "    drop(first)\n    drop(a)\n    print(second)?\n    drop(second)\n    drop(b)",
    );
    assert!(native(&other).contains("destroy A\n[2]\nfree B "));
    for input in [&source, &direct, &moved] {
        reject(
            &input.replace("    drop(first)\n", ""),
            &[
                "allocator `a`",
                "`first` depends",
                "main.arena:4:9: storage acquired here",
            ],
        );
        reject(
            &input.replace("    drop(second)\n", ""),
            &[
                "allocator `b`",
                "`second` depends",
                "main.arena:7:9: storage acquired here",
            ],
        );
    }
    let stop = source
        .replace("    second = take(&mut it)\n", "")
        .replace("    drop(second)\n", "");
    let out = native(&stop);
    assert!(!out.contains("grant B "));
    assert!(out.contains("destroy B\n[1]\nfree A "));
    reject(
        &stop.replace("    drop(it)\n", ""),
        &["allocator `b`", "`it`", "captured by this generator"],
    );

    // Either side of the yield boundary can change which result is
    // observed next. The test condition stays opaque to this analysis.
    for uncertain in [
        stop.replace(
            "    first =",
            "    if len(f\"{1.0:.0f}\"?) == 1:\n        drop(take(&mut it))\n    first =",
        ),
        stop.replace(
            "    yield one",
            "    if len(f\"{1.0:.0f}\".unwrap()) == 1:\n        yield one",
        ),
    ] {
        reject(&uncertain, &["allocator `b`", "`first` may depend"]);
    }
}

#[test]
fn each_resume_can_transfer_a_fresh_owner_with_its_dependants() {
    let source = case("yield_owner");
    let out = native(&source);
    assert_eq!(out.matches("grant parent ").count(), 10);
    let (_, after_second) = out.split_once("destroy two\n").unwrap();
    let (_, after_read) = after_second.split_once("[1]\n").unwrap();
    assert!(after_read.contains("destroy one\n"));
    assert!(after_read.ends_with("destroy parent\nbaseline\n"));

    // A cached advance helper must instantiate a new arena on both calls.
    let helper = source
        .replace("next(it).unwrap()", "take(&mut it)")
        .replace("def main()", "def take(it: &mut Generator[Document]) -> Document:\n    next(it).unwrap()\n\ndef main()");
    assert_eq!(native(&helper), out);
    let looped = source.replace(
        "    yield make(parent, \"one\", 1)\n    yield make(parent, \"two\", 2)",
        "    for i in range(2):\n        yield make(parent, f\"doc{i}\".unwrap(), i)",
    );
    let out = native(&looped);
    assert!(
        out.split_once("destroy doc1\n")
            .unwrap()
            .1
            .split_once("[0]\n")
            .unwrap()
            .1
            .contains("destroy doc0\n")
    );
    let cancelled = source
        .replace("    two = next(it).unwrap()\n", "")
        .replace("    drop(two)\n", "");
    let out = native(&cancelled);
    assert!(!out.contains("grant two ") && out.ends_with("destroy parent\nbaseline\n"));

    for input in [&source, &helper, &looped] {
        let early = input
            .replace("    drop(parent)\n", "")
            .replace("    drop(it)", "    drop(it)\n    drop(parent)");
        reject(&early, &["allocator `parent`", "two.arena"]);
        let early = input
            .replace("    drop(one.arena)\n", "")
            .replace("    drop(nodes)", "    drop(one.arena)\n    drop(nodes)");
        reject(
            &early,
            &["allocator `one.arena`", "`nodes` depends", "main.arena:8:"],
        );
    }
}

#[test]
fn a_yielded_owner_must_be_independent_of_the_suspended_frame() {
    let source = case("yield_owner");
    let shared = source.replace(
        "    yield make(parent, \"one\", 1)",
        "    a = trace(parent, \"one\", 0).unwrap()\n    keep = a.list_with_capacity[i64](8).unwrap()\n    yield Document(a.list_with_capacity[i64](1).unwrap(), a)\n    drop(keep)",
    );
    reject(
        &shared,
        &["yielded value.arena", "during yield transfer", "`keep`"],
    );
    let backwards = source
        .replace(
            "nodes: list[i64]\n    arena: alloc.Allocator",
            "arena: alloc.Allocator\n    nodes: list[i64]",
        )
        .replace("Document(nodes, a)", "Document(a, nodes)");
    reject(&backwards, &["yielded value.arena", "pending value.nodes"]);
}

#[test]
fn a_generator_can_only_take_complete_ownership_of_an_input() {
    let source = case("yield_owner");
    let supplied = source
        .replace(
            "def produce(parent: &alloc.Allocator)",
            "def produce(parent: &alloc.Allocator, doc: Document)",
        )
        .replace("yield make(parent, \"one\", 1)", "yield doc")
        .replace(
            "    mut it = produce(&parent)",
            "    first = make(&parent, \"one\", 1)\n    mut it = produce(&parent, first)",
        );
    assert_eq!(native(&supplied), native(&source));
    let unstarted = format!(
        "{}    drop(it)\n    drop(parent)\n    print(\"baseline\")?\n    Ok(())\n",
        supplied.split_once("    one = next").unwrap().0
    );
    let out = native(&unstarted);
    assert!(!out.contains("create two\n"));
    assert!(out.contains("destroy one\n") && out.ends_with("destroy parent\nbaseline\n"));
    for input in [supplied, unstarted] {
        let held = input
            .replace(
                "    mut it =",
                "    leftover = first.arena.list_with_capacity[i64](8)?\n    mut it =",
            )
            .replace("    drop(parent)", "    drop(leftover)\n    drop(parent)");
        reject(
            &held,
            &[
                "unstarted generator cancellation",
                "frame.doc.arena",
                "leftover",
            ],
        );
    }
}

#[test]
fn suspended_generator_writes_outlive_cancellation_or_completion() {
    let source = case("generator_write");
    let out = native(&source);
    assert!(out.contains("1\ndestroy B\n[[1]]\nfree A "));
    assert!(!out.contains("grant B "));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    let pending = source.replace("    rows.clear()\n", "");
    reject(
        &pending,
        &[
            "allocator `a`",
            "`rows[0]` depends",
            "generator can write to `rows`",
        ],
    );
    let resumed = pending.replace(
        "    drop(it)",
        "    print(next(it).unwrap())?\n    drop(it)",
    );
    let out = native(&resumed);
    assert!(out.ends_with("2\n[]\ndestroy A\nbaseline\n"));
    let completed = resumed.replace("    drop(it)", "    print(next(it))?\n    drop(it)");
    assert!(native(&completed).ends_with("Option[i64].Nothing\n[]\ndestroy A\nbaseline\n"));
    let moved = resumed.replace(
        "    print(next(it).unwrap())?\n    drop(it)",
        "    mut moved = it\n    print(step(&mut moved))?\n    drop(moved)",
    );
    assert_eq!(native(&moved), out);
    let optional = pending.replace(
        "    drop(it)",
        "    if len(f\"{0.0:.0f}\"?) == 1:\n        print(next(it).unwrap())?\n    drop(it)",
    );
    let early = resumed
        .replace(
            "    out.clear()",
            "    if len(f\"{0.0:.0f}\".unwrap()) == 1:\n        return\n    out.clear()",
        )
        .replace("print(next(it).unwrap())?", "print(next(it))?");
    for input in [optional, early] {
        reject(&input, &["allocator `a`", "`rows[..]` may depend"]);
    }
    // The generator can return after its last yield with a new write.
    let finished = source
        .replace(
            "    out.append([1].unwrap()).unwrap()\n    yield 1\n    out.clear()\n    yield 2",
            "    yield 1\n    out.append([4].unwrap()).unwrap()",
        )
        .replace("    drop(it)", "    print(next(it))?\n    drop(it)");
    assert!(native(&finished).contains("Option[i64].Nothing\n[[4]]\nfree A "));
    reject(
        &finished.replace("    rows.clear()\n", ""),
        &[
            "allocator `a`",
            "`rows[0]` depends",
            "main.arena:3:16: storage acquired here",
        ],
    );

    let inner = source
        .replace("    out.append([1].unwrap()).unwrap()", "    inner = budget(1024).unwrap()\n    out.append(inner.list_with_capacity[i64](8).unwrap()).unwrap()")
        .replace("    yield 2", "    drop(inner)\n    yield 2");
    reject(
        &inner,
        &["allocator `inner`", "generator cancellation", "out[0]"],
    );
    let reborrow = source.replace("    with use(&b):", "    rows.clear()\n    with use(&b):");
    reject(&reborrow, &["conflicting borrow", "rows"]);
}

#[test]
fn independent_frames_keep_their_own_cancellation_and_completion_writes() {
    let source = case("resume_writes");
    let out = native(&source);
    assert_eq!(out.matches("grant A ").count(), 3);
    assert_eq!(out.matches("grant B ").count(), 3);
    assert!(out.contains("1\ndestroy A\n[] [[7]]\n[[2]]\nfree B "));
    assert!(out.ends_with("destroy B\nbaseline\n"));
    reject(
        &source.replace("    print(step(&mut one))?\n", ""),
        &[
            "`first[0]` depends",
            "main.arena:2:16: storage acquired here",
        ],
    );
    reject(
        &source.replace("    second.clear()\n", ""),
        &["allocator `b`", "`second[0]` depends"],
    );
    let used = source.replace("    unused =", "    mut unused =").replace(
        "    drop(unused)",
        "    print(step(&mut unused))?\n    drop(unused)",
    );
    reject(&used, &["allocator `a`", "`original[1]` depends"]);
    for resumes in [1, 2] {
        let completed = source.replace(
            "    drop(one)",
            &format!("{}    drop(one)", "    print(next(one))?\n".repeat(resumes)),
        );
        reject(
            &completed,
            &[
                "`first[0]` depends",
                "main.arena:6:16: storage acquired here",
            ],
        );
        let cleaned = completed.replace(
            "    drop(a)",
            "    print(first)?\n    first.clear()\n    drop(a)",
        );
        let out = native(&cleaned);
        assert_eq!(out.matches("Option[i64].Nothing\n").count(), resumes);
        assert!(out.contains("[[99]]\nfree A "));
    }
}

#[test]
fn matching_a_resume_keeps_the_corresponding_suspension_or_final_write() {
    let source = case("resume_branch");
    let early = native(&source);
    assert!(early.contains("1\nOption[i64].Nothing\n[[1]]\nfree A "));
    assert!(early.ends_with("destroy A\n[]\nbaseline\n"));
    let later = native(&source.replace(" == 1\n", " == 2\n"));
    assert!(later.ends_with("2\ndestroy A\n[]\nbaseline\n"));
    reject(
        &source.replace("            rows.clear()\n", ""),
        &[
            "allocator `a`",
            "`rows[0]` depends",
            "generator can write to `rows`",
        ],
    );
    reject(
        &source.replace("    rows.clear()\n    yield", "    yield"),
        &["allocator `a`", "`rows[0]` depends"],
    );
}

#[test]
fn exhaustion_runs_the_final_clear_but_break_and_refusal_can_skip_it() {
    let source = case("exhaustion");
    let out = native(&source);
    let mut runs = out.split_terminator("baseline\n");
    let visit = runs.next().unwrap();
    assert!(visit.contains("39\nfree A "));
    assert!(visit.ends_with("destroy A\n[]\n"));
    let complete = runs.next().unwrap();
    assert!(complete.contains("40\nfree B "));
    assert_eq!(complete.matches("grant B ").count(), 7);
    for fail in 1..=7 {
        let run = runs.next().unwrap();
        assert!(run.contains(&format!("refuse B {fail}\n")));
        assert_eq!(run.matches("grant B ").count(), fail - 1);
        assert_eq!(run.contains("grant A "), fail >= 3);
        assert_eq!(run.contains("[[7]]\nfree A "), fail >= 3);
        assert!(run.ends_with("destroy A\ndestroy B\n[]\n"));
    }
    assert!(runs.next().is_none());
    reject(
        &source.replace("            rows.clear()\n", ""),
        &["allocator `a`", "`rows[..]` may depend"],
    );
    // Even after the last item, a further resume must run the final clear.
    let interrupted = source.replace(
        "            print(i)?",
        "            print(i)?\n            break",
    );
    reject(&interrupted, &["allocator `a`", "`rows[0]` depends"]);
    let repaired = interrupted.replacen(
        "    drop(a)",
        "    print(rows)?\n    rows.clear()\n    drop(a)",
        1,
    );
    assert!(native(&repaired).contains("39\n[[7]]\nfree A "));
}

#[test]
fn consuming_helpers_publish_only_writes_to_the_borrowed_field_or_entry() {
    let source = case("consume");
    let out = native(&source);
    assert!(out.contains("2\nfree B "));
    assert!(out.contains("destroy B\ngrant A "));
    assert!(out.contains("1\nfree A "));
    assert!(out.ends_with("destroy A\n[] [42]\n{\"left\": [], \"right\": [[8]]}\nbaseline\n"));
    // Discarding the result admits a failed print before the final clear.
    for (name, path) in [("first", "batch.rows"), ("second", "groups[\"left\"]")] {
        let ignore = source.replace(
            &format!("forward({name})?"),
            &format!("drop(forward({name}))"),
        );
        reject(
            &ignore,
            &[
                &format!("`{path}[..]` may depend"),
                &format!("generator can write to `{path}`"),
            ],
        );
    }
    let stop = source.replace(
        "        print(value)?",
        "        print(value)?\n        break",
    );
    reject(&stop, &["allocator `b`", "`groups[\"left\"][0]` depends"]);
    let numbers = source.replace(
        "    mut batch = Batch([]?, [42]?)",
        "    numbers = with use(&a):\n        [42]?\n    mut batch = Batch([]?, numbers)",
    );
    reject(&numbers, &["allocator `a`", "`batch.numbers` depends"]);
    let right = source
        .replace(
            "    mut groups:",
            "    right = with use(&b):\n        [[8]?]?\n    mut groups:",
        )
        .replace("\"right\": [[8]?]?", "\"right\": right");
    reject(&right, &["allocator `b`", "`groups[\"right\"]` depends"]);
}

#[test]
fn dropping_a_frame_cannot_undo_a_caller_edit_after_the_last_resume() {
    let source = case("generator_write").replace("    rows.clear()\n", "");
    let idle = source.replace("    with use(&b):\n        print(step(&mut it))?\n", "");
    let out = native(&idle);
    assert!(!out.contains("grant A "));
    assert!(out.ends_with("destroy B\n[]\ndestroy A\nbaseline\n"));
    let resumed = source.replace(
        "    drop(it)",
        "    print(next(it).unwrap())?\n    drop(it)",
    );
    for input in [idle, resumed] {
        let append = input.replace(
            "    drop(it)",
            "    rows.clear()\n    with use(&a):\n        rows.append([99]?)?\n    drop(it)",
        );
        reject(&append, &["allocator `a`", "`rows[0]` depends"]);
        let out = native(&append.replace("    drop(a)", "    rows.clear()\n    drop(a)"));
        assert!(out.contains("[[99]]\nfree A "));
    }
}

#[test]
fn suspended_writes_cannot_erase_or_introduce_a_destruction_right() {
    let source = format!("import std.alloc as alloc\n{}", case("generator_write"))
        .replace("list[list[i64]]", "list[alloc.Allocator]")
        .replace("print(rows)", "print(len(rows))");
    reject(
        &source.replace("[1].unwrap()", "budget(1024).unwrap()"),
        &["allocator transferred through a suspended write"],
    );
    let input = source
        .replace("    out.append([1].unwrap()).unwrap()", "    out.clear()")
        .replace(
            "    mut it =",
            "    rows.append(budget(1024)?)?\n    mut it =",
        );
    reject(
        &input,
        &["exclusive generator access to a controlled owner"],
    );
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
            &["allocator `a`", "`rows[0]` depends"],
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
fn counter_dictionary_duplicate_keys_and_ranking_have_separate_lifetimes() {
    let source = case("counter_storage");
    let out = native(&source);
    assert_eq!(out.matches("grant table ").count(), 5);
    assert_eq!(out.matches("grant rows ").count(), 3);
    assert!(out.contains("destroy other\n1 5\n"));
    assert!(out.contains("Option[i64].Some(5) True\n"));
    assert!(out.contains("destroy table\n[(\"counter key 7\", 5)]\nfree keys "));
    assert!(out.ends_with("destroy keys\ndestroy rows\n"));
    reject(
        &source.replace("    drop(counts)\n", ""),
        &[
            "allocator `table`",
            "`counts._counts`",
            "`make` returned this backing",
        ],
    );
    reject(
        &source.replace("{7}\"?, 3", "{8}\"?, 3"),
        &[
            "allocator `other`",
            "counts._counts[\"counter key 8\"] (stored key)",
            "`std.collections.Counter.add` wrote to `counts`",
        ],
    );
    let early = source
        .replace("    drop(keys)\n", "")
        .replace("    print(best)", "    drop(keys)\n    print(best)");
    reject(&early, &["allocator `keys`", "best[..]"]);
    let zero = early.replace("most_common(1)", "least_common(0)");
    assert!(native(&zero).contains("destroy keys\n[]\n"));
    let empty = zero
        .replace("    drop(rows)\n", "")
        .replace("    print(best)", "    drop(rows)\n    print(best)");
    reject(&empty, &["allocator `rows`", "`best`"]);
}

#[test]
fn counter_errors_return_the_incoming_key_after_the_table_is_gone() {
    let source = case("counter_errors");
    let out = native(&source);
    assert_eq!(
        out.matches("destroy table\nconstruction refused\n").count(),
        2
    );
    assert_eq!(
        out.matches("destroy table\ninsert refused counter key 7\nfree keys ")
            .count(),
        3
    );
    assert!(out.contains("destroy table\ninserted\ndestroy keys\n"));
    assert!(out.contains("9223372036854775807\n"));
    assert!(out.contains("destroy table\noverflow counter key 7\nfree keys "));
    assert_eq!(out.matches("baseline\n").count(), 7);
    let early = source.replace("    drop(keys)\n", "").replace(
        "            match added:",
        "            drop(keys)\n            match added:",
    );
    reject(
        &early,
        &[
            "allocator `keys`",
            "added.Err.Allocation.0",
            "`std.collections.Counter.add` returned this backing",
        ],
    );
}

#[test]
fn unknown_scalar_dictionary_writes_cannot_leave_a_stale_branch_condition() {
    let source = r#"def set_count(dest: &mut i64, value: i64) -> ():
    *dest = value

def main() -> Result[(), IoError | AllocError]:
    mut counts = {1: 0, 2: 0}?
    which = len(f"{1.0:.0f}"?)
    match counts.get_mut(&which):
        case Some(count):
            set_count(count, which)
        case Nothing:
            print("missing")?
    keys = trace("keys", 0)?
    text = with use(&keys):
        f"counter key {7}"?
    kept = if counts[1] == 0:
        "empty"
    else:
        text
    drop(text)
    drop(keys)
    print(kept)?
    Ok(())
"#;
    for candidate in [
        source.to_string(),
        source.replace("set_count(count, which)", "*count = 1"),
    ] {
        reject(&candidate, &["allocator `keys`", "`kept` may depend"]);
    }
    let after = source.replace(
        "    drop(keys)\n    print(kept)?",
        "    print(kept)?\n    drop(kept)\n    drop(keys)",
    );
    assert!(native(&after).contains("counter key 7\nfree keys "));
    let sibling = source.replace("len(f\"{1.0:.0f}\"?)", "2");
    assert!(native(&sibling).ends_with("destroy keys\nempty\n"));
}

#[test]
fn counter_update_keeps_the_first_key_and_reports_partial_progress_on_refusal() {
    let source = case("counter_update");
    let out = native(&source);
    assert_eq!(out.matches("refuse table ").count(), 8);
    assert_eq!(out.matches("False 0 0\n").count(), 3);
    assert_eq!(out.matches("False 4 5\n").count(), 2);
    assert_eq!(out.matches("False 8 9\n").count(), 3);
    assert_eq!(out.matches("True 13 14\n").count(), 1);
    assert_eq!(out.matches("destroy input\n13 14 2\n").count(), 9);
    assert_eq!(out.matches("destroy names\nbaseline\n").count(), 9);
    assert!(!out.contains("grant scratch "));
    let partial = source.replace(
        "        counts.update(&keys[applied:]).unwrap()",
        "        drop(keys)\n        drop(input)\n        drop(names)\n        return Ok(())",
    );
    let complete = source
        .replace("    drop(names)\n", "")
        .replace("    drop(input)", "    drop(input)\n    drop(names)");
    for edit in [partial, complete] {
        reject(
            &edit,
            &[
                "allocator `names`",
                "`counts._counts[..]` may depend",
                "`update` wrote to `counts`",
            ],
        );
    }
}

#[test]
fn ranking_methods_forward_the_callers_workspace_and_keep_explicit_rows() {
    let source = case("ranking_storage");
    let out = native(&source);
    assert_eq!(out.matches("grant rows ").count(), 12);
    assert!(out.contains("refuse fail 1\nfree rows "));
    assert!(out.contains("True\ndestroy fail\n"));
    assert_eq!(out.matches("grant scratch ").count(), 1);
    assert!(out.contains("destroy table\ndestroy scratch\n20 (39, 39) (20, 20)\n"));
    assert!(out.ends_with("destroy rows\n"));
    let explicit = source.replace(
        "rows.sort_stable_by_key(key, descending)",
        "workspace = current()\n        workspace.sort_stable_by_key(rows, key, descending)",
    );
    assert_eq!(out, native(&explicit));
    let least = source.replace("most_common_in", "least_common_in");
    assert!(native(&least).contains("destroy scratch\n20 (0, 0) (19, 19)\n"));
    reject(
        &source.replace(
            "self.rows.list_with_capacity[T](capacity)",
            "list[T].with_capacity(capacity)",
        ),
        &[
            "allocator `scratch`",
            "`best` depends",
            "`rank` returned this backing",
        ],
    );
    reject(
        &source.replace("    drop(best)\n", ""),
        &["allocator `rows`", "`best`"],
    );
}

#[test]
fn scoped_sort_workspaces_cover_list_and_view_calls_and_every_refusal() {
    let source = case("sort_storage");
    let out = native(&source);
    assert_eq!(
        out.matches("destroy scratch\nFalse [\"x\", \"counter key 7\"]\nfree names ")
            .count(),
        4
    );
    assert_eq!(
        out.matches("destroy scratch\nTrue [\"counter key 7\", \"x\"]\ncounter key 7\n")
            .count(),
        2
    );
    assert_eq!(out.matches("refuse scratch ").count(), 4);
    assert_eq!(out.matches("\nx\ndestroy names\nbaseline\n").count(), 4);
    assert_eq!(out.matches("baseline\n").count(), 6);
    let explicit = source
        .replace(
            "    words.sort_stable_by_key(",
            "    ws = current()\n    ws.sort_stable_by_key(words, ",
        )
        .replace(
            "    words.sort_by_cached_key(",
            "    ws = current()\n    ws.sort_by_cached_key(words, ",
        );
    assert_eq!(out, native(&explicit));
    let early = source.replace("    drop(kept)\n", "");
    reject(&early, &["allocator `names`", "`kept` may depend"]);
    for edit in ["words.swap(0, 1)", "words.sort(True)"] {
        let changed = early.replace(
            "    drop(scratch)",
            &format!("    {edit}\n    drop(scratch)"),
        );
        reject(&changed, &["allocator `names`", "`kept` may depend"]);
    }
}

#[test]
fn a_subview_can_reorder_only_the_rows_inside_its_bounds() {
    let source = case("sort_subset");
    let out = native(&source);
    assert_eq!(out.matches("grant scratch ").count(), 4);
    assert_eq!(
        out.matches("[\"head\", \"tiny\", \"counter key 7\", \"tail\"]\n")
            .count(),
        2
    );
    assert_eq!(out.matches("destroy names\nhead\nbaseline\n").count(), 2);
    for i in [1, 2, -2, -3] {
        let changed = source.replace("pop(0)", &format!("pop({i})"));
        reject(&changed, &["allocator `names`", "`kept` may depend"]);
    }
    let last = source.replace("pop(0)", "pop(-1)");
    assert_eq!(
        native(&last)
            .matches("destroy names\ntail\nbaseline\n")
            .count(),
        2
    );
    for variant in ["0:-1", "1:", ":"] {
        let changed = source.replace("words[1:-1]", &format!("words[{variant}]"));
        let changed = if variant == "1:" {
            changed.replace("pop(0)", "pop(-1)")
        } else {
            changed
        };
        reject(&changed, &["allocator `names`", "`kept` may depend"]);
    }
}

#[test]
fn sorted_inherits_the_copy_policy_and_keeps_each_shared_string() {
    let source = case("sorted_copy");
    let out = native(&source);
    assert_eq!(out.matches("refuse rows ").count(), 3);
    assert_eq!(out.matches("copy refused\ndestroy rows\n").count(), 3);
    assert_eq!(
        out.matches("[\"x\", \"abc\", \"counter key 7\"]\n").count(),
        4
    );
    assert_eq!(
        out.matches("[\"x\", \"counter key 7\", \"abc\"]\n").count(),
        1
    );
    let explicit = source.replace(
        "    sorted(words, True)",
        "    owner = current()\n    mut values = owner.copy(words)?\n    values.sort(True)\n    Ok(values)",
    );
    assert_eq!(native(&explicit), out);
    reject(
        &source.replace("    drop(result)\n", ""),
        &[
            "allocator `rows`",
            "`result.Ok` depends",
            "main.arena:2:5: storage acquired here",
            "`ordered` returned this backing",
        ],
    );
    let early = source
        .replace("    drop(names)\n", "")
        .replace("    drop(result)", "    drop(names)\n    drop(result)");
    reject(&early, &["allocator `names`", "`result.Ok[..]` may depend"]);
}

#[test]
fn a_sort_error_can_keep_a_string_after_dropping_all_rows_and_workspace() {
    let source = case("sort_error");
    let out = native(&source);
    assert_eq!(
        out.matches("destroy scratch\ncounter key 7\nfree names ")
            .count(),
        2
    );
    assert_eq!(out.matches("grant scratch ").count(), 3);
    assert_eq!(out.matches("baseline\n").count(), 2);
    let early = source.replace("    drop(result)\n", "");
    for method in ["sort_stable_by_key", "sort_by_cached_key"] {
        let changed = early
            .replace("sort_stable_by_key", method)
            .replace("sort_by_cached_key", method);
        reject(
            &changed,
            &["allocator `names`", "`result.Err.str` may depend", method],
        );
    }
}

#[test]
fn named_keys_can_publish_errors_through_the_callers_selection() {
    let source = case("sort_callback");
    let out = native(&source);
    assert_eq!(out.matches("refuse messages ").count(), 14);
    assert_eq!(
        out.matches("destroy names\nallocation\ndestroy messages\n")
            .count(),
        14
    );
    assert_eq!(
        out.matches("destroy names\nbad key 13\nfree messages ")
            .count(),
        2
    );
    assert_eq!(out.matches("grant workspace ").count(), 24);
    assert_eq!(out.matches("baseline\n").count(), 16);
    let explicit = source.replace(
        "words.sort_stable_by_key(checked_key)",
        "workspace.sort_stable_by_key(&mut words, checked_key)",
    );
    assert_eq!(out, native(&explicit));
    let stored = source
        .replace(
            "    result = with",
            "    choose = checked_key\n    result = with",
        )
        .replace("checked_key)", "choose)");
    assert_eq!(out, native(&stored));
    for candidate in [&source, &explicit, &stored] {
        reject(
            &candidate.replace("    drop(result)\n", ""),
            &[
                "allocator `messages`",
                "`result.Err.str`",
                "storage acquired here",
            ],
        );
    }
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
fn storage_methods_choose_their_own_buffers_and_inherit_the_callers_default() {
    let source = case("channels");
    let out = native(&source);
    let mut runs = out.split_terminator("baseline\n");
    let json = runs.next().unwrap();
    assert_eq!(json.matches("grant workspace ").count(), 12);
    assert!(json.contains("refuse destination 1\nfree workspace "));
    assert!(json.contains("True\ngrant workspace 7 "));
    assert!(json.contains("destroy workspace\n[123456789,987654321]\nfree destination "));
    let fmt = runs.next().unwrap();
    assert_eq!(fmt.matches("grant scratch ").count(), 3);
    assert_eq!(fmt.matches("grant data ").count(), 2);
    assert!(fmt.contains("refuse result 1\nTrue\ngrant result 2 "));
    assert!(fmt.contains("destroy data\ndestroy scratch\ntwo independent roles for the same provider argument\nfree result "));
    let url = runs.next().unwrap();
    assert!(!url.contains("grant unused ") && !url.contains("refuse unused "));
    assert!(url.contains("refuse path 1\nTrue\ngrant path 2 "));
    assert_eq!(url.matches("grant path ").count(), 3);
    assert!(url.contains("destroy source\ndestroy unused\n/a-long-component\nfree path "));
    assert!(runs.next().is_none());

    // Flip which buffer requests inherit. The same calls now put the
    // encoder and text together and reverse the two formatter providers.
    let swapped = native(&source.replace("if count == 0:", "if count != 0:"));
    assert!(swapped.starts_with(
        "create workspace\ncreate destination\nrefuse destination 1\nTrue\ngrant destination 2 "
    ));
    assert!(!swapped.contains("grant workspace "));
    assert_eq!(swapped.matches("grant destination ").count(), 7);
    assert_eq!(swapped.matches("grant scratch ").count(), 2);
    assert_eq!(swapped.matches("grant data ").count(), 3);
    assert!(swapped.ends_with(&format!("{url}baseline\n")));
    for (change, provider, dependent) in [
        ("output", "data", "output.writer.data"),
        ("message", "dest", "message"),
        ("text", "out", "text"),
        ("path", "dest", "path"),
    ] {
        let error = check(&source.replace(&format!("    drop({change})\n"), "")).unwrap_err();
        assert!(
            error.contains(&format!("allocator `{provider}`"))
                && error.contains(&format!("`{dependent}` depends")),
            "{error}"
        );
        assert!(!error.contains("partly initialized"), "{error}");
        if change == "path" {
            assert!(error.contains("`std.url.parse_in` returned"), "{error}");
        }
    }
    reject(
        &source
            .replace("    drop(output)\n", "")
            .replacen("    drop(data)\n", "", 1),
        &["allocator `scratch`", "output._scratch.Some"],
    );
    reject(
        &source.replace(
            "destination = current()",
            "destination = self.buffers.share()",
        ),
        &[
            "allocator `workspace`",
            "`text` depends",
            "`render` returned",
        ],
    );
}

#[test]
fn json_roundtrip_releases_the_tree_before_printing_output_or_an_error() {
    let source = case("json_roundtrip");
    let out = native(&source);
    let bytes = source
        .replace("json.parse_text(text,", "json.parse(text.as_bytes(),")
        .replace(
            "    json.encode_text(&tree,",
            "    out = current()\n    json.encode_text_in(&out, &tree,",
        );
    assert_eq!(native(&bytes), out);
    let attempts: Vec<_> = out.split_terminator("baseline\n").collect();
    assert_eq!(attempts.len(), 38);
    for (i, attempt) in attempts[..37].iter().enumerate() {
        let (provider, at) = if i < 29 {
            ("scratch", i + 1)
        } else {
            ("output", i - 28)
        };
        assert_eq!(attempt.matches("refuse ").count(), 1);
        assert!(attempt.contains(&format!("refuse {provider} {at}\n")));
        assert_eq!(
            attempt.matches(&format!("grant {provider} ")).count(),
            at - 1
        );
        if provider == "scratch" {
            assert!(!attempt.contains("grant output "));
        }
        assert!(attempt.contains(
            "destroy scratch\ndestroy output\nstd.json.JsonError(fault=std.json.JsonFault.Allocation(AllocError.OutOfMemory)"
        ));
    }
    let success = attempts[37];
    assert_eq!(success.matches("grant scratch ").count(), 29);
    assert_eq!(success.matches("grant output ").count(), 8);
    assert!(success.contains(
        "destroy scratch\n{\"chosen long key\":[123,true,\"retained label sample\"]}\nfree output "
    ));
    reject(
        &source.replace("            drop(text)\n", ""),
        &[
            "allocator `output`",
            "`text` depends",
            "`normalize` returned",
        ],
    );
}

#[test]
fn recursive_json_fields_keep_tree_storage_until_their_last_copy_is_gone() {
    let source = case("json_extract");
    let (start, rest) = source
        .split_once("                    match member.value:")
        .unwrap();
    let (_, end) = rest.split_once("\n                case Nothing:").unwrap();
    let key =
        format!("{start}                    return member.key\n                case Nothing:{end}");
    for (program, text) in [
        (&source, "retained label sample"),
        (&key, "chosen long key"),
    ] {
        let out = native(program);
        assert_eq!(out.matches("grant input ").count(), 1);
        assert_eq!(out.matches("grant output ").count(), 1);
        assert!(out.contains("destroy input\n"));
        assert!(out.contains(&format!("destroy scratch\n{text}\nfree output ")));
        for edit in [
            program.replace("saved[:]?", "saved"),
            program.replace("    drop(saved)\n", ""),
        ] {
            reject(
                &edit,
                &[
                    "allocator `scratch`",
                    "may depend",
                    "`last_text` returned this backing",
                ],
            );
        }
        reject(
            &program.replace("    drop(label)\n", ""),
            &["allocator `output`", "`label` depends"],
        );
    }
}

#[test]
fn scalar_json_arms_and_positioned_errors_outlive_the_parser() {
    let source = case("json_scalars");
    let out = native(&source);
    let attempts: Vec<_> = out.split_terminator("baseline\n").collect();
    assert_eq!(attempts.len(), 7);
    for (attempt, expected) in attempts.iter().zip([
        "123456789123456789",
        "-25.125",
        "True",
        "null",
        "std.json.JsonError(fault=std.json.JsonFault.NumberOutOfRange, offset=0,",
        "std.json.JsonError(fault=std.json.JsonFault.DuplicateKey, offset=9,",
        "std.json.JsonError(fault=std.json.JsonFault.UnexpectedByte, offset=37,",
    ]) {
        assert!(attempt.contains(&format!("destroy scratch\n{expected}")));
    }
    for owner in ["Text", "Array", "Object"] {
        reject(
            &source
                .replace("Json.Int(value)", &format!("Json.{owner}(value)"))
                .replacen("print(value)?", "print(len(value))?", 1),
            &[
                "allocator `scratch`",
                "`value` may depend",
                "`std.json.parse_text` returned",
            ],
        );
    }
}

#[test]
fn decoder_event_text_uses_the_provider_active_when_the_event_is_ready() {
    let source = case("json_chunks");
    let out = native(&source);
    let attempts: Vec<_> = out.split_terminator("baseline\n").collect();
    assert_eq!(attempts.len(), 12);
    for (attempt, offset) in attempts.iter().zip([0, 0, 0, 0, 0, 3, 22, 23, 29, 53, 87]) {
        assert_eq!(attempt.matches("refuse ").count(), 1);
        assert!(attempt.contains(
            "destroy workspace\ndestroy keys\ndestroy values\ndestroy numbers\nstd.json.JsonError"
        ));
        assert!(attempt.contains(&format!(
            "JsonFault.Allocation(AllocError.OutOfMemory), offset={offset},"
        )));
    }
    let complete = attempts[11];
    for (provider, calls) in [("workspace", 8), ("keys", 1), ("values", 1), ("numbers", 1)] {
        assert_eq!(out.matches(&format!("refuse {provider} ")).count(), calls);
        assert_eq!(
            complete.matches(&format!("grant {provider} ")).count(),
            calls
        );
    }
    assert!(
        complete.contains(
            "destroy workspace\nstd.json.Event.Key(\"a long partial π name\")\nfree keys "
        )
    );
    assert!(
        complete
            .contains("destroy keys\nstd.json.Event.Text(\"a long partial value\")\nfree values ")
    );
    assert!(complete.contains("destroy values\nstd.json.Event.Number(\"123456789012345678901234567890\") 88\nfree numbers "));
    for (value, provider, dependent) in [
        ("row", "keys", "row.0"),
        ("first", "keys", "first"),
        ("second", "values", "second"),
        ("third", "numbers", "third"),
    ] {
        reject(
            &source.replace(&format!("            drop({value})\n"), ""),
            &[
                &format!("allocator `{provider}`"),
                &format!("`{dependent}` may depend"),
                "`Number`, `Text`, `Key`",
                "`read` returned this backing",
            ],
        );
    }
}

#[test]
fn refused_feed_can_retry_but_refused_event_breaks_the_decoder() {
    let source = case("json_progress");
    let out = native(&source);
    assert!(out.contains("refuse workspace 4\n0\ngrant workspace 5 "));
    assert!(out.contains("std.json.Event.Pending 30\nrefuse labels 1\ndestroy labels\n"));
    let (_, errors) = out.split_once("destroy workspace\n").unwrap();
    assert!(errors.contains("Allocation(AllocError.OutOfMemory), offset=0, line=1, column=1"));
    assert!(errors.contains("Allocation(AllocError.OutOfMemory), offset=30, line=1, column=31"));
    assert_eq!(
        errors
            .matches("JsonFault.InvalidState, offset=30, line=1, column=31")
            .count(),
        2
    );
    reject(
        &source.replace("    drop(source)\n", ""),
        &[
            "allocator `workspace`",
            "`source._window` depends",
            "`std.json.decoder`",
        ],
    );
}

#[test]
fn matching_a_copied_event_refines_surviving_copies_until_replacement() {
    let source = case("event_copies");
    let out = native(&source);
    assert!(out.ends_with(
        "destroy labels\nTrue std.json.Event.Bool(True) std.json.Event.Bool(True)\nbaseline\n"
    ));
    assert_eq!(out.matches("grant labels ").count(), 1);
    assert_eq!(
        out,
        native(&source.replace("match first:", "match &first:"))
    );
    assert_eq!(
        out,
        native(&source.replace("match first:", "match second:"))
    );
    let separate = source.replace("    second = first\n", "");
    reject(
        &separate,
        &[
            "allocator `labels`",
            "`second` may depend",
            "`put` wrote to `second`",
        ],
    );
    reject(
        &separate.replace("match first:", "match second:"),
        &["allocator `labels`", "`first` may depend"],
    );
    let assigned = separate.replace(
        "put(&mut second, event(b\"\\\"longer than a scalar\\\"\")?)",
        "second = event(b\"\\\"longer than a scalar\\\"\")?",
    );
    reject(
        &assigned,
        &[
            "allocator `labels`",
            "`second` may depend",
            "`event` returned this backing",
        ],
    );
}

#[test]
fn json_result_storage_is_independent_of_the_encoder_workspace() {
    let source = case("json_storage");
    let out = native(&source);
    let mut runs = out.split_terminator("baseline\n").collect::<Vec<_>>();
    let chunks = runs.pop().unwrap();
    let complete = runs.pop().unwrap();
    assert_eq!(complete.matches("grant workspace ").count(), 6);
    assert_eq!(complete.matches("grant out ").count(), 1);
    assert!(complete.contains("destroy workspace\n[123456789,987654321]\nfree out "));
    assert_eq!(runs.len(), 7);
    for (index, attempt) in runs.iter().enumerate() {
        let offset = [0, 0, 0, 0, 1, 11, 21][index];
        let (label, request) = if index < 6 {
            ("workspace", index + 1)
        } else {
            ("out", 1)
        };
        refused_prefix(
            complete,
            attempt,
            label,
            request,
            &format!(
                "destroy workspace\ndestroy out\nstd.json.JsonError(fault=std.json.JsonFault.Allocation(AllocError.OutOfMemory), offset={offset}, line=0, column=0)\n"
            ),
        );
    }

    // take() first needs an empty replacement. Failure leaves the old
    // byte and its offset intact. Each successful chunk outlives the encoder.
    assert!(chunks.contains("destroy unused\ngrant pending 3 "));
    assert!(!chunks.contains("grant unused "));
    assert!(chunks.contains("refuse pending 5\n"));
    assert!(chunks.contains("failed after 1 byte 1\nfree labels "));
    assert!(chunks.contains("destroy labels\ngrant pending 6 "));
    assert!(chunks.contains("4 0\nfree pending "));
    assert!(chunks.contains("91 52 50 93\nfree pending "));
    for (name, provider) in [
        ("first", "workspace"),
        ("last", "workspace"),
        ("saved", "labels"),
        ("text", "destination"),
    ] {
        reject(
            &source.replace(&format!("    drop({name})\n"), ""),
            &[&format!("allocator `{provider}`"), &format!("`{name}`")],
        );
    }
    reject(
        &source.replace("self.strings.decode_text", "self.buffers.decode_text"),
        &["allocator `workspace`", "result.Ok", "`render` returned"],
    );
}

#[test]
fn json_short_writes_keep_only_the_suffix_and_publish_callback_effects() {
    let source = case("json_writer");
    let out = native(&source);
    assert!(out.contains("True\n3 4 1 recording a partial write 42\nfree labels "));
    assert!(out.contains("destroy labels\n0 4 4 3\nfree pending "));
    assert!(out.contains("destroy pending\n91 52 50 93\nfree bytes "));
    assert_eq!(out.matches("grant bytes ").count(), 2);
    reject(
        &source.replace("    writer.saved = \"\"\n", ""),
        &[
            "allocator `labels`",
            "writer.saved",
            "`std.json.write_pending` wrote to `writer`",
        ],
    );
    reject(
        &source.replace("    drop(writer)\n", ""),
        &["allocator `storage`", "writer.sink"],
    );
}

#[test]
fn protocol_requirements_keep_their_declared_signatures() {
    let source = case("protocol");
    let out = native(&source);
    assert!(out.starts_with("create batch\nrefuse batch 1\nTrue\n"));
    assert_eq!(out.matches("grant batch ").count(), 6);
    assert!(out.contains("[7, 3]\nfree batch "));
    assert!(out.contains("[7, 4]\ngrant batch 5 "));
    assert!(out.contains("[\"selected\"]\nfree batch "));
    assert!(out.ends_with("destroy batch\n[7, 1]\n"));
    reject(
        &source.replace("    drop(saved)\n", ""),
        &["allocator `a`", "`saved`", "`singleton` returned"],
    );
    reject(
        &source.replace(
            "pub def make(self, n: i64)",
            "pub def make(self, n: i64, extra: i64)",
        ),
        &["Builder does not satisfy Batch", "signature of `make`"],
    );
}

#[test]
fn writer_allocations_follow_the_caller_through_the_generic_library_helpers() {
    let source = case("writer_receipt");
    let out = native(&source);
    let explicit = source.replace(
        "json.write_value(writer, tree, bounds)",
        "provider = current()\n    json.write_value_in(&provider, writer, tree, bounds)",
    );
    assert_ne!(explicit, source);
    assert_eq!(native(&explicit), out);

    let mut runs = out.split("baseline\n").collect::<Vec<_>>();
    let receipt = "recording a write of 4 bytes\n";
    assert_eq!(runs.pop().unwrap(), receipt);
    let split = runs.pop().unwrap();
    assert_eq!(split.matches("grant buffers ").count(), 4);
    assert_eq!(split.matches("grant output ").count(), 7);
    assert!(split.contains(&format!("destroy buffers\n{receipt}free output ")));

    let retry = runs.pop().unwrap();
    assert_eq!(retry.matches("grant pending ").count(), 4);
    assert_eq!(retry.matches("grant retry ").count(), 7);
    let (failures, success) = retry.split_once("create retry\n").unwrap();
    for (index, attempt) in failures.split("create receipt\n").skip(1).enumerate() {
        assert_eq!(attempt.matches("grant receipt ").count(), index);
        assert!(attempt.contains(&format!("refuse receipt {}\n", index + 1)));
        assert!(attempt.ends_with("True 4 4 unsent\ndestroy receipt\n"));
    }
    assert_eq!(failures.matches("refuse receipt ").count(), 7);
    assert!(success.contains("0 4\nfree pending "));
    assert!(success.contains(&format!("destroy pending\n{receipt}free retry ")));

    let complete = runs.pop().unwrap();
    assert_eq!(complete.matches("grant all ").count(), 11);
    assert!(complete.contains(&format!("{receipt}free all ")));
    assert!(complete.ends_with("destroy all\npublished\n"));
    assert_eq!(runs.len(), 11);
    for (index, attempt) in runs.iter().enumerate() {
        // The first four requests build the encoder. Failures after that
        // carry the writer's stream error at the full encoded length.
        let (fault, offset) = if index < 4 {
            ("Allocation(AllocError.OutOfMemory)", 0)
        } else {
            (
                "Stream(std.io.StreamError.Allocation(AllocError.OutOfMemory))",
                4,
            )
        };
        refused_prefix(
            complete,
            attempt,
            "all",
            index + 1,
            &format!(
                "unsent\ndestroy all\nstd.json.JsonError(fault=std.json.JsonFault.{fault}, offset={offset}, line=0, column=0)\n"
            ),
        );
    }
    reject(
        &source.replace("    drop(receipt)\n", ""),
        &[
            "allocator `labels`",
            "receipt.saved",
            "`deliver` wrote to `receipt`",
        ],
    );
    reject(
        &source.replace("    drop(sink)\n", ""),
        &[
            "allocator `output`",
            "sink.saved",
            "`std.json.write_value_in` wrote to `sink`",
        ],
    );
}

#[test]
fn direct_write_all_skips_empty_input_and_restores_the_ordinary_callback() {
    let source = case("writer_receipt");
    let (writer, _) = source.split_once("def send[").unwrap();
    let main = program(
        r#"policy = trace("label", 1)?
mut writer = Recording("unsent")
with use(&policy):
    print(std.io.write_all(&mut writer, b"Hello").is_err(), writer.saved)?
    print(std.io.write_all(&mut writer, b"Goodbye").is_ok(), writer.saved)?
    print(std.io.write_all(&mut writer, b"").is_ok(), writer.saved)?
print(std.io.write_all(&mut writer, b"Hi").is_ok(), writer.saved)?
drop(writer)
drop(policy)"#,
    );
    let out = native(&format!("{writer}{main}"));
    let receipt = "True recording a write of 7 bytes\n";
    assert!(out.contains("refuse label 1\nTrue unsent\ngrant label 2 "));
    assert_eq!(out.matches("grant label ").count(), 7);
    assert!(out.contains(&format!("{receipt}{receipt}free label ")));
    assert!(out.ends_with("True recording a write of 2 bytes\ndestroy label\n"));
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
fn dynamic_specs_release_the_input_on_success_and_the_writer_on_failure() {
    let source = case("format_spec");
    let out = native(&source);
    let mut runs = out.split_terminator("baseline\n");
    for _ in 0..3 {
        let invalid = runs.next().unwrap();
        assert_eq!(invalid.matches("grant out ").count(), 4);
        assert!(invalid.ends_with("destroy in\ndestroy out\nstd.fmt.FormatError.InvalidSpec\n"));
    }
    let complete = runs.next().unwrap();
    assert!(complete.contains("destroy in\nlong reading label ···é🙂···\nfree out "));
    assert!(complete.ends_with("destroy out\n"));
    assert!(runs.next().is_none());
    // Matching a string can leave two owners of the same backing. The
    // error arm has neither, even with the original result in scope.
    for (drop, live) in [("drop(result)", "result.Ok"), ("drop(text)", "text")] {
        reject(
            &source.replace(&format!("            {drop}\n"), ""),
            &[
                "allocator `destination`",
                &format!("`{live}` depends"),
                "`label` returned",
                "main.arena:7:5: storage acquired here",
            ],
        );
    }
    reject(
        &source.replace(
            r#"f"long reading label {data:{fill}{align}{width}.2}""#,
            "Ok(data)",
        ),
        &[
            "allocator `source`",
            "escaping value.Ok",
            "during implicit return",
            "main.arena:6:9: storage acquired here",
        ],
    );
}

#[test]
fn formatter_workspace_field_and_publication_have_separate_lifetimes() {
    let source = case("format_roles");
    let out = native(&source);
    let (failures, complete) = out
        .strip_suffix("baseline\n")
        .unwrap()
        .rsplit_once("baseline\n")
        .unwrap();
    let mut runs = failures.split("baseline\n");
    assert!(
        complete.contains("destroy input\ncreate denied\nrefuse denied 1\nTrue\ndestroy denied\n")
    );
    assert!(complete.contains("destroy writer\nrows=[123456789, 987654321]\nfree destination "));
    assert!(complete.ends_with("destroy destination\npublished\n"));
    for (name, count) in [("writer", 5), ("input", 3), ("field", 4)] {
        assert_eq!(complete.matches(&format!("grant {name} ")).count(), count);
        for n in 1..=count {
            let attempt = runs.next().unwrap();
            let (prefix, cleanup) = attempt.split_once(&format!("refuse {name} {n}\n")).unwrap();
            assert_eq!(
                prefix,
                complete
                    .split_once(&format!("grant {name} {n} "))
                    .unwrap()
                    .0
            );
            assert!(
                !cleanup.contains("grant ") && !cleanup.contains("refuse "),
                "{cleanup}"
            );
            let partial = cleanup.lines().find(|line| line.starts_with("prefix "));
            let expected = match (name, n) {
                ("writer", 4) => Some("prefix "),
                ("writer", 5) | ("field", _) => Some("prefix rows="),
                _ => None,
            };
            assert_eq!(partial, expected);
            let error = if name == "input" {
                "AllocError.OutOfMemory"
            } else {
                "std.fmt.FormatError.Allocation(AllocError.OutOfMemory)"
            };
            assert!(
                cleanup.ends_with(&format!("destroy writer\n{error}\n")),
                "{cleanup}"
            );
        }
    }
    assert!(runs.next().is_none());

    // Explicit overrides must reproduce every grant even with an ambient
    // budget too small for the first allocation in any of the three roles.
    let (_, body) = source.split_once("def attempt(").unwrap();
    let explicit = format!("import std.fmt as fmt\n\ndef attempt({body}")
        .replace("    workspace =", "    guard = budget(1)?\n    workspace =")
        .replace("start()?", "fmt.string_formatter_in(&workspace, 4096, 8)?")
        .replace(
            "render(&mut output, &rows)",
            r#"output.format_in(&field, f"rows={rows!r}")"#,
        )
        .replace(
            "publish(&output).is_err()",
            "fmt.finish_in(&denied, &output).is_err()",
        )
        .replace("publish(&output)?", "fmt.finish_in(&destination, &output)?");
    let explicit = ["workspace", "field", "denied", "destination"]
        .into_iter()
        .fold(explicit, |program, role| {
            program.replace(&format!("with use(&{role}):"), "with use(&guard):")
        });
    assert_eq!(native(&explicit), out);
    for (edit, owner, path) in [
        ("drop(rows)", "source", "rows"),
        ("drop(output)", "workspace", "output.writer.data"),
        ("drop(text)", "destination", "text"),
    ] {
        reject(
            &source.replace(&format!("    {edit}\n"), ""),
            &[
                &format!("allocator `{owner}`"),
                &format!("`{path}` depends"),
            ],
        );
    }
    reject(
        &source.replace("with use(&destination):", "with use(&workspace):"),
        &[
            "allocator `workspace`",
            "`text` depends",
            "`publish` returned",
        ],
    );
}

#[test]
fn a_report_releases_three_library_results_before_the_caller_reads_the_outcome() {
    let source = case("report");
    let out = native(&source);
    let runs = out
        .strip_suffix("budget True True\nbudget True True\n")
        .unwrap();
    let mut attempts = runs.split_terminator("baseline\n").collect::<Vec<_>>();
    let complete = attempts.pop().unwrap();
    assert!(complete.ends_with("destroy report\nTrue\n"));
    assert_eq!(complete.matches("grant report ").count(), 17);
    let usage = balanced(complete);
    assert_eq!(usage.total, 3488);
    assert_eq!((usage.peak_blocks, usage.peak_bytes), (11, 2280));

    // The URL and ranking remain live while the JSON encoder runs.
    // Each operation must preserve its own error and unwind the earlier ones.
    assert_eq!(attempts.len(), 17);
    for (index, attempt) in attempts.iter().enumerate() {
        let error = match index {
            0..=2 => "std.url.UrlError.Allocation(AllocError.OutOfMemory)".to_owned(),
            3..=9 => "AllocError.OutOfMemory".to_owned(),
            _ => {
                let offset = [0, 0, 0, 0, 1, 11, 21][index - 10];
                format!(
                    "std.json.JsonError(fault=std.json.JsonFault.Allocation(AllocError.OutOfMemory), offset={offset}, line=0, column=0)"
                )
            }
        };
        refused_prefix(
            complete,
            attempt,
            "report",
            index + 1,
            &format!("destroy report\n{error}\n"),
        );
    }

    let mut explicit = format!("import std.alloc as alloc\n{source}")
        .replace("def report(", "def report(out: &alloc.Allocator, ")
        .replace("url.parse(", "url.parse_in(&out, ")
        .replace("counts.most_common(", "counts.most_common_in(&out, ")
        .replace("json.encode_text(", "json.encode_text_in(&out, ");
    for name in ["provider", "small", "exact"] {
        explicit = explicit.replace(
            &format!("with use(&{name}):\n            report("),
            &format!("report(&{name}, "),
        );
    }
    assert!(!explicit.contains("with use("));
    assert_eq!(native(&explicit), out);
    reject(
        &source
            .replace("Result[bool,", "Result[str,")
            .replace("Ok(correct)", "Ok(encoded)"),
        &[
            "allocator `provider`",
            "`result.Ok` depends",
            "report` returned",
        ],
    );
}

#[test]
fn explicit_storage_overrides_match_implicit_grant_and_refusal_traces() {
    // Both policies must be available at the first call. Compare the
    // complete lifetime trace, including creation of the refusing one.
    let url = case("url")
        .replace("    b = trace(\"deny\", 1)?\n", "")
        .replace("    parsed =", "    b = trace(\"deny\", 1)?\n    parsed =");
    let explicit = url
        .replace(
            "with use(&a):\n        through_helper(text)?",
            "with use(&b):\n        url.parse_in(&a, text, 256)?",
        )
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
fn shared_and_mutating_methods_inherit_selection_and_track_receiver_writes() {
    let source = case("methods");
    let out = native(&source);
    assert_eq!(out.matches("grant A ").count(), 9);
    assert!(out.contains("[7, 3]\n") && out.contains("[4]\n"));
    assert!(out.contains("[7, 5]\n[[7, 2]]\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n[7, 1]\n"));

    reject(
        &source.replace("    b.finish()\n", ""),
        &[
            "b.rows[0]",
            "Builder.store",
            "explicit drop",
            "allocator selected here",
        ],
    );
    // A later failure exits before finish. Reverse local cleanup must
    // release the receiver before the provider in that case too.
    let later = source.replace("    a = trace(\"A\", 0)?\n", "").replace(
        "    with use(&a):",
        "    a = trace(\"A\", 0)?\n    with use(&a):",
    );
    reject(&later, &["error propagation", "b.rows[0]", "Builder.store"]);
}

#[test]
fn initialized_fields_and_armed_destructors_follow_the_actual_exit() {
    let source = case("hook");
    let out = native(&source);
    assert_eq!(out.matches("final ").count(), 1);
    assert!(out.contains("[11]\nfinal 1\nfree A "));
    assert!(out.contains("destroy A\nbaseline\ncreate B\ngrant B "));
    assert!(
        out.contains(
            "destroy B\nTrue\nbaseline\ncreate C\nrefuse C 1\ndestroy C\nTrue\nbaseline\n"
        )
    );

    reject(
        &source.replace(
            "nodes: list[i64]\n    arena: alloc.Allocator",
            "arena: alloc.Allocator\n    nodes: list[i64]",
        ),
        &[
            "partly initialized Document.arena",
            "pending value.nodes",
            "Document.__init__",
        ],
    );
    reject(
        &source.replace("        self.arena = a\n", "").replace(
            "        self.nodes.append(11)",
            "        self.arena = a\n        self.nodes.append(11)",
        ),
        &["allocator `a`", "during return", "self.nodes"],
    );
    reject(
        &source.replace("    doc =", "    mut doc =").replace(
            "    drop(doc)",
            "    doc.arena = budget(128)?\n    drop(doc)",
        ),
        &["doc.arena", "during replacement", "doc.nodes"],
    );
    let hook = "print(\"final\", len(self.nodes)).unwrap()";
    reject(
        &source.replace(
            hook,
            "if len(self.nodes) > 0:\n            self.nodes.clear()",
        ),
        &[
            "observation-only destructor",
            "Document.__del__",
            "mutable field access",
        ],
    );
    reject(
        &source.replace("class Document:", "def read(items: &list[i64]) -> ():\n    print(len(items)).unwrap()\nclass Document:")
            .replace(hook, "read(&self.nodes)"),
        &["observation-only destructor", "effects of `read`"],
    );
}

#[test]
fn generic_initializers_inherit_the_default_and_clean_up_every_refusal() {
    let source = case("factory");
    let out = native(&source);
    let grants = out.matches("grant A ").count();
    assert_eq!(grants, 10);
    assert_eq!(out.matches("refuse B ").count(), grants);
    assert_eq!(out.matches("True\ndestroy B\nbaseline\n").count(), grants);
    assert!(out.contains("[2]\nfinal created by the report initializer 2\nfree A "));
    assert!(out.ends_with("[1]\nfinal created by the report initializer 1\n"));
    assert_eq!(out.matches("final ").count(), 2);
    for n in 1..=grants {
        assert!(out.contains(&format!("refuse B {n}\n")));
    }
    reject(
        &source.replace("    drop(two)\n", ""),
        &["two.rows", "allocator `a`", "report"],
    );
    reject(
        &source.replace("    drop(two)", "    saved = two.label\n    drop(two)"),
        &["saved", "allocator `a`", "report"],
    );
}

#[test]
fn enum_generator_methods_capture_the_creation_policy() {
    let source = case("method_generator");
    let out = native(&source);
    assert!(out.starts_with("create A\ncreate B\n4\ngrant A "));
    assert!(out.contains("destroy B\n[17]\nfree A "));
    assert!(!out.contains("grant B "));
    reject(
        &source.replace("    drop(item)\n", ""),
        &["allocator `a`", "item"],
    );
    reject(
        &source
            .replace(
                "    item = with use(&b):",
                "    drop(a)\n    item = with use(&b):",
            )
            .replace(
                "    drop(a)\n    print(\"baseline\")",
                "    print(\"baseline\")",
            ),
        &["allocator `a`", "it"],
    );
}

fn package_workspace() -> tempfile::TempDir {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("experiments/scoped-allocators/cases/packages");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("app")).unwrap();
    std::fs::create_dir(root.join("helper")).unwrap();
    for file in ["graph.toml", "helper/lib.plenty"] {
        std::fs::copy(source.join(file), root.join(file)).unwrap();
    }
    dir
}

fn compile_package(dir: &Path, source: &str, exe: Option<&Path>) -> Result<(), String> {
    let graph = plenty::project::SourceGraph::read(&dir.join("graph.toml")).unwrap();
    let path = dir.join("app/main.arena");
    std::fs::write(&path, source).unwrap();
    plenty::scoped_alloc_spike(&path, Some(&graph), exe, &Default::default(), true)
        .map_err(|e| e.to_string())
}

fn run_package(dir: &Path, source: &str) -> String {
    let exe = dir.join("test");
    compile_package(dir, source, Some(&exe)).unwrap();
    run(source, &exe)
}

fn run_package_case(name: &str, returned_by: &str) -> String {
    let dir = package_workspace();
    let source = case(&format!("packages/app/{name}"));
    let out = run_package(dir.path(), &source);

    let bad = source.replace("    drop(rows)\n", "");
    let error = compile_package(dir.path(), &bad, None).unwrap_err();
    if name == "defaults" {
        assert!(
            error.contains("lib.plenty:20:59: storage acquired here"),
            "{error}"
        );
        assert!(
            error.contains("main.arena:12:9: `independent::lib.Batch.collect` returned"),
            "{error}"
        );
    }
    assert!(
        error.contains("`rows` depends")
            && error.contains(returned_by)
            && error.contains("lib.plenty"),
        "{error}"
    );
    out
}

#[test]
fn a_scope_used_only_in_an_imported_package_loads_its_provider() {
    let dir = package_workspace();
    let helper = dir.path().join("helper/lib.plenty");
    let source = r#"pub def number() -> Result[i64, AllocError]:
    scratch = trace("hidden", 0)?
    rows = with use(&scratch):
        [4, 5]?
    answer = rows[1]
    drop(rows)
    drop(scratch)
    Ok(answer)
"#;
    std::fs::write(&helper, source).unwrap();
    let app = format!("import helper\n{}", program("print(helper.number()?)?"));
    let out = run_package(dir.path(), &app);
    assert!(out.starts_with("create hidden\ngrant hidden 1 "));
    assert!(out.ends_with("destroy hidden\n5\n"));
    std::fs::write(&helper, source.replace("    drop(rows)\n", "")).unwrap();
    let error = compile_package(dir.path(), &app, None).unwrap_err();
    assert!(
        error.contains("lib.plenty:6:10: cannot destroy allocator")
            && error.contains("`rows` depends"),
        "{error}"
    );
}

#[test]
fn ordinary_generic_helpers_in_another_package_inherit_the_callers_choice() {
    let out = run_package_case("main", "report");
    assert_eq!(out.matches("grant package ").count(), 10);
    assert!(out.contains("refuse budget 2\nfree budget "));
    assert!(out.ends_with("True\ndestroy budget\n[\"independent package number 5\"]\n"));
}

#[test]
fn cached_calls_distinguish_allocation_sites_even_on_one_provider() {
    let source = case("same_arena");
    let out = native(&source);
    assert!(out.contains("[4]\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    let bad = source.replace("    drop(survivor)\n", "");
    for (input, selection, creation) in [
        (bad.clone(), "16:17", "17:9"),
        (bad.replace("three, four", "four, three"), "14:18", "15:9"),
    ] {
        reject(
            &input,
            &[
                "`survivor` depends",
                &format!("main.arena:{selection}: allocator selected here"),
                &format!("main.arena:{creation}: storage acquired here"),
                "`wrap` returned this backing",
            ],
        );
    }
}

#[test]
fn omitted_defaults_inherit_the_policy_and_fail_at_the_call_boundary() {
    let source = case("defaults");
    let out = native(&source);
    assert!(out.starts_with("default entry 42\n[7]\ncreate A\n"));
    let requests = out.matches("grant A ").count();
    assert_eq!(requests, 10);
    assert_eq!(out.matches("default entry 42\n").count(), 2);
    assert_eq!(out.matches("create B\n").count(), requests);
    for (prior, attempt) in out.split("create B\n").skip(1).enumerate() {
        assert!(attempt.contains(&format!("refuse B {}\n", prior + 1)));
        assert_eq!(attempt.matches("grant B ").count(), prior);
        assert_eq!(attempt.matches("free B ").count(), prior);
        assert!(attempt.contains("True\ndestroy B\nbaseline\n"));
    }
    assert!(out.ends_with("create C\nprovided\ndestroy C\n[7]\nbaseline\n"));
    reject(
        &source.replace("    drop(rows)\n", ""),
        &[
            "allocator `a`",
            "`rows` depends",
            "main.arena:2:5: storage acquired here",
            "`make` returned",
        ],
    );
    // Independent validation of a default is required even if every
    // call supplies its own value.
    let invalid = "def pick(xs: list[i64] = True) -> Result[list[i64], AllocError]:\n    Ok(xs)\n\ndef main() -> ():\n    drop(pick([1].unwrap()))\n";
    reject(invalid, &["list[i64]", "bool"]);
}

#[test]
fn package_constructor_and_generic_method_pass_on_the_callers_choice() {
    let out = run_package_case("method", "build");
    assert_eq!(out.matches("grant package ").count(), 3);
    assert!(out.contains("[9]\nfree package "));
    assert!(out.contains("destroy package\nbaseline\ncreate refused\ngrant refused "));
    assert!(out.contains("refuse refused 2\nfree refused "));
    assert!(out.ends_with("True\ndestroy refused\nbaseline\n[\"outside\"]\n"));
}

#[test]
fn package_defaults_use_defining_names_and_accept_supplied_destinations() {
    let out = run_package_case("defaults", "collect");
    assert_eq!(out.matches("grant package ").count(), 6);
    assert!(out.contains("[17]\ngrant package 4 "));
    assert!(out.contains("[5]\nfree package "));
    assert!(out.ends_with("create skipped\ndestroy skipped\n[8, 9]\nbaseline\n"));
}

#[test]
fn nested_package_work_reselects_the_callers_output_for_every_allocation() {
    let dir = package_workspace();
    let source = case("packages/app/pipeline");
    let out = run_package(dir.path(), &source);
    let mut attempts = out.split_terminator("baseline\n").collect::<Vec<_>>();
    let complete = attempts.pop().unwrap();
    let report =
        "Monthly reading list [\"01: Introduction to plants\", \"03: A garden in spring\"]\n";
    let usage = balanced(complete);
    assert_eq!((usage.peak_blocks, usage.peak_bytes), (19, 2560));
    assert!(complete.contains(&format!("destroy scratch\n{report}free out ")));
    assert!(complete.ends_with("destroy out\n"));
    assert_eq!(complete.matches("grant scratch ").count(), 9);
    assert_eq!(complete.matches("grant out ").count(), 21);
    assert_eq!(
        complete
            .split_once(report)
            .unwrap()
            .1
            .matches("free out ")
            .count(),
        7
    );

    // Every refusal follows exactly the successful prefix, then unwinds
    // both scopes without publishing a partial report or trying again.
    let requests = (1..=9)
        .map(|i| ("scratch", i))
        .chain((1..=21).map(|i| ("out", i)));
    assert_eq!(attempts.len(), 30);
    for ((label, n), attempt) in requests.zip(attempts) {
        refused_prefix(
            complete,
            attempt,
            label,
            n,
            "destroy scratch\nAllocError.OutOfMemory\ndestroy out\n",
        );
    }

    // Forcing system storage bypasses every output refusal, even when
    // the caller wants the very first allocation to fail.
    let system = run_package(
        dir.path(),
        &source.replace("with use(&output)", "with system()"),
    );
    assert!(!system.contains("grant out ") && !system.contains("refuse out "));
    assert_eq!(system.matches("refuse scratch ").count(), 9);
    assert_eq!(system.matches(report).count(), 22);
}

#[test]
fn a_package_edit_that_shares_a_nested_field_invalidates_the_callers_drop() {
    let dir = package_workspace();
    let app = case("packages/app/pipeline");
    let helper = dir.path().join("helper/lib.plenty");
    let source = std::fs::read_to_string(&helper).unwrap();
    let wrong = app.replace("with use(&output)", "with use(&scratch)");
    let error = compile_package(dir.path(), &wrong, None).unwrap_err();
    assert!(
        error.contains("`report` depends")
            && error.contains("lib.plenty:40:5: storage acquired here"),
        "{error}"
    );

    for (before, after, field) in [
        ("names[0][:]?", "names[0]", "title"),
        ("f\"{i:02d}: {names[i]}\"?", "names[i]", "rows[0]"),
    ] {
        std::fs::write(&helper, source.replace(before, after)).unwrap();
        let error = compile_package(dir.path(), &app, None).unwrap_err();
        for note in [
            "main.arena:13:10: cannot destroy allocator `scratch`",
            &format!("`report.value.{field}` depends"),
            "main.arena:6:18: allocator selected here",
            "lib.plenty:30:6: storage acquired here",
            "main.arena:11:13: `independent::lib.publish` returned",
        ] {
            assert!(error.contains(note), "{note} missing in {error}");
        }
    }
}

#[test]
fn repeated_owning_slices_point_to_the_surviving_call() {
    // Both calls reuse the same wrapper for omitted stop and step.
    for value in ["\"long source string\"", "[1, 2, 3]?"] {
        let source = program(&format!(
            "value = {value}\na = trace(\"a\", 0)?\nfirst = with use(&a):\n    value[2:]?\ndrop(first)\nsecond = with use(&a):\n    value[2:]?\ndrop(a)\nprint(second)?"
        ));
        reject(
            &source,
            &[
                "`second`",
                "main.arena:7:19: allocator selected here",
                "main.arena:8:9: storage acquired here",
            ],
        );
    }
}

#[test]
fn shared_patterns_keep_possible_backing_after_losing_the_variant() {
    let source = case("borrowed_variant");
    let out = native(&source);
    assert!(out.contains("counter key 7\nfree names "));
    assert!(out.ends_with("destroy names\n"));
    let early = source.replace("    drop(kept)\n", "");
    reject(&early, &["allocator `names`", "`kept` may depend"]);
    // A precise index leaves the original Missing variant at the front.
    let known = early.replace("len(f\"{1.0:.0f}\"?)", "0");
    assert!(native(&known).ends_with("missing\ndestroy names\n"));
}

#[test]
fn url_codecs_and_reconstruction_match_explicit_storage_at_each_refusal() {
    let source = case("url_codec");
    let out = native(&source);
    let attempts: Vec<_> = out.split_terminator("baseline\n").collect();
    assert_eq!(attempts.len(), 30);
    for (n, attempt) in attempts[..29].iter().enumerate() {
        assert_eq!(attempt.matches("grant url ").count(), n);
        assert!(attempt.contains(&format!("refuse url {}\n", n + 1)));
        assert!(
            attempt.ends_with("std.url.UrlError.Allocation(AllocError.OutOfMemory)\ndestroy url\n")
        );
    }
    assert_eq!(attempts[29].matches("grant url ").count(), 29);
    assert!(attempts[29].contains(
        r#"("https://example.test:8080/a?long%20key=value%26other&short=two%2Bparts#frag", 40, 2)"#
    ));
    let mut explicit = source
        .replace("    bytes = url.", "    pool = current()\n    bytes = url.")
        .replace("result.to_string()", "result.to_string_in(&pool)");
    for operation in [
        "encode_bytes",
        "decode_bytes",
        "encode",
        "decode",
        "query_pairs",
        "query_text",
    ] {
        explicit = explicit.replace(
            &format!("url.{operation}("),
            &format!("url.{operation}_in(&pool, "),
        );
    }
    assert_eq!(out, native(&explicit));
    reject(
        &source.replace("    drop(result)\n", ""),
        &[
            "allocator `out`",
            "`result.Ok.0` depends",
            "`transform` returned this backing",
        ],
    );
}

#[test]
fn url_query_storage_follows_the_actual_factory_and_the_extracted_field() {
    // The local list inside std.url.query_pairs_in and the user
    // function that calls it are both named pairs.
    let source = case("url_storage");
    let out = native(&source);
    let attempts: Vec<_> = out.split_terminator("baseline\n").collect();
    assert_eq!(attempts.len(), 14);
    for (provider, calls) in [("scratch", 6), ("entries", 3), ("labels", 4)] {
        assert_eq!(out.matches(&format!("refuse {provider} ")).count(), calls);
        assert_eq!(
            attempts[13].matches(&format!("grant {provider} ")).count(),
            calls
        );
    }
    for attempt in &attempts[..13] {
        assert!(attempt.ends_with(
            "destroy entries\ndestroy labels\nstd.url.UrlError.Allocation(AllocError.OutOfMemory)\n"
        ));
    }
    assert!(attempts[13].contains("destroy entries\nsecond name two+parts\nfree labels "));
    let renamed = source
        .replace("def pairs(", "def load_pairs(")
        .replace("        pairs(&policy,", "        load_pairs(&policy,");
    assert_eq!(out, native(&renamed));
    for (method, provider) in [
        ("destination", "labels"),
        ("self.rows", "entries"),
        ("self.buffers", "scratch"),
    ] {
        let early = source
            .replace("destination.decode_text", &format!("{method}.decode_text"))
            .replace("            drop(last)\n", "");
        let path = if provider == "scratch" {
            "result.Ok[..]"
        } else {
            "last.key"
        };
        reject(
            &early,
            &[
                &format!("allocator `{provider}`"),
                path,
                "`pairs` returned this backing",
            ],
        );
    }
}

#[test]
fn url_errors_outlive_the_workspace_and_an_empty_list_keeps_its_provider() {
    let source = case("url_errors");
    let out = native(&source);
    assert!(out.ends_with(concat!(
        "destroy scratch\n(std.url.UrlError.InvalidEscape(10), std.url.UrlError.InvalidEscape(28), ",
        "std.url.UrlError.InvalidUtf8, std.url.UrlError.InvalidPort(21))\nbaseline\n"
    )));
    // A user-defined method has the same spelling as Url.to_string.
    let other = r#"import std.url as url

class Record:
    value: str
    def to_string(self) -> str:
        self.value

def main() -> Result[(), IoError | AllocError | url.UrlError]:
    a = trace("output", 0)?
    value = Record("literal value")
    message = with use(&a):
        value.to_string()
    items = with use(&a):
        url.query_pairs("")?
    print(len(items))?
    drop(items)
    drop(a)
    print(message)?
    Ok(())
"#;
    let out = native(other);
    assert_eq!(out.matches("grant output ").count(), 2);
    assert!(out.ends_with("destroy output\nliteral value\n"));
    reject(
        &other.replace("    drop(items)\n", ""),
        &["allocator `a`", "`items` depends"],
    );
}

#[test]
fn sqlite_statement_readers_inherit_output_storage_and_append_to_the_existing_buffer() {
    let source = case("sqlite_values");
    let out = native(&source);
    assert_eq!(out.matches("refuse output ").count(), 7);
    assert_eq!(out.matches("True\ndestroy output\nbaseline\n").count(), 7);
    assert!(out.contains("caption_long_name long text 1 long text 1 255 0\n"));
    assert!(out.contains("create scratch\nTrue True\nrefuse payload 3\nTrue 2\ngrant payload 4 "));
    assert!(out.contains("destroy scratch\n255 4\n"));
    assert!(!out.contains("grant scratch "));
    assert!(out.ends_with("destroy payload\nbaseline\n"));

    let mut explicit = source
        .replace("    label = row.", "    pool = current()\n    label = row.")
        .replace("        row.blob(1)?", "        row.blob_in(1, &payload)?");
    for (name, column, provider) in [
        ("column_name", 0, "pool"),
        ("text", 0, "pool"),
        ("optional_text", 0, "pool"),
        ("blob", 1, "pool"),
        ("optional_blob", 1, "pool"),
        ("optional_text", 2, "scratch"),
        ("optional_blob", 2, "scratch"),
    ] {
        explicit = explicit.replace(
            &format!("row.{name}({column})"),
            &format!("row.{name}_in({column}, &{provider})"),
        );
    }
    assert_eq!(out, native(&explicit));
    for (field, ty, certainty) in [
        ("label", "str", "may depend"),
        ("first", "str", "may depend"),
        ("other", "str", "may depend"),
        ("raw", "Bytes", "depends"),
        ("photo", "Bytes", "depends"),
    ] {
        let early = source
            .replace("    drop(result)\n", "")
            .replace("Ok(photo)", &format!("Ok({field})"))
            .replace("Result[Bytes,", &format!("Result[{ty},"));
        reject(
            &early,
            &[
                "allocator `output`",
                &format!("`result.Ok` {certainty}"),
                "`load` returned this backing",
            ],
        );
    }
    reject(
        &source.replace("    drop(image)\n", ""),
        &["allocator `payload`", "`image` depends"],
    );
}

#[test]
fn sqlite_row_storage_follows_the_factory_and_the_field_that_leaves_the_row() {
    let source = case("sqlite_rows");
    let out = native(&source);
    let attempts: Vec<_> = out.split_terminator("baseline\n").collect();
    assert_eq!(attempts.len(), 10);
    for (n, attempt) in attempts[..9].iter().enumerate() {
        assert_eq!(
            *attempt,
            format!("{}0\n{}refused\n", "1\n".repeat(n), "-1\n".repeat(n))
        );
    }
    // Six payload grants and three for the list. Only the extracted
    // blob's two grants survive the row and list.
    assert_eq!(
        attempts[9],
        format!(
            "{}2 False False\n{}128\n-1\n-1\n8\n",
            "1\n".repeat(9),
            "-1\n".repeat(7)
        )
    );
    for method in ["reader.collect()", "reader.collect_in(&a)"] {
        assert_eq!(
            out,
            native(&source.replace("reader.collect_in(&data)", method))
        );
    }
    let early = source.replace("            drop(photo)\n", "");
    for kept in [
        early.clone(),
        early
            .replace("(i64, Bytes)", "(i64, str)")
            .replace("row.photo.unwrap()", "row.name.unwrap()")
            .replace("print(photo[0])", "print(photo)"),
    ] {
        reject(
            &kept,
            &[
                "allocator `a`",
                "`photo` may depend",
                "main.arena:23:9: storage acquired here",
                "`unpack` returned this backing",
            ],
        );
    }

    let independent = early.replace(
        "        list[T]()",
        "        with system():\n            list[T]()",
    );
    assert_eq!(
        native(&independent),
        "2 False False\n128\n8\nbaseline\n".repeat(10)
    );
}

#[test]
fn sqlite_row_fields_handle_nulls_omitted_columns_and_scalar_decoders() {
    let source = case("sqlite_rows");
    let nulls = source.replace(
        "'long text 1' AS name, x'ff' AS photo",
        "NULL AS name, NULL AS photo",
    );
    let out = native(&nulls);
    assert_eq!(out.matches("refused\nbaseline\n").count(), 6);
    assert_eq!(out.matches("2 True True\n").count(), 4);
    let missing = source
        .replace(", 'long text 1' AS name", "")
        .replace(", 'long text 2'", "");
    let out = native(&missing);
    assert_eq!(out.matches("refused\nbaseline\n").count(), 7);
    assert_eq!(out.matches("2 True False\n").count(), 3);

    let more = source
        .replace(
            "    id: i64",
            "    id: i64\n    active: bool\n    code: u64\n    decimal: f64",
        )
        .replace("AS id,", "AS id, 1 AS active, 4 AS code, 1.0 AS decimal,")
        .replace("SELECT 8,", "SELECT 8, 0, 3, 5.0,");
    assert_eq!(native(&more), native(&source));
    let fallback = source.replace("    id: i64", "    id: i64\n    tags: Option[list[str]]");
    reject(&fallback, &["fallback SQLite row decoder"]);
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
fn kv_storage_can_charge_key_and_value_to_different_providers() {
    let source = case("kv_storage");
    let out = native(&source);
    assert_eq!(out.matches("refuse fail ").count(), 2);
    assert_eq!(out.matches("grant keys ").count(), 8);
    assert_eq!(out.matches("grant values ").count(), 8);
    assert_eq!(
        out.matches("free keys 193\nTrue\ndestroy fail\n").count(),
        2
    );
    assert_eq!(out.matches("97 65 2\n").count(), 2);
    assert_eq!(out.matches("True\nTrue\ngrant values 3 ").count(), 2);
    assert_eq!(out.matches("66 3\n").count(), 2);
    assert_eq!(
        out.matches("destroy keys\ndestroy values\nbaseline\n")
            .count(),
        2
    );

    // Unknown lengths prevent choosing either callback branch statically.
    for (field, sibling) in [("key", "value"), ("value", "key")] {
        let saved = source.replace(
            "    drop(entry)",
            &format!("    saved = entry.{field}\n    drop(entry.{sibling})"),
        );
        reject(
            &saved,
            &[
                "allocator `keys`",
                "`saved` may depend",
                "`next_pair` returned",
            ],
        );
        let other_first = saved.replace(
            "    drop(keys)\n    drop(values)",
            "    drop(values)\n    drop(keys)",
        );
        reject(
            &other_first,
            &[
                "allocator `values`",
                "`saved` may depend",
                "`next_pair` returned",
            ],
        );
    }
}

#[test]
fn kv_partial_copy_releases_before_retry_and_scan_does_not_retain_policy() {
    let source = case("kv");
    let out = native(&source);
    assert_eq!(out.matches("grant A ").count(), 2);
    assert_eq!(out.matches("free A ").count(), 2);
    assert_eq!(out.matches("grant B ").count(), 4);
    assert!(out.contains("True\ndestroy A\ncreate B\ngrant B 1 "));
    assert!(out.contains("97 65\n"));
    assert_eq!(out.matches("grant read ").count(), 2);
    assert!(out.contains("destroy B\ncreate read\ngrant read 1 "));
    assert!(out.contains("66\nfree read "));
    assert!(out.ends_with("destroy read\ncreate C\nTrue True\ndestroy C\n"));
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
