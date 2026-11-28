//! Fallible collection construction from an initially empty ownership state.
mod support;
use rstest::rstest;
use support::assert_visible_stdout as native;

#[cfg(feature = "runtime-checks")]
#[test]
fn list_displays_reserve_once_before_evaluating_elements() {
    for budget in 0..=2 {
        native(
            &format!(
                r#"
def item(n: i64, calls: &mut i64) -> Result[i64, OverflowError[i64]]:
    *calls += 1
    Ok(n)
def build(calls: &mut i64) -> Result[list[i64], AllocError | OverflowError[i64]]:
    Ok([item(1, &mut *calls)?, item(2, &mut *calls)?, item(3, &mut *calls)?, item(4, &mut *calls)?, item(5, &mut *calls)?, item(6, &mut *calls)?, item(7, &mut *calls)?, item(8, &mut *calls)?, item(9, &mut *calls)?]?)
mut calls = 0
print("__test_fail_allocations_after_{budget}__").unwrap()
result = build(&mut calls)
print("__test_restore_allocations__").unwrap()
print(calls).unwrap()
match result:
    case Ok(values):
        print(len(values)).unwrap()
    case Err(error):
        print(error).unwrap()
"#
            ),
            if budget == 2 {
                "9\n9"
            } else {
                "0\nAllocError.OutOfMemory"
            },
        );
    }
}

#[test]
fn reserved_display_drops_initialized_prefix_on_element_error() {
    native(
        r#"
class Item:
    value: i64
    def __del__(self: &mut Item) -> ():
        print(self.value).unwrap()
def fail() -> Result[Item, AllocError]:
    Err(AllocError.CapacityOverflow)
def later() -> Item:
    print("must not run").unwrap()
    Item(3)
def build() -> Result[list[Item], AllocError]:
    Ok([Item(1), fail()?, later()]?)
match build():
    case Ok(values):
        print("unexpected success").unwrap()
    case Err(error):
        print(error).unwrap()
"#,
        "1\nAllocError.CapacityOverflow",
    );
}

#[test]
fn constructors_support_type_aliases_nested_payloads_and_propagation() {
    native(
        r#"
type Numbers = list[i64]
def numbers() -> Result[Numbers, AllocError]:
    mut values = Numbers.with_capacity(2)?
    values.append(21)?
    values.append(42)?
    Ok(values)
def nested() -> Result[list[list[i64]], AllocError]:
    mut values = list[list[i64]].new()?
    values.append(numbers()?)?
    Ok(values)
def dictionary() -> Result[dict[str, list[i64]], AllocError]:
    mut values = dict[str, list[i64]].with_capacity(1)?
    values.insert("answer", numbers()?)?
    Ok(values)
print(str.repr(numbers()).unwrap()).unwrap()
print(str.repr(nested()).unwrap()).unwrap()
print(str.repr(dictionary()).unwrap()).unwrap()
print(str.repr(set[str].new()).unwrap()).unwrap()
print(str.repr(list[f32].new()).unwrap()).unwrap()
"#,
        "Result[list[i64], AllocError].Ok([21, 42])\nResult[list[list[i64]], AllocError].Ok([[21, 42]])\nResult[dict[str, list[i64]], AllocError].Ok({\"answer\": [21, 42]})\nResult[set[str], AllocError].Ok(set())\nResult[list[f32], AllocError].Ok([])",
    );
}

#[cfg(feature = "runtime-checks")]
#[rstest]
#[case("list[i64]", "values.append(n)", 2)]
#[case("set[i64]", "values.add(n)", 4)]
#[case("dict[i64, i64]", "values.insert(n, n)", 4)]
fn every_constructor_allocation_can_fail_without_leaking(
    #[case] ty: &str,
    #[case] insert: &str,
    #[case] allocations: usize,
) {
    for capacity in [0, 8] {
        let attempts = if capacity == 0 { 1 } else { allocations };
        let constructor = if capacity == 0 {
            "new()".to_owned()
        } else {
            format!("with_capacity({capacity})")
        };
        for budget in 0..=attempts {
            let source = format!(
                r#"
def build() -> Result[{ty}, AllocError]:
    mut values = {ty}.{constructor}?
    mut n = 0
    while n < {capacity}:
        {insert}?
        # n starts at 0; capacity is 0 or 8, so n + 1 is at most 8.
        unchecked:
            n = n + 1
    Ok(values)
print("__test_fail_allocations_after_{budget}__").unwrap()
result = build()
print("__test_restore_allocations__").unwrap()
match result:
    case Ok(values):
        print(len(values)).unwrap()
    case Err(error):
        print(error).unwrap()
# Retry after every failure and success; the first result has left scope.
match build():
    case Ok(values):
        print(len(values)).unwrap()
    case Err(error):
        print("retry failed").unwrap()
"#
            );
            native(
                &source,
                &format!(
                    "{}\n{capacity}",
                    if budget == attempts {
                        capacity.to_string()
                    } else {
                        "AllocError.OutOfMemory".into()
                    }
                ),
            );
        }
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn invalid_capacities_allocate_nothing_even_when_memory_is_exhausted() {
    native(
        r#"
print("__test_begin_no_allocations__").unwrap()
print("__test_fail_allocations_after_0__").unwrap()
a = list[i64].with_capacity(-1)
b = set[i64].with_capacity(9223372036854775807)
c = dict[str, i64].with_capacity(9223372036854775807)
print("__test_restore_allocations__").unwrap()
print("__test_end_no_allocations__").unwrap()
print(str.repr(a).unwrap()).unwrap()
print(str.repr(b).unwrap()).unwrap()
print(str.repr(c).unwrap()).unwrap()
"#,
        "Result[list[i64], AllocError].Err(AllocError.CapacityOverflow)\nResult[set[i64], AllocError].Err(AllocError.CapacityOverflow)\nResult[dict[str, i64], AllocError].Err(AllocError.CapacityOverflow)",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn failed_construction_cleans_up_earlier_arguments_and_skips_later_ones() {
    native(
        r#"
class Guard:
    def __del__(self: &mut Guard) -> ():
        print("dropped").unwrap()
def later() -> i64:
    print("unreachable").unwrap()
    0
def consume(guard: Guard, values: list[i64], after: i64) -> ():
    pass
def build(guard: Guard) -> Result[(), AllocError]:
    consume(guard, list[i64].new()?, later())
    Ok(())
guard = Guard()
print("__test_fail_allocations_after_0__").unwrap()
result = build(guard)
match result:
    case Ok(done):
        print("unexpected success").unwrap()
    case Err(error):
        print("handled").unwrap()
print("__test_restore_allocations__").unwrap()
"#,
        "dropped\nhandled",
    );
}

#[test]
fn capacity_expression_runs_once_and_can_propagate_before_construction() {
    native(
        r#"
def capacity(ok: bool) -> Result[i64, AllocError]:
    print("capacity").unwrap()
    Ok(2) if ok else Err(AllocError.CapacityOverflow)
def build(ok: bool) -> Result[list[i64], AllocError]:
    list[i64].with_capacity(capacity(ok)?)
print(str.repr(build(True)).unwrap()).unwrap()
print(str.repr(build(False)).unwrap()).unwrap()
"#,
        "capacity\nResult[list[i64], AllocError].Ok([])\ncapacity\nResult[list[i64], AllocError].Err(AllocError.CapacityOverflow)",
    );
}

#[rstest]
#[case("print(list[i64].new(1)).unwrap()", "new requires 0 argument")]
#[case(
    "print(dict[str, i64].with_capacity()).unwrap()",
    "with_capacity requires 1 argument"
)]
#[case("print(set[i64].with_capacity(1u8)).unwrap()", "expected i64")]
#[case(
    "print(list[i64].copy()).unwrap()",
    "unsupported collection type method"
)]
#[case("mut values = [1].unwrap()\nvalues.new()", "unsupported method")]
#[case(
    "print(set[list[i64]].new()).unwrap()",
    "set elements must satisfy KeyType"
)]
#[case("values: list[i64] = list[i64].new()", "expected list[i64]")]
#[case(
    "type Numbers = list[i64]\nNumbers = [1].unwrap()\nNumbers.new()",
    "shadows a type qualifier"
)]
fn rejects_invalid_constructors(#[case] source: &str, #[case] expected: &str) {
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(error.contains(expected), "{error}");
}
