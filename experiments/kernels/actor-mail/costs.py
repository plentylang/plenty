"""Rank symbols in a 256-request actor HTTPS burst by exclusive instructions."""

import argparse
from collections import Counter
import gzip
from pathlib import Path
import re


def profile(path):
    # The archived profiles use numeric name compression, line positions
    # and a single Ir counter. A calls= record's cost belongs to an edge.
    names = {}
    own = Counter()
    inclusive = Counter()
    calls = Counter()
    edge = False
    with gzip.open(path, "rt") as source:
        for line in source:
            if line.startswith("positions:") and line.strip() != "positions: line":
                raise ValueError("expected line positions")
            if line.startswith("events:") and line.strip() != "events: Ir":
                raise ValueError("expected instruction counts only")
            match = re.match(r"(c?)fn=\((\d+)\)(?: (.*))?", line)
            if match:
                prefix, key, name = match.groups()
                if name:
                    names[key] = name
                if prefix:
                    callee = key
                else:
                    caller = key
            elif line.startswith("calls="):
                calls[callee] += int(line.split()[0].split("=")[1])
                edge = True
            elif line[0] in "0123456789+-*":
                count = int(line.split()[1])
                if edge:
                    inclusive[callee] += count
                    edge = False
                else:
                    own[caller] += count
    return names, own, inclusive, calls


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", type=Path, help="actor-https-burst-*.gz")
    parser.add_argument("--index", type=Path, help="matching --dump-std index.txt")
    args = parser.parse_args()
    locations = {}
    if args.index:
        for line in args.index.read_text().splitlines():
            if line.lstrip()[:1].isdigit():
                fields = line.split()
                locations[fields[7]] = fields[6]
    names, own, inclusive, calls = profile(args.profile)
    print(f"Total {own.total() / 256:.1f} instructions/GET")
    print("     Own   Callees+own   Calls  Symbol")
    for key, count in own.most_common():
        name = names[key]
        source = locations.get(name.partition("'")[0], "")
        print(f"{count / 256:8.1f} {inclusive[key] / 256:13.1f} "
              f"{calls[key] / 256:7.2f}  {source} {name}")


if __name__ == "__main__":
    main()
