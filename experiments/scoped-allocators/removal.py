"""Test progressively smaller standard libraries with the same scoped compiler."""
import argparse
import difflib
import os
import re
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import audit_std
import compare_codecs
import migration_clients
import migration_edges
import migration_methods
import migration_roles
import verify
from std_cases import overload

ROOT = Path(__file__).resolve().parents[2]
# Pin the three library files that changed on main after the branch point.
# Keep the compiler, runtime and shared byte join constant across builds.
B13 = "ba18fdb449cdc9dc818fdc5e9df4910d88825b5c"
BUILD = verify.TARGET / "scoped-alloc-removal"


def snapshot(path):
    return subprocess.check_output(["git", "show", f"{B13}:{path}"], cwd=ROOT, text=True)


def prepare(fixture):
    for name in ("Cargo.toml", "Cargo.lock", "build.rs"):
        shutil.copyfile(ROOT / name, fixture / name)
    for name in ("src", "stdlib"):
        shutil.copytree(ROOT / name, fixture / name)
    for name in (".cargo", "examples", "experiments", "plenty-runtime", "tests"):
        (fixture / name).symlink_to(ROOT / name, target_is_directory=True)
    for name in ("alloc.plentyi", "encoding.plenty", "shlex.plenty"):
        path = f"stdlib/std/{name}"
        (fixture / path).write_text(snapshot(path))
    return fixture / "stdlib/std"


def compile_driver(fixture, name, *, regular=False):
    if regular:
        target = ["--bin", "plenty", "--features", "runtime-checks"]
        artifact = BUILD / "release/plenty"
        name = "regular-" + name
    else:
        target = ["--example", "scoped_alloc", "--features", "scoped-alloc-spike,runtime-checks"]
        artifact = BUILD / "release/examples/scoped_alloc"
    subprocess.run(["cargo", "build", "--locked", "--release", *target],
                   cwd=fixture, env=dict(os.environ, CARGO_TARGET_DIR=str(BUILD)), check=True)
    binary = BUILD / name
    shutil.copy2(artifact, binary)
    return binary


# These helpers still have internal callers. Check that the selected
# statement methods and codec and formatting helpers can call them privately.
HOOKS = {
    "db.sqlite": {"text", "column_name", "blob"},
    "fmt": {"string_formatter", "finish"},
    "encoding": {"base64_encode", "base64_decode"},
}
# Constructors, slices, view materialization, text concatenation and the
# byte adapters used by the compiler, including two transitive callees.
FACTORIES = {
    "copy", "slice", "slice_clist", "list_with_capacity", "dict_with_capacity",
    "set_with_capacity", "copy_view", "share_view", "slice_text", "concat_text",
    "slice_bytes", "bytes_with_capacity", "decode_text", "decode_text_lossy",
    "sort_stable_by_key", "sort_by_cached_key",
}
# Keep the generic storage adapters in both smaller trials. Removing
# shlex's explicit calls in the recent trial frees two more methods. The final
# trial also drops the methods with different cost or failure behavior.
KEEP = {"empty_list", "box", "quote_text", "join_text_stream"}
SHLEX = {"join_text", "replace_text"}
RECENT = {"encoding", "shlex"}
TRIALS = ("first", "focused", "recent", "broad")


def catalogue():
    targets = {group: {p.name for p in probes if "_in(" in p.explicit}
               for group, (_, probes) in audit_std.CASES.items()}
    targets["shlex"] = {"split", "quote"}
    targets["encoding"] = {"custom"} | {
        ("" if codec == "custom" else codec + "_") + operation
        for codec in compare_codecs.CODECS for operation in ("encode", "decode", "text", "from_text")
    }
    return {group: names for group, names in targets.items() if names}


def without_wrappers(text, names):
    # Fuse one-line ordinary forwarders with their generic implementations.
    # Apply only to the modules with this exact shape.
    def inline(m):
        if m["name"] not in names:
            return m[0]
        body = m["body"].replace("_in(storage, ", "(")
        body = body.replace("storage.decode_text(", "std.bytes.to_text(")
        body = body.replace("storage.bytes_with_capacity(", "std.bytes.with_capacity(")
        body = body.replace("storage.slice_bytes(", "std.bytes.from_bytes(")
        body = body.replace("storage.empty_list[Pair]()", "list[Pair]()")
        # Generic codec helpers have other callers outside the trial.
        body = re.sub(r"(encode64|decode64|encode_radix|decode_radix)\(storage, ", r"\1(&Ordinary(), ", body)
        return m["head"] + body.replace("(storage, ", "(")

    return re.sub(r"(?m)^(?P<head>(?P<pad> *)pub def (?P<name>\w+)\(.*\n)"
                  r"(?P=pad)    (?:self\.)?(?P=name)_in\(&Ordinary\(\).*\n\n"
                  r"(?P=pad)pub def (?P=name)_in\[A\].*\n(?P<body>(?:(?P=pad)    .*\n)+)", inline, text)


def omit(text, names):
    def remove(m):
        return "" if m["name"] in names else m[0]

    return re.sub(r"(?m)^(?P<pad> *)(?:pub )?def (?P<name>\w+)[\[(].*\n(?:(?P=pad)    .*\n)+\n?",
                  remove, text)


def simplify(group, text, names):
    hooks = HOOKS.get(group, set())
    for name in hooks:
        text = text.replace(f"pub def {name}_in[", f"def {name}_in[")
    if group in {"encoding", "url", "shlex"}:
        text = without_wrappers(text, names - hooks)
    else:
        text = omit(text, {name + "_in" for name in names - hooks})
    if group == "shlex":
        # Keep the explicit drop between the two concatenations. Nesting
        # them would keep all three buffers live at once.
        text = re.sub(r"(?ms)^# Ordinary calls .*?^# Whitespace", "# Whitespace", text)
        text = text.replace("storage.empty_list[str]()", "list[str]()")
        text = text.replace('storage.join_text("", &pieces)', '"".join(&pieces)')
        text = text.replace("storage.slice_text(text)", "text[:]").replace("storage.replace_text(text, ", "text.replace(")
        text = text.replace("""storage.concat_text("'", &escaped)""", """("'" + escaped)""")
        text = text.replace("""storage.concat_text(&opened, "'")""", """(opened + "'")""")
    if group == "url":
        text = re.sub(r"(?ms)^# Ordinary calls .*?^# Components", "# Components", text)
        text = text.replace("[A](storage: &A, ", "(").replace("(storage, ", "(")
        text = text.replace("decode_bytes_in(", "decode_bytes(").replace("storage.decode_text", "std.bytes.to_text")
    if group == "collections":
        text = re.sub(r"(?ms)^# Ordinary calls .*?^# A min-heap", "# A min-heap", text)
        text = text.replace("self.ranked(&OrdinaryRanking(), ", "self.ranked(")
        text = text.replace("[A](self, out: &A, ", "(self, ").replace("self.cutoff(out, ", "self.cutoff(")
        text = re.sub(r"out.list_with_capacity(\[.*?\])\(", r"list\1.with_capacity(", text)
        text = text.replace("out.copy(", "copy(").replace("out.sort_stable_by_key(&mut rows, ", "rows.sort_stable_by_key(")
    if group == "fmt":
        # Preserve the explicit operation's exact reservation.
        text = text.replace("    output.ascii_text(value)?\n    finish(&output)",
                            "    reserve_spelling(&mut output.writer.data, value, False)?\n"
                            "    output.ascii_text(value)?\n    finish(&output)")
    return text


def reduce_library(std, trial):
    if trial == "control":
        return set()
    targets = catalogue()
    groups = {"first": (), "focused": ("encoding",), "recent": RECENT, "broad": targets.keys()}[trial]
    removed = set()
    for group in sorted(groups):
        names = targets[group]
        if trial == "focused":
            # One alphabet and its reverse table can have separate homes,
            # as can the wrapped and unwrapped bytes of a MIME conversion.
            names = {n for n in names if n != "custom" and not n.startswith("base64mime_")}
        path = (std / group.replace(".", "/")).with_suffix(".plenty")
        old = path.read_text()
        new = simplify(group, old, names)
        if trial == "broad" and group == "shlex":
            new = migration_roles.splitter(new)
        if group == "fmt":
            new = migration_roles.formatter(new)
        old_names = set(re.findall(r"pub def (\w+)_in\b", old))
        new_names = set(re.findall(r"pub def (\w+)_in\b", new))
        if new_names != old_names - names or not names <= old_names:
            raise ValueError(f"{group} unexpected change: {(old_names ^ new_names) ^ names}")
        removed.update((group, name + "_in") for name in names)
        path.write_text(new)
    alloc = std / "alloc.plentyi"
    prefix, owner = alloc.read_text().split("pub class Allocator:", 1)
    methods, suffix = owner.split("\npub def system(", 1)
    operations = set(re.findall(r"pub def (\w+)", methods)) - {"block", "share"}
    if not FACTORIES <= operations:
        raise ValueError(f"missing factories {FACTORIES - operations}")
    omit_methods = operations - FACTORIES
    if trial != "broad":
        omit_methods -= KEEP
    if "shlex" not in groups:
        omit_methods -= SHLEX
    methods = omit(methods, omit_methods | {"_strip_bytes", "_split_text_whitespace"})
    if set(re.findall(r"pub def (\w+)", methods)) != (operations - omit_methods) | {"block", "share"}:
        raise ValueError("unexpected Allocator declarations")
    removed.update(("alloc", name) for name in omit_methods)
    alloc.write_text(prefix + "pub class Allocator:" + methods + "\npub def system(" + suffix)
    return removed


def probes_for(group):
    probes = audit_std.CASES[group][1]
    if group == "shlex":
        probes = [overload(p.call, p.check, p.setup) for p in probes] + [
            overload(r"""shlex.quote("Long gardener's afternoon")""",
                     r'''v == "'Long gardener'\"'\"'s afternoon'"'''),
            overload(r"""shlex.split("garden 'A long summer afternoon' here")""",
                     'len(v) == 3 and v[1] == "A long summer afternoon"'),
        ]
    return probes


def removed_clients(removed):
    # One former call per declaration. Check the same client in every
    # build so a bad fixture cannot count as a successful removal.
    seen = set()
    for group in audit_std.CASES:
        for p in probes_for(group):
            if not p.explicit:
                continue
            module, name = migration_clients.declaration(group, p)
            if (module, name) in removed and (module, name) not in seen:
                seen.add((module, name))
                yield module, name, audit_std.program(group, [p])

    for name in sorted(catalogue()["encoding"]):
        method = name + "_in"
        on_custom = name in ("encode", "decode", "text", "from_text")
        owner = "custom" if on_custom else "encoding"
        setup = '    custom = encoding.custom("ABCDEFGHIJKLMNOP").unwrap()\n' if on_custom else ""
        value = '"ABCDEFGHIJKLMNOP"' if name == "custom" else '"AAAA"' if name.endswith("from_text") else 'b"oak"'
        yield "encoding", method, f"""import std.encoding as encoding
import std.alloc as alloc

def main() -> ():
    out = alloc.system()
{setup}    drop({owner}.{method}(&out, {value}))
"""


def check_removed(client, drivers):
    group, name, program = client
    with tempfile.TemporaryDirectory(dir=BUILD) as tmp:
        work = Path(tmp)
        shutil.copyfile(Path(__file__).with_name("observer.plenty"), work / "observer.plenty")
        source = work / "caller.arena"
        source.write_text(program)
        for driver, removed in drivers.items():
            if (group, name) in removed:
                migration_clients.expect_missing(driver, source, [name])
            else:
                verify.run((driver, "--check", source), work)


def preview(trial):
    """Show the exact trial edits against the control without compiling it."""
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        std = prepare(root)
        paths = [std / "alloc.plentyi"]
        paths.extend((std / name.replace(".", "/")).with_suffix(".plenty") for name in catalogue())
        before = {p: p.read_text().splitlines(True) for p in paths}
        reduce_library(std, trial)
        for path, original in before.items():
            name = path.relative_to(root)
            sys.stdout.writelines(difflib.unified_diff(
                original, path.read_text().splitlines(True), f"a/{name}", f"b/{name}"))


def build(include_regular):
    # Keep temporary copies and Cargo artifacts separate from normal builds.
    BUILD.mkdir(parents=True, exist_ok=True)
    drivers = {}
    regular = {}
    for trial in ("control", *TRIALS):
        with tempfile.TemporaryDirectory(dir=BUILD) as tmp:
            fixture = Path(tmp)
            removed = reduce_library(prepare(fixture), trial)
            print(f"Building {trial} with {len(removed)} fewer public declarations", flush=True)
            drivers[compile_driver(fixture, trial)] = removed
            if include_regular and trial in ("control", "focused"):
                regular[compile_driver(fixture, trial, regular=True)] = removed
    return drivers, regular


def ordinary_calls(group, probes, regular, memcheck):
    with tempfile.TemporaryDirectory(dir=BUILD) as tmp:
        work = Path(tmp)
        for driver in regular:
            audit_std.plain(group, probes, work, driver)
            if memcheck:
                verify.run((*verify.MEMCHECK, work / "plain"), work)
    return len(probes)


def check(drivers, regular, jobs, memcheck):
    control, first, focused, recent, broad = drivers
    if not drivers[control] < drivers[first] < drivers[focused] < drivers[recent] < drivers[broad]:
        raise ValueError("reductions must be cumulative")
    clients = list(removed_clients(drivers[broad]))
    if {(g, name) for g, name, _ in clients} != drivers[broad]:
        raise ValueError("missing migration clients")
    with ThreadPoolExecutor(jobs) as workers:
        list(workers.map(lambda c: check_removed(c, drivers), clients))
        print(f"Confirmed {len(clients)} declaration changes across all builds", flush=True)
        results = workers.map(lambda g: migration_clients.check_group(
            g, probes_for(g), drivers, memcheck), audit_std.CASES)
        calls, controls, matched, refusals = map(sum, zip(*results, strict=True))
        print(f"{calls} ordinary calls, {matched}/{controls} identical explicit traces in the control, "
              f"{refusals} refusals in the larger trial", flush=True)
        edge_methods = {migration_clients.declaration(g, p)
                        for g, probes in migration_edges.CASES.items() for p in probes}
        expected = {decl for decl in drivers[recent] if decl[0] == "alloc"}
        if edge_methods != expected:
            raise ValueError(f"unmatched edge cases {expected ^ edge_methods}")
        extra = workers.map(lambda g: migration_clients.check_group(
            g, migration_edges.CASES[g], drivers, memcheck, allow_inline=True), migration_edges.CASES)
        calls, controls, matched, refusals = map(sum, zip(*extra, strict=True))
        if not calls == controls == matched:
            raise ValueError("unmatched migration edge case")
        print(f"{calls} additional pairs and {refusals} refusals matched across all builds", flush=True)
        methods = {name for _, name in expected}
        fixtures = [*migration_clients.library_clients(snapshot), *migration_methods.clients(snapshot, methods)]
        if regular:
            groups = [(g, probes_for(g)) for g in audit_std.CASES] + list(migration_edges.CASES.items())
            total = sum(workers.map(lambda g: ordinary_calls(*g, regular, memcheck), groups))
            print(f"{total} ordinary calls matched with both regular compilers", flush=True)
        compared = workers.map(lambda c: migration_clients.check_client(c, drivers, regular, memcheck), fixtures)
        uses = [decl for calls in compared for decl in calls]
        if {d for d in uses if d[0] == "alloc"} != expected:
            raise ValueError("allocator methods missing from the B13 fixtures")
        for driver in (first, focused, recent, broad):
            edits = [decl for decl in uses if decl in drivers[driver]]
            print(f"{driver.name}: {len(edits)}/{len(uses)} calls to {len(set(edits))} declarations "
                  f"migrated in {len(fixtures)} B13 tests", flush=True)
        sources = sorted(set(verify.CASES.rglob("*.arena")) - {verify.CASES / "escapes.arena"})
        outcomes = Counter(workers.map(lambda s: migration_clients.check_program(s, drivers, memcheck), sources))
        print(f"{len(sources)} programs matched up to the recent trial. Broad trial {dict(outcomes)}", flush=True)
    migration_roles.check(drivers, memcheck)
    # The codec client also exercises mixed calls and an outer provider
    # that refuses every request.
    for ordinary, explicit in [(broad, control), (broad, first), (recent, control), (focused, control)]:
        subprocess.run([sys.executable, "-B", Path(__file__).with_name("compare_codecs.py"),
                        "--ordinary-driver", ordinary, "--explicit-driver", explicit,
                        *(["--memcheck"] if memcheck else [])], check=True)


def time_report(cpu, include_regular):
    """Compare the two spellings, then change only the library."""
    import batch_cost

    original, scoped = migration_roles.reports()
    control, focused = BUILD / "control", BUILD / "focused"
    if not control.is_file() or not focused.is_file():
        raise SystemExit("Run removal.py without --time-report to build the trial drivers first.")
    baseline = {"explicit": [control]}
    if include_regular:
        regular = BUILD / "regular-control"
        if not regular.is_file():
            raise SystemExit("Run removal.py --regular to build the regular compiler first.")
        baseline["regular"] = [regular, "--compile"]
    batch_cost.WORK.mkdir(exist_ok=True, parents=True)
    programs = {}
    count = 4000
    for name, source, drivers in (
        ("explicit", original, baseline),
        ("selected", scoped, {"selected": [control], "focused": [focused]}),
    ):
        path = batch_cost.WORK / f"report-{name}.plenty"
        path.write_text(source[:source.index("def attempt(")] + f"""def main() -> Result[i32, AllocError | shlex.ShlexError | encoding.EncodingError]:
    root = alloc.system()
    labels = alloc.budget(&root, 8192)?
    exports = alloc.pool(&root, 8192, 64)?
    for i in range({count}):
        title, payload = prepare(&labels, &exports, "maple 'summer garden'")?
        if title != "MAPLE / SUMMER GARDEN" or payload != "4d41504c45202f2053554d4d45522047415244454e":
            return Ok(1)
    Ok(0)
""")
        programs.update(batch_cost.build(path, "report", drivers))
    batch_cost.measure("report", programs, cpu, 24, 9, count)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--diff", choices=TRIALS, help="print the library edits and skip compilation")
    action.add_argument("--time-report", metavar="CPU", type=int, help="benchmark with saved trial drivers")
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--memcheck", action="store_true")
    parser.add_argument("--regular", action="store_true", help="include the regular compiler as a control")
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    os.environ.update(PLENTY_CACHE="off", LC_ALL="C")
    audit_std.inventory()
    if args.diff:
        preview(args.diff)
        return
    if args.time_report is not None:
        time_report(args.time_report, args.regular)
        return
    drivers, regular = build(args.regular)
    check(drivers, regular, args.jobs, args.memcheck)


if __name__ == "__main__":
    main()
