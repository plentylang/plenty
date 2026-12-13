"""Require successful main CI on the current commit before cargo-release."""
import json
import re
import subprocess
import sys


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def clean_main():
    if output("git", "branch", "--show-current") != "main" or output("git", "status", "--porcelain"):
        raise SystemExit("Release requires a clean checkout of main")
    return output("git", "rev-parse", "HEAD")


def repository():
    url = output("git", "remote", "get-url", "--push", "--all", "origin")
    match = re.fullmatch(r"(?:https://github.com/|(?:ssh://)?git@github.com[:/])"
                         r"([\w.-]+/[\w.-]+)", url)
    if not match:
        raise SystemExit("Expected a single GitHub push URL for origin")
    return match[1].removesuffix(".git")


def api(repo, path):
    return json.loads(output("gh", "api", "--hostname", "github.com", f"repos/{repo}/{path}"))


def require_tip(repo, sha):
    tip = api(repo, "git/ref/heads/main")["object"]["sha"]
    if tip != sha:
        sys.exit(f"GitHub main is {tip}, local HEAD is {sha}. Stopping release.")


def main(args):
    if any(arg.split("=")[0] in ("--push-remote", "--config", "--manifest-path", "--isolated")
           or arg.startswith("-c") for arg in args):
        sys.exit("Release must use this checkout's release.toml and origin")
    sha = clean_main()
    repo = repository()
    require_tip(repo, sha)
    runs = api(repo, "actions/workflows/ci.yml/runs?"
               f"event=push&branch=main&head_sha={sha}&per_page=1")["workflow_runs"]
    if not runs:
        sys.exit(f"No main CI run found for {sha}")
    run = runs[0]
    if (run["head_sha"], run["event"], run["head_branch"]) != (sha, "push", "main"):
        sys.exit("Unexpected CI run identity")
    if run["status"] != "completed" or run["conclusion"] != "success":
        sys.exit(f"CI for {sha} is {run['status']} ({run['conclusion']})")
    # A version-only push can have a green run with every job skipped.
    # Standalone diagnostics in reusable workflows are intentionally skipped.
    page = 1
    conclusions = set()
    while True:
        jobs = api(repo, f"actions/runs/{run['id']}/jobs?filter=latest&per_page=100&page={page}")["jobs"]
        conclusions.update(job["conclusion"] for job in jobs)
        if len(jobs) < 100:
            break
        page += 1
    if conclusions - {"skipped"} != {"success"}:
        sys.exit(f"CI did not finish successfully for {sha}")
    require_tip(repo, sha)
    if clean_main() != sha:
        sys.exit("Local main changed during the release check")
    return subprocess.call(["cargo", "release", *args])


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Release preflight failed: {error}")
