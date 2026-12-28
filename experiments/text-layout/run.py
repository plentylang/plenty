"""Profile the Plenty control, then compare fresh Linux processes. CSV on stdout."""

import csv
import json
import random
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
LIMITS = [7, 15, 23, 0]
ROWS = 200_000
RUNS = 11


def control(plenty, folder):
    report = folder / "profile.json"
    output = subprocess.check_output(
        [plenty, "profile", HERE / "check.plenty", "--test-hooks", "-o", report],
        text=True,
    )
    if output != "0123456 01234567\n1024 2048 01234567 96\n":
        raise ValueError(f"unexpected control output {output!r}")
    lines = (HERE / "check.plenty").read_text().splitlines()
    sites = json.loads(report.read_text())["sites"]

    def counts(prefix):
        (line,) = [i for i, s in enumerate(lines, 1) if s.strip().startswith(prefix)]
        rows = [v for k, v in sites.items() if f"check.plenty:{line}:" in k]
        return tuple(
            sum(r[m] for r in rows)
            for m in (
                "allocations",
                "requested_bytes",
                "failed_allocations",
                "copied_bytes",
            )
        )

    expected = {
        "short =": (0, 0, 0, 7),
        "longer =": (0, 0, 1, 0),
        "view =": (0, 0, 0, 0),
        "label =": (2048, 2048 * 40, 0, 2048 * 8),
        "shared =": (1, 128, 0, 96),
        "small.append": (0, 0, 0, 0),
    }
    for prefix, values in expected.items():
        if counts(prefix) != values:
            raise ValueError(f"{prefix} measured {counts(prefix)}, expected {values}")
    if counts("mut rows")[1] - counts("mut small")[1] != 1024 * 48:
        raise ValueError("the Plenty list stride changed")


def measure(folder, workload, width, rng, writer):
    times = {limit: [] for limit in LIMITS}
    checksums = set()
    storage = {}
    for _ in range(RUNS):
        for limit in rng.sample(LIMITS, len(LIMITS)):
            raw = subprocess.check_output([folder / str(limit), workload, str(width)])
            stride, allocations, retained, rss, wall, cpu, digest = map(
                int, raw.split()
            )
            heaps = 0
            if limit and width > limit:
                heaps = 1 if workload == "shared" else ROWS
            size = ROWS * stride + heaps * (32 + (width + 7) // 8 * 8)
            if allocations != heaps + 1 or retained != size:
                raise ValueError(f"unexpected storage for {workload} {width} {limit}")
            storage[limit] = stride, allocations, retained
            checksums.add(digest)
            times[limit].append((rss, wall, cpu))
    if len(checksums) != 1:
        raise ValueError(f"checksum mismatch for {workload} {width}")
    for limit in LIMITS:
        rss, wall, cpu = map(statistics.median, zip(*times[limit]))
        writer.writerow(
            [
                workload,
                width,
                limit or "borrow",
                *storage[limit],
                rss,
                f"{wall / 1e6:.3f}",
                f"{cpu / 1e6:.3f}",
                next(iter(checksums)),
            ]
        )


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: python3 run.py /path/to/plenty")
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        control(sys.argv[1], folder)
        for limit in LIMITS:
            subprocess.run(
                [
                    "cc",
                    "-O3",
                    "-std=c17",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    f"-DINLINE={limit}",
                    HERE / "layout.c",
                    "-o",
                    folder / str(limit),
                ],
                check=True,
            )
        rng = random.Random(1146)
        writer = csv.writer(sys.stdout, lineterminator="\n")
        writer.writerow(
            [
                "workload",
                "width",
                "limit",
                "stride",
                "allocations",
                "retained_bytes",
                "peak_KiB",
                "wall_ms",
                "cpu_ms",
                "checksum",
            ]
        )
        for width in [0, 7, 8, 15, 23, 24, 96]:
            measure(folder, "repeat", width, rng, writer)
            if width:
                measure(folder, "unique", width, rng, writer)
        measure(folder, "shared", 96, rng, writer)


if __name__ == "__main__":
    main()
