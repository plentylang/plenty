//! Load allocator support only where selection is used. Adding unused
//! definitions can renumber generic instances in ordinary executables.
use super::*;
use crate::frontend::scoped_alloc;

// Keep source positions rather than another copy of each identifier.
// The position survives specialization and cloning of the selected body.
#[derive(Default)]
pub(in crate::frontend) struct LocalUses {
    selection: bool,
    positions: HashSet<(Option<FileId>, u32, u32)>,
    pub(in crate::frontend) experimental: bool,
}

impl LocalUses {
    pub(in crate::frontend) fn contains(&self, at: &Token) -> bool {
        self.positions.contains(&(at.file, at.line, at.column))
    }
}

// Local calls may dispatch indirectly. A bare local value matters only
// when a declaration in the entry module has the same spelling. Other
// modules' declaration names are already qualified.
#[derive(Default)]
pub(super) struct CollectLocals {
    experimental: bool,
    names: HashSet<String>,
    uses: std::sync::Mutex<LocalUses>,
}

impl CollectLocals {
    pub(super) fn bind_primitive(&self, name: &str) -> bool {
        if !scoped_alloc::primitive(name, self.experimental) {
            return false;
        }
        self.uses.lock().unwrap().selection = true;
        true
    }

    pub(super) fn record(&self, e: &Expr) {
        if let Expression::Name(name) = &e.kind
            && !self.names.contains(name)
        {
            return;
        }
        let at = &e.at;
        let mut uses = self.uses.lock().unwrap();
        uses.positions.insert((at.file, at.line, at.column));
    }
}

pub(in crate::frontend) fn resolve(
    mut loader: Loader,
    at: Token,
    require_main: bool,
    experimental: bool,
    specialize: bool,
) -> Result<Resolved> {
    let mut support = false;
    for module in &mut loader.modules {
        if module.name.starts_with("std.") || (!experimental && !module.mentions_selection) {
            continue;
        }
        if experimental
            && module.name.is_empty()
            && let Some(name) = module
                .names()
                .find(|name| scoped_alloc::reserved(name, true))
        {
            let (_, declaration) = module.declaration(name).unwrap();
            return Err(declaration.error(format!(
                "name `{name}` reserved by the scoped allocator experiment"
            )));
        }
        support = support || {
            let declared: Vec<_> = module
                .names()
                .filter(|name| scoped_alloc::primitive(name, experimental))
                .cloned()
                .collect();
            // Block imports only bind names in their lexical scope. Let
            // resolution disambiguate those calls once support is loaded.
            let imports = &module.imports[..module.imports.len() - module.block_import_count];
            let methods = module.classes.iter_mut().flat_map(|c| &mut c.methods);
            let enum_methods = module.enums.iter_mut().flat_map(|e| &mut e.methods);
            let mut functions = module
                .functions
                .iter_mut()
                .chain(methods)
                .chain(enum_methods);
            functions.any(|f| {
                scoped_alloc::needs_support(f, experimental, |name| {
                    declared.iter().any(|n| n == name) || imports.iter().any(|i| i.binding == name)
                })
            })
        };
    }
    if !support {
        return resolve_graph(loader, at, Resolution::normal(require_main));
    }
    let names = loader
        .modules
        .iter()
        .filter(|module| module.name.is_empty())
        .flat_map(Module::names)
        .cloned()
        .collect();
    let source = include_str!("../scoped_alloc/selection.inc");
    #[cfg(feature = "scoped-alloc-spike")]
    let source = if experimental {
        concat!(
            include_str!("../scoped_alloc/selection.inc"),
            include_str!("../../../experiments/scoped-allocators/support.inc")
        )
    } else {
        source
    };
    let (mut prelude, _) = parse(source, Some(Path::new("<scoped prelude>")), String::new())?;
    prelude
        .functions
        .iter_mut()
        .find(|f| f.name == "selected_handle")
        .unwrap()
        .name = "$scoped.current".into();
    let promote = prelude
        .functions
        .iter_mut()
        .find(|f| f.name == "promote_result")
        .unwrap();
    promote.name = "$scoped.promote".into();
    let selection = prelude
        .classes
        .iter_mut()
        .find(|c| c.name == "Selection")
        .unwrap();
    prelude.exports.remove(&selection.name);
    selection.name = "$scoped.selection".into();
    prelude.exports.insert(selection.name.clone());
    for method in &mut selection.methods {
        method.inputs[0].1.args[0].name = Some(selection.name.clone());
    }
    // A program cannot construct a guard or invoke its exit hook.
    let guard = prelude
        .classes
        .iter_mut()
        .find(|c| c.name == "Dispatch")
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
            unreachable!("selection guard in the allocator prelude")
        };
        call.kind = Expression::GenericCall(intrinsic.into(), vec![], std::mem::take(args));
    }
    let deps = loader.standard_imports(&prelude)?;
    loader.modules.push(prelude);
    loader.dependencies.push(deps);
    loader.owners.push(0);
    let collector = Arc::new(CollectLocals {
        names,
        experimental,
        ..CollectLocals::default()
    });
    let options = Resolution {
        require_main,
        local_uses: Some(Arc::clone(&collector)),
    };
    let mut program = resolve_graph(loader, at, options)?;
    let mut locals = std::mem::take(&mut *collector.uses.lock().unwrap());
    // A block import or local callable can account for every candidate.
    // In that case keep the ordinary program and its full language support.
    if !locals.selection {
        program
            .functions
            .retain(|f| !scoped_alloc::reserved(&f.name, experimental));
        program
            .classes
            .retain(|c| !scoped_alloc::reserved(&c.name, experimental));
        return Ok(program);
    }
    locals.experimental = experimental;
    scoped_alloc::select(program, locals, specialize)
}
