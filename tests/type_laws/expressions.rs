//! Generate nested expressions and equivalent sequences of bindings. Check
//! the predicted type (including a negative control) and run both forms on
//! the same inputs against a small Rust evaluator.

use super::{Expected::*, check_steps, primary, shrink, with_source};
use std::fmt::Write;
use std::process::Command;

#[derive(Clone, Copy)]
enum Op {
    Identity,
    Unwrap,
    Project,
    Branch,
    Convert,
}
use Op::*;

const HELPERS: &str = "def identity[T](value: T) -> T:\n    value\n\n";

fn expressions() -> Vec<Vec<Op>> {
    fn extend(path: &mut Vec<Op>, out: &mut Vec<Vec<Op>>) {
        if path.len() == 3 {
            return;
        }
        for op in [Identity, Unwrap, Project, Branch, Convert] {
            path.push(op);
            out.push(path.clone());
            extend(path, out);
            path.pop();
        }
    }
    let mut out = vec![];
    extend(&mut vec![], &mut out);
    out
}

#[derive(Clone, Copy)]
enum Value {
    Int(i64),
    Bool(bool),
}

impl Value {
    fn apply(self, op: Op, flag: bool) -> Self {
        match (op, self) {
            (Convert, Self::Int(n)) => Self::Bool(n == 7),
            (Convert, Self::Bool(b)) => Self::Int(if b { 7 } else { 0 }),
            (Branch, Self::Int(_)) if !flag => Self::Int(3),
            (Branch, Self::Bool(_)) if !flag => Self::Bool(true),
            _ => self,
        }
    }

    fn output(self) -> String {
        match self {
            Self::Int(n) => n.to_string(),
            Self::Bool(true) => "True".into(),
            Self::Bool(false) => "False".into(),
        }
    }
}

fn function(name: &str, ops: &[Op], bindings: bool, wrong: bool) -> String {
    let mut expr = "x".to_owned();
    let mut body = String::new();
    let mut boolean = false;
    for (i, op) in ops.iter().enumerate() {
        let fallback = if boolean { "True" } else { "3" };
        expr = match op {
            Identity => format!("identity({expr})"),
            Unwrap => format!("Some({expr}).unwrap()"),
            Project => format!("(flag, {expr})[1]"),
            Branch if bindings => format!("({fallback} if not flag else {expr})"),
            Branch => format!("({expr} if flag else {fallback})"),
            Convert => {
                boolean = !boolean;
                if boolean {
                    format!("({expr} == 7)")
                } else {
                    format!("(7 if {expr} else 0)")
                }
            }
        };
        if bindings {
            writeln!(body, "    v{i} = {expr}").unwrap();
            expr = format!("v{i}");
        }
    }
    // Keep the annotation outside the expression's inference context.
    let predicted = ops
        .iter()
        .fold(Value::Int(0), |value, &op| value.apply(op, false));
    let ty = if matches!(predicted, Value::Bool(_)) ^ wrong {
        "bool"
    } else {
        "i64"
    };
    format!("def {name}(x: i64, flag: bool) -> {ty}:\n{body}    result = {expr}\n    result\n\n")
}

#[test]
fn nested_and_extracted_types() {
    for ops in expressions() {
        for bindings in [false, true] {
            for wrong in [false, true] {
                check_steps(&ops, |steps| {
                    let probe = function("probe", steps, bindings, wrong);
                    Some((
                        format!("{HELPERS}{probe}"),
                        if wrong {
                            TypeMismatch("i64".into(), "bool".into())
                        } else {
                            Accept
                        },
                    ))
                })
                .expect("every expression sequence has a type");
            }
        }
    }
}

// Amortize native linking across cases. Keep batches small enough to isolate
// a bad case by rerunning subsets on failure.
fn program(batch: &[Vec<Op>]) -> (String, String) {
    let mut source = HELPERS.to_owned();
    let mut main = "def main() -> Result[(), IoError]:\n".to_owned();
    let mut expected = String::new();
    for (i, ops) in batch.iter().enumerate() {
        for (prefix, bindings) in [("nested", false), ("extracted", true)] {
            let name = format!("{prefix}{i}");
            source.push_str(&function(&name, ops, bindings, false));
            for x in [0, 7] {
                for flag in [true, false] {
                    let value = ops.iter().fold(Value::Int(x), |v, &op| v.apply(op, flag));
                    let arg = Value::Bool(flag).output();
                    writeln!(main, "    print({name}({x}, {arg}))?").unwrap();
                    writeln!(expected, "{}", value.output()).unwrap();
                }
            }
        }
    }
    source.push_str(&main);
    source.push_str("    Ok(())\n");
    (source, expected)
}

#[derive(PartialEq)]
enum Failure {
    Compile(String),
    Exit(std::process::ExitStatus),
    Output,
}

fn run(batch: &[Vec<Op>]) -> Option<(Failure, String)> {
    let (source, expected) = program(batch);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("probe");
    if let Err(error) = with_source(&source, || {
        plenty::compile_source_to_executable(&source, &path)
    }) {
        return Some((
            Failure::Compile(primary(&error.to_string()).to_owned()),
            format!("{error}\n{source}"),
        ));
    }
    let output = Command::new(path).output().unwrap();
    if !output.status.success() {
        return Some((
            Failure::Exit(output.status),
            format!("{output:?}\n{source}"),
        ));
    }
    if output.stdout != expected.as_bytes() {
        return Some((
            Failure::Output,
            format!(
                "expected:\n{expected}got:\n{}\n{source}",
                String::from_utf8_lossy(&output.stdout)
            ),
        ));
    }
    None
}

#[test]
fn native_rewrites_preserve_values() {
    for batch in expressions().chunks(16) {
        if let Some((kind, mut report)) = run(batch) {
            let mut reproduces = |cases: &[Vec<Op>]| {
                if !cases.is_empty()
                    && let Some((failure, text)) = run(cases)
                    && failure == kind
                {
                    report = text;
                    return true;
                }
                false
            };
            let reduced = shrink(batch, &mut reproduces);
            if let [ops] = reduced.as_slice() {
                shrink(ops, |candidate| reproduces(&[candidate.to_vec()]));
            }
            panic!("{report}");
        }
    }
}
