"""Interleave runtime variants on the same cores, checking every result."""
import csv
import os
import statistics
import subprocess
import time
from pathlib import Path

OUT = Path(__file__).resolve().parents[3] / "target/pool-app"
MODES = ["base", "transfer", "grow", "front", "combined"]
CASES = {
    "logs-small": ("logs", "8 32 1024"),
    "logs-large": ("logs", "8 1024 96"),
    "logs-serial": ("logs", "1 1024 32"),
    "records-small": ("records", "8 32 256"),
    "records-large": ("records", "8 256 64"),
    "text": ("textwrap_bench", "prose 262144 16"),
    "sets": ("set_bench", ""),
}


def measure(name, source, args, writer):
    parallel = args.startswith("8 ")
    cpus = os.environ.get("POOL_CPUS", "0,2,4,6,8,10,12,14").split(",")
    os.sched_setaffinity(0, {int(c) for c in (cpus if parallel else cpus[:1])})
    reference = None
    samples = {mode: [] for mode in MODES}
    # Each mode occupies each position once per five rounds.
    for i in range(-1, 10 if parallel else 5):
        order = MODES[i % 5:] + MODES[:i % 5]
        for mode in order:
            exe = OUT / f"{source}.plenty.{mode}"
            start = time.perf_counter_ns()
            result = subprocess.run(
                ["/usr/bin/time", "-f", "%M", exe, *args.split()],
                capture_output=True, check=True, timeout=60, text=True,
            )
            ms = (time.perf_counter_ns() - start) / 1e6
            peak = int(result.stderr.strip())
            output = result.stdout.split()
            # textwrap prints its internal timer before the byte checksum.
            checksum = output[1:] if name == "text" else output
            if reference is None:
                reference = checksum
            if not checksum or checksum != reference:
                raise ValueError((name, mode, checksum, reference))
            if i >= 0:
                samples[mode].append((ms, peak))
                writer.writerow([name, mode, i, ms, peak, " ".join(checksum)])
    for mode, rows in samples.items():
        times, peaks = zip(*rows)
        print(name, mode, round(statistics.median(times), 2),
              statistics.median(peaks), flush=True)


if __name__ == "__main__":
    with (OUT / "apps.csv").open("w") as log:
        writer = csv.writer(log)
        writer.writerow(["case", "mode", "round", "ms", "peak_kib", "output"])
        for case, (src, argv) in CASES.items():
            measure(case, src, argv, writer)
            log.flush()
