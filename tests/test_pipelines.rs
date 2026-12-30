mod support;

#[test]
fn generator_bridge_constructs_once_and_resumes_mutable_captures_lazily() {
    // Three visits to [2,4,6] bound count by 3 and callback results by 9.
    output(
        r#"
def source() -> list[i64]:
    print("source").unwrap()
    [2, 4, 6].unwrap()
def callback() -> Closure[[i64], i64]:
    print("callback").unwrap()
    count = 0
    def [mut count](n: i64) -> i64:
        result = checked:
            count += 1
            print("visit", n).unwrap()
            n + count
        result.unwrap()
def build() -> Generator[i64]:
    p = iter(source()).map(callback())
    print("prepared").unwrap()
    p.generator()
def main() -> ():
    mut stream = build()
    print("converted").unwrap()
    print(next(stream)).unwrap()
    print(next(stream)).unwrap()
    print(next(stream)).unwrap()
    print(next(stream), next(stream)).unwrap()
"#,
        "source\ncallback\nprepared\nconverted\nvisit 2\nOption[i64].Some(3)\nvisit 4\nOption[i64].Some(6)\nvisit 6\nOption[i64].Some(9)\nOption[i64].Nothing Option[i64].Nothing\n",
    );
}

// Borrowed sources convert since issue #899 (see
// tests/test_borrowed_generators.rs); reference captures still cannot.
#[test]
fn generator_bridge_rejects_borrowed_callback_captures() {
    let source = "def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:\n    Ok(a + b)\nn = 2\np = iter(range(3)).map(def [&n](x: i64) -> i64: fixture_add(x, n).unwrap())\ng = p.generator()\n";
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(error.contains("owned callback captures"), "{error}");
}

// Issue #924: a generator body holds a pipeline like any other local. Only a
// loan of frame state that stays live across `yield` is rejected.
#[test]
fn generator_bodies_loop_over_and_bind_pipelines() {
    output(
        r#"
def larger(x: &i64) -> bool:
    *x > 1
def last(xs: &list[i64]) -> Generator[i64]:
    mut seen = 0
    for x in iter(xs):
        seen = *x
    yield seen
    p = iter(xs).filter(larger)
    for x in p:
        seen = *x
    yield seen
def each(xs: &list[i64]) -> Generator[i64]:
    for (i, x) in iter(enumerate(xs)).skip(1):
        yield i
        yield *x
def resumed(xs: list[i64]) -> Generator[i64]:
    mut p = iter(xs).take_while(def(x: &i64) -> bool: *x < 3)
    match next(p):
        case Some(x):
            yield x
        case Nothing:
            pass
    yield 0
    for x in p:
        yield x
def main() -> ():
    xs = [1, 2, 3].unwrap()
    print(list(last(&xs)).unwrap()).unwrap()
    print(list(each(&xs)).unwrap()).unwrap()
    print(list(resumed([1, 2, 3, 1].unwrap())).unwrap()).unwrap()
"#,
        "[3, 3]\n[1, 2, 2, 3]\n[1, 0, 2]\n",
    );
}

// A rejected item must not advance the other zip arm or the enumerate
// counter; generator bodies once lowered builtin zip/enumerate separately.
#[test]
fn generator_body_zip_and_enumerate_advance_each_pipeline_arm_alone() {
    output(
        r#"
def inner(xs: list[i64]) -> Generator[i64]:
    for x in xs:
        yield x
def not_twenty(v: &i64) -> bool:
    *v != 20
def skipped_right(xs: list[i64], ys: list[i64]) -> Generator[i64]:
    for (a, b) in zip(inner(xs), iter(ys).skip(1)):
        yield a
        yield b
def skipped_left(xs: list[i64], ys: list[i64]) -> Generator[i64]:
    for (a, b) in zip(iter(ys).skip(1), inner(xs)):
        yield a
        yield b
def filtered_right(xs: list[i64], ys: list[i64]) -> Generator[i64]:
    for (a, b) in zip(inner(xs), iter(ys).filter(not_twenty)):
        yield a
        yield b
def bound_right(xs: list[i64], ys: list[i64]) -> Generator[i64]:
    p = iter(ys).filter(not_twenty)
    for (a, b) in zip(inner(xs), p):
        yield a
        yield b
def filtered_count(ys: list[i64]) -> Generator[i64]:
    for (i, v) in enumerate(iter(ys).filter(not_twenty)):
        yield i
        yield v
def skipped_count(ys: list[i64]) -> Generator[i64]:
    p = iter(ys).skip(1)
    for (i, v) in enumerate(p, 5):
        yield i
        yield v
def main() -> ():
    xs = [1, 2, 3].unwrap()
    ys = [10, 20, 30, 40].unwrap()
    print(list(skipped_right(copy(&xs).unwrap(), copy(&ys).unwrap())).unwrap()).unwrap()
    print(list(skipped_left(copy(&xs).unwrap(), copy(&ys).unwrap())).unwrap()).unwrap()
    print(list(filtered_right(copy(&xs).unwrap(), copy(&ys).unwrap())).unwrap()).unwrap()
    print(list(bound_right(copy(&xs).unwrap(), copy(&ys).unwrap())).unwrap()).unwrap()
    print(list(filtered_count(copy(&ys).unwrap())).unwrap()).unwrap()
    print(list(skipped_count(ys)).unwrap()).unwrap()
"#,
        "[1, 20, 2, 30, 3, 40]\n[20, 1, 30, 2, 40, 3]\n[1, 10, 2, 30, 3, 40]\n[1, 10, 2, 30, 3, 40]\n[0, 10, 1, 30, 2, 40]\n[5, 20, 6, 30, 7, 40]\n",
    );
}

#[test]
fn a_suspended_pipeline_drops_its_remaining_items_with_the_frame() {
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def odd(g: &Guard) -> bool:
    g.n != 2
def guards(values: list[Guard]) -> Generator[i64]:
    p = iter(values).filter(odd)
    yield 0
    for g in p:
        yield g.n
def main() -> ():
    mut g = guards([Guard(1), Guard(2), Guard(3), Guard(5)].unwrap())
    print(next(g)).unwrap()
    print(next(g)).unwrap()
    print(next(g)).unwrap()
    drop(g)
    print("done").unwrap()
"#,
        "Option[i64].Some(0)\nOption[i64].Some(1)\ndrop 1\ndrop 2\nOption[i64].Some(3)\ndrop 3\ndrop 5\ndone\n",
    );
}

#[test]
fn a_pipeline_borrowing_frame_state_cannot_stay_live_across_yield() {
    for body in [
        "    for x in iter(&xs):\n        yield *x\n",
        "    p = iter(&xs)\n    yield 0\n    yield p.count()\n",
    ] {
        let source = format!(
            "def walk() -> Generator[i64]:\n    xs = [1].unwrap()\n{body}def main() -> ():\n    drop(walk())\n"
        );
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains("a borrow of `xs` cannot remain live across yield"),
            "{error}"
        );
    }
}

#[test]
fn generator_bridge_cleans_never_started_partial_exhausted_and_zip_pending_owners() {
    let source = r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def build(start: i64) -> Result[Generator[Guard], OverflowError[i64]]:
    values = [Guard(start), Guard(start + 1), Guard(start + 2)].unwrap()
    capture = Guard(start + 9)
    Ok(iter(values).map(def [capture](g: Guard) -> Guard: g).generator())
def main() -> ():
    unused = build(10).unwrap()
    drop(unused)
    print("unstarted").unwrap()
    mut partial = build(20).unwrap()
    drop(next(partial))
    drop(partial)
    print("partial").unwrap()
    mut full = build(30).unwrap()
    drop(next(full))
    drop(next(full))
    drop(next(full))
    drop(next(full))
    drop(full)
    print("full").unwrap()
    left = [Guard(40), Guard(41)].unwrap()
    mut zipped = iter(left).zip(range(0)).generator()
    drop(next(zipped))
    drop(zipped)
    print("zip").unwrap()
"#;
    let result = support::run(source);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let text = String::from_utf8_lossy(&result.stdout);
    let mut lines = text.lines();
    for (marker, expected) in [
        (
            "unstarted",
            vec!["drop 10", "drop 11", "drop 12", "drop 19"],
        ),
        ("partial", vec!["drop 20", "drop 21", "drop 22", "drop 29"]),
        ("full", vec!["drop 30", "drop 31", "drop 32", "drop 39"]),
        ("zip", vec!["drop 40", "drop 41"]),
    ] {
        let mut actual = lines
            .by_ref()
            .take_while(|line| *line != marker)
            .collect::<Vec<_>>();
        actual.sort_unstable();
        assert_eq!(actual, expected, "{text}");
    }
    assert!(lines.next().is_none());
}

#[test]
fn generators_share_fluent_surface_and_owned_pipelines_cross_function_boundaries() {
    // Keep ordinary pipeline items: stop<=6 bounds squares by 25 and doubled items by 8.
    output(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
def numbers(stop: i64) -> Generator[i64]:
    for n in range(stop):
        yield n
def squares(stop: i64) -> Generator[i64]:
    values = iter(range(stop)).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 0).map(def(n: i64) -> i64: fixture_multiply(n, n).unwrap())
    values.generator()
def consume(values: Generator[i64]) -> Result[i64, OverflowError[i64]]:
    values.try_fold(0, fixture_add)
def main() -> ():
    values: list[i64] = numbers(5).filter(def(n: &i64) -> bool: *n > 1).map(def(n: i64) -> i64: fixture_multiply(n, 2).unwrap()).collect().unwrap()
    print(values).unwrap()
    print(consume(squares(6)).unwrap()).unwrap()
    mut stream = iter(range(10)).skip(2).take(3).enumerate(5).generator()
    print(next(stream), next(stream), next(stream), next(stream), next(stream)).unwrap()
    print(iter(range(4)).generator().map(def(n: i64) -> i64: fixture_add(n, 1).unwrap()).count()).unwrap()
"#,
        "[4, 6, 8]\n20\nOption[tuple[i64, i64]].Some((5, 2)) Option[tuple[i64, i64]].Some((6, 3)) Option[tuple[i64, i64]].Some((7, 4)) Option[tuple[i64, i64]].Nothing Option[tuple[i64, i64]].Nothing\n4\n",
    );
}

#[test]
fn generator_fluent_receivers_include_expressions_unwrapped_results_and_methods() {
    // The generator expression sees range(3), so its asserted doubles are at most 4.
    output(
        r#"
def numbers() -> Generator[i64]:
    yield 1
    yield 2
def double(n: i64) -> Result[i64, OverflowError[i64]]:
    Ok(n * 2)
def fallible() -> Result[Generator[i64], str]:
    Ok(numbers())
def once[T](value: T) -> Generator[T]:
    yield value
class Source:
    def numbers(self) -> Generator[i64]:
        numbers()
def main() -> Result[(), str | IoError]:
    print((double(n).unwrap() for n in range(3)).count())?
    print(fallible()?.count(), fallible().unwrap().count())?
    source = Source()
    print(source.numbers().count())?
    print((numbers() if True else numbers()).take(1).count())?
    print(once(3).count(), once[str]("x").count(), numbers.new().count())?
    Ok(())
"#,
        "3\n2 2\n2\n1\n1 1 2\n",
    );
}

#[test]
fn generator_bridge_preserves_nested_conversion_and_zip_filter_progress() {
    output(
        r#"
def main() -> ():
    mut nested = iter(range(4)).generator().map(def(n: i64) -> str: str.from(n).unwrap()).generator()
    print(next(nested), next(nested)).unwrap()
    left = iter(range(8)).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 0)
    right = iter(range(10, 20)).skip(1).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 1)
    mut pairs = left.zip(right).take_while(def(a: &i64, b: &i64) -> bool: *a < 5).generator()
    print(next(pairs), next(pairs), next(pairs), next(pairs), next(pairs)).unwrap()
"#,
        "Option[str].Some(\"0\") Option[str].Some(\"1\")\nOption[tuple[i64, i64]].Some((0, 11)) Option[tuple[i64, i64]].Some((2, 13)) Option[tuple[i64, i64]].Some((4, 15)) Option[tuple[i64, i64]].Nothing Option[tuple[i64, i64]].Nothing\n",
    );
}

#[test]
fn generator_bridge_empty_and_error_consumers_release_state_without_extra_calls() {
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def source(g: Guard) -> Generator[i64]:
    print("source resumed").unwrap()
    yield g.n
def checked(g: Guard) -> Result[Guard, str]:
    print("visit", g.n).unwrap()
    if g.n == 2:
        return Err("two")
    Ok(g)
def main() -> ():
    mut empty = source(Guard(9)).take(0).generator()
    drop(next(empty))
    drop(next(empty))
    drop(empty)
    values = [Guard(1), Guard(2), Guard(3)].unwrap()
    stream = iter(values).map(checked).generator()
    result: Result[list[Guard], AllocError | str] = stream.try_collect()
    drop(result)
    print("done").unwrap()
"#,
        "drop 9\nvisit 1\nvisit 2\ndrop 2\ndrop 1\ndrop 3\ndone\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn generator_bridge_frames_and_fluent_consumers_do_not_allocate() {
    // make receives at most 10: n+offset is at most 12; consumption itself is fallible.
    support::assert_visible_stdout(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def make(stop: i64) -> Generator[i64]:
    offset = 3
    iter(range(stop)).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 0).map(def [offset](n: i64) -> i64: fixture_add(n, offset).unwrap()).generator()
def consume(values: Generator[i64]) -> Result[i64, OverflowError[i64]]:
    values.try_fold(0, fixture_add)
print("__test_fail_allocations_after_0__").unwrap()
print("__test_begin_no_allocations__").unwrap()
mut values = make(6)
drop(next(values))
total = consume(values).unwrap()
unused = make(10)
drop(unused)
print("__test_end_no_allocations__").unwrap()
print("__test_restore_allocations__").unwrap()
print(total).unwrap()
"#,
        "12",
    );
}

#[test]
fn conditional_scalar_captures_preserve_snapshots_and_mutable_fallbacks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.plenty");
    std::fs::write(
        &path,
        include_str!("../experiments/kernels/scalar-captures/semantics.plenty"),
    )
    .unwrap();
    for optimize in [false, true] {
        let mut command = std::process::Command::new(support::plenty_bin());
        command.env("PLENTY_CACHE", "off");
        if !optimize {
            command.arg("--fast-compile");
        }
        let output = support::assert_success(command.arg(&path).output().unwrap());
        assert_eq!(output.stdout, b"ok\n");
    }
}

#[test]
fn conditional_fold_keeps_immutable_capture_out_of_column_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.plenty");
    std::fs::write(
        &path,
        include_str!("../experiments/kernels/clist-zip/scan.plenty"),
    )
    .unwrap();
    let output = support::assert_success(
        std::process::Command::new(support::plenty_bin())
            .env("PLENTY_CACHE", "off")
            .args(["--dump", "clif-opt", "--dump-filter", "scan_fold"])
            .arg(&path)
            .args(["-o", "-"])
            .output()
            .unwrap(),
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let fold = text
        .split_once("==== scan_fold  ")
        .expect(&text)
        .1
        .split("\n==== ")
        .next()
        .unwrap();
    // Only key and weight are loaded. The captured runtime limit is SSA,
    // including through the general inliner's conditional callback body.
    assert_eq!(fold.matches("= load.f64 ").count(), 2, "{fold}");
}

#[test]
fn optimized_scalar_captures_follow_copies_branches_and_loop_assignments() {
    // exercise(7) bounds offsets by 50, arguments by 100, and fold totals by 29. Keep scalar
    // closure copies.
    let source = r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def offset(n: i64) -> Closure[[i64], i64]:
    def [n](value: i64) -> i64:
        result = checked:
            value + n
        result.unwrap()
def replace(f: &mut Closure[[i64], i64], n: i64) -> ():
    *f = offset(n)
def exercise(start: i64) -> Result[(), OverflowError[i64]]:
    mut f = offset(start)
    mut changing = offset(start)
    for i in range(4):
        before = f
        previous = changing
        if i % NonZero.try_from(2).unwrap() == 0:
            f = offset(i)
            changing = offset(i * start)
        else:
            f = offset(i + 10)
            changing = offset(i * start + 1)
        print(before(100), f(100)).unwrap()
        print(previous(1), changing(1)).unwrap()
    saved = f
    f = offset(20)
    replace(&mut f, 50)
    print(saved(1), f(1)).unwrap()
    bias = 1.5
    scaled = def [bias](n: f64) -> f64:
        n * bias
    print(scaled(2.0)).unwrap()
    count = 4
    mixed = def [count, bias](n: f64) -> bool:
        (bias > n) == (count > 0)
    print(mixed(1.0)).unwrap()
    for i in range(3):
        n = i * start
        callback = def [n](value: i64) -> i64:
            result = checked:
                value + n
            result.unwrap()
        print(iter(range(2)).map(callback).fold(0, def(a: i64, b: i64) -> i64: fixture_add(a, b).unwrap())).unwrap()
    Ok(())
def main() -> ():
    exercise(7).unwrap()
"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("captures.plenty");
    std::fs::write(&path, source).unwrap();
    for optimize in [false, true] {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"));
        if !optimize {
            command.arg("--fast-compile");
        }
        let result = command.arg("--no-cache").arg(&path).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&result.stdout),
            "107 100\n8 1\n100 111\n1 9\n111 102\n9 15\n102 113\n15 23\n14 51\n3.0\nTrue\n1\n15\n29\n"
        );
    }
}

#[test]
fn pair_callbacks_enumerate_zip_and_dictionary_collection() {
    // Keep infallible pair adapters: selected sums are <=4, indexed items <=9, fold total 21.
    output(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def total(acc: i64, i: i64, n: &i64) -> Result[i64, OverflowError[i64]]:
    Ok(acc + i * *n)
def main() -> ():
    values = [10, 20, 30].unwrap()
    print(iter(enumerate(&values, 1)).try_fold(0, total).unwrap()).unwrap()
    pairs: dict[i64, i64] = iter(range(4)).map(def(n: i64) -> (i64, i64): (n % NonZero.try_from(2).unwrap(), n)).collect().unwrap()
    print(pairs[0], pairs[1]).unwrap()
    selected: list[i64] = iter(pairs.items()).filter(def(k: &i64, v: &i64) -> bool: *v > 1).map(def(k: &i64, v: &i64) -> i64: fixture_add(*k, *v).unwrap()).collect().unwrap()
    print(len(selected)).unwrap()
    print(iter(range(3)).enumerate(5).map(def(i: i64, n: i64) -> i64: fixture_add(i, n).unwrap()).fold(0, def(a: i64, n: i64) -> i64: fixture_add(a, n).unwrap())).unwrap()
    for a, b in zip(&values, range(2)):
        print(*a, b).unwrap()
"#,
        "140\n2 3\n2\n21\n10 0\n20 1\n",
    );
}

#[test]
fn pipeline_sources_keep_user_items_methods_and_owned_nested_pairs() {
    // The two fixed sources bound each fold by 33, including mapped key+value pairs.
    output(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
class Source:
    def items(self: &Source) -> list[i64]:
        [4, 5].unwrap()
def numbers() -> dict[i64, i64]:
    {1: 10, 2: 20}.unwrap()
def main() -> ():
    source = Source()
    print(iter(source.items()).fold(0, def(a: i64, b: i64) -> i64: fixture_add(a, b).unwrap())).unwrap()
    print(iter(numbers().items()).map(def(k: &i64, v: &i64) -> i64: fixture_add(*k, *v).unwrap()).fold(0, def(a: i64, b: i64) -> i64: fixture_add(a, b).unwrap())).unwrap()
    for pair, n in iter(range(2)).enumerate().zip(range(10, 12)):
        print(pair, n).unwrap()
"#,
        "9\n33\n(0, 0) 10\n(1, 1) 11\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn pair_collection_reclaims_items_at_each_failed_allocation() {
    for budget in 0..=8 {
        let source = format!(
            r#"
class Guard:
    n: i64
def build() -> Result[dict[i64, Guard], AllocError]:
    iter(range(20)).map(def(n: i64) -> (i64, Guard): (n, Guard(n))).collect()
print("__test_fail_allocations_after_{budget}__").unwrap()
result = build()
print("__test_restore_allocations__").unwrap()
drop(result)
print("clean").unwrap()
"#
        );
        support::assert_visible_stdout(&source, "clean");
    }
}

#[test]
fn zip_longest_pads_both_directions_and_preserves_item_types() {
    output(
        r#"
def row(n: Option[i64], label: Option[str]) -> (i64, str):
    (n.unwrap_or(-1), label.unwrap_or("missing"))
def main() -> ():
    for a, b in iter(range(3)).zip_longest(["a", "b"].unwrap()).map(row):
        print(a, b).unwrap()
    mut rows = iter(range(1)).zip_longest(["x", "y", "z"].unwrap()).map(row)
    print(next(rows).unwrap()).unwrap()
    for a, b in rows:
        print(a, b).unwrap()
    print(iter(range(0)).zip_longest(range(0)).count()).unwrap()
    print(iter(range(0)).zip_longest(range(2)).count()).unwrap()
    print(iter(range(2)).zip_longest(range(0)).count()).unwrap()
    print(iter(range(2)).zip_longest(range(2)).count()).unwrap()
    items: list[Option[i64]] = [Nothing].unwrap()
    for a, b in iter(items).zip_longest(range(2)):
        print(a.is_some(), b.is_some()).unwrap()
"#,
        "0 a\n1 b\n2 missing\n(0, \"x\")\n-1 y\n-1 z\n0\n2\n2\n2\nTrue True\nFalse True\n",
    );
}

#[test]
fn zip_longest_with_fill_yields_values_and_evaluates_the_fill_once() {
    output(
        r#"
def default_text() -> str:
    print("fill").unwrap()
    "pad".concat("ding").unwrap()

def main() -> ():
    xs = ["first", "second", "third"].unwrap()
    ys = ["right"].unwrap()
    rows = iter(&ys).zip_longest(xs, fill=default_text())
    print("built").unwrap()
    mut g = rows.generator()
    for a, b in &mut g:
        print(a, b).unwrap()
    print(next(g).is_none()).unwrap()
    mut values: list[u8] = [1, 2, 3].unwrap()
    rest: list[u8] = [7].unwrap()
    for a, b in iter(&mut values).zip_longest(&rest, 99):
        print(a, b).unwrap()
    empty: list[str] = [].unwrap()
    print(iter(&empty).zip_longest(&empty, default_text()).count()).unwrap()
    items: list[Option[i64]] = [Nothing].unwrap()
    other: list[Option[i64]] = [Some(1), Some(2)].unwrap()
    for a, b in iter(items).zip_longest(other, fill=Some(0)):
        print(a.is_none(), b.unwrap()).unwrap()
"#,
        "fill\nbuilt\nright first\npadding second\npadding third\nTrue\n1 7\n2 99\n3 99\nfill\n0\nTrue 1\nFalse 2\n",
    );
}

#[test]
fn zip_longest_checks_the_shared_fill_type_and_arguments() {
    for (source, expected) in [
        (
            "drop(iter(range(1)).zip_longest(range(2), fill=True).count())",
            "expected i64",
        ),
        (
            "drop(iter(range(1)).zip_longest([True].unwrap(), 0).count())",
            "matching item types",
        ),
        (
            "drop(iter(range(1)).zip_longest(range(2), missing=0).count())",
            "no parameter named `missing`",
        ),
        (
            "drop(iter(range(1)).zip_longest(range(2), 0, 0).count())",
            "an optional fill value",
        ),
        (
            "mut xs = [1, 2].unwrap()\nmut rows = iter(&xs).zip_longest(range(4), fill=0).generator()\nxs.append(3).unwrap()\nprint(next(rows)).unwrap()",
            "cannot modify or exclusively borrow `xs`",
        ),
        (
            "xs = [[1].unwrap()].unwrap()\nys = [[2].unwrap()].unwrap()\ndrop(iter(xs).zip_longest(ys, [0].unwrap()).count())",
            "implicitly copyable fill",
        ),
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(error.contains(expected), "{source}: {error}");
    }
}

#[test]
fn zip_longest_polls_left_first_and_fuses_each_source() {
    output(
        r#"
class Counter:
    name: str
    n: i64
    stop: i64
    def next(self: &mut Counter) -> Option[i64]:
        n = self.n
        self.n = checked_add(n, 1).unwrap()
        print(self.name, n).unwrap()
        Nothing if n == self.stop else Some(n)
def checked_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def even(x: &i64) -> bool:
    *x % 2 == 0
def main() -> ():
    left = iter(Counter("L", 0, 3)).filter(even)
    right = iter(Counter("R", 0, 1))
    mut rows = left.zip_longest(right).generator()
    for a, b in &mut rows:
        print(a.unwrap_or(-1), b.unwrap_or(-1)).unwrap()
    print(next(rows).is_none()).unwrap()
    print(iter(Counter("unused", 0, 0)).zip_longest(range(5)).take(0).count()).unwrap()
    mut empty = iter(Counter("A", 0, 0)).zip_longest(Counter("B", 0, 0))
    print(next(empty).is_none(), next(empty).is_none()).unwrap()
"#,
        "L 0\nR 0\n0 0\nL 1\nL 2\nR 1\n2 -1\nL 3\nTrue\n0\nA 0\nB 0\nTrue True\n",
    );
}

#[test]
fn zip_longest_preserves_optional_borrows_and_drops_partial_owners() {
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def guards() -> Generator[Guard]:
    yield Guard(1)
    yield Guard(2)
    yield Guard(3)
def main() -> ():
    mut values = [5, 6].unwrap()
    labels = ["first"].unwrap()
    for value, label in iter(&mut values).zip_longest(&labels):
        match value:
            case Some(n):
                *n = 9
            case Nothing:
                pass
        print(label.is_some()).unwrap()
    print(values).unwrap()
    for value, n in guards().zip_longest(range(0)).take(2):
        print(value.unwrap().n, n.is_none()).unwrap()
"#,
        "True\nFalse\n[9, 9]\n1 True\ndrop 1\n2 True\ndrop 2\n",
    );
}

#[test]
fn zipped_pipelines_pull_each_accepted_item_left_first() {
    output(
        r#"
def left(n: i64) -> i64:
    print("left", n).unwrap()
    n
def right(n: i64) -> i64:
    print("right", n).unwrap()
    n
def main() -> ():
    a = iter(range(5)).map(left).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 0)
    b = iter(range(2)).map(right)
    for x, y in a.zip(b):
        print("pair", x, y).unwrap()
"#,
        "left 0\nright 0\npair 0 0\nleft 1\nleft 2\nright 1\npair 2 1\nleft 3\nleft 4\n",
    );
}

#[test]
fn free_adapters_in_loop_sources_pull_filtered_arms_independently() {
    output(
        r#"
def even(n: &i64) -> bool:
    *n % NonZero.try_from(2).unwrap() == 0
def visit(n: i64) -> i64:
    print("left", n).unwrap()
    n
def right() -> Generator[i64]:
    print("right", 0).unwrap()
    yield 10
    print("right", 1).unwrap()
    yield 11
def main() -> ():
    for i, n in enumerate(iter(range(5)).filter(even)):
        print(i, n).unwrap()
    for a, b in zip(iter(range(5)).map(visit).filter(even), right()):
        print(a, b).unwrap()
    for a, b in zip(iter(range(3)).map(visit), iter(range(5)).filter(even)):
        print(a, b).unwrap()
"#,
        "0 0\n1 2\n2 4\nleft 0\nright 0\n0 10\nleft 1\nleft 2\nright 1\n2 11\nleft 3\nleft 4\nleft 0\n0 0\nleft 1\n1 2\nleft 2\n2 4\n",
    );
}

#[test]
fn fallible_pair_collection_and_tuple_accumulator() {
    output(
        r#"
def pair(n: i64) -> Result[(i64, i64), str | OverflowError[i64]]:
    if n == 3:
        return Err("stop")
    Ok((n, n * n))
def sum(acc: (i64, i64), a: i64, b: i64) -> Result[(i64, i64), str | OverflowError[i64]]:
    Ok((acc[0] + a, acc[1] + b))
def main() -> ():
    values: Result[dict[i64, i64], str | OverflowError[i64] | AllocError] = iter(range(2)).map(pair).try_collect()
    print(values.unwrap()[1]).unwrap()
    print(iter(zip(range(3), range(10, 13))).try_fold((0, 0), sum).unwrap()).unwrap()
    result: Result[dict[i64, i64], str | OverflowError[i64] | AllocError] = iter(range(5)).map(pair).try_collect()
    print(result.is_err()).unwrap()
"#,
        "1\n(3, 33)\nTrue\n",
    );
}

#[test]
fn pair_ownership_survives_filter_short_zip_and_duplicate_dictionary_keys() {
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def guards() -> Generator[Guard]:
    yield Guard(1)
    yield Guard(2)
    yield Guard(3)
def main() -> ():
    for a, b in iter(guards()).zip(range(1)):
        print(a.n, b).unwrap()
    print("zip done").unwrap()
    values = [(Guard(4), 1), (Guard(5), 2)].unwrap()
    print(iter(values).filter(def(g: &Guard, n: &i64) -> bool: *n > 1).count()).unwrap()
    pairs = [(0, Guard(6)), (0, Guard(7))].unwrap()
    collected: dict[i64, Guard] = iter(pairs).collect().unwrap()
    print(collected[0].n).unwrap()
    drop(collected)
"#,
        "1 0\ndrop 1\ndrop 2\nzip done\ndrop 4\ndrop 5\n1\ndrop 6\n7\ndrop 7\n",
    );
}

#[test]
fn pair_predicates_and_reducers_keep_accumulator_whole() {
    // The fixed pair reduction adds (1,10) and (2,20), yielding (3,30). Keep tuple accumulator ABI.
    output(
        r#"
def combine(acc: (i64, i64), a: i64, b: i64) -> (i64, i64):
    result = checked:
        (acc[0] + a, acc[1] + b)
    result.unwrap()
def visit(a: i64, b: i64) -> Result[(), str]:
    if a == 1:
        return Err("stop")
    print(a, b).unwrap()
    Ok(())
def main() -> ():
    print(iter([(1, 10), (2, 20)].unwrap()).reduce(combine).unwrap()).unwrap()
    print(iter([(1, 10), (2, 20)].unwrap()).find(def(a: &i64, b: &i64) -> bool: *b == 20).unwrap()).unwrap()
    print(iter(range(3)).enumerate().any(def(i: &i64, n: &i64) -> bool: *i == 1)).unwrap()
    print(iter(range(3)).enumerate().all(def(i: &i64, n: &i64) -> bool: *i == *n)).unwrap()
    print(iter(range(3)).enumerate().try_for_each(visit).is_err()).unwrap()
"#,
        "(3, 30)\n(2, 20)\nTrue\nTrue\n0 0\nTrue\n",
    );
}

#[test]
fn borrowed_pairs_retain_loans_and_cannot_escape_into_collections() {
    for source in [
        "mut xs = [1, 2].unwrap()\np = iter(enumerate(&xs))\nxs.append(3).unwrap()\nprint(p.count()).unwrap()",
        "xs = [1, 2].unwrap()\np = iter(zip(&xs, &xs))\nvalues: list[(i64, i64)] = p.collect().unwrap()",
        "xs = [1, 2].unwrap()\np = iter(enumerate(enumerate(&xs)))\nprint(p.count()).unwrap()",
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(
            error.contains("borrow") || error.contains("reference"),
            "{error}"
        );
    }
}

#[test]
fn mutable_pair_items_are_shared_in_predicates_and_mutable_in_mapping() {
    // Only [10,20] is enumerated: mutation adds indices 0 and 1, yielding at most 21.
    output(
        r#"
def bump(i: i64, n: &mut i64) -> i64:
    result = checked:
        *n += i
        *n
    result.unwrap()
def main() -> ():
    mut values = [10, 20].unwrap()
    print(iter(&mut values).enumerate().filter(def(i: &i64, n: &i64) -> bool: *n > 0).map(bump).count()).unwrap()
    print(values).unwrap()
"#,
        "2\n[10, 21]\n",
    );
    let error = support::check_source("mut values = [1].unwrap()\np = iter(&mut values).filter(def(n: &mut i64) -> bool: True)\nprint(p.count()).unwrap()").unwrap_err().to_string();
    assert!(
        error.contains("shared") || error.contains("mutable"),
        "{error}"
    );
}

#[test]
fn enumerate_counts_accepted_items_and_preserves_maximum_final_index() {
    output(
        r#"
def main() -> ():
    for i, n in iter(range(5)).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 0).enumerate(start=7):
        print(i, n).unwrap()
    print(iter(range(1)).enumerate(9223372036854775807).count()).unwrap()
    print(iter(range(3)).zip(range(3)).take(0).count()).unwrap()
"#,
        "7 0\n8 2\n9 4\n1\n0\n",
    );
}

#[test]
fn optimized_callbacks_preserve_imported_and_caller_trap_sites() {
    // Select trapping only at the multiplication/division whose source sites are asserted.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("arithmetic.plenty"),
        "pub def square(n: i64) -> i64:\n    unchecked:\n        n * n\n",
    )
    .unwrap();
    let source = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    for (body, expected) in [
        (
            "    print(iter(range(4000000000, 4000000001)).map(square).count()).unwrap()\n",
            "arithmetic.plenty:3:9: integer overflow",
        ),
        (
            "    print(iter(range(2)).map(square).count()).unwrap()\n    zero = 0\n    unchecked:\n        print(1 // zero).unwrap()\n",
            "main.plenty:6:15: division by zero",
        ),
    ] {
        std::fs::write(
            &source,
            format!("from arithmetic import square\ndef main() -> ():\n{body}"),
        )
        .unwrap();
        for optimize in [false, true] {
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"));
            if !optimize {
                command.arg("--fast-compile");
            }
            let compiled = command
                .args(["--no-cache", "--compile"])
                .arg(&source)
                .arg("-o")
                .arg(&executable)
                .output()
                .unwrap();
            assert!(
                compiled.status.success(),
                "{}",
                String::from_utf8_lossy(&compiled.stderr)
            );
            let result = std::process::Command::new(&executable).output().unwrap();
            assert_eq!(result.status.code(), Some(1));
            assert!(
                String::from_utf8_lossy(&result.stderr).contains(expected),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }
}

#[test]
fn changing_inlined_callback_invalidates_cached_caller() {
    // range(3) and delta 1 or 2 bound bump by 4 and the fold by 9; retain callback item ABI.
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("main.plenty");
    std::fs::write(&source, "def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:\n    Ok(a + b)\nfrom arithmetic import bump\ndef main() -> ():\n    print(iter(range(3)).map(bump).fold(0, def(a: i64, b: i64) -> i64: fixture_add(a, b).unwrap())).unwrap()\n").unwrap();
    let cache = dir.path().join("cache");
    let executable = dir.path().join("program");
    let cache_off = std::env::var_os("PLENTY_CACHE").is_some_and(|mode| mode == "off");
    let compile_and_run = |label: &str, expected: &str| {
        // Disable the program and executable caches so a warm hit proves
        // compiled-function reuse. Only this fixture's temporary cache is used,
        // respecting the caller's on/off mode.
        let compiled = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"))
            .args([
                "--release",
                "--no-program-cache",
                "--cache-stats",
                "--compile",
            ])
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .env("PLENTY_CACHE_DIR", &cache)
            .env_remove("PLENTY_CACHE_LIMIT")
            .output()
            .unwrap();
        let stderr = String::from_utf8(compiled.stderr).unwrap();
        assert!(compiled.status.success(), "{label}: {stderr}");
        let stats = stderr
            .lines()
            .find_map(|line| line.strip_prefix("compile cache: "))
            .expect(&stderr);
        let counts = if cache_off {
            assert_eq!(stats, "off", "{label}: {stderr}");
            None
        } else {
            let count = |suffix: &str| -> u64 {
                stats
                    .split(", ")
                    .find_map(|part| part.strip_suffix(suffix))
                    .expect(&stderr)
                    .parse()
                    .unwrap()
            };
            Some((count(" hits"), count(" misses")))
        };
        let result = std::process::Command::new(&executable).output().unwrap();
        assert!(result.status.success(), "{label}: {result:?}");
        let stdout = String::from_utf8(result.stdout).unwrap();
        assert_eq!(stdout, expected, "{label}");
        eprintln!("{label}: stdout={stdout:?}; compile cache: {stats}");
        (counts, stderr)
    };
    let mut function_count = None;
    for (delta, expected) in [(1, "6\n"), (2, "9\n")] {
        std::fs::write(
            dir.path().join("arithmetic.plenty"),
            format!("pub def bump(n: i64) -> i64:\n    # IR/cache fixture: keep the scalar operation inlined into main.\n    unchecked:\n        n + {delta}\n"),
        )
        .unwrap();
        let (counts, stderr) = compile_and_run(&format!("delta={delta} first"), expected);
        if let Some((hits, misses)) = counts {
            // Both the empty cache and the callee edit must compile new code;
            // the inlining oracle below places bump's operation in main.
            assert!(misses > 0, "{stderr}");
            if let Some(previous) = function_count {
                // The edited bump and its inlined caller miss; unrelated
                // functions remain reusable in this same isolated cache.
                assert!(misses >= 2, "{stderr}");
                assert!(hits > 0, "{stderr}");
                assert_eq!(hits + misses, previous, "{stderr}");
            }
            function_count = Some(hits + misses);
        }
        let (warm, stderr) = compile_and_run(&format!("delta={delta} unchanged"), expected);
        if let Some((hits, misses)) = counts {
            assert_eq!(warm, Some((hits + misses, 0)), "{stderr}");
            assert!(stderr.contains(" 0 B written"), "{stderr}");
        }
        let dump = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"))
            .args([
                "--release",
                "--no-cache",
                "--dump",
                "clif",
                "--dump-filter",
                "main",
            ])
            .arg(&source)
            .args(["-o", "-"])
            .output()
            .unwrap();
        assert!(dump.status.success(), "{dump:?}");
        let text = String::from_utf8(dump.stdout).unwrap();
        let (_, clif) = text.split_once("#### clif.txt\n").expect(&text);
        let (_, main) = clif
            .split_once("==== main  symbol=__plenty_fn_main  kind=function")
            .expect(&text);
        let main = main.split("\n==== ").next().unwrap();
        assert!(main.contains("\nfunction "), "{text}");
        assert!(!main.contains("__plenty_fn_arithmetic.bump"), "{text}");
        eprintln!("delta={delta}: selected main CLIF present; no __plenty_fn_arithmetic.bump");
    }
}

#[test]
fn collecting_uses_the_expected_collection_type() {
    // range(5) bounds asserted squares by 16; keep collection-context inference on i64 items.
    output(
        r#"
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
def main() -> Result[(), AllocError | IoError | ParseError]:
    xs: list[i64] = iter(range(5)).map(def(n: i64) -> i64: fixture_multiply(n, n).unwrap()).collect()?
    seen: set[i64] = iter(range(5)).map(def(n: i64) -> i64: n % NonZero.try_from(2).unwrap()).collect()?
    parsed: list[i64] = iter(["1", "2", "3"]?).map(def(s: str) -> Result[i64, ParseError]: i64.parse(s)).try_collect()?
    print(xs, len(seen), parsed)?
    Ok(())
"#,
        "[0, 1, 4, 9, 16] 2 [1, 2, 3]\n",
    );
}

#[test]
fn fallible_callback_terminals_stop_at_first_error() {
    output(
        r#"
def add(a: i64, b: i64) -> Result[i64, str | OverflowError[i64]]:
    if b == 3:
        return Err("stop")
    print("add", b).unwrap()
    Ok(a + b)
def visit(n: i64) -> Result[(), str]:
    if n == 2:
        return Err("stop")
    print("visit", n).unwrap()
    Ok(())
def main() -> ():
    a = iter(range(5)).try_fold(0, add)
    print(str.repr(&a).unwrap()).unwrap()
    b = iter(range(0)).try_fold(10, add)
    print(str.repr(&b).unwrap()).unwrap()
    c = iter(range(5)).try_for_each(visit)
    print(str.repr(&c).unwrap()).unwrap()
    d = iter(range(0)).try_for_each(visit)
    print(str.repr(&d).unwrap()).unwrap()
"#,
        "add 0\nadd 1\nadd 2\nResult[i64, OverflowError[i64] | str].Err(\"stop\")\nResult[i64, OverflowError[i64] | str].Ok(10)\nvisit 0\nvisit 1\nResult[(), str].Err(\"stop\")\nResult[(), str].Ok(())\n",
    );
}

#[test]
fn collection_context_and_fallible_item_diagnostics_are_specific() {
    for (source, message) in [
        (
            "xs = iter(range(3)).collect().unwrap()",
            "expected list[T] or set[T]",
        ),
        (
            "xs: list[i64] = iter(range(3)).try_collect().unwrap()",
            "Result items",
        ),
        (
            "xs: list[i64] = iter([1, 2].unwrap()).map(def(n: i64) -> bool: True).collect().unwrap()",
            "expected i64",
        ),
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn try_collect_drops_partial_output_and_unvisited_owned_items() {
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def checked(g: Guard) -> Result[Guard, str]:
    if g.n == 2:
        return Err("two")
    Ok(g)
def main() -> ():
    values = [Guard(1), Guard(2), Guard(3)].unwrap()
    result: Result[list[Guard], AllocError | str] = iter(values).map(checked).try_collect()
    match result:
        case Ok(_):
            print("unexpected").unwrap()
        case Err(_):
            print("failed").unwrap()
"#,
        "drop 2\ndrop 1\ndrop 3\nfailed\n",
    );
}

#[test]
fn try_collect_keeps_an_owned_error_alive_after_dropping_partial_output_and_source() {
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def check_row(g: Guard) -> Result[Guard, Guard]:
    if g.n == 2:
        return Err(g)
    Ok(g)
def main() -> ():
    values = [Guard(1), Guard(2), Guard(3)].unwrap()
    result: Result[list[Guard], AllocError | Guard] = iter(values).map(check_row).try_collect()
    print("returned", result.is_err()).unwrap()
    drop(result)
    print("done").unwrap()
"#,
        "drop 1\ndrop 3\nreturned True\ndrop 2\ndone\n",
    );
}

#[test]
fn generator_collection_transfers_affine_items_into_the_owner() {
    // Issue #398: a borrowed LoadLocal item leaked the destructor-bearing value.
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def guards() -> Generator[Guard]:
    yield Guard(1)
    yield Guard(2)
def main() -> ():
    ordinary = list(guards()).unwrap()
    drop(ordinary)
    pipeline: list[Guard] = iter(guards()).collect().unwrap()
    drop(pipeline)
"#,
        "drop 1\ndrop 2\ndrop 1\ndrop 2\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn known_length_collect_reserves_once_and_reports_each_allocation_failure() {
    // range(100) bounds each asserted double by 198; reserve/failure budgets must stay unchanged.
    for budget in 0..=2 {
        let source = format!(
            r#"
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
def build() -> Result[list[i64], AllocError]:
    iter(range(100)).map(def(n: i64) -> i64: fixture_multiply(n, 2).unwrap()).skip(5).take(12).collect()
print("__test_fail_allocations_after_{budget}__").unwrap()
result = build()
print("__test_restore_allocations__").unwrap()
match result:
    case Ok(values):
        print(len(values), values[0], values[11]).unwrap()
    case Err(_):
        print("allocation failed").unwrap()
"#
        );
        support::assert_visible_stdout(
            &source,
            if budget == 2 {
                "12 10 32"
            } else {
                "allocation failed"
            },
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn fallible_non_collecting_terminals_add_no_allocation() {
    support::assert_visible_stdout(
        r#"
def add(a: i64, b: i64) -> Result[i64, str | OverflowError[i64]]:
    Ok(a + b)
def visit(n: i64) -> Result[(), str]:
    Ok(())
print("__test_fail_allocations_after_0__").unwrap()
print("__test_begin_no_allocations__").unwrap()
total = iter(range(10)).try_fold(0, add).unwrap()
iter(range(10)).try_for_each(visit).unwrap()
print("__test_end_no_allocations__").unwrap()
print("__test_restore_allocations__").unwrap()
print(total).unwrap()
"#,
        "45",
    );
}

#[test]
fn filter_value_keeps_items_equal_to_a_value() {
    output(
        r#"
def numbers() -> Generator[i64]:
    for n in [2, 7, 2].unwrap():
        yield n
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    xs = [3, 1, 3, 2, 3]?
    print(iter(&xs).filter_value(3).count(), iter(xs).filter_value(1).count())?
    flags = [True, False, True]?
    print(iter(&flags).filter_value().count(), iter(&flags).filter_value(False).count())?
    names = ["ada", "bob", "ada"]?
    for i, name in iter(&names).filter_value("ada").enumerate():
        print(i, name)?
    small: list[u8] = iter(range(10)).map(def(n: i64) -> u8: u8(n % NonZero.try_from(3).unwrap())).filter_value(2).collect()?
    print(small, iter(range(10)).filter_value(value=4).count())?
    print(numbers().filter_value(2).chain(range(5)).filter_value(2).count())?
    mut counts = [1, 2, 1]?
    for n in iter(&mut counts).filter_value(1):
        *n += 10
    print(counts)?
    mut stream = iter(range(10)).filter_value(7).generator()
    print(next(stream), next(stream))?
    Ok(())
"#,
        "3 1\n2 1\n0 ada\n1 ada\n[2, 2, 2] 1\n3\n[11, 2, 11]\nOption[i64].Some(7) Option[i64].Nothing\n",
    );
}

#[test]
fn filter_value_evaluates_once_and_drops_rejected_items_and_the_value() {
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def wanted() -> Guard:
    print("value").unwrap()
    Guard(1)
def main() -> Result[(), AllocError | IoError]:
    guards = [Guard(1), Guard(2), Guard(1)]?
    kept = iter(guards).filter_value(wanted())
    print("built")?
    for g in kept:
        print("keep", g.n)?
    print("done")?
    Ok(())
"#,
        "value\nbuilt\nkeep 1\ndrop 1\ndrop 2\nkeep 1\ndrop 1\ndrop 1\ndone\n",
    );
}

#[test]
fn filter_value_compares_borrowed_items_with_a_borrowed_value() {
    output(
        r#"
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    names = ["ada", "bob", "ada"]?
    wanted = copy(names[0])?
    print(iter(&names).filter_value(&wanted).count(), wanted)?
    found = &wanted
    print(iter(&names).filter_value(found).count())?
    print(iter(&names).filter_value(&names[1]).count())?
    mut counts = [1, 2, 1]?
    one = 1
    for n in iter(&mut counts).filter_value(&one):
        *n += 10
    print(counts)?
    Ok(())
"#,
        "2 ada\n2\n1\n[11, 2, 11]\n",
    );
}

#[test]
fn filter_value_keeps_a_borrowed_value_borrowed_until_the_pipeline_ends() {
    for (source, expected) in [
        (
            "names = [\"ada\", \"bob\"].unwrap()\nwanted = copy(names[0]).unwrap()\nkept = iter(&names).filter_value(&wanted)\ndrop(wanted)\nn = kept.count()\n",
            "use of moved binding `wanted`",
        ),
        (
            "names = [\"ada\", \"bob\"].unwrap()\nmut wanted = copy(names[0]).unwrap()\nkept = iter(&names).filter_value(&wanted)\nwanted = copy(names[1]).unwrap()\nn = kept.count()\n",
            "cannot assign to `wanted` while it is borrowed",
        ),
        (
            "names = [\"ada\", \"bob\"].unwrap()\nmut wanted = copy(names[0]).unwrap()\nfor name in iter(&names).filter_value(&wanted):\n    wanted = copy(names[1]).unwrap()\n",
            "cannot assign to `wanted` while it is borrowed",
        ),
        (
            "mut ys = [1, 2, 1].unwrap()\nfor y in iter(&mut ys).filter_value(&ys[0]):\n    result = checked:\n        *y += 10\n    result.unwrap()\n",
            "while `ys` is exclusively borrowed",
        ),
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(error.contains(expected), "{source}: {error}");
    }
    // Releasing the pipeline ends the loan.
    output(
        r#"
def main() -> Result[(), AllocError | IoError]:
    names = ["ada", "bob"]?
    mut wanted = copy(names[0])?
    print(iter(&names).filter_value(&wanted).count())?
    wanted = copy(names[1])?
    print(wanted)?
    Ok(())
"#,
        "1\nbob\n",
    );
}

#[test]
fn filter_value_requires_a_value_of_the_item_type() {
    for (source, expected) in [
        (
            "xs = [3, 1].unwrap()\nn = iter(&xs).filter_value().count()\n",
            "filter_value() keeps items equal to True, but this pipeline yields &i64",
        ),
        (
            "xs = [3, 1].unwrap()\nn = iter(&xs).filter_value(\"3\").count()\n",
            "filter_value compares &i64 items with a str value; it requires i64 or &i64",
        ),
        (
            "xs = [3, 1].unwrap()\nmut v = 3\nn = iter(&xs).filter_value(&mut v).count()\n",
            "filter_value compares &i64 items with a &mut i64 value; it requires i64 or &i64",
        ),
        (
            "v = 3\nn = iter([3, 1].unwrap()).filter_value(&v).count()\n",
            "filter_value compares i64 items with a &i64 value; it requires i64",
        ),
        (
            "n = iter(range(3)).filter_value(1.0).count()\n",
            "filter_value compares i64 items with a f64 value; it requires i64",
        ),
        (
            "xs = [3, 1].unwrap()\nn = iter(&xs).enumerate().filter_value(3).count()\n",
            "filter_value does not accept pair items",
        ),
        (
            "n = iter(range(3)).filter_value(1, 2).count()\n",
            "filter_value takes at most one value",
        ),
        (
            "n = iter(range(3)).filter_value(item=1).count()\n",
            "filter_value has no parameter named `item`",
        ),
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(error.contains(expected), "{source}: {error}");
    }
}

#[test]
fn filter_value_lowers_to_an_inline_comparison() {
    let source = r#"
def matches(xs: &list[i64], v: i64) -> i64:
    iter(xs).filter_value(v).count()
def main() -> ():
    xs = [1, 2, 1].unwrap()
    print(matches(&xs, 1)).unwrap()
"#;
    let ops = dump_ops(source, "matches");
    let names: Vec<_> = ops
        .lines()
        .map(|line| line.trim().split([' ', '(']).next().unwrap())
        .collect();
    assert!(names.contains(&"Eq"), "{ops}");
    assert!(
        !names
            .iter()
            .any(|name| name.starts_with("Call") && *name != "CallerSite"
                || name.starts_with("Closure")),
        "{ops}"
    );
    output(source, "2\n");
}

fn output(source: &str, expected: &str) {
    let result = support::run(source);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&result.stdout), expected);
}

#[test]
fn fused_range_and_borrowed_list_fold() {
    // Both folds retain infallible callbacks: range(10) squares sum to 120; doubled [1,2,3,4] sums
    // to 20.
    output(
        r#"
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
def even(n: &i64) -> bool:
    *n % NonZero.try_from(2).unwrap() == 0
def square(n: i64) -> i64:
    result = checked:
        n * n
    result.unwrap()
def add(a: i64, b: i64) -> i64:
    result = checked:
        a + b
    result.unwrap()
def main() -> ():
    p = iter(range(10)).filter(even).map(square)
    print(p.fold(0, add)).unwrap()
    values = [1, 2, 3, 4].unwrap()
    total = iter(&values).map(def(n: &i64) -> i64: fixture_multiply(*n, 2).unwrap()).fold(0, add)
    print(total, len(values)).unwrap()
"#,
        "120\n20 4\n",
    );
}

#[test]
fn adapters_preserve_order_and_bounds() {
    output(
        r#"
def main() -> ():
    for n in iter(range(10)).skip(2).take(4).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 1):
        print(n).unwrap()
    print(iter(range(10)).take_while(def(n: &i64) -> bool: *n < 3).count()).unwrap()
    print(iter(range(10)).take(0).count(), iter(range(10)).skip(-1).count()).unwrap()
"#,
        "3\n5\n3\n0 10\n",
    );
}

#[test]
fn pipeline_is_affine() {
    let error = support::check_source(
        r#"
def main() -> ():
    p = iter(range(3))
    print(p.count()).unwrap()
    print(p.count()).unwrap()
"#,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("moved"), "{error}");
}

#[test]
fn source_loan_protects_delayed_consumption() {
    let error = support::check_source(
        r#"
def main() -> ():
    mut values = [1, 2].unwrap()
    p = iter(&values)
    values.append(3).unwrap()
    print(p.count()).unwrap()
"#,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("borrow"), "{error}");
}

#[test]
fn callbacks_and_owned_sources_are_released_on_break_and_drop() {
    // Guard values 1..3 and capture 9 bound mapped additions by 12. Preserve owner/drop order.
    output(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def main() -> ():
    values = [Guard(1), Guard(2), Guard(3)].unwrap()
    capture = Guard(9)
    p = iter(values).map(def [capture](g: Guard) -> i64: fixture_add(g.n, capture.n).unwrap())
    for n in p:
        print(n).unwrap()
        break
    print("after").unwrap()
    unused = iter([Guard(4)].unwrap()).map(def(g: Guard) -> i64: g.n)
    drop(unused)
    print("done").unwrap()
"#,
        "drop 1\n10\ndrop 9\ndrop 2\ndrop 3\nafter\ndrop 4\ndone\n",
    );
}

#[test]
fn terminal_short_circuit_and_empty_reduction() {
    // range(5) bounds the infallible reduce accumulator by 10; preserve Option and empty reduction
    // ABI.
    output(
        r#"
def add(a: i64, b: i64) -> i64:
    result = checked:
        a + b
    result.unwrap()
def main() -> ():
    print(iter(range(5)).reduce(add), iter(range(0)).reduce(add)).unwrap()
    print(iter(range(5)).any(def(n: &i64) -> bool: *n == 2)).unwrap()
    print(iter(range(5)).all(def(n: &i64) -> bool: *n < 3)).unwrap()
    print(iter(range(5)).find(def(n: &i64) -> bool: *n > 2)).unwrap()
    print(iter(range(0)).any(def(n: &i64) -> bool: True), iter(range(0)).all(def(n: &i64) -> bool: False)).unwrap()
"#,
        "Option[i64].Some(10) Option[i64].Nothing\nTrue\nFalse\nOption[i64].Some(3)\nFalse True\n",
    );
}

#[test]
fn captured_mutable_borrow_is_retained_until_consumption() {
    // Only two range(5) items are visited: seen<=2 and doubled item<=8; keep the borrowed callback
    // ABI.
    output(
        r#"
def main() -> ():
    mut seen = 0
    visit = def [&mut seen](n: i64) -> i64:
        result = checked:
            seen += 1
            n * 2
        result.unwrap()
    p = iter(range(5)).map(visit)
    print(p.take(2).count(), seen).unwrap()
"#,
        "2 2\n",
    );
}

#[test]
fn local_type_annotation_and_name_shadowing() {
    output(
        r#"
def main() -> ():
    p: Iter[i64] = iter(range(3))
    print(p.count()).unwrap()
"#,
        "3\n",
    );
    output(
        r#"
def iter(n: i64) -> Result[i64, OverflowError[i64]]:
    Ok(n + 1)
def main() -> ():
    print(iter(3).unwrap()).unwrap()
"#,
        "4\n",
    );
}

#[test]
fn unsupported_placements_are_rejected() {
    for source in [
        "def bad() -> Iter[i64]:\n    iter(range(3))\n",
        "def bad(p: Iter[i64]) -> ():\n    pass\n",
        "def bad() -> Option[Iter[i64]]:\n    Nothing\n",
        "p = iter(range(3))\nprint(&p).unwrap()\n",
        "p = iter(range(3))\nprint(p).unwrap()\n",
        "p = iter(range(3))\nf = (def [p]() -> i64: p.count())\n",
        "p = iter(range(3))\nvalues = [p].unwrap()\n",
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(error.contains("pipeline"), "{source}\n{error}");
    }
}

#[test]
fn empty_and_dropped_pipeline_does_not_call_callbacks_or_advance_generator() {
    output(
        r#"
def numbers() -> Generator[i64]:
    print("advanced").unwrap()
    yield 1
def visit(n: i64) -> i64:
    print("callback").unwrap()
    n
def main() -> ():
    p = iter(numbers()).map(visit)
    drop(p)
    print(iter(numbers()).map(visit).take(0).count()).unwrap()
"#,
        "0\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn non_collecting_terminals_do_not_allocate() {
    // The fixed [1,2,3] fold totals 6 and range(3) reduction totals 3. Keep infallible scalar
    // callbacks.
    output(
        r#"
def add(a: i64, b: i64) -> i64:
    result = checked:
        a + b
    result.unwrap()
def visit(n: i64) -> ():
    pass
def main() -> ():
    values = [1, 2, 3].unwrap()
    print("__test_fail_allocations_after_0__").unwrap()
    print("__test_begin_no_allocations__").unwrap()
    a = iter(&values).map(def(n: &i64) -> i64: *n).fold(0, add)
    b = iter(range(3)).reduce(add)
    c = iter(range(3)).count()
    d = iter(range(3)).any(def(n: &i64) -> bool: *n == 1)
    e = iter(range(3)).all(def(n: &i64) -> bool: *n < 3)
    f = iter(range(3)).find(def(n: &i64) -> bool: *n == 2)
    iter(range(3)).for_each(visit)
    print("__test_end_no_allocations__").unwrap()
    print("__test_restore_allocations__").unwrap()
    print(a, b, c, d, e, f).unwrap()
"#,
        "__test_fail_allocations_after_0__\n__test_begin_no_allocations__\n__test_end_no_allocations__\n__test_restore_allocations__\n6 Option[i64].Some(3) 3 True True Option[i64].Some(2)\n",
    );
}

#[test]
fn fused_range_and_borrowed_list_have_no_adapter_dispatch() {
    // range_total(10) bounds asserted squares by 81; the scalar add is selected explicitly below.
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("pipeline.plenty");
    std::fs::write(&source, r#"
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
def add(a: i64, b: i64) -> i64:
    # IR fixture: inspect the scalar add, not Result-wrapper lowering.
    unchecked:
        a + b
def range_total(n: i64) -> i64:
    iter(range(n)).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 0).map(def(n: i64) -> i64: fixture_multiply(n, n).unwrap()).fold(0, add)
def borrowed_total(values: &list[i64]) -> i64:
    iter(values).map(def(n: &i64) -> i64: *n).fold(0, add)
def main() -> ():
    values = [1, 2, 3].unwrap()
    print(range_total(10), borrowed_total(&values)).unwrap()
"#).unwrap();
    for function in ["range_total", "borrowed_total"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"))
            .args(["--release", "--dump", "clif,asm", "--dump-filter", function])
            .arg(&source)
            .args(["-o", "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let dump = String::from_utf8(output.stdout).unwrap();
        for absent in [
            "call_indirect",
            "plenty_collection_call",
            "plenty_generator_resume",
            "__plenty_fn_add",
        ] {
            assert!(!dump.contains(absent), "{function}: {absent}\n{dump}");
        }
        assert!(dump.contains(&format!("__plenty_fn_{function}")), "{dump}");
    }
}

#[test]
fn converted_range_has_one_fused_frame_and_no_adapter_resume_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("bridge.plenty");
    std::fs::write(
        &source,
        r#"
def even(n: &i64) -> bool:
    # The literal divisor is nonzero for every possible dividend.
    unchecked:
        *n % 2 == 0
def square(n: i64) -> i64:
    # IR fixture: inspect the scalar square in the single resume frame.
    unchecked:
        n * n
def build(stop: i64) -> Generator[i64]:
    iter(range(stop)).filter(even).map(square).generator()
def main() -> ():
    mut values = build(10)
    drop(next(values))
"#,
    )
    .unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"))
        .args([
            "--release",
            "--no-cache",
            "--dump",
            "clif",
            "--dump-filter",
            "__plenty_pipeline_",
        ])
        .arg(&source)
        .args(["-o", "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let dump = String::from_utf8(output.stdout).unwrap();
    assert_eq!(dump.matches("kind=resume").count(), 1, "{dump}");
    assert_eq!(dump.matches("kind=function").count(), 1, "{dump}");
    for absent in [
        "plenty_generator_resume",
        "call_indirect",
        "__plenty_fn_even",
        "__plenty_fn_square",
    ] {
        assert!(!dump.contains(absent), "{absent}\n{dump}");
    }
}

#[test]
fn chain_yields_both_sides_in_order() {
    // The fixed chain sums to 24; keep its infallible callback and serial split-loop behavior.
    output(
        r#"
def add(a: i64, b: i64) -> i64:
    result = checked:
        a + b
    result.unwrap()
def small(n: &i64) -> bool:
    *n < 3
def main() -> Result[(), AllocError | IoError]:
    xs = [1, 2]?
    ys = [3]?
    for x in iter(&xs).chain(&ys):
        print(*x)?
    print(iter(range(3)).chain(range(10, 12)).fold(0, add))?
    for n in iter(range(10)).take_while(small).chain(range(100, 102)).take(4):
        print(n)?
    for n in iter(range(6)).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 1).chain(range(0)):
        print(n)?
    print(iter(range(0)).chain(range(0)).count())?
    Ok(())
"#,
        "1\n2\n3\n24\n0\n1\n2\n100\n1\n3\n5\n0\n",
    );
}

/// A generator second source keeps its pending item initialized on every
/// condition path, as the first source does (issue #920): temporary, named,
/// borrowing, and lent generators, in either position. Breaking or `find`
/// drops the unconsumed generator and its items once; under `--all-features`
/// the allocation-checks runtime also checks the balance at exit.
#[test]
fn chain_accepts_generators_as_either_source() {
    output(
        r#"class Tag:
    name: str
    def __del__(self: &mut Tag) -> ():
        print("drop", self.name).unwrap()

def nums(n: i64) -> Generator[i64]:
    for i in range(n):
        yield i

def words(prefix: str, n: i64) -> Generator[str]:
    for i in range(n):
        yield f"{prefix}{i}".unwrap()

def tags(prefix: str, n: i64) -> Generator[Tag]:
    for i in range(n):
        yield Tag(f"{prefix}{i}".unwrap())

def names(xs: &list[str]) -> Generator[&str]:
    for x in xs:
        yield x

def total(g: &mut Generator[i64]) -> i64:
    mut t = 0
    for v in iter(range(1)).chain(g):
        unchecked:
            t += v
    t

def main() -> Result[(), AllocError | IoError]:
    xs = [1, 2]?
    temporary: list[i64] = iter(xs).chain(nums(3)).collect()?
    print(temporary)?
    g = nums(2)
    h = nums(2)
    both: list[i64] = g.chain(h).collect()?
    print(both)?
    ws: list[str] = words("a", 2).chain(words("b", 2)).collect()?
    print(ws)?
    left = ["x", "y"]?
    right = ["z"]?
    for s in names(&left).chain(names(&right)):
        print(s)?
    mut lent = nums(4)
    print(total(&mut lent))?
    for t in tags("p", 1).chain(tags("q", 3)):
        print("got", t.name)?
        if t.name == "q0":
            break
    found = words("c", 2).chain(words("d", 3)).find(def (s: &str) -> bool: s == "d1")
    print(found)?
    for t in tags("r", 2).chain(tags("s", 2)):
        print("got", t.name)?
        break
    print("end")?
    Ok(())
"#,
        "[1, 2, 0, 1, 2]\n[0, 1, 0, 1]\n[\"a0\", \"a1\", \"b0\", \"b1\"]\nx\ny\nz\n6\n\
         got p0\ndrop p0\ngot q0\ndrop q0\nOption[str].Some(\"d1\")\ngot r0\ndrop r0\nend\n",
    );
    output(
        r#"def nums(n: i64) -> Generator[i64]:
    for i in range(n):
        yield i

def first_three(it: &mut Iter[i64]) -> i64:
    mut n = 0
    for v in it:
        unchecked:
            n += 1
        if n == 3:
            return v
    -1

def main() -> Result[(), AllocError | IoError]:
    xs = [1, 2]?
    mut it = iter(xs).chain(nums(3))
    print(first_three(&mut it))?
    for v in it:
        print("rest", v)?
    mut g = nums(2)
    for v in iter(&mut g).chain(nums(2)):
        print("lent first", v)?
    k: list[i64] = iter(range(2)).chain(nums(3)).take(3).collect()?
    print(k)?
    Ok(())
"#,
        "0\nrest 1\nrest 2\nlent first 0\nlent first 1\nlent first 0\nlent first 1\n[0, 1, 0]\n",
    );
}

#[test]
fn chain_pairs_borrows_and_mutable_references() {
    // The mapped chain is range(3) then range(7,9): asserted successors are at most 9.
    output(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut xs = [1, 2]?
    mut ys = [3]?
    for x in iter(&mut xs).chain(&mut ys):
        *x += 10
    print(xs, ys)?
    names = ["a", "b"]?
    more = ["c"]?
    for i, s in iter(&names).enumerate().chain(iter(&more).enumerate(start=5)):
        print(i, s)?
    for a, b in zip(iter(range(2)).chain(range(7, 9)), iter(&names).chain(&more)):
        print(a, b)?
    counted: list[i64] = iter(range(3)).chain(range(7, 9)).map(def(n: i64) -> i64: fixture_add(n, 1).unwrap()).collect()?
    print(counted)?
    bounded: list[i64] = iter(range(9223372036854775807)).chain(range(10)).take(3).collect()?
    print(bounded)?
    rows = [[1, 2]?, [3]?]?
    firsts: list[i64] = iter(&rows).flat_map(def(r: &list[i64]) -> list[i64]: [r[0]].unwrap()).collect()?
    print(firsts)?
    Ok(())
"#,
        "[11, 12] [13]\n0 a\n1 b\n5 c\n0 a\n1 b\n7 c\n[1, 2, 3, 8, 9]\n[0, 1, 2]\n[1, 3]\n",
    );
}

#[test]
fn chain_requires_the_same_item_type_and_keeps_both_loans() {
    let error = support::check_source(
        r#"
def main() -> ():
    print(iter(range(3)).chain(["a"].unwrap()).count()).unwrap()
"#,
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("chain requires both sides to yield the same item type"),
        "{error}"
    );
    let error = support::check_source(
        r#"
def main() -> ():
    mut xs = [1, 2].unwrap()
    ys = [3].unwrap()
    for x in iter(&ys).chain(&xs):
        xs.append(*x).unwrap()
"#,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("borrow"), "{error}");
}

#[test]
fn flat_map_yields_each_inner_source_in_order() {
    // twice sees n<=20 (including nested calls), and numbers sees n<=4: products are <=200 and
    // <=300.
    output(
        r#"
def twice(n: i64) -> list[i64]:
    result = checked:
        [n, n * 10].unwrap()
    result.unwrap()
def numbers(n: i64) -> Generator[i64]:
    for i in range(n):
        result = checked:
            i * 100
        yield result.unwrap()
def words(n: i64) -> list[str]:
    mut out = list[str]().unwrap()
    for i in range(n):
        out.append(f"w{n}.{i}".unwrap()).unwrap()
    out
def main() -> Result[(), AllocError | IoError]:
    for n in iter(range(3)).flat_map(twice):
        print(n)?
    for n in iter(range(4)).flat_map(def(n: i64) -> range[i64]: range(n)).take(4):
        print(n)?
    print(iter(range(4)).flat_map(numbers).count())?
    print(iter(range(5)).filter(def(n: &i64) -> bool: *n % NonZero.try_from(2).unwrap() == 0).flat_map(words).count())?
    for i, s in enumerate(iter(range(3)).flat_map(words).chain(["end"]?)):
        print(i, s)?
    for a, b in zip(iter(range(3)).flat_map(twice), iter(range(2)).flat_map(twice).skip(1)):
        print(a, b)?
    print(iter(range(10)).take(2).flat_map(twice).flat_map(twice).count())?
    print(iter(range(5)).flat_map(numbers).find(def(n: &i64) -> bool: *n == 200))?
    Ok(())
"#,
        "0\n0\n1\n10\n2\n20\n0\n0\n1\n0\n6\n6\n0 w1.0\n1 w2.0\n2 w2.1\n3 end\n0 0\n0 1\n1 10\n8\nOption[i64].Some(200)\n",
    );
}

#[test]
fn flat_map_releases_inner_sources_on_exhaustion_break_and_drop() {
    // guards sees n=1..3 and i=0..1: encoded labels are 10..31. Keep the owned flat-map source ABI.
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def guards(n: i64) -> list[Guard]:
    mut out = list[Guard]().unwrap()
    for i in range(2):
        result = checked:
            n * 10 + i
        out.append(Guard(result.unwrap())).unwrap()
    out
def main() -> ():
    for g in iter(range(1, 4)).flat_map(guards):
        print("got", g.n).unwrap()
        if g.n == 20:
            break
    print("after").unwrap()
    p = iter(range(1, 3)).flat_map(guards)
    drop(p)
    print(iter(range(1, 3)).flat_map(guards).take(1).count()).unwrap()
    print("done").unwrap()
"#,
        "got 10\ndrop 10\ngot 11\ndrop 11\ngot 20\ndrop 20\ndrop 21\nafter\ndrop 10\ndrop 11\n1\ndone\n",
    );
}

#[test]
fn flat_map_callbacks_must_return_owned_sources() {
    for source in [
        "def main() -> ():\n    print(iter(range(3)).flat_map(def(n: i64) -> i64: n).count()).unwrap()\n",
        "def main() -> ():\n    print(iter(range(3)).flat_map(def(n: i64) -> Result[list[i64], AllocError]: [n]).count()).unwrap()\n",
        "def same(row: &list[i64]) -> &list[i64]:\n    row\ndef main() -> ():\n    xs = [[1].unwrap()].unwrap()\n    print(iter(&xs).flat_map(same).count()).unwrap()\n",
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(
            error.contains("flat_map callbacks must return an owned"),
            "{source}\n{error}"
        );
    }
}

#[test]
fn chain_and_flat_map_convert_to_generators() {
    output(
        r#"
def twice(n: i64) -> list[i64]:
    [n, n].unwrap()
def build(n: i64) -> Generator[i64]:
    iter(range(n)).flat_map(twice).chain(range(50, 52)).generator()
def main() -> Result[(), AllocError | IoError]:
    for n in build(2):
        print(n)?
    mut partial = build(3)
    print(next(partial))?
    drop(partial)
    Ok(())
"#,
        "0\n0\n1\n1\n50\n51\nOption[i64].Some(0)\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn chain_and_flat_map_terminals_do_not_allocate() {
    // The fixed borrowed chain sums to 10; flattened range(4) sums to 4. Keep infallible fold ABI.
    output(
        r#"
def add(a: i64, b: i64) -> i64:
    result = checked:
        a + b
    result.unwrap()
def main() -> ():
    values = [1, 2, 3].unwrap()
    more = [4].unwrap()
    print("__test_fail_allocations_after_0__").unwrap()
    print("__test_begin_no_allocations__").unwrap()
    a = iter(&values).chain(&more).map(def(n: &i64) -> i64: *n).fold(0, add)
    b = iter(range(4)).flat_map(def(n: i64) -> range[i64]: range(n)).fold(0, add)
    c = iter(range(3)).chain(range(5)).any(def(n: &i64) -> bool: *n == 4)
    print("__test_end_no_allocations__").unwrap()
    print("__test_restore_allocations__").unwrap()
    print(a, b, c).unwrap()
"#,
        "__test_fail_allocations_after_0__\n__test_begin_no_allocations__\n__test_end_no_allocations__\n__test_restore_allocations__\n10 4 True\n",
    );
}

#[test]
fn chain_and_flat_map_have_no_adapter_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("compose.plenty");
    std::fs::write(
        &source,
        r#"
def add(a: i64, b: i64) -> i64:
    # IR fixture: inspect the scalar add, not Result-wrapper lowering.
    unchecked:
        a + b
def spread(n: i64) -> range[i64]:
    range(n)
def chained(values: &list[i64], n: i64) -> i64:
    iter(values).map(def(v: &i64) -> i64: *v).chain(range(n)).fold(0, add)
def flattened(n: i64) -> i64:
    iter(range(n)).flat_map(spread).fold(0, add)
def main() -> ():
    values = [1, 2, 3].unwrap()
    print(chained(&values, 4), flattened(5)).unwrap()
"#,
    )
    .unwrap();
    for function in ["chained", "flattened"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"))
            .args(["--release", "--dump", "clif,asm", "--dump-filter", function])
            .arg(&source)
            .args(["-o", "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let dump = String::from_utf8(output.stdout).unwrap();
        for absent in [
            "call_indirect",
            "plenty_collection_call",
            "plenty_generator_resume",
            "__plenty_fn_add",
        ] {
            assert!(!dump.contains(absent), "{function}: {absent}\n{dump}");
        }
    }
}

#[test]
fn chain_terminals_split_per_side_and_keep_early_exits() {
    // All chains are fixed: the largest encoded item is 306 and largest sum 612. Keep reduce/fold
    // scalar ABI.
    // A terminal runs one loop per chain side; an early exit in the first
    // loop must skip the second.
    output(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
def add(a: i64, b: i64) -> i64:
    result = checked:
        a + b
    result.unwrap()
def small(n: &i64) -> bool:
    *n < 3
def check(n: i64) -> Result[(), str]:
    if n == 11:
        return Err("eleven")
    Ok(())
def main() -> Result[(), AllocError | IoError]:
    print(iter(range(5)).chain(range(10, 15)).any(def(n: &i64) -> bool: *n == 2))?
    print(iter(range(5)).chain(range(10, 15)).any(def(n: &i64) -> bool: *n == 12))?
    print(iter(range(5)).chain(range(10, 15)).all(def(n: &i64) -> bool: *n < 12))?
    print(iter(range(5)).chain(range(10, 15)).find(def(n: &i64) -> bool: *n > 3))?
    print(iter(range(5)).chain(range(10, 15)).find(def(n: &i64) -> bool: *n > 13))?
    print(iter(range(10)).take_while(small).chain(range(100, 103)).fold(0, add))?
    print(iter(range(3)).chain(range(10, 13)).take(4).fold(0, add))?
    print(iter(range(3)).chain(range(10, 13)).take(2).count())?
    print(iter(range(2)).chain(range(5, 7)).chain(range(20, 22)).fold(0, add))?
    print(iter(range(2)).chain(range(5, 7)).enumerate().map(def(i: i64, n: i64) -> i64: fixture_add(fixture_multiply(i, 100).unwrap(), n).unwrap()).fold(0, add))?
    words = ["a", "bb"]?
    more = ["ccc"]?
    print(iter(words).chain(more).map(def(s: str) -> i64: s.byte_len()).fold(0, add))?
    print(iter(range(3)).chain(range(10, 13)).try_for_each(check).is_err())?
    print(iter(range(3)).chain(range(10, 13)).reduce(add))?
    print(iter(range(0)).chain(range(0)).reduce(add))?
    Ok(())
"#,
        "True\nTrue\nFalse\nOption[i64].Some(4)\nOption[i64].Some(14)\n306\n13\n2\n53\n612\n6\nTrue\nOption[i64].Some(36)\nOption[i64].Nothing\n",
    );
}

#[test]
fn spliced_closure_literals_keep_call_semantics() {
    // Captured scales are 3 or 10 with n<=2; totals<=9 and mapped values<=20. Keep spliced callback
    // ABI.
    output(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
def show(tag: str, n: i64) -> i64:
    print(tag, n).unwrap()
    n
def main() -> Result[(), AllocError | IoError]:
    mut k = 3
    scaled = iter(range(3)).map(def [k](n: i64) -> i64: fixture_multiply(n, k).unwrap())
    k = 10
    print(scaled.fold(0, def(a: i64, b: i64) -> i64: fixture_add(a, b).unwrap()), k)?
    picked: list[i64] = iter(range(4)).filter(def(n: &i64) -> bool: show("test", *n) % NonZero.try_from(2).unwrap() == 0).map(def(n: i64) -> i64: fixture_multiply(show("map", n), 10).unwrap()).collect()?
    print(picked)?
    seen: list[i64] = []?
    kept: list[i64] = iter(range(5)).filter(def [mut seen](n: &i64) -> bool: seen.append(*n).is_ok() and len(seen) % NonZero.try_from(2).unwrap() == 0).collect()?
    print(kept)?
    words = ["a", "bb"]?
    sizes: list[i64] = iter(range(2)).map(def [&words](i: i64) -> i64: len(words[i])).collect()?
    print(sizes, len(words))?
    print(iter(range(10)).find(def(n: &i64) -> bool: show("find", *n) > 1))?
    print(iter(range(10)).take_while(def(n: &i64) -> bool: show("while", *n) < 2).count())?
    nested: list[i64] = iter(range(3)).flat_map(def [k](n: i64) -> list[i64]: [n, fixture_multiply(n, k).unwrap()].unwrap()).collect()?
    print(nested)?
    Ok(())
"#,
        "9 10\ntest 0\nmap 0\ntest 1\ntest 2\nmap 2\ntest 3\n[0, 20]\n[1, 3]\n[1, 2] 2\nfind 0\nfind 1\nfind 2\nOption[i64].Some(2)\nwhile 0\nwhile 1\nwhile 2\n2\n[0, 0, 1, 10, 2, 20]\n",
    );
}

#[test]
fn spliced_closure_literals_keep_borrow_and_capture_diagnostics() {
    for (source, expected) in [
        (
            "mut xs = [1, 2].unwrap()\np = iter(range(2)).map(def [&xs](i: i64) -> i64: xs[i])\nxs[0] = 5\nprint(p.count()).unwrap()\n",
            "cannot modify or exclusively borrow `xs[0]` while `xs` is borrowed",
        ),
        (
            "def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:\n    Ok(a + b)\nn = 2\nprint(iter(range(3)).map(def(x: i64) -> i64: fixture_add(x, n).unwrap()).count()).unwrap()\n",
            "anonymous functions cannot capture `n`",
        ),
        (
            "xs = [1].unwrap()\nprint(iter(range(2)).map(def [xs](i: i64) -> list[i64]: xs).count()).unwrap()\n",
            "cannot move out of a closure capture",
        ),
        (
            "def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:\n    Ok(a + b)\ns = [1].unwrap()\np = iter(range(2)).map(def [s](i: i64) -> i64: fixture_add(len(s), i).unwrap())\nprint(len(s)).unwrap()\nprint(p.count()).unwrap()\n",
            "use of moved binding `s`",
        ),
    ] {
        let error = support::check_source(source).map_or_else(
            |error| error.to_string(),
            |()| format!("accepted:\n{source}"),
        );
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

/// Owned captures move into the plan and are dropped with it, after an early
/// exit and after each failed allocation; the runtime checks the balance.
#[cfg(feature = "runtime-checks")]
#[test]
fn spliced_owned_captures_are_released_on_early_exit_and_allocation_failure() {
    support::assert_visible_stdout(
        r#"
tags = [7, 8].unwrap()
print(iter(range(10)).any(def [tags](n: &i64) -> bool: *n == len(tags))).unwrap()
"#,
        "True",
    );
    for budget in 0..=8 {
        let source = format!(
            r#"
tags = [7, 8].unwrap()
print("__test_fail_allocations_after_{budget}__").unwrap()
result: Result[list[list[i64]], AllocError] = iter(range(3)).map(def [tags](n: i64) -> Result[list[i64], AllocError]: [n, tags[0]]).try_collect()
print("__test_restore_allocations__").unwrap()
match result:
    case Ok(values):
        print(len(values), values[2][1]).unwrap()
    case Err(_):
        print("allocation failed").unwrap()
"#
        );
        support::assert_visible_stdout(
            &source,
            if budget == 8 {
                "3 7"
            } else {
                "allocation failed"
            },
        );
    }
}

fn dump_ops(source: &str, function: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pipeline.plenty");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"))
        .args(["--dump", "ops", "--dump-filter", function])
        .arg(&path)
        .args(["-o", "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn closure_literals_in_a_chain_lower_into_the_fused_loop() {
    // scaled([1,2,3],2) yields <=6 and sums to 10; stored(2,3) multiplies at most 1*3. Preserve
    // splicing oracles.
    let source = r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
def scaled(values: &list[i64], k: i64) -> i64:
    iter(values).map(def [k](n: &i64) -> i64: fixture_multiply(*n, k).unwrap()).filter(def(n: &i64) -> bool: *n > 2).fold(0, def(a: i64, b: i64) -> i64: fixture_add(a, b).unwrap())
def reductions(n: i64) -> bool:
    iter(range(n)).any(def(x: &i64) -> bool: *x == 7) and iter(range(n)).all(def(x: &i64) -> bool: *x < 9) and iter(range(n)).take_while(def(x: &i64) -> bool: *x < 3).find(def(x: &i64) -> bool: *x > 1).is_some()
def visit(n: i64) -> ():
    iter(range(n)).for_each(def(x: i64) -> (): print(x).unwrap())
def nested(n: i64) -> i64:
    iter(range(n)).flat_map(def(x: i64) -> list[i64]: [x, x].unwrap()).count()
def stored(n: i64, k: i64) -> i64:
    f = def [k](x: i64) -> i64:
        result = checked:
            x * k
        result.unwrap()
    iter(range(n)).map(f).count()
def fallible(n: i64) -> Result[i64, AllocError | OverflowError[i64]]:
    iter(range(n)).try_fold(0, def(a: i64, x: i64) -> Result[i64, AllocError | OverflowError[i64]]: Ok(a + len([x]?)))
def main() -> ():
    values = [1, 2, 3].unwrap()
    print(scaled(&values, 2), reductions(10), nested(2)).unwrap()
    visit(1)
    print(stored(2, 3), fallible(2).unwrap()).unwrap()
"#;
    for function in ["scaled", "reductions", "visit", "nested"] {
        let ops = dump_ops(source, function);
        for absent in ["ClosureNew", "ClosureCall", "__plenty_closure"] {
            assert!(!ops.contains(absent), "{function}: {absent}\n{ops}");
        }
    }
    // A closure held in a local and a body with `?` keep the call.
    for function in ["stored", "fallible"] {
        let ops = dump_ops(source, function);
        assert!(ops.contains("ClosureCall"), "{function}\n{ops}");
    }
}

#[test]
fn comprehensions_lower_to_the_same_ops_as_pipelines() {
    // Both equivalent sources receive n=10: twice produces 0..18. Keep the same infallible mapping
    // in each.
    let source = r#"
def keep(x: &i64) -> bool:
    *x % NonZero.try_from(3).unwrap() != 0
def twice(x: i64) -> i64:
    result = checked:
        x * 2
    result.unwrap()
def comprehension(n: i64) -> Result[list[i64], AllocError]:
    [twice(x) for x in range(n) if keep(&x)]
def pipeline(n: i64) -> Result[list[i64], AllocError]:
    iter(range(n)).filter(keep).map(twice).collect()
def main() -> ():
    print(comprehension(10).unwrap(), pipeline(10).unwrap()).unwrap()
"#;
    // Source positions and loan bookkeeping differ by construction.
    let normalized = |function| {
        dump_ops(source, function)
            .lines()
            .skip_while(|line| !line.starts_with("local "))
            .filter(|line| {
                let op = line.trim_start();
                let name = op.split([' ', '(']).next().unwrap();
                !["Site", "CallerSite", "Access", "Loan", "UseLoan", "EndLoan"].contains(&name)
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(normalized("comprehension"), normalized("pipeline"));
    output(source, "[2, 4, 8, 10, 14, 16] [2, 4, 8, 10, 14, 16]\n");
}

#[test]
fn sum_min_and_max_reduce_numbers_and_text() {
    // numbers(5) bounds 10-n to 6..10; range(3) bounds the asserted u8 sum to 3.
    output(
        r#"
def fixture_subtract(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a - b)
def numbers(n: i64) -> Generator[i64]:
    for i in range(n):
        yield i
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut xs = [3, -1, 7, -1]?
    print(iter(&xs).sum()?, iter(&xs).min(), iter(&mut xs).max())?
    print(iter(range(0)).sum()?, iter(range(0)).min(), iter(range(0)).max())?
    print(numbers(5).sum()?, numbers(5).map(def(n: i64) -> i64: fixture_subtract(10, n).unwrap()).min())?
    print(iter(&xs).chain(&xs).sum()?, iter(range(10)).filter(def(n: &i64) -> bool: *n % NonZero.try_from(3).unwrap() == 0).sum()?)?
    small: u8 = iter(range(3)).map(def(n: i64) -> u8: u8(n)).sum().unwrap()
    halves = iter(range(3)).map(def(n: i64) -> f32: f32(n) / 2.0).sum()
    print(small, halves, iter(range(0)).map(def(n: i64) -> f64: f64(n)).sum())?
    names = ["bob", "ada", "cy"]?
    print(iter(&names).min(), iter(names).max())?
    scores = {"a": 3, "b": 9}?
    print(iter(scores.items()).map(def(k: &str, v: &i64) -> i64: *v).max())?
    p = iter(range(4)).skip(1)
    print(p.sum()?)?
    Ok(())
"#,
        "8 Option[i64].Some(-1) Option[i64].Some(7)\n0 Option[i64].Nothing Option[i64].Nothing\n10 Option[i64].Some(6)\n16 18\n3 1.5 0.0\nOption[str].Some(\"ada\") Option[str].Some(\"cy\")\nOption[i64].Some(9)\n6\n",
    );
}

#[test]
fn float_min_and_max_follow_ieee_minimum_and_maximum() {
    // -0.0 orders below 0.0 in either order. The sign of a NaN result shows
    // that the first NaN item is kept, as `extremum_replaces` documents.
    output(
        r#"
import std.math as math
def sign(x: Option[f64]) -> f64:
    match x:
        case Some(v):
            math.copysign(1.0, v)
        case Nothing:
            0.0
def main() -> Result[(), AllocError | IoError]:
    neg = math.copysign(f64.NAN, -1.0)
    cases = [
        [0.0, -0.0]?, [-0.0, 0.0]?, [2.0, 1.0, 1.0]?,
        [neg, 2.0, f64.NAN]?, [2.0, f64.NAN, neg, 1.0]?, [2.0, 1.0, neg]?,
    ]?
    for values in &cases:
        low = iter(values).min()
        high = iter(values).max()
        print(low, sign(low), high, sign(high))?
    zeros = [0.0, -0.0]?
    print(iter(&zeros).map(def(z: &f64) -> f32: f32(*z)).min())?
    Ok(())
"#,
        concat!(
            "Option[f64].Some(-0.0) -1.0 Option[f64].Some(0.0) 1.0\n",
            "Option[f64].Some(-0.0) -1.0 Option[f64].Some(0.0) 1.0\n",
            "Option[f64].Some(1.0) 1.0 Option[f64].Some(2.0) 1.0\n",
            "Option[f64].Some(NaN) -1.0 Option[f64].Some(NaN) -1.0\n",
            "Option[f64].Some(NaN) 1.0 Option[f64].Some(NaN) 1.0\n",
            "Option[f64].Some(NaN) -1.0 Option[f64].Some(NaN) -1.0\n",
            "Option[f32].Some(-0.0)\n",
        ),
    );
}

#[test]
fn float_min_and_max_consume_every_item_after_nan() {
    output(
        r#"
def noisy(values: list[f64]) -> Generator[f64]:
    for v in values:
        print("item", v).unwrap()
        yield v
def main() -> Result[(), AllocError | IoError]:
    print(noisy([2.0, f64.NAN, 1.0]?).min())?
    Ok(())
"#,
        "item 2.0\nitem NaN\nitem 1.0\nOption[f64].Some(NaN)\n",
    );
}

#[test]
fn min_and_max_agree_with_std_math() {
    output(
        r#"
import std.math as math
# Same value, including the sign of a zero; any NaN matches any NaN.
def same(a: Option[f64], b: Option[f64]) -> bool:
    match a:
        case Some(x):
            match b:
                case Some(y):
                    if math.isnan(x) or math.isnan(y):
                        return math.isnan(x) and math.isnan(y)
                    x == y and math.copysign(1.0, x) == math.copysign(1.0, y)
                case Nothing:
                    False
        case Nothing:
            b.is_none()
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    neg = math.copysign(f64.NAN, -1.0)
    cases = [
        list[f64]()?, [1.5]?, [0.0, -0.0]?, [-0.0, 0.0]?, [3.0, 1.0, 1.0, 3.0]?,
        [neg, 2.0, f64.NAN]?, [2.0, f64.NAN, neg]?, [2.0, 1.0, neg]?,
        [f64.INF, -f64.INF, 0.0]?,
    ]?
    mut differences = 0
    for values in &cases:
        if not same(iter(values).min(), math.min_all(values)):
            differences += 1
        if not same(iter(values).max(), math.max_all(values)):
            differences += 1
        if len(values) == 2:
            if not same(iter(values).min(), Some(math.min(values[0], values[1]))):
                differences += 1
            if not same(iter(values).max(), Some(math.max(values[0], values[1]))):
                differences += 1
    ints = [4, -2, 9, -2]?
    names = ["bob", "ada", "cy", "ada"]?
    print(differences, iter(&ints).min() == math.min_all(&ints), iter(&ints).max() == math.max_all(&ints))?
    print(iter(&names).min() == math.min_all(&names), iter(&names).max() == math.max_all(&names))?
    Ok(())
"#,
        "0 True True\nTrue True\n",
    );
}

#[test]
fn integer_sum_reports_the_first_precise_overflow_in_both_modes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("sum.plenty");
    std::fs::write(
        &source,
        r#"
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    values = [i64.MAX, 1, -1]?
    print(iter(range(0)).sum()?)?
    print(iter([i64.MAX]?).sum()?)?
    print(iter(&values).sum()?)?
    Ok(())
"#,
    )
    .unwrap();
    for optimize in [false, true] {
        let executable = dir.path().join("program");
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_plenty"));
        if !optimize {
            command.arg("--fast-compile");
        }
        let compiled = command
            .args(["--no-cache", "--compile"])
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(compiled.status.success(), "{compiled:?}");
        let result = std::process::Command::new(&executable).output().unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert_eq!(result.stdout, b"0\n9223372036854775807\n");
        assert_eq!(
            String::from_utf8_lossy(&result.stderr),
            "error: main returned OverflowError[i64](wrapped=-9223372036854775808)\n"
        );
    }
}

#[test]
fn sum_min_and_max_reject_unsupported_items() {
    for (source, message) in [
        (
            "print(iter([\"a\"].unwrap()).sum()).unwrap()",
            "sum requires numeric items, found str",
        ),
        (
            "print(iter([True].unwrap()).min()).unwrap()",
            "min requires numeric or str items, found bool",
        ),
        (
            "print(iter(enumerate(range(3))).max()).unwrap()",
            "max requires numeric or str items, found tuple[i64, i64]",
        ),
        (
            "xs = [[1].unwrap()].unwrap()\nprint(iter(&xs).min()).unwrap()",
            "found &list[i64]",
        ),
        (
            "print(iter(range(3)).sum(1, 2)).unwrap()",
            "sum takes at most one start",
        ),
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(error.contains(message), "{source}: {error}");
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn sum_min_and_max_do_not_allocate() {
    // range(10) bounds doubles by 18 and integer sum by 45; handling Results must allocate nothing.
    support::assert_visible_stdout(
        r#"
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
values = [2.5, 1.0].unwrap()
names = ["bob", "ada"].unwrap()
print("__test_fail_allocations_after_0__").unwrap()
print("__test_begin_no_allocations__").unwrap()
a = iter(range(10)).sum().unwrap()
b = iter(&values).min()
c = iter(&names).max()
d = iter(range(10)).map(def(n: i64) -> i64: fixture_multiply(n, 2).unwrap()).max()
print("__test_end_no_allocations__").unwrap()
print("__test_restore_allocations__").unwrap()
print(a, b, c, d).unwrap()
"#,
        "45 Option[f64].Some(1.0) Option[str].Some(\"bob\") Option[i64].Some(18)",
    );
}

#[test]
fn next_resumes_pipelines_in_their_creating_scope() {
    // Fixed dictionary values <=3 bound doubles by 6; enumerated names bound i+len(s) by 4.
    output(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    xs = ["a", "bb", "", "ccc", "dd"]?
    mut p = iter(xs).filter(def(s: &str) -> bool: s != "").map(def(s: &str) -> i64: len(s))
    print(next(p))?
    print(next(&mut p))?
    print(p.sum()?)?
    mut c = iter(range(2)).chain(range(10, 13))
    print(next(c))?
    print(next(c))?
    print(next(c))?
    print(c.count())?
    mut e = iter(range(3)).enumerate()
    print(next(e))?
    for i, x in e:
        print(i + x)?
    d: dict[i64, i64] = {1: 10, 2: 20, 3: 30}?
    mut k = iter(d.keys()).map(def(x: &i64) -> i64: fixture_multiply(*x, 2).unwrap())
    print(next(k))?
    rest: list[i64] = k.collect()?
    print(rest)?
    mut f = iter(range(3)).flat_map(def(x: i64) -> list[i64]: [x, x].unwrap())
    print(next(f))?
    mut n = 0
    while True:
        match next(f):
            case Some(v):
                n += v
            case Nothing:
                break
    print(n, next(f))?
    names = ["ada", "bob", "ada"]?
    mut v = iter(&names).filter_value("ada").enumerate().map(def(i: i64, s: &str) -> i64: fixture_add(i, len(s)).unwrap())
    print(next(v))?
    print(v.count())?
    Ok(())
"#,
        "Option[i64].Some(1)\nOption[i64].Some(2)\n5\n\
Option[i64].Some(0)\nOption[i64].Some(1)\nOption[i64].Some(10)\n2\n\
Option[tuple[i64, i64]].Some((0, 0))\n2\n4\n\
Option[i64].Some(2)\n[4, 6]\n\
Option[i64].Some(0)\n6 Option[i64].Nothing\n\
Option[i64].Some(3)\n1\n",
    );
}

#[test]
fn take_while_and_zip_stay_empty_after_next_returns_nothing() {
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()
def small(g: &Guard) -> bool:
    g.n < 2
def main() -> ():
    values = [Guard(0), Guard(1), Guard(2), Guard(3)].unwrap()
    mut p = iter(values).take_while(small)
    print(next(p).is_some()).unwrap()
    print(next(p).is_some()).unwrap()
    print("third").unwrap()
    print(next(p).is_some()).unwrap()
    print(next(p).is_some()).unwrap()
    others = [Guard(10), Guard(11)].unwrap()
    mut z = iter(others).zip(range(1))
    print(next(z).is_some()).unwrap()
    print(next(z).is_some()).unwrap()
    print(next(z).is_some()).unwrap()
    mut q = iter(range(10)).take_while(def(x: &i64) -> bool: *x < 2)
    print(next(q), next(q), next(q), q.count()).unwrap()
    mut r = iter(zip(range(5), range(1)))
    print(next(r), next(r), r.count()).unwrap()
    print("end").unwrap()
"#,
        "True\ndrop 0\nTrue\ndrop 1\nthird\ndrop 2\nFalse\nFalse\n\
True\ndrop 10\nFalse\ndrop 11\nFalse\n\
Option[i64].Some(0) Option[i64].Some(1) Option[i64].Nothing 0\n\
Option[tuple[i64, i64]].Some((0, 0)) Option[tuple[i64, i64]].Nothing 0\n\
end\ndrop 3\n",
    );
}

/// `next` on a `&mut` pipeline returns `Option[&mut T]`, whose payload
/// borrows the holder exclusively, as any such holder does (issue #901).
#[test]
fn next_payload_on_a_mutable_reference_pipeline_borrows_its_holder() {
    for program in [
        r#"def main() -> Result[(), AllocError | IoError]:
    mut xs = [1, 2]?
    mut p = iter(&mut xs)
    x = next(p)
    match x:
        case Some(i):
            print(x)?
            *i = 5
        case Nothing:
            pass
    Ok(())
"#,
        r#"def main() -> Result[(), AllocError | IoError]:
    mut xs = [1, 2]?
    mut p = iter(&mut xs).take(1)
    x = next(p)
    match x:
        case Some(i):
            print(x)?
            *i = 5
        case Nothing:
            pass
    Ok(())
"#,
    ] {
        let error = support::check_error(program);
        assert!(
            error.contains("cannot read `xs` (through `x`) while it is exclusively borrowed"),
            "{error}"
        );
    }
    // Reading the holder after the payload's last use, or once it is replaced
    // on a later iteration, stays accepted.
    assert_eq!(
        support::run_stdout(
            r#"def main() -> Result[(), AllocError | IoError]:
    mut xs = [1, 2]?
    mut p = iter(&mut xs)
    x = next(p)
    match x:
        case Some(i):
            *i = 5
            print(x)?
        case Nothing:
            pass
    print(x)?
    mut y = next(p)
    while True:
        match y:
            case Some(i):
                *i = 9
            case Nothing:
                break
        print(y)?
        y = next(p)
    print(xs)?
    Ok(())
"#
        ),
        "Option[&mut i64].Some(5)\nOption[&mut i64].Some(5)\nOption[&mut i64].Some(9)\n[5, 9]\n",
    );
}

#[test]
fn next_rejects_immutable_consumed_and_nested_reference_pipelines() {
    let immutable = support::check_error(
        r#"
def main() -> ():
    p = iter(range(3))
    drop(next(p))
"#,
    );
    assert!(
        immutable.contains("next requires a mutable pipeline binding"),
        "{immutable}"
    );
    let consumed = support::check_error(
        r#"
def main() -> ():
    mut p = iter(range(3))
    drop(p.count())
    drop(next(p))
"#,
    );
    assert!(consumed.contains("use of moved binding `p`"), "{consumed}");
    let reference = support::check_error(
        r#"
def main() -> ():
    xs = [1, 2].unwrap()
    mut p = iter(&xs).enumerate()
    drop(next(p))
"#,
    );
    assert!(
        reference.contains("next returns `Option[&T]` only for an item that is itself a reference"),
        "{reference}"
    );
    assert!(
        reference.contains("map to an owned value first, or unpack a pair in a `for` loop"),
        "{reference}"
    );
    let conflict = support::check_error(
        r#"
def main() -> ():
    mut xs = [1, 2].unwrap()
    mut p = iter(&xs).map(def(n: &i64) -> i64: *n)
    drop(next(p))
    xs.append(3).unwrap()
    drop(next(p))
"#,
    );
    assert!(conflict.contains("borrow"), "{conflict}");
}

#[cfg(feature = "runtime-checks")]
#[test]
fn next_on_reference_pipelines_returns_borrowed_options() {
    // Issue #872: the option borrows the pipeline's source, not the pipeline.
    output(
        r#"
def head(names: &list[str]) -> Option[&str]:
    mut p = iter(names).filter(def(s: &str) -> bool: len(s) > 1)
    next(p)
def lent_length(p: &mut Iter[&str]) -> i64:
    match next(p):
        case Some(s):
            len(s)
        case Nothing:
            0
def main() -> Result[(), AllocError | IoError]:
    mut names = ["a", "bb", "ccc"]?
    mut p = iter(&names)
    first = next(p)
    second = next(p)
    print(first, second)?
    print(lent_length(&mut p))?
    print(next(p))?
    drop(p)
    print(first)?
    print(head(&names))?
    names.append("dddd")?
    mut q = iter(&mut names)
    match next(q):
        case Some(s):
            *s = "z"
        case Nothing:
            pass
    match next(q):
        case Some(s):
            *s = "y"
        case Nothing:
            pass
    drop(q)
    print(names)?
    Ok(())
"#,
        "Option[&str].Some(\"a\") Option[&str].Some(\"bb\")\n3\nOption[&str].Nothing\n\
         Option[&str].Some(\"a\")\nOption[&str].Some(\"bb\")\n[\"z\", \"y\", \"ccc\", \"dddd\"]\n",
    );
    for (source, expected) in [
        (
            "def main() -> Result[(), AllocError | IoError]:\n    mut names = [\"a\"]?\n    mut p = iter(&names)\n    first = next(p)\n    names.append(\"b\")?\n    print(first)?\n    Ok(())\n",
            "cannot modify or exclusively borrow `names` while it is borrowed",
        ),
        (
            "def main() -> Result[(), AllocError | IoError]:\n    mut xs = [1, 2]?\n    mut p = iter(&mut xs)\n    a = next(p)\n    b = next(p)\n    print(a)?\n    drop(b)\n    Ok(())\n",
            "while it is exclusively borrowed",
        ),
        (
            "def first(p: &mut Iter[&str]) -> Option[&str]:\n    next(p)\ndef main() -> Result[(), AllocError]:\n    names = [\"a\"]?\n    mut p = iter(&names)\n    drop(first(&mut p))\n    Ok(())\n",
            "an item of a lent pipeline cannot be returned",
        ),
    ] {
        let error = support::check_source(source).expect_err(source).to_string();
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn find_on_reference_pipelines_returns_borrowed_options() {
    output(
        r#"
class Item:
    name: str
    tags: list[str]

def find_name(names: &list[str], min_len: i64) -> Option[&str]:
    iter(names).find(def[min_len](s: &str) -> bool: len(s) >= min_len)

def find_item(items: &list[Item], target: &str) -> Option[&Item]:
    want = *target
    iter(items).find(def[want](item: &Item) -> bool: item.name == want)

def find_item_mut(items: &mut list[Item], target: &str) -> Option[&mut Item]:
    want = *target
    iter(items).find(def[want](item: &Item) -> bool: item.name == want)

def lent_find_len(p: &mut Iter[&str]) -> i64:
    match p.find(def(s: &str) -> bool: len(s) > 2):
        case Some(s):
            len(s)
        case Nothing:
            0

def main() -> Result[(), AllocError | IoError]:
    mut names = ["a", "bb", "ccc", "dddd"]?
    print(find_name(&names, 2))?
    print(find_name(&names, 9))?
    mut p = iter(&names)
    drop(next(p))
    found = p.find(def(s: &str) -> bool: len(s) >= 2)
    print(found)?
    mut q = iter(&names)
    print(lent_find_len(&mut q))?
    extra = ["eeeee"]?
    chained = iter(&names).chain(&extra).find(def(s: &str) -> bool: len(s) == 5)
    print(chained)?
    names.append("ffff")?

    mut items = [Item("ada", ["x"]?), Item("bob", ["y", "z"]?)]?
    match find_item(&items, "bob"):
        case Some(item):
            print(item.name, item.tags)?
        case Nothing:
            print("missing")?
    match find_item_mut(&mut items, "ada"):
        case Some(item):
            item.tags.append("w")?
        case Nothing:
            pass
    print(items[0].tags)?
    Ok(())
"#,
        "Option[&str].Some(\"bb\")\nOption[&str].Nothing\nOption[&str].Some(\"bb\")\n3\n\
         Option[&str].Some(\"eeeee\")\nbob [\"y\", \"z\"]\n[\"x\", \"w\"]\n",
    );
    for (source, expected) in [
        (
            "def main() -> Result[(), AllocError | IoError]:\n    mut names = [\"a\", \"bb\"]?\n    found = iter(&names).find(def(s: &str) -> bool: len(s) == 2)\n    names.append(\"c\")?\n    print(found)?\n    Ok(())\n",
            "cannot modify or exclusively borrow `names` while it is borrowed",
        ),
        (
            "def main() -> Result[(), AllocError | IoError]:\n    mut xs = [1, 2]?\n    found = iter(&mut xs).find(def(n: &i64) -> bool: *n == 2)\n    match found:\n        case Some(n):\n            print(found)?\n            *n = 5\n        case Nothing:\n            pass\n    Ok(())\n",
            "cannot read `xs` (through `found`) while it is exclusively borrowed",
        ),
        (
            "def main() -> Result[(), AllocError | IoError]:\n    mut a = [\"x\"]?\n    mut b = [\"yy\"]?\n    found = iter(&a).chain(&b).find(def(s: &str) -> bool: len(s) == 2)\n    b.append(\"z\")?\n    print(found)?\n    Ok(())\n",
            "cannot modify or exclusively borrow `b` while it is borrowed",
        ),
        (
            "def bad(a: &list[str], b: &list[str]) -> Option[&str]:\n    iter(b).find(def(s: &str) -> bool: True)\n",
            "returned reference must originate from the first reference parameter, `a`; this one borrows `b`",
        ),
        (
            "def find_both(a: &list[str], b: &list[str]) -> Option[&str]:\n    iter(a).chain(b).find(def(s: &str) -> bool: True)\ndef main() -> Result[(), AllocError | IoError]:\n    a = [\"x\"]?\n    mut b = [\"yy\"]?\n    found = find_both(&a, &b)\n    b.clear()\n    print(found)?\n    Ok(())\n",
            "cannot modify or exclusively borrow `b` while it is borrowed",
        ),
        (
            "def next_both(a: &list[str], b: &list[str]) -> Option[&str]:\n    mut p = iter(a).chain(b)\n    next(p)\ndef main() -> Result[(), AllocError | IoError]:\n    a = [\"x\"]?\n    mut b = [\"yy\"]?\n    found = next_both(&a, &b)\n    b.clear()\n    print(found)?\n    Ok(())\n",
            "cannot modify or exclusively borrow `b` while it is borrowed",
        ),
        (
            "def bad(a: &list[str]) -> Result[Option[&str], AllocError]:\n    local = [\"x\"]?\n    Ok(iter(a).chain(&local).find(def(s: &str) -> bool: True))\n",
            "returned reference must originate from the first reference parameter, `a`",
        ),
        (
            "def bad(p: &mut Iter[&str]) -> Option[&str]:\n    p.find(def(s: &str) -> bool: True)\ndef main() -> Result[(), AllocError]:\n    names = [\"a\"]?\n    mut p = iter(&names)\n    drop(bad(&mut p))\n    Ok(())\n",
            "an item of a lent pipeline cannot be returned",
        ),
        (
            "def main() -> Result[(), AllocError | IoError]:\n    xs = [1, 2]?\n    drop(iter(&xs).enumerate().find(def(i: &i64, n: &i64) -> bool: *i == 1))\n    Ok(())\n",
            "find returns `Option[&T]` only for an item that is itself a reference",
        ),
        (
            "def main() -> Result[(), AllocError | IoError]:\n    found = iter(&[1, 2]?).find(def(n: &i64) -> bool: *n == 2)\n    print(found)?\n    Ok(())\n",
            "find cannot return a reference to temporary pipeline state",
        ),
        (
            "def pick_chain(a: &list[str], b: &list[str], flag: bool) -> Option[&str]:\n    first = a if flag else a\n    iter(first).chain(b).find(def(s: &str) -> bool: True)\ndef main() -> Result[(), AllocError | IoError]:\n    a = [\"x\"]?\n    mut b = [\"yy\"]?\n    found = pick_chain(&a, &b, True)\n    b.clear()\n    print(found)?\n    Ok(())\n",
            "cannot modify or exclusively borrow `b` while it is borrowed",
        ),
        (
            "def pick_chain2(a: &list[str], b: &list[str], flag: bool) -> Option[&str]:\n    second = a if flag else b\n    iter(a).chain(second).find(def(s: &str) -> bool: True)\ndef main() -> Result[(), AllocError | IoError]:\n    a = [\"x\"]?\n    mut b = [\"yy\"]?\n    found = pick_chain2(&a, &b, False)\n    b.clear()\n    print(found)?\n    Ok(())\n",
            "cannot modify or exclusively borrow `b` while it is borrowed",
        ),
        (
            "def gen(a: &list[i64], flag: bool) -> Generator[&i64]:\n    first = a if flag else a\n    local: array[i64, 2] = [10, 20]\n    for x in iter(first).chain(&local):\n        yield x\n",
            "a yielded reference must borrow through the generator's shared reference",
        ),
        (
            "def main() -> Result[(), AllocError | IoError]:\n    mut a = [\"x\"]?\n    mut b = [\"yy\"]?\n    mut found = iter(&a).find(def(s: &str) -> bool: len(s) == 1)\n    found = iter(&a).chain(&b).find(def(s: &str) -> bool: len(s) == 2)\n    drop(b)\n    print(found)?\n    Ok(())\n",
            "to choose between owners, start it empty",
        ),
        (
            "def main() -> Result[(), AllocError | IoError]:\n    s = \"abc\"\n    drop(iter(&s).find(def(c: &str) -> bool: *c == \"b\"))\n    Ok(())\n",
            "find cannot return a reference to temporary pipeline state",
        ),
        (
            "def main() -> Result[(), AllocError | IoError]:\n    r = range(0, 5)\n    drop(iter(&r).find(def(n: &i64) -> bool: *n == 2))\n    Ok(())\n",
            "find cannot return a reference to temporary pipeline state",
        ),
        (
            "def make_array() -> array[i64, 2]:\n    [1, 2]\ndef main() -> Result[(), AllocError | IoError]:\n    drop(iter(&make_array()).find(def(n: &i64) -> bool: *n == 2))\n    Ok(())\n",
            "find cannot return a reference to temporary pipeline state",
        ),
        (
            "class Cursor:\n    data: list[str]\n    at: i64\n    pub def next(self: &mut Cursor) -> Option[&str]:\n        if self.at >= len(self.data):\n            return Nothing\n        i = self.at\n        unchecked:\n            self.at += 1\n        Some(&self.data[i])\ndef main() -> Result[(), AllocError | IoError]:\n    c = Cursor([\"a\", \"bb\"]?, 0)\n    drop(iter(c).find(def(s: &str) -> bool: len(s) == 2))\n    Ok(())\n",
            "find cannot return a reference to temporary pipeline state",
        ),
        (
            "class Cursor:\n    data: list[str]\n    at: i64\n    pub def next(self: &mut Cursor) -> Option[&str]:\n        if self.at >= len(self.data):\n            return Nothing\n        i = self.at\n        unchecked:\n            self.at += 1\n        Some(&self.data[i])\ndef main() -> Result[(), AllocError | IoError]:\n    mut c = Cursor([\"a\"]?, 0)\n    mut d = Cursor([\"bb\", \"ccc\"]?, 0)\n    found = iter(&mut c).chain(&mut d).find(def(s: &str) -> bool: len(s) == 2)\n    d.data.clear()\n    print(found)?\n    Ok(())\n",
            "cannot modify or exclusively borrow `d.data` while `d` is borrowed",
        ),
        (
            "def main() -> Result[(), AllocError | IoError]:\n    xs = [\"a\", \"bb\"]?\n    found = with scratch(4096)?:\n        iter(&xs).find(def(s: &str) -> bool: len(s) == 2)\n    print(found)?\n    Ok(())\n",
            "scratch result of type `Option[&str]`",
        ),
        (
            "def inner(xs: &list[str]) -> Generator[&str]:\n    for s in xs:\n        yield s\ndef outer() -> Generator[i64]:\n    mut local = [\"a\", \"bb\"].unwrap()\n    found = iter(inner(&local)).find(def(s: &str) -> bool: len(s) == 2)\n    yield 1\n    match found:\n        case Some(s):\n            yield len(s)\n        case Nothing:\n            pass\n",
            "cannot remain live across yield",
        ),
        (
            "def bad(d: &dict[str, list[str]]) -> Generator[&str]:\n    first = &d[\"a\"]\n    local = [\"dead\"].unwrap()\n    match iter(first).chain(&local).find(def(s: &str) -> bool: len(s) == 4):\n        case Some(s):\n            yield s\n        case Nothing:\n            pass\n",
            "a yielded reference must borrow through the generator's shared reference",
        ),
        (
            "def both(a: &list[str], b: &list[str]) -> Generator[&str]:\n    for s in a:\n        yield s\n    for s in b:\n        yield s\ndef find_gen(a: &list[str], b: &list[str]) -> Option[&str]:\n    both(a, b).find(def(s: &str) -> bool: len(s) == 4)\ndef main() -> Result[(), AllocError | IoError]:\n    a = [\"x\"]?\n    mut b = [\"yyyy\"]?\n    found = find_gen(&a, &b)\n    b.clear()\n    print(found)?\n    Ok(())\n",
            "cannot modify or exclusively borrow `b` while it is borrowed",
        ),
        (
            "def both(a: &list[str], b: &list[str]) -> Generator[&str]:\n    for s in a:\n        yield s\n    for s in b:\n        yield s\ndef main() -> Result[(), AllocError | IoError]:\n    mut a = [\"x\"]?\n    mut b = [\"yy\"]?\n    mut found = iter(&a).find(def(s: &str) -> bool: len(s) == 1)\n    found = both(&a, &b).find(def(s: &str) -> bool: len(s) == 2)\n    drop(b)\n    print(found)?\n    Ok(())\n",
            "to choose between owners, start it empty",
        ),
    ] {
        let error = support::check_source(source).expect_err(source).to_string();
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn find_supports_holders_dicts_user_iterators_and_borrowing_generators() {
    output(
        r#"
class Cursor:
    data: list[str]
    at: i64
    pub def next(self: &mut Cursor) -> Option[&str]:
        if self.at >= len(self.data):
            return Nothing
        i = self.at
        unchecked:
            self.at += 1
        Some(&self.data[i])

def ok_second_holder(a: &list[str], flag: bool) -> Option[&str]:
    second = a if flag else a
    iter(a).chain(second).find(def(s: &str) -> bool: len(s) == 2)

def find_dict_value(d: &dict[str, list[i64]]) -> Option[&list[i64]]:
    iter(d.values()).find(def(v: &list[i64]) -> bool: len(v) == 2)

def inner(xs: &list[str]) -> Generator[&str]:
    for s in xs:
        yield s

def outer(xs: &list[str], target: i64) -> Generator[&str]:
    yield &xs[0]
    match iter(inner(xs)).find(def[target](s: &str) -> bool: len(s) == target):
        case Some(s):
            yield s
        case Nothing:
            pass

def outer_chained(g: Generator[&str], xs: &list[str], target: i64) -> Generator[&str]:
    yield &xs[0]
    mut src = g
    match iter(&mut src).chain(xs).find(def[target](s: &str) -> bool: len(s) == target):
        case Some(s):
            yield s
        case Nothing:
            pass

def outer_held(d: &dict[str, list[str]], xs: &list[str]) -> Generator[&str]:
    first = &d["a"]
    match iter(first).chain(xs).find(def(s: &str) -> bool: len(s) == 3):
        case Some(s):
            yield s
        case Nothing:
            pass

def main() -> Result[(), AllocError | IoError]:
    a = ["x", "yy"]?
    print(ok_second_holder(&a, True))?

    mut d: dict[str, list[i64]] = {}?
    d.insert("one", [1]?)?
    d.insert("two", [2, 3]?)?
    print(iter(d.keys()).find(def(k: &str) -> bool: len(k) == 3))?
    print(find_dict_value(&d))?
    match iter((&mut d).values()).find(def(v: &list[i64]) -> bool: len(v) == 2):
        case Some(v):
            v.append(4)?
        case Nothing:
            pass
    print(d["two"])?

    mut c = Cursor(["a"]?, 0)
    mut c2 = Cursor(["bb", "ccc"]?, 0)
    print(iter(&mut c).chain(&mut c2).find(def(s: &str) -> bool: len(s) == 2))?

    mut items = ["a", "bb", "ccc"]?
    for s in outer(&items, 2):
        print(s)?
    for s in outer(&items, 9):
        print(s)?
    for s in outer_chained(inner(&items), &items, 2):
        print(s)?
    for s in outer_chained(inner(&items), &items, 9):
        print(s)?
    mut by_key: dict[str, list[str]] = {}?
    by_key.insert("a", ["x"]?)?
    for s in outer_held(&by_key, &items):
        print(s)?
    Ok(())
"#,
        "Option[&str].Some(\"yy\")\nOption[&str].Some(\"one\")\nOption[&list[i64]].Some([2, 3])\n\
         [2, 3, 4]\nOption[&str].Some(\"bb\")\na\nbb\na\na\nbb\na\nccc\n",
    );
}

#[test]
fn next_partial_pipelines_release_owned_state() {
    support::assert_visible_stdout(
        r#"
def partial() -> Result[(), AllocError]:
    words = ["x", "y", "z"]?
    mut w = iter(words).map(def(s: &str) -> Result[str, AllocError]: s + "!")
    drop(next(w))
    mut f = iter(range(3)).flat_map(def(x: i64) -> list[i64]: [x, x].unwrap())
    drop(next(f))
    nested = [[1, 2]?, [3]?]?
    mut z = iter(nested).zip(range(1))
    drop(next(z))
    drop(next(z))
    Ok(())
def main() -> Result[(), AllocError | IoError]:
    for i in range(100):
        partial()?
    print("__test_small_live_heap__")?
    print("done")?
    Ok(())
"#,
        "done",
    );
}

#[test]
fn lent_pipelines_resume_in_the_lender() {
    // The mapped lender yields values below 15; asserted *10 items are below 150. Borrower totals
    // are fallible.
    output(
        r#"
def fixture_add(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a + b)
def fixture_multiply(a: i64, b: i64) -> Result[i64, OverflowError[i64]]:
    Ok(a * b)
class Reader:
    seen: i64
    def skip(self: &mut Reader, p: &mut Iter[i64]) -> Result[(), OverflowError[i64]]:
        _ = next(p)
        self.seen += 1
        Ok(())

def first[T](p: &mut Iter[T]) -> Option[T]:
    next(p)

def drain(p: &mut Iter[i64]) -> Result[i64, OverflowError[i64]]:
    match next(p):
        case Some(x):
            return Ok(x + drain(p)?)
        case Nothing:
            return Ok(0)

def pairs(p: &mut Iter[i64]) -> Result[(), AllocError | IoError]:
    for a, b in zip(p, range(100, 102)):
        print(a, b)?
    Ok(())

def mapped(p: &mut Iter[i64]) -> Result[(), AllocError | IoError]:
    mut q = p.map(def(x: i64) -> i64: fixture_multiply(x, 10).unwrap())
    print(next(q))?
    print(next(p))?
    Ok(())

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    lim = 3
    mut p = iter(range(20)).filter(def [lim](x: &i64) -> bool: *x != lim).take_while(def(x: &i64) -> bool: *x < 15)
    mut r = Reader(0)
    r.skip(&mut p)?
    print(r.seen)?
    print(first(&mut p))?
    pairs(&mut p)?
    mapped(&mut p)?
    print(drain(&mut p)?)?
    print(next(p))?
    names = ["ada", "bob", "ada", "cy", "ada"]?
    mut v = iter(&names).filter_value("ada").map(def(s: &str) -> i64: len(s))
    print(first(&mut v))?
    print(v.count())?
    mut c = iter(range(2)).chain(range(5, 8))
    print(drain(&mut c)?)?
    mut f = iter(range(3)).flat_map(def(x: i64) -> list[i64]: [x, fixture_add(x, 10).unwrap()].unwrap())
    print(first(&mut f), first(&mut f), first(&mut f))?
    print(drain(&mut f)?)?
    Ok(())
"#,
        "1\nOption[i64].Some(1)\n2 100\n4 101\nOption[i64].Some(60)\nOption[i64].Some(7)\n77\n\
Option[i64].Nothing\nOption[i64].Some(3)\n2\n19\n\
Option[i64].Some(0) Option[i64].Some(10) Option[i64].Some(1)\n25\n",
    );
}

#[test]
fn lent_pipelines_write_back_on_every_exit() {
    output(
        r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print("drop", self.n).unwrap()

@copy
enum Bad:
    Two

def check(g: &Guard) -> Result[i64, Bad]:
    if g.n == 2:
        return Err(Bad.Two)
    Ok(g.n)

def total(p: &mut Iter[Guard]) -> Result[i64, Bad | OverflowError[i64]]:
    mut t = 0
    for g in p:
        t += check(&g)?
    Ok(t)

def stop_at(p: &mut Iter[Guard], n: i64) -> i64:
    for g in p:
        if g.n == n:
            return g.n
    -1

def first(p: &mut Iter[Guard]) -> ():
    for g in p:
        print("saw", g.n).unwrap()
        break

def main() -> ():
    values = [Guard(0), Guard(1), Guard(2), Guard(3), Guard(4), Guard(5), Guard(6)].unwrap()
    mut p = iter(values)
    print(total(&mut p).is_err()).unwrap()
    print(stop_at(&mut p, 3)).unwrap()
    first(&mut p)
    print("next", next(p).is_some()).unwrap()
    print("count", p.count()).unwrap()
    print("end").unwrap()
"#,
        "drop 0\ndrop 1\ndrop 2\nTrue\ndrop 3\n3\nsaw 4\ndrop 4\n\
next True\ndrop 5\ndrop 6\ncount 1\nend\n",
    );
}

/// Issue #874: a lending call infers type parameters from its ordinary
/// arguments and expected result as well as from the lent item types.
#[test]
fn lending_calls_infer_ordinary_type_parameters() {
    output(
        r#"
type Label = str

class Counter:
    seen: i64

    def tag[T, K](self: &mut Counter, p: &mut Iter[T], label: K) -> Option[(K, T)]:
        self.seen = 1
        match next(p):
            case Some(v):
                Some((label, v))
            case Nothing:
                Nothing

def tagged[T, K](p: &mut Iter[T], tag: K) -> Option[(K, T)]:
    match next(p):
        case Some(v):
            Some((tag, v))
        case Nothing:
            Nothing

def before[K, T](label: K, p: &mut Iter[T]) -> Option[(K, T)]:
    match next(p):
        case Some(v):
            Some((label, v))
        case Nothing:
            Nothing

def zip2[A, B](p: &mut Iter[A], q: &mut Iter[B]) -> Option[(A, B)]:
    match (next(p), next(q)):
        case (Some(a), Some(b)):
            Some((a, b))
        case _:
            Nothing

def apply[T, R, F: Callable[[T], R]](p: &mut Iter[T], f: &F) -> Option[R]:
    match next(p):
        case Some(v):
            Some(f(v))
        case Nothing:
            Nothing

def same_kind[T](p: &mut Iter[T], fallback: T) -> T:
    next(p).unwrap_or(fallback)

def first_kind[T](fallback: T, p: &mut Iter[T]) -> T:
    next(p).unwrap_or(fallback)

def or_default[T](p: &mut Iter[T], d: Option[T]) -> Option[T]:
    match next(p):
        case Some(v):
            Some(v)
        case Nothing:
            d

def nested[T, K](p: &mut Iter[T], tag: K, again: bool) -> Option[(K, T)]:
    if again:
        drop(next(p))
        found = nested(p, tag, False)
        drop(next(p))
        return found
    tagged(p, tag)

def output_only[T, K](p: &mut Iter[T]) -> Option[K]:
    drop(next(p))
    Nothing

def fallible[T, K](p: &mut Iter[T], tag: K) -> Result[(K, T), str]:
    match next(p):
        case Some(v):
            Ok((tag, v))
        case Nothing:
            Err("empty")

def stop_early[T, K](p: &mut Iter[T], tag: K) -> K:
    for x in p:
        break
    tag

def use_fallible(p: &mut Iter[i64]) -> Result[i64, str]:
    pair = fallible(p, 1u8)?
    Ok(pair[1])

def word(x: i64) -> str:
    drop(x)
    return "x"

def label() -> str:
    print("label").unwrap()
    "once"

def main() -> Result[(), AllocError | IoError]:
    mut p = iter(range(20))
    mut q = iter(["a", "b"]?)
    mut c = Counter(0)
    print(tagged(&mut p, "first"))?
    print(c.tag(&mut p, "method"))?
    l: Label = "alias"
    print(before(l, &mut p))?
    print(zip2(&mut p, &mut q))?
    print(apply(&mut p, &word))?
    double = def(x: i64) -> u8:
        drop(x)
        2u8
    print(apply(&mut p, &double))?
    print(same_kind(&mut p, 0))?
    print(nested(&mut p, "nested", True))?
    print(tagged(&mut p, label()))?
    print(tagged[i64, i32](&mut p, 5))?
    mut r = iter(range(5))
    k: Option[u8] = output_only(&mut r)
    print(k)?
    small: Result[(u8, i64), str] = fallible(&mut r, 3)
    match small:
        case Ok(v):
            print(v)?
        case Err(e):
            print(e)?
    match use_fallible(&mut r):
        case Ok(v):
            print(v)?
        case Err(e):
            print(e)?
    print(stop_early(&mut r, "stop"))?
    print(r.count())?
    mut bytes = iter([7u8, 8u8, 9u8]?)
    print(same_kind(&mut bytes, 0))?
    print(first_kind(0, &mut bytes))?
    print(or_default(&mut bytes, Nothing))?
    print(or_default(&mut bytes, Nothing))?
    mut small_ints = iter([5i32]?)
    print(same_kind(&mut small_ints, 0))?
    print(p.count())?
    Ok(())
"#,
        "Option[tuple[str, i64]].Some((\"first\", 0))\n\
Option[tuple[str, i64]].Some((\"method\", 1))\n\
Option[tuple[str, i64]].Some((\"alias\", 2))\n\
Option[tuple[i64, str]].Some((3, \"a\"))\n\
Option[str].Some(\"x\")\n\
Option[u8].Some(2)\n\
6\n\
Option[tuple[str, i64]].Some((\"nested\", 8))\n\
label\n\
Option[tuple[str, i64]].Some((\"once\", 10))\n\
Option[tuple[i32, i64]].Some((5, 11))\n\
Option[u8].Nothing\n\
(3, 1)\n\
2\n\
stop\n\
1\n\
7\n\
8\n\
Option[u8].Some(9)\n\
Option[u8].Nothing\n\
5\n\
8\n",
    );
}

/// Issue #874: ordinary-argument evidence conflicts and borrows follow the
/// rules of every generic call.
#[test]
fn lending_call_inference_keeps_conflict_and_borrow_rules() {
    for (source, expected) in [
        (
            "def same[T](p: &mut Iter[T], fallback: T) -> T:\n    next(p).unwrap_or(fallback)\ndef main() -> ():\n    mut p = iter(range(3))\n    drop(same(&mut p, \"no\"))\n",
            "conflicting types for `T` in `same`: i64 and str",
        ),
        (
            "def same[T](p: &mut Iter[T], fallback: T) -> T:\n    next(p).unwrap_or(fallback)\ndef main() -> Result[(), AllocError]:\n    mut p = iter([1u8]?)\n    x: i64 = same(&mut p, 0)\n    drop(x)\n    Ok(())\n",
            "type parameter `T` for `same` is u8 from its arguments but i64 from the expected result type",
        ),
        (
            "def keep[T, K](p: &mut Iter[&T], tag: K) -> K:\n    drop(p.count())\n    tag\ndef main() -> Result[(), AllocError]:\n    mut xs = [1, 2]?\n    mut q = iter(&xs)\n    drop(keep(&mut q, 1))\n    xs.append(3)?\n    drop(q.count())\n    Ok(())\n",
            "cannot modify or exclusively borrow `xs` while it is borrowed",
        ),
        (
            "def keep[T, K](p: &mut Iter[T], tag: &mut K) -> i64:\n    p.count()\ndef main() -> ():\n    mut n = 0\n    mut q = iter(range(3))\n    r = &mut n\n    drop(keep(&mut q, &mut n))\n    *r = 1\n",
            "cannot modify or exclusively borrow `n` while it is exclusively borrowed",
        ),
        (
            "def unknown[T, K](p: &mut Iter[T]) -> i64:\n    p.count()\ndef main() -> ():\n    mut q = iter(range(3))\n    drop(unknown(&mut q))\n",
            "cannot infer type parameter `K` for `unknown`",
        ),
    ] {
        let error = support::check_source(source).expect_err(source).to_string();
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

#[test]
fn lending_keeps_borrow_and_signature_rules() {
    for (source, expected) in [
        (
            "def f(p: &mut Iter[i64]) -> ():\n    pass\ndef main() -> ():\n    p = iter(range(3))\n    f(&mut p)\n",
            "requires a mutable binding",
        ),
        (
            "def f(p: &mut Iter[i64]) -> ():\n    pass\ndef main() -> ():\n    mut p = iter(range(3))\n    f(p)\n",
            "lend a pipeline with `&mut`",
        ),
        (
            "def f(p: &mut Iter[i64]) -> ():\n    pass\ndef main() -> ():\n    mut p = iter(range(3))\n    print(p.count()).unwrap()\n    f(&mut p)\n",
            "use of moved binding `p`",
        ),
        (
            "def f(p: &mut Iter[i64], q: &mut Iter[i64]) -> ():\n    pass\ndef main() -> ():\n    mut p = iter(range(3))\n    f(&mut p, &mut p)\n",
            "conflicting borrow",
        ),
        (
            "def f(p: &mut Iter[i64]) -> ():\n    pass\ndef g(p: &mut Iter[i64]) -> ():\n    for x in p:\n        f(&mut p)\ndef main() -> ():\n    mut p = iter(range(3))\n    g(&mut p)\n",
            "conflicting borrow",
        ),
        (
            "def f(p: &mut Iter[i64]) -> ():\n    pass\ndef main() -> Result[(), AllocError]:\n    mut xs = [1, 2]?\n    mut p = iter(&xs).map(def(x: &i64) -> i64: *x)\n    f(&mut p)\n    xs.append(3)?\n    drop(next(p))\n    Ok(())\n",
            "conflicting borrow",
        ),
        (
            "def g(p: &mut Iter[i64]) -> i64:\n    q = *p\n    q.count()\ndef main() -> ():\n    mut p = iter(range(3))\n    drop(g(&mut p))\n",
            "cannot escape their creating scope",
        ),
        (
            "def g(p: &mut Iter[i64]) -> i64:\n    h = def [p]() -> i64:\n        next(p).unwrap_or(0)\n    h()\ndef main() -> ():\n    mut p = iter(range(3))\n    drop(g(&mut p))\n",
            "cannot escape their creating scope",
        ),
        (
            "def g(p: &mut Iter[i64]) -> Generator[i64]:\n    for x in p:\n        yield x\ndef main() -> ():\n    mut p = iter(range(3))\n    drop(g(&mut p))\n",
            "a generator cannot take a lent pipeline: take `&mut Generator[T]` instead",
        ),
        (
            "def f(p: &mut Iter[&i64]) -> &i64:\n    for x in p:\n        return x\n    p.count()\ndef main() -> Result[(), AllocError]:\n    xs = [1, 2]?\n    mut p = iter(&xs)\n    drop(*f(&mut p))\n    Ok(())\n",
            "an item of a lent pipeline cannot be returned",
        ),
        (
            "def same(x: &i64) -> &i64:\n    x\ndef f(k: &i64, p: &mut Iter[&i64]) -> &i64:\n    for x in p:\n        return same(x)\n    k\ndef main() -> Result[(), AllocError]:\n    xs = [1, 2]?\n    k = 0\n    mut p = iter(&xs)\n    drop(*f(&k, &mut p))\n    Ok(())\n",
            "an item of a lent pipeline cannot be returned",
        ),
        (
            "def f(p: &mut Iter[&i64]) -> ():\n    for x in p:\n        break\ndef main() -> Result[(), AllocError]:\n    mut xs = [1, 2]?\n    mut p = iter(&xs)\n    f(&mut p)\n    xs.append(3)?\n    drop(p.count())\n    Ok(())\n",
            "conflicting borrow",
        ),
        (
            "def f(p: &mut Iter[&i64]) -> Closure[[], i64]:\n    for x in p:\n        return def [&x]() -> i64:\n            x\n    def() -> i64:\n        0\ndef main() -> Result[(), AllocError]:\n    xs = [1, 2]?\n    mut p = iter(&xs)\n    drop(f(&mut p)())\n    Ok(())\n",
            "cannot escape its function",
        ),
        (
            "def f(p: &mut Iter[&i64]) -> Option[&i64]:\n    next(p)\ndef main() -> Result[(), AllocError]:\n    xs = [1, 2]?\n    mut p = iter(&xs)\n    drop(f(&mut p))\n    Ok(())\n",
            "an item of a lent pipeline cannot be returned",
        ),
        (
            "def f(p: &mut Iter[&i64]) -> Option[&i64]:\n    item = next(p)\n    item\ndef main() -> Result[(), AllocError]:\n    xs = [1, 2]?\n    mut p = iter(&xs)\n    drop(f(&mut p))\n    Ok(())\n",
            "an item of a lent pipeline cannot be returned",
        ),
        (
            "def f[T](p: &mut Iter[T]) -> i64:\n    p.count()\ndef main() -> Result[(), AllocError]:\n    xs = [1, 2]?\n    mut p = iter(&xs)\n    drop(f(&mut p))\n    Ok(())\n",
            "reference type arguments are not supported",
        ),
        (
            "def g(p: &mut Iter[i64]) -> &mut Iter[i64]:\n    p\n",
            "cannot be returned",
        ),
        ("def g(p: &Iter[i64]) -> ():\n    pass\n", "must be `&mut"),
        // Issue #884: advancing a pipeline binding is a mutable use, so it
        // conflicts with `&mut p` lent by an earlier argument of the call.
        (
            "def f(p: &mut Iter[i64], x: Option[i64]) -> ():\n    pass\ndef main() -> ():\n    mut p = iter(range(3))\n    f(&mut p, next(p))\n",
            "cannot advance `p` while it is exclusively borrowed",
        ),
        (
            "def f(p: &mut Iter[i64], x: Option[i64]) -> ():\n    pass\ndef main() -> ():\n    mut p = iter(range(3))\n    f(&mut p, next(&mut p))\n",
            "cannot advance `p` while it is exclusively borrowed",
        ),
        (
            "def tagged[T, K](p: &mut Iter[T], tag: K) -> Option[(K, T)]:\n    match next(p):\n        case Some(value):\n            Some((tag, value))\n        case Nothing:\n            Nothing\ndef main() -> ():\n    mut p = iter(range(3)).map(def(x: i64) -> i64: x)\n    drop(tagged(&mut p, next(p)))\n",
            "cannot advance `p` while it is exclusively borrowed",
        ),
        (
            "class Sink:\n    pub n: i64\n    def take(self, p: &mut Iter[i64], x: Option[i64]) -> ():\n        pass\ndef main() -> ():\n    mut p = iter(range(3))\n    Sink(0).take(&mut p, next(p))\n",
            "cannot advance `p` while it is exclusively borrowed",
        ),
        (
            "def f(p: &mut Iter[i64], x: Option[i64]) -> ():\n    pass\ndef main() -> ():\n    mut p = iter(range(3))\n    f(&mut p, Some(next(p).unwrap_or(0)))\n",
            "cannot advance `p` while it is exclusively borrowed",
        ),
        (
            "def f(p: &mut Iter[i64], x: Option[i64]) -> ():\n    pass\ndef g(p: &mut Iter[i64]) -> ():\n    f(p, next(p))\ndef main() -> ():\n    mut p = iter(range(3))\n    g(&mut p)\n",
            "conflicting borrow",
        ),
        (
            "def f(p: &mut Iter[i64], x: Option[i64]) -> ():\n    pass\ndef main() -> ():\n    mut p = iter(range(3))\n    f(&mut p, Some(p.count()))\n",
            "cannot move `p` while it is exclusively borrowed",
        ),
    ] {
        let error = support::check_source(source).expect_err(source).to_string();
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

/// A stored closure that borrows its captures is a reference inside the
/// plan's state, which a borrower cannot receive; the same closure written
/// inside the adapter call is spliced, and its captures become lent loans.
#[test]
fn lending_a_stored_borrowing_closure_explains_the_fix() {
    let error = support::check_file_error(
        r#"def first(p: &mut Iter[i64]) -> Option[i64]:
    next(p)

def main() -> Result[(), AllocError | IoError]:
    limit = 3
    keep = def [&limit](x: &i64) -> bool:
        *x > limit
    mut p = iter(range(9)).filter(keep)
    print(first(&mut p))?
    Ok(())
"#,
    );
    assert!(
        error.contains(":8:35: this pipeline cannot be lent (at line 9): it holds closure `keep`, which is stored in a variable and borrows its captures; write the closure literal inside the adapter call instead"),
        "{error}"
    );
    output(
        r#"
def first(p: &mut Iter[i64]) -> Option[i64]:
    next(p)
limit = 3
mut p = iter(range(9)).filter(def [&limit](x: &i64) -> bool: *x > limit)
print(first(&mut p)).unwrap()
print(p.count()).unwrap()
"#,
        "Option[i64].Some(4)\n4\n",
    );
}

/// A lent pipeline of references: the borrower's items borrow the lender's
/// source, which the lender keeps borrowed across the call.
#[test]
fn lent_pipelines_of_reference_items() {
    output(
        r#"
def show(p: &mut Iter[&str]) -> Result[i64, IoError | OverflowError[i64]]:
    mut n = 0
    for name in p:
        print(name)?
        n += 1
        if n == 2:
            break
    Ok(n)

def total(p: &mut Iter[&i64]) -> Result[i64, OverflowError[i64]]:
    mut t = 0
    for x in p:
        t += *x
    Ok(t)

def bump(p: &mut Iter[&mut i64]) -> Result[(), OverflowError[i64]]:
    for x in p:
        *x += 10
        break
    Ok(())

def inner(p: &mut Iter[&str]) -> Result[i64, IoError | OverflowError[i64]]:
    mut n = 0
    for x in p:
        print("inner", x)?
        n += len(x)
    Ok(n)

def outer(p: &mut Iter[&str]) -> Result[i64, IoError | OverflowError[i64]]:
    for x in p:
        print("outer", x)?
        break
    inner(p)

def scaled(p: &mut Iter[&i64]) -> Result[i64, OverflowError[i64]]:
    mut t = 0
    for x in p:
        times = def [&x](k: i64) -> Result[i64, OverflowError[i64]]:
            Ok(x * k)
        t += times(10)?
    Ok(t)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    names = ["ada", "bob", "ada", "cal", "ada"]?
    mut p = iter(&names).filter_value("ada")
    print(show(&mut p)?)?
    print(p.count())?
    mut xs = [1, 2, 3, 4]?
    mut q = iter(&xs).skip(1)
    print(total(&mut q)?)?
    xs.append(5)?
    mut r = iter(&mut xs)
    bump(&mut r)?
    bump(&mut r)?
    print(xs)?
    mut s = iter(&names).filter(def(n: &str) -> bool: n != "bob")
    print(outer(&mut s)?)?
    mut t = iter(&xs).take(2)
    print(scaled(&mut t)?)?
    text = "abc"
    mut chars = iter(&text)
    print(show(&mut chars)?, chars.count())?
    Ok(())
"#,
        "ada\nada\n2\n1\n9\n[11, 12, 3, 4, 5]\nouter ada\ninner ada\ninner cal\ninner ada\n9\n230\na\nb\n2 1\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn lending_reference_items_does_not_allocate_or_leak() {
    support::assert_visible_stdout(
        r#"
def longest(p: &mut Iter[&str]) -> i64:
    mut best = 0
    for s in p:
        if len(s) == 0:
            break
        if len(s) > best:
            best = len(s)
    best
words = ["x", "yy", "zzz", "", "last"].unwrap()
print("__test_fail_allocations_after_0__").unwrap()
print("__test_begin_no_allocations__").unwrap()
mut p = iter(&words).filter(def(s: &str) -> bool: s != "yy")
n = longest(&mut p)
m = p.count()
print("__test_end_no_allocations__").unwrap()
print("__test_restore_allocations__").unwrap()
print(n, m, len(words)).unwrap()
"#,
        "3 1 5",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn lending_does_not_allocate_or_leak() {
    support::assert_visible_stdout(
        r#"
def skip(p: &mut Iter[str]) -> ():
    _ = next(p)
def longest(p: &mut Iter[str]) -> i64:
    mut best = 0
    for s in p:
        if len(s) == 0:
            break
        if len(s) > best:
            best = len(s)
    best
words = ["x", "yy", "zzz", "", "last"].unwrap()
print("__test_fail_allocations_after_0__").unwrap()
print("__test_begin_no_allocations__").unwrap()
mut p = iter(words).filter(def(s: &str) -> bool: s != "yy")
skip(&mut p)
n = longest(&mut p)
m = p.count()
print("__test_end_no_allocations__").unwrap()
print("__test_restore_allocations__").unwrap()
print(n, m).unwrap()
"#,
        "3 1",
    );
}

#[test]
fn lent_owned_state_survives_early_exits() {
    output(
        r#"
@copy
enum Bad:
    Empty
def check(s: &str) -> Result[i64, Bad]:
    if len(s) == 0:
        return Err(Bad.Empty)
    Ok(len(s))
def total(p: &mut Iter[str]) -> Result[i64, Bad | OverflowError[i64]]:
    mut t = 0
    for s in p:
        t += check(&s)?
    Ok(t)
def first(p: &mut Iter[str]) -> Option[str]:
    for s in p:
        return Some(s)
    Nothing
def main() -> Result[(), AllocError | IoError]:
    skip = ("skip" + "me")?
    words = ["aa", "skipme", "b", "", "ccc", "dddd", ""]?
    mut p = iter(words).filter(def [skip](s: &str) -> bool: s != skip)
    print(total(&mut p).is_err())?
    print(first(&mut p))?
    print(total(&mut p).is_err())?
    print(first(&mut p))?
    Ok(())
"#,
        "True\nOption[str].Some(\"ccc\")\nTrue\nOption[str].Nothing\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn lent_pipeline_resumes_after_allocation_failure_in_borrower() {
    support::assert_visible_stdout(
        r#"
def take_three(p: &mut Iter[str], out: &mut list[str]) -> Result[(), AllocError | OverflowError[i64]]:
    mut n = 0
    for s in p:
        out.append(s)?
        n += 1
        if n == 3:
            break
    Ok(())
words = ["a", "bb", "ccc", "dddd", "eeeee"].unwrap()
mut p = iter(words).filter(def(s: &str) -> bool: s != "bb")
mut out: list[str] = [].unwrap()
print("__test_fail_allocations_after_0__").unwrap()
r = take_three(&mut p, &mut out)
print("__test_restore_allocations__").unwrap()
print(r.is_err(), len(out)).unwrap()
take_three(&mut p, &mut out).unwrap()
print(out).unwrap()
"#,
        "True 0\n[\"ccc\", \"dddd\", \"eeeee\"]",
    );
}

// Issue #884: the lend ends with its call, so `next` before and after it,
// and in arguments of a different call, still works.
#[test]
fn next_beside_a_lend_after_it_ends() {
    let out = support::run_stdout(
        "def take(p: &mut Iter[i64], x: Option[i64]) -> Option[i64]:\n    next(p)\ndef main() -> Result[(), IoError]:\n    mut p = iter(range(5))\n    first = next(p)\n    print(take(&mut p, first))?\n    print(next(p), take(&mut p, Nothing))?\n    print(next(p))?\n    Ok(())\n",
    );
    assert_eq!(
        out,
        "Option[i64].Some(1)\nOption[i64].Some(2) Option[i64].Some(3)\nOption[i64].Some(4)\n"
    );
}

// Issue #916: keyword arguments and omitted defaults reach a borrower through
// a forwarding wrapper, which is specialized for the lent plan like the
// borrower itself, so argument order does not matter.
#[test]
fn lend_by_keyword_in_any_order_or_with_defaults() {
    let out = support::run_stdout(
        r#"def take(x: i64, p: &mut Iter[i64]) -> Option[i64]:
    next(p)

def skip(p: &mut Iter[i64], n: i64 = 1) -> Option[i64]:
    for _ in range(n):
        drop(next(p))
    next(p)

def tagged[T, K](p: &mut Iter[T], tag: K) -> Option[(K, T)]:
    match next(p):
        case Some(value):
            Some((tag, value))
        case Nothing:
            Nothing

class Sink:
    pub n: i64
    def take(self, x: i64, p: &mut Iter[i64]) -> Option[i64]:
        next(p)

def main() -> Result[(), IoError]:
    mut p = iter(range(20))
    print(take(x=1, p=&mut p))?
    print(take(p=&mut p, x=1))?
    print(skip(&mut p))?
    print(skip(n=2, p=&mut p))?
    print(tagged(tag="a", p=&mut p))?
    print(Sink(0).take(p=&mut p, x=1))?
    mut q = iter(range(3)).map(def(x: i64) -> i64: x)
    print(skip(n=1, p=&mut q))?
    print(next(q))?
    Ok(())
"#,
    );
    assert_eq!(
        out,
        "Option[i64].Some(0)\nOption[i64].Some(1)\nOption[i64].Some(3)\nOption[i64].Some(6)\nOption[tuple[str, i64]].Some((\"a\", 7))\nOption[i64].Some(8)\nOption[i64].Some(1)\nOption[i64].Some(2)\n"
    );
}

// Issue #916: arguments are still evaluated as written, so a keyword lend
// conflicts with a later argument that advances the pipeline, and the note
// names the lending call even when it is an argument of another call.
#[test]
fn keyword_and_nested_lend_conflicts_name_the_call() {
    for (source, expected) in [
        (
            "def f(x: i64, p: &mut Iter[i64]) -> Option[i64]:\n    next(p)\ndef main() -> ():\n    mut p = iter(range(3))\n    drop(f(p=&mut p, x=next(p).unwrap_or(9)))\n",
            [
                "main.plenty:5:24: conflicting borrow: cannot advance `p` while it is exclusively borrowed",
                "main.plenty:5:19: note: the exclusive borrow",
                "main.plenty:5:10: note: the borrow is used again here",
            ],
        ),
        (
            "def f(p: &mut Iter[i64], x: Option[i64]) -> Option[i64]:\n    next(p)\ndef main() -> ():\n    mut p = iter(range(3))\n    drop(f(&mut p, next(p)))\n",
            [
                "main.plenty:5:20: conflicting borrow: cannot advance `p` while it is exclusively borrowed",
                "main.plenty:5:17: note: the exclusive borrow",
                "main.plenty:5:10: note: the borrow is used again here",
            ],
        ),
        (
            "def f(p: &mut Iter[i64], x: Option[i64]) -> Option[i64]:\n    next(p)\ndef main() -> ():\n    mut p = iter(range(3))\n    drop(f(&mut p, next(p) if True else Nothing))\n",
            [
                "main.plenty:5:20: conflicting borrow: cannot advance `p` while it is exclusively borrowed",
                "main.plenty:5:17: note: the exclusive borrow",
                "main.plenty:5:10: note: the borrow is used again here",
            ],
        ),
    ] {
        let error = support::check_file_error(source);
        for part in expected {
            assert!(error.contains(part), "{source}\n{error}");
        }
    }
}

/// Issue #903: `Iter[T]` displays without its plan, so a reassignment names
/// the expression and line that built each pipeline.
#[test]
fn reassigned_pipeline_local_names_each_plan() {
    let source = "mut p = iter(range(3)).filter(def(x: &i64) -> bool: *x > 0)\np = iter(range(4)).filter(def(x: &i64) -> bool: *x > 1)\ndrop(p)\n";
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(
        error.contains("expected Iter[i64] from `iter(range(3)).filter(...)` at line 3, got Iter[i64] from `iter(range(4)).filter(...)` at line 4"),
        "{error}"
    );
    assert!(
        error.contains("bind the new pipeline to a new name"),
        "{error}"
    );

    let source = "mut p = iter(range(3))\nq = iter(range(3))\np = q\ndrop(p)\n";
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(
        error.contains("expected Iter[i64] from `iter(range(3))` at line 3, got Iter[i64] from `iter(range(3))` at line 4; a pipeline local holds one pipeline for its whole scope, even over the same source"),
        "{error}"
    );
}

/// Issue #903: a borrower's pipeline locals name the lent parameter they
/// were bound from.
#[test]
fn reassigned_lent_pipeline_local_names_each_parameter() {
    let source = "def fixture_take(g: &mut Iter[i64], h: &mut Iter[i64]) -> ():\n    mut r = g\n    r = h\n    drop(r)\nmut a = iter(range(3))\nmut b = iter(range(3))\nfixture_take(&mut a, &mut b)\n";
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(
        error.contains("expected Iter[i64] from `g` at line 2, got Iter[i64] from `h` at line 3; a pipeline local holds one pipeline for its whole scope, even over the same source; bind the new pipeline to a new name"),
        "{error}"
    );
    assert!(!error.contains("choose the source"), "{error}");
}

#[test]
fn iteration_sources_require_iter_before_adapters() {
    for source in [
        "enumerate(range(3))",
        "zip(range(3), range(3))",
        "values.items()",
        "values.values()",
        "view",
    ] {
        let program = format!(
            "values = {{1: 2}}.unwrap()\nview = values.items()\nprint({source}.count()).unwrap()\n"
        );
        let error = support::check_source(&program).unwrap_err().to_string();
        assert!(error.contains("iter("), "{program}\n{error}");
    }
    output(
        r#"
def main() -> ():
    values = {1: 2}.unwrap()
    print(iter(enumerate(range(3))).count()).unwrap()
    print(iter(zip(range(3), range(3))).count()).unwrap()
    print(iter(values.items()).count()).unwrap()
    view = values.items()
    print(iter(view).count()).unwrap()
"#,
        "3\n3\n1\n1\n",
    );
}
