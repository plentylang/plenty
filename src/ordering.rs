//! User-defined ordering: the `__cmp__` hook and the rule that its body only
//! computes. See book/src/design/language/04-expressions/operators.md.
use crate::effects::Effect;
use crate::hash::{HashMap, HashSet};
use crate::op::{CompiledFn, Op, Ty};
use std::error::Error;

pub(crate) const HOOK: &str = "__cmp__";
/// The enum a comparison returns, declared in `stdlib/std/order.plenty`.
/// Its tags are `Less`, `Equal` and `Greater`: one more than the sign that
/// native ordering code uses.
pub(crate) const ORDER: &str = "std.order.Order";

/// The `__cmp__` symbol of a declaration with these methods, or why the
/// declaration cannot have one.
pub(crate) fn hook<'a>(
    owner: &str,
    methods: impl Iterator<Item = &'a str>,
    no_equality: bool,
) -> Result<Option<String>, String> {
    let (mut declared, mut compare) = (false, false);
    for name in methods {
        declared |= name == HOOK;
        compare |= name == "compare";
    }
    if declared && no_equality {
        return Err("`__cmp__` defines `==`, so a type with it cannot be `@no_equality`".into());
    }
    if declared && compare {
        return Err(
            "`__cmp__` already provides `compare`; rename or remove the `compare` method".into(),
        );
    }
    Ok(declared.then(|| crate::record::method(owner, HOOK)))
}

/// The `__cmp__` symbols that comparing two values of `ty` can call.
#[expect(
    clippy::mutable_key_type,
    reason = "nominal identities exclude definition cells"
)]
pub(crate) fn hooks(ty: &Ty, require: &mut impl FnMut(&str)) {
    let mut pending = vec![ty.clone()];
    let mut seen = HashSet::default();
    while let Some(ty) = pending.pop() {
        // A comparison through references names `&T`.
        let ty = match ty {
            Ty::Ref(t, _) if t.compare_hook().is_some() => (*t).clone(),
            ty => ty,
        };
        let reached = match &ty {
            Ty::Ref(t, _) | Ty::View(t, _) => t.facts().user_order,
            _ => ty.facts().user_order,
        };
        if !reached || !seen.insert(ty.clone()) {
            continue;
        }
        match ty.compare_hook() {
            Some(hook) => require(&hook),
            None => crate::threading::contained(&ty, &mut pending),
        }
    }
}

/// Comparisons run inside sorts, tuple operators and nested equality, any
/// number of times and in any sequence, so a hook must only compute. Every
/// function a hook can reach is checked.
pub(crate) fn check(ops: &[Op]) -> Result<(), Box<dyn Error>> {
    let hooks: Vec<&str> = ops
        .iter()
        .filter_map(|op| match op {
            Op::DefineFn(name, _) if is_hook(name) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    if hooks.is_empty() {
        return Ok(());
    }
    let functions: HashMap<&str, &CompiledFn> = ops
        .iter()
        .filter_map(|op| match op {
            Op::DefineFn(name, function) => Some((name.as_str(), &**function)),
            _ => None,
        })
        .collect();
    // A function shared by several hooks is reported for the first of them.
    let mut seen = HashSet::default();
    for hook in hooks {
        // Any function value a hook makes names its function in a body checked
        // here. Only one stored in the compared values can be unknown.
        let stored = functions[hook]
            .sig
            .inputs
            .iter()
            .any(|(_, ty)| stores_function(ty));
        let mut pending = vec![hook.to_owned()];
        while let Some(name) = pending.pop() {
            if !seen.insert((name.clone(), stored)) {
                continue;
            }
            let Some(function) = functions.get(name.as_str()) else {
                continue;
            };
            let mut denied = None;
            crate::threading::walk(&function.body, &mut |op| {
                denied = denied.take().or_else(|| denial(op, stored));
                crate::threading::function_references(op, &mut |callee| {
                    pending.push(callee.to_owned());
                });
            });
            if let Some(why) = denied {
                let through = if name == hook {
                    String::new()
                } else {
                    format!(" through {}", crate::threading::describe(&name, &functions))
                };
                return Err(format!(
                    "`{}` must only compute, because sorting and comparison call it any number of times: it {why}{through}",
                    crate::record::method_display(hook)
                )
                .into());
            }
        }
    }
    Ok(())
}

pub(crate) fn is_hook(name: &str) -> bool {
    crate::record::is_method(name) && name.ends_with(".__cmp__")
}

/// The multiplication kernels of `std.bigint`, which only compute.
const PURE_FOREIGN: [&str; 4] = [
    "plbi_vector_product",
    "plbi_vector_prepared_rows",
    "plbi_vector_prepare",
    "plbi_vector_prepared_product",
];

/// Whether a value of `ty` can hold a function value or an erased protocol
/// owner, whose code its type does not name.
#[expect(
    clippy::mutable_key_type,
    reason = "nominal identities exclude definition cells"
)]
fn stores_function(ty: &Ty) -> bool {
    let mut pending = vec![ty.clone()];
    let mut seen = HashSet::default();
    while let Some(ty) = pending.pop() {
        if matches!(
            ty,
            Ty::Callable(_) | Ty::BoxedCallable(..) | Ty::BoxedProtocol(_)
        ) {
            return true;
        }
        if seen.insert(ty.clone()) {
            crate::threading::contained(&ty, &mut pending);
        }
    }
    false
}

fn denial(op: &Op, stored: bool) -> Option<String> {
    let why = match op {
        Op::Collection(operation) => match operation.effect() {
            Effect::Compute => return None,
            Effect::Clock => "reads a clock or sleeps",
            Effect::Entropy => "reads system entropy",
            Effect::ProcessStream => "uses a standard stream or the program's arguments",
            Effect::Path | Effect::Handle => "uses the filesystem or an open handle",
            Effect::Environment => "reads the process environment",
            Effect::Child => "uses a child process",
            Effect::Network => "uses the network",
            Effect::ProcessGlobal | Effect::SignalDisposition => "changes process-wide state",
        },
        Op::ForeignCall { declaration, .. }
            if declaration
                .symbol()
                .is_some_and(|symbol| PURE_FOREIGN.contains(&symbol)) =>
        {
            return None;
        }
        Op::ForeignCall { .. } => "calls foreign code",
        Op::Thread(_) | Op::Executor(_) => "uses threads",
        Op::Channel(_) => "uses a channel",
        Op::Control(_) => "uses a cancellation token",
        Op::Atomic(_) => "uses an atomic",
        Op::Mutex(_) => "uses a mutex",
        Op::CallIndirect(_)
        | Op::TailCallIndirect(_)
        | Op::BoxedCallableCall(..)
        | Op::BoxedCallableTake(..)
        | Op::ProtocolBoxCall(..)
            if stored =>
        {
            "calls a function value, which may be one the compared values store"
        }
        _ => return None,
    };
    Some(why.to_owned())
}
