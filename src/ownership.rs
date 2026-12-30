//! Definite ownership and last-use loans over an explicit access control-flow graph.
use crate::executor::ExecutorOp;
use crate::hash::HashMap;
use crate::mutex::MutexOp;
use crate::op::{Building, Op, Ty};
use crate::threading::{Task, ThreadOp, endpoints, owns_executor};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use crate::diagnostic::{Diagnostic, Position};

pub(crate) mod blocking;
mod calls;
mod cancel;
mod futures;
mod paths;
mod providers;
pub use calls::{Program, future_results};
pub use paths::{ANY_ELEMENT, Bound, ELEMENT_LIMIT, range_step};

/// Source position of the operations that follow an `Op::Site` marker in the
/// same sequence. Nested blocks inherit it until they place their own marker.
/// The marker travels with the operations, so inserting or cloning operations
/// cannot detach an access from its source position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site {
    pub line: u32,
    pub column: u32,
    /// The following operations are the cleanup of the `with` block that
    /// starts here, not source the programmer wrote at this position.
    pub scope_end: bool,
}

/// Per-function provenance and names for ownership diagnostics and trap
/// reports. Trusted standard-library provenance also controls eligibility for
/// native emission pruning; these facts never affect loan liveness or aliasing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Origins {
    pub source: Option<Arc<str>>,
    /// `source` relative to the source root, for runtime trap reports.
    /// Generated code must not depend on where the tree is checked out.
    pub trap_file: Option<Arc<str>>,
    /// Provenance supplied by the embedded-module loader, never a path prefix.
    pub standard_library: bool,
    /// Source name of each local slot, parameters first. Slots are never
    /// reused, so a name stays valid after its scope ends. Compiler
    /// temporaries have none.
    pub names: Vec<Option<Arc<str>>>,
    /// A slot's value is known to have a substituted parameter's type.
    /// Concrete/inferred values with an equal type must not blame that parameter.
    pub parameter_values: Vec<Option<Ty>>,
    /// Present when the function is a generic instance.
    pub required: Option<Arc<Instantiation>>,
    /// The source name of a function whose symbol is internal: a generic
    /// instance, such as `f[i64]`, or a frame specialization, named by its
    /// consumer. Worker diagnostics name it, since they run after lowering.
    pub display: Option<Arc<str>>,
    /// Direct calls made inside isolated scratch blocks, before optimization.
    pub(crate) scratch_calls: Vec<(String, Site)>,
}

/// The use that first required a generic instance. A body is checked once per
/// instance, so an error in it belongs to that use: the body may be imported
/// code the reader never wrote. The body position becomes a note.
#[derive(Clone, Debug, PartialEq)]
pub struct Instantiation {
    /// The use in code that is not itself an instance.
    pub at: Position,
    /// The instance that use asked for.
    pub requested: Arc<str>,
    /// The instance whose body is checked. It differs from `requested` when a
    /// generic body requires further instances; the links between are omitted
    /// to keep the diagnostic at two locations.
    pub instance: Arc<str>,
    /// The type parameters of `instance` and their arguments, which name the
    /// caller's cause of a body error (issue #518).
    pub parameters: Arc<[(Arc<str>, Ty)]>,
    /// The method that `--check-all-methods` checked although nothing uses
    /// it, when that check required this instance. Such an error has no use
    /// site, so `at` is where the method's type was instantiated (issue #517).
    pub unused_method: Option<Arc<str>>,
}

/// What a body operation needed from a value's type when it was rejected.
/// An instance body is checked with concrete types, so the type may be a
/// type argument the use supplied (issue #518).
#[derive(Clone, Debug, PartialEq)]
pub enum Demand {
    /// An implicit copy of an affine value, with the rejected operation
    /// described without advice to the body's author.
    Copy(Ty, &'static str),
    /// An operator applied to a value of the type.
    Operator(String, Ty),
    /// A method called on a value of the type.
    Method(String, Ty),
}

impl Demand {
    /// The rejected operation as the body note shows it, when it differs
    /// from the full message.
    pub fn detail(&self) -> Option<&'static str> {
        match self {
            Demand::Copy(_, detail) if !detail.is_empty() => Some(detail),
            _ => None,
        }
    }
}

/// Field-level ownership of an owned local (issue #534). A moved field is
/// tracked like a binding of its own until it, or a field or binding that
/// contains it, is assigned again.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldMove {
    /// The field at this path moves out, leaving its storage empty.
    Out(u8, Arc<[usize]>),
    /// The field at this path is about to be assigned, which initializes it
    /// and every field inside it.
    Assign(u8, Arc<[usize]>),
}

impl FieldMove {
    pub fn root(&self) -> u8 {
        match self {
            FieldMove::Out(root, _) | FieldMove::Assign(root, _) => *root,
        }
    }

    /// The same fact about the binding renumbered to `root`.
    pub fn with_root(&self, root: u8) -> Self {
        match self {
            FieldMove::Out(_, path) => FieldMove::Out(root, path.clone()),
            FieldMove::Assign(_, path) => FieldMove::Assign(root, path.clone()),
        }
    }
}

impl Instantiation {
    /// The rendered diagnostic of a body error that a type argument causes:
    /// the primary message names the parameter and its argument at the use,
    /// and the body position becomes a note for the body's author. `None`
    /// when the rejected type is not exactly one parameter's argument. The
    /// caller must establish the value's parameter provenance first; otherwise
    /// it uses `report` even if the concrete type happens to match.
    pub fn explain(
        &self,
        body: Option<&Position>,
        detail: &str,
        demand: &Demand,
    ) -> Option<Diagnostic> {
        if internal(&self.requested) || internal(&self.instance) {
            return None;
        }
        let ty = match demand {
            Demand::Copy(ty, _) | Demand::Operator(_, ty) | Demand::Method(_, ty) => ty,
        };
        let mut matching = self.parameters.iter().filter(|(_, t)| t == ty);
        let (parameter, _) = matching.next()?;
        if matching.next().is_some() {
            return None;
        }
        let instance = short(&self.instance);
        let cause = match demand {
            Demand::Copy(..) => format!("copies `{parameter}`, but `{ty}` cannot be copied"),
            Demand::Operator(op, _) => {
                format!("applies `{op}` to `{parameter}`, but `{ty}` does not support `{op}`")
            }
            Demand::Method(name, _) => {
                format!("calls `{name}` on `{parameter}`, but `{ty}` has no method `{name}`")
            }
        };
        let subject = if self.requested == self.instance {
            format!("`{instance}` {cause}")
        } else {
            format!(
                "`{}` requires `{instance}`, which {cause}",
                short(&self.requested)
            )
        };
        Some(self.at(format!(
            "{subject}\n  {}note: in instantiation `{instance}`: {detail}{}",
            prefix(body),
            self.unused_note()
        )))
    }

    /// A body diagnostic at the requiring use. `body` is the body position,
    /// when there is one.
    pub fn report(&self, body: Option<&Position>, message: &str) -> Diagnostic {
        // An f-string's generated functions are not code the reader wrote;
        // their body positions are the fields themselves.
        if internal(&self.requested) && internal(&self.instance) {
            let mut diagnostic = Diagnostic::new(Some(body.unwrap_or(&self.at).clone()), message);
            diagnostic.attributed = true;
            return diagnostic;
        }
        let body = prefix(body);
        let requested = if internal(&self.requested) {
            &self.instance
        } else {
            &self.requested
        };
        let note = if internal(&self.instance) {
            format!("{body}note: {message}")
        } else {
            format!(
                "{body}note: in instantiation `{}`: {message}",
                short(&self.instance)
            )
        };
        self.at(format!(
            "cannot instantiate `{}`: its definition is rejected\n  {note}{}",
            short(requested),
            self.unused_note()
        ))
    }

    /// A failed per-instance static assertion at the requiring use.
    pub fn report_assertion(&self, body: &Position, failure: &str) -> Diagnostic {
        let requested = if internal(&self.requested) {
            &self.instance
        } else {
            &self.requested
        };
        let note = format!(
            "{}note: in instantiation `{}`: {failure}",
            prefix(Some(body)),
            short(&self.instance)
        );
        self.at(format!(
            "cannot instantiate `{}`: {failure}\n  {note}{}",
            short(requested),
            self.unused_note()
        ))
    }

    /// An attributed diagnostic at the requiring use.
    fn at(&self, message: String) -> Diagnostic {
        Diagnostic {
            attributed: true,
            ..Diagnostic::new(Some(self.at.clone()), message)
        }
    }

    /// Why an error with no use site is reported at an instantiation.
    fn unused_note(&self) -> String {
        match &self.unused_method {
            Some(method) => format!(
                "\n  note: `{}` is checked because of --check-all-methods; \
                 the program does not use it",
                short(method)
            ),
            None => String::new(),
        }
    }
}

/// A note's position prefix: `position: `, or empty without a position.
fn prefix(position: Option<&Position>) -> String {
    position.map(|p| format!("{p}: ")).unwrap_or_default()
}

/// Whether `name` is a function the compiler generated, such as an f-string's.
/// Source cannot spell `__plenty_` names, so they never belong in a diagnostic.
fn internal(name: &str) -> bool {
    name.starts_with("__plenty_")
}

/// Expanding recursion nests type arguments up to the implementation limits.
/// The start of such a name identifies it; the rest would bury the message.
fn short(name: &str) -> std::borrow::Cow<'_, str> {
    const LIMIT: usize = 96;
    match name.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &name[..end]).into(),
        None => name.into(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Moved on every path reaching the use (`true`) or only on some.
    Moved(bool),
    /// A whole value is used while one of its fields is moved out on every
    /// path (`true`) or only on some.
    PartlyMoved {
        field: String,
        definite: bool,
    },
    /// Never initialized, or already released by scope cleanup.
    Unavailable,
    MovedInLoop,
    Conflict {
        action: &'static str,
        through: Option<String>,
        /// The borrowed place when it differs from the accessed one.
        borrowed: Option<String>,
        exclusive: bool,
    },
    LiveAcrossYield,
    /// A future result waiting on a job that can send to a live receiver.
    BlockedFuture {
        message: String,
    },
    /// A join that a worker waiting on a channel could keep waiting forever.
    BlockedJoin {
        /// Message type shared by the worker and the surviving endpoint.
        message: String,
        worker_sends: bool,
        /// The join belongs to a `with` block exit, not an explicit `join()`.
        automatic: bool,
    },
    /// A join, result wait, or pool shutdown that a worker waiting for a
    /// mutex this function holds could keep waiting forever.
    BlockedLock {
        /// Guarded type of the held mutex and of one the worker can reach.
        element: String,
        wait: Wait,
        /// The wait belongs to the end of a `with` block or of the pool's
        /// scope, not to a call written there.
        automatic: bool,
    },
    /// A pool shutdown that a job waiting to send could keep waiting forever.
    BlockedShutdown {
        /// Message type of the job's sender and the surviving receiver.
        message: String,
        /// The shutdown belongs to the end of the pool's scope, not to
        /// `shutdown()`, `drop()`, or a reassignment.
        automatic: bool,
    },
    /// A join, result wait, pool shutdown, or exit that skips a later
    /// cancel of a token the waited-for work holds (issue #355).
    Uncancelled {
        message: String,
    },
    /// A `lock_when` predicate that can wait, or whose body is not visible.
    /// It runs while the mutex is held, so a wait there could hold the lock
    /// forever, and the waiters it notifies would wait with it.
    WaitingPredicate {
        /// The predicate's function, when the call names one.
        function: Option<String>,
    },
}

/// What a `Kind::BlockedLock` waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    Join,
    Result,
    Shutdown,
}

/// Types that a job accepted by a pool can block on: the message types of
/// the senders it holds unless it cannot wait for anything, and the guarded
/// types of the mutexes it can lock.
#[derive(Clone, Debug, PartialEq)]
enum Hazard {
    Sends(Ty),
    Locks(Ty),
    /// The job holds the token in this slot, or a reference to it, from an
    /// `Op::Tokens` marker (issue #355).
    Cancels(u8),
}

/// The first submission of the job whose hazard `kind` reports.
fn submission(hazards: &[(Hazard, Option<Site>)], kind: &Kind) -> Option<Site> {
    let (Kind::BlockedFuture { message } | Kind::BlockedShutdown { message, .. }) = kind else {
        let Kind::BlockedLock { element, .. } = kind else {
            return None;
        };
        return hazards
            .iter()
            .find(|(hazard, _)| matches!(hazard, Hazard::Locks(t) if t.to_string() == *element))
            .and_then(|(_, at)| *at);
    };
    hazards
        .iter()
        .find(|(hazard, _)| matches!(hazard, Hazard::Sends(t) if t.to_string() == *message))
        .and_then(|(_, at)| *at)
}

/// The source name of a called function, for diagnostics.
fn callee_name(callee: Option<&str>) -> Option<String> {
    callee
        .map(crate::record::method_display)
        .filter(|name| !name.starts_with("__plenty_"))
        .map(str::to_owned)
}

/// Message types and guarded types of `hazards`, in that order.
fn split(hazards: &[(Hazard, Option<Site>)]) -> (Vec<Ty>, Vec<Ty>) {
    let mut sends = Vec::new();
    let mut locks = Vec::new();
    for (hazard, _) in hazards {
        match hazard {
            Hazard::Sends(t) => sends.push(t.clone()),
            Hazard::Locks(t) => locks.push(t.clone()),
            Hazard::Cancels(_) => {}
        }
    }
    (sends, locks)
}

/// A value that leaves the frame only after an exit's joins and pool
/// shutdowns, so the endpoints it holds stay alive through them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InFlight {
    #[default]
    None,
    /// The error that a failing `?` propagates.
    Propagated,
    /// The value of a `return` or of the function's final expression.
    Returned,
    /// A statement's expression that has not finished evaluating.
    Building,
}

/// A rejected operation, the place it touches, and the related source sites.
#[derive(Debug)]
pub struct Error {
    pub kind: Kind,
    /// Binding or field path, absent for a compiler temporary.
    pub place: Option<String>,
    /// The value that holds the surviving endpoint when no binding does.
    /// `place` is then absent.
    pub in_flight: InFlight,
    /// Absent only for operations that carry no source marker.
    pub primary: Option<Site>,
    pub notes: Vec<(Site, String)>,
    pub source: Option<Arc<str>>,
    pub required: Option<Arc<Instantiation>>,
    /// The type of a moved binding, whose reuse is an implicit copy.
    pub copied: Option<Ty>,
    /// Concrete local type used for declaration-level copy guidance.
    copy_hint: Option<Ty>,
    /// The wait or shutdown belongs to a function this call reaches
    /// (issue #349): `Some(None)` when the callee has no source name.
    pub call: Option<Option<String>>,
    shutdown_effect: Option<Arc<calls::Shutdown>>,
}

impl Error {
    fn position(&self, site: Site) -> Position {
        Position {
            file: self.source.clone(),
            line: site.line,
            column: site.column,
        }
    }

    /// What keeps the endpoint that a blocked wait reports alive.
    fn holder(&self) -> String {
        match &self.place {
            Some(place) => format!("`{place}`"),
            None => match self.in_flight {
                InFlight::Propagated => "the error that `?` propagates".into(),
                InFlight::Returned => "the returned value".into(),
                InFlight::Building => "the expression being evaluated".into(),
                InFlight::None => "an unnamed value".into(),
            },
        }
    }
}

impl Error {
    /// The error as reported: at its primary site, or at the use that
    /// required its generic instance.
    pub(crate) fn diagnostic(&self) -> Diagnostic {
        let position = self.primary.map(|site| self.position(site));
        let binding = match &self.place {
            Some(place) if place.contains('.') => format!("field `{place}`"),
            Some(place) => format!("binding `{place}`"),
            None => "temporary value".into(),
        };
        let place = match &self.place {
            Some(place) => format!("`{place}`"),
            None => "a temporary value".into(),
        };
        let call = self.call.as_ref().map(|name| match name {
            Some(name) => format!("this call to `{name}`"),
            None => "this call".to_owned(),
        });
        let result_wait = match &call {
            Some(call) => format!("{call} can wait for the result of"),
            None => "this result() waits for".into(),
        };
        let result_end = if call.is_some() {
            "this call"
        } else {
            "this result wait"
        };
        let shuts_down = |automatic: bool| match &call {
            Some(call)
                if self
                    .shutdown_effect
                    .as_ref()
                    .is_some_and(|effect| effect.assumed()) =>
            {
                format!("{call} is assumed capable of shutting down a pool")
            }
            Some(call) => format!("{call} can shut down a pool"),
            None if automatic => "leaving its scope shuts down this pool".into(),
            None => "this shuts down a pool".into(),
        };
        let message = match &self.kind {
            Kind::Moved(true) => format!("use of moved {binding}"),
            Kind::Moved(false) => format!("use of possibly moved {binding}"),
            Kind::PartlyMoved { field, definite } => format!(
                "use of partly moved {binding}: `{field}` is moved{}; \
                 assign `{field}` before using {place} as a whole",
                if *definite { "" } else { " on some paths" }
            ),
            Kind::Unavailable => format!("use of moved or uninitialized {binding}"),
            Kind::MovedInLoop => format!(
                "{place} is moved in a loop, so the next iteration would use a moved value; \
                 reinitialize it before continuing"
            ),
            Kind::Conflict {
                action,
                through,
                borrowed,
                exclusive,
            } => format!(
                "conflicting borrow: cannot {action} {place}{} while {} is {}borrowed",
                through
                    .as_ref()
                    // A compiler-held binding has no name the user wrote.
                    .filter(|name| !name.starts_with('$'))
                    .map(|name| format!(" (through `{name}`)"))
                    .unwrap_or_default(),
                match borrowed {
                    Some(borrowed) => format!("`{borrowed}`"),
                    None => "it".into(),
                },
                if *exclusive { "exclusively " } else { "" }
            ),
            Kind::LiveAcrossYield => {
                format!("a borrow of {place} cannot remain live across yield")
            }
            Kind::BlockedFuture { message } => format!(
                "{result_wait} a job that holds `Sender[{message}]` while \
                 {} still holds `Receiver[{message}]`: a full queue could block \
                 the job's send, and {result_end}, forever",
                if self.in_flight == InFlight::None {
                    place
                } else {
                    self.holder()
                }
            ),
            Kind::BlockedJoin {
                message,
                worker_sends,
                automatic,
            } => format!(
                "{} a task whose worker holds `{}[{message}]` while {} still holds \
                 `{}[{message}]`: {} could block the worker's {}, and \
                 this join, forever",
                if *automatic {
                    "leaving this `with` block joins"
                } else {
                    "this join waits for"
                },
                if *worker_sends { "Sender" } else { "Receiver" },
                self.holder(),
                if *worker_sends { "Receiver" } else { "Sender" },
                if *worker_sends {
                    "a full queue"
                } else {
                    "an empty queue"
                },
                if *worker_sends { "send" } else { "receive" },
            ),
            Kind::BlockedLock {
                element,
                wait: Wait::Join,
                automatic,
            } => format!(
                "{} a task whose worker can lock a `Mutex[{element}]` while this function \
                 holds a lock on a `Mutex[{element}]`: the worker could wait for that lock, \
                 and this join, forever",
                if *automatic {
                    "leaving this `with` block joins"
                } else {
                    "this join waits for"
                },
            ),
            Kind::BlockedLock {
                element,
                wait: Wait::Result,
                ..
            } => format!(
                "{result_wait} a job that can lock a `Mutex[{element}]` while this \
                 function holds a lock on a `Mutex[{element}]`: the job could wait for that \
                 lock, and {result_end}, forever"
            ),
            Kind::BlockedLock {
                element,
                wait: Wait::Shutdown,
                automatic,
            } => format!(
                "{} after a job that can lock a `Mutex[{element}]` was submitted, while this \
                 function holds a lock on a `Mutex[{element}]`: the job could wait for that \
                 lock, and the shutdown, forever",
                shuts_down(*automatic),
            ),
            Kind::BlockedShutdown { message, automatic } => format!(
                "{} after a job that holds `Sender[{message}]` was submitted, while {} still \
                 holds `Receiver[{message}]`: a full queue could block the job's send, and the \
                 shutdown, forever",
                shuts_down(*automatic),
                self.holder()
            ),
            Kind::Uncancelled { message } => message.clone(),
            Kind::WaitingPredicate {
                function: Some(function),
            } => format!(
                "the `lock_when` predicate `{function}` can wait, lock a mutex, or call a \
                 function whose body is not known here; it runs while the mutex is locked"
            ),
            Kind::WaitingPredicate { function: None } => "the `lock_when` predicate can wait, \
                 lock a mutex, or call a function whose body is not known here; it runs while \
                 the mutex is locked"
                .to_owned(),
        };
        let explained =
            self.required
                .as_ref()
                .zip(self.copied.as_ref())
                .and_then(|(required, ty)| {
                    required.explain(position.as_ref(), &message, &Demand::Copy(ty.clone(), ""))
                });
        let mut diagnostic = match (&self.required, explained) {
            (_, Some(explained)) => explained,
            (Some(required), None) => required.report(position.as_ref(), &message),
            (None, None) => Diagnostic::new(position, message),
        };
        for (site, note) in &self.notes {
            let at = self.position(*site);
            diagnostic.message += &format!("\n  {at}: note: {note}");
        }
        if let Some(Ty::Enum(enumeration)) = &self.copy_hint
            && !enumeration.get().copy
            && enumeration
                .get()
                .variants
                .iter()
                .flat_map(|v| &v.fields)
                .all(|ty| !ty.affine())
        {
            diagnostic.message += &format!(
                "\n  note: enum `{}` moves by default; declare it `@copy` to make copying part of its contract",
                enumeration.display_name()
            );
        }
        if let Some(effect) = &self.shutdown_effect {
            effect.explain(&mut diagnostic.message);
        }
        diagnostic
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.diagnostic().fmt(f)
    }
}

impl std::error::Error for Error {}

// Boxed so that the common success path does not carry a diagnostic-sized value.
type Result<T> = std::result::Result<T, Box<Error>>;

#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Owned,
    /// Never initialized, or released by scope cleanup.
    Unset,
    /// `definite` is false when only some paths reaching here moved the value.
    Moved {
        at: Option<Site>,
        definite: bool,
    },
}
type State = Vec<Slot>;

fn exclusive_view_class(ty: &Ty) -> bool {
    matches!(ty, Ty::Class(class) if class
        .get()
        .fields
        .iter()
        .any(|(_, field)| matches!(field, Ty::Ref(_, true) | Ty::View(_, true))))
}

/// Marks a loan path step as a list element rather than a field. Distinct
/// literal indices denote distinct elements, so their paths diverge. View
/// ranges and elements at unknown indices are element steps too (`paths`).
pub const ELEMENT: usize = 1 << (usize::BITS - 1);

#[derive(Clone, Debug, PartialEq)]
pub struct Loan {
    pub id: usize,
    pub root: u8,
    /// Statically known field projections; an empty path covers the whole root.
    /// A list element at a nonnegative literal index `k` is `ELEMENT | k`;
    /// see `paths` for elements at unknown indices and view ranges.
    pub fields: Vec<usize>,
    /// Calls expose an origin, not a field mapping. Descendants must retain its footprint.
    pub precise: bool,
    pub mutable: bool,
    pub parent: Option<usize>,
    /// Diagnostic-only source reference used for this reborrow.
    pub through: Option<u8>,
    /// Diagnostic-only named reference holding this loan, if any.
    pub binding: Option<u8>,
    /// Diagnostic-only: held by a `mut` reference binding, which widens the
    /// loan so the binding can be retargeted within its first place.
    pub retargetable: bool,
    /// Borrowing an environment keeps all references stored inside it live.
    pub dependencies: Vec<usize>,
    /// The declaration loan of a `mut` holder that started empty, or the
    /// join loan of an `if` or `match` value, when this loan is one assigned
    /// to it. Every use of that loan or a loan derived
    /// from it keeps all such assigned loans live, whatever their order in
    /// the body, since a loop can carry any of them to any use. An
    /// assignment may run on only some paths, so the loan is live only where
    /// some path created it.
    ///
    /// Each arm of an `if` or `match` value ends the other arms' loans after
    /// its own value with `EndLoan`, so a use of the join keeps only the loan
    /// of the arm that ran on that path. The end is ignored where the join or
    /// a loan derived from it is live, since that value may come from an
    /// earlier evaluation, as in a loop, and hold any arm's loan. A repeated
    /// arm definition likewise cannot reset its older loan while a descendant
    /// of that join is live.
    pub holder: Option<Assigned>,
}
/// The holder a loan was assigned to: see [`Loan::holder`]. One field, so
/// [`Op`](crate::op::Op) stays small.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Assigned {
    /// The holder's declaration loan.
    pub holder: usize,
    /// How the loan joined the holder.
    pub kind: Joined,
}

/// How a loan joined the holder it is [`Assigned`] to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Joined {
    /// Assigned to a `mut` holder that started empty.
    Assignment,
    /// The value of an `if` or `match` arm; the holder is that expression's
    /// join loan, and each arm ends the others' loans.
    Arm,
    /// The final value of a `with` suite, live through the manager exit.
    With,
    /// The payload or the default of `unwrap_or`; the holder is its result's
    /// join loan.
    Fallback,
    /// An [`Self::Arm`] of the `match` that this method with a borrowed
    /// payload lowers to.
    Method(Adapter),
}

/// A sum method that lowers to a `match` for a borrowed payload. An enum, not
/// the name, keeps [`Joined`] and so [`crate::op::Op`] small.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Adapter {
    MapOr,
    MapOrElse,
    UnwrapOrElse,
}

impl Adapter {
    pub fn name(self) -> &'static str {
        match self {
            Self::MapOr => "map_or",
            Self::MapOrElse => "map_or_else",
            Self::UnwrapOrElse => "unwrap_or_else",
        }
    }
}
/// Live loan ids, sorted ascending: the order in which conflicts are tried.
/// Liveness revisits every node until nothing changes, so a set is rebuilt in
/// a reused buffer and copied only when it differs; a `BTreeSet` per visit
/// made allocation the checker's main cost.
#[derive(Clone, Default, PartialEq)]
struct Live(Vec<usize>);

impl Live {
    fn insert(&mut self, id: usize) -> bool {
        match self.0.binary_search(&id) {
            Ok(_) => false,
            Err(at) => {
                self.0.insert(at, id);
                true
            }
        }
    }

    fn remove(&mut self, id: &usize) {
        if let Ok(at) = self.0.binary_search(id) {
            self.0.remove(at);
        }
    }

    fn contains(&self, id: &usize) -> bool {
        self.0.binary_search(id).is_ok()
    }

    fn union(&mut self, other: &Live, scratch: &mut Vec<usize>) {
        if other.0.is_empty() {
            return;
        }
        if self.0.is_empty() {
            self.0.extend_from_slice(&other.0);
            return;
        }
        scratch.clear();
        let (mut a, mut b) = (self.0.iter().peekable(), other.0.iter().peekable());
        while let (Some(&&x), Some(&&y)) = (a.peek(), b.peek()) {
            scratch.push(x.min(y));
            if x <= y {
                a.next();
            }
            if y <= x {
                b.next();
            }
        }
        scratch.extend(a.chain(b));
        std::mem::swap(&mut self.0, scratch);
    }
}

#[derive(Default)]
struct Loop {
    entry: State,
    breaks: Vec<State>,
    /// The state at each path back to the condition: the body's end and
    /// each `continue`.
    backedges: Vec<State>,
}

struct Checker<'a, 'p> {
    body: &'a [Op],
    program: &'a Program<'p>,
    locals: &'a [Ty],
    parameters: usize,
    origins: &'a Origins,
    /// What a job submitted by operations already checked can block on,
    /// each with its first submission. Jobs are not matched to pools, and one
    /// is never assumed to have finished.
    submitted: RefCell<Vec<(Hazard, Option<Site>)>>,
    futures: futures::Futures,
    /// The error that a failing `?` holds, and the `?` site, while its
    /// cleanup joins tasks and shuts pools down. The error leaves the frame
    /// only after that cleanup, so its endpoints are as live as a binding's.
    /// An error erased into `Failure` is dropped before the cleanup.
    propagating: RefCell<Option<(Ty, Option<Site>)>>,
    /// Endpoint-holding slots that the value of the exit being checked
    /// moved, each with its `return` or final expression site. The frontend
    /// names them in `Op::Returning`; an exited path forgets them.
    returning: RefCell<Vec<(u8, Site)>>,
    /// Endpoint-holding slots that the statement-level values under
    /// construction moved, from `Op::Building`, each with its expression's
    /// site, and the length of that list where each open statement began.
    building: RefCell<Vec<(u8, Site)>>,
    statements: RefCell<Vec<usize>>,
    /// For each enclosing `checked:` block, innermost last: the state on
    /// each failing `CheckedArith`'s path, after its cleanup, which joins
    /// the state after the block.
    escapes: RefCell<Vec<Vec<State>>>,
    /// Each field path that moves out of an owned binding. Field `k` has slot
    /// `locals.len() + k` in a `State`, so joins and loops treat it like a
    /// binding of its own.
    fields: Vec<(u8, Arc<[usize]>)>,
    /// The place each precise loan covers, for an access through it.
    places: HashMap<usize, (u8, Vec<usize>)>,
    /// How many wait checks have read binding state so far. A loop body that
    /// read none needs no second pass from a weaker entry state.
    state_waits: std::cell::Cell<usize>,
    /// A binding can hold a receiver or the function takes a lock, so a
    /// call's own pool shutdown can wait for this frame (issue #860).
    holds_waited: std::cell::OnceCell<bool>,
    /// Slots marked by `Op::CallerReferent`, as a bitset over `u8` slots.
    caller_referents: [u64; 4],
}

#[cfg_attr(feature = "profile", hotpath::measure)]
pub fn check(
    ops: &[Op],
    locals: &[Ty],
    parameters: usize,
    origins: &Origins,
    program: &Program,
) -> Result<()> {
    let fields = moved_fields(ops);
    let checker = Checker {
        body: ops,
        program,
        locals,
        parameters,
        origins,
        submitted: RefCell::default(),
        propagating: RefCell::default(),
        returning: RefCell::default(),
        building: RefCell::default(),
        statements: RefCell::default(),
        escapes: RefCell::default(),
        places: if fields.is_empty() {
            HashMap::default()
        } else {
            loan_places(ops)
        },
        fields,
        state_waits: Default::default(),
        holds_waited: Default::default(),
        caller_referents: caller_referents(ops),
        futures: crate::profile_block!(
            "ownership::prepare_futures",
            futures::Futures::new(ops, locals.len(), program)
        ),
    };
    let mut state = crate::profile_block!(
        "ownership::initialize_state",
        (0..locals.len())
            .map(|i| {
                if i < parameters {
                    Slot::Owned
                } else {
                    Slot::Unset
                }
            })
            .chain(checker.fields.iter().map(|_| Slot::Owned))
            .collect()
    );
    crate::profile_block!("ownership::check_moves", {
        if checker.sequence(ops, &mut state, &mut Vec::new(), None)? {
            checker.release(&mut state, None)?;
        }
    });
    crate::profile_block!("ownership::check_cancels", cancel::check(&checker))?;
    checker.loans(ops)
}

/// The distinct field paths that move out of owned bindings in `ops`.
fn moved_fields(ops: &[Op]) -> Vec<(u8, Arc<[usize]>)> {
    let mut fields: Vec<(u8, Arc<[usize]>)> = Vec::new();
    in_body(ops, &mut |op| {
        if let Op::FieldMove(FieldMove::Out(root, path)) = op
            && !fields.iter().any(|(r, p)| r == root && p == path)
        {
            fields.push((*root, path.clone()));
        }
    });
    fields
}

/// Push the types of the parts of a `ty` value that remain after the fields
/// at `moved` paths move out: a class with a moved field contributes its
/// other fields, each with the moves inside it removed.
fn unmoved(ty: &Ty, moved: &[&[usize]], parts: &mut Vec<Ty>) {
    if moved.iter().any(|path| path.is_empty()) {
        return;
    }
    let Ty::Class(class) = ty else {
        parts.push(ty.clone());
        return;
    };
    if moved.is_empty() {
        parts.push(ty.clone());
        return;
    }
    for (index, (_, field)) in class.get().fields.iter().enumerate() {
        let inside: Vec<&[usize]> = moved
            .iter()
            .filter(|path| path[0] == index)
            .map(|path| &path[1..])
            .collect();
        unmoved(field, &inside, parts);
    }
}

/// The binding and field path that each precise loan in `ops` covers.
fn loan_places(ops: &[Op]) -> HashMap<usize, (u8, Vec<usize>)> {
    let mut places = HashMap::default();
    in_body(ops, &mut |op| {
        if let Op::Loan(loan) = op {
            let fields = if loan.precise {
                loan.fields.clone()
            } else {
                Vec::new()
            };
            places.insert(loan.id, (loan.root, fields));
        }
    });
    places
}

/// Visit every operation of one function body, without nested definitions,
/// whose slots and loans are numbered separately.
fn in_body(ops: &[Op], visit: &mut impl FnMut(&Op)) {
    for op in ops {
        visit(op);
        match op {
            Op::Match(arms) => arms.iter().for_each(|arm| in_body(&arm.body, visit)),
            Op::Loop { condition, body } => {
                in_body(condition, visit);
                in_body(body, visit);
            }
            Op::If {
                then,
                elifs,
                otherwise,
            } => {
                in_body(then, visit);
                for arm in elifs.iter() {
                    in_body(&arm.condition, visit);
                    in_body(&arm.body, visit);
                }
                in_body(otherwise, visit);
            }
            Op::Try { cleanup, .. } | Op::CheckedArith { cleanup, .. } => in_body(cleanup, visit),
            Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                in_body(body, visit)
            }
            _ => {}
        }
    }
}

/// A value is owned after a join only if every continuing path owns it. One
/// moving path is kept as the move to report.
fn merge(states: &[State], into: &mut State) {
    let Some(first) = states.first() else {
        return;
    };
    *into = first.clone();
    for (i, slot) in into.iter_mut().enumerate() {
        let owned = states.iter().filter(|s| s[i] == Slot::Owned).count();
        if owned == states.len() {
            continue;
        }
        // A value moved on only some paths into one state is still owned on
        // the others after the merge.
        let definite = !states.iter().any(|s| {
            matches!(
                s[i],
                Slot::Owned
                    | Slot::Moved {
                        definite: false,
                        ..
                    }
            )
        });
        *slot = states
            .iter()
            .find_map(|s| match s[i] {
                Slot::Moved { at, .. } => Some(Slot::Moved { at, definite }),
                _ => None,
            })
            .unwrap_or(Slot::Unset);
    }
}

/// The statement whose inline cleanup `rest` continues, when it leaves the
/// block early. Cleanup at the end of a block is followed by other source or
/// by nothing.
fn early_exit(rest: &[Op], written: Option<Site>) -> Option<&'static str> {
    let moved_on = rest
        .iter()
        .any(|op| matches!(op, Op::Site(site) if !site.scope_end && Some(*site) != written));
    match rest.last() {
        _ if moved_on => None,
        Some(Op::Return) => Some("`return`"),
        Some(Op::Break) => Some("`break`"),
        Some(Op::Continue) => Some("`continue`"),
        _ => None,
    }
}

/// Name the early exit that reaches a rejected automatic join or shutdown.
/// Either is reported where its task or pool starts, which need not be near
/// the exit.
fn leaving(mut error: Box<Error>, at: Option<Site>, exit: Option<&str>) -> Box<Error> {
    let (Some(at), Some(exit)) = (at, exit) else {
        return error;
    };
    let note = match error.kind {
        Kind::BlockedJoin {
            automatic: true, ..
        }
        | Kind::BlockedLock {
            wait: Wait::Join,
            automatic: true,
            ..
        } => format!("{exit} leaves the block here"),
        Kind::BlockedShutdown {
            automatic: true, ..
        }
        | Kind::BlockedLock {
            wait: Wait::Shutdown,
            automatic: true,
            ..
        } => format!("{exit} leaves the pool's scope here"),
        _ => return error,
    };
    error.notes.push((at, note));
    error
}

/// The marker in force once `ops` have run, which a body following them
/// inherits. Markers inside nested bodies do not reach their parent sequence.
pub(crate) fn site_after(ops: &[Op], inherited: Option<Site>) -> Option<Site> {
    ops.iter()
        .rev()
        .find_map(|op| match op {
            Op::Site(site) => Some(*site),
            _ => None,
        })
        .or(inherited)
}

#[derive(Default)]
enum Successors {
    #[default]
    None,
    One([usize; 1]),
    Two([usize; 2]),
    Many(Box<[usize]>),
}

impl Successors {
    fn as_slice(&self) -> &[usize] {
        match self {
            Self::None => &[],
            Self::One(edges) => edges,
            Self::Two(edges) => edges,
            Self::Many(edges) => edges,
        }
    }
}

#[cfg(test)]
mod graph_tests;

#[derive(Default)]
struct Node<'a> {
    /// Borrowed from the body: cloning every operation dominated the graph's cost.
    op: Option<&'a Op>,
    // Only a match with more than two arms needs separate edge storage.
    successors: Successors,
    site: Option<Site>,
}

/// Flatten structured operations to an access CFG. Backedges and early exits are
/// explicit, so liveness reaches a fixed point rather than guessing at loop uses.
fn graph<'a>(
    ops: &'a [Op],
    inherited: Option<Site>,
    next: usize,
    targets: Option<(usize, usize)>,
    // Where a failing `CheckedArith` goes after its cleanup: the node after
    // the innermost `checked:` block.
    escape: Option<usize>,
    nodes: &mut Vec<Node<'a>>,
) -> usize {
    // Nodes are built back to front, but a marker applies to what follows it.
    let mut current = inherited;
    let sites: Vec<_> = ops
        .iter()
        .map(|op| {
            if let Op::Site(site) = op {
                current = Some(*site);
            }
            current
        })
        .collect();
    let mut next = next;
    for (op, site) in ops.iter().zip(sites).rev() {
        match op {
            Op::Site(_) | Op::CallerSite(_) | Op::Returning(..) | Op::Leaving | Op::Building(_) => {
                continue;
            }
            Op::Try { cleanup, .. } => {
                let failure = graph(cleanup, site, 0, None, None, nodes);
                nodes.push(Node {
                    op: None,
                    successors: Successors::Two([next, failure]),
                    site,
                });
            }
            Op::Match(arms) => {
                let mut entry = |arm: &'a crate::op::MatchArm| {
                    graph(&arm.body, site, next, targets, escape, nodes)
                };
                let successors = match arms.as_ref() {
                    [] => Successors::None,
                    [arm] => Successors::One([entry(arm)]),
                    [first, second] => Successors::Two([entry(first), entry(second)]),
                    _ => Successors::Many(arms.iter().map(entry).collect()),
                };
                nodes.push(Node {
                    op: None,
                    successors,
                    site,
                });
            }
            Op::If {
                then,
                elifs,
                otherwise,
            } => {
                // (marker entering the condition, marker entering the body)
                let mut entering = site;
                let markers: Vec<_> = elifs
                    .iter()
                    .map(|arm| {
                        let before = entering;
                        entering = site_after(&arm.condition, before);
                        (before, entering)
                    })
                    .collect();
                let mut fall = graph(otherwise, entering, next, targets, escape, nodes);
                for (arm, (before, after)) in elifs.iter().zip(markers).rev() {
                    let body = graph(&arm.body, after, next, targets, escape, nodes);
                    nodes.push(Node {
                        op: None,
                        successors: Successors::Two([body, fall]),
                        site: after,
                    });
                    fall = graph(
                        &arm.condition,
                        before,
                        nodes.len() - 1,
                        targets,
                        escape,
                        nodes,
                    );
                }
                let then = graph(then, site, next, targets, escape, nodes);
                nodes.push(Node {
                    op: None,
                    successors: Successors::Two([then, fall]),
                    site,
                });
            }
            Op::Loop { condition, body } => {
                let header = nodes.len();
                nodes.push(Node::default());
                let body = graph(body, site, header, Some((header, next)), escape, nodes);
                let branch = nodes.len();
                nodes.push(Node {
                    op: None,
                    successors: Successors::Two([body, next]),
                    site,
                });
                let test = graph(condition, site, branch, targets, escape, nodes);
                nodes[header].successors = Successors::One([test]);
                next = header;
                continue;
            }
            Op::CheckedArith { cleanup, .. } => {
                let escape = escape.expect("checked arithmetic outside a checked block");
                let failure = graph(cleanup, site, escape, None, None, nodes);
                nodes.push(Node {
                    op: None,
                    successors: Successors::Two([next, failure]),
                    site,
                });
            }
            Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                next = graph(body, site, next, targets, Some(next), nodes);
                continue;
            }
            Op::Break => nodes.push(Node {
                op: None,
                successors: Successors::One([targets.expect("checked loop").1]),
                site,
            }),
            Op::Continue => nodes.push(Node {
                op: None,
                successors: Successors::One([targets.expect("checked loop").0]),
                site,
            }),
            // The caller has exited, but its caller can still be waiting
            // for a collector operation reached by this tail call.
            Op::TailCall(_) => nodes.push(Node {
                op: Some(op),
                site,
                ..Node::default()
            }),
            Op::Return | Op::TailCallIndirect(_) | Op::Unreachable => nodes.push(Node::default()),
            _ => nodes.push(Node {
                op: Some(op),
                successors: Successors::One([next]),
                site,
            }),
        }
        next = nodes.len() - 1;
    }
    next
}

impl Checker<'_, '_> {
    fn error(&self, kind: Kind, place: Option<String>, primary: Option<Site>) -> Box<Error> {
        Box::new(Error {
            kind,
            place,
            in_flight: InFlight::None,
            primary,
            notes: Vec::new(),
            source: self.origins.source.clone(),
            required: self.origins.required.clone(),
            copied: None,
            copy_hint: None,
            call: None,
            shutdown_effect: None,
        })
    }

    /// Render a binding and, for a precise loan, its field path. An imprecise
    /// origin covers the whole binding, so no field path is invented for it.
    fn place(&self, root: u8, fields: &[usize], precise: bool) -> Option<String> {
        let mut path = self
            .origins
            .names
            .get(root as usize)?
            .as_deref()?
            .to_owned();
        if !precise {
            return Some(path);
        }
        let mut ty = self.locals.get(root as usize).cloned();
        for &index in fields {
            while let Some(Ty::Ref(inner, _) | Ty::Box(inner) | Ty::Shared(inner)) = &ty {
                ty = Some((**inner).clone());
            }
            if let Some((start, stop)) = paths::range_bounds(index) {
                let bound = |bound| match bound {
                    Bound::Open => String::new(),
                    Bound::Literal(v) => v.to_string(),
                    Bound::Binding(slot) | Bound::Mutable(slot) => self
                        .origins
                        .names
                        .get(slot as usize)
                        .cloned()
                        .flatten()
                        .map_or_else(|| "_".into(), |name| name.to_string()),
                    Bound::Computed => "_".into(),
                };
                path.push_str(&format!("[{}:{}]", bound(start), bound(stop)));
                continue;
            }
            ty = match &ty {
                // An element at an unknown index has no source path.
                _ if index == ANY_ELEMENT => break,
                Some(Ty::List(element) | Ty::View(element, _)) if index & ELEMENT != 0 => {
                    path.push_str(&format!("[{}]", index & !ELEMENT));
                    Some((**element).clone())
                }
                Some(Ty::Class(class)) => {
                    let Some((name, field)) = class.get().fields.get(index).cloned() else {
                        break;
                    };
                    // A `@storage` value's elements are written `xs[i]`,
                    // without its private storage field. Its other private
                    // stores, such as a `StaticDict`'s values, have no
                    // source path, so the value itself is named.
                    if class.get().storage && index != 0 && name.starts_with('_') {
                        break;
                    }
                    if !(index == 0 && class.get().storage) {
                        path.push('.');
                        path.push_str(&name);
                    }
                    Some(field)
                }
                Some(Ty::Enum(t)) if t.tuple() => {
                    let Some(field) = t.get().variants[0].fields.get(index).cloned() else {
                        break;
                    };
                    path.push_str(&format!("[{index}]"));
                    Some(field)
                }
                // A matched payload has no source path of its own.
                _ => break,
            };
        }
        Some(path)
    }

    /// The place a state slot stands for: a binding, or a moved field path.
    fn slot_place(&self, slot: usize) -> Option<String> {
        match slot.checked_sub(self.locals.len()) {
            Some(field) => {
                let (root, path) = &self.fields[field];
                self.place(*root, path, true)
            }
            None => self.place(slot as u8, &[], false),
        }
    }

    /// Reject a use of `path` in binding `root` that overlaps a moved field:
    /// the field itself or a place inside it, and when `whole` holds, also a
    /// value containing it.
    fn fields_available(
        &self,
        root: u8,
        path: &[usize],
        whole: bool,
        state: &State,
        site: Option<Site>,
    ) -> Result<()> {
        for (k, (field_root, moved)) in self.fields.iter().enumerate() {
            let slot = self.locals.len() + k;
            let Slot::Moved { at, definite } = state[slot] else {
                continue;
            };
            if *field_root != root || !(path.starts_with(moved) || whole && moved.starts_with(path))
            {
                continue;
            }
            let field = self.place(root, moved, true);
            let mut error = if path.starts_with(moved) {
                self.error(Kind::Moved(definite), field.clone(), site)
            } else {
                self.error(
                    Kind::PartlyMoved {
                        field: field.clone().unwrap_or_default(),
                        definite,
                    },
                    self.place(root, path, true),
                    site,
                )
            };
            if let (Some(at), Some(field)) = (at, field) {
                error.notes.push((
                    at,
                    if definite {
                        format!("`{field}` is moved here")
                    } else {
                        format!("`{field}` is moved here on some paths")
                    },
                ));
            }
            return Err(error);
        }
        Ok(())
    }

    /// Assigning binding `root`, or the field at `path` in it, initializes
    /// every moved field inside.
    fn initialize_fields(&self, root: u8, path: &[usize], state: &mut State) {
        for (k, (field_root, moved)) in self.fields.iter().enumerate() {
            if *field_root == root && moved.starts_with(path) {
                state[self.locals.len() + k] = Slot::Owned;
            }
        }
    }

    /// The place a `BorrowLocal` at `index` covers, from the loan fact just
    /// before it. Without a precise fact it covers the whole binding.
    fn borrowed_path<'o>(&self, ops: &'o [Op], index: usize, root: u8) -> &'o [usize] {
        let fact = ops[..index]
            .iter()
            .rev()
            .find(|op| !matches!(op, Op::Site(_) | Op::CallerSite(_)));
        match fact {
            Some(Op::Loan(loan)) if loan.root == root && loan.precise => &loan.fields,
            _ => &[],
        }
    }

    fn unavailable(&self, slot: u8, state: &State, site: Option<Site>) -> Box<Error> {
        let place = self.place(slot, &[], false);
        match state.get(slot as usize) {
            Some(Slot::Moved { at, definite }) => {
                let mut error = self.error(Kind::Moved(*definite), place.clone(), site);
                error.copy_hint = self.locals.get(slot as usize).cloned();
                error.copied = self
                    .origins
                    .parameter_values
                    .get(slot as usize)
                    .cloned()
                    .flatten();
                if let (Some(at), Some(place)) = (at, place) {
                    error.notes.push((
                        *at,
                        if *definite {
                            format!("`{place}` is moved here")
                        } else {
                            format!("`{place}` is moved here on some paths")
                        },
                    ));
                }
                error
            }
            _ => self.error(Kind::Unavailable, place, site),
        }
    }

    /// Where a slot first receives its value. Computed only to render a note.
    fn bound(&self, slot: usize) -> Option<Site> {
        let mut nodes = vec![Node::default()];
        graph(self.body, None, 0, None, None, &mut nodes);
        nodes
            .iter()
            .filter(|node| match &node.op {
                Some(Op::StoreLocal(i) | Op::Thread(ThreadOp::Start(_, i, _))) => {
                    *i as usize == slot
                }
                _ => false,
            })
            .filter_map(|node| node.site)
            .min_by_key(|site| (site.line, site.column))
    }

    /// The error for a wait on a thread that can send one of `sends` while a
    /// live binding can hold the matching receiver, with a note per holder.
    /// Nothing but the last receiver's drop releases a thread waiting for queue
    /// space. Endpoints are matched by type, so this neither identifies queues
    /// nor proves a wait completes. `advice` says how to release an owned holder.
    fn blocked(
        &self,
        sends: &[Ty],
        state: &State,
        site: Option<Site>,
        kind: impl Fn(String) -> Kind,
        advice: impl Fn(Option<&str>) -> String,
    ) -> Option<Box<Error>> {
        self.blocked_endpoints(sends, true, state, site, kind, advice)
    }

    /// The types of the parts of `slot`'s value that its fields' moves leave
    /// in place (issue #794). A field moved out on every path is gone. With
    /// `possibly`, a field moved on only some paths still counts.
    fn remaining(&self, slot: usize, state: &State, possibly: bool) -> Vec<Ty> {
        let moved: Vec<&[usize]> = self
            .fields
            .iter()
            .enumerate()
            .filter(|(k, (root, _))| {
                *root as usize == slot
                    && match state[self.locals.len() + k] {
                        Slot::Moved { definite, .. } => definite || !possibly,
                        _ => false,
                    }
            })
            .map(|(_, (_, path))| &path[..])
            .collect();
        let mut parts = Vec::new();
        unmoved(&self.locals[slot], &moved, &mut parts);
        parts
    }

    /// Match the worker's endpoints against live owners of the opposite side.
    fn blocked_endpoints(
        &self,
        messages: &[Ty],
        worker_sends: bool,
        state: &State,
        site: Option<Site>,
        kind: impl Fn(String) -> Kind,
        advice: impl Fn(Option<&str>) -> String,
    ) -> Option<Box<Error>> {
        if messages.is_empty() {
            return None;
        }
        self.state_waits.set(self.state_waits.get() + 1);
        let mut error: Option<Box<Error>> = None;
        for (slot, owned) in state.iter().enumerate().take(self.locals.len()) {
            let partly = match owned {
                Slot::Owned => false,
                Slot::Moved {
                    definite: false, ..
                } => true,
                _ => continue,
            };
            // A borrowed parameter's owner is alive for the whole call.
            let parameter = slot < self.parameters;
            let find = |parts: Vec<Ty>| {
                endpoints(parts, !worker_sends, parameter)
                    .into_iter()
                    .find(|message| messages.contains(message))
            };
            // A field moved out on every path no longer holds its endpoints;
            // one moved on only some paths still holds them on the others.
            let (message, partly) = match find(self.remaining(slot, state, false)) {
                Some(message) => (message, partly),
                None => match find(self.remaining(slot, state, true)) {
                    Some(message) => (message, true),
                    None => continue,
                },
            };
            let place = self.place(slot as u8, &[], false);
            let name = match &place {
                Some(place) => format!("`{place}`"),
                None => "this value".into(),
            };
            let at = self.bound(slot);
            let first = error.is_none();
            let error = error
                .get_or_insert_with(|| self.error(kind(message.to_string()), place.clone(), site));
            let endpoint = if worker_sends { "Receiver" } else { "Sender" };
            let holds = format!(
                "{name} {}holds `{endpoint}[{message}]`{}",
                if first { "" } else { "also " },
                if partly { " on some paths" } else { "" }
            );
            let advice = if matches!(self.locals[slot], Ty::Ref(..)) {
                format!(
                    "its owner outlives this call, so take the {} by value",
                    endpoint.to_lowercase()
                )
            } else {
                advice(place.as_deref())
            };
            if let Some(at) = at.or(site) {
                error.notes.push((at, format!("{holds}; {advice}")));
            }
        }
        let returning = self.returning.borrow();
        let building = self.building.borrow();
        let in_flight = returning
            .iter()
            .map(|entry| (entry, InFlight::Returned))
            .chain(building.iter().map(|entry| (entry, InFlight::Building)));
        for (&(slot, at), holder) in in_flight {
            // A binding that still owns its value on some path is reported
            // above as a holder.
            if matches!(
                state.get(slot as usize),
                Some(
                    Slot::Owned
                        | Slot::Moved {
                            definite: false,
                            ..
                        }
                )
            ) {
                continue;
            }
            let parameter = (slot as usize) < self.parameters;
            let Some(message) = endpoints(
                [self.locals[slot as usize].clone()],
                !worker_sends,
                parameter,
            )
            .into_iter()
            .find(|message| messages.contains(message)) else {
                continue;
            };
            let first = error.is_none();
            let error = error.get_or_insert_with(|| {
                let mut error = self.error(kind(message.to_string()), None, site);
                error.in_flight = holder;
                error
            });
            let endpoint = if worker_sends { "Receiver" } else { "Sender" };
            let moved = self
                .place(slot, &[], false)
                .map(|place| format!(", moved from `{place}`,"))
                .unwrap_or_default();
            let also = if first { "" } else { "also " };
            let note = if holder == InFlight::Returned {
                let advice = match error.kind {
                    Kind::BlockedShutdown {
                        automatic: true, ..
                    } => "drop the endpoint before the pool's scope ends instead of returning it",
                    Kind::BlockedJoin {
                        automatic: true, ..
                    } => "drop the endpoint before the block ends instead of returning it",
                    // The wait is part of the returned expression itself.
                    _ => "wait before moving the endpoint into the returned value",
                };
                format!(
                    "the value returned here {also}holds `{endpoint}[{message}]`{moved} until \
                     this function returns; {advice}"
                )
            } else {
                let advice = match error.kind {
                    // The cleanup of a `match` case whose value holds it.
                    Kind::BlockedShutdown {
                        automatic: true, ..
                    } => "use the endpoint outside the pool's scope",
                    Kind::BlockedJoin {
                        automatic: true, ..
                    } => "use the endpoint outside the task's block",
                    _ => "wait in an earlier statement, before moving the endpoint",
                };
                format!(
                    "the expression here {also}holds `{endpoint}[{message}]`{moved} until \
                     the statement completes; {advice}"
                )
            };
            error.notes.push((at, note));
        }
        if let Some((residual, at)) = &*self.propagating.borrow()
            && let Some(message) = endpoints([residual.clone()], !worker_sends, false)
                .into_iter()
                .find(|message| messages.contains(message))
        {
            let first = error.is_none();
            let error = error.get_or_insert_with(|| {
                let mut error = self.error(kind(message.to_string()), None, site);
                error.in_flight = InFlight::Propagated;
                error
            });
            let endpoint = if worker_sends { "Receiver" } else { "Sender" };
            // A failed job start keeps the job, including owned named
            // arguments, for retry. `drop_job()` drops it at the start
            // instead. `Failure` erasure is the last resort.
            let advice = match residual {
                Ty::Enum(t) if t.name.starts_with("SpawnError[") => {
                    "call `drop_job()` on the start, which drops the job before `?` \
                         returns; `Failure` also drops the job, as a last resort"
                }
                Ty::Enum(t) if t.name.starts_with("SubmitError[") => {
                    "call `drop_job()` on the submission, which drops the job before `?` \
                         returns; `Failure` also drops the job, as a last resort"
                }
                _ => "propagate `Failure`, which drops the error first",
            };
            if let Some(at) = at.or(site) {
                error.notes.push((
                    at,
                    format!(
                        "the error that `?` propagates here {}holds `{endpoint}[{message}]` \
                             until this function returns; {advice}",
                        if first { "" } else { "also " }
                    ),
                ));
            }
        }
        error
    }

    fn unused_local_name(&self, base: &str) -> String {
        let mut candidate = base.to_owned();
        let mut suffix = 2;
        // Include parameters and names from every scope, including bindings
        // inside the task block that the suggested guard would surround.
        while self
            .origins
            .names
            .iter()
            .flatten()
            .any(|name| name.as_ref() == candidate.as_str())
        {
            candidate = format!("{base}_{suffix}");
            suffix += 1;
        }
        candidate
    }

    /// Reject a join while this function retains the opposite endpoint of a
    /// queue type the worker can hold, unless the worker cannot wait.
    fn join(&self, task: &Task, state: &State, site: Option<Site>, automatic: bool) -> Result<()> {
        let worker = self.program.task_effects(task);
        let blocked = |worker_sends| {
            // A worker that cannot wait for anything, using only operations
            // such as `send_nowait`, finishes without the opposite endpoint's
            // drop. Any other wait counts: it can be on a thread that is
            // blocked on this queue.
            let messages: Vec<Ty> = if worker.waits {
                endpoints(task.inputs.iter().cloned(), worker_sends, true)
            } else {
                Vec::new()
            };
            let kind = |message| Kind::BlockedJoin {
                message,
                worker_sends,
                automatic,
            };
            let guard = if worker_sends { "inbox" } else { "outbox" };
            let advice = |place: Option<&str>| match place {
                _ if !automatic => "drop it, or end its `with` block, before joining".to_owned(),
                Some(place) => {
                    let guard = self.unused_local_name(guard);
                    format!(
                        "drop it before leaving the block, or guard it directly after the task: \
                     `with spawn(...)?, {place} as {guard}:`"
                    )
                }
                None => "end its scope before leaving the block".into(),
            };
            self.blocked_endpoints(&messages, worker_sends, state, site, kind, advice)
        };
        let Some(mut error) = blocked(true).or_else(|| blocked(false)).or_else(|| {
            let reachable = self.program.worker_mutexes(&task.inputs, worker);
            let advice = if automatic {
                "end the lock's `with` block before this one, or start the task outside it"
            } else {
                "end the lock's `with` block before joining"
            };
            self.held_lock(&reachable, Wait::Join, automatic, advice, state, site)
        }) else {
            return Ok(());
        };
        // An automatic join is reported at the `with` statement that starts the task.
        if !automatic {
            let started = self
                .locals
                .iter()
                .position(|ty| matches!(ty, Ty::Task(other) if **other == *task))
                .and_then(|slot| self.bound(slot));
            if let Some(at) = started {
                error.notes.push((at, "the task starts here".into()));
            }
        }
        Err(error)
    }

    /// A lock guard this function still holds on a `Mutex[T]` while a worker
    /// it waits for can reach a `Mutex[T]` of `reachable`. Mutexes are matched
    /// by guarded type, so this neither identifies mutexes nor proves the
    /// worker locks one. A guard slot belongs to one lock block and is never
    /// reused, so its state is live exactly from its store to the
    /// `Unlock(slot)` that resets it.
    fn held_lock(
        &self,
        reachable: &[Ty],
        wait: Wait,
        automatic: bool,
        advice: &str,
        state: &State,
        site: Option<Site>,
    ) -> Option<Box<Error>> {
        if reachable.is_empty() {
            return None;
        }
        self.state_waits.set(self.state_waits.get() + 1);
        let mut guards = Vec::new();
        crate::threading::walk(self.body, &mut |op| {
            if let Op::Mutex(MutexOp::Lock(slot) | MutexOp::LockNow(slot)) = op {
                guards.push(*slot as usize);
            }
        });
        guards.into_iter().find_map(|slot| {
            if !matches!(
                state[slot],
                Slot::Owned
                    | Slot::Moved {
                        definite: false,
                        ..
                    }
            ) {
                return None;
            }
            let Ty::Ref(mutex, _) = &self.locals[slot] else {
                return None;
            };
            let element = crate::mutex::element(crate::mutex::class(mutex)?);
            if !reachable.contains(&element) {
                return None;
            }
            let mut error = self.error(
                Kind::BlockedLock {
                    element: element.to_string(),
                    wait,
                    automatic,
                },
                None,
                site,
            );
            if let Some(at) = self.bound(slot) {
                error
                    .notes
                    .push((at, format!("the lock is acquired here; {advice}")));
            }
            Some(error)
        })
    }

    /// Record what a job accepted by a pool can block on.
    fn submit(&self, hazards: impl IntoIterator<Item = (Hazard, Option<Site>)>) {
        let mut submitted = self.submitted.borrow_mut();
        for (hazard, at) in hazards {
            if !submitted.iter().any(|(other, _)| *other == hazard) {
                submitted.push((hazard, at));
            }
        }
    }

    fn future_result(&self, before: &[Op], state: &State, site: Option<Site>) -> Result<()> {
        self.awaits(
            self.futures.before(before),
            state,
            site,
            "waiting for the result",
        )
    }

    /// Reject a wait for the result of a job from `jobs` while this function
    /// keeps alive what that job can block on. `before` completes the advice.
    fn awaits(
        &self,
        jobs: &[(Hazard, Option<Site>)],
        state: &State,
        site: Option<Site>,
        before: &str,
    ) -> Result<()> {
        let (sends, locks) = split(jobs);
        let blocked = self
            .blocked(
                &sends,
                state,
                site,
                |message| Kind::BlockedFuture { message },
                |_| format!("drop it, or end its `with` block, before {before}"),
            )
            .or_else(|| {
                let advice = format!("end the lock's `with` block before {before}");
                self.held_lock(&locks, Wait::Result, false, &advice, state, site)
            });
        let Some(mut error) = blocked else {
            return Ok(());
        };
        if let Some(at) = submission(jobs, &error.kind) {
            error.notes.push((at, "the job is submitted here".into()));
        }
        Err(error)
    }

    /// Dropping the value in `slot` shuts a pool down. No pool is looked for
    /// until a job that could block the shutdown has been submitted.
    fn closes(&self, slot: usize, state: &State) -> bool {
        if self.submitted.borrow().is_empty() || !owns_executor(&self.locals[slot]) {
            return false;
        }
        self.state_waits.set(self.state_waits.get() + 1);
        matches!(
            state[slot],
            Slot::Owned
                | Slot::Moved {
                    definite: false,
                    ..
                }
        )
    }

    /// Shutdown drains accepted work and joins the workers. Reject one reached
    /// while this function still keeps a receiver alive for a message type that
    /// a job it submitted earlier can send. `scope` is the pool's slot when the
    /// shutdown belongs to the end of the pool's scope.
    fn shutdown(&self, scope: Option<usize>, state: &State, site: Option<Site>) -> Result<()> {
        let submitted = self.submitted.borrow();
        let (sends, locks) = split(&submitted);
        let automatic = scope.is_some();
        let kind = |message| Kind::BlockedShutdown { message, automatic };
        let advice = |place: Option<&str>| match place {
            _ if !automatic => {
                "drop it, or end its `with` block, before shutting the pool down".to_owned()
            }
            Some(place) => format!(
                "drop it before the pool shuts down, or guard it directly after the pool: \
                 `with ThreadPoolExecutor(...)? as pool, {place} as inbox:`"
            ),
            None => "end its scope before the pool shuts down".into(),
        };
        let blocked = self.blocked(&sends, state, site, kind, advice).or_else(|| {
            let advice = if automatic {
                "end the lock's `with` block before the pool's scope ends"
            } else {
                "end the lock's `with` block before shutting the pool down"
            };
            self.held_lock(&locks, Wait::Shutdown, automatic, advice, state, site)
        });
        let Some(mut error) = blocked else {
            return Ok(());
        };
        // An automatic shutdown is reported where its pool starts.
        if let Some(at) = scope.and_then(|slot| self.bound(slot)) {
            error.primary = Some(at);
        }
        if let Some(at) = submission(&submitted, &error.kind) {
            error.notes.push((at, "the job is submitted here".into()));
        }
        Err(error)
    }

    /// A call handed the futures and pools in `slots` can wait for those
    /// futures' results and shut those pools down, directly or through
    /// further calls, while this frame keeps its endpoints and locks. A call
    /// handed a pool can also leave jobs it submits in that pool, so they
    /// count as submitted here from the call on (issue #855). `callee` is
    /// `None` for a call through a value, whose jobs are not seen.
    fn call_waits(
        &self,
        callee: Option<&str>,
        slots: &[u8],
        state: &State,
        site: Option<Site>,
    ) -> Result<()> {
        let effects = std::cell::OnceCell::new();
        let effects = || effects.get_or_init(|| self.program.effects(callee));
        // A pool's jobs count before the shutdown checks: a pool moved into
        // the call can shut down only inside it, after the callee's
        // submissions. Other slots hold futures, or receivers that only
        // `callee_job_waits` reads.
        if slots.iter().any(|&slot| {
            crate::threading::handed_wait(&self.locals[slot as usize])
                && !matches!(self.locals[slot as usize], Ty::Future(_))
        }) {
            let jobs = self.program.pool_submissions(callee);
            self.submit(jobs.into_iter().map(|hazard| (hazard, site)));
        }
        for &slot in slots {
            let result = match &self.locals[slot as usize] {
                Ty::Future(result) => {
                    let jobs = self.futures.of(slot);
                    if jobs.is_empty() || !effects().waits(result) {
                        continue;
                    }
                    self.awaits(jobs, state, site, "the call")
                }
                ty if !crate::threading::handed_wait(ty) => continue,
                _ if self.submitted.borrow().is_empty() || !effects().shuts() => continue,
                _ => self.shutdown(None, state, site).map_err(|mut error| {
                    error.shutdown_effect = effects().shutdown();
                    let mut ty = &self.locals[slot as usize];
                    while let Ty::Ref(inner, _) = ty {
                        ty = inner;
                    }
                    if let Some(at) = site
                        && owns_executor(ty)
                    {
                        error.notes.push((
                            at,
                            format!(
                                "pool capability passed through {} (pool identity is not tracked)",
                                self.slot_place(slot as usize)
                                    .map(|name| format!("`{name}`"))
                                    .unwrap_or_else(|| "an unnamed argument".into())
                            ),
                        ));
                    }
                    for note in &mut error.notes {
                        note.1 = note.1.replace("shutting the pool down", "the call");
                    }
                    error
                }),
            };
            result.map_err(|mut error| {
                error.call = Some(callee_name(callee));
                error
            })?;
        }
        Ok(())
    }

    /// A helper can submit and collect work without ever handing its
    /// future to this frame. Check the caller's live receivers and locks
    /// at the call, including when the helper owns the pool (issue #860).
    fn callee_job_waits(
        &self,
        callee: &str,
        captures: &[Ty],
        handed: &[u8],
        state: &State,
        site: Option<Site>,
    ) -> Result<()> {
        let holds = *self.holds_waited.get_or_init(|| {
            !endpoints(self.locals.iter().cloned(), false, true).is_empty() || self.body_locks()
        });
        if !holds {
            return Ok(());
        }
        let jobs = self.program.blocking_submissions(callee, captures);
        if jobs.is_empty() {
            return Ok(());
        }
        let jobs: Vec<_> = jobs.into_iter().map(|hazard| (hazard, None)).collect();
        // A receiver that the call's arguments move belongs to the callee,
        // whose own checks see it, although an unfinished expression of
        // this frame names it.
        let unhandled = |&(slot, _): &(u8, Site)| !handed.contains(&slot);
        let returning = self.returning.borrow().clone();
        let building = self.building.borrow().clone();
        self.returning.borrow_mut().retain(unhandled);
        self.building.borrow_mut().retain(unhandled);
        let shutdown = self.program.effects(Some(callee)).shutdown();
        let blocked = if shutdown.is_some() {
            let (sends, locks) = split(&jobs);
            let kind = |message| Kind::BlockedShutdown {
                message,
                automatic: false,
            };
            let advice =
                |_: Option<&str>| "drop it, or end its `with` block, before the call".into();
            self.blocked(&sends, state, site, kind, advice).or_else(|| {
                let advice = "end the lock's `with` block before the call";
                self.held_lock(&locks, Wait::Shutdown, false, advice, state, site)
            })
        } else {
            self.awaits(&jobs, state, site, "the call").err()
        };
        self.returning.replace(returning);
        self.building.replace(building);
        if let Some(mut error) = blocked {
            error.call = Some(callee_name(Some(callee)));
            error.shutdown_effect = shutdown;
            return Err(error);
        }
        Ok(())
    }

    fn body_locks(&self) -> bool {
        let mut locks = false;
        crate::threading::walk(self.body, &mut |op| {
            locks |= matches!(op, Op::Mutex(MutexOp::Lock(_) | MutexOp::LockNow(_)));
        });
        locks
    }

    /// A function exit releases every local, the last declared first.
    fn release(&self, state: &mut State, site: Option<Site>) -> Result<()> {
        if self.submitted.borrow().is_empty() {
            return Ok(());
        }
        for slot in (0..self.locals.len()).rev() {
            if self.closes(slot, state) {
                self.shutdown(Some(slot), state, site)?;
            }
            state[slot] = Slot::Unset;
        }
        Ok(())
    }

    fn backedge(&self, state: &State, entry: &State, site: Option<Site>) -> Result<()> {
        for (i, slot) in state.iter().enumerate() {
            if entry[i] == Slot::Owned && *slot != Slot::Owned {
                let moved = match slot {
                    Slot::Moved { at, .. } => *at,
                    _ => None,
                };
                let mut error = self.error(Kind::MovedInLoop, self.slot_place(i), moved.or(site));
                error.copy_hint = self.locals.get(i).cloned();
                error.copied = self.origins.parameter_values.get(i).cloned().flatten();
                return Err(error);
            }
        }
        Ok(())
    }

    /// Check `ops`, and report whether control continues past them.
    fn sequence(
        &self,
        ops: &[Op],
        state: &mut State,
        loops: &mut Vec<Loop>,
        site: Option<Site>,
    ) -> Result<bool> {
        let entry = self.returning.borrow().len();
        let built = (self.building.borrow().len(), self.statements.borrow().len());
        let continues = self.sequence_ops(ops, state, loops, site)?;
        // A returned value is in flight only on the path that returns it. A
        // function's final value continues to the frame's release. A value
        // under construction on an exited path is gone with it.
        if !continues {
            self.returning.borrow_mut().truncate(entry);
            self.building.borrow_mut().truncate(built.0);
            self.statements.borrow_mut().truncate(built.1);
        }
        Ok(continues)
    }

    fn sequence_ops(
        &self,
        ops: &[Op],
        state: &mut State,
        loops: &mut Vec<Loop>,
        mut site: Option<Site>,
    ) -> Result<bool> {
        // The last position the programmer wrote, as opposed to a scope end.
        let mut written = site.filter(|site| !site.scope_end);
        // Sends of a job that `submit(...)?` moves into a pool only on success.
        let mut accepted = Vec::new();
        // Futures and pools handed to the next call, from `Op::Passes`.
        let mut passing: Option<&[u8]> = None;
        for (index, op) in ops.iter().enumerate() {
            let callee = match op {
                Op::Call(name) => Some(Some(name.as_str())),
                Op::ClosureCall(closure) if !closure.name.is_empty() => {
                    Some(Some(closure.name.as_str()))
                }
                Op::ClosureCall(_)
                | Op::CallIndirect(_)
                | Op::BoxedCallableCall(..)
                | Op::ProtocolBoxCall(..) => Some(None),
                // The frame, and every endpoint it holds, is released first.
                Op::TailCall(_) | Op::TailCallIndirect(_) => {
                    passing = None;
                    None
                }
                _ => None,
            };
            if let Some(callee) = callee {
                let slots = passing.take();
                if let Some(slots) = slots {
                    self.call_waits(callee, slots, state, site)?;
                }
                if let Some(name) = callee {
                    let captures: Vec<Ty> = match op {
                        Op::ClosureCall(closure) => {
                            closure.captures.iter().map(|(_, ty)| ty.clone()).collect()
                        }
                        _ => Vec::new(),
                    };
                    let slots = slots.unwrap_or_default();
                    self.callee_job_waits(name, &captures, slots, state, site)?;
                }
            }
            match op {
                Op::Passes(slots) => passing = Some(slots),
                Op::Site(at) => {
                    site = Some(*at);
                    if !at.scope_end {
                        written = site;
                    }
                }
                Op::Returning(at, slots) => self
                    .returning
                    .borrow_mut()
                    .extend(slots.iter().map(|&slot| (slot, *at))),
                Op::Building(building) => {
                    let mut values = self.building.borrow_mut();
                    match building {
                        Building::Open(at, slots) => {
                            self.statements.borrow_mut().push(values.len());
                            values.extend(slots.iter().map(|&slot| (slot, *at)));
                        }
                        Building::Hold(at, slots) => {
                            values.extend(slots.iter().map(|&slot| (slot, *at)))
                        }
                        Building::Close => {
                            let entry = self.statements.borrow_mut().pop().unwrap_or(0);
                            values.truncate(entry);
                        }
                    }
                }
                Op::Thread(ThreadOp::Start(_, slot, _)) => state[*slot as usize] = Slot::Owned,
                Op::Thread(ThreadOp::Join(task)) => self.join(task, state, site, false)?,
                Op::Thread(ThreadOp::Finish(task, slot)) => {
                    // A task joined explicitly on every path is not waited for again.
                    if !matches!(state[*slot as usize], Slot::Moved { definite: true, .. }) {
                        self.join(task, state, site, true).map_err(|error| {
                            leaving(error, written, early_exit(&ops[index + 1..], written))
                        })?;
                    }
                    state[*slot as usize] = Slot::Unset
                }
                Op::Executor(ExecutorOp::Submit(job, _)) => {
                    let sends = self
                        .program
                        .job_hazards(job)
                        .into_iter()
                        .map(|hazard| (hazard, site));
                    fn next(ops: &[Op]) -> &[Op] {
                        let start = ops.iter().position(|op| {
                            !matches!(
                                op,
                                Op::UseLoan(_) | Op::EndLoan(_) | Op::Site(_) | Op::CallerSite(_)
                            )
                        });
                        &ops[start.unwrap_or(ops.len())..]
                    }
                    let mut result = next(&ops[index + 1..]);
                    // `submit(...).drop_job()?` also moves the job only on success.
                    if let Some(rest) = futures::after_drop_job(result) {
                        result = next(rest);
                    }
                    if matches!(result.first(), Some(Op::Try { .. })) {
                        accepted.extend(sends);
                    } else {
                        self.submit(sends);
                    }
                }
                Op::Executor(ExecutorOp::Shutdown) => self.shutdown(None, state, site)?,
                Op::Mutex(MutexOp::Unlock(slot)) => state[*slot as usize] = Slot::Unset,
                Op::Mutex(MutexOp::Wait(_, ready)) => {
                    let waits = ready
                        .as_deref()
                        .is_none_or(|ready| self.program.can_wait(ready));
                    if waits {
                        let function = ready
                            .as_deref()
                            .filter(|ready| !internal(ready))
                            .map(|ready| short(ready).into_owned());
                        return Err(self.error(Kind::WaitingPredicate { function }, None, site));
                    }
                }
                Op::Executor(ExecutorOp::Result(_)) => {
                    self.future_result(&ops[..index], state, site)?;
                }
                Op::Try {
                    source,
                    target,
                    cleanup,
                } => {
                    let mut failed = state.clone();
                    if let Some(slot) = attempted_lock(&ops[..index]) {
                        failed[slot as usize] = Slot::Unset;
                    }
                    let residual = (source.is_result() && !target.discards_error())
                        .then(|| (source.get().variants[1].fields[0].clone(), site));
                    let outer = self.propagating.replace(residual);
                    // A failing `?` drops the operands already evaluated, so
                    // a partly built returned value is gone before cleanup.
                    let returning = self.returning.take();
                    let building = self.building.take();
                    let statements = self.statements.take();
                    let checked = self
                        .sequence(cleanup, &mut failed, &mut Vec::new(), site)
                        .and_then(|_| self.release(&mut failed, site));
                    self.propagating.replace(outer);
                    self.returning.replace(returning);
                    self.building.replace(building);
                    self.statements.replace(statements);
                    checked.map_err(|error| leaving(error, site, Some("`?`")))?;
                    self.submit(accepted.drain(..));
                }
                Op::CheckedArith { cleanup, .. } => {
                    let mut failed = state.clone();
                    // As for `?`, the operands already evaluated are dropped,
                    // so a value under construction is gone before cleanup.
                    let returning = self.returning.take();
                    let building = self.building.take();
                    let statements = self.statements.take();
                    let checked = self.sequence(cleanup, &mut failed, &mut Vec::new(), site);
                    self.returning.replace(returning);
                    self.building.replace(building);
                    self.statements.replace(statements);
                    checked.map_err(|error| leaving(error, site, Some("a `checked:` failure")))?;
                    self.escapes
                        .borrow_mut()
                        .last_mut()
                        .expect("checked arithmetic outside a checked block")
                        .push(failed);
                }
                Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                    self.escapes.borrow_mut().push(Vec::new());
                    let continues = self.sequence(body, state, loops, site);
                    let mut continuing = self.escapes.borrow_mut().pop().unwrap_or_default();
                    if continues? {
                        continuing.push(state.clone());
                    }
                    if continuing.is_empty() {
                        return Ok(false);
                    }
                    merge(&continuing, state);
                }
                Op::MoveLocal(i) | Op::Next(i) => {
                    if state.get(*i as usize) != Some(&Slot::Owned) {
                        return Err(self.unavailable(*i, state, site));
                    }
                    self.fields_available(*i, &[], true, state, site)?;
                    if matches!(op, Op::MoveLocal(_)) {
                        // `drop(pool)` shuts the pool down where it is written.
                        if matches!(ops.get(index + 1), Some(Op::Drop))
                            && self.closes(*i as usize, state)
                        {
                            self.shutdown(None, state, site)?;
                        }
                        state[*i as usize] = Slot::Moved {
                            at: site,
                            definite: true,
                        };
                    }
                }
                Op::LoadLocal(i) | Op::BorrowLocal(i, _) | Op::Access(i, _, _) => {
                    if state.get(*i as usize) != Some(&Slot::Owned) {
                        return Err(self.unavailable(*i, state, site));
                    }
                    if !self.fields.is_empty() {
                        let path = match op {
                            Op::BorrowLocal(..) => self.borrowed_path(ops, index, *i),
                            Op::Access(_, _, Some(loan)) => match self.places.get(loan) {
                                Some((root, path)) if root == i => path.as_slice(),
                                _ => &[],
                            },
                            _ => &[],
                        };
                        self.fields_available(*i, path, true, state, site)?;
                    }
                }
                Op::FieldMove(FieldMove::Out(root, path)) => {
                    if let Some(k) = self.fields.iter().position(|(r, p)| r == root && p == path) {
                        state[self.locals.len() + k] = Slot::Moved {
                            at: site,
                            definite: true,
                        };
                    }
                }
                Op::FieldMove(FieldMove::Assign(root, path)) => {
                    // A field inside a moved one has nowhere to go.
                    if let Some(parent) = path.len().checked_sub(1) {
                        self.fields_available(*root, &path[..parent], false, state, site)?;
                    }
                    self.initialize_fields(*root, path, state);
                }
                Op::StoreLocal(i) => {
                    // Assignment drops the pool the binding held.
                    if self.closes(*i as usize, state) {
                        self.shutdown(None, state, site)?;
                    }
                    state[*i as usize] = Slot::Owned;
                    self.initialize_fields(*i, &[], state);
                }
                Op::EmptyLocal(i) => {
                    state[*i as usize] = Slot::Owned;
                    self.initialize_fields(*i, &[], state);
                }
                Op::DropLocal(i) => {
                    if self.closes(*i as usize, state) {
                        self.shutdown(Some(*i as usize), state, site)
                            .map_err(|error| {
                                leaving(error, written, early_exit(&ops[index + 1..], written))
                            })?;
                    }
                    state[*i as usize] = Slot::Unset;
                    self.initialize_fields(*i, &[], state);
                }
                Op::Match(arms) => {
                    let initial = state.clone();
                    let mut continuing = Vec::new();
                    for arm in arms.iter() {
                        let mut next = initial.clone();
                        if self.sequence(&arm.body, &mut next, loops, site)? {
                            continuing.push(next);
                        }
                    }
                    if continuing.is_empty() {
                        return Ok(false);
                    }
                    merge(&continuing, state);
                }
                Op::If {
                    then,
                    elifs,
                    otherwise,
                } => {
                    let mut continuing = Vec::new();
                    let mut next = state.clone();
                    if self.sequence(then, &mut next, loops, site)? {
                        continuing.push(next);
                    }
                    // `state` follows the path on which every condition so far
                    // was false, the only one that reaches the next condition.
                    let mut entering = site;
                    for arm in elifs.iter() {
                        if !self.sequence(&arm.condition, state, loops, entering)? {
                            break;
                        }
                        entering = site_after(&arm.condition, entering);
                        let mut next = state.clone();
                        if self.sequence(&arm.body, &mut next, loops, entering)? {
                            continuing.push(next);
                        }
                    }
                    if self.sequence(otherwise, state, loops, entering)? {
                        continuing.push(state.clone());
                    }
                    if continuing.is_empty() {
                        return Ok(false);
                    }
                    merge(&continuing, state);
                }
                Op::Loop { condition, body } => {
                    // `while True:` leaves only through `break` (issue #857).
                    let forever = crate::op::forever_condition(condition);
                    let mut entry = state.clone();
                    let mut exits = Vec::new();
                    let submitted = self.submitted.borrow().len();
                    // A later iteration starts with what an earlier one
                    // assigned: a binding or field moved before the loop and
                    // assigned in the body, on any path, holds its endpoint at
                    // a join earlier in the body. Check again from the merged
                    // state while it changes. Merging only weakens a slot to
                    // `Moved { definite: false }`, once, so this terminates.
                    // Only wait checks read the weakened slots in a way that
                    // can newly fail, so a pass that made none, and submitted
                    // no job that would make later shutdowns check, ends the
                    // repetition. Each pass rechecks nested loops; they start
                    // from the weakened state, so they usually settle at once.
                    let merged = loop {
                        let waits = self.state_waits.get();
                        let jobs = self.submitted.borrow().len();
                        let mut pass = entry.clone();
                        self.sequence(condition, &mut pass, &mut Vec::new(), site)?;
                        loops.push(Loop {
                            entry: entry.clone(),
                            breaks: if forever {
                                Vec::new()
                            } else {
                                vec![pass.clone()]
                            },
                            backedges: Vec::new(),
                        });
                        if self.sequence(body, &mut pass, loops, site)? {
                            self.backedge(&pass, &entry, site)?;
                            loops.last_mut().unwrap().backedges.push(pass);
                        }
                        let Loop {
                            breaks, backedges, ..
                        } = loops.pop().unwrap();
                        exits.extend(breaks);
                        let mut next = State::new();
                        merge(&[&[entry.clone()][..], &backedges].concat(), &mut next);
                        let checked = self.state_waits.get() != waits
                            || self.submitted.borrow().len() != jobs;
                        if next == entry {
                            break next;
                        }
                        if !checked {
                            // Stopping before a pass from `next`: its exits
                            // would differ from those collected only in the
                            // slots where `next` differs from `entry`. A path
                            // that writes such a slot leaves the value it wrote
                            // either way; one that does not carries the entry
                            // value through. So joining each collected exit
                            // with `next` in those slots covers both, and the
                            // condition run from `next` adds the exit where
                            // the body runs no further.
                            let changed: Vec<usize> =
                                (0..next.len()).filter(|&i| next[i] != entry[i]).collect();
                            for exit in &mut exits {
                                let mut later = exit.clone();
                                for &i in &changed {
                                    later[i] = next[i];
                                }
                                let mut joined = State::new();
                                merge(&[exit.clone(), later], &mut joined);
                                *exit = joined;
                            }
                            if !forever {
                                let mut zero = next.clone();
                                self.sequence(condition, &mut zero, &mut Vec::new(), site)?;
                                exits.push(zero);
                            }
                            break next;
                        }
                        entry = next;
                    };
                    // A job submitted in one iteration can still be in its pool
                    // in the next, so shutdowns before the submit see it too.
                    // That iteration starts from what earlier ones left.
                    if self.submitted.borrow().len() > submitted {
                        let mut again = merged.clone();
                        self.sequence(condition, &mut again, &mut Vec::new(), site)?;
                        loops.push(Loop {
                            entry: merged,
                            ..Loop::default()
                        });
                        let again = self.sequence(body, &mut again, loops, site);
                        loops.pop();
                        again?;
                    }
                    if exits.is_empty() {
                        return Ok(false);
                    }
                    merge(&exits, state);
                }
                Op::Continue => {
                    let target = loops.last_mut().expect("continue inside a loop");
                    self.backedge(state, &target.entry, site)?;
                    target.backedges.push(state.clone());
                    return Ok(false);
                }
                Op::Break => {
                    loops
                        .last_mut()
                        .expect("break inside a loop")
                        .breaks
                        .push(state.clone());
                    return Ok(false);
                }
                Op::Return | Op::TailCall(_) | Op::TailCallIndirect(_) => {
                    self.release(state, site).map_err(|mut error| {
                        // A tail call returns without the keyword.
                        if let Some(at) = written {
                            error.notes.push((at, "the function returns here".into()));
                        }
                        error
                    })?;
                    return Ok(false);
                }
                Op::Unreachable => return Ok(false),
                _ => {}
            }
        }
        Ok(true)
    }

    #[cfg_attr(
        feature = "profile",
        hotpath::measure(label = "ownership::check_loans")
    )]
    fn loans(&self, ops: &[Op]) -> Result<()> {
        let Some(LoanFlow {
            nodes,
            reachable,
            loans,
            created,
            live,
            held,
        }) = loan_flow(ops)
        else {
            return Ok(());
        };
        let mut scratch = Vec::new();
        crate::profile_block!("ownership::validate_loans", {
            let ancestor = |candidate: usize, mut child: usize| loop {
                if candidate == child {
                    return true;
                }
                match loans.get(&child).and_then(|l| l.parent) {
                    Some(p) => child = p,
                    None => return false,
                }
            };
            // The path steps two loans share through their nearest common
            // ancestor, which denote one place even when not static.
            let shared = |a: &Loan, b: &Loan| {
                let mut candidate = Some(b.id);
                while let Some(id) = candidate {
                    if ancestor(id, a.id) {
                        let common = &loans[&id].fields;
                        return if a.fields.starts_with(common) && b.fields.starts_with(common) {
                            common.len()
                        } else {
                            0
                        };
                    }
                    candidate = loans.get(&id).and_then(|l| l.parent);
                }
                0
            };
            // The nearest operation that keeps `loan` live after node `from`, and
            // whether reaching it re-enters a loop that contains `from`.
            let later_use = |from: usize, loan: usize| -> Option<(Site, bool)> {
                let mut seen = BTreeSet::new();
                let mut todo: std::collections::VecDeque<_> = nodes[from]
                    .successors
                    .as_slice()
                    .iter()
                    .map(|&s| (s, false))
                    .collect();
                while let Some((n, repeated)) = todo.pop_front() {
                    if !live[n].contains(&loan) || !seen.insert(n) {
                        continue;
                    }
                    let keeps = match &nodes[n].op {
                        Some(Op::UseLoan(id)) | Some(Op::Access(_, _, Some(id))) => {
                            let mut used = Live::default();
                            use_loan(*id, &loans, &held, &mut used);
                            used.contains(&loan)
                        }
                        Some(Op::Loan(l)) => l.parent == Some(loan),
                        _ => false,
                    };
                    if keeps {
                        return nodes[n].site.map(|site| (site, repeated));
                    }
                    // Nodes are numbered back to front, so only a loop header has
                    // a higher-numbered successor: its test, the last node built
                    // for the loop. `from` is inside that loop when it lies between.
                    todo.extend(
                        nodes[n]
                            .successors
                            .as_slice()
                            .iter()
                            .map(|&s| (s, repeated || (n < from && from <= s))),
                    );
                }
                None
            };
            // Report the conflict that comes first in the source.
            let mut first: Option<Box<Error>> = None;
            let mut after = Live::default();
            for &i in &reachable {
                after.0.clear();
                for &s in nodes[i].successors.as_slice() {
                    after.union(&live[s], &mut scratch);
                }
                let site = nodes[i].site;
                let access = match &nodes[i].op {
                    Some(Op::Loan(l)) => Some((
                        l.root,
                        l.mutable,
                        l.parent,
                        Some(l.id),
                        if l.mutable {
                            "modify or exclusively borrow"
                        } else {
                            "read or borrow"
                        },
                    )),
                    Some(Op::Access(root, write, via)) => {
                        Some((*root, *write, *via, None, self.access_action(*root, *write)))
                    }
                    Some(Op::MoveLocal(root)) => Some((*root, true, None, None, "move")),
                    Some(Op::StoreLocal(root)) => Some((*root, true, None, None, "assign to")),
                    Some(Op::DropLocal(root)) => Some((*root, true, None, None, "drop")),
                    // Releasing the lock ends access to the guarded value.
                    // A result that still borrows it cannot cross this exit.
                    Some(Op::Mutex(MutexOp::Unlock(guard))) => {
                        Some((*guard, true, None, None, "unlock"))
                    }
                    Some(Op::Next(root)) => Some((*root, true, None, None, "advance")),
                    _ => None,
                };
                let mut found = None;
                // A hint naming the cause, reported after the borrow's notes.
                let mut hint = None;
                // A loan through a reference parameter or a parameter's
                // referent borrows the caller's data, which the caller keeps
                // borrowed while the frame lives (issues #899, #913); a loan of the frame's own state cannot be
                // suspended, since the frame may move.
                if let Some(Op::Yield(_)) = &nodes[i].op
                    && let Some(&id) = after.0.iter().find(|id| {
                        let loan = loans[id];
                        !self.external(loan.root)
                            || loan
                                .binding
                                .and_then(|slot| self.locals.get(usize::from(slot)))
                                .is_some_and(|ty| {
                                    ty.carried_reference().is_some_and(|held| {
                                        held.is_view_class() || held.is_view_list()
                                    })
                                })
                    })
                {
                    let loan = &loans[&id];
                    let place = self.place(loan.root, &loan.fields, loan.precise);
                    found = Some((self.error(Kind::LiveAcrossYield, place, site), id));
                }
                if let Some((root, write, via, defining, action)) = access {
                    for id in &after.0 {
                        let loan = &loans[id];
                        if Some(*id) == defining || via.is_some_and(|v| ancestor(*id, v)) {
                            continue;
                        }
                        let accessed = defining.or(via).map(|id| &loans[&id]);
                        let fields = accessed.map(|l| l.fields.as_slice()).unwrap_or(&[]);
                        let overlaps = paths::overlap(&loan.fields, fields, 0)
                            && accessed.is_none_or(|a| {
                                paths::overlap(&loan.fields, fields, shared(a, loan))
                            });
                        if loan.root == root && overlaps && (write || loan.mutable) {
                            let place =
                                self.place(root, fields, accessed.is_none_or(|l| l.precise));
                            let borrowed = self.place(loan.root, &loan.fields, loan.precise);
                            let kind = Kind::Conflict {
                                action,
                                through: accessed
                                    .and_then(|l| {
                                        if defining.is_some() {
                                            l.through
                                        } else {
                                            l.binding.or(l.through)
                                        }
                                    })
                                    .filter(|slot| *slot != root)
                                    .and_then(|slot| self.place(slot, &[], false)),
                                borrowed: borrowed.clone().filter(|b| Some(b) != place.as_ref()),
                                exclusive: loan.mutable,
                            };
                            let mut error = self.error(kind, place.clone(), site);
                            let widened = accessed.and_then(|a| {
                                let mut ancestor = Some(a.id);
                                while let Some(id) = ancestor {
                                    let l = &loans[&id];
                                    if l.retargetable
                                        && let Some(slot) = l.binding
                                    {
                                        // A generator is `mut` to advance,
                                        // not to retarget (issue #899).
                                        // The holder of an exclusive field
                                        // is `mut` to be used through it.
                                        let frame =
                                            self.locals.get(usize::from(slot)).is_some_and(|ty| {
                                                ty.lends_frame() || exclusive_view_class(ty)
                                            });
                                        return (!frame).then_some(slot);
                                    }
                                    ancestor = l.parent;
                                }
                                None
                            });
                            if let Some(at) = site
                                && let Some(name) =
                                    widened.and_then(|slot| self.place(slot, &[], false))
                            {
                                hint = Some((
                                    at,
                                    format!(
                                        "`{name}` is a `mut` reference binding, so a borrow through it covers all of {}; if `{name}` is never retargeted, declare it without `mut` to borrow separate fields",
                                        place
                                            .as_ref()
                                            .map_or("its target".into(), |p| format!("`{p}`"))
                                    ),
                                ));
                            } else if let Some(at) = site
                                && loan.mutable
                                && loan.holder.is_none()
                                && let Some(accessed) = accessed
                                && loan.parent == Some(accessed.id)
                                && let Some(copy) = loan.binding
                                && accessed.binding.is_some_and(|original| original != copy)
                                // A holder copy, not a `&mut r` reborrow.
                                && self
                                    .locals
                                    .get(copy as usize)
                                    .is_some_and(|ty| ty.carried_reference().is_some())
                                && let Some(copy) = self.place(copy, &[], false)
                                && let Some(original) = accessed
                                    .binding
                                    .and_then(|slot| self.place(slot, &[], false))
                            {
                                hint = Some((
                                    at,
                                    format!(
                                        "`{copy}` copies `{original}` and shares its exclusive borrow, so `{original}` cannot be used while `{copy}` is live; use `{copy}` instead"
                                    ),
                                ));
                            } else if let Some(at) = site
                                && !write
                                && loan.mutable
                                && loan.binding.is_none()
                                && created[id].is_some_and(|start| {
                                    start.line == at.line && start.column < at.column
                                })
                            {
                                hint = Some((
                                    at,
                                    "an exclusive borrow passed as an argument lasts until the call returns; if this argument needs only a value read from it, such as a length, compute it before the call".into(),
                                ));
                            }
                            if paths::has_range(fields)
                                && paths::has_range(&loan.fields)
                                && let Some(at) = site
                            {
                                error.notes.push((at, paths::DISJOINT_VIEWS.into()));
                            }
                            found = Some((error, *id));
                            break;
                        }
                    }
                }
                // Views bounded by one binding are disjoint only while they
                // read one value of it (issue #593).
                if found.is_none()
                    && let Some(Op::StoreLocal(slot)) = &nodes[i].op
                    && let Some(&id) = after
                        .0
                        .iter()
                        .find(|id| paths::bounded_by(&loans[*id].fields, *slot))
                {
                    let loan = &loans[&id];
                    let kind = Kind::Conflict {
                        action: "assign to",
                        through: None,
                        borrowed: self.place(loan.root, &loan.fields, loan.precise),
                        exclusive: loan.mutable,
                    };
                    found = Some((self.error(kind, self.place(*slot, &[], false), site), id));
                }
                let Some((mut error, id)) = found else {
                    continue;
                };
                let position = |e: &Error| e.primary.map(|s| (s.line, s.column));
                if first
                    .as_ref()
                    .is_some_and(|f| position(f).is_some() && position(f) <= position(&error))
                {
                    continue;
                }
                let loan = &loans[&id];
                if let Some(at) = created[&id] {
                    error.notes.push((
                        at,
                        format!(
                            "the {} borrow{} starts here",
                            if loan.mutable { "exclusive" } else { "shared" },
                            self.place(loan.root, &loan.fields, loan.precise)
                                .map(|place| format!(" of `{place}`"))
                                .unwrap_or_default()
                        ),
                    ));
                    if let Some(holder) = loan
                        .holder
                        .and_then(|assigned| loans.get(&assigned.holder)?.binding)
                        .and_then(|slot| self.place(slot, &[], false))
                    {
                        // A copy of an `if`/`match` value kept from an earlier
                        // evaluation: name the arms' owners, which the next
                        // evaluation borrows again.
                        let mut top = id;
                        while let Some(parent) = loans[&top].parent {
                            top = parent;
                        }
                        let decl = loans[&top].binding.is_some().then_some(top);
                        let mut owners: Vec<String> = Vec::new();
                        for arm in loans.values() {
                            if decl.is_some()
                                && arm.holder.is_some_and(|assigned| {
                                    Some(assigned.holder) == decl
                                        && matches!(
                                            assigned.kind,
                                            Joined::Arm | Joined::With | Joined::Method(_)
                                        )
                                })
                                && let Some(owner) = self.place(arm.root, &[], false)
                                && !owners.contains(&owner)
                            {
                                owners.push(owner);
                            }
                        }
                        owners.sort();
                        let copied = self.place(loan.root, &[], false);
                        error.notes.push((
                            at,
                            match (loan.holder.map(|assigned| assigned.kind), copied) {
                                (Some(Joined::Assignment), Some(copied)) if !owners.is_empty() => format!(
                                    "`{holder}` still holds an earlier value of `{copied}`, which borrows {}; `{copied}` cannot borrow them again while `{holder}` is live",
                                    owners.iter().map(|o| format!("`{o}`")).collect::<Vec<_>>().join(" or ")
                                ),
                                _ => match loan.holder.map(|assigned| assigned.kind) {
                                Some(Joined::Arm) => format!("`{holder}` holds this arm's value: an `if` or `match` value keeps the value of every arm borrowed"),
                                Some(Joined::With) => format!("`{holder}` holds the value of this `with` block and keeps its source borrowed through cleanup"),
                                Some(Joined::Fallback) => format!("`{holder}` holds an `unwrap_or` result, which keeps both the payload and the default borrowed"),
                                Some(Joined::Method(method)) => format!("`{holder}` holds a `{}` result, which keeps both the mapped payload and the fallback borrowed", method.name()),
                                _ => format!("`{holder}` started empty, so it keeps every value assigned to it borrowed; use a separate binding per value"),
                                },
                            },
                        ));
                    }
                }
                // A later use inside the conflicting expression itself, such as
                // the call both arguments feed, adds nothing to the primary line.
                if let Some((at, repeated)) =
                    later_use(i, id).filter(|(at, _)| Some(*at) != error.primary)
                {
                    error.notes.push((
                        at,
                        if at.scope_end {
                            "the borrow is held until the end of this `with` block".into()
                        } else if repeated {
                            "the borrow is used again here on the next loop iteration".into()
                        } else {
                            "the borrow is used again here".into()
                        },
                    ));
                }
                error.notes.extend(hint);
                first = Some(error);
            }
            first.map_or(Ok(()), Err)
        })
    }
}

impl Checker<'_, '_> {
    /// Whether loans rooted at `slot` borrow data outside the frame: a
    /// reference or view parameter, or a parameter's caller referent.
    fn external(&self, slot: u8) -> bool {
        ((slot as usize) < self.parameters
            && matches!(self.locals[slot as usize], Ty::Ref(..) | Ty::View(..)))
            || self.caller_referents[slot as usize / 64] & (1 << (slot % 64)) != 0
    }
}

fn caller_referents(ops: &[Op]) -> [u64; 4] {
    let mut slots = [0u64; 4];
    // A held receiver is marked where it is evaluated, in any nested body.
    in_body(ops, &mut |op| {
        if let Op::CallerReferent(slot) = op {
            slots[*slot as usize / 64] |= 1 << (slot % 64);
        }
    });
    slots
}

/// Mark `id` live, with the loans it depends on.
fn use_loan(id: usize, loans: &HashMap<usize, &Loan>, held: &Held, live: &mut Live) {
    if live.insert(id) {
        for dependency in loans.get(&id).map_or(&[][..], |l| &l.dependencies) {
            use_loan(*dependency, loans, held, live);
        }
        for dependency in held.get(&id).map_or(&[][..], Vec::as_slice) {
            use_loan(*dependency, loans, held, live);
        }
    }
}

/// For each loan derived from the declaration loan of a `mut` holder that
/// started empty, the loans assigned to that holder; see [`Loan::holder`].
type Held = HashMap<usize, Vec<usize>>;

fn held_loans(loans: &HashMap<usize, &Loan>) -> Held {
    let mut assigned: Held = HashMap::default();
    for loan in loans.values() {
        if let Some(Assigned { holder, .. }) = loan.holder {
            assigned.entry(holder).or_default().push(loan.id);
        }
    }
    let mut held = Held::default();
    if assigned.is_empty() {
        return held;
    }
    for loan in loans.values() {
        let mut ancestor = Some(loan.id);
        while let Some(id) = ancestor {
            if let Some(members) = assigned.get(&id) {
                held.entry(loan.id).or_default().extend(members);
            }
            ancestor = loans.get(&id).and_then(|l| l.parent);
        }
    }
    held
}

fn has_loans(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::Try { cleanup, .. } | Op::CheckedArith { cleanup, .. } => has_loans(cleanup),
        Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => has_loans(body),
        Op::Loan(_) => true,
        Op::Match(arms) => arms.iter().any(|arm| has_loans(&arm.body)),
        Op::Loop { condition, body } => has_loans(condition) || has_loans(body),
        Op::If {
            then,
            elifs,
            otherwise,
        } => {
            has_loans(then)
                || has_loans(otherwise)
                || elifs
                    .iter()
                    .any(|arm| has_loans(&arm.condition) || has_loans(&arm.body))
        }
        _ => false,
    })
}

/// Loan liveness over one body's access graph.
struct LoanFlow<'a> {
    nodes: Vec<Node<'a>>,
    /// Nodes reachable from the entry, ascending: successors before their
    /// predecessors.
    reachable: Vec<usize>,
    loans: HashMap<usize, &'a Loan>,
    /// The site of the operation that creates each loan.
    created: HashMap<usize, Option<Site>>,
    /// The loans live on entry to each node.
    live: Vec<Live>,
    held: Held,
}

impl LoanFlow<'_> {
    /// The loans live after node `i`.
    fn after(&self, i: usize, into: &mut Live, scratch: &mut Vec<usize>) {
        into.0.clear();
        for &s in self.nodes[i].successors.as_slice() {
            into.union(&self.live[s], scratch);
        }
    }
}

/// Removes each loan assigned to a holder from the nodes no path from the entry reaches
/// through its creation. Liveness runs backward from uses, so a loan created
/// on only some paths would otherwise be live up to the entry on the others.
fn uncreated_dead(
    nodes: &[Node<'_>],
    reachable: &[usize],
    loans: &HashMap<usize, &Loan>,
    live: &mut [Live],
) {
    let mut created = vec![Live::default(); nodes.len()];
    let mut out = Live::default();
    let mut scratch = Vec::new();
    loop {
        let mut changed = false;
        // Descending visits predecessors first, the forward direction.
        for &i in reachable.iter().rev() {
            out.0.clone_from(&created[i].0);
            if let Some(Op::Loan(l)) = nodes[i].op
                && l.holder.is_some()
            {
                out.insert(l.id);
            }
            for &s in nodes[i].successors.as_slice() {
                let before = created[s].0.len();
                created[s].union(&out, &mut scratch);
                changed |= created[s].0.len() != before;
            }
        }
        if !changed {
            break;
        }
    }
    for &i in reachable {
        let created = &created[i];
        live[i].0.retain(|id| {
            !loans.get(id).is_some_and(|l| l.holder.is_some()) || created.contains(id)
        });
    }
}

/// Whether loan `id` is `ancestor` or derived from it.
fn descends(id: usize, ancestor: usize, loans: &HashMap<usize, &Loan>) -> bool {
    let mut next = Some(id);
    while let Some(id) = next {
        if id == ancestor {
            return true;
        }
        next = loans.get(&id).and_then(|l| l.parent);
    }
    false
}

/// Loan liveness of `ops`, or `None` when it creates no loan.
fn loan_flow(ops: &[Op]) -> Option<LoanFlow<'_>> {
    if !has_loans(ops) {
        return None;
    }
    let (nodes, reachable, loans, created, held) =
        crate::profile_block!("ownership::loan_graph", {
            let mut nodes = vec![Node::default()];
            let entry = graph(ops, None, 0, None, None, &mut nodes);
            let mut seen = vec![false; nodes.len()];
            let mut todo = vec![entry];
            while let Some(n) = todo.pop() {
                if !std::mem::replace(&mut seen[n], true) {
                    todo.extend(nodes[n].successors.as_slice());
                }
            }
            // Ascending, as liveness visits successors before their predecessors.
            let reachable: Vec<usize> = (0..nodes.len()).filter(|&n| seen[n]).collect();
            let mut loans = HashMap::default();
            let mut created = HashMap::default();
            for node in &nodes {
                if let Some(Op::Loan(l)) = node.op {
                    loans.insert(l.id, l);
                    created.insert(l.id, node.site);
                }
            }
            let held = held_loans(&loans);
            (nodes, reachable, loans, created, held)
        });
    // The join of each loan an `if` or `match` arm produced; see
    // [`Loan::holder`].
    let joined: HashMap<usize, usize> = loans
        .values()
        .filter_map(|l| {
            l.holder
                .filter(|assigned| {
                    matches!(
                        assigned.kind,
                        Joined::Arm | Joined::With | Joined::Method(_)
                    )
                })
                .map(|assigned| (l.id, assigned.holder))
        })
        .collect();
    let mut scratch = Vec::new();
    let live = crate::profile_block!("ownership::loan_liveness", {
        let mut live = vec![Live::default(); nodes.len()];
        let mut before = Live::default();
        loop {
            let mut changed = false;
            for &i in &reachable {
                before.0.clear();
                for &s in nodes[i].successors.as_slice() {
                    before.union(&live[s], &mut scratch);
                }
                match &nodes[i].op {
                    Some(Op::UseLoan(id)) | Some(Op::Access(_, _, Some(id))) => {
                        before.remove(id);
                        use_loan(*id, &loans, &held, &mut before);
                    }
                    Some(Op::Loan(l)) => {
                        // Re-evaluating one branch does not replace an older
                        // item still carried by a copy of its join. Like an
                        // EndLoan boundary, this definition starts a new item
                        // only when no descendant keeps the old join live.
                        let carried = l.holder.is_some_and(|assigned| {
                            matches!(assigned.kind, Joined::Arm | Joined::With)
                                && before
                                    .0
                                    .iter()
                                    .any(|live| descends(*live, assigned.holder, &loans))
                        });
                        if !carried {
                            before.remove(&l.id);
                        }
                        if let Some(p) = l.parent {
                            before.insert(p);
                        }
                    }
                    Some(Op::EndLoan(id)) => {
                        let carried = joined.get(id).is_some_and(|join| {
                            before.0.iter().any(|live| descends(*live, *join, &loans))
                        });
                        if !carried {
                            before.remove(id);
                        }
                    }
                    _ => {}
                }
                if before != live[i] {
                    live[i].0.clone_from(&before.0);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        if !held.is_empty() {
            uncreated_dead(&nodes, &reachable, &loans, &mut live);
        }
        live
    });
    Some(LoanFlow {
        nodes,
        reachable,
        loans,
        created,
        live,
        held,
    })
}

/// The reads of a local slot in one function body, as `LoadLocal`
/// operations identified by address, after which no loan of that slot is
/// live: no reference to the slot is used again on any path. Codegen's
/// last-use pass may turn such a read into a move (issue #755). This is the
/// liveness [`check`] uses to reject a move of a borrowed binding, so a read
/// it accepts as a move is one the checker would accept as a move too.
///
/// A slot is covered only when every `BorrowLocal` of it immediately follows
/// the `Loan` that records that borrow; some compiler-internal borrows record
/// no loan, and a slot they read is never included.
pub(crate) fn unborrowed_reads(ops: &[Op]) -> crate::hash::HashSet<*const Op> {
    let mut reads = crate::hash::HashSet::default();
    let mut unrecorded = [false; 256];
    unrecorded_borrows(ops, &mut unrecorded);
    let Some(flow) = loan_flow(ops) else {
        return reads;
    };
    // Codegen passes after the checker could, in principle, splice in a
    // body with its own loan numbers; a reused id would make `flow.loans`
    // name the wrong root, so such a body moves nothing.
    let markers = flow
        .nodes
        .iter()
        .filter(|node| matches!(node.op, Some(Op::Loan(_))))
        .count();
    if markers != flow.loans.len() {
        return reads;
    }
    let mut after = Live::default();
    let mut scratch = Vec::new();
    for &i in &flow.reachable {
        let Some(op @ Op::LoadLocal(slot)) = flow.nodes[i].op else {
            continue;
        };
        if unrecorded[*slot as usize] {
            continue;
        }
        flow.after(i, &mut after, &mut scratch);
        if after
            .0
            .iter()
            .all(|id| flow.loans.get(id).is_some_and(|loan| loan.root != *slot))
        {
            reads.insert(op as *const Op);
        }
    }
    reads
}

/// Mark each slot that some `BorrowLocal` in `ops` borrows without a `Loan`
/// of that slot immediately before it.
fn unrecorded_borrows(ops: &[Op], unrecorded: &mut [bool; 256]) {
    let mut previous: Option<&Op> = None;
    for op in ops {
        match op {
            Op::BorrowLocal(slot, _) => {
                if !matches!(previous, Some(Op::Loan(loan)) if loan.root == *slot) {
                    unrecorded[*slot as usize] = true;
                }
            }
            Op::Match(arms) => arms
                .iter()
                .for_each(|arm| unrecorded_borrows(&arm.body, unrecorded)),
            Op::Loop { condition, body } => {
                unrecorded_borrows(condition, unrecorded);
                unrecorded_borrows(body, unrecorded);
            }
            Op::If {
                then,
                elifs,
                otherwise,
            } => {
                unrecorded_borrows(then, unrecorded);
                for arm in elifs.iter() {
                    unrecorded_borrows(&arm.condition, unrecorded);
                    unrecorded_borrows(&arm.body, unrecorded);
                }
                unrecorded_borrows(otherwise, unrecorded);
            }
            Op::Try { cleanup, .. } | Op::CheckedArith { cleanup, .. } => {
                unrecorded_borrows(cleanup, unrecorded)
            }
            Op::CheckedBlock { body, .. } | Op::CheckedFunction { body, .. } => {
                unrecorded_borrows(body, unrecorded)
            }
            _ => {}
        }
        previous = Some(op);
    }
}

/// The guard of a `lock_now()?` whose `Try` follows `before`: the frontend
/// emits `LockNow(guard)` and the branch building its `Result` immediately
/// before the `Try`. On the failing path that guard holds no lock.
fn attempted_lock(before: &[Op]) -> Option<u8> {
    let mut ops = before
        .iter()
        .rev()
        .filter(|op| !matches!(op, Op::Site(_) | Op::CallerSite(_)));
    match (ops.next(), ops.next()) {
        (Some(Op::Match(_)), Some(Op::Mutex(MutexOp::LockNow(slot)))) => Some(*slot),
        _ => None,
    }
}

impl Checker<'_, '_> {
    /// The verb for a direct access of local `root`. A write to a pipeline
    /// binding is `next(p)` stepping it, so it says "advance", as `Op::Next`
    /// does for a generator (issue #884).
    #[inline(never)]
    fn access_action(&self, root: u8, write: bool) -> &'static str {
        match (write, self.locals.get(usize::from(root))) {
            (true, Some(Ty::Iter(..))) => "advance",
            (true, _) => "modify",
            (false, _) => "read",
        }
    }
}
