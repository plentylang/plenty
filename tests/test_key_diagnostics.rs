mod support;
use support::{check_error, check_source};

const NESTED: &str = "class Measurement:\n    sample: (i64, f64)\nenum Entry:\n    Empty\n    Reading(bool, Measurement)\nclass Key:\n    entry: Entry\n";

#[test]
fn annotations_explain_nested_key_fields() {
    for annotation in ["set[Key]", "dict[Key, str]", "KeyView[Key]"] {
        let error = check_error(&format!(
            "{NESTED}def accept(values: {annotation}) -> ():\n    pass\n"
        ));
        assert!(error.contains("Key -> field entry -> variant Reading payload 2 -> field sample -> tuple element 2: f64 is not a supported key type"), "{error}");
    }
}

#[test]
fn inferred_collections_and_bounds_explain_nested_key_fields() {
    for expression in [
        "{key}.unwrap()",
        "{key: 1}.unwrap()",
        "set([key].unwrap()).unwrap()",
        "need(key)",
        "Holder(key)",
    ] {
        let error = check_error(&format!(
            "{NESTED}def need[K: KeyType](value: K) -> ():\n    pass\nclass Holder[K: KeyType]:\n    value: K\nkey = Key(Entry.Reading(True, Measurement((1, 1.0))))\nvalue = {expression}\n"
        ));
        assert!(error.contains("field entry -> variant Reading payload 2 -> field sample -> tuple element 2: f64 is not a supported key type"), "{expression}: {error}");
    }
}

#[test]
fn anonymous_sums_have_specific_reasons() {
    let error = check_error(
        "class Key:\n    value: i64 | f64\ndef accept(keys: set[Key]) -> ():\n    pass\n",
    );
    assert!(
        error.contains("Key -> field value -> sum member f64: f64 is not a supported key type"),
        "{error}"
    );
}

#[test]
fn anonymous_sum_keys_reject_unsupported_members_at_every_boundary() {
    for member in ["f64", "list[i64]", "Box[i64]"] {
        for annotation in [
            format!("set[i64 | {member}]"),
            format!("dict[i64 | {member}, str]"),
            format!("KeyView[i64 | {member}]"),
        ] {
            let error = check_error(&format!(
                "def accept(keys: {annotation}) -> ():\n    pass\n"
            ));
            assert!(error.contains(&format!("sum member {member}")), "{error}");
        }
        let error = check_error(&format!(
            "def need[K: KeyType]() -> ():\n    pass\nneed[i64 | {member}]()\n"
        ));
        assert!(error.contains("does not satisfy KeyType"), "{error}");
    }
}

/// Classes `A0` to `A{levels}`, each holding two of the one before, so the
/// last has 2^levels paths to `leaf`.
fn diamond(levels: usize, leaf: &str, key: &str) -> String {
    let mut source = format!("{leaf}\n");
    for level in 1..=levels {
        let below = level - 1;
        source += &format!("class A{level}:\n    a: A{below}\n    b: A{below}\n");
    }
    source + key + "\ndef main() -> ():\n    pass\n"
}

/// The checker's error for `source`. The limit only turns a walk of all 2^40
/// paths, which takes days, into a failure.
fn error_of(source: String) -> String {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(check_error(&source)));
    receive
        .recv_timeout(std::time::Duration::from_secs(120))
        .expect("checking a key type must not visit every path to a shared field")
}

#[test]
fn nested_classes_are_checked_as_keys_once_each() {
    let bound = "def need[K: KeyType]() -> ():\n    pass\ndef use() -> ():\n    need[A40]()";
    for key in [
        "type T = dict[A40, i64]",
        "type T = set[Option[(A40, A39)]]",
        "type T = KeyView[A40]",
        "class Holder:\n    keys: set[A40]",
        "enum Key:\n    One(A40)\n    Two(A39, A40)\ntype T = set[Key]",
        bound,
    ] {
        let error = error_of(diamond(40, "class A0:\n    x: i64", key));
        assert!(
            // Two scalar-backed A0 fields fit in one 16-byte A1 record.
            error.contains("`A14` needs 131072 bytes of inline storage"),
            "{key}: {error}"
        );
    }
}

#[test]
fn a_rejected_field_is_explained_through_many_levels() {
    let path = (0..12).map(|_| " -> field a").collect::<String>();
    for (leaf, reason) in [
        (
            "class A0:\n    x: f64",
            " -> field x: f64 is not a supported key type",
        ),
        (
            "class A0:\n    x: list[i64]",
            " -> field x: list[i64] is not a supported key type",
        ),
        (
            "@no_equality\nclass A0:\n    x: i64",
            ": this `@no_equality` class has no key projection",
        ),
    ] {
        let error = error_of(diamond(12, leaf, "type T = set[A12]"));
        assert!(error.contains(&format!("A12{path}{reason}")), "{error}");
    }
}

/// A key check can run before every type it reaches is defined, and again
/// afterwards. The first answer must not decide the second.
#[test]
fn key_checks_agree_in_any_declaration_order() {
    let accepted = [
        "class Leaf:\n    x: i64\n",
        "class Pair[T]:\n    a: T\n    b: T\n",
        "enum Choice:\n    Empty\n    One(Leaf)\n    Two(Pair[Leaf], Option[str])\n",
        "class Key:\n    a: Choice\n    b: (Leaf, Pair[Choice])\n    c: i64 | bytes\n",
        "class Holder:\n    keys: dict[Key, set[Pair[Key]]]\n",
    ];
    let rejected = [
        (
            "class Leaf:\n    x: f64\n",
            "field x: f64 is not a supported key type",
        ),
        (
            "class Leaf:\n    next: Option[Box[Leaf]]\n",
            "Box[Leaf] is not a supported key type",
        ),
        (
            "class Leaf:\n    next: list[Key]\n",
            "list[Key] is not a supported key type",
        ),
    ];
    let main = "def main() -> ():\n    pass\n";
    for rotation in 0..accepted.len() {
        let mut parts = accepted;
        parts.rotate_left(rotation);
        for reversed in [false, true] {
            if reversed {
                parts.reverse();
            }
            let source = parts.concat() + main;
            check_source(&source).unwrap_or_else(|error| panic!("{source}\n{error}"));
            for (leaf, reason) in rejected {
                let error = check_error(&source.replace(accepted[0], leaf));
                assert!(error.contains(reason), "{source}\n{error}");
            }
        }
    }
}
