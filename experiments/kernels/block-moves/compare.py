"""Run with taskset -c CORE python3 compare.py BEFORE AFTER (compiled blocks.plenty)."""
import statistics
import subprocess
import sys
import time

before, after = sys.argv[1:]
for mode in ("move", "root", "budget", "pool"):
    samples = {before: [], after: []}
    rounds = 2_000_000 if mode == "move" else 200_000
    expected = 64 if mode == "move" else rounds - 1
    for i in range(10):
        for binary in (before, after) if i % 2 == 0 else (after, before):
            start = time.perf_counter_ns()
            output = subprocess.check_output([binary, mode, str(rounds)])
            elapsed = time.perf_counter_ns() - start
            assert int(output) == expected
            if i:
                samples[binary].append(elapsed / rounds)
    for binary, times in samples.items():
        print(mode, binary, "ns/op (min median max)", min(times),
              statistics.median(times), max(times))
