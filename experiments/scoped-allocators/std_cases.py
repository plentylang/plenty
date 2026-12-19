"""Inputs for audit_std. Build sources and destinations before each measured call."""
from typing import NamedTuple


class Probe(NamedTuple):
    name: str
    call: str
    check: str
    explicit: str = ""
    setup: str = ""


def pair(name, call, arguments, check, setup=""):
    """Match ordinary syntax with a method of std.alloc.Allocator."""
    method = name.partition("[")[0]
    return Probe(method, call, check, f"out.{name}({arguments})", setup)


NUMBERS = "items = [5, 7, 9]?"
TABLE = "table = {1: 11, 2: 22, 3: 33}?"
SETS = "a = {1, 2, 3}?\nb = {3, 4}?"
KEYS = "a = {1: 11, 2: 22, 3: 33}?\nb = {3: 33, 4: 44}?"
ALGEBRA = {
    "union": (1, 2, 3, 4),
    "intersection": (3,),
    "difference": (1, 2),
    "symmetric_difference": (1, 2, 4),
}


def algebra(left, right, args, setup, label=""):
    for method, members in ALGEBRA.items():
        check = [f"len(v) == {len(members)}", *(f"{i} in v" for i in members)]
        yield Probe(label + method, f"{left}.{method}({right})", " and ".join(check),
                    f"out.{method}({args})", setup)


def overload(call, check, setup="", *, last=False):
    target, rest = call[:-1].split("(", 1)
    args = [rest, "&out"] if last else ["&out", rest]
    return Probe(target.split(".")[-1], call, check, f"{target}_in({', '.join(filter(None, args))})", setup)


COUNTS = """mut counts = Counter[i64]()?
for i in range(32):
    counts.add(i, i).unwrap()"""
URL = '"https://garden.example/trees/maple?area=west"'
QUERY = '"tree=maple&place=west"'
TREE = r"""limits = json.limits()
tree = json.parse_text("[123456789,987654321]", &limits).unwrap()"""
DATABASE = """mut db = sql.memory(65536).unwrap()
mut stmt = db.prepare("SELECT 'A large maple tree' AS species_name, x'ff00' AS image").unwrap()"""
STORE = """mut store = kv.memory().unwrap()
store.put("plants", b"name", b"maple").unwrap()"""


GRAPH = """mut g = DiGraph[i64, i64]()?
first = g.add_node(1)?
second = g.add_node(2)?
drop(g.add_edge(first, second, 3)?)"""
TEXT = '"Maple trees and oak trees."'
FILE = 'location = path.from_text("trees/maple.txt").unwrap()'
CSV = r"""input = io.cursor(binary.from_bytes(b"maple,oak tree,ash\r\n")?)
mut reader = csv.reader(input, &csv.rfc4180(), 32).unwrap()
mut record = csv.record().unwrap()
drop(reader.read(&mut record).unwrap())"""


CASES = {
    "markdown": ("import std.markdown as md", [
        Probe("to_html", 'md.to_html("Four ordinary words here", &bounds)',
              'v == "<p>Four ordinary words here</p>\\n"', setup="bounds = md.limits()"),
    ]),
    "maps": ("", [
        pair("into_values", "table.into_values()", "table", "v[0] == 11 and v[2] == 33", TABLE),
        Probe("into_keys", "table.into_keys()", "v[0] == 1 and v[2] == 3", setup=TABLE),
        Probe("keys_snapshot", "table.keys_snapshot()", "v[1] == 2 and table[2] == 22", setup=TABLE),
        Probe("values_snapshot", "table.values_snapshot()", "v[1] == 22 and table[2] == 22", setup=TABLE),
        pair("to_set", "table.keys().to_set()", "table.keys()", "len(v) == 3 and 2 in v", TABLE),
        *algebra("a", "&b", "&a, &b", SETS),
        *algebra("a.keys()", "b.keys()", "a.keys(), b.keys()", KEYS, "views_"),
        *algebra("a.keys()", "&b", "a.keys(), &b", "a = {1: 11, 2: 22, 3: 33}?\nb = {3, 4}?", "left_"),
        *algebra("a", "b.keys()", "&a, b.keys()", "a = {1, 2, 3}?\nb = {3: 33, 4: 44}?", "right_"),
        Probe("move_boxes", "table.into_values()", 'str.repr(v).unwrap() == "[Box(11), Box(22)]"', "out.into_values(table)",
              "table = {1: Box(11)?, 2: Box(22)?}?"),
        Probe("move_keys", "table.into_keys()", 'v[1] == "Second tree"',
              setup='table = {"First tree": Box(11)?, "Second tree": Box(22)?}?'),
    ]),
    "storage": ("import std.alloc as alloc", [
        pair("empty_list[i64]", "list[i64]()", "", "len(v) == 0"),
        pair("empty_dict[i64, i64]", "dict[i64, i64]()", "", "len(v) == 0"),
        pair("empty_set[i64]", "set[i64]()", "", "len(v) == 0"),
        pair("list_with_capacity[i64]", "list[i64].with_capacity(64)", "64", "len(v) == 0"),
        pair("dict_with_capacity[i64, str]", "dict[i64, str].with_capacity(64)", "64", "len(v) == 0"),
        pair("set_with_capacity[i64]", "set[i64].with_capacity(64)", "64", "len(v) == 0"),
        pair("fixed_list[i64]", "alloc.FixedList[i64].with_capacity(64)", "64", "v.capacity() == 64"),
        pair("fixed_dict[i64, str]", "alloc.FixedDict[i64, str].with_capacity(64)", "64", "v.capacity() == 64"),
        pair("fixed_set[i64]", "alloc.FixedSet[i64].with_capacity(64)", "64", "v.capacity() == 64"),
        pair("fixed_bytes", "alloc.FixedBytes.with_capacity(64)", "64", "v.capacity() == 64"),
        pair("copy", "copy(items)", "&items", "v == items", NUMBERS),
        Probe("borrowed_copy", "copy(&items)", "v == items", "out.copy(&items)", NUMBERS),
        Probe("copy_referent", "copy(refs)", "v == items", "out.copy(refs)", NUMBERS + "\nrefs = &items"),
        Probe("copy_nested", "copy(&items)", 'str.repr(v).unwrap() == "[Box(12), Box(34)]" and len(items) == 2', "out.copy(&items)",
              "items = [Box(12)?, Box(34)?]?"),
        pair("box", "Box(42)", "42", "*v == 42"),
        pair("slice", "items[1:3]", "&items, 1, 3", "len(v) == 2 and v[0] == 7", NUMBERS),
    ]),
    "iterables": ("""from std.atomic import Atomic, Ordering

class Row:
    count: i64

def numbers() -> Generator[i64]:
    yield 11
    yield 22

def words() -> Generator[str]:
    yield "maple"
    yield "tree"
""", [
        pair("list", "list(stream)", "stream", "v[0] == 11 and v[1] == 22", "stream = numbers()"),
        pair("join_text_stream", '" ".join(stream)', '" ", stream', 'v == "maple tree"', "stream = words()"),
        pair("slice_clist", "rows[1:]", "&rows, 1", "v.len() == 1 and v[0].count == 6",
             "mut rows = clist[Row]()\nrows.append(Row(4)).unwrap()\nrows.append(Row(6)).unwrap()"),
        Probe("clist_with_capacity", "clist[Row].with_capacity(64)", "v.capacity() >= 64"),
        pair("copy_view", "list(&items[1:])", "&items[1:]", "v[0] == 7 and len(v) == 2", NUMBERS),
        Probe("copy_box_view", "list(&items[1:])", 'str.repr(v).unwrap() == "[Box(12), Box(24)]"', "out.copy_view(&items[1:])",
              "items = [Box(10)?, Box(12)?, Box(24)?]?"),
        pair("share_view", "list(&items[1:])", "&items[1:]",
             "len(v) == 1 and v[0].load(Ordering.Relaxed) == 12",
             "items = [Shared(Atomic[u64](10))?, Shared(Atomic[u64](12))?]?"),
        *[pair(method, f"items.{method}(key)", "&mut items, &key",
               "items[0] == 3 and items[2] == 9",
               "mut items = [9, 3, 5]?\nkey = def(x: &i64) -> i64:\n    *x")
          for method in ("sort_stable_by_key", "sort_by_cached_key")],
    ]),
    "strings": ("", [
        *[pair(method + "_text", f'"  Maple Tree  ".{method}()', '"  Maple Tree  "', f'v == "{expected}"')
          for method, expected in (("lower", "  maple tree  "), ("upper", "  MAPLE TREE  "),
                                   ("strip", "Maple Tree"), ("lstrip", "Maple Tree  "), ("rstrip", "  Maple Tree"))],
        pair("slice_text", '"Maple Trees"[1:]', '"Maple Trees", 1', 'v == "aple Trees"'),
        pair("quote_text", 'str.repr("Maple Tree")', '"Maple Tree"', r'v == "\"Maple Tree\""'),
        pair("concat_text", '"Maple " + "Tree"', '"Maple ", "Tree"', 'v == "Maple Tree"'),
        pair("repeat_text", '"Maple".repeat(2)', '"Maple", 2', 'v == "MapleMaple"'),
        pair("replace_text", '"Maple Tree".replace("Tree", "Wood")', '"Maple Tree", "Tree", "Wood"', 'v == "Maple Wood"'),
        pair("removeprefix_text", '"1. Maple Tree".removeprefix("1. ")', '"1. Maple Tree", "1. "', 'v == "Maple Tree"'),
        pair("removesuffix_text", '"Maple Tree!".removesuffix("!")', '"Maple Tree!", "!"', 'v == "Maple Tree"'),
        pair("split_text", '"Maple Tree,Oak".split(",")', '"Maple Tree,Oak", ","', 'len(v) == 2 and v[0] == "Maple Tree"'),
        pair("splitlines_text", r'"Maple Tree\nOak".splitlines()', r'"Maple Tree\nOak"', 'len(v) == 2 and v[1] == "Oak"'),
        pair("join_text", '" ".join(&parts)', '" ", &parts', 'v == "Maple Tree"', 'parts = ["Maple", "Tree"]?'),
    ]),
    "binary": ("import std.bytes as binary", [
        pair("bytes_with_capacity", "binary.with_capacity(64)", "64", "v.capacity() >= 64"),
        pair("slice_bytes", "data.slice(1, 5)", "&data, 1, 5", 'v.len() == 4 and v.matches(0, b"aple")',
             'data = binary.from_bytes(b"Maple Tree")?'),
        *[pair(method + "_bytes", f'binary.{method}(b"  Maple Tree  ")', 'b"  Maple Tree  "',
               f'v.len() == {len(expected)} and v.matches(0, b"{expected}")')
          for method, expected in (("lower", "  maple tree  "), ("upper", "  MAPLE TREE  "),
                                   ("strip", "Maple Tree"), ("lstrip", "Maple Tree  "), ("rstrip", "  Maple Tree"))],
        pair("replace_bytes", 'binary.replace(b"Maple Tree", b"Tree", b"Wood")', 'b"Maple Tree", b"Tree", b"Wood"',
             'v.matches(0, b"Maple Wood")'),
        pair("split_bytes", 'binary.split(b"Oak,Maple", b",")', 'b"Oak,Maple", b","', 'len(v) == 2 and v[1].len() == 5'),
        pair("split_whitespace_bytes", 'binary.split_whitespace(b"Maple Tree")', 'b"Maple Tree"',
             'len(v) == 2 and v[0].matches(0, b"Maple")'),
        pair("join_bytes", 'binary.join(b" ", &parts)', 'b" ", &parts', 'v.matches(0, b"Maple Tree")',
             'parts = binary.split(b"Maple,Tree", b",")?'),
        pair("decode_text", 'binary.to_text(b"Maple Tree")', 'b"Maple Tree"', 'v == "Maple Tree"'),
        pair("decode_text_lossy", "data.to_text_lossy()", "&data", 'v == "Maple�Tree"',
             r'data = binary.from_bytes(b"Maple\xffTree")?'),
    ]),
    "collections": ("from std.collections import Counter", [
        overload("counts.most_common(10)", "len(v) == 10 and v[0] == (31, 31)", COUNTS),
        overload("counts.least_common(10)", "len(v) == 10 and v[0] == (0, 0)", COUNTS),
    ]),
    "fmt": ("import std.fmt as fmt", [
        overload("fmt.string_formatter(128, 1)", "v.completed() == 0"),
        overload("fmt.finish(&writer)", 'v == "A large maple tree"',
                 'mut writer = fmt.string_formatter(128, 1).unwrap()\nwriter.format(f"A large maple tree").unwrap()'),
        overload('fmt.ascii_string("Café au lait")', r'v == "Caf\\u{e9} au lait"'),
    ]),
    "url": ("import std.url as url", [
        overload(f"url.parse({URL}, 256)", 'v.path == "/trees/maple"'),
        overload("base.to_string()", f"v == {URL}", f"base = url.parse({URL}, 256).unwrap()"),
        overload('url.encode("A large tree", url.Component.Path)', 'v == "A%20large%20tree"'),
        overload('url.decode("A%20large%20tree")', 'v == "A large tree"'),
        overload('url.encode_bytes(b"A large tree", url.Component.Path)', 'v.matches(0, b"A%20large%20tree")'),
        overload('url.decode_bytes(b"A%20large%20tree")', 'v.matches(0, b"A large tree")'),
        overload(f"url.query_pairs({QUERY})", 'len(v) == 2 and v[1].key == "place"'),
        overload("url.query_text(&parts)", f"v == {QUERY}", f"parts = url.query_pairs({QUERY}).unwrap()"),
    ]),
    "json": ("import std.json as json\nimport std.io as io\nimport std.bytes as binary", [
        overload("json.encoder(&limits)", "v.pending() == 0", "limits = json.limits()"),
        overload("json.encode(&tree, &limits)", 'v.matches(0, b"[123456789,987654321]")', TREE),
        overload("json.encode_text(&tree, &limits)", 'v == "[123456789,987654321]"', TREE),
        overload("json.write_value(&mut writer, &tree, &limits)",
                 'writer.data.matches(0, b"[123456789,987654321]")',
                 TREE + "\nmut writer = io.cursor(binary.with_capacity(128)?)"),
        Probe("parse_text", 'json.parse_text("[123456789,987654321]", &limits)',
              'json.encode_text(&v, &limits).unwrap() == "[123456789,987654321]"', setup="limits = json.limits()"),
    ]),
    "db.kv": ("import std.db.kv as kv", [
        Probe("miss", 'store.get("plants", b"missing")', "v.is_none()", setup=STORE),
        overload('store.get("plants", b"name")', 'v.unwrap().matches(0, b"maple")', STORE, last=True),
        overload("scan.next()", 'v.unwrap().value.matches(0, b"maple")',
                 STORE + '\nmut scan = store.scan_all("plants", 1).unwrap()'),
    ]),
    "db.sqlite": ("import std.db.sqlite as sql", [
        Probe("memory", "sql.memory(65536)", "v.changes() == 0"),
        Probe("begin", "db.begin(sql.Begin.Deferred)", "db.close().is_err()",
              setup="mut db = sql.memory(65536).unwrap()"),
        Probe("prepare", 'db.prepare("SELECT 1")', "v.column_count() == 1",
              setup="mut db = sql.memory(65536).unwrap()"),
        overload("stmt.column_name(0)", 'v == "species_name"', DATABASE, last=True),
        *[overload(f"stmt.{method}({column})", check, DATABASE + "\ndrop(stmt.step().unwrap())", last=True)
          for method, column, check in [
              ("text", 0, 'v == "A large maple tree"'),
              ("optional_text", 0, 'v.unwrap() == "A large maple tree"'),
              ("blob", 1, "v.len() == 2 and v[0] == 255u8"),
              ("optional_blob", 1, "v.unwrap()[0] == 255u8"),
          ]],
    ]),
    "db.sqlite.rows": ("""import std.db.sqlite as sql
import std.db.sqlite.rows as rows
from std.bytes import Bytes

@serial
class Plant:
    species_name: str
    image: Bytes
""", [
        overload("reader.collect()", 'len(v) == 1 and v[0].species_name == "A large maple tree"',
                 DATABASE + "\nreader = rows.reader[Plant](stmt)"),
    ]),
    "text": ("import std.text as text", [
        Probe("builder", "text.builder(512)", "v.byte_len() == 0"),
        Probe("join", 'text.join(&parts, " ", 80)', 'v == "Maple trees"', setup='parts = ["Maple", "trees"]?'),
        Probe("wrap", f"text.wrap({TEXT}, 12)", 'len(v) == 3 and v[0] == "Maple trees"'),
        Probe("fill", f"text.fill({TEXT}, 12)", r'v == "Maple trees\nand oak\ntrees."'),
        Probe("shorten", f"text.shorten({TEXT}, 13)", 'v == "Maple [...]"'),
        Probe("indent", f'text.indent({TEXT}, "> ")', 'v == "> Maple trees and oak trees."'),
        Probe("dedent", r'text.dedent("  Maple trees\n  Oak trees")', r'v == "Maple trees\nOak trees"'),
    ]),
    "diff": ("import std.diff as diff", [
        Probe("lines", 'diff.lines("maple", "oak")', "v.has_changes()"),
        Probe("words", 'diff.words("maple tree", "oak tree")', "v.has_changes()"),
        Probe("unified", 'changes.unified(1, "old", "new")', 'v.startswith("--- old")',
              setup='changes = diff.lines("maple", "oak")?'),
    ]),
    "unicode": ("import std.unicode as unicode", [
        *[Probe(method, f'unicode.{method}("Café au lait", 100)', f'v == "{expected}"')
          for method, expected in (("nfd", "Cafe\u0301 au lait"), ("nfc", "Café au lait"),
                                   ("nfkd", "Cafe\u0301 au lait"), ("nfkc", "Café au lait"))],
    ]),
    "shlex": ("import std.shlex as shlex", [
        Probe("split", r'shlex.split("maple \"oak tree\" ash")', 'len(v) == 3 and v[1] == "oak tree"'),
        Probe("quote", 'shlex.quote("Maple trees")', "v == \"'Maple trees'\""),
    ]),
    "encoding": ("import std.encoding as encoding", [
        Probe("hex_text", 'encoding.hex_text(b"Maple tree")', 'v == "4d61706c652074726565"'),
        Probe("hex_from_text", 'encoding.hex_from_text("4d61706c652074726565")', 'v.matches(0, b"Maple tree")'),
        Probe("base64_text", 'encoding.base64_text(b"Maple tree")', 'v == "TWFwbGUgdHJlZQ=="'),
    ]),
    "path": ("import std.path as path", [
        Probe("from_text", 'path.from_text("trees/maple.txt")', 'v.to_text().unwrap() == "trees/maple.txt"'),
        Probe("to_text", "location.to_text()", 'v == "trees/maple.txt"', setup=FILE),
        Probe("to_string", "location.to_string()", 'v == "trees/maple.txt"', setup=FILE),
        Probe("copy", "location.copy()", 'v.to_text().unwrap() == "trees/maple.txt"', setup=FILE),
        Probe("join", "folder.join(&child)", 'v.file_name().unwrap().unwrap().to_text().unwrap() == "maple.txt"',
              setup='folder = path.from_text("trees").unwrap()\nchild = path.from_text("maple.txt").unwrap()'),
        Probe("parent", "location.parent()", 'v.unwrap().to_text().unwrap() == "trees"', setup=FILE),
        Probe("file_name", "location.file_name()", 'v.unwrap().to_text().unwrap() == "maple.txt"', setup=FILE),
        Probe("components", "location.components()", 'len(v) == 2 and len(v[1]) == 9', setup=FILE),
    ]),
    "csv": ("import std.csv as csv\nimport std.bytes as binary\nimport std.io as io", [
        Probe("record", "csv.record()", "v.len() == 0"),
        Probe("bytes", "record.bytes(1)", 'v.matches(0, b"oak tree")', setup=CSV),
        Probe("text", "record.text(1)", 'v == "oak tree"', setup=CSV),
        Probe("texts", "record.texts()", 'len(v) == 3 and v[1] == "oak tree"', setup=CSV),
    ]),
    "graph": ("from std.graph import DiGraph", [
        Probe("init", "DiGraph[i64, i64]()", "v.node_count() == 0"),
        Probe("bfs", "g.bfs(first)", "len(v) == 2 and v[1] == second", setup=GRAPH),
        Probe("dfs", "g.dfs(first)", "len(v) == 2 and v[1] == second", setup=GRAPH),
        Probe("toposort", "g.toposort()", "len(v) == 2 and v[0] == first", setup=GRAPH),
        Probe("components", "g.strongly_connected_components()", "len(v) == 2", setup=GRAPH),
    ]),
    "regex": ("import std.regex as regex", [
        Probe("compile", 'regex.compile("tree")', 'v.is_match("pine tree").unwrap()'),
        Probe("find_all", f"pattern.find_all({TEXT}, 16)", "len(v) == 2", setup='pattern = regex.compile("tree").unwrap()'),
        Probe("split", f"pattern.split({TEXT}, 16)", "len(v) == 5", setup='pattern = regex.compile(" ").unwrap()'),
        Probe("replace_all", f'pattern.replace_all({TEXT}, "woods", 128)', 'v == "Maple woods and oak woods."',
              setup='pattern = regex.compile("trees").unwrap()'),
    ]),
    "toml": ("import std.toml as toml", [
        Probe("parse_text", r'toml.parse_text("species = \"maple\"", &limits)',
              'toml.encode_text(&v, &limits).unwrap().startswith("species")', setup='limits = toml.limits()'),
        Probe("encode_text", "toml.encode_text(&tree, &limits)", 'v.startswith("species")',
              setup="limits = toml.limits()\n" + r'tree = toml.parse_text("species = \"maple\"", &limits).unwrap()'),
    ]),
    "decimal": ("import std.decimal as decimal", [
        Probe("to_string", "number.to_string()", 'v == "123456789.25"', setup='number = decimal.parse("123456789.25").unwrap()'),
    ]),
    "constructors": ("from std.collections import Heap, Counter\nfrom std.deque import Deque", [
        Probe("heap", "Heap[i64]()", "v.len() == 0"),
        Probe("counter", "Counter[i64]()", "v.len() == 0"),
        Probe("deque", "Deque[i64]()", "v.is_empty()"),
    ]),
    "builtins": ("""from std.atomic import Atomic, Ordering

def triple(x: i64) -> i64:
    unchecked:
        x * 3

def maybe(x: i64) -> Result[i64, AllocError]:
    Ok(triple(x))

def collect_items() -> Result[list[i64], AllocError]:
    items: list[i64] = iter(range(8)).map(triple).collect()?
    Ok(items)

def try_items() -> Result[list[i64], AllocError]:
    items: list[i64] = iter(range(8)).map(maybe).try_collect()?
    Ok(items)
""", [
        Probe("shared", "Shared(Atomic[u64](10))", "v.load(Ordering.Relaxed) == 10"),
        Probe("encode_utf8", 'encode_utf8("Maple tree")', "len(v) == 10 and v[0] == 77u8"),
        Probe("decode_utf8", "decode_utf8(encoded)", 'v == "Maple tree"', setup='encoded = encode_utf8("Maple tree")?'),
        Probe("encode_view", "encode_utf8(&text[1:])", "len(v) == 10 and v[0] == 195u8 and v[1] == 169u8",
              setup='text = "!é and oak"'),
        Probe("decode_shortened", "decode_utf8(encoded)", 'v == "é and oak"',
              setup='mut encoded = encode_utf8("é and oak!")?\ndrop(encoded.pop())'),
        Probe("from", "str.from(987654321)", 'v == "987654321"'),
        Probe("repr", "str.repr(items)", 'v == "[5, 7, 9]"', setup=NUMBERS),
        Probe("interpolate", 'f"Maple trees {count}"', 'v == "Maple trees 15"', setup="count = 15"),
        Probe("sorted", "sorted(items)", "v[0] == 3 and v[2] == 9", setup="items = [5, 9, 3]?"),
        Probe("list_range", "list(range(8))", "len(v) == 8 and v[7] == 7"),
        Probe("list_comp", "[triple(i) for i in range(8)]", "v[7] == 21"),
        Probe("set_comp", "{triple(i) for i in range(8)}", "len(v) == 8 and 21 in v"),
        Probe("dict_comp", "{i: triple(i) for i in range(8)}", "v[7] == 21"),
        Probe("collect", "collect_items()", "v[7] == 21"),
        Probe("try_collect", "try_items()", "v[7] == 21"),
    ]),
    "projections": ("import std.alloc as alloc", [
        *[Probe(f"copy_{kind}", "copy(&data)", "v.capacity() == 64 and data.capacity() == 64",
                setup=f"data = alloc.Fixed{constructor}.with_capacity(64)?")
          for kind, constructor in (("list", "List[i64]"), ("set", "Set[i64]"),
                                    ("dict", "Dict[i64, str]"), ("bytes", "Bytes"))],
        *[Probe(f"{storage}_{method}", f"data.{method}({arguments})", check,
                setup=f"mut data = alloc.{constructor}\n" + 'data.extend(b"Maple tree").unwrap()')
          for storage, constructor in (("fixed", "FixedBytes.with_capacity(64)?"), ("static", "StaticBytes[64]()"))
          for method, arguments, check in (
              ("slice", "1, 5", 'v.len() == 4 and v.matches(0, b"aple")'),
              ("to_list", "", "len(v) == 10 and v[0] == 77u8"),
              ("to_text", "", 'v == "Maple tree"'),
              ("to_text_range", "1, 10", 'v == "aple tree"'),
              ("to_text_lossy", "", 'v == "Maple tree"'),
              ("to_text_lossy_range", "1, 10", 'v == "aple tree"'),
          )],
        *[Probe(f"{storage}_{method}", f"table.{method}()", f"v[0] == {number}",
                setup=f"mut table = alloc.{constructor}\ntable.insert(7, 42).unwrap()")
          for storage, constructor in (("fixed", "FixedDict[i64, i64].with_capacity(8)?"),
                                       ("static", "StaticDict[i64, i64, 8]()"))
          for method, number in (("into_keys", 7), ("into_values", 42))],
    ]),
}
