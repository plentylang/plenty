"""One scope around N list lifetimes. Linux x86-64, optimized builds only."""
import argparse
import json
import os
import subprocess
from statistics import median

import bench

WORK = bench.WORK / "one-region"
# Round up from the measured 512-box first fits to whole 4 KiB pages.
KIB = {"ordinary": 0, "bump": 76, "retained": 52, "bulk": 36, "equal": 52, "fixed": 36}


def source(case, count):
    batched = case.startswith(("batch-", "reuse-"))
    batch = int(case.split("-")[1]) if batched else count
    size = 1024 * KIB.get(case, KIB["bulk"]) * (4000 if case == "fixed" else batch)
    if case.endswith("-spare"):
        # Reserve for a burst of 100 lists, with only 16 in each actual batch.
        size = 1024 * KIB["bulk"] * 100
    if case.startswith("reuse-"):
        assert count % batch == 0
        scope = f"""    with scratch_space({size})?:
        for batch in range({count // batch}):
            with scratch()?:
                work()?
    marks = (std.time.monotonic_now(), std.time.monotonic_now())"""
    elif batched:
        assert count % batch == 0
        # There is no single inner interval across scopes. Keep the same
        # output shape for sampling and publish only total time and RSS.
        scope = f"""    for batch in range({count // batch}):
        with scratch({size})?:
            work()?
    marks = (std.time.monotonic_now(), std.time.monotonic_now())"""
    elif case == "ordinary":
        scope = "    marks = work()?"
    elif case == "bump":
        scope = f"""    arena = bump({size})?
    marks = with use(&arena):
        work()?
    drop(arena)"""
    else:
        scope = f"""    marks = with scratch({size})?:
        work()?"""
    return f"""import std.time

def build(n: i64) -> Result[list[Box[i64]], AllocError]:
    [Box(i)? for i in range(n)]

def work() -> Result[(std.time.Instant, std.time.Instant), AllocError]:
    ready = std.time.monotonic_now()
    for j in range({batch}):
        rows = build(512)?
        if len(rows) != 512:
            return Err(AllocError.CapacityOverflow)
    Ok((ready, std.time.monotonic_now()))

def main() -> Result[(), IoError | AllocError]:
    start = std.time.monotonic_now()
{scope}
    end = std.time.monotonic_now()
    ready, inside = marks
    total = end.saturating_duration_since(&start).as_nanoseconds()
    setup = ready.saturating_duration_since(&start).as_nanoseconds()
    body = inside.saturating_duration_since(&ready).as_nanoseconds()
    finish = end.saturating_duration_since(&inside).as_nanoseconds()
    print(total, setup, body, finish)?
    Ok(())
"""


def compile_case(case, count, *, symbols=False):
    path = WORK / f"{case}-{count}.plenty"
    path.write_text(source(case, count))
    exe = path.with_suffix("")
    command = [bench.PLENTY, "--compile"] if case == "ordinary" else [bench.SPIKE]
    if symbols:
        command.insert(1, "--no-strip")
    if case == "retained":
        command.append("--retain-scratch")
    bench.run(*command, path, "-o", exe)
    return exe


def sample(exe, cpu):
    result = bench.run("/usr/bin/time", "-f", "%M", "taskset", "-c", str(cpu), exe,
                       stderr=subprocess.PIPE)
    total, setup, body, finish = map(int, result.stdout.split())
    if total != setup + body + finish:
        raise RuntimeError(f"inconsistent clock samples for {exe}")
    return total, setup, body, finish, int(result.stderr)


def measure(count, cpu, rounds, reuse=False):
    cases = list(KIB)
    if reuse:
        cases = ["ordinary", "bulk"]
        for batch in (1, 16, 100, 1000):
            cases.extend((f"batch-{batch}", f"reuse-{batch}"))
        cases.extend(("batch-16-spare", "reuse-16-spare"))
    elif count == 4000:
        cases.remove("fixed")  # Same reservation as bulk at this count.
        cases.extend(("batch-1", "batch-2", "batch-4", "batch-16", "batch-100"))
    programs = {case: compile_case(case, count) for case in cases}
    samples = {case: [] for case in cases}
    for iteration in range(rounds + 1):
        for case in cases:
            row = sample(programs[case], cpu)
            if iteration:
                samples[case].append(row)
        cases = cases[1:] + cases[:1]
    for case, rows in samples.items():
        fields = ("total_ns", "setup_ns", "loop_ns", "exit_ns", "peak_kib")
        if case.startswith(("batch-", "reuse-")):
            fields = ("total_ns", None, None, None, "peak_kib")
        record = {"case": case, "lists": count, "cpu": cpu}
        for index, name in enumerate(fields):
            if name:
                values = [row[index] for row in rows]
                record[name] = values
                record["median_" + name] = median(values)
        print(json.dumps(record), flush=True)


def profile():
    for count in (1, 8):
        for case in ("ordinary", "bump", "retained", "bulk"):
            counts = bench.release_counts(compile_case(case, count, symbols=True))
            for name in ("release_collection_content", "release_next"):
                if (counts[name] == 0) != (case == "bulk"):
                    raise RuntimeError(f"unexpected destruction for {case} x {count}: {counts}")
            print(json.dumps({"case": case, "lists": count, **counts}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rounds", type=int, default=24)
    parser.add_argument("--cpu", type=int, default=4)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--profile", action="store_true", help="count release calls with Callgrind")
    mode.add_argument("--reuse", action="store_true", help="compare fresh and reusable batches")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("rounds must be positive")
    os.environ.update(PLENTY_CACHE="off", LC_ALL="C")
    WORK.mkdir(exist_ok=True, parents=True)
    if args.profile:
        profile()
    elif args.reuse:
        measure(4000, args.cpu, args.rounds, reuse=True)
    else:
        for count in (1, 100, 1000, 4000):
            measure(count, args.cpu, args.rounds)
