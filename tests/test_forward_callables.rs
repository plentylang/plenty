//! Callable signatures and boxed protocols that name a type declared later, or
//! one still being defined (issue #1121). Their rules hold wherever the
//! signature is written, whatever the declaration order.
mod support;
use support::{check_source, run};

/// Declarations of a type `A` that hold the type `{}`. Every one precedes the
/// types it names.
const POSITIONS: [(&str, &str); 5] = [
    ("alias", "type A = {}\n"),
    ("enum payload", "enum A:\n    One({})\n"),
    ("class field", "class A:\n    held: {}\n"),
    (
        "generic argument in a field",
        "class Holder[T]:\n    held: T\nclass A:\n    held: Holder[{}]\n",
    ),
    (
        "generic argument in an alias",
        "class Holder[T]:\n    held: T\ntype A = Holder[{}]\n",
    ),
];

const LATER: &str = "\
enum Choice:
    One
    Two(i64)
enum Packet[P]:
    One(P)
class Point:
    x: i64
class Cell[T]:
    value: T
class Window:
    source: &i64
";

fn program(position: &str, ty: &str) -> String {
    let declaration = position.replace("{}", ty);
    format!("{declaration}{LATER}def main() -> ():\n    pass\n")
}

fn accept(source: &str) {
    if let Err(error) = check_source(source) {
        panic!("{error}\n{source}");
    }
}

fn output(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn the_reported_programs_compile() {
    accept(
        "enum Choice:\n    One\ntype Wrap = Callable[[Choice], i64]\ndef main() -> ():\n    pass\n",
    );
    accept(
        "enum Packet[P]:\n    One(P)\nclass Client[P, W: Callable[[Packet[P]], i64]]:\n    wrap: W\nclass Outer:\n    client: Client[i64, Callable[[Packet[i64]], i64]]\ndef main() -> ():\n    pass\n",
    );
}

#[test]
fn signatures_may_name_later_types_in_every_position() {
    let named = [
        "Choice",
        "Packet[i64]",
        "Packet[Point]",
        "Point",
        "Cell[Choice]",
        "Option[Choice]",
        "Result[Point, Choice]",
        "Option[Option[Choice]]",
        "tuple[Choice, i64]",
        "list[Choice]",
        "dict[i64, Point]",
        "array[Point, 2]",
        "Box[Choice]",
        "(Choice | Point)",
        "NonZero[i64]",
    ];
    let signatures = [
        "Callable[[{}], i64]",
        "Callable[[i64], {}]",
        "Callable[[&{}], i64]",
        "Callable[[&mut {}], &mut i64]",
        "BoxedCallable[[{}], i64]",
        "BoxedMutCallable[[i64], {}]",
        "BoxedOnceCallable[[{}], ()]",
        "Callable[[Callable[[{}], i64]], i64]",
        "Option[Callable[[{}], i64]]",
        "Result[Callable[[i64], {}], str]",
        "list[Callable[[{}], i64]]",
        "dict[str, Callable[[{}], i64]]",
        "tuple[Callable[[{}], i64], i64]",
    ];
    for (_, position) in POSITIONS {
        for signature in signatures {
            for ty in named {
                accept(&program(position, &signature.replace("{}", ty)));
            }
        }
    }
}

#[test]
fn a_later_view_class_can_lend_the_result() {
    for (_, position) in POSITIONS {
        for signature in [
            "Callable[[Window], &i64]",
            "Callable[[Option[Window]], &i64]",
            "Callable[[&i64], Window]",
        ] {
            accept(&program(position, signature));
        }
    }
}

/// The diagnostic names the signature, not the type it mentions or the
/// declaration that holds it.
#[test]
fn invalid_signatures_are_reported_where_they_are_written() {
    for (ty, expected) in [
        (
            "Callable[[Choice], &i64]",
            "returned references borrow from the first reference parameter",
        ),
        (
            "Callable[[&Choice], &mut Choice]",
            "a mutable returned reference borrows from the first reference parameter",
        ),
        (
            "Callable[[i64], Window]",
            "a function returning Window needs a reference parameter to borrow from",
        ),
        (
            "Callable[[Choice], Option[Window]]",
            "a function returning Option[Window] needs a reference parameter to borrow from",
        ),
        (
            "Callable[[&Option[Window]], i64]",
            "callable parameters cannot borrow Option[Window]",
        ),
        (
            "Callable[[Choice, Generator[i64]], i64]",
            "callable signatures do not yet support generator frames",
        ),
        (
            "BoxedCallable[[&Choice], &Choice]",
            "BoxedCallable callbacks cannot return references yet",
        ),
        (
            "BoxedMutCallable[[&i64], Window]",
            "BoxedMutCallable callbacks cannot return references yet",
        ),
        (
            "Option[Callable[[Choice], &i64]]",
            "returned references borrow from the first reference parameter",
        ),
        (
            "list[Callable[[Choice], &i64]]",
            "returned references borrow from the first reference parameter",
        ),
        (
            "Callable[[Callable[[Choice], &i64]], i64]",
            "returned references borrow from the first reference parameter",
        ),
    ] {
        for (name, position) in POSITIONS {
            let source = program(position, ty);
            let error = check_source(&source).unwrap_err().to_string();
            assert!(error.contains(expected), "{name}, {ty}: {error}");
            // The innermost signature that breaks the rule.
            let line = source.lines().position(|l| l.contains(ty)).unwrap();
            let text = source.lines().nth(line).unwrap();
            let column = text
                .rfind("Callable[[Choice], &i64]")
                .unwrap_or_else(|| text.find(ty).unwrap());
            let at = format!("{}:{}:", line + 1, column + 1);
            assert!(error.contains(&at), "{name}, {ty}, expected {at}: {error}");
        }
    }
}

#[test]
fn boxed_protocols_may_name_later_types() {
    let protocol =
        "protocol Handler:\n    def handle(self, input: {input}) -> {output}:\n        pass\n";
    let source = |position: &str, input: &str, output: &str| {
        protocol
            .replace("{input}", input)
            .replace("{output}", output)
            + &program(position, "Box[Handler]")
    };
    for (_, position) in POSITIONS {
        for (input, output) in [
            ("Choice", "i64"),
            ("&Point", "Packet[Point]"),
            ("Option[Choice]", "Result[Point, Choice]"),
        ] {
            accept(&source(position, input, output));
        }
        for output in ["Window", "Option[Window]"] {
            let error = check_source(&source(position, "Choice", output))
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(
                    "cannot box protocol `Handler`: method `handle` returns a reference or view"
                ),
                "{error}"
            );
        }
    }
}

#[test]
fn a_type_may_hold_a_callable_that_takes_the_type() {
    assert_eq!(
        output(
            "\
type Step = Callable[[&Machine, State], State]
class Machine:
    step: Step
    limit: i64
    fallback: Option[Callable[[State], State]]
enum State:
    Running(i64)
    Next(Callable[[i64], State])
    Done
def begin(value: i64) -> State:
    State.Running(value)
def advance(machine: &Machine, state: State) -> State:
    match state:
        case State.Running(n):
            State.Done if n == machine.limit else State.Running(machine.limit)
        case State.Next(make):
            make(0)
        case State.Done:
            State.Done
def show(state: &State) -> str:
    match state:
        case State.Running(n):
            \"running\" if n == 0 else \"at the limit\"
        case State.Next(_):
            \"next\"
        case State.Done:
            \"done\"
def main() -> Result[(), IoError]:
    machine = Machine(advance, 3, Nothing)
    step = machine.step
    first = step(&machine, State.Next(begin))
    print(show(&first))?
    second = step(&machine, first)
    print(show(&second))?
    print(show(&step(&machine, second)))?
    Ok(())
"
        ),
        "running\nat the limit\ndone\n"
    );
}

#[test]
fn signatures_name_types_of_other_modules() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, source: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, source).unwrap();
        path
    };
    let api = "\
pub type Wrap = Callable[[Packet[i64]], i64]
pub class Client[P, W: Callable[[Packet[P]], i64]]:
    pub wrap: W
pub enum Packet[P]:
    One(P)
pub class Window:
    pub source: &i64
";
    write("api.plenty", api);
    let main = write(
        "main.plenty",
        "\
import api
type Local = Callable[[api.Packet[i64]], i64]
class Outer:
    client: api.Client[i64, api.Wrap]
    other: Local
def unwrap(packet: api.Packet[i64]) -> i64:
    match packet:
        case api.Packet.One(value):
            value
def main() -> Result[(), IoError]:
    outer = Outer(api.Client(unwrap), unwrap)
    wrap = outer.client.wrap
    print(wrap(api.Packet[i64].One(7)))?
    Ok(())
",
    );
    if let Err(error) = plenty::check_file(&main, None) {
        panic!("{error}");
    }

    write(
        "api.plenty",
        &format!("{api}pub type Lost = Callable[[Packet[i64]], Window]\n"),
    );
    let error = plenty::check_file(&main, None).unwrap_err().to_string();
    assert!(error.contains("api.plenty:8:17"), "{error}");
    assert!(error.contains("needs a reference parameter"), "{error}");
}
