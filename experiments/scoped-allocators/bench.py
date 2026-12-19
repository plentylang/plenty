"""Compare system and budgeted list factories or library calls and isolated scratch blocks. Linux x86-64 only.

Run at the repository root with both release drivers built. Nothing in this
program modifies the compiler, the runtime, or a cache entry.
"""
import argparse
import json
import os
import platform
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path
from statistics import median
from time import perf_counter_ns

ROOT = Path(__file__).resolve().parents[2]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
PLENTY = TARGET / "release" / "plenty"
SPIKE = TARGET / "release" / "examples" / "scoped_alloc"
WORK = TARGET / "scoped-alloc-bench"
CASES = ("ordinary", "root", "explicit", "explicit-spike", "threaded", "inherited", "shared", "mixed")
SCRATCH_CASES = ("manual-count", "scratch-count", "retained", "rebuilt", "promoted")
REPORT_CASES = ("ordinary", "root", "explicit", "explicit-spike", "inherited")
# The input path is embedded in the binary. Give paired controls the
# same input file even during timing and profiling.
CONTROLS = {"root": "ordinary", "explicit-spike": "explicit"}


def source(case, count):
    selected = case in ("explicit", "explicit-spike", "threaded")
    imports = "import std.alloc as alloc\n" if case not in ("ordinary", "root") else ""
    param = "out: &alloc.Allocator, " if selected else ""
    call = "&out, " if selected else ""
    arg = "&provider, " if selected else ""
    create = "[i, i, i, i]"
    setup = ""
    if case == "threaded":
        # Match the inherited literal and controlled provider. Only the
        # placement of the scope and the explicit parameter differ.
        create = "with use(&out):\n        [i, i, i, i]"
    elif selected:
        # Same size and four checked insertions as the literal lowering.
        create = """mut xs = out.list_with_capacity[i64](4)?
    xs.append(i)?
    xs.append(i)?
    xs.append(i)?
    xs.append(i)?
    Ok(xs)"""
    if imports:
        setup = "provider = alloc.budget(&alloc.system(), 65536)?\n    "
    if case in ("mixed", "shared"):
        setup += "with use(&provider):\n        warm = helper(0)?\n    "
    iteration = f"helper({arg}i)?"
    if case == "inherited":
        iteration = f"with use(&provider):\n            {iteration}"
    return f"""{imports}
def build({param}i: i64) -> Result[list[i64], AllocError]:
    {create}

def identity(i: i64) -> i64:
    i

def helper({param}i: i64) -> Result[list[i64], AllocError]:
    build({call}identity(i))

def main() -> Result[i32, AllocError]:
    {setup}mut last = 0
    for i in range({count}):
        xs = {iteration}
        last = xs[3]
    if last != {count - 1}:
        return Ok(1)
    Ok(0)
"""


def report_source(case, count):
    """Keep the same inputs and result checks as the refusal sweep."""
    path = Path(__file__).with_name("cases") / "report.arena"
    setup, marker, _ = path.read_text().partition("    for at in range(")
    if not marker:
        raise ValueError(f"missing refusal sweep in {path}")
    setup = setup.replace("Result[(), IoError | AllocError", "Result[i32, AllocError")
    call = "report(text, &counts, &tree, &bounds)?"
    if case in ("ordinary", "root"):
        setup = setup.removeprefix("import std.alloc as alloc\n")
    else:
        setup += "    provider = alloc.budget(&alloc.system(), 65536)?\n"
    if case in ("explicit", "explicit-spike"):
        setup = setup.replace("def report(", "def report(out: &alloc.Allocator, ")
        for operation in ("url.parse", "counts.most_common", "json.encode_text"):
            if setup.count(f"{operation}(") != 1:
                raise ValueError(f"expected a single {operation} call in {path}")
            setup = setup.replace(f"{operation}(", f"{operation}_in(&out, ")
        call = call.replace("report(", "report(&provider, ")
    elif case == "inherited":
        call = f"with use(&provider):\n            {call}"
    return setup + f"""    for i in range({count}):
        matched = {call}
        if not matched:
            return Ok(1)
    Ok(0)
"""


def scratch_source(case, count):
    """Compare the same reduction, then three ways to keep its inputs."""
    if case in ("manual-count", "scratch-count"):
        setup = "    arena = bump(4096)?\n" if case == "manual-count" else ""
        scope = "use(&arena)" if setup else "scratch(4096)?"
        drop = "    drop(arena)\n" if setup else ""
        body = f"""{setup}    n = with {scope}:
        rows = build()?
        len(rows)
{drop}    Ok(n == 4)"""
    else:
        body = {
            "retained": """    arena = bump(4096)?
    kept = with use(&arena):
        build()?
    drop(arena)""",
            "rebuilt": """    parent = current()
    arena = bump(4096)?
    kept = with use(&arena):
        rows = build()?
        mut result = parent.list_with_capacity[str](len(rows))?
        for name in &rows:
            result.append(parent.slice_text(name)?)?
        result
    drop(arena)""",
            "promoted": """    kept = with scratch(4096)?:
        rows = build()?
        promote(rows)?""",
        }[case]
        body += '\n    Ok(len(kept) == 4 and kept[3] == "a long shared name")'
    return f"""def build() -> Result[list[str], AllocError]:
    name = ("a long " + "shared name")?
    [name, name, name, name]

def trial() -> Result[bool, AllocError]:
{body}

def main() -> Result[i32, AllocError]:
    for i in range({count}):
        if not trial()?:
            return Ok(1)
    Ok(0)
"""


def run(*args, **kwargs):
    return subprocess.run(args, check=True, stdout=subprocess.PIPE, text=True, **kwargs)


def build(case, count, generate, symbols=False):
    name = CONTROLS.get(case, case)
    if case == "mixed":
        name = "shared"
    suffix = f"-{count}" if symbols else ""
    base = WORK / f"{case}{suffix}"
    path = WORK / f"{name}{suffix}.plenty"
    body = generate(case, count)
    if name != case and body != generate(name, count):
        raise RuntimeError(f"{case} and {name} must exercise the same program")
    path.write_text(body)
    driver = [PLENTY, "--compile"] if case in ("ordinary", "explicit") else [SPIKE]
    if case == "shared":
        driver.append("--shared")
    if symbols:
        driver.insert(1, "--no-strip")
    return base, [*driver, path, "-o", base]


def batches(commands, rounds):
    samples = {case: [] for case in commands}
    order = list(commands)
    for n in range(rounds + 1):
        for case in order:
            start = perf_counter_ns()
            output = run(*commands[case])
            elapsed = (perf_counter_ns() - start) / 1e6
            if output.stdout:
                raise RuntimeError(f"unexpected {case} output {output.stdout!r}")
            if n:
                samples[case].append(round(elapsed, 3))
        order = order[1:] + order[:1]
    return samples


def check_helpers(rounds, previous):
    """Unfolding f_i takes twice the work of f_(i-1). The source is linear."""
    for depth in (8, 12, 15, 16, 24):
        body = "def f0(x: i64) -> i64:\n    x\n"
        for i in range(1, depth + 1):
            body += f"\ndef f{i}(x: i64) -> i64:\n    f{i-1}(f{i-1}(x))\n"
        path = WORK / f"tree{depth}.plenty"
        path.write_text(body + f"\ndef main() -> ():\n    drop(f{depth}(1))\n")
        selected = WORK / f"selected{depth}.arena"
        scratch = WORK / f"scratch{depth}.arena"
        main = "\ndef main() -> Result[(), AllocError]:\n"
        end = f"        rows = [f{depth}(1)]?\n    Ok(())\n"
        selected.write_text(body + main + "    a = bump(4096)?\n    with use(&a):\n" + end)
        scratch.write_text(body + main + "    with scratch(4096)?:\n" + end)
        commands = {"ordinary": [PLENTY, "--check", path],
                    "experiment": [SPIKE, "--check", path],
                    "selection": [SPIKE, "--check", selected],
                    "scratch": [SPIKE, "--check", scratch]}
        if previous:
            commands["previous_selection"] = [previous, "--check", selected]
        samples = batches(commands, rounds)
        print(json.dumps({
            "depth": depth,
            "source_bytes": path.stat().st_size,
            "check_ms": samples,
            "medians": {k: median(v) for k, v in samples.items()},
        }), flush=True)


def atomic_counts(exe, *, threshold=None):
    """Match executed instructions with their sites, excluding call costs."""
    log = exe.with_suffix(".cg")
    run("valgrind", "-q", "--tool=callgrind", "--dump-instr=yes",
        "--compress-pos=no", "--compress-strings=no", f"--callgrind-out-file={log}", exe)
    insns = Counter()
    inside = call = False
    for line in log.read_text().splitlines():
        if line.startswith("ob="):
            inside = line[3:] == str(exe)
        elif line.startswith("calls="):
            call = True
        elif line.startswith("0x"):
            if inside and not call:
                address, _, count = line.split()
                insns[int(address, 16)] += int(count)
            call = False
    if not insns:
        raise RuntimeError(f"no executable samples for {exe}")

    assembly = run("objdump", "-dC", "--no-show-raw-insn", exe).stdout
    loops = run(sys.executable, ROOT / "experiments/kernels/loops.py", "-v", input=assembly)
    exe.with_suffix(".loops").write_text(loops.stdout)
    totals = Counter()
    sites = []
    hot = []
    function = ""
    for line in assembly.splitlines():
        if line.endswith(">:"):
            function = line.split(" ", 1)[1]
        if threshold is None and "lock " not in line:
            continue
        match = re.match(r"\s*([0-9a-f]+):\s+(.*)", line)
        if not match:
            continue
        address, insn = match.groups()
        if count := insns[int(address, 16)]:
            if threshold is not None and count >= threshold:
                hot.append(f"{count} {function} {line.strip()}")
            if "lock " not in insn:
                continue
            # The counter is the first field in the provider and off +32 in
            # Backing. Exclude once-per-thread and other global (%rip) sites.
            sites.append(f"{count} {function} {line.strip()}")
            if "%rip" in insn:
                continue
            if "lock decq" in insn:
                totals["releases"] += count
            if re.search(r"lock cmpxchg\s+%r\w+,\(%r\w+\)", insn):
                totals["retains"] += count
            if "allocator::access" in function and "lock cmpxchg" in insn:
                totals["locks"] += count
    exe.with_suffix(".sites").write_text("\n".join(sites) + "\n")
    if threshold is not None:
        if not hot:
            raise RuntimeError(f"no sites executed {threshold} times in {exe}")
        exe.with_suffix(".hot").write_text("\n".join(hot) + "\n")
    return totals


def profile(case, n, generate):
    exe, command = build(case, n, generate, symbols=True)
    run(*command)
    return heap_profile(exe)


def heap_profile(exe):
    stats = run("valgrind", "--error-exitcode=2", "--leak-check=full", exe, stderr=subprocess.PIPE)
    allocations, allocated = re.search(
        r"total heap usage: ([\d,]+) allocs, [\d,]+ frees, ([\d,]+) bytes",
        stats.stderr,
    ).groups()
    path = exe.with_suffix(".massif")
    run("valgrind", "-q", "--tool=massif", "--time-unit=B", "--peak-inaccuracy=0.0",
        "--max-snapshots=1000", f"--massif-out-file={path}", exe)
    peak = max(map(int, re.findall(r"^mem_heap_B=(\d+)", path.read_text(), re.MULTILINE)))
    counts = atomic_counts(exe)
    counts["heap_calls"] = int(allocations.replace(",", ""))
    counts["heap_bytes"] = int(allocated.replace(",", ""))
    return peak, counts


def slab_bytes(exe):
    """Net anonymous 64 KiB slabs for these small, single-thread kernels.

    SmallPool can retry a misaligned 64 KiB request by mapping 128 KiB and
    unmapping the excess. Keep the trace to audit the mapping attribution.
    """
    path = exe.with_suffix(".maps")
    run("strace", "-e", "trace=mmap,munmap", "-o", path, exe)
    remaining = 0
    for line in path.read_text().splitlines():
        mapped = re.match(r"mmap\(NULL, (65536|131072), .*MAP_ANONYMOUS, -1, 0\)\s+= 0x", line)
        if mapped:
            remaining += int(mapped[1])
        elif remaining and (unmapped := re.match(r"munmap\(0x[0-9a-f]+, (\d+)\)\s+= 0", line)):
            remaining -= int(unmapped[1])
    if remaining < 0 or remaining % 65536:
        raise RuntimeError(f"review unexpected mappings in {path}")
    return remaining


def cleanup_source(count, width, *, capacity=False):
    head = """def build(n: i64) -> Result[list[Box[i64]], AllocError]:
    [Box(i)? for i in range(n)]

def run(n: i64, size: i64) -> Result[i64, AllocError]:
    count = with scratch(size)?:
        rows = build(n)?
        len(rows)
    Ok(count)

"""
    if capacity:
        return head + f"""def main() -> Result[i32, IoError]:
    for size in range(0, 98305, 16):
        if run({width}, size).is_ok():
            print(size)?
            return Ok(0)
    Ok(1)
"""
    return head + f"""def main() -> Result[i32, AllocError]:
    for i in range({count}):
        if run({width}, 98304)? != {width}:
            return Ok(1)
    Ok(0)
"""


def cleanup_table(kind, width):
    rows = {
        "dict": "{i: Box([i, i]?)? for i in range(n)}?",
        "set": "{(i, label) for i in range(n)}?",
    }[kind]
    label = 'label = ("a long " + "temporary label")?\n        ' if kind == "set" else ""
    return f"""def run(n: i64) -> Result[i64, AllocError]:
    count = with scratch(1048576)?:
        {label}rows = {rows}
        len(rows)
    Ok(count)

def main() -> Result[i32, AllocError]:
    if run({width})? != {width}:
        return Ok(1)
    Ok(0)
"""


def cleanup_profile(name, driver, kind, width):
    """Count calls that resume row destruction, independent of inlining in the caller."""
    source = WORK / f"{kind}.arena"
    source.write_text(cleanup_source(1, width) if kind == "list" else cleanup_table(kind, width))
    exe = WORK / f"{name}-{kind}-{width}"
    run(driver[0], "--no-strip", *driver[1:], source, "-o", exe)
    counts = release_counts(exe)
    for function in ("release_collection_content", "release_next"):
        if (counts[function] == 0) != (name == "bulk"):
            raise RuntimeError(f"unexpected destruction for {name} {kind} of {width}: {counts}")
    return counts


def release_counts(exe, *, threshold=None):
    run("valgrind", "-q", "--error-exitcode=2", "--leak-check=full", exe)
    atomic_counts(exe, threshold=threshold)
    releases = Counter()
    callee = ""
    for line in exe.with_suffix(".cg").read_text().splitlines():
        if line.startswith("cfn="):
            callee = line[4:].split("::")[-1]
        elif line.startswith("calls="):
            releases[callee] += int(line.split()[0].split("=")[1])
    return {f: releases[f] for f in ("release_collection_content", "release_next", "plenty_release")}


def measure_cleanup(cpu, n, rounds, previous):
    drivers = {"retained-ranges": [SPIKE, "--retain-scratch"], "bulk": [SPIKE]}
    if previous:
        drivers = {"previous": [previous.resolve()], **drivers}
    source = WORK / "boxes.arena"
    source.write_text(cleanup_source(n, 512))
    builds = {name: [*driver, source, "-o", WORK / name] for name, driver in drivers.items()}
    for command in builds.values():
        run(*command)
    runs = {name: ["taskset", "-c", str(cpu), WORK / name] for name in drivers}
    times = batches(runs, rounds)
    for name, driver in drivers.items():
        profiles = {
            kind: {width: cleanup_profile(name, driver, kind, width) for width in (1, 512)}
            for kind in ("list", "dict", "set")
        }
        source.write_text(cleanup_source(1, 512, capacity=True))
        probe = WORK / f"{name}-capacity"
        run(*driver, source, "-o", probe)
        result = {
            "case": name, "cpu": cpu, "n": n, "width": 512, "run_ms": times[name],
            "median_run_ms": median(times[name]), "perf": perf_counts(runs[name]),
            "calls_per_scope": profiles, "first_capacity_step_16": int(run(probe).stdout),
        }
        print(json.dumps(result), flush=True)


def perf_counts(command):
    stats = run("perf", "stat", "-x", ",", "-e", "cycles:u,instructions:u",
                *command, stderr=subprocess.PIPE)
    return {parts[2]: int(parts[0]) for line in stats.stderr.splitlines()
            if len(parts := line.split(",")) > 2 and parts[2] in ("cycles:u", "instructions:u")}


def measure(cpu, n, rounds, trace_slabs, cases, generate):
    programs = {case: build(case, n, generate) for case in cases}
    builds = batches({k: cmd for k, (_, cmd) in programs.items()}, rounds)
    # Pin only execution. Keep the compiler's normal parallelism.
    runs = {k: ["taskset", "-c", str(cpu), p] for k, (p, _) in programs.items()}
    times = batches(runs, rounds)
    for experiment, control in CONTROLS.items():
        if control not in programs:
            continue
        binary, _ = programs[control]
        alternate, _ = programs[experiment]
        if binary.read_bytes() != alternate.read_bytes():
            raise RuntimeError(f"compare the generated control executables {binary} and {alternate}")
    for case, (exe, _) in programs.items():
        counters = perf_counts(runs[case])
        peak, before = profile(case, 100, generate)
        second, after = profile(case, 200, generate)
        # A slope removes fixed initialization effects, e.g. one provider
        # registration. Preserve zero and negative differences for inspection.
        rates = {k: (after[k] - before[k]) / 100 for k in sorted(before.keys() | after.keys())}
        result = {
            "case": case, "cpu": cpu, "n": n, "compile_ms": builds[case], "run_ms": times[case],
            "median_compile_ms": median(builds[case]), "median_run_ms": median(times[case]),
            "perf": counters, "executable_bytes": exe.stat().st_size,
            "text_bytes": int(run("size", exe).stdout.splitlines()[1].split()[0]),
            "peak_heap_bytes": [peak, second], "per_iteration": rates,
        }
        if trace_slabs:
            result["slab_bytes"] = slab_bytes(WORK / f"{case}-200")
        print(json.dumps(result), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rounds", type=int, default=24)
    parser.add_argument("--iterations", type=int, help="default 4000 cleanup batches, 20000 reports, 50000 scratch blocks or 500000 lists")
    parser.add_argument("--cpu", type=int, default=min(os.sched_getaffinity(0)))
    parser.add_argument("--trace-slabs", action="store_true", help="use strace to measure retained mmap slabs")
    parser.add_argument("--previous", type=Path, help="include a previous scoped_alloc driver as a control")
    workload = parser.add_mutually_exclusive_group()
    workload.add_argument("--check-helpers", action="store_true", help="measure repeated helper checks only")
    workload.add_argument("--cleanup", action="store_true", help="compare element destruction with bulk release")
    workload.add_argument("--scratch", action="store_true", help="compare reduction, retention and deep copies")
    workload.add_argument("--report", action="store_true", help="parse a URL, rank keys and encode JSON")
    args = parser.parse_args()
    if args.previous and not (args.check_helpers or args.cleanup):
        parser.error("--previous requires --check-helpers or --cleanup")
    if args.iterations is None:
        args.iterations = 4_000 if args.cleanup else 20_000 if args.report else 50_000 if args.scratch else 500_000
    if args.rounds < 1 or args.iterations < 1 or platform.machine() != "x86_64":
        parser.error("requires positive rounds and iterations on Linux x86-64")
    os.environ.update(PLENTY_CACHE="off", LC_ALL="C")
    if args.cleanup:
        WORK = WORK / "cleanup"
    elif args.report:
        WORK = WORK / "report"
    elif args.scratch:
        WORK = WORK / "scratch"
    WORK.mkdir(parents=True, exist_ok=True)
    if args.check_helpers:
        check_helpers(args.rounds, args.previous)
    elif args.cleanup:
        measure_cleanup(args.cpu, args.iterations, args.rounds, args.previous)
    elif args.scratch:
        measure(args.cpu, args.iterations, args.rounds, args.trace_slabs, SCRATCH_CASES, scratch_source)
    elif args.report:
        measure(args.cpu, args.iterations, args.rounds, args.trace_slabs, REPORT_CASES, report_source)
    else:
        measure(args.cpu, args.iterations, args.rounds, args.trace_slabs, CASES, source)
