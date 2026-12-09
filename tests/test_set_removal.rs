//! Set removal reports membership changes, or transfers a removed member,
//! without allocating.
mod support;
use rstest::rstest;
use support::assert_visible_stdout as native;

#[test]
fn discard_reports_changes_for_zero_false_and_sized_integer_keys() {
    native(
        r#"
mut numbers = {0u8, 1u8, 255u8}.unwrap()
print(numbers.discard(0u8)).unwrap()
print(numbers.discard(0u8)).unwrap()
print(1u8 in numbers).unwrap()
print(numbers.discard(255u8)).unwrap()
print(numbers.discard(1u8)).unwrap()
print(len(numbers)).unwrap()
mut flags = {False, True}.unwrap()
print(flags.discard(False)).unwrap()
print(flags.discard(False)).unwrap()
print(True in flags).unwrap()
mut empty = set[i64]().unwrap()
print(empty.discard(42)).unwrap()
"#,
        "True\nFalse\nTrue\nTrue\nTrue\n0\nTrue\nFalse\nTrue\nFalse",
    );
}

#[test]
fn discard_matches_string_contents_and_preserves_argument_owners() {
    native(
        r#"
mut names = {("é\0" + "🙂").unwrap(), "other"}.unwrap()
key = ("é" + "\0🙂").unwrap()
print(names.discard(key)).unwrap()
print(names.discard(key)).unwrap()
print(key == "é\0🙂").unwrap()
print("other" in names).unwrap()
print(len(names)).unwrap()
names.add(key).unwrap()
print(key in names).unwrap()
"#,
        "True\nFalse\nTrue\nTrue\n1\nTrue",
    );
}

#[test]
fn borrowed_fields_and_values_and_argument_effects_are_supported() {
    native(
        r#"
class Storage:
    values: set[i64]
def remove(values: &mut set[i64], value: &i64) -> bool:
    values.discard(value)
def value(values: &mut set[i64]) -> i64:
    print("value").unwrap()
    values.add(42).unwrap()
    42
class Custom:
    def discard(self, n: i64) -> i64:
        n
def main() -> Result[(), OverflowError[i64]]:
    mut storage = Storage({1, 2}.unwrap())
    print(storage.values.discard(value(&mut storage.values))).unwrap()
    key = 1
    print(remove(&mut storage.values, &key)).unwrap()
    print(key).unwrap()
    print(storage.values.discard(len(storage.values) + 1)).unwrap()
    print(len(storage.values)).unwrap()
    print(Custom().discard(7)).unwrap()
    Ok(())
"#,
        "value\nTrue\nTrue\n1\nTrue\n0\n7",
    );
}

#[test]
fn repeated_discard_and_reinsertion_preserve_probe_chains() {
    native(
        r#"
def main() -> Result[(), ZeroDivisionError]:
    mut values = {n for n in range(100)}.unwrap()
    mut valid = True
    for n in range(0, 100, 2):
        valid = values.discard(n) and valid
        valid = not values.discard(n) and valid
    for n in range(100):
        valid = valid and (n in values) == (n % 2 == 1)
    print(valid).unwrap()
    print(len(values)).unwrap()
    for n in range(0, 100, 2):
        values.add(n).unwrap()
    print(len(values)).unwrap()
    for n in range(100):
        valid = values.discard(n) and valid
    print(valid).unwrap()
    print(len(values)).unwrap()
    Ok(())
"#,
        "True\n50\n100\nTrue\n0",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn discard_and_reinsertion_use_no_allocation() {
    native(
        r#"
mut names = {("A" + "da").unwrap(), "Bea"}.unwrap()
key = ("Ad" + "a").unwrap()
print("__test_fail_allocations_after_0__").unwrap()
print("__test_begin_no_allocations__").unwrap()
removed = names.discard(key)
missing = names.discard(key)
names.add(key).unwrap()
present = key in names
print("__test_restore_allocations__").unwrap()
print("__test_end_no_allocations__").unwrap()
print(removed).unwrap()
print(missing).unwrap()
print(present).unwrap()
print(len(names)).unwrap()
print(key).unwrap()
"#,
        "True\nFalse\nTrue\n2\nAda",
    );
}

#[test]
fn argument_error_propagates_before_mutation() {
    native(
        r#"
def key() -> Option[i64]:
    Nothing
def remove(values: &mut set[i64]) -> Option[bool]:
    Some(values.discard(key()?))
mut values = {1}.unwrap()
print(remove(&mut values)).unwrap()
print(1 in values).unwrap()
"#,
        "Option[bool].Nothing\nTrue",
    );
}

#[rstest]
#[case("values = {1}.unwrap()\nvalues.discard(1)", "mutable")]
#[case(
    "mut values = {1}.unwrap()\nvalues.discard()",
    "discard requires one value argument"
)]
#[case(
    "mut values = {1}.unwrap()\nvalues.discard(1, 2)",
    "discard requires one value argument"
)]
#[case(
    "mut values = {1u8}.unwrap()\nvalue = 1\nvalues.discard(value)",
    "expected u8"
)]
#[case("mut values = {1}.unwrap()\nvalues.discard(\"one\")", "expected i64")]
#[case("{1}.unwrap().discard(1)", "discard requires a mutable set")]
#[case(
    "mut values = [1].unwrap()\nvalues.discard(1)",
    "discard requires a mutable set"
)]
#[case(
    "mut values = {1: 2}.unwrap()\nvalues.discard(1)",
    "discard requires a mutable set"
)]
#[case(
    "mut values = {1}.unwrap()\nloan = &values\nvalues.discard(1)\nprint(loan).unwrap()",
    "borrow"
)]
fn rejects_invalid_discard(#[case] source: &str, #[case] expected: &str) {
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(error.contains(expected), "{error}");
}

#[test]
fn pop_transfers_members_until_empty() {
    native(
        r#"
mut names = {("A" + "da").unwrap(), "Bea", "Cy"}.unwrap()
mut popped = set[str]().unwrap()
while Some(name) = names.pop():
    popped.add(name).unwrap()
print(len(names), names.pop()).unwrap()
print(len(popped), "Ada" in popped, "Bea" in popped, "Cy" in popped).unwrap()
names.add("Dee").unwrap()
print(names).unwrap()
mut empty = set[i64]().unwrap()
print(empty.pop()).unwrap()
"#,
        "0 Option[str].Nothing\n3 True True True\n{\"Dee\"}\nOption[i64].Nothing",
    );
}

#[test]
fn pop_drains_enum_bitsets_and_borrowed_fields() {
    native(
        r#"
enum Color:
    Red
    Green
    Blue
class Storage:
    values: set[i64]
def take(values: &mut set[i64]) -> Option[i64]:
    values.pop()
mut colors = {Color.Red, Color.Blue}.unwrap()
mut seen = set[Color]().unwrap()
while Some(color) = colors.pop():
    seen.add(color).unwrap()
print(len(colors), Color.Red in seen, Color.Blue in seen, Color.Green in seen).unwrap()
mut storage = Storage({7}.unwrap())
print(storage.values.pop()).unwrap()
storage.values.add(8).unwrap()
print(take(&mut storage.values), len(storage.values)).unwrap()
"#,
        "0 True True False\nOption[i64].Some(7)\nOption[i64].Some(8) 0",
    );
}

#[test]
fn pop_preserves_probe_chains_of_remaining_members() {
    // Removal shifts later members of the popped key's probe cluster; every
    // remaining member must stay reachable after each pop.
    native(
        r#"
mut words = set[str]().unwrap()
for i in range(2000):
    words.add(f"w{i}".unwrap()).unwrap()
mut valid = True
for _ in range(1500):
    match words.pop():
        case Some(word):
            valid = word not in words and valid
        case Nothing:
            valid = False
mut found = set[i64]().unwrap()
for i in range(2000):
    if f"w{i}".unwrap() in words:
        found.add(i).unwrap()
print(valid, len(words), len(found)).unwrap()
for i in range(2000):
    words.add(f"w{i}".unwrap()).unwrap()
print(len(words)).unwrap()
"#,
        "True 500 500\n2000",
    );
}

#[test]
fn pop_moves_cleanup_members_to_the_caller() {
    native(
        r#"
class Key:
    id: i64
    def __del__(self) -> ():
        print("drop", self.id).unwrap()
def main() -> Result[(), OverflowError[i64]]:
    mut keys = {Key(1)}.unwrap()
    match keys.pop():
        case Some(key):
            print("took", key.id).unwrap()
        case Nothing:
            pass
    print(len(keys)).unwrap()
    Ok(())
"#,
        "took 1\ndrop 1\n0",
    );
}

#[test]
fn pop_transfers_tuple_and_record_members_before_slot_reuse() {
    native(
        r#"
class Point:
    x: i64
    y: i64
mut pairs = {(1, "one"), (2, "two")}.unwrap()
first = pairs.pop().unwrap()
pairs.add((3, "three")).unwrap()
print(first, len(pairs), first in pairs).unwrap()
mut points = {Point(1, 2), Point(3, 4)}.unwrap()
taken = points.pop().unwrap()
points.add(Point(5, 6)).unwrap()
print(taken.x, taken.y, len(points), Point(5, 6) in points).unwrap()
"#,
        "(2, \"two\") 2 False\n3 4 2 True",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn pop_and_reinsertion_use_no_allocation() {
    native(
        r#"
mut names = {("A" + "da").unwrap(), "Bea"}.unwrap()
print("__test_fail_allocations_after_0__").unwrap()
print("__test_begin_no_allocations__").unwrap()
first = names.pop().unwrap()
second = names.pop().unwrap()
missing = names.pop()
names.add(first).unwrap()
print("__test_restore_allocations__").unwrap()
print("__test_end_no_allocations__").unwrap()
print(second == "Ada" or second == "Bea", missing).unwrap()
print(len(names)).unwrap()
"#,
        "True Option[str].Nothing\n1",
    );
}

#[rstest]
#[case("values = {1}.unwrap()\nvalues.pop()", "mutable")]
#[case(
    "mut values = {1}.unwrap()\nvalues.pop(1)",
    "set pop takes no arguments"
)]
#[case("{1}.unwrap().pop()", "requires a mutable list, dictionary, or set")]
#[case(
    "mut values = {1}.unwrap()\nloan = &values\nvalues.pop()\nprint(loan).unwrap()",
    "borrow"
)]
fn rejects_invalid_pop(#[case] source: &str, #[case] expected: &str) {
    let error = support::check_source(source).unwrap_err().to_string();
    assert!(error.contains(expected), "{error}");
}

#[test]
fn string_sets_survive_growth_removal_reinsertion_and_set_operations() {
    // Growth rebuilds the table from stored hash bits and removal shifts
    // references by them (issue #761); every member must stay reachable.
    native(
        r#"
mut words = set[str]().unwrap()
for i in range(3000):
    words.add(f"w{i}".unwrap()).unwrap()
for i in range(0, 3000, 3):
    words.discard(f"w{i}".unwrap())
print(len(words)).unwrap()
for i in range(0, 3000, 6):
    words.add(f"w{i}".unwrap()).unwrap()
mut wrong = set[i64]().unwrap()
for start in [0, 1, 2, 4, 5].unwrap():
    for i in range(start, 3000, 6):
        if f"w{i}".unwrap() not in words:
            wrong.add(i).unwrap()
for i in range(3, 3000, 6):
    if f"w{i}".unwrap() in words:
        wrong.add(i).unwrap()
print(len(words), len(wrong)).unwrap()
evens = {"w0", "w2", "w3", "w4", "w6"}.unwrap()
both = words.intersection(&evens).unwrap()
print(len(both), "w3" in both, "w6" in both).unwrap()
mut copy = copy(words).unwrap()
copy.discard("w1")
print(len(copy), "w1" in copy, "w1" in words).unwrap()
"#,
        "2000\n2500 0\n4 False True\n2499 False True",
    );
}
