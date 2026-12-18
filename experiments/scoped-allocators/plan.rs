//! Policy demand and reachability in the source call graph. Overrides cut
//! incoming demand. Iterate to a fixed point so recursion and shared callees
//! do not require unfolding a call tree or knowing any allocator identity.
use super::*;

#[derive(Default)]
pub(super) struct Plan {
    pub locals: LocalUses,
    pub selected: HashSet<String>,
    pub ordinary: HashSet<String>,
    pub addresses: HashSet<String>,
    pub generators: HashSet<String>,
    pub methods: HashSet<String>,
    pub constructors: HashSet<String>,
    pub dispatch: bool,
}

impl Plan {
    // A selected library forwarder always needs a separate body. The
    // untouched library can call its ordinary entry even in shared mode.
    pub fn separate_body(&self, name: &str) -> bool {
        forwards_policy(name) || self.ordinary.contains(name) && !self.constructors.contains(name)
    }
}

// Receiver types are resolved later. Include every candidate in demand
// analysis, then inspect the resolved signature at the actual call.
pub(super) fn method_group(name: &str) -> String {
    format!("$method.{name}")
}

// The byte constructors and UTF-8 conversion helpers have native bodies.
// Their selected implementations accept the same arguments, including
// the diagnostic mode in lossy_in, and call these Allocator methods.
pub(super) fn byte_factory(name: &str) -> Option<&'static str> {
    Some(match name {
        "std.bytes.empty" | "std.bytes.with_capacity" => "bytes_with_capacity",
        "std.bytes.from_list" | "std.bytes.from_bytes" => "slice_bytes",
        "std.bytes.text_in" => "decode_text",
        "std.bytes.lossy_in" => "decode_text_lossy",
        _ => return None,
    })
}

// A generic storage, reader or writer argument can call back into user code.
// Follow these bodies even for explicit *_in calls. The argument still
// controls its named role, and its methods can also allocate independently.
pub(super) fn forwards_policy(name: &str) -> bool {
    byte_factory(name).is_some()
        || name
            .strip_suffix("_in")
            .and_then(selected_function)
            .is_some()
        || matches!(
            name,
            "std.bytes.from_text"
                | "std.bytes.to_text"
                | "std.url.optional"
                | "std.url.text_of"
                | "std.url.decoded_part"
                | "std.json.decoder"
                | "std.json.parse_text"
                | "std.json.parse"
                | "std.json.builder"
                | "std.json.read_value"
                | "std.json.read_event"
                | "std.json.refill"
                | "std.json.write_value"
                | "std.json.write_value_in"
                | "std.json.write_encoded"
                | "std.json.write_pending"
                | "std.io.write_all"
        )
}

pub(super) fn byte_projection(owner: &str, name: &str) -> Option<&'static str> {
    match (owner, name) {
        ("std.bytes.Bytes", "slice") => Some("slice_bytes"),
        ("std.bytes.Bytes", "to_list") => Some("slice"),
        _ => None,
    }
}

pub(super) fn forwards_method(owner: &str, name: &str) -> bool {
    byte_projection(owner, name).is_some()
        || matches!(
            (owner, name),
            (
                "std.collections.Counter",
                "most_common_in" | "least_common_in" | "ranked" | "cutoff" | "update"
            ) | ("std.db.kv.Store", "get_in")
                | ("std.db.kv.Scan", "next_in")
                | ("std.db.sqlite.Statement", "blob_in" | "optional_blob_in")
                | ("std.db.sqlite.rows.Reader", "collect_in")
                | ("std.url.Url", "to_string_in")
                | ("std.json.Builder", "accept")
                | (
                    "std.json.Decoder",
                    "next" | "advance" | "at_end" | "string" | "number" | "end_number"
                )
                | (
                    "std.bytes.Bytes",
                    "copy" | "to_text" | "to_text_range" | "to_text_lossy" | "to_text_lossy_range"
                )
                | (
                    "std.alloc.Allocator",
                    "sort_stable_by_key" | "sort_by_cached_key"
                )
        )
}

#[derive(Default)]
pub(super) struct Routes {
    pub fresh: bool,
    pub calls: Vec<(String, Option<bool>)>,
    pub error: Option<Box<dyn Error>>,
    pub selects: bool,
    pub indirect: bool,
}

pub(super) fn analyze(program: &mut modules::Resolved, locals: LocalUses) -> Result<Plan> {
    let mut plan = Plan {
        locals,
        ..Plan::default()
    };
    let user = |at: &Token| {
        !at.source()
            .is_some_and(|s| program.standard_sources.contains(&s))
    };
    let mut graph = HashMap::default();
    for f in &mut program.functions {
        if forwards_policy(&f.name) || user(&f.at) && !support_function(&f.name) {
            if arena_arity(&f.name).is_some()
                || ["current", "use", "system", "scratch", "promote"]
                    .iter()
                    .any(|name| special(&f.name, name))
            {
                return Err(f
                    .at
                    .error("name reserved by the scoped allocator experiment"));
            }
            if f.foreign.is_some() || f.export.is_some() {
                return Err(f
                    .at
                    .error("scoped allocator experiment requires closed functions"));
            }
            if f.output.name.as_deref() == Some("Generator") {
                plan.generators.insert(f.name.clone());
            }
            let mut routes = rewrite::routes(f, &mut plan.addresses, &plan.locals);
            routes.fresh |= byte_factory(&f.name).is_some();
            if let Some(error) = routes.error.take() {
                return Err(error);
            }
            graph.insert(f.name.clone(), routes);
        }
    }
    for c in &program.classes {
        if user(&c.at) && (c.storage.is_some() || c.newtype.is_some()) {
            return Err(c
                .at
                .error("scoped allocator experiment excludes custom storage"));
        }
    }
    let classes = program
        .classes
        .iter_mut()
        .map(|c| (&c.at, &c.name, &mut c.methods));
    let enums = program
        .enums
        .iter_mut()
        .map(|e| (&e.at, &e.name, &mut e.methods));
    let mut destructors = Vec::new();
    for (at, owner, methods) in classes.chain(enums) {
        let library = !user(at);
        if support_class(owner) {
            continue;
        }
        for f in methods {
            // Counter creates a fresh dictionary in its initializer. Later
            // insertions grow that dictionary through its original owner.
            let constructor = owner == "std.collections.Counter" && f.name == "__init__";
            if library && !constructor && !forwards_method(owner, &f.name) {
                continue;
            }
            if matches!(f.name.as_str(), "__encode__" | "__decode__") {
                continue;
            }
            if f.inputs.first().is_none_or(|(name, _)| name != "self") {
                return Err(f
                    .at
                    .error("scoped allocator experiment requires a method receiver"));
            }
            if f.foreign.is_some() || f.export.is_some() {
                return Err(f
                    .at
                    .error("scoped allocator experiment requires closed methods"));
            }
            let symbol = crate::record::method(owner, &f.name);
            if f.name == "__init__" {
                // The generated constructor forwards every initializer
                // argument after self, including the borrowed policy.
                graph
                    .entry(owner.clone())
                    .or_default()
                    .calls
                    .push((symbol.clone(), None));
                plan.constructors.insert(owner.clone());
            } else if f.name == "__del__" {
                destructors.push((symbol.clone(), f.at.clone()));
            } else {
                if f.name.starts_with("__") || matches!(f.name.as_str(), "display" | "debug") {
                    return Err(f
                        .at
                        .error("scoped allocator experiment excludes implicit method hooks"));
                }
                graph
                    .entry(method_group(&f.name))
                    .or_default()
                    .calls
                    .push((symbol.clone(), None));
            }
            let mut routes = rewrite::routes(f, &mut plan.addresses, &plan.locals);
            if byte_projection(owner, &f.name).is_some() {
                routes.fresh = true;
                if f.name == "slice"
                    && !matches!(f.body.first().map(|s| &s.kind), Some(Statement::If { .. }))
                {
                    return Err(f.at.error("expected a range check before Bytes.slice"));
                }
            }
            // The allocator's sort intrinsics call the user's key indirectly.
            if library && owner == "std.alloc.Allocator" {
                routes.indirect = true;
            }
            if let Some(error) = routes.error.take() {
                return Err(error);
            }
            graph.insert(symbol.clone(), routes);
            plan.methods.insert(symbol);
        }
    }
    plan.addresses.retain(|name| graph.contains_key(name));
    let mut needed = HashSet::default();
    let mut callers: HashMap<&str, Vec<&str>> = HashMap::default();
    let mut stack = Vec::new();
    for (name, routes) in &graph {
        if routes.fresh {
            stack.push(name.as_str());
        }
        for (callee, mode) in &routes.calls {
            if mode.is_none() {
                callers.entry(callee).or_default().push(name);
            }
        }
    }
    let propagate = |needed: &mut HashSet<_>, stack: &mut Vec<_>| {
        while let Some(name) = stack.pop() {
            if needed.insert(name)
                && let Some(parents) = callers.get(name)
            {
                stack.extend(parents.iter().copied());
            }
        }
    };
    propagate(&mut needed, &mut stack);

    // Thin function values must all agree on a calling convention, including
    // a non-allocating target of the same type. Only widen that convention
    // for a graph in which a selected call can reach an allocating target.
    plan.dispatch = graph.values().any(|r| r.selects)
        && plan.addresses.iter().any(|n| needed.contains(n.as_str()));
    if plan.dispatch {
        for (name, routes) in &graph {
            if routes.indirect || plan.addresses.contains(name) {
                stack.push(name);
            }
        }
        propagate(&mut needed, &mut stack);
    }

    for (symbol, at) in destructors {
        if needed.contains(symbol.as_str()) {
            return Err(
                at.error("scoped allocator experiment requires an observation-only destructor")
            );
        }
    }
    if let Some(name) = plan
        .constructors
        .intersection(&plan.addresses)
        .find(|name| needed.contains(name.as_str()))
    {
        return Err(format!(
            "scoped allocator experiment requires direct construction of `{name}`"
        )
        .into());
    }
    let mut pending = vec![("main", false)];
    pending.extend(plan.methods.iter().map(|name| (name.as_str(), false)));
    pending.extend(plan.addresses.iter().map(|name| (name.as_str(), false)));
    if plan.dispatch {
        pending.extend(plan.addresses.iter().map(|name| (name.as_str(), true)));
    }
    while let Some((name, inherits)) = pending.pop() {
        let Some(routes) = graph.get(name) else {
            continue;
        };
        let inherits = inherits && needed.contains(name);
        let reached = if inherits {
            &mut plan.selected
        } else {
            &mut plan.ordinary
        };
        if reached.insert(name.to_owned()) {
            pending.extend(
                routes
                    .calls
                    .iter()
                    .map(|(target, mode)| (target.as_str(), mode.unwrap_or(inherits))),
            );
        }
    }
    Ok(plan)
}
