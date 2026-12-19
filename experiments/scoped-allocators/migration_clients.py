"""Translate clients that use a removed API and check for meaningful differences."""
import re
import shutil
import tempfile
from pathlib import Path

import audit_std
import migration_methods
import migration_roles
import verify

# These cases choose different providers within a single call. Four can
# use ordinary phases in the broad trial, including a formatter workspace.
EQUIVALENT = {"writer_receipt", "json_storage", "sqlite_rows", "channels"}
DIFFERENT = {"url_storage": "entries", "ranking_storage": "rows", "kv_storage": "keys"}


def migrated(name, text):
    if name == "retry_box":
        return verify.changed(text, "    out.box(doc)", "    with use(out):\n        Box(doc)")
    if name == "writer_receipt":
        return verify.changed(text,
            """    with use(&output):
        json.write_value_in(&buffers, &mut sink, &tree, &bounds)?""",
            """    with use(&output):
        mut message = with use(&buffers):
            json.encoder(&bounds)?
        message.value(&tree)?
        json.write_pending(&mut message, &mut sink)?""")
    if name == "json_storage":
        text = text[:text.index("pub class Storage:")] + text[text.index("def render("):]
        text = verify.changed(text,
            """    policy = Storage(workspace.share(), out.share())
    json.encode_text_in(&policy, tree, bounds)""",
            """    encoded = with use(workspace):
        json.encode(tree, bounds)?
    with use(out):
        match encoded.to_text():
            case Ok(text):
                Ok(text)
            case Err(cause):
                fault = match cause:
                    case binary.BytesError.InvalidUtf8:
                        json.JsonFault.InvalidUtf8
                    case binary.BytesError.Allocation(error):
                        json.JsonFault.Allocation(error)
                Err(json.JsonError(fault, encoded.len(), 0, 0))""")
        return verify.changed(text,
            """    policy = Storage(workspace.share(), destination.share())
    mut encoder = json.encoder_in(&policy, &json.limits())?
    drop(policy)""",
            """    mut encoder = with use(&workspace):
        json.encoder(&json.limits())?""")
    if name == "sqlite_rows":
        text = text[:text.index("pub class Destination:")] + text[text.index("@serial"):]
        return text.replace("    data = Destination()\n", "").replace("reader.collect_in(&data)", "reader.collect()")
    if name == "channels":
        text = text[:text.index("pub class Channels:")] + text[text.index("def document("):]
        render = migrated("json_storage", (verify.CASES / "json_storage.arena").read_text())
        render = render[render.index("def render("):render.index("def chunks(")]
        text = text.replace("def document(", render + "def document(")
        text = text.replace("    channels = Channels(workspace.share())\n", "").replace("    drop(channels)\n", "")
        text = text.replace("render(&channels, &tree, &bounds)", "render(&tree, &bounds, &workspace, &out)")
        text = verify.changed(text,
            """    policy = Channels(data.share())
    mut output = with use(&scratch):
        fmt.string_formatter_in(&policy, 1024, 8)?""",
            migration_roles.SCOPED_FORMATTER)
        return (text.replace("fmt.finish_in(&policy, ", "fmt.finish(")
                .replace("    policy = Channels(data.share())\n", "")
                .replace("    drop(policy)\n", "").replace("url.parse_in(&policy, ", "url.parse("))
    if name == "url_storage":
        text = text[:text.index("pub class Pieces:")] + text[text.index("def attempt("):]
        return (text.replace("    policy = Pieces(scratch.share(), entries.share())\n", "")
                .replace("pairs(&policy, ", "url.query_pairs(").replace("    drop(policy)\n", ""))
    if name == "ranking_storage":
        text = text[:text.index("pub class Ranking:")] + text[text.index("def main("):]
        return (text.replace("    policy = Ranking(rows.share())\n", "")
                .replace("rank(&counts, &policy)", "counts.most_common(20)").replace("    drop(policy)\n", ""))
    if name == "kv_storage":
        text = text[:text.index("pub class Copies:")] + text[text.index("def attempt("):]
        return (text.replace("    copies = Copies(keys.share())\n", "")
                .replace("next_pair(&mut scan, &copies)", "scan.next()")
                .replace("store.get_in(", "store.get(").replace(", &copies)", ")")
                .replace("    drop(copies)\n", ""))
    raise ValueError(name)


def check_program(source, drivers, memcheck):
    before, *preserved, broad = drivers
    name = source.stem
    with tempfile.TemporaryDirectory(dir=before.parent) as tmp:
        work = Path(tmp)
        expected = verify.compare(source, work, memcheck, compiler=before)
        for driver in preserved:
            if verify.compare(source, work, memcheck, compiler=driver) != expected:
                raise ValueError(f"{name} changed in {driver.name}")
        path = source
        if name in EQUIVALENT or name in DIFFERENT or name == "retry_box":
            path = work / source.name
            path.write_text(migrated(name, source.read_text()))
        if name == "retry_box":
            verify.run((broad, "--check", path), work, error=b"got Result[Box[Document], AllocError]")
            return "lost retry"
        actual = verify.compare(path, work, memcheck, compiler=broad)
        if name in DIFFERENT:
            # The edited client no longer uses one of the chosen providers.
            # For URL parsing, refusing that provider also stops having an effect.
            grant = f"grant {DIFFERENT[name]} ".encode()
            if grant not in expected or grant in actual:
                raise ValueError(f"{name} no longer demonstrates a policy difference")
            events = rb"(?m)^(?:grant|free|create|destroy|refuse) .*\n"
            answers = re.sub(events, b"", expected)
            if name == "url_storage":
                error = b"std.url.UrlError.Allocation(AllocError.OutOfMemory)"
                answers = answers.replace(error, b"second name two+parts", 9)
            if re.sub(events, b"", actual) != answers:
                raise ValueError(f"{name} unexpected result after changing storage policy")
            return "changed requests"
        if actual != expected:
            raise ValueError(f"{name} changed in the larger trial")
        return "translated" if name in EQUIVALENT else "unchanged"


def observe(group, probes, driver, work, memcheck, allow_inline):
    source = work / f"{group}.arena"
    source.write_text(audit_std.program(group, probes))
    output = verify.compare(source, work, memcheck, compiler=driver)
    # parse() validates every grant, refusal prefix, release and result.
    # Also compare the order of events and the complete printed errors.
    events = iter(re.split(rb"(?m)^case .+\n", output)[1:])
    for label, plain, trials in audit_std.parse(group, probes, output):
        kind = "none" if plain and allow_inline else audit_std.LIMITED.get(label, "selected")
        if (plain and not allow_inline) or any(actual != kind for actual, _ in trials):
            raise ValueError(f"{label} changed its allocation policy: plain={plain}, {trials}")
        # Only the ordinary lane starts with two unselected controls
        # (success, block, restore, error). Compare the selected suffix.
        ordinary = next(events).split(b"\n", 4)[-1]
        explicit = next(events) if len(trials) == 2 else None
        yield label, ordinary, explicit
    if next(events, None) is not None:
        raise ValueError(f"{group} has extra traces")


def declaration(group, probe):
    if not probe.explicit:
        return None
    if probe.explicit.startswith("out."):
        return "alloc", re.split(r"[\[(]", probe.explicit[4:])[0]
    return group, probe.name + "_in"


def check_group(group, probes, drivers, memcheck, *, allow_inline=False):
    with tempfile.TemporaryDirectory(dir=next(iter(drivers)).parent) as tmp:
        work = Path(tmp)
        shutil.copyfile(Path(__file__).with_name("observer.plenty"), work / "observer.plenty")
        traces = []
        for driver, removed in drivers.items():
            kept = [p._replace(explicit="") if declaration(group, p) in removed else p for p in probes]
            traces.append(observe(group, kept, driver, work, memcheck, allow_inline))
        calls = controls_run = matched = refused = 0
        for probe, control, *trials in zip(probes, *traces, strict=True):
            label, original, explicit = control
            if explicit is not None:
                controls_run += 1
                if explicit == original:
                    matched += 1
                elif label not in audit_std.DIFFERENT | {"storage.box"}:
                    raise ValueError(f"{label} differs from its explicit control")
            for driver, actual in zip(list(drivers)[1:], trials, strict=True):
                missing = declaration(group, probe) in drivers[driver]
                # In the broad trial, ordinary ASCII rendering uses the
                # explicit version's exact initial reservation.
                expected = explicit if missing and label == "fmt.ascii_string" else original
                if actual != (label, expected, None if missing else explicit):
                    raise ValueError(f"{label} changed in {driver.name}")
            calls += 1
            refused += trials[-1][1].splitlines().count(b"-2")
    return calls, controls_run, matched, refused


# Replay the actual Plenty bodies in the pinned B13 regression tests. Each
# measured call is a single-line assignment, print or match subject there.
def selected_calls(text, retired):
    if "split_in" in retired:
        text = text.replace("import ShlexError, split_in, quote_in", "import ShlexError, split, quote")
    for n, line in enumerate(text.splitlines(), start=1):
        call = line.lstrip()
        pad = line.removesuffix(call)
        providers = {p for name, p in re.findall(r"\b(\w+_in)\(&(\w+), ", call) if name in retired}
        if not providers:
            yield line
            continue
        provider, = providers
        ordinary = call.replace(f"_in(&{provider}, ", "(")
        yield from migration_methods.in_scope(n, pad, ordinary, f"&{provider}")


def library_clients(snapshot):
    policy = snapshot("tests/test_std_alloc_set_algebra.rs").split('const POLICY: &str = r#"', 1)[1].split('"#;', 1)[0]
    for module, names in [
        ("encoding", ("base64_refusal", "hex_checks", "base32_checks", "custom_tables",
                      "custom_releases", "mime_releases")),
        ("shlex", ("storage_preserves", "words_quotes")),
    ]:
        tests = snapshot(f"tests/test_std_{module}.rs")
        for name in names:
            body = tests.split(f"fn selected_{name}", 1)[1].split('r#"', 1)[1].split('"#', 1)[0]
            if name != "words_quotes":
                body = policy + body
            uses = re.findall(r"\b(\w+_in)\(", body)
            if not uses:
                raise ValueError(f"{name} missing calls")
            yield module, name, body, uses


def translate(module, body, uses, removed):
    # One fixture combines custom_in, which stays in the focused trial,
    # with three methods that go away. Preserve every surviving call.
    retired = {name for name in uses if (module, name) in removed}
    if not retired:
        return body
    if module == "alloc":
        return "\n".join(migration_methods.translate(body, retired)) + "\n"
    scoped = "\n".join(selected_calls(body, retired)) + "\n"
    remaining = re.findall(r"\b(\w+_in)\(", scoped)
    if remaining != [name for name in uses if name not in retired]:
        raise ValueError(f"unexpected change to {module} calls: {remaining}")
    return scoped


def check_generator(expected, direct):
    # When growth fails, list(generator) drops the partial result
    # before the frame. The explicit for-loop does the reverse.
    runs = expected.split(b"budget ")
    for i in (3, 4):
        events = runs[i].splitlines(keepends=True)
        events.remove(b"child 99\n")
        events.insert(events.index(b"True\n"), b"child 99\n")
        runs[i] = b"".join(events)
    if direct != b"budget ".join(runs) or direct == expected:
        raise ValueError("unexpected generator cleanup order")


def expect_missing(driver, source, names):
    # Ignore quoted source lines. For a generic call, the missing method
    # can be reported in a note below the rejected instantiation.
    error = verify.run((driver, "--check", source), source.parent, error=b"").decode()
    for line in error.splitlines():
        if not (line.startswith("error: ") or ": note: " in line):
            continue
        if any(name in line for name in names) and any(msg in line for msg in (
                "unknown method", "not a generic method", "is private")):
            return
    raise ValueError(f"expected a missing declaration from {names}: {error}")


def check_client(client, drivers, regular, memcheck):
    module, name, body, uses = client
    before, *trials = drivers
    with tempfile.TemporaryDirectory(dir=before.parent) as tmp:
        work = Path(tmp)
        source = work / f"{name}.plenty"
        source.write_text(body)
        expected = verify.compare(source, work, memcheck, compiler=before)
        if b"expected " in expected or b"wrong error" in expected:
            raise ValueError(f"{name} failed its original checks")
        for driver, removed in regular.items():
            missing = [method for method in uses if (module, method) in removed]
            if missing:
                expect_missing(driver, source, missing)
                continue
            exe = work / "ordinary"
            verify.run((driver, "--compile", source, "-o", exe), work)
            if verify.run((exe,), work) != expected or (
                    memcheck and verify.run((*verify.MEMCHECK, exe), work) != expected):
                raise ValueError(f"{name} changed with {driver.name}")
        for driver in trials:
            scoped = translate(module, body, uses, drivers[driver])
            if "list(source(Child(99)))" in scoped:
                if driver == trials[-1]:
                    source.write_text(scoped)
                    check_generator(expected, verify.compare(source, work, memcheck, compiler=driver))
                scoped = scoped.replace("list(source(Child(99)))", "[child for child in source(Child(99))]")
            source.write_text(scoped)
            if verify.compare(source, work, memcheck, compiler=driver) != expected:
                raise ValueError(f"{name} changed with selection in {driver.name}")
    return [(module, method) for method in uses]
