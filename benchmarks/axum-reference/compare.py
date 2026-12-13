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

from native import native_trial


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("axum", type=Path)
    parser.add_argument("ordinary", type=Path, nargs="?")
    parser.add_argument("actor", type=Path, nargs="?")
    parser.add_argument("--native-client", type=Path, help="use 64 connections across four Rust clients")
    parser.add_argument("--socket-probe", type=Path, help="time single-worker socket phases with this preload")
    parser.add_argument("--actor-only", type=Path, help="compare this actor server with Axum, omitting ordinary")
    parser.add_argument("--previous-ordinary", type=Path, help="ordinary server from the parent revision")
    parser.add_argument("--previous-actor", type=Path, help="actor server from the parent revision")
    parser.add_argument("--workers", type=int, choices=(1, 4), default=1)
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--count", type=int, default=900, help="timed requests per connection")
    args = parser.parse_args()
    if args.socket_probe and (not args.native_client or args.workers != 1):
        parser.error("--socket-probe requires --native-client and one worker")
    if args.actor_only:
        if args.ordinary or args.actor or args.previous_ordinary:
            parser.error("--actor-only replaces the ordinary and actor arguments")
        args.actor = args.actor_only
    elif not args.ordinary:
        parser.error("supply an ordinary server or --actor-only")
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
    artifacts = binaries.copy()
    if args.native_client:
        args.native_client = args.native_client.resolve()
        artifacts.append(("native_client", args.native_client))
    if args.socket_probe:
        artifacts.append(("socket_probe", args.socket_probe))
    header = {
        "machine": platform.uname()._asdict(),
        "sha256": {k: hashlib.sha256(p.read_bytes()).hexdigest() for k, p in artifacts},
    }
    print(json.dumps(header), flush=True)
    for r in range(args.rounds):
        servers, clients = groups[::1 if r % 2 == 0 else -1]
        for path in ROUTES:
            for name, binary in binaries[::1 if r % 4 in (0, 3) else -1]:
                before = host_pressure()
                inputs = (binary, name, servers[:args.workers], clients, path)
                if args.native_client:
                    result = native_trial(args.native_client, *inputs, args.count, args.socket_probe)
                else:
                    result = trial(*inputs, 0, args.count)
                print(json.dumps(dict(round=r + 1, before=before, **result)), flush=True)


if __name__ == "__main__":
    main()
