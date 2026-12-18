//! Resolve the experiment's prelude in its own module. Adding unused
//! definitions can renumber generic instances in ordinary executables.
use super::*;
use crate::frontend::scoped_alloc;

pub(in crate::frontend) fn load(
    path: &Path,
    graph: &crate::project::SourceGraph,
) -> Result<Resolved> {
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
            let methods = module.classes.iter_mut().flat_map(|c| &mut c.methods);
            let enum_methods = module.enums.iter_mut().flat_map(|e| &mut e.methods);
            let mut functions = module
                .functions
                .iter_mut()
                .chain(methods)
                .chain(enum_methods);
            functions.any(|f| {
                scoped_alloc::needs_support(f, |name| {
                    module.imports.iter().any(|i| i.binding == name)
                })
            })
        };
    }
    if support {
        let (prelude, _) = parse(
            include_str!("support.inc"),
            Some(Path::new("<scoped prelude>")),
            String::new(),
        )?;
        let deps = loader.standard_imports(&prelude)?;
        loader.modules.push(prelude);
        loader.dependencies.push(deps);
        loader.owners.push(0);
    }
    resolve_graph(loader, at, true)
}
