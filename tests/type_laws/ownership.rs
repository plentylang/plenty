//! Enumerate legal prefixes and their first illegal transition. A final use
//! of a pending loan keeps it live across the intervening owner operations.

use super::{Expected, Expected::*, check_steps};

#[derive(Clone, Copy)]
enum Action {
    Read,
    Edit,
    Move,
    Reset,
    Share,
    Lend,
    Finish,
}
use Action::*;

#[derive(Clone, Copy)]
enum State {
    Owned,
    Moved,
    Shared,
    Exclusive,
}
use State::*;

fn model(trace: &[Action], in_loop: bool) -> Option<(String, Expected)> {
    let mut source = String::from(
        "class Item:
    n: i64

def take(a: Item) -> ():
    ()

def read(a: &Item) -> ():
    ()

def edit(a: &mut Item) -> ():
    a.n = 1

def probe() -> ():
",
    );
    let indent = if in_loop {
        source.push_str("    for mut x in [Item(0)].unwrap():\n");
        "        "
    } else {
        source.push_str("    mut x = Item(0)\n");
        "    "
    };
    let mut state = Owned;
    let mut loan = 0;
    let mut expected = Accept;
    for action in trace {
        if expected != Accept {
            return None;
        }
        // Model one persistent loan. Read and Edit use transient loans.
        match (state, action) {
            (Shared | Exclusive, Share | Lend) | (Owned | Moved, Finish) => return None,
            (Shared, Read) => (),
            (Shared | Exclusive, Finish) => state = Owned,
            (Shared | Exclusive, _) => expected = Reject("conflicting borrow"),
            (_, Reset) => state = Owned,
            (Moved, _) => expected = Reject("use of moved binding"),
            (Owned, Move) => state = Moved,
            (Owned, Share) => state = Shared,
            (Owned, Lend) => state = Exclusive,
            (Owned, Read | Edit) => (),
        }
        let line = match action {
            Read => "read(&x)".into(),
            Edit => "edit(&mut x)".into(),
            Move => "take(x)".into(),
            Reset => "x = Item(2)".into(),
            Share | Lend => {
                loan += 1;
                let borrow = if matches!(action, Share) {
                    "&"
                } else {
                    "&mut "
                };
                format!("loan{loan} = {borrow}x")
            }
            Finish => format!("read(loan{loan})"),
        };
        source.push_str(&format!("{indent}{line}\n"));
    }
    if matches!(state, Shared | Exclusive) {
        source.push_str(&format!("{indent}read(loan{loan})\n"));
    }
    source.push_str("    ()");
    Some((source, expected))
}

#[test]
fn owner_operations() {
    fn visit(trace: &mut Vec<Action>, limit: usize, in_loop: bool) {
        for action in [Read, Edit, Move, Reset, Share, Lend, Finish] {
            trace.push(action);
            if check_steps(trace, |ops| model(ops, in_loop)) == Some(Accept) && trace.len() < limit
            {
                visit(trace, limit, in_loop);
            }
            trace.pop();
        }
    }
    let limit = match super::sweep() {
        super::Sweep::Standard => 4,
        super::Sweep::Deep => 5,
    };
    visit(&mut vec![], limit, false);
    visit(&mut vec![], limit - 1, true);
}

#[test]
fn shrinking_isolates_a_move_and_its_later_use() {
    // Simulate a checker that accepts every use after move. The model
    // must keep both causal operations, even when removing a loan pair.
    let trace = [Share, Finish, Edit, Move, Read];
    let reduced = super::shrink(&trace, |ops| {
        matches!(model(ops, false), Some((_, Reject("use of moved binding"))))
    });
    assert!(matches!(reduced.as_slice(), [Move, Read]));
}

#[test]
fn generator_sources_stay_shared_until_the_last_dependent_use() {
    // Every frame reads xs. After dropping the frame, only a borrowed
    // item can keep xs live. Joining returns an independent string.
    for (setup, binding) in [
        ("", "a in &xs"),
        ("", "a in &xs[:]"),
        ("", "a in reversed(&xs)"),
        ("", "a in (s for s in &xs)"),
        ("", "a in iter(&xs).generator()"),
        ("ys = [1].unwrap()", "i, a in zip(&ys, &xs)"),
        ("a = &xs[0]", "i in range(1)"),
    ] {
        for (item, borrowed) in [("a", true), ("*a", false)] {
            let prefix = format!(
                r#"def probe() -> ():
    mut xs = ["tea"].unwrap()
    {setup}
    mut g = ({item} for {binding})
"#
            );
            let join = r#"joined = ",".join(g).unwrap()"#;
            let take = "held = next(g)\n    drop(g)";
            for (before, after, live) in [
                ("", join, true),
                (join, "print(joined).unwrap()", false),
                (take, "print(held).unwrap()", borrowed),
                (
                    "held = next(g)\n    drop(g)\n    print(held).unwrap()",
                    "",
                    false,
                ),
            ] {
                for (operation, writes) in [("len(xs)", false), ("xs.clear()", true)] {
                    let expected = if live && writes {
                        Reject("conflicting borrow")
                    } else {
                        Accept
                    };
                    super::check(
                        format!("{prefix}    {before}\n    {operation}\n    {after}\n    ()"),
                        expected,
                    );
                }
            }
        }
    }
}

#[test]
fn loop_binding_mutability_is_independent_of_source_access() {
    let mut forms = vec![("1", "X", "XS")];
    if super::sweep() == super::Sweep::Deep {
        forms.extend([
            ("1", "X", "reversed(XS)"),
            ("1", "i, X", "enumerate(XS)"),
            ("1", "i, X", "zip(range(1), XS)"),
            ("1", "X, i", "zip(XS, range(1))"),
            ("1", "X", "iter(XS).take(1)"),
            ("1", "i, X", "iter(XS).enumerate()"),
            ("(0, (1, 2))", "i, (X, y)", "XS"),
        ]);
    }
    for (item, pattern, iterable) in forms {
        for owner in ["", "mut "] {
            for target in ["", "mut "] {
                for access in ["", "&", "&mut "] {
                    let binding = pattern.replace('X', &format!("{target}x"));
                    let source = iterable.replace("XS", &format!("{access}xs"));
                    let prefix = format!(
                        "def probe() -> ():\n    {owner}xs = [{item}].unwrap()\n    for {binding} in {source}:\n        "
                    );
                    let check = |body: &str, allowed| {
                        let expected = if access == "&mut " && owner.is_empty() {
                            Reject("mutable borrowing requires a mut binding")
                        } else {
                            allowed
                        };
                        super::check(format!("{prefix}{body}"), expected);
                    };
                    check(
                        "x = x",
                        if target.is_empty() {
                            Reject("is immutable")
                        } else {
                            Accept
                        },
                    );
                    if pattern.contains('i') {
                        check("i = 1", Reject("is immutable"));
                    }
                    if owner == "mut " {
                        check(
                            "xs.clear()\n        print(x).unwrap()",
                            if access.is_empty() {
                                Reject("use of moved binding")
                            } else {
                                Reject("conflicting borrow")
                            },
                        );
                    }
                    if !access.is_empty() {
                        check(
                            "*x = 2",
                            if access == "&" {
                                Reject("requires an exclusive reference")
                            } else {
                                Accept
                            },
                        );
                    }
                }
            }
        }
    }
}

/// A borrowed field lends no more access than both it and its holder have.
/// Loans taken through it conflict like loans of a plain reference.
#[test]
fn reference_fields_lend_their_holders_access() {
    const OPERATIONS: [(&str, bool); 9] = [
        ("print(H.context.n).unwrap()", false),
        ("print(H.context.peek()).unwrap()", false),
        ("print(H.context.leaf.v).unwrap()", false),
        ("H.context.set(1)", true),
        ("H.context.set(H.context.n)", true),
        ("H.context.leaf.set(H.k)", true),
        ("H.context.n = 1", true),
        ("H.context.leaf.v = H.context.n", true),
        ("(&mut H.context).set(1)", true),
    ];
    for field in ["&", "&mut "] {
        for (holder, holder_error) in [
            ("bus: &mut Bus", None),
            ("mut bus: Bus", None),
            ("bus: Bus", Some("requires a mut binding")),
            ("bus: &Bus", Some("shared reference as mutable")),
        ] {
            let exclusive = if field == "&" {
                Some("holds a shared reference")
            } else {
                holder_error
            };
            let access = |writes: bool| match exclusive {
                Some(reason) if writes => Reject(reason),
                _ => Accept,
            };
            let check = |body: &str, expected| {
                // Parameters cannot be `mut`; rebind an owned holder instead.
                let (parameter, rebind) = match holder.strip_prefix("mut bus") {
                    Some(ty) => (format!("given{ty}"), "    mut bus = given\n"),
                    None => (holder.to_string(), ""),
                };
                super::check(
                    format!(
                        "class Leaf:
    v: i64
    def set(self: &mut Leaf, v: i64) -> ():
        self.v = v

class Context:
    n: i64
    leaf: Leaf
    def set(self: &mut Context, n: i64) -> ():
        self.n = n
    def peek(self: &Context) -> i64:
        self.n
    def meet(self: &mut Context, bus: &Bus) -> ():
        ()

class Bus:
    context: {field}Context
    k: i64

def probe({parameter}) -> ():
{rebind}{body}    ()"
                    ),
                    expected,
                );
            };
            for (operation, writes) in OPERATIONS {
                let operation = operation.replace('H', "bus");
                check(&format!("    {operation}\n"), access(writes));
                for (loan, exclusive_loan) in [("&", false), ("&mut ", true)] {
                    let expected = match access(exclusive_loan) {
                        Accept if exclusive_loan => Reject("conflicting borrow"),
                        Accept if writes && access(true) == Accept => Reject("conflicting borrow"),
                        Accept => access(writes),
                        refused => refused,
                    };
                    let source = format!(
                        "    loan = {loan}bus.context\n    {operation}\n    print(loan.n).unwrap()\n"
                    );
                    check(&source, expected);
                    // The same loan, ended before the operation.
                    check(
                        &format!(
                            "    loan = {loan}bus.context\n    print(loan.n).unwrap()\n    {operation}\n"
                        ),
                        access(exclusive_loan || writes),
                    );
                }
            }
            // An argument that borrows the holder overlaps the receiver.
            let borrowed = if holder.contains('&') { "bus" } else { "&bus" };
            check(
                &format!("    bus.context.meet({borrowed})\n"),
                match access(true) {
                    Accept => Reject("conflicting borrow"),
                    refused => refused,
                },
            );
        }
    }
}

#[test]
fn shared_view_results_keep_exactly_the_possible_sources_live() {
    for (select, chosen) in [("a", &["a"][..]), ("b", &["a", "b"][..])] {
        for call in [
            "choose(a, key, b)",
            "forward(a, key, b)",
            "choose(b=b, key=key, a=a)",
        ] {
            for op in ["a", "b", "key"] {
                for live in [true, false] {
                    let edit = format!("{op} = \"edited\"");
                    let read = "print(selected).unwrap()";
                    let (first, last) = if live {
                        (edit.as_str(), read)
                    } else {
                        (read, edit.as_str())
                    };
                    let source = format!(
                        r#"def probe() -> ():
    mut a = "one"
    mut b = "two"
    mut key = "left"
    selected = {call}
    {first}
    {last}
    ()

def forward(a: &strview, key: &strview, b: &strview) -> &strview:
    choose(a, key, b)

def choose(a: &strview, key: &strview, b: &strview) -> &strview:
    if key == "left":
        return a
    {select}"#
                    );
                    let expected = if live && chosen.contains(&op) {
                        Reject("conflicting borrow")
                    } else {
                        Accept
                    };
                    super::check(source, expected);
                }
            }
        }
    }
}

#[test]
fn multi_origin_references_and_options_keep_selected_sources_live() {
    for (ret, arm_a, arm_b, arm_c, use_result) in [
        ("&i64", "a", "b", "c", "print(*selected).unwrap()"),
        (
            "Option[&i64]",
            "Some(a)",
            "Some(b)",
            "Some(c)",
            "print(*selected.unwrap()).unwrap()",
        ),
    ] {
        for (choose_b, choose_c) in [(false, false), (true, false), (true, true)] {
            let mut chosen = vec!["a"];
            if choose_b {
                chosen.push("b");
            }
            if choose_c {
                chosen.push("c");
            }
            let branch_b = if choose_b { arm_b } else { arm_a };
            let branch_c = if choose_c { arm_c } else { arm_a };
            for op in ["a", "b", "c", "key"] {
                for live in [true, false] {
                    let edit = format!("{op} = 99");
                    let (first, last) = if live {
                        (edit.as_str(), use_result)
                    } else {
                        (use_result, edit.as_str())
                    };
                    let source = format!(
                        r#"def probe() -> ():
    mut a = 1
    mut b = 2
    mut c = 3
    mut key = 0
    selected = choose(&a, &key, &b, &c)
    {first}
    {last}
    ()

def choose(a: &i64, key: &i64, b: &i64, c: &i64) -> {ret}:
    if *key == 0:
        return {arm_a}
    if *key == 1:
        return {branch_b}
    {branch_c}"#
                    );
                    let expected = if live && chosen.contains(&op) {
                        Reject("conflicting borrow")
                    } else {
                        Accept
                    };
                    super::check(source, expected);
                }
            }
        }
    }
}

#[test]
fn view_list_containers_union_inserted_origins() {
    for include_b in [false, true] {
        for op in ["a", "b", "unused"] {
            for live in [true, false] {
                let append_b = if include_b {
                    "    xs.append(b).unwrap()\n"
                } else {
                    ""
                };
                let edit = format!("    {op} = \"edited\"");
                let read = "    print(v).unwrap()";
                let (first, last) = if live {
                    (edit.as_str(), read)
                } else {
                    (read, edit.as_str())
                };
                let source = format!(
                    r#"def probe() -> ():
    mut a = "one"
    mut b = "two"
    mut unused = "three"
    mut xs: list[&strview] = [].unwrap()
    xs.append(a).unwrap()
{append_b}    v = xs[0]
    xs.clear()
{first}
{last}
    ()"#
                );
                let borrowed = op == "a" || (include_b && op == "b");
                let expected = if live && borrowed {
                    Reject("conflicting borrow")
                } else {
                    Accept
                };
                super::check(source, expected);
            }
        }
    }
}
