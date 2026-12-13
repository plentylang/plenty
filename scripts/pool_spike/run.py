"""Measure throughput and lock timing separately, in fresh processes."""
import csv
import random
import statistics
import subprocess
from collections import defaultdict
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "target/pool-spike"
FRONT = ("base", "list", "short", "compact", "grow", "hoist", "both")
BURST = ("base", "list", "grow", "shard", "swap", "both")


def cases(profile):
    if not profile:
        for threads in (1, 16, 128):
            for batch in (1, 32, 33, 64):
                for mode in FRONT:
                    yield threads, batch, "mixed", mode
    for threads in (1, 16, 128):
        for batch, pattern in ((256, "mixed"), (256, "fixed"), (1024, "mixed")):
            for mode in BURST:
                if not profile or mode in ("list", "shard", "swap", "both"):
                    yield threads, batch, pattern, mode


def measure(profile):
    exe = "profile" if profile else "bench"
    rng = random.Random(1725)
    samples = defaultdict(list)
    order = list(cases(profile))
    header = ("threads,batch,pattern,mode,rounds,million_pairs_s,rss_kib,"
              "tls_bytes,reserve_bytes,slab_locks,reserve_locks,hits,"
              "slab_acquire_pct,reserve_acquire_pct")
    with (OUT / f"{exe}.csv").open("w") as log:
        print(header, file=log)
        for _ in range(3 if profile else 7):
            rng.shuffle(order)
            for threads, batch, pattern, mode in order:
                pairs = (8 if threads == 1 else 64) * 1024**2
                if batch >= 256:
                    pairs //= 16
                rounds = max(16, pairs // (batch * threads * 16) * 16)
                row = subprocess.check_output(
                    [OUT / exe, mode, str(threads), str(batch), str(rounds), pattern],
                    text=True, timeout=30
                ).strip()
                key = (threads, batch, pattern, mode, rounds)
                print(*key, row, sep=",", file=log, flush=True)
                samples[key].append(list(map(float, row.split(","))))
    with (OUT / f"{exe}-medians.csv").open("w") as log:
        print(header, file=log)
        writer = csv.writer(log)
        for key, rows in sorted(samples.items()):
            writer.writerow([*key, *(statistics.median(c) for c in zip(*rows))])


if __name__ == "__main__":
    measure(False)
    measure(True)
