#!/usr/bin/env python3
"""Let Cargo reuse this workspace's own build outputs between CI runs.

Cargo rebuilds a crate when a source file is newer than the crate's last build.
A checkout makes every file new, so a restored target directory looks out of
date even when nothing changed. `save` records each tracked file's content and
time beside the build; `restore` gives a file that time back if its content is
still the same. Cargo then rebuilds exactly what a changed file affects, as it
does in a checkout that stays in place.

    python3 -B scripts/ci_build_cache.py restore target
    cargo ...
    python3 -B scripts/ci_build_cache.py save target

With two target directories, finish one build before restoring the other.

`slim-home` removes what Cargo does not need again from its home directory.
`dependencies` prints a digest of the third-party packages in the lockfiles.
`superseded` reads GitHub's list of caches and prints the ids to delete.

Keeping each file's own time, rather than marking it old, also keeps a target
directory correct when a job built only some of what it contains.
"""

import argparse
import hashlib
import json
import os
import shutil
import stat
import subprocess
import time
import tomllib
from pathlib import Path

MANIFEST = "ci-build-sources.json"
RESTORED = "ci-build-restored"


def sources(root: Path) -> dict[str, str]:
    """A digest for each tracked file, and for each directory's entries.

    Build scripts also watch directories, whose times change when an entry is
    added or removed.
    """
    names = subprocess.run(
        ["git", "-C", root, "ls-files", "-z"], check=True, capture_output=True
    ).stdout
    digests = {}
    entries: dict[Path, set[str]] = {}
    for name in filter(None, os.fsdecode(names).split("\0")):
        path = root / name
        if path.is_symlink():
            content = b"link " + os.fsencode(os.readlink(path))
        elif path.is_file():
            content = path.read_bytes()
        else:
            continue
        digests[name] = hashlib.sha256(content).hexdigest()
        entry = Path(name)
        for parent in entry.parents:
            entries.setdefault(parent, set()).add(entry.name)
            entry = parent
    for directory, children in entries.items():
        listing = os.fsencode("\0".join(sorted(children)))
        digests[f"{directory.as_posix()}/"] = hashlib.sha256(listing).hexdigest()
    return digests


def compiled(target: Path) -> bool:
    """Whether Cargo built anything in `target` since `restore`."""
    try:
        restored = (target / RESTORED).stat().st_mtime_ns
    except FileNotFoundError:
        return True
    # Cargo writes this file at the start of each unit it does not reuse.
    return any(
        path.stat().st_mtime_ns >= restored
        for path in target.rglob("invoked.timestamp")
    )


def save(root: Path, target: Path) -> int:
    recorded = {
        name: [digest, (root / name).lstat().st_mtime_ns]
        for name, digest in sources(root).items()
    }
    target.mkdir(parents=True, exist_ok=True)
    (target / MANIFEST).write_text(json.dumps(recorded))
    return len(recorded)


def set_time(path: Path, when: int) -> None:
    if os.utime in os.supports_follow_symlinks:
        os.utime(path, ns=(when, when), follow_symlinks=False)
    elif not path.is_symlink():  # Windows
        os.utime(path, ns=(when, when))


def restore(root: Path, target: Path) -> tuple[int, int]:
    """Returns the number of unchanged sources, and of all."""
    try:
        recorded = json.loads((target / MANIFEST).read_text())
    except (OSError, ValueError):
        recorded = {}
    current = sources(root)
    unchanged = 0
    now = time.time_ns()
    for name, digest in current.items():
        before, recorded_time = recorded.get(name, (None, 0))
        unchanged += before == digest
        # Also date changed files: an earlier restore, for another target
        # directory, may have given them a time that means nothing here.
        set_time(root / name, recorded_time if before == digest else now)
    target.mkdir(parents=True, exist_ok=True)
    (target / RESTORED).touch()
    return unchanged, len(current)


def remove(directory: Path) -> None:
    def writable(function, path, _error):
        # Git's object files are read-only, which stops Windows.
        os.chmod(path, stat.S_IWRITE)
        function(path)

    shutil.rmtree(directory, onexc=writable)


def slim_home(home: Path) -> list[str]:
    """Remove the submodules of git dependencies, and return their names.

    They hold the dependencies' own test data, which is most of the download.
    Cargo never reads a checkout of a locked revision again to complete it.
    """
    checkouts = home / "git" / "checkouts"
    removed = []
    for checkout in checkouts.glob("*/*/"):
        for directory, children, files in os.walk(checkout):
            nested = Path(directory) != checkout
            if nested and ".git" in [*children, *files]:
                removed.append(Path(directory).relative_to(checkout).as_posix())
                remove(Path(directory))
                children.clear()
    for database in (home / "git" / "db").glob("*/"):
        if not (checkouts / database.name).exists():
            removed.append(database.name)
            remove(database)
    return sorted(removed)


def dependencies(lockfiles: list[Path]) -> str:
    """A digest that this repository's own versions do not affect.

    A release changes them, and must still find the builds of its dependencies.
    """
    packages = [
        [lockfile.parent.name, package["name"], package["version"], package["source"]]
        for lockfile in sorted(lockfiles)
        for package in tomllib.loads(lockfile.read_text())["package"]
        if "source" in package
    ]
    return hashlib.sha256(json.dumps(packages).encode()).hexdigest()[:16]


def superseded(caches: list[dict]) -> list[int]:
    """The ids of the builds on main that a newer one replaces.

    A build's key ends with a digest of its compiler and flags, and its commit.
    """
    newest: dict[str, dict] = {}
    replaced = []
    for cache in sorted(caches, key=lambda cache: cache["created_at"]):
        key = cache["key"]
        if cache["ref"] != "refs/heads/main" or not key.startswith("cargo-"):
            continue
        if key.startswith("cargo-home-"):  # not one entry per commit
            continue
        build = key.rsplit("-", 2)[0]
        if build in newest:
            replaced.append(newest[build]["id"])
        newest[build] = cache
    return replaced


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "action",
        choices=["restore", "save", "slim-home", "dependencies", "superseded"],
    )
    parser.add_argument(
        "target",
        type=Path,
        nargs="+",
        help="the Cargo target or home directory, the lockfiles, or the list",
    )
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    if args.action == "dependencies":
        print(dependencies(args.target))
        return
    [target] = args.target
    if args.action == "superseded":
        print(*superseded(json.loads(target.read_text())), sep="\n")
    elif args.action == "slim-home":
        print("removed", ", ".join(slim_home(target)) or "nothing")
    elif args.action == "save":
        changed = compiled(target)
        print(f"recorded {save(root, target)} sources; compiled: {changed}")
        if output := os.environ.get("GITHUB_OUTPUT"):
            with open(output, "a") as file:
                print(f"changed={str(changed).lower()}", file=file)
    else:
        unchanged, total = restore(root, target)
        print(f"{unchanged} of {total} sources are as they were in the restored build")


if __name__ == "__main__":
    main()
