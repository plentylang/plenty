"""Measure fixed CPU work on Linux pinned actor stages, with and without an idle pool."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import statistics
import subprocess
import time

from hosted_matrix import ROOT, cpu_list, cpu_plan, quota, quota_cores


def trial(binary, workers, cores, budget, attached):
    env = dict(os.environ, WORKERS=str(workers), BUDGET=str(budget), ATTACH=str(int(attached)))
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    start = time.monotonic_ns()
    run = subprocess.run(["taskset", "-c", cpu_list(cores), str(binary)], env=env,
                         text=True, stdout=subprocess.PIPE, timeout=70, check=True)
    wall_ns = time.monotonic_ns() - start
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    stage_ns, completed = map(int, run.stdout.split())
    if not 0 < stage_ns <= wall_ns or completed != 32:
        raise RuntimeError(f"unexpected fixed-work result: {stage_ns=} {wall_ns=} {completed=}")
    cpu_s = after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime
    return dict(workers=workers, cpus=cores, budget=budget, attached=attached,
                completed=completed, stage_ns=stage_ns, process_wall_ns=wall_ns,
                process_cpu_s=cpu_s, process_cpu_per_wall=cpu_s / (wall_ns / 1e9))


def summarize(rows):
    summaries = []
    for budget in (1024, 64):
        baselines = {}
        for workers in (1, 2, 4):
            modes = {}
            paired_ns = {}
            for attached in (False, True):
                times = [r for r in rows if (r["budget"], r["workers"], r["attached"]) ==
                         (budget, workers, attached)]
                paired_ns[attached] = {r["repetition"]: r["stage_ns"] for r in times}
                median_ns = statistics.median(paired_ns[attached].values())
                if workers == 1:
                    baselines[attached] = median_ns
                modes[attached] = dict(median_ms=median_ns / 1e6,
                                       speedup=baselines[attached] / median_ns,
                                       median_process_cores=statistics.median(r["process_cpu_per_wall"] for r in times))
            change = 100 * (modes[True]["median_ms"] / modes[False]["median_ms"] - 1)
            pair_changes = [100 * (t / paired_ns[False][rep] - 1) for rep, t in paired_ns[True].items()]
            summaries.append(dict(budget=budget, workers=workers, attached=modes[True],
                                  unattached=modes[False], attachment_change_pct=change,
                                  paired_change_range_pct=[min(pair_changes), max(pair_changes)]))
    return summaries


def run(binary, output, repeats):
    binary = binary.resolve(strict=True)
    output.mkdir(parents=True, exist_ok=False)
    topology = Path("/sys/devices/system/cpu")
    siblings = {cpu: (topology / f"cpu{cpu}/topology/thread_siblings_list").read_text().strip()
                for cpu in os.sched_getaffinity(0)}
    cores, _ = cpu_plan(siblings, 4)
    limits = quota()
    cap = quota_cores(limits)
    if not limits or "unknown" in limits or (cap is not None and cap < 4):
        raise RuntimeError(f"four cores of visible CPU quota required, got {limits}")
    meta = dict(revision=subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
                machine=platform.machine(), platform=platform.platform(), page_bytes=os.sysconf("SC_PAGE_SIZE"),
                selected_cpus=cores, thread_siblings=siblings, cpu_max=limits, quota_cores=cap,
                binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest(), actors=32,
                steps_per_actor=8000000, repeats=repeats, warmups=2)
    (output / "environment.json").write_text(json.dumps(meta, indent=2) + "\n")
    measured = []
    with (output / "trials.jsonl").open("w") as records:
        for rep in range(-2, repeats):
            counts = (1, 2, 4) if rep % 2 == 0 else (4, 2, 1)
            for workers in counts:
                for budget in (1024, 64):
                    for attached in ((False, True) if rep % 2 == 0 else (True, False)):
                        row = trial(binary, workers, cores[:workers], budget, attached)
                        row.update(repetition=rep, warmup=rep < 0)
                        print(json.dumps(row), file=records, flush=True)
                        if rep >= 0:
                            measured.append(row)
    result = summarize(measured)
    (output / "summary.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--repeats", type=int, default=8, help="even number of measured pairs per cell")
    args = parser.parse_args()
    if args.repeats < 2 or args.repeats % 2:
        parser.error("--repeats must be a positive even count")
    run(args.binary, args.output, args.repeats)
