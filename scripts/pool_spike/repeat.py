"""Longer paired checks for the main comparisons, alternating run order."""
import csv
import subprocess
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "target/pool-spike"
with (OUT / "repeat.csv").open("w") as log:
    writer = csv.writer(log)
    writer.writerow(["threads", "batch", "pattern", "mode", "repeat", "million_pairs_s", "rss_kib"])
    for threads, batch, pattern, mode, pairs in (
        (1, 1, "mixed", "grow", 32),
        (1, 32, "mixed", "grow", 64),
        (16, 32, "mixed", "grow", 256),
        (16, 256, "mixed", "swap", 16),
        (16, 256, "fixed", "swap", 16),
        (16, 1024, "mixed", "swap", 16),
    ):
        rounds = pairs * 1024**2 // (threads * batch)
        for i in range(6):
            for name in ((mode, "base") if i % 2 else ("base", mode)):
                row = subprocess.check_output(
                    [OUT / "bench", name, str(threads), str(batch), str(rounds), pattern],
                    text=True, timeout=30
                )
                writer.writerow([threads, batch, pattern, name, i, *row.split(",")[:2]])
                log.flush()
