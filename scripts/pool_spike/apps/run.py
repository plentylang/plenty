"""Interleave runtime variants on the same cores, checking every result."""
import argparse
import csv
import os
import resource
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

OUT = Path(__file__).resolve().parents[3] / "target/pool-app"
MODES = ["base", "transfer", "grow", "front", "combined"]
CASES = {
    "logs-small": ("logs", "8 32 1024"),
    "logs-large": ("logs", "8 1024 96"),
    "logs-serial": ("logs", "1 1024 32"),
    "records-small": ("records", "8 32 256"),
    "records-large": ("records", "8 256 64"),
    "text": ("textwrap_bench", "prose 262144 16"),
    "sets": ("set_bench", ""),
}


def verify_controls(source="logs"):
    # A zero initializer moves the deadlines to BSS. Check the matched
    # pair after linking so a layout change cannot silently skew timings.
    with tempfile.TemporaryDirectory() as temp:
        images = []
        for mode in ("expired", "prearmed"):
            exe = OUT / f"{source}.plenty.{mode}"
            code = Path(temp) / mode
            subprocess.run(["objcopy", "-O", "binary", "--only-section=.text",
                            exe, code], check=True)
            symbols = subprocess.check_output(["nm", "-S", exe], text=True)
            address, = [line.split()[0] for line in symbols.splitlines()
                        if "transfer" in line and "UNTIL" in line]
            images.append((address, code.read_bytes()))
        if images[0] != images[1]:
            raise ValueError("control code or deadline address differs")


def child_cpu_ms():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return (usage.ru_utime + usage.ru_stime) * 1000


def measure(name, source, args, writer, modes=MODES, repeats=None):
    parallel = args.startswith(("2 ", "4 ", "8 "))
    cpus = os.environ.get("POOL_CPUS", "0,2,4,6,8,10,12,14").split(",")
    os.sched_setaffinity(0, {int(c) for c in (cpus if parallel else cpus[:1])})
    reference = None
    samples = {mode: [] for mode in modes}
    # Rotate the first variant on every repetition.
    for i in range(-1, repeats or (10 if parallel else 5)):
        offset = i % len(modes)
        order = modes[offset:] + modes[:offset]
        for mode in order:
            exe = OUT / f"{source}.plenty.{mode}"
            cpu_start = child_cpu_ms()
            start = time.perf_counter_ns()
            result = subprocess.run(
                ["/usr/bin/time", "-f", "%M", exe, *args.split()],
                capture_output=True, check=True, timeout=60, text=True,
            )
            ms = (time.perf_counter_ns() - start) / 1e6
            cpu_ms = child_cpu_ms() - cpu_start
            peak = int(result.stderr.strip())
            output = result.stdout.split()
            # textwrap prints its internal timer before the byte checksum.
            checksum = output[1:] if name == "text" else output
            if reference is None:
                reference = checksum
            if not checksum or checksum != reference:
                raise ValueError((name, mode, checksum, reference))
            if i >= 0:
                samples[mode].append((ms, peak, cpu_ms))
                writer.writerow([name, mode, i, ms, peak, " ".join(checksum), cpu_ms])
    for mode, rows in samples.items():
        times, peaks, cpu = zip(*rows)
        print(name, mode, round(statistics.median(times), 2),
              statistics.median(peaks), round(statistics.median(cpu), 2), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--adaptive", action="store_true")
    group.add_argument("--policy", action="store_true")
    group.add_argument("--serial", action="store_true")
    group.add_argument("--serial-controls", action="store_true")
    options = parser.parse_args()
    trial = options.adaptive or options.policy
    cases = CASES
    modes = MODES
    if trial:
        modes = ["base", "transfer", "adaptive"]
        cases = {
            "logs-one-small": ("logs", "1 32 512"),
            **{name: case for name, case in CASES.items() if name not in ("sets", "text")},
        }
    if options.policy:
        modes = ["base", "full", "adaptive"]
        cases.update({
            f"logs-large-{n}": ("logs", f"{n} 1024 96") for n in (2, 4)
        })
    filename = "policy.csv" if options.policy else "adaptive.csv" if trial else "apps.csv"
    if options.serial or options.serial_controls:
        filename = "serial.csv"
        modes = ["base", "full", "adaptive"]
        cases = {
            "logs-small": ("logs", "1 32 512"),
            "logs-large": CASES["logs-serial"],
            "records-small": ("records", "1 32 128"),
            "records-large": ("records", "1 256 16"),
            "text": CASES["text"],
            "sets": CASES["sets"],
        }
    if options.serial_controls:
        verify_controls("records")
        verify_controls("textwrap_bench")
        filename = "serial-controls.csv"
        modes = ["adaptive", "full", "base", "expired", "prearmed"]
        cases = {k: v for k, v in cases.items() if v[0] in ("records", "textwrap_bench")}
    with (OUT / filename).open("w") as log:
        writer = csv.writer(log)
        writer.writerow(["case", "mode", "round", "ms", "peak_kib", "output", "cpu_ms"])
        for case, (src, argv) in cases.items():
            repeats = 9 if trial else None
            if options.serial:
                repeats = 6 if case == "sets" else 18
            if options.serial_controls:
                repeats = 15
            measure(case, src, argv, writer, modes, repeats)
            log.flush()
