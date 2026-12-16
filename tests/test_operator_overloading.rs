//! Static arithmetic hooks preserve ordinary call, ownership and error contracts.
//! In-place hooks must return `()`: narrow unchecked updates deliberately keep
//! that API. The scalar native-trap and allocation probes also opt out only at
//! the primitive operation, rather than changing hook dispatch or ABI.
mod support;
use support::assert_stdout as expect;

#[test]
fn binary_unary_and_inplace_hooks_borrow_operands() {
    expect(
        r#"
class Vector:
    x: i64
    def __add__(self, other: &Vector) -> Result[Vector, OverflowError[i64]]:
        Ok(Vector(self.x + other.x))
    def __sub__(self, other: &Vector) -> Result[i64, OverflowError[i64]]:
        Ok(self.x - other.x)
    def __mul__(self, scale: i64) -> Result[Vector, OverflowError[i64]]:
        Ok(Vector(self.x * scale))
    def __rmul__(self, scale: i64) -> Result[Vector, OverflowError[i64]]:
        Ok(Vector(scale * self.x))
    def __neg__(self) -> Result[Vector, OverflowError[i64]]:
        Ok(Vector(-self.x))
    def __pos__(self) -> i64:
        self.x
    def __invert__(self) -> i64:
        ~self.x
    def __iadd__(self: &mut Vector, other: &Vector) -> ():
        unchecked:
            self.x += other.x
def main() -> Result[(), IoError | OverflowError[i64]]:
    mut a = Vector(3)
    b = Vector(4)
    print((a + b)?, (a * 2)?, (2 * a)?, (-a)?, +a, ~a)?
    difference: i64 = (a - b)?
    a += b
    print(a, b, difference)?
    print(((a + b)? + Vector(1))?, (-(a + b)?)?)?
    Ok(())
"#,
        "Vector(x=7) Vector(x=6) Vector(x=6) Vector(x=-3) 3 -4\nVector(x=7) Vector(x=4) -1\nVector(x=12) Vector(x=-11)\n",
    );
}

#[test]
fn reflected_and_inplace_operations_preserve_evaluation_order() {
    expect(
        r#"
class V:
    n: i64
    def __rsub__(self, other: i64) -> Result[i64, OverflowError[i64]]:
        Ok(other - self.n)
    def __iadd__(self: &mut V, other: i64) -> ():
        unchecked:
            self.n += other
def left() -> Result[i64, IoError]:
    print("left")?
    Ok(10)
def right() -> Result[V, IoError]:
    print("right")?
    Ok(V(3))
def index() -> Result[i64, IoError]:
    print("index")?
    Ok(0)
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    print((left()? - right()?)?)?
    mut rows = [V(1)]?
    rows[index()?] += left()?
    print(rows)?
    Ok(())
"#,
        "left\nright\n7\nindex\nleft\n[V(n=11)]\n",
    );
}

#[test]
fn fallible_hooks_propagate_and_temporaries_are_destroyed_once() {
    expect(
        r#"
class V:
    n: i64
    def __add__(self, other: &V) -> Result[V, str | OverflowError[i64]]:
        if other.n < 0:
            return Err("negative")
        Ok(V(self.n + other.n))
    def __del__(self: &mut V) -> ():
        print("drop", self.n).unwrap()
def identity[T](value: T) -> T:
    value
def sum() -> Result[(), str | IoError | OverflowError[i64]]:
    result = (identity(V(1)) + identity(V(2)))?
    print(result.n)?
    drop((V(4) + V(-1))?)
    Ok(())
print(str.repr(sum()).unwrap()).unwrap()
"#,
        "drop 2\ndrop 1\n3\ndrop -1\ndrop 4\ndrop 3\nResult[(), IoError | OverflowError[i64] | str].Err(\"negative\")\n",
    );
}

#[test]
fn generic_classes_enums_and_inferred_calls_dispatch_statically() {
    expect(
        r#"
class V[T]:
    n: T
    def __add__(self, other: &V[T]) -> Result[T, OverflowError[T]]:
        Ok(self.n + other.n)
@copy
enum Flag:
    On
    Off
    def __invert__(self) -> bool:
        match self:
            case Flag.On:
                False
            case Flag.Off:
                True
def identity[T](value: T) -> T:
    value
def at(xs: &list[i64], index: i64) -> &i64:
    # Adding zero cannot overflow, and this reference-returning helper stays scalar.
    offset = unchecked:
        identity(index) + 0
    &xs[offset]
def add[T](a: &T, b: &T) -> Result[i64, OverflowError[i64]]:
    a + b
def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    a = V[i64](2)
    b = V[i64](4)
    print((a + b)?, add(a, b)?, (identity(V[i64](5)) + b)?, ~Flag.Off)?
    xs = [12]?
    print(*at(xs, 0))?
    Ok(())
"#,
        "6 6 9 True\n12\n",
    );
}

#[test]
fn every_existing_arithmetic_token_reaches_its_hook() {
    for (op, hook) in [
        ("/", "truediv"),
        ("//", "floordiv"),
        ("%", "mod"),
        ("&", "and"),
        ("|", "or"),
        ("^", "xor"),
        ("<<", "lshift"),
        (">>", "rshift"),
    ] {
        expect(
            &format!(
                "class V:\n    n: i64\n    def __{hook}__(self, other: i64) -> Result[i64, OverflowError[i64]]:\n        Ok(self.n + other)\n    def __r{hook}__(self, other: i64) -> Result[i64, OverflowError[i64]]:\n        Ok(other - self.n)\n    def __i{hook}__(self: &mut V, other: i64) -> ():\n        unchecked:\n            self.n += other\ndef main() -> Result[(), IoError | OverflowError[i64]]:\n    mut v = V(3)\n    print((v {op} 5)?, (5 {op} v)?)?\n    v {op}= 5\n    print(v.n)?\n    Ok(())"
            ),
            "8 2\n8\n",
        );
    }
}

#[test]
fn invalid_hooks_and_mutability_are_rejected() {
    for (source, message) in [
        (
            "class V:\n    def __add__(self) -> i64:\n        1",
            "exactly",
        ),
        (
            "class V:\n    def __neg__(self: &mut V) -> i64:\n        1",
            "shared self",
        ),
        (
            "class V:\n    def __add__(self, other: V) -> i64:\n        1",
            "copyable",
        ),
        (
            "class V:\n    def __iadd__(self: &mut V, other: i64) -> Result[(), str]:\n        Ok(())",
            "must return ()",
        ),
        (
            "class V:\n    def __neg__(self) -> &V:\n        self",
            "owned value",
        ),
        (
            "class V:\n    def __add__[T](self, other: T) -> i64:\n        1",
            "type parameters",
        ),
        (
            "class V:\n    def __add__(self, other: i64 = 1) -> i64:\n        other",
            "defaults",
        ),
        (
            "class V:\n    def __iadd__(self: &mut V, other: i64) -> ():\n        pass\nv = V()\nv += 1",
            "immutable",
        ),
        (
            "class V:\n    def __add__(self, other: i64) -> i64:\n        other\nmut v = V()\nv += 1",
            "__iadd__",
        ),
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(error.contains(message), "{source}\n{error}");
    }
}

#[test]
fn result_types_and_literal_context_come_from_the_selected_hook() {
    expect(
        r#"
class V:
    x: f64
    def __mul__(self, other: i64) -> f64:
        self.x * f64(other)
    def __radd__(self, other: i32) -> f64:
        f64(other) + self.x
def identity[T](v: T) -> T:
    v
v = V(2.5)
print((v * 2i64) + 0.5, 1 + identity(V(2.5))).unwrap()
"#,
        "5.5 3.5\n",
    );
}

#[test]
fn equality_stays_structural_and_logical_operators_stay_boolean() {
    expect(
        "class V:\n    n: i64\na = V(1)\nb = V(1)\nprint(a == b, [a].unwrap() == [b].unwrap()).unwrap()",
        "True True\n",
    );
    assert!(support::check_source("class V:\n    def __and__(self, other: &V) -> bool:\n        True\na = V()\nb = V()\nprint(a and b).unwrap()").is_err());
}

#[test]
fn visibility_and_loans_are_not_bypassed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("values.plenty"), "pub class V:\n    pub n: i64\n    def __add__(self, other: &V) -> i64:\n        unchecked:\n            self.n + other.n\n").unwrap();
    std::fs::write(dir.path().join("main.plenty"), "from values import V\ndef main() -> Result[(), IoError]:\n    a = V(1)\n    b = V(2)\n    print(a + b)?\n    Ok(())\n").unwrap();
    let error = plenty::check_file(&dir.path().join("main.plenty"), None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("private"), "{error}");
    for source in [
        "class V:\n    n: i64\n    def __add__(self, other: i64) -> i64:\n        unchecked:\n            self.n + other\ndef mutate(v: &mut V) -> i64:\n    v.n = 9\n    1\nmut v = V(2)\nprint(v + mutate(&mut v)).unwrap()",
        "class V:\n    n: i64\n    def __iadd__(self: &mut V, other: &V) -> ():\n        unchecked:\n            self.n += other.n\nmut v = V(2)\nv += v",
        "class V:\n    n: i64\n    def __iadd__(self: &mut V, other: i64) -> ():\n        unchecked:\n            self.n += other\nmut v = V(2)\nborrow = &v\nv += 1\nprint(borrow).unwrap()",
    ] {
        let error = support::check_source(source).unwrap_err().to_string();
        assert!(error.contains("borrow"), "{source}\n{error}");
    }
}

#[test]
fn operator_and_named_calls_emit_identical_code_and_small_hooks_inline() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("p.plenty"),
        r#"
class Scalar:
    x: f64
    def __add__(self, other: &Scalar) -> f64:
        self.x + other.x
def overloaded(a: &Scalar, b: &Scalar) -> f64:
    a + b
def named(a: &Scalar, b: &Scalar) -> f64:
    a.__add__(b)
def fields(a: &Scalar, b: &Scalar) -> f64:
    a.x + b.x
def main() -> Result[(), IoError]:
    a = Scalar(1.25)
    b = Scalar(2.5)
    print(overloaded(a, b), named(a, b), fields(a, b))?
    Ok(())
"#,
    )
    .unwrap();
    for release in [false, true] {
        let mut command = std::process::Command::new(support::plenty_bin());
        command.current_dir(dir.path()).env("PLENTY_CACHE", "off");
        if !release {
            command.arg("--fast-compile");
        }
        let output = command
            .args(["--dump", "asm", "p.plenty", "-o", "out"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = std::fs::read_to_string(dir.path().join("out/asm.txt")).unwrap();
        let section = |name: &str| -> Vec<String> {
            support::asm_body(&text, name)
                .lines()
                .filter(|line| !line.trim().is_empty() && !line.trim().starts_with('#'))
                .map(str::to_string)
                .collect()
        };
        assert_eq!(section("overloaded"), section("named"));
        if release {
            assert_eq!(section("overloaded"), section("fields"));
            assert!(
                !section("overloaded")
                    .iter()
                    .any(|line| line.contains("call") || line.contains("jmp"))
            );
        }
    }
}

#[test]
fn inlined_checked_arithmetic_keeps_trap_location_and_tail_cleanup_order() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.plenty"), "class V:\n    n: i64\n    def __add__(self, other: &V) -> i64:\n        unchecked:\n            self.n + other.n\nclass Guard:\n    def __del__(self: &mut Guard) -> ():\n        print(\"drop\").unwrap()\ndef wrapper(a: &V, b: &V) -> i64:\n    guard = Guard()\n    a + b\ndef main() -> ():\n    a = V(i64.MAX)\n    b = V(1)\n    print(wrapper(a, b)).unwrap()\n").unwrap();
    for mode in [&["--fast-compile"][..], &["--release"][..]] {
        let output = std::process::Command::new(support::plenty_bin())
            .current_dir(dir.path())
            .env("PLENTY_CACHE", "off")
            .args(mode)
            .arg("p.plenty")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "drop\n",
            "{output:?}"
        );
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error == "error: p.plenty:5:13: integer overflow\n",
            "{error}"
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn arithmetic_dispatch_needs_no_heap_allocation() {
    expect(
        r#"
class V:
    n: i64
    def __add__(self, other: &V) -> V:
        unchecked:
            V(self.n + other.n)
    def __iadd__(self: &mut V, other: i64) -> ():
        unchecked:
            self.n += other
mut a = V(1)
b = V(2)
print("__test_begin_no_allocations__").unwrap()
print("__test_fail_allocations_after_0__").unwrap()
a += 3
c = a + b
print("__test_restore_allocations__").unwrap()
print("__test_end_no_allocations__").unwrap()
print(c.n).unwrap()
"#,
        "__test_begin_no_allocations__\n__test_fail_allocations_after_0__\n__test_restore_allocations__\n__test_end_no_allocations__\n6\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocating_hooks_report_failure_without_consuming_the_inputs() {
    expect(
        r#"
class Data:
    values: list[i64]
    def __add__(self, other: &Data) -> Result[Data, AllocError]:
        mut result = copy(&self.values)?
        for value in &other.values:
            result.append(*value)?
        Ok(Data(result))
a = Data([1].unwrap())
b = Data([2].unwrap())
print("__test_fail_allocations_after_0__").unwrap()
result = a + b
print("__test_restore_allocations__").unwrap()
match result:
    case Ok(value):
        print("unexpected").unwrap()
    case Err(error):
        print("allocation refused").unwrap()
print(a.values, b.values).unwrap()
print((a + b).unwrap().values).unwrap()
"#,
        "__test_fail_allocations_after_0__\n__test_restore_allocations__\nallocation refused\n[1] [2]\n[1, 2]\n",
    );
}

// Phase guard (issue #613): equality, ordering and keys never call user code,
// so the Python hooks are rejected rather than ignored. B37 (`__cmp__`) and
// B74 (user-defined keys) replace this rejection for the hooks they admit.
#[test]
fn comparison_and_hashing_hooks_are_rejected() {
    for (hook, rule) in [
        ("__eq__", "`==` and `!=` always compare fields structurally"),
        ("__ne__", "`==` and `!=` always compare fields structurally"),
        ("__lt__", "come only from `@newtype` forwarding"),
        ("__le__", "come only from `@newtype` forwarding"),
        ("__gt__", "come only from `@newtype` forwarding"),
        ("__ge__", "come only from `@newtype` forwarding"),
        ("__cmp__", "come only from `@newtype` forwarding"),
        ("__hash__", "hash structurally"),
        ("__key__", "hash structurally"),
    ] {
        let class = format!(
            "class Money:\n    cents: i64\n    def {hook}(self, other: &Money) -> bool:\n        True\nprint(Money(1) == Money(2)).unwrap()"
        );
        let enumeration = format!(
            "@copy\nenum Coin:\n    Penny\n    def {hook}(self) -> bool:\n        True\nprint(Coin.Penny == Coin.Penny).unwrap()"
        );
        let protocol = format!(
            "protocol Ordered:\n    def {hook}(self) -> bool:\n        pass\nprint(1).unwrap()"
        );
        for source in [class, enumeration, protocol] {
            let error = support::check_source(&source).unwrap_err().to_string();
            assert!(
                error.contains(&format!("`{hook}` is not supported")) && error.contains(rule),
                "{source}\n{error}"
            );
            assert!(error.contains("Equality, ordering and hashing"), "{error}");
        }
    }
    // A generic class's methods follow the same rule.
    let error = support::check_source(
        "class Cell[T]:\n    value: T\n    def __eq__(self, other: &Cell[T]) -> bool:\n        True\nprint(Cell(1) == Cell(2)).unwrap()",
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("`__eq__` is not supported"), "{error}");
}

// Every `__name__` method that is not a hook Plenty calls is rejected, so a
// Python special method cannot compile and then be ignored (issue #645).
#[test]
fn unsupported_special_methods_are_rejected() {
    for (hook, advice) in [
        ("__str__", "`display` and `debug`"),
        ("__repr__", "`display` and `debug`"),
        ("__format__", "`display` and `debug`"),
        ("__pow__", "`base.pow(exponent)`"),
        ("__iter__", "generator method"),
        ("__next__", "generator method"),
        ("__bool__", "predicate method"),
        ("__getitem__", "named methods"),
        ("__setitem__", "named methods"),
        ("__matmul__", "Plenty never calls it"),
        ("__call__", "Plenty never calls it"),
        ("__anything__", "Plenty never calls it"),
    ] {
        assert_special_method_rejected(hook, advice);
    }
}

// Ordinary `len` methods are supported, but Python special-method names remain
// reserved (issue #645).
#[test]
fn length_and_membership_hooks_are_rejected() {
    assert_special_method_rejected("__len__", "define `len` instead of `__len__`");
    assert_special_method_rejected(
        "__contains__",
        "define `contains` instead of `__contains__`",
    );
}

fn assert_special_method_rejected(hook: &str, advice: &str) {
    let class = format!(
        "class Bag:\n    count: i64\n    def {hook}(self) -> bool:\n        True\nprint(Bag(1).count).unwrap()"
    );
    let generic = format!(
        "class Cell[T]:\n    value: T\n    def {hook}(self) -> bool:\n        True\nprint(Cell(1).value).unwrap()"
    );
    let enumeration = format!(
        "@copy\nenum Coin:\n    Penny\n    def {hook}(self) -> bool:\n        True\nprint(Coin.Penny == Coin.Penny).unwrap()"
    );
    let protocol =
        format!("protocol Sized:\n    def {hook}(self) -> bool:\n        pass\nprint(1).unwrap()");
    for source in [class, generic, enumeration, protocol] {
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains(&format!("`{hook}` is not supported"))
                && error.contains(advice)
                && error.contains("Reserved method names"),
            "{source}\n{error}"
        );
    }
}

#[test]
fn names_with_underscores_on_one_side_are_ordinary_methods() {
    expect(
        "class Bag:\n    count: i64\n    def __size(self) -> i64:\n        self.count\n    def size__(self) -> i64:\n        self.count\n    def _len_(self) -> i64:\n        self.count\nbag = Bag(2)\nprint(bag.__size(), bag.size__(), bag._len_()).unwrap()",
        "2 2 2\n",
    );
}

#[test]
fn enums_cannot_declare_context_hooks() {
    for hook in ["__enter__", "__exit__"] {
        let source = format!(
            "@copy\nenum Coin:\n    Penny\n    def {hook}(self) -> ():\n        pass\nprint(1).unwrap()"
        );
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains(&format!("reserved enum method `{hook}`")),
            "{error}"
        );
    }
}

#[test]
fn overloads_select_by_operand_and_preserve_nominal_forwarding() {
    expect(
        r#"
@newtype
@coerce
class Count:
    n: i64
    def __add__(self, x: i64) -> i64:
        x
    def __add__(self, x: bool) -> str:
        return "bool"
    def __radd__(self, x: i64) -> str:
        return "right int"
    def __radd__(self, x: bool) -> str:
        return "right bool"
    def __iadd__(self: &mut Count, x: i64) -> ():
        self.n = x
    def __iadd__(self: &mut Count, x: bool) -> ():
        self.n = 11
def identity[T](x: T) -> T:
    x
def main() -> Result[(), IoError | OverflowError[i64]]:
    mut c = Count(2)
    print(c + 3, c + True, c + Count(3), 3 + c, True + c)?
    print(c.__add__(x=True), c.__add__(identity(12)), (c + True).startswith("b"))?
    c += 4
    c += Count(3)
    print(c)?
    c += identity(True)
    print(c)?
    Ok(())
"#,
        "3 bool Count(n=5) right int right bool\nbool 12 True\nCount(n=7)\nCount(n=11)\n",
    );
}

#[test]
fn matching_left_then_reflected_then_forwarded() {
    expect(
        r#"
@newtype
class Left[T]:
    value: T
    def __add__(self, x: str) -> str:
        return "left text"
    def __add__(self, x: &Left[T]) -> bool:
        True
enum Right:
    Only
    def __radd__(self, x: &Left[i64]) -> str:
        return "right"
    def __radd__(self, x: bool) -> str:
        return "bool"
def main() -> Result[(), IoError]:
    a = Left[i64](2)
    print(a + a, a + Right.Only, a + "x", False + Right.Only)?
    Ok(())
"#,
        "True right left text bool\n",
    );
}

#[test]
fn overloads_keep_literal_context_and_do_not_use_the_return_type() {
    expect(
        r#"
class V:
    def __add__(self, x: i32) -> i32:
        x
    def __add__(self, x: i64) -> bool:
        True
v = V()
print(v + 1, v + 2i32).unwrap()
"#,
        "True 2\n",
    );
    for (source, diagnostic) in [
        (
            "class V:\n    def __add__(self, x: i8) -> bool:\n        True\n    def __add__(self, x: i16) -> str:\n        \"wrong\"\nv = V()\na: bool = v + 3",
            "ambiguous overload",
        ),
        (
            "class V:\n    def __add__(self, x: i64) -> i64:\n        x\n    def __add__(self, y: i64) -> bool:\n        False",
            "duplicate operand type",
        ),
        (
            "class V:\n    def foo(self, x: bool) -> ():\n        pass\n    def foo(self, x: i64) -> ():\n        pass",
            "duplicate class member",
        ),
        (
            "class V:\n    def __neg__(self) -> bool:\n        True\n    def __neg__(self) -> i64:\n        1",
            "duplicate class member",
        ),
        (
            "@newtype\n@coerce\nclass Count:\n    n: i64\nclass Sink:\n    def __add__(self, x: i64) -> i64:\n        x\n    def __add__(self, x: str) -> str:\n        x\na = Sink() + Count(1)",
            "forwards",
        ),
        (
            "@newtype\n@coerce\nclass Count:\n    n: i64\nclass Sink:\n    def __add__(self, x: i64) -> i64:\n        x\n    def __add__(self, x: str) -> str:\n        x\na = Sink().__add__(Count(1))",
            "no matching overload",
        ),
    ] {
        let err = support::check_source(source).unwrap_err().to_string();
        assert!(err.contains(diagnostic), "{err}");
    }
}

#[test]
fn overloaded_protocol_slots_and_generator_hooks_call_the_selected_body() {
    expect(
        r#"
protocol AddFlag:
    def __add__(self, value: bool) -> i64:
        pass
class Accumulator:
    n: i64
    def __add__(self, value: i64) -> i64:
        value
    def __add__(self, value: bool) -> i64:
        self.n
    def __add__(self, value: &Generator[i64]) -> i64:
        42
    def __iadd__(self: &mut Accumulator, value: i64) -> ():
        self.n = value
    def __iadd__(self: &mut Accumulator, value: &Generator[i64]) -> ():
        self.n = 11
def bounded[T: AddFlag](x: &T) -> i64:
    x.__add__(True)
def numbers() -> Generator[i64]:
    yield 7
def main() -> Result[(), IoError | AllocError]:
    mut a = Accumulator(9)
    print(bounded(a), a + numbers())?
    a += numbers()
    boxed = Box[AddFlag](a)?
    print(boxed.__add__(True))?
    Ok(())
"#,
        "9 42\n11\n",
    );
}

#[test]
fn visibility_belongs_to_the_matching_overload() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.plenty");
    std::fs::write(dir.path().join("numbers.plenty"), "pub class Number:\n    def __add__(self, x: bool) -> bool:\n        x\n    pub def __add__(self, x: i64) -> i64:\n        x\n").unwrap();
    for expression in ["n + 4", "n.__add__(4)"] {
        std::fs::write(&main, format!("from numbers import Number\ndef main() -> ():\n    n = Number()\n    print({expression}).unwrap()\n")).unwrap();
        plenty::check_file(&main, None).unwrap();
    }
    for expression in ["n + False", "n.__add__(False)"] {
        std::fs::write(&main, format!("from numbers import Number\ndef main() -> ():\n    n = Number()\n    print({expression}).unwrap()\n")).unwrap();
        let err = plenty::check_file(&main, None).unwrap_err().to_string();
        assert!(err.contains("private"), "{err}");
    }
}

#[test]
fn overload_dispatch_evaluates_operands_once_in_source_order() {
    expect(
        r#"
class V:
    n: i64
    def __radd__(self, x: i64) -> i64:
        x
    def __radd__(self, x: bool) -> bool:
        x
    def __iadd__(self: &mut V, x: i64) -> ():
        self.n = x
    def __iadd__(self: &mut V, x: bool) -> ():
        self.n = 13
def mark[T](x: T, label: str) -> T:
    print(label).unwrap()
    x
def main() -> Result[(), IoError | AllocError]:
    print(mark(True, "left") + mark(V(4), "right"))?
    mut values = [V(1)]?
    values[mark(0, "index")] += mark(True, "rhs")
    print(values)?
    Ok(())
"#,
        "left\nright\nTrue\nindex\nrhs\n[V(n=13)]\n",
    );
}

#[test]
fn identical_specialized_signatures_and_ambiguous_borrows_are_rejected() {
    for (source, diagnostic) in [
        (
            "type Number = i64\nclass V:\n    def __add__(self, n: Number) -> i64:\n        n\n    def __add__(self, n: i64) -> bool:\n        True",
            "duplicate operand type",
        ),
        (
            "class V[T]:\n    def __add__(self, n: &T) -> bool:\n        True\n    def __add__(self, n: &i64) -> i64:\n        1\nv = V[i64]()",
            "duplicate operand type",
        ),
        (
            "class V:\n    def __add__(self, n: &i64) -> bool:\n        True\n    def __add__(self, n: i64) -> i64:\n        1\na: bool = V() + 1",
            "ambiguous overload",
        ),
        (
            "enum E:\n    A\n    def value(self) -> bool:\n        True\n    def value(self) -> i64:\n        1",
            "duplicate enum member",
        ),
        (
            "protocol P:\n    def __add__(self, value: i64) -> i64:\n        pass\nclass C:\n    def __add__(self, value: i64) -> i64:\n        value\n@newtype\n@coerce\nclass Count:\n    n: i64\np = Box[P](C()).unwrap()\nx = p.__add__(Count(1))",
            "expected i64",
        ),
    ] {
        let err = support::check_source(source).unwrap_err().to_string();
        assert!(err.contains(diagnostic), "{err}");
    }
}

#[test]
fn overloaded_hooks_preserve_context_for_conditionals_and_enum_constructors() {
    expect(
        r#"
class V:
    def __add__(self, value: i32) -> i32:
        value
    def __add__(self, value: Option[i64]) -> bool:
        True
    def __sub__(self, value: Option[i64]) -> bool:
        True
    def __sub__(self, value: Option[str]) -> bool:
        False
def main() -> ():
    flag = True
    v = V()
    print(v + (1 if flag else 2), v + Nothing, v.__add__(Nothing)).unwrap()
    print(v - Some(1), v - Some("x")).unwrap()
"#,
        "1 True True\nTrue False\n",
    );
}

#[test]
fn context_dependent_operator_arguments_keep_the_selected_parameter_type() {
    let source = r#"
class V:
    def __add__(self, xs: &list[i64]) -> i64:
        len(xs)
    def __sub__(self, x: Option[i64]) -> bool:
        True
def ident[T](x: T) -> T:
    x
def main() -> Result[(), IoError | AllocError]:
    v = V()
    print(v + []?, v.__add__([]?), ident(V()) + list()?, ident(V()) - Nothing)?
    Ok(())
"#;
    expect(source, "0 0 0 True\n");
    let overloaded = source.replace(
        "    def __sub__",
        "    def __add__(self, x: bool) -> i64:\n        42\n    def __sub__",
    );
    expect(&overloaded, "0 0 0 True\n");
    let ambiguous = overloaded.replace("x: bool", "x: &list[str]");
    for expr in ["v + []?", "v.__add__([]?)"] {
        let case = ambiguous.replace(
            "v + []?, v.__add__([]?), ident(V()) + list()?, ident(V()) - Nothing",
            expr,
        );
        let err = support::check_source(&case).unwrap_err().to_string();
        assert!(err.contains("ambiguous overload"), "{err}");
    }
}

#[test]
fn associated_operand_overloads_use_constraints_and_sibling_evidence() {
    let source = r#"
protocol P:
    type Item
    def __add__(self, value: Item) -> bool:
        pass
class V:
    def __add__(self, value: bool) -> bool:
        False
    def __add__(self, value: i64) -> bool:
        True
def probe[T: P[Item = i64]](x: &T) -> bool:
    x.__add__(1)
def main() -> ():
    print(probe(&V())).unwrap()
"#;
    expect(source, "True\n");
    let ambiguous = source.replace("P[Item = i64]", "P");
    let err = support::check_source(&ambiguous).unwrap_err().to_string();
    assert!(err.contains("ambiguous overload"), "{err}");
    let from_sibling = ambiguous
        .replace("class V:", "    def sample(self) -> Item:\n        pass\nclass V:\n    def sample(self) -> i64:\n        1");
    expect(&from_sibling, "True\n");
    let inferred_return = from_sibling
        .replace("protocol P:", "protocol P[Output]:")
        .replace("value: Item) -> bool", "value: Item) -> Output")
        .replace(
            "probe[T: P](x: &T) -> bool",
            "probe[R, T: P[R]](x: &T) -> R",
        );
    expect(&inferred_return, "True\n");
    let from_projection = source
        .replace("def probe[T: P[Item = i64]](x: &T)", "protocol Source:\n    type Number\n    def get(self) -> Number:\n        pass\nclass I:\n    def get(self) -> i64:\n        0\ndef probe[T: P[Item = S.Number], S: Source](x: &T, s: &S)")
        .replace("probe(&V())", "probe(&V(), &I())");
    expect(&from_projection, "True\n");
}

#[test]
fn operator_syntax_and_named_calls_share_constructor_context() {
    for (ty, operand) in [
        ("array[i64, 2]", "[1, 2]"),
        ("list[i64]", "[].unwrap()"),
        ("(Option[i64], bool)", "(Nothing, True)"),
        ("(list[i64] | bool)", "[]?"),
    ] {
        let source = format!(
            r#"
class V:
    def __add__(self, value: &{ty}) -> bool:
        True
    def __radd__(self, value: &{ty}) -> bool:
        True
    def __iadd__(self: &mut V, value: &{ty}) -> ():
        pass
def main() -> Result[(), IoError | AllocError]:
    mut v = V()
    v += {operand}
    print(v + {operand}, v.__add__({operand}), {operand} + v)?
    Ok(())
"#
        );
        expect(&source, "True True True\n");
        let overloaded = source.replace(
            "def main()",
            r#"    def __add__(self, n: str) -> bool:
        False
    def __radd__(self, n: str) -> bool:
        False
    def __iadd__(self: &mut V, n: str) -> ():
        pass
def main()"#,
        );
        expect(&overloaded, "True True True\n");
    }
}

#[test]
fn collection_overloads_rank_the_complete_result_type() {
    let exact = "    def __add__(self, x: &Result[list[i64], AllocError]) -> bool:\n        True";
    let wider = "    def __add__(self, x: &Result[list[i64], AllocError | IoError]) -> bool:\n        False";
    for hooks in [format!("{exact}\n{wider}"), format!("{wider}\n{exact}")] {
        expect(
            &format!(
                r#"
class V:
{hooks}
def main() -> ():
    v = V()
    xs = [1]
    print(v + xs, v + [1], v.__add__([1]), v + []).unwrap()
"#
            ),
            "True True True True\n",
        );
    }
}

#[test]
fn arithmetic_and_generic_results_receive_the_hook_parameter_context() {
    for (ty, expr) in [("i32", "(1 + 2)"), ("Option[i64]", "empty()")] {
        let source = format!(
            r#"
def empty[T]() -> Option[T]:
    Nothing
class V:
    def __add__(self, value: {ty}) -> bool:
        True
    def __radd__(self, value: {ty}) -> bool:
        True
    def __iadd__(self: &mut V, value: {ty}) -> ():
        pass
def main() -> ():
    mut v = V()
    v += {expr}
    print(v + {expr}, v.__add__({expr}), {expr} + v).unwrap()
"#
        );
        expect(&source, "True True True\n");
        let overloaded = source.replace(
            "def main()",
            r#"    def __add__(self, value: str) -> bool:
        False
    def __radd__(self, value: str) -> bool:
        False
    def __iadd__(self: &mut V, value: str) -> ():
        pass
def main()"#,
        );
        expect(&overloaded, "True True True\n");
    }
}

#[test]
fn hook_context_preserves_natural_types_and_rejects_contextual_ties() {
    let source = r#"
def empty[T]() -> Option[T]:
    Nothing
def from_label[T: IntType, U](label: U) -> Option[T]:
    Nothing
def ident[T](value: T) -> T:
    value
class Left:
    def __add__(self, x: i32) -> bool:
        False
    def __add__(self, x: i64) -> bool:
        True
class Right:
    def __radd__(self, x: &Left) -> bool:
        True
class Ambiguous:
    def __add__(self, x: Option[i64]) -> bool:
        False
    def __add__(self, x: Option[bool]) -> bool:
        True
def main() -> ():
    left = Left()
    print(left + (1 + 2), left + ident(Right()), left + ident(1)).unwrap()
    print(Ambiguous() + from_label("x")).unwrap()
"#;
    expect(source, "True True True\nFalse\n");
    for expr in ["Ambiguous() + empty()", "Ambiguous().__add__(empty())"] {
        let err = support::check_source(&source.replace("left + (1 + 2)", expr))
            .unwrap_err()
            .to_string();
        assert!(err.contains("ambiguous overload"), "{err}");
    }
}

#[test]
fn contextual_generic_operands_bind_named_arguments_and_defaults() {
    expect(
        r#"
def empty[T](flag: bool = True, scale: i64 = 1) -> Option[T]:
    Nothing
class V:
    def __add__(self, value: Option[i64]) -> bool:
        True
    def __add__(self, value: str) -> bool:
        False
def main() -> ():
    v = V()
    print(v + empty(), v + empty(False), v + empty(scale=2)).unwrap()
    print(v.__add__(empty(scale=2, flag=False)), v + empty(False, scale=2)).unwrap()
"#,
        "True True True\nTrue True\n",
    );
}

#[test]
fn arithmetic_overload_selection_respects_the_numeric_operator() {
    let float = "    def __add__(self, value: f64) -> bool:\n        True";
    let int = "    def __add__(self, value: i64) -> bool:\n        False";
    for hooks in [format!("{float}\n{int}"), format!("{int}\n{float}")] {
        expect(
            &format!(
                r#"
class V:
{hooks}
def main() -> ():
    v = V()
    print(v + (1 / 2), v.__add__(1 / 2), v + (1 // 2), v + (1 % 2)).unwrap()
"#
            ),
            "True True False False\n",
        );
    }
}

#[test]
fn integer_only_operators_select_a_contextual_integer_overload() {
    expect(
        r#"
class V:
    def __add__(self, value: f64) -> bool:
        False
    def __add__(self, value: i32) -> bool:
        True
def main() -> ():
    v = V()
    print(v + (7 // 2), v + (7 % 2)).unwrap()
"#,
        "True True\n",
    );
}

#[test]
fn bitwise_operands_retain_the_width_supplied_by_either_side() {
    expect(
        r#"
class V:
    def __add__(self, value: i8) -> bool:
        True
    def __add__(self, value: i64) -> bool:
        False
def masked_shift(n: i8) -> i8:
    n >> (n & 7)
def main() -> ():
    v = V()
    n = 5i8
    print(v + (n & 7), v + (7 & n), v + (5 & 7), v + masked_shift(n)).unwrap()
"#,
        "True True False True\n",
    );
}

#[test]
fn operator_candidates_preserve_ordinary_argument_context() {
    for (ty, expr) in [
        ("NonZero[i64]", "3"),
        ("Bounded[i64, 0, 9]", "3"),
        ("&range[i32]", "range(3)"),
        ("&Result[list[i32], AllocError]", "[1 for x in range(1)]"),
        ("&Result[list[i32], AllocError]", "[x for x in range(1)]"),
        ("Option[i64]", "make(W(1))"),
        ("Callable[[i64], i64]", "identity"),
        ("Option[i64]", "empty()?"),
    ] {
        for overloaded in [false, true] {
            let mut source = String::from(
                "@newtype\n@coerce\nclass W:\n    n: i64\ndef make[T](v: i64) -> Option[T]:\n    Nothing\ndef empty[T]() -> Result[Option[T], IoError]:\n    Ok(Nothing)\ndef identity[T](x: T) -> T:\n    x\nclass V:\n",
            );
            for (name, receiver, output, body) in [
                ("__add__", "self", "bool", "True"),
                ("__radd__", "self", "bool", "True"),
                ("__iadd__", "self: &mut V", "()", "pass"),
            ] {
                source +=
                    &format!("    def {name}({receiver}, x: {ty}) -> {output}:\n        {body}\n");
                if overloaded {
                    source += &format!(
                        "    def {name}({receiver}, x: str) -> {output}:\n        {body}\n"
                    );
                }
            }
            source += &format!(
                "def main() -> Result[(), IoError | AllocError]:\n    mut v = V()\n    v += {expr}\n    print(v + {expr}, v.__add__({expr}), {expr} + v)?\n    Ok(())\n"
            );
            expect(&source, "True True True\n");
        }
    }
}

#[test]
fn inline_float_arithmetic_has_the_same_rank_as_a_local() {
    expect(
        r#"
class V:
    def __add__(self, x: f32) -> bool:
        False
    def __add__(self, x: f64) -> bool:
        True
v = V()
n = 1.5 + 1
print(v + n, v + (1.5 + 1), v + (1.5 / 2)).unwrap()
"#,
        "True True True\n",
    );
}

#[test]
fn fixed_width_hint_scales_to_a_chain_of_unsuffixed_operands() {
    let mask = " & 7".repeat(32);
    expect(
        &format!("def mask(x: i8) -> i8:\n    x{mask}\nprint(mask(3)).unwrap()\n"),
        "3\n",
    );
}

#[test]
fn candidate_context_checks_constraints_and_the_entire_comprehension() {
    expect(
        r#"
class Domain:
    def __add__(self, x: NonZero[i64]) -> bool:
        False
    def __add__(self, x: Bounded[i64, 0, 0]) -> bool:
        True
class Ranges:
    def __add__(self, value: &range[i32]) -> bool:
        True
    def __add__(self, value: &range[i64]) -> bool:
        False
class Width:
    def __add__(self, xs: &Result[list[i8], AllocError]) -> bool:
        False
    def __add__(self, xs: &Result[list[i16], AllocError]) -> bool:
        True
def main() -> ():
    x = "outside"
    print(Ranges() + range(3i32), Ranges() + range(3)).unwrap()
    unchecked:
        print(Domain() + 0, Domain() + 1, Width() + [x + 300 for x in range(2)]).unwrap()
"#,
        "True False\nTrue False True\n",
    );
}

#[test]
fn contextual_hook_candidates_pass_ordinary_argument_checking() {
    for (setup, operand, accepted, competing) in [
        (
            "class Factory:\n    def empty[T](self) -> Option[T]:\n        Nothing\n",
            "Factory().empty()",
            "Option[i32]",
            "str",
        ),
        (
            "def ident[T](x: T) -> T:\n    x\ndef empty[A, B](x: A) -> Option[B]:\n    Nothing\n",
            "empty(ident(2))",
            "Option[i32]",
            "str",
        ),
        (
            "def yes(x: i32) -> bool:\n    True\n",
            "[x for x in range(2) if yes(x)]",
            "&Result[list[i32], AllocError]",
            "&Result[list[i16], AllocError]",
        ),
        (
            "class Filter:\n    def __add__(self, x: i32) -> bool:\n        True\n    def __add__(self, x: i16) -> str:\n        return \"no\"\n",
            "[x for x in range(2) if Filter() + x]",
            "&Result[list[i32], AllocError]",
            "&Result[list[i16], AllocError]",
        ),
    ] {
        expect_hook_forms(setup, "", operand, accepted, competing);
    }
}

fn expect_hook_forms(setup: &str, bindings: &str, operand: &str, accepted: &str, competing: &str) {
    for reverse in [false, true] {
        let mut source = format!(
            "{setup}def ordinary(x: {accepted}) -> bool:\n    True\nclass W:\n    count: i64\n"
        );
        let mut types = [(accepted, "True", 1), (competing, "False", 2)];
        if reverse {
            types.reverse();
        }
        for (ty, answer, count) in types {
            for hook in ["__add__", "__radd__"] {
                source += &format!("    def {hook}(self, x: {ty}) -> bool:\n        {answer}\n");
            }
            source += &format!(
                "    def __iadd__(self: &mut W, x: {ty}) -> ():\n        self.count = {count}\n"
            );
        }
        source += &format!(
            "def main() -> ():\n    mut w = W(0)\n    {bindings}w += {operand}\n    print(ordinary({operand}), w + {operand}, {operand} + w, w.__add__(x={operand}), w.count).unwrap()\n"
        );
        expect(&source, "True True True True 1\n");
    }
}

#[test]
fn nested_generic_hook_operands_reuse_inner_selections() {
    for form in [
        "ident({e})",
        "first(({e}, True))",
        "ident(({e}) if True else 0)",
    ] {
        let mut operand = "1".to_owned();
        for _ in 0..14 {
            operand = format!("w + {}", form.replace("{e}", &operand));
        }
        expect(
            &format!(
                r#"
def ident[T](x: T) -> T:
    x
def first[T](pair: (T, bool)) -> T:
    a, b = pair
    a
class W:
    def __add__(self, x: i64) -> i64:
        x
    def __add__(self, x: bool) -> i64:
        0
def main() -> ():
    w = W()
    print({operand}).unwrap()
"#
            ),
            "1\n",
        );
    }
}

#[test]
fn fallible_class_constructors_rank_their_result_type() {
    let setup = "class C:\n    value: i64\n    def __init__(self: &mut C, value: i64) -> Result[(), IoError]:\n        self.value = value\n        Ok(())\n";
    for (bindings, operand) in [("", "C(1)"), ("v = C(1)\n    ", "v")] {
        expect_hook_forms(
            setup,
            bindings,
            operand,
            "&Result[C, IoError]",
            "&Result[C, IoError | AllocError]",
        );
    }
}

#[test]
fn inferred_receivers_supply_context_without_reordering_the_operands() {
    expect(
        r#"
def ident[T](x: T) -> T:
    x
def empty[T]() -> Option[T]:
    print("left").unwrap()
    Nothing
@copy
class R[T]:
    value: T
    def __radd__(self, value: Option[i16]) -> bool:
        True
    def __radd__(self, value: i16) -> bool:
        False
def right[T](x: T) -> R[T]:
    print("right").unwrap()
    R[T](x)
def main() -> ():
    print(empty() + right(0)).unwrap()
    print((2 + 3) + right(True)).unwrap()
    r = R(1)
    print(empty() + ident(r), ident(r).__radd__(empty())).unwrap()
"#,
        "left\nright\nTrue\nright\nFalse\nleft\nleft\nTrue True\n",
    );
}

#[test]
fn inferred_receivers_keep_normal_precedence_and_report_reflected_ties() {
    let source = r#"
@copy
class L:
    def __add__(self, value: &R) -> str:
        return "normal"
class R:
    def __radd__(self, value: &L) -> str:
        return "reflected"
    def __radd__(self, value: Option[i16]) -> bool:
        True
    def __radd__(self, value: Option[i32]) -> bool:
        False
def ident[T](x: T) -> T:
    x
def empty[T]() -> Option[T]:
    Nothing
def main() -> ():
    print(ident(L()) + ident(R())).unwrap()
"#;
    expect(source, "normal\n");
    let err = support::check_source(&source.replace("ident(L()) +", "empty() +"))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("ambiguous overload") && err.contains("__radd__"),
        "{err}"
    );
}

#[test]
fn first_generic_receiver_use_emits_the_hook_and_preserves_early_return() {
    expect(
        r#"
def left[T](fail: bool) -> Result[Option[T], IoError]:
    print("left")?
    if fail:
        return Err(IoError.Other)
    Ok(Nothing)
class R[T]:
    value: T
    def __radd__(self, value: str) -> bool:
        False
    def __radd__(self, value: Option[i16]) -> bool:
        True
def right[T](v: T) -> R[T]:
    print("right").unwrap()
    R[T](v)
def test(fail: bool) -> Result[bool, IoError]:
    Ok(left(fail)? + right(0))
def main() -> ():
    print(test(True).is_err(), test(False).unwrap()).unwrap()
"#,
        "left\nleft\nright\nTrue True\n",
    );
}

#[test]
fn operator_syntax_and_named_calls_return_the_same_concrete_generator() {
    expect(
        r#"
def items(n: i64) -> Generator[i64]:
    yield n
class W[T]:
    value: T
    def __add__(self, value: bool) -> bool:
        value
    def __add__(self, value: i64) -> Generator[i64]:
        items(value)
    def __radd__(self, value: i64) -> Generator[i64]:
        items(value)
def main() -> ():
    w = W(True)
    for x in w + 1:
        print(x).unwrap()
    for x in 2 + w:
        print(x).unwrap()
    for x in w.__add__(3):
        print(x).unwrap()
"#,
        "1\n2\n3\n",
    );
}

#[test]
fn first_nested_use_of_a_generic_hook_sees_its_registered_overloads() {
    let source = r#"
def items(n: i64) -> Generator[i64]:
    yield n
class W[T]:
    value: T
    def __add__(self, value: i64) -> Generator[i64]:
        items(value)
    def __add__(self, value: bool) -> bool:
        value
class Read:
    def __add__(self, value: &Generator[i64]) -> i64:
        5
    def __add__(self, value: bool) -> i64:
        6
def main() -> ():
    w = W(True)
    print(Read() + (w + 1), Read() + (w + True)).unwrap()
"#;
    expect(source, "5 6\n");
    expect(
        &source.replace(
            "(w + 1), Read() + (w + True)",
            "w.__add__(True), Read() + w.__add__(1)",
        ),
        "6 5\n",
    );
}

#[test]
fn nested_hook_selection_respects_short_circuit_range_proofs() {
    let source = r#"
class W:
    def __add__(self, value: i8) -> bool:
        True
    def __add__(self, value: str) -> bool:
        False
class B:
    def __add__(self, value: bool) -> bool:
        value
    def __add__(self, value: i64) -> bool:
        False
def check(n: i8) -> bool:
    B() + (n < 127 and (W() + (n + 1)))
def main() -> ():
    print(check(126), check(127)).unwrap()
"#;
    expect(source, "True False\n");
    expect(&source.replace("n < 127 and", "n >= 127 or"), "True True\n");
    assert!(support::check_source(&source.replace("n < 127 and", "True and")).is_err());
}

#[test]
fn inferred_same_newtype_operands_still_forward_before_reflected_hooks() {
    expect(
        r#"
def ident[T](x: T) -> T:
    x
@copy
@newtype
class W:
    value: i64
    def __radd__(self, x: &W) -> bool:
        True
def main() -> ():
    w = W(2)
    unchecked:
        print(w + w, ident(w) + w, w + ident(w), ident(w) + ident(w)).unwrap()
"#,
        "W(value=4) W(value=4) W(value=4) W(value=4)\n",
    );
}

#[test]
fn fallible_collection_constructors_select_the_same_hook_as_their_results() {
    for ty in ["list[i64]", "dict[i64, str]", "set[i64]"] {
        let constructor = format!("{ty}()");
        let expected = format!("&Result[{ty}, AllocError]");
        let competing = format!("&{ty}");
        expect_hook_forms("", "", &constructor, &expected, &competing);
        expect_hook_forms(
            "",
            &format!("v = {constructor}\n    "),
            "v",
            &expected,
            &competing,
        );
    }
}

#[test]
fn boxed_hook_arguments_lend_their_content_inline_and_from_a_binding() {
    for constructor in ["Box(1).unwrap()", "Shared(1).unwrap()"] {
        expect_hook_forms("", "", constructor, "&i64", "str");
        expect_hook_forms("", &format!("v = {constructor}\n    "), "v", "&i64", "str");
    }
}

#[test]
fn contextual_arithmetic_must_type_check_at_the_selected_width() {
    expect_hook_forms("", "", "(100 + 100)", "i16", "i8");
    expect_hook_forms("", "v: i16 = 100 + 100\n    ", "v", "i16", "i8");
    let err = support::check_source(
        "def narrow(x: i8) -> i8:\n    x\ndef main() -> ():\n    print(narrow(100 + 100)).unwrap()",
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("OverflowError[i8]"), "{err}");
}
