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
import secrets
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
import traceback

HERE = Path(__file__).resolve().parent
POSTGRES_IMAGE = "postgres:19.0-alpine3.25"
REDIS_IMAGE = "redis:8.12.2-alpine3.23"
PASSWORD = "plenty-test"
# Every container carries this label, with the identifier of its run as value.
LABEL = "plenty-shop-soak"

# The shop's own limits: its deadline, and from pool_limits() in the client
# packages, the connections and `cancel_budget`. After a deadline, the client
# takes up to that long to cancel its statement on the server.
DEADLINE_SECONDS = 2
CANCEL_SECONDS = 1
POOL_CONNECTIONS = 16

# The shop's answers when its database fails. After the first, nothing was sold.
# After the second, which only a sale gets, one item may have been.
TRY_AGAIN = (503, b"try again later\n")
MAYBE_SOLD = (500, b"the sale may have been recorded\n")

# What a busy machine may add to the times below.
SPARE_SECONDS = 1
# Every answer must come within this time.
ANSWER_SECONDS = DEADLINE_SECONDS + CANCEL_SECONDS + SPARE_SECONDS

STEADY_SECONDS = 5
WARM_UP_SECONDS = 20
# A request that starts this long after the end of a fault must succeed. Those
# that started before the end may hold all connections until their deadline has
# passed and their statements are cancelled. A request that starts later than
# CANCEL_SECONDS after the end waits longer than that.
RECOVERY_SECONDS = CANCEL_SECONDS + SPARE_SECONDS
# Load continues for this long after a fault, which leaves time to see that
# the recovery lasts.
AFTER_SECONDS = 10
# Without load, everything must be back at its baseline within this time.
SETTLE_SECONDS = 15
REQUEST_SECONDS = 15
# The baseline is what this many samples in a row show, a second or more apart.
# One sample is not enough: the actor of a connection that has just closed may
# still be there.
BASELINE_SAMPLES = 3
# A server that has not started again by then ends the soak.
RESTART_SECONDS = 300
# How often a Docker command that only reads is tried.
READ_ATTEMPTS = 5

# The clients pause for much longer than an answer takes, so the pauses set the
# rate, at most clients / pause. A quarter of that means that the mean answer
# takes three pauses: 150 ms instead of about 2. A busy machine does not cause
# that, a shop or a driver that hardly works does.
LEAST_LOAD = 1 / 4

# The server closes new connections past 256. The work of a client that left
# goes on for a while, and only the server's speed limits how much of it there
# is. So clients leave in waves of so many connections, and the next wave waits
# until only so many are left beside the other clients.
WAVE = 80
WAVE_LEFT = 20
MOST_CLIENTS = 100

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
# The line of a cycle has so many of its problems. One bad cycle can use up the
# summary's.
CYCLE_PROBLEMS = 10
# Failures that no fault explains. After so many, the soak ends.
MAX_FAILURES = 10_000

# What must rise if a fault has taken place, and by how much at least. None
# means that the value must change. All of it is seen by others than the code
# that runs the fault: the servers, the shop's pools, the proxy, the clients.
MANY = 10
EVIDENCE = {
    "restart_database": {"database_start": None, "database_opened": 1},
    "restart_cache": {"cache_start": None, "cache_opened": 1},
    "leave_early": {"left_waiting": MANY, "left_in_the_head": MANY},
    "slow_database": {"database_held": MANY},
    "silent_database": {"database_held": MANY},
    "slow_cache": {"cache_held": MANY},
    "kill_sessions": {"sessions_killed": 1, "database_opened": 1},
}


# ---- Rules: pure functions, tested by scripts/test_shop_soak.py ----


@dataclass
class Tally:
    """What the clients know about the sales of one item."""

    confirmed: int = 0  # answered "sold"
    refused: int = 0  # answered "none left"
    unknown: int = 0  # sent, but no answer, or one that does not settle it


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
                f"{item}: too many sales, {sold} recorded but {tally.confirmed} confirmed"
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


def missing_evidence(fault, before, after):
    """What should have changed during a fault, but did not."""
    missing = []
    for key, least in EVIDENCE[fault].items():
        was, now = before[key], after[key]
        if now == was if least is None else now - was < least:
            missing.append(f"no sign of the fault: {key} was {was} before and {now} after")
    return missing


def too_slow(rates, clients, pause):
    """Problems for each part of a cycle with too few answers per second."""
    least = LEAST_LOAD * clients / pause
    return [
        f"only {rate:.0f} answers/s {when}, at least {least:.0f} expected"
        for when, rate in rates.items()
        if rate < least
    ]


def too_late(slowest, lag):
    """A problem if an answer took `slowest` seconds, and the driver is not why."""
    if slowest <= ANSWER_SECONDS + lag:
        return []
    return [f"an answer took {slowest:.2f} s, at most {ANSWER_SECONDS} s allowed"]


# Fewer values than this are not judged for growth.
JUDGED_VALUES = 8


def growth(values):
    """Growth from the first to the last of evenly spaced values.

    It is the median slope between all pairs (Theil-Sen), so single peaks and
    one step count little.
    """
    n = len(values)
    if n < JUDGED_VALUES:
        return 0.0
    return (n - 1) * median(
        [(values[j] - values[i]) / (j - i) for i in range(n) for j in range(i + 1, n)]
    )


def growth_by_chance(values):
    """The growth that steps like these give in 1 of 100 runs without a leak.

    It takes the steps between cycles as independent, up as likely as down.
    Real memory at rest tends to come back or stay, and grows less by chance.
    """
    steps = [after - before for before, after in zip(values, values[1:])]
    if not steps:
        return 0.0
    mean = sum(steps) / len(steps)
    variance = sum((step - mean) ** 2 for step in steps) / len(steps)
    # The variance of the fitted slope of a random walk is 6/5 of a step's
    # variance, divided by the number of steps.
    return 2.33 * (1.2 * variance * len(steps)) ** 0.5


def judge_memory(values, requests):
    """Judges the memory at rest after each cycle: a summary and the problems.

    `requests` is the number of requests in the whole run. A leak grows for
    as long as the shop works. An allocator reaches a plateau, so only the
    second half is judged for growth.
    """
    judged = values[len(values) // 2 :]
    grown = growth(judged)
    summary = {
        "cycles": len(values),
        "judged_cycles": len(judged),
        "first": values[0] if values else None,
        "highest": max(values, default=None),
        "last": values[-1] if values else None,
        "growth": round(grown),
        "growth_by_chance": round(growth_by_chance(judged)),
    }
    if len(judged) >= JUDGED_VALUES:
        # What a steady leak must lose each time to be seen here.
        cycle = MEMORY_ALLOWANCE / (len(judged) - 1)
        summary["detectable_bytes"] = {
            "per_request": round(cycle * len(values) / max(requests, 1), 3),
            "per_cycle": round(cycle),
            "per_occurrence_of_one_fault": round(cycle * len(EVIDENCE)),
        }
    problems = []
    if values and max(values) - values[0] > MEMORY_BAND:
        problems.append(f"memory at rest went from {values[0]} to {max(values)} bytes")
    if grown > MEMORY_ALLOWANCE:
        problems.append(
            f"memory at rest keeps growing: {grown:.0f} bytes over the last {len(judged)} cycles"
        )
    return summary, problems


# ---- The proxy, a process of its own ----


async def proxy():
    """Forwards to the database and the cache, and delays their replies.

    Prints its two ports, then obeys lines on standard input: `NAME port N`,
    `NAME delay SECONDS`, and `NAME held SECONDS`, which answers how many
    replies have waited here that long since it was last asked. Ends with its
    standard input.
    """
    loop = asyncio.get_running_loop()
    state = {
        name: {"port": 0, "delay": 0.0, "waits": deque(maxlen=100_000)}
        for name in ("database", "cache")
    }
    # asyncio forgets a connection's task when the shop's side has closed, even
    # if the server has not answered yet.
    serving = set()

    async def forward(reader, writer, server=None):
        waiting = asyncio.Queue(64)

        async def deliver():
            while True:
                came, due, data = await waiting.get()
                await asyncio.sleep(max(0, due - loop.time()))
                if server and data:
                    server["waits"].append(loop.time() - came)
                if not data:
                    writer.write_eof()
                    return
                writer.write(data)
                await writer.drain()

        async def collect():
            while True:
                data = await reader.read(65536)
                delay = server["delay"] if server else 0
                await waiting.put((loop.time(), loop.time() + delay, data))
                if not data:
                    return

        async with asyncio.TaskGroup() as group:
            group.create_task(deliver())
            group.create_task(collect())

    def accept(server):
        async def serve(reader, writer):
            task = asyncio.current_task()
            serving.add(task)
            task.add_done_callback(serving.discard)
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
        if what == "held":
            print(sum(wait >= float(value) for wait in state[name]["waits"]), flush=True)
            state[name]["waits"].clear()
            continue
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


async def docker(*arguments, text="", seconds=60, attempts=1):
    """Runs a Docker command. Only one that changes nothing may have `attempts`."""
    while True:
        attempts -= 1
        try:
            return await docker_once(arguments, text, seconds)
        except SoakError as error:
            if not attempts:
                raise
            print(f"trying again: {error}", file=sys.stderr, flush=True)
        await asyncio.sleep(2)


async def docker_once(arguments, text, seconds):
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
        raise SoakError(f"docker {arguments[0]}: no answer in {seconds} s") from None
    finally:
        if process.returncode is None:
            process.kill()
    if process.returncode:
        raise SoakError(f"docker {' '.join(map(str, arguments))}: {errors.decode()[-500:]}")
    return out.decode()


def remove_containers(run):
    """Removes the containers of this run. False if some may be left."""
    label = f"{LABEL}={run}"
    list_them = ["docker", "ps", "--all", "--quiet", f"--filter=label={label}"]
    # In sessions of their own, so that a Ctrl-C does not reach them.
    options = {"capture_output": True, "text": True, "timeout": 60, "start_new_session": True}
    for _ in range(READ_ATTEMPTS):
        with suppress(subprocess.TimeoutExpired, OSError):
            listed = subprocess.run(list_them, **options)
            if listed.returncode == 0:
                if not listed.stdout.split():
                    return True
                subprocess.run(
                    ["docker", "rm", "--force", "--volumes", *listed.stdout.split()], **options
                )
                continue
        time.sleep(1)
    print(f"containers with the label {label} may be left", file=sys.stderr)
    return False


class Container:
    def __init__(self, run, kind, port, ready):
        self.name = f"{LABEL}-{run}-{kind}"
        self.label = f"{LABEL}={run}"
        self.port = port
        self.ready = ready
        # The `docker run`. It must end before anyone can tell which containers
        # there are, so nothing interrupts it.
        self.creation = None

    async def run(self, image, options=(), command=()):
        try:
            await docker("image", "inspect", image)
        except SoakError:
            await docker("pull", "--quiet", image, seconds=1800)
        self.creation = asyncio.create_task(
            docker(
                "run",
                "--detach",
                "--pull=never",
                f"--name={self.name}",
                f"--label={self.label}",
                f"--publish=127.0.0.1::{self.port}",
                "--log-driver=json-file",
                "--log-opt=max-size=5m",
                "--log-opt=max-file=1",
                *options,
                image,
                *command,
            )
        )
        await asyncio.shield(self.creation)
        return await self.published()

    async def published(self):
        """Waits until the server answers. Docker may have changed its port."""
        give_up = time.monotonic() + RESTART_SECONDS
        while True:
            try:
                await docker("exec", self.name, *self.ready)
                return int((await docker("port", self.name, f"{self.port}/tcp")).split(":")[-1])
            except SoakError:
                if time.monotonic() > give_up:
                    raise
            await asyncio.sleep(0.1)


class Database(Container):
    def __init__(self, run):
        # The first start listens only on a Unix socket while it initializes.
        super().__init__(run, "postgres", 5432, ("pg_isready", "--quiet", "--host", "127.0.0.1"))

    async def read(self, sql):
        """A query that changes nothing, so it can be repeated."""
        return await self.query(sql, attempts=READ_ATTEMPTS)

    async def query(self, sql, attempts=1):
        out = await docker(
            "exec",
            "--interactive",
            "--env=PGAPPNAME=soak",
            self.name,
            *("psql", "--username=shop", "--quiet", "--tuples-only", "--no-align"),
            "--set=ON_ERROR_STOP=1",
            text=sql,
            attempts=attempts,
        )
        return [line.split("|") for line in out.splitlines()]


class Cache(Container):
    def __init__(self, run):
        super().__init__(run, "redis", 6379, ("redis-cli", "ping"))

    async def read(self, *command):
        out = await docker("exec", self.name, "redis-cli", *command, attempts=READ_ATTEMPTS)
        return out.splitlines()


# At rest, these equal the baseline.
EXACT = ("other_descriptors", "threads", "actor_heaps", "actor_bytes")
OTHER_SESSIONS = (
    "from pg_stat_activity where backend_type = 'client backend' and application_name <> 'soak'"
)


def status_of(pid):
    """Memory in bytes, threads and descriptors of a process, from /proc."""
    status = Path(f"/proc/{pid}/status").read_text()
    fields = dict(re.findall(r"^(\w+):\s+(\d+)", status, re.MULTILINE))
    anonymous, swapped = (int(fields[name]) * 1024 for name in ("RssAnon", "VmSwap"))
    return {
        "resident": int(fields["VmRSS"]) * 1024,
        # Swapped pages are not resident, but the process still holds them.
        "memory": anonymous + swapped,
        "swapped": swapped,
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
        # The soak may end without asking for the result.
        self.ended.add_done_callback(lambda task: task.cancelled() or task.exception())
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

    async def actors(self):
        """Actors, including the one that answers this."""
        connection = Connection(self.port)
        try:
            async with asyncio.timeout(REQUEST_SECONDS):
                await connection.open()
                _, body = await connection.ask("GET", "-/actors")
            _, heaps, _, used = body.split()
            return {"actor_heaps": int(heaps), "actor_bytes": int(used)}
        except (OSError, EOFError, TimeoutError, ValueError, Malformed):
            raise ShopFailed(
                f"no sample from the shop, exit status {self.process.returncode}"
            ) from None
        finally:
            connection.close()

    async def sample(self):
        actors = await self.actors()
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
    # Answers other than errors.
    good: int = 0
    failures: int = 0
    unexplained: int = 0
    # From the end of the fault to the start of the last request that failed.
    recovery: float = 0.0
    # Failed requests come last, because there may be many.
    problems: list = field(default_factory=list)
    peaks: Counter = field(default_factory=Counter)
    lag: float = 0.0
    fault: str = "none"
    # The time from a request to its answer, at most.
    slowest: float = 0.0
    # Whether the database may fail for requests that end after `begun` and start
    # before `ended` plus the recovery time.
    excused: bool = False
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
        if self.singles == SINGLES:
            # Failed requests use up items too: a long outage takes them all.
            return "POST", f"{name}-hot{rng.randrange(HOT)}"
        self.singles += 1
        return "POST", f"{name}-single{self.singles - 1}"

    def failed(self, started, ended, reason, meant=False, detail=""):
        """Notes a failure. It is a problem unless the fault explains it.

        `meant` tells that it is an answer the shop gives when its database fails.
        """
        self.answers[reason] += 1
        self.failures += 1
        in_time = ended >= self.begun and started < self.ended + RECOVERY_SECONDS
        if meant and self.excused and in_time:
            self.recovery = max(self.recovery, started - self.ended)
            return
        when = f"{started - self.begun:.1f} s after the start of the fault"
        if self.begun == float("inf"):
            when = "with no fault"
        elif started >= self.ended:
            when = f"{started - self.ended:.1f} s after the end of the fault"
        self.problems.append(f"a request failed {when}: {reason}{detail}")
        self.unexplained += 1
        if self.unexplained > MAX_FAILURES:
            raise ShopFailed(f"more than {MAX_FAILURES} requests failed, the last with {reason}")

    def answered(self, method, item, status, body):
        """Notes an answer other than an error, or returns False."""
        if method == "GET" and status == 200:
            left = re.fullmatch(rb"(\d+) left\n", body)
            amount = int(left[1]) if left else -1
            fixed = "-browsed" in item
            if amount != self.stocked[item] if fixed else not 0 <= amount <= HOT_AMOUNT:
                self.problems.insert(0, f"{item}: wrong answer {body[:100]!r}")
        elif method == "POST" and (status, body) == (200, b"sold\n"):
            self.tally(item).confirmed += 1
        elif method == "POST" and (status, body) == (409, b"none left\n"):
            self.tally(item).refused += 1
        else:
            return False
        self.answers[f"{method} {status}"] += 1
        self.good += 1
        return True


class Malformed(Exception):
    """An answer that is not HTTP, which no fault excuses."""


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
        try:
            head = await self.reader.readuntil(b"\r\n\r\n")
            first, *lines = head.decode("latin-1").lower().split("\r\n")
            status = int(re.fullmatch(r"http/1\.1 (\d{3})( .*)?", first)[1])
            fields = dict(line.split(": ", 1) for line in lines if line)
            length = int(fields.get("content-length", 0))
            body = await self.reader.readexactly(length)
        except (ValueError, TypeError, asyncio.LimitOverrunError) as error:
            raise Malformed(repr(error)) from None
        if fields.get("connection") == "close":
            self.close()
        return status, body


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
        meant = False
        unknown = method == "POST"
        detail = f" for {item}"
        try:
            async with asyncio.timeout(REQUEST_SECONDS):
                await connection.open()
                sent = True
                status, body = await connection.ask(method, item)
            cycle.slowest = max(cycle.slowest, time.monotonic() - started)
            if cycle.answered(method, item, status, body):
                return
            reason = f"{method} {status}"
            detail += f": {body[:100]!r}"
            meant = (status, body) == TRY_AGAIN or unknown and (status, body) == MAYBE_SOLD
            unknown = unknown and (status, body) != TRY_AGAIN
        except (OSError, EOFError, TimeoutError) as error:
            connection.close(reset=True)
            reason = f"{method} {type(error).__name__}"
        except Malformed as error:
            connection.close(reset=True)
            reason = f"{method} malformed answer"
            detail += f": {str(error)[:200]}"
        if sent and unknown:
            cycle.tally(item).unknown += 1
        cycle.failed(started, time.monotonic(), reason, meant, detail)

    def add_leavers(self, cycle, clients, seconds):
        self.tasks.append(asyncio.create_task(self.leave_in_waves(cycle, clients, seconds)))

    async def leave_in_waves(self, cycle, clients, seconds):
        rngs = [
            random.Random(f"{self.seed} cycle {cycle.number} leaver {n}") for n in range(clients)
        ]
        until = time.monotonic() + seconds
        while time.monotonic() < until:
            await asyncio.gather(*(self.leave_early(cycle, rng, WAVE // clients) for rng in rngs))
            while time.monotonic() < until:
                actors = await self.shop.actors()
                if actors["actor_heaps"] <= len(self.rngs) + WAVE_LEFT:
                    break
                await asyncio.sleep(0.02)

    async def leave_early(self, cycle, rng, times):
        """Clients that break off: within the head, or before the answer."""
        for _ in range(times):
            connection = Connection(self.port)
            method, item = cycle.next_request(rng)
            text = request_text(method, item)
            whole = rng.random() < 0.75
            try:
                async with asyncio.timeout(REQUEST_SECONDS):
                    await connection.open()
                    connection.writer.write(text if whole else text[: rng.randrange(1, len(text))])
                    await connection.writer.drain()
                    left = "after the answer"
                    try:
                        async with asyncio.timeout(rng.uniform(0, 0.03)):
                            await connection.reader.read(1)
                    except TimeoutError:
                        left = "waiting" if whole else "in the head"
                cycle.answers[f"{method} left {left}"] += 1
            except (OSError, TimeoutError) as error:
                cycle.failed(started := time.monotonic(), started, f"leaving: {error!r}")
            connection.close(reset=rng.random() < 0.5)
            # An incomplete request must never sell anything.
            if whole and method == "POST":
                cycle.tally(item).unknown += 1


# ---- Faults ----


class Faults:
    """Each method runs one fault and returns when its cause has gone.

    Only those in `excused` may make requests fail, and only with the shop's two
    answers for it. The others must not disturb anyone: the shop works without
    Redis, and one client does not feel that another leaves. No fault touches the
    HTTP side, so nothing excuses another answer, or a connection that breaks.
    """

    # The deadline or the connection may end during any statement, a commit
    # included, so each of these can also leave a sale unknown.
    excused = {"slow_database", "silent_database", "kill_sessions", "restart_database"}
    names = list(EVIDENCE)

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
        # Docker frees the port and may give it to others, so the proxy refuses
        # connections until it knows the new one.
        await self.soak.steer(name, "port", 0)
        command = ["stop", "--time=10"] if how == "stop" else ["kill"]
        await docker(*command, container.name, seconds=RESTART_SECONDS)
        await self.soak.load.run(down)
        await docker("start", container.name, seconds=RESTART_SECONDS)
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
    def __init__(self, options, run):
        self.options = options
        self.run_id = run
        self.database = Database(run)
        self.cache = Cache(run)
        self.faults = Faults(self, options.seed)
        self.proxy = self.shop = self.load = self.cycle = None
        self.baseline = {}
        # The last sample without load.
        self.at_rest = {}
        # Memory without load, one value for each cycle.
        self.memory = []
        self.totals = Counter()
        self.answers = Counter()
        self.problems = []
        self.problem_count = 0
        # Why the soak itself could not go on.
        self.error = None
        self.fault_counts = Counter()
        self.fault_failures = Counter()
        self.slowest = {"recovery": 0.0, "answer": 0.0, "settling": 0.0, "lag": 0.0}
        self.lowest_rate = None
        self.began = time.time()
        self.cycles_file = (options.output / "cycles.jsonl").open("w", buffering=1)

    async def steer(self, *command):
        """Gives the proxy a command and returns its answer."""
        self.proxy.stdin.write((" ".join(map(str, command)) + "\n").encode())
        async with asyncio.timeout(60):
            answer = await self.proxy.stdout.readline()
        if not answer:
            raise SoakError("the proxy ended")
        return answer.decode().strip()

    def problem(self, text):
        self.problem_count += 1
        if len(self.problems) < MAX_PROBLEMS:
            self.problems.append(text)
            print(f"PROBLEM {text}", flush=True)

    def report(self, cycle):
        """Reports the problems of a cycle, and how late the driver ran: a stall
        of the machine causes some too."""
        for text in cycle.problems:
            self.problem(
                f"cycle {cycle.number} ({cycle.fault}, driver up to {cycle.lag:.2f} s late): {text}"
            )

    async def set_up(self, program):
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
            program,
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
        for key in EXACT:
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

    async def look(self):
        """A sample, and what in it is not as it was at the baseline."""
        now = await self.shop.sample()
        sessions = await self.database.read(
            "select count(*), count(*) filter (where state <> 'idle')" + OTHER_SESSIONS
        )
        # redis-cli lists itself.
        clients = len(await self.cache.read("client", "list")) - 1
        return now, self.differences(now, *map(int, sessions[0]), clients)

    async def settle(self):
        """Waits without load until nothing is in use. Returns the sample."""
        began = time.monotonic()
        alike = 0
        previous = None
        while True:
            # A sample counts as late only if it began late: Docker may be slow.
            late = time.monotonic() - began > SETTLE_SECONDS
            now, found = await self.look()
            took = time.monotonic() - began
            if not self.baseline:
                exact = {key: now[key] for key in EXACT}
                alike = alike + 1 if exact == previous else 1
                previous = exact
                if not found and alike >= BASELINE_SAMPLES:
                    self.baseline = now
                    return now, took
                if late:
                    raise ShopFailed(f"the shop does not come to rest: {found or exact}")
            elif not found or late:
                self.cycle.problems[:0] = [
                    f"{name} {SETTLE_SECONDS} s after the load: {value}"
                    for name, value in found.items()
                ]
                return now, took

    async def witness(self, name, details):
        """What shows, apart from the fault's own code, that it takes place."""
        started, killed = (
            await self.database.read(
                "select pg_postmaster_start_time(), sessions_killed"
                " from pg_stat_database where datname = current_database();"
            )
        )[0]
        server = await self.cache.read("info", "server")
        seen = {
            "database_start": started,
            "cache_start": next(line for line in server if line.startswith("run_id:")),
            "sessions_killed": int(killed),
            "database_held": 0,
            "cache_held": 0,
        }
        if "delay" in details:
            server = "cache" if name.endswith("cache") else "database"
            seen[f"{server}_held"] = int(await self.steer(server, "held", 0.9 * details["delay"]))
        return seen

    async def disturb(self, cycle, name, details):
        """Load, the fault, load. Returns answers/s and what others saw."""
        began = time.monotonic()
        await self.load.run(STEADY_SECONDS)
        rates = {"before the fault": cycle.good / (time.monotonic() - began)}
        before = await self.witness(name, details)
        # Asking has set these counts back.
        before["database_held"] = before["cache_held"] = 0
        cycle.fault = name
        cycle.excused = name in Faults.excused
        cycle.begun = time.monotonic()
        await getattr(self.faults, name)(**details)
        cycle.ended = time.monotonic()
        after = await self.witness(name, details)
        await self.load.run(cycle.ended + RECOVERY_SECONDS - time.monotonic())
        began, good = time.monotonic(), cycle.good
        await self.load.run(AFTER_SECONDS - RECOVERY_SECONDS)
        rates["after the recovery"] = (cycle.good - good) / (time.monotonic() - began)
        return rates, before, after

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
        name, details = fault or ("none", {})
        before, after = {}, {}
        try:
            if fault:
                rates, before, after = await self.disturb(cycle, name, details)
            else:
                await self.load.run(WARM_UP_SECONDS)
                rates = {"with no fault": cycle.good / (time.monotonic() - began)}
            await self.load.end()
        finally:
            await self.load.abandon()
            for watcher in watchers:
                watcher.cancel()
        for ended in await asyncio.gather(*watchers, return_exceptions=True):
            if not isinstance(ended, asyncio.CancelledError):
                raise ended
        seconds = time.monotonic() - began
        rested, (sample, settling) = self.at_rest, await self.settle()
        self.at_rest = sample
        found = []
        if fault:
            for left in ("waiting", "in the head"):
                key = f"left_{left.replace(' ', '_')}"
                before[key] = 0
                after[key] = sum(cycle.answers[f"{how} left {left}"] for how in ("GET", "POST"))
            for key in ("database_opened", "cache_opened"):
                before[key], after[key] = rested[key], sample[key]
            found += missing_evidence(name, before, after)
        found += too_late(cycle.slowest, cycle.lag)
        found += too_slow(rates, self.options.clients, self.options.pause)

        amounts = {item: int(n) for item, n in await self.database.read("table stock;")}
        sales = {
            item: int(n)
            for item, n in await self.database.read(
                "select item, count(*) from sales group by item;"
            )
        }
        problems, happened = reconcile(cycle.stocked, cycle.tallies, amounts, sales)
        cycle.problems[:0] = problems + found
        self.report(cycle)

        confirmed = sum(tally.confirmed for tally in cycle.tallies.values())
        unknown = sum(tally.unknown for tally in cycle.tallies.values())
        self.totals += Counter(
            cycles=1,
            requests=cycle.answers.total(),
            confirmed_sales=confirmed,
            unknown_sales=unknown,
            unknown_sales_that_happened=happened,
            failed_requests=cycle.failures,
        )
        self.answers += cycle.answers
        self.fault_counts[cycle.fault] += 1
        self.fault_failures[cycle.fault] += cycle.failures
        times = {
            "recovery": cycle.recovery,
            "answer": cycle.slowest,
            "settling": settling,
            "lag": cycle.lag,
        }
        for name, value in times.items():
            self.slowest[name] = round(max(self.slowest[name], value), 3)
        for rate in rates.values():
            if self.lowest_rate is None or rate < self.lowest_rate:
                self.lowest_rate = round(rate)
        self.memory.append(sample["memory"])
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
                    "answers_per_second": {when: round(rate) for when, rate in rates.items()},
                    "evidence": {
                        key: [before[key], after[key]] for key in EVIDENCE.get(cycle.fault, ())
                    },
                    "at_rest": sample,
                    "peaks": cycle.peaks,
                    "problem_count": len(cycle.problems),
                    "problems": cycle.problems[:CYCLE_PROBLEMS],
                }
            )
            + "\n"
        )
        print(
            f"{time.strftime('%H:%M:%S')} cycle {cycle.number} {cycle.fault} {details or ''}"
            f" requests {cycle.answers.total()} failed {cycle.failures}"
            f" recovery {cycle.recovery:.1f} s, slowest answer {cycle.slowest:.2f} s,"
            f" at rest after {settling:.1f} s with {sample['memory'] / MEBIBYTE:.2f} MiB",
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
            "run": self.run_id,
            "error": self.error,
            "seed": self.options.seed,
            "clients": self.options.clients,
            "pause": self.options.pause,
            "seconds": round(time.time() - self.began),
            "totals": self.totals,
            "answers": self.answers,
            "faults": self.fault_counts,
            "failed_requests_by_fault": self.fault_failures,
            "slowest_seconds": self.slowest,
            "lowest_answers_per_second": self.lowest_rate,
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

    async def run(self, program):
        await self.set_up(program)
        try:
            await self.one_cycle()
            end = time.monotonic() + self.options.duration
            while time.monotonic() < end:
                self.write_summary("running")
                await self.one_cycle(self.faults.next())
            await self.shut_down()
        except ShopFailed as failure:
            self.cycle.problems.insert(0, failure)
            self.report(self.cycle)
        for text in judge_memory(self.memory, self.totals["requests"])[1]:
            self.problem(text)
        return "failed" if self.problem_count else "passed"


def seconds_of(text):
    match = re.fullmatch(r"(\d+)([smh]?)", text)
    if not match:
        raise argparse.ArgumentTypeError("write a duration as 90s, 10m or 6h")
    return int(match[1]) * {"": 1, "s": 1, "m": 60, "h": 3600}[match[2]]


def positive(text):
    if not 0 < (value := float(text)) < float("inf"):
        raise argparse.ArgumentTypeError("must be more than 0")
    return value


async def build(options, work):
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
    process = await start(os.environ.get("PLENTY", "plenty"), "build", cwd=work)
    try:
        status = await process.wait()
    finally:
        if process.returncode is None:
            # The compiler runs others, in the session that `start` made.
            os.killpg(process.pid, signal.SIGKILL)
            await process.wait()
    if status:
        raise SoakError(f"plenty build ended with status {status}")
    return work / "target/optimized/shop"


class Stop:
    """Turns the first signal into a cancellation and ignores all others.

    It stays in place until the process ends. The handlers of an event loop go
    with the loop, and the next Ctrl-C would interrupt the cleanup.
    """

    def __init__(self):
        self.asked = False
        self.cancel = lambda: None
        for number in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
            signal.signal(number, self.ask)

    def ask(self, _number, _frame):
        if not self.asked:
            self.asked = True
            self.cancel()


async def drive(soak, stop, work):
    loop, task = asyncio.get_running_loop(), asyncio.current_task()
    stop.cancel = lambda: loop.call_soon_threadsafe(task.cancel)
    if stop.asked:
        return "interrupted"
    options = soak.options
    try:
        program = options.program.resolve() if options.program else await build(options, work)
        return await soak.run(program)
    except asyncio.CancelledError:
        return "interrupted"
    except Exception as error:
        # Whatever it is, it is not a verdict about the shop.
        soak.error = repr(error)
        with suppress(OSError):
            if not isinstance(error, SoakError):
                traceback.print_exc()
            print(f"the soak cannot go on: {soak.error}", file=sys.stderr, flush=True)
        return "error"
    finally:
        stop.cancel = lambda: None
        for process in (soak.shop and soak.shop.process, soak.proxy):
            if process and process.returncode is None:
                process.kill()
                await process.wait()
        creations = [c.creation for c in (soak.database, soak.cache) if c.creation]
        await asyncio.gather(*creations, return_exceptions=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("duration", type=seconds_of, help="such as 90s, 10m or 6h")
    parser.add_argument("--output", type=Path, required=True, help="a directory for the results")
    parser.add_argument("--seed", type=int, default=1, help="chooses the faults and requests")
    parser.add_argument("--clients", type=int, default=48, help=f"at most {MOST_CLIENTS}")
    parser.add_argument(
        "--pause", type=positive, default=0.05, help="mean seconds between requests"
    )
    parser.add_argument("--postgres", type=Path, help="a checkout of the postgres package")
    parser.add_argument("--redis", type=Path, help="a checkout of the redis package")
    parser.add_argument("--program", type=Path, help="a shop that is already built")
    options = parser.parse_args()
    if not 1 <= options.clients <= MOST_CLIENTS:
        parser.error(f"--clients must be from 1 to {MOST_CLIENTS}")
    if (options.output / "cycles.jsonl").exists():
        parser.error(f"{options.output} holds the results of another run")
    options.output.mkdir(parents=True, exist_ok=True)

    stop = Stop()
    result = "error"
    run = secrets.token_hex(4)
    soak = Soak(options, run)
    print(f"run {run}, containers with the label {LABEL}={run}", flush=True)
    with tempfile.TemporaryDirectory(prefix="plenty-shop-soak-") as work:
        try:
            result = asyncio.run(drive(soak, stop, Path(work)))
        except asyncio.CancelledError:
            result = "interrupted"
        finally:
            # Before anything else that can fail.
            remove_containers(run)
    try:
        soak.write_summary(result)
        print(f"{result}: {soak.problem_count} problems, results in {options.output}", flush=True)
    except OSError as error:
        result = "error"
        with suppress(OSError):
            print(f"the results cannot be written: {error}", file=sys.stderr, flush=True)
    sys.exit({"passed": 0, "failed": 1}.get(result, 2))


if __name__ == "__main__":
    if sys.argv[1:] == ["proxy"]:
        asyncio.run(proxy())
    else:
        main()
