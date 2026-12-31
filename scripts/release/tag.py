"""Decide which qualified targets a tag may publish."""
import os
import sys

from . import matrix, release


def include_mac(repo, qualified, result, run_id):
    if not qualified:
        if result != "skipped":
            sys.exit("Unexpected macOS build without qualification")
        return False
    if result == "success":
        return True
    if result in ("failure", "cancelled"):
        # The publish job itself is running. Inspect only the completed Mac
        # workflow. The required workflow has its own hard dependency gate.
        batch = [job for job in release.jobs(repo, run_id) if job["name"].startswith("macos / ")]
        if release.check_jobs(repo, batch):
            return False
    sys.exit("macOS packaging did not succeed and no runner shortage was confirmed")


def main():
    repo = os.environ["GITHUB_REPOSITORY"]
    if sys.argv[1] == "plan":
        # cargo-release tags a version-only commit. Never ship a Mac build
        # that missed qualification on its source commit.
        source = "HEAD^" if "[plenty-release]" in release.output("git", "log", "-1", "--format=%B") else "HEAD"
        qualified = release.qualified(repo, release.output("git", "rev-parse", source))
        print(f"macos={str(qualified).lower()}")
    elif sys.argv[1] == "publish":
        targets = os.environ["ALL_TARGETS"].split()
        if targets != [name for name, _ in matrix.SELECTIONS["all"]] or os.environ["QUALIFIED"] not in ("true", "false"):
            sys.exit("Missing release plan")
        if not include_mac(repo, os.environ["QUALIFIED"] == "true",
                           os.environ["MAC_RESULT"], os.environ["GITHUB_RUN_ID"]):
            targets.remove(release.MAC)
            print("PLENTY_MACOS_UNAVAILABLE=true")
            print("::warning::Publishing without macOS because GitHub could not assign a runner",
                  file=sys.stderr)
        print("PLENTY_RELEASE_TARGETS=" + " ".join(targets))
    else:
        sys.exit("Expected plan or publish")


if __name__ == "__main__":
    main()
