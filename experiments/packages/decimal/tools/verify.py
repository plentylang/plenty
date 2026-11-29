#!/usr/bin/env python3
"""Check std.decimal against CPython and local decTest files."""

import argparse
from collections import Counter
from dataclasses import dataclass
import decimal
import os
from pathlib import Path
import random
import shlex
import shutil
import struct
import subprocess
import tempfile

PACKAGE = Path(__file__).resolve().parents[1]
ROUNDING = {
    name: getattr(decimal, "ROUND_" + name.upper())
    for name in ("half_even", "half_up", "half_down", "down", "up", "floor", "ceiling")
}
EXACT = {
    "add": lambda left, right: left + right,
    "subtract": lambda left, right: left - right,
    "multiply": lambda left, right: left * right,
    "compare": lambda left, right: decimal.Decimal((left > right) - (left < right)),
}
QUANTUM = [decimal.Decimal((0, (1,), -places)) for places in range(39)]


@dataclass
class Case:
    name: str
    fields: tuple[str, ...]
    expected: str | float


def fits(value):
    return (
        value.is_finite()
        and value.as_tuple().exponent >= -38
        and len(value.as_tuple().digits) <= 38
        and (not value or value.adjusted() < 38)
    )


def render(value):
    if not fits(value):
        return "range"
    return format(value if value else value.copy_abs(), "f")


def render_arithmetic(value):
    if fits(value):
        return render(value)
    truncated = value.quantize(QUANTUM[38], rounding=decimal.ROUND_DOWN) if value.as_tuple().exponent < -38 else value
    sign, digits, exponent = truncated.as_tuple()
    wrapped = decimal.Decimal((sign, digits[-38:], exponent))
    return f"range {render(wrapped)}"


def rounded(value, places, mode):
    return value.quantize(QUANTUM[places], rounding=ROUNDING[mode])


def divmod_render(left, right, mode):
    quotient = rounded(left / right, 0, mode)
    remainder = left - quotient * right
    if not fits(quotient):
        return render_arithmetic(quotient)
    if not fits(remainder):
        return render_arithmetic(remainder)
    return f"{render(quotient)} {render(remainder)}"


def allocation_render(value, parts):
    sign, digits, exponent = value.as_tuple()
    units = int("".join(map(str, digits)))
    quotient, extra = divmod(units, parts)
    shares = [
        decimal.Decimal((sign, tuple(map(int, str(quotient + (index < extra)))), exponent))
        for index in range(parts)
    ]
    return " ".join(map(render, shares))


def render_status(rounded_value, inexact):
    value = render_arithmetic(rounded_value)
    status = f"{value} {inexact}" if fits(rounded_value) else value
    return f"{value} | {status}"


def generated_cases(seed, samples):
    rng = random.Random(seed)
    # Exercise extreme scales, exact ties, ties with discarded trailing digits,
    # cancellation before overflow checking, and carry after rounding.
    edge_pairs = [
        ("0.00", "-1.0"),
        ("1.000", "1"),
        ("99999999999999999999999999999999999999", "1"),
        ("99999999999999999999999999999999999999", "-0.01"),
        ("99999999999999999999999999999999999999", "-99999999999999999999999999999999999999"),
        ("-0.00000000000000000000000000000000000001", "0.00000000000000000000000000000000000003"),
        ("9999999999999999999.9999999999999999999", "9999999999999999999.9999999999999999999"),
        ("-7.00", "2.0"),
        ("7.00", "-2.0"),
        ("2.5000000000000000000000000000000000001", "1"),
        ("-1.250", "2"),
        ("1.5", "2.00"),
        ("9007199254740993", "1"),
        ("9007199254740995", "1"),
        ("-9007199254740993", "1"),
    ]

    def random_operand():
        digits = rng.randint(1, 38)
        coefficient = rng.randrange(10**digits)
        scale = rng.randint(0, 38)
        return render(decimal.Decimal((rng.randrange(2), tuple(map(int, str(coefficient))), -scale)))

    for index, (a, b) in enumerate(edge_pairs + [(random_operand(), random_operand()) for _ in range(samples)]):
        left, right = map(decimal.Decimal, (a, b))
        for operation, apply in EXACT.items():
            yield Case(f"generated/{index}/{operation}", (operation, a, b), render_arithmetic(apply(left, right)))
        yield Case(f"generated/{index}/normalize", ("normalize", a), render(left.normalize()))
        yield Case(f"generated/{index}/to_float", ("to_float", a), float(left))
        # Use a separate stream so the existing numerical seeds remain reproducible.
        parts = 1 + (index * 37 % 31)
        yield Case(f"generated/{index}/allocate", ("allocate", a, str(parts)), allocation_render(left, parts))

        if index < len(edge_pairs):
            rounding_cases = [(places, mode) for places in (0, 1, 2, 19, 37, 38) for mode in ROUNDING]
        else:
            rounding_cases = [(rng.randrange(39), rng.choice(tuple(ROUNDING)))]
        for places, mode in rounding_cases:
            prefix = f"generated/{index}/{places}/{mode}"
            args = str(places), mode
            decimal.getcontext().clear_flags()
            value = rounded(left, places, mode)
            yield Case(f"{prefix}/quantize", ("quantize", a, *args), render_status(value, decimal.getcontext().flags[decimal.Inexact]))
            decimal.getcontext().clear_flags()
            value = rounded(left * right, places, mode)
            yield Case(f"{prefix}/mul_quantize", ("mul_quantize", a, b, *args), render_status(value, decimal.getcontext().flags[decimal.Inexact]))
            if right:
                decimal.getcontext().clear_flags()
                value = rounded(left / right, places, mode)
                yield Case(f"{prefix}/divide", ("divide", a, b, *args), render_status(value, decimal.getcontext().flags[decimal.Inexact]))
                if index >= len(edge_pairs) or places == 0:
                    yield Case(f"{prefix}/divmod", ("divmod", a, b, mode), divmod_render(left, right, mode))

    parse_inputs = {
        " .25 ": "0.25",
        "1.": "1",
        "-0.000": "0.000",
        "1.50e+1": "15.0",
        "0e+100000000000000000000000000000": "0",
        "1e-100000000000000000000000000000": "range",
        "1e+100000000000000000000000000000": "range",
        "1e+100000000000000000000000000000X": "invalid",
        "0." + "0" * 200 + "1e+201": "1",
        "0." + "0" * 200 + "1e+200": "0.1",
        "9" * 38: "9" * 38,
        "9" * 39: "range",
        ".": "invalid",
        "-": "invalid",
        "1.2.3": "invalid",
        "1e": "invalid",
        "1e+": "invalid",
        "1_2": "invalid",
        "1 2": "invalid",
        "nan": "invalid",
        "inf": "invalid",
        "３": "invalid",
    }
    for index, (value, expected) in enumerate(parse_inputs.items()):
        yield Case(f"parse/{index}", ("parse", value), expected)

    float_edges = (
        0.0, -0.0, 0.1, -0.1, 0.125, -0.125, 0.375,
        2.5, -2.5, 5e-324, -5e-324, 1e-38, 1e38, -1e38, 1e300,
    )
    floats = [
        struct.unpack(">d", rng.getrandbits(64).to_bytes(8, "big"))[0]
        for _ in range(samples)
    ]
    # Include the normal binary range where the result can be a nonzero Decimal.
    floats += [rng.uniform(-2, 2) * 2.0 ** rng.randint(-140, 130) for _ in range(samples)]
    for index, value in enumerate((*float_edges, *floats)):
        if value != value or abs(value) == float("inf"):
            continue  # Nonfinite inputs are covered by the integration suite.
        exact = decimal.Decimal.from_float(value)
        if index < len(float_edges):
            rounding_cases = [(places, mode) for places in (0, 2, 19, 38) for mode in ROUNDING]
        else:
            rounding_cases = [(rng.randrange(39), rng.choice(tuple(ROUNDING)))]
        for places, mode in rounding_cases:
            expected = "range" if exact.adjusted() >= 38 else render(rounded(exact, places, mode))
            yield Case(f"from_float/{index}/{places}/{mode}", ("from_float", repr(value), str(places), mode), expected)

    # Independent operands reach 114 aligned digits; the context below keeps
    # the fused sum exact before the single, explicit scale rounding.
    triples = [
        ("1.25", "1.02", "0.006"),
        ("9" * 38, "2", "-" + "9" * 38),
        ("1e-38", "-1e-38", "9" * 38),
        ("-1.5", "1", "0.00000000000000000000000000000000000001"),
    ]
    for index, (a, b, c) in enumerate(triples + [
        (random_operand(), random_operand(), random_operand()) for _ in range(samples)
    ]):
        left, right, addend = map(decimal.Decimal, (a, b, c))
        exact = left.fma(right, addend)
        scales = (0, 2, 38) if index < len(triples) else (rng.randrange(39),)
        for places in scales:
            for mode in ROUNDING:
                decimal.getcontext().clear_flags()
                value = rounded(exact, places, mode)
                yield Case(f"fma/{index}/{places}/{mode}", ("fma", a, b, c, str(places), mode),
                           render_status(value, decimal.getcontext().flags[decimal.Inexact]))


def corpus_cases(root):
    operations = set(EXACT) | {"quantize", "divide", "divmod", "reduce", "fma"}
    for path in sorted(root.glob("*.decTest")):
        if path.name == "testruntest.decTest":
            continue  # Deliberately wrong expected values test the upstream runner.
        mode = "half_up"
        for line in path.read_text(encoding="utf-8").splitlines():
            words = line.split()
            if len(words) < 2 or words[0].startswith("--"):
                continue
            if words[0].lower() == "rounding:":
                mode = words[1].lower()
                continue
            operation = words[1].lower()
            if operation not in operations or "->" not in words:
                continue
            tokens = shlex.split(line.split(" --", 1)[0])
            arrow = tokens.index("->")
            result_count = 2 if operation == "divmod" else 1
            expected_text = tokens[arrow + 1:arrow + 1 + result_count]
            flags = {flag.lower() for flag in tokens[arrow + 1 + result_count:]}
            if flags - {"rounded", "inexact"}:
                continue
            if flags and operation not in {"quantize", "divide", "fma"}:
                continue
            try:
                operands = list(map(decimal.Decimal, tokens[2:arrow]))
                expected = list(map(decimal.Decimal, expected_text))
            except decimal.InvalidOperation:
                continue
            if not all(map(fits, (*operands, *expected))):
                continue
            # Converting a positive exponent to plain form changes the
            # preferred result scale of exact arithmetic.
            if operation in {"add", "subtract", "multiply", "divmod"} and any(
                operand.as_tuple().exponent > 0 for operand in operands
            ):
                continue
            args = [render(operand) for operand in operands]
            if operation in {"divide", "quantize", "fma"}:
                places = -expected[0].as_tuple().exponent
                # Python precision can round to a positive exponent. The fixed
                # scale contract excludes that and does not implement 05UP.
                if places < 0 or mode not in ROUNDING or (operation == "divide" and not operands[1]):
                    continue
                if operation == "quantize":
                    args.pop()
                args.extend((str(places), mode))
            elif operation == "divmod":
                if not operands[1]:
                    continue
                args.append("down")
            elif operation == "reduce":
                operation = "normalize"
            result = (render_status(expected[0], "inexact" in flags)
                      if operation in {"divide", "quantize", "fma"}
                      else " ".join(map(render, expected)))
            yield Case(f"{path.name}/{tokens[0]}", (operation, *args), result)


def build_probe(compiler, directory, fast, cache):
    (directory / "plenty.toml").write_text("""manifest-version = 1

[package]
name = "decimal_oracle"
version = "0.0.1"
plenty-version = "0.8.32"

[[bin]]
name = "decimal_oracle"
path = "src/main.plenty"
""")
    (directory / "src").mkdir(exist_ok=True)
    shutil.copyfile(PACKAGE / "src" / "main.plenty", directory / "src" / "main.plenty")
    command = [compiler, "build", "--offline"]
    if fast:
        command.append("--fast-compile")
    subprocess.run(command, cwd=directory, env={**os.environ, "PLENTY_CACHE_DIR": str(cache)}, check=True)
    executable = "decimal_oracle.exe" if os.name == "nt" else "decimal_oracle"
    return directory / "target" / ("fast-compile" if fast else "optimized") / executable


def verify_comparison_diagnostics(compiler, consumer):
    for operator in ("==", "!="):
        (consumer / "src" / "main.plenty").write_text(f"""import std.decimal as decimal

def main() -> Result[(), ParseError | IoError]:
    a = decimal.parse("1.0")?
    b = decimal.parse("1.00")?
    print(a {operator} b)?
    Ok(())
""")
        result = subprocess.run(
            [compiler, "check", "--locked", "--offline"],
            cwd=consumer,
            capture_output=True,
            encoding="utf-8",
        )
        if (
            result.returncode == 0
            or "automatic equality is disabled for" not in result.stderr
            or "compare()" not in result.stderr
        ):
            raise SystemExit(f"expected Decimal {operator} to point to compare():\n{result.stderr}")
    print("Decimal == and != rejected with a compare() hint", flush=True)


def verify(program, cases):
    output = subprocess.run(
        [program],
        input="".join("\t".join(case.fields) + "\n" for case in cases),
        capture_output=True,
        encoding="utf-8",
        check=False,
    )
    if output.returncode:
        finished = len(output.stdout.splitlines())
        case = cases[min(finished, len(cases) - 1)]
        raise SystemExit(f"{program}: failed after {finished} cases at {case.name} {case.fields}\n{output.stderr}")
    rows = output.stdout.splitlines()
    if len(rows) != len(cases):
        raise SystemExit(f"{program}: expected {len(cases)} outputs, got {len(rows)}")
    for case, actual in zip(cases, rows, strict=True):
        if isinstance(case.expected, float):
            try:
                matches = float(actual) == case.expected
            except ValueError:
                matches = False
        else:
            matches = actual == case.expected
        if not matches:
            raise SystemExit(f"{program}: {case.name} {case.fields}\nexpected {case.expected!r}, got {actual!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", default="plenty")
    parser.add_argument("--dectest", type=Path, action="append", default=[])
    parser.add_argument("--seed", type=int, default=86)
    parser.add_argument("--samples", type=int, default=1000)
    args = parser.parse_args()
    compiler = shutil.which(args.compiler)
    if compiler is None:
        parser.error(f"compiler not found: {args.compiler}")
    compiler = str(Path(compiler).resolve())
    if args.samples < 0:
        parser.error("--samples must be nonnegative")
    print(f"CPython libmpdec {decimal.__libmpdec_version__}, seed {args.seed}", flush=True)
    # A scaled numerator can have 114 digits, and the relevant divisor
    # at most 76. This precision separates any finite in-range quotient
    # from a neighboring half even before explicit quantization.
    with decimal.localcontext() as context:
        context.prec = 256
        cases = list(generated_cases(args.seed, args.samples))
        print(f"{len(cases)} generated differential cases", flush=True)
        for root in args.dectest:
            if not root.is_dir():
                parser.error(f"missing decTest directory: {root}")
            upstream = list(corpus_cases(root))
            counts = ", ".join(f"{operation}={count}" for operation, count in sorted(Counter(
                case.fields[0] for case in upstream
            ).items()))
            print(f"{len(upstream)} applicable decTest cases from {root} ({counts})", flush=True)
            cases.extend(upstream)

    with tempfile.TemporaryDirectory(prefix="plenty-decimal-oracle-") as temp:
        temp = Path(temp)
        consumer = temp / "consumer"
        consumer.mkdir()
        for fast in (True, False):
            program = build_probe(compiler, consumer, fast, temp / "cache")
            verify(program, cases)
            print(f"{len(cases)} cases passed in {program.parent.name}", flush=True)
        verify_comparison_diagnostics(compiler, consumer)


if __name__ == "__main__":
    main()
