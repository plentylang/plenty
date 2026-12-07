"""Measure the optimized qualification server compiled by the ignored Rust test."""

import json
import os
from pathlib import Path
import statistics
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "examples"))
from http_server_bench import Server, cpu_seconds, run_ab, status_fields


def worker_cpu_seconds(pid):
    # The stage pool owns every thread other than the controller.
    tasks = Path(f"/proc/{pid}/task")
    ticks = 0
    for task in tasks.iterdir():
        if int(task.name) != pid:
            stat = (task / "stat").read_text().rsplit(")", 1)[1].split()
            ticks += int(stat[11]) + int(stat[12])
    return ticks / os.sysconf("SC_CLK_TCK")


def measure(executable, workers, scratch, requests, server_cpus, client_cpus):
    with Server(executable, {"WORKERS": str(workers)}, False, cpus=server_cpus) as server:
        if not server.get("/cpu").endswith(b"verified"):
            raise ValueError("the handler returned an incorrect checksum")
        pid = server.process.pid
        load = os.getloadavg()
        cpu_start = cpu_seconds(pid)
        workers_start = worker_cpu_seconds(pid)
        start = time.monotonic()
        result = run_ab(server.port, False, "/cpu", True, 8, requests, 0, scratch, cpus=client_cpus)
        elapsed = time.monotonic() - start
        worker_cpu = worker_cpu_seconds(pid) - workers_start
        cpu = cpu_seconds(pid) - cpu_start
        fields = status_fields(pid)
        if result["failed"] or result["non_2xx"] or result["missing"]:
            raise ValueError(f"incomplete workload: {result}")
        report = server.stop()
        # The checksum probe and the final /stop are also served requests.
        if report != f"requests {requests + 2} rejected 0 errors 0 drained True":
            raise ValueError(f"unexpected final report: {report}")
        return dict(workers=workers, cpu_seconds=cpu, worker_cpu_seconds=worker_cpu, elapsed=elapsed, load=load,
                    peak_rss=fields["VmHWM"], peak_vm=fields["VmPeak"], threads=fields["Threads"], report=report, **result)


def main(executable):
    server_cpus = os.getenv("SERVER_CPUS", "0,2")
    client_cpus = os.getenv("CLIENT_CPUS", "8,10")
    requests = 4096
    print(f"server CPUs {server_cpus}, client CPUs {client_cpus}, requests per run {requests}")
    samples = {1: [], 2: []}
    with tempfile.TemporaryDirectory() as scratch:
        for order in [(1, 2), (2, 1)] * 2:
            for workers in order:
                row = measure(executable, workers, Path(scratch), requests, server_cpus, client_cpus)
                print(json.dumps(row), flush=True)
                samples[workers].append(row["rps"])
    for workers, rates in samples.items():
        print(f"{workers} worker(s): median {statistics.median(rates):.1f} req/s "
              f"(range {min(rates):.1f}–{max(rates):.1f})")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
