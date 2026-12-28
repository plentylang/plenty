//! Bounded, exhaustive checks of typing rules across different source forms.
//! Run with `cargo test --locked --test integration test_type_laws::`.
//! Set PLENTY_TYPE_LAWS=deep for larger bounds.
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
#[path = "type_laws/scratch.rs"]
mod scratch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sweep {
    Standard,
    Deep,
}

impl Sweep {
    fn parse(value: Option<&std::ffi::OsStr>) -> Self {
        match value {
            None => Self::Standard,
            Some(v) if v == "standard" => Self::Standard,
            Some(v) if v == "deep" => Self::Deep,
            Some(v) => panic!("invalid PLENTY_TYPE_LAWS={v:?}, expected standard or deep"),
        }
    }
}

fn sweep() -> Sweep {
    Sweep::parse(std::env::var_os("PLENTY_TYPE_LAWS").as_deref())
}

#[test]
fn sweep_defaults_to_standard() {
    assert_eq!(Sweep::parse(None), Sweep::Standard);
    assert_eq!(Sweep::parse(Some("standard".as_ref())), Sweep::Standard);
    assert_eq!(Sweep::parse(Some("deep".as_ref())), Sweep::Deep);
}

#[test]
#[should_panic(expected = "expected standard or deep")]
fn sweep_rejects_typos() {
    Sweep::parse(Some("depp".as_ref()));
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Expected {
    Accept,
    TypeMismatch(String, String),
    Reject(&'static str),
}

use Expected::*;

// In-memory diagnostics start with line:column. Notes and positions can
// change when shrinking, but the primary error must stay the same.
fn primary(diagnostic: &str) -> &str {
    let line = diagnostic.lines().next().unwrap_or_default();
    if let Some((position, message)) = line.split_once(": ")
        && let Some((row, column)) = position.split_once(':')
        && row.parse::<u32>().is_ok()
        && column.parse::<u32>().is_ok()
    {
        return message;
    }
    line
}

impl Expected {
    fn matches(&self, diagnostic: Option<&str>) -> bool {
        match (self, diagnostic.map(primary)) {
            (Accept, None) => true,
            // A conditional can compare its arms in either order. Check
            // both types so an arity error cannot satisfy this expectation.
            (TypeMismatch(a, b), Some(msg)) => {
                msg == format!("expected {a}, got {b}") || msg == format!("expected {b}, got {a}")
            }
            (Reject(reason), Some(msg)) => msg.contains(reason),
            _ => false,
        }
    }
}

#[test]
fn rejection_requires_the_intended_primary_error() {
    let want = TypeMismatch("i64".into(), "bool".into());
    assert!(want.matches(Some("2:5: expected bool, got i64")));
    assert!(!want.matches(Some("2:5: expected 1 argument, got 2")));
    assert!(!want.matches(Some("2:5: expected str, got i64")));
    assert!(!want.matches(Some("2:5: syntax error\n  note: expected bool, got i64")));
}

// A compiler panic bypasses ordinary diagnostics. Print the input before
// resuming the original panic so the failing case can be replayed.
fn with_source<T>(source: &str, run: impl FnOnce() -> T + std::panic::UnwindSafe) -> T {
    std::panic::catch_unwind(run).unwrap_or_else(|panic| {
        eprintln!("compiler panicked on:\n{source}");
        std::panic::resume_unwind(panic)
    })
}

fn mismatch(mut definitions: String, expected: &Expected) -> Option<(Option<String>, String)> {
    definitions.push_str("\n\ndef main() -> ():\n    ()\n");
    let diagnostic = with_source(&definitions, || plenty::check_source(&definitions))
        .err()
        .map(|error| error.to_string());
    (!expected.matches(diagnostic.as_deref())).then_some((diagnostic, definitions))
}

fn check(definitions: String, expected: Expected) {
    if let Some((got, source)) = mismatch(definitions, &expected) {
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
    if let Some((mut got, mut source)) = mismatch(definitions, &expected) {
        let reduced = shrink(steps, |candidate| {
            if let Some((text, want)) = build(candidate)
                && want == expected
                && let Some((error, program)) = mismatch(text, &want)
                && error.as_deref().map(primary) == got.as_deref().map(primary)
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

#[test]
#[should_panic(expected = "3 steps reduced to 2")]
fn shrinking_preserves_the_original_diagnostic() {
    // Deliberately predict acceptance. Removing the prefix moves the error,
    // but removing either of the last two steps changes it to a name error.
    check_steps(&[0, 1, 2], |steps| {
        let prefix = if steps.contains(&0) {
            "    y = 0\n"
        } else {
            ""
        };
        let value = if steps.ends_with(&[1, 2]) {
            "True"
        } else {
            "unknown"
        };
        Some((format!("def probe() -> i64:\n{prefix}    {value}"), Accept))
    });
}

// Only the diagnostic spelling is sorted. Send the original source order
// to the checker, including reversed destinations.
fn sum_name(sum: &str) -> String {
    let mut names = sum.split(" | ").collect::<Vec<_>>();
    names.sort_unstable();
    names.join(" | ")
}

// Anonymous sums denote nonempty sets. Reverse the destination spelling
// so even equal sets exercise order independence.
fn sums(atoms: [&str; 5], mut test: impl FnMut(&str, &str, bool, bool)) {
    let atoms = match sweep() {
        Sweep::Standard => &atoms[..4],
        Sweep::Deep => &atoms[..],
    };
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
        ["i64", "u8", "Left", "Right", "bool"],
        |input, output, subset, _| {
            let expected = if subset {
                Accept
            } else {
                TypeMismatch(sum_name(input), sum_name(output))
            };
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
                    expected.clone(),
                );
            }
        },
    );
}

#[test]
fn result_widening_agrees_with_propagation() {
    sums(
        [
            "IoError",
            "ParseError",
            "AllocError",
            "ZeroDivisionError",
            "IndexError[i64]",
        ],
        |input, output, subset, _| {
            for (body, reason) in [
                (
                    "x",
                    TypeMismatch(
                        format!("Result[i64, {}]", sum_name(input)),
                        format!("Result[i64, {}]", sum_name(output)),
                    ),
                ),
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
    let atoms = ["i64", "u8", "bool", "str", "i32"];
    sums(atoms, |input, output, _, equal| {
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
                if equal {
                    Accept
                } else {
                    let display = if wrapper == "(bool, T)" {
                        "tuple[bool, T]"
                    } else {
                        wrapper
                    };
                    TypeMismatch(
                        display.replace('T', &sum_name(input)),
                        display.replace('T', &sum_name(output)),
                    )
                },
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

/// What storing a value of a type would store.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stored {
    Owned,
    View,
    /// An `Option` or `Result` that succeeds with a view.
    Carrier,
}

/// Declarations named by the types of `storage_types`.
const STORAGE_NOMINALS: &str = "\
class View:
    data: &i64
class Cursor[T]:
    data: &T
class Plain:
    n: i64
class Cell[T]:
    held: T
class Tag[T]:
    n: i64
enum Packet[T]:
    One(T)
";
const GENERIC_STORAGE: &str = "cannot be stored in generic data";

/// Every type of up to two nested constructors over owned and view leaves,
/// with what a value of it stores and the first rule that writing it breaks.
fn storage_types() -> Vec<(String, Stored, Option<&'static str>)> {
    const STORED: &str = "cannot be stored in";
    const OWNED: &str = "wholly owned type";
    // What the constructor makes of a view it may name. A signature stores
    // none of the types it names.
    let constructors = [
        ("list[{}]", None, STORED),
        ("dict[i64, {}]", None, STORED),
        ("Box[{}]", None, STORED),
        ("Shared[{}]", None, STORED),
        ("tuple[{}, i64]", None, STORED),
        ("array[{}, 2]", None, STORED),
        ("Cell[{}]", None, STORED),
        ("Tag[{}]", None, STORED),
        ("Packet[{}]", None, STORED),
        ("({} | bool)", None, "storable owned types"),
        ("Sender[{}]", None, OWNED),
        ("Future[{}]", None, OWNED),
        ("Option[{}]", Some(Stored::Carrier), STORED),
        ("Result[{}, str]", Some(Stored::Carrier), STORED),
        ("Result[i64, {}]", None, "Result errors cannot carry"),
        ("Callable[[{}], i64]", Some(Stored::Owned), ""),
        ("Callable[[&i64], {}]", Some(Stored::Owned), ""),
    ];
    let apply = |(ty, stored, reason): &(String, Stored, Option<&'static str>),
                 (form, of_view, why): (&str, Option<Stored>, &'static str)| {
        let (stored, own) = match (stored, of_view) {
            (Stored::Owned, _) => (Stored::Owned, None),
            (Stored::View, Some(stored)) => (stored, None),
            (Stored::Carrier, Some(Stored::Owned)) => (Stored::Owned, None),
            _ => (Stored::Owned, Some(why)),
        };
        (form.replace("{}", ty), stored, reason.or(own))
    };
    let leaves = [
        ("i64".to_owned(), Stored::Owned, None),
        ("Plain".to_owned(), Stored::Owned, None),
        ("View".to_owned(), Stored::View, None),
        ("Cursor[i64]".to_owned(), Stored::View, None),
    ];
    let mut types = leaves.to_vec();
    for leaf in &leaves {
        for inner in constructors {
            let inner = apply(leaf, inner);
            types.push(inner.clone());
            types.extend(constructors.map(|outer| apply(&inner, outer)));
        }
    }
    types
}

/// Checks that the declaration is rejected on either side of the nominals, for
/// one of the reasons that apply to it.
fn reject_storage(declaration: &str, reasons: &[&'static str]) {
    for source in [
        format!("{STORAGE_NOMINALS}{declaration}"),
        format!("{declaration}{STORAGE_NOMINALS}"),
    ] {
        let given = reasons
            .iter()
            .find(|reason| mismatch(source.clone(), &Reject(reason)).is_none());
        check(source, Reject(given.unwrap_or(&reasons[0])));
    }
}

/// Views live only in locals and calls. An alias adds no rule and lifts none,
/// wherever the view class is declared.
#[test]
fn aliases_store_what_their_targets_may_store() {
    let mut accepted = String::new();
    for (i, (ty, _, reason)) in storage_types().iter().enumerate() {
        let alias = format!("type A{i} = {ty}\n");
        let direct = format!("def direct{i}(x: {ty}) -> ():\n    ()\n");
        let Some(reason) = *reason else {
            accepted +=
                &format!("{alias}{direct}def aliased{i}(x: A{i}) -> ():\n    direct{i}(x)\n");
            continue;
        };
        check(format!("{STORAGE_NOMINALS}{direct}"), Reject(reason));
        // A generic argument is rejected whole, before its parts.
        reject_storage(&alias, &[reason, GENERIC_STORAGE]);
    }
    check(format!("{STORAGE_NOMINALS}{accepted}"), Accept);
    check(format!("{accepted}{STORAGE_NOMINALS}"), Accept);
}

/// An enum payload and a class field admit the same types, except that a field
/// may itself be a reference, which makes its class a view.
#[test]
fn payloads_store_what_class_fields_may_store() {
    const FIELD: &str = "cannot be stored in class fields";
    const PAYLOAD: &str = "cannot be stored in enum payloads";
    let mut accepted = String::new();
    for (i, (ty, stored, reason)) in storage_types().iter().enumerate() {
        let valid = reason.is_none() && *stored == Stored::Owned;
        // An initializer that names the type would be rejected for its own
        // parameter, so an invalid field is the only place that does.
        let (parameter, body) = if valid {
            (format!(", held: {ty}"), "self.held = held")
        } else {
            (String::new(), "pass")
        };
        let forms = [
            (format!("class C{i}:\n    held: {ty}\n"), FIELD),
            (
                format!(
                    "class I{i}:\n    held: {ty}\n    def __init__(self{parameter}) -> ():\n        {body}\n"
                ),
                FIELD,
            ),
            // A generic declaration is checked by its instances.
            (
                format!(
                    "class H{i}[T]:\n    held: {ty}\n    n: T\n    def __init__(self{parameter}, n: T) -> ():\n        {body}\n        self.n = n\ndef h{i}(x: &H{i}[i64]) -> ():\n    ()\n"
                ),
                FIELD,
            ),
            (format!("enum E{i}:\n    One(i64, {ty})\n"), PAYLOAD),
            (
                format!(
                    "enum G{i}[T]:\n    One(T, {ty})\ndef g{i}(x: &G{i}[i64]) -> ():\n    ()\n"
                ),
                PAYLOAD,
            ),
        ];
        for (declaration, place) in forms {
            if valid {
                accepted += &declaration;
            } else {
                // The part and the whole may each break a rule.
                let mut reasons = vec![place, GENERIC_STORAGE];
                reasons.extend(*reason);
                reject_storage(&declaration, &reasons);
            }
        }
    }
    check(format!("{STORAGE_NOMINALS}{accepted}"), Accept);
    check(format!("{accepted}{STORAGE_NOMINALS}"), Accept);
}

/// A borrowed field makes its class a view, and may refer to any type that an
/// owned field may have.
#[test]
fn borrowed_fields_refer_to_what_class_fields_may_store() {
    const BORROWED: &str = "a borrowed field must refer to an ordinary non-borrowing type";
    let mut accepted = String::new();
    for (i, (ty, stored, reason)) in storage_types().iter().enumerate() {
        for (form, permission) in [("S", "&"), ("M", "&mut ")] {
            if reason.is_none() && *stored == Stored::Owned {
                accepted += &format!(
                    "class {form}{i}:\n    held: {permission}{ty}\n    def __init__(self, held: {permission}{ty}) -> ():\n        self.held = held\n"
                );
            } else {
                let mut reasons = vec![BORROWED, GENERIC_STORAGE];
                reasons.extend(*reason);
                reject_storage(
                    &format!(
                        "class {form}{i}:\n    held: {permission}{ty}\n    def __init__(self) -> ():\n        pass\n"
                    ),
                    &reasons,
                );
            }
        }
    }
    check(format!("{STORAGE_NOMINALS}{accepted}"), Accept);
    check(format!("{accepted}{STORAGE_NOMINALS}"), Accept);
}

#[test]
fn key_admission_agrees_across_declarations_and_order() {
    let types = "enum Choice:
    One
class Point:
    x: i64
class Ratio:
    x: f64
class Cell[T]:
    value: T
enum Packet[T]:
    One(Cell[T])
";
    let parts = [
        ("i64", true),
        ("f64", false),
        ("Choice", true),
        ("Point", true),
        ("Ratio", false),
    ];
    let mut keys = Vec::new();
    for (a, a_key) in parts {
        keys.push((a.to_owned(), a_key));
        for form in ["Cell[{}]", "Packet[{}]", "Option[{}]", "tuple[bool, {}]"] {
            keys.push((form.replace("{}", a), a_key));
        }
        for (b, b_key) in parts {
            keys.push((format!("Result[{a}, Cell[{b}]]"), a_key && b_key));
        }
        keys.push((format!("list[{a}]"), false));
    }
    for (key, admitted) in keys {
        for collection in ["dict[{}, i64]", "set[{}]", "list[Option[set[{}]]]"] {
            let ty = collection.replace("{}", &key);
            for declaration in [
                format!("type A = {ty}\n"),
                format!("class A:\n    held: {ty}\n"),
                format!("enum A:\n    One({ty})\n"),
                format!("type A = Cell[{ty}]\n"),
                format!("def probe(x: &{ty}) -> ():\n    ()\n"),
            ] {
                for source in [
                    format!("{declaration}{types}"),
                    format!("{types}{declaration}"),
                ] {
                    check(
                        source,
                        if admitted {
                            Accept
                        } else {
                            Reject("must satisfy KeyType")
                        },
                    );
                }
            }
        }
    }
}

#[test]
fn bound_admission_agrees_across_declarations_and_order() {
    let types = "@copy
class Point:
    x: i64
@copy
class Ratio:
    x: f64
class Moved:
    x: i64
@copy
class Cell[T]:
    value: T
@copy
enum Packet[T]:
    One(Cell[T])
@copy
enum Wrap[T]:
    One(T)
@copy
enum Nest[T]:
    One(Wrap[T])
";
    // Each type, whether it is a key, and whether it copies.
    let parts = [
        ("i64", true, true),
        ("f64", false, true),
        ("list[i64]", false, false),
        ("Point", true, true),
        ("Ratio", false, true),
        ("Moved", true, false),
    ];
    // A structure has each property exactly when its parts do.
    let forms = [
        "{}",
        "Cell[{}]",
        "Packet[{}]",
        "Nest[{}]",
        "Option[Packet[{}]]",
        "tuple[bool, Nest[{}]]",
        "Packet[Nest[{}]]",
    ];
    for (part, key, copy) in parts {
        for form in forms {
            let argument = form.replace("{}", part);
            for (bound, admitted, reason) in [
                ("KeyType", key, "does not satisfy KeyType"),
                ("CopyType", copy, "does not satisfy CopyType"),
            ] {
                let holders = format!(
                    "class Held[K: {bound}]:
    value: K
class Unheld[K: {bound}]:
    x: i64
enum Chosen[K: {bound}]:
    One(K)
def needs[K: {bound}](x: i64) -> ():
    pass
class Outer[T]:
    held: Held[T]
"
                );
                let mut declarations =
                    vec![format!("def probe() -> ():\n    needs[{argument}](1)\n")];
                for holder in ["Held", "Unheld", "Chosen", "Outer"] {
                    let ty = format!("{holder}[{argument}]");
                    declarations.extend([
                        format!("type A = {ty}\n"),
                        format!("class A:\n    held: {ty}\n"),
                        format!("enum A:\n    One({ty})\n"),
                        format!("type A = list[Option[{ty}]]\n"),
                        format!("def probe(x: &{ty}) -> ():\n    ()\n"),
                    ]);
                }
                for declaration in declarations {
                    for source in [
                        format!("{declaration}{holders}{types}"),
                        format!("{types}{holders}{declaration}"),
                    ] {
                        check(source, if admitted { Accept } else { Reject(reason) });
                    }
                }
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
                for borrow in ["", "&"] {
                    check(
                        format!(
                            "def take(xs: &[{ty}]) -> ():\n    pass\n\ndef probe() -> Result[(), AllocError]:\n    take({borrow}[{n}]?)\n    Ok(())"
                        ),
                        expected.clone(),
                    );
                }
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
                        expected.clone(),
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
fn integer_extrema_and_zero_based_positions_fit_exactly_the_proved_domain() {
    // Enumerate concrete results independently of the endpoint formulas.
    for (op, select) in [("min", i64::min as fn(i64, i64) -> i64), ("max", i64::max)] {
        let values: Vec<_> = (-3..=4)
            .flat_map(|x| (2..=6).map(move |y| select(x, y)))
            .collect();
        let lo = *values.iter().min().unwrap();
        let hi = *values.iter().max().unwrap();
        for (lower, upper) in [(lo, hi), (lo + 1, hi), (lo, hi - 1)] {
            let expected = if values.iter().all(|v| (lower..=upper).contains(v)) {
                Accept
            } else {
                Reject("this value is in")
            };
            check(
                format!(
                    "from std.math import {op} as choose\ntype Out = Bounded[i64, {lower}, {upper}]\ndef f(x: Bounded[i64, -3, 4], y: Bounded[i64, 2, 6]) -> Out:\n    Out.from(choose(b=y.get(), a=x.get()))"
                ),
                expected,
            );
        }
    }

    for source in ["enumerate(xs)", "iter(xs).enumerate()", "enumerate(xs, 0)"] {
        for delta in [1, 2] {
            let expected = if (i64::MAX - 1).checked_add(delta).is_some() {
                Accept
            } else {
                Reject("OverflowError[i64]")
            };
            check(
                format!(
                    "def f(xs: &list[i64]) -> ():\n    for i, x in {source}:\n        drop(i + {delta})"
                ),
                expected,
            );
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

#[test]
fn conditional_patterns_scope_payloads_to_the_selected_branch() {
    for (ty, pattern) in [
        ("Option[i64]", "Some(n)"),
        ("Result[i64, bool]", "Ok(n)"),
        ("Result[bool, i64]", "Err(n)"),
        ("Option[(bool, i64)]", "Some((True, n))"),
    ] {
        for prefix in ["if", "if False:\n        pass\n    elif"] {
            let header = format!(
                "def probe(x: {ty}) -> ():\n    {prefix} {pattern} = x:\n        value: i64 = n"
            );
            check(header.clone(), Accept);
            for tail in [
                "\n    else:\n        _ = n",
                "\n    elif n == 0:\n        pass",
                "\n    _ = n",
            ] {
                check(format!("{header}{tail}"), Reject("unknown binding `n`"));
            }
        }
    }
}
