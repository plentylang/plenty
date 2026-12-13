"""Timed, verified HTTPS trials with four native load processes."""

import mmap
import select
import struct
import subprocess
import tempfile
import time
from contextlib import ExitStack

LANES = 16


def receive(process):
    if not select.select([process.stdout], [], [], 30)[0]:
        raise TimeoutError(f"load process {process.pid} timed out")
    line = process.stdout.readline()
    if not line:
        raise RuntimeError(f"load process {process.pid} exited early")
    return line.split()


def signal_all(processes):
    for process in processes:
        process.stdin.write("\n")
        process.stdin.flush()


def terminate(process):
    if process.poll() is None:
        process.kill()


def socket_phases(log, requests):
    """Mean nanoseconds per interval, excluding the two incomplete ends."""
    size = struct.unpack_from("=I", log, 4)[0]
    if requests < 2 or size != 4 * requests:
        raise RuntimeError(f"expected four socket events per request, got {size} for {requests}")
    totals = [0] * 4
    gaps = [{"count": 0, "total_ns": 0} for _ in range(2)]
    previous = None
    for i, (event,) in enumerate(struct.iter_unpack("=Q", log[8 : 8 + 8 * size])):
        now, flags = divmod(event, 8)
        polled, kind = divmod(flags, 4)
        if kind != i % 4 or (previous is not None and now < previous):
            raise RuntimeError(f"overlapping or unexpected socket calls at event {i}")
        if previous is not None:
            totals[kind - 1] += now - previous
            if kind == 0:
                gaps[polled]["count"] += 1
                gaps[polled]["total_ns"] += now - previous
        previous = now
    phases = {
        "receive": totals[0] / requests,
        "received_to_send": totals[1] / requests,
        "send": totals[2] / requests,
        "sent_to_receive": totals[3] / (requests - 1),
    }
    return phases, {"without_epoll_wait": gaps[0], "with_epoll_wait": gaps[1]}


def native_trial(load, binary, kind, servers, clients, path, count, probe=None):
    from http_server_bench import TLS_FIXTURES, Server, cpu_seconds

    workers = str(len(servers))
    env = {"WORKERS": workers, "PARALLEL_WORKERS": workers, "CAPACITY": "256", "IDLE": "256"}
    with ExitStack() as stack:
        if probe:
            trace = stack.enter_context(tempfile.NamedTemporaryFile())
            trace.truncate(8 + 8 * 4 * 64 * 1000)
            log = stack.enter_context(mmap.mmap(trace.fileno(), 0))
            env.update(LD_PRELOAD=str(probe.resolve()), PLENTY_PHASE_LOG=trace.name)
        server = stack.enter_context(Server(binary, env, tls=True, cpus=",".join(map(str, servers))))
        processes = []
        for cpu in clients:
            command = [
                "taskset",
                "-c",
                str(cpu),
                load,
                str(server.port),
                path,
                str(LANES),
                str(count),
                TLS_FIXTURES / "ca.pem",
            ]
            child = stack.enter_context(
                subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            )
            stack.callback(terminate, child)
            processes.append(child)
        for child in processes:
            if receive(child) != ["ready"]:
                raise RuntimeError("load process failed warmup")

        # Keep all sockets open until the slowest client finishes. Exclude both
        # handshakes and shutdown from wall time and process CPU accounting.
        pids = [server.process.pid] + [child.pid for child in processes]
        before = [cpu_seconds(pid) for pid in pids]
        if probe:
            log[0] = 1
        start = time.monotonic()
        signal_all(processes)
        for child in processes:
            if receive(child)[:2] != ["done", str(LANES * count)]:
                raise RuntimeError("incomplete trial")
        elapsed = time.monotonic() - start
        if probe:
            log[0] = 0
        cpu = [cpu_seconds(pid) - initial for pid, initial in zip(pids, before)]
        signal_all(processes)
        for child in processes:
            if child.wait(timeout=10) != 0:
                raise RuntimeError("load process failed during teardown")

        words = server.stop().split()
        report = dict(zip(words[::2], words[1::2], strict=True))
        connections = LANES * len(clients)
        requests = connections * count
        if (
            int(report["requests"]) != requests + connections + 1
            or report["rejected"] != "0"
            or report.get("errors", "0") != "0"
            or report.get("timeouts", "0") != "0"
            or report.get("drained", "True") != "True"
        ):
            raise RuntimeError(f"incorrect shutdown report {report}")
        result = {
            "server": kind,
            "server_cpus": servers,
            "client_cpus": clients,
            "path": path,
            "connections": connections,
            "requests": requests,
            "elapsed_s": elapsed,
            "requests_s": requests / elapsed,
            "server_cpu_s": cpu[0],
            "client_cpu_s": sum(cpu[1:]),
            "report": report,
        }
        if probe:
            result["phases_ns"], result["gaps"] = socket_phases(log, requests)
        return result
