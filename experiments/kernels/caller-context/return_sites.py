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
    pcs = [
        int(pc, 16) for pc in re.findall(r"call\s+.*Bytes\.get>\n\s*([0-9a-f]+):", code)
    ]
    bases = [
        int(site, 16) for site in re.findall(r"lea\s+.*# ([0-9a-f]+) <\.Ldata", code)
    ]
    assert len(pcs) == len(bases) == 2 and bases[0] == bases[1]
    assert re.search(r"lea\s+0x10\(%rax\),%rdi", code)
    loads = subprocess.check_output(["readelf", "-Wl", binary], text=True)
    data = binary.read_bytes()
    for line in loads.splitlines():
        fields = line.split()
        if fields[:1] == ["LOAD"]:
            offset, base, _, size = (int(s, 16) for s in fields[1:5])
            if base <= bases[0] and bases[0] + 32 <= base + size:
                break
    else:
        raise ValueError("fixture sites outside file-backed segment")

    # Two signed, image-relative offsets per entry. Check lookup at both
    # zero bias and an artificial load bias without reading process memory.
    table = b"".join(
        struct.pack("<ii", pc - base, site - base)
        for pc, site in zip(pcs, (bases[0], bases[1] + 16))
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
            assert (row, col, caller) == (4, column, 0)
            assert index.get(bias + pc - 1) is None
            if not bias:
                print(f"{pc:#x} -> {site:#x} ({row}:{col})")
    print(f"{len(table)} bytes")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
