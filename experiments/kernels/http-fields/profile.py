"""Profile 256 verified GETs on 64 already warm HTTPS connections."""

import http.client
import os
import select
import ssl
import subprocess
import sys
from contextlib import ExitStack
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "examples"))
from http_server_bench import TLS_FIXTURES, tls_env


def exchange(connections, path="/"):
    for conn in connections:
        conn.putrequest("GET", path, skip_host=True, skip_accept_encoding=True)
        if os.environ.get("BENCH_SIX_HEADERS") == "1":
            conn.putheader("host", "localhost")
            conn.putheader("User-Agent", "Test/1.0 (Linux x86_64)")
            conn.putheader("Accept", "text/plain, */*")
            conn.putheader("accept-encoding", "gzip, deflate, br")
            conn.putheader("Connection", "keep-alive")
            conn.putheader("X-Request-ID", "0123456789abcdef0123456789abcdef")
        else:
            conn.putheader("Host", "localhost")
        conn.endheaders()
    for conn in connections:
        response = conn.getresponse()
        data = response.read()
        if path == "/" and response.will_close:
            raise RuntimeError("server closed a persistent connection")
        expected = b"hello, world\n" if path == "/" else b"stopping"
        if response.status != 200 or data != expected:
            raise RuntimeError("incorrect response")


def profile(server, output, reserve=None):
    env = dict(os.environ, WORKERS="1", PARALLEL_WORKERS="1", CAPACITY="256",
               IDLE="256", **tls_env())
    if reserve:
        env["LD_PRELOAD"] = str(Path(reserve).resolve())
    cmd = ["valgrind", "--tool=callgrind", "--instr-atstart=no", "--compress-pos=no",
           "--callgrind-out-file=" + output, server]
    with subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, text=True) as proc, ExitStack() as stack:
        def control(*args):
            subprocess.run(["callgrind_control", *args, str(proc.pid)], check=True, timeout=15)

        stack.callback(lambda: proc.poll() is None and proc.kill())
        if not select.select([proc.stdout], [], [], 30)[0]:
            raise TimeoutError("server did not start")
        name, port = proc.stdout.readline().split()
        if name != "port":
            raise RuntimeError("invalid server greeting")
        context = ssl.create_default_context(cafile=TLS_FIXTURES / "ca.pem")
        connections = []
        for _ in range(64):
            conn = http.client.HTTPSConnection("localhost", int(port), context=context, timeout=60)
            stack.callback(conn.close)
            connections.append(conn)
        exchange(connections)
        # http.client would otherwise reconnect silently on the next request.
        for conn in connections:
            conn.auto_open = False
        control("-i", "on")
        exchange(connections)
        control("-z")
        for _ in range(4):
            exchange(connections)
        control("-d")
        control("-i", "off")
        for conn in connections[1:]:
            conn.close()
        exchange(connections[:1], "/stop")
        connections[0].close()
        if proc.wait(timeout=15):
            raise RuntimeError("server failed to stop")
        words = proc.stdout.read().split()
        report = dict(zip(words[::2], words[1::2], strict=True))
        # Two warmups, four measured bursts, then /stop on a warm socket.
        if (int(report["requests"]) != len(connections) * 6 + 1
                or int(report["rejected"]) or int(report["errors"])
                or report.get("drained", "True") != "True"
                or int(report.get("connections", len(connections))) != len(connections)):
            raise RuntimeError(report)


if __name__ == "__main__":
    profile(*sys.argv[1:])
