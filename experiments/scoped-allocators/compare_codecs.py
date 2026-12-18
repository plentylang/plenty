"""Compare ordinary scoped std.encoding calls with an optional B13 control build."""
import argparse
import base64
import json
from pathlib import Path
import tempfile

import verify


# A 57-byte input fills one 76-character MIME line. One extra byte needs a break.
SAMPLES = (
    "", "oak", "a" * 57, "a" * 58,
    "A long afternoon in the garden, with its flowers and stone paths.",
    "Field samples from the greenhouses. " * 9,
)
CODECS = ("hex", "base32", "base32hex", "base64", "base64url", "base64mime", "custom")


def answers(text):
    data = text.encode("ascii")
    standard = base64.b64encode(data).decode()
    return (
        data.hex(), base64.b32encode(data).decode(), base64.b32hexencode(data).decode(),
        standard, base64.urlsafe_b64encode(data).decode().rstrip("="),
        "\r\n".join(standard[i:i + 76] for i in range(0, len(standard), 76)),
        data.hex().translate(str.maketrans("0123456789abcdef", "ABCDEFGHIJKLMNOP")),
    )


def program(explicit, override=False):
    # The same client can run before or after a library introduces *_in APIs.
    storage = "storage: &alloc.Allocator, " if explicit else ""
    target = "_in(storage, " if explicit else "("
    branches = []
    for index, name in enumerate(CODECS):
        prefix = "custom." if name == "custom" else f"encoding.{name}_"
        setup = ""
        if name == "custom":
            setup = f'        custom = encoding.custom{target}"ABCDEFGHIJKLMNOP")?\n'
        branches.append(f"""    if index == {index}:
{setup}        encoded = {prefix}encode{target}data)?
        decoded = {prefix}decode{target}&encoded)?
        text = {prefix}text{target}data)?
        restored = {prefix}from_text{target}&text)?
        sizes = decoded.len() == len(data) and restored.len() == len(data)
        return Ok((text, sizes and decoded.matches(0, data) and restored.matches(0, data)))""")
    call = f"convert({'&provider, ' if explicit else ''}data, index)"
    if override:
        call = "with use(&outer):\n        " + call
    elif not explicit:
        call = "with use(&provider):\n        " + call
    samples = [
        f"    exercise(b{json.dumps(text)}, {index}, {json.dumps(answer)})?"
        for text in SAMPLES for index, answer in enumerate(answers(text))
    ]
    body = "\n".join(branches)
    runs = "\n".join(samples)
    return f"""import std.encoding as encoding
{"import std.alloc as alloc" if explicit else ""}

def convert({storage}data: &[u8], index: i64) -> Result[(str, bool), encoding.EncodingError]:
{body}
    Err(encoding.EncodingError.InvalidLength)

def attempt(data: &[u8], index: i64, expected: &strview, at: i64) -> Result[bool, IoError | AllocError]:
    provider = trace("codec", at)?
    {'outer = trace("outer", 1)?' if override else ''}
    result = {call}
    drop(provider)
    match result:
        case Ok((text, ok)):
            print("roundtrip", ok and text == expected)?
            Ok(True)
        case Err(cause):
            print(cause)?
            Ok(False)

def exercise(data: &[u8], index: i64, expected: &strview) -> Result[(), IoError | AllocError]:
    for at in range(1, 25):
        done = attempt(data, index, expected, at)?
        print("baseline")?
        if done:
            break
    Ok(())

def main() -> Result[(), IoError | AllocError]:
{runs}
    Ok(())
"""


def check(trace):
    # Compare each failing prefix to the grants from its successful run.
    # An empty payload still initializes the Bytes owners.
    prefixes = []
    cases = failures = 0
    for attempt in trace.removesuffix(b"baseline\n").split(b"baseline\n"):
        events = attempt.splitlines()
        if events[:1] != [b"create codec"] or events.count(b"destroy codec") != 1:
            raise SystemExit("unbalanced codec provider")
        grants, frees = [], []
        for line in events:
            match line.split():
                case [b"grant", b"codec", number, request, size]:
                    if int(number) != len(grants) + 1:
                        raise SystemExit("missing allocation request")
                    grants.append((request, size))
                case [b"free", b"codec", size]:
                    frees.append(size)
        if sorted(frees) != sorted(size for _, size in grants):
            raise SystemExit("partial result remained live after attempt")
        if b"roundtrip True" in events:
            if not grants or prefixes != [grants[:i] for i in range(len(grants))]:
                raise SystemExit("refusal runs did not cover each successful request")
            cases += 1
            prefixes.clear()
        else:
            refusal = f"refuse codec {len(prefixes) + 1}".encode()
            if refusal not in events or b"Allocation(AllocError.OutOfMemory)" not in attempt:
                raise SystemExit("wrong answer or unexpected codec error")
            prefixes.append(grants)
            failures += 1
    if prefixes or cases != len(SAMPLES) * len(CODECS):
        raise SystemExit("missing round trip")
    return cases, failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ordinary-driver", type=Path, default=verify.DRIVER)
    parser.add_argument("--explicit-driver", type=Path, help="scoped_alloc built with B13 codec APIs")
    parser.add_argument("--memcheck", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=verify.TARGET) as tmp:
        root = Path(tmp)
        source = root / "codecs.arena"

        def run(driver, explicit=False, override=False):
            source.write_text(program(explicit, override), encoding="utf-8")
            output = verify.compare(source, root, args.memcheck, compiler=driver)
            # Ignore registration of the second provider. Any request to it
            # would change the trace, even if the operation then recovered.
            if override:
                count = output.count(b"baseline\n")
                for event in (b"create outer\n", b"destroy outer\n"):
                    if output.count(event) != count:
                        raise SystemExit("unexpected lifetime of outer provider")
                    output = output.replace(event, b"")
            return output

        baseline = run(args.ordinary_driver.resolve())
        cases, refused = check(baseline)
        print(f"{cases} round trips and {refused} refusals passed with ordinary calls")
        if args.explicit_driver:
            for explicit, override in [(False, False), (True, False), (True, True)]:
                if run(args.explicit_driver.resolve(), explicit, override) != baseline:
                    raise SystemExit(f"trace changed for {explicit=}, {override=}")
            print("B13 ordinary, explicit and explicit inside a refusing selection all matched")


if __name__ == "__main__":
    main()
