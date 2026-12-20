"""Translate just the single-line call shapes in the pinned B13 test inputs."""
import re
from textwrap import indent

ALGEBRA = ("union", "intersection", "difference", "symmetric_difference")
FILES = ("byte_case_strip", "consumers", "copy_view", "dict_set", "join_bytes", "key_view", "replace_bytes",
         "set_algebra", "slice_text", "slice_clist", "split_bytes")
EXTRA = {
    "alloc_pool_budget": "fixed_collections_",
    "capacity_contracts": "providers_report_their_limits",
    "dictionary_views": "selected_into_values",
}
CALL = re.compile(r'\b(?P<provider>alloc\.system\(\)|\w+)\.(?P<name>\w+)(?P<types>\[[\w, ]+\])?\(')
# The text receivers in these fixtures are variables, string literals or views.
RECEIVER = r'(?:"(?:\\.|[^"\\])*"|&?\w+(?:\[[^]]+\]|\.keys\(\))?)'


def policy(snapshot):
    module = snapshot("tests/test_std_alloc_set_algebra.rs")
    return module.split('const POLICY: &str = r#"', 1)[1].split('"#;', 1)[0]


def traps(snapshot):
    prelude = policy(snapshot)
    for name, module, case, message in [
        ("split_text", "slice_text", "selected_split_text_traps", b"string split requires a nonempty separator"),
        ("split_bytes", "split_bytes", "empty_separator_traps", b"bytes.split: separator is empty"),
    ]:
        part = snapshot(f"tests/test_std_alloc_{module}.rs").split("fn " + case, 1)[1]
        source = part.split('r#"', 1)[1].split('"#', 1)[0].replace("{POLICY}", prelude)
        yield name, source, message


def book_clients(snapshot):
    for page, call in [("design/stdlib/alloc", "per_request.fixed_list"),
                       ("tutorial/08-resources/06-split-lines", "out.splitlines_text")]:
        text = snapshot(f"book/src/{page}.md")
        body, = [b for b in re.findall(r"(?ms)^```plenty\n(.*?)^```", text) if call in b]
        yield "alloc", "book_" + page.split("/")[-1], body, [call.split(".")[1]] * body.count(call)


def clients(snapshot, methods):
    files = {f: snapshot(f"tests/test_std_alloc_{f}.rs") for f in FILES}
    files["fixed_list"] = snapshot("tests/test_fixed_list.rs")
    files.update({f: snapshot(f"tests/test_{f}.rs") for f in EXTRA})
    calls = "".join(f"    show(out.{method}({a}, {b})?)?\n" for method in ALGEBRA
                    for a, b in (("view", "&b"), ("&a", "right.keys()"), ("left.keys()", "right.keys()")))
    for module, text in files.items():
        for name, part in re.findall(r"(?ms)^fn (\w+)\(\) \{\n(.*?)^\}", text):
            if module in EXTRA:
                if not name.startswith(EXTRA[module]):
                    continue
            elif not any(run in part for run in ("assert_stdout(", "native(", "run_stdout(")):
                continue
            # The first raw string is the success case. Later ones may
            # contain expected output or a client that must be rejected.
            match = re.search(r'r#"(.*?)"#', part, flags=re.DOTALL)
            if match:
                body = match[1]
                if "def main(" not in body:
                    continue
                prelude = ""
                if module == "dictionary_views":
                    body = body.replace("{}", "{POLICY}", 1)
                if body.startswith(("{BUDGET}", "{POLICY}", "{COUNTER}")):
                    key = body[1:body.index("}")]
                    prefix = text if f"const {key}: &str" in text else files["set_algebra"]
                    prelude = prefix.split(f'const {key}: &str = r#"', 1)[1].split('"#;', 1)[0]
                    body = body[len(key) + 2:]
                if "format!(" in part:
                    body = body.replace("{{", "{").replace("}}", "}")
                body = prelude + body.replace("{calls}", calls)
                if "{call}" in body:
                    # Two split methods share the same refusal loop.
                    for call in re.findall(r'"(out\.split\w+\(.*?\))",', part.split("] {", 1)[0]):
                        method = CALL.match(call)["name"]
                        yield "alloc", f"{method}_{name}", body.replace("{call}", call), [method]
                    continue
                # Pick the same programs for every trial. A generator test
                # combines concat_text with a join retired only in the last one.
                names = [m["name"] for m in CALL.finditer(body)]
                if methods.intersection(names):
                    uses = [name for name in names if name in methods or name == "join_text_stream"]
                    yield "alloc", module + "_" + name, body, uses
    yield "alloc", "submitter_list_backing", snapshot("tests/fixtures/submitter_list_backing.plenty"), ["splitlines_text"]


def replacement(m):
    name, args = m["name"], m["types"] or ""
    if name in {"dict_with_capacity", "set_with_capacity"}:
        return name.removesuffix("_with_capacity") + args + ".with_capacity("
    if name.startswith("empty_"):
        return name.removeprefix("empty_") + args + "("
    if name.startswith("fixed_"):
        return f"alloc.Fixed{name[6:].title()}{args}.with_capacity("
    if name.endswith("_bytes"):
        return "binary." + name.removesuffix("_bytes") + "("
    if name in {"list", "copy_view", "share_view"}:
        return "list("
    raise ValueError(f"unmatched fixture call {m[0]}")


def bracket_slice(m):
    # Only the argument shapes used by the pinned test suite.
    source, args = m.groups()
    if source.startswith("&"):
        source = f"({source})" if "[" in source else source[1:]
    bounds = {
        None: ":", "2, 2": "2:2", "i64.MIN, i64.MAX": "i64.MIN:i64.MAX",
        "i64.MIN, i64.MAX, 2": "i64.MIN:i64.MAX:2", "stop=0": ":0",
        "stop=-1, step=-1": ":-1:-1", "step=-1": "::-1", "step=-2": "::-2",
        "step=NonZero.try_from(k)?": "::NonZero.try_from(k)?",
    }
    return f"{source}[{bounds[args and args.removeprefix('alloc.Unset.Unset, ')]}]"


def text_method(match):
    name, source = match.groups()
    if source.startswith("&"):
        source = f"({source})"
    return f"{source}.{name}("


def translate(body, methods):
    uses_bytes = any(m["name"] in methods - {"fixed_bytes"} and m["name"].endswith("_bytes")
                     for m in CALL.finditer(body))
    if uses_bytes and "import std.bytes as binary" not in body:
        body = "import std.bytes as binary\n" + body
    borrowed = set()
    # Evaluate these arguments under separate selections, in source order.
    body = body.replace("    print(limited.fixed_bytes(20000).is_err(), pool.fixed_list[i64](10000).is_err())?",
                        "    first = limited.fixed_bytes(20000).is_err()\n"
                        "    second = pool.fixed_list[i64](10000).is_err()\n    print(first, second)?")
    body = body.replace("    print(xs, outcome(per_request.fixed_list[i64](1000)), outcome(slots.fixed_list[i64](1000)))?",
                        "    first = outcome(per_request.fixed_list[i64](1000))\n"
                        "    second = outcome(slots.fixed_list[i64](1000))\n    print(xs, first, second)?")
    # Named arguments run in source order. The temporary dictionary owners
    # must both survive the outer show() and then be released in reverse.
    body = body.replace('    show(out.difference(right=source("right", 3)?.keys(), left=source("left", 1)?.keys())?)?',
                        '    right = source("right", 3)?\n    left = source("left", 1)?\n'
                        '    show(out.difference(left.keys(), right.keys())?)?\n    drop(left)\n    drop(right)')
    for n, line in enumerate(body.splitlines(), start=1):
        if line.startswith("def "):
            borrowed = set(re.findall(r"(\w+): &alloc.Allocator", line))
        targets = {m["provider"] for m in CALL.finditer(line) if m["name"] in methods}
        if not targets:
            yield line
            continue
        provider, = targets
        operand = provider if provider in borrowed or provider == "alloc.system()" else "&" + provider
        receiver = re.escape(provider)
        call = line.lstrip()
        pad = line.removesuffix(call)
        call = call.replace('separator="|", source="|a|"', '"|a|", "|"').replace('source=view)', 'view)')
        call = call.replace("right=view, left=&b", "&b, view").replace("right=&b, left=view", "view, &b")
        call = call.replace("keepends=True", "True")
        call = call.replace(f"{provider}.into_values(source)", "source.into_values()")
        call = re.sub(rf"\b{receiver}\.to_set(?:\[\w+\])?\(({RECEIVER})\)", r"\1.to_set()", call)
        call = re.sub(rf"\b{receiver}\.({'|'.join(ALGEBRA)})(?:\[\w+\])?\(({RECEIVER}), ",
                      lambda m: m[2].removeprefix("&") + "." + m[1] + "(", call)
        if "slice_text" in methods or "slice_clist" in methods:
            call = re.sub(rf"\b{receiver}\.slice_(?:text|clist)(?:\[\w+\])?\(({RECEIVER})"
                          r"(?:, ((?:[^()]|\(k\))*))?\)", bracket_slice, call)
        if "concat_text" in methods:
            call = re.sub(rf"\b{receiver}\.concat_text\(({RECEIVER}), ({RECEIVER})\)",
                          r"(\1 + \2)", call)
        if "join_text_stream" in methods:
            call = re.sub(rf"\b{receiver}\.join_text_stream\(({RECEIVER}), ", r"\1.join(", call)
        call = re.sub(rf"\b{receiver}\.(\w+)_text\(({RECEIVER})(?:, )?", text_method, call)
        call = CALL.sub(lambda m, p=provider: replacement(m) if m["provider"] == p and m["name"] in methods else m[0],
                        call)
        # The temporary list already has the desired copying slice.
        call = call.replace("list(&[counter.share()]?[:0])", "[counter.share()]?[:0]")
        if call == 'records = [Record("selected field"[:].unwrap())].unwrap()':
            # Only the field has a one-block budget. Reserve the list outside
            # the block and avoid an extra text owner in the enclosing frame.
            yield f"{pad}mut records = list[Record].with_capacity(1).unwrap()"
            yield f"{pad}with use({operand}):"
            yield f'{pad}    records.append(Record("selected field"[:].unwrap())).unwrap()'
            continue
        yield from in_scope(n, pad, call, operand)


def in_scope(n, pad, call, operand):
    scope = f"with use({operand}):"
    if call.startswith("match ") and call.endswith(":"):
        yield f"{pad}attempt{n} = {scope}"
        yield f"{pad}    {call[6:-1]}"
        yield f"{pad}match attempt{n}:"
    elif " = " in call:
        binding, value = call.split(" = ", 1)
        yield f"{pad}{binding} = {scope}"
        yield f"{pad}    {value}"
    else:
        yield f"{pad}{scope}"
        yield f"{pad}    {call}"


def adjacent(source):
    """Combine statement blocks selecting the same named provider in these fixtures."""
    result = []
    for line in source.splitlines():
        # A final block can also yield a binding. Don't cross an earlier
        # binding or combine calls that construct temporary providers.
        match = re.fullmatch(r"( +).*?(with use\(&?\w+\):)", line)
        if match:
            pad, target = match.groups()
            i = len(result) - 1
            while i >= 0 and result[i].startswith(pad + "    "):
                i -= 1
            if i >= 0 and result[i] == pad + target:
                result[i] = line
                continue
        result.append(line)
    return "\n".join(result) + "\n"


def region(source, owner, start, end, *, outputs="", name=""):
    """Widen a selection only over a known series of operations in a pinned client."""
    i = source.index(start)
    j = source.index(end, i + len(start))
    pad = start.removesuffix(start.lstrip())
    segment = source[i:j]
    scope = f"with use(&{owner}):"
    if scope not in segment:
        return source
    # Undo the local one-expression blocks in this range. Nested choices
    # of other providers remain intact.
    segment = re.sub(rf"(?m)^( +)(.*?){re.escape(scope)}\n\1    ", r"\1\2", segment)
    before, after = "", ""
    if outputs:
        before = name + " = "
        segment += f"{pad}({outputs.removeprefix('mut ')})\n"
        after = f"{pad}{outputs} = {name}\n"
    return source[:i] + pad + before + scope + "\n" + indent(segment, "    ") + after + source[j:]


def batches(name, source):
    if name == "codecs_use_only_preallocated":
        # Results must survive drop(out), even though all operations use
        # the same preallocated storage. Export a tuple per codec family.
        for label, start, end, outputs in [
            ("urls", "padded", "digits", "mut padded, bare, a, b, text, url, c, d"),
            ("hexes", "digits", "upper", "mut digits, binary, label, parsed"),
            ("radix", "upper", "symbols", "mut upper, extended, plain, alt, standard, sortable, decoded, restored"),
            ("custom", "symbols", "message", "mut packed, unpacked, lower, original"),
            ("wrapped_data", "wrapped", "label_bytes", "mut wrapped, mail, body, payload"),
        ]:
            source = region(source, "out", f"    {start} = ", f"    {end} = ", outputs=outputs, name=label)
    elif name.startswith("alloc_pool_budget_fixed_collections_take_their"):
        source = region(source, "out", "        mut xs = ", "    # Every block")
        source = region(source, "pool", "    for round in range", '    print("reused")')
    elif name.startswith("byte_case_strip_transforms_use_only"):
        source = region(source, "out", "    lower = ", "    Ok(())")
    elif name.startswith("byte_case_strip_strip_limits"):
        source = region(source, "out", "    l = ", "    drop(source)", outputs="l, r, both, unchanged", name="parts")
    return source


def match_scopes(source):
    # These pinned match arms only examine the result, print or drop it.
    # A branch that drops the allocator itself must stay outside the borrow.
    def widen(match):
        if re.search(rf"\b{match['owner']}\b", match["arms"]):
            return match[0]
        pad = match["pad"]
        return (f"{pad}with use(&{match['owner']}):\n{pad}    match {match['value']}:\n"
                + indent(match["arms"], "    "))

    return re.sub(r"(?m)^(?P<pad> +)(?P<tag>attempt\d+) = with use\(&(?P<owner>\w+)\):\n"
                  r"(?P=pad)    (?P<value>.+)\n(?P=pad)match (?P=tag):\n(?P<arms>(?:(?P=pad)    .+\n)+)",
                  widen, source)


def temporary_owners(source):
    # An immediate drop after the last use is implicit if the selection
    # owns the handle. Preserve the binding for any other use.
    def own(match):
        if re.search(rf"\b{match['owner']}\b", match["body"]):
            return match[0]
        return f"{match['head']}with use({match['factory']}):\n{match['body']}"

    return re.sub(r"(?m)^(?P<pad> +)(?P<owner>\w+) = (?P<factory>(?:budget|alloc\.(?:allocator|system|budget|pool))\(.+)\n"
                  r"(?P<head>(?P=pad).*?)with use\(&(?P=owner)\):\n(?P<body>(?:(?P=pad)    .+\n)+)"
                  r"(?P=pad)drop\((?P=owner)\)\n", own, source)


def grouped(name, source):
    """Use lexical cleanup and move selection out of six helpers in the pinned clients."""
    if name == "book_06-split-lines":
        return (source.replace("out: &alloc.Allocator, ", "")
                .replace("    with use(out):\n        text.", "    text.")
                .replace("    print(read_lines(&out, ",
                         "    with use(&out):\n        print(read_lines("))
    source = batches(name, adjacent(match_scopes(source)))
    source = temporary_owners(source)
    if name.startswith("alloc_pool_budget_fixed_collections_from_a_pool_"):
        provider = "pool"
    elif name.startswith("alloc_pool_budget_fixed_collections_from_an_allocator_"):
        provider = "provider"
    elif name.startswith(("set_algebra_worker_can", "key_view_player_names_", "set_algebra_all_four_")):
        provider = "out"
    else:
        return source

    # These helpers only forward the choice. Other clients use the
    # allocator argument to create a budget or construct a custom policy.
    head, main = source.split("def main(")
    head = re.sub(rf"(?m)^( +)(.*?)with use\({provider}\):\n\1    ", r"\1\2", head)
    argument = provider + ": &alloc.Allocator"
    head = head.replace(", " + argument, "").replace(argument + ", ", "").replace(argument, "")
    if provider == "pool":
        main = main.replace("total = work(&pool)?", "total = with use(&pool):\n        work()?")
    elif provider == "provider":
        main = main.replace("fill(&provider)?", "with use(&provider):\n        fill()?")
    else:
        # The three system-provider fixtures include two joined workers.
        # Return the set of names so the owner can outlive the selection.
        if "player_names" in head:
            main = main.replace("names = with use(&out):\n        ", "names = ")
            main = main.replace("player_names, &players, &out", "player_names, &players")
            start, end = main.index("    names = "), main.index("    players.clear()")
            block = "    names = with use(&out):\n" + indent(main[start:end] + "    names\n", "    ")
        else:
            head = head.replace("work(out, data, keys)", "work(data, keys)")
            main = main.replace("worker, &out, &data", "worker, &data").replace("check(&out, ", "check(")
            start = main.index("    with spawn(" if "worker" in head else "    check(")
            end = main.index("    Ok(())", start)
            block = "    with use(&out):\n" + indent(main[start:end], "    ")
        main = main[:start] + block + main[end:]
    return head + "def main(" + main
