"""Measure equal-work and equal-rate HTTPS on two disjoint x86-64 CPU placements."""
import argparse
import asyncio
import hashlib
import json
import math
import multiprocessing
import os
import platform
import ssl
import time
from pathlib import Path

from resource_pressure import TLS_FIXTURES, close, cpu_seconds, host_pressure, response, status_fields
from http_server_bench import Server

ROUTES = {"/": b"hello, world\n", "/16k": b"x" * 16384, "/echo": b"p" * 1024}
LANES = 16


async def client_group(pipe, port, path, cpu, group, per_lane, rate):
    os.sched_setaffinity(0, {cpu})
    tls = ssl.create_default_context(cafile=TLS_FIXTURES / "ca.pem")
    tls.minimum_version = tls.maximum_version = ssl.TLSVersion.TLSv1_3
    expected = ROUTES[path]
    if path == "/echo":
        request = b"POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1024\r\n\r\n" + expected
    else:
        request = f"GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n".encode()

    async def exchange(reader, writer):
        writer.write(request)
        await writer.drain()
        if await response(reader) != (200, expected):
            raise ValueError(f"incorrect {path} response")

    async def warm():
        reader, writer = await asyncio.open_connection("127.0.0.1", port, ssl=tls, server_hostname="localhost")
        await exchange(reader, writer)
        return reader, writer

    streams = await asyncio.gather(*(warm() for _ in range(4)))
    pipe.send("ready")
    start = pipe.recv()

    async def drive(lane, reader, writer):
        service, scheduled = [], []
        await asyncio.sleep(max(0, (start - time.monotonic_ns()) / 1e9))
        for i in range(per_lane):
            if rate:
                due = start + (i * LANES + group * 4 + lane) * 10**9 // rate
                delay = (due - time.monotonic_ns()) / 1e9
                if delay > 0:
                    await asyncio.sleep(delay)
            before = time.monotonic_ns()
            await exchange(reader, writer)
            end = time.monotonic_ns()
            service.append(end - before)
            if rate:
                scheduled.append(end - due)
        return end, service, scheduled

    client_start = time.process_time()
    rows = await asyncio.gather(*(drive(i, *stream) for i, stream in enumerate(streams)))
    pipe.send((rows, time.process_time() - client_start))
    pipe.recv()
    await asyncio.gather(*(close(w) for _, w in streams))


def client(pipe, *args):
    try:
        asyncio.run(client_group(pipe, *args))
    finally:
        pipe.close()


def receive(pipe):
    if not pipe.poll(30):
        raise TimeoutError("client timed out")
    return pipe.recv()


def p99_ms(values):
    return sorted(values)[math.ceil(len(values) * .99) - 1] / 1e6


def trial(binary, kind, servers, clients, path, rate, count):
    env = dict(WORKERS=str(len(servers)), PARALLEL_WORKERS=str(len(servers)), CAPACITY="256", IDLE="256")
    with Server(binary, env, tls=True, cpus=",".join(map(str, servers))) as server:
        ctx = multiprocessing.get_context("spawn")
        children = []
        try:
            for i, cpu in enumerate(clients):
                parent, child = ctx.Pipe()
                proc = ctx.Process(target=client, args=(child, server.port, path, cpu, i, count, rate))
                proc.start()
                child.close()
                children.append((proc, parent))
            for _, pipe in children:
                if receive(pipe) != "ready":
                    raise RuntimeError("client failed warmup")
            pid = server.process.pid
            start_cpu = cpu_seconds(pid)
            start = time.monotonic_ns() + 50_000_000
            for _, pipe in children:
                pipe.send(start)
            rows, client_cpu = [], 0
            for _, pipe in children:
                streams, cpu = receive(pipe)
                rows.extend(streams)
                client_cpu += cpu
            elapsed = (max(end for end, _, _ in rows) - start) / 1e9
            server_cpu = cpu_seconds(pid) - start_cpu
            rss = int(status_fields(pid)["VmHWM"].split()[0])
            service = [t for _, times, _ in rows for t in times]
            scheduled = [t for _, _, times in rows for t in times]
            if len(service) != LANES * count:
                raise RuntimeError("incomplete trial")
            for _, pipe in children:
                pipe.send("done")
            for proc, _ in children:
                proc.join(10)
                if proc.exitcode != 0:
                    raise RuntimeError("client failed during teardown")
            words = server.stop().split()
            report = dict(zip(words[::2], words[1::2], strict=True))
            if (int(report["requests"]) != LANES * (count + 1) + 1 or report["rejected"] != "0"
                    or report.get("errors", "0") != "0" or report.get("timeouts", "0") != "0"
                    or report.get("drained", "True") != "True"):
                raise RuntimeError(f"incorrect shutdown report {report}")
            return dict(server=kind, server_cpus=servers, client_cpus=clients, path=path, rate=rate,
                        requests=len(service), elapsed_s=elapsed, requests_s=len(service)/elapsed,
                        server_cpu_s=server_cpu, client_cpu_s=client_cpu, peak_rss_kib=rss,
                        service_p99_ms=p99_ms(service), scheduled_p99_ms=p99_ms(scheduled) if rate else None,
                        report=report)
        finally:
            for proc, pipe in children:
                if proc.is_alive():
                    proc.kill()
                proc.join()
                pipe.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ordinary", type=Path)
    parser.add_argument("actor", type=Path)
    parser.add_argument("--smoke", action="store_true")
    parser.add_argument("--buffer-probe", type=Path, metavar="ACTOR_32K",
                        help="compare 16 KiB responses with a third build using a 32 KiB actor output buffer")
    args = parser.parse_args()
    binaries = {"ordinary": args.ordinary.resolve(), "actor": args.actor.resolve()}
    if args.buffer_probe:
        binaries["actor_32k"] = args.buffer_probe.resolve()
    a, b = [0, 2, 4, 6], [8, 10, 12, 14]
    topology = Path("/sys/devices/system/cpu")
    siblings = {(topology/f"cpu{cpu}/topology/thread_siblings_list").read_text().strip() for cpu in a+b}
    if platform.machine() != "x86_64" or len(siblings) != 8 or not set(a+b) <= os.sched_getaffinity(0):
        parser.error("requires eight distinct available x86-64 physical cores in the specified placements")
    print(json.dumps(dict(machine=platform.uname()._asdict(), affinity=sorted(os.sched_getaffinity(0)),
                          hashes={k: hashlib.sha256(p.read_bytes()).hexdigest() for k,p in binaries.items()},
                          lanes=LANES)), flush=True)
    for r in range(1 if args.smoke else 4):
        servers, clients = (a,b) if r % 2 == 0 else (b,a)
        for n in (1,4):
            if args.buffer_probe:
                order = list(binaries)
                if r // 2:
                    order.reverse()
                offset = r % len(order)
                for kind in order[offset:] + order[:offset]:
                    row = trial(binaries[kind], kind, servers[:n], clients, "/16k", 0,
                                10 if args.smoke else 900)
                    print(json.dumps(dict(round=r+1, **row)), flush=True)
                continue
            for path in ROUTES:
                for rate in (0,6000):
                    pair = list(binaries)
                    if (r // 2 + r % 2 + (n == 4) + bool(rate)) % 2:
                        pair.reverse()
                    for kind in pair:
                        before = host_pressure()
                        row = trial(binaries[kind], kind, servers[:n], clients, path, rate,
                                    10 if args.smoke else 900)
                        print(json.dumps(dict(round=r+1, before=before, **row)), flush=True)


if __name__ == "__main__":
    main()
