mod support;
use std::process::Command;

#[test]
fn returned_mutable_method_receivers_keep_the_original_storage_and_loan() {
    run_views(
        r#"
def rows(table: &mut dict[str, set[str]]) -> Result[(), AllocError]:
    table.get_or_insert("a", set[str]()?)?.add("b")?
    Ok(())
class Counter:
    value: i64
    def set(self: &mut Counter, n: i64) -> ():
        self.value = n
def counter(c: &mut Counter) -> &mut Counter:
    print("receiver").unwrap()
    c
def number() -> i64:
    print("argument").unwrap()
    8
mut graph = dict[str, set[str]]().unwrap()
rows(&mut graph).unwrap()
print("b" in graph["a"]).unwrap()
mut c = Counter(0)
counter(&mut c).set(number())
print(c.value).unwrap()
"#,
        "True\nreceiver\nargument\n8\n",
    );
    run_views(
        r#"
class Cell:
    value: i64
    def keys(self: &mut Cell, n: i64) -> ():
        self.value = n
    def unwrap(self: &mut Cell) -> &mut i64:
        &mut self.value
    def assign[T](self: &mut Cell, unused: T, n: i64) -> ():
        self.value = n
def lend(c: &mut Cell) -> &mut Cell:
    c
mut c = Cell(0)
lend(&mut c).keys(4)
r = lend(&mut c).unwrap()
*r = 5
print(c.value).unwrap()
lend(&mut c).assign[str]("hello", 9)
print(c.value).unwrap()
"#,
        "5\n9\n",
    );
    reject_views(
        "def items(xs: &list[i64]) -> &list[i64]:\n    xs\nxs = [1].unwrap()\nitems(&xs).append(2).unwrap()",
        "mutation requires",
    );
    reject_views(
        "def items(xs: &mut list[i64]) -> &mut list[i64]:\n    xs\nmut xs = [1].unwrap()\nitems(&mut xs).append(xs[0]).unwrap()",
        "conflicting borrow",
    );
}

#[test]
fn computed_receiver_slots_follow_call_lifetimes() {
    let calls = "drop(rows(&mut values).count(3))\nrows(&mut values).clear()\n".repeat(260);
    run_views(
        &format!(
            "def rows(xs: &mut list[i64]) -> &mut list[i64]:\n    xs\nmut values = [3].unwrap()\n{calls}print(len(values)).unwrap()"
        ),
        "0\n",
    );
    run_views(
        r#"
@copy
class Cell:
    n: i64
    def owned(self: Cell) -> i64:
        self.n
    def generic[T](self: Cell, unused: T) -> i64:
        self.n
    def set(self: &mut Cell, n: i64) -> ():
        self.n = n
    def field(self: &mut Cell) -> &mut i64:
        &mut self.n
def lend(c: &mut Cell) -> &mut Cell:
    c
mut a = Cell(1)
mut b = Cell(7)
lend(&mut a).set(lend(&mut b).owned())
v = lend(&mut a).field()
lend(&mut b).set(8)
*v = 9
print(a.n, lend(&mut b).generic[i64](0)).unwrap()
"#,
        "9 8\n",
    );
    reject_views(
        "class Cell:\n    n: i64\n    def consume(self: Cell) -> i64:\n        self.n\ndef lend(c: &mut Cell) -> &mut Cell:\n    c\nmut c = Cell(1)\ndrop(lend(&mut c).consume())",
        "cannot move out of a reference",
    );
}

#[test]
fn indexed_borrows_keep_the_projection_origin_not_the_index_origin() {
    for (parameters, expression) in [
        ("xs: &[i64], other: &[i64]", "&other[index(xs)]"),
        ("xs: &i64, other: &[i64]", "&other[xs]"),
        ("xs: &list[i64], other: &list[i64]", "&other[index(xs)]"),
        ("xs: &mut [i64], other: &mut [i64]", "&mut other[index(xs)]"),
        ("xs: &[i64], other: &dict[i64, i64]", "&other[index(xs)]"),
        (
            "xs: &[i64], other: &list[list[i64]]",
            "&other[index(xs)][0]",
        ),
    ] {
        let result = if expression.starts_with("&mut") {
            "&mut i64"
        } else {
            "&i64"
        };
        reject_views(
            &format!(
                "def index(xs: &[i64]) -> i64:\n    0\ndef wrong({parameters}) -> {result}:\n    {expression}\n"
            ),
            "must originate",
        );
        reject_views(
            &format!(
                "def index(xs: &[i64]) -> i64:\n    0\ndef wrong({parameters}) -> Option[{result}]:\n    Some({expression})\n"
            ),
            "must originate",
        );
    }
    reject_views(
        "def index(xs: &[i64]) -> i64:\n    0\ndef forward(xs: &[i64]) -> &[i64]:\n    xs\ndef wrong(xs: &[i64], other: &[i64]) -> &i64:\n    &forward(other)[index(xs)]",
        "must originate",
    );
    // The original wrong-owner-drop reproduction must fail in the callee,
    // before the caller can observe storage freed under its returned reference.
    reject_views(
        "def index(xs: &[i64]) -> i64:\n    0\ndef wrong(xs: &[i64], other: &[i64]) -> &i64:\n    &other[index(xs)]\na = [1, 2].unwrap()\nb = [7, 8].unwrap()\nr = wrong(&a, &b)\ndrop(b)\nprint(*r).unwrap()",
        "must originate",
    );
    reject_views(
        "def index(xs: &[i64]) -> i64:\n    0\ndef local(xs: &[i64]) -> &i64:\n    other = [7].unwrap()\n    &other[index(xs)]",
        "must originate",
    );
}

#[test]
fn indexed_borrows_do_not_keep_the_index_arguments_borrowed() {
    run_views(
        r#"
def index(xs: &[i64]) -> i64:
    print(xs[0]).unwrap()
    0
def first(xs: &[i64], indices: &[i64]) -> &i64:
    &xs[index(indices)]
def first_mut(xs: &mut [i64], indices: &[i64]) -> &mut i64:
    &mut xs[index(indices)]
xs = [7, 8].unwrap()
indices = [1].unwrap()
r = first(&xs, &indices)
drop(indices)
print(*r).unwrap()
mut ys = [9].unwrap()
indices2 = [2].unwrap()
m = first_mut(&mut ys, &indices2)
drop(indices2)
*m = 10
print(*m).unwrap()
"#,
        "1\n7\n2\n10\n",
    );
    run_views(
        "def forward(xs: &[i64]) -> &[i64]:\n    print(0).unwrap()\n    xs\ndef index(xs: &[i64]) -> i64:\n    print(1).unwrap()\n    0\ndef first(xs: &[i64], indices: &[i64]) -> &i64:\n    &forward(xs)[index(indices)]\nxs = [7].unwrap()\nindices = [1].unwrap()\nr = first(&xs, &indices)\ndrop(indices)\nprint(*r).unwrap()",
        "0\n1\n7\n",
    );
    reject_views(
        "def index(xs: &[i64]) -> i64:\n    0\ndef first(xs: &[i64], indices: &[i64]) -> &i64:\n    &xs[index(indices)]\nxs = [7].unwrap()\nindices = [1].unwrap()\nr = first(&xs, &indices)\ndrop(xs)\nprint(*r).unwrap()",
        "use of moved binding",
    );
    // A call-produced view is evaluated first, so its existing address must
    // keep the owner borrowed through the index call rather than move later.
    reject_views(
        "def forward(xs: &[i64]) -> &[i64]:\n    xs\ndef index(xs: &mut list[i64]) -> i64:\n    xs.append(9).unwrap()\n    0\nmut xs = [7].unwrap()\nr = &forward(&xs)[index(&mut xs)]\nprint(*r).unwrap()",
        "conflicting borrow",
    );
    // Evaluate the index before taking an element address, exactly once even
    // when user code resizes the owner. Nested indices keep source order.
    run_views(
        "def index(xs: &mut list[i64]) -> i64:\n    xs.append(9).unwrap()\n    print(len(xs)).unwrap()\n    1\nmut xs = [7].unwrap()\nr = &xs[index(&mut xs)]\nprint(*r).unwrap()\ndef key(n: i64) -> i64:\n    print(n).unwrap()\n    0\nrows = [[5].unwrap()].unwrap()\np = &rows[key(1)][key(2)]\nprint(*p).unwrap()",
        "2\n9\n1\n2\n5\n",
    );
    run_views(
        "def index(xs: &mut list[str]) -> i64:\n    xs.append(\"b\").unwrap()\n    1\nmut xs = [\"a\"].unwrap()\nr = &xs[index(&mut xs)]\nprint(*r).unwrap()",
        "b\n",
    );
}

#[test]
fn nested_projection_views_keep_their_actual_owner() {
    reject_views(
        "def index(xs: &[i64]) -> i64:\n    0\ndef wrong(xs: &[i64], other: &list[list[i64]]) -> &[i64]:\n    &other[index(xs)][:]",
        "must originate",
    );
    run_views(
        "def index(xs: &[i64]) -> i64:\n    0\ndef first(xs: &list[list[i64]], indices: &[i64]) -> &[i64]:\n    &xs[index(indices)][:]\nxs = [[7].unwrap()].unwrap()\nindices = [1].unwrap()\nv = first(&xs, &indices)\ndrop(indices)\nprint(v[0]).unwrap()",
        "7\n",
    );
}

#[test]
fn temporary_argument_references_cannot_escape_the_full_expression() {
    reject(
        "def view(s: &str) -> &str:\n    s\nr = view(\"temporary\")\nprint(r).unwrap()\n",
        "temporary cannot be stored",
    );
    reject(
        "def view(s: &str) -> &str:\n    s\ndef bad(s: &str) -> &str:\n    view(\"temporary\")\n",
        "must originate",
    );
    reject(
        "def worker(s: &str) -> i64:\n    len(s)\nwith spawn(worker, \"temporary\").unwrap() as task:\n    print(task.join().unwrap()).unwrap()\n",
        "temporary cannot be stored",
    );
}

#[test]
fn direct_returned_fields_allow_disjoint_access_without_losing_conflicts() {
    run(
        r#"
class Point:
    x: i64
    y: i64
class Pair:
    left: Point
    right: Point
    def left_ref(self: &mut Pair) -> &mut Point:
        &mut self.left
mut pair = Pair(Point(1, 2), Point(3, 4))
left = pair.left_ref()
x = &mut left.x
pair.right.x = 7
*x = 9
print(x).unwrap()
print(pair).unwrap()
"#,
        "9\nPair(left=Point(x=9, y=2), right=Point(x=7, y=4))\n",
    );
    reject(
        r#"
class Pair:
    x: i64
    y: i64
def select(p: &mut Pair, which: bool) -> &mut i64:
    if which:
        return &mut p.x
    &mut p.y
mut pair = Pair(1, 2)
r = select(&mut pair, True)
pair.y = 3
print(r).unwrap()
"#,
        "conflicting borrow",
    );
}

#[test]
fn assignment_writes_through_a_returned_reference() {
    // Issue #598: `*f(...) = v` and `*f(...) op= v` need no named binding.
    run(
        r#"
def first(xs: &mut list[i64]) -> &mut i64:
    &mut xs[0]
def head(xs: &mut [i64]) -> &mut i64:
    &mut xs[0]
def name(xs: &mut list[str]) -> &mut str:
    &mut xs[1]
def bump(xs: &mut list[i64]) -> Result[(), OverflowError[i64]]:
    *first(xs) += 100
    Ok(())
class Counter:
    calls: i64
    n: i64
    def slot(self: &mut Counter) -> &mut i64:
        # Fixture-only: main starts calls at 0 and invokes slot exactly twice.
        # Keep the returned-reference ABI; these calls advance it only to 2.
        unchecked:
            self.calls += 1
        &mut self.n
def main() -> Result[(), OverflowError[i64]]:
    mut xs = [1, 2, 3].unwrap()
    *first(&mut xs) = 9
    *first(&mut xs) += 1
    *head(&mut xs[1:]) = 7
    *head(&mut xs[2:]) *= 4
    *(head(&mut xs[:2])) -= 1
    print(xs).unwrap()
    bump(&mut xs)?
    print(xs).unwrap()
    mut names = ["a", "b"].unwrap()
    *name(&mut names) = "zed"
    print(names).unwrap()
    mut c = Counter(0, 1)
    *c.slot() = 5
    *c.slot() += 2
    print(c.n, c.calls).unwrap()
    Ok(())
"#,
        "[9, 7, 12]\n[109, 7, 12]\n[\"a\", \"zed\"]\n7 2\n",
    );
}

#[test]
fn a_returned_reference_keeps_its_argument_borrowed_through_the_assignment() {
    for op in ["=", "+="] {
        reject(
            &format!(
                "def first(xs: &mut list[i64]) -> &mut i64:\n    &mut xs[0]\ndef main() -> Result[(), OverflowError[i64]]:\n    mut xs = [1, 2].unwrap()\n    *first(&mut xs) {op} xs[1]\n    Ok(())\n"
            ),
            "conflicting borrow",
        );
        reject(
            &format!(
                "def first(xs: &list[i64]) -> &i64:\n    &xs[0]\ndef main() -> Result[(), OverflowError[i64]]:\n    xs = [1, 2].unwrap()\n    *first(&xs) {op} 3\n    Ok(())\n"
            ),
            "assignment requires an exclusive reference",
        );
    }
}

fn run(source: &str, expected: &str) {
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("program");
    support::compile_source_to_executable(source, &executable)
        .unwrap_or_else(|e| panic!("{source}\n{e}"));
    let output = Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}
fn reject(source: &str, expected: &str) {
    let dir = tempfile::tempdir().unwrap();
    let error = support::compile_source_to_executable(source, &dir.path().join("program"))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(expected),
        "{source}\nexpected {expected}, got {error}"
    );
}

#[test]
fn functions_and_methods_return_borrows_of_their_parameter() {
    run(
        r#"
def identity(value: &mut i64) -> &mut i64:
    return &mut value
def view(value: &i64) -> &i64:
    value
class Pair:
    x: i64
    y: i64
    def x_ref(self: &mut Pair) -> &mut i64:
        &mut self.x
def main() -> Result[(), OverflowError[i64]]:
    mut pair = Pair(2, 3)
    x = pair.x_ref()
    *x = 5
    mut number = 7
    alias = identity(&mut number)
    *alias = *alias + 1
    print(*view(&number)).unwrap()
    print(pair.x).unwrap()
    Ok(())
"#,
        "8\n5\n",
    );
}

#[test]
fn return_paths_can_select_different_fields_of_one_origin() {
    run(
        r#"
class Pair:
    x: i64
    y: i64
def select(pair: &mut Pair, left: bool) -> &mut i64:
    if left:
        return &mut pair.x
    &mut pair.y
mut p = Pair(1, 2)
r = select(&mut p, False)
*r = 8
print(p).unwrap()
"#,
        "Pair(x=1, y=8)\n",
    );
}

#[test]
fn returned_borrows_preserve_conflicts_and_cannot_escape_owned_locals() {
    reject(
        "def bad() -> &i64:\n    value = 1\n    &value\n",
        "borrow from the first reference parameter",
    );
    reject(
        "def bad(input: &i64) -> &i64:\n    value = 1\n    &value\n",
        "must originate",
    );
    reject(
        "def bad(a: &i64) -> &mut i64:\n    &mut a\n",
        "which must be `&mut`",
    );
    reject(
        "def view(a: &i64) -> &i64:\n    a\nmut n = 1\nr = view(&n)\nn = 2\nprint(r).unwrap()\n",
        "conflicting borrow",
    );
    reject(
        "def view(a: &i64) -> &i64:\n    a\ndef bad(a: &i64) -> &i64:\n    n = 1\n    view(&n)\n",
        "must originate",
    );
}

#[test]
fn returned_projection_footprint_is_conservative_after_further_projection() {
    let source = r#"
class Point:
    x: i64
class Pair:
    left: Point
    right: Point
def right(pair: &mut Pair) -> &mut Point:
    &mut pair.right
mut pair = Pair(Point(1), Point(2))
r = right(&mut pair)
x = &mut r.x
pair.right.x = 9
print(x).unwrap()
"#;
    reject(source, "conflicting borrow");
}

#[test]
fn local_reference_bindings_can_be_returned_and_shared_returns_allow_reads() {
    run(
        r#"
def forward(a: &i64) -> &i64:
    r = &a
    return r
n = 9
r = forward(&n)
print(n).unwrap()
print(r).unwrap()
"#,
        "9\n9\n",
    );
}

/// A conditional's reference values join both owners, as an `if` block's
/// arms do (issue #897); a borrow in the condition is not the value's origin.
#[test]
fn conditional_reference_values_join_their_owners() {
    run(
        r#"
def view(value: &i64) -> &i64:
    value
left = 1
right = 2
print(*(view(&left) if False else view(&right))).unwrap()
"#,
        "2\n",
    );
    reject(
        r#"
mut a = [1].unwrap()
b = [2].unwrap()
r = &a[0] if len(b) > 5 else &b[0]
a.clear()
print(*r).unwrap()
"#,
        "an `if` or `match` value keeps the value of every arm borrowed",
    );
}

#[test]
fn temporary_receivers_lend_returned_references_for_their_full_expression() {
    // Issue #597: the temporary receiver lives to the end of the statement.
    run(
        r#"
class Point:
    x: i64
    name: str
    def view(self) -> &i64:
        &self.x
    def label(self) -> &str:
        &self.name
    def slot(self: &mut Point) -> &mut i64:
        &mut self.x
    def maybe(self) -> Option[&i64]:
        Some(&self.x)
    def __del__(self: &mut Point) -> ():
        print("drop", self.name).unwrap()
def make(n: i64, name: str) -> Point:
    Point(n, name)
def main() -> Result[(), OverflowError[i64]]:
    print("value", *Point(1, "a").view()).unwrap()
    print("after").unwrap()
    total = *make(2, "b").view() + len(make(3, "cd").label())
    print(total).unwrap()
    print(make(4, "e").label()).unwrap()
    print(*Point(5, "f").slot()).unwrap()
    print(Point(6, "g").maybe().is_some()).unwrap()
    Ok(())
"#,
        "value 1\ndrop a\nafter\ndrop cd\ndrop b\n4\ne\ndrop e\n5\ndrop f\nTrue\ndrop g\n",
    );
    // A receiver viewing a temporary collection lends its result too, and
    // the collection still destroys the element (issue #599).
    run(
        r#"
class Point:
    x: i64
    name: str
    def view(self) -> &i64:
        &self.x
    def __del__(self: &mut Point) -> ():
        print("drop", self.name).unwrap()
print(*[Point(7, "h")].unwrap()[0].view()).unwrap()
print("after").unwrap()
"#,
        "7\ndrop h\nafter\n",
    );
}

#[test]
fn references_from_temporary_receivers_cannot_outlive_the_statement() {
    let class = "class Point:\n    x: i64\n    def view(self) -> &i64:\n        &self.x\n    def maybe(self) -> Option[&i64]:\n        Some(&self.x)\n";
    for (body, expected) in [
        (
            "r = Point(1).view()\nprint(*r).unwrap()\n",
            "temporary cannot be stored",
        ),
        (
            "r = Point(1).maybe()\nprint(r.is_some()).unwrap()\n",
            "temporary cannot be stored",
        ),
        (
            "def bad(p: &Point) -> &i64:\n    Point(1).view()\n",
            "must originate",
        ),
        // The receiver views `a`; its loan would end before the result's use.
        (
            "def pick(p: &Point) -> &Point:\n    p\na = Point(1)\nprint(*pick(&a).view()).unwrap()\n",
            "bind the receiver to a name",
        ),
    ] {
        reject(&format!("{class}{body}"), expected);
    }
}

#[test]
fn the_first_reference_parameter_is_the_origin_of_a_returned_reference() {
    run(
        r#"
class Entry:
    name: str
    score: i64
def last_index(length: i64) -> i64:
    # Called only at the two score_of sites below, each with len(entries).
    # 0 <= length <= i64.MAX, so length - 1 lies in -1..i64.MAX-1.
    unchecked:
        length - 1
class Table:
    entries: list[Entry]
    def score_of(self: &mut Table, name: &str) -> &mut i64:
        mut i = 0
        while i < last_index(len(self.entries)):
            if self.entries[i].name == name:
                return &mut self.entries[i].score
            # i starts at 0; i < len(entries)-1 <= i64.MAX-1 bounds the step.
            unchecked:
                i = i + 1
        &mut self.entries[last_index(len(self.entries))].score
def lookup(scores: &dict[str, i64], key: &str) -> &i64:
    &scores[*key]
def main() -> Result[(), OverflowError[i64]]:
    mut table = Table([Entry("ada", 3), Entry("bob", 5)].unwrap())
    score = table.score_of("ada")
    *score = *score + 10
    print(table.entries[0].score).unwrap()
    scores = {"x": 4}.unwrap()
    mut name = "x"
    value = lookup(&scores, &name)
    name = "changed"
    print(value).unwrap()
    print(name).unwrap()
    Ok(())
"#,
        "13\n4\nchanged\n",
    );
}

#[test]
fn later_reference_arguments_are_released_after_the_call() {
    run(
        r#"
def add_into(target: &mut i64, amount: &i64) -> &mut i64:
    # Fixture-only: the sole call below has target=1 and amount=2, giving 3.
    # Preserve the returned-reference ABI, not a general arbitrary-input API.
    unchecked:
        *target = *target + *amount
    target
def main() -> Result[(), OverflowError[i64]]:
    mut total = 1
    mut step = 2
    result = add_into(&mut total, &step)
    step = 7
    *result = *result * 10
    print(total).unwrap()
    print(step).unwrap()
    Ok(())
"#,
        "30\n7\n",
    );
    // A temporary later argument does not prevent binding the result.
    run(
        r#"
def first(items: &list[i64], label: &str) -> &i64:
    &items[0]
items = [5, 6].unwrap()
value = first(&items, "label")
print(value).unwrap()
"#,
        "5\n",
    );
}

#[test]
fn a_returned_reference_cannot_originate_in_a_later_reference_parameter() {
    reject(
        "def pick(a: &i64, b: &i64) -> &i64:\n    b\n",
        "must originate from the first reference parameter",
    );
    reject(
        "def other(a: &i64, b: &i64) -> &i64:\n    a\ndef pick(a: &i64, b: &i64) -> &i64:\n    other(b, a)\n",
        "must originate from the first reference parameter",
    );
    reject(
        "class Pair:\n    x: i64\ndef pick(a: &Pair, b: &Pair) -> &i64:\n    &b.x\n",
        "must originate from the first reference parameter",
    );
    // `b` is exclusive, but the result must come from `a`, which is shared.
    reject(
        "def pick(a: &i64, b: &mut i64) -> &mut i64:\n    b\n",
        "which must be `&mut`",
    );
}

#[test]
fn the_origin_argument_stays_borrowed_and_temporary_origins_cannot_escape() {
    reject(
        "def pick(a: &i64, b: &i64) -> &i64:\n    a\nmut x = 1\ny = 2\nr = pick(&x, &y)\nx = 5\nprint(r).unwrap()\n",
        "conflicting borrow",
    );
    reject(
        "def pick(a: &mut i64, b: &i64) -> &mut i64:\n    a\nmut x = 1\nr = pick(&mut x, &x)\nprint(r).unwrap()\n",
        "conflicting borrow",
    );
    reject(
        "def view(a: &str, b: &str) -> &str:\n    a\nr = view(\"temporary\", \"other\")\nprint(r).unwrap()\n",
        "temporary cannot be stored",
    );
}

#[test]
fn recursive_lookups_with_a_key_parameter_reuse_the_frame() {
    run(
        r#"
class Node:
    value: i64
    next: Option[Box[Node]]
def find(node: &mut Node, key: &i64) -> &mut i64:
    if node.value == *key:
        return &mut node.value
    match &mut node.next:
        case Some(next):
            return find(next, key)
        case Nothing:
            return &mut node.value
def main() -> Result[(), OverflowError[i64]]:
    mut head = Node(0, Nothing)
    mut i = 1
    while i < 200000:
        head = Node(i, Some(Box(head).unwrap()))
        i = i + 1
    key = 5
    found = find(&mut head, &key)
    *found = 99
    print(*find(&mut head, &99)).unwrap()
    Ok(())
"#,
        "99\n",
    );
}

#[test]
fn generic_and_callable_signatures_use_the_same_origin_rule() {
    run(
        r#"
def first_of[T](a: &list[T], b: &list[T]) -> &list[T]:
    a
def apply(f: Callable[[&list[i64], &list[i64]], &list[i64]], x: &list[i64], y: &list[i64]) -> i64:
    len(f(x, y))
xs = [1, 2, 3].unwrap()
mut ys = [4].unwrap()
chosen = first_of(&xs, &ys)
reordered = first_of(b=&ys, a=&xs)
ys = [5, 6].unwrap()
print(len(chosen), len(reordered)).unwrap()
print(apply(first_of, &xs, &ys)).unwrap()
"#,
        "3 3\n3\n",
    );
}

// Issue #628: the diagnostic names the origin and the borrowed parameter.
#[test]
fn a_wrong_origin_names_both_parameters() {
    reject(
        "def pick(key: &str, items: &list[str]) -> &str:\n    &items[0]\n",
        "returned reference must originate from the first reference parameter, `key`; this one borrows `items`: make `items` the first reference parameter",
    );
    run(
        "def pick(items: &list[str], key: &str) -> &str:\n    &items[0]\nwords = [\"a\"].unwrap()\nprint(pick(&words, \"k\")).unwrap()\n",
        "a\n",
    );
}

// B11 / issue #1139, #1170: when the first reference parameter is not among
// the returned sources, multi-source returns still cannot be fixed by a simple
// reorder hint.
#[test]
fn different_return_sources_cannot_be_fixed_by_reordering() {
    let error = support::check_error(
        "def pick(key: &str, a: &str, b: &str, first: bool) -> &str:\n    a if first else b\n",
    );
    assert!(
        error.contains("first reference parameter, `key`"),
        "{error}"
    );
    assert!(error.contains("borrow `a` or `b`"), "{error}");
    assert!(!error.contains("make `"), "{error}");
}

#[test]
fn parameter_order_hints_require_a_valid_reordering() {
    for source in [
        "def pick(a: &str, b: &str = \"default\") -> &str:\n    b\n",
        "def pick(a: &str, b: &str) -> &str:\n    if len(a) > 0:\n        return b\n    pick(b, a)\n",
        "class Item:\n    name: str\n    def pick(self, b: &str) -> &str:\n        b\n",
    ] {
        let error = support::check_error(source);
        assert!(error.contains("this one borrows `b`"), "{source}\n{error}");
        assert!(!error.contains("make `"), "{source}\n{error}");
    }
}

#[test]
fn a_local_cannot_escape_even_after_a_wrong_parameter() {
    let error = support::check_error(
        "def pick(a: &str, b: &str, first: bool) -> &str:\n    if first:\n        return b\n    local = \"here\"\n    &local\n",
    );
    assert!(error.contains("`local` is owned by this call"), "{error}");
    assert!(!error.contains("make `"), "{error}");
}

#[test]
fn a_returned_conditional_reference_checks_each_origin() {
    run(
        "def pick(items: &list[str], c: bool) -> &str:\n    &items[0] if c else &items[1]\nwords = [\"a\", \"b\"].unwrap()\nprint(pick(&words, False)).unwrap()\n",
        "b\n",
    );
    reject(
        "def pick(key: &str, items: &list[str], other: &list[str], c: bool) -> &str:\n    &items[0] if c else &other[0]\n",
        "returned reference must originate from the first reference parameter, `key`; this one borrows `items`",
    );
    run(
        "def pick(items: &list[str], c: bool) -> &str:\n    if c:\n        return &items[0]\n    &items[1]\nwords = [\"a\", \"b\"].unwrap()\nprint(pick(&words, False)).unwrap()\n",
        "b\n",
    );
}

#[test]
fn returned_views_preserve_rows_text_and_mutability() {
    run_views(
        r#"
def tail[T](xs: &[T]) -> &[T]:
    &xs[1:]
def forward(xs: &[i64]) -> &[i64]:
    tail(xs)
def mutable_tail(xs: &mut [i64]) -> &mut [i64]:
    &mut xs[1:]
def text_tail(text: &strview) -> &strview:
    &text[1:]
def bytes_of(text: &str) -> &[u8]:
    text.as_bytes()
mut xs = [1, 2, 3].unwrap()
v = forward(&xs)
print(len(v), v[0], v[-1]).unwrap()
print(len(tail(tail(&xs)))).unwrap()
w = mutable_tail(&mut xs)
w[0] = 9
print(xs).unwrap()
text = "aé日"
s = text_tail(text)
print(s, len(s)).unwrap()
b = bytes_of(&text)
print(len(b), b[0]).unwrap()
"#,
        "2 2 3\n1\n[1, 9, 3]\né日 2\n6 97\n",
    );
}

#[test]
fn optional_and_fallible_views_keep_the_origin() {
    run_views(
        r#"
def maybe(xs: &[i64], present: bool) -> Option[&[i64]]:
    if present:
        return Some(&xs[1:])
    Nothing
def fallible(xs: &mut [i64]) -> Result[&mut [i64], str]:
    Ok(&mut xs[1:])
def text(s: &strview) -> Option[&strview]:
    Some(&s[1:])
mut xs = [1, 2, 3].unwrap()
v = maybe(&xs, True).unwrap()
print(len(v), v[0], maybe(&xs, False).is_none()).unwrap()
w = fallible(&mut xs).unwrap()
w[0] = 7
print(xs).unwrap()
s = "abc"
print(text(s).unwrap()).unwrap()
"#,
        "2 2 True\n[1, 7, 3]\nbc\n",
    );
}

const PICK: &str = "def pick(a: &strview, b: &strview, first: bool) -> &strview:\n    if first:\n        return a\n    b\n";

#[test]
fn shared_view_selection_forwards_both_inputs_in_source_order() {
    run_views(
        &format!(
            r#"
def forward(a: &strview, key: &strview, b: &strview) -> &strview:
    pick(b=b, first=key == "left", a=a)
{PICK}
def slice[T](a: &[T], b: &[T], first: bool) -> &[T]:
    if first:
        &a[1:]
    else:
        &b[:1]
def text() -> str:
    return "a temporary string"
mut a = "one"
mut b = "two"
mut key = "left"
t = forward(a, text(), b)
print(t, pick(a, text(), False)).unwrap()
s = forward(a, key, b)
key = "right"
print(s, forward(a, key, b), pick(a, a, False)).unwrap()
a = "after"
b = "last"
print(pick(a, "temp", False), pick("temp", b, False)).unwrap()
mut x = [1, 2, 3].unwrap()
mut y = [4, 5].unwrap()
print(slice(x, y, True)[0], slice(x, y, False)[0]).unwrap()
x.clear()
y.clear()
"#
        ),
        "two a temporary string\none two one\ntemp last\n2 4\n",
    );
}

#[test]
fn shared_view_selection_rejects_all_escaping_sources() {
    for body in [
        "def bad(a: &strview) -> &strview:\n    b = \"local\"\n    pick(a, b, True)",
        "def bad(a: &strview) -> &strview:\n    pick(\"local\", a, True)",
        "def bad(a: &strview) -> &strview:\n    pick(a, pick(a, \"local\", True), True)",
    ] {
        reject_views(&format!("{PICK}{body}\n"), "must originate");
    }
    for value in [
        "pick(a, text(), True)",
        "pick(text(), a, False)",
        "pick(a, pick(a, text(), True), True)",
        "pick(a, text(), True).as_bytes()",
    ] {
        reject_views(
            &format!(
                "{PICK}def text() -> str:\n    return \"temporary\"\na = \"owned\"\nheld = {value}\n"
            ),
            "temporary",
        );
    }
    reject_views(
        &format!("f = pick\n{PICK}"),
        "Callable cannot represent multiple",
    );
}

#[test]
fn shared_view_selection_checks_aliases_and_indirect_boundaries() {
    for value in [
        "&selected[:]",
        "selected.as_bytes()",
        "pick(selected, selected, True)",
        "Some(selected).unwrap()",
    ] {
        reject_views(
            &format!(
                "{PICK}mut b = \"owner\"\nselected = pick(\"fallback\", b, False)\nv = {value}\nb = \"moved\"\nprint(v).unwrap()"
            ),
            "conflicting borrow",
        );
    }
    for owner in ["a", "b"] {
        reject_views(
            &format!(
                "def pick[T](a: &[T], b: &[T], flag: bool) -> &[T]:\n    if flag:\n        return a\n    b\nmut a = [1].unwrap()\nmut b = [2].unwrap()\nv = pick(a, b, True)\n{owner}.clear()\nprint(v).unwrap()"
            ),
            "conflicting borrow",
        );
    }
    let indirect = format!(
        r#"
def apply(f: Callable[[&strview, &strview, bool], &strview], a: &strview, b: &strview) -> &strview:
    f(a, b, True)
def main() -> ():
    mut a = "one"
    mut b = "two"
    held = apply(pick, a, b)
    b = "changed"
    print(held).unwrap()
def only_a(a: &strview, b: &strview, flag: bool) -> &strview:
    a
{PICK}"#
    );
    assert!(support::check_error(&indirect).contains("Callable cannot represent multiple"));
    let single = indirect.replace("apply(pick,", "apply(only_a,");
    support::check_source(&single).unwrap();

    for result in ["selected", "&selected[1:]", "selected.as_bytes()"] {
        reject_views(
            &format!(
                "{PICK}a = \"one\"\nb = \"two\"\nmut c = \"three\"\nselected = pick(a, pick(b, c, False), False)\nv = {result}\nc = \"changed\"\nprint(v).unwrap()"
            ),
            "conflicting borrow",
        );
    }

    let dir = tempfile::tempdir().unwrap();
    support::write_file(
        &dir.path().join("raw.plentyi"),
        "pub extern def choose(a: &[i64] as strided, b: &[i64] as strided) -> &[i64] = \"choose\"\n",
    );
    let path = support::write_main(dir.path(), "import raw\ndef main() -> ():\n    pass\n");
    let error = plenty::check_file(&path, None).unwrap_err().to_string();
    assert!(error.contains("no supported C ABI return"), "{error}");
}

#[test]
fn shared_view_selection_follows_deep_forward_calls_and_repeated_aliases() {
    let mut source = String::new();
    for i in 0..100 {
        source.push_str(&format!(
            "def relay_{i}(a: &strview, b: &strview) -> &strview:\n    relay_{}(a, b)\n",
            i + 1
        ));
    }
    source.push_str(
        "def relay_100(a: &strview, b: &strview) -> &strview:\n    v0 = pick(a, b, True)\n",
    );
    for i in 0..32 {
        source.push_str(&format!("    v{} = pick(v{i}, v{i}, False)\n", i + 1));
    }
    source.push_str(&format!("    v32\n{PICK}mut b = \"owner\"\nv = relay_0(\"fallback\", b)\nb = \"moved\"\nprint(v).unwrap()"));
    let error = support::check_error(&source);
    assert!(error.contains("conflicting borrow"), "{error}");

    reject_views(
        "def cycle(a: &strview, b: &strview, flag: bool) -> &strview:\n    if flag:\n        return b\n    cycle(a, b, True)",
        "recursive call cannot infer",
    );
}

#[test]
fn shared_view_selection_across_modules_preserves_both_loans() {
    let dir = tempfile::tempdir().unwrap();
    support::write_file(&dir.path().join("labels.plenty"), &format!("pub {PICK}"));
    for origin in ["a", "b"] {
        let path = support::write_main(
            dir.path(),
            &format!(
                "import labels\ndef main() -> ():\n    mut a = \"a\"\n    mut b = \"b\"\n    x = labels.pick(a, b, False)\n    {origin} = \"new\"\n    print(x).unwrap()\n"
            ),
        );
        let error = plenty::check_file(&path, None).unwrap_err().to_string();
        assert!(error.contains("conflicting borrow"), "{error}");
    }
}

#[test]
fn returned_views_reject_escaping_and_conflicting_loans() {
    for source in [
        "def bad(xs: &[i64], other: &[i64]) -> &[i64]:\n    &other[:]",
        "def bad(xs: &[i64]) -> &[i64]:\n    local = [1].unwrap()\n    &local[:]",
        "def bad(xs: &[i64]) -> Option[&[i64]]:\n    local = [1].unwrap()\n    Some(&local[:])",
        "def bad(s: &strview) -> &strview:\n    local = \"short\"\n    &local[:]",
    ] {
        reject(source, "must originate");
    }
    reject(
        "def bad() -> &[i64]:\n    &([1].unwrap())[:]",
        "needs a reference parameter",
    );
    reject(
        "def bad(xs: &[i64]) -> &mut [i64]:\n    &mut xs[:]",
        "to be `&mut`",
    );
    let shared = "def tail(xs: &[i64]) -> &[i64]:\n    &xs[1:]\n";
    for action in ["xs.append(4).unwrap()", "xs = [4].unwrap()", "owned = xs"] {
        reject(
            &format!(
                "{shared}mut xs = [1, 2, 3].unwrap()\nv = tail(&xs)\n{action}\nprint(len(v)).unwrap()"
            ),
            "borrow",
        );
    }
    reject(
        &format!("{shared}v = tail([1, 2].unwrap())\nprint(len(v)).unwrap()"),
        "temporary cannot be stored",
    );
    reject(
        "def tail(xs: &mut [i64]) -> &mut [i64]:\n    &mut xs[1:]\nmut xs = [1, 2, 3].unwrap()\na = tail(&mut xs)\nb = tail(&mut xs)\na[0] = b[0]",
        "conflicting borrow",
    );
    reject(
        "def tail(s: &strview) -> &strview:\n    &s[1:]\nmut s = \"inline\"\nv = tail(s)\ns = \"moved\"\nprint(v).unwrap()",
        "borrowed",
    );
}

#[test]
fn returned_view_methods_callables_and_branch_results() {
    run_views(
        r#"
class Data:
    values: list[i64]
    def tail(self) -> &[i64]:
        &self.values[1:]
def choose(xs: &[i64], flag: bool) -> &[i64]:
    if flag:
        &xs[1:]
    else:
        &xs[2:]
def apply(f: Callable[[&[i64], bool], &[i64]], xs: &[i64]) -> &[i64]:
    f(xs, True)
def get(xs: &[i64]) -> Option[&[i64]]:
    Some(choose(xs, False))
def propagate(xs: &[i64]) -> Option[&[i64]]:
    v = get(xs)?
    Some(v)
def extract(xs: Option[&[i64]]) -> &[i64]:
    xs.unwrap()
def select(xs: &[i64], n: i64) -> &[i64]:
    match n:
        case 0:
            &xs[:1]
        case _:
            &xs[1:]
xs = [1, 2, 3].unwrap()
v = apply(choose, &xs)
print(v[0], len(choose(&xs, False))).unwrap()
match propagate(&xs):
    case Some(w):
        print(w[0], len(w)).unwrap()
    case Nothing:
        pass
data = Data([4, 5, 6].unwrap())
w = data.tail()
print(w[0], len(data.tail())).unwrap()
held = Some(&xs[:])
whole = extract(held)
piece = select(&xs, 1)
fallback = get(&xs).unwrap_or(&xs[:])
print(len(whole), piece[0], fallback[0]).unwrap()
"#,
        "2 1\n3 1\n5 2\n3 2 3\n",
    );
}

#[test]
fn view_wrappers_do_not_enable_storage_or_extra_origins() {
    for source in [
        "def bad(xs: &[i64]) -> Option[Option[&[i64]]]:\n    Some(Some(xs))",
        "xs = [1, 2].unwrap()\nv = Some(Some(&xs[:]))",
        "class Holder:\n    values: Option[&[i64]]",
        "def bad(xs: &[i64]) -> Result[(), &[i64]]:\n    Err(xs)",
    ] {
        reject(source, "cannot");
    }
    reject(
        "def get(xs: &[i64], ys: &[i64]) -> Option[&[i64]]:\n    Some(&ys[:])",
        "must originate",
    );
    reject(
        "def get(xs: &[i64]) -> Option[&[i64]]:\n    Some(xs)\nv = get([1].unwrap())\nprint(v.unwrap()[0]).unwrap()",
        "temporary cannot be stored",
    );
    reject(
        "def get(xs: &mut [i64]) -> Option[&mut [i64]]:\n    Some(xs)\nmut xs = [1, 2].unwrap()\nv = get(&mut xs)\nxs.append(3).unwrap()\nprint(len(v.unwrap())).unwrap()",
        "borrow",
    );
    reject(
        "def tail(xs: &[i64]) -> &[i64]:\n    &xs[1:]\ndef inspect(xs: &[i64], n: i64) -> ():\n    pass\ndef change(xs: &mut list[i64]) -> i64:\n    xs.append(4).unwrap()\n    0\nmut xs = [1, 2].unwrap()\ninspect(tail(&xs), change(&mut xs))",
        "borrow",
    );
    reject(
        "def tail(xs: &[i64]) -> &[i64]:\n    &xs[1:]\ndef change(xs: &mut list[i64]) -> i64:\n    xs.append(4).unwrap()\n    0\nmut xs = [1, 2].unwrap()\nprint(tail(&xs), change(&mut xs)).unwrap()",
        "borrow",
    );
}

#[test]
fn returned_views_retain_bounds_checks() {
    let source = support::program(
        "def tail(xs: &[i64]) -> Option[&[i64]]:\n    Some(&xs[1:])\nxs = [1, 2, 3].unwrap()\nv = tail(&xs).unwrap()\nprint(v[2]).unwrap()",
    );
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("program");
        plenty::compile_source_to_executable_with_options(
            &source,
            &executable,
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .unwrap();
        let output = Command::new(executable).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "optimize={optimize}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("index out of bounds: index 2, length 2"),
            "optimize={optimize}: {error}"
        );
    }
}

#[test]
fn capturing_closures_cannot_return_loan_carrying_values() {
    for capture in ["[xs]", "[&xs]", "once [xs]", "once [&xs]", "once "] {
        for (output, body) in [
            ("&[i64]", "&xs[:]"),
            ("Option[&[i64]]", "Some(&xs[:])"),
            ("Result[&[i64], AllocError]", "Ok(&xs[:])"),
        ] {
            let body = if capture == "once " {
                body.replace("xs", "unused")
            } else {
                body.to_owned()
            };
            reject_views(
                &format!(
                    "xs = [11, 22, 33].unwrap()\nf = def {capture}(unused: &[i64]) -> {output}:\n    {body}\ndummy = [1].unwrap()\nv = f(&dummy)\ndrop(f)\nprint(v).unwrap()"
                ),
                "capturing or one-shot closures cannot return references or yield yet",
            );
        }
    }
    // Inline pipeline callbacks have a separate environment-splicing path.
    reject_views(
        "xs = [1, 2].unwrap()\np = iter(&xs).map(def [&xs](n: &i64) -> Option[&[i64]]: Some(&xs[:]))\ndrop(p)",
        "capturing or one-shot closures cannot return references or yield yet",
    );
    run_views(
        "xs = [1, 2].unwrap()\nf = def (xs: &[i64]) -> &[i64]:\n    xs\nprint(f(&xs)).unwrap()",
        "[1, 2]\n",
    );
}

#[test]
fn returned_views_are_observed_and_iterated_after_type_inference() {
    run_views(
        r#"
def tail[T](xs: &[T]) -> &[T]:
    &xs[1:]
def maybe(xs: &[i64]) -> Option[&[i64]]:
    Some(xs)
def result(xs: &[i64]) -> Result[&[i64], AllocError]:
    Ok(xs)
def text[T](s: &str, unused: T) -> Option[&strview]:
    Some(&s[1:])
xs = [1, 2, 3].unwrap()
print(&tail(&xs)).unwrap()
for x in tail(&xs):
    print(*x).unwrap()
for x in &tail(&xs):
    print(*x).unwrap()
for x in tail(&[4, 5, 6].unwrap()):
    print(*x).unwrap()
for x in maybe(&xs).unwrap():
    print(*x).unwrap()
for x in result(&xs).unwrap():
    print(*x).unwrap()
s = "aéλ"
for c in text(&s, 0).unwrap():
    print(c).unwrap()
for c in &text(&s, 0).unwrap():
    print(c).unwrap()
"#,
        "[2, 3]\n2\n3\n2\n3\n5\n6\n1\n2\n3\n1\n2\n3\né\nλ\né\nλ\n",
    );
    for method in ["keys", "values", "items"] {
        reject_views(
            &format!(
                "def tail[T](xs: &[T]) -> &[T]:\n    &xs[1:]\nxs = [1, 2].unwrap()\ndrop(tail(&xs).{method}())"
            ),
            "requires a dictionary",
        );
        let names = if method == "items" { "k, v" } else { "v" };
        reject_views(
            &format!(
                "def tail[T](xs: &[T]) -> &[T]:\n    &xs[1:]\nxs = [1, 2].unwrap()\nfor {names} in tail(&xs).{method}():\n    pass"
            ),
            "requires a dictionary",
        );
    }
    // Retrying an inferred binary operand saves its descriptor in a hidden
    // binding; it must save the loan as well, even for unsupported operators.
    for operator in ["<", "+"] {
        reject_views(
            &format!(
                "def tail[T](xs: &[T]) -> &[T]:\n    &xs[1:]\nxs = [1, 2].unwrap()\nprint(tail(&xs) {operator} tail(&xs)).unwrap()"
            ),
            "slice views support",
        );
    }
}

#[test]
fn named_exclusive_view_returns_preserve_descriptor_and_iteration_loans() {
    run_views(
        r#"
def forward[T](xs: &mut [T]) -> &mut [T]:
    xs
def maybe(xs: &mut [i64]) -> Option[&mut [i64]]:
    Some(xs)
def result(xs: &mut [i64]) -> Result[&mut [i64], AllocError]:
    Ok(xs)
mut xs = [1, 2, 3].unwrap()
v = forward(&mut xs)
v[0] = 4
for x in forward(&mut xs):
    *x = 5
for x in &mut forward(&mut xs):
    *x = 6
for x in maybe(&mut xs).unwrap():
    *x = 7
for x in result(&mut xs).unwrap():
    *x = 8
print(xs).unwrap()
for x in &forward(&mut xs):
    print(*x).unwrap()
xs.append(9).unwrap()
print(xs).unwrap()
"#,
        "[8, 8, 8]\n8\n8\n8\n[8, 8, 8, 9]\n",
    );
    for call in [
        "forward(&mut xs)",
        "maybe(&mut xs).unwrap()",
        "result(&mut xs).unwrap()",
    ] {
        for conflict in [
            "xs.append(4).unwrap()",
            "drop(xs)",
            "other = forward(&mut xs)\n    print(len(other)).unwrap()",
        ] {
            reject_views(
                &format!(
                    "def forward[T](xs: &mut [T]) -> &mut [T]:\n    xs\ndef maybe(xs: &mut [i64]) -> Option[&mut [i64]]:\n    Some(xs)\ndef result(xs: &mut [i64]) -> Result[&mut [i64], AllocError]:\n    Ok(xs)\nmut xs = [1, 2, 3].unwrap()\nfor x in {call}:\n    {conflict}\n    *x = 9"
                ),
                if conflict == "drop(xs)" {
                    "moved"
                } else {
                    "borrow"
                },
            );
        }
    }
    reject_views(
        "def tail[T](xs: &[T]) -> &[T]:\n    &xs[1:]\nmut xs = [1, 2].unwrap()\nfor x in tail(&xs):\n    xs.append(3).unwrap()\n    print(*x).unwrap()",
        "borrow",
    );
    reject_views(
        "def forward[T](xs: &mut [T]) -> &mut [T]:\n    xs\nmut xs = [1, 2].unwrap()\nfor x in &forward(&mut xs):\n    *x = 9",
        "exclusive reference",
    );
}

fn reject_views(source: &str, expected: &str) {
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let program = if source.lines().any(|line| line.starts_with("export def ")) {
            format!("{source}\ndef main() -> ():\n    pass\n")
        } else {
            support::program(source)
        };
        let error = plenty::compile_source_to_executable_with_options(
            &program,
            &dir.path().join("program"),
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .err()
        .unwrap_or_else(|| panic!("optimize={optimize}: unexpectedly accepted: {source}"))
        .to_string();
        assert!(!error.contains("__plenty_receiver_"), "{error}");
        assert!(
            error.contains(expected),
            "optimize={optimize}: {source}\nexpected {expected}, got {error}"
        );
    }
}

fn run_views(source: &str, expected: &str) {
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("program");
        plenty::compile_source_to_executable_with_options(
            &support::program(source),
            &executable,
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("optimize={optimize}: {source}\n{error}"));
        let output = Command::new(executable).output().unwrap();
        assert!(
            output.status.success(),
            "optimize={optimize}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "optimize={optimize}"
        );
    }
}

#[test]
fn view_classes_borrow_fields_and_forward_one_checked_origin() {
    run_views(
        r#"
class Cursor:
    data: &[i64]
    position: i64
    def remaining(self: &Cursor) -> &[i64]:
        &self.data[self.position:]
def forward(data: &[i64]) -> Cursor:
    Cursor(data, 1)
xs = [7, 8, 9].unwrap()
cursor = forward(&xs)
print(cursor.data[0], cursor.remaining()[0]).unwrap()
"#,
        "7 8\n",
    );
}

#[test]
fn view_class_fields_require_the_constructor_origin() {
    reject_views(
        r#"
class Wrong:
    data: &[i64]
    def __init__(self, first: &[i64], second: &[i64]) -> ():
        self.data = second
"#,
        "must originate",
    );
}

#[test]
fn view_classes_consuming_parameters_forward_data_not_record_state() {
    run_views(
        r#"
class View:
    data: &[i64]
def consume(view: View) -> &[i64]:
    view.data
xs = [5, 6].unwrap()
print(consume(View(&xs))[1]).unwrap()
"#,
        "6\n",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
    position: i64
def consume(view: View) -> &i64:
    &view.position
"#,
        "must originate",
    );
}

#[test]
fn view_class_rejections_protect_origin_receiver_and_fixed_fields() {
    let declaration = "class View:\n    data: &[i64]\n    position: i64\n    def remaining(self: &View) -> &[i64]:\n        self.data\n";
    for (body, expected) in [
        (
            "xs = [1].unwrap()\nv = View(&xs, 0)\ndrop(xs)\nprint(v.data[0]).unwrap()",
            "moved binding",
        ),
        (
            "xs = [1].unwrap()\nv = View(&xs, 0)\nr = v.remaining()\ndrop(v)\nprint(r[0]).unwrap()",
            "conflicting borrow",
        ),
        (
            "xs = [1].unwrap()\nmut v = View(&xs, 0)\nv.data = &xs\n",
            "fixed after initialization",
        ),
        (
            "xs = [1].unwrap()\nmut v = View(&xs, 0)\nr = replace(v.data, &xs)\n",
            "fixed after initialization",
        ),
        (
            "xs = [1].unwrap()\nv = View(&xs, 0)\nitems = [v].unwrap()\n",
            "view classes",
        ),
        (
            "def suspend(v: View) -> Generator[i64]:\n    yield v.position\n",
            "generator frames",
        ),
    ] {
        reject_views(&format!("{declaration}{body}"), expected);
    }
    for source in [
        "class Wrong:\n    data: &[i64]\n    def __init__(self, data: &[i64]) -> ():\n        self.data = data\n        self.data = data\n",
        "class Wrong:\n    data: &[i64]\n    def __init__(self, data: &[i64]) -> ():\n        for i in range(2):\n            self.data = data\n",
    ] {
        reject_views(source, "borrowed fields");
    }
}

#[test]
fn view_classes_exclusive_fields_reborrow_without_rebinding() {
    run_views(
        r#"
class Edit:
    data: &mut [i64]
    def update(self: &mut Edit) -> ():
        self.data[0] = 9
mut xs = [1, 2].unwrap()
mut view = Edit(&mut xs)
view.update()
print(view.data[0]).unwrap()
print(xs[0]).unwrap()
"#,
        "9\n9\n",
    );
}

const REFERENCE_FIELDS: &str = r#"
class Leaf:
    v: i64
    def set(self: &mut Leaf, v: i64) -> ():
        self.v = v
    def copy_from(self: &mut Leaf, other: &Leaf) -> ():
        self.v = other.v
class Context:
    n: i64
    leaf: Leaf
    other: Leaf
    xs: list[i64]
    def set(self: &mut Context, n: i64) -> ():
        self.n = n
    def put[T](self: &mut Context, n: i64, x: T) -> T:
        self.n = n
        x
    def peek(self: &Context) -> i64:
        self.n
    def lend(self: &mut Context) -> &mut Leaf:
        &mut self.leaf
    def meet(self: &mut Context, bus: &Bus) -> ():
        ()
class Bus:
    context: &mut Context
    k: i64
class Reader:
    context: &Context
class Slot:
    at: &mut i64
def same(bus: &Bus) -> &Bus:
    bus
def same_reader(reader: &Reader) -> &Reader:
    reader
"#;

// Issue #1124.
#[test]
fn exclusive_reference_fields_reborrow_for_methods_and_writes() {
    let through_reference = r#"
def go(bus: &mut Bus) -> ():
    bus.context.set(3)
    print(bus.context.n, bus.context.peek()).unwrap()
    bus.context.set(bus.context.n | bus.k)
    print(bus.context.put(5, "a"), bus.context.put[str](6, "b")).unwrap()
    bus.context.n |= 8
    bus.context.leaf.set(4)
    bus.context.leaf.v = bus.context.leaf.v | 8
    bus.context.other.copy_from(&bus.context.leaf)
    leaf = &bus.context.leaf
    bus.context.other.v = leaf.v | 1
    print(leaf.v).unwrap()
    print(replace(bus.context.leaf, Leaf(1)).v).unwrap()
    bus.context.lend().set(2)
    bus.context.xs.append(7).unwrap()
    bus.context.xs[0] = 6
mut c = Context(0, Leaf(0), Leaf(0), [1].unwrap())
mut bus = Bus(&mut c, 1)
go(&mut bus)
print(c.n, c.leaf.v, c.other.v, c.xs).unwrap()
"#;
    run_views(
        &format!("{REFERENCE_FIELDS}{through_reference}"),
        "3 3\na b\n12\n12\n14 2 13 [6, 7]\n",
    );
    run_views(
        &format!(
            "{REFERENCE_FIELDS}{}",
            r#"
mut c = Context(0, Leaf(0), Leaf(0), [1].unwrap())
mut bus = Bus(&mut c, 1)
bus.context.set(bus.k)
bus.context.set(bus.context.n | 2)
bus.context.leaf.set(bus.context.peek())
print(c.n, c.leaf.v).unwrap()
reader = Reader(&c)
print(reader.context.n, reader.context.peek(), reader.context.leaf.v).unwrap()
mut slot = Slot(&mut c.n)
*slot.at = 4
*slot.at |= 1
print(*slot.at).unwrap()
print(c.n).unwrap()
"#
        ),
        "3 3\n3 3 3\n5\n5\n",
    );
}

#[test]
fn reference_fields_do_not_extend_a_holders_access() {
    let shared_holder = "exclusive field `context` is reached through the shared reference `bus`";
    for (holder, statement, expected) in [
        ("bus: &Bus", "bus.context.set(1)", shared_holder),
        ("bus: &Bus", "bus.context.n = 1", shared_holder),
        ("bus: &Bus", "bus.context.leaf.set(1)", shared_holder),
        (
            "bus: &Bus",
            "bus.context.xs.append(1).unwrap()",
            shared_holder,
        ),
        ("bus: Bus", "bus.context.set(1)", "requires a mut binding"),
        (
            "bus: &mut Reader",
            "bus.context.set(1)",
            "`context` holds a shared reference",
        ),
        (
            "bus: &mut Bus",
            "bus.context.meet(bus)",
            "conflicting borrow",
        ),
        (
            "bus: &mut Bus",
            "leaf = &bus.context.leaf\n    bus.context.set(1)\n    print(leaf.v).unwrap()",
            "conflicting borrow",
        ),
        (
            "bus: &mut Bus",
            "leaf = bus.context.lend()\n    bus.context.leaf.v = 1\n    leaf.set(1)",
            "conflicting borrow",
        ),
        (
            "bus: &mut Bus",
            "leaf = bus.context.leaf",
            "cannot move out",
        ),
        (
            "bus: &Bus",
            "same(bus).context.set(1)",
            "exclusive field `context` is reached through a shared reference",
        ),
        (
            "reader: &Reader",
            "same_reader(reader).context.set(1)",
            "`context` holds a shared reference",
        ),
    ] {
        reject_views(
            &format!("{REFERENCE_FIELDS}def go({holder}) -> ():\n    {statement}\n"),
            expected,
        );
    }
}

#[test]
fn view_classes_standard_success_wrappers_preserve_complete_records() {
    run_views(
        r#"
class View:
    data: &[i64]
    label: str
def optional(data: &[i64]) -> Option[View]:
    Some(View(data, "payload"))
def fallible(data: &[i64]) -> Result[View, IoError]:
    Ok(View(data, "fallible"))
xs = [3, 4].unwrap()
v = optional(&xs).unwrap()
print(v.data[1], v.label).unwrap()
w = fallible(&xs).unwrap()
print(w.data[0], w.label).unwrap()
"#,
        "4 payload\n3 fallible\n",
    );
    for (result, expression) in [
        ("Option[Option[View]]", "Some(Some(View(data, 0)))"),
        ("Result[(), View]", "Err(View(data, 0))"),
    ] {
        reject_views(
            &format!(
                "class View:\n    data: &[i64]\n    n: i64\ndef bad(data: &[i64]) -> {result}:\n    {expression}\n"
            ),
            "references",
        );
    }
}

#[test]
fn view_classes_shared_copy_generic_forwarding_and_same_origin_holders() {
    run_views(
        r#"
@copy
class View:
    data: &[i64]
    position: i64
def identity[T](value: T) -> T:
    value
xs = [5, 6].unwrap()
mut v = identity(View(&xs, 0))
w = v
v = View(&xs, 1)
print(w.data[w.position], v.data[v.position]).unwrap()
"#,
        "5 6\n",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
a = [1].unwrap()
b = [2].unwrap()
mut v = View(&a)
v = View(&b)
print(v.data[0]).unwrap()
"#,
        "owner it first borrowed",
    );
}

#[test]
fn view_classes_strict_method_results_borrow_the_whole_receiver() {
    reject_views(
        r#"
class View:
    data: &[i64]
    position: i64
    def remaining(self: &View) -> &[i64]:
        self.data
xs = [1].unwrap()
mut v = View(&xs, 0)
r = v.remaining()
v.position = 1
print(r[0]).unwrap()
"#,
        "conflicting borrow",
    );
}

#[test]
fn view_classes_scoped_workers_hold_the_external_source_until_scope_exit() {
    run_views(
        r#"
class View:
    data: &[i64]
def worker(v: View) -> i64:
    v.data[0]
xs = [7].unwrap()
with spawn(worker, View(&xs)).unwrap() as task:
    print(task.join()).unwrap()
print(xs[0]).unwrap()
"#,
        "7\n7\n",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
def worker(v: View) -> i64:
    v.data[0]
mut xs = [7].unwrap()
with spawn(worker, View(&xs)).unwrap() as task:
    task.join()
    xs.append(8).unwrap()
"#,
        "borrow",
    );
}

#[test]
fn view_classes_owned_fields_cleanup_on_success_and_partial_failure() {
    run_views(
        r#"
@copy
enum Problem:
    Failed
class Token:
    name: str
    def __del__(self) -> ():
        print(self.name).unwrap()
class View:
    data: &[i64]
    token: Token
    def __init__(self, data: &[i64], fail: bool) -> Result[(), Problem]:
        self.token = Token("drop")
        self.data = data
        if fail:
            return Err(Problem.Failed)
        Ok(())
xs = [3].unwrap()
drop(View(&xs, True))
v = View(&xs, False).unwrap()
print(v.data[0]).unwrap()
drop(v)
print(xs[0]).unwrap()
"#,
        "drop\n3\ndrop\n3\n",
    );
}

#[test]
fn view_classes_two_shared_fields_and_direct_projection_bindings() {
    run_views(
        r#"
class Pair:
    left: &[i64]
    right: &[i64]
    def __init__(self, data: &mut [i64]) -> ():
        self.left = &data[:1]
        self.right = &data[1:]
mut xs = [1, 2].unwrap()
pair = Pair(&mut xs)
r = pair.right
print(pair.left[0], r[0]).unwrap()
xs[0] = 9
print(xs[0]).unwrap()
"#,
        "1 2\n9\n",
    );
}

#[test]
fn view_classes_reject_temporary_storage_and_suspended_locals() {
    reject_views(
        r#"
class View:
    data: &[i64]
def owned() -> list[i64]:
    [1].unwrap()
v = View(&owned())
print(v.data[0]).unwrap()
"#,
        "temporary cannot be stored",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
def suspended(data: &[i64]) -> Generator[i64]:
    v = View(data)
    yield 0
    yield v.data[0]
"#,
        "across yield",
    );
}

#[test]
fn view_classes_forbidden_storage_and_permissions_are_explicit() {
    for ty in [
        "list[View]",
        "dict[i64, View]",
        "tuple[View, i64]",
        "Box[View]",
        "Shared[View]",
    ] {
        reject_views(
            &format!("class View:\n    data: &[i64]\ndef bad(value: {ty}) -> ():\n    pass\n"),
            "view classes",
        );
    }
    for body in [
        "class Owner:\n    view: View\n",
        "class Owner:\n    view: Box[View]\n",
        "class Owner:\n    view: Option[View]\n",
        "class Owner:\n    view: tuple[View, i64]\n",
        "class Owner:\n    view: Option[tuple[View, i64]]\n",
        "enum Choice:\n    One(View)\n",
        "class Indirect:\n    data: &View\n",
    ] {
        reject_views(
            &format!("class View:\n    data: &[i64]\n{body}"),
            if body.contains("&View") {
                "ordinary non-borrowing"
            } else if body.contains("Option[View]") {
                "cannot be stored"
            } else {
                "view classes"
            },
        );
    }
    reject_views(
        "class Bad:\n    left: &mut [i64]\n    right: &[i64]\n",
        "exactly one exclusive",
    );
    reject_views(
        "class Pair:\n    left: &[i64]\n    right: &[i64]\n",
        "explicit initializer taking one borrowed origin",
    );
    reject_views(
        "@copy\nclass Bad:\n    data: &mut [i64]\n",
        "cannot be @copy",
    );
    reject_views(
        "class Bad:\n    data: &[i64]\n    def __del__(self) -> ():\n        pass\n",
        "lifecycle hooks",
    );
    reject_views("@serial\nclass Bad:\n    data: &[i64]\n", "serialization");
    reject_views(
        "class View:\n    data: &[i64]\nexport def bad(view: View) -> () = \"view_bad\":\n    pass\n",
        "C export",
    );
    reject_views(
        r#"
class View:
    data: &mut [i64]
def change(view: &View) -> ():
    view.data[0] = 2
"#,
        "shared",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
def change(view: &mut View, data: &[i64]) -> ():
    *view = View(data)
"#,
        "through a reference",
    );
}

#[test]
fn view_classes_constructor_origin_uses_parameter_order_and_later_loans_end() {
    run_views(
        r#"
class View:
    data: &[i64]
    def __init__(self, data: &[i64], unused: &[i64]) -> ():
        self.data = data
a = [4].unwrap()
b = [9].unwrap()
v = View(unused=&b, data=&a)
drop(b)
print(v.data[0]).unwrap()
"#,
        "4\n",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
    def __init__(self, first: &[i64], other: &[i64]) -> ():
        self.data = &other[index(first):]
def index(data: &[i64]) -> i64:
    0
"#,
        "must originate",
    );
}

#[test]
fn view_classes_borrowed_closures_keep_receiver_and_source() {
    run_views(
        r#"
class View:
    data: &[i64]
xs = [4].unwrap()
v = View(&xs)
job = def [&v]() -> i64:
    v.data[0]
print(job()).unwrap()
"#,
        "4\n",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
xs = [4].unwrap()
v = View(&xs)
job = def [v]() -> i64:
    v.data[0]
print(job()).unwrap()
"#,
        "cannot be captured",
    );
}

#[test]
fn view_classes_exclusive_named_constructor_keeps_declared_origin_permission() {
    run_views(
        r#"
class Edit[T]:
    data: &mut [T]
    def __init__(self, data: &mut [T], unused: &[T]) -> ():
        self.data = data
mut a = [4].unwrap()
b = [9].unwrap()
mut v = Edit[i64](unused=&b, data=&mut a)
drop(b)
v.data[0] = 8
print(a[0]).unwrap()
"#,
        "8\n",
    );
}

#[test]
fn view_classes_text_and_nonflat_wrapped_records_relocate_owned_state() {
    run_views(
        r#"
class Text:
    data: &strview
class View:
    data: &[i64]
    state: range
def make(data: &[i64]) -> Option[View]:
    Some(View(data, range(3)))
text = "aé界"
t = Text(&text)
print(t.data).unwrap()
xs = [8].unwrap()
v = make(&xs).unwrap()
for n in v.state:
    print(n, v.data[0]).unwrap()
"#,
        "aé界\n0 8\n1 8\n2 8\n",
    );
    reject_views(
        r#"
class Text:
    data: &strview
mut text = "abc"
v = Text(&text)
text = "def"
print(v.data).unwrap()
"#,
        "borrow",
    );
}

#[test]
fn view_classes_wrapped_receivers_and_indirect_writes_keep_stability() {
    reject_views(
        r#"
class View:
    data: &[i64]
    position: i64
    def remaining(self: &View) -> &[i64]:
        self.data
def make(data: &[i64]) -> Option[View]:
    Some(View(data, 0))
xs = [1].unwrap()
mut v = make(&xs).unwrap()
r = v.remaining()
v.position = 2
print(r[0]).unwrap()
"#,
        "conflicting borrow",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
def identity(view: &mut View) -> &mut View:
    view
xs = [1].unwrap()
mut v = View(&xs)
*identity(&mut v) = View(&xs)
"#,
        "whole class through a reference",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
    state: i64
def choose(view: View, external: bool) -> &i64:
    if external:
        return &view.data[0]
    &view.state
"#,
        "must originate",
    );
}

#[test]
fn view_classes_failed_constructor_preserves_sibling_source_loan() {
    reject_views(
        r#"
@copy
enum Problem:
    Failed
@copy
class View:
    data: &[i64]
    def __init__(self, data: &[i64], fail: bool) -> Result[(), Problem]:
        self.data = data
        if fail:
            return Err(Problem.Failed)
        Ok(())
mut xs = [1].unwrap()
v = View(&xs, False).unwrap()
w = v
drop(View(&xs, True))
drop(v)
xs.append(2).unwrap()
print(w.data[0]).unwrap()
"#,
        "borrow",
    );
}

#[test]
fn view_classes_methods_forward_new_records_and_reject_temporary_receivers() {
    run_views(
        r#"
class View:
    data: &[i64]
    def suffix(self: &View) -> Option[View]:
        Some(View(&self.data[1:]))
xs = [3, 5].unwrap()
v = View(&xs)
w = v.suffix().unwrap()
print(w.data[0]).unwrap()
"#,
        "5\n",
    );
    reject_views(
        r#"
class View:
    data: &[i64]
    def remaining(self: &View) -> &[i64]:
        self.data
def make(data: &[i64]) -> Option[View]:
    Some(View(data))
xs = [1].unwrap()
r = make(&xs).unwrap().remaining()
print(r[0]).unwrap()
"#,
        "temporary cannot be stored",
    );
}

#[test]
fn view_classes_constructor_tracks_possible_writes_across_branch_joins() {
    for body in [
        "        if flag:\n            self.data = data\n        self.data = data\n",
        "        match flag:\n            case True:\n                self.data = data\n            case False:\n                pass\n        self.data = data\n",
        "        n = if flag:\n            self.data = data\n            1\n        else:\n            0\n        self.data = data\n",
        "        n = match flag:\n            case True:\n                self.data = data\n                1\n            case False:\n                0\n        self.data = data\n",
        "        result = checked:\n            self.data = data\n            1 // (1 if flag else 0)\n        self.data = data\n",
    ] {
        reject_views(
            &format!(
                "class View:\n    data: &[i64]\n    def __init__(self, data: &[i64], flag: bool) -> ():\n{body}"
            ),
            "initialized exactly once",
        );
    }
    run_views(
        r#"
class View:
    data: &[i64]
    def __init__(self, data: &[i64], flag: bool) -> ():
        if flag:
            self.data = data
        else:
            self.data = data
class Early:
    data: &[i64]
    def __init__(self, data: &[i64], flag: bool) -> ():
        if flag:
            self.data = data
            return
        self.data = data
class Fallible:
    data: &[i64]
    def __init__(self, data: &[i64]) -> Result[(), IoError]:
        self.data = data
        return Ok(())
xs = [3].unwrap()
a = View(&xs, True)
b = View(&xs, False)
c = Early(&xs, True)
d = Early(&xs, False)
e = Fallible(&xs).unwrap()
print(a.data[0], b.data[0], c.data[0], d.data[0], e.data[0]).unwrap()
"#,
        "3 3 3 3 3\n",
    );
}

#[test]
fn view_classes_inline_arrays_preserve_storage_and_borrowing_boundaries() {
    for ty in [
        "array[View, 0]",
        "array[View, 1]",
        "array[array[View, 0], 1]",
    ] {
        reject_views(
            &format!("class Owner:\n    items: {ty}\nclass View:\n    data: &[i64]\n"),
            "view classes",
        );
    }
    reject_views(
        "class View:\n    data: &[i64]\nclass Owner[T]:\n    items: array[T, 0]\ndef bad(value: Owner[View]) -> ():\n    pass\n",
        "view classes",
    );
    run_views(
        r#"
class View:
    data: &array[i64, 2]
    state: array[u8, 3]
    def first(self: &View) -> &i64:
        &self.data[0]
source: array[i64, 2] = [4, 7]
v = View(&source, [1u8, 2u8, 3u8])
print(*v.first(), v.state[1]).unwrap()
print(len(v.data)).unwrap()
for item in &v.data:
    print(*item).unwrap()
"#,
        "4 2\n2\n4\n7\n",
    );
    reject_views(
        r#"
class View:
    data: &array[i64, 2]
    state: i64
    def first(self: &View) -> &i64:
        &self.data[0]
mut source: array[i64, 2] = [4, 7]
mut v = View(&source, 0)
r = v.first()
v.state = 1
print(*r).unwrap()
"#,
        "conflicting borrow",
    );
    reject_views(
        r#"
class View:
    data: &array[i64, 2]
mut source: array[i64, 2] = [4, 7]
v = View(&source)
source[0] = 8
print(v.data[0]).unwrap()
"#,
        "conflicting borrow",
    );
    run_views(
        r#"
class Edit:
    data: &mut array[i64, 2]
    def update(self: &mut Edit, at: i64) -> ():
        self.data[at] = 9
        for item in &mut self.data:
            *item = 10
mut a: array[i64, 2] = [1, 2]
mut edit = Edit(&mut a)
edit.update(1)
print(edit.data[1]).unwrap()
print(a[1]).unwrap()
"#,
        "10\n10\n",
    );
    reject_views(
        r#"
class Edit:
    data: &mut array[i64, 2]
    def bad(self: &Edit) -> ():
        self.data[0] = 9
"#,
        "shared",
    );
    reject_views(
        r#"
class Edit:
    data: &mut array[i64, 2]
mut a: array[i64, 2] = [1, 2]
mut b: array[i64, 2] = [3, 4]
mut edit = Edit(&mut a)
edit.data = &mut b
"#,
        "fixed after initialization",
    );
}

#[test]
fn view_classes_owned_array_fields_cleanup_through_failed_and_wrapped_construction() {
    run_views(
        r#"
@copy
enum Problem:
    Failed
class Item:
    id: i64
    def __del__(self) -> ():
        print("drop", self.id).unwrap()
class View:
    data: &[i64]
    items: array[Item, 2]
    def __init__(self, data: &[i64], fail: bool) -> Result[(), Problem]:
        self.items = [Item(1), Item(2)]
        self.data = data
        if fail:
            return Err(Problem.Failed)
        Ok(())
xs = [9].unwrap()
drop(View(&xs, True))
v = View(&xs, False).unwrap()
w = v
print(w.data[0]).unwrap()
drop(w)
"#,
        "drop 1\ndrop 2\n9\ndrop 1\ndrop 2\n",
    );
}

#[test]
fn shared_receiver_drops_once_at_the_owner_even_when_suspended() {
    run_views(
        r#"
class Watch:
    n: i64
    def read(self) -> i64:
        self.n
    def __del__(self: &mut Watch) -> ():
        print("destroy", self.n).unwrap()

def lend(w: &Watch) -> &Watch:
    w

def values() -> Generator[i64]:
    w = Watch(3)
    yield (&w).read()
    yield w.read()

a = Watch(1)
b = Watch(2)
print((&a).read(), b.read()).unwrap()
print(lend(&a).read()).unwrap()
drop(a)
drop(b)
mut it = values()
print(next(it).unwrap()).unwrap()
drop(it)
print("done").unwrap()
"#,
        "1 2\n1\ndestroy 1\ndestroy 2\n3\ndestroy 3\ndone\n",
    );
}

#[test]
fn inherent_keys_drops_each_receiver_at_its_own_lifetime_boundary() {
    run_views(
        r#"
class Watch:
    n: i64
    def keys(self) -> i64:
        self.n
    def __del__(self: &mut Watch) -> ():
        print("destroy", self.n).unwrap()

w = Watch(1)
print((&w).keys()).unwrap()
print(Watch(2).keys()).unwrap()
print((&Watch(3)).keys()).unwrap()
drop(w)
"#,
        "1\n2\ndestroy 2\n3\ndestroy 3\ndestroy 1\n",
    );
}

#[test]
fn builtin_names_allow_shared_temporary_receivers() {
    let mut source = String::from(
        "class Watch:\n    n: i64\n    def __del__(self) -> ():\n        print(\"drop\", self.n).unwrap()\n",
    );
    let mut calls = String::new();
    let mut expected = String::new();
    for (i, name) in [
        "unwrap",
        "unwrap_or",
        "ok_or",
        "map_error",
        "unwrap_or_else",
        "ok_or_else",
        "expect",
        "map_or",
        "map_or_else",
        "drop_job",
        "into_keys",
        "into_values",
        "items",
        "values",
    ]
    .iter()
    .enumerate()
    {
        source.push_str(&format!("    def {name}(self) -> i64:\n        self.n\n"));
        calls.push_str(&format!("print((&Watch({i})).{name}()).unwrap()\n"));
        expected.push_str(&format!("{i}\ndrop {i}\n"));
    }
    source.push_str(&calls);
    run_views(&source, &expected);
}

#[test]
fn multi_origin_borrowing_supports_refs_mut_options_results_and_methods() {
    run_views(
        r#"
class Config:
    fallback: str
    def resolve(self: &Config, custom: &str, use_custom: bool) -> &str:
        if use_custom:
            return custom
        &self.fallback

def pick_three(a: &strview, b: &strview, c: &strview, which: i64) -> &strview:
    if which == 0:
        return a
    if which == 1:
        return b
    c

def pick_ref(a: &i64, b: &i64, c: &i64, key: &str) -> &i64:
    if key == "a":
        return a
    if key == "b":
        return b
    c

def pick_mut(a: &mut i64, b: &mut i64, first: bool) -> &mut i64:
    if first:
        return a
    b

def pick_mut_slice(a: &mut [i64], b: &mut [i64], first: bool) -> &mut [i64]:
    if first:
        return a
    b

def maybe_pick(a: &str, b: &str, which: i64) -> Option[&str]:
    if which == 0:
        return Some(a)
    if which == 1:
        return Some(b)
    Nothing

def try_pick(a: &strview, b: &strview, ok: bool, first: bool) -> Result[&strview, str]:
    if not ok:
        return Err("bad")
    if first:
        return Ok(a)
    Ok(b)

def pick_with_opt(fallback: &str, override_opt: Option[&str]) -> &str:
    match override_opt:
        case Some(v):
            v
        case Nothing:
            fallback

def forward_three(a: &strview, b: &strview, c: &strview, which: i64) -> &strview:
    pick_three(a, b, c, which)

mut s1 = "alpha"
mut s2 = "beta"
mut s3 = "gamma"
print(forward_three(s1, s2, s3, 0), forward_three(s1, s2, s3, 1), forward_three(s1, s2, s3, 2)).unwrap()

mut x = 10
mut y = 20
mut z = 30
mut key = "b"
picked = pick_ref(&x, &y, &z, &key)
key = "free"
print(*picked, key).unwrap()

r = pick_mut(&mut x, &mut y, False)
*r = 99
print(x, y).unwrap()

mut xs = [1, 2].unwrap()
mut ys = [3, 4].unwrap()
mv = pick_mut_slice(&mut xs, &mut ys, False)
mv[0] = 7
print(xs, ys).unwrap()

print(maybe_pick(&s1, &s2, 1).unwrap(), maybe_pick(&s1, &s2, 2).is_none()).unwrap()
print(try_pick(s1, s2, True, False).unwrap(), try_pick(s1, s2, False, True).is_err()).unwrap()
print(pick_with_opt(&s1, Some(&s2)), pick_with_opt(&s1, Nothing)).unwrap()

cfg = Config("default")
print(cfg.resolve(&s2, True), cfg.resolve(&s2, False)).unwrap()
"#,
        "alpha beta gamma\n20 free\n10 99\n[1, 2] [7, 4]\nbeta True\nbeta True\nbeta alpha\nbeta default\n",
    );
}

#[test]
fn multi_origin_borrowing_rejects_conflicts_escapes_recursion_callables_and_boxed_protocols() {
    for owner in ["a", "b", "c"] {
        reject_views(
            &format!(
                r#"
def pick_three(a: &i64, b: &i64, c: &i64, which: i64) -> &i64:
    if which == 0:
        return a
    if which == 1:
        return b
    c
mut a = 1
mut b = 2
mut c = 3
r = pick_three(&a, &b, &c, 0)
{owner} = 9
print(*r).unwrap()
"#
            ),
            "conflicting borrow",
        );
    }
    for owner in ["a", "b"] {
        reject_views(
            &format!(
                r#"
def pick_mut(a: &mut i64, b: &mut i64, first: bool) -> &mut i64:
    if first:
        return a
    b
mut a = 1
mut b = 2
r = pick_mut(&mut a, &mut b, True)
print({owner}).unwrap()
*r = 5
"#
            ),
            "conflicting borrow",
        );
    }
    reject_views(
        r#"
def maybe_pick(a: &str, b: &str, first: bool) -> Option[&str]:
    if first:
        return Some(a)
    Some(b)
mut a = "one"
mut b = "two"
opt = maybe_pick(&a, &b, True)
b = "changed"
print(opt.unwrap()).unwrap()
"#,
        "conflicting borrow",
    );
    reject_views(
        r#"
def pick_with_opt(a: &str, b: Option[&str]) -> &str:
    match b:
        case Some(v):
            v
        case Nothing:
            a
mut a = "one"
mut b = "two"
r = pick_with_opt(&a, Some(&b))
b = "changed"
print(r).unwrap()
"#,
        "conflicting borrow",
    );
    reject_views(
        r#"
def pick_ref(a: &i64, b: &i64, first: bool) -> &i64:
    if first:
        return a
    b
f = pick_ref
"#,
        "Callable cannot represent multiple",
    );
    reject_views(
        r#"
def rec(a: &i64, b: &i64, n: i64) -> &i64:
    if n <= 0:
        return b
    if n == 1:
        return a
    rec(a, b, n - 1)
"#,
        "recursive call cannot infer multiple origins",
    );
    reject_views(
        r#"
protocol Resolver:
    def resolve(self: &Resolver, other: &str, use_other: bool) -> &str:
        pass

class Cfg:
    name: str
    def resolve(self: &Cfg, other: &str, use_other: bool) -> &str:
        if use_other:
            return other
        &self.name

boxed = Box[Resolver](Cfg("def")).unwrap()
"#,
        "cannot box protocol `Resolver`",
    );
}

#[test]
fn shared_view_lists_support_literals_mutations_queries_sorting_and_join() {
    run_views(
        r#"
def count_long(xs: &list[&strview]) -> Result[i64, OverflowError[i64]]:
    mut n = 0
    for v in xs:
        if len(v) >= 4:
            n += 1
    Ok(n)

def first_label(xs: &list[&strview]) -> &strview:
    xs[0]

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    text = "pear,apple,fig,banana"
    mut parts: list[&strview] = []?
    parts.append(&text[:4])?
    parts.append(&text[5:10])?
    parts.append(&text[11:14])?
    parts.append(&text[15:])?
    print(len(parts), parts[0], parts.get(2).unwrap(), parts.get(9).is_none())?
    print(count_long(&parts)?, first_label(&parts))?
    print(",".join(&parts)?)?

    other = "pear|apple|fig|banana"
    same = [&other[:4], &other[5:10], &other[11:14], &other[15:]]?
    print(parts == same, "apple" in parts, "plum" in parts, parts.count("fig"), parts.find("banana").unwrap())?

    sorted_parts = sorted(&parts)?
    print(",".join(&sorted_parts)?)?
    parts.sort()
    print(",".join(&parts)?)?
    parts.reverse()
    print(",".join(&parts)?)?
    parts.swap(0, 3)
    print(",".join(&parts)?)?

    sub = parts[1:3]?
    dup = copy(&parts)?
    print(",".join(&sub)?, parts == dup)?

    parts[0] = "kiwi"
    popped = parts.pop().unwrap()
    print(popped, ",".join(&parts)?)?

    extra: list[&strview] = ["plum", "lime"]?
    parts.extend(extra)?
    print(",".join(&parts)?)?

    chars = [&text[i:i + 1] for i in range(4)]?
    print("".join(&chars)?)?
    longs = [v for v in &parts if len(v) >= 4]?
    print(",".join(&longs)?)?
    Ok(())
"#,
        "4 pear fig True\n3 pear\npear,apple,fig,banana\nTrue True False 1 3\napple,banana,fig,pear\napple,banana,fig,pear\npear,fig,banana,apple\napple,fig,banana,pear\nfig,banana True\npear kiwi,fig,banana\nkiwi,fig,banana,plum,lime\npear\nkiwi,banana,plum,lime\n",
    );
}

#[test]
fn shared_view_lists_support_ref_and_slice_elements_and_nan_equality() {
    run_views(
        r#"
from std.math import nan

def sum_refs(xs: &list[&i64]) -> Result[i64, OverflowError[i64]]:
    mut total = 0
    for r in xs:
        total += *r
    Ok(total)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    a = 30
    b = 10
    c = 20
    mut nums = [&a, &b, &c]?
    print(sum_refs(&nums)?, *nums[1])?
    nums.sort()
    print(*nums[0], *nums[1], *nums[2])?
    x = 10
    y = 20
    z = 30
    print(nums == [&x, &y, &z]?, &y in nums)?

    u = [1, 2, 3]?
    v = [4, 5]?
    w = [1, 2, 3]?
    slices = [&u[:], &v[:]]?
    print(len(slices), slices[0][1], slices == [&w[:], &v[:]]?)?

    nan_val = nan
    nans = [&nan_val]?
    print(nans == [&nan_val]?)?
    Ok(())
"#,
        "60 10\n10 20 30\nTrue True\n2 2 True\nFalse\n",
    );
}

#[test]
fn shared_view_lists_return_from_functions_and_survive_container_mutation() {
    run_views(
        r#"
def split_commas(text: &strview) -> Result[list[&strview], AllocError | OverflowError[i64]]:
    mut out: list[&strview] = []?
    mut start = 0
    mut i = 0
    n = len(text)
    while i < n:
        if &text[i:i + 1] == ",":
            out.append(&text[start:i])?
            start = i + 1
        i += 1
    out.append(&text[start:n])?
    Ok(out)

def combine(a: &strview, b: &strview) -> Result[list[&strview], AllocError]:
    [a, b]

def add_label(xs: list[&strview], extra: &strview) -> Result[list[&strview], AllocError]:
    mut out = xs
    out.append(extra)?
    Ok(out)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    line = "one,two,three"
    mut fields = split_commas(line)?
    first = fields[0]
    fields.clear()
    print(first, len(fields))?

    left = "left"
    right = "right"
    third = "third"
    mut pair = combine(left, right)?
    triple = add_label(pair, third)?
    print(",".join(&triple)?)?
    Ok(())
"#,
        "one 0\nleft,right,third\n",
    );
}

#[test]
fn shared_view_lists_reject_dangling_borrows_mut_params_and_storage_escapes() {
    // Mutating a backing string while a view list or extracted/copied view is live.
    for body in [
        "mut a = \"one\"\nxs = [&a[:]]?\na = \"two\"\nprint(xs)?\n",
        "mut a = \"one\"\nmut b = \"two\"\nmut xs: list[&strview] = []?\nxs.append(a)?\nxs.append(b)?\nb = \"changed\"\nprint(xs)?\n",
        "mut a = \"one\"\nmut xs = [&a[:]]?\nv = xs[0]\nxs.clear()\na = \"changed\"\nprint(v)?\n",
        "mut a = \"one\"\nxs = [&a[:]]?\ndup = copy(&xs)?\na = \"changed\"\nprint(dup)?\n",
        "mut a = \"one\"\nxs = [&a[:]]?\nsub = xs[:1]?\na = \"changed\"\nprint(sub)?\n",
        "mut a = \"one\"\nxs = [&a[:]]?\ns = sorted(&xs)?\na = \"changed\"\nprint(s)?\n",
        "mut a = \"one\"\nmut xs: list[&strview] = []?\nif True:\n    local = \"temp\"[:]?\n    xs.append(&local[:])?\nprint(xs)?\n",
        "mut a = \"one\"\nmut xs = [&a[:]]?\nfor v in &xs:\n    xs.clear()\n    print(v)?\n",
    ] {
        let program = format!(
            "def main() -> Result[(), AllocError | IoError]:\n{}\n    Ok(())\n",
            body.lines()
                .map(|line| format!("    {line}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let error = support::check_error(&program);
        assert!(
            error.contains("borrow") || error.contains("drop"),
            "{program}\n{error}"
        );
    }
    reject_views(
        r#"
def combine(a: &strview, b: &strview) -> Result[list[&strview], AllocError]:
    [a, b]
mut a = "one"
mut b = "two"
xs = combine(a, b).unwrap()
b = "changed"
print(xs).unwrap()
"#,
        "conflicting borrow",
    );

    // Returning a view list that appended a local string.
    reject_views(
        r#"
def bad(a: &strview) -> Result[list[&strview], AllocError]:
    mut xs = [a]?
    local = "local"[:]?
    xs.append(&local[:])?
    Ok(xs)
"#,
        "owned by this call",
    );

    // Storing a temporary view in a list binding or appending a temporary.
    reject_views(
        r#"
def make() -> str:
    return "tmp"
xs = [&make()[:]].unwrap()
print(xs).unwrap()
"#,
        "temporary",
    );
    reject_views(
        r#"
def make() -> str:
    return "tmp"
mut xs: list[&strview] = [].unwrap()
xs.append(&make()[:]).unwrap()
print(xs).unwrap()
"#,
        "temporary",
    );

    // Forbidden parameter, element, mutation, and storage boundaries.
    for (source, expected) in [
        (
            "def bad(xs: &mut list[&strview]) -> ():\n    pass\n",
            "pass `&list[&strview]` to read it",
        ),
        (
            "def bad(xs: list[&mut i64]) -> ():\n    pass\n",
            "lists cannot store mutable references or exclusive views",
        ),
        (
            "def bad(xs: list[&mut [i64]]) -> ():\n    pass\n",
            "lists cannot store mutable references or exclusive views",
        ),
        (
            "def bad(xs: list[list[&strview]]) -> ():\n    pass\n",
            "cannot be stored in collections",
        ),
        (
            "def bad(xs: Box[list[&strview]]) -> ():\n    pass\n",
            "cannot be stored in a box",
        ),
        (
            "class Bad:\n    xs: list[&strview]\n",
            "cannot be stored in class fields",
        ),
        (
            "def bad(xs: (list[&strview], i64)) -> ():\n    pass\n",
            "cannot be stored in tuples",
        ),
        (
            "xs = [&\"a\"[:]].unwrap()\nr = &xs[0]\n",
            "cannot take a reference to a borrowed element",
        ),
        (
            "xs = [&\"a\"[:]].unwrap()\nr = xs.get_ref(0)\n",
            "already shared borrows",
        ),
        (
            "mut xs: list[&strview] = [].unwrap()\nxs.insert(0, \"a\").unwrap()\n",
            "`insert` is not supported on a list of borrowed views",
        ),
        (
            "mut xs = [&\"a\"[:]].unwrap()\nreplace(xs[0], &\"b\"[:])\n",
            "cannot use `replace` on a list of borrowed views",
        ),
        (
            "xs = [&\"a\"[:]].unwrap()\nv = &xs[:]\n",
            "slice views of borrowed lists are not supported",
        ),
        (
            "mut xs = [&\"a\"[:]].unwrap()\nfor v in &mut xs:\n    pass\n",
            "mutable iteration over a list of shared borrows is not supported",
        ),
        (
            "mut xs = [&\"a\"[:]].unwrap()\nxs.sort_by_key(def(v: &strview) -> i64: len(v)).unwrap()\n",
            "sort_by_key is not supported on a list of borrowed views",
        ),
    ] {
        reject_views(source, expected);
    }
}

#[test]
fn shared_view_list_comprehensions_pipelines_owned_iteration_and_unhinted_ops() {
    // Unhinted generic call in comprehension must preserve the element's origin
    // and never steal an unrelated loan from the loop iterable.
    reject_views(
        r#"
def id_ref[T](x: &T) -> &T:
    x

dummy = [1, 2].unwrap()
mut out: list[&str] = [].unwrap()
if True:
    inner = "inner heap string freed when leaving if block!!"
    xs = [id_ref(&inner) for _ in &dummy].unwrap()
    out = xs
print(*out[0]).unwrap()
"#,
        "conflicting borrow",
    );
    reject_views(
        r#"
def id_ref[T](x: &T) -> &T:
    x

dummy = [1, 2].unwrap()
mut s = "secret heap allocated string that will be freed!"
xs = [id_ref(&s) for _ in &dummy].unwrap()
s = "overwritten completely different allocation now!"
print(*xs[0]).unwrap()
"#,
        "conflicting borrow",
    );
    reject_views(
        r#"
def id_ref[T](x: &T) -> &T:
    x

dummy = [1, 2].unwrap()
mut out: list[&str] = [].unwrap()
if True:
    inner = "inner heap string freed when leaving if block!!"
    xs = [id_ref(&inner) for x in &dummy if *x > 0].unwrap()
    out = xs
print(*out[0]).unwrap()
"#,
        "conflicting borrow",
    );

    // Pipeline collect() on view lists must keep the pipeline source's loan
    // even when later stages (take/skip) emit unrelated loans.
    reject_views(
        r#"
dummy = [1, 2].unwrap()
mut out: list[&str] = [].unwrap()
if True:
    a = ["alpha long heap string freed when leaving if!!"].unwrap()
    zs: list[&str] = iter(&a).take(len(&dummy)).collect().unwrap()
    out = zs
print(*out[0]).unwrap()
"#,
        "conflicting borrow",
    );
    reject_views(
        r#"
dummy: list[i64] = [].unwrap()
mut out: list[&str] = [].unwrap()
if True:
    a = ["alpha long heap string freed when leaving if!!"].unwrap()
    zs: list[&str] = iter(&a).skip(len(&dummy)).collect().unwrap()
    out = zs
print(*out[0]).unwrap()
"#,
        "conflicting borrow",
    );
    reject_views(
        r#"
dummy = [1, 2].unwrap()
mut out: list[&strview] = [].unwrap()
if True:
    s = "alpha long heap string freed when leaving if!!"
    xs = [&s[:]].unwrap()
    zs: list[&strview] = iter(&xs).take(len(&dummy)).collect().unwrap()
    out = zs
print(",".join(&out).unwrap()).unwrap()
"#,
        "conflicting borrow",
    );

    // Rvalue view lists with a later borrowing operand (descending, slice
    // bound, index, or sibling call argument) must keep the list's own origin
    // instead of stealing the later operand's loan or allowing mutation.
    for source in [
        r#"
def make(a: &str) -> Result[list[&strview], AllocError]:
    Ok([&a[:]]?)

dummy = [1, 2].unwrap()
mut out: list[&strview] = [].unwrap()
if True:
    a = "alpha long heap string freed on if exit!!"
    out = sorted(make(&a).unwrap(), len(&dummy) > 0).unwrap()
print(",".join(&out).unwrap()).unwrap()
"#,
        r#"
def make(a: &str) -> Result[list[&strview], AllocError]:
    Ok([&a[:]]?)

dummy = [1].unwrap()
mut out: list[&strview] = [].unwrap()
if True:
    a = "alpha long heap string freed on if exit!!"
    out = make(&a).unwrap()[0:len(&dummy)].unwrap()
print(",".join(&out).unwrap()).unwrap()
"#,
        r#"
def make(a: &str) -> Result[list[&strview], AllocError]:
    Ok([&a[:]]?)

dummy: list[i64] = [].unwrap()
mut out: Option[&strview] = Nothing
if True:
    a = "alpha long heap string freed on if exit!!"
    out = Some(make(&a).unwrap()[len(&dummy)])
if Some(s) = out:
    print(s).unwrap()
"#,
        r#"
def make(a: &str) -> Result[list[&strview], AllocError]:
    Ok([&a[:]]?)

dummy = [1].unwrap()
mut out: list[&strview] = [].unwrap()
if True:
    a = "alpha long heap string freed on if exit!!"
    out = make(&a).unwrap().slice(0, len(&dummy)).unwrap()
print(",".join(&out).unwrap()).unwrap()
"#,
        r#"
def make(a: &str) -> Result[list[&strview], AllocError]:
    Ok([&a[:]]?)

dummy: list[i64] = [].unwrap()
mut out: Option[&strview] = Nothing
if True:
    a = "alpha long heap string freed on if exit!!"
    out = make(&a).unwrap().get(len(&dummy))
if Some(s) = out:
    print(s).unwrap()
"#,
        r#"
def make(a: &str) -> Result[list[&strview], AllocError]:
    Ok([&a[:]]?)

def smash(a: &mut str) -> i64:
    *a = "completely new heap string allocation!!"
    0

def read_both(xs: &list[&strview], _n: i64) -> Result[(), IoError]:
    print(xs[0])

mut a = "original long heap string that gets freed!!"
read_both(&make(&a).unwrap(), smash(&mut a)).unwrap()
"#,
        r#"
def make(a: &str) -> Result[list[&strview], AllocError]:
    Ok([&a[:]]?)

def smash(a: &mut str) -> i64:
    *a = "completely new heap string allocation!!"
    0

def read_both(xs: &list[&strview], _n: i64) -> Result[(), IoError]:
    print(xs[0])

mut a = "original long heap string that gets freed!!"
read_both(make(&a).unwrap(), smash(&mut a)).unwrap()
"#,
        r#"
def make(a: &str) -> Result[list[&strview], AllocError]:
    Ok([&a[:]]?)

def smash(a: &mut str) -> bool:
    *a = "completely new heap string allocation!!"
    True

mut a = "original long heap string that gets freed!!"
ys = sorted(make(&a).unwrap(), smash(&mut a)).unwrap()
print(",".join(&ys).unwrap()).unwrap()
"#,
        r#"
def make(a: &str) -> Result[list[&strview], AllocError]:
    Ok([&a[:]]?)

def smash(a: &mut str) -> i64:
    *a = "completely new heap string allocation!!"
    0

mut a = "original long heap string that gets freed!!"
print(make(&a).unwrap()[smash(&mut a)]).unwrap()
"#,
    ] {
        reject_views(source, "conflicting borrow");
    }

    // Owned forward and reverse iteration, unhinted sorted/join, len on
    // rvalues, `&a in &xs` on list[&T], and heap-allocated held literals.
    run_views(
        r#"
def id_ref[T](x: &T) -> &T:
    x

def id_val[T](x: T) -> T:
    x

class Bag:
    a: str
    b: str
    def views(self) -> Result[list[&strview], AllocError]:
        Ok([&self.a[:], &self.b[:]]?)

def held_literal_ok(flag: bool) -> Result[i64, AllocError]:
    a = "alpha"
    xs: list[&strview] = [&a[:], "this is a long heap-allocated string literal"]?
    if flag:
        return Ok(len(xs))
    Ok(0)

a = "alpha"
b = "beta"
mut out = ""
for v in [&a[:], &b[:]].unwrap():
    out = out.concat(v.to_str().unwrap()).unwrap()
print(out).unwrap()

mut rev = ""
for v in reversed([&a[:], &b[:]].unwrap()):
    rev = rev.concat(v.to_str().unwrap()).unwrap()
print(rev).unwrap()

x = 10
y = 20
mut sum = 0
for r in [&x, &y].unwrap():
    sum = sum.wrapping_add(*r)
print(sum).unwrap()

xs_ref = [&x, &y].unwrap()
print(&x in &xs_ref).unwrap()
print(len([&a[:], &b[:]].unwrap())).unwrap()

bag = Bag("zeta", "alpha")
print(",".join(sorted(bag.views().unwrap()).unwrap()).unwrap()).unwrap()
print(",".join(bag.views().unwrap()).unwrap()).unwrap()
print(",".join(id_val([&a[:], &b[:]].unwrap())).unwrap()).unwrap()

xs1 = [&b[:], &a[:]].unwrap()
xs2 = [&b[:]].unwrap()
print(",".join(sorted(xs1 if True else xs2).unwrap()).unwrap()).unwrap()

dummy = [1, 2].unwrap()
good = [id_ref(&x) for _ in &dummy].unwrap()
print(*good[0], len(good)).unwrap()

print(held_literal_ok(True).unwrap(), held_literal_ok(False).unwrap()).unwrap()
"#,
        "alphabeta\nbetaalpha\n30\nTrue\n2\nalpha,zeta\nzeta,alpha\nalpha,beta\nalpha,beta\n10 2\n2 0\n",
    );
}
