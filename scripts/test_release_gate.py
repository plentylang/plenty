"""Exercise the release preflight without contacting GitHub or releasing."""
import io
import os
import unittest
from unittest.mock import patch
from pathlib import Path

from release import release, matrix, tag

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
                       dict(conclusion="cancelled"),
                       dict(head_sha="other"), dict(head_branch="dev"), dict(event="pull_request")):
            with self.subTest(change=change):
                self.api.side_effect = [self.tip, {"workflow_runs": [self.run_info | change, self.run_info]}]
                self.blocked()

    def test_unexplained_run_failure(self):
        self.run_info["conclusion"] = "failure"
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


class RunnerShortage(unittest.TestCase):
    def setUp(self):
        self.api = self.enterContext(patch.object(release, "api"))
        self.mac = dict(name="macos / Prepare compiler (aarch64-apple-darwin, experimental)",
                        labels=["macos-15"], runner_id=0, steps=[], conclusion="cancelled",
                        check_run_url="https://api.github.com/repos/org/repo/check-runs/84")
        self.annotations = [dict(annotation_level="failure",
                                 message="The job was not acquired by Runner of type hosted even after multiple attempts"),
                            dict(annotation_level="notice", message="Capacity constraints")]
        self.run = dict(id=19, head_sha="abc", head_branch="main", event="push",
                        status="completed", conclusion="failure")
        self.required = [dict(name=f"archives / Smoke test ({target}, image)", conclusion="success")
                         for target in matrix.matrices("required")["targets"].split()]

    def test_only_confirmed_acquisition_failure_is_waived(self):
        self.api.return_value = self.annotations
        self.assertTrue(release.unavailable("org/repo", self.mac))
        self.api.assert_called_once_with("org/repo", "check-runs/84/annotations?per_page=100")
        for change in (dict(steps=[{"name": "setup"}]), dict(runner_id=13), dict(runner_id=None),
                       dict(labels=["windows-2025"]), dict(name="linux"), dict(conclusion="timed_out")):
            with self.subTest(change=change):
                self.assertFalse(release.unavailable("org/repo", self.mac | change))
        other = dict(annotation_level="failure", message="The operation was canceled.")
        for annotations in ([], [other], self.annotations[1:], self.annotations + [other]):
            self.api.return_value = annotations
            self.assertFalse(release.unavailable("org/repo", self.mac))

    def test_shortage_requires_other_targets(self):
        for required in (self.required, self.required[:-1], self.required + [dict(conclusion="failure")],
                         self.required + [dict(name="Tests", conclusion="skipped")]):
            self.api.side_effect = [{"workflow_runs": [self.run]}, {"jobs": [self.mac, *required]}, self.annotations]
            if required == self.required:
                self.assertFalse(release.qualified("org/repo", "abc"))
            else:
                with self.assertRaises(SystemExit):
                    release.qualified("org/repo", "abc")

    def test_tag_checks_source_before_bump(self):
        with patch.dict(os.environ, GITHUB_REPOSITORY="org/repo"), patch("sys.argv", ["tag", "plan"]), \
                patch.object(release, "output", side_effect=["Release 0.4 [plenty-release]", "abc"]) as git, \
                patch.object(release, "qualified", return_value=False) as check, \
                patch("sys.stdout", new_callable=io.StringIO) as out:
            tag.main()
            git.assert_called_with("git", "rev-parse", "HEAD^")
            check.assert_called_once_with("org/repo", "abc")
            self.assertEqual(out.getvalue(), "macos=false\n")

    def test_publication_environment(self):
        all_targets = matrix.matrices()["targets"]
        for qualified, result, selection in (("true", "success", "all"), ("false", "skipped", "required"),
                                             ("true", "cancelled", "required")):
            self.api.side_effect = [{"jobs": [self.mac]}, self.annotations]
            with patch.dict(os.environ, GITHUB_REPOSITORY="org/repo", GITHUB_RUN_ID="20",
                            ALL_TARGETS=all_targets, QUALIFIED=qualified, MAC_RESULT=result), \
                    patch("sys.argv", ["tag", "publish"]), patch("sys.stdout", new_callable=io.StringIO) as out:
                tag.main()
                lines = out.getvalue().splitlines()
                self.assertEqual(lines[-1], "PLENTY_RELEASE_TARGETS=" + matrix.matrices(selection)["targets"])
                self.assertEqual("PLENTY_MACOS_UNAVAILABLE=true" in lines, selection == "required")

    def test_tag_publication(self):
        self.assertTrue(tag.include_mac("org/repo", True, "success", 20))
        self.assertFalse(tag.include_mac("org/repo", False, "skipped", 20))
        self.api.assert_not_called()
        for result in ("cancelled", "failure"):
            self.api.side_effect = [{"jobs": [self.mac, dict(name="Publish release", conclusion=None)]},
                                    self.annotations]
            self.assertFalse(tag.include_mac("org/repo", True, result, 20))
        for batch in ([], [self.mac | dict(steps=[{}])], [self.mac, self.mac | dict(runner_id=1)]):
            self.api.side_effect = [{"jobs": batch}, self.annotations]
            with self.assertRaises(SystemExit):
                tag.include_mac("org/repo", True, "failure", 20)
        with self.assertRaises(SystemExit):
            tag.include_mac("org/repo", True, "skipped", 20)

    def test_required_jobs_include_every_non_mac_target(self):
        required = matrix.matrices("required")
        mac = matrix.matrices("macos")
        self.assertEqual(mac["targets"], "aarch64-apple-darwin")
        self.assertEqual(mac["linux"], "false")
        self.assertEqual([row["runner"] for row in required["native_matrix"]["include"]], ["windows-2025"])
        self.assertEqual(set(required["targets"].split()), set(matrix.matrices()["targets"].split()) - {release.MAC})
