"""Measure fresh-process bursts with and without the initial contention gate."""
import csv
import os
import statistics
import subprocess
import time

from run import OUT, child_cpu_ms, verify_controls

MODES = ("base", "expired", "prearmed", "full")
CPUS = list(map(int, os.environ.get("POOL_CPUS", "0,2,4,6,8,10,12,14").split(",")))


def burst(workers, pages, reverse, writer):
    os.sched_setaffinity(0, set(CPUS[:workers]))
    order = MODES[::-1] if reverse else MODES
    samples = {mode: [] for mode in MODES}
    for i in range(-1, 16):
        offset = i % len(order)
        for mode in order[offset:] + order[:offset]:
            command = [OUT / f"logs.plenty.{mode}", str(workers), "1024", str(pages)]
            cpu = child_cpu_ms()
            start = time.perf_counter_ns()
            output = subprocess.check_output(command, timeout=30)
            ms = (time.perf_counter_ns() - start) / 1e6
            cpu_ms = child_cpu_ms() - cpu
            if int(output) != pages * 512 * 64:
                raise ValueError((command, output))
            if i >= 0:
                samples[mode].append(ms)
                writer.writerow([workers, pages, int(reverse), i, mode, ms, cpu_ms])
    print(workers, pages, *(round(statistics.median(samples[m]), 3) for m in MODES),
          flush=True)


if __name__ == "__main__":
    if len(set(CPUS[:8])) < 8:
        raise ValueError("POOL_CPUS needs eight distinct CPUs")
    verify_controls()
    cases = [(w, pages) for w in (1, 2, 4, 8) for pages in (w, 32 if w == 1 else 96)]
    print("workers pages", *MODES)
    with (OUT / "activation.csv").open("w") as log:
        writer = csv.writer(log)
        writer.writerow(["workers", "pages", "reverse", "round", "mode", "ms", "cpu_ms"])
        for reverse in (False, True):
            for workers, pages in (cases[::-1] if reverse else cases):
                burst(workers, pages, reverse, writer)
                log.flush()
