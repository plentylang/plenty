//! Visible allocation boundaries for collection displays.
mod support;
use support::assert_filtered_stdout as native;

#[test]
fn building_a_collection_keeps_one_owner() {
    let source = r#"
def empty() -> Result[list[i64], AllocError]:
    []

def literal(n: i64) -> Result[dict[i64, i64], AllocError]:
    {n: n}

def members(n: i64) -> Result[set[i64], AllocError]:
    {n, 2}

def single(n: i64) -> Result[list[i64], AllocError]:
    [i for i in range(n)]

def multi(n: i64) -> Result[list[i64], AllocError]:
    [i for i in range(n) for j in range(2)]

def collect(n: i64) -> Result[list[i64], AllocError]:
    list(range(n))

def main() -> ():
    drop(empty())
    drop(literal(3))
    drop(members(3))
    drop(single(3))
    drop(multi(3))
    drop(collect(3))
"#;
    for function in ["empty", "literal", "members", "single", "multi", "collect"] {
        let calls = crate::test_text_bytes_fast_paths::runtime_calls(source, function);
        // Retaining the constructor's Result (operation 26) would hide
        // the extra reference inside a sum, even without a direct retain.
        assert!(
            !calls
                .iter()
                .any(|c| matches!(c.as_str(), "plenty_op_26" | "plenty_retain")),
            "{function} {calls:?}"
        );
    }
}

#[test]
fn literals_preserve_types_order_and_duplicate_rules() {
    native(
        r#"
print(str.repr([1, 2, 3]).unwrap()).unwrap()
print(str.repr({3, 1, 3}).unwrap()).unwrap()
print(str.repr({"a": 1, "a": 2}).unwrap()).unwrap()
empty: Result[list[u8], AllocError] = []
print(str.repr(empty).unwrap()).unwrap()
def nested() -> Result[list[list[i64]], AllocError]:
    [([1, 2])?, ([3])?]
print(str.repr(nested()).unwrap()).unwrap()
"#,
        "Result[list[i64], AllocError].Ok([1, 2, 3])\nResult[set[i64], AllocError].Ok({3, 1})\nResult[dict[str, i64], AllocError].Ok({\"a\": 2})\nResult[list[u8], AllocError].Ok([])\nResult[list[list[i64]], AllocError].Ok([[1, 2], [3]])",
    );
}

#[test]
fn comprehensions_support_nested_loops_filters_and_all_collection_kinds() {
    native(
        r#"
def main() -> Result[(), OverflowError[i64] | ZeroDivisionError]:
    print(str.repr([a * b for a in range(3) for b in range(3) if b != 1]).unwrap()).unwrap()
    print(str.repr({a % 2 for a in range(5)}).unwrap()).unwrap()
    print(str.repr({a: a * a for a in range(3)}).unwrap()).unwrap()
    Ok(())
"#,
        "Result[list[i64], AllocError].Ok([0, 0, 0, 2, 0, 4])\nResult[set[i64], AllocError].Ok({0, 1})\nResult[dict[i64, i64], AllocError].Ok({0: 0, 1: 1, 2: 4})",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn failed_comprehension_stops_before_advancing_its_generator() {
    native(
        r#"
def values() -> Generator[i64]:
    yield 1
    print("unexpected resume").unwrap()
    yield 2
source = values()
print("__test_fail_allocations_after_1__").unwrap()
result = [n for n in source]
print("__test_restore_allocations__").unwrap()
print(str.repr(result).unwrap()).unwrap()
"#,
        "Result[list[i64], AllocError].Err(AllocError.OutOfMemory)",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn nested_failure_stops_both_loops() {
    native(
        r#"
def mark(n: i64) -> i64:
    print("entry").unwrap()
    n
def main() -> Result[(), OverflowError[i64]]:
    outer = [1, 2].unwrap()
    inner = [3, 4].unwrap()
    print("__test_fail_allocations_after_1__").unwrap()
    result = [mark(a + b) for a in outer for b in &inner]
    print("__test_restore_allocations__").unwrap()
    print(str.repr(result).unwrap()).unwrap()
    Ok(())
"#,
        "entry\nResult[list[i64], AllocError].Err(AllocError.OutOfMemory)",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn comprehension_growth_failure_reclaims_owned_elements() {
    for budget in 0..=4 {
        native(
            &format!(
                r#"
source = [[1].unwrap(), [2].unwrap(), [3].unwrap(), [4].unwrap(), [5].unwrap(), [6].unwrap(), [7].unwrap(), [8].unwrap(), [9].unwrap()].unwrap()
print("__test_fail_allocations_after_{budget}__").unwrap()
result = [value for value in source if len(value) > 0]
print("__test_restore_allocations__").unwrap()
print(str.repr(result).unwrap()).unwrap()
"#
            ),
            if budget == 4 {
                "Result[list[list[i64]], AllocError].Ok([[1], [2], [3], [4], [5], [6], [7], [8], [9]])"
            } else {
                "Result[list[list[i64]], AllocError].Err(AllocError.OutOfMemory)"
            },
        );
    }
}

/// An unfiltered comprehension over a sized source reserves its length up
/// front, as `collect` does, so only the list's two initial allocations can
/// fail and it never grows; the moved source's elements are still reclaimed.
#[cfg(feature = "runtime-checks")]
#[test]
fn sized_comprehension_reserves_once_and_reclaims_its_source() {
    for budget in 0..=2 {
        native(
            &format!(
                r#"
source = [[1].unwrap(), [2].unwrap(), [3].unwrap(), [4].unwrap(), [5].unwrap(), [6].unwrap(), [7].unwrap(), [8].unwrap(), [9].unwrap()].unwrap()
print("__test_fail_allocations_after_{budget}__").unwrap()
result = [value for value in source]
print("__test_restore_allocations__").unwrap()
print(str.repr(result).unwrap()).unwrap()
"#
            ),
            if budget == 2 {
                "Result[list[list[i64]], AllocError].Ok([[1], [2], [3], [4], [5], [6], [7], [8], [9]])"
            } else {
                "Result[list[list[i64]], AllocError].Err(AllocError.OutOfMemory)"
            },
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn failure_at_each_display_allocation_is_recoverable() {
    for (literal, allocations, value) in [
        (
            "[1, 2, 3, 4, 5, 6, 7, 8, 9]",
            2,
            "Result[list[i64], AllocError].Ok([1, 2, 3, 4, 5, 6, 7, 8, 9])",
        ),
        (
            "[i+j for i in range(7, 0, -3) for j in range(0, 5, 2)]",
            2,
            "Result[list[i64], AllocError].Ok([7, 9, 11, 4, 6, 8, 1, 3, 5])",
        ),
        ("{1, 2}", 4, "Result[set[i64], AllocError].Ok({1, 2})"),
        (
            "{1: 2, 3: 4}",
            4,
            "Result[dict[i64, i64], AllocError].Ok({1: 2, 3: 4})",
        ),
    ] {
        for budget in 0..=allocations {
            let source = format!(
                "print(\"__test_fail_allocations_after_{budget}__\").unwrap()\nresult = {literal}\nprint(\"__test_restore_allocations__\").unwrap()\nprint(str.repr(result).unwrap()).unwrap()"
            );
            let failure = format!(
                "{}.Err(AllocError.OutOfMemory)",
                value.split(".Ok").next().unwrap()
            );
            native(
                &source,
                if budget == allocations {
                    value
                } else {
                    &failure
                },
            );
        }
    }
}

#[test]
fn nested_comprehension_keeps_inner_evaluation_inside_the_loop() {
    native(
        r#"
def bound(i: i64) -> i64:
    print("bound", i).unwrap()
    i

print([j for i in range(4) if i != 2 for j in range(bound(i))].unwrap()).unwrap()
print([j for i in range(0) for j in range(-9223372036854775808, 1)].unwrap()).unwrap()
"#,
        "bound 0\nbound 1\nbound 3\n[0, 0, 1, 2]\n[]",
    );
}

#[test]
fn nested_count_overflow_falls_back_to_growth() {
    // The full product exceeds i64. The first entry can fail long before
    // the list needs more than a handful of slots.
    native(
        r#"
def first() -> Result[i64, AllocError]:
    print("first").unwrap()
    Err(AllocError.CapacityOverflow)

def collect() -> Result[list[i64], AllocError]:
    [first()? for i in range(3) for j in range(9223372036854775807)]

print(collect().is_err()).unwrap()
"#,
        "first\nTrue",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn failed_reservation_skips_entry_expressions() {
    native(
        r#"
def unexpected() -> i64:
    print("unexpected").unwrap()
    2
print("__test_fail_allocations_after_1__").unwrap()
result = [1, unexpected()]
print("__test_restore_allocations__").unwrap()
print(str.repr(result).unwrap()).unwrap()
"#,
        "Result[list[i64], AllocError].Err(AllocError.OutOfMemory)",
    );
}
