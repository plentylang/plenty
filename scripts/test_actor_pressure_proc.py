"""Preserve real worker and descriptor leaks when sampling procfs after drain."""

import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


path = Path(__file__).resolve().parents[1] / "tests/fixtures/actor_http/resource_pressure.py"
spec = importlib.util.spec_from_file_location("pressure_proc_fixture", path)
pressure = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pressure)


class ProcDrainTests(unittest.IsolatedAsyncioTestCase):
    def test_exiting_and_vanished_are_reported_but_live_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            task = Path(tmp)
            for tid in (100, 101, 102):
                (task / str(tid)).mkdir()
            # Task 102 vanished after its TID was listed.
            stat = task / "101/stat"
            stat.write_text("101 (actor ) worker) R 1 1 1 0 0 4 0\n")
            self.assertEqual(pressure.remaining_tasks(task, {100}), ({101: {"state": "R", "flags": "0x4"}}, {102}))
            stat.write_text("101 (actor ) worker) S 1 1 1 0 0 0 0\n")
            with self.assertRaisesRegex(RuntimeError, "live task.*101.*state=S"):
                pressure.remaining_tasks(task, {100})
            with self.assertRaisesRegex(RuntimeError, "baseline task disappeared"):
                pressure.remaining_tasks(task, {100, 103})

    async def test_preserves_initial_evidence_and_checks_again_after_retirement(self):
        initial = dict(fds=3, threads=4, rss_kib=4000)
        final = dict(fds=3, threads=1, rss_kib=4000)
        with patch.object(pressure, "resources", side_effect=[initial, final]), \
             patch.object(pressure, "remaining_tasks", side_effect=[({101: {"state": "R", "flags": "0x4"}}, {102}), ({}, set())]):
            after, evidence = await pressure.drained_resources(100, final, {100})
        self.assertEqual(after, final)
        self.assertEqual(evidence["first"], initial)
        self.assertEqual(evidence["exiting"], {101: {"state": "R", "flags": "0x4"}})
        self.assertEqual(evidence["vanished"], [102])
        self.assertEqual(evidence["unlisted"], 1)

    async def test_changed_fd_count_fails_immediately(self):
        baseline = dict(fds=3, threads=1, rss_kib=4000)
        with patch.object(pressure, "resources", return_value=dict(baseline, fds=4)), \
             patch.object(pressure, "remaining_tasks") as tasks:
            with self.assertRaisesRegex(RuntimeError, "unreleased resources"):
                await pressure.drained_resources(100, baseline, {100})
            tasks.assert_not_called()

    async def test_exiting_task_must_disappear_by_the_deadline(self):
        baseline = dict(fds=3, threads=1, rss_kib=4000)
        with patch.object(pressure, "resources", return_value=dict(baseline, threads=2)), \
             patch.object(pressure, "remaining_tasks", return_value=({101: {"state": "R", "flags": "0x4"}}, set())), \
             patch.object(pressure, "time") as clock:
            clock.monotonic.side_effect = [0, 1.01]
            with self.assertRaisesRegex(RuntimeError, "exiting tasks persisted"):
                await pressure.drained_resources(100, baseline, {100})
