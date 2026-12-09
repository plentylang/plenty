"""Fixed-count HTTPS scaling and Linux actor home thread accounting."""
import argparse
import asyncio
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import platform
import ssl
import sys
import time

from resource_pressure import drained_resources, resources
from mixed_blocking import (TLS_FIXTURES, ask, close, cpu_plan, numeric_origin,
                            quota, response, send, tls_env, verify_worker)


async def client_group(port, lanes, cycles, fetches, layout):
    """Warm every lane, rendezvous with the controller, then run its exact quota."""
    streams = []
    homes = []
    context = ssl.create_default_context(cafile=TLS_FIXTURES / "ca.pem")

    async def drive(index):
        reader, writer = streams[index]
        route = routes[index]
        if route == "fetch":  # At most one outstanding upstream GET in the whole run.
            for _ in range(fetches):
                await send(writer, "fetch")
                verify_worker(await response(reader), "fetch")
        else:
            cycle = {"cpu": ("cpu",), "fast": ("fast",), "mixed": ("fast", "cpu", "fast")}[route]
            repetitions = 8 * cycles if route == "fast" else cycles
            for _ in range(repetitions):
                for name in cycle:
                    await send(writer, name)
                    expected = b"healthy" if name == "fast" else b"verified"
                    if await response(reader) != (200, expected):
                        raise RuntimeError(f"incorrect /{name} response")
        return time.monotonic_ns()

    routes = ["mixed" if layout == "mixed" else "cpu"] * lanes
    if layout == "cpu-fast":
        routes.append("fast")  # One fast lane serves twice the four CPU lanes' total.
    if fetches:
        routes.append("fetch")
    try:
        for route in routes:
            reader, writer = await asyncio.open_connection("127.0.0.1", port, ssl=context,
                                                          server_hostname="localhost")
            streams.append((reader, writer))
            await send(writer, "probe-home")
            status, body = await response(reader)
            if status != 200:
                raise RuntimeError("home probe failed")
            homes.append((int(body), route))
        print(json.dumps(homes), flush=True)
        if input() != "start":
            raise RuntimeError("missing start barrier")
        cpu = time.process_time()
        finished = await asyncio.gather(*(drive(i) for i in range(len(streams))))
        print(json.dumps(dict(finished=finished, cpu_s=time.process_time() - cpu)), flush=True)
        if input() != "close":
            raise RuntimeError("missing end barrier")
    finally:
        await asyncio.gather(*(close(w) for _, w in streams))


def schedstat(pid):
    # Linux schedstat fields 1/2 are cumulative execution and run-queue delay (ns).
    result = {}
    for task in Path(f"/proc/{pid}/task").iterdir():
        cpu, wait, _ = map(int, (task / "schedstat").read_text().split())
        result[int(task.name)] = cpu, wait
    return result


async def spawn(*argv, **kwargs):
    return await asyncio.create_subprocess_exec(*argv, stdin=asyncio.subprocess.PIPE,
                                               stdout=asyncio.subprocess.PIPE, **kwargs)


async def row(args, workers, server_cpus, client_cpus, origin, origin_port):
    groups = []
    server = await spawn(str(args.binary.resolve()), env=dict(os.environ, WORKERS=str(workers),
                         ORIGIN_PORT=str(origin_port), MIXED_TLS="1", **tls_env()))
    try:
        if await server.stdout.readline() != b"baseline\n":
            raise RuntimeError("missing server baseline")
        baseline = resources(server.pid)
        initial_tids = set(schedstat(server.pid))
        os.sched_setaffinity(server.pid, server_cpus)
        server.stdin.write(b"start\n")
        port = int(await server.stdout.readline())
        # Four independent interpreters avoid one Python event loop feeding all actor workers.
        # Keep identical counts when sweeping concurrency and when disabling the fetch lane.
        lane_groups = min(4, args.lanes)
        cycles = args.cpu_requests // args.lanes
        for i in range(lane_groups):
            lanes = len(range(i, args.lanes, lane_groups))
            layout = ("cpu-fast" if i == 0 else "cpu") if args.dedicated else "mixed"
            groups.append(await spawn(sys.executable, "-B", __file__, "client", str(port),
                                      str(lanes), str(cycles), str(args.fetches if i == 0 else 0),
                                      layout))
        homes = [json.loads(line) for line in await asyncio.gather(
            *(p.stdout.readline() for p in groups))]
        actor_tids = {tid for group in homes for tid, _ in group}
        if len(actor_tids) != workers:
            raise RuntimeError(f"workload placed on {len(actor_tids)} of {workers} workers")
        before = schedstat(server.pid)
        if not actor_tids <= before.keys():
            raise RuntimeError("reported actor home absent from server threads")
        controller_cpu = time.process_time()
        start = time.monotonic_ns()
        for p in groups:
            p.stdin.write(b"start\n")
        results = [json.loads(line) for line in await asyncio.gather(
            *(p.stdout.readline() for p in groups))]
        end = time.monotonic_ns()
        controller_cpu_s = time.process_time() - controller_cpu
        after = schedstat(server.pid)
        elapsed = (end - start) / 1e9
        if before.keys() != after.keys():
            raise RuntimeError("server thread population changed during measurement")
        threads = {}
        for tid, (cpu, wait) in after.items():
            run = (cpu - before[tid][0]) / 1e9
            queued = (wait - before[tid][1]) / 1e9
            threads[tid] = dict(cpu_s=run, runnable_wait_s=queued,
                                off_runqueue_s=elapsed - run - queued)
        if not any(t["runnable_wait_s"] > 0 for t in threads.values()):
            raise RuntimeError("Linux did not report run-queue delay")
        lanes = []
        for group, result in zip(homes, results, strict=True):
            for (tid, route), finish in zip(group, result["finished"], strict=True):
                lanes.append(dict(home=tid, route=route,
                                  finished_s=(finish-start)/1e9))
        for p in groups:
            p.stdin.write(b"close\n")
        if any(await asyncio.gather(*(p.wait() for p in groups))):
            raise RuntimeError("client group failed")
        if origin.counts != Counter({b"/fetch": args.fetches}) or origin.errors:
            raise RuntimeError(f"origin accounting failed: {origin.counts} {origin.errors}")
        tls = ssl.create_default_context(cafile=TLS_FIXTURES / "ca.pem")
        if await ask(lambda: asyncio.open_connection("127.0.0.1", port, ssl=tls,
                                                     server_hostname="localhost"), "stop") != (200, b"stopping"):
            raise RuntimeError("shutdown failed")
        requests = 3 * args.cpu_requests + args.fetches
        total = requests + len(lanes) + 1
        report = await server.stdout.readline()
        if report != f"report {total} 0 0 True\n".encode():
            raise RuntimeError(f"wrong stage report: {report!r}")
        if (await server.stdout.readline(), await server.stdout.readline()) != (b"heaps 0\n", b"heap_bytes 0 0 0\n"):
            raise RuntimeError("actor resources remained")
        drained, _ = await drained_resources(server.pid, baseline, initial_tids)
        server.stdin.close()
        if await server.wait():
            raise RuntimeError("server failed")
        return dict(workers=workers, cpu_requests=args.cpu_requests, fast_requests=2*args.cpu_requests,
                    fetch_requests=args.fetches, elapsed_s=elapsed, threads=threads, lanes=lanes,
                    server_cpus=server_cpus, client_cpus=client_cpus, cpu_quota=quota(),
                    server_pid=server.pid, controller_origin_cpu_s=controller_cpu_s,
                    baseline=baseline, drained=drained,
                    client_group_cpu_s=[r["cpu_s"] for r in results], load=os.getloadavg(),
                    kernel=platform.release(), binary_sha256=hashlib.sha256(args.binary.read_bytes()).hexdigest())
    finally:
        for p in [*groups, server]:
            if p.returncode is None:
                p.kill()
                await p.wait()


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--workers", type=int, nargs="+", choices=(1, 2, 4), default=[1, 2, 4])
    parser.add_argument("--cpu-requests", type=int, default=24000)
    parser.add_argument("--fetches", type=int, default=5000)
    parser.add_argument("--lanes", type=int, choices=(4, 8, 16), default=16)
    parser.add_argument("--dedicated", action="store_true",
                        help="use four CPU connections and one separate fast connection")
    args = parser.parse_args()
    if args.dedicated and args.lanes != 4:
        parser.error("--dedicated requires --lanes 4")
    if args.cpu_requests <= 0 or args.cpu_requests % args.lanes or args.fetches < 0:
        parser.error("CPU requests must be positive and divisible by lanes, and fetches nonnegative")
    syscpu = Path("/sys/devices/system/cpu")
    siblings = {c: (syscpu / f"cpu{c}/topology/thread_siblings_list").read_text().strip()
                for c in os.sched_getaffinity(0)}
    servers, clients = cpu_plan(siblings, 4)
    if set(servers) & set(clients):
        parser.error("use separate physical cores for server and clients")
    os.sched_setaffinity(0, clients)
    for workers in args.workers:
        async with asyncio.timeout(120), numeric_origin(True) as (origin, port):
            data = await row(args, workers, servers[:workers], clients, origin, port)
            print(json.dumps(data), flush=True)


if __name__ == "__main__":
    if sys.argv[1:2] == ["client"]:
        asyncio.run(client_group(*map(int, sys.argv[2:6]), sys.argv[6]))
    else:
        asyncio.run(main())
