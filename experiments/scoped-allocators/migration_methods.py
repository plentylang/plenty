"""Translate just the single-line call shapes in the pinned B13 test inputs."""
import re

ALGEBRA = ("union", "intersection", "difference", "symmetric_difference")
FILES = ("byte_case_strip", "consumers", "dict_set", "join_bytes", "key_view", "replace_bytes",
         "set_algebra", "slice_text", "split_bytes")
EXTRA = {
    "alloc_pool_budget": "fixed_collections_",
    "capacity_contracts": "providers_report_their_limits",
    "dictionary_views": "selected_into_values",
}
CALL = re.compile(r'\b(?P<provider>alloc\.system\(\)|\w+)\.(?P<name>\w+)(?P<types>\[[\w, ]+\])?\(')
# The text receivers in these fixtures are variables, string literals or views.
RECEIVER = r'(?:"(?:\\.|[^"\\])*"|&?\w+(?:\[[^]]+\]|\.keys\(\))?)'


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
            elif "assert_stdout(" not in part and "native(" not in part:
                continue
            # The first raw string is the success case. Later ones may
            # contain expected output or a client that must be rejected.
            match = re.search(r'r#"(.*?)"#', part, flags=re.DOTALL)
            if match:
                body = match[1]
                if "def main(" not in body or not any(m["name"] in methods for m in CALL.finditer(body)):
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
                uses = [m["name"] for m in CALL.finditer(body) if m["name"] in methods]
                yield "alloc", module + "_" + name, body, uses


def replacement(m):
    name, args = m["name"], m["types"] or ""
    if name.startswith("empty_"):
        return name.removeprefix("empty_") + args + "("
    if name.startswith("fixed_"):
        return f"alloc.Fixed{name[6:].title()}{args}.with_capacity("
    if name.endswith("_bytes"):
        return "binary." + name.removesuffix("_bytes") + "("
    if name == "list":
        return "list("
    raise ValueError(f"unmatched fixture call {m[0]}")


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
        call = re.sub(rf"\b{receiver}\.(\w+)_text\(({RECEIVER})(?:, )?",
                      lambda m: "(" + m[2] + ")." + m[1] + "(", call)
        call = CALL.sub(lambda m, p=provider: replacement(m) if m["provider"] == p and m["name"] in methods else m[0],
                        call)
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
