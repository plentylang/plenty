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
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

fn reject(source: &str, message: &str) {
    let directory = tempfile::tempdir().unwrap();
    let error = support::compile_source_to_executable(source, &directory.path().join("program"))
        .unwrap_err()
        .to_string();
    assert!(error.contains(message), "expected {message}, got {error}");
}

const MANAGER: &str = r#"
class Resource:
    name: str
    def __del__(self) -> ():
        print(self.name).unwrap()
class Manager:
    name: str
    def __enter__(self: &mut Manager) -> Resource:
        print(self.name).unwrap()
        Resource("entry dropped")
    def __exit__(self: &mut Manager) -> ():
        print("exit").unwrap()
    def __del__(self) -> ():
        print("manager dropped").unwrap()
"#;

const BORROWING_MANAGER: &str = r#"
class Counter:
    count: i64
    def __enter__(self: &mut Counter) -> &mut Counter:
        &mut self
    def __exit__(self: &mut Counter) -> ():
        print(self.count).unwrap()
    def __del__(self) -> ():
        print("drop").unwrap()
"#;

#[test]
fn entry_can_return_manager_borrow_for_owned_and_borrowed_contexts() {
    run(
        &format!(
            r#"{BORROWING_MANAGER}
with Counter(1) as counter:
    counter.count = 2
mut original = Counter(3)
with &mut original as counter:
    counter.count = 4
print(original.count).unwrap()
"#
        ),
        "2\ndrop\n4\n4\ndrop\n",
    );
}

#[test]
fn entry_borrow_ends_before_exit_on_propagation_and_loop_exits() {
    run(
        &format!(
            r#"{BORROWING_MANAGER}
def work() -> Option[i64]:
    with Counter(1) as counter:
        counter.count = 8
        n: Option[i64] = Nothing
        return Some(n?)
def main() -> Result[(), OverflowError[i64]]:
    print(work()).unwrap()
    for n in range(2):
        with Counter(n) as counter:
            counter.count = counter.count + 10
            if n == 0:
                continue
            break
    Ok(())
"#
        ),
        "8\ndrop\nOption[i64].Nothing\n10\ndrop\n11\ndrop\n",
    );
}

#[test]
fn manager_reference_cannot_escape_or_overlap_exit() {
    reject(
        &format!(
            r#"{BORROWING_MANAGER}
def bad(unrelated: &mut Counter) -> &mut Counter:
    with Counter(1) as counter:
        return counter
"#
        ),
        "must originate",
    );
    reject(
        &format!(
            r#"{BORROWING_MANAGER}
def bad(original: &mut Counter) -> &mut Counter:
    with &mut original as counter:
        return counter
"#
        ),
        "conflicting borrow",
    );
    reject(
        &format!(
            r#"{BORROWING_MANAGER}
mut original = Counter(1)
with &mut original as counter:
    original.count = 7
    print(counter.count).unwrap()
"#
        ),
        "conflicting borrow",
    );
}

#[test]
fn multiple_managers_enter_left_to_right_and_share_prior_bindings() {
    run(
        &format!(
            r#"{MANAGER}
with Manager("first") as first, Manager(first.name) as second:
    print("body").unwrap()
"#
        ),
        "first\nentry dropped\nbody\nentry dropped\nexit\nmanager dropped\nentry dropped\nexit\nmanager dropped\n",
    );
}

#[test]
fn later_acquisition_failure_exits_only_entered_managers() {
    run(
        &format!(
            r#"{MANAGER}
def acquire() -> Option[Manager]:
    Nothing
def work() -> Option[i64]:
    with Manager("first") as first, acquire()? as second:
        print("unreachable").unwrap()
    Some(1)
print(work()).unwrap()
"#
        ),
        "first\nentry dropped\nexit\nmanager dropped\nOption[i64].Nothing\n",
    );
}

#[test]
fn propagated_element_and_filter_errors_drop_partial_collections_before_exit() {
    // All these bodies create one row, then leave while evaluating the next.
    // The row must drop before earlier locals, the entry and the manager.
    for build in [
        "mut rows = list[Resource]()?\n        for i in range(2):\n            rows.append(item(i)?)?",
        "rows = [item(0)?, item(1)?]?",
        "rows = {0: item(0)?, 1: item(1)?}?",
        "rows = [item(i)? for i in range(2)]?",
        "rows = [Resource(\"row\") for i in range(2) if keep(i)?]?",
        "rows = {i: item(i)? for i in range(2)}?",
        "rows = [item(i)? for i in range(2) for j in range(1)]?",
    ] {
        run(
            &format!(
                r#"{MANAGER}
def keep(i: i64) -> Result[bool, AllocError]:
    if i == 1:
        return Err(AllocError.CapacityOverflow)
    Ok(True)

def item(i: i64) -> Result[Resource, AllocError]:
    keep(i)?
    Ok(Resource("row"))

def work() -> Result[i64, AllocError]:
    with Manager("enter") as token:
        before = Resource("before")
        {build}
        return Ok(len(rows))

print(work().is_err()).unwrap()
"#
            ),
            "enter\nrow\nbefore\nentry dropped\nexit\nmanager dropped\nTrue\n",
        );
    }
}

#[test]
fn a_comprehension_unwinds_its_frame_before_partial_rows_with_and_without_a_manager() {
    for build in [
        r#"[row(i)? for i in source(Resource("frame"))]?"#,
        r#"[row(i)? for i in source(Resource("frame")) for j in range(1)]?"#,
    ] {
        run(
            &format!(
                r#"{MANAGER}
def source(frame: Resource) -> Generator[i64]:
    print("resume", frame.name).unwrap()
    yield 0
    yield 1

def row(i: i64) -> Result[Resource, AllocError]:
    if i == 1:
        return Err(AllocError.CapacityOverflow)
    Ok(Resource("row"))

def plain() -> Result[i64, AllocError]:
    rows = {build}
    Ok(len(rows))

def wrapped() -> Result[i64, AllocError]:
    with Manager("enter") as token:
        rows = {build}
        return Ok(len(rows))

print(plain().is_err()).unwrap()
print(wrapped().is_err()).unwrap()
"#
            ),
            "resume frame\nframe\nrow\nTrue\nenter\nresume frame\nframe\nrow\nentry dropped\nexit\nmanager dropped\nTrue\n",
        );
    }
}

#[test]
fn scope_cleanup_and_owned_entry() {
    run(
        &format!(
            r#"{MANAGER}
with Manager("enter") as resource:
    local = Resource("body dropped")
    print(resource.name).unwrap()
print("after").unwrap()
"#
        ),
        "enter\nentry dropped\nbody dropped\nentry dropped\nexit\nmanager dropped\nafter\n",
    );
}

#[test]
fn borrowed_manager_survives_scope_and_retains_mutations() {
    run(
        r#"
class Counter:
    count: i64
    # Only Counter(0) below, with exactly two unchanged scopes:
    # 0 -> 1 -> 11 -> 12 -> 22. Both hook additions fit i64.
    def __enter__(self: &mut Counter) -> i64:
        unchecked:
            self.count = self.count + 1
        self.count
    def __exit__(self: &mut Counter) -> ():
        unchecked:
            self.count = self.count + 10
    def __del__(self) -> ():
        print(self.count).unwrap()
def use(counter: &mut Counter) -> ():
    with &mut counter as n:
        print(n).unwrap()
mut counter = Counter(0)
use(&mut counter)
with &mut counter as n:
    print(n).unwrap()
print(counter.count).unwrap()
"#,
        "1\n12\n22\n22\n",
    );
}

#[test]
fn borrowed_manager_is_exclusive_until_exit_on_every_path() {
    reject(
        &format!(
            "{MANAGER}\nmut m = Manager(\"x\")\nwith &mut m as r:\n    print(m.name).unwrap()\n"
        ),
        "conflicting borrow",
    );
    reject(
        &format!("{MANAGER}\nmut m = Manager(\"x\")\nwith &mut m as r:\n    drop(m)\n"),
        "moved binding",
    );
    reject(
        &format!("{MANAGER}\nmut m = Manager(\"x\")\nwith &m as r:\n    pass\n"),
        "explicit &mut",
    );
    run(
        &format!(
            r#"{MANAGER}
def use(m: &mut Manager) -> Option[i64]:
    with &mut m as r:
        n: Option[i64] = Nothing
        return Some(n?)
mut m = Manager("enter")
print(use(&mut m)).unwrap()
print(m.name).unwrap()
"#
        ),
        "enter\nentry dropped\nexit\nOption[i64].Nothing\nenter\nmanager dropped\n",
    );
}

#[test]
fn early_return_preserves_value_and_cleanup_order() {
    run(
        &format!(
            r#"{MANAGER}
def obtain() -> Resource:
    with Manager("enter") as resource:
        return resource
r = obtain()
print("returned").unwrap()
"#
        ),
        "enter\nexit\nmanager dropped\nreturned\nentry dropped\n",
    );
}

#[test]
fn propagation_cleans_nested_contexts_and_pending_operands() {
    run(
        &format!(
            r#"{MANAGER}
def fail() -> Result[i64, i64]:
    Err(9)
def work() -> Result[i64, i64]:
    with Manager("outer") as a:
        with Manager("inner") as b:
            value = fail()?
    Ok(1)
print(str.repr(work()).unwrap()).unwrap()
"#
        ),
        "outer\ninner\nentry dropped\nexit\nmanager dropped\nentry dropped\nexit\nmanager dropped\nResult[i64, i64].Err(9)\n",
    );
}

#[test]
fn loop_exits_cleanup_once_and_inner_loop_keeps_manager() {
    run(
        &format!(
            r#"{MANAGER}
for n in range(2):
    with Manager("enter") as r:
        if n == 0:
            continue
        while True:
            break
        break
"#
        ),
        "enter\nentry dropped\nexit\nmanager dropped\nenter\nentry dropped\nexit\nmanager dropped\n",
    );
}

#[test]
fn unit_entry_and_missing_as() {
    run(
        r#"
class Manager:
    def __enter__(self: &mut Manager) -> ():
        print("enter").unwrap()
    def __exit__(self: &mut Manager) -> ():
        print("exit").unwrap()
with Manager():
    print("body").unwrap()
"#,
        "enter\nbody\nexit\n",
    );
    run(
        &format!("{MANAGER}\nwith Manager(\"enter\"):\n    print(\"body\").unwrap()\n"),
        "enter\nentry dropped\nbody\nexit\nmanager dropped\n",
    );
}

#[test]
fn invalid_contexts_are_rejected() {
    reject("with 1:\n    pass\n", "with requires an owned class");
    reject(
        "class Empty:\n    value: i64\nwith Empty(1):\n    pass\n",
        "requires __enter__",
    );
    reject(
        &format!("{MANAGER}\nwith Manager(\"x\") as r:\n    pass\nprint(r).unwrap()\n"),
        "unknown binding",
    );
    reject(
        &format!(
            "{MANAGER}\ndef gen() -> Generator[i64]:\n    with Manager(\"x\"):\n        yield 1\n"
        ),
        "yield inside with",
    );
    reject(
        "class Bad:\n    def __enter__(self) -> ():\n        pass\n    def __exit__(self: &mut Bad) -> ():\n        pass\nwith Bad():\n    pass\n",
        "__enter__ requires only self: &mut",
    );
}

#[test]
fn borrowed_field_context_permits_sibling_access() {
    run(
        &format!(
            r#"{MANAGER}
class Pair:
    left: Manager
    right: i64
mut pair = Pair(Manager("enter"), 1)
with &mut pair.left as value:
    pair.right = 2
    print(pair.right).unwrap()
print(pair.right).unwrap()
"#
        ),
        "enter\n2\nentry dropped\nexit\n2\nmanager dropped\n",
    );
}

#[test]
fn with_values_move_owned_results_after_nested_cleanup() {
    run(
        &format!(
            r#"{MANAGER}
def take() -> Resource:
    return with Manager("return") as entry:
        entry
def tail() -> str:
    with Manager("tail"):
        "tail value"
def main() -> ():
    value = with Manager("outer"), Manager("inner") as entry:
        local = Resource("body local")
        entry
    print("outside", value.name).unwrap()
    drop(value)
    drop(take())
    print(tail()).unwrap()
"#
        ),
        "outer\nentry dropped\ninner\nbody local\nexit\nmanager dropped\nexit\nmanager dropped\noutside entry dropped\nentry dropped\nreturn\nexit\nmanager dropped\nentry dropped\ntail\nentry dropped\nexit\nmanager dropped\ntail value\n",
    );
}

#[test]
fn with_value_preserves_context_and_early_exits() {
    run(
        &format!(
            r#"{BORROWING_MANAGER}
def maybe(flag: bool) -> Option[i64]:
    result: Option[i64] = with Counter(3) as counter:
        if flag:
            return Some(counter.count)
        Nothing
    result
def main() -> ():
    for i in range(3):
        value = with Counter(i) as counter:
            if i == 0:
                continue
            if i == 2:
                break
            counter.count
        print("got", value).unwrap()
    print(maybe(True), maybe(False)).unwrap()
"#
        ),
        "0\ndrop\n1\ndrop\ngot 1\n2\ndrop\n3\ndrop\n3\ndrop\nOption[i64].Some(3) Option[i64].Nothing\n",
    );
}

#[test]
fn with_value_cannot_carry_the_manager_loan_past_exit() {
    for manager in ["Counter(1)", "&mut original"] {
        reject(
            &format!(
                "{BORROWING_MANAGER}\nmut original = Counter(0)\nescaped = with {manager} as counter:\n    counter\nprint(escaped.count).unwrap()\n"
            ),
            "borrow",
        );
    }
    for local in ["\"body\"", "2"] {
        reject(
            &format!(
                "{MANAGER}\nescaped = with Manager(\"scope\"):\n    local = {local}\n    &local\nprint(*escaped).unwrap()\n"
            ),
            "holds the value of this `with` block",
        );
    }
    run(
        &format!(
            "{BORROWING_MANAGER}\nouter = 2\nescaped = with Counter(1):\n    &outer\nprint(*escaped).unwrap()\n"
        ),
        "1\ndrop\n2\n",
    );
    reject(
        &format!(
            "{MANAGER}\ndef bad() -> i64:\n    x = with Manager(\"x\"):\n        return 2\n    x\n"
        ),
        "every path through this `with` exits",
    );
}

#[test]
fn with_value_cannot_keep_a_sender_across_the_join_of_its_receiver() {
    reject(
        r#"def start(sender: Sender[i64], receiver: Receiver[i64]) -> ():
    consumer = def once [receiver]() -> Result[i64, RecvError]:
        receiver.recv()
    kept = with spawn(consumer).unwrap():
        sender
    drop(kept)
def main() -> ():
    sender, receiver = channel[i64](1).unwrap()
    start(sender, receiver)
"#,
        "the expression being evaluated still holds `Sender[i64]`",
    );
}

#[test]
fn with_lock_can_produce_owned_data_but_the_guarded_borrow_ends_at_unlock() {
    let source = "from std.sync import Mutex\ndef main() -> ():\n    mutex = Mutex(2)\n    value = with mutex.lock() as held:\n        *held\n    print(value).unwrap()\n";
    run(source, "2\n");
    reject(
        &source
            .replace("        *held", "        held")
            .replace("print(value)", "print(*value)"),
        "cannot unlock",
    );
}

#[test]
fn nested_with_results_borrow_their_underlying_owners() {
    let source = r#"
class Scope:
    def __enter__(self: &mut Scope) -> ():
        pass
    def __exit__(self: &mut Scope) -> ():
        pass
def choose(flag: bool, a: &i64, b: &i64) -> i64:
    selected = with Scope():
        inner = with Scope():
            a if flag else b
        wrapped: Option[&i64] = Some(inner)
        wrapped.unwrap_or(a)
    *selected
def main() -> ():
    a = 1
    b = 2
    print(choose(True, &a, &b), choose(False, &a, &b)).unwrap()
"#;
    run(source, "1 2\n");
    reject(
        &source.replace(
            "a if flag else b",
            "local = 3\n            a if flag else &local",
        ),
        "borrow",
    );
}

#[test]
fn ending_a_borrowing_suite_allows_uninitialized_or_moved_body_locals() {
    run(
        r#"
from std.sync import Mutex
class Item:
    value: i64
def choose(flag: bool, outer: &i64) -> i64:
    lock = Mutex(2)
    result = with lock.lock():
        if flag:
            item = Item(8)
            field = &item.value
            print(*field).unwrap()
            drop(item)
        outer
    *result
def main() -> ():
    x = 7
    print(choose(False, &x), choose(True, &x)).unwrap()
"#,
        "8\n7 7\n",
    );
}

#[test]
fn intrinsic_manager_cleanup_allows_a_reference_to_an_outer_owner() {
    run(
        r#"
from std.sync import CancellationToken, Mutex
from std.concurrent import ThreadPoolExecutor
def worker() -> ():
    pass
def main() -> ():
    x = 7
    mutex = Mutex(2)
    guarded = with mutex.lock() as held:
        print(*held).unwrap()
        &x
    stop = CancellationToken().unwrap()
    sender, receiver = channel[i64](1).unwrap()
    wrapped: Result[&i64, IoError] = with ThreadPoolExecutor(1, 1).unwrap(), spawn(worker).unwrap(), stop.cancel_on_exit(), sender, receiver:
        Ok(guarded)
    print(*wrapped.unwrap(), stop.is_cancelled()).unwrap()
"#,
        "2\n7 True\n",
    );
}

#[test]
fn with_entry_tracks_a_borrow_in_a_success_payload() {
    for (ty, entry) in [("Option[&i64]", "Some"), ("Result[&i64, IoError]", "Ok")] {
        let source = format!(
            r#"
class Manager:
    n: i64
    def __enter__(self: &mut Manager) -> {ty}:
        {entry}(&self.n)
    def __exit__(self: &mut Manager) -> ():
        pass
def main() -> ():
    number = with Manager(9) as payload:
        *payload.unwrap()
    print(number).unwrap()
"#
        );
        run(&source, "9\n");
        reject(
            &source
                .replace("*payload.unwrap()", "payload")
                .replace("print(number)", "print(*number.unwrap())"),
            "borrow",
        );
    }
}

#[test]
fn a_joined_return_keeps_the_manager_borrow_live_through_exit() {
    for form in ["return with", "with"] {
        let body = format!(
            "{BORROWING_MANAGER}\ndef take(owner: &mut Counter, flag: bool) -> &Counter:\n    {form} &mut owner as counter:\n        &counter if flag else &counter\n"
        );
        reject(&body, "cannot modify `owner` while it is borrowed");
    }
}

#[test]
fn returning_a_generator_from_with_checks_every_underlying_owner() {
    let source = r#"
from std.sync import Mutex
def read_both(a: &i64, b: &i64) -> Generator[i64]:
    yield *a
    yield *b
def choose(a: &i64, b: &i64, flag: bool) -> Generator[i64]:
    lock = Mutex(0)
    frame = with lock.lock():
        read_both(a, b) if flag else read_both(b, a)
    frame
def main() -> ():
    a = 1
    b = 2
    for value in choose(&a, &b, False):
        print(value).unwrap()
"#;
    run(source, "2\n1\n");
    reject(
        &source
            .replace("else read_both(b, a)", "else read_both(b, &local)")
            .replace("    frame = with", "    local = 3\n    frame = with"),
        "a returned generator may borrow only through",
    );
}

#[test]
fn returning_a_frame_checks_values_assigned_on_later_iterations() {
    let source = r#"
from std.sync import Mutex
def read(n: Option[&i64]) -> Generator[i64]:
    match n:
        case Some(value):
            yield *value
        case Nothing:
            pass
def choose(outer: &i64) -> Generator[i64]:
    local = 3
    lock = Mutex(2)
    mut held: Option[&i64] = Nothing
    for i in range(2):
        if held.is_some():
            return with lock.lock():
                read(held)
        held = Some(outer)
    read(Some(outer))
def main() -> ():
    n = 7
    for value in choose(&n):
        print(value).unwrap()
"#;
    run(source, "7\n");
    reject(
        &source.replace("held = Some(outer)", "held = Some(&local)"),
        "a returned generator may borrow only through",
    );
}
