mod support;

#[test]
fn structural_methods_work_with_shared_mutable_and_returned_borrows() {
    let out = support::run(
        r#"
protocol Readable:
    def read(self) -> str:
        pass
protocol Incrementable:
    def increment(self: &mut Incrementable, amount: i64) -> Result[(), OverflowError[i64]]:
        pass
    def view(self) -> &i64:
        pass
class Text:
    value: str
    def read(self) -> str:
        self.value
class Counter:
    value: i64
    def increment(self: &mut Counter, amount: i64) -> Result[(), OverflowError[i64]]:
        self.value = self.value + amount
        Ok(())
    def view(self) -> &i64:
        &self.value
def read[T: Readable](source: &T) -> str:
    source.read()
def increment[T: Incrementable](source: &mut T) -> Result[(), IoError | OverflowError[i64]]:
    source.increment(2)?
    print(source.view())?
    Ok(())
def main() -> Result[(), IoError | OverflowError[i64]]:
    text = Text("hello")
    print(read[Text](&text))?
    print(read(&text))?
    mut counter = Counter(3)
    increment[Counter](&mut counter)?
    increment(&mut counter)?
    print(counter.value)?
    Ok(())
"#,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "hello\nhello\n5\n7\n7\n"
    );
}

#[test]
fn constraints_check_every_required_method_and_exact_signature() {
    let prefix = "protocol Readable:\n    def read(self) -> i64:\n        pass\ndef accepts[T: Readable](value: &T) -> ():\n    pass\n";
    for (declaration, expected) in [
        ("class Bad:\n    value: i64\n", "missing method `read`"),
        (
            "class Bad:\n    value: i64\n    def read(self) -> str:\n        return 'bad'\n",
            "signature of `read`",
        ),
        (
            "class Bad:\n    value: i64\n    def read(self: &mut Bad) -> i64:\n        self.value\n",
            "signature of `read`",
        ),
        (
            "class Bad:\n    value: i64\n    def read(self, n: i64) -> i64:\n        n\n",
            "signature of `read`",
        ),
    ] {
        for callee in ["accepts[Bad]", "accepts"] {
            let source = format!("{prefix}{declaration}x = Bad(1)\n{callee}(&x)");
            let error = support::check_source(&source).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
    }
    for source in [
        "protocol P:\n    def f(self) -> i64:\n        1",
        "protocol P:\n    def f(self: i64) -> i64:\n        pass",
        "protocol P:\n    def f(self) -> Missing:\n        pass",
        "protocol P:\n    def f(self) -> i64:\n        pass\ndef f(x: P) -> ():\n    pass",
    ] {
        assert!(support::check_source(source).is_err(), "{source}");
    }
}

#[test]
fn protocol_names_conflict_with_functions_and_templates() {
    let protocol = "protocol Readable:\n    def read(self) -> i64:\n        pass\n";
    for function in [
        "def Readable() -> i64:\n    1\n",
        "def Readable[T](x: T) -> T:\n    x\n",
    ] {
        let error = support::check_source(&format!("{protocol}{function}"))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("protocol `Readable` is already defined or conflicts"),
            "{error}"
        );
    }
}

const BUILTIN_PROTOCOLS: &str = r#"
protocol Buffer:
    type Item
    type Error

    def append(self: &mut Buffer, value: Item) -> Result[(), Error]:
        pass

    def len(self) -> i64:
        pass

    def pop(self: &mut Buffer) -> Option[Item]:
        pass

class Ring:
    items: list[i64]

    def append(self: &mut Ring, value: i64) -> Result[(), AllocError]:
        self.items.append(value)

    def len(self) -> i64:
        len(self.items)

    def pop(self: &mut Ring) -> Option[i64]:
        self.items.pop()

class Token:
    text: str

def fill[B: Buffer](out: &mut B, a: B.Item, b: B.Item) -> Result[i64, B.Error]:
    out.append(a)?
    out.append(b)?
    Ok(out.len())

protocol Keyed:
    type Error

    def insert(self: &mut Keyed, key: str, value: i64) -> Result[(), Error]:
        pass

    def get(self, key: &str) -> Option[i64]:
        pass

    def pop(self: &mut Keyed, key: &str) -> Option[i64]:
        pass

def put[K: Keyed](m: &mut K) -> Result[(Option[i64], Option[i64]), K.Error]:
    m.insert("x", 3)?
    m.insert("y", 4)?
    Ok((m.get(&"x"), m.pop(&"y")))

protocol Bag:
    type Error

    def add(self: &mut Bag, value: i64) -> Result[(), Error]:
        pass

    def insert(self: &mut Bag, value: i64) -> Result[bool, Error]:
        pass

    def discard(self: &mut Bag, value: &i64) -> bool:
        pass

def churn[B: Bag](b: &mut B) -> Result[(bool, bool), B.Error]:
    b.add(4)?
    fresh = b.insert(5)?
    Ok((fresh, b.discard(&4)))
"#;

#[test]
fn builtin_collections_satisfy_protocols_with_associated_types() {
    support::assert_stdout(
        &format!(
            "{BUILTIN_PROTOCOLS}{}",
            r#"
def main() -> Result[(), AllocError | IoError]:
    mut words: list[str] = []?
    print(fill(&mut words, "a", "b")?, words.pop())?
    mut tokens: list[Token] = []?
    first = Token("moved")
    print(fill(&mut tokens, first, Token("too"))?, tokens[0].text)?
    mut ring = Ring([]?)
    print(fill(&mut ring, 1, 2)?, ring.pop())?
    mut counts: dict[str, i64] = {}?
    print(put(&mut counts)?, counts.len())?
    mut seen: set[i64] = set()?
    print(churn(&mut seen)?, seen.len())?
    Ok(())
"#
        ),
        "2 Option[str].Some(\"b\")\n2 moved\n2 Option[i64].Some(2)\n(Option[i64].Some(3), Option[i64].Some(4)) 1\n(True, True) 1\n",
    );
}

#[test]
fn builtin_list_pop_overloads_select_by_requirement_shape() {
    support::assert_stdout(
        r#"
protocol Stack:
    type Item

    def pop(self: &mut Stack) -> Option[Item]:
        pass

protocol Indexed:
    type Item

    def pop(self: &mut Indexed, index: i64) -> Option[Item]:
        pass

def last[S: Stack](s: &mut S) -> Option[S.Item]:
    s.pop()

def front[S: Indexed](s: &mut S) -> Option[S.Item]:
    s.pop(0)

def main() -> Result[(), AllocError | IoError]:
    mut xs = [1, 2, 3]?
    print(last(&mut xs), front(&mut xs), xs)?
    Ok(())
"#,
        "Option[i64].Some(3) Option[i64].Some(1) [2]\n",
    );
}

#[test]
fn builtin_collection_len_and_capacity_methods() {
    support::assert_stdout(
        r#"
def main() -> Result[(), AllocError | IoError]:
    mut xs: list[i64] = []?
    xs.reserve(8)?
    xs.append(1)?
    d = {"a": 1, "b": 2}?
    s = {1, 2, 3}?
    print(xs.len(), xs.capacity() >= 8, d.len(), s.len())?
    Ok(())
"#,
        "1 True 2 3\n",
    );
    for (source, expected) in [
        ("xs = [1].unwrap()\nn = xs.len(1)", "len takes no arguments"),
        (
            "d = {1: 2}.unwrap()\nn = d.capacity()",
            "unsupported dictionary method `capacity`",
        ),
    ] {
        let message = support::check_diagnostic(source);
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn builtin_collection_protocol_mismatches() {
    for (source, expected) in [
        (
            r#"
protocol Grow:
    def append(self, value: i64) -> Result[(), AllocError]:
        pass
def push[G: Grow](g: &G) -> ():
    pass
xs = [1].unwrap()
push(&xs)
"#,
            "list[i64] does not satisfy Grow: signature of `append` does not match",
        ),
        (
            r#"
protocol Shrink:
    def shrink(self: &mut Shrink) -> ():
        pass
def take[L: Shrink](l: &mut L) -> ():
    pass
mut xs = [1].unwrap()
take(&mut xs)
"#,
            "list[i64] does not satisfy Shrink: missing method `shrink`",
        ),
        (
            r#"
protocol Peek:
    type Item
    def get(self, index: i64) -> Option[Item]:
        pass
def peek[P: Peek](p: &P) -> ():
    pass
class Handle:
    fd: i64
xs = [Handle(1)].unwrap()
peek(&xs)
"#,
            "`get` copies the element, and Handle is not copyable",
        ),
        (
            r#"
protocol Sized:
    def len(self) -> i64:
        pass
b = Box[Sized]([1].unwrap()).unwrap()
"#,
            "list, dictionary, and set methods have no boxed form",
        ),
    ] {
        let message = support::check_diagnostic(source);
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn parameterized_protocol_with_capacity_accepts_builtin_list() {
    support::assert_stdout(
        r#"
protocol ListProtocol[T]:
    type Error

    def append(self: &mut ListProtocol, value: T) -> Result[(), Error]:
        pass
    def capacity(self) -> i64:
        pass

def read_into[L: ListProtocol[i64]](out: &mut L) -> Result[bool, L.Error]:
    out.append(5)?
    Ok(out.capacity() >= 4)

def main() -> Result[(), AllocError | IoError]:
    mut xs: list[i64] = []?
    xs.reserve(4)?
    print(read_into(&mut xs)?, xs)?
    Ok(())
"#,
        "True [5]\n",
    );
}

#[test]
fn every_offered_list_method_works_through_a_bound() {
    support::assert_stdout(
        r#"class Tok:
    text: str

protocol L:
    type Item
    type E
    def append(self: &mut L, value: Item) -> Result[(), E]:
        pass
    def insert(self: &mut L, index: i64, value: Item) -> Result[(), E | IndexError[Item]]:
        pass
    def extend(self: &mut L, other: list[Item]) -> Result[(), E]:
        pass
    def pop(self: &mut L, index: i64) -> Option[Item]:
        pass
    def reverse(self: &mut L) -> ():
        pass
    def swap(self: &mut L, i: i64, j: i64) -> ():
        pass
    def clear(self: &mut L) -> ():
        pass
    def reserve(self: &mut L, n: i64) -> Result[(), E]:
        pass
    def capacity(self) -> i64:
        pass
    def len(self) -> i64:
        pass

def go[X: L](x: &mut X, a: X.Item, b: X.Item, c: list[X.Item]) -> Result[(i64, i64), X.E | IndexError[X.Item]]:
    x.reserve(4)?
    x.append(a)?
    x.insert(0, b)?
    x.extend(c)?
    x.reverse()
    x.swap(0, 1)
    p = x.pop(0)
    n = x.len()
    k = x.capacity()
    x.clear()
    Ok((n, k))

def main() -> Result[(), AllocError | IndexError[Tok] | IndexError[i64] | IoError]:
    mut xs: list[Tok] = []?
    more = [Tok("c"), Tok("d")]?
    print(go(&mut xs, Tok("a"), Tok("b"), more)?)?
    mut ys: list[i64] = []?
    print(go(&mut ys, 1, 2, [3, 4]?)?, ys)?
    Ok(())
"#,
        "(3, 4)\n(3, 4) []\n",
    );
}

#[test]
fn every_offered_set_and_dict_method_works_through_a_bound() {
    support::assert_stdout(
        r#"class Tok:
    text: str

protocol S:
    type Item
    type E
    def add(self: &mut S, value: Item) -> Result[(), E]:
        pass
    def insert(self: &mut S, value: Item) -> Result[bool, E]:
        pass
    def discard(self: &mut S, value: &Item) -> bool:
        pass
    def pop(self: &mut S) -> Option[Item]:
        pass
    def update(self: &mut S, other: set[Item]) -> Result[(), E]:
        pass
    def clear(self: &mut S) -> ():
        pass
    def reserve(self: &mut S, n: i64) -> Result[(), E]:
        pass
    def len(self) -> i64:
        pass

def gs[X: S](x: &mut X, a: X.Item, b: X.Item, probe: &X.Item, c: set[X.Item]) -> Result[(bool, bool, i64), X.E]:
    x.reserve(4)?
    x.add(a)?
    f = x.insert(b)?
    d = x.discard(probe)
    x.update(c)?
    p = x.pop()
    n = x.len()
    x.clear()
    Ok((f, d, n))

protocol D:
    type K
    type V
    type E
    def insert(self: &mut D, key: K, value: V) -> Result[(), E]:
        pass
    def pop(self: &mut D, key: &K) -> Option[V]:
        pass
    def get(self, key: &K) -> Option[V]:
        pass
    def update(self: &mut D, other: dict[K, V]) -> Result[(), E]:
        pass
    def reserve(self: &mut D, n: i64) -> Result[(), E]:
        pass
    def clear(self: &mut D) -> ():
        pass
    def len(self) -> i64:
        pass

protocol DG:
    type K
    type V
    def get(self, key: &K, default: V) -> V:
        pass

def gd[X: D](x: &mut X, k: X.K, k2: X.K, v: X.V, v2: X.V, probe: &X.K, other: dict[X.K, X.V]) -> Result[(Option[X.V], Option[X.V], i64), X.E]:
    x.reserve(3)?
    x.insert(k, v)?
    x.insert(k2, v2)?
    g = x.get(probe)
    p = x.pop(probe)
    x.update(other)?
    n = x.len()
    x.clear()
    Ok((g, p, n))

def gg[X: DG](x: &X, probe: &X.K, dflt: X.V) -> X.V:
    x.get(probe, dflt)

def main() -> Result[(), AllocError | IoError]:
    mut s: set[str] = set()?
    key = "a"
    print(gs(&mut s, "a", "b", &key, {"c"}?)?)?
    mut d: dict[str, str] = {}?
    print(gd(&mut d, "a", "b", "x", "y", &key, {"z": "w"}?)?)?
    d2 = {"q": "r"}?
    print(gg(&d2, &key, "none"), gg(&d2, &"q", "none"))?
    Ok(())
"#,
        "(True, True, 1)\n(Option[str].Some(\"x\"), Option[str].Some(\"x\"), 2)\nnone r\n",
    );
}

#[test]
fn list_capacity_reports_reserved_rows() {
    support::assert_stdout(
        r#"import std.alloc as alloc

protocol Cap:
    type E
    def append(self: &mut Cap, value: i64) -> Result[(), E]:
        pass
    def capacity(self) -> i64:
        pass

def fill[C: Cap](c: &mut C) -> Result[i64, C.E]:
    c.append(1)?
    Ok(c.capacity())

def main() -> Result[(), AllocError | IoError]:
    owner = alloc.system()
    mut values = owner.empty_list[i64]()?
    print(values.capacity())?
    mut w = owner.list_with_capacity[i64](10)?
    # `list_with_capacity` promises at least the requested capacity.
    reserved = w.capacity()
    print(reserved >= 10, fill(&mut w)? == reserved)?
    drop(owner)
    Ok(())
"#,
        "0\nTrue True\n",
    );
}

#[test]
fn collection_len_method_is_known_nonnegative() {
    // `len(xs) // 2 + 1` cannot overflow; the method form carries the same fact.
    support::assert_stdout(
        r#"
def half(xs: &list[i64]) -> i64:
    xs.len() // 2 + 1

def main() -> Result[(), AllocError | IoError]:
    d = {1: 2}?
    s = {1, 2, 3}?
    print(half(&[1, 2, 3]?), d.len() // 2 + 1, s.len() // 2 + 1)?
    Ok(())
"#,
        "2 1 2\n",
    );
}

#[test]
fn builtin_lookup_mismatch_hints_at_borrowed_arguments() {
    let message = support::check_diagnostic(
        r#"
protocol Drop:
    def discard(self: &mut Drop, value: i64) -> bool:
        pass
def remove[D: Drop](d: &mut D) -> bool:
    d.discard(1)
mut s = {1}.unwrap()
_ = remove(&mut s)
"#,
    );
    assert!(message.contains("must take it borrowed"), "{message}");
}
