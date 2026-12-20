"""Time the same checked work with ordinary, selected and reusable storage."""
import argparse
import json
import os
import subprocess
from collections import Counter
from pathlib import Path
from statistics import median

import bench

WORK = bench.WORK / "batch-cost"
KERNELS = {
    "list": ("[i for i in range(n)]", "rows[41] == 41"),
    "boxes": ("[Box(i)? for i in range(n)]", "*rows.pop(41).unwrap() == 41"),
    "dict": ("{i: i for i in range(n)}", "rows[41] == 41"),
    "set": ("{i for i in range(n)}", "41 in rows"),
}
SAMPLES = {
    "empty": """def job(n: i64) -> Result[bool, AllocError]:
    rows: list[i64] = []?
    totals: dict[i64, i64] = {}?
    Ok(len(rows) == 0 and len(totals) == 0)
""",
    "literal": """def job(n: i64) -> Result[bool, AllocError]:
    rows = [n, 9]?
    totals = {n: 7, 9: n}?
    Ok(rows[0] == n and totals[9] == n)
""",
    "multi": """def job(n: i64) -> Result[bool, AllocError]:
    rows = [j for i in range(2) for j in range(2)]?
    Ok(len(rows) == 4 and rows[3] == 1)
""",
    "single": """def job(n: i64) -> Result[bool, AllocError]:
    rows = [i for i in range(4)]?
    Ok(len(rows) == 4 and rows[3] == 3)
""",
    "bytes": """import std.bytes as binary

def job(n: i64) -> Result[bool, AllocError]:
    mut buf = binary.with_capacity(n)?
    buf.extend(b"maple")?
    Ok(buf.len() == 5 and buf[4] == 101)
""",
    "columns": """class Row:
    count: i64

def job(n: i64) -> Result[bool, AllocError]:
    mut rows = clist[Row].with_capacity(n)?
    rows.append(Row(41)).unwrap()
    Ok(len(rows) == 1 and rows[0].count == 41)
""",
}
WIDTH = 512
PROFILE_JOBS = 8
SPACE = 131072
PROVIDERS = {
    "system": "root.share()",
    "budget": "alloc.budget(&root, 131072)?",
    "pool": "alloc.pool(&root, 131072, 128)?",
}


def kernel(name):
    if name in SAMPLES:
        return SAMPLES[name]
    if name == "box":
        return """def job(n: i64) -> Result[bool, AllocError]:
    for i in range(n):
        x = Box(i)?
        if *x != i:
            return Ok(False)
    Ok(True)
"""
    expr, check = KERNELS[name]
    binding = "mut rows" if name == "boxes" else "rows"
    return f"""def job(n: i64) -> Result[bool, AllocError]:
    {binding} = {expr}?
    Ok(len(rows) == n and {check})
"""


def source(name, scope, count, space=SPACE, width=WIDTH):
    imports = ""
    loop = f"""    for i in range({count}):
        if not job({width})?:
            return Ok(1)"""
    if scope == "fresh":
        loop = f"""    for i in range({count}):
        valid = with scratch({space})?:
            job({width})?
        if not valid:
            return Ok(1)"""
    elif scope == "reuse":
        loop = f"""    with scratch_space({space})?:
        for i in range({count}):
            valid = with scratch()?:
                job({width})?
            if not valid:
                return Ok(1)"""
    elif scope in PROVIDERS:
        imports = "import std.alloc as alloc\n"
        loop = f"""    root = alloc.system()
    storage = {PROVIDERS[scope]}
    with use(&storage):
        for i in range({count}):
            if not job({width})?:
                return Ok(1)"""
    return imports + kernel(name) + f"""
def main() -> Result[i32, AllocError]:
{loop}
    Ok(0)
"""


def build(path, name, drivers):
    programs = {}
    for label, command in drivers.items():
        exe = WORK / f"{name}-{label}"
        programs[label] = [*command, path, "-o", exe]
        bench.run(*programs[label])
    return programs


def measure(name, programs, cpu, rounds, compile_rounds, count):
    builds = bench.batches(programs, compile_rounds) if compile_rounds else {}
    runs = {k: ["taskset", "-c", str(cpu), cmd[-1]] for k, cmd in programs.items()}
    if name == "reuse-box" and count == 4000:
        exe = WORK / "bump"
        bench.run("gcc", "-O2", "-fno-tree-loop-distribute-patterns",
                  Path(__file__).with_name("bump.c"), "-o", exe)
        runs["C"] = ["taskset", "-c", str(cpu), exe]
    samples = bench.batches(runs, rounds)
    for label, run in runs.items():
        fields = {
            "case": name, "build": label, "cpu": cpu, "jobs": count, "ms": samples[label],
            "median_ms": median(samples[label]), "perf": bench.perf_counts(run),
            "text_bytes": int(bench.run("size", run[-1]).stdout.splitlines()[1].split()[0]),
        }
        if label in builds:
            fields["compile_ms"] = builds[label]
            fields["compile_perf"] = bench.perf_counts(programs[label])
        print(json.dumps(fields), flush=True)


def resident(name, programs, rounds, count):
    # GNU time starts the program from a small process. wait4 directly
    # from Python includes the Python parent's peak RSS on this system.
    samples = {k: [] for k in programs}
    for _ in range(rounds):
        for label, cmd in programs.items():
            trial = bench.run("time", "-f", "%M %R", cmd[-1], stderr=subprocess.PIPE)
            rss, faults = map(int, trial.stderr.split())
            samples[label].append((rss, faults))
    for label, rows in samples.items():
        rss, faults = zip(*rows, strict=True)
        print(json.dumps({"case": name, "build": label, "jobs": count,
                          "peak_kib": rss, "minor_faults": faults}), flush=True)


def profile(name, programs, width=WIDTH):
    for label, cmd in programs.items():
        exe = cmd[-1]
        # Isolate instructions executed at least once per box on average.
        # Keep the annotated disassembly for checking the loop by hand.
        boxes = PROFILE_JOBS * width if name.endswith("-box") else None
        counts = bench.release_counts(exe, threshold=boxes)
        if boxes:
            hot = Counter()
            for site in exe.with_suffix(".hot").read_text().splitlines():
                count, _, rest = site.partition(" ")
                function = rest.split(">: ", 1)[0].removeprefix("<")
                hot[function] += int(count) / boxes
            counts["hot_instructions_per_box"] = hot
        sites = exe.with_suffix(".sites").read_text().splitlines()
        locked = sum(int(s.split()[0]) for s in sites if "%rip" not in s)
        clears = reserves = 0
        storage = Counter()
        caller = callee = ""
        for line in exe.with_suffix(".cg").read_text().splitlines():
            if line.startswith("fn="):
                caller = line[3:]
            elif line.startswith("cfn="):
                callee = line[4:]
            elif line.startswith("calls="):
                n = int(line.split()[0][6:])
                if "Entries>::push" in caller and "memset" in callee:
                    clears += n
                if callee.endswith("Collection>::try_reserve"):
                    reserves += n
                op = "clear" if "memset" in callee else callee
                if caller.endswith(("Allocator>::for_overwrite", "Allocator>::allocate")) and op in (
                        "clear", "calloc", "malloc", "posix_memalign"):
                    storage[caller.rsplit("::", 1)[-1] + "." + op] += n
                if "drop_glue::<plenty_runtime::allocator::Block>" in caller and "memset" in callee:
                    storage["release.clear"] += n
        print(json.dumps({"case": name, "build": label, **counts,
                          "locked": locked, "push_clears": clears,
                          "reservations": reserves, "storage": storage}), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--regular", type=Path, action="append", default=[])
    parser.add_argument("--spike", type=Path, action="append", default=[])
    parser.add_argument("--policies", nargs="+", choices=["fresh", "reuse", *PROVIDERS], default=["reuse"],
                        help="storage to test with each --spike driver")
    parser.add_argument("--space", type=int, default=SPACE, help="scratch capacity in bytes")
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--compile-rounds", type=int, default=0)
    parser.add_argument("--count", type=int, default=4000)
    parser.add_argument("--width", type=int, default=WIDTH,
                        help="items per job, or reserved bytes or column rows for the reservation probes")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--profile", action="store_true")
    mode.add_argument("--resident", action="store_true", help="measure peak RSS and minor faults with GNU time")
    parser.add_argument("--kernels", nargs="+", choices=[*KERNELS, "box", *SAMPLES],
                        default=[*KERNELS, "box"])
    args = parser.parse_args()
    if not args.regular and not args.spike:
        parser.error("pass one or more --regular and/or --spike executables in comparison order")
    if args.rounds < 1 or args.compile_rounds < 0 or args.count < 1 or args.space < 1:
        parser.error("expected positive rounds, count and space, and nonnegative compile rounds")
    if args.width < 1 or (args.width <= 41 and any(k in KERNELS for k in args.kernels)):
        parser.error("width must be positive and collection jobs need at least 42 items")
    os.environ.update(PLENTY_CACHE="off", LC_ALL="C")
    WORK.mkdir(exist_ok=True, parents=True)
    policies = {"ordinary": args.regular, **dict.fromkeys(args.policies, args.spike)}
    for scope, binaries in policies.items():
        if not binaries:
            continue
        options = ["--no-strip"] if args.profile else []
        if scope == "ordinary":
            options.append("--compile")
        drivers = {str(i): [binary.resolve(), *options] for i, binary in enumerate(binaries)}
        for k in args.kernels:
            name = f"selected-{scope}-{k}" if scope in PROVIDERS else f"{scope}-{k}"
            if scope in ("fresh", "reuse") and args.space != SPACE:
                name = f"{scope}-{args.space}-{k}"
            if args.width != WIDTH:
                name = f"width-{args.width}-{name}"
            path = WORK / f"{name}.plenty"
            path.write_text(source(k, scope, PROFILE_JOBS if args.profile else args.count, args.space, args.width))
            programs = build(path, name, drivers)
            if args.profile:
                profile(name, programs, args.width)
            elif args.resident:
                resident(name, programs, args.rounds, args.count)
            else:
                measure(name, programs, args.cpu, args.rounds, args.compile_rounds, args.count)


if __name__ == "__main__":
    main()
