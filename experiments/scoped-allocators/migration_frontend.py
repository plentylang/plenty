"""Remove only the compiler rules dedicated to methods in the simple trial."""
import re

FILES = (
    "frontend.rs", "frontend/allocator_storage.rs", "frontend/retained_allocator.rs",
    "frontend/calls.rs", "frontend/functions.rs", "frontend/generics.rs",
    "frontend/generators.rs", "frontend/generics/allocator_algebra.rs", "selected_lists.rs",
)


def reduced(path, text):
    # Work on the copied sources, anchored to the definitions in this
    # experiment. Stop on a missing or ambiguous shape after compiler edits.
    def replace(pattern, replacement=""):
        nonlocal text
        text, count = re.subn(pattern, replacement, text, flags=re.MULTILINE | re.DOTALL)
        if count != 1:
            raise ValueError(f"{path}: {count} matches for {pattern}")

    def span(start, end, replacement=""):
        replace("^" + re.escape(start) + ".*?(?=^" + re.escape(end) + ")", replacement)

    if path == "frontend/generics/allocator_algebra.rs":
        return ""
    if path == "selected_lists.rs":
        # Without the explicit methods the ordinary compiler sees these
        # opcodes only here. Enumerate the four operations sharing this rule.
        replace(r"ALLOCATOR_SET_UNION\.\.=ALLOCATOR_SET_SYMMETRIC_DIFFERENCE",
                "ALLOCATOR_SET_UNION\n                | ALLOCATOR_SET_INTERSECTION\n"
                "                | ALLOCATOR_SET_DIFFERENCE\n                | ALLOCATOR_SET_SYMMETRIC_DIFFERENCE")
    elif path == "frontend/allocator_storage.rs":
        span("pub(super) fn set_result_opcode", "pub(super) fn named")
        span("    /// Only a direct call", "    pub(super) fn allocator_storage")
        replace(r" \|\| set_result_opcode\(name\).is_some\(\)")
        for name in ("into_values", "text_split", "text_split_whitespace", "text_splitlines",
                     "text_case", "text_strip", "text_repeat", "clist_slice", "dict_set"):
            replace(rf'^ +\| "__allocator_{name}"\n')
    elif path == "frontend/retained_allocator.rs":
        span('            "__allocator_dict_set"', '            "__allocator_text_replace"')
        replace(r'"__allocator_clist_slice" \| ')
        span('                let (opcode, list) = if name == "__allocator_clist_slice"',
             '                    vec![handle, source, bound.clone()', """                let element = Arc::new(element);
                let list = Ty::List(element.clone());
                self.check_slice_element(&list, &element, at)?;
                let source = Ty::View(element, false);
                let bound = crate::sum::option(Ty::I64);
                (
                    code::ALLOCATOR_LIST_SLICE,
""")
        # The public wrappers no longer need intrinsic call signatures.
        # Ordinary operations under selection use the runtime opcodes directly.
        for first, following in [("into_values", "box"), ("text_split", "field_repr"), ("text_case", "sqlite_text")]:
            span(f'            "__allocator_{first}"', f'            "__allocator_{following}"')
        span("            _ => {\n                let opcode = allocator_storage", "        };",
             '            _ => unreachable!("checked allocator intrinsic"),\n')
        replace("opcode, mut inputs,", "opcode, inputs,")
        replace(r"zip\(&mut inputs\)", "zip(&inputs)")
        span("            if matches!(\n                opcode,\n                code::ALLOCATOR_SET_UNION",
             "        }\n", "            self.same(Some(actual), Some(expected.clone()), &arg.at)?;\n")
    elif path == "frontend/functions.rs":
        span("    /// Named/default forwarding wrappers whose callers", "    /// Named/default adapters")
        replace(r"^    /// Only concrete instances.*?\n +pub\(super\) allocator_to_set.*?\n")
    elif path == "frontend.rs":
        span("        } else if matches!(sig.inputs.as_slice(), [_, (_, Ty::KeyView",
             "        } else if let Some(kind) = extremum")
        span("    let allocator_to_set =", '        return Err(f.at.error("dictionary key views',
             "    if types.iter().any(Ty::dictionary_view) || output.as_ref().is_some_and(Ty::dictionary_view) {\n")
        replace(r"^    if allocator_to_set \{.*?^    \}\n")
        # SignatureContext is down to one field, the position of named arguments.
        span("    register_with_body(\n        symbol,\n", "/// [`register_resolved`]",
             "    register_with_body(symbol, f, &f.body, resolved, aliases, sigs, None)\n}\n\n")
        replace("context: SignatureContext<'_>", "parameter_order: Option<&[usize]>")
        replace(r"context\n +\.parameter_order", "parameter_order")
    elif path in ("frontend/generics.rs", "frontend/calls.rs", "frontend/generators.rs"):
        replace(r"SignatureContext \{\n +parameter_order: (.*?)\n.*?^ +\},", r"\1")
        if path == "frontend/calls.rs":
            span('        if name == "__plenty_class_std.alloc.Allocator.split_text"', "        let named = args")
        elif path == "frontend/generics.rs":
            span("        // Check at every source call, including cache hits", "        // As in the ordinary stable sort,")
            span("            if wrapper {\n                self.sigs.clist_slice_wrappers", "            self.generics\n                .specialization_depths")
            replace(r"^mod allocator_algebra;\n")
            replace(r"^        if allocator_storage::algebra_template.*?^        \}\n")
            span("            // Infer only K,", "                &template,\n", """            if matches!(ty, Ty::KeyView(_)) {
                return Err(arg.at.error(format!(
                    "{ty} is local-only; dictionary views cannot be passed to this call"
                )));
            }
            infer(
                pattern,
                &ty,
""")
            replace(r"^        if matches!\(arguments.as_slice\(\), \[_, Ty::KeyView.*?^        \}\n")
    else:
        raise ValueError(path)
    return text
