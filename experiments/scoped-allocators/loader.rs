//! Resolve the experiment's prelude in its own module. Adding unused
//! definitions can renumber generic instances in ordinary executables.
use super::*;
use crate::frontend::scoped_alloc;

// Keep source positions rather than another copy of each identifier.
// The position survives specialization and cloning of the selected body.
#[derive(Default)]
pub(in crate::frontend) struct LocalUses(HashSet<(Option<FileId>, u32, u32)>);

impl LocalUses {
    pub(in crate::frontend) fn contains(&self, at: &Token) -> bool {
        self.0.contains(&(at.file, at.line, at.column))
    }
}

// Local calls may dispatch indirectly. A bare local value matters only
// when a declaration in the entry module has the same spelling. Other
// modules' declaration names are already qualified.
#[derive(Default)]
pub(super) struct CollectLocals {
    names: HashSet<String>,
    uses: std::sync::Mutex<LocalUses>,
}

impl CollectLocals {
    pub(super) fn record(&self, e: &Expr) {
        if let Expression::Name(name) = &e.kind
            && !self.names.contains(name)
        {
            return;
        }
        let at = &e.at;
        let mut uses = self.uses.lock().unwrap();
        uses.0.insert((at.file, at.line, at.column));
    }
}

pub(in crate::frontend) fn load(
    path: &Path,
    graph: &crate::project::SourceGraph,
) -> Result<(Resolved, Option<LocalUses>)> {
    let (mut loader, at) = read_graph(path, graph, None, false)?;
    let mut support = false;
    for (source, &index) in &loader.loaded {
        if !matches!(source, ModuleSource::File(_)) {
            continue;
        }
        let module = &mut loader.modules[index];
        if module.name.is_empty()
            && let Some(name) = module.names().find(|name| scoped_alloc::reserved(name))
        {
            let (_, declaration) = module.declaration(name).unwrap();
            return Err(declaration.error(format!(
                "name `{name}` reserved by the scoped allocator experiment"
            )));
        }
        support = support || {
            let declared: Vec<_> = module
                .names()
                .filter(|name| scoped_alloc::primitive(name))
                .cloned()
                .collect();
            let methods = module.classes.iter_mut().flat_map(|c| &mut c.methods);
            let enum_methods = module.enums.iter_mut().flat_map(|e| &mut e.methods);
            let mut functions = module
                .functions
                .iter_mut()
                .chain(methods)
                .chain(enum_methods);
            functions.any(|f| {
                scoped_alloc::needs_support(f, |name| {
                    declared.iter().any(|n| n == name)
                        || module.imports.iter().any(|i| i.binding == name)
                })
            })
        };
    }
    if !support {
        return Ok((resolve_graph(loader, at, Resolution::normal(true))?, None));
    }
    let names = loader
        .modules
        .iter()
        .filter(|module| module.name.is_empty())
        .flat_map(Module::names)
        .cloned()
        .collect();
    let (mut prelude, _) = parse(
        include_str!("support.inc"),
        Some(Path::new("<scoped prelude>")),
        String::new(),
    )?;
    // A program cannot construct a guard or invoke its exit hook.
    let guard = prelude
        .classes
        .iter_mut()
        .find(|c| c.name == "SpikeDispatch")
        .unwrap();
    prelude.exports.remove(&guard.name);
    guard.name = scoped_alloc::DISPATCH.into();
    prelude.exports.insert(guard.name.clone());
    // The guard carries one retained handle privately between the two
    // calls. Give it the same opaque type as std.alloc's private field.
    guard.fields[0].1 = generics::type_ref(&crate::collection::allocator_handle(), &guard.at);
    for method in &mut guard.methods {
        method.inputs[0].1.args[0].name = Some(guard.name.clone());
        let Some(stmt) = method.body.first_mut() else {
            continue;
        };
        let (call, intrinsic) = match &mut stmt.kind {
            Statement::SetIndex { value, .. } => (value, "$scoped.enter"),
            Statement::Expr(value) if method.name == "__exit__" => (value, "$scoped.restore"),
            _ => continue,
        };
        let Expression::Call(_, args) = &mut call.kind else {
            unreachable!("selection guard in the experiment prelude")
        };
        call.kind = Expression::GenericCall(intrinsic.into(), vec![], std::mem::take(args));
    }
    let deps = loader.standard_imports(&prelude)?;
    loader.modules.push(prelude);
    loader.dependencies.push(deps);
    loader.owners.push(0);
    let collector = Arc::new(CollectLocals {
        names,
        ..CollectLocals::default()
    });
    let options = Resolution {
        require_main: true,
        local_uses: Some(Arc::clone(&collector)),
    };
    let program = resolve_graph(loader, at, options)?;
    let locals = std::mem::take(&mut *collector.uses.lock().unwrap());
    Ok((program, Some(locals)))
}
