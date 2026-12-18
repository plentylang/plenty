"""Check native cases and premature drops with a release build of scoped_alloc."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

CASES = Path(__file__).resolve().parent / "cases"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", CASES.parents[2] / "target")).resolve()
DRIVER = TARGET / "release" / "examples" / "scoped_alloc"
MODES = ((), ("--fast-compile",), ("--shared",))
MEMCHECK = (
    "valgrind",
    "--quiet",
    "--error-exitcode=97",
    "--leak-check=full",
    "--show-leak-kinds=definite,indirect",
    "--errors-for-leak-kinds=definite,indirect",
)

# Derive each premature release from a working input. The original must
# compile and run, and the edited source must fail for a lifetime reason.
PREMATURE = {
    "borrowed_rows": [("    rows.clear()\n", "")],
    "borrowed_variant": [("    drop(kept)\n", "")],
    "channels": [("    drop(path)\n", "")],
    "box_error": [
        ("Result[(), AllocError]", "Result[(), AllocError | alloc.BoxError[list[i64]]]"),
        ("with use(out):\n        Box(rows)?", "out.box(rows)?"),
    ],
    "box_owner": [('saved = *boxed\n    print("unboxed")?\n    drop(saved)', "drop(boxed)")],
    "boxed": [("    saved = *boxed\n    drop(b)", "    drop(b)\n    saved = *boxed")],
    "branch_callback": [("    drop(y)\n", "")],
    "branch_owner": [("    drop(nodes)\n", "")],
    "byte_converter": [("    drop(result)\n", "")],
    "byte_owners": [("    drop(next)\n", "")],
    "byte_slice": [("    drop(second)\n    drop(b)", "    drop(b)\n    drop(second)")],
    "cancellation": [("    xs.clear()\n", "")],
    "capped": [("i > 50", "i > 20")],
    "capture_pair": [("    xs.clear()\n", "")],
    "closure_owner": [("def [a, xs]", "def [xs, a]")],
    "consume": [("forward(second)?", "drop(forward(second))")],
    "copied_record": [("    drop(text)\n", ""), ("    payload =", "    drop(text)\n    payload =")],
    "counter_errors": [
        ("    drop(keys)\n", ""),
        ("            match added:", "            drop(keys)\n            match added:"),
    ],
    "counter_storage": [('{7}"?, 3', '{8}"?, 3')],
    "counter_update": [
        ("        counts.update(&keys[applied:]).unwrap()",
         "        drop(keys)\n        drop(input)\n        drop(names)\n        return Ok(())"),
    ],
    "counted_loop": [("range(8)", "range(7)")],
    "defaults": [("    drop(rows)\n", "")],
    "document": [("    drop(nodes)\n", "")],
    "document_failure": [
        ("nodes: list[i64]\n    arena: alloc.Allocator",
         "arena: alloc.Allocator\n    nodes: list[i64]"),
        ("Document(nodes, a)", "Document(a, nodes)"),
    ],
    "documents": [("    drop(nodes)\n", "")],
    "exhaustion": [("            rows.clear()\n", "")],
    "factory": [("    drop(two)\n", "")],
    "filtered": [("== 22", "== 21")],
    "format_roles": [("with use(&destination):", "with use(&workspace):")],
    "format_spec": [("            drop(result)\n", "")],
    "formatted_key": [("key(7)?", "key(8)?")],
    "generator_list": [("    rows.clear()\n", "")],
    "generator_write": [("    rows.clear()\n", "")],
    "hook": [
        ("nodes: list[i64]\n    arena: alloc.Allocator",
         "arena: alloc.Allocator\n    nodes: list[i64]"),
    ],
    "independent": [('f"independent output {source[index[0]]}"?', "source[index[0]]")],
    "initializer": [
        ("    ok: i64\n    arena: alloc.Allocator", "    arena: alloc.Allocator\n    ok: i64"),
        ("nodes, last()?, a", "nodes, a, last()?"),
    ],
    "event_copies": [("    second = first\n", "")],
    "json_chunks": [("            drop(row)\n", "")],
    "json_extract": [("saved[:]?", "saved")],
    "json_progress": [("    drop(source)\n", "")],
    "json_roundtrip": [("            drop(text)\n", "")],
    "json_scalars": [("Json.Int(value)", "Json.Text(value)")],
    "json_storage": [("self.strings.decode_text", "self.buffers.decode_text")],
    "json_writer": [('    writer.saved = ""\n', "")],
    "kv_storage": [("    drop(entry)", "    saved = entry.key\n    drop(entry.value)")],
    "key_transfer": [("    drop(replacement)\n", "")],
    "literal_index": [('len("é")', '"é".byte_len()')],
    "long_range": [("pop(40)", "pop(39)")],
    "membership": [('values, "key", fallback', 'values, "other", fallback')],
    "method_generator": [("    drop(item)\n", "")],
    "methods": [("    b.finish()\n", "")],
    "nested_copy": [("detached_copy(row)", "copy(row)")],
    "nested_slice": [("    drop(row)\n    drop(b)", "    drop(b)\n    drop(row)")],
    "packages/app/defaults": [("    drop(rows)\n", "")],
    "packages/app/main": [("    drop(rows)\n", "")],
    "packages/app/method": [("    drop(rows)\n", "")],
    "packages/app/pipeline": [
        ("            drop(report)", "            drop(out)\n            drop(report)\n            return Ok(())"),
    ],
    "padded_key": [("section   5", "section  5")],
    "protocol": [("    drop(saved)\n", "")],
    "provider_state": [("    drop(names)\n", ""), ("            drop(child)", "            drop(names)\n            drop(child)")],
    "quoted_key": [("record 7/True", "record 7/False")],
    "ranking_storage": [("self.rows.list_with_capacity[T](capacity)", "list[T].with_capacity(capacity)")],
    "recursion": [("    drop(x)\n", "")],
    "repeat_copy": [("    drop(a)\n", ""), ("    print(final)", "    drop(a)\n    print(final)")],
    "report": [("Result[bool,", "Result[str,"), ("Ok(correct)", "Ok(encoded)")],
    "resume_branch": [("            rows.clear()\n", "")],
    "resume_writes": [("    print(step(&mut one))?\n", "")],
    "retry_box": [("saved = *retry\n            drop(second)", "drop(second)\n            saved = *retry")],
    "row_collect": [("    drop(rows)\n", "")],
    "same_arena": [("    drop(survivor)\n", "")],
    "sort_callback": [("    drop(result)\n", "")],
    "sort_error": [("    drop(result)\n", "")],
    "sort_storage": [("    drop(kept)\n", "")],
    "sort_subset": [("words.pop(0)", "words.pop(2)")],
    "sorted_copy": [("    drop(result)\n", "")],
    "sqlite_rows": [("            drop(photo)\n", "")],
    "sqlite_values": [("    drop(result)\n", "")],
    "set_transfer": [("    drop(saved)\n", "")],
    "shared": [("    drop(two)\n", "")],
    "shared_slice": [("    drop(label)\n    drop(c)", "    drop(c)\n    drop(label)")],
    "stored_key": [("    values.clear()\n", "")],
    "suffix": [("    drop(xs.pop())\n", "")],
    "table": [('remove(&mut table, "first")', 'remove(&mut table, "second")')],
    "tracked_share": [("    handles.clear()\n", "")],
    "trim": [("lines[1:-1]", "lines[1:]")],
    "unknown_key": [("    drop(saved)\n", "")],
    "url_codec": [("    drop(result)\n", "")],
    "url_storage": [("            drop(last)\n", "")],
    "view_reads": [("maybe(&rows[:], -3)", "maybe(&rows[:], -2)")],
    "worker_borrow": [("    drop(xs)\n", "")],
    "writer_receipt": [("    drop(receipt)\n", "")],
    "yield_order": [("    drop(second)\n", "")],
    "yield_owner": [("    drop(nodes)\n", "")],
    "worker_start": [
        ("a: alloc.Allocator, xs: list[i64]", "xs: list[i64], a: alloc.Allocator"),
        ("spawn(work, a, xs)", "spawn(work, xs, a)"),
    ],
}

PIPELINE = Path("packages/app/pipeline.arena")
# Change only the dependency. The original scratch drop must fail and
# name the retained field, wherever the caller placed the scope.
SHARED_FIELDS = (
    ("names[0][:]?", "names[0]", b"report.value.title"),
    ('f"{i:02d}: {names[i]}"?', "names[i]", b"report.value.rows[0]"),
)


def run(args, cwd, *, error=None):
    result = subprocess.run(args, cwd=cwd, capture_output=True, timeout=180)
    if error is not None:
        if result.returncode == 1 and error in result.stderr and not result.stdout:
            return result.stderr
    elif result.returncode == 0 and not result.stderr:
        return result.stdout
    raise SystemExit(
        f"{args} returned {result.returncode}\n{result.stderr.decode(errors='replace')}"
    )


def driver(source, flags):
    graph = source.parent.parent / "graph.toml"
    package = ("--package-graph", graph) if source.parent.name == "app" else ()
    return (DRIVER, *flags, *package)


def reject(source, workspace, reason, *notes):
    exe = workspace / "rejected"
    expected = None
    for flags in MODES:
        for arguments in (("--check", source), (source, "-o", exe)):
            args = (*driver(source, flags), *arguments)
            message = run(args, workspace, error=reason)
            for note in notes:
                if note not in message:
                    raise SystemExit(f"{args} diagnostic missing {note!r}: {message!r}")
            if exe.exists():
                raise SystemExit(f"{args} produced an executable for a rejected input")
            if expected is not None and message != expected:
                raise SystemExit(f"{args} diagnostic differs from the optimized check")
            expected = message


def premature_drop(source, edited, workspace, edits):
    program = source.read_text(encoding="utf-8")
    for before, after in edits:
        if program.count(before) != 1:
            raise SystemExit(f"{source} needs exactly one occurrence of {before!r}")
        program = program.replace(before, after)
    edited.write_text(program, encoding="utf-8")
    reject(edited, workspace, b"cannot destroy allocator")


def check_fields(workspace, location):
    helper = workspace / "packages/helper/lib.plenty"
    original = helper.read_text(encoding="utf-8")
    for before, after, field in SHARED_FIELDS:
        if original.count(before) != 1:
            raise SystemExit(f"{helper} needs exactly one occurrence of {before!r}")
        helper.write_text(original.replace(before, after), encoding="utf-8")
        reject(workspace / PIPELINE, workspace, location + b" cannot destroy allocator `scratch`",
               field, b"lib.plenty:30:6: storage acquired here")
    helper.write_text(original, encoding="utf-8")


def moved_pipeline(workspace, memcheck, expected):
    """Make selection itself cross the package boundary, including current()."""
    app = workspace / PIPELINE
    helper = workspace / "packages/helper/lib.plenty"
    source = app.read_text(encoding="utf-8")
    process = source[source.index("def process("):source.index("def attempt(")]
    with helper.open("a", encoding="utf-8") as file:
        file.write("\npub " + process.replace("helper.", ""))
    caller = source.replace(process, "").replace("process(lines,", "helper.process(lines,")
    app.write_text(caller, encoding="utf-8")
    if compare(app, workspace, memcheck) != expected:
        raise SystemExit("moving process into the dependency changed the allocation trace")
    check_fields(workspace, b"lib.plenty:52:10:")


def move_declaration(source, workspace, name, following, imports, kind="class"):
    """Keep the caller's selection while moving a definition into a dependency."""
    root = workspace / source.stem
    (root / "helper").mkdir(parents=True)
    (root / "app").mkdir()
    shutil.copyfile(CASES / "packages/graph.toml", root / "graph.toml")
    text = source.read_text(encoding="utf-8")
    body = text[text.index(f"pub {kind} {name}"):text.index(following)]
    helper = root / "helper/lib.plenty"
    helper.write_text(imports + "\n\n" + body, encoding="utf-8")
    app = root / "app" / source.name
    caller = text.replace(body, f"from helper import {name}\n\n")
    app.write_text(caller, encoding="utf-8")
    return app, caller


def moved_writer(source, workspace, memcheck, expected):
    app, caller = move_declaration(source, workspace, "Recording", "def send[", "import std.io")
    if compare(app, workspace, memcheck) != expected:
        raise SystemExit("moving the writer into the dependency changed the allocation trace")
    app.write_text(caller.replace("    drop(receipt)\n", ""), encoding="utf-8")
    reject(app, workspace, b"cannot destroy allocator `labels`", b"receipt.saved",
           b"lib.plenty:7:22: storage acquired here", b"`deliver` wrote to `receipt`")


def moved_copies(source, workspace, memcheck, expected):
    app, caller = move_declaration(source, workspace, "Copies", "def next_pair(",
                             "import std.alloc as alloc\nimport std.bytes as binary")
    if compare(app, workspace, memcheck) != expected:
        raise SystemExit("moving the storage callback changed the scan or lookup trace")
    edited = caller.replace("    drop(entry)", "    saved = entry.value\n    drop(entry.key)")
    edited = edited.replace("    drop(keys)\n    drop(values)", "    drop(values)\n    drop(keys)")
    app.write_text(edited, encoding="utf-8")
    reject(app, workspace, b"cannot destroy allocator `values`", b"`saved` may depend",
           b"lib.plenty:10:9: storage acquired here", b"`next_pair` returned this backing")


def moved_pieces(source, workspace, memcheck, expected):
    app, caller = move_declaration(source, workspace, "Pieces", "def pairs(",
                             "import std.alloc as alloc\nimport std.bytes as binary")
    if compare(app, workspace, memcheck) != expected:
        raise SystemExit("moving the query storage callback changed the allocation trace")
    app.write_text(caller.replace("            drop(last)\n", ""), encoding="utf-8")
    reject(app, workspace, b"cannot destroy allocator `labels`", b"`last.key` may depend",
           b"lib.plenty:16:9: storage acquired here", b"`pairs` returned this backing")


def moved_decoder(source, workspace, memcheck, expected):
    app, caller = move_declaration(source, workspace, "read", "def attempt(",
                                   "import std.alloc as alloc\nimport std.json as json", kind="def")
    if compare(app, workspace, memcheck) != expected:
        raise SystemExit("moving a decoder across packages changed its allocation trace")
    app.write_text(caller.replace("            drop(third)\n", ""), encoding="utf-8")
    reject(app, workspace, b"cannot destroy allocator `numbers`", b"`third` may depend",
           b"lib.plenty:22:13: storage acquired here", b"`independent::lib.read` returned this backing")


def compare(source, workspace, memcheck):
    expected = None
    for flags in MODES:
        exe = workspace / "program"
        command = driver(source, flags)
        run((*command, "--check", source), workspace)
        run((*command, source, "-o", exe), workspace)
        output = run((exe,), workspace)
        if memcheck and "--shared" not in flags:
            if run((*MEMCHECK, exe), workspace) != output:
                raise SystemExit(f"{source} {flags} output changed under Memcheck")
        if expected is not None and output != expected:
            raise SystemExit(f"{source} {flags} output differs from the optimized run")
        expected = output
        exe.unlink()
    return expected


def verify_case(source, memcheck):
    relative = source.relative_to(CASES)
    releases = 0
    # Keep executables, edited inputs and the package graph private to
    # each example. Within one example all modes use the same paths.
    with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
        workspace = Path(tmp)
        if relative.parts[0] == "packages":
            shutil.copytree(CASES / "packages", workspace / "packages")
        if edits := PREMATURE.get(relative.with_suffix("").as_posix()):
            premature_drop(source, workspace / relative, workspace, edits)
            releases += 1
        expected = compare(source, workspace, memcheck)
        if relative == PIPELINE:
            shutil.copyfile(source, workspace / relative)
            check_fields(workspace, b"pipeline.arena:13:10:")
            moved_pipeline(workspace, memcheck, expected)
            return 2, releases + 2 * len(SHARED_FIELDS)
        moved = {
            "writer_receipt.arena": moved_writer,
            "url_storage.arena": moved_pieces,
            "kv_storage.arena": moved_copies,
            "json_chunks.arena": moved_decoder,
        }.get(relative.as_posix())
        if moved:
            moved(source, workspace, memcheck, expected)
            return 2, releases + 1
    return 1, releases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--memcheck", action="store_true", help="run optimized and fast builds under Valgrind")
    parser.add_argument("--jobs", type=int, default=1, help="number of examples to check in parallel")
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    escapes = CASES / "escapes.arena"
    sources = sorted(set(CASES.rglob("*.arena")) - {escapes})
    missing = {CASES / f"{name}.arena" for name in PREMATURE} - set(sources)
    if missing:
        raise SystemExit(f"missing sources for premature release checks: {sorted(missing)}")
    with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
        reject(escapes, Path(tmp), b"escaping value.Err")
    passed = releases = 0
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        results = pool.map(lambda source: verify_case(source, args.memcheck), sources)
        for source, (programs, edits) in zip(sources, results, strict=True):
            print(source.relative_to(CASES), flush=True)
            passed += programs
            releases += edits
    print(f"Escaping error and {releases} premature releases rejected in "
          f"check and build modes ({2 * len(MODES) * (1 + releases)} attempts)")
    print(f"{passed} programs checked and matched in {len(MODES)} modes")
    if args.memcheck:
        print(f"{2 * passed} Memcheck runs passed")


if __name__ == "__main__":
    main()
