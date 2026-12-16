"""Offline return-PC map for the two adjacent calls in pair.plenty, x86-64 ELF.

Accept only this fixture's observed register and site layout. A compiler
implementation would need machine call offsets and site relocations instead.
"""

import re
import struct
import subprocess
import sys
from pathlib import Path


def main(binary):
    code = subprocess.check_output(
        [
            "objdump",
            "-d",
            "--no-show-raw-insn",
            "--disassemble=__plenty_fn_pair",
            binary,
        ],
        text=True,
    )
    # Require each site's address in the first argument of caller_enter,
    # then the matching get as the very next call. Reject layout drift.
    enters = re.findall(
        r"lea\s+[^\n]*\(%rip\),%(rdi|rax)\s+# ([0-9a-f]+) <\.Ldata.*>\n"
        r"(\s*[0-9a-f]+:\s+lea\s+0x10\(%rax\),%rdi\n)?"
        r"\s*[0-9a-f]+:\s+call\s+[0-9a-f]+ <plenty_caller_enter>\n"
        r"(?:\s*[0-9a-f]+:\s+mov\s+.*\n)*"
        r"\s*[0-9a-f]+:\s+call\s+.*Bytes\.get>\n\s*([0-9a-f]+):",
        code,
    )
    forms = [(reg, bool(add)) for reg, _, add, _ in enters]
    if forms != [("rdi", False), ("rax", True)] or code.count("Bytes.get>") != 2:
        raise ValueError("unexpected caller or call layout")
    pcs = [int(pc, 16) for _, _, _, pc in enters]
    sites = [int(site, 16) + (16 if add else 0) for _, site, add, _ in enters]
    if sites[1] != sites[0] + 16:
        raise ValueError("fixture sites are not adjacent")
    loads = subprocess.check_output(["readelf", "-Wl", binary], text=True)
    data = binary.read_bytes()
    for line in loads.splitlines():
        fields = line.split()
        if fields[:1] == ["LOAD"]:
            offset, base, _, size = (int(s, 16) for s in fields[1:5])
            if base <= sites[0] and sites[1] + 16 <= base + size:
                break
    else:
        raise ValueError("fixture sites outside file-backed segment")

    # Two signed, image-relative offsets per entry. Check lookup at both
    # zero bias and an artificial load bias without reading process memory.
    table = b"".join(
        struct.pack("<ii", pc - base, site - base)
        for pc, site in zip(pcs, sites)
    )
    for bias in (0, 0x7F1200000000):
        index = {
            bias + base + pc: bias + base + site
            for pc, site in struct.iter_unpack("<ii", table)
        }
        for pc, column in zip(pcs, (6, 19)):
            site = index[bias + pc] - bias
            row, col, _, caller = struct.unpack_from(
                "<IIII", data, offset + site - base
            )
            if (row, col, caller) != (4, column, 0):
                raise ValueError("unexpected fixture source record")
            if bias + pc - 1 in index:
                raise ValueError("adjacent PC should miss")
            if not bias:
                print(f"{pc:#x} -> {site:#x} ({row}:{col})")
    print(f"{len(table)} bytes")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
