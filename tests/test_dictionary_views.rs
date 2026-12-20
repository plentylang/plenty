//! Dictionary projections borrow their source and key views have set semantics.
mod support;
use rstest::rstest;
use support::assert_visible_stdout as native;

#[test]
fn boxed_dictionary_projections_borrow_through_nested_boxes() {
    native(
        r#"def sum_values(data: &Box[Box[dict[str, list[i64]]]]) -> Result[i64, OverflowError[i64]]:
    mut result = 0
    for values in data.values():
        result += len(values)
    Ok(result)
def main() -> Result[(), OverflowError[i64]]:
    mut data = Box(Box({"a": [1].unwrap(), "b": [2].unwrap()}.unwrap()).unwrap()).unwrap()
    keys = data.keys()
    print([*key for key in keys].unwrap()).unwrap()
    print(sum_values(&data)?).unwrap()
    for values in (&mut data).values():
        values.append(3).unwrap()
    for key, values in data.items():
        print(*key, values).unwrap()
    for key, values in (&mut data).items():
        values.append(4).unwrap()
    print(sum_values(&data)?).unwrap()
    for key in Box({"temporary": 1}.unwrap()).unwrap().keys():
        print(*key).unwrap()
    Ok(())
"#,
        "[\"a\", \"b\"]\n2\na [1, 3]\nb [2, 3]\n6\ntemporary",
    );
}

#[test]
fn tuple_key_views_compare_and_materialise_keys_with_independent_value_types() {
    native(
        r#"
data = {(1, "a"): [10].unwrap(), (2, "b"): [20].unwrap()}.unwrap()
other = {(3, "c"): False, (2, "b"): True}.unwrap()
keys = data.keys()
same = {(2, "b"), (1, "a")}.unwrap()
print(keys == same, same == keys, keys == data.keys()).unwrap()
print(keys.intersection(&other.keys()).unwrap() == {(2, "b")}.unwrap()).unwrap()
print(keys.union(&other.keys()).unwrap() == {(1, "a"), (2, "b"), (3, "c")}.unwrap()).unwrap()
print(keys.difference(&other.keys()).unwrap() == {(1, "a")}.unwrap()).unwrap()
print(keys.symmetric_difference(&other.keys()).unwrap() == {(1, "a"), (3, "c")}.unwrap()).unwrap()
print(keys.to_set().unwrap() == same).unwrap()
"#,
        "True True True\nTrue\nTrue\nTrue\nTrue\nTrue",
    );
}

#[rstest]
#[case("set(keys).unwrap()", "to_set")]
#[case("list(keys).unwrap()", "keys_snapshot")]
#[case("set(&keys).unwrap()", "to_set")]
#[case("list(&keys).unwrap()", "keys_snapshot")]
#[case("set[i64](keys).unwrap()", "to_set")]
#[case("list[i64](keys).unwrap()", "keys_snapshot")]
#[case("set(data.keys()).unwrap()", "to_set")]
#[case("keys < {1}.unwrap()", "binary operator `<`")]
#[case("keys == [1, 2].unwrap()", "KeyView equality requires")]
#[case("keys.count(1)", "keys_snapshot")]
#[case("keys.find(1)", "keys_snapshot")]
fn unsupported_view_operations_have_frontend_guidance(
    #[case] expression: &str,
    #[case] expected: &str,
) {
    let source =
        format!("data = {{1: 2}}.unwrap()\nkeys = data.keys()\nprint({expression}).unwrap()");
    let error = support::check_source(&source).unwrap_err().to_string();
    assert!(error.contains(expected), "{error}");
    assert!(!error.contains("next requires a generator"), "{error}");
}

#[test]
fn boxed_key_view_prevents_mutating_the_owner() {
    let error = support::check_source("mut data = Box({1: 2}.unwrap()).unwrap()\nkeys = data.keys()\ndata.insert(3, 4).unwrap()\nprint(len(keys)).unwrap()").unwrap_err().to_string();
    assert!(error.contains("conflicting borrow"), "{error}");
}

#[test]
fn selected_dictionary_keys_transfer_or_drop_each_owner_once() {
    super::test_std_alloc::assert_stdout(
        &format!(
            r#"{}
class Key:
    n: i64
    def __del__(self) -> ():
        print("key", self.n).unwrap()

class Value:
    n: i64
    def __del__(self) -> ():
        print("value", self.n).unwrap()

def keys(out: &alloc.Allocator, rows: dict[Key, Value]) -> Result[list[Key], AllocError]:
    mut result = out.list_with_capacity[Key](len(rows))?
    for key in rows:
        result.append(key)?
    Ok(result)

def main() -> Result[(), AllocError | IoError]:
    out = budget("out", 3, AllocError.CapacityOverflow)
    result = keys(&out, {{Key(2): Value(20), Key(1): Value(10)}}?)?
    print(result[0].n, result[1].n)?
    drop(result)
    match keys(&out, {{Key(3): Value(30), Key(4): Value(40)}}?):
        case Err(error):
            print(error)?
        case Ok(_):
            print("unexpected")?
    Ok(())
"#,
            super::test_std_alloc_set_algebra::POLICY
        ),
        "value 20\nvalue 10\n2 1\nkey 2\nkey 1\nrefused out\nkey 3\nvalue 30\nkey 4\nvalue 40\nAllocError.CapacityOverflow\nout 0 3\n",
    );
}

#[test]
fn selected_into_values_moves_affine_rows_after_full_reservation() {
    super::test_std_alloc::assert_stdout(
        &format!(
            r#"{}
class Row:
    id: i64
    def __del__(self) -> ():
        print("row", self.id).unwrap()

class Key:
    n: i64
    def __del__(self) -> ():
        print("key", self.n).unwrap()

def run(blocks: i64) -> Result[(), IoError]:
    out = budget("out", blocks, AllocError.CapacityOverflow)
    source = {{Key(3): Row(30), Key(1): Row(10)}}.unwrap()
    attempt15 = with use(&out):
        source.into_values()
    match attempt15:
        case Ok(rows):
            drop(out)
            print(rows[0].id, rows[1].id)?
        case Err(error):
            print(error)?
    Ok(())

def main() -> Result[(), IoError]:
    for n in range(4):
        run(n)?
    Ok(())
"#,
            super::test_std_alloc_set_algebra::POLICY
        ),
        "refused out\nkey 3\nrow 30\nkey 1\nrow 10\nAllocError.CapacityOverflow\nout 0 0\nrefused out\nkey 3\nrow 30\nkey 1\nrow 10\nAllocError.CapacityOverflow\nout 0 1\nrefused out\nkey 3\nrow 30\nkey 1\nrow 10\nAllocError.CapacityOverflow\nout 0 2\nkey 3\nkey 1\n30 10\nrow 30\nrow 10\nout 0 3\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn into_keys_allocation_failure_consumes_and_drops_affine_values_once() {
    for budget in 0..=2 {
        native(
            &format!(
                r#"
class Guard:
    id: i64
    def __del__(self) -> ():
        print("__test_restore_allocations__").unwrap()
        print(self.id).unwrap()
def consume(data: dict[str, Guard]) -> Result[list[str], AllocError]:
    print("__test_fail_allocations_after_{budget}__").unwrap()
    keys = data.into_keys()
    print("__test_restore_allocations__").unwrap()
    print("returned").unwrap()
    keys
result = consume({{("a" + "1").unwrap(): Guard(10), ("b" + "2").unwrap(): Guard(20)}}.unwrap())
print(str.repr(result).unwrap()).unwrap()
"#
            ),
            &format!(
                "10\n20\nreturned\nResult[list[str], AllocError].{}",
                if budget < 2 {
                    "Err(AllocError.OutOfMemory)"
                } else {
                    "Ok([\"a1\", \"b2\"])"
                }
            ),
        );
    }
    let error = support::check_source(
        "data = {1: [2].unwrap()}.unwrap()\nresult = data.into_keys()\nprint(data).unwrap()",
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("moved"), "{error}");
}

#[test]
fn set_like_operands_infer_empty_and_narrow_key_sets() {
    native(
        r#"
data = {1u8: 2, 2u8: 3}.unwrap()
keys = data.keys()
print(keys.issuperset(&{1}.unwrap())).unwrap()
print(keys.intersection(&{1}.unwrap()).unwrap() == {1u8}.unwrap()).unwrap()
print(keys.union(&set().unwrap()).unwrap() == {1u8, 2u8}.unwrap()).unwrap()
print(keys == {2, 1}.unwrap()).unwrap()
empty = dict[str, i64]().unwrap()
print(empty.keys() == set().unwrap()).unwrap()
print(empty.keys().isdisjoint(&set().unwrap())).unwrap()
print(empty.keys().union(&{"name"}.unwrap()).unwrap() == {"name"}.unwrap()).unwrap()
"#,
        "True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue",
    );
}

#[test]
fn key_views_are_bindable_borrowed_ordered_and_set_like() {
    native(
        r#"
mut data = {"b": 2, "a": 1}.unwrap()
data.insert("b", 3).unwrap()
data.pop("a")
data.insert("a", 4).unwrap()
view = data.keys()
alias = view
reference = &alias
other = {"a": [1].unwrap(), "b": [2].unwrap()}.unwrap()
all = {"a", "b", "c"}.unwrap()
print(len(view), "b" in view, "z" not in view).unwrap()
print(view == other.keys(), view != all, all == view).unwrap()
print(view.issubset(&all), view.issuperset(&other.keys()), view.isdisjoint(&set[str]().unwrap())).unwrap()
print([*k for k in alias].unwrap()).unwrap()
for key in reference:
    print(*key).unwrap()
print(view.union(&all).unwrap() == all).unwrap()
print(view.intersection(&all).unwrap() == view.to_set().unwrap()).unwrap()
print(view.difference(&other.keys()).unwrap() == set[str]().unwrap()).unwrap()
print(view.symmetric_difference(&all).unwrap() == {"c"}.unwrap()).unwrap()
print([*v for v in data.values()].unwrap()).unwrap()
print(data.into_keys().unwrap()).unwrap()
"#,
        "2 True True\nTrue True False\nTrue True True\n[\"b\", \"a\"]\nb\na\nTrue\nTrue\nTrue\nTrue\n[3, 4]\n[\"b\", \"a\"]",
    );
}

#[test]
fn affine_values_are_borrowed_and_mutable_values_project_exclusively() {
    native(
        r#"
mut data = {"a": [1].unwrap(), "b": [2].unwrap()}.unwrap()
for values in (&mut data).values():
    values.append(3).unwrap()
for values in data.values():
    print(values).unwrap()
print([*k for k in data.keys()].unwrap()).unwrap()
"#,
        "[1, 3]\n[2, 3]\n[\"a\", \"b\"]",
    );
}

#[test]
fn projections_keep_temporary_owners_alive_and_preserve_inherent_methods() {
    native(
        r#"
class Custom:
    def keys(self) -> list[i64]:
        [7].unwrap()
    def values(self) -> list[i64]:
        [8].unwrap()
for key in {1: 2}.unwrap().keys():
    print(*key).unwrap()
for value in {1: [2].unwrap()}.unwrap().values():
    print(value).unwrap()
for key in Custom().keys():
    print(key).unwrap()
for value in Custom().values():
    print(value).unwrap()
"#,
        "1\n[2]\n7\n8",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn observations_never_allocate_and_algebra_failure_preserves_source() {
    native(
        r#"
def main() -> Result[(), OverflowError[i64]]:
    data = {"a": [1].unwrap(), "b": [2].unwrap()}.unwrap()
    other = {"b", "a"}.unwrap()
    empty = dict[str, list[i64]]().unwrap()
    print("__test_begin_no_allocations__").unwrap()
    print("__test_fail_allocations_after_0__").unwrap()
    keys = data.keys()
    same = keys == other
    subset = keys.issubset(&other)
    superset = keys.issuperset(&other)
    disjoint = empty.keys().isdisjoint(&keys)
    empty_same = empty.keys() == empty.keys()
    empty_different = empty.keys() != keys
    empty_subset = empty.keys().issubset(&keys)
    empty_superset = empty.keys().issuperset(&empty.keys())
    values = data.values()
    items = data.items()
    view_size = len(values) + len(items)
    view_count = iter(items).count()
    size = len(keys)
    found = "a" in keys
    mut total = 0
    for key in keys:
        total += len(*key)
    for value in values:
        total += len(value)
    failed = keys.union(&other)
    print("__test_restore_allocations__").unwrap()
    print("__test_end_no_allocations__").unwrap()
    print(same, subset, superset, disjoint, size, found, total, view_size, view_count).unwrap()
    print(empty_same, empty_different, empty_subset, empty_superset).unwrap()
    print(str.repr(failed).unwrap()).unwrap()
    print(data).unwrap()
    Ok(())
"#,
        "True True True True 2 True 4 4 2\nTrue True True True\nResult[set[str], AllocError].Err(AllocError.OutOfMemory)\n{\"a\": [1], \"b\": [2]}",
    );
}

#[rstest]
#[case("data.insert(3, 4).unwrap()")]
#[case("value = data.get_mut(1)")]
#[case("data.update({3: 4}.unwrap()).unwrap()")]
#[case("data.pop(1)")]
#[case("data.clear()")]
#[case("drop(data)")]
fn bound_view_prevents_mutation_or_move(#[case] mutation: &str) {
    let source = format!(
        "mut data = {{1: 2}}.unwrap()\nkeys = data.keys()\n{mutation}\nprint(len(keys)).unwrap()"
    );
    let error = support::check_source(&source).unwrap_err().to_string();
    assert!(error.contains("borrow"), "{error}");
}

#[rstest]
#[case(
    "data = {1: 2}.unwrap()\nitems = [data.keys()].unwrap()",
    "cannot be stored"
)]
#[case("data = {1: 2}.unwrap()\nitems = (data.keys(), 1)", "cannot be stored")]
#[case("class Bad:\n    keys: KeyView[i64]", "cannot be stored")]
#[case("def bad(keys: KeyView[i64]) -> ():\n    pass", "local-only")]
#[case(
    "def bad(data: &dict[i64, i64]) -> KeyView[i64]:\n    data.keys()",
    "local-only"
)]
#[case(
    "keys = {1: 2}.unwrap().keys()\nprint(len(keys)).unwrap()",
    "temporary"
)]
#[case(
    "data = {1: 2}.unwrap()\nview = data.keys()\nreference = &view\ndrop(view)\nprint(len(reference)).unwrap()",
    "owned value"
)]
#[case("data = {1: 2}.unwrap()\nprint(data.keys()).unwrap()", "keys_snapshot")]
#[case(
    "data = {1: 2}.unwrap()\nprint(str.repr(data.keys()).unwrap()).unwrap()",
    "keys_snapshot"
)]
#[case(
    "data = {1: 2}.unwrap()\nview = data.keys()\nf = def [view]() -> i64:\n    len(view)",
    "cannot be captured"
)]
#[case(
    "data = {1: 2}.unwrap()\nview = data.keys()\nf = def [&view]() -> i64:\n    len(view)",
    "cannot be captured"
)]
#[case(
    "data = {1: 2}.unwrap()\nview = data.keys()\ng = (len(view) for n in range(1))",
    "generator expressions require shared borrows or owned inputs"
)]
#[case(
    "data = {1: 2}.unwrap()\nview = data.keys()\nwith spawn(def [view]() -> i64: len(view)).unwrap() as task:\n    print(task.join()).unwrap()",
    "cannot be captured"
)]
#[case(
    "def identity[T](x: T) -> T:\n    x\ndata = {1: 2}.unwrap()\nview = identity(data.keys())",
    "local-only"
)]
#[case(
    "mut data = {1: 2}.unwrap()\nview = data.keys()\nalias = view\ndata.insert(1, 3).unwrap()\nprint(len(alias)).unwrap()",
    "borrow"
)]
#[case("data = {1: 2}.unwrap()\nview = Some(data.keys())", "references")]
#[case(
    "def old(data: &dict[i64, i64]) -> Result[list[i64], AllocError]:\n    data.keys()?",
    "keys_snapshot"
)]
fn views_cannot_escape_or_be_materialised_implicitly(#[case] source: &str, #[case] expected: &str) {
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(error.contains(expected), "{error}");
}

#[rstest]
#[case(&[], &[])]
#[case(&[], &[1, 2])]
#[case(&[1, 2], &[])]
#[case(&[1, 2], &[2, 1])]
#[case(&[1, 2], &[2, 3])]
#[case(&[1, 2], &[3, 4])]
#[case(&[1], &[1, 2])]
#[case(&[1, 2], &[1])]
fn set_operations_cover_empty_overlap_and_order(#[case] left: &[i64], #[case] right: &[i64]) {
    use std::collections::BTreeSet;
    let a: BTreeSet<_> = left.iter().copied().collect();
    let b: BTreeSet<_> = right.iter().copied().collect();
    let set = |items: &BTreeSet<i64>| {
        if items.is_empty() {
            "set[i64]().unwrap()".to_owned()
        } else {
            format!(
                "{{{}}}.unwrap()",
                items
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    };
    let dict = |items: &[i64]| {
        if items.is_empty() {
            "dict[i64, i64]().unwrap()".to_owned()
        } else {
            format!(
                "{{{}}}.unwrap()",
                items
                    .iter()
                    .map(|n| format!("{n}: {n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    };
    for operand in ["&other", "&mapping.keys()"] {
        let mut source = format!(
            "data = {}\nmapping = {}\nother = {}\nview = data.keys()\n",
            dict(left),
            dict(right),
            set(&b)
        );
        for (method, result) in [
            ("union", a.union(&b).copied().collect()),
            ("intersection", a.intersection(&b).copied().collect()),
            ("difference", a.difference(&b).copied().collect()),
            (
                "symmetric_difference",
                a.symmetric_difference(&b).copied().collect(),
            ),
        ] {
            source.push_str(&format!(
                "print(view.{method}({operand}).unwrap() == {}).unwrap()\n",
                set(&result)
            ));
        }
        source.push_str(&format!("print(view.issubset({operand}) == {}).unwrap()\nprint(view.issuperset({operand}) == {}).unwrap()\nprint(view.isdisjoint({operand}) == {}).unwrap()\nprint(view.to_set().unwrap() == {}).unwrap()\n",if a.is_subset(&b){"True"}else{"False"},if a.is_superset(&b){"True"}else{"False"},if a.is_disjoint(&b){"True"}else{"False"},set(&a)));
        native(&source, &"True\n".repeat(8));
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn each_algebra_allocation_can_fail_without_changing_either_source() {
    for (method, size) in [
        ("union", 3),
        ("intersection", 1),
        ("difference", 1),
        ("symmetric_difference", 2),
        ("to_set", 2),
    ] {
        for budget in 0..=4 {
            let call = if method == "to_set" {
                "keys.to_set()".to_owned()
            } else {
                format!("keys.{method}(&other.keys())")
            };
            native(
                &format!(
                    r#"
data = {{("l" + "eft").unwrap(): [1].unwrap(), "same": [2].unwrap()}}.unwrap()
other = {{"same": 3, ("r" + "ight").unwrap(): 4}}.unwrap()
keys = data.keys()
print("__test_fail_allocations_after_{budget}__").unwrap()
result = {call}
print("__test_restore_allocations__").unwrap()
match result:
    case Ok(values):
        print(len(values)).unwrap()
    case Err(error):
        print(str.repr(error).unwrap()).unwrap()
print(data).unwrap()
print(other).unwrap()
print(len(keys.to_set().unwrap())).unwrap()
"#
                ),
                &format!(
                    "{}\n{{\"left\": [1], \"same\": [2]}}\n{{\"same\": 3, \"right\": 4}}\n2",
                    if budget < 4 {
                        "AllocError.OutOfMemory".to_owned()
                    } else {
                        size.to_string()
                    }
                ),
            );
        }
    }
}

#[test]
fn values_and_items_are_reusable_measurable_local_views() {
    native(
        r#"def count_result(n: i64, item: Result[i64, OverflowError[i64]]) -> Result[i64, OverflowError[i64]]:
    drop(item?)
    Ok(n + 1)

def main() -> Result[(), OverflowError[i64]]:
    data = {1: [10].unwrap(), 2: [20, 21].unwrap()}.unwrap()
    values = data.values()
    alias = values
    reference = &alias
    items = data.items()
    print(len(values), len(items), len(data.values()), len(data.items())).unwrap()
    for value in values:
        print(value).unwrap()
    for key, value in &items:
        print(*key, value).unwrap()
    print(iter(values).map(def(v: &list[i64]) -> i64: len(v)).try_fold(0, def(a: i64, b: i64) -> Result[i64, OverflowError[i64]]: Ok(a + b))?).unwrap()
    print(iter(&items).map(def(k: &i64, v: &list[i64]) -> Result[i64, OverflowError[i64]]: Ok(*k + len(v))).try_fold(0, count_result)?).unwrap()
    for value in reference:
        print(len(value)).unwrap()
    Ok(())
"#,
        "2 2 2 2\n[10]\n[20, 21]\n1 [10]\n2 [20, 21]\n3\n2\n1\n2",
    );
}

#[test]
fn set_methods_accept_dictionary_key_views_in_both_orders() {
    native(
        r#"
data = {1: 10, 2: 20}.unwrap()
keys = data.keys()
set = {2, 3}.unwrap()
print(set.union(&keys).unwrap() == {1, 2, 3}.unwrap()).unwrap()
print(set.intersection(&keys).unwrap() == {2}.unwrap()).unwrap()
print(set.difference(&keys).unwrap() == {3}.unwrap()).unwrap()
print(set.symmetric_difference(&keys).unwrap() == {1, 3}.unwrap()).unwrap()
print(set.issubset(&keys), set.issuperset(&keys), set.isdisjoint(&keys)).unwrap()
"#,
        "True\nTrue\nTrue\nTrue\nFalse False False",
    );
}

#[rstest]
#[case("values")]
#[case("items")]
fn bound_dictionary_projection_protects_owner(#[case] projection: &str) {
    let source = format!(
        "mut data = {{1: 2}}.unwrap()\nview = data.{projection}()\ndata.insert(2, 3).unwrap()\nprint(len(view)).unwrap()"
    );
    let error = support::check_source(&source).unwrap_err().to_string();
    assert!(error.contains("borrow"), "{error}");
}

#[rstest]
#[case("values")]
#[case("items")]
#[case("keys")]
fn dictionary_projections_are_local_borrows(#[case] projection: &str) {
    for (body, expected) in [
        (
            format!("view = {{1: 2}}.unwrap().{projection}()\nprint(len(view)).unwrap()"),
            "temporary",
        ),
        (
            format!(
                "data = {{1: 2}}.unwrap()\nview = data.{projection}()\nbox = Box(view).unwrap()"
            ),
            "cannot be stored",
        ),
        (
            format!(
                "data = {{1: 2}}.unwrap()\nview = data.{projection}()\nf = def [view]() -> i64:\n    len(view)"
            ),
            "cannot be captured",
        ),
        (
            format!("data = {{1: 2}}.unwrap()\nview = data.{projection}()\ndrop(view)"),
            "owned value",
        ),
    ] {
        let error = support::check_source(&body).unwrap_err().to_string();
        assert!(error.contains(expected), "{body}: {error}");
    }
}

#[test]
fn set_filter_mutations_accept_dictionary_key_views() {
    native(
        r#"
data = {1: [2].unwrap(), 2: [3].unwrap()}.unwrap()
keys = data.keys()
mut a = {2, 3}.unwrap()
a.intersection_update(keys)
print(a == {2}.unwrap()).unwrap()
mut b = {2, 3}.unwrap()
b.difference_update(&keys)
print(b == {3}.unwrap()).unwrap()
"#,
        "True\nTrue",
    );
}

#[rstest]
#[case("values", "value")]
#[case("items", "key, value")]
fn reversed_dictionary_projections_are_rejected_for_every_local_form(
    #[case] projection: &str,
    #[case] bindings: &str,
) {
    for source in [
        "view",
        "alias",
        "reference",
        "&alias",
        "(&reference)",
        "data.PROJECTION()",
    ] {
        let source = source.replace("PROJECTION", projection);
        let program = format!(
            "data = {{1: 10, 2: 20, 3: 30}}.unwrap()\nview = data.{projection}()\nalias = view\nreference = &alias\nfor {bindings} in reversed({source}):\n    pass"
        );
        let error = support::check_source(&program).unwrap_err().to_string();
        assert!(error.contains("reversed requires"), "{program}: {error}");
    }
}

#[test]
fn explicitly_shared_item_receivers_create_reusable_views() {
    native(
        r#"def count_result(n: i64, item: Result[i64, OverflowError[i64]]) -> Result[i64, OverflowError[i64]]:
    drop(item?)
    Ok(n + 1)

def main() -> Result[(), OverflowError[i64]]:
    data = {1: 10, 2: 20}.unwrap()
    view = (&data).items()
    alias = view
    reference = &alias
    print(len((&data).items()), len(view), len(reference)).unwrap()
    for key, value in view:
        print(*key, *value).unwrap()
    for key, value in reference:
        print(*key, *value).unwrap()
    print(iter(&alias).map(def(k: &i64, v: &i64) -> Result[i64, OverflowError[i64]]: Ok(*k + *v)).try_fold(0, count_result)?).unwrap()
    boxed = Box(data).unwrap()
    boxed_view = (&boxed).items()
    print(len(boxed_view), len((&boxed).values())).unwrap()
    Ok(())
"#,
        "2 2 2\n1 10\n2 20\n1 10\n2 20\n2\n2 2",
    );
}

#[test]
fn explicit_mutable_values_cannot_bind_as_a_reusable_view() {
    let error = support::check_source(
        "mut data = {1: 10}.unwrap()\nview = (&mut data).values()\nprint(len(view)).unwrap()",
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("mutable dictionary projections are immediate iteration sources"),
        "{error}"
    );
    let error = support::check_source(
        "mut data = {1: 10}.unwrap()\nview = (&mut data).items()\nprint(len(view)).unwrap()",
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("mutable dictionary projections are immediate iteration sources"),
        "{error}"
    );
}

#[test]
fn shared_receivers_preserve_inherent_projection_named_methods() {
    native(
        r#"
class Custom:
    def items(self) -> i64:
        7
    def values(self) -> i64:
        8
@copy
enum Choice:
    One
    def items(self) -> i64:
        9
    def values(self) -> i64:
        10
custom = Custom()
choice = Choice.One
print((&custom).items(), (&custom).values()).unwrap()
print((&choice).items(), (&choice).values()).unwrap()
"#,
        "7 8\n9 10",
    );
}
