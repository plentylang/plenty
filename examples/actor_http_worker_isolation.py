"""Measure strong scaling with eight connections shared across one or more actor HTTP servers."""
import argparse
import asyncio
from contextlib import ExitStack
import json
import os
from pathlib import Path
import random
import time

from actor_http_workers import CLIENTS, Server, cpu_seconds, request, worker_ticks


async def run_trial(binary, cores, mode, requests):
    worker_count = len(cores)
    masks = [str(cpu) for cpu in cores] if mode == "processes" else [",".join(map(str, cores))]
    with ExitStack() as stack:
        servers = [
            stack.enter_context(Server(binary, {"WORKERS": str(worker_count // len(masks))}, False, cpus=mask))
            for mask in masks
        ]
        streams = []
        try:
            for index in range(CLIENTS):
                server = servers[index % len(servers)]
                reader, writer = await asyncio.open_connection("127.0.0.1", server.port)
                streams.append((reader, writer))
                await request(reader, writer, "cpu")

            def ticks():
                return {tid: value for s in servers for tid, value in worker_ticks(s.process.pid).items()}

            def server_cpu():
                return sum(cpu_seconds(s.process.pid) for s in servers)

            if mode == "pinned":
                tids = sorted(map(int, ticks()))
                for tid, cpu in zip(tids, cores, strict=True):
                    os.sched_setaffinity(tid, {cpu})

            async def drive(reader, writer):
                for _ in range(requests // CLIENTS):
                    await request(reader, writer, "cpu")

            before = ticks()
            cpu_before = server_cpu()
            client_before = time.process_time()
            start = time.perf_counter()
            await asyncio.gather(*(drive(r, w) for r, w in streams))
            elapsed = time.perf_counter() - start
            client_cpu = time.process_time() - client_before
            cpu = server_cpu() - cpu_before
            after = ticks()
            if before.keys() != after.keys():
                raise RuntimeError("thread population changed during measured requests")
        finally:
            for _, writer in streams:
                writer.close()
            await asyncio.gather(*(writer.wait_closed() for _, writer in streams))

        expected = f"requests {(requests + CLIENTS) // len(servers) + 1} rejected 0 errors 0 drained True"
        for server in servers:
            report = server.stop()
            if report != expected:
                raise RuntimeError(f"server reported {report!r}, expected {expected!r}")
        hz = os.sysconf("SC_CLK_TCK")
        return dict(rps=requests / elapsed, wall=elapsed, cpu=cpu / elapsed, client=client_cpu / elapsed,
                    workers=[(after[tid] - before[tid]) / hz / elapsed for tid in before])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, nargs="+")
    parser.add_argument("--server-cpus", default="0,2,4,6", help="one logical CPU per physical core, in order")
    parser.add_argument("--client-cpus", default="8,10,12,14")
    parser.add_argument("--workers", type=int, nargs="+", default=[1, 2, 4])
    parser.add_argument("--modes", nargs="+", choices=["shared", "pinned", "processes"],
                        default=["shared", "pinned", "processes"])
    parser.add_argument("--requests", type=int, default=8192)
    parser.add_argument("--repeats", type=int, default=4)
    args = parser.parse_args()
    cores = list(map(int, args.server_cpus.split(",")))
    client = set(map(int, args.client_cpus.split(",")))
    if len(set(cores)) != len(cores) or set(cores) & client or not (set(cores) | client) <= os.sched_getaffinity(0):
        parser.error("use distinct available server and client CPUs")
    if args.repeats < 1 or args.requests < CLIENTS or args.requests % CLIENTS or args.requests // CLIENTS + 1 > 10000:
        parser.error("request count must divide evenly among eight clients and fit the keep-alive limit")
    if any(n < 1 or n > len(cores) or CLIENTS % n for n in args.workers):
        parser.error("workers must fit the server CPU set and divide the eight connections evenly")
    os.sched_setaffinity(0, client)
    rng = random.Random(1071)
    for rep in range(args.repeats):
        cases = [(binary.resolve(), n, mode) for binary in args.binary for n in args.workers
                 for mode in args.modes if n > 1 or mode == "shared" or "shared" not in args.modes]
        rng.shuffle(cases)
        for binary, n, mode in cases:
            row = asyncio.run(asyncio.wait_for(run_trial(binary, cores[:n], mode, args.requests), timeout=120))
            print(json.dumps(dict(binary=str(binary), rep=rep, cores=cores[:n], mode=mode,
                                  requests=args.requests, **row)), flush=True)


if __name__ == "__main__":
    main()
