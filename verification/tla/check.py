"""Run the repository's bounded TLA+ qualification cases with pinned TLC."""

import argparse
import hashlib
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
# Official tla2tools.jar release asset, v1.7.4. See README.md for acquisition.
JAR_SHA256 = "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"

# Directory, module, and configs. Each negative control names the one check
# it should break. TLC uses distinct exit codes for safety and liveness.
MODELS = {
    "actors/blocking-slot": ("BlockingSlot", {
        "UnboundedCall": None,
        "ReturningCall": None,
        "EarlyAbandon": ("INVARIANT", "PinsOwned"),
        "EarlyFinish": ("INVARIANT", "PinsOwned"),
        "EarlyEnd": ("INVARIANT", "PinsOwned"),
        "IndexOnly": ("INVARIANT", "HandleIsolation"),
        "LateOverwrite": ("INVARIANT", "StableResult"),
        "LeakFinish": ("PROPERTY", "AfterReturn"),
        "StuckCall": ("PROPERTY", "DepartedReclaimed"),
    }),
    "actors/blocking-completion": ("BlockingCompletion", {
        "Busy": None,
        "Parked": None,
        "Replacement": None,
        "MissCheckpoint": ("PROPERTY", "Observed"),
        "MissPark": ("PROPERTY", "Observed"),
        "MissBatch": ("PROPERTY", "Observed"),
        "LateSample": ("PROPERTY", "Observed"),
        "StaleCommit": ("INVARIANT", "LiveOwner"),
        "OverwriteTimeout": ("INVARIANT", "StableResult"),
        "RepeatedMail": ("INVARIANT", "AtMostOnce"),
        "RepeatedTake": ("INVARIANT", "AtMostOnce"),
    }),
    "actors/home-ready": ("HomeReady", {
        "HomeReady": None,
        "LateClear": ("PROPERTY", "PeerServed"),
        "Prepend": ("PROPERTY", "PeerServed"),
        "SkipImport": ("PROPERTY", "PeerServed"),
        "MissMail": ("PROPERTY", "PeerServed"),
        "MissPause": ("PROPERTY", "PauseCompletes"),
    }),
    "actors/worker-kill": ("WorkerKill", {
        "WorkerKill": None,
        "ArmUnchecked": ("INVARIANT", "SleepsIdle"),
        "KillUnsignalled": ("INVARIANT", "SleepsIdle"),
        "LastExitUnsignalled": ("INVARIANT", "SleepsIdle"),
        "LinkKept": ("INVARIANT", "KillsConserved"),
        "TicketKept": ("INVARIANT", "TicketsLive"),
        "KillUnflagged": ("PROPERTY", "KillServed"),
        "FlagCleared": ("PROPERTY", "KillServed"),
        "KillAfterTickets": ("ACTION", "NoKilledStart"),
    }),
    "actors/pool-handoff": ("PoolHandoff", {
        "OnePlace": None,
        "TwoPlaces": None,
        "Reuse": None,
        "KeptLoans": None,
        "GrantLost": ("INVARIANT", "PlacesConserved"),
        "Overtaken": ("INVARIANT", "NoWaitBesidePlace"),
        "NewestFirst": ("INVARIANT", "OldestFirst"),
        "WaiterForgotten": ("INVARIANT", "WaitersPresent"),
        "GrantUnsignalled": ("PROPERTY", "Served"),
        "CloseForgotten": ("PROPERTY", "CloseWakes"),
    }),
    "actors/http-rollback": ("HttpRollback", {
        "Publishing": None,
        "Dedicated": None,
        "ReleaseOnly": None,
        "ClientRollback": ("INVARIANT", "NoOrphan"),
        "AcceptorRollback": ("INVARIANT", "NoOrphan"),
        "LateWatch": ("INVARIANT", "NoOrphan"),
        "ClearRearm": ("INVARIANT", "NoOrphan"),
        "SpareCapacity": ("INVARIANT", "NoOrphan"),
        "ThroughRing": ("INVARIANT", "NoOrphan"),
        "SkipDispatch": ("PROPERTY", "Complete"),
        "Replay": ("INVARIANT", "ExactlyOnce"),
        "GhostMail": ("INVARIANT", "CopyOwnership"),
    }),
    "actors/http-retry": ("HttpRetry", {
        "HttpRetry": None,
        "Contention": None,
        "SenderStarvation": ("PROPERTY", "Complete"),
        "SkipDelivery": ("PROPERTY", "OfferService"),
        "StaleTimerKey": ("INVARIANT", "NoOrphan"),
        "LateClear": ("INVARIANT", "ResumeRecorded"),
        "SkipFallback": ("INVARIANT", "NoOrphan"),
        "SkipChildMail": ("INVARIANT", "NoOrphan"),
        "SkipAcceptorResume": ("INVARIANT", "NoOrphan"),
        "SkipParentMail": ("INVARIANT", "NoOrphan"),
        "Rollback": ("INVARIANT", "NoOrphan"),
    }),
    "actors/http-direct": ("HttpDirect", {
        "Patient": None,
        "Deadline": None,
        "Saturation": None,
        "BeforeFlush": ("INVARIANT", "ExactCount"),
        "LostUpdate": ("INVARIANT", "ExactCount"),
        "DoubleCount": ("INVARIANT", "ExactCount"),
        "EarlyReuse": ("INVARIANT", "PublicationOrder"),
        "EarlyRetire": ("INVARIANT", "PublicationOrder"),
        "SnapshotAtDeadline": ("INVARIANT", "FinalReport"),
    }),
    "actors/http-completion": ("HttpCompletion", {
        "HttpCompletion": None,
        "Deadline": None,
        "DropOffer": ("PROPERTY", "CreditsProgress"),
        "DropCredit": ("PROPERTY", "CreditsProgress"),
        "RepeatOffer": ("INVARIANT", "ExactCount"),
        "EarlyReuse": ("INVARIANT", "CreditOrder"),
        "EarlyPublish": ("INVARIANT", "DrainPublication"),
        "RepeatPublish": ("INVARIANT", "DrainPublication"),
        "SkipPublish": ("PROPERTY", "PatientDrain"),
        "ForceEarly": ("INVARIANT", "ForcedAuthority"),
        "EarlyReturn": ("INVARIANT", "GracefulComplete"),
        "CountOnCredit": ("INVARIANT", "PublishedReport"),
    }),
    "actors/worker-wake": ("WorkerWake", {
        "WorkerWake": None,
        "LostWake": ("PROPERTY", "StrandedPeerServed"),
    }),
    "actors/mailbox-restart": ("MailboxRestart", {
        "MailboxRestart": None,
        "StalePublish": ("INVARIANT", "PayloadIncarnation"),
        "StealCredit": ("INVARIANT", "CreditsOwned"),
        "WrongRollback": ("INVARIANT", "JournalOwned"),
        "EarlyDiscard": ("INVARIANT", "HeapProtected"),
        "LostLastWake": ("PROPERTY", "OwnerReclaims"),
    }),
    "actors/child-handoff": ("ChildHandoff", {
        "ChildHandoff": None,
        "LostTicket": ("PROPERTY", "FirstTurnServed"),
        "EarlyPublish": ("INVARIANT", "HookBeforeHandoff"),
        "EarlyTicket": ("INVARIANT", "DispatchSafe"),
        "DuplicateRoot": ("INVARIANT", "OneCustodian"),
        "HookAck": ("INVARIANT", "AckSafe"),
        "LostOwnerWake": ("PROPERTY", "FailureReclaims"),
        "ClearAck": ("INVARIANT", "AckSafe"),
        "LeakResource": ("INVARIANT", "Disposal"),
    }),
}


def check(jar, model):
    module, configs = MODELS[model]
    for config, violation in configs.items():
        print(f"Checking {model}/{config}.cfg", flush=True)
        # TLC 2.19 reports temporal violations collectively. A temporal negative
        # config ends with its single PROPERTY so another failure cannot pass.
        if violation and violation[0] in {"PROPERTY", "ACTION"}:
            name = violation[1]
            config_text = (ROOT / model / f"{config}.cfg").read_text()
            lines = [line.strip() for line in config_text.splitlines() if line.strip()]
            properties = [line for line in lines if line.split()[0] in {"PROPERTY", "PROPERTIES"}]
            if properties != [f"PROPERTY {name}"] or lines[-1] != properties[0]:
                sys.exit(f"{config}: place the sole PROPERTY {name} on the last line")
        with tempfile.TemporaryDirectory(prefix="plenty-tlc-") as metadata:
            command = [
                "java", f"-Djava.io.tmpdir={metadata}", "-Xmx512m", "-XX:+UseParallelGC",
                "-cp", str(jar), "tlc2.TLC", "-workers", "1", "-fp", "0", "-seed", "1",
                "-metadir", metadata, "-config", f"{config}.cfg", f"{module}.tla",
            ]
            result = subprocess.run(
                command, cwd=ROOT / model, text=True,
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
        print(result.stdout, end="")
        if violation is None:
            ok = result.returncode == 0 and "Model checking completed. No error" in result.stdout
        elif violation[0] == "INVARIANT":
            ok = (
                result.returncode == 12
                and f"Error: Invariant {violation[1]} is violated." in result.stdout
                and "Error: The behavior up to this point is:" in result.stdout
            )
        elif violation[0] == "PROPERTY":
            ok = (
                result.returncode == 13  # TLC liveness violation
                and "Temporal properties were violated." in result.stdout
                and "The following behavior constitutes a counter-example:" in result.stdout
            )
        elif violation[0] == "ACTION":  # [][A]_v, which TLC checks on each step
            ok = (
                result.returncode == 13
                and f"Error: Action property {violation[1]} is violated." in result.stdout
                and "Error: The behavior up to this point is:" in result.stdout
            )
        else:
            sys.exit(f"{config}: unknown expected check {violation[0]!r}")
        if not ok:
            expected = f"a counterexample to {violation[1]}" if violation else "a complete clean check"
            sys.exit(f"{config}: expected {expected}, TLC exited {result.returncode}")
        if violation:
            print(f"{config}: reproduced the expected {violation[1]} counterexample")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jar", required=True, type=Path, help="official 1.7.4 tla2tools.jar")
    parser.add_argument(
        "models", nargs="*", metavar="MODEL",
        help=f"defaults to all registered models: {', '.join(MODELS)}",
    )
    args = parser.parse_args()
    for model in args.models:
        if model not in MODELS:
            parser.error(f"unknown model {model!r}; choose from {', '.join(MODELS)}")
    jar = args.jar.resolve()
    try:
        if hashlib.sha256(jar.read_bytes()).hexdigest() != JAR_SHA256:
            parser.exit(1, f"{jar}: SHA-256 differs from the pinned TLA+ Tools 1.7.4 release\n")
        for model in args.models or MODELS:
            check(jar, model)
    except OSError as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
