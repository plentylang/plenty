"""Measure selecting once per batch or around each call. Run with release drivers."""
import argparse
import os
import tempfile
from pathlib import Path
from textwrap import indent

import batch_cost
import verify

CASES = ("direct", "named", "closure", "each", "recreate", "generator")
PROVIDERS = {"system": "alloc.system()", "budget": "alloc.budget(&alloc.system(), 65536)?"}


def source(case, init, count):
    # Every invocation has one fallible box construction and checks its value.
    helper = """def build(i: i64) -> Result[i64, AllocError]:
    x = Box(i)?
    Ok(*x)
"""
    call = "build(i)?" if case == "direct" else "f(i)?"
    setup = "" if case == "direct" else "f = build\n"
    if case in ("closure", "recreate"):
        setup = """n = 1
f = def [n](i: i64) -> Result[i64, AllocError]:
    if n < 0:
        return Ok(0)
    build(i)
"""

    invoke = f"v = {call}\nif v != i:\n    return Ok(1)\n"
    if case == "each":
        invoke = invoke.replace("v = ", "v = with use(&provider):\n    ")
    elif case == "recreate":
        invoke = "with use(&provider):\n" + indent(setup + invoke, "    ")
        setup = ""
    if case == "generator":
        helper += """
def stream(n: i64) -> Generator[i64]:
    f = build
    for j in range(n):
        yield f(j).unwrap()
"""
        body = f"""mut seen = 0
for v in stream({count}):
    if v != seen:
        return Ok(1)
    seen += 1
if seen != {count}:
    return Ok(1)
"""
    else:
        body = setup + f"for i in range({count}):\n" + indent(invoke, "    ")
    if case not in ("each", "recreate"):
        body = "with use(&provider):\n" + indent(body, "    ")

    error = "AllocError | OverflowError[i64]" if case == "generator" else "AllocError"
    return f"""import std.alloc as alloc
{helper}
def main() -> Result[i32, {error}]:
    provider = {init}
{indent(body, "    ")}    Ok(0)
"""


def check_routing(case, compilers):
    # A fallback to the system could look like a faster budget.
    with tempfile.TemporaryDirectory() as work:
        path = Path(work) / f"{case}.arena"
        path.write_text(source(case, 'trace("target", 0)?', 3))
        for driver in compilers:
            output = verify.compare(path, path.parent, False, compiler=driver, modes=((),))
            if output.count(b"grant target ") != 3 or output.count(b"free target ") != 3:
                raise SystemExit(f"{driver} {case} expected one selected box per call, got {output!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--spike", type=Path, action="append", required=True,
                        help="scoped driver, repeat in comparison order")
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--count", type=int, default=120000)
    parser.add_argument("--rounds", type=int, default=20)
    args = parser.parse_args()
    if args.rounds < 1 or args.count < 1:
        parser.error("rounds and count must be positive")
    os.environ.update(PLENTY_CACHE="off", LC_ALL="C")
    batch_cost.WORK.mkdir(exist_ok=True, parents=True)
    drivers = {str(i): [driver.resolve(), "--no-strip"] for i, driver in enumerate(args.spike)}
    compilers = list(dict.fromkeys(command[0] for command in drivers.values()))
    for case in CASES:
        check_routing(case, compilers)
        for provider, init in PROVIDERS.items():
            name = f"callback-{case}-{provider}"
            path = batch_cost.WORK / f"{name}.arena"
            path.write_text(source(case, init, args.count))
            programs = batch_cost.build(path, name, drivers)
            batch_cost.measure(name, programs, args.cpu, args.rounds, 0, args.count)


if __name__ == "__main__":
    main()
