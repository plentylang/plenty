"""Check native cases and scratch boundaries with a release build of scoped_alloc."""
import argparse
import os
import shutil
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

CASES = Path(__file__).resolve().parent / "cases"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", CASES.parents[2] / "target")).resolve()
DRIVER = TARGET / "release" / "examples" / "scoped_alloc"
MODES = ((), ("--fast-compile",), ("--shared",))
CLEANUP_MODES = MODES + tuple((*flags, "--retain-scratch") for flags in MODES)
MEMCHECK = (
    "valgrind",
    "--quiet",
    "--error-exitcode=97",
    "--leak-check=full",
    "--show-leak-kinds=definite,indirect",
    "--errors-for-leak-kinds=definite,indirect",
)

PIPELINES = {Path("packages/app/pipeline.arena"), Path("packages/app/diagnostic.arena")}

# Each edit starts from an input that must also compile and run.
EDITS = {
    "scratch_reuse": [
        ("with scratch_space(4096)?:", "with system():", b"requires an idle enclosing"),
        ("with scratch_space(8192)?:", "with scratch_space()?:", b"expects one size"),
        ("with scratch_space(8192)?:", "with scratch_space(8192)? as s:", b"no allocator binding"),
        ("overwrite = build(48)?", "with scratch()?:\n                        overwrite = build(48)?",
         b"requires an idle enclosing"),
        ("promote(rows)?", "rows", b"scratch result"),
    ],
    "packages/app/batches": [
        ("promote(helper.parse(lines)?)?", "helper.parse(lines)?", b"scratch result"),
    ],
    "scratch_promote": [
        ("promote(summary)?", "summary", b"scratch result"),
        ("promote(summary)?", "copy(summary)?", b"scratch result"),
        ("promote(summary)?", "saved = promote(summary)?\n        saved", b"only at a scratch exit"),
    ],
    "scratch_errors": [
        ("return promote(Err(label))?", "return Err(label)", b"scratch return"),
        ("return promote(Ok(rows))?", "return Ok(rows)", b"scratch return"),
    ],
    "scratch_native": [
        ("return promote(Ok(summary))?", "return Ok(summary)", b"scratch return"),
    ],
    "scratch_shapes": [
        ("promote(sample(index)?)?", "sample(index)?", b"scratch result"),
    ],
    "scratch_nested": [
        ("promote(names)?", "names", b"scratch result"),
        ("promote(labels)?", "labels", b"scratch result"),
        ("return promote(Ok(names))?", "return Ok(names)", b"scratch return"),
        ("with scratch(4096)?:", "with scratch(4096)? as s:", b"no allocator binding"),
    ],
    "scratch_json": [
        ("promote(normalize(text))?", "x = normalize(text)?\n        promote(Ok(x))?",
         b"scratch error propagated by `?`"),
    ],
    "json_reader": [
        ("with use(&output):\n        first(&mut source, &mut reader)",
         "with scratch(65536)?:\n        promote(first(&mut source, &mut reader))?",
         b"scratch cannot modify or move outer binding"),
    ],
    "packages/app/pipeline": [
        ("promote(draft)?", "draft", b"scratch result"),
        ("promote(draft)?", "copy(draft)?", b"scratch result"),
    ],
    "packages/app/diagnostic": [
        ("promote(helper.read_report(lines))?",
         "draft = helper.read_report(lines)?\n        promote(Ok(draft))?",
         b"scratch error propagated by `?`"),
    ],
}

# Put the selected implementation in a separate package.
MOVED = {
    "libraries": ("changes", "def publish(", "import std.diff as diff", "def"),
    "scratch_bulk": ("build", "def step(", "", "def"),
    "scratch_cleanup": ("other", "def main(", "", "def"),
    "workers": ("prepare", "def main(", "import std.encoding as encoding", "def"),
    "writer_receipt": ("Recording", "def send[", "import std.io"),
    "json_reader": ("Recording", "def first[", "import std.io\nimport std.bytes as binary"),
    "url_storage": ("Pieces", "def pairs(", "import std.alloc as alloc\nimport std.bytes as binary"),
    "kv_storage": ("Copies", "def next_pair(", "import std.alloc as alloc\nimport std.bytes as binary"),
    "json_chunks": ("read", "def attempt(", "import std.alloc as alloc\nimport std.json as json", "def"),
}


def run(args, cwd, *, error=None):
    result = subprocess.run(args, cwd=cwd, capture_output=True, timeout=180, check=False)
    if error is not None:
        if result.returncode == 1 and error in result.stderr and not result.stdout:
            return result.stderr
    elif result.returncode == 0 and not result.stderr:
        return result.stdout
    raise SystemExit(
        f"{args} returned {result.returncode}\n{result.stderr.decode(errors='replace')}"
    )


def driver(source, flags, compiler=None):
    graph = source.parent.parent / "graph.toml"
    package = ("--package-graph", graph) if source.parent.name == "app" else ()
    return (compiler or DRIVER, *flags, *package)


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


def changed(source, before, after):
    if source.count(before) != 1:
        raise SystemExit(f"expected exactly one occurrence of {before!r}")
    return source.replace(before, after)


def moved_pipeline(app, workspace, memcheck, expected, edits):
    """Move the entire scratch block into the dependency, then share fields."""
    helper = workspace / "packages/helper/lib.plenty"
    source = app.read_text(encoding="utf-8")
    process = source[source.index("def process("):source.index("def attempt(")]
    with helper.open("a", encoding="utf-8") as file:
        file.write("\npub " + process.replace("helper.", ""))
    caller = changed(source.replace(process, ""), "process(", "helper.process(")
    app.write_text(caller, encoding="utf-8")
    if compare(app, workspace, memcheck) != expected:
        raise SystemExit("moving the scratch block changed the allocation trace")
    definition = helper.read_text(encoding="utf-8")
    shared = changed(definition, "names[0][:]?", "names[0]")
    shared = changed(shared, 'f"{i:02d}: {names[i]}"?', "names[i]")
    helper.write_text(shared, encoding="utf-8")
    output = compare(app, workspace, memcheck)
    if b'outside\nMonthly reading list ["Introduction to plants", "A garden in spring"]' not in output:
        raise SystemExit("the copied package fields did not survive promotion")
    if app.name == "diagnostic.arena" and b'outside\n"No books this month"\n' not in output:
        raise SystemExit("the copied error title did not survive promotion")
    for before, after, reason in edits:
        edit = changed(shared, before.replace("helper.", ""), after.replace("helper.", ""))
        helper.write_text(edit, encoding="utf-8")
        reject(app, workspace, reason, b"lib.plenty:", b"promote(value)?")


def check_scratch_exit(output):
    """The first grant to a fresh parent owns the entire scratch region."""
    setup = set()
    for line in output.splitlines():
        match line.split():
            case [b"grant", label, b"1", _, size]:
                setup.add((label, size))
            case [b"free", label, size]:
                setup.discard((label, size))
            case [b"outside"] if setup:
                raise SystemExit(f"scratch blocks still live at exit: {setup}")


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
    return app


def compare(source, workspace, memcheck, *, compiler=None, modes=MODES):
    expected = None
    for flags in modes:
        exe = workspace / "program"
        command = driver(source, flags, compiler)
        run((*command, "--check", source), workspace)
        run((*command, source, "-o", exe), workspace)
        output = run((exe,), workspace)
        check_scratch_exit(output)
        if memcheck and "--shared" not in flags and run((*MEMCHECK, exe), workspace) != output:
            raise SystemExit(f"{source} {flags} output changed under Memcheck")
        if expected is not None and output != expected:
            raise SystemExit(f"{source} {flags} output differs from the optimized run")
        expected = output
        exe.unlink()
    return expected


def verify_case(source, memcheck):
    relative = source.relative_to(CASES)
    edits = EDITS.get(relative.with_suffix("").as_posix(), ())
    # Give each example its own graph and executables, but keep paths
    # identical across modes so diagnostics can be compared byte for byte.
    with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
        workspace = Path(tmp)
        if relative.parts[0] == "packages":
            shutil.copytree(CASES / "packages", workspace / "packages")
        original = source.read_text(encoding="utf-8")
        # These fixtures give both layouts room for the same successes.
        # Compare byte for byte, including refusals and destructor order.
        scratch = "scratch(" in original
        expected = compare(source, workspace, memcheck, modes=CLEANUP_MODES if scratch else MODES)
        if source.stem == "scratch_reuse":
            # Inspect the order independently of agreement between modes.
            events = [line.split()[0] if line.startswith((b"grant ", b"free ", b"refuse "))
                      else line for line in expected.splitlines()]
            if events != [
                b"create workspace", b"grant", b"cleanup 2", b"cleanup 2",
                b"saved [10, 20, 30]", b"finished", b"free", b"outside", b"destroy workspace",
                b"create exits", b"grant", b"cleanup 3", b"free", b"early 2",
                b"grant", b"cleanup 3", b"free", b"failed True", b"refuse", b"refused True",
                b"destroy exits", b"baseline",
            ]:
                raise SystemExit(f"unexpected scratch reuse trace: {expected!r}")
        edited = workspace / relative
        if source.stem == "scratch_exits":
            # Before #1108 a shared receiver creates a managed copy. When
            # dispatch borrows in place its cleanup must match a direct call.
            edited.write_text(changed(original, "doc.size()", "(&doc).size()"), encoding="utf-8")
            check = subprocess.run((*driver(edited, ()), "--check", edited), cwd=workspace,
                                   capture_output=True, timeout=180, check=False)
            if check.returncode:
                reject(edited, workspace, b"materialized class borrow", b"scratch_exits.arena:")
                return 1, 1, 1
            if compare(edited, workspace, memcheck, modes=CLEANUP_MODES) != expected:
                raise SystemExit("an explicit shared receiver changed scratch cleanup")
            return 2, 0, 2
        for before, after, reason in edits:
            edited.write_text(changed(original, before, after), encoding="utf-8")
            reject(edited, workspace, reason, f"{edited.name}:".encode())
        if relative in PIPELINES:
            edited.write_text(original, encoding="utf-8")
            moved_pipeline(edited, workspace, memcheck, expected, edits)
            return 3, 2 * len(edits), scratch
        if move := MOVED.get(source.stem):
            app = move_declaration(source, workspace, *move)
            if compare(app, workspace, memcheck) != expected:
                raise SystemExit(f"moving a declaration in {relative} changed the trace")
            return 2, len(edits), scratch
    return 1, len(edits), scratch


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--memcheck", action="store_true", help="run optimized and fast builds under Valgrind")
    parser.add_argument("--jobs", type=int, default=1, help="number of examples to check in parallel")
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    escapes = CASES / "escapes.arena"
    sources = sorted(set(CASES.rglob("*.arena")) - {escapes})
    missing = {CASES / f"{name}.arena" for name in EDITS.keys() | MOVED.keys()} - set(sources)
    if missing:
        raise SystemExit(f"missing sources for scratch checks: {sorted(missing)}")
    with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
        reject(escapes, Path(tmp), b"scratch error propagated by `?`")
    passed = rejected = controls = 0
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        results = pool.map(lambda source: verify_case(source, args.memcheck), sources)
        for source, (programs, edits, scratch) in zip(sources, results, strict=True):
            print(source.relative_to(CASES), flush=True)
            passed += programs
            rejected += edits
            controls += scratch
    print(f"Escaping error and {rejected} scratch violations rejected in "
          f"check and build modes ({2 * len(MODES) * (1 + rejected)} attempts)")
    print(f"{passed} programs checked and matched in {len(MODES)} modes")
    print(f"{controls} scratch programs also matched with ordinary cleanup in every mode")
    if args.memcheck:
        print(f"{2 * (passed + controls)} Memcheck runs passed")


if __name__ == "__main__":
    main()
