"""Measure pinned event HTTP and actual blocking-file completions together on Linux."""
import argparse
import asyncio
import errno
import hashlib
import json
import os
from pathlib import Path
import platform
import socket
import struct
import sys
import tempfile
import time

from hosted_matrix import cpu_plan, quota
from resource_pressure import (LatencyHistogram, close, cpu_seconds, drained_resources,
                               host_pressure, resources, response)

# These are acceptance limits for this loopback fixture. The four CPU-heavy
# clients must also independently make progress in every full sample window.
P99_MS = {"fast": 50, "cpu": 100, "file": 100, "delivery": 50}
WINDOW_SECONDS = 30
PAYLOAD = b"ordinary file qualification\n"


async def send(writer, name):
    writer.write(f"GET /{name} HTTP/1.1\r\nHost: localhost\r\n\r\n".encode())
    await writer.drain()


async def ask(port, name):
    reader, writer = await asyncio.open_connection("127.0.0.1", port)
    try:
        await send(writer, name)
        return await response(reader)
    finally:
        await close(writer)


def verify_file(reply):
    status, body = reply
    if status != 200 or body[:-16] != PAYLOAD:
        raise RuntimeError(f"file reply {reply!r}")
    done, received = struct.unpack("<QQ", body[-16:])
    if done == 0 or received < done:
        raise RuntimeError(f"invalid worker and actor ticks: {done}, {received}")
    return received - done


async def hold(port, fifo):
    reader, writer = await asyncio.open_connection("127.0.0.1", port)
    try:
        await send(writer, "gate")
        while True:
            try:
                fd = os.open(fifo, os.O_WRONLY | os.O_NONBLOCK)
                return reader, writer, fd
            except OSError as exc:
                if exc.errno != errno.ENXIO:
                    raise
                await asyncio.sleep(.005)
    except BaseException:
        await close(writer)
        raise


def release(fd):
    try:
        if os.write(fd, PAYLOAD) != len(PAYLOAD):
            raise RuntimeError("short FIFO write")
    finally:
        os.close(fd)


async def controls(port, fifo):
    # Opening the FIFO writer proves the pool's one worker has entered the read.
    reader, writer, fd = await hold(port, fifo)
    try:
        if await ask(port, "file") != (503, b"busy") or await ask(port, "fast") != (200, b"healthy"):
            raise RuntimeError("saturated pool did not isolate fast requests")
        writer.get_extra_info("socket").setsockopt(socket.SOL_SOCKET, socket.SO_LINGER,
                                                   struct.pack("ii", 1, 0))
        writer.transport.abort()
    finally:
        release(fd)
        await close(writer)
    busy = 0
    while True:
        reply = await ask(port, "file")
        if reply != (503, b"busy"):
            verify_file(reply)
            return busy
        busy += 1
        await asyncio.sleep(.005)


def check_window(histograms, lane_counts, worst_p99):
    if not all(lane_counts):
        raise RuntimeError(f"client stalled: {lane_counts}")
    for name, hist in histograms.items():
        value = hist.summary()["p99_ms"]
        if value > P99_MS[name]:
            raise RuntimeError(f"{name} p99 {value:.3f} ms exceeds {P99_MS[name]} ms")
        worst_p99[name] = max(worst_p99[name], value)


async def measure(port, pid, seconds, progress):
    latency = {name: LatencyHistogram() for name in ("fast", "cpu", "file", "delivery")}
    window = {name: LatencyHistogram() for name in latency}
    lanes = [0] * 6
    window_lanes = [0] * 6
    worst_p99 = {name: 0.0 for name in latency}

    def sample(name, ns):
        latency[name].add(ns)
        window[name].add(ns)

    peak = resources(pid)
    started = time.monotonic()
    stop_at = started + seconds
    cpu_start = cpu_seconds(pid)

    async def client(index, name):
        while time.monotonic() < stop_at:
            reader, writer = await asyncio.open_connection("127.0.0.1", port)
            try:
                for _ in range(8192):
                    before = time.monotonic_ns()
                    async with asyncio.timeout(10):
                        await send(writer, name)
                        reply = await response(reader)
                    sample(name, time.monotonic_ns() - before)
                    lanes[index] += 1
                    window_lanes[index] += 1
                    if name == "file":
                        sample("delivery", verify_file(reply))
                    elif reply != (200, b"healthy" if name == "fast" else b"verified"):
                        raise RuntimeError(f"{name} reply {reply}")
                    if time.monotonic() >= stop_at:
                        break
            finally:
                await close(writer)

    async def monitor():
        next_log = started + progress
        next_window = started + WINDOW_SECONDS
        while True:
            current = resources(pid)
            for key, value in current.items():
                peak[key] = max(peak[key], value)
            now = time.monotonic()
            if now >= next_window:
                check_window(window, window_lanes, worst_p99)
                for name in window:
                    window[name] = LatencyHistogram()
                window_lanes[:] = [0] * len(lanes)
                next_window = now + WINDOW_SECONDS
            if now >= next_log:
                print(json.dumps(dict(elapsed_s=round(now-started), resources=current,
                                      requests={k: v.count for k, v in latency.items()})),
                      file=sys.stderr, flush=True)
                next_log += progress
            if now >= stop_at:
                return
            await asyncio.sleep(min(.25, stop_at - now))

    # One file client keeps the single native lane busy without intentional
    # refusals. Four CPU clients and one fast client remain independently runnable.
    async with asyncio.TaskGroup() as group:
        for index, name in enumerate(("file", "fast", "cpu", "cpu", "cpu", "cpu")):
            group.create_task(client(index, name))
        group.create_task(monitor())
    elapsed = time.monotonic() - started
    if any(not hist.count for hist in latency.values()):
        raise RuntimeError("missing workload samples")
    check_window(latency, lanes, worst_p99)
    count = sum(latency[k].count for k in ("file", "fast", "cpu"))
    return dict(elapsed_s=elapsed, requests=count, requests_s=count/elapsed,
                server_cpu_s=cpu_seconds(pid)-cpu_start, peak=peak,
                client_counts=lanes, worst_window_p99_ms=worst_p99, latency={k: v.summary() for k, v in latency.items()})


async def run_row(binary, directory, workers, servers, clients, args):
    child = await asyncio.create_subprocess_exec(str(binary), cwd=directory,
        env=dict(os.environ, WORKERS=str(workers)), stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE)
    fifo = directory / "gate.fifo"
    try:
        async with asyncio.timeout(15):
            if await child.stdout.readline() != b"baseline\n":
                raise RuntimeError("missing server baseline")
            os.sched_setaffinity(child.pid, servers)
            baseline = resources(child.pid)
            tids = {int(p.name) for p in Path(f"/proc/{child.pid}/task").iterdir()}
            child.stdin.write(b"start\n")
            port = int(await child.stdout.readline())
            retries = await controls(port, fifo)
        host_before = host_pressure()
        async with asyncio.timeout(args.seconds + 15):
            result = await measure(port, child.pid, args.seconds, args.progress)
        async with asyncio.timeout(15):
            retries += await controls(port, fifo)
            reader, writer, fd = await hold(port, fifo)
            try:
                if await ask(port, "stop") != (200, b"stopping"):
                    raise RuntimeError("shutdown request failed")
            finally:
                release(fd)
            try:
                verify_file(await response(reader))
            finally:
                await close(writer)
            report = (await child.stdout.readline()).decode().split()
            if len(report) != 5 or report[0] != "report" or report[2:] != ["0", "0", "True"]:
                raise RuntimeError(f"stage did not drain cleanly: {report}")
            # Two controls complete three requests each, then shutdown and its held
            # job complete. A reset may race the server finishing its response.
            verified = result["requests"] + 8 + retries
            if not verified <= int(report[1]) <= verified + 2:
                raise RuntimeError(f"stage request accounting: {report[1]}, verified {verified}")
            heaps = await child.stdout.readline(), await child.stdout.readline()
            if heaps != (b"heaps 0\n", b"heap_bytes 0 0 0\n"):
                raise RuntimeError(f"actor resources remained: {heaps}")
            drained, teardown = await drained_resources(child.pid, baseline, tids)
            child.stdin.close()
            if await child.wait():
                raise RuntimeError("server exited unsuccessfully")
        return dict(workers=workers, server_cpus=servers, client_cpus=clients,
                    machine=platform.machine(), kernel=platform.release(), cpu_quota=quota(),
                    page_size=os.sysconf("SC_PAGE_SIZE"), binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
                    baseline=baseline, drained=drained, teardown=teardown, stage_requests=int(report[1]),
                    after_disconnect_busy=retries, host_before=host_before, host_after=host_pressure(), **result)
    finally:
        if child.returncode is None:
            child.kill()
            await child.wait()


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--workers", type=int, nargs="+", choices=(1, 2, 4))
    parser.add_argument("--seconds", type=int, default=30)
    parser.add_argument("--progress", type=int, default=60)
    parser.add_argument("--server-cpus")
    parser.add_argument("--client-cpus")
    args = parser.parse_args()
    if args.seconds <= 0 or args.progress <= 0:
        parser.error("seconds and progress must be positive")
    affinity = os.sched_getaffinity(0)
    topology = Path("/sys/devices/system/cpu")
    groups = {c: (topology / f"cpu{c}/topology/thread_siblings_list").read_text().strip() for c in affinity}
    servers, clients = cpu_plan(groups, max(args.workers) if args.workers else None)
    workers_to_run = args.workers or [n for n in (1, 2, 4) if n <= len(servers)]
    if args.server_cpus:
        servers = list(map(int, args.server_cpus.split(",")))
    if args.client_cpus:
        clients = list(map(int, args.client_cpus.split(",")))
    if (len(servers) < max(workers_to_run) or len(set(servers)) != len(servers)
            or not set(servers + clients) <= affinity
            or len({groups[c] for c in servers}) != len(servers)):
        parser.error("requested CPU sets must be available")
    binary = args.binary.resolve()
    with tempfile.TemporaryDirectory() as name:
        directory = Path(name)
        (directory / "worker.txt").write_bytes(PAYLOAD)
        os.mkfifo(directory / "gate.fifo")
        os.sched_setaffinity(0, clients)
        for workers in workers_to_run:
            row = await run_row(binary, directory, workers, servers[:workers], clients, args)
            print(json.dumps(row), flush=True)


if __name__ == "__main__":
    asyncio.run(main())
