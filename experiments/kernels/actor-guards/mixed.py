"""Measure small GET latency while three other clients keep 48 TLS lanes busy."""

import http.client
import json
import select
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


def trial(load, server, cpu, clients):
    count = 900
    env = dict(WORKERS="1", PARALLEL_WORKERS="1", CAPACITY="256", IDLE="256")
    with ExitStack() as stack:
        app = stack.enter_context(Server(server, env, tls=True, cpus=cpu))
        jobs = []
        for core, route in zip(clients, ["/", "/16k", "/echo"], strict=True):
            cmd = ["taskset", "-c", core, load, str(app.port), route,
                   str(LANES), str(count), TLS_FIXTURES / "ca.pem"]
            job = stack.enter_context(subprocess.Popen(
                cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True))
            stack.callback(terminate, job)
            jobs.append(job)
        for job in jobs:
            if receive(job) != ["ready"]:
                raise RuntimeError("warmup failed")
        context = ssl.create_default_context(cafile=TLS_FIXTURES / "ca.pem")
        probe = http.client.HTTPSConnection("localhost", app.port, context=context, timeout=10)
        stack.callback(probe.close)
        request(probe)
        start = time.monotonic()
        signal_all(jobs)
        for _ in range(50):
            request(probe)
        samples = sorted(request(probe) for _ in range(400))
        if select.select([job.stdout for job in jobs], [], [], 0)[0]:
            raise RuntimeError("background load ended during measurement")
        for job in jobs:
            if receive(job)[:2] != ["done", str(LANES * count)]:
                raise RuntimeError("incomplete load")
        elapsed = time.monotonic() - start
        signal_all(jobs)
        for job in jobs:
            if job.wait(timeout=10):
                raise RuntimeError("teardown failed")
        probe.close()
        words = app.stop().split()
        report = dict(zip(words[::2], words[1::2], strict=True))
        if (int(report["requests"]) != LANES * 3 * (count + 1) + 452
                or any(int(report.get(key, 0)) for key in ["rejected", "errors", "timeouts"])
                or report["drained"] != "True"):
            raise RuntimeError(report)
        return dict(server=server, p50_us=samples[199], p99_us=samples[395],
                    max_us=samples[-1], elapsed_s=elapsed)


if __name__ == "__main__":
    load, cpu, clients, *servers = sys.argv[1:]
    for server in servers:
        print(json.dumps(trial(load, server, cpu, clients.split(","))), flush=True)
