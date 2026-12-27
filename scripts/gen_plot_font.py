#!/usr/bin/env python3
"""Generate Liberation Sans subset TrueType fonts for stdlib/internal/plot_font_data.plenty.

Subsets LiberationSans-Regular.ttf and LiberationSans-Bold.ttf using only the
Python standard library (`struct`, `pathlib`, `argparse`, `sys`), strips
TrueType hinting instructions, remaps composite glyph components, and emits
valid 8-table TrueType fonts (`cmap`, `glyf`, `head`, `hhea`, `hmtx`, `kern`,
`loca`, `maxp`) as Plenty `bytes` literals.

Run from the repository root:

    python3 -B scripts/gen_plot_font.py [--check | --print]
"""

import argparse
import pathlib
import struct
import sys

DEFAULT_REGULAR = pathlib.Path("/usr/share/fonts/liberation-sans-fonts/LiberationSans-Regular.ttf")
DEFAULT_BOLD = pathlib.Path("/usr/share/fonts/liberation-sans-fonts/LiberationSans-Bold.ttf")
DEFAULT_OUTPUT = pathlib.Path(__file__).resolve().parent.parent / "stdlib/internal/plot_font_data.plenty"

# Plotting and typographic symbols outside the contiguous ranges.
EXTRA_SYMBOLS = (
    0x2013,  # EN DASH
    0x2014,  # EM DASH
    0x2018,  # LEFT SINGLE QUOTATION MARK
    0x2019,  # RIGHT SINGLE QUOTATION MARK
    0x201C,  # LEFT DOUBLE QUOTATION MARK
    0x201D,  # RIGHT DOUBLE QUOTATION MARK
    0x2022,  # BULLET
    0x2026,  # HORIZONTAL ELLIPSIS
    0x2030,  # PER MILLE SIGN
    0x2032,  # PRIME
    0x2033,  # DOUBLE PRIME
    0x20AC,  # EURO SIGN
    0x2212,  # MINUS SIGN
    0x221E,  # INFINITY
    0x2248,  # ALMOST EQUAL TO
    0x2260,  # NOT EQUAL TO
    0x2264,  # LESS-THAN OR EQUAL TO
    0x2265,  # GREATER-THAN OR EQUAL TO
)

# Composite glyph component flags (OpenType glyf specification).
ARG_1_AND_2_ARE_WORDS = 0x0001
WE_HAVE_A_SCALE = 0x0008
MORE_COMPONENTS = 0x0020
WE_HAVE_AN_X_AND_Y_SCALE = 0x0040
WE_HAVE_A_TWO_BY_TWO = 0x0080
WE_HAVE_INSTRUCTIONS = 0x0100


def target_codepoints() -> list[int]:
    """Return sorted list of Unicode scalar values to keep in the subset."""
    codes: set[int] = set()
    codes.update(range(0x0020, 0x007F))  # ASCII
    codes.update(range(0x00A0, 0x0100))  # Latin-1 Supplement
    codes.update(range(0x0100, 0x0180))  # Latin Extended-A
    codes.update(range(0x0391, 0x03CA))  # Greek
    codes.update(EXTRA_SYMBOLS)
    return sorted(codes)


def table_checksum(data: bytes) -> int:
    """Compute TrueType 32-bit big-endian checksum over 4-byte padded table bytes."""
    padded = data + (b"\x00" * ((4 - (len(data) % 4)) % 4))
    total = 0
    for (word,) in struct.iter_unpack(">I", padded):
        total = (total + word) & 0xFFFFFFFF
    return total


def binary_search_params(count: int, unit_size: int) -> tuple[int, int, int]:
    """Return (searchRange, entrySelector, rangeShift) for TrueType tables."""
    if count <= 0:
        return (0, 0, 0)
    entry_selector = count.bit_length() - 1
    search_range = unit_size * (1 << entry_selector)
    range_shift = unit_size * count - search_range
    return (search_range, entry_selector, range_shift)


def parse_tables(data: bytes, path: pathlib.Path) -> dict[str, tuple[int, int]]:
    if len(data) < 12:
        raise ValueError(f"{path}: truncated sfnt header")
    sfnt, num_tables = struct.unpack(">IH", data[:6])
    if sfnt not in (0x00010000, 0x74727565):  # 1.0 or 'true'
        raise ValueError(f"{path}: unsupported sfnt version 0x{sfnt:08x}")
    tables: dict[str, tuple[int, int]] = {}
    for index in range(num_tables):
        pos = 12 + index * 16
        tag, _checksum, offset, length = struct.unpack(">4sIII", data[pos : pos + 16])
        tables[tag.decode("ascii")] = (offset, length)
    return tables


def parse_cmap_format4(data: bytes, cmap_off: int, path: pathlib.Path) -> dict[int, int]:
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
    return cmap


def parse_loca(data: bytes, loca_off: int, num_glyphs: int, index_to_loc_fmt: int) -> list[int]:
    offsets: list[int] = []
    if index_to_loc_fmt == 0:
        for i in range(num_glyphs + 1):
            val = struct.unpack(">H", data[loca_off + i * 2 : loca_off + i * 2 + 2])[0]
            offsets.append(val * 2)
    elif index_to_loc_fmt == 1:
        for i in range(num_glyphs + 1):
            val = struct.unpack(">I", data[loca_off + i * 4 : loca_off + i * 4 + 4])[0]
            offsets.append(val)
    else:
        raise ValueError(f"unsupported indexToLocFormat {index_to_loc_fmt}")
    return offsets


def parse_composite_components(glyph_bytes: bytes) -> list[int]:
    """Return all component glyph IDs referenced by a composite glyph."""
    if len(glyph_bytes) < 10:
        return []
    num_contours = struct.unpack(">h", glyph_bytes[:2])[0]
    if num_contours >= 0:
        return []
    pos = 10
    components: list[int] = []
    while True:
        flags, comp_gid = struct.unpack(">HH", glyph_bytes[pos : pos + 4])
        pos += 4
        components.append(comp_gid)
        pos += 4 if (flags & ARG_1_AND_2_ARE_WORDS) else 2
        if flags & WE_HAVE_A_SCALE:
            pos += 2
        elif flags & WE_HAVE_AN_X_AND_Y_SCALE:
            pos += 4
        elif flags & WE_HAVE_A_TWO_BY_TWO:
            pos += 8
        if not (flags & MORE_COMPONENTS):
            break
    return components


def strip_simple_glyph(glyph_bytes: bytes) -> bytes:
    """Strip TrueType instructions and trailing padding from a simple glyph."""
    if len(glyph_bytes) == 0:
        return b""
    num_contours = struct.unpack(">h", glyph_bytes[:2])[0]
    assert num_contours >= 0
    if num_contours == 0:
        return b""
    end_pts_end = 10 + num_contours * 2
    end_pts = struct.unpack(f">{num_contours}H", glyph_bytes[10:end_pts_end])
    num_points = end_pts[-1] + 1
    instr_len = struct.unpack(">H", glyph_bytes[end_pts_end : end_pts_end + 2])[0]
    outline_start = end_pts_end + 2 + instr_len

    # Walk flags, x-coordinates, and y-coordinates to find exact end of outline data.
    pos = outline_start
    flags: list[int] = []
    while len(flags) < num_points:
        flag = glyph_bytes[pos]
        pos += 1
        flags.append(flag)
        if flag & 0x08:  # REPEAT_FLAG
            repeat_count = glyph_bytes[pos]
            pos += 1
            flags.extend([flag] * repeat_count)
    if len(flags) != num_points:
        raise ValueError(f"simple glyph flag count {len(flags)} != num_points {num_points}")

    # X coordinates
    for flag in flags:
        if flag & 0x02:  # X_SHORT_VECTOR
            pos += 1
        elif not (flag & 0x10):  # not X_IS_SAME_OR_POSITIVE_X_SHORT_VECTOR
            pos += 2

    # Y coordinates
    for flag in flags:
        if flag & 0x04:  # Y_SHORT_VECTOR
            pos += 1
        elif not (flag & 0x20):  # not Y_IS_SAME_OR_POSITIVE_Y_SHORT_VECTOR
            pos += 2

    stripped = glyph_bytes[:end_pts_end] + b"\x00\x00" + glyph_bytes[outline_start:pos]
    return stripped


def rewrite_composite_glyph(glyph_bytes: bytes, old_to_new: dict[int, int]) -> bytes:
    """Remap component GIDs and strip WE_HAVE_INSTRUCTIONS from a composite glyph."""
    out = bytearray(glyph_bytes[:10])
    pos = 10
    while True:
        flags, comp_gid = struct.unpack(">HH", glyph_bytes[pos : pos + 4])
        pos += 4
        new_flags = flags & ~WE_HAVE_INSTRUCTIONS
        new_gid = old_to_new[comp_gid]
        out.extend(struct.pack(">HH", new_flags, new_gid))
        extra = 4 if (flags & ARG_1_AND_2_ARE_WORDS) else 2
        if flags & WE_HAVE_A_SCALE:
            extra += 2
        elif flags & WE_HAVE_AN_X_AND_Y_SCALE:
            extra += 4
        elif flags & WE_HAVE_A_TWO_BY_TWO:
            extra += 8
        out.extend(glyph_bytes[pos : pos + extra])
        pos += extra
        if not (flags & MORE_COMPONENTS):
            break
    return bytes(out)


def build_cmap_table(new_cmap: dict[int, int]) -> bytes:
    """Build a minimal cmap table with format 4 referenced by (0, 3) and (3, 1)."""
    # Group consecutive (code, gid) runs where both code and gid increment by 1.
    segments: list[tuple[int, int, int]] = []  # (start_code, end_code, id_delta_u16)
    items = sorted(new_cmap.items())
    idx = 0
    while idx < len(items):
        start_code, start_gid = items[idx]
        end_code = start_code
        prev_gid = start_gid
        idx += 1
        while idx < len(items) and items[idx][0] == end_code + 1 and items[idx][1] == prev_gid + 1:
            end_code = items[idx][0]
            prev_gid = items[idx][1]
            idx += 1
        id_delta_u16 = (start_gid - start_code) & 0xFFFF
        segments.append((start_code, end_code, id_delta_u16))
    # Required sentinel segment.
    segments.append((0xFFFF, 0xFFFF, 1))

    seg_count = len(segments)
    seg_count_x2 = seg_count * 2
    search_range, entry_selector, range_shift = binary_search_params(seg_count, 2)
    subtable_len = 16 + seg_count * 8  # header(14) + endCodes + pad(2) + startCodes + deltas + rangeOffsets

    sub = bytearray()
    sub.extend(struct.pack(">HHHHHHH", 4, subtable_len, 0, seg_count_x2, search_range, entry_selector, range_shift))
    for _start, end, _delta in segments:
        sub.extend(struct.pack(">H", end))
    sub.extend(struct.pack(">H", 0))  # reservedPad
    for start, _end, _delta in segments:
        sub.extend(struct.pack(">H", start))
    for _start, _end, delta in segments:
        sub.extend(struct.pack(">H", delta))
    for _ in segments:
        sub.extend(struct.pack(">H", 0))  # idRangeOffset = 0 for all segments

    assert len(sub) == subtable_len
    # Header (4 bytes) + 2 encoding records (16 bytes) -> subtable offset = 20.
    cmap_header = struct.pack(">HH", 0, 2)
    rec0 = struct.pack(">HHI", 0, 3, 20)  # Unicode BMP
    rec1 = struct.pack(">HHI", 3, 1, 20)  # Windows Unicode BMP
    return cmap_header + rec0 + rec1 + bytes(sub)


def build_kern_table(pairs: list[tuple[int, int, int]]) -> bytes:
    """Build a format 0 horizontal TrueType kern table."""
    sorted_pairs = sorted(pairs, key=lambda p: (p[0] << 16) | p[1])
    n_pairs = len(sorted_pairs)
    sub_len = 14 + n_pairs * 6
    if sub_len > 0xFFFF:
        raise ValueError(f"kern format 0 subtable too large: {sub_len} bytes")
    search_range, entry_selector, range_shift = binary_search_params(n_pairs, 6)
    out = bytearray()
    out.extend(struct.pack(">HH", 0, 1))  # table version 0, nTables = 1
    out.extend(struct.pack(">HHH", 0, sub_len, 0x0001))  # subtable version 0, length, horizontal format 0
    out.extend(struct.pack(">HHHH", n_pairs, search_range, entry_selector, range_shift))
    for left, right, value in sorted_pairs:
        out.extend(struct.pack(">HHh", left, right, value))
    return bytes(out)


def assemble_ttf(tables: dict[str, bytes]) -> bytes:
    """Assemble a valid OpenType/TrueType sfnt binary with checksums and head adjustment."""
    tags = sorted(tables.keys())
    num_tables = len(tags)
    search_range, entry_selector, range_shift = binary_search_params(num_tables, 16)

    # Zero out head.checkSumAdjustment before computing checksums.
    head_bytes = bytearray(tables["head"])
    struct.pack_into(">I", head_bytes, 8, 0)
    tables = dict(tables)
    tables["head"] = bytes(head_bytes)

    header = struct.pack(">IHHHH", 0x00010000, num_tables, search_range, entry_selector, range_shift)
    dir_size = 12 + num_tables * 16
    offset = dir_size

    records = bytearray()
    body = bytearray()
    head_file_offset = 0
    for tag in tags:
        raw = tables[tag]
        if tag == "head":
            head_file_offset = offset
        csum = table_checksum(raw)
        records.extend(struct.pack(">4sIII", tag.encode("ascii"), csum, offset, len(raw)))
        pad = (4 - (len(raw) % 4)) % 4
        body.extend(raw)
        body.extend(b"\x00" * pad)
        offset += len(raw) + pad

    font = bytearray(header + records + body)
    total_checksum = table_checksum(bytes(font))
    adjustment = (0xB1B0AFBA - total_checksum) & 0xFFFFFFFF
    struct.pack_into(">I", font, head_file_offset + 8, adjustment)
    return bytes(font)


def subset_ttf(path: pathlib.Path) -> dict:
    """Subset a TrueType font to the plotting repertoire and return metadata + TTF bytes."""
    data = path.read_bytes()
    tables = parse_tables(data, path)
    for required in ("head", "hhea", "maxp", "cmap", "hmtx", "loca", "glyf"):
        if required not in tables:
            raise ValueError(f"{path}: missing required TrueType table {required!r}")

    head_off, head_len = tables["head"]
    units_per_em = struct.unpack(">H", data[head_off + 18 : head_off + 20])[0]
    index_to_loc_fmt = struct.unpack(">h", data[head_off + 50 : head_off + 52])[0]

    maxp_off, maxp_len = tables["maxp"]
    num_glyphs = struct.unpack(">H", data[maxp_off + 4 : maxp_off + 6])[0]

    hhea_off, hhea_len = tables["hhea"]
    num_hmetrics = struct.unpack(">H", data[hhea_off + 34 : hhea_off + 36])[0]

    # Parse hmtx
    hmtx_off, _ = tables["hmtx"]
    hmetrics: list[tuple[int, int]] = []
    for gid in range(num_hmetrics):
        adv, lsb = struct.unpack(">Hh", data[hmtx_off + gid * 4 : hmtx_off + gid * 4 + 4])
        hmetrics.append((adv, lsb))
    last_adv = hmetrics[-1][0]
    for gid in range(num_hmetrics, num_glyphs):
        lsb_pos = hmtx_off + num_hmetrics * 4 + (gid - num_hmetrics) * 2
        lsb = struct.unpack(">h", data[lsb_pos : lsb_pos + 2])[0]
        hmetrics.append((last_adv, lsb))

    # Parse cmap and loca
    orig_cmap = parse_cmap_format4(data, tables["cmap"][0], path)
    loca_offsets = parse_loca(data, tables["loca"][0], num_glyphs, index_to_loc_fmt)
    glyf_off, _ = tables["glyf"]

    def raw_glyph(gid: int) -> bytes:
        start = loca_offsets[gid]
        end = loca_offsets[gid + 1]
        return data[glyf_off + start : glyf_off + end]

    # Assign new GIDs: 0 = .notdef, then in codepoint order for contiguous cmap runs,
    # then transitive composite components.
    old_to_new: dict[int, int] = {0: 0}
    ordered_old_gids: list[int] = [0]
    kept_codepoints: dict[int, int] = {}

    for code in target_codepoints():
        old_gid = orig_cmap.get(code)
        if old_gid is None or old_gid == 0:
            continue
        if old_gid not in old_to_new:
            old_to_new[old_gid] = len(ordered_old_gids)
            ordered_old_gids.append(old_gid)
        kept_codepoints[code] = old_to_new[old_gid]

    # Transitive closure for composite glyph components.
    queue = list(ordered_old_gids)
    while queue:
        old_gid = queue.pop(0)
        for comp_gid in parse_composite_components(raw_glyph(old_gid)):
            if comp_gid not in old_to_new:
                old_to_new[comp_gid] = len(ordered_old_gids)
                ordered_old_gids.append(comp_gid)
                queue.append(comp_gid)

    new_num_glyphs = len(ordered_old_gids)

    # Build glyf + loca + hmtx
    new_glyf = bytearray()
    new_loca = bytearray()
    new_hmtx = bytearray()
    x_min_all, y_min_all = 32767, 32767
    x_max_all, y_max_all = -32768, -32768
    has_bbox = False
    max_adv = 0

    for old_gid in ordered_old_gids:
        adv, lsb = hmetrics[old_gid]
        if adv > max_adv:
            max_adv = adv
        new_hmtx.extend(struct.pack(">Hh", adv, lsb))

        new_loca.extend(struct.pack(">I", len(new_glyf)))
        raw = raw_glyph(old_gid)
        if len(raw) == 0:
            continue
        num_contours = struct.unpack(">h", raw[:2])[0]
        gx0, gy0, gx1, gy1 = struct.unpack(">hhhh", raw[2:10])
        if not has_bbox:
            x_min_all, y_min_all, x_max_all, y_max_all = gx0, gy0, gx1, gy1
            has_bbox = True
        else:
            x_min_all = min(x_min_all, gx0)
            y_min_all = min(y_min_all, gy0)
            x_max_all = max(x_max_all, gx1)
            y_max_all = max(y_max_all, gy1)

        if num_contours >= 0:
            rewritten = strip_simple_glyph(raw)
        else:
            rewritten = rewrite_composite_glyph(raw, old_to_new)

        if len(rewritten) > 0:
            pad = (4 - (len(rewritten) % 4)) % 4
            new_glyf.extend(rewritten)
            new_glyf.extend(b"\x00" * pad)

    new_loca.extend(struct.pack(">I", len(new_glyf)))

    # Build head (54 bytes, indexToLocFormat = 1)
    new_head = bytearray(data[head_off : head_off + head_len])
    if len(new_head) < 54:
        raise ValueError(f"{path}: head table too short ({len(new_head)})")
    if has_bbox:
        struct.pack_into(">hhhh", new_head, 36, x_min_all, y_min_all, x_max_all, y_max_all)
    struct.pack_into(">h", new_head, 50, 1)  # indexToLocFormat = 1 (32-bit offsets)

    # Build hhea (36 bytes, numberOfHMetrics = new_num_glyphs)
    new_hhea = bytearray(data[hhea_off : hhea_off + hhea_len])
    if len(new_hhea) < 36:
        raise ValueError(f"{path}: hhea table too short ({len(new_hhea)})")
    struct.pack_into(">H", new_hhea, 10, max_adv)
    struct.pack_into(">H", new_hhea, 34, new_num_glyphs)

    # Build maxp (update numGlyphs and maxSizeOfInstructions = 0)
    new_maxp = bytearray(data[maxp_off : maxp_off + maxp_len])
    struct.pack_into(">H", new_maxp, 4, new_num_glyphs)
    if len(new_maxp) >= 28:
        struct.pack_into(">H", new_maxp, 26, 0)  # maxSizeOfInstructions = 0

    # Build cmap
    new_cmap_table = build_cmap_table(kept_codepoints)

    # Parse and subset kern format 0 pairs
    kept_kern: dict[tuple[int, int], int] = {}
    if "kern" in tables:
        kern_off, _ = tables["kern"]
        _kver, num_kern_tables = struct.unpack(">HH", data[kern_off : kern_off + 4])
        pos = kern_off + 4
        for _ in range(num_kern_tables):
            _sver, sub_len, coverage = struct.unpack(">HHH", data[pos : pos + 6])
            fmt = coverage >> 8
            is_horiz_kern = (coverage & 0x0007) == 0x0001
            if fmt == 0 and is_horiz_kern:
                n_pairs = struct.unpack(">H", data[pos + 6 : pos + 8])[0]
                pair_pos = pos + 14
                for _ in range(n_pairs):
                    left_gid, right_gid, value = struct.unpack(">HHh", data[pair_pos : pair_pos + 6])
                    pair_pos += 6
                    if left_gid in old_to_new and right_gid in old_to_new and value != 0:
                        kept_kern[(old_to_new[left_gid], old_to_new[right_gid])] = value
            pos += sub_len

    new_kern_table = build_kern_table([(l, r, v) for (l, r), v in kept_kern.items()])

    # Extract version from name table for header comment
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

    ttf_bytes = assemble_ttf({
        "cmap": new_cmap_table,
        "glyf": bytes(new_glyf),
        "head": bytes(new_head),
        "hhea": bytes(new_hhea),
        "hmtx": bytes(new_hmtx),
        "kern": new_kern_table,
        "loca": bytes(new_loca),
        "maxp": bytes(new_maxp),
    })

    return {
        "version": version,
        "units_per_em": units_per_em,
        "num_glyphs": new_num_glyphs,
        "num_codepoints": len(kept_codepoints),
        "num_kern_pairs": len(kept_kern),
        "old_to_new": old_to_new,
        "ttf": ttf_bytes,
    }


def bytes_literal(data: bytes) -> str:
    """Encode bytes as a single-line Plenty b\"...\" literal."""
    out = []
    for byte in data:
        if 0x20 <= byte < 0x7F and byte not in (0x22, 0x5C):
            out.append(chr(byte))
        else:
            out.append(f"\\x{byte:02x}")
    return 'b"' + "".join(out) + '"'


def generate_plenty(regular: dict, bold: dict) -> str:
    """Emit stdlib/internal/plot_font_data.plenty content."""
    lines = [
        "",
        f"# Generated by scripts/gen_plot_font.py from Liberation Sans ({regular['version']}, UPM={regular['units_per_em']}).",
        "# Subset TrueType font data derives from Liberation Sans, Digitized data",
        "# copyright (c) 2010 Google Corporation and Copyright (c) 2012 Red Hat, Inc.,",
        "# under the SIL Open Font License 1.1",
        "# (scripts/release/licenses/liberation-sans-OFL-1.1.txt).",
        f"# Regular: {len(regular['ttf'])} bytes ({regular['num_glyphs']} glyphs, {regular['num_codepoints']} codepoints, {regular['num_kern_pairs']} kern pairs).",
        f"# Bold: {len(bold['ttf'])} bytes ({bold['num_glyphs']} glyphs, {bold['num_codepoints']} codepoints, {bold['num_kern_pairs']} kern pairs).",
        "",
        "def liberation_sans_regular_ttf() -> bytes:",
        f"    {bytes_literal(regular['ttf'])}",
        "",
        "def liberation_sans_bold_ttf() -> bytes:",
        f"    {bytes_literal(bold['ttf'])}",
        "",
    ]
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--regular", type=pathlib.Path, default=DEFAULT_REGULAR)
    parser.add_argument("--bold", type=pathlib.Path, default=DEFAULT_BOLD)
    parser.add_argument("--output", type=pathlib.Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--print", dest="print_only", action="store_true", help="print generated Plenty to stdout")
    parser.add_argument("--check", action="store_true", help="fail if output file is out of date")
    args = parser.parse_args()

    regular = subset_ttf(args.regular)
    bold = subset_ttf(args.bold)
    generated = generate_plenty(regular, bold)

    if args.print_only:
        sys.stdout.write(generated)
        return 0

    if args.check:
        if not args.output.is_file():
            print(f"{args.output} does not exist", file=sys.stderr)
            return 1
        existing = args.output.read_text(encoding="utf-8")
        if existing != generated:
            print(f"{args.output} generated font data is out of date", file=sys.stderr)
            return 1
        return 0

    args.output.write_text(generated, encoding="utf-8")
    print(
        f"wrote Liberation Sans subset TTFs ({regular['version']}, UPM={regular['units_per_em']}): "
        f"regular={len(regular['ttf'])}B ({regular['num_glyphs']} glyphs, {regular['num_kern_pairs']} kern), "
        f"bold={len(bold['ttf'])}B ({bold['num_glyphs']} glyphs, {bold['num_kern_pairs']} kern) -> {args.output}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
