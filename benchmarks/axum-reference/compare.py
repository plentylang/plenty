"""Measure equal-core HTTPS servers with the repository's byte-validating load generator."""
import argparse
import hashlib
import json
import os
import platform
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "examples"), str(ROOT / "tests/fixtures/actor_http")]
from https_parity import ROUTES, trial
from resource_pressure import host_pressure


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for server in ("axum", "ordinary"):
        parser.add_argument(server, type=Path)
    parser.add_argument("actor", type=Path, nargs="?")
    parser.add_argument("--previous-ordinary", type=Path, help="ordinary server from the parent revision")
    parser.add_argument("--previous-actor", type=Path, help="actor server from the parent revision")
    parser.add_argument("--workers", type=int, choices=(1, 4), default=1)
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--count", type=int, default=900, help="timed requests per connection")
    args = parser.parse_args()
    binaries = [(name, binary.resolve()) for name, binary in
                (("axum", args.axum), ("ordinary", args.ordinary), ("actor", args.actor),
                 ("previous_ordinary", args.previous_ordinary), ("previous_actor", args.previous_actor)) if binary is not None]
    groups = ([0, 2, 4, 6], [8, 10, 12, 14])
    cpus = groups[0] + groups[1]
    siblings = {Path(f"/sys/devices/system/cpu/cpu{c}/topology/thread_siblings_list").read_text() for c in cpus}
    if len(siblings) != len(cpus) or not set(cpus) <= os.sched_getaffinity(0):
        parser.error("this placement requires eight available physical cores")
    if args.rounds < 1 or not 1 <= args.count < 1000:
        parser.error("use positive rounds and 1..999 timed requests per connection")
    print(json.dumps(dict(machine=platform.uname()._asdict(),
                          sha256={k: hashlib.sha256(p.read_bytes()).hexdigest() for k, p in binaries})), flush=True)
    for r in range(args.rounds):
        servers, clients = groups[::1 if r % 2 == 0 else -1]
        for path in ROUTES:
            for name, binary in binaries[::1 if r % 4 in (0, 3) else -1]:
                before = host_pressure()
                result = trial(binary, name, servers[:args.workers], clients, path, 0, args.count)
                print(json.dumps(dict(round=r + 1, before=before, **result)), flush=True)


if __name__ == "__main__":
    main()
