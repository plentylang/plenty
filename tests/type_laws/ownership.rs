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

fn model(trace: &[Action]) -> Option<(String, Expected)> {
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
    mut x = Item(0)
",
    );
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
        source.push_str(&format!("    {line}\n"));
    }
    if matches!(state, Shared | Exclusive) {
        source.push_str(&format!("    read(loan{loan})\n"));
    }
    source.push_str("    ()");
    Some((source, expected))
}

#[test]
fn owner_operations() {
    fn visit(trace: &mut Vec<Action>, limit: usize) {
        for action in [Read, Edit, Move, Reset, Share, Lend, Finish] {
            trace.push(action);
            if check_steps(trace, model) == Some(Accept) && trace.len() < limit {
                visit(trace, limit);
            }
            trace.pop();
        }
    }
    let limit = match super::sweep() {
        super::Sweep::Standard => 4,
        super::Sweep::Deep => 5,
    };
    visit(&mut vec![], limit);
}

#[test]
fn shrinking_isolates_a_move_and_its_later_use() {
    // Simulate a checker that accepts every use after move. The model
    // must keep both causal operations, even when removing a loan pair.
    let trace = [Share, Finish, Edit, Move, Read];
    let reduced = super::shrink(&trace, |ops| {
        matches!(model(ops), Some((_, Reject("use of moved binding"))))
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
    for owner in ["", "mut "] {
        for target in ["", "mut "] {
            for access in ["", "&", "&mut "] {
                let prefix = format!(
                    "def probe() -> ():\n    {owner}xs = [1].unwrap()\n    for {target}x in {access}xs:\n        "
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
