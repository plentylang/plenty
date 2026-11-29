//! Placement of derived SQLite rows into exclusive, unpublished list storage.
use super::serial::body;
use super::*;

impl Lower<'_> {
    // Only generated AST can name these operations (the prefix contains '$').
    pub(super) fn sqlite_reserved(
        &mut self,
        action: &str,
        types: &[TypeRef],
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        use crate::collection::ReservedRow as R;
        let expected = if matches!(action, "text" | "bytes" | "reserve") {
            1
        } else {
            2
        };
        if types.len() != expected {
            return Err(at.error("unexpected SQLite type argument count"));
        }
        let Some(row) = types[0].resolve(self.aliases)? else {
            return Err(at.error("expected reserved class row"));
        };
        let action = match action {
            "text" => R::Text,
            "bytes" => R::Bytes,
            "reserve" => R::Reserve,
            "begin" => R::Begin,
            "publish" => R::Publish,
            "abort" => R::Abort,
            index => R::Put(index.parse()?),
        };
        let op = CollectionOp::ReservedRow(Ty::List(Arc::new(row)), action);
        let (inputs, output) = op.signature();
        if args.len() != inputs.len() {
            return Err(at.error("unexpected reserved row operands"));
        }
        for (arg, ty) in args.iter().zip(inputs) {
            let actual = self.value(arg, ops)?;
            self.same(Some(actual), Some(ty), at)?;
        }
        ops.push(Op::Collection(op));
        Ok(Some(output))
    }
}

pub(super) fn direct_shape<'a>(
    ty: &Ty,
    aliases: &'a TypeAliases,
) -> Option<&'a classes::ClassDecl> {
    let Ty::Class(class) = ty else {
        return None;
    };
    let decl = aliases.data.serial_row_declaration(ty)?;
    let fields = &class.get().fields;
    // Explicit constructors (including defaults) and handwritten decoders
    // must run. Emit placements only for field types this protocol can own.
    let simple = |ty: &Ty| {
        matches!(ty, Ty::Bool | Ty::Str)
            || ty.is_numeric()
            || matches!(ty, Ty::Class(c) if c.name.as_ref() == "std.bytes.Bytes")
    };
    let supported = |ty: &Ty| {
        simple(ty)
            || matches!(ty, Ty::Enum(e) if e.is_option() && e.get().variants.iter().flat_map(|v| v.fields.iter()).all(simple))
    };
    if decl.derived_decode.is_none()
        || decl
            .methods
            .iter()
            .any(|f| matches!(f.name.as_str(), "__init__" | "__del__"))
        || !(1..=64).contains(&fields.len())
        || !fields
            .iter()
            .all(|(_, ty)| supported(ty) && !ty.flat_field())
    {
        return None;
    }
    Some(decl)
}

/// A private SQLite call specialization. Never replace a user constructor or
/// decoder. The fallback remains the template for shapes without direct slots.
pub(super) fn expand(
    name: &str,
    actual: &[Argument],
    template: &Function,
    replacements: &mut generics::Substitution,
    aliases: &TypeAliases,
    at: &Token,
) -> Result<Option<Arc<Function>>> {
    use std::fmt::Write;
    let Some(ty @ Ty::Class(class)) = actual[0].as_type() else {
        return Ok(None);
    };
    let Some(decl) = direct_shape(ty, aliases) else {
        return Ok(None);
    };
    let fields = &class.get().fields;
    let mut names = ["wrap", "decode", "at", "Step", "Fault", "error", "absent"]
        .map(|n| (n, format!("std.serial.{n}")))
        .to_vec();
    names.extend([
        ("begin", "$sqlite_reserved_begin".into()),
        ("publish", "$sqlite_reserved_publish".into()),
        ("abortrow", "$sqlite_reserved_abort".into()),
        ("fill", "std.db.sqlite.rows.fill_reserved".into()),
        ("stmtref", "std.db.sqlite.rows.stmtref".into()),
        ("colindex", "std.db.sqlite.rows.colindex".into()),
        ("rawtext", "std.db.sqlite.row_text".into()),
        ("rawbytes", "std.db.sqlite.row_bytes".into()),
        ("rowtext", "std.db.sqlite.rows.payload_text".into()),
        ("rowbytes", "std.db.sqlite.rows.payload_bytes".into()),
    ]);
    let mut generated = template.clone();
    if name.ends_with("append_or_move") {
        generated.body = body(
            "    mut seen = 0u64\n    begin[T,E](out)\n    match fill[T,E,D](out, source, &mut seen):\n        case Err(e):\n            abortrow[T,E](out, seen)\n            return Err(e)\n        case Ok(_):\n            publish[T,E](out,seen)\n    Ok(())\n",
            at,
            &names,
        )?;
    } else {
        let mut code = String::from(
            "    wrap(source.start_object())?\n    while True:\n        match wrap(source.next_key())?:\n            case Nothing:\n                break\n            case Some(key):\n                match key:\n",
        );
        let mut missing = String::new();
        let puts: Vec<_> = (0..fields.len()).map(|i| format!("put{i}")).collect();
        for (i, (field, t)) in fields.iter().enumerate() {
            let wire = decl
                .wire_names
                .iter()
                .find(|(j, _)| *j == i)
                .map_or(field, |(_, w)| &w.name);
            let bit = 1u64 << i;
            let label = format!("Field{i}");
            replacements.insert(label.clone(), generics::type_ref(t, at));
            names.push((&puts[i], format!("$sqlite_reserved_{i}")));
            let optional = matches!(t, Ty::Enum(e) if e.is_option());
            let def;
            let inner = if let Ty::Enum(e) = t {
                def = e.get();
                def.variants
                    .iter()
                    .flat_map(|v| &v.fields)
                    .next()
                    .unwrap_or(t)
            } else {
                t
            };
            let reader = if *inner == Ty::Str {
                Some("rowtext")
            } else if matches!(inner, Ty::Class(c) if c.name.as_ref() == "std.bytes.Bytes") {
                Some("rowbytes")
            } else {
                None
            };
            let raw = if *inner == Ty::Str {
                "rawtext"
            } else {
                "rawbytes"
            };
            let read = match reader {
                Some(f) if optional => format!(
                    "match at(wrap(source.null()), Step.Field({wire:?}))?:\n                            case True:\n                                Nothing\n                            case False:\n                                Some(at({f}({raw}[T,E](out, stmtref(source), colindex(source))), Step.Field({wire:?}))?)"
                ),
                Some(f) => format!(
                    "at({f}({raw}[T,E](out, stmtref(source), colindex(source))), Step.Field({wire:?}))?"
                ),
                None => format!("at(decode[{label}, E, D](source), Step.Field({wire:?}))?"),
            };
            writeln!(code,"                    case {wire:?}:\n                        if (*seen & {bit}u64) != 0u64:\n                            return at[(),E](Err(error(source.reject(Fault.DuplicateField(key)))), Step.Field(key))\n                        item{i}: {label} = {read}\n                        put{i}[T,E](out, item{i})\n                        *seen = *seen | {bit}u64").unwrap();
            if matches!(t, Ty::Enum(e) if e.is_option()) {
                writeln!(missing, "    if (*seen & {bit}u64) == 0u64:\n        value{i} = absent[{label},E,D](source, &{wire:?})?\n        put{i}[T,E](out, value{i})\n        *seen = *seen | {bit}u64").unwrap();
                continue;
            }
            writeln!(missing,"    if (*seen & {bit}u64) == 0u64:\n        return at[(),E](Err(error(source.reject(Fault.MissingField({wire:?})))), Step.Field({wire:?}))").unwrap();
        }
        code.push_str("                    case _:\n                        at(wrap(source.unknown_key(&key)), Step.Field(key))?\n");
        code.push_str(&missing);
        code.push_str("    Ok(())\n");
        generated.body = body(&code, at, &names)?;
    }
    Ok(Some(Arc::new(generated)))
}
