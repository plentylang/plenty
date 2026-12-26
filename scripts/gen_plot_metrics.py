#!/usr/bin/env python3
"""Generate Liberation Sans font metrics for stdlib/internal/plot_metrics.plenty.

Parses TrueType tables (`head`, `maxp`, `hhea`, `hmtx`, `cmap` format 4, `kern`
format 0, and `name`) using only the Python standard library. Run from the
repository root:

    python3 -B scripts/gen_plot_metrics.py [--check | --print]
"""

import argparse
import pathlib
import struct
import sys

DEFAULT_REGULAR = pathlib.Path("/usr/share/fonts/liberation-sans-fonts/LiberationSans-Regular.ttf")
DEFAULT_BOLD = pathlib.Path("/usr/share/fonts/liberation-sans-fonts/LiberationSans-Bold.ttf")
DEFAULT_MODULE = pathlib.Path(__file__).resolve().parent.parent / "stdlib/internal/plot_metrics.plenty"

BEGIN = "# BEGIN GENERATED METRICS"
END = "# END GENERATED METRICS"

# Contiguous blocks stored as packed big-endian u16 advance widths (in font units).
BLOCKS = (
    ("ascii", 0x0020, 0x007E),
    ("latin1", 0x00A0, 0x00FF),
    ("latin_ext_a", 0x0100, 0x017F),
    ("greek", 0x0391, 0x03C9),
)

# Plotting and typographic symbols outside the contiguous blocks above.
# Note: ° (U+00B0), ± (U+00B1), µ (U+00B5), × (U+00D7) live in `latin1`.
EXTRA_SYMBOLS = (
    0x2013,  # EN DASH
    0x2014,  # EM DASH
    0x2018,  # LEFT SINGLE QUOTATION MARK
    0x2019,  # RIGHT SINGLE QUOTATION MARK
    0x201C,  # LEFT DOUBLE QUOTATION MARK
    0x201D,  # RIGHT DOUBLE QUOTATION MARK
    0x2022,  # BULLET
    0x2026,  # HORIZONTAL ELLIPSIS
    0x20AC,  # EURO SIGN
    0x2212,  # MINUS SIGN
    0x221E,  # INFINITY
    0x2264,  # LESS-THAN OR EQUAL TO
    0x2265,  # GREATER-THAN OR EQUAL TO
)


def parse_ttf(path: pathlib.Path) -> dict:
    """Parse TrueType metrics needed for horizontal layout and ASCII kerning."""
    data = path.read_bytes()
    if len(data) < 12:
        raise ValueError(f"{path}: truncated sfnt header")
    _sfnt, num_tables = struct.unpack(">IH", data[:6])
    tables: dict[str, tuple[int, int]] = {}
    for index in range(num_tables):
        pos = 12 + index * 16
        tag, _checksum, offset, length = struct.unpack(">4sIII", data[pos : pos + 16])
        tables[tag.decode("ascii")] = (offset, length)

    for required in ("head", "maxp", "hhea", "hmtx", "cmap"):
        if required not in tables:
            raise ValueError(f"{path}: missing required TrueType table {required!r}")

    # head: unitsPerEm at byte offset 18
    head_off, _ = tables["head"]
    units_per_em = struct.unpack(">H", data[head_off + 18 : head_off + 20])[0]

    # maxp: numGlyphs at byte offset 4
    maxp_off, _ = tables["maxp"]
    num_glyphs = struct.unpack(">H", data[maxp_off + 4 : maxp_off + 6])[0]

    # hhea: numberOfHMetrics at byte offset 34
    hhea_off, _ = tables["hhea"]
    num_hmetrics = struct.unpack(">H", data[hhea_off + 34 : hhea_off + 36])[0]

    # hmtx: num_hmetrics (advanceWidth: u16, lsb: i16) records; remaining glyphs reuse last advance
    hmtx_off, _ = tables["hmtx"]
    advances: list[int] = []
    for gid in range(num_hmetrics):
        advance, _lsb = struct.unpack(">Hh", data[hmtx_off + gid * 4 : hmtx_off + gid * 4 + 4])
        advances.append(advance)
    if not advances:
        raise ValueError(f"{path}: empty hmtx table")
    last_advance = advances[-1]
    while len(advances) < num_glyphs:
        advances.append(last_advance)

    # cmap: select Unicode BMP format 4 subtable (platform 3 enc 1, or platform 0 enc 3)
    cmap_off, _ = tables["cmap"]
    _version, num_subtables = struct.unpack(">HH", data[cmap_off : cmap_off + 4])
    subtable_off = None
    for sub in range(num_subtables):
        rec = cmap_off + 4 + sub * 8
        platform_id, encoding_id, rel_off = struct.unpack(">HHI", data[rec : rec + 8])
        fmt = struct.unpack(">H", data[cmap_off + rel_off : cmap_off + rel_off + 2])[0]
        if fmt == 4 and ((platform_id == 3 and encoding_id == 1) or (platform_id == 0 and encoding_id == 3)):
            subtable_off = cmap_off + rel_off
            if platform_id == 3:
                break
    if subtable_off is None:
        raise ValueError(f"{path}: no Unicode BMP cmap format 4 subtable found")

    _fmt, _length, _lang, seg_count_x2 = struct.unpack(">HHHH", data[subtable_off : subtable_off + 8])
    seg_count = seg_count_x2 // 2
    end_off = subtable_off + 14
    start_off = end_off + seg_count * 2 + 2
    delta_off = start_off + seg_count * 2
    range_off = delta_off + seg_count * 2

    cmap: dict[int, int] = {}
    for seg in range(seg_count):
        end_code = struct.unpack(">H", data[end_off + seg * 2 : end_off + seg * 2 + 2])[0]
        start_code = struct.unpack(">H", data[start_off + seg * 2 : start_off + seg * 2 + 2])[0]
        id_delta = struct.unpack(">h", data[delta_off + seg * 2 : delta_off + seg * 2 + 2])[0]
        id_range_offset = struct.unpack(">H", data[range_off + seg * 2 : range_off + seg * 2 + 2])[0]
        if start_code == 0xFFFF:
            break
        for code in range(start_code, end_code + 1):
            if id_range_offset == 0:
                gid = (code + id_delta) & 0xFFFF
            else:
                glyph_pos = range_off + seg * 2 + id_range_offset + (code - start_code) * 2
                gid = struct.unpack(">H", data[glyph_pos : glyph_pos + 2])[0]
                if gid != 0:
                    gid = (gid + id_delta) & 0xFFFF
            if gid != 0:
                cmap[code] = gid

    # kern: format 0 horizontal kerning pairs restricted to printable ASCII
    gid_to_ascii = {cmap[code]: code for code in range(32, 127) if code in cmap}
    kern_pairs: dict[tuple[int, int], int] = {}
    if "kern" in tables:
        kern_off, _ = tables["kern"]
        _kver, num_kern_tables = struct.unpack(">HH", data[kern_off : kern_off + 4])
        pos = kern_off + 4
        for _ in range(num_kern_tables):
            _sver, sub_len, coverage = struct.unpack(">HHH", data[pos : pos + 6])
            fmt = coverage >> 8
            is_horizontal = (coverage & 0x0001) != 0
            if fmt == 0 and is_horizontal:
                num_pairs = struct.unpack(">H", data[pos + 6 : pos + 8])[0]
                pair_pos = pos + 14
                for _ in range(num_pairs):
                    left_gid, right_gid, value = struct.unpack(">HHh", data[pair_pos : pair_pos + 6])
                    pair_pos += 6
                    if left_gid in gid_to_ascii and right_gid in gid_to_ascii and value != 0:
                        kern_pairs[(gid_to_ascii[left_gid], gid_to_ascii[right_gid])] = value
            pos += sub_len

    # name: font version string (nameID=5)
    version = "unknown"
    if "name" in tables:
        name_off, _ = tables["name"]
        _nfmt, count, str_off = struct.unpack(">HHH", data[name_off : name_off + 6])
        for index in range(count):
            rec = name_off + 6 + index * 12
            pid, _eid, _lid, nid, length, soff = struct.unpack(">HHHHHH", data[rec : rec + 12])
            if nid == 5 and pid == 3:
                version = data[name_off + str_off + soff : name_off + str_off + soff + length].decode(
                    "utf-16-be", errors="replace"
                ).strip()
                break

    code_advances = {code: advances[gid] for code, gid in cmap.items() if gid < len(advances)}
    return {
        "units_per_em": units_per_em,
        "version": version,
        "advances": code_advances,
        "kern": kern_pairs,
    }


def bytes_literal(data: bytes) -> str:
    out = []
    for byte in data:
        if 0x20 <= byte < 0x7F and byte not in (0x22, 0x5C):
            out.append(chr(byte))
        else:
            out.append(f"\\x{byte:02x}")
    return 'b"' + "".join(out) + '"'


def pack_block(advances: dict[int, int], start: int, end: int) -> bytes:
    return b"".join(advances.get(code, 0).to_bytes(2, "big") for code in range(start, end + 1))


def format_symbol_match(advances: dict[int, int], upm: int) -> list[str]:
    by_adv: dict[int, list[int]] = {}
    for code in EXTRA_SYMBOLS:
        adv = advances.get(code, 0)
        if adv > 0:
            by_adv.setdefault(adv, []).append(code)
    lines = ["    match code:"]
    for adv in sorted(by_adv):
        patterns = " | ".join(f"{code}u32" for code in by_adv[adv])
        lines.append(f"        case {patterns}:")
        lines.append(f"            {adv}.0 / {upm}.0")
    lines.append("        case _:")
    lines.append("            -1.0")
    return lines


def format_kern_fn(fn_name: str, kern_pairs: dict[tuple[int, int], int], upm: int) -> list[str]:
    lines = [
        f"def {fn_name}(left: u32, right: u32) -> f64:",
        "    if left < 32u32 or left > 126u32 or right < 32u32 or right > 126u32:",
        "        return 0.0",
        "    pair = (left << 8u32) | right",
        "    match pair:",
    ]
    by_val: dict[int, list[int]] = {}
    for (left, right), val in sorted(kern_pairs.items()):
        by_val.setdefault(val, []).append((left << 8) | right)
    for val in sorted(by_val):
        patterns = " | ".join(f"{pair}u32" for pair in by_val[val])
        lines.append(f"        case {patterns}:")
        lines.append(f"            {val}.0 / {upm}.0")
    lines.append("        case _:")
    lines.append("            0.0")
    return lines


def generate_plenty(regular: dict, bold: dict | None) -> str:
    upm = regular["units_per_em"]
    if bold is not None and bold["units_per_em"] != upm:
        raise ValueError(f"unitsPerEm mismatch: regular={upm}, bold={bold['units_per_em']}")

    lines = [
        BEGIN,
        f"# Generated by scripts/gen_plot_metrics.py from Liberation Sans ({regular['version']}, UPM={upm}).",
        "# Metrics derive from Liberation Sans, Digitized data copyright (c) 2010 Google Corporation",
        "# and Copyright (c) 2012 Red Hat, Inc., under the SIL Open Font License 1.1",
        "# (scripts/release/licenses/liberation-sans-OFL-1.1.txt).",
        "",
        "def metric_u16(table: bytes, index: i64) -> i64:",
        "    # Callers pass valid glyph offsets within each fixed two-byte-per-glyph table.",
        "    unchecked:",
        "        pos = index * 2",
        "        i64(table[pos]) * 256 + i64(table[pos + 1])",
        "",
        "def is_wide_scalar(code: u32) -> bool:",
        "    (code >= 0x2E80u32 and code <= 0x9FFFu32) or (code >= 0xAC00u32 and code <= 0xD7AFu32) or (code >= 0xF900u32 and code <= 0xFAFFu32) or (code >= 0xFF01u32 and code <= 0xFF60u32) or (code >= 0xFFE0u32 and code <= 0xFFE6u32) or (code >= 0x1F300u32 and code <= 0x1FAFFu32) or (code >= 0x20000u32 and code <= 0x3FFFFu32)",
        "",
    ]

    # Packed advance tables for Regular
    for name, start, end in BLOCKS:
        packed = pack_block(regular["advances"], start, end)
        lines.append(f"def liberation_regular_{name}() -> bytes:")
        lines.append(f"    {bytes_literal(packed)}")
        lines.append("")

    lines.append("def liberation_regular_symbol(code: u32) -> f64:")
    lines.extend(format_symbol_match(regular["advances"], upm))
    lines.append("")

    space_adv = regular["advances"].get(32, 569)
    lines.extend([
        "def liberation_advance(code: u32) -> f64:",
        "    if code < 32u32:",
        f"        return {space_adv}.0 / {upm}.0 if code == 9u32 else 0.0",
        "    if code <= 126u32:",
        f"        return f64(metric_u16(liberation_regular_ascii(), i64(code - 32u32))) / {upm}.0",
        "    if code >= 160u32 and code <= 255u32:",
        "        units = metric_u16(liberation_regular_latin1(), i64(code - 160u32))",
        "        if units > 0:",
        f"            return f64(units) / {upm}.0",
        "    if code >= 256u32 and code <= 383u32:",
        "        units = metric_u16(liberation_regular_latin_ext_a(), i64(code - 256u32))",
        "        if units > 0:",
        f"            return f64(units) / {upm}.0",
        "    if code >= 0x0391u32 and code <= 0x03C9u32:",
        "        units = metric_u16(liberation_regular_greek(), i64(code - 0x0391u32))",
        "        if units > 0:",
        f"            return f64(units) / {upm}.0",
        "    symbol = liberation_regular_symbol(code)",
        "    if symbol >= 0.0:",
        "        return symbol",
        "    1.0 if is_wide_scalar(code) else 0.556",
        "",
    ])

    lines.extend(format_kern_fn("liberation_kern", regular["kern"], upm))
    lines.append("")

    if bold is not None:
        for name, start, end in BLOCKS:
            packed = pack_block(bold["advances"], start, end)
            lines.append(f"def liberation_bold_{name}() -> bytes:")
            lines.append(f"    {bytes_literal(packed)}")
            lines.append("")

        lines.append("def liberation_bold_symbol(code: u32) -> f64:")
        lines.extend(format_symbol_match(bold["advances"], upm))
        lines.append("")

        bold_space = bold["advances"].get(32, space_adv)
        lines.extend([
            "def liberation_advance_bold(code: u32) -> f64:",
            "    if code < 32u32:",
            f"        return {bold_space}.0 / {upm}.0 if code == 9u32 else 0.0",
            "    if code <= 126u32:",
            f"        return f64(metric_u16(liberation_bold_ascii(), i64(code - 32u32))) / {upm}.0",
            "    if code >= 160u32 and code <= 255u32:",
            "        units = metric_u16(liberation_bold_latin1(), i64(code - 160u32))",
            "        if units > 0:",
            f"            return f64(units) / {upm}.0",
            "    if code >= 256u32 and code <= 383u32:",
            "        units = metric_u16(liberation_bold_latin_ext_a(), i64(code - 256u32))",
            "        if units > 0:",
            f"            return f64(units) / {upm}.0",
            "    if code >= 0x0391u32 and code <= 0x03C9u32:",
            "        units = metric_u16(liberation_bold_greek(), i64(code - 0x0391u32))",
            "        if units > 0:",
            f"            return f64(units) / {upm}.0",
            "    symbol = liberation_bold_symbol(code)",
            "    if symbol >= 0.0:",
            "        return symbol",
            "    1.0 if is_wide_scalar(code) else 0.556 * 1.05",
            "",
        ])
        lines.extend(format_kern_fn("liberation_kern_bold", bold["kern"], upm))
    else:
        lines.extend([
            "def liberation_advance_bold(code: u32) -> f64:",
            "    1.0 if is_wide_scalar(code) else liberation_advance(code) * 1.05",
            "",
            "def liberation_kern_bold(left: u32, right: u32) -> f64:",
            "    liberation_kern(left, right)",
        ])

    lines.append(END)
    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--regular", type=pathlib.Path, default=DEFAULT_REGULAR)
    parser.add_argument("--bold", type=pathlib.Path, default=DEFAULT_BOLD)
    parser.add_argument("--no-bold", action="store_true", help="skip Bold font and scale Regular")
    parser.add_argument("--module", type=pathlib.Path, default=DEFAULT_MODULE)
    parser.add_argument("--print", dest="print_only", action="store_true", help="print generated Plenty to stdout")
    parser.add_argument("--check", action="store_true", help="fail if module generated section is out of date")
    args = parser.parse_args()

    regular = parse_ttf(args.regular)
    bold = None if args.no_bold or not args.bold.is_file() else parse_ttf(args.bold)
    generated = generate_plenty(regular, bold)

    if args.print_only:
        sys.stdout.write(generated)
        return 0

    source = args.module.read_text(encoding="utf-8")
    start = source.index(BEGIN)
    stop = source.index(END) + len(END) + 1
    updated = source[:start] + generated + source[stop:]
    if args.check:
        if updated != source:
            print(f"{args.module} generated metrics are out of date", file=sys.stderr)
            return 1
        return 0

    args.module.write_text(updated, encoding="utf-8")
    print(
        f"wrote Liberation Sans metrics ({regular['version']}, UPM={regular['units_per_em']}, "
        f"regular kern={len(regular['kern'])}, bold={'yes' if bold else 'no'}) to {args.module}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
