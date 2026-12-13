"""Run each sample in a new process. Shuffle order within each repeat."""
import random
import statistics
import subprocess
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "target/rseq"
rng = random.Random(42)
samples = {}
cases = [
    (threads, batch, mode)
    for threads in (1, 16, 128)
    for batch in (1, 32, 256)
    for mode in ("tls", "small", "array", "rseq")
]
with (OUT / "samples.csv").open("w") as log:
    print("mode,threads,batch,rounds,million_pairs_s,rss_delta_kib,aborts", file=log)
    for _ in range(7):
        rng.shuffle(cases)
        for threads, batch, mode in cases:
            pairs = (12 if threads == 1 else 96) * 1024**2
            if batch == 256:
                pairs //= 8
            rounds = pairs // threads // batch
            exe, arg = ("small", "tls") if mode == "small" else ("bench", mode)
            row = subprocess.check_output(
                [OUT / exe, arg, str(threads), str(batch), str(rounds)], text=True
            ).strip()
            print(mode, row, sep=",", file=log, flush=True)
            samples.setdefault((threads, batch, mode), []).append(
                list(map(float, row.split(",")[3:]))
            )

for key, rows in sorted(samples.items()):
    print(*key, *(statistics.median(c) for c in zip(*rows)))
