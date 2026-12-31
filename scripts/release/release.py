"""Check main CI before tagging and again before packaging a release."""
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


MAC = "aarch64-apple-darwin"
ACQUISITION_FAILURE = "The job was not acquired by Runner of type hosted even after multiple attempts"


def jobs(repo, run_id):
    page = 1
    while True:
        batch = api(repo, f"actions/runs/{run_id}/jobs?filter=all&per_page=100&page={page}")["jobs"]
        yield from batch
        if len(batch) < 100:
            return
        page += 1


def unavailable(repo, job):
    # A cancellation alone can also mean a user stopped the run or a job timed out.
    if (job["conclusion"] not in ("cancelled", "failure")
            or job.get("labels") != ["macos-15"] or MAC not in job.get("name", "")
            or job.get("runner_id") != 0 or job.get("steps") != []):
        return False
    check_id = int(job["check_run_url"].rsplit("/", 1)[-1])
    annotations = api(repo, f"check-runs/{check_id}/annotations?per_page=100")
    failures = [item["message"] for item in annotations if item["annotation_level"] == "failure"]
    return len(annotations) < 100 and failures == [ACQUISITION_FAILURE]


def check_jobs(repo, batch):
    """Return whether a confirmed Mac shortage prevented a complete run."""
    # A retry can itself miss a runner or skip a dependent job. Only a
    # later success of the same matrix entry clears an earlier failure.
    # GitHub paginates by completion time, not by attempt.
    passed = {}
    for job in batch:
        if job["conclusion"] == "success":
            name = job["name"]
            passed[name] = max(passed.get(name, 0), job["run_attempt"])
    missing = False
    for job in batch:
        if job["conclusion"] in ("success", "skipped"):
            continue
        if passed.get(job["name"], 0) > job["run_attempt"]:
            continue
        if not unavailable(repo, job):
            sys.exit(f"Release blocked by {job.get('name', 'job')} ({job['conclusion']})")
        print(f"GitHub could not assign a runner for {job['name']}", file=sys.stderr)
        missing = True
    return missing


def qualified(repo, sha):
    runs = api(repo, "actions/workflows/ci.yml/runs?"
               f"event=push&branch=main&head_sha={sha}&per_page=1")["workflow_runs"]
    if not runs:
        sys.exit(f"No main CI run found for {sha}")
    run = runs[0]
    if (run["head_sha"], run["event"], run["head_branch"]) != (sha, "push", "main"):
        sys.exit("Unexpected CI run identity")
    if run["status"] != "completed" or run["conclusion"] not in ("success", "failure"):
        sys.exit(f"CI for {sha} is {run['status']} ({run['conclusion']})")
    batch = list(jobs(repo, run["id"]))
    # The version-only push skips every job. Diagnostic jobs can also be skipped.
    latest = run["run_attempt"]
    if not any(job["run_attempt"] == latest and job["conclusion"] != "skipped" for job in batch):
        sys.exit(f"No CI jobs ran for {sha} on attempt {latest}")
    missing = check_jobs(repo, batch)
    if run["conclusion"] == "failure" and not missing:
        sys.exit(f"CI failed for {sha}")
    if missing:
        for job in batch:
            if (job["run_attempt"] == latest and job["conclusion"] == "skipped"
                    and not job["name"].startswith("macos / ")
                    and job["name"] != "archives / Check timing report"):
                sys.exit(f"Unexpected skipped job: {job['name']}")
        # A missing job must not be mistaken for successful qualification.
        for target in ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"):
            if not any(job["conclusion"] == "success" and job["name"].startswith(f"archives / Smoke test ({target},")
                       for job in batch):
                sys.exit(f"Missing successful smoke test for {target}")
        print("Release will omit macOS because qualification was incomplete.", file=sys.stderr)
    return not missing


def main(args):
    if any(arg.split("=")[0] in ("--push-remote", "--config", "--manifest-path", "--isolated")
           or arg.startswith("-c") for arg in args):
        sys.exit("Release must use this checkout's release.toml and origin")
    sha = clean_main()
    repo = repository()
    require_tip(repo, sha)
    qualified(repo, sha)
    require_tip(repo, sha)
    if clean_main() != sha:
        sys.exit("Local main changed during the release check")
    return subprocess.call(["cargo", "release", *args])


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Release preflight failed: {error}")
