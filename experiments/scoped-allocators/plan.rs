//! Policy demand and reachability in the source call graph. Overrides cut
//! incoming demand. Iterate to a fixed point so recursion and shared callees
//! do not require unfolding a call tree or knowing any allocator identity.
use super::*;

#[derive(Default)]
pub(super) struct Plan {
    pub selected: HashSet<String>,
    pub ordinary: HashSet<String>,
    pub addresses: HashSet<String>,
    pub generators: HashSet<String>,
    pub dispatch: bool,
}

#[derive(Default)]
pub(super) struct Routes {
    pub fresh: bool,
    pub calls: Vec<(String, Option<bool>)>,
    pub error: Option<Box<dyn Error>>,
    pub selects: bool,
    pub indirect: bool,
    pub bindings: HashSet<String>,
}

pub(super) fn analyze(program: &mut modules::Resolved) -> Result<Plan> {
    let mut plan = Plan::default();
    let user = |at: &Token| {
        !at.source()
            .is_some_and(|s| program.standard_sources.contains(&s))
    };
    let mut graph = HashMap::default();
    for f in &mut program.functions {
        if user(&f.at) && !support_function(&f.name) {
            if arena_arity(&f.name).is_some()
                || ["current", "use", "system", "detached_copy"]
                    .iter()
                    .any(|name| special(&f.name, name))
            {
                return Err(f
                    .at
                    .error("name reserved by the scoped allocator experiment"));
            }
            if f.foreign.is_some() || f.export.is_some() || f.defaults.iter().any(Option::is_some) {
                return Err(f.at.error(
                    "scoped allocator experiment requires closed functions without defaults",
                ));
            }
            if f.output.name.as_deref() == Some("Generator") {
                plan.generators.insert(f.name.clone());
            }
            let mut routes = rewrite::routes(f, &mut plan.addresses);
            if let Some(error) = routes.error.take() {
                return Err(error);
            }
            graph.insert(f.name.clone(), routes);
        }
    }
    for c in &program.classes {
        if user(&c.at) && !support_class(&c.name) {
            let generated = usize::from(c.derived_encode) + usize::from(c.derived_decode.is_some());
            if c.methods.len() != generated || c.storage.is_some() || c.newtype.is_some() {
                return Err(c.at.error(
                    "scoped allocator experiment excludes custom methods, storage or destruction",
                ));
            }
        }
    }
    for e in &program.enums {
        if user(&e.at) && !e.methods.is_empty() {
            return Err(e
                .at
                .error("scoped allocator experiment excludes custom enum methods"));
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

    let mut pending = vec![("main", false)];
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
