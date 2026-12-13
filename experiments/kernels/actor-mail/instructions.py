"""Group hot instructions in the actor-mail Callgrind dump by x86 mnemonic."""

import collections
import re
import subprocess
import sys


def classify(op, args):
    if op.startswith("j"):
        return "branches"
    if op.startswith(("cmp", "test", "and")):
        return "tests and masks"
    if op.startswith("mov") and "(" in args:
        return "loads and stores"
    if op.startswith(("mov", "lea")):
        return "moves and addresses"
    if op.startswith(("call", "ret")):
        return "calls and returns"
    return "arithmetic, shifts and conditional moves"


def count(binary, dump):
    text = subprocess.check_output(["objdump", "-d", "--no-show-raw-insn", binary], text=True)
    pattern = r"^\s*([0-9a-f]+):\s*([a-z0-9]+) *(.*)$"
    code = {int(addr, 16): classify(op, args)
            for addr, op, args in re.findall(pattern, text, re.MULTILINE)}
    counts = collections.Counter()
    cost = False
    with open(dump) as lines:
        for line in lines:
            if line.startswith("calls="):
                cost = True
            elif line.startswith("0x"):
                if cost:
                    # Inclusive cost of the callee, already counted at its own PCs.
                    cost = False
                    continue
                addr, _, hits = line.split()[:3]
                pc = int(addr, 16)
                # Each path runs 500,000 times. Exclude cold setup and teardown.
                if pc in code and int(hits) >= 400000:
                    counts[code[pc]] += int(hits)
    for category, hits in sorted(counts.items()):
        print(f"{category}: {hits / 1e6:.1f}")
    print(f"total: {counts.total() / 1e6:.1f}")


if __name__ == "__main__":
    count(*sys.argv[1:])
