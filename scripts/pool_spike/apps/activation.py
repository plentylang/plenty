"""Measure fresh-process bursts with and without the initial contention gate."""
import csv
import os
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

from run import OUT, child_cpu_ms

MODES = ("base", "expired", "prearmed", "full")
CPUS = list(map(int, os.environ.get("POOL_CPUS", "0,2,4,6,8,10,12,14").split(",")))


def verify_controls():
    # A zero initializer moves the deadlines to BSS. Check the matched
    # pair after linking so a layout change cannot silently skew timings.
    with tempfile.TemporaryDirectory() as temp:
        images = []
        for mode in ("expired", "prearmed"):
            exe = OUT / f"logs.plenty.{mode}"
            code = Path(temp) / mode
            subprocess.run(["objcopy", "-O", "binary", "--only-section=.text",
                            exe, code], check=True)
            symbols = subprocess.check_output(["nm", "-S", exe], text=True)
            address, = [line.split()[0] for line in symbols.splitlines()
                        if "transfer" in line and "UNTIL" in line]
            images.append((address, code.read_bytes()))
        if images[0] != images[1]:
            raise ValueError("control code or deadline address differs")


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
