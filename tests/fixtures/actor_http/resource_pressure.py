"""Run repeated in-process HTTP actor stages on Linux. Compile resource_pressure.plenty first."""

import argparse
import asyncio
from collections import Counter
import json
import os
from pathlib import Path
import socket
import ssl
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "examples"))
from actor_http_workers import request
from http_server_bench import TLS_FIXTURES, cpu_seconds, status_fields, tls_env


class LatencyHistogram:
    """Up to 32 buckets per doubling, with quantiles reported as upper bounds."""

    def __init__(self):
        self.buckets = Counter()
        self.count = 0

    def add(self, ns):
        # Keep small integer values exact. At larger values, discard all but
        # six high bits. A signed 64-bit duration needs fewer than 2,048 bins.
        if not 0 <= ns < 1 << 63:
            raise ValueError(f"invalid latency: {ns}")
        shift = max(0, ns.bit_length() - 6)
        upper = (((ns >> shift) + 1) << shift) - 1
        self.buckets[upper] += 1
        self.count += 1

    def summary(self):
        result = {"count": self.count}
        seen = 0
        for upper, n in sorted(self.buckets.items()):
            seen += n
            for percentile in (50, 99):
                key = f"p{percentile}_ms"
                if key not in result and 100 * seen >= percentile * self.count:
                    result[key] = upper / 1e6
        return result


def host_pressure():
    """Global Linux pressure counters annotate stalls during a qualification run."""
    snapshot = {}
    for name in ("cpu", "io", "memory"):
        path = Path("/proc/pressure") / name
        if path.exists():
            snapshot[name] = path.read_text().splitlines()
    memory = Path("/proc/meminfo").read_text().splitlines()
    snapshot["memory_kib"] = {line.split(":")[0]: int(line.split()[1]) for line in memory
                              if line.startswith(("MemAvailable:", "SwapFree:"))}
    snapshot["load_1m"] = float(Path("/proc/loadavg").read_text().split()[0])
    return snapshot


def resources(pid):
    fields = status_fields(pid)
    return dict(fds=len(list(Path(f"/proc/{pid}/fd").iterdir())),
                threads=int(fields["Threads"]), rss_kib=int(fields["VmRSS"].split()[0]))


def remaining_tasks(task_dir, baseline_ids):
    ids = {int(entry.name) for entry in task_dir.iterdir()}
    if not baseline_ids <= ids:
        raise RuntimeError(f"baseline task disappeared: {baseline_ids - ids}")
    exiting = {}
    vanished = set()
    for tid in ids - baseline_ids:
        try:
            # The comm field in parentheses can contain spaces and closing parentheses.
            fields = (task_dir / str(tid) / "stat").read_text().rsplit(")", 1)[1].split()
        except (FileNotFoundError, ProcessLookupError):
            vanished.add(tid)
            continue
        flags = int(fields[6])  # Linux proc(5) task stat field 9.
        if not flags & 0x4:  # Linux include/linux/sched.h: PF_EXITING.
            raise RuntimeError(f"live task after drain: tid={tid} state={fields[0]} flags={flags:#x}")
        exiting[tid] = dict(state=fields[0], flags=hex(flags))
    return exiting, vanished


async def drained_resources(pid, baseline, baseline_ids):
    task_dir = Path(f"/proc/{pid}/task")
    started = time.monotonic()
    first = current = resources(pid)
    exiting = {}
    vanished = set()
    unlisted = 0
    while True:
        if current["fds"] != baseline["fds"] or current["threads"] < baseline["threads"]:
            raise RuntimeError(f"unreleased resources: {current} from {baseline}")
        tasks, lost = remaining_tasks(task_dir, baseline_ids)
        exiting.update(tasks)
        vanished.update(lost)
        extra = current["threads"] - baseline["threads"]
        # A TID may already have disappeared between status and readdir.
        unlisted = max(unlisted, extra - len(tasks) - len(lost))
        if not extra and not tasks:
            return current, dict(first=first, exiting=exiting, vanished=sorted(vanished),
                                 unlisted=unlisted, elapsed_ms=(time.monotonic() - started) * 1000)
        if time.monotonic() - started >= 1:
            raise RuntimeError(f"exiting tasks persisted after drain: {current}, exiting={exiting}, "
                               f"vanished={vanished}, unlisted={unlisted}")
        # A successful pthread_join can precede procfs removing the exiting task.
        await asyncio.sleep(.005)
        current = resources(pid)


async def close(writer):
    writer.close()
    try:
        await writer.wait_closed()
    except (ConnectionResetError, BrokenPipeError):
        pass


async def response(reader):
    head = (await reader.readuntil(b"\r\n\r\n")).split(b"\r\n")
    status = int(head[0].split()[1])
    fields = dict(line.lower().split(b":", 1) for line in head[1:] if line)
    return status, await reader.readexactly(int(fields[b"content-length"]))


async def exercise(port, tls, seconds, pid, keepalive, progress_seconds, mode):
    tls_args = dict(ssl=tls, server_hostname="localhost") if tls else {}

    async def connect():
        return await asyncio.open_connection("127.0.0.1", port, **tls_args)

    counts = Counter()
    peak = resources(pid)

    # Every successful response proves this slot was admitted before probing overflow.
    gates = []
    try:
        for _ in range(12):
            reader, writer = await connect()
            gates.append(writer)
            await request(reader, writer, "fast")
            counts["fast"] += 1
        for field, value in resources(pid).items():
            peak[field] = max(peak[field], value)
        for _ in range(3):
            reader, writer = await asyncio.open_connection("127.0.0.1", port)
            try:
                if await reader.read(1):
                    raise RuntimeError("saturated stage sent unexpected data")
                counts["refused"] += 1
            finally:
                await close(writer)
    finally:
        await asyncio.gather(*(close(w) for w in gates))
    # Acquire enough fresh slots for the mixed workload after retiring the
    # saturated stage's clients. Count each transient refusal against the
    # admission report. Never retry a malformed or incorrect HTTP response.
    async def verified_connection(counter):
        async with asyncio.timeout(5):
            while True:
                writer = None
                try:
                    reader, writer = await connect()
                    await request(reader, writer, "fast")
                except (ConnectionResetError, BrokenPipeError, ssl.SSLEOFError, asyncio.IncompleteReadError):
                    if writer:
                        await close(writer)
                    counts["retirement_refusal"] += 1
                    await asyncio.sleep(.01)
                    continue
                counts[counter] += 1
                return reader, writer

    streams = []
    try:
        for _ in range(8):
            streams.append(await verified_connection("admitted_after_pressure"))
    except BaseException:
        await asyncio.gather(*(close(w) for _, w in streams))
        raise
    for _, writer in streams[6:]:
        await close(writer)

    samples = {"fast": LatencyHistogram(), "cpu": LatencyHistogram()}
    started = time.monotonic()
    stop_at = started + seconds

    async def client(index):
        reader, writer = streams[index]
        remaining = keepalive
        try:
            while time.monotonic() < stop_at:
                if remaining == 0:
                    await close(writer)
                    reader, writer = await verified_connection("turnover_probe")
                    remaining = keepalive
                name = "cpu" if index % 8 == 0 else "fast"
                before = time.monotonic_ns()
                await request(reader, writer, name)
                samples[name].add(time.monotonic_ns() - before)
                counts[name] += 1
                index += 1
                remaining -= 1
        finally:
            await close(writer)

    async def faults():
        while time.monotonic() < stop_at:
            reader, writer = await connect()
            try:
                writer.write(b"GET /oom HTTP/1.1\r\nHost: localhost\r\n\r\n")
                if await response(reader) != (503, b"actor heap limit"):
                    raise RuntimeError("actor heap refusal was not handled")
                counts["oom"] += 1
                await request(reader, writer, "fast")
                counts["recovered"] += 1
                writer.write(b"GET /trap HTTP/1.1\r\nHost: localhost\r\n\r\n")
                if await reader.read(1):
                    raise RuntimeError("trapping actor returned a response")
                counts["trap"] += 1
            finally:
                await close(writer)
            reader, writer = await connect()
            try:
                writer.write(b"GET /fast HTTP/1.1\r\nHost: localhost\r\n")
                if (await response(reader))[0] != 408:
                    raise RuntimeError("partial request did not time out")
                counts["stalled"] += 1
            finally:
                await close(writer)
            reader, writer = await connect()
            try:
                writer.write(b"GET / HTTP/1.1\r\nBroken Header\r\n\r\n")
                if (await response(reader))[0] != 400:
                    raise RuntimeError("malformed request was not refused")
                counts["malformed"] += 1
            finally:
                await close(writer)

    async def slow_reader():
        # A small receive window and a body larger than Linux's send-buffer
        # ceiling force the established sender into TCP zero-window probing.
        sock = socket.socket()
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 8192)
        sock.setblocking(False)
        try:
            await asyncio.get_running_loop().sock_connect(sock, ("127.0.0.1", port))
            peer_port = sock.getsockname()[1]
            reader, writer = await asyncio.open_connection(sock=sock, limit=4096, **tls_args)
        except BaseException:
            sock.close()
            raise
        try:
            writer.write(b"GET /slow HTTP/1.1\r\nHost: localhost\r\n\r\n")
            await writer.drain()
            for _ in range(150):
                entries = Path("/proc/net/tcp").read_text().splitlines()[1:]
                for entry in entries:
                    fields = entry.split()
                    local, remote = (int(field.split(":")[1], 16) for field in fields[1:3])
                    if (local, remote) == (port, peer_port) and fields[5].startswith("04:"):
                        if int(fields[4].split(":")[0], 16) > 0:
                            break
                else:
                    await asyncio.sleep(.02)
                    continue
                break
            else:
                raise RuntimeError("sender never entered zero-window probing")
            # Establish another client after the slow socket is confirmed blocked.
            other, healthy = await connect()
            try:
                await request(other, healthy, "fast")
                counts["during_write_stall"] += 1
            finally:
                await close(healthy)
            code, body = await response(reader)
            if code != 200 or body != b"x" * 6291456:
                raise RuntimeError("resumed slow response differs")
            counts["slow"] += 1
        finally:
            await close(writer)

    async def slow_readers():
        next_start = started
        while next_start < stop_at:
            await asyncio.sleep(max(0, next_start - time.monotonic()))
            await slow_reader()
            next_start += 30

    rss_windows = []

    async def monitor():
        next_progress = started + progress_seconds
        while time.monotonic() < stop_at:
            current = resources(pid)
            for field, value in current.items():
                peak[field] = max(peak[field], value)
            window = int((time.monotonic() - started) // 5) * 5
            rss = current["rss_kib"]
            if not rss_windows or rss_windows[-1]["start_s"] != window:
                rss_windows.append(dict(start_s=window, first=rss, peak=rss, last=rss))
            else:
                rss_windows[-1]["peak"] = max(rss_windows[-1]["peak"], rss)
                rss_windows[-1]["last"] = rss
            now = time.monotonic()
            if progress_seconds and now >= next_progress:
                print("progress", json.dumps(dict(mode=mode, elapsed_s=int(now - started),
                    counts=counts, server=current, peak=peak, driver=resources(os.getpid()), host=host_pressure(),
                    latency_ms={k: v.summary() for k, v in samples.items()})), file=sys.stderr, flush=True)
                next_progress += progress_seconds
            await asyncio.sleep(.1)

    before_cpu = cpu_seconds(pid)
    await asyncio.gather(*(client(i) for i in range(6)), faults(), slow_readers(), monitor())
    cpu = cpu_seconds(pid) - before_cpu
    if not counts["trap"] or not counts["slow"] or not all(v.count for v in samples.values()):
        raise RuntimeError(f"incomplete fault or healthy workload: {counts}")
    reader, writer = await connect()
    try:
        writer.write(b"GET /stop HTTP/1.1\r\nHost: localhost\r\n\r\n")
        if await response(reader) != (200, b"stopping"):
            raise RuntimeError("shutdown failed")
        counts["stop"] += 1
    finally:
        await close(writer)
    return counts, {k: v.summary() for k, v in samples.items()}, peak, cpu, rss_windows


async def run(args):
    env = dict(os.environ, WORKERS=str(args.workers), **tls_env())
    child = await asyncio.create_subprocess_exec(str(args.executable.resolve()), env=env,
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE)
    try:
        if await asyncio.wait_for(child.stdout.readline(), 10) != b"ready\n":
            raise RuntimeError("server did not start")
        if args.server_cpus:
            os.sched_setaffinity(child.pid, {int(cpu) for cpu in args.server_cpus.split(",")})
        baseline = resources(child.pid)
        baseline_ids = {int(entry.name) for entry in Path(f"/proc/{child.pid}/task").iterdir()}
        if len(baseline_ids) != baseline["threads"]:
            raise RuntimeError("unstable initial task count")
        tls = ssl.create_default_context(cafile=TLS_FIXTURES / "ca.pem")
        for epoch in range(args.rounds):
            for mode in args.modes:
                async with asyncio.timeout(args.seconds + 25):
                    child.stdin.write((mode + "\n").encode())
                    line = (await child.stdout.readline()).split()
                    if len(line) != 2 or line[0] != b"port":
                        raise RuntimeError(f"missing listener: {line}")
                    counts, latency, peak, cpu, rss_windows = await exercise(int(line[1]),
                        tls if mode in ("https", "tls-events") else None, args.seconds, child.pid,
                        args.keepalive_requests, args.progress_seconds, mode)
                    report = (await child.stdout.readline()).decode().strip()
                    refused = counts["refused"] + counts["retirement_refusal"]
                    completed = sum(counts.values()) - counts["trap"] - refused
                    expected = f'report {completed} {refused} {counts["malformed"]} True 0 0 0 0'
                    if report != expected:
                        raise RuntimeError(f"{mode}: expected {expected}, got {report}, clients {counts}")
                    end, observation = await drained_resources(child.pid, baseline, baseline_ids)
                    print(json.dumps(dict(epoch=epoch, mode=mode, workers=args.workers,
                        seconds=args.seconds, keepalive_requests=args.keepalive_requests,
                        counts=counts, report=report, latency_ms=latency,
                        cpu_seconds=cpu, baseline=baseline, peak=peak, after=end,
                        post_drain=observation,
                        rss_windows_kib=rss_windows)), flush=True)
        child.stdin.close()
        if await asyncio.wait_for(child.wait(), 10):
            raise RuntimeError("server exited unsuccessfully")
    except BaseException as error:
        print("stage_failure", json.dumps(dict(error=repr(error), child_pid=child.pid,
              returncode_before_cleanup=child.returncode, host=host_pressure())),
              file=sys.stderr, flush=True)
        raise
    finally:
        killed = False
        if child.returncode is None:
            try:
                child.kill()
                killed = True
            except ProcessLookupError:
                pass
            await child.wait()
        print("server_exit", json.dumps(dict(pid=child.pid, returncode=child.returncode,
              killed_by_driver=killed)), file=sys.stderr, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--server-cpus", help="comma-separated physical CPU numbers for the server")
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--modes", nargs="+", choices=("http", "https", "events", "tls-events"),
                        default=("http", "https", "events", "tls-events"))
    parser.add_argument("--keepalive-requests", type=int, default=999998,
                        help="rotate each healthy client after this many measured requests")
    parser.add_argument("--progress-seconds", type=int, default=0,
                        help="emit interim process metrics and counters to stderr (0 disables)")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--seconds", type=int, default=15)
    options = parser.parse_args()
    if min(options.workers, options.rounds, options.seconds) < 1:
        parser.error("workers, rounds and seconds must be positive")
    if not 1 <= options.keepalive_requests < 999999 or options.progress_seconds < 0:
        parser.error("keepalive requests must be 1..999998 and progress interval nonnegative")
    asyncio.run(run(options))
