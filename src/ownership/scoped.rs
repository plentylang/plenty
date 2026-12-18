//! Experimental proof for closed executables produced by scoped_alloc.
//! Run after ordinary ownership, loan and worker certification. Follow the
//! very same typed operations and cleanup sequences as the native backend.
//! No provenance or proof obligations are emitted into a running program.
use super::Site;
use crate::diagnostic::{Diagnostic, Position};
use crate::hash::HashMap;
use crate::op::{CompiledFn, Op, Ty};
use crate::value::Heap;
use facts::{Deps, Fact, Id, Shape, Trace, include};
use generators::{Progress, Stops, Yields};
use lists::List;
use memory::{Operand, Part, State};
use std::collections::BTreeSet;
use std::sync::Arc;
use tables::Table;

mod calls;
mod collections;
mod contracts;
mod control;
mod copies;
mod facts;
mod generators;
mod lists;
mod memory;
mod operations;
mod ranges;
mod sqlite;
mod suspension;
mod tables;
#[cfg(test)]
mod tests;

type Error = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Error>;
type Paths = Vec<State>;
const MAX_PATHS: usize = 64;

#[derive(Debug, PartialEq)]
pub(crate) enum FormatPart {
    Literal(Arc<str>),
    Plain,
    Repr { ascii: bool },
    Decimal { width: usize, zero: bool },
}

#[derive(Debug, PartialEq)]
pub(crate) enum Source {
    Format {
        scratch: Option<usize>,
        parts: Option<Arc<[FormatPart]>>,
    },
    // A wrapper is created at the first call, but its default expressions
    // originate at the declaration, possibly in a different package.
    Wrapper {
        callee: String,
        file: Option<Arc<str>>,
    },
}

// Use the ownership checker's slot numbering. CompiledFn.locals contains
// only the slots following the parameters, including compiler temporaries.
fn slot_type(f: &CompiledFn, i: usize) -> &Ty {
    f.sig
        .inputs
        .get(i)
        .map_or_else(|| &f.locals[i - f.sig.inputs.len()], |(_, ty)| ty)
}

pub(crate) fn check(ops: &[Op], heap: &Heap) -> Result<()> {
    Checker::new(ops, heap).infer("main", Vec::new(), 0, &[])?;
    Ok(())
}

struct Checker<'p> {
    heap: &'p Heap,
    functions: HashMap<&'p str, &'p CompiledFn>,
    cache: HashMap<&'p str, Vec<Entry>>,
    active: Vec<(&'p str, Entry)>,
    steps: usize,
}

impl<'p> Checker<'p> {
    fn new(ops: &'p [Op], heap: &'p Heap) -> Self {
        let functions = ops
            .iter()
            .filter_map(|op| match op {
                Op::DefineFn(name, f) => Some((name.as_str(), &**f)),
                _ => None,
            })
            .collect();
        Self {
            heap,
            functions,
            cache: HashMap::default(),
            active: Vec::new(),
            steps: 0,
        }
    }
}

struct Entry {
    args: Vec<Fact>,
    // The compiler shares a call wrapper among callers that omit the
    // same defaults. Its final operation belongs to the individual call.
    forwarded_at: Option<Position>,
    effect: Effect,
    recursive: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Effect {
    // Successful and failed exits can publish different results and writes.
    exits: Vec<Exit>,
    // A caller can still hold dependants unseen by the callee.
    released: BTreeSet<Id>,
    yielded: Yields,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Exit {
    result: Option<Fact>,
    writes: Vec<(usize, Fact)>,
    stops: Stops,
    // On which resume counts could the caller observe these writes?
    resumes: Progress,
}

struct Frame<'a, 'p> {
    checker: &'a mut Checker<'p>,
    f: &'p CompiledFn,
    constructor: Option<&'static str>,
    at: Position,
    forwarded_at: Option<&'a Position>,
    input_count: usize,
    // Per-invocation evidence, outside the reusable summary and cache key.
    evidence: &'a [Trace],
    next: Id,
    effect: Effect,
    loops: Vec<Loop>,
    checked: Vec<Arithmetic>,
    exit_reason: Option<&'static str>,
}

#[derive(Default)]
struct Loop {
    breaks: Paths,
    continues: Paths,
}

struct Arithmetic {
    base: usize,
    error: Ty,
    failures: Paths,
}

impl Frame<'_, '_> {
    fn error(&self, message: impl Into<String>) -> Error {
        Box::new(Diagnostic::new(Some(self.at.clone()), message))
    }

    fn unknown(&self, what: &str) -> Error {
        self.error(format!(
            "scoped allocator experiment cannot prove independence across {what}"
        ))
    }

    fn site(&mut self, site: Site) {
        self.at.line = site.line;
        self.at.column = site.column;
    }

    fn fresh_id(&mut self) -> Id {
        let id = self.next;
        self.next += 1;
        id
    }
}
