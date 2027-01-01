#!/usr/bin/env python3
"""Emit the release job matrices from the pinned shell inputs.

Usage: matrix.py [--select all|linux|native|required|macos]

Linux targets build in a pinned glibc 2.28 image and smoke-test in clean
distribution containers. The experimental macOS and Windows targets build and
smoke-test natively on GitHub-hosted runners. CI and release calls isolate macOS so
a missing runner cannot skip Windows packaging or smoke tests.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
LINUX = (("x86_64-unknown-linux-gnu", "ubuntu-24.04"),
         ("aarch64-unknown-linux-gnu", "ubuntu-24.04-arm"))
# Each Linux target's suite runs in this many test jobs, from one build.
TEST_SHARDS = 3
# Same runners as .github/workflows/portability.yml.
MACOS = (("aarch64-apple-darwin", "macos-15"),)
WINDOWS = (("x86_64-pc-windows-msvc", "windows-2025"),)
NATIVE = MACOS + WINDOWS
SELECTIONS = {"all": LINUX + NATIVE, "linux": LINUX, "native": NATIVE,
              "required": LINUX + WINDOWS, "macos": MACOS}


def facts(target):
    """The target.sh (and, for Linux, toolchain.env image) facts for target."""
    script = ('. "$1/toolchain.env"; . "$1/target.sh"; '
              'printf "%s\\n%s\\n%s" "$release_archive_ext" "$BUILD_IMAGE" "$SMOKE_IMAGES"')
    result = subprocess.check_output(["bash", "-c", script, "release-matrix", str(HERE)],
                                     env={**os.environ, "PLENTY_RELEASE_TARGET": target}, text=True)
    ext, image, smoke = result.split("\n", 2)
    return ext, image, smoke.split()


def matrices(select="all"):
    chosen = {target for target, _ in SELECTIONS[select]}
    builds, tests, engines, smokes, native = [], [], [], [], []
    for target, runner in LINUX:
        if target not in chosen:
            continue
        _, image, smoke = facts(target)
        builds.append({"target": target, "runner": runner, "image": image})
        tests.extend({"target": target, "runner": runner, "image": image,
                      "shard": shard, "shards": TEST_SHARDS}
                     for shard in range(1, TEST_SHARDS + 1))
        engines.extend({"target": target, "runner": runner, "image": image, "engine": name}
                       for name in ("dataframe", "linalg"))
        smokes.extend({"target": target, "runner": runner, "image": item} for item in smoke)
    for target, runner in NATIVE:
        if target not in chosen:
            continue
        ext, _, _ = facts(target)
        native.append({"target": target, "runner": runner, "ext": ext})
    targets = [target for target, _ in LINUX + NATIVE if target in chosen]
    return {
        "build_matrix": {"include": builds},
        "test_matrix": {"include": tests},
        "engine_matrix": {"include": engines},
        "smoke_matrix": {"include": smokes},
        "native_matrix": {"include": native},
        "linux": "true" if builds else "false",
        "native": "true" if native else "false",
        "targets": " ".join(targets),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--select", choices=SELECTIONS, default="all")
    args = parser.parse_args()
    for key, value in matrices(args.select).items():
        text = value if isinstance(value, str) else json.dumps(value, separators=(",", ":"))
        print(key + "=" + text)


if __name__ == "__main__":
    main()
