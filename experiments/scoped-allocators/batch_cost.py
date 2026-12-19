"""Time the same checked work with ordinary storage and reusable scratch."""
import argparse
import json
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
WIDTH = 512


def kernel(name):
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


def source(name, scope, count):
    loop = f"""    for i in range({count}):
        if not job({WIDTH})?:
            return Ok(1)"""
    if scope == "reuse":
        loop = f"""    with scratch_space(131072)?:
        for i in range({count}):
            valid = with scratch()?:
                job({WIDTH})?
            if not valid:
                return Ok(1)"""
    return kernel(name) + f"""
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


def profile(name, programs):
    for label, cmd in programs.items():
        exe = cmd[-1]
        counts = bench.release_counts(exe)
        sites = exe.with_suffix(".sites").read_text().splitlines()
        locked = sum(int(s.split()[0]) for s in sites if "%rip" not in s)
        clears = reserves = 0
        caller = callee = ""
        for line in exe.with_suffix(".cg").read_text().splitlines():
            if line.startswith("fn="):
                caller = line[3:]
            elif line.startswith("cfn="):
                callee = line[4:]
            elif line.startswith("calls=") and "Entries>::push" in caller and "memset" in callee:
                clears += int(line.split()[0][6:])
            elif line.startswith("calls=") and callee.endswith("Collection>::try_reserve"):
                reserves += int(line.split()[0][6:])
        print(json.dumps({"case": name, "build": label, **counts,
                          "locked": locked, "push_clears": clears,
                          "reservations": reserves}), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--regular", type=Path, action="append", default=[])
    parser.add_argument("--spike", type=Path, action="append", default=[])
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--compile-rounds", type=int, default=0)
    parser.add_argument("--count", type=int, default=4000)
    parser.add_argument("--profile", action="store_true")
    parser.add_argument("--kernels", nargs="+", choices=[*KERNELS, "box"],
                        default=[*KERNELS, "box"])
    args = parser.parse_args()
    if not args.regular and not args.spike:
        parser.error("pass one or more --regular and/or --spike executables in comparison order")
    WORK.mkdir(exist_ok=True, parents=True)
    for scope, binaries in (("ordinary", args.regular), ("reuse", args.spike)):
        if not binaries:
            continue
        options = ["--no-strip"] if args.profile else []
        if scope == "ordinary":
            options.append("--compile")
        drivers = {str(i): [binary.resolve(), *options] for i, binary in enumerate(binaries)}
        for k in args.kernels:
            name = f"{scope}-{k}"
            path = WORK / f"{name}.plenty"
            path.write_text(source(k, scope, 8 if args.profile else args.count))
            programs = build(path, name, drivers)
            if args.profile:
                profile(name, programs)
            else:
                measure(name, programs, args.cpu, args.rounds, args.compile_rounds, args.count)


if __name__ == "__main__":
    main()
