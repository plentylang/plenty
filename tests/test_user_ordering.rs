//! `__cmp__` gives a class or enum one total order, which every comparison,
//! sort and ordered container then uses. The reference is
//! `book/src/design/language/04-expressions/operators.md`.
mod support;
use support::{assert_stdout, check_source};

const TASK: &str = "class Task:
    name: str
    priority: i64

    def __cmp__(self, other: &Task) -> Order:
        self.priority.compare(&other.priority)

";

fn tasks(body: &str, expected: &str) {
    assert_stdout(&format!("{TASK}{body}"), expected);
}

fn rejected(source: &str, expected: &str) {
    let error = check_source(source).unwrap_err().to_string();
    assert!(error.contains(expected), "{source}\n{error}");
}

#[test]
fn one_hook_defines_all_six_operators_and_compare() {
    tasks(
        r#"
low = Task("low", 1)
high = Task("high", 2)
same = Task("same", 1)
print(low < high, low <= high, low > high, low >= high, low == high, low != high).unwrap()
print(low < same, low <= same, low > same, low >= same, low == same, low != same).unwrap()
print(low.compare(&high) == Order.Less, high.compare(&low) == Order.Greater, low.compare(&same) == Order.Equal).unwrap()
print(Task("a", 3) > Task("b", 2)).unwrap()
"#,
        "True True False False False True\nFalse True False True True False\nTrue True True\nTrue\n",
    );
}

#[test]
fn enums_generics_and_newtypes_define_an_order() {
    assert_stdout(
        r#"
enum Level:
    Quiet
    Loud(i64)

    def __cmp__(self, other: &Level) -> Order:
        self.volume().compare(&other.volume())

    def volume(self) -> i64:
        match self:
            case Level.Quiet:
                0
            case Level.Loud(volume):
                *volume

class Pair[T]:
    left: T
    right: T

    def __cmp__(self, other: &Pair[T]) -> Order:
        self.left.compare(&other.left).then(self.right.compare(&other.right))

@newtype
class Down:
    value: i64

    def __cmp__(self, other: &Down) -> Order:
        other.value.compare(&self.value)

@newtype
class Wrapped:
    inner: Pair[i64]

def least[T](a: T, b: T) -> T:
    if a < b:
        a
    else:
        b

def before[T](a: &T, b: &T) -> bool:
    a.compare(b) == Order.Less

print(Level.Quiet < Level.Loud(3), Level.Quiet == Level.Loud(0)).unwrap()
print(Pair(1, 2) < Pair(1, 3), Pair("b", "a") < Pair("a", "z")).unwrap()
mut downs = [Down(1), Down(3), Down(2)].unwrap()
downs.sort()
print(downs, Down(3) < Down(1)).unwrap()
print(Wrapped(Pair(1, 2)) < Wrapped(Pair(1, 3)), Wrapped(Pair(1, 2)) == Wrapped(Pair(1, 2))).unwrap()
print(least(Down(1), Down(2)), least(4, 3), before(&"a", &"b"), before(&Down(1), &Down(2))).unwrap()
"#,
        "True True\nTrue False\n[Down(value=3), Down(value=2), Down(value=1)] True\nTrue True\nDown(value=2) 3 True False\n",
    );
}

#[test]
fn a_recursive_type_compares_through_its_hook() {
    assert_stdout(
        r#"
class Node:
    weight: f64
    children: list[Node]
    next: Option[Box[Node]]

    def __cmp__(self, other: &Node) -> Order:
        self.weight.compare(&other.weight)

leaf = Node(2.0, [].unwrap(), Nothing)
tree = Node(1.0, [Node(9.0, [].unwrap(), Nothing)].unwrap(), Nothing)
print(tree < leaf, tree == leaf, tree == Node(1.0, [].unwrap(), Nothing)).unwrap()
mut nodes = [leaf, tree].unwrap()
nodes.sort()
print(nodes[0].weight, nodes.count(Node(2.0, [].unwrap(), Nothing))).unwrap()
"#,
        "True False True\n1.0 1\n",
    );
}

#[test]
fn sorts_and_sorted_use_the_hook() {
    tasks(
        r#"
mut items = [Task("c", 3), Task("a", 1), Task("b", 2)].unwrap()
items.sort()
print(items[0].name, items[1].name, items[2].name).unwrap()
items.sort(True)
print(items[0].name, items[1].name, items[2].name).unwrap()
copied = sorted(&items).unwrap()
print(copied[0].name, items[0].name).unwrap()
view = &mut items[0:2]
view.sort()
print(items[0].name, items[1].name, items[2].name).unwrap()
mut words = ["ccc", "a", "bb", "dd"].unwrap()
words.sort_by_key(def(word: &str) -> Task: Task("", len(word)))
print(words[0], words[3]).unwrap()
words.sort_stable_by_key(def(word: &str) -> Task: Task("", len(word)), True).unwrap()
print(words[0], words[3]).unwrap()
words.sort_by_cached_key(def(word: &str) -> Task: Task("", len(word))).unwrap()
print(words[0], words[3]).unwrap()
"#,
        "a b c\nc b a\na c\nb c a\na ccc\nccc a\na ccc\n",
    );
}

#[test]
fn a_large_sort_agrees_with_sorting_by_the_field() {
    tasks(
        r#"
mut items = list[Task].new().unwrap()
mut keys = list[i64].new().unwrap()
mut key = 7
for i in range(5000):
    unchecked:
        key = (key * 75 + 74) % 65537
    items.append(Task("t", key)).unwrap()
    keys.append(key).unwrap()
items.sort()
keys.sort()
mut wrong = 0
for i in range(5000):
    if items[i].priority != keys[i]:
        unchecked:
            wrong += 1
print(wrong).unwrap()
"#,
        "0\n",
    );
}

#[test]
fn tuples_compare_a_component_through_its_hook() {
    tasks(
        r#"
a = (1, Task("a", 5))
b = (1, Task("b", 7))
print(a < b, a >= b, a == b, a != b, a == (1, Task("z", 5))).unwrap()
print(a.compare(&b) == Order.Less).unwrap()
mut pairs = [(2, Task("x", 0)), (1, Task("y", 9)), (1, Task("z", 3))].unwrap()
pairs.sort()
print(pairs[0][1].name, pairs[1][1].name, pairs[2][1].name).unwrap()
# An unordered float leaves the operators False; sorting still places it last.
nan = 0.0 / 0.0
c = (nan, Task("c", 1))
d = (nan, Task("d", 2))
print(c < d, c >= d, c.compare(&d) == Order.Less).unwrap()
"#,
        "True False False True True\nTrue\nz y x\nFalse False True\n",
    );
}

#[test]
fn containers_compare_elements_through_the_hook() {
    tasks(
        r#"
a = [Task("a", 1), Task("b", 2), Task("c", 1)].unwrap()
b = [Task("x", 1), Task("y", 2), Task("z", 1)].unwrap()
print(a == b, a != b, a[0:2] == b[0:2], a[0:2] == b[1:3]).unwrap()
print(a.count(Task("", 1)), a.find(Task("", 1)) == Some(0), a.rfind(Task("", 1)) == Some(2)).unwrap()
print(Task("", 2) in a, Task("", 3) not in a).unwrap()
print(Some(Task("a", 1)) == Some(Task("b", 1)), Some(Task("a", 1)) == Some(Task("a", 2))).unwrap()
print(Box(Task("a", 1)).unwrap() == Box(Task("b", 1)).unwrap()).unwrap()
mut c = dict[str, Task].new().unwrap()
c.insert("k", Task("a", 1)).unwrap()
mut d = dict[str, Task].new().unwrap()
d.insert("k", Task("b", 1)).unwrap()
print(c == d).unwrap()
class Job:
    id: i64
    task: Task
print(Job(1, Task("a", 1)) == Job(1, Task("b", 1)), Job(1, Task("a", 1)) == Job(2, Task("a", 1))).unwrap()
"#,
        "True False True False\n2 True True\nTrue True\nTrue False\nTrue\nTrue\nTrue False\n",
    );
}

#[test]
fn heaps_and_extremes_use_the_hook() {
    tasks(
        r#"
import std.math
from std.collections import Heap
mut heap = Heap[Task]().unwrap()
for task in [Task("c", 3), Task("a", 1), Task("b", 2)].unwrap():
    heap.push(task).unwrap()
print(heap.pop().unwrap().name, heap.pop().unwrap().name, heap.pop().unwrap().name).unwrap()
mut queue = Heap[(i64, Task)]().unwrap()
queue.push((1, Task("later", 8))).unwrap()
queue.push((1, Task("sooner", 2))).unwrap()
print(queue.pop().unwrap()[1].name).unwrap()
print(std.math.min(Task("a", 1), Task("b", 2)).name, std.math.max(Task("a", 1), Task("b", 2)).name).unwrap()
"#,
        "a b c\nsooner\na b\n",
    );
}

#[test]
fn durations_are_ordered() {
    assert_stdout(
        r#"
from std.time import microseconds, milliseconds, seconds
short = milliseconds(5)
long = seconds(1)
print(short < long, short == microseconds(5000)).unwrap()
mut spans = [long, short].unwrap()
spans.sort()
print(spans[0].as_milliseconds()).unwrap()
"#,
        "True True\n5\n",
    );
}

// Sorting trusts nothing about the order: a hook that contradicts itself
// permutes the owned elements and never duplicates, drops or skips one.
#[test]
fn an_inconsistent_order_still_permutes_the_elements() {
    assert_stdout(
        r#"
class Bad:
    data: list[i64]

    def __cmp__(self, other: &Bad) -> Order:
        if self.data[0] % 3 == 0:
            Order.Less
        else:
            Order.Greater

mut items = list[Bad].new().unwrap()
for i in range(1000):
    items.append(Bad([i].unwrap())).unwrap()
items.sort()
mut keys = list[i64].new().unwrap()
for item in &items:
    keys.append(item.data[0]).unwrap()
keys.sort()
mut wrong = 0
for i in range(1000):
    if keys[i] != i:
        unchecked:
            wrong += 1
print(len(items), wrong).unwrap()
"#,
        "1000 0\n",
    );
}

#[test]
fn built_in_values_compare_in_sorting_order() {
    assert_stdout(
        r#"
nan = 0.0 / 0.0
print((1).compare(&2) == Order.Less, "b".compare(&"a") == Order.Greater).unwrap()
print((0.0).compare(&-0.0) == Order.Greater, 0.0 == -0.0).unwrap()
print(nan.compare(&nan) == Order.Equal, (1.0).compare(&nan) == Order.Less, nan == nan).unwrap()
print((1, "a").compare(&(1, "b")) == Order.Less).unwrap()
print(Order.Less.reverse() == Order.Greater, Order.Equal.reverse() == Order.Equal).unwrap()
print(Order.Equal.then(Order.Less) == Order.Less, Order.Greater.then(Order.Less) == Order.Greater).unwrap()
"#,
        "True True\nTrue True\nTrue True False\nTrue\nTrue True\nTrue True\n",
    );
}

#[test]
fn a_program_can_declare_its_own_order_and_compare() {
    assert_stdout(
        r#"
enum Order:
    Buy(i64)
    Sell

class Gate:
    x: i64

    def compare(self, other: i64) -> bool:
        self.x == other

print(Order.Buy(3), Gate(1).compare(1)).unwrap()
"#,
        "Order.Buy(3) True\n",
    );
}

#[test]
fn hooks_run_on_workers_and_may_allocate() {
    assert_stdout(
        r#"
class Name:
    text: str

    def __cmp__(self, other: &Name) -> Order:
        match (self.text.lower(), other.text.lower()):
            case (Ok(a), Ok(b)):
                a.compare(&b)
            case _:
                self.text.compare(&other.text)

def ordered() -> str:
    mut names = [Name("b"), Name("C"), Name("A")].unwrap()
    names.sort()
    f"{names[0].text}{names[1].text}{names[2].text}".unwrap()

with spawn(ordered).unwrap() as task:
    print(task.join()).unwrap()
"#,
        "AbC\n",
    );
}

#[test]
fn the_signature_is_exact() {
    for hook in [
        "def __cmp__(self, other: &T) -> i64:\n        0",
        "def __cmp__(self, other: T) -> Order:\n        Order.Less",
        "def __cmp__(self, other: &i64) -> Order:\n        Order.Less",
        "def __cmp__(self: &mut T, other: &T) -> Order:\n        Order.Less",
        "def __cmp__(self, other: &T, extra: i64) -> Order:\n        Order.Less",
        "def __cmp__(self) -> Order:\n        Order.Less",
        "def __cmp__[U](self, other: &T) -> Order:\n        Order.Less",
    ] {
        rejected(
            &format!("class T:\n    v: i64\n    {hook}\nprint(1).unwrap()"),
            "`__cmp__` must be `def __cmp__(self, other: &T) -> Order`",
        );
    }
}

#[test]
fn conflicting_declarations_and_direct_calls_are_rejected() {
    rejected(
        &format!("@no_equality\n{TASK}print(1).unwrap()"),
        "cannot be `@no_equality`",
    );
    rejected(
        "class T:\n    v: i64\n    def __cmp__(self, other: &T) -> Order:\n        Order.Equal\n    def compare(self, other: &T) -> i64:\n        0\nprint(1).unwrap()",
        "already provides `compare`",
    );
    rejected(
        &format!("{TASK}a = Task(\"\", 1)\nb = Task(\"\", 2)\nprint(a.__cmp__(&b)).unwrap()"),
        "use `a.compare(&b)`",
    );
}

#[test]
fn a_hook_only_computes() {
    for body in [
        "print(1).unwrap()\n        Order.Less",
        "shout()\n        Order.Less",
    ] {
        rejected(
            &format!(
                "def shout() -> ():\n    print(2).unwrap()\nclass T:\n    v: i64\n    def __cmp__(self, other: &T) -> Order:\n        {body}\nprint(T(1) < T(2)).unwrap()"
            ),
            "`T.__cmp__` must only compute",
        );
    }
}

#[test]
fn ordered_types_are_not_keys_and_columns_have_no_row_equality() {
    rejected(
        &format!(
            "{TASK}mut d = dict[Task, i64].new().unwrap()\nd.insert(Task(\"\", 1), 1).unwrap()"
        ),
        "defines its own equality",
    );
    rejected(
        "class P:\n    x: i64\n    def __cmp__(self, other: &P) -> Order:\n        self.x.compare(&other.x)\ndef same(a: &clist[P], b: &clist[P]) -> bool:\n    a == b\nprint(1).unwrap()",
        "compares columns",
    );
    rejected(
        "class Plain:\n    v: i64\n    w: i64\nprint(Plain(1, 2) < Plain(1, 3)).unwrap()",
        "define `__cmp__` to order it",
    );
}

#[test]
fn elements_fields_and_references_compare_in_place() {
    assert_stdout(
        r#"
class Word:
    text: str

    def __cmp__(self, other: &Word) -> Order:
        self.text.compare(&other.text)

class Shelf:
    best: Word
    words: list[Word]

    def beats(self, index: i64) -> bool:
        self.words[index] > self.best

def views(shared: &[Word], unique: &mut [Word], one: &Word) -> bool:
    shared[0] < shared[1] and unique[0] < one and unique[-1] == unique[-1]

def each(words: &list[Word], held: Word) -> Generator[bool]:
    for i in range(len(words)):
        yield words[i] < held

def main() -> Result[(), AllocError | IoError]:
    shelf = Shelf(Word("m"), [Word("a"), Word("z")]?)
    print(shelf.beats(0), shelf.beats(1), shelf.words[0].compare(&shelf.words[1]) == Order.Less)?
    mut words = [Word("a"), Word("b")]?
    others = [Word("a"), Word("b")]?
    one = Word("q")
    print(views(&others[:], &mut words[:], &one), words[0] < one, one >= words[1])?
    for less in each(&words, Word("b")):
        print(less)?
    grid = [[Word("b"), Word("a")]?]?
    print(grid[0][0] < grid[0][1], grid[0][1] < grid[0][0])?
    Ok(())
"#,
        "False True True\nTrue True True\nTrue\nFalse\nFalse True\n",
    );
}

#[test]
fn an_index_cannot_change_the_list_being_compared() {
    rejected(
        &format!(
            "{TASK}def clear(tasks: &mut list[Task]) -> i64:
    tasks.clear()
    0

def main() -> Result[(), AllocError | IoError]:
    mut tasks = [Task(\"a\", 1), Task(\"b\", 2)]?
    print(tasks[0] < tasks[clear(&mut tasks)])?
    Ok(())
"
        ),
        "conflicting borrow",
    );
}

#[test]
fn a_class_with_a_borrowed_field_compares_through_its_hook() {
    assert_stdout(
        r#"
class Token:
    text: &str

    def __cmp__(self, other: &Token) -> Order:
        len(self.text).compare(&len(other.text))

def main() -> Result[(), IoError]:
    first = "a"
    second = "bb"
    a = Token(&first)
    b = Token(&second)
    print(a < b, a == b, a.compare(&b) == Order.Less)?
    Ok(())
"#,
        "True False True\n",
    );
}

#[test]
fn durations_are_keys() {
    assert_stdout(
        r#"
from std.time import Duration, milliseconds, seconds

class Slot:
    span: Duration
    name: str

def same_columns(a: &clist[Duration], b: &clist[Duration]) -> bool:
    a == b

def main() -> Result[(), AllocError | IoError]:
    mut names = dict[Duration, str].new()?
    names.insert(seconds(1), "second")?
    names.insert(milliseconds(1000), "same")?
    print(len(names), milliseconds(1000) in names, seconds(2) in names)?
    mut slots = set[Slot].new()?
    slots.add(Slot(seconds(1), "a"))?
    slots.add(Slot(milliseconds(1000), "a"))?
    mut pairs = set[(Duration, i64)].new()?
    pairs.add((seconds(1), 1))?
    pairs.add((seconds(1), 2))?
    print(len(slots), len(pairs))?
    a = {seconds(1), seconds(2)}?
    b = {seconds(2), milliseconds(1000)}?
    print(a == b)?
    Ok(())
"#,
        "1 True False\n1 2\nTrue\n",
    );
}

#[test]
fn a_key_cannot_contain_an_ordered_type() {
    for key in ["(i64, Task)", "Option[Task]", "Holder"] {
        rejected(
            &format!(
                "{TASK}class Holder:\n    task: Task\nmut d = dict[{key}, i64].new().unwrap()\nprint(len(d)).unwrap()"
            ),
            "defines its own equality",
        );
    }
}

#[test]
fn an_f_string_field_can_compare() {
    for field in [
        "a.compare(&b) == b.compare(&a).reverse()",
        "Order.Less == Order.Less",
    ] {
        assert_stdout(
            &format!(
                "def main() -> Result[(), AllocError | IoError]:\n    a = 1\n    b = 2\n    print(a < b, f\"{{{field}}}\")?\n    Ok(())\n"
            ),
            "True True\n",
        );
    }
}

/// Every way to reach an operand, on both sides of every comparison.
#[test]
fn every_operand_form_compares_with_every_other() {
    // Parameter type, operand, the value a caller holds, and how it passes it.
    const FORMS: [(&str, &str, &str, &str); 14] = [
        ("V", "NAME", "make(VALUE)", "NAME"),
        ("&V", "NAME", "make(VALUE)", "&NAME"),
        ("&mut V", "NAME", "make(VALUE)", "&mut NAME"),
        (
            "Holder",
            "NAME.item",
            "Holder(make(VALUE), [make(VALUE)]?)",
            "NAME",
        ),
        (
            "&Holder",
            "NAME.item",
            "Holder(make(VALUE), [make(VALUE)]?)",
            "&NAME",
        ),
        (
            "&mut Holder",
            "NAME.item",
            "Holder(make(VALUE), [make(VALUE)]?)",
            "&mut NAME",
        ),
        ("list[V]", "NAME[0]", "[make(VALUE)]?", "NAME"),
        ("&list[V]", "NAME[0]", "[make(VALUE)]?", "&NAME"),
        ("&mut list[V]", "NAME[-1]", "[make(VALUE)]?", "&mut NAME"),
        ("&[V]", "NAME[0]", "[make(VALUE)]?", "&NAME[:]"),
        ("&mut [V]", "NAME[0]", "[make(VALUE)]?", "&mut NAME[:]"),
        (
            "&mut Holder",
            "NAME.items[0]",
            "Holder(make(VALUE), [make(VALUE)]?)",
            "&mut NAME",
        ),
        ("&(V, i64)", "NAME[0]", "(make(VALUE), 0)", "&NAME"),
        ("i64", "make(NAME)", "VALUE", "NAME"),
    ];
    for declaration in [
        "class V:\n    n: i64\n    s: str\n",
        "@copy\nclass V:\n    n: i64\n",
        "enum V:\n    N(i64)\n    S(str)\n",
    ] {
        let (make, compare) = if declaration.contains("enum") {
            (
                "V.N(n)",
                "        Order.Equal if self.n() == other.n() else (Order.Less if self.n() < other.n() else Order.Greater)\n\n    def n(self) -> i64:\n        match self:\n            case V.N(n):\n                *n\n            case V.S(_):\n                0\n",
            )
        } else if declaration.contains("str") {
            ("V(n, \"\")", "        self.n.compare(&other.n)\n")
        } else {
            ("V(n)", "        self.n.compare(&other.n)\n")
        };
        let mut source = format!(
            "{declaration}\n    def __cmp__(self, other: &V) -> Order:\n{compare}\nclass Holder:\n    item: V\n    items: list[V]\n\ndef make(n: i64) -> V:\n    {make}\n\n"
        );
        let mut calls = String::new();
        for (i, (left, a, held_a, pass_a)) in FORMS.iter().enumerate() {
            for (j, (right, b, held_b, pass_b)) in FORMS.iter().enumerate() {
                let (a, b) = (a.replace("NAME", "a"), b.replace("NAME", "b"));
                let (pass_a, pass_b) = (pass_a.replace("NAME", "a"), pass_b.replace("NAME", "b"));
                let (held_a, held_b) = (held_a.replace("VALUE", "1"), held_b.replace("VALUE", "2"));
                source += &format!(
                    "def f{i}_{j}(a: {left}, b: {right}) -> bool:\n    {a} < {b} and {a} <= {b} and {a} != {b} and not ({a} > {b}) and not ({a} >= {b}) and not ({a} == {b}) and {a}.compare(&{b}) == Order.Less\n\ndef run{i}_{j}() -> Result[bool, AllocError]:\n    mut a = {held_a}\n    mut b = {held_b}\n    Ok(f{i}_{j}({pass_a}, {pass_b}))\n\n"
                );
                calls +=
                    &format!("    if not run{i}_{j}()?:\n        print(\"wrong: {i} {j}\")?\n");
            }
        }
        source += &format!(
            "def main() -> Result[(), AllocError | IoError]:\n{calls}    print(\"done\")?\n    Ok(())\n"
        );
        assert_stdout(&source, "done\n");
    }
}

/// The nested field is this module's only use of the prelude's `Order`.
#[test]
fn a_nested_f_string_field_can_compare() {
    assert_stdout(
        r#"
def main() -> Result[(), AllocError | IoError]:
    a = 1
    b = 2
    print(f"{f'{a.compare(&b) == Order.Less}'?}"?)?
    Ok(())
"#,
        "True\n",
    );
}

#[test]
fn a_hook_may_call_the_functions_it_names() {
    assert_stdout(
        r#"
from std.bigint import BigInt, from_i64
import std.decimal as decimal
from std.decimal import Decimal

def twice(f: Callable[[i64], i64], n: i64) -> i64:
    f(f(n))

def same(n: i64) -> i64:
    n

class Text:
    n: i64

    def key(self) -> Result[i64, str]:
        if self.n < 0:
            return Err("negative")
        Ok(self.n)

    def __cmp__(self, other: &Text) -> Order:
        a = f"{self.n}".unwrap()
        b = f"{other.n}".unwrap()
        c = twice(same, self.n)
        d = twice(def(n: i64) -> i64: n, other.n)
        e = self.key().map_error(def(e: str) -> i64: 0).unwrap_or(0)
        a.compare(&b).then(c.compare(&d)).then(e.compare(&c))

class Ratio:
    p: BigInt
    q: BigInt

    def __cmp__(self, other: &Ratio) -> Order:
        a = (&self.p * &other.q).unwrap()
        b = (&other.p * &self.q).unwrap()
        a.cmp(&b).compare(&0)

class Line:
    price: Decimal
    name: str

    def __cmp__(self, other: &Line) -> Order:
        self.price.compare(&other.price).then(self.name.compare(&other.name))

def main() -> Result[(), AllocError | IoError]:
    print(Text(10) < Text(9), Text(9) == Text(9))?
    third = Ratio(from_i64(1), from_i64(3))
    print(third < Ratio(from_i64(1), from_i64(2)), third == Ratio(from_i64(2), from_i64(6)))?
    one = Line(decimal.from_int(1), "b")
    print(one < Line(decimal.from_int(2), "a"), one > Line(decimal.from_int(1), "a"))?
    print(one.price.compare(&one.price) == Order.Equal, one.price.compare(&one.price) == decimal.Order.Equal)?
    Ok(())
"#,
        "True True\nTrue True\nTrue True\nTrue True\n",
    );
}

#[test]
fn a_hook_cannot_reach_effects_through_a_function_value() {
    let shout = "def shout(n: i64) -> i64:\n    print(n).unwrap()\n    n\ndef apply(f: Callable[[i64], i64], n: i64) -> i64:\n    f(n)\n";
    for (declarations, field, body) in [
        ("", "v: i64", "_ = apply(shout, self.v)"),
        (
            "",
            "v: i64",
            "_ = apply(def(n: i64) -> i64: shout(n), self.v)",
        ),
        (
            "def pick() -> Callable[[i64], i64]:\n    shout\n",
            "v: i64",
            "f = pick()\n        _ = f(self.v)",
        ),
        ("", "v: Callable[[i64], i64]", "_ = (self.v)(1)"),
        (
            "protocol Speaker:\n    def speak(self) -> i64:\n        pass\nclass Loud:\n    n: i64\n    def speak(self) -> i64:\n        shout(self.n)\n",
            "v: Box[Speaker]",
            "_ = self.v.speak()",
        ),
        (
            "class Inner:\n    f: Callable[[i64], i64]\n",
            "v: Option[Inner]",
            "match &self.v:\n            case Some(inner):\n                _ = apply(inner.f, 1)\n            case _:\n                ()",
        ),
    ] {
        rejected(
            &format!(
                "{shout}{declarations}class T:\n    {field}\n    def __cmp__(self, other: &T) -> Order:\n        {body}\n        Order.Less\ndef less(a: &T, b: &T) -> bool:\n    a < b\nprint(1).unwrap()"
            ),
            "`T.__cmp__` must only compute",
        );
    }
}

/// Each function here binds `Order` to something else; the rest of the module
/// keeps the prelude's.
#[test]
fn a_function_can_bind_its_own_order() {
    assert_stdout(
        r#"
import std.decimal as decimal

@copy
enum Drink:
    Tea
    Milk

def local_import() -> bool:
    from std.decimal import Decimal as Order, from_int
    a: Order = from_int(1)
    a.scale() == 0

def same_type() -> bool:
    from std.decimal import Order
    Order.Less == Order.Less

def local_alias(n: i64) -> i64:
    type Order = i64
    m: Order = n
    m

def alias_of_enum() -> bool:
    type Order = Drink
    Order.Tea == Drink.Tea

def namespace() -> bool:
    import std.decimal as Order
    Order.from_int(4).scale() == 0

def parameter[Order](value: Order) -> Order:
    value

def variable() -> i64:
    Order = 3
    Order

def prelude(a: i64, b: i64) -> bool:
    a.compare(&b) == Order.Less

def main() -> Result[(), AllocError | IoError]:
    print(local_import(), same_type(), local_alias(5), alias_of_enum())?
    print(namespace(), parameter(7), variable(), prelude(1, 2))?
    Ok(())
"#,
        "True True 5 True\nTrue 7 3 True\n",
    );
}
