mod support;

fn arithmetic_program(source: &str) -> String {
    support::program(source).replacen(
        "def main() -> ():",
        "def main() -> Result[(), OverflowError[i64]]:",
        1,
    ) + "    Ok(())\n"
}

#[test]
fn generic_count_uses_one_reference_rule() {
    let output = support::run(
        r#"
def count_eq[T](values: &list[T], target: &T) -> Result[i64, OverflowError[i64]]:
    mut n = 0
    for v in values:
        if v == target:
            n = n + 1
    Ok(n)
class Point:
    x: i64
def main() -> Result[(), OverflowError[i64]]:
    nums = [1, 2, 1].unwrap()
    texts = ["a", "b", "a"].unwrap()
    target = 1
    text = "a"
    print(count_eq(&nums, &target)?).unwrap()
    print(count_eq(&texts, &text)?).unwrap()
    for v in &nums:
        print(*v).unwrap()
    print(&target == target).unwrap()
    print(target == &target).unwrap()
    points = [Point(1), Point(2), Point(1)].unwrap()
    point = Point(1)
    print(count_eq(&points, &point)?).unwrap()
    Ok(())
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "2\n2\n1\n2\n1\nTrue\nTrue\n2\n"
    );
}

#[test]
fn items_always_borrow_keys_and_values() {
    let output = support::run(
        r#"
def inspect[T](value: &T) -> ():
    print(value).unwrap()
def main() -> ():
    mut numbers = {"key": 3}.unwrap()
    for key, value in numbers.items():
        inspect(key)
        inspect(value)
        print(*value).unwrap()
    for key, value in &mut numbers.items():
        print(*key).unwrap()
        *value = 7
    print(numbers["key"]).unwrap()
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "key\n3\n3\nkey\n7\n"
    );
}

#[test]
fn other_borrowed_iterables_yield_shared_references() {
    let output = support::run(
        r#"
def read(value: &i64) -> ():
    print(value).unwrap()
def main() -> ():
    values = {9}.unwrap()
    interval = range(2)
    text = "ab"
    for value in &values:
        read(value)
    for value in &interval:
        read(value)
    for character in &text:
        print(*character).unwrap()
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "9\n0\n1\na\nb\n");
}

#[test]
fn tuple_targets_borrow_each_field_in_place() {
    let output = support::run(
        r#"
def first_above(pairs: &list[(i64, str)], floor: i64) -> &str:
    for n, s in pairs:
        if *n > floor:
            return s
    return &pairs[0][1]
def main() -> Result[(), OverflowError[i64]]:
    mut pairs = [(1, "one"), (2, "two"), (3, "three")].unwrap()
    for n, s in &pairs:
        print(*n, s).unwrap()
    for n, _ in &mut pairs:
        *n *= 10
    for n, s in &mut pairs[1:]:
        *n += len(s)
    for n, s in reversed(&pairs):
        print(*n, s).unwrap()
    print(first_above(&pairs, 15)).unwrap()
    points = {(2, 3)}.unwrap()
    for x, y in &points:
        print(*x * *y).unwrap()
    Ok(())
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "1 one\n2 two\n3 three\n35 three\n23 two\n10 one\ntwo\n6\n"
    );
}

#[test]
fn tuple_target_borrows_follow_the_element_borrow() {
    for (source, expected) in [
        (
            "mut pairs = [(1, 2)].unwrap()\nfor n, s in &mut pairs:\n    pairs.append((3, 4)).unwrap()\n    *n += 1",
            "conflicting borrow",
        ),
        (
            "mut pairs = [(1, 2)].unwrap()\nfor n, s in &mut pairs:\n    print(pairs[0]).unwrap()\n    *n += 1",
            "conflicting borrow",
        ),
        (
            "pairs = [(1, 2)].unwrap()\nfor n, s in &pairs:\n    *n += 1",
            "cannot borrow shared reference as mutable",
        ),
        (
            "mut pairs = [(1, 2)].unwrap()\nfor p in &mut pairs:\n    n, s = p\n    print(p).unwrap()\n    *n += 1",
            "conflicting borrow",
        ),
        (
            "pairs = [(1, 2)].unwrap()\nfor n, s, t in &pairs:\n    pass",
            "unpacking arity does not match tuple",
        ),
    ] {
        let error = support::check_diagnostic(&arithmetic_program(source));
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

#[test]
fn element_borrows_prevent_mutation_and_cannot_escape_temporary_slots() {
    for source in [
        "mut xs = [1].unwrap()\nfor value in &xs:\n    xs.append(2).unwrap()\n    print(value).unwrap()",
        "def escape(values: &range[i64]) -> &i64:\n    for value in values:\n        return value\n    escape(values)",
        "mut xs = [1].unwrap()\nfor value in &xs:\n    *value = 2",
    ] {
        assert!(support::check_source(source).is_err(), "{source}");
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn borrowed_iteration_adds_no_allocations() {
    let output = support::run(
        r#"
def main() -> Result[(), OverflowError[i64]]:
    values = [1, 2, 3].unwrap()
    numbers = {"a": 4, "b": 5}.unwrap()
    interval = range(2)
    text = "ab"
    mut total = 0
    print("__test_begin_no_allocations__").unwrap()
    for value in &values:
        total = total + value
    for key, value in numbers.items():
        total = total + value
    for value in &interval:
        total = total + value
    for character in &text:
        if character == "a":
            total = total + 1
    print("__test_end_no_allocations__").unwrap()
    print(total).unwrap()
    Ok(())
"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).ends_with("17\n"));
}

#[test]
fn mutable_targets_are_fresh_and_independent_of_iteration_state() {
    assert_eq!(
        support::run_file_stdout(
            r#"
def main() -> Result[(), IoError | AllocError | OverflowError[i64]]:
    entry = "outside"
    for mut entry in [" a ", " b "]?:
        entry = entry.strip()?
        print(entry)?
    print(entry)?
    for mut n in range(3):
        print(n)?
        n = 9
        continue
    for mut index, (mut word, count) in enumerate([(" a ", 3), (" b ", 4)]?):
        index += 10
        word = word.strip()?
        print(index, word, count)?
    for mut row in [[1]?, [2]?]?:
        row.append(8)?
        print(row)?
        row = [9]?
        print(row)?
    Ok(())
"#
        ),
        "a\nb\noutside\n0\n1\n2\n10 a 3\n11 b 4\n[1, 8]\n[9]\n[2, 8]\n[9]"
    );
}

#[test]
fn mutable_target_syntax_is_per_name() {
    for (source, message) in [
        ("for mut _ in range(2):\n    pass", "discarded loop target"),
        (
            "for mut (a, b) in [(1,2)].unwrap():\n    pass",
            "before each mutable loop name",
        ),
        (
            "for mut a, a in [(1,2)].unwrap():\n    pass",
            "duplicate unpacking binding",
        ),
        (
            "for mut a, b in [(1,2)].unwrap():\n    b = 4",
            "`b` is immutable",
        ),
        (
            "xs = [i for mut i in range(2)].unwrap()",
            "only supported in for statements",
        ),
        (
            "g = (i for mut i in range(2))",
            "only supported in for statements",
        ),
    ] {
        let error = support::check_diagnostic(source);
        assert!(error.contains(message), "{source}\n{error}");
    }
}

#[test]
fn shared_and_exclusive_loop_references_can_be_retargeted() {
    assert_eq!(
        support::run_file_stdout(
            r#"
class Node:
    n: i64
    child: Option[Box[Node]]

def update(nodes: &mut list[Node]) -> ():
    for mut node in nodes:
        match &mut node.child:
            case Some(child):
                node = child
            case Nothing:
                continue
        node.n = 5

def main() -> Result[(), IoError | AllocError]:
    xs = [11, 22]?
    for mut x in &xs:
        print(x)?
        x = &xs[0]
        print(x)?
    mut nodes = [Node(1, Some(Box(Node(2, Nothing))?))]?
    update(&mut nodes)
    print(nodes[0].n)?
    match &nodes[0].child:
        case Some(child):
            print(child.n)?
        case Nothing:
            pass
    Ok(())
"#
        ),
        "11\n11\n22\n11\n1\n5"
    );
}

#[test]
fn mutable_targets_keep_reference_and_ownership_checks() {
    for (source, message) in [
        (
            "def main() -> ():\n    for mut n in range(3):\n        n = i64.MAX\n        drop(n + 1)",
            "arithmetic can fail with OverflowError",
        ),
        (
            "xs = [1].unwrap()\nfor mut x in &xs:\n    *x = 2",
            "assignment requires an exclusive reference",
        ),
        (
            "xs = [1].unwrap()\ny = 2\nfor mut x in &xs:\n    x = &y",
            "owner it first borrowed",
        ),
        (
            "mut xs = [1].unwrap()\nfor mut x in &mut xs:\n    xs.clear()\n    *x = 1",
            "conflicting borrow",
        ),
        (
            "for mut x in [1].unwrap():\n    x = False",
            "expected i64, got bool",
        ),
        (
            "for mut x in [[1].unwrap()].unwrap():\n    drop(x)\n    print(x).unwrap()",
            "use of moved binding",
        ),
    ] {
        let error = support::check_diagnostic(source);
        assert!(error.contains(message), "{source}\n{error}");
    }
}

#[test]
fn mutable_targets_work_across_yield_and_with_paired_sources() {
    assert_eq!(
        support::run_file_stdout(
            r#"
def numbers() -> Generator[i64]:
    for mut n in range(2):
        n = 7
        yield n

def main() -> Result[(), IoError | AllocError | OverflowError[i64]]:
    for mut item in numbers():
        item += 1
        print(item)?
    for mut x, mut y in zip([1, 2]?, [4, 5]?):
        x += 2
        y += 3
        print(x, y)?
    mut counts = {"a": 1}?
    for key, mut value in (&mut counts).items():
        *value += 1
    print(counts)?
    Ok(())
"#
        ),
        "8\n8\n3 7\n4 8\n{\"a\": 2}"
    );
}

#[test]
fn replacing_owned_loop_targets_drops_each_value_once_on_continue_and_break() {
    let source = r#"
class Guard:
    n: i64
    def __del__(self) -> ():
        print(self.n).unwrap()

def main() -> ():
    for mut item in [Guard(1), Guard(2), Guard(3)].unwrap():
        if item.n == 1:
            item = Guard(4)
            continue
        item = Guard(5)
        break
    print("done").unwrap()
"#;
    assert_eq!(support::run_file_stdout(source), "1\n4\n2\n5\n3\ndone");
}
