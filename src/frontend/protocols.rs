//! Structural method requirements, checked before generic specialization.
use super::*;

#[derive(Clone)]
pub(super) struct Protocol {
    pub(super) name: String,
    pub(super) at: Token,
    pub(super) type_params: Vec<(String, Option<TypeRef>)>,
    pub(super) methods: Vec<Function>,
    pub(super) associated: Vec<AssociatedType>,
    pub(super) arguments: Vec<Ty>,
}

#[derive(Clone)]
pub(super) struct AssociatedType {
    pub(super) at: Token,
    pub(super) name: String,
    pub(super) bound: Option<TypeRef>,
}

impl Parser {
    pub(super) fn protocol_decl(&mut self) -> Result<Protocol> {
        let at = self.take();
        let name = self.name()?;
        let type_params = self.type_parameters()?;
        if type_params
            .iter()
            .any(|(_, b)| b.as_ref().is_some_and(TypeRef::value_parameter))
        {
            return Err(at.error("protocols do not accept const parameters"));
        }
        if type_params.iter().any(|(_, bound)| bound.is_some()) {
            return Err(at.error("protocol parameters do not take constraints; constrain the implementing function's parameters"));
        }
        if type_params.iter().any(|(n, _)| n == &name) {
            return Err(at.error("a protocol parameter cannot shadow its declaration name"));
        }
        self.expect(":")?;
        self.kind(Kind::Newline, "a newline after `:`")?;
        self.kind(Kind::Indent, "an indented protocol declaration")?;
        let mut methods = Vec::new();
        let mut associated = Vec::new();
        let mut seen = HashSet::default();
        while self.peek().kind != Kind::Dedent && self.peek().kind != Kind::Eof {
            self.misplaced_annotations("protocol members")?;
            if self.eat("type") {
                let at = self.peek().clone();
                let member = self.name()?;
                if builtin(&member)
                    || member == name
                    || type_params.iter().any(|(n, _)| n == &member)
                    || !seen.insert(member.clone())
                {
                    return Err(at.error("duplicate, builtin, or shadowing associated type name"));
                }
                let bound = self.eat(":").then(|| self.ty()).transpose()?;
                self.kind(Kind::Newline, "the end of the associated type declaration")?;
                associated.push(AssociatedType {
                    at,
                    name: member,
                    bound,
                });
                continue;
            }
            if !self.peek().is("def") {
                return Err(self.peek().error(
                    "protocols contain associated types and method signatures with pass bodies",
                ));
            }
            let mut f = self.function_in(Some(&name))?;
            if f.defaults.iter().any(Option::is_some) {
                return Err(f
                    .at
                    .error("protocol requirements cannot declare parameter defaults"));
            }
            // Method-local parameters, such as `def map[U: Display](...)`,
            // must be declared alike by every implementation.
            for (parameter, bound) in &f.type_params {
                if parameter == &name || type_params.iter().any(|(n, _)| n == parameter) {
                    return Err(f.at.error(
                        "a requirement parameter cannot shadow its protocol or the protocol's parameters",
                    ));
                }
                if bound.as_ref().is_some_and(|b| {
                    b.value_parameter()
                        || generics::callable_bound(b)
                        || generics::builtin_bound(b).is_some()
                }) {
                    return Err(f
                        .at
                        .error("requirement parameters take only protocol constraints"));
                }
            }
            if !seen.insert(f.name.clone()) {
                return Err(f.at.error("duplicate protocol method"));
            }
            if matches!(f.name.as_str(), "__init__" | "__del__" | "__new__") {
                return Err(f
                    .at
                    .error("lifecycle hooks cannot be protocol requirements"));
            }
            super::operators::reject_unsupported_hook(&f)?;
            if let Some(assertion) = f.asserts.first() {
                return Err(assertion
                    .at
                    .error("protocol methods cannot declare static assertions"));
            }
            if !matches!(
                f.body.as_slice(),
                [Stmt {
                    kind: Statement::Pass,
                    ..
                }]
            ) {
                return Err(f.at.error("protocol methods require a pass body; default implementations are not supported"));
            }
            let receiver = f
                .inputs
                .first()
                .filter(|(n, _)| n == "self")
                .map(|(_, t)| t);
            if !receiver.is_some_and(|t| {
                let owner = if matches!(t.name.as_deref(), Some("&" | "&mut")) {
                    &t.args[0]
                } else {
                    t
                };
                owner.name.as_deref() == Some(&name)
                    && (owner.args.is_empty()
                        || (owner.args.len() == type_params.len()
                            && owner.args.iter().zip(&type_params).all(|(t, (name, _))| {
                                t.name.as_ref() == Some(name) && t.args.is_empty()
                            })))
            }) {
                return Err(f.at.error(
                    "protocol methods require self: Protocol, self: &Protocol, or self: &mut Protocol",
                ));
            }
            classes::receiver_owner_mut(&mut f.inputs[0].1).args.clear();
            methods.push(f);
        }
        self.kind(Kind::Dedent, "the end of the protocol")?;
        if methods.is_empty() {
            return Err(at.error("a protocol requires at least one method"));
        }
        if !associated.is_empty()
            && let Some(method) = methods.iter().find(|method| !method.type_params.is_empty())
        {
            return Err(method.at.error(
                "protocols with associated types do not support generic method requirements",
            ));
        }
        Ok(Protocol {
            name,
            at,
            type_params,
            methods,
            associated,
            arguments: vec![],
        })
    }
}

pub(super) fn positional_arguments(bound: &TypeRef) -> impl Iterator<Item = &TypeRef> {
    bound
        .args
        .iter()
        .filter(|arg| arg.associated_binding().is_none())
}

pub(super) fn validate_application(protocol: &Protocol, bound: &TypeRef) -> Result<()> {
    if positional_arguments(bound).count() != protocol.type_params.len() {
        return Err(bound.at.error(format!(
            "protocol `{}` requires {} type arguments",
            protocol.name,
            protocol.type_params.len()
        )));
    }
    let mut named = HashSet::default();
    for argument in &bound.args {
        if let Some(member) = argument.associated_binding() {
            if !protocol.associated.iter().any(|m| m.name == member) {
                return Err(argument.at.error(format!(
                    "protocol `{}` has no associated type `{member}`",
                    protocol.name
                )));
            }
            if !named.insert(member) {
                return Err(argument.at.error(format!(
                    "duplicate equality constraint for `{}.{member}`",
                    protocol.name
                )));
            }
        } else if !named.is_empty() {
            return Err(argument
                .at
                .error("ordinary protocol arguments must precede associated type equalities"));
        }
    }
    Ok(())
}

/// A variable under an anonymous sum or dimension formula cannot be
/// extracted by a unique positional match. Such occurrences can still
/// participate in exact conformance after another use determines the type.
pub(super) fn nonpositional(ty: &TypeRef) -> bool {
    ty.name
        .as_deref()
        .is_some_and(|n| n == "|" || dimensions::expression(n))
}

fn determines(ty: &TypeRef, member: &str) -> bool {
    !nonpositional(ty)
        && (ty.name.as_deref() == Some(member) || ty.args.iter().any(|t| determines(t, member)))
}

pub(super) fn validate_associated(protocol: &Protocol) -> Result<()> {
    for member in &protocol.associated {
        if let Some(bound) = &member.bound
            && (!bound.args.is_empty()
                || !matches!(
                    bound.name.as_deref(),
                    Some("IntType" | "FloatType" | "CopyType" | "KeyType" | "ZeroTest")
                ))
        {
            return Err(bound.at.error(
                "an associated type bound must be IntType, FloatType, CopyType, KeyType, or ZeroTest",
            ));
        }
        if !protocol.methods.iter().any(|method| {
            method
                .inputs
                .iter()
                .any(|(_, t)| determines(t, &member.name))
                || determines(&method.output, &member.name)
        }) {
            return Err(member.at.error(format!(
                "associated type `{}.{name}` must be determined by a required method signature",
                protocol.name,
                name = member.name
            )));
        }
    }
    Ok(())
}

/// Keep projected or masked types out of ordinary argument inference.
pub(super) fn unknown_associated(at: &Token) -> TypeRef {
    let mut pattern = generics::type_ref(&Ty::Unit, at);
    pattern
        .metadata
        .get_or_insert_with(Default::default)
        .projection = true;
    pattern
}

/// The names in an operator requirement belong to the protocol declaration.
pub(super) fn operand_scope(
    protocol: &Protocol,
    actual: &Ty,
    bound: &TypeRef,
    aliases: &TypeAliases,
) -> TypeAliases {
    let mut scope = aliases.clone();
    scope.insert(protocol.name.clone(), Some(actual.clone()));
    for member in &protocol.associated {
        scope.remove(&member.name);
    }
    for ((name, _), arg) in protocol.type_params.iter().zip(positional_arguments(bound)) {
        scope.remove(name);
        if let Ok(ty) = arg.resolve(aliases) {
            scope.insert(name.clone(), Some(ty.unwrap_or(Ty::Unit)));
        }
    }
    // Bindings guide selection. Only a selected signature contributes evidence,
    // so an explicit equality cannot hide a contradictory implementation.
    for arg in &bound.args {
        if let Some(name) = arg.associated_binding()
            && let Ok(ty) = arg.resolve(aliases)
        {
            scope.insert(name.to_owned(), Some(ty.unwrap_or(Ty::Unit)));
        }
    }
    scope
}

/// Resolve each member using only visible method signatures. Ordinary
/// protocol arguments are checked separately, once their values are known.
#[allow(clippy::too_many_arguments)]
pub(super) fn project(
    protocol: &Protocol,
    actual: &Ty,
    methods: &HashMap<String, generics::Signature>,
    templates: &HashMap<String, Arc<Function>>,
    aliases: &TypeAliases,
    access: &modules::AccessMap,
    bound: &TypeRef,
    call: &Token,
) -> Result<Vec<Ty>> {
    let builtin = builtin_methods(actual);
    let owner = classes::method_owner(actual);
    if matches!(actual, Ty::BoxedProtocol(_)) || matches!(actual, Ty::Enum(sum) if sum.anonymous())
    {
        return Err(call.error(format!(
            "`{}` has associated types and requires a concrete implementation, got {actual}",
            protocol.name
        )));
    }
    if builtin.is_none() && owner.is_none() {
        return Err(call.error(format!(
            "{actual} does not satisfy {}; protocols currently require classes, enums, `bytes`, lists, dictionaries, or sets",
            protocol.name
        )));
    }
    let mut evidence = HashMap::default();
    let mut pending: Vec<_> = protocol.methods.iter().collect();
    let mut scope = operand_scope(protocol, actual, bound, aliases);
    loop {
        let count = pending.len();
        let mut deferred = Vec::new();
        for requirement in pending {
            let name = &requirement.name;
            let found: Vec<&generics::Signature> = if let Some(owner) = owner {
                let member = if overloaded(methods, owner, name) {
                    let Some(operand) = requirement
                        .inputs
                        .get(1)
                        .and_then(|(_, t)| t.resolve(&scope).ok().flatten())
                    else {
                        deferred.push(requirement);
                        continue;
                    };
                    implementation(methods, owner, name, || Some(operand), call)?
                } else {
                    name.as_str().into()
                };
                modules::check_member_at(access, owner, &member, &bound.at, call)?;
                let key = crate::record::method(owner, &member);
                if templates.contains_key(&key) {
                    return Err(call.error(format!(
                        "{actual} does not satisfy {}: method `{name}` must have a concrete signature",
                        protocol.name
                    )));
                }
                methods.get(&key).into_iter().collect()
            } else {
                builtin
                    .iter()
                    .flatten()
                    .filter(|(n, _)| n == name)
                    .map(|(_, sig)| sig)
                    .collect()
            };
            let mut found = found.into_iter();
            let Some(first) = found.next() else {
                return Err(call.error(builtin_missing(actual, &protocol.name, name)));
            };
            // An overloaded builtin (`list.pop`) determines associated types
            // through the first candidate whose shape fits the requirement.
            let mut attempt = evidence.clone();
            let mut outcome = generics::infer_associated(
                protocol,
                requirement,
                first,
                &mut attempt,
                aliases,
                call,
            );
            for other in found {
                if outcome.is_ok() {
                    break;
                }
                attempt = evidence.clone();
                outcome = generics::infer_associated(
                    protocol,
                    requirement,
                    other,
                    &mut attempt,
                    aliases,
                    call,
                );
            }
            outcome?;
            evidence = attempt;
            for (name, value) in &evidence {
                scope.insert(name.clone(), value.as_type().cloned());
            }
        }
        if deferred.is_empty() {
            break;
        }
        if deferred.len() == count {
            let name = &deferred[0].name;
            return Err(call.error(format!("ambiguous overload for `{actual}.{name}` in protocol requirement; specify the operand type")));
        }
        pending = deferred;
    }
    protocol.associated.iter().map(|member| {
        let ty = evidence.remove(&member.name).and_then(|a| a.as_type().cloned()).ok_or_else(|| {
            call.error(format!(
                "{actual} does not determine associated type `{}.{name}` from its method signatures",
                protocol.name,
                name = member.name
            ))
        })?;
        if ty.restricted_storage() {
            return Err(call.error(format!(
                "associated type `{}.{name}` cannot contain references, generators, or closures, got {ty}",
                protocol.name,
                name = member.name
            )));
        }
        if let Some(bound) = &member.bound
            && !generics::builtin_bound(bound).unwrap()(&ty, aliases)
        {
            return Err(call.error(format!(
                "associated type `{}.{name}`: {}",
                protocol.name,
                generics::unsatisfied_builtin(bound, &ty),
                name = member.name
            )));
        }
        Ok(ty)
    }).collect()
}

pub(super) fn bind_associated(protocol: &mut Protocol, evidence: &[Ty]) -> Result<()> {
    let substitutions = protocol
        .associated
        .iter()
        .zip(evidence)
        .map(|(member, ty)| (member.name.clone(), generics::type_ref(ty, &member.at)))
        .collect();
    for method in &mut protocol.methods {
        for (_, ty) in &mut method.inputs {
            generics::substitute(ty, &substitutions)?;
        }
        generics::substitute(&mut method.output, &substitutions)?;
    }
    Ok(())
}

pub(super) fn overloaded(
    methods: &HashMap<String, generics::Signature>,
    owner: &str,
    name: &str,
) -> bool {
    operators::overloadable(name)
        && methods.contains_key(&crate::record::method(owner, &format!("{name}$1")))
}

/// Protocol slots specify the operand type exactly (including borrowing).
/// Check the result and visibility of the selected implementation afterwards.
pub(super) fn implementation<'a>(
    methods: &HashMap<String, generics::Signature>,
    owner: &str,
    name: &'a str,
    operand: impl FnOnce() -> Option<Ty>,
    at: &Token,
) -> Result<std::borrow::Cow<'a, str>> {
    if overloaded(methods, owner, name) {
        let expected = operand().ok_or_else(|| at.error(format!("ambiguous overload for `{owner}.{name}` in protocol requirement; specify the operand type")))?;
        for member in operators::members(name) {
            let Some(sig) = methods.get(&crate::record::method(owner, &member)) else {
                break;
            };
            if sig.0.get(1) == Some(&expected) {
                return Ok(member.into());
            }
        }
        return Err(at.error(format!(
            "no matching overload for protocol requirement `{owner}.{name}` with operand {expected}"
        )));
    }
    Ok(name.into())
}

pub(super) fn required_member<'a>(
    methods: &HashMap<String, generics::Signature>,
    owner: &str,
    actual: &Ty,
    f: &'a Function,
    aliases: &TypeAliases,
    at: &Token,
    protocol: &Protocol,
) -> Result<std::borrow::Cow<'a, str>> {
    implementation(
        methods,
        owner,
        &f.name,
        || {
            let mut scope = aliases.clone();
            scope.insert(protocol.name.clone(), Some(actual.clone()));
            f.inputs.get(1)?.1.resolve(&scope).ok()?
        },
        at,
    )
}

pub(super) fn signature(f: &Function, aliases: &TypeAliases) -> Result<generics::Signature> {
    // Sized exactly: collecting through `Result` reserves room for at least
    // four types, and `generics::prepare` keeps every function's types until
    // they are registered.
    let mut inputs = Vec::with_capacity(f.inputs.len());
    for (_, t) in &f.inputs {
        inputs.push(t.resolve(aliases)?.unwrap_or(Ty::Unit));
    }
    Ok((inputs, f.output.resolve(aliases)?))
}

pub(super) fn instantiate(
    protocol: &Protocol,
    arguments: &[TypeRef],
    aliases: &TypeAliases,
    at: &Token,
) -> Result<Protocol> {
    if arguments.len() != protocol.type_params.len() {
        return Err(at.error(format!(
            "protocol `{}` requires {} type arguments",
            protocol.name,
            protocol.type_params.len()
        )));
    }
    let substitutions = protocol
        .type_params
        .iter()
        .map(|(n, _)| n.clone())
        .zip(
            arguments
                .iter()
                .map(|arg| {
                    let ty = arg.resolve(aliases)?.unwrap_or(Ty::Unit);
                    if ty.restricted_storage() {
                        return Err(arg.at.error(
                            "protocol arguments cannot contain references, generators, or closures",
                        ));
                    }
                    Ok(generics::type_ref(&ty, &arg.at))
                })
                .collect::<Result<Vec<_>>>()?,
        )
        .collect();
    let mut concrete = protocol.clone();
    concrete.type_params.clear();
    concrete.arguments = arguments
        .iter()
        .map(|a| Ok(a.resolve(aliases)?.unwrap_or(Ty::Unit)))
        .collect::<Result<_>>()?;
    for method in &mut concrete.methods {
        for bound in method
            .type_params
            .iter_mut()
            .filter_map(|(_, b)| b.as_mut())
        {
            generics::substitute(bound, &substitutions)?;
        }
        for (_, ty) in &mut method.inputs {
            generics::substitute(ty, &substitutions)?;
        }
        generics::substitute(&mut method.output, &substitutions)?;
    }
    Ok(concrete)
}

/// The missing-method diagnostic, naming the capability a builtin method
/// needs when the element type lacks it.
fn builtin_missing(actual: &Ty, protocol: &str, name: &str) -> String {
    let element = match actual {
        Ty::List(element) | Ty::Dict(_, element) => Some(element),
        _ => None,
    };
    match element {
        Some(element) if name == "get" && element.affine() => format!(
            "{actual} does not satisfy {protocol}: `get` copies the element, and {element} is not copyable; require `pop` or a class method instead"
        ),
        _ => format!("{actual} does not satisfy {protocol}: missing method `{name}`"),
    }
}

/// The methods a built-in type brings to protocols, as `(name, signature)`;
/// a name may repeat for overloads such as `list.pop`. Each entry is the
/// fixed signature of a direct call the checker accepts for this concrete
/// type, so methods taking callables or several argument kinds (`sort_by`,
/// set algebra over views) are left out, as is `get` when its result would
/// copy a non-copyable value. Observed arguments (`discard`, `pop(key)`,
/// `get(key)`) are offered borrowed. See the protocols reference.
fn builtin_methods(ty: &Ty) -> Option<Vec<(&'static str, generics::Signature)>> {
    let reading = Ty::Ref(Ty::arc(ty.clone()), false);
    let writing = Ty::Ref(Ty::arc(ty.clone()), true);
    let fallible = |ok: Ty| Some(crate::sum::result(ok, crate::sum::alloc_error()));
    let borrowed = |t: &crate::op::TyArc| Ty::Ref(t.clone(), false);
    let mut offered = vec![("len", (vec![reading.clone()], Some(Ty::I64)))];
    let common = |offered: &mut Vec<_>| {
        offered.extend([
            ("clear", (vec![writing.clone()], None)),
            (
                "reserve",
                (vec![writing.clone(), Ty::I64], fallible(Ty::Unit)),
            ),
        ]);
    };
    let update = (
        "update",
        (vec![writing.clone(), ty.clone()], fallible(Ty::Unit)),
    );
    match ty {
        Ty::ByteStr => {}
        Ty::List(element) => {
            let t = (**element).clone();
            common(&mut offered);
            offered.extend([
                ("capacity", (vec![reading.clone()], Some(Ty::I64))),
                (
                    "append",
                    (vec![writing.clone(), t.clone()], fallible(Ty::Unit)),
                ),
                (
                    "insert",
                    (
                        vec![writing.clone(), Ty::I64, t.clone()],
                        Some(crate::sum::list_insert_result(t.clone())),
                    ),
                ),
                (
                    "extend",
                    (vec![writing.clone(), ty.clone()], fallible(Ty::Unit)),
                ),
                (
                    "pop",
                    (vec![writing.clone()], Some(crate::sum::option(t.clone()))),
                ),
                (
                    "pop",
                    (
                        vec![writing.clone(), Ty::I64],
                        Some(crate::sum::option(t.clone())),
                    ),
                ),
                ("reverse", (vec![writing.clone()], None)),
                ("swap", (vec![writing.clone(), Ty::I64, Ty::I64], None)),
            ]);
            if !t.affine() {
                offered.push((
                    "get",
                    (vec![reading.clone(), Ty::I64], Some(crate::sum::option(t))),
                ));
            }
        }
        Ty::Set(element) => {
            let t = (**element).clone();
            common(&mut offered);
            offered.extend([
                update,
                (
                    "add",
                    (vec![writing.clone(), t.clone()], fallible(Ty::Unit)),
                ),
                (
                    "insert",
                    (vec![writing.clone(), t.clone()], fallible(Ty::Bool)),
                ),
                (
                    "discard",
                    (vec![writing.clone(), borrowed(element)], Some(Ty::Bool)),
                ),
                ("pop", (vec![writing.clone()], Some(crate::sum::option(t)))),
            ]);
        }
        Ty::Dict(key, value) => {
            let v = (**value).clone();
            common(&mut offered);
            offered.extend([
                update,
                (
                    "insert",
                    (
                        vec![writing.clone(), (**key).clone(), v.clone()],
                        fallible(Ty::Unit),
                    ),
                ),
                (
                    "pop",
                    (
                        vec![writing.clone(), borrowed(key)],
                        Some(crate::sum::option(v.clone())),
                    ),
                ),
            ]);
            if !v.affine() {
                offered.extend([
                    (
                        "get",
                        (
                            vec![reading.clone(), borrowed(key)],
                            Some(crate::sum::option(v.clone())),
                        ),
                    ),
                    (
                        "get",
                        (vec![reading.clone(), borrowed(key), v.clone()], Some(v)),
                    ),
                ]);
            }
        }
        _ => return None,
    }
    Some(offered)
}

/// A type no program can name, standing for one requirement parameter.
fn placeholder(name: &str) -> Ty {
    Ty::Class(crate::nominal::Nominal::new(crate::record::ClassType {
        name: format!("<requirement parameter {name}>"),
        fields: vec![],
        destructor: None,
        fallible_init: false,
        copy: false,
        forwards_operators: false,
        storage: false,
        redacted: false,
        no_equality: false,
        compare: None,
        quantity: None,
        bounds: None,
        bytes: std::sync::OnceLock::new(),
        managed: std::sync::OnceLock::new(),
    }))
}

fn same_shape(a: &TypeRef, b: &TypeRef) -> bool {
    a.name == b.name
        && a.concrete == b.concrete
        && a.args.len() == b.args.len()
        && a.args.iter().zip(&b.args).all(|(a, b)| same_shape(a, b))
}

/// Whether the generic `method` declares `requirement`'s parameters, with the
/// same constraints, and its signature once they are renamed. Both resolve in
/// a shape probe, so the placeholders never become program types.
fn same_generic(
    requirement: &Function,
    method: &Function,
    implementing: (&str, &Ty),
    aliases: &TypeAliases,
) -> Result<bool> {
    if requirement.type_params.len() != method.type_params.len() {
        return Ok(false);
    }
    let renamed: generics::Substitution = method
        .type_params
        .iter()
        .zip(&requirement.type_params)
        .map(|((own, _), (name, _))| {
            let reference = TypeRef {
                concrete: None,
                metadata: None,
                at: method.at.clone(),
                name: Some(name.clone()),
                args: vec![],
            };
            (own.clone(), reference)
        })
        .collect();
    for ((_, own), (_, expected)) in method.type_params.iter().zip(&requirement.type_params) {
        match (own, expected) {
            (None, None) => {}
            (Some(own), Some(expected)) => {
                let mut own = own.clone();
                generics::substitute(&mut own, &renamed)?;
                if !same_shape(&own, expected) {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    let mut own = method.clone();
    for (_, ty) in &mut own.inputs {
        generics::substitute(ty, &renamed)?;
    }
    generics::substitute(&mut own.output, &renamed)?;
    let placeholders: Vec<_> = requirement
        .type_params
        .iter()
        .map(|(name, _)| (name, placeholder(name)))
        .collect();
    let protocol = implementing.0.to_owned();
    aliases.probe_bound(
        std::iter::once((&protocol, implementing.1.clone())).chain(placeholders),
        |probe| Ok(signature(&own, probe)? == signature(requirement, probe)?),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn check(
    protocol: &Protocol,
    actual: &Ty,
    methods: &HashMap<String, generics::Signature>,
    templates: &HashMap<String, std::sync::Arc<Function>>,
    aliases: &TypeAliases,
    access: &modules::AccessMap,
    standard_sources: &HashSet<Arc<str>>,
    bound: &Token,
    call: &Token,
) -> Result<()> {
    if let Ty::BoxedProtocol(boxed) = actual {
        return if boxed.name == protocol.name && boxed.arguments == protocol.arguments {
            Ok(())
        } else {
            Err(call.error(format!(
                "{actual} does not satisfy {}: erased protocol identity differs",
                protocol.name
            )))
        };
    }
    if protocol
        .methods
        .iter()
        .any(|method| method.name == "format")
        && let Some((cause, required)) = aliases.data.report_context(actual, standard_sources)
    {
        // A matching signature alone cannot advertise Context.format for
        // an unsupported cause. This also applies to user protocols with
        // the same method, including bounds whose body never calls it.
        check(
            &required,
            &cause,
            methods,
            templates,
            aliases,
            access,
            standard_sources,
            &required.at,
            call,
        )?;
    }
    if matches!(actual, Ty::Enum(sum) if sum.anonymous()) {
        if let Some(reason) = sum_forwarding_restriction(protocol, aliases)? {
            return Err(call.error(format!(
                "{actual} does not satisfy {}: an anonymous sum cannot forward it because {reason}",
                protocol.name
            )));
        }
        // The forwarding method is synthesized at the protocol's declaration,
        // so its payload calls must be visible from there; a user protocol's
        // bound must also see them, as for any other argument.
        let reporting = reporting(protocol, standard_sources);
        for member in crate::sum::members(actual) {
            check(
                protocol,
                &member,
                methods,
                templates,
                aliases,
                access,
                standard_sources,
                &protocol.at,
                call,
            )?;
            if !reporting {
                check(
                    protocol,
                    &member,
                    methods,
                    templates,
                    aliases,
                    access,
                    standard_sources,
                    bound,
                    call,
                )?;
            }
        }
        return Ok(());
    }
    let mismatch = |name: &str| {
        call.error(format!("{actual} does not satisfy {}: signature of `{name}` does not match (including receiver borrowing, type parameters, and return type)", protocol.name))
    };
    let missing = |name: &str| {
        call.error(format!(
            "{actual} does not satisfy {}: missing method `{name}`",
            protocol.name
        ))
    };
    let mut aliases = aliases.clone();
    aliases.insert(protocol.name.clone(), Some(actual.clone()));
    if let Some(builtin) = builtin_methods(actual) {
        for requirement in &protocol.methods {
            let name = &requirement.name;
            let mut candidates = builtin.iter().filter(|(n, _)| n == name).peekable();
            if candidates.peek().is_none() {
                return Err(call.error(builtin_missing(actual, &protocol.name, name)));
            }
            let required = signature(requirement, &aliases)?;
            if !requirement.type_params.is_empty()
                || !candidates.any(|(_, method)| *method == required)
            {
                // Set and dictionary lookups observe their argument, so a
                // requirement taking it by value is the likely mistake.
                if matches!(name.as_str(), "discard" | "pop" | "get")
                    && matches!(actual, Ty::Dict(..) | Ty::Set(_))
                {
                    return Err(call.error(format!(
                        "{actual} does not satisfy {}: signature of `{name}` does not match; `{name}` observes its key or element, so the requirement must take it borrowed (`&K` or `&T`)",
                        protocol.name
                    )));
                }
                return Err(mismatch(name));
            }
        }
        return Ok(());
    }
    let Some(owner) = classes::method_owner(actual) else {
        return Err(call.error(format!(
            "{actual} does not satisfy {}; protocols currently require classes, enums, `bytes`, lists, dictionaries, or sets",
            protocol.name
        )));
    };
    for requirement in &protocol.methods {
        let name = &requirement.name;
        let member = required_member(
            methods,
            owner,
            actual,
            requirement,
            &aliases,
            call,
            protocol,
        )?;
        let key = crate::record::method(owner, &member);
        if access.arithmetic_methods.contains(&key) {
            return Err(call.error(format!(
                "`@arithmetic` method `{name}` cannot implement a protocol requirement"
            )));
        }
        if requirement.type_params.is_empty() {
            let method = methods.get(&key).ok_or_else(|| {
                if templates.contains_key(&key) {
                    mismatch(name)
                } else {
                    missing(name)
                }
            })?;
            modules::check_member_at(access, owner, &member, bound, call)?;
            if *method != signature(requirement, &aliases)? {
                return Err(mismatch(name));
            }
        } else {
            let method = templates.get(&key).ok_or_else(|| {
                if methods.contains_key(&key) {
                    mismatch(name)
                } else {
                    missing(name)
                }
            })?;
            modules::check_member_at(access, owner, &member, bound, call)?;
            if !same_generic(requirement, method, (&protocol.name, actual), &aliases)? {
                return Err(mismatch(name));
            }
        }
    }
    Ok(())
}

/// Why an anonymous sum cannot satisfy `protocol` by dispatching each
/// requirement to its active member, or `None` when it can (issue #875).
/// The dispatcher matches on a shared borrow of the sum and forwards the
/// other arguments, so each requirement takes `self` by shared reference,
/// names the implementing type only as its receiver, returns no reference
/// into the payload, and has method type parameters the forwarded arguments
/// determine. A protocol with type parameters has no single instance for a
/// direct call to select, so it does not forward either.
pub(super) fn sum_forwarding_restriction(
    protocol: &Protocol,
    aliases: &TypeAliases,
) -> Result<Option<String>> {
    if !protocol.type_params.is_empty() || !protocol.arguments.is_empty() {
        return Ok(Some("it has type parameters".into()));
    }
    fn mentions(ty: &TypeRef, name: &str) -> bool {
        ty.name.as_deref() == Some(name) || ty.args.iter().any(|arg| mentions(arg, name))
    }
    let marker = placeholder(&protocol.name);
    let mut scope = aliases.clone();
    scope.insert(protocol.name.clone(), Some(marker.clone()));
    for method in &protocol.methods {
        let reason = |text: &str| Ok(Some(format!("`{}` {text}", method.name)));
        let mut scope = scope.clone();
        for (parameter, _) in &method.type_params {
            if !method.inputs[1..]
                .iter()
                .any(|(_, ty)| mentions(ty, parameter))
            {
                return reason(&format!(
                    "has a type parameter `{parameter}` that no argument determines"
                ));
            }
            scope.insert(parameter.clone(), Some(placeholder(parameter)));
        }
        let (inputs, output) = signature(method, &scope)?;
        match inputs.first() {
            Some(Ty::Ref(_, false)) => {}
            Some(Ty::Ref(_, true)) => return reason("has a mutable receiver"),
            _ => return reason("has a consuming receiver"),
        }
        if inputs[1..]
            .iter()
            .chain(output.iter())
            .any(|ty| contains_implementing_type(ty, &marker, &scope))
        {
            return reason("uses the implementing type outside its receiver");
        }
        if output.as_ref().is_some_and(Ty::contains_reference) {
            return reason("returns a reference or view");
        }
    }
    Ok(None)
}

pub(super) fn reporting(protocol: &Protocol, standard_sources: &HashSet<Arc<str>>) -> bool {
    protocol.name == "std.fmt.Formattable"
        && protocol
            .at
            .source()
            .as_ref()
            .is_some_and(|source| standard_sources.contains(source))
}

/// Resolve only the explicit erasure boundary; protocols remain non-value types.
pub(super) fn boxed_type(
    reference: &TypeRef,
    aliases: &TypeAliases,
) -> Result<Option<Arc<crate::boxed::ProtocolType>>> {
    // Generic and implementing-type substitutions shadow declarations during
    // static signature checks. Box[P] there is an ordinary concrete box.
    if reference
        .name
        .as_ref()
        .is_some_and(|name| aliases.contains_key(name))
    {
        return Ok(None);
    }
    let Some(declaration) = reference
        .name
        .as_ref()
        .and_then(|name| aliases.protocols.get(name))
    else {
        return Ok(None);
    };
    let key = reference.spelling();
    {
        let mut resolving = aliases.resolving_protocols.borrow_mut();
        if resolving.contains(&key) || resolving.len() >= 64 {
            return Err(reference
                .at
                .error("recursive boxed protocol signatures are not supported"));
        }
        resolving.push(key);
    }
    let result = resolve_boxed_type(reference, aliases, declaration);
    aliases.resolving_protocols.borrow_mut().pop();
    result
}

fn contains_implementing_type(ty: &Ty, marker: &Ty, aliases: &TypeAliases) -> bool {
    let mut pending = vec![ty.clone()];
    let mut seen = Vec::new();
    while let Some(ty) = pending.pop() {
        if &ty == marker {
            return true;
        }
        if seen.contains(&ty) {
            continue;
        }
        if let Some((_, arguments)) = aliases.data.arguments(&ty) {
            pending.extend(arguments.iter().filter_map(Argument::as_type).cloned());
        }
        match &ty {
            Ty::Callable(sig) | Ty::BoxedCallable(sig, _) => {
                pending.extend(sig.inputs.iter().chain(sig.output.iter()).cloned())
            }
            Ty::BoxedProtocol(p) => pending.extend(p.types().cloned()),
            // Nominal arguments above preserve even phantom occurrences; do
            // not inspect a declaration whose layout may still be deferred.
            Ty::Class(_) => {}
            Ty::Enum(t) if t.try_get().is_none() => {}
            _ => crate::threading::contained(&ty, &mut pending),
        }
        seen.push(ty);
    }
    false
}

fn resolve_boxed_type(
    reference: &TypeRef,
    aliases: &TypeAliases,
    declaration: &Protocol,
) -> Result<Option<Arc<crate::boxed::ProtocolType>>> {
    if !declaration.associated.is_empty() {
        return Err(reference.at.error(format!(
            "cannot box protocol `{}` with associated types",
            declaration.name
        )));
    }
    let protocol = instantiate(declaration, &reference.args, aliases, &reference.at)?;
    let marker = placeholder(&protocol.name);
    let mut scope = aliases.clone();
    scope.insert(protocol.name.clone(), Some(marker.clone()));
    let mut methods = Vec::new();
    for method in &protocol.methods {
        let invalid = |reason: &str| {
            reference.at.error(format!(
                "cannot box protocol `{}`: method `{}` {reason}",
                protocol.name, method.name
            ))
        };
        if !method.type_params.is_empty() {
            return Err(invalid("has method-local type parameters"));
        }
        fn mentions(ty: &TypeRef, name: &str) -> bool {
            ty.name.as_deref() == Some(name) || ty.args.iter().any(|arg| mentions(arg, name))
        }
        if method.inputs[1..]
            .iter()
            .map(|(_, ty)| ty)
            .chain(std::iter::once(&method.output))
            .any(|ty| mentions(ty, &protocol.name))
        {
            return Err(invalid("uses the implementing type outside its receiver"));
        }
        let (inputs, output) = signature(method, &scope)?;
        let Some(Ty::Ref(receiver, mutable)) = inputs.first() else {
            return Err(invalid("has a consuming receiver"));
        };
        if receiver.as_ref() != &marker {
            return Err(invalid("has an invalid receiver"));
        }
        // Resolve aliases before searching, so nested implementing-type uses
        // cannot be mistaken for an ordinary fixed method argument.
        if inputs[1..]
            .iter()
            .chain(output.iter())
            .any(|ty| contains_implementing_type(ty, &marker, aliases))
        {
            return Err(invalid("uses the implementing type outside its receiver"));
        }
        if inputs.len() > 256 {
            return Err(invalid("exceeds the 255 argument limit"));
        }
        let signature = crate::op::CallableSig::new(inputs[1..].to_vec(), output);
        let owner = callables::Owner::Protocol {
            protocol: protocol.name.clone(),
            method: method.name.clone(),
        };
        aliases.check_signature(&signature, owner, &reference.at)?;
        methods.push(crate::boxed::ProtocolMethod {
            name: method.name.clone(),
            mutable: *mutable,
            signature,
        });
    }
    Ok(Some(Arc::new(crate::boxed::ProtocolType::new(
        protocol.name,
        reference
            .args
            .iter()
            .map(|arg| arg.resolve(aliases).map(Option::unwrap))
            .collect::<Result<_>>()?,
        methods,
    ))))
}

impl Lower<'_> {
    pub(super) fn protocol_box(
        &mut self,
        types: &[TypeRef],
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let [reference] = types else {
            return Err(at.error("Box requires one protocol type argument"));
        };
        let protocol = boxed_type(reference, self.aliases)?.ok_or_else(|| {
            at.error(
                "explicit Box[P](value) requires a protocol; use Box(value) for a concrete value",
            )
        })?;
        let [value] = args else {
            return Err(at.error("Box[P] takes one owned concrete value"));
        };
        let source = self.value(value, ops)?;
        if !matches!(&source, Ty::Class(_) | Ty::ByteStr)
            && !matches!(&source, Ty::Enum(t) if !t.anonymous())
        {
            // Builtin collection methods are compiled inline per element type,
            // so there is no method body for a box's dispatch table to call.
            let reason = if matches!(&source, Ty::List(_) | Ty::Dict(..) | Ty::Set(_)) {
                "; list, dictionary, and set methods have no boxed form, so wrap the collection in a class"
            } else {
                "; box the concrete owner directly"
            };
            return Err(at.error(format!(
                "Box[P] requires a concrete class, enum, or bytes value{reason}"
            )));
        }
        if let Some(barrier) = source.storage_barrier() {
            return Err(at.error(barrier.message("a protocol box")));
        }
        if crate::boxed::erasure_barrier(&source) {
            return Err(at.error(
                "protocol boxes cannot conceal executors, futures, channel endpoints, or erased callback captures",
            ));
        }
        self.sync_data()?;
        let declaration = &self.aliases.protocols[&protocol.name];
        let required = instantiate(declaration, &reference.args, self.aliases, at)?;
        check(
            &required,
            &source,
            &self.generics.methods,
            &self.generics.templates,
            self.aliases,
            self.access,
            &self.generics.standard_sources,
            &declaration.at,
            at,
        )?;
        let mut adapters = Vec::new();
        for (index, method) in protocol.methods.iter().enumerate() {
            let adapter = format!(
                "__plenty_protocol_{}_{}_{}",
                source.identity_name(),
                Ty::BoxedProtocol(protocol.clone()).identity_name(),
                index
            );
            if !self.sigs.contains_key(&adapter) {
                let mut sig = method.signature.function();
                sig.inputs.insert(
                    0,
                    (
                        "self".into(),
                        Ty::Ref(Ty::arc(source.clone()), method.mutable),
                    ),
                );
                let mut body = vec![Op::LoadLocal(0)];
                body.extend(method.signature.inputs.iter().enumerate().map(|(i, ty)| {
                    if ty.affine() {
                        Op::MoveLocal((i + 1) as u8)
                    } else {
                        Op::LoadLocal((i + 1) as u8)
                    }
                }));
                if source == Ty::ByteStr {
                    body.push(Op::ReadRef(Ty::ByteStr));
                    body.push(Op::Collection(CollectionOp::Len(Ty::ByteStr)));
                } else {
                    let owner = classes::method_owner(&source).unwrap();
                    let selected = implementation(
                        &self.generics.methods,
                        owner,
                        &method.name,
                        || method.signature.inputs.first().cloned(),
                        at,
                    )?;
                    let callee = crate::record::method(owner, &selected);
                    self.ensure_concrete_output(&callee, at)?;
                    if !self.extra_return_origins(&callee, at)?.is_empty() {
                        return Err(at.error("a boxed protocol method cannot return a borrow from more than one parameter; call the concrete method directly"));
                    }
                    self.generics
                        .demand_method(&callee, || Some(at.position()), None);
                    body.push(Op::Call(callee));
                }
                body.push(Op::Return);
                let sig = Arc::new(sig);
                self.sigs.insert(adapter.clone(), sig.clone());
                self.generics.compiled.push(Op::DefineFn(
                    adapter.clone(),
                    Box::new(CompiledFn {
                        location: Some(at.position()),
                        origins: Arc::default(),
                        generator: None,
                        sig,
                        doc: "".into(),
                        body: body.into(),
                        locals: Arc::default(),
                    }),
                ));
            }
            adapters.push(adapter);
        }
        let output = crate::sum::result(
            Ty::BoxedProtocol(protocol.clone()),
            crate::sum::alloc_error(),
        );
        ops.push(Op::ProtocolBoxNew(Box::new(source), adapters, protocol));
        Ok(output)
    }

    pub(super) fn protocol_method(
        &mut self,
        base: &Expr,
        protocol: Arc<crate::boxed::ProtocolType>,
        name: &str,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        super::ide::method_call(&base.at, name, &format!("{}.{name}", protocol.name));
        let (index, method) = protocol
            .methods
            .iter()
            .enumerate()
            .find(|(_, m)| m.name == name)
            .ok_or_else(|| base.at.error(format!("{protocol} has no method `{name}`")))?;
        if args.len() != method.signature.inputs.len() {
            return Err(base.at.error(format!(
                "method `{name}` expects {} arguments",
                method.signature.inputs.len()
            )));
        }
        let mut sig = method.signature.function();
        sig.inputs.insert(
            0,
            (
                "self".into(),
                Ty::Ref(Ty::arc(Ty::BoxedProtocol(protocol.clone())), method.mutable),
            ),
        );
        let start = ops.len();
        let (_, loan) = self.borrow(base, method.mutable, ops)?;
        if method.mutable {
            self.reserve_receiver(loan, ops);
        }
        let mut loans = vec![loan];
        loans.extend(self.lower_call_arguments(
            args,
            &sig.inputs[1..],
            self.aliases.data.has_coercions && !operators::overloadable(name),
            ops,
        )?);
        if method.mutable {
            self.mark(&base.at, ops);
            loans[0] = self.activate_receiver(loan, ops);
        }
        self.mark_call(&base.at, ops);
        self.passes(start, &sig.inputs, sig.outputs.first(), ops);
        ops.push(Op::ProtocolBoxCall(protocol.clone(), index));
        Self::end_reads(loans, ops);
        Ok(method.signature.output.clone())
    }
}

impl Lower<'_> {
    pub(super) fn temporary_protocol_method(
        &mut self,
        base: &Expr,
        protocol: Arc<crate::boxed::ProtocolType>,
        name: &str,
        args: &[Expr],
        loans: Vec<usize>,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if protocol
            .methods
            .iter()
            .any(|method| method.name == name && method.mutable)
        {
            return Err(base
                .at
                .error("mutable protocol methods require a named binding or mutable place"));
        }
        let held = match ops.as_slice() {
            [.., Op::StoreLocal(a), Op::LoadLocal(b)]
                if a == b && self.expression_temps.last() == Some(a) =>
            {
                Some(*a)
            }
            _ => None,
        };
        let ty = Ty::BoxedProtocol(protocol.clone());
        let slot = if let Some(slot) = held {
            ops.pop();
            self.expression_temps.pop();
            slot
        } else {
            let slot = self.slot(ty.clone(), &base.at)?;
            ops.push(Op::StoreLocal(slot));
            slot
        };
        let name_local = format!("__plenty_protocol_receiver_{slot}");
        self.bind(
            name_local.clone(),
            Local {
                slot,
                ty,
                mutable: false,
            },
        );
        let expr = Expr {
            at: base.at.clone(),
            kind: Expression::Name(name_local.clone()),
        };
        let result = self.protocol_method(&expr, protocol, name, args, ops)?;
        self.names.remove(&name_local);
        self.expression_temps.push(slot);
        Self::end_reads(loans, ops);
        Ok(result)
    }
}
