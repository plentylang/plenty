//! An opted-in wrapper supplies its field only at a concrete call parameter.
mod support;
use std::fs;

const WRAPPERS: &str = r#"
@coerce
@newtype
class Text:
    value: str

def owned(value: str) -> str:
    value

def shared(value: &str) -> &str:
    value

def identity[T](value: T) -> T:
    value
"#;

#[test]
fn argument_projection_works_for_places_temporaries_and_callable_values() {
    let source = format!(
        "{WRAPPERS}{}",
        r#"
def relay(t: &Text) -> &Text:
    t

def select[T](number: T, label: &str) -> T:
    print(label).unwrap()
    number

class Consumer:
    count: i64
    def combine(self, first: str, second: &str = "default") -> ():
        print(first, second).unwrap()

def create(x: i64) -> Text:
    print(x).unwrap()
    Text("once")

def main() -> ():
    t = Text("named")
    print(shared(t), shared(&t), owned(t), shared(relay(&t)), owned(relay(&t))).unwrap()
    print(owned(identity(Text("named"))), identity(Text("named")).value, identity[str](t)).unwrap()
    print(select(3, t)).unwrap()
    f: Callable[[&str], &str] = shared
    print(f(t), f(create(1))).unwrap()
    c = Consumer(0)
    c.combine(second=create(2), first=create(3))
    c.combine(t)
"#
    );
    support::assert_stdout(
        &source,
        "named named named named named\nnamed named named\nnamed\n3\n1\nnamed once\n2\n3\nonce once\nnamed default\n",
    );
}

#[test]
fn coercion_is_one_way_one_step_and_loan_checked() {
    for (extra, body, diagnostic) in [
        (
            "",
            "t = Text(\"x\")\nr = shared(Text(\"temp\"))\nprint(r).unwrap()",
            "reference to a temporary",
        ),
        (
            "",
            "mut t = Text(\"x\")\nr = shared(&t)\nt = Text(\"other\")\nprint(r).unwrap()",
            "conflicting borrow",
        ),
        ("", "t = Text(\"x\")\ns: str = t", "expected str, got Text"),
        (
            "def nominal(x: &Text) -> ():\n    pass",
            "nominal(\"x\")",
            "expected &Text",
        ),
        (
            "def change(x: &mut str) -> ():\n    pass",
            "mut t = Text(\"x\")\nchange(&mut t)",
            "expected &mut str",
        ),
        (
            "@newtype\nclass Nominal:\n    s: str",
            "n = Nominal(\"x\")\ns = owned(n)",
            "expected str, got Nominal",
        ),
        (
            "@newtype\n@coerce\nclass Outer:\n    t: Text",
            "o = Outer(Text(\"x\"))\ns = shared(o)",
            "expected &str, got &Outer",
        ),
        (
            "class Count:\n    n: i64\n    def __iadd__(self: &mut Count, s: &str) -> ():\n        pass",
            "mut c = Count(0)\nt = Text(\"x\")\nc += t",
            "expected &str, got &Text",
        ),
        (
            "class Payload:\n    n: i64\n@newtype\n@coerce\nclass Guard:\n    item: Payload\n    def __del__(self) -> ():\n        pass\ndef consume(p: Payload) -> ():\n    pass",
            "g = Guard(Payload(42))\nconsume(g)",
            "its `__del__` expects every field initialized",
        ),
        (
            "@coerce\nclass Missing:\n    n: str",
            "pass",
            "`@coerce` requires `@newtype`",
        ),
    ] {
        let source = format!(
            "{WRAPPERS}\n{extra}\ndef main() -> ():\n    {}\n",
            body.replace('\n', "\n    ")
        );
        let error = support::check_source(&source).unwrap_err().to_string();
        assert!(error.contains(diagnostic), "{source}\n{error}");
    }
}

#[test]
fn private_fields_project_without_granting_access_to_caller_expressions() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("lib.plenty"),
        r#"
@newtype
@coerce
pub class Wrapped[T]:
    value: T

pub class Holder:
    hidden: Wrapped[str]

pub class Payload:
    pub n: i64

pub def text() -> Wrapped[str]:
    Wrapped[str]("private")

pub def holder() -> Holder:
    Holder(text())

pub def payload() -> Wrapped[Payload]:
    Wrapped[Payload](Payload(7))
"#,
    )
    .unwrap();
    let prelude = "import lib\ndef owned(s: str) -> str:\n    s\ndef shared(s: &str) -> &str:\n    s\ndef take(p: lib.Payload) -> i64:\n    p.n\n";
    let main = |body: &str| {
        format!(
            "{prelude}def main() -> ():\n    {}\n",
            body.replace('\n', "\n    ")
        )
    };
    let path = dir.path().join("main.plenty");
    let exe = support::compile_file(
        dir.path(),
        &main(
            "w = lib.text()\np = lib.payload()\nprint(owned(w), shared(&w), shared(lib.text()), take(p)).unwrap()",
        ),
    );
    let output = support::assert_success(std::process::Command::new(exe).output().unwrap());
    assert_eq!(output.stdout, b"private private private 7\n");
    for (body, diagnostic) in [
        (
            "w = lib.text()\ns = owned(w.value)",
            "`lib.Wrapped.value` is private",
        ),
        (
            "h = lib.holder()\ns = shared(h.hidden)",
            "`lib.Holder.hidden` is private",
        ),
        (
            "h = lib.holder()\ns = owned(h.hidden)",
            "`lib.Holder.hidden` is private",
        ),
        (
            "w = lib.Wrapped[str](\"x\")",
            "is private to its defining module",
        ),
        (
            "p = lib.payload()\na = take(p)\nb = take(p)",
            "use of moved field `p.value`",
        ),
        (
            "a = take(lib.payload())",
            "cannot move an affine field from a temporary",
        ),
    ] {
        fs::write(&path, main(body)).unwrap();
        let error = plenty::check_file(&path, None).unwrap_err().to_string();
        assert!(error.contains(diagnostic), "{body}\n{error}");
    }
}
