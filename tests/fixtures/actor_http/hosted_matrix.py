"""Short Linux mixed-pressure and CPU scaling run for native ARM qualification."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "examples"))
from actor_http_workers import CLIENTS, measure, quota


def cpu_plan(siblings, maximum=None):
    # The guest's topology can expose multiple available threads of one core.
    # Choose one representative, even when its lowest-numbered sibling is masked.
    groups = {}
    for cpu, group in sorted(siblings.items()):
        groups.setdefault(group, cpu)
    cores = list(groups.values())
    requested = 4 if maximum is None else maximum
    if maximum is not None and len(cores) < maximum:
        raise ValueError(f"{maximum} server cores requested, only {len(cores)} available")
    workers = max(n for n in (1, 2, 4) if n <= min(requested, len(cores)))
    servers = cores[:workers]
    clients = cores[workers:workers + 4] or [servers[-1]]
    return servers, clients


def quota_cores(limits):
    # A cgroup v2 child can inherit a tighter limit from any visible ancestor.
    if not limits or "unknown" in limits:
        return None
    caps = []
    for value in limits.values():
        budget, period = value.split()
        if budget != "max":
            caps.append(int(budget) / int(period))
    return min(caps) if caps else None


def cpu_list(ids):
    return ",".join(map(str, ids))


def run(args):
    topology = Path("/sys/devices/system/cpu")
    siblings = {cpu: (topology / f"cpu{cpu}/topology/thread_siblings_list").read_text().strip()
                for cpu in os.sched_getaffinity(0)}
    servers, clients = cpu_plan(siblings, args.max_workers)
    counts = [n for n in (1, 2, 4) if n <= len(servers)]
    # Require a fresh directory so a failed run cannot inherit a prior success.
    args.output.mkdir(parents=True, exist_ok=False)
    limits = quota()
    cap = quota_cores(limits)
    incomplete = []
    if len(servers) < 4:
        incomplete.append(f"only {len(servers)} server cores selected")
    if not limits or "unknown" in limits:
        incomplete.append("effective cgroup CPU quota is unknown")
    if cap is not None and cap < 4:
        incomplete.append(f"visible CPU quota limits the job to {cap:g} cores")
    status = "incomplete-four-core" if incomplete else "four-core-matrix"
    metadata = dict(revision=subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
                    system=platform.platform(), machine=platform.machine(), page_bytes=os.sysconf("SC_PAGE_SIZE"),
                    affinity=sorted(siblings), thread_siblings=siblings, cpu_max=limits, quota_cores=cap,
                    servers=servers, clients=clients, requested_max_workers=args.max_workers or 4,
                    actual_max_workers=len(servers), status=status, reasons=incomplete,
                    worker_counts=counts, pressure_seconds=args.seconds,
                    scaling_requests=args.requests, scaling_clients=CLIENTS, scaling_repeats=args.repeats,
                    binary_sha256={str(path.name): hashlib.sha256(path.read_bytes()).hexdigest()
                                   for path in (args.pressure, args.scaling)})
    (args.output / "environment.json").write_text(json.dumps(metadata, indent=2) + "\n")
    if incomplete:
        warning = "::warning::" if os.environ.get("GITHUB_ACTIONS") == "true" else ""
        print(warning + "Incomplete four-core qualification: " + "; ".join(incomplete), flush=True)
    for workers in counts:
        # The pressure driver starts and drains all four modes in one process.
        # Its client starts on the client set; the server sets its affinity before admission.
        path = args.output / f"pressure-{workers}.jsonl"
        with path.open("w") as records:
            subprocess.run(["taskset", "-c", cpu_list(clients), sys.executable, "-B",
                            str(Path(__file__).with_name("resource_pressure.py")), str(args.pressure),
                            "--server-cpus", cpu_list(servers[:workers]), "--workers", str(workers),
                            "--rounds", "1", "--seconds", str(args.seconds)], stdout=records, check=True)

        reported = [json.loads(line) for line in path.read_text().splitlines()]
        expected = [(workers, mode) for mode in ("http", "https", "events", "tls-events")]
        if [(row["workers"], row["mode"]) for row in reported] != expected:
            raise RuntimeError(f"incomplete pressure matrix for {workers} workers")

    os.sched_setaffinity(0, clients)
    trials = {n: [] for n in counts}
    with (args.output / "scaling.jsonl").open("w") as records:
        for index in range(args.repeats):
            # Reverse alternate passes to balance warmup and drift.
            order = counts if index % 2 == 0 else reversed(counts)
            for workers in order:
                cpus = servers[:workers]
                row = measure(args.scaling.resolve(), cpu_list(cpus), workers, "cpu", args.requests)
                row.update(repetition=index + 1, server_cpus=cpus, client_cpus=clients,
                           shared_cpus=sorted(set(cpus) & set(clients)),
                           worker_cpu_per_wall=sum(row["worker_cpu_s"]) / row["elapsed_s"])
                print(json.dumps(row), file=records, flush=True)
                trials[workers].append(row)
    medians = {n: statistics.median(row["rps"] for row in rows) for n, rows in trials.items()}
    summary = {n: dict(median_rps=rate, speedup=rate / medians[1],
                       min_rps=min(row["rps"] for row in trials[n]), max_rps=max(row["rps"] for row in trials[n]),
                       median_worker_cpu_per_wall=statistics.median(row["worker_cpu_per_wall"] for row in trials[n]),
                       shared_client_cpu=bool(set(servers[:n]) & set(clients))) for n, rate in medians.items()}
    report = dict(status=status, reasons=incomplete, trials=summary)
    (args.output / "scaling-summary.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pressure", type=Path)
    parser.add_argument("scaling", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--max-workers", type=int, choices=(1, 2, 4), help="require exactly this maximum rather than detecting available capacity")
    parser.add_argument("--seconds", type=int, default=15)
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--requests", type=int, default=8192)
    args = parser.parse_args()
    if args.seconds < 1 or args.repeats < 1 or not 1 <= args.requests // CLIENTS < 10000 or args.requests % CLIENTS:
        parser.error("use positive durations and repeats and equal per-connection counts below the keep-alive limit")
    run(args)
