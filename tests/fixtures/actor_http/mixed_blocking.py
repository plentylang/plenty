"""Measure pinned event HTTP and blocking-file or numeric HTTP completions together on Linux."""
import argparse
import asyncio
import errno
from functools import partial
import hashlib
import json
import os
from collections import Counter
from contextlib import asynccontextmanager
from pathlib import Path
import platform
import socket
import ssl
import struct
import sys
import tempfile
import time

from hosted_matrix import cpu_plan, quota
from resource_pressure import (LatencyHistogram, close, cpu_seconds, drained_resources,
                               host_pressure, resources, response)
from http_server_bench import TLS_FIXTURES, tls_env

# These are acceptance limits for this loopback fixture. The four CPU-heavy
# clients must also independently make progress in every full sample window.
P99_MS = {"fast": 50, "cpu": 100, "file": 100, "fetch": 100, "delivery": 50}
WINDOW_SECONDS = 30
PAYLOAD = b"ordinary file qualification\n"


FETCH_BODY = b"controlled numeric upstream\n"
LARGE_BODY = b"x" * (256 * 1024)


class NumericOrigin:
    """Track every accepted route and signal when a request really reaches the stalled origin."""

    def __init__(self):
        self.counts = Counter()
        self.stalled = asyncio.Event()
        self.errors = []

    async def serve(self, reader, writer):
        path = None
        try:
            head = await reader.readuntil(b"\r\n\r\n")
            method, path, _version = head.split(b"\r\n", 1)[0].split()
            if method != b"GET" or path not in (b"/fetch", b"/large", b"/stall"):
                raise ValueError(f"unexpected origin request {head!r}")
            self.counts[path] += 1
            if path == b"/stall":
                self.stalled.set()
                await reader.read()
                return
            body = LARGE_BODY if path == b"/large" else FETCH_BODY
            writer.write(f"HTTP/1.1 200 OK\r\nContent-Length: {len(body)}\r\nConnection: close\r\n\r\n".encode() + body)
            await writer.drain()
        except (BrokenPipeError, ConnectionResetError) as exc:
            # Budget refusal and deadlines can reset these two peers.
            if path not in (b"/large", b"/stall"):
                self.errors.append(repr(exc))
        except Exception as exc:
            self.errors.append(repr(exc))
        finally:
            await close(writer)


@asynccontextmanager
async def numeric_origin(enabled):
    if not enabled:
        yield None, None
        return
    origin = NumericOrigin()
    async with await asyncio.start_server(origin.serve, "127.0.0.1", 0) as server:
        yield origin, server.sockets[0].getsockname()[1]


async def numeric_controls(connect, origin):
    before = origin.counts.copy()
    origin.stalled.clear()
    retries = 0

    async def recovered():
        nonlocal retries
        while True:
            reply = await ask(connect, "fetch")
            if reply != (503, b"busy"):
                verify_worker(reply, "fetch")
                return
            retries += 1
            await asyncio.sleep(.005)

    async with asyncio.TaskGroup() as group:
        stalled = group.create_task(ask(connect, "stall"))
        await origin.stalled.wait()
        if await ask(connect, "fetch") != (503, b"busy") or await ask(connect, "fast") != (200, b"healthy"):
            raise RuntimeError("stalled numeric GET failed to isolate healthy traffic")
    if stalled.result() != (504, b"timed out"):
        raise RuntimeError(f"numeric deadline outcome {stalled.result()!r}")
    await recovered()
    if await ask(connect, "large") != (507, b"worker budget"):
        raise RuntimeError("large numeric response did not exhaust the worker budget")
    await recovered()
    if origin.counts - before != Counter({b"/stall": 1, b"/large": 1, b"/fetch": 2}):
        raise RuntimeError(f"unexpected numeric control traffic {origin.counts - before}")
    return retries


async def send(writer, name):
    writer.write(f"GET /{name} HTTP/1.1\r\nHost: localhost\r\n\r\n".encode())
    await writer.drain()


async def ask(connect, name):
    reader, writer = await connect()
    try:
        await send(writer, name)
        return await response(reader)
    finally:
        await close(writer)


def verify_worker(reply, name):
    payload = FETCH_BODY if name == "fetch" else PAYLOAD
    status, body = reply
    if status != 200 or body[:-16] != payload:
        raise RuntimeError(f"{name} reply {reply!r}")
    done, received = struct.unpack("<QQ", body[-16:])
    if done == 0 or received < done:
        raise RuntimeError(f"invalid worker and actor ticks: {done}, {received}")
    return received - done


async def hold(connect, fifo):
    reader, writer = await connect()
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


async def controls(connect, fifo):
    # Opening the FIFO writer proves the pool's one worker has entered the read.
    reader, writer, fd = await hold(connect, fifo)
    try:
        if await ask(connect, "file") != (503, b"busy") or await ask(connect, "fast") != (200, b"healthy"):
            raise RuntimeError("saturated pool did not isolate fast requests")
        writer.get_extra_info("socket").setsockopt(socket.SOL_SOCKET, socket.SO_LINGER,
                                                   struct.pack("ii", 1, 0))
        writer.transport.abort()
    finally:
        release(fd)
        await close(writer)
    busy = 0
    while True:
        reply = await ask(connect, "file")
        if reply != (503, b"busy"):
            verify_worker(reply, "file")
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


async def measure(connect, pid, seconds, progress, worker_route, origin, requests_per_lane=None):
    latency = {name: LatencyHistogram() for name in ("fast", "cpu", worker_route, "delivery")}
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
    fault_rounds = 0
    fault_retries = 0

    async def client(index, name):
        nonlocal fault_rounds, fault_retries
        next_fault = started + min(5, seconds / 3)

        def finished():
            if requests_per_lane is None:
                return time.monotonic() >= stop_at
            return lanes[index] >= requests_per_lane

        while not finished():
            reader, writer = await connect()
            try:
                for _ in range(8192):
                    if origin and name == worker_route and time.monotonic() >= next_fault:
                        # Keep the five healthy lanes running. Only the single
                        # worker lane pauses its regular requests during faults.
                        async with asyncio.timeout(10):
                            fault_retries += await numeric_controls(connect, origin)
                        fault_rounds += 1
                        next_fault = time.monotonic() + 30
                    if requests_per_lane is not None:
                        due = started + lanes[index] * seconds / requests_per_lane
                        await asyncio.sleep(max(0, due - time.monotonic()))
                    before = time.monotonic_ns()
                    async with asyncio.timeout(10):
                        await send(writer, name)
                        reply = await response(reader)
                    sample(name, time.monotonic_ns() - before)
                    lanes[index] += 1
                    window_lanes[index] += 1
                    if name == worker_route:
                        sample("delivery", verify_worker(reply, worker_route))
                    elif reply != (200, b"healthy" if name == "fast" else b"verified"):
                        raise RuntimeError(f"{name} reply {reply}")
                    if finished():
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

    # One blocking client keeps the single native lane busy without intentional
    # refusals. Four CPU clients and one fast client remain independently runnable.
    async with asyncio.TaskGroup() as group:
        for index, name in enumerate((worker_route, "fast", "cpu", "cpu", "cpu", "cpu")):
            group.create_task(client(index, name))
        group.create_task(monitor())
    elapsed = time.monotonic() - started
    if any(not hist.count for hist in latency.values()):
        raise RuntimeError("missing workload samples")
    check_window(latency, lanes, worst_p99)
    if origin and not fault_rounds:
        raise RuntimeError("no mixed-load fault and recovery round")
    count = sum(latency[k].count for k in (worker_route, "fast", "cpu"))
    pacing = {} if requests_per_lane is None else dict(requests_per_lane=requests_per_lane,
                                                       scheduled_seconds=seconds)
    return dict(**pacing, elapsed_s=elapsed, requests=count, requests_s=count/elapsed,
                server_cpu_s=cpu_seconds(pid)-cpu_start, peak=peak,
                timed_fault_rounds=fault_rounds, timed_fault_busy_retries=fault_retries,
                client_counts=lanes, worst_window_p99_ms=worst_p99, latency={k: v.summary() for k, v in latency.items()})


async def run_row(binary, directory, workers, servers, clients, args, origin, origin_port):
    env = dict(os.environ, WORKERS=str(workers))
    env.pop("ORIGIN_PORT", None)
    env.pop("MIXED_TLS", None)
    tls_args = {}
    if args.tls:
        env.update(MIXED_TLS="1", **tls_env())
        tls_args = dict(ssl=ssl.create_default_context(cafile=TLS_FIXTURES / "ca.pem"),
                        server_hostname="localhost")
    if origin:
        env["ORIGIN_PORT"] = str(origin_port)
    route = "fetch" if origin else "file"
    child = await asyncio.create_subprocess_exec(str(binary), cwd=directory,
        env=env, stdin=asyncio.subprocess.PIPE,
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
            connect = partial(asyncio.open_connection, "127.0.0.1", port, **tls_args)

            retries = await numeric_controls(connect, origin) if origin else await controls(connect, fifo)
        host_before = host_pressure()
        async with asyncio.timeout(args.seconds + 15):
            result = await measure(connect, child.pid, args.seconds, args.progress, route, origin, args.requests_per_lane)
        async with asyncio.timeout(15):
            if origin:
                retries += await numeric_controls(connect, origin)
                if await ask(connect, "stop") != (200, b"stopping"):
                    raise RuntimeError("shutdown request failed")
                rounds = result["timed_fault_rounds"] + 2
                retries += result["timed_fault_busy_retries"]
                counts = origin.counts
                if (counts[b"/fetch"] != result["latency"]["fetch"]["count"] + 2 * rounds
                        or counts[b"/stall"] != rounds or counts[b"/large"] != rounds or origin.errors):
                    raise RuntimeError(f"origin accounting {counts}, errors {origin.errors}")
            else:
                retries += await controls(connect, fifo)
                reader, writer, fd = await hold(connect, fifo)
                try:
                    if await ask(connect, "stop") != (200, b"stopping"):
                        raise RuntimeError("shutdown request failed")
                finally:
                    release(fd)
                try:
                    verify_worker(await response(reader), "file")
                finally:
                    await close(writer)
            report = (await child.stdout.readline()).decode().split()
            if len(report) != 5 or report[0] != "report" or report[2:] != ["0", "0", "True"]:
                raise RuntimeError(f"stage did not drain cleanly: {report}")
            # File controls race a peer reset. Each numeric round instead
            # completes six requests, plus any observed capacity retries.
            verified = result["requests"] + (6 * rounds + 1 if origin else 8) + retries
            if not verified <= int(report[1]) <= verified + (0 if origin else 2):
                raise RuntimeError(f"stage request accounting: {report[1]}, verified {verified}")
            heaps = await child.stdout.readline(), await child.stdout.readline()
            if heaps != (b"heaps 0\n", b"heap_bytes 0 0 0\n"):
                raise RuntimeError(f"actor resources remained: {heaps}")
            drained, teardown = await drained_resources(child.pid, baseline, tids)
            child.stdin.close()
            if await child.wait():
                raise RuntimeError("server exited unsuccessfully")
        extra = ({"origin_counts": {k.decode(): v for k, v in origin.counts.items()}}
                 if origin else {"after_disconnect_busy": retries})
        return dict(workers=workers, server_cpus=servers, client_cpus=clients,
                    machine=platform.machine(), kernel=platform.release(), cpu_quota=quota(),
                    page_size=os.sysconf("SC_PAGE_SIZE"), binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),
                    baseline=baseline, drained=drained, teardown=teardown, stage_requests=int(report[1]),
                    transport="https" if args.tls else "http", blocking_mode=route, control_busy_retries=retries,
                    **extra, host_before=host_before, host_after=host_pressure(), **result)
    finally:
        if child.returncode is None:
            child.kill()
            await child.wait()


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--tls", action="store_true", help="verify TLS on all client-to-actor connections")
    parser.add_argument("--numeric", action="store_true", help="use a controlled numeric HTTP origin")
    parser.add_argument("--workers", type=int, nargs="+", choices=(1, 2, 4))
    parser.add_argument("--seconds", type=int, default=30)
    parser.add_argument("--requests-per-lane", type=int, help="evenly schedule this many requests on each of the six lanes during the measurement")
    parser.add_argument("--progress", type=int, default=60)
    parser.add_argument("--server-cpus")
    parser.add_argument("--client-cpus")
    args = parser.parse_args()
    if args.seconds <= 0 or args.progress <= 0:
        parser.error("seconds and progress must be positive")
    if args.requests_per_lane is not None and args.requests_per_lane < 1:
        parser.error("requests per lane must be positive")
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
        if not args.numeric:
            (directory / "worker.txt").write_bytes(PAYLOAD)
            os.mkfifo(directory / "gate.fifo")
        os.sched_setaffinity(0, clients)
        for workers in workers_to_run:
            async with numeric_origin(args.numeric) as (origin, origin_port):
                row = await run_row(binary, directory, workers, servers[:workers], clients, args, origin, origin_port)
                print(json.dumps(row), flush=True)


if __name__ == "__main__":
    asyncio.run(main())
