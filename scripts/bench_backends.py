"""Compare single-file native backends with fixed, checked workloads.

Run cargo build --locked --release --bin plenty first. Supply --compiler
when using a custom Cargo target directory. Times include process startup.
"""

import argparse
from pathlib import Path
from statistics import median
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter

ROOT = Path(__file__).resolve().parents[1]
BACKENDS = ("cranelift", "llvm", "gcc")
WORKLOADS = {
    "fannkuch_redux": (["10"], b"73196\nPfannkuchen(10) = 38\n"),
    "set_bench": ([], b"3500000\n875000\n"),
}


def measure(commands, repeats, expected):
    samples = {backend: [] for backend in BACKENDS}
    # Warm each command once, then rotate the first backend each round.
    for index in range(repeats + 1):
        start = index % len(BACKENDS)
        for backend in BACKENDS[start:] + BACKENDS[:start]:
            command = commands[backend]
            before = perf_counter()
            output = subprocess.run(command, check=True, stdout=subprocess.PIPE)
            elapsed = perf_counter() - before
            if output.stdout != expected:
                raise RuntimeError(f"{command} produced {output.stdout!r}, expected {expected!r}")
            if index:
                samples[backend].append(elapsed * 1000)
    return {backend: median(times) for backend, times in samples.items()}


def benchmark(compiler, directory, name):
    args, expected = WORKLOADS[name]
    source = ROOT / "examples" / f"{name}.plenty"
    binaries = {backend: directory / f"{name}-{backend}" for backend in BACKENDS}
    builds = {
        backend: [compiler, "--backend", backend, "--no-cache", "--no-program-cache", "--compile", source, "-o", binary]
        for backend, binary in binaries.items()
    }
    runs = {backend: [binary, *args] for backend, binary in binaries.items()}
    build_times = measure(builds, 3, b"")
    run_times = measure(runs, 7, expected)
    for backend, binary in binaries.items():
        print(
            f"{name:18} {backend:10} {build_times[backend]:10.2f}"
            f" {binary.stat().st_size:10} {run_times[backend]:10.2f}",
            flush=True,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "target/release/plenty")
    parser.add_argument("--workload", choices=WORKLOADS)
    options = parser.parse_args()
    print(f"{'workload':18} {'backend':10} {'build ms':>10} {'bytes':>10} {'run ms':>10}")
    with TemporaryDirectory() as directory:
        for name in [options.workload] if options.workload else WORKLOADS:
            benchmark(options.compiler.resolve(), Path(directory), name)


if __name__ == "__main__":
    main()
