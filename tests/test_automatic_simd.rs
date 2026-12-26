//! Filter/count and folds over lists, borrowed or consumed, and views, which
//! optimized builds may run in vector lanes. Every result is compared with an
//! indexed scalar loop.
mod support;
use rstest::rstest;
use std::process::{Command, Output};

const TYPES: [&str; 8] = ["i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64"];

fn run_mode(source: &str, release: bool) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.plenty");
    std::fs::write(&path, source).unwrap();
    let mut command = Command::new(support::plenty_bin());
    command.env("PLENTY_CACHE", "off");
    command.arg(if release {
        "--release"
    } else {
        "--fast-compile"
    });
    command.arg(path).output().unwrap()
}

fn passes(source: &str, release: bool) {
    let out = run_mode(source, release);
    assert!(
        out.status.success(),
        "{}\n{source}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"ok\n");
}

/// Lengths 0..70 cover every remainder of 2, 4, 8 and 16 lanes, and view
/// starts 0..3 cover sources that are not aligned to a vector.
fn main_over(ty: &str, checks: &str) -> String {
    format!(
        "def main() -> ():\n    for length in range(70):\n        mut xs = list[{ty}]().unwrap()\n        for n in range(length):\n            xs.append({ty}.wrapping_from(u64(n).wrapping_mul(11400714819323198485u64) >> 7)).unwrap()\n        for start in range(min_of(3, length.wrapping_add(1))):\n{checks}    print(\"ok\").unwrap()\n"
    )
}

const MIN_OF: &str = "def min_of(a: i64, b: i64) -> i64:\n    if a < b:\n        return a\n    b\n";

#[rstest]
fn counts_match_scalar_loops(
    #[values("i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64")] ty: &str,
    #[values(false, true)] release: bool,
) {
    let mut source = format!("from std.test import check\n{MIN_OF}");
    let mut checks = String::new();
    for (i, op) in ["==", "!=", "<", "<=", ">", ">="].iter().enumerate() {
        source.push_str(&format!(
            "def list_{i}(xs: &list[{ty}]) -> i64:\n    iter(xs).filter(def(x: &{ty}) -> bool: *x {op} 100{ty}).count()\n\
             def view_{i}(xs: &[{ty}]) -> i64:\n    iter(xs).filter(def(x: &{ty}) -> bool: *x {op} 100{ty}).count()\n\
             def owned_{i}(xs: list[{ty}]) -> i64:\n    iter(xs).filter(def(x: &{ty}) -> bool: *x {op} 100{ty}).count()\n\
             def owned_captured_{i}(xs: list[{ty}], limit: {ty}) -> i64:\n    iter(xs).filter(def [limit](x: &{ty}) -> bool: *x {op} limit).count()\n\
             def captured_{i}(xs: &[{ty}], limit: {ty}) -> i64:\n    iter(xs).filter(def [limit](x: &{ty}) -> bool: *x {op} limit).count()\n\
             def check_{i}(xs: &list[{ty}], start: i64) -> ():\n    mut whole = 0\n    mut part = 0\n    for n in range(len(xs)):\n        if xs[n] {op} 100{ty}:\n            whole = whole.wrapping_add(1)\n            if n >= start:\n                part = part.wrapping_add(1)\n    check(list_{i}(xs) == whole, \"list {op}\").unwrap()\n    check(view_{i}(&xs[start:]) == part, \"view {op}\").unwrap()\n    check(captured_{i}(&xs[start:], 100{ty}) == part, \"captured {op}\").unwrap()\n    check(owned_{i}(copy(xs).unwrap()) == whole, \"owned {op}\").unwrap()\n    check(owned_captured_{i}(xs[start:].unwrap(), 100{ty}) == part, \"owned captured {op}\").unwrap()\n"
        ));
        checks.push_str(&format!("            check_{i}(&xs, start)\n"));
    }
    source.push_str(&main_over(ty, &checks));
    passes(&source, release);
}

#[rstest]
fn range_counts_match_scalar_loops(#[values(false, true)] release: bool) {
    for ty in TYPES {
        let source = format!(
            "from std.test import check\n{MIN_OF}\
             def scan(xs: &[{ty}]) -> i64:\n    iter(xs).filter(def(x: &{ty}) -> bool: *x >= 20{ty} and *x < 90{ty}).count()\n\
             def owned(xs: list[{ty}]) -> i64:\n    iter(xs).filter(def(x: &{ty}) -> bool: *x >= 20{ty} and *x < 90{ty}).count()\n\
             def verify(xs: &list[{ty}], start: i64) -> ():\n    mut expected = 0\n    for n in range(start, len(xs)):\n        if xs[n] >= 20{ty} and xs[n] < 90{ty}:\n            expected = expected.wrapping_add(1)\n    check(scan(&xs[start:]) == expected, \"range\").unwrap()\n    check(owned(xs[start:].unwrap()) == expected, \"owned range\").unwrap()\n{}",
            main_over(ty, "            verify(&xs, start)\n")
        );
        passes(&source, release);
    }
}

/// Byte and 16-bit lanes hold partial counts that must be added up before they
/// overflow, at the latest after 255 and 65,535 matching vectors.
#[rstest]
fn long_counts_match_the_length(#[values(false, true)] release: bool) {
    for (ty, lanes, limit) in [("u8", 16, 255), ("i16", 8, 65_535)] {
        let full = lanes * limit;
        let source = format!(
            "from std.test import check\n\
             def scan(xs: &[{ty}]) -> i64:\n    iter(xs).filter(def(x: &{ty}) -> bool: *x == 7{ty}).count()\n\
             def owned(xs: list[{ty}]) -> i64:\n    iter(xs).filter(def(x: &{ty}) -> bool: *x == 7{ty}).count()\n\
             def main() -> ():\n    xs = [7{ty} for _ in range({})].unwrap()\n    for n in range({}, {}):\n        check(scan(&xs[:n]) == n, \"long\").unwrap()\n        check(owned(xs[:n].unwrap()) == n, \"owned long\").unwrap()\n    print(\"ok\").unwrap()\n",
            full + lanes + 2,
            full - 1,
            full + lanes + 2,
        );
        passes(&source, release);
    }
}

#[rstest]
fn folds_match_scalar_loops(
    #[values("i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64")] ty: &str,
    #[values(false, true)] release: bool,
) {
    // (initial value, step from `acc` and the element `x`, map or none)
    let folds = [
        ("5", "acc.wrapping_add(x)", None),
        ("5", "x.wrapping_add(acc)", None),
        ("5", "acc ^ x", None),
        ("127", "acc & x", None),
        ("5", "acc | x", None),
        (
            "5",
            "acc.wrapping_add(x)",
            Some("x.wrapping_mul(3T).wrapping_add(7T)"),
        ),
        (
            "5",
            "acc.wrapping_add(x)",
            Some("x.wrapping_sub(k) ^ (x & 15T)"),
        ),
        // Order matters in these, so they must stay sequential.
        ("5", "acc.wrapping_mul(31T).wrapping_add(x)", None),
        ("5", "x.wrapping_sub(acc)", None),
        ("5", "acc.wrapping_add(x) ^ x", None),
    ];
    let mut source = format!("from std.test import check\n{MIN_OF}");
    let mut checks = String::new();
    for (i, (first, step, map)) in folds.iter().enumerate() {
        let step = step.replace('T', ty);
        let map = map.map(|map| map.replace('T', ty));
        let value = map.clone().unwrap_or_else(|| "x".into());
        for (kind, source_ty, element) in [
            ("list", format!("&list[{ty}]"), format!("&{ty}")),
            ("view", format!("&[{ty}]"), format!("&{ty}")),
            ("owned", format!("list[{ty}]"), ty.to_string()),
        ] {
            let read = if kind == "owned" { "x" } else { "(*x)" };
            let (stage, item) = match &map {
                Some(map) => (
                    format!(
                        ".map(def [k](x: {element}) -> {ty}: {})",
                        map.replace('x', read)
                            .replace(&format!("wrapping_{read}"), "wrapping_x")
                    ),
                    "x",
                ),
                None => (String::new(), read),
            };
            let param = if map.is_some() { ty } else { &element };
            let spelled = step
                .replace("(x)", &format!("({item})"))
                .replace("x.", &format!("{item}."))
                .replace("^ x", &format!("^ {item}"))
                .replace("& x", &format!("& {item}"))
                .replace("| x", &format!("| {item}"));
            source.push_str(&format!(
                "def {kind}_{i}(xs: {source_ty}, k: {ty}) -> {ty}:\n    iter(xs){stage}.fold({first}{ty}, def(acc: {ty}, x: {param}) -> {ty}: {spelled})\n"
            ));
        }
        source.push_str(&format!(
            "def expected_{i}(xs: &list[{ty}], start: i64, k: {ty}) -> {ty}:\n    mut acc = {first}{ty}\n    for n in range(start, len(xs)):\n        x = xs[n]\n        y = {value}\n        acc = {}\n    acc\n",
            step.replace("(x)", "(y)").replace("x.", "y.").replace("^ x", "^ y").replace("& x", "& y").replace("| x", "| y")
        ));
        source.push_str(&format!(
            "def check_{i}(xs: &list[{ty}], start: i64) -> ():\n    check(list_{i}(xs, 9{ty}) == expected_{i}(xs, 0, 9{ty}), \"list fold {i}\").unwrap()\n    check(view_{i}(&xs[start:], 9{ty}) == expected_{i}(xs, start, 9{ty}), \"view fold {i}\").unwrap()\n    check(owned_{i}(xs[start:].unwrap(), 9{ty}) == expected_{i}(xs, start, 9{ty}), \"owned fold {i}\").unwrap()\n"
        ));
        checks.push_str(&format!("            check_{i}(&xs, start)\n"));
    }
    source.push_str(&main_over(ty, &checks));
    passes(&source, release);
}

#[rstest]
fn loops_keep_every_local_they_write(#[values(false, true)] release: bool) {
    passes(
        r#"from std.test import check
def scan(xs: &list[u32]) -> (u32, u32, u32):
    mut total = 1u32
    mut last = 0u32
    mut tripled = 0u32
    for x in xs:
        last = *x
        tripled = last.wrapping_mul(3u32)
        total = total.wrapping_add(tripled)
    (total, last, tripled)
def previous(xs: &list[u32]) -> (u32, u32):
    mut total = 0u32
    mut before = 7u32
    for x in xs:
        total = total.wrapping_add(before)
        before = *x
    (total, before)
def consumed(xs: list[u32]) -> (u32, u32, u32):
    mut total = 1u32
    mut last = 0u32
    mut tripled = 0u32
    for mut x in xs:
        last = x
        x = x.wrapping_mul(3u32)
        tripled = x
        total = total.wrapping_add(x)
    (total, last, tripled)
def main() -> ():
    mut xs = list[u32]().unwrap()
    mut total = 1u32
    mut lagged = 0u32
    mut before = 7u32
    for n in range(40):
        x = u32(n).wrapping_mul(2654435761u32)
        xs.append(x).unwrap()
        total = total.wrapping_add(x.wrapping_mul(3u32))
        lagged = lagged.wrapping_add(before)
        before = x
        check(scan(&xs) == (total, x, x.wrapping_mul(3u32)), "last values").unwrap()
        check(consumed(copy(&xs).unwrap()) == (total, x, x.wrapping_mul(3u32)), "consumed last values").unwrap()
        check(previous(&xs) == (lagged, x), "carried value").unwrap()
    print("ok").unwrap()
"#,
        release,
    );
}

#[rstest]
fn effects_and_partial_operations_stay_sequential(#[values(false, true)] release: bool) {
    let out = run_mode(
        r#"from std.test import check
def noisy(x: &i32) -> bool:
    print(*x).unwrap()
    *x > 2i32
def checked_sum(xs: &list[i32]) -> Result[i32, OverflowError[i32]]:
    mut total = 0i32
    for x in xs:
        total += *x
    Ok(total)
def main() -> ():
    mut xs = list[i32]().unwrap()
    for n in range(20):
        xs.append(i32(n)).unwrap()
    check(iter(&xs).filter(noisy).count() == 17, "effects").unwrap()
    check(iter(&xs).skip(3).filter(def(x: &i32) -> bool: *x > 2i32).count() == 17, "skip").unwrap()
    check(iter(&xs).filter(def(x: &i32) -> bool: *x > 2i32).take(2).count() == 2, "take").unwrap()
    ys = [2147483647i32, 1i32, -1i32].unwrap()
    check(checked_sum(&ys).is_err(), "an intermediate overflow is reported").unwrap()
"#,
        release,
    );
    let printed: String = (0..20).map(|n| format!("{n}\n")).collect();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), printed);
}

/// A consumed list is freed once however its loop ends; the allocation-checks
/// runtime checks the balance at exit under `--all-features`.
#[rstest]
fn consumed_lists_end_like_scalar_loops(#[values(false, true)] release: bool) {
    passes(
        r#"from std.test import check
def make(n: i64) -> list[i32]:
    [i32.wrapping_from(k) for k in range(n)].unwrap()
class Holder:
    rows: list[i32]
    label: str
def temporary(n: i64) -> i32:
    mut total = 0i32
    for x in make(n):
        total = total.wrapping_add(x)
    total
def field(holder: Holder) -> i32:
    mut total = 0i32
    for x in holder.rows:
        total = total.wrapping_add(x)
    total
def nested(n: i64) -> i32:
    mut total = 0i32
    for _ in range(3):
        for x in make(n):
            total = total.wrapping_add(x)
    total
def breaks(xs: list[i32], stop: i32) -> i32:
    mut total = 0i32
    for x in xs:
        if x == stop:
            break
        total = total.wrapping_add(x)
    total
def returns(xs: list[i32], stop: i32) -> i32:
    mut total = 0i32
    for x in xs:
        if x == stop:
            return total
        total = total.wrapping_add(x)
    -1i32
def checked_sum(xs: list[i32]) -> Result[i32, OverflowError[i32]]:
    mut total = 0i32
    for x in xs:
        total += x
    Ok(total)
def main() -> ():
    for n in range(70):
        mut sum = 0i32
        for k in range(n):
            sum = sum.wrapping_add(i32(k))
        check(temporary(n) == sum, "temporary").unwrap()
        check(field(Holder(make(n), f"{n}".unwrap())) == sum, "field").unwrap()
        check(nested(n) == sum.wrapping_mul(3i32), "nested").unwrap()
        check(checked_sum(make(n)).unwrap() == sum, "checked").unwrap()
        mut before = 0i32
        for k in range(n):
            check(breaks(make(n), i32(k)) == before, "break").unwrap()
            check(returns(make(n), i32(k)) == before, "return").unwrap()
            before = before.wrapping_add(i32(k))
        check(breaks(make(n), -1i32) == sum, "no break").unwrap()
        check(returns(make(n), -1i32) == -1i32, "no return").unwrap()
        drop(iter(make(n)).filter(def(x: &i32) -> bool: *x > 2i32))
    check(checked_sum([2147483647i32, 1i32, -1i32].unwrap()).is_err(), "an intermediate overflow is reported").unwrap()
    print("ok").unwrap()
"#,
        release,
    );
}

/// Each worker counts its own chunk of the consumed list.
#[rstest]
fn parallel_counts_over_consumed_lists_match(#[values(false, true)] release: bool) {
    passes(
        r#"from std.test import check
def over(x: &u32) -> bool:
    *x > 1000000000u32
def main() -> ():
    with ThreadPoolExecutor(4, 64).unwrap() as pool:
        for n in [0, 1, 17, 100, 5003].unwrap():
            xs = [u32.wrapping_from(k).wrapping_mul(2654435761u32) for k in range(n)].unwrap()
            mut expected = 0
            for k in range(n):
                if xs[k] > 1000000000u32:
                    expected = expected.wrapping_add(1)
            check(iter(xs).par(&pool).filter(over).count().unwrap() == expected, "parallel count").unwrap()
    print("ok").unwrap()
"#,
        release,
    );
}

#[rstest]
fn a_trap_in_a_consuming_loop_keeps_earlier_effects(#[values(false, true)] release: bool) {
    let out = run_mode(
        r#"def main() -> ():
    mut total = 0i32
    for x in [1i32, 2i32, 0i32, 4i32, 5i32, 6i32].unwrap():
        print(x).unwrap()
        unchecked:
            total = total.wrapping_add(12i32 // x)
    print(total).unwrap()
"#,
        release,
    );
    assert!(!out.status.success());
    assert_eq!(out.stdout, b"1\n2\n0\n");
}

/// The reference promises which loops use lanes, which results cannot show.
#[test]
fn documented_loops_use_vector_loads() {
    let source = r#"def big(x: &i32) -> bool:
    *x > 5i32
def lanes_named(xs: &list[i32]) -> i64:
    iter(xs).filter(big).count()
def lanes_closure(xs: &[u8]) -> i64:
    iter(xs).filter(def(x: &u8) -> bool: *x == 10u8).count()
def lanes_range(xs: &[i16], low: i16, high: i16) -> i64:
    iter(xs).filter(def [low, high](x: &i16) -> bool: *x >= low and *x < high).count()
def lanes_fold(xs: &[i64]) -> i64:
    iter(xs).fold(0, def(a: i64, x: &i64) -> i64: a.wrapping_add(*x))
def lanes_map(xs: &list[u32], k: u32) -> u32:
    iter(xs).map(def [k](x: &u32) -> u32: x.wrapping_mul(k)).fold(1u32, def(a: u32, x: u32) -> u32: a ^ x)
def lanes_loop(xs: &list[u8]) -> u8:
    mut total = 0u8
    for x in xs:
        total = total.wrapping_add(*x)
    total
def lanes_owned_count(xs: list[i32], low: i32) -> i64:
    iter(xs).filter(def [low](x: &i32) -> bool: *x >= low).count()
def lanes_owned_named(xs: list[i32]) -> i64:
    iter(xs).filter(big).count()
def lanes_owned_map(xs: list[u32], k: u32) -> u32:
    iter(xs).map(def [k](x: u32) -> u32: x.wrapping_mul(k)).fold(1u32, def(a: u32, x: u32) -> u32: a ^ x)
def lanes_owned_loop(xs: list[u8]) -> u8:
    mut total = 0u8
    for x in xs:
        total = total.wrapping_add(x)
    total
def lanes_owned_slice(xs: &list[i64]) -> i64:
    mut total = 0
    for x in xs[1:].unwrap():
        total = total ^ x
    total
def scalar_owned_break(xs: list[i32]) -> i32:
    mut total = 0i32
    for x in xs:
        if x == 7i32:
            break
        total = total.wrapping_add(x)
    total
def scalar_checked(xs: &[u32]) -> Result[u32, OverflowError[u32]]:
    mut total = 0u32
    for x in xs:
        total += *x
    Ok(total)
def scalar_float(xs: &[f64]) -> f64:
    iter(xs).fold(0.0, def(a: f64, x: &f64) -> f64: a + *x)
def scalar_ordered(xs: &[u32]) -> u32:
    iter(xs).fold(0u32, def(a: u32, x: &u32) -> u32: a.wrapping_mul(31u32).wrapping_add(*x))
def main() -> ():
    a = [1i32, 9i32].unwrap()
    b = [10u8, 2u8].unwrap()
    c = [1i16, 2i16].unwrap()
    d = [1, 2].unwrap()
    e = [1u32, 2u32].unwrap()
    f = [1.0, 2.0].unwrap()
    print(lanes_named(&a), lanes_closure(&b[:]), lanes_range(&c[:], 1i16, 2i16), lanes_fold(&d[:]), lanes_map(&e, 3u32), lanes_loop(&b)).unwrap()
    print(lanes_owned_count(copy(&a).unwrap(), 2i32), lanes_owned_named(copy(&a).unwrap()), lanes_owned_map(copy(&e).unwrap(), 3u32), lanes_owned_loop(copy(&b).unwrap()), lanes_owned_slice(&d), scalar_owned_break(copy(&a).unwrap())).unwrap()
    print(scalar_checked(&e[:]).unwrap(), scalar_float(&f[:]), scalar_ordered(&e[:])).unwrap()
"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scan.plenty");
    std::fs::write(&path, source).unwrap();
    let out = Command::new(support::plenty_bin())
        .args(["--release", "--dump", "clif"])
        .arg(&path)
        .args(["-o", "-"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let dump = String::from_utf8(out.stdout).unwrap();
    let mut seen = 0;
    for section in dump.split("\n==== ").skip(1) {
        let name = section.split_whitespace().next().unwrap();
        let vector = ["i8x16", "i16x8", "i32x4", "i64x2"]
            .iter()
            .any(|lanes| section.contains(&format!("load.{lanes}")));
        // Closure bodies are listed as `function.<closure@...>`.
        if !name.contains('.') && (name.starts_with("lanes_") || name.starts_with("scalar_")) {
            assert_eq!(vector, name.starts_with("lanes_"), "{name}\n{section}");
            seen += 1;
        }
    }
    assert_eq!(seen, 15, "{dump}");
}
