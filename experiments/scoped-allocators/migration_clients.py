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


def check_swap(source, drivers, work, memcheck, expected):
    """Keep the operations fixed. Only the two allocator choices change."""
    if source.name in ("workers.arena", "batches.arena"):
        choices = ("small", "large")
        small = b"False True False" if source.name == "batches.arena" else b"False False False"
        before = b"first " + small + b"\nsecond True True True\n"
        after = b"first True True True\nsecond " + small + b"\n"
    elif source.name == "policies.arena":
        choices = ("catalog", "reports")
        before = b"growth False True\n"
        after = b"growth True False\n"
    else:
        return
    if source.parent.name == "app":
        shutil.copytree(verify.CASES / "packages", work / "packages")
    if not expected.startswith(before) or not expected[len(before):]:
        raise ValueError(f"{source.name} lost its initial allocation choices")
    left, right = (f"with use(&{item})" for item in choices)
    text = verify.changed(source.read_text(), left, "<first>")
    swapped = verify.changed(verify.changed(text, right, left), "<first>", right)
    path = work / source.relative_to(verify.CASES)
    path.write_text(swapped)
    for driver in drivers:
        if verify.compare(path, work, memcheck, compiler=driver) != after + expected[len(before):]:
            raise ValueError(f"{source.name} did not reverse just the allocation decisions in {driver.name}")


def check_program(source, drivers, memcheck):
    before, *preserved, broad = drivers
    name = source.stem
    with tempfile.TemporaryDirectory(dir=before.parent) as tmp:
        work = Path(tmp)
        expected = verify.compare(source, work, memcheck, compiler=before)
        check_swap(source, drivers, work, memcheck, expected)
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


def observe(group, probes, driver, work, memcheck, allow_inline, *, prelude=None):
    source = work / f"{group}.arena"
    source.write_text(audit_std.program(group, probes, prelude=prelude))
    output = verify.compare(source, work, memcheck, compiler=driver)
    # parse() validates every grant, refusal prefix, release and result.
    # Also compare the order of events and the complete printed errors.
    events = iter(re.split(rb"(?m)^case .+\n", output)[1:])
    for label, plain, trials in audit_std.parse(group, probes, output):
        kind = "none" if plain and allow_inline else "selected"
        if (plain and not allow_inline) or any(actual != kind for actual, _ in trials):
            raise ValueError(f"{label} changed its allocation policy: plain={plain}, {trials}")
        # Only the ordinary lane starts with two unselected controls
        # (success, block, restore, error). Compare the selected suffix.
        ordinary = next(events).split(b"\n", 4)[-1]
        explicit = next(events) if len(trials) == 2 else None
        yield label, ordinary, explicit
    if next(events, None) is not None:
        raise ValueError(f"{group} has extra traces")


def check_block_moves(control, candidate, memcheck):
    """The pool benchmark constructs a fixed list on each iteration."""
    original = (Path(__file__).resolve().parents[1] / "kernels/block-moves/blocks.plenty").read_text()
    scoped = verify.changed(original, """    for i in range(n):
        mut xs = provider.fixed_list[i64](64)?
        xs.append(i).unwrap()
        last = xs[0]""", """    with use(provider):
        for i in range(n):
            mut xs = alloc.FixedList[i64].with_capacity(64)?
            xs.append(i).unwrap()
            last = xs[0]""")
    with tempfile.TemporaryDirectory(dir=control.parent) as tmp:
        work = Path(tmp)
        source = work / "blocks.plenty"
        exe = work / "blocks"
        for driver, body in ((control, original), (candidate, scoped)):
            source.write_text(body)
            for flags in verify.MODES:
                verify.run((driver, *flags, source, "-o", exe), work)
                for policy in ("move", "system", "pool", "budget"):
                    cmd = (exe, policy, "32")
                    expected = b"64\n" if policy == "move" else b"31\n"
                    if verify.run(cmd, work) != expected or (
                            memcheck and verify.run((*verify.MEMCHECK, *cmd), work) != expected):
                        raise ValueError(f"{driver.name} changed the {policy} benchmark result")


def check_jobs(control, candidate, memcheck):
    """Compare B13 and selected jobs, including the identity of each released block."""
    from textwrap import dedent

    import applications
    from std_cases import Probe

    with tempfile.TemporaryDirectory(dir=control.parent) as tmp:
        work = Path(tmp)
        # One list needs 24,624 bytes. Give the observer enough space
        # without changing any of the application's requests.
        source = Path(__file__).with_name("observer.plenty").read_text()
        (work / "observer.plenty").write_text(verify.changed(source, "4096", "32768"))
        for job in applications.PAIRED:
            setup, argument = applications.inputs_for(job)
            ordinary = applications.kernel(job)
            direct = applications.kernel(job, explicit=True)
            probes = [Probe(job, applications.call(argument), "v", applications.call(argument, "&out"),
                            dedent(setup))]
            if job in applications.LOOPS:
                ordinary += "\n" + verify.changed(applications.loop_kernel(job), "def job(", "def loop(")
                probes.append(Probe("loop", f"loop({argument})", "v", setup=dedent(setup)))
            before = list(observe("jobs", probes, control, work, memcheck, False,
                                  prelude="import std.alloc as alloc\n" + ordinary + "\n" + direct))
            after = list(observe("jobs", [p._replace(explicit="") for p in probes], candidate,
                                 work, memcheck, False, prelude=ordinary))
            if after != [(key, trace, None) for key, trace, _ in before]:
                raise ValueError(f"{job} changed after retiring the explicit methods")
            _, selected, explicit = before[0]
            if selected != explicit:
                raise ValueError(f"{job} changed when replacing the explicit requests")
            if job in applications.LOOPS and before[1][1] != explicit:
                raise ValueError(f"{job} changed when selecting around the original loop")
            print(f"{job} matched through {selected.splitlines().count(b'-2')} refusals", flush=True)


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
    policy = migration_methods.policy(snapshot)
    for module, names in [
        ("encoding", ("base64_refusal", "hex_checks", "base32_checks", "custom_tables",
                      "custom_releases", "mime_releases", "codecs_use_only_preallocated")),
        ("shlex", ("storage_preserves", "words_quotes")),
    ]:
        tests = snapshot(f"tests/test_std_{module}.rs")
        for name in names:
            body = tests.split(f"fn selected_{name}", 1)[1].split('r#"', 1)[1].split('"#', 1)[0]
            if name not in ("words_quotes", "codecs_use_only_preallocated"):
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


DIRECT = "list(source(Child(99)))"
ORDERED = "[child for child in source(Child(99))]"


def edits(client, removed):
    module, name, body, uses = client
    scoped = translate(module, body, uses, removed)
    if ("alloc", "list") in removed:
        scoped = scoped.replace(DIRECT, ORDERED)
    if scoped == body:
        return body, body
    return scoped, migration_methods.grouped(name, scoped)


def generator_consumers(scoped):
    yield verify.changed(scoped, ORDERED, DIRECT)
    for consume in ("collect()", "map(accept).try_collect()"):
        result = f"result: Result[list[Child], AllocError] = source(Child(99)).{consume}"
        program = verify.changed(scoped, f"print({ORDERED}.is_err())?",
                                 result + "\n            print(result.is_err())?")
        if "try_collect" in consume:
            program = verify.changed(program, "def main()", """def accept(g: Child) -> Result[Child, AllocError]:
    Ok(g)

def main()""")
        yield program


def check_generator(expected, direct):
    # A consuming constructor or pipeline drops the partial result
    # before the frame. A comprehension matches the explicit for-loop.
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
        if any(re.search(rf"\b{re.escape(name)}\b", line) for name in names) and any(msg in line for msg in (
                "unknown method", "not a generic method", "is private")):
            return
    raise ValueError(f"expected a missing declaration from {names}: {error}")


def check_frontend(drivers):
    """Retiring the privileged std methods must preserve ordinary view and split diagnostics."""
    cases = [
        ("def identity[T](x: T) -> T:\n    x\n", "drop(identity(data.keys()))", b"local-only"),
        ("def consume(keys: KeyView[i64]) -> ():\n    pass\n", "consume(data.keys())", b"local-only"),
        ("def escape(data: &dict[i64, i64]) -> KeyView[i64]:\n    data.keys()\n", "drop(data)", b"local-only"),
        ("", "view = data.keys()\n        data.clear()\n        drop(view.to_set())", b"conflicting borrow"),
        ("""class Guard:
    def __del__(self) -> ():
        pass
def bad(out: &alloc.Allocator, view: &[Guard]) -> ():
    with use(out):
        drop(list(view))
""", "drop(data)", b"Guard cannot be copied"),
        ("""class Window:
    data: &[i64]
def bad(out: &alloc.Allocator, view: &[Window]) -> ():
    with use(out):
        drop(list(view))
""", "drop(data)", b"Window cannot be stored in a list"),
        ("def read(view: &[i64]) -> Result[list[i64], AllocError]:\n    list(view)\n",
         """mut xs = [1].unwrap()
        with spawn(read, &xs[:]).drop_job().unwrap() as task:
            xs.append(2).unwrap()
            drop(task.join())""", b"cannot modify or exclusively borrow"),
        ("", 'drop("oak".split(""))', b"split requires a nonempty separator"),
    ]
    with tempfile.TemporaryDirectory(dir=next(iter(drivers)).parent) as tmp:
        work = Path(tmp)
        source = work / "client.plenty"
        for definition, body, error in cases:
            source.write_text(f"""import std.alloc as alloc
{definition}
def main() -> ():
    out = alloc.system()
    mut data = {{1: 2}}.unwrap()
    with use(&out):
        {body}
""")
            messages = {verify.run((driver, *flags, "--check", source), work, error=error)
                        for driver in drivers for flags in verify.MODES}
            if len(messages) != 1:
                raise ValueError(f"{body} has different diagnostics across the trials")


def check_trap(case, drivers, memcheck):
    name, body, message = case
    with tempfile.TemporaryDirectory(dir=next(iter(drivers)).parent) as tmp:
        work = Path(tmp)
        source = work / f"{name}.plenty"
        exe = work / "trap"
        for driver, removed in drivers.items():
            source.write_text(translate("alloc", body, [name], removed))
            for flags in verify.MODES:
                verify.run((driver, *flags, source, "-o", exe), work)
                # The location can move into the caller. The error must
                # precede any provider event, so stdout must be empty.
                verify.run((exe,), work, error=message)
                if memcheck and "--shared" not in flags:
                    verify.run((*verify.MEMCHECK, exe), work, error=message)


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
            scoped, grouped = edits(client, drivers[driver])
            if driver == trials[-1] and ORDERED in scoped:
                for program in generator_consumers(scoped):
                    source.write_text(program)
                    check_generator(expected, verify.compare(source, work, memcheck, compiler=driver))
            source.write_text(scoped)
            if verify.compare(source, work, memcheck, compiler=driver) != expected:
                raise ValueError(f"{name} changed with selection in {driver.name}")
            if grouped != scoped:
                source.write_text(grouped)
                if verify.compare(source, work, memcheck, compiler=driver) != expected:
                    raise ValueError(f"{name} changed with grouped selections in {driver.name}")
    return [(module, method) for method in uses]
