mod support;
use std::process::Command;

fn run(source: &str, expected: &str) {
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("program");
    support::compile_source_to_executable(source, &executable)
        .unwrap_or_else(|e| panic!("{source}\n{e}"));
    let output = Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        expected,
        "{source}"
    );
}

fn reject(source: &str, expected: &str) {
    let directory = tempfile::tempdir().unwrap();
    let error = support::compile_source_to_executable(source, &directory.path().join("program"))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(expected),
        "{source}\nexpected {expected:?}, got {error}"
    );
}

const POINT: &str = r#"
class Point:
    x: i64
    y: i64
    def magnitude_squared(self) -> Result[i64, OverflowError[i64]]:
        Ok(self.x * self.x + self.y * self.y)
    def shift(self: &mut Point, amount: i64) -> Result[(), OverflowError[i64]]:
        self.x = self.x + amount
        self.y = self.y + amount
        Ok(())
"#;
const RESOURCE: &str = r#"
class Resource:
    name: str
    def __del__(self) -> ():
        print(self.name).unwrap()
"#;

#[test]
fn fields_constructors_methods_and_copy() {
    run(
        &format!(
            "{POINT}\nmut p = Point(3, 4)\nprint(p.magnitude_squared().unwrap()).unwrap()\np.shift(1).unwrap()\nmut q = copy(p).unwrap()\nq.x = 20\nprint(p).unwrap()\nprint(q).unwrap()\nprint(p == q).unwrap()\nprint(Point(2, 3).magnitude_squared().unwrap()).unwrap()"
        ),
        "25\nPoint(x=4, y=5)\nPoint(x=20, y=5)\nFalse\n13\n",
    );
}

#[test]
fn equality_opt_out_propagates_through_containers() {
    let types = r#"
@copy
@no_equality
class Exact[T]:
    value: T
    def same_value(self, other: &Exact[T]) -> bool:
        self.value == other.value

class Invoice:
    amount: Exact[i64]
"#;
    for expression in [
        "a == b",
        "a != b",
        "left == right",
        "(a, 1) == (b, 1)",
        "Some(a) == Some(b)",
        "Invoice(a) == Invoice(b)",
        "{1: a}.unwrap() == {1: b}.unwrap()",
        "[a].unwrap() == [b].unwrap()",
        "&items[:] == &items[:]",
        "a in items",
        "a in &items[:]",
        "items.count(a)",
        "[a].unwrap().count(a)",
    ] {
        reject(
            &format!(
                "{types}\na = Exact(1)\nb = Exact(1)\nleft = &a\nright = &b\nitems = [a].unwrap()\nprint({expression}).unwrap()"
            ),
            "automatic equality is disabled",
        );
    }
    reject(
        &format!("{types}\nitems: dict[Exact[i64], i64] = {{}}.unwrap()"),
        "this `@no_equality` class has no key projection",
    );
    reject(
        &format!("{types}\nitems: set[(Exact[i64], i64)] = set().unwrap()"),
        "this `@no_equality` class has no key projection",
    );
    reject(
        &format!("{types}\nrows = clist[Exact[i64]]()\nprint(rows == rows).unwrap()"),
        "automatic equality is disabled",
    );
    run(
        &format!("{types}\na = Exact(1)\nb = a\nprint(a.same_value(&b)).unwrap()"),
        "True\n",
    );
}

#[test]
fn wrapping_method_names_use_class_signatures() {
    run(
        r#"
class Counter:
    total: i64
    def wrapping_add(self: &Counter, other: i64) -> Result[i64, OverflowError[i64]]:
        Ok(self.total + other)
    def wrapping_sub(self: &Counter) -> Result[i64, OverflowError[i64]]:
        Ok(self.total - 1)
    def wrapping_mul(self: &Counter, left: i64, right: i64) -> Result[i64, OverflowError[i64]]:
        Ok(self.total * left * right)
c = Counter(3)
print(c.wrapping_add(2).unwrap()).unwrap()
print(c.wrapping_sub().unwrap()).unwrap()
print(c.wrapping_mul(2, 4).unwrap()).unwrap()
r = &c
print(r.wrapping_add(2).unwrap()).unwrap()
print(r.wrapping_sub().unwrap()).unwrap()
print(r.wrapping_mul(2, 4).unwrap()).unwrap()
print(Counter(3).wrapping_add(2).unwrap()).unwrap()
print(Counter(3).wrapping_sub().unwrap()).unwrap()
print(Counter(3).wrapping_mul(2, 4).unwrap()).unwrap()
"#,
        "5\n2\n24\n5\n2\n24\n5\n2\n24\n",
    );
}

#[test]
fn explicit_constructor_and_control_flow() {
    run(
        r#"
class Pair:
    x: i64
    y: i64
    def __init__(self, x: i64, positive: bool) -> Result[(), OverflowError[i64]]:
        if positive:
            self.x = x
        else:
            self.x = -x
        self.y = self.x + 1
        Ok(())
print(Pair(3, False).unwrap()).unwrap()
"#,
        "Pair(x=-3, y=-2)\n",
    );
}

#[test]
fn nested_field_borrows_and_collection_mutation() {
    run(
        &format!(
            r#"{POINT}
class Drawing:
    origin: Point
    values: list[i64]
mut drawing = Drawing(Point(1, 2), [3].unwrap())
drawing.origin.shift(2).unwrap()
r = &mut drawing.origin.x
*r = 8
drawing.values.append(len(drawing.values)).unwrap()
drawing.values[0] = 9
v = &drawing.origin
print(v.magnitude_squared().unwrap()).unwrap()
print(drawing).unwrap()
"#
        ),
        "80\nDrawing(origin=Point(x=8, y=4), values=[9, 1])\n",
    );
}

#[test]
fn aliases_and_forward_field_types() {
    run(
        r#"
type P = Point
class Crate:
    point: P
enum Value:
    Position(Crate)
class Point:
    x: i64
print(Value.Position(Crate(P(3)))).unwrap()
class Empty:
    pass
print(Empty()).unwrap()
"#,
        "Value.Position(Crate(point=Point(x=3)))\nEmpty()\n",
    );
}

#[test]
fn scope_move_replace_return_and_early_drop() {
    run(
        &format!(
            r#"{RESOURCE}
def make() -> Resource:
    Resource("returned")
def consume(value: Resource) -> ():
    print("consume").unwrap()
def demo() -> ():
    a = Resource("first")
    mut b = Resource("old")
    b = Resource("replacement")
    c = a
    drop(c)
    consume(make())
    print("end").unwrap()
demo()
"#
        ),
        "old\nfirst\nconsume\nreturned\nend\nreplacement\n",
    );
}

#[test]
fn parent_then_fields_and_synchronous_nested_drop() {
    run(
        &format!(
            r#"{RESOURCE}
class Parent:
    first: Resource
    second: Resource
    def __del__(self) -> ():
        print("parent").unwrap()
        drop(Resource("inside"))
        print("after").unwrap()
class Outer:
    first: Parent
    second: Resource
drop(Outer(Parent(Resource("a"), Resource("b")), Resource("c")))
print("finished").unwrap()
"#
        ),
        "parent\ninside\nafter\na\nb\nc\nfinished\n",
    );
}

#[test]
fn collection_destructor_order() {
    run(
        &format!(
            r#"{RESOURCE}
drop([Resource("a"), Resource("b")])
drop({{1: Resource("c"), 2: Resource("d")}})
"#
        ),
        "a\nb\nc\nd\n",
    );
}

#[test]
fn resource_cleanup_happens_before_tail_callee() {
    run(
        &format!(
            r#"{RESOURCE}
def callee() -> i64:
    print("callee").unwrap()
    42
def caller() -> i64:
    r = Resource("drop")
    return callee()
print(caller()).unwrap()
"#
        ),
        "drop\ncallee\n42\n",
    );
}

#[test]
fn generator_capture_and_abandonment() {
    run(
        &format!(
            r#"{RESOURCE}
def values(a: Resource, b: Resource) -> Generator[i64]:
    c = Resource("local")
    yield 1
    print("complete").unwrap()
drop(values(Resource("unstarted a"), Resource("unstarted b")))
mut it = values(Resource("a"), Resource("b"))
print(next(it)).unwrap()
drop(it)
mut done = values(Resource("finished a"), Resource("finished b"))
next(done)
next(done)
"#
        ),
        "unstarted b\nunstarted a\nOption[i64].Some(1)\nlocal\nb\na\ncomplete\nlocal\nfinished b\nfinished a\n",
    );
}

#[test]
fn custom_drop_can_read_and_mutate_fields() {
    run(
        &format!(
            r#"{RESOURCE}
class Wrapper:
    r: Resource
    values: list[i64]
    def __del__(self) -> ():
        self.r = Resource("new")
        self.values.append(9).unwrap()
        print(self.values).unwrap()
drop(Wrapper(Resource("old"), [1].unwrap()))
"#
        ),
        "old\n[1, 9]\nnew\n",
    );
}

#[test]
fn initialization_errors() {
    for (body, diagnostic) in [
        ("pass", "fields not initialized"),
        ("self.x = self.y\n        self.y = 1", "not initialized"),
        (
            "if True:\n            self.x = 1\n        self.y = 2",
            "fields not initialized",
        ),
        (
            "print(self).unwrap()\n        self.x = 1\n        self.y = 2",
            "fields not initialized",
        ),
        ("return", "fields not initialized"),
        ("for self in [1]:\n            pass", "cannot rebind self"),
    ] {
        reject(
            &format!(
                "class C:\n    x: i64\n    y: i64\n    def __init__(self) -> ():\n        {body}"
            ),
            diagnostic,
        );
    }
}

#[test]
fn invalid_lifecycle_methods() {
    for (source, diagnostic) in [
        (
            "class C:\n    def __init__(self) -> i64:\n        1",
            "must return ()",
        ),
        (
            "class C:\n    def __del__(self, x: i64) -> ():\n        pass",
            "takes only self",
        ),
        (
            "class C:\n    def __del__(self: &C) -> ():\n        pass",
            "lifecycle methods require",
        ),
        (
            "class C:\n    def method() -> ():\n        pass",
            "self receiver",
        ),
    ] {
        reject(source, diagnostic);
    }
    reject(
        &format!("{RESOURCE}\nr = Resource('x')\nr.__del__()"),
        "cannot be called directly",
    );
}

#[test]
fn owned_fields_and_copy_restrictions() {
    reject(
        &format!("{RESOURCE}\nr = Resource('x')\ncopy(r).unwrap()"),
        "cannot be copied",
    );
    reject(
        &format!("{RESOURCE}\nr = [Resource('x')].unwrap()\ncopy(r).unwrap()"),
        "cannot be copied",
    );
    reject(
        &format!("{RESOURCE}\nr = Option[Resource].Some(Resource('x'))\ncopy(r).unwrap()"),
        "cannot be copied",
    );
    reject(
        &format!(
            "{RESOURCE}\nclass Crate:\n    r: Resource\nb = Crate(Resource('x'))\nx = b.r\ny = b"
        ),
        "use of partly moved binding `b`",
    );
}

#[test]
fn field_borrow_conflicts_and_mutability() {
    reject(&format!("{POINT}\np = Point(1, 2)\np.x = 3"), "mut binding");
    reject(
        &format!("{POINT}\np = Point(1, 2)\np.shift(3).unwrap()"),
        "mut binding",
    );
    run(
        &format!("{POINT}\nmut p = Point(1, 2)\nr = &p.x\np.y = 3\nprint(r).unwrap()"),
        "1\n",
    );
    reject(
        &format!("{POINT}\nmut p = Point(1, 2)\nr = &p.x\ndrop(p)\nprint(r).unwrap()"),
        "moved",
    );
    reject(
        &format!("{POINT}\nmut p = Point(1, 2)\nr = &mut p\n*r = Point(3, 4)"),
        "cannot replace a whole class",
    );
    reject(
        &format!("{POINT}\np = Point(1, 2)\nq = p\nprint(p).unwrap()"),
        "moved",
    );
}

#[test]
fn bare_self_mutation_names_the_supported_receiver_signature() {
    for body in [
        "self.value = self.value + 1",
        "increment(&mut self.value)?",
        "self.increment()?",
    ] {
        let source = format!(
            "def increment(value: &mut i64) -> Result[(), OverflowError[i64]]:\n    *value = *value + 1\n    Ok(())\nclass Counter:\n    value: i64\n    def increment(self: &mut Counter) -> Result[(), OverflowError[i64]]:\n        self.value = self.value + 1\n        Ok(())\n    def change(self) -> Result[(), OverflowError[i64]]:\n        {body}\n        Ok(())\nmut counter = Counter(1)\ncounter.change().unwrap()\nprint(counter.value).unwrap()\n"
        );
        reject(&source, "declare `self: &mut Counter`");
        run(
            &source.replace("def change(self)", "def change(self: &mut Counter)"),
            "2\n",
        );
    }
}

#[test]
fn bare_self_hint_survives_generic_method_specialization() {
    let source = "class Counter:\n    value: i64\n    def change[T: IntType](self, amount: T) -> Result[(), OverflowError[i64]]:\n        self.value = self.value + i64(amount)\n        Ok(())\nmut counter = Counter(1)\ncounter.change(2u8).unwrap()\nprint(counter.value).unwrap()\n";
    reject(source, "declare `self: &mut Counter`");
    run(&source.replace("(self,", "(self: &mut Counter,"), "3\n");
}

#[test]
fn generic_class_self_hint_uses_the_declared_type_parameters() {
    let source = "class Cell[T]:\n    value: T\n    def replace(self, value: T) -> ():\n        self.value = value\nmut cell = Cell[i64](1)\ncell.replace(2)\nprint(cell.value).unwrap()\n";
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(
        error.contains("using the class's type parameters"),
        "{error}"
    );
    assert!(!error.contains("self: &mut Cell[i64]"), "{error}");
    run(&source.replace("(self,", "(self: &mut Cell[T],"), "2\n");
}

#[test]
fn shared_reference_errors_do_not_suggest_changing_a_bare_receiver() {
    for source in [
        "class C:\n    value: i64\n    def change(self: &C) -> ():\n        self.value = 1\n",
        "class C:\n    value: i64\n    def change(self, other: &C) -> ():\n        other.value = 1\n",
        "class C:\n    value: i64\ndef change(self: &C) -> ():\n    self.value = 1\n",
        "class C:\n    value: i64\n    def __del__(self) -> ():\n        shared = &self\n        shared.value = 1\n",
    ] {
        let directory = tempfile::tempdir().unwrap();
        let error =
            support::compile_source_to_executable(source, &directory.path().join("program"))
                .unwrap_err()
                .to_string();
        assert!(
            error.contains("cannot borrow shared reference as mutable"),
            "{source}\n{error}"
        );
        assert!(!error.contains("declare `self:"), "{source}\n{error}");
    }
}

#[test]
fn method_reference_arguments_reborrow_for_the_whole_call() {
    let source = r#"
class Counter:
    value: i64
    def add_to(self, destination: &mut i64, source: &i64) -> Result[(), OverflowError[i64]]:
        *destination = *destination + self.value + *source
        Ok(())
mut n = 1
mut other = 2
c = Counter(3)
destination = &mut n
source = &other
c.add_to(destination, source).unwrap()
print(n).unwrap()
print(other).unwrap()
"#;
    run(source, "6\n2\n");
    // The argument's last shared use finishes before receiver activation.
    run(
        &format!(
            "{POINT}\nmut p = Point(1, 2)\nr = &p\np.shift(r.x).unwrap()\nprint(p.x).unwrap()"
        ),
        "2\n",
    );
    reject(
        &format!(
            "{POINT}\nmut p = Point(1, 2)\nr = &p\np.shift(r.x).unwrap()\nprint(r.x).unwrap()"
        ),
        "conflicting borrow",
    );
}

#[test]
fn disjoint_fields_support_simultaneous_exclusive_loans() {
    run(
        &format!(
            r#"{POINT}
class Pair:
    left: Point
    right: Point
mut pair = Pair(Point(1, 2), Point(3, 4))
x = &mut pair.left.x
y = &mut pair.left.y
right = &mut pair.right
new_x = checked:
    *x + 10
*x = new_x.unwrap()
new_y = checked:
    *y + 20
*y = new_y.unwrap()
right.shift(30).unwrap()
print(*x).unwrap()
print(*y).unwrap()
print(pair.right).unwrap()
"#
        ),
        "11\n22\nPoint(x=33, y=34)\n",
    );
}

#[test]
fn projected_loans_still_reject_overlapping_places_and_parent_access() {
    for body in [
        "r = &mut p.x\ns = &p.x\nprint(r).unwrap()",
        "r = &p.x\np.shift(1).unwrap()\nprint(r).unwrap()",
        "r = &mut p\ns = &mut r.x\nr.shift(1).unwrap()\nprint(s).unwrap()",
    ] {
        reject(
            &format!("{POINT}\nmut p = Point(1, 2)\n{body}"),
            "conflicting borrow",
        );
    }
    reject(
        &format!(
            r#"{POINT}
class Outer:
    point: Point
mut outer = Outer(Point(1, 2))
x = &outer.point.x
outer.point = Point(3, 4)
print(x).unwrap()
"#
        ),
        "conflicting borrow",
    );
}

#[test]
fn temporary_receivers_finish_at_expression_end() {
    run(
        &format!(
            r#"{RESOURCE}
class Wrapper:
    r: Resource
    def size(self) -> i64:
        len(self.r.name)
print(Wrapper(Resource("temporary")).size()).unwrap()
print("after").unwrap()
"#
        ),
        "9\ntemporary\nafter\n",
    );
}

/// Issue #599: a method on an element or field of a temporary borrows it in
/// place, so the temporary still destroys it at the end of the statement.
/// Under `--all-features` the allocation-checks runtime also checks at exit
/// that every name was released.
#[test]
fn methods_on_temporary_projections_drop_the_temporary() {
    run(
        r#"
class Point:
    x: i64
    name: str
    def get(self) -> i64:
        self.x
    def bump(self: &mut Point) -> Result[i64, OverflowError[i64]]:
        self.x += 1
        Ok(self.x)
    def label(self) -> &str:
        &self.name
    def __del__(self: &mut Point) -> ():
        print("drop", self.name).unwrap()
class Pair:
    point: Point
class Holder:
    items: list[Point]
    def all(self) -> &list[Point]:
        &self.items
print([Point(1, "a")].unwrap()[0].x).unwrap()
print([Point(2, "b")].unwrap()[0].get()).unwrap()
print([Point(3, "c"), Point(4, "d")].unwrap()[1].get()).unwrap()
print([Point(5, "e")].unwrap()[0].bump().unwrap()).unwrap()
print([Point(6, "f")].unwrap()[0].label()).unwrap()
print([[Point(7, "g")].unwrap()].unwrap()[0][0].get()).unwrap()
print({"k": Point(8, "h")}.unwrap()["k"].get()).unwrap()
print((Point(9, "i"), 0)[0].get()).unwrap()
print(Pair(Point(10, "j")).point.get()).unwrap()
if [Point(11, "k")].unwrap()[0].get() == 11:
    print("condition").unwrap()
h = Holder([Point(12, "l")].unwrap())
print(h.all()[0].get()).unwrap()
print("end").unwrap()
"#,
        "1\ndrop a\n2\ndrop b\n4\ndrop c\ndrop d\n6\ndrop e\nf\ndrop f\n7\ndrop g\n\
         8\ndrop h\n9\ndrop i\n10\ndrop j\ndrop k\ncondition\n12\nend\ndrop l\n",
    );
}

#[test]
fn list_iteration_moves_and_drops_each_element() {
    run(
        &format!(
            r#"{RESOURCE}
for r in [Resource("a"), Resource("b")].unwrap():
    print("body").unwrap()
print("after").unwrap()
for r in [Resource("c"), Resource("d")].unwrap():
    break
print("broken").unwrap()
"#
        ),
        "body\na\nbody\nb\nafter\nc\nd\nbroken\n",
    );
}

#[test]
fn matched_payload_is_owned_by_its_binding() {
    run(
        &format!(
            r#"{RESOURCE}
match Option[Resource].Some(Resource("payload")):
    case Some(r):
        drop(r)
        print("after drop").unwrap()
    case Nothing:
        pass
print("after match").unwrap()
"#
        ),
        "payload\nafter drop\nafter match\n",
    );
}

#[test]
fn generator_yields_transfer_class_ownership() {
    run(
        &format!(
            r#"{RESOURCE}
def resources() -> Generator[Resource]:
    yield Resource("a")
    yield Resource("b")
for r in resources():
    print("body").unwrap()
print("after").unwrap()
"#
        ),
        "body\na\nbody\nb\nafter\n",
    );
}

#[test]
fn class_copy_recursively_duplicates_owned_fields() {
    run(
        &format!(
            r#"{POINT}
class Shape:
    origin: Point
    vertices: list[Point]
mut original = Shape(Point(1, 2), [Point(3, 4)].unwrap())
mut changed = copy(original).unwrap()
changed.origin.x = 9
changed.vertices.append(Point(5, 6)).unwrap()
print(original).unwrap()
print(changed).unwrap()
"#
        ),
        "Shape(origin=Point(x=1, y=2), vertices=[Point(x=3, y=4)])\nShape(origin=Point(x=9, y=2), vertices=[Point(x=3, y=4), Point(x=5, y=6)])\n",
    );
}

#[test]
fn initialized_early_return_and_match_paths() {
    run(
        r#"
class Crate:
    value: i64
    def __init__(self, option: Option[i64]) -> ():
        match option:
            case Some(x):
                self.value = x
                return
            case Nothing:
                self.value = 0
print(Crate(Option[i64].Some(7))).unwrap()
print(Crate(Option[i64].Nothing)).unwrap()
"#,
        "Crate(value=7)\nCrate(value=0)\n",
    );
}

#[test]
fn nested_view_storage_and_duplicate_members_are_rejected() {
    reject(
        "class C:\n    field: &i64\nclass Owner:\n    view: C",
        "view classes cannot be stored",
    );
    reject("class C:\n    field: Generator[i64]", "cannot be stored");
    reject(
        "class C:\n    x: i64\n    def x(self) -> i64:\n        0",
        "duplicate",
    );
}

#[test]
fn observed_temporaries_survive_the_full_expression() {
    run(
        &format!(
            r#"{RESOURCE}
print([Resource("element")].unwrap()[0].name).unwrap()
print(Resource("left") == Resource("right")).unwrap()
names = [Resource("item").name for n in range(2)].unwrap()
print(names).unwrap()
"#
        ),
        "element\nelement\nFalse\nright\nleft\nitem\nitem\n[\"item\", \"item\"]\n",
    );
}

#[test]
fn methods_are_namespaced_and_generated_signatures_are_bounded() {
    run(
        "class C:\n    def len(self) -> i64:\n        5\nprint(C().len()).unwrap()",
        "5\n",
    );
    let fields = (0..256)
        .map(|i| format!("    field{i}: i64\n"))
        .collect::<String>();
    reject(&format!("class Oversized:\n{fields}"), "at most 256");
}

#[test]
fn consumed_dictionary_values_transfer_cleanup_to_the_callee() {
    run(
        &format!(
            r#"{RESOURCE}
def consume(items: list[Resource]) -> ():
    for item in items:
        drop(item)
        print("after item").unwrap()
consume({{1: Resource("payload")}}.unwrap().values_snapshot().unwrap())
print("after call").unwrap()
"#
        ),
        "payload\nafter item\nafter call\n",
    );
}

#[test]
fn initializer_closures_cannot_capture_partial_self_issue_709() {
    for (output, success) in [
        ("()", "pass"),
        ("Result[(), AllocError]", "Ok(())"),
        ("Result[(), str]", "Ok(())"),
    ] {
        for body in [
            "read = def [&self]() -> i64:\n            self.second\n        self.second = read()",
            "read = def [&self]() -> Callable[[], i64]:\n            (def [&self]() -> i64: self.second)\n        self.second = read()()",
            "write = def [&mut self]() -> ():\n            self.second = 2\n        write()",
        ] {
            reject(
                &format!(
                    "class C:\n    first: i64\n    second: i64\n    def __init__(self) -> {output}:\n        self.first = 1\n        {body}\n        {success}\n"
                ),
                "fields not initialized: second",
            );
        }
    }
    // Closure-body writes never establish initialization, even if the
    // closure is called immediately. A fully initialized self is capturable.
    run(
        r#"
def read(value: &i64) -> i64:
    *value
class C:
    first: i64
    second: i64
    def __init__(self) -> Result[(), str]:
        self.first = 7
        self.second = read(&self.first)
        get = def [&self]() -> i64:
            self.second
        self.first = get()
        Ok(())
print(C().unwrap()).unwrap()
"#,
        "C(first=7, second=7)\n",
    );
}

#[test]
fn initializer_error_cannot_borrow_the_temporary_instance() {
    let error = support::check_source(
        r#"
class C:
    value: i64
    def __init__(self) -> Result[(), &i64]:
        self.value = 7
        Err(&self.value)
drop(C())
"#,
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("borrow") || error.contains("reference"),
        "{error}"
    );
}
