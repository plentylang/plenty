//! Value parameters specialize functions and nominal data without runtime fields.
mod support;
use support::assert_stdout as runs;
fn check_error(source: &str, message: &str) {
    let error = support::check_error(source);
    assert!(error.contains(message), "{source}\n{error}");
}

#[test]
fn values_in_bodies_forwarding_and_identity() {
    runs(
        r#"
const width: i64 = 7
class Tag[const N: i64]:
    def get(self) -> i64:
        N

def read[const N: i64](tag: &Tag[N]) -> i64:
    N

def outer[const N: i64]() -> i64:
    read(&Tag[N]())

def flag[const B: bool]() -> bool:
    B

def main() -> Result[(), IoError]:
    a: Tag[7] = Tag[width]()
    print(a.get(), read(&a), outer[7](), flag[True]())?
    Ok(())
"#,
        "7 7 7 True\n",
    );
}

#[test]
fn bounded_literals_and_runtime_checks() {
    runs(
        r#"
type Percent = Bounded[u8, 0, 100]
def take(n: Percent = 50) -> Percent:
    n
def bounds[T: IntType, const lo: T, const hi: T](n: &Bounded[T, lo, hi]) -> (T, T):
    (lo, hi)
def main() -> Result[(), IoError]:
    a: Percent = 42
    low: Bounded[i8, -128, 127] = -128
    high: Bounded[u64, 0, 18446744073709551615] = 18446744073709551615
    print(a.get(), take().get(), take(100).get(), low.get(), high.get())?
    print(Percent.try_from(0).unwrap().get(), Percent.try_from(100).unwrap().get())?
    print(Percent.try_from(101).is_err(), Bounded[i8, -4, 4].try_from(-5).is_err())?
    print(bounds(&a), bounds(&low))?
    Ok(())
"#,
        "42 50 100 -128 18446744073709551615\n0 100\nTrue True\n(0, 100) (-128, 127)\n",
    );
}

#[test]
fn rejected_bounds_and_literals() {
    check_error("x: Bounded[i64, 2, 8] = 1", "outside");
    check_error("x: Bounded[i64, 2, 8] = 9", "outside");
    check_error("x: Bounded[i64, 8, 2] = 5", "lower bound");
    check_error("x: Bounded[u8, -1, 100] = 5", "u8");
    check_error("x: Bounded[u8, 0, 256] = 5", "u8");
    check_error("x: Bounded[f64, 0, 1] = 0", "integer");
    check_error(
        "x: Bounded[i64, 0, 8] = 1\ny: Bounded[i64, 0, 9] = x",
        "expected",
    );
    check_error("x: Bounded[i64, 0, 8] = 1\nx.value", "private");
    check_error("x = Bounded[i64, 0, 8](1)", "literal");
}

#[test]
fn enum_and_method_value_parameters() {
    runs(
        r#"
@copy
enum Flag[const On: bool]:
    Value(i64)
    def enabled(self) -> bool:
        On
class Owner[const Base: i64]:
    def choose[const Other: i64](self) -> (i64, i64):
        (Base, Other)
def main() -> Result[(), IoError | AllocError]:
    a = Flag[True].Value(1)
    b = Flag[False].Value(1)
    print(a.enabled(), b.enabled(), Owner[7]().choose[9]())?
    f = Owner[5]()
    print(f.choose[-2]())?
    values = [8, 9]?
    print(values[0])?
    Ok(())
"#,
        "True False (7, 9)\n(5, -2)\n8\n",
    );
}

#[test]
fn widths_constants_aliases_and_function_values() {
    runs(
        r#"
const upper: u64 = u64.MAX
const enabled: bool = True
const one: i8 = -128
class Tag[const N: u64]:
    def get(self) -> u64:
        N
type Last = Bounded[u64, upper, upper]
def narrow[const N: i8]() -> i8:
    N
def choose[const B: bool](a: i64) -> i64:
    if B:
        return a
    0
def main() -> Result[(), IoError]:
    f = choose[enabled]
    print(f(3), narrow[one](), Tag[0xff]().get())?
    x: Last = 18446744073709551615
    print(x.get(), Last.try_from(upper).unwrap().get())?
    Ok(())
"#,
        "3 -128 255\n18446744073709551615 18446744073709551615\n",
    );
}

#[test]
fn argument_kinds_and_conflicting_inference() {
    check_error("def f[T]() -> ():\n    pass\nf[4]()", "type argument");
    check_error(
        "def f[const N: i64]() -> ():\n    pass\nf[i64]()",
        "constant",
    );
    check_error("def f[const N: i64]() -> ():\n    pass\nf[True]()", "i64");
    check_error("def f[const N: bool]() -> ():\n    pass\nf[1]()", "bool");
    check_error(
        "const n: u8 = 2\ndef f[const N: i64]() -> ():\n    pass\ndef main() -> ():\n    f[n]()",
        "got u8",
    );
    check_error("def f[const N: f64]() -> ():\n    pass", "const parameter");
    check_error(
        "def f[const N: T, T: IntType]() -> ():\n    pass",
        "preceding",
    );
    check_error("def f[const N: i64]() -> i64:\n    N\nf()", "cannot infer");
    check_error(
        "class Tag[const N: i64]:\n    pass\ndef pair[const N: i64](a: Tag[N], b: Tag[N]) -> ():\n    pass\npair(Tag[1](), Tag[2]())",
        "conflicting values",
    );
    check_error(
        "def f[const N: i64]() -> ():\n    pass\nf[1 + 1]()",
        "expressions in brackets",
    );
}

#[test]
fn bounded_expected_contexts_copy_and_failure() {
    runs(
        r#"
type Small = Bounded[i64, -2, 2]
class Config:
    count: Small
def result() -> Small:
    2
def main() -> Result[(), AllocError | IoError]:
    mut a: Small = -2
    b = a
    a = 1
    mut config = Config(0)
    config.count = 2
    xs: list[Small] = [-2, 0, 2]?
    print(a.get(), b.get(), result().get(), config.count.get(), xs[1].get(), a == b)?
    print(Small.try_from(-3).is_err(), Small.try_from(3).is_err())?
    Ok(())
"#,
        "1 -2 2 2 0 False\nTrue True\n",
    );
    check_error("def f() -> Bounded[i64, 0, 2]:\n    3", "outside");
    check_error("class C:\n    n: Bounded[i64, 0, 2]\nx = C(3)", "outside");
    check_error("mut x: Bounded[i64, 0, 2] = 1\nx = 3", "outside");
    check_error("n = 1\nx: Bounded[i64, 0, 2] = n", "expected");
    check_error("x: Bounded[i64, 0, 2] = 1\nx + x", "operator");
}

#[test]
fn imported_constants_and_public_generic_signatures() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("limits.plenty"),
        r#"
pub const lower: i64 = 2
pub const upper: i64 = 4 * 4
const hidden: i64 = 8
pub type Count = Bounded[i64, lower, upper]
pub def read[const lo: i64, const hi: i64](x: Bounded[i64, lo, hi]) -> i64:
    x.get()
"#,
    )
    .unwrap();
    let main = dir.path().join("main.plenty");
    std::fs::write(
        &main,
        r#"
import limits as l
from limits import upper as max_count
from limits import Count

def main() -> Result[(), IoError]:
    x: Bounded[i64, l.lower, max_count] = 3
    y: Count = x
    print(l.read(y))?
    Ok(())
"#,
    )
    .unwrap();
    let out = dir.path().join("program");
    plenty::compile_file_to_executable(&main, &out, None).unwrap();
    let result = std::process::Command::new(&out).output().unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, b"3\n");
    std::fs::write(
        &main,
        "import limits as l\ntype Bad = Bounded[i64, 0, l.hidden]\ndef main() -> ():\n    pass\n",
    )
    .unwrap();
    let error = plenty::compile_file_to_executable(&main, &out, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("private"), "{error}");
}

#[test]
fn value_arguments_do_not_change_copy_or_cleanup() {
    runs(
        r#"
class Owner[const N: i64]:
    item: list[i64]
@copy
class Copy[const N: i64]:
    value: i64

def main() -> Result[(), AllocError | IoError]:
    a = Owner[3]([1, 2]?)
    moved = a
    b = Copy[3](7)
    copied = b
    print(len(moved.item), copied.value, b.value)?
    Ok(())
"#,
        "2 7 7\n",
    );
    check_error(
        "class Owner[const N: i64]:\n    item: list[i64]\na = Owner[3]([1].unwrap())\nb = a\na.item",
        "moved",
    );
    check_error(
        "def f[const N: i64]() -> i64:\n    N = 1\n    N\nf[2]()",
        "binding",
    );
    check_error(
        "def f[const N: i64](x: N) -> ():\n    pass\nf[2](1)",
        "type argument",
    );
}

#[test]
fn dependent_method_parameters_and_borrowed_construction() {
    runs(
        r#"
class Choice[T: IntType]:
    def value[const N: T](self) -> T:
        N

def main() -> Result[(), IoError]:
    c = Choice[u8]()
    n = 3u8
    print(c.value[255](), Bounded[u8, 1, 4].try_from(&n).unwrap().get())?
    Ok(())
"#,
        "255 3\n",
    );
}

#[test]
fn copy_template_checks_types_nested_under_value_arguments() {
    check_error(
        "@copy\nclass Bad[const N: i64]:\n    values: list[Bounded[i64, 0, N]]",
        "cannot have field",
    );
}

#[test]
fn constant_bounds_can_read_quantities_and_radix_literals() {
    runs(
        r#"
dimension Length("m")
const q: Quantity[i64, Length] = Quantity[i64, Length](10)
const upper: i64 = q.get()
type Small = Bounded[i64, 0, upper]
def main() -> Result[(), IoError]:
    a: Small = 0xA
    b: Bounded[u8, 0xFE, 0xFF] = 0xFE
    print(a.get(), b.get())?
    Ok(())
"#,
        "10 254\n",
    );
}

#[test]
fn constant_bounds_read_integer_domain_quantity_storage() {
    for (domain, valid, invalid) in [
        ("Positive", 10, 0),
        ("NonNegative", 0, -1),
        ("NonZero", -3, 0),
    ] {
        let program = |value| {
            format!(
                r#"
dimension Length("m")
const q: Quantity[{domain}[i8], Length] = Quantity[{domain}[i8], Length]({value})
const bound: i8 = q.get().get()
type Exact = Bounded[i8, bound, bound]
def main() -> Result[(), IoError]:
    item: Exact = {valid}
    print(item.get())?
    Ok(())
"#
            )
        };
        runs(&program(valid), &format!("{valid}\n"));
        check_error(
            &program(invalid),
            &format!("literal {invalid} is not a `{domain}[i8]`"),
        );
    }
}

#[test]
fn every_integer_width_has_inclusive_runtime_bounds() {
    for (ty, low, high) in [
        ("i8", "-128", "127"),
        ("i16", "-32768", "32767"),
        ("i32", "-2147483648", "2147483647"),
        ("i64", "-9223372036854775808", "9223372036854775807"),
        ("u8", "0", "255"),
        ("u16", "0", "65535"),
        ("u32", "0", "4294967295"),
        ("u64", "0", "18446744073709551615"),
    ] {
        runs(
            &format!(
                r#"
type Full = Bounded[{ty}, {low}, {high}]
def sample() -> {ty}:
    print("once").unwrap()
    {high}
def main() -> Result[(), IoError]:
    low: Full = {low}
    high: Full = {high}
    print(low.get(), high.get())?
    print(Full.try_from(sample()).unwrap().get())?
    print(Bounded[{ty}, 1, 1].try_from(0).is_err(), Bounded[{ty}, 1, 1].try_from(2).is_err())?
    Ok(())
"#
            ),
            &format!("{low} {high}\nonce\n{high}\nTrue True\n"),
        );
    }
}

#[test]
fn constant_type_dependencies_are_bounded_and_invalid_storage_is_rejected() {
    check_error(
        "dimension L(\"l\")\nconst q: Quantity[Bounded[i64, 0, 1], L] = 0\ndef main() -> ():\n    n: Bounded[i64, 0, 1] = 0\n",
        "Quantity storage",
    );
    check_error(
        "dimension L(\"l\")\nconst q: Quantity[Bounded[i64, 0, upper], L] = 0\nconst upper: i64 = q.get()\ndef main() -> ():\n    pass\n",
        "constant expression",
    );
}

#[test]
fn module_constants_cannot_take_arguments_in_generic_positions() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("limits.plenty"),
        "pub const limit: i64 = 10\n",
    )
    .unwrap();
    let main = dir.path().join("main.plenty");
    for constant in ["limit", "cap", "l.limit"] {
        for argument in ["1", "i64", "limit[1]"] {
            for usage in [
                format!("x: Bounded[i64, 0, {constant}[{argument}]] = 9"),
                format!("drop(value[{constant}[{argument}]]())"),
                format!("f = value[{constant}[{argument}]]"),
            ] {
                let source = format!(
                    "import limits as l\nfrom limits import limit as cap\nconst limit: i64 = 10\ndef value[const N: i64]() -> i64:\n    N\ndef main() -> ():\n    {usage}\n"
                );
                std::fs::write(&main, &source).unwrap();
                let error = plenty::check_file(&main, None).unwrap_err().to_string();
                assert!(error.contains("cannot take arguments"), "{source}\n{error}");
            }
        }
    }
}

/// Run with `cargo test --test integration value_generic_checking_scale -- --ignored --nocapture`.
/// Report compiler checking cost without turning shared-machine timing into a
/// pass/fail contract. Literal bounds must not traverse unrelated constants.
#[test]
#[ignore = "compiler scaling probe; reports timings for 250 through 4000 constants and bounded functions"]
fn value_generic_checking_scale() {
    use std::fmt::Write;
    for count in [250, 500, 1000, 2000, 4000] {
        let mut source = String::new();
        for i in 0..count {
            writeln!(source, "const c{i}: i64 = {i}").unwrap();
        }
        for i in 0..count {
            writeln!(source, "def sample{i}() -> Bounded[i64, 1, 2]:\n    1").unwrap();
        }
        source.push_str("def main() -> ():\n    pass\n");
        let start = std::time::Instant::now();
        plenty::check_source(&source).unwrap();
        eprintln!(
            "{count} constants and bounded functions: {:?}",
            start.elapsed()
        );
    }
}

#[test]
fn per_instance_assertions_on_classes_enums_functions_and_methods() {
    runs(
        r#"
const MIN_CAP: i64 = 1

class Ring[T, const N: i64]:
    assert N >= MIN_CAP, "Ring needs a positive capacity"
    assert (N & (N - 1)) == 0, "Ring capacity must be a power of two"
    items: array[Option[T], N]
    count: i64

    pub def take[const K: i64](self) -> i64:
        assert K > 0 and K <= N, "take count must fit"
        K

    pub def non_empty(self) -> i64:
        assert N > 0
        N

enum Mode[const N: i64]:
    assert N >= 0, "Mode needs nonnegative N"
    Zero
    Count(i64)

def best_window[const N: i64, const W: i64](xs: &array[i64, N]) -> i64:
    "Return the window size when it fits."
    assert 0 < W and W <= N, "window must fit the array"
    W

def dependent_span[T: IntType, const lo: T, const hi: T](value: &Bounded[T, lo, hi]) -> (T, T):
    assert lo <= hi, "lo must not exceed hi"
    (lo, hi)

def only_assert[const N: i64]() -> ():
    assert N > 0

def main() -> Result[(), IoError]:
    ring = Ring[i64, 4](array[Option[i64], 4].filled(Nothing), 0)
    mode = Mode[2].Count(ring.take[2]())
    xs: array[i64, 4] = [1, 2, 3, 4]
    w = best_window[4, 3](&xs)
    b: Bounded[u8, 1, 10] = 5
    span = dependent_span(&b)
    only_assert[1]()
    out = match mode:
        case Mode.Zero:
            0
        case Mode.Count(n):
            n
    print(ring.non_empty(), out, w, span)?
    Ok(())
"#,
        "4 2 3 (1, 10)\n",
    );
}

#[test]
fn per_instance_assertion_failures_report_use_site_and_note() {
    // Generic class: failing assertion reports custom message before array field error.
    let error = plenty::check_source(
        r#"
class Ring[T, const N: i64]:
    assert N > 0, "Ring needs a positive capacity"
    items: array[Option[T], N]
def main() -> ():
    x = Ring[i64, 0](array[Option[i64], 0].filled(Nothing))
"#,
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("cannot instantiate `Ring[i64, 0]`: static assertion failed: Ring needs a positive capacity"),
        "{error}"
    );
    assert!(
        error.contains("3:5: note: in instantiation `Ring[i64, 0]`"),
        "{error}"
    );
    // Negative N hits the class assertion before array's negative-length diagnostic.
    check_error(
        r#"
class Ring[T, const N: i64]:
    assert N > 0, "Ring needs a positive capacity"
    items: array[Option[T], N]
def main() -> ():
    x: Option[Ring[i64, -1]] = Nothing
"#,
        "Ring needs a positive capacity",
    );
    // Generic enum failure (including without custom message).
    let enum_error = plenty::check_source(
        r#"
enum Mode[const N: i64]:
    assert N > 0
    Active
def main() -> ():
    m = Mode[0].Active
"#,
    )
    .unwrap_err()
    .to_string();
    assert!(
        enum_error.contains("cannot instantiate `Mode[0]`: static assertion failed"),
        "{enum_error}"
    );
    assert!(
        enum_error.contains("3:5: note: in instantiation `Mode[0]`"),
        "{enum_error}"
    );
    // Generic function failure (both direct call and function value instantiation).
    for usage in ["best_window[4, 5](&xs)", "f = best_window[4, 5]"] {
        let error = plenty::check_source(&format!(
            r#"
def best_window[const N: i64, const W: i64](xs: &array[i64, N]) -> i64:
    assert 0 < W and W <= N, "window must fit the array"
    W
def main() -> ():
    xs: array[i64, 4] = [1, 2, 3, 4]
    {usage}
"#
        ))
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("cannot instantiate `best_window[4, 5]`: static assertion failed: window must fit the array"),
            "{usage}: {error}"
        );
        assert!(
            error.contains("3:5: note: in instantiation `best_window[4, 5]`"),
            "{usage}: {error}"
        );
    }
    // Generic method using class + method value parameters.
    let method_error = plenty::check_source(
        r#"
class Boxed[const N: i64]:
    pub def take[const K: i64](self) -> i64:
        assert K <= N, "K exceeds N"
        K
def main() -> ():
    b = Boxed[3]()
    drop(b.take[4]())
"#,
    )
    .unwrap_err()
    .to_string();
    assert!(
        method_error.contains("static assertion failed: K exceeds N"),
        "{method_error}"
    );
    // Non-generic method on a generic class: unchecked when unused, fails when called.
    plenty::check_source(
        r#"
class Boxed[const N: i64]:
    pub def positive(self) -> i64:
        assert N > 0, "positive needs N > 0"
        N
def main() -> ():
    b = Boxed[0]()
"#,
    )
    .unwrap();
    let unused_turned_used = plenty::check_source(
        r#"
class Boxed[const N: i64]:
    pub def positive(self) -> i64:
        assert N > 0, "positive needs N > 0"
        N
def main() -> ():
    b = Boxed[0]()
    drop(b.positive())
"#,
    )
    .unwrap_err()
    .to_string();
    assert!(
        unused_turned_used.contains(
            "cannot instantiate `Boxed[0].positive`: static assertion failed: positive needs N > 0"
        ),
        "{unused_turned_used}"
    );
}

#[test]
fn data_only_and_indirect_instantiations_run_class_assertions() {
    // Type used only in a field, binding, alias, or signature with no method ever called.
    for usage in [
        "type Bad = Ring[i64, 0]\ndef main() -> ():\n    pass\n",
        "class Holder:\n    ring: Ring[i64, 0]\ndef main() -> ():\n    pass\n",
        "enum Wrap:\n    Item(Ring[i64, 0])\ndef main() -> ():\n    pass\n",
        "def accept(r: &Ring[i64, 0]) -> ():\n    pass\ndef main() -> ():\n    pass\n",
        "def main() -> ():\n    x: Option[Ring[i64, 0]] = Nothing\n",
        "class Outer[const M: i64]:\n    ring: Ring[i64, M]\ndef main() -> ():\n    x: Option[Outer[0]] = Nothing\n",
    ] {
        let source = format!(
            "class Ring[T, const N: i64]:\n    assert N > 0, \"Ring needs a positive capacity\"\n    items: array[Option[T], N]\n{usage}"
        );
        let error = plenty::check_source(&source).unwrap_err().to_string();
        assert!(
            error.contains("static assertion failed: Ring needs a positive capacity"),
            "{usage}\n{error}"
        );
        assert!(
            error.contains("note: in instantiation `Ring[i64, 0]`"),
            "{usage}\n{error}"
        );
    }
}

#[test]
fn per_instance_assertions_work_across_modules() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("ring.plenty"),
        r#"const MIN_CAP: i64 = 2
pub class Ring[T, const N: i64]:
    assert N >= MIN_CAP, "Ring needs at least two slots"
    pub items: array[Option[T], N]
"#,
    )
    .unwrap();
    let main = dir.path().join("main.plenty");
    std::fs::write(
        &main,
        "from ring import Ring\ndef main() -> ():\n    r = Ring[i64, 2](array[Option[i64], 2].filled(Nothing))\n",
    )
    .unwrap();
    plenty::check_file(&main, None).unwrap();

    std::fs::write(
        &main,
        "from ring import Ring\ndef main() -> ():\n    r: Option[Ring[i64, 1]] = Nothing\n",
    )
    .unwrap();
    let error = plenty::check_file(&main, None).unwrap_err().to_string();
    assert!(
        error.contains("main.plenty:3:"),
        "expected error at main.plenty use site: {error}"
    );
    assert!(
        error.contains("cannot instantiate `ring.Ring[i64, 1]`: static assertion failed: Ring needs at least two slots")
            || error.contains("cannot instantiate `Ring[i64, 1]`: static assertion failed: Ring needs at least two slots"),
        "{error}"
    );
    assert!(
        error.contains("ring.plenty:3:5: note: in instantiation"),
        "{error}"
    );
}

#[test]
fn nongeneric_declaration_assertions_run_once_even_when_unused() {
    plenty::check_source(
        r#"
const LIMIT: i64 = 16
class Fixed:
    assert LIMIT > 0
    value: i64
    def method(self) -> i64:
        assert LIMIT == 16
        self.value
enum Kind:
    assert LIMIT >= 16
    A
def helper() -> ():
    assert LIMIT % 8 == 0, "aligned"
    pass
def main() -> ():
    pass
"#,
    )
    .unwrap();

    for (source, expected) in [
        (
            "class Fixed:\n    assert False, \"bad class\"\n    x: i64\ndef main() -> ():\n    pass\n",
            "static assertion failed: bad class",
        ),
        (
            "class Fixed:\n    x: i64\n    def unused(self) -> ():\n        assert False, \"bad method\"\n        pass\ndef main() -> ():\n    pass\n",
            "static assertion failed: bad method",
        ),
        (
            "enum Kind:\n    assert False, \"bad enum\"\n    A\ndef main() -> ():\n    pass\n",
            "static assertion failed: bad enum",
        ),
        (
            "def unused() -> ():\n    assert False, \"bad fn\"\n    pass\ndef main() -> ():\n    pass\n",
            "static assertion failed: bad fn",
        ),
        (
            "def bad_cond() -> ():\n    assert 1\n    pass\ndef main() -> ():\n    pass\n",
            "expected bool, got i64",
        ),
        (
            "def bad_msg() -> ():\n    assert True, 3\n    pass\ndef main() -> ():\n    pass\n",
            "expected str, got i64",
        ),
    ] {
        let error = plenty::check_source(source).unwrap_err().to_string();
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

#[test]
fn assertion_operands_are_rejected_at_declaration_without_instantiation() {
    // None of these generic declarations are instantiated in main; every bad
    // operand must still be rejected once at declaration time.
    for (source, expected) in [
        (
            "def f[const N: i64](x: i64) -> i64:\n    assert x > 0\n    x\ndef main() -> ():\n    pass\n",
            "cannot use parameter `x`",
        ),
        (
            // Parameter shadowing a module constant must still be rejected as a parameter.
            "const x: i64 = 10\ndef f[const N: i64](x: i64) -> i64:\n    assert x > 0\n    x\ndef main() -> ():\n    pass\n",
            "cannot use parameter `x`",
        ),
        (
            "class C[const N: i64]:\n    assert self.x > 0\n    x: i64\ndef main() -> ():\n    pass\n",
            "cannot access fields or members",
        ),
        (
            "class C[const N: i64]:\n    assert x > 0\n    x: i64\ndef main() -> ():\n    pass\n",
            "only constants and value parameters",
        ),
        (
            "def helper(n: i64) -> bool:\n    n > 0\ndef f[const N: i64]() -> ():\n    assert helper(N)\n    pass\ndef main() -> ():\n    pass\n",
            "cannot call functions",
        ),
        (
            "class C[T, const N: i64]:\n    assert T.MAX > 0\n    value: T\ndef main() -> ():\n    pass\n",
            "cannot use type parameter `T`",
        ),
        (
            "def f[T: IntType, const N: T]() -> ():\n    assert T(N) > 0\n    pass\ndef main() -> ():\n    pass\n",
            "cannot use type parameter `T`",
        ),
        (
            "class C[const N: i64]:\n    x: i64\n    def m(self) -> i64:\n        assert self.x > 0\n        self.x\ndef main() -> ():\n    pass\n",
            "cannot use parameter `self`",
        ),
    ] {
        let error = plenty::check_source(source).unwrap_err().to_string();
        assert!(error.contains(expected), "{source}\n{error}");
    }
}

#[test]
fn assertion_positions_and_assert_as_ordinary_name() {
    // Late static assertions in classes and enums are rejected cleanly.
    check_error(
        "class C[const N: i64]:\n    x: i64\n    assert N > 0\ndef main() -> ():\n    pass\n",
        "at the start of a class body",
    );
    check_error(
        "enum E[const N: i64]:\n    A\n    assert N > 0\ndef main() -> ():\n    pass\n",
        "at the start of an enum body",
    );
    check_error(
        "enum E[const N: i64]:\n    A\n    assert (N > 0)\ndef main() -> ():\n    pass\n",
        "at the start of an enum body",
    );
    check_error(
        "enum E[const N: i64]:\n    pub assert (N > 0)\n    A\ndef main() -> ():\n    pass\n",
        "cannot be pub",
    );
    check_error(
        "class C[const N: i64]:\n    pub assert N > 0\n    x: i64\ndef main() -> ():\n    pass\n",
        "cannot be pub",
    );
    check_error(
        "protocol P:\n    def f(self) -> ():\n        assert False\n        pass\ndef main() -> ():\n    pass\n",
        "protocol methods cannot declare static assertions",
    );
    check_error(
        "def f[const N: i64](xs: &list[i64]) -> i64:\n    assert xs[0] > 0\n    xs[0]\ndef main() -> ():\n    pass\n",
        "cannot use parameter `xs`",
    );

    // `assert` remains an ordinary identifier as a field, enum variant (unit
    // or payload), function call, local assignment, and expression (including
    // `not in` and unspaced binary `-`/`+`).
    runs(
        r#"
def assert(x: bool) -> bool:
    x

class Flag:
    assert: i64

enum Token:
    assert
    Other

enum PayloadFirst:
    assert(i64)
    Other

def call_first(x: bool) -> bool:
    assert(x)

def assign_first() -> i64:
    assert = 7
    assert

def annotated_first() -> i64:
    assert: i64 = 9
    assert

def later_name() -> i64:
    x = 1
    assert = x + 2
    assert

def not_in_first(assert: i64, xs: &list[i64]) -> bool:
    assert not in xs

def unspaced_sub_first(assert: f64, x: f64) -> f64:
    assert-x

def unspaced_add_first(assert: f64) -> f64:
    assert+1.0

def unary_and_parens[const N: i64]() -> i64:
    assert (N > 0) and (-1 < N)
    assert -1 < N
    assert -N < 0
    N

def min_values[const A: i8, const B: i64]() -> (i8, i64):
    assert A == i8.MIN
    assert B == i64.MIN
    (A, B)

def main() -> Result[(), AllocError | IoError]:
    f = Flag(3)
    t = Token.assert
    ok = match t:
        case Token.assert:
            1
        case Token.Other:
            0
    p = PayloadFirst.assert(11)
    pv = match p:
        case PayloadFirst.assert(n):
            n
        case PayloadFirst.Other:
            0
    xs = [1, 2, 3]?
    mins = min_values[-128, -9223372036854775808]()
    print(call_first(True), assign_first(), annotated_first(), later_name(), f.assert, ok, pv, not_in_first(4, &xs), unspaced_sub_first(10.0, 3.0), unspaced_add_first(4.0), unary_and_parens[5](), mins)?
    Ok(())
"#,
        "True 7 9 3 3 1 11 True 7.0 5.0 5 (-128, -9223372036854775808)\n",
    );
}

#[test]
fn per_instance_assertions_support_quantity_and_chained_domain_constants() {
    runs(
        r#"
dimension Length("m")
const metre: Quantity[f64, Length] = Quantity[f64, Length](1.0)
const km: Quantity[f64, Length] = 1000.0 * metre
const DIST: Quantity[f64, Length] = 2.0 * km
const Q: Quantity[Positive[i64], Length] = Quantity[Positive[i64], Length](5)

def check_units[const N: i64]() -> i64:
    assert DIST.to(metre) == 2000.0
    assert DIST == Quantity[f64, Length](2000.0)
    assert Q.get().get() <= N
    assert (Q + Q).get() == 10
    N

def main() -> Result[(), IoError]:
    print(check_units[8]())?
    Ok(())
"#,
        "8\n",
    );
    check_error(
        r#"
dimension Length("m")
def bad[T, const N: i64]() -> ():
    assert Quantity[T, Length](1) == Quantity[T, Length](1)
    pass
def main() -> ():
    pass
"#,
        "cannot use type parameter `T`",
    );
    // Forward-declared dimension and alias referenced by a class assertion when
    // an earlier type alias instantiates that class.
    plenty::check_source(
        r#"
type R = Ring[i64, 5]
dimension Length("m")
const LIMIT: Quantity[i64, Length] = Quantity[i64, Length](10)

class Ring[T, const N: i64]:
    assert N <= LIMIT.get()
    x: T

def main() -> ():
    pass
"#,
    )
    .unwrap();
    // Even when a type alias instantiates a generic class before finish_types,
    // declaration-time operand errors fire first.
    check_error(
        r#"
type Bad = Ring[i64, 1]

class Ring[T, const N: i64]:
    assert T.MAX > 0
    x: T

def main() -> ():
    pass
"#,
        "cannot use type parameter `T`",
    );
}

#[test]
fn ide_recovery_after_failed_per_instance_assertions_does_not_poison_cache() {
    let dir = tempfile::tempdir().unwrap();
    let class_file = dir.path().join("class_recovery.plenty");
    let class_source = r#"
class Ring[T, const N: i64]:
    assert N > 0, "positive"
    items: array[Option[T], N]

def f1() -> ():
    x: Option[Ring[i64, 0]] = Nothing

def f2() -> i64:
    x: Option[Ring[i64, 0]] = Nothing
    match x:
        case Some(r):
            len(r.items)
        case Nothing:
            0
"#;
    std::fs::write(&class_file, class_source).unwrap();
    let analysis = plenty::ide::analyze(&class_file, None, Default::default());
    assert_eq!(
        analysis.diagnostics.len(),
        2,
        "both f1 and f2 should report the failed Ring[i64, 0] assertion: {:?}",
        analysis
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
    for diag in &analysis.diagnostics {
        assert!(
            diag.message.contains("static assertion failed: positive"),
            "unexpected diagnostic during IDE recovery: {}",
            diag.message
        );
    }

    // Nested instantiation failure (`Outer[0]` -> `Inner[0]`): enclosing
    // `Outer[0]` must also be rolled back cleanly under per-body IDE recovery.
    let nested_file = dir.path().join("nested_recovery.plenty");
    let nested_source = r#"
class Inner[const N: i64]:
    assert N > 0, "inner positive"
    x: i64

class Outer[const N: i64]:
    inner: Inner[N]

def f1() -> ():
    x: Option[Outer[0]] = Nothing

def f2() -> i64:
    x: Option[Outer[0]] = Nothing
    match x:
        case Some(o):
            o.inner.x
        case Nothing:
            0
"#;
    std::fs::write(&nested_file, nested_source).unwrap();
    let analysis = plenty::ide::analyze(&nested_file, None, Default::default());
    assert_eq!(
        analysis.diagnostics.len(),
        2,
        "both f1 and f2 should report the failed nested Outer[0] -> Inner[0] assertion: {:?}",
        analysis
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
    for diag in &analysis.diagnostics {
        assert!(
            diag.message
                .contains("static assertion failed: inner positive"),
            "unexpected diagnostic during nested IDE recovery: {}",
            diag.message
        );
    }

    let fn_file = dir.path().join("fn_recovery.plenty");
    let fn_source = r#"
protocol P:
    def score(self) -> i64:
        pass

class Item:
    n: i64
    def score(self) -> i64:
        self.n

def bad[T: P, const N: i64](x: &T) -> i64:
    assert N > 0, "bad N"
    x.score() + N

def good[T](x: T) -> T:
    x

def f1() -> i64:
    item = Item(1)
    bad[Item, 0](&item)

def f2() -> i64:
    good[i64](1)
"#;
    std::fs::write(&fn_file, fn_source).unwrap();
    let analysis = plenty::ide::analyze(&fn_file, None, Default::default());
    assert_eq!(
        analysis.diagnostics.len(),
        1,
        "only f1 should fail, good[i64] must not inherit leaked state: {:?}",
        analysis
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
    assert!(
        analysis.diagnostics[0]
            .message
            .contains("static assertion failed: bad N"),
        "{}",
        analysis.diagnostics[0].message
    );
}
