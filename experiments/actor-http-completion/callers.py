"""Attribute the three aggregate leaves to the nearest visible Plenty function."""
import json
import re
import sys
from collections import Counter
from pathlib import Path


LEAVES = {
    "<plenty_runtime::aggregates::Record>::slots::{closure#0}",
    "<plenty_runtime::ranges::Payload>::bytes",
    "<plenty_runtime::ranges::Payload>::relocate",
}


def function_name(symbol, generics):
    name = generics.get(symbol, symbol.removeprefix("__plenty_fn_"))
    name = name.removeprefix("__plenty_class_")
    # Keep the enclosing class and method, eliding nested type arguments.
    while "[" in name:
        shorter = re.sub(r"\[[^\[\]]*\]", "", name)
        if shorter == name:
            break
        name = shorter
    return name


def main():
    row = json.loads(Path(sys.argv[1]).read_text())
    workers = {lane["home"] for lane in row["lanes"]}
    generics = {}
    for line in Path(sys.argv[2]).read_text().splitlines():
        if line.startswith("#"):
            continue
        fields = line.split(maxsplit=8)
        generics[fields[7]] = fields[8]

    counts = {tid: Counter() for tid in workers}
    for block in sys.stdin.read().strip().split("\n\n"):
        header, *frames = block.splitlines()
        tid, period, event = header.split()
        if int(tid) not in workers or event != "instructions:u:":
            continue
        names = [frame.strip().split(maxsplit=1)[-1] for frame in frames]
        if not names or names[0] not in LEAVES:
            continue
        caller = "unresolved"
        for symbol in names[1:]:
            if symbol == "[unknown]":
                break
            if symbol.startswith("__plenty_fn_"):
                caller = function_name(symbol, generics)
                break
        counts[int(tid)][caller] += int(period)
    if not all(counts.values()):
        raise ValueError("missing aggregate samples on an actor thread")
    print(json.dumps(counts, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
