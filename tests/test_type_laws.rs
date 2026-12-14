//! Bounded, exhaustive checks of typing rules across different source forms.
//! Run with `cargo test --locked --test integration test_type_laws::`.
//! Failures show standalone programs. Run runtime reproducers with `plenty`
//! and checker reproducers with `plenty --check`. Sequence tests shrink by
//! deleting steps and rebuilding both the source and its expected outcome.
//!
//! Value-flow cases use typed parameters to exclude contextual literal inference.
//! Expectations come from language rules, never from another checker call.

#[path = "type_laws/expressions.rs"]
mod expressions;
#[path = "type_laws/ownership.rs"]
mod ownership;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expected {
    Accept,
    TypeMismatch,
    Reject(&'static str),
}

use Expected::*;

fn mismatch(mut definitions: String, expected: Expected) -> Option<(Option<String>, String)> {
    definitions.push_str("\n\ndef main() -> ():\n    ()\n");
    let diagnostic = plenty::check_source(&definitions)
        .err()
        .map(|error| error.to_string());
    match (expected, diagnostic.as_deref()) {
        (Accept, None) => None,
        (TypeMismatch, Some(msg)) if msg.contains("expected ") && msg.contains(", got ") => None,
        (Reject(reason), Some(msg)) if msg.contains(reason) => None,
        _ => Some((diagnostic, definitions)),
    }
}

fn check(definitions: String, expected: Expected) {
    if let Some((got, source)) = mismatch(definitions, expected) {
        panic!(
            "expected {expected:?}, got {}\n\n{source}",
            got.as_deref().unwrap_or("acceptance")
        );
    }
}

// Delete whole generated operations, never arbitrary source lines. Restart
// after each reduction and finish when no single deletion preserves failure.
fn shrink<T: Clone>(steps: &[T], mut fails: impl FnMut(&[T]) -> bool) -> Vec<T> {
    let mut best = steps.to_vec();
    let mut width = best.len();
    'reduce: while width > 0 {
        for start in 0..=best.len() - width {
            let mut candidate = best.clone();
            candidate.drain(start..start + width);
            if fails(&candidate) {
                best = candidate;
                width = best.len();
                continue 'reduce;
            }
        }
        width /= 2;
    }
    best
}

fn check_steps<T: Clone>(
    steps: &[T],
    build: impl Fn(&[T]) -> Option<(String, Expected)>,
) -> Option<Expected> {
    let (definitions, expected) = build(steps)?;
    if let Some((mut got, mut source)) = mismatch(definitions, expected) {
        let reduced = shrink(steps, |candidate| {
            if let Some((text, want)) = build(candidate)
                && want == expected
                && let Some((error, program)) = mismatch(text, want)
                && error.is_some() == got.is_some()
            {
                got = error;
                source = program;
                return true;
            }
            false
        });
        panic!(
            "expected {expected:?}, got {} ({} steps reduced to {})\n\n{source}",
            got.as_deref().unwrap_or("acceptance"),
            steps.len(),
            reduced.len()
        );
    }
    Some(expected)
}

// Anonymous sums denote nonempty sets. Reverse the destination spelling
// so even equal sets exercise order independence.
fn sums<const N: usize>(atoms: [&str; N], mut test: impl FnMut(&str, &str, bool, bool)) {
    let members = |mask: usize| {
        atoms
            .iter()
            .enumerate()
            .filter(|(index, _)| mask & (1 << index) != 0)
            .map(|(_, atom)| *atom)
            .collect::<Vec<_>>()
    };
    for from in 1..1 << atoms.len() {
        let input = members(from).join(" | ");
        for to in 1..1 << atoms.len() {
            let mut output = members(to);
            output.reverse();
            test(&input, &output.join(" | "), from & to == from, from == to);
        }
    }
}

#[test]
fn value_flow_agrees_across_contexts() {
    sums(
        ["i64", "u8", "Left", "Right"],
        |input, output, subset, _| {
            let expected = if subset { Accept } else { TypeMismatch };
            for body in [
                "x".to_owned(),
                format!("y: {output} = x\n    y"),
                "take(x)".to_owned(),
                "mut y = other\n    y = x\n    y".to_owned(),
                "if flag:\n        x\n    else:\n        other".to_owned(),
                "x if flag else other".to_owned(),
                "other if flag else x".to_owned(),
                "y = identity(x)\n    y".to_owned(),
            ] {
                check(
                    format!(
                        "@copy
class Left:
    n: i64

@copy
class Right:
    n: i64

def identity[T](value: T) -> T:
    value

def take(value: {output}) -> {output}:
    value

def probe(x: {input}, other: {output}, flag: bool) -> {output}:
    {body}"
                    ),
                    expected,
                );
            }
        },
    );
}

#[test]
fn result_widening_agrees_with_propagation() {
    sums(
        ["IoError", "ParseError", "AllocError", "ZeroDivisionError"],
        |input, output, subset, _| {
            for (body, reason) in [
                ("x", TypeMismatch),
                ("Ok(x?)", Reject("cannot propagate as")),
            ] {
                check(
                    format!(
                        "def probe(x: Result[i64, {input}]) -> Result[i64, {output}]:\n    {body}"
                    ),
                    if subset { Accept } else { reason },
                );
            }
        },
    );
}

#[test]
fn widening_does_not_lift_through_containers_or_result_success() {
    sums(["i64", "u8", "bool", "str"], |input, output, _, equal| {
        for wrapper in [
            "list[T]",
            "Option[T]",
            "Result[T, IoError]",
            "(bool, T)",
            "list[Option[T]]",
        ] {
            let from = wrapper.replace('T', input);
            let to = wrapper.replace('T', output);
            check(
                format!("def probe(x: {from}) -> {to}:\n    x"),
                if equal { Accept } else { TypeMismatch },
            );
        }
    });
}

#[test]
fn copy_bound_agrees_with_reuse_after_assignment() {
    let parts = [
        ("i64", true),
        ("str", true),
        ("list[i64]", false),
        ("Option[list[u8]]", false),
    ];
    for (a, a_copies) in parts {
        for (b, b_copies) in parts {
            let copies = a_copies && b_copies;
            for ty in [
                format!("({a}, {b})"),
                format!("{a} | {b}"),
                format!("Option[({a}, {b})]"),
                format!("Result[Option[{a}], {b}]"),
                format!("(Option[{a}], Result[bool, {b}])"),
            ] {
                check(
                    format!(
                        "def probe(x: {ty}, flag: bool) -> {ty}:\n    if flag:\n        y = x\n    x"
                    ),
                    if copies {
                        Accept
                    } else {
                        Reject("use of possibly moved binding")
                    },
                );
                check(
                    format!("def probe(x: {ty}) -> {ty}:\n    y = &x\n    x"),
                    Accept,
                );
                check(
                    format!("def probe(x: {ty}) -> {ty}:\n    y = x\n    x"),
                    if copies {
                        Accept
                    } else {
                        Reject("use of moved binding `x`")
                    },
                );
                check(
                    format!(
                        "def constrained[T: CopyType](x: T) -> T:
    x

def probe(x: {ty}) -> {ty}:
    constrained(x)"
                    ),
                    if copies {
                        Accept
                    } else {
                        Reject("does not satisfy CopyType")
                    },
                );
            }
        }
    }
}

#[test]
fn simultaneous_borrows_require_disjoint_owners_or_shared_access() {
    for first in ["&", "&mut "] {
        for second in ["&", "&mut "] {
            for owner in ["x", "y"] {
                let conflict = owner == "x" && (first != "&" || second != "&");
                check(
                    format!(
                        "def pair(a: {first}i64, b: {second}i64) -> ():
    ()

def probe() -> ():
    mut x = 1
    mut y = 2
    pair({first}x, {second}{owner})"
                    ),
                    if conflict {
                        Reject("conflicting borrow")
                    } else {
                        Accept
                    },
                );
            }
        }
    }
}

#[test]
fn integer_literals_respect_context_at_both_limits() {
    // i128 holds both neighbours even for the widest tested types.
    for width in [8, 16, 32, 64] {
        for signed in [true, false] {
            let (ty, min, max) = if signed {
                let half = 1i128 << (width - 1);
                (format!("i{width}"), -half, half - 1)
            } else {
                (format!("u{width}"), 0, (1i128 << width) - 1)
            };
            for n in [min - 1, min, min + 1, max - 1, max, max + 1] {
                let expected = if !signed && n < 0 {
                    Reject("unary minus is not defined for unsigned")
                } else if (min..=max).contains(&n) {
                    Accept
                } else {
                    Reject("integer literal out of range")
                };
                for body in [
                    n.to_string(),
                    format!("x: {ty} = {n}\n    x"),
                    format!("take({n})"),
                    format!("x: Option[{ty}] = Some({n})\n    x.unwrap()"),
                ] {
                    check(
                        format!(
                            "def take(x: {ty}) -> {ty}:\n    x\n\ndef probe() -> {ty}:\n    {body}"
                        ),
                        expected,
                    );
                }
            }
        }
    }
}

#[test]
fn repeated_type_parameters_require_consistent_arguments() {
    let types = [
        "i64",
        "u8",
        "bool",
        "str",
        "list[i64]",
        "list[u8]",
        "Option[i64]",
        "(u8, bool)",
    ];
    for a in types {
        for b in types {
            for parameter in ["T", "Option[T]", "(bool, T)", "list[T]"] {
                let left = parameter.replace('T', a);
                let right = parameter.replace('T', b);
                check(
                    format!(
                        "def same[T](a: {parameter}, b: {parameter}) -> {parameter}:
    a

def probe(x: {left}, y: {right}) -> {left}:
    same(x, y)"
                    ),
                    if a == b {
                        Accept
                    } else {
                        Reject("conflicting types for `T`")
                    },
                );
            }
        }
    }
}

#[test]
fn matching_every_subset_of_boolean_triples() {
    // Each pattern covers exactly one point of the eight-value product.
    let values = ["False", "True"];
    for subset in 1..=u8::MAX {
        let mut source = "def probe(x: (bool, bool, bool)) -> bool:\n    match x:".to_owned();
        for index in 0..8 {
            if subset & (1 << index) != 0 {
                let [a, b, c] = [1, 2, 4].map(|bit| values[usize::from(index & bit != 0)]);
                source.push_str(&format!(
                    "\n        case ({a}, {b}, {c}):\n            True"
                ));
            }
        }
        if subset != u8::MAX {
            check(source.clone(), Reject("non-exhaustive match"));
            source.push_str("\n        case _:\n            False");
        }
        check(source, Accept);
    }
}
