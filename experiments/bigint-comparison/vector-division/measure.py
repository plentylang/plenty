"""Interleave optimized bigint benchmarks on an externally pinned CPU."""
import argparse
import csv
from pathlib import Path
import random
import statistics
import subprocess
import tempfile


def run(args):
    bins = {"baseline": args.baseline, "candidate": args.candidate, "malachite": args.malachite}
    case_rng = random.Random(987)
    order_rng = random.Random(3297)
    output = csv.writer(args.output)
    output.writerow(["bits", "operation", "shape", "radix", "batch", "engine",
                     "elapsed_ns", "count", "checksum"])
    with tempfile.TemporaryDirectory() as temp:
        left = Path(temp) / "left.hex"
        right = Path(temp) / "right.hex"
        for bits, count in [(8192, 80), (65536, 16), (262144, 4), (393216, 3), (524288, 3),
                            (528384, 3), (589888, 2), (786432, 2), (1048576, 2)]:
            top = 1 << (bits - 1)
            a = top | case_rng.getrandbits(bits - 1)
            b = top | case_rng.getrandbits(bits - 1)
            right.write_text(f"{b:x}")
            workloads = [
                ("div", "balanced", 10, a * b + b - 1),
                ("div", "short", 10, (a >> (bits * 3 // 4)) * b + b - 1),
            ]
            if 262144 <= bits < 1048576:
                q = a | (a << bits) | (a << (2 * bits))
                workloads.append(("div", "triple", 10, q * b + b - 1))
            if bits in (8192, 65536, 262144, 524288, 1048576):
                workloads.extend([
                    ("div", "near-balanced", 10, (a >> 64) * b + b - 1),
                    ("render", "decimal", 10, a),
                    ("mul", "balanced", 10, a),
                    ("parse", "decimal", 10, a),
                ])
            if bits in (524288, 1048576):
                workloads.extend([
                    ("render", "ternary", 3, a),
                    ("render", "base36", 36, a),
                ])
            for op, shape, radix, value in workloads:
                left.write_text(f"{value:x}")
                command = [op, f"@{left}", f"@{right}", str(count), str(radix)]
                checksum = None
                results = {name: [] for name in bins}
                for batch in range(-1, args.batches):
                    order = list(bins)
                    order_rng.shuffle(order)
                    for name in order:
                        elapsed, result = map(int, subprocess.check_output([bins[name], *command]).split())
                        if checksum is None:
                            checksum = result
                        assert result == checksum, (bits, op, shape, name, result, checksum)
                        if batch >= 0:
                            output.writerow([bits, op, shape, radix, batch, name, elapsed, count, result])
                            results[name].append(elapsed / count / 1e6)
                args.output.flush()
                medians = {name: round(statistics.median(times), 5) for name, times in results.items()}
                print(bits, op, shape, medians, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("malachite", type=Path)
    parser.add_argument("--output", type=argparse.FileType("w"), required=True)
    parser.add_argument("--batches", type=int, default=7)
    args = parser.parse_args()
    if args.batches < 1:
        parser.error("--batches requires at least one measured batch")
    run(args)


if __name__ == "__main__":
    main()
