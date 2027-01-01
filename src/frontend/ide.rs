//! Editor queries (issue #155). During an editor check the front end records
//! what each written name refers to, from the resolution it performs anyway:
//! module loading records modules and imports, module resolution records
//! declarations, locals, and module-level names, and lowering records what
//! needs types (methods, fields, enum variants, and the types of locals).
//! An ordinary compilation records nothing.
//!
//! The front end keeps the position of a construct's first token, which is
//! not always the name's: `def` precedes a function's name, and a field's type
//! follows its name. A record keeps that anchor and how to find the name from
//! it ([`Find`]); the file's text settles the exact range when checking ends.
//! A member name (`value.name`) carries its own position, see [`Pos`].
use super::*;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

mod generic_bodies;
pub mod index;
pub mod relocate;
pub mod rename;

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static RECORDER: RefCell<Recorder> = RefCell::new(Recorder::default());
}

/// A source file of an analysis: a file on disk, or an embedded `std` module
/// named by its path below the standard library root, such as `std/io.plenty`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum File {
    Path(PathBuf),
    Standard(String),
}

/// A range on one line. Lines and columns start at 1; columns and the length
/// count characters.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Location {
    pub file: File,
    pub line: u32,
    pub column: u32,
    pub length: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Method,
    Class,
    Enum,
    Variant,
    Protocol,
    Field,
    Module,
    Local,
    Parameter,
    Constant,
    TypeAlias,
}

/// A declaration: its kind, qualified name, declaration text as written (a
/// function's header, a field's line), docstring, and where its name is.
#[derive(Clone, Debug)]
pub struct Symbol {
    pub kind: SymbolKind,
    pub name: String,
    pub declaration: String,
    /// For an arithmetic method, its declaration with the call-site result type.
    pub arithmetic_declaration: Option<String>,
    pub doc: String,
    pub location: Option<Location>,
    /// A parameter of a callable another module can call, so named arguments
    /// can name it outside its file.
    pub exported: bool,
}

/// A written name and the declaration it refers to. A declaration's own name
/// is a reference to it too. `ty` is the type of a local where it is read.
#[derive(Clone, Debug)]
pub struct Reference {
    pub location: Location,
    pub symbol: usize,
    pub ty: Option<String>,
    /// Found by the types written in a generic body that no instantiation
    /// checked, rather than by the checker.
    pub inferred: bool,
}

/// An unannotated simple binding with an unambiguous checked type.
#[derive(Clone, Debug)]
pub struct InferredBinding {
    pub location: Location,
    pub ty: String,
}

/// A compiler error at a position; `file` is None for one without a position.
#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub file: Option<File>,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// What an editor check found. `sources` holds the text of every module the
/// check read, so an embedded `std` module can be shown.
#[derive(Default, Debug)]
pub struct Analysis {
    pub diagnostics: Vec<Diagnostic>,
    /// Lint warnings, by lint; they never stop a check.
    pub warnings: Vec<(crate::Lint, Diagnostic)>,
    pub symbols: Vec<Symbol>,
    pub references: Vec<Reference>,
    pub inferred_bindings: Vec<InferredBinding>,
    pub sources: HashMap<File, Arc<str>>,
    /// Member names, and labels of named arguments, written in generic
    /// bodies that no instantiation checked, on a receiver whose type the
    /// analysis cannot tell. A rename cannot know whether they name what it
    /// renames.
    pub unresolved: Vec<Location>,
    /// The qualified names of `@serial` classes and enums, whose field and
    /// variant names are their encoded names.
    pub serial: HashSet<String>,
    /// The qualified names of `@serial` fields and variants with an explicit
    /// `@serial.name`, whose encoded name does not follow the source name.
    pub wire_named: HashSet<String>,
    /// The callable each parameter belongs to, by symbol index.
    pub parameter_of: HashMap<usize, usize>,
}

impl Analysis {
    /// The reference whose range holds the given position, if any.
    pub fn reference_at(&self, file: &File, line: u32, column: u32) -> Option<&Reference> {
        self.references
            .iter()
            .filter(|r| {
                &r.location.file == file
                    && r.location.line == line
                    && r.location.column <= column
                    && column < r.location.column + r.location.length.max(1)
            })
            .min_by_key(|r| r.location.length)
    }
}

/// How to find a name from its anchor token.
#[derive(Clone, Debug)]
pub(super) enum Find {
    /// The name starts at the anchor and is this many characters long.
    At(u32),
    /// The first occurrence at or after the anchor.
    After(String),
    /// The last occurrence on the anchor's line that starts at or before it.
    Before(String),
    /// The first occurrence on a later line.
    Below(String),
    /// The first occurrence after the `import` keyword that follows the anchor.
    Imported(String),
}

/// How to show a declaration.
#[derive(Clone, Debug)]
pub(super) enum Shape {
    /// From the name's keyword to the `:` that ends the header.
    Header,
    /// The name's line.
    Line,
    /// Given text.
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Anchor {
    source: Arc<str>,
    line: u32,
    column: u32,
}

impl Anchor {
    fn of(at: &Token) -> Option<Self> {
        Some(Anchor {
            source: at.source()?,
            line: at.line,
            column: at.column,
        })
    }
    fn at(at: &Token, pos: Pos) -> Option<Self> {
        (pos != Pos::default()).then_some(())?;
        Some(Anchor {
            source: at.source()?,
            line: pos.line,
            column: pos.column,
        })
    }
}

struct Declared {
    kind: SymbolKind,
    name: String,
    anchor: Option<(Anchor, Find)>,
    shape: Shape,
    doc: String,
}

#[derive(Default)]
struct Recorder {
    overlay: HashMap<PathBuf, String>,
    /// Text of each module read, by the source name its tokens carry.
    texts: HashMap<Arc<str>, (File, Arc<str>)>,
    keys: HashMap<String, usize>,
    declared: Vec<Declared>,
    references: Vec<(Anchor, Find, String)>,
    /// Types of locals, by the anchor of their binding or of a read.
    types: HashMap<Anchor, String>,
    arithmetic_results: HashMap<Anchor, String>,
    /// None also remembers disagreement between generic instantiations.
    inferred_bindings: HashMap<(Anchor, String), Option<String>>,
    /// The key of each parameter a named argument can name, by the callee's
    /// key: a function's or method's parameters, and a class constructor's
    /// fields or `__init__` parameters (after `self`).
    parameters: HashMap<String, Vec<String>>,
    /// The keys of parameters of callables other modules can call.
    exported: HashSet<String>,
    /// See [`Analysis::unresolved`].
    unresolved: Vec<(Anchor, Find)>,
    /// See [`Analysis::serial`].
    serial: HashSet<String>,
    /// See [`Analysis::wire_named`].
    wire_named: HashSet<String>,
    /// The index in `references` of the first reference found in
    /// uninstantiated generic bodies.
    inferred_from: Option<usize>,
    /// Method names being lowered, innermost last.
    methods: Vec<(Pos, String)>,
    /// Functions whose bodies did not resolve: they keep their signatures,
    /// and lowering skips them.
    skipped: HashSet<String>,
    diagnostics: Vec<crate::diagnostic::Diagnostic>,
    warnings: Vec<crate::diagnostic::Warning>,
}

/// One analysis's recorder, installed in place of the thread's current one.
/// Dropping it, including on unwind, restores the previous recorder and
/// whether recording was on, so a nested analysis leaves the outer intact.
struct Recording {
    active: bool,
    outer: Option<Recorder>,
}

impl Recording {
    fn start(recorder: Recorder) -> Self {
        Recording {
            active: ACTIVE.replace(true),
            outer: Some(RECORDER.replace(recorder)),
        }
    }

    /// End the analysis, returning what it recorded.
    fn finish(mut self) -> Recorder {
        RECORDER.replace(self.outer.take().expect("an unfinished recording"))
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if let Some(outer) = self.outer.take() {
            RECORDER.set(outer);
        }
        ACTIVE.set(self.active);
    }
}

pub(super) fn without_recording<T>(check: impl FnOnce() -> T) -> T {
    let _restore = Recording {
        active: ACTIVE.replace(false),
        outer: None,
    };
    check()
}

pub(super) fn active() -> bool {
    ACTIVE.get()
}

fn with<T: Default>(record: impl FnOnce(&mut Recorder) -> T) -> T {
    if !active() {
        return T::default();
    }
    RECORDER.with_borrow_mut(record)
}

/// Unsaved text of a file being edited, which a check reads in place of the
/// file on disk.
pub(super) fn overlay(path: &Path) -> Option<String> {
    with(|r| r.overlay.get(path).cloned())
}

/// Keep the text of a module that was read, for positions and declarations.
pub(super) fn loaded(path: &Path, standard: bool, text: &str) {
    with(|r| {
        let source: Arc<str> = path.to_string_lossy().as_ref().into();
        let file = if standard {
            File::Standard(source.to_string())
        } else {
            File::Path(path.to_path_buf())
        };
        r.texts.insert(source, (file, text.into()));
    })
}

pub(super) fn declare(
    key: String,
    kind: SymbolKind,
    name: &str,
    at: &Token,
    find: Find,
    shape: Shape,
    doc: &str,
) {
    with(|r| {
        let anchor = Anchor::of(at).map(|anchor| (anchor, find));
        if let Some((anchor, find)) = &anchor {
            r.references
                .push((anchor.clone(), find.clone(), key.clone()));
        }
        if let Entry::Vacant(entry) = r.keys.entry(key) {
            entry.insert(r.declared.len());
            r.declared.push(Declared {
                kind,
                name: name.to_owned(),
                anchor,
                shape,
                doc: doc.trim().to_owned(),
            });
        }
    })
}

/// A written name at `at` referring to the declaration `key`.
pub(super) fn refer(at: &Token, find: Find, key: String) {
    with(|r| {
        if let Some(anchor) = Anchor::of(at) {
            r.references.push((anchor, find, key));
        }
    })
}

/// A member name written at `pos`, in the file of `at`.
pub(super) fn refer_member(at: &Token, pos: Pos, name: &str, key: String) {
    with(|r| {
        if let Some(anchor) = Anchor::at(at, pos) {
            let length = name.chars().count() as u32;
            r.references.push((anchor, Find::At(length), key));
        }
    })
}

/// The key of a local bound at `pos` in the file of `at`.
pub(super) fn local_key(at: &Token, pos: Pos, name: &str) -> String {
    let source = at.source();
    let source = source.as_deref().unwrap_or_default();
    format!("local {source}:{}:{}:{name}", pos.line, pos.column)
}

/// A local's binding, anchored at `pos`, from which `find` finds its name.
pub(super) fn bind_local(at: &Token, pos: Pos, name: &str, parameter: bool, find: Find) {
    if !active() {
        return;
    }
    let key = local_key(at, pos, name);
    let anchor = Token {
        line: pos.line,
        column: pos.column,
        ..at.clone()
    };
    let kind = if parameter {
        SymbolKind::Parameter
    } else {
        SymbolKind::Local
    };
    declare(key, kind, name, &anchor, find, Shape::Text(name.into()), "");
}

/// A read of the local bound at `pos`, written at `at`.
pub(super) fn refer_local(at: &Token, pos: Pos, name: &str) {
    if active() {
        refer(
            at,
            Find::At(name.chars().count() as u32),
            local_key(at, pos, name),
        );
    }
}

/// The type of the local named or bound at `at`.
pub(super) fn local_type(at: &Token, ty: &Ty) {
    with(|r| {
        if let Some(anchor) = Anchor::of(at) {
            r.types.insert(anchor, ty.to_string());
        }
    })
}

pub(super) fn arithmetic_result(at: &Token, owner: &str, success: &Ty) {
    fn spelling(ty: &Ty, module: &str) -> String {
        if let Ty::Enum(tuple) = ty
            && tuple.tuple()
        {
            let fields = &tuple.local().variants[0].fields;
            let items = fields
                .iter()
                .map(|field| spelling(field, module))
                .collect::<Vec<_>>()
                .join(", ");
            let comma = if fields.len() == 1 { "," } else { "" };
            return format!("({items}{comma})");
        }
        let name = ty.to_string();
        // The index already groups declarations by module.
        if let Some((qualified, local)) = name.rsplit_once('.')
            && qualified == module
        {
            return local.into();
        }
        name
    }
    with(|r| {
        if let Some(anchor) = Anchor::of(at) {
            let module = owner.rsplit_once('.').map_or("", |(module, _)| module);
            r.arithmetic_results
                .insert(anchor, spelling(success, module));
        }
    })
}

/// Only called for a new, unannotated simple binding, not a reassignment.
pub(super) fn inferred_binding(at: &Token, name: &str, ty: &Ty) {
    with(|r| {
        let Some(anchor) = Anchor::of(at) else {
            return;
        };
        // Lowering also creates synthetic assignments. Only the resolver's
        // written local declarations are eligible for source annotations.
        if !r.keys.contains_key(&local_key(at, Pos::of(at), name)) {
            return;
        }
        let ty = hint_type(ty).then(|| ty.to_string());
        r.inferred_bindings
            .entry((anchor, name.to_owned()))
            .and_modify(|previous| {
                if *previous != ty {
                    *previous = None;
                }
            })
            .or_insert(ty);
    });
}

/// Producer-specific and compiler-private types are not source annotations.
fn hint_type(ty: &Ty) -> bool {
    match ty {
        Ty::Iter(..)
        | Ty::KeyView(_)
        | Ty::DictView(..)
        | Ty::View(..)
        | Ty::Task(_)
        | Ty::Closure(_)
        | Ty::Generator(_)
        | Ty::FsReadDir
        | Ty::FsDirEntry
        | Ty::FsMetadata
        | Ty::ByteStorage
        | Ty::SqliteHandle => false,
        Ty::Ref(t, _)
        | Ty::List(t)
        | Ty::Clist(t)
        | Ty::Set(t)
        | Ty::Box(t)
        | Ty::Shared(t)
        | Ty::Range(t)
        | Ty::Atomic(t)
        | Ty::Future(t)
        | Ty::Channel(t, _) => hint_type(t),
        Ty::Dict(k, v) => hint_type(k) && hint_type(v),
        Ty::BoxedProtocol(p) => p.types().all(hint_type),
        Ty::Callable(sig) | Ty::BoxedCallable(sig, _) => {
            sig.inputs.iter().chain(sig.output.iter()).all(hint_type)
        }
        Ty::Enum(t) if t.tuple() || t.is_option() || t.is_result() || t.anonymous() => t
            .try_get()
            .is_some_and(|t| t.variants.iter().flat_map(|v| &v.fields).all(hint_type)),
        Ty::Enum(t) => t.try_get().is_some() && hint_nominal_name(t.display_name()),
        Ty::Class(t) => t.try_get().is_some() && hint_nominal_name(t.display_name()),
        _ => true,
    }
}

fn hint_nominal_name(name: &str) -> bool {
    ![
        "$",
        "__",
        " defined at ",
        " from `",
        "Iter[",
        "KeyView[",
        "scoped task",
    ]
    .iter()
    .any(|internal| name.contains(internal))
}

pub(super) fn enter_method(pos: Pos, name: &str) {
    with(|r| r.methods.push((pos, name.to_owned())))
}

pub(super) fn leave_method() {
    with(|r| r.methods.pop());
}

/// The method being lowered resolved to `callee`. The innermost method name
/// being lowered is the one written for this call when the names agree.
pub(super) fn method_call(at: &Token, name: &str, callee: &str) {
    let pos = with(|r| {
        r.methods
            .last()
            .filter(|(_, written)| written == name)
            .map(|(pos, _)| *pos)
    });
    if let Some(pos) = pos {
        refer_member(at, pos, name, global(callee));
    }
}

/// The variant `name` of `owner`, called as a constructor in the method call
/// being lowered.
pub(super) fn variant_call(at: &Token, name: &str, owner: &str) {
    let pos = with(|r| {
        r.methods
            .last()
            .filter(|(_, written)| written == name)
            .map(|(pos, _)| *pos)
    });
    if let Some(pos) = pos {
        refer_member(at, pos, name, variant_key(owner, name));
    }
}

/// A named argument, written at `at`, for parameter `index` of `callee`.
pub(super) fn named_argument(at: &Token, label: &str, callee: &str, index: usize) {
    with(|r| {
        let key = r.parameters.get(&global(callee))?.get(index)?.clone();
        let anchor = Anchor::of(at)?;
        r.references
            .push((anchor, Find::At(label.chars().count() as u32), key));
        Some(())
    });
}

/// A member name written at `pos`, in the file of `at`, that the analysis
/// cannot resolve; see [`Analysis::unresolved`].
pub(super) fn unresolved_member(at: &Token, pos: Pos, name: &str) {
    with(|r| {
        let anchor = Anchor::at(at, pos)?;
        r.unresolved
            .push((anchor, Find::At(name.chars().count() as u32)));
        Some(())
    });
}

/// Records that the type `name` (qualified) is `@serial`.
pub(super) fn serial(name: String) {
    with(|r| {
        r.serial.insert(name);
    });
}

/// Records that the member `name` (qualified) has an explicit wire name.
pub(super) fn wire_named(name: String) {
    with(|r| {
        r.wire_named.insert(name);
    });
}

/// A named argument written at `at` whose callee the analysis cannot
/// resolve.
pub(super) fn unresolved_label(at: &Token, label: &str) {
    with(|r| {
        let anchor = Anchor::of(at)?;
        r.unresolved
            .push((anchor, Find::At(label.chars().count() as u32)));
        Some(())
    });
}

/// Marks the parameters of `f` as reachable from other modules: `f` is an
/// exported function or a public member of an exported type.
pub(super) fn export_parameters(f: &Function) {
    with(|r| r.exported.extend(parameters(f)));
}

fn parameters(f: &Function) -> Vec<String> {
    f.inputs
        .iter()
        .map(|(name, ty)| local_key(&f.at, Pos::of(&ty.at), name))
        .collect()
}

/// The key of a module-level declaration. Instances of generic classes and
/// enums refer to their declaration.
pub(super) fn global(symbol: &str) -> String {
    if crate::record::is_method(symbol) {
        let display = crate::record::method_display(symbol);
        if let Some((class, method)) = display.rsplit_once('.') {
            return format!("global {}", crate::record::method(base(class), method));
        }
    }
    format!("global {}", base(symbol))
}

fn base(name: &str) -> &str {
    name.split('[').next().unwrap_or(name)
}

pub(super) fn field_key(class: &str, field: &str) -> String {
    format!("field {}.{field}", base(class))
}

pub(super) fn variant_key(owner: &str, variant: &str) -> String {
    format!("variant {}.{variant}", base(owner))
}

pub(super) fn module_key(module: &str) -> String {
    format!("module {module}")
}

/// Record a module the program loads, and the import naming it.
pub(super) fn module(name: &str, path: &Path, standard: bool, import: &Token) {
    if !active() {
        return;
    }
    let source: Arc<str> = path.to_string_lossy().as_ref().into();
    let at = Token {
        kind: Kind::Eof,
        line: 1,
        column: 1,
        file: Some(FileId::intern(&source)),
    };
    let display = if standard {
        name.to_owned()
    } else {
        name.rsplit("::").next().unwrap_or(name).to_owned()
    };
    declare(
        module_key(name),
        SymbolKind::Module,
        &display,
        &at,
        Find::At(0),
        Shape::Text(format!("module {display}")),
        "",
    );
    // The module's own anchor is not a written name.
    with(|r| {
        r.references.pop();
    });
    refer(import, Find::After(display), module_key(name));
}

/// Record a function whose body failed to resolve; lowering skips it.
pub(super) fn skip(name: &str) {
    with(|r| r.skipped.insert(name.to_owned()));
}

pub(super) fn skipped(name: &str) -> bool {
    with(|r| r.skipped.contains(name))
}

/// During an editor check, record `error` and continue with the next
/// function; otherwise the error ends the compilation.
pub(super) fn recover(error: &(dyn Error + 'static)) -> bool {
    with(|r| {
        let found = crate::diagnostic::Diagnostic::of(error);
        if !r.diagnostics.iter().any(|d| d.same(&found)) {
            r.diagnostics.push(found);
        }
        true
    })
}

/// Every public standard module, with the names the compiler provides for it
/// rather than declaring in its source.
pub fn standard_modules() -> Vec<(&'static str, Vec<&'static str>)> {
    modules::standard_modules()
}

/// Check `path` as an editor does: record what names refer to, recover from
/// an error in one function to check the next, and read unsaved text from
/// `overlay` in place of the files it names. A file that defines `main` is
/// checked as an application, any other as a library module.
pub fn analyze(
    path: &Path,
    graph: Option<&crate::project::SourceGraph>,
    overlay: HashMap<PathBuf, String>,
) -> Analysis {
    let recording = Recording::start(Recorder {
        overlay,
        ..Recorder::default()
    });
    let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(path, graph)));
    let result = match checked {
        Ok(result) => result,
        Err(_) => Err("internal compiler error while checking this file".into()),
    };
    if let Err(error) = result {
        recover(&*error);
    }
    let mut analysis = finish(recording.finish());
    if let Some(graph) = graph {
        let notes = graph.origin_notes();
        for diagnostic in &mut analysis.diagnostics {
            diagnostic.message += &notes;
        }
    }
    analysis
}

/// Map a `File::Standard` location back to its file on disk under `stdlib/`
/// and its 1-based local line.
pub fn standard_location_to_disk(
    standard_path: &str,
    line: u32,
    overlay: Option<&HashMap<PathBuf, String>>,
) -> Option<(PathBuf, u32)> {
    modules::standard_location_to_disk(standard_path, line, overlay)
}

/// Map a real file path under `stdlib/` and a 1-based local line to its
/// `File::Standard` identity and combined 1-based line.
pub fn disk_location_to_standard(
    path: &Path,
    local_line: u32,
    overlay: Option<&HashMap<PathBuf, String>>,
) -> Option<(File, u32)> {
    modules::disk_location_to_standard(path, local_line, overlay)
}

/// Whether `path` belongs to the installed standard library.
pub fn is_standard_path(path: &Path) -> bool {
    modules::standard_module_for_path(path).is_some()
}

/// If `path` belongs to the installed standard library, return its
/// `File::Standard` identity (shared across all parts of a multi-part module).
pub fn standard_file_for_path(path: &Path) -> Option<File> {
    modules::standard_file_for_path(path)
}

fn check(path: &Path, graph: Option<&crate::project::SourceGraph>) -> Result<()> {
    let mut resolved = if let Some((module_name, _)) = modules::standard_module_for_path(path) {
        modules::load_standard_entry(module_name)?
    } else {
        match graph {
            Some(graph) => modules::load_graph(path, graph, false)?,
            None => modules::load(path, None, false)?,
        }
    };
    resolved.require_main = resolved.functions.iter().any(|f| f.name == "main");
    let generic = generic_bodies::Bodies::of(&resolved);
    let mut heap = Heap::default();
    let lowered = lower(resolved, &mut heap, crate::CheckOptions::default());
    generic.walk();
    let mut program = lowered?;
    let warnings = std::mem::take(&mut program.warnings);
    with(|r| r.warnings = warnings);
    // A function that failed was left out, so later passes would report
    // what is missing rather than what is wrong.
    if with(|r| r.diagnostics.is_empty()) {
        program.check()?;
    }
    Ok(())
}

/// Record the declarations of a resolved program.
pub(super) fn declare_program(resolved: &modules::Resolved) {
    if !active() {
        return;
    }
    let short = |name: &str| name.rsplit('.').next().unwrap_or(name).to_owned();
    for f in &resolved.functions {
        if let Some(constant) = f.name.strip_prefix("$const.") {
            declare(
                global(&f.name),
                SymbolKind::Constant,
                constant,
                &f.at,
                Find::After(short(constant)),
                Shape::Line,
                &f.doc,
            );
        } else if !f.name.starts_with("__plenty_") {
            declare_function(&global(&f.name), SymbolKind::Function, &f.name, f);
            with(|r| r.parameters.insert(global(&f.name), parameters(f)));
        }
    }
    for c in &resolved.classes {
        declare(
            global(&c.name),
            SymbolKind::Class,
            &c.name,
            &c.at,
            Find::After(short(&c.name)),
            Shape::Header,
            "",
        );
        for (field, ty) in &c.fields {
            declare(
                field_key(&c.name, field),
                SymbolKind::Field,
                &format!("{}.{field}", c.name),
                &ty.at,
                Find::Before(field.clone()),
                Shape::Line,
                "",
            );
        }
        for f in &c.methods {
            let symbol = crate::record::method(&c.name, &f.name);
            let name = format!("{}.{}", c.name, operators::source_hook(&f.name));
            declare_function(&global(&symbol), SymbolKind::Method, &name, f);
            with(|r| r.parameters.insert(global(&symbol), parameters(f)));
        }
        // `Class(...)` calls the generated `new`, whose parameters are the
        // fields, or the parameters of a written `__init__` after `self`.
        let constructor = match c.methods.iter().find(|f| f.name == "__init__") {
            Some(init) => parameters(init).into_iter().skip(1).collect(),
            None => c
                .fields
                .iter()
                .map(|(field, _)| field_key(&c.name, field))
                .collect(),
        };
        let new = global(&crate::record::method(&c.name, "new"));
        with(|r| r.parameters.insert(new, constructor));
    }
    for e in &resolved.enums {
        declare(
            global(&e.name),
            SymbolKind::Enum,
            &e.name,
            &e.at,
            Find::After(short(&e.name)),
            Shape::Header,
            "",
        );
        for (variant, _) in &e.variants {
            declare(
                variant_key(&e.name, variant),
                SymbolKind::Variant,
                &format!("{}.{variant}", e.name),
                &e.at,
                Find::Below(variant.clone()),
                Shape::Line,
                "",
            );
        }
        for f in &e.methods {
            let symbol = crate::record::method(&e.name, &f.name);
            let name = format!("{}.{}", e.name, operators::source_hook(&f.name));
            declare_function(&global(&symbol), SymbolKind::Method, &name, f);
            with(|r| r.parameters.insert(global(&symbol), parameters(f)));
        }
    }
    for p in &resolved.protocols {
        declare(
            global(&p.name),
            SymbolKind::Protocol,
            &p.name,
            &p.at,
            Find::After(short(&p.name)),
            Shape::Header,
            "",
        );
        for f in &p.methods {
            let name = format!("{}.{}", p.name, f.name);
            declare_function(&global(&name), SymbolKind::Method, &name, f);
        }
    }
    for a in &resolved.declarations {
        declare(
            global(&a.name),
            SymbolKind::TypeAlias,
            &a.name,
            &a.at,
            Find::After(short(&a.name)),
            Shape::Line,
            "",
        );
    }
}

fn declare_function(key: &str, kind: SymbolKind, name: &str, f: &Function) {
    let short = f.name.rsplit('.').next().unwrap_or(&f.name).to_owned();
    declare(
        key.to_owned(),
        kind,
        name,
        &f.at,
        Find::After(operators::source_hook(&short).to_owned()),
        Shape::Header,
        &f.doc,
    );
}

fn finish(recorder: Recorder) -> Analysis {
    let Recorder {
        texts,
        keys,
        declared,
        references,
        types,
        arithmetic_results,
        inferred_bindings,
        diagnostics,
        warnings,
        exported,
        unresolved,
        serial,
        wire_named,
        inferred_from,
        parameters,
        ..
    } = recorder;
    let exported: HashSet<usize> = exported
        .iter()
        .filter_map(|k| keys.get(k).copied())
        .collect();
    // A generated constructor (`Class.new`) declares no symbol, so a written
    // `__init__` owns its parameters.
    let mut parameter_of = HashMap::default();
    for (callee, owned) in &parameters {
        let Some(&callable) = keys.get(callee) else {
            continue;
        };
        for key in owned {
            if let Some(&parameter) = keys.get(key)
                && declared[parameter].kind == SymbolKind::Parameter
            {
                parameter_of.insert(parameter, callable);
            }
        }
    }
    let lines: HashMap<&Arc<str>, Vec<usize>> = texts
        .iter()
        .map(|(source, (_, text))| {
            let starts = std::iter::once(0)
                .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                .collect();
            (source, starts)
        })
        .collect();
    let locate = |anchor: &Anchor, find: &Find| -> Option<(Location, usize)> {
        let (file, text) = texts.get(&anchor.source)?;
        let starts = lines.get(&anchor.source)?;
        let offset = offset(text, starts, anchor.line, anchor.column)?;
        let (start, length) = find_name(text, starts, offset, anchor.line, find)?;
        let line = starts.partition_point(|&s| s <= start);
        let column = text[starts[line - 1]..start].chars().count() + 1;
        Some((
            Location {
                file: file.clone(),
                line: line as u32,
                column: column as u32,
                length,
            },
            offset,
        ))
    };
    let mut symbols = Vec::with_capacity(declared.len());
    for (index, d) in declared.iter().enumerate() {
        let found = d
            .anchor
            .as_ref()
            .and_then(|(a, f)| Some((a, locate(a, f)?)));
        let mut arithmetic_declaration = None;
        let declaration = match (&d.shape, &found) {
            (Shape::Text(text), _) => match (d.kind, &d.anchor) {
                (SymbolKind::Local | SymbolKind::Parameter, Some((anchor, _))) => {
                    match types.get(anchor) {
                        Some(ty) => format!("{text}: {ty}"),
                        None => text.clone(),
                    }
                }
                _ => text.clone(),
            },
            (Shape::Header, Some((a, (_, offset)))) => {
                // Show `pub` written before the keyword.
                let text = &texts[&a.source].1;
                let start = starts_of_line(&lines[&a.source], *offset);
                let before = text[start..*offset].trim();
                let from = if before == "pub" {
                    start + text[start..].len() - text[start..].trim_start().len()
                } else {
                    *offset
                };
                if let Some(success) = arithmetic_results.get(a) {
                    arithmetic_declaration = Some(header(text, from, Some(success)));
                }
                header(text, from, None)
            }
            (Shape::Line, Some((a, (location, _)))) => {
                let text = &texts[&a.source].1;
                let starts = &lines[&a.source];
                let line = location.line as usize;
                let end = starts.get(line).copied().unwrap_or(text.len());
                public_declaration(text[starts[line - 1]..end].trim())
            }
            _ => d.name.clone(),
        };
        symbols.push(Symbol {
            kind: d.kind,
            name: d.name.clone(),
            declaration,
            arithmetic_declaration,
            doc: d.doc.clone(),
            location: found.map(|(_, (location, _))| location),
            exported: exported.contains(&index),
        });
    }
    let mut seen = HashSet::default();
    let mut found = Vec::new();
    let inferred_from = inferred_from.unwrap_or(references.len());
    for (index, (anchor, find, key)) in references.iter().enumerate() {
        let Some(&symbol) = keys.get(key) else {
            continue;
        };
        let Some((location, _)) = locate(anchor, find) else {
            continue;
        };
        if location.length == 0 || !seen.insert((location.clone(), symbol)) {
            continue;
        }
        found.push(Reference {
            location,
            symbol,
            ty: types.get(anchor).cloned(),
            inferred: index >= inferred_from,
        });
    }
    let unresolved = unresolved
        .iter()
        .filter_map(|(anchor, find)| Some(locate(anchor, find)?.0))
        .collect();
    // Never publish annotations from a partial or failed check. Unlike names
    // for completion, hints must describe exactly the current checked source.
    let inferred_bindings = if diagnostics.is_empty() {
        inferred_bindings
            .into_iter()
            .filter_map(|((anchor, name), ty)| {
                let ty = ty?;
                let (location, _) = locate(&anchor, &Find::After(name))?;
                Some(InferredBinding { location, ty })
            })
            .collect()
    } else {
        Vec::new()
    };
    let diagnostics = diagnostics
        .into_iter()
        .map(|found| diagnostic(found, &texts))
        .collect();
    let warnings = warnings
        .into_iter()
        .map(|found| (found.lint, diagnostic(found.diagnostic, &texts)))
        .collect();
    Analysis {
        diagnostics,
        warnings,
        symbols,
        references: found,
        inferred_bindings,
        sources: texts.into_values().collect(),
        unresolved,
        serial,
        wire_named,
        parameter_of,
    }
}

/// Byte offset of the start of the line holding `offset`.
fn starts_of_line(starts: &[usize], offset: usize) -> usize {
    starts[starts.partition_point(|&s| s <= offset) - 1]
}

/// Byte offset of a 1-based line and character column.
fn offset(text: &str, starts: &[usize], line: u32, column: u32) -> Option<usize> {
    let start = *starts.get((line as usize).checked_sub(1)?)?;
    let rest = &text[start..];
    let skip = (column as usize).saturating_sub(1);
    Some(start + rest.char_indices().nth(skip).map_or(rest.len(), |(i, _)| i))
}

fn word_char(c: char, dotted: bool) -> bool {
    c.is_alphanumeric() || c == '_' || (dotted && c == '.')
}

/// Whole-word occurrences of `name` in `text[from..to]`.
fn occurrences<'a>(
    text: &'a str,
    name: &'a str,
    from: usize,
    to: usize,
) -> impl Iterator<Item = usize> + 'a {
    let dotted = name.contains('.');
    text[from..to]
        .match_indices(name)
        .map(move |(i, _)| from + i)
        .filter(move |&i| {
            !text[..i]
                .chars()
                .next_back()
                .is_some_and(|c| word_char(c, dotted))
                && !text[i + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| word_char(c, dotted))
        })
}

/// Where `find` puts the name, from `offset` on `line`: its byte offset and
/// its length in characters.
fn find_name(
    text: &str,
    starts: &[usize],
    offset: usize,
    line: u32,
    find: &Find,
) -> Option<(usize, u32)> {
    let line_end = |line: usize| starts.get(line).map_or(text.len(), |&s| s - 1);
    // A header or an import spans a few lines at most.
    // The window end must not split a character, or slicing it panics.
    let near = |from: usize| {
        let mut to = text.len().min(from + 4096);
        while !text.is_char_boundary(to) {
            to -= 1;
        }
        to
    };
    let length = |name: &str| name.chars().count() as u32;
    match find {
        Find::At(length) => Some((offset, *length)),
        Find::After(name) => {
            let start = occurrences(text, name, offset, near(offset)).next()?;
            Some((start, length(name)))
        }
        Find::Before(name) => {
            let first = starts[line as usize - 1];
            let end = line_end(line as usize).max(offset);
            let start = occurrences(text, name, first, end)
                .filter(|&i| i <= offset)
                .last()?;
            Some((start, length(name)))
        }
        Find::Below(name) => {
            let next = starts.get(line as usize).copied()?;
            let start = occurrences(text, name, next, near(next)).next()?;
            Some((start, length(name)))
        }
        Find::Imported(name) => {
            let keyword = occurrences(text, "import", offset, near(offset)).next()?;
            let start = occurrences(text, name, keyword + 6, near(keyword)).next()?;
            Some((start, length(name)))
        }
    }
}

/// A declaration's header from its keyword up to the `:` that ends it,
/// outside brackets and strings, with runs of whitespace collapsed. With an
/// arithmetic result, replace the written return annotation at the outer arrow.
pub(super) fn header(text: &str, offset: usize, arithmetic_result: Option<&str>) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    let mut quote = None;
    let mut chars = text[offset..].chars();
    while let Some(c) = chars.next() {
        if out.len() > 2000 {
            out.push('…');
            break;
        }
        if let Some(q) = quote {
            out.push(c);
            if c == '\\' {
                out.extend(chars.next());
            } else if c == q {
                quote = None;
            }
            continue;
        }
        if let Some(success) = arithmetic_result
            && depth == 0
            && c == '-'
            && chars.as_str().starts_with('>')
        {
            out.truncate(out.trim_end().len());
            out.push_str(" -> ");
            out.push_str(success);
            break;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ':' | '\n' if depth <= 0 => break,
            '#' => {
                chars.by_ref().find(|&c| c == '\n');
                continue;
            }
            _ => {}
        }
        if c.is_whitespace() {
            if !out.ends_with([' ', '(', '[']) {
                out.push(' ');
            }
        } else {
            if matches!(c, ')' | ']' | ',') && out.ends_with(' ') {
                out.pop();
            }
            out.push(c);
        }
    }
    public_declaration(&out.trim().replace(",)", ")").replace(",]", "]"))
}

/// Keep std-only `__max(N)` and `__open_mode` markers out of public headers
/// and field declarations, without touching the same text inside a default's
/// string literal.
fn public_declaration(text: &str) -> String {
    if !text.contains("__max(") && !text.contains("__open_mode") {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut chars = text.chars();
    let mut quote = None;
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            out.push(c);
            if c == '\\' {
                out.extend(chars.next());
            } else if c == q {
                quote = None;
            }
            continue;
        }
        if c == '_' && chars.as_str().starts_with("_max(") && out.trim_end().ends_with(']') {
            for _ in 0..5 {
                chars.next();
            }
            chars.by_ref().find(|&c| c == ')');
            if out.ends_with(' ') {
                out.pop();
            }
            continue;
        }
        if c == '_'
            && chars.as_str().starts_with("_open_mode")
            && ["str", "strview", "substr"]
                .iter()
                .any(|name| out.trim_end().ends_with(name))
        {
            for _ in 0.."_open_mode".len() {
                chars.next();
            }
            if out.ends_with(' ') {
                out.pop();
            }
            continue;
        }
        if matches!(c, '\'' | '"') {
            quote = Some(c);
        }
        out.push(c);
    }
    out
}

/// The public form of a recorded diagnostic. One without a position is
/// placed at the start of the checked file.
fn diagnostic(
    found: crate::diagnostic::Diagnostic,
    texts: &HashMap<Arc<str>, (File, Arc<str>)>,
) -> Diagnostic {
    let Some(position) = found.position else {
        return Diagnostic {
            file: None,
            line: 1,
            column: 1,
            message: found.message,
        };
    };
    let file = position.file.map(|source| {
        texts
            .get(&source)
            .map(|(file, _)| file.clone())
            .unwrap_or_else(|| File::Path(PathBuf::from(&*source)))
    });
    Diagnostic {
        file,
        line: position.line,
        column: position.column,
        message: found.message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_ends_at_its_colon_outside_brackets() {
        let text = "pub def f[T: Show](a: dict[str, i64] = {\"k\": 1},\n    b: &mut T) -> i64:\n    pass\n";
        assert_eq!(
            header(text, 4, None),
            "def f[T: Show](a: dict[str, i64] = {\"k\": 1}, b: &mut T) -> i64"
        );
    }

    #[test]
    fn public_headers_hide_std_ceiling_metadata_but_preserve_string_defaults() {
        let text =
            "def f(n: Positive[i64] __max(64), label: str = \"__max(10)\") -> ():\n    pass\n";
        assert_eq!(
            header(text, 0, None),
            "def f(n: Positive[i64], label: str = \"__max(10)\") -> ()"
        );
        assert_eq!(
            public_declaration("pub depth: NonNegative[i64] __max(1024)"),
            "pub depth: NonNegative[i64]"
        );
        assert_eq!(
            header(
                "def open(path: &str, mode: &str __open_mode, note: str = \"__open_mode\") -> ():\n    pass\n",
                0,
                None,
            ),
            "def open(path: &str, mode: &str, note: str = \"__open_mode\") -> ()"
        );
    }

    #[test]
    fn arithmetic_declarations_use_the_checked_success_type() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.plenty");
        std::fs::write(&path, "import std.test.arithmetic\n").unwrap();
        let analysis = analyze(&path, None, HashMap::default());
        assert!(
            analysis.diagnostics.is_empty(),
            "{:?}",
            analysis.diagnostics
        );

        let symbol = |name| analysis.symbols.iter().find(|s| s.name == name).unwrap();
        let offset = symbol("std.test.arithmetic.TestNumber.offset");
        assert!(
            offset
                .declaration
                .ends_with("->Result[TestNumber,OverflowError[TestNumber]]")
        );
        assert_eq!(
            offset.arithmetic_declaration.as_deref(),
            Some("pub def offset(self, delta: i64, bias: i64 = 0) -> TestNumber")
        );
        let pair = symbol("std.test.arithmetic.TestNumber.pair");
        assert!(pair.declaration.ends_with("-> (PairOutcome)"));
        assert_eq!(
            pair.arithmetic_declaration.as_deref(),
            Some("pub def pair(self, delta: i64) -> (TestNumber, i64)")
        );
        assert!(
            symbol("std.test.arithmetic.plain_offset")
                .arithmetic_declaration
                .is_none()
        );
    }

    #[test]
    fn a_diagnostic_keeps_its_position() {
        use crate::diagnostic::{Diagnostic as Found, Position};
        let at = Position {
            file: Some("/a b/c:d.plenty".into()),
            line: 3,
            column: 7,
        };
        // The message's own text is never read for a position.
        let found = diagnostic(
            Found::new(Some(at), "x.plenty:1:2: expected i64, got str"),
            &HashMap::default(),
        );
        assert_eq!((found.line, found.column), (3, 7));
        assert_eq!(found.message, "x.plenty:1:2: expected i64, got str");
        assert_eq!(found.file, Some(File::Path("/a b/c:d.plenty".into())));
        let found = diagnostic(Found::new(None, "/a/b.plenty:3:7: x"), &HashMap::default());
        assert_eq!((found.file, found.line, found.column), (None, 1, 1));
        assert_eq!(found.message, "/a/b.plenty:3:7: x");
    }

    /// Recovery keeps one diagnostic per failure: the same wording at two
    /// sites is two diagnostics.
    #[test]
    fn identical_errors_at_two_sites_are_both_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.plenty");
        std::fs::write(
            &path,
            "def f() -> i64:\n    return \"a\"\n\ndef g() -> i64:\n    return \"a\"\n",
        )
        .unwrap();
        let found = analyze(&path, None, HashMap::default()).diagnostics;
        let sites: Vec<_> = found.iter().map(|d| (d.line, &*d.message)).collect();
        assert_eq!(sites.len(), 2, "{found:?}");
        assert_eq!(sites[0].1, sites[1].1);
        assert_ne!(sites[0].0, sites[1].0);
        assert!(found.iter().all(|d| d.file.is_some()), "{found:?}");
    }

    fn outer() -> Recorder {
        Recorder {
            overlay: [(PathBuf::from("outer.plenty"), String::new())]
                .into_iter()
                .collect(),
            ..Recorder::default()
        }
    }

    fn outer_is_installed() -> bool {
        active() && RECORDER.with_borrow(|r| r.overlay.contains_key(Path::new("outer.plenty")))
    }

    #[test]
    fn a_nested_analysis_restores_the_outer_recorder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.plenty");
        std::fs::write(&path, "def f() -> i64:\n    return \"a\"\n").unwrap();
        let recording = Recording::start(outer());
        let inner = analyze(&path, None, HashMap::default());
        assert_eq!(inner.diagnostics.len(), 1, "{:?}", inner.diagnostics);
        assert!(outer_is_installed());
        assert!(recording.finish().diagnostics.is_empty());
        assert!(!active());
    }

    #[test]
    fn an_unwind_restores_the_outer_recorder() {
        let recording = Recording::start(outer());
        let unwound = std::panic::catch_unwind(|| {
            let _inner = Recording::start(Recorder::default());
            panic!("unwind through an analysis");
        });
        assert!(unwound.is_err());
        assert!(outer_is_installed());
        drop(recording);
        assert!(!active());
        assert!(RECORDER.with_borrow(|r| r.overlay.is_empty()));
    }

    #[test]
    fn names_are_found_from_their_anchors() {
        let text = "class Point:\n    pub x: i64\n@copy\nenum Color:\n    Red\n";
        let starts: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        assert_eq!(
            find_name(text, &starts, 0, 1, &Find::After("Point".into())),
            Some((6, 5))
        );
        let ty = text.find("i64").unwrap();
        assert_eq!(
            find_name(text, &starts, ty, 2, &Find::Before("x".into())),
            Some((text.find("x:").unwrap(), 1))
        );
        let color = text.find("enum").unwrap();
        assert_eq!(
            find_name(text, &starts, color, 3, &Find::Below("Red".into())),
            Some((text.find("Red").unwrap(), 3))
        );
    }

    #[test]
    fn a_search_window_ends_on_a_character_boundary() {
        // Byte 4096 falls inside a two-byte "é", so the window must stop short.
        let text = format!("def f() -> ():\n# {}\n", "é".repeat(2100));
        let starts: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        assert!(!text.is_char_boundary(4096));
        assert_eq!(
            find_name(&text, &starts, 0, 1, &Find::After("f".into())),
            Some((4, 1))
        );
        assert_eq!(
            find_name(&text, &starts, 0, 1, &Find::After("missing".into())),
            None
        );
    }
}
