"""Measure complete jobs using ordinary calls and different allocator scopes.

Run in a release build with the Plenty cache off. Each job supplies its own
answer check. The fit probe runs two consecutive jobs in the same workspace.
"""
import argparse
import json
import os
from pathlib import Path
from statistics import median
from textwrap import indent

import batch_cost
import bench
import verify

WORK = bench.WORK / "applications"
JOBS = Path(__file__).with_name("jobs")
FIT = """

def fits(size: i64) -> Result[bool, AllocError | OverflowError[i64]]:
{inputs}    with scratch_space(size)?:
        for i in range(2):
            valid = with scratch()?:
                job({argument})?
            if not valid:
                return Ok(False)
    Ok(True)

def main() -> Result[(), IoError | AllocError | OverflowError[i64]]:
    mut low = 0
    mut high = 262144
    while low + 1 < high:
        mid = (low + high) // 2
        if fits(mid).unwrap_or(False):
            high = mid
        else:
            low = mid
    print(high, fits(high)?, fits(low).unwrap_or(False))?
    Ok(())
"""
# Use the same capacity for fresh and reused arenas. Leave room for the
# larger layout with individual cleanup, including in the shared driver.
SIZES = {"parse": 8192, "words": 8192, "group": 16384, "rows": 65536, "readings": 32768}
CASES = ("ordinary", "budget", "pool", "fresh", "reuse", "retained")
# The public JSON parser has no explicit counterpart.
PAIRED = ("words", "group", "rows", "readings")
# These two ordinary jobs also rewrite the explicit loops as comprehensions.
# Measure switching allocator syntax alone before changing iteration.
LOOPS = ("rows", "readings")


def inputs_for(job):
    if job == "readings":
        return "    readings = [sample for sample in range(512)]?\n    samples = &readings[:]\n", "samples"
    return "", ""


def kernel(job, explicit=False):
    root = JOBS / "explicit" if explicit else JOBS
    body = (root / (job + ".plenty")).read_text()
    # Keep the controls usable as modules. Both generated programs
    # and the refusal observer supply this import at the top level.
    return body.removeprefix("import std.alloc as alloc\n\n") if explicit else body


def loop_kernel(job):
    source = kernel(job, explicit=True)
    if job == "rows":
        source = verify.changed(source, "direct(storage: &alloc.Allocator)", "job()")
        source = verify.changed(source, "storage.list_with_capacity[(i64, i64)]",
                                "list[(i64, i64)].with_capacity")
        return verify.changed(source, "storage.empty_list[i64]()", "list[i64]()")
    if job == "readings":
        source = verify.changed(source, "direct(storage: &alloc.Allocator, ", "job(")
        return verify.changed(source, "storage.empty_list[(i64, i64)]()", "list[(i64, i64)]()")
    raise ValueError(job)


def call(argument, provider=None):
    if provider:
        args = ", ".join(t for t in (provider, argument) if t)
        return f"direct({args})"
    return f"job({argument})"


def program(job, case, count):
    explicit = case.startswith("explicit-")
    body = loop_kernel(job) if case.startswith("loop-") else kernel(job, explicit)
    case = case.removeprefix("explicit-").removeprefix("loop-")
    inputs, argument = inputs_for(job)
    imports = setup = scope = ""
    if case in ("budget", "pool"):
        imports = "import std.alloc as alloc\n"
        provider = ("alloc.budget(&root, 131072)" if case == "budget"
                    else "alloc.pool(&root, 131072, 128)")
        setup = f"    root = alloc.system()\n    storage = {provider}?\n"
        if not explicit:
            scope = "use(&storage)"
    elif case == "fresh":
        scope = f"scratch({SIZES[job]})?"
    elif case in ("reuse", "retained"):
        scope = "scratch()?"
        setup = f"    with scratch_space({SIZES[job]})?:\n"
    elif case != "ordinary":
        raise ValueError(case)
    invoke = call(argument, "&storage" if explicit else None) + "?"
    if scope:
        invoke = f"with {scope}:\n        {invoke}"
    loop = f"""for i in range({count}):
    valid = {invoke}
    if not valid:
        return Ok(1)"""
    space = "        " if case in ("reuse", "retained") else "    "
    return (imports + body + "\ndef main() -> Result[i32, AllocError | OverflowError[i64]]:\n"
            + inputs + setup + indent(loop, space) + "\n    Ok(0)\n")


def fit(job, args, *, collection=False):
    source = WORK / f"{job}-fit.arena"
    if collection:
        body = batch_cost.kernel(job)
        code = FIT.format(inputs="", argument=batch_cost.WIDTH)
        limit = 131072
    else:
        body = kernel(job)
        inputs, argument = inputs_for(job)
        code, limit = FIT.format(inputs=inputs, argument=argument), SIZES[job]
    source.write_text(body + code)
    sizes = {}
    for case, flags in (("reuse", ()), ("retained", ("--retain-scratch",))):
        modes = verify.MODES if args.check else ((),)
        result = verify.compare(source, WORK, args.memcheck, compiler=args.spike,
                                modes=[mode + flags for mode in modes])
        size, fits, smaller = result.split()
        if (fits, smaller) != (b"True", b"False") or not 1 < int(size) <= limit:
            raise RuntimeError(f"{job} {case} fit boundary {result!r}")
        sizes[case] = int(size)
    if sizes["reuse"] > sizes["retained"]:
        raise RuntimeError(f"{job} used more workspace than retained cleanup")
    return sizes


def build(job, args, count):
    commands = {}
    cases = CASES
    if args.explicit and job in PAIRED:
        # Use the identical source on both compilers. This separates
        # switching compiler builds from switching the caller to use().
        cases += ("explicit-budget", "explicit-pool", "spike-explicit-budget", "spike-explicit-pool")
        if job in LOOPS:
            cases += ("loop-ordinary", "loop-budget", "loop-pool", "loop-reuse")
    for case in cases:
        path = WORK / f"{job}-{case}.plenty"
        path.write_text(program(job, case.removeprefix("spike-"), count))
        regular = case in ("ordinary", "loop-ordinary") or case.startswith("explicit-")
        driver = [args.regular] if regular else [args.spike]
        if args.profile:
            driver.append("--no-strip")
        if regular:
            driver.append("--compile")
        if case == "retained":
            driver.append("--retain-scratch")
        exe = path.with_suffix("")
        commands[case] = [*driver, path, "-o", exe]
        bench.run(*commands[case])
        if args.check:
            bench.run(exe)
            if args.memcheck:
                bench.run(*verify.MEMCHECK, exe)
    return commands


def measure(job, args):
    sizes = fit(job, args)
    count = 8 if args.profile or args.check else args.count
    programs = build(job, args, count)
    if args.check:
        print(json.dumps({"job": job, "fit": sizes, "verified": list(programs)}), flush=True)
        return
    commands = {k: ["taskset", "-c", str(args.cpu), cmd[-1]] for k, cmd in programs.items()}
    if not args.profile:
        times = bench.batches(commands, args.rounds)
    for case, command in commands.items():
        fields = {"job": job, "case": case, "count": count, "capacity": SIZES[job],
                  "fit": sizes.get(case)}
        if args.profile:
            peak, counts = bench.heap_profile(command[-1])
            fields.update(peak_heap=peak, counts=counts)
            if args.trace_slabs:
                fields["slab_bytes"] = bench.slab_bytes(command[-1])
        else:
            fields.update(ms=times[case], median_ms=median(times[case]), cpu=args.cpu,
                          perf=bench.perf_counts(command),
                          text_bytes=int(bench.run("size", command[-1]).stdout.splitlines()[1].split()[0]))
        print(json.dumps(fields), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--regular", type=Path, default=bench.PLENTY)
    parser.add_argument("--spike", type=Path, default=bench.SPIKE)
    parser.add_argument("--count", type=int, default=4000)
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--jobs", choices=list(SIZES), nargs="+", default=list(SIZES))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--profile", action="store_true")
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--collections", action="store_true",
                      help="find the first fitting capacity for batch_cost.py collections")
    parser.add_argument("--memcheck", action="store_true")
    parser.add_argument("--explicit", action="store_true", help="compare selected jobs with the direct B13 APIs")
    parser.add_argument("--trace-slabs", action="store_true", help="also trace small-pool mappings with strace")
    args = parser.parse_args()
    if args.trace_slabs and not args.profile:
        parser.error("--trace-slabs needs --profile")
    if args.memcheck and not args.check:
        parser.error("--memcheck needs --check")
    if min(args.count, args.rounds) < 1:
        parser.error("count and rounds must be positive")
    args.regular, args.spike = args.regular.resolve(), args.spike.resolve()
    os.environ["PLENTY_CACHE"] = "off"
    WORK.mkdir(exist_ok=True, parents=True)
    if args.collections:
        for job in batch_cost.KERNELS:
            print(json.dumps({"job": job, "fit": fit(job, args, collection=True)}), flush=True)
        return
    for job in args.jobs:
        measure(job, args)


if __name__ == "__main__":
    main()
