"""Check the experiment's native cases with a release build of scoped_alloc."""
import argparse
from pathlib import Path
import subprocess
import tempfile

CASES = Path(__file__).resolve().parent / "cases"
TARGET = CASES.parents[2] / "target"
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


def run(args, cwd, *, reject=False):
    result = subprocess.run(args, cwd=cwd, capture_output=True, timeout=180)
    if reject:
        if result.returncode == 1 and b"escaping value.Err" in result.stderr:
            return result.stderr
    elif result.returncode == 0 and not result.stderr:
        return result.stdout
    raise SystemExit(
        f"{args} returned {result.returncode}\n{result.stderr.decode(errors='replace')}"
    )


def compare(source, workspace, memcheck):
    graph = CASES / "packages" / "graph.toml"
    package = ("--package-graph", graph) if graph.parent in source.parents else ()
    reject = source == CASES / "escapes.arena"
    expected = None
    for index, flags in enumerate(MODES):
        exe = workspace / f"case-{index}"
        output = run((DRIVER, *flags, *package, source, "-o", exe), workspace, reject=reject)
        if not reject:
            output = run((exe,), workspace)
            if memcheck and "--shared" not in flags:
                if run((*MEMCHECK, exe), workspace) != output:
                    raise SystemExit(f"{source} {flags} output changed under Memcheck")
        if expected is not None and output != expected:
            raise SystemExit(f"{source} {flags} output differs from the optimized run")
        expected = output
    return reject


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--memcheck", action="store_true", help="run optimized and fast builds under Valgrind")
    args = parser.parse_args()
    passed = rejected = 0
    with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
        for source in sorted(CASES.rglob("*.arena")):
            print(source.relative_to(CASES), flush=True)
            if compare(source, Path(tmp), args.memcheck):
                rejected += 1
            else:
                passed += 1
    if not passed or rejected != 1:
        raise SystemExit("expected runnable cases and the escaping-error diagnostic")
    print(f"{passed} programs and {rejected} expected rejection matched in {len(MODES)} modes")
    if args.memcheck:
        print(f"{2 * passed} Memcheck runs passed")


if __name__ == "__main__":
    main()
