"""Compare the public file-backed divmod benchmarks against a Python checksum."""

import argparse
import csv
from pathlib import Path
import random
import statistics
import subprocess
import tempfile


def cases(bits, rng, two_words):
    dividend = (1 << (bits - 1)) | rng.getrandbits(bits - 1)
    wide_word = (1 << 64) - 59
    if two_words:
        dense96 = rng.getrandbits(95) | (1 << 95)
        dense128 = rng.getrandbits(127) | (1 << 127)
        if bits == 96:
            yield "smaller-dividend", (1 << 95) + 9, (1 << 127) + 27
        yield "word-control", dividend, wide_word
        yield "65-bit", dividend, (1 << 64) + 1
        yield "96-bit", dividend, dense96
        yield "128-bit", dividend, dense128
        yield "zero-low", dividend, (dense128 >> 64) << 64
        yield "negative-divisor", dividend, -dense128
        yield "three-word-control", dividend, (1 << 128) + 1
        return
    yield "ten", dividend, 10
    yield "wide-word", dividend, wide_word
    yield "negative-inexact", -(dividend - dividend % 10 + 1), 10
    yield "negative-divisor-exact", dividend - dividend % wide_word, -wide_word
    yield "two-word-control", dividend, (1 << 64) + 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("engines", nargs="+", metavar="LABEL=EXECUTABLE")
    parser.add_argument("--cpu", type=int, required=True)
    parser.add_argument("--batches", type=int, default=11)
    parser.add_argument("--bits", type=int, nargs="+")
    parser.add_argument("--two-words", action="store_true", help="measure two-limb divisors and neighboring controls")
    args = parser.parse_args()
    engines = {name: Path(exe).resolve() for name, exe in (s.split("=", 1) for s in args.engines)}
    widths = args.bits or [256, 65536, 1048576]
    if args.two_words and args.bits is None:
        widths.append(96)
    rng = random.Random(987)
    order = random.Random(1459)
    with tempfile.TemporaryDirectory() as directory, args.output.open("w", newline="") as out:
        left, right = (Path(directory) / name for name in ("a.hex", "b.hex"))
        writer = csv.writer(out)
        writer.writerow(["bits", "case", "engine", "batch", "count", "nanoseconds", "checksum"])
        for bits in widths:
            count = max(8, min(8192, 2**23 // bits))
            for case, a, b in cases(bits, rng, args.two_words):
                left.write_text(f"{a:x}")
                right.write_text(f"{b:x}")
                expected = (a // b).bit_length() * count
                samples = {name: [] for name in engines}
                for batch in range(-1, args.batches):
                    names = list(engines)
                    order.shuffle(names)
                    for name in names:
                        command = ["taskset", "-c", str(args.cpu), engines[name], "div",
                                   f"@{left}", f"@{right}", str(count)]
                        elapsed, checksum = map(int, subprocess.check_output(command, text=True).split())
                        if checksum != expected:
                            raise ValueError((bits, case, name, checksum, expected))
                        if batch >= 0:
                            writer.writerow([bits, case, name, batch, count, elapsed, checksum])
                            samples[name].append(elapsed / count / 1e6)
                print(bits, case, {k: round(statistics.median(v), 6) for k, v in samples.items()},
                      flush=True)


if __name__ == "__main__":
    main()
