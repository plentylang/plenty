"""Measure latency on 48 busy TLS lanes or a separate small GET probe."""

import argparse
import http.client
import json
import ssl
import subprocess
import sys
import time
from contextlib import ExitStack
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(ROOT / "examples"), str(ROOT / "benchmarks/axum-reference")]
from http_server_bench import Server, TLS_FIXTURES
from native import LANES, receive, signal_all, terminate

COUNT = 900
WARMUP = 50


def request(connection):
    start = time.perf_counter_ns()
    connection.putrequest("GET", "/", skip_host=True, skip_accept_encoding=True)
    connection.putheader("Host", "localhost")
    connection.endheaders()
    response = connection.getresponse()
    data = response.read()
    elapsed = time.perf_counter_ns() - start
    if response.status != 200 or data != b"hello, world\n" or response.will_close:
        raise RuntimeError("incorrect probe response")
    return elapsed / 1000


def percentile(samples, percent):
    """Nearest rank in sorted samples."""
    return samples[(len(samples) * percent - 1) // 100]


def trial(load, server, cpu, clients, sample_count, native):
    env = dict(WORKERS="1", PARALLEL_WORKERS="1", CAPACITY="256", IDLE="256")
    with ExitStack() as stack:
        app = stack.enter_context(Server(server, env, tls=True, cpus=cpu))
        jobs = []
        routes = ["/", "/16k", "/echo"]
        for core, route in zip(clients, routes, strict=True):
            cmd = ["taskset", "-c", core, load, str(app.port), route,
                   str(LANES), str(COUNT), TLS_FIXTURES / "ca.pem"]
            if native:
                cmd.append(str(sample_count))
            job = stack.enter_context(subprocess.Popen(
                cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True))
            stack.callback(terminate, job)
            jobs.append(job)
        for job in jobs:
            if receive(job) != ["ready"]:
                raise RuntimeError("warmup failed")
        if not native:
            context = ssl.create_default_context(cafile=TLS_FIXTURES / "ca.pem")
            probe = http.client.HTTPSConnection("localhost", app.port, context=context, timeout=10)
            stack.callback(probe.close)
            request(probe)
        start = time.monotonic_ns()
        signal_all(jobs)
        if native:
            for job in jobs:
                if receive(job) != ["sampled"]:
                    raise RuntimeError("missing native latency samples")
        else:
            for _ in range(WARMUP):
                request(probe)
            samples = [request(probe) for _ in range(sample_count)]
        # Our clock started before any client received its start signal.
        # This upper bound also covers time spent signalling the clients.
        window = time.monotonic_ns() - start
        for job in jobs:
            done = receive(job)
            if len(done) != 4 or done[:2] != ["done", str(LANES * COUNT)]:
                raise RuntimeError("incomplete load or outdated load client")
            if int(done[3]) <= window:
                raise RuntimeError("a lane finished during sampling, reduce --samples")
        elapsed = (time.monotonic_ns() - start) / 1e9
        signal_all(jobs)
        latency = {}
        for route, job in zip(routes, jobs, strict=True):
            if native:
                row = receive(job)
                if len(row) != 5 or row[:2] != ["latency", str(LANES * sample_count)]:
                    raise RuntimeError("incomplete native latency report")
                latency[route] = dict(zip(("p50_us", "p99_us", "max_us"),
                                          (int(v) / 1000 for v in row[2:]), strict=True))
            if job.wait(timeout=10):
                raise RuntimeError("teardown failed")
        if not native:
            probe.close()
        words = app.stop().split()
        report = dict(zip(words[::2], words[1::2], strict=True))
        # Each native lane warms up once before the start signal. Include /stop.
        expected = LANES * len(jobs) * (COUNT + 1) + 1
        if not native:
            expected += 1 + WARMUP + sample_count
        if (int(report["requests"]) != expected
                or any(int(report.get(key, 0)) for key in ["rejected", "errors", "timeouts"])
                or report["drained"] != "True"):
            raise RuntimeError(report)
        if native:
            return dict(server=server, samples_per_route=LANES * sample_count,
                        routes=latency, elapsed_s=elapsed)
        samples.sort()
        return dict(server=server, samples=len(samples),
                    p50_us=percentile(samples, 50), p99_us=percentile(samples, 99),
                    max_us=samples[-1], elapsed_s=elapsed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", action="store_true",
                        help="time every load lane instead of a separate Python probe")
    parser.add_argument("--samples", type=int, default=200, help="sample count per measured connection")
    parser.add_argument("load")
    parser.add_argument("cpu")
    parser.add_argument("clients")
    parser.add_argument("servers", nargs="+")
    args = parser.parse_args()
    if args.samples < 100:
        parser.error("--samples must be at least 100 for p99")
    if args.native and args.samples >= COUNT - WARMUP:
        parser.error("--native must leave room for warmup and trailing load")
    for server in args.servers:
        result = trial(args.load, server, args.cpu, args.clients.split(","), args.samples, args.native)
        print(json.dumps(result), flush=True)
