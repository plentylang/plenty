use super::*;
use crate::sum::EnumOp;

#[derive(Clone)]
pub(super) struct EnumDecl {
    pub(super) at: Token,
    pub(super) copy: Option<Token>,
    pub(super) name: String,
    pub(super) type_params: Vec<(String, Option<TypeRef>)>,
    pub(super) asserts: Vec<StaticAssert>,
    pub(super) variants: Vec<(String, Vec<TypeRef>)>,
    /// `@serial.name` wire names, by index into `variants`.
    pub(super) wire_names: Vec<(usize, annotations::WireName)>,
    pub(super) methods: Vec<Function>,
    pub(super) public_members: HashSet<String>,
    /// Declared `@redacted`: automatic formatting writes `Name(@redacted)`.
    pub(super) redacted: bool,
}
impl EnumDecl {
    pub(super) fn template(&self) -> Self {
        if !self.type_params.is_empty() {
            return self.clone();
        }
        Self {
            at: self.at.clone(),
            copy: self.copy.clone(),
            name: self.name.clone(),
            type_params: Vec::new(),
            asserts: self.asserts.clone(),
            variants: self.variants.clone(),
            wire_names: self.wire_names.clone(),
            methods: self.methods.iter().map(classes::header).collect(),
            public_members: self.public_members.clone(),
            redacted: self.redacted,
        }
    }
}
#[derive(Clone)]
pub(super) struct Case {
    pub(super) implicit_loop_exit: bool,
    pub(super) at: Token,
    pub(super) pattern: patterns::Pat,
    pub(super) body: Vec<Stmt>,
}

impl Parser {
    pub(super) fn enum_decl(&mut self) -> Result<EnumDecl> {
        let at = self.take();
        let name = self.name()?;
        let type_params = self.type_parameters()?;
        self.expect(":")?;
        self.kind(Kind::Newline, "a newline after `:`")?;
        self.kind(Kind::Indent, "an indented enum declaration")?;
        let mut asserts = Vec::new();
        let mut variants = Vec::new();
        let mut wire_names = Vec::new();
        let mut methods = Vec::new();
        let mut public_members = HashSet::default();
        let mut declared = HashSet::default();
        while !matches!(self.peek().kind, Kind::Dedent | Kind::Eof) {
            if self.peek().is("assert") {
                let assert_at = self.peek();
                let attached_call = self.token(self.pos + 1).is_some_and(|t| {
                    t.is("(") && t.line == assert_at.line && t.column == assert_at.column + 6
                });
                let bare_name = self
                    .token(self.pos + 1)
                    .is_some_and(|t| t.kind == Kind::Newline);
                if !bare_name && !attached_call {
                    if variants.is_empty() && methods.is_empty() {
                        asserts.push(self.static_assert_clause()?);
                        continue;
                    }
                    return Err(assert_at.error(
                        "static assertions must appear at the start of an enum body, before variants and methods",
                    ));
                }
            }
            let wire = self.wire_name()?;
            self.misplaced_annotations("enum members")?;
            let public = self.eat("pub");
            if public && self.peek().is("assert") {
                let assert_at = self.peek();
                let next = self.token(self.pos + 1);
                let variant_form = next.is_some_and(|t| {
                    t.kind == Kind::Newline
                        || (t.is("(")
                            && t.line == assert_at.line
                            && t.column == assert_at.column + 6)
                });
                if !variant_form {
                    return Err(assert_at.error("static assertions cannot be pub"));
                }
            }
            if let Some(wire) = wire {
                wire_names.push((variants.len(), wire));
            }
            if self.peek().is("def") {
                let mut f = self.function_in(Some(&name))?;
                if matches!(
                    f.name.as_str(),
                    "__init__" | "__del__" | "__new__" | "new" | "self"
                ) {
                    return Err(f.at.error(format!(
                        "reserved enum method `{}`; enums do not support lifecycle hooks",
                        f.name
                    )));
                }
                if matches!(f.name.as_str(), "__enter__" | "__exit__") {
                    return Err(f.at.error(format!(
                        "reserved enum method `{}`; `with` requires a class, so enums cannot be context managers",
                        f.name
                    )));
                }
                operators::name_overload(&mut f, &methods);
                if !declared.insert(f.name.clone()) {
                    return Err(f.at.error(format!("duplicate enum member `{}`", f.name)));
                }
                if f.type_params
                    .iter()
                    .any(|(n, _)| type_params.iter().any(|(owner, _)| owner == n))
                {
                    return Err(f
                        .at
                        .error("method type parameters cannot shadow enum type parameters"));
                }
                if let Some((_, receiver)) = f.inputs.first_mut() {
                    let owner = classes::receiver_owner_mut(receiver);
                    if owner.name.as_ref() == Some(&name) && owner.args.is_empty() {
                        owner.args = type_params
                            .iter()
                            .map(|(n, _)| TypeRef {
                                concrete: None,
                                metadata: None,
                                at: at.clone(),
                                name: Some(n.clone()),
                                args: vec![],
                            })
                            .collect();
                    }
                }
                if public {
                    public_members.insert(f.name.clone());
                }
                methods.push(f);
                continue;
            }
            if public {
                return Err(self.peek().error("enum variants inherit the enum's visibility; pub requires a method declaration"));
            }
            let variant_at = self.peek().clone();
            let variant = self.name()?;
            if !declared.insert(variant.clone()) {
                return Err(self.peek().error(format!("duplicate variant `{variant}`")));
            }
            let mut fields = Vec::new();
            if self.eat("(") {
                while !self.eat(")") {
                    fields.push(self.ty()?);
                    if self.eat(")") {
                        break;
                    }
                    self.expect(",")?;
                }
                if fields.is_empty() {
                    return Err(variant_at.error("declare a nullary variant without parentheses"));
                }
            }
            self.kind(Kind::Newline, "the end of the variant declaration")?;
            variants.push((variant, fields));
        }
        self.kind(Kind::Dedent, "the end of the enum declaration")?;
        if variants.is_empty() {
            return Err(at.error("an enum needs at least one variant"));
        }
        Ok(EnumDecl {
            at,
            copy: None,
            name,
            type_params,
            asserts,
            variants,
            wire_names,
            methods,
            public_members,
            redacted: false,
        })
    }

    pub(super) fn match_statement(&mut self) -> Result<Stmt> {
        let (at, value, cases) = self.match_block()?;
        Ok(Stmt {
            at,
            kind: Statement::Match { value, cases },
        })
    }

    /// Reuse match's ownership and cleanup rules on each trip through the loop.
    pub(super) fn while_pattern(&mut self, at: &Token) -> Result<(Expr, Vec<Stmt>)> {
        let pattern = self.pattern(0)?;
        self.expect("=")?;
        let value = self.expr(0)?;
        let cases = vec![
            Case {
                at: pattern.at.clone(),
                pattern,
                body: self.suite()?,
                implicit_loop_exit: false,
            },
            Case {
                at: at.clone(),
                pattern: patterns::Pat {
                    at: at.clone(),
                    kind: patterns::PatKind::Wildcard,
                },
                body: vec![Stmt {
                    at: at.clone(),
                    kind: Statement::Break,
                }],
                implicit_loop_exit: true,
            },
        ];
        Ok((
            Expr {
                at: at.clone(),
                kind: Expression::Bool(true),
            },
            vec![Stmt {
                at: at.clone(),
                kind: Statement::Match { value, cases },
            }],
        ))
    }

    /// `match value:` and its cases, as a statement or as a statement's value.
    pub(super) fn match_block(&mut self) -> Result<(Token, Expr, Vec<Case>)> {
        let at = self.take();
        let value = self.expr(0)?;
        self.expect(":")?;
        self.kind(Kind::Newline, "a newline after `:`")?;
        self.kind(Kind::Indent, "indented case arms")?;
        let mut cases = Vec::new();
        while self.peek().is("case") {
            let at = self.take();
            let pattern = self.pattern(0)?;
            if self.peek().is("if") {
                return Err(self.peek().error("case guards are not supported; match the member and test its payload inside the arm"));
            }
            let body = self.suite()?;
            cases.push(Case {
                at,
                pattern,
                body,
                implicit_loop_exit: false,
            });
        }
        self.kind(Kind::Dedent, "the end of the match cases")?;
        if cases.is_empty() {
            return Err(at.error("match requires case arms"));
        }
        Ok((at, value, cases))
    }
}

/// Methods use the same statically resolved symbols and receiver rules as
/// class methods; enum layout and variant destruction remain unchanged.
pub(super) fn expand(enums: Vec<EnumDecl>, aliases: &TypeAliases) -> Result<Vec<Function>> {
    let mut functions = Vec::new();
    for declaration in enums {
        let Some(Some(ty @ Ty::Enum(_))) = lookup_type(&declaration.name, aliases) else {
            unreachable!()
        };
        operators::validate_overloads(&declaration.methods, aliases)?;
        for mut function in declaration.methods {
            operators::validate(&function, aliases)?;
            serial::validate_hook(&function, &declaration.name, aliases)?;
            if serial::decode_hook(&function) {
                function.name = crate::record::method(&declaration.name, &function.name);
                functions.push(function);
                continue;
            }
            let receiver = function.inputs.first();
            let valid = if let Some((name, receiver)) = receiver {
                name == "self"
                    && match receiver.resolve(aliases)? {
                        Some(Ty::Ref(owner, _)) => *owner == ty,
                        Some(owner) => owner == ty,
                        None => false,
                    }
            } else {
                false
            };
            if !valid {
                return Err(function
                    .at
                    .error("method receiver must be self: Enum, self: &Enum, or self: &mut Enum"));
            }
            function.name = crate::record::method(&declaration.name, &function.name);
            functions.push(function);
        }
    }
    Ok(functions)
}

/// Reserve nominal identities before resolving transparent aliases. Definitions
/// are finalized from a work queue after every alias is available.
#[cfg_attr(feature = "profile", hotpath::measure)]
pub(super) fn resolve_types(
    aliases: &[TypeAlias],
    enums: &[EnumDecl],
    classes: &[classes::ClassDecl],
    dimension_names: dimension_diagnostics::Names,
    protocols: &[protocols::Protocol],
    functions: &[Function],
) -> Result<TypeAliases> {
    enum Decl<'a> {
        Alias(&'a TypeAlias),
        Enum(&'a EnumDecl),
        Class(&'a classes::ClassDecl),
    }
    impl Decl<'_> {
        fn name(&self) -> &str {
            match self {
                Self::Alias(a) => &a.name,
                Self::Enum(e) => &e.name,
                Self::Class(c) => &c.name,
            }
        }
        fn at(&self) -> &Token {
            match self {
                Self::Alias(a) => &a.at,
                Self::Enum(e) => &e.at,
                Self::Class(c) => &c.at,
            }
        }
        fn refs(&self) -> Vec<&TypeRef> {
            match self {
                Self::Alias(a) => vec![&a.target],
                Self::Enum(e) => e.variants.iter().flat_map(|(_, f)| f.iter()).collect(),
                Self::Class(c) => c.fields.iter().map(|(_, t)| t).collect(),
            }
        }
    }
    let declarations: Vec<_> = aliases
        .iter()
        .map(Decl::Alias)
        .chain(enums.iter().map(Decl::Enum))
        .chain(classes.iter().map(Decl::Class))
        .collect();
    let mut names = HashMap::default();
    for (i, declaration) in declarations.iter().enumerate() {
        let name = declaration.name();
        // Module parsing already rejects source declarations of these
        // names; the arithmetic errors and `NonZero` are declared as classes.
        if builtin(name)
            && !matches!(
                name,
                "OverflowError"
                    | "ShiftCountError"
                    | "ZeroDivisionError"
                    | "NonZero"
                    | "Positive"
                    | "NonNegative"
                    | "Bounded"
                    | "Quantity"
            )
        {
            return Err(declaration
                .at()
                .error(format!("cannot redefine builtin `{name}` as a type")));
        }
        if names.insert(name, i).is_some() {
            return Err(declaration
                .at()
                .error(format!("type `{name}` is already defined")));
        }
    }
    let mut resolved = TypeAliases::with_data(enums, classes)?;
    resolved.constants = Arc::new(
        functions
            .iter()
            .filter(|f| f.name.starts_with("$const."))
            .map(|f| (f.name.clone(), f.clone()))
            .collect(),
    );
    resolved.protocols = Arc::new(
        protocols
            .iter()
            .map(|p| (p.name.clone(), p.clone()))
            .collect(),
    );
    resolved.dimension_names = Arc::new(dimension_names);
    for declaration in &declarations {
        let generic = match declaration {
            Decl::Alias(_) => continue,
            Decl::Enum(e) => !e.type_params.is_empty(),
            Decl::Class(c) => !c.type_params.is_empty(),
        };
        if !generic {
            let ty = resolved.instantiate(&TypeRef {
                concrete: None,
                metadata: None,
                at: declaration.at().clone(),
                name: Some(declaration.name().into()),
                args: vec![],
            })?;
            resolved.insert(declaration.name().into(), Some(ty));
        }
    }
    let mut active = HashSet::default();
    let mut path = Vec::new();
    let mut completed = HashSet::default();
    for root in 0..declarations.len() {
        if !matches!(declarations[root], Decl::Alias(_)) {
            continue;
        }
        let mut work = vec![(root, false)];
        while let Some((i, finish)) = work.pop() {
            let declaration = &declarations[i];
            let name = declaration.name();
            if completed.contains(&i) {
                continue;
            }
            if finish {
                completed.insert(i);
                active.remove(&i);
                debug_assert_eq!(path.pop(), Some(i));
                let Decl::Alias(alias) = declaration else {
                    unreachable!()
                };
                let ty = if alias.dimension {
                    Some(alias.target.resolve_dimension(&resolved)?)
                } else {
                    resolved.data.defer_alias(alias.target.clone());
                    alias.target.resolve(&resolved)?
                };
                if ty.as_ref().is_some_and(|t| t.layout_depth() > 64) {
                    return Err(declaration
                        .at()
                        .error("type nesting exceeds the implementation limit of 64"));
                }
                resolved.insert(name.to_owned(), ty);
                continue;
            }
            if !active.insert(i) {
                let start = path.iter().position(|&node| node == i).unwrap();
                let cycle = &path[start..];
                let mut steps: Vec<_> = cycle
                    .iter()
                    .take(16)
                    .map(|&node| declarations[node].name().to_owned())
                    .collect();
                if cycle.len() > 16 {
                    steps.push(format!("... ({} declarations omitted)", cycle.len() - 16));
                }
                steps.push(name.to_owned());
                return Err(declaration
                    .at()
                    .error(format!("cyclic type alias: {}", steps.join(" -> "))));
            }
            path.push(i);
            work.push((i, true));
            let mut refs = declaration.refs();
            while let Some(t) = refs.pop() {
                refs.extend(&t.args);
                if let Some(name) = &t.name
                    && let Some(&dep) = names.get(name.as_str())
                    && matches!(declarations[dep], Decl::Alias(_))
                    && !completed.contains(&dep)
                {
                    work.push((dep, false));
                }
            }
        }
    }
    for c in classes {
        consts::validate_assertions(&c.asserts, &c.type_params, &resolved)?;
        for m in &c.methods {
            if !m.asserts.is_empty() {
                let mut params = c.type_params.clone();
                params.extend(m.type_params.iter().cloned());
                consts::validate_assertions(&m.asserts, &params, &resolved)?;
            }
        }
    }
    for e in enums {
        consts::validate_assertions(&e.asserts, &e.type_params, &resolved)?;
        for m in &e.methods {
            if !m.asserts.is_empty() {
                let mut params = e.type_params.clone();
                params.extend(m.type_params.iter().cloned());
                consts::validate_assertions(&m.asserts, &params, &resolved)?;
            }
        }
    }
    for f in functions {
        consts::validate_assertions(&f.asserts, &f.type_params, &resolved)?;
    }
    resolved.finish_types()?;
    Ok(resolved)
}

impl Lower<'_> {
    pub(super) fn prelude_constructor(
        &mut self,
        name: &str,
        args: Option<&[Expr]>,
        expected: Type,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        if name == "Nothing" && args.is_some() {
            return Err(at.error("nullary variants do not take parentheses"));
        }
        if name != "Nothing" && args.is_none() {
            let instance = if name == "Some" {
                "Option[i64].Some".into()
            } else {
                format!("Result[i64, str].{name}")
            };
            return Err(at.error(format!("generic constructor `{name}` requires an expected Callable type or an explicit instance, such as `{instance}`")));
        }
        if name != "Nothing" && !args.is_some_and(|a| a.len() == 1) {
            return Err(at.error(format!("variant `{name}` requires 1 payload argument")));
        }
        if let Some(ty) = expected {
            if !prelude_owner(name, &ty) {
                return Err(at.error(format!(
                    "`{name}` requires {} context",
                    prelude_family_article(name)
                )));
            }
            return self.variant(ty, name, args, at, ops);
        }
        if name == "Some" && args.is_some_and(|a| a.len() == 1) {
            let arg = &args.unwrap()[0];
            let ty = self.expr(arg, ops)?.unwrap_or(Ty::Unit);
            if ty.contains_reference() && !references::carriable(&ty) {
                return Err(at.error("references cannot be stored in enum payloads"));
            }
            self.carried_payload(arg, &ty, ops)?;
            if ty == Ty::Unit {
                ops.push(Op::PushUnit);
            }
            if ty.layout_depth() >= 64 {
                return Err(at.error("type nesting exceeds the implementation limit of 64"));
            }
            let Ty::Enum(t) = crate::sum::option(ty) else {
                unreachable!()
            };
            ops.push(Op::Enum(EnumOp::New(t.clone(), 1)));
            return Ok(Some(Ty::Enum(t)));
        }
        Err(at.error(format!(
            "cannot infer `{name}`; provide {} annotation, parameter, or return type",
            prelude_family_article(name)
        )))
    }
    pub(super) fn qualified_type(&self, base: &Expr) -> Result<Type> {
        match &base.kind {
            Expression::Type(ty) => ty.resolve(self.aliases),
            Expression::GenericValue(name, args) if self.aliases.data.contains(name) => TypeRef {
                concrete: None,
                metadata: None,
                at: base.at.clone(),
                name: Some(name.clone()),
                args: args.clone(),
            }
            .resolve(self.aliases),
            // `bytes` has no associated functions, so `bytes.name` always
            // reads a value; a common local name keeps working with methods.
            Expression::Name(name)
                if !matches!(
                    lookup_type(name, self.aliases),
                    None | Some(Some(Ty::ByteStr))
                ) =>
            {
                if self.names.contains_key(name) {
                    // Only the entry module has unqualified user types in
                    // the combined table. They cannot shadow another
                    // module's local, even in implicitly loaded std code.
                    if base.at.file != self.aliases.entry_file
                        && !builtin(name)
                        && !name.contains('.')
                    {
                        return Ok(None);
                    }
                    return Err(base
                        .at
                        .error(format!("binding `{name}` shadows a type qualifier")));
                }
                Ok(lookup_type(name, self.aliases).unwrap())
            }
            _ => Ok(None),
        }
    }
    pub(super) fn variant(
        &mut self,
        ty: Ty,
        name: &str,
        args: Option<&[Expr]>,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let Ty::Enum(mut t) = ty else {
            return Err(at.error("variant qualification requires an enum type"));
        };
        let tag = t
            .get()
            .tag(name)
            .ok_or_else(|| at.error(format!("unknown variant `{}.{name}`", t.name)))?;
        let fields = t.get().variants[tag].fields.clone();
        if fields.is_empty() && args.is_some() {
            return Err(at.error("nullary variants do not take parentheses"));
        }
        if args.is_none() && !fields.is_empty() {
            return self.variant_function(t, tag, at, ops);
        }
        if args.map_or(0, <[Expr]>::len) != fields.len() || (!fields.is_empty() && args.is_none()) {
            return Err(at.error(format!(
                "variant `{name}` requires {} payload arguments",
                fields.len()
            )));
        }
        for (arg, field) in args.unwrap_or(&[]).iter().zip(&fields) {
            let expected = if *field == Ty::Unit {
                None
            } else {
                Some(field.clone())
            };
            let actual = self.expr_expected(arg, expected.clone(), ops)?;
            if actual.as_ref().is_some_and(Ty::lends_frame) {
                // The payload would carry the frame without its loans.
                return Err(arg.at.error("references cannot be stored in enum payloads"));
            }
            self.same(actual.clone(), expected, &arg.at)?;
            if t.propagatable() && tag == usize::from(t.is_option()) {
                self.carried_payload(arg, field, ops)?;
            }
            if t.propagatable() && field.unresolved_generator() {
                let resolved = crate::generator::refine(field, &actual.unwrap()).unwrap();
                let updated = if t.is_option() {
                    crate::sum::option(resolved)
                } else if tag == 0 {
                    crate::sum::result(resolved, t.get().variants[1].fields[0].clone())
                } else {
                    crate::sum::result(t.get().variants[0].fields[0].clone(), resolved)
                };
                let Ty::Enum(updated) = updated else {
                    unreachable!()
                };
                t = updated;
            }
            if *field == Ty::Unit {
                ops.push(Op::PushUnit);
            }
        }
        let op = EnumOp::New(t, tag);
        let output = op.signature().unwrap().1;
        ops.push(Op::Enum(op));
        Ok(Some(output))
    }

    pub(super) fn match_cases(
        &mut self,
        value: &Expr,
        cases: &[Case],
        tail: &Tail,
        ops: &mut Vec<Op>,
    ) -> Result<BlockResult> {
        let temporary_start = self.expression_temps.len();
        let value_start = ops.len();
        if let Expression::Unary(op, place) = &ungroup(value).kind
            && op == "&"
            && let Expression::Name(name) = &ungroup(place).kind
            && self
                .names
                .get(name)
                .is_some_and(|local| local.ty.carried_reference().is_some())
        {
            return Err(value.at.error(format!(
                "`{name}` already holds a reference; match `{name}` directly"
            )));
        }
        let ty = match self.value(value, ops)? {
            // Matching a box matches its content: an owned box is consumed,
            // a borrowed one lends its content.
            Ty::Box(content) => {
                ops.push(Op::Box(crate::boxed::BoxOp::Take((*content).clone())));
                (*content).clone()
            }
            reference @ Ty::Ref(..) => self.unbox_reference(reference, ops),
            ty => ty,
        };
        let (ty, borrowed) = match ty {
            Ty::Ref(inner, mutable) if matches!(*inner, Ty::Enum(_) | Ty::Class(_)) => {
                let borrowed = Some((self.reference_origin(value, ops)?, mutable));
                (Ty::Ref(inner, mutable), borrowed)
            }
            // No pattern binds part of an integer, string, or boolean, so a
            // reference to one is read once and the copy is matched.
            Ty::Ref(inner, _) if literal_matchable(&inner) => {
                let loan = self.reference_origin(value, ops)?;
                ops.push(Op::Access(self.loans[loan].root, false, Some(loan)));
                ops.push(Op::ReadRef((*inner).clone()));
                ops.push(Op::UseLoan(loan));
                ((*inner).clone(), None)
            }
            ty if matches!(ty, Ty::Enum(_) | Ty::Class(_)) || literal_matchable(&ty) => (ty, None),
            _ => return Err(value.at.error(NOT_MATCHABLE)),
        };
        let matched = match &ty {
            Ty::Ref(inner, _) => (**inner).clone(),
            ty => ty.clone(),
        };
        // A reference-carrying Option or Result lends its loan to the
        // payload references its patterns bind.
        let carried = if matched.carried_reference().is_some() && borrowed.is_none() {
            Some(self.reference_origin(value, ops)?)
        } else {
            None
        };
        let parts = if borrowed.is_none() && carried.is_none() {
            self.tuple_parts(value, &matched, ops)?
        } else {
            None
        };
        let source = self.match_source(value, ty, parts.as_deref(), ops)?;
        self.building(&value.at, value_start, ops, false);
        self.finish_temporaries(temporary_start, ops);
        let subject = patterns::Subject {
            source,
            borrowed,
            carried,
            parts,
        };
        self.match_patterns(value, cases, &matched, subject, tail, ops)
    }
}

impl Lower<'_> {
    /// When the matched value is a tuple literal whose elements `ops` has just
    /// built into a tuple, store the elements in slots of their own instead,
    /// so the match tests and moves them as values without building the
    /// tuple (issue #944). The elements are evaluated exactly as before.
    ///
    /// Kept out of line, as [`Self::match_source`] is, so nested matches keep
    /// their recursion frames small.
    #[inline(never)]
    fn tuple_parts(
        &mut self,
        value: &Expr,
        matched: &Ty,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Box<patterns::Parts>>> {
        let (Expression::Tuple(values), Ty::Enum(t)) = (&ungroup(value).kind, matched) else {
            return Ok(None);
        };
        if !t.tuple() || !matches!(ops.last(), Some(Op::Enum(EnumOp::New(built, 0))) if built == t)
        {
            return Ok(None);
        }
        let fields = t.get().variants[0].fields.clone();
        let n = fields.len();
        self.restore_observation_slots(); // The parts need consecutive fresh slots.
        if n != values.len()
            || fields.iter().any(Ty::carries_loan)
            || self.parameters + self.locals.len() + n > usize::from(u8::MAX)
        {
            return Ok(None);
        }
        ops.pop();
        // Scope cleanup releases later slots first. Giving the first element
        // the last slot releases unmatched elements in element order, as
        // releasing the tuple releases its fields.
        let first = self.parameters + self.locals.len();
        for field in fields.iter().rev() {
            self.slot(field.clone(), &value.at)?;
        }
        let slots: Vec<u8> = (0..n).map(|i| (first + n - 1 - i) as u8).collect();
        for &slot in slots.iter().rev() {
            ops.push(Op::StoreLocal(slot));
        }
        Ok(Some(Box::new(patterns::Parts {
            tuple: t.clone(),
            slots,
        })))
    }

    /// The slot holding the matched value of type `ty`. A tuple literal's
    /// first element stands for it, and every use goes to a part instead.
    #[inline(never)]
    fn match_source(
        &mut self,
        value: &Expr,
        ty: Ty,
        parts: Option<&patterns::Parts>,
        ops: &mut Vec<Op>,
    ) -> Result<u8> {
        if let Some(parts) = parts {
            return Ok(parts.slots[0]);
        }
        let source = self.slot(ty, &value.at)?;
        ops.push(Op::StoreLocal(source));
        Ok(source)
    }

    /// Lowers a `match` block used as a value: the selected case's final
    /// expression stays on the stack after the case's cleanup.
    pub(super) fn match_value(
        &mut self,
        at: &Token,
        value: &Expr,
        cases: &[Case],
        expected: Type,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let outer = std::mem::replace(&mut self.checked_value_tail, false);
        let result = self.branch_value(at, cases.len(), ops, |lower, ops| {
            lower.match_cases(value, cases, &Tail::Value(expected), ops)
        });
        self.checked_value_tail = outer;
        match result? {
            BlockResult::Continues(ty) => Ok(ty),

            BlockResult::Exits => Err(at.error(
                "every case of this `match` exits, so it has no value; write it as a statement",
            )),
        }
    }
}

const NOT_MATCHABLE: &str = "match requires an enum, class, tuple, integer, `str`, or `bool` value, or a reference to one; compare other values with an `if`/`elif` chain";

/// The types a literal pattern can match, plus unit, which only wildcard and
/// binding patterns match (issue #870), so generic `match` code instantiates
/// with `T = ()`.
fn literal_matchable(ty: &Ty) -> bool {
    ty.is_int() || matches!(ty, Ty::Str | Ty::Bool | Ty::Unit)
}

pub(super) fn prelude_variant(name: &str) -> bool {
    matches!(name, "Ok" | "Err" | "Some" | "Nothing")
}
pub(super) fn prelude_family(name: &str) -> &'static str {
    if matches!(name, "Some" | "Nothing") {
        "Option"
    } else {
        "Result"
    }
}
/// The family name with its indefinite article, for diagnostics: "an Option", "a Result".
fn prelude_family_article(name: &str) -> &'static str {
    if prelude_family(name) == "Option" {
        "an Option"
    } else {
        "a Result"
    }
}
pub(super) fn prelude_owner(name: &str, ty: &Ty) -> bool {
    matches!(ty, Ty::Enum(t) if t.name.starts_with(&format!("{}[", prelude_family(name))))
}
