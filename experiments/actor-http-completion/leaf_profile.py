"""Summarize perf instruction periods for the actor TIDs in one fixed-route run."""
import json
import sys
from collections import Counter
from pathlib import Path


def main():
    row = json.loads(Path(sys.argv[1]).read_text())
    workers = {lane["home"] for lane in row["lanes"]}
    periods = {worker: Counter() for worker in workers}
    for line in sys.stdin:
        fields = line.split(maxsplit=4)
        if len(fields) < 4:
            continue
        tid, period, event, _ = fields[:4]
        if int(tid) in workers and event == "instructions:u:":
            symbol = fields[4].strip() if len(fields) == 5 else "[unknown]"
            periods[int(tid)][symbol] += int(period)

    result = []
    for worker in sorted(workers):
        symbols = periods[worker]
        if not symbols:
            raise ValueError(f"no instruction samples for actor thread {worker}")
        result.append(dict(
            tid=worker, total=sum(symbols.values()),
            record_slots=symbols["<plenty_runtime::aggregates::Record>::slots::{closure#0}"],
            payload_bytes=symbols["<plenty_runtime::ranges::Payload>::bytes"],
            payload_relocate=symbols["<plenty_runtime::ranges::Payload>::relocate"],
            checkpoint=symbols["plenty_actor_checkpoint"],
        ))
    print(json.dumps(dict(binary_sha256=row["binary_sha256"], workers=result)))


if __name__ == "__main__":
    main()
