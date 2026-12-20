"""Try ordinary reusable workspaces when one library call needs two providers."""
import re
import tempfile
from pathlib import Path
from textwrap import indent

import verify
from compare_codecs import CODECS


def formatter(source):
    start = source.index("pub def string_formatter(")
    end = source.index("\n\n", start)
    body = verify.changed(source[start:end], "64)) ->", "64), workspace: Option[Bytes] = Nothing) ->")
    body = verify.changed(body,
        "    mut scratch = with_capacity(32).map_error(FormatError.Allocation)?",
        """    mut scratch = match workspace:
        case Some(buffer):
            buffer
        case Nothing:
            with_capacity(32).map_error(FormatError.Allocation)?""")
    return source[:start] + body + source[end:]


# The class fields release in declaration order. Put the temporary pieces
# first to preserve the ordinary function's reverse local cleanup order.
def splitter(source):
    start = source.index("pub def split(")
    end = source.index("# One argument", start)
    core = source[source.index("    mut started", start):end]
    core = re.sub(r"\bpieces\b", "self._pieces", core)
    core = re.sub(r"\bwords\b", "self.words", core)
    core = verify.changed(core, "Ok(self.words)", "Ok(())")
    return source[:start] + """pub def split(text: &strview, comments: bool = False) -> Result[list[str], ShlexError]:
    mut worker = splitter()?
    worker.fill(text, comments)?
    Ok(worker.words)

pub def splitter() -> Result[Splitter, ShlexError]:
    words = list[str]().map_error(ShlexError.Allocation)?
    pieces = list[str]().map_error(ShlexError.Allocation)?
    Ok(Splitter(pieces, words))

pub class Splitter:
    _pieces: list[str]
    pub words: list[str]

    pub def split(self: &mut Splitter, text: &strview, comments: bool = False) -> Result[(), ShlexError]:
        self.words.clear()
        outcome = self.fill(text, comments)
        self._pieces.clear()
        if outcome.is_err():
            self.words.clear()
        outcome

    def fill(self: &mut Splitter, text: &strview, comments: bool) -> Result[(), ShlexError]:
""" + indent(core, "    ") + source[end:]


SCOPED_FORMATTER = """    temporary = with use(&scratch):
        binary.empty().map_error(fmt.FormatError.Allocation)?
    mut output = with use(&data):
        fmt.string_formatter(1024, 8, workspace=Some(temporary))?"""


WORKLOADS = Path(__file__).with_name("migration")
SPLIT_POLICY = """pub class Pieces:
    lists: alloc.Allocator

    pub def empty_list[T](self) -> Result[list[T], AllocError]:
        self.lists.list_with_capacity[T](0)

    pub def join_text(self, separator: &strview, parts: &[str]) -> Result[str, AllocError]:
        separator.join(parts)

"""


# All seven encoders produce ASCII. Converting that known-valid byte
# sequence with to_text_lossy leaves only allocation errors to translate.
def mixed_text(explicit):
    imports = """import std.alloc as alloc
import std.encoding as encoding
import std.bytes as binary

"""
    if explicit:
        imports += """pub class Output:
    work: alloc.Allocator
    result: alloc.Allocator

    pub def bytes_with_capacity(self, n: i64) -> Result[binary.Bytes, AllocError]:
        self.work.bytes_with_capacity(n)

    pub def decode_text(self, data: &[u8]) -> Result[str, binary.BytesError]:
        self.result.decode_text(data)

"""
    head = """def render(kind: i64, data: &[u8], work: &alloc.Allocator, result: &alloc.Allocator) -> Result[str, encoding.EncodingError]:
"""
    if explicit:
        head += "    out = Output(work.share(), result.share())\n"
    body = ""
    for i, codec in enumerate(CODECS):
        prefix = "custom." if codec == "custom" else f"encoding.{codec}_"
        body += f"    if kind == {i}:\n"
        if codec == "custom":
            body += '        custom = encoding.custom("ABCDEFGHIJKLMNOP")?\n'
        if explicit:
            body += f"        return {prefix}text_in(&out, data)\n"
        else:
            body += f"""        buffer = with use(work):
            {prefix}encode(data)?
        with use(result):
            return buffer.to_text_lossy().map_error(encoding.EncodingError.Allocation)
"""
    return imports + head + body + f"""    Err(encoding.EncodingError.InvalidLength)

def attempt(kind: i64, data: &[u8], a: i64, b: i64) -> Result[bool, AllocError | IoError]:
    work = trace("stage", a)?
    result = trace("final", b)?
    got = render(kind, data, &work, &result)
    drop(work)
    drop(result)
    match got:
        case Ok(spelling):
            print("ok", spelling)?
            Ok(True)
        case Err(reason):
            print(reason)?
            Ok(False)

def main() -> Result[(), AllocError | IoError]:
    for kind in range({len(CODECS)}):
        for data in &[b"", b"maple", b"{"oak and maple " * 8}"]?:
            for n in range(1, 9):
                finished = attempt(kind, data, n, 0)?
                print("baseline")?
                if finished:
                    break
            drop(attempt(kind, data, 0, 1)?)
            print("baseline")?
    Ok(())
"""


def reports():
    report = (WORKLOADS / "report.arena").read_text()
    original = report[:report.index("def heading(")] + """def heading(labels: &alloc.Allocator, line: &strview) -> Result[str, AllocError | shlex.ShlexError]:
    words = shlex.split_in(labels, line)?
    joined = labels.join_text(" / ", &words)?
    labels.upper_text(&joined)

def prepare(labels: &alloc.Allocator, exports: &alloc.Allocator, input: &strview) -> Result[(str, str), AllocError | shlex.ShlexError | encoding.EncodingError]:
    title = heading(labels, input)?
    data = encoding.hex_text_in(exports, title.as_bytes())?
    Ok((title, data))

""" + report[report.index("def attempt("):]
    return original, report


def check_releases(trace):
    """Each attempt ends with no blocks or providers, even on refusal."""
    live = {}
    for line in [*trace.splitlines(), b"baseline"]:
        match line.split():
            case [b"create", label]:
                if label in live:
                    raise ValueError(f"duplicate provider {label}")
                live[label] = set()
            case [b"grant", label, _, _, size]:
                if size in live[label]:
                    raise ValueError(f"indistinguishable live blocks for {label}")
                live[label].add(size)
            case [b"free", label, size]:
                live[label].remove(size)
            case [b"destroy", label]:
                if live.pop(label):
                    raise ValueError(f"destroyed {label} with live blocks")
            case [b"baseline"] if live:
                raise ValueError(f"unreleased providers or blocks: {live}")


def check(drivers, memcheck):
    control, *_, focused, _recent, broad = drivers

    def execute(driver, name, program):
        with tempfile.TemporaryDirectory(dir=control.parent) as tmp:
            path = Path(tmp) / name
            path.write_text(program)
            trace = verify.compare(path, path.parent, memcheck, compiler=driver)
            check_releases(trace)
            return trace

    check_collections(execute, control, focused)
    check_arguments(execute, control, focused)
    check_limit(execute, control, focused)
    check_report(execute, drivers)
    check_stages(execute, drivers)
    check_formatter(execute, control, broad)
    check_splitter(execute, drivers)
    check_codecs(execute, drivers)


def check_collections(execute, control, focused):
    program = (WORKLOADS / "collections.arena").read_text()
    start = program.index("    with use(&out):")
    end = program.index("print(fixed.capacity()")
    explicit = program[:start] + """    fixed = out.fixed_list[str](2)?
    values = out.into_values(source)?
    keys = out.to_set(players.keys())?
    both = out.union(&left, &right)?
    lower = out.lower_text(&name)?
    stripped = out.strip_bytes(data, chars)?
    """ + program[end:]
    reference = execute(control, "collections.arena", explicit)
    success, *failures = reference.removesuffix(b"baseline\n").split(b"baseline\n")
    if not success.endswith(b"True\n") or len(failures) != success.count(b"grant out "):
        raise ValueError("incomplete collection exercise")
    for i, trace in enumerate(failures, 1):
        if f"refuse out {i}\n".encode() not in trace or not trace.endswith(b"False\n"):
            raise ValueError(f"expected refusal at request {i}")
    if execute(focused, "collections.arena", program) != reference:
        raise ValueError("grouping the six calls changed their requests or cleanup")


def check_arguments(execute, control, focused):
    program = (WORKLOADS / "arguments.arena").read_text()
    split_call = program[program.index("    name ="):program.index("\n\ndef attempt(")]
    original = program.replace(split_call, '    output.upper_text("maple ".repeat(4)?)')
    naive = program.replace(split_call, '    with use(output):\n        "maple ".repeat(4)?.upper()')
    reference = execute(control, "arguments.arena", original)
    if b"refuse source 1" not in reference or b"refuse destination 1" not in reference:
        raise ValueError("the two operations must be able to fail independently")
    if execute(focused, "arguments.arena", program) != reference:
        raise ValueError("evaluating the argument before selection changed its policy")
    combined = execute(focused, "arguments.arena", naive)
    if b"grant source " in combined or b"refuse destination 2" not in combined:
        raise ValueError("expected both requests under a combined selection")


def check_report(execute, drivers):
    control = next(iter(drivers))
    original, report = reports()
    reference = execute(control, "report.arena", original)
    if (reference.count(b"refuse labels ") != 11 or reference.count(b"refuse exports ") != 3
            or reference.count(b"MAPLE / SUMMER GARDEN\n4d41504c45202f2053554d4d45522047415244454e\n") != 2):
        raise ValueError("incomplete two-provider report exercise")
    for driver in drivers:
        if execute(driver, "report.arena", report) != reference:
            raise ValueError(f"{driver.name} changed the two-provider report")
    print("Both report outputs matched, including all 14 refusal points.", flush=True)


def check_limit(execute, control, focused):
    # A generic adapter can impose rules on a logical buffer length,
    # before the allocator even sees a request for the underlying storage.
    program = (WORKLOADS / "limit.arena").read_text()
    policy = """pub class Limit:
    size: i64

    pub def bytes_with_capacity(self, n: i64) -> Result[binary.Bytes, AllocError]:
        if n > self.size:
            return Err(AllocError.CapacityOverflow)
        binary.with_capacity(n)

"""
    start = program.index("    # The application")
    end = program.index("    encoding.hex_encode(data)")
    direct = program[:start] + program[end:]
    original = direct.replace("def render(", policy + "def render(")
    original = original.replace("hex_encode(data)", "hex_encode_in(&Limit(limit), data)")
    reference = execute(control, "limit.arena", original)
    after = execute(focused, "limit.arena", program)
    if after != reference or reference.count(b"CapacityOverflow") != 4 or reference.count(b"ok True") != 4:
        raise ValueError("the label limit changed after migration")
    naive = execute(focused, "limit.arena", direct)
    if b"CapacityOverflow" in naive or naive.count(b"ok True") != 6:
        raise ValueError("selection alone must not apply the application label limit")
    print("Both argument providers and all 12 label limits matched with explicit checks.", flush=True)


def check_stages(execute, drivers):
    control, *preserved, recent, _ = drivers
    stages = (WORKLOADS / "stages.arena").read_text()
    reference = execute(control, "stages.arena", stages)
    for driver in preserved:
        if execute(driver, "stages.arena", stages) != reference:
            raise ValueError(f"{driver.name} changed a multi-stage policy")
    direct = stages[:stages.index("pub class Stages:")] + stages[stages.index("def exercise("):]
    direct = (direct.replace(", storage: &Stages", "").replace("_in(storage, ", "(")
              .replace("    storage = Stages(left.share(), right.share())\n", "")
              .replace("    drop(storage)\n", "").replace("exercise(kind, &storage)", "exercise(kind)"))
    single = execute(recent, "stages.arena", direct)
    # Sweep each provider through the first success. Moving all requests
    # to the inner selection changes which refusals can be observed.
    for trace, counts in ((reference, (5, 8)), (single, (0, 13))):
        if (trace.count(b"refuse first "), trace.count(b"refuse second ")) != counts:
            raise ValueError("unexpected multi-stage allocation policy")
        if any(trace.count(f"ok {kind} True\n".encode()) != 2 for kind in range(3)):
            raise ValueError("incomplete multi-stage example")
    print("Alphabet, wrapping and quoting matched 19 attempts through the focused trial.", flush=True)


def check_formatter(execute, control, broad):
    # Replace just the function under test. Keep every caller, refusal,
    # drop and post-return reservation identical across the two APIs.
    formatter = (WORKLOADS / "format.arena").read_text()
    channels = (verify.CASES / "channels.arena").read_text().split("def render(", 1)[0]
    start = formatter.index("def render(")
    original = channels + formatter[start:formatter.index("    temporary")] + """    policy = Channels(data.share())
    mut output = with use(scratch):
        fmt.string_formatter_in(&policy, 1024, 8)?
    output.text(value)?
    with use(dest):
        fmt.finish_in(&policy, &output)

""" + formatter[formatter.index("def attempt("):]
    reference = execute(control, "format.arena", original)
    if execute(broad, "format.arena", formatter) != reference:
        raise ValueError("the supplied formatting buffer changed an allocation or result")
    events = (b"baseline\n", b"refuse ", b"ok True", b"LimitExceeded")
    if tuple(reference.count(event) for event in events) != (56, 38, 14, 4):
        raise ValueError("incomplete formatter exercise")
    print("Formatter matched 56 attempts, including 38 refusals.", flush=True)


def check_splitter(execute, drivers):
    control, *preserved, recent, broad = drivers
    split = (WORKLOADS / "split.arena").read_text()
    imports, body = split.split("def split(", 1)
    signature = "def split(" + body.splitlines(keepends=True)[0]
    attempts = split[split.index("def attempt("):]
    policy = imports + SPLIT_POLICY + signature + """    policy = Pieces(rows.share())
    with use(words):
        shlex.split_in(&policy, input)

""" + attempts
    direct = imports + signature + "    with use(words):\n        shlex.split(input)\n\n" + attempts
    reference = execute(control, "split.arena", policy)
    if (reference.count(b"baseline\n") != 12 or reference.count(b"refuse rows ") != 10
            or reference.count(b"refuse words ") != 1):
        raise ValueError("incomplete splitter exercise")
    for driver in (*preserved, broad):
        source = split if driver == broad else policy
        if execute(driver, "split.arena", source) != reference:
            raise ValueError(f"{driver.name} lost the independent row and word policies")
    single = execute(recent, "split.arena", direct)
    if b"grant rows " in single or b"grant words 11 " not in single or single.count(b"refuse ") != 1:
        raise ValueError("expected the single selection to use the word provider for both roles")

    reused = execute(broad, "reuse.arena", (WORKLOADS / "reuse.arena").read_text())
    first_batch, later = reused.split(b'first ["maple", "a long summer afternoon"]\n')
    if (first_batch.count(b"grant rows ") != 9 or b"grant rows " in later
            or later.count(b"True 0\n") != 2 or b"refuse refused 2\n" not in later
            or b'again ["maple", "a long summer afternoon"]\n' not in later
            or not later.endswith(b"destroy rows\ndestroy text\n")):
        raise ValueError("splitter failed to clear partial words or reuse storage")
    print("Splitter matched 12 attempts, including 11 refusals, and reused both lists.", flush=True)


def check_codecs(execute, drivers):
    control, *trials = drivers
    reference = execute(control, "text.arena", mixed_text(True))
    events = (b"baseline\n", b"refuse stage ", b"refuse final ", b"ok ")
    if tuple(reference.count(event) for event in events) != (82, 40, 13, 29):
        raise ValueError("incomplete codec text exercise")
    for driver in trials:
        explicit = ("encoding", "hex_text_in") not in drivers[driver]
        if execute(driver, "text.arena", mixed_text(explicit)) != reference:
            raise ValueError(f"{driver.name} changed a codec's staging or result policy")
    print("Independent codec byte and text providers matched 82 attempts, including 53 refusals.",
          flush=True)
