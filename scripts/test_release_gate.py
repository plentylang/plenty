"""Exercise the release preflight without contacting GitHub or releasing."""
import unittest
from unittest.mock import patch
from pathlib import Path

from release import release

ROOT = Path(__file__).resolve().parents[1]


class ReleaseGate(unittest.TestCase):
    def setUp(self):
        self.local = self.enterContext(patch.object(release, "clean_main", return_value="abc"))
        self.output = self.enterContext(patch.object(release, "output", return_value="git@github.com:org/repo.git"))
        self.api = self.enterContext(patch.object(release, "api"))
        self.cargo = self.enterContext(patch.object(release.subprocess, "call", return_value=0))
        self.tip = {"object": {"sha": "abc"}}
        self.run_info = dict(id=19, head_sha="abc", head_branch="main", event="push",
                             status="completed", conclusion="success")
        self.runs = {"workflow_runs": [self.run_info]}
        self.jobs = {"jobs": [{"conclusion": "success"}]}
        self.api.side_effect = [self.tip, self.runs, self.jobs, self.tip]

    def test_passes_arguments_only_after_success(self):
        args = ["patch", "--execute", "--no-confirm"]
        self.assertEqual(release.main(args), 0)
        self.cargo.assert_called_once_with(["cargo", "release", *args])
        repo, path = self.api.call_args_list[1].args
        self.assertEqual(repo, "org/repo")
        self.assertIn("ci.yml/runs?event=push&branch=main&head_sha=abc", path)
        self.assertIn("runs/19/jobs", self.api.call_args_list[2].args[1])

    def blocked(self):
        with self.assertRaises(SystemExit):
            release.main(["patch", "--execute"])
        self.cargo.assert_not_called()

    def test_wrong_tip_stops_before_ci_lookup(self):
        self.tip["object"]["sha"] = "older"
        self.blocked()
        self.api.assert_called_once()

    def test_moved_tip(self):
        self.api.side_effect = [self.tip, self.runs, self.jobs, {"object": {"sha": "new"}}]
        self.blocked()

    def test_local_change(self):
        self.local.side_effect = ["abc", "new"]
        self.blocked()

    def test_missing_run(self):
        self.runs["workflow_runs"].clear()
        self.blocked()

    def test_unsuccessful_or_unrelated_latest_run(self):
        for change in (dict(status="queued"), dict(status="in_progress"),
                       dict(conclusion="cancelled"), dict(conclusion="failure"),
                       dict(head_sha="other"), dict(head_branch="dev"), dict(event="pull_request")):
            with self.subTest(change=change):
                self.api.side_effect = [self.tip, {"workflow_runs": [self.run_info | change, self.run_info]}]
                self.blocked()

    def test_skipped_run(self):
        self.jobs["jobs"][0]["conclusion"] = "skipped"
        self.blocked()

    def test_later_page_failure(self):
        full = {"jobs": self.jobs["jobs"] * 100}
        self.api.side_effect = [self.tip, self.runs, full, {"jobs": [{"conclusion": "failure"}]}]
        self.blocked()

    def test_preview_keeps_arguments_and_exit_status(self):
        self.cargo.return_value = 7
        self.jobs["jobs"].append({"conclusion": "skipped"})
        self.assertEqual(release.main(["minor"]), 7)
        self.cargo.assert_called_once_with(["cargo", "release", "minor"])

    def test_remote_override(self):
        with self.assertRaises(SystemExit):
            release.main(["patch", "--push-remote=elsewhere"])
        self.cargo.assert_not_called()

    def test_workflow_triggers(self):
        workflows = ROOT / ".github/workflows"
        ci = (workflows / "ci.yml").read_text()
        self.assertIn("branches: [main]", ci)
        self.assertNotIn("pull_request:", ci)
        self.assertNotIn("tags:", ci)
        self.assertIn("[plenty-release]", (ROOT / "release.toml").read_text())
        self.assertIn("[plenty-release]", ci)
        for name in ("docs", "archives", "portability"):
            self.assertIn(f"uses: ./.github/workflows/{name}.yml", ci)
            triggers = (workflows / f"{name}.yml").read_text().split("permissions:")[0]
            self.assertIn("workflow_call:", triggers)
            self.assertNotIn("push:", triggers)
            self.assertNotIn("pull_request:", triggers)
