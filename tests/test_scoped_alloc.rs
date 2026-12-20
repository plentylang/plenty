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

pub(super) fn check(source: &str) -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.arena");
    std::fs::write(&path, source).unwrap();
    plenty::scoped_alloc_spike(&path, None, None, &Default::default(), true, true)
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
    native_with_cleanup(source, true)
}

fn native_with_cleanup(source: &str, bulk: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.arena");
    let exe = dir.path().join("test");
    std::fs::write(&path, source).unwrap();
    plenty::scoped_alloc_spike(&path, None, Some(&exe), &Default::default(), true, bulk)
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
                assert_eq!(
                    live.insert((*label, size), (number(seq), request)),
                    None,
                    "{line}"
                );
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
                requested -= live.remove(&(*label, size)).expect(line).1;
                bytes -= size;
            }
            ["destroy", label] => {
                assert!(providers.remove(label).is_some(), "{line}");
                assert!(!live.keys().any(|(l, _)| l == label), "{line}: {live:?}")
            }
            // These cases open a fresh parent. Its first request owns the
            // whole region. Only output blocks can remain before observation.
            ["outside"] => {
                assert_eq!(providers.len(), 1);
                assert!(
                    live.values().all(|&(seq, _)| seq > 1),
                    "scratch still live at exit: {live:?}"
                );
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
        "def main() -> ():\n    pass\n\ndef spike_bump() -> ():\n    pass\n",
        &["main.arena:4:", "`spike_bump` reserved"],
    );
}

#[test]
fn ordinary_budget_and_pool_helpers_can_be_used_inside_selection() {
    let source = r#"
def budget() -> i64:
    21

def pool(count: i64) -> Result[list[i64], AllocError]:
    [count, count]

def main() -> Result[(), IoError | AllocError]:
    data = trace("data", 0)?
    values = with use(&data):
        pool(budget())?
    drop(data)
    print(values)?
    Ok(())
"#;
    let out = native(source);
    assert!(out.contains("grant data 1 "));
    assert!(out.contains("[21, 21]\n"));
    assert!(out.ends_with("destroy data\n"));
}

#[test]
fn scratch_reclaims_every_iteration_and_every_partial_exit() {
    let out = native(&case("reclaim"));
    assert_eq!(out.matches("baseline parent\n").count(), 1000);
    for iteration in out.split("baseline parent\n").take(1000) {
        assert_eq!(iteration.matches("grant parent ").count(), 1);
        assert_eq!(iteration.matches("free parent ").count(), 1);
    }
    let partial = native(&case("partial"));
    assert_eq!(partial.matches("True\nbaseline parent").count(), 4000);
    assert_eq!(partial.matches("refuse setup 1\n").count(), 1000);
}

#[test]
fn nested_selection_growth_moves_and_exit_edges() {
    let source = case("basic");
    let out = native(&source);
    assert!(out.contains("[4, 5, 7, 1, 2, 3, 123]\n"));
    assert_eq!(out.matches("grant B ").count(), 3);
    assert!(out.contains("grant A 6 "));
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
}

#[test]
fn tuple_and_sequence_slices_use_the_checked_receiver_and_evaluate_bounds_once() {
    let source = r#"import std.bytes as binary

class Row:
    count: i64

def once() -> (i64, i64, i64):
    print("called").unwrap()
    (5, 6, 7)

def step() -> NonZero[i64]:
    print("step").unwrap()
    NonZero.try_from(-2).unwrap()

def main() -> Result[(), IoError | AllocError]:
    rows = (1, 2, 3)
    data = [1, 2, 3, 4]?
    text = "gardenia butterfly ΩΔ"
    buf = binary.from_text(&text)?
    mut table = clist[Row].with_capacity(2)?
    table.append(Row(11)).unwrap()
    table.append(Row(22)).unwrap()
    out = trace("out", 0)?
    with use(&out):
        print(rows[1:3], once()[::-1], (8, 9)[0:0])?
        print(data.slice(1, 3)?, data[::-1]?)?
        print(text[::-1]?, (&text[1:])[-2::-1]?)?
        print(buf[2:6]?, b"abcdef"[::step()]?)?
        back = table[::-1]?
        print(back[0].count, back[1].count)?
    drop(out)
    print("baseline")?
    with use(trace("out", 1)?):
        print(data.slice(1, 3).is_err())?
    with use(trace("out", 1)?):
        print(data[::-1].is_err())?
    with use(trace("out", 1)?):
        print(text[::-1].is_err())?
    with use(trace("out", 1)?):
        print((&text[1:])[-2::-1].is_err())?
    with use(trace("out", 1)?):
        print(buf[2:6].is_err())?
    with use(trace("out", 1)?):
        print(b"abcdef"[::2].is_err())?
    with use(trace("out", 1)?):
        print(table[::-1].is_err())?
    Ok(())
"#;
    let out = native(source);
    let (out, refused) = out.split_once("baseline\n").unwrap();
    assert!(out.starts_with("create out\ncalled\n(2, 3) (7, 6, 5) ()\ngrant out 1 "));
    assert_eq!(out.matches("step\n").count(), 1);
    assert!(out.contains("[2, 3] [4, 3, 2, 1]\n"));
    assert!(out.contains("ΔΩ ylfrettub ainedrag Ω ylfrettub ainedra\n"));
    assert!(out.contains("b\"rden\" b\"fdb\"\n"));
    assert!(out.contains("22 11\n"));
    // Refuse the first request separately for each representation. A
    // successful slice here would silently allocate outside the selection.
    assert_eq!(
        refused,
        "create out\nrefuse out 1\nTrue\ndestroy out\n".repeat(7)
    );
}

#[test]
fn list_slice_reserves_the_destination_before_transferring_any_element() {
    let out = native(
        r#"class Guard:
    id: i64
    def __del__(self) -> ():
        print("drop", self.id).unwrap()

def consume(items: list[Guard]) -> list[Guard]:
    items

def trial(at: i64) -> Result[(), AllocError | IoError]:
    a = trace("A", 0)?
    data = with use(&a):
        [Guard(10), Guard(20), Guard(30)]?
    drop(a)
    out = trace("B", at)?
    result = with use(&out):
        consume(data).slice(1, 2)
    print("returned", result.is_err())?
    drop(out)
    drop(result)
    print("baseline")?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    for at in range(4):
        trial(at)?
    Ok(())
"#,
    );
    let mut runs = out.split_terminator("baseline\n");
    for at in 0..=3 {
        let run = runs.next().unwrap();
        let events: Vec<_> = run
            .lines()
            .filter(|line| {
                line.starts_with("drop ")
                    || line.starts_with("returned ")
                    || line.starts_with("destroy ")
            })
            .collect();
        if at == 0 {
            assert_eq!(run.matches("grant B ").count(), 3);
            assert_eq!(
                events,
                [
                    "drop 10",
                    "drop 30",
                    "destroy A",
                    "returned False",
                    "drop 20",
                    "destroy B"
                ]
            );
        } else {
            assert!(run.contains(&format!("refuse B {at}\n")));
            assert_eq!(
                events,
                [
                    "drop 10",
                    "drop 20",
                    "drop 30",
                    "destroy A",
                    "returned True",
                    "destroy B"
                ]
            );
        }
    }
    assert!(runs.next().is_none());
    reject(
        &program(
            "items = [[1]?]?\nout = trace(\"out\", 0)?\nwith use(&out):\n    drop(items.slice(0, 1))",
        ),
        &["slice with owned elements requires an owned temporary"],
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
    plenty::scoped_alloc_spike(&path, None, Some(&exe), &Default::default(), true, true).unwrap();
    let output = Command::new(exe).current_dir(dir.path()).output().unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Bytes.slice: start..stop is outside 0..=len()")
    );
}

#[test]
fn nested_native_results_keep_their_own_provider_through_growth_and_last_drop() {
    let source = case("native_owners");
    let swapped = source
        .replace("use(&a)", "use(&temp)")
        .replace("use(&b)", "use(&a)")
        .replace("use(&temp)", "use(&b)");
    for (body, outer, inner) in [
        (&source, "catalog", "report"),
        (&swapped, "report", "catalog"),
    ] {
        let out = native(body);
        let (built, live) = out.split_once("published\n").unwrap();
        assert!(!built.contains("destroy "));
        assert_eq!(built.matches(&format!("grant {outer} ")).count(), 4);
        assert_eq!(built.matches(&format!("grant {inner} ")).count(), 6);
        let (grown, end) = live.split_once("11 3 True 22 42\n").unwrap();
        assert_eq!(grown.matches(&format!("grant {outer} ")).count(), 2);
        assert!(!grown.contains(inner));
        let (labels, last) = end.split_once("last shared owner\n").unwrap();
        assert!(!labels.contains("destroy "));
        assert!(last.starts_with(&format!("free {inner} ")));
        assert!(last.contains(&format!("destroy {inner}\nfree {outer} ")));
        assert!(last.contains(&format!("last column owner\nfree {outer} ")));
        assert!(last.ends_with(&format!("destroy {outer}\nbaseline\n")));
    }
}

#[test]
fn shared_drops_the_payload_once_on_refusal_or_after_the_last_share() {
    let source = case("shared_owner");
    let out = native(&source);
    let (refused, kept) = out.split_once("baseline\n").unwrap();
    assert_eq!(out.matches("drop maplemaplemaplemaple\n").count(), 2);
    assert!(refused.contains("refuse owner 1\ndrop maplemaplemaplemaple\nfree data "));
    assert!(refused.ends_with("destroy data\ndestroy owner\nAllocError.OutOfMemory\n"));
    assert!(kept.contains("kept maplemaplemaplemaple\ndrop maplemaplemaplemaple\nfree data "));
    assert!(kept.contains("destroy data\nfree owner "));
    assert!(kept.ends_with("destroy owner\nbaseline\n"));
    assert_eq!(
        native(&source.replace("Shared[Document](value)", "Shared(value)")),
        out
    );
}

#[test]
fn empty_displays_and_constructors_match_through_growth_and_refusal() {
    let source = r#"def make() -> Result[(list[i64], dict[i64, str]), AllocError]:
    rows: list[i64] = []?
    words: dict[i64, str] = {}?
    Ok((rows, words))

def run(n: i64) -> Result[(), IoError | AllocError]:
    root = trace("output", n)?
    pair = with use(&root):
        make()?
    drop(root)
    mut rows, counts = pair
    with system():
        rows.append(42)?
        counts.insert(42, "a newly added entry")?
    print(rows[0], counts[42])?
    Ok(())

def main() -> Result[(), IoError | AllocError]:
    for i in range(9):
        print(i, run(i).is_ok())?
    Ok(())
"#;
    let constructors = source
        .replace("= []?", "= list[i64]()?")
        .replace("= {}?", "= dict[i64, str]()?");
    let expected = native(&constructors);
    assert_eq!(native(source), expected);
    assert_eq!(expected.matches("refuse output ").count(), 8);
    assert_eq!(expected.matches("destroy output\n").count(), 9);
    assert!(expected.contains("42 a newly added entry\n"));
}

#[test]
fn empty_columns_need_a_fallible_constructor_to_retain_the_selected_allocator() {
    let source = r#"class Row:
    count: i64

def fresh() -> clist[Row]:
    clist[Row]()

def main() -> Result[(), IoError | AllocError]:
    a = trace("col", 1)?
    mut rows = with use(&a):
        fresh()
    drop(a)
    print(rows.reserve(1).is_ok())?
    drop(rows)
    print("baseline")?
    Ok(())"#;
    for constructor in ["clist[Row]()", "clist[Row].new()"] {
        let helper = source.replace("clist[Row]()", constructor);
        let reasons = [
            "an empty clist cannot retain the selected allocator",
            "clist[Row].with_capacity(0)?",
        ];
        reject(&helper, &reasons);
        reject(
            &helper.replace("        fresh()", &format!("        {constructor}")),
            &reasons,
        );
        let ordinary = helper.replace("with use(&a):\n        fresh()", "fresh()");
        assert_eq!(
            native(&ordinary),
            "create col\ndestroy col\nTrue\nbaseline\n"
        );
    }
}

#[test]
fn utf8_validation_and_inline_text_do_not_spend_the_first_request() {
    let out = native(
        r#"def main() -> Result[(), IoError | AllocError]:
    bytes = [255u8, 77u8, 88u8, 88u8, 88u8, 88u8, 88u8, 88u8, 88u8]?
    short = [97u8]?
    a = trace("bad", 1)?
    (invalid, tiny, failed) = with use(&a):
        (decode_utf8(bytes), decode_utf8(short), encode_utf8("maple tree"))
    drop(a)
    match invalid:
        case Ok(text):
            print(text)?
        case Err(reason):
            print(reason)?
    print(tiny?, failed.is_err())?
    print("baseline")?
    Ok(())"#,
    );
    assert_eq!(
        out,
        "create bad\nrefuse bad 1\ndestroy bad\nIoError.Data(DataError.InvalidUtf8)\na True\nbaseline\n"
    );
}

#[test]
fn generic_copies_keep_capacity_and_use_selection_only_for_owned_storage() {
    let source = case("storage_copy");
    let out = native(&source);
    let (built, released) = out.split_once("16 4 71 -31 [32, 63]\nBox(-7)\n").unwrap();
    // The fixed list needs three requests. In the static list only the box needs one.
    assert_eq!(built.matches("grant rows ").count(), 4);
    assert_eq!(built.matches("grant record ").count(), 3);
    assert!(!built.contains("destroy "));
    assert!(released.contains("destroy rows\nfree record "));
    assert!(released.ends_with("destroy record\nbaseline\n"));
    let plain = source
        .replace("StaticList[Box[i64], 4]", "StaticList[i64, 4]")
        .replace("Box(-7)?", "-7");
    let out = native(&plain);
    assert_eq!(out.matches("grant rows ").count(), 3);
    assert!(out.contains("16 4 71 -31 [32, 63]\n-7\n"));
}

#[test]
fn native_selection_checks_the_result_loan_and_borrows_both_key_sets() {
    reject(
        r#"class Window:
    data: &[i64]

def main() -> Result[(), IoError | AllocError]:
    xs = [1]?
    window = Window(&xs[:])
    a = trace("copy", 0)?
    with use(&a):
        drop(copy(&window))
    Ok(())"#,
        &["copy result cannot carry a loan", "Window"],
    );
    reject(
        r#"def clear(items: &mut dict[i64, bool]) -> set[i64]:
    items.clear()
    set[i64]().unwrap()

def main() -> Result[(), IoError | AllocError]:
    a = trace("keys", 0)?
    mut data = {1: True}?
    with use(&a):
        drop(data.keys().union(clear(&mut data)))
    Ok(())"#,
        &["conflicting borrow", "data"],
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
fn recursive_and_indirect_effects_are_relative_to_each_callers_policy() {
    for (name, expected) in [("recursion", "[0] [0]\n"), ("callback", "[1] [2] [3]\n")] {
        let source = case(name);
        let out = native(&source);
        assert!(out.contains(expected));
        assert_eq!(out.matches("grant A ").count(), 3);
        assert_eq!(out.matches("grant B ").count(), 3);
    }
}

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
}

#[test]
fn synchronous_callbacks_choose_storage_when_called() {
    let source = case("closure");
    let out = native(&source);
    // Both definitions are evaluated under A. No selection is captured,
    // and the result can outlive the caller's handle to B.
    let named = source
        .replace(
            "def [i]() -> Result[list[i64], AllocError]:\n            make(i)",
            "make",
        )
        .replace("f()?", "f(i)?");
    assert_eq!(native(&named), out);
    assert!(out.contains("destroy A\ngrant B "));
    assert!(out.contains("[1]\nfree B "));
    assert!(!out.contains("grant A"));

    let explicit = source
        .replace("with use(&a)", "with use(&b)")
        .replace("def [i]", "def [i, a]")
        .replace(
            "            make(i)",
            "            with use(&a):\n                make(i)",
        )
        .replace("    drop(a)\n", "");
    let out = native(&explicit);
    assert!(out.contains("destroy B\n[1]\nfree A "));
    assert!(!out.contains("grant B"));
    let refuse = explicit
        .replace("trace(\"A\", 0)", "trace(\"A\", 1)")
        .replace("f()?", "f().is_err()");
    assert_eq!(
        native(&refuse),
        "create A\ncreate B\nrefuse A 1\ndestroy A\ndestroy B\nTrue\nbaseline\n"
    );
}

#[test]
fn nested_callbacks_forward_through_generic_helpers_and_option_methods() {
    let source = r#"def run[F: Callable[[i64], i64]](action: F) -> i64:
    callback = def [action](j: i64) -> i64:
        action(j)
    Some(1).map_or(0, callback)

def main() -> ():
    n = 5
    action = with use(trace("make", 1).unwrap()):
        def [n](i: i64) -> i64:
            xs = [n, i].unwrap()
            len(xs)
    with use(trace("run", 0).unwrap()):
        print(run(action)).unwrap()
    print("baseline").unwrap()"#;
    let out = native(source);
    assert!(out.starts_with("create make\ndestroy make\ncreate run\ngrant run "));
    assert!(out.ends_with("2\ndestroy run\nbaseline\n"));
}

#[test]
fn custom_context_hooks_inherit_the_outer_choice_even_on_error() {
    let source = r#"class Widget:
    n: i64
    def __enter__(self: &mut Widget) -> ():
        print("enter", [self.n].is_ok()).unwrap()
    def __exit__(self: &mut Widget) -> ():
        print("exit", [self.n].is_ok()).unwrap()

def run() -> Result[(), AllocError]:
    with Widget(1):
        with use(trace("inner", 1).unwrap()):
            xs = [1]?
            print(xs).unwrap()
    Ok(())

def main() -> ():
    with use(trace("outer", 0).unwrap()):
        print(run().is_err()).unwrap()
    print("baseline").unwrap()"#;
    let out = native(source);
    assert_eq!(out.matches("grant outer ").count(), 6);
    assert!(out.contains("enter True\ncreate inner\nrefuse inner 1\ndestroy inner\ngrant outer "));
    assert!(out.contains("exit True\nTrue\ndestroy outer\nbaseline\n"));
    let out = native(&source.replace("trace(\"outer\", 0)", "trace(\"outer\", 1)"));
    assert!(out.contains("refuse outer 1\nenter False"));
    assert!(out.contains("exit True\nTrue\ndestroy outer"));
}

#[test]
fn suspended_frames_and_yielded_values_have_separate_dependencies() {
    let source = case("generator");
    let out = native(&source);
    assert!(out.contains("destroy B\n[1]\nfree A "));
    assert!(!out.contains("grant B"));
}

#[test]
fn each_generator_resume_restores_the_consumer_after_calling_a_function_value() {
    let source = r#"def build(n: i64) -> list[i64]:
    [n].unwrap()

def produce() -> Generator[list[i64]]:
    f = build
    yield f(1)
    yield [2].unwrap()

def main() -> Result[(), IoError | AllocError]:
    a = trace("A", 0)?
    b = trace("B", 0)?
    mut it = with use(&a):
        produce()
    drop(a)
    with use(&b):
        f = build
        print(next(it).unwrap())?
        print(f(3))?
        print(next(it).unwrap())?
    drop(it)
    drop(b)
    print("baseline")?
    Ok(())"#;
    let out = native(source);
    let (first, rest) = out.split_once("[1]\n").unwrap();
    let (consumer, second) = rest.split_once("[3]\n").unwrap();
    assert_eq!(first.matches("grant A ").count(), 3);
    assert_eq!(consumer.matches("grant B ").count(), 3);
    assert_eq!(second.matches("grant A ").count(), 3);
    assert!(out.ends_with("destroy A\ndestroy B\nbaseline\n"));
    let exhausted = source.replace("    drop(it)", "        drop(next(it))\n    drop(it)");
    assert_eq!(native(&exhausted), out);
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
fn local_generator_cancellation_releases_the_frame_in_reverse_order() {
    let source = case("cancel_frame");
    let out = native(&source);
    assert!(out.ends_with("destroy inside\n"));
    assert_eq!(out.matches("free inside ").count(), 3);
    let exhausted = source.replace("    drop(it)", "    drop(next(it))\n    drop(it)");
    assert_eq!(native(&exhausted), out);
}

#[test]
fn collecting_a_suspended_producer_can_use_a_different_outer_policy() {
    let source = case("generator_list");
    let out = native(&source);
    assert!(out.contains("[[1], [2]]\n"));
    assert_eq!(out.matches("grant A ").count(), 6);
    assert_eq!(out.matches("grant B ").count(), 3);
    assert!(out.contains("destroy A\nfree B "));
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
        "a = alloc.budget(&alloc.system(), 2000000)?\nwith use(&a):\n    {}\ndrop(a)",
        values.replace('\n', "\n    ")
    );
    let source = format!("import std.alloc as alloc\n{}", program(&selected));
    assert_eq!(native(&source), native(&program(values)));
}

#[test]
fn ordinary_standard_library_bodies_inherit_two_independent_providers() {
    let out = native(&case("libraries"));
    let attempts: Vec<_> = out.split_terminator("baseline\n").collect();
    let complete = attempts.last().unwrap();
    let (built, published) = complete.split_once("ready\n").unwrap();
    assert!(!built.contains("destroy "));
    assert!(
        published.starts_with(
            "The roses and the\nlavender are in\nfull flower.\n--- before\n+++ after\n"
        )
    );
    assert!(published.contains("-irises are in\n+lavender are in\n"));
    // Both results must hold their own provider until the caller drops them.
    let (_, released) = published.split_once("free page ").unwrap();
    assert!(released.contains("destroy page\nfree history "));
    assert!(released.ends_with("destroy history\n"));

    let mut runs = attempts.iter();
    for (provider, count) in [("page", 47), ("history", 63)] {
        let grants = format!("grant {provider} ");
        assert_eq!(built.matches(&grants).count(), count);
        for at in 1..=count {
            let failed = runs.next().unwrap();
            assert_eq!(failed.matches(&grants).count(), at - 1);
            assert!(failed.contains(&format!("refuse {provider} {at}\n")));
            assert!(!failed.contains("ready\n"));
            assert!(
                failed
                    .lines()
                    .last()
                    .unwrap()
                    .contains("AllocError.OutOfMemory")
            );
            if provider == "page" {
                assert!(!failed.contains("grant history "));
            }
        }
        assert_eq!(runs.next(), Some(complete));
    }
    assert_eq!(runs.next(), None);
}

#[test]
fn selected_join_borrows_the_live_prefix_after_pop() {
    let source = r#"
import std.alloc as alloc

def main() -> Result[(), IoError | AllocError]:
    mut parts = ["spring garden", "夏", "removed row"]?
    removed = parts.pop().unwrap()
    arena = alloc.budget(&alloc.system(), 4096)?
    title = with use(&arena):
        " · ".join(&parts)?
    with use(&arena):
        print(title == " · ".join(&parts[:])?, len("/".join(&parts[2:])?))?
        print("/".join([]?)? == "")?
    drop(arena)
    parts.append("autumn")?
    print(title, removed, len(parts))?
    Ok(())
"#;
    assert_eq!(
        native(source),
        "True 0\nTrue\nspring garden · 夏 removed row 3\n"
    );
}

#[test]
fn selected_text_uses_the_ordinary_iterables_and_releases_each_temporary() {
    let source = case("native_text");
    let plain = source.replace(
        "    printer = trace(\"printer\", at)?\n    with use(&printer):\n        heading(",
        "    heading(",
    );
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("ordinary");
    plenty::compile_source_to_executable(&plain, &exe).unwrap();
    let expected = run(&plain, &exe);
    let mut titles = expected.split("baseline\n");

    let out = native(&source);
    let mut attempts = out.split("baseline\n");
    // The first four joins only allocate their result. Both the owned and
    // borrowed generators also need a growing buffer.
    for count in [1, 1, 1, 1, 6, 6, 4, 5, 3, 1, 4, 5, 6, 4] {
        for at in 1..=count {
            let failure = attempts.next().unwrap();
            assert_eq!(failure.matches("grant printer ").count(), at - 1);
            assert!(failure.contains(&format!("refuse printer {at}\n")));
            assert!(
                failure.ends_with("destroy printer\nAllocError.OutOfMemory\n"),
                "{failure}"
            );
        }
        let success = attempts.next().unwrap();
        assert_eq!(success.matches("grant printer ").count(), count);
        let title = titles.next().unwrap();
        assert!(
            success.contains(&format!("\n{title}free printer ")),
            "{success}"
        );
        assert!(success.ends_with("destroy printer\n"));
    }
    // Borrowed inputs remain available after all refusals and successes.
    assert_eq!(attempts.next().unwrap(), titles.next().unwrap());
    assert_eq!(titles.next(), None);
    assert_eq!(attempts.next(), None);
}

#[test]
fn selection_preserves_invalid_text_argument_diagnostics() {
    for (expression, reason) in [
        (r#""a".split("")"#, "split requires a nonempty separator"),
        (r#""-".join([1, 2]?)"#, "expected list[str], got list[i64]"),
        (r#""-".join(1)"#, "join requires an iterable of str"),
        (r#""-".repeat("3")"#, "expected i64, got str"),
        (r#""-".join()"#, "join requires one argument"),
    ] {
        let plain = program(&format!("value = {expression}?"));
        let error = plenty::check_source(&plain).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
        let selected = program(&format!(
            "pool = bump(4096)?\nwith use(&pool):\n    value = {expression}?"
        ));
        reject(&selected, &[reason]);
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
}

#[test]
fn json_short_writes_keep_only_the_suffix_and_publish_callback_effects() {
    let source = case("json_writer");
    let out = native(&source);
    assert!(out.contains("True\n3 4 1 recording a partial write 42\nfree labels "));
    assert!(out.contains("destroy labels\n0 4 4 3\nfree pending "));
    assert!(out.contains("destroy pending\n91 52 50 93\nfree bytes "));
    assert_eq!(out.matches("grant bytes ").count(), 2);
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
    let explicit =
        format!("import std.alloc as alloc\nimport std.fmt as fmt\n\ndef attempt({body}")
            .replace(
                "    workspace =",
                "    guard = alloc.budget(&alloc.system(), 1)?\n    workspace =",
            )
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

    let mut explicit = source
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
}

#[test]
fn scratch_reclaims_native_temporaries_and_promotes_only_the_chosen_fields() {
    let source = case("scratch_native");
    let out = native(&source);
    let mut runs = out.split_terminator("baseline\n");
    let succeeded = runs.next().unwrap();
    let (built, published) = succeeded.split_once("outside\n").unwrap();
    assert_eq!(built.matches("grant parent ").count(), 10);
    assert_eq!(built.matches("free parent ").count(), 1);
    assert!(published.starts_with("[11, 22] 3 True maple, oak and lime (11, 22)\n"));
    assert_eq!(published.matches("free parent ").count(), 9);
    let failure = "outside\nbaseline parent\nAllocError.OutOfMemory\ndestroy parent\n";
    for n in 1..=10 {
        refused_prefix(succeeded, runs.next().unwrap(), "parent", n, failure);
    }
    assert_eq!(runs.next().unwrap(), succeeded);
    let too_small = runs.next().unwrap();
    assert_eq!(too_small.matches("grant parent ").count(), 1);
    assert!(too_small.ends_with(failure));
    assert!(runs.next().is_none());

    let shared = source
        .replace("pair: (i64, i64)", "pair: (i64, Shared[i64])")
        .replace("count, *owner", "count, owner");
    reject(
        &shared,
        &["cannot promote", "Shared[i64]", "no independent copy"],
    );
}

#[test]
fn scratch_reclaims_a_combined_report_before_observing_each_library_error() {
    // Reuse the same inputs and helper as the selection and explicit B13 controls.
    let source = case("report");
    let (setup, _) = source.split_once("    for at in range(").unwrap();
    let isolated = format!(
        r#"{setup}    parent = trace("parent", 0)?
    for size in [128, 2048, 2560, 4096]?:
        result = with use(&parent):
            with scratch(size)?:
                promote(report(text, &counts, &tree, &bounds))?
        print("baseline parent")?
        print(size, str.repr(result)?)?
    drop(parent)
    print("baseline")?
    Ok(())
"#
    );
    let out = native(&isolated);
    assert_eq!(out.matches("baseline parent\n").count(), 4);
    assert_eq!(out.matches("grant parent ").count(), 4);
    for (size, outcome) in [
        (128, ".Err(std.url.UrlError.Allocation("),
        (2048, ".Err(AllocError.OutOfMemory)"),
        (
            2560,
            ".Err(std.json.JsonError(fault=std.json.JsonFault.Allocation(",
        ),
        (4096, ".Ok(True)"),
    ] {
        let marker = format!("baseline parent\n{size} ");
        let (_, result) = out.split_once(&marker).expect(&out);
        assert!(result.lines().next().unwrap().contains(outcome), "{out}");
    }
    let plain = isolated.replace(
        "promote(report(text, &counts, &tree, &bounds))?",
        "report(text, &counts, &tree, &bounds)?",
    );
    reject(&plain, &["scratch error propagated by `?`", "`str`"]);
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
fn shared_and_mutating_methods_inherit_selection() {
    let source = case("methods");
    let out = native(&source);
    assert_eq!(out.matches("grant A ").count(), 9);
    assert!(out.contains("[7, 3]\n") && out.contains("[4]\n"));
    assert!(out.contains("[7, 5]\n[[7, 2]]\nfree A "));
    assert!(out.ends_with("destroy A\nbaseline\n[7, 1]\n"));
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
}

#[test]
fn destructor_inherits_at_cleanup_unless_it_selects_its_own_provider() {
    let source = r#"import std.alloc as alloc
class Ticket:
    owner: alloc.Allocator

    def __del__(self) -> ():
        with use(&self.owner):
            print("cleanup", list[i64].with_capacity(32).is_err()).unwrap()

def main() -> ():
    item = with use(trace("make", 1).unwrap()):
        Ticket(trace("owner", 1).unwrap())
    with use(trace("drop", 1).unwrap()):
        drop(item)
        print("done").unwrap()
"#;
    let expected = "create make\ncreate owner\ndestroy make\ncreate drop\nrefuse owner 1\ncleanup True\ndestroy owner\ndone\ndestroy drop\n";
    assert_eq!(native(source), expected);
    let choice = "with use(&self.owner)";
    assert_eq!(
        native(&source.replace(choice, "with system()")),
        expected.replace("refuse owner 1\ncleanup True", "cleanup False")
    );
    let implicit = source.replace(&format!("        {choice}:\n    "), "");
    let inherited = expected.replace("refuse owner 1", "refuse drop 1");
    assert_eq!(native(&implicit), inherited);
    let callback = implicit.replace(
        "        print(\"cleanup\", list[i64].with_capacity(32).is_err()).unwrap()",
        "        f = def () -> bool:\n            list[i64].with_capacity(32).is_err()\n        print(\"cleanup\", f()).unwrap()",
    );
    assert_eq!(native(&callback), inherited);
}

#[test]
fn scratch_destructors_run_before_reset_and_see_the_remaining_capacity() {
    let source = r#"def allocates() -> bool:
    [7].is_ok()

class Item:
    n: i64
    def __del__(self) -> ():
        print("cleanup", allocates()).unwrap()

def main() -> Result[(), AllocError]:
    with use(trace("outer", 0)?):
        with scratch_space(32)?:
            for i in range(3):
                with scratch()?:
                    local = Item(i)
        print("done").unwrap()
    print("baseline").unwrap()
    Ok(())"#;
    for (size, result) in [("32", "False"), ("4096", "True")] {
        let program = source.replace("space(32)", &format!("space({size})"));
        let out = native(&program);
        assert_eq!(native_with_cleanup(&program, false), out);
        assert_eq!(out.matches("grant outer ").count(), 1);
        assert_eq!(out.matches(&format!("cleanup {result}\n")).count(), 3);
        assert!(out.contains(&format!("cleanup {result}\nfree outer ")));
        assert!(out.ends_with("done\ndestroy outer\nbaseline\n"));
    }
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
}

#[test]
fn enum_generator_methods_capture_the_creation_policy() {
    let source = case("method_generator");
    let out = native(&source);
    assert!(out.starts_with("create A\ncreate B\n4\ngrant A "));
    assert!(out.contains("destroy B\n[17]\nfree A "));
    assert!(!out.contains("grant B "));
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
    plenty::scoped_alloc_spike(&path, Some(&graph), exe, &Default::default(), true, true)
        .map_err(|e| e.to_string())
}

fn run_package(dir: &Path, source: &str) -> String {
    let exe = dir.join("test");
    compile_package(dir, source, Some(&exe)).unwrap();
    run(source, &exe)
}

fn run_package_case(name: &str) -> String {
    let dir = package_workspace();
    let source = case(&format!("packages/app/{name}"));
    run_package(dir.path(), &source)
}

#[test]
fn ordinary_bindings_win_over_the_allocator_prelude() {
    let dir = package_workspace();
    std::fs::write(
        dir.path().join("helper/lib.plenty"),
        r#"pub def use(n: i64) -> Result[list[i64], AllocError]:
    [n]

pub def current() -> Result[list[i64], AllocError]:
    use(7)
"#,
    )
    .unwrap();
    let app = r#"import helper
from helper import current

def promote(n: i64) -> i64:
    n

def main() -> Result[(), IoError | AllocError]:
    data = trace("local", 0)?
    values = with use(&data):
        x = current()?
        helper.use(promote(x[0]))?
    drop(data)
    print(values)?
    Ok(())
"#;
    let out = run_package(dir.path(), app);
    let direct = app
        .replace("x = current()?", "x = [7]?")
        .replace("helper.use(promote(x[0]))?", "[x[0]]?");
    assert_eq!(out, run_package(dir.path(), &direct));
    assert!(out.contains("grant local 1 "));
    assert!(out.contains("[7]\n"));
    assert!(out.ends_with("destroy local\n"));
}

#[test]
fn an_imported_constant_named_system_keeps_its_ordinary_meaning() {
    reject(
        r#"import std.actor as actors
import std.alloc as alloc
def main() -> ():
    with use(alloc.system()):
        drop(actors.heaps_live())
"#,
        &["retained allocator use cannot be combined"],
    );
}

#[test]
fn library_byte_views_use_the_selected_provider_for_text() {
    // The parser converts views directly, without calling a Bytes method.
    let output = native(
        r#"import std.markdown as md

def main() -> ():
    bounds = md.limits()
    arena = bump(65536).unwrap()
    print("__test_fail_allocations_after_0__").unwrap()
    html = with use(&arena):
        md.to_html("Four ordinary words here", &bounds)
    print("__test_restore_allocations__").unwrap()
    drop(arena)
    print(html.unwrap()).unwrap()"#,
    );
    assert_eq!(
        output,
        "__test_fail_allocations_after_0__\n__test_restore_allocations__\n<p>Four ordinary words here</p>\n\n"
    );
}

#[test]
fn only_accepted_jobs_retain_the_submission_policy() {
    let source = case("queued");
    let out = native(&source);
    let events: Vec<_> = out
        .lines()
        .filter(|s| !s.starts_with("grant ") && !s.starts_with("free "))
        .collect();
    let before = [
        "create left",
        "create right",
        "create retry",
        "destroy retry",
        "queued",
        "retry False",
    ];
    assert_eq!(
        events,
        [
            &before[..],
            &[
                "refuse left 1",
                "destroy left",
                "True [3, 3]",
                "destroy right"
            ],
            &before,
            &["destroy left", "destroy right", "True True", "baseline"],
        ]
        .concat()
    );
    assert!(out.contains("grant right 1 "));

    // Both closures exist before any job is offered to the queue.
    // A Full response returns a callable that the caller can run anywhere.
    let closures = source
        .replace(
            "        left =",
            r#"        n = 3
        first = def once [n]() -> Result[list[i64], AllocError]:
            build(n)
        second = def [n]() -> Result[list[i64], AllocError]:
            build(n)
        last = def once [n]() -> ():
            report(n)
        left ="#,
        )
        .replace("submit(build, 3)", "submit(first)")
        .replace("submit_nowait(build, 3)", "submit_nowait(second)")
        .replace("submit_nowait(report, 9)", "submit_nowait(last)");
    assert_eq!(native(&closures), out);
    for offered in [&source, &closures] {
        let retry = offered.replace(
            "                job()",
            "                with use(trace(\"again\", 1).unwrap()):\n                    job()",
        );
        let out = native(&retry);
        assert_eq!(
            out.matches("refuse again 1\nretry True\ndestroy again")
                .count(),
            2
        );
        assert!(!out.contains("refuse retry"));
    }
}

#[test]
fn a_named_job_can_also_be_a_synchronous_callback() {
    let source = r#"def build(n: i64) -> bool:
    [n].is_ok()

def main() -> ():
    f = build
    with use(trace("A", 1).unwrap()):
        print(f(1)).unwrap()
    with ThreadPoolExecutor(1, 1).unwrap() as pool:
        result = pool.submit(build, 3).unwrap()
        print(result.result().unwrap()).unwrap()
    print("baseline").unwrap()"#;
    let expected = "create A\nrefuse A 1\nFalse\ndestroy A\nTrue\nbaseline\n";
    assert_eq!(native(source), expected);
    // The same body can also be called directly.
    let direct = source
        .replace("    f = build\n", "")
        .replace("f(1)", "build(1)");
    assert_eq!(native(&direct), expected);
}

#[test]
fn queued_library_and_generic_calls_use_the_same_factories_as_direct_calls() {
    let source = r#"import std.bytes as binary

def rows[T](item: T) -> Result[list[T], AllocError]:
    [item]

def submit(pool: &ThreadPoolExecutor) -> Future[Result[list[i64], AllocError]]:
    pool.submit(rows, 7).unwrap()

def main() -> ():
    with ThreadPoolExecutor(1, 1).unwrap() as pool:
        first = with use(trace("capacity", 1).unwrap()):
            pool.submit(binary.with_capacity, 15).unwrap()
        print(first.result().unwrap().is_err()).unwrap()
        second = with use(trace("generic", 1).unwrap()):
            submit(&pool)
        print(second.result().unwrap().is_err()).unwrap()
        print(submit(&pool).result().unwrap().is_ok()).unwrap()"#;
    assert_eq!(
        native(source),
        concat!(
            "create capacity\nrefuse capacity 1\ndestroy capacity\nTrue\n",
            "create generic\nrefuse generic 1\ndestroy generic\nTrue\nTrue\n",
        )
    );
}

#[test]
fn scratch_cannot_lend_its_region_to_an_executor() {
    let source = r#"def build(n: i64) -> Result[list[i64], AllocError]:
    [n]

def main() -> Result[(), AllocError]:
    with ThreadPoolExecutor(1, 1).unwrap() as pool:
        value = with scratch(4096)?:
            future = pool.submit(build, 3).unwrap()
            len(future.result().unwrap()?)
        drop(value)
    Ok(())
"#;
    for batch in ["scratch(4096)?", "scratch_space(4096)?, scratch()?"] {
        reject(
            &source.replace("scratch(4096)?", batch),
            &["scratch cannot capture `pool`"],
        );
    }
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
}

#[test]
fn ordinary_generic_helpers_in_another_package_inherit_the_callers_choice() {
    let out = run_package_case("main");
    assert_eq!(out.matches("grant package ").count(), 10);
    assert!(out.contains("refuse budget 2\nfree budget "));
    assert!(out.ends_with("True\ndestroy budget\n[\"independent package number 5\"]\n"));
}

#[test]
fn two_library_results_keep_independent_policies_after_both_selections_end() {
    let dir = package_workspace();
    let root = dir.path();
    let source = case("packages/app/policies");
    let swapped = source
        .replace("names = with use(&catalog)", "names = with use(&reports)")
        .replace(
            "indexed = with use(&reports)",
            "indexed = with use(&catalog)",
        );

    // The dependency must also work in a normal program with no allocator API.
    let plain = r##"import helper

def main() -> Result[(), IoError | AllocError]:
    lines = ["# Monthly reading list", "- Introduction to plants", "- A garden in spring"]?
    names = helper.parse(&lines)?
    order = helper.index(&names)?
    report = helper.publish(&names, &order)?
    print(names[0], order)?
    print(report.title, report.rows)?
    Ok(())
"##;
    let path = root.join("app/main.plenty");
    let exe = root.join("ordinary");
    let graph = plenty::project::SourceGraph::read(&root.join("graph.toml")).unwrap();
    std::fs::write(&path, plain).unwrap();
    plenty::compile_package_to_executable(&path, &graph, &exe, &Default::default()).unwrap();
    let expected = run(plain, &exe);
    for (app, growth) in [(&source, "False True"), (&swapped, "True False")] {
        let out = run_package(root, app);
        assert_eq!(out, format!("growth {growth}\n{expected}"));
    }
}

fn swapped_and_system(source: &str) -> (String, String) {
    let swapped = source
        .replace("with use(&large)", "with use(&small)")
        .replacen("with use(&small)", "with use(&large)", 1);
    let system = source
        .replace("with use(&small)", "with system()")
        .replace("with use(&large)", "with system()");
    (swapped, system)
}

#[test]
fn live_workspaces_preserve_each_workers_selection_and_promoted_result() {
    let dir = package_workspace();
    let source = case("packages/app/batches");
    let (swapped, system) = swapped_and_system(&source);
    // Both workers can reserve once the workspace is gone. Only the larger
    // budget can also reserve while it is idle, then grow the promoted list.
    let small = "False True False";
    let large = "True True True";
    let names = r#"["Monthly reading list", "Introduction to plants", "A garden in spring"]"#;
    for (app, left, right) in [
        (&source, small, large),
        (&swapped, large, small),
        (&system, large, large),
    ] {
        assert_eq!(
            run_package(dir.path(), app),
            format!("first {left}\nsecond {right}\n{names} {names}\n")
        );
    }
}

#[test]
fn two_live_workers_can_run_the_same_code_with_different_custom_allocators() {
    let source = case("workers");
    let (swapped, system) = swapped_and_system(&source);
    let accepts = "True True True";
    let refuses = "False False False";
    let names = r#"["A walk in the garden", "A day by the river"]"#;
    let plain = source
        .replace("use(&small), ", "")
        .replace("use(&large), ", "");
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("ordinary");
    plenty::compile_source_to_executable(&plain, &exe).unwrap();
    let ordinary = run(&plain, &exe);
    // Each worker makes the same fresh request on both sides of the
    // rendezvous. The caller grows each returned list after both joins.
    let expected =
        |left: &str, right: &str| format!("first {left}\nsecond {right}\n{names} {names} True\n");
    assert_eq!(ordinary, expected(accepts, accepts));
    assert_eq!(native(&system), ordinary);
    assert_eq!(native(&source), expected(refuses, accepts));
    assert_eq!(native(&swapped), expected(accepts, refuses));
    // Both workers invoke callbacks before and after the rendezvous.
    // They must see separate selections even in the same function body.
    let indirect = source
        .replace("before = fits(", "lookup = fits\n    before = lookup(")
        .replace("after = fits(", "after = lookup(");
    let closure = indirect.replace(
        "    lookup = fits",
        r#"    word = "oak"
    lookup = def [word](n: i64) -> Result[bool, AllocError]:
        sample = word.repeat(n)?
        Ok(encoding.hex_text(sample.as_bytes()).is_ok())"#,
    );
    for program in [&indirect, &closure] {
        assert_eq!(native(program), expected(refuses, accepts));
        assert_eq!(
            native(&swapped_and_system(program).0),
            expected(accepts, refuses)
        );
    }
    // Distinct instances of the same provider type must stay independent too.
    let limits = source.replace(
        "small = supply(&root)?",
        "small = alloc.allocator(&root, Limit(root.share(), 4096))?",
    );
    assert_ne!(limits, source);
    assert_eq!(native(&limits), expected(refuses, accepts));
}

#[test]
fn generic_map_and_tree_reduction_use_the_submission_provider() {
    let program = r#"def keep[T](item: T) -> T:
    probe = [7].unwrap()
    item

def left(a: i64, b: i64) -> i64:
    pair = [a, b].unwrap()
    pair[0]

def main() -> ():
    with ThreadPoolExecutor(1, 2).unwrap() as pool:
        with use(trace("map", 0).unwrap()):
            print(pool.map(keep, range(3)).unwrap()).unwrap()
        with use(trace("reduce", 0).unwrap()):
            print(pool.reduce_tree(left, range(3)).unwrap()).unwrap()
    print("baseline").unwrap()"#;
    let out = native(program);
    assert_eq!(out.matches("grant map ").count(), 9);
    assert_eq!(out.matches("grant reduce ").count(), 6);
    assert!(out.contains("[0, 1, 2]\ndestroy map\ncreate reduce\n"));
    assert!(out.ends_with("Option[i64].Some(0)\ndestroy reduce\nbaseline\n"));
}

#[test]
fn joining_a_named_worker_inside_selection_does_not_make_it_a_scratch_operation() {
    let source = r#"def collect(n: i64) -> Result[list[i64], AllocError]:
    [n]

def main() -> Result[(), IoError | AllocError | SpawnError[()]]:
    size = with scratch(4096)?:
        with spawn(collect, 3).drop_job()? as x:
            len(x.join()?)
    print(size)?
    Ok(())
"#;
    let selected = source.replace(
        "size = with scratch(4096)?:",
        "arena = bump(4096)?\n    size = with use(&arena):",
    );
    assert_eq!(native(&selected), "1\n");
    reject(
        source,
        &["scratch cannot isolate shared state or escaping work"],
    );
    let reused = source.replace("scratch(4096)?", "scratch_space(4096)?, scratch()?");
    reject(
        &reused,
        &["scratch cannot isolate shared state or escaping work"],
    );
}

#[test]
fn omitted_defaults_inherit_the_policy_and_fail_at_the_call_boundary() {
    let source = case("defaults");
    let out = native(&source);
    // Taking the function's address must leave its direct calls and
    // the separate wrapper that evaluates defaults well formed.
    let callback = source.replace("    root =", "    f = make\n    drop(f)\n    root =");
    assert_eq!(native(&callback), out);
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
}

#[test]
fn package_constructor_and_generic_method_pass_on_the_callers_choice() {
    let out = run_package_case("method");
    assert_eq!(out.matches("grant package ").count(), 3);
    assert!(out.contains("[9]\nfree package "));
    assert!(out.contains("destroy package\nbaseline\ncreate refused\ngrant refused "));
    assert!(out.contains("refuse refused 2\nfree refused "));
    assert!(out.ends_with("True\ndestroy refused\nbaseline\n[\"outside\"]\n"));
}

#[test]
fn package_defaults_use_defining_names_and_accept_supplied_destinations() {
    let out = run_package_case("defaults");
    assert_eq!(out.matches("grant package ").count(), 6);
    assert!(out.contains("[17]\ngrant package 4 "));
    assert!(out.contains("[5]\nfree package "));
    assert!(out.ends_with("create skipped\ndestroy skipped\n[8, 9]\nbaseline\n"));
}

#[test]
fn codec_text_routes_both_stages_and_propagates_each_refusal() {
    let source = r#"import std.encoding as enc

def attempt(at: i64) -> Result[(), IoError | AllocError]:
    out = trace("codec", at)?
    result = with use(&out):
        enc.hex_text(b"maples")
    drop(out)
    match result:
        case Ok(label):
            print(label)?
        case Err(reason):
            print(reason)?
    Ok(())

def main() -> Result[(), IoError | AllocError]:
    for at in range(1, 5):
        attempt(at)?
        print("baseline")?
    Ok(())
"#;
    for (codec, expected) in [
        ("enc.hex_text", "6d61706c6573"),
        ("enc.base32_text", "NVQXA3DFOM======"),
        ("enc.base32hex_text", "DLGN0R35EC======"),
        ("enc.base64_text", "bWFwbGVz"),
        ("enc.base64url_text", "bWFwbGVz"),
        ("custom.text", "6D61706C6573"),
    ] {
        let mut program = source.replace("enc.hex_text", codec);
        if codec == "custom.text" {
            program = program.replace(
                "    out = trace",
                r#"    custom = enc.custom("0123456789ABCDEF").unwrap()
    out = trace"#,
            );
        }
        let out = native(&program);
        assert_eq!(out.matches("refuse codec ").count(), 3, "{out}");
        assert_eq!(out.matches("AllocError.OutOfMemory").count(), 3, "{out}");
        assert!(out.contains(&format!("{expected}\nfree codec ")), "{out}");
    }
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
}

#[test]
fn selected_native_reads_preserve_named_arguments_and_methods_on_other_receivers() {
    let source = r#"
import std.db.sqlite as sql

class Label:
    prefix: str

    def text(self, column: i64) -> Result[str, AllocError]:
        self.prefix + " on the shelf"

def first[R](row: &R) -> str:
    row.text(column=0).unwrap()

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    mut db = sql.memory(65536)?
    mut row = db.prepare("SELECT 'A large maple tree'")?
    drop(row.step()?)
    data = trace("data", 0)?
    tag = trace("tag", 0)?
    a = with use(&data):
        first(&row)
    b = with use(&tag):
        first(&Label("A book"))
    drop(data)
    drop(tag)
    print(a, b)?
    Ok(())
"#;
    let out = native(source);
    assert_eq!(out.matches("grant data ").count(), 1);
    assert_eq!(out.matches("grant tag ").count(), 1);
    assert!(out.contains("A large maple tree A book on the shelf\n"));
}

#[test]
fn sqlite_handles_outlive_selection_and_finalize_before_returning_the_grant() {
    let source = case("sqlite_handles");
    let out = native(&source);
    assert_eq!(native_with_cleanup(&source, false), out);
    assert_eq!(out.matches("grant connect ").count(), 2);
    assert_eq!(out.matches("grant failed ").count(), 2);
    assert_eq!(out.matches("\nTrue\n").count(), 2);
    assert!(out.contains("destroy failed\nfree begin "));
    assert!(out.contains("destroy begin\ncreate prepare\n"));
    assert!(out.contains("0 True\nfree prepare "));
    assert!(out.contains("destroy prepare\nfree connect "));
    assert!(out.contains("destroy connect\nA large maple tree\nfree text "));
    assert!(out.ends_with("destroy text\n0\n"));
}

#[test]
fn sqlite_callbacks_cannot_replace_the_callers_error_message() {
    // Both provider callbacks run nested queries that fail on different
    // tables. Refusing the error string itself preserves the code.
    let out = native(
        r#"
import std.db.sqlite as sql
import std.alloc as alloc

pub class Nested:
    root: alloc.Allocator
    pub def allocate(self: &mut Nested, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        mut db = sql.memory(4096).unwrap()
        drop(db.prepare("SELECT * FROM branches"))
        self.root.block(request)
    pub def release(self: &mut Nested, block: alloc.ByteBlock) -> ():
        drop(block)
        mut db = sql.memory(4096).unwrap()
        drop(db.prepare("SELECT * FROM leaves"))

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    root = alloc.system()
    pool = alloc.allocator(&root, Nested(root.share())).unwrap()
    mut db = sql.memory(4096)?
    result = with use(&pool):
        db.prepare("SELECT * FROM fruit")
    match result:
        case Err(sql.DbError.Sqlite(e)):
            print(e.code, e.message)?
        case _:
            print("unexpected")?
    for at in range(1, 3):
        refusal = with use(trace("outer", at)?):
            db.prepare("SELECT * FROM fruit")
        match refusal:
            case Err(sql.DbError.Sqlite(error)):
                print(error.code, len(error.message))?
            case Err(sql.DbError.Allocation(_)):
                print("refused")?
            case _:
                print("unexpected")?
    Ok(())
"#,
    );
    assert!(out.starts_with("1 no such table: fruit\ncreate outer\n"));
    assert!(out.contains("refuse outer 1\ndestroy outer\nrefused\n"));
    assert!(out.ends_with("refuse outer 2\ndestroy outer\n1 0\n"));
}

#[test]
fn a_worker_can_release_a_statement_or_the_connection_it_keeps_alive() {
    let (definition, _) = include_str!("fixtures/sqlite_row_worker.plenty")
        .split_once("@serial")
        .unwrap();
    let source = format!(
        r#"{definition}
def finish(stmt: sql.Statement) -> ():
    print(stmt.column_count()).unwrap()

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    root = alloc.system()
    guard = Shared(Mutex(0)).unwrap()
    pool = alloc.allocator(&root, Other(root.share(), guard.share())).unwrap()
    mut db = sql.memory(4096)?
    stmt = with use(&pool):
        db.prepare("SELECT 1")?
    drop(db)
    drop(pool)
    with spawn(finish, stmt).drop_job().unwrap() as task:
        with guard.lock():
            task.join()
    Ok(())
"#
    );
    let ordinary = source.replace("with use(&pool):\n        ", "");
    assert_eq!(native(&ordinary), "1\n");
    let connection = ordinary.replace("= sql.memory", "= with use(&pool):\n        sql.memory");
    for selected in [source, connection] {
        reject(&selected, &["worker can lock a `Mutex[i64]`"]);
        let unlocked = selected.replace("        with guard.lock():\n    ", "");
        assert_eq!(native(&unlocked), "1\n");
    }
}

#[test]
fn kv_get_in_can_refuse_statement_and_result_allocations_independently() {
    let out = native(
        r#"
import std.db.kv as kv

def lookup(missing: bool, want: i64, storage: i64) -> Result[(), IoError | AllocError | kv.KvError]:
    mut store = kv.memory()?
    store.put("plants", b"name", b"maple")?
    dest = trace("result", storage)?
    found = with use(trace("work", want)?):
        if missing:
            store.get_in("plants", b"missing", &dest)
        else:
            store.get_in("plants", b"name", &dest)
    drop(dest)
    match found:
        case Ok(Some(data)):
            print("found", data.matches(0, b"maple"))?
        case Ok(Nothing):
            print("miss")?
        case Err(_):
            print("refused")?
    Ok(())

def main() -> Result[(), IoError | AllocError | kv.KvError]:
    lookup(True, 0, 1)?
    lookup(False, 0, 0)?
    lookup(False, 1, 0)?
    lookup(False, 0, 1)?
    lookup(False, 0, 2)?
    Ok(())
"#,
    );
    assert_eq!(out.matches("refused\n").count(), 3);
    assert_eq!(out.matches("refuse result ").count(), 2);
    assert!(out.contains("refuse work 1\ndestroy work\ndestroy result\nrefused\n"));
    assert_eq!(out.matches("grant work ").count(), 4);
    assert_eq!(out.matches("grant result ").count(), 3);
    assert!(out.contains("destroy work\ndestroy result\nmiss\n"));
    assert!(out.contains("destroy work\nfound True\nfree result "));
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

    let explicit = source
        .replace("    label = row.", "    pool = current()\n    label = row.")
        .replace("row.column_name(0)", "row.column_name_in(0, &pool)")
        .replace("row.text(0)", "row.text_in(0, &pool)")
        .replace("raw = row.blob(1)", "raw = row.blob_in(1, &pool)")
        .replace("        row.blob(1)?", "        row.blob_in(1, &payload)?");
    assert_eq!(out, native(&explicit));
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
    // Demand initially groups methods by spelling. An unrelated allocating
    // append must not disable generated row placement or change stack checks.
    let other = r#"class Orchard:
    count: i64

    pub def append(self) -> Result[list[i64], AllocError]:
        [self.count]

@serial"#;
    assert_eq!(out, native(&source.replace("@serial", other)));
}

#[test]
fn callback_scalar_lists_do_not_change_sqlite_row_storage() {
    let probe = r#"def probe(i: i64) -> Result[list[i64], AllocError]:
    [i]

"#;
    for name in ["sqlite", "sqlite_rows", "mixed"] {
        let source = case(name);
        let (head, body) = source.split_once("def main()").unwrap();
        let (signature, body) = body.split_once('\n').unwrap();
        let added = format!(
            "{head}{probe}def main(){signature}\n    with system():\n        f = probe\n        drop(f(1)?)\n{body}"
        );
        assert_eq!(native(&added), native(&source), "{name}");
    }
}

#[test]
fn sqlite_retry_publishes_whole_rows_to_the_destination() {
    // The serialization stack proof only admits bounded provider adapters.
    // These callbacks print their scalar label on grant, its negation on
    // release, and zero on refusal.
    let source = case("sqlite");
    let out = native(&source);
    let lines: Vec<_> = out.lines().collect();
    // Preparing the first reader and closing its connection return to
    // different providers. The copied row outlives the statement.
    assert!(out.starts_with("4\n4\n-4\n5\n"));
    assert!(out.contains("-5\n2 long text 1 255\n"));
    assert!(out.ends_with("-4\n"));
    for (grant, release, count) in [
        ("1", "-1", 9),
        ("2", "-2", 11),
        ("3", "-3", 0),
        ("4", "-4", 2),
        ("5", "-5", 1),
    ] {
        assert_eq!(lines.iter().filter(|&&s| s == grant).count(), count);
        assert_eq!(lines.iter().filter(|&&s| s == release).count(), count);
    }
    assert!(out.contains("0\n-2\n-2\nTrue 0\n"));
    assert!(out.contains("2 long text 1 128\n"));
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
}

#[test]
fn kv_storage_can_charge_key_and_value_to_different_providers() {
    let source = case("kv_storage");
    let out = native(&source);
    assert_eq!(out.matches("refuse fail ").count(), 2);
    assert_eq!(out.matches("grant keys ").count(), 8);
    assert_eq!(out.matches("grant values ").count(), 12);
    assert_eq!(
        out.matches("free keys 193\nTrue\ndestroy fail\n").count(),
        2
    );
    assert_eq!(out.matches("97 65 2\n").count(), 2);
    assert_eq!(out.matches("True\ngrant values 3 ").count(), 2);
    assert_eq!(out.matches("True\ngrant values 4 ").count(), 2);
    assert_eq!(out.matches("66 3\n").count(), 2);
    assert_eq!(
        out.matches("destroy keys\ndestroy values\nbaseline\n")
            .count(),
        2
    );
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
    assert_eq!(out.matches("grant read ").count(), 3);
    assert!(out.contains("destroy B\ncreate read\ngrant read 1 "));
    assert!(out.contains("66\nfree read "));
    assert!(out.contains("destroy read\ncreate C\nrefuse C 1\nTrue\ngrant C 2 "));
    assert_eq!(out.matches("grant C ").count(), 1);
    assert!(out.ends_with("True True\ndestroy C\n"));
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
}

#[test]
fn selection_restores_the_default_and_owners_retain_their_policy() {
    let out = native(&case("selection"));
    let (inner, after) = out.split_once("outside [1, 2, 3]\n").unwrap();
    // Only the fresh result uses the selection. Growing the old value
    // inside it and making another one afterward use the system allocator.
    assert_eq!(inner.matches("grant chosen ").count(), 3);
    assert_eq!(after.matches("grant chosen ").count(), 1);
    assert!(after.ends_with("destroy chosen\nbaseline\n[1, 2, 3]\n"));
}

#[test]
fn a_small_retained_title_can_prevent_the_next_arena_from_fitting() {
    let out = native(&case("scratch_budget"));
    let (retained, promoted) = out.split_once("destroy parent\ncreate parent\n").unwrap();
    assert!(retained.contains("AllocError.OutOfMemory\nkept 1 one long shared label\n"));
    assert!(!retained.split_once("kept").unwrap().0.contains("free "));
    assert!(!promoted.contains("AllocError"));
    let (building, kept) = promoted
        .split_once("kept 8 one long shared label\n")
        .unwrap();
    // Each arena has returned its block before the next iteration.
    // At the end only the eight titles and the two budget blocks remain.
    assert_eq!(building.matches("free parent ").count(), 8);
    assert_eq!(kept.matches("free parent ").count(), 8 + 2);
}

#[test]
fn an_owned_selection_builds_under_its_parent_and_releases_on_each_exit() {
    let out = native(&case("owned_selection"));
    let runs = out.split_terminator("baseline\n").collect::<Vec<_>>();
    assert_eq!(runs.len(), 4);
    for (index, run) in runs.iter().enumerate() {
        let (body, restored) = run.split_once("baseline outer\n").unwrap();
        if index == 3 {
            assert_eq!(body, "create outer\nrefuse outer 1\n");
        } else {
            let (setup, used) = body.split_once("create inner\n").unwrap();
            assert_eq!(setup.matches("grant outer ").count(), 3);
            assert_eq!(used.matches("free outer ").count(), 3);
            assert_eq!(used.matches("destroy inner").count(), 1);
        }
        assert_eq!(restored.matches("grant outer ").count(), 3);
        assert!(restored.ends_with("destroy outer\n"));
    }
    assert!(runs[0].contains("destroy inner\nfinished\nbaseline outer\nsuccess 2"));
    assert!(runs[1].contains("destroy inner\nbaseline outer\nsuccess 2"));
    assert!(runs[2].contains("refuse inner 2\nfree inner "));
    assert_eq!(
        out.matches("baseline outer\nAllocError.OutOfMemory")
            .count(),
        2
    );
}

#[test]
fn temporary_selections_release_their_handles_and_mixed_owners_die_independently() {
    let out = native(&case("mixed_owners"));
    let (local, kept) = out.split_once("baseline\n").unwrap();
    let (kept, tables) = kept.split_once("baseline\n").unwrap();
    assert!(local.contains("from another allocator\nfree local "));
    assert!(local.ends_with("destroy local\n"));
    assert_eq!(kept.matches("grant text ").count(), 1);
    let (made, grown) = kept.split_once("kept ").unwrap();
    assert!(!made.contains("destroy"));
    assert!(
        grown.starts_with("[\"from another allocator\", \"from another allocator\"]\ngrant rows ")
    );
    assert!(grown.contains("grew\nfree text "));
    assert!(grown.contains("destroy text\ncleared\nfree rows "));
    assert!(grown.ends_with("destroy rows\n"));
    let (tables, moved) = tables.split_once("baseline\n").unwrap();
    let (_, released) = tables.split_once("counts 1 1\n").unwrap();
    assert!(released.starts_with("free values "));
    assert!(released.contains("destroy values\ndictionary cleared\nfree keys "));
    assert!(released.contains("destroy keys\nset cleared\nfree tables "));
    assert!(released.ends_with("destroy tables\n"));
    assert!(moved.contains("prepared\nrefuse outer 4\ncopied False\nappended 1\nfree inner "));
    assert!(moved.contains("destroy inner\ncleared\nfree outer "));
    assert!(moved.ends_with("destroy outer\nbaseline\n"));
}

#[test]
fn a_closed_region_returns_one_grant_on_success_failure_and_loop_exits() {
    let source = case("scratch_bulk");
    let out = native(&source);
    assert_eq!(out, native_with_cleanup(&source, false));
    assert_eq!(out.matches("grant parent ").count(), 5);
    assert_eq!(out.matches("free parent ").count(), 5);
    assert_eq!(balanced(&out).peak_blocks, 1);
    assert_eq!(out.matches("baseline parent\nvalid True").count(), 2);
    assert!(out.contains("baseline parent\nAllocError.OutOfMemory"));
    assert!(out.ends_with("baseline parent\ndestroy parent\nbaseline\n"));
}

#[test]
fn bulk_lists_fit_without_a_retained_owner_for_each_box() {
    // Exercise the generated call and the runtime together. Compare first
    // fits instead of fixing an ABI size for boxes or collection rows.
    let source = r#"
def wrap[T](value: T) -> Result[Box[T], AllocError]:
    Box(value)

def fits(size: i64) -> Result[i64, AllocError]:
    count = with scratch(size)?:
        rows = [wrap(i + 1)? for i in range(8)]?
        len(rows)
    Ok(count)

def main() -> Result[(), IoError]:
    for size in range(0, 2048, 16):
        if fits(size).is_ok():
            print(size)?
            break
    Ok(())
"#;
    let first_fit = |source: &str, bulk| {
        native_with_cleanup(source, bulk)
            .trim()
            .parse::<usize>()
            .unwrap()
    };
    let bulk = first_fit(source, true);
    let retained = first_fit(source, false);
    assert!(bulk > 0 && bulk < retained, "{bulk} vs {retained}");

    // The same element type can also come from a different provider.
    let mixed = source.replace("    Box(value)", "    with system():\n        Box(value)");
    assert_eq!(first_fit(&mixed, true), first_fit(&mixed, false));
}

#[test]
fn reused_buffers_and_columns_publish_only_the_initialized_prefix() {
    let source = r#"
import std.bytes as binary

class Row:
    present: bool
    code: u8
    value: i64

def batch(n: i64) -> Result[bool, AllocError]:
    mut buf = binary.with_capacity(128)?
    buf.extend(b"oak")?
    buf.resize(n, 77u8)?
    buf.resize(3, 0u8)?
    buf.reserve(140)?
    buf.resize(37, 5u8)?
    if buf.reserve(65536).is_ok() or buf[2] != 107 or buf[3] != 5 or buf[36] != 5:
        return Ok(False)
    mut rows = clist[Row].with_capacity(8)?
    for i in range(n):
        rows.append(Row(i == 0, buf[3], i)).unwrap()
    rows.clear()
    rows.append(Row(True, 19u8, n)).unwrap()
    rows.reserve(144)?
    copy = rows[::-1]?
    Ok(len(copy) == 1 and copy[0].present and copy[0].code == 19 and copy[0].value == n)

def main() -> Result[(), IoError | AllocError]:
    with scratch_space(8192)?:
        for i in range(3):
            success = with scratch()?:
                batch(4 if i == 1 else 120)?
            print(success)?
    Ok(())
"#;
    for bulk in [false, true] {
        assert_eq!(native_with_cleanup(source, bulk), "True\nTrue\nTrue\n");
    }
}

#[test]
fn reusable_boxes_distinguish_one_word_from_empty_and_relocated_fields() {
    // All four boxes share the cursor. A zero-length flat array has no slot,
    // a range must relocate its payload and the record holds two fields.
    let source = r#"
class Pair:
    a: i64
    b: i64

def batch(size: i64, n: i64) -> Result[bool, AllocError]:
    empty = array[i64, 0].filled(8)
    with scratch_space(size)?:
        for i in range(3):
            fits = with scratch()?:
                one = Box(i)?
                extra = Box(empty)?
                span = Box(range(n))?
                pair = Box(Pair(i, n))?
                *one == i and len(*extra) == 0 and len(*span) == n and (*pair).a == i and (*pair).b == n
            if not fits:
                return Ok(False)
    Ok(True)

def main() -> Result[(), IoError]:
    for size in range(512):
        match batch(size, 10):
            case Ok(ok):
                print(size, ok)?
                break
            case Err(_):
                pass
    Ok(())
"#;
    let first_fit = |source: &str, bulk| {
        native_with_cleanup(source, bulk)
            .trim()
            .strip_suffix(" True")
            .unwrap()
            .parse::<usize>()
            .unwrap()
    };
    let word = source
        .replace("Box(empty)", "Box(i)")
        .replace("len(*extra) == 0", "*extra == i");
    let empty = first_fit(source, true);
    let extra_word = first_fit(&word, true);
    assert!(empty < extra_word);
    assert!(extra_word < first_fit(source, false));
}

#[test]
fn nested_destructors_captured_text_and_other_providers_keep_their_cleanup() {
    let source = case("scratch_cleanup");
    let out = native(&source);
    assert_eq!(out, native_with_cleanup(&source, false));
    assert_eq!(out.matches("drop ").count(), 4);
    assert!(out.contains("drop 3 3\ndrop 1 1\ndrop 2 2\nfree parent "));
    let (partial, rest) = out
        .split_once("after 2\n")
        .unwrap()
        .1
        .split_once("partial True\n")
        .unwrap();
    assert!(partial.contains("drop 1 1\nfree parent "));
    assert!(rest.contains("out 2 outside a scratch block\ngrant parent 5 "));
    assert!(out.contains("pairs 1\nfree parent "));
    assert_eq!(balanced(&out).peak_blocks, 2);
}

#[test]
fn idle_workspace_does_not_override_the_selected_allocator() {
    // Direct constructors consult the active scope during type checking.
    // The helper receives its selection from the earlier call rewrite.
    let source = r#"import std.alloc as alloc

def test_count(n: i64) -> bool:
    list[i64].with_capacity(n).is_ok()

def work(zero: &alloc.Allocator) -> Result[(), IoError | AllocError]:
    with scratch_space(4096)?:
        print("before", list[i64].with_capacity(512).is_ok(), test_count(512))?
        taken = with scratch()?:
            len([1, 2, 3]?)
        print("between", taken, list[i64].with_capacity(512).is_ok(), test_count(512))?
        with use(zero):
            print("inner", list[i64]().is_ok(), test_count(0))?
            with system():
                print("root", list[i64].with_capacity(512).is_ok(), test_count(512))?
        with scratch()?:
            n = len([7, 8]?)
        print("restored", list[i64].with_capacity(512).is_ok(), test_count(512))?
    Ok(())

def main() -> Result[(), IoError | AllocError]:
    root = alloc.system()
    zero = alloc.budget(&root, 0)?
    active = alloc.budget(&root, 32768)?
    work(&zero)?
    with use(&active):
        work(&zero)?
    Ok(())
"#;
    let expected = "before True True\nbetween 3 True True\ninner False False\nroot True True\nrestored True True\n".repeat(2);
    assert_eq!(native(source), expected);
    assert_eq!(native_with_cleanup(source, false), expected);
}

#[test]
fn scratch_space_returns_one_grant_after_all_batches_and_on_early_exits() {
    let source = case("scratch_reuse");
    let out = native(&source);
    assert_eq!(out, native_with_cleanup(&source, false));
    assert_eq!(balanced(&out).peak_blocks, 1);
    assert_eq!(out.matches("grant workspace ").count(), 1);
    assert!(out.contains("cleanup 2\ncleanup 2\nsaved [10, 20, 30]\nfinished\nfree workspace "));
    assert!(out.contains("outside\ndestroy workspace"));
    assert_eq!(out.matches("cleanup 3\nfree exits ").count(), 2);
    assert!(out.contains("early 2\ngrant exits 2 "));
    assert!(out.contains("failed True\nrefuse exits 3\nrefused True"));
}

#[test]
fn scratch_space_separates_batch_lifetimes_from_surrounding_code() {
    let source = program(
        "saved = with scratch_space(4096)?:\n    mut xs = [1]?\n    with scratch()?:\n        rows = [2]?\n    xs.append(3)?\n    xs\nprint(saved)?",
    );
    assert_eq!(native(&source), "[1, 3]\n");
    assert_eq!(native_with_cleanup(&source, false), "[1, 3]\n");
    reject(
        &source.replace("rows = [2]?", "xs.append(2)?"),
        &["scratch cannot modify"],
    );
    reject(
        &source.replace("rows = [2]?", "with scratch()?:\n                pass"),
        &["idle enclosing scratch_space"],
    );
    reject(
        &program("with scratch()?:\n    pass"),
        &["idle enclosing scratch_space"],
    );
}

#[test]
fn selected_comprehensions_reserve_the_exact_length_only_when_known() {
    let source = r#"
def collect(n: i64) -> Result[i64, AllocError]:
    rows = [i for i in range(n)]?
    Ok(len(rows))

def main() -> Result[(), IoError | AllocError]:
    provider = trace("rows", 0)?
    with use(&provider):
        size = collect(512)?
        print(size)?
    drop(provider)
    filtered = with scratch(4096)?:
        rows = [i for i in range(10000) if i < 2]?
        len(rows)
    print(filtered)?
    Ok(())
"#;
    for (display, constructor, insert) in [
        ("[i for i in range(n)]", "list[i64]", "rows.append(i)?"),
        ("{i for i in range(n)}", "set[i64]", "drop(rows.insert(i)?)"),
        (
            "{i: i for i in range(n)}",
            "dict[i64, i64]",
            "rows.insert(i, i)?",
        ),
    ] {
        let automatic = source.replace("[i for i in range(n)]", display);
        let reserved = automatic.replace(
            &format!("rows = {display}?"),
            &format!("mut rows = {constructor}.with_capacity(n)?\n    for i in range(n):\n        {insert}"),
        );
        let out = native(&automatic);
        assert!(out.contains("512\n") && out.ends_with("destroy rows\n2\n"));
        assert!(out.contains("grant rows "));
        assert_eq!(out, native(&reserved));
    }
}

#[test]
fn nested_ranges_reserve_only_the_exact_number_of_list_entries() {
    let source = r#"
def collect() -> Result[i64, AllocError]:
    rows = [i+j for i in range(12, 0, -3) for j in range(1, 25, 2)]?
    Ok(len(rows))

def main() -> Result[(), IoError | AllocError]:
    provider = trace("rows", 0)?
    with use(&provider):
        match collect():
            case Ok(size):
                print(size)?
            case Err(cause):
                print(cause)?
    drop(provider)
    size = with scratch(4096)?:
        rows = [j for i in range(2) for j in range(10000) if j < 3]?
        len(rows)
    print(size)?
    Ok(())
"#;
    let reserved = source.replace(
        "rows = [i+j for i in range(12, 0, -3) for j in range(1, 25, 2)]?",
        "mut rows = list[i64].with_capacity(48)?\n    for i in range(12, 0, -3):\n        for j in range(1, 25, 2):\n            rows.append(i+j)?",
    );
    let run =
        |program: &str, fail| native(&program.replace("\"rows\", 0", &format!("\"rows\", {fail}")));
    let out = run(source, 0);
    assert!(out.ends_with("48\ndestroy rows\n6\n"));
    assert_eq!(out, run(&reserved, 0));
    for fail in 1..=out.matches("grant rows ").count() {
        let refused = run(source, fail);
        assert!(refused.contains("AllocError.OutOfMemory"));
        assert_eq!(refused, run(&reserved, fail));
    }
}

#[test]
fn comprehension_errors_drop_partial_rows_before_the_scratch_block() {
    let source = case("scratch_comprehension");
    let out = native(&source);
    assert!(out.contains("drop 0\ndrop 1\ndrop 2\nfree parent "));
    assert!(out.contains("drop 0\ndrop 2\nfree parent "));
    assert!(out.contains("item True\n") && out.contains("filter True\n"));
    assert!(out.ends_with("done 8\ndestroy parent\nbaseline\n"));
    assert_eq!(out.matches("drop ").count(), 13);
    assert_eq!(out, native_with_cleanup(&source, false));
}

#[test]
fn borrowed_batch_keeps_return_checks_under_a_selected_parent() {
    let source = r#"
import std.alloc as alloc

def collect() -> Result[list[i64], AllocError]:
    parent = alloc.budget(&alloc.system(), 8192)?
    with use(&parent):
        with scratch_space(4096)?:
            with scratch()?:
                rows = [1, 2, 3]?
                return Ok(rows)

def main() -> Result[(), IoError | AllocError]:
    print(collect()?)?
    Ok(())
"#;
    reject(source, &["scratch return"]);
    let valid = source.replace("return Ok(rows)", "return promote(Ok(rows))?");
    assert_eq!(native(&valid), "[1, 2, 3]\n");
    assert_eq!(native_with_cleanup(&valid, false), "[1, 2, 3]\n");
}

#[test]
fn scratch_cleans_locals_before_the_region_on_every_control_flow_exit() {
    let out = native(&case("scratch_exits"));
    assert_eq!(out.matches("local 3\nfree parent ").count(), 3);
    assert_eq!(out.matches("local 2\nfree parent ").count(), 2);
    assert_eq!(out.matches("baseline parent\n").count(), 6);
    assert!(out.contains("baseline parent\nAllocError.CapacityOverflow\n"));
    assert!(out.contains("baseline parent\ngrant parent 6 "));
    assert_eq!(out.matches("grant parent ").count(), 8);
    assert!(out.ends_with("destroy parent\nbaseline\n"));
}

#[test]
fn promotion_rebuilds_every_string_and_unwinds_every_refused_prefix() {
    let out = native(&case("scratch_promote"));
    let mut runs = out.split_terminator("baseline\n");
    let complete = runs.next().unwrap();
    assert_eq!(complete.matches("one long shared label").count(), 7);
    assert_eq!(complete.matches("grant parent ").count(), 22);
    let (before, after) = complete.split_once("outside\n").unwrap();
    assert_eq!(before.matches("free parent ").count(), 1);
    assert_eq!(after.matches("free parent ").count(), 21);
    for at in 1..=22 {
        let run = runs.next().unwrap();
        let (before, after) = run.split_once("outside\n").unwrap();
        assert_eq!(before.matches("grant parent ").count(), at - 1);
        assert!(before.contains(&format!("refuse parent {at}\n")));
        assert_eq!(before.matches("free parent ").count(), at - 1);
        assert_eq!(
            after,
            "baseline parent\nAllocError.OutOfMemory\ndestroy parent\n"
        );
    }
    assert!(runs.next().is_none());
}

#[test]
fn nested_promotions_match_fresh_controls_and_release_every_refused_prefix() {
    let out = native(&case("scratch_shapes"));
    let mut variants = 0;
    for group in out.split("expected ").skip(1) {
        let (expected, runs) = group.split_once('\n').unwrap();
        let mut attempts = runs.split_terminator("baseline\n").collect::<Vec<_>>();
        let success = attempts.pop().unwrap();
        assert!(
            success.contains(&format!("outside\nactual {expected}\n")),
            "{success}"
        );
        let requests = success.matches("grant parent ").count();
        assert!(requests > 1, "missing parent output for {expected}");
        assert_eq!(attempts.len(), requests, "{expected}");
        for (index, attempt) in attempts.iter().enumerate() {
            refused_prefix(
                success,
                attempt,
                "parent",
                index + 1,
                "outside\nAllocError.OutOfMemory\ndestroy parent\n",
            );
        }
        variants += 1;
    }
    assert_eq!(variants, 20);
}

#[test]
fn explicit_early_promotion_keeps_the_active_payload_and_can_itself_fail() {
    let out = native(&case("scratch_errors"));
    assert_eq!(out.matches("outside\n").count(), 9);
    assert_eq!(out.matches("refuse parent ").count(), 7);
    assert_eq!(out.matches(".Err(AllocError.OutOfMemory)").count(), 7);
    assert_eq!(
        out.matches(".Ok([\"one long scratch message\"])").count(),
        1
    );
    assert_eq!(out.matches(".Err(\"one long scratch message\")").count(), 1);
}

#[test]
fn an_empty_promoted_list_retries_first_growth_through_the_entry_parent() {
    let out = native(&case("scratch_growth"));
    let (setup, use_list) = out.split_once("outside\n").unwrap();
    assert_eq!(setup.matches("grant parent ").count(), 3);
    assert_eq!(setup.matches("free parent ").count(), 1);
    assert!(use_list.starts_with("create later\nrefuse parent 4\nTrue 0\ngrant parent 5 "));
    assert!(use_list.contains("refuse later 1\nTrue\ndestroy later\n[\"second\"]\n"));
    assert!(use_list.ends_with("destroy parent\nbaseline\n"));
}

#[test]
fn nested_promotions_stop_at_the_nearest_parent_even_under_an_override() {
    let out = native(&case("scratch_nested"));
    assert!(out.contains("Totals(n=4, last=Option[i64].Some(42))\nbaseline parent"));
    // The small parent can hold the inner arena but cannot also hold
    // the copy. Neither the append nor the outer promotion can run.
    let (small, full) = out.split_once("destroy parent\n").unwrap();
    assert!(small.contains("copy inner\nfree parent "));
    assert!(!small.contains("grow outer"));
    assert!(
        small.ends_with(
            "baseline parent\nResult[list[str], AllocError].Err(AllocError.OutOfMemory)\n"
        )
    );
    assert!(full.contains("copy inner\ngrow outer\n"));
    assert!(out.contains("outside\n[\"a long inner string\", \"a long outer string\"]"));
    assert!(out.contains("outside\n[\"a long unselected string\"]"));
    assert_eq!(out.matches("grant parent ").count(), 1 + 1 + 6 + 5);
}

#[test]
fn json_can_be_reduced_inside_scratch_or_promoted_as_a_complete_result() {
    let out = native(&case("scratch_json"));
    assert!(out.contains("2\nbaseline parent\n"));
    assert!(out.contains("outside\n[123,\"a long text stored in scratch\"]"));
    assert!(out.contains("outside\nstd.json.JsonError(fault=std.json.JsonFault.UnexpectedByte"));
    assert_eq!(out.matches("outside\nAllocError.OutOfMemory").count(), 2);
    assert_eq!(out.matches("refuse parent ").count(), 2);
}

#[test]
fn a_package_edit_that_shares_a_nested_string_cannot_skip_promotion() {
    let dir = package_workspace();
    let app = case("packages/app/pipeline");
    let out = run_package(dir.path(), &app);
    let title = "Monthly reading list";
    assert!(out.contains(&format!(
        "outside\n{title} [\"01: Introduction to plants\", \"03: A garden in spring\"]"
    )));
    assert_eq!(out.matches("refuse out ").count(), 8);
    assert_eq!(out.matches("outside\nAllocError.OutOfMemory").count(), 9);
    let helper = dir.path().join("helper/lib.plenty");
    let original = std::fs::read_to_string(&helper).unwrap();
    let edited = original
        .replace("names[0][:]?", "names[0]")
        .replace("f\"{i:02d}: {names[i]}\"?", "names[i]");
    std::fs::write(helper, edited).unwrap();
    let after = run_package(dir.path(), &app);
    assert!(after.contains(&format!(
        "outside\n{title} [\"Introduction to plants\", \"A garden in spring\"]"
    )));
    assert_eq!(after.matches("refuse out ").count(), 8);
    let shallow = app.replace("promote(draft)?", "copy(draft)?");
    let error = compile_package(dir.path(), &shallow, None).unwrap_err();
    assert!(
        error.contains("scratch result") && error.contains("promote(value)?"),
        "{error}"
    );
}

#[test]
fn a_package_error_can_share_the_parsed_title_until_the_result_is_promoted() {
    let dir = package_workspace();
    let app = case("packages/app/diagnostic");
    let out = run_package(dir.path(), &app);
    let mut runs = out.split_terminator("baseline\n");
    for (requests, payload) in [
        (
            8,
            r#"Monthly reading list ["01: Introduction to plants", "02: A garden in spring"]"#,
        ),
        (2, r#""No books this month""#),
    ] {
        let complete = runs.next().unwrap();
        let (before, after) = complete.split_once("outside\n").unwrap();
        assert_eq!(before.matches("grant out ").count(), requests);
        assert_eq!(before.matches("free out ").count(), 1);
        assert_eq!(after.lines().next(), Some(payload));
        assert_eq!(after.matches("free out ").count(), requests - 1);
        for n in 1..=requests {
            refused_prefix(
                complete,
                runs.next().unwrap(),
                "out",
                n,
                "outside\nAllocError.OutOfMemory\ndestroy out\n",
            );
        }
    }
    assert!(runs.next().is_none());
    // Both versions promote the report. An inner `?` would return the
    // library's string before promotion got a chance to copy it.
    let early = app.replace(
        "promote(helper.read_report(lines))?",
        "draft = helper.read_report(lines)?\n        promote(Ok(draft))?",
    );
    let error = compile_package(dir.path(), &early, None).unwrap_err();
    for reason in [
        "scratch error propagated by `?`",
        "`str`",
        "complete result",
    ] {
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn streamed_reader_uses_the_caller_policy_for_each_attempt() {
    let out = native(&case("json_reader"));
    assert_eq!(out.matches("refuse output ").count(), 25);
    assert_eq!(out.matches("baseline\n").count(), 27);
    assert!(out.contains("request for window 2 of 4096 bytes"));
    assert!(out.contains("std.json.Event.Text(\"the first long text token\")"));
    assert!(out.contains("std.io.StreamError.Io(IoError.Closed)"));
}

#[test]
fn scratch_captures_are_read_only_including_indirect_access() {
    let source = |body: &str| {
        format!(
            r#"class Shelf:
    names: list[str]

    def reset(self: &mut Shelf) -> ():
        self.names.clear()

def add(names: &mut list[str]) -> Result[(), AllocError]:
    names.append("helper")

def main() -> Result[(), AllocError]:
    mut outer = ["first"]?
    mut shelf = Shelf(["another"]?)
    mut counter = 0
    with scratch(4096)?:
        {body}
    Ok(())
"#
        )
    };
    let read = source("items = [len(outer), len(shelf.names), counter]?");
    check(&read).unwrap();
    check(&source(
        "mut local = Shelf([\"name\"]?)\n        local.reset()",
    ))
    .unwrap();
    for (body, name) in [
        ("counter = 1", "counter"),
        ("outer[0] = (\"a long \" + \"label\")?", "outer"),
        ("outer.append(\"x\")?", "outer"),
        ("add(&mut outer)?", "outer"),
        ("shelf.names.append(\"x\")?", "shelf"),
        ("shelf.names[0] = \"label\"", "shelf"),
        ("shelf.reset()", "shelf"),
        ("shelf.names = [\"new\"]?", "shelf"),
        ("rows = shelf.names", "shelf"),
        ("drop(outer)", "outer"),
    ] {
        reject(
            &source(body),
            &["scratch cannot modify or move outer binding", name],
        );
    }
    let alias = source("alias.append(\"x\")?").replace(
        "    with scratch",
        "    alias = &mut outer\n    with scratch",
    );
    reject(
        &alias,
        &["scratch cannot capture `alias`", "&mut list[str]"],
    );
    let reader = case("json_reader").replace(
        "event = with use(&output):\n        first(&mut source, &mut reader)",
        "event = with scratch(65536)?:\n        promote(first(&mut source, &mut reader))?",
    );
    reject(&reader, &["scratch cannot modify or move outer binding"]);
}

#[test]
fn callback_allocations_share_each_scratch_batch_and_restore_the_parent() {
    let source = r#"def build(n: i64) -> Result[list[i64], AllocError]:
    [n]

def main() -> Result[(), IoError | AllocError]:
    a = trace("A", 0)?
    with use(&a):
        with scratch_space(4096)?:
            for i in range(3):
                ok = with scratch()?:
                    f = build
                    f(i).is_ok()
                print(ok)?
        print(build(4).is_ok())?
    drop(a)
    print("baseline")?
    Ok(())"#;
    let closure = source.replace(
        "f = build",
        "f = def (n: i64) -> Result[list[i64], AllocError]:\n                        [n]",
    );
    for (capacity, result) in [("4096", "True"), ("32", "False")] {
        let out = native(&source.replace("4096", capacity));
        assert_eq!(native(&closure.replace("4096", capacity)), out);
        assert!(out.contains(&format!("\n{result}\n{result}\n{result}\nfree A ")));
        assert_eq!(out.matches("grant A ").count(), 4);
        assert!(out.ends_with("True\ndestroy A\nbaseline\n"));
    }
}

#[test]
fn callback_results_need_promotion_and_survive_the_next_batch() {
    let source = r#"def build(n: i64) -> Result[list[i64], AllocError]:
    [n]

def main() -> Result[(), IoError | AllocError]:
    a = trace("A", 0)?
    rows = with use(&a):
        with scratch_space(4096)?:
            first = with scratch()?:
                f = build
                promote(f(7)?)?
            with scratch()?:
                drop(build(9)?)
            first
    drop(a)
    print(rows)?
    drop(rows)
    print("baseline")?
    Ok(())"#;
    let out = native(source);
    assert_eq!(native_with_cleanup(source, false), out);
    assert_eq!(
        out,
        native(&source.replace("f = build\n                promote(f", "promote(build"))
    );
    assert!(out.contains("\n[7]\n"));
    assert!(out.ends_with("destroy A\nbaseline\n"));
    reject(
        &source.replace("promote(f(7)?)?", "f(7)?"),
        &["scratch result", "list[i64]"],
    );
    reject(
        &source.replace(
            "promote(f(7)?)?",
            "with system():\n                    promote(f(7)?)?",
        ),
        &["only at a scratch exit"],
    );
}

#[test]
fn scratch_rejects_outward_effects_even_in_a_callback_or_helper() {
    let source = r#"from std.atomic import Atomic, Ordering

def work() -> i64:
    n = Atomic[i64](7)
    n.load(Ordering.Relaxed)

def call(f: Callable[[], i64]) -> i64:
    f()

def main() -> Result[(), AllocError]:
    count = with scratch(4096)?:
        call(work)
    Ok(())
"#;
    reject(source, &["scratch cannot isolate shared state", "`work`"]);
    reject(
        &source.replace("call(work)", "work()"),
        &["scratch cannot isolate shared state", "`work`"],
    );
    let outside = source
        .replace("    count =", "    f = work\n    count =")
        .replace("call(work)", "f()");
    reject(&outside, &["scratch cannot capture `f`", "Callable"]);
    check(&source.replace(
        "    n = Atomic[i64](7)\n    n.load(Ordering.Relaxed)",
        "    7",
    ))
    .unwrap();
}

#[test]
fn scratch_checks_anonymous_functions_destructors_and_generators() {
    let source = r#"from std.atomic import Atomic, Ordering

class Example:
    n: i64

    def __del__(self) -> ():
        value = Atomic[i64](self.n)
        drop(value.load(Ordering.Relaxed))

def numbers() -> Generator[i64]:
    yield 1

def main() -> Result[(), AllocError]:
    with scratch(4096)?:
        local = Example(7)
    Ok(())
"#;
    reject(
        source,
        &["scratch cannot isolate shared state", "`Example.__del__`"],
    );
    let closure = source.replace(
        "local = Example(7)",
        r#"read = def () -> i64:
            value = Atomic[i64](7)
            value.load(Ordering.Relaxed)
        drop(read())"#,
    );
    reject(
        &closure,
        &[
            "scratch cannot isolate shared state",
            "an anonymous function",
        ],
    );
    let generator = source.replace("local = Example(7)", "local = numbers()");
    reject(&generator, &["a suspended computation", "`numbers`"]);
    check(&source.replace("local = Example(7)", "x = 7")).unwrap();
}

#[test]
fn scratch_uses_the_type_even_when_the_value_comes_from_elsewhere() {
    for value in ["\"literal\"", "copy(input)?", "input[:]?"] {
        let source = program(&format!(
            "input = [1]?\nx = with scratch(4096)?:\n    {value}"
        ));
        reject(&source, &["scratch result", "promote(value)?"]);
    }
    let source = program("x = with scratch(4096)?:\n    with system():\n        [1]?");
    reject(&source, &["scratch result", "list[i64]"]);
    let borrowed = program("input = [1]?\nx = with scratch(4096)?:\n    &input");
    reject(
        &borrowed,
        &["scratch result", "&list[i64]", "allocation-independent"],
    );
    let current = program("x = with scratch(4096)?:\n    current()");
    reject(&current, &["scratch result", "std.alloc.Allocator"]);
    reject(
        &current.replace("current()", "promote(current())?"),
        &["cannot promote", "std.alloc.Allocator"],
    );
}

#[test]
fn promotion_belongs_to_one_exit() {
    let source = program("x = with scratch(4096)?:\n    data = [1]?\n    promote(data)?");
    check(&source).unwrap();
    for (before, after, hint) in [
        (
            "promote(data)?",
            "x = promote(data)?\n    len(x)",
            "only at a scratch exit",
        ),
        ("promote(data)?", "promote(data)", "only at a scratch exit"),
        ("scratch(4096)?", "scratch(4096)", "with scratch(size)?:"),
        (
            "scratch(4096)?",
            "scratch()?",
            "idle enclosing scratch_space",
        ),
        ("scratch(4096)?", "scratch(1, 2)?", "single size"),
        (
            "scratch(4096)?",
            "scratch(4096)? as s",
            "no allocator binding",
        ),
    ] {
        reject(&source.replace(before, after), &[hint]);
    }
    reject(&program("x = promote([1]?)?"), &["only at a scratch exit"]);
    let nested = r#"def make() -> Result[list[i64], AllocError]:
    with scratch(8192)?:
        with scratch(4096)?:
            rows = [1]?
            return promote(Ok(rows))?

def main() -> ():
    drop(make())
"#;
    reject(nested, &["promotion crosses one scratch boundary"]);
}

#[test]
fn scratch_checks_nonlocal_exits_and_does_not_infer_an_active_arm() {
    reject(
        &case("escapes"),
        &[
            "scratch error propagated by `?`",
            "`str`",
            "handle the error inside scratch",
        ],
    );
    let errors = case("scratch_errors");
    for payload in ["Err(label)", "Ok(rows)"] {
        reject(
            &errors.replace(&format!("promote({payload})?"), payload),
            &["scratch return", "promote(value)?"],
        );
    }
    // A JSON error can contain a text-bearing serialization fault.
    let json = case("scratch_json");
    let propagated = json.replace(
        "promote(normalize(text))?",
        "x = normalize(text)?\n        promote(Ok(x))?",
    );
    reject(
        &propagated,
        &["scratch error propagated by `?`", "JsonError", "`str`"],
    );
    let recursive = r#"import std.json as json

def main() -> Result[(), AllocError]:
    tree = with scratch(65536)?:
        promote(json.parse_text("[]", &json.limits()))?
    Ok(())
"#;
    reject(
        recursive,
        &["cannot promote recursive data", "std.json.Json"],
    );
}

#[test]
fn scratch_checks_materialized_receivers_inside_helpers() {
    // Before #1108, an explicit shared receiver materializes a managed
    // class, which scratch must reject. When the method borrows in place
    // instead, both spellings must have identical cleanup.
    fn shared_receiver(source: &str, borrowed: String, messages: &[&str]) {
        let expected = native(source);
        assert!(expected.contains("baseline parent\n"));
        assert!(expected.contains("destroy parent\n"));
        match check(&borrowed) {
            Ok(()) => {
                assert_eq!(native(&borrowed), expected);
                assert_eq!(native_with_cleanup(&borrowed, false), expected);
            }
            Err(error) => {
                for message in messages {
                    assert!(error.contains(message), "{error}");
                }
            }
        }
    }

    let helper = r#"def read() -> Result[i64, AllocError]:
    a = current()
    rows = a.list_with_capacity[i64](8)?
    Ok(len(rows))

def main() -> Result[(), IoError | AllocError]:
    parent = trace("parent", 0)?
    with use(&parent):
        count = with scratch(4096)?:
            read()?
        print("baseline parent")?
    Ok(())
"#;
    shared_receiver(
        helper,
        helper.replace("a.list_", "(&a).list_"),
        &["materialized class borrow", "`read`"],
    );
    let local = case("scratch_exits");
    shared_receiver(
        &local,
        local.replace("doc.size()", "(&doc).size()"),
        &["materialized class borrow"],
    );
}
