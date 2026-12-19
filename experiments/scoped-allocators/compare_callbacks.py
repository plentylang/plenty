"""Check whether adding a selection changes unrelated callable signatures."""
import argparse
import re
import shutil
import subprocess
import tempfile
import textwrap
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import verify

TESTS = Path(__file__).resolve().parents[2] / "tests"
MODULES = (
    "callable*", "boxed_callable*", "closure_captures", "closure_expressions",
    "closure_factories", "closure_generics", "consuming_threads", "data_callable_bounds",
    "executor*", "key_sorting", "par_pipelines", "parallel", "pipelines", "stable_sorting",
    "sum_fallbacks", "threads", "view_sorting", "callback_registry",
)
MAIN = re.compile(r"^def main\(\).*?:\s*\n(?=    )", re.MULTILINE)
UNSUPPORTED = "borrowed or hidden task/channel ownership is unsupported"


def examples():
    # Ignore fragments, generated formats and repeated source strings. Some
    # whole programs are intentional negative tests. Compile before counting.
    seen = set()
    for path in sorted({p for name in MODULES for p in TESTS.glob(f"test_{name}.rs")}):
        content = path.read_text()
        for match in re.finditer(r'r#"(.*?)"#', content, re.DOTALL):
            source = match[1].strip()
            if source not in seen and MAIN.search(source):
                seen.add(source)
                line = content.count("\n", 0, match.start()) + 1
                yield f"{path.stem}:{line}", source + "\n"


def with_probe(source, scope):
    start = MAIN.search(source).end()
    probe = f"""    with {scope}:
        choose_probe = scoped_probe
        drop(choose_probe(1).unwrap())
"""
    helper = """
def scoped_probe(value: i64) -> Result[list[i64], AllocError]:
    [value]
"""
    return source[:start] + probe + source[start:] + helper


def variants(source):
    # One example declares its own function named use. Preserve its binding.
    shadowed = "def use(" in source
    yield with_probe(source, "system()" if shadowed else 'use(trace("extra", 0).unwrap())')

    start = MAIN.search(source).end()
    body = source[start:].splitlines(keepends=True)
    end = next((i for i, line in enumerate(body)
                if line.strip() and not line.startswith((" ", "\t", "#"))), len(body))
    scope = "system()" if shadowed else "use(current())"
    wrapped = textwrap.indent("".join(body[:end]), "    ")
    yield source[:start] + f"    with {scope}:\n" + wrapped + "".join(body[end:])


def compare_example(source, driver, memcheck):
    # Only the runnable examples have an output contract. Keep the probe
    # silent so all original grants, refusals and releases must still match.
    relative = source.relative_to(verify.CASES)
    original = source.read_text()
    modes = verify.CLEANUP_MODES if "scratch(" in original else verify.MODES
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        if relative.parts[0] == "packages":
            shutil.copytree(verify.CASES / "packages", root / "packages")
        expected = verify.compare(source, root, False, compiler=driver, modes=((),))
        edited = root / relative
        edited.write_text(with_probe(original, "system()"))
        actual = verify.compare(edited, root, memcheck, compiler=driver, modes=modes)
        if actual != expected:
            raise SystemExit(f"{relative} output changed after adding an unrelated callback")
    return sum("--shared" not in flags for flags in modes) if memcheck else 0


def run(compiler, flags, source, build):
    with tempfile.TemporaryDirectory() as work:
        path = Path(work) / "main.arena"
        path.write_text(source)
        args = [path, "-o", Path(work) / "program"] if build else ["--check", path]
        result = subprocess.run([compiler, *flags, *args], capture_output=True,
                                text=True, timeout=120, check=False)
        if result.returncode == 0:
            return ""
        if result.returncode != 1 or "error:" not in result.stderr or "panicked" in result.stderr:
            raise RuntimeError(f"{path.name} exited {result.returncode}\n{result.stderr}\n{source}")
        return result.stderr.replace(str(path), path.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", type=Path, default=verify.DRIVER)
    parser.add_argument("--previous", type=Path, help="compare a prior experimental driver")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--build", action="store_true", help="also link each variant")
    parser.add_argument("--run-examples", action="store_true",
                        help="instead compare runnable examples before and after a silent callback")
    parser.add_argument("--memcheck", action="store_true", help="run edited examples under Valgrind")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--shared", action="store_true")
    modes.add_argument("--fast-compile", action="store_true")
    args = parser.parse_args()
    flags = ["--shared"] if args.shared else ["--fast-compile"] if args.fast_compile else []
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    if args.run_examples:
        if args.previous or args.build or flags:
            parser.error("--run-examples uses one driver and builds all three modes")
        driver = args.driver.resolve()
        cases = sorted(p for p in verify.CASES.rglob("*.arena") if p.name != "escapes.arena")
        with ThreadPoolExecutor(args.jobs) as pool:
            checks = sum(pool.map(lambda p: compare_example(p, driver, args.memcheck), cases))
        print(f"{len(cases)} examples matched after adding a callback in all three modes")
        if args.memcheck:
            print(f"{checks} Memcheck runs passed")
        return
    if args.memcheck:
        parser.error("--memcheck needs --run-examples")
    drivers = [args.previous, args.driver] if args.previous else [args.driver]
    sources = list(examples())

    def accepted(item):
        return not run(drivers[0], (), item[1], False)

    with ThreadPoolExecutor(args.jobs) as pool:
        cases = [item for item, ok in zip(sources, pool.map(accepted, sources)) if ok]
        if not cases:
            raise SystemExit("no complete programs accepted")
        print(f"{len(cases)} of {len(sources)} complete programs accepted before selection")
        failed = []
        for driver in drivers:
            for index, name in enumerate(("original", "unrelated callback", "whole main")):
                def check(item, index=index, driver=driver):
                    program = (item[1], *variants(item[1]))[index]
                    return run(driver, flags, program, args.build)

                errors = [(case[0], why) for case, why in zip(cases, pool.map(check, cases)) if why]
                print(f"{driver.name} {name}: {len(cases) - len(errors)}/{len(cases)} accepted")
                if driver == args.driver:
                    for case, why in errors:
                        if index != 2 or UNSUPPORTED not in why:
                            failed.append(f"{case} ({name})\n{why}")
        if failed:
            raise SystemExit("\n".join(failed))


if __name__ == "__main__":
    main()
