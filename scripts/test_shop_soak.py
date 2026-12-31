"""Tests the rules by which examples/shop_server/soak.py judges a run."""

import argparse
import asyncio
from contextlib import suppress
import importlib.util
import os
from pathlib import Path
import random
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("shop_soak", ROOT / "examples/shop_server/soak.py")
soak = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = soak
SPEC.loader.exec_module(soak)

MEBIBYTE = soak.MEBIBYTE


class Books(unittest.TestCase):
    def problems(self, tally, stocked, amount, sold):
        found, _ = soak.reconcile(
            {"tea": stocked}, {"tea": soak.Tally(*tally)}, {"tea": amount}, {"tea": sold}
        )
        return " ".join(found)

    def test_agreement(self):
        self.assertEqual(self.problems((3, 0, 0), 5, 2, 3), "")
        self.assertEqual(self.problems((5, 2, 0), 5, 0, 5), "")

    def test_an_item_that_nobody_wanted(self):
        self.assertEqual(soak.reconcile({"tea": 5}, {}, {"tea": 5}, {}), ([], 0))

    def test_lost_sale(self):
        self.assertIn("lost sale", self.problems((3, 0, 0), 5, 3, 2))
        # An unknown result does not hide the loss of a confirmed one.
        self.assertIn("lost sale", self.problems((3, 0, 4), 5, 3, 2))

    def test_repeated_sale(self):
        self.assertIn("too many sales", self.problems((3, 0, 0), 5, 1, 4))
        self.assertIn("too many sales", self.problems((1, 0, 1), 5, 2, 3))

    def test_unknown_sales_may_have_either_result(self):
        for sold in (1, 2, 3):
            found = soak.reconcile(
                {"tea": 5}, {"tea": soak.Tally(1, 0, 2)}, {"tea": 5 - sold}, {"tea": sold}
            )
            self.assertEqual(found, ([], sold - 1))

    def test_half_a_sale(self):
        self.assertIn("amount went", self.problems((3, 0, 0), 5, 3, 3))
        self.assertIn("amount went", self.problems((3, 0, 0), 2, -1, 3))

    def test_refused_with_some_left(self):
        self.assertIn("refused", self.problems((3, 1, 0), 5, 2, 3))

    def test_unexpected_and_missing_items(self):
        self.assertIn("not in stock", soak.reconcile({}, {}, {}, {"tea": 1})[0][0])
        self.assertIn("not in stock", soak.reconcile({"tea": 5}, {}, {}, {})[0][0])


def run_soak(output):
    """A soak that has started nothing."""
    options = argparse.Namespace(seed=1, output=Path(output), clients=2, pause=0.05)
    return soak.Soak(options, "test")


class Failures(unittest.TestCase):
    def judge(self, started, ended, meant=True, fault="silent_database"):
        excused = fault in soak.Faults.excused
        cycle = soak.Cycle(0, excused=excused, begun=100, ended=110)
        cycle.failed(started, ended, "GET 503", meant)
        return cycle.recovery, len(cycle.problems)

    def test_during_the_fault(self):
        self.assertEqual(self.judge(104, 105), (0, 0))
        self.assertEqual(self.judge(99, 101), (0, 0))

    def test_the_last_failure_gives_the_time_to_recover(self):
        self.assertEqual(self.judge(111, 113), (1, 0))

    def test_outside_the_fault(self):
        self.assertEqual(self.judge(98, 99)[1], 1)
        self.assertEqual(self.judge(110 + soak.RECOVERY_SECONDS, 116)[1], 1)

    def test_what_each_fault_excuses(self):
        for fault in soak.EVIDENCE:
            for meant in (True, False):
                with self.subTest(fault=fault, meant=meant):
                    problems = self.judge(104, 105, meant, fault)[1]
                    of_database = "database" in fault or fault == "kill_sessions"
                    self.assertEqual(problems, int(not (meant and of_database)))

    def test_a_cycle_without_a_fault(self):
        cycle = soak.Cycle(0)
        cycle.failed(1, 2, "GET 500")
        self.assertIn("with no fault", cycle.problems[0])

    def test_a_long_outage(self):
        """Any number of failures is allowed while the server is down."""
        cycle = soak.Cycle(0, excused=True, begun=100)
        rng = random.Random(1)
        for _ in range(12 * soak.MAX_FAILURES):
            _, item = cycle.next_request(rng)
            self.assertIn(item, cycle.stocked)
            cycle.failed(104, 105, "POST 503", True)
        self.assertEqual(cycle.failures, 12 * soak.MAX_FAILURES)
        self.assertEqual(cycle.problems, [])

    def test_too_many_failures_without_a_reason(self):
        cycle = soak.Cycle(0)
        with self.assertRaises(soak.ShopFailed):
            for _ in range(soak.MAX_FAILURES + 1):
                cycle.failed(1, 2, "GET 500")


class Answers(unittest.IsolatedAsyncioTestCase):
    async def failures(self, answer, method="POST"):
        """The failures of a request answered so while the database may fail."""

        async def serve(reader, writer):
            await reader.readuntil(b"\r\n\r\n")
            writer.write(answer)
            writer.close()

        async with await asyncio.start_server(serve, "127.0.0.1", 0) as server:
            shop = mock.Mock(port=server.sockets[0].getsockname()[1])
            load = soak.Load(shop, clients=1, pause=1, seed=1)
            cycle = soak.Cycle(0, excused=True, begun=0)
            connection = soak.Connection(shop.port)
            await load.one(cycle, connection, method, "c0-single0")
            connection.close()
        return cycle

    async def test_a_sale(self):
        cycle = await self.failures(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nsold\n")
        self.assertEqual((cycle.good, cycle.failures), (1, 0))

    async def test_malformed_answers(self):
        for answer in (
            b"\r\n\r\n",
            b"HTTP/1.1\r\n\r\n",
            b"HTTP/1.1 many OK\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nnonsense\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: x\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: -1\r\n\r\n",
            b"x" * 100_000 + b"\r\n\r\n",
        ):
            with self.subTest(answer=answer[:50]):
                cycle = await self.failures(answer)
                self.assertIn("malformed", cycle.problems[0])
                self.assertEqual(cycle.tally("c0-single0").unknown, 1)

    async def test_no_fault_excuses_a_connection_that_ends(self):
        cycle = await self.failures(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nso")
        self.assertEqual((cycle.failures, len(cycle.problems)), (1, 1))

    async def test_no_fault_excuses_a_wrong_answer(self):
        maybe = "the sale may have been recorded\n"
        # The last number: sales that the client must count as unknown.
        for method, status, body, problems, unknown in (
            ("GET", 503, "try again later\n", 0, 0),
            ("POST", 503, "try again later\n", 0, 0),
            ("POST", 500, maybe, 0, 1),
            ("GET", 500, maybe, 1, 0),
            ("POST", 503, maybe, 1, 1),
            ("POST", 500, "try again later\n", 1, 1),
            ("POST", 500, "Internal Server Error\n", 1, 1),
            ("POST", 500, "", 1, 1),
            ("GET", 500, "", 1, 0),
            ("GET", 503, "Service Unavailable\n", 1, 0),
            ("POST", 503, "Service Unavailable\n", 1, 1),
            ("GET", 404, "no such item\n", 1, 0),
            ("GET", 200, "sold\n", 1, 0),
            ("POST", 200, "", 1, 1),
            ("POST", 409, "no such item\n", 1, 1),
        ):
            with self.subTest(method=method, status=status, body=body):
                answer = f"HTTP/1.1 {status} X\r\nContent-Length: {len(body)}\r\n\r\n{body}"
                cycle = await self.failures(answer.encode(), method)
                self.assertEqual(len(cycle.problems), problems)
                tally = soak.Tally(unknown=unknown)
                self.assertEqual(cycle.tallies.get("c0-single0", soak.Tally()), tally)

    async def test_the_slowest_answer(self):
        cycle = await self.failures(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nsold\n")
        self.assertGreater(cycle.slowest, 0)
        self.assertLess(cycle.slowest, 5)


class Lateness(unittest.TestCase):
    def test_the_limit(self):
        self.assertEqual(soak.too_late(3.02, 0), [])
        self.assertEqual(len(soak.too_late(4.1, 0.01)), 1)

    def test_a_driver_that_was_late(self):
        self.assertEqual(soak.too_late(4.1, 0.5), [])


class Leaving(unittest.IsolatedAsyncioTestCase):
    async def test_a_slow_server_is_not_flooded(self):
        """Here each connection takes half a second to end after its client left."""
        now = most = total = 0

        async def serve(reader, writer):
            nonlocal now, most, total
            now, total = now + 1, total + 1
            most = max(most, now)
            await asyncio.sleep(0.5)
            now -= 1
            writer.close()

        async def actors():
            return {"actor_heaps": now + 1}

        async with await asyncio.start_server(serve, "127.0.0.1", 0) as server:
            shop = mock.Mock(port=server.sockets[0].getsockname()[1], actors=actors)
            load = soak.Load(shop, clients=48, pause=1, seed=1)
            cycle = soak.Cycle(0)
            await load.leave_in_waves(cycle, clients=12, seconds=2)
            await asyncio.sleep(0.6)
        self.assertLessEqual(most, soak.WAVE + 48 + soak.WAVE_LEFT)
        self.assertGreater(total, soak.WAVE)
        self.assertEqual(cycle.problems, [])


class Rest(unittest.IsolatedAsyncioTestCase):
    async def settle(self, heaps):
        """The baseline after samples with these numbers of actors."""
        with tempfile.TemporaryDirectory() as output:
            one = run_soak(output)
            samples = iter(heaps)

            async def look():
                now = dict.fromkeys(soak.EXACT, 5) | {"actor_heaps": next(samples)}
                return now, {}

            with mock.patch.object(one, "look", look):
                await one.settle()
            one.cycles_file.close()
        return one.baseline["actor_heaps"]

    async def test_an_actor_that_has_not_ended_is_not_in_the_baseline(self):
        self.assertEqual(await self.settle([3, 2, 2, 2]), 2)
        self.assertEqual(await self.settle([4, 3, 3, 2, 3, 2, 2, 2]), 2)

    async def test_a_shop_that_never_rests(self):
        with mock.patch.object(soak, "SETTLE_SECONDS", -1), self.assertRaises(soak.ShopFailed):
            await self.settle(range(100))


class Errors(unittest.IsolatedAsyncioTestCase):
    async def test_a_command_that_only_reads_is_tried_again(self):
        for attempts, wanted in ((3, "ports"), (1, None)):
            answers = [soak.SoakError("no answer"), soak.SoakError("no answer"), "ports"]
            with (
                mock.patch.object(soak, "docker_once", side_effect=answers),
                mock.patch.object(asyncio, "sleep"),
                mock.patch("sys.stderr"),
            ):
                if wanted:
                    self.assertEqual(await soak.docker("ps", attempts=attempts), wanted)
                else:
                    with self.assertRaises(soak.SoakError):
                        await soak.docker("ps", attempts=attempts)

    async def test_an_unexpected_error_is_no_verdict(self):
        with tempfile.TemporaryDirectory() as output, mock.patch("sys.stderr"):
            one = run_soak(output)
            one.options.program = Path("/")
            with mock.patch.object(one, "run", side_effect=ValueError("a mistake")):
                result = await soak.drive(one, mock.Mock(asked=False), Path(output))
            one.cycles_file.close()
        self.assertEqual((result, one.error), ("error", "ValueError('a mistake')"))


class Problems(unittest.TestCase):
    def test_they_say_how_late_the_driver_ran(self):
        with tempfile.TemporaryDirectory() as output, mock.patch("sys.stdout"):
            one = run_soak(output)
            one.cycles_file.close()
            cycle = soak.Cycle(3)
            cycle.failed(1, 2, "GET 503", True)
            # The driver notices a stall after the first failures.
            cycle.lag = 3.02
            one.report(cycle)
        self.assertEqual(
            one.problems,
            ["cycle 3 (none, driver up to 3.02 s late): a request failed with no fault: GET 503"],
        )


class Evidence(unittest.TestCase):
    before = {
        "database_start": "10:00",
        "cache_start": "run_id:1",
        "database_opened": 16,
        "cache_opened": 16,
        "sessions_killed": 3,
        "database_held": 0,
        "cache_held": 0,
        "left_waiting": 0,
        "left_in_the_head": 0,
    }

    def test_a_fault_without_effect(self):
        for fault, wanted in soak.EVIDENCE.items():
            found = soak.missing_evidence(fault, self.before, self.before)
            self.assertEqual(len(found), len(wanted), fault)

    def test_each_sign_is_needed(self):
        after = {key: 40 for key in self.before}
        for fault, wanted in soak.EVIDENCE.items():
            self.assertEqual(soak.missing_evidence(fault, self.before, after), [])
            for key in wanted:
                without = after | {key: self.before[key]}
                self.assertIn(key, soak.missing_evidence(fault, self.before, without)[0])

    def test_rates(self):
        rates = {"before the fault": 920, "after the recovery": 500}
        self.assertEqual(soak.too_slow(rates, 48, 0.05), [])
        rates["after the recovery"] = 25
        self.assertIn("after the recovery", soak.too_slow(rates, 48, 0.05)[0])


class Proxy(unittest.TestCase):
    def test_it_keeps_a_connection_until_the_server_ends_it(self):
        """The shop gives up on a silent server. The proxy must not forget it."""
        script = ROOT / "examples/shop_server/soak.py"
        # Collects garbage often, and with it every task that nothing holds.
        eager = (
            "import gc, runpy, sys; gc.set_threshold(10); del sys.argv[0];"
            " runpy.run_path(sys.argv[0], run_name='__main__')"
        )
        ended = []

        def silent(server):
            taken = []
            with suppress(TimeoutError):
                while len(taken) < 300:
                    taken.append(server.accept()[0])
            time.sleep(0.5)
            for connection in taken:
                connection.settimeout(5)
                ended.append(connection.recv(10))
                connection.close()

        with (
            socket.create_server(("127.0.0.1", 0), backlog=300) as server,
            subprocess.Popen(
                [sys.executable, "-c", eager, script, "proxy"],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                bufsize=1,
            ) as proxy,
        ):
            server.settimeout(5)
            port = int(proxy.stdout.readline().split()[0])
            proxy.stdin.write(f"database port {server.getsockname()[1]}\n")
            self.assertEqual(proxy.stdout.readline(), "ok\n")
            thread = threading.Thread(target=silent, args=(server,))
            thread.start()
            for _ in range(300):
                with socket.create_connection(("127.0.0.1", port)) as shop:
                    shop.sendall(b"ask")
            thread.join()
            # Port 0 stands for a server that is down.
            proxy.stdin.write("database port 0\n")
            self.assertEqual(proxy.stdout.readline(), "ok\n")
            with socket.create_connection(("127.0.0.1", port), timeout=5) as shop:
                self.assertEqual(shop.recv(10), b"")
            _, errors = proxy.communicate(timeout=10)
        self.assertEqual(ended, [b"ask"] * 300)
        self.assertEqual(errors, "")


class Restart(unittest.IsolatedAsyncioTestCase):
    async def test_the_proxy_refuses_while_the_server_is_down(self):
        """Another program may get the port that Docker frees."""
        steps = []

        async def steer(*what):
            steps.append(what)

        async def docker(command, *_, **__):
            steps.append(command)

        async def published():
            return 4321

        container = mock.Mock(published=published)
        run = mock.Mock(steer=steer, database=container)
        run.load.run = mock.AsyncMock()
        with mock.patch.object(soak, "docker", docker):
            await soak.Faults(run, 1).restart_database("kill", 0)
        self.assertEqual(
            steps, [("database", "port", 0), "kill", "start", ("database", "port", 4321)]
        )


class Process(unittest.TestCase):
    def test_swapped_memory_counts(self):
        status = "VmRSS: 30 kB\nRssAnon: 10 kB\nVmSwap: 7 kB\nThreads: 5\n"
        with mock.patch.object(Path, "read_text", return_value=status):
            self.assertEqual(soak.status_of(os.getpid())["memory"], 17 * 1024)


FAKE_DOCKER = """#!/usr/bin/env python3
# Keeps containers as files. `run` creates its container late, as Docker does
# when a stop arrives early.
import os, pathlib, sys, time
containers = pathlib.Path(os.environ["CONTAINERS"])
command, *rest = sys.argv[1:]
if command == "run":
    (containers.parent / "running").touch()
    time.sleep(1)
    name = next(word[7:] for word in rest if word.startswith("--name="))
    label = next(word[8:] for word in rest if word.startswith("--label="))
    (containers / name).write_text(label)
elif command == "ps":
    label = next(word[15:] for word in rest if word.startswith("--filter=label="))
    print(*(path.name for path in containers.iterdir() if path.read_text() == label))
elif command == "rm":
    (containers.parent / "removing").touch()
    time.sleep(0.5)
    for name in rest:
        if not name.startswith("-"):
            (containers / name).unlink()
elif command != "image":
    sys.exit(1)
"""


class Cleanup(unittest.TestCase):
    """The whole driver with a stand-in for Docker."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.work = Path(directory.name)
        self.containers = self.work / "containers"
        self.containers.mkdir()
        (self.containers / "of-another-run").write_text(f"{soak.LABEL}=other")
        docker = self.work / "docker"
        docker.write_text(FAKE_DOCKER)
        docker.chmod(0o755)

    def start(self):
        return subprocess.Popen(
            [sys.executable, soak.__file__, "1s", "--output", self.work / "out", "--program", "/"],
            env=os.environ
            | {"PATH": f"{self.work}:{os.environ['PATH']}", "CONTAINERS": str(self.containers)},
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )

    def wait_for(self, name):
        give_up = time.monotonic() + 20
        while not (self.work / name).exists():
            self.assertLess(time.monotonic(), give_up, f"no {name}")
            time.sleep(0.01)

    def left(self):
        return [path.name for path in self.containers.iterdir()]

    def test_a_stop_while_containers_are_created(self):
        driver = self.start()
        self.wait_for("running")
        driver.send_signal(signal.SIGTERM)
        self.wait_for("removing")
        # Impatience does not interrupt the cleanup.
        driver.send_signal(signal.SIGINT)
        driver.send_signal(signal.SIGTERM)
        out, _ = driver.communicate(timeout=60)
        self.assertIn("interrupted", out)
        self.assertEqual(driver.returncode, 2)
        self.assertEqual(self.left(), ["of-another-run"])

    def test_results_that_cannot_be_written(self):
        # A directory in the place of the summary.
        (self.work / "out/summary.json").mkdir(parents=True)
        driver = self.start()
        self.wait_for("running")
        driver.send_signal(signal.SIGTERM)
        _, errors = driver.communicate(timeout=60)
        self.assertIn("cannot be written", errors)
        self.assertEqual(driver.returncode, 2)
        self.assertEqual(self.left(), ["of-another-run"])


class Memory(unittest.TestCase):
    """Runs of 900 cycles, about six hours, unless a test says otherwise."""

    def problems(self, values):
        return soak.judge_memory([round(value) for value in values], 15_000 * len(values))[1]

    def noise(self, seed, size=MEBIBYTE / 4):
        rng = random.Random(seed)
        return [2 * MEBIBYTE + rng.uniform(0, size) for _ in range(900)]

    def test_no_values_and_few_values(self):
        self.assertEqual(self.problems([]), [])
        self.assertEqual(self.problems([MEBIBYTE, 2 * MEBIBYTE, 3 * MEBIBYTE]), [])

    def test_noise_is_not_growth(self):
        for seed in range(20):
            self.assertEqual(self.problems(self.noise(seed)), [])
            self.assertEqual(self.problems(self.noise(seed, 4 * MEBIBYTE)), [])

    def test_steps_to_a_plateau_are_not_growth(self):
        steps = [2 * MEBIBYTE] * 50 + [4 * MEBIBYTE] * 150 + [5 * MEBIBYTE] * 700
        self.assertEqual(self.problems(steps), [])
        late = [2 * MEBIBYTE] * 800 + [4 * MEBIBYTE] * 100
        self.assertEqual(self.problems(late), [])

    def test_a_slow_leak(self):
        for seed in range(20):
            leak = [value + cycle * 3000 for cycle, value in enumerate(self.noise(seed))]
            self.assertIn("keeps growing", self.problems(leak)[0])

    def test_a_leak_in_one_fault_of_seven(self):
        leak = [value + cycle // 7 * 21_000 for cycle, value in enumerate(self.noise(1))]
        self.assertIn("keeps growing", self.problems(leak)[0])

    def test_a_leak_in_a_short_run(self):
        leak = [2 * MEBIBYTE + cycle * 200_000 for cycle in range(25)]
        self.assertIn("keeps growing", " ".join(self.problems(leak)))

    def test_a_walk_without_a_leak(self):
        """Chance alone stays within the allowance, even in the worst case.

        These are the steps in KiB between cycles of two clean runs. Real
        memory comes back after many of them. Here each is drawn on its own,
        up or down, so that nothing brings the memory back.
        """
        steps = [4, 4, 76, 4, 4, 24, 24, 32, 24, 24, 24, 24, 24] + [0] * 27
        rng = random.Random(1)
        walks = []
        for _ in range(40):
            walk = [2 * MEBIBYTE]
            while len(walk) < 450:
                walk.append(walk[-1] + rng.choice(steps) * rng.choice([-1024, 1024]))
            walks.append(walk)
        bounds = [soak.growth_by_chance(walk) for walk in walks]
        self.assertLess(soak.median(bounds), soak.MEMORY_ALLOWANCE)
        beyond = sum(soak.growth(walk) > bound for walk, bound in zip(walks, bounds))
        self.assertLessEqual(beyond, 2)

    def test_a_jump_beyond_the_band(self):
        self.assertIn("went from", self.problems([2 * MEBIBYTE] * 5 + [11 * MEBIBYTE])[0])


class Repeatable(unittest.TestCase):
    def test_a_seed_gives_the_same_faults(self):
        first, second = (soak.Faults(None, 7) for _ in range(2))
        faults = [first.next() for _ in range(28)]
        self.assertEqual(faults, [second.next() for _ in range(28)])
        for start in range(0, 28, 7):
            names = [name for name, _ in faults[start : start + 7]]
            self.assertEqual(sorted(names), sorted(soak.Faults.names))


if __name__ == "__main__":
    unittest.main()
