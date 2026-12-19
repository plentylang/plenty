"""Exercise the proposed migrations with small, empty and nontrivial inputs."""
from std_cases import pair

# A selected call may legitimately need no storage, for example when a
# short text is inline. Compare against both ordinary and explicit controls.
CASES = {
    "storage": [
        pair("dict_with_capacity[str, str]", "dict[str, str].with_capacity(0)", "0", "len(v) == 0"),
        pair("set_with_capacity[str]", "set[str].with_capacity(1)", "1", "len(v) == 0"),
        pair("empty_dict[str, str]", "dict[str, str]()", "", "len(v) == 0"),
        pair("empty_set[str]", "set[str]()", "", "len(v) == 0"),
        *[pair(f"fixed_{kind}{args}", f"alloc.Fixed{kind.title()}{args}.with_capacity({n})",
               str(n), f"v.capacity() == {n}")
          for kind, args in (("list", "[str]"), ("dict", "[str, str]"), ("set", "[str]"), ("bytes", ""))
          for n in (0, 1)],
    ],
    "maps": [
        pair("into_values", "table.into_values()", "table",
             'len(v) == 2 and v[0] == "Japanese maple" and v[1] == "Douglas fir"',
             'table = {"A long first key": "Japanese maple", "A long second key": "Douglas fir"}?'),
        pair("to_set", "table.keys().to_set()", "table.keys()",
             'len(v) == 2 and "A long first key" in v and len(table) == 2',
             'table = {"A long first key": 1, "A long second key": 2}?'),
        *[pair(method, f"a.{method}(&b)", "&a, &b",
               ('len(v) == 1 and "Japanese maple" in v' if nonempty else "len(v) == 0"),
               'a = {"Japanese maple"}?\nb = {"Japanese maple"}?')
          for method, nonempty in (("union", True), ("intersection", True),
                                   ("difference", False), ("symmetric_difference", False))],
    ],
    "iterables": [
        pair("copy_view", "list(&data[1:])", "&data[1:]", "v[0] == 98u8 and len(v) == 2",
             'data = b"abc"'),
        pair("share_view", "list(&items[:0])", "&items[:0]", "len(v) == 0",
             "items = [Shared(Atomic[u64](10))?]?"),
        pair("slice_clist", "rows[::-1]", "&rows, step=-1", "v.len() == 2 and v[1].count == 4",
             "mut rows = clist[Row]()\nrows.append(Row(4)).unwrap()\nrows.append(Row(6)).unwrap()"),
        pair("list", "list(stream)", "stream", 'len(v) == 2 and v[1] == "tree"', "stream = words()"),
    ],
    "strings": [
        pair("concat_text", '("blue" + "bell")', '"blue", "bell"', 'v == "bluebell"'),
        pair("slice_text", "word[-2::-1]", "word, -2, step=-1", 'v == "Ω ainedrag"',
             'word = "gardenia Ωx"'),
        pair("lower_text", "view.lower()", "view", 'v == "i̇bcdefgh"',
             'label = "xİBCDEFGHy"\nview = &label[1:-1]'),
        pair("upper_text", '"Hauptstraße".upper()', '"Hauptstraße"', 'v == "HAUPTSTRASSE"'),
        *[pair(method + "_text", f'"　Japanese maple　".{method}()', '"　Japanese maple　"', f'v == "{expected}"')
          for method, expected in (("strip", "Japanese maple"), ("lstrip", "Japanese maple　"),
                                   ("rstrip", "　Japanese maple"))],
        pair("strip_text", '"   ".strip()', '"   "', 'v == ""'),
        pair("repeat_text", '"Japanese maple".repeat(0)', '"Japanese maple", 0', 'v == ""'),
        pair("replace_text", '"a🙂".replace("", "-")', '"a🙂", "", "-"', 'v == "-a-🙂-"'),
        pair("join_text", '" ❀ ".join(&parts)', '" ❀ ", &parts', 'v == "oak ❀ maple ❀ "',
             'parts = ["oak", "maple", ""]?'),
        pair("removeprefix_text", '"Japanese maple".removeprefix("oak")', '"Japanese maple", "oak"',
             'v == "Japanese maple"'),
        pair("removesuffix_text", '"Japanese maple".removesuffix("oak")', '"Japanese maple", "oak"',
             'v == "Japanese maple"'),
        pair("split_text", '"::é::🙂::::".split("::")', '"::é::🙂::::", "::"',
             'len(v) == 5 and v[1] == "é" and v[2] == "🙂" and v[4] == ""'),
        pair("split_text", r'"  Japanese maple\t tree  ".split()', r'"  Japanese maple\t tree  "',
             'len(v) == 3 and v[0] == "Japanese" and v[2] == "tree"'),
        pair("splitlines_text", r'"a\r\nb\nc".splitlines(True)', r'"a\r\nb\nc", keepends=True',
             r'len(v) == 3 and v[0] == "a\r\n" and v[1] == "b\n" and v[2] == "c"'),
    ],
    "binary": [
        pair("lower_bytes", r'binary.lower(b"ABC\xff")', r'b"ABC\xff"', r'v.matches(0, b"abc\xff")'),
        pair("upper_bytes", 'binary.upper(b"")', 'b""', 'v.len() == 0'),
        *[pair(method + "_bytes", f'binary.{method}(b"xyokyx", b"yx")', 'b"xyokyx", b"yx"',
               f'v.len() == {len(expected)} and v.matches(0, b"{expected}")')
          for method, expected in (("strip", "ok"), ("lstrip", "okyx"), ("rstrip", "xyok"))],
        pair("replace_bytes", 'binary.replace(b"oak", b"", b"-")', 'b"oak", b"", b"-"',
             'v.len() == 7 and v.matches(0, b"-o-a-k-")'),
        pair("split_bytes", 'binary.split(b"::a::::", b"::")', 'b"::a::::", b"::"',
             'len(v) == 4 and v[0].len() == 0 and v[1].matches(0, b"a") and v[3].len() == 0'),
        pair("split_whitespace_bytes", r'binary.split_whitespace(b"\r \n\t ")', r'b"\r \n\t "', "len(v) == 0"),
        pair("join_bytes", 'binary.join(b"!", &parts)', 'b"!", &parts', 'v.len() == 0',
             'parts = binary.split_whitespace(b"")?'),
    ],
}
