"""Measure public serial and pinned-worker actor HTTP on Linux. See actor-http-worker-scaling.md."""
import argparse
import asyncio
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import ssl
import statistics
import time

from http_server_bench import TLS_FIXTURES, Server, cpu_seconds, status_fields

CLIENTS = 8
CASES = ("cpu", "mixed")
WORKERS = (0, 1, 2, 4)
REQUEST = {
    path: f"GET /{path} HTTP/1.1\r\nHost: localhost\r\n\r\n".encode() for path in ("cpu", "fast")
}
BODY = {"cpu": b"verified", "fast": b"fast"}


async def request(reader, writer, path):
    writer.write(REQUEST[path])
    await writer.drain()
    headers = (await reader.readuntil(b"\r\n\r\n")).split(b"\r\n")
    status = headers[0].split()
    if len(status) < 2 or status[1] != b"200":
        raise RuntimeError(f"unexpected response to /{path}: {headers[0]!r}")
    fields = dict(line.lower().split(b":", 1) for line in headers[1:] if line)
    length = int(fields[b"content-length"])
    if length != len(BODY[path]) or await reader.readexactly(length) != BODY[path]:
        raise RuntimeError(f"incorrect /{path} response body")


def worker_ticks(pid):
    ticks = {}
    for task in Path(f"/proc/{pid}/task").iterdir():
        if int(task.name) != pid:
            fields = (task / "stat").read_text().rsplit(")", 1)[1].split()
            ticks[task.name] = int(fields[11]) + int(fields[12])
    return ticks


def latency_ms(samples):
    ordered = sorted(samples)
    return {
        "count": len(ordered),
        "p50_ms": statistics.median(ordered) / 1e6,
        "p99_ms": ordered[math.ceil(0.99 * len(ordered)) - 1] / 1e6,
    }


def busy_ticks(cpus):
    total = 0
    for line in Path("/proc/stat").read_text().splitlines():
        name, *values = line.split()
        if name.startswith("cpu") and name[3:].isdigit() and int(name[3:]) in cpus:
            # Exclude idle and iowait. Guest ticks are included in user/nice.
            total += sum(int(values[index]) for index in (0, 1, 2, 5, 6, 7))
    return total


async def load(server, workload, count):
    pid = server.process.pid
    streams = []
    samples = {"fast": [], "cpu": []}

    async def drive(index):
        reader, writer = streams[index]
        for sequence in range(count // CLIENTS):
            path = "cpu" if workload == "cpu" or (sequence + index) % 8 == 0 else "fast"
            start = time.perf_counter_ns()
            await request(reader, writer, path)
            samples[path].append(time.perf_counter_ns() - start)

    try:
        # Keep the same eight connections open between warmup and the timed interval.
        tls_args = {}
        if server.tls:
            tls_args = dict(ssl=ssl.create_default_context(cafile=TLS_FIXTURES / "ca.pem"),
                            server_hostname="localhost")
        for _ in range(CLIENTS):
            reader, writer = await asyncio.open_connection("127.0.0.1", server.port, **tls_args)
            streams.append((reader, writer))
            await request(reader, writer, "cpu")
        descriptors = len(list(Path(f"/proc/{pid}/fd").iterdir()))
        server_cpus = os.sched_getaffinity(pid)
        active_start = busy_ticks(server_cpus)
        worker_start = worker_ticks(pid)
        cpu_start = cpu_seconds(pid)
        client_start = time.process_time()
        start = time.perf_counter()
        await asyncio.gather(*(drive(index) for index in range(CLIENTS)))
        elapsed = time.perf_counter() - start
        client_cpu = time.process_time() - client_start
        cpu = cpu_seconds(pid) - cpu_start
        worker_end = worker_ticks(pid)
        busy = (busy_ticks(server_cpus) - active_start) / os.sysconf("SC_CLK_TCK")
        if worker_start.keys() != worker_end.keys():
            raise RuntimeError("thread population changed during measured requests")
        worker_cpu = [(value - worker_start[key]) / os.sysconf("SC_CLK_TCK")
                      for key, value in worker_end.items()]
        status = status_fields(pid)
        all_samples = samples["cpu"] + samples["fast"]
        expected_slow = count if workload == "cpu" else count // 8
        if len(all_samples) != count or len(samples["cpu"]) != expected_slow:
            raise RuntimeError(f"incorrect request mix for {workload}")
        return dict(elapsed_s=elapsed, rps=len(all_samples) / elapsed, cpu_s=cpu, client_cpu_s=client_cpu,
                    server_cpus_busy_s=busy, load=os.getloadavg(),
                    worker_cpu_s=sorted(worker_cpu, reverse=True), threads=int(status["Threads"]),
                    open_fds=descriptors, peak_rss_kib=int(status["VmHWM"].split()[0]),
                    peak_virtual_kib=int(status["VmPeak"].split()[0]), latency=latency_ms(all_samples),
                    by_path={path: latency_ms(times) for path, times in samples.items() if times})
    finally:
        for _, writer in streams:
            writer.close()
        await asyncio.gather(*(writer.wait_closed() for _, writer in streams))


def measure(executable, affinity, workers, workload, count, tls=False):
    env = {"WORKERS": str(workers), "ACTOR_BENCH_TLS": "1" if tls else "0"}
    with Server(executable, env, tls, cpus=affinity) as server:
        row = asyncio.run(asyncio.wait_for(load(server, workload, count), timeout=120))
        # One warmup request per connection plus the /stop response.
        report = server.stop()
        expected = f"requests {count + CLIENTS + 1} rejected 0 errors 0"
        if workers:
            expected += " drained True"
        if report != expected:
            raise RuntimeError(f"{workers} workers, {workload}: {report!r}, expected {expected!r}")
        return dict(workers=workers, workload=workload, report=report, **row)


def quota():
    # cgroup v2 may set quota on any ancestor of this process.
    entry = next((line for line in Path("/proc/self/cgroup").read_text().splitlines() if line.startswith("0::")), None)
    if entry is None:
        return {"unknown": "process has no cgroup v2 entry"}
    root = Path("/sys/fs/cgroup")
    directory = root / entry[3:].lstrip("/")
    if not directory.is_dir():
        return {"unknown": f"cannot resolve cgroup {directory} on the visible mount"}
    limits = {}
    while directory != root:
        path = directory / "cpu.max"
        if path.exists():
            limits[str(directory.relative_to(root))] = path.read_text().strip()
        directory = directory.parent
    if (root / "cpu.max").exists():
        limits["/"] = (root / "cpu.max").read_text().strip()
    return limits


def cpuset(text):
    return {int(cpu) for cpu in text.split(",")}


def summarize(path):
    records = [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    headers = [record for record in records if "system" in record]
    rows = [record for record in records if "workload" in record]
    if not headers or not rows:
        raise ValueError("no measurements")
    if len({header.get("tls", False) for header in headers}) != 1:
        raise ValueError("incompatible measurements: TLS")
    for key in ("executable_sha256", "client_cpus", "server_cpus", "clients", "requests"):
        if any(header[key] != headers[0][key] for header in headers):
            raise ValueError(f"incompatible measurements: {key}")
    summaries = []
    for case in CASES:
        for workers in sorted({row["workers"] for row in rows}):
            group = [row for row in rows if row["workload"] == case and row["workers"] == workers]
            if len(group) != sum(header["repeats"] for header in headers):
                raise ValueError(f"{case}, {workers} workers: incomplete results")
            summaries.append((case, workers or "serial", group))
    median = statistics.median
    print("| Workload | Workers | Requests/s, median (range) | Wall s | p50 ms | p99 ms | Fast p99 ms |")
    print("|---|---|---:|---:|---:|---:|---:|")
    for case, mode, group in summaries:
        rates = [row["rps"] for row in group]
        values = [case, mode, f"{median(rates):,.0f} ({min(rates):,.0f}–{max(rates):,.0f})",
                  f"{median(row['elapsed_s'] for row in group):.2f}",
                  *(f"{median(row['latency'][key] for row in group):.2f}" for key in ("p50_ms", "p99_ms")),
                  f"{median(row['by_path']['fast']['p99_ms'] for row in group):.2f}" if case == "mixed" else "—"]
        print("| " + " | ".join(map(str, values)) + " |")
    print("\n| Workload | Workers | Server CPU/wall | Worker CPU/wall | Client CPU/wall | Peak RSS MiB | Peak VA GiB |")
    print("|---|---|---:|---:|---:|---:|---:|")
    for case, mode, group in summaries:
        values = [case, mode, f"{median(row['cpu_s'] / row['elapsed_s'] for row in group):.2f}",
                  f"{median(sum(row['worker_cpu_s']) / row['elapsed_s'] for row in group):.2f}" if mode != "serial" else "—",
                  f"{median(row['client_cpu_s'] / row['elapsed_s'] for row in group):.2f}",
                  f"{max(row['peak_rss_kib'] for row in group) / 1024:.1f}",
                  f"{max(row['peak_virtual_kib'] for row in group) / 1024**2:.2f}"]
        print("| " + " | ".join(map(str, values)) + " |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, help="server executable, or JSON lines for --summarize")
    parser.add_argument("--tls", action="store_true", help="use certificate-verified HTTPS")
    parser.add_argument("--summarize", action="store_true")
    parser.add_argument("--server-cpus", default="0,2,4,6", help="comma-separated logical CPUs")
    parser.add_argument("--client-cpus", default="8,10,12,14", help="comma-separated logical CPUs")
    parser.add_argument("--repeats", type=int, default=4)
    parser.add_argument("--requests", type=int, default=4096, help="timed requests per workload")
    parser.add_argument("--workers", type=int, nargs="+", default=WORKERS, choices=WORKERS)
    args = parser.parse_args()
    if args.summarize:
        summarize(args.path)
        return
    if len(set(args.workers)) != len(args.workers):
        parser.error("specify each worker count once")
    if args.repeats < 1 or args.requests < 64 or args.requests % 64 or args.requests // CLIENTS + 1 > 10000:
        parser.error("use positive repeats and a multiple of 64 requests within the keep-alive limit")
    clients, servers = cpuset(args.client_cpus), cpuset(args.server_cpus)
    available = os.sched_getaffinity(0)
    if clients & servers or not (clients | servers) <= available:
        parser.error("client and server CPUs must be disjoint subsets of the current affinity")
    os.sched_setaffinity(0, clients)
    cpu_model = next((line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                      if line.startswith("model name")), platform.machine())
    binary = hashlib.sha256(args.path.read_bytes()).hexdigest()
    print(json.dumps(dict(system=platform.platform(), cpu_model=cpu_model, executable_sha256=binary,
                          started=datetime.now(timezone.utc).isoformat(), affinity=sorted(available), server_cpus=sorted(servers),
                          client_cpus=sorted(clients), cpu_max=quota(), load=os.getloadavg(), clients=CLIENTS,
                          requests=args.requests, repeats=args.repeats, tls=args.tls, capacity=16, admission_heap_bytes=1048576,
                          child_heap_bytes=4194304, checkpoint_budget=1024, keep_alive_limit=10000)), flush=True)
    # Rotate which scheduler runs first and alternate which workload runs first.
    for index in range(args.repeats):
        start = index % len(args.workers)
        ordering = args.workers[start:] + args.workers[:start]
        for workers in ordering:
            for case in (CASES if index % 2 == 0 else reversed(CASES)):
                row = measure(args.path.resolve(), args.server_cpus, workers, case, args.requests, args.tls)
                print(json.dumps(dict(repetition=index + 1, **row)), flush=True)


if __name__ == "__main__":
    main()
