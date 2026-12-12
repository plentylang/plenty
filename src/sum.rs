//! Concrete nominal sum types and their checked operations.
use crate::op::Ty;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Structural sums keep concrete producer symbols in nominal identity while
/// their display spelling describes the same payloads using source origins.
fn structural(mut ty: EnumType, identity: String) -> Ty {
    let display_name = std::mem::replace(&mut ty.name, identity);
    Ty::Enum(crate::nominal::Nominal::new(ty).with_display_name(display_name))
}

#[derive(Clone, Debug)]
pub struct EnumType {
    /// Structural builtins or a declared `@copy` contract. Payloads still decide each instance.
    pub copy: bool,
    pub facts: std::sync::OnceLock<crate::type_facts::Facts>,
    pub restricted_storage: bool,
    /// Declared `@redacted`: automatic formatting writes `Name(@redacted)`. See
    /// book/src/design/language/03-types/classes.md#redacted-types.
    pub redacted: bool,
    // Names are unique within a compilation; builtin names include concrete args.
    pub name: String,
    pub variants: Vec<Variant>,
    /// False only when no payload can need cleanup; see `Ty::managed`.
    pub managed: bool,
    /// Whether some payload actually needs cleanup; excluded from equality.
    pub managed_fields: std::sync::OnceLock<bool>,
    pub inline_range: bool,
    /// Layout cache, excluded from nominal type equality and hashing.
    pub payload_bytes: std::sync::OnceLock<usize>,
    /// Whether any variant keeps owner-local storage; excluded from equality.
    pub storage: std::sync::OnceLock<bool>,
    /// Tags ordered by variant name, built by the first `tag` lookup in a
    /// large enum; excluded from equality. The variants must not change after
    /// that lookup.
    pub by_name: std::sync::OnceLock<Vec<usize>>,
}

/// Enums up to this size are searched in declaration order, so the builtin
/// sums never build a name order.
const LINEAR_VARIANTS: usize = 16;

impl EnumType {
    /// The tag of the first variant called `name`.
    pub fn tag(&self, name: &str) -> Option<usize> {
        if self.variants.len() <= LINEAR_VARIANTS {
            return self.variants.iter().position(|v| v.name == name);
        }
        // Naming every variant of a large enum once, as a `match` with one
        // case per variant does, must not search them all each time
        // (issue #71).
        let order = self.by_name.get_or_init(|| {
            let mut order: Vec<usize> = (0..self.variants.len()).collect();
            // Stable, so equal names keep declaration order.
            order.sort_by(|&a, &b| self.variants[a].name.cmp(&self.variants[b].name));
            order
        });
        let first = order.partition_point(|&tag| self.variants[tag].name.as_str() < name);
        order
            .get(first)
            .copied()
            .filter(|&tag| self.variants[tag].name == name)
    }
}
impl PartialEq for EnumType {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}
impl Eq for EnumType {}
impl Hash for EnumType {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}
impl crate::nominal::Nominal<EnumType> {
    pub fn anonymous(&self) -> bool {
        self.name.starts_with("__plenty_sum[")
    }
    pub fn tag_bits(&self) -> u32 {
        self.get().variants.len().next_power_of_two().ilog2().max(1)
    }
    pub fn tuple(&self) -> bool {
        self.name.starts_with("tuple[")
    }
    pub fn propagatable(&self) -> bool {
        self.is_option() || self.is_result()
    }
    pub fn is_option(&self) -> bool {
        self.name.starts_with("Option[")
    }
    pub fn is_result(&self) -> bool {
        self.name.starts_with("Result[")
    }
    pub fn discards_error(&self) -> bool {
        self.is_result()
            && matches!(self.local().variants[1].fields.as_slice(), [Ty::Enum(t)] if &*t.name == "Failure")
    }
    /// Whether this Result can receive the source's error through `?`.
    pub fn accepts_result_error(&self, source: &Self) -> bool {
        self.is_result()
            && source.is_result()
            && (self.discards_error()
                || accepts(
                    &self.get().variants[1].fields[0],
                    &source.get().variants[1].fields[0],
                ))
    }
}

/// Canonical whole-type alternatives reuse the ordinary inline enum machinery.
pub fn anonymous(types: Vec<Ty>) -> Ty {
    let mut members = Vec::new();
    for ty in types {
        if let Ty::Enum(t) = &ty
            && t.anonymous()
        {
            members.extend(t.get().variants.iter().map(|v| v.fields[0].clone()));
            continue;
        }
        members.push(ty);
    }
    members.sort_by_key(Ty::identity_name);
    members.dedup();
    if members.len() == 1 {
        return members.pop().unwrap();
    }
    let identity = format!(
        "__plenty_sum[{}]",
        members
            .iter()
            .map(Ty::identity_name)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let display = members
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" | ");
    structural(
        EnumType {
            copy: true,
            facts: std::sync::OnceLock::new(),
            restricted_storage: members.iter().any(Ty::restricted_storage),
            redacted: false,
            name: display,
            managed: true,
            managed_fields: std::sync::OnceLock::new(),
            inline_range: members.iter().any(Ty::has_inline_range),
            payload_bytes: std::sync::OnceLock::new(),
            storage: std::sync::OnceLock::new(),
            by_name: std::sync::OnceLock::new(),
            variants: members
                .into_iter()
                .map(|ty| Variant {
                    name: ty.to_string(),
                    fields: vec![ty],
                })
                .collect(),
        },
        identity,
    )
}

pub fn members(ty: &Ty) -> Vec<Ty> {
    match ty {
        Ty::Enum(t) if t.anonymous() => t
            .get()
            .variants
            .iter()
            .map(|v| v.fields[0].clone())
            .collect(),
        _ => vec![ty.clone()],
    }
}

pub fn accepts(target: &Ty, source: &Ty) -> bool {
    if target == source {
        return true;
    }
    match (target, source) {
        (Ty::Enum(t), _) if t.anonymous() => {
            let allowed = members(target);
            members(source)
                .iter()
                .all(|member| allowed.contains(member))
        }
        (Ty::Enum(t), Ty::Enum(s)) if t.is_result() && s.is_result() => {
            t.get().variants[0].fields == s.get().variants[0].fields
                && accepts(
                    &t.get().variants[1].fields[0],
                    &s.get().variants[1].fields[0],
                )
        }
        _ => false,
    }
}

/// Resolves signature-only closures among `target`'s members from the
/// concrete producers in `source`, so `?` can return a retained job through
/// a declared error (issue #336). Each unresolved member takes at most one
/// producer; None means nothing in `target` can accept the source this way.
pub fn infer_producers(target: &Ty, source: &Ty) -> Option<Ty> {
    target.unresolved_producer()?;
    let mut allowed = members(target);
    let mut changed = false;
    for member in members(source) {
        if allowed.contains(&member) {
            continue;
        }
        let (slot, refined) = allowed.iter().enumerate().find_map(|(slot, t)| {
            t.unresolved_producer()?;
            crate::generator::refine(t, &member)
                .filter(Ty::heap_storable)
                .map(|refined| (slot, refined))
        })?;
        allowed[slot] = refined;
        changed = true;
    }
    changed.then(|| anonymous(allowed))
}

/// A declared member that already took a different producer for a closure
/// that `source` would otherwise propagate, for diagnostics.
pub fn producer_conflict(target: &Ty, source: &Ty) -> Option<Ty> {
    fn job(ty: &Ty) -> Option<(&str, Ty)> {
        let Ty::Enum(t) = ty else { return None };
        let (base, _) = t.name.split_once('[')?;
        match t.get().variants.first()?.fields.as_slice() {
            [closure @ Ty::Closure(_), ..] => Some((base, closure.clone())),
            _ => None,
        }
    }
    let allowed = members(target);
    members(source).into_iter().find_map(|member| {
        let (base, closure) = job(&member)?;
        allowed
            .iter()
            .find(|t| {
                job(t).is_some_and(|(b, c)| {
                    matches!((&c, &closure), (Ty::Closure(c), Ty::Closure(closure))
                        if b == base
                            && c.name != closure.name
                            && c.signature == closure.signature
                            && c.once == closure.once)
                })
            })
            .cloned()
    })
}

/// A payload-free marker for callers that deliberately discard error details.
pub fn failure() -> Ty {
    Ty::Enum(crate::nominal::Nominal::new(EnumType {
        copy: true,
        restricted_storage: false,
        redacted: false,
        name: "Failure".into(),
        variants: vec![Variant {
            name: "Unspecified".into(),
            fields: vec![],
        }],
        facts: std::sync::OnceLock::new(),
        managed: false,
        inline_range: false,
        payload_bytes: std::sync::OnceLock::new(),
        by_name: std::sync::OnceLock::new(),
        storage: std::sync::OnceLock::new(),
        managed_fields: std::sync::OnceLock::new(),
    }))
}

/// An allocation error must itself be constructible without allocating.
pub fn alloc_error() -> Ty {
    Ty::Enum(crate::nominal::Nominal::new(EnumType {
        copy: true,
        restricted_storage: false,
        redacted: false,
        name: "AllocError".into(),
        variants: ["OutOfMemory", "CapacityOverflow"]
            .into_iter()
            .map(|name| Variant {
                name: name.into(),
                fields: vec![],
            })
            .collect(),
        facts: std::sync::OnceLock::new(),
        managed: false,
        inline_range: false,
        payload_bytes: std::sync::OnceLock::new(),
        by_name: std::sync::OnceLock::new(),
        storage: std::sync::OnceLock::new(),
        managed_fields: std::sync::OnceLock::new(),
    }))
}

pub fn allocation_result() -> Ty {
    result(Ty::Unit, alloc_error())
}

/// The error of an `__actor_run` whose handler trapped. Not nameable in
/// source; std.actor matches it with a wildcard.
pub fn trapped() -> Ty {
    let Ty::Enum(template) = alloc_error() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.facts = std::sync::OnceLock::new();
    ty.name = "Trapped".into();
    ty.variants = vec![Variant {
        name: "Trap".into(),
        fields: vec![],
    }];
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

/// Native creation errors are represented inline, even under memory pressure.
pub fn thread_error() -> Ty {
    let Ty::Enum(template) = alloc_error() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.facts = std::sync::OnceLock::new();
    ty.name = "ThreadError".into();
    ty.variants = vec![Variant {
        name: "System".into(),
        fields: vec![Ty::I32],
    }];
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

/// A failed owned start returns the complete job and the native start code,
/// without allocating an error object. Every native start failure is
/// `Unavailable(job, code)`: the job comes first, as in the other errors that
/// return a moved input. Borrowed starts report `SpawnError[()]`: a loan cannot
/// be returned in an error.
pub fn spawn_error(job: Ty) -> Ty {
    let Ty::Enum(template) = option(job.clone()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = format!("SpawnError[{job}]");
    ty.variants = vec![Variant {
        name: "Unavailable".into(),
        fields: vec![job.clone(), Ty::I32],
    }];
    structural(ty, format!("SpawnError[{}]", job.identity_name()))
}

pub fn send_error(value: Ty) -> Ty {
    let Ty::Enum(template) = spawn_error(value.clone()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = format!("SendError[{value}]");
    ty.variants = ["Full", "Disconnected"]
        .into_iter()
        .map(|name| Variant {
            name: name.into(),
            fields: vec![value.clone()],
        })
        .collect();
    structural(ty, format!("SendError[{}]", value.identity_name()))
}

/// All three list families return the rejected element on an invalid index.
/// Preserve the original move-only contract of std.alloc.IndexError.
pub fn index_error(value: Ty) -> Ty {
    let Ty::Enum(template) = option(value.clone()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = format!("IndexError[{value}]");
    ty.copy = false;
    ty.variants = vec![Variant {
        name: "OutOfRange".into(),
        fields: vec![value.clone()],
    }];
    structural(ty, format!("IndexError[{}]", value.identity_name()))
}

pub fn list_insert_result(element: Ty) -> Ty {
    result(
        Ty::Unit,
        anonymous(vec![alloc_error(), index_error(element)]),
    )
}

/// Failed columnar append retains the complete submitted row.
pub fn append_error(value: Ty) -> Ty {
    let Ty::Enum(template) = send_error(value.clone()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = format!("AppendError[{value}]");
    ty.variants[0].name = "OutOfMemory".into();
    ty.variants[1].name = "CapacityOverflow".into();
    structural(ty, format!("AppendError[{}]", value.identity_name()))
}

/// Lazy dictionary initialization keeps arbitrary factory failures distinct
/// from the dictionary's own reservation failure.
pub fn dict_init_error(error: Ty) -> Ty {
    let Ty::Enum(template) = send_error(error.clone()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = format!("DictInitError[{error}]");
    ty.variants = vec![
        Variant {
            name: "Factory".into(),
            fields: vec![error.clone()],
        },
        Variant {
            name: "Allocation".into(),
            fields: vec![alloc_error()],
        },
    ];
    structural(ty, format!("DictInitError[{}]", error.identity_name()))
}

pub fn recv_error() -> Ty {
    let Ty::Enum(template) = alloc_error() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = "RecvError".into();
    ty.variants[0].name = "Empty".into();
    ty.variants[1].name = "Disconnected".into();
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

pub fn send_timeout_error(value: Ty) -> Ty {
    let Ty::Enum(template) = send_error(value.clone()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = format!("SendTimeoutError[{value}]");
    ty.variants[0].name = "Disconnected".into();
    ty.variants[1].name = "TimedOut".into();
    structural(ty, format!("SendTimeoutError[{}]", value.identity_name()))
}

pub fn recv_timeout_error() -> Ty {
    let Ty::Enum(template) = recv_error() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = "RecvTimeoutError".into();
    ty.variants[0].name = "Disconnected".into();
    ty.variants[1].name = "TimedOut".into();
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

/// Both alternatives carry one owned value in caller-provided inline storage.
pub fn selected(first: Ty, second: Ty) -> Ty {
    let Ty::Enum(template) = result(first.clone(), second.clone()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = format!("Selected[{first}, {second}]");
    ty.variants[0].name = "First".into();
    ty.variants[1].name = "Second".into();
    structural(
        ty,
        format!(
            "Selected[{}, {}]",
            first.identity_name(),
            second.identity_name()
        ),
    )
}

pub fn select_error() -> Ty {
    let Ty::Enum(template) = recv_error() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = "SelectError".into();
    ty.variants.push(Variant {
        name: "TimedOut".into(),
        fields: vec![],
    });
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

pub fn pool_error() -> Ty {
    let Ty::Enum(template) = result(Ty::Unit, alloc_error()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = "PoolError".into();
    ty.variants = vec![
        Variant {
            name: "Allocation".into(),
            fields: vec![alloc_error()],
        },
        Variant {
            name: "Thread".into(),
            fields: vec![thread_error()],
        },
    ];
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

pub fn submit_error(job: Ty) -> Ty {
    let Ty::Enum(template) = spawn_error(job.clone()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = format!("SubmitError[{job}]");
    ty.variants = ["Full", "Shutdown", "OutOfMemory", "CapacityOverflow"]
        .into_iter()
        .map(|name| Variant {
            name: name.into(),
            fields: vec![job.clone()],
        })
        .collect();
    structural(ty, format!("SubmitError[{}]", job.identity_name()))
}

/// The job-free form of a start error that retains its job: the same
/// variants with `()` payloads. One such member covers every job, so a
/// function can propagate several distinct closures through it.
pub fn job_free(error: &Ty) -> Option<Ty> {
    let Ty::Enum(t) = error else { return None };
    if t.name.starts_with("SpawnError[") {
        Some(spawn_error(Ty::Unit))
    } else if t.name.starts_with("SubmitError[") {
        Some(submit_error(Ty::Unit))
    } else {
        None
    }
}

pub fn future_error() -> Ty {
    let Ty::Enum(template) = failure() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = "FutureError".into();
    ty.variants[0].name = "Cancelled".into();
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

pub fn pool_map_error() -> Ty {
    let Ty::Enum(template) = result(alloc_error(), Ty::Unit) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = "PoolMapError".into();
    ty.variants[0].name = "Allocation".into();
    ty.variants[1] = Variant {
        name: "Shutdown".into(),
        fields: vec![],
    };
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

/// Preserve a worker's concrete error without allocating an error wrapper.
pub fn parallel_error(error: Ty) -> Ty {
    let identity = format!("ParallelError[{}]", error.identity_name());
    let Ty::Enum(template) = result(error.clone(), alloc_error()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = format!("ParallelError[{error}]");
    ty.variants = vec![
        Variant {
            name: "Allocation".into(),
            fields: vec![alloc_error()],
        },
        Variant {
            name: "Shutdown".into(),
            fields: vec![],
        },
        Variant {
            name: "Worker".into(),
            fields: vec![error],
        },
    ];
    structural(ty, identity)
}

/// Loader failures are fieldless markers with a three-bit inline discriminant.
pub fn load_error() -> Ty {
    let Ty::Enum(template) = alloc_error() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.facts = std::sync::OnceLock::new();
    ty.name = "LoadError".into();
    ty.variants = [
        "OutOfMemory",
        "CapacityOverflow",
        "InvalidPath",
        "OpenFailed",
        "InvalidSymbol",
        "MissingSymbol",
        "IncompatibleContract",
    ]
    .into_iter()
    .map(|name| Variant {
        name: name.into(),
        fields: vec![],
    })
    .collect();
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

pub fn data_error() -> Ty {
    let Ty::Enum(template) = result(Ty::Unit, alloc_error()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.facts = std::sync::OnceLock::new();
    ty.name = "DataError".into();
    ty.variants[0] = Variant {
        name: "InvalidUtf8".into(),
        fields: vec![],
    };
    ty.variants[1].name = "Allocation".into();
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

/// Conversion failures before a native C-string call. These errors allocate nothing.
pub fn c_str_error() -> Ty {
    let Ty::Enum(template) = data_error() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.facts = std::sync::OnceLock::new();
    ty.name = "CStrError".into();
    ty.variants[0].name = "EmbeddedNul".into();
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

/// `System` carries the operating system's code. The payload-free variants
/// are failures the runtime detects itself, for which no code exists. The
/// runtime builds these values by tag: keep the order in step with its
/// `text_io::Kind` and the count with `io::IO_ERROR_TAG_BITS`.
pub fn io_error() -> Ty {
    let Ty::Enum(template) = result(Ty::I32, data_error()) else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.facts = std::sync::OnceLock::new();
    ty.name = "IoError".into();
    ty.variants[0].name = "System".into();
    ty.variants[1].name = "Data".into();
    ty.variants.extend(
        [
            "InvalidMode",
            "Closed",
            "NotReadable",
            "NotWritable",
            "InvalidInput",
            "Unsupported",
            "Other",
        ]
        .map(|name| Variant {
            name: name.into(),
            fields: vec![],
        }),
    );
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

pub fn parse_error() -> Ty {
    let Ty::Enum(template) = alloc_error() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.facts = std::sync::OnceLock::new();
    ty.name = "ParseError".into();
    ty.variants[0].name = "Invalid".into();
    ty.variants[1].name = "OutOfRange".into();
    Ty::Enum(crate::nominal::Nominal::new(ty))
}

/// Integer conversion checks only representability, so matching its error
/// needs no arm for malformed text.
pub fn range_error() -> Ty {
    let Ty::Enum(template) = failure() else {
        unreachable!()
    };
    let mut ty = (*template.get()).clone();
    ty.name = "RangeError".into();
    ty.variants[0].name = "OutOfRange".into();
    Ty::Enum(crate::nominal::Nominal::new(ty))
}
#[derive(Clone, Debug)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<Ty>,
}

/// Structural products are single-variant inline enums.
pub fn tuple(fields: Vec<Ty>) -> Ty {
    let identity = format!(
        "tuple[{}]",
        fields
            .iter()
            .map(Ty::identity_name)
            .collect::<Vec<_>>()
            .join(", ")
    );
    structural(
        EnumType {
            copy: true,
            name: format!(
                "tuple[{}]",
                fields
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            facts: std::sync::OnceLock::new(),
            restricted_storage: fields.iter().any(|t| !t.heap_storable()),
            redacted: false,
            managed: true,
            inline_range: false,
            payload_bytes: std::sync::OnceLock::new(),
            by_name: std::sync::OnceLock::new(),
            storage: std::sync::OnceLock::new(),
            managed_fields: std::sync::OnceLock::new(),
            variants: vec![Variant {
                name: String::new(),
                fields,
            }],
        },
        identity,
    )
}

pub fn option(element: Ty) -> Ty {
    let identity = format!("Option[{}]", element.identity_name());
    structural(
        EnumType {
            copy: true,
            restricted_storage: element.restricted_storage(),
            redacted: false,
            name: format!("Option[{element}]"),
            facts: std::sync::OnceLock::new(),
            // Payloads may be forward nominal definitions during alias
            // resolution. Query actual cleanup lazily after finalization.
            managed: true,
            inline_range: element.has_inline_range(),
            payload_bytes: std::sync::OnceLock::new(),
            by_name: std::sync::OnceLock::new(),
            storage: std::sync::OnceLock::new(),
            managed_fields: std::sync::OnceLock::new(),
            variants: vec![
                Variant {
                    name: "Nothing".into(),
                    fields: vec![],
                },
                Variant {
                    name: "Some".into(),
                    fields: vec![element],
                },
            ],
        },
        identity,
    )
}
pub fn result(ok: Ty, error: Ty) -> Ty {
    let identity = format!("Result[{}, {}]", ok.identity_name(), error.identity_name());
    structural(
        EnumType {
            copy: true,
            restricted_storage: ok.restricted_storage() || error.restricted_storage(),
            redacted: false,
            name: format!("Result[{ok}, {error}]"),
            facts: std::sync::OnceLock::new(),
            managed: true,
            inline_range: ok.has_inline_range() || error.has_inline_range(),
            payload_bytes: std::sync::OnceLock::new(),
            by_name: std::sync::OnceLock::new(),
            storage: std::sync::OnceLock::new(),
            managed_fields: std::sync::OnceLock::new(),
            variants: vec![
                Variant {
                    name: "Ok".into(),
                    fields: vec![ok],
                },
                Variant {
                    name: "Err".into(),
                    fields: vec![error],
                },
            ],
        },
        identity,
    )
}

#[derive(Clone, Debug, PartialEq)]
pub enum EnumOp {
    Widen(Box<Ty>, Box<Ty>),
    /// Moves a sum into the subset of its members that a `match` proved holds
    /// the active one; the other members never reach it.
    Narrow(Box<Ty>, Box<Ty>),
    New(crate::nominal::Nominal<EnumType>, usize),
    Unwrap(crate::nominal::Nominal<EnumType>),
    /// Extract a trusted arithmetic method's success, trapping on overflow.
    ArithmeticValue(crate::nominal::Nominal<EnumType>),
    Tag(crate::nominal::Nominal<EnumType>),
    TagRef(crate::nominal::Nominal<EnumType>, bool),
    FieldRef(crate::nominal::Nominal<EnumType>, usize, usize, bool),
    Field(crate::nominal::Nominal<EnumType>, usize, usize),
    Take(crate::nominal::Nominal<EnumType>, usize, usize),
}
impl EnumOp {
    pub fn signature(&self) -> Option<(Vec<Ty>, Ty)> {
        Some(match self {
            Self::Widen(source, target) if accepts(target, source) => {
                (vec![(**source).clone()], (**target).clone())
            }
            Self::Widen(..) => return None,
            Self::Narrow(source, target)
                if matches!(&**source, Ty::Enum(t) if t.anonymous())
                    && matches!(&**target, Ty::Enum(t) if t.anonymous())
                    && accepts(source, target) =>
            {
                (vec![(**source).clone()], (**target).clone())
            }
            Self::Narrow(..) => return None,
            Self::Unwrap(t) if t.propagatable() => (
                vec![Ty::Enum(t.clone())],
                t.get().variants[usize::from(t.is_option())].fields[0].clone(),
            ),
            Self::ArithmeticValue(t) if t.is_result() => (
                vec![Ty::Enum(t.clone())],
                t.get().variants[0].fields[0].clone(),
            ),
            Self::Unwrap(_) | Self::ArithmeticValue(_) => return None,
            Self::New(t, tag) => (
                t.get().variants.get(*tag)?.fields.clone(),
                Ty::Enum(t.clone()),
            ),
            Self::Tag(t) => (vec![Ty::Enum(t.clone())], Ty::I64),
            Self::TagRef(t, mutable) => (
                vec![Ty::Ref(Arc::new(Ty::Enum(t.clone())), *mutable)],
                Ty::I64,
            ),
            Self::FieldRef(t, tag, field, mutable) => (
                vec![Ty::Ref(Arc::new(Ty::Enum(t.clone())), *mutable)],
                Ty::Ref(
                    Arc::new(t.get().variants.get(*tag)?.fields.get(*field)?.clone()),
                    *mutable,
                ),
            ),
            Self::Field(t, tag, field) | Self::Take(t, tag, field) => (
                vec![Ty::Enum(t.clone())],
                t.get().variants.get(*tag)?.fields.get(*field)?.clone(),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(names: &[String]) -> EnumType {
        let Ty::Enum(template) = failure() else {
            unreachable!()
        };
        let mut ty = (*template.get()).clone();
        ty.variants = names
            .iter()
            .map(|name| Variant {
                name: name.clone(),
                fields: vec![],
            })
            .collect();
        ty
    }

    /// Small enums are searched in declaration order and large ones through
    /// the name order; both must name the first variant with a given name.
    #[test]
    fn tag_finds_the_first_variant_with_a_name() {
        for count in [1, LINEAR_VARIANTS, LINEAR_VARIANTS + 1, 500] {
            // `V10` sorts before `V2`, so name order differs from tag order.
            let mut names: Vec<String> = (0..count).map(|i| format!("V{i}")).collect();
            names.push("V0".into());
            let ty = named(&names);
            for (tag, name) in names.iter().enumerate().take(count) {
                assert_eq!(ty.tag(name), Some(tag), "{name} of {count}");
            }
            for unknown in ["", "V", "U9", "V00", "W", &format!("V{count}")] {
                assert_eq!(ty.tag(unknown), None, "{unknown} of {count}");
            }
        }
    }
}
