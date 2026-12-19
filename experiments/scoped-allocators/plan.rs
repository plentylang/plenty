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
    pub jobs: HashSet<String>,
    pub methods: HashSet<String>,
    pub constructors: HashSet<String>,
    pub dispatch: bool,
}

impl Plan {
    // A selected library function always needs a separate body. The
    // untouched library can call its ordinary entry even in shared mode.
    pub fn separate_body(&self, name: &str) -> bool {
        !self.constructors.contains(name)
            && (name.starts_with("std.") || self.ordinary.contains(name))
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
        "std.bytes.lossy_in" => "decode_text_lossy",
        _ => return None,
    })
}

// Native reads construct their result outside Plenty. Select the adapter
// at the defining method so callers see only its ordinary signature.
pub(super) enum Projection {
    Bytes(&'static str),
    Statement(&'static str),
}

pub(super) fn projection(owner: &str, name: &str) -> Option<Projection> {
    use Projection::*;
    match (owner, name) {
        ("std.bytes.Bytes", "slice") => Some(Bytes("slice_bytes")),
        ("std.bytes.Bytes", "to_list") => Some(Bytes("slice")),
        ("std.db.sqlite.Statement", "column_name") => Some(Statement("column_name_in")),
        ("std.db.sqlite.Statement", "text") => Some(Statement("text_in")),
        ("std.db.sqlite.Statement", "blob") => Some(Statement("blob_in")),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Routes {
    pub fresh: bool,
    pub jobs: Vec<String>,
    pub calls: Vec<(String, Option<bool>)>,
    pub error: Option<Box<dyn Error>>,
    pub selected_indirect: bool,
    pub indirect: bool,
}

impl Routes {
    pub fn call_value(&mut self, level: usize, selected: bool) {
        self.indirect |= level == 0;
        self.selected_indirect |= level > 0 && selected;
    }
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
        // Ordinary Plenty bodies use the same call graph in a package and
        // in std. Interface modules include the allocation machinery itself.
        let include = if user(&f.at) {
            !reserved(&f.name)
        } else {
            f.at.source().is_some_and(|s| s.ends_with(".plenty"))
        };
        if include {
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
        .map(|c| (&c.at, &c.name, &mut c.methods, c.storage.is_some()));
    let enums = program
        .enums
        .iter_mut()
        .map(|e| (&e.at, &e.name, &mut e.methods, false));
    let mut destructors = Vec::new();
    for (at, owner, methods, storage) in classes.chain(enums) {
        let library = !user(at);
        if reserved(owner) {
            continue;
        }
        for f in methods {
            let sort = owner == "std.alloc.Allocator"
                && matches!(f.name.as_str(), "sort_stable_by_key" | "sort_by_cached_key");
            // The fixed and static collections live in an interface module.
            // Their factories and projections are ordinary Plenty bodies.
            if library
                && !sort
                && (!storage && !at.source().is_some_and(|s| s.ends_with(".plenty"))
                    || f.name.starts_with("__") && f.name != "__init__"
                    || matches!(f.name.as_str(), "display" | "debug"))
            {
                continue;
            }
            if matches!(f.name.as_str(), "__encode__" | "__decode__") {
                continue;
            }
            if !library && f.inputs.first().is_none_or(|(name, _)| name != "self") {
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
            if projection(owner, &f.name).is_some() {
                routes.fresh = true;
                if f.name == "slice"
                    && !matches!(f.body.first().map(|s| &s.kind), Some(Statement::If { .. }))
                {
                    return Err(f.at.error("expected a range check before Bytes.slice"));
                }
            }
            // The allocator's sort intrinsics call the user's key indirectly.
            if sort {
                routes.indirect = true;
            }
            if let Some(error) = routes.error.take() {
                return Err(error);
            }
            graph.insert(symbol.clone(), routes);
            plan.methods.insert(symbol);
        }
    }
    // Even an unused provider registers callbacks. Include the examples
    // requested by this program before checking worker and cleanup effects.
    let used = |name: &str| {
        example_provider(name).is_none_or(|example| {
            graph
                .values()
                .any(|r| r.calls.iter().any(|(callee, _)| special(callee, example)))
        })
    };
    program.functions.retain(|f| used(&f.name));
    program.classes.retain(|c| used(&c.name));
    plan.addresses.retain(|name| graph.contains_key(name));
    let mut needed = HashSet::default();
    let mut callers: HashMap<&str, Vec<&str>> = HashMap::default();
    let mut stack = Vec::new();
    for (name, routes) in &graph {
        plan.jobs.extend(routes.jobs.iter().cloned());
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
    if plan.addresses.iter().any(|n| needed.contains(n.as_str())) {
        let mut indirect = HashSet::default();
        for (name, routes) in &graph {
            if routes.indirect {
                stack.push(name);
            }
        }
        propagate(&mut indirect, &mut stack);
        plan.dispatch = graph.values().any(|r| {
            r.selected_indirect
                || r.calls
                    .iter()
                    .any(|(target, mode)| *mode == Some(true) && indirect.contains(target.as_str()))
        });
        if plan.dispatch {
            needed.extend(indirect);
            stack.extend(plan.addresses.iter().map(String::as_str));
            propagate(&mut needed, &mut stack);
        }
    }

    for (symbol, at) in destructors {
        if needed.contains(symbol.as_str()) {
            // Drop glue has no implicit policy argument. An owner can outlive
            // its creation scope and be released under a different selection.
            return Err(at.error(
                "`__del__` cannot inherit a scoped allocator. Use `with use(&provider)` or `with system()` inside the destructor",
            ));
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
