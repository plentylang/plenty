"""Audit ordinary Plenty operations with preallocated, tracing and refusing providers."""
import argparse
import re
import shutil
import subprocess
import tempfile
from collections import Counter, deque
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from textwrap import indent

import verify
from std_cases import CASES


# Prepare inputs before the measurement, then drop the provider handle
# before observing results. Mode 0 is plain, 1 plain with system refusal,
# 2 selected with refusal at a given grant, 3 selected with system refusal,
# 4 selected with normal system allocation and a zero-allocation check,
# and 5 selected with a single system allocation allowed.
def trial(index, probe, explicit):
    setup = indent(probe.setup, "    ")
    if explicit:
        setup += "\n    other = observer(-1)?"
        action = f"""with use(&other):
        {probe.explicit}"""
    else:
        action = f"""if mode < 2:
        {probe.call}
    else:
        with use(&out):
            {probe.call}"""
    return f"""
def trial{index}(mode: i64, at: i64) -> Result[bool, IoError | AllocError]:
{setup}
    out = observer(at)?
    if mode == 1 or mode == 3:
        print("__test_fail_allocations_after_0__")?
    if mode == 5:
        print("__test_fail_allocations_after_1__")?
    if mode == 4:
        print("__test_begin_no_allocations__")?
    result = {action}
    if mode == 4:
        print("__test_end_no_allocations__")?
    if mode == 1 or mode == 3 or mode == 5:
        print("__test_restore_allocations__")?
    drop(out)
    match result:
        case Ok(v):
            print("ok", {probe.check})?
            Ok(True)
        case Err(reason):
            print("error", reason)?
            Ok(False)
"""


def program(group, probes, *, prelude=None):
    declarations, runs = [], []
    for probe in probes:
        for explicit in [False, True] if probe.explicit else [False]:
            index = len(declarations)
            declarations.append(trial(index, probe, explicit))
            runs.append(f'    print("case {probe.name} {"explicit" if explicit else "ordinary"}")?')
            if not explicit:
                runs.append(f"""    drop(trial{index}(0, 0)?)
    drop(trial{index}(1, 0)?)""")
            runs.append(f"""    if trial{index}(3, 0)?:
        drop(trial{index}(4, 0)?)""")
            if f"{group}.{probe.name}" in LIMITED:
                runs.append(f"""    drop(trial{index}(5, 0)?)""")
            runs.append(f"""    for at in range(1, 130):
        done = trial{index}(2, at)?
        print("baseline")?
        if done:
            break""")
    definitions = CASES[group][0] if prelude is None else prelude
    return "\n".join(["from observer import observer", definitions, *declarations, """
def main() -> Result[(), IoError | AllocError]:
    print("__test_fail_allocations_after_0__")?
    control = list[i64].with_capacity(64)
    print("__test_restore_allocations__")?
    print("enabled", control.is_err())?""", *runs, "    Ok(())\n"])


# These operations prepare a statement even when no payload is returned.
LIMITED = {"db.kv.miss": "system", "db.kv.get": "mixed", "db.sqlite.prepare": "system"}
# A stream join, rendering through a formatter and pre-reserving the
# spelling in ascii_string_in use different algorithms in this revision.
DIFFERENT = {"iterables.join_text_stream", "strings.quote_text", "fmt.ascii_string"}


def inventory():
    """Catch missing cases when the explicit controls on this branch change."""
    labels = Counter(f"{group}.{p.name}" for group, (_, probes) in CASES.items() for p in probes)
    if duplicates := sorted(label for label, count in labels.items() if count > 1):
        raise SystemExit(f"duplicate probes: {duplicates}")
    if stale := (LIMITED.keys() | DIFFERENT) - labels.keys():
        raise SystemExit(f"missing probes for documented differences: {sorted(stale)}")
    root = Path(__file__).resolve().parents[2] / "stdlib/std"
    interface = (root / "alloc.plentyi").read_text(encoding="utf-8")
    methods = interface.split("pub class Allocator:", 1)[1].split("\npub def system(", 1)[0]
    targets = set(re.findall(r"pub def (\w+)", methods)) - {"share", "block"}
    pairs = {p.explicit[4:].split("(")[0].split("[")[0] for _, probes in CASES.values()
             for p in probes if p.explicit.startswith("out.")}
    if targets != pairs:
        raise SystemExit(f"unmatched Allocator methods: {sorted(targets ^ pairs)}")
    overloads = set()
    for module in ("collections", "fmt", "json", "url", "db.kv", "db.sqlite", "db.sqlite.rows"):
        source = (root / module.replace(".", "/")).with_suffix(".plenty").read_text(encoding="utf-8")
        for name in re.findall(r"pub def (\w+)_in\b", source):
            overloads.add(f"{module}.{name}")
    controls = {f"{group}.{p.name}" for group, (_, probes) in CASES.items()
                for p in probes if "_in(" in p.explicit}
    if overloads != controls:
        raise SystemExit(f"unmatched library overloads: {sorted(overloads ^ controls)}")
    return len(targets), len(overloads)


BLOCKED = ("__test_fail_allocations_after_0__", "__test_restore_allocations__")
COUNTED = ("__test_begin_no_allocations__", "__test_end_no_allocations__")


def parse(group, probes, output):
    lines = deque(output.decode().splitlines())
    label = group

    def take():
        if not lines:
            raise SystemExit(f"{label}: incomplete output")
        return lines.popleft()

    def expect(*wanted):
        for value in wanted:
            got = take()
            if value != got:
                raise SystemExit(f"{label}: expected {value!r}, got {got!r}")

    def result(line):
        if line == "ok True":
            return True
        if line.startswith("error ") and "AllocError.OutOfMemory" in line:
            return False
        raise SystemExit(f"{label}: incorrect result {line!r}")

    def guarded():
        expect(*BLOCKED)
        return result(take())

    def trace():
        prefixes = []
        while True:
            requests = []
            live = set()
            refused = False
            ok = None
            while (line := take()) != "baseline":
                if line == "-2" and not refused and ok is None:
                    refused = True
                elif line.startswith("-1 ") and line[3:].isdecimal():
                    index = int(line[3:])
                    if index not in live:
                        raise SystemExit(f"{label}: release of inactive grant {index}")
                    live.remove(index)
                elif line.isdecimal() and not refused and ok is None:
                    requests.append(int(line))
                    live.add(len(requests))
                elif ok is None:
                    ok = result(line)
                else:
                    raise SystemExit(f"{label}: unexpected trace event {line!r}")
            if live or ok is None or refused == ok:
                raise SystemExit(f"{label}: unbalanced grants or wrong refusal result")
            if ok:
                if prefixes != [requests[:i] for i in range(len(requests))]:
                    raise SystemExit(f"{label}: incomplete refusal sweep")
                return requests
            prefixes.append(requests)

    expect(*BLOCKED)
    if take() != "enabled True":
        raise SystemExit("rebuild scoped_alloc with --features scoped-alloc-spike,runtime-checks")
    for probe in probes:
        label = f"{group}.{probe.name}"
        trials = []
        for lane in ["ordinary", "explicit"] if probe.explicit else ["ordinary"]:
            expect(f"case {probe.name} {lane}")
            if lane == "ordinary":
                expect("ok True")
                plain_ok = guarded()
            independent = guarded()
            if independent:
                expect(*COUNTED, "ok True")
            if label in LIMITED:
                expect("__test_fail_allocations_after_1__", BLOCKED[1], "ok True")
            sizes = trace()
            if independent:
                kind = "selected" if sizes else "none"
            else:
                kind = "mixed" if sizes else "system"
            trials.append((kind, sizes))
        yield label, plain_ok, trials
    if lines:
        raise SystemExit(f"{group}: extra output {take()!r}")


def plain(group, probes, work, compiler):
    """Run the same calls with the ordinary compiler, without experimental imports."""
    declarations = [CASES[group][0]]
    main = ["def main() -> Result[(), IoError | AllocError]:"]
    for i, probe in enumerate(probes):
        declarations.append(f"""
def control{i}() -> Result[bool, IoError | AllocError]:
{indent(probe.setup, "    ")}
    match {probe.call}:
        case Ok(v):
            Ok({probe.check})
        case Err(_):
            Ok(False)
""")
        main.append(f'    print("{probe.name}", control{i}()?)?')
    source, exe = work / "plain.plenty", work / "plain"
    source.write_text("\n".join([*declarations, *main, "    Ok(())\n"]), encoding="utf-8")
    verify.run((compiler, "--compile", source, "-o", exe), work)
    if verify.run((exe,), work).decode().splitlines() != [f"{p.name} True" for p in probes]:
        raise SystemExit(f"{group}: incorrect result in the ordinary compiler control")


def observe(group, probes, work, args):
    source, exe = work / f"{group}.arena", work / "program"
    source.write_text(program(group, probes), encoding="utf-8")
    if args.fast:
        command = (args.driver, "--fast-compile", source, "-o", exe)
        if args.report:
            # An earlier driver may reject one expression. Bisect its batch
            # without hiding crashes, timeouts or invalid runtime output.
            built = subprocess.run(command, cwd=work, capture_output=True, timeout=180, check=False)
            if built.returncode == 1 and built.stderr.startswith(b"error: "):
                if len(probes) == 1:
                    return [(f"{group}.{probes[0].name}", None, [])]
                mid = len(probes) // 2
                return observe(group, probes[:mid], work, args) + observe(group, probes[mid:], work, args)
            if built.returncode or built.stderr:
                raise SystemExit(f"{group}: compiler returned {built.returncode}: {built.stderr!r}")
        else:
            verify.run(command, work)
        output = verify.run((exe,), work)
    else:
        output = verify.compare(source, work, args.memcheck, compiler=args.driver)
    return list(parse(group, probes, output))


def run(group, args):
    probes = CASES[group][1]
    with tempfile.TemporaryDirectory(dir=verify.TARGET) as tmp:
        work = Path(tmp)
        if args.plain:
            plain(group, probes, work, args.plain)
        shutil.copyfile(Path(__file__).with_name("observer.plenty"), work / "observer.plenty")
        return observe(group, probes, work, args)


def describe(kind, requests):
    # Cumulative payload requested from the selected provider. A temporary
    # can be released before the next request, so this is not peak usage.
    return f"{kind} {len(requests)} ({sum(requests)} B)"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", type=Path, default=verify.DRIVER)
    parser.add_argument("--plain", type=Path, help="also check ordinary calls with an unmodified plenty binary")
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--report", action="store_true", help="show unexpected routing without failing")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--fast", action="store_true", help="run only fast compilation")
    modes.add_argument("--memcheck", action="store_true")
    parser.add_argument("groups", nargs="*", help="default to every group")
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    args.driver = args.driver.resolve()
    if args.plain:
        args.plain = args.plain.resolve()
    groups = args.groups or list(CASES)
    if len(set(groups)) != len(groups):
        parser.error("supply each group only once")
    if missing := set(groups) - CASES.keys():
        parser.error(f"unknown groups {sorted(missing)}")
    methods, overloads = inventory()
    print(f"Catalogue covers {methods} Allocator methods and {overloads} library overloads")
    totals = Counter()
    ordinary = explicit = pairs = matches = 0
    unexpected = []
    with ThreadPoolExecutor(max_workers=args.jobs) as workers:
        for rows in workers.map(lambda g: run(g, args), groups):
            for label, plain_ok, trials in rows:
                if not trials:
                    totals["rejected"] += 1
                    print(f"{label:<42} rejected")
                    unexpected.append(label)
                    continue
                kind, requests = trials[0]
                totals[kind] += 1
                ordinary += len(requests)
                extra = ""
                if len(trials) == 2:
                    control, sizes = trials[1]
                    pairs += 1
                    explicit += len(sizes)
                    match = control == kind and requests == sizes
                    matches += match
                    extra = f" / {describe(control, sizes)}"
                    if not match:
                        extra += " (different)"
                        if label not in DIFFERENT:
                            unexpected.append(label)
                print(f"{label:<42} {describe(kind, requests)}{extra}")
                if plain_ok or any(k != LIMITED.get(label, "selected") for k, _ in trials):
                    unexpected.append(label)
    print(f"{sum(totals.values())} ordinary calls {dict(totals)}, {ordinary} ordinary and {explicit} explicit refusals")
    print(f"{matches}/{pairs} pairs matched routing and request sizes")
    if unexpected:
        print(f"Review routing for {', '.join(dict.fromkeys(unexpected))}")
        if not args.report:
            raise SystemExit(1)


if __name__ == "__main__":
    main()
