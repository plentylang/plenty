//! Read public declarations directly from the embedded modules. Parsing one
//! module needs neither import resolution nor an application on disk.
use super::*;

/// Public declarations matching a fully qualified name or a short name.
/// An overloaded name can have several signatures. Compiler facilities with
/// no source declaration are identified as such.
pub fn standard_declarations(query: &str) -> Result<Vec<(String, String)>> {
    let mut found = Vec::new();
    for name in public_modules() {
        let local = if query.starts_with("std.") {
            let Some(rest) = query.strip_prefix(name).and_then(|s| s.strip_prefix('.')) else {
                continue;
            };
            rest
        } else {
            query
        };
        let source = ModuleSource::Standard(name);
        let text = ModuleSource::standard_source(name);
        let (module, _) = parse_source(&source, text, name.to_owned())?;
        let mut add = |item: &str, at: &Token, doc: &str, line: bool| {
            if item != local && (query.contains('.') || item.rsplit('.').next() != Some(local)) {
                return;
            }
            let start = text
                .split_inclusive('\n')
                .take((at.line as usize).saturating_sub(1))
                .map(str::len)
                .sum::<usize>();
            let mut declaration = if line {
                text[start..]
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            } else {
                ide::header(text, start, None)
            };
            if !doc.is_empty() {
                declaration.push('\n');
                declaration.push_str(doc);
            }
            found.push((format!("{name}.{item}"), declaration));
        };
        for f in &module.functions {
            let item = f.name.strip_prefix("$const.").unwrap_or(&f.name);
            if module.exports.contains(item) {
                add(item, &f.at, &f.doc, module.constants.contains(item));
            }
        }
        let classes = module
            .classes
            .iter()
            .map(|c| (&c.name, &c.at, &c.methods, Some(&c.public_members)));
        let enums = module
            .enums
            .iter()
            .map(|e| (&e.name, &e.at, &e.methods, Some(&e.public_members)));
        let protocols = module
            .protocols
            .iter()
            .map(|p| (&p.name, &p.at, &p.methods, None));
        for (owner, at, methods, members) in classes.chain(enums).chain(protocols) {
            if module.exports.contains(owner) {
                add(owner, at, "", false);
                for f in methods {
                    if members.is_none_or(|public| public.contains(&f.name)) {
                        add(
                            &format!("{owner}.{}", operators::source_hook(&f.name)),
                            &f.at,
                            &f.doc,
                            false,
                        );
                    }
                }
            }
        }
        for alias in &module.declarations {
            if module.exports.contains(&alias.name) {
                add(&alias.name, &alias.at, "", true);
            }
        }
        for item in module.facility_exports {
            if item.rsplit('.').next() == Some(local) {
                found.push((
                    format!("{name}.{local}"),
                    "Compiler-provided facility".to_owned(),
                ));
            }
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}
