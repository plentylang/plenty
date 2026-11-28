"""Compare isolated, CPU-pinned multiplication calls including setup and cleanup."""

import argparse
import csv
import random
import re
import statistics
import subprocess
import tempfile
from pathlib import Path


DESCRIPTION = re.compile(r"(\d+) primes x (\d+) bits, n=(\d+), plan=(\d+) ns, roots=(static|dynamic)")
FIELDS = ("bits", "ratio", "engine", "batch", "elapsed_ns", "primes", "packing_bits",
          "transform_length", "plan_ns", "roots")


def run_case(args, width, ratio, paths, operands, order, writer):
    a, b = (operands.getrandbits(bits - 1) | (1 << (bits - 1))
            for bits in (width, width // ratio))
    for path, number in zip(paths, (a, b), strict=True):
        path.write_text(f"{number:x}")
    product = a * b
    checksum = product.bit_length()
    exact = f"{product:x}"
    prefix = ["taskset", "-c", str(args.cpu)]
    vector = {
        "dynamic": ("truncated", ["--dynamic-roots"]),
        "static": ("truncated", []),
        "adaptive": ("adaptive", []),
        "tight": ("adaptive", ["--tight-bound"]),
        "tight-padded": ("truncated", ["--tight-bound"]),
    }
    if args.force_profiles:
        available = subprocess.check_output(
            [*prefix, args.vector, "adaptive", *paths, "1", "--tight-bound", "--list-profiles"],
            text=True)
        vector.update({f"pack-{bits}": ("adaptive", ["--tight-bound", "--bits", bits])
                       for bits in available.splitlines()})
    commands = {
        "plenty": [args.plenty, "mul", *(f"@{path}" for path in paths), "1"],
        "malachite": [args.malachite, "mul", *(f"@{path}" for path in paths), "1"],
    }
    for engine, (mode, flags) in vector.items():
        base = [args.vector, mode, *paths, "1", *flags]
        actual = subprocess.check_output([*prefix, *base, "exact"], text=True).strip()
        if actual != exact:
            raise ValueError(f"exact product differs for {width} bits, {ratio}:1, {engine}")
        commands[engine] = [*base, "--one-shot"]
    timings = {key: [] for key in commands}
    for batch in range(-1, args.batches):
        engines = list(commands)
        order.shuffle(engines)
        for engine in engines:
            result = subprocess.run([*prefix, *commands[engine]], text=True,
                                    capture_output=True, check=True)
            elapsed, actual = map(int, result.stdout.split())
            if actual != checksum:
                raise ValueError(f"checksum differs for {width} bits, {ratio}:1, {engine}")
            if batch < 0:
                continue
            extra = ("", "", "", "", "")
            if engine in vector:
                details = DESCRIPTION.fullmatch(result.stderr.strip())
                if details is None:
                    raise ValueError(f"unexpected prototype output: {result.stderr}")
                extra = details.groups()
            timings[engine].append(elapsed)
            writer.writerow((width, ratio, engine, batch, elapsed, *extra))
    medians = {engine: statistics.median(values) / 1e6 for engine, values in timings.items()}
    best = min((engine for engine in vector if engine.startswith("pack-")),
               key=medians.get, default=None)
    selected = ("plenty", "malachite", "dynamic", "static", "adaptive", "tight", "tight-padded")
    if best:
        selected += (best,)
    print(f"{width} bits, {ratio}:1  " + "  ".join(
        f"{engine} {medians[engine]:.3f} ms" for engine in selected), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--plenty", type=Path, required=True)
    parser.add_argument("--malachite", type=Path, required=True)
    parser.add_argument("--vector", type=Path, required=True)
    parser.add_argument("--cpu", type=int, default=12)
    parser.add_argument("--batches", type=int, default=11)
    parser.add_argument("--bits", type=int, nargs="+",
                        default=[65536, 262144, 524288, 720896, 720960, 786432,
                                 1048576, 1572864, 3145728])
    parser.add_argument("--ratios", type=int, nargs="+", default=[1, 3])
    parser.add_argument("--force-profiles", action="store_true")
    args = parser.parse_args()
    if args.batches < 1 or min(args.ratios) < 1 or min(args.bits) < max(args.ratios):
        parser.error("use positive batches, ratios and resulting operand widths")
    for key in ("plenty", "malachite", "vector"):
        setattr(args, key, getattr(args, key).resolve())
    operands, order = random.Random(987), random.Random(1432)
    with tempfile.TemporaryDirectory() as temp, args.output.open("w", newline="") as output:
        paths = Path(temp, "a"), Path(temp, "b")
        writer = csv.writer(output)
        writer.writerow(FIELDS)
        for width in args.bits:
            for ratio in args.ratios:
                run_case(args, width, ratio, paths, operands, order, writer)
                output.flush()


if __name__ == "__main__":
    main()
