//! Demand-driven concrete data types. Specializations share nominal identities.
use super::*;
use crate::ownership::Instantiation;
use std::cell::{Cell, RefCell};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

/// Instances of one generic class or enum. Expansion that branches, such as
/// `Node[T]` holding both `Node[list[T]]` and `Node[Box[T]]`, reaches it
/// within the nesting limit of 64.
const MAX_DECLARATION_INSTANCES: usize = 16_384;
/// Generic data instances per compilation, a resource budget for expansion
/// that grows several declarations together.
const MAX_DATA_INSTANCES: usize = 65_536;

#[derive(Clone, Default)]
pub(crate) struct TypeAliases {
    pub(super) entry_file: Option<FileId>,
    named: HashMap<String, Type>,
    pub(super) constants: Arc<HashMap<String, Function>>,
    pub(super) constant_types: consts::Types,
    pub(super) protocols: Arc<HashMap<String, protocols::Protocol>>,
    pub(super) resolving_protocols: Rc<RefCell<Vec<String>>>,
    pub(super) dimension_names: Arc<dimension_diagnostics::Names>,
    pub(super) dimensions: Rc<RefCell<crate::dimension::Interner>>,
    /// Checking state of one compilation's frontend; it never leaves its thread.
    pub(super) data: Rc<DataTypes>,
}

#[derive(Clone, Default)]
pub(super) struct DataTypes {
    pub(super) has_coercions: bool,
    pub(super) operator_hooks: Arc<HashSet<String>>,
    /// Whether the program declares a static collection: a `@storage` class
    /// over a `__Slots` store. Only then can an operand evaluate to one.
    pub(super) static_storage: bool,
    enums: Arc<HashMap<String, enums::EnumDecl>>,
    classes: Arc<HashMap<String, classes::ClassDecl>>,
    instances: RefCell<HashMap<(String, Vec<Argument>), Ty>>,
    /// Instances with type arguments, which `MAX_DATA_INSTANCES` limits.
    generic_instances: Cell<usize>,
    /// Those instances by declaration, which `MAX_DECLARATION_INSTANCES` limits.
    declaration_instances: RefCell<HashMap<String, usize>>,
    named: RefCell<HashMap<String, Ty>>,
    arguments: RefCell<HashMap<String, (String, Vec<Argument>)>>,
    pending: RefCell<Vec<classes::ClassDecl>>,
    pending_enums: RefCell<Vec<enums::EnumDecl>>,
    definitions: Arc<crate::nominal::Types>,
    pending_types: RefCell<std::collections::VecDeque<DefinitionJob>>,
    /// Column eligibility depends on the complete class schema, including
    /// generic instances whose definitions are still in the queue.
    pending_clists: RefCell<Vec<(Ty, Token)>>,
    /// Array element nominals may still be waiting for their definitions.
    pending_arrays: RefCell<Vec<(Ty, Token)>>,
    /// Signatures whose rules depend on definitions still in the queue.
    pending_signatures: RefCell<Vec<callables::PendingSignature>>,
    /// Keys that reach a definition still in the queue.
    pending_keys: RefCell<Vec<PendingKey>>,
    /// Arguments whose bound depends on a definition still in the queue.
    pending_bounds: RefCell<Vec<PendingBound>>,
    /// Targets of module aliases, which were resolved before any class was
    /// known to be a view.
    pending_aliases: RefCell<Vec<TypeRef>>,
    /// Class fields and enum payloads, whose rules may depend on definitions
    /// still in the queue.
    pending_members: RefCell<Vec<PendingMember>>,
    deferred: Cell<bool>,
    depth: Cell<usize>,
    /// The instance being defined, whose fields request further instances.
    requirer: RefCell<Option<Arc<Requirer>>>,
    /// What instances created now are attributed to. Without one, an
    /// instance is required by the type application that names it.
    requiring: RefCell<Option<Requiring>>,
    /// The use that first required each generic class instance, by concrete
    /// name, for the diagnostics of its methods.
    required: RefCell<HashMap<String, Arc<Instantiation>>>,
    /// Signature-shape probes use placeholder arguments, not real instances.
    shapes_only: bool,
    /// The shape-only tables, created by the first probe and shared by the rest.
    shapes: RefCell<Option<TypeAliases>>,
}

#[derive(Clone)]
struct DefinitionJob {
    name: String,
    actual: Vec<Argument>,
    at: Token,
    /// Where each argument is written.
    written: Vec<Token>,
    depth: usize,
    requirer: Option<Arc<Requirer>>,
    required: Arc<Instantiation>,
}

/// The key of a written `dict`, `set` or `KeyView` whose `KeyType` check waits
/// for a definition.
#[derive(Clone)]
struct PendingKey {
    key: Ty,
    /// The rule to report, such as "set elements must satisfy KeyType".
    rule: &'static str,
    at: Token,
    /// The generic instance whose definition wrote the key.
    required: Option<Arc<Instantiation>>,
}

impl PendingKey {
    fn validate(&self) -> Result<()> {
        if self.key.hashable() {
            return Ok(());
        }
        let error = self.at.error(self.key.key_type_error(self.rule));
        Err(match &self.required {
            Some(required) => attribute_std(required, error),
            None => error,
        })
    }
}

/// A type argument whose built-in bound waits for a definition.
#[derive(Clone)]
struct PendingBound {
    bound: TypeRef,
    argument: Ty,
    at: Token,
    /// The instance the argument belongs to.
    required: Arc<Instantiation>,
}

impl PendingBound {
    fn validate(&self, aliases: &TypeAliases) -> Result<()> {
        let satisfies = generics::builtin_bound(&self.bound).unwrap();
        if satisfies(&self.argument, aliases) {
            return Ok(());
        }
        let message = generics::unsatisfied_builtin(&self.bound, &self.argument);
        Err(attribute_std(&self.required, self.at.error(message)))
    }
}

/// Where a class or enum stores a value.
#[derive(Clone, Copy)]
pub(super) enum Member {
    /// May itself be a reference or slice view, which makes its class a view.
    Field,
    Payload,
}

impl Member {
    /// Why a member cannot have type `ty`, for the definitions made so far.
    fn rejects(self, ty: &Ty) -> Option<String> {
        match (self, ty) {
            (Self::Field, Ty::Ref(inner, _) | Ty::View(inner, _)) => (inner.contains_reference()
                || inner.storage_barrier().is_some())
            .then(|| "a borrowed field must refer to an ordinary non-borrowing type".to_owned()),
            (Self::Field, _) => ty.storage_barrier().map(|b| b.message("class fields")),
            (Self::Payload, _) => ty.storage_barrier().map(|b| b.message("enum payloads")),
        }
    }
}

/// A written class field or enum payload, checked again once every definition
/// is complete.
#[derive(Clone)]
struct PendingMember {
    written: TypeRef,
    member: Member,
    /// The generic instance whose definition wrote the member.
    required: Option<Arc<Instantiation>>,
}

impl PendingMember {
    /// Applies every rule of the written type, then the member's own.
    fn validate(&self, aliases: &TypeAliases) -> Result<()> {
        let result = self.written.resolve(aliases).and_then(|ty| {
            match ty.as_ref().and_then(|ty| self.member.rejects(ty)) {
                Some(message) => Err(self.written.at.error(message)),
                None => Ok(()),
            }
        });
        result.map_err(|error| match &self.required {
            Some(required) => attribute_std(required, error),
            None => error,
        })
    }
}

/// The reason data instances are being created, when it is not the type
/// application itself: a type written in a generic declaration is at the
/// declaration, but the instance belongs to the use that supplied the type
/// arguments.
#[derive(Clone)]
pub(super) enum Requiring {
    /// Code or types of this generic instance.
    Instance(Arc<Instantiation>),
    /// A generic use in ordinary code whose instance is not known yet.
    Use(Token),
}

/// A standard-library definition rejected for its type arguments, such as a
/// static list too large to store inline, is reported at the use that chose
/// them. Every std error is remapped, not only argument-caused ones: std
/// definitions pass the suite on their own, so an error reaching here comes
/// from the arguments, and the note keeps the std position.
pub(super) fn attribute_std(
    required: &Instantiation,
    error: Box<dyn std::error::Error>,
) -> Box<dyn std::error::Error> {
    let error = crate::diagnostic::Diagnostic::from_boxed(error);
    let in_std = error
        .position
        .as_ref()
        .and_then(|p| p.file.as_deref())
        .is_some_and(|file| file.starts_with("std/"));
    if error.attributed || !in_std {
        return error;
    }
    Box::new(required.report(error.position.as_ref(), &error.message))
}

impl DataTypes {
    pub(super) fn defer_signature(&self, signature: callables::PendingSignature) {
        self.pending_signatures.borrow_mut().push(signature);
    }
    pub(super) fn defer_alias(&self, target: TypeRef) {
        self.pending_aliases.borrow_mut().push(target);
    }
    /// The generic instance that types resolved now belong to.
    pub(super) fn required_instance(&self) -> Option<Arc<Instantiation>> {
        match &*self.requiring.borrow() {
            Some(Requiring::Instance(required)) => Some(Arc::clone(required)),
            _ => None,
        }
    }
    pub(super) fn shapes_only(&self) -> bool {
        self.shapes_only
    }
    /// Replaces the current attribution and returns the previous one, which
    /// the caller restores.
    pub(super) fn attribute(&self, to: Option<Requiring>) -> Option<Requiring> {
        self.requiring.replace(to)
    }

    /// Like `attribute`, but an enclosing attribution keeps its claim: inside
    /// a generic instance, the use in ordinary code is the one to report.
    pub(super) fn attribute_within(&self, to: impl FnOnce() -> Requiring) -> Option<Requiring> {
        let outer = self.requiring.borrow().clone();
        if outer.is_none() {
            *self.requiring.borrow_mut() = Some(to());
        }
        outer
    }
}

/// One link in the chain of instances that required the current one. Walked
/// only to explain an expansion that reaches a specialization limit.
struct Requirer {
    declaration: String,
    instance: String,
    /// The type application that requested this instance.
    at: Token,
    parent: Option<Arc<Requirer>>,
}

impl Deref for TypeAliases {
    type Target = HashMap<String, Type>;
    fn deref(&self) -> &Self::Target {
        &self.named
    }
}
impl DerefMut for TypeAliases {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.named
    }
}
impl DataTypes {
    pub(super) fn is_class(&self, name: &str) -> bool {
        self.classes.contains_key(name)
    }
    pub(super) fn is_enum(&self, name: &str) -> bool {
        self.enums.contains_key(name)
    }
    pub(super) fn contains(&self, name: &str) -> bool {
        self.enums.contains_key(name) || self.classes.contains_key(name)
    }
    pub(super) fn lookup(&self, name: &str) -> Type {
        self.named.borrow().get(name).cloned()
    }
    pub(super) fn arguments(&self, ty: &Ty) -> Option<(String, Vec<Argument>)> {
        let name = match ty {
            Ty::Class(t) => &t.name,
            Ty::Enum(t) => &t.name,
            _ => return None,
        };
        self.arguments.borrow().get(&**name).cloned()
    }

    pub(super) fn serial_field(&self, at: &Token) -> Option<String> {
        self.classes
            .values()
            .filter(|c| c.derived_encode || c.derived_decode.is_some())
            .find_map(|c| {
                c.fields
                    .iter()
                    .find(|(_, ty)| ty.at.position() == at.position())
                    .map(|(name, _)| format!("{}.{}", c.name, name))
            })
    }

    pub(super) fn serial_row_declaration(&self, ty: &Ty) -> Option<&classes::ClassDecl> {
        let Ty::Class(c) = ty else { return None };
        self.classes
            .get(&*c.name)
            .or_else(|| self.origin_class(ty).map(|x| x.0))
    }

    pub(super) fn origin_class(&self, ty: &Ty) -> Option<(&classes::ClassDecl, Vec<Argument>)> {
        let (name, arguments) = self.arguments(ty)?;
        Some((self.classes.get(&name)?, arguments))
    }

    /// The reporting method of the toolchain's Context is available only when
    /// its cause can be reported. Nominal identity and source provenance both
    /// matter: a user type with the same short name has no special behavior.
    pub(super) fn report_context(
        &self,
        ty: &Ty,
        standard_sources: &HashSet<Arc<str>>,
    ) -> Option<(Ty, protocols::Protocol)> {
        let (name, arguments) = self.arguments(ty)?;
        if name != "std.error.Context" {
            return None;
        }
        let declaration = self.classes.get(&name)?;
        if !declaration
            .at
            .source()
            .as_ref()
            .is_some_and(|source| standard_sources.contains(source))
        {
            return None;
        }
        let [cause] = arguments.as_slice() else {
            return None;
        };
        let mut method = declaration
            .methods
            .iter()
            .find(|method| method.name == "format")?
            .clone();
        let name = "std.fmt.Formattable".to_owned();
        method.inputs[0].1 = TypeRef {
            concrete: None,
            metadata: None,
            at: declaration.at.clone(),
            name: Some("&".into()),
            args: vec![TypeRef {
                concrete: None,
                metadata: None,
                at: declaration.at.clone(),
                name: Some(name.clone()),
                args: vec![],
            }],
        };
        Some((
            cause.as_type().unwrap().clone(),
            protocols::Protocol {
                name,
                at: declaration.at.clone(),
                type_params: vec![],
                methods: vec![method],
                associated: vec![],
                arguments: vec![],
            },
        ))
    }

    pub(super) fn factories(&self, aliases: &TypeAliases) -> Result<Vec<Function>> {
        let mut classes: Vec<_> = self
            .classes
            .values()
            .filter(|c| !c.type_params.is_empty())
            .collect();
        classes.sort_by(|a, b| a.name.cmp(&b.name));
        classes
            .into_iter()
            .map(|class| {
                let at = &class.at;
                let reference = |name: String, args: Vec<TypeRef>| TypeRef {
                    concrete: None,
                    metadata: None,
                    at: at.clone(),
                    name: Some(name),
                    args,
                };
                let types: Vec<_> = class
                    .type_params
                    .iter()
                    .map(|(n, _)| reference(n.clone(), vec![]))
                    .collect();
                let inputs = class
                    .methods
                    .iter()
                    .find(|m| m.name == "__init__")
                    .map(|m| m.inputs.iter().skip(1).cloned().collect())
                    .unwrap_or_else(|| class.fields.clone());
                let args = inputs
                    .iter()
                    .map(|(n, _)| Expr {
                        at: at.clone(),
                        kind: Expression::Name(n.clone()),
                    })
                    .collect();
                let instance = reference(class.name.clone(), types.clone());
                let output = match class.methods.iter().find(|m| m.name == "__init__") {
                    Some(init) if deferred_constructor_output(&init.output, &class.type_params) => {
                        TypeRef {
                            concrete: None,
                            metadata: None,
                            at: init.output.at.clone(),
                            name: Some(classes::CONSTRUCTOR_RESULT.into()),
                            args: vec![init.output.clone(), instance],
                        }
                    }
                    Some(init) => classes::constructor_output(&init.output, instance, aliases)?,
                    None => instance,
                };
                Ok(Function {
                    once: false,
                    captures: vec![],
                    foreign: None,
                    export: None,
                    export_thread_safe: false,
                    export_exact: false,
                    defaults: class
                        .methods
                        .iter()
                        .find(|m| m.name == "__init__")
                        .map(|m| m.defaults.iter().skip(1).cloned().collect())
                        .unwrap_or_default(),
                    name: class.name.clone(),
                    type_params: class.type_params.clone(),
                    at: at.clone(),
                    inputs,
                    input_at: Vec::new(),
                    output,
                    doc: String::new(),
                    doc_at: None,
                    asserts: Vec::new(),
                    body: vec![Stmt {
                        at: at.clone(),
                        kind: Statement::Expr(Expr {
                            at: at.clone(),
                            kind: Expression::GenericCall(class.name.clone(), types, args),
                        }),
                    }],
                })
            })
            .collect()
    }
}
impl TypeAliases {
    /// Where the class `name` is declared, which reaches its private members.
    pub(super) fn class_declaration(&self, name: &str) -> Option<Token> {
        Some(self.data.classes.get(name)?.at.clone())
    }

    pub(super) fn coerced_field(
        &self,
        source: &Ty,
        target: &Ty,
    ) -> Option<crate::nominal::Nominal<crate::record::ClassType>> {
        let Ty::Class(class) = source else {
            return None;
        };
        let base = class.name.split('[').next()?;
        if !self.data.classes.get(base)?.coerce {
            return None;
        }
        let definition = class.try_get()?;
        (definition.fields[0].1 == *target).then(|| class.clone())
    }

    /// The `@newtype` annotation of a class, including a concrete generic instance.
    pub(super) fn newtype_annotation(&self, name: &str) -> Option<Token> {
        let base = name.split('[').next().unwrap_or(name);
        self.data.classes.get(base)?.newtype.clone()
    }

    /// Use declarations because a bound can be checked before a nominal's
    /// fields and methods have been resolved.
    pub(super) fn supports_zero_test(&self, ty: &Ty) -> bool {
        ty.is_int()
            || matches!(ty, Ty::Class(class)
                if self.data.classes.get(class.name.as_ref()).is_some_and(|c| c.zero_test.is_some()))
    }

    pub(super) fn validate_data_bounds(&self) -> Result<()> {
        let mut declarations: Vec<_> = self
            .data
            .enums
            .values()
            .map(|e| (&e.name, &e.type_params))
            .chain(
                self.data
                    .classes
                    .values()
                    .map(|c| (&c.name, &c.type_params)),
            )
            .collect();
        declarations.sort_by_key(|(name, _)| *name);
        let mut copy_classes: Vec<_> = self.data.classes.values().collect();
        copy_classes.sort_by_key(|c| &c.name);
        for class in copy_classes {
            self.check_copy_template(class)?;
        }
        let mut copy_enums: Vec<_> = self.data.enums.values().collect();
        copy_enums.sort_by_key(|e| &e.name);
        for enumeration in copy_enums {
            let fields: Vec<_> = enumeration
                .variants
                .iter()
                .flat_map(|(variant, fields)| {
                    fields.iter().enumerate().map(move |(index, ty)| {
                        (format!("{variant} payload {}", index + 1), ty.clone())
                    })
                })
                .collect();
            self.check_copy_fields_template(
                ("enum", &enumeration.name),
                &enumeration.at,
                enumeration.copy.is_some(),
                &enumeration.type_params,
                &fields,
            )?;
        }
        for (_, params) in declarations {
            let bounds: Vec<_> = params
                .iter()
                .filter_map(|(_, b)| b.as_ref())
                .filter(|b| generics::callable_bound(b))
                .collect();
            if bounds.is_empty() {
                continue;
            }
            self.probe(params.iter().map(|(name, _)| name), |validation| {
                for bound in bounds {
                    generics::callable_pattern(bound).resolve(validation)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }
    /// Existing concrete definitions are immutable during expression lowering.
    /// New specializations and their pending work belong only to the probe.
    pub(super) fn for_operand_probe(&self) -> Self {
        let data = DataTypes {
            definitions: Arc::default(),
            shapes: RefCell::default(),
            ..(*self.data).clone()
        };
        debug_assert!(data.pending_types.borrow().is_empty());
        Self {
            constant_types: Default::default(),
            data: Rc::new(data),
            ..self.clone()
        }
    }

    /// Runs a signature-shape check with `placeholders` naming arbitrary types.
    ///
    /// Shape checks must not enqueue placeholder data instances in the real
    /// program, so they resolve against a separate copy of the tables. Every
    /// probe shares one copy: a copy per declaration made checking quadratic
    /// in program size (issue #53). The copy is taken at the first probe, which
    /// must follow `resolve_types`; later real instances are not needed, since
    /// a probe only asks whether a signature resolves.
    pub(super) fn probe<'a, T>(
        &self,
        placeholders: impl IntoIterator<Item = &'a String>,
        check: impl FnOnce(&TypeAliases) -> Result<T>,
    ) -> Result<T> {
        self.probe_bound(placeholders.into_iter().map(|name| (name, Ty::I64)), check)
    }
    /// `probe` with a chosen type for each placeholder, so that signatures
    /// naming different placeholders resolve to different types.
    pub(super) fn probe_bound<'a, T>(
        &self,
        placeholders: impl IntoIterator<Item = (&'a String, Ty)>,
        check: impl FnOnce(&TypeAliases) -> Result<T>,
    ) -> Result<T> {
        let mut shapes = self.data.shapes.borrow_mut();
        let validation = shapes.get_or_insert_with(|| Self {
            entry_file: self.entry_file,
            named: self.named.clone(),
            constants: self.constants.clone(),
            constant_types: consts::Types::default(),
            protocols: self.protocols.clone(),
            resolving_protocols: self.resolving_protocols.clone(),
            dimensions: self.dimensions.clone(),
            dimension_names: Arc::clone(&self.dimension_names),
            data: Rc::new(DataTypes {
                enums: self.data.enums.clone(),
                classes: self.data.classes.clone(),
                has_coercions: self.data.has_coercions,
                operator_hooks: self.data.operator_hooks.clone(),
                instances: self.data.instances.clone(),
                named: self.data.named.clone(),
                arguments: self.data.arguments.clone(),
                shapes_only: true,
                ..DataTypes::default()
            }),
        });
        let shadowed: Vec<_> = placeholders
            .into_iter()
            .map(|(name, ty)| (name, validation.named.insert(name.clone(), Some(ty))))
            .collect();
        let result = check(validation);
        // Restore in reverse so a repeated placeholder gets its original binding back.
        for (name, previous) in shadowed.into_iter().rev() {
            match previous {
                Some(ty) => validation.named.insert(name.clone(), ty),
                None => validation.named.remove(name),
            };
        }
        // Placeholder specializations are never lowered.
        validation.data.pending.borrow_mut().clear();
        validation.data.pending_enums.borrow_mut().clear();
        result
    }
    pub(super) fn with_data(
        enums: &[enums::EnumDecl],
        classes: &[classes::ClassDecl],
    ) -> Result<Self> {
        let mut enum_declarations = HashMap::default();
        for e in enums {
            validate_parameters(&e.name, &e.type_params, &e.at)?;
            enum_declarations.insert(e.name.clone(), e.template());
        }
        let mut class_declarations = HashMap::default();
        for c in classes {
            validate_parameters(&c.name, &c.type_params, &c.at)?;
            class_declarations.insert(c.name.clone(), c.template());
        }
        let data = DataTypes {
            enums: Arc::new(enum_declarations),
            classes: Arc::new(class_declarations),
            has_coercions: classes.iter().any(|c| c.coerce),
            static_storage: classes.iter().any(|c| {
                c.storage.is_some()
                    && c.fields
                        .first()
                        .is_some_and(|(_, ty)| ty.name.as_deref() == Some(SLOTS_TYPE))
            }),
            operator_hooks: Arc::new(
                classes
                    .iter()
                    .flat_map(|c| &c.methods)
                    .chain(enums.iter().flat_map(|e| &e.methods))
                    .filter(|f| operators::overloadable(&f.name))
                    .map(|f| f.name.clone())
                    .collect(),
            ),
            ..DataTypes::default()
        };
        data.deferred.set(true);
        Ok(Self {
            entry_file: None,
            named: HashMap::default(),
            constants: Arc::default(),
            constant_types: consts::Types::default(),
            protocols: Arc::default(),
            resolving_protocols: Rc::default(),
            dimensions: Rc::default(),
            dimension_names: Arc::default(),
            data: Rc::new(data),
        })
    }

    pub(super) fn instantiate(&self, application: &TypeRef) -> Result<Ty> {
        let name = application.name.as_ref().unwrap();
        let params = if let Some(e) = self.data.enums.get(name) {
            &e.type_params
        } else {
            &self.data.classes[name].type_params
        };
        if application.args.len() != params.len() {
            return Err(application.at.error(format!(
                "generic type `{name}` requires {} type arguments",
                params.len()
            )));
        }
        let actual =
            value_generics::resolve_arguments(params, &application.args, self, &application.at)?;
        for ((arg, written), (_, bound)) in actual.iter().zip(&application.args).zip(params) {
            if bound.as_ref().is_some_and(dimensions::bound) {
                continue;
            }
            if let Some(ty) = arg.as_type()
                && let Some(barrier) = ty.storage_barrier()
            {
                return Err(written.at.error(barrier.message("generic data")));
            }
        }
        if let Some(domain) = crate::op::IntegerDomain::named(name)
            && domain != crate::op::IntegerDomain::NonZero
            && let [Argument::Type(element)] = actual.as_slice()
            && !matches!(element, Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64)
        {
            let mut message = format!("`{name}` requires a signed integer type");
            if matches!(element, Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64) {
                let suggestion = if domain == crate::op::IntegerDomain::Positive {
                    format!("NonZero[{element}]")
                } else {
                    element.to_string()
                };
                message.push_str(&format!("; for `{element}`, use `{suggestion}`"));
            }
            return Err(application.at.error(message));
        }
        // Alias discovery can resolve storage before its class definition is
        // finalized. The declaration identifies a builtin domain at this phase;
        // its own instantiation validates the integer argument.
        if name == "Quantity"
            && !actual[0].as_type().is_some_and(Ty::is_numeric)
            && !self
                .data
                .origin_class(actual[0].as_type().unwrap())
                .is_some_and(|(declaration, _)| {
                    crate::op::IntegerDomain::named(&declaration.name).is_some()
                })
        {
            return Err(application.at.error("Quantity storage must be an integer, float, or integer domain; put the domain inside Quantity"));
        }
        if name == "Bounded"
            && !self.data.shapes_only
            && let [Argument::Type(t), Argument::Value(lo), Argument::Value(hi)] = actual.as_slice()
        {
            if !t.is_int() {
                return Err(application.at.error("Bounded requires an integer type"));
            }
            if lo.value > hi.value {
                return Err(application
                    .at
                    .error("Bounded lower bound must not exceed its upper bound"));
            }
        }
        let key = (name.clone(), actual.clone());
        if let Some(ty) = self.data.instances.borrow().get(&key) {
            return Ok(ty.clone());
        }
        // Placeholder instances do not count against the program's limits.
        // As for generic functions (issue #430), the definition depth below
        // bounds expansion, the per-declaration count bounds branching, and
        // the total is a resource budget.
        let counted = !actual.is_empty() && !self.data.shapes_only;
        if counted {
            let count = self
                .data
                .declaration_instances
                .borrow()
                .get(name)
                .copied()
                .unwrap_or(0);
            if count >= MAX_DECLARATION_INSTANCES {
                return Err(self.expansion().unwrap_or_else(|| {
                    application.at.error(format!(
                        "generic data specialization limit of {MAX_DECLARATION_INSTANCES} instances of `{name}` exceeded; check for expanding recursion"
                    ))
                }));
            }
            if self.data.generic_instances.get() >= MAX_DATA_INSTANCES {
                return Err(self.expansion().unwrap_or_else(|| {
                    application.at.error(format!(
                        "total generic data specialization budget of {MAX_DATA_INSTANCES} exceeded"
                    ))
                }));
            }
        }
        if self.data.depth.get() >= 64 {
            return Err(self.expansion().unwrap_or_else(|| {
                application.at.error("recursive generic data type or type nesting exceeds the implementation limit of 64")
            }));
        }
        let concrete_name = instance_name(name, &actual, Argument::identity_name);
        if concrete_name.len() > crate::op::MAX_IDENTITY_NAME_LEN {
            return Err(application
                .at
                .error("concrete type name exceeds the implementation limit"));
        }
        let display_name = instance_name(name, &actual, ToString::to_string);
        let ty = if self.data.enums.contains_key(name) {
            Ty::Enum(
                self.data
                    .definitions
                    .enumeration(&concrete_name)
                    .with_display_name(display_name),
            )
        } else {
            Ty::Class(
                self.data
                    .definitions
                    .class(&concrete_name)
                    .with_display_name(display_name),
            )
        };
        self.data
            .arguments
            .borrow_mut()
            .insert(concrete_name.clone(), key.clone());
        self.data.instances.borrow_mut().insert(key, ty.clone());
        if counted {
            self.data
                .generic_instances
                .set(self.data.generic_instances.get() + 1);
            *self
                .data
                .declaration_instances
                .borrow_mut()
                .entry(name.clone())
                .or_default() += 1;
        }
        self.data
            .named
            .borrow_mut()
            .insert(concrete_name, ty.clone());
        let parameters: Arc<[(Arc<str>, Ty)]> = params
            .iter()
            .map(|(parameter, _)| Arc::from(parameter.as_str()))
            .zip(actual.iter())
            .filter_map(|(n, a)| a.as_type().cloned().map(|t| (n, t)))
            .collect();
        let instance: Arc<str> = ty.to_string().into();
        let required = Arc::new(match &*self.data.requiring.borrow() {
            Some(Requiring::Instance(outer)) => Instantiation {
                instance,
                parameters,
                ..(**outer).clone()
            },
            Some(Requiring::Use(at)) => Instantiation {
                at: at.position(),
                requested: instance.clone(),
                instance,
                parameters,
                unused_method: None,
            },
            None => Instantiation {
                at: application.at.position(),
                requested: instance.clone(),
                instance,
                parameters,
                unused_method: None,
            },
        });
        self.data
            .pending_types
            .borrow_mut()
            .push_back(DefinitionJob {
                name: name.clone(),
                actual,
                at: application.at.clone(),
                written: application.args.iter().map(|t| t.at.clone()).collect(),
                depth: self.data.depth.get() + 1,
                requirer: self.data.requirer.borrow().clone(),
                required,
            });
        if !self.data.deferred.get() {
            self.finish_types()?;
        }
        Ok(ty)
    }

    /// Explains a specialization limit reached by endless expansion: one
    /// declaration required again and again with growing type arguments.
    /// Finite nesting that is merely deep keeps the limit's own message.
    fn expansion(&self) -> Option<Box<dyn std::error::Error>> {
        let mut chain = Vec::new();
        let mut link = self.data.requirer.borrow().clone();
        while let Some(requirer) = link {
            link = requirer.parent.clone();
            chain.push(requirer);
        }
        chain.reverse();
        chain.iter().find_map(|first| {
            let instances: Vec<&Arc<Requirer>> = chain
                .iter()
                .filter(|r| r.declaration == first.declaration)
                .take(3)
                .collect();
            let [a, b, c] = instances[..] else {
                return None;
            };
            let (x, y, z) = (&a.instance, &b.instance, &c.instance);
            (x.len() < y.len() && y.len() < z.len()).then(|| {
                b.at.error(format!(
                    "generic type `{}` expands without end: `{x}` requires `{y}`, which requires `{z}`; a recursive use must not grow its type arguments",
                    first.declaration
                ))
            })
        })
    }

    pub(super) fn finish_types(&self) -> Result<()> {
        self.data.deferred.set(true);
        let attributed = self.data.requiring.borrow().clone();
        let pending_len = self.data.pending.borrow().len();
        let pending_enums_len = self.data.pending_enums.borrow().len();
        // Instances defined by earlier calls were checked then, and their
        // layouts cannot change: rechecking every instance made checking
        // quadratic in the number of instances (issue #430).
        let mut defined = Vec::new();
        let result = (|| {
            loop {
                let next = self.data.pending_types.borrow_mut().pop_front();
                let Some(DefinitionJob {
                    name,
                    actual,
                    at,
                    written,
                    depth,
                    requirer,
                    required,
                }) = next
                else {
                    break;
                };
                self.data.depth.set(depth);
                // Instances named by this one's fields and methods have the same cause.
                *self.data.requiring.borrow_mut() = Some(Requiring::Instance(required.clone()));
                let ty = self.data.instances.borrow()[&(name.clone(), actual.clone())].clone();
                defined.push((name.clone(), ty.clone(), actual.clone()));
                let concrete_name = ty.identity_name();
                // Diagnostics show the display name, not the linking identity.
                *self.data.requirer.borrow_mut() = Some(Arc::new(Requirer {
                    declaration: name.clone(),
                    instance: ty.to_string(),
                    at: at.clone(),
                    parent: requirer,
                }));
                let params = if let Some(e) = self.data.enums.get(&name) {
                    &e.type_params
                } else {
                    &self.data.classes[&name].type_params
                };
                let substitutions = params
                    .iter()
                    .map(|(n, _)| n.clone())
                    .zip(actual.iter().map(|t| t.reference(&at)))
                    .collect();
                // `instantiate` checked the arguments, perhaps before their
                // classes were defined. The queue defines arguments first.
                for ((argument, written), (_, bound)) in actual.iter().zip(&written).zip(params) {
                    if !bound.as_ref().is_some_and(dimensions::bound)
                        && let Some(barrier) = argument.as_type().and_then(Ty::storage_barrier)
                    {
                        return Err(written.error(barrier.message("generic data")));
                    }
                }
                // Resolve constraints after aliases and nominal identities exist.
                // Nested applications join this bounded work queue instead of
                // recursively rechecking their own declaration's constraints.
                if !self.data.shapes_only {
                    for ((_, bound), argument) in params.iter().zip(&actual) {
                        let Some(ty) = argument.as_type() else {
                            continue;
                        };
                        if let Some(bound) = bound {
                            if generics::callable_bound(bound) {
                                generics::check_callable_bound(
                                    bound,
                                    ty,
                                    &substitutions,
                                    self,
                                    &at,
                                )?;
                            } else if generics::builtin_bound(bound).is_some() {
                                let check = PendingBound {
                                    bound: bound.clone(),
                                    argument: ty.clone(),
                                    at: at.clone(),
                                    required: Arc::clone(&required),
                                };
                                // An unfinished type can fail a bound it
                                // satisfies, or pass one it does not.
                                if generics::reads_definition(bound) && !ty.facts().complete {
                                    self.data.pending_bounds.borrow_mut().push(check);
                                } else {
                                    check.validate(self)?;
                                }
                            }
                        }
                    }
                }
                let result: Result<(Ty, Option<classes::ClassDecl>)> = (|| {
                    // A concrete declaration has nothing to substitute, so it
                    // is resolved in place rather than copied.
                    if actual.is_empty() {
                        return Ok((
                            match self.data.enums.get(&name) {
                                Some(declaration) => {
                                    if !self.data.shapes_only {
                                        consts::eval_assertions(&declaration.asserts, self, None)?;
                                    }
                                    self.resolve_enum(declaration)?
                                }
                                None => {
                                    let declaration = &self.data.classes[&name];
                                    if !self.data.shapes_only {
                                        consts::eval_assertions(&declaration.asserts, self, None)?;
                                    }
                                    declaration.resolve(self)?
                                }
                            },
                            None,
                        ));
                    }
                    if let Some(template) = self.data.enums.get(&name) {
                        let mut declaration = template.clone();
                        declaration.name = concrete_name.clone();
                        declaration.type_params.clear();
                        for assertion in &mut declaration.asserts {
                            generics::substitute_expr(&mut assertion.condition, &substitutions)?;
                            if let Some(message) = &mut assertion.message {
                                generics::substitute_expr(message, &substitutions)?;
                            }
                        }
                        if !self.data.shapes_only {
                            consts::eval_assertions(&declaration.asserts, self, Some(&required))?;
                        }
                        declaration.asserts.clear();
                        for (_, fields) in &mut declaration.variants {
                            for field in fields {
                                generics::substitute(field, &substitutions)?;
                            }
                        }
                        for method in &mut declaration.methods {
                            substitute_method(method, &substitutions)?;
                        }
                        let resolved = self.resolve_enum(&declaration)?;
                        self.data
                            .required
                            .borrow_mut()
                            .insert(concrete_name.clone(), Arc::clone(&required));
                        self.data.pending_enums.borrow_mut().push(declaration);
                        Ok((resolved, None))
                    } else {
                        let mut declaration = self.data.classes[&name].clone();
                        declaration.name = concrete_name.clone();
                        declaration.type_params.clear();
                        for assertion in &mut declaration.asserts {
                            generics::substitute_expr(&mut assertion.condition, &substitutions)?;
                            if let Some(message) = &mut assertion.message {
                                generics::substitute_expr(message, &substitutions)?;
                            }
                        }
                        if !self.data.shapes_only {
                            consts::eval_assertions(&declaration.asserts, self, Some(&required))?;
                        }
                        declaration.asserts.clear();
                        for (_, field) in &mut declaration.fields {
                            generics::substitute(field, &substitutions)?;
                        }
                        for method in &mut declaration.methods {
                            substitute_method(method, &substitutions)?;
                        }
                        Ok((declaration.resolve(self)?, Some(declaration)))
                    }
                })();
                let (definition, class) =
                    result.map_err(|error| attribute_std(&required, error))?;
                match (&ty, definition) {
                    (Ty::Class(t), Ty::Class(value)) => {
                        let mut definition = (*value.get()).clone();
                        if name == "Quantity"
                            && let [_, Argument::Type(Ty::Dimension(dimension))] = actual.as_slice()
                        {
                            definition.quantity = Some(dimension.clone());
                        }
                        if name == "Bounded"
                            && let [_, Argument::Value(lo), Argument::Value(hi)] = actual.as_slice()
                        {
                            definition.bounds = Some((lo.value, hi.value));
                        }
                        t.define(definition);
                    }
                    (Ty::Enum(t), Ty::Enum(value)) => t.define((*value.get()).clone()),
                    _ => unreachable!(),
                }
                if let Some(class) = class.filter(|_| !params.is_empty()) {
                    self.data
                        .required
                        .borrow_mut()
                        .insert(class.name.clone(), required);
                    self.data.pending.borrow_mut().push(class);
                }
            }
            let declared_at = |name: &str| {
                self.data
                    .enums
                    .get(name)
                    .map(|d| &d.at)
                    .unwrap_or_else(|| &self.data.classes[name].at)
            };
            for (name, ty, _) in &defined {
                let at = || declared_at(name);
                if ty.facts().infinite {
                    return Err(at().error(format!(
                        "`{ty}` contains itself and would have infinite size; store the recursive field in a `Box`, list, set, or dict"
                    )));
                }
                if ty.layout_depth() > 64 {
                    return Err(at().error("type nesting exceeds the implementation limit of 64"));
                }
            }
            // An infinite type is reported above for its size, the real error,
            // not for the bound it also fails. The checks below come later
            // because a broken bound can cause the errors they would report
            // inside the generic declaration.
            for bound in std::mem::take(&mut *self.data.pending_bounds.borrow_mut()) {
                bound.validate(self)?;
            }
            for (row, at) in std::mem::take(&mut *self.data.pending_clists.borrow_mut()) {
                super::clists::check_row(&row, &at)?;
            }
            // An alias obeys the rules of the type it names. Resolving its
            // target again applies them all, now that the definitions they
            // read exist. Infinite types are excluded above because laying
            // out an array of one would not end. The checks below come later
            // so that an invalid type argument is reported at the alias, not
            // in the generic declaration.
            *self.data.requiring.borrow_mut() = None;
            for target in std::mem::take(&mut *self.data.pending_aliases.borrow_mut()) {
                target.resolve(self)?;
            }
            // A type formed before a view class was defined, such as the
            // anonymous sum `View | i64` or a `Callable` signature, does not
            // show the view to `storage_barrier`. Members follow the aliases
            // so that a member of an invalid alias blames the alias.
            for member in std::mem::take(&mut *self.data.pending_members.borrow_mut()) {
                member.validate(self)?;
            }
            debug_assert!(self.data.pending_types.borrow().is_empty());
            for (name, ty, actual) in &defined {
                let at = || declared_at(name);
                if let Ty::Class(class) = ty {
                    self.check_copy_class(class, &self.data.classes[name], actual)?;
                }
                if let Ty::Enum(enumeration) = ty
                    && self.data.enums[name].copy.is_some()
                    && actual.is_empty()
                {
                    for variant in &enumeration.get().variants {
                        for (index, field) in variant.fields.iter().enumerate() {
                            if field.affine() {
                                return Err(at().error(format!(
                                    "`@copy` enum `{ty}` cannot have payload {} of variant `{}` of type `{field}`, which moves; every payload of a `@copy` enum must copy",
                                    index + 1, variant.name
                                )));
                            }
                        }
                    }
                }
            }
            for (array, at) in std::mem::take(&mut *self.data.pending_arrays.borrow_mut()) {
                let (Ty::Array(element, _) | Ty::Slots(element, _)) = &array else {
                    unreachable!()
                };
                if let Some(barrier) = element.storage_barrier() {
                    return Err(at.error(barrier.message(if matches!(array, Ty::Slots(..)) {
                        "static collections"
                    } else {
                        "arrays"
                    })));
                }
                crate::generator::layout(&array, &mut vec![])
                    .map_err(|message| at.error(message))?;
            }
            for signature in std::mem::take(&mut *self.data.pending_signatures.borrow_mut()) {
                signature.validate()?;
            }
            for key in std::mem::take(&mut *self.data.pending_keys.borrow_mut()) {
                key.validate()?;
            }
            Ok(())
        })();
        if result.is_err() {
            // Roll back every nominal created in this failed batch (including
            // outer types whose fields referenced a failing inner type) so
            // editor recovery never observes a cached handle with an
            // unfinalized dependency.
            let mut instances = self.data.instances.borrow_mut();
            let mut named = self.data.named.borrow_mut();
            let mut arguments = self.data.arguments.borrow_mut();
            let mut required = self.data.required.borrow_mut();
            let mut forget = |name: String, actual: Vec<Argument>, ty: Option<Ty>| {
                let key = (name, actual);
                let Some(ty) = ty.or_else(|| instances.get(&key).cloned()) else {
                    return;
                };
                let concrete = ty.identity_name();
                instances.remove(&key);
                named.remove(&concrete);
                arguments.remove(&concrete);
                required.remove(&concrete);
            };
            for (name, ty, actual) in defined {
                forget(name, actual, Some(ty));
            }
            for job in self.data.pending_types.borrow_mut().drain(..) {
                forget(job.name, job.actual, None);
            }
            self.data.pending.borrow_mut().truncate(pending_len);
            self.data
                .pending_enums
                .borrow_mut()
                .truncate(pending_enums_len);
            self.data.pending_clists.borrow_mut().clear();
            self.data.pending_arrays.borrow_mut().clear();
            self.data.pending_signatures.borrow_mut().clear();
            self.data.pending_keys.borrow_mut().clear();
            self.data.pending_bounds.borrow_mut().clear();
            self.data.pending_aliases.borrow_mut().clear();
            self.data.pending_members.borrow_mut().clear();
        }
        self.data.deferred.set(false);
        self.data.depth.set(0);
        *self.data.requirer.borrow_mut() = None;
        *self.data.requiring.borrow_mut() = attributed;
        result
    }

    /// Requires `key` to satisfy `KeyType`, now or, when it reaches a type that
    /// this batch has yet to define, at the end of `finish_types`.
    pub(super) fn check_key(&self, key: &Ty, rule: &'static str, at: &Token) -> Result<()> {
        if key.hashable() {
            return Ok(());
        }
        if self.data.deferred.get() && !key.facts().complete {
            self.data.pending_keys.borrow_mut().push(PendingKey {
                key: key.clone(),
                rule,
                at: at.clone(),
                required: self.data.required_instance(),
            });
            return Ok(());
        }
        Err(at.error(key.key_type_error(rule)))
    }

    pub(super) fn check_array_layout(&self, array: &Ty, at: &Token) -> Result<()> {
        let (Ty::Array(element, _) | Ty::Slots(element, _)) = array else {
            unreachable!()
        };
        if let Some(barrier) = element.storage_barrier() {
            return Err(at.error(barrier.message(if matches!(array, Ty::Slots(..)) {
                "static collections"
            } else {
                "arrays"
            })));
        }
        if self.data.shapes_only {
            return Ok(());
        }
        if !element.facts().complete {
            self.data
                .pending_arrays
                .borrow_mut()
                .push((array.clone(), at.clone()));
        } else {
            crate::generator::layout(array, &mut vec![]).map_err(|message| at.error(message))?;
        }
        Ok(())
    }

    pub(super) fn clist_type(&self, row: Ty, at: &Token) -> Result<Ty> {
        if !self.data.shapes_only {
            if matches!(&row, Ty::Class(class) if class.try_get().is_none()) {
                self.data
                    .pending_clists
                    .borrow_mut()
                    .push((row.clone(), at.clone()));
            } else {
                super::clists::check_row(&row, at)?;
            }
        }
        Ok(Ty::Clist(Ty::arc(row)))
    }

    /// The type of a member of the class or enum being defined. A barrier that
    /// depends on definitions is left to `finish_types`, which checks every
    /// member again.
    pub(super) fn resolve_member(&self, written: &TypeRef, member: Member) -> Result<Ty> {
        let ty = written.resolve(self)?.unwrap_or(Ty::Unit);
        let borrowed_field =
            matches!(member, Member::Field) && matches!(ty, Ty::Ref(..) | Ty::View(..));
        if !borrowed_field
            && ty.storage_barrier().is_some_and(|b| !b.needs_definitions())
            && let Some(message) = member.rejects(&ty)
        {
            return Err(written.at.error(message));
        }
        self.data.pending_members.borrow_mut().push(PendingMember {
            written: written.clone(),
            member,
            required: self.data.required_instance(),
        });
        Ok(ty)
    }

    fn resolve_enum(&self, declaration: &enums::EnumDecl) -> Result<Ty> {
        let variants = declaration
            .variants
            .iter()
            .map(|(name, fields)| {
                let fields = fields
                    .iter()
                    .map(|t| self.resolve_member(t, Member::Payload))
                    .collect::<Result<Vec<_>>>()?;
                Ok(crate::sum::Variant {
                    name: name.clone(),
                    fields,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let depth = 1 + variants
            .iter()
            .flat_map(|v| &v.fields)
            .map(Ty::layout_depth)
            .max()
            .unwrap_or(0);
        if depth > 64 {
            return Err(declaration
                .at
                .error("type nesting exceeds the implementation limit of 64"));
        }
        Ok(Ty::Enum(crate::nominal::Nominal::new(
            crate::sum::EnumType {
                copy: declaration.copy.is_some(),
                name: declaration.name.clone(),
                facts: std::sync::OnceLock::new(),
                variants,
                restricted_storage: false,
                redacted: declaration.redacted,
                compare: crate::ordering::hook(
                    &declaration.name,
                    declaration.methods.iter().map(|f| &*f.name),
                    false,
                )
                .map_err(|message| declaration.at.error(message))?,
                managed: true,
                inline_range: false,
                payload_bytes: std::sync::OnceLock::new(),
                by_name: std::sync::OnceLock::new(),
                storage: std::sync::OnceLock::new(),
                managed_fields: std::sync::OnceLock::new(),
            },
        )))
    }
}

/// Formats `name[arg, ...]`, or `name` alone for a non-generic type. Callers pick
/// the mapper: `Ty::identity_name` for the identity key, `Display` for messages.
fn instance_name(name: &str, args: &[Argument], f: impl Fn(&Argument) -> String) -> String {
    if args.is_empty() {
        return name.to_string();
    }
    let args = args.iter().map(f).collect::<Vec<_>>().join(", ");
    format!("{name}[{args}]")
}

/// Written Result[(), E] can retain E directly. A parameter that determines
/// the whole output or its success shape must wait for concrete class arguments,
/// including when a named/default wrapper copies the factory's output pattern.
fn deferred_constructor_output(output: &TypeRef, parameters: &[(String, Option<TypeRef>)]) -> bool {
    fn dependent(ty: &TypeRef, parameters: &[(String, Option<TypeRef>)]) -> bool {
        ty.concrete.is_none()
            && (parameters
                .iter()
                .any(|(name, _)| ty.name.as_ref() == Some(name))
                || ty.args.iter().any(|arg| dependent(arg, parameters)))
    }
    dependent(output, parameters)
        && !(output.name.as_deref() == Some("Result")
            && output.args.len() == 2
            && !dependent(&output.args[0], parameters))
}

fn substitute_method(method: &mut Function, substitutions: &generics::Substitution) -> Result<()> {
    for bound in method
        .type_params
        .iter_mut()
        .filter_map(|(_, b)| b.as_mut())
    {
        generics::substitute(bound, substitutions)?;
    }
    for (_, ty) in &mut method.inputs {
        generics::substitute(ty, substitutions)?;
    }
    generics::substitute(&mut method.output, substitutions)?;
    for default in method.defaults.iter_mut().flatten() {
        generics::substitute_expr(default, substitutions)?;
    }
    for assertion in &mut method.asserts {
        generics::substitute_expr(&mut assertion.condition, substitutions)?;
        if let Some(message) = &mut assertion.message {
            generics::substitute_expr(message, substitutions)?;
        }
    }
    generics::substitute_block(&mut method.body, substitutions)
}

fn validate_parameters(name: &str, params: &[(String, Option<TypeRef>)], at: &Token) -> Result<()> {
    if params
        .iter()
        .any(|(n, _)| n == name.rsplit('.').next().unwrap())
    {
        return Err(at.error("a data parameter cannot shadow its declaration name"));
    }
    value_generics::validate_parameters(params)?;
    for bound in params
        .iter()
        .filter_map(|(_, b)| b.as_ref())
        .filter(|b| !b.value_parameter())
    {
        if !(generics::builtin_bound(bound).is_some() && bound.args.is_empty()
            || generics::callable_bound(bound))
        {
            return Err(bound.at.error(
                "generic data constraints currently require IntType, FloatType, CopyType, KeyType, ZeroTest, Dimension, Callable, or OnceCallable",
            ));
        }
    }
    Ok(())
}

impl generics::Engine {
    #[cfg_attr(feature = "profile", hotpath::measure(label = "generics::expand_data"))]
    pub(super) fn expand_data(
        &mut self,
        aliases: &TypeAliases,
        table: &mut functions::Functions,
    ) -> Result<Vec<Function>> {
        let pending = std::mem::take(&mut *aliases.data.pending.borrow_mut());
        let mut functions = Vec::new();
        let pending_enums = std::mem::take(&mut *aliases.data.pending_enums.borrow_mut());
        for declaration in pending_enums {
            let required = aliases
                .data
                .required
                .borrow()
                .get(&declaration.name)
                .cloned();
            let methods = enums::expand(vec![declaration], aliases)?;
            if let Some(required) = required {
                for method in &methods {
                    self.required
                        .insert(table.intern(&method.name), required.clone());
                }
            }
            functions.extend(methods);
        }
        for class in pending {
            let required = aliases.data.required.borrow().get(&class.name).cloned();
            let methods = classes::expand(vec![class], aliases)?;
            if let Some(required) = required {
                for method in &methods {
                    self.required
                        .insert(table.intern(&method.name), required.clone());
                }
            }
            functions.extend(methods);
        }
        for f in &functions {
            if !f.type_params.is_empty() {
                self.validate_template(f, aliases)?;
                self.record_defaults(f);
                self.templates.insert(f.name.clone(), Arc::new(f.clone()));
                self.specializable += 1;
                continue;
            }
            let signature = protocols::signature(f, aliases)?;
            if crate::record::is_method(&f.name) {
                self.methods.insert(f.name.clone(), signature.clone());
            }
            let conditional = f.name.ends_with(".format")
                && signature.0.first().is_some_and(|receiver| {
                    matches!(receiver, Ty::Ref(owner, false)
                        if aliases.data.report_context(owner, &self.standard_sources).is_some())
                });
            if conditional {
                self.defer_reporting_method(f.clone(), table);
            } else if f.name.ends_with(".__del__") || f.name.ends_with(".__cmp__") {
                // Constructing an instance arms its destructor, and runtime
                // code can compare one, so a body that the type arguments do
                // not support is rejected with the type.
                self.declare(f.clone(), table);
            } else {
                let (owner, method) = crate::record::method_display(&f.name)
                    .rsplit_once('.')
                    .expect("a data method is named by its owner");
                let display = match aliases.data.lookup(owner) {
                    Some(owner) => format!("{owner}.{method}").into(),
                    None => crate::record::method_display(&f.name).into(),
                };
                self.defer_method(f.clone(), &signature, display, table);
            }
        }
        Ok(functions
            .into_iter()
            .filter(|f| f.type_params.is_empty())
            .collect())
    }
}
impl Lower<'_> {
    pub(super) fn sync_data(&mut self) -> Result<()> {
        loop {
            let functions = self.generics.expand_data(self.aliases, self.sigs)?;
            if functions.is_empty() {
                break;
            }
            for f in functions {
                register_signature(&f, self.aliases, self.sigs)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_data_method_calls_share_native_specializations() {
        let mut source = String::from(
            "class Cell[T]:\n    value: T\n    def keep[U](self, value: U) -> U:\n        value\ntype Byte = u8\ntype ByteCell = Cell[Byte]\ndef main() -> ():\n    cell = ByteCell(7)\n",
        );
        for _ in 0..100 {
            source.push_str("    cell.keep(1u8)\n    cell.keep[u8](1)\n    cell.keep[Byte](1)\n");
        }
        source.push_str("    pass\n");
        let start = std::time::Instant::now();
        let program = compile(&source, &mut Heap::default()).unwrap();
        let names: Vec<_> = program
            .ops
            .iter()
            .filter_map(|op| {
                if let Op::DefineFn(name, _) = op {
                    Some(name.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            names
                .iter()
                .filter(|name| name.starts_with("__plenty_generic_"))
                .count(),
            1
        );
        assert_eq!(
            names
                .iter()
                .filter(|name| **name == "__plenty_class_Cell[u8].new")
                .count(),
            1
        );
        eprintln!(
            "300 generic method calls: {} native functions, frontend {:?}",
            names.len(),
            start.elapsed()
        );
    }
}
