//! Fixed-layout records, method expansion, and constructor initialization checks.
use super::*;
use crate::record::{ClassOp, ClassType, method};

#[derive(Clone)]
pub(super) struct ClassDecl {
    pub(super) at: Token,
    pub(super) name: String,
    pub(super) type_params: Vec<(String, Option<TypeRef>)>,
    pub(super) asserts: Vec<StaticAssert>,
    pub(super) fields: Vec<(String, TypeRef)>,
    /// `@serial.name` wire names, by index into `fields`.
    pub(super) wire_names: Vec<(usize, annotations::WireName)>,
    pub(super) methods: Vec<Function>,
    pub(super) public_members: HashSet<String>,
    /// The `@copy` annotation, if the declaration has one.
    pub(super) copy: Option<Token>,
    /// Standard-library opt-in to zero testing and nonzero-preserving arithmetic.
    pub(super) zero_test: Option<Token>,
    /// Standard-library `@storage`: field 0 holds the elements, and indexing,
    /// iteration, views and printing reach them directly. See `storage.rs`.
    pub(super) storage: Option<Token>,
    /// The `@newtype` annotation, if the declaration has one. Forwarded
    /// operators are lowered as if written at this token, in the class's
    /// own module; see `operators::Lower::forward_binary`.
    pub(super) newtype: Option<Token>,
    pub(super) coerce: bool,
    /// Declared `@redacted`: automatic formatting writes `Name(@redacted)`.
    pub(super) redacted: bool,
    pub(super) no_equality: bool,
    /// A generated decode hook must satisfy exact constructor types, and the
    /// error domain it was generated for, at specialization.
    pub(super) derived_decode: Option<super::serial_derive::Domain>,
    pub(super) derived_encode: bool,
}

impl ClassDecl {
    /// The copy kept in the type tables. Only a generic class is instantiated
    /// from it. A concrete class is resolved from its method headers, and its
    /// methods are lowered from the declaration itself, so keeping the bodies
    /// would hold a second copy of them for the whole compilation (issue #54).
    pub(super) fn template(&self) -> Self {
        if !self.type_params.is_empty() {
            return self.clone();
        }
        Self {
            at: self.at.clone(),
            name: self.name.clone(),
            type_params: Vec::new(),
            asserts: self.asserts.clone(),
            fields: self.fields.clone(),
            wire_names: self.wire_names.clone(),
            methods: self.methods.iter().map(header).collect(),
            public_members: self.public_members.clone(),
            copy: self.copy.clone(),
            zero_test: self.zero_test.clone(),
            storage: self.storage.clone(),
            newtype: self.newtype.clone(),
            coerce: self.coerce,
            redacted: self.redacted,
            no_equality: self.no_equality,
            derived_decode: self.derived_decode,
            derived_encode: self.derived_encode,
        }
    }
}

/// A standard-library class method without a `self` receiver, called on the
/// class as `FixedList[T].with_capacity(n)`. User classes have no static
/// methods; the parser rejects this form outside std. Serialization's
/// `__decode__` hook is receiver-less too but keeps its own rules.
pub(super) fn type_function(f: &Function) -> bool {
    !serial::decode_hook(f)
        && !matches!(f.name.as_str(), "__init__" | "__del__")
        && f.inputs.first().is_none_or(|(name, _)| name != "self")
}

/// A copy of `method` without its body. Written out field by field because
/// `Function { body: Vec::new(), ..method.clone() }` copies the body only to
/// drop it.
pub(super) fn header(method: &Function) -> Function {
    Function {
        once: method.once,
        captures: method.captures.clone(),
        foreign: method.foreign.clone(),
        export: method.export.clone(),
        export_thread_safe: method.export_thread_safe,
        export_exact: method.export_exact,
        name: method.name.clone(),
        type_params: method.type_params.clone(),
        at: method.at.clone(),
        inputs: method.inputs.clone(),
        defaults: method.defaults.clone(),
        input_at: method.input_at.clone(),
        output: method.output.clone(),
        doc: method.doc.clone(),
        doc_at: method.doc_at.clone(),
        asserts: Vec::new(),
        body: Vec::new(),
    }
}

impl Parser {
    pub(super) fn class_decl(&mut self) -> Result<ClassDecl> {
        let at = self.take();
        let name = self.name()?;
        let type_params = self.type_parameters()?;
        self.expect(":")?;
        self.kind(Kind::Newline, "a newline after `:`")?;
        self.kind(Kind::Indent, "an indented class declaration")?;
        let mut asserts = Vec::new();
        let mut fields = Vec::new();
        let mut wire_names = Vec::new();
        let mut methods = Vec::new();
        let mut names = HashSet::default();
        let mut public_members = HashSet::default();
        let mut saw_member = false;
        while !matches!(self.peek().kind, Kind::Dedent | Kind::Eof) {
            if self.peek().is("assert") && !self.token(self.pos + 1).is_some_and(|t| t.is(":")) {
                if saw_member {
                    return Err(self.peek().error(
                        "static assertions must appear at the start of a class body, before fields and methods",
                    ));
                }
                asserts.push(self.static_assert_clause()?);
                continue;
            }
            let wire = self.wire_name()?;
            let arithmetic = if self.peek().is("@")
                && self.token(self.pos + 1).is_some_and(|t| t.is("arithmetic"))
            {
                let annotations = self.annotations()?;
                let (at, _) = &annotations[0];
                if !self.standard {
                    return Err(at.error("`@arithmetic` is reserved for the standard library"));
                }
                if let Some((at, annotation)) = annotations.get(1) {
                    return Err(at.error(format!(
                        "`@{}` does not apply to class methods",
                        annotation.name()
                    )));
                }
                true
            } else {
                self.misplaced_annotations("class members")?;
                false
            };
            let public = self.eat("pub");
            if public
                && self.peek().is("assert")
                && !self.token(self.pos + 1).is_some_and(|t| t.is(":"))
            {
                return Err(self.peek().error("static assertions cannot be pub"));
            }
            if arithmetic && (wire.is_some() || !self.peek().is("def")) {
                return Err(at.error("`@arithmetic` applies only to class methods"));
            }
            if let Some(wire) = wire {
                wire_names.push((fields.len(), wire));
            }
            let member = if self.peek().is("def") {
                let mut f = self.function_in(Some(&name))?;
                if arithmetic {
                    if !type_params.is_empty() || !f.type_params.is_empty() {
                        return Err(f.at.error(
                            "`@arithmetic` requires a non-generic method on a non-generic class",
                        ));
                    }
                    f.output
                        .metadata
                        .get_or_insert_with(Default::default)
                        .arithmetic = true;
                }
                if type_function(&f) && !self.standard {
                    return Err(f.at.error(if f.inputs.is_empty() {
                        "methods require a self receiver"
                    } else {
                        "method receiver must be self: Class, self: &Class, or self: &mut Class; lifecycle methods require &mut"
                    }));
                }
                if f.type_params
                    .iter()
                    .any(|(n, _)| type_params.iter().any(|(owner, _)| owner == n))
                {
                    return Err(f
                        .at
                        .error("method type parameters cannot shadow class type parameters"));
                }
                if let Some((_, receiver)) = f.inputs.first_mut() {
                    let owner = receiver_owner_mut(receiver);
                    if owner.name.as_ref() == Some(&name) && owner.args.is_empty() {
                        owner.args = type_params.iter().map(|(n, _)| type_ref(&at, n)).collect();
                    }
                }
                operators::name_overload(&mut f, &methods);
                let member = f.name.clone();
                methods.push(f);
                member
            } else if self.eat("pass") {
                if public {
                    return Err(at.error("pub requires a field or method declaration"));
                }
                self.kind(Kind::Newline, "the end of pass")?;
                saw_member = true;
                continue;
            } else {
                let field = self.name()?;
                if matches!(field.as_str(), "__init__" | "__del__") {
                    return Err(at.error("lifecycle names must declare methods"));
                }
                self.expect(":")?;
                let ty = self.limited_type()?;
                self.kind(Kind::Newline, "the end of the field declaration")?;
                fields.push((field.clone(), ty));
                field
            };
            saw_member = true;
            if !names.insert(member.clone()) {
                return Err(at.error(format!("duplicate class member `{member}`")));
            }
            if public {
                public_members.insert(member.clone());
            }
            if matches!(member.as_str(), "__new__" | "new" | "self") {
                return Err(at.error(format!("reserved class member `{member}`")));
            }
        }
        self.kind(Kind::Dedent, "the end of the class declaration")?;
        Ok(ClassDecl {
            at,
            name,
            type_params,
            asserts,
            fields,
            wire_names,
            methods,
            public_members,
            copy: None,
            zero_test: None,
            storage: None,
            newtype: None,
            coerce: false,
            redacted: false,
            no_equality: false,
            derived_decode: None,
            derived_encode: false,
        })
    }
}

impl ClassDecl {
    pub(super) fn resolve(&self, aliases: &TypeAliases) -> Result<Ty> {
        let fields = self
            .fields
            .iter()
            .map(|(n, t)| {
                let ty = t.resolve(aliases)?.unwrap_or(Ty::Unit);
                if !matches!(ty, Ty::Ref(..) | Ty::View(..))
                    && let Some(barrier) = ty.storage_barrier()
                    // `check_copy_class` reports these after the aliases,
                    // so a field of an invalid alias blames the alias.
                    && !barrier.needs_definitions()
                {
                    return Err(t.at.error(barrier.message("class fields")));
                }
                Ok((n.clone(), ty))
            })
            .collect::<Result<Vec<_>>>()?;
        let borrowed: Vec<_> = fields
            .iter()
            .filter(|(_, ty)| matches!(ty, Ty::Ref(..) | Ty::View(..)))
            .collect();
        if borrowed.iter().any(|(_, ty)| ty.carries_mutable_loan()) && borrowed.len() != 1 {
            return Err(self.at.error("a view class may have shared borrowed fields or exactly one exclusive borrowed field"));
        }
        if borrowed.len() > 1 && !self.methods.iter().any(|method| method.name == "__init__") {
            return Err(self.at.error("multiple shared borrowed fields require an explicit initializer taking one borrowed origin; separate fieldwise inputs have independent origins"));
        }
        if borrowed.iter().any(|(_, ty)| ty.carries_mutable_loan()) && self.copy.is_some() {
            return Err(self.at.error("an exclusive view class cannot be @copy"));
        }
        if !borrowed.is_empty()
            && self
                .methods
                .iter()
                .any(|m| matches!(m.name.as_str(), "__del__" | "__enter__" | "__exit__"))
        {
            return Err(self
                .at
                .error("view classes cannot declare cleanup or context lifecycle hooks"));
        }
        let destructor = self
            .methods
            .iter()
            .any(|f| f.name == "__del__")
            .then(|| method(&self.name, "__del__"));
        Ok(Ty::Class(crate::nominal::Nominal::new(ClassType {
            name: self.name.clone(),
            fallible_init: match self.methods.iter().find(|f| f.name == "__init__") {
                Some(f) => f.output.resolve(aliases)?.is_some(),
                None => false,
            },
            fields,
            destructor,
            copy: self.copy.is_some(),
            forwards_operators: self.newtype.is_some(),
            storage: self.storage.is_some(),
            redacted: self.redacted,
            no_equality: self.no_equality,
            compare: crate::ordering::hook(
                &self.name,
                self.methods.iter().map(|f| &*f.name),
                self.no_equality,
            )
            .map_err(|message| self.at.error(message))?,
            quantity: None,
            bounds: None,
            bytes: std::sync::OnceLock::new(),
            managed: std::sync::OnceLock::new(),
        })))
    }
}

impl TypeAliases {
    /// Every field of a `@copy` class must itself copy on ordinary use, so
    /// copying the instance copies its inline fields and retains shared
    /// strings, and never allocates or runs a destructor. Generic classes are
    /// checked once at their definition by `check_copy_template`.
    pub(super) fn check_copy_class(
        &self,
        class: &crate::nominal::Nominal<ClassType>,
        declaration: &ClassDecl,
        actual: &[Argument],
    ) -> Result<()> {
        let definition = class.get();
        // All nominal fields are now finalized, including forward declarations
        // and generic instances; validate storage again at this boundary.
        for ((_, ty), (_, written)) in definition.fields.iter().zip(&declaration.fields) {
            match ty {
                Ty::Ref(inner, _) | Ty::View(inner, _) => {
                    if inner.contains_reference() || inner.storage_barrier().is_some() {
                        return Err(written.at.error(
                            "a borrowed field must refer to an ordinary non-borrowing type",
                        ));
                    }
                }
                ty => {
                    if let Some(barrier) = ty.storage_barrier() {
                        return Err(written.at.error(barrier.message("class fields")));
                    }
                }
            }
        }
        if definition.borrows()
            && (declaration.derived_decode.is_some()
                || declaration.derived_encode
                || declaration.newtype.is_some())
        {
            return Err(declaration
                .at
                .error("view classes cannot derive serialization or forward newtype operators"));
        }
        if !definition.copy || !actual.is_empty() {
            return Ok(());
        }
        for ((name, ty), (_, written)) in definition.fields.iter().zip(&declaration.fields) {
            if ty.affine() {
                return Err(written.at.error(format!(
                    "`@copy` class `{}` cannot have field `{name}` of type `{ty}`, which moves; {COPY_FIELDS}",
                    class.display_name()
                )));
            }
        }
        Ok(())
    }

    /// A generic `@copy` class copies conditionally, as `#[derive(Copy)]`
    /// does: an instance whose type arguments all copy copies, and one with a
    /// moving argument moves. A field that moves even when every argument
    /// copies, such as `list[T]`, is rejected here, whether or not the class
    /// is used. Copying composes structurally, so resolving each field with
    /// one copying type per parameter decides every instance. A field that
    /// fails to resolve this way is left to the instance that uses it, which
    /// reports the real cause.
    pub(super) fn check_copy_template(&self, declaration: &ClassDecl) -> Result<()> {
        self.check_copy_fields_template(
            ("class", &declaration.name),
            &declaration.at,
            declaration.copy.is_some(),
            &declaration.type_params,
            &declaration.fields,
        )
    }

    pub(super) fn check_copy_fields_template(
        &self,
        identity: (&str, &str),
        at: &Token,
        copy: bool,
        params: &[(String, Option<TypeRef>)],
        fields: &[(String, TypeRef)],
    ) -> Result<()> {
        let (kind, name) = identity;
        if !copy || params.is_empty() {
            return Ok(());
        }
        // Substitute as instance creation does, so a parameter named like a
        // program type still stands for the parameter.
        let substitutions = params
            .iter()
            .map(|(name, bound)| {
                if let Some(bound) = bound.as_ref().filter(|b| b.value_parameter()) {
                    let ty = bound
                        .name
                        .as_deref()
                        .and_then(named_type)
                        .unwrap_or(Ty::I64);
                    let value = value_generics::Constant { ty, value: 0 };
                    return (name.clone(), TypeRef::value(value.expression(&bound.at)));
                }
                let float = bound
                    .as_ref()
                    .is_some_and(|b| b.name.as_deref() == Some("FloatType"));
                let ty = if bound.as_ref().is_some_and(dimensions::bound) {
                    self.intern_dimension(crate::dimension::Dimension::default())
                } else if float {
                    Ty::F64
                } else {
                    Ty::I64
                };
                (name.clone(), super::generics::type_ref(&ty, at))
            })
            .collect();
        self.probe([], |validation| {
            for (field_name, written) in fields {
                let mut field = written.clone();
                if super::generics::substitute(&mut field, &substitutions).is_err() {
                    continue;
                }
                let Ok(Some(ty)) = field.resolve(validation) else {
                    continue;
                };
                if ty.affine() {
                    let rule = if kind == "class" { COPY_FIELDS } else { "every payload of a `@copy` enum must copy" };
                    return Err(written.at.error(format!(
                        "`@copy` {kind} `{name}` cannot have field `{field_name}` of type `{}`, which moves even when every type argument copies; {rule}",
                        written.spelling()
                    )));
                }
            }
            Ok(())
        })
    }
}

const COPY_FIELDS: &str = "every field of a `@copy` class must copy: a scalar, `str`, `@copy` class or enum, or tuple of those";

fn type_ref(at: &Token, name: &str) -> TypeRef {
    TypeRef {
        concrete: None,
        metadata: None,
        at: at.clone(),
        name: Some(name.into()),
        args: vec![],
    }
}
fn expression(at: &Token, kind: Expression) -> Expr {
    Expr {
        at: at.clone(),
        kind,
    }
}
fn name(at: &Token, n: &str) -> Expr {
    expression(at, Expression::Name(n.into()))
}
fn statement(at: &Token, kind: Statement) -> Stmt {
    Stmt {
        at: at.clone(),
        kind,
    }
}

/// Internal type projection: spaces and angle brackets cannot form a source
/// type identifier. Substitution visits both operands before it is resolved.
pub(super) const CONSTRUCTOR_RESULT: &str = "<constructor result>";

/// Generic factory headers keep the written error parameter for substitution;
/// resolving it here would erase parameters before the class is specialized.
/// A named alias of the whole initializer result is already concrete.
pub(super) fn constructor_output(
    initializer: &TypeRef,
    instance: TypeRef,
    aliases: &TypeAliases,
) -> Result<TypeRef> {
    let error = if initializer.name.as_deref() == Some("Result") && initializer.args.len() == 2 {
        if initializer.args[0].resolve(aliases)?.is_some() {
            return Err(initializer
                .at
                .error("__init__ must return () or Result[(), E]"));
        }
        Some(initializer.args[1].clone())
    } else {
        match initializer.resolve(aliases)? {
            None => None,
            Some(Ty::Enum(result))
                if result.is_result() && result.get().variants[0].fields == [Ty::Unit] =>
            {
                Some(generics::type_ref(
                    &result.get().variants[1].fields[0],
                    &initializer.at,
                ))
            }
            _ => {
                return Err(initializer
                    .at
                    .error("__init__ must return () or Result[(), E]"));
            }
        }
    };
    Ok(match error {
        Some(error) => TypeRef {
            concrete: None,
            metadata: None,
            at: initializer.at.clone(),
            name: Some("Result".into()),
            args: vec![instance, error],
        },
        None => instance,
    })
}

#[cfg_attr(feature = "profile", hotpath::measure)]
pub(super) fn expand(classes: Vec<ClassDecl>, aliases: &TypeAliases) -> Result<Vec<Function>> {
    let mut functions = Vec::new();
    for class in classes {
        let Some(Some(Ty::Class(ty))) = lookup_type(&class.name, aliases) else {
            unreachable!()
        };
        let at = &class.at;
        if let Some(at) = &class.zero_test {
            nonzero::validate_class(&class, &Ty::Class(ty.clone()), aliases, at)?;
        }
        operators::validate_overloads(&class.methods, aliases)?;
        let mut methods = class.methods;
        if !methods.iter().any(|m| m.name == "__init__") {
            let mut inputs = vec![(
                "self".into(),
                TypeRef {
                    concrete: None,
                    metadata: None,
                    at: at.clone(),
                    name: Some("&mut".into()),
                    args: vec![type_ref(at, &class.name)],
                },
            )];
            inputs.extend(class.fields.iter().cloned());
            let body = class
                .fields
                .iter()
                .map(|(field, _)| {
                    statement(
                        at,
                        Statement::SetIndex {
                            target: expression(
                                at,
                                Expression::Member(
                                    Box::new(name(at, "self")),
                                    field.clone(),
                                    MemberSite::Ordinary(Pos::default()),
                                ),
                            ),
                            value: name(at, field),
                        },
                    )
                })
                .collect();
            methods.push(Function {
                once: false,
                captures: vec![],
                foreign: None,
                export: None,
                export_thread_safe: false,
                export_exact: false,
                type_params: vec![],
                name: "__init__".into(),
                at: at.clone(),
                inputs,
                defaults: vec![],
                input_at: Vec::new(),
                output: TypeRef {
                    concrete: None,
                    metadata: None,
                    at: at.clone(),
                    name: None,
                    args: vec![],
                },
                doc: String::new(),
                doc_at: None,
                asserts: Vec::new(),
                body,
            });
        }
        let mut constructor_inputs = Vec::new();
        let mut constructor_defaults = Vec::new();
        let mut constructor_error = None;
        for f in &mut methods {
            operators::validate(f, aliases)?;
            serial::validate_hook(f, &class.name, aliases)?;
            if serial::decode_hook(f) || type_function(f) {
                f.name = method(&class.name, &f.name);
                continue;
            }
            let special = matches!(f.name.as_str(), "__init__" | "__del__");
            let Some((receiver, receiver_type)) = f.inputs.first() else {
                return Err(f.at.error("methods require a self receiver"));
            };
            let resolved = receiver_type.resolve(aliases)?;
            let valid = match &resolved {
                Some(Ty::Ref(t, m)) => **t == Ty::Class(ty.clone()) && (!special || *m),
                Some(t) => !special && *t == Ty::Class(ty.clone()),
                None => false,
            };
            if receiver != "self" || !valid {
                return Err(f.at.error("method receiver must be self: Class, self: &Class, or self: &mut Class; lifecycle methods require &mut"));
            }
            let output = if f.type_params.is_empty() {
                f.output.resolve(aliases)?
            } else {
                None
            };
            if f.output.arithmetic() {
                let success = checked::validate_method(
                    f,
                    &Ty::Class(ty.clone()),
                    &resolved,
                    &output,
                    aliases,
                )?;
                ide::arithmetic_result(&f.at, &class.name, success);
            }
            let init_error = match &output {
                Some(Ty::Enum(result))
                    if result.is_result() && result.get().variants[0].fields == [Ty::Unit] =>
                {
                    Some(result.get().variants[1].fields[0].clone())
                }
                _ => None,
            };
            if special
                && (generators::yields(&f.body)
                    || (output.is_some() && !(f.name == "__init__" && init_error.is_some())))
            {
                return Err(f
                    .at
                    .error("__del__ must return (); __init__ must return () or Result[(), E]; neither can yield"));
            }
            if f.name == "__del__" && f.inputs.len() != 1 {
                return Err(f.at.error("__del__ takes only self"));
            }
            if f.name == "__init__" {
                validate_init(f, &ty)?;
                constructor_inputs = f.inputs[1..].to_vec();
                constructor_defaults = f.defaults.iter().skip(1).cloned().collect();
                constructor_error = init_error;
            }
            f.name = method(&class.name, &f.name);
        }
        let instance = "__plenty_instance";
        // Unused depth-64 declarations remain valid; constructing one would
        // exceed the checked constructor's Result nesting limit.
        if Ty::Class(ty.clone()).layout_depth() < 64 {
            let mut args = vec![expression(
                at,
                Expression::Unary("&mut".into(), Box::new(name(at, instance))),
            )];
            args.extend(constructor_inputs.iter().map(|(n, _)| name(at, n)));
            let init = expression(at, Expression::Call(method(&class.name, "__init__"), args));
            let fallible = ty.get().fallible_init;
            // Storage is inline, so only a fallible initializer makes construction fail.
            let output = if let Some(error) = constructor_error {
                TypeRef {
                    concrete: None,
                    metadata: None,
                    at: at.clone(),
                    name: Some("Result".into()),
                    args: vec![type_ref(at, &class.name), generics::type_ref(&error, at)],
                }
            } else {
                type_ref(at, &class.name)
            };
            functions.push(Function {
                once: false,
                captures: vec![],
                foreign: None,
                export: None,
                export_thread_safe: false,
                export_exact: false,
                type_params: vec![],
                name: method(&class.name, "new"),
                at: at.clone(),
                inputs: constructor_inputs.clone(),
                defaults: constructor_defaults,
                input_at: Vec::new(),
                output,
                doc: String::new(),
                doc_at: None,
                asserts: Vec::new(),
                body: vec![
                    statement(
                        at,
                        Statement::Assign {
                            name: instance.into(),
                            mutable: true,
                            annotation: None,
                            value: expression(at, Expression::ClassNew(ty.clone())),
                        },
                    ),
                    statement(
                        at,
                        Statement::Expr(if fallible {
                            expression(at, Expression::Try(Box::new(init)))
                        } else {
                            init
                        }),
                    ),
                    statement(
                        at,
                        Statement::Expr(expression(
                            at,
                            Expression::ClassReady(
                                ty.clone(),
                                Box::new(expression(
                                    at,
                                    Expression::Unary("&mut".into(), Box::new(name(at, instance))),
                                )),
                            ),
                        )),
                    ),
                    statement(
                        at,
                        Statement::Expr(if fallible {
                            expression(at, Expression::Call("Ok".into(), vec![name(at, instance)]))
                        } else {
                            name(at, instance)
                        }),
                    ),
                ],
            });
        }
        functions.extend(methods);
    }
    Ok(functions)
}

/// Definite initialization is deliberately local: a partially initialized self
/// may only be accessed through already initialized fields, never passed away.
fn validate_init(f: &Function, ty: &crate::nominal::Nominal<ClassType>) -> Result<()> {
    struct Check<'a> {
        ty: &'a ClassType,
        in_loop: bool,
    }
    #[derive(Clone, Default)]
    struct Initialized {
        definite: HashSet<String>,
        possible: HashSet<String>,
    }
    /// A continuing path must initialize all fields, and may not initialize a
    /// borrowed field again after any earlier continuing path initialized it.
    fn join(mut sets: Vec<Initialized>) -> Option<Initialized> {
        let mut merged = sets.pop()?;
        for s in sets {
            merged.definite.retain(|n| s.definite.contains(n));
            merged.possible.extend(s.possible);
        }
        Some(merged)
    }
    impl Check<'_> {
        fn complete(&self, initialized: &Initialized, at: &Token) -> Result<()> {
            let missing: Vec<_> = self
                .ty
                .fields
                .iter()
                .filter(|(n, _)| !initialized.definite.contains(n))
                .map(|(n, _)| n.as_str())
                .collect();
            if missing.is_empty() {
                Ok(())
            } else {
                Err(at.error(format!("fields not initialized: {}", missing.join(", "))))
            }
        }
        fn expr(&self, e: &Expr, initialized: &mut Initialized) -> Result<()> {
            match &e.kind {
                // Capturing self borrows the whole instance at creation, not
                // when the closure body eventually runs (issue #709).
                Expression::Anonymous(function) => {
                    if function
                        .captures
                        .iter()
                        .any(|capture| capture.name == "self")
                    {
                        self.complete(initialized, &e.at)?;
                    }
                }
                Expression::Name(n) if n == "self" => self.complete(initialized, &e.at)?,
                Expression::Member(base, field, _) if matches!(&ungroup(base).kind, Expression::Name(n) if n == "self") => {
                    if !initialized.definite.contains(field) {
                        return Err(e.at.error(format!("field `{field}` is not initialized")));
                    }
                }
                Expression::Member(a, _, _)
                | Expression::NamedArgument(_, a)
                | Expression::Group(a)
                | Expression::Unary(_, a)
                | Expression::Try(a) => self.expr(a, initialized)?,
                Expression::Method(a, _, args, _)
                | Expression::GenericMethod(a, _, _, args, _)
                | Expression::Invoke(a, args) => {
                    self.expr(a, initialized)?;
                    for arg in args {
                        self.expr(arg, initialized)?;
                    }
                }
                Expression::Call(_, args)
                | Expression::GenericCall(_, _, args)
                | Expression::Constructor(_, args)
                | Expression::Tuple(args) => {
                    for arg in args {
                        self.expr(arg, initialized)?;
                    }
                }
                Expression::Format(format) => {
                    for arg in format.operands() {
                        self.expr(arg, initialized)?;
                    }
                }
                Expression::Binary(_, a, b) | Expression::Index(a, b) => {
                    self.expr(a, initialized)?;
                    self.expr(b, initialized)?;
                }
                Expression::Slice(base, bounds) => {
                    self.expr(base, initialized)?;
                    for bound in bounds.iter() {
                        self.expr(bound, initialized)?;
                    }
                }
                Expression::Conditional { condition, yes, no } => {
                    self.expr(condition, initialized)?;
                    let mut yes_state = initialized.clone();
                    let mut no_state = initialized.clone();
                    self.expr(yes, &mut yes_state)?;
                    self.expr(no, &mut no_state)?;
                    initialized.possible.extend(yes_state.possible);
                    initialized.possible.extend(no_state.possible);
                }
                // Fields a case initializes are not credited to what follows.
                Expression::Match(value, cases) => {
                    self.expr(value, initialized)?;
                    let entry = initialized.clone();
                    for case in cases {
                        for n in case.pattern.bindings() {
                            self.binding(n, &e.at)?;
                        }
                        if let Some(state) = self.block(&case.body, entry.clone())? {
                            initialized.possible.extend(state.possible);
                        }
                    }
                }
                // A failure skips the rest of the block, so nothing it
                // initializes is credited either.
                Expression::Checked(_, body) | Expression::Block(body) => {
                    if let Some(state) = self.block(body, initialized.clone())? {
                        initialized.possible.extend(state.possible);
                    }
                }

                Expression::Collection {
                    entries, clauses, ..
                } => {
                    let mut repeated = self.in_loop;
                    for clause in clauses {
                        let check = Check {
                            ty: self.ty,
                            in_loop: repeated,
                        };
                        match clause {
                            Clause::For(n, e) | Clause::Unpack(n, _, e) => {
                                for name in n {
                                    self.binding(name, &e.at)?;
                                }
                                check.expr(e, initialized)?;
                                repeated = true;
                            }
                            Clause::If(e) => check.expr(e, initialized)?,
                        }
                    }
                    let check = Check {
                        ty: self.ty,
                        in_loop: repeated,
                    };
                    for (a, b) in entries {
                        check.expr(a, initialized)?;
                        if let Some(b) = b {
                            check.expr(b, initialized)?;
                        }
                    }
                }
                _ => {}
            }
            Ok(())
        }
        fn target(&self, target: &Expr, set: &mut Initialized) -> Result<()> {
            if let Expression::Tuple(children) = &ungroup(target).kind {
                for target in children {
                    self.target(target, set)?;
                }
                return Ok(());
            }
            if let Expression::Member(base, field, _) = &target.kind
                && matches!(&ungroup(base).kind, Expression::Name(n) if n == "self")
            {
                if !self.ty.fields.iter().any(|(n, _)| n == field) {
                    return Err(target.at.error(format!("unknown field `{field}`")));
                }
                if self.in_loop
                    && self
                        .ty
                        .fields
                        .iter()
                        .any(|(name, ty)| name == field && matches!(ty, Ty::Ref(..) | Ty::View(..)))
                {
                    return Err(target
                        .at
                        .error("borrowed fields cannot be initialized in a loop"));
                }
                if set.possible.contains(field)
                    && self
                        .ty
                        .fields
                        .iter()
                        .any(|(name, ty)| name == field && matches!(ty, Ty::Ref(..) | Ty::View(..)))
                {
                    return Err(target.at.error(
                        "borrowed fields of a view class must be initialized exactly once",
                    ));
                }
                set.definite.insert(field.clone());
                set.possible.insert(field.clone());
                return Ok(());
            }
            if let Expression::Name(name) = &target.kind {
                return self.binding(name, &target.at);
            }
            self.expr(target, set)
        }
        fn binding(&self, n: &str, at: &Token) -> Result<()> {
            if n == "self" {
                Err(at.error("cannot rebind self in a constructor"))
            } else {
                Ok(())
            }
        }
        fn block(&self, body: &[Stmt], mut set: Initialized) -> Result<Option<Initialized>> {
            for stmt in body {
                match &stmt.kind {
                    Statement::With {
                        manager,
                        name,
                        body,
                    } => {
                        self.expr(manager, &mut set)?;
                        if let Some(name) = name {
                            self.binding(name, &stmt.at)?;
                        }
                        if let Some(next) = self.block(body, set.clone())? {
                            set = next;
                        } else {
                            return Ok(None);
                        }
                    }
                    Statement::SetIndex { target, value } => {
                        self.expr(value, &mut set)?;
                        // Several targets are assigned in order after the value,
                        // so each one sees the fields its predecessors initialized.
                        let targets = match &target.kind {
                            Expression::Tuple(targets) => targets.as_slice(),
                            _ => std::slice::from_ref(target),
                        };
                        for target in targets {
                            self.target(target, &mut set)?;
                        }
                    }
                    Statement::Unpack { names, value, .. } => {
                        for name in names {
                            self.binding(name, &stmt.at)?;
                        }
                        self.expr(value, &mut set)?;
                    }
                    Statement::Assign { name, value, .. } => {
                        self.binding(name, &stmt.at)?;
                        self.expr(value, &mut set)?;
                    }
                    Statement::Augment { target, value, .. } => {
                        self.expr(target, &mut set)?;
                        self.expr(value, &mut set)?;
                    }
                    Statement::Expr(e) => self.expr(e, &mut set)?,
                    Statement::Return(e) => {
                        if let Some(e) = e {
                            self.expr(e, &mut set)?;
                        }
                        let error = e.as_ref().is_some_and(
                            |e| matches!(&ungroup(e).kind, Expression::Call(n, _) if n == "Err"),
                        );
                        if !error {
                            self.complete(&set, &stmt.at)?;
                        }
                        return Ok(None);
                    }
                    Statement::If {
                        condition,
                        yes,
                        elifs,
                        no,
                    } => {
                        self.expr(condition, &mut set)?;
                        let mut continuing = Vec::new();
                        continuing.extend(self.block(yes, set.clone())?);
                        for elif in elifs {
                            self.expr(&elif.condition, &mut set)?;
                            continuing.extend(self.block(&elif.body, set.clone())?);
                        }
                        continuing.extend(self.block(no, set.clone())?);
                        let Some(merged) = join(continuing) else {
                            return Ok(None);
                        };
                        set = merged;
                    }
                    Statement::While { condition, body } => {
                        let check = Check {
                            ty: self.ty,
                            in_loop: true,
                        };
                        check.expr(condition, &mut set)?;
                        check.block(body, set.clone())?;
                    }
                    Statement::For {
                        name,
                        iterable,
                        body,
                    } => {
                        for name in name {
                            self.binding(name, &stmt.at)?;
                        }
                        self.expr(iterable, &mut set)?;
                        Check {
                            ty: self.ty,
                            in_loop: true,
                        }
                        .block(body, set.clone())?;
                    }
                    Statement::Match { value, cases } => {
                        self.expr(value, &mut set)?;
                        let mut continuing = Vec::new();
                        for case in cases {
                            for n in case.pattern.bindings() {
                                self.binding(n, &stmt.at)?;
                            }
                            if let Some(s) = self.block(&case.body, set.clone())? {
                                continuing.push(s);
                            }
                        }
                        let Some(merged) = join(continuing) else {
                            return Ok(None);
                        };
                        set = merged;
                    }
                    Statement::Break | Statement::Continue => return Ok(None),
                    Statement::Yield { .. } => {
                        return Err(stmt.at.error("constructors cannot yield"));
                    }
                    Statement::MutableTarget(_)
                    | Statement::Import(_)
                    | Statement::Alias(..)
                    | Statement::Pass => {}
                }
            }
            Ok(Some(set))
        }
    }
    let definition = ty.get();
    let check = Check {
        ty: &definition,
        in_loop: false,
    };
    if let Some(set) = check.block(&f.body, Initialized::default())? {
        check.complete(&set, &f.at)?;
    }
    Ok(())
}

/// Fields and methods reach through boxes to their content.
pub(super) fn unbox(mut ty: Ty) -> Ty {
    while let Ty::Box(content) = ty {
        ty = (*content).clone();
    }
    ty
}

impl Lower<'_> {
    /// Project a reference to a box onto its content, through nested boxes.
    pub(super) fn unbox_reference(&mut self, mut reference: Ty, ops: &mut Vec<Op>) -> Ty {
        while let Ty::Ref(inner, mutable) = &reference {
            let Ty::Box(content) = &**inner else { break };
            ops.push(Op::Box(crate::boxed::BoxOp::Ref(
                (**content).clone(),
                *mutable,
            )));
            reference = Ty::Ref(content.clone(), *mutable);
        }
        reference
    }
    /// Project a reference to a `Box` or `Shared` owner onto its content where
    /// a reference to the content is expected, through nested owners:
    /// `&Shared[T]` converts to `&T` as `&Box[T]` does (consistency rule 3).
    /// Shared content is immutable, so only a shared reference projects
    /// through a `Shared`; the borrow of the handle keeps its count alive.
    /// Any other `reference` is returned unchanged.
    pub(super) fn lend_content(&mut self, reference: Ty, expected: &Ty, ops: &mut Vec<Op>) -> Ty {
        let mut steps = Vec::new();
        let mut current = reference.clone();
        while crate::generator::refine(expected, &current).is_none() {
            let Ty::Ref(inner, mutable) = &current else {
                return reference;
            };
            let (step, content) = match &**inner {
                Ty::Box(content) => (
                    crate::boxed::BoxOp::Ref((**content).clone(), *mutable),
                    content.clone(),
                ),
                Ty::Shared(content) if !*mutable => (
                    crate::boxed::BoxOp::SharedRef((**content).clone()),
                    content.clone(),
                ),
                _ => return reference,
            };
            steps.push(step);
            current = Ty::Ref(content, *mutable);
        }
        ops.extend(steps.into_iter().map(Op::Box));
        current
    }
    /// Convert a box to its content where the content's type is expected. Moving the value out
    /// cannot fail and allocates nothing, so the conversion needs no syntax.
    pub(super) fn unbox_to(&mut self, ty: Ty, expected: &Ty, ops: &mut Vec<Op>) -> Ty {
        let mut content = &ty;
        let mut depth = 0;
        while crate::generator::refine(expected, content).is_none() {
            match content {
                Ty::Box(inner) => content = inner,
                Ty::Ref(inner, _)
                    if matches!(**inner, Ty::Box(_) | Ty::Shared(_)) && depth == 0 =>
                {
                    return self.lend_content(ty, expected, ops);
                }
                _ => return ty,
            }
            depth += 1;
        }
        let mut ty = ty.clone();
        for _ in 0..depth {
            let Ty::Box(inner) = ty else { unreachable!() };
            ops.push(Op::Box(crate::boxed::BoxOp::Take((*inner).clone())));
            ty = (*inner).clone();
        }
        ty
    }
    /// The referent of a borrowed class field used as a method receiver, as
    /// the place `*holder.field`. Dispatch then borrows it with the access the
    /// method declares, as it does for a reference binding.
    pub(super) fn field_referent(&self, e: &Expr) -> Option<Expr> {
        if !matches!(ungroup(e).kind, Expression::Member(..)) {
            return None;
        }
        // A Shared handle has methods of its own.
        let Some(Ty::Ref(inner, _)) = self.place_type(e) else {
            return None;
        };
        (!matches!(*inner, Ty::Shared(_))).then(|| Expr {
            at: e.at.clone(),
            kind: Expression::Unary("*".into(), Box::new(e.clone())),
        })
    }
    pub(super) fn reference_binding(&self, e: &Expr) -> bool {
        matches!(&ungroup(e).kind, Expression::Name(n)
            if matches!(self.names.get(n), Some(Local { ty: Ty::Ref(..), .. })))
    }
    pub(super) fn finish_temporaries(&mut self, start: usize, ops: &mut Vec<Op>) {
        for slot in self.expression_temps.drain(start..).rev() {
            ops.push(Op::DropLocal(slot));
        }
    }
    /// Ends a statement in tail position. A tail call releases what its caller
    /// still owns before transferring, so the temporaries of a statement ending
    /// in a call are dropped ahead of it.
    ///
    /// A call passing references is trailed by loan metadata. When the call
    /// forwards them (`Op::ForwardsReferences`), that metadata moves ahead of
    /// it and the call ends the statement. The loans stay live through
    /// argument evaluation, and the move crosses only the call, which the loan
    /// checker does not treat as an access, so every access is still checked
    /// against the same live loans. Any other call lending caller storage
    /// keeps its loan uses after it and its temporaries until it returns.
    pub(super) fn finish_tail_temporaries(&mut self, start: usize, ops: &mut Vec<Op>) {
        if self.finish_serial_guard_tail(start, ops) {
            return;
        }
        if let Some(fact) = forwarding_call(ops) {
            ops[fact..].rotate_left(2);
        }
        let end = ops.len();
        self.finish_statement_temporaries(start, ops);
        let call = match &ops[..end] {
            [
                ..,
                Op::ForwardsReferences,
                Op::Call(_) | Op::CallIndirect(_),
            ] => 2,
            [.., Op::Call(_) | Op::CallIndirect(_)] => 1,
            _ => return,
        };
        ops[end - call..].rotate_left(call);
    }
    pub(super) fn field(&mut self, e: &Expr, ops: &mut Vec<Op>) -> Result<(Ty, Vec<usize>)> {
        if let Some((base, index, owner, field)) = self.clist_projection(e)? {
            let view = self.indexed_clist_view(base, &owner, field)?;
            let mut indices = Vec::new();
            self.access_indices(base, &mut indices, ops, false)?;
            let actual = self.expr_expected(index, Some(Ty::I64), ops)?;
            self.same(actual, Some(Ty::I64), &index.at)?;
            let slot = self.slot(Ty::I64, &index.at)?;
            ops.push(Op::StoreLocal(slot));
            let (_, loan) =
                self.borrow_with_indices(base, false, &mut Some(indices.iter()), ops)?;
            ops.push(Op::MoveLocal(slot));
            let ty = crate::clist::field(&owner, field);
            self.mark(&e.at, ops);
            super::clists::field_access(crate::clist::ClistOp::Get(owner, field), view, ops);
            return Ok((ty, vec![loan]));
        }
        let Expression::Member(base, name, site) = &e.kind else {
            unreachable!()
        };
        // A Quantity is a copyable numeric value. Projecting its coherent
        // value does not need to take the owner's address or create a loan.
        if let Some(ty @ Ty::Class(_)) = self.operator_hint(base)
            && ty.quantity_storage().is_some()
        {
            let Ty::Class(class) = &ty else {
                unreachable!()
            };
            let index = field_index(class, name, &e.at)?;
            site.check_field(self.access, &class.name, name, &e.at)?;
            let (actual, loans) = self.observe(base, ops)?;
            self.same(Some(actual), Some(ty.clone()), &base.at)?;
            let output = class.get().fields[index].1.clone();
            ops.push(Op::Class(ClassOp::Field(class.clone(), index)));
            return Ok((output, loans));
        }
        if matches!(self.place_type(e), Some(Ty::Ref(..) | Ty::View(..))) {
            let (reference, loan) = self.borrow(e, false, ops)?;
            return Ok((reference, vec![loan]));
        }
        if self.place_type(e).is_some() {
            let (reference, loan) = self.borrow(e, false, ops)?;
            let Ty::Ref(ty, _) = reference else {
                unreachable!()
            };
            ops.push(Op::ReadRef((*ty).clone()));
            return Ok(((*ty).clone(), vec![loan]));
        }
        let (ty, loans) = self.observe(base, ops)?;
        // Checked after `observe` so a temporary such as `open(p)?.closed`
        // reaches the property, not only a named place.
        if ty == Ty::File {
            if name != "closed" {
                return Err(e.at.error(format!("unknown File property `{name}`")));
            }
            ops.push(Op::Collection(CollectionOp::FileClosed));
            return Ok((Ty::Bool, loans));
        }
        let Ty::Class(class) = ty else {
            return Err(e.at.error("field access requires a class instance"));
        };
        if let Expression::Member(_, _, MemberSite::Ordinary(pos)) = &e.kind {
            super::ide::refer_member(&e.at, *pos, name, super::ide::field_key(&class.name, name));
        }
        let index = field_index(&class, name, &e.at)?;
        site.check_field(self.access, &class.name, name, &e.at)?;
        let ty = class.get().fields[index].1.clone();
        ops.push(Op::Class(ClassOp::Field(class, index)));
        Ok((ty, loans))
    }
    /// Who owns the field that `e` names: an owned binding reached only through
    /// class fields held inline, a reference, or something else (a temporary,
    /// a Box, a Shared handle, an element, or a closure capture).
    pub(super) fn field_owner(&self, e: &Expr) -> Result<FieldOwner> {
        let Expression::Member(base, name, site) = &ungroup(e).kind else {
            return Ok(FieldOwner::Other);
        };
        let (local, mut steps, class) = match &ungroup(base).kind {
            Expression::Name(root) if !self.captures.contains(root) => match self.names.get(root) {
                Some(Local {
                    ty: Ty::Ref(..) | Ty::KeyView(_) | Ty::DictView(..),
                    ..
                }) => return Ok(FieldOwner::Reference),
                Some(
                    local @ Local {
                        ty: Ty::Class(class),
                        ..
                    },
                ) => (local.clone(), Vec::new(), class.clone()),
                _ => return Ok(FieldOwner::Other),
            },
            Expression::Member(..) => match self.field_owner(base)? {
                FieldOwner::Owned(OwnedField { local, steps }) => {
                    let (owner, index) = steps.last().expect("a field path");
                    let Ty::Class(class) = &owner.get().fields[*index].1 else {
                        return Ok(FieldOwner::Other);
                    };
                    let class = class.clone();
                    (local, steps, class)
                }
                owner => return Ok(owner),
            },
            _ => return Ok(FieldOwner::Other),
        };
        let index = field_index(&class, name, &e.at)?;
        site.check_field(self.access, &class.name, name, &e.at)?;
        steps.push((class, index));
        Ok(FieldOwner::Owned(OwnedField { local, steps }))
    }
    /// Move the field out of an owned binding, leaving its storage empty. The
    /// ownership checker tracks the field until it is assigned again, and
    /// rejects whole uses of the binding meanwhile (issue #534).
    pub(super) fn move_field(
        &mut self,
        e: &Expr,
        field: OwnedField,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        // `__del__` receives the whole object, so none of its fields may be
        // missing when it runs.
        if let Some((class, _)) = field
            .steps
            .iter()
            .find(|(class, _)| class.get().destructor.is_some())
        {
            return Err(e.at.error(format!(
                "cannot move out of a field of `{}`: its `__del__` expects every field initialized; use replace(value.field, replacement) on a mutable owner",
                class.name
            )));
        }
        let (class, index) = field.steps.last().expect("a field path").clone();
        let ty = class.get().fields[index].1.clone();
        // The vacated field holds an empty value, as a moved local does.
        let empty = self.slot(ty.clone(), &e.at)?;
        ops.push(Op::EmptyLocal(empty));
        ops.push(Op::MoveLocal(empty));
        self.mark(&e.at, ops);
        self.use_carried(&field.local, ops);
        let path: Arc<[usize]> = field.steps.iter().map(|(_, index)| *index).collect();
        // Moving out needs no `mut` binding, as moving the whole value does not.
        let loan = self.new_loan(field.local.slot, true, None, ops);
        self.loans[loan].fields = path.to_vec();
        if let Some(Op::Loan(fact)) = ops.last_mut() {
            *fact = self.loans[loan].clone();
        }
        ops.push(Op::BorrowLocal(field.local.slot, true));
        for (class, index) in field.steps {
            ops.push(Op::Class(ClassOp::FieldRef(class, index, true)));
        }
        ops.push(Op::ReplaceRef(ty.clone()));
        ops.push(Op::UseLoan(loan));
        ops.push(Op::FieldMove(crate::ownership::FieldMove::Out(
            field.local.slot,
            path,
        )));
        Ok(ty)
    }
    pub(super) fn set_field(
        &mut self,
        target: &Expr,
        value: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        if self.clist_projection(target)?.is_some() {
            return self.set_clist_field(target, value, ops);
        }
        self.ide_member(target);
        if let Expression::Member(base, name, _) = &ungroup(target).kind
            && let Some(ty @ (Ty::Ref(..) | Ty::View(..))) = self.place_type(target)
        {
            let own_init = self.init_fields.is_some()
                && matches!(&ungroup(base).kind, Expression::Name(n) if n == "self")
                && self.names.get("self").is_some_and(|local| local.slot == 0);
            if !own_init {
                return Err(target
                    .at
                    .error("borrowed fields of a view class are fixed after initialization"));
            }
            let actual = self.expr_expected(value, Some(ty.clone()), ops)?;
            self.same(actual, Some(ty.clone()), &value.at)?;
            self.check_return_reference(value, ops)?;
            let temp = self.slot(ty.clone(), &value.at)?;
            ops.push(Op::StoreLocal(temp));
            let (reference, loan) = self.borrow(base, true, ops)?;
            let Ty::Ref(inner, _) = reference else {
                unreachable!()
            };
            let Ty::Class(class) = &*inner else {
                unreachable!()
            };
            let index = field_index(class, name, &target.at)?;
            ops.push(Op::Class(ClassOp::FieldRef(class.clone(), index, true)));
            ops.extend([
                Op::MoveLocal(temp),
                Op::Swap,
                Op::FillRef(ty),
                Op::UseLoan(loan),
            ]);
            return Ok(());
        }
        let fills = self.fills_init_field(target);
        let view = self.indexed_element_view(target)?;
        let (ty, temp, loan) = self.borrow_place_after_value(
            target,
            value,
            "assignment requires a named binding, field, or collection element",
            true,
            ops,
        )?;
        match collections::scalar_element_ref(ops) {
            Some(list) => {
                ops.push(Op::MoveLocal(temp));
                self.scalar_row_write(list, view, ops);
            }
            _ => {
                ops.push(Op::MoveLocal(temp));
                ops.push(Op::Swap);
                ops.push(if fills {
                    Op::FillRef(ty)
                } else {
                    Op::WriteRef(ty)
                });
            }
        }
        ops.push(Op::UseLoan(loan));
        Ok(())
    }
    /// Whether `target` is `self.field` assigned for the first time in an
    /// `__init__`, outside any loop, so its slot is still empty.
    fn fills_init_field(&mut self, target: &Expr) -> bool {
        let Expression::Member(base, field, _) = &ungroup(target).kind else {
            return false;
        };
        let receiver = matches!(&ungroup(base).kind, Expression::Name(n) if n == "self")
            && self.names.get("self").is_some_and(|local| local.slot == 0);
        let in_loop = !self.loop_scopes.is_empty();
        // Record a loop's assignment too: a later one may see its value.
        receiver
            && self
                .init_fields
                .as_mut()
                .is_some_and(|fields| fields.insert(field.clone()))
            && !in_loop
    }
    pub(super) fn replace_field(
        &mut self,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Ty> {
        let [target, value] = args else {
            return Err(at.error("replace takes a mutable field or element and its replacement"));
        };
        let place = match &ungroup(target).kind {
            Expression::Member(..) | Expression::Index(..) => true,
            Expression::Unary(op, _) => op == "*",
            _ => false,
        };
        if !place {
            return Err(target
                .at
                .error("replace requires a mutable class field or collection element"));
        }
        let (ty, temp, loan) = self.borrow_place_after_value(
            target,
            value,
            "replace requires a mutable field or element of a named owner",
            false,
            ops,
        )?;
        ops.push(Op::MoveLocal(temp));
        ops.push(Op::Swap);
        ops.push(Op::ReplaceRef(ty.clone()));
        ops.push(Op::UseLoan(loan));
        Ok(ty)
    }
    /// Shared prefix of assignment and `replace`: evaluates `value` into a
    /// local, then leaves a mutable reference to `target` on the stack.
    /// `assigns` marks a tracked field of an owned binding as initialized.
    /// Returns the place type, the local holding the value, and the loan.
    fn borrow_place_after_value(
        &mut self,
        target: &Expr,
        value: &Expr,
        unnamed: &str,
        assigns: bool,
        ops: &mut Vec<Op>,
    ) -> Result<(Ty, u8, usize)> {
        if self.place_type(target).is_some_and(|ty| ty.is_view_class()) {
            return Err(target.at.error("cannot replace a view-class instance through a reference; reassign a named holder with the same origin"));
        }
        if matches!(&ungroup(target).kind, Expression::Member(..))
            && matches!(self.place_type(target), Some(Ty::Ref(..) | Ty::View(..)))
        {
            return Err(target
                .at
                .error("borrowed fields of a view class are fixed after initialization"));
        }
        self.check_field_ceiling(target, value)?;
        let ty = self
            .place_type(target)
            .ok_or_else(|| target.at.error(unnamed))?;
        // Evaluate the RHS before borrowing the destination. Keep its owner in a
        // local until all indices succeed, so `?` also cleans it up on failure.
        let actual = self.expr_expected(value, Some(ty.clone()), ops)?;
        self.same(actual, Some(ty.clone()), &value.at)?;
        let temp = self.slot(ty.clone(), &value.at)?;
        ops.push(Op::StoreLocal(temp));
        let mut indices = Vec::new();
        self.assignment_indices(target, &mut indices, ops)?;
        // Assignment initializes a field that was moved out. `replace` does
        // not: it returns the old value, so the field must still hold one.
        if assigns && let Ok(FieldOwner::Owned(field)) = self.field_owner(target) {
            let path = field.steps.iter().map(|(_, index)| *index).collect();
            ops.push(Op::FieldMove(crate::ownership::FieldMove::Assign(
                field.local.slot,
                path,
            )));
        }
        // Resolve addresses only once all user code has finished evaluating.
        let (_, loan) = self.borrow_with_indices(target, true, &mut Some(indices.iter()), ops)?;
        Ok((ty, temp, loan))
    }
    pub(super) fn place_type(&self, e: &Expr) -> Option<Ty> {
        match &ungroup(e).kind {
            Expression::Index(base, index) => match self.place_type(base)?.referent_or_self() {
                // Elements are reached through the content, as `(*handle)[i]`.
                Ty::Shared(_) => self.place_type(&Expr {
                    at: e.at.clone(),
                    kind: Expression::Index(Box::new(shared::content(base)), index.clone()),
                }),
                Ty::List(element)
                | Ty::Array(element, _)
                | Ty::Slots(element, _)
                | Ty::Dict(_, element)
                | Ty::View(element, _) => Some((*element).clone()),
                // A `@storage` class's elements are its storage's: a
                // list's or store's element, or a dictionary's value.
                Ty::Class(class) if class.get().storage => {
                    match storage::indexed_store(&class.get())? {
                        Ty::List(element) | Ty::Slots(element, _) | Ty::Dict(_, element) => {
                            Some((**element).clone())
                        }
                        _ => None,
                    }
                }
                Ty::Enum(t) if t.tuple() => {
                    let fields = &t.get().variants[0].fields;
                    let i = slices::tuple_position(index, fields.len()).ok()?;
                    Some(fields[i].clone())
                }
                _ => None,
            },
            Expression::Name(n) => self.names.get(n).map(|l| match &l.ty {
                Ty::Ref(t, _) => (**t).clone(),
                t => t.clone(),
            }),
            Expression::Unary(op, base) if op == "*" => {
                let held = self.place_type(base)?;
                let reference = self.reference_binding(base) || matches!(held, Ty::Ref(..));
                match held.referent_or_self() {
                    Ty::Box(t) | Ty::Shared(t) => Some((*t).clone()),
                    t if reference => Some(t),
                    _ => None,
                }
            }
            Expression::Member(base, n, _) => self.field_type(base, n),
            _ => None,
        }
    }
    /// The type of field `name` on place `base`, without building the member
    /// expression: method calls probe this for callable fields (issue #208).
    pub(super) fn field_type(&self, base: &Expr, name: &str) -> Option<Ty> {
        let owner = match self.place_type(base)?.referent_or_self() {
            Ty::Shared(content) => (*content).clone(),
            owner => owner,
        };
        let Ty::Class(t) = unbox(owner) else {
            return None;
        };
        t.get()
            .fields
            .iter()
            .find(|(f, _)| f == name)
            .map(|(_, t)| t.clone())
    }
    pub(super) fn class_method(
        &mut self,
        base: &Expr,
        owner: &str,
        name: &str,
        types: Option<&[TypeRef]>,
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if operators::overloadable(name) {
            return self.named_operator_hook(base, owner, name, types, args, ops);
        }
        self.dispatch_class_method(
            base,
            owner,
            (name, types),
            args,
            calls::CallSite::Method,
            ops,
        )
    }

    pub(super) fn dispatch_class_method(
        &mut self,
        base: &Expr,
        owner: &str,
        (name, types): (&str, Option<&[TypeRef]>),
        args: &[Expr],
        site: calls::CallSite,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if matches!(name, "__init__" | "__del__" | "__new__") {
            return Err(base.at.error("lifecycle methods cannot be called directly"));
        }
        if name == crate::ordering::HOOK {
            return Err(base.at.error(
                "`__cmp__` cannot be called directly; use `a.compare(&b)` or a comparison operator",
            ));
        }
        if matches!(name, "__encode__" | "__decode__") {
            return Err(base.at.error(
                "serialization hooks are called through std.serial.encode and std.serial.decode",
            ));
        }
        let callee = method(owner, name);
        super::ide::method_call(&base.at, operators::source_hook(name), &callee);
        self.sync_data()?;
        if name == "format"
            && let Some(ty) = self.place_type(base).map(unbox)
            && self
                .aliases
                .data
                .report_context(&ty, &self.generics.standard_sources)
                .is_some()
        {
            let protocol = self.generics.reporting_protocol().ok_or_else(|| {
                base.at
                    .error("Context formatting requires std.fmt.Formattable")
            })?;
            protocols::check(
                protocol,
                &ty,
                &self.generics.methods,
                &self.generics.templates,
                self.aliases,
                self.access,
                &self.generics.standard_sources,
                &protocol.at,
                &base.at,
            )?;
            if let Some(function) = self.generics.require_reporting_method(&callee) {
                // Instances created before the initial signature pass
                // were deliberately absent from its pending queue.
                if !self.sigs.contains_key(&callee) {
                    register_signature(&function, self.aliases, self.sigs)?;
                }
            }
        }
        let mut callee = callee;
        if let Some(ty @ Ty::Enum(_)) = self.place_type(base).map(unbox)
            && matches!(&ty, Ty::Enum(sum) if sum.anonymous())
        {
            if let Some(dispatcher) = self.bounded_sum_method(&ty, name)? {
                callee = dispatcher;
            } else if name == "format" {
                self.report_sum_method(&ty, &callee, &base.at)?;
            }
        }
        modules::check_member(self.access, owner, name, &base.at)?;
        let scoped = self.scoped_method_args(&mut callee, &base.at, args);
        let args = scoped.as_deref().unwrap_or(args);
        let receiverless = |inputs: Option<&str>| inputs != Some("self");
        if !name.starts_with("__")
            && self
                .generics
                .templates
                .get(&callee)
                .map(|t| receiverless(t.inputs.first().map(|(n, _)| n.as_str())))
                .or_else(|| {
                    self.sigs
                        .get(&callee)
                        .map(|s| receiverless(s.inputs.first().map(|(n, _)| n.as_str())))
                })
                .unwrap_or(false)
        {
            let class = owner.split('[').next().unwrap_or(owner);
            let class = class.rsplit('.').next().unwrap_or(class);
            return Err(base.at.error(format!(
                "`{name}` is a type function: call it on the class, as `{class}[T].{name}(...)`"
            )));
        }
        if let Some(template) = self.generics.templates.get(&callee) {
            let receiver = match template.inputs[0].1.name.as_deref() {
                Some(op @ ("&" | "&mut")) => Expr {
                    at: base.at.clone(),
                    kind: Expression::Unary(op.into(), Box::new(base.clone())),
                },
                _ => base.clone(),
            };
            let arguments: Vec<_> = std::iter::once(receiver)
                .chain(args.iter().cloned())
                .collect();
            return self.generic_method_call(&callee, types, &arguments, &base.at, ops);
        }
        if types.is_some() {
            return Err(base.at.error(format!("`{name}` is not a generic method")));
        }
        self.ensure_concrete_output(&callee, &base.at)?;
        let sig = self
            .sigs
            .get(&callee)
            .ok_or_else(|| {
                let message = format!("unknown method `{name}` on {owner}");
                match self.place_type(base).map(unbox) {
                    Some(ty) => self.value_demand_error(
                        &base.at,
                        base,
                        message,
                        crate::ownership::Demand::Method(name.to_owned(), ty),
                        true,
                    ),
                    None => base.at.error(message),
                }
            })?
            .clone();
        if name == "get"
            && args.is_empty()
            && let Some((_, receiver)) = sig.inputs.first()
            // The receiver type of the method this call resolved to.
            && let Some((element, interval)) = self.domain_interval(receiver)
        {
            self.accessors
                .push((super::intervals::node(&base.at), element, interval));
        }
        if !matches!(sig.inputs.first(), Some((_, Ty::Ref(..)))) {
            // Owned receivers are ordinary first arguments: evaluate and move
            // them before later arguments, with the same unwind/drop behavior.
            let arguments: Vec<_> = std::iter::once(base.clone())
                .chain(args.iter().cloned())
                .collect();
            return self.call_named_with_receiver(&callee, &arguments, &base.at, true, None, ops);
        }
        let receiver = Expr {
            at: base.at.clone(),
            kind: Expression::Unary(
                if matches!(sig.inputs.first(), Some((_, Ty::Ref(_, true)))) {
                    "&mut".into()
                } else {
                    "&".into()
                },
                Box::new(base.clone()),
            ),
        };
        let arguments: Vec<_> = std::iter::once(receiver)
            .chain(args.iter().cloned())
            .collect();
        if let Some((wrapper, arguments)) =
            self.prepare_named_call(&callee, &arguments, &base.at, true)?
        {
            return self.call_named_with_receiver(&wrapper, &arguments, &base.at, true, None, ops);
        }
        if sig.inputs.iter().any(|(_, t)| t.unresolved_generator()) {
            return self.frame_call_with_receiver(&callee, &arguments, &base.at, site, ops);
        }
        if sig.inputs.len() != args.len() + 1 {
            let expected = sig.inputs.len() - 1;
            let expected = expected - usize::from(scoped.is_some());
            return Err(base
                .at
                .error(format!("method `{name}` expects {expected} arguments")));
        }
        if let Ty::Ref(receiver, false) = &sig.inputs[0].1
            && let Ty::Class(class) = receiver.as_ref()
            && let Some(storage) = receiver.native_storage()
            && (name == "get" || name == "to" && receiver.quantity_storage().is_some())
        {
            // Keep the method's shared loan through argument evaluation, but
            // read its numeric value directly. A named owner needs no address
            // merely to lend this compiler-known, copyable receiver.
            let (reference, loan) = self.borrow(base, false, ops)?;
            self.unbox_reference(reference, ops);
            if let Some(Op::BorrowLocal(slot, false)) = ops.last() {
                let slot = *slot;
                *ops.last_mut().unwrap() = Op::LoadLocal(slot);
            } else {
                ops.push(Op::ReadRef((**receiver).clone()));
            }
            ops.push(Op::Class(ClassOp::Field(class.clone(), 0)));
            let mut loans = vec![loan];
            loans.extend(self.call_arguments(args, &sig.inputs[1..], ops)?);
            if name == "to" {
                ops.push(Op::Class(ClassOp::Field(class.clone(), 0)));
                self.mark(&base.at, ops);
                ops.push(Op::Div);
            }
            Self::end_reads(loans, ops);
            return Ok(Some(storage));
        }
        let Ty::Ref(receiver, mutable) = &sig.inputs[0].1 else {
            unreachable!()
        };
        // Before the receiver's borrow, which the cache's own reads precede.
        let bytes_view = match (name, *mutable) {
            ("get", false) | ("set", true) => self.indexed_bytes_view(base, receiver, *mutable)?,
            _ => None,
        };
        let start = ops.len();
        let (reference, loan) = self.borrow(base, *mutable, ops)?;
        self.unbox_reference(reference, ops);
        if *mutable {
            self.reserve_receiver(loan, ops);
        }
        let mut loans = vec![loan];
        loans.extend(self.lower_call_arguments(
            args,
            &sig.inputs[1..],
            site.coerces() && self.aliases.data.has_coercions,
            ops,
        )?);
        if *mutable {
            self.mark(&base.at, ops);
            loans[0] = self.activate_receiver(loan, ops);
        }
        self.record_direct_call(&callee, &base.at, &loans, ops);
        self.passes(start, &sig.inputs, sig.outputs.first(), ops);
        if let Some([length, rows]) = bytes_view {
            // `uncache` relies on this exact sequence.
            let view = if *mutable {
                CollectionOp::BytesSetView((**receiver).clone())
            } else {
                CollectionOp::BytesGetView((**receiver).clone())
            };
            ops.extend([
                Op::LoadLocal(length),
                Op::LoadLocal(rows),
                Op::Collection(view),
            ]);
            if *mutable {
                ops.push(Op::Drop);
            }
        } else {
            self.push_call(Op::Call(callee.clone()), &sig.inputs, &loans, &base.at, ops)?;
        }
        self.call_reference_result(&callee, &sig, &loans, &base.at, ops)?;
        Self::end_reads(loans, ops);
        self.arithmetic_call_result(&callee, sig.outputs.first().cloned(), &base.at, ops)
    }

    /// The dispatcher for `name` on an anonymous sum that this body received
    /// as a type argument bounded by a protocol requiring `name` (issue #875).
    /// The instance's bound check already accepted every member, so only the
    /// bound decides; a direct call on a sum elsewhere is unaffected. The
    /// dispatcher is named after the protocol, so it cannot serve a direct
    /// call or a different protocol's requirement of the same name.
    fn bounded_sum_method(&mut self, ty: &Ty, name: &str) -> Result<Option<String>> {
        let Some(bounds) = self.generics.sum_bounds.get(&self.function_name) else {
            return Ok(None);
        };
        let Some(protocol) = bounds
            .iter()
            .filter(|(bounded, _)| bounded == ty)
            .filter_map(|(_, protocol)| self.generics.protocol(protocol))
            .find(|protocol| protocol.methods.iter().any(|m| m.name == name))
            .cloned()
        else {
            return Ok(None);
        };
        let owner = classes::method_owner(ty).expect("an anonymous sum has an owner");
        let dispatcher = method(owner, &format!("{name}.{}", protocol.name));
        self.sum_dispatcher(&protocol, ty, name, &dispatcher)?;
        Ok(Some(dispatcher))
    }

    /// Direct `sum.format(...)` dispatches through `std.fmt.Formattable`.
    fn report_sum_method(&mut self, ty: &Ty, callee: &str, at: &Token) -> Result<()> {
        let protocol = self
            .generics
            .reporting_protocol()
            .ok_or_else(|| at.error("anonymous sum formatting requires std.fmt.Formattable"))?
            .clone();
        // Use the protocol's visibility boundary even for a local bound:
        // private member methods must not become a public implementation.
        protocols::check(
            &protocol,
            ty,
            &self.generics.methods,
            &self.generics.templates,
            self.aliases,
            self.access,
            &self.generics.standard_sources,
            &protocol.at,
            at,
        )?;
        self.sum_dispatcher(&protocol, ty, "format", callee)
    }

    fn sum_dispatcher(
        &mut self,
        protocol: &protocols::Protocol,
        ty: &Ty,
        method_name: &str,
        callee: &str,
    ) -> Result<()> {
        if self.generics.templates.contains_key(callee) {
            return Ok(());
        }
        let mut function = protocol
            .methods
            .iter()
            .find(|method| method.name == method_name)
            .expect("a candidate requires the method")
            .clone();
        function.name = callee.into();
        function.inputs[0].1 =
            generics::type_ref(&Ty::Ref(Ty::arc(ty.clone()), false), &protocol.at);
        let name = |name: &str| Expr {
            at: protocol.at.clone(),
            kind: Expression::Name(name.into()),
        };
        let forwarded: Vec<_> = function.inputs[1..]
            .iter()
            .map(|(parameter, _)| name(parameter))
            .collect();
        let cases = crate::sum::members(ty)
            .into_iter()
            .map(|member| enums::Case {
                implicit_loop_exit: false,
                at: protocol.at.clone(),
                pattern: patterns::Pat {
                    at: protocol.at.clone(),
                    kind: patterns::PatKind::Member(
                        "payload".into(),
                        Box::new(generics::type_ref(&member, &protocol.at)),
                    ),
                },
                body: vec![Stmt {
                    at: protocol.at.clone(),
                    kind: Statement::Return(Some(Expr {
                        at: protocol.at.clone(),
                        kind: Expression::Method(
                            Box::new(name("payload")),
                            method_name.into(),
                            forwarded.clone(),
                            Pos::default(),
                        ),
                    })),
                }],
            })
            .collect();
        function.body = vec![Stmt {
            at: protocol.at.clone(),
            kind: Statement::Match {
                value: name("self"),
                cases,
            },
        }];
        self.generics
            .templates
            .insert(callee.into(), Arc::new(function));
        Ok(())
    }

    pub(super) fn generic_method(
        &mut self,
        base: &Expr,
        name: &str,
        types: &[TypeRef],
        args: &[Expr],
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if let Some(referent) = self.field_referent(base) {
            return self.generic_method(&referent, name, types, args, ops);
        }
        if let Some(ty) = self.place_type(base).map(unbox)
            && let Some(owner) = method_owner(&ty)
        {
            return self.class_method(base, owner, name, Some(types), args, ops);
        }
        if let Some((receiver, root)) = self.hold_receiver_root(base, ops)? {
            let result = self.generic_method(&receiver, name, types, args, ops);
            self.names.remove(&root);
            return result;
        }
        let observed = self.observe_method_receiver(base, ops)?;
        if matches!(observed.0, Ty::Ref(..)) {
            return self.returned_receiver_method(base, name, Some(types), args, observed.0, ops);
        }
        self.temporary_class_method(base, name, Some(types), args, observed, ops)
    }

    /// Builtins supply different inference contexts for owned operands.
    /// An explicit shared receiver always borrows like an ordinary method,
    /// including when its owner lives only for the full expression.
    pub(super) fn builtin_receiver<T: From<Ty>>(
        &mut self,
        base: &Expr,
        ops: &mut Vec<Op>,
        owned: impl FnOnce(&mut Self, &mut Vec<Op>) -> Result<T>,
    ) -> Result<T> {
        if let Expression::Unary(op, inner) = &ungroup(base).kind
            && op == "&"
        {
            let (reference, _) = self.shared_argument(inner, None, ops)?;
            return Ok(reference.into());
        }
        owned(self, ops)
    }

    /// Builtin method names can also name inherent methods. Resolve that case
    /// after evaluating a contextual receiver (e.g. `Nothing.unwrap_or(...)`).
    pub(super) fn computed_inherent_method(
        &mut self,
        base: &Expr,
        name: &str,
        args: &[Expr],
        actual: &Ty,
        ops: &mut Vec<Op>,
    ) -> Option<Result<Type>> {
        let receiver = unbox(actual.clone().referent_or_self());
        if !inherent_receiver(&receiver)
            || (name == "drop_job" && crate::sum::job_free(&receiver).is_some())
        {
            return None;
        }
        if matches!(actual, Ty::Ref(..)) {
            return Some(self.returned_receiver_method(
                base,
                name,
                None,
                args,
                actual.clone(),
                ops,
            ));
        }
        self.unbox_to(actual.clone(), &receiver, ops);
        Some(self.temporary_class_method(base, name, None, args, (receiver, vec![]), ops))
    }

    /// Keep a computed reference and its original loan together while
    /// checking the call, just as for a source-level reference binding. A method
    /// that lends from the receiver can then forward that provenance to its caller.
    pub(super) fn returned_receiver_method(
        &mut self,
        base: &Expr,
        name: &str,
        types: Option<&[TypeRef]>,
        args: &[Expr],
        reference: Ty,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let origin = self.reference_origin(base, ops)?;
        let reference = self.unbox_reference(reference, ops);
        let shared = matches!(reference, Ty::Ref(_, false));
        if let Ty::Ref(inner, false) = &reference
            && inner.affine()
            && let Some(owner) = method_owner(inner)
        {
            self.check_borrowed_receiver(base, owner, name)?;
        }
        // Mutex dispatch checks the reference binding itself to diagnose
        // attempts to consume a borrowed mutex with into_inner().
        let class_receiver = matches!(&reference, Ty::Ref(inner, _)
            if inherent_receiver(inner) && crate::mutex::class(inner).is_none());
        let slot = self.operand_slot(reference.clone(), &base.at)?;
        ops.push(Op::StoreLocal(slot));
        let binding = format!("__plenty_receiver_{slot}");
        // This is a temporary handle to the original loan, not a new source
        // binding. A result lending from the receiver inherits that loan.
        self.reference_locals.insert(slot, origin);
        self.names.insert(
            binding.clone(),
            Local {
                slot,
                ty: reference,
                mutable: false,
            },
        );
        let mut receiver = Expr {
            at: base.at.clone(),
            kind: Expression::Name(binding.clone()),
        };
        if class_receiver {
            // Dispatch on the referent place: borrowed self reborrows it,
            // while owned self copies it only when its type permits a copy.
            receiver = Expr {
                at: base.at.clone(),
                kind: Expression::Unary("*".into(), Box::new(receiver)),
            };
        }
        let result = match types {
            Some(types) => self.generic_method(&receiver, name, types, args, ops),
            None => self.method(&receiver, name, args, ops),
        };
        self.names.remove(&binding);
        self.reference_locals.remove(&slot);
        self.spare_operands.push(slot);
        let result = result?;
        if shared {
            self.check_temporary_receiver_result(base, &result, &[origin])?;
        }
        Ok(result)
    }

    fn check_borrowed_receiver(&mut self, base: &Expr, owner: &str, name: &str) -> Result<()> {
        self.sync_data()?;
        let callee = method(owner, name);
        let consumes = if let Some(template) = self.generics.templates.get(&callee) {
            !matches!(template.inputs[0].1.name.as_deref(), Some("&" | "&mut"))
        } else {
            self.generics
                .methods
                .get(&callee)
                .is_some_and(|(inputs, _)| {
                    inputs.first().is_some_and(|t| !matches!(t, Ty::Ref(..)))
                })
        };
        if consumes {
            return Err(base
                .at
                .error("cannot consume a borrowed method receiver; pass an owned value"));
        }
        Ok(())
    }

    pub(super) fn temporary_class_method(
        &mut self,
        base: &Expr,
        name: &str,
        types: Option<&[TypeRef]>,
        args: &[Expr],
        observed: (Ty, Vec<usize>),
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let (ty, loans) = observed;
        let Some(owner) = method_owner(&ty) else {
            return Err(base
                .at
                .error("generic methods require a class or enum receiver"));
        };
        if ty.affine() && !loans.is_empty() {
            self.check_borrowed_receiver(base, owner, name)?;
        }
        // `observe` may already hold the temporary owner in a slot and push a
        // view of it; reuse that owner for either receiver mode, not a second copy.
        let held = match ops.as_slice() {
            [.., Op::StoreLocal(a), Op::LoadLocal(b)]
                if a == b && self.expression_temps.last() == Some(a) =>
            {
                Some(*a)
            }
            _ => None,
        };
        let slot = if let Some(slot) = held {
            ops.pop();
            self.expression_temps.pop();
            slot
        } else {
            let slot = self.slot(ty.clone(), &base.at)?;
            ops.push(Op::StoreLocal(slot));
            slot
        };
        let receiver = format!("__plenty_receiver_{slot}");
        self.bind(
            receiver.clone(),
            Local {
                slot,
                ty: ty.clone(),
                mutable: loans.is_empty(),
            },
        );
        let expr = Expr {
            at: base.at.clone(),
            kind: Expression::Name(receiver.clone()),
        };
        let result = self.class_method(&expr, owner, name, types, args, ops)?;
        self.names.remove(&receiver);
        self.expression_temps.push(slot);
        self.check_temporary_receiver_result(base, &result, &loans)?;
        Self::end_reads(loans, ops);
        Ok(result)
    }

    // Only shared temporary receivers backed entirely by full-expression
    // temporaries may lend a result (issue #597).
    fn check_temporary_receiver_result(
        &self,
        base: &Expr,
        result: &Type,
        loans: &[usize],
    ) -> Result<()> {
        if result.as_ref().is_some_and(Ty::carries_loan)
            && loans
                .iter()
                .any(|&loan| !self.expression_temps.contains(&self.loans[loan].root))
        {
            return Err(base.at.error(
                "a temporary receiver that borrows other storage cannot lend a returned \
                 reference; bind the receiver to a name first",
            ));
        }
        Ok(())
    }

    /// Holds the temporary a method receiver projects from, such as the list
    /// in `[Point(1, "a")]?[0].get()`, in a hidden binding, and returns the
    /// receiver rewritten to project from that binding with the binding's
    /// name. The method then borrows the element or field in place, as for a
    /// named owner. An element view read out of the temporary and held in a
    /// slot of its own would copy inline storage, splitting the instance so
    /// its destructor never runs (issue #599).
    ///
    /// An owned temporary is dropped at the end of the full expression. A
    /// reference result (`holder.items()[0]`) is bound like a named reference.
    pub(super) fn hold_receiver_root(
        &mut self,
        base: &Expr,
        ops: &mut Vec<Op>,
    ) -> Result<Option<(Expr, String)>> {
        if self.place_type(base).is_some() {
            return Ok(None);
        }
        let mut root = ungroup(base);
        loop {
            root = match &root.kind {
                Expression::Index(inner, _) => ungroup(inner),
                Expression::Member(inner, _, _) if self.qualified_type(inner)?.is_none() => {
                    ungroup(inner)
                }
                _ => break,
            };
        }
        if std::ptr::eq(root, ungroup(base))
            || matches!(root.kind, Expression::Name(_) | Expression::Slice(..))
            || self.place_type(root).is_some()
            || self.is_pipeline(root)
        {
            return Ok(None);
        }
        let (ty, origin) = self.binding_value(root, None, ops)?;
        let slot = self.slot(ty.clone(), &root.at)?;
        let name = format!("__plenty_receiver_root_{slot}");
        self.bind(
            name.clone(),
            Local {
                slot,
                ty,
                mutable: origin.is_none(),
            },
        );
        match origin {
            Some(origin) => self.bind_reference(slot, origin, false, ops),
            None => self.expression_temps.push(slot),
        }
        ops.push(Op::StoreLocal(slot));
        Ok(Some((rebase(base, root, &name), name)))
    }
}

/// `e` with the subexpression `root` replaced by the name `name`.
fn rebase(e: &Expr, root: &Expr, name: &str) -> Expr {
    if std::ptr::eq(e, root) {
        return Expr {
            at: e.at.clone(),
            kind: Expression::Name(name.into()),
        };
    }
    let kind = match &e.kind {
        Expression::Group(inner) => Expression::Group(Box::new(rebase(inner, root, name))),
        Expression::Index(inner, index) => {
            Expression::Index(Box::new(rebase(inner, root, name)), index.clone())
        }
        Expression::Member(inner, field, at) => {
            Expression::Member(Box::new(rebase(inner, root, name)), field.clone(), *at)
        }
        _ => unreachable!("receiver projection"),
    };
    Expr {
        at: e.at.clone(),
        kind,
    }
}

/// A receiver's owner spelling, shared by generic class/enum completion and
/// protocol Self substitution. Only reference syntax wraps the owner type.
pub(super) fn receiver_owner_mut(receiver: &mut TypeRef) -> &mut TypeRef {
    if matches!(receiver.name.as_deref(), Some("&" | "&mut")) {
        &mut receiver.args[0]
    } else {
        receiver
    }
}

pub(super) fn method_owner(ty: &Ty) -> Option<&str> {
    match ty {
        Ty::Class(class) => Some(&class.name),
        Ty::Enum(enumeration) => Some(&enumeration.name),
        _ => None,
    }
}

/// Option/Result retain their intrinsic methods; user data types dispatch to
/// their declared methods before similarly named collection operations.
pub(super) fn inherent_receiver(ty: &Ty) -> bool {
    match ty {
        Ty::Class(_) => true,
        Ty::Enum(enumeration) => !enumeration.is_option() && !enumeration.is_result(),
        _ => false,
    }
}

/// Preserve the address of an inherent receiver through dispatch. Reading
/// the referent into an owned temporary can split its destructor state.
pub(super) fn receiver_reference(ty: &Ty) -> bool {
    matches!(ty, Ty::Ref(inner, mutable) if *mutable || inherent_receiver(&unbox((**inner).clone())))
}

pub(super) fn field_index(
    class: &crate::nominal::Nominal<ClassType>,
    name: &str,
    at: &Token,
) -> Result<usize> {
    class
        .get()
        .fields
        .iter()
        .position(|(n, _)| n == name)
        .ok_or_else(|| at.error(format!("unknown field `{name}` on {}", class.name)))
}

/// A field reached from an owned binding through class fields held inline.
pub(super) struct OwnedField {
    pub(super) local: Local,
    /// Each class on the path and the index of the field taken from it.
    pub(super) steps: Vec<(crate::nominal::Nominal<ClassType>, usize)>,
}

pub(super) enum FieldOwner {
    Owned(OwnedField),
    Reference,
    Other,
}
