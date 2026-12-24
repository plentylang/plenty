//! Concrete nominal sum types and their checked operations.
use crate::op::Ty;
use std::hash::{Hash, Hasher};

/// Structural sums keep concrete producer symbols in nominal identity while
/// their display spelling describes the same payloads using source origins.
fn structural(mut ty: EnumType, identity: String) -> Ty {
    let display_name = std::mem::replace(&mut ty.name, identity);
    Ty::Enum(crate::nominal::Nominal::new(ty).with_display_name(display_name))
}

fn builtin_enum(name: &str, variants: Vec<Variant>) -> Ty {
    Ty::Enum(crate::nominal::Nominal::new(EnumType {
        copy: true,
        restricted_storage: false,
        redacted: false,
        compare: None,
        name: name.into(),
        variants,
        facts: std::sync::OnceLock::new(),
        managed: false,
        inline_range: false,
        payload_bytes: std::sync::OnceLock::new(),
        by_name: std::sync::OnceLock::new(),
        storage: std::sync::OnceLock::new(),
        managed_fields: std::sync::OnceLock::new(),
    }))
}

fn structural_enum(
    display: String,
    identity: String,
    copy: bool,
    restricted_storage: bool,
    inline_range: bool,
    variants: Vec<Variant>,
) -> Ty {
    structural(
        EnumType {
            copy,
            restricted_storage,
            redacted: false,
            compare: None,
            name: display,
            variants,
            facts: std::sync::OnceLock::new(),
            managed: true,
            inline_range,
            payload_bytes: std::sync::OnceLock::new(),
            by_name: std::sync::OnceLock::new(),
            storage: std::sync::OnceLock::new(),
            managed_fields: std::sync::OnceLock::new(),
        },
        identity,
    )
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
    /// The symbol of a declared `__cmp__`; see `ClassType::compare`.
    pub compare: Option<String>,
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
            compare: None,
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
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "Failure",
            vec![Variant {
                name: "Unspecified".into(),
                fields: vec![],
            }],
        )
    })
    .clone()
}

/// An allocation error must itself be constructible without allocating.
pub fn alloc_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "AllocError",
            ["OutOfMemory", "CapacityOverflow"]
                .into_iter()
                .map(|name| Variant {
                    name: name.into(),
                    fields: vec![],
                })
                .collect(),
        )
    })
    .clone()
}

pub fn allocation_result() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| result(Ty::Unit, alloc_error())).clone()
}

/// The error of an `__actor_run` whose handler trapped. Not nameable in
/// source; std.actor matches it with a wildcard.
pub fn trapped() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "Trapped",
            vec![Variant {
                name: "Trap".into(),
                fields: vec![],
            }],
        )
    })
    .clone()
}

/// Native creation errors are represented inline, even under memory pressure.
pub fn thread_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "ThreadError",
            vec![Variant {
                name: "System".into(),
                fields: vec![Ty::I32],
            }],
        )
    })
    .clone()
}

/// A failed owned start returns the complete job and the native start code,
/// without allocating an error object. Every native start failure is
/// `Unavailable(job, code)`: the job comes first, as in the other errors that
/// return a moved input. Borrowed starts report `SpawnError[()]`: a loan cannot
/// be returned in an error.
pub fn spawn_error(job: Ty) -> Ty {
    let build = |job: Ty| {
        let display = format!("SpawnError[{job}]");
        let identity = format!("SpawnError[{}]", job.identity_name());
        let restricted = job.restricted_storage();
        let inline_range = job.has_inline_range();
        structural_enum(
            display,
            identity,
            true,
            restricted,
            inline_range,
            vec![Variant {
                name: "Unavailable".into(),
                fields: vec![job, Ty::I32],
            }],
        )
    };
    if job == Ty::Unit {
        static UNIT: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
        return UNIT.get_or_init(|| build(Ty::Unit)).clone();
    }
    build(job)
}

pub fn send_error(value: Ty) -> Ty {
    let display = format!("SendError[{value}]");
    let identity = format!("SendError[{}]", value.identity_name());
    let restricted = value.restricted_storage();
    let inline_range = value.has_inline_range();
    structural_enum(
        display,
        identity,
        true,
        restricted,
        inline_range,
        vec![
            Variant {
                name: "Full".into(),
                fields: vec![value.clone()],
            },
            Variant {
                name: "Disconnected".into(),
                fields: vec![value],
            },
        ],
    )
}

/// All three list families return the rejected element on an invalid index.
/// Preserve the original move-only contract of std.alloc.IndexError.
pub fn index_error(value: Ty) -> Ty {
    let display = format!("IndexError[{value}]");
    let identity = format!("IndexError[{}]", value.identity_name());
    let restricted = value.restricted_storage();
    let inline_range = value.has_inline_range();
    structural_enum(
        display,
        identity,
        false,
        restricted,
        inline_range,
        vec![Variant {
            name: "OutOfRange".into(),
            fields: vec![value],
        }],
    )
}

pub fn list_insert_result(element: Ty) -> Ty {
    result(
        Ty::Unit,
        anonymous(vec![alloc_error(), index_error(element)]),
    )
}

/// Failed columnar append retains the complete submitted row.
pub fn append_error(value: Ty) -> Ty {
    let display = format!("AppendError[{value}]");
    let identity = format!("AppendError[{}]", value.identity_name());
    let restricted = value.restricted_storage();
    let inline_range = value.has_inline_range();
    structural_enum(
        display,
        identity,
        true,
        restricted,
        inline_range,
        vec![
            Variant {
                name: "OutOfMemory".into(),
                fields: vec![value.clone()],
            },
            Variant {
                name: "CapacityOverflow".into(),
                fields: vec![value],
            },
        ],
    )
}

/// Lazy dictionary initialization keeps arbitrary factory failures distinct
/// from the dictionary's own reservation failure.
pub fn dict_init_error(error: Ty) -> Ty {
    let display = format!("DictInitError[{error}]");
    let identity = format!("DictInitError[{}]", error.identity_name());
    let restricted = error.restricted_storage();
    let inline_range = error.has_inline_range();
    structural_enum(
        display,
        identity,
        true,
        restricted,
        inline_range,
        vec![
            Variant {
                name: "Factory".into(),
                fields: vec![error],
            },
            Variant {
                name: "Allocation".into(),
                fields: vec![alloc_error()],
            },
        ],
    )
}

pub fn recv_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "RecvError",
            ["Empty", "Disconnected"]
                .into_iter()
                .map(|name| Variant {
                    name: name.into(),
                    fields: vec![],
                })
                .collect(),
        )
    })
    .clone()
}

pub fn send_timeout_error(value: Ty) -> Ty {
    let display = format!("SendTimeoutError[{value}]");
    let identity = format!("SendTimeoutError[{}]", value.identity_name());
    let restricted = value.restricted_storage();
    let inline_range = value.has_inline_range();
    structural_enum(
        display,
        identity,
        true,
        restricted,
        inline_range,
        vec![
            Variant {
                name: "Disconnected".into(),
                fields: vec![value.clone()],
            },
            Variant {
                name: "TimedOut".into(),
                fields: vec![value],
            },
        ],
    )
}

pub fn recv_timeout_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "RecvTimeoutError",
            ["Disconnected", "TimedOut"]
                .into_iter()
                .map(|name| Variant {
                    name: name.into(),
                    fields: vec![],
                })
                .collect(),
        )
    })
    .clone()
}

/// Both alternatives carry one owned value in caller-provided inline storage.
pub fn selected(first: Ty, second: Ty) -> Ty {
    let display = format!("Selected[{first}, {second}]");
    let identity = format!(
        "Selected[{}, {}]",
        first.identity_name(),
        second.identity_name()
    );
    let restricted = first.restricted_storage() || second.restricted_storage();
    let inline_range = first.has_inline_range() || second.has_inline_range();
    structural_enum(
        display,
        identity,
        true,
        restricted,
        inline_range,
        vec![
            Variant {
                name: "First".into(),
                fields: vec![first],
            },
            Variant {
                name: "Second".into(),
                fields: vec![second],
            },
        ],
    )
}

pub fn select_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "SelectError",
            ["Empty", "Disconnected", "TimedOut"]
                .into_iter()
                .map(|name| Variant {
                    name: name.into(),
                    fields: vec![],
                })
                .collect(),
        )
    })
    .clone()
}

pub fn pool_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "PoolError",
            vec![
                Variant {
                    name: "Allocation".into(),
                    fields: vec![alloc_error()],
                },
                Variant {
                    name: "Thread".into(),
                    fields: vec![thread_error()],
                },
            ],
        )
    })
    .clone()
}

pub fn submit_error(job: Ty) -> Ty {
    let build = |job: Ty| {
        let display = format!("SubmitError[{job}]");
        let identity = format!("SubmitError[{}]", job.identity_name());
        let restricted = job.restricted_storage();
        let inline_range = job.has_inline_range();
        structural_enum(
            display,
            identity,
            true,
            restricted,
            inline_range,
            ["Full", "Shutdown", "OutOfMemory", "CapacityOverflow"]
                .into_iter()
                .map(|name| Variant {
                    name: name.into(),
                    fields: vec![job.clone()],
                })
                .collect(),
        )
    };
    if job == Ty::Unit {
        static UNIT: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
        return UNIT.get_or_init(|| build(Ty::Unit)).clone();
    }
    build(job)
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
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "FutureError",
            vec![Variant {
                name: "Cancelled".into(),
                fields: vec![],
            }],
        )
    })
    .clone()
}

pub fn pool_map_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "PoolMapError",
            vec![
                Variant {
                    name: "Allocation".into(),
                    fields: vec![alloc_error()],
                },
                Variant {
                    name: "Shutdown".into(),
                    fields: vec![],
                },
            ],
        )
    })
    .clone()
}

/// Preserve a worker's concrete error without allocating an error wrapper.
pub fn parallel_error(error: Ty) -> Ty {
    let display = format!("ParallelError[{error}]");
    let identity = format!("ParallelError[{}]", error.identity_name());
    let restricted = error.restricted_storage();
    let inline_range = error.has_inline_range();
    structural_enum(
        display,
        identity,
        true,
        restricted,
        inline_range,
        vec![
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
        ],
    )
}

/// Loader failures are fieldless markers with a three-bit inline discriminant.
pub fn load_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "LoadError",
            [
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
            .collect(),
        )
    })
    .clone()
}

pub fn data_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "DataError",
            vec![
                Variant {
                    name: "InvalidUtf8".into(),
                    fields: vec![],
                },
                Variant {
                    name: "Allocation".into(),
                    fields: vec![alloc_error()],
                },
            ],
        )
    })
    .clone()
}

/// Conversion failures before a native C-string call. These errors allocate nothing.
pub fn c_str_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "CStrError",
            vec![
                Variant {
                    name: "EmbeddedNul".into(),
                    fields: vec![],
                },
                Variant {
                    name: "Allocation".into(),
                    fields: vec![alloc_error()],
                },
            ],
        )
    })
    .clone()
}

/// `System` carries the operating system's code. The payload-free variants
/// are failures the runtime detects itself, for which no code exists. The
/// runtime builds these values by tag: keep the order in step with its
/// `text_io::Kind` and the count with `io::IO_ERROR_TAG_BITS`.
pub fn io_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        let mut variants = vec![
            Variant {
                name: "System".into(),
                fields: vec![Ty::I32],
            },
            Variant {
                name: "Data".into(),
                fields: vec![data_error()],
            },
        ];
        variants.extend(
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
        builtin_enum("IoError", variants)
    })
    .clone()
}

pub fn parse_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "ParseError",
            ["Invalid", "OutOfRange"]
                .into_iter()
                .map(|name| Variant {
                    name: name.into(),
                    fields: vec![],
                })
                .collect(),
        )
    })
    .clone()
}

/// Integer conversion checks only representability, so matching its error
/// needs no arm for malformed text.
pub fn range_error() -> Ty {
    static TY: std::sync::OnceLock<Ty> = std::sync::OnceLock::new();
    TY.get_or_init(|| {
        builtin_enum(
            "RangeError",
            vec![Variant {
                name: "OutOfRange".into(),
                fields: vec![],
            }],
        )
    })
    .clone()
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
            compare: None,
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
            compare: None,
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
            compare: None,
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
    /// A comparison's -1, 0 or 1 -> `std.order.Order`, whose tags are one more.
    Ordered(crate::nominal::Nominal<EnumType>),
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
            Self::Ordered(t) => (vec![Ty::I64], Ty::Enum(t.clone())),
            Self::TagRef(t, mutable) => (
                vec![Ty::Ref(Ty::arc(Ty::Enum(t.clone())), *mutable)],
                Ty::I64,
            ),
            Self::FieldRef(t, tag, field, mutable) => (
                vec![Ty::Ref(Ty::arc(Ty::Enum(t.clone())), *mutable)],
                Ty::Ref(
                    Ty::arc(t.get().variants.get(*tag)?.fields.get(*field)?.clone()),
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
        EnumType {
            copy: true,
            restricted_storage: false,
            redacted: false,
            compare: None,
            name: "Named".into(),
            variants: names
                .iter()
                .map(|name| Variant {
                    name: name.clone(),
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
        }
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

    #[test]
    fn parameterless_builtin_sums_share_cached_definitions_and_facts() {
        type BuiltinCase = (&'static str, usize, fn() -> Ty);
        let builtins: &[BuiltinCase] = &[
            ("Failure", 1, failure),
            ("AllocError", 2, alloc_error),
            ("Result[(), AllocError]", 2, allocation_result),
            ("Trapped", 1, trapped),
            ("ThreadError", 1, thread_error),
            ("RecvError", 2, recv_error),
            ("RecvTimeoutError", 2, recv_timeout_error),
            ("SelectError", 3, select_error),
            ("PoolError", 2, pool_error),
            ("FutureError", 1, future_error),
            ("PoolMapError", 2, pool_map_error),
            ("LoadError", 7, load_error),
            ("DataError", 2, data_error),
            ("CStrError", 2, c_str_error),
            ("IoError", 9, io_error),
            ("ParseError", 2, parse_error),
            ("RangeError", 1, range_error),
        ];
        for &(name, variants, build) in builtins {
            let first = build();
            let second = build();
            assert_eq!(first, second);
            assert!(!first.managed(), "{name} should not need managed cleanup");
            assert!(first.facts().copyable, "{name} should be copyable");
            let (Ty::Enum(a), Ty::Enum(b)) = (&first, &second) else {
                unreachable!()
            };
            assert_eq!(&*a.name, name);
            assert_eq!(a.get().variants.len(), variants, "{name}");
            assert!(
                std::sync::Arc::ptr_eq(&a.get(), &b.get()),
                "{name} should reuse cached EnumType"
            );
        }
    }

    #[test]
    fn job_free_and_unit_start_errors_share_cached_definitions() {
        for (direct, concrete) in [
            (spawn_error(Ty::Unit), spawn_error(Ty::I64)),
            (submit_error(Ty::Unit), submit_error(Ty::I64)),
        ] {
            let free = job_free(&concrete).expect("job-free start error");
            assert_eq!(direct, free);
            let (Ty::Enum(a), Ty::Enum(b)) = (&direct, &free) else {
                unreachable!()
            };
            assert!(std::sync::Arc::ptr_eq(&a.get(), &b.get()));
        }
        assert_eq!(job_free(&alloc_error()), None);
        assert_eq!(job_free(&Ty::I64), None);
    }
}
