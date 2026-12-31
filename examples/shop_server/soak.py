#!/usr/bin/env python3
"""Runs the shop server for hours under load and faults, and checks it.

    examples/shop_server/soak.py 6h --output DIR [--postgres PACKAGE --redis PACKAGE]

The two options name checkouts of the client packages; without them, the
versions in plenty.toml are fetched. Needs Linux, Docker and Python 3.11.
PLENTY names the compiler (default: plenty).

book/src/development/database-soak.md explains the checks and the results.
"""

import argparse
import asyncio
from collections import Counter, deque
from contextlib import suppress
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import random
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
POSTGRES_IMAGE = "postgres:19.0-alpine3.25"
REDIS_IMAGE = "redis:8.12.2-alpine3.23"
PASSWORD = "plenty-test"

# The shop's own limits, from pool_limits() in the client packages.
POOL_CONNECTIONS = 16

STEADY_SECONDS = 5
WARM_UP_SECONDS = 20
# A request that starts this long after the end of a fault must succeed.
RECOVERY_SECONDS = 5
# Load continues for this long after a fault, which leaves time to see that
# the recovery lasts.
AFTER_SECONDS = 10
# Without load, everything must be back at its baseline within this time.
SETTLE_SECONDS = 15
REQUEST_SECONDS = 15

BROWSED = 200
HOT = 4
HOT_AMOUNT = 1_000_000
SCARCE = 20
SCARCE_AMOUNT = 5
SINGLES = 40_000
# More than one, so that a repeated sale finds something to sell.
SINGLE_AMOUNT = 5

MEBIBYTE = 1 << 20
# At rest, the shop may never hold this much more than after the first cycle.
MEMORY_BAND = 8 * MEBIBYTE
# Growth over the second half of the run that is not called a leak.
MEMORY_ALLOWANCE = 1 * MEBIBYTE

MAX_PROBLEMS = 100
MAX_FAILURES = 10_000


# ---- Rules: pure functions, tested by scripts/test_shop_soak.py ----


@dataclass
class Tally:
    """What the clients know about the sales of one item."""

    confirmed: int = 0  # answered "sold"
    refused: int = 0  # answered "none left"
    unknown: int = 0  # sent, but no answer or an error


def reconcile(stocked, tallies, amounts, sales):
    """Compares the clients' record with the database.

    `stocked` and `amounts` map items to their amounts before and after, and
    `sales` maps items to rows in the sales table. Returns the problems and
    how many sales of unknown result took place.
    """
    problems = []
    happened = 0
    for item in sorted(stocked.keys() | amounts.keys() | sales.keys() | tallies.keys()):
        tally = tallies.get(item, Tally())
        sold = sales.get(item, 0)
        if item not in stocked or item not in amounts:
            problems.append(f"{item}: {sold} sales of an item that was not in stock")
            continue
        if sold < tally.confirmed:
            problems.append(f"{item}: lost sale, {tally.confirmed} confirmed but {sold} recorded")
        elif sold > tally.confirmed + tally.unknown:
            problems.append(
                f"{item}: repeated sale, {sold} recorded but {tally.confirmed} confirmed"
                f" and {tally.unknown} unknown"
            )
        else:
            happened += sold - tally.confirmed
        if stocked[item] - amounts[item] != sold or amounts[item] < 0:
            problems.append(
                f"{item}: {sold} sales recorded, but the amount went from"
                f" {stocked[item]} to {amounts[item]}"
            )
        if tally.refused and amounts[item] != 0:
            problems.append(f"{item}: refused as sold out with {amounts[item]} left")
    return problems, happened


def median(values):
    ordered = sorted(values)
    middle = len(ordered) // 2
    if len(ordered) % 2:
        return ordered[middle]
    return (ordered[middle - 1] + ordered[middle]) / 2


# Fewer values than this cannot show a trend.
TREND_VALUES = 8


@dataclass
class Trend:
    growth: float  # over the judged part, from the median slope
    rising: float  # share of pairs that rise minus share that fall, -1 to 1
    significant: bool


def trend(values):
    """The trend of evenly spaced values, by Mann-Kendall and Theil-Sen.

    Both look at every pair of values, so single jumps and outliers count
    little. `significant` means that chance gives such a rise in fewer than 1
    of 1,000 runs.
    """
    n = len(values)
    if n < TREND_VALUES:
        return Trend(0.0, 0.0, False)
    slopes = [(values[j] - values[i]) / (j - i) for i in range(n) for j in range(i + 1, n)]
    score = sum((slope > 0) - (slope < 0) for slope in slopes)
    ties = sum(count * (count - 1) * (2 * count + 5) for count in Counter(values).values())
    variance = (n * (n - 1) * (2 * n + 5) - ties) / 18
    deviations = (score - 1) / variance**0.5 if score > 0 else 0.0
    return Trend(median(slopes) * (n - 1), score / len(slopes), deviations > 3.09)


def judge_memory(values, requests):
    """Judges the memory at rest after each cycle: a summary and the problems.

    `requests` is the number of requests in the whole run. A leak grows for
    as long as the shop works. An allocator reaches a plateau, so only the
    second half is judged for growth, which must be both beyond chance and
    larger than the allowance.
    """
    judged = values[len(values) // 2 :]
    found = trend(judged)
    summary = {
        "cycles": len(values),
        "judged_cycles": len(judged),
        "first": values[0] if values else None,
        "highest": max(values, default=None),
        "last": values[-1] if values else None,
        "growth": round(found.growth),
        "rising": round(found.rising, 3),
        "significant": found.significant,
    }
    if len(judged) >= TREND_VALUES:
        # What a steady leak must lose for each request to be seen here.
        judged_requests = requests * (len(judged) - 1) / len(values)
        summary["detectable_bytes_per_request"] = round(MEMORY_ALLOWANCE / judged_requests, 3)
    problems = []
    if values and max(values) - values[0] > MEMORY_BAND:
        problems.append(f"memory at rest went from {values[0]} to {max(values)} bytes")
    if found.significant and found.growth > MEMORY_ALLOWANCE:
        problems.append(
            f"memory at rest keeps growing: {found.growth:.0f} bytes"
            f" over the last {len(judged)} cycles"
        )
    return summary, problems


# ---- The proxy, a process of its own ----


async def proxy():
    """Forwards to the database and the cache, and delays their replies.

    Prints its two ports, then obeys lines on standard input: `NAME port N`
    and `NAME delay SECONDS`. Ends with its standard input.
    """
    loop = asyncio.get_running_loop()
    state = {name: {"port": 0, "delay": 0.0} for name in ("database", "cache")}

    async def forward(reader, writer, server=None):
        waiting = asyncio.Queue(64)

        async def deliver():
            while True:
                due, data = await waiting.get()
                await asyncio.sleep(max(0, due - loop.time()))
                if not data:
                    writer.write_eof()
                    return
                writer.write(data)
                await writer.drain()

        async def collect():
            while True:
                data = await reader.read(65536)
                delay = server["delay"] if server else 0
                await waiting.put((loop.time() + delay, data))
                if not data:
                    return

        async with asyncio.TaskGroup() as group:
            group.create_task(deliver())
            group.create_task(collect())

    def accept(server):
        async def serve(reader, writer):
            upstream = None
            with suppress(OSError, ExceptionGroup):
                from_server, upstream = await asyncio.open_connection("127.0.0.1", server["port"])
                async with asyncio.TaskGroup() as group:
                    group.create_task(forward(reader, upstream))
                    group.create_task(forward(from_server, writer, server))
            # An error on one side ends both.
            for end in (writer, upstream):
                if end:
                    end.transport.abort() if end.transport.is_closing() else end.close()

        return serve

    servers = [
        await asyncio.start_server(accept(entry), "127.0.0.1", 0) for entry in state.values()
    ]
    print(*(server.sockets[0].getsockname()[1] for server in servers), flush=True)
    commands = asyncio.StreamReader()
    await loop.connect_read_pipe(lambda: asyncio.StreamReaderProtocol(commands), sys.stdin)
    while line := await commands.readline():
        name, what, value = line.decode().split()
        state[name][what] = float(value) if what == "delay" else int(value)
        print("ok", flush=True)
    os._exit(0)


# ---- Processes ----


class SoakError(Exception):
    """The soak itself cannot go on, which says nothing about the shop."""


async def start(*command, **options):
    # In a session of its own, a Ctrl-C at the terminal reaches only the driver.
    return await asyncio.create_subprocess_exec(
        *map(str, command), start_new_session=True, **options
    )


async def docker(*arguments, text="", seconds=60):
    process = await start(
        "docker",
        *arguments,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        async with asyncio.timeout(seconds):
            out, errors = await process.communicate(text.encode())
    except TimeoutError:
        process.kill()
        raise SoakError(f"docker {arguments[0]}: no answer in {seconds} s") from None
    if process.returncode:
        raise SoakError(f"docker {' '.join(map(str, arguments))}: {errors.decode()[-500:]}")
    return out.decode()


class Container:
    def __init__(self, name, port, ready):
        self.name = name
        self.port = port
        self.ready = ready

    async def run(self, image, options=(), command=()):
        await docker(
            "run",
            "--detach",
            f"--name={self.name}",
            "--label=plenty-shop-soak",
            f"--publish=127.0.0.1::{self.port}",
            "--log-driver=json-file",
            "--log-opt=max-size=5m",
            "--log-opt=max-file=1",
            *options,
            image,
            *command,
            seconds=600,
        )
        return await self.published()

    async def published(self):
        """Waits until the server answers. Docker may have changed its port."""
        give_up = time.monotonic() + 60
        while True:
            try:
                await docker("exec", self.name, *self.ready)
                return int((await docker("port", self.name, f"{self.port}/tcp")).split(":")[-1])
            except SoakError:
                if time.monotonic() > give_up:
                    raise
            await asyncio.sleep(0.1)


class Database(Container):
    def __init__(self, name):
        # The first start listens only on a Unix socket while it initializes.
        super().__init__(name, 5432, ("pg_isready", "--quiet", "--host", "127.0.0.1"))

    async def query(self, sql):
        out = await docker(
            "exec",
            "--interactive",
            "--env=PGAPPNAME=soak",
            self.name,
            *("psql", "--username=shop", "--quiet", "--tuples-only", "--no-align"),
            "--set=ON_ERROR_STOP=1",
            text=sql,
        )
        return [line.split("|") for line in out.splitlines()]


OTHER_SESSIONS = (
    "from pg_stat_activity where backend_type = 'client backend' and application_name <> 'soak'"
)


def status_of(pid):
    """Memory in bytes, threads and descriptors of a process, from /proc."""
    status = Path(f"/proc/{pid}/status").read_text()
    fields = dict(re.findall(r"^(\w+):\s+(\d+)", status, re.MULTILINE))
    return {
        "resident": int(fields["VmRSS"]) * 1024,
        "anonymous": int(fields["RssAnon"]) * 1024,
        "threads": int(fields["Threads"]),
        "descriptors": len(os.listdir(f"/proc/{pid}/fd")),
    }


class Shop:
    """The server under test and the reports that it prints."""

    def __init__(self, process, port):
        self.process = process
        self.port = port
        self.output = deque(maxlen=200)
        self.reports = 0
        self.report = {}
        self.ended = asyncio.create_task(self.watch())
        self.readers = [
            asyncio.create_task(self.read(process.stdout)),
            asyncio.create_task(self.read(process.stderr)),
        ]

    async def watch(self):
        raise ShopFailed(f"the shop ended with status {await self.process.wait()}")

    async def read(self, stream):
        partial = {}
        while line := (await stream.readline()).decode(errors="replace"):
            name, *words = line.split() or [""]
            if name not in ("database", "cache") or len(words) % 2:
                self.output.append(line[:500])
                continue
            for key, value in zip(words[::2], words[1::2]):
                partial[f"{name}_{key}"] = int(value)
            if name == "cache":
                self.report, partial = partial, {}
                self.reports += 1

    async def sample(self):
        """Actors, including the one that answers this, then the rest."""
        connection = Connection(self.port)
        try:
            async with asyncio.timeout(REQUEST_SECONDS):
                await connection.open()
                _, body = await connection.ask("GET", "-/actors")
            _, heaps, _, used = body.split()
            actors = {"actor_heaps": int(heaps), "actor_bytes": int(used)}
        except (OSError, EOFError, TimeoutError, ValueError):
            raise ShopFailed(
                f"no sample from the shop, exit status {self.process.returncode}"
            ) from None
        finally:
            connection.close()
        # The reports that arrive from now on do not count this connection.
        seen = self.reports
        try:
            async with asyncio.timeout(REQUEST_SECONDS):
                while self.reports < seen + 2:
                    await asyncio.sleep(0.05)
            return status_of(self.process.pid) | self.report | actors
        except (OSError, KeyError, TimeoutError):
            raise ShopFailed(
                f"no sample from the shop, exit status {self.process.returncode}"
            ) from None


class ShopFailed(Exception):
    """The server ended by itself or does not answer, which ends the soak."""


# ---- Load ----


@dataclass
class Cycle:
    """The items, the clients' record and the samples between two purges."""

    number: int
    stocked: dict = field(default_factory=dict)
    tallies: dict = field(default_factory=dict)
    singles: int = 0
    answers: Counter = field(default_factory=Counter)
    # Start times of requests that failed, with the reason.
    failures: list = field(default_factory=list)
    problems: list = field(default_factory=list)
    peaks: Counter = field(default_factory=Counter)
    lag: float = 0.0
    fault: str = "none"
    # Requests may fail if they end after `begun` and start before `ended`
    # plus the recovery time.
    may_fail: bool = False
    begun: float = float("inf")
    ended: float = float("inf")

    def __post_init__(self):
        name = f"c{self.number}"
        self.stocked |= {f"{name}-browsed{n}": 1000 + n for n in range(BROWSED)}
        self.stocked |= {f"{name}-hot{n}": HOT_AMOUNT for n in range(HOT)}
        self.stocked |= {f"{name}-scarce{n}": SCARCE_AMOUNT for n in range(SCARCE)}
        self.stocked |= {f"{name}-single{n}": SINGLE_AMOUNT for n in range(SINGLES)}

    def tally(self, item):
        return self.tallies.setdefault(item, Tally())

    def next_request(self, rng):
        """GETs of fixed amounts and hot items; sales of items that one, many
        and too many clients want."""
        name = f"c{self.number}"
        kind = rng.random()
        if kind < 0.35:
            return "GET", f"{name}-browsed{rng.randrange(BROWSED)}"
        if kind < 0.45:
            return "GET", f"{name}-hot{rng.randrange(HOT)}"
        if kind < 0.55:
            return "POST", f"{name}-hot{rng.randrange(HOT)}"
        if kind < 0.60:
            return "POST", f"{name}-scarce{rng.randrange(SCARCE)}"
        self.singles += 1
        if self.singles > SINGLES:
            raise SoakError("more sales than items: lower --clients or raise --pause")
        return "POST", f"{name}-single{self.singles - 1}"

    def failed(self, started, ended, reason):
        self.answers[reason] += 1
        self.failures.append((started, ended, reason))
        # Every fault leaves far fewer, and the list must not grow for ever.
        if len(self.failures) > MAX_FAILURES:
            raise ShopFailed(f"more than {MAX_FAILURES} requests failed, the last with {reason}")

    def answered(self, method, item, status, body):
        """Notes an answer other than an error, or returns False."""
        if method == "GET" and status == 200:
            left = re.fullmatch(rb"(\d+) left\n", body)
            amount = int(left[1]) if left else -1
            fixed = "-browsed" in item
            if amount != self.stocked[item] if fixed else not 0 <= amount <= HOT_AMOUNT:
                self.problems.append(f"{item}: wrong answer {body[:100]!r}")
        elif method == "POST" and (status, body) == (200, b"sold\n"):
            self.tally(item).confirmed += 1
        elif method == "POST" and (status, body) == (409, b"none left\n"):
            self.tally(item).refused += 1
        else:
            return False
        self.answers[f"{method} {status}"] += 1
        return True

    def judge_failures(self):
        """The time to recover; adds failures outside the fault to the problems."""
        recovery = 0.0
        for started, ended, reason in self.failures:
            if self.may_fail and ended >= self.begun and started < self.ended + RECOVERY_SECONDS:
                recovery = max(recovery, started - self.ended)
            else:
                when = f"{started - self.begun:.1f} s after the start of the fault"
                if self.begun == float("inf"):
                    when = "with no fault"
                self.problems.append(f"a request failed {when}: {reason}")
        return recovery


class Connection:
    """A keep-alive HTTP connection."""

    def __init__(self, port):
        self.port = port
        self.reader = self.writer = None

    async def open(self):
        if self.writer is None:
            self.reader, self.writer = await asyncio.open_connection("127.0.0.1", self.port)

    def close(self, reset=False):
        if self.writer is not None:
            if reset:
                # Fails if the connection has already been reset.
                with suppress(OSError):
                    self.writer.get_extra_info("socket").setsockopt(
                        socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0)
                    )
            self.writer.transport.abort() if reset else self.writer.close()
            self.reader = self.writer = None

    async def ask(self, method, item):
        self.writer.write(request_text(method, item))
        head = await self.reader.readuntil(b"\r\n\r\n")
        lines = head.decode("latin-1").lower().split("\r\n")
        fields = dict(line.split(": ", 1) for line in lines[1:] if line)
        body = await self.reader.readexactly(int(fields.get("content-length", 0)))
        if fields.get("connection") == "close":
            self.close()
        return int(lines[0].split()[1]), body


def request_text(method, item):
    length = "Content-Length: 0\r\n" if method == "POST" else ""
    return f"{method} /{item} HTTP/1.1\r\nHost: shop\r\n{length}\r\n".encode()


class Load:
    """Clients that ask, wait for the answer, pause and ask again."""

    def __init__(self, shop, clients, pause, seed):
        self.shop = shop
        self.port = shop.port
        self.pause = pause
        self.seed = seed
        self.rngs = [random.Random(f"{seed} client {n}") for n in range(clients)]
        self.tasks = []
        self.running = False

    def begin(self, cycle):
        self.running = True
        self.tasks = [asyncio.create_task(self.client(cycle, rng)) for rng in self.rngs]

    async def end(self):
        """Lets every client finish its request, so that no answer is lost."""
        self.running = False
        await asyncio.gather(*self.tasks)
        self.tasks = []

    async def abandon(self):
        for task in self.tasks:
            task.cancel()
        await asyncio.gather(*self.tasks, return_exceptions=True)
        self.tasks = []

    async def run(self, seconds):
        """Waits while clients work, and passes on an error of a client."""
        if not self.tasks:
            raise SoakError("no clients are running")
        done, _ = await asyncio.wait(
            [*self.tasks, self.shop.ended], timeout=seconds, return_when=asyncio.FIRST_EXCEPTION
        )
        for task in done:
            task.result()

    async def client(self, cycle, rng):
        connection = Connection(self.port)
        try:
            left = 0
            while self.running:
                if left == 0:
                    connection.close()
                    left = rng.randint(1, 200)
                left -= 1
                await self.one(cycle, connection, *cycle.next_request(rng))
                await asyncio.sleep(rng.uniform(0, 2 * self.pause))
        finally:
            connection.close()

    async def one(self, cycle, connection, method, item):
        started = time.monotonic()
        sent = False
        try:
            async with asyncio.timeout(REQUEST_SECONDS):
                await connection.open()
                sent = True
                status, body = await connection.ask(method, item)
            if cycle.answered(method, item, status, body):
                return
            reason = f"{method} {status}"
        except (OSError, EOFError, TimeoutError) as error:
            connection.close(reset=True)
            reason = f"{method} {type(error).__name__}"
        if sent and method == "POST":
            cycle.tally(item).unknown += 1
        cycle.failed(started, time.monotonic(), reason)

    def add_leavers(self, cycle, clients, seconds):
        until = time.monotonic() + seconds
        for n in range(clients):
            rng = random.Random(f"{self.seed} cycle {cycle.number} leaver {n}")
            self.tasks.append(asyncio.create_task(self.leave_early(cycle, rng, until)))

    async def leave_early(self, cycle, rng, until):
        """Clients that break off: within the head, or before the answer."""
        while time.monotonic() < until:
            connection = Connection(self.port)
            method, item = cycle.next_request(rng)
            text = request_text(method, item)
            whole = rng.random() < 0.75
            try:
                async with asyncio.timeout(REQUEST_SECONDS):
                    await connection.open()
                    connection.writer.write(text if whole else text[: rng.randrange(1, len(text))])
                    await connection.writer.drain()
                    await asyncio.sleep(rng.uniform(0, 0.03))
                cycle.answers[f"{method} left {'waiting' if whole else 'in the head'}"] += 1
            except (OSError, TimeoutError) as error:
                cycle.failed(started := time.monotonic(), started, f"leaving: {error!r}")
            connection.close(reset=rng.random() < 0.5)
            # An incomplete request must never sell anything.
            if whole and method == "POST":
                cycle.tally(item).unknown += 1


# ---- Faults ----


class Faults:
    """Each method runs one fault and returns when its cause has gone.

    `may_fail` lists the faults during which requests may fail. The others
    must not disturb anyone: the shop works without Redis, and one client does
    not feel that another leaves.
    """

    may_fail = {"restart_database", "slow_database", "silent_database", "kill_sessions"}
    names = [
        "restart_database",
        "restart_cache",
        "leave_early",
        "slow_database",
        "silent_database",
        "slow_cache",
        "kill_sessions",
    ]

    def __init__(self, soak, seed):
        self.soak = soak
        self.rng = random.Random(f"{seed} faults")
        self.coming = []

    def next(self):
        """Every fault once, in random order, before any comes again."""
        if not self.coming:
            self.coming = self.rng.sample(self.names, len(self.names))
        name = self.coming.pop()
        # Drawn here, so that the order and details depend only on the seed.
        details = {
            "restart_database": lambda: self.restart_details(),
            "restart_cache": lambda: self.restart_details(),
            # The sales of clients that left still run. With twice as many, they
            # reach the server's limit of 256 connections, and it refuses more.
            "leave_early": lambda: {"clients": self.rng.randint(4, 12)},
            "slow_database": lambda: {"delay": self.rng.choice([0.02, 0.1, 0.4])},
            "silent_database": lambda: {"delay": 3.0},
            "slow_cache": lambda: {"delay": self.rng.choice([0.05, 0.5])},
            "kill_sessions": lambda: {"times": self.rng.randint(3, 8)},
        }[name]()
        return name, details

    def restart_details(self):
        return {
            "how": self.rng.choice(["stop", "kill"]),
            "down": round(self.rng.uniform(0, 4), 1),
        }

    async def restart(self, name, container, how, down):
        await docker(*(["stop", "--time=10"] if how == "stop" else ["kill"]), container.name)
        await self.soak.load.run(down)
        await docker("start", container.name)
        await self.soak.steer(name, "port", await container.published())

    async def restart_database(self, how, down):
        await self.restart("database", self.soak.database, how, down)

    async def restart_cache(self, how, down):
        await self.restart("cache", self.soak.cache, how, down)

    async def delayed(self, name, delay):
        await self.soak.steer(name, "delay", delay)
        await self.soak.load.run(6)
        await self.soak.steer(name, "delay", 0)
        # The last delayed reply is still on its way.
        await self.soak.load.run(delay)

    async def slow_database(self, delay):
        await self.delayed("database", delay)

    async def silent_database(self, delay):
        await self.delayed("database", delay)

    async def slow_cache(self, delay):
        await self.delayed("cache", delay)

    async def kill_sessions(self, times):
        # Slower statements leave more to interrupt.
        await self.soak.steer("database", "delay", 0.01)
        for _ in range(times):
            await self.soak.database.query(f"select pg_terminate_backend(pid) {OTHER_SESSIONS}")
            await self.soak.load.run(0.5)
        await self.soak.steer("database", "delay", 0)

    async def leave_early(self, clients):
        await self.soak.steer("database", "delay", 0.005)
        self.soak.load.add_leavers(self.soak.cycle, clients, seconds=6)
        await self.soak.load.run(6.5)
        await self.soak.steer("database", "delay", 0)


# ---- The soak ----


class Soak:
    def __init__(self, options, program, names):
        self.options = options
        self.program = program
        self.database = Database(names[0])
        self.cache = Container(names[1], 6379, ("redis-cli", "ping"))
        self.faults = Faults(self, options.seed)
        self.proxy = self.shop = self.load = self.cycle = None
        self.baseline = {}
        # Anonymous memory without load, one value for each cycle.
        self.memory = []
        self.totals = Counter()
        self.answers = Counter()
        self.problems = []
        self.problem_count = 0
        # Why the soak itself could not go on.
        self.error = None
        self.fault_counts = Counter()
        self.slowest = {"recovery": 0.0, "settling": 0.0, "lag": 0.0}
        self.began = time.time()
        self.cycles_file = (options.output / "cycles.jsonl").open("w", buffering=1)

    async def steer(self, *command):
        self.proxy.stdin.write((" ".join(map(str, command)) + "\n").encode())
        async with asyncio.timeout(10):
            if (await self.proxy.stdout.readline()).strip() != b"ok":
                raise SoakError("the proxy ended")

    def problem(self, text):
        self.problem_count += 1
        if len(self.problems) < MAX_PROBLEMS:
            self.problems.append(text)
            print(f"PROBLEM {text}", flush=True)

    async def set_up(self):
        database_port, cache_port = await asyncio.gather(
            # A killed process loses nothing that it wrote, only a crashed
            # machine does. So fsync proves nothing here, and a busy disk
            # would look like a slow database.
            self.database.run(
                POSTGRES_IMAGE,
                ["--env=POSTGRES_USER=shop", f"--env=POSTGRES_PASSWORD={PASSWORD}"],
                ["-c", "fsync=off", "-c", "max_wal_size=256MB"],
            ),
            self.cache.run(
                REDIS_IMAGE, command=["redis-server", "--save", "", "--appendonly", "no"]
            ),
        )
        await self.database.query((HERE / "schema.sql").read_text())
        self.proxy = await start(
            sys.executable, __file__, "proxy", stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        ports = (await self.proxy.stdout.readline()).split()
        await self.steer("database", "port", database_port)
        await self.steer("cache", "port", cache_port)
        with socket.create_server(("127.0.0.1", 0)) as free:
            port = free.getsockname()[1]
        process = await start(
            self.program,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=os.environ
            | {
                "SHOP_PORT": str(port),
                "SHOP_DATABASE_PORT": ports[0].decode(),
                "SHOP_CACHE_PORT": ports[1].decode(),
                "SHOP_DATABASE_PASSWORD": PASSWORD,
                "SHOP_REPORT_SECONDS": "1",
            },
        )
        self.shop = Shop(process, port)
        give_up = time.monotonic() + 10
        while self.shop.reports == 0:
            if time.monotonic() > give_up or process.returncode is not None:
                raise SoakError(f"the shop did not start: {''.join(self.shop.output)}")
            await asyncio.sleep(0.1)
        self.load = Load(self.shop, self.options.clients, self.options.pause, self.options.seed)

    async def stock_up(self):
        """New items for the next cycle, under names that no cache holds."""
        self.cycle = cycle = Cycle(self.totals["cycles"])
        name = f"c{cycle.number}"
        groups = [
            (f"{name}-browsed", BROWSED, "1000 + n"),
            (f"{name}-hot", HOT, HOT_AMOUNT),
            (f"{name}-scarce", SCARCE, SCARCE_AMOUNT),
            (f"{name}-single", SINGLES, SINGLE_AMOUNT),
        ]
        await self.database.query(
            "truncate stock, sales;"
            + "".join(
                f"insert into stock select '{prefix}' || n, {amount}"
                f" from generate_series(0, {count - 1}) n;"
                for prefix, count, amount in groups
            )
            + "analyze stock;"
        )

    async def watch(self, cycle):
        """Peaks under load."""
        while True:
            for key, value in (await self.shop.sample()).items():
                cycle.peaks[key] = max(cycle.peaks[key], value)

    async def clock(self, cycle):
        """How late this process itself runs, which delays its requests."""
        while True:
            due = time.monotonic() + 0.1
            await asyncio.sleep(0.1)
            cycle.lag = max(cycle.lag, time.monotonic() - due)

    def differences(self, now, sessions, busy, cache_clients):
        """What is not as it was at the baseline. All of these are exact."""
        idle = now["database_idle"] + now["cache_idle"]
        found = {
            f"{pool} {what}": now[f"{pool}_{what}"]
            for pool in ("database", "cache")
            for what in ("lent", "waiting", "side")
            if now[f"{pool}_{what}"]
        }
        now["other_descriptors"] = now["descriptors"] - idle
        for key in ("other_descriptors", "threads", "actor_heaps", "actor_bytes"):
            if now[key] != self.baseline.get(key, now[key]):
                found[key] = f"{now[key]}, at first {self.baseline[key]}"
        for pool, open_there in (("database", sessions), ("cache", cache_clients)):
            # The server may have closed a connection that the pool keeps, but
            # the pool must know every connection that the server keeps.
            if not open_there <= now[f"{pool}_idle"] <= POOL_CONNECTIONS:
                found[f"{pool} connections"] = (
                    f"{open_there} at the server, {now[f'{pool}_idle']} in the pool"
                )
        if busy:
            found["sessions at work"] = busy
        return found

    async def settle(self):
        """Waits without load until nothing is in use. Returns the sample."""
        began = time.monotonic()
        while True:
            now = await self.shop.sample()
            sessions, busy = map(
                int,
                (
                    await self.database.query(
                        "select count(*), count(*) filter (where state <> 'idle')" + OTHER_SESSIONS
                    )
                )[0],
            )
            clients = await docker("exec", self.cache.name, "redis-cli", "client", "list")
            # redis-cli lists itself.
            found = self.differences(now, sessions, busy, len(clients.splitlines()) - 1)
            took = time.monotonic() - began
            if not found or took > SETTLE_SECONDS:
                for name, value in found.items():
                    self.problem(
                        f"cycle {self.cycle.number} ({self.cycle.fault}):"
                        f" {name} {SETTLE_SECONDS} s after the load: {value}"
                    )
                return now, took

    async def one_cycle(self, fault=None):
        """Load, a fault, load, rest, and a comparison of the books."""
        await self.stock_up()
        cycle = self.cycle
        watchers = [
            asyncio.create_task(self.watch(cycle)),
            asyncio.create_task(self.clock(cycle)),
        ]
        began = time.monotonic()
        self.load.begin(cycle)
        details = {}
        try:
            if fault is None:
                await self.load.run(WARM_UP_SECONDS)
            else:
                cycle.fault, details = fault
                await self.load.run(STEADY_SECONDS)
                cycle.may_fail = cycle.fault in Faults.may_fail
                cycle.begun = time.monotonic()
                await getattr(self.faults, cycle.fault)(**details)
                cycle.ended = time.monotonic()
                await self.load.run(AFTER_SECONDS)
            await self.load.end()
        finally:
            await self.load.abandon()
            for watcher in watchers:
                watcher.cancel()
        for ended in await asyncio.gather(*watchers, return_exceptions=True):
            if not isinstance(ended, asyncio.CancelledError):
                raise ended
        seconds = time.monotonic() - began
        sample, settling = await self.settle()

        amounts = {item: int(n) for item, n in await self.database.query("table stock;")}
        sales = {
            item: int(n)
            for item, n in await self.database.query(
                "select item, count(*) from sales group by item;"
            )
        }
        problems, happened = reconcile(cycle.stocked, cycle.tallies, amounts, sales)
        recovery = cycle.judge_failures()
        for text in cycle.problems + problems:
            self.problem(f"cycle {cycle.number} ({cycle.fault}): {text}")

        confirmed = sum(tally.confirmed for tally in cycle.tallies.values())
        unknown = sum(tally.unknown for tally in cycle.tallies.values())
        self.totals += Counter(
            cycles=1,
            requests=cycle.answers.total(),
            confirmed_sales=confirmed,
            unknown_sales=unknown,
            unknown_sales_that_happened=happened,
            failed_requests=len(cycle.failures),
        )
        self.answers += cycle.answers
        self.fault_counts[cycle.fault] += 1
        times = {"recovery": recovery, "settling": settling, "lag": cycle.lag}
        for name, value in times.items():
            self.slowest[name] = round(max(self.slowest[name], value), 3)
        if not self.baseline:
            self.baseline = sample
        self.memory.append(sample["anonymous"])
        self.cycles_file.write(
            json.dumps(
                {
                    "cycle": cycle.number,
                    "at": round(time.time() - self.began),
                    "fault": cycle.fault,
                    **details,
                    "load_seconds": round(seconds, 1),
                    **{f"{name}_seconds": round(value, 3) for name, value in times.items()},
                    "confirmed": confirmed,
                    "unknown": unknown,
                    "unknown_happened": happened,
                    "answers": cycle.answers,
                    "at_rest": sample,
                    "peaks": cycle.peaks,
                }
            )
            + "\n"
        )
        print(
            f"{time.strftime('%H:%M:%S')} cycle {cycle.number} {cycle.fault} {details or ''}"
            f" requests {cycle.answers.total()} failed {len(cycle.failures)}"
            f" recovery {recovery:.1f} s, at rest after {settling:.1f} s with"
            f" {sample['anonymous'] / MEBIBYTE:.2f} MiB",
            flush=True,
        )

    async def shut_down(self):
        """SIGTERM must end the shop with status 0."""
        self.shop.ended.cancel()
        self.shop.process.terminate()
        try:
            async with asyncio.timeout(SETTLE_SECONDS):
                status = await self.shop.process.wait()
                await asyncio.gather(*self.shop.readers)
        except TimeoutError:
            self.problem(f"the shop did not end within {SETTLE_SECONDS} s of SIGTERM")
            return
        if status:
            self.problem(f"the shop ended with status {status}")
        served = re.search(r"^requests: (\d+)", "".join(self.shop.output), re.MULTILINE)
        if not served or int(served[1]) < sum(
            count for answer, count in self.answers.items() if re.fullmatch(r"\w+ \d+", answer)
        ):
            self.problem(f"the shop reports fewer requests than it answered: {served}")

    def write_summary(self, result):
        summary = {
            "result": result,
            "error": self.error,
            "seed": self.options.seed,
            "clients": self.options.clients,
            "pause": self.options.pause,
            "seconds": round(time.time() - self.began),
            "totals": self.totals,
            "answers": self.answers,
            "faults": self.fault_counts,
            "slowest_seconds": self.slowest,
            "baseline": self.baseline,
            "memory": judge_memory(self.memory, self.totals["requests"])[0],
            "problem_count": self.problem_count,
            "problems": self.problems,
        }
        if self.shop:
            summary["shop_output"] = list(self.shop.output)[-20:]
        path = self.options.output / "summary.json"
        partial = path.with_suffix(".partial")
        partial.write_text(json.dumps(summary, indent=2) + "\n")
        partial.replace(path)

    async def run(self):
        await self.set_up()
        try:
            await self.one_cycle()
            end = time.monotonic() + self.options.duration
            while time.monotonic() < end:
                self.write_summary("running")
                await self.one_cycle(self.faults.next())
            await self.shut_down()
        except ShopFailed as failure:
            self.problem(f"cycle {self.cycle.number} ({self.cycle.fault}): {failure}")
        for text in judge_memory(self.memory, self.totals["requests"])[1]:
            self.problem(text)
        return "failed" if self.problem_count else "passed"


def seconds_of(text):
    match = re.fullmatch(r"(\d+)([smh]?)", text)
    if not match:
        raise argparse.ArgumentTypeError("write a duration as 90s, 10m or 6h")
    return int(match[1]) * {"": 1, "s": 1, "m": 60, "h": 3600}[match[2]]


def build(options, work):
    """Builds the shop outside the source tree, as check.sh does."""
    shutil.copytree(HERE / "src", work / "src")
    manifest = (HERE / "plenty.toml").read_text()
    for name in ("postgres", "redis"):
        if path := getattr(options, name):
            manifest = re.sub(
                rf"^{name} = .*$",
                lambda _: f"{name} = {{ path = {json.dumps(str(path.resolve()))} }}",
                manifest,
                flags=re.MULTILINE,
            )
    (work / "plenty.toml").write_text(manifest)
    subprocess.run([os.environ.get("PLENTY", "plenty"), "build"], cwd=work, check=True)
    return work / "target/optimized/shop"


async def drive(soak):
    task = asyncio.current_task()
    for number in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        asyncio.get_running_loop().add_signal_handler(number, task.cancel)
    try:
        return await soak.run()
    except asyncio.CancelledError:
        return "interrupted"
    except (SoakError, ExceptionGroup, OSError, TimeoutError) as error:
        soak.error = repr(error)
        print(f"the soak cannot go on: {soak.error}", file=sys.stderr)
        return "error"
    finally:
        for number in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
            signal.signal(number, signal.SIG_IGN)
        for process in (soak.shop and soak.shop.process, soak.proxy):
            if process and process.returncode is None:
                process.kill()
                await process.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("duration", type=seconds_of, help="such as 90s, 10m or 6h")
    parser.add_argument("--output", type=Path, required=True, help="a directory for the results")
    parser.add_argument("--seed", type=int, default=1, help="chooses the faults and requests")
    parser.add_argument("--clients", type=int, default=48)
    parser.add_argument("--pause", type=float, default=0.05, help="mean seconds between requests")
    parser.add_argument("--postgres", type=Path, help="a checkout of the postgres package")
    parser.add_argument("--redis", type=Path, help="a checkout of the redis package")
    parser.add_argument("--program", type=Path, help="a shop that is already built")
    options = parser.parse_args()
    if (options.output / "cycles.jsonl").exists():
        parser.error(f"{options.output} holds the results of another run")
    options.output.mkdir(parents=True, exist_ok=True)

    result = "error"
    names = [f"plenty-shop-soak-{os.getpid()}-{kind}" for kind in ("postgres", "redis")]
    with tempfile.TemporaryDirectory(prefix="plenty-shop-soak-") as work:
        program = options.program.resolve() if options.program else build(options, Path(work))
        soak = Soak(options, program, names)
        try:
            result = asyncio.run(drive(soak))
        finally:
            soak.write_summary(result)
            # By name, because a signal may arrive before `docker run` has
            # answered with an identifier.
            subprocess.run(["docker", "rm", "--force", "--volumes", *names], capture_output=True)
    print(f"{result}: {soak.problem_count} problems, results in {options.output}")
    sys.exit({"passed": 0, "failed": 1}.get(result, 2))


if __name__ == "__main__":
    if sys.argv[1:] == ["proxy"]:
        asyncio.run(proxy())
    else:
        main()
