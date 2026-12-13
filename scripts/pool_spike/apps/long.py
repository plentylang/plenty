"""Repeat the large log case across multiple one-second sweep intervals."""
import argparse
import csv
import os
import statistics
import subprocess
import time

from run import OUT

cpus = os.environ.get("POOL_CPUS", "0,2,4,6,8,10,12,14")
os.sched_setaffinity(0, {int(c) for c in cpus.split(",")})
parser = argparse.ArgumentParser()
group = parser.add_mutually_exclusive_group()
group.add_argument("--adaptive", action="store_true")
group.add_argument("--policy", action="store_true")
options = parser.parse_args()
if options.policy:
    samples = {"full": [], "adaptive": []}
    filename = "long-policy.csv"
else:
    samples = {"base": [], ("adaptive" if options.adaptive else "transfer"): []}
    filename = "long-adaptive.csv" if options.adaptive else "long.csv"
with (OUT / filename).open("w") as log:
    writer = csv.writer(log)
    writer.writerow(["mode", "repeat", "ms", "peak_kib", "context_switches"])
    for i in range(-1, 4):
        for mode in (reversed(samples) if i % 2 else samples):
            start = time.perf_counter_ns()
            result = subprocess.run(
                ["/usr/bin/time", "-f", "%M %w", OUT / f"logs.plenty.{mode}",
                 "8", "1024", "1536"],
                capture_output=True, check=True, text=True, timeout=60,
            )
            ms = (time.perf_counter_ns() - start) / 1e6
            if int(result.stdout) != 1536 * 64 * 512:
                raise ValueError(result.stdout)
            if i >= 0:
                row = [ms, *map(int, result.stderr.split())]
                samples[mode].append(row)
                writer.writerow([mode, i, *row])
                log.flush()
for mode, rows in samples.items():
    print(mode, *(statistics.median(c) for c in zip(*rows)))
